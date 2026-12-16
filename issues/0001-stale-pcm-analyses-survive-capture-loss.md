# ISSUE-0001: Stale PCM analyses survive a capture outage

**Status:** Fixed
**Severity:** High
**Area:** `src-tauri/src/core.rs`, `crates/pipeline/src/lib.rs`

## Problem
When capture was configured but stopped delivering frames, the pipeline kept the analyzer's last PCM snapshots until cleared manually. The new meter fallback only replaces a channel when no *active* audio analysis exists, so stale loud PCM analyses suppressed meter-derived analyses and kept feeding rules/verification as if they were live.

## Fix
- Added `Pipeline::clear_audio_analyzers()` to drop PCM analyzers and cached stereo results.
- The engine cycle now clears PCM analyzers whenever capture is configured and its health reports not receiving, while leaving the meter stream in place.
