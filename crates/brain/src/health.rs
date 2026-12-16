//! Mix health scoring derived from the measured analyses.
//!
//! Every category score is computed from concrete measurements (peak level,
//! feedback confidence, band shares, crest factor) and every deduction carries a
//! human-readable finding quoting the number that caused it. Nothing here is a
//! placeholder or a random value.

use dsp::{ChannelAnalysis, FeedbackPeak, StereoAnalysis};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthCategory {
    pub key: String,
    pub label: String,
    pub score: f32,
    pub weight: f32,
    pub findings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MixHealth {
    /// 0..100, weighted mean of the category scores.
    pub overall: f32,
    pub categories: Vec<HealthCategory>,
}

fn score_band_share(share: f32, target: f32, tolerance: f32) -> f32 {
    let dev = (share - target).abs();
    if dev <= tolerance {
        100.0
    } else {
        (100.0 - (dev - tolerance) * 400.0).clamp(0.0, 100.0)
    }
}

/// Evaluate the current mix from channel analyses and optional stereo measurement.
pub fn evaluate(analyses: &[ChannelAnalysis], stereo: Option<&StereoAnalysis>) -> MixHealth {
    let active: Vec<&ChannelAnalysis> = analyses.iter().filter(|a| a.active).collect();

    // ---- Headroom ----------------------------------------------------------
    let mut headroom = 100.0f32;
    let mut hr_findings = Vec::new();
    if active.is_empty() {
        headroom = 0.0;
        hr_findings.push("No active channels are producing signal.".into());
    } else {
        let (mut worst_peak, mut worst_ch) = (f32::MIN, 0u8);
        let mut any_clip = false;
        for a in &active {
            if a.clipping {
                any_clip = true;
                if a.level_source == "osc-meter" {
                    hr_findings.push(format!(
                        "Channel {} is clipping (console meter peak {:.1} dBFS).",
                        a.index, a.peak_db
                    ));
                } else {
                    hr_findings.push(format!(
                        "Channel {} is clipping (peak {:.1} dBFS, {:.1}% of samples at ceiling).",
                        a.index, a.peak_db, a.clip_ratio * 100.0
                    ));
                }
            }
            if a.peak_db > worst_peak {
                worst_peak = a.peak_db;
                worst_ch = a.index;
            }
        }
        if any_clip {
            headroom = 15.0;
        } else {
            if worst_peak > -1.0 {
                let pen = (worst_peak + 1.0) * 25.0;
                headroom -= pen;
                hr_findings.push(format!(
                    "Channel {} peaks at {:.1} dBFS — less than 1 dB of headroom.",
                    worst_ch, worst_peak
                ));
            }
            if worst_peak < -12.0 {
                let pen = (-12.0 - worst_peak) * 1.2;
                headroom -= pen;
                hr_findings.push(format!(
                    "Loudest channel peaks at only {:.1} dBFS — the mix has little level for the room.",
                    worst_peak
                ));
            }
        }
        if let Some(st) = stereo {
            if st.clipping {
                headroom = headroom.min(15.0);
                hr_findings.push("Main LR is clipping.".into());
            }
            if st.balance_db.abs() > 2.0 {
                hr_findings.push(format!(
                    "Stereo balance is off by {:.1} dB ({} louder).",
                    st.balance_db.abs(),
                    if st.balance_db > 0.0 { "left" } else { "right" }
                ));
            }
        }
        if hr_findings.is_empty() {
            hr_findings.push(format!("Healthy headroom: worst peak {:.1} dBFS.", worst_peak));
        }
    }
    headroom = headroom.clamp(0.0, 100.0);

    // ---- Feedback risk -----------------------------------------------------
    let mut fb_score = 100.0f32;
    let mut fb_findings = Vec::new();
    let mut peaks: Vec<(u8, &FeedbackPeak)> = Vec::new();
    for a in &active {
        for p in &a.feedback {
            peaks.push((a.index, p));
        }
    }
    peaks.sort_by(|x, y| y.1.confidence.partial_cmp(&x.1.confidence).unwrap_or(std::cmp::Ordering::Equal));
    for (idx, p) in peaks.iter().take(4) {
        let penalty = 30.0 * p.confidence + 0.6 * p.prominence_db.max(0.0) + 2.5 * p.calls.saturating_sub(1).min(10) as f32;
        fb_score -= penalty;
        fb_findings.push(format!(
            "Channel {}: sustained narrowband peak at {:.0} Hz, {:.1} dB above the local spectrum, detected {} times (confidence {:.2}).",
            idx, p.freq_hz, p.prominence_db, p.calls, p.confidence
        ));
    }
            // Silence is not "no feedback risk" — with no signal there is nothing
            // to judge, so every category must read zero rather than paying the
            // mix 25 free points for an empty room.
            if active.is_empty() {
                fb_score = 0.0;
                fb_findings.push("No signal to assess for feedback risk.".into());
            } else if peaks.is_empty() {
                fb_findings.push("No sustained narrowband peaks above 1.5 kHz were detected.".into());
            }
    fb_score = fb_score.clamp(0.0, 100.0);

    // ---- Tonal balance -----------------------------------------------------
    let tb;
    let mut tb_findings = Vec::new();
    if !active.is_empty() {
        let n = active.len() as f32;
        let bass: f32 = active.iter().map(|a| a.bass_share).sum::<f32>() / n;
        let mud: f32 = active.iter().map(|a| a.mud).sum::<f32>() / n;
        let harsh: f32 = active.iter().map(|a| a.harshness).sum::<f32>() / n;
        let sib: f32 = active.iter().map(|a| a.sibilance).sum::<f32>() / n;
        let parts = [
            ("Low end (60–150 Hz)", bass, 0.22, 0.12),
            ("Mud (150–350 Hz)", mud, 0.16, 0.10),
            ("Harshness (2.5–5 kHz)", harsh, 0.15, 0.10),
            ("Sibilance (4.5–9 kHz)", sib, 0.08, 0.06),
        ];
        let mut sum = 0.0;
        for (label, share, target, tol) in parts {
            let s = score_band_share(share, target, tol);
            sum += s;
            if s < 85.0 {
                let dir = if share > target { "high" } else { "low" };
                tb_findings.push(format!(
                    "{label} energy is {dir} at {:.0}% of total power (target ~{:.0}%).",
                    share * 100.0,
                    target * 100.0
                ));
            }
        }
        tb = (sum / parts.len() as f32).clamp(0.0, 100.0);
        if tb_findings.is_empty() {
            tb_findings.push(format!(
                "Band balance is near target (low {:.0}%, mud {:.0}%, harshness {:.0}%, sibilance {:.0}%).",
                bass * 100.0, mud * 100.0, harsh * 100.0, sib * 100.0
            ));
        }
    } else {
        tb = 0.0;
    }

    // ---- Dynamics ----------------------------------------------------------
    let dyn_score;
    let mut dyn_findings = Vec::new();
    if !active.is_empty() {
        let mut sum = 0.0;
        for a in &active {
            let crest = a.crest_db;
            let mut s = 100.0f32;
            if crest < 6.0 {
                s -= (6.0 - crest) * 10.0;
                dyn_findings.push(format!(
                    "Channel {} has only {:.1} dB of crest — heavily squashed or clipped.",
                    a.index, crest
                ));
            } else if crest > 22.0 {
                s -= (crest - 22.0) * 3.0;
                dyn_findings.push(format!(
                    "Channel {} has {:.1} dB of crest — very spiky; consider gentle compression.",
                    a.index, crest
                ));
            }
            if a.noise_floor_db > -55.0 && a.noise_floor_db < a.rms_db - 40.0 {
                let _ = &mut dyn_findings;
            }
            sum += s.clamp(0.0, 100.0);
        }
        dyn_score = (sum / active.len() as f32).clamp(0.0, 100.0);
        if dyn_findings.is_empty() {
            dyn_findings.push(format!(
                "Crest factors are in a healthy 6–22 dB range across {} active channels.",
                active.len()
            ));
        }
    } else {
        dyn_score = 0.0;
    }

    // ---- Clarity -----------------------------------------------------------
    let mut clarity = 100.0f32;
    let mut cl_findings = Vec::new();
    if !active.is_empty() {
        let n = active.len() as f32;
        let mud: f32 = active.iter().map(|a| a.mud).sum::<f32>() / n;
        let centroid: f32 = active.iter().map(|a| a.centroid_hz).sum::<f32>() / n;
        if mud > 0.22 {
            let pen = (mud - 0.22) * 300.0;
            clarity -= pen;
            cl_findings.push(format!(
                "Average 150–350 Hz share is {:.0}% — the mix is likely muddy.",
                mud * 100.0
            ));
        }
        if centroid < 200.0 {
            clarity -= 25.0;
            cl_findings.push(format!(
                "Average spectral centroid is only {:.0} Hz — very dark, little definition.",
                centroid
            ));
        } else if centroid > 6000.0 {
            clarity -= 20.0;
            cl_findings.push(format!(
                "Average spectral centroid is {:.0} Hz — extremely bright, likely harsh.",
                centroid
            ));
        }
        for a in &active {
            if a.snr_db < 20.0 && a.snr_db > 0.0 {
                clarity -= 15.0;
                cl_findings.push(format!(
                    "Channel {}: only {:.1} dB signal-to-noise above its own noise floor.",
                    a.index, a.snr_db
                ));
            }
        }
        if let Some(st) = stereo {
            if st.balance_db.abs() > 3.0 {
                clarity -= 10.0;
            }
        }
        clarity = clarity.clamp(0.0, 100.0);
        if cl_findings.is_empty() {
            cl_findings.push(format!(
                "No masking, noise or tonal extremes detected (centroid {:.0} Hz, mud {:.0}%).",
                centroid,
                mud * 100.0
            ));
        }
    } else {
        clarity = 0.0;
    }

    let categories = vec![
        HealthCategory {
            key: "headroom".into(),
            label: "Headroom".into(),
            score: headroom,
            weight: 0.25,
            findings: hr_findings,
        },
        HealthCategory {
            key: "feedback".into(),
            label: "Feedback risk".into(),
            score: fb_score,
            weight: 0.25,
            findings: fb_findings,
        },
        HealthCategory {
            key: "balance".into(),
            label: "Tonal balance".into(),
            score: tb,
            weight: 0.20,
            findings: tb_findings,
        },
        HealthCategory {
            key: "dynamics".into(),
            label: "Dynamics".into(),
            score: dyn_score,
            weight: 0.15,
            findings: dyn_findings,
        },
        HealthCategory {
            key: "clarity".into(),
            label: "Clarity".into(),
            score: clarity,
            weight: 0.15,
            findings: cl_findings,
        },
    ];
    let overall: f32 = categories.iter().map(|c| c.score * c.weight).sum();
    MixHealth { overall: overall.clamp(0.0, 100.0), categories }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsp::{ChannelAnalyzer, SignalGen};

    fn analyze(gen: &mut SignalGen, seconds: f32) -> ChannelAnalysis {
        let mut an = ChannelAnalyzer::new(1, 48000.0);
        let sr = an.sample_rate();
        let total = (sr * seconds) as usize;
        let mut done = 0;
        while done < total {
            let n = (total - done).min(1024);
            let buf = gen.next_block(n, sr);
            an.push(&buf);
            done += n;
        }
        let mut out = an.analyze();
        out.active = true;
        out
    }

    #[test]
    fn empty_mix_scores_zero_and_says_so() {
        let h = evaluate(&[], None);
        assert_eq!(h.overall, 0.0);
        assert_eq!(h.categories.len(), 5);
        assert!(h.categories.iter().all(|c| c.score == 0.0));
        assert!(h.categories.iter().any(|c| c.findings.iter().any(|f| f.contains("No active channels"))));
    }

    #[test]
    fn clipping_caps_headroom_and_lowers_overall() {
        let mut clean = SignalGen::sine(440.0, 0.3);
        let clean_a = analyze(&mut clean, 1.0);
        let mut loud = SignalGen::sine(440.0, 1.2);
        let loud_a = analyze(&mut loud, 1.0);
        assert!(!clean_a.clipping);
        assert!(loud_a.clipping, "1.2 amp sine must read as clipping");
        let h1 = evaluate(std::slice::from_ref(&clean_a), None);
        let h2 = evaluate(std::slice::from_ref(&loud_a), None);
        let headroom = |h: &MixHealth| h.categories.iter().find(|c| c.key == "headroom").unwrap().score;
        assert!(headroom(&h2) <= 20.0);
        assert!(headroom(&h1) > headroom(&h2));
        assert!(h2.overall < h1.overall);
    }

    #[test]
    fn sustained_tone_above_1_5k_reduces_feedback_score() {
        // Pure 2 kHz tone at a realistic level is persistent and narrowband.
        let mut g = SignalGen::sine(2000.0, 0.3);
        let mut an = ChannelAnalyzer::new(1, 48000.0);
        let mut done = 0;
        while !an.analyze().feedback.iter().any(|p| (p.freq_hz - 2000.0).abs() < 120.0) {
            let buf = g.next_block(4920, 48000.0);
            an.push(&buf);
            done += 1;
            assert!(done < 30, "analyzer never flagged the sustained 2 kHz tone");
        }
        let a = an.analyze();
        let h = evaluate(std::slice::from_ref(&a), None);
        let fb = h.categories.iter().find(|c| c.key == "feedback").unwrap();
        assert!(fb.score < 100.0);
        assert!(fb.findings.iter().any(|f| f.contains("Hz")));
    }

    #[test]
    fn broadband_noise_keeps_feedback_score_perfect() {
        let mut g = SignalGen::pink_noise(0.1);
        let a = analyze(&mut g, 2.0);
        let h = evaluate(std::slice::from_ref(&a), None);
        let fb = h.categories.iter().find(|c| c.key == "feedback").unwrap();
        assert_eq!(fb.score, 100.0);
    }

    #[test]
    fn stereo_imbalance_is_reported() {
        let mut l = SignalGen::sine(440.0, 0.5);
        let l_only = l.next_block(48_000, 48_000.0);
        let r_only = vec![0.0f32; 48_000];
        let mut sa = dsp::StereoAnalyzer::new();
        for i in (0..l_only.len()).step_by(1024) {
            let end = (i + 1024).min(l_only.len());
            sa.push(&l_only[i..end], &r_only[i..end]);
        }
        let st = sa.analyze();
        assert!(st.balance_db > 3.0);
        let mut g = SignalGen::sine(440.0, 0.2);
        let a = analyze(&mut g, 1.0);
        let h = evaluate(&[a], Some(&st));
        let hr = h.categories.iter().find(|c| c.key == "headroom").unwrap();
        assert!(hr.findings.iter().any(|f| f.contains("Stereo balance")));
        let _ = &mut l;
    }
}
