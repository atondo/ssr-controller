# Implementation Tasks: SSR Controller v1

## Firmware

- [ ] Scaffold `firmware/esp32/` with PlatformIO Arduino configuration for ESP32-C3, DIO flash mode, USB-CDC-on-boot, 115200 monitor, and ArduinoJson v7.
- [ ] Add the `GPIO4` safe boot sequence: write `LOW` before selecting `OUTPUT`.
- [ ] Configure `GPIO8` as a status-only mirror LED and keep it out of the SSR control path.
- [ ] Add `Serial.setTxTimeoutMs(0)` and a bounded, non-blocking `\n`-terminated NDJSON input parser.
- [ ] Implement response serialization with `ok`, `ssr`, `pulse_active`, `watchdog_ms`, `uptime_ms`, `fault`, and optional `error`.
- [ ] Implement `PING` and `STATUS` handlers without side effects on relay state.
- [ ] Implement validated `SET` (`0|1`) and single `PULSE` (`1..600000 ms`) handling.
- [ ] Implement `WATCHDOG` (`0..60000 ms`) with default `0` and safe-off behavior on expiry.
- [ ] Use unsigned, overflow-safe elapsed-time checks for all `millis()` timers.
- [ ] Ensure active pulse expiry sets the SSR `LOW` after USB disconnect and prevents overlapping pulses.
- [ ] Add focused unit or host-side protocol/timing checks where supported by the firmware toolchain.

## Rust Backend / SQLite

- [ ] Scaffold the Tauri v2 Rust backend and register `tauri-plugin-single-instance` first in the builder chain.
- [ ] Restore and focus the existing window when a second application launch occurs.
- [ ] Add serial discovery that ranks persisted port or serial number, then VID `0x303a` and PID `0x1001`.
- [ ] Open serial devices at 115200 baud without DTR or RTS toggles.
- [ ] Implement the non-blocking connection worker and reconnect state machine with `1 s -> 2 s -> 5 s` backoff.
- [ ] Implement manual disconnect cancellation and automatic reconnect pause.
- [ ] On successful reconnect, send only `STATUS`; do not replay control commands.
- [ ] Add actionable busy-port and permission-denied errors for `/dev/ttyACM0` ownership and access failures.
- [ ] Add Tauri commands for port listing, connect/disconnect, status, state, pulse, watchdog, and event listing.
- [ ] Emit frontend events for controller status, connection state, and firmware faults.
- [ ] Add `rusqlite` with the `bundled` feature and idempotent database initialization.
- [ ] Create the `events` table with `id`, `ts_utc`, `source`, `action`, `state`, `pulse_ms`, `watchdog_ms`, `fault`, and `raw_json`.
- [ ] Create the `settings` table with primary key `key` and non-null `value`.
- [ ] Log user commands, command failures with available context, firmware faults, and only `DISCONNECT`/`RECONNECT` transition events.
- [ ] Persist `last_connected_port`, available `serial_number`, and `watchdog_preference`; do not log retry attempts.
- [ ] Add Rust tests for reconnect backoff/state transitions, command bounds, event filtering, and setting persistence.

## Frontend UI

- [ ] Scaffold React, TypeScript, Vite, and Tailwind CSS in the Tauri application.
- [ ] Add only the required shadcn/ui components: `Button`, `Card`, `Badge`, `Select`, `Switch`, `Table`, and `Dialog`.
- [ ] Add `lucide-react` icons for compact status and action controls.
- [ ] Add port selection, connect, and manual disconnect controls with clear connection state.
- [ ] Show SSR state, pulse-active state, watchdog interval, uptime, and firmware fault.
- [ ] Add direct safe state control and an optional watchdog selector with `Off`, `5 s`, `15 s`, and `30 s`.
- [ ] Add one pulse form constrained to `1..600000 ms` and disable it while a pulse is active.
- [ ] Display recent events from SQLite in the event table.
- [ ] Render actionable busy-port and permission-denied messages.
- [ ] Subscribe to Tauri status, connection, and fault events without polling as the primary update path.
- [ ] Add frontend unit/type tests for UI mappings and duration bounds where the scaffold supports them.

## Docs / Safety

- [ ] Add or update `docs/architecture-wiring.excalidraw` with the ESP32-C3 Super Mini, `GPIO4`, `1 kOhm` NPN base resistor, `10 kOhm` pull-down, NPN, SSR-40 DA, `5 V`, ground, and `GPIO8` status LED.
- [ ] Document native USB-CDC, 115200-baud NDJSON, supported commands, response fields, and reconnect behavior.
- [ ] Mark restricted SSR pins `GPIO2`, `GPIO8`, `GPIO9`, `GPIO20`, and `GPIO21`.
- [ ] Document the USB-only bench-test order with AC terminals disconnected and state that dimming is unsupported.
- [ ] Document optional `100 kOhm / 2 W` bleeder or `0.1 uF / 275 V AC` X2 capacitor mitigation for LED ghosting, subject to qualified review.
- [ ] Require qualified personnel for AC wiring and compliance validation.

## Verification

- [ ] Run `pio run -d firmware/esp32` and retain real build output.
- [ ] Run `cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml` and retain real output.
- [ ] Run `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml` and retain real output.
- [ ] Run the configured frontend typecheck and `pnpm --dir apps/desktop build`; retain real output.
- [ ] Review all OpenSpec artifacts for consistency with 1B-6A decisions and prohibited v1 scope.
- [ ] Verify second launch focuses the existing window rather than opening a second instance.
- [ ] Verify manual disconnect releases `/dev/ttyACM0` for `pio run -t upload` and serial monitor access.
- [ ] Verify reconnect cadence and `STATUS`-only synchronization through a repeatable disconnect test.
- [ ] Verify pulse expiry while USB is disconnected and confirm `GPIO4` returns `LOW`.
- [ ] Verify `millis()`-wrap test logic or test harness coverage for pulse/watchdog timing.
- [ ] Verify a busy serial port and a permission-denied port produce distinct actionable errors.
- [ ] Confirm boot-safe `GPIO4 LOW` on reset before any AC load is ever connected.
- [ ] Perform USB-only bench checks with AC terminals disconnected: power, USB-CDC enumeration, `5 V` rail, safe-low reset, `PING`, `STATUS`, `SET`, pulse expiry, watchdog, LED, and safe disconnect.
- [ ] Record flash markings and verify ESP32-C3 flash configuration during upload.
