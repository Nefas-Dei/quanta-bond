# AI Usage Disclosure

Copyright 2026 Nefas Dei. This document is released under the Apache
License, Version 2.0 (see `LICENSE`).

This file records, for reviewers (including the Free Software
Directory) and users, which AI tools were used on this project, roughly
what they helped with, and what the human maintainer designed, decided,
reviewed, modified, and tested. It is updated when tool use materially
changes. Last updated: 2026-12-12.

## Summary

- The maintainer uses an AI coding agent interactively during
  development sessions. The maintainer is the author of record for
  every commit, reviews diffs, decides what is merged and pushed, and
  performs the hardware validation. AI output is treated as a draft,
  never as merged fact.
- Commit trailers are balanced by substance: commits whose code or
  text was substantially drafted by the AI carry a
  `Co-Authored-By: opencode-agent[bot]` trailer; commits that are
  solely the maintainer's own edits/directives do not. This file is
  the fuller disclosure record either way. (For completeness: the
  local git object store also contains superseded duplicate copies of
  some 2026-12-11 commits with OpenCode co-author trailers; those
  copies were replaced by the published main-line versions earlier in
  the project and are not reachable from any branch.)
- Approximate split of labour: the maintainer designed the product,
  the architecture, and every release's scope, and ran all hardware
  tests. In the editing sessions, the AI typically drafted most of each
  diff (code, tests, docs) under the maintainer's direction, ran the
  automated test suites, and reported results for the maintainer to
  accept, correct, or reject. Percentages vary by task and are not
  tracked per-commit.

## Tools used

| Tool | Role |
|---|---|
| OpenCode (AI coding agent), powered by the Muse Ember 1.1 Free model | Interactive pair-programming sessions: code and documentation drafts, test runs, repository research, issue filing |
| Web search/extraction (Tavily, via the agent) | Looking up primary sources — e.g. Free Software Directory inclusion criteria and the FSF license list — during the 2026-12-12 documentation work |
| The maintainer's own shell/editor on NixOS | Building, testing, and running the program on real hardware |

No other AI tools are known to have contributed to this repository as
of the date above. If that changes, this table will be updated.

## What the AI helped with (approximately, by area)

- **v0.3 multi-WAN balancing and v0.3.2 host fixes (2026-12-11):**
  AI-assisted implementation of the routing/health code, the Nix
  flake/module/GUIDE/man page, and the follow-up fixes that made the
  first real hardware `apply` balance (evidenced by the superseded
  duplicate commits noted above). The hardware measurements in
  `logs/2026-12-11-v03-two-wan-test.log` were run by the maintainer on
  the real machine.
- **v0.3.3 hardening (2026-12-12):** implementing the failover fix
  (the maintainer supplied the bug report and the fix direction:
  tear down marking when fewer than two WANs are healthy), the atomic
  `nft -f -` stdin reload, SIGTERM/SIGINT handling in `watch`,
  `ExecStopPost` hooks in the systemd unit and NixOS module, unit and
  root-gated integration tests, and the accompanying README/GUIDE/PLAN
  updates. The AI also ran verification in disposable Linux network
  namespaces (atomic nft load, failover teardown of planted stale
  state, SIGTERM cleanup) so the host routing table was never at risk
  during automated checks.
- **Planning and issues (2026-12-12):** drafting the v0.3.3 section,
  the pre-v1.0 Quanta Security Architecture research track (threat
  model, standardised/PQC candidates, R-SEC-01…14), the promotion of
  IPv6 balancing to v0.4 §1, and filing GitHub issues #7–27 — all from
  maintainer-supplied briefs and decisions.
- **Licensing and FSD readiness (2026-12-12):** switching declared
  license metadata from MIT to Apache-2.0 to match the `LICENSE` file,
  researching Free Software Directory criteria from primary FSF
  sources, auditing dependency licenses (`cargo metadata`, nixpkgs
  metadata), writing `DEPENDENCIES.md`/`CHANGELOG.md`, adding
  copyright/SPDX headers, and fixing the resulting
  `lib.licenses.asl20` mistake that the AI itself initially introduced
  (caught by the flake check the AI ran) — a typical example of why
  the maintainer's review and test step exists.
