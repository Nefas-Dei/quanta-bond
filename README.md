# Quanta Bond

A small, conservative network monitor for Arch Linux. Version 0.1.0.

## What it does

- Lists NetworkManager devices (including Wi-Fi and USB-tether Ethernet interfaces).
- Shows IPv4 default routes and the kernel's MPTCP state/endpoints/limits.
- Watches for network-state changes and logs them to the systemd journal.
- Works with any Wi-Fi profile; it does not hardcode an SSID, interface name, or gateway.

## What it does not do yet

- It does not load-balance traffic or change routing.
- It does not aggregate a single download. That requires an MPTCP-capable remote endpoint, typically a server you control.
- It does not infer that two links are independent just because they have different interface names or public IPs.

NetworkManager remains responsible for connection activation, routing, DNS, and failover. This is intentional for the first release: the program should not break the laptop's existing connection.

## Requirements

- Arch Linux (other systemd-based Linux distributions may work)
- NetworkManager and `nmcli`
- `iproute2` (`ip` command)
- `procps-ng` (`sysctl` command)
- Rust/Cargo to build

Install build tools if needed:

```bash
sudo pacman -S --needed rust
```

## Build and install

From this directory:

```bash
./install.sh
```

The installer builds the release binary, installs it to `/usr/bin`, and enables the read-only monitor service.

## Commands

```bash
quanta-bond status
quanta-bond interfaces
quanta-bond mptcp
quanta-bond watch
```

`status` is the default command. `watch` prints a new snapshot only when the observed network state changes.

Service logs:

```bash
journalctl -u quanta-bond -f
```

Service controls:

```bash
sudo systemctl status quanta-bond
sudo systemctl stop quanta-bond
sudo systemctl start quanta-bond
```

## Uninstall

```bash
./uninstall.sh
```

Uninstalling removes only the Quanta Bond binary and service. It does not modify NetworkManager profiles, routes, or MPTCP sysctls.

## Safety model

Version 0.1.0 is read-only. It invokes `nmcli`, `ip`, and `sysctl` only to inspect state. It does not execute `ip route add/del`, change route metrics, modify NetworkManager profiles, or alter kernel settings.
