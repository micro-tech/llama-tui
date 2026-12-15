use crate::config::Effective;
use crate::metrics::ReplyBars;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Server log lines plus the per-reply bars aggregated from them.
/// Every line is fed to the aggregator on arrival, so print_timing
/// lines become one bar per reply even after they scroll out of the
/// 500-line log buffer.
#[derive(Default)]
pub struct LogState {
    pub lines: VecDeque<String>,
    pub bars: ReplyBars,
}

pub type LogLines = Arc<Mutex<LogState>>;

pub fn new_log() -> LogLines {
    Arc::new(Mutex::new(LogState {
        lines: VecDeque::with_capacity(500),
        bars: ReplyBars::new(),
    }))
}

pub fn push_log(log: &LogLines, line: String) {
    if let Ok(mut state) = log.lock() {
        state.bars.observe_line(&line);
        if state.lines.len() >= 500 {
            state.lines.pop_front();
        }
        state.lines.push_back(line);
    }
}

pub struct ServerProcess {
    pub child: Child,
    pub started_at: Instant,
}

impl ServerProcess {
    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
    pub fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// True if something already listens on host:port.
pub fn port_in_use(host: &str, port: u16) -> bool {
    let bind_host = if host == "0.0.0.0" { "127.0.0.1" } else { host };
    TcpListener::bind((bind_host, port)).is_err()
}

pub fn spawn_server(eff: &Effective, log: &LogLines) -> Result<ServerProcess, String> {
    eff.validate_api_key()?;
    if port_in_use(&eff.host, eff.port) {
        return Err(format!("port {} already in use", eff.port));
    }
    let mut cmd = Command::new(&eff.server_path);
    cmd.args(eff.server_args())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn {}: {e}", eff.server_path))?;
    let log_file = Arc::new(Mutex::new(
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&eff.log_file)
            .ok(),
    ));
    for stream in [child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>),
                   child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>)]
        .into_iter()
        .flatten()
    {
        let log = log.clone();
        let log_file = log_file.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stream).lines() {
                let Ok(line) = line else { break };
                if let Ok(mut f) = log_file.lock() {
                    if let Some(f) = f.as_mut() {
                        let _ = writeln!(f, "{line}");
                    }
                }
                push_log(&log, line);
            }
        });
    }
    push_log(log, format!("started {} (profile {})", eff.alias, eff.profile_name));
    Ok(ServerProcess { child, started_at: Instant::now() })
}

/// Minimal HTTP/1.1 GET against llama-server; None on any failure.
pub fn http_get(host: &str, port: u16, path: &str, api_key: Option<&str>) -> Option<String> {
    let connect_host = if host == "0.0.0.0" { "127.0.0.1" } else { host };
    let addr = format!("{connect_host}:{port}");
    let mut stream = TcpStream::connect_timeout(
        &addr.parse().ok()?,
        Duration::from_millis(400),
    )
    .ok()?;
    stream.set_read_timeout(Some(Duration::from_millis(800))).ok()?;
    let mut req = format!(
        "GET {path} HTTP/1.1\r\nHost: {connect_host}\r\nConnection: close\r\n"
    );
    if let Some(key) = api_key {
        req.push_str(&format!("Authorization: Bearer {key}\r\n"));
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).ok()?;
    let mut raw = String::new();
    stream.read_to_string(&mut raw).ok()?;
    let (head, body) = raw.split_once("\r\n\r\n")?;
    if !head.contains(" 200") {
        return None;
    }
    Some(dechunk(body))
}

fn dechunk(body: &str) -> String {
    // llama-server normally sends Content-Length; handle chunked just in case.
    let mut out = String::new();
    let mut rest = body;
    loop {
        let Some((size_line, after)) = rest.split_once("\r\n") else {
            return if out.is_empty() { body.to_string() } else { out };
        };
        let Ok(size) = usize::from_str_radix(size_line.trim(), 16) else {
            return if out.is_empty() { body.to_string() } else { out };
        };
        if size == 0 {
            return out;
        }
        if after.len() < size {
            out.push_str(after);
            return out;
        }
        out.push_str(&after[..size]);
        rest = after[size..].strip_prefix("\r\n").unwrap_or(&after[size..]);
    }
}

/// schtasks arguments for autostart at logon (Windows). The task runs
/// the headless `start` subcommand so llama-server comes up on its own
/// after reboot/logon — no TUI window, no `s` press. Config is read
/// from beside the exe (see `default_config_path`).
pub fn install_task_args(exe_path: &str) -> Vec<String> {
    vec![
        "/Create".into(),
        "/TN".into(), "llama-tui".into(),
        "/TR".into(), format!("\"{exe_path}\" start"),
        "/SC".into(), "ONLOGON".into(),
        "/F".into(),
    ]
}

pub fn uninstall_task_args() -> Vec<String> {
    vec!["/Delete".into(), "/TN".into(), "llama-tui".into(), "/F".into()]
}

pub fn run_schtasks(args: &[String]) -> Result<String, String> {
    if !cfg!(windows) {
        return Err("install-task/uninstall-task are Windows-only (schtasks)".into());
    }
    let out = Command::new("schtasks")
        .args(args)
        .output()
        .map_err(|e| format!("schtasks: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() {
        Ok(text)
    } else {
        Err(format!(
            "schtasks failed: {} {}",
            text,
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_args_shape() {
        let args = install_task_args(r"D:\llama\llama-tui.exe");
        assert!(args.iter().any(|a| a == "ONLOGON"));
        // Task action must start the server headless, not open the TUI:
        // quoted exe path plus the `start` subcommand.
        let tr = args.windows(2).find(|w| w[0] == "/TR").map(|w| w[1].as_str());
        assert_eq!(tr, Some(r#""D:\llama\llama-tui.exe" start"#));
        assert!(uninstall_task_args().iter().any(|a| a == "/Delete"));
    }

    #[test]
    fn task_args_quote_path_with_spaces() {
        let args = install_task_args(r"C:\Program Files\llama-tui\llama-tui.exe");
        let tr = args.windows(2).find(|w| w[0] == "/TR").map(|w| w[1].as_str());
        assert_eq!(tr, Some(r#""C:\Program Files\llama-tui\llama-tui.exe" start"#));
    }

    #[test]
    fn dechunk_passthrough_and_chunked() {
        assert_eq!(dechunk("hello"), "hello");
        assert_eq!(dechunk("5\r\nhello\r\n0\r\n\r\n"), "hello");
    }
}
