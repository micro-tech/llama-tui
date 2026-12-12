use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server_path: String,
    pub model: String,
    pub alias: String,
    pub host: String,
    pub port: u16,
    pub ctx_size: u32,
    pub gpu_layers: i32,
    pub threads: Option<u32>,
    pub api_key_file: Option<String>,
    pub extra_args: Vec<String>,
    pub log_file: String,
    pub metrics: bool,
    pub slots: bool,
    pub default_profile: Option<String>,
    pub profiles: BTreeMap<String, Profile>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub model: Option<String>,
    pub alias: Option<String>,
    pub ctx_size: Option<u32>,
    pub gpu_layers: Option<i32>,
    pub threads: Option<u32>,
    pub extra_args: Option<Vec<String>>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            server_path: r"D:\llama\llama-server.exe".into(),
            model: r"D:\llama\models\gemma-4-26B-A4B-it-UD-Q4_K_M.gguf".into(),
            alias: "gemma-4-26B-A4B-it-UD-Q4_K_M".into(),
            host: "0.0.0.0".into(),
            port: 8080,
            ctx_size: 32768,
            gpu_layers: 99,
            threads: None,
            api_key_file: Some(r"D:\llama\api-key.txt".into()),
            extra_args: Vec::new(),
            log_file: "llama-server.log".into(),
            metrics: true,
            slots: true,
            default_profile: None,
            profiles: BTreeMap::new(),
        }
    }
}

/// Effective settings after applying a profile over the base config.
#[derive(Debug, Clone, PartialEq)]
pub struct Effective {
    pub profile_name: String,
    pub server_path: String,
    pub model: String,
    pub alias: String,
    pub host: String,
    pub port: u16,
    pub ctx_size: u32,
    pub gpu_layers: i32,
    pub threads: Option<u32>,
    pub api_key_file: Option<String>,
    pub extra_args: Vec<String>,
    pub log_file: String,
    pub metrics: bool,
    pub slots: bool,
}

impl Config {
    pub fn load(path: &Path) -> Result<Config, String> {
        if !path.exists() {
            return Ok(Config::default());
        }
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("read {}: {e}", path.display()))?;
        toml::from_str(&text).map_err(|e| format!("parse {}: {e}", path.display()))
    }

    pub fn profile_names(&self) -> Vec<String> {
        let mut names = vec!["default".to_string()];
        names.extend(self.profiles.keys().cloned());
        names
    }

    pub fn effective(&self, profile: Option<&str>) -> Result<Effective, String> {
        let name = profile
            .map(str::to_string)
            .or_else(|| self.default_profile.clone())
            .unwrap_or_else(|| "default".into());
        let mut eff = Effective {
            profile_name: name.clone(),
            server_path: self.server_path.clone(),
            model: self.model.clone(),
            alias: self.alias.clone(),
            host: self.host.clone(),
            port: self.port,
            ctx_size: self.ctx_size,
            gpu_layers: self.gpu_layers,
            threads: self.threads,
            api_key_file: self.api_key_file.clone(),
            extra_args: self.extra_args.clone(),
            log_file: self.log_file.clone(),
            metrics: self.metrics,
            slots: self.slots,
        };
        if name != "default" {
            let p = self
                .profiles
                .get(&name)
                .ok_or_else(|| format!("unknown profile: {name}"))?;
            if let Some(v) = &p.model { eff.model = v.clone(); }
            if let Some(v) = &p.alias { eff.alias = v.clone(); }
            if let Some(v) = p.ctx_size { eff.ctx_size = v; }
            if let Some(v) = p.gpu_layers { eff.gpu_layers = v; }
            if p.threads.is_some() { eff.threads = p.threads; }
            if let Some(v) = &p.extra_args { eff.extra_args = v.clone(); }
        }
        Ok(eff)
    }
}

