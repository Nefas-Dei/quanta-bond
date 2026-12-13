# Quanta Bond — Version 0.2
## Automatic MPTCP Endpoint Management

You are working on Quanta Bond, a Linux network-management utility written in Rust.

The existing v0.1 implementation successfully:
- Detects NetworkManager devices.
- Monitors network state changes.
- Detects Wi-Fi and Android USB tethering.
- Reads MPTCP kernel status and endpoint information.
- Detects interface disconnections and reconnections.
- Runs in conservative monitoring mode.
- Leaves NetworkManager routing decisions untouched.

The following environment has been tested:
- Arch Linux
- GNOME 50
- NetworkManager 1.58
- Linux kernel with MPTCP support
- Wi-Fi interface: `wlan0`
- Android USB tethering: `enp0s20f0u3`
- MPTCP enabled through `net.mptcp.enabled=1`

### Primary objective

Upgrade Quanta Bond from a monitoring utility into an automatic MPTCP endpoint manager.

### 1. Interface discovery

Implement reliable dynamic discovery of network interfaces.

Requirements:
- Detect newly connected interfaces.
- Detect disconnected interfaces.
- Detect interface address changes.
- Support Ethernet, Wi-Fi and USB tethering.
- Do not hardcode interface names.
- Ignore loopback and unsuitable interfaces.
- Obtain IPv4 and IPv6 addresses.
- Identify link-local addresses and avoid registering unsuitable addresses.
- Work with NetworkManager-managed devices.

The implementation must not assume that USB tethering always receives the same IP address.

### 2. MPTCP endpoint lifecycle

Implement automatic endpoint registration and cleanup using Linux MPTCP interfaces.

Requirements:
- Register eligible interface addresses.
- Use appropriate `subflow` and `dev` settings.
- Support IPv4 and IPv6 where available.
- Remove stale endpoints when an address disappears.
- Update endpoints when an address changes.
- Avoid duplicate endpoint registration.
- Preserve endpoints that Quanta Bond does not own.
- Track endpoint ownership internally.

Do not blindly flush all MPTCP endpoints.

Use the Linux MPTCP generic netlink interface if practical. If using `ip mptcp`, invoke it safely and handle command failures.

### 3. Network state management

Implement a state reconciliation mechanism.

Quanta Bond should compare:
- Currently available interfaces.
- Their current IP addresses.
- Existing MPTCP endpoints.
- Endpoints previously registered by Quanta Bond.

It should apply only the changes necessary to make the actual state match the desired state.

The operation must be idempotent.

### 4. Configuration

Provide a TOML configuration file.

Include:
- Automatic endpoint management toggle.
- Interface exclusions.
- Interface inclusion rules.
- IPv4/IPv6 preferences.
- Endpoint flags.
- Reconciliation interval.
- Logging level.
- Conservative mode.

Provide sensible defaults.

### 5. CLI

Implement or improve:

- `quanta-bond status`
- `quanta-bond interfaces`
- `quanta-bond mptcp`
- `quanta-bond watch`
- `quanta-bond config`
- `quanta-bond doctor`

`doctor` should report whether MPTCP is enabled, whether required permissions are available, and whether endpoint management is operational.

### 6. Safety

This version must not:
- Change default routes.
- Change NetworkManager connection priorities.
- Modify DNS.
- Disable existing connections.
- Restart NetworkManager automatically.
- Delete unrelated MPTCP endpoints.

Use root privileges only for operations that require them.

### 7. Testing

Create tests for:
- Interface appearance.
- Interface disappearance.
- IP address changes.
- Duplicate endpoint prevention.
- Stale endpoint cleanup.
- IPv4 and IPv6 handling.
- Ownership preservation.
- Reconciliation after application restart.

Include integration tests where possible.

### Completion criteria

Version 0.2 is complete when Quanta Bond can automatically maintain correct MPTCP endpoints as interfaces connect, disconnect, and change addresses.

Do not implement load balancing or traffic routing in this version.

Inspect the existing codebase before making changes. Preserve working v0.1 functionality, document architectural changes, and provide a migration guide.

---

# Quanta Bond — Version 0.3
## Conservative Multi-WAN Load Balancing

Build on the completed and tested v0.2 implementation.

### Status

**Implemented in v0.3.2 and hardware-validated (2026-12-11, Wi-Fi + USB
tether):** weighted distribution measured 24.8%/75.2% for a configured
25/75 split over 12 parallel IPv4 downloads; DNS intact while applied;
rollback via `reset-routing` leaves the main table byte-identical.
Full evidence: `logs/2026-12-11-v03-two-wan-test.log` §8–9.

**v0.3.3 (below) fixes a failover bug found in v0.3.2 after that
validation:** `routing::apply` with fewer than two healthy WANs used to
return "routing unchanged" while a previously applied nft table and
fwmark rules were still loaded, so new flows kept being marked towards
the dead WAN. The v0.3.2 measurements above remain valid for the
two-WAN balanced case; the failover case is corrected in v0.3.3.

### Architecture decision (recorded 2026-12, after research)

**Chosen for v0.3 — policy-based routing with fwmark + conntrack, marked via nftables.**
This is the OpenWrt/mwan3-proven pattern, adapted to a NetworkManager laptop client:

- One routing table per WAN (tables numbered `1000+slot`), each holding that
  interface's default route (`default via <gw> dev <dev> src <ip>`). The main
  table and NetworkManager's own default routes are **never modified**, so
  rollback = delete our `ip rule`s + flush our tables + drop our nft table.
- A single owned nftables table (`ip quanta_bond`, OUTPUT/route-mangle hook)
  marks *new* locally-originated connections and saves the mark to conntrack;
  established packets restore it (`ct mark` → `meta mark`). This pins every
  flow to one WAN for its lifetime — no mid-flow path flapping.
