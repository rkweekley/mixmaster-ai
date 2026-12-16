# Roadmap

## Done (0.1.0)

- Phases 1–5 backend: X32 OSC link + simulator, DSP + capture, role classification, rules/health, safety controller, assisted + autonomous closed loop with verification/revert, six modes, emergency protection, persistence.
- Phase 6: feedback detection, room/PA optimization module, venue profiles (one row per venue), channel profiles, scene snapshots with safety-checked restore.
- Layer 4 advisory reasoning (optional LLM, ID-only ranking, deterministic fallback).
- Phase 7: Tauri 2 desktop shell, complete 10-view UI + Live Performance interface, automatic reconnect, icons/bundle config, full documentation set, regression tests (111 backend + 10 app), UI QA harness.
- Spec gap-close: autonomy halt on feed/link loss (§20), rule-success learning prior (§18), 19-role source list (§8), guided Soundcheck checklist (§12), gate/range/makeup/FX-return automation params (§11).
- Network-side signal path: `/meters/1` subscription + blob decoder feeds per-channel RMS/peak/clipping analysis and the headroom/clipping rules even with no captured audio (capture becomes optional for level-only decisions; spectra still require audio). Link liveness now derives from last OSC reply (`LINK_STALE_MS`) rather than a sticky socket flag.

## Next: hardware validation (blocks "production-ready" claim)

1. Run the full checklist in HARDWARE_SETUP.md on a physical X32 + X32-USB card; record results in PROJECT_STATUS.md and TESTING.md.
2. Validate Main LR capture mapping against console meters; tune capture queue depth if dropped blocks occur on the target machine.
3. Verify autonomous mode with one low-risk rule on real sources; measure verify/revert timing.
4. 30-minute live stability run (journal sanity, no runaway fader movement).
5. Build and install the `.deb` bundle on a clean Linux desktop; launch and repeat steps 1–2 there.
6. macOS packaging if required (Tauri targets already configured in code; Linux `.deb` remains untested, Windows NSIS installer built for 0.1.0).

## Later (post-validation)

- Auto-discovery of X32 consoles via `/xinfo` UDP broadcast + connection wizard.
- Venue "learning": per-venue rule success statistics UI (learning already biases proposal ranking via `rule_stats`; a per-venue view is the remaining work).
- Multi-console sessions (FOH + monitor console) and offline analysis of recorded sets.
- Optional bus/FX metering over the network (`/meters/5`, `/meters/6` subscriptions) instead of routing buses to the capture card.
- Reasoner prompt tuning and optional local-model presets UI.
- CSV/PDF export of venue diagnosis and session report.
