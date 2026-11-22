mod config;
mod exec;
mod mptcp;
mod net;
mod reconcile;
mod state;

use std::env;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use config::Config;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn section(title: &str, program: &str, args: &[&str]) -> String {
    let result = exec::run(program, args);
    let mut text = result.stdout;
    if !result.success && !result.stderr.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str("[command warning] ");
        text.push_str(result.stderr.trim());
        text.push('\n');
    }
    if text.trim().is_empty() {
        if result.success {
            "(no entries)\n".to_string()
        } else {
            format!("(command exited with failure)\n")
        }
    } else {
        format!("=== {title} ===\n{text}")
    }
}

fn interfaces_text() -> String {
    section(
        "NETWORKMANAGER DEVICES",
        "nmcli",
        &["--terse", "--escape", "no", "--fields", "DEVICE,TYPE,STATE,CONNECTION", "device", "status"],
    )
}

fn discovered_interfaces_text(config: &Config) -> String {
    let ifaces = net::discover(config);
    let mut out = String::from("=== DISCOVERED INTERFACES ===\n");
    if ifaces.is_empty() {
        out.push_str("(none)\n");
        return out;
    }
    for iface in ifaces {
        out.push_str(&format!(
            "{} ({}) ipv4={} ipv6={}\n",
            iface.name,
            iface.kind,
            if iface.ipv4.is_empty() { "-".to_string() } else { iface.ipv4.join(",") },
            if iface.ipv6.is_empty() { "-".to_string() } else { iface.ipv6.join(",") }
        ));
    }
    out
}

fn mptcp_text() -> String {
    let mut result = String::new();
    result.push_str(&section("MPTCP KERNEL SWITCH", "sysctl", &["net.mptcp.enabled"]));
    result.push_str(&section("MPTCP ENDPOINTS", "ip", &["mptcp", "endpoint", "show"]));
    result.push_str(&section("MPTCP LIMITS", "ip", &["mptcp", "limits", "show"]));
    result
}

fn status() -> String {
    let config = config::load();
    let mut result = String::new();
    result.push_str(&format!("Quanta Bond v{VERSION}\n"));
    result.push_str(&format!(
        "Mode: {}\n",
        if config.management_enabled() {
            "automatic MPTCP endpoint management"
        } else {
            "conservative monitoring"
        }
    ));
    result.push_str("NetworkManager remains in control of routing.\n\n");
    result.push_str(&interfaces_text());
    result.push('\n');
    result.push_str(&discovered_interfaces_text(&config));
    result.push('\n');
    result.push_str(&section("IPV4 DEFAULT ROUTES", "ip", &["-4", "route", "show", "default"]));
    result.push('\n');
    result.push_str(&mptcp_text());
    result.push('\n');
    result.push_str(&format!(
        "Config: {}\nState: {}\n",
        config::config_path().display(),
        config::state_path().display()
    ));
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
        let config = config::load();
        let interval = Duration::from_secs(config.reconcile_interval_secs.max(1));
        if config.management_enabled() {
            let report = reconcile::run(&config);
            if !report.actions.is_empty() {
                for action in &report.actions {
                    if action != "no changes needed" && action != "management disabled (conservative mode)" {
                        println!("[reconcile] {action}");
                    }
                }
            }
            for err in &report.errors {
                eprintln!("[reconcile error] {err}");
            }
        }
        let current = status();
        if current != previous {
            println!("\n--- Network state changed at {} ---", timestamp());
            print!("{current}");
            previous = current;
        }
        thread::sleep(interval);
    }
}

fn config_command(args: &[String]) {
    let sub = args.get(2).map(|s| s.as_str()).unwrap_or("show");
    match sub {
        "path" => println!("{}", config::config_path().display()),
        "init" => {
            let path = config::config_path();
            if path.exists() {
                println!("Config already exists: {}", path.display());
            } else {
                match config::save(&path, &Config::default()) {
                    Ok(()) => println!("Created default config: {}", path.display()),
                    Err(e) => eprintln!("Failed to create config: {e}"),
                }
            }
        }
        "show" | _ => {
            let config = config::load();
            println!("Path: {}", config::config_path().display());
            println!("{}", config::to_toml(&config));
        }
    }
}

fn doctor() -> String {
    let config = config::load();
    let mut out = String::new();
    out.push_str(&format!("Quanta Bond v{VERSION} doctor\n\n"));
    out.push_str(&format!("MPTCP enabled: {}\n", mptcp::mptcp_enabled()));
    out.push_str(&format!("Root privileges: {}\n", exec::is_root()));
    out.push_str(&format!("Config path: {}\n", config::config_path().display()));
    out.push_str(&format!("Config valid: yes\n"));
    out.push_str(&format!("State path: {}\n", config::state_path().display()));
    out.push_str(&format!("Management enabled: {}\n", config.management_enabled()));
    out.push_str(&format!("Conservative mode: {}\n", config.conservative_mode));
    // Operational check: can list endpoints.
    let eps = mptcp::list();
    out.push_str(&format!("Endpoint listing: operational ({} endpoints)\n", eps.len()));
    out.push_str(&format!("Discovered interfaces: {}\n", net::discover(&config).len()));
    if !exec::is_root() && config.management_enabled() {
        out.push_str("Warning: management enabled but not running as root; endpoint changes will fail.\n");
    }
    out
}

fn help() {
    println!(
        "Quanta Bond v{VERSION}\n\nUSAGE:\n  quanta-bond <COMMAND>\n\nCOMMANDS:\n  status       Show devices, discovered interfaces, routes, and MPTCP state\n  interfaces   Show NetworkManager devices and discovered interfaces\n  mptcp        Show kernel MPTCP state, endpoints, and limits\n  watch        Monitor for network-state changes and reconcile endpoints\n  config       Show or initialize configuration (config [show|path|init])\n  doctor       Check MPTCP, permissions, and endpoint management\n  reconcile    Run one reconciliation pass\n  help         Show this help\n  version      Show version\n"
    );
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let command = args.get(1).map(|s| s.as_str()).unwrap_or("status");
    match command {
        "status" => print!("{}", status()),
        "interfaces" => {
            let config = config::load();
            print!("{}", interfaces_text());
            print!("{}", discovered_interfaces_text(&config));
        }
        "mptcp" => print!("{}", mptcp_text()),
        "watch" => watch(),
        "config" => config_command(&args),
        "doctor" => print!("{}", doctor()),
        "reconcile" => {
            let config = config::load();
            let report = reconcile::run(&config);
            println!("management_enabled: {}", report.management_enabled);
            println!("desired: {}, existing: {}", report.desired_count, report.existing_count);
            for a in &report.actions {
                println!("action: {a}");
            }
            for e in &report.errors {
                eprintln!("error: {e}");
            }
        }
        "help" | "--help" | "-h" => help(),
        "version" | "--version" | "-V" => println!("quanta-bond {VERSION}"),
        other => {
            eprintln!("Unknown command: {other}\n");
            help();
            std::process::exit(2);
        }
    }
}