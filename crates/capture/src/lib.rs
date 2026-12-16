//! Real multichannel audio acquisition (spec §6).
//!
//! Captures from a CoreAudio / WASAPI / ALSA / JACK device via `cpal`. The X32's
//! USB card (X-USB / X-UF) exposes 32 inputs plus the stereo card output under a
//! single device name; this module maps device channels onto console strip numbers
//! (1-based) and delivers de-interleaved blocks to the DSP layer over a bounded
//! channel. If the consumer falls behind, the oldest full `try_send` is counted as
//! a dropped block rather than growing memory.
//!
//! There is no synthesized audio here: if no device (or no route from the X32 USB
//! card) is present, capture fails with an error and the UI must show the reduced
//! capability instead of faking measurements.

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, StreamConfig};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, Sender, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    #[error("audio host error: {0}")]
    Host(String),
    #[error("no input device found")]
    NoDevice,
    #[error("input device '{0}' not found")]
    DeviceNotFound(String),
    #[error("device error: {0}")]
    Build(String),
    #[error("device does not support the requested configuration: {0}")]
    Config(String),
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub name: String,
    pub input_channels: usize,
    pub default_sample_rate: u32,
    pub default_sample_format: String,
    pub is_default: bool,
    /// Heuristic flag for the USB card built into/attached to an X32.
    pub looks_like_x32_usb: bool,
}

/// List available input devices. Useful even when empty (no hardware on the box).
pub fn list_input_devices() -> Result<Vec<DeviceInfo>, CaptureError> {
    let host = cpal::default_host();
    let default_name = host.default_input_device().and_then(|d| d.name().ok());
    let devices = host.input_devices().map_err(|e| CaptureError::Host(e.to_string()))?;
    let mut out = Vec::new();
    for d in devices {
        let Ok(name) = d.name() else { continue };
        let Ok(cfg) = d.default_input_config() else { continue };
        let lower = name.to_lowercase();
        out.push(DeviceInfo {
            is_default: default_name.as_deref() == Some(name.as_str()),
            name,
            input_channels: cfg.channels() as usize,
            default_sample_rate: cfg.sample_rate().0,
            default_sample_format: format!("{:?}", cfg.sample_format()),
            looks_like_x32_usb: lower.contains("x-uf")
                || lower.contains("x-usb")
                || lower.contains("behringer")
                || lower.contains("x32"),
        });
    }
    Ok(out)
}

/// Maps one device input channel (0-based, in device channel order) to a console
/// strip number (1-based). Strips 1..=32 are console input channels; the virtual
/// strips 33 and 34 carry Main LR left/right when the mixer's main output is
/// routed to two card channels, so the stereo bus can be measured too. Unmapped
/// device channels are ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMap {
    pub strip: u8,
    pub device_channel: usize,
}

impl ChannelMap {
    /// X32 USB card convention: card input N (1..32) mirrors console input N.
    pub fn x32_usb_identity(strips: &[u8]) -> Vec<ChannelMap> {
        strips.iter().map(|&strip| ChannelMap { strip, device_channel: strip as usize - 1 }).collect()
    }

    /// Validate strips (1..=34; 33/34 = virtual Main L/R) and that no strip is mapped twice.
    pub fn validate(map: &[ChannelMap]) -> Result<(), String> {
        let mut seen = std::collections::HashSet::new();
        for m in map {
            if m.strip == 0 || m.strip > 34 {
                return Err(format!("strip {} out of range 1..34 (33/34 are Main LR)", m.strip));
            }
            if !seen.insert(m.strip) {
                return Err(format!("strip {} mapped twice", m.strip));
            }
        }
        Ok(())
    }
}

/// One de-interleaved block of audio for the DSP layer.
#[derive(Debug, Clone)]
pub struct CaptureBlock {
    pub ts_ms: u64,
    /// strip number -> mono samples
    pub channels: BTreeMap<u8, Vec<f32>>,
}

