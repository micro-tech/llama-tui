use std::collections::{HashMap, HashSet, VecDeque};
use std::time::Instant;

/// Counters and direct rate gauges scraped from llama-server /metrics
/// (Prometheus text).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Counters {
    pub prompt_tokens: f64,
    pub predicted_tokens: f64,
    pub prompt_seconds: f64,
    pub predicted_seconds: f64,
    /// Direct prompt tok/s gauge, when the server exposes it.
    pub prompt_tok_s_gauge: f64,
    /// Direct generation tok/s gauge, when the server exposes it.
    pub predicted_tok_s_gauge: f64,
    pub requests_processing: f64,
    pub kv_cache_usage: f64,
}

pub fn parse_metrics(text: &str) -> Counters {
    let mut map: HashMap<String, f64> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // name{labels} value  |  name value
        let Some((name_part, value_part)) = line.rsplit_once(char::is_whitespace) else {
            continue;
        };
        let name = name_part.split('{').next().unwrap_or(name_part).trim();
        if let Ok(v) = value_part.trim().parse::<f64>() {
            *map.entry(name.to_string()).or_insert(0.0) += v;
        }
    }
    let get = |keys: &[&str]| keys.iter().find_map(|k| map.get(*k)).copied().unwrap_or(0.0);
    Counters {
        prompt_tokens: get(&["llamacpp:prompt_tokens_total", "llama_prompt_tokens_total"]),
        predicted_tokens: get(&["llamacpp:tokens_predicted_total", "llama_tokens_predicted_total"]),
        prompt_seconds: get(&["llamacpp:prompt_seconds_total", "llama_prompt_seconds_total"]),
        predicted_seconds: get(&["llamacpp:tokens_predicted_seconds_total", "llama_tokens_predicted_seconds_total"]),
        prompt_tok_s_gauge: get(&["llamacpp:prompt_tokens_seconds", "llama_prompt_tokens_seconds"]),
        predicted_tok_s_gauge: get(&["llamacpp:predicted_tokens_seconds", "llama_predicted_tokens_seconds"]),
        requests_processing: get(&["llamacpp:requests_processing", "llama_requests_processing"]),
        kv_cache_usage: get(&["llamacpp:kv_cache_usage_ratio", "llama_kv_cache_usage_ratio"]),
    }
}

/// Rates derived between two scrapes.
#[derive(Debug, Clone, Copy, Default)]
pub struct Rates {
    pub prompt_tok_s: f64,
    pub gen_tok_s: f64,
}

pub struct RateTracker {
    prev: Option<(Counters, Instant)>,
    pub last: Rates,
}

impl RateTracker {
    pub fn new() -> Self {
        Self { prev: None, last: Rates::default() }
    }

    pub fn update(&mut self, now_counters: Counters) -> Rates {
        let now = Instant::now();
        // Direct gauges are usable on the first scrape; counter rates need
        // a previous scrape. Live counter deltas can also stay at zero
        // while generation is running, so gauges win whenever present.
        self.last = gauge_rates(&now_counters);
        if let Some((prev, prev_at)) = &self.prev {
            let dt = now.duration_since(*prev_at).as_secs_f64();
            self.last = rates_between(prev, &now_counters, dt);
        }
        self.prev = Some((now_counters, now));
        self.last
    }
}

fn gauge_rates(now: &Counters) -> Rates {
    Rates {
        prompt_tok_s: if now.prompt_tok_s_gauge > 0.0 {
            now.prompt_tok_s_gauge
        } else {
            0.0
        },
        gen_tok_s: if now.predicted_tok_s_gauge > 0.0 {
            now.predicted_tok_s_gauge
        } else {
            0.0
        },
    }
}

