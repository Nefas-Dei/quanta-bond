use std::env;
use std::process::{Command, Output};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn run(program: &str, args: &[&str]) -> String {
    match Command::new(program).args(args).output() {
        Ok(output) => format_output(output),
        Err(error) => format!("Could not run {program}: {error}\n"),
    }
}

fn format_output(output: Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).to_string();
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if !stderr.trim().is_empty() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str("[command warning] ");
            text.push_str(stderr.trim());
            text.push('\n');
        }
    }
    if text.trim().is_empty() {
        if output.status.success() {
            "(no entries)\n".to_string()
        } else {
            format!("(command exited with {})\n", output.status)
        }
    } else {
        text
    }
}

fn section(title: &str, program: &str, args: &[&str]) -> String {
    format!("=== {title} ===\n{}", run(program, args))
}

fn interfaces() -> String {
    section(
        "NETWORKMANAGER DEVICES",
        "nmcli",
        &["--terse", "--escape", "no", "--fields", "DEVICE,TYPE,STATE,CONNECTION", "device", "status"],
    )
}

fn mptcp() -> String {
    let mut result = String::new();
    result.push_str(&section("MPTCP KERNEL SWITCH", "sysctl", &["net.mptcp.enabled"]));
    result.push_str(&section("MPTCP ENDPOINTS", "ip", &["mptcp", "endpoint", "show"]));
    result.push_str(&section("MPTCP LIMITS", "ip", &["mptcp", "limits", "show"]));
    result
}

fn status() -> String {
    let mut result = String::new();
    result.push_str(&format!("Quanta Bond v{VERSION} — conservative mode\n"));
    result.push_str("Monitoring only: NetworkManager remains in control of routing.\n\n");
    result.push_str(&interfaces());
    result.push('\n');
    result.push_str(&section("IPV4 DEFAULT ROUTES", "ip", &["-4", "route", "show", "default"]));
    result.push('\n');
    result.push_str(&mptcp());
    result
}

fn timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    format!("unix:{seconds}")
}

fn watch() {
    println!("Quanta Bond v{VERSION}: watching NetworkManager and MPTCP (Ctrl+C to stop)");
    println!("No routes or NetworkManager settings will be changed.\n");
    let mut previous = String::new();
    loop {
        let current = status();
        if current != previous {
            println!("\n--- Network state changed at {} ---", timestamp());
            print!("{current}");
            previous = current;
        }
        thread::sleep(Duration::from_secs(3));
    }
}

fn help() {
    println!("Quanta Bond v{VERSION}\n\nUSAGE:\n  quanta-bond <COMMAND>\n\nCOMMANDS:\n  status       Show devices, IPv4 default routes, and MPTCP state\n  interfaces   Show NetworkManager devices and their states\n  mptcp        Show kernel MPTCP state, endpoints, and limits\n  watch        Monitor for network-state changes\n  help         Show this help\n  version      Show version\n\nThis release is read-only. NetworkManager retains control of routing.");
}

fn main() {
    let command = env::args().nth(1).unwrap_or_else(|| "status".to_string());
    match command.as_str() {
        "status" => print!("{}", status()),
        "interfaces" => print!("{}", interfaces()),
        "mptcp" => print!("{}", mptcp()),
        "watch" => watch(),
        "help" | "--help" | "-h" => help(),
        "version" | "--version" | "-V" => println!("quanta-bond {VERSION}"),
        other => {
            eprintln!("Unknown command: {other}\n");
            help();
            std::process::exit(2);
        }
    }
}
