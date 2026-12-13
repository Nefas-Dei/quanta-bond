# Quanta Bond

A Linux utility for automatic MPTCP endpoint management and conservative
multi-WAN load balancing. Current release: **v0.3.3**.

## What it does

- Lists NetworkManager devices (including Wi-Fi and USB-tether Ethernet interfaces).
- Discovers eligible interfaces and their current IPv4/IPv6 addresses.
- Shows IPv4 default routes and the kernel's MPTCP state/endpoints/limits.
- Watches for network-state changes and reconciles MPTCP endpoints when enabled.
- Preserves MPTCP endpoints it does not own.
- Works with any Wi-Fi profile; it does not hardcode an SSID, interface name, or gateway.
- When explicitly enabled (off by default), spreads *separate flows* across
  two or more healthy WANs by policy routing — per-WAN routing tables,
  fwmark rules evaluated before the main table, and an owned nftables table
  that assigns each new flow to a WAN (weighted random, pinned in
  conntrack) and masquerades it on egress. Health checks (gateway +
  internet probe + DNS, with failure/recovery hysteresis) decide which
  WANs receive new flows.
- Fails over cleanly: when fewer than two WANs are healthy, it removes
  all marking it installed so the main table governs the one remaining
  path — no new flows are sent towards a dead WAN.
- Cleans up after itself: stopping or crashing the service removes any
  applied routing (`ExecStopPost` runs `quanta-bond reset-routing`), and
  `reset-routing` is always safe to run by hand.

## What it does not do

- By default (conservative mode) it does not load-balance traffic or
  change routing. Multi-WAN balancing only happens when enabled in
  config, and even then it never modifies NetworkManager's main
  routing table — it only adds its own tables (1000–1015), fwmark
  rules, and its own nftables table.
- It does not aggregate a single download. That requires an MPTCP-capable remote endpoint, typically a server you control.
- It does not encrypt traffic. MPTCP is a multipath transport, not an
  encryption protocol. Signing, encryption, mutual authentication and
  unknown-device rejection are a planned pre-v1.0 research track
  (see PLAN.md, "Quanta Security Architecture") — not implemented yet.
- It does not modify NetworkManager profiles, routes, DNS, or connection priorities.

NetworkManager remains responsible for connection activation, routing, DNS, and failover.

## Requirements

Quanta Bond has **no proprietary dependencies** — everything it builds
and runs with is free software. In short:

- Linux with a free kernel stack: NetworkManager (`nmcli`), `iproute2` (`ip`), `procps-ng` (`sysctl`)
- `nftables` (`nft`) and `iputils` (`ping`) — only if multi-WAN routing is enabled
- Rust/Cargo — only to build from source (the Nix paths below need Nix instead)
- MPTCP enabled in the kernel (`net.mptcp.enabled=1`) for endpoint management
- Root privileges for endpoint and routing changes (the service runs as root)

The full dependency table — build-time, runtime, and optional
integrations, with a license for each, plus how to build with no
network access to a package registry — is in
**[DEPENDENCIES.md](DEPENDENCIES.md)**.

## Build and install

**Option A — NixOS service (recommended on NixOS):**

```nix
# your flake.nix: add the input, then enable the module in your configuration
inputs.quanta-bond.url = "path:/path/to/quanta-bond";  # or a git URL
services.quanta-bond.enable = true;
# optional: services.quanta-bond.routingEnabled = true;  # multi-WAN balancing
```

```bash
sudo nixos-rebuild switch --flake /etc/nixos#<hostname>
quanta-bond doctor
```

**Option B — Nix on any distribution:**

```bash
nix run . -- status            # try without installing
nix profile install .          # install the binary into your profile
nix build .                    # build into ./result (./result/bin/quanta-bond)
nix develop                    # dev shell (cargo + runtime tools)
```

**Option C — Generic Linux from source:**

```bash
# Debian/Ubuntu example — Arch/Fedora equivalents in GUIDE.md
sudo apt install cargo rustc network-manager iproute2 procps nftables iputils
./install.sh                   # cargo build --release → /usr/bin/quanta-bond + systemd service
quanta-bond doctor
```

Without systemd, build and install the binary yourself and run
`quanta-bond watch` directly (see DEPENDENCIES.md). Note: `install.sh`
does not work on NixOS (`/etc` is read-only there) — use Option A/B.