- New-flow assignment uses weighted random marking
  (`numgen random mod 100` + a `map` of weighted mark ranges), persisted to
  conntrack so established packets keep their WAN. *Empirical correction
  (2026-12-11, kernel 6.18):* consistent hashing on transport payloads does
  not work at the `route` OUTPUT hook — conntrack/transport fields are not
  usable when the routing decision is made, so hashed marks never steer
  (measured: flows followed the main table despite being marked). Random
  assignment at lookup + conntrack pinning afterwards also distributes
  flows to the *same* destination across WANs. Marked traffic is
  masqueraded in postrouting, because a rerouted packet still carries the
  source address from the initial main-table lookup (without masquerade,
  replies to the non-main WAN never arrive — also measured).
- `ip rule` entries (`fwmark 0x<slot> lookup <table>`, priority `10000+slot`,
  i.e. evaluated before the main table at 32766) steer marked traffic.
- Health checks (gateway ping + internet probe + DNS check, with
  failure/recovery hysteresis) decide which WANs are eligible to receive
  new flows (weighted-random assignment, conntrack-pinned — there is no
  hash ring in the shipped design; see the empirical findings above);
  re-applying = regenerating the nft table + rules transactionally
  (single `nft -f -` swap, see v0.3.3 below).

**Why not the alternatives (for v0.3):**

| Candidate | Verdict for v0.3 | Reason |
|---|---|---|
| Policy routing + fwmark + conntrack (nft) | **Chosen** | Per-flow persistence, NM coexistence, clean rollback, proven at scale (mwan3) |
| Linux multipath (`nexthop … weight`) in main table | Rejected for now | Requires replacing NM's default route (fragile, NM re-adds/removes it); kernel re-hashes *all* flows when a nexthop disappears; no per-flow health control. Retained as a v0.4/v0.5 option for router/server modes where we own the main table |
| Source-address rules only (`ip rule from <src>`) | Insufficient alone | Works as fallback for unmarked traffic, but cannot distribute one host's flows by policy |
| nftables NAT/SNAT steering only | Rejected for now | NAT changes addresses after routing decisions; marking must happen before NAT. Needed later for router/NAT mode (v0.4+) |
| `tc`/eBPF steering | Research track (v0.4+) | Powerful for per-app/cgroup classification, but higher complexity/fragility; revisit for v0.4 §4–5 |

### v0.3.2 empirical findings (hardware, kernel 6.18 — read before touching routing.rs)

Controlled experiments with minimal nft chains + interface counters
established kernel behaviour that contradicts the obvious designs:

1. **Assignment cannot be ct/transport-gated.** At the `route` OUTPUT
   hook the routing decision is made with conntrack/transport fields not
   yet usable: rules gated on `ct state new` or hashing `tcp sport`
   never steer the initial lookup (flows followed the main table despite
   conntrack marks being set afterwards). Assignment must be
   ct-independent (`meta mark == 0` + weighted random); conntrack is
   used afterwards to *pin* the chosen mark (`ct mark set` at
   LOCAL_OUT, restore-first ordering for established packets).
2. **Reroute keeps the initial source address.** Changing the fwmark
   reroutes the packet, but it still carries the saddr from the initial
   main-table lookup — replies to the non-main WAN never arrive
   (measured: constant-mark reroute without masquerade = connect
   timeouts). Per-mark `masquerade` in postrouting is therefore
   mandatory, not optional.
3. **LAN destinations must bypass marking.** Hashing/randomising flows
   to LAN IPs (notably DNS servers on the *other* LAN) breaks them.
   Private/LAN destinations return unmarked; every per-WAN table also
   carries all WANs' connected routes.
4. **Packaging:** the binary execs `nft`/`ping`/`nmcli` by name; under
   `sudo`/`nix run` the PATH is empty — the flake package wraps PATH,
   the NixOS module installs the tools system-wide.
5. **Test-method lessons:** curl prefers IPv6 (only Wi-Fi had public
   v6) making IPv4 balancing invisible — always test with `curl -4`;
   cumulative `/sys` byte counters beat rounded `stats` shares for
   measuring splits; Cloudflare's speed endpoint rate-limits (429)
   under repeated testing — use repository mirrors with Range requests.

**Known limitations carried into v0.4+:** IPv4-only balancing (IPv6
stays on the main table); assignment is weighted-random per new flow
(no per-destination affinity mode); flows already open when balancing
is applied may be disturbed (they keep their cached route until they
reconnect — new flows are always correct).

### New stage candidates discovered from these findings

- **IPv6 balancing:** promoted to v0.4 §1 as that version's first
  deliverable (see there for the full requirements and open research
  questions).
- **Sticky-by-destination mode:** optional assignment strategy for
  users who want same-destination affinity (CDN pinning) — needs a
  design that works at lookup time (e.g. hash on destination only,
  which *is* available then, accepting per-destination buckets).
- **Per-application routing (v0.4 §4–5):** cgroup/socket marks applied
  *before* our assignment rule (socket mark must win over random).
- **Router/NAT mode:** PREROUTING marking + SNAT (mwan3-style) to share
  the balanced link with LAN devices; reuses the masquerade machinery.

**Retained for later, advanced stages** (one backend now, more later — the
balancer is implemented behind a small internal "plan" abstraction so new
backends/strategies slot in): router/forwarding mode (PREROUTING marking +
SNAT, for sharing the bonded link), ECMP nexthop-object groups, flowtable
offload, cgroup/socket-mark per-application policies (v0.4), and finally
kernel MPTCP as the transport itself (v0.5), which supersedes flow-level
balancing for single-flow aggregation.

### Primary objective

Introduce actual traffic distribution across multiple available internet connections.

This version should support multiple network paths while keeping NetworkManager in control wherever possible.

Important distinction: this is multi-connection load balancing, not guaranteed single-flow bandwidth aggregation.

