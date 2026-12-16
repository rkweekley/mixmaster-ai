//! OSC-side signal analysis: subscribe to the console's `/meters/*` pages and
//! derive per-channel level statistics without any audio capture.
//!
//! The X32 streams meter blobs as OSC `,b` messages containing a little-endian
//! `[u32 byte_len][u32 count][f32; count]` payload. We request page `/meters/1`
//! (96 floats: 32 input channel post-fader levels + 32 gate gain reductions +
//! 32 dynamics gain reductions) and use the first 32 floats as linear channel
//! levels. Pages `/4` and `/13` begin with the same 32 channel levels, so they
//! are accepted too.
//!
//! Nothing here requires audio: when capture is unavailable (or this host is
//! remote from the USB card) the meters still give peak/RMS/clipping, which is
//! what the headroom, dynamics and verification logic actually consumes.
//! Spectral fields remain unmeasured and are reported as such by `brain`.

use crate::osc::{Message, Value};
use serde::{Deserialize, Serialize};

pub const INPUT_CHANNELS: usize = 32;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MeterLevel {
    /// 1-based input channel strip number.
    pub channel: u8,
    /// Linear RMS over the frames drained since the last call (1.0 = 0 dBFS).
    pub rms: f32,
    /// Linear peak over the frames drained since the last call (1.0 = 0 dBFS).
    pub peak: f32,
}

#[derive(Debug, Clone, Copy)]
struct Acc {
    sum_sq: f64,
    peak: f32,
    count: u32,
}

impl Default for Acc {
    fn default() -> Self {
        Self { sum_sq: 0.0, peak: 0.0, count: 0 }
    }
}

/// Rolling accumulator for `/meters/1` frames drained once per pipeline cycle.
#[derive(Debug, Clone)]
pub struct MeterBank {
    acc: Vec<Acc>,
    last: Vec<MeterLevel>,
    last_frame_ms: u64,
    frames: u64,
}

impl Default for MeterBank {
    fn default() -> Self {
        Self::new()
    }
}

