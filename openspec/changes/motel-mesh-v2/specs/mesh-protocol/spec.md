# Mesh Protocol Specification

## ADDED Requirements

### Requirement: Fixed Provisioned Channel

One mesh SHALL use one fixed radio channel provisioned into MASTER and all nine NODEs.

#### Scenario: Devices share provisioned channel

- **GIVEN** one MASTER and NODEs 1 through 9 hold the same motel identity and fixed channel
- **WHEN** they activate
- **THEN** authenticated BEACON exchange begins on that channel
- **AND** no runtime scan or automatic hop occurs

#### Scenario: Device uses another channel

- **GIVEN** a provisioned device uses a different fixed channel from the active mesh
- **WHEN** the mesh runs
- **THEN** that device is not considered reachable
- **AND** the desktop does not silently change the mesh channel to discover it

### Requirement: Three Mesh Message Types

The protocol SHALL use only `BEACON`, `CMD`, and `ACK` as `msg_type` values.

#### Scenario: Valid message type is received

- **GIVEN** an authenticated envelope has `msg_type` equal to `BEACON`, `CMD`, or `ACK`
- **WHEN** field validation runs
- **THEN** the receiver dispatches the matching handler
- **AND** retains `msg_id`, `src_id`, `dst_id`, and `ttl` semantics

#### Scenario: Control operation appears as message type

- **GIVEN** `msg_type` equals `SET`, `PULSE`, or `WATCHDOG`
- **WHEN** the envelope is validated
- **THEN** the receiver rejects it as unknown
- **AND** no operation executes or forwards

### Requirement: Required Correlation and Hop Fields

Every envelope SHALL contain `version`, `type`, `msg_id`, `src_id`, `dst_id`, `boot_id`, `ttl`, `payload`, and the authentication tag. The signed immutable fields SHALL be `version/type/src_id/dst_id/boot_id/msg_id/payload`; `ttl` and `hops` SHALL be explicitly excluded.

For decode compatibility, firmware accepts exactly one of `type` or `msg_type` as the message-type field and canonicalizes either input to `type` for authentication. Firmware and current serializers continue emitting `type` to preserve compatibility with deployed nodes and the Rust serial parser. The `MASTER` `SET_INTERVAL` control remains valid for `2000..60000` ms for current UI compatibility; the default is `5000` ms, offline detection uses at least `20000` ms or four configured intervals, whichever is larger, and `0..1500` ms beacon jitter is applied.

#### Scenario: Required field is absent

- **GIVEN** an otherwise parseable envelope omits one required field
- **WHEN** validation runs
- **THEN** the envelope is rejected
- **AND** it is not forwarded or acknowledged as accepted

### Requirement: Bounded Time To Live

Protocol receivers and forwarders SHALL cap `ttl` at 4-5 configured hops and SHALL never forward an envelope with `ttl` of zero.

#### Scenario: TTL reaches the destination

- **GIVEN** an authenticated `CMD` reaches its destination with valid `ttl`
- **WHEN** destination dispatch runs
- **THEN** the command may be processed once
- **AND** the route may emit an ACK with a new bounded lifetime

#### Scenario: TTL expires before destination

- **GIVEN** an authenticated envelope arrives at an intermediate node with `ttl` equal to zero
- **WHEN** the node is not the destination
- **THEN** the node drops it
- **AND** no further transmission is created from that envelope

### Requirement: Application Authentication Per Motel

The protocol SHALL authenticate every accepted envelope with native mbedTLS HMAC-SHA256 using the motel 32-byte `network_key` from NVS and a transmitted 8-byte truncated tag. The immutable signature input SHALL be `version/type/src_id/dst_id/boot_id/msg_id/payload`; `ttl` and `hops` are explicitly excluded.

#### Scenario: Wrong motel sends a validly shaped envelope

- **GIVEN** an envelope is addressed to NODE 3 but authenticates for a different motel
- **WHEN** NODE 3 verifies it
- **THEN** it rejects the envelope
- **AND** emits no command ACK

#### Scenario: Authentication binds routing metadata

- **GIVEN** an attacker changes `src_id`, `dst_id`, `boot_id`, `msg_id`, or operation payload after transmission
- **WHEN** verification runs at the receiver
- **THEN** authentication fails
- **AND** the modified record cannot execute
- **AND** changes to `ttl` or `hops` fail only independent bounds and forwarding checks because those fields are unsigned

### Requirement: Duplicate Suppression

Receivers and forwarders SHALL reject replay using a random per-boot `boot_id`, monotonic `msg_id`, and a 64-entry LRU keyed by `(src_id, boot_id, msg_id)`.

#### Scenario: CMD reaches a NODE through two routes

- **GIVEN** the same authenticated `CMD` arrives twice with identical `(src_id, boot_id, msg_id)`
- **WHEN** both frames are decoded
- **THEN** the operation executes at most once
- **AND** ACK correlation does not create two accepted command outcomes

