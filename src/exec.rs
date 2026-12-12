// Copyright 2026 Nefas Dei
//
// SPDX-License-Identifier: Apache-2.0

use std::io::Write;
use std::process::{Command, Output, Stdio};

pub struct CmdResult {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

pub fn run(program: &str, args: &[&str]) -> CmdResult {
    match Command::new(program).args(args).output() {
        Ok(output) => format_output(output),
        Err(error) => CmdResult {
            success: false,
            stdout: String::new(),
            stderr: format!("Could not run {program}: {error}"),
        },
    }
}

fn format_output(output: Output) -> CmdResult {
    CmdResult {
        success: output.status.success(),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

/// Run a command, feeding `input` to its stdin (e.g. `nft -f -`).
/// Writing happens on a helper thread so a command that fills its
/// stdout/stderr pipe early cannot deadlock against a large stdin.
pub fn run_stdin(program: &str, args: &[&str], input: &str) -> CmdResult {
    let mut child = match Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(error) => {
            return CmdResult {
                success: false,
                stdout: String::new(),
                stderr: format!("Could not run {program}: {error}"),
            }
        }
    };
    let mut stdin = child.stdin.take().expect("stdin was piped");
    let owned = input.to_owned();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(owned.as_bytes());
    });
    let output = child.wait_with_output();
    let _ = writer.join();
    match output {
        Ok(o) => format_output(o),
        Err(error) => CmdResult {
            success: false,
            stdout: String::new(),
            stderr: format!("Could not run {program}: {error}"),
        },
    }
}

pub fn run_owned(program: &str, args: &[String]) -> CmdResult {
    let refs: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
    run(program, &refs)
}

pub fn is_root() -> bool {
    let result = run("id", &["-u"]);
    result.success && result.stdout.trim() == "0"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_echo() {
        let r = run("sh", &["-c", "echo hello"]);
        assert!(r.success);
        assert!(r.stdout.contains("hello"));
    }

    #[test]
    fn run_stdin_pipes_input() {
        let r = run_stdin("cat", &[], "hello stdin");
        assert!(r.success, "stderr: {}", r.stderr);
        assert!(r.stdout.contains("hello stdin"));
    }
}