impl Effective {
    pub fn server_args(&self) -> Vec<String> {
        let mut args = vec![
            "-m".into(), self.model.clone(),
            "--alias".into(), self.alias.clone(),
            "--host".into(), self.host.clone(),
            "--port".into(), self.port.to_string(),
            "-c".into(), self.ctx_size.to_string(),
            "-ngl".into(), self.gpu_layers.to_string(),
        ];
        if let Some(t) = self.threads {
            args.push("--threads".into());
            args.push(t.to_string());
        }
        if let Some(f) = &self.api_key_file {
            args.push("--api-key-file".into());
            args.push(f.clone());
        }
        if self.metrics { args.push("--metrics".into()); }
        if self.slots { args.push("--slots".into()); }
        args.extend(self.extra_args.iter().cloned());
        args
    }

    /// Refuse to start with a missing/empty/placeholder API key file.
    pub fn validate_api_key(&self) -> Result<Option<String>, String> {
        let Some(file) = &self.api_key_file else { return Ok(None) };
        let key = std::fs::read_to_string(file)
            .map_err(|e| format!("api key file {file}: {e}"))?;
        let key = key.trim().to_string();
        let lower = key.to_lowercase();
        if key.is_empty()
            || lower.contains("placeholder")
            || lower.contains("changeme")
            || lower.contains("change-me")
            || lower.contains("example")
            || lower == "your-api-key"
        {
            return Err(format!("api key file {file} still holds a placeholder; put a real key in it"));
        }
        Ok(Some(key))
    }
}

/// Config lives beside the exe unless --config says otherwise.
pub fn default_config_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            return dir.join("llama-tui.toml");
        }
    }
    PathBuf::from("llama-tui.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_config_and_profile() {
        let cfg: Config = toml::from_str(
            r#"
            port = 9090
            [profiles.small]
            model = "small.gguf"
            alias = "small"
            ctx_size = 8192
            "#,
        ).unwrap();
        assert_eq!(cfg.port, 9090);
        let eff = cfg.effective(Some("small")).unwrap();
        assert_eq!(eff.model, "small.gguf");
        assert_eq!(eff.ctx_size, 8192);
        assert_eq!(eff.port, 9090);
        assert!(cfg.effective(Some("nope")).is_err());
    }

    #[test]
    fn builds_server_args() {
        let eff = Config::default().effective(None).unwrap();
        let args = eff.server_args();
        assert!(args.windows(2).any(|w| w == ["--port", "8080"]));
        assert!(args.iter().any(|a| a == "--metrics"));
        assert!(args.iter().any(|a| a == "--api-key-file"));
    }

    #[test]
    fn rejects_placeholder_key() {
        let dir = std::env::temp_dir().join("llama-tui-test-key.txt");
        std::fs::write(&dir, "placeholder-change-me\n").unwrap();
        let mut cfg = Config::default();
        cfg.api_key_file = Some(dir.to_string_lossy().into());
        assert!(cfg.effective(None).unwrap().validate_api_key().is_err());
        std::fs::write(&dir, "sk-real-looking-key-123\n").unwrap();
        assert!(cfg.effective(None).unwrap().validate_api_key().unwrap().is_some());
    }

    #[test]
    fn rereading_key_file_picks_up_rotation() {
        // The TUI poller calls validate_api_key every cycle; a rotated
        // key file must be seen without restarting the TUI.
        let dir = std::env::temp_dir().join("llama-tui-test-key-rotate.txt");
        std::fs::write(&dir, "first-key-123\n").unwrap();
        let cfg = Config {
            api_key_file: Some(dir.to_string_lossy().into()),
            ..Config::default()
        };
        let eff = cfg.effective(None).unwrap();
        assert_eq!(eff.validate_api_key().unwrap().as_deref(), Some("first-key-123"));
        std::fs::write(&dir, "second-key-456\n").unwrap();
        assert_eq!(eff.validate_api_key().unwrap().as_deref(), Some("second-key-456"));
    }
}
