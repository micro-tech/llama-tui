use crate::config::{Config, Effective};
use crate::metrics::{parse_metrics, parse_slots, RateTracker, Rates, SlotInfo};
use crate::server::{http_get, new_log, push_log, spawn_server, LogLines, ServerProcess};
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::ExecutableCommand;
use ratatui::layout::{Constraint, Direction, Layout};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{BarChart, Block, Borders, Paragraph, Wrap};
use ratatui::Terminal;
use std::io::stdout;
use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

struct Poll {
    healthy: bool,
    rates: Rates,
    slots: Vec<SlotInfo>,
    requests_processing: f64,
    kv_cache_usage: f64,
}

fn spawn_poller(eff: Effective) -> Receiver<Poll> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let mut tracker = RateTracker::new();
        loop {
            // Re-read the key file every cycle: rotating the key and
            // restarting the server must not leave the poller holding the
            // old key (health stays green, /slots and /metrics 401).
            let api_key = eff.validate_api_key().ok().flatten();
            let healthy =
                http_get(&eff.host, eff.port, "/health", api_key.as_deref()).is_some();
            let mut poll = Poll {
                healthy,
                rates: Rates::default(),
                slots: Vec::new(),
                requests_processing: 0.0,
                kv_cache_usage: 0.0,
            };
            if healthy {
                if let Some(text) = http_get(&eff.host, eff.port, "/metrics", api_key.as_deref()) {
                    let counters = parse_metrics(&text);
                    poll.requests_processing = counters.requests_processing;
                    poll.kv_cache_usage = counters.kv_cache_usage;
                    poll.rates = tracker.update(counters);
                }
                if let Some(text) = http_get(&eff.host, eff.port, "/slots", api_key.as_deref()) {
                    poll.slots = parse_slots(&text);
                }
            }
            if tx.send(poll).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    rx
}

