# Implementation Tasks: Motel Mesh v2

## Phase 0: Contract and Safety Gates

- [ ] Confirm the v2 protocol table in docs uses only `BEACON`, `CMD`, and `ACK` as `msg_type` values.
- [ ] Freeze envelope fields: `version`, `msg_type`, `src_id`, `dst_id`, `boot_id`, monotonic `msg_id`, `ttl`, `payload`, and authentication tag.
- [ ] Add a release-build gate that fails when `DEBUG_ALLOW_SRC` is enabled.
- [ ] Define the explicit PTY-test and physical-hardware-test opt-ins; keep both disabled in normal commands and CI.
- [ ] Document AC-disconnected bench order and require qualified-person acknowledgement for any later energized validation.

## Phase 1: Firmware and Mesh Protocol

- [ ] Add immutable provisioned `MASTER` and `NODE` roles with unique `device_id`, motel identity, fixed channel, and application credential.
- [ ] Preserve safe relay initialization: write `GPIO4` LOW before selecting OUTPUT on every NODE boot/reset.
- [ ] Implement authenticated `BEACON`, `CMD`, and `ACK` envelope encode/decode and strict unknown-field or invalid-value rejection.
- [ ] Carry `SET`, `PULSE`, and `WATCHDOG` only as operations inside authenticated `CMD`; do not expose them as mesh message types.
- [ ] Generate one random 32-byte `network_key` per motel mesh and provision the shared value into each device's NVS.
- [ ] Implement native mbedTLS HMAC-SHA256, truncate tags to 8 bytes, and sign immutable `version/type/src_id/dst_id/boot_id/msg_id/payload`.
- [ ] Explicitly exclude mutable `ttl` and `hops` from authentication; validate their bounds independently.
- [ ] Add random per-boot `boot_id`, monotonic `msg_id`, and 64-entry LRU anti-replay keyed by `(src_id, boot_id, msg_id)`.
- [ ] Enforce maximum `ttl` 4-5, decrement on forwarding, and never forward at zero.
- [ ] Test 64-entry LRU anti-replay across duplicate, stale, and new-boot frames.
- [ ] Add authenticated neighbor learning from `BEACON` on the fixed provisioned channel.
- [ ] Add bounded forwarding for a failed preferred route through an authenticated alternate route.
- [ ] Implement MASTER ACK timeout of 300 ms base scaled by hops, at most 3 retries, and 300/600/1200 ms ±20% exponential-backoff jitter.
- [ ] Implement one 5-25 ms random delayed forwarding attempt per unique authenticated frame.
- [ ] Emit BEACON every 5 s plus 0..1500 ms jitter and mark NODE offline after more than 20 s without authenticated traffic.
- [ ] Add `ACK` correlation to the original `msg_id` and observed NODE state.
- [ ] Preserve NODE-local `PULSE` 1..600000 ms and `WATCHDOG` 0..60000 ms with overflow-safe timing.
- [ ] Verify PULSE expiry and enabled WATCHDOG shutdown continue when MASTER, desktop, and RF route are absent.
- [ ] Keep optional TX power controls bounded and provisioning-only; never use them as an auth mechanism.

## Phase 2: Local Storage and Command Reconciliation

- [ ] Add room storage with exact fields `room_id`, `device_id`, `desired_state`, and `last_known_state` plus optional display metadata.
- [ ] Reject schema aliases such as `requested_state` and `actual_state`; no compatibility columns are required.
- [ ] Add provisioned device records for role, motel, fixed channel, activation state, and last authenticated observation.
- [ ] Add command records with stable `msg_id`, operation, destination `device_id`, lifecycle, hop-scaled ACK timeout, and retry attempt.
- [ ] Add events containing `device_id`, optional `msg_id`, source, action, result, state values, and compact diagnostics.
- [ ] Update `desired_state` when the operator submits a valid intent, not on speculative retry.
- [ ] Update `last_known_state` only from authenticated `BEACON` or `ACK` observations.
- [ ] On reconnect, compare desired and known state and surface `RECONCILE_REQUIRED` without automatic stale replay.
- [ ] Resynchronize all nine NODE identities and SQLite observations within 15 seconds after simultaneous boot.
- [ ] Add bounded transitions for `PENDING`, `ACKNOWLEDGED`, `TIMEOUT`, and `FAILED`.
- [ ] Add persistence and migration tests proving v1 tables remain usable where applicable while no v1 mesh compatibility is claimed.

