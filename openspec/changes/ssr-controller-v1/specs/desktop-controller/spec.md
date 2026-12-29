# Desktop Controller Specification

## ADDED Requirements

### Requirement: Single Tauri Application Instance

The desktop backend SHALL register `tauri-plugin-single-instance` first in the Tauri v2 builder chain.

#### Scenario: User launches a second instance

- **GIVEN** one SSR controller window is already running
- **WHEN** the user launches a second application instance
- **THEN** the existing window is restored and focused
- **AND** the second process exits without opening another serial connection

### Requirement: Minimal Tailwind and shadcn/ui Interface

The frontend SHALL use Tailwind CSS and a minimal shadcn/ui component set containing `Button`, `Card`, `Badge`, `Select`, `Switch`, `Table`, and `Dialog`, with `lucide-react` icons.

#### Scenario: Operator opens the main window

- **GIVEN** the desktop application starts successfully
- **WHEN** the main view renders
- **THEN** it presents connection, SSR, watchdog, one-shot pulse, and event-history controls
- **AND** it does not require a broader UI component framework

### Requirement: Port Discovery Honors Prior Identity and USB IDs

The desktop backend SHALL prioritize the last connected port or its `serial_number`, then devices with VID `0x303a` and PID `0x1001`.

#### Scenario: Previously connected ESP32-C3 is present

- **GIVEN** the last connected port and `serial_number` are persisted
- **WHEN** the backend discovers ports
- **THEN** it ranks that matching port or serial identity before other candidates

#### Scenario: No prior match exists

- **GIVEN** no persisted identity matches
- **WHEN** the backend discovers ports
- **THEN** it prioritizes a native USB-CDC device with VID `0x303a` and PID `0x1001`

### Requirement: Serial Open Does Not Toggle Modem Control Lines

The desktop backend SHALL open ports at 115200 baud without toggling DTR or RTS.

#### Scenario: ESP32-C3 connection opens

- **GIVEN** a discovered port is selected
- **WHEN** the backend opens it
- **THEN** DTR and RTS remain unchanged
- **AND** the firmware remains stable without a modem-control reset

### Requirement: Reconnect Uses Bounded Backoff

The desktop backend SHALL retry transport loss after `1 s`, then `2 s`, then `5 s`, and SHALL remain at `5 s` until connected or paused.

#### Scenario: ESP32-C3 becomes unavailable temporarily

- **GIVEN** an established serial connection is lost
- **WHEN** automatic reconnect begins
- **THEN** retries use delays of `1 s`, `2 s`, and then `5 s`
- **AND** retry processing does not block UI interaction

#### Scenario: Retry succeeds

- **GIVEN** the reconnect worker is in a backoff delay
- **WHEN** a matching port becomes available and opens
- **THEN** the backend marks the connection as connected
- **AND** sends only a `STATUS` query to synchronize state
- **AND** does not replay a stale `SET`, `PULSE`, or `WATCHDOG`

### Requirement: Manual Disconnect Pauses Auto-Reconnect

A user-requested disconnect SHALL release the serial port and cancel all automatic reconnect attempts.

#### Scenario: User frees port for upload

- **GIVEN** the serial port is connected or reconnecting
- **WHEN** the user selects manual disconnect
- **THEN** the backend closes the port and enters manually disconnected state
- **AND** no reconnect attempt occurs until the user explicitly connects again

#### Scenario: User reconnects after upload

- **GIVEN** the backend is manually disconnected
- **WHEN** the user explicitly selects connect
- **THEN** connection attempts resume with the defined backoff policy

### Requirement: Serial Ownership Errors Are Actionable

The backend SHALL map a busy `/dev/ttyACM0` or a permission-denied open failure to a clear Tauri error shown in the UI.

#### Scenario: External serial monitor owns port

- **GIVEN** a serial monitor or uploader owns `/dev/ttyACM0`
- **WHEN** the backend attempts to open it
- **THEN** the UI states that the port is busy and recommends closing the external process

#### Scenario: OS denies port access

- **GIVEN** the application user lacks permission to access `/dev/ttyACM0`
- **WHEN** the backend attempts to open it
- **THEN** the UI states that permission was denied
- **AND** recommends checking serial-device group permissions

### Requirement: Optional Watchdog Selector

The UI SHALL offer watchdog choices `Off`, `5 s`, `15 s`, and `30 s`, mapping to `0`, `5000`, `15000`, and `30000 ms`.

#### Scenario: User disables watchdog

- **GIVEN** the UI is connected
- **WHEN** the user selects `Off`
- **THEN** the backend sends `WATCHDOG` with `ms: 0`
- **AND** stores the preference

#### Scenario: User enables bounded watchdog

- **GIVEN** the UI is connected
- **WHEN** the user selects `5 s`, `15 s`, or `30 s`
- **THEN** the backend sends the matching allowed millisecond value
- **AND** updates the displayed controller status only after a valid response

### Requirement: Single Pulse UI

The UI SHALL accept one pulse duration in `1..600000 ms`, invoke one MCU pulse, and prevent overlapping pulse requests from this application.

#### Scenario: User starts valid pulse

- **GIVEN** the controller is connected and no pulse is active
- **WHEN** the user submits a duration within `1..600000 ms`
- **THEN** the backend sends one `PULSE` command
- **AND** the UI displays pulse-active status from firmware

#### Scenario: User submits invalid pulse duration

- **GIVEN** a duration is outside the supported range
- **WHEN** the user submits the pulse form
- **THEN** the UI blocks transmission and identifies the allowed range

#### Scenario: User requests pulse while active

- **GIVEN** firmware reports an active pulse
- **WHEN** the user attempts to start another pulse
- **THEN** the UI prevents a second start request
