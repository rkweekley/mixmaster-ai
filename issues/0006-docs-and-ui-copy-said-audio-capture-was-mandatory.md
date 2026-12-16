# ISSUE-0006: Operator-facing copy still said measurements require audio capture

**Status:** Fixed
**Severity:** Low
**Area:** `src-tauri/src/core.rs`, `README.md`, `PROJECT_STATUS.md`

## Problem
After adding network meter analysis, log and reasoning-context strings still stated that no measurements are available without audio capture, contradicting the new meter-only operating mode.

## Fix
- Capture-stop log now says PCM analyses are cleared while network meter levels still apply with a live console link.
- Reasoning context distinguishes meter-only analyses (no spectrum/feedback/room data) from a truly unavailable measurement state.
- README and PROJECT_STATUS no longer claim all measurement panels are empty without capture; they state that level rules use console meters while spectral/feedback/room analysis still requires PCM.
