# Firmware Serial Specification

## ADDED Requirements

### Requirement: Safe SSR Output Initialization

The firmware SHALL drive `GPIO4` `LOW` before configuring it as `OUTPUT` on every boot and reset.

#### Scenario: Boot with USB connected and AC output disconnected

- **GIVEN** the ESP32-C3 starts or resets with the relay driver attached
- **WHEN** firmware initialization begins
- **THEN** firmware writes `GPIO4` `LOW` before calling `pinMode(GPIO4, OUTPUT)`
- **AND** the SSR control remains `LOW` until a valid command explicitly changes it

#### Scenario: Brownout or reset interrupts an active pulse

- **GIVEN** the SSR control was previously active
- **WHEN** the MCU resets
- **THEN** boot initialization returns `GPIO4` to the safe `LOW` state

### Requirement: Non-Blocking Native USB NDJSON Parser

The firmware SHALL parse newline-terminated JSON records without blocking the main control loop and SHALL cap the accepted line length.

#### Scenario: Complete command line arrives

- **GIVEN** native USB-CDC is available
- **WHEN** a complete `\n`-terminated JSON command is received
- **THEN** firmware parses and dispatches that command during the loop
- **AND** sends one newline-terminated JSON response

#### Scenario: Oversized or malformed line arrives

- **GIVEN** an input line is malformed, incomplete, or exceeds the configured buffer limit
- **WHEN** parsing cannot safely accept the record
- **THEN** firmware discards the record or returns a bounded error
- **AND** continues servicing pulse, watchdog, and GPIO safety logic

### Requirement: Native USB Write Timeout Is Zero

The firmware SHALL call `Serial.setTxTimeoutMs(0)` on native USB-CDC initialization.

#### Scenario: Host disconnects while firmware emits a response

- **GIVEN** firmware is writing a status response over native USB-CDC
- **WHEN** the host is disconnected
- **THEN** the USB write does not stall the main loop
- **AND** autonomous safety timers continue to run

### Requirement: Supported Serial Commands

The firmware SHALL support `PING`, `STATUS`, `SET`, `PULSE`, and `WATCHDOG` at 115200 baud using newline-terminated JSON.

#### Scenario: PING validates the controller

- **GIVEN** the firmware is running
- **WHEN** it receives `{"cmd":"PING"}`
- **THEN** it returns a valid status response with `ok: true`

#### Scenario: STATUS reports current state

- **GIVEN** the controller has a current state
- **WHEN** it receives `{"cmd":"STATUS"}`
- **THEN** it reports `ok`, `ssr`, `pulse_active`, `watchdog_ms`, `uptime_ms`, and `fault`

#### Scenario: SET changes output state

- **GIVEN** firmware receives `SET` with `state` equal to `0` or `1`
- **WHEN** no command validation error exists
- **THEN** firmware applies the requested state and reports the new state

#### Scenario: SET rejects invalid state

- **GIVEN** firmware receives `SET` with a state outside `0..1`
- **WHEN** validation runs
- **THEN** firmware returns `ok: false` and an `error`
- **AND** does not change the SSR state

#### Scenario: PULSE starts a bounded timer

- **GIVEN** firmware receives `PULSE` with `ms` in `1..600000`
- **WHEN** the bounds pass validation
- **THEN** firmware turns the SSR on, marks `pulse_active`, and records the pulse start time

#### Scenario: WATCHDOG configures the host timeout

- **GIVEN** firmware receives `WATCHDOG` with `ms` in `0..60000`
- **WHEN** the bounds pass validation
- **THEN** firmware applies the new watchdog interval and reports it in status

#### Scenario: Unknown command is rejected

- **GIVEN** firmware receives an unsupported `cmd`
- **WHEN** dispatch runs
- **THEN** firmware returns `ok: false` and an `error`
- **AND** retains safe current state and timers

### Requirement: Autonomous Pulse Shutdown

The firmware SHALL expire an active pulse on the ESP32-C3 without requiring USB or desktop activity.

#### Scenario: USB disconnects during pulse

- **GIVEN** a valid pulse is active
- **WHEN** the configured pulse duration expires after USB disconnects
- **THEN** firmware drives the SSR `LOW`
- **AND** clears `pulse_active`

#### Scenario: Second pulse arrives

- **GIVEN** one pulse is already active
- **WHEN** another `PULSE` command arrives
- **THEN** firmware rejects or safely avoids overlapping pulse timers

### Requirement: Overflow-Safe Millisecond Timing

Pulse and watchdog deadlines SHALL use unsigned elapsed-time arithmetic that remains correct across `millis()` wraparound.

#### Scenario: Millisecond counter wraps during a timer

- **GIVEN** a pulse or watchdog timer spans a `millis()` wraparound
- **WHEN** elapsed time is evaluated
- **THEN** timeout occurs after the configured duration
- **AND** does not trigger early or remain active indefinitely

### Requirement: Watchdog Defaults to Off

The firmware SHALL initialize `watchdog_ms` to `0` so selected state persists for room lights unless the host enables a bounded watchdog.

#### Scenario: Boot with no stored host policy

- **GIVEN** the ESP32-C3 boots
- **WHEN** status becomes available
- **THEN** `watchdog_ms` is `0`
- **AND** state does not change solely because the host is absent

#### Scenario: Enabled watchdog expires

- **GIVEN** `watchdog_ms` is greater than `0`
- **WHEN** no valid host activity arrives before the timeout
- **THEN** firmware drives the SSR `LOW` and reports the fault

### Requirement: Status LED Mirrors Controller Status

The firmware SHALL use `GPIO8` as a status-only LED and SHALL NOT route that pin to SSR control.

#### Scenario: SSR state changes

- **GIVEN** `GPIO8` controls the built-in active-low LED
- **WHEN** controller status changes through a valid command
- **THEN** the LED mirrors useful on/off or fault status
- **AND** SSR control remains exclusively on `GPIO4`
