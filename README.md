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

Panels: status (model/profile/port/health/uptime, live gen/prompt tok/s
from `/metrics`), a bar chart with one bar per finished reply (final
generation tok/s, aggregated from the server log print_timing lines by
task id, so the many timing updates during one reply make a single bar
that stays on screen), slots (from `/slots`), and the llama-server
log tail (also appended to `log_file`).

Keys: `s` start, `x` stop, `r` restart, `p` switch profile (server
stopped), `q` quit (stops a server the TUI started).

Polling `/health`, `/metrics`, and `/slots` is best-effort: missing
endpoints show as down/no-data instead of crashing. Set `metrics = false`
or `slots = false` in config if your llama-server build lacks those flags.

## Build and install (Windows)

From the repo folder, run:

```
build-install.bat
```

That builds the release exe and copies it to `D:\llama\llama-tui.exe`.
It also copies `llama-tui.example.toml` to `D:\llama\llama-tui.toml`
only when no config exists there — an existing config is never
overwritten. If the copy fails because llama-tui is running and the
exe is locked, close the TUI and rerun the script. Add `--pause` to
keep the window open at the end:

```
build-install.bat --pause
```

After installing, set up autostart once from `D:\llama`:

```
cd /d D:\llama
llama-tui.exe install-task
llama-tui.exe status
```

## Autostart (Windows)

`llama-tui install-task` registers a Windows Scheduled Task named
`llama-tui` that runs `llama-tui start` at logon, so llama-server itself
comes up after a reboot with no window and no `s` press. The config is
read from `llama-tui.toml` beside the exe, same as a manual start.

Note: this is logon, not boot — the server starts when you sign in to
Windows, not before. Nothing runs while the machine sits at the login
screen.

Setup and check, from a terminal in the folder with `llama-tui.exe`:

```
llama-tui install-task              # register the task (rerun to update it)
schtasks /Query /TN llama-tui       # verify the task exists
schtasks /Run /TN llama-tui         # test it now without rebooting
llama-tui status                    # should report healthy once loaded
llama-tui uninstall-task            # remove the task
```

If you registered the task with an older build (which opened the TUI
instead of starting the server), just run `llama-tui install-task`
again — it overwrites the task action.

## Desktop icon (Windows)

The llama icon (`assets/llama-tui.ico`, PNG in `assets/llama-tui.png`) is
embedded in `llama-tui.exe` at build time, so Explorer and shortcuts show
it automatically.

Desktop shortcut: right-click `D:\llama\llama-tui.exe` → Send to →
Desktop (create shortcut). It opens the TUI; press `s` to start the
server, or rely on the autostart task above. If an old shortcut shows a
blank icon, delete and recreate it after rebuilding.
