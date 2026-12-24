// Copyright 2026 Nefas Dei
//
// SPDX-License-Identifier: Apache-2.0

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
    /// IPv4 default gateway for this device, if any (v0.3 routing).
    pub gateway4: Option<String>,
    /// Connected IPv4 networks (CIDR) of this device, for per-WAN tables.
    pub networks4: Vec<String>,
    /// IPv6 default gateway for this device, if any (v0.4 routing).
    /// Typically a link-local `fe80::…` address learned via RA.
    pub gateway6: Option<String>,
    /// Connected IPv6 networks (CIDR) of this device, for per-WAN tables.
    pub networks6: Vec<String>,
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

/// ULA addresses (fc00::/7) are not suitable as WAN sources: they are
/// site-local, not globally routable.
fn is_ula_v6(addr: &str) -> bool {
    match addr.parse::<std::net::Ipv6Addr>() {
        Ok(a) => a.segments()[0] & 0xfe00 == 0xfc00,
        Err(_) => false,
    }
}

/// Compute the CIDR network of an IPv6 address, e.g. ("2001:db8::1", 64)
/// -> "2001:db8::/64". Returns None for malformed input.
pub fn network_cidr6(addr: &str, prefixlen: u32) -> Option<String> {
    if prefixlen > 128 {
        return None;
    }
    let ip: u128 = addr.parse::<std::net::Ipv6Addr>().ok()?.into();
    let mask: u128 = if prefixlen == 0 { 0 } else { u128::MAX << (128 - prefixlen) };
    let net = std::net::Ipv6Addr::from(ip & mask);
    Some(format!("{net}/{prefixlen}"))
}

/// Order global v6 addresses so the preferred source comes first:
/// stable (non-temporary), non-deprecated addresses win over privacy
/// (temporary) ones. Input triples are (address, temporary, deprecated).
fn preferred_first_v6(mut entries: Vec<(String, bool, bool)>) -> Vec<String> {
    entries.sort_by_key(|(_, temporary, deprecated)| (*temporary, *deprecated));
    entries.into_iter().map(|(a, _, _)| a).collect()
}

/// Compute the CIDR network of an IPv4 address, e.g. ("192.168.1.75", 24)
/// -> "192.168.1.0/24". Returns None for malformed input.
pub fn network_cidr(addr: &str, prefixlen: u32) -> Option<String> {
    if prefixlen > 32 {
        return None;
    }
    let mut octets = [0u32; 4];
    let mut parts = addr.split('.');
    for slot in octets.iter_mut() {
        *slot = parts.next()?.parse().ok()?;
        if *slot > 255 {
            return None;
        }
    }
    if parts.next().is_some() {
        return None;
    }
    let mask = if prefixlen == 0 { 0 } else { u32::MAX << (32 - prefixlen) };
    let ip = octets.iter().fold(0u32, |acc, o| (acc << 8) | *o);
    let net = ip & mask;
    Some(format!(
        "{}.{}.{}.{}/{}",
        (net >> 24) & 0xff,
        (net >> 16) & 0xff,
        (net >> 8) & 0xff,
        net & 0xff,
        prefixlen
    ))
}

/// Parse the gateway ("via X") out of `ip route show default` output.
pub fn parse_gateway(route_text: &str) -> Option<String> {
    let mut toks = route_text.split_whitespace();
    while let Some(tok) = toks.next() {
        if tok == "via" {
            return toks.next().map(|s| s.to_string());
        }
    }
    None
}

pub fn gateway_for(iface: &str) -> Option<String> {
    let result = exec::run("ip", &["-4", "route", "show", "default", "dev", iface]);
    if !result.success {
        return None;
    }
    parse_gateway(&result.stdout)
}

pub fn gateway6_for(iface: &str) -> Option<String> {
    let result = exec::run("ip", &["-6", "route", "show", "default", "dev", iface]);
    if !result.success {
        return None;
    }
    parse_gateway(&result.stdout)
}

/// (rx_bytes, tx_bytes) kernel counters for an interface, if readable.
pub fn counters(iface: &str) -> Option<(u64, u64)> {
    let rx = std::fs::read_to_string(format!("/sys/class/net/{iface}/statistics/rx_bytes")).ok()?;
    let tx = std::fs::read_to_string(format!("/sys/class/net/{iface}/statistics/tx_bytes")).ok()?;
    Some((rx.trim().parse().ok()?, tx.trim().parse().ok()?))
}