Full per-OS instructions (NixOS, Arch, Debian/Ubuntu, Fedora, generic Linux,
macOS/Windows caveats), the man-style reference, and the v0.3–v0.5 bonding
road map are in **[GUIDE.md](GUIDE.md)**; the short man page is `man/quanta-bond.1`.

## Commands

```bash
quanta-bond status
quanta-bond interfaces
quanta-bond mptcp
quanta-bond watch
quanta-bond config
quanta-bond doctor
quanta-bond reconcile
quanta-bond stats          # per-interface health/latency/bytes (v0.3)
quanta-bond routing show   # currently applied WANs, fwmark rules, nft table state
quanta-bond routing plan   # dry-run: show load-balancing commands, change nothing
quanta-bond routing apply  # apply now (needs the config gate above + root)
quanta-bond reset-routing  # remove all quanta-bond routing state (v0.3)
```

## Multi-WAN load balancing (v0.3, hardened in v0.3.3, IPv6 in v0.4)

With two+ healthy connections, Quanta Bond can spread *separate flows*
across them by policy routing (per-WAN tables + `fwmark`, nftables
conntrack marking) — without touching NetworkManager's main table.
Since v0.4 this works **per address family**: IPv4 and IPv6 are each
balanced only when at least two WANs are healthy for that family, so
browser traffic (usually IPv6-first) engages the balancer whenever
two WANs have public IPv6; a family with a single healthy WAN stays
on the main table untouched.
Off by default; enable in config with `routing_enabled = true` and
`routing_mode = "auto"` (or `"failover"`), strategy `weighted` (default),
`equal`, `priority`, `latency` or `health`. See GUIDE.md.

v0.3.3 hardening:

- **Failover:** dropping below two healthy WANs removes the installed
  marking entirely (main table takes over) instead of leaving flows
  marked towards the dead WAN.
- **Atomic reloads:** nft changes are applied as a single
  `nft -f -` transaction fed on stdin — no temp file, no
  delete-then-load window.
- **No stale state:** the systemd unit and NixOS module run
  `quanta-bond reset-routing` when the service stops or crashes, and
  `watch` cleans up on SIGTERM/SIGINT. `reset-routing` only ever
  removes Quanta Bond-owned state (tables 1000–1015, its fwmark
  rules, `table ip quanta_bond`).

Note on speed tests: a single download is one flow pinned to one WAN
(load balancing spreads *separate* flows; it does not aggregate one
flow's speed — that is the v0.5 remote-endpoint work). And if only
one of your WANs has IPv6, IPv6 traffic stays on that WAN's main-table
path by design. See GUIDE.md troubleshooting and PLAN.md v0.4 §1.

`status` is the default command.

## Configuration

Default path: `/etc/quanta-bond/config.toml`

```bash
quanta-bond config init
quanta-bond config show
quanta-bond config path
```

Automatic endpoint management is disabled by default (conservative mode). To enable it, set:

```toml
auto_manage = true
conservative_mode = false
```

## Safety model

- The main routing table (NetworkManager's) is never modified. Load
  balancing uses only Quanta Bond-owned state: tables 1000–1015,
  fwmark rules pointing at them, and `table ip quanta_bond`.
- No NetworkManager connection priorities are changed.
- No DNS settings are modified.
- No existing connections are disabled.
- NetworkManager is not restarted.
- Only endpoints previously recorded as owned by Quanta Bond are removed.
- Unrelated MPTCP endpoints are preserved.
- Failing over (fewer than two healthy WANs), stopping/crashing the
  service, and running `reset-routing` all remove applied Quanta Bond
  routing idempotently — nothing is left marking traffic at a dead WAN.
- Root privileges are used only for endpoint and routing changes.

## License

Quanta Bond — code and documentation — is released under the
**Apache License, Version 2.0**. See [LICENSE](LICENSE) for the full
text and [DEPENDENCIES.md](DEPENDENCIES.md) for the licenses of every
build/runtime dependency (all free software; no proprietary
dependencies). AI-assistance disclosure: [AI_USAGE.md](AI_USAGE.md).
Contributions welcome — see [CONTRIBUTING.md](CONTRIBUTING.md)
(newcomers: start with issues labelled `good first issue`).

## Uninstall

```bash
./uninstall.sh
```

Uninstalling removes only the Quanta Bond binary and service. It does not modify NetworkManager profiles, routes, MPTCP sysctls, or user configuration.
