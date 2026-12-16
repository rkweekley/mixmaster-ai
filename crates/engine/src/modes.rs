//! The six operating modes and their decision policy (spec §12).
//!
//! The mode decides whether a rule's recommendation may be applied
//! automatically or must be shown to the operator. It never bypasses the safety
//! controller: [`decide`] re-checks every proposal and drops anything unsafe.

use brain::{Param, Recommendation, Risk, SafetyController};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// Analyze only; display problems and recommendations.
    MonitorOnly,
    /// Suggest adjustments and require operator approval.
    Assisted,
    /// Apply controlled adjustments automatically within safety boundaries.
    Autonomous,
    /// Guide the operator through channel ID, gain structure, EQ, dynamics, etc.
    Soundcheck,
    /// Continuously monitor and make small, stability-first adjustments.
    LivePerformance,
    /// Dangerous conditions: predefined protective actions plus an operator alert.
    EmergencyProtection,
}

impl Mode {
    pub fn label(&self) -> &'static str {
        match self {
            Mode::MonitorOnly => "Monitor only",
            Mode::Assisted => "Assisted mixing",
            Mode::Autonomous => "Autonomous mixing",
            Mode::Soundcheck => "Soundcheck",
            Mode::LivePerformance => "Live performance",
            Mode::EmergencyProtection => "Emergency protection",
        }
    }

    /// True when the mode may send changes without asking first.
    pub fn may_apply(&self) -> bool {
        !matches!(self, Mode::MonitorOnly | Mode::Assisted)
    }

    /// True when every proposal needs operator approval.
    pub fn needs_approval(&self) -> bool {
        matches!(self, Mode::Assisted)
    }
}

#[derive(Debug, Clone)]
pub struct Decision {
    pub mode: Mode,
    /// Proposals approved for execution this cycle.
    pub apply: Vec<Recommendation>,
    /// Proposals shown to the operator (not executed).
    pub suggest: Vec<Recommendation>,
    /// Proposals rejected this cycle, with the reason.
    pub dropped: Vec<(String, String)>,
}

impl Decision {
    pub fn is_empty(&self) -> bool {
        self.apply.is_empty() && self.suggest.is_empty()
    }
}

/// Largest number of automatic changes allowed in one decision cycle per mode.
fn cycle_cap(mode: Mode) -> usize {
    match mode {
        Mode::MonitorOnly | Mode::Assisted => 0,
        Mode::Autonomous => 3,
        Mode::Soundcheck => 2,
        Mode::LivePerformance => 1,
        Mode::EmergencyProtection => 2,
    }
}

/// Whether a proposal qualifies for automatic application in this mode.
fn eligible(mode: Mode, r: &Recommendation) -> Result<(), String> {
    let a = &r.adjustment;
    match mode {
        Mode::MonitorOnly | Mode::Assisted => Err("manual approval required in this mode".into()),
        Mode::Autonomous => {
            if a.confidence < 0.5 {
                Err("confidence below autonomous threshold (0.5)".into())
            } else {
                Ok(())
            }
        }
        Mode::Soundcheck => {
            if a.confidence < 0.6 {
                Err("confidence below soundcheck threshold (0.6)".into())
            } else if a.risk == Risk::High {
                Err("high-risk change needs the operator during soundcheck".into())
            } else {
                Ok(())
            }
        }
        Mode::LivePerformance => {
            // Stability first: only low-risk or very high-confidence medium-risk moves.
            if a.risk == Risk::High {
                Err("high-risk changes are not made automatically during a live show".into())
            } else if a.confidence < 0.75 {
                Err("below live-mode confidence floor".into())
            } else if a.risk == Risk::Medium && a.confidence < 0.9 {
                Err("medium-risk change needs 0.9 confidence during a live show".into())
            } else {
                Ok(())
            }
        }
        Mode::EmergencyProtection => {
            // Protective actions (gain down / master down) are allowed even at
            // moderate confidence, but only if they reduce level.
            let reduces_level = match a.param {
                Param::FaderDb { .. } | Param::MasterDb | Param::BusFaderDb { .. } | Param::SendDb { .. } | Param::FxReturnDb { .. } => a.delta() < 0.0,
                Param::EqGain { .. } => a.delta() < 0.0,
                _ => false,
            };
            if reduces_level {
                Ok(())
            } else {
                Err("emergency mode only applies level-reducing or cut actions".into())
            }
        }
    }
}

