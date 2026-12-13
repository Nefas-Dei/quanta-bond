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
//! the sole remaining path. v0.4 adds the same design per-family for
//! IPv6 (`table ip6 quanta_bond6`, tables `2000+slot`, marks
//! `0x100+slot`): each family is balanced only with >= 2 healthy WANs
//! for that family, and dropping below two tears down only that
//! family's marking. IPv6 source fixing mirrors v4 (per-mark
//! masquerade in the ip6 nat postrouting chain; measured 2026-12-13:
//! route-level `src` is ignored after fwmark reroute, masquerade
//! rewrites the source to the egress WAN — see PLAN.md v0.4 §1).

use std::collections::HashMap;

use crate::config::Config;
use crate::exec;
use crate::health::{Health, ProbeReport, ProbeReport6};
use crate::net::Interface;
use crate::state::{self, OwnedWan};

pub const TABLE_BASE: u32 = 1000;
pub const MAX_WANS: usize = 16;
pub const RULE_PRIORITY_BASE: u32 = 10000;
pub const NFT_TABLE: &str = "quanta_bond";
/// IPv6 (v0.4) numbering, kept disjoint from the v4 ranges.
pub const TABLE6_BASE: u32 = 2000;
pub const MARK6_BASE: u32 = 0x100;
pub const RULE6_PRIORITY_BASE: u32 = 20000;
pub const NFT_TABLE6: &str = "quanta_bond6";

/// Address family a WAN plan belongs to. Everything family-specific
/// (ip command prefix, table/mark ranges, nft table) hangs off this.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    V4,
    V6,
}

impl Family {
    pub fn ip_args(&self) -> Vec<&'static str> {
        match self {
            Family::V4 => vec![],
            Family::V6 => vec!["-6"],
        }
    }
    pub fn table_base(&self) -> u32 {
        match self {
            Family::V4 => TABLE_BASE,
            Family::V6 => TABLE6_BASE,
        }
    }
    pub fn rule_priority_base(&self) -> u32 {
        match self {
            Family::V4 => RULE_PRIORITY_BASE,
            Family::V6 => RULE6_PRIORITY_BASE,
        }
    }
    pub fn nft_family(&self) -> &'static str {
        match self {
            Family::V4 => "ip",
            Family::V6 => "ip6",
        }
    }
    pub fn nft_table(&self) -> &'static str {
        match self {
            Family::V4 => NFT_TABLE,
            Family::V6 => NFT_TABLE6,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Family::V4 => "IPv4",
            Family::V6 => "IPv6",
        }
    }
    pub fn wans<'a>(&self, plan: &'a RoutingPlan) -> &'a [WanPlan] {
        match self {
            Family::V4 => &plan.wans,
            Family::V6 => &plan.wans6,
        }
    }
    pub fn extra_routes<'a>(&self, plan: &'a RoutingPlan) -> &'a [ExtraRoute] {
        match self {
            Family::V4 => &plan.extra_routes,
            Family::V6 => &plan.extra_routes6,
        }
    }
}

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
    /// v0.4 IPv6 WANs (same WanPlan shape; IPv6 addresses/gateways).
    pub wans6: Vec<WanPlan>,
    pub extra_routes6: Vec<ExtraRoute>,
}

fn wan_signature(w: &WanPlan) -> String {
    // Includes src/gateway so an address or gateway change alone
    // re-triggers apply (v0.4: fixes latent v4 DHCP-renewal staleness
    // and covers IPv6 privacy-address rotation).
    format!(
        "{}:{}:{}:{}:{}:{}:{}",
        w.iface,
        w.src_ip,
        w.gateway.as_deref().unwrap_or("-"),
        w.table,
        w.mark,
        w.priority,
        w.weight_pct
    )
}

impl RoutingPlan {
    /// Load balancing for a family is only applied with at least two
    /// healthy WANs for that family; with one, the main table already
    /// does the right thing and we must never risk breaking the sole path.
    pub fn applicable_family(&self, family: Family) -> bool {
        family.wans(self).len() >= 2
    }

