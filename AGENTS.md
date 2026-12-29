# ssr-controller

Desktop controller (Tauri v2 + Rust + React/TS + local SQLite) communicating over USB Serial (NDJSON) with an ESP32-C3 Super Mini to switch an SSR-40 DA solid-state relay controlling room lights.

## Confirmed Hardware & Wiring
- MCU: ESP32-C3 Super Mini (16-pin, 8 per side; ceramic antenna `C3`; `40.0` MHz crystal; ~4 MB flash marked `FN4`/`FH4` — verify during upload).
- USB: Native USB-CDC over USB-C (no external UART bridge chip; Linux `/dev/ttyACM0`, typical VID:PID `303a:1001`).
- Rear-view pinout (USB-C at top):
  - Left side: `5V`, `G`, `3.3`, `4`, `3`, `2`, `1`, `0`
  - Right side: `5`, `6`, `7`, `8`, `9`, `10`, `20`, `21`
- SSR control pin: `GPIO4` (active HIGH; write `LOW` before `pinMode(..., OUTPUT)`).
- Driver stage (DC side, SSR terminals `3 (+)` / `4 (-)`): `5V` pin -> SSR `3 (+)`; `GPIO4` -> `1 kOhm` -> NPN (`2N2222` or `BC547`) base; `10 kOhm` pull-down from `GPIO4` to `G`; emitter -> `G`; collector -> SSR `4 (-)`.
- Built-in LED: `GPIO8` (strapping pin, typically active LOW; status mirror only, never wire to SSR).
- Restricted pins for SSR: `GPIO2`, `GPIO8`, `GPIO9` (`BOOT`/strapping), `GPIO20`/`GPIO21` (`UART0`).
- AC load: room lights (zero-cross ON/OFF and timed pulses only, not dimming). Note: LED bulbs can ghost or flicker from SSR internal snubber leakage; document optional bleeder resistor (`100 kOhm / 2 W`) or `X2` cap (`0.1 uF / 275 V AC`) in parallel with the lamp socket in `docs/`.

## Target Architecture
- `firmware/esp32/`: PlatformIO (`board = esp32-c3-devkitm-1`, `framework = arduino`, `board_build.flash_mode = dio`, `monitor_speed = 115200`, `monitor_dtr = 0`, `monitor_rts = 0`, `-D ARDUINO_USB_MODE=1 -D ARDUINO_USB_CDC_ON_BOOT=1`, `bblanchon/ArduinoJson @ ^7`).
- `apps/desktop/`: Tauri v2 + React + TypeScript + Vite (`pnpm`). Rust backend uses `serialport` (do not toggle DTR/RTS on open; prioritize VID `0x303a` / `ttyACM*`) and `rusqlite` (`bundled`) for local event logging.
- `docs/`: Excalidraw wiring/architecture diagram (`excalidraw-skill`), serial protocol contract, ADRs.
- `openspec/`: Spec-driven workflow (`spec-driven` schema); use `/openspec-propose` before implementation. (`Beads`/`bd` is not installed in this repo.)

## Serial Protocol (NDJSON, 115200 baud, `\n`-terminated)
- Host -> MCU: `PING`, `STATUS`, `SET` (`state: 0|1`), `PULSE` (`ms: 1..600000`), `WATCHDOG` (`ms: 0..60000`).
- MCU -> Host: JSON line with `ok`, `ssr` (`0|1`), `pulse_active`, `watchdog_ms`, `uptime_ms`, `fault`, optional `error`.
- Firmware requirements: non-blocking line reading, overflow-safe `millis()` checks, `Serial.setTxTimeoutMs(0)` on native CDC, and safe shutdown on pulse/watchdog timeout.

## Commands (once scaffolded)
- Firmware build/upload: `pio run -d firmware/esp32` | `pio run -d firmware/esp32 -t upload`
- Rust checks/tests: `cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml` | `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml`
- Desktop dev/build: `pnpm --dir apps/desktop tauri dev` | `pnpm --dir apps/desktop build`

## Safety & Verification
- Do not instruct energizing AC mains during bench testing; verify USB-CDC, `5V` rail, and LED indicator with AC terminals disconnected first.
- Require real `pio run`, `cargo check`/`cargo test`, and frontend typecheck/build output before marking any task complete.
