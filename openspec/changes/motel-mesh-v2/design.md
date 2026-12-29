# Design: Motel Mesh v2

## Context

Motel Mesh v2 extends the local controller into a bounded, motel-specific mesh. A MASTER is connected to the desktop over the existing local serial boundary, while up to nine NODE devices control room SSR outputs. The mesh must operate without cloud services, preserve safe output behavior during link loss, and expose commands as correlated, reconcilable state rather than fire-and-forget serial writes.

The frozen deployment shape is one MASTER and nine NODE devices. The 30-50 room requirement is met by deploying independent 10-device shards, each with its own MASTER and motel credential, or by phasing shards; it is not met by silently raising hop, routing, or flood limits in one mesh. This limits contention and makes node-by-node provisioning observable.

## Goals

- Give every device one exact role: `MASTER` or `NODE`.
- Provision nine NODE devices sequentially with visible success or failure for each step.
- Authenticate every accepted mesh command at the application layer with a motel-specific credential.
- Bound forwarding to 4-5 hops and suppress duplicate deliveries by `msg_id` and source.
- Route room operations through `BEACON`, `CMD`, and `ACK` envelopes only.
- Keep pulse and watchdog shutdown autonomous on each NODE.
- Reconcile desired state with observed NODE state and persist correlated history.
- Keep AC disconnected unless an operator explicitly opts into qualified hardware verification.

## Non-Goals

- Open or ad-hoc joining without provisioning.
- Unauthenticated development traffic in release firmware.
- Dynamic radio-channel discovery or hopping.
- A single flat 30-50 device mesh.
- Compatibility with an omitted v1 target or replay of v1 control messages onto the mesh.
- Dimming, recurring schedules, cloud synchronization, or remote administration.

## Architecture Decisions

### Device Roles and Provisioning

Provision each device with a unique `device_id`, one `role`, a motel identifier, the motel application authentication material, and one fixed radio channel. Role is immutable at runtime: only MASTER coordinates serial and mesh traffic; NODE accepts addressed room commands and reports state. Exactly one MASTER is expected per mesh, and no more than nine NODE identities may be activated in one provisioning set.

Provision NODEs one at a time. The operator connects a device to the controlled provisioning path, assigns identity and role, writes the fixed motel configuration, verifies its authenticated BEACON/ACK round trip, then marks the record active before starting NODE 2. Each device stores the mesh's shared 32-byte `network_key` in NVS as the motel credential; provisioning generates that key randomly for the network and distributes it to every member. Failure leaves that NODE inactive and blocks automatic progression, preventing ambiguous bulk provisioning.

Provisioning never energizes a relay during normal setup. All default tests use AC disconnected. A deliberately enabled hardware mode is separate from normal provisioning and requires explicit operator opt-in and a qualified person.

### Serial Boundary and Role Compatibility

The desktop talks only to the MASTER serial interface. Serial requests for provisioning, topology, command submission, and status remain NDJSON but may not be interpreted as mesh envelope types. `SET`, `PULSE`, and `WATCHDOG` remain safe application operations carried in a `CMD` payload. `BEACON` announces reachability and state; `ACK` reports command outcome and observed state.

v2 does not promise byte-for-byte compatibility with a v1 mesh target because no such v1 mesh target exists. Existing v1 autonomous safety semantics remain the safety baseline, not a protocol adapter contract. The v1 change and main code stay untouched during planning.

### Application Envelope

Every mesh record uses one top-level envelope with `version`, `msg_type`, `src_id`, `dst_id`, `boot_id`, `msg_id`, `ttl`, `payload`, and an authentication tag. `msg_type` is exactly one of `BEACON`, `CMD`, or `ACK`.

- `BEACON`: announced identity, role, reachability, and observed NODE state.
- `CMD`: addressed operation containing `SET`, `PULSE`, or `WATCHDOG` plus validated arguments.
- `ACK`: response tied to the original `msg_id`, including acceptance, execution outcome, and last known SSR state when available.

