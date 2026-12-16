//! Closed-loop mixing pipeline: OBSERVE -> ANALYZE -> DECIDE -> APPLY -> VERIFY -> LEARN.
//!
//! [`Pipeline::cycle`] is synchronous and transport-agnostic: it reads the console
//! state through [`Console`], pushes proposals through the safety controller and
//! the active mode policy, applies approved changes, journals them, and verifies
//! the previous cycle's change against the fresh analysis — reverting it when the
//! measurements got worse. The first autonomous cycle stores a baseline snapshot
//! before anything is changed.

use brain::{
    classify, evaluate, generate, Adjustment, ChannelSnapshot, Denial, Limits, MixHealth, Param,
    Recommendation, Role, SafetyController, Verification,
};
use engine::Mode;
use dsp::{ChannelAnalysis, ChannelAnalyzer, StereoAnalysis, StereoAnalyzer};
use store::{RuleStats, Store};
use x32::model::ConsoleState;
use x32::osc::{Message, Value};

/// Something the pipeline can mix: a console whose state it can read and write.
pub trait Console {
    fn state(&self) -> &ConsoleState;
    fn apply(&mut self, messages: &[(String, Value)]) -> Result<(), String>;
}

/// In-process console adapter: applies OSC messages through the same parser the
/// real link and the simulator use. Used for tests and offline rehearsal.
pub struct InProcessConsole {
    pub state: ConsoleState,
}

impl InProcessConsole {
    pub fn new(state: ConsoleState) -> Self {
        Self { state }
    }
}

impl Console for InProcessConsole {
    fn state(&self) -> &ConsoleState {
        &self.state
    }