- **IPv6 balancing (2026-12-13, v0.4.0):** drafting the source-address
  research experiments (run by the agent in disposable network
  namespaces: masquerade chosen, route-`src` and NPTv6 rejected on
  measured peer-address evidence, recorded in
  `logs/2026-12-13-v6-source-strategy.log`), the per-family
  implementation (discovery, probes, plan/apply/reset, config), and
  the doc updates. Separate small features from the same session
  (`config validate`, the `doctor` runtime-tool check, example
  configs) were split into their own branches/PRs rather than bundled
  into the IPv6 PR. The maintainer merged three external
  contributor PRs (#34–#36) the same day before this work resumed, and
  directed that this branch be finished as a PR-ready branch without
  the agent pushing it.
- **Hardware QA support:** interpreting test output the maintainer
  pasted back (e.g. why a browser speed test reading ~75 Mbps on
  Wi-Fi was actually IPv6 traffic bypassing the IPv4 balancer) and
  drafting the next commands for the maintainer to run.

## What the maintainer designed, decided, reviewed, modified and tested

Designed and decided by the maintainer, independently of AI drafts:

- The project concept and the whole v0.1 → v0.5 roadmap in `PLAN.md`,
  including the v0.3 architecture decision (policy routing + fwmark +
  nftables/conntrack, main table untouched) and the v0.3.2 empirical
  findings obtained by controlled experiments on hardware.
- The v0.3.3 scope and the failover bug analysis itself (including the
  one-line fix direction), the security architecture's framing
  (standardised algorithms only, no proprietary cryptography, hybrid
  classical/PQC as a research direction), and the decision to promote
  IPv6 balancing to v0.4 §1 after observing browser traffic bypassing
  the IPv4 balancer.
- Licensing decision (Apache-2.0 over MIT), the no-AI-co-author
  preference for published commits, the Free Software Directory
  submission goal, and all configuration values (weights, interface
  choices) used in testing.

Reviewed, modified, and tested by the maintainer:

- Every change was reviewed as a diff or via its test output before
  being committed under the maintainer's git identity and pushed at
  the maintainer's instruction.
- Hardware validation was performed by the maintainer on NixOS:
  `cargo test`, `nix build`, `routing apply`/`watch`/`reset-routing`
  runs (including observing the failover teardown, the mid-watch
  probe flap and recovery, and SIGTERM cleanup), interface-counter
  measurements of the 25/75 split, and browser speed-test observations
  that drove the IPv6 prioritisation.
- Corrections the maintainer directed during the sessions include:
  documentation wording, README accuracy, Nix-specific installation
  instructions replacing the generic `install.sh` path, commit-message
  and co-author conventions, and the licence-metadata switch.

## Third-party code and incompatible licences

Checked 2026-12-12 (and to be re-run whenever borrowed code is
proposed):

- **Method:** inventoried copyright/license notices across all tracked
  files (`grep` for `Copyright`/`SPDX` and for GPL/BSD/MIT/proprietary
  terms in `src/`, `tests/`, `nix/`, and the shell scripts); reviewed
  every file added across git history; listed every crate license
  from `cargo metadata`; verified system-tool licenses via nixpkgs
  metadata (see `DEPENDENCIES.md`).
- **Result:** no third-party code is vendored or embedded in this
  repository. All source files are original to this project and carry
  Apache-2.0 SPDX headers. The only reproduced third-party text is the
  Apache License 2.0 itself in `LICENSE`, reproduced as intended by
  that license. There are no binary blobs.
- **Invoking vs. incorporating:** the program execs GPL/LGPL-licensed
  system tools (`ip`, `nft`, `nmcli`, `ping`, …) as separate processes
  and links only free Rust crates. Running GPL programs as subprocesses
  is aggregation, not incorporation of their code; no GPL code has been
  copied into this Apache-2.0 codebase (GPL-2.0-only code would be
  incompatible with Apache-2.0, and none is present).
- **Ongoing rule:** any future snippet borrowed from another project
  must have its license checked for Apache-2.0 compatibility and its
  provenance noted before merging. Short factual interface syntax
  (command flags, config keys, kernel/nft grammar) is not borrowed
  expression, but substantial code always gets attributed and checked.

## Limitations

- AI assistance can be wrong (incorrect nixpkgs attribute names,
  stale doc claims, over-broad statements have all occurred and been
  caught by tests or the maintainer's hardware runs). Nothing in this
  repository should be trusted merely because an AI produced it; the
  test suites, hardware logs, and maintainer review are the evidence.
- The security architecture described in `PLAN.md` is a research plan,
  not implemented cryptography, and has not been undergone any formal
  security audit.
