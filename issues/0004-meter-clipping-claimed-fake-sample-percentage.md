# ISSUE-0004: Meter clipping messages invented a sample percentage

**Status:** Fixed
**Severity:** Medium
**Area:** `crates/dsp/src/analysis.rs`, `crates/brain/src/rules.rs`, `crates/brain/src/health.rs`, `crates/engine/src/verify.rs`

## Problem
`ChannelAnalysis::from_meter` has no sample buffer, but populated `clip_ratio` as binary `1.0`/`0.0`. User-facing clipping findings and verification notes printed this as "X% of samples at the ceiling", which for meter data always read 100% or 0% and was not a real measurement.

## Fix
- Clipping rule reasons, health findings, and verification notes now branch on `level_source == "osc-meter"` and report the console meter peak in dBFS without any sample percentage.
- PCM/audio paths retain the percentage wording.
- Added verify unit tests asserting meter notes contain "console meter peak" and no `%`.
