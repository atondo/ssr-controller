# Desktop Controller Specification

## ADDED Requirements

### Requirement: One MASTER Desktop Session

The desktop SHALL communicate with one provisioned MASTER role through the local serial boundary for each active motel mesh session.

#### Scenario: MASTER connects

- **GIVEN** a serial device identifies as an authenticated MASTER for the selected motel
- **WHEN** the backend opens it
- **THEN** the UI enables room and topology operations for that mesh
- **AND** it does not apply stale local state commands during connection

#### Scenario: NODE is connected to the desktop port

- **GIVEN** a serial device identifies as role `NODE`
- **WHEN** the desktop attempts a MASTER session
- **THEN** the backend rejects the role mismatch
- **AND** no provisioning or room command is sent

### Requirement: Nine-Step Sequential Provisioning

The desktop SHALL provision nine NODE identities one at a time and SHALL require authenticated verification before advancing.

#### Scenario: Nine provisioning steps succeed

- **GIVEN** one MASTER and zero active NODEs
- **WHEN** the operator completes steps 1 through 9 with distinct valid devices
- **THEN** each step verifies identity, role, fixed channel, app credential, BEACON, and ACK
- **AND** the resulting inventory contains exactly nine active NODEs

#### Scenario: Step fails

- **GIVEN** provisioning is at step 4 and authentication or response verification fails
- **WHEN** the desktop handles the failure
- **THEN** step 5 cannot start automatically
- **AND** step 4 remains actionable with a precise failure reason

### Requirement: Exact Room State Labels

The UI and IPC DTOs SHALL expose `desired_state` and `last_known_state` as the authoritative room state fields.

#### Scenario: Room appears in the UI

- **GIVEN** a room record exists
- **WHEN** the UI renders it
- **THEN** it labels the two state values with their exact field names or unambiguous equivalents explicitly mapped to them
- **AND** no `requested_state`, `actual_state`, `rs`, or similarly named alias is exposed

#### Scenario: Reconciliation is needed

- **GIVEN** `desired_state` differs from authenticated `last_known_state`
- **WHEN** the room view updates
- **THEN** the UI shows `RECONCILE_REQUIRED`
- **AND** requires an explicit operator action before sending a new command

### Requirement: Authenticated Command Correlation

The backend SHALL return and display a stable `msg_id` for an accepted command and SHALL correlate ACK, timeout, and event results by `device_id`.

#### Scenario: Command receives ACK

- **GIVEN** an accepted command has `msg_id` and destination `device_id`
- **WHEN** the matching ACK arrives
- **THEN** the UI updates that command to `ACKNOWLEDGED` or `FAILED`
- **AND** refreshes only the affected room's authenticated known state

#### Scenario: Alternate route delivers command

- **GIVEN** the preferred route fails and an alternate route later delivers the command
- **WHEN** the ACK arrives
- **THEN** it is accepted under the original `msg_id`
- **AND** the UI shows route retry without treating delivery as a second operator command

### Requirement: RF Quality Classification

The UI SHALL classify received RF signal strength as `good` when greater than -75 dBm, `warning` from -75 through -85 dBm, and `critical` below -85 dBm.

#### Scenario: RF signal crosses UI thresholds

- **GIVEN** authenticated topology reports signal strength for a provisioned NODE
- **WHEN** the UI renders route quality
- **THEN** > -75 dBm is `good`, -75..-85 dBm is `warning`, and < -85 dBm is `critical`
- **AND** the UI associates the classification only with authenticated observations

### Requirement: Safe Command Bounds

The backend SHALL validate roles, destination, state, pulse, and watchdog bounds before serial transmission.

#### Scenario: Invalid pulse duration is submitted

- **GIVEN** pulse duration is outside 1..600000 ms
- **WHEN** IPC validation runs
- **THEN** no serial `CMD` is sent
- **AND** the UI receives a deterministic range error

#### Scenario: Inactive device receives command