fn addresses_for(iface: &str) -> (Vec<String>, Vec<String>, Vec<String>, Vec<String>) {
    let result = exec::run("ip", &["-json", "addr", "show", "dev", iface]);
    let mut v4 = Vec::new();
    let mut v6_entries: Vec<(String, bool, bool)> = Vec::new();
    let mut nets = Vec::new();
    let mut nets6 = Vec::new();
    let parsed: Value = serde_json::from_str(&result.stdout).unwrap_or(Value::Null);
    let arr = match parsed.as_array() {
        Some(a) => a,
        None => return (v4, Vec::new(), nets, nets6),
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
                    if let Some(plen) = info.get("prefixlen").and_then(|x| x.as_u64()) {
                        if let Some(net) = network_cidr(local, plen as u32) {
                            if !nets.contains(&net) {
                                nets.push(net);
                            }
                        }
                    }
                }
                "inet6" => {
                    if is_link_local_v6(local) || is_ula_v6(local) {
                        continue;
                    }
                    let temporary = info.get("temporary").and_then(|x| x.as_bool()).unwrap_or(false);
                    let deprecated = info.get("deprecated").and_then(|x| x.as_bool()).unwrap_or(false);
                    if !v6_entries.iter().any(|(a, _, _)| a == local) {
                        v6_entries.push((local.to_string(), temporary, deprecated));
                    }
                    if let Some(plen) = info.get("prefixlen").and_then(|x| x.as_u64()) {
                        if let Some(net) = network_cidr6(local, plen as u32) {
                            if !nets6.contains(&net) {
                                nets6.push(net);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let v6 = preferred_first_v6(v6_entries);
    (v4, v6, nets, nets6)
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
        let (mut v4, mut v6, mut nets, mut nets6) = addresses_for(&name);
        if !config.ipv4_enabled {
            v4.clear();
            nets.clear();
        }
        if !config.ipv6_enabled {
            v6.clear();
            nets6.clear();
        }
        // Skip interfaces with no suitable global addresses.
        if v4.is_empty() && v6.is_empty() {
            continue;
        }
        let gateway4 = gateway_for(&name);
        let gateway6 = if config.ipv6_enabled { gateway6_for(&name) } else { None };
        result.push(Interface {
            name,
            kind,
            ipv4: v4,
            ipv6: v6,
            gateway4,
            networks4: nets,
            gateway6,
            networks6: nets6,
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

    #[test]
    fn network_cidrs() {
        assert_eq!(network_cidr("192.168.1.75", 24).as_deref(), Some("192.168.1.0/24"));
        assert_eq!(network_cidr("10.0.0.5", 8).as_deref(), Some("10.0.0.0/8"));
        assert_eq!(network_cidr("172.16.3.9", 32).as_deref(), Some("172.16.3.9/32"));
        assert_eq!(network_cidr("999.1.1.1", 24), None);
        assert_eq!(network_cidr("192.168.1.1", 33), None);
    }

    #[test]
    fn ula_and_v6_networks() {
        assert!(is_ula_v6("fd12::1"));
        assert!(is_ula_v6("fc00::1"));
        assert!(!is_ula_v6("2001:db8::1"));
        assert_eq!(network_cidr6("2001:db8:1:2::1", 64).as_deref(), Some("2001:db8:1:2::/64"));
        assert_eq!(network_cidr6("2001:db8::1", 128).as_deref(), Some("2001:db8::1/128"));
        assert_eq!(network_cidr6("not-an-ip", 64), None);
        assert_eq!(network_cidr6("2001:db8::1", 129), None);
        // Stable, non-deprecated addresses sort before privacy ones.
        let ordered = preferred_first_v6(vec![
            ("2001:db8::temp".to_string(), true, false),
            ("2001:db8::stable".to_string(), false, false),
            ("2001:db8::old".to_string(), false, true),
        ]);
        assert_eq!(ordered[0], "2001:db8::stable");
    }

    #[test]
    fn gateway_parsing() {
        assert_eq!(
            parse_gateway("default via 192.168.1.254 dev wlp3s0 proto dhcp metric 600\n").as_deref(),
            Some("192.168.1.254")
        );
        assert_eq!(parse_gateway("default dev ppp0 scope link\n"), None);
        assert_eq!(parse_gateway(""), None);
    }
}