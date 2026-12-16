# ISSUE-0002: Autonomy halt passed when no feed was live

**Status:** Fixed
**Severity:** High
**Area:** `src-tauri/src/core.rs`

## Problem
`autonomy_block()` only halted autonomy when capture was configured **and** not receiving **and** meters were stale. A host with no capture configured and no live meter data passed the check, allowing autonomous changes from empty measurements. The meter freshness check also re-derived freshness independently of the frame actually supplied to the pipeline.

## Fix
- `autonomy_block(capture_live, meters_live)` now blocks whenever neither a live capture stream nor a live meter frame is available (after the console-link check).
- The cycle computes liveness from the capture health and the exact `drain_meter_levels` result it pushes into the pipeline.
- Updated the autonomy unit test and feed-loss log wording.