## Phase 3: Tauri Backend and Strict ACL

- [ ] Add focused commands for room/device listing, one-at-a-time provisioning, one room command, command status, topology, and event listing.
- [ ] Validate all operation ranges, roles, IDs, state values, and active device references in Rust before serial transmission.
- [ ] Restrict Tauri capabilities to the exact main-window commands and events used by the UI.
- [ ] Add ACL regression tests proving no wildcard command, shell, filesystem, unrestricted event, or serial permission is granted.
- [ ] Add a MASTER-only serial session that never opens NODE hardware from the default desktop path.
- [ ] Add reconnect synchronization that requests current authenticated state and does not resend stale control messages.
- [ ] Add PTY transport tests behind explicit opt-in and prevent their session from selecting physical ports by default.
- [ ] Add physical serial hardware mode behind a separate explicit opt-in and AC-disconnected preflight.

## Phase 4: Desktop UI and Nine-Step Provisioning

- [ ] Show one bounded mesh with MASTER plus nine active or available NODE slots.
- [ ] Add a sequential provisioning wizard with exactly steps 1 through 9; activate only after identity, role, channel, and authentication are verified.
- [ ] Block step N+1 after any failure or ambiguity in step N until the operator resolves or explicitly restarts that NODE step.
- [ ] Show room fields as `desired_state` and `last_known_state`; do not label aliases as authoritative state.
- [ ] Show `RECONCILE_REQUIRED` and request explicit operator action when desired and known state differ.
- [ ] Show command `msg_id`, destination `device_id`, lifecycle, ACK result, and timeout/failure reason.
- [ ] Show route quality, preferred hop, and alternate-route events without writing a row for every RF retry.
- [ ] Classify RF UI quality as `good` for > -75 dBm, `warning` for -75..-85 dBm, and `critical` for < -85 dBm.
- [ ] Disable normal pulse and state actions for inactive, unauthenticated, or role-mismatched devices.

## Phase 5: Protocol and Integration Verification

- [ ] Run a deterministic simulator with 1 MASTER plus 9 NODE identities and verify every NODE can authenticate a BEACON and ACK.
- [ ] Complete nine sequential simulated provisioning operations and prove a failed step blocks automatic advancement.
- [ ] Test duplicate receipt of one `msg_id` produces one command effect and one terminal command event.
- [ ] Test `ttl` 4-5 forwarding, zero-hop drop, and bounded route exhaustion.
- [ ] Break the preferred route and prove delivery uses an authenticated alternate route while correlation stays on the original command.
- [ ] Test forged, unknown-source, wrong-motel, malformed, oversized, and out-of-range payload rejection without relay state change.
- [ ] Test desktop reconnect reconciliation for equal and divergent desired/known states; verify no stale command replay.
- [ ] Test NODE-local pulse and watchdog autonomy with MASTER and desktop disconnected.
- [ ] Verify 30-50 rooms map to four to six independent bounded shards rather than an expanded single mesh.

## Phase 6: Real Validation

- [ ] Run `pio run -d firmware/esp32` and retain real build output.
- [ ] Run `cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml` and retain real output.
- [ ] Run `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml` and retain real output, including ACL and PTY opt-in tests.
- [ ] Run the configured frontend typecheck and `pnpm --dir apps/desktop build`; retain real output.
- [ ] Run `openspec status --change motel-mesh-v2 --json` and validate all required artifacts if the CLI is available.
- [ ] Run release configuration checks proving `DEBUG_ALLOW_SRC` is absent.
- [ ] With explicit opt-in only, run a PTY E2E test that provisions 9 simulated NODEs and checks command correlation/reconciliation.
- [ ] With separate explicit opt-in and AC disconnected, test 10 boards over 3-4 hops with 50 commands; require PDR >= 98% after retries.
- [ ] Require E2E p95 < 150 ms at 1 hop and < 500 ms at 3-4 hops.
- [ ] Verify 9 simultaneous NODE boots reach 100% online and SQLite resync within 15 seconds.
- [ ] Verify physical USB serial, fixed channel, authenticated BEACON/ACK, safe LOW reset, one PULSE expiry, WATCHDOG shutdown, and alternate route indication with AC disconnected.
- [ ] Confirm no code changed under the existing v1 OpenSpec change and no main specs were modified by this planning-only work.
