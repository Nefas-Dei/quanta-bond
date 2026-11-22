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
fn doctor_runs() {
    let output = Command::new(env!("CARGO_BIN_EXE_quanta-bond"))
        .arg("doctor")
        .output()
        .expect("binary runs");
    assert!(output.status.success());
}