### 1. Connection monitoring

Monitor each eligible connection independently.

Collect:
- Interface status.
- Local IP address.
- Gateway.
- Default route.
- Network reachability.
- Latency.
- Packet loss.
- Recent connection failures.
- Estimated available bandwidth, if measurable.

Do not assume that an interface is usable merely because it is connected.

### 2. Connection health checks

Implement configurable health checks.

Requirements:
- Test actual internet reachability.
- Detect gateway availability.
- Detect DNS failures separately from general connectivity failures.
- Support configurable probe destinations.
- Avoid excessive network requests.
- Use multiple probes where appropriate.
- Implement failure thresholds and recovery thresholds.

A single failed ping must not immediately disable a connection.

### 3. Load-balancing architecture

Design a safe Linux multi-WAN routing architecture.

Investigate suitable approaches, including:
- Policy-based routing.
- Multiple routing tables.
- Connection marks.
- nftables.
- Linux multipath routing.
- NetworkManager integration.

Choose the most reliable architecture and document the reasoning.

Do not implement an approach simply because it is convenient.

### 4. Traffic distribution

Implement configurable traffic distribution strategies:

- Weighted distribution.
- Equal distribution.
- Priority-based failover.
- Latency-aware selection.
- Health-aware selection.

The system should account for the fact that different connections may have different capacities.

For example:
- Wi-Fi: 100 Mbps.
- USB tethering: 30 Mbps.

An equal distribution strategy should not necessarily assign identical traffic volumes to both.

### 5. Connection persistence

Ensure that established connections do not unexpectedly break when the load-balancing decision changes.

Requirements:
- Maintain connection tracking.
- Avoid randomly changing the outgoing interface of an established flow.
- Use consistent flow hashing or connection marking.
- Avoid routing asymmetry where possible.
- Handle interface disconnections gracefully.

### 6. Failover

When one connection becomes unavailable:
- Stop assigning new traffic to it.
- Preserve unaffected connections.
- Allow new traffic to use healthy paths.
- Reintroduce recovered connections after successful health checks.

Do not promise seamless preservation of every existing TCP connection after its underlying path disappears.

### 7. Modes

Implement:

`conservative`
- Safe default.
- Monitor and distribute traffic only when explicitly enabled.
- Preserve NetworkManager's normal connection management.

`auto`
- Automatically use healthy eligible connections.
- Respect configured weights and priorities.

`failover`
- Use a preferred connection.
- Switch to alternatives only when necessary.

### 8. Statistics

Add:

`quanta-bond stats`

Display:
- Per-interface upload.
- Per-interface download.
- Total traffic.
- Connection health.
- Latency.
- Active flows, if available.
- Traffic distribution percentages.

Use reliable kernel counters or other appropriate sources.

### 9. Safety and recovery

Before changing routing or firewall state:
- Save the previous configuration.
- Apply changes transactionally where possible.
- Validate the resulting routing state.
- Roll back on failure.

Provide:
`quanta-bond reset-routing`

This command should restore the routing configuration previously recorded by Quanta Bond, without deleting unrelated system configuration.

Never overwrite arbitrary firewall rules.

### 10. Testing

Test:
- Two working connections.
- One working and one failed connection.
- Recovery of a failed connection.
- Different connection weights.
- Long-lived TCP connections.
- DNS traffic.
- Interface disconnection during active traffic.
- Reboot and service restart.

### Completion criteria

Version 0.3 is complete when separate network flows can reliably use multiple internet connections, with measurable traffic distribution and working failover.

Do not claim that a single download will achieve the combined speed of both connections.

### v0.3.3 — "Harden what exists" (failover correctness release)

No new features. This release exists because review found that the
v0.3.2 failover path was broken, and that the surrounding lifecycle
(stop/crash cleanup, reload atomicity) had matching gaps.

- [x] **Failover fix (the release blocker).** In `routing::apply`, the
  `< 2 healthy WANs` branch used to return "routing unchanged" — but any
  previously applied nft table, fwmark rules and per-WAN tables were
  still loaded. With a 25/75 split, ~75% of new flows kept being marked
  to the now-dead WAN and timed out (e.g. phone tether unplugged). The
  branch now calls `reset_inner()`, tears down everything Quanta Bond
  installed, clears the persisted routing record, and leaves the main
  table in control: one healthy WAN means no marking at all.
- [x] **Atomic nft reload.** Reloads were delete-then-load via a fixed
  `/tmp/quanta-bond.nft` path, leaving a window with no marking. They
  are now a single payload on stdin — `table ip quanta_bond {}`
  (pre-create, so the delete succeeds on first apply) + `delete table
  ip quanta_bond` + the new table — committed by one `nft -f -`
  transaction. Piping on stdin also removes the fixed temp path as
  root (correctness under `sudo`, not just hygiene under the service's
  `PrivateTmp`).
- [x] **Stop hook in both service definitions.** The systemd unit and
  the NixOS module now set
  `ExecStopPost=-…/quanta-bond reset-routing`, so stopping or crashing
  the daemon removes applied marking instead of leaving it running
  with no health checks behind it. `watch` additionally handles
  SIGTERM/SIGINT itself (flag + cleanup + exit) for hand-run use;
  ExecStopPost remains the backstop for SIGKILL/crash. `reset-routing`
  is idempotent and only ever touches Quanta Bond-owned state.
- [x] **Root-gated integration test.** `apply → reset →
  main-table-identical` (plus: nft table present after apply, no
  fwmark rules to tables 1000–1015 after reset), skipped unless run as
  root on a host where the plan actually applies (≥ 2 healthy WANs).
  Config/state are redirected to a temp dir, and reset always runs
  before assertions so a failure cannot strand applied routing.
