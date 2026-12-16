//! Audio analysis for MixMaster AI.
//!
//! Everything here is real signal processing on real samples: no synthetic scores, no
//! placeholder numbers. Given mono channel streams (or the stereo master bus) the
//! analysers produce:
//!
//! * level & dynamics: RMS, peak, crest, noise floor, SNR, dynamic range, clipping, DC;
//! * tonal shape: 8-band energy balance, 64-band spectrum for the UI, spectral centroid,
//!   flatness and 85 % rolloff;
//! * source cues: sibilance / harshness / mud / bass ratios, pitch (HPS) and harmonicity,
//!   transient (onset) rate;
//! * feedback risk: sustained narrow-band peaks above 1.5 kHz with prominence,
//!   persistence and growth;
//! * stereo: L/R correlation, width and balance for the master pair.
//!
//! Analysis windows are 4096-sample FFT frames with 50 % overlap (Hann window). Time
//! metrics use a 64-frame (≈2.7 s at 48 kHz) history; spectral metrics use an
//! exponential average over ≈0.7 s so tone changes register quickly but stay stable.

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

pub const SPECTRUM_BANDS: usize = 64;
pub const HIST_BANDS: usize = 8;
pub const BAND_EDGES: [(f32, f32); HIST_BANDS] = [
    (20.0, 60.0),
    (60.0, 150.0),
    (150.0, 400.0),
    (400.0, 1000.0),
    (1000.0, 2500.0),
    (2500.0, 5000.0),
    (5000.0, 10000.0),
    (10000.0, 20000.0),
];
pub const BAND_LABELS: [&str; HIST_BANDS] =
    ["Sub", "Bass", "Low-mid", "Mid", "High-mid", "Presence", "Brilliance", "Air"];

/// Floor used for "digital silence" in dB displays.
pub const DB_FLOOR: f32 = -120.0;

pub fn to_db(x: f32) -> f32 {
    if x <= 1e-12 {
        DB_FLOOR
    } else {
        (20.0 * x.log10()).max(DB_FLOOR)
    }
}

