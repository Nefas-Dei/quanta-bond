# Changelog

Copyright 2026 Nefas Dei. Released under the Apache License, Version 2.0
(see `LICENSE`).

## v0.3.3 — 2026-12-12

Hardening release ("harden what exists"), no new features:

- **Failover fix:** dropping below two healthy WANs now removes all
  previously applied marking (`routing::apply` teardown) instead of
  leaving flows marked toward the dead WAN; the main table governs the
  sole remaining path.
- **Atomic nft reloads:** single `nft -f -` transaction on stdin
  (pre-create + delete + recreate); no fixed temp file, no
  delete-then-load window.
- **Stop cleanup:** `ExecStopPost` `reset-routing` in the systemd unit
  and NixOS module; `watch` handles SIGTERM/SIGINT and cleans up on exit.
- Root-gated integration test (apply → reset → main table identical);
  docs/dependency documentation refreshed (`DEPENDENCIES.md`).

## v0.3.2 — 2026-12-11

- Host-apply fixes from hardware validation: Nix wrapper PATH for
  `nft`/`ping`, config gate in `routing apply`, and the empirical
  reroute+masquerade design (weighted-random assignment at the route
  hook, conntrack pinning afterwards, per-mark masquerade).
- Hardware-validated: measured 24.8%/75.2% split for a configured
  25/75 weighted configuration over parallel IPv4 downloads; DNS
  intact while applied; `reset-routing` restores the main table.

## v0.3.0 — 2026-12-11

- Multi-WAN load balancing via policy routing: per-WAN tables
  (1000+slot), fwmark rules, owned nftables table with conntrack
  marking; strategies (weighted/equal/priority/latency/health);
  health checks with hysteresis; `stats`, `routing show|plan|apply`,
  `reset-routing`. Main (NetworkManager) table never modified. Off by
  default.

## v0.2.0

- Automatic MPTCP endpoint management: dynamic interface discovery,
  endpoint registration/cleanup with ownership tracking, state
  reconciliation, TOML configuration, `doctor`/`reconcile` commands.
  Conservative monitoring remains the default.

## v0.1.0

- Initial monitoring utility: NetworkManager device detection,
  interface/MPTCP state reporting, conservative mode.