/// tok/s from direct gauges when present, otherwise counter deltas.
/// Counter rate uses tokens/seconds deltas, then wall-clock dt.
pub fn rates_between(prev: &Counters, now: &Counters, dt_secs: f64) -> Rates {
    let rate = |gauge: f64, tok_delta: f64, sec_delta: f64| -> f64 {
        if gauge > 0.0 {
            return gauge;
        }
        if tok_delta <= 0.0 {
            return 0.0;
        }
        if sec_delta > 0.001 {
            tok_delta / sec_delta
        } else if dt_secs > 0.001 {
            tok_delta / dt_secs
        } else {
            0.0
        }
    };
    Rates {
        prompt_tok_s: rate(
            now.prompt_tok_s_gauge,
            now.prompt_tokens - prev.prompt_tokens,
            now.prompt_seconds - prev.prompt_seconds,
        ),
        gen_tok_s: rate(
            now.predicted_tok_s_gauge,
            now.predicted_tokens - prev.predicted_tokens,
            now.predicted_seconds - prev.predicted_seconds,
        ),
    }
}

#[derive(Debug, Clone, Default)]
pub struct SlotInfo {
    pub id: i64,
    pub processing: bool,
    pub n_ctx: i64,
}

pub fn parse_slots(text: &str) -> Vec<SlotInfo> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(text) else {
        return Vec::new();
    };
    let Some(arr) = value.as_array() else { return Vec::new() };
    arr.iter()
        .map(|s| SlotInfo {
            id: s.get("id").and_then(|v| v.as_i64()).unwrap_or(0),
            processing: s.get("is_processing").and_then(|v| v.as_bool()).unwrap_or(false),
            n_ctx: s.get("n_ctx").and_then(|v| v.as_i64()).unwrap_or(0),
        })
        .collect()
}


/// One finished reply: the final generation rate for a single task.
/// The chart draws exactly one bar per reply, however many
/// `print_timing` lines llama-server emitted while it ran.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReplyBar {
    pub task: i64,
    pub n_gen: i64,
    pub tg: f64,
}

#[derive(Debug, Clone, Copy)]
struct Timing {
    task: i64,
    n_gen: i64,
    tg: f64,
}

/// Parse a llama-server timing line, e.g.
/// `... I slot print_timing: id  2 | task 1131329 | n_gen = 709, tg = 28.76 t/s, tg_3s = 28.65 t/s`
fn parse_print_timing(line: &str) -> Option<Timing> {
    if !line.contains("print_timing") {
        return None;
    }
    let after = |key: &str| -> Option<&str> {
        let start = line.find(key)? + key.len();
        Some(line[start..].trim_start_matches([' ', '=']))
    };
    let num = |key: &str| -> Option<f64> {
        let rest = after(key)?;
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
            .unwrap_or(rest.len());
        rest[..end].parse().ok()
    };
    Some(Timing {
        task: num("task")? as i64,
        n_gen: num("n_gen")? as i64,
        // "tg =" — the space keeps this from matching tg_3s.
        tg: num("tg =")?,
    })
}

/// Task id from a `slot release:` line, when a reply finishes.
fn parse_release_task(line: &str) -> Option<i64> {
    if !line.contains("slot release") {
        return None;
    }
    let rest = &line[line.find("task")? + 4..];
    let rest = rest.trim_start_matches([' ', '=']);
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '-'))
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// Aggregates `print_timing` lines by task id into one bar per reply.
/// A reply is finalized by its `slot release` line, by a newer task
/// starting, or by `finish_all` when the server goes idle — whichever
/// comes first. Timing lines for an already-finalized task are ignored,
/// so a reply can never produce a second bar. Bars stay put (newest
/// last, capped) instead of scrolling away like the old line chart.
#[derive(Debug, Default)]
pub struct ReplyBars {
    pending: Vec<Timing>,
    done: VecDeque<ReplyBar>,
    finalized: HashSet<i64>,
}

pub const MAX_REPLY_BARS: usize = 60;

impl ReplyBars {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bars(&self) -> &VecDeque<ReplyBar> {
        &self.done
    }

    pub fn observe_line(&mut self, line: &str) {
        if let Some(task) = parse_release_task(line) {
            self.finish(task);
            return;
        }
        let Some(t) = parse_print_timing(line) else { return };
        if self.finalized.contains(&t.task) {
            return;
        }
        // A newer task means any older pending reply is over.
        let older: Vec<i64> = self
            .pending
            .iter()
            .map(|p| p.task)
            .filter(|&task| task < t.task)
            .collect();
        for task in older {
            self.finish(task);
        }
        match self.pending.iter_mut().find(|p| p.task == t.task) {
            Some(p) => *p = t,
            None => self.pending.push(t),
        }
    }

