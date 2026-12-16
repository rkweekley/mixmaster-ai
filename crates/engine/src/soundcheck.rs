//! Soundcheck guidance (spec §12 Mode 4).
//!
//! A guided, ordered checklist for the operator. Every step's status is derived
//! from concrete inputs — the console state (which channels have HPF/EQ/gate/
//! compressor engaged, fader positions) and the measured channel analyses
//! (clipping, feedback risk, RMS spread). Nothing here is fabricated: steps that
//! genuinely cannot be judged from the available data are reported as `Ready`
//! with guidance rather than a fake pass/fail.

use brain::Role;
use dsp::ChannelAnalysis;
use serde::Serialize;
use x32::model::ConsoleState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StepStatus {
    Pending,
    Ready,
    Passed,
    Attention,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SoundcheckStep {
    pub key: String,
    pub title: String,
    pub guidance: String,
    pub status: StepStatus,
    pub detail: String,
}

fn vocalish(r: Role) -> bool {
    matches!(r, Role::Vocal | Role::BackingVocal | Role::Speech)
}

/// Build the ordered soundcheck checklist. `analyses` pairs a 1-based channel
/// number with its latest measured analysis; `roles` is the resolved role (pinned
/// override, else classified) per channel.
pub fn plan(state: &ConsoleState, analyses: &[(u8, ChannelAnalysis)], roles: &[(u8, Role)]) -> Vec<SoundcheckStep> {
    let active: Vec<(u8, &ChannelAnalysis)> = analyses.iter().filter(|(_, a)| a.active).map(|(c, a)| (*c, a)).collect();
    let role_of = |ch: u8| roles.iter().find(|(c, _)| *c == ch).map(|(_, r)| *r);

    let n_active = active.len();

    // 1. Channel identification.
    let (id_status, id_detail) = if n_active == 0 {
        (StepStatus::Pending, "No active channels yet — sing or play into each input, then confirm its role.".into())
    } else {
        let known = active.iter().filter(|(ch, _)| role_of(*ch).map(|r| r != Role::Unknown).unwrap_or(false)).count();
        let pinned = active.iter().filter(|(ch, _)| role_of(*ch).is_some()).count();
        if known == n_active {
            (StepStatus::Passed, format!("All {n_active} active channels have a known role."))
        } else if pinned > 0 {
            (StepStatus::Attention, format!("{known} of {n_active} active channels have a confident role — confirm the rest before the AI relies on them."))
        } else {
            (StepStatus::Attention, format!("{known} of {n_active} active channels have a confident role — confirm the rest before the AI relies on them."))
        }
    };

    // 2. Gain structure: clipping and headroom.
    let (gain_status, gain_detail) = if n_active == 0 {
        (StepStatus::Pending, "Play the loudest source at performance level.".into())
    } else if let Some((ch, a)) = active.iter().find(|(_, a)| a.clipping) {
        (StepStatus::Attention, format!("Channel {ch} is clipping (peak {:.1} dBFS). Lower the preamp gain until the loudest passages peak below -12 dBFS.", a.peak_db))
    } else {
        let worst = active.iter().max_by(|x, y| x.1.peak_db.partial_cmp(&y.1.peak_db).unwrap_or(std::cmp::Ordering::Equal)).map(|(ch, a)| (*ch, a.peak_db));
        match worst {
            Some((ch, pk)) if pk > -6.0 => (StepStatus::Attention, format!("Channel {ch} peaks at {pk:.1} dBFS — tight headroom; back the preamp gain down.")),
            Some((ch, pk)) => (StepStatus::Passed, format!("Healthy gain structure: loudest channel {ch} peaks at {pk:.1} dBFS.")),
            None => (StepStatus::Ready, "No clipping measured.".into()),
        }
    };

    // 3. High-pass filters on vocal/mic channels.
    let vocal_chans: Vec<u8> = active.iter().filter_map(|(ch, _)| role_of(*ch).filter(|r| vocalish(*r)).map(|_| *ch)).collect();
    let (hpf_status, hpf_detail) = if vocal_chans.is_empty() {
        (StepStatus::Ready, "No vocal/speech channels identified yet — engage an 80–120 Hz high-pass on each open microphone.".into())
    } else {
        let mut missing = Vec::new();
        for ch in &vocal_chans {
            if let Some(c) = state.channels.get((ch.saturating_sub(1)) as usize) {
                if !c.hpf_on {
                    missing.push(*ch);
                }
            }
        }
        if missing.is_empty() {
            (StepStatus::Passed, format!("High-pass engaged on {} vocal/mic channels.", vocal_chans.len()))
        } else {
            let list = missing.iter().map(|c| c.to_string()).collect::<Vec<_>>().join(", ");
            (StepStatus::Attention, format!("High-pass is off on channels {list} — low-end rumble and handling noise will muddy the vocal."))
        }
    };

    // 4. EQ: informational — flagged only when measured mud is present.
    let mud_chan: Option<u8> = active.iter().find(|(_, a)| a.mud > 0.3).map(|(ch, _)| *ch);
    let (eq_status, eq_detail) = match mud_chan {
        Some(ch) => {
            let mud_pct = active.iter().find(|(c, _)| *c == ch).map(|(_, a)| a.mud * 100.0).unwrap_or(0.0);
            (StepStatus::Attention, format!("Channel {ch} has {mud_pct:.0}% 150–350 Hz energy — consider a narrow cut around 250 Hz rather than pulling the whole fader."))
        }
        None => (StepStatus::Ready, "No obvious mud measured. Apply EQ only to solve a problem you can hear — cut before boost.".into()),
    };

    // 5. Compression.
    let comp_on = active.iter().filter(|(ch, _)| {
        state.channels.get((ch.saturating_sub(1)) as usize).map(|c| c.dyn_state.on).unwrap_or(false)
    }).count();
    let (comp_status, comp_detail) = (StepStatus::Ready, format!("{comp_on} of {n_active} active channels have the compressor engaged — use it to control dynamics, not to make things louder."));

    // 6. Gates.
    let gate_on = active.iter().filter(|(ch, _)| {
        state.channels.get((ch.saturating_sub(1)) as usize).map(|c| c.gate.on).unwrap_or(false)
    }).count();
    let (gate_status, gate_detail) = (StepStatus::Ready, format!("{gate_on} of {n_active} active channels have a gate engaged — gate drums and loud amps to stop open-mic buildup."));

    // 7. Channel balance: RMS spread across active channels.
    let (bal_status, bal_detail) = if n_active < 2 {
        (StepStatus::Pending, "Need at least two active channels to judge relative balance.".into())
    } else {
        let mut rms: Vec<(u8, f32)> = active.iter().map(|(ch, a)| (*ch, a.rms_db)).collect();
        rms.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let spread = rms.first().unwrap().1 - rms.last().unwrap().1;
        if spread > 20.0 {
            (StepStatus::Attention, format!("Loudest channel {} is {spread:.1} dB above the quietest active channel — balance the mix around the lead source.", rms.first().unwrap().0))
        } else {
            (StepStatus::Passed, format!("Active channels span {spread:.1} dB — reasonable balance around the loudest source."))
        }
    };

    // 8. Effects.
    let fx_return_active = state.fx_returns.iter().any(|f| !f.muted);
    let (fx_status, fx_detail) = (StepStatus::Ready, if fx_return_active { "At least one FX return is unmuted — set reverb/delay sends after the dry balance is right.".into() } else { "All FX returns are muted — fine for a dry check; bring effects up last.".into() });

    // 9. Feedback risk.
    let fb: Vec<(u8, f32)> = active.iter().filter_map(|(ch, a)| {
        a.feedback.iter().map(|f| f.confidence).max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal)).map(|c| (*ch, c))
    }).collect();
    let (fb_status, fb_detail) = if fb.is_empty() {
        if n_active == 0 { (StepStatus::Pending, "No signal to assess.".into()) } else { (StepStatus::Passed, "No sustained narrowband peaks above 1.5 kHz were detected.".into()) }
    } else {
        let worst = fb.iter().max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal)).unwrap();
        (StepStatus::Attention, format!("Channel {} shows a sustained narrowband peak ({:.0}% confidence) — reposition the mic or apply a narrow cut.", worst.0, worst.1 * 100.0))
    };

    // 10. Main mix optimization.
    let (mix_status, mix_detail) = (StepStatus::Ready, "Bring the master up last; leave 6–10 dB of headroom at the console for the loudest moment.".into());

    vec![
        SoundcheckStep { key: "identify".into(), title: "Identify channels".into(), guidance: "Play or speak into every input and confirm its role so the AI reasons about real sources, not guesses.".into(), status: id_status, detail: id_detail },
        SoundcheckStep { key: "gain".into(), title: "Gain structure".into(), guidance: "Set preamp gain so the loudest passage peaks around -12 to -6 dBFS with no clipping.".into(), status: gain_status, detail: gain_detail },
        SoundcheckStep { key: "hpf".into(), title: "High-pass filters".into(), guidance: "Engage an 80–120 Hz high-pass on every open microphone to remove rumble and handling noise.".into(), status: hpf_status, detail: hpf_detail },
        SoundcheckStep { key: "eq".into(), title: "EQ".into(), guidance: "Cut before you boost; use narrow cuts to remove mud, not broad shaping.".into(), status: eq_status, detail: eq_detail },
        SoundcheckStep { key: "compression".into(), title: "Compression".into(), guidance: "Use gentle compression to control dynamics; avoid flattening the performance.".into(), status: comp_status, detail: comp_detail },
        SoundcheckStep { key: "gates".into(), title: "Gates".into(), guidance: "Gate drums and loud sources to reduce open-microphone buildup and bleed.".into(), status: gate_status, detail: gate_detail },
        SoundcheckStep { key: "balance".into(), title: "Channel balance".into(), guidance: "Balance instruments around the lead source; when in doubt, turn something else down instead of turning the lead up.".into(), status: bal_status, detail: bal_detail },
        SoundcheckStep { key: "effects".into(), title: "Effects".into(), guidance: "Add reverb and delay last, after the dry mix is balanced.".into(), status: fx_status, detail: fx_detail },
        SoundcheckStep { key: "feedback".into(), title: "Feedback risk".into(), guidance: "Check for sustained narrowband peaks; reposition mics or apply narrow cuts rather than broad EQ.".into(), status: fb_status, detail: fb_detail },
        SoundcheckStep { key: "mix".into(), title: "Main mix".into(), guidance: "Bring the master up last and leave headroom for the loudest moment of the set.".into(), status: mix_status, detail: mix_detail },
    ]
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
        an.analyze()
    }

    #[test]
    fn empty_state_reports_pending_identification_and_gain() {
        let st = ConsoleState::default();
        let steps = plan(&st, &[], &[]);
        assert_eq!(steps.len(), 10);
        let identify = steps.iter().find(|s| s.key == "identify").unwrap();
        assert_eq!(identify.status, StepStatus::Pending);
        let gain = steps.iter().find(|s| s.key == "gain").unwrap();
        assert_eq!(gain.status, StepStatus::Pending);
    }

    #[test]
    fn clipping_is_flagged_and_vocal_hpf_off_is_flagged() {
        let st = ConsoleState::default();
        let mut g = SignalGen::sine(440.0, 1.2); // clips
        let a = analyze(&mut g, 1.0);
        let steps = plan(&st, &[(1, a)], &[(1, Role::Vocal)]);
        let gain = steps.iter().find(|s| s.key == "gain").unwrap();
        assert_eq!(gain.status, StepStatus::Attention);
        // Channel 1 HPF defaults off; it is a vocal, so it must be flagged.
        let hpf = steps.iter().find(|s| s.key == "hpf").unwrap();
        assert_eq!(hpf.status, StepStatus::Attention);
        let fb = steps.iter().find(|s| s.key == "feedback").unwrap();
        assert_eq!(fb.status, StepStatus::Passed, "pure 440 Hz sine is below the feedback band");
    }

    #[test]
    fn known_roles_and_clean_gain_pass() {
        let mut st = ConsoleState::default();
        st.channels[0].hpf_on = true;
        let mut g = SignalGen::sine(440.0, 0.2);
        let a = analyze(&mut g, 1.0);
        let steps = plan(&st, &[(1, a)], &[(1, Role::Vocal)]);
        let identify = steps.iter().find(|s| s.key == "identify").unwrap();
        assert_eq!(identify.status, StepStatus::Passed);
        let hpf = steps.iter().find(|s| s.key == "hpf").unwrap();
        assert_eq!(hpf.status, StepStatus::Passed);
        let gain = steps.iter().find(|s| s.key == "gain").unwrap();
        assert_eq!(gain.status, StepStatus::Passed);
    }
}