    pub fn applicable4(&self) -> bool {
        self.applicable_family(Family::V4)
    }

    pub fn applicable6(&self) -> bool {
        self.applicable_family(Family::V6)
    }

    /// True when at least one family would be balanced.
    pub fn applicable(&self) -> bool {
        self.applicable4() || self.applicable6()
    }

    pub fn signature(&self) -> String {
        let p4 = self.wans.iter().map(wan_signature).collect::<Vec<_>>().join(",");
        let p6 = self.wans6.iter().map(wan_signature).collect::<Vec<_>>().join(",");
        format!("{p4}|{p6}")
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

fn raw_weight(strategy: &str, iface: &Interface, latency_ms: Option<f64>, loss_pct: Option<f64>, cfg: &Config) -> f64 {
    match strategy {
        "equal" => 1.0,
        "weighted" => cfg.iface_weights.get(&iface.name).copied().unwrap_or(1).max(1) as f64,
        "latency" => 1000.0 / latency_ms.unwrap_or(50.0).max(1.0),
        "health" => {
            let loss_factor = (1.0 - loss_pct.unwrap_or(0.0) / 100.0).clamp(0.05, 1.0);
            1000.0 / latency_ms.unwrap_or(50.0).max(1.0) * loss_factor
        }
        _ => 1.0,
    }
}

/// Family-specific view of an interface for plan building.
fn fam_src(iface: &Interface, family: Family) -> Option<String> {
    match family {
        Family::V4 => iface.ipv4.first().cloned(),
        Family::V6 => iface.ipv6.first().cloned(),
    }
}

fn fam_gateway(iface: &Interface, family: Family) -> Option<String> {
    match family {
        Family::V4 => iface.gateway4.clone(),
        Family::V6 => iface.gateway6.clone(),
    }
}

fn fam_networks<'a>(iface: &'a Interface, family: Family) -> &'a [String] {
    match family {
        Family::V4 => &iface.networks4,
        Family::V6 => &iface.networks6,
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

/// Build the WAN list for one family from discovered interfaces and a
/// health map (iface -> (is_up, latency_ms, loss_pct)). Only Up
/// interfaces with a usable source address participate (IPv6 WANs
/// additionally need a v6 default gateway). Table/mark slots are
/// assigned by sorted interface name (shared across families) so they
/// stay stable when another interface comes or goes.
fn build_family(
    ifaces: &[Interface],
    health: &HashMap<String, (bool, Option<f64>, Option<f64>)>,
    family: Family,
    cfg: &Config,
) -> (Vec<WanPlan>, Vec<ExtraRoute>) {
    let mut sorted_names: Vec<&str> = ifaces.iter().map(|i| i.name.as_str()).collect();
    sorted_names.sort();
    let slot_of = |name: &str| sorted_names.iter().position(|n| *n == name).unwrap_or(0);

    let candidates: Vec<&Interface> = ifaces
        .iter()
        .filter(|i| fam_src(i, family).is_some())
        .filter(|i| family == Family::V4 || i.gateway6.is_some())
        .filter(|i| health.get(&i.name).map(|h| h.0).unwrap_or(false))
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
            .map(|i| {
                let h = health.get(&i.name).copied().unwrap_or((false, None, None));
                raw_weight(strategy, i, h.1, h.2, cfg)
            })
            .collect();
        normalize_pcts(&raw)
    };

    let mut extra_routes: Vec<ExtraRoute> = Vec::new();
    for iface in ifaces {
        if let Some(src) = fam_src(iface, family) {
            for net in fam_networks(iface, family) {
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
        let (table, mark, priority) = match family {
            Family::V4 => (
                TABLE_BASE + slot as u32,
                slot as u32 + 1,
                family.rule_priority_base() + slot as u32 * 10,
            ),
            Family::V6 => (
                TABLE6_BASE + slot as u32,
                MARK6_BASE + slot as u32,
                family.rule_priority_base() + slot as u32 * 10,
            ),
        };
        wans.push(WanPlan {
            iface: iface.name.clone(),
            src_ip: fam_src(iface, family).expect("candidate has src"),
            gateway: fam_gateway(iface, family),
            networks: fam_networks(iface, family).to_vec(),
            table,
            mark,
            priority,
            weight_pct: *pct,
        });
    }
    (wans, extra_routes)
}

/// Build an IPv4-only routing plan from discovered interfaces + health
/// reports (v0.3 behaviour, kept for callers/tests that only need v4).
pub fn build_plan(ifaces: &[Interface], reports: &[ProbeReport], cfg: &Config) -> RoutingPlan {
    let health: HashMap<String, (bool, Option<f64>, Option<f64>)> = reports
        .iter()
        .map(|r| (r.iface.clone(), (r.health == Health::Up, r.latency_ms, r.loss_pct)))
        .collect();
    let (wans, extra_routes) = build_family(ifaces, &health, Family::V4, cfg);
    RoutingPlan { wans, extra_routes, wans6: Vec::new(), extra_routes6: Vec::new() }
}

/// Build an IPv6-only routing plan from discovered interfaces + v6
/// health reports (v0.4).
pub fn build_plan6(ifaces: &[Interface], reports6: &[ProbeReport6], cfg: &Config) -> RoutingPlan {
    let health: HashMap<String, (bool, Option<f64>, Option<f64>)> = reports6
        .iter()
        .map(|r| (r.iface.clone(), (r.health == Health::Up, r.latency_ms, r.loss_pct)))
        .collect();
    let (wans6, extra_routes6) = build_family(ifaces, &health, Family::V6, cfg);
    RoutingPlan { wans: Vec::new(), extra_routes: Vec::new(), wans6, extra_routes6 }
}

/// Build a combined per-family plan. IPv6 WANs are included only when
/// `cfg.ipv6_balancing_enabled()`; each family then applies/fails over
/// independently (>= 2 healthy WANs for that family).
pub fn build_plan_both(
    ifaces: &[Interface],
    reports: &[ProbeReport],
    reports6: &[ProbeReport6],
    cfg: &Config,
) -> RoutingPlan {
    let mut plan = build_plan(ifaces, reports, cfg);
    if cfg.ipv6_balancing_enabled() {
        let p6 = build_plan6(ifaces, reports6, cfg);
        plan.wans6 = p6.wans6;
        plan.extra_routes6 = p6.extra_routes6;
    }
    plan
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
fn nft_ruleset_for(wans: &[WanPlan], family: Family) -> String {
    let mut ranges = String::new();
    let mut acc = 0u32;
    for w in wans {
        let lo = acc;
        acc += w.weight_pct;
        if ranges.is_empty() {
            ranges.push_str(&format!("{}-{} : {:#x}", lo, acc - 1, w.mark));
        } else {
            ranges.push_str(&format!(", {}-{} : {:#x}", lo, acc - 1, w.mark));
        }
    }
    let masquerade: String = wans
        .iter()
        .map(|w| format!("\t\tmark {:#x} masquerade\n", w.mark))
        .collect();
    let (fam, table, bypass) = match family {
        Family::V4 => (
            "ip",
            NFT_TABLE,
            "ip daddr { 127.0.0.0/8, 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 169.254.0.0/16, 100.64.0.0/10, 224.0.0.0/4, 255.255.255.255 }",
        ),
        Family::V6 => (
            "ip6",
            NFT_TABLE6,
            // Loopback, ULA, link-local (incl. LAN DNS over v6), multicast.
            "ip6 daddr { ::1/128, fc00::/7, fe80::/10, ff00::/8 }",
        ),
    };
    format!(
        "table {fam} {table} {{\n\
        \tchain output {{\n\
        \t\ttype route hook output priority mangle; policy accept;\n\
        \t\tct mark != 0x0 meta mark set ct mark\n\
        \t\t{bypass} return\n\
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

/// IPv4 nftables ruleset for a plan (v0.3 behaviour).
pub fn nft_ruleset(plan: &RoutingPlan) -> String {
    nft_ruleset_for(&plan.wans, Family::V4)
}

/// IPv6 nftables ruleset for a plan (v0.4). Same empirical design as
/// v4 — including per-mark masquerade, which the 2026-12-13 netns
/// experiments showed is also the working source fix for ip6
/// (route-level `src` was ignored after fwmark reroute).
pub fn nft_ruleset6(plan: &RoutingPlan) -> String {
    nft_ruleset_for(&plan.wans6, Family::V6)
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
fn nft_atomic_payload_for(wans: &[WanPlan], family: Family) -> String {
    format!(
        "table {} {} {{}}\ndelete table {} {}\n{}",
        family.nft_family(),
        family.nft_table(),
        family.nft_family(),
        family.nft_table(),
        nft_ruleset_for(wans, family)
    )
}

pub fn nft_atomic_payload(plan: &RoutingPlan) -> String {
    nft_atomic_payload_for(&plan.wans, Family::V4)
}

/// Atomic-reload payload for the IPv6 table (see [`nft_atomic_payload`]).
pub fn nft_atomic_payload6(plan: &RoutingPlan) -> String {
    nft_atomic_payload_for(&plan.wans6, Family::V6)
}

/// Human-readable form of every command apply() would run (dry-run output).
pub fn plan_commands(plan: &RoutingPlan) -> Vec<String> {
    let mut out = Vec::new();
    for family in [Family::V4, Family::V6] {
        let wans = family.wans(plan);
        if wans.is_empty() {
            continue;
        }
        let ip_prefix = match family {
            Family::V4 => "ip",
            Family::V6 => "ip -6",
        };
        out.push(format!(
            "# {} ({}): nft -f -  (atomic single-transaction payload on stdin; contents below)",
            family.label(),
            family.nft_table()
        ));
        for line in nft_atomic_payload_for(wans, family).lines() {
            out.push(format!("#   {line}"));
        }
        for w in wans {
            let default = match &w.gateway {
                Some(gw) => format!("default via {} dev {} src {}", gw, w.iface, w.src_ip),
                None => format!("default dev {} scope link src {}", w.iface, w.src_ip),
            };
            out.push(format!("{ip_prefix} route replace {} table {}", default, w.table));
            for net in &w.networks {
                out.push(format!(
                    "{ip_prefix} route replace {} dev {} src {} table {}",
                    net, w.iface, w.src_ip, w.table
                ));
            }
            for er in family.extra_routes(plan) {
                if !w.networks.contains(&er.network) {
                    out.push(format!(
                        "{ip_prefix} route replace {} dev {} src {} table {}   # LAN route via {}",
                        er.network, er.iface, er.src_ip, w.table, er.iface
                    ));
                }
            }
            out.push(format!(
                "{ip_prefix} rule add fwmark {} lookup {} priority {}",
                w.mark, w.table, w.priority
            ));
        }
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

/// Apply a plan: atomically replace our nft tables, per-WAN tables and
/// fwmark rules per family; validate; roll back that family on failure.
/// Main tables (NetworkManager) are never modified. Per family, when
/// fewer than two WANs are healthy this is *not* a no-op if a previous
/// plan was applied: that family's marking is torn down (see below),
/// so no new flow can be marked towards a dead WAN, while the other
/// family keeps balancing.
pub fn apply(plan: &RoutingPlan) -> Result<Vec<String>, String> {
    let mut actions = Vec::new();
    if !exec::is_root() {
        return Err("root privileges required to apply routing (run under sudo or the service)".to_string());
    }

    let mut persisted4: Vec<OwnedWan> = Vec::new();
    let mut persisted6: Vec<OwnedWan> = Vec::new();
    for family in [Family::V4, Family::V6] {
        if plan.applicable_family(family) {
            apply_family(plan, family, &mut actions)?;
            let owned: Vec<OwnedWan> = family
                .wans(plan)
                .iter()
                .map(|w| OwnedWan { iface: w.iface.clone(), table: w.table, mark: w.mark, priority: w.priority })
                .collect();
            match family {
                Family::V4 => persisted4 = owned,
                Family::V6 => persisted6 = owned,
            }
        } else {
            // Per-family failover (v0.3.3 fix, generalised in v0.4):
            // with <2 healthy WANs for this family the main table must
            // govern — but a previously applied plan's nft table,
            // fwmark rules and per-WAN tables may still be loaded.
            // Leaving them would keep marking ~weight% of new flows
            // (e.g. 75% at a 25/75 split) towards the dead WAN, where
            // they time out. Tear this family down; idempotent and
            // safe when nothing was ever applied.
            actions.push(format!(
                "{}: only {} healthy WAN(s); removing quanta-bond {} routing so the main table governs",
                family.label(),
                family.wans(plan).len(),
                family.label()
            ));
            actions.extend(reset_inner_family(family));
        }
    }

    // Persist ownership (preserving v0.2 endpoint state). Families that
    // were torn down persist as absent, matching reality.
    let mut st = state::load();
    let had_routing = st.routing.is_some();
    let any_applied = !persisted4.is_empty() || !persisted6.is_empty();
    st.routing = if any_applied {
        Some(state::RoutingState { wans: persisted4, wans6: persisted6 })
    } else {
        None
    };
    if any_applied || had_routing {
        state::save(&st).map_err(|e| format!("save state: {e}"))?;
        actions.push(if any_applied {
            "routing state saved".to_string()
        } else {
            "routing state cleared (main table in control)".to_string()
        });
    }
    Ok(actions)
}

/// Install one family's nft table (atomic `nft -f -`), per-WAN tables
/// and fwmark rules, then validate. On validation failure that
/// family's state is rolled back and an error returned.
fn apply_family(plan: &RoutingPlan, family: Family, actions: &mut Vec<String>) -> Result<(), String> {
    let wans = family.wans(plan);
    let extra_routes = family.extra_routes(plan);
    let prefix = family.ip_args();
    let with_prefix = |args: &[&str]| -> Vec<String> {
        prefix.iter().chain(args.iter()).map(|s| s.to_string()).collect()
    };

    // 1) nft table: atomic replace in a single `nft -f -` transaction,
    //    fed on stdin — no fixed /tmp path, no delete-then-load window.
    let payload = nft_atomic_payload_for(wans, family);
    let load = exec::run_stdin("nft", &["-f", "-"], &payload);
    if !load.success {
        let hint = if load.stderr.contains("Could not run nft") {
            " (nft binary not found on PATH: install nftables, or use the NixOS module / flake package wrapper which provides it)"
        } else {
            ""
        };
        return Err(format!("nft -f - failed: {}{hint}", load.stderr.trim()));
    }
    actions.push(format!("loaded nft table {} {}", family.nft_family(), family.nft_table()));

    // 2) Per-WAN tables + fwmark rules.
    for w in wans {
        let mut route_args: Vec<String> = prefix.iter().map(|s| s.to_string()).collect();
        route_args.extend(["route".into(), "replace".into(), "default".into()]);
        match &w.gateway {
            Some(gw) => route_args.extend(["via".into(), gw.clone()]),
            None => route_args.extend(["scope".into(), "link".into()]),
        }
        route_args.extend(["dev".into(), w.iface.clone(), "src".into(), w.src_ip.clone(), "table".into(), w.table.to_string()]);
        run_ok("ip", &to_refs(&route_args))?;
        for net in &w.networks {
            let mut args: Vec<String> = prefix.iter().map(|s| s.to_string()).collect();
            args.extend([
                "route".to_string(), "replace".to_string(), net.clone(),
                "dev".to_string(), w.iface.clone(),
                "src".to_string(), w.src_ip.clone(),
                "table".to_string(), w.table.to_string(),
            ]);
            if let Err(e) = run_ok("ip", &to_refs(&args)) {
                actions.push(format!("warning: {e}"));
            }
        }
        // LAN routes of the other WANs, so e.g. a LAN DNS server stays
        // reachable through its own interface from any table.
        for er in extra_routes {
            if w.networks.contains(&er.network) {
                continue; // own LAN route already added above
            }
            let mut args: Vec<String> = prefix.iter().map(|s| s.to_string()).collect();
            args.extend([
                "route".to_string(), "replace".to_string(), er.network.clone(),
                "dev".to_string(), er.iface.clone(),
                "src".to_string(), er.src_ip.clone(),
                "table".to_string(), w.table.to_string(),
            ]);
            if let Err(e) = run_ok("ip", &to_refs(&args)) {
                actions.push(format!("warning: {e}"));
            }
        }
        let del_args = with_prefix(&["rule", "del", "fwmark", &w.mark.to_string()]);
        run_ignore("ip", &to_refs(&del_args));
        let add_args = with_prefix(&[
            "rule", "add", "fwmark", &w.mark.to_string(),
            "lookup", &w.table.to_string(),
            "priority", &w.priority.to_string(),
        ]);
        run_ok("ip", &to_refs(&add_args))?;
        match family {
            Family::V4 => actions.push(format!("WAN {} -> table {} mark {:#x} weight {}%", w.iface, w.table, w.mark, w.weight_pct)),
            Family::V6 => actions.push(format!("IPv6 WAN {} -> table {} mark {:#x} weight {}%", w.iface, w.table, w.mark, w.weight_pct)),
        }
    }

    // 3) Validate our rules are live; roll back this family on failure.
    let rules = exec::run("ip", &to_refs(&with_prefix(&["rule", "show"])));
    let ok = wans.iter().all(|w| {
        rules.stdout.contains(&format!("fwmark {:#x}", w.mark))
            && rules.stdout.contains(&format!("lookup {}", w.table))
    });
    let nft_ok = exec::run("nft", &["list", "table", family.nft_family(), family.nft_table()]).success;
    if !ok || !nft_ok {
        let _ = reset_inner_family(family);
        return Err(format!(
            "validation failed after {} apply; rolled back quanta-bond {} routing",
            family.label(),
            family.label()
        ));
    }
    Ok(())
}


fn to_refs(args: &[String]) -> Vec<&str> {
    args.iter().map(|s| s.as_str()).collect()
}

/// Remove everything quanta-bond installed for one family: recorded
/// WAN rules/tables, any leftover fwmark rules pointing at our table
/// range (crash-safe sweep; only our contract ranges are touched),
/// all our per-WAN tables, and our nft table.
fn reset_inner_family(family: Family) -> Vec<String> {
    let mut actions = Vec::new();
    let prefix = family.ip_args();
    let with_prefix = |args: &[&str]| -> Vec<String> {
        prefix.iter().chain(args.iter()).map(|s| s.to_string()).collect()
    };
    // Recorded WANs first.
    if let Some(routing) = state::load().routing {
        let recorded = match family {
            Family::V4 => &routing.wans,
            Family::V6 => &routing.wans6,
        };
        for w in recorded {
            run_ignore("ip", &to_refs(&with_prefix(&["rule", "del", "fwmark", &w.mark.to_string()])));
            run_ignore("ip", &to_refs(&with_prefix(&["route", "flush", "table", &w.table.to_string()])));
            actions.push(format!("removed rule/table for {}", w.iface));
        }
    }
    let base = family.table_base();
    let rules = exec::run("ip", &to_refs(&with_prefix(&["rule", "show"]))).stdout;
    let mut marks: Vec<String> = Vec::new();
    for line in rules.lines() {
        if let Some((_, rest)) = line.split_once("fwmark ") {
            let mark = rest.split_whitespace().next().unwrap_or("");
            if let Some(table_tok) = line.split("lookup ").nth(1) {
                let table: u32 = table_tok.split_whitespace().next().unwrap_or("").parse().unwrap_or(0);
                if (base..base + MAX_WANS as u32).contains(&table) && !marks.contains(&mark.to_string()) {
                    marks.push(mark.to_string());
                }
            }
        }
    }
    for m in &marks {
        run_ignore("ip", &to_refs(&with_prefix(&["rule", "del", "fwmark", m])));
        actions.push(format!("removed leftover {} fwmark rule {m}", family.label()));
    }
    for slot in 0..MAX_WANS as u32 {
        run_ignore("ip", &to_refs(&with_prefix(&["route", "flush", "table", &(base + slot).to_string()])));
    }
    run_ignore("nft", &["delete", "table", family.nft_family(), family.nft_table()]);
    actions.push(format!(
        "deleted nft table {} {} (if present)",
        family.nft_family(),
        family.nft_table()
    ));
    actions
}

/// Remove everything apply() installed, both families.
fn reset_inner() -> Vec<String> {
    let mut actions = reset_inner_family(Family::V4);
    actions.extend(reset_inner_family(Family::V6));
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

fn nft_table_state(family_word: &str, table: &str) -> &'static str {
    let nft_list = exec::run("nft", &["list", "table", family_word, table]);
    if nft_list.success {
        "present"
    } else if nft_list.stderr.contains("Could not run nft") {
        "unknown (nft not on PATH)"
    } else if nft_list.stderr.contains("No such file") {
        "absent"
    } else {
        // e.g. non-root: nft cannot read tables; don't claim "absent".
        "unknown (re-run with sudo to read nft state)"
    }
}

/// Current-state summary for `routing show` / `stats`.
pub fn show() -> String {
    let mut out = String::new();
    let routing = state::load().routing;
    let applied = |list: &[OwnedWan]| -> bool { !list.is_empty() };
    match &routing {
        Some(r) if applied(&r.wans) => {
            out.push_str("applied WANs:\n");
            for w in &r.wans {
                out.push_str(&format!("  {} table {} mark {:#x} priority {}\n", w.iface, w.table, w.mark, w.priority));
            }
        }
        _ => out.push_str("applied WANs: none\n"),
    }
    match &routing {
        Some(r) if applied(&r.wans6) => {
            out.push_str("applied WANs (IPv6):\n");
            for w in &r.wans6 {
                out.push_str(&format!("  {} table {} mark {:#x} priority {}\n", w.iface, w.table, w.mark, w.priority));
            }
        }
        _ => out.push_str("applied WANs (IPv6): none\n"),
    }
    for family in [Family::V4, Family::V6] {
        let prefix = family.ip_args();
        let mut args: Vec<&str> = prefix.clone();
        args.extend(["rule", "show"]);
        let rules = exec::run("ip", &args);
        let ours: Vec<&str> = rules.stdout.lines().filter(|l| l.contains("fwmark")).collect();
        let label = match family {
            Family::V4 => "fwmark rules",
            Family::V6 => "fwmark (IPv6) rules",
        };
        out.push_str(&format!("{label}: {}\n", if ours.is_empty() { "none".to_string() } else { ours.join("\n  ") }));
    }
    out.push_str(&format!(
        "nft table {} {}: {}\n",
        Family::V4.nft_family(),
        NFT_TABLE,
        nft_table_state(Family::V4.nft_family(), NFT_TABLE)
    ));
    out.push_str(&format!(
        "nft table {} {}: {}\n",
        Family::V6.nft_family(),
        NFT_TABLE6,
        nft_table_state(Family::V6.nft_family(), NFT_TABLE6)
    ));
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
            gateway6: None,
            networks6: vec![],
        }
    }

    fn iface6(name: &str) -> Interface {
        let mut i = iface(name);
        i.ipv6 = vec!["2001:db8::75".to_string()];
        i.gateway6 = Some("fe80::1".to_string());
        i.networks6 = vec!["2001:db8::/64".to_string()];
        i
    }

    fn report6(name: &str, up: bool, latency: f64) -> ProbeReport6 {
        ProbeReport6 {
            iface: name.to_string(),
            health: if up { Health::Up } else { Health::Down },
            gateway_ok: up,
            internet_ok: up,
            latency_ms: Some(latency),
            loss_pct: Some(0.0),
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
    fn v6_plan_tables_marks_and_shape() {
        // v0.4: IPv6 WANs get the 2000+ table / 0x100+ mark ranges with
        // slots from sorted names (same slot as their v4 counterpart).
        let cfg = Config { strategy: "equal".to_string(), ..Config::default() };
        let ifaces = vec![iface6("wlan0"), iface6("eth0")];
        let reps6 = vec![report6("wlan0", true, 10.0), report6("eth0", true, 10.0)];
        let plan = build_plan6(&ifaces, &reps6, &cfg);
        assert!(plan.applicable6());
        assert!(!plan.applicable4());
        assert!(plan.applicable());
        let eth = plan.wans6.iter().find(|w| w.iface == "eth0").unwrap();
        assert_eq!((eth.table, eth.mark, eth.priority), (2000, 0x100, 20000));
        let wlan = plan.wans6.iter().find(|w| w.iface == "wlan0").unwrap();
        assert_eq!((wlan.table, wlan.mark), (2001, 0x101));
        assert_eq!(eth.gateway.as_deref(), Some("fe80::1"));
        let rules = nft_ruleset6(&plan);
        assert!(rules.contains("table ip6 quanta_bond6"));
        assert!(rules.contains("fe80::/10"));
        assert!(rules.contains("fc00::/7"));
        assert!(rules.contains("masquerade"));
        let payload = nft_atomic_payload6(&plan);
        assert!(payload.starts_with("table ip6 quanta_bond6 {}\ndelete table ip6 quanta_bond6\ntable ip6 quanta_bond6 {"));
        let cmds = plan_commands(&plan).join("\n");
        assert!(cmds.contains("ip -6 rule add fwmark 256 lookup 2000"), "cmds: {cmds}");
    }

    #[test]
    fn per_family_applicability_is_independent() {
        // 2 healthy v4 WANs + only 1 healthy v6 WAN (the common home
        // case): v4 balances, v6 stays on the main table.
        let cfg = Config::default();
        let ifaces = vec![iface6("wlan0"), iface6("eth0")];
        let reps = vec![report("wlan0", true, 10.0), report("eth0", true, 10.0)];
        let reps6 = vec![report6("wlan0", true, 10.0), report6("eth0", false, 10.0)];
        let plan = build_plan_both(&ifaces, &reps, &reps6, &cfg);
        assert!(plan.applicable4());
        assert!(!plan.applicable6());
        assert!(plan.applicable());
        // 1+1: neither family balances.
        let reps1 = vec![report("wlan0", true, 10.0), report("eth0", false, 10.0)];
        let plan1 = build_plan_both(&ifaces, &reps1, &reps6, &cfg);
        assert!(!plan1.applicable());
    }

    #[test]
    fn signature_changes_with_v6_source() {
        // Address rotation (privacy addresses) must re-trigger apply:
        // same interface/weights/tables, different v6 source => new sig.
        let cfg = Config { strategy: "equal".to_string(), ..Config::default() };
        let mut a = iface6("wlan0");
        a.ipv6 = vec!["2001:db8::aaaa".to_string()];
        let mut b = iface6("wlan0");
        b.ipv6 = vec!["2001:db8::bbbb".to_string()];
        let e = iface6("eth0");
        let sig = |x: &Interface| {
            let ifaces = vec![x.clone(), e.clone()];
            let reps6 = vec![report6("wlan0", true, 10.0), report6("eth0", true, 10.0)];
            build_plan6(&ifaces, &reps6, &cfg).signature()
        };
        assert_ne!(sig(&a), sig(&b));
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
