# Quanta Bond

A Linux utility for monitoring and automatic MPTCP endpoint management.

## What it does

- Lists NetworkManager devices (including Wi-Fi and USB-tether Ethernet interfaces).
- Discovers eligible interfaces and their current IPv4/IPv6 addresses.
- Shows IPv4 default routes and the kernel's MPTCP state/endpoints/limits.
- Watches for network-state changes and reconciles MPTCP endpoints when enabled.
- Preserves MPTCP endpoints it does not own.
- Works with any Wi-Fi profile; it does not hardcode an SSID, interface name, or gateway.

## What it does not do

- It does not load-balance traffic or change routing.
- It does not aggregate a single download. That requires an MPTCP-capable remote endpoint, typically a server you control.
- It does not modify NetworkManager profiles, routes, DNS, or connection priorities.

NetworkManager remains responsible for connection activation, routing, DNS, and failover.

## Requirements

- Linux with NetworkManager and `nmcli`
- `iproute2` (`ip` command)
- `procps-ng` (`sysctl` command)
- Rust/Cargo to build
- MPTCP enabled in the kernel (`net.mptcp.enabled=1`)
- Root privileges for endpoint changes

## Build and install

From this directory:

```bash
./install.sh
```

**Nix/NixOS (flakes):**

```bash
nix run . -- status            # try without installing
nix profile install .          # install the binary
nix develop                    # dev shell (cargo + nmcli/ip/sysctl)
```

As a NixOS service, enable the flake's module (`services.quanta-bond.enable = true;`).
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
```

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

- No default routes are changed.
- No NetworkManager connection priorities are changed.
- No DNS settings are modified.
- No existing connections are disabled.
- NetworkManager is not restarted.
- Only endpoints previously recorded as owned by Quanta Bond are removed.
- Unrelated MPTCP endpoints are preserved.
- Root privileges are used only for endpoint changes.

## Uninstall

```bash
./uninstall.sh
```

Uninstalling removes only the Quanta Bond binary and service. It does not modify NetworkManager profiles, routes, MPTCP sysctls, or user configuration.