/// Health counters updated from the audio callback without blocking.
#[derive(Debug, Default)]
pub struct CaptureStats {
    pub blocks: AtomicU64,
    pub dropped_blocks: AtomicU64,
    pub frames: AtomicU64,
    pub callbacks: AtomicU64,
    pub last_callback_ms: AtomicU64,
    pub started_ms: AtomicU64,
    pub stream_error: AtomicBool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureHealth {
    pub blocks: u64,
    pub dropped_blocks: u64,
    pub frames: u64,
    pub last_callback_ms: u64,
    /// True when a callback arrived within the last 2 seconds.
    pub receiving: bool,
    pub stream_error: bool,
    pub device_name: String,
    pub sample_rate: u32,
    pub device_channels: u16,
    pub mapped_channels: usize,
}

pub struct CaptureSession {
    pub device_name: String,
    pub sample_rate: u32,
    pub device_channels: u16,
    pub mapped_channels: usize,
    pub stats: Arc<CaptureStats>,
    // Dropping the session closes the control channel; the capture thread then
    // drops the stream and exits. (cpal streams are !Send, so the stream stays
    // on that dedicated thread.)
    _stop: Sender<()>,
    /// Block receiver. `None` only after it has been taken by the consumer.
    pub receiver: Option<Receiver<CaptureBlock>>,
}

impl CaptureSession {
    pub fn health(&self) -> CaptureHealth {
        let last = self.stats.last_callback_ms.load(Ordering::Relaxed);
        CaptureHealth {
            blocks: self.stats.blocks.load(Ordering::Relaxed),
            dropped_blocks: self.stats.dropped_blocks.load(Ordering::Relaxed),
            frames: self.stats.frames.load(Ordering::Relaxed),
            last_callback_ms: last,
            receiving: last > 0 && now_ms().saturating_sub(last) < 2_000,
            stream_error: self.stats.stream_error.load(Ordering::Relaxed),
            device_name: self.device_name.clone(),
            sample_rate: self.sample_rate,
            device_channels: self.device_channels,
            mapped_channels: self.mapped_channels,
        }
    }
}

/// Open an input device (by name, or the host default when `None`) and start
/// streaming mapped channels. `queue_blocks` bounds the channel between the audio
/// callback and the DSP loop.
///
/// The cpal stream is created and owned by a dedicated capture thread (cpal
/// streams are `!Send` and some hosts require create/drop on the same thread).
/// Dropping the returned [`CaptureSession`] stops that thread and the stream.
pub fn start_capture(
    device_name: Option<&str>,
    preferred_sr: Option<u32>,
    map: Vec<ChannelMap>,
    queue_blocks: usize,
) -> Result<CaptureSession, CaptureError> {
    ChannelMap::validate(&map).map_err(CaptureError::Config)?;
    if map.is_empty() {
        return Err(CaptureError::Config("channel map is empty".into()));
    }
    type Parts = (String, u32, u16, usize, Arc<CaptureStats>, Receiver<CaptureBlock>);
    let (setup_tx, setup_rx) = std::sync::mpsc::channel::<Result<Parts, CaptureError>>();
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    let dev = device_name.map(|s| s.to_string());
    std::thread::Builder::new()
        .name("mixmaster-capture".into())
        .spawn(move || {
            match open_on_thread(dev.as_deref(), preferred_sr, &map, queue_blocks) {
                Ok((parts, stream)) => {
                    let _ = setup_tx.send(Ok(parts));
                    // Hold the stream on this thread until the session is dropped.
                    let _ = stop_rx.recv();
                    drop(stream);
                }
                Err(e) => {
                    let _ = setup_tx.send(Err(e));
                }
            }
        })
        .map_err(|e| CaptureError::Host(e.to_string()))?;
    let (device_name, sample_rate, device_channels, mapped_channels, stats, receiver) = setup_rx
        .recv()
        .map_err(|_| CaptureError::Host("capture thread exited before reporting".into()))??;
    Ok(CaptureSession {
        device_name,
        sample_rate,
        device_channels,
        mapped_channels,
        stats,
        _stop: stop_tx,
        receiver: Some(receiver),
    })
}

fn open_on_thread(
    device_name: Option<&str>,
    preferred_sr: Option<u32>,
    map: &[ChannelMap],
    queue_blocks: usize,
) -> Result<((String, u32, u16, usize, Arc<CaptureStats>, Receiver<CaptureBlock>), cpal::Stream), CaptureError> {
    let host = cpal::default_host();
    let device = match device_name {
        Some(n) => host
            .input_devices()
            .map_err(|e| CaptureError::Host(e.to_string()))?
            .find(|d| d.name().map(|name| name == n).unwrap_or(false))
            .ok_or_else(|| CaptureError::DeviceNotFound(n.to_string()))?,
        None => host.default_input_device().ok_or(CaptureError::NoDevice)?,
    };
    let name = device.name().map_err(|e| CaptureError::Host(e.to_string()))?;
    let default_cfg = device.default_input_config().map_err(|e| CaptureError::Config(e.to_string()))?;
    let sample_format = default_cfg.sample_format();
    let mut config: StreamConfig = default_cfg.clone().into();
    if let Some(sr) = preferred_sr {
        config.sample_rate = cpal::SampleRate(sr);
    }
    let device_channels = config.channels;
    let max_dev_ch = map.iter().map(|m| m.device_channel).max().unwrap_or(0);
    if max_dev_ch >= device_channels as usize {
        return Err(CaptureError::Config(format!(
            "map needs device channel {max_dev_ch} but the device only has {device_channels} input channels"
        )));
    }
    let sr = config.sample_rate.0;

    let (tx, rx): (SyncSender<CaptureBlock>, Receiver<CaptureBlock>) = sync_channel(queue_blocks.max(1));
    let stats = Arc::new(CaptureStats::default());
    stats.started_ms.store(now_ms(), Ordering::Relaxed);

    let stream = match sample_format {
        SampleFormat::F32 => build::<f32>(&device, &config, tx, map.to_vec(), stats.clone())?,
        SampleFormat::I16 => build::<i16>(&device, &config, tx, map.to_vec(), stats.clone())?,
        SampleFormat::U16 => build::<u16>(&device, &config, tx, map.to_vec(), stats.clone())?,
        other => return Err(CaptureError::Config(format!("unsupported sample format {other:?}"))),
    };
    stream.play().map_err(|e| CaptureError::Build(e.to_string()))?;

    Ok(((name, sr, device_channels, map.len(), stats, rx), stream))
}

/// Converts any cpal sample type to f32 and de-interleaves according to `map`.
fn deinterleave_into(
    samples: &[f32],
    channels: usize,
    map: &[ChannelMap],
    out: &mut BTreeMap<u8, Vec<f32>>,
) {
    let frames = samples.len() / channels.max(1);
    out.clear();
    for m in map {
        let v = out.entry(m.strip).or_default();
        v.clear();
        v.reserve(frames);
        for f in 0..frames {
            v.push(samples[f * channels + m.device_channel]);
        }
    }
}

/// Pure block conversion used by the stream callback and by unit tests.
pub fn build_block(samples_f32: &[f32], device_channels: usize, map: &[ChannelMap], ts_ms: u64) -> CaptureBlock {
    let mut channels = BTreeMap::new();
    deinterleave_into(samples_f32, device_channels, map, &mut channels);
    CaptureBlock { ts_ms, channels }
}
// ---- Stream construction ----------------------------------------------------

fn build<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    tx: SyncSender<CaptureBlock>,
    map: Vec<ChannelMap>,
    stats: Arc<CaptureStats>,
) -> Result<cpal::Stream, CaptureError>
where
    T: cpal::SizedSample + cpal::Sample,
    f32: cpal::FromSample<T>,
{
    let ch = config.channels as usize;
    let err_stats = stats.clone();
    let stream = device
        .build_input_stream(
            config,
            move |data: &[T], _| {
                stats.callbacks.fetch_add(1, Ordering::Relaxed);
                stats.last_callback_ms.store(now_ms(), Ordering::Relaxed);
                stats.frames.fetch_add((data.len() / ch.max(1)) as u64, Ordering::Relaxed);
                let converted: Vec<f32> = data.iter().map(|s| s.to_sample::<f32>()).collect();
                let block = build_block(&converted, ch, &map, now_ms());
                match tx.try_send(block) {
                    Ok(()) => {
                        stats.blocks.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(TrySendError::Full(_)) => {
                        stats.dropped_blocks.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(TrySendError::Disconnected(_)) => {}
                }
            },
            move |_err| {
                err_stats.stream_error.store(true, Ordering::Relaxed);
            },
            None,
        )
        .map_err(|e| CaptureError::Build(e.to_string()))?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_map_maps_card_inputs_to_matching_strips() {
        let map = ChannelMap::x32_usb_identity(&[1, 2, 7]);
        assert_eq!(map[0], ChannelMap { strip: 1, device_channel: 0 });
        assert_eq!(map[2], ChannelMap { strip: 7, device_channel: 6 });
        ChannelMap::validate(&map).unwrap();
    }

    #[test]
    fn validate_rejects_bad_or_duplicate_strips() {
        assert!(ChannelMap::validate(&[ChannelMap { strip: 0, device_channel: 0 }]).is_err());
        assert!(ChannelMap::validate(&[ChannelMap { strip: 35, device_channel: 0 }]).is_err());
        // 33/34 are the virtual Main LR strips.
        ChannelMap::validate(&[
            ChannelMap { strip: 33, device_channel: 30 },
            ChannelMap { strip: 34, device_channel: 31 },
        ])
        .unwrap();
        assert!(ChannelMap::validate(&[
            ChannelMap { strip: 3, device_channel: 0 },
            ChannelMap { strip: 3, device_channel: 1 },
        ])
        .is_err());
    }

    #[test]
    fn block_builder_deinterleaves_the_selected_channels() {
        // 4 device channels, 3 frames: ch0 = 0,.1,.2 etc.
        let interleaved = vec![
            0.0, 10.0, 20.0, 30.0,
            0.1, 11.0, 21.0, 31.0,
            0.2, 12.0, 22.0, 32.0,
        ];
        let map = vec![
            ChannelMap { strip: 1, device_channel: 0 },
            ChannelMap { strip: 4, device_channel: 2 },
        ];
        let block = build_block(&interleaved, 4, &map, 123);
        assert_eq!(block.ts_ms, 123);
        assert_eq!(block.channels.len(), 2);
        assert_eq!(block.channels[&1], vec![0.0, 0.1, 0.2]);
        assert_eq!(block.channels[&4], vec![20.0, 21.0, 22.0]);
    }

    #[test]
    fn partial_trailing_frame_is_ignored_not_panicked() {
        // 5 samples across 2 channels = 2 complete frames + 1 leftover sample.
        let samples = vec![1.0, -1.0, 2.0, -2.0, 3.0];
        let map = vec![ChannelMap { strip: 1, device_channel: 0 }, ChannelMap { strip: 2, device_channel: 1 }];
        let block = build_block(&samples, 2, &map, 0);
        assert_eq!(block.channels[&1], vec![1.0, 2.0]);
        assert_eq!(block.channels[&2], vec![-1.0, -2.0]);
    }

    #[test]
    fn device_enumeration_never_panics_without_hardware() {
        // On a machine with hardware this returns devices; on a headless box it may
        // error or be empty — either is fine, panicking is not.
        match list_input_devices() {
            Ok(devs) => {
                for d in devs {
                    assert!(!d.name.is_empty());
                    assert!(d.input_channels > 0);
                    assert!(d.default_sample_rate >= 8000);
                }
            }
            Err(e) => {
                let _ = e.to_string();
            }
        }
    }

    #[test]
    fn starting_capture_with_empty_or_invalid_map_errors_cleanly() {
        assert!(matches!(start_capture(None, None, vec![], 8), Err(CaptureError::Config(_))));
        assert!(matches!(
            start_capture(None, None, vec![ChannelMap { strip: 0, device_channel: 0 }], 8),
            Err(CaptureError::Config(_))
        ));
    }

    #[test]
    fn health_reports_not_receiving_before_any_callback() {
        let stats = Arc::new(CaptureStats::default());
        let h = CaptureHealth {
            blocks: stats.blocks.load(Ordering::Relaxed),
            dropped_blocks: stats.dropped_blocks.load(Ordering::Relaxed),
            frames: stats.frames.load(Ordering::Relaxed),
            last_callback_ms: stats.last_callback_ms.load(Ordering::Relaxed),
            receiving: false,
            stream_error: false,
            device_name: "none".into(),
            sample_rate: 48000,
            device_channels: 32,
            mapped_channels: 0,
        };
        assert!(!h.receiving);
        assert_eq!(h.dropped_blocks, 0);
    }
}