- [x] **Docs drift:** stale "hash ring" / consistent-hashing wording in
  this plan, `GUIDE.md` and `routing.rs` corrected to the shipped
  weighted-random + conntrack-pinning design.
- [ ] **Hardware failover test (manual, before calling v0.3 done):**
  with both WANs up and a 25/75-weighted balance applied, start
  parallel IPv4 downloads (`curl -4`, Range requests against a mirror
  that tolerates them — see the test-method lessons above) and confirm
  the split from `/sys` interface counters. Mid-download, pull the USB
  tether cable. Expected: flows on the dead path fail/retry, new flows
  succeed entirely on Wi-Fi promptly after the failure threshold, and
  the dead interface's counters stop growing for new flows. Reconnect
  the tether and confirm it rejoins only after the recovery threshold.
  Record the run in `logs/` like the 2026-12-11 test.

Completion criteria for v0.3.3: falling to one healthy WAN removes all
Quanta Bond marking within one probe cycle; stopping the service (or
killing `watch`) leaves no stale marking; reloads never pass through a
no-marking window; the root-gated test passes on hardware.

---

# Quanta Bond — Version 0.4
## IPv6 Balancing, Then Advanced and Aggressive Networking

Build on v0.3.

### Primary objective

**First deliverable: IPv6 balancing with parity to the v0.3 IPv4
mechanism.** Then, an advanced networking mode for users who want more
control over routing and connection selection, without compromising the
reliability of the default mode.

Why IPv6 first (measured 2026-12-12): a browser speed test (fast.com)
read ~75 Mbps — the Wi-Fi link speed — identically with and without the
USB tether and with and without Quanta Bond running. Cause: browsers
prefer IPv6 (Happy Eyeballs), only Wi-Fi had an IPv6 default route, and
v0.3 balances IPv4 only, so the traffic never entered the balancer at
all. For a user whose actual problem is slow internet, a balancer that
is invisible to IPv6-first traffic is not a working solution, however
correct its IPv4 path is. IPv6 parity therefore precedes every
aggressive-mode feature below; those sections follow once IPv6 is
measured working on hardware.

### 1. IPv6 balancing (first deliverable)

Extend the v0.3 design — per-WAN tables, fwmark rules, owned nft table,
conntrack pinning, main table untouched — to IPv6, as a **per-family**
decision. The data plane stays 100% kernel mechanisms (fib rules +
nftables); userspace remains control-plane only (discovery, probes,
rule installation).

Requirements:

- **Discovery:** per-interface IPv6 global addresses, prefix lengths,
  and the RA default gateway (typically link-local `fe80::…` from
  `ip -6 route`). Ignore link-local/ULA addresses as WAN sources, but
  keep their connected routes. Handle multiple global addresses per
  interface and privacy (temporary) address rotation: prefer the
  stable/preferred global address as the per-WAN table source, and
  re-plan when addresses change.
- **Plan & signature:** the routing plan becomes per-family. Its
  signature must include each WAN's addresses and gateway, so an
  address/gateway change alone re-triggers apply — this also fixes
  the latent v0.3 staleness where a DHCP renewal on the same interface
  never re-applied.
- **Per-family applicability & failover:** each family is balanced
  only with ≥ 2 healthy WANs *for that family*, decided independently
  (the common home case — IPv6 on Wi-Fi only — must leave v6 on the
  main table undisturbed while v4 balances). Dropping below 2 healthy
  WANs for a family tears down *that family's* marking only, mirroring
  the v0.3.3 failover fix — no stale marks to a dead v6 path.
- **Rules (proposal, to confirm in implementation):** IPv6 routing
  tables in a separate range (`2000+slot`), `ip -6 rule` fwmark
  entries evaluated before the main table, and a distinct v6 mark
  range (`0x100+slot`) so logs and conntrack stay unambiguous across
  families. `reset-routing` sweeps both families; the service stop
  hook needs no change.
- **nftables:** a second owned table, `table ip6 quanta_bond6`,
  mirroring the v4 chains (restore `ct mark`, bypass, weighted-random
  assignment, pin to conntrack). Bypass list for v6: loopback,
  ULA `fc00::/7`, link-local `fe80::/10`, multicast `ff00::/8` — LAN
  destinations (including LAN DNS over v6) stay unmarked, with every
  WAN's connected v6 routes present in every per-WAN v6 table.
