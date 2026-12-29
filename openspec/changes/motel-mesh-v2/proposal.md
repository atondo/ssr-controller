# Change: Motel Mesh v2

## Why

The controller must scale from one USB-connected SSR to a local motel mesh without depending on cloud connectivity. One MASTER coordinates up to nine NODE controllers while preserving local SSR fail-safe behavior, per-device accountability, and an explicit, provisioned trust boundary.

The target deployment has one MASTER and nine NODE devices. The design also accommodates 30-50 rooms as a planning rationale: a fixed 10-device per-MASTER shard keeps command fan-out, route repair, event correlation, and provisioning manageable. A larger motel can run additional independent motel meshes rather than weakening the single-mesh trust or routing bounds.

## What Changes

- Add an application-layer motel mesh with exactly one role per device: `MASTER` or `NODE`.
- Add a provisioned, fixed-radio-channel topology for one MASTER and nine NODE devices.
- Add a `BEACON` / `CMD` / `ACK` envelope carrying `msg_id`, `src_id`, `dst_id`, and `ttl`; set maximum `ttl` to 4-5 hops.
- Add application-layer authentication bound to a motel-wide provisioned secret, not to link-layer Wi-Fi assumptions.
- Preserve autonomous NODE-side `PULSE` and `WATCHDOG` safety actions after a route or host disappears.
- Add room records using exactly `desired_state` and `last_known_state`, plus device correlation in events.
- Add desktop provisioning, state reconciliation, topology visibility, and command acknowledgement for up to nine sequential NODE onboarding steps.

## Capabilities

### `firmware-serial`

Provide MASTER/NODE role behavior, authenticated mesh-originated safe commands, local timers, serial mesh status, and fail-safe compatibility boundaries.

### `mesh-protocol`

Define fixed-channel discovery, authenticated `BEACON`, `CMD`, and `ACK` forwarding, bounded `ttl`, duplicate suppression, route failure, and alternate route behavior.

### `local-storage`

Store rooms with exact desired/known state fields, provisioned device identity, mesh topology observations, and `device_id`-correlated events for reconciliation.

### `desktop-controller`

Provide strictly scoped Tauri commands for provisioning, topology, room desired state, command status, reconciliation, and opt-in PTY or hardware verification.

## Impact

- `firmware/esp32/`: role provisioning, mesh radio integration, authentication, envelope validation, forwarding, and autonomous safety timers.
- `apps/desktop/src-tauri/`: mesh serial transport, provisioning, reconciliation, persistence, and strict Tauri ACL permissions.
- `apps/desktop/src/`: room and mesh UI, sequential provisioning workflow, command status, and debug controls.
- `openspec/changes/ssr-controller-v1/`: remains unchanged and is not used as the compatibility target for mesh features.
- Runtime persistence: rooms, devices, topology, commands, and correlated events in local SQLite.
- Operations: provision each NODE sequentially while AC remains disconnected, then perform explicit hardware tests only through opt-in paths.

## Out of Scope

- Cloud accounts, synchronization, or remote motel administration.
- Dynamic channel selection, automatic channel hopping, or runtime RF discovery.
- Dimming or phase-angle control.
- Modifying or requiring v1 wire compatibility beyond preserving the safe autonomous relay behavior concept.
- Treating `SET`, `PULSE`, or `WATCHDOG` as mesh envelope types; they are application command payload operations inside `CMD`.
- Energized AC mains testing during development, automated tests, provisioning, or default desktop workflows.
- A 30-50 node single mesh; larger deployments use independent shards of one MASTER plus up to nine NODE devices each.

## Safety Notes

- Keep every AC load terminal disconnected for implementation, unit, integration, PTY, provisioning, and bench tests unless an explicit `SSR_HARDWARE_E2E=1`-style opt-in is enabled by a qualified operator.
- Every NODE must initialize `GPIO4` LOW before OUTPUT and retain MCU-local `PULSE` expiry and `WATCHDOG` shutdown independently of MASTER or desktop availability.
- Use a fixed provisioned channel and a motel-specific application secret. Radio presence, source address, or USB connection is not authentication.
- `ttl` is at most 4-5 hops. Messages at expiry are dropped and may not be retransmitted forever.
- Optional `DEBUG_ALLOW_SRC` is compile-time debug-only and must never be present in release builds; optional TX power tuning must not replace authentication or receive-side validation.
- Strict Tauri ACL permissions expose only the commands required by the main desktop window. PTY and physical hardware actions require an explicit test opt-in.
