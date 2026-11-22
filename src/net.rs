use serde_json::Value;
use std::collections::HashSet;

use crate::config::Config;
use crate::exec;

#[derive(Debug, Clone)]
pub struct Interface {
    pub name: String,
    pub kind: String,
    pub ipv4: Vec<String>,
    pub ipv6: Vec<String>,
}

pub fn nmcli_devices() -> Vec<(String, String, String, String)> {
    let result = exec::run(
        "nmcli",
        &["--terse", "--escape", "no", "--fields", "DEVICE,TYPE,STATE,CONNECTION", "device", "status"],
    );
    let mut out = Vec::new();
    for line in result.stdout.lines() {
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() < 4 {
            continue;
        }
        out.push((
            parts[0].to_string(),
            parts[1].to_string(),
            parts[2].to_string(),
            parts[3].to_string(),
        ));
    }
    out
}

fn is_link_local_v4(addr: &str) -> bool {
    addr.starts_with("127.") || addr.starts_with("169.254.")
}

fn is_link_local_v6(addr: &str) -> bool {
    let lower = addr.to_lowercase();
    lower.starts_with("fe80:") || lower.starts_with("::1") || lower == "::1"
}

fn addresses_for(iface: &str) -> (Vec<String>, Vec<String>) {
    let result = exec::run("ip", &["-json", "addr", "show", "dev", iface]);
    let mut v4 = Vec::new();
    let mut v6 = Vec::new();
    let parsed: Value = serde_json::from_str(&result.stdout).unwrap_or(Value::Null);
    let arr = match parsed.as_array() {
        Some(a) => a,
        None => return (v4, v6),
    };
    for iface_obj in arr {
        let addr_info = match iface_obj.get("addr_info").and_then(|x| x.as_array()) {
            Some(a) => a,
            None => continue,
        };
        for info in addr_info {
            let family = info.get("family").and_then(|x| x.as_str()).unwrap_or("");
            let local = match info.get("local").and_then(|x| x.as_str()) {
                Some(s) => s,
                None => continue,
            };
            let scope = info.get("scope").and_then(|x| x.as_str()).unwrap_or("");
            // Only global addresses are suitable.
            if scope != "global" && scope != "universe" {
                continue;
            }
            match family {
                "inet" => {
                    if is_link_local_v4(local) {
                        continue;
                    }
                    if !v4.contains(&local.to_string()) {
                        v4.push(local.to_string());
                    }
                }
                "inet6" => {
                    if is_link_local_v6(local) {
                        continue;
                    }
                    if !v6.contains(&local.to_string()) {
                        v6.push(local.to_string());
                    }
                }
                _ => {}
            }
        }
    }
    (v4, v6)
}

fn eligible_type(kind: &str) -> bool {
    matches!(kind, "ethernet" | "wifi" | "gsm" | "wwan" | "infiniband")
}

pub fn discover(config: &Config) -> Vec<Interface> {
    let include: HashSet<String> = config.interface_include.iter().cloned().collect();
    let exclude: HashSet<String> = config.interface_exclude.iter().cloned().collect();
    let mut result = Vec::new();
    for (name, kind, state, _conn) in nmcli_devices() {
        if state != "connected" && !state.starts_with("connected") {
            continue;
        }
        if !eligible_type(&kind) {
            continue;
        }
        if exclude.contains(&name) {
            continue;
        }
        if !include.is_empty() && !include.contains(&name) {
            continue;
        }
        let (mut v4, mut v6) = addresses_for(&name);
        if !config.ipv4_enabled {
            v4.clear();
        }
        if !config.ipv6_enabled {
            v6.clear();
        }
        // Skip interfaces with no suitable global addresses.
        if v4.is_empty() && v6.is_empty() {
            continue;
        }
        result.push(Interface {
            name,
            kind,
            ipv4: v4,
            ipv6: v6,
        });
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_local_filters() {
        assert!(is_link_local_v6("fe80::1"));
        assert!(!is_link_local_v6("2001:db8::1"));
        assert!(is_link_local_v4("169.254.1.2"));
        assert!(!is_link_local_v4("192.168.1.2"));
    }

    #[test]
    fn eligible_types() {
        assert!(eligible_type("ethernet"));
        assert!(eligible_type("wifi"));
        assert!(!eligible_type("loopback"));
        assert!(!eligible_type("bridge"));
    }
}