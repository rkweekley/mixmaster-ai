//! Deterministic signal generators used by tests and by the built-in demo feed.
//!
//! These are *not* a hardware interface: they exist so the analysis pipeline, the AI
//! recommendations and the safety controller can be exercised end to end without a
//! live console or a microphone ("Simulated" mode).

/// Anything that can produce mono blocks at a given sample rate. Implemented by
/// [`SignalGen`]; kept as a trait so future sources (capture, file) can plug in.
pub trait Source {
    fn next_block(&mut self, len: usize, sr: f32) -> Vec<f32>;
}

#[derive(Clone, Copy)]
enum Color {
    White,
    Pink,
}

pub struct SignalGenState {
    phase: f32,
    freq: f32,
    amp: f32,
    noise_state: u32,
    noise_amp: f32,
    color: Color,
    lpf: f32,
    lpf2: f32,
    // harmonic voice
    harmonics: Vec<f32>,
    h_phases: Vec<f32>,
    vibrato_hz: f32,
    vibrato_depth: f32,
    vib_phase: f32,
    // amplitude modulation (syllables / tremolo)
    am_hz: f32,
    am_depth: f32,
    am_phase: f32,
    // pitch glide: if non-zero, frequency sweeps from freq to glide_to over `glide_secs`
    glide_to: f32,
    glide_secs: f32,
    glide_t: f32,
    decay: f32,
    t: f32,
}

/// Simple ergonomic handle over the generator state.
pub struct SignalGen {
    st: SignalGenState,
}

impl SignalGen {
    fn base() -> SignalGenState {
        SignalGenState {
            phase: 0.0,
            freq: 440.0,
            amp: 0.1,
            noise_state: 0x1234_5678,
            noise_amp: 0.0,
            color: Color::Pink,
            lpf: 0.0,
            lpf2: 0.0,
            harmonics: Vec::new(),
            h_phases: Vec::new(),
            vibrato_hz: 0.0,
            vibrato_depth: 0.0,
            vib_phase: 0.0,
            am_hz: 0.0,
            am_depth: 0.0,
            am_phase: 0.0,
            glide_to: 0.0,
            glide_secs: 0.0,
            glide_t: 0.0,
            decay: 0.0,
            t: 0.0,
        }
    }

    pub fn sine(freq: f32, amp: f32) -> Self {
        let mut st = Self::base();
        st.freq = freq;
        st.amp = amp;
        Self { st }
    }

    pub fn noise(amp: f32) -> Self {
        let mut st = Self::base();
        st.amp = 0.0;
        st.noise_amp = amp;
        st.color = Color::White;
        Self { st }
    }

    pub fn pink_noise(amp: f32) -> Self {
        let mut st = Self::base();
        st.amp = 0.0;
        st.noise_amp = amp;
        st.color = Color::Pink;
        Self { st }
    }

    /// Harmonic voice with custom harmonic amplitudes (index 0 = fundamental).
    pub fn harmonic_voice(freq: f32, amp: f32, harmonics: &[f32]) -> Self {
        let mut st = Self::base();
        st.freq = freq;
        st.amp = amp;
        st.harmonics = harmonics.to_vec();
        st.h_phases = vec![0.0; harmonics.len()];
        Self { st }
    }

    pub fn with_vibrato(mut self, hz: f32, depth: f32) -> Self {
        self.st.vibrato_hz = hz;
        self.st.vibrato_depth = depth;
        self
    }

    /// Amplitude modulation; `depth` 0..1 (1 = full tremolo to silence).
    pub fn with_am(mut self, hz: f32, depth: f32) -> Self {
        self.st.am_hz = hz;
        self.st.am_depth = depth;
        self
    }

    /// Exponential decay time constant in seconds (0 = sustained).
    pub fn with_decay(mut self, seconds: f32) -> Self {
        self.st.decay = seconds;
        self
    }

    /// Sweep pitch from current freq to `to` over `secs`.
    pub fn with_glide(mut self, to: f32, secs: f32) -> Self {
        self.st.glide_to = to;
        self.st.glide_secs = secs;
        self
    }

    pub fn set_amp(&mut self, amp: f32) {
        self.st.amp = amp;
    }

    pub fn set_noise_amp(&mut self, amp: f32) {
        self.st.noise_amp = amp;
    }
}