    /// Finalize every pending reply (server idle / all slots free).
    pub fn finish_all(&mut self) {
        let tasks: Vec<i64> = self.pending.iter().map(|p| p.task).collect();
        for task in tasks {
            self.finish(task);
        }
    }

    fn finish(&mut self, task: i64) {
        let Some(pos) = self.pending.iter().position(|p| p.task == task) else {
            return;
        };
        let t = self.pending.remove(pos);
        self.finalized.insert(task);
        if t.tg > 0.0 {
            self.done.push_back(ReplyBar { task: t.task, n_gen: t.n_gen, tg: t.tg });
            while self.done.len() > MAX_REPLY_BARS {
                self.done.pop_front();
            }
        }
        // Keep the finalized set bounded; task ids only grow.
        if self.finalized.len() > 4096 {
            let keep_from = task - 1024;
            self.finalized.retain(|&id| id >= keep_from);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_prometheus_metrics() {
        let text = "# HELP x\nllamacpp:prompt_tokens_total 1000\nllamacpp:tokens_predicted_total 500\nllamacpp:tokens_predicted_seconds_total 10.5\nllamacpp:requests_processing 1\n";
        let c = parse_metrics(text);
        assert_eq!(c.prompt_tokens, 1000.0);
        assert_eq!(c.predicted_tokens, 500.0);
        assert_eq!(c.requests_processing, 1.0);
    }

    #[test]
    fn parses_direct_rate_gauges_from_realistic_metrics() {
        let text = concat!(
            "# HELP llamacpp:prompt_tokens_total Number of prompt tokens processed.\n",
            "# TYPE llamacpp:prompt_tokens_total counter\n",
            "llamacpp:prompt_tokens_total 12345\n",
            "# HELP llamacpp:prompt_tokens_seconds Average prompt throughput in tokens/s.\n",
            "# TYPE llamacpp:prompt_tokens_seconds gauge\n",
            "llamacpp:prompt_tokens_seconds 42.25\n",
            "# HELP llamacpp:tokens_predicted_total Number of generation tokens processed.\n",
            "# TYPE llamacpp:tokens_predicted_total counter\n",
            "llamacpp:tokens_predicted_total 678\n",
            "# HELP llamacpp:predicted_tokens_seconds Average generation throughput in tokens/s.\n",
            "# TYPE llamacpp:predicted_tokens_seconds gauge\n",
            "llamacpp:predicted_tokens_seconds 3.53\n",
            "llamacpp:requests_processing 1\n",
            "llamacpp:kv_cache_usage_ratio 0.125\n",
        );
        let c = parse_metrics(text);
        assert_eq!(c.prompt_tokens, 12345.0);
        assert_eq!(c.predicted_tokens, 678.0);
        assert_eq!(c.prompt_tok_s_gauge, 42.25);
        assert_eq!(c.predicted_tok_s_gauge, 3.53);
        assert_eq!(c.kv_cache_usage, 0.125);
    }

    #[test]
    fn gauge_wins_when_counter_deltas_are_zero() {
        let prev = Counters {
            prompt_tokens: 1000.0,
            predicted_tokens: 500.0,
            ..Default::default()
        };
        let now = Counters {
            prompt_tok_s_gauge: 42.25,
            predicted_tok_s_gauge: 3.53,
            ..prev.clone()
        };
        let r = rates_between(&prev, &now, 0.5);
        assert_eq!(r.prompt_tok_s, 42.25);
        assert_eq!(r.gen_tok_s, 3.53);

        // Also usable immediately, before a second scrape exists.
        let mut tracker = RateTracker::new();
        let first = tracker.update(now);
        assert_eq!(first.gen_tok_s, 3.53);
    }

    #[test]
    fn zero_gauge_falls_back_to_counter_rate() {
        let prev = Counters {
            predicted_tokens: 100.0,
            predicted_seconds: 2.0,
            predicted_tok_s_gauge: 99.0,
            ..Default::default()
        };
        let now = Counters {
            predicted_tokens: 200.0,
            predicted_seconds: 4.0,
            predicted_tok_s_gauge: 0.0,
            ..Default::default()
        };
        let r = rates_between(&prev, &now, 5.0);
        assert!((r.gen_tok_s - 50.0).abs() < 0.01);
    }

    #[test]
    fn computes_rates() {
        let prev = Counters { predicted_tokens: 100.0, predicted_seconds: 2.0, ..Default::default() };
        let now = Counters { predicted_tokens: 200.0, predicted_seconds: 4.0, ..Default::default() };
        let r = rates_between(&prev, &now, 5.0);
        assert!((r.gen_tok_s - 50.0).abs() < 0.01);
        assert_eq!(r.prompt_tok_s, 0.0);
    }

    #[test]
    fn parses_slots() {
        let slots = parse_slots(r#"[{"id":0,"is_processing":true,"n_ctx":32768}]"#);
        assert_eq!(slots.len(), 1);
        assert!(slots[0].processing);
        assert!(parse_slots("not json").is_empty());
    }

    #[test]
    fn many_timing_lines_make_one_bar_per_reply() {
        // John's lines: 7 print_timing updates for one reply.
        let lines = [
            "4680.31.815.066 I slot print_timing: id  2 | task 1131329 | n_gen =    186, tg =  28.55 t/s, tg_3s =  28.63 t/s",
            "4680.34.842.665 I slot print_timing: id  2 | task 1131329 | n_gen =    273, tg =  28.61 t/s, tg_3s =  28.74 t/s",
            "4680.37.870.585 I slot print_timing: id  2 | task 1131329 | n_gen =    361, tg =  28.72 t/s, tg_3s =  29.06 t/s",
            "4680.40.897.855 I slot print_timing: id  2 | task 1131329 | n_gen =    448, tg =  28.72 t/s, tg_3s =  28.74 t/s",
            "4680.43.917.494 I slot print_timing: id  2 | task 1131329 | n_gen =    535, tg =  28.74 t/s, tg_3s =  28.81 t/s",
            "4680.46.947.436 I slot print_timing: id  2 | task 1131329 | n_gen =    623, tg =  28.78 t/s, tg_3s =  29.04 t/s",
            "4680.49.948.830 I slot print_timing: id  2 | task 1131329 | n_gen =    709, tg =  28.76 t/s, tg_3s =  28.65 t/s",
        ];
        let mut bars = ReplyBars::new();
        for line in lines {
            bars.observe_line(line);
        }
        assert!(bars.bars().is_empty(), "no bar until the reply finishes");
        bars.observe_line("4680.50.100 I slot release: id  2 | task 1131329 | stop processing: n_tokens = 900, truncated = 0");
        assert_eq!(bars.bars().len(), 1);
        let bar = bars.bars()[0];
        assert_eq!(bar.task, 1131329);
        assert_eq!(bar.n_gen, 709);
        assert!((bar.tg - 28.76).abs() < 0.001, "final tg, not tg_3s");
        // A late timing line for the same task must not add a second bar.
        bars.observe_line(lines[6]);
        bars.finish_all();
        assert_eq!(bars.bars().len(), 1);
    }

    #[test]
    fn next_reply_and_idle_finalize_previous() {
        let mut bars = ReplyBars::new();
        bars.observe_line("I slot print_timing: id 0 | task 10 | n_gen = 100, tg = 30.0 t/s, tg_3s = 31.0 t/s");
        bars.observe_line("I slot print_timing: id 1 | task 11 | n_gen = 50, tg = 20.0 t/s, tg_3s = 21.0 t/s");
        // Task 11 starting finalized task 10; task 11 still pending.
        assert_eq!(bars.bars().len(), 1);
        assert_eq!(bars.bars()[0].tg, 30.0);
        bars.finish_all();
        assert_eq!(bars.bars().len(), 2);
        assert_eq!(bars.bars()[1].tg, 20.0);
        bars.observe_line("unrelated log line");
        bars.finish_all();
        assert_eq!(bars.bars().len(), 2);
    }
}
