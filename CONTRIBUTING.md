# Contributing to Quanta Bond

Copyright 2026 Nefas Dei. This document is released under the Apache
License, Version 2.0 (see `LICENSE`).

Please also read our [Code of Conduct](CODE_OF_CONDUCT.md) — it defines
the community standards and the development workflow (one issue per
branch/PR, clean `main`, version bumps last) that this project follows.

Thanks for considering a contribution! Quanta Bond is a Linux CLI tool
for MPTCP endpoint management, network monitoring, and multi-WAN load
balancing, written in Rust. Newcomers are welcome: issues labelled
[`good first issue`](https://github.com/Nefas-Dei/quanta-bond/labels/good%20first%20issue)
are small, scoped, and testable without root privileges or special
hardware unless stated otherwise.

## Ground rules

- **Free software only.** Quanta Bond must work without proprietary
  software dependencies — no proprietary libraries, services, or
  binary blobs, in code or in documentation links. See
  [`DEPENDENCIES.md`](DEPENDENCIES.md) for the complete build/runtime
  dependency list with a license per dependency.
- **Linux kernel mechanisms first.** Routing, marking, and bonding
  behaviour belongs in the kernel (policy routing, fwmarks,
  nftables/conntrack, kernel MPTCP); userspace stays control-plane
  only (discovery, health probes, rule installation). Proposals that
  proxy traffic through userspace will not be accepted.
- **License:** everything in this repository is Apache-2.0. New source
  files must carry the header:

  ```rust
  // Copyright 2026 Nefas Dei
  //
  // SPDX-License-Identifier: Apache-2.0
  ```

- **AI assistance** is welcome if you disclose it and take
  responsibility for the result — see [`AI_USAGE.md`](AI_USAGE.md),
  including its rules on third-party code and licence compatibility.
  You review and test whatever you submit; "the AI wrote it" is not a
  reason to skip that.

## Setup

You need a Linux machine (or VM) with NetworkManager. Two easy paths:

**Nix (recommended if you have Nix):**

```bash
nix develop            # cargo + all runtime tools (ip, nft, ping, nmcli, ...)
cargo test
cargo run -- status
```

**Distro packages (from source):**

```bash
# Debian/Ubuntu example — Arch/Fedora/NixOS paths are in GUIDE.md
sudo apt install cargo rustc network-manager iproute2 procps nftables iputils
cargo test
cargo run -- status
```

Build with `cargo build --release` (or `nix build .`). Full
per-distribution installation instructions, including the NixOS
module and building without network access (`cargo vendor`), are in
[`README.md`](README.md), [`GUIDE.md`](GUIDE.md), and
[`DEPENDENCIES.md`](DEPENDENCIES.md).

## Making a change

1. Pick an issue (start with the `good first issue` label), comment
   that you'd like to work on it, and wait for a maintainer to assign
   it to you. For anything not yet in the tracker, open an issue or
   discussion first so the approach can be agreed before code is written.
2. Branch from `main`, keep the change focused, and follow the
   surrounding code style (`cargo fmt` if you have it).
3. Use conventional-style commit subjects, e.g.
   `fix(v0.3.3): …`, `feat: …`, `docs: …`, `test: …`, `chore(nix): …`.
4. Update documentation (`README.md`, `GUIDE.md`, man page,
   `CHANGELOG.md`) in the same PR whenever behaviour or commands
   change. Dependency changes **must** update `DEPENDENCIES.md` in
   the same PR (regenerate the crate list with
   `cargo metadata --format-version 1` — see the file for details).
5. Open the pull request with a summary of what changed and how you
   verified it (see Testing below).

## Testing

- `cargo test` must pass. Most tests run unprivileged; the
  root-gated routing integration test skips itself when not run as
  root, and routing changes are expected to include the manual
  verification commands you ran (or a note that hardware verification
  is still needed).
- On Nix: `nix flake check` builds the package and evaluates the
  NixOS module; run it if you touch `flake.nix` or `nix/`.
- Useful manual checks: `quanta-bond doctor`, `quanta-bond status`,
  `quanta-bond routing plan` (dry-run; changes nothing). Routing work
  needs two healthy WANs/interfaces and a root shell — say so in the
  PR if your environment couldn't cover that, rather than skipping
  silently.

## Reporting bugs and issues

Open a GitHub issue with: your distribution, `quanta-bond version`,
the output of `quanta-bond doctor`, the exact command you ran, and
what you expected vs. what happened. For anything you believe is a
security problem, contact the maintainer privately first (via the
GitHub profile linked from the repository) instead of opening a
public issue.

## Maintainer

Quanta Bond is maintained by [Nefas Dei](https://github.com/Nefas-Dei).
Release-signing/verification conventions under the pre-v1.0 security
track are documented in `PLAN.md` ("Quanta Security Architecture");
contributions to that research are by issue discussion first.
