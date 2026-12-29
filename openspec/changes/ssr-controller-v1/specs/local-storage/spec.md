# Local Storage Specification

## ADDED Requirements

### Requirement: Bundled SQLite Initialization

The Rust backend SHALL initialize a local `rusqlite` database using the `bundled` feature and SHALL create required tables idempotently.

#### Scenario: Application starts with no database

- **GIVEN** the application data directory has no database
- **WHEN** backend initialization runs
- **THEN** it creates the database plus `events` and `settings` tables
- **AND** initialization does not contact a network service

#### Scenario: Application restarts

- **GIVEN** required tables already exist
- **WHEN** backend initialization runs again
- **THEN** it preserves existing rows and completes without duplicate-table failure

### Requirement: Events Table Stores Minimal History

The `events` table SHALL contain `id`, `ts_utc`, `source`, `action`, `state`, `pulse_ms`, `watchdog_ms`, `fault`, and `raw_json` with only contextually applicable values populated.

#### Scenario: User issues SET command

- **GIVEN** a user requests an SSR state change
- **WHEN** the backend records the command
- **THEN** it stores timestamp, source, action, requested state, and available raw response

#### Scenario: User issues PULSE command

- **GIVEN** a user starts a pulse
- **WHEN** the backend records the command
- **THEN** it stores the requested `pulse_ms` in the event

### Requirement: Settings Table Stores Key-Value Preferences

The `settings` table SHALL use `key` as the primary key and store a non-null text `value`.

#### Scenario: Preference is first saved

- **GIVEN** a setting key has no row
- **WHEN** the backend saves a value
- **THEN** it inserts the key and value

#### Scenario: Existing preference changes

- **GIVEN** a setting key already exists
- **WHEN** the backend saves a new value
- **THEN** it replaces the value without creating a duplicate key

### Requirement: Commands and Faults Are Logged

The backend SHALL log accepted user commands, rejected command outcomes when available, and firmware faults to `events`.

#### Scenario: Firmware reports fault

- **GIVEN** a parsed firmware response contains a non-empty `fault`
- **WHEN** the backend processes the response
- **THEN** it stores the fault in an event with the applicable state and raw JSON

#### Scenario: Command receives an invalid response

- **GIVEN** a command returns an `ok: false` response or local validation error
- **WHEN** the result is handled
- **THEN** the backend records an actionable event when sufficient command context exists

### Requirement: Only Connection Transitions Are Logged

SQLite SHALL record `DISCONNECT` and `RECONNECT` transitions, but SHALL NOT record every reconnect retry.

#### Scenario: Connected transport fails

- **GIVEN** the controller changes from connected to disconnected
- **WHEN** that transition occurs
- **THEN** the backend records exactly one `DISCONNECT` event
- **AND** later retry failures do not add connection events

#### Scenario: Automatic reconnect succeeds

- **GIVEN** the controller is disconnected or retrying
- **WHEN** serial transport reconnects successfully
- **THEN** the backend records exactly one `RECONNECT` event
- **AND** sends only `STATUS` for initial synchronization

#### Scenario: User manually disconnects

- **GIVEN** the controller is connected
- **WHEN** the user manually disconnects
- **THEN** the state transition may be recorded as `DISCONNECT`
- **AND** no synthetic retry events are recorded while paused

### Requirement: Port Identity Is Persisted

The backend SHALL persist `last_connected_port` and a discovered USB `serial_number` when available.

#### Scenario: Successful connection identifies device

- **GIVEN** serial discovery provides a port path and optional serial number
- **WHEN** the connection succeeds
- **THEN** the backend stores the port path
- **AND** stores the serial number when one is available

#### Scenario: Prior identity is used during discovery

- **GIVEN** persisted port identity exists
- **WHEN** the app restarts and discovers serial ports
- **THEN** the backend uses the stored identity to rank candidates before generic VID matches

### Requirement: Watchdog Preference Is Persisted

The backend SHALL persist `watchdog_preference` and default it to `0` until the user selects another supported value.

#### Scenario: Fresh installation starts

- **GIVEN** no watchdog preference exists
- **WHEN** settings are loaded
- **THEN** the effective preference is `0` or `Off`

#### Scenario: User changes watchdog preference

- **GIVEN** the user selects `Off`, `5 s`, `15 s`, or `30 s`
- **WHEN** the backend accepts the mapped value
- **THEN** it persists the corresponding millisecond value
- **AND** may restore that UI preference after restart without implicitly transmitting it on reconnect
