# Testing

## Test suites

```bash
. ~/.cargo/env
cd /home/agent/workspace/mixmaster-ai
cargo test --workspace     # 106 tests, 9 crates
cd src-tauri && cargo test # 8 app-engine tests
```

| Crate / suite | Tests | What is actually verified |
|---|---|---|
| `x32` | 8 | OSC encode/decode incl. padding & bundles, address parsing, fader↔dB law round-trips, parameter table coverage, state sync against the simulator, apply/read-back, simulator behaviour |
| `dsp` | 12 | Analysis on generated real samples (sine/noise/decay/clipping/DC): levels, clipping, band shares, spectrum, pitch, transients, sustained feedback detection (positive and negative cases), stereo correlation/balance |
| `brain` | 22 | Typed-param ranges, step/rate/cumulative/cooldown limits, journal & undo, risk, role classification, health scoring (empty mix scores 0/25 as designed, findings quote measured numbers), rule thresholds, OSC-mapped recommendations |
| `store` | 9 | Migrations, snapshot save/list/read/delete, baseline, channel profiles, adjustment journal + verification + mark reverted, rule stats, venues, settings, events, backup round-trip |
| `engine` | 17 | `Param`→OSC address/value for every variant (fader law, HPF on+Hz, EQ, dyn on/thr/ratio snap, sends, buses), verification success/failure, mode eligibility & caps — no mode bypasses safety |
| `pipeline` | 4 | Closed loop with in-process console + real DSP: clipping rule applies, next cycle verification succeeds after the operator lowers gain, regression reverts and re-applies previous value, revert cooldown blocks new changes, baseline snapshot/journal ordering |
| `capture` | 7 | Channel map validation (strips 1–34 incl. virtual Main L/R), de-interleaving, F32/I16/U16 conversion, bounded-channel drop counting, health freshness, error when no device exists |
| `room` | 14 | Modes (axial/tangential/oblique), Sabine RT60, Schroeder, absorption/areas, speaker coverage, mic placement, measurement import parsers, RT60 recovered from a real decaying-noise buffer (0.8 s nominal within tolerance), domain tagging, channel-EQ-as-room-cure detection, venue config round-trip |
| `reasoning` | 13 | Prompt building from a snapshot, JSON/terse/fenced parsing, unknown-ID filtering, deterministic ranking order, fallback on disabled/missing client/garbage, real local-socket HTTP round-trip (plain HTTP transport incl. chunked response), curl stdin-config writer (bearer header never in argv), API-key env handling, timeout/transport errors |
| `mixmaster-app` (src-tauri) | 8 | Engine with real X32 simulator + real DSP: no capture ⇒ no health/analyses in snapshot; clipping cycle → proposal → apply → journal row → undo restores; rejected proposal suppressed across cycles until cleared; manual `apply_param` + range refusal + scene save/restore counts + name/mute whitelist; room diagnose + venue save/load/delete + snapshot shape; reasoning config validation + deterministic plan; channel profile validation |

## Simulated vs physical — explicit distinction (§25)

- **Simulated testing** = the bundled `x32` simulator (`x32-sim` binary / `sim::spawn`) plus synthetic *test* signals pushed directly into the DSP pipeline in tests. Simulator connections are labelled `sim: true`, the UI shows "Simulator" and a gold **SIMULATED CONSOLE** badge, and the Overview says "Test simulator — not a physical X32".
- **Physical hardware testing** = a real X32 on the network with real audio through its USB card. **This has not been performed in this workspace** (no X32 or capture device present; WSL environment). The procedure and checklist are in [HARDWARE_SETUP.md](HARDWARE_SETUP.md). Do not describe the app as hardware-validated until that checklist is completed and recorded here.
- **Production mode never uses simulated audio or simulated meters.** Audio enters only through `capture` from a real device; `dsp` has generators for tests only (they are not reachable from the app). `snapshot()` returns `null` health/analyses unless capture is active and callbacks are recent.

## UI QA

- Browser harness: `ui/dev-harness.html` loads the production frontend scripts against `tests/fixtures/ui-snapshot.json`, a snapshot exported by the real backend (`MIXMASTER_WRITE_FIXTURE=… cargo test export_ui_fixture`) using the simulator and test audio through the DSP pipeline. It is dev-only and not referenced by `index.html`.
- Verified during development: all 10 views render without script errors; canvases draw the measured spectrum/EQ/room-mode charts; no horizontal overflow at 780 px width; live overlay shows Main LR / lead vocal meters, alerts, emergency stop and manual override.
- Fixture health values in that file are genuine `MixHealth` output for the synthetic test signals (headroom 15, clarity 10, overall ~59) — the fixture is a UI test artifact, not a product measurement.

## Manual validation pending (real hardware)

- Link with a physical X32 (sync counts, state sync latency)
- X32-USB capture at the console's real sample rate, dropped blocks stable
- Main LR mapped into capture and meter agreement with the console
- Apply → verify → undo against real writes; autonomous single low-risk change
- Real feedback event detection and rule action
- Connection loss → automatic reconnect
- 30-minute stability run
- Packaging: install the bundle on a clean machine and launch