Receivers reject unknown types, missing fields, invalid IDs, unauthenticated payloads, and `ttl` above the configured 4-5 hop limit. Forwarding consumes one `ttl`; `ttl` zero is delivered only when locally addressed and is never forwarded. Anti-replay combines a random per-boot `boot_id`, a monotonically increasing `msg_id`, and a 64-entry LRU keyed by `(src_id, boot_id, msg_id)`. `msg_id` correlation remains stable through retries, forwarding, ACK, and SQLite events.

Authentication uses native mbedTLS HMAC-SHA256 with the provisioned 32-byte NVS `network_key`, truncated to 8 bytes for transmission. The immutable signed input binds `version`, `type`, `src_id`, `dst_id`, `boot_id`, `msg_id`, and `payload`; `ttl` and `hops` are explicitly excluded so forwarding may mutate hop metadata without invalidating the tag. A compile-time `DEBUG_ALLOW_SRC` may whitelist a debug source only in explicitly non-release firmware; it must not bypass field validation. TX power tuning may assist bench reception but cannot substitute for authentication.

### Routing and Failure Behavior

Use a small recent-neighbor routing table learned only from authenticated BEACON traffic on the provisioned fixed channel. MASTER-addressed ACKs use a learned next hop; if absent, a bounded route discovery or controlled flood within `ttl` 4-5 may be used. The implementation must not create an unbounded rebroadcast loop.

When a direct path fails, the sender marks the route degraded and tries an authenticated alternate neighbor within the same mesh budget. The MASTER uses a 300 ms base ACK timeout scaled by estimated hops, at most 3 retries, and exponential backoff with per-attempt jitter: 300/600/1200 ms, each ±20%. A route failure may not cause stale commands to replay after reconciliation. Desktop state remains `PENDING` until an authenticated ACK yields `ACKNOWLEDGED`/`FAILED` or the bounded schedule yields `TIMEOUT`. A new explicit command receives a new `msg_id` unless an application-level idempotent retry intentionally preserves the original correlation key.

Each authenticated repeater forwards a unique frame at most once, after a 5-25 ms random delay. This delay creates opportunistic route diversity without flooding the same unique frame. NODEs emit BEACONs every 5 seconds plus 0..1500 ms jitter; MASTER marks a NODE offline when no authenticated BEACON or ACK is received for more than 20 seconds.

### NODE Safety Autonomy

A NODE validates and acknowledges a command before executing only the supported operation. Its relay begins in the safe LOW state. `PULSE` duration is 1..600000 ms and expires on the NODE without MASTER connectivity. `WATCHDOG` uses 0..60000 ms; when enabled, expiry sets output LOW and reports a fault. Time checks use overflow-safe elapsed arithmetic.

If the desktop or MASTER becomes unavailable, a NODE does not hold an unbounded software-safe state by consulting the network. It completes its existing MCU-owned pulse, applies watchdog shutdown if enabled, and may later advertise state through BEACON after connectivity returns.

### Desktop State Model and Reconciliation

Persist rooms with exact fields `room_id`, `device_id`, `desired_state`, and `last_known_state`; do not define or expose `requested_state` or `actual_state` aliases. Additional metadata may include display name and timestamps. `desired_state` is operator intent. `last_known_state` is only an authenticated NODE observation from BEACON or ACK.

A desktop command first updates `desired_state`, creates a command record and correlated event, then sends `CMD`. ACK reconciliation updates `last_known_state`. On reconnect, the desktop requests authenticated topology/state and compares both fields. If they differ, show a non-destructive `RECONCILE_REQUIRED` state and require explicit user or policy action to issue a new command. Reconnect itself never replays stale control traffic.

Events include `device_id`, stable `msg_id` when applicable, source, action, result, and state fields. Room events and mesh faults must be filterable by device. Transition-only logging avoids one row per retry or periodic BEACON while retaining command and state changes. Radio quality is derived from received RF signal strength: greater than -75 dBm is `good`, -75 through -85 dBm is `warning`, and less than -85 dBm is `critical`. The reconnect synchronizer SHALL restore all nine online identities and reconcile their persisted SQLite state within 15 seconds after simultaneous startup.