- **Source-address problem — RESOLVED 2026-12-13 by measurement**
  (`logs/2026-12-13-v6-source-strategy.log`, disposable multi-netns
  topology with ISP-style ingress prefix filters on both WAN routers,
  server-side peer logging): **per-mark ip6 masquerade (NAT66)** is
  the chosen mechanism, mirroring v4. Measured: with no source fix
  and with route-level `src` in the per-WAN table, the server still
  saw the *first* WAN's prefix as source (route `src` is ignored
  after fwmark reroute, same as IPv4) and traffic was dropped at the
  second WAN's ingress filter; with `mark … masquerade` in the ip6
  nat postrouting chain the source became the egress WAN's address
  and ping succeeded end-to-end. NPTv6 (RFC 6296) prefix translation
  was also exercised: it rewrites the prefix but its IID ownership
  collides with addresses the host legitimately owns on the egress
  WAN, and replies broke in the test topology — rejected in favour
  of masquerade, which is simpler here because the host owns a global
  address on each egress WAN. **Status: implemented on this branch**
  (version bump to follow in its own PR after merges; two-public-
  IPv6-WAN hardware test still pending, issue #13).
- **Health checks per family:** gateway probe must handle link-local
  gateways (`ping -I <dev> fe80::…%<dev>` scope), internet probe uses
  configurable v6 targets (`probe_targets6`, e.g. a public resolver's
  v6 address) bound to the interface under test, same hysteresis
  machinery keyed by (interface, family).
- **Config & surface:** gate v6 balancing on routing being active and
  `ipv6_enabled` (add an explicit `ipv6_balancing` option if that
  coupling proves wrong); `routing plan` dry-run and `routing show`
  report both families; `stats` distinguishes per-family applied
  state.
- **Tests:** two WANs with public IPv6 → parallel `curl -6` downloads,
  `/sys` counters split ≈ configured weights; browser/fast.com style
  multi-flow sanity check (the original motivating case); mixed case
  (one WAN v6-only, one v4-only) → each family governed correctly
  with no regression; privacy-address rotation and RA-gateway loss →
  re-plan with no stale source; per-family cable-pull failover;
  root-gated integration test extended to assert the **IPv6** main
  table is also byte-identical after apply → reset.
- **Honest scope:** still flow-level balancing. IPv6 makes the
  balancer *visible* to real browser traffic; it does not aggregate
  a single flow (v0.5).

### 2. Advanced mode

Introduce:

`quanta-bond mode aggressive`

This mode may:
- Adjust routing policies dynamically.
- Recalculate connection weights.
- Prioritize lower-latency connections.
- Respond more quickly to connection degradation.
- Distribute traffic more actively.
- Reconfigure eligible routing rules as network conditions change.

It must remain configurable and reversible.

### 3. Dynamic weighting

Implement adaptive traffic weights using:
- Measured throughput.
- Latency.
- Packet loss.
- Connection stability.
- Configured maximum capacity.
- User-defined preferences.

Avoid reacting to every small measurement fluctuation.

Use smoothing, minimum observation periods, and hysteresis to prevent constant route switching.

### 4. Traffic classification

Introduce optional traffic policies.

Examples:
- Interactive traffic: prioritize latency.
- Large downloads: prefer high-throughput paths.
- Video streaming: prioritize stability.
- Background traffic: distribute across available paths.
- User-defined applications: configurable routing rules.

Investigate cgroup-based classification, socket marks, nftables, and policy routing.

Do not pretend that all applications can be identified reliably by process name alone.

### 5. Per-application routing

Where technically feasible, allow users to configure:

- Application name or executable.
- Preferred interface.
- Backup interface.
- Routing priority.
- Whether automatic failover is permitted.

Use reliable Linux mechanisms.

Document limitations, especially for applications that spawn subprocesses or use shared network services.

### 6. Advanced health monitoring

Introduce:
- Adaptive health-check intervals.
- Connection degradation detection.
- Latency trend monitoring.
- Packet-loss trend monitoring.
- Recovery stability checks.

Ensure the system does not mistake temporary congestion for a complete network failure.

### 7. Advanced CLI

Add:

- `quanta-bond mode aggressive`
- `quanta-bond mode conservative`
- `quanta-bond policy list`
- `quanta-bond policy add`
- `quanta-bond policy remove`
- `quanta-bond monitor`
- `quanta-bond benchmark`

The benchmark command should test connections independently and optionally compare them.

### 8. Dashboard and observability

Provide a useful terminal interface.

Show:
- Connection status.
- Per-interface throughput.
- Current routing decisions.
- Connection weights.
- Latency.
- Packet loss.
- Failover events.
- Active policies.

Avoid unnecessary resource consumption.

### 9. Reliability

Aggressive mode must:
- Have a configurable safety fallback.
- Preserve the ability to return to conservative mode.
- Detect its own routing failures.
- Restore previous state on service shutdown.
- Avoid leaving orphaned nftables rules or routing tables.
- Survive interface reconnections and IP changes.

The system must not lock the user out of networking through a failed configuration.

### 10. Performance testing

Benchmark:
- Single-interface throughput.
- Multiple-interface throughput.
- Latency under load.
- Failover response time.
- CPU and memory consumption.
- Stability over extended operation.

Compare against ordinary NetworkManager routing.

### Completion criteria

Version 0.4 is complete when **IPv6 balancing works on hardware with
parity to IPv4** (§1's tests pass, including the browser/fast.com
motivating case and per-family failover) **and** advanced mode provides
adaptive, configurable traffic management with clear monitoring and
reliable rollback. The IPv6 criteria are gating: aggressive features
do not substitute for them.

Do not advertise single-flow aggregation as a feature of this version.

---

# Quanta Bond — Version 0.5
## Genuine MPTCP Bonding and Remote Endpoint Support

Build on the completed v0.4 implementation.

### Primary objective

Introduce genuine multi-path bandwidth aggregation using MPTCP and an optional remote endpoint.

This is the version that aims to make a single logical connection use multiple physical internet connections.

Important technical requirement:

Local MPTCP endpoint registration alone cannot guarantee bandwidth aggregation with ordinary internet servers. Genuine end-to-end MPTCP requires support at the remote endpoint, or a compatible tunnel/proxy architecture that carries traffic over multiple paths.

Do not claim that arbitrary websites or download servers support MPTCP.

### 1. Remote endpoint architecture

Design an optional remote MPTCP endpoint.

The architecture should allow:

Laptop → Multiple local internet connections → Remote MPTCP server → Internet

The remote server must:
- Support Linux MPTCP.
- Accept multiple subflows from the client.
- Forward traffic to the internet.
- Return traffic through the bonded connection.
- Provide appropriate routing and NAT.
- Handle connection failures.

Investigate whether a transparent tunnel or a SOCKS/HTTP proxy architecture is most appropriate.

Explain the trade-offs before implementation.

### 2. Client-side bonding

Implement a client-side tunnel or transport mechanism that:
- Uses available local network paths.
- Establishes multiple MPTCP subflows.
- Maintains a logical connection to the remote endpoint.
- Uses multiple paths where available.
- Detects failed subflows.
- Re-establishes subflows after recovery.
- Handles IP address changes.
- Preserves sessions when possible.

Use kernel MPTCP functionality rather than attempting to simulate aggregation using ordinary independent TCP connections.

### 3. Server-side component

Create a separate server component.

Possible project structure:

`quanta-bond-client`
`quanta-bond-server`

The server should provide:
- MPTCP listener.
- Secure client authentication.
- Traffic forwarding.
- NAT or appropriate routing integration.
- Health monitoring.
- Session management.
- Configurable bandwidth and connection limits.

Document the server's installation and security requirements.

### 4. Security

> **Superseded in detail by "Quanta Security Architecture" at the end of
> this document (pre-v1.0 research track):** threat model, standardised
> algorithms (including post-quantum candidates), device admission,
> release signing and key management are specified there. The research
> issues in that section must be resolved before this section is
> implemented. The summary below still applies.

Implement:
- Strong client authentication.
- Encrypted tunnel traffic.
- Secure key management.
- Replay protection where applicable.
- Input validation.
- Safe server defaults.
- No hardcoded credentials.
- No unauthenticated public relay.

Do not assume MPTCP itself provides encryption.

Use established, audited cryptographic protocols and libraries rather than inventing encryption.

### 5. Path scheduling

Investigate Linux MPTCP path managers and schedulers.

Support suitable scheduler configurations, including:
- Default scheduling.
- Backup path behaviour.
- Active use of multiple paths.
- Path prioritization.

Do not assume that simply registering two endpoints causes the kernel to distribute traffic equally.

Measure actual subflow usage.

### 6. Bonding statistics

Introduce:

`quanta-bond bond status`

`quanta-bond bond stats`

Display:
- Remote endpoint status.
- Number of established subflows.
- Active interfaces.
- Per-subflow throughput.
- Total upload/download throughput.
- Reconnection events.
- Aggregate throughput.
- Tunnel overhead, where measurable.

Clearly distinguish:
- Available interface bandwidth.
- Actual MPTCP throughput.
- Aggregate throughput.
- Single-flow throughput.

### 7. Resource and cost awareness

The system must support self-hosted remote endpoints.

The client should not require a commercial VPN subscription.

Document:
- Minimum server requirements.
- Expected bandwidth limitations.
- Data transfer costs.
- Hosting requirements.
- Public IP and firewall requirements.
- Security implications.

Do not assume the user has a VPS or paid hosting.

Provide a local testing setup using two Linux network namespaces or virtual machines where feasible.

### 8. Failure handling

Test:
- Both paths available.
- One path disconnected during an active transfer.
- One path restored.
- Both paths temporarily unavailable.
- Remote endpoint unavailable.
- Remote endpoint restart.
- Client restart.
- Address changes.
- Long-running transfers.

A failed path must not unnecessarily terminate healthy subflows.

### 9. Performance verification

Create reproducible tests comparing:

A. Wi-Fi alone.

B. USB tethering alone.

C. Wi-Fi and USB with ordinary multi-WAN load balancing.

D. Wi-Fi and USB with the MPTCP bonding endpoint.

Measure:
- Single TCP transfer throughput.
- Multiple simultaneous TCP transfer throughput.
- Upload throughput.
- Download throughput.
- Latency.
- Packet loss.
- CPU overhead.

Do not report the sum of interface speeds as achieved throughput unless measurements support it.

### 10. Final user experience

Provide commands such as:

- `quanta-bond bond setup`
- `quanta-bond bond connect`
- `quanta-bond bond disconnect`
- `quanta-bond bond status`
- `quanta-bond bond stats`
- `quanta-bond server install`
- `quanta-bond server status`

The server installation command must be optional.

Keep the existing local monitoring and load-balancing functionality usable without a remote server.

### Completion criteria

Version 0.5 is complete only when:
- A remote MPTCP endpoint is operational.
- Multiple local network paths establish usable MPTCP subflows.
- Actual traffic is carried over those paths.
- Single-flow throughput is measured.
- Failure and recovery behaviour is tested.
- The security model is documented.

If genuine aggregation cannot be implemented with the selected architecture, explain exactly why and propose a technically valid alternative. Never substitute ordinary multi-WAN load balancing and call it MPTCP bonding.

---

# Quanta Bond — Pre-v1.0 Research Track
## Quanta Security Architecture: signatures, encryption, authentication, device admission

### Status and rules for this track

- **Planning and research only. Do not implement cryptographic features
  yet** — and do not leave security as an afterthought either. Every
  item below is a research question to answer *before* the v0.5 remote
  endpoint (or any release-signing practice) is built on top of it.
- This is a **project-wide security initiative**, not just a tunnel
  feature. If the conventions chosen here (release signing, key
  handling, verification) settle well, other Nefas-Dei projects should
  be able to adopt them.
- It is a **gate for v1.0** (see the v1.0 stub at the end): v1.0 must
  not ship a remote endpoint that is unauthenticated or unencrypted,
  and the remote-endpoint work in v0.5 §4 must follow whatever this
  track decides.

### Threat model (what "protected" must mean)

Protected against:

- **Passive capture.** Someone on any path — shared Wi-Fi, LAN, ISP,
  either WAN link — records our packets. Tunnel traffic must stay
  confidential and forward-secret: decrypting a later-compromised key
  must not decrypt earlier captures.
- **Active tampering / man-in-the-middle** between client and remote
  endpoint: modification, impersonation of either side, and
  downgrade to weaker/older settings.
- **Unknown or rogue devices.** A device that is not on the approved
  list must not be able to join the bond, use the remote endpoint as a
  relay, or impersonate an approved client (and vice versa: the
  client must verify the server).
- **Replay.** Captured handshake/session messages must not be reusable
  to rejoin, re-authenticate, or re-spend a session.
- **Supply chain.** Tampered or spoofed release artifacts (binaries,
  install paths) must be detectable before they run.
- **Revoked/compromised device keys** continuing to connect after
  revocation.

Honest limits (document these for users, don't oversell):

- A compromised endpoint is compromised; cryptography protects data
  *in transit*, not data on a seized machine.
- Observers still see metadata: endpoints, timing, packet sizes.
  This track does not claim anonymity.
- Encryption covers the **client ↔ remote endpoint leg**. Traffic
  beyond the remote endpoint to its final destination depends on that
  destination's own security (typically TLS). Local-only mode
  (v0.3/v0.4) has no remote tunnel and therefore nothing here to
  encrypt — local load balancing must never be marketed as encrypted.
- MPTCP is a multipath **transport**, not an encryption protocol.
  Bonding with MPTCP and encrypting are separate layers, both needed.

### The distinct concepts (don't conflate them)

| Concept | Purpose | Potential use in Quanta Bond |
|---|---|---|
| Digital signatures | Prove authenticity and integrity | Verify official releases; authenticate handshake transcripts |
| Encryption | Protect data from interception | Encrypt client ↔ remote-endpoint tunnel traffic |
| Authentication | Establish who is connecting | Mutually authenticate client device and remote server; reject unknown devices |
| Key management | Generate, store, rotate and revoke keys | Manage per-device and per-server identities |
| Replay protection | Prevent reuse of captured messages | Protect handshake and session establishment |
| Integrity verification | Detect unauthorised modification | Verify artifacts, and (where it earns its keep) config/state |

### Non-negotiable principles

- **No proprietary cryptography.** Don't create a "Quanta Encryption
  Algorithm", "Quanta Signature Protocol" or "Quanta Secure Cipher".
  We may write our own *protocol specification and implementation
  around* standard primitives — never invent the primitives.
- **Standardised algorithms and audited libraries only** (see the
  toolbox below), with published test vectors and constant-time
  implementations.
- **No hardcoded credentials or shared secrets**, anywhere, ever.
  Every device and server gets its own keypair.
- **Mutual authentication by default.** The server verifies the
  client *and* the client verifies the server, pinned at setup time.
- **Fail closed.** Unknown device, unverifiable signature, expired or
  revoked key, or a negotiated algorithm outside the allowlist means
  *refuse*, never "warn and continue".

### Standards toolbox (candidates to evaluate, not decisions)

| Standard / technology | Purpose | Notes |
|---|---|---|
| **ML-KEM (FIPS 203)** | Post-quantum key establishment | NIST-standardised; quantum-resistant shared-secret establishment |
| **ML-DSA (FIPS 204)** | Post-quantum digital signatures | NIST-standardised; signature sizes in the low-KB range — handshake cost must be measured on tethered links |
| **SLH-DSA (FIPS 205)** | Hash-based post-quantum signatures | NIST-standardised, conservative assumptions, but large signatures (up to tens of KB) — unlikely for handshakes, possible for offline release signing |
| **Ed25519 (RFC 8032)** | Classical digital signatures | Compact, fast, mature; **not** quantum-resistant. A reasonable conventional choice for release signing today |
| **TLS 1.3 (RFC 8446)** | Encrypted, mutually authenticated transport | Strong candidate for the client-server tunnel: forward secrecy, server authentication, optional client authentication (mTLS). Over an MPTCP stream socket the subflows are below TLS and invisible to it — to be confirmed in research |
| **WireGuard** | Modern VPN design study | Public-key peer identity model worth studying; its UDP transport cannot simply be substituted for an MPTCP/TCP tunnel |
| **Sigstore** | Artifact signing and build provenance | Candidate for trustworthy release distribution (keyless OIDC signing + transparency log, or with existing keys) |

Primary references: NIST FIPS 203/204/205; Rescorla (2018), RFC 8446
(TLS 1.3); Josefsson & Liusvaara (2017), RFC 8032 (EdDSA);
Donenfeld (2020), WireGuard; Sigstore documentation.

### Candidate directions to evaluate during research

These are hypotheses to test, **not** chosen designs:

1. **TLS 1.3 with mutual authentication** as the tunnel layer over
   MPTCP, with device identity carried as client certificates or
   pinned raw public keys (private-CA vs self-signed-pinned is an open
   question for a self-hosted, single-user product). Key questions:
   Rust TLS stack maturity (e.g. rustls), its post-quantum group
   roadmap, and how certificate/key pinning UX works for pairing.
2. **A Noise/WireGuard-style static-identity handshake** (per-device
   static keypairs, transcript authentication, forward-secret
   session keys). Key question: a custom protocol composition carries
   a heavy review burden — is there an audited implementation, and
   would independent review be obtained before v1.0?
3. **Hybrid classical + post-quantum cryptography during migration.**
   Investigate hybrid key establishment (e.g. classical X25519 +
   ML-KEM combiners as standardised/pre-standardised for TLS) and
   possibly dual/hybrid signatures, so that traffic is secure if
   *either* component holds. The negotiation must be downgrade-proof:
   once post-quantum is negotiated, silent fallback to classical-only
   must be impossible, and the algorithm allowlist policy is a
   research decision, not an implementation detail.

Decision criteria for every candidate: FIPS/standard status and
implementation audit status (including FIPS-validated modules where
available); Rust library maturity and maintenance; key/signature
sizes and handshake round-trips on lossy, high-latency tethered links
(measure, don't guess — ML-DSA/SLH-DSA sizes may rule options in or
out); side-channel resistance; published test vectors and interop;
licence.

### Device admission: rejecting unknown devices

- Each device generates its **own identity keypair locally** (OS
  CSPRNG); private keys never leave the device and are never shared.
- **Pairing ceremony:** the server operator explicitly approves a
  device by its public-key fingerprint, compared out-of-band (e.g.
  short fingerprint shown on both ends / QR), SSH-style. Unapproved
  devices get no relay traffic — connection refused or quarantined,
  and logged.
- The client likewise **pins the server's identity at setup** and
  refuses to tunnel to anything else claiming the name.
- **Revocation:** removing a device's key must immediately refuse new
  sessions (and the treatment of already-open sessions is a research
  question). Rotation/expiry must be possible without re-pairing
  everything by hand.
- CLI surface is TBD by research (something like `bond devices`,
  `bond approve`, `bond revoke`), and `bond status` must make the
  admission state legible: who is approved, who was refused, whose
  key was revoked.
- Same model for the server side: a freshly installed remote endpoint
  accepts **no** unauthenticated public relay traffic, ever.

### Release and artifact signing

- Official Quanta Bond releases/binaries should be **signed, and the
  signature verified before install** (including what `install.sh`
  and the Nix packaging do — Nix content-addressing and signature
  verification interact and need an explicit answer).
- Candidates: Ed25519 offline signing keys (simple, mature, not
  quantum-resistant), Sigstore (provenance + transparency log,
  keyless or key-based), and a migration path to ML-DSA/SLH-DSA
  (possibly dual-signing during transition) as tooling matures.
- Signing-key custody is part of the design: offline root key,
  how/when subkeys are used, and compromise recovery. Private keys
  never enter the repository or CI logs.
- conventions decided here are intended to be reusable by other
  Nefas-Dei projects.

### Key management (applies to all of the above)

Generation from the OS CSPRNG; storage with restrictive permissions
(private keys `0600`, directory not world-readable) with OS-keyring
and TPM-backed storage evaluated as options; per-device keys (never
shared); rotation and expiry; revocation lists or equivalent;
backup/recovery without weakening the model; and a written
compromised-key response procedure. Usability is a requirement: if
backing up or rotating a key is too painful, users will bypass it.

### Replay and session security

Handshake nonces/transcript binding, sequence protection for session
traffic, timestamp/clock-skew policy, and the risks of session
resumption (resumption tickets are a classic replay/downgrade trap —
decide explicitly whether resumption exists at all).

### Research issues to file (do the research, then decide)

File these as issues when the track starts; none is an implementation
task yet:

- [ ] **R-SEC-01 Threat model:** workshop/STRIDE pass over the v0.5
  client-server architecture; confirm assets, attackers, and the
  honest-limits list above; decide what local-only mode promises.
- [ ] **R-SEC-02 TLS 1.3 over MPTCP:** evaluate mutual-TLS tunnel over
  an MPTCP stream socket (rustls and alternatives), certificate vs
  raw-key pinning, and private-CA UX for self-hosted single-user setups.
- [ ] **R-SEC-03 Noise/WireGuard-style handshake:** compare against
  R-SEC-02; identify audited implementations; cost the independent
  review a custom composition would need.
- [ ] **R-SEC-04 Post-quantum key establishment:** ML-KEM (FIPS 203)
  implementation selection for Rust (FIPS-validated modules, audit
  status, test vectors) and hybrid classical+PQC combiners.
- [ ] **R-SEC-05 Algorithm negotiation & downgrade policy:** allowlists,
  hybrid-migration rules, and why silent classical-only fallback is
  forbidden; what happens when peers differ.
- [ ] **R-SEC-06 Signatures for releases:** Ed25519 vs ML-DSA
  (FIPS 204) vs SLH-DSA (FIPS 205) vs dual-signing; signature/key
  sizes, tooling, and the migration trigger.
- [ ] **R-SEC-07 Sigstore adoption:** artifact signing + build
  provenance for binaries, `install.sh`, and the Nix flake; how
  verification is enforced at install time.
- [ ] **R-SEC-08 Device pairing UX:** fingerprint comparison ceremony,
  first-run provisioning, headless-server flow, refusal logging.
- [ ] **R-SEC-09 Revocation & rotation protocol:** immediate-refusal
  semantics, open-session treatment, key expiry, re-pairing after loss.
- [ ] **R-SEC-10 Key storage options:** `0600` files vs OS keyring vs
  TPM2; backup/recovery story that users will actually follow.
- [ ] **R-SEC-11 Replay & session resumption analysis:** nonce/sequence
  design space for the chosen candidate; resumption yes/no.
- [ ] **R-SEC-12 Performance on real links:** handshake sizes and
  round-trips (especially ML-DSA/SLH-DSA) over USB-tethered and
  high-latency paths; fragmentation/MTU effects; benchmark plan.
- [ ] **R-SEC-13 Metadata leakage:** what observers still learn
  (endpoints, timing, sizes) and the exact user-facing wording.
- [ ] **R-SEC-14 Independent review & adoption:** external crypto
  review/audit required before v1.0; publishing the resulting
  conventions for other Nefas-Dei projects to adopt.

### Phasing before v1.0

1. **Research:** close R-SEC-01…13 with written decisions per issue.
2. **Prototype spikes only:** isolated experiments (never in the
   production path) validated against published test vectors.
3. **Review:** independent security review of the chosen design +
   implementation plan (R-SEC-14) *before* it becomes the v0.5
   remote endpoint's security layer.
4. **Implement** under the v0.5 criteria, then re-audit.

---

# Quanta Bond — Version 1.0 (gate, scope TBD)

Scope is decided after v0.4, v0.5 and the security research track.
Entry criteria already fixed:

- The Quanta Security Architecture decisions are implemented and
  independently reviewed: encrypted, mutually authenticated remote
  endpoint; unknown devices rejected; releases signed and verified.
- Everything in v0.5's completion criteria, measured on hardware.
- No feature is advertised beyond what measurements and the threat
  model support (local balancing ≠ bonding ≠ encryption).

Until those criteria are met there is no v1.0 — shipping an
unauthenticated, unencrypted remote relay and calling it done is
exactly the outcome this plan exists to prevent.

---

*This document is released under the Apache License, Version 2.0
(see `LICENSE`), the same license as the code and the rest of the
documentation in this repository.*