fn from_db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackPeak {
    pub freq_hz: f32,
    /// Level of the peak in dBFS (sine-referenced).
    pub level_db: f32,
    /// How far the peak sits above the local spectral median.
    pub prominence_db: f32,
    /// Number of consecutive analysis calls the peak has persisted.
    pub calls: u32,
    /// 0..1
    pub confidence: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelAnalysis {
    pub index: u8,
    pub active: bool,
    pub rms_db: f32,
    pub peak_db: f32,
    pub crest_db: f32,
    pub noise_floor_db: f32,
    pub snr_db: f32,
    pub dynamic_range_db: f32,
    pub clipping: bool,
    pub clip_ratio: f32,
    pub dc_offset: f32,
    pub centroid_hz: f32,
    pub flatness: f32,
    pub rolloff_hz: f32,
    /// dBFS per historical band (see BAND_EDGES / BAND_LABELS).
    pub band_db: Vec<f32>,
    /// Fraction (0..1) of total 20 Hz–20 kHz power in each band.
    pub band_share: Vec<f32>,
    /// 4.5–9 kHz power share (sibilance).
    pub sibilance: f32,
    /// 2.5–5 kHz power share (harshness).
    pub harshness: f32,
    /// 150–350 Hz power share (mud).
    pub mud: f32,
    /// 60–150 Hz power share.
    pub bass_share: f32,
    pub f0_hz: f32,
    pub harmonicity: f32,
    /// Detected onsets per second over the history window.
    pub transient_rate: f32,
    /// 64 log-spaced band levels in dBFS for the spectrum view.
    pub spectrum: Vec<f32>,
    pub feedback: Vec<FeedbackPeak>,
    pub updated_ms: u64,
    /// Origin of the level measurements: "audio" (captured PCM), "osc-meter"
    /// (console `/meters` over the network, no spectral data), or "none".
    pub level_source: String,
}

impl ChannelAnalysis {
    pub fn inactive(index: u8) -> Self {
        Self {
            index,
            active: false,
            rms_db: DB_FLOOR,
            peak_db: DB_FLOOR,
            crest_db: 0.0,
            noise_floor_db: DB_FLOOR,
            snr_db: 0.0,
            dynamic_range_db: 0.0,
            clipping: false,
            clip_ratio: 0.0,
            dc_offset: 0.0,
            centroid_hz: 0.0,
            flatness: 0.0,
            rolloff_hz: 0.0,
            band_db: vec![DB_FLOOR; HIST_BANDS],
            band_share: vec![0.0; HIST_BANDS],
            sibilance: 0.0,
            harshness: 0.0,
            mud: 0.0,
            bass_share: 0.0,
            f0_hz: 0.0,
            harmonicity: 0.0,
            transient_rate: 0.0,
            spectrum: vec![DB_FLOOR; SPECTRUM_BANDS],
            feedback: Vec::new(),
            updated_ms: 0,
            level_source: "none".into(),
        }
    }

    /// Signal analysis from console network meters alone: no audio capture, no
    /// spectrum. Headroom and clipping rules only need RMS/peak, so they work
    /// over OSC when the USB card is absent or remote from this host.
    pub fn from_meter(index: u8, rms_db: f32, peak_db: f32, clipping: bool) -> Self {
        let mut a = Self::inactive(index);
        a.active = peak_db > ACTIVE_PEAK_DB;
        a.rms_db = rms_db.max(DB_FLOOR);
        a.peak_db = peak_db.max(DB_FLOOR);
        a.crest_db = (a.peak_db - a.rms_db).max(0.0);
        a.clipping = clipping;
        a.clip_ratio = if clipping { 1.0 } else { 0.0 };
        a.level_source = "osc-meter".into();
        a
    }
}

#[derive(Debug, Clone)]
struct Frame {
    rms_db: f32,
    peak_db: f32,
    clipped: bool,
    mean: f32,
    onset: bool,
}

#[derive(Debug, Clone)]
struct FbTrack {
    calls: u32,
    level_db: f32,
    first_db: f32,
    last_call: u32,
}

pub struct ChannelAnalyzer {
    index: u8,
    sr: f32,
    n: usize,
    hop: usize,
    history: usize,
    fft: Arc<dyn Fft<f32>>,
    ifft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    pending: Vec<f32>,
    frames: VecDeque<Frame>,
    /// Exponential moving average of FFT power, length n/2+1.
    avg_power: Vec<f32>,
    avg_init: bool,
    prev_mag: Vec<f32>,
    fb_tracks: HashMap<usize, FbTrack>,
    call: u32,
    /// Per-bin band assignment (index into BAND_EDGES) computed once.
    band_of_bin: Vec<Option<usize>>,
    band_edges_bins: Vec<(usize, usize)>,
    /// Cached spectrum-band bin edges (start bin per log band).
    spec_bin_of_band: Vec<usize>,
    last: ChannelAnalysis,
}

// ---- tuning constants (all thresholds in one place, documented in docs/ARCHITECTURE.md) ----
const AVG_ALPHA: f32 = 0.07; // spectral EMA ≈ 14 frames ≈ 0.6 s
const ONSET_FLUX: f32 = 0.30;
const ONSET_RISE_DB: f32 = 2.5;
const ONSET_FLOOR_DB: f32 = -48.0;
const ACTIVE_PEAK_DB: f32 = -55.0;
// Full-scale digital ceiling. A pure sine at amplitude 1.0 samples at most 0.998 at
// 1 kHz / 48 kHz, so 0.999 flags genuine flat-topped / overs rather than touching FS.
const CLIP_LEVEL: f32 = 0.999;
const FB_FMIN: f32 = 1500.0;
const FB_FMAX: f32 = 12000.0;
const FB_PROMINENCE_DB: f32 = 14.0;
const FB_MIN_LEVEL_DB: f32 = -42.0;
const FB_MIN_CALLS: u32 = 3;
const FB_LOCAL_BINS: usize = 40; // ±470 Hz at 48 kHz / 4096

impl ChannelAnalyzer {
    pub fn new(index: u8, sample_rate: f32) -> Self {
        Self::with_config(index, sample_rate, 4096, 2048, 64)
    }

    pub fn with_config(index: u8, sample_rate: f32, n: usize, hop: usize, history: usize) -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(n);
        let ifft = planner.plan_fft_inverse(n);
        let window: Vec<f32> = (0..n)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (n as f32 - 1.0)).cos())
            .collect();
        let bins = n / 2 + 1;
        let hz_per_bin = sample_rate / n as f32;

        // Historical band assignment per bin.
        let mut band_of_bin = vec![None; bins];
        let mut band_edges_bins = vec![(0usize, 0usize); HIST_BANDS];
        for (bi, &(lo, hi)) in BAND_EDGES.iter().enumerate() {
            let start = ((lo / hz_per_bin).ceil() as usize).max(1).min(bins - 1);
            let end = ((hi / hz_per_bin).floor() as usize).min(bins - 1);
            band_edges_bins[bi] = (start, end);
            for k in start..=end {
                if k < bins {
                    band_of_bin[k] = Some(bi);
                }
            }
        }
        // 64 log-spaced spectrum bands, 20 Hz .. 20 kHz. Each band is the *highest*
        // FFT bin at or below its upper edge, so low bands repeat the nearest bin
        // instead of showing holes.
        let mut spec_bin_of_band = Vec::with_capacity(SPECTRUM_BANDS);
        for i in 0..SPECTRUM_BANDS {
            let hi_f = 20.0 * 1000f32.powf((i + 1) as f32 / SPECTRUM_BANDS as f32);
            let k = ((hi_f / hz_per_bin).floor() as usize).clamp(1, bins - 1);
            spec_bin_of_band.push(k);
        }

        Self {
            index,
            sr: sample_rate,
            n,
            hop,
            history,
            fft,
            ifft,
            window,
            pending: Vec::with_capacity(n * 2),
            frames: VecDeque::with_capacity(history),
            avg_power: vec![0.0; bins],
            avg_init: false,
            prev_mag: vec![0.0; bins],
            fb_tracks: HashMap::new(),
            call: 0,
            band_of_bin,
            band_edges_bins,
            spec_bin_of_band,
            last: ChannelAnalysis::inactive(index),
        }
    }

    pub fn index(&self) -> u8 {
        self.index
    }

    pub fn sample_rate(&self) -> f32 {
        self.sr
    }

    pub fn fft_size(&self) -> usize {
        self.n
    }

    /// Feed samples (mono). Processes as many full FFT frames as are available.
    pub fn push(&mut self, samples: &[f32]) {
        self.pending.extend_from_slice(samples);
        while self.pending.len() >= self.n {
            self.process_frame();
            // Slide by hop: keep overlap. drain() on a Vec is O(n) but n is small.
            self.pending.drain(..self.hop);
        }
        // Guard against unbounded growth if a caller pushes without ever filling a frame.
        if self.pending.len() > self.n * 4 {
            let keep = self.n;
            let start = self.pending.len() - keep;
            self.pending.drain(..start);
        }
    }

    fn process_frame(&mut self) {
        let n = self.n;
        let buf = &self.pending[..n];
        // Time-domain stats.
        let mut peak = 0.0f32;
        let mut sum_sq = 0.0f64;
        let mut sum = 0.0f64;
        let mut clipped = false;
        let mut prev_near = false;
        for &s in buf {
            let a = s.abs();
            if a > peak {
                peak = a;
            }
            // An over (> 0 dBFS) is clipping immediately; touching the ceiling counts
            // only when samples stick there (flat top), not for an isolated sine peak.
            if a > 1.0 || (a >= CLIP_LEVEL && prev_near) {
                clipped = true;
            }
            prev_near = a >= CLIP_LEVEL;
            sum_sq += (s as f64) * (s as f64);
            sum += s as f64;
        }
        let rms = (sum_sq / n as f64).sqrt() as f32;
        let rms_db = if rms <= 1e-6 { DB_FLOOR } else { (20.0 * rms.log10()).max(DB_FLOOR) };
        let peak_db = to_db(peak);
        let mean = (sum / n as f64) as f32;

        // Windowed FFT.
        let mut cbuf: Vec<Complex<f32>> = (0..n)
            .map(|i| Complex::new(buf[i] * self.window[i], 0.0))
            .collect();
        self.fft.process(&mut cbuf);
        let bins = n / 2 + 1;
        let mut mag = vec![0.0f32; bins];
        let mut power = vec![0.0f32; bins];
        let mut flux_num = 0.0f32;
        let mut flux_den = 0.0f32;
        for k in 0..bins {
            let m = cbuf[k].norm();
            mag[k] = m;
            power[k] = m * m;
            let d = m - self.prev_mag[k];
            if d > 0.0 {
                flux_num += d;
            }
            flux_den += self.prev_mag[k];
        }
        let flux = if flux_den > 1e-9 { flux_num / flux_den } else { 0.0 };

        // Spectral EMA.
        if !self.avg_init {
            self.avg_power.copy_from_slice(&power);
            self.avg_init = true;
        } else {
            for k in 0..bins {
                self.avg_power[k] = self.avg_power[k] * (1.0 - AVG_ALPHA) + power[k] * AVG_ALPHA;
            }
        }
        self.prev_mag.copy_from_slice(&mag);

        // Onset detection: spectral flux spike plus a real level rise.
        let prev_rms = self.frames.back().map(|f| f.rms_db).unwrap_or(DB_FLOOR);
        let onset = flux > ONSET_FLUX && (rms_db - prev_rms) > ONSET_RISE_DB && rms_db > ONSET_FLOOR_DB;

        self.frames.push_back(Frame { rms_db, peak_db, clipped, mean, onset });
        while self.frames.len() > self.history {
            self.frames.pop_front();
        }
    }

    /// Compute an analysis snapshot from the accumulated frames and spectral average.
    /// Calling this also advances feedback-persistence tracking (one "call" per call).
    pub fn analyze(&mut self) -> ChannelAnalysis {
        self.call = self.call.wrapping_add(1);
        let mut out = ChannelAnalysis::inactive(self.index);
        out.updated_ms = now_ms();

        let bins = self.n / 2 + 1;
        let hz_per_bin = self.sr / self.n as f32;
        let nf = self.n as f32;

        // Amplitude (sine-referenced) per bin: a full-scale sine peaks at 4*|X|/N.
        let amp: Vec<f32> = (0..bins).map(|k| 4.0 * self.avg_power[k].sqrt() / nf).collect();
        let amp_db: Vec<f32> = amp.iter().map(|&a| to_db(a)).collect();

        // ---- 64 log spectrum bands (peak bin in each band) ----
        out.spectrum = self
            .spec_bin_of_band
            .iter()
            .map(|&k| amp_db[k.min(bins - 1)])
            .collect();

        if self.frames.is_empty() {
            return out.clone();
        }

        // ---- time-domain stats over history ----
        let count = self.frames.len() as f32;
        let mean_power = self.frames.iter().map(|f| from_db(f.rms_db).powi(2)).sum::<f32>() / count;
        let rms_db = if mean_power <= 1e-12 { DB_FLOOR } else { (10.0 * mean_power.log10()).max(DB_FLOOR) };
        let peak_db = self.frames.iter().map(|f| f.peak_db).fold(DB_FLOOR, f32::max);
        let clipped_frames = self.frames.iter().filter(|f| f.clipped).count();
        let onsets = self.frames.iter().filter(|f| f.onset).count();
        let window_secs = count * (self.hop as f32 / self.sr);
        let mut rmss: Vec<f32> = self.frames.iter().map(|f| f.rms_db).collect();
        rmss.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let pct = |p: f32| -> f32 {
            let i = ((rmss.len() as f32 - 1.0) * p).round() as usize;
            rmss[i.min(rmss.len() - 1)]
        };
        let noise_floor = pct(0.05);
        let p95 = pct(0.95);
        let mean_dc = self.frames.iter().map(|f| f.mean).sum::<f32>() / count;

        out.rms_db = rms_db;
        out.peak_db = peak_db;
        out.crest_db = (peak_db - rms_db).max(0.0);
        out.noise_floor_db = noise_floor;
        out.snr_db = ((rms_db - noise_floor).max(0.0)).min(90.0);
        out.dynamic_range_db = (p95 - noise_floor).max(0.0);
        out.clipping = clipped_frames > 0;
        out.clip_ratio = clipped_frames as f32 / count;
        out.dc_offset = mean_dc;
        out.transient_rate = if window_secs > 0.0 { onsets as f32 / window_secs } else { 0.0 };
        out.active = peak_db > ACTIVE_PEAK_DB;
        out.level_source = "audio".into();

        if !out.active {
            // Spectrum is still informative (noise), but tonal features are meaningless.
            return out;
        }

        // ---- band energies ----
        let (_, total_p) = self.band_sum(1, bins - 1);
        let mut band_db = vec![DB_FLOOR; HIST_BANDS];
        let mut band_share = vec![0.0f32; HIST_BANDS];
        for (bi, &(s, e)) in self.band_edges_bins.iter().enumerate() {
            if s > e || e >= bins {
                continue;
            }
            let (p, _) = self.band_sum(s, e);
            band_db[bi] = to_db(4.0 * p.sqrt() / nf);
            band_share[bi] = if total_p > 0.0 { p / total_p } else { 0.0 };
        }
        out.band_db = band_db;
        out.band_share = band_share;
        let band_share_between = |lo: f32, hi: f32| -> f32 {
            let mut p = 0.0f32;
            for k in 1..bins {
                let f = k as f32 * hz_per_bin;
                if f >= lo && f < hi {
                    p += self.avg_power[k];
                }
            }
            if total_p > 0.0 {
                p / total_p
            } else {
                0.0
            }
        };
        out.sibilance = band_share_between(4500.0, 9000.0);
        out.harshness = band_share_between(2500.0, 5000.0);
        out.mud = band_share_between(150.0, 350.0);
        out.bass_share = band_share_between(60.0, 150.0);

        // ---- centroid, flatness, rolloff ----
        let mut num = 0.0f64;
        let mut den = 0.0f64;
        let mut cum = 0.0f64;
        let mut rolloff = 0.0f32;
        let (mut log_sum, mut lin_sum, mut n_flat) = (0.0f64, 0.0f64, 0usize);
        for k in 1..bins {
            let f = k as f32 * hz_per_bin;
            let p = self.avg_power[k] as f64;
            num += f as f64 * p;
            den += p;
            if f >= 100.0 && f <= 10000.0 {
                log_sum += (p + 1e-12).ln();
                lin_sum += p;
                n_flat += 1;
            }
        }
        out.centroid_hz = if den > 0.0 { (num / den) as f32 } else { 0.0 };
        if n_flat > 0 {
            let geo = (log_sum / n_flat as f64).exp();
            let arith = lin_sum / n_flat as f64;
            out.flatness = if arith > 0.0 { (geo / arith) as f32 } else { 0.0 };
        }
        let target = den * 0.85;
        let mut acc = 0.0f64;
        for k in 1..bins {
            acc += self.avg_power[k] as f64;
            if acc >= target {
                rolloff = k as f32 * hz_per_bin;
                break;
            }
        }
        out.rolloff_hz = rolloff;

        // ---- pitch (harmonic product spectrum) ----
        let (f0, harm) = self.detect_pitch();
        out.f0_hz = f0;
        out.harmonicity = harm;

        // ---- feedback risk ----
        out.feedback = self.detect_feedback(&amp, &amp_db, hz_per_bin);

        self.last = out.clone();
        out
    }

    fn band_sum(&self, start: usize, end: usize) -> (f32, f32) {
        let bins = self.avg_power.len();
        let end = end.min(bins - 1);
        let mut p = 0.0f32;
        for k in start..=end {
            p += self.avg_power[k];
        }
        (p, p)
    }

    /// Fundamental-frequency estimate via the real cepstrum of the averaged spectrum.
    ///
    /// The log-power spectrum of a periodic source shows a comb; its inverse FFT has a
    /// peak at the period (quefrency = sr / f0). Picking the *first* peak within 15 %
    /// of the global maximum avoids the octave error that pure HPS suffers on
    /// single-tone sources. Returns (0.0, 0.0) when no stable period is present.
    fn detect_pitch(&self) -> (f32, f32) {
        let n = self.n;
        let bins = n / 2 + 1;
        let qmin = (self.sr / 1100.0).floor() as usize;
        let qmax = ((self.sr / 55.0).ceil() as usize).min(n / 2 - 1);
        if qmax <= qmin + 4 {
            return (0.0, 0.0);
        }
        // log power, mirrored for a real-signal inverse FFT
        let mut cbuf: Vec<Complex<f32>> = vec![Complex::new(0.0, 0.0); n];
        for k in 0..bins {
            let v = (self.avg_power[k] + 1e-16).ln();
            cbuf[k] = Complex::new(v, 0.0);
            if k > 0 && k < n - k {
                cbuf[n - k] = Complex::new(v, 0.0);
            }
        }
        self.ifft.process(&mut cbuf);
        let cep: Vec<f32> = (0..n / 2).map(|q| cbuf[q].re).collect();
        let seg = &cep[qmin..=qmax];
        let mean = seg.iter().sum::<f32>() / seg.len() as f32;
        let var = seg.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / seg.len() as f32;
        let std = var.sqrt().max(1e-9);
        let cmax = seg.iter().cloned().fold(f32::MIN, f32::max);
        // local maxima in the search band
        let mut peaks: Vec<(usize, f32)> = Vec::new();
        for q in (qmin + 1)..qmax {
            let v = cep[q];
            if v > cep[q - 1] && v >= cep[q + 1] {
                peaks.push((q, v));
            }
        }
        // First peak (smallest period) that is at least 85 % of the global maximum.
        let chosen = peaks
            .iter()
            .filter(|p| p.1 >= cmax * 0.85)
            .min_by_key(|p| p.0)
            .copied();
        let Some((q, v)) = chosen else {
            return (0.0, 0.0);
        };
        // Confidence from how far the peak towers over the cepstral noise floor.
        let z = (v - mean) / std;
        let confidence = (z / 7.0).clamp(0.0, 1.0);
        if confidence < 0.3 {
            return (0.0, 0.0);
        }
        // Parabolic interpolation on the peak for sub-sample precision.
        let (y0, y1, y2) = (cep[q - 1], cep[q], cep[q + 1]);
        let denom = y0 - 2.0 * y1 + y2;
        let delta = if denom.abs() > 1e-12 { 0.5 * (y0 - y2) / denom } else { 0.0 };
        let period = q as f32 + delta.clamp(-0.5, 0.5);
        let f0 = self.sr / period.max(1.0);
        if !(50.0..=1200.0).contains(&f0) {
            return (0.0, 0.0);
        }
        (f0, confidence)
    }


    fn detect_feedback(&mut self, amp: &[f32], amp_db: &[f32], hz_per_bin: f32) -> Vec<FeedbackPeak> {
        let bins = amp.len();
        let kmin = (FB_FMIN / hz_per_bin).ceil() as usize;
        let kmax = ((FB_FMAX / hz_per_bin).floor() as usize).min(bins - 1);
        // Candidate narrow peaks: local max with >= FB_PROMINENCE_DB above local median.
        let mut candidates: Vec<(usize, f32, f32)> = Vec::new(); // (bin, prom_db, level_db)
        let mut k = kmin.max(2);
        while k < kmax {
            if amp[k] > amp[k - 1] && amp[k] >= amp[k + 1] && amp_db[k] >= FB_MIN_LEVEL_DB {
                let lo = k.saturating_sub(FB_LOCAL_BINS).max(1);
                let hi = (k + FB_LOCAL_BINS).min(bins - 1);
                let mut neigh: Vec<f32> = (lo..=hi)
                    .filter(|&j| j + 2 < k || j > k + 2)
                    .map(|j| amp[j])
                    .collect();
                if neigh.len() >= 8 {
                    neigh.sort_by(|a, b| a.partial_cmp(b).unwrap());
                    let med = neigh[neigh.len() / 2].max(1e-9);
                    let prom = 20.0 * (amp[k] / med).log10();
                    if prom >= FB_PROMINENCE_DB {
                        candidates.push((k, prom, amp_db[k]));
                        k += 3;
                        continue;
                    }
                }
            }
            k += 1;
        }
        // Update tracks.
        let call = self.call;
        let mut matched: Vec<usize> = Vec::new();
        for &(bin, prom, lvl) in &candidates {
            let found = self
                .fb_tracks
                .iter()
                .find(|(tb, t)| t.last_call != call && tb.abs_diff(bin) <= 3)
                .map(|(tb, _)| *tb);
            match found {
                Some(tb) => {
                    let t = self.fb_tracks.get_mut(&tb).unwrap();
                    t.calls = t.calls.saturating_add(1);
                    t.level_db = lvl;
                    t.last_call = call;
                    matched.push(tb);
                }
                None => {
                    self.fb_tracks.insert(
                        bin,
                        FbTrack { calls: 1, level_db: lvl, first_db: lvl, last_call: call },
                    );
                    matched.push(bin);
                    let _ = prom;
                }
            }
        }
        // Decay tracks that were not seen this call.
        self.fb_tracks.retain(|_, t| {
            if t.last_call == call {
                true
            } else {
                t.calls = t.calls.saturating_sub(1);
                t.calls >= 1
            }
        });

        let mut out: Vec<FeedbackPeak> = Vec::new();
        for (&bin, t) in self.fb_tracks.iter() {
            if t.calls >= FB_MIN_CALLS {
                let prom = candidates
                    .iter()
                    .find(|c| c.0.abs_diff(bin) <= 3)
                    .map(|c| c.1)
                    .unwrap_or(FB_PROMINENCE_DB);
                let growth = (t.level_db - t.first_db).max(0.0);
                let conf = (((prom - 10.0) / 15.0).clamp(0.0, 0.85)
                    + ((t.calls as f32 - 2.0) / 6.0).clamp(0.0, 0.10)
                    + (growth / 6.0).clamp(0.0, 0.05))
                    .clamp(0.0, 1.0);
                out.push(FeedbackPeak {
                    freq_hz: bin as f32 * hz_per_bin,
                    level_db: t.level_db,
                    prominence_db: prom,
                    calls: t.calls,
                    confidence: conf,
                });
            }
        }
        out.sort_by(|a, b| b.confidence.partial_cmp(&a.confidence).unwrap());
        out.truncate(3);
        out
    }

    /// Last analysis result (cheap accessor).
    pub fn last(&self) -> &ChannelAnalysis {
        &self.last
    }

    /// Clear history (e.g. when the audio source changes).
    pub fn reset(&mut self) {
        self.frames.clear();
        self.pending.clear();
        self.avg_power.iter_mut().for_each(|v| *v = 0.0);
        self.avg_init = false;
        self.prev_mag.iter_mut().for_each(|v| *v = 0.0);
        self.fb_tracks.clear();
        self.last = ChannelAnalysis::inactive(self.index);
    }
}

