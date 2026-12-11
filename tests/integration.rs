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

#[test]
fn doctor_runs() {
    let output = Command::new(env!("CARGO_BIN_EXE_quanta-bond"))
        .arg("doctor")
        .output()
        .expect("binary runs");
    assert!(output.status.success());
}