# SSR Controller

SSR Controller is a local Tauri v2 desktop application for controlling room lights through an ESP32-C3 Super Mini and an SSR-40 DA solid-state relay. The application does not use cloud services.

See the complete wiring and architecture layout in [docs/architecture-wiring.excalidraw](docs/architecture-wiring.excalidraw).

Review [docs/deployment-hardware.md](docs/deployment-hardware.md) before installation, RF deployment, load selection, or maintenance.

## Architecture

- `firmware/esp32/`: PlatformIO Arduino firmware for the ESP32-C3. It parses newline-delimited JSON (NDJSON), controls `GPIO4`, owns pulse and watchdog timing, and reports controller status.
- `apps/desktop/src-tauri/`: Rust backend for serial discovery, reconnect state, Tauri commands/events, single-instance handling, and bundled SQLite storage.
- `apps/desktop/src/`: React and TypeScript control panel styled with Tailwind CSS and a minimal shadcn/ui component set.
- `docs/architecture-wiring.excalidraw`: Desktop, USB-CDC, ESP32-C3, NPN driver, SSR, and AC load architecture and wiring reference.

The desktop talks to the MCU over native USB-CDC at 115200 baud using `PING`, `STATUS`, `SET`, `PULSE`, and `WATCHDOG` records. The MCU remains responsible for ending timed pulses and watchdog shutdowns if USB or the desktop application fails.

## Setup

Requirements:

- Node.js and `pnpm`
- Rust and Cargo
- PlatformIO CLI
- Tauri Linux development libraries as required by the host distribution
- Serial-device group access for the current user

Install frontend dependencies:

```sh
pnpm --dir apps/desktop install
```

## Build and verify

```sh
pio run -d firmware/esp32
cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
pnpm --dir apps/desktop typecheck
pnpm --dir apps/desktop build
```

Run firmware upload only after manually disconnecting from the desktop controller so `/dev/ttyACM0` is released:

```sh
pio run -d firmware/esp32 -t upload
```

## Optional hardware E2E test

The hardware E2E test is marked `#[ignore]` and requires explicit opt-in. Keep every AC load terminal and mains conductor disconnected, and do not energize AC mains while running it.

```sh
SSR_TEST_PORT=/dev/ttyACM0 cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --test hardware_e2e -- --ignored --nocapture
```

## BENCH TEST WITHOUT AC

Keep every AC load terminal and every mains conductor disconnected during bench testing. Do not energize AC mains for the initial checks.

1. Inspect the low-voltage wiring against `docs/architecture-wiring.excalidraw`.
2. Confirm `GPIO4` is connected through the specified NPN driver and the `10 kOhm` pull-down is installed.
3. Connect USB only, then confirm the ESP32-C3 enumerates as native USB-CDC.
4. Measure and record the `5 V` rail.
5. Reset the board and confirm `GPIO4` remains `LOW` and the status LED does not enter an unexpected state.
6. Test `PING` and `STATUS` first.
7. Test direct `SET`, one bounded `PULSE`, pulse expiry, and `WATCHDOG` with the AC side disconnected.
8. Confirm the pulse returns `GPIO4` to `LOW` after USB disconnect.
9. Use manual disconnect in the desktop app and confirm a serial monitor or uploader can access the port.
10. Stop and inspect the circuit if any result differs from the documented safe state.

Qualified personnel must perform and review all AC wiring, enclosure, earthing, fusing, and compliance work. This project does not authorize energized bench testing.

## AC load notes

LED lamps may ghost or flicker because of SSR internal snubber leakage. Subject to qualified review, a `100 kOhm / 2 W` bleeder resistor or a `0.1 uF / 275 V AC` X2 capacitor across the lamp socket may reduce this effect.

Version 1 supports ON/OFF control and one timed pulse only. Dimming and recurring schedules are not supported.