/// Stereo relationship analysis of the master L/R pair.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct StereoAnalysis {
    /// +1 = mono/identical, 0 = uncorrelated, -1 = out of phase.
    pub correlation: f32,
    /// 0 % = mono, 50 % = uncorrelated, 100 % = fully out of phase.
    pub width_pct: f32,
    pub l_rms_db: f32,
    pub r_rms_db: f32,
    /// L minus R level in dB (positive = L louder).
    pub balance_db: f32,
    pub clipping: bool,
}

pub struct StereoAnalyzer {
    l2: f32,
    r2: f32,
    lr: f32,
    l_peak: f32,
    r_peak: f32,
    alpha: f32,
    init: bool,
}

impl Default for StereoAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl StereoAnalyzer {
    pub fn new() -> Self {
        Self { l2: 0.0, r2: 0.0, lr: 0.0, l_peak: 0.0, r_peak: 0.0, alpha: 0.06, init: false }
    }

    pub fn push(&mut self, l: &[f32], r: &[f32]) {
        let n = l.len().min(r.len());
        if n == 0 {
            return;
        }
        let (mut l2, mut r2, mut lr, mut lp, mut rp) = (0.0f64, 0.0f64, 0.0f64, 0.0f32, 0.0f32);
        for i in 0..n {
            let a = l[i] as f64;
            let b = r[i] as f64;
            l2 += a * a;
            r2 += b * b;
            lr += a * b;
            lp = lp.max(l[i].abs());
            rp = rp.max(r[i].abs());
        }
        let l2 = (l2 / n as f64) as f32;
        let r2 = (r2 / n as f64) as f32;
        let lr = (lr / n as f64) as f32;
        if !self.init {
            self.l2 = l2;
            self.r2 = r2;
            self.lr = lr;
            self.l_peak = lp;
            self.r_peak = rp;
            self.init = true;
        } else {
            let a = self.alpha;
            self.l2 = self.l2 * (1.0 - a) + l2 * a;
            self.r2 = self.r2 * (1.0 - a) + r2 * a;
            self.lr = self.lr * (1.0 - a) + lr * a;
            self.l_peak = self.l_peak.max(lp);
            self.r_peak = self.r_peak.max(rp);
        }
    }

