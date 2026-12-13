# Changelog

Copyright 2026 Nefas Dei. Released under the Apache License, Version 2.0
(see `LICENSE`).

## v0.4.0 — 2026-12-13

- **IPv6 multi-WAN balancing** (per-family with IPv4): each family is
  balanced only with ≥2 healthy WANs for that family and fails over
  independently. IPv6 discovery (RA/link-local gateways, connected
  prefixes, preferred-address selection over privacy addresses),
  per-family health probes (`probe_targets6`, zone-scoped link-local
  gateway pings), `table ip6 quanta_bond6` with per-mark masquerade
  (source strategy measured on-kernel, see
  `logs/2026-12-13-v6-source-strategy.log` and PLAN.md v0.4 §1),
  tables 2000+slot / marks 0x100+slot, both families in
  `routing plan/show/apply`, `stats` (v6 health per interface),
  `reset-routing`, and the persisted routing state. Plan signatures
  now include addresses/gateways, so address changes re-apply.
  New config: `ipv6_balancing`, `probe_targets6`.
  Hardware validation with two public-IPv6 WANs is still pending
  (issue #13); mixed-family behaviour is covered by unit tests.
- `quanta-bond config validate` — strict config parsing with a
  non-zero exit on errors (previously typos silently fell back to
  defaults).
- `quanta-bond doctor` now reports missing runtime tools
  (ip/nft/ping/nmcli/sysctl/id/timeout) with package hints.
- `examples/` — three ready-to-use sample configs (conservative,
  weighted balancing, failover) with a parse test.
- Thanks to flaviomartil for PRs #34–#36 (state roundtrip test,
  `routing` unknown-subcommand error, GUIDE fast.com/IPv6 note).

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
