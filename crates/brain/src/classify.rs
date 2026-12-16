//! Heuristic channel-role recognition from measured audio features.
//!
//! There is no trained model here: the guess is derived from numbers the `dsp`
//! analyzer measured on the actual signal (centroid, band energy, harmonicity,
//! transient rate). Confidence reflects how clearly the features fit one role,
//! and the UI asks the operator to confirm or override it.

use dsp::ChannelAnalysis;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Kick,
    Snare,
    Bass,
    Vocal,
    Guitar,
    Keys,
    Hat,
    Percussion,
    Playback,
    Unknown,
    // Additional source types from spec §8. The heuristic classifier remains
    // deliberately conservative and does not guess these — they exist so the
    // operator can pin a channel or store a profile for the full source list.
    Toms,
    Overhead,
    BackingVocal,
    Speech,
    Piano,
    Ambient,
    AcousticGuitar,
    ElectricGuitar,
    OtherInstrument,
}

impl Role {
    pub fn label(&self) -> &'static str {
        match self {
            Role::Kick => "Kick",
            Role::Snare => "Snare",
            Role::Toms => "Toms",
            Role::Overhead => "Overheads",
            Role::Bass => "Bass",
            Role::Vocal => "Lead vocal",
            Role::BackingVocal => "Backing vocal",
            Role::Speech => "Speech",
            Role::Guitar => "Guitar",
            Role::AcousticGuitar => "Acoustic guitar",
            Role::ElectricGuitar => "Electric guitar",
            Role::Keys => "Keys",
            Role::Piano => "Piano",
            Role::Hat => "Hi-hat",
            Role::Percussion => "Percussion",
            Role::Playback => "Playback track",
            Role::Ambient => "Ambient mic",
            Role::OtherInstrument => "Other instrument",
            Role::Unknown => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Classification {
    pub role: Role,
    /// 0..1 — how strongly the measured features match the role.
    pub confidence: f32,
    /// Plain-language reason built from the measured features.
    pub basis: String,
}

/// Classify a channel from its analysis. Inactive channels are `Unknown` with zero
/// confidence; ambiguous feature sets fall back to `Unknown` rather than guessing.
pub fn classify(a: &ChannelAnalysis) -> Classification {
    let none = |basis: &str| Classification { role: Role::Unknown, confidence: 0.0, basis: basis.into() };
    if !a.active || a.rms_db < -60.0 {
        return none("Channel is silent or below -60 dBFS.");
    }

    let low = a.bass_share;
    let c = a.centroid_hz;
    let h = a.harmonicity;
    let t = a.transient_rate;
    let bright = a.band_share[1] + a.band_share[2]; // 150 Hz .. 1 kHz roughly (bands 1–2)

    // Kick: low-frequency dominant, bright transient, short decay (low f0 clarity).
    if low > 0.40 && c < 500.0 && t > 0.8 {
        let conf = (0.55 + 0.3 * t.min(1.0) + 0.15 * low).min(0.95);
        return Classification {
            role: Role::Kick,
            confidence: conf,
            basis: format!(
                "Bass share {:.0}% with a centroid of {:.0} Hz and {:.1} onsets/s — a low, percussive source.",
                low * 100.0, c, t
            ),
        };
    }

    // Bass: low-frequency dominant and sustained, clearly pitched.
    if low > 0.35 && c < 450.0 && t <= 0.8 && h > 0.35 {
        let conf = (0.55 + 0.3 * h + 0.15 * low).min(0.95);
        return Classification {
            role: Role::Bass,
            confidence: conf,
            basis: format!(
                "Bass share {:.0}%, f0 {:.0} Hz, harmonicity {:.2}, few transients ({:.1}/s) — a sustained low pitched source.",
                low * 100.0, a.f0_hz, h, t
            ),
        };
    }

    // Snare: midrange body plus broadband noise, strong transients.
    if t > 0.8 && c >= 500.0 && c < 5000.0 && low < 0.30 && h < 0.55 {
        let conf = (0.45 + 0.3 * t.min(1.0) + 0.15 * (1.0 - h)).min(0.9);
        return Classification {
            role: Role::Snare,
            confidence: conf,
            basis: format!(
                "Centroid {:.0} Hz, {:.1} onsets/s and low harmonicity ({:.2}) — a noisy midrange transient.",
                c, t, h
            ),
        };
    }

    // Hi-hat / cymbal: high centroid, strongly transient, little low energy.
    if c > 5000.0 && t > 0.8 && low < 0.10 {
        let conf = (0.55 + 0.25 * t.min(1.0) + 0.15 * (c / 12000.0).min(1.0)).min(0.95);
        return Classification {
            role: Role::Hat,
            confidence: conf,
            basis: format!(
                "Centroid {:.0} Hz with {:.1} onsets/s and only {:.1}% bass energy — a bright metallic transient.",
                c, t, low * 100.0
            ),
        };
    }

    // Vocal: strongly pitched, centred in the speech range, has formant energy.
    if h > 0.45 && a.f0_hz >= 70.0 && a.f0_hz <= 1100.0 && c >= 250.0 && c <= 4000.0 && t <= 2.5 {
        let conf = (0.45 + 0.3 * h + 0.15 * (1.0 - (a.f0_hz - 300.0).abs() / 900.0).max(0.0)).min(0.92);
        return Classification {
            role: Role::Vocal,
            confidence: conf,
            basis: format!(
                "Pitched at {:.0} Hz with harmonicity {:.2} and centroid {:.0} Hz — consistent with a voice.",
                a.f0_hz, h, c
            ),
        };
    }

    // Keys / guitar / piano: pitched midrange source with modest transients.
    if h > 0.35 && t <= 1.2 && c >= 250.0 && c <= 4500.0 {
        let role = if t > 0.5 {
            Role::Guitar
        } else if t < 0.12 {
            Role::Piano
        } else {
            Role::Keys
        };
        let conf = (0.35 + 0.3 * h + 0.2 * (1.0 - t.min(1.0))).min(0.8);
        return Classification {
            role,
            confidence: conf,
            basis: format!(
                "Harmonicity {:.2} at f0 {:.0} Hz, centroid {:.0} Hz, {:.1} onsets/s — a pitched midrange instrument.",
                h, a.f0_hz, c, t
            ),
        };
    }

    // Broadband, un-pitched, no clear transient pattern: playback / generic source.
    if h < 0.25 && bright > 0.15 && t <= 3.0 {
        return Classification {
            role: Role::Playback,
            confidence: 0.35,
            basis: format!(
                "Low harmonicity ({:.2}) with broadband mid energy and no clear pitched fundamental — could be a playback/ambience source.",
                h
            ),
        };
    }

    Classification {
        role: Role::Unknown,
        confidence: 0.2,
        basis: format!(
            "Features do not clearly match a known role (centroid {:.0} Hz, harmonicity {:.2}, {:.1} onsets/s).",
            c, h, t
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsp::{sine_block, ChannelAnalyzer, SignalGen};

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
        an.analyze()
    }

    #[test]
    fn silent_channel_is_unknown_with_zero_confidence() {
        let a = ChannelAnalyzer::new(1, 48000.0).analyze();
        let c = classify(&a);
        assert_eq!(c.role, Role::Unknown);
        assert_eq!(c.confidence, 0.0);
    }

    #[test]
    fn steady_low_harmonic_tone_reads_as_bass() {
        // 82 Hz with a few harmonics at modest level.
        let mut g = SignalGen::harmonic_voice(82.0, 0.2, &[1.0, 0.5, 0.25]);
        let a = analyze(&mut g, 2.0);
        let c = classify(&a);
        assert_eq!(c.role, Role::Bass, "basis: {}", c.basis);
        assert!(c.confidence > 0.5);
    }

    #[test]
    fn midrange_harmonic_tone_reads_as_vocal() {
        // 220 Hz with harmonics, a few dB down — voice-like.
        let mut g = SignalGen::harmonic_voice(220.0, 0.15, &[1.0, 0.6, 0.4, 0.3, 0.2]);
        let a = analyze(&mut g, 2.0);
        let c = classify(&a);
        assert_eq!(c.role, Role::Vocal, "basis: {}", c.basis);
        assert!(c.confidence > 0.5);
    }

    #[test]
    fn pure_high_sine_is_not_misclassified_as_a_drum() {
        // A 6 kHz sine is bright but has no transients at all.
        let mut g = SignalGen::sine(6000.0, 0.1);
        let a = analyze(&mut g, 1.0);
        let c = classify(&a);
        assert_ne!(c.role, Role::Hat, "no transient energy: {}", c.basis);
        assert_ne!(c.role, Role::Snare);
    }

    #[test]
    fn plain_sine_helpers_stay_in_range() {
        // Guard the test helper contract used above.
        let buf = sine_block(440.0, 0.5, 4800, 48000.0);
        assert_eq!(buf.len(), 4800);
        assert!(buf.iter().all(|s| s.abs() <= 0.5001));
    }
}
