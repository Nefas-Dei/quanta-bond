// Copyright 2026 Nefas Dei
//
// SPDX-License-Identifier: Apache-2.0

use std::process::Command;

#[test]
fn help_runs() {
    let output = Command::new(env!("CARGO_BIN_EXE_quanta-bond"))
        .arg("help")
        .output()
        .expect("binary runs");
    assert!(output.status.success());
}

#[test]
fn version_runs() {
    let output = Command::new(env!("CARGO_BIN_EXE_quanta-bond"))
        .arg("version")
        .output()
        .expect("binary runs");
    assert!(output.status.success());
}

#[test]
fn stats_runs() {
    let output = Command::new(env!("CARGO_BIN_EXE_quanta-bond"))
        .arg("stats")
        .output()
        .expect("binary runs");
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("Routing:"));
}

#[test]
fn routing_show_runs() {
    let output = Command::new(env!("CARGO_BIN_EXE_quanta-bond"))
        .args(["routing", "show"])
        .output()
        .expect("binary runs");
    assert!(output.status.success());
}

#[test]
fn routing_no_argument_shows_state() {
    let output = Command::new(env!("CARGO_BIN_EXE_quanta-bond"))
        .arg("routing")
        .output()
        .expect("binary runs");
    assert!(output.status.success());
}

#[test]
fn routing_unknown_subcommand_fails_with_usage_on_stderr() {
    let output = Command::new(env!("CARGO_BIN_EXE_quanta-bond"))
        .args(["routing", "bogus"])
        .output()
        .expect("binary runs");
    assert!(!output.status.success());
    assert_eq!(output.status.code(), Some(2));
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("Unknown routing subcommand"), "stderr: {err}");
    assert!(err.contains("USAGE"), "stderr should contain usage text: {err}");
    assert!(err.contains("routing"), "stderr should mention routing: {err}");
}

#[test]
fn routing_plan_is_dry_run() {
    // `routing plan` must never require root or change anything.
    let output = Command::new(env!("CARGO_BIN_EXE_quanta-bond"))
        .args(["routing", "plan"])
        .output()
        .expect("binary runs");
    assert!(output.status.success());
}

#[test]
fn routing_apply_requires_config_gate() {
    // With a default (conservative) config, `routing apply` must refuse
    // before doing anything, even before the root check.
    let output = Command::new(env!("CARGO_BIN_EXE_quanta-bond"))
        .env("QUANTA_BOND_CONFIG", "/nonexistent/quanta-bond-test.toml")
        .args(["routing", "apply"])
        .output()
        .expect("binary runs");
    assert!(!output.status.success());
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(err.contains("routing is not enabled"), "stderr: {err}");
}

fn run_qb(args: &[&str], config: Option<&str>, state: Option<&str>) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_quanta-bond"));
    cmd.args(args);
    if let Some(c) = config {
        cmd.env("QUANTA_BOND_CONFIG", c);
    }
    if let Some(s) = state {
        cmd.env("QUANTA_BOND_STATE", s);
    }
    cmd.output().expect("binary runs")
}

fn is_root() -> bool {
    Command::new("id")
        .arg("-u")
        .output()
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() == "0")
        .unwrap_or(false)
}

fn tool_works(program: &str, args: &[&str]) -> bool {
    Command::new(program).args(args).output().map(|o| o.status.success()).unwrap_or(false)
}

fn main_table_snapshot() -> String {
    let mut snap = String::new();
    for args in [&["route", "show", "table", "main"][..], &["-6", "route", "show", "table", "main"][..]] {
        if let Ok(o) = Command::new("ip").args(args).output() {
            snap.push_str(&String::from_utf8_lossy(&o.stdout));
            snap.push('\n');
        }
    }
    snap
}

