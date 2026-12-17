# Changelog

## Unreleased (0.1.5)

- **Singer profiles**: capture a channel's full sound (phase, HPF, 4-band EQ, gate, compressor, all bus sends with pre/post taps and insert state) from the console and re-apply it to another channel. Saved profiles never store arbitrary OSC addresses, never copy phantom power, input source, name or colour. Apply mutes the target while writing, verifies by readback, leaves the target muted on any failure, and offers exact per-channel Undo. The existing channel-keyed profiles are relabelled "Channel notes".

## Unreleased (0.1.4)
- **Fix false safety warning when moving a fader on a channel parked at -∞**: the operator safety check refused any move when the console's current value was negative infinity (fader fully down). The check now only requires the requested value to be valid, and the adjustment journal records a finite `from`.

## Unreleased (0.1.3)

- **Mixer shows all 32 channels at once by default**: new “All 32” bank view uses a responsive grid whose column count follows the window width, so every channel (plus master) fits without horizontal scrolling. The 8-channel bank views remain available.

## 0.1.2

- **Fix X32 link dropping every few seconds**: active `/xinfo` liveness heartbeat when no OSC reply arrives for 2 s, stale threshold 8 s. Previously a paused `/meters` stream (no packets for 6 s) marked a healthy console offline and triggered the automatic reconnect/resync loop (~14 s per cycle). Also retries parameters that miss the first pipelined sync pass.

- **OSC `/meters` signal analysis — no audio capture/USB card required**: the X32 `/meters` stream supplies per-channel RMS, peak, crest and clipping (with `level_source` provenance). Mix health, headroom/clipping rules and proposals run from console meters alone. Audio capture is now optional and only adds spectral analysis. UI reads "signal source" (OSC meters vs optional capture) instead of requiring capture; version shown as 0.1.1.

Spec gap-closing pass (see PROJECT_STATUS.md):

- **§20 safety halt**: autonomous modes now degrade to Monitor Only and alert the operator when the console link or audio feed drops, resuming automatically on restore — no automatic changes from stale measurements.
- **§18 learning**: per-rule verified-success rate nudges proposal confidence and re-orders priorities once a rule has 3+ verified outcomes.
- **§8 roles**: expanded from 10 to 19 source types (toms, overheads, backing vocal, speech, piano, acoustic/electric guitar, ambient, other instrument) with pinned overrides and profile labels; classifier stays conservative.
- **§12 soundcheck**: new `engine::soundcheck` module — a 10-step guided checklist derived from live console + analysis state, rendered in the AI Engineer view.
- **§11 automation surface**: new typed `Param`s — `GateThreshold`, `GateRange`, `DynGain` (makeup gain), `FxReturnDb` — each safety-checked and OSC-mapped.
- Tests: 111 backend + 10 app (was 106 + 8).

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
- Solo, EQ bypass/type selection, dynamics type (comp/expander), FX editing and console scene recall are intentionally not writable from MixMaster (outside the typed safety surface).
- Bus metering requires routing bus outputs into the capture card; otherwise only console state is shown.
