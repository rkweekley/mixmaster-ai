//! Safety controller: the only path from an AI proposal to the console.
//!
//! No model output reaches OSC directly. Every change is a typed [`Adjustment`]
//! whose parameter is drawn from a fixed [`Param`] enum — phantom power, input
//! routing, output routing, clock and firmware are deliberately unrepresentable
//! (spec §20) — and must pass [`SafetyController::check`] before execution.
//! Applied changes are journaled with their previous value so they can be undone.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};

/// Parameters the AI is allowed to touch. Anything outside this enum (phantom
/// power, routing, clock, firmware) cannot be expressed as an [`Adjustment`],
/// so it can never be sent to the console.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Param {
    /// Input channel fader in dB (-89.5 .. +10).
    FaderDb { channel: u8 },
    /// Main LR fader in dB.
    MasterDb,
    /// Channel high-pass filter corner in Hz.
    HpfHz { channel: u8 },
    /// Channel 4-band EQ gain in dB.
    EqGain { channel: u8, band: u8 },
    /// Channel 4-band EQ frequency in Hz.
    EqFreq { channel: u8, band: u8 },
    /// Channel 4-band EQ Q.
    EqQ { channel: u8, band: u8 },
    /// Channel compressor threshold in dB.
    CompThreshold { channel: u8 },
    /// Channel compressor ratio (1..20).
    CompRatio { channel: u8 },
    /// Channel gate threshold in dB (-80..0).
    GateThreshold { channel: u8 },
    /// Channel gate range in dB (0..60).
    GateRange { channel: u8 },
    /// Channel dynamics makeup gain in dB (0..max_dyn_gain_db).
    DynGain { channel: u8 },
    /// FX return fader in dB.
    FxReturnDb { fx: u8 },
    /// Bus send level in dB.
    SendDb { channel: u8, bus: u8 },
    /// Bus fader in dB.
    BusFaderDb { bus: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    ChannelFader,
    Main,
    Hpf,
    EqGain,
    EqFreq,
    EqQ,
    Comp,
    GateThr,
    GateRange,
    DynGain,
    FxReturn,
    Send,
    BusFader,
}

impl Param {
    /// Rate-limit slot: one physical control on the console.
    pub fn slot(&self) -> (Family, u16) {
        match *self {
            Param::FaderDb { channel } => (Family::ChannelFader, channel as u16),
            Param::MasterDb => (Family::Main, 0),
            Param::HpfHz { channel } => (Family::Hpf, channel as u16),
            Param::EqGain { channel, band } => (Family::EqGain, (channel as u16) * 8 + band as u16),
            Param::EqFreq { channel, band } => (Family::EqFreq, (channel as u16) * 8 + band as u16),
            Param::EqQ { channel, band } => (Family::EqQ, (channel as u16) * 8 + band as u16),
            Param::CompThreshold { channel } => (Family::Comp, channel as u16),
            Param::CompRatio { channel } => (Family::Comp, channel as u16),
            Param::GateThreshold { channel } => (Family::GateThr, channel as u16),
            Param::GateRange { channel } => (Family::GateRange, channel as u16),
            Param::DynGain { channel } => (Family::DynGain, channel as u16),
            Param::FxReturnDb { fx } => (Family::FxReturn, fx as u16),
            Param::SendDb { channel, bus } => (Family::Send, (channel as u16) * 16 + bus as u16),
            Param::BusFaderDb { bus } => (Family::BusFader, bus as u16),
        }
    }

    /// True for fader-style controls whose cumulative auto-move is capped.
    pub fn is_fader(&self) -> bool {
        matches!(
            self,
            Param::FaderDb { .. } | Param::MasterDb | Param::BusFaderDb { .. } | Param::SendDb { .. } | Param::FxReturnDb { .. }
        )
    }

    pub fn label(&self) -> String {
        match *self {
            Param::FaderDb { channel } => format!("Channel {channel} fader"),
            Param::MasterDb => "Main LR fader".into(),
            Param::HpfHz { channel } => format!("Channel {channel} HPF"),
            Param::EqGain { channel, band } | Param::EqFreq { channel, band } | Param::EqQ { channel, band } => {
                format!("Channel {channel} EQ band {}", band + 1)
            }
            Param::CompThreshold { channel } => format!("Channel {channel} compressor threshold"),
            Param::CompRatio { channel } => format!("Channel {channel} compressor ratio"),
            Param::GateThreshold { channel } => format!("Channel {channel} gate threshold"),
            Param::GateRange { channel } => format!("Channel {channel} gate range"),
            Param::DynGain { channel } => format!("Channel {channel} makeup gain"),
            Param::FxReturnDb { fx } => format!("FX return {} level", fx + 1),
            Param::SendDb { channel, bus } => format!("Channel {channel} -> Bus {} send", bus + 1),
            Param::BusFaderDb { bus } => format!("Bus {} fader", bus + 1),
        }
    }
}

