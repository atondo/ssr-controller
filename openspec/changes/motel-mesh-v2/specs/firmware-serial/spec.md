# Firmware Serial Specification

## ADDED Requirements

### Requirement: Exactly One Device Role

Firmware SHALL be provisioned with exactly one runtime-immutable role: `MASTER` or `NODE`.

#### Scenario: Device is provisioned as MASTER

- **GIVEN** a device has valid motel configuration and role `MASTER`
- **WHEN** firmware starts
- **THEN** it exposes the desktop serial coordination path
- **AND** it does not activate a NODE relay command role

#### Scenario: Device is provisioned as NODE

- **GIVEN** a device has valid motel configuration and role `NODE`
- **WHEN** firmware starts
- **THEN** it controls its own SSR path and emits authenticated state
- **AND** it does not issue MASTER coordination responses from the desktop role

#### Scenario: Role configuration is missing or duplicated

- **GIVEN** role is absent or both roles are configured
- **WHEN** firmware validates provisioning
- **THEN** activation fails closed
- **AND** no mesh command may change relay state

### Requirement: Fixed Provisioned Mesh Identity

Firmware SHALL store a unique `device_id`, motel identifier, fixed channel, the mesh's shared 32-byte `network_key`, random per-boot `boot_id`, and monotonic `msg_id` state before mesh activation. The `network_key` SHALL be persisted in NVS and SHALL be random at network creation, not randomly different per device.

#### Scenario: Identity is not fully provisioned

- **GIVEN** one required identity, motel, channel, or credential field is absent
- **WHEN** firmware attempts activation
- **THEN** it remains unprovisioned and rejects mesh traffic
- **AND** provisioning reports the exact missing category without exposing secret material

### Requirement: App-Authenticated Envelope Dispatch

Firmware SHALL accept only `BEACON`, `CMD`, and `ACK` envelopes authenticated with native mbedTLS HMAC-SHA256. The transmitted tag SHALL be truncated to 8 bytes.

#### Scenario: Valid CMD arrives for this NODE

- **GIVEN** an authenticated `CMD` addresses the active NODE and has valid `ttl`
- **WHEN** verification and bounds validation succeed
- **THEN** firmware dispatches the contained `SET`, `PULSE`, or `WATCHDOG` operation
- **AND** emits an `ACK` correlated by the original `msg_id`

#### Scenario: Forged motel command arrives

- **GIVEN** a `CMD` has a message form accepted by the parser but invalid authentication
- **WHEN** firmware verifies it
- **THEN** it rejects the envelope without executing it
- **AND** relay state, timers, and command counters remain unchanged

#### Scenario: Immutable fields produce the authentication tag

- **GIVEN** an envelope has `version`, type, source, destination, boot identity, message identity, and payload
- **WHEN** firmware creates or verifies HMAC-SHA256
- **THEN** the signed input is exactly `version/type/src_id/dst_id/boot_id/msg_id/payload` in the canonical protocol order
- **AND** `ttl` and `hops` are explicitly excluded from the signed input

#### Scenario: Replayed authenticated frame arrives

- **GIVEN** an earlier authenticated key `(src_id, boot_id, msg_id)` is present in the 64-entry LRU
- **WHEN** the same frame arrives again
- **THEN** firmware rejects it without executing, acknowledging, or forwarding it
- **AND** a new random `boot_id` with a monotonic `msg_id` is treated as a distinct boot sequence

### Requirement: Serial Commands Do Not Become Mesh Types

The firmware SHALL treat `SET`, `PULSE`, and `WATCHDOG` as operations carried inside authenticated `CMD` and SHALL NOT expose them as `msg_type` values.

#### Scenario: Envelope uses PULSE as msg_type

- **GIVEN** a received mesh record sets `msg_type` to `PULSE`
- **WHEN** envelope validation runs
- **THEN** firmware rejects it as an unknown message type
- **AND** it does not start a pulse

### Requirement: Autonomous NODE Timers

Each NODE SHALL own its pulse and watchdog deadlines and SHALL NOT require MASTER or desktop communication to expire them.

#### Scenario: MASTER disappears during PULSE

- **GIVEN** a valid `PULSE` is active on NODE 5 and its duration expires
- **WHEN** the MASTER and RF route are unavailable
- **THEN** NODE 5 drives the SSR LOW at expiry
- **AND** marks the pulse inactive

#### Scenario: Enabled watchdog expires without host activity

- **GIVEN** watchdog_ms is in 1..60000 and no valid NODE-authoritative activity resets it before expiry
- **WHEN** the NODE deadline passes
- **THEN** firmware drives the SSR LOW
- **AND** later status reports the watchdog fault

#### Scenario: Timer crosses millisecond wrap

- **GIVEN** a pulse or watchdog spans a `millis()` counter wrap
- **WHEN** elapsed time is evaluated with overflow-safe arithmetic
- **THEN** expiry occurs after the configured duration
- **AND** does not happen early or remain indefinitely active

### Requirement: Release Authentication Boundary

Release firmware SHALL NOT use `DEBUG_ALLOW_SRC` to bypass source authentication.

#### Scenario: Release build includes DEBUG_ALLOW_SRC

- **GIVEN** a release build enables `DEBUG_ALLOW_SRC`
- **WHEN** build configuration is validated
- **THEN** the build fails
- **AND** no distributable release artifact is produced

### Requirement: AC-Disconnected Test Default

Firmware test commands and diagnostic output SHALL remain safe with AC terminals disconnected and SHALL require no AC source for acceptance.

#### Scenario: Default automated firmware suite runs

- **GIVEN** the normal test environment has no hardware opt-in
- **WHEN** tests execute
- **THEN** hardware actuation and physical serial access are skipped or simulated
- **AND** no test enables an AC-connected mode
