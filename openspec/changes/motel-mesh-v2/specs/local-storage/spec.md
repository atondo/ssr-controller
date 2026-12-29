# Local Storage Specification

## ADDED Requirements

### Requirement: Rooms Use Exact State Fields

A room record SHALL contain `room_id`, `device_id`, `desired_state`, and `last_known_state`.

#### Scenario: Room is created during provisioning

- **GIVEN** a NODE identity is activated for one room
- **WHEN** local persistence completes
- **THEN** the room stores all four exact fields
- **AND** no `requested_state` or `actual_state` alias is created as an alternate authority

#### Scenario: Last known state is absent

- **GIVEN** a newly provisioned NODE has not produced authenticated state
- **WHEN** its room is stored
- **THEN** `last_known_state` is null or unknown according to the documented nullable representation
- **AND** the UI does not infer it from `desired_state`

### Requirement: Desired State Represents Operator Intent

The backend SHALL update `desired_state` only after accepting a valid operator command intent.

#### Scenario: Operator requests ON

- **GIVEN** an active NODE room is eligible for control
- **WHEN** the operator submits state ON
- **THEN** storage records `desired_state` ON and creates one command correlation record
- **AND** it does not claim `last_known_state` ON before authenticated feedback

#### Scenario: Command validation fails

- **GIVEN** an out-of-range or role-incompatible command is submitted
- **WHEN** backend validation fails
- **THEN** `desired_state` remains unchanged
- **AND** a rejected command event records the `device_id` when available

### Requirement: Last Known State Comes From Authentication

The backend SHALL update `last_known_state` only from authenticated NODE `BEACON` or `ACK` data.

#### Scenario: ACK reports completed OFF state

- **GIVEN** a valid ACK identifies NODE 8 and reports execution OFF
- **WHEN** storage applies the ACK
- **THEN** NODE 8's room `last_known_state` becomes OFF
- **AND** the update event includes the command `msg_id`

#### Scenario: Unauthenticated state report arrives

- **GIVEN** a serial or test input contains state but no authenticated acceptance proof
- **WHEN** storage processes it
- **THEN** `last_known_state` is unchanged
- **AND** the input is rejected or logged as an authentication failure

### Requirement: Events Correlate Device and Message

Every room or mesh command event SHALL contain `device_id`, and command-related events SHALL additionally contain the stable `msg_id` when assigned.

#### Scenario: User sends PULSE to room 3

- **GIVEN** room 3 maps to NODE 3
- **WHEN** the command is accepted for delivery
- **THEN** storage creates correlated events with `device_id` NODE 3 and the same `msg_id`
- **AND** later ACK or timeout updates reuse that correlation

### Requirement: Explicit Reconciliation After Reconnect

The backend SHALL compare `desired_state` and `last_known_state` after reconnect and SHALL not replay stale control commands automatically.

#### Scenario: State fields match after reconnect

- **GIVEN** an authenticated BEACON reports a state equal to stored `desired_state`
- **WHEN** reconciliation runs
- **THEN** room state is marked consistent
- **AND** no control command is sent

#### Scenario: State fields differ after reconnect

- **GIVEN** `desired_state` is ON and authenticated `last_known_state` is OFF
- **WHEN** reconciliation runs
- **THEN** room state is `RECONCILE_REQUIRED`
- **AND** no stale SET is sent until the user or an explicit policy creates a new command

### Requirement: Provisioned Device Inventory

Storage SHALL hold one record for the MASTER and up to nine distinct active NODE identities per mesh.

#### Scenario: Duplicate NODE identity is provisioned

- **GIVEN** a proposed `device_id` already identifies an active NODE
- **WHEN** provisioning attempts to store it again
- **THEN** storage rejects the duplicate activation
- **AND** the existing device record remains unchanged

#### Scenario: Ten NODEs are attempted

- **GIVEN** nine active NODE records already exist in one mesh
- **WHEN** a tenth NODE is submitted
- **THEN** activation is rejected by the per-mesh bound
- **AND** no command or route references it as active

### Requirement: Command Lifecycle Persistence

Each accepted command SHALL persist one lifecycle as `PENDING`, `ACKNOWLEDGED`, `TIMEOUT`, or `FAILED`.

#### Scenario: ACK terminalizes command

- **GIVEN** a command is `PENDING` with a stable `msg_id`
- **WHEN** a matching authenticated ACK arrives
- **THEN** it becomes `ACKNOWLEDGED` when accepted or `FAILED` when rejected
- **AND** duplicate ACKs do not create duplicate terminal transitions

#### Scenario: Retry delivery timeout expires

- **GIVEN** a pending command exhausts the bounded routing window
- **WHEN** timeout handling runs
- **THEN** it becomes `TIMEOUT`
- **AND** reconnect alone does not change it back to `PENDING`

### Requirement: Simultaneous-Boot SQLite Resynchronization

After nine NODEs boot simultaneously, local storage SHALL persist authenticated topology and state for 100% of online identities within 15 seconds.

#### Scenario: Nine NODEs boot together

- **GIVEN** nine provisioned NODEs start simultaneously with valid network credentials
- **WHEN** authenticated BEACON and ACK traffic is processed
- **THEN** all nine become online or retain a precise reachable state in SQLite
- **AND** observed-state reconciliation completes within 15 seconds
- **AND** stale desired commands are not replayed by reconnect synchronization
