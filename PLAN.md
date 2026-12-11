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
  failure/recovery hysteresis) decide which WANs are in the hash ring;
  re-applying = regenerating the nft table + rules transactionally.

**Why not the alternatives (for v0.3):**

| Candidate | Verdict for v0.3 | Reason |
|---|---|---|
| Policy routing + fwmark + conntrack (nft) | **Chosen** | Per-flow persistence, NM coexistence, clean rollback, proven at scale (mwan3) |
| Linux multipath (`nexthop … weight`) in main table | Rejected for now | Requires replacing NM's default route (fragile, NM re-adds/removes it); kernel re-hashes *all* flows when a nexthop disappears; no per-flow health control. Retained as a v0.4/v0.5 option for router/server modes where we own the main table |
| Source-address rules only (`ip rule from <src>`) | Insufficient alone | Works as fallback for unmarked traffic, but cannot distribute one host's flows by policy |
| nftables NAT/SNAT steering only | Rejected for now | NAT changes addresses after routing decisions; marking must happen before NAT. Needed later for router/NAT mode (v0.4+) |
| `tc`/eBPF steering | Research track (v0.4+) | Powerful for per-app/cgroup classification, but higher complexity/fragility; revisit for v0.4 §3–4 |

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

- **IPv6 balancing:** `ip6` route tables + fwmark rules + `ip6` nft
  chain mirroring the v4 design (same masquerade caveat, plus NDP/
  privacy-address considerations).
- **Sticky-by-destination mode:** optional assignment strategy for
  users who want same-destination affinity (CDN pinning) — needs a
  design that works at lookup time (e.g. hash on destination only,
  which *is* available then, accepting per-destination buckets).
- **Per-application routing (v0.4 §3–4):** cgroup/socket marks applied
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

---

# Quanta Bond — Version 0.4
## Advanced and Aggressive Networking

Build on v0.3.

### Primary objective

Introduce an advanced networking mode for users who want more control over routing and connection selection.

This version should expose more aggressive traffic-management capabilities without compromising the reliability of the default mode.

### 1. Advanced mode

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

### 2. Dynamic weighting

Implement adaptive traffic weights using:
- Measured throughput.
- Latency.
- Packet loss.
- Connection stability.
- Configured maximum capacity.
- User-defined preferences.

Avoid reacting to every small measurement fluctuation.

Use smoothing, minimum observation periods, and hysteresis to prevent constant route switching.

### 3. Traffic classification

Introduce optional traffic policies.

Examples:
- Interactive traffic: prioritize latency.
- Large downloads: prefer high-throughput paths.
- Video streaming: prioritize stability.
- Background traffic: distribute across available paths.
- User-defined applications: configurable routing rules.

Investigate cgroup-based classification, socket marks, nftables, and policy routing.

Do not pretend that all applications can be identified reliably by process name alone.

### 4. Per-application routing

Where technically feasible, allow users to configure:

- Application name or executable.
- Preferred interface.
- Backup interface.
- Routing priority.
- Whether automatic failover is permitted.

Use reliable Linux mechanisms.

Document limitations, especially for applications that spawn subprocesses or use shared network services.

### 5. Advanced health monitoring

Introduce:
- Adaptive health-check intervals.
- Connection degradation detection.
- Latency trend monitoring.
- Packet-loss trend monitoring.
- Recovery stability checks.

Ensure the system does not mistake temporary congestion for a complete network failure.

### 6. Advanced CLI

Add:

- `quanta-bond mode aggressive`
- `quanta-bond mode conservative`
- `quanta-bond policy list`
- `quanta-bond policy add`
- `quanta-bond policy remove`
- `quanta-bond monitor`
- `quanta-bond benchmark`

The benchmark command should test connections independently and optionally compare them.

### 7. Dashboard and observability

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

### 8. Reliability

Aggressive mode must:
- Have a configurable safety fallback.
- Preserve the ability to return to conservative mode.
- Detect its own routing failures.
- Restore previous state on service shutdown.
- Avoid leaving orphaned nftables rules or routing tables.
- Survive interface reconnections and IP changes.

The system must not lock the user out of networking through a failed configuration.

### 9. Performance testing

Benchmark:
- Single-interface throughput.
- Multiple-interface throughput.
- Latency under load.
- Failover response time.
- CPU and memory consumption.
- Stability over extended operation.

Compare against ordinary NetworkManager routing.

### Completion criteria

Version 0.4 is complete when advanced mode provides adaptive, configurable traffic management with clear monitoring and reliable rollback.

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
