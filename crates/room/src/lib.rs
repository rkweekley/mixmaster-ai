//! Room & PA optimization module (spec §14).
//!
//! This is deliberately separate from the channel DSP/mixing layer. Room
//! acoustics are diagnosed with acoustics physics and measurement data — room
//! modes, reverberation time, Schroeder frequency, speaker coverage and
//! measurement-microphone boundary nulls — and the diagnosis names which
//! domain an issue belongs to (room, PA, mic placement, channel processing or
//! overall mix). The module never proposes channel EQ as a cure for a room
//! problem: each issue's recommendation belongs to its own domain.

use serde::{Deserialize, Serialize};

pub const SPEED_OF_SOUND: f32 = 343.0;

// ---------------------------------------------------------------------------
// Room, PA and measurement configuration
// ---------------------------------------------------------------------------

/// Surface absorption coefficients (0 = fully reflective, 1 = fully absorbing).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceMaterials {
    pub floor: f32,
    pub walls: f32,
    pub ceiling: f32,
    /// Extra absorption from audience occupancy (0..1 typical 0.4-0.6).
    pub audience: f32,
}

impl Default for SurfaceMaterials {
    fn default() -> Self {
        // Typical hard-surface venue with a mixed audience: floor 0.15,
        // painted drywall 0.10, lay-in ceiling 0.30, audience 0.45.
        Self { floor: 0.15, walls: 0.10, ceiling: 0.30, audience: 0.45 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomDimensions {
    pub length_m: f32,
    pub width_m: f32,
    pub height_m: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Speaker {
    pub name: String,
    /// Position in metres from the front-left floor corner:
    /// x = across the width (0 = left wall), y = depth from the stage front
    /// (0 = front wall behind the stage), z = height above the floor.
    pub x_m: f32,
    pub y_m: f32,
    pub z_m: f32,
    /// Aim angle in degrees: 0 = straight ahead (+y), positive = aimed to the right.
    pub aim_deg: f32,
    /// Manufacturer horizontal coverage angle (degrees, -6 dB beamwidth).
    pub coverage_angle_deg: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Subwoofer {
    pub name: String,
    pub x_m: f32,
    pub y_m: f32,
    pub z_m: f32,
    /// Max SPL at 1 m (dB) — optional, used for balance guidance.
    pub max_spl_1m: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeasurementMic {
    pub x_m: f32,
    pub y_m: f32,
    pub z_m: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomConfig {
    pub name: String,
    pub dimensions: RoomDimensions,
    pub audience_capacity: u32,
    pub materials: SurfaceMaterials,
    pub speakers: Vec<Speaker>,
    pub subwoofers: Vec<Subwoofer>,
    pub measurement_mic: Option<MeasurementMic>,
    /// Programme material type — drives the RT60 target.
    pub programme: Programme,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Programme {
    /// Speech-dominant (church, conference, spoken word).
    Speech,
    /// General live music.
    Music,
    /// Amplified rock/pop with high SPL.
    AmplifiedMusic,
}

impl Programme {
    pub fn target_rt60_s(self) -> (f32, f32) {
        match self {
            Programme::Speech => (0.4, 0.9),
            Programme::Music => (0.8, 1.5),
            Programme::AmplifiedMusic => (0.6, 1.2),
        }
    }
}

/// Acoustic measurement results, either computed from configuration or imported
/// from a measurement tool (REW export, mic calibration file).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeasurementResults {
    /// RT60 per octave band (63, 125, 250, 500, 1k, 2k, 4k Hz).
    pub rt60_bands_s: Vec<f32>,
    /// Frequency response in dB SPL at (frequency Hz, level dB) points.
    pub frequency_response: Vec<(f32, f32)>,
    /// Source of these results, e.g. "sabine_estimate" or "rew_import".
    pub source: String,
}

impl MeasurementResults {
    pub fn broadband_rt60(&self) -> Option<f32> {
        if self.rt60_bands_s.is_empty() {
            return None;
        }
        let (lo, hi) = (125.0f32, 4000.0f32);
        let bands = [63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0];
        let mut sum = 0.0;
        let mut n = 0;
        for (i, &v) in self.rt60_bands_s.iter().enumerate() {
            let f = bands.get(i).copied().unwrap_or(1000.0);
            if (lo..=hi).contains(&f) && v > 0.0 {
                sum += v;
                n += 1;
            }
        }
        (n > 0).then(|| sum / n as f32)
    }

    /// Low-frequency RT60 deviation from the broadband average: rooms whose bass
    /// rings much longer than the midrange have a room-mode problem.
    pub fn bass_ratio(&self) -> Option<f32> {
        if self.rt60_bands_s.len() < 7 {
            return None;
        }
        let bass = (self.rt60_bands_s[0] + self.rt60_bands_s[1]) / 2.0;
        let mid = (self.rt60_bands_s[3] + self.rt60_bands_s[4]) / 2.0;
        (mid > 0.05).then(|| bass / mid)
    }
}

// ---------------------------------------------------------------------------
// Acoustics physics
// ---------------------------------------------------------------------------

/// Volume in cubic metres.
pub fn volume_m3(d: &RoomDimensions) -> f32 {
    d.length_m.max(0.0) * d.width_m.max(0.0) * d.height_m.max(0.0)
}

/// Total surface area in square metres (floor + ceiling + 4 walls).
pub fn surface_area_m2(d: &RoomDimensions) -> (f32, f32, f32, f32) {
    let (l, w, h) = (d.length_m.max(0.0), d.width_m.max(0.0), d.height_m.max(0.0));
    let floor = l * w;
    let ceiling = l * w;
    let walls = 2.0 * (l + w) * h;
    (floor, ceiling, walls, floor + ceiling + walls)
}

/// Effective absorption area (m² Sabins): surface areas × coefficients, plus
/// 0.5 Sabins per occupied seat (approximating audience absorption).
pub fn absorption_area_m2(config: &RoomConfig) -> f32 {
    let (floor, ceiling, walls, _) = surface_area_m2(&config.dimensions);
    let m = &config.materials;
    let seated = config.audience_capacity as f32;
    // Audience occupies the floor; absorption per seat scales with the chosen
    // audience coefficient (typical 0.3-0.5 m² per person).
    let audience_area = seated * 0.5 * m.audience.max(0.0);
    let floor_exposed = (floor - seated * 0.5).max(0.0);
    floor_exposed * m.floor + ceiling * m.ceiling + walls * m.walls + audience_area
}

/// Sabine reverberation time: RT60 = 0.161 V / A.
pub fn sabine_rt60_s(config: &RoomConfig) -> f32 {
    let v = volume_m3(&config.dimensions);
    let a = absorption_area_m2(config).max(0.01);
    0.161 * v / a
}

/// Room eigenmode frequencies up to `max_hz`: f = (c/2) * sqrt((nx/L)² + (ny/W)² + (nz/H)²).
/// Indices at the top are reported as Axial/Tangential/Oblique by how many of
/// nx, ny, nz are non-zero.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ModeKind {
    Axial,
    Tangential,
    Oblique,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomMode {
    pub frequency_hz: f32,
    pub kind: ModeKind,
    pub nx: u8,
    pub ny: u8,
    pub nz: u8,
    /// Relative strength: axial modes are strongest, oblique weakest.
    pub weight: f32,
}

pub fn room_modes(d: &RoomDimensions, max_hz: f32) -> Vec<RoomMode> {
    let (l, w, h) = (d.length_m.max(0.1), d.width_m.max(0.1), d.height_m.max(0.1));
    let mut modes = Vec::new();
    let nx_max = (2.0 * max_hz * l / SPEED_OF_SOUND).ceil() as i32;
    let ny_max = (2.0 * max_hz * w / SPEED_OF_SOUND).ceil() as i32;
    let nz_max = (2.0 * max_hz * h / SPEED_OF_SOUND).ceil() as i32;
    for nx in 0..=nx_max {
        for ny in 0..=ny_max {
            for nz in 0..=nz_max {
                if nx == 0 && ny == 0 && nz == 0 {
                    continue;
                }
                let fx = nx as f32 / l;
                let fy = ny as f32 / w;
                let fz = nz as f32 / h;
                let f = 0.5 * SPEED_OF_SOUND * (fx * fx + fy * fy + fz * fz).sqrt();
                if f > 0.0 && f <= max_hz {
                    let non_zero = [nx, ny, nz].iter().filter(|&&n| n > 0).count();
                    let (kind, weight) = match non_zero {
                        1 => (ModeKind::Axial, 1.0),
                        2 => (ModeKind::Tangential, 0.6),
                        _ => (ModeKind::Oblique, 0.35),
                    };
                    modes.push(RoomMode {
                        frequency_hz: f,
                        kind,
                        nx: nx as u8,
                        ny: ny as u8,
                        nz: nz as u8,
                        weight,
                    });
                }
            }
        }
    }
    modes.sort_by(|a, b| a.frequency_hz.partial_cmp(&b.frequency_hz).unwrap_or(std::cmp::Ordering::Equal));
    modes
}

/// Schroeder frequency: the boundary between modal (room-dominated) behaviour
/// and statistical (diffuse) behaviour. `f_s = 2000 * sqrt(RT60 / V)`.
pub fn schroeder_frequency_hz(d: &RoomDimensions, rt60_s: f32) -> f32 {
    let v = volume_m3(d).max(1.0);
    2000.0 * (rt60_s.max(0.01) / v).sqrt()
}

/// Closest mode spacing: the diagnostic signal for a "modal room" (uneven bass).
/// Returns (mode frequency, gap to the next mode) with the smallest gap of axial modes.
pub fn tightest_mode_gap_hz(modes: &[RoomMode]) -> Option<(f32, f32)> {
    let axial: Vec<f32> = modes
        .iter()
        .filter(|m| m.kind == ModeKind::Axial)
        .map(|m| m.frequency_hz)
        .collect();
    let mut best: Option<(f32, f32)> = None;
    for pair in axial.windows(2) {
        let gap = pair[1] - pair[0];
        if gap > 0.0 && best.map(|(_, g)| gap < g).unwrap_or(true) {
            best = Some((pair[0], gap));
        }
    }
    best
}

/// Measure RT60 from a decay recording: fits a least-squares line to the
/// energy envelope (in dB) between -5 dB and -35 dB of peak, then extrapolates
/// the 60 dB decay. Returns `None` when the recording contains too little decay.
pub fn measured_rt60_s(samples: &[f32], sample_rate: f32) -> Option<f32> {
    if samples.len() < 32 || sample_rate <= 0.0 {
        return None;
    }
    // Block envelope: 10 ms windows of mean-square energy.
    let win = ((sample_rate * 0.010) as usize).max(1);
    let mut env_db = Vec::new();
    for chunk in samples.chunks(win) {
        let e: f32 = chunk.iter().map(|s| s * s).sum::<f32>() / chunk.len() as f32;
        env_db.push(10.0 * (e.max(1e-12)).log10());
    }
    let peak = env_db.iter().cloned().fold(f32::MIN, f32::max);
    if !peak.is_finite() || peak < -90.0 {
        return None;
    }
    // Find the start of the usable decay: first window within 5 dB of peak.
    let start = env_db.iter().position(|&d| d >= peak - 5.0).unwrap_or(0);
    let mut pts: Vec<(f32, f32)> = Vec::new();
    for (i, &d) in env_db.iter().enumerate().skip(start) {
        if d <= peak - 35.0 {
            break;
        }
        if d < peak - 5.0 || i == start {
            let t = (i * win) as f32 / sample_rate;
            // Only fit below -5 dB.
            if d <= peak - 5.0 {
                pts.push((t, d));
            }
        }
    }
    if pts.len() < 8 {
        return None;
    }
    let n = pts.len() as f32;
    let t_mean = pts.iter().map(|p| p.0).sum::<f32>() / n;
    let db_mean = pts.iter().map(|p| p.1).sum::<f32>() / n;
    let num: f32 = pts.iter().map(|p| (p.0 - t_mean) * (p.1 - db_mean)).sum();
    let den: f32 = pts.iter().map(|p| (p.0 - t_mean).powi(2)).sum();
    if den < 1e-9 {
        return None;
    }
    let slope_db_per_s = num / den; // negative
    if slope_db_per_s >= -1.0 {
        return None;
    }
    let rt60 = -60.0 / slope_db_per_s;
    if rt60.is_finite() && rt60 > 0.0 && rt60 < 30.0 {
        Some(rt60)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Measurement file import (REW-style export / mic calibration file)
// ---------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum MeasurementError {
    #[error("no numeric data rows found in measurement file")]
    NoData,
    #[error("parse error: {0}")]
    Parse(String),
}

/// Parse a two-column frequency/level text file (REW "export measurement as
/// text" or a calibration file: whitespace-separated `freq level` per line,
/// optional `*` comment headers). Frequencies in Hz, levels in dB.
pub fn parse_frequency_response_text(text: &str) -> Result<Vec<(f32, f32)>, MeasurementError> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('*') || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let mut cols = line.split(|c: char| c.is_whitespace() || c == ',' || c == ';').filter(|s| !s.is_empty());
        let (Some(a), Some(b)) = (cols.next(), cols.next()) else { continue };
        let (Ok(f), Ok(level)) = (a.parse::<f32>(), b.parse::<f32>()) else { continue };
        if f.is_finite() && level.is_finite() && f > 0.0 && f < 1_000_000.0 && level.abs() < 300.0 {
            out.push((f, level));
        }
    }
    if out.is_empty() {
        return Err(MeasurementError::NoData);
    }
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    Ok(out)
}

/// Parse an REW-style RT60 table: lines like `500 0.82` under a header, or
/// `RT60 63=0.91 125=1.02 ...`. This accepts the simple two-column octave-band
/// export used by REW's "RT60" text export (frequency Hz, seconds).
pub fn parse_rt60_text(text: &str) -> Result<Vec<f32>, MeasurementError> {
    let mut bands = [0.0f32; 7];
    let mut found = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('*') || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 2 {
            if let (Ok(f), Ok(v)) = (parts[0].parse::<f32>(), parts[1].parse::<f32>()) {
                for (i, &bf) in [63.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0].iter().enumerate() {
                    if (f - bf).abs() <= 1.0 && v > 0.0 {
                        bands[i] = v;
                        found = true;
                    }
                }
            }
        }
    }
    if !found {
        return Err(MeasurementError::NoData);
    }
    Ok(bands.to_vec())
}

/// Comparative view of measured response: find the largest boost/cut in dB
/// relative to the midband (500-2000 Hz average) and the frequency where it occurs.
pub fn response_deviation(resp: &[(f32, f32)]) -> Option<(f32, f32)> {
    if resp.len() < 3 {
        return None;
    }
    let mid: Vec<f32> = resp
        .iter()
        .filter(|(f, _)| (500.0..=2000.0).contains(f))
        .map(|(_, d)| *d)
        .collect();
    if mid.is_empty() {
        return None;
    }
    let ref_db = mid.iter().sum::<f32>() / mid.len() as f32;
    resp.iter()
        .max_by(|a, b| {
            (a.1 - ref_db).abs().partial_cmp(&(b.1 - ref_db).abs()).unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(f, d)| (*f, d - ref_db))
}

// ---------------------------------------------------------------------------
// Distinguishing problem domains
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueDomain {
    Room,
    Pa,
    MicPlacement,
    ChannelProcessing,
    OverallMix,
}

impl IssueDomain {
    pub fn label(self) -> &'static str {
        match self {
            IssueDomain::Room => "Room acoustics",
            IssueDomain::Pa => "PA / loudspeaker system",
            IssueDomain::MicPlacement => "Measurement microphone placement",
            IssueDomain::ChannelProcessing => "Channel processing",
            IssueDomain::OverallMix => "Overall mix",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Attention,
    Warning,
    Critical,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomIssue {
    pub domain: IssueDomain,
    pub severity: Severity,
    pub title: String,
    pub detail: String,
    pub measurement: String,
    pub recommendation: String,
    pub confidence: f32,
}

/// A channel EQ adjustment being considered or already applied; used to flag
/// attempts to fix a room problem with channel EQ.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelEqMove {
    pub channel: u8,
    pub freq_hz: f32,
    pub gain_db: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomDiagnosis {
    pub config: RoomConfig,
    pub sabine_rt60_s: f32,
    pub schroeder_hz: f32,
    pub volume_m3: f32,
    pub issues: Vec<RoomIssue>,
    pub measurement_source: String,
    /// RT60 used for the diagnostics (measured if imported, Sabine otherwise).
    pub rt60_used_s: f32,
}

/// Analyse room geometry, PA layout, mic position and the supplied measurement.
pub fn diagnose(
    config: &RoomConfig,
    measurement: Option<&MeasurementResults>,
    eq_moves: &[ChannelEqMove],
) -> RoomDiagnosis {
    let d = &config.dimensions;
    let (l, w, h) = (d.length_m.max(0.1), d.width_m.max(0.1), d.height_m.max(0.1));
    let vol = volume_m3(d);
    let sab = sabine_rt60_s(config);
    let (target_min, target_max) = config.programme.target_rt60_s();
    let rt60 = measurement
        .and_then(|m| m.broadband_rt60())
        .unwrap_or(sab);
    let schroeder = schroeder_frequency_hz(d, rt60);
    let mut issues = Vec::new();

    // ---- Room acoustics: RT60 ------------------------------------------------
    if rt60 > target_max * 1.25 {
        let sev = if rt60 > target_max * 1.8 { Severity::Critical } else { Severity::Warning };
        issues.push(RoomIssue {
            domain: IssueDomain::Room,
            severity: sev,
            title: "Excessive reverberation".into(),
            detail: format!(
                "Broadband RT60 is {:.2} s, above the {:.2}–{:.2} s target for {:?} venues. A live room smears speech and forces the mix louder to overcome reverberation.",
                rt60, target_min, target_max, config.programme
            ),
            measurement: format!("RT60 {:.2} s (Sabine estimate {:.2} s)", rt60, sab),
            recommendation: "Add absorption (wall/ceiling panels, heavy curtains, audience-filled seating). Do not try to remove room reverberation with channel EQ — EQ cannot shorten decay time.".into(),
            confidence: 0.9,
        });
    } else if rt60 < target_min * 0.8 {
        issues.push(RoomIssue {
            domain: IssueDomain::Room,
            severity: Severity::Attention,
            title: "Over-damped room".into(),
            detail: format!(
                "Broadband RT60 is {:.2} s, below the {:.2}–{:.2} s target for {:?} venues. The room will sound dry and require more PA gain for natural ambience.",
                rt60, target_min, target_max, config.programme
            ),
            measurement: format!("RT60 {:.2} s", rt60),
            recommendation: "Reduce absorption slightly (remove some panels/curtains) or add subtle reverb for music; verify acoustics are not over-treated.".into(),
            confidence: 0.7,
        });
    }

    // ---- Room acoustics: bass ringing / mode problems ------------------------
    if let Some(m) = measurement {
        if let Some(ratio) = m.bass_ratio() {
            if ratio > 1.4 {
                issues.push(RoomIssue {
                    domain: IssueDomain::Room,
                    severity: Severity::Warning,
                    title: "Bass ringing longer than midrange".into(),
                    detail: format!(
                        "Low-frequency RT60 is {:.1}× the midrange RT60 ({:.2} s vs {:.2} s). Low-frequency absorption is insufficient for this room's modal range.",
                        ratio,
                        (m.rt60_bands_s[0] + m.rt60_bands_s[1]) / 2.0,
                        (m.rt60_bands_s[3] + m.rt60_bands_s[4]) / 2.0
                    ),
                    measurement: format!("bass/mid RT60 ratio {:.2}", ratio),
                    recommendation: "Add low-frequency absorption (bass traps in corners, tuned membrane); reposition subwoofers/speakers out of corners. This is a room treatment issue, not a channel EQ issue.".into(),
                    confidence: 0.85,
                });
            }
        }
    }

    // ---- Room acoustics: modes below Schroeder -------------------------------
    let modes = room_modes(d, schroeder.min(300.0));
    let axial_below: Vec<&RoomMode> = modes.iter().filter(|m| m.kind == ModeKind::Axial && m.frequency_hz <= schroeder).collect();
    let tight = tightest_mode_gap_hz(&modes);
    if let Some((f, gap)) = tight {
        if gap < 20.0 && axial_below.len() >= 2 {
            issues.push(RoomIssue {
                domain: IssueDomain::Room,
                severity: Severity::Attention,
                title: "Closely spaced room modes".into(),
                detail: format!(
                    "Axial modes at {:.1} Hz and {:.1} Hz are only {:.1} Hz apart (below the {:.0} Hz Schroeder frequency). This produces uneven bass at different seats that channel EQ cannot correct for every listener.",
                    f, f + gap, gap, schroeder
                ),
                measurement: format!("tightest axial gap {:.1} Hz; {:.0} modes below Schroeder {:.0} Hz", gap, modes.len(), schroeder),
                recommendation: "Move listening/seating positions off mode nodes and antinodes, adjust subwoofer/speaker placement, and add bass trapping. Do not chase room modes with channel EQ.".into(),
                confidence: 0.75,
            });
        }
    }
    if l * w * h <= 0.0 {
        issues.push(RoomIssue {
            domain: IssueDomain::Room,
            severity: Severity::Critical,
            title: "Invalid room dimensions".into(),
            detail: "Room dimensions must be positive.".into(),
            measurement: format!("{:.1} × {:.1} × {:.1} m", l, w, h),
            recommendation: "Enter correct room length, width and height.".into(),
            confidence: 1.0,
        });
    } else if l / w > 3.0 || w / l > 3.0 || h / w > 1.5 || w / h > 1.5 {
        issues.push(RoomIssue {
            domain: IssueDomain::Room,
            severity: Severity::Attention,
            title: "Room proportions concentrate modes".into(),
            detail: format!(
                "Room aspect ratio is {:.1} : {:.1} : {:.1} (L:W:H). Nearby or multiple ratios (1:1, 2:1, 1:2) stack room modes at the same frequencies and make bass uneven.",
                l, w, h
            ),
            measurement: format!("{:.1} × {:.1} × {:.1} m", l, w, h),
            recommendation: "This is a room-geometry problem; exact ratio avoidance requires construction changes. Use multiple subwoofers/placement and bass trapping rather than heavy channel EQ.".into(),
            confidence: 0.6,
        });
    }

    // ---- PA: speaker coverage ------------------------------------------------
    for sp in &config.speakers {
        let dist_to_rear = (l - sp.y_m).max(0.0);
        let half = (sp.coverage_angle_deg * 0.5).to_radians();
        let half_width_at_rear = dist_to_rear * half.tan();
        let center_offset = (sp.aim_deg.to_radians().tan()) * dist_to_rear;
        let coverage_left = sp.x_m + center_offset - half_width_at_rear;
        let coverage_right = sp.x_m + center_offset + half_width_at_rear;
        if coverage_right < w - 0.2 || coverage_left > 0.2 {
            issues.push(RoomIssue {
                domain: IssueDomain::Pa,
                severity: Severity::Warning,
                title: format!("{} does not cover the full house", sp.name),
                detail: format!(
                    "At the rear wall its {:.0}° pattern covers x = {:.1}–{:.1} m of a {:.1} m wide room, leaving an uncovered strip.",
                    sp.coverage_angle_deg, coverage_left.max(0.0), coverage_right.min(w), w
                ),
                measurement: format!("coverage at rear {:.1}–{:.1} m vs room width {:.1} m", coverage_left, coverage_right, w),
                recommendation: "This is a PA/coverage issue: add a fill speaker, widen the mains' dispersion/aim, or split the mains into a left/right pair. Do not attempt to fix coverage gaps with channel EQ.".into(),
                confidence: 0.75,
            });
        }
        // Speaker too close to a side wall -> early reflection / boundary gain.
        let side_clearance = sp.x_m.min(w - sp.x_m);
        if side_clearance < 0.5 {
            issues.push(RoomIssue {
                domain: IssueDomain::Pa,
                severity: Severity::Attention,
                title: format!("{} is close to a side wall", sp.name),
                detail: format!(
                    "Only {:.2} m clearance from the side wall. The boundary reflection arrives within milliseconds and causes comb filtering plus excess low-end.",
                    side_clearance
                ),
                measurement: format!("side clearance {:.2} m", side_clearance),
                recommendation: "This is a PA placement issue: move the speaker away from the wall or treat the first reflection point with absorption; do not EQ out the resulting comb filter.".into(),
                confidence: 0.7,
            });
        }
        // Listener height plane: speaker aimed level rather than down into audience?
        if sp.z_m > h - 0.2 {
            issues.push(RoomIssue {
                domain: IssueDomain::Pa,
                severity: Severity::Attention,
                title: format!("{} is mounted at ceiling height", sp.name),
                detail: format!("Speaker height {:.2} m is within 0.2 m of the {:.2} m ceiling.", sp.z_m, h),
                measurement: format!("z {:.2} m vs ceiling {:.2} m", sp.z_m, h),
                recommendation: "Lower the speaker/array or add a downward tilt so energy reaches the audience plane rather than the ceiling.".into(),
                confidence: 0.65,
            });
        }
    }

    // ---- PA: subwoofers -------------------------------------------------------
    if config.subwoofers.len() == 2 {
        let dx = (config.subwoofers[0].x_m - config.subwoofers[1].x_m).abs();
        if dx < 1.2 && config.subwoofers[0].y_m > 0.5 {
            issues.push(RoomIssue {
                domain: IssueDomain::Pa,
                severity: Severity::Attention,
                title: "Subwoofers clustered".into(),
                detail: format!(
                    "The two subwoofers are only {:.2} m apart and set away from the stage front; they will excite the same room modes with little spatial smoothing.",
                    dx
                ),
                measurement: format!("sub spacing {:.2} m", dx),
                recommendation: "Try spreading the subs (e.g. one per side) or cardioid/end-fire layout; verify with a measurement mic at multiple seats.".into(),
                confidence: 0.6,
            });
        }
    }
    for sub in &config.subwoofers {
        if sub.y_m < 0.4 && (sub.x_m < 0.4 || (w - sub.x_m) < 0.4) {
            issues.push(RoomIssue {
                domain: IssueDomain::Pa,
                severity: Severity::Attention,
                title: format!("{} is corner-loaded", sub.name),
                detail: format!(
                    "The subwoofer sits {:.2} m from one wall and {:.2} m from the front wall — corner loading excites every axial mode and exaggerates boomy low end.",
                    sub.x_m.min(w - sub.x_m), sub.y_m
                ),
                measurement: format!("corner distance {:.2} m", sub.y_m),
                recommendation: "Move the subwoofer at least ~0.5 m from walls, or apply room correction/placement measurement. Avoid boosting deep bass with channel EQ to compensate.".into(),
                confidence: 0.65,
            });
        }
    }

    // ---- Mic placement --------------------------------------------------------
    if let Some(mic) = &config.measurement_mic {
        let clearances = [
            ("side wall", mic.x_m.min(w - mic.x_m)),
            ("front/back wall", mic.y_m.min(l - mic.y_m)),
            ("ceiling", h - mic.z_m),
            ("floor", mic.z_m),
        ];
        let (surface, dist) = clearances
            .iter()
            .cloned()
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .unwrap();
        if dist < 0.5 {
            issues.push(RoomIssue {
                domain: IssueDomain::MicPlacement,
                severity: Severity::Warning,
                title: "Measurement mic is near a boundary".into(),
                detail: format!(
                    "The mic is only {:.2} m from the {}. Boundary reflections create a comb filter in the measurement (pressure doubling below ~f = c/(4d) = {:.0} Hz), which will be mistaken for a room response problem.",
                    dist, surface, SPEED_OF_SOUND / (4.0 * dist.max(0.05))
                ),
                measurement: format!("{:.2} m to {}", dist, surface),
                recommendation: "This is a measurement-method issue: move the mic at least 0.5–1 m from boundaries (typically 1.2–1.5 m above the floor at a listening position) and re-measure before changing PA or channel EQ.".into(),
                confidence: 0.85,
            });
        }
        if mic.z_m < 1.0 {
            issues.push(RoomIssue {
                domain: IssueDomain::MicPlacement,
                severity: Severity::Attention,
                title: "Measurement mic too low".into(),
                detail: format!("Mic height {:.2} m is below a typical seated ear height (~1.2 m).", mic.z_m),
                measurement: format!("mic height {:.2} m", mic.z_m),
                recommendation: "Raise the mic to seated/standing ear height; low placements pick up floor reflections and understate the direct sound.".into(),
                confidence: 0.6,
            });
        }
    }

    // ---- Channel processing misuse: EQ against room problems -----------------
    let room_problem = issues.iter().any(|i| i.domain == IssueDomain::Room && i.severity != Severity::Info);
    for mv in eq_moves {
        if mv.gain_db.abs() >= 3.0 && mv.freq_hz <= schroeder && room_problem {
            issues.push(RoomIssue {
                domain: IssueDomain::ChannelProcessing,
                severity: Severity::Warning,
                title: format!("Channel {} EQ move in the modal range", mv.channel),
                detail: format!(
                    "A {:+.1} dB move at {:.0} Hz sits in the room's modal region (below Schroeder {:.0} Hz) where the room, not the channel, dominates. This may fix one seat and worsen another.",
                    mv.gain_db, mv.freq_hz, schroeder
                ),
                measurement: format!("EQ {:+.1} dB @ {:.0} Hz (Schroeder {:.0} Hz)", mv.gain_db, mv.freq_hz, schroeder),
                recommendation: "Treat this as a room/PA problem first. Use channel EQ only for the channel's own tone, keep large modal cuts modest, and validate with measurements at several seats.".into(),
                confidence: 0.7,
            });
        }
    }

    // ---- Frequency response: large broad deviation ----------------------------
    if let Some(m) = measurement {
        if let Some((f, dev)) = response_deviation(&m.frequency_response) {
            if dev.abs() > 6.0 {
                let domain = if f <= schroeder { IssueDomain::Room } else { IssueDomain::Pa };
                issues.push(RoomIssue {
                    domain,
                    severity: Severity::Attention,
                    title: format!("Large response deviation around {:.0} Hz", f),
                    detail: format!(
                        "Measured response is {:+.1} dB relative to the 500–2000 Hz average at {:.0} Hz. {}",
                        dev,
                        f,
                        if domain == IssueDomain::Room {
                            "Below the Schroeder frequency this is dominated by room modes and boundary placement."
                        } else {
                            "Above the Schroeder frequency this is dominated by speaker voicing/aiming or coverage."
                        }
                    ),
                    measurement: format!("{:+.1} dB @ {:.0} Hz", dev, f),
                    recommendation: if domain == IssueDomain::Room {
                        "Investigate speaker/sub placement and low-frequency treatment; a broad room-mode boost is not a channel EQ problem.".into()
                    } else {
                        "Check PA aiming, horn voicing and coverage overlap before applying broad EQ; correct with speaker DSP/alignment if available.".into()
                    },
                    confidence: 0.65,
                });
            }
        }
    }

    issues.sort_by(|a, b| {
        let rank = |s: Severity| match s {
            Severity::Critical => 0,
            Severity::Warning => 1,
            Severity::Attention => 2,
            Severity::Info => 3,
        };
        rank(a.severity).cmp(&rank(b.severity))
    });

    RoomDiagnosis {
        config: config.clone(),
        sabine_rt60_s: sab,
        schroeder_hz: schroeder,
        volume_m3: vol,
        issues,
        measurement_source: measurement.map(|m| m.source.clone()).unwrap_or_else(|| "sabine_estimate".into()),
        rt60_used_s: rt60,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(l: f32, w: f32, h: f32, programme: Programme) -> RoomConfig {
        RoomConfig {
            name: "Test Room".into(),
            dimensions: RoomDimensions { length_m: l, width_m: w, height_m: h },
            audience_capacity: 150,
            materials: SurfaceMaterials::default(),
            speakers: vec![Speaker {
                name: "Main".into(),
                x_m: w / 2.0,
                y_m: 1.0,
                z_m: 3.0,
                aim_deg: 0.0,
                coverage_angle_deg: 90.0,
            }],
            subwoofers: vec![],
            measurement_mic: Some(MeasurementMic { x_m: w / 2.0, y_m: l / 2.0, z_m: 1.4 }),
            programme,
        }
    }

    #[test]
    fn axial_mode_formula_matches_physics() {
        let d = RoomDimensions { length_m: 10.0, width_m: 8.0, height_m: 4.0 };
        let modes = room_modes(&d, 100.0);
        // First length axial: c / (2*L) = 343/20 = 17.15 Hz.
        let first_axial = modes
            .iter()
            .filter(|m| m.kind == ModeKind::Axial)
            .min_by(|a, b| a.frequency_hz.partial_cmp(&b.frequency_hz).unwrap())
            .unwrap();
        assert!((first_axial.frequency_hz - 17.15).abs() < 0.05);
        // First width axial: 343/16 = 21.4375 Hz.
        assert!(modes.iter().any(|m| (m.frequency_hz - 21.4375).abs() < 0.05));
        // Axial weights exceed tangential exceed oblique.
        let ax = modes.iter().find(|m| m.kind == ModeKind::Axial).unwrap().weight;
        let ob = modes.iter().find(|m| m.kind == ModeKind::Oblique).unwrap().weight;
        assert!(ax > ob);
        assert!(modes.windows(2).all(|p| p[0].frequency_hz <= p[1].frequency_hz));
    }

    #[test]
    fn sabine_rt60_is_in_the_right_range_and_scales_with_absorption() {
        let mut c = room(14.0, 10.0, 5.0, Programme::Speech);
        let rt = sabine_rt60_s(&c);
        assert!(rt > 0.5 && rt < 3.0, "rt60 was {rt}");
        // Adding absorption must shorten RT60.
        c.materials.ceiling = 0.8;
        c.materials.walls = 0.5;
        assert!(sabine_rt60_s(&c) < rt);
        // Exact formula check: 0.161*V/A.
        let rr = room(10.0, 10.0, 5.0, Programme::Music);
        let expected = 0.161 * 500.0 / absorption_area_m2(&rr).max(0.01);
        assert!((sabine_rt60_s(&rr) - expected).abs() < 0.01);
    }

    #[test]
    fn rt60_measured_from_real_decay_matches_nominal() {
        // Exponentially decaying noise burst at nominal RT60 = 0.8 s.
        let sr = 48_000.0;
        let nominal = 0.8f32;
        let total = 2.0f32;
        let n = (sr * total) as usize;
        let mut noise = dsp::white_noise(n);
        for (i, s) in noise.iter_mut().enumerate() {
            let t = i as f32 / sr;
            // RT60 means -60 dB over 0.8 s -> amplitude decays 10^(-3 t / RT60).
            let env = 10f32.powf(-3.0 * t / nominal);
            *s *= env;
        }
        let measured = measured_rt60_s(&noise, sr).expect("decay must be measurable");
        assert!(
            (measured - nominal).abs() < 0.15,
            "measured {measured:.3} s vs nominal {nominal:.3} s"
        );
    }

    #[test]
    fn rt60_of_constant_signal_is_not_measurable() {
        let sr = 48_000.0;
        let flat = vec![0.5f32; 48_000];
        assert!(measured_rt60_s(&flat, sr).is_none());
    }

    #[test]
    fn schroeder_frequency_is_where_modal_density_takes_over() {
        let d = RoomDimensions { length_m: 14.0, width_m: 10.0, height_m: 5.0 };
        let f = schroeder_frequency_hz(&d, 1.2);
        // 2000 * sqrt(1.2 / 700) = 82.8 Hz.
        assert!((f - 82.8).abs() < 0.5, "got {f}");
    }

    #[test]
    fn reverberant_small_room_is_diagnosed_as_room_problem_and_not_channel_eq() {
        let mut c = room(12.0, 8.0, 4.0, Programme::Speech);
        // Very reflective surfaces and small audience -> long RT60.
        c.audience_capacity = 20;
        c.materials = SurfaceMaterials { floor: 0.05, walls: 0.03, ceiling: 0.05, audience: 0.2 };
        assert!(sabine_rt60_s(&c) > 1.5);
        let diag = diagnose(&c, None, &[]);
        let issue = diag
            .issues
            .iter()
            .find(|i| i.title.contains("Excessive reverberation"))
            .expect("should flag excessive RT60");
        assert_eq!(issue.domain, IssueDomain::Room);
        assert!(issue.recommendation.to_lowercase().contains("do not"));
        assert!(issue.recommendation.to_lowercase().contains("eq"));
        assert!(!issue.recommendation.to_lowercase().contains("apply channel eq"));
    }

    #[test]
    fn speaker_that_misses_part_of_house_is_a_pa_issue() {
        let mut c = room(12.0, 14.0, 4.0, Programme::Music);
        // Speaker centered at x=7 with narrow 40° pattern at y=1: at rear (11 m)
        // half width = 11*tan(20°) = 4.0 m, only covers x 3..11 of a 14 m room.
        c.speakers[0].x_m = 7.0;
        c.speakers[0].coverage_angle_deg = 40.0;
        let diag = diagnose(&c, None, &[]);
        let issue = diag
            .issues
            .iter()
            .find(|i| i.title.contains("does not cover"))
            .expect("should flag coverage");
        assert_eq!(issue.domain, IssueDomain::Pa);
        assert!(issue.detail.contains("uncovered strip"));
    }

    #[test]
    fn measurement_mic_against_a_wall_is_flagged_as_mic_placement() {
        let mut c = room(12.0, 10.0, 4.0, Programme::Music);
        c.measurement_mic = Some(MeasurementMic { x_m: 0.25, y_m: 6.0, z_m: 1.4 });
        let diag = diagnose(&c, None, &[]);
        let issue = diag
            .issues
            .iter()
            .find(|i| i.title.contains("near a boundary"))
            .expect("should flag mic placement");
        assert_eq!(issue.domain, IssueDomain::MicPlacement);
        // Comb-filter frequency c/(4d) = 343 Hz at d = 0.25 m.
        assert!(issue.detail.contains("343"));
    }

    #[test]
    fn channel_eq_cut_in_modal_region_of_live_room_is_flagged_as_channel_processing() {
        let mut c = room(12.0, 8.0, 4.0, Programme::Speech);
        c.audience_capacity = 20;
        c.materials = SurfaceMaterials { floor: 0.05, walls: 0.03, ceiling: 0.05, audience: 0.2 };
        let moves = vec![ChannelEqMove { channel: 3, freq_hz: 60.0, gain_db: -6.0 }];
        let diag = diagnose(&c, None, &moves);
        let issue = diag
            .issues
            .iter()
            .find(|i| i.title.contains("EQ move in the modal range"))
            .expect("should flag channel EQ misuse");
        assert_eq!(issue.domain, IssueDomain::ChannelProcessing);
        assert_eq!(issue.severity, Severity::Warning);
    }

    #[test]
    fn imported_rt60_bass_ringing_is_flagged() {
        let c = room(14.0, 10.0, 5.0, Programme::Music);
        let m = MeasurementResults {
            rt60_bands_s: vec![2.4, 2.2, 1.3, 1.0, 0.9, 0.8, 0.7],
            frequency_response: vec![],
            source: "rew_import".into(),
        };
        let diag = diagnose(&c, Some(&m), &[]);
        assert!(diag.issues.iter().any(|i| i.title.contains("Bass ringing")));
        assert_eq!(diag.measurement_source, "rew_import");
        // RT60 used should come from the imported bands (125..=4000 avg).
        let expect = (2.2 + 1.3 + 1.0 + 0.9 + 0.8 + 0.7) / 6.0;
        assert!((diag.rt60_used_s - expect).abs() < 0.01);
    }

    #[test]
    fn rew_style_text_files_parse_and_bad_input_errors() {
        let fr = "* Freq(Hz) SPL(dB)\n100 72.5\n1000 78.1\n10000 70.0\n";
        let parsed = parse_frequency_response_text(fr).unwrap();
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[1], (1000.0, 78.1));
        assert!(parse_frequency_response_text("no numbers here").is_err());

        let rt = "# RT60 export\n63 1.1\n125 1.0\n250 0.9\n500 0.85\n1000 0.8\n2000 0.75\n4000 0.7\n";
        let bands = parse_rt60_text(rt).unwrap();
        assert_eq!(bands.len(), 7);
        assert!((bands[3] - 0.85).abs() < 1e-6);
        assert!(parse_rt60_text("garbage").is_err());
    }

    #[test]
    fn frequency_response_deviation_finds_largest_peak_against_midband() {
        let resp = vec![(100.0, 82.0), (500.0, 75.0), (1000.0, 75.0), (2000.0, 75.0), (8000.0, 74.0)];
        let (f, dev) = response_deviation(&resp).unwrap();
        assert_eq!(f, 100.0);
        assert!((dev - 7.0).abs() < 0.01);
    }

    #[test]
    fn corner_subwoofer_is_flagged() {
        let mut c = room(12.0, 10.0, 4.0, Programme::AmplifiedMusic);
        c.subwoofers = vec![Subwoofer { name: "Sub L".into(), x_m: 0.2, y_m: 0.2, z_m: 0.4, max_spl_1m: Some(130.0) }];
        let diag = diagnose(&c, None, &[]);
        assert!(diag.issues.iter().any(|i| i.title.contains("corner-loaded") && i.domain == IssueDomain::Pa));
    }

    #[test]
    fn diagnosis_serializes_to_json_for_the_ui() {
        let c = room(14.0, 10.0, 5.0, Programme::Music);
        let diag = diagnose(&c, None, &[]);
        let json = serde_json::to_string(&diag).unwrap();
        assert!(json.contains("\"schroederHz\""));
        assert!(json.contains("\"sabineRt60S\""));
        let back: RoomDiagnosis = serde_json::from_str(&json).unwrap();
        assert_eq!(back.config.name, "Test Room");
    }
}
