// Copyright 2026 Nefas Dei
//
// SPDX-License-Identifier: Apache-2.0

use serde_json::Value;

use crate::exec;

#[derive(Debug, Clone)]
pub struct Endpoint {
    pub id: u64,
    pub address: String,
    pub dev: Option<String>,
    #[allow(dead_code)]
    pub flags: Vec<String>,
}

pub fn list() -> Vec<Endpoint> {
    let result = exec::run("ip", &["-json", "mptcp", "endpoint", "show"]);
    if !result.success {
        return Vec::new();
    }
    let parsed: Value = serde_json::from_str(&result.stdout).unwrap_or(Value::Null);
    let arr = match parsed.as_array() {
        Some(a) => a,
        None => return Vec::new(),
    };
    let mut out = Vec::new();
    for obj in arr {
        let id = obj.get("id").and_then(|x| x.as_u64()).unwrap_or(0);
        let address = match obj.get("address").and_then(|x| x.as_str()) {
            Some(s) => s.to_string(),
            None => continue,
        };
        let dev = obj.get("dev").and_then(|x| x.as_str()).map(|s| s.to_string());
        let mut flags = Vec::new();
        for flag in ["signal", "subflow", "backup", "fullmesh", "laminar"] {
            if obj.get(flag).and_then(|x| x.as_bool()).unwrap_or(false) {
                flags.push(flag.to_string());
            }
        }
        out.push(Endpoint {
            id,
            address,
            dev,
            flags,
        });
    }
    out
}

pub fn add(address: &str, dev: &str, flags: &[String]) -> Result<(), String> {
    let mut args: Vec<String> = vec!["mptcp".to_string(), "endpoint".to_string(), "add".to_string(), address.to_string()];
    if !dev.is_empty() {
        args.push("dev".to_string());
        args.push(dev.to_string());
    }
    for flag in flags {
        args.push(flag.clone());
    }
    let result = exec::run_owned("ip", &args);
    if result.success {
        Ok(())
    } else {
        let msg = if result.stderr.trim().is_empty() {
            result.stdout.trim().to_string()
        } else {
            result.stderr.trim().to_string()
        };
        Err(msg)
    }
}

pub fn delete_id(id: u64) -> Result<(), String> {
    let args = vec![
        "mptcp".to_string(),
        "endpoint".to_string(),
        "delete".to_string(),
        "id".to_string(),
        id.to_string(),
    ];
    let result = exec::run_owned("ip", &args);
    if result.success {
        Ok(())
    } else {
        let msg = if result.stderr.trim().is_empty() {
            result.stdout.trim().to_string()
        } else {
            result.stderr.trim().to_string()
        };
        Err(msg)
    }
}

pub fn mptcp_enabled() -> bool {
    let result = exec::run("sysctl", &["-n", "net.mptcp.enabled"]);
    result.success && result.stdout.trim() == "1"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_runs() {
        // Should not panic even if no endpoints.
        let _ = list();
    }
}