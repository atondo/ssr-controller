# Design: SSR Controller v1

## Context

The system controls room lights through a local USB serial path: a Tauri v2 desktop application sends NDJSON commands to an ESP32-C3, which drives an SSR-40 DA through an NPN transistor stage. Safety depends on default-off GPIO behavior and MCU-local pulse completion, not on continuous desktop availability.

## Goals

- Keep SSR output off during boot, reset, and normal initialization.
- Preserve a simple one-device, one-window operator workflow.
- Keep the serial UI responsive during reconnect attempts.
- Store only compact, useful local history and settings.
- Avoid cloud dependencies and recurring automation in v1.

## Non-Goals

- Dimming, phase control, or analog light output.
- Recurring schedules or cron.
- Multiple devices or simultaneous pulse queues.
- AC bench testing or automated mains-control validation.

## Architecture Decisions

### 1B: Desktop UI Stack

Use React and TypeScript under Tauri v2. Style the application with Tailwind CSS and install a minimal shadcn/ui set: `Button`, `Card`, `Badge`, `Select`, `Switch`, `Table`, and `Dialog`. Use `lucide-react` for icons. Do not add broader component-library abstractions in v1.

The main view exposes connection state, SSR state, watchdog selection, and one single-pulse form. A dialog handles destructive or potentially surprising actions when needed. A table shows recent local events.

### 2B: Watchdog and Fail-Safe Policy

Default `watchdog_ms` to `0`, preserving the selected SSR state for room lights. Support `WATCHDOG` values from `0` through `60000 ms`; `0` disables the host watchdog. The optional UI selector offers `Off`, `5 s`, `15 s`, and `30 s`.

Firmware writes `GPIO4` `LOW` before `pinMode(GPIO4, OUTPUT)`. This keeps the active-HIGH SSR control safely low during boot and reset. A `PULSE` is timed on the ESP32-C3, so the MCU shuts the output off at expiry even when the USB host disconnects.

### 3A: Automatic Reconnect

Run serial connection and reconnect work off the UI thread. Discover and rank ports in this order:

1. The persisted `last_connected_port` if present and available.
2. The persisted `serial_number` match when available.
3. USB devices with VID `0x303a`, especially PID `0x1001`.
4. Other serial ports only as an explicit user choice or low-priority fallback.

After connection loss, retry with delays of `1 s`, then `2 s`, then `5 s`; continue at `5 s` until connected or manually disconnected. Manual disconnect cancels the active connection, disables auto-reconnect, and leaves the port free for `pio run -t upload` or a serial monitor. A later user-initiated connect reenables auto-reconnect.

Open the serial port at 115200 baud without toggling DTR or RTS. On reconnect, send only `STATUS` for initial state synchronization. Do not send `SET`, `PULSE`, or `WATCHDOG` implicitly.

Persist and emit only `DISCONNECT` and `RECONNECT` transitions. Individual retry attempts are never SQLite events.

### 4A: Single Instance and Port Ownership

Register `tauri-plugin-single-instance` first in the Tauri v2 builder chain. A second launch must restore and focus the existing window and exit.

Serial open errors distinguish a busy port, including `/dev/ttyACM0` owned by a terminal uploader or monitor, from Linux permission denial. Return an actionable Tauri error and display it in the UI. Busy errors should suggest closing the process using the port; permission errors should identify missing device access without echoing sensitive system details.

### 5A: Timers

Support one timed pulse through `PULSE` with `1..600000 ms`. The firmware owns the timer and permits only one active pulse. v1 has no repeating schedules, cron service, or background desktop timer.

### 6A: SQLite

Use `rusqlite` with the `bundled` feature. Initialize the database on backend startup and retain a minimal schema.

```sql
CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts_utc TEXT NOT NULL,
    source TEXT NOT NULL,
    action TEXT NOT NULL,
    state INTEGER,
    pulse_ms INTEGER,
    watchdog_ms INTEGER,
    fault TEXT,
    raw_json TEXT
);

CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
```

Persist `last_connected_port`, the discovered `serial_number` when available, and `watchdog_preference`. User commands, firmware faults, and `DISCONNECT`/`RECONNECT` transitions produce events. Reconnect attempts alone do not.

## Hardware and Wiring Summary

- MCU: ESP32-C3 Super Mini, native USB-CDC, normally observed as `/dev/ttyACM0` with VID `0x303a` and PID `0x1001`.
- SSR control: `GPIO4`, active HIGH.
- Driver: `GPIO4` through `1 kOhm` to a `2N2222` or `BC547` base; `10 kOhm` pull-down from base control line to ground; emitter to ground; collector to SSR `4 (-)`.
- SSR supply: `5 V` to SSR `3 (+)`.
- Status: built-in active-low `GPIO8` LED mirrors meaningful status only and is never connected to the SSR driver.
- Avoid `GPIO2`, `GPIO8`, and `GPIO9` as SSR controls because they are strapping-related, and avoid `GPIO20`/`GPIO21` because they are UART0 pins.
- Reference the complete layout and warnings in `docs/architecture-wiring.excalidraw`.