/// How disruptive a change is. Low = tonal shaping; Medium = audible level
/// change; High = a move that could expose or hide a source (still within limits).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Risk {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Adjustment {
    pub param: Param,
    pub from: f32,
    pub to: f32,
    pub reason: String,
    pub expected_effect: String,
    /// 0..1 confidence from the rule or model that produced it.
    pub confidence: f32,
    pub risk: Risk,
}

/// Verification engine outcome for a recorded adjustment (spec §10 layer 7).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Verification {
    pub verified_ms: u64,
    pub success: bool,
    /// What was measured before/after (e.g. "peak -0.4 dBFS -> -2.4 dBFS").
    pub note: String,
}

impl Adjustment {
    /// Signed magnitude of the move in the parameter's unit.
    pub fn delta(&self) -> f32 {
        self.to - self.from
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    /// Largest single fader move the AI may make, in dB.
    pub max_fader_step_db: f32,
    /// Total dB an automated fader may move away from where the operator left it.
    pub max_fader_total_db: f32,
    /// Largest single EQ gain move (an absolute bound is applied separately).
    pub max_eq_step_db: f32,
    pub max_eq_boost_db: f32,
    pub max_eq_cut_db: f32,
    /// Largest EQ frequency change as a ratio (2.0 = one octave).
    pub max_eq_freq_ratio: f32,
    pub max_hpf_hz: f32,
    pub max_comp_ratio: f32,
    /// Largest dynamics makeup-gain boost the AI may make, in dB.
    pub max_dyn_gain_db: f32,
    /// Proposals below this confidence are never applied automatically.
    pub min_confidence: f32,
    /// Minimum gap between touches of the same control.
    pub min_interval_ms: u64,
    /// Touches allowed per control per rolling minute.
    pub max_per_slot_per_min: usize,
    /// Touches allowed across the console per rolling minute.
    pub max_per_min: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_fader_step_db: 3.0,
            max_fader_total_db: 12.0,
            max_eq_step_db: 3.0,
            max_eq_boost_db: 6.0,
            max_eq_cut_db: -9.0,
            max_eq_freq_ratio: 2.0,
            max_hpf_hz: 250.0,
            max_comp_ratio: 8.0,
            max_dyn_gain_db: 6.0,
            min_confidence: 0.4,
            min_interval_ms: 700,
            max_per_slot_per_min: 6,
            max_per_min: 20,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Denial {
    NonFinite,
    OutOfRange { value: f32, min: f32, max: f32 },
    StepTooLarge { delta: f32, limit: f32 },
    CumulativeTooLarge { total: f32, limit: f32 },
    ConfidenceTooLow { confidence: f32, min: f32 },
    TooSoon { wait_ms: u64 },
    SlotRateLimited { in_window: usize, limit: usize },
    GlobalRateLimited { in_window: usize, limit: usize },
}

impl std::fmt::Display for Denial {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Denial::NonFinite => write!(f, "value is not finite"),
            Denial::OutOfRange { value, min, max } => write!(f, "{value:.2} outside {min:.2}..{max:.2}"),
            Denial::StepTooLarge { delta, limit } => write!(f, "step {delta:.2} exceeds {limit:.2}"),
            Denial::CumulativeTooLarge { total, limit } => write!(f, "cumulative {total:.2} exceeds {limit:.2}"),
            Denial::ConfidenceTooLow { confidence, min } => write!(f, "confidence {confidence:.2} below {min:.2}"),
            Denial::TooSoon { wait_ms } => write!(f, "control touched too recently ({wait_ms} ms early)"),
            Denial::SlotRateLimited { in_window, limit } => write!(f, "{in_window} touches in 60 s exceeds {limit} for this control"),
            Denial::GlobalRateLimited { in_window, limit } => write!(f, "{in_window} touches in 60 s exceeds {limit} total"),
        }
    }
}

impl std::error::Error for Denial {}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JournalEntry {
    pub applied_ms: u64,
    pub adjustment: Adjustment,
    pub undone: bool,
    /// Filled in once the verification loop has measured the result.
    pub verification: Option<Verification>,
}