    pub fn analyze(&mut self) -> StereoAnalysis {
        let denom = (self.l2 * self.r2).sqrt();
        let corr = if denom > 1e-12 { (self.lr / denom).clamp(-1.0, 1.0) } else { 0.0 };
        let l_rms = self.l2.sqrt();
        let r_rms = self.r2.sqrt();
        let out = StereoAnalysis {
            correlation: corr,
            width_pct: ((1.0 - corr) * 50.0).clamp(0.0, 100.0),
            l_rms_db: to_db(l_rms),
            r_rms_db: to_db(r_rms),
            balance_db: if l_rms < 1e-9 && r_rms < 1e-9 {
                0.0
            } else {
                // One-sided signal is a real imbalance, not 0 dB: floor the quiet
                // side so 20·log10(L/R) saturates at ±60 dB instead of dividing by zero.
                (20.0 * (l_rms.max(1e-9) / r_rms.max(1e-9)).log10()).clamp(-60.0, 60.0)
            },
            clipping: self.l_peak >= CLIP_LEVEL || self.r_peak >= CLIP_LEVEL,
        };
        // Decay peaks so clipping clears once the operator backs the master off.
        self.l_peak *= 0.7;
        self.r_peak *= 0.7;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::{sine_block, white_noise, SignalGen};

    fn feed(an: &mut ChannelAnalyzer, gen: &mut SignalGen, seconds: f32) {
        let sr = an.sample_rate();
        let total = (sr * seconds) as usize;
        let mut done = 0;
        while done < total {
            let chunk = (total - done).min(1024);
            let buf = gen.next_block(chunk, sr);
            an.push(&buf);
            done += chunk;
        }
    }

    #[test]
    fn full_scale_sine_reads_zero_dbfs_and_correct_frequency() {
        let mut an = ChannelAnalyzer::new(1, 48000.0);
        let mut g = SignalGen::sine(1000.0, 1.0);
        feed(&mut an, &mut g, 2.0);
        let a = an.analyze();
        assert!(a.active);
        assert!((a.rms_db - -3.01).abs() < 0.6, "rms {}", a.rms_db);
        assert!((a.peak_db - 0.0).abs() < 0.6, "peak {}", a.peak_db);
        assert!((a.f0_hz - 1000.0).abs() < 30.0, "f0 {}", a.f0_hz);
        assert!(a.harmonicity > 0.2, "harm {}", a.harmonicity);
        let peak_idx = a
            .spectrum
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .map(|(i, _)| i)
            .unwrap();
        // 64 bands 20..20000, band hi edge = 20*1000^((i+1)/64)
        let band_hi = 20.0 * 1000f32.powf((peak_idx + 1) as f32 / 64.0);
        assert!(band_hi > 700.0 && band_hi < 1500.0, "peak band {peak_idx} hi {band_hi}");
        assert!(!a.clipping, "peak {} clip_ratio {}", a.peak_db, a.clip_ratio);
    }

    #[test]
    fn half_amplitude_sine_is_six_db_lower() {
        let mut an = ChannelAnalyzer::new(1, 48000.0);
        let mut g = SignalGen::sine(440.0, 0.5);
        feed(&mut an, &mut g, 2.0);
        let a = an.analyze();
        assert!((a.rms_db - -9.03).abs() < 0.6, "rms {}", a.rms_db);
        assert!((a.peak_db - -6.02).abs() < 0.6, "peak {}", a.peak_db);
    }

    #[test]
    fn clipping_is_detected() {
        let mut an = ChannelAnalyzer::new(1, 48000.0);
        let mut g = SignalGen::sine(200.0, 1.2);
        feed(&mut an, &mut g, 1.0);
        let a = an.analyze();
        assert!(a.clipping);
        assert!(a.clip_ratio > 0.3);
    }

    #[test]
    fn noise_floor_and_snr_across_silence() {
        let mut an = ChannelAnalyzer::new(1, 48000.0);
        // 1.5 s of near-silence at -80 dBFS, then 1 s of a -20 dBFS tone.
        let mut n = SignalGen::noise(0.0001);
        feed(&mut an, &mut n, 1.5);
        let mut s = SignalGen::sine(1000.0, 0.1);
        feed(&mut an, &mut s, 1.0);
        let a = an.analyze();
        assert!(a.snr_db > 40.0, "snr {}", a.snr_db);
        assert!(a.dynamic_range_db > 30.0, "dr {}", a.dynamic_range_db);
        assert!(a.noise_floor_db < -70.0, "nf {}", a.noise_floor_db);
    }

    #[test]
    fn spectral_balance_finds_mud_and_sibilance() {
        let mut mud = ChannelAnalyzer::new(1, 48000.0);
        let mut g = SignalGen::sine(250.0, 0.5);
        feed(&mut mud, &mut g, 2.0);
        let am = mud.analyze();
        assert!(am.mud > 0.8, "mud share {}", am.mud);

        let mut sib = ChannelAnalyzer::new(1, 48000.0);
        let mut g2 = SignalGen::sine(7000.0, 0.5);
        feed(&mut sib, &mut g2, 2.0);
        let asb = sib.analyze();
        assert!(asb.sibilance > 0.8, "sibilance share {}", asb.sibilance);
        assert!(asb.centroid_hz > 4000.0);
    }

    #[test]
    fn transient_rate_counts_bursts() {
        let mut an = ChannelAnalyzer::new(1, 48000.0);
        // 4 bursts of 60 ms per second for 4 seconds -> ~4/s (0.24 s active of each 1 s)
        let sr = 48000.0f32;
        let secs = 4.0;
        let total = (sr * secs) as usize;
        let mut buf = vec![0.0f32; total];
        for b in 0..(4 * 4usize) {
            let start = (b as f32 * 0.25 * sr) as usize;
            for i in 0..(0.05 * sr) as usize {
                if start + i < total {
                    let t = i as f32 / sr;
                    buf[start + i] = (2.0 * std::f32::consts::PI * 800.0 * t).sin() * 0.4;
                }
            }
        }
        an.push(&buf);
        let a = an.analyze();
        assert!(a.transient_rate > 1.0, "rate {}", a.transient_rate);
    }

    #[test]
    fn sustained_narrowband_peak_is_flagged_as_feedback() {
        let mut an = ChannelAnalyzer::new(1, 48000.0);
        let mut g = SignalGen::sine(4200.0, 0.2);
        feed(&mut an, &mut g, 1.5);
        let mut found = false;
        for _ in 0..5 {
            feed(&mut an, &mut g, 0.5);
            let a = an.analyze();
            if a.feedback.iter().any(|p| (p.freq_hz - 4200.0).abs() < 120.0) {
                found = true;
                break;
            }
        }
        assert!(found, "no feedback peak flagged");
    }

    #[test]
    fn broadband_noise_is_not_flagged_as_feedback() {
        let mut an = ChannelAnalyzer::new(1, 48000.0);
        let mut g = SignalGen::noise(0.2);
        for _ in 0..6 {
            let buf = g.next_block(24000, 48000.0);
            an.push(&buf);
            let a = an.analyze();
            assert!(a.feedback.is_empty(), "false feedback: {:?}", a.feedback);
            let _ = &mut an;
        }
        let _ = white_noise(100);
        let _ = sine_block(440.0, 0.1, 100, 48000.0);
    }

    #[test]
    fn stereo_analyzer_measures_correlation() {
        let mut st = StereoAnalyzer::new();
        let n = 4800;
        let l: Vec<f32> = (0..n).map(|i| (i as f32 * 0.05).sin()).collect();
        let r = l.clone();
        for _ in 0..20 {
            st.push(&l, &r);
        }
        let a = st.analyze();
        assert!(a.correlation > 0.99, "corr {}", a.correlation);
        assert!(a.width_pct < 1.0);

        let mut st2 = StereoAnalyzer::new();
        let r2: Vec<f32> = l.iter().map(|v| -v).collect();
        for _ in 0..20 {
            st2.push(&l, &r2);
        }
        let a2 = st2.analyze();
        assert!(a2.correlation < -0.99, "corr {}", a2.correlation);
        assert!(a2.width_pct > 99.0);
    }
}