- **GIVEN** a `device_id` is not provisioned active in the selected mesh
- **WHEN** a room command is submitted
- **THEN** the backend rejects it
- **AND** no desired-state mutation occurs

### Requirement: Strict Tauri ACL

The application SHALL grant only explicit commands and events required by the main window and SHALL deny wildcard or unrelated privileges.

#### Scenario: Capability is audited

- **GIVEN** the Tauri capability files are parsed in a test
- **WHEN** permissions and scopes are checked
- **THEN** no wildcard command, shell, filesystem, broad serial, or unrestricted event permission exists
- **AND** every allowed mesh action maps to one named application command or event

#### Scenario: Secondary or injected window requests mesh control

- **GIVEN** a window lacks the main-window motel capability
- **WHEN** it invokes a mesh command
- **THEN** Tauri rejects access before backend execution

### Requirement: PTY Testing Is Explicitly Opt-In

PTY tests SHALL require an explicit test flag and SHALL never bind a physical serial port by default.

#### Scenario: Normal CI runs without PTY opt-in

- **GIVEN** the PTY environment flag is absent
- **WHEN** desktop tests run
- **THEN** PTY and hardware serial cases are skipped
- **AND** all unit and simulator tests remain deterministic

#### Scenario: PTY opt-in is enabled

- **GIVEN** a test-only flag is set and a generated PTY path is supplied
- **WHEN** E2E transport begins
- **THEN** the backend uses only that path
- **AND** verifies provision, ACK, correlation, and reconciliation behavior without AC

### Requirement: Physical Hardware Testing Is Separately Opt-In

Physical serial and relay-adjacent verification SHALL require a distinct explicit opt-in and AC-disconnected preflight.

#### Scenario: Hardware opt-in is absent

- **GIVEN** normal development or CI starts
- **WHEN** test discovery runs
- **THEN** physical serial discovery, flashing, and relay controls are not executed
- **AND** UI command controls cannot silently start physical verification

#### Scenario: Qualified hardware test is enabled

- **GIVEN** a qualified operator enables the separate hardware opt-in and confirms AC is disconnected
- **WHEN** the bounded E2E scenario runs
- **THEN** it verifies safe GPIO LOW, authenticated BEACON/ACK, PULSE expiry, WATCHDOG shutdown, and route status
- **AND** the run refuses or skips if the AC-disconnected preflight is not confirmed

### Requirement: Simultaneous-Boot Online and Resync Acceptance

The desktop SHALL show 100% of nine simultaneously booted provisioned NODEs online and resync SQLite observations within 15 seconds.

#### Scenario: Nine devices restart at once

- **GIVEN** one MASTER and nine active NODEs restart simultaneously
- **WHEN** authenticated BEACON/ACK exchange resumes
- **THEN** all nine NODEs become online
- **AND** topology and observed state are persisted and reconciled in SQLite within 15 seconds
- **AND** no stale control command is replayed

### Requirement: Ten-Board RF Acceptance

An AC-disconnected hardware campaign SHALL use 10 boards, 3-4 hops, and 50 commands. PDR SHALL be at least 98% after retries, with end-to-end p95 below 150 ms for one hop and below 500 ms for 3-4 hops.

#### Scenario: Multi-hop reliability and latency meet target

- **GIVEN** 1 MASTER and 9 NODE boards use the provisioned fixed channel with AC disconnected
- **WHEN** 50 commands run across 3-4-hop routes with bounded retries
- **THEN** post-retry PDR is at least 98%
- **AND** measured E2E p95 is below 150 ms at one hop and below 500 ms at 3-4 hops

### Requirement: Bounded Multi-Room Aggregation

The desktop SHALL model each active 10-device shard independently while supporting aggregation views for 30-50 rooms.

#### Scenario: Four or more shards are configured

- **GIVEN** a site maps 30-50 rooms across independent MASTER domains
- **WHEN** the operator views aggregate rooms
- **THEN** each command remains scoped to the room's MASTER, motel credential, and device identity
- **AND** no command crosses shard trust domains or expands one mesh to more than nine NODEs