    fn apply(&mut self, messages: &[(String, Value)]) -> Result<(), String> {
        for (addr, val) in messages {
            let msg = Message::with(addr.clone(), vec![val.clone()]);
            if !x32::params::apply_osc(&mut self.state, &msg) {
                return Err(format!("console rejected {addr}"));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct AppliedChange {
    pub rule: String,
    pub title: String,
    pub adjustment: Adjustment,
    pub messages: Vec<(String, Value)>,
}

#[derive(Debug, Clone)]
pub struct CycleReport {
    pub health: MixHealth,
    pub decision: engine::Decision,
    pub applied: Vec<AppliedChange>,
    /// Verification of the change made in the previous cycle, if one was pending.
    pub verification: Option<Verification>,
    /// Set when a regression was detected and the previous change was undone.
    pub reverted: Option<String>,
    pub console_error: Option<String>,
}

struct Pending {
    channel: Option<u8>,
    rule: String,
    adjustment: Adjustment,
    before: Option<ChannelAnalysis>,
    before_stereo: Option<StereoAnalysis>,
    store_id: i64,
}

pub struct Pipeline {
    pub mode: Mode,
    pub safety: SafetyController,
    pub store: Store,
    analyzers: std::collections::BTreeMap<u8, ChannelAnalyzer>,
    stereo: Option<StereoAnalyzer>,
    role_overrides: std::collections::HashMap<u8, Role>,
    pending: Option<Pending>,
    pub last_report: Option<CycleReport>,
    /// Latest measured analysis for each channel, refreshed by [`Pipeline::cycle`].
    last_analyses: std::collections::BTreeMap<u8, ChannelAnalysis>,
    last_stereo: Option<StereoAnalysis>,
    last_roles: std::collections::HashMap<u8, Role>,
    /// Latest network-side meter frame (`/meters/1`), used as the signal
    /// source for channels with no captured audio.
    meter_levels: Vec<x32::meters::MeterLevel>,
}

impl Pipeline {
    pub fn new(mode: Mode, store: Store, limits: Limits) -> Self {
        Self {
            mode,
            safety: SafetyController::new(limits),
            store,
            analyzers: Default::default(),
            stereo: None,
            role_overrides: Default::default(),
            pending: None,
            last_report: None,
            last_analyses: Default::default(),
            last_stereo: None,
            last_roles: Default::default(),
            meter_levels: Vec::new(),
        }
    }

    /// Supply the latest console meter levels. Passing an empty slice marks the
    /// meter stream stale so meter-derived analyses disappear next cycle.
    pub fn push_meter_levels(&mut self, levels: Vec<x32::meters::MeterLevel>) {
        self.meter_levels = levels;
    }

    /// Per-channel analysis from the most recent cycle (for the UI meters,
    /// spectrum and channel detail views — the same numbers the rules saw).
    pub fn last_analyses(&self) -> &std::collections::BTreeMap<u8, ChannelAnalysis> {
        &self.last_analyses
    }

    /// Stereo analysis of Main LR from the most recent cycle, if a stereo feed
    /// (capture strips 33/34) is connected.
    pub fn last_stereo(&self) -> Option<&StereoAnalysis> {
        self.last_stereo.as_ref()
    }

    /// Role used for each channel in the most recent cycle.
    pub fn last_roles(&self) -> &std::collections::HashMap<u8, Role> {
        &self.last_roles
    }

    /// Drop measured audio state (analyzers, verification pending, cached
    /// analyses) when capture/console links change. The journal and the safety
    /// controller's active adjustments are intentionally kept.
    pub fn reset_measurements(&mut self) {
        self.analyzers.clear();
        self.stereo = None;
        self.last_analyses.clear();
        self.meter_levels.clear();
        self.last_stereo = None;
        self.last_roles.clear();
        self.pending = None;
        self.last_report = None;
    }

    /// Operator pins a channel's role, overriding the automatic classification.
    pub fn set_role_override(&mut self, channel: u8, role: Role) {
        self.role_overrides.insert(channel, role);
    }

    /// Drop PCM-derived analyzers (used when capture is configured but its
    /// frames have stopped) while keeping the network meter path alive.
    pub fn clear_audio_analyzers(&mut self) {
        self.analyzers.clear();
        self.stereo = None;
        self.last_stereo = None;
    }

    /// Feed one block of mono samples for a 1-based input channel.
    pub fn push_audio(&mut self, channel: u8, samples: &[f32], sr: f32) {
        let an = self.analyzers.entry(channel).or_insert_with(|| ChannelAnalyzer::new(channel, sr));
        an.push(samples);
    }

    /// Feed one block of main-LR stereo samples.
    pub fn push_stereo(&mut self, left: &[f32], right: &[f32]) {
        let sa = self.stereo.get_or_insert_with(StereoAnalyzer::new);
        sa.push(left, right);
    }

    fn snapshot_for(console: &ConsoleState, channel: u8, a: ChannelAnalysis, role: Role) -> ChannelSnapshot {
        let mut snap = ChannelSnapshot::new(a, role);
        if let Some(ch) = console.channels.get((channel as usize).saturating_sub(1)) {
            // `ChannelAnalysis` already reflects what the room hears, so the
            // console's dB value is only used when it has been synced; keep it.
            snap.fader_db = ch.db;
            snap.hpf_hz = ch.hpf_hz;
            snap.hpf_on = ch.hpf_on;
            for i in 0..4 {
                if let Some(b) = ch.eq.get(i) {
                    snap.eq_gain_db[i] = b.gain;
                    snap.eq_freq_hz[i] = b.freq;
                }
            }
        }
        snap
    }

    /// One full cycle. `now_ms` is supplied by the caller (clock-independent tests).
    pub fn cycle(&mut self, console: &mut impl Console, now_ms: u64, max_recs: usize) -> CycleReport {
        // ---- OBSERVE + ANALYZE --------------------------------------------
        let mut analyses: Vec<(u8, ChannelAnalysis)> = Vec::new();
        for (ch, an) in self.analyzers.iter_mut() {
            let a = an.analyze();
            analyses.push((*ch, a));
        }
        // No captured audio on a channel (no USB card / remote host / silent
        // capture) but the console's `/meters/1` frame carries live levels:
        // derive peak/RMS/clipping analysis from the network so headroom and
        // clipping rules still run. Audio analysis always wins when active.
        for lvl in &self.meter_levels {
            let peak = lvl.peak.max(0.0);
            let has_active_audio = analyses
                .iter()
                .any(|(c, a)| *c == lvl.channel && a.active);
            if has_active_audio {
                continue;
            }
            let rms = lvl.rms.max(0.0);
            let rms_db = if rms > 0.0 {
                (20.0 * rms.log10()).max(dsp::DB_FLOOR)
            } else {
                dsp::DB_FLOOR
            };
            let peak_db = if peak > 0.0 {
                (20.0 * peak.log10()).max(dsp::DB_FLOOR)
            } else {
                dsp::DB_FLOOR
            };
            let clipping = peak >= 1.0;
            let a = ChannelAnalysis::from_meter(lvl.channel, rms_db, peak_db, clipping);
            analyses.retain(|(c, _)| *c != lvl.channel);
            analyses.push((lvl.channel, a));
        }
        analyses.sort_by_key(|(c, _)| *c);

        let stereo_now = self.stereo.as_mut().map(|s| s.analyze());
        self.last_analyses = analyses.iter().map(|(ch, a)| (*ch, a.clone())).collect();
        self.last_stereo = stereo_now.clone();

        // ---- VERIFY the previous cycle's change ---------------------------
        let mut verification: Option<Verification> = None;
        let mut reverted: Option<String> = None;
        if let Some(p) = self.pending.take() {
            let outcome = match (p.channel, &p.before, stereo_now.as_ref(), p.before_stereo.as_ref()) {
                (Some(ch), Some(before), _, _) => analyses
                    .iter()
                    .find(|(c, _)| *c == ch)
                    .map(|(_, after)| engine::verify_channel(&p.rule, &p.adjustment, before, after, now_ms)),
                (None, _, Some(after), Some(before)) => Some(engine::verify_master(&p.rule, before, after, now_ms)),
                _ => None,
            };
            if let Some(o) = outcome {
                self.store
                    .set_verification(p.store_id, now_ms, o.verification.success, &o.verification.note)
                    .ok();
                verification = Some(o.verification.clone());
                if o.revert {
                    // Undo the most recent applied adjustment and write the old value back.
                    if let Some(undo) = self.safety.undo_last() {
                        let msgs = engine::param_messages(&undo.param, undo.to);
                        let res = console.apply(&msgs);
                        self.store.mark_reverted(p.store_id).ok();
                        reverted = Some(format!(
                            "{}{}",
                            o.verification.note,
                            match res {
                                Ok(()) => " — reverted.".to_string(),
                                Err(e) => format!(" — revert write failed: {e}"),
                            }
                        ));
                    }
                }
            }
        }

        // ---- DECIDE --------------------------------------------------------
        let snapshots: Vec<(u8, ChannelSnapshot)> = analyses
            .iter()
            .map(|(ch, a)| {
                let role = self.role_overrides.get(ch).copied().unwrap_or_else(|| classify(a).role);
                (*ch, Self::snapshot_for(console.state(), *ch, a.clone(), role))
            })
            .collect();
        self.last_roles = analyses
            .iter()
            .map(|(ch, a)| {
                let role = self.role_overrides.get(ch).copied().unwrap_or_else(|| classify(a).role);
                (*ch, role)
            })
            .collect();
        let health = evaluate(
            &analyses.iter().map(|(_, a)| a.clone()).collect::<Vec<_>>(),
            stereo_now.as_ref(),
        );
        let recs: Vec<Recommendation> = generate(&snapshots, stereo_now.as_ref(), &self.safety, now_ms, max_recs);
        // Learn from the outcome of past verified adjustments before deciding.
        let recs = Self::learned_bias(recs, &self.store.rule_stats().unwrap_or_default());
        let decision = engine::decide(self.mode, recs, &self.safety, now_ms);

        // ---- APPLY ---------------------------------------------------------
        let mut applied = Vec::new();
        let mut console_error = None;
        // If this cycle reverted the previous change, do not apply anything new:
        // the fresh analysis is unreliable while the fix is being unwound and the
        // operator should get a chance to see the revert first.
        if !decision.apply.is_empty() && self.mode.may_apply() && reverted.is_none() {
            // Record the operator's starting point once, before any autonomous change.
            if self.store.latest_snapshot("baseline").ok().flatten().is_none() {
                if let Ok(data) = serde_json::to_value(console.state()) {
                    self.store.baseline_snapshot(now_ms, &data).ok();
                }
            }
            let mut last_pending: Option<Pending> = None;
            for r in &decision.apply {
                let msgs = engine::param_messages(&r.adjustment.param, r.adjustment.to);
                if msgs.is_empty() {
                    console_error = Some(format!("no OSC mapping for {:?}", r.adjustment.param));
                    continue;
                }
                match console.apply(&msgs) {
                    Ok(()) => {
                        self.safety.record(r.adjustment.clone(), now_ms);
                        let channel = match r.adjustment.param {
                            Param::FaderDb { channel }
                            | Param::HpfHz { channel }
                            | Param::EqGain { channel, .. }
                            | Param::EqFreq { channel, .. }
                            | Param::EqQ { channel, .. }
                            | Param::CompThreshold { channel }
                            | Param::CompRatio { channel }
                            | Param::GateThreshold { channel }
                            | Param::GateRange { channel }
                            | Param::DynGain { channel }
                            | Param::SendDb { channel, .. } => Some(channel),
                            Param::MasterDb | Param::BusFaderDb { .. } | Param::FxReturnDb { .. } => None,
                        };
                        let store_id = self
                            .store
                            .log_adjustment(now_ms, channel, &r.rule, &r.adjustment)
                            .unwrap_or(0);
                        let before = channel.and_then(|ch| analyses.iter().find(|(c, _)| *c == ch).map(|(_, a)| a.clone()));
                        last_pending = Some(Pending {
                            channel,
                            rule: r.rule.clone(),
                            adjustment: r.adjustment.clone(),
                            before,
                            before_stereo: if channel.is_none() { stereo_now.clone() } else { None },
                            store_id,
                        });
                        applied.push(AppliedChange {
                            rule: r.rule.clone(),
                            title: r.title.clone(),
                            adjustment: r.adjustment.clone(),
                            messages: msgs,
                        });
                    }
                    Err(e) => {
                        console_error = Some(e);
                    }
                }
            }
            // Track only the last applied change for verification: if several are
            // applied at once, the next cycle verifies the newest and the rest stay
            // in the journal for reference.
            self.pending = last_pending;
        }

        let report = CycleReport {
            health,
            decision,
            applied,
            verification,
            reverted,
            console_error,
        };
        self.last_report = Some(report.clone());
        report
    }

    /// Whether a previously applied change is still awaiting verification.
    pub fn has_pending_verification(&self) -> bool {
        self.pending.is_some()
    }

    /// Re-run the safety check without side effects, for UI preview of a proposal.
    pub fn preview_allowed(&self, adj: &Adjustment, now_ms: u64) -> Result<(), Denial> {
        self.safety.check(adj, now_ms)
    }

    /// Nudge each proposal's confidence toward that rule's historical verified
    /// success rate (spec §18: the AI learns from adjustments that verification
    /// confirmed actually helped). The nudge is small (20% pull) and only kicks
    /// in once a rule has at least three verified outcomes, so one venue's
    /// history cannot override the deterministic DSP measurements. Proposals are
    /// re-sorted so the strongest prior plus measurement wins.
    fn learned_bias(recs: Vec<Recommendation>, stats: &[RuleStats]) -> Vec<Recommendation> {
        let success_rate = |rule: &str| -> Option<f32> {
            stats.iter().find(|s| s.rule == rule).and_then(|s| {
                if s.verified >= 3 {
                    Some(s.successes as f32 / s.verified as f32)
                } else {
                    None
                }
            })
        };
        let mut out: Vec<Recommendation> = recs
            .into_iter()
            .map(|mut r| {
                if let Some(rate) = success_rate(&r.rule) {
                    let c = r.adjustment.confidence;
                    r.adjustment.confidence = (c * 0.8 + rate * 0.2).clamp(0.0, 1.0);
                }
                r
            })
            .collect();
        out.sort_by(|a, b| {
            b.adjustment
                .confidence
                .partial_cmp(&a.adjustment.confidence)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain::Limits;
    use dsp::SignalGen;

    fn gen_sine(amp: f32) -> SignalGen {
        SignalGen::sine(300.0, amp)
    }

    fn feed(p: &mut Pipeline, g: &mut SignalGen, seconds: f32) {
        let total = (48000.0 * seconds) as usize;
        let mut done = 0;
        while done < total {
            let n = (total - done).min(1024);
            let buf = g.next_block(n, 48000.0);
            p.push_audio(1, &buf, 48000.0);
            done += n;
        }
    }

    fn setup(mode: Mode) -> (Pipeline, InProcessConsole) {
        let store = Store::open_in_memory().unwrap();
        let pipe = Pipeline::new(mode, store, Limits::default());
        let mut st = x32::model::ConsoleState::default();
        st.channels[0].set_db(-6.0);
        (pipe, InProcessConsole::new(st))
    }

    #[test]
    fn autonomous_clipping_cycle_applies_a_fader_reduction_that_survives_verification() {
        let (mut p, mut console) = setup(Mode::Autonomous);
        let fader_before = console.state.channels[0].db;
        feed(&mut p, &mut gen_sine(1.2), 1.2);
        let r = p.cycle(&mut console, 10_000, 8);
        let clip = r.applied.iter().find(|a| a.rule == "clipping").expect("clipping applied");
        assert!((clip.adjustment.delta() + 2.0).abs() < 1e-4);
        let fader_after = console.state.channels[0].db;
        assert!((fader_before - fader_after - 2.0).abs() < 0.15, "fader {fader_before} -> {fader_after}");
        assert!(p.has_pending_verification());
        // Baseline snapshot was stored before the change.
        assert!(p.store.latest_snapshot("baseline").unwrap().is_some());
        // Journaled adjustment exists and has no verification yet.
        let logged = p.store.adjustments(10).unwrap();
        assert_eq!(logged.len(), 1);
        assert!(logged[0].verification.is_none());

        // The operator pulled the gain down at the source; the next analysis is clean.
        p.push_audio(1, &vec![0.0f32; 48_000 * 4], 48000.0);
        feed(&mut p, &mut gen_sine(0.35), 4.0);
        let r2 = p.cycle(&mut console, 40_000, 8);
        let v = r2.verification.expect("verification ran");
        assert!(v.success, "note: {}", v.note);
        assert!(r2.reverted.is_none());
        let logged = p.store.adjustments(10).unwrap();
        let vrow = logged.iter().find(|l| l.rule == "clipping").unwrap().verification.as_ref().expect("stored verification");
        assert!(vrow.success);
        assert!(vrow.note.contains("cleared"));
    }

    #[test]
    fn assisted_mode_suggests_but_never_writes() {
        let (mut p, mut console) = setup(Mode::Assisted);
        let fader_before = console.state.channels[0].db;
        feed(&mut p, &mut gen_sine(1.2), 1.2);
        let r = p.cycle(&mut console, 10_000, 8);
        assert!(r.applied.is_empty());
        assert!(!r.decision.suggest.is_empty());
        assert!((console.state.channels[0].db - fader_before).abs() < 1e-4);
        assert!(p.store.adjustments(10).unwrap().is_empty());
        assert!(p.store.latest_snapshot("baseline").unwrap().is_none());
    }

    #[test]
    fn osc_meter_levels_drive_clipping_analysis_without_captured_audio() {
        // No `push_audio` at all: the only signal input is the network side
        // (`/meters/1` frame decoded into MeterBank levels).
        let (mut p, mut console) = setup(Mode::MonitorOnly);
        p.push_meter_levels(vec![
            x32::meters::MeterLevel { channel: 1, rms: 0.5, peak: 1.1 },
            x32::meters::MeterLevel { channel: 2, rms: 0.0, peak: 0.0 },
        ]);
        let r = p.cycle(&mut console, 10_000, 8);
        let a = p.last_analyses.get(&1).expect("meter-derived analysis");
        assert!(a.active);
        assert!(a.clipping);
        assert_eq!(a.level_source, "osc-meter");
        assert!((a.peak_db - 20.0f32 * 1.1f32.log10()).abs() < 0.1);
        // Silent subscribed inputs are still represented (inactive), not dropped.
        let quiet = p.last_analyses.get(&2).expect("silent meter channel retained");
        assert!(!quiet.active);
        assert_eq!(quiet.level_source, "osc-meter");
        assert_eq!(quiet.peak_db, dsp::DB_FLOOR);
        // Headroom scoring runs off the meter-derived peak.
        assert!(r.health.categories.iter().any(|c| c.key == "headroom" && c.score < 30.0));

        // A stale/absent meter stream clears meter-derived analyses on the next cycle.
        p.push_meter_levels(Vec::new());
        let _ = p.cycle(&mut console, 20_000, 8);
        assert!(p.last_analyses.is_empty(), "stale meters must not leave analyses behind");
    }

    #[test]
    fn monitor_only_mode_neither_applies_nor_requires_action() {
        let (mut p, mut console) = setup(Mode::MonitorOnly);
        feed(&mut p, &mut gen_sine(1.2), 1.2);
        let r = p.cycle(&mut console, 10_000, 8);
        assert!(r.applied.is_empty());
        assert!(!r.decision.suggest.is_empty());
        assert!(r.health.categories.iter().any(|c| c.key == "headroom" && c.score < 20.0));
    }

    #[test]
    fn a_regression_is_reverted_back_to_the_previous_value() {
        let (mut p, mut console) = setup(Mode::Autonomous);
        let fader_before = console.state.channels[0].db;
        feed(&mut p, &mut gen_sine(1.2), 1.2);
        let r = p.cycle(&mut console, 10_000, 8);
        assert!(r.applied.iter().any(|a| a.rule == "clipping"));
        assert!((console.state.channels[0].db - (fader_before - 2.0)).abs() < 0.2);

        // Something else pushed the level UP again: next cycle measures a worse peak.
        feed(&mut p, &mut gen_sine(1.9), 4.0);
        let r2 = p.cycle(&mut console, 40_000, 8);
        let v = r2.verification.expect("verified");
        assert!(!v.success);
        assert!(r2.reverted.is_some(), "expected revert note, verification: {:?}", v);
        assert!((console.state.channels[0].db - fader_before).abs() < 0.2, "should be back at {fader_before}, got {}", console.state.channels[0].db);
        let logged = p.store.adjustments(10).unwrap();
        assert!(logged.iter().any(|l| l.reverted));
    }

    #[test]
    fn learned_bias_nudges_confidence_toward_verified_success_rate() {
        let rec = Recommendation {
            rule: "vocal-mud".into(),
            title: "t".into(),
            explanation: "e".into(),
            adjustment: Adjustment {
                param: Param::EqGain { channel: 1, band: 1 },
                from: 0.0,
                to: -2.0,
                reason: "r".into(),
                expected_effect: "x".into(),
                confidence: 0.8,
                risk: brain::Risk::Low,
            },
        };

        // A rule with a strong verified history is nudged up.
        let good = vec![RuleStats { rule: "vocal-mud".into(), applied: 3, verified: 3, successes: 3 }];
        let out = Pipeline::learned_bias(vec![rec.clone()], &good);
        assert!(out[0].adjustment.confidence > 0.8, "conf {}", out[0].adjustment.confidence);

        // A rule with a poor verified history is nudged down.
        let bad = vec![RuleStats { rule: "vocal-mud".into(), applied: 3, verified: 3, successes: 0 }];
        let out = Pipeline::learned_bias(vec![rec.clone()], &bad);
        assert!(out[0].adjustment.confidence < 0.8, "conf {}", out[0].adjustment.confidence);

        // Fewer than three verified outcomes leaves the measurement alone.
        let few = vec![RuleStats { rule: "vocal-mud".into(), applied: 2, verified: 2, successes: 0 }];
        let out = Pipeline::learned_bias(vec![rec.clone()], &few);
        assert_eq!(out[0].adjustment.confidence, 0.8);

        // Re-ordering: a strong prior can lift a lower-measurement proposal above
        // a weaker-prior one, so learning changes what gets applied first.
        let mut low = rec.clone();
        low.rule = "proven".into();
        low.adjustment.confidence = 0.55;
        let mut high = rec.clone();
        high.rule = "unproven".into();
        high.adjustment.confidence = 0.60;
        let stats = vec![RuleStats { rule: "proven".into(), applied: 5, verified: 5, successes: 5 }];
        let out = Pipeline::learned_bias(vec![low, high], &stats);
        assert_eq!(out[0].rule, "proven");
        let _ = rec;
    }
}