impl MeterBank {
    pub fn new() -> Self {
        Self { acc: vec![Acc::default(); INPUT_CHANNELS], last: Vec::new(), last_frame_ms: 0, frames: 0 }
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn last_frame_ms(&self) -> u64 {
        self.last_frame_ms
    }

    /// True when a meter frame arrived within `max_age_ms` of `now_ms`.
    pub fn fresh(&self, now_ms: u64, max_age_ms: u64) -> bool {
        self.last_frame_ms != 0 && now_ms.saturating_sub(self.last_frame_ms) <= max_age_ms
    }

    pub fn ingest(&mut self, addr: &str, vals: &[f32], now_ms: u64) {
        let page = addr.trim_start_matches('/');
        let wants_channels = matches!(page, "meters/1" | "meters/4" | "meters/13" | "meters")
            || addr == "/meters";
        if !wants_channels || vals.len() < INPUT_CHANNELS {
            return;
        }
        let now_ms = if now_ms == 0 { 1 } else { now_ms };
        for (i, &v) in vals.iter().take(INPUT_CHANNELS).enumerate() {
            if !v.is_finite() {
                continue;
            }
            let a = v.abs().min(16.0);
            let acc = &mut self.acc[i];
            acc.sum_sq += (a as f64) * (a as f64);
            acc.peak = acc.peak.max(a);
            acc.count = acc.count.saturating_add(1);
        }
        self.last_frame_ms = now_ms;
        self.frames = self.frames.saturating_add(1);
    }

    /// Flush per-channel RMS/peak. Returns an empty list when no frame arrived
    /// within `max_age_ms` (stale/silent console) so no decisions run on old data.
    pub fn drain(&mut self, now_ms: u64, max_age_ms: u64) -> Vec<MeterLevel> {
        if !self.fresh(now_ms, max_age_ms) {
            for acc in &mut self.acc {
                *acc = Acc::default();
            }
            self.last.clear();
            return Vec::new();
        }
        let mut out = Vec::new();
        for (i, acc) in self.acc.iter_mut().enumerate() {
            if acc.count > 0 {
                let rms = (acc.sum_sq / acc.count as f64).sqrt() as f32;
                out.push(MeterLevel {
                    channel: (i + 1) as u8,
                    rms,
                    peak: acc.peak,
                });
            }
            *acc = Acc::default();
        }
        if !out.is_empty() {
            self.last = out;
        }
        // Cycles can land between frames; keep showing the last fresh frame.
        self.last.clone()
    }
}

/// Extract float meter values from a console reply. Accepts `,b` blobs with the
/// documented `[len][count][f32; count]` header, tolerates a header-less raw
/// float blob, and ignores non-meter addresses.
pub fn parse_reply(m: &Message) -> Option<Vec<f32>> {
    if !is_meter_address(&m.addr) {
        return None;
    }
    for v in &m.args {
        if let Value::Blob(b) = v {
            if let Some(vals) = decode_blob(b) {
                return Some(vals);
            }
        }
    }
    None
}

pub fn is_meter_address(addr: &str) -> bool {
    addr == "/meters" || addr.starts_with("/meters/") || addr.starts_with("/x_meters")
}

fn decode_blob(b: &[u8]) -> Option<Vec<f32>> {
    if b.len() >= 8 {
        let count = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize;
        if count > 0 && count <= 4096 && b.len() >= 8 + count * 4 {
            let mut out = Vec::with_capacity(count);
            for c in b[8..8 + count * 4].chunks_exact(4) {
                out.push(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
            }
            return Some(out);
        }
    }
    // Header-less fallback: a pure float32 array.
    if b.len() >= 4 * INPUT_CHANNELS && b.len() % 4 == 0 {
        let mut out = Vec::with_capacity(b.len() / 4);
        for c in b.chunks_exact(4) {
            out.push(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
        }
        return Some(out);
    }
    None
}

/// OSC blob for a float meter page (used by the simulator and tests).
pub fn encode_blob(vals: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + vals.len() * 4);
    out.extend_from_slice(&((vals.len() * 4) as u32).to_le_bytes());
    out.extend_from_slice(&(vals.len() as u32).to_le_bytes());
    for v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blob_msg(addr: &str, vals: &[f32]) -> Message {
        Message::with(addr, vec![Value::Blob(encode_blob(vals))])
    }

    #[test]
    fn parses_float_blob_and_tolerates_raw_blob() {
        let vals: Vec<f32> = (0..96).map(|i| i as f32 / 100.0).collect();
        let m = blob_msg("/meters/1", &vals);
        let got = parse_reply(&m).expect("parsed");
        assert_eq!(got.len(), 96);
        assert!((got[31] - 0.31).abs() < 1e-6);

        let raw = Message::with("/meters/1", vec![Value::Blob(vals.iter().flat_map(|v| v.to_le_bytes()).collect())]);
        assert_eq!(parse_reply(&raw).unwrap().len(), 96);
        assert!(parse_reply(&Message::new("/ch/01/mix/fader")).is_none());
    }

    #[test]
    fn bank_drains_rms_peak_and_goes_stale() {
        let mut bank = MeterBank::new();
        let mut frame = vec![0.0f32; 96];
        frame[0] = 0.5;
        frame[1] = 1.0;
        bank.ingest("/meters/1", &frame, 1000);
        frame[0] = 0.25;
        frame[1] = 0.5;
        bank.ingest("/meters/1", &frame, 1100);
        let out = bank.drain(1200, 2000);
        // Every subscribed channel reports (zeros included) so downstream can
        // distinguish "silent channel" from "missing channel".
        assert_eq!(out.len(), 32);
        let rms0 = ((0.25f64 + 0.0625) / 2.0).sqrt() as f32;
        assert!((out[0].rms - rms0).abs() < 1e-5);
        assert!((out[1].peak - 1.0).abs() < 1e-6);
        assert!(out[2..].iter().all(|l| l.rms == 0.0 && l.peak == 0.0));
        // stale data is never returned
        assert!(bank.drain(10_000, 2000).is_empty());
    }
}
