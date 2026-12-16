# Changelog

## 0.1.0 — 2026-12-15

First complete application build.

### Backend (Rust workspace, 9 crates, 106 tests)

- `x32`: OSC codec, full parameter table, fader law, tokio UDP link with `/xremote` lease and read-back verification, console model, deterministic simulator (`x32-sim`).
- `dsp`: real signal analysis (levels, clipping, noise, 8-band balance, 64-band spectrum, spectral features, pitch, transients, sustained feedback detector, stereo analysis).
- `brain`: safety controller with typed `Param` enum (phantom/routing/clock/firmware unrepresentable), step/range/rate/cumulative limits, journal + undo, role classifier, 5-category Mix Health, rules engine.
- `engine`: `Param`→OSC mapping, verification, six operating modes.
- `pipeline`: closed OBSERVE→…→LEARN loop with baseline snapshot, journaling, verification, auto-revert and revert cooldown; exposes last analyses/roles/stereo for the UI.
- `capture`: cpal multichannel capture with X32-USB map (strips 1–32 + virtual Main L/R strips 33/34), bounded queue and health; stream owned by a dedicated capture thread (`cpal::Stream` is `!Send`).
- `store`: SQLite persistence (journal, profiles, venues, settings, event log, snapshots, backup) + snapshot listing/read/delete for the UI.
- `room`: room/PA/mic-placement diagnostics, RT60/response import, venue round-trip; channel EQ never proposed as a room cure.
- `reasoning`: Layer 4 advisory client — snapshot prompt, ID-filtered brief parsing, deterministic fallback, plain-HTTP TCP transport and `curl` HTTPS transport with the bearer header on stdin.

### Application (Tauri 2)

- `src-tauri`: engine core (`core.rs`) + 33 commands, optimistic mirror with write timestamp guard, send-channel OSC writer, background 1 Hz cycle loop and automatic reconnect, snapshot with honesty rules (no health/analyses without receiving audio; simulator badge), 8 integration tests against the simulator.
- `ui`: offline HTML/CSS/JS — Overview, Mixer, Channels, Buses, Effects, AI Engineer, Room Tuning, Scenes & Profiles, History, Settings, Live Performance overlay, toasts, keyboard shortcuts, responsive layout, canvas spectrum/EQ/room-mode charts.
- Icons, `tauri.conf.json`, capabilities, dev preview harness + real-backend snapshot fixture.

### Documentation

- README, ARCHITECTURE, DEVELOPMENT, HARDWARE_SETUP, USER_GUIDE, TESTING, CHANGELOG, ROADMAP, PROJECT_STATUS.

### Known limitations

- Physical X32 hardware validation not yet performed (simulator-tested only).
- Solo, EQ bypass, gate params, FX editing and console scene recall are intentionally not writable from MixMaster (outside the typed safety surface).
- Bus metering requires routing bus outputs into the capture card; otherwise only console state is shown.
