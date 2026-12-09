# llama-tui

Lite Rust terminal UI that launches and monitors `llama-server`.
Replaces the PowerShell start script: no execution-policy dance, settings
live in a TOML config beside the exe.

## Use

Copy `llama-tui.example.toml` to `llama-tui.toml` beside `llama-tui.exe`
and edit paths/model/port. The API key file must hold a real key — a
placeholder key is refused at start.

```
llama-tui                 # TUI
llama-tui start           # headless start (pid file beside config)
llama-tui stop
llama-tui status
llama-tui restart
llama-tui --profile gemma start
llama-tui install-task    # autostart at Windows logon (Scheduled Task)
llama-tui uninstall-task
```

## TUI

Panels: status (model/profile/port/health/uptime), live tok/s line graph
(generation + prompt, from `/metrics` direct rate gauges when present,
otherwise counter deltas), slots (from `/slots`), and the llama-server
log tail (also appended to `log_file`).

Keys: `s` start, `x` stop, `r` restart, `p` switch profile (server
stopped), `q` quit (stops a server the TUI started).

Polling `/health`, `/metrics`, and `/slots` is best-effort: missing
endpoints show as down/no-data instead of crashing. Set `metrics = false`
or `slots = false` in config if your llama-server build lacks those flags.

## Autostart

`llama-tui install-task` registers a Windows Scheduled Task named
`llama-tui` that launches the TUI at logon, so llama-server is one `s`
press away — or point the task at `llama-tui start` by editing the task
action if you want the server itself up with no window.
