// Copyright 2026 Nefas Dei
//
// SPDX-License-Identifier: Apache-2.0

mod config;
mod exec;
mod health;
mod mptcp;
mod net;
mod reconcile;
mod routing;
mod state;

use std::collections::HashMap;
use std::env;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use config::Config;

// --- SIGTERM/SIGINT handling for `watch` (v0.3.3) ---
// The service manager's ExecStopPost (`quanta-bond reset-routing`) is the
// backstop, but a `watch` run by hand (Ctrl+C, kill) must also stop
// cleanly instead of leaving applied fwmark/nft marking behind with no
// health checks driving it. The handler only sets a lock-free flag
// (async-signal-safe in practice on Linux); the loop polls it and does
// the real cleanup itself. Declaring `signal` directly avoids pulling
// in a `libc` dependency for two constants.
#[cfg(unix)]
static WATCH_STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn watch_stop_handler(_sig: i32) {
    WATCH_STOP.store(true, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(unix)]
fn install_watch_signal_handler() {
    extern "C" {
        fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
    }
    unsafe {
        signal(15, watch_stop_handler); // SIGTERM (systemd stop)
        signal(2, watch_stop_handler); // SIGINT (Ctrl+C)
    }
}

fn watch_stop_requested() -> bool {
    #[cfg(unix)]
    {
        WATCH_STOP.load(std::sync::atomic::Ordering::SeqCst)
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Sleep for `interval` in short slices so a stop signal is honoured
/// promptly instead of only after a full reconcile interval.
fn sleep_poll(interval: Duration) {
    let deadline = Instant::now() + interval;
    loop {
        if watch_stop_requested() {
            return;
        }
        let now = Instant::now();
        if now >= deadline {
            return;
        }
        let remaining = deadline - now;
        thread::sleep(remaining.min(Duration::from_millis(200)));
    }
}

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

fn watch_routing(
    config: &Config,
    trackers: &mut HashMap<String, health::HealthTracker>,
    trackers6: &mut HashMap<String, health::HealthTracker>,
    last_sig: &mut String,
) {
    let ifaces = net::discover(config);
    let mut reports = health::probe_all(&ifaces, config);
    for r in reports.iter_mut() {
        let t = trackers.entry(r.iface.clone()).or_default();
        t.observe(r.healthy(), config.failure_threshold, config.recovery_threshold);
        if !t.up {
            r.health = health::Health::Down;
        }
    }
    // v0.4: per-family health for IPv6 (separate hysteresis state).
    let mut reports6 = if config.ipv6_balancing_enabled() {
        health::probe_all6(&ifaces, config)
    } else {
        Vec::new()
    };
    for r in reports6.iter_mut() {
        let t = trackers6.entry(r.iface.clone()).or_default();
        t.observe(r.healthy(), config.failure_threshold, config.recovery_threshold);
        if !t.up {
            r.health = health::Health::Down;
        }
    }
    let plan = routing::build_plan_both(&ifaces, &reports, &reports6, config);
    let sig = plan.signature();
    if sig != *last_sig {
        match routing::apply(&plan) {
            Ok(actions) => {
                for a in &actions {
                    println!("[routing] {a}");
                }
            }
            Err(e) => eprintln!("[routing error] {e}"),
        }
        *last_sig = sig;
    }
}

fn watch() {
    #[cfg(unix)]
    install_watch_signal_handler();
    println!("Quanta Bond v{VERSION}: watching NetworkManager and MPTCP (Ctrl+C to stop)");
    println!("No routes or NetworkManager settings will be changed unless routing is enabled in config.\n");
    let mut previous = String::new();
    let mut trackers: HashMap<String, health::HealthTracker> = HashMap::new();
    let mut trackers6: HashMap<String, health::HealthTracker> = HashMap::new();
    let mut routing_sig = String::new();
    let mut last_probe: Option<Instant> = None;
    loop {
        if watch_stop_requested() {
            break;
        }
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
        if config.routing_active() {
            let due = last_probe
                .map(|t| t.elapsed() >= Duration::from_secs(config.probe_interval_secs.max(1)))
                .unwrap_or(true);
            if due {
                watch_routing(&config, &mut trackers, &mut trackers6, &mut routing_sig);
                last_probe = Some(Instant::now());
            }
        }
        let current = status();
        if current != previous {
            println!("\n--- Network state changed at {} ---", timestamp());
            print!("{current}");
            previous = current;
        }
        sleep_poll(interval);
    }
    // Stopped (SIGTERM/SIGINT): don't leave marking running with no
    // health checks behind it. Only chase routing this daemon owns —
    // routing active in config, or a persisted applied plan. The
    // service unit's ExecStopPost repeats this idempotently as a
    // backstop if we are killed outright (SIGKILL cannot be caught).
    let config = config::load();
    if watch_stop_requested() && exec::is_root() && (config.routing_active() || state::load().routing.is_some()) {
        println!("\n[routing] stop signal received; removing quanta-bond routing (main table untouched)");
        match routing::reset() {
            Ok(actions) => {
                for a in &actions {
                    println!("[routing] {a}");
                }
            }
            Err(e) => eprintln!("[routing error] {e}"),
        }
    }
    println!("Quanta Bond watch stopped.");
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
        "validate" => {
            let path = config::config_path();
            match config::validate(&path) {
                Ok(_) => println!("Config valid: {}", path.display()),
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::exit(1);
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
    out.push_str(&format!(
        "Routing: enabled={} mode={} strategy={} active={}\n",
        config.routing_enabled,
        config.routing_mode,
        config.effective_strategy(),
        config.routing_active()
    ));
    // Operational check: can list endpoints.
    let eps = mptcp::list();
    out.push_str(&format!("Endpoint listing: operational ({} endpoints)\n", eps.len()));
    // Runtime tools the binary execs by name (see DEPENDENCIES.md):
    // missing ones (e.g. empty PATH under sudo) are a common failure.
    let tools: [(&str, &str, bool); 7] = [
        ("ip", "iproute2", true),
        ("nft", "nftables", config.routing_active()),
        ("ping", "iputils", config.routing_active()),
        ("nmcli", "network-manager", true),
        ("sysctl", "procps", true),
        ("id", "coreutils", true),
        ("timeout", "coreutils", true),
    ];
    let mut tool_parts: Vec<String> = Vec::new();
    for (tool, pkg, required) in tools {
        // Presence = the binary spawns at all. Exit status is useless
        // here: `ip --version` exits 255 and `ping --version` exits 2
        // on common builds, while a spawn failure reports
        // "Could not run <tool>: …" (see exec::run).
        let r = exec::run(tool, &["--version"]);
        let present = !r.stderr.contains(&format!("Could not run {tool}"));
        tool_parts.push(if present {
            format!("{tool}=ok")
        } else if required {
            format!("{tool}=MISSING (install {pkg})")
        } else {
            format!("{tool}=missing (optional here; install {pkg})")
        });
    }
    out.push_str(&format!("Runtime tools: {}\n", tool_parts.join(", ")));
    out.push_str(&format!("Discovered interfaces: {}\n", net::discover(&config).len()));
    if !exec::is_root() && config.management_enabled() {
        out.push_str("Warning: management enabled but not running as root; endpoint changes will fail.\n");
    }
    out
}

fn fmt_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{} B", n)
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

fn stats() -> String {
    let config = config::load();
    let ifaces = net::discover(&config);
    let reports = health::probe_all(&ifaces, &config);
    let by_name: HashMap<&str, &health::ProbeReport> =
        reports.iter().map(|r| (r.iface.as_str(), r)).collect();
    let reports6 = if config.ipv6_balancing_enabled() {
        health::probe_all6(&ifaces, &config)
    } else {
        Vec::new()
    };
    let by_name6: HashMap<&str, &health::ProbeReport6> =
        reports6.iter().map(|r| (r.iface.as_str(), r)).collect();

    let mut total: u64 = 0;
    let mut rows: Vec<String> = Vec::new();
    for iface in &ifaces {
        let (rx, tx) = net::counters(&iface.name).unwrap_or((0, 0));
        total += rx + tx;
        let rep = by_name.get(iface.name.as_str());
        let (health_s, lat, loss) = match rep {
            Some(r) => (
                r.health.to_string(),
                r.latency_ms.map(|v| format!("{v:.1}ms")).unwrap_or_else(|| "-".to_string()),
                r.loss_pct.map(|v| format!("{v:.0}%")).unwrap_or_else(|| "-".to_string()),
            ),
            None => ("?".to_string(), "-".to_string(), "-".to_string()),
        };
        let dns = rep.map(|r| if r.dns_ok { "dns ok" } else { "dns FAIL" }).unwrap_or("-");
        let health6_s = by_name6
            .get(iface.name.as_str())
            .map(|r| r.health.to_string())
            .unwrap_or_else(|| "-".to_string());
        rows.push(format!(
            "{}: health={} v6health={} latency={} loss={} {} rx={} tx={}",
            iface.name,
            health_s,
            health6_s,
            lat,
            loss,
            dns,
            fmt_bytes(rx),
            fmt_bytes(tx)
        ));
    }

    let mut out = format!("Quanta Bond v{VERSION} stats\n\n");
    out.push_str(&format!(
        "Routing: mode={} strategy={} enabled={} active={}\n\n",
        config.routing_mode,
        config.effective_strategy(),
        config.routing_enabled,
        config.routing_active()
    ));
    if rows.is_empty() {
        out.push_str("(no eligible interfaces)\n");
    } else {
        for (iface, row) in ifaces.iter().zip(rows.iter()) {
            let (rx, tx) = net::counters(&iface.name).unwrap_or((0, 0));
            let share = if total > 0 { (rx + tx) as f64 / total as f64 * 100.0 } else { 0.0 };
            out.push_str(&format!("{row} share={share:.1}%\n"));
        }
        out.push_str(&format!(
            "\nNote: byte counters are cumulative since boot/interface-up; share is of those totals.\nTotal: {}\n",
            fmt_bytes(total)
        ));
    }
    out.push('\n');
    out.push_str(&routing::show());
    out
}

fn routing_command(args: &[String]) {
    let sub = args.get(2).map(|s| s.as_str()).unwrap_or("show");
    let config = config::load();
    match sub {
        "plan" => {
            let ifaces = net::discover(&config);
            let reports = health::probe_all(&ifaces, &config);
            let reports6 = if config.ipv6_balancing_enabled() {
                health::probe_all6(&ifaces, &config)
            } else {
                Vec::new()
            };
            let plan = routing::build_plan_both(&ifaces, &reports, &reports6, &config);
            println!(
                "mode={} strategy={} routing_enabled={} active={}",
                config.routing_mode,
                config.effective_strategy(),
                config.routing_enabled,
                config.routing_active()
            );
            for r in &reports {
                println!(
                    "health {}: {} latency={} loss={}",
                    r.iface,
                    r.health,
                    r.latency_ms.map(|v| format!("{v:.1}ms")).unwrap_or_else(|| "-".to_string()),
                    r.loss_pct.map(|v| format!("{v:.0}%")).unwrap_or_else(|| "-".to_string())
                );
            }
            for r in &reports6 {
                println!(
                    "health6 {}: {} latency={} loss={}",
                    r.iface,
                    r.health,
                    r.latency_ms.map(|v| format!("{v:.1}ms")).unwrap_or_else(|| "-".to_string()),
                    r.loss_pct.map(|v| format!("{v:.0}%")).unwrap_or_else(|| "-".to_string())
                );
            }
            println!("\napplicable (apply would change routing): {}\n", plan.applicable());
            for line in routing::plan_commands(&plan) {
                println!("{line}");
            }
            if !plan.applicable() {
                println!("\n(dry-run only: need >= 2 healthy WANs; nothing is applied by `plan`)");
            }
        }
        "apply" => {
            if !config.routing_active() {
                eprintln!(
                    "error: routing is not enabled in config (routing_enabled=false or routing_mode=\"conservative\" in {})",
                    config::config_path().display()
                );
                eprintln!("enable it there first, e.g.: routing_enabled = true, routing_mode = \"auto\"");
                std::process::exit(1);
            }
            let ifaces = net::discover(&config);
            let reports = health::probe_all(&ifaces, &config);
            let reports6 = if config.ipv6_balancing_enabled() {
                health::probe_all6(&ifaces, &config)
            } else {
                Vec::new()
            };
            let plan = routing::build_plan_both(&ifaces, &reports, &reports6, &config);
            match routing::apply(&plan) {
                Ok(actions) => {
                    for a in actions {
                        println!("{a}");
                    }
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    std::process::exit(1);
                }
            }
        }
        "show" => print!("{}", routing::show()),
        other => {
            eprintln!("Unknown routing subcommand: {other}\n");
            eprint!("{}", help_text());
            std::process::exit(2);
        }
    }
}

fn help_text() -> String {
    format!(
        "Quanta Bond v{VERSION}\n\nUSAGE:\n  quanta-bond <COMMAND>\n\nCOMMANDS:\n  status          Show devices, discovered interfaces, routes, and MPTCP state\n  interfaces      Show NetworkManager devices and discovered interfaces\n  mptcp           Show kernel MPTCP state, endpoints, and limits\n  watch           Monitor for network-state changes and reconcile endpoints\n  config          Show or initialize configuration (config [show|path|init])\n  doctor          Check MPTCP, permissions, and endpoint management\n  reconcile       Run one reconciliation pass\n  stats           Per-interface health, latency, loss, byte counters and share\n  routing         Load-balancing state (routing [show|plan|apply]; plan is a dry-run)\n  reset-routing   Remove all quanta-bond routing rules/tables/nft state\n  help            Show this help\n  version         Show version\n"
    )
}

fn help() {
    println!("{}", help_text());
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
        "stats" => print!("{}", stats()),
        "routing" => routing_command(&args),
        "reset-routing" => match routing::reset() {
            Ok(actions) => {
                for a in actions {
                    println!("{a}");
                }
            }
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        },
        "help" | "--help" | "-h" => help(),
        "version" | "--version" | "-V" => println!("quanta-bond {VERSION}"),
        other => {
            eprintln!("Unknown command: {other}\n");
            help();
            std::process::exit(2);
        }
    }
}