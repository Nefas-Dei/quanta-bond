# Quanta Bond — Guide

> `man`-style reference + installation guide for every OS. Short version of this file is `man/quanta-bond.1`; design history is in [PLAN.md](PLAN.md) and [MIGRATION.md](MIGRATION.md).

---

## NAME

**quanta-bond** — automatic MPTCP endpoint manager for Linux; road map to multi-WAN bonding.

## SYNOPSIS

```bash
quanta-bond [status|interfaces|mptcp|watch|config|doctor|reconcile|help|version]
```

`status` is the default when no command is given.

---

## DESCRIPTION — what this tool is, and what the finished tool will be

### What exists today (v0.2.0, this checkout)

A Rust binary (~900 lines, no async/networking stack of its own — it shells out to `nmcli`, `ip`, `sysctl`, `id`) that:

1. **Discovers** connected NetworkManager devices (Wi-Fi, Ethernet/USB-tether, WWAN; never hardcodes an interface name or SSID) and their *global* IPv4/IPv6 addresses (`src/net.rs`).
2. **Registers/removes MPTCP endpoints** (`ip mptcp endpoint add <addr> dev <iface> subflow`) so the kernel knows every local address can be an MPTCP subflow (`src/mptcp.rs`, `src/reconcile.rs`).
3. **Reconciles** desired vs. actual endpoints every few seconds (`watch`), tracking only the endpoints *it* created in `/var/lib/quanta-bond/state.json` and never deleting anyone else's (`src/state.rs`). Conservative by default: `auto_manage = false`, `conservative_mode = true`.
4. Leaves NetworkManager 100% in charge of routing, DNS and failover. **It does not balance traffic yet.**

### What the finished tool is supposed to do (the "3rd-party tools" model)

Tools like **Speedify** and **OpenMPTCProuter** combine several internet connections (home Wi-Fi + phone USB tethering + Ethernet…) into *one faster connection*. The trick everyone uses is the same:

```
 laptop ──Wi-Fi────────┐
        ──USB tether───┼──► encrypted tunnel(s) ──► remote server/VPS ──► internet
        ──Ethernet─────┘        (reassembled there)
```