### Tauri Boundary

Use exact, purpose-specific IPC permissions for listing rooms/devices, provisioning one device, issuing one validated room command, listing correlated events, and starting explicit test sessions. The main window receives only required capabilities. No broad `core:default`, wildcard command permission, unrestricted event listen, filesystem, shell, or serial scope is added.

PTY integration and hardware tests are disabled by default. An automated test suite enables PTY only through an explicit environment or test profile. Physical serial and AC-adjacent hardware checks require a separate opt-in; normal CI and default UI paths cannot activate them.

### Scalability Rationale

Thirty to fifty rooms require four to six independent shards, depending on the site, with one MASTER and at most nine NODEs per shard. This keeps each route table and duplicate cache bounded, prevents a single serial MASTER from becoming a 50-device command bottleneck, and makes 9-step provisioning repeatable. The motel desktop may aggregate shard databases or views later, but this change treats each active mesh as a bounded security and routing domain.

### Fixed Radio Policy

The channel is selected during site provisioning and written identically to all devices in one motel mesh. Runtime channel scanning and fallback are prohibited. If signal quality is poor, installation may adjust TX power, antenna placement, or a new provisioned channel during a controlled maintenance operation; active runtime traffic must not hop automatically.

## Acceptance Architecture

A protocol simulator must exercise 1 MASTER plus 9 NODE identities, 9 sequential provisioning completions, duplicate message delivery, `ttl` expiry, retry timing, a failed preferred route, and a successful alternate route. A PTY test may verify serial transport and desktop reconciliation with hardware disabled. A physical test, if explicitly enabled, must begin with AC disconnected and prove GPIO safe-low, authenticated BEACON/ACK, one PULSE expiry, watchdog shutdown, and serial/mesh disconnect behavior. The AC-disconnected acceptance campaign uses 10 boards, 3-4 hops, and 50 commands, with PDR at least 98% after retries, end-to-end p95 below 150 ms at one hop and below 500 ms at 3-4 hops. In the simultaneous-boot case, nine NODEs must reach 100% online, and SQLite must be resynchronized within 15 seconds.

## Risks and Mitigations

| Risk | Mitigation |
| --- | --- |
| One rogue device injects room commands | 32-byte per-motel key, native mbedTLS HMAC-SHA256 truncated to 8 bytes, and strict field validation. |
| Captured frame is replayed after a reboot | Random `boot_id`, monotonic `msg_id`, and 64-entry `(src_id, boot_id, msg_id)` LRU reject replay. |
| Retry or forwarding storm overloads mesh | Hop-scaled 300 ms ACK timeout, 3 retries, 300/600/1200 ms ±20% backoff, and one 5-25 ms delayed forward per unique frame. |
| Stale beacon state hides simultaneous boot failure | 5 s + 0..1500 ms BEACON cadence, 20 s offline threshold, and 15 s SQLite resync acceptance. |
| Debug bypass ships in release | Compile-time check rejects `DEBUG_ALLOW_SRC` in release configuration. |
| Duplicate forwarding storms mesh | Bounded TTL, deduplication cache, and `msg_id` correlation. |
| Preferred route fails | Mark degraded and try one bounded alternate route; expose timeout. |
| Host loss leaves relay active | NODE-owned PULSE and WATCHDOG timers enforce MCU shutdown policy. |
| Desired and known state diverge | Persist exact fields and explicit reconciliation after reconnect. |
| Bulk provisioning mislabels devices | Require nine sequential, individually verified onboarding steps. |
| Large motel overloads a mesh | Use independent 10-device shards for 30-50 rooms. |
| AC testing causes injury or damage | Default off and qualified, explicit hardware opt-in with AC disconnected. |
| Broad Tauri IPC expands attack surface | Minimal command permissions, no wildcard scope, and ACL regression tests. |
