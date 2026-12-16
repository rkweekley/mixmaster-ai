# MixMaster AI — Project Status

Autonomous AI live-sound engineer for the Behringer X32 / Midas M32.
Last updated: **2026-12-15**.

## Current phase

**Phase 7 — Final product.** Application, UI, documentation and automated tests are complete; desktop bundles are built (Windows NSIS installer + Linux .deb) and the Windows installer was installed and verified on the host. A gap-closing pass against the master spec added feed/connection-loss safety halt, learning from verified adjustments, the full §8 source list, a guided Soundcheck checklist, and gate/range/makeup/FX-return automation params. **Open blocker for "production-ready": physical-X32 validation (see below).** Everything has been built and tested against the bundled X32 simulator and real DSP on generated test audio.

## Build status

- Backend: `cargo build --workspace` OK · `cargo test --workspace` → **111 passed, 0 failed**
- App shell: `cd src-tauri && cargo check` OK · `cargo test` → **10 passed, 0 failed**
- Windows installer: **built and install-tested** — `MixMaster AI_0.1.0_x64-setup.exe` (3.26 MiB, NSIS x64; built on the Windows host with Rust 1.100.1 + VS Build Tools 2022 + Node). Silent install exited 0, placed `mixmaster-app.exe` + `uninstall.exe` in `%LOCALAPPDATA%\MixMaster AI`, created Start Menu and Desktop shortcuts; uninstaller registered. Copy on the Desktop at `C:\Users\Ryan\Desktop\MixMaster AI_0.1.0_x64-setup.exe`. Build copy: `C:\Users\Ryan\mixmaster-ai-build`.
- Desktop release + deb bundle: **built** — `src-tauri/target/release/bundle/deb/MixMaster AI_0.1.0_amd64.deb` (5.21 MiB; Debian package `mix-master-ai` 0.1.0 amd64; depends `libwebkit2gtk-4.1-0`, `libgtk-3-0`, `libasound2`; installs `/usr/bin/mixmaster-app`, desktop entry, icons). Built with `npx @tauri-apps/cli@^2 build --bundles deb`; application binary at `src-tauri/target/release/mixmaster-app`. Not yet installed/launched on a clean desktop (no display in this environment).
- UI: renders all 10 views + Live overlay with no script errors in browser QA; no horizontal overflow down to 780 px width

| Crate | Tests | Purpose |
|---|---|---|
| `x32` | 8 | OSC codec/table/fader law, tokio link + read-back, simulator |
| `dsp` | 12 | Real sample analysis: levels, clipping, bands, spectrum, pitch, transients, feedback, stereo |
| `brain` | 22 | Typed-param safety controller, role classifier, Mix Health, mixing rules |
| `store` | 9 | SQLite: journal/verify/revert, profiles, venues, settings, events, snapshots, backup |
| `engine` | 21 | Param→OSC mapping, verification, six modes, soundcheck checklist |
| `pipeline` | 5 | Closed loop, baseline, journal, verify, auto-revert, cooldown, learning prior |
| `capture` | 7 | cpal capture, X32-USB map (incl. Main LR strips 33/34), bounded queue, health |
| `room` | 14 | Room modes, Sabine RT60, Schroeder, coverage, mic placement, imports, domain tagging |
| `reasoning` | 13 | Layer 4 advisory client, prompt/parse/filter/fallback, HTTP + curl-stdin transports |
| `mixmaster-app` | 10 | Engine integration: simulator connect/cycle/apply/journal/undo, reject suppression, manual params/scene restore, room venues, reasoning config, profiles, honesty of snapshot, autonomy halt |

## Completed features

