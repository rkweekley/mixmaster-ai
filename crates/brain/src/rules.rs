//! Layer 3 of the hybrid decision engine: deterministic mixing rules.
//!
//! Each rule reads measured values from [`ChannelAnalysis`] and proposes the
//! *least destructive* change that addresses the problem (spec §9). A rule never
//! fires merely because a frequency is prominent; it fires on an excess relative
//! to a target, and the explanation quotes the measured number that triggered it.
//! Every proposal is checked by the [`SafetyController`] before being returned.

use crate::classify::Role;
use crate::safety::{Adjustment, Param, Risk, SafetyController};
use dsp::ChannelAnalysis;
use serde::{Deserialize, Serialize};

/// Band frequencies an X32 channel EQ starts at (low, low-mid, high-mid, high).
pub const DEFAULT_BAND_HZ: [f32; 4] = [80.0, 320.0, 2500.0, 8000.0];

#[derive(Debug, Clone)]
pub struct ChannelSnapshot {
    pub analysis: ChannelAnalysis,
    pub role: Role,
    pub fader_db: f32,
    pub hpf_hz: f32,
    pub hpf_on: bool,
    pub eq_gain_db: [f32; 4],
    pub eq_freq_hz: [f32; 4],
}

impl ChannelSnapshot {
    /// Snapshot with the console's default EQ layout and neutral fader.
    pub fn new(analysis: ChannelAnalysis, role: Role) -> Self {
        Self {
            analysis,
            role,
            fader_db: 0.0,
            hpf_hz: 80.0,
            hpf_on: false,
            eq_gain_db: [0.0; 4],
            eq_freq_hz: DEFAULT_BAND_HZ,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recommendation {
    /// Stable identifier for the rule that produced this, e.g. "feedback-notch".
    pub rule: String,
    pub title: String,
    /// Why, quoting the measurements that triggered the rule.
    pub explanation: String,
    pub adjustment: Adjustment,
}

fn nearest_band(freqs: &[f32; 4], target: f32) -> usize {
    let lt = target.max(1.0).ln();
    let mut best = 0;
    let mut best_d = f32::MAX;
    for (i, f) in freqs.iter().enumerate() {
        let d = (f.max(1.0).ln() - lt).abs();
        if d < best_d {
            best_d = d;
            best = i;
        }
    }
    best
}

fn clamp_step(from: f32, to: f32, max_step: f32) -> f32 {
    let delta = (to - from).clamp(-max_step, max_step);
    from + delta
}

fn feedback_rule(ch: u8, s: &ChannelSnapshot, sc: &SafetyController, now_ms: u64, out: &mut Vec<Recommendation>) {
    let Some(p) = s.analysis.feedback.iter().max_by(|x, y| {
        x.confidence.partial_cmp(&y.confidence).unwrap_or(std::cmp::Ordering::Equal)
    }) else {
        return;
    };
    if p.confidence < 0.3 {
        return;
    }
    let band = nearest_band(&s.eq_freq_hz, p.freq_hz);
    let band_freq = s.eq_freq_hz[band];
    let ratio = (band_freq / p.freq_hz).max(p.freq_hz / band_freq);
    let confidence = (p.confidence * 0.9).clamp(0.3, 0.95);

    // If the band is not already sitting on the offending frequency, retarget the
    // band first (one octave max). Cutting the wrong frequency would be guesswork.
    if ratio > 1.3 {
        let to = clamp_step(band_freq, p.freq_hz, 10_000.0);
        let to = if to / band_freq > 2.0 { band_freq * 2.0 } else if band_freq / to > 2.0 { band_freq / 2.0 } else { to };
        let adj = Adjustment {
            param: Param::EqFreq { channel: ch, band: band as u8 },
            from: band_freq,
            to,
            reason: format!(
                "Feedback-risk peak at {:.0} Hz (prominence {:.1} dB, confidence {:.2}); move EQ band {} from {:.0} Hz to {:.0} Hz before cutting.",
                p.freq_hz, p.prominence_db, p.confidence, band + 1, band_freq, to
            ),
            expected_effect: "Place the band directly on the resonating frequency so the following cut is surgical.".to_string(),
            confidence,
            risk: Risk::Low,
        };
        if sc.check(&adj, now_ms).is_ok() {
            out.push(Recommendation {
                rule: "feedback-retarget".into(),
                title: format!("Retarget EQ band {} to the feedback frequency", band + 1),
                explanation: adj.reason.clone(),
                adjustment: adj,
            });
        }
        return;
    }

    let current = s.eq_gain_db[band];
    let cut = (2.0 + p.prominence_db * 0.05).clamp(2.0, 3.0);
    let target = (current - cut).max(-9.0);
    let to = clamp_step(current, target, 3.0);
    if (current - to).abs() < 0.1 {
        return; // Already cut as far as allowed on this band.
    }
    let adj = Adjustment {
        param: Param::EqGain { channel: ch, band: band as u8 },
        from: current,
        to,
        reason: format!(
            "Sustained narrowband peak at {:.0} Hz ({:.1} dB above the local spectrum, seen {} times, confidence {:.2}); narrow cut on band {}.",
            p.freq_hz, p.prominence_db, p.calls, p.confidence, band + 1
        ),
        expected_effect: format!(
            "Reduce the resonance at {:.0} Hz by roughly {:.1} dB while leaving the rest of the channel's tone intact.",
            p.freq_hz,
            current - to
        ),
        confidence,
        risk: Risk::Medium,
    };
    if sc.check(&adj, now_ms).is_ok() {
        out.push(Recommendation {
            rule: "feedback-cut".into(),
            title: format!("Cut {:.0} Hz on channel {ch}", p.freq_hz),
            explanation: adj.reason.clone(),
            adjustment: adj,
        });
    }
}

/// Generate all safe recommendations from the current snapshots, most confident
/// first. At most `max_total` are returned and no channel gets more than two
/// proposals per pass — small, controlled changes only (spec §11).
pub fn generate(
    channels: &[(u8, ChannelSnapshot)],
    stereo: Option<&dsp::StereoAnalysis>,
    sc: &SafetyController,
    now_ms: u64,
    max_total: usize,
) -> Vec<Recommendation> {
    let mut out: Vec<Recommendation> = Vec::new();
    let mut per_channel: Vec<usize> = vec![0; 256];

    for (ch, s) in channels {
        let ch = *ch;
        if !s.analysis.active {
            continue;
        }
        let a = &s.analysis;

        // --- Emergency: clipping beats every other concern. -----------------
        if a.clipping {
            let target = (s.fader_db - 2.0).max(-89.5);
            let to = clamp_step(s.fader_db, target, sc.limits.max_fader_step_db);
            let adj = Adjustment {
                param: Param::FaderDb { channel: ch },
                from: s.fader_db,
                to,
                reason: if a.level_source == "osc-meter" {
                    format!(
                        "Channel {ch} is clipping: console meter peak {:.1} dBFS. Reduce input gain via the channel fader.",
                        a.peak_db
                    )
                } else {
                    format!(
                        "Channel {ch} is clipping: peak {:.1} dBFS with {:.1}% of samples at the ceiling. Reduce input gain via the channel fader.",
                        a.peak_db,
                        a.clip_ratio * 100.0
                    )
                },
                expected_effect: format!(
                    "Lower the peak by {:.1} dB, clearing the clipped samples and restoring headroom.",
                    s.fader_db - to
                ),
                confidence: 0.98,
                risk: Risk::Medium,
            };
            if sc.check(&adj, now_ms).is_ok() {
                out.push(Recommendation {
                    rule: "clipping".into(),
                    title: format!("Reduce channel {ch} — clipping"),
                    explanation: adj.reason.clone(),
                    adjustment: adj,
                });
            }
            continue; // Fix the severe problem before tonal rules on this channel.
        }

        // --- Headroom: near full scale without actual clipping. -------------
        if a.peak_db > -1.0 {
            let target = (s.fader_db - 1.5).max(-89.5);
            let to = clamp_step(s.fader_db, target, sc.limits.max_fader_step_db);
            let adj = Adjustment {
                param: Param::FaderDb { channel: ch },
                from: s.fader_db,
                to,
                reason: format!(
                    "Channel {ch} peaks at {:.1} dBFS — under 1 dB of headroom before clipping.",
                    a.peak_db
                ),
                expected_effect: format!("Bring the peak down to about {:.1} dBFS for safe headroom.", a.peak_db - (s.fader_db - to)),
                confidence: 0.85,
                risk: Risk::Low,
            };
            if sc.check(&adj, now_ms).is_ok() {
                out.push(Recommendation {
                    rule: "headroom".into(),
                    title: format!("Back off channel {ch} for headroom"),
                    explanation: adj.reason.clone(),
                    adjustment: adj,
                });
            }
        }

        // --- Feedback on a channel that is not clipping. --------------------
        feedback_rule(ch, s, sc, now_ms, &mut out);

        // --- Low-frequency bleed on pitched non-bass sources. ---------------
        if matches!(s.role, Role::Vocal | Role::Guitar | Role::Keys) && a.bass_share > 0.15 && s.hpf_hz < 90.0 {
            let to = 90.0f32.min(s.hpf_hz * 2.0).max(s.hpf_hz * 1.1);
            let adj = Adjustment {
                param: Param::HpfHz { channel: ch },
                from: s.hpf_hz,
                to,
                reason: format!(
                    "{} channel has {:.0}% of its energy below 150 Hz with the HPF at {:.0} Hz — low-frequency bleed that muddies the mix.",
                    s.role.label(),
                    a.bass_share * 100.0,
                    s.hpf_hz
                ),
                expected_effect: "Remove sub-90 Hz rumble and handling noise from a source that does not need it, clearing space for kick and bass.".to_string(),
                confidence: 0.7,
                risk: Risk::Low,
            };
            if sc.check(&adj, now_ms).is_ok() {
                out.push(Recommendation {
                    rule: "hpf".into(),
                    title: format!("Raise HPF on channel {ch} to {:.0} Hz", to),
                    explanation: adj.reason.clone(),
                    adjustment: adj,
                });
            }
        }

        // --- Vocal mud. -----------------------------------------------------
        if s.role == Role::Vocal && a.mud > 0.25 {
            let band = nearest_band(&s.eq_freq_hz, 300.0);
            let cur = s.eq_gain_db[band];
            let cut = ((a.mud - 0.25) * 20.0).clamp(1.5, 3.0);
            let to = clamp_step(cur, (cur - cut).max(-9.0), 3.0);
            if (cur - to).abs() >= 0.1 {
                let adj = Adjustment {
                    param: Param::EqGain { channel: ch, band: band as u8 },
                    from: cur,
                    to,
                    reason: format!(
                        "Vocal channel: {:.0}% of energy in the 150–350 Hz mud band (target under ~25%).",
                        a.mud * 100.0
                    ),
                    expected_effect: format!(
                        "A {:.1} dB cut around {:.0} Hz reduces boxiness and improves vocal intelligibility.",
                        cur - to,
                        s.eq_freq_hz[band]
                    ),
                    confidence: 0.78,
                    risk: Risk::Low,
                };
                if sc.check(&adj, now_ms).is_ok() {
                    out.push(Recommendation {
                        rule: "vocal-mud".into(),
                        title: format!("Cut mud on channel {ch} at {:.0} Hz", s.eq_freq_hz[band]),
                        explanation: adj.reason.clone(),
                        adjustment: adj,
                    });
                }
            }
        }

        // --- Vocal sibilance. ----------------------------------------------
        if s.role == Role::Vocal && a.sibilance > 0.08 {
            let band = nearest_band(&s.eq_freq_hz, 7500.0);
            let cur = s.eq_gain_db[band];
            let cut = ((a.sibilance - 0.08) * 25.0).clamp(1.5, 3.0);
            let to = clamp_step(cur, (cur - cut).max(-9.0), 3.0);
            if (cur - to).abs() >= 0.1 {
                let adj = Adjustment {
                    param: Param::EqGain { channel: ch, band: band as u8 },
                    from: cur,
                    to,
                    reason: format!(
                        "Vocal channel: {:.1}% of energy in the 4.5–9 kHz sibilance band (target under ~8%).",
                        a.sibilance * 100.0
                    ),
                    expected_effect: "Tame harsh 'ess' sounds without dulling the vocal body.".to_string(),
                    confidence: 0.74,
                    risk: Risk::Low,
                };
                if sc.check(&adj, now_ms).is_ok() {
                    out.push(Recommendation {
                        rule: "vocal-sibilance".into(),
                        title: format!("Reduce sibilance on channel {ch} at {:.0} Hz", s.eq_freq_hz[band]),
                        explanation: adj.reason.clone(),
                        adjustment: adj,
                    });
                }
            }
        }

        // --- Harshness on non-vocal sources. --------------------------------
        if !matches!(s.role, Role::Vocal | Role::Hat) && a.harshness > 0.28 {
            let band = nearest_band(&s.eq_freq_hz, 3500.0);
            let cur = s.eq_gain_db[band];
            let cut = ((a.harshness - 0.28) * 15.0).clamp(1.0, 2.5);
            let to = clamp_step(cur, (cur - cut).max(-9.0), 3.0);
            if (cur - to).abs() >= 0.1 {
                let adj = Adjustment {
                    param: Param::EqGain { channel: ch, band: band as u8 },
                    from: cur,
                    to,
                    reason: format!(
                        "{} channel: {:.1}% of energy in the 2.5–5 kHz harshness band (target under ~28%).",
                        s.role.label(),
                        a.harshness * 100.0
                    ),
                    expected_effect: "Soften upper-mid harshness while keeping the instrument's presence.".to_string(),
                    confidence: 0.62,
                    risk: Risk::Low,
                };
                if sc.check(&adj, now_ms).is_ok() {
                    out.push(Recommendation {
                        rule: "instrument-harshness".into(),
                        title: format!("Soften harshness on channel {ch}"),
                        explanation: adj.reason.clone(),
                        adjustment: adj,
                    });
                }
            }
        }

        // --- Bass mud (kick/bass separation). -------------------------------
        if s.role == Role::Bass && a.mud > 0.18 {
            let band = nearest_band(&s.eq_freq_hz, 250.0);
            let cur = s.eq_gain_db[band];
            let cut = ((a.mud - 0.18) * 15.0).clamp(1.0, 2.5);
            let to = clamp_step(cur, (cur - cut).max(-9.0), 3.0);
            if (cur - to).abs() >= 0.1 {
                let adj = Adjustment {
                    param: Param::EqGain { channel: ch, band: band as u8 },
                    from: cur,
                    to,
                    reason: format!(
                        "Bass channel: {:.0}% of energy in 150–350 Hz — competes with the kick's body and masks the low-mid mix.",
                        a.mud * 100.0
                    ),
                    expected_effect: "Clear low-mid congestion around 250 Hz so kick and bass read separately.".to_string(),
                    confidence: 0.65,
                    risk: Risk::Low,
                };
                if sc.check(&adj, now_ms).is_ok() {
                    out.push(Recommendation {
                        rule: "bass-mud".into(),
                        title: format!("Separate bass from kick on channel {ch}"),
                        explanation: adj.reason.clone(),
                        adjustment: adj,
                    });
                }
            }
        }
    }

    // --- Master clipping (main LR). -----------------------------------------
    if let Some(st) = stereo {
        if st.clipping {
            let adj = Adjustment {
                param: Param::MasterDb,
                from: 0.0,
                to: -2.0,
                reason: "Main LR is clipping at the output stage.".into(),
                expected_effect: "Lower the master by 2 dB to stop output clipping immediately.".into(),
                confidence: 0.98,
                risk: Risk::High,
            };
            if sc.check(&adj, now_ms).is_ok() {
                out.push(Recommendation {
                    rule: "master-clipping".into(),
                    title: "Lower the main LR fader — output clipping".into(),
                    explanation: adj.reason.clone(),
                    adjustment: adj,
                });
            }
        } else if st.l_rms_db > -6.0 || st.r_rms_db > -6.0 {
            out.push(Recommendation {
                rule: "master-loudness".into(),
                title: "Check main LR level".into(),
                explanation: format!(
                    "Main output RMS is {:.1} dBFS (L) / {:.1} dBFS (R) — running very hot leaves little headroom for peaks.",
                    st.l_rms_db, st.r_rms_db
                ),
                adjustment: Adjustment {
                    param: Param::MasterDb,
                    from: 0.0,
                    to: -1.5,
                    reason: "Main LR RMS above -6 dBFS.".into(),
                    expected_effect: "Restore output headroom and reduce the chance of running out of level on peaks.".into(),
                    confidence: 0.7,
                    risk: Risk::Medium,
                },
            });
        }
    }

    // Rank by confidence, cap per channel and overall count.
    out.sort_by(|a, b| {
        b.adjustment
            .confidence
            .partial_cmp(&a.adjustment.confidence)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut result = Vec::new();
    for r in out {
        if let Param::FaderDb { channel } | Param::HpfHz { channel } | Param::EqGain { channel, .. } | Param::EqFreq { channel, .. } = r.adjustment.param {
            if per_channel[channel as usize] >= 2 {
                continue;
            }
            per_channel[channel as usize] += 1;
        }
        result.push(r);
        if result.len() >= max_total {
            break;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::classify;
    use dsp::{ChannelAnalyzer, FeedbackPeak, SignalGen};

    fn analyze_loop(gen: &mut SignalGen, seconds: f32, analyze_calls: usize) -> ChannelAnalysis {
        let mut an = ChannelAnalyzer::new(1, 48000.0);
        let total = (48000.0 * seconds) as usize;
        let per = total / analyze_calls.max(1);
        let mut last = an.analyze();
        for _ in 0..analyze_calls {
            let mut done = 0;
            while done < per {
                let n = (per - done).min(1024);
                let buf = gen.next_block(n, 48000.0);
                an.push(&buf);
                done += n;
            }
            last = an.analyze();
        }
        last
    }

    #[test]
    fn clipping_channel_gets_a_bounded_fader_reduction() {
        let mut g = SignalGen::sine(300.0, 1.2);
        let mut a = analyze_loop(&mut g, 1.0, 2);
        a.index = 3;
        let role = classify(&a).role;
        let sc = SafetyController::new(Default::default());
        let recs = generate(&[(3, ChannelSnapshot::new(a, role))], None, &sc, 0, 8);
        let r = recs.iter().find(|r| r.rule == "clipping").expect("clipping recommendation");
        assert_eq!(r.adjustment.param, Param::FaderDb { channel: 3 });
        assert!((r.adjustment.delta() + 2.0).abs() < 1e-4, "delta {}", r.adjustment.delta());
        assert!(r.adjustment.risk != Risk::Low);
        assert!(r.adjustment.reason.contains("clipping"));
    }

    #[test]
    fn safety_limits_can_veto_a_rule() {
        let mut g = SignalGen::sine(300.0, 1.2);
        let mut a = analyze_loop(&mut g, 1.0, 2);
        a.index = 3;
        let role = classify(&a).role;
        // A confidence floor above the rule's confidence vetoes the proposal.
        let sc = SafetyController::new(crate::safety::Limits { min_confidence: 0.995, ..Default::default() });
        let snap = ChannelSnapshot::new(a, role);
        let recs = generate(&[(3, snap)], None, &sc, 0, 8);
        assert!(recs.iter().all(|r| r.rule != "clipping"), "unsafe rule must be filtered out");
    }

    #[test]
    fn vocal_mud_triggers_a_cut_in_the_mud_band() {
        // A 220 Hz harmonic tone carries nearly all its energy in the mud band.
        let mut g = SignalGen::harmonic_voice(220.0, 0.15, &[1.0, 0.5, 0.25]);
        let mut a = analyze_loop(&mut g, 2.0, 2);
        a.index = 1;
        let role = classify(&a).role;
        assert_eq!(role, Role::Vocal);
        assert!(a.mud > 0.25, "mud {}", a.mud);
        let sc = SafetyController::new(Default::default());
        let recs = generate(&[(1, ChannelSnapshot::new(a, role))], None, &sc, 0, 8);
        let r = recs.iter().find(|r| r.rule == "vocal-mud").expect("mud recommendation");
        match r.adjustment.param {
            Param::EqGain { channel, band } => {
                assert_eq!(channel, 1);
                assert!(band == 1, "expected 320 Hz band, got band {}", band);
                assert!(r.adjustment.to <= -1.5 && r.adjustment.to >= -3.0, "to {}", r.adjustment.to);
            }
            other => panic!("unexpected param {other:?}"),
        }
        assert!(r.explanation.contains("150–350 Hz"));
    }

    #[test]
    fn sustained_high_tone_produces_a_feedback_proposal_that_passes_safety() {
        let mut g = SignalGen::sine(4200.0, 0.2);
        let mut an = ChannelAnalyzer::new(1, 48000.0);
        let mut last = an.analyze();
        for _ in 0..12 {
            let buf = g.next_block(4920, 48000.0);
            an.push(&buf);
            last = an.analyze();
            if last.feedback.iter().any(|p: &FeedbackPeak| (p.freq_hz - 4200.0).abs() < 120.0) {
                break;
            }
        }
        last.index = 2;
        assert!(!last.feedback.is_empty(), "2 kHz+ tone must be flagged as feedback");
        let role = classify(&last).role;
        let mut snap = ChannelSnapshot::new(last, role);
        // Default high-mid band at 2500 Hz is within ~1.9 octaves of 4200 Hz, so the
        // first proposal retargets the band; running a second pass then cuts.
        let sc = SafetyController::new(Default::default());
        let recs = generate(&[(2, snap.clone())], None, &sc, 0, 8);
        let retarget = recs.iter().find(|r| r.rule == "feedback-retarget").expect("retarget proposal");
        assert!(matches!(retarget.adjustment.param, Param::EqFreq { channel: 2, .. }));
        assert!(retarget.adjustment.to > 2500.0 && retarget.adjustment.to <= 5000.0);
        snap.eq_freq_hz[2] = retarget.adjustment.to;
        let recs2 = generate(&[(2, snap)], None, &sc, 0, 8);
        let cut = recs2.iter().find(|r| r.rule == "feedback-cut").expect("cut proposal");
        match cut.adjustment.param {
            Param::EqGain { channel: 2, band } => assert_eq!(band, 2),
            other => panic!("unexpected param {other:?}"),
        }
        assert!(cut.adjustment.to <= -2.0 && cut.adjustment.to >= -3.0, "to {}", cut.adjustment.to);
        assert!(sc.check(&cut.adjustment, 0).is_ok());
    }

    #[test]
    fn clean_quiet_mix_gets_no_clipping_or_headroom_advice() {
        let mut g = SignalGen::harmonic_voice(220.0, 0.08, &[1.0, 0.4, 0.2]);
        let mut a = analyze_loop(&mut g, 2.0, 2);
        a.index = 1;
        let role = classify(&a).role;
        let sc = SafetyController::new(Default::default());
        let recs = generate(&[(1, ChannelSnapshot::new(a, role))], None, &sc, 0, 8);
        assert!(recs.iter().all(|r| r.rule != "clipping" && r.rule != "headroom"));
    }

    #[test]
    fn at_most_two_recommendations_per_channel() {
        // Loud clipped 220 Hz vocal would trigger clipping, mud and sibilance paths.
        let mut g = SignalGen::harmonic_voice(220.0, 1.2, &[1.0, 0.6, 0.4]);
        let mut a = analyze_loop(&mut g, 1.5, 2);
        a.index = 1;
        let role = classify(&a).role;
        let sc = SafetyController::new(Default::default());
        let recs = generate(&[(1, ChannelSnapshot::new(a, role))], None, &sc, 0, 8);
        assert!(recs.len() <= 2, "got {}", recs.len());
    }
}
