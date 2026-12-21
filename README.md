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

## llama-server flags (Gemma 4 26B-A4B MoE on RTX 3060 12 GB + 64 GB RAM)

Two flags have dedicated config keys; everything else goes in
`extra_args` (top-level or per-profile — a profile's `extra_args`
replaces the base list, it does not append):

- `gpu_layers = 99` → `-ngl 99`
- `ctx_size = 32768` → `-c 32768`

Example profile:

```toml
[profiles.abliterated]
model = 'D:\llama\models\Huihui-gemma-4-26B-A4B-it-abliterated-UD-Q4_K_M.gguf'
alias = 'gemma-4-26B-A4B-it-UD-Q4_K_M'
gpu_layers = 99
ctx_size = 32768
extra_args = ['-ncmoe', '20', '-fa', 'on', '-ctk', 'q8_0', '-ctv', 'q8_0',
              '--jinja', '--temp', '1.0', '--top-k', '64', '--top-p', '0.95',
              '--min-p', '0.0', '--repeat-penalty', '1.0']
```

### What each flag does on this rig

- `-ngl 99 -cmoe`: loads all attention layers, embeddings, and the KV
  cache into RTX 3060 VRAM while keeping the routed MoE expert weights
  in system RAM. (If your llama.cpp build prefers the long flag or
  regex, `--cpu-moe` or `-ot ".ffn_.*_exps.=CPU"` does the same job.)
- `-fa on -ctk q8_0 -ctv q8_0`: turns on Flash Attention and quantizes
  the KV cache to 8-bit, keeping context memory small and fast without
  noticeable quality loss.
- `-c 32768`: 32K context window with plenty of VRAM headroom on 12 GB
  (bump `ctx_size` to 65536 once you confirm free VRAM in Task Manager
  or `nvidia-smi`).
- `--jinja`: enables Gemma 4's native chat template and tool-calling
  format.
- `--temp 1.0 --top-k 64 --top-p 0.95 --min-p 0.0 --repeat-penalty 1.0`:
  Gemma 4's baseline sampling settings from the model card (via
  r/LocalLLaMA).

### Optional speed & quality tweaks

- **Pull more experts onto VRAM:** with 12 GB VRAM and `-cmoe` using
  only a few GB for attention and KV cache, swap `-cmoe` for
  `--n-cpu-moe N` (short `-ncmoe N`; start around 20 and lower N until
  VRAM sits near ~10.5–11 GB) so the remaining layers' experts run
  directly on the RTX 3060. This is the current setup: `-ncmoe 20`.
- **Step up to Q5_K_M or Q6_K:** because 64 GB RAM holds the routed
  experts easily, there is room to jump to Q5_K_M (~19.1 GB) or Q6_K
  (~22.6 GB) from
  `SevenOfNine/Gemma-4-26B-A4B-It-Abliterated-GGUF` for higher
  precision at a slight system-RAM bandwidth cost.
- **Clean thinking output:** to separate reasoning tokens from the
  final reply, add `--reasoning-format deepseek --reasoning on` to
  `extra_args`.

If you hit VRAM spikes or want to dial in token speed, compare the
TUI's tok/s bars against VRAM usage from `nvidia-smi` and tune
`--n-cpu-moe` and batch size (`-b` / `-ub`) from there.
