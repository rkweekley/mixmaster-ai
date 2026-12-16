# ISSUE-0005: Verification compared audio measurements with meter measurements

**Status:** Fixed
**Severity:** High
**Area:** `crates/engine/src/verify.rs`

## Problem
If capture dropped between applying an adjustment and its verification cycle (or returned), `verify_channel` compared a peak/spectrum measured from PCM against one derived from OSC meters (or vice versa). The two paths use different measurement characteristics, so success/revert decisions could be triggered by the source change rather than the adjustment.

## Fix
- `verify_channel` now returns an unverified, non-reverting outcome when `before.level_source != after.level_source`, with a note naming both sources.
- Added unit test covering audio→meter and meter→audio transitions.
