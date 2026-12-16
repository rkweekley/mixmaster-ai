//! Layer 7: verification engine.
//!
//! After an adjustment is applied, the next analysis pass is compared with the
//! measurement that triggered the change. A success means the targeted metric
//! actually moved in the intended direction; a regression means it moved the
//! wrong way and the adjustment should be reverted (spec §11).

use brain::{Adjustment, Verification};
use dsp::{ChannelAnalysis, StereoAnalysis};

#[derive(Debug, Clone)]
pub struct Outcome {
    pub verification: Verification,
    /// True when the mix measurably got worse and the caller should revert.
    pub revert: bool,
}

fn outcome(success: bool, revert: bool, note: String, now_ms: u64) -> Outcome {
    Outcome { verification: Verification { verified_ms: now_ms, success, note }, revert }
}

/// Verify a channel-level adjustment by comparing before/after analysis.
pub fn verify_channel(
    rule: &str,
    _adj: &Adjustment,
    before: &ChannelAnalysis,
    after: &ChannelAnalysis,
    now_ms: u64,
) -> Outcome {
    if before.level_source != after.level_source {
        return outcome(
            false,
            false,
            format!(
                "Measurement source changed ({} -> {}); cannot verify this adjustment.",
                before.level_source, after.level_source
            ),
            now_ms,
        );
    }
    match rule {
        "feedback-retarget" => outcome(
            true,
            false,
            "EQ band retargeted to the measured resonance; no audible change is expected until the cut is applied.".into(),
            now_ms,
        ),
        "feedback-cut" => {
            let before_peak = before.feedback.iter().max_by(|a, b| {
                a.prominence_db.partial_cmp(&b.prominence_db).unwrap_or(std::cmp::Ordering::Equal)
            });
            let Some(bp) = before_peak else {
                return outcome(false, false, "No feedback peak was present in the before measurement.".into(), now_ms);
            };
            let near = after.feedback.iter().find(|p| (p.freq_hz - bp.freq_hz).abs() <= (bp.freq_hz * 0.05).max(40.0));
            match near {
                None => outcome(
                    true,
                    false,
                    format!(
                        "Peak at {:.0} Hz ({:.1} dB prominence) is no longer detected.",
                        bp.freq_hz, bp.prominence_db
                    ),
                    now_ms,
                ),
                Some(p) => {
                    let drop = bp.prominence_db - p.prominence_db;
                    let success = drop >= 2.0;
                    let revert = drop < -2.0;
                    outcome(
                        success,
                        revert,
                        format!(
                            "Peak at {:.0} Hz prominence {:.1} -> {:.1} dB ({:+.1} dB).",
                            bp.freq_hz, bp.prominence_db, p.prominence_db, -drop
                        ),
                        now_ms,
                    )
                }
            }
        }
        "clipping" => {
            let success = !after.clipping;
            let revert = after.peak_db > before.peak_db + 0.5;
            outcome(
                success,
                revert,
                if before.level_source == "osc-meter" {
                    format!(
                        "Clipping {} (console meter peak {:.1} -> {:.1} dBFS).",
                        if success { "cleared" } else { "still present" },
                        before.peak_db,
                        after.peak_db
                    )
                } else {
                    format!(
                        "Clipping {} (peak {:.1} -> {:.1} dBFS, {:.1}% -> {:.1}% at ceiling).",
                        if success { "cleared" } else { "still present" },
                        before.peak_db,
                        after.peak_db,
                        before.clip_ratio * 100.0,
                        after.clip_ratio * 100.0
                    )
                },
                now_ms,
            )
        }
        "headroom" => {
            let drop = before.peak_db - after.peak_db;
            let success = drop >= 0.3;
            let revert = drop < -0.3;
            outcome(
                success,
                revert,
                format!("Peak {:.1} -> {:.1} dBFS ({:+.1} dB).", before.peak_db, after.peak_db, -drop),
                now_ms,
            )
        }
        "vocal-mud" | "bass-mud" => {
            let d = before.mud - after.mud;
            let success = d >= 0.015;
            let revert = d < -0.015;
            outcome(
                success,
                revert,
                format!("150–350 Hz share {:.1}% -> {:.1}% ({:+.1} points).", before.mud * 100.0, after.mud * 100.0, d * 100.0),
                now_ms,
            )
        }
        "vocal-sibilance" => {
            let d = before.sibilance - after.sibilance;
            let success = d >= 0.01;
            let revert = d < -0.01;
            outcome(
                success,
                revert,
                format!("4.5–9 kHz share {:.1}% -> {:.1}% ({:+.1} points).", before.sibilance * 100.0, after.sibilance * 100.0, d * 100.0),
                now_ms,
            )
        }
        "instrument-harshness" => {
            let d = before.harshness - after.harshness;
            let success = d >= 0.01;
            let revert = d < -0.01;
            outcome(
                success,
                revert,
                format!("2.5–5 kHz share {:.1}% -> {:.1}% ({:+.1} points).", before.harshness * 100.0, after.harshness * 100.0, d * 100.0),
                now_ms,
            )
        }
        "hpf" => {
            let d = before.bass_share - after.bass_share;
            let success = d >= 0.01;
            // A small bounce (below 3 points) can be room noise; larger means the HPF hurt the source.
            let revert = d < -0.03;
            outcome(
                success,
                revert,
                format!("Below-150 Hz share {:.1}% -> {:.1}% ({:+.1} points).", before.bass_share * 100.0, after.bass_share * 100.0, d * 100.0),
                now_ms,
            )
        }
        other => outcome(false, false, format!("No automated verification rule exists for '{other}'."), now_ms),
    }
}

