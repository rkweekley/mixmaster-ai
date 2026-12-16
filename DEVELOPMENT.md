# Development

## Prerequisites

- Rust stable + cargo (`. ~/.cargo/env`)
- Node 22 only for bundling/`npm`-installed Tauri CLI (the UI itself has **no** npm build step)
- Linux desktop build deps for Tauri 2: `webkit2gtk-4.1`, `gtk+-3.0`, `javascriptcoregtk-4.1`, ALSA headers (`libasound2-dev`)
- `curl` on PATH (only used for HTTPS reasoning endpoints)

## Commands

```bash
cd /home/agent/workspace/mixmaster-ai
. ~/.cargo/env

cargo test --workspace          # backend: 106 tests
cargo build --workspace
cargo test -p <crate>            # single crate

cd src-tauri
cargo test                       # app engine: 8 tests (simulator integration)
cargo run                        # launches the Tauri app (needs a display)
cargo build                      # embeds ui/ via tauri.conf.json frontendDist
```

Simulator: `cargo run -p x32 --bin x32-sim -- 10023` (port is positional). The app can also connect to an in-process simulator started by tests via `x32::sim::spawn(0)`.

## Workspace conventions

- Backend crates inherit `version`, `edition`, `license` from the root `Cargo.toml`; new crates must do the same and be added to `members`.
- `src-tauri/` is intentionally a separate crate (`[workspace]` empty table) because it pulls the Tauri dependency tree.
- Commit identity in this repo: `rkweekley <rweekley@gmail.com>`; stage exact paths (no `git add -A`).
- Git: `master`, incremental commits with green tests.

## Adding a new mixing rule

1. Add the rule in `crates/brain/src/rules.rs`, returning a `Recommendation` whose `adjustment.param` is an existing `Param` variant. Quote measured numbers in `explanation`; never invent values.
2. If a new parameter is needed, add a `Param` variant in `crates/brain/src/safety.rs` (with deterministic `label()` and family), a range entry in `SafetyController::range`, and a mapping in `crates/engine/src/osc_map.rs`. Only add parameters that are safe to automate; routing/phantom/clock/firmware stay out.
3. Add/extend tests:
   - `brain` unit tests for rule thresholds and safety range checks
   - `engine` test for the OSC mapping
   - `pipeline` test for the closed loop/verify/revert path if behaviour is stateful
4. `core.rs` needs no change: suggestions flow into `recs`, `RecommendationView` uses `adjustment.param.label()`, and `param_channel()` handles the new variant (extend if it has a channel).

## Adding UI

The UI is static ES2017 scripts loaded by `ui/index.html`: `api.js` (bridge + helpers), `viz.js` (canvas charts), `views.js` (views 1–5), `views2.js` (views 6–10 + live overlay), `app.js` (shell, polling, actions, keyboard). No bundler, no external network fonts/CDNs (CSP `default-src 'self'`).

- Render functions return an HTML string from the snapshot `MM.S`.
- Actions use `data-act="name"` and are dispatched in `MM.act()` in `app.js`; inputs bind drafts via `data-*` attributes handled in the `input`/`change` listeners.
- Canvas charts read measured values only and print "No audio capture — no measurements shown" when absent.

### UI preview harness

`ui/dev-harness.html` renders the same UI in a plain browser against `tests/fixtures/ui-snapshot.json`, a snapshot exported from the **real backend** (simulator console + test audio pushed through DSP) by:

```bash
cd src-tauri
MIXMASTER_WRITE_FIXTURE=../tests/fixtures/ui-snapshot.json cargo test export_ui_fixture
cd .. && python3 -m http.server 8123   # open http://127.0.0.1:8123/ui/dev-harness.html
```

The harness is dev-only and never referenced by the production app.

## Debugging tips

- `cargo test -p pipeline -- --nocapture` shows the closed-loop tests' measured notes.
- A green console link with no measurements usually means capture is not running or `CaptureHealth.receiving == false` (the snapshot intentionally hides health then).
- If an action appears ignored right after a change, check `link.error` and the activity feed: a closed link or a safety denial is always reported there.
- Reasoning layer: when disabled or the call fails, the plan source is `deterministic` and `plan.error` explains the fallback.
