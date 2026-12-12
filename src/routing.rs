// Copyright 2026 Nefas Dei
//
// SPDX-License-Identifier: Apache-2.0

//! v0.3 multi-WAN load balancing: policy-based routing with fwmarks.
//!
//! Architecture (PLAN.md v0.3 decision record): one routing table per WAN
//! (`1000+slot`), `ip rule fwmark … lookup <table>`, and a single owned
//! nftables table that marks *new* connections by weighted-random
//! assignment (`numgen random mod 100` + `map`, weighted ranges) and pins
//! them via conntrack (`ct mark`). The main table — and therefore
//! NetworkManager — is never touched, so rollback is: delete our rules,
//! flush our tables, drop our nft table. Reloads are a single atomic
//! `nft -f -` transaction (see [`nft_atomic_payload`]). If the healthy
//! set drops below two WANs, `apply` removes everything it installed
//! (via `reset_inner`) so the main table — not a stale mark — governs
//! the sole remaining path. IPv4 only in v0.3; unmarked IPv6 keeps
//! using the main table.

use std::collections::HashMap;

use crate::config::Config;
use crate::exec;
use crate::health::{Health, ProbeReport};
use crate::net::Interface;
use crate::state::{self, OwnedWan};

pub const TABLE_BASE: u32 = 1000;
pub const MAX_WANS: usize = 16;
pub const RULE_PRIORITY_BASE: u32 = 10000;
pub const NFT_TABLE: &str = "quanta_bond";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WanPlan {
    pub iface: String,
    pub src_ip: String,
    pub gateway: Option<String>,
    pub networks: Vec<String>,
    pub table: u32,
    pub mark: u32,
    pub priority: u32,
    pub weight_pct: u32,
}

/// A connected LAN route belonging to some interface, to be installed in
/// every per-WAN table so LAN destinations stay reachable whichever WAN a
/// flow is assigned to (notably LAN DNS servers: routing 192.168.1.254 out the
/// USB gateway would silently break name resolution).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtraRoute {
    pub network: String,
    pub iface: String,
    pub src_ip: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RoutingPlan {
    pub wans: Vec<WanPlan>,
    pub extra_routes: Vec<ExtraRoute>,
}

impl RoutingPlan {
    /// Load balancing is only applied with at least two healthy WANs;
    /// with one, the main table already does the right thing and we must
    /// never risk breaking the sole path.
    pub fn applicable(&self) -> bool {
        self.wans.len() >= 2
    }