/// v0.3.3 root-only regression test: `routing apply` followed by
/// `reset-routing` must leave the main routing table byte-identical
/// (NetworkManager's table is never ours to change), and must leave no
/// quanta-bond fwmark rules behind.
///
/// This mutates real routing state, so it ONLY runs when root is
/// available (run `sudo cargo test` on a host with >= 2 healthy WANs).
/// Without root — or without an applicable (>= 2 WAN) plan, or without
/// `ip`/`nft` — it returns immediately. Config/state are redirected to
/// a temp dir so the real ones are never clobbered, and reset-routing
/// always runs before any assertion, even if apply failed.
#[test]
fn apply_then_reset_leaves_main_table_identical() {
    if !is_root() {
        return; // root-only test; never touch routing unprivileged
    }
    if !tool_works("ip", &["-version"]) || !tool_works("nft", &["--version"]) {
        return;
    }
    let dir = std::env::temp_dir().join(format!("quanta-bond-it-{}", std::process::id()));
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let config = dir.join("config.toml");
    let state = dir.join("state.json");
    let config_s = config.to_string_lossy().into_owned();
    let state_s = state.to_string_lossy().into_owned();
    let _ = std::fs::write(
        &config,
        "routing_enabled = true\nrouting_mode = \"auto\"\nconservative_mode = false\nstrategy = \"weighted\"\n",
    );

    // Dry-run first: only exercise real apply when the plan applies
    // (>= 2 healthy WANs on this host right now).
    let plan = run_qb(&["routing", "plan"], Some(&config_s), Some(&state_s));
    let plan_text = String::from_utf8_lossy(&plan.stdout);
    if !plan.status.success() || !plan_text.contains("applicable (apply would change routing): true") {
        let _ = std::fs::remove_dir_all(&dir);
        return;
    }

    let before = main_table_snapshot();
    let apply = run_qb(&["routing", "apply"], Some(&config_s), Some(&state_s));
    let nft_present = tool_works("nft", &["list", "table", "ip", "quanta_bond"]);
    // Always reset before asserting anything, so a failure above can
    // never strand applied marking on the test host.
    let reset = run_qb(&["reset-routing"], Some(&config_s), Some(&state_s));
    let after = main_table_snapshot();
    let rules = Command::new("ip").args(["rule", "show"]).output().expect("ip rule runs");
    let rules_text = String::from_utf8_lossy(&rules.stdout).into_owned();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(apply.status.success(), "routing apply failed: {}", String::from_utf8_lossy(&apply.stderr));
    assert!(nft_present, "nft table ip quanta_bond must be present after apply");
    assert!(reset.status.success(), "reset-routing failed: {}", String::from_utf8_lossy(&reset.stderr));
    assert_eq!(before, after, "main routing table must be identical after apply + reset");
    for line in rules_text.lines() {
        for slot in 0..16u32 {
            assert!(
                !line.contains(&format!("lookup {}", 1000 + slot)),
                "leftover quanta-bond fwmark rule after reset: {line}"
            );
        }
    }
}

#[test]
fn config_validate_accepts_good_and_rejects_bad() {
    let dir = std::env::temp_dir().join(format!("quanta-bond-cfgtest-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let good = dir.join("good.toml");
    let bad = dir.join("bad.toml");
    std::fs::write(&good, "routing_enabled = true\nrouting_mode = \"auto\"\n").expect("write good");
    std::fs::write(&bad, "routing_enabeld = [\n").expect("write bad");

    let run = |p: &std::path::Path| {
        Command::new(env!("CARGO_BIN_EXE_quanta-bond"))
            .env("QUANTA_BOND_CONFIG", p)
            .args(["config", "validate"])
            .output()
            .expect("binary runs")
    };
    let ok = run(&good);
    assert!(ok.status.success(), "stderr: {}", String::from_utf8_lossy(&ok.stderr));
    assert!(String::from_utf8_lossy(&ok.stdout).contains("Config valid"));
    let bad_out = run(&bad);
    assert!(!bad_out.status.success());
    assert!(String::from_utf8_lossy(&bad_out.stderr).contains("parse"), "stderr: {}", String::from_utf8_lossy(&bad_out.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn doctor_runs() {
    let output = Command::new(env!("CARGO_BIN_EXE_quanta-bond"))
        .arg("doctor")
        .output()
        .expect("binary runs");
    assert!(output.status.success());
}