pub fn run(cfg: Config) -> Result<(), String> {
    let names = cfg.profile_names();
    let mut profile_idx = cfg
        .default_profile
        .as_ref()
        .and_then(|d| names.iter().position(|n| n == d))
        .unwrap_or(0);
    let mut eff = cfg.effective(Some(&names[profile_idx]))?;
    let log: LogLines = new_log();
    let mut server: Option<ServerProcess> = None;
    let mut status = "stopped — press s to start".to_string();
    let mut poll_rx = spawn_poller(eff.clone());
    let mut latest = Poll {
        healthy: false,
        rates: Rates::default(),
        slots: Vec::new(),
        requests_processing: 0.0,
        kv_cache_usage: 0.0,
    };

    enable_raw_mode().map_err(|e| e.to_string())?;
    stdout().execute(EnterAlternateScreen).map_err(|e| e.to_string())?;
    let mut terminal = Terminal::new(ratatui::backend::CrosstermBackend::new(stdout()))
        .map_err(|e| e.to_string())?;

    let result = (|| -> Result<(), String> {
        loop {
            while let Ok(poll) = poll_rx.try_recv() {
                // Server idle => any reply still pending is finished:
                // finalize it into its one bar.
                let idle = poll.healthy
                    && poll.requests_processing == 0.0
                    && poll.slots.iter().all(|s| !s.processing);
                if idle {
                    if let Ok(mut state) = log.lock() {
                        state.bars.finish_all();
                    }
                }
                latest = poll;
            }
            let running = server.as_mut().map(|s| s.is_running()).unwrap_or(false);
            if server.is_some() && !running {
                server = None;
                status = "server exited — see log".into();
            }
            let uptime = server
                .as_ref()
                .map(|s| format!("{}s", s.started_at.elapsed().as_secs()))
                .unwrap_or_else(|| "-".into());

            terminal
                .draw(|frame| {
                    let rows = Layout::default()
                        .direction(Direction::Vertical)
                        .constraints([
                            Constraint::Length(5),
                            Constraint::Length(12),
                            Constraint::Length(5),
                            Constraint::Min(5),
                            Constraint::Length(1),
                        ])
                        .split(frame.area());

                    let health = if latest.healthy { "healthy" } else if running { "starting" } else { "down" };
                    let status_text = vec![
                        Line::from(vec![
                            Span::styled("model ", Style::default().fg(Color::Cyan)),
                            Span::raw(format!("{}  ", eff.alias)),
                            Span::styled("profile ", Style::default().fg(Color::Cyan)),
                            Span::raw(format!("{}  ", eff.profile_name)),
                            Span::styled("port ", Style::default().fg(Color::Cyan)),
                            Span::raw(format!("{}  ", eff.port)),
                            Span::styled("health ", Style::default().fg(Color::Cyan)),
                            Span::raw(format!("{health}  ")),
                            Span::styled("uptime ", Style::default().fg(Color::Cyan)),
                            Span::raw(uptime.clone()),
                        ]),
                        Line::from(format!(
                            "gen {:.1} tok/s   prompt {:.1} tok/s   processing {:.0}   kv cache {:.0}%",
                            latest.rates.gen_tok_s,
                            latest.rates.prompt_tok_s,
                            latest.requests_processing,
                            latest.kv_cache_usage * 100.0
                        )),
                        Line::from(status.clone()),
                    ];
                    frame.render_widget(
                        Paragraph::new(status_text).block(Block::default().borders(Borders::ALL).title(" llama-tui ")),
                        rows[0],
                    );

                    // One bar per finished reply (final tg tok/s),
                    // aggregated from print_timing lines by task id.
                    // Bars stay put instead of scrolling off screen;
                    // only as many as fit are shown, newest last.
                    let reply_bars: Vec<(String, u64)> = log.lock()
                        .map(|state| {
                            let fit = ((rows[1].width.saturating_sub(2)) / 5).max(1) as usize;
                            let bars = state.bars.bars();
                            bars.iter()
                                .skip(bars.len().saturating_sub(fit))
                                .map(|b| (format!("{:.1}", b.tg), (b.tg * 10.0).round() as u64))
                                .collect()
                        })
                        .unwrap_or_default();
                    let block = Block::default().borders(Borders::ALL)
                        .title(" gen tok/s per reply ");
                    if reply_bars.is_empty() {
                        frame.render_widget(
                            Paragraph::new("waiting for first reply to finish...")
                                .block(block),
                            rows[1],
                        );
                    } else {
                        let data: Vec<(&str, u64)> = reply_bars
                            .iter()
                            .map(|(label, value)| (label.as_str(), *value))
                            .collect();
                        let max = data.iter().map(|d| d.1).max().unwrap_or(100) * 6 / 5;
                        let chart = BarChart::default()
                            .block(block)
                            .bar_width(4)
                            .bar_gap(1)
                            .bar_style(Style::default().fg(Color::Green))
                            .value_style(Style::default().fg(Color::Green))
                            .label_style(Style::default().fg(Color::Gray))
                            .max(max.max(10))
                            .data(&data[..]);
                        frame.render_widget(chart, rows[1]);
                    }

                    let slots_text = if latest.slots.is_empty() {
                        "no slot data (server down or /slots off)".to_string()
                    } else {
                        latest.slots.iter()
                            .map(|s| format!("slot {} {} ctx {}", s.id,
                                if s.processing { "BUSY" } else { "idle" }, s.n_ctx))
                            .collect::<Vec<_>>().join("\n")
                    };
                    frame.render_widget(
                        Paragraph::new(slots_text).block(Block::default().borders(Borders::ALL).title(" slots ")),
                        rows[2],
                    );

                    let log_text = log.lock()
                        .map(|state| {
                            let lines = &state.lines;
                            let skip = lines.len().saturating_sub(20);
                            lines.iter().skip(skip).cloned().collect::<Vec<_>>().join("\n")
                        })
                        .unwrap_or_default();
                    frame.render_widget(
                        Paragraph::new(log_text)
                            .block(Block::default().borders(Borders::ALL).title(" log "))
                            .wrap(Wrap { trim: false }),
                        rows[3],
                    );

                    frame.render_widget(
                        Paragraph::new("s start  x stop  r restart  p profile  q quit"),
                        rows[4],
                    );
                })
                .map_err(|e| e.to_string())?;

            if event::poll(Duration::from_millis(100)).map_err(|e| e.to_string())? {
                if let Event::Key(key) = event::read().map_err(|e| e.to_string())? {
                    if key.kind != KeyEventKind::Press {
                        continue;
                    }
                    match key.code {
                        KeyCode::Char('q') => break,
                        KeyCode::Char('s') => {
                            if server.is_none() {
                                match spawn_server(&eff, &log) {
                                    Ok(s) => { server = Some(s); status = "started".into(); }
                                    Err(e) => { status = e.clone(); push_log(&log, e); }
                                }
                            }
                        }
                        KeyCode::Char('x') => {
                            if let Some(mut s) = server.take() {
                                s.stop();
                                status = "stopped".into();
                            }
                        }
                        KeyCode::Char('r') => {
                            if let Some(mut s) = server.take() { s.stop(); }
                            match spawn_server(&eff, &log) {
                                Ok(s) => { server = Some(s); status = "restarted".into(); }
                                Err(e) => { status = e.clone(); push_log(&log, e); }
                            }
                        }
                        KeyCode::Char('p') => {
                            if server.is_some() {
                                status = "stop server before switching profile".into();
                            } else {
                                profile_idx = (profile_idx + 1) % names.len();
                                eff = cfg.effective(Some(&names[profile_idx]))?;
                                poll_rx = spawn_poller(eff.clone());
                                status = format!("profile {}", eff.profile_name);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    })();

    if let Some(mut s) = server.take() {
        s.stop();
    }
    disable_raw_mode().ok();
    stdout().execute(LeaveAlternateScreen).ok();
    result
}
