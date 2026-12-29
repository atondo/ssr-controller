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

<!-- gitnexus:start -->
# GitNexus — Code Intelligence

This project is indexed by GitNexus as **ssr-controller** (517 symbols, 1076 relationships, 40 execution flows).

> Index stale? Run `node .gitnexus/run.cjs analyze --index-only` from the project root — it auto-selects an available runner. No `.gitnexus/run.cjs` yet? Bootstrap with `npx`, `bunx`, or `pnpm dlx` — e.g. `bunx gitnexus@latest analyze` (npm 11 npx crash; #1939).

## Always Do

- **MUST run impact before editing.** Use `impact({target: "symbolName", direction: "upstream"})` or `node .gitnexus/run.cjs impact "symbolName" --direction upstream --repo .`; report callers, processes, and risk. Never substitute grep for graph analysis.
- **MUST analyze graph changes before committing.** Use `detect_changes({scope: "all"})` (MCP) or `node .gitnexus/run.cjs detect-changes --scope all --repo .` (CLI fallback). `partial: true` or `truncated: true` is not a clean check — a zero means unseen, not unaffected; re-run it. For regression review: `detect_changes({scope: "compare", base_ref: "main"})` or `node .gitnexus/run.cjs detect-changes --scope compare --base-ref "main" --repo .`.
- MUST warn on HIGH/CRITICAL `risk` pre-edit; never use `riskSharedAxes` to waive a HIGH/CRITICAL `risk` warning. Compare File/symbol: MCP File omits axes; Graph-RAG expands File.
- **MUST treat `risk: UNKNOWN` as unresolved, not as low.** An empty caller set is not evidence the symbol is unused — it can also mean the callers are not resolvable by the index (plain-object property access, dynamic dispatch, cross-language calls). `impact` pairs `UNKNOWN` with a `riskNote` saying so. Confirm with a text search before treating the symbol as safe to change or delete; do not proceed on the strength of a zero.
- **MUST use `query({search_query: "concept"})` for concepts/flows, `context({name: "symbolName"})` for a named symbol, or `impact` for blast radius, on read-only callers, dependencies, imports, or execution flow.** Graph first; text search only for empty/`UNKNOWN`/literals.
- For security review, `explain({target: "fileOrSymbol"})` lists taint findings (source→sink flows; needs `analyze --pdg`).

## Never Do

- NEVER edit a function, class, or method before MCP/CLI impact analysis.
- NEVER ignore HIGH or CRITICAL risk warnings from impact analysis, and never read `UNKNOWN` as an all-clear — it means the walk could not answer, which is the one verdict that requires confirming by other means.
- NEVER rename symbols with find-and-replace — use `rename` which understands the call graph.
- NEVER commit before MCP/CLI graph change analysis.

## Resources

| Resource | Use for |
| --- | --- |
| `gitnexus://repo/ssr-controller/context` | Codebase overview, check index freshness |
| `gitnexus://repo/ssr-controller/clusters` | All functional areas |
| `gitnexus://repo/ssr-controller/processes` | All execution flows |
| `gitnexus://repo/ssr-controller/process/{name}` | Step-by-step execution trace |

## CLI

| Task | Read this skill file |
| --- | --- |
| Understand architecture / "How does X work?" | `.claude/skills/gitnexus-exploring/SKILL.md` |
| Blast radius / "What breaks if I change X?" | `.claude/skills/gitnexus-impact-analysis/SKILL.md` |
| Trace bugs / "Why is X failing?" | `.claude/skills/gitnexus-debugging/SKILL.md` |
| Rename / extract / split / refactor | `.claude/skills/gitnexus-refactoring/SKILL.md` |
| Tools, resources, schema reference | `.claude/skills/gitnexus-guide/SKILL.md` |
| Index, status, clean, wiki CLI commands | `.claude/skills/gitnexus-cli/SKILL.md` |

<!-- gitnexus:end -->
