# MixMaster AI

An autonomous AI live-sound engineer for the **Behringer X32 / Midas M32** console. MixMaster AI listens to real multichannel audio, measures the mix with real DSP, diagnoses problems, proposes (or safely applies) typed console adjustments, verifies the result, and rolls back on regression.

Native **Rust** backend (9 workspace crates) + **Tauri 2** desktop shell with a zero-dependency offline UI (10 views + Live Performance interface).

> **Validation status:** all automated tests run against real DSP on real samples, the real OSC protocol codec/link, and the bundled X32 **simulator**. Physical X32 hardware validation has **not** been performed yet in this workspace — see [PROJECT_STATUS.md](PROJECT_STATUS.md) and [docs/TESTING.md](docs/TESTING.md). Simulator data is always labelled "Simulator / SIMULATED CONSOLE" in the UI and is never presented as physical-console measurement.

## Features

- **X32 connectivity** — UDP/OSC link with `/xremote` lease renewal, full state sync, read-back verification, automatic reconnect, and a deterministic console simulator (`x32-sim`).
- **Multichannel audio capture** — cpal input stream (F32/I16/U16), X32-USB channel map, bounded block queue with dropped-block counters, capture health freshness check. No synthesized audio in production paths; with no capture, level rules run from real X32 `/meters/1` replies (tagged `levelSource: "osc-meter"`) and spectral/room panels show "no measurements" rather than synthetic data.
- **Real DSP** — RMS/peak/crest/clipping, noise floor/SNR, 8-band balance, 64-band log spectrum, centroid/flatness/rolloff, sibilance/harshness/mud/bass shares, cepstral pitch, transient rate, sustained narrowband feedback detection, stereo correlation/width/balance.
- **Mixing intelligence** — measured channel-role classification (with operator override), 5-category Mix Health Score, rules engine for clipping, headroom, feedback, HPF, mud/sibilance/harshness.
- **Safety-first control** — every change is a typed `Param` from a fixed enum; phantom power, input/output routing, clock and firmware are **unrepresentable**. Range/step/rate/cumulative limits, journaled previous values, verification and auto-revert.
- **Six operating modes** — Monitor only · Assisted mixing · Autonomous mixing · Soundcheck · Live performance · Emergency protection.
- **Room & PA module** — axial/tangential/oblique modes, Sabine RT60, Schroeder frequency, speaker coverage, mic-placement checks, RT60/frequency-response import, venue profiles. Issues are tagged by domain (room / PA / mic placement / channel processing / mix); channel EQ is never proposed as a room cure.
- **Advisory reasoning layer (Layer 4)** — optional OpenAI-compatible LLM that may only rank existing recommendation IDs and explain them; never in the audio loop, never invents parameters, deterministic fallback when disabled or on error. API keys come from an env var; for HTTPS the key is passed to `curl` on stdin, never argv.
- **Persistence** — SQLite: adjustment journal with verification/revert, rule stats, channel profiles, scene snapshots, venue rows, settings, event log, backup.
- **Desktop UI** — Overview, Mixer, Channels (spectrum, EQ curve with drag-to-edit, A/B compare, sends, dynamics, per-channel history), Buses, Effects, AI Engineer, Room Tuning, Scenes & Profiles, History (CSV export), Settings, plus a Live Performance overlay with Main LR meters, alerts, AI activity, emergency stop and manual override.

## Quick start

```bash
# Backend workspace
. ~/.cargo/env
cargo test --workspace            # 106 tests
cargo build --workspace

# Console simulator (terminal 1; positional port argument)
cargo run -p x32 --bin x32-sim -- 10023

# Desktop app (dev build)
cd src-tauri && cargo run
```

In the app: **Settings → Console connection** → host `127.0.0.1`, port `10023`, tick *Connect to simulator* → **Connect**. Then **Settings → Audio capture** → scan devices and **Start capture** (needs a real input device — an X32 USB card on hardware, or any loopback/input on a workstation).

## Install (no Rust toolchain required on the target machine)

Installers are produced by `npx @tauri-apps/cli@^2 build` and bundle the app binary, UI assets and icons.

**Windows** — run the NSIS installer (`MixMaster AI_0.1.0_x64-setup.exe`) from `src-tauri/target/release/bundle/nsis/`; it installs per-user under `%LOCALAPPDATA%\MixMaster AI`, creates Start Menu and desktop shortcuts, and registers an uninstaller. WebView2 Runtime is required (preinstalled on Windows 11; the installer can fetch it on older Windows).

**Debian / Ubuntu** — `sudo apt install "./MixMaster AI_0.1.0_amd64.deb"` from `src-tauri/target/release/bundle/deb/`; runtime deps (`libwebkit2gtk-4.1-0`, `libgtk-3-0`, `libasound2`) come from apt. Launch from the application menu or `mixmaster-app`. Remove with `sudo apt remove mix-master-ai` (data in `~/.local/share/mixmaster-ai`).

**From source** — `cd src-tauri && cargo install --path .` installs the release binary to `~/.cargo/bin/mixmaster-app` (needs the platform build deps in [DEVELOPMENT.md](DEVELOPMENT.md)); `cargo run` in `src-tauri/` runs it without installing.

## Repository layout

```
crates/
  x32/        OSC codec, full parameter table, fader law, tokio link, simulator
  dsp/        signal analysis (levels, bands, spectrum, pitch, feedback, stereo)
  brain/      safety controller, role classifier, health scoring, mixing rules
  engine/     Param→OSC mapping, verification, six modes
  pipeline/   closed loop OBSERVE→…→LEARN, journal, revert
  capture/    cpal multichannel capture, X32-USB map
  store/      SQLite persistence, migrations, backup
  room/       room/PA/mic-placement diagnostics
  reasoning/  Layer 4 advisory client (no extra HTTP dependency)
src-tauri/    Tauri 2 shell: command layer (core.rs) + app entry
ui/           Offline HTML/CSS/JS frontend (10 views + live mode)
docs/         X32 OSC reference + project documentation
tests/fixtures/  UI preview snapshot exported from the real backend
```

## Documentation

- [ARCHITECTURE.md](ARCHITECTURE.md) — layers, crates, data flow, safety model
- [DEVELOPMENT.md](DEVELOPMENT.md) — build, test, conventions, adding a rule/param
- [HARDWARE_SETUP.md](HARDWARE_SETUP.md) — X32 network, USB card routing, capture map, venue mic, validation checklist
- [USER_GUIDE.md](USER_GUIDE.md) — every view, modes, safety, what MixMaster deliberately cannot change
- [TESTING.md](TESTING.md) — what is tested, simulator vs hardware, QA harness
- [CHANGELOG.md](CHANGELOG.md) · [ROADMAP.md](ROADMAP.md) · [PROJECT_STATUS.md](PROJECT_STATUS.md)
