//! Application core behind the Tauri commands.
//!
//! This module owns the live session (X32 link, capture stream, pipeline,
//! persisted store) and turns the backend state into the snapshot the UI
//! renders. It contains **no** audio analysis or mixing logic of its own: every
//! measurement comes from `dsp`, every proposal from `brain`, every write goes
//! through the safety-checked typed `Param` path, and persistence is `store`.
//!
//! Honesty rules enforced here (spec §6/§25):
//! * Measurements are only shown when real audio is being captured. With no
//!   capture stream the snapshot reports `capture.active = false` and the UI
//!   shows that capture is not running instead of fabricated numbers.
//! * Console state from the simulator is labelled `sim: true` and the UI shows
//!   a "Simulator" badge.
//! * The reasoning layer can only rank existing recommendation IDs.

use brain::{Adjustment, MixHealth, Param, Recommendation, Role, Risk};
use capture::{CaptureHealth, CaptureSession, ChannelMap};
use engine::{singer, soundcheck_plan, Mode, SoundcheckStep};
use pipeline::{AppliedChange, Console, Pipeline};
use reasoning::{deterministic_brief, PriorityPlan, ReasoningConfig};
use room::{
    diagnose, room_modes, tightest_mode_gap_hz, ChannelEqMove, MeasurementResults, RoomConfig,
    RoomDiagnosis, RoomMode,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use store::{ChannelProfile, Store};
use tokio::sync::mpsc::UnboundedSender;
use x32::model::ConsoleState;
use x32::osc::{Message, Value as OscValue};
use x32::X32Link;

pub fn now_ms() -> u64 {
    dsp::now_ms()
}

// ---------------------------------------------------------------------------
// DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityItem {
    pub ts_ms: u64,
    pub level: String,
    pub category: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecommendationView {
    pub id: String,
    pub rule: String,
    pub title: String,
    pub explanation: String,
    pub param_label: String,
    pub param: Param,
    pub channel: Option<u8>,
    pub adjustment: Adjustment,
    pub can_apply: bool,
    pub apply_note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomView {
    pub diagnosis: RoomDiagnosis,
    pub modes: Vec<RoomMode>,
    pub mode_count: usize,
    pub absorption_m2: f32,
    pub surface_areas_m2: (f32, f32, f32, f32),
    pub target_rt60_s: (f32, f32),
    pub rt60_in_target: bool,
    pub tightest_mode_gap_hz: Option<(f32, f32)>,
}

struct RecItem {
    id: String,
    rec: Recommendation,
    handled: bool,
}

/// Console adapter used by the pipeline cycle: reads a working copy of the
/// console state and forwards OSC writes through the link's send channel.
struct BridgeConsole {
    state: ConsoleState,
    tx: Option<UnboundedSender<Vec<(String, OscValue)>>>,
}

impl Console for BridgeConsole {
    fn state(&self) -> &ConsoleState {
        &self.state
    }

    fn apply(&mut self, messages: &[(String, OscValue)]) -> Result<(), String> {
        for (addr, val) in messages {
            let msg = Message::with(addr.clone(), vec![val.clone()]);
            if !x32::params::apply_osc(&mut self.state, &msg) {
                return Err(format!("console model rejected {addr}"));
            }
        }
        match &self.tx {
            Some(tx) => tx.send(messages.to_vec()).map_err(|_| "console link is closed".to_string()),
            None => Err("no console link".into()),
        }
    }
}

// ---------------------------------------------------------------------------
// Engine
// ---------------------------------------------------------------------------

pub struct Engine {
    pipeline: Arc<Mutex<Pipeline>>,
    mode: Mode,
    mirror: ConsoleState,
    link: Option<Arc<X32Link>>,
    link_state: Option<Arc<tokio::sync::RwLock<ConsoleState>>>,
    send_tx: Option<UnboundedSender<Vec<(String, OscValue)>>>,
    link_host: String,
    link_port: u16,
    sim: bool,
    link_error: Arc<Mutex<Option<String>>>,
    capture: Option<CaptureSession>,
    capture_thread: Option<std::thread::JoinHandle<()>>,
    capture_sr: f32,
    pending_audio: bool,
    recs: Vec<RecItem>,
    dropped: Vec<(String, String)>,
    rejected: HashSet<String>,
    plan: Option<PriorityPlan>,
    reasoning: ReasoningConfig,
    room_config: Option<RoomConfig>,
    room_measurement: Option<MeasurementResults>,
    room_view: Option<RoomView>,
    room_eq_moves: Vec<ChannelEqMove>,
    activity: Vec<ActivityItem>,
    cycle_count: u64,
    last_cycle_ms: u64,
    last_write_ms: u64,
    /// Set while an autonomous-capable mode is blocked by a lost console link or
    /// a lost audio feed (spec §20). Cleared automatically when the link/feed
    /// returns. Exposed to the UI as `autonomyHalted`.
    autonomy_halted: Option<String>,
    pub db_path: String,
}

fn default_activity(msg: &str) -> ActivityItem {
    ActivityItem { ts_ms: now_ms(), level: "info".into(), category: "app".into(), message: msg.to_string() }
}

fn risk_ok(risk: Risk) -> &'static str {
    match risk {
        Risk::Low => "low",
        Risk::Medium => "medium",
        Risk::High => "high",
    }
}

pub struct SingerJob {
    pub link: Option<Arc<X32Link>>,
    pub target: u8,
    pub entries: Vec<singer::Entry>,
    pub undo: Vec<singer::Entry>,
    pub profile_name: String,
    pub include_mix: bool,
    pub is_undo: bool,
}

impl Engine {
    pub fn new(db_path: Option<&str>) -> Self {
        let (store, path) = match db_path {
            Some(p) => match Store::open(p) {
                Ok(s) => (s, p.to_string()),
                Err(e) => {
                    eprintln!("mixmaster: cannot open {p} ({e}); using in-memory store");
                    (Store::open_in_memory().expect("in-memory store"), ":memory:".into())
                }
            },
            None => (Store::open_in_memory().expect("in-memory store"), ":memory:".into()),
        };
        let reasoning: ReasoningConfig = store
            .setting("reasoning")
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        let room_config = store.setting("roomConfig").ok().flatten().and_then(|v| serde_json::from_value(v).ok());
        let room_measurement = store.setting("roomMeasurement").ok().flatten().and_then(|v| serde_json::from_value(v).ok());
        let mut e = Self {
            pipeline: Arc::new(Mutex::new(Pipeline::new(Mode::Assisted, store, brain::Limits::default()))),
            mode: Mode::Assisted,
            mirror: ConsoleState::default(),
            link: None,
            link_state: None,
            send_tx: None,
            link_host: "127.0.0.1".into(),
            link_port: 10023,
            sim: false,
            link_error: Arc::new(Mutex::new(None)),
            capture: None,
            capture_thread: None,
            capture_sr: 0.0,
            pending_audio: false,
            recs: Vec::new(),
            dropped: Vec::new(),
            rejected: HashSet::new(),
            plan: None,
            reasoning,
            room_config,
            room_measurement,
            room_view: None,
            room_eq_moves: Vec::new(),
            activity: vec![default_activity("MixMaster AI started. Connect to a console to begin.")],
            cycle_count: 0,
            last_cycle_ms: 0,
            last_write_ms: 0,
            autonomy_halted: None,
            db_path: path,
        };
        if let Some(cfg) = e.room_config.clone() {
            let m = e.room_measurement.clone();
            e.set_room(cfg, m, Vec::new());
        }
        e
    }

    pub fn push_activity(&mut self, item: ActivityItem) {
        self.activity.push(item);
        if self.activity.len() > 300 {
            let overflow = self.activity.len() - 300;
            self.activity.drain(0..overflow);
        }
    }

    fn log(&mut self, level: &str, category: &str, message: impl Into<String>) {
        let message = message.into();
        self.activity.push(ActivityItem { ts_ms: now_ms(), level: level.into(), category: category.into(), message: message.clone() });
        if self.activity.len() > 300 {
            let overflow = self.activity.len() - 300;
            self.activity.drain(0..overflow);
        }
        let pipe = self.pipeline.lock().unwrap();
        pipe.store.log_event(now_ms(), level, category, &message, None).ok();
    }

    fn store(&self) -> std::sync::MutexGuard<'_, Pipeline> {
        self.pipeline.lock().unwrap()
    }

    // ---- Link lifecycle ---------------------------------------------------

    /// Install a freshly connected link (called from the async Tauri command).
    pub fn install_link(
        &mut self,
        link: Arc<X32Link>,
        link_state: Arc<tokio::sync::RwLock<ConsoleState>>,
        host: String,
        port: u16,
        sim: bool,
        synced: x32::SyncReport,
    ) {
        if let Some(old) = &self.link {
            // Detach the old task set; the new link replaces it.
            let old = old.clone();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move { old.disconnect().await });
            }
        }
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<(String, OscValue)>>();
        let link_task = link.clone();
        let err = self.link_error.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                while let Some(msgs) = rx.recv().await {
                    for (addr, val) in msgs {
                        let msg = Message::with(addr.clone(), vec![val]);
                        if let Err(e) = link_task.send(&msg).await {
                            if let Ok(mut g) = err.lock() {
                                *g = Some(format!("OSC write failed for {addr}: {e}"));
                            }
                        }
                    }
                }
            });
        }
        self.link = Some(link);
        self.link_state = Some(link_state);
        self.send_tx = Some(tx);
        self.link_host = host.clone();
        self.link_port = port;
        self.sim = sim;
        *self.link_error.lock().unwrap() = None;
        {
            let mut pipe = self.pipeline.lock().unwrap();
            pipe.reset_measurements();
        }
        self.recs.clear();
        self.plan = None;
        self.cycle_count = 0;
        let kind = if sim { "simulator" } else { "X32 console" };
        self.log(
            "info",
            "link",
            format!(
                "Connected to {kind} at {host}:{port} — synced {}/{} parameters ({} failed, {} ms).",
                synced.received, synced.requested, synced.failed, synced.duration_ms
            ),
        );
    }

    pub fn disconnect(&mut self) {
        self.stop_capture();
        if let Some(link) = self.link.take() {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move { link.disconnect().await });
            }
        }
        self.link_state = None;
        self.send_tx = None;
        self.sim = false;
        self.recs.clear();
        self.plan = None;
        {
            let mut pipe = self.pipeline.lock().unwrap();
            pipe.reset_measurements();
        }
        self.log("info", "link", "Disconnected from console.");
    }

    pub fn is_linked(&self) -> bool {
        self.link.as_ref().map(|l| l.is_connected()).unwrap_or(false)
    }

    /// Target of the previously established link, if the app is supposed to be
    /// connected (used by the background loop for automatic reconnection).
    pub fn link_target(&self) -> Option<(String, u16, bool)> {
        if self.link.is_some() {
            Some((self.link_host.clone(), self.link_port, self.sim))
        } else {
            None
        }
    }

    /// Pull the link's authoritative console model into our working mirror.
    /// Writes we just sent are applied optimistically to the mirror; for a short
    /// grace window after a write the mirror is kept optimistic so an older,
    /// in-flight console echo cannot temporarily revert the value the operator
    /// just set. After the window the link state (which by then includes our
    /// writes and any console-side change) is authoritative again.
    fn refresh_mirror(&mut self) {
        const WRITE_GRACE_MS: u64 = 1200;
        if self.last_write_ms != 0 && now_ms().saturating_sub(self.last_write_ms) < WRITE_GRACE_MS {
            return;
        }
        if let Some(ls) = &self.link_state {
            if let Ok(st) = ls.try_read() {
                self.mirror = st.clone();
            }
        }
    }

    // ---- Capture ----------------------------------------------------------

    pub fn start_capture(&mut self, device: Option<String>, channels: u16, main_lr: Option<(usize, usize)>) -> Result<(), String> {
        self.stop_capture();
        let n = channels.clamp(1, 32);
        let strips: Vec<u8> = (1..=n as u8).collect();
        let mut map = ChannelMap::x32_usb_identity(&strips);
        if let Some((l, r)) = main_lr {
            map.push(ChannelMap { strip: 33, device_channel: l });
            map.push(ChannelMap { strip: 34, device_channel: r });
        }
        let mut session = capture::start_capture(device.as_deref(), None, map, 32).map_err(|e| {
            let msg = format!("Audio capture could not start: {e}");
            msg
        })?;
        let sr = session.sample_rate as f32;
        let health = session.health();
        let rx = session.receiver.take().ok_or("capture receiver already taken")?;
        let pipe = self.pipeline.clone();
        self.capture = Some(session);
        self.capture_sr = sr;
        self.pending_audio = true;
        self.capture_thread = Some(std::thread::spawn(move || {
            while let Ok(block) = rx.recv() {
                let mut main_l: Option<Vec<f32>> = None;
                let mut main_r: Option<Vec<f32>> = None;
                let mut p = pipe.lock().unwrap();
                for (strip, samples) in block.channels {
                    match strip {
                        33 => main_l = Some(samples),
                        34 => main_r = Some(samples),
                        _ => p.push_audio(strip, &samples, sr),
                    }
                }
                if let (Some(l), Some(r)) = (main_l, main_r) {
                    p.push_stereo(&l, &r);
                }
            }
        }));
        self.log(
            "info",
            "capture",
            format!(
                "Audio capture started on '{}' at {} Hz, {} device channels -> {} mapped strips{}.",
                health.device_name,
                health.sample_rate,
                health.device_channels,
                health.mapped_channels,
                if main_lr.is_some() { " (incl. Main LR)" } else { "" }
            ),
        );
        Ok(())
    }

    pub fn stop_capture(&mut self) {
        if self.capture.take().is_some() {
            let thread = self.capture_thread.take();
            drop(thread);
            self.pending_audio = false;
            {
                let mut pipe = self.pipeline.lock().unwrap();
                pipe.reset_measurements();
            }
            self.recs.clear();
            self.log("info", "capture", "Audio capture stopped; PCM analyses cleared (network meter levels still apply when the console link is live).");
        }
    }

    pub fn capture_health(&self) -> Option<CaptureHealth> {
        self.capture.as_ref().map(|c| c.health())
    }

    /// Ordered soundcheck checklist (spec §12 Mode 4), derived from the current
    /// console state, the latest measured analyses, and the resolved channel
    /// roles. Computed live so the guidance tracks the operator's progress.
    pub fn soundcheck_steps(&self) -> Vec<SoundcheckStep> {
        let (analyses, roles) = {
            let pipe = self.pipeline.lock().unwrap();
            let a: Vec<(u8, dsp::ChannelAnalysis)> = pipe.last_analyses().iter().map(|(k, v)| (*k, v.clone())).collect();
            let r: Vec<(u8, Role)> = pipe.last_roles().iter().map(|(k, v)| (*k, *v)).collect();
            (a, r)
        };
        soundcheck_plan(&self.mirror, &analyses, &roles)
    }

    /// Reason autonomous adjustments are currently blocked, if any (spec §20):
    /// a lost console link, or a lost audio feed while capture is enabled. Only
    /// relevant when the active mode is allowed to apply changes unattended.
    fn autonomy_block(&self, capture_live: bool, meters_live: bool) -> Option<&'static str> {
        if !self.mode.may_apply() {
            return None;
        }
        if !self.is_linked() {
            return Some("console connection lost");
        }
        if !capture_live && !meters_live {
            return Some("audio and meter feeds lost");
        }
        None
    }

    /// Track the halt state, logging once when the block appears and once when
    /// it clears (rather than on every cycle).
    fn update_halt_state(&mut self, block: Option<&'static str>) {
        match (block, self.autonomy_halted.as_deref()) {
            (Some(reason), None) => {
                self.autonomy_halted = Some(reason.to_string());
                self.log(
                    "error",
                    "safety",
                    format!("Autonomous adjustments halted: {reason}. No automatic changes will be made until the console and measurement feed are restored."),
                );
            }
            (None, Some(_)) => {
                self.autonomy_halted = None;
                self.log("info", "safety", "Console and measurement feed restored — autonomous adjustments resumed.");
            }
            _ => {}
        }
    }

    // ---- Cycle ------------------------------------------------------------

    /// One full observe→decide→apply→verify cycle, called by the background loop
    /// and by the "Run cycle now" button.
    pub fn cycle(&mut self) -> Result<(), String> {
        self.refresh_mirror();
        let now = now_ms();
        // Spec §20: if the console link or audio feed is lost while the mode may
        // apply changes unattended, degrade to Monitor Only for this cycle so no
        // automatic adjustment is made from stale measurements, and notify.
        // Console network signal data (no audio capture needed): per-channel
        // levels accumulated from `/meters/1` OSC blobs, ignored when stale.
        let meter_levels = self
            .link
            .as_ref()
            .filter(|l| l.is_connected())
            .map(|l| l.drain_meter_levels(now, 3000))
            .unwrap_or_default();
        let meters_live = !meter_levels.is_empty();
        let capture_configured = self.capture.is_some();
        let capture_live = capture_configured
            && self.capture_health().map(|h| h.receiving).unwrap_or(false);
        let block = self.autonomy_block(capture_live, meters_live);
        let effective_mode = if block.is_some() { Mode::MonitorOnly } else { self.mode };
        let tx = self.send_tx.clone();
        let pipe_arc = self.pipeline.clone();
        let (health, decision, applied, verification, reverted, console_error, analyses, roles, stereo) = {
            let mut pipe = pipe_arc.lock().unwrap();
            pipe.mode = effective_mode;
            if capture_configured && !capture_live {
                // Capture is configured but its frames stopped: never let the
                // analyzer's last PCM snapshots masquerade as live evidence.
                pipe.clear_audio_analyzers();
            }
            pipe.push_meter_levels(meter_levels);
            let mut bridge = BridgeConsole { state: self.mirror.clone(), tx };
            let report = pipe.cycle(&mut bridge, now, 8);
            self.mirror = bridge.state;
            (
                report.health,
                report.decision,
                report.applied,
                report.verification,
                report.reverted,
                report.console_error,
                pipe.last_analyses().clone(),
                pipe.last_roles().clone(),
                pipe.last_stereo().cloned(),
            )
        };
        let _ = (&analyses, &roles, &stereo, &health);
        self.cycle_count += 1;
        self.last_cycle_ms = now;
        self.update_halt_state(block);

        if let Some(err) = &console_error {
            self.log("error", "console", format!("Console write error: {err}"));
        }
        if let Some(v) = &verification {
            self.log(
                if v.success { "info" } else { "warn" },
                "verify",
                format!("{} Verification: {}", if v.success { "✓" } else { "✗" }, v.note),
            );
        }
        if let Some(note) = &reverted {
            self.log("warn", "revert", format!("Automatic revert: {note}"));
        }
        for change in &applied {
            self.report_applied(change);
        }

        // Build the actionable list: suggestions the operator may apply, plus
        // applied ones marked handled so the UI can show the activity.
        let mut items: Vec<RecItem> = Vec::new();
        let mut id = 0usize;
        for r in decision.apply.iter().chain(decision.suggest.iter()) {
            id += 1;
            let key = rec_key(r);
            let handled = self.rejected.contains(&key) || decision.apply.iter().any(|a| rec_key(a) == key);
            items.push(RecItem { id: format!("rec-{id}"), rec: r.clone(), handled });
        }
        self.recs = items;
        self.dropped = decision.dropped;
        Ok(())
    }

    fn report_applied(&mut self, c: &AppliedChange) {
        let label = c.adjustment.param.label();
        let msg = format!(
            "{} [{}] {}: {:.2} → {:.2} ({}) — {}",
            c.title, c.rule, label, c.adjustment.from, c.adjustment.to, risk_ok(c.adjustment.risk), c.adjustment.reason
        );
        self.log("info", "apply", msg);
    }

    // ---- Mutations --------------------------------------------------------

    fn require_link(&self) -> Result<(), String> {
        if self.send_tx.is_none() || !self.is_linked() {
            return Err("Not connected to a console. Connect to an X32 or the simulator first.".into());
        }
        Ok(())
    }

    /// Apply OSC messages to the working mirror and forward them to the link.
    fn write_messages(&mut self, msgs: &[(String, OscValue)]) -> Result<(), String> {
        self.require_link()?;
        for (addr, val) in msgs {
            let msg = Message::with(addr.clone(), vec![val.clone()]);
            if !x32::params::apply_osc(&mut self.mirror, &msg) {
                return Err(format!("console model does not handle {addr}"));
            }
        }
        if let Some(tx) = &self.send_tx {
            tx.send(msgs.to_vec()).map_err(|_| "console link is closed".to_string())?;
        }
        self.last_write_ms = now_ms();
        Ok(())
    }

    pub fn set_mode(&mut self, mode: Mode) -> Value {
        self.mode = mode;
        {
            let mut pipe = self.pipeline.lock().unwrap();
            pipe.mode = mode;
        }
        self.log("info", "mode", format!("Operating mode set to {}.", mode.label()));
        self.snapshot()
    }

    pub fn apply_recommendation(&mut self, id: &str) -> Result<Value, String> {
        self.require_link()?;
        let rec = self
            .recs
            .iter()
            .find(|r| r.id == id && !r.handled)
            .map(|r| r.rec.clone())
            .ok_or_else(|| format!("Recommendation {id} is no longer available (the mix was re-evaluated)."))?;
        let now = now_ms();
        let adj = rec.adjustment.clone();
        let pipe_arc = self.pipeline.clone();
        {
            let mut pipe = pipe_arc.lock().unwrap();
            pipe.preview_allowed(&adj, now).map_err(|d| format!("Safety controller denied this change: {d}"))?;
            let msgs = engine::param_messages(&adj.param, adj.to);
            if msgs.is_empty() {
                return Err(format!("No OSC mapping for {:?}", adj.param));
            }
            let channel = param_channel(&adj.param);
            self.write_messages(&msgs)?;
            if pipe.store.latest_snapshot("baseline").ok().flatten().is_none() {
                if let Ok(data) = serde_json::to_value(&self.mirror) {
                    pipe.store.baseline_snapshot(now, &data).ok();
                }
            }
            pipe.safety.record(adj.clone(), now);
            pipe.store
                .log_adjustment(now, channel, &rec.rule, &adj)
                .map_err(|e| format!("journal write failed: {e}"))?;
        }
        if let Some(it) = self.recs.iter_mut().find(|r| r.id == id) {
            it.handled = true;
        }
        self.log(
            "info",
            "apply",
            format!(
                "Operator applied \"{}\" ({}): {} {:.2} → {:.2} — {}",
                rec.title, rec.rule, adj.param.label(), adj.from, adj.to, rec.explanation
            ),
        );
        Ok(self.snapshot())
    }

    pub fn reject_recommendation(&mut self, id: &str) -> Result<Value, String> {
        let idx = self.recs.iter().position(|r| r.id == id).ok_or_else(|| format!("Recommendation {id} not found."))?;
        let rec = self.recs[idx].rec.clone();
        self.rejected.insert(rec_key(&rec));
        self.recs[idx].handled = true;
        self.log("info", "reject", format!("Operator rejected \"{}\" ({}); it will not be proposed again until rejections are cleared.", rec.title, rec.rule));
        Ok(self.snapshot())
    }

    pub fn clear_rejections(&mut self) -> Value {
        self.rejected.clear();
        self.log("info", "reject", "Rejected recommendations cleared.");
        self.snapshot()
    }

    pub fn undo_last(&mut self) -> Result<Value, String> {
        self.require_link()?;
        let undo = {
            let mut pipe = self.pipeline.lock().unwrap();
            pipe.safety.undo_last()
        };
        let Some(adj) = undo else {
            return Err("Nothing to undo — there is no active AI adjustment.".into());
        };
        let msgs = engine::param_messages(&adj.param, adj.to);
        self.write_messages(&msgs)?;
        {
            let pipe = self.pipeline.lock().unwrap();
            if let Ok(rows) = pipe.store.adjustments(30) {
                if let Some(row) = rows.into_iter().find(|r| !r.reverted && r.rule != "operator-manual") {
                    pipe.store.mark_reverted(row.id).ok();
                }
            }
        }
        self.log("info", "undo", format!("Undid {} {} → {:.2} (restored {:.2}).", adj.param.label(), adj.from, adj.to, adj.from));
        Ok(self.snapshot())
    }

    pub fn apply_param(&mut self, param: Param, value: f32) -> Result<Value, String> {
        self.require_link()?;
        if !value.is_finite() {
            return Err("Value is not finite.".into());
        }
        let from = {
            let pipe = self.pipeline.lock().unwrap();
            let raw = current_param_value(&self.mirror, &param);
            // A fader parked at the bottom reports -∞; use the bottom of the
            // safe range for the journal's `from` so the entry stays finite.
            if raw.is_finite() { raw } else { pipe.safety.range(&param).0 }
        };
        let adj = Adjustment {
            param,
            from,
            to: value,
            reason: "Operator manual change".into(),
            expected_effect: "Operator-requested setting".into(),
            confidence: 1.0,
            risk: Risk::Low,
        };
        {
            let pipe = self.pipeline.lock().unwrap();
            pipe.safety.check_operator(&adj).map_err(|d| format!("Rejected by safety range check: {d}"))?;
        }
        let msgs = engine::param_messages(&adj.param, adj.to);
        if msgs.is_empty() {
            return Err(format!("No OSC mapping for {:?}", adj.param));
        }
        self.write_messages(&msgs)?;
        {
            let pipe = self.pipeline.lock().unwrap();
            pipe.store
                .log_adjustment(now_ms(), param_channel(&adj.param), "operator-manual", &adj)
                .map_err(|e| format!("journal write failed: {e}"))?;
        }
        Ok(self.snapshot())
    }

    pub fn set_channel_mute(&mut self, channel: u8, muted: bool) -> Result<Value, String> {
        if !(1..=32).contains(&channel) {
            return Err("Channel must be 1..32".into());
        }
        let addr = format!("/ch/{channel:02}/mix/on");
        let msgs = vec![(addr, OscValue::Int(if muted { 0 } else { 1 }))];
        self.write_messages(&msgs)?;
        self.log("info", "mixer", format!("Channel {channel} {}", if muted { "muted" } else { "unmuted" }));
        Ok(self.snapshot())
    }

    pub fn set_channel_name(&mut self, channel: u8, name: String) -> Result<Value, String> {
        if !(1..=32).contains(&channel) {
            return Err("Channel must be 1..32".into());
        }
        let clean: String = name.chars().filter(|c| !c.is_control()).take(16).collect();
        let addr = format!("/ch/{channel:02}/config/name");
        let msgs = vec![(addr, OscValue::Str(clean.clone()))];
        self.write_messages(&msgs)?;
        self.log("info", "mixer", format!("Channel {channel} renamed to \"{clean}\""));
        Ok(self.snapshot())
    }

    pub fn set_role(&mut self, channel: u8, role: Role) -> Value {
        {
            let mut pipe = self.pipeline.lock().unwrap();
            pipe.set_role_override(channel, role);
        }
        self.log("info", "mixer", format!("Channel {channel} role pinned to {role:?}"));
        self.snapshot()
    }

    // ---- Reasoning (Layer 4) ---------------------------------------------

    pub fn mix_context(&self) -> reasoning::MixContext {
        let pipe = self.pipeline.lock().unwrap();
        let health = pipe.last_report.as_ref().map(|r| r.health.clone());
        let analyses = pipe.last_analyses().clone();
        let roles = pipe.last_roles().clone();
        drop(pipe);
        let health_categories: Vec<reasoning::CategorySnapshot> = health
            .as_ref()
            .map(|h| {
                h.categories
                    .iter()
                    .map(|c| reasoning::CategorySnapshot { key: c.key.clone(), label: c.label.clone(), score: c.score, findings: c.findings.clone() })
                    .collect()
            })
            .unwrap_or_default();
        let channels: Vec<reasoning::ChannelContext> = self
            .mirror
            .channels
            .iter()
            .enumerate()
            .map(|(i, ch)| {
                let ch_no = (i + 1) as u8;
                match analyses.get(&ch_no) {
                    Some(a) => reasoning::ChannelContext {
                        channel: ch_no,
                        name: ch.name.clone(),
                        role: roles.get(&ch_no).map(|r| format!("{r:?}")).unwrap_or_else(|| "Unknown".into()),
                        active: a.active,
                        rms_db: a.rms_db,
                        peak_db: a.peak_db,
                        clipping: a.clipping,
                        feedback_risk: a.feedback.iter().map(|f| f.confidence).fold(0.0, f32::max),
                    },
                    None => reasoning::ChannelContext {
                        channel: ch_no,
                        name: ch.name.clone(),
                        role: "Unknown".into(),
                        active: false,
                        rms_db: -120.0,
                        peak_db: -120.0,
                        clipping: false,
                        feedback_risk: 0.0,
                    },
                }
            })
            .collect();
        let recs: Vec<Recommendation> = self.recs.iter().filter(|r| !r.handled).map(|r| r.rec.clone()).collect();
        let room_issues = self
            .room_view
            .as_ref()
            .map(|rv| {
                rv.diagnosis
                    .issues
                    .iter()
                    .map(|i| reasoning::RoomIssueContext {
                        domain: i.domain.label().to_string(),
                        severity: format!("{:?}", i.severity),
                        title: i.title.clone(),
                        detail: i.detail.clone(),
                        measurement: i.measurement.clone(),
                        recommendation: i.recommendation.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut notes = Vec::new();
        if self.capture.is_none() {
            if analyses.values().any(|a| a.level_source == "osc-meter") {
                notes.push("No audio capture is running: analyses come from console network meters only (no spectrum, feedback or room measurements).".to_string());
            } else {
                notes.push("No audio capture is running and no console meter data is available: channel analyses are unavailable.".to_string());
            }
        }
        let overall_health = health.as_ref().map(|h| h.overall).unwrap_or(0.0);
        reasoning::MixContext {
            mode: self.mode.label().to_string(),
            overall_health,
            health_categories,
            channels,
            recommendations: reasoning::recommendation_contexts(&recs),
            room_issues,
            notes,
        }
    }

    pub fn reasoning_config(&self) -> ReasoningConfig {
        self.reasoning.clone()
    }

    pub fn set_reasoning_config(&mut self, cfg: ReasoningConfig) -> Result<Value, String> {
        if !(cfg.endpoint.starts_with("http://") || cfg.endpoint.starts_with("https://")) {
            return Err("Endpoint must start with http:// or https://".into());
        }
        if cfg.model.trim().is_empty() {
            return Err("Model name is required".into());
        }
        if cfg.timeout_s == 0 || cfg.timeout_s > 120 {
            return Err("Timeout must be 1..120 seconds".into());
        }
        if cfg.max_priorities == 0 || cfg.max_priorities > 10 {
            return Err("Max priorities must be 1..10".into());
        }
        if !cfg.api_key_env.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || cfg.api_key_env.is_empty() {
            return Err("API key env var name may only contain letters, digits and underscores".into());
        }
        self.reasoning = cfg.clone();
        {
            let pipe = self.pipeline.lock().unwrap();
            pipe.store
                .set_setting("reasoning", &serde_json::to_value(&cfg).map_err(|e| e.to_string())?, now_ms())
                .map_err(|e| e.to_string())?;
        }
        self.plan = None;
        Ok(self.snapshot())
    }

    /// Store a reasoning plan (called after the async HTTP call completes).
    pub fn store_plan(&mut self, plan: PriorityPlan) -> Value {
        if let Some(e) = &plan.error {
            self.log("warn", "reasoning", format!("Reasoning layer: {e}; deterministic ordering used."));
        } else if plan.source == reasoning::PlanSource::Llm {
            self.log("info", "reasoning", format!("Reasoning layer produced {} priorities with {}.", plan.brief.priorities.len(), plan.model));
        }
        self.plan = Some(plan);
        self.snapshot()
    }

    /// Deterministic plan without any network call (also the offline default).
    pub fn local_plan(&mut self) -> Value {
        let ctx = self.mix_context();
        let plan = PriorityPlan {
            source: reasoning::PlanSource::Deterministic,
            model: "deterministic".into(),
            brief: deterministic_brief(&ctx),
            error: None,
            candidates_evaluated: ctx.recommendations.len(),
            dropped_unknown_ids: 0,
        };
        self.plan = Some(plan);
        self.snapshot()
    }

    // ---- Room / PA --------------------------------------------------------

    pub fn set_room(&mut self, config: RoomConfig, measurement: Option<MeasurementResults>, eq_moves: Vec<ChannelEqMove>) -> RoomView {
        let diagnosis = diagnose(&config, measurement.as_ref(), &eq_moves);
        let modes = room_modes(&config.dimensions, diagnosis.schroeder_hz.min(300.0));
        let (tmin, tmax) = config.programme.target_rt60_s();
        let gap = tightest_mode_gap_hz(&modes);
        let view = RoomView {
            rt60_in_target: diagnosis.rt60_used_s >= tmin && diagnosis.rt60_used_s <= tmax,
            mode_count: modes.len(),
            modes,
            absorption_m2: room::absorption_area_m2(&config),
            surface_areas_m2: room::surface_area_m2(&config.dimensions),
            target_rt60_s: (tmin, tmax),
            tightest_mode_gap_hz: gap,
            diagnosis,
        };
        self.room_config = Some(config);
        self.room_measurement = measurement;
        self.room_eq_moves = eq_moves;
        self.room_view = Some(view.clone());
        view
    }

    pub fn room_set(&mut self, config: RoomConfig, measurement: Option<MeasurementResults>, eq_moves: Vec<ChannelEqMove>, persist: bool) -> Result<Value, String> {
        let cfg_json = serde_json::to_value(&config).map_err(|e| e.to_string())?;
        let meas_json = measurement.as_ref().map(serde_json::to_value).transpose().map_err(|e| e.to_string())?;
        self.set_room(config, measurement, eq_moves);
        if persist {
            let pipe = self.pipeline.lock().unwrap();
            pipe.store.set_setting("roomConfig", &cfg_json, now_ms()).map_err(|e| e.to_string())?;
            match &meas_json {
                Some(m) => pipe.store.set_setting("roomMeasurement", m, now_ms()).map_err(|e| e.to_string())?,
                None => {
                    pipe.store.set_setting("roomMeasurement", &Value::Null, now_ms()).map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(self.snapshot())
    }

    pub fn room_view(&self) -> Option<RoomView> {
        self.room_view.clone()
    }

    pub fn save_venue(&mut self, name: &str, notes: &str) -> Result<Value, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("Venue name is required".into());
        }
        let config = self.room_config.clone().ok_or("Configure the room first.")?;
        let room_json = serde_json::to_value(&config).map_err(|e| e.to_string())?;
        let pa_json = json!({
            "measurement": self.room_measurement,
            "programme": config.programme,
            "speakers": config.speakers.len(),
            "subwoofers": config.subwoofers.len(),
        });
        let pipe = self.pipeline.lock().unwrap();
        pipe.store
            .upsert_venue(name, &room_json, &pa_json, notes, now_ms())
            .map_err(|e| e.to_string())?;
        drop(pipe);
        self.log("info", "room", format!("Venue \"{name}\" saved."));
        Ok(self.snapshot())
    }

    pub fn load_venue(&mut self, name: &str) -> Result<Value, String> {
        let (room_json, pa_json) = {
            let pipe = self.pipeline.lock().unwrap();
            let v = pipe.store.venue_by_name(name).map_err(|e| e.to_string())?.ok_or_else(|| format!("Venue \"{name}\" not found."))?;
            (v.room, v.pa)
        };
        let config: RoomConfig = serde_json::from_value(room_json).map_err(|e| format!("Saved venue room data is invalid: {e}"))?;
        let measurement: Option<MeasurementResults> = pa_json
            .get("measurement")
            .filter(|v| !v.is_null())
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        self.set_room(config.clone(), measurement.clone(), Vec::new());
        let pipe = self.pipeline.lock().unwrap();
        pipe.store.set_setting("roomConfig", &serde_json::to_value(&config).map_err(|e| e.to_string())?, now_ms()).ok();
        if let Some(m) = &measurement {
            if let Ok(mj) = serde_json::to_value(m) {
                pipe.store.set_setting("roomMeasurement", &mj, now_ms()).ok();
            }
        }
        drop(pipe);
        self.log("info", "room", format!("Venue \"{name}\" loaded into Room Tuning."));
        Ok(self.snapshot())
    }

    pub fn delete_venue(&mut self, name: &str) -> Result<Value, String> {
        let pipe = self.pipeline.lock().unwrap();
        pipe.store.delete_venue(name).map_err(|e| e.to_string())?;
        drop(pipe);
        self.log("info", "room", format!("Venue \"{name}\" deleted."));
        Ok(self.snapshot())
    }


    // ---- Singer profiles ---------------------------------------------------

    pub fn singer_profiles(&self) -> Result<Value, String> {
        let pipe = self.pipeline.lock().unwrap();
        let list = pipe.store.singer_profiles().map_err(|e| e.to_string())?;
        let undo: Vec<Value> = (1..=32u8)
            .filter_map(|ch| pipe.store.singer_undo(ch as i64).ok().flatten())
            .filter_map(|u| serde_json::to_value(u).ok())
            .collect();
        Ok(json!({ "profiles": list, "undos": undo }))
    }

    pub fn capture_singer_profile(
        &mut self,
        name: &str,
        role: &str,
        source_channel: u8,
        include_preamp: bool,
        include_mix: bool,
    ) -> Result<Value, String> {
        let name = name.trim();
        if name.is_empty() { return Err("Singer profile name is required".into()); }
        if name.len() > 80 { return Err("Singer profile name is too long".into()); }
        if !(1..=32).contains(&source_channel) { return Err("Source channel must be 1..32".into()); }
        let Some(ch) = self.mirror.channels.get((source_channel - 1) as usize) else {
            return Err(format!("Channel {source_channel} is unavailable"));
        };
        let all = singer::capture(ch);
        singer::validate(&all)?;
        let entries = singer::filter_entries(&all, include_preamp, include_mix);
        let data = serde_json::to_value(&entries).map_err(|e| e.to_string())?;
        let now = now_ms();
        let id = {
            let pipe = self.pipeline.lock().unwrap();
            pipe.store.upsert_singer_profile(name, role.trim(), source_channel as i64, &data, now)
                .map_err(|e| e.to_string())?
        };
        self.log("info", "singer-profile", format!("Singer profile \"{name}\" captured from channel {source_channel} ({} settings).", entries.len()));
        Ok(json!({ "id": id, "name": name, "entries": entries.len(), "profiles": self.singer_profiles()? }))
    }

    pub fn delete_singer_profile(&mut self, id: i64) -> Result<Value, String> {
        let removed = {
            let pipe = self.pipeline.lock().unwrap();
            pipe.store.delete_singer_profile(id).map_err(|e| e.to_string())?
        };
        if !removed { return Err("Singer profile not found".into()); }
        self.log("info", "singer-profile", format!("Singer profile #{id} deleted."));
        self.singer_profiles()
    }

    pub fn singer_preview(&self, id: i64, target: u8, include_preamp: bool, include_mix: bool) -> Result<Value, String> {
        if !(1..=32).contains(&target) { return Err("Target channel must be 1..32".into()); }
        let profile = {
            let pipe = self.pipeline.lock().unwrap();
            pipe.store.singer_profile(id).map_err(|e| e.to_string())?.ok_or("Singer profile not found")?
        };
        let all: Vec<singer::Entry> = serde_json::from_value(profile.data.clone()).map_err(|e| format!("Profile data is invalid: {e}"))?;
        singer::validate(&all)?;
        let entries = singer::filter_entries(&all, include_preamp, include_mix);
        let writes = singer::messages(target, &entries)?;
        let target_name = self.mirror.channels.get((target - 1) as usize).map(|c| c.name.clone()).unwrap_or_default();
        let source_name = self.mirror.channels.get(profile.source_channel.saturating_sub(1) as usize).map(|c| c.name.clone()).unwrap_or_default();
        Ok(json!({
            "profileId": profile.id, "profileName": profile.name, "role": profile.role,
            "sourceChannel": profile.source_channel, "sourceName": source_name,
            "target": target, "targetName": target_name,
            "includePreamp": include_preamp, "includeMix": include_mix,
            "writeCount": writes.len(),
            "writes": writes.iter().map(|(a, _)| a.clone()).collect::<Vec<_>>(),
            "note": "Apply will mute the target while writing, verify each setting by readback, then unmute only if every write succeeded. Does not change phantom power, input source, name or colour.",
        }))
    }

    pub fn singer_job(&mut self, id: i64, target: u8, include_preamp: bool, include_mix: bool) -> Result<SingerJob, String> {
        if !(1..=32).contains(&target) { return Err("Target channel must be 1..32".into()); }
        let profile = {
            let pipe = self.pipeline.lock().unwrap();
            pipe.store.singer_profile(id).map_err(|e| e.to_string())?.ok_or("Singer profile not found")?
        };
        let all: Vec<singer::Entry> = serde_json::from_value(profile.data.clone()).map_err(|e| format!("Profile data is invalid: {e}"))?;
        singer::validate(&all)?;
        let entries = singer::filter_entries(&all, include_preamp, include_mix);
        if entries.is_empty() { return Err("Nothing to apply".into()); }
        let Some(link) = self.link.clone() else { return Err("Not connected to a console.".into()); };
        let Some(t) = self.mirror.channels.get((target - 1) as usize) else { return Err(format!("Channel {target} is unavailable")); };
        let undo = singer::capture(t);
        Ok(SingerJob { link: Some(link), target, entries, undo, profile_name: profile.name.clone(), include_mix, is_undo: false })
    }

    pub fn undo_job(&mut self, target: u8) -> Result<SingerJob, String> {
        if !(1..=32).contains(&target) { return Err("Target channel must be 1..32".into()); }
        let undo_row = {
            let pipe = self.pipeline.lock().unwrap();
            pipe.store.singer_undo(target as i64).map_err(|e| e.to_string())?.ok_or("No singer-profile apply to undo on this channel")?
        };
        let entries: Vec<singer::Entry> = serde_json::from_value(undo_row.data).map_err(|e| format!("Undo data is invalid: {e}"))?;
        singer::validate(&entries)?;
        let Some(link) = self.link.clone() else { return Err("Not connected to a console.".into()); };
        let Some(t) = self.mirror.channels.get((target - 1) as usize) else { return Err(format!("Channel {target} is unavailable")); };
        let current = singer::capture(t);
        let include_mix = entries.iter().any(|e| e.key == "mix.on");
        Ok(SingerJob { link: Some(link), target, entries, undo: current, profile_name: format!("Undo {}", undo_row.profile_name), include_mix, is_undo: true })
    }

    /// Apply messages to the mirror and record audit/undo. `muted` is the state
    /// the console was verified to be in after the write sequence.
    fn singer_commit(&mut self, job: &SingerJob, muted: bool, ok: bool, reason: Option<&str>) -> Result<Value, String> {
        let now = now_ms();
        if ok {
            for e in &job.entries {
                if let Some(addr) = singer::address_for(&e.key, job.target) {
                    let msgs = singer::messages(job.target, std::slice::from_ref(e))?;
                    for (a, v) in msgs {
                        let m = Message::with(&a, vec![v]);
                        let _ = x32::params::apply_osc(&mut self.mirror, &m);
                    }
                    let _ = addr;
                }
            }
            if let Some(ch) = self.mirror.channels.get_mut((job.target - 1) as usize) {
                ch.muted = muted;
            }
            let undo_data = serde_json::to_value(&job.undo).map_err(|e| e.to_string())?;
            {
                let pipe = self.pipeline.lock().unwrap();
                if job.is_undo { pipe.store.clear_singer_undo(job.target as i64).map_err(|e| e.to_string())?; }
                else { pipe.store.save_singer_undo(job.target as i64, &job.profile_name, &undo_data, now).map_err(|e| e.to_string())?; }
                let _ = pipe.store.log_event(now, "info", "singer-profile",
                    &format!("Applied singer profile \"{}\" to channel {}", job.profile_name, job.target),
                    Some(&json!({ "profile": job.profile_name, "target": job.target, "writes": job.entries.len(), "undo": !job.is_undo })));
            }
            self.log("info", "singer-profile", format!("Singer profile \"{}\" applied to channel {} ({} settings).", job.profile_name, job.target, job.entries.len()));
        } else {
            if let Some(ch) = self.mirror.channels.get_mut((job.target - 1) as usize) { ch.muted = true; }
            let why = reason.unwrap_or("write failed");
            let _ = {
                let pipe = self.pipeline.lock().unwrap();
                pipe.store.log_event(now, "error", "singer-profile",
                    &format!("Singer profile \"{}\" failed on channel {}: {why}; target left muted", job.profile_name, job.target), None)
            };
            self.log("error", "singer-profile", format!("Singer profile \"{}\" failed on channel {}: {why}. Target left muted.", job.profile_name, job.target));
        }
        Ok(self.snapshot())
    }

    pub fn singer_succeeded(&mut self, job: &SingerJob, desired_unmuted: bool) -> Result<Value, String> {
        self.singer_commit(job, !desired_unmuted, true, None)
    }

    pub fn singer_failed(&mut self, job: &SingerJob, reason: &str) -> Result<Value, String> {
        self.singer_commit(job, true, false, Some(reason))
    }

    // ---- Profiles / scenes / settings -------------------------------------

    pub fn save_channel_profile(&mut self, p: ChannelProfile) -> Result<Value, String> {
        if !(1..=32).contains(&p.channel) {
            return Err("Channel must be 1..32".into());
        }
        if p.name.trim().is_empty() {
            return Err("Profile name is required".into());
        }
        let allowed = [
            "Kick", "Snare", "Toms", "Overheads", "Bass", "Vocal", "Backing vocal", "Speech",
            "Guitar", "Acoustic guitar", "Electric guitar", "Keys", "Piano", "Hat", "Percussion",
            "Playback", "Ambient mic", "Other instrument", "Unknown",
        ];
        if !allowed.contains(&p.role.as_str()) {
            return Err(format!("Unknown role '{}'; expected one of {allowed:?}", p.role));
        }
        let mut p = p;
        p.updated_ms = now_ms();
        let pipe = self.pipeline.lock().unwrap();
        pipe.store.upsert_channel_profile(&p).map_err(|e| e.to_string())?;
        drop(pipe);
        self.log("info", "profile", format!("Channel {} profile \"{}\" saved (role {}).", p.channel, p.name, p.role));
        Ok(self.snapshot())
    }

    pub fn delete_channel_profile(&mut self, channel: u8) -> Result<Value, String> {
        let pipe = self.pipeline.lock().unwrap();
        pipe.store.delete_channel_profile(channel).map_err(|e| e.to_string())?;
        drop(pipe);
        self.log("info", "profile", format!("Channel {channel} profile deleted."));
        Ok(self.snapshot())
    }

    pub fn save_scene(&mut self, name: &str) -> Result<Value, String> {
        let name = name.trim();
        if name.is_empty() || name == "baseline" {
            return Err("Scene name is required and cannot be 'baseline'.".into());
        }
        let data = serde_json::to_value(&self.mirror).map_err(|e| e.to_string())?;
        let (id, now) = {
            let pipe = self.pipeline.lock().unwrap();
            let id = pipe.store.save_snapshot(name, now_ms(), &data).map_err(|e| e.to_string())?;
            (id, now_ms())
        };
        let _ = now;
        self.log("info", "scene", format!("Scene snapshot \"{name}\" saved (#{id})."));
        Ok(self.snapshot())
    }

    pub fn delete_scene(&mut self, id: i64) -> Result<Value, String> {
        let pipe = self.pipeline.lock().unwrap();
        pipe.store.delete_snapshot(id).map_err(|e| e.to_string())?;
        drop(pipe);
        self.log("info", "scene", format!("Scene snapshot #{id} deleted."));
        Ok(self.snapshot())
    }

    /// Push a saved snapshot back to the console. Only the typed, safety-checked
    /// parameter surface is restored (faders, master, HPF, EQ gain/freq/Q,
    /// compressor threshold/ratio, active bus sends); everything else in the
    /// snapshot is shown for reference only. Every written value passes the
    /// safety range check and is journaled as an operator restore.
    pub fn restore_scene(&mut self, id: i64) -> Result<Value, String> {
        self.require_link()?;
        let saved: ConsoleState = {
            let pipe = self.pipeline.lock().unwrap();
            let data = pipe.store.snapshot_by_id(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("Snapshot #{id} not found."))?;
            serde_json::from_value(data).map_err(|e| format!("Snapshot #{id} is not a console state: {e}"))?
        };
        let mut applied = 0usize;
        let mut denied = 0usize;
        let mut unchanged = 0usize;
        let mut diffs: Vec<(Param, f32)> = Vec::new();
        for (i, ch) in self.mirror.channels.iter().enumerate() {
            let channel = (i + 1) as u8;
            let Some(sc) = saved.channels.get(i) else { continue };
            let mut push = |p: Param, from: f32, to: f32| {
                if (to - from).abs() > 0.005 {
                    diffs.push((p, to));
                } else {
                    unchanged += 1;
                }
            };
            push(Param::FaderDb { channel }, ch.db, sc.db);
            push(Param::HpfHz { channel }, ch.hpf_hz, sc.hpf_hz);
            for b in 0..4u8 {
                if let (Some(a), Some(s)) = (ch.eq.get(b as usize), sc.eq.get(b as usize)) {
                    push(Param::EqGain { channel, band: b }, a.gain, s.gain);
                    push(Param::EqFreq { channel, band: b }, a.freq, s.freq);
                    push(Param::EqQ { channel, band: b }, a.q, s.q);
                }
            }
            push(Param::CompThreshold { channel }, ch.dyn_state.thr_db, sc.dyn_state.thr_db);
            push(Param::CompRatio { channel }, ch.dyn_state.ratio, sc.dyn_state.ratio);
            for (b, send) in ch.sends.iter().enumerate() {
                if let Some(ss) = sc.sends.get(b) {
                    if send.on && ss.on {
                        let f = |lvl: f32| {
                            let db = x32::fader::fader_to_db(lvl);
                            if db.is_finite() { db } else { -90.0 }
                        };
                        push(Param::SendDb { channel, bus: b as u8 }, f(send.level), f(ss.level));
                    }
                }
            }
        }
        {
            if (saved.main.st_db - self.mirror.main.st_db).abs() > 0.005 {
                diffs.push((Param::MasterDb, saved.main.st_db));
            } else {
                unchanged += 1;
            }
            for (b, bus) in self.mirror.buses.iter().enumerate() {
                if let Some(sb) = saved.buses.get(b) {
                    if (sb.db - bus.db).abs() > 0.005 {
                        diffs.push((Param::BusFaderDb { bus: b as u8 }, sb.db));
                    }
                }
            }
        }
        let mut written: Vec<(String, OscValue)> = Vec::new();
        let mut logged: Vec<Adjustment> = Vec::new();
        for (param, to) in diffs {
            let from = {
                let pipe = self.pipeline.lock().unwrap();
                let raw = current_param_value(&self.mirror, &param);
                if raw.is_finite() { raw } else { pipe.safety.range(&param).0 }
            };
            if from == to {
                unchanged += 1;
                continue;
            }
            let adj = Adjustment {
                param,
                from,
                to,
                reason: format!("Restore saved scene #{id}"),
                expected_effect: "Operator scene restore".into(),
                confidence: 1.0,
                risk: Risk::Low,
            };
            let allowed = {
                let pipe = self.pipeline.lock().unwrap();
                pipe.safety.check_operator(&adj).is_ok()
            };
            if !allowed {
                denied += 1;
                continue;
            }
            let msgs = engine::param_messages(&adj.param, adj.to);
            if msgs.is_empty() {
                denied += 1;
                continue;
            }
            for (addr, val) in msgs {
                let m = Message::with(addr.clone(), vec![val.clone()]);
                x32::params::apply_osc(&mut self.mirror, &m);
                written.push((addr, val));
            }
            logged.push(adj);
            applied += 1;
        }
        if !written.is_empty() {
            if let Some(tx) = &self.send_tx {
                tx.send(written).map_err(|_| "console link is closed".to_string())?;
            }
            self.last_write_ms = now_ms();
            let now = now_ms();
            let pipe = self.pipeline.lock().unwrap();
            for adj in &logged {
                pipe.store.log_adjustment(now, param_channel(&adj.param), "scene-restore", adj).ok();
            }
        }
        self.log(
            "info",
            "scene",
            format!("Restored scene #{id}: {applied} parameter(s) written, {unchanged} already matching, {denied} denied by safety checks."),
        );
        let mut snap = self.snapshot();
        if let Some(o) = snap.as_object_mut() {
            o.insert("restoreResult".into(), json!({"applied": applied, "unchanged": unchanged, "denied": denied}));
        }
        Ok(snap)
    }

    pub fn save_settings(&mut self, settings: Value) -> Result<Value, String> {
        {
            let pipe = self.pipeline.lock().unwrap();
            pipe.store.set_setting("settings", &settings, now_ms()).map_err(|e| e.to_string())?;
        }
        Ok(self.snapshot())
    }

    pub fn backup_to(&mut self, path: &str) -> Result<String, String> {
        if path.trim().is_empty() {
            return Err("Backup path is required".into());
        }
        let pipe = self.pipeline.lock().unwrap();
        pipe.store.backup_to(path).map_err(|e| e.to_string())?;
        drop(pipe);
        self.log("info", "settings", format!("Database backed up to {path}."));
        Ok(path.to_string())
    }

    // ---- Snapshot ---------------------------------------------------------

    pub fn snapshot(&mut self) -> Value {
        self.refresh_mirror();
        let now = now_ms();
        let (health, analyses, roles, stereo, adjustments, rule_stats, events, venues, settings, snapshots, profiles, pipe_denial) = {
            let pipe = self.store();
            let health: Option<MixHealth> = pipe.last_report.as_ref().map(|r| r.health.clone());
            let adjustments = pipe.store.adjustments(60).unwrap_or_default();
            let rule_stats = pipe.store.rule_stats().unwrap_or_default();
            let events = pipe.store.events(80).unwrap_or_default();
            let venues = pipe.store.venues().unwrap_or_default();
            let settings = pipe.store.setting("settings").ok().flatten().unwrap_or_else(|| json!({}));
            let snapshots = pipe.store.snapshots(50).unwrap_or_default();
            let profiles: Vec<ChannelProfile> = (1..=32u8).filter_map(|c| pipe.store.channel_profile(c).ok().flatten()).collect();
            (
                health,
                pipe.last_analyses().clone(),
                pipe.last_roles().clone(),
                pipe.last_stereo().cloned(),
                adjustments,
                rule_stats,
                events,
                venues,
                settings,
                snapshots,
                profiles,
                (),
            )
        };
        let _ = pipe_denial;

        let singer_profiles = self.singer_profiles().unwrap_or_else(|_| json!({ "profiles": [], "undos": [] }));
        let link_err = self.link_error.lock().unwrap().clone();
        let link_stats = self.link.as_ref().map(|l| l.stats());
        let capture_health = self.capture_health();
        let capture_active = self.capture.is_some();
        let receiving_audio = capture_active && capture_health.as_ref().map(|h| h.receiving).unwrap_or(false);

        let recommendations: Vec<RecommendationView> = {
            let pipe = self.store();
            self.recs
                .iter()
                .filter(|r| !r.handled)
                .map(|it| {
                    let (can_apply, apply_note) = match pipe.preview_allowed(&it.rec.adjustment, now) {
                        Ok(()) => (true, None),
                        Err(d) => (false, Some(d.to_string())),
                    };
                    RecommendationView {
                        id: it.id.clone(),
                        rule: it.rec.rule.clone(),
                        title: it.rec.title.clone(),
                        explanation: it.rec.explanation.clone(),
                        param_label: it.rec.adjustment.param.label(),
                        param: it.rec.adjustment.param,
                        channel: param_channel(&it.rec.adjustment.param),
                        adjustment: it.rec.adjustment.clone(),
                        can_apply,
                        apply_note,
                    }
                })
                .collect()
        };

        let channels: Vec<Value> = self
            .mirror
            .channels
            .iter()
            .enumerate()
            .map(|(i, ch)| {
                let ch_no = (i + 1) as u8;
                let analysis = analyses.get(&ch_no);
                let role = roles.get(&ch_no).copied();
                let (auto_role, role_conf, role_basis) = match analysis {
                    Some(a) => {
                        let c = brain::classify(a);
                        (Some(c.role), Some(c.confidence), Some(c.basis))
                    }
                    None => (None, None, None),
                };
                let resolved_role = role.or(auto_role).unwrap_or(Role::Unknown);
                json!({
                    "state": ch,
                    "analysis": analysis,
                    "role": role_name(resolved_role),
                    "roleLabel": role_label(resolved_role),
                    "roleOverride": role.is_some() && analysis.is_some(),
                    "roleConfidence": role_conf,
                    "roleBasis": role_basis,
                })
            })
            .collect();

        let capture_json = json!({
            "active": capture_active,
            "health": capture_health,
            "receiving": capture_health.as_ref().map(|h| h.receiving).unwrap_or(false),
            "sampleRate": self.capture_sr,
            "pendingAudio": self.pending_audio,
        });

        let stale = events.iter().filter(|e| e.level == "warn" || e.level == "error").count();

        json!({
            "tsMs": now,
            "mode": self.mode,
            "modeLabel": self.mode.label(),
            "sim": self.sim,
            "console": {
                "state": &self.mirror,
                "channels": channels,
                "scene": self.mirror.scene,
                "sceneName": self.mirror.scene_name,
                "info": self.mirror.info,
                "updatedMs": self.mirror.updated_ms,
            },
            "link": {
                "connected": self.is_linked(),
                "host": self.link_host,
                "port": self.link_port,
                "sim": self.sim,
                "stats": link_stats,
                "error": link_err,
            },
            "capture": capture_json,
            "autonomyHalted": self.autonomy_halted,
            // Health may be derived from network meters when no capture device is
            // configured. The per-channel `levelSource` tells the UI which feed
            // produced each analysis; never suppress meter-derived health just
            // because PCM capture is absent.
            "health": if receiving_audio
                || analyses.values().any(|a| a.level_source == "osc-meter")
            {
                health
            } else {
                None
            },
            "stereo": stereo,
            "recommendations": recommendations,
            "dropped": self.dropped.iter().map(|(r, why)| json!({"rule": r, "reason": why})).collect::<Vec<_>>(),
            "plan": self.plan,
            "reasoning": self.reasoning,
            "room": {
                "view": self.room_view,
                "config": self.room_config,
                "measurement": self.room_measurement,
                "venues": venues,
            },
            "soundcheck": self.soundcheck_steps(),
            "profiles": profiles,
            "singerProfiles": singer_profiles,
            "activity": self.activity,
            "history": {
                "adjustments": adjustments,
                "ruleStats": rule_stats,
                "events": events,
                "warnCount": stale,
            },
            "scenes": {
                "consoleScene": self.mirror.scene,
                "consoleSceneName": self.mirror.scene_name,
                "saved": snapshots,
            },
            "settings": {
                "stored": settings,
                "dbPath": self.db_path,
                "cycleCount": self.cycle_count,
                "lastCycleMs": self.last_cycle_ms,
            },
            "droppedNote": if self.dropped.is_empty() { Value::Null } else { json!("dropped proposals") },
        })
    }
}

fn role_name(r: Role) -> &'static str {
    match r {
        Role::Kick => "kick",
        Role::Snare => "snare",
        Role::Toms => "toms",
        Role::Overhead => "overhead",
        Role::Bass => "bass",
        Role::Vocal => "vocal",
        Role::BackingVocal => "backingVocal",
        Role::Speech => "speech",
        Role::Guitar => "guitar",
        Role::AcousticGuitar => "acousticGuitar",
        Role::ElectricGuitar => "electricGuitar",
        Role::Keys => "keys",
        Role::Piano => "piano",
        Role::Hat => "hat",
        Role::Percussion => "percussion",
        Role::Playback => "playback",
        Role::Ambient => "ambient",
        Role::OtherInstrument => "otherInstrument",
        Role::Unknown => "unknown",
    }
}

/// Human-readable label for a role, independent of the wire token used for
/// the `set_role` command and the snapshot `role` field.
fn role_label(r: Role) -> &'static str {
    r.label()
}

fn rec_key(r: &Recommendation) -> String {
    format!("{}:{}", r.rule, serde_json::to_string(&r.adjustment.param).unwrap_or_default())
}



pub fn param_channel(p: &Param) -> Option<u8> {
    match p {
        Param::FaderDb { channel }
        | Param::HpfHz { channel }
        | Param::EqGain { channel, .. }
        | Param::EqFreq { channel, .. }
        | Param::EqQ { channel, .. }
        | Param::CompThreshold { channel }
        | Param::CompRatio { channel }
        | Param::GateThreshold { channel }
        | Param::GateRange { channel }
        | Param::DynGain { channel }
        | Param::SendDb { channel, .. } => Some(*channel),
        Param::MasterDb | Param::BusFaderDb { .. } | Param::FxReturnDb { .. } => None,
    }
}

/// Read the current value of a typed parameter from the console model.
pub fn current_param_value(state: &ConsoleState, p: &Param) -> f32 {
    match *p {
        Param::MasterDb => state.main.st_db,
        Param::BusFaderDb { bus } => state.buses.get(bus as usize).map(|b| b.db).unwrap_or(0.0),
        Param::FxReturnDb { fx } => state
            .fx_returns
            .get(fx as usize)
            .map(|f| x32::fader::fader_to_db(f.fader))
            .unwrap_or(-89.5),
        Param::SendDb { channel, bus } => state
            .channels
            .get(channel.saturating_sub(1) as usize)
            .and_then(|c| c.sends.get(bus as usize))
            .map(|s| x32::fader::fader_to_db(s.level))
            .unwrap_or(-89.5),
        _ => {
            let ch = match *p {
                Param::FaderDb { channel } | Param::HpfHz { channel } | Param::EqGain { channel, .. } | Param::EqFreq { channel, .. } | Param::EqQ { channel, .. } | Param::CompThreshold { channel } | Param::CompRatio { channel } | Param::GateThreshold { channel } | Param::GateRange { channel } | Param::DynGain { channel } => {
                    state.channels.get(channel.saturating_sub(1) as usize)
                }
                _ => None,
            };
            let Some(ch) = ch else { return 0.0 };
            match *p {
                Param::FaderDb { .. } => ch.db,
                Param::HpfHz { .. } => ch.hpf_hz,
                Param::EqGain { band, .. } => ch.eq.get(band as usize).map(|b| b.gain).unwrap_or(0.0),
                Param::EqFreq { band, .. } => ch.eq.get(band as usize).map(|b| b.freq).unwrap_or(0.0),
                Param::EqQ { band, .. } => ch.eq.get(band as usize).map(|b| b.q).unwrap_or(1.0),
                Param::CompThreshold { .. } => ch.dyn_state.thr_db,
                Param::CompRatio { .. } => ch.dyn_state.ratio,
                Param::GateThreshold { .. } => ch.gate.thr_db,
                Param::GateRange { .. } => ch.gate.range_db,
                Param::DynGain { .. } => ch.dyn_state.gain_db,
                _ => 0.0,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::PI;
    use std::time::Duration;

    fn feed_clipping(e: &Engine) {
        let pipe = e.pipeline.clone();
        let mut p = pipe.lock().unwrap();
        let sr = 48_000.0f32;
        let mut phase = 0.0f32;
        for _ in 0..220 {
            let block: Vec<f32> = (0..1024)
                .map(|_| {
                    phase += 2.0 * PI * 440.0 / sr;
                    1.15 * phase.sin()
                })
                .collect();
            p.push_audio(1, &block, sr);
        }
    }

    fn feed_clean(e: &Engine) {
        let pipe = e.pipeline.clone();
        let mut p = pipe.lock().unwrap();
        let sr = 48_000.0f32;
        let mut phase = 0.0f32;
        for _ in 0..220 {
            let block: Vec<f32> = (0..1024)
                .map(|_| {
                    phase += 2.0 * PI * 440.0 / sr;
                    0.25 * phase.sin()
                })
                .collect();
            p.push_audio(1, &block, sr);
        }
    }

    async fn connected_engine() -> (Engine, x32::sim::SimHandle) {
        let sim = x32::sim::spawn(0).await.unwrap();
        let link_state = Arc::new(tokio::sync::RwLock::new(ConsoleState::default()));
        let link = X32Link::connect("127.0.0.1", sim.addr.port(), true, link_state.clone()).await.unwrap();
        let synced = link.sync_state(64, Duration::from_millis(500)).await;
        let mut e = Engine::new(None);
        e.install_link(Arc::new(link), link_state, "127.0.0.1".into(), sim.addr.port(), true, synced);
        (e, sim)
    }

    #[tokio::test]
    async fn no_capture_health_is_network_meter_sourced_only() {
        let (mut e, _sim) = connected_engine().await;
        let snap = e.snapshot();
        assert_eq!(snap["capture"]["active"], false);
        assert!(snap["health"].is_null());
        for ch in snap["console"]["channels"].as_array().unwrap() {
            assert!(ch["analysis"].is_null(), "analysis must be null before a cycle");
            assert!(ch["role"].is_string());
        }
        // Let the /meters/1 subscription deliver a frame before cycling.
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        e.cycle().unwrap();
        let snap2 = e.snapshot();
        assert!(!snap2["health"].is_null(), "meter-only level health should be exposed");
        let mut sourced = 0;
        for ch in snap2["console"]["channels"].as_array().unwrap() {
            if let Some(a) = ch["analysis"].as_object() {
                assert_eq!(
                    a.get("levelSource").and_then(|v| v.as_str()),
                    Some("osc-meter"),
                    "no capture means every analysis must come from the console meter"
                );
                sourced += 1;
            }
        }
        assert!(sourced > 0, "simulator meters should have produced analyses");
        assert_eq!(snap2["link"]["connected"], true);
        assert_eq!(snap2["sim"], true);
    }

    #[tokio::test]
    async fn simulator_cycle_apply_journal_and_undo() {
        let (mut e, _sim) = connected_engine().await;
        feed_clipping(&e);
        e.cycle().unwrap();
        let recs = e.snapshot()["recommendations"].as_array().unwrap().clone();
        let clipping = recs
            .iter()
            .find(|r| r["rule"] == "clipping")
            .expect("clipping proposal for the clipping channel");
        assert_eq!(clipping["channel"], 1);
        let id = clipping["id"].as_str().unwrap().to_string();
        let before = e.mirror.channels[0].db;
        let snap = e.apply_recommendation(&id).unwrap();
        let after = snap["console"]["state"]["channels"][0]["db"].as_f64().unwrap() as f32;
        assert!(after < before, "fader must move down: {before} -> {after}");
        let adj = &snap["history"]["adjustments"][0];
        assert_eq!(adj["rule"], "clipping");
        assert_eq!(adj["adjustment"]["param"]["kind"], "faderDb");
        assert_eq!(adj["reverted"], false);
        assert!(snap["recommendations"].as_array().unwrap().iter().all(|r| r["id"] != id));
        // undo restores the previous fader position
        let undone = e.undo_last().unwrap();
        let restored = undone["console"]["state"]["channels"][0]["db"].as_f64().unwrap() as f32;
        assert!((restored - before).abs() < 0.01, "undo must restore {before}, got {restored}");
        assert!(e.undo_last().is_err(), "second undo has nothing to revert");
    }

    #[tokio::test]
    async fn rejected_proposal_stays_suppressed_until_cleared() {
        let (mut e, _sim) = connected_engine().await;
        feed_clipping(&e);
        e.cycle().unwrap();
        let id = e.snapshot()["recommendations"].as_array().unwrap().iter()
            .find(|r| r["rule"] == "clipping").unwrap()["id"].as_str().unwrap().to_string();
        e.reject_recommendation(&id).unwrap();
        assert!(e.snapshot()["recommendations"].as_array().unwrap().iter().all(|r| r["rule"] != "clipping"));
        e.cycle().unwrap();
        assert!(e.snapshot()["recommendations"].as_array().unwrap().iter().all(|r| r["rule"] != "clipping"), "suppressed after next cycle");
        e.clear_rejections();
        e.cycle().unwrap();
        assert!(e.snapshot()["recommendations"].as_array().unwrap().iter().any(|r| r["rule"] == "clipping"), "returns after clearing rejections");
    }

    #[tokio::test]
    async fn manual_param_change_and_scene_restore() {
        let (mut e, _sim) = connected_engine().await;
        let snap = e.apply_param(Param::FaderDb { channel: 2 }, -6.0).unwrap();
        assert!((snap["console"]["state"]["channels"][1]["db"].as_f64().unwrap() + 6.0).abs() < 0.01);
        let row = &snap["history"]["adjustments"][0];
        assert_eq!(row["rule"], "operator-manual");
        // out-of-range manual values are refused by the safety range check
        assert!(e.apply_param(Param::FaderDb { channel: 2 }, 40.0).is_err());
        // save a scene at -6 dB, move the fader, restore => back to -6 dB
        e.save_scene("test scene").unwrap();
        let id = e.snapshot()["scenes"]["saved"][0]["id"].as_i64().unwrap();
        e.apply_param(Param::FaderDb { channel: 2 }, -20.0).unwrap();
        let restored = e.restore_scene(id).unwrap();
        assert_eq!(restored["restoreResult"]["denied"], 0);
        assert!(restored["restoreResult"]["applied"].as_u64().unwrap() >= 1);
        assert!((e.mirror.channels[1].db + 6.0).abs() < 0.01);
        // channel name + mute go through their dedicated whitelisted commands
        e.set_channel_name(2, "Kick".into()).unwrap();
        e.set_channel_mute(2, true).unwrap();
        assert_eq!(e.mirror.channels[1].name, "Kick");
        assert!(e.mirror.channels[1].muted);
    }

    #[tokio::test]
    async fn room_diagnosis_venue_roundtrip_and_snapshot() {
        let (mut e, _sim) = connected_engine().await;
        let cfg: RoomConfig = serde_json::from_value(json!({
            "name": "Test sanctuary",
            "dimensions": {"lengthM": 22, "widthM": 12, "heightM": 5},
            "audienceCapacity": 250,
            "materials": {"floor": 0.15, "walls": 0.10, "ceiling": 0.30, "audience": 0.45},
            "speakers": [
                {"name": "Main L", "xM": 2, "yM": 2, "zM": 3.2, "aimDeg": 12, "coverageAngleDeg": 90},
                {"name": "Main R", "xM": 20, "yM": 2, "zM": 3.2, "aimDeg": -12, "coverageAngleDeg": 90}
            ],
            "subwoofers": [{"name": "Sub", "xM": 11, "yM": 2, "zM": 0.4, "maxSpl1m": 128}],
            "measurementMic": {"xM": 11, "yM": 18, "zM": 1.4},
            "programme": "music"
        })).unwrap();
        let snap = e.room_set(cfg.clone(), None, Vec::new(), true).unwrap();
        assert!(snap["room"]["view"]["diagnosis"]["sabineRt60S"].as_f64().unwrap() > 0.0);
        assert!(snap["room"]["view"]["modeCount"].as_u64().unwrap() > 0);
        assert!(snap["room"]["view"]["modes"].is_array());
        e.save_venue("Test sanctuary", "Main room").unwrap();
        let snap = e.snapshot();
        assert_eq!(snap["room"]["venues"].as_array().unwrap().len(), 1);
        // change the draft in memory then load the saved venue back
        let mut other = cfg.clone();
        other.dimensions.length_m = 40.0;
        e.room_set(other, None, Vec::new(), false);
        let loaded = e.load_venue("Test sanctuary").unwrap();
        assert!((loaded["room"]["config"]["dimensions"]["lengthM"].as_f64().unwrap() - 22.0).abs() < 0.01);
        assert!(loaded["room"]["view"]["diagnosis"]["volumeM3"].as_f64().unwrap() > 0.0);
        e.delete_venue("Test sanctuary").unwrap();
        assert_eq!(e.snapshot()["room"]["venues"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn reasoning_config_validation_and_local_plan() {
        let (mut e, _sim) = connected_engine().await;
        let mut cfg = e.reasoning_config();
        cfg.endpoint = "ftp://example".into();
        assert!(e.set_reasoning_config(cfg).is_err());
        let mut cfg = e.reasoning_config();
        cfg.enabled = true;
        cfg.endpoint = "http://localhost:11434/v1/chat/completions".into();
        cfg.model = "test-model".into();
        cfg.api_key_env = "BAD KEY".into();
        assert!(e.set_reasoning_config(cfg).is_err());
        let mut cfg = e.reasoning_config();
        cfg.enabled = true;
        cfg.endpoint = "http://localhost:11434/v1/chat/completions".into();
        cfg.model = "test-model".into();
        cfg.api_key_env = "MIXMASTER_TEST_KEY".into();
        let snap = e.set_reasoning_config(cfg).unwrap();
        assert_eq!(snap["reasoning"]["enabled"], true);
        let snap = e.local_plan();
        assert_eq!(snap["plan"]["source"], "deterministic");
        assert!(snap["plan"]["brief"].is_object());
    }

    #[tokio::test]
    async fn channel_profile_save_validation() {
        let (mut e, _sim) = connected_engine().await;
        let bad = ChannelProfile { channel: 1, name: "X".into(), role: "Trombone".into(), processing: json!({}), locked: false, updated_ms: 0 };
        assert!(e.save_channel_profile(bad).is_err());
        let good = ChannelProfile { channel: 1, name: "Lead vocal".into(), role: "Vocal".into(), processing: json!({"hpfHz": 110}), locked: true, updated_ms: 0 };
        let snap = e.save_channel_profile(good).unwrap();
        let profiles = snap["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0]["role"], "Vocal");
        assert_eq!(profiles[0]["locked"], true);
        e.delete_channel_profile(1).unwrap();
        assert_eq!(e.snapshot()["profiles"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn autonomous_mode_is_halted_without_a_console_link() {
        // No link installed: in a mode that may apply changes unattended the
        // block is active and the cycle degrades to Monitor Only; in a
        // non-applying mode there is nothing to block.
        let mut e = Engine::new(None);
        e.mode = Mode::Autonomous;
        assert_eq!(e.autonomy_block(false, false), Some("console connection lost"));
        e.mode = Mode::MonitorOnly;
        assert_eq!(e.autonomy_block(false, false), None);
        e.mode = Mode::Assisted;
        assert_eq!(e.autonomy_block(false, false), None);
    }

    #[tokio::test]
    async fn cycle_halts_autonomous_apply_when_link_is_missing() {
        let mut e = Engine::new(None);
        e.mode = Mode::Autonomous;
        // No link and no capture: the block is set and the cycle must not apply.
        e.cycle().ok(); // refresh_mirror + decide run with MonitorOnly effective mode
        let snap = e.snapshot();
        assert_eq!(snap["autonomyHalted"], "console connection lost");
    }
}

#[cfg(test)]
mod fixture_tests {
    use super::*;
    use std::f32::consts::PI;
    use std::time::Duration;

    fn signal(freq: f32, amp: f32, secs: f32) -> Vec<f32> {
        let sr = 48_000.0f32;
        (0..(sr * secs) as usize)
            .map(|i| amp * (2.0 * PI * freq * i as f32 / sr).sin())
            .collect()
    }

    /// Exports a snapshot produced by the real backend (simulator console + test
    /// audio pushed through the DSP pipeline) for browser-based UI QA. Only runs
    /// when MIXMASTER_WRITE_FIXTURE names the output file.
    #[tokio::test]
    async fn export_ui_fixture() {
        let Ok(path) = std::env::var("MIXMASTER_WRITE_FIXTURE") else { return };
        let sim = x32::sim::spawn(0).await.unwrap();
        let link_state = Arc::new(tokio::sync::RwLock::new(ConsoleState::default()));
        let link = X32Link::connect("127.0.0.1", sim.addr.port(), true, link_state.clone()).await.unwrap();
        let synced = link.sync_state(64, Duration::from_millis(500)).await;
        let mut e = Engine::new(None);
        e.install_link(Arc::new(link), link_state, "127.0.0.1".into(), sim.addr.port(), true, synced);
        let names = [(1u8, "Lead Vocal", Role::Vocal), (2, "Bass DI", Role::Bass), (3, "Kick In", Role::Kick), (4, "Guitar L", Role::Guitar), (5, "Keys", Role::Keys), (7, "Playback", Role::Playback)];
        for (ch, name, role) in names {
            e.set_channel_name(ch, name.to_string()).unwrap();
            e.set_role(ch, role);
        }
        {
            let pipe = e.pipeline.clone();
            let mut p = pipe.lock().unwrap();
            let feed: [(u8, Vec<f32>); 6] = [
                (1, signal(440.0, 0.30, 4.5)),
                (2, signal(80.0, 1.15, 4.5)),
                (3, signal(60.0, 0.40, 4.5)),
                (4, signal(196.0, 0.20, 4.5)),
                (5, signal(523.25, 0.15, 4.5)),
                (7, signal(1000.0, 0.08, 4.5)),
            ];
            for (ch, samples) in feed {
                for block in samples.chunks(1024) {
                    p.push_audio(ch, block, 48_000.0);
                }
            }
            let l = signal(100.0, 0.25, 4.5);
            let r = signal(100.0, 0.22, 4.5);
            for (bl, br) in l.chunks(1024).zip(r.chunks(1024)) {
                p.push_stereo(bl, br);
            }
        }
        let cfg: RoomConfig = serde_json::from_value(json!({
            "name": "Beverly UMC sanctuary",
            "dimensions": {"lengthM": 22, "widthM": 12, "heightM": 5},
            "audienceCapacity": 250,
            "materials": {"floor": 0.15, "walls": 0.10, "ceiling": 0.30, "audience": 0.45},
            "speakers": [
                {"name": "Main L", "xM": 2, "yM": 2, "zM": 3.2, "aimDeg": 12, "coverageAngleDeg": 90},
                {"name": "Main R", "xM": 20, "yM": 2, "zM": 3.2, "aimDeg": -12, "coverageAngleDeg": 90}
            ],
            "subwoofers": [{"name": "Sub", "xM": 11, "yM": 2, "zM": 0.4, "maxSpl1m": 128}],
            "measurementMic": {"xM": 11, "yM": 18, "zM": 1.4},
            "programme": "music"
        })).unwrap();
        e.room_set(cfg, None, Vec::new(), true);
        e.save_venue("Beverly UMC sanctuary", "Preview fixture venue").unwrap();
        for _ in 0..9 {
            e.cycle().unwrap();
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
        e.local_plan();
        let mut snap = e.snapshot();
        let health = e.pipeline.lock().unwrap().last_report.as_ref().map(|r| r.health.clone());
        if let Ok(hv) = serde_json::to_value(health) {
            snap["health"] = hv;
        } else {
            snap["health"] = json!({"overall": 0.0, "categories": []});
        }
        let now = now_ms();
        snap["capture"] = json!({
            "active": true,
            "receiving": true,
            "sampleRate": 48000.0,
            "pendingAudio": false,
            "health": {
                "blocks": 211, "droppedBlocks": 0, "frames": 216064,
                "lastCallbackMs": now, "receiving": true, "streamError": false,
                "deviceName": "X32-USB (UI preview fixture)", "sampleRate": 48000,
                "deviceChannels": 32, "mappedChannels": 18
            }
        });
        if let Some(parent) = std::path::Path::new(&path).parent() {
            std::fs::create_dir_all(parent).ok();
        }
        std::fs::write(&path, serde_json::to_string_pretty(&snap).unwrap()).unwrap();
        eprintln!("wrote UI fixture to {path}");
    }
}
