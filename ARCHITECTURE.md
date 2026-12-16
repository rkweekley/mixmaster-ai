# Architecture

```
┌──────────────────────────── Tauri 2 shell (src-tauri) ────────────────────────────┐
│  ui/  (static HTML/CSS/JS, no npm build)                                          │
│    └─ invoke(cmd) ──► lib.rs commands ──► core.rs Engine ──┐                      │
│  background loop: 1 Hz cycle · connection recovery         │                     │
└────────────────────────────────────────────────────────────┼─────────────────────┘
                                                             │
      ┌──────────────┬──────────────┬───────────────┬─────────┴────────┐
      ▼              ▼              ▼               ▼                  ▼
  x32 link      capture        pipeline          store             room / reasoning
  (UDP/OSC,     (cpal →        (observe →        (SQLite:          (diagnostics,
   simulator)    blocks)       decide →          journal,          advisory LLM
                              apply →           profiles,         ranking)
                              verify → learn)   venues, scenes)
                                 │
                    dsp ◄────────┼────────► brain
                 (measure)       │         (safety, rules, health,
                                 │          classify)
                                 └────────► engine (OSC mapping, modes, verify)
```

## Crates

| Crate | Responsibility |
|---|---|
| `x32` | OSC packet codec, ~3,100-address parameter table, fader↔dB law, console model, tokio `X32Link` (UDP, `/xremote` lease, queries/sets, read-back), `params::apply_osc`, simulator (`x32-sim` / `sim::spawn`) |
| `dsp` | Real signal analysis on real samples: level/dynamics, noise, clipping, 8-band balance, 64-band spectrum, spectral features, pitch, transients, sustained feedback detector, stereo analysis. Test signal generators live here and are only used in tests. |
| `brain` | `SafetyController` with typed `Param` enum (ranges, steps, rate/cumulative limits, journal, undo, risk, verification), heuristic role classifier (19 source types) with confidence + basis, 5-category `MixHealth`, rules engine producing `Recommendation`s |
| `engine` | `Param → Vec<(OSC address, Value)>` (`osc_map`), `Verification` (did the target metric move in the expected direction), six `Mode`s with per-mode eligibility and per-cycle caps, `soundcheck` guided checklist |
| `pipeline` | `Console` trait abstraction (real link or in-process console), closed loop, baseline snapshot before the first autonomous change, journal logging, verification of the previous change, auto-revert with cooldown, cached per-channel analyses/roles/stereo for the UI, learned confidence prior from per-rule verified success |
| `capture` | Device discovery, X32-USB strip↔device-channel map (strips 1–32; 33/34 virtual Main L/R), sample conversion, bounded `sync_channel`, dropped-block counters, health. The cpal stream lives on a dedicated thread because cpal streams are `!Send`. |
| `store` | SQLite via bundled rusqlite: migrations (`MIGRATION_V1`, `MIGRATION_V2`), snapshots (incl. `baseline`), channel profiles, adjustment journal + verification + rule stats, venue profiles (one row per room), settings, event log, verified backup |
| `room` | Room geometry/modes, Sabine RT60, Schroeder frequency, surface/absorption areas, speaker & subwoofer placement/coverage, measurement mic placement, RT60/response import parsers, domain-tagged diagnosis, channel-EQ-misuse detection |
| `reasoning` | Layer 4: builds a read-only `MixContext`, calls an OpenAI-compatible endpoint (plain HTTP via `std::net::TcpStream`; HTTPS via `curl` with the auth header on stdin), parses a brief that may only reference existing recommendation IDs, validates/filters IDs, deterministic fallback |

## The safety model (§20)

- **Unrepresentable, not blocklisted.** Phantom power, input routing, output routing, clock and firmware have no `Param` variant and no OSC mapping, so no code path can emit them. Every write is an `Adjustment { param, from, to, reason, expected_effect, confidence, risk }`.
- **Checks before every write.** Automated changes pass `SafetyController::check` (finite values, absolute range, step size, per-slot and global rate limits, cumulative fader movement, cooldown). Operator changes pass `check_operator`, which enforces finite values and absolute ranges while exempting the human from AI rate limits. Both are journaled with the previous value.
- **Verify then revert.** After a change, the pipeline re-measures on the next cycle; a regression triggers `param_messages(param, previous)` and a cooldown cycle with no new changes.
- **Autonomy halt (§20).** When an autonomous-capable mode is active and the console link or audio feed drops, the engine degrades that cycle to Monitor Only, records an `autonomyHalted` state (surfaced in the snapshot) and alerts the operator; it resumes automatically once the link/feed is restored.
- **Layer 4 isolation.** The reasoning layer runs out-of-band, receives a snapshot, and returns only a ranking/explanation of existing recommendation IDs. Unknown IDs are dropped. It cannot construct a parameter or value, and the app works fully with it disabled.

## UI data flow

`core.rs` owns the session: `X32Link` in an `Arc`, a **mirror** `ConsoleState`, an unbounded send channel (a tokio task forwards OSC writes to the link), the shared `Pipeline`, the `CaptureSession`, and UI drafts/state. Each Tauri command mutates the engine and returns the full snapshot JSON (`snapshot()`); the frontend polls `snapshot` every 900 ms and skips re-render while an input is focused or an EQ handle is being dragged.

Honesty rules enforced in `core.rs::snapshot()`:
- `health` and per-channel `analysis` are `null` unless audio capture is active **and** callbacks are recent (`receiving`).
- `sim: true` is surfaced in the snapshot; the UI shows a "SIMULATED CONSOLE" badge.
- Writes update the mirror optimistically and set `last_write_ms`; for a 1.2 s grace window the mirror is not overwritten by link state, so an older in-flight console echo cannot temporarily revert a value the operator just set (after the window the link state is authoritative again).
- `restoreResult` reports applied / unchanged / safety-denied counts for scene restore instead of claiming success.

## Threading

- Tauri async runtime: commands, link tasks, send channel task, background 1 Hz loop, Layer 4 call in `spawn_blocking`.
- Capture thread: owns the cpal stream, reads blocks, locks the pipeline briefly to push samples.
- Pipeline mutations are serialized through `Arc<Mutex<Pipeline>>`; no lock is held across an `.await`.