- Native Rust desktop app (Tauri 2) with offline HTML/CSS/JS frontend: **all 10 spec views** (Overview, Mixer with banks/grouping/meters/faders/status/keyboard, Channels with live spectrum + draggable EQ curve + A/B compare + sends + dynamics + recommendations + history, Buses, Effects, AI Engineer, Room Tuning, Scenes & Profiles, History + CSV export, Settings) and the **Live Performance interface** (Main LR + lead vocal meters, alerts, AI activity, proposals, Emergency AI stop, manual override).
- **33 Tauri commands** over a real backend engine: connect/disconnect, capture start/stop/device scan, cycle, modes, apply/reject/undo, typed manual params, mute/name/role, reasoning config + evaluate/local plan, room diagnose/import/venues, profiles, scenes save/restore/delete, settings, backup.
- **Real X32 protocol** over UDP/OSC with state sync, read-back verification, `/xremote` lease, and **automatic reconnect** in the background loop.
- **Real multichannel capture** (cpal F32/I16/U16) with X32-USB channel map; no synthesized audio; Main LR via virtual strips 33/34.
- **Real DSP** and **measured intelligence**: classification, Mix Health, rules; every proposal quotes measured numbers.
- **Safety model**: typed `Param` only (phantom/routing/clock/firmware unrepresentable), range/step/rate/cumulative limits, operator range check, journal with previous values, undo, verification, auto-revert, emergency protection.
- **Autonomy halt (§20)**: autonomous-capable modes degrade to Monitor Only and alert the operator when the console link or audio feed is lost, and resume automatically on restore — no automatic changes from stale measurements.
- **Learning (§18)**: each rule's verified success rate nudges its proposal confidence and re-orders priorities once it has 3+ verified outcomes, so the AI favors adjustments that verification has repeatedly confirmed.
- **Full source list (§8)**: 19 roles (lead/backing vocal, speech, toms, overheads, piano, acoustic/electric guitar, ambient, other instrument, …) with pinned overrides and profile labels; the heuristic classifier stays deliberately conservative.
- **Soundcheck (§12 Mode 4)**: a 10-step guided checklist derived from live console + analysis state, rendered in the AI Engineer view with per-step pass/attention/ready status.
- **Extended automation surface (§11)**: typed gate threshold/range, dynamics makeup gain and FX-return fader parameters, each safety-checked and OSC-mapped.
- **Layer 4 reasoning**: optional OpenAI-compatible model, read-only context, ID-only ranking, unknown-ID filtering, deterministic fallback; API key from env var, HTTPS key on curl stdin.
- **Room/PA module** with venue profiles, imports, domain-tagged diagnosis, EQ-misuse detection.
- **Persistence**: SQLite journal/profiles/venues/scenes/settings/events/backup.

## Outstanding features

1. **Physical hardware validation** (blocker for real-world claims): connect a real X32 + X32-USB card and run the HARDWARE_SETUP.md checklist. None of these are verified on hardware yet:
   - link sync/state sync latency, real write round-trips, capture on the X32-USB device, Main LR mapping agreement, real feedback event, connection-loss reconnect, 30-minute stability, clean-machine install/launch.
2. Clean-machine app launch/GUI smoke test on each target OS (Windows installer install verified; GUI launch not exercised here; Linux binary starts under Xvfb).
3. Windows/macOS installers (optional; Tauri config already in place).
4. Not writable by design (documented in USER_GUIDE): solo, EQ bypass/type selection, dynamics type (comp/expander), FX editing, console scene recall.

## Known issues / limitations

- Without audio capture, level/headroom/clipping analysis still runs from the console's `/meters/1` network replies (`levelSource: "osc-meter"`), so Overview/health and clipping rules work with no input device. Spectrum, feedback and room measurement panels stay empty by design (no simulated audio); those require a real capture device or loopback input.
- Bus audio metering is absent unless bus outputs are routed into the capture card (bus view shows console state and feeder mapping instead).
- The EQ curve display is an estimate of the current band parameters (visual aid for dragging), not a measured transfer function; the spectrum is measured.
- Room diagnosis uses operator-entered absorption coefficients for Sabine RT60 unless a measured RT60 is imported.
- `restore_scene` only writes the typed parameter surface (faders, master, HPF, EQ, compressor thr/ratio, active send levels) and reports denied counts; other console state in a snapshot is reference only.
- Layer 4 HTTPS transport depends on the `curl` binary being installed.

## Blocked dependencies

- **Physical X32 hardware + X32-USB audio device** — not available in this development environment (WSL), so the §25/§27 hardware validation cannot be executed here.

## Next development tasks

1. Run HARDWARE_SETUP.md checklist on hardware; record results in TESTING.md/PROJECT_STATUS.md; fix anything found.
2. Install the built `.deb` on a clean machine and repeat the launch/connect/capture smoke test.
3. Optional: auto-discovery via `/xinfo` broadcast; per-venue learning stats UI; multi-console sessions.

## Commands

```bash
cd /home/agent/workspace/mixmaster-ai
. ~/.cargo/env
cargo test --workspace            # 111 tests
cargo build --workspace
cargo run -p x32 --bin x32-sim -- 10023
cd src-tauri && cargo test       # 10 app tests
cd src-tauri && cargo run        # desktop app (needs display)
```