/// Turn recommendations into an executable/displayable decision for a mode.
/// Proposals are already ordered by confidence (see `brain::rules::generate`).
pub fn decide(mode: Mode, recs: Vec<Recommendation>, sc: &SafetyController, now_ms: u64) -> Decision {
    let mut apply = Vec::new();
    let mut suggest = Vec::new();
    let mut dropped = Vec::new();
    let cap = cycle_cap(mode);

    for r in recs {
        if let Err(reason) = eligible(mode, &r) {
            if mode == Mode::Assisted {
                suggest.push(r);
            } else if mode == Mode::MonitorOnly {
                suggest.push(r);
            } else {
                dropped.push((r.title.clone(), reason));
            }
            continue;
        }
        // Always re-check safety right before execution.
        if let Err(d) = sc.check(&r.adjustment, now_ms) {
            dropped.push((r.title.clone(), format!("safety: {d}")));
            continue;
        }
        if apply.len() >= cap {
            dropped.push((r.title.clone(), "per-cycle change cap reached".into()));
            continue;
        }
        apply.push(r);
    }
    Decision { mode, apply, suggest, dropped }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain::{Adjustment, Limits, Param, Risk};

    fn rec(rule: &str, confidence: f32, risk: Risk, to: f32) -> Recommendation {
        Recommendation {
            rule: rule.into(),
            title: format!("{rule} title"),
            explanation: "test".into(),
            adjustment: Adjustment {
                param: Param::FaderDb { channel: 1 },
                from: 0.0,
                to,
                reason: "r".into(),
                expected_effect: "e".into(),
                confidence,
                risk,
            },
        }
    }

    #[test]
    fn monitor_only_never_applies_and_assisted_only_suggests() {
        let sc = SafetyController::new(Limits::default());
        let recs = vec![rec("a", 0.9, Risk::Low, -1.0)];
        let d = decide(Mode::MonitorOnly, recs.clone(), &sc, 0);
        assert!(d.apply.is_empty());
        assert_eq!(d.suggest.len(), 1);
        let d = decide(Mode::Assisted, recs, &sc, 0);
        assert!(d.apply.is_empty());
        assert_eq!(d.suggest.len(), 1);
        assert!(Mode::Assisted.needs_approval());
        assert!(!Mode::Autonomous.needs_approval());
    }

    #[test]
    fn autonomous_applies_confident_proposals_and_drops_low_confidence() {
        let sc = SafetyController::new(Limits::default());
        let recs = vec![rec("hi", 0.9, Risk::Low, -1.0), rec("lo", 0.3, Risk::Low, -2.0)];
        let d = decide(Mode::Autonomous, recs, &sc, 0);
        assert_eq!(d.apply.len(), 1);
        assert_eq!(d.apply[0].adjustment.confidence, 0.9);
        assert_eq!(d.dropped.len(), 1);
        assert!(d.dropped[0].1.contains("confidence"));
    }

    #[test]
    fn live_mode_is_limited_to_one_small_change_per_cycle() {
        let sc = SafetyController::new(Limits::default());
        let recs = vec![
            rec("a", 0.9, Risk::Low, -1.0),
            rec("b", 0.95, Risk::Low, -2.0),
            rec("c", 0.9, Risk::High, -1.0),
        ];
        let d = decide(Mode::LivePerformance, recs, &sc, 0);
        assert_eq!(d.apply.len(), 1, "only one change per cycle");
        assert!(d.dropped.iter().any(|(t, r)| t.contains("c") && r.contains("high-risk")));
    }

    #[test]
    fn emergency_only_reduces_level_and_still_obeys_confidence_floor() {
        let sc = SafetyController::new(Limits::default());
        let up = rec("raise", 0.9, Risk::Low, 2.0);
        let down = rec("lower", 0.6, Risk::Medium, -2.0);
        let d = decide(Mode::EmergencyProtection, vec![up, down], &sc, 0);
        assert_eq!(d.apply.len(), 1);
        assert_eq!(d.apply[0].title, "lower title");
        assert_eq!(d.dropped.len(), 1);
        assert!(d.dropped[0].1.contains("level-reducing"));
    }

    #[test]
    fn safety_veto_and_per_cycle_cap_are_enforced() {
        // Step limit of 0.5 dB rejects a -2 dB move even in autonomous mode.
        let sc = SafetyController::new(Limits { max_fader_step_db: 0.5, ..Default::default() });
        let recs = vec![rec("a", 0.9, Risk::Low, -2.0)];
        let d = decide(Mode::Autonomous, recs, &sc, 0);
        assert!(d.apply.is_empty());
        assert!(d.dropped[0].1.starts_with("safety:"));

        let sc = SafetyController::new(Limits::default());
        let many = (0..6).map(|i| rec(&format!("r{i}"), 0.9, Risk::Low, -1.0)).collect();
        let d = decide(Mode::Autonomous, many, &sc, 0);
        assert_eq!(d.apply.len(), 3, "autonomous cycle cap");
        assert!(d.dropped.iter().any(|(_, r)| r.contains("cap")));
    }
}