#### Scenario: Replayed key from an old boot arrives

- **GIVEN** the same `src_id` and `msg_id` arrive with a different `boot_id`
- **WHEN** authentication and anti-replay validation run
- **THEN** the receiver treats the key as distinct only when the random `boot_id` and monotonic sequence are valid
- **AND** reuse of an exact cached tuple is rejected

### Requirement: Alternate Route on Preferred Route Failure

The mesh SHALL try an authenticated alternate neighbor within the remaining hop budget when a preferred route fails.

#### Scenario: Direct route to NODE 7 fails

- **GIVEN** authenticated topology identifies a preferred route and an alternate route to NODE 7
- **WHEN** forwarding through the preferred route fails
- **THEN** the sender marks that route degraded and attempts the bounded alternate
- **AND** the `msg_id` remains correlated to the same command attempt

#### Scenario: No alternate route remains

- **GIVEN** the preferred route fails and no valid route remains before TTL exhaustion
- **WHEN** the timeout is reached
- **THEN** command state becomes `FAILED` or `TIMEOUT`
- **AND** reconnection does not replay the command automatically

### Requirement: ACK Semantics

An `ACK` SHALL identify the original `msg_id`, report acceptance and execution result, and include authenticated last-known state when available.

#### Scenario: NODE completes a SET

- **GIVEN** NODE 2 receives and executes an authenticated `SET`
- **WHEN** it creates an ACK
- **THEN** the ACK identifies the command `msg_id` and NODE 2 `src_id`
- **AND** it reports accepted execution and observed SSR state

#### Scenario: Command is rejected

- **GIVEN** a validly authenticated command violates an operation range
- **WHEN** NODE validation rejects it
- **THEN** the ACK reports a failed outcome
- **AND** the relay and active timers are not changed by that command

### Requirement: Bounded MASTER Retry Schedule

The MASTER SHALL use a 300 ms base ACK timeout scaled by hops, allow at most 3 retries, and apply exponential backoff of 300/600/1200 ms with ±20% jitter. Repeaters SHALL wait a random 5-25 ms and forward each unique authenticated frame at most once.

#### Scenario: Multi-hop command exhausts retries

- **GIVEN** a command has an estimated multi-hop route and no ACK arrives
- **WHEN** all three retries exhaust their hop-scaled timeout and jittered backoff schedule
- **THEN** the MASTER emits one terminal `TIMEOUT` lifecycle
- **AND** no fourth retry occurs

#### Scenario: Two repeaters receive one frame

- **GIVEN** two repeaters receive the same authenticated unique frame
- **WHEN** each starts a randomized 5-25 ms forwarding delay
- **THEN** each may forward the frame once at most
- **AND** duplicate suppression prevents another command effect

### Requirement: BEACON Cadence and Offline Detection

NODEs SHALL emit authenticated BEACONs every 5 seconds plus 0..1500 ms jitter. MASTER SHALL classify a NODE offline after more than 20 seconds without authenticated BEACON or ACK traffic.

#### Scenario: NODE remains online around cadence boundary

- **GIVEN** a NODE sends jittered authenticated BEACONs within the 5-6.5 second window
- **WHEN** MASTER receives one before the 20-second threshold
- **THEN** the NODE remains online
- **AND** its route and state observation stay usable

#### Scenario: NODE misses authenticated traffic

- **GIVEN** no authenticated BEACON or ACK arrives for more than 20 seconds
- **WHEN** the offline check runs
- **THEN** MASTER marks the NODE offline
- **AND** unauthenticated traffic cannot refresh that status

### Requirement: BEACON Reachability and State

An authenticated `BEACON` SHALL advertise provisioned role, reachability, and current NODE-observed state without acting as a command.

#### Scenario: NODE returns after isolation

- **GIVEN** NODE 4 regains RF contact after route loss
- **WHEN** it emits or relays an authenticated BEACON
- **THEN** the MASTER learns a valid neighbor and last-known NODE state
- **AND** no stale desired command is replayed

### Requirement: Nine-NODE Sequential Provisioning Envelope

A provisioning run SHALL verify and activate one NODE at a time until all nine NODE identities are processed.

#### Scenario: Nine NODEs are provisioned in order

- **GIVEN** one authenticated MASTER begins provisioning with no active NODEs
- **WHEN** NODE 1 through NODE 9 each complete authenticated identity and BEACON/ACK verification
- **THEN** each NODE becomes active only after the prior step succeeds
- **AND** the completed mesh contains one MASTER and nine distinct NODE device IDs

#### Scenario: NODE 6 verification fails

- **GIVEN** NODE 1 through NODE 5 are active and NODE 6 fails verification
- **WHEN** provisioning handles the failure
- **THEN** NODE 6 remains inactive and NODE 7 is not started automatically
- **AND** the operator receives a step-specific failure and restart action
