// Copyright 2026 Nefas Dei
//
// SPDX-License-Identifier: Apache-2.0

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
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
    // --- v0.3 multi-WAN load balancing (all off/conservative by default) ---
    /// Master gate for any routing changes. False = never touch ip rules,
    /// routing tables or nftables (monitoring endpoints only, as in v0.2).
    pub routing_enabled: bool,
    /// conservative | auto | failover. `auto` distributes per `strategy`;
    /// `failover` behaves like the `priority` strategy.
    pub routing_mode: String,
    /// weighted | equal | priority | latency | health
    pub strategy: String,
    /// Per-interface weights for the `weighted` strategy (default 1 each).
    pub iface_weights: BTreeMap<String, u32>,
    /// Ordered preference list for `priority`/`failover` strategies.
    pub iface_priorities: Vec<String>,
    /// Internet probe destinations (pinged bound to each interface).
    pub probe_targets: Vec<String>,
    /// v0.4: enable IPv6 multi-WAN balancing. Effective only together
    /// with routing_active() and ipv6_enabled; each family is balanced
    /// independently (needs >= 2 healthy WANs for that family).
    pub ipv6_balancing: bool,
    /// IPv6 internet probe destinations (pinged bound to each interface).
    pub probe_targets6: Vec<String>,
    pub probe_interval_secs: u64,
    pub probe_timeout_secs: u64,
    pub failure_threshold: u32,
    pub recovery_threshold: u32,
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
            routing_enabled: false,
            routing_mode: "conservative".to_string(),
            strategy: "weighted".to_string(),
            iface_weights: BTreeMap::new(),
            iface_priorities: Vec::new(),
            probe_targets: vec!["1.1.1.1".to_string()],
            ipv6_balancing: true,
            probe_targets6: vec!["2606:4700:4700::1111".to_string(), "2001:4860:4860::8888".to_string()],
            probe_interval_secs: 10,
            probe_timeout_secs: 2,
            failure_threshold: 3,
            recovery_threshold: 2,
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

    /// Routing changes are applied only when explicitly enabled AND the mode
    /// is not conservative. Default config therefore never touches routing.
    pub fn routing_active(&self) -> bool {
        self.routing_enabled && self.routing_mode != "conservative"
    }

    /// IPv6 balancing (v0.4) may be built when both IPv6 gates are on.
    /// Whether it is *applied* additionally requires routing_active()
    /// at the call site and >= 2 healthy v6 WANs (per-family rule).
    pub fn ipv6_balancing_enabled(&self) -> bool {
        self.ipv6_enabled && self.ipv6_balancing
    }

    /// Effective strategy: failover mode always means priority.
    pub fn effective_strategy(&self) -> &str {
        if self.routing_mode == "failover" {
            "priority"
        } else {
            self.strategy.as_str()
        }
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

/// Parse a config file strictly: unlike `load()` (which silently
/// falls back to defaults so the daemon keeps working with a missing
/// or unreadable file), errors are reported. Backs `config validate`.
pub fn validate(path: &std::path::Path) -> Result<Config, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    toml::from_str(&text).map_err(|e| format!("parse {}: {e}", path.display()))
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
        // v0.4 defaults: IPv6 balancing on (still gated by
        // routing_active + ipv6_enabled at plan/apply time).
        assert!(c.ipv6_balancing);
        assert!(c.ipv6_balancing_enabled());
        assert_eq!(c.probe_targets6.len(), 2);
    }

    #[test]
    fn example_configs_parse() {
        // Examples shipped in examples/ must stay valid.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
        let conservative = validate(&root.join("config-conservative.toml")).expect("conservative example parses");
        assert!(!conservative.routing_active());
        let weighted = validate(&root.join("config-weighted-balancing.toml")).expect("weighted example parses");
        assert!(weighted.routing_active());
        assert_eq!(weighted.effective_strategy(), "weighted");
        let failover = validate(&root.join("config-failover.toml")).expect("failover example parses");
        assert!(failover.routing_active());
        assert_eq!(failover.effective_strategy(), "priority");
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

    #[test]
    fn routing_disabled_by_default() {
        let c = Config::default();
        assert!(!c.routing_enabled);
        assert!(!c.routing_active());
        assert_eq!(c.routing_mode, "conservative");
    }

    #[test]
    fn routing_requires_gate_and_mode() {
        let mut c = Config::default();
        c.routing_mode = "auto".to_string();
        assert!(!c.routing_active(), "gate off must keep routing off");
        c.routing_enabled = true;
        assert!(c.routing_active());
        c.routing_mode = "conservative".to_string();
        assert!(!c.routing_active(), "conservative mode must keep routing off");
    }

    #[test]
    fn failover_mode_uses_priority_strategy() {
        let mut c = Config::default();
        c.routing_mode = "failover".to_string();
        assert_eq!(c.effective_strategy(), "priority");
    }

    #[test]
    fn v03_toml_roundtrip() {
        let mut c = Config::default();
        c.routing_enabled = true;
        c.routing_mode = "auto".to_string();
        c.iface_weights.insert("wlan0".to_string(), 3);
        let s = toml::to_string_pretty(&c).unwrap();
        let parsed: Config = toml::from_str(&s).unwrap();
        assert!(parsed.routing_active());
        assert_eq!(parsed.iface_weights.get("wlan0"), Some(&3));
        assert_eq!(parsed.probe_targets, vec!["1.1.1.1".to_string()]);
    }

    #[test]
    fn old_v02_config_still_parses() {
        // A pre-v0.3 config without any routing keys must get sane defaults
        // (serde(default) on the struct + per-field defaults via Default).
        let text = "auto_manage = true\nconservative_mode = false\n";
        let parsed: Config = toml::from_str(text).unwrap();
        assert!(parsed.management_enabled());
        assert!(!parsed.routing_active());
        assert_eq!(parsed.failure_threshold, 3);
    }
}