- The client opens a tunnel **over every available path at once** and splits traffic packet-by-packet/flow-by-flow across them.
- A **remote endpoint you control** (Speedify's servers, or your own $5 VPS for OpenMPTCProuter) reassembles it and exits to the internet with one IP. That is why a *single* download can exceed any one link: the far end sees one logical flow arriving over many paths.
- If a path dies, traffic simply continues over the rest — no reconnect, same session.
- Encryption is provided by the tunnel (Speedify VPN / Shadowsocks+Glorytun in OpenMPTCProuter), **not** by MPTCP itself.

**The honest constraint (also in PLAN.md):** registering local MPTCP endpoints alone aggregates *nothing* against ordinary websites — the remote server must speak MPTCP too. Any tool claiming "bonding" without a remote endpoint is only doing load balancing (different flows on different links; total throughput up, single-flow throughput unchanged).

### How Quanta Bond gets there (PLAN.md stages)

| Stage | Capability | Single flow faster? |
|---|---|---|
| **v0.2** | Auto MPTCP endpoint management | No — endpoint ready only |
| **v0.3 (now)** | Multi-WAN load balancing: policy routing (per-WAN tables 1000+) + fwmark/conntrack nft marking with weighted-random new-flow assignment pinned in conntrack, gateway/internet/DNS health checks with hysteresis, strategies (weighted/equal/priority/latency/health), `stats`, `reset-routing`, dry-run `routing plan`. IPv4 only in v0.3; v0.4 adds per-family IPv6 balancing (see next row). Many flows share all links; main table (NetworkManager) untouched. Off by default. | No - separate flows only |
| v0.4 | IPv6 balancing (per-family parity with IPv4 — browsers/fast.com are IPv6-first), then "aggressive" mode: dynamic weights, per-app policies, dashboard, `benchmark` | No |
| **v0.5 (final goal)** | Genuine aggregation: optional self-hosted remote MPTCP endpoint (`bond setup/connect/status`, `server install`) carrying one logical connection over all paths, like Speedify/OpenMPTCProuter | **Yes — measured, or it isn't claimed** |
| Pre-v1.0 security track | Research only (not implemented): Quanta Security Architecture — standardised signatures (incl. post-quantum ML-DSA/SLH-DSA), encryption (ML-KEM, TLS 1.3), mutual device authentication with unknown-device rejection, signed releases. No proprietary crypto; MPTCP itself is not encryption. See PLAN.md | — |

Until v0.5 ships, treat Quanta Bond as stage-appropriate: v0.2 = safe endpoint manager; don't expect combined speed yet.

---

## COMMANDS

| Command | What it does |
|---|---|
| `quanta-bond status` | Version, mode, NM devices, discovered interfaces+addresses, IPv4 default routes, MPTCP switch/endpoints/limits, config/state paths |
| `quanta-bond interfaces` | NM devices + discovered interfaces |
| `quanta-bond mptcp` | `net.mptcp.enabled`, `ip mptcp endpoint show`, `ip mptcp limits show` |
| `quanta-bond watch` | Loop: reconcile (if enabled) + print status on change. Run by the systemd service |
| `quanta-bond reconcile` | One reconciliation pass; prints `management_enabled`, counts, actions, errors |
| `quanta-bond doctor` | MPTCP on/off, root?, config validity/paths, management on/off, endpoint listing works?, interface count, warnings |
| `quanta-bond stats` | Per-interface health, latency, loss, DNS, rx/tx counters + share of totals, routing state (v0.3) |
| `quanta-bond routing show\|plan\|apply` | Show applied WANs; `plan` = dry-run of the exact `ip`/`nft` commands (no root, changes nothing); `apply` = apply now (needs config gate + root). Per-family since v0.4: a family with a single healthy WAN (e.g. IPv6 on Wi-Fi only) stays on the main table, so such browser tests won't engage it (see TROUBLESHOOTING below) |
| `quanta-bond reset-routing` | Remove only Quanta Bond's fwmark rules, tables 1000–1015 and nft table; main table untouched (v0.3) |
| `quanta-bond config show\|path\|init\|validate` | Print / locate / create / strictly validate `/etc/quanta-bond/config.toml` (`validate` exits non-zero on parse errors that `load` would silently default past) |
| `quanta-bond help` / `version` (`-h`/`-V`) | Help / version |

## CONFIGURATION

Path: `/etc/quanta-bond/config.toml` (override: `$QUANTA_BOND_CONFIG`). State: `/var/lib/quanta-bond/state.json` (override: `$QUANTA_BOND_STATE`).

```toml
auto_manage = false              # enable automatic endpoint management
conservative_mode = true         # read-only monitoring (management ON if auto_manage=true OR this=false)
interface_include = []           # empty = all eligible; else exact names, e.g. ["wlp3s0"]
interface_exclude = ["lo"]       # exact names to never touch
ipv4_enabled = true
ipv6_enabled = true
endpoint_flags = ["subflow"]     # passed to `ip mptcp endpoint add`: subflow|signal|backup|fullmesh|laminar
reconcile_interval_secs = 5
log_level = "info"

# --- v0.3 load balancing (all off by default) ---
routing_enabled = false          # master gate: false = never touch routing
routing_mode = "conservative"    # conservative | auto | failover
strategy = "weighted"            # weighted | equal | priority | latency | health
iface_weights = { wlan0 = 3 }    # `weighted` only (default 1 per interface)
iface_priorities = ["eth0"]      # `priority`/`failover` preference order
probe_targets = ["1.1.1.1"]      # pinged bound to each interface
ipv6_balancing = true            # v0.4: balance IPv6 too (needs ipv6_enabled; per-family >= 2 healthy WANs)
probe_targets6 = ["2606:4700:4700::1111"]  # IPv6 probe destinations, bound per interface
probe_interval_secs = 10
probe_timeout_secs = 2
failure_threshold = 3            # consecutive failures before a WAN is excluded
recovery_threshold = 2           # consecutive successes before it rejoins
```

With ≥2 healthy WANs and `routing_mode = "auto"`, new connections are marked (weighted random → mark range), pinned by conntrack, steered by `fwmark` rules into per-WAN tables, and masqueraded on egress so the source address matches the selected WAN (required after rerouting — see PLAN.md empirical note). Traffic to private/LAN destinations (incl. LAN DNS servers) is never marked and always uses the main table. With <2 healthy WANs nothing stays applied: any previously installed marking is removed and the main table handles everything (v0.3.3 failover fix — previously the stale table/rules stayed loaded and kept marking new flows towards the dead WAN). `failover` = first healthy interface in `iface_priorities` takes all new traffic. **IPv6 (v0.4):** the same design runs per family — `table ip6 quanta_bond6`, IPv6 tables `2000+slot`, marks `0x100+slot`, per-family health probes (`probe_targets6`, link-local RA gateways pinged with a zone id). A family is balanced only with ≥2 healthy WANs *for that family*; dropping below two tears down only that family's marking. The source-address fix is per-mark masquerade in the ip6 nat chain (measured 2026-12-13: route-level `src` is ignored after fwmark reroute — see PLAN.md v0.4 §1). Try before enabling: `quanta-bond routing plan`.

Eligible = NetworkManager type `ethernet|wifi|gsm|wwan|infiniband`, state `connected*`, with ≥1 global-scope, non-link-local address (loopback/169.254/fe80:: filtered out).

### Files

| Path | Purpose |
|---|---|
| `/etc/quanta-bond/config.toml` | Configuration |
| `/var/lib/quanta-bond/state.json` | Endpoints owned by Quanta Bond — the only ones it will ever delete |
| `/usr/bin/quanta-bond` | Binary (source/systemd installs) |
| `/etc/systemd/system/quanta-bond.service` | Service (`watch` loop) |

## REQUIREMENTS (all methods)

- Linux kernel with MPTCP: `CONFIG_MPTCP=y/m` and `net.mptcp.enabled=1` (check: `quanta-bond doctor` / `sysctl net.mptcp.enabled`)
- NetworkManager + `nmcli`, `iproute2` (`ip`), `procps` (`sysctl`), coreutils (`id`, `timeout`)
- `nftables` (`nft`) + `iputils` (`ping`) — only when multi-WAN routing is enabled
- Root for endpoint/routing changes (service runs as root; manual `reconcile`/`routing apply` needs `sudo`)
- Rust/Cargo **only** for from-source builds

All dependencies are free software (no proprietary dependencies); the
complete table with a license per dependency, plus offline-build
instructions, is in `DEPENDENCIES.md`.

---

## INSTALLATION

### 1. NixOS / Nix (recommended on NixOS) — flakes

**Try it without installing anything:**

```bash
nix run github:<owner>/quanta-bond -- status      # from a git URL…
nix run . -- status                               # …or inside this checkout
nix run .#quanta-bond -- doctor
```

**Install into your profile:**

```bash
nix profile install .                             # or: nix profile install github:<owner>/quanta-bond
quanta-bond status
```

**Dev shell** (cargo + runtime tools, for hacking/testing):

```bash
nix develop
cargo test && cargo run -- status
```

**As a NixOS service** — add this flake as an input and enable the module:

```nix
# flake.nix
{
  inputs.quanta-bond.url = "github:<owner>/quanta-bond";   # or path:/path/to/quanta-bond
  outputs = { self, nixpkgs, quanta-bond, ... }: {
    nixosConfigurations.myhost = nixpkgs.lib.nixosSystem {
      system = "x86_64-linux";
      modules = [
        quanta-bond.nixosModules.default
        {
          services.quanta-bond.enable = true;
          services.quanta-bond.autoManage = true;        # optional: enable endpoint management
          services.quanta-bond.conservativeMode = false; # optional pair for autoManage
          # interfaceInclude = [ "wlp3s0" ];              # optional pin to interfaces
        }
      ];
    };
  };
}
```

Legacy non-flake NixOS: `imports = [ /path/to/quanta-bond/nix/nixos-module.nix ];` + the same `services.quanta-bond.*` options (set `services.quanta-bond.package` if you build the package yourself).

The module: installs the binary + `iproute2`/`procps`, generates `/etc/quanta-bond/config.toml` from the options (snake_case TOML keys, see `nix/nixos-module.nix`), sets `boot.kernel.sysctl."net.mptcp.enabled" = "1"`, and runs the equivalent of `systemd/quanta-bond.service` (`watch`, restart-on-failure, `StateDirectory=quanta-bond`). Verify it:

```bash
sudo nixos-rebuild switch --flake .#myhost
quanta-bond doctor && systemctl status quanta-bond
nix flake check    # builds the package + evaluates the module (in this repo)
```

> This machine is NixOS 26.x with `net.mptcp.enabled=1` already — `nix build`/`nix flake check` were used to verify this flake; on first enable, also confirm `nmcli device status` shows your interfaces and `ip mptcp endpoint show` behaves as expected after `sudo quanta-bond reconcile`.

### 2. Arch Linux

```bash
sudo pacman -S rust networkmanager iproute2 procps-ng nftables iputils   # rust only to build
./install.sh        # cargo build --release → /usr/bin/quanta-bond + systemd service, enabled+started
quanta-bond doctor
sudo sysctl -w net.mptcp.enabled=1   # persist: see "Enable MPTCP" below
```

No AUR package exists yet; `install.sh` is the supported path (it is what was tested: Arch + GNOME 50 + NM 1.58).

### 3. Debian / Ubuntu

```bash
sudo apt update && sudo apt install -y cargo rustc network-manager iproute2 procps nftables iputils
./install.sh
quanta-bond doctor
```

(`install.sh` just does `cargo build --release`, installs the binary to `/usr/bin`, the unit to `/etc/systemd/system`, then `systemctl enable --now quanta-bond.service`.)

### 4. Fedora / RHEL-family

```bash
sudo dnf install -y cargo rustc NetworkManager iproute2 procps-ng nftables iputils
./install.sh
quanta-bond doctor
```

### 5. Any other Linux (from source)

Prerequisites: a Rust toolchain (`rustup` or your package manager), NetworkManager, `iproute2`, `procps`, coreutils, and (for routing) `nftables` + `iputils`. systemd is **optional** — only needed for the service unit.
Then `./install.sh` as above (systemd hosts). Without systemd: `cargo build --release && sudo install -Dm755 target/release/quanta-bond /usr/local/bin/` and run `sudo quanta-bond watch` yourself (or write your own unit from `systemd/quanta-bond.service`).

### 6. macOS / Windows — not supported (by design)

Quanta Bond depends on Linux-only kernel MPTCP (`ip mptcp`), NetworkManager/`nmcli` and sysctls that don't exist on macOS/Windows. For a quick look you can build/run the read-only commands (`status`/`doctor`) inside **WSL2** or a Linux VM, but endpoint management will no-op/fail there unless the guest kernel+netns has MPTCP and NM. No macOS/Windows client is planned; the v0.5 remote-endpoint design is server-agnostic.

### Enable MPTCP (persist across reboot)

```bash
# generic systemd distros:
echo 'net.mptcp.enabled=1' | sudo tee /etc/sysctl.d/99-mptcp.conf
sudo sysctl --system
sysctl net.mptcp.enabled        # expect: = 1
```

On NixOS the module does this for you (`boot.kernel.sysctl."net.mptcp.enabled" = "1"`); without the module add that line to your configuration.nix. If the sysctl doesn't exist, your kernel lacks `CONFIG_MPTCP` — use a kernel that has it (stock Arch/Debian/Fedora/NixOS kernels do; minimal/custom kernels may not).

### Verify the install

```bash
quanta-bond doctor        # MPTCP enabled: true · Root: (true under sudo/service) · listing operational
quanta-bond status        # your Wi-Fi/tether appears under DISCOVERED INTERFACES with global IPs
quanta-bond config init   # create /etc/quanta-bond/config.toml if missing, then edit + sudo quanta-bond reconcile
ip mptcp endpoint show    # after reconcile with management enabled: your addresses, flag subflow
journalctl -u quanta-bond -f   # service mode logs
```

## UNINSTALL

| Method | Command |
|---|---|
| NixOS module | remove `services.quanta-bond.enable` (or the module import) from your config, `nixos-rebuild switch` |
| Nix profile | `nix profile remove quanta-bond` |
| Source/systemd | `./uninstall.sh` (removes binary+unit only; leaves config, NM profiles, sysctls) |
| Either way, optional cleanup | `sudo rm -rf /etc/quanta-bond /var/lib/quanta-bond` |

## TROUBLESHOOTING

| Symptom | Cause / fix |
|---|---|
| `cargo: command not found` from install.sh | Install Rust for your distro (sections above) or use the Nix flake |
| `MPTCP enabled: false` | `sysctl -w net.mptcp.enabled=1` or enable via sysctl.d / NixOS option; kernel may lack CONFIG_MPTCP |
| No interfaces discovered | Not `connected` in NM, address is link-local/non-global, or excluded in config — check `quanta-bond interfaces` + `ip addr` |
| `add … failed: …` on reconcile | Not root (`sudo`), or `ip` too old for `mptcp endpoint` (needs iproute2 ≥5.13-ish), or address vanished mid-reconcile |
| Endpoints I created by hand got deleted | They didn't — only `state.json`-owned endpoints are ever removed; check state file |
| Service loops/restarts | `journalctl -u quanta-bond`; usually missing `nmcli`/`ip` on PATH (NixOS module sets PATH) |
| "It doesn't make my download faster" | Expected for browser and single-download tests. Balancing is **per-family**: if only one WAN has IPv6 (common: Wi-Fi yes, USB tether no), IPv6 stays on that WAN's main-table path and browser tests (fast.com etc., IPv6-first) never enter the balancer — check `quanta-bond routing plan` health6 lines (needs ≥2 *v6* WANs). Even then, balancing spreads *separate flows*: a single download is one flow pinned to one WAN, and single-flow aggregation is the v0.5 remote-endpoint work. To verify balancing works, run ~12 parallel downloads forced to one family (`curl -4 …` or `curl -6 …`) and compare `/sys/class/net/<dev>/statistics/rx_bytes` before/after; deltas should be roughly in proportion to configured weights |

## SECURITY NOTES

- Runs as root only in the service (needed for `CAP_NET_ADMIN`-class endpoint changes); read-only commands work unprivileged.
- Never flushes all endpoints, never edits routes/DNS/NM priorities; rollback = set `auto_manage=false`/`conservative_mode=true`, `sudo quanta-bond reconcile`, `./uninstall.sh`.
- v0.5 must add authentication+encryption for the tunnel (MPTCP itself encrypts nothing) — see PLAN.md §v0.5.4 before exposing any relay publicly.

## LICENSE

This guide, `README.md`, `DEPENDENCIES.md`, and all other documentation
in this repository are released under the **Apache License, Version
2.0**, the same license as the code (see `LICENSE`). All build and
runtime dependencies are free software — see `DEPENDENCIES.md` for the
complete list with licenses.

## SEE ALSO

`nmcli(1)`, `ip(8)` (`ip mptcp`), `sysctl(8)`, `systemd(1)` — and in this repo: `README.md` (quickstart), `DEPENDENCIES.md` (dependencies & installation), `PLAN.md` (v0.2→v0.5 design), `MIGRATION.md` (v0.1→v0.2).
