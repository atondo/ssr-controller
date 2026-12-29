# Change: SSR Controller v1

## Why

Room lights need a safe, local desktop controller that communicates over USB serial with an ESP32-C3 and controls an SSR without depending on cloud services. The first release must fail safely across firmware resets, USB disconnects, and application restarts while remaining usable by a single desktop process.

## What Changes

- Add ESP32-C3 firmware with a non-blocking NDJSON protocol for status, state control, one-shot pulses, and an optional watchdog.
- Add a Tauri v2 desktop application with a React/TypeScript frontend and a minimal Tailwind CSS + shadcn/ui control surface.
- Add resilient serial discovery, backoff reconnect, manual-disconnect suspension, and explicit serial-port errors.
- Add local SQLite storage for command/fault history, connection transitions, and persisted preferences.
- Enforce one application instance and restore/focus the existing window when a second launch occurs.

## Capabilities

### `firmware-serial`

Provide safe SSR output initialization, bounded NDJSON command handling, autonomous pulse timing, optional watchdog behavior, status reporting, and a mirrored status LED.

### `desktop-controller`

Provide the desktop command UI, serial-port lifecycle, Tauri IPC boundary, resilient reconnect behavior, single-instance handling, and clear operator feedback.

### `local-storage`

Provide bundled local SQLite initialization, compact event history, settings persistence, and transition-only connection logging.

## Impact

- `firmware/esp32/`: New PlatformIO Arduino firmware, serial parser, GPIO control, pulse/watchdog timing, and build configuration.
- `apps/desktop/`: New Tauri v2 backend, React/TypeScript frontend, serial management, SQLite integration, and single-instance registration.
- `docs/`: Wiring, protocol, and safety documentation, including the architecture/wiring Excalidraw artifact.
- Runtime persistence: A local SQLite database containing `events` and `settings`.
- User workflow: One window, one active USB controller, one timed pulse at a time, and optional host watchdog values.

## Out of Scope

- Phase-angle or other dimming control.
- Recurring schedules, cron jobs, or calendar automation in v1.
- Multiple simultaneous timed pulses.
- Cloud synchronization, accounts, or remote control.
- Energized AC mains bench testing.

## Safety Notes

- Follow `docs/architecture-wiring.excalidraw` for the ESP32-C3, NPN driver, and SSR-40 DA connections.
- Keep AC load terminals disconnected during bench testing. First verify USB-CDC, the `5 V` rail, safe GPIO state, and LED indication only.
- Drive `GPIO4` `LOW` before selecting `OUTPUT`, and use the NPN base resistor plus GPIO pull-down described in the wiring documentation.
- Treat `GPIO8` as a status indicator only; never wire it to the SSR control path.
- LED lamps may flicker or ghost from an SSR internal snubber. Evaluate a suitable `100 kOhm / 2 W` bleeder or `0.1 uF / 275 V AC` X2 capacitor in parallel with the lamp socket before mains use.
- A qualified person must perform any AC wiring or compliance review.
