// Copyright 2026 Nefas Dei
//
// SPDX-License-Identifier: Apache-2.0

use serde::{Deserialize, Serialize};
use std::fs;


use crate::config;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnedEndpoint {
    pub address: String,
    pub dev: String,
    pub id: Option<u64>,
}

/// A WAN routing table/rule installed by v0.3 load balancing.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct OwnedWan {
    pub iface: String,
    pub table: u32,
    pub mark: u32,
    pub priority: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct RoutingState {
    #[serde(default)]
    pub wans: Vec<OwnedWan>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct State {
    #[serde(default)]
    pub owned: Vec<OwnedEndpoint>,
    /// v0.3 routing ownership; absent in v0.2-era state files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing: Option<RoutingState>,
}

pub fn load() -> State {
    let path = config::state_path();
    if !path.exists() {
        return State::default();
    }
    match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
        Err(_) => State::default(),
    }
}

pub fn save(state: &State) -> Result<(), String> {
    let path = config::state_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
    fs::write(&path, text).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v02_state_without_routing_parses() {
        let text = r#"{"owned":[{"address":"10.0.0.1","dev":"eth0","id":1}]}"#;
        let st: State = serde_json::from_str(text).unwrap();
        assert_eq!(st.owned.len(), 1);
        assert!(st.routing.is_none());
    }

    #[test]
    fn routing_state_roundtrip() {
        let st = State {
            owned: vec![],
            routing: Some(RoutingState {
                wans: vec![OwnedWan { iface: "wlan0".to_string(), table: 1001, mark: 2, priority: 10010 }],
            }),
        };
        let text = serde_json::to_string(&st).unwrap();
        let parsed: State = serde_json::from_str(&text).unwrap();
        assert_eq!(parsed.routing, st.routing);
    }

    #[test]
    fn owned_endpoint_equality() {
        let a = OwnedEndpoint {
            address: "10.0.0.1".to_string(),
            dev: "eth0".to_string(),
            id: Some(1),
        };
        let b = a.clone();
        assert_eq!(a, b);
    }
}