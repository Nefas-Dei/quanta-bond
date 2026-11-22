use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub auto_manage: bool,
    pub conservative_mode: bool,
    pub interface_include: Vec<String>,
    pub interface_exclude: Vec<String>,
    pub ipv4_enabled: bool,
    pub ipv6_enabled: bool,
    pub endpoint_flags: Vec<String>,
    pub reconcile_interval_secs: u64,
    pub log_level: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            auto_manage: false,
            conservative_mode: true,
            interface_include: Vec::new(),
            interface_exclude: vec!["lo".to_string()],
            ipv4_enabled: true,
            ipv6_enabled: true,
            endpoint_flags: vec!["subflow".to_string()],
            reconcile_interval_secs: 5,
            log_level: "info".to_string(),
        }
    }
}

impl Config {
    pub fn management_enabled(&self) -> bool {
        // Management is enabled when explicitly requested, or when conservative
        // mode is disabled. The default (auto_manage=false, conservative_mode=true)
        // keeps the system in read-only monitoring mode.
        self.auto_manage || !self.conservative_mode
    }
}

pub fn config_path() -> PathBuf {
    if let Ok(p) = env::var("QUANTA_BOND_CONFIG") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    PathBuf::from("/etc/quanta-bond/config.toml")
}

pub fn state_path() -> PathBuf {
    if let Ok(p) = env::var("QUANTA_BOND_STATE") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    PathBuf::from("/var/lib/quanta-bond/state.json")
}

pub fn load() -> Config {
    let path = config_path();
    if !path.exists() {
        return Config::default();
    }
    match fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).unwrap_or_default(),
        Err(_) => Config::default(),
    }
}

pub fn save(path: &PathBuf, config: &Config) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = toml::to_string_pretty(config).map_err(|e| e.to_string())?;
    fs::write(path, text).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn to_toml(config: &Config) -> String {
    toml::to_string_pretty(config).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_conservative() {
        let c = Config::default();
        assert!(!c.management_enabled());
        assert!(c.conservative_mode);
        assert!(!c.auto_manage);
    }

    #[test]
    fn management_enabled_default_false() {
        let c = Config::default();
        assert!(!c.management_enabled());
    }

    #[test]
    fn management_enabled_with_auto_manage() {
        let mut c = Config::default();
        c.auto_manage = true;
        assert!(c.management_enabled());
    }

    #[test]
    fn management_enabled_when_not_conservative() {
        let mut c = Config::default();
        c.conservative_mode = false;
        assert!(c.management_enabled());
    }

    #[test]
    fn toml_roundtrip() {
        let c = Config::default();
        let s = toml::to_string_pretty(&c).unwrap();
        let parsed: Config = toml::from_str(&s).unwrap();
        assert_eq!(parsed.endpoint_flags, c.endpoint_flags);
    }
}