/// Verify a main-LR adjustment using the stereo analysis.
pub fn verify_master(rule: &str, before: &StereoAnalysis, after: &StereoAnalysis, now_ms: u64) -> Outcome {
    match rule {
        "master-clipping" => {
            let success = !after.clipping;
            let revert = after.clipping && !before.clipping;
            outcome(
                success,
                revert,
                format!(
                    "Main LR clipping {} (L {:.1} -> {:.1} dBFS RMS).",
                    if success { "cleared" } else { "still present" },
                    before.l_rms_db,
                    after.l_rms_db
                ),
                now_ms,
            )
        }
        "master-loudness" => {
            let dl = before.l_rms_db - after.l_rms_db;
            let dr = before.r_rms_db - after.r_rms_db;
            let success = dl >= 0.3 && dr >= 0.3;
            let revert = dl < -0.3 || dr < -0.3;
            outcome(
                success,
                revert,
                format!(
                    "Main RMS L {:.1} -> {:.1}, R {:.1} -> {:.1} dBFS.",
                    before.l_rms_db, after.l_rms_db, before.r_rms_db, after.r_rms_db
                ),
                now_ms,
            )
        }
        other => outcome(false, false, format!("No automated verification rule exists for '{other}'."), now_ms),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain::{Param, Risk};
    use dsp::{ChannelAnalyzer, SignalGen, StereoAnalyzer};

    fn analyze(gen: &mut SignalGen, seconds: f32) -> ChannelAnalysis {
        let mut an = ChannelAnalyzer::new(1, 48000.0);
        let total = (48000.0 * seconds) as usize;
        let mut done = 0;
        while done < total {
            let n = (total - done).min(1024);
            let buf = gen.next_block(n, 48000.0);
            an.push(&buf);
            done += n;
        }
        an.analyze()
    }

    fn adj() -> Adjustment {
        Adjustment {
            param: Param::FaderDb { channel: 1 },
            from: 0.0,
            to: -2.0,
            reason: "test".into(),
            expected_effect: "test".into(),
            confidence: 0.9,
            risk: Risk::Medium,
        }
    }

    #[test]
    fn meter_clipping_note_does_not_claim_a_sample_percentage() {
        let before = ChannelAnalysis::from_meter(1, -3.0, -0.2, true);
        let after = ChannelAnalysis::from_meter(1, -9.0, -2.0, false);
        let o = verify_channel("clipping", &adj(), &before, &after, 100);
        assert!(o.verification.success);
        assert!(o.verification.note.contains("console meter peak"), "{}", o.verification.note);
        assert!(!o.verification.note.contains('%'), "{}", o.verification.note);
    }

    #[test]
    fn verification_refuses_to_compare_mixed_measurement_sources() {
        let audio = analyze(&mut SignalGen::sine(440.0, 0.5), 0.5);
        let meter = ChannelAnalysis::from_meter(1, -6.0, -3.0, false);
        let o = verify_channel("headroom", &adj(), &audio, &meter, 100);
        assert!(!o.verification.success);
        assert!(!o.revert);
        assert!(o.verification.note.contains("Measurement source changed"), "{}", o.verification.note);
        let o = verify_channel("headroom", &adj(), &meter, &audio, 100);
        assert!(!o.verification.success);
        assert!(o.verification.note.contains("Measurement source changed"), "{}", o.verification.note);
    }

    #[test]
    fn clipping_adjustment_is_verified_cleared_after_gain_reduction() {
        let mut loud = SignalGen::sine(300.0, 1.2);
        let mut quiet = SignalGen::sine(300.0, 0.6);
        let before = analyze(&mut loud, 1.0);
        let after = analyze(&mut quiet, 1.0);
        assert!(before.clipping && !after.clipping);
        let o = verify_channel("clipping", &adj(), &before, &after, 100);
        assert!(o.verification.success, "{}", o.verification.note);
        assert!(!o.revert);
        assert!(o.verification.note.contains("cleared"));
    }

    #[test]
    fn a_change_that_makes_mud_worse_is_marked_for_revert() {
        let mut neutral = SignalGen::sine(220.0, 0.2);
        let mut before = analyze(&mut neutral, 1.0);
        before.mud = 0.20;
        let mut after = before.clone();
        after.mud = 0.30;
        let o = verify_channel("vocal-mud", &adj(), &before, &after, 100);
        assert!(!o.verification.success);
        assert!(o.revert, "worsened mud must revert: {}", o.verification.note);
        // And the intended direction is a success without revert.
        let improved = verify_channel("vocal-mud", &adj(), &after, &before, 100);
        assert!(improved.verification.success);
        assert!(!improved.revert);
    }

    #[test]
    fn feedback_cut_is_verified_by_peak_removal() {
        let mut before = analyze(&mut SignalGen::sine(440.0, 0.1), 1.0);
        before.feedback = vec![dsp::FeedbackPeak {
            freq_hz: 4200.0,
            level_db: -20.0,
            prominence_db: 18.0,
            calls: 5,
            confidence: 0.8,
        }];
        let mut after = before.clone();
        after.feedback.clear();
        let o = verify_channel("feedback-cut", &adj(), &before, &after, 50);
        assert!(o.verification.success);
        assert!(!o.revert);
        // Still present with only 1 dB lower prominence is not enough.
        let mut worse = before.clone();
        worse.feedback[0].prominence_db = 17.0;
        let o = verify_channel("feedback-cut", &adj(), &before, &worse, 50);
        assert!(!o.verification.success);
        assert!(!o.revert);
    }

    #[test]
    fn unknown_rule_reports_not_verified() {
        let a = analyze(&mut SignalGen::sine(440.0, 0.1), 0.5);
        let o = verify_channel("made-up-rule", &adj(), &a, &a, 1);
        assert!(!o.verification.success);
        assert!(o.verification.note.contains("No automated verification rule"));
    }

    #[test]
    fn master_clipping_clears_when_level_drops() {
        let mut loud = SignalGen::sine(440.0, 1.5);
        let mut quiet = SignalGen::sine(440.0, 0.5);
        let lb = loud.next_block(4800, 48000.0);
        let lq = quiet.next_block(4800, 48000.0);
        let mut sb = StereoAnalyzer::new();
        sb.push(&lb, &lb);
        let mut sa = StereoAnalyzer::new();
        sa.push(&lq, &lq);
        let before = sb.analyze();
        let after = sa.analyze();
        assert!(before.clipping, "before should clip");
        assert!(!after.clipping);
        let o = verify_master("master-clipping", &before, &after, 10);
        assert!(o.verification.success);
        assert!(!o.revert);
    }
}
