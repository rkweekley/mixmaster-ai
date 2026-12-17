//! In-memory model of an X32 console's state. Field names are camelCased for the UI.
//!
//! All values mirror what the console exposes over OSC: faders are stored both as
//! position (`0..1`) and as dB (derived with the documented fader law), "muted" is the
//! inverse of the console's `mix/on` flag (which is 1 = audible).

use crate::fader::{fader_to_db, fmt_db};
use serde::{Deserialize, Serialize};

pub const NUM_CHANNELS: usize = 32;
pub const NUM_BUSES: usize = 16;
pub const NUM_FX_RETURNS: usize = 8;
pub const NUM_MATRIX: usize = 6;
pub const NUM_DCAS: usize = 8;
pub const CH_EQ_BANDS: usize = 4;
pub const MAIN_EQ_BANDS: usize = 6;

/// X32 dynamics ratio table indexed by the console's ratio index (0..=11).
pub const DYN_RATIOS: [f32; 12] = [1.1, 1.3, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 7.0, 10.0, 15.0, 20.0];

pub fn ratio_from_idx(idx: u8) -> f32 {
    DYN_RATIOS.get(idx as usize).copied().unwrap_or(2.0)
}

pub fn ratio_idx_from_value(ratio: f32) -> u8 {
    let mut best = 0u8;
    let mut best_d = f32::MAX;
    for (i, r) in DYN_RATIOS.iter().enumerate() {
        let d = (r - ratio).abs();
        if d < best_d {
            best_d = d;
            best = i as u8;
        }
    }
    best
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct XInfo {
    pub address: String,
    pub name: String,
    pub model: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EqBand {
    /// 0=LCut 1=LShv 2=PEQ 3=VEQ 4=HShv 5=HCut
    #[serde(rename = "type")]
    pub typ: u8,
    pub freq: f32,
    pub gain: f32,
    pub q: f32,
}

impl Default for EqBand {
    fn default() -> Self {
        Self { typ: 2, freq: 1000.0, gain: 0.0, q: 1.0 }
    }
}

impl EqBand {
    fn band(n: usize) -> Self {
        match n {
            0 => Self { typ: 2, freq: 100.0, gain: 0.0, q: 1.0 },
            1 => Self { typ: 2, freq: 320.0, gain: 0.0, q: 1.0 },
            2 => Self { typ: 2, freq: 2500.0, gain: 0.0, q: 1.0 },
            _ => Self { typ: 2, freq: 8000.0, gain: 0.0, q: 1.0 },
        }
    }
}

pub fn channel_eq_default() -> Vec<EqBand> {
    (0..CH_EQ_BANDS).map(EqBand::band).collect()
}

pub fn main_eq_default() -> Vec<EqBand> {
    let freqs = [80.0, 200.0, 500.0, 1500.0, 4500.0, 10000.0];
    freqs
        .iter()
        .map(|&f| EqBand { typ: 2, freq: f, gain: 0.0, q: 1.0 })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Gate {
    pub on: bool,
    pub thr_db: f32,
    pub range_db: f32,
    pub attack_ms: f32,
    pub hold_ms: f32,
    pub release_ms: f32,
}

impl Default for Gate {
    fn default() -> Self {
        Self { on: false, thr_db: -50.0, range_db: 20.0, attack_ms: 10.0, hold_ms: 20.0, release_ms: 150.0 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Dyn {
    #[serde(rename = "mode")]
    pub mode_idx: u8,
    pub on: bool,
    pub thr_db: f32,
    pub ratio_idx: u8,
    pub ratio: f32,
    pub attack_ms: f32,
    pub hold_ms: f32,
    pub release_ms: f32,
    pub gain_db: f32,
    pub mix_pct: f32,
}

impl Default for Dyn {
    fn default() -> Self {
        Self {
            mode_idx: 0,
            on: false,
            thr_db: -18.0,
            ratio_idx: 5,
            ratio: 3.0,
            attack_ms: 20.0,
            hold_ms: 0.0,
            release_ms: 200.0,
            gain_db: 0.0,
            mix_pct: 100.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Send {
    /// Fader-law position 0..1 (`-inf .. +10 dB`).
    pub level: f32,
    pub on: bool,
    /// Send tap: 0 post-fader, 1 pre-fader, 2 pre-EQ.
    #[serde(default)]
    pub pre: u8,
}

impl Default for Send {
    fn default() -> Self {
        Self { level: 0.75, on: false, pre: 0 }
    }
}

impl Send {
    pub fn db(&self) -> f32 {
        fader_to_db(self.level)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Channel {
    pub index: u8,
    pub name: String,
    pub color: u8,
    pub source: u32,
    pub gain_db: f32,
    pub trim_db: f32,
    pub invert: bool,
    pub hpf_on: bool,
    pub hpf_hz: f32,
    pub eq_on: bool,
    pub eq: Vec<EqBand>,
    pub gate: Gate,
    #[serde(rename = "dyn")]
    pub dyn_state: Dyn,
    /// Fader position 0..1.
    pub fader: f32,
    /// Derived dB from `fader`.
    pub db: f32,
    pub muted: bool,
    pub pan: f32,
    /// 16 bus sends (index 0 = bus 1).
    pub sends: Vec<Send>,
    /// Channel insert send/return enabled.
    #[serde(default)]
    pub insert_on: bool,
    /// Insert point is post-EQ (otherwise pre-EQ).
    #[serde(default)]
    pub insert_post: bool,
}

impl Channel {
    fn new(idx: usize) -> Self {
        let mut sends = vec![Send::default(); NUM_BUSES];
        // Demo-friendly default: prefader sends off.
        for s in sends.iter_mut() {
            s.on = false;
            s.level = 0.75;
        }
        Self {
            index: (idx + 1) as u8,
            name: format!("Channel {:02}", idx + 1),
            color: (idx % 8) as u8,
            source: idx as u32,
            gain_db: 0.0,
            trim_db: 0.0,
            invert: false,
            hpf_on: false,
            hpf_hz: 80.0,
            eq_on: false,
            eq: channel_eq_default(),
            gate: Gate::default(),
            dyn_state: Dyn::default(),
            fader: 0.75,
            db: 0.0,
            muted: false,
            pan: 0.0,
            sends,
            insert_on: false,
            insert_post: false,
        }
    }
    pub fn set_fader(&mut self, pos: f32) {
        self.fader = pos.clamp(0.0, 1.0);
        self.db = fader_to_db(self.fader);
    }
    pub fn set_db(&mut self, db: f32) {
        self.fader = crate::fader::db_to_fader(db);
        self.db = fader_to_db(self.fader);
    }
    pub fn display_db(&self) -> String {
        fmt_db(self.db)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bus {
    pub index: u8,
    pub name: String,
    pub color: u8,
    pub fader: f32,
    pub db: f32,
    pub muted: bool,
    pub pan: f32,
    pub eq_on: bool,
    pub eq: Vec<EqBand>,
    #[serde(rename = "dyn")]
    pub dyn_state: Dyn,
    /// Matrix sends (index 0 = matrix 1).
    pub sends: Vec<Send>,
}

impl Bus {
    fn new(idx: usize) -> Self {
        let mut d = Dyn::default();
        d.on = false;
        Self {
            index: (idx + 1) as u8,
            name: format!("Bus {:02}", idx + 1),
            color: (idx % 8) as u8,
            fader: 0.75,
            db: 0.0,
            muted: false,
            pan: 0.0,
            eq_on: false,
            eq: channel_eq_default(),
            dyn_state: d,
            sends: vec![Send::default(); NUM_MATRIX],
        }
    }
    pub fn set_fader(&mut self, pos: f32) {
        self.fader = pos.clamp(0.0, 1.0);
        self.db = fader_to_db(self.fader);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FxReturn {
    pub index: u8,
    pub name: String,
    pub color: u8,
    pub fader: f32,
    pub db: f32,
    pub muted: bool,
    pub eq_on: bool,
    pub eq: Vec<EqBand>,
}

impl FxReturn {
    fn new(idx: usize) -> Self {
        Self {
            index: (idx + 1) as u8,
            name: format!("FX Return {:02}", idx + 1),
            color: (idx % 8) as u8,
            fader: 0.75,
            db: 0.0,
            muted: false,
            eq_on: false,
            eq: channel_eq_default(),
        }
    }
    pub fn set_fader(&mut self, pos: f32) {
        self.fader = pos.clamp(0.0, 1.0);
        self.db = fader_to_db(self.fader);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MainOut {
    pub st_fader: f32,
    pub st_db: f32,
    pub st_muted: bool,
    pub m_fader: f32,
    pub m_db: f32,
    pub m_muted: bool,
    pub eq_on: bool,
    pub eq: Vec<EqBand>,
}

impl Default for MainOut {
    fn default() -> Self {
        Self {
            st_fader: 0.75,
            st_db: 0.0,
            st_muted: false,
            m_fader: 0.75,
            m_db: 0.0,
            m_muted: false,
            eq_on: false,
            eq: main_eq_default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatrixOut {
    pub index: u8,
    pub name: String,
    pub fader: f32,
    pub db: f32,
    pub muted: bool,
    pub eq_on: bool,
    pub eq: Vec<EqBand>,
}

impl MatrixOut {
    fn new(idx: usize) -> Self {
        Self {
            index: (idx + 1) as u8,
            name: format!("Matrix {:02}", idx + 1),
            fader: 0.75,
            db: 0.0,
            muted: false,
            eq_on: false,
            eq: channel_eq_default(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dca {
    pub index: u8,
    pub name: String,
    pub color: u8,
    pub fader: f32,
    pub db: f32,
    pub muted: bool,
}

impl Dca {
    fn new(idx: usize) -> Self {
        Self {
            index: (idx + 1) as u8,
            name: format!("DCA {}", idx + 1),
            color: (idx % 8) as u8,
            fader: 0.75,
            db: 0.0,
            muted: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleState {
    pub info: Option<XInfo>,
    pub channels: Vec<Channel>,
    pub buses: Vec<Bus>,
    pub fx_returns: Vec<FxReturn>,
    pub main: MainOut,
    pub matrix: Vec<MatrixOut>,
    pub dcas: Vec<Dca>,
    pub scene: u32,
    pub scene_name: String,
    /// Channel index (1-based) that the console reports as soloed, if any.
    pub solo_channel: Option<u8>,
    /// Unix milliseconds of the last change applied to this model.
    pub updated_ms: u64,
}

impl Default for ConsoleState {
    fn default() -> Self {
        Self {
            info: None,
            channels: (0..NUM_CHANNELS).map(Channel::new).collect(),
            buses: (0..NUM_BUSES).map(Bus::new).collect(),
            fx_returns: (0..NUM_FX_RETURNS).map(FxReturn::new).collect(),
            main: MainOut::default(),
            matrix: (0..NUM_MATRIX).map(MatrixOut::new).collect(),
            dcas: (0..NUM_DCAS).map(Dca::new).collect(),
            scene: 1,
            scene_name: "Scene 01".into(),
            solo_channel: None,
            updated_ms: 0,
        }
    }
}

impl ConsoleState {
    /// Refresh a channel's `db` field from its fader position (used after sync).
    pub fn normalize(&mut self) {
        for ch in self.channels.iter_mut() {
            ch.db = fader_to_db(ch.fader);
        }
        for b in self.buses.iter_mut() {
            b.db = fader_to_db(b.fader);
        }
        for fx in self.fx_returns.iter_mut() {
            fx.db = fader_to_db(fx.fader);
        }
        for m in self.matrix.iter_mut() {
            m.db = fader_to_db(m.fader);
        }
        for d in self.dcas.iter_mut() {
            d.db = fader_to_db(d.fader);
        }
        self.main.st_db = fader_to_db(self.main.st_fader);
        self.main.m_db = fader_to_db(self.main.m_fader);
    }
}

/// Human-readable channel label including index, used in logs/recommendations.
pub fn channel_label(state: &ConsoleState, ch_index: u8) -> String {
    match state.channels.get(ch_index as usize - 1) {
        Some(c) if !c.name.trim().is_empty() => format!("Ch {} \"{}\"", ch_index, c.name.trim()),
        _ => format!("Ch {ch_index}"),
    }
}
