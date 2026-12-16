# ISSUE-0007: Meters-only health was hidden from the UI snapshot

**Status:** Fixed
**Severity:** High
**Area:** `src-tauri/src/core.rs`

## Problem
`Engine::snapshot()` exposed `health` only when PCM capture was configured and
receiving. After network meter analysis was added, a console connected without a
USB capture device (or with capture stopped) could produce channel analyses and
recommendations, but the snapshot still returned `"health": null`. The test
`no_capture_means_no_fake_measurements` also encoded the obsolete rule that any
cycle without audio must yield no health, and raced once real simulator meter
frames became available.

## Fix
- `snapshot()` now returns the computed health report when audio is being
  received **or** when any channel analysis has `level_source == "osc-meter"`.
- The per-channel analysis already serialises `levelSource`, so the UI can
  distinguish meter-derived health from PCM-derived health.
- Replaced the obsolete test with
  `no_capture_health_is_network_meter_sourced_only`: waits for a simulator
  `/meters/1` frame, cycles, asserts health is present, and asserts every
  exposed channel analysis has `levelSource == "osc-meter"`.
- Added a `tokio::time` sleep in the test to avoid depending on scheduler timing
  for the async meter task.
