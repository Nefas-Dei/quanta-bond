# Quanta Bond — Dependencies and Installation

Copyright 2026 Nefas Dei. This document is released under the
**Apache License, Version 2.0** (the same license as the code; see
`LICENSE`).

## No proprietary dependencies

Quanta Bond builds and runs entirely on free software:

- **No proprietary libraries, services, or network access are required**
  to build, run, or use any core functionality.
- The binary is small Rust code that execs standard, free system tools
  (`ip`, `nft`, `ping`, `nmcli`, `sysctl`, `id`) by name. It does not
  link their libraries and does not bundle any binary blobs.
- The data plane is Linux-kernel mechanisms only (policy routing,
  fwmarks, nftables/conntrack, kernel MPTCP). Userspace is
  control-plane only (discovery, health probes, rule installation).
- Optional integrations (systemd service, Nix packaging) are themselves
  free software, and the program works without either once installed.

Every dependency below lists its license. SPDX identifiers are used.

## Build-time dependencies

| Dependency | Needed for | License |
|---|---|---|
| Rust toolchain (`rustc`, `cargo`) | Compiling from source | MIT OR Apache-2.0 |
| `serde` (direct) | Config/state (de)serialization | MIT OR Apache-2.0 |
| `serde_json` (direct) | State file JSON | MIT OR Apache-2.0 |
| `toml` (direct) | Config file parsing | MIT OR Apache-2.0 |
| Transitive crates (see below) | Pulled in by the direct crates | MIT / Apache-2.0 / Unlicense / Unicode-3.0 (all free) |
| Nix (optional) | Alternative reproducible build (`nix build .`) | LGPL-2.1-or-later |

Transitive crates and their licenses (from `cargo metadata`, i.e.
`Cargo.lock`): `equivalent` (Apache-2.0 OR MIT), `hashbrown`
(MIT OR Apache-2.0), `indexmap` (Apache-2.0 OR MIT), `itoa`
(MIT OR Apache-2.0), `memchr` (Unlicense OR MIT), `proc-macro2`
(MIT OR Apache-2.0), `quote` (MIT OR Apache-2.0), `serde_core` /
`serde_derive` (MIT OR Apache-2.0), `serde_spanned` (MIT OR Apache-2.0),
`syn` (MIT OR Apache-2.0), `toml_datetime` / `toml_edit` / `toml_write`
(MIT OR Apache-2.0), `unicode-ident` ((MIT OR Apache-2.0) AND
Unicode-3.0), `winnow` (MIT), `zmij` (MIT).

Not needed to build: pkg-config, libdbus, a C compiler, or any
proprietary SDK. (The binary talks to NetworkManager by exec'ing the
`nmcli` program, not by linking D-Bus libraries.)

### Building without network access to a package registry

`cargo build` normally downloads the crates above from crates.io.
To build with no registry service contacted at all, vendor them once
(`cargo vendor` prints the exact `.cargo/config.toml` snippet to use):

```bash
cargo vendor vendor > /tmp/quanta-bond-vendor-config.toml
mkdir -p .cargo
cat /tmp/quanta-bond-vendor-config.toml >> .cargo/config.toml
cargo build --release --offline
```

The Nix build (`nix build .`) likewise uses hash-pinned vendored
sources derived from the tracked `Cargo.lock` (`flake.nix` →
`cargoLock.lockFile`), so the inputs are fixed and verifiable.
Distribution tarballs should include the vendored tree (or a
`Cargo.lock`) so `cargo build --release --offline` works standalone.

## Runtime dependencies

Required on any supported system (all free software, present on
FSF-endorsed GNU/Linux distributions):

| Dependency | Used for | License |
|---|---|---|
| Linux kernel | Routing (policy rules, per-WAN tables), nftables, conntrack, MPTCP endpoints (`ip mptcp`) | GPL-2.0-only (with syscall note) |
| `iproute2` (`ip`) | Interfaces, routes, rules, MPTCP endpoints | GPL-2.0-only |
| `procps-ng` (`sysctl`) | Reading `net.mptcp.enabled` | GPL-2.0-or-later |
| NetworkManager (`nmcli`) | Listing devices/connections for discovery | GPL-2.0-or-later |
| Coreutils (`id`, `timeout`) | Root check, probe timeouts | GPL-3.0-or-later |
| glibc | C runtime / dynamic loader | LGPL-2.0-or-later |

Required only when multi-WAN routing is enabled
(`routing_enabled = true`):