    pub fn signature(&self) -> String {
        self.wans
            .iter()
            .map(|w| format!("{}:{}:{}:{}", w.iface, w.table, w.mark, w.weight_pct))
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// Map a 0..100 random draw (`numgen random mod 100` in the nft ruleset)
/// to a WAN index by cumulative weight ranges. This is the user-space
/// model of the `map` ranges in the nft ruleset.
#[allow(dead_code)]
pub fn pick_bucket(draw100: u32, weight_pcts: &[u32]) -> Option<usize> {
    let mut acc = 0u32;
    for (i, w) in weight_pcts.iter().enumerate() {
        acc += *w;
        if draw100 < acc {
            return Some(i);
        }
    }
    weight_pcts.iter().rposition(|w| *w > 0)
}

fn raw_weight(strategy: &str, iface: &Interface, report: &ProbeReport, cfg: &Config) -> f64 {
    match strategy {
        "equal" => 1.0,
        "weighted" => cfg.iface_weights.get(&iface.name).copied().unwrap_or(1).max(1) as f64,
        "latency" => 1000.0 / report.latency_ms.unwrap_or(50.0).max(1.0),
        "health" => {
            let loss_factor = (1.0 - report.loss_pct.unwrap_or(0.0) / 100.0).clamp(0.05, 1.0);
            1000.0 / report.latency_ms.unwrap_or(50.0).max(1.0) * loss_factor
        }
        _ => 1.0,
    }
}

/// Normalize raw weights to integer percents summing to 100
/// (largest-remainder method; zero-weight entries stay zero).
pub fn normalize_pcts(raw: &[f64]) -> Vec<u32> {
    let total: f64 = raw.iter().sum();
    if total <= 0.0 || raw.is_empty() {
        return vec![0; raw.len()];
    }
    let exact: Vec<f64> = raw.iter().map(|r| r / total * 100.0).collect();
    let mut pcts: Vec<u32> = exact.iter().map(|e| e.floor() as u32).collect();
    let mut rem = 100u32.saturating_sub(pcts.iter().sum());
    let mut order: Vec<usize> = (0..exact.len()).collect();
    order.sort_by(|&a, &b| {
        (exact[b] - pcts[b] as f64)
            .partial_cmp(&(exact[a] - pcts[a] as f64))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for &i in &order {
        if rem == 0 {
            break;
        }
        if raw[i] > 0.0 {
            pcts[i] += 1;
            rem -= 1;
        }
    }
    pcts
}

/// Build a routing plan from discovered interfaces + health reports.
/// Only Up interfaces with an IPv4 address participate. Table/mark slots
/// are assigned by sorted interface name so they stay stable when another
/// interface comes or goes.
pub fn build_plan(ifaces: &[Interface], reports: &[ProbeReport], cfg: &Config) -> RoutingPlan {
    let by_name: HashMap<&str, &ProbeReport> =
        reports.iter().map(|r| (r.iface.as_str(), r)).collect();

    let mut sorted_names: Vec<&str> = ifaces.iter().map(|i| i.name.as_str()).collect();
    sorted_names.sort();
    let slot_of = |name: &str| sorted_names.iter().position(|n| *n == name).unwrap_or(0);

    let candidates: Vec<&Interface> = ifaces
        .iter()
        .filter(|i| !i.ipv4.is_empty())
        .filter(|i| {
            by_name
                .get(i.name.as_str())
                .map(|r| r.health == Health::Up)
                .unwrap_or(false)
        })
        .collect();

    let strategy = cfg.effective_strategy();
    let pcts: Vec<u32> = if strategy == "priority" {
        // First healthy interface in the configured preference order
        // (falling back to discovery order) takes all new traffic.
        let mut ordered: Vec<&Interface> = Vec::new();
        for pref in cfg.iface_priorities.iter() {
            if let Some(i) = candidates.iter().find(|i| &i.name == pref) {
                ordered.push(i);
            }
        }
        for i in &candidates {
            if !ordered.iter().any(|o| o.name == i.name) {
                ordered.push(i);
            }
        }
        // build_plan reports candidates in discovery order; re-sort the
        // pct vector below by candidate identity, so compute by name.
        candidates
            .iter()
            .map(|i| {
                if ordered.first().map(|o| &o.name) == Some(&i.name) {
                    100
                } else {
                    0
                }
            })
            .collect()
    } else {
        let raw: Vec<f64> = candidates
            .iter()
            .map(|i| raw_weight(strategy, i, by_name[i.name.as_str()], cfg))
            .collect();
        normalize_pcts(&raw)
    };

    let mut extra_routes: Vec<ExtraRoute> = Vec::new();
    for iface in ifaces {
        if let Some(src) = iface.ipv4.first() {
            for net in &iface.networks4 {
                let er = ExtraRoute { network: net.clone(), iface: iface.name.clone(), src_ip: src.clone() };
                if !extra_routes.contains(&er) {
                    extra_routes.push(er);
                }
            }
        }
    }

    let mut wans = Vec::new();
    for (iface, pct) in candidates.iter().zip(pcts.iter()) {
        if *pct == 0 {
            continue;
        }
        let slot = slot_of(&iface.name);
        if slot >= MAX_WANS {
            continue;
        }
        wans.push(WanPlan {
            iface: iface.name.clone(),
            src_ip: iface.ipv4[0].clone(),
            gateway: iface.gateway4.clone(),
            networks: iface.networks4.clone(),
            table: TABLE_BASE + slot as u32,
            mark: slot as u32 + 1,
            priority: RULE_PRIORITY_BASE + slot as u32 * 10,
            weight_pct: *pct,
        });
    }
    RoutingPlan { wans, extra_routes }
}

/// nftables ruleset for a plan.
///
/// Empirical design (validated on kernel 6.18, 2026-12-11 — see PLAN.md):
/// at the `route` OUTPUT hook, conntrack state and transport payloads are
/// not yet usable for gating assignment, and a changed fwmark triggers a
/// reroute but the packet still carries the source address chosen by the
/// initial (main-table) lookup. Therefore: assign a weighted-random mark
/// to every still-unmarked packet, persist it to conntrack for pinning,
/// and masquerade marked traffic in postrouting so the source address is
/// rewritten to the egress interface the fwmark rule selected.
pub fn nft_ruleset(plan: &RoutingPlan) -> String {
    let mut ranges = String::new();
    let mut acc = 0u32;
    for w in &plan.wans {
        let lo = acc;
        acc += w.weight_pct;
        if ranges.is_empty() {
            ranges.push_str(&format!("{}-{} : {:#x}", lo, acc - 1, w.mark));
        } else {
            ranges.push_str(&format!(", {}-{} : {:#x}", lo, acc - 1, w.mark));
        }
    }
    let masquerade: String = plan
        .wans
        .iter()
        .map(|w| format!("\t\tmark {:#x} masquerade\n", w.mark))
        .collect();
    format!(
        "table ip {NFT_TABLE} {{\n\
        \tchain output {{\n\
        \t\ttype route hook output priority mangle; policy accept;\n\
        \t\tct mark != 0x0 meta mark set ct mark\n\
        \t\tip daddr {{ 127.0.0.0/8, 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 169.254.0.0/16, 100.64.0.0/10, 224.0.0.0/4, 255.255.255.255 }} return\n\
        \t\tmeta mark == 0x0 meta mark set numgen random mod 100 map {{ {ranges} }}\n\
        \t\tct mark set meta mark\n\
        \t}}\n\
        \tchain postrouting {{\n\
        \t\ttype nat hook postrouting priority srcnat; policy accept;\n\
{masquerade}\
        \t}}\n\
        }}\n"
    )
}

/// Atomic-reload payload fed to `nft -f -` on stdin.
///
/// The empty-table declaration first guarantees the table exists so the
/// `delete` succeeds on a first-ever apply; the delete and the new table
/// then follow in the same file, so `nft -f -` commits the whole swap as
/// a single transaction. There is no delete-then-load window in which
/// marking silently vanishes, and no fixed `/tmp` path to race over.
///
/// Note the leading `table ip quanta_bond {}` (empty) is distinct from
/// the real ruleset table that follows it.
pub fn nft_atomic_payload(plan: &RoutingPlan) -> String {
    format!(
        "table ip {NFT_TABLE} {{}}\ndelete table ip {NFT_TABLE}\n{}",
        nft_ruleset(plan)
    )
}

/// Human-readable form of every command apply() would run (dry-run output).
pub fn plan_commands(plan: &RoutingPlan) -> Vec<String> {
    let mut out = Vec::new();
    out.push("# nft -f -  (atomic single-transaction payload on stdin; contents below)".to_string());
    for line in nft_atomic_payload(plan).lines() {
        out.push(format!("#   {line}"));
    }
    for w in &plan.wans {
        let default = match &w.gateway {
            Some(gw) => format!("default via {} dev {} src {}", gw, w.iface, w.src_ip),
            None => format!("default dev {} scope link src {}", w.iface, w.src_ip),
        };
        out.push(format!("ip route replace {} table {}", default, w.table));
        for net in &w.networks {
            out.push(format!(
                "ip route replace {} dev {} src {} table {}",
                net, w.iface, w.src_ip, w.table
            ));
        }
        for er in &plan.extra_routes {
            if !w.networks.contains(&er.network) {
                out.push(format!(
                    "ip route replace {} dev {} src {} table {}   # LAN route via {}",
                    er.network, er.iface, er.src_ip, w.table, er.iface
                ));
            }
        }
        out.push(format!(
            "ip rule add fwmark {} lookup {} priority {}",
            w.mark, w.table, w.priority
        ));
    }
    out
}

fn run_ok(program: &str, args: &[&str]) -> Result<String, String> {
    let r = exec::run(program, args);
    if r.success {
        Ok(r.stdout)
    } else {
        let msg = if r.stderr.trim().is_empty() { r.stdout.trim().to_string() } else { r.stderr.trim().to_string() };
        Err(format!("{} {} failed: {}", program, args.join(" "), msg))
    }
}

fn run_ignore(program: &str, args: &[&str]) {
    let _ = exec::run(program, args);
}

/// Apply a plan: atomically replace our nft table, per-WAN tables and
/// fwmark rules; validate; roll back everything on failure. Main table
/// (NetworkManager) is never modified. When fewer than two WANs are
/// healthy this is *not* a no-op if a previous plan was applied: the
/// previously installed marking is torn down (see below), so no new
/// flow can be marked towards a dead WAN.
pub fn apply(plan: &RoutingPlan) -> Result<Vec<String>, String> {
    let mut actions = Vec::new();
    if !exec::is_root() {
        return Err("root privileges required to apply routing (run under sudo or the service)".to_string());
    }
    if !plan.applicable() {
        // Failover (v0.3.3 fix): with <2 healthy WANs the main table must
        // govern — but a previously applied plan's nft table, fwmark
        // rules and per-WAN tables are still loaded. Leaving them in
        // place would keep marking ~weight% of new flows (e.g. 75% at a
        // 25/75 split) towards the dead WAN, where they time out.
        // Tear our state down (idempotent; safe when nothing was ever
        // applied) and clear the persisted routing record to match.
        actions.push(format!(
            "only {} healthy WAN(s); removing quanta-bond routing so the main table governs",
            plan.wans.len()
        ));
        actions.extend(reset_inner());
        let mut st = state::load();
        if st.routing.is_some() {
            st.routing = None;
            state::save(&st).map_err(|e| format!("save state: {e}"))?;
            actions.push("routing state cleared (main table in control)".to_string());
        }
        return Ok(actions);
    }

    // 1) nft table: atomic replace in a single `nft -f -` transaction,
    //    fed on stdin — no fixed /tmp path, no delete-then-load window
    //    where marking is absent or half-applied.
    let load = exec::run_stdin("nft", &["-f", "-"], &nft_atomic_payload(plan));
    if !load.success {
        let hint = if load.stderr.contains("Could not run nft") {
            " (nft binary not found on PATH: install nftables, or use the NixOS module / flake package wrapper which provides it)"
        } else {
            ""
        };
        return Err(format!("nft -f - failed: {}{hint}", load.stderr.trim()));
    }
    actions.push("loaded nft table ip quanta_bond".to_string());

    // 2) Per-WAN tables + fwmark rules.
    for w in &plan.wans {
        let mut route_args: Vec<String> = vec!["route".into(), "replace".into(), "default".into()];
        match &w.gateway {
            Some(gw) => route_args.extend(["via".into(), gw.clone()]),
            None => route_args.extend(["scope".into(), "link".into()]),
        }
        route_args.extend(["dev".into(), w.iface.clone(), "src".into(), w.src_ip.clone(), "table".into(), w.table.to_string()]);
        run_ok("ip", &to_refs(&route_args))?;
        for net in &w.networks {
            let args = vec![
                "route".to_string(), "replace".to_string(), net.clone(),
                "dev".to_string(), w.iface.clone(),
                "src".to_string(), w.src_ip.clone(),
                "table".to_string(), w.table.to_string(),
            ];
            if let Err(e) = run_ok("ip", &to_refs(&args)) {
                actions.push(format!("warning: {e}"));
            }
        }
        // LAN routes of the other WANs, so e.g. a LAN DNS server stays
        // reachable through its own interface from any table.
        for er in &plan.extra_routes {
            if w.networks.contains(&er.network) {
                continue; // own LAN route already added above
            }
            let args = vec![
                "route".to_string(), "replace".to_string(), er.network.clone(),
                "dev".to_string(), er.iface.clone(),
                "src".to_string(), er.src_ip.clone(),
                "table".to_string(), w.table.to_string(),
            ];
            if let Err(e) = run_ok("ip", &to_refs(&args)) {
                actions.push(format!("warning: {e}"));
            }
        }
        run_ignore("ip", &["rule", "del", "fwmark", &w.mark.to_string()]);
        run_ok("ip", &["rule", "add", "fwmark", &w.mark.to_string(), "lookup", &w.table.to_string(), "priority", &w.priority.to_string()])?;
        actions.push(format!("WAN {} -> table {} mark {:#x} weight {}%", w.iface, w.table, w.mark, w.weight_pct));
    }

    // 3) Validate our rules are live; roll back on failure.
    let rules = exec::run("ip", &["rule", "show"]);
    let ok = plan.wans.iter().all(|w| {
        rules.stdout.contains(&format!("fwmark {:#x}", w.mark))
            && rules.stdout.contains(&format!("lookup {}", w.table))
    });
    if !ok || !exec::run("nft", &["list", "table", "ip", NFT_TABLE]).success {
        let _ = reset_inner();
        return Err("validation failed after apply; rolled back quanta-bond routing".to_string());
    }

    // 4) Persist ownership record (preserving v0.2 endpoint state).
    let mut st = state::load();
    st.routing = Some(state::RoutingState {
        wans: plan
            .wans
            .iter()
            .map(|w| OwnedWan { iface: w.iface.clone(), table: w.table, mark: w.mark, priority: w.priority })
            .collect(),
    });
    state::save(&st).map_err(|e| format!("save state: {e}"))?;
    actions.push("routing state saved".to_string());
    Ok(actions)
}

fn to_refs(args: &[String]) -> Vec<&str> {
    args.iter().map(|s| s.as_str()).collect()
}

fn reset_inner() -> Vec<String> {
    let mut actions = Vec::new();
    // Recorded WANs first.
    if let Some(routing) = state::load().routing {
        for w in &routing.wans {
            run_ignore("ip", &["rule", "del", "fwmark", &w.mark.to_string()]);
            run_ignore("ip", &["route", "flush", "table", &w.table.to_string()]);
            actions.push(format!("removed rule/table for {}", w.iface));
        }
    }
    // Sweep anything left in our reserved range (crash-safe cleanup):
    // only fwmark rules pointing at tables 1000..1016 are ours by contract.
    let rules = exec::run("ip", &["rule", "show"]).stdout;
    let mut marks: Vec<String> = Vec::new();
    for line in rules.lines() {
        if let Some((_, rest)) = line.split_once("fwmark ") {
            let mark = rest.split_whitespace().next().unwrap_or("");
            if let Some(table_tok) = line.split("lookup ").nth(1) {
                let table: u32 = table_tok.split_whitespace().next().unwrap_or("").parse().unwrap_or(0);
                if (TABLE_BASE..TABLE_BASE + MAX_WANS as u32).contains(&table) && !marks.contains(&mark.to_string()) {
                    marks.push(mark.to_string());
                }
            }
        }
    }
    for m in &marks {
        run_ignore("ip", &["rule", "del", "fwmark", m]);
        actions.push(format!("removed leftover fwmark rule {m}"));
    }
    for slot in 0..MAX_WANS as u32 {
        run_ignore("ip", &["route", "flush", "table", &(TABLE_BASE + slot).to_string()]);
    }
    run_ignore("nft", &["delete", "table", "ip", NFT_TABLE]);
    actions.push("deleted nft table ip quanta_bond (if present)".to_string());
    actions
}

/// `quanta-bond reset-routing`: remove everything apply() installed,
/// nothing else. Safe to run when nothing was applied.
pub fn reset() -> Result<Vec<String>, String> {
    if !exec::is_root() {
        return Err("root privileges required to reset routing".to_string());
    }
    let mut actions = reset_inner();
    let mut st = state::load();
    st.routing = None;
    state::save(&st).map_err(|e| format!("save state: {e}"))?;
    actions.push("main routing table (NetworkManager) untouched".to_string());
    Ok(actions)
}

/// Current-state summary for `routing show` / `stats`.
pub fn show() -> String {
    let mut out = String::new();
    match state::load().routing {
        Some(r) if !r.wans.is_empty() => {
            out.push_str("applied WANs:\n");
            for w in &r.wans {
                out.push_str(&format!("  {} table {} mark {:#x} priority {}\n", w.iface, w.table, w.mark, w.priority));
            }
        }
        _ => out.push_str("applied WANs: none\n"),
    }
    let rules = exec::run("ip", &["rule", "show"]);
    let ours: Vec<&str> = rules.stdout.lines().filter(|l| l.contains("fwmark")).collect();
    out.push_str(&format!("fwmark rules: {}\n", if ours.is_empty() { "none".to_string() } else { ours.join("\n  ") }));
    let nft_list = exec::run("nft", &["list", "table", "ip", NFT_TABLE]);
    let nft_state = if nft_list.success {
        "present"
    } else if nft_list.stderr.contains("Could not run nft") {
        "unknown (nft not on PATH)"
    } else if nft_list.stderr.contains("No such file") {
        "absent"
    } else {
        // e.g. non-root: nft cannot read tables; don't claim "absent".
        "unknown (re-run with sudo to read nft state)"
    };
    out.push_str(&format!("nft table ip {NFT_TABLE}: {nft_state}\n"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::Interface;

    fn iface(name: &str) -> Interface {
        Interface {
            name: name.to_string(),
            kind: "wifi".to_string(),
            ipv4: vec!["192.168.1.75".to_string()],
            ipv6: vec![],
            gateway4: Some("192.168.1.254".to_string()),
            networks4: vec!["192.168.1.0/24".to_string()],
        }
    }

    fn report(name: &str, up: bool, latency: f64) -> ProbeReport {
        ProbeReport {
            iface: name.to_string(),
            health: if up { Health::Up } else { Health::Down },
            gateway_ok: up,
            internet_ok: up,
            dns_ok: true,
            latency_ms: Some(latency),
            loss_pct: Some(0.0),
        }
    }

    #[test]
    fn bucket_boundaries() {
        let w = [75u32, 25];
        assert_eq!(pick_bucket(0, &w), Some(0));
        assert_eq!(pick_bucket(74, &w), Some(0));
        assert_eq!(pick_bucket(75, &w), Some(1));
        assert_eq!(pick_bucket(99, &w), Some(1));
        assert_eq!(pick_bucket(50, &[0, 100]), Some(1));
        assert_eq!(pick_bucket(0, &[]), None);
    }

    #[test]
    fn normalize_sums_to_100() {
        assert_eq!(normalize_pcts(&[1.0, 1.0, 1.0]), vec![34, 33, 33]);
        assert_eq!(normalize_pcts(&[3.0, 1.0]), vec![75, 25]);
        assert_eq!(normalize_pcts(&[0.0, 0.0]), vec![0, 0]);
        assert_eq!(normalize_pcts(&[]), Vec::<u32>::new());
    }

    #[test]
    fn equal_strategy_splits_evenly() {
        let cfg = Config { strategy: "equal".to_string(), ..Config::default() };
        let ifaces = vec![iface("wlan0"), iface("eth0")];
        let reps = vec![report("wlan0", true, 10.0), report("eth0", true, 40.0)];
        let plan = build_plan(&ifaces, &reps, &cfg);
        assert!(plan.applicable());
        assert_eq!(plan.wans.iter().map(|w| w.weight_pct).collect::<Vec<_>>(), vec![50, 50]);
    }

    #[test]
    fn weighted_strategy_uses_config() {
        let mut cfg = Config { strategy: "weighted".to_string(), ..Config::default() };
        cfg.iface_weights.insert("wlan0".to_string(), 3);
        cfg.iface_weights.insert("eth0".to_string(), 1);
        let ifaces = vec![iface("wlan0"), iface("eth0")];
        let reps = vec![report("wlan0", true, 10.0), report("eth0", true, 10.0)];
        let plan = build_plan(&ifaces, &reps, &cfg);
        assert_eq!(plan.wans.iter().map(|w| w.weight_pct).collect::<Vec<_>>(), vec![75, 25]);
    }

    #[test]
    fn latency_strategy_favors_low_latency() {
        let cfg = Config { strategy: "latency".to_string(), ..Config::default() };
        let ifaces = vec![iface("wlan0"), iface("eth0")];
        let reps = vec![report("wlan0", true, 10.0), report("eth0", true, 20.0)];
        let plan = build_plan(&ifaces, &reps, &cfg);
        assert_eq!(plan.wans.iter().map(|w| w.weight_pct).collect::<Vec<_>>(), vec![67, 33]);
    }

    #[test]
    fn priority_strategy_first_preferred_only() {
        let mut cfg = Config { strategy: "priority".to_string(), ..Config::default() };
        cfg.iface_priorities = vec!["eth0".to_string()];
        let ifaces = vec![iface("wlan0"), iface("eth0")];
        let reps = vec![report("wlan0", true, 10.0), report("eth0", true, 10.0)];
        let plan = build_plan(&ifaces, &reps, &cfg);
        // Only the preferred WAN carries new traffic => not applicable as
        // load balancing (main table governs), plan documents intent.
        assert_eq!(plan.wans.len(), 1);
        assert_eq!(plan.wans[0].iface, "eth0");
        assert_eq!(plan.wans[0].weight_pct, 100);
        assert!(!plan.applicable());
    }

    #[test]
    fn down_interfaces_excluded_and_slots_stable() {
        let cfg = Config::default();
        let ifaces = vec![iface("wlan0"), iface("eth0"), iface("usb0")];
        let reps = vec![
            report("wlan0", true, 10.0),
            report("eth0", false, 10.0),
            report("usb0", true, 10.0),
        ];
        let plan = build_plan(&ifaces, &reps, &cfg);
        assert_eq!(plan.wans.len(), 2);
        // Slots from sorted names [eth0, usb0, wlan0]: eth0 would be 0,
        // usb0 is 1 -> table 1001/mark 2; wlan0 is 2 -> table 1002/mark 3.
        let usb = plan.wans.iter().find(|w| w.iface == "usb0").unwrap();
        assert_eq!((usb.table, usb.mark), (1001, 2));
        let wlan = plan.wans.iter().find(|w| w.iface == "wlan0").unwrap();
        assert_eq!((wlan.table, wlan.mark), (1002, 3));
    }

    #[test]
    fn single_wan_not_applicable() {
        let cfg = Config::default();
        let ifaces = vec![iface("wlan0")];
        let reps = vec![report("wlan0", true, 10.0)];
        let plan = build_plan(&ifaces, &reps, &cfg);
        assert_eq!(plan.wans.len(), 1);
        assert!(!plan.applicable());
    }

    #[test]
    fn plan_includes_other_wan_lan_routes() {
        // Regression: LAN DNS (192.168.1.254) assigned to the USB table was
        // routed out the wrong gateway and DNS broke while applied.
        let cfg = Config::default();
        let mut usb = iface("enp0s20f0u1");
        usb.ipv4 = vec!["10.249.108.136".to_string()];
        usb.networks4 = vec!["10.249.108.0/24".to_string()];
        usb.gateway4 = Some("10.249.108.14".to_string());
        let mut wifi = iface("wlp3s0");
        wifi.networks4 = vec!["192.168.1.0/24".to_string()];
        let ifaces = vec![usb, wifi];
        let reps = vec![report("enp0s20f0u1", true, 10.0), report("wlp3s0", true, 10.0)];
        let plan = build_plan(&ifaces, &reps, &cfg);
        assert!(plan.extra_routes.iter().any(|r| r.network == "192.168.1.0/24" && r.iface == "wlp3s0"));
        assert!(plan.extra_routes.iter().any(|r| r.network == "10.249.108.0/24" && r.iface == "enp0s20f0u1"));
        let cmds = plan_commands(&plan).join("\n");
        // USB table must contain the Wi-Fi LAN route and vice versa.
        assert!(cmds.contains("192.168.1.0/24 dev wlp3s0 src 192.168.1.75 table 1000"));
        assert!(cmds.contains("10.249.108.0/24 dev enp0s20f0u1 src 10.249.108.136 table 1001"));
    }

    #[test]
    fn nft_ruleset_shape() {
        let cfg = Config { strategy: "equal".to_string(), ..Config::default() };
        let ifaces = vec![iface("wlan0"), iface("eth0")];
        let reps = vec![report("wlan0", true, 10.0), report("eth0", true, 10.0)];
        let plan = build_plan(&ifaces, &reps, &cfg);
        let rules = nft_ruleset(&plan);
        assert!(rules.contains("table ip quanta_bond"));
        assert!(rules.contains("numgen random mod 100 map"));
        assert!(rules.contains("meta mark == 0x0"));
        assert!(rules.contains("ct mark set meta mark"));
        assert!(rules.contains("masquerade"));
        // Private/LAN destinations (incl. LAN DNS servers) stay unmarked.
        assert!(rules.contains("192.168.0.0/16"));
        assert!(rules.contains("10.0.0.0/8"));
        assert!(rules.contains("0-49 : 0x2") || rules.contains("0-49 : 0x1"));
        assert!(rules.contains("50-99 :"));
        let cmds = plan_commands(&plan);
        assert!(cmds.iter().any(|c| c.contains("ip rule add fwmark")));
        assert!(cmds.iter().any(|c| c.contains("table 100")));
    }

    #[test]
    fn atomic_payload_swaps_in_one_transaction() {
        // v0.3.3 regression: reload must be a single `nft -f -` payload —
        // pre-create, delete, recreate — never a separate delete command
        // followed by loading a fixed /tmp file.
        let cfg = Config { strategy: "equal".to_string(), ..Config::default() };
        let ifaces = vec![iface("wlan0"), iface("eth0")];
        let reps = vec![report("wlan0", true, 10.0), report("eth0", true, 10.0)];
        let plan = build_plan(&ifaces, &reps, &cfg);
        let payload = nft_atomic_payload(&plan);
        let precreate = payload.find("table ip quanta_bond {}").expect("pre-create empty table");
        let delete = payload.find("delete table ip quanta_bond").expect("delete in payload");
        let recreated = payload[delete..].find("table ip quanta_bond {").expect("recreated table after delete") + delete;
        assert!(precreate < delete && delete < recreated, "order: pre-create < delete < recreate");
        assert_eq!(payload.matches("delete table ip quanta_bond").count(), 1);
        let cmds = plan_commands(&plan).join("\n");
        assert!(cmds.contains("nft -f -"), "plan must show stdin load: {cmds}");
        assert!(!cmds.contains("quanta-bond.nft"), "no fixed temp file: {cmds}");
        assert!(!cmds.contains("nft delete table"), "no separate delete-then-load: {cmds}");
    }

    #[test]
    fn signature_changes_with_weights() {
        let cfg = Config { strategy: "equal".to_string(), ..Config::default() };
        let ifaces = vec![iface("wlan0"), iface("eth0")];
        let reps = vec![report("wlan0", true, 10.0), report("eth0", true, 10.0)];
        let a = build_plan(&ifaces, &reps, &cfg).signature();
        let mut cfg2 = cfg.clone();
        cfg2.iface_weights.insert("wlan0".to_string(), 9);
        cfg2.strategy = "weighted".to_string();
        let b = build_plan(&ifaces, &reps, &cfg2).signature();
        assert_ne!(a, b);
    }
}
