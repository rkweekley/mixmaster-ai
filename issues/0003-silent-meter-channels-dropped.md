# ISSUE-0003: Silenced meter channels were dropped instead of reported

**Status:** Fixed
**Severity:** Medium
**Area:** `crates/pipeline/src/lib.rs`

## Problem
The meter synthesis loop skipped any level at or below `peak <= 1e-6`. When a channel went silent, its previous analysis could remain in `last_analyses` (or an old PCM analysis could persist), and the payload did not represent all subscribed channels.

## Fix
- Zero-valued meter channels now produce inactive `ChannelAnalysis` entries with `level_source = "osc-meter"` and the dB floor, still yielding to any active PCM analysis for that channel.
- Expanded the regression test to assert silent channels are retained and marked inactive, and that an empty/stale meter frame clears meter-derived analyses.
