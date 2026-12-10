mod config;
mod metrics;
mod server;
mod tui;

use config::{default_config_path, Config};
use server::{http_get, install_task_args, new_log, run_schtasks, spawn_server, uninstall_task_args};
use std::path::PathBuf;

fn pid_path() -> PathBuf {
    default_config_path().with_file_name("llama-tui.pid")
}

fn main() {
    if let Err(e) = run() {
        eprintln!("llama-tui: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut config_path = default_config_path();
    let mut profile: Option<String> = None;
    let mut cmd = "tui".to_string();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                i += 1;
                config_path = PathBuf::from(args.get(i).ok_or("--config needs a path")?);
            }
            "--profile" => {
                i += 1;
                profile = Some(args.get(i).ok_or("--profile needs a name")?.clone());
            }
            "--help" | "-h" => {
                println!("llama-tui [tui|start|stop|status|restart|install-task|uninstall-task] [--config PATH] [--profile NAME]");
                return Ok(());
            }
            other => cmd = other.to_string(),
        }
        i += 1;
    }

    let cfg = Config::load(&config_path)?;
    let eff = cfg.effective(profile.as_deref())?;

    match cmd.as_str() {
        "tui" => tui::run(cfg),
        "start" => {
            let log = new_log();
            let proc = spawn_server(&eff, &log)?;
            std::fs::write(pid_path(), proc.child.id().to_string())
                .map_err(|e| format!("write pid file: {e}"))?;
            println!("llama-server started pid {} on port {}", proc.child.id(), eff.port);
            // Detach: dropping Child does not kill it.
            std::mem::forget(proc);
            Ok(())
        }
        "stop" => {
            let pid = std::fs::read_to_string(pid_path())
                .map_err(|_| "no pid file; server not started by llama-tui start".to_string())?;
            let pid = pid.trim();
            let status = if cfg!(windows) {
                std::process::Command::new("taskkill")
                    .args(["/PID", pid, "/T", "/F"])
                    .status()
            } else {
                std::process::Command::new("kill").arg(pid).status()
            }
            .map_err(|e| format!("kill {pid}: {e}"))?;
            let _ = std::fs::remove_file(pid_path());
            if status.success() {
                println!("stopped pid {pid}");
                Ok(())
            } else {
                Err(format!("could not stop pid {pid}"))
            }
        }
        "status" => {
            let key = eff.validate_api_key().ok().flatten();
            let healthy = http_get(&eff.host, eff.port, "/health", key.as_deref()).is_some();
            println!(
                "{} port {} profile {}",
                if healthy { "healthy" } else { "down" },
                eff.port,
                eff.profile_name
            );
            if healthy { Ok(()) } else { Err("server down".into()) }
        }
        "restart" => {
            let _ = run_cmd_stop();
            let log = new_log();
            let proc = spawn_server(&eff, &log)?;
            std::fs::write(pid_path(), proc.child.id().to_string())
                .map_err(|e| format!("write pid file: {e}"))?;
            println!("llama-server restarted pid {}", proc.child.id());
            std::mem::forget(proc);
            Ok(())
        }
        "install-task" => {
            let exe = std::env::current_exe()
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .to_string();
            println!("{}", run_schtasks(&install_task_args(&exe))?);
            println!("autostart task llama-tui registered (runs start at logon)");
            Ok(())
        }
        "uninstall-task" => {
            println!("{}", run_schtasks(&uninstall_task_args())?);
            println!("autostart task llama-tui removed");
            Ok(())
        }
        other => Err(format!("unknown command: {other} (try --help)")),
    }
}

fn run_cmd_stop() -> Result<(), String> {
    let pid = std::fs::read_to_string(pid_path()).map_err(|e| e.to_string())?;
    let pid = pid.trim().to_string();
    if cfg!(windows) {
        std::process::Command::new("taskkill")
            .args(["/PID", &pid, "/T", "/F"])
            .status()
            .map_err(|e| e.to_string())?;
    } else {
        std::process::Command::new("kill")
            .arg(&pid)
            .status()
            .map_err(|e| e.to_string())?;
    }
    let _ = std::fs::remove_file(pid_path());
    Ok(())
}