impl SignalGenState {
    fn next_sample(&mut self, sr: f32) -> f32 {
        self.t += 1.0 / sr;
        // Pitch.
        let mut f = self.freq;
        if self.glide_to > 0.0 && self.glide_secs > 0.0 {
            let k = (self.glide_t / self.glide_secs).min(1.0);
            f = self.freq * (self.glide_to / self.freq).powf(k);
            self.glide_t += 1.0 / sr;
        }
        if self.vibrato_hz > 0.0 {
            self.vib_phase += 2.0 * std::f32::consts::PI * self.vibrato_hz / sr;
            f *= 1.0 + self.vibrato_depth * self.vib_phase.sin();
        }
        // Amplitude envelope.
        let mut env = 1.0f32;
        if self.am_hz > 0.0 {
            self.am_phase += 2.0 * std::f32::consts::PI * self.am_hz / sr;
            env *= 1.0 - self.am_depth * (0.5 + 0.5 * self.am_phase.sin());
        }
        if self.decay > 0.0 {
            env *= (-self.t / self.decay).exp();
        }
        let mut out = 0.0f32;
        if !self.harmonics.is_empty() {
            for (h, &w) in self.harmonics.iter().enumerate() {
                let ph = (h + 1) as f32 * 2.0 * std::f32::consts::PI * f * self.t;
                out += w * ph.sin();
            }
            out *= self.amp * env;
        } else if self.amp != 0.0 {
            self.phase += 2.0 * std::f32::consts::PI * f / sr;
            out += self.phase.sin() * self.amp * env;
        }
        if self.noise_amp > 0.0 {
            // xorshift32 white noise in [-1, 1)
            let mut x = self.noise_state;
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            self.noise_state = x;
            let white = (x as f32 / u32::MAX as f32) * 2.0 - 1.0;
            let n = match self.color {
                Color::White => white * 0.5,
                Color::Pink => {
                    // Paul Kellet's economy pink filter.
                    self.lpf = 0.99765 * self.lpf + white * 0.0990460;
                    self.lpf2 = 0.96300 * self.lpf2 + white * 0.2965164;
                    (self.lpf + self.lpf2 + white * 0.1848) * 0.25
                }
            };
            out += n * self.noise_amp;
        }
        out
    }
}

impl SignalGen {
    pub fn next_block(&mut self, len: usize, sr: f32) -> Vec<f32> {
        let mut out = Vec::with_capacity(len);
        for _ in 0..len {
            out.push(self.st.next_sample(sr));
        }
        out
    }
}

impl Source for SignalGen {
    fn next_block(&mut self, len: usize, sr: f32) -> Vec<f32> {
        SignalGen::next_block(self, len, sr)
    }
}

/// Convenience helpers kept for tests.
pub fn sine_block(freq: f32, amp: f32, len: usize, sr: f32) -> Vec<f32> {
    let mut g = SignalGen::sine(freq, amp);
    g.next_block(len, sr)
}

pub fn white_noise(len: usize) -> Vec<f32> {
    let mut g = SignalGen::noise(0.1);
    g.next_block(len, 48000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_generator_has_the_requested_pitch_and_level() {
        let sr = 48000.0;
        let mut g = SignalGen::sine(440.0, 0.25);
        let buf = g.next_block(48000, sr);
        let peak = buf.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
        assert!((peak - 0.25).abs() < 0.01, "peak {peak}");
        // count zero crossings -> pitch
        let zc = buf.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        assert!((zc as f32 - 440.0).abs() < 2.0, "zc {zc}");
    }

    #[test]
    fn noise_is_bounded_and_deterministic() {
        let mut a = SignalGen::noise(0.2);
        let mut b = SignalGen::noise(0.2);
        let x = a.next_block(256, 48000.0);
        let y = b.next_block(256, 48000.0);
        assert_eq!(x, y);
        assert!(x.iter().all(|v| v.abs() <= 0.2));
    }

    #[test]
    fn decaying_voice_falls_toward_silence() {
        let sr = 48000.0;
        let mut g = SignalGen::sine(1000.0, 0.5).with_decay(0.05);
        let a = g.next_block(4800, sr);
        let b = g.next_block(4800, sr);
        let pa = a.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
        let pb = b.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
        assert!(pb < pa * 0.3, "pa {pa} pb {pb}");
    }
}
