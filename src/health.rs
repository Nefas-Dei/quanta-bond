// Copyright 2026 Nefas Dei
//
// SPDX-License-Identifier: Apache-2.0

//! Connection health probing (v0.3 §1–2): gateway reachability, internet
//! reachability per interface, and DNS health reported separately.
//!
//! Probes are bound to the interface under test (`ping -I <dev>`) so a
//! healthy Wi-Fi cannot mask a dead USB tether and vice versa. Hysteresis
//! (`HealthTracker`) prevents one failed ping from flapping routing.

use crate::config::Config;
use crate::exec;
use crate::net::Interface;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    /// Internet probe succeeded through this interface.
    Up,
    /// Gateway reachable (or interface has no gateway), but internet/DNS bad.
    Degraded,
    /// Gateway unreachable.
    Down,
}

impl std::fmt::Display for Health {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Health::Up => write!(f, "up"),
            Health::Degraded => write!(f, "degraded"),
            Health::Down => write!(f, "down"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProbeReport {
    pub iface: String,
    pub health: Health,
    pub gateway_ok: bool,
    pub internet_ok: bool,
    /// DNS resolution via the system resolver. Reported separately because
    /// it cannot be bound to one interface without a per-WAN resolver;
    /// a DNS failure with working ping is a distinct failure mode.
    pub dns_ok: bool,
    /// Average RTT in ms from the internet probe, if it answered.
    pub latency_ms: Option<f64>,
    /// Packet loss % from the internet probe.
    pub loss_pct: Option<f64>,
}

impl ProbeReport {
    pub fn healthy(&self) -> bool {
        self.health == Health::Up
    }
}

/// One ping probe. Returns (answered, avg_rtt_ms, loss_pct).
fn ping(iface: &str, target: &str, timeout_secs: u64) -> (bool, Option<f64>, Option<f64>) {
    let count = "3";
    let result = exec::run(
        "ping",
        &["-c", count, "-W", &timeout_secs.to_string(), "-I", iface, target],
    );
    let loss = parse_loss(&result.stdout);
    let answered = result.success && loss_is_ok(loss);
    (answered, parse_avg_rtt(&result.stdout), loss)
}

pub fn parse_avg_rtt(ping_output: &str) -> Option<f64> {
    // iputils summary: "rtt min/avg/max/mdev = 1.2/3.4/5.6/0.7 ms"
    for line in ping_output.lines() {
        if let Some((_, vals)) = line.split_once('=') {
            let parts: Vec<&str> = vals.split('/').collect();
            if parts.len() >= 2 {
                if let Ok(avg) = parts[1].trim().split_whitespace().next().unwrap_or("").parse() {
                    return Some(avg);
                }
            }
        }
    }
    // Fallback: first "time=12.3 ms" sample.
    for tok in ping_output.split_whitespace() {
        if let Some(v) = tok.strip_prefix("time=") {
            if let Ok(x) = v.parse() {
                return Some(x);
            }
        }
    }
    None
}

pub fn parse_loss(ping_output: &str) -> Option<f64> {
    for tok in ping_output.split_whitespace() {
        if tok.ends_with("%") {
            if let Ok(x) = tok.trim_end_matches('%').parse::<f64>() {
                // Loss lines look like "0% packet loss" / "100% packet loss".
                return Some(x);
            }
        }
    }
    None
}

fn loss_is_ok(loss: Option<f64>) -> bool {
    // No loss line but ping exited 0: treat as answered.
    loss.map(|l| l < 100.0).unwrap_or(true)
}

fn dns_ok() -> bool {
    // `timeout` guards against a hung resolver. getent uses the system
    // resolver (main-table egress), so treat this as a host-wide signal.
    let result = exec::run("timeout", &["3", "getent", "hosts", "one.one.one.one"]);
    result.success && !result.stdout.trim().is_empty()
}

/// Probe one interface. Never panics; missing tools report Down/Degraded.
pub fn probe(iface: &Interface, config: &Config, do_dns: bool) -> ProbeReport {
    let timeout = config.probe_timeout_secs.max(1);

    let gateway_ok = match &iface.gateway4 {
        Some(gw) => ping(&iface.name, gw, timeout).0,
        // No gateway (e.g. point-to-point): gateway check is vacuous.
        None => true,
    };

    let (mut internet_ok, mut latency_ms, mut loss_pct) = (false, None, None);
    for target in &config.probe_targets {
        let (ok, rtt, loss) = ping(&iface.name, target, timeout);
        if ok {
            internet_ok = true;
            latency_ms = rtt;
            loss_pct = loss;
            break;
        }
    }

    let dns = do_dns && dns_ok();

    let health = if !gateway_ok {
        Health::Down
    } else if internet_ok {
        Health::Up
    } else {
        Health::Degraded
    };

    ProbeReport {
        iface: iface.name.clone(),
        health,
        gateway_ok,
        internet_ok,
        dns_ok: dns,
        latency_ms,
        loss_pct,
    }
}

/// Probe all interfaces; DNS is checked once (host-wide) and shared.
pub fn probe_all(ifaces: &[Interface], config: &Config) -> Vec<ProbeReport> {
    let dns = dns_ok();
    ifaces.iter().map(|i| probe(i, config, dns)).collect()
}

/// One IPv6 ping probe, bound to the interface under test. Link-local
/// gateways are addressed with an explicit zone (`fe80::1%dev`), which
/// also selects the egress device, so no `-I` is used for those.
fn ping6(iface: &str, target: &str, timeout_secs: u64) -> (bool, Option<f64>, Option<f64>) {
    let count = "3";
    let timeout_s = timeout_secs.to_string();
    let scoped;
    let args: Vec<&str> = if target.to_lowercase().starts_with("fe80:") {
        scoped = format!("{target}%{iface}");
        vec!["-6", "-c", count, "-W", &timeout_s, &scoped]
    } else {
        vec!["-6", "-c", count, "-W", &timeout_s, "-I", iface, target]
    };
    let result = exec::run("ping", &args);
    let loss = parse_loss(&result.stdout);
    let answered = result.success && loss_is_ok(loss);
    (answered, parse_avg_rtt(&result.stdout), loss)
}

/// Per-family (IPv6) probe result; mirrors ProbeReport without DNS,
/// which is a host-wide resolver signal, not per-family.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeReport6 {
    pub iface: String,
    pub health: Health,
    pub gateway_ok: bool,
    pub internet_ok: bool,
    pub latency_ms: Option<f64>,
    pub loss_pct: Option<f64>,
}

impl ProbeReport6 {
    pub fn healthy(&self) -> bool {
        self.health == Health::Up
    }
}

/// Probe one interface's IPv6 path. Interfaces without a global v6
/// address or v6 default gateway report Down (not eligible for v6
/// balancing). Never panics; missing tools report Down/Degraded.
pub fn probe6(iface: &Interface, config: &Config) -> ProbeReport6 {
    let timeout = config.probe_timeout_secs.max(1);
    if iface.ipv6.is_empty() || iface.gateway6.is_none() {
        return ProbeReport6 {
            iface: iface.name.clone(),
            health: Health::Down,
            gateway_ok: false,
            internet_ok: false,
            latency_ms: None,
            loss_pct: None,
        };
    }
    let gw = iface.gateway6.as_ref().expect("checked above");
    let gateway_ok = ping6(&iface.name, gw, timeout).0;

    let (mut internet_ok, mut latency_ms, mut loss_pct) = (false, None, None);
    for target in &config.probe_targets6 {
        let (ok, rtt, loss) = ping6(&iface.name, target, timeout);
        if ok {
            internet_ok = true;
            latency_ms = rtt;
            loss_pct = loss;
            break;
        }
    }

    let health = if !gateway_ok {
        Health::Down
    } else if internet_ok {
        Health::Up
    } else {
        Health::Degraded
    };
    ProbeReport6 {
        iface: iface.name.clone(),
        health,
        gateway_ok,
        internet_ok,
        latency_ms,
        loss_pct,
    }
}

/// Probe IPv6 reachability on all interfaces.
pub fn probe_all6(ifaces: &[Interface], config: &Config) -> Vec<ProbeReport6> {
    ifaces.iter().map(|i| probe6(i, config)).collect()
}

/// Hysteresis state machine (§2/§5): requires `failure_threshold`
/// consecutive failures to go down and `recovery_threshold` consecutive
/// successes to come back. A single bad ping changes nothing.
#[derive(Debug, Clone)]
pub struct HealthTracker {
    pub up: bool,
    consec_fail: u32,
    consec_ok: u32,
}

impl HealthTracker {
    pub fn new() -> Self {
        // Start optimistic like a fresh `watch`: first successful probe
        // confirms; failures need the threshold before exclusion.
        Self { up: true, consec_fail: 0, consec_ok: 0 }
    }

