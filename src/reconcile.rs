// Copyright 2026 Nefas Dei
//
// SPDX-License-Identifier: Apache-2.0

use std::collections::HashSet;

use crate::config::Config;
use crate::mptcp;
use crate::net;
use crate::state::{self, OwnedEndpoint};

#[derive(Debug, Clone, Default)]
pub struct ReconcileReport {
    pub management_enabled: bool,
    pub actions: Vec<String>,
    pub errors: Vec<String>,
    pub desired_count: usize,
    pub existing_count: usize,
}

pub fn run(config: &Config) -> ReconcileReport {
    let mut report = ReconcileReport {
        management_enabled: config.management_enabled(),
        ..Default::default()
    };

    if !config.management_enabled() {
        report.actions.push("management disabled (conservative mode)".to_string());
        return report;
    }

    let ifaces = net::discover(config);
    let mut desired: Vec<(String, String)> = Vec::new();
    for iface in &ifaces {
        if config.ipv4_enabled {
            for addr in &iface.ipv4 {
                desired.push((addr.clone(), iface.name.clone()));
            }
        }
        if config.ipv6_enabled {
            for addr in &iface.ipv6 {
                desired.push((addr.clone(), iface.name.clone()));
            }
        }
    }
    // Deduplicate by address (keep first).
    let mut seen = HashSet::new();
    desired.retain(|(addr, _)| seen.insert(addr.clone()));
    report.desired_count = desired.len();

    let existing = mptcp::list();
    report.existing_count = existing.len();

    if !exec_root_available() {
        report.errors.push("root privileges or CAP_NET_ADMIN required for endpoint changes".to_string());
        return report;
    }

    let owned = state::load().owned;

    let desired_set: HashSet<(String, String)> = desired.iter().cloned().collect();

    let mut new_owned: Vec<OwnedEndpoint> = Vec::new();
    // Ensure desired endpoints exist.
    for (addr, dev) in &desired {
        if let Some(ep) = existing.iter().find(|e| e.address == *addr) {
            // Present already. Track ownership if we already owned it.
            if owned.iter().any(|o| o.address == *addr && o.dev == *dev) {
                new_owned.push(OwnedEndpoint {
                    address: addr.clone(),
                    dev: dev.clone(),
                    id: Some(ep.id),
                });
            }
        } else {
            match mptcp::add(addr, dev, &config.endpoint_flags) {
                Ok(()) => {
                    let refreshed = mptcp::list();
                    let id = refreshed
                        .iter()
                        .find(|e| e.address == *addr && e.dev.as_deref() == Some(dev.as_str()))
                        .map(|e| e.id);
                    new_owned.push(OwnedEndpoint {
                        address: addr.clone(),
                        dev: dev.clone(),
                        id,
                    });
                    report.actions.push(format!("added endpoint {} dev {}", addr, dev));
                }
                Err(e) => {
                    report.errors.push(format!("add {} failed: {}", addr, e));
                }
            }
        }
    }

    // Cleanup owned endpoints that are no longer desired.
    for owned_ep in &owned {
        let key = (owned_ep.address.clone(), owned_ep.dev.clone());
        if desired_set.contains(&key) {
            // Keep; ensure tracked (handled above if owned). If not present in new_owned, add.
            if !new_owned
                .iter()
                .any(|o| o.address == owned_ep.address && o.dev == owned_ep.dev)
            {
                let id = existing
                    .iter()
                    .find(|e| e.address == owned_ep.address)
                    .map(|e| e.id)
                    .or(owned_ep.id);
                new_owned.push(OwnedEndpoint {
                    address: owned_ep.address.clone(),
                    dev: owned_ep.dev.clone(),
                    id,
                });
            }
            continue;
        }
        // Stale: delete if present.
        if let Some(ep) = existing.iter().find(|e| e.address == owned_ep.address) {
            match mptcp::delete_id(ep.id) {
                Ok(()) => report.actions.push(format!("removed stale endpoint {}", owned_ep.address)),
                Err(e) => report.errors.push(format!("remove {} failed: {}", owned_ep.address, e)),
            }
        } else {
            report.actions.push(format!("stale endpoint {} already absent", owned_ep.address));
        }
    }

    // Deduplicate new_owned by (address, dev).
    let mut dedup: Vec<OwnedEndpoint> = Vec::new();
    for o in new_owned {
        if !dedup.iter().any(|x| x.address == o.address && x.dev == o.dev) {
            dedup.push(o);
        }
    }

    // Preserve any v0.3 routing ownership recorded in the same file.
    let mut st = state::load();
    st.owned = dedup;
    let _ = state::save(&st);

    if report.actions.is_empty() && report.errors.is_empty() {
        report.actions.push("no changes needed".to_string());
    }
    report
}

fn exec_root_available() -> bool {
    crate::exec::is_root()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_by_default() {
        let c = Config::default();
        let r = run(&c);
        assert!(!r.management_enabled);
    }
}