#[derive(Debug, Clone)]
pub struct SafetyController {
    pub limits: Limits,
    journal: Vec<JournalEntry>,
    /// Cumulative automated fader delta (dB) per slot since baseline.
    cumulative: HashMap<(Family, u16), f32>,
    /// Timestamps of applied touches per slot and globally.
    slot_times: HashMap<(Family, u16), VecDeque<u64>>,
    all_times: VecDeque<u64>,
}

impl SafetyController {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            journal: Vec::new(),
            cumulative: HashMap::new(),
            slot_times: HashMap::new(),
            all_times: VecDeque::new(),
        }
    }

    pub fn journal(&self) -> &[JournalEntry] {
        &self.journal
    }

    /// Absolute allowed range for a parameter.
    pub fn range(&self, p: &Param) -> (f32, f32) {
        let l = &self.limits;
        match *p {
            Param::FaderDb { .. } | Param::MasterDb | Param::BusFaderDb { .. } | Param::SendDb { .. } | Param::FxReturnDb { .. } => (-89.5, 10.0),
            Param::HpfHz { .. } => (20.0, l.max_hpf_hz),
            Param::EqGain { .. } => (l.max_eq_cut_db, l.max_eq_boost_db),
            Param::EqFreq { .. } => (20.0, 20000.0),
            Param::EqQ { .. } => (0.3, 10.0),
            Param::CompThreshold { .. } => (-60.0, 0.0),
            Param::CompRatio { .. } => (1.0, l.max_comp_ratio),
            Param::GateThreshold { .. } => (-80.0, 0.0),
            Param::GateRange { .. } => (0.0, 60.0),
            Param::DynGain { .. } => (0.0, l.max_dyn_gain_db),
        }
    }

    /// Validate a proposal without recording it. Returns the denial reason if unsafe.
    pub fn check(&self, adj: &Adjustment, now_ms: u64) -> Result<(), Denial> {
        let l = &self.limits;
        if !adj.from.is_finite() || !adj.to.is_finite() || !adj.confidence.is_finite() {
            return Err(Denial::NonFinite);
        }
        if adj.confidence < l.min_confidence {
            return Err(Denial::ConfidenceTooLow { confidence: adj.confidence, min: l.min_confidence });
        }
        let (min, max) = self.range(&adj.param);
        if adj.to < min || adj.to > max {
            return Err(Denial::OutOfRange { value: adj.to, min, max });
        }

        let delta = adj.delta();
        match adj.param {
            Param::FaderDb { .. } | Param::MasterDb | Param::BusFaderDb { .. } | Param::SendDb { .. } | Param::FxReturnDb { .. } => {
                if delta.abs() > l.max_fader_step_db {
                    return Err(Denial::StepTooLarge { delta, limit: l.max_fader_step_db });
                }
                let slot = adj.param.slot();
                // Cumulative auto-move is measured against the operator's baseline,
                // which is the `from` value of the first automated move on this slot.
                let prev_total = self.cumulative.get(&slot).copied().unwrap_or(0.0);
                let new_total = prev_total + delta;
                if new_total.abs() > l.max_fader_total_db {
                    return Err(Denial::CumulativeTooLarge { total: new_total, limit: l.max_fader_total_db });
                }
            }
            Param::EqGain { .. } => {
                if delta.abs() > l.max_eq_step_db {
                    return Err(Denial::StepTooLarge { delta, limit: l.max_eq_step_db });
                }
            }
            Param::GateThreshold { .. } | Param::GateRange { .. } | Param::DynGain { .. } => {
                if delta.abs() > l.max_eq_step_db {
                    return Err(Denial::StepTooLarge { delta, limit: l.max_eq_step_db });
                }
            }
            Param::EqFreq { .. } => {
                let ratio = (adj.to.max(1.0) / adj.from.max(1.0)).max(adj.from.max(1.0) / adj.to.max(1.0));
                if ratio > l.max_eq_freq_ratio {
                    return Err(Denial::StepTooLarge { delta: ratio, limit: l.max_eq_freq_ratio });
                }
            }
            Param::HpfHz { .. } | Param::EqQ { .. } | Param::CompThreshold { .. } | Param::CompRatio { .. } => {}
        }

        // Rate limits over a rolling 60 s window.
        let window_start = now_ms.saturating_sub(60_000);
        if let Some(times) = self.slot_times.get(&adj.param.slot()) {
            if let Some(&last) = times.back() {
                if now_ms < last + l.min_interval_ms {
                    return Err(Denial::TooSoon { wait_ms: last + l.min_interval_ms - now_ms });
                }
            }
            let in_window = times.iter().filter(|&&t| t > window_start).count();
            if in_window >= l.max_per_slot_per_min {
                return Err(Denial::SlotRateLimited { in_window, limit: l.max_per_slot_per_min });
            }
        }
        let global = self.all_times.iter().filter(|&&t| t > window_start).count();
        if global >= l.max_per_min {
            return Err(Denial::GlobalRateLimited { in_window: global, limit: l.max_per_min });
        }
        Ok(())
    }

    /// Validate an operator-initiated manual change. It is still restricted to
    /// the typed [`Param`] enum and the parameter's absolute safe range (so
    /// phantom power/routing/etc. remain unrepresentable), but the AI's
    /// rate limits and step budgets do not apply to the human at the desk.
    pub fn check_operator(&self, adj: &Adjustment) -> Result<(), Denial> {
        // Only the requested value must be finite. `from` comes from the live
        // console and can legitimately be -∞ (a channel fader parked at the
        // bottom); that must never block an operator moving it.
        if !adj.to.is_finite() {
            return Err(Denial::NonFinite);
        }
        let (min, max) = self.range(&adj.param);
        if adj.to < min || adj.to > max {
            return Err(Denial::OutOfRange { value: adj.to, min, max });
        }
        Ok(())
    }

    /// Validate and journal an adjustment. Must be called only after `check` passed
    /// and the console write was acknowledged.
    pub fn record(&mut self, adj: Adjustment, now_ms: u64) {
        let slot = adj.param.slot();
        if adj.param.is_fader() {
            *self.cumulative.entry(slot).or_insert(0.0) += adj.delta();
        }
        self.slot_times.entry(slot).or_default().push_back(now_ms);
        self.all_times.push_back(now_ms);
        self.journal.push(JournalEntry { applied_ms: now_ms, adjustment: adj, undone: false, verification: None });
    }

    /// Inverse of the most recent un-undone adjustment, if any.
    pub fn undo_last(&mut self) -> Option<Adjustment> {
        let entry = self.journal.iter_mut().rev().find(|e| !e.undone)?;
        entry.undone = true;
        let a = &entry.adjustment;
        let slot = a.param.slot();
        if a.param.is_fader() {
            if let Some(total) = self.cumulative.get_mut(&slot) {
                *total -= a.delta();
            }
        }
        Some(Adjustment {
            param: a.param,
            from: a.to,
            to: a.from,
            reason: format!("Undo: {}", a.reason),
            expected_effect: "Restore previous setting".into(),
            confidence: 1.0,
            risk: a.risk,
        })
    }

    /// Inverses of every un-undone adjustment, newest first.
    pub fn undo_all(&mut self) -> Vec<Adjustment> {
        let mut out = Vec::new();
        while let Some(a) = self.undo_last() {
            out.push(a);
        }
        out
    }

    /// Latest journal entry awaiting verification, if it has not been verified yet.
    pub fn latest_unverified(&self) -> Option<usize> {
        self.journal.iter().enumerate().rev().find(|(_, e)| !e.undone && e.verification.is_none()).map(|(i, _)| i)
    }

    /// Attach the verification outcome to a journal entry.
    pub fn set_verification(&mut self, index: usize, verification: Verification) -> bool {
        match self.journal.get_mut(index) {
            Some(e) => {
                e.verification = Some(verification);
                true
            }
            None => false,
        }
    }

    /// Number of adjustments still in effect.
    pub fn active_count(&self) -> usize {
        self.journal.iter().filter(|e| !e.undone).count()
    }

    /// Net automated fader offset on a slot.
    pub fn cumulative_db(&self, slot: (Family, u16)) -> f32 {
        self.cumulative.get(&slot).copied().unwrap_or(0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn adj(param: Param, from: f32, to: f32) -> Adjustment {
        Adjustment {
            param,
            from,
            to,
            reason: "test".into(),
            expected_effect: "test".into(),
            confidence: 0.9,
            risk: Risk::Low,
        }
    }

    #[test]
    fn operator_move_allowed_from_silence_fader() {
        let sc = SafetyController::new(Limits::default());
        let a = adj(Param::FaderDb { channel: 7 }, f32::NEG_INFINITY, -10.0);
        assert!(sc.check_operator(&a).is_ok());
        let mut b = a.clone();
        b.to = f32::NAN;
        assert_eq!(sc.check_operator(&b), Err(Denial::NonFinite));
    }

    #[test]
    fn rejects_non_finite_and_low_confidence() {
        let sc = SafetyController::new(Limits::default());
        let mut a = adj(Param::FaderDb { channel: 1 }, 0.0, 1.0);
        a.to = f32::NAN;
        assert_eq!(sc.check(&a, 0), Err(Denial::NonFinite));
        let mut b = adj(Param::FaderDb { channel: 1 }, 0.0, 1.0);
        b.confidence = 0.2;
        assert!(matches!(sc.check(&b, 0), Err(Denial::ConfidenceTooLow { .. })));
    }

    #[test]
    fn enforces_step_range_and_cumulative_limits() {
        let sc = SafetyController::new(Limits::default());
        // One move bigger than 3 dB is denied.
        assert!(matches!(
            sc.check(&adj(Param::FaderDb { channel: 2 }, 0.0, -4.0), 0),
            Err(Denial::StepTooLarge { .. })
        ));
        // Target above +10 dB fader ceiling is denied.
        assert!(matches!(
            sc.check(&adj(Param::MasterDb, 9.0, 10.5), 0),
            Err(Denial::OutOfRange { .. })
        ));
        // EQ gain absolute bounds (boost +6, cut -9) are independent of step limit.
        assert!(matches!(
            sc.check(&adj(Param::EqGain { channel: 2, band: 1 }, 4.0, 7.0), 0),
            Err(Denial::OutOfRange { .. })
        ));
        // Cumulative fader moves are capped at 12 dB.
        let mut sc = SafetyController::new(Limits::default());
        let slot = Param::FaderDb { channel: 5 }.slot();
        let mut now = 0;
        for _ in 0..4 {
            let a = adj(Param::FaderDb { channel: 5 }, 0.0, 3.0);
            assert!(sc.check(&a, now).is_ok());
            sc.record(a, now);
            now += 10_000;
        }
        assert!((sc.cumulative_db(slot) - 12.0).abs() < 1e-4);
        let extra = adj(Param::FaderDb { channel: 5 }, 0.0, 1.0);
        assert!(matches!(
            sc.check(&extra, now),
            Err(Denial::CumulativeTooLarge { .. })
        ));
    }

    #[test]
    fn rate_limits_same_control_and_global_rate() {
        // Too soon check is time-based after recording.
        let mut sc = SafetyController::new(Limits { max_per_slot_per_min: 2, ..Limits::default() });
        let a = adj(Param::EqGain { channel: 3, band: 0 }, 0.0, 1.0);
        sc.record(a.clone(), 1_000);
        assert!(matches!(sc.check(&a, 1_200), Err(Denial::TooSoon { .. })));
        assert!(sc.check(&a, 2_000).is_ok());
        sc.record(a.clone(), 2_000);
        // 2 touches within the minute already -> third denied until the window passes.
        assert!(matches!(sc.check(&a, 9_000), Err(Denial::SlotRateLimited { .. })));
        assert!(sc.check(&a, 65_000).is_ok());
    }

    #[test]
    fn undo_restores_previous_value_and_frees_cumulative_budget() {
        let mut sc = SafetyController::new(Limits::default());
        let a = adj(Param::FaderDb { channel: 4 }, -2.0, -5.0);
        assert!(sc.check(&a, 0).is_ok());
        sc.record(a, 0);
        assert_eq!(sc.active_count(), 1);
        let undo = sc.undo_last().expect("undo");
        assert_eq!(undo.param, Param::FaderDb { channel: 4 });
        assert_eq!(undo.from, -5.0);
        assert_eq!(undo.to, -2.0);
        assert_eq!(sc.active_count(), 0);
        assert_eq!(sc.cumulative_db(Param::FaderDb { channel: 4 }.slot()), 0.0);
        assert!(sc.undo_last().is_none());
    }

    #[test]
    fn undo_all_walks_back_newest_first() {
        let mut sc = SafetyController::new(Limits::default());
        let a1 = adj(Param::FaderDb { channel: 1 }, 0.0, -2.0);
        let a2 = adj(Param::HpfHz { channel: 1 }, 80.0, 120.0);
        sc.record(a1, 0);
        sc.record(a2, 1_000);
        let all = sc.undo_all();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].param, Param::HpfHz { channel: 1 });
        assert_eq!(all[1].param, Param::FaderDb { channel: 1 });
        assert_eq!(sc.active_count(), 0);
    }

    #[test]
    fn parametric_eq_frequency_moves_are_capped_at_one_octave() {
        let sc = SafetyController::new(Limits::default());
        assert!(matches!(
            sc.check(&adj(Param::EqFreq { channel: 1, band: 2 }, 1_000.0, 3_000.0), 0),
            Err(Denial::StepTooLarge { .. })
        ));
        assert!(sc.check(&adj(Param::EqFreq { channel: 1, band: 2 }, 1_000.0, 1_800.0), 0).is_ok());
    }
}