## NDJSON Serial Contract

Serial transport is 115200 baud, UTF-8 JSON objects, and one `\n`-terminated record per line. A native USB-CDC host must not rely on DTR/RTS changes. Firmware parsing and writes are non-blocking, and `Serial.setTxTimeoutMs(0)` prevents a disconnected USB host from blocking firmware control.

Host to MCU commands:

```json
{"cmd":"PING"}
{"cmd":"STATUS"}
{"cmd":"SET","state":1}
{"cmd":"PULSE","ms":15000}
{"cmd":"WATCHDOG","ms":0}
```

`SET.state` is `0` or `1`; `PULSE.ms` is `1..600000`; `WATCHDOG.ms` is `0..60000`.

MCU to host responses:

```json
{"ok":true,"ssr":0,"pulse_active":false,"watchdog_ms":0,"uptime_ms":1234,"fault":""}
```

Responses include `ok`, `ssr`, `pulse_active`, `watchdog_ms`, `uptime_ms`, and `fault`; invalid commands additionally include an `error`. Firmware rejects invalid fields and keeps the current safe state.

## Firmware Timing

Use unsigned subtraction for elapsed-time checks, such as `now - deadline_start >= duration`, so `millis()` wraparound does not prematurely or indefinitely delay expiry. Poll the serial input in the main loop; cap buffered line length and discard malformed or oversized records without blocking SSR timing.

## Tauri IPC

Expose focused commands from Rust to the frontend:

- `list_ports()` -> discovered ports and identity hints.
- `connect_port(port: Option<String>)` -> start a user-enabled connection attempt.
- `disconnect_port()` -> close the port and pause auto-reconnect.
- `get_status()` -> last known controller state or a fresh status request when connected.
- `set_state(state: bool)` -> send `SET` and return the resulting status.
- `start_pulse(ms: u32)` -> send one bounded `PULSE`.
- `set_watchdog(ms: u32)` -> send `WATCHDOG` and persist the valid preference.
- `list_events(limit: u32)` -> recent local events.

Emit backend events without requiring frontend polling for normal state changes:

- `controller-status` with the latest parsed status.
- `connection-state` with connected, reconnecting, manually disconnected, and error details.
- `controller-fault` with decoded fault information.

Validate ranges at both the Tauri IPC and firmware boundaries. Never allow a UI-only duration check to become a safety boundary.

## Reconnect State Machine

- `Disconnected` -> user connects -> `Connecting`.
- `Connecting` success -> `Connected`; failure -> `Backoff(1s)` unless manually disconnected.
- `Connected` transport failure -> record one `DISCONNECT`; -> `Backoff(1s)`.
- `Backoff(1s)` failure -> `Backoff(2s)` -> failure -> `Backoff(5s)` -> failure -> remain at `Backoff(5s)`.
- Any retry success -> `Connected`; send only `STATUS`; record one `RECONNECT`.
- User `disconnect` from any state -> `ManuallyDisconnected`; cancel retry; do not reconnect automatically.
- User connect from `ManuallyDisconnected` -> `Connecting` and restore automatic retry after this explicit action.

Only transition changes, never every retry tick, drive visible connection state or persisted transition events.

## Error Handling

- Invalid firmware commands return `ok: false` plus a concise `error`; desktop state remains authoritative from the last valid status.
- Malformed, incomplete, or oversized lines are discarded without affecting the main control loop.
- USB write or read failures disconnect and enter reconnect state unless the user initiated the close.
- Busy serial ports produce an actionable error naming the requested port and possible external ownership.
- Permission-denied errors state that the OS denied device access and recommend checking serial-device group permissions.
- SQLite write failures are reported to the UI without preventing safe firmware operation or closing an otherwise valid serial connection.
- Out-of-range IPC values are rejected before serial transmission and logged as failed commands when appropriate.

## Risks and Mitigations

| Risk | Mitigation |
| --- | --- |
| SSR energizes during MCU boot/reset | `GPIO4` pull-down and `LOW` before `OUTPUT`. |
| Host crash blocks pulse shutdown | Pulse timer runs exclusively on the ESP32-C3. |
| Native USB writes stall firmware | `Serial.setTxTimeoutMs(0)` and non-blocking line processing. |
| `millis()` rollover breaks expiry | Use overflow-safe unsigned elapsed-time checks. |
| Serial monitor blocks upload | Manual disconnect cancels reconnect and releases the port. |
| Aggressive reconnect hides status or consumes UI | Worker task with `1 s -> 2 s -> 5 s` backoff. |
| Second app instance competes for port | Register single-instance plugin first and focus existing window. |
| LED load ghosts from snubber leakage | Document and evaluate bleeder or X2 mitigation before mains use. |
| SQLite corruption or write failure affects relay safety | Keep firmware timing independent and surface storage failure separately. |
| Conflicting state after reconnect | Query only `STATUS`; never replay stale output commands. |