    /// Feed one probe outcome. Returns true if the up/down state changed.
    pub fn observe(&mut self, ok: bool, failure_threshold: u32, recovery_threshold: u32) -> bool {
        let was = self.up;
        if ok {
            self.consec_ok += 1;
            self.consec_fail = 0;
            if !self.up && self.consec_ok >= recovery_threshold.max(1) {
                self.up = true;
            }
        } else {
            self.consec_fail += 1;
            self.consec_ok = 0;
            if self.up && self.consec_fail >= failure_threshold.max(1) {
                self.up = false;
            }
        }
        self.up != was
    }
}

impl Default for HealthTracker {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtt_parsing() {
        let out = "--- 1.1.1.1 ping statistics ---\n3 packets transmitted, 3 received, 0% packet loss, time 2003ms\nrtt min/avg/max/mdev = 12.340/15.678/19.010/2.345 ms\n";
        assert_eq!(parse_avg_rtt(out), Some(15.678));
        assert_eq!(parse_loss(out), Some(0.0));
    }

    #[test]
    fn loss_parsing() {
        let out = "3 packets transmitted, 0 received, 100% packet loss, time 2079ms\n";
        assert_eq!(parse_loss(out), Some(100.0));
        assert!(!parse_avg_rtt(out).is_some());
    }

    #[test]
    fn single_failure_does_not_disable() {
        let mut t = HealthTracker::new();
        assert!(!t.observe(false, 3, 2));
        assert!(t.up);
        assert!(!t.observe(false, 3, 2));
        assert!(t.up);
        assert!(t.observe(false, 3, 2), "third failure flips state");
        assert!(!t.up);
    }

    #[test]
    fn recovery_requires_consecutive_successes() {
        let mut t = HealthTracker::new();
        for _ in 0..3 {
            t.observe(false, 3, 2);
        }
        assert!(!t.up);
        assert!(!t.observe(true, 3, 2));
        assert!(!t.up);
        // Interleaved failure resets the recovery counter.
        t.observe(false, 3, 2);
        assert!(!t.observe(true, 3, 2));
        assert!(t.observe(true, 3, 2));
        assert!(t.up);
    }

    #[test]
    fn thresholds_are_at_least_one() {
        let mut t = HealthTracker::new();
        assert!(t.observe(false, 0, 0));
        assert!(!t.up);
    }
}
