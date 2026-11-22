use std::process::{Command, Output};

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
}