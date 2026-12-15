# MixMaster AI — Project Status

Autonomous AI live sound mixing engineer for Behringer X32 (Rust backend workspace).

## Test status (last verified 2026-12-15)

`cargo test --workspace` → **79 passed, 0 failed** (`cargo build --workspace` OK).

| Crate | Tests | Purpose |
|---|---|---|
| `x32` | 8 | X32/M32 UDP-OSC protocol: packet codec, address parser, full parameter table (~3,100 params), fader↔dB law, tokio link with read-back verification, deterministic simulator (`x32-sim` binary) |
| `dsp` | 12 | Real signal analysis on real samples: level/dynamics/noise/clipping, 8-band balance, 64-band spectrum, centroid/flatness/rolloff, mud/sibilance/harshness/bass, cepstral pitch, transient rate, sustained narrowband feedback detection, stereo correlation/width/balance, deterministic signal generators |
| `brain` | 22 | Safety controller (typed safe-only parameter enum, step/range/cumulative limits, per-control & global 60 s rate limits, rollback journal incl. risk & verification), channel-role classification (heuristic, confidence + basis), mix health scoring (5 weighted categories with measured findings), mixing rules engine (clipping, headroom, feedback retarget/cut, HPF, vocal mud/sibilance, harshness, bass mud) |
| `store` | 9 | SQLite persistence: snapshots + baseline, channel profiles, adjustment journal with verification/revert, per-rule success stats, venue profiles, settings, event log, verified backup/restore |
| `engine` | 17 | `Param` → real X32 OSC address/value mapping (fader law, HPF on+Hz, EQ G/F/Q, dyn on/thr, ratio table snap, sends, buses); verification engine (did the change move the target metric; revert on regression); six operating modes with per-mode eligibility and per-cycle caps |
| `pipeline` | 4 | Closed loop OBSERVE → ANALYZE → DECIDE → APPLY → VERIFY → LEARN over a `Console` trait; baseline snapshot before first autonomous change; journals every applied change; verifies previous change on next cycle; auto-revert with a no-new-changes cooldown; revert-safe |
| `capture` | 7 | cpal multichannel audio acquisition (F32/I16/U16), X32 USB identity channel map, de-interleaving, bounded block channel with dropped-block counters, stream health (`receiving` freshness, error flag), clean errors when hardware is absent |

## Spec coverage (sections 1–28 of the master spec)

Implemented backend:
- §5 X32 integration — `x32` (link, state sync, simulator, param table)
- §6 Audio acquisition — `capture` (device discovery, mapping, bounded buffers, health; no simulated audio in production paths)
- §7 DSP/analysis — `dsp`
- §8 Channel recognition — `brain::classify` (heuristic from measured features; operator override in `pipeline`)
- §9 Mixing intelligence — `brain::rules`, `brain::health`
- §10 Layers 1–3, 5–7 — dsp, brain, engine, store, pipeline; **Layer 4 (LLM reasoning) not yet implemented**
- §11 Automatic mixing — `pipeline` (small controlled changes, journal, verification, revert)
- §12 Six operating modes — `engine::modes` (Monitor only, Assisted, Autonomous, Soundcheck, Live performance, Emergency protection)
- §13 Feedback detection — `dsp` sustained narrowband detector + `brain` feedback rules + verification
- §16 Mix health score — `brain::health` (overall 0–100 + categories with findings)
- §18 Venue/learning profiles — `store` venue profiles, rule stats; profile selection UI not yet built
- §19 Database — `store` (SQLite, migrations, backup/restore)
- §20 Safety/reliability — typed Param (phantom/routing/clock unrepresentable), limits, rate limits, baseline, rollback, verification, revert; every rule checked by safety before display/application

Not yet built:
- §14 Room & PA optimization module (needs venue acoustics + measurement mic workflow)
- §15 UI (Tauri 2 app, `src-tauri/` and `ui/` are empty dirs; no web server/event bus yet)
- §10 Layer 4 optional AI reasoning client
- §24 Phase 7 packaging/installer, real-hardware validation run on an X32

## Commands

```bash
cd /home/agent/workspace/mixmaster-ai
. ~/.cargo/env
cargo test --workspace      # 79 tests
cargo build --workspace
cargo run -p x32 --bin x32-sim -- 10023   # deterministic console simulator (positional port)
```

Reference docs for the X32 OSC table live in `docs/` (downloaded reference txt/html).