| Dependency | Used for | License |
|---|---|---|
| `nftables` (`nft`) | Marking rules (`table ip quanta_bond`), applied atomically via `nft -f -` | GPL-2.0-only |
| `iputils` (`ping`) | Per-interface health probes, bound with `ping -I <dev>` | GPL-2.0-or-later AND BSD-3-Clause |

Kernel configuration: routing needs the standard nftables/conntrack
stack of any current kernel; MPTCP endpoint management additionally
needs `CONFIG_MPTCP=y|m` and `net.mptcp.enabled=1` (stock
Arch/Debian/Fedora/NixOS kernels ship this). Without MPTCP the rest
of the program still works; endpoint commands report it unavailable.

Optional runtime integrations (not required by the binary):

| Integration | License | Notes |
|---|---|---|
| systemd (service unit in `systemd/`) | BSD-2-Clause / BSD-3-Clause / CC0-1.0 / LGPL-2.1-or-later (parts) | Only for running `watch` as a service. Without systemd, run `quanta-bond watch` directly. |
| Nix / NixOS module (`flake.nix`, `nix/`) | LGPL-2.1-or-later | Only for the Nix install paths. The module installs `nftables`/`iputils` system-wide when routing is enabled. |

Development host note: the source repository is hosted on GitHub and
crates are normally fetched from crates.io. Neither service is a
runtime dependency, and (per the vendoring section above) neither is
required to build from a complete source tree.

## Installation

Pick one path; full per-distribution detail is in `GUIDE.md`
("Installation").

### 1. NixOS via the flake module (recommended on NixOS)

```nix
# your flake.nix
inputs.quanta-bond.url = "path:/path/to/quanta-bond";  # or a git URL
# in your NixOS configuration:
services.quanta-bond = {
  enable = true;
  routingEnabled = true;   # optional: multi-WAN balancing (adds nftables + iputils)
  routingMode = "auto";    # optional
};
```

```bash
sudo nixos-rebuild switch --flake /etc/nixos#<hostname>
quanta-bond doctor
```

### 2. Nix without NixOS

```bash
nix run . -- status              # try it, nothing installed
nix profile install .            # install the binary into your profile
nix build .                      # build into ./result (use ./result/bin/quanta-bond)
```

### 3. Generic Linux from source (systemd distributions)

```bash
# Debian/Ubuntu example (Arch: pacman, Fedora: dnf — see GUIDE.md):
sudo apt install cargo rustc network-manager iproute2 procps nftables iputils
./install.sh                     # builds, installs /usr/bin/quanta-bond + systemd unit, enables it
quanta-bond doctor
```

`install.sh` requires `cargo` and `sudo`/`systemd`. It does not work
on NixOS (`/etc` is read-only there) — use path 1 or 2.

### 4. Generic Linux from source (no systemd)

```bash
cargo build --release            # or --offline after `cargo vendor` (above)
sudo install -Dm755 target/release/quanta-bond /usr/local/bin/quanta-bond
sudo quanta-bond watch           # run the daemon yourself, or write your own unit
```

### 5. Verify

```bash
echo 'net.mptcp.enabled=1' | sudo tee /etc/sysctl.d/99-mptcp.conf   # if MPTCP sysctl is off
quanta-bond doctor     # MPTCP on? root? endpoints listable?
quanta-bond status     # devices/interfaces/routes/MPTCP as expected
quanta-bond routing plan   # dry-run of balancing commands (changes nothing)
```

## Verifying the licenses yourself

```bash
# Every Rust crate in the build, with its declared license:
cargo metadata --format-version 1 | jq -r '.packages[] | [.name, .version, .license] | @tsv'

# Runtime tools on Debian/Ubuntu:
apt show iproute2 nftables iputils procps network-manager | grep -i "^License\|Homepage"
# Arch: pacman -Si <package>  |  Fedora: dnf info <package>
```

**Keeping this file accurate:** whenever dependencies change
(`Cargo.lock`, `flake.lock`, or the runtime tool set), regenerate the
crate license list with the `cargo metadata` command above, update the
tables in this file in the same commit, and re-check that `Cargo.toml`
(`license`, `homepage`, `repository`), `flake.nix` (`meta.license`,
`meta.homepage`), the `LICENSE` file, and the SPDX headers in the
sources still agree.

## License of this project

Quanta Bond (code and documentation, including this file) is released
under the **Apache License, Version 2.0**. See `LICENSE` for the full
text. The Apache License, Version 2.0 is a free software license
compatible with GPLv3 (FSF license list).
