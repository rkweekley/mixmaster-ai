//! MixMaster AI — Tauri application shell.
//!
//! Commands are thin: they lock the [`Engine`], call one backend operation and
//! return the fresh UI snapshot. All audio/DSP/mixing logic lives in the backend
//! crates (`dsp`, `brain`, `engine`, `pipeline`, `room`, `reasoning`, `store`,
//! `capture`, `x32`).

pub mod core;

use crate::core::{Engine, ActivityItem};
use brain::{Param, Role};
use reasoning::{evaluate_mix, HttpClient, ReasoningConfig};
use room::{parse_frequency_response_text, parse_rt60_text, ChannelEqMove, MeasurementResults, RoomConfig};
use serde::Serialize;
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use store::ChannelProfile;
use tauri::State;
use x32::model::ConsoleState;
use x32::X32Link;

pub struct AppState {
    pub engine: Arc<Mutex<Engine>>,
}

fn quick_log(engine: &Arc<Mutex<Engine>>, level: &str, category: &str, msg: impl Into<String>) {
    if let Ok(mut e) = engine.lock() {
        e.push_activity(ActivityItem { ts_ms: core::now_ms(), level: level.into(), category: category.into(), message: msg.into() });
    }
}

#[tauri::command]
fn snapshot(state: State<AppState>) -> Value {
    state.engine.lock().unwrap().snapshot()
}

#[tauri::command]
fn ping() -> &'static str {
    "mixmaster-ai"
}

#[tauri::command]
async fn connect(state: State<'_, AppState>, host: String, port: u16, sim: bool) -> Result<Value, String> {
    let engine = state.engine.clone();
    let host = host.trim().to_string();
    if host.is_empty() {
        return Err("Console address is required".into());
    }
    let link_state = Arc::new(tokio::sync::RwLock::new(ConsoleState::default()));
    let link = match X32Link::connect(&host, port, sim, link_state.clone()).await {
        Ok(l) => l,
        Err(e) => {
            let msg = format!("Could not connect to {}:{port}: {e}", host);
            quick_log(&engine, "error", "link", msg.clone());
            return Err(msg);
        }
    };
    let synced = link.sync_state(64, Duration::from_millis(700)).await;
    let link = Arc::new(link);
    let mut e = engine.lock().unwrap();
    e.install_link(link, link_state, host, port, sim, synced);
    Ok(e.snapshot())
}

#[tauri::command]
fn disconnect(state: State<AppState>) -> Value {
    let mut e = state.engine.lock().unwrap();
    e.disconnect();
    e.snapshot()
}

#[tauri::command]
fn start_capture(
    state: State<AppState>,
    device: Option<String>,
    channels: Option<u16>,
    main_lr: Option<[usize; 2]>,
) -> Result<Value, String> {
    let mut e = state.engine.lock().unwrap();
    e.start_capture(device, channels.unwrap_or(16), main_lr.map(|p| (p[0], p[1])))?;
    Ok(e.snapshot())
}

#[tauri::command]
fn stop_capture(state: State<AppState>) -> Value {
    let mut e = state.engine.lock().unwrap();
    e.stop_capture();
    e.snapshot()
}

#[tauri::command]
fn cycle_now(state: State<AppState>) -> Result<Value, String> {
    let mut e = state.engine.lock().unwrap();
    if !e.is_linked() {
        return Err("Not connected to a console.".into());
    }
    e.cycle()?;
    Ok(e.snapshot())
}

#[tauri::command]
fn set_mode(state: State<AppState>, mode: engine::Mode) -> Value {
    state.engine.lock().unwrap().set_mode(mode)
}

#[tauri::command]
fn apply_recommendation(state: State<AppState>, id: String) -> Result<Value, String> {
    state.engine.lock().unwrap().apply_recommendation(&id)
}

#[tauri::command]
fn reject_recommendation(state: State<AppState>, id: String) -> Result<Value, String> {
    state.engine.lock().unwrap().reject_recommendation(&id)
}

#[tauri::command]
fn clear_rejections(state: State<AppState>) -> Value {
    state.engine.lock().unwrap().clear_rejections()
}

#[tauri::command]
fn undo_last(state: State<AppState>) -> Result<Value, String> {
    state.engine.lock().unwrap().undo_last()
}

#[tauri::command]
fn apply_param(state: State<AppState>, param: Param, value: f32) -> Result<Value, String> {
    state.engine.lock().unwrap().apply_param(param, value)
}

#[tauri::command]
fn set_channel_mute(state: State<AppState>, channel: u8, muted: bool) -> Result<Value, String> {
    state.engine.lock().unwrap().set_channel_mute(channel, muted)
}

#[tauri::command]
fn set_channel_name(state: State<AppState>, channel: u8, name: String) -> Result<Value, String> {
    state.engine.lock().unwrap().set_channel_name(channel, name)
}

#[tauri::command]
fn set_role(state: State<AppState>, channel: u8, role: Role) -> Value {
    state.engine.lock().unwrap().set_role(channel, role)
}

#[tauri::command]
fn reasoning_local_plan(state: State<AppState>) -> Value {
    state.engine.lock().unwrap().local_plan()
}

#[tauri::command]
async fn run_reasoning(state: State<'_, AppState>) -> Result<Value, String> {
    let engine = state.engine.clone();
    let (ctx, cfg) = {
        let e = engine.lock().unwrap();
        (e.mix_context(), e.reasoning_config())
    };
    if !cfg.enabled {
        let mut e = engine.lock().unwrap();
        return Ok(e.local_plan());
    }
    let plan = tauri::async_runtime::spawn_blocking(move || evaluate_mix(&ctx, &cfg, Some(&HttpClient)))
        .await
        .map_err(|e| e.to_string())?;
    let mut e = engine.lock().unwrap();
    Ok(e.store_plan(plan))
}

#[tauri::command]
fn set_reasoning_config(state: State<AppState>, config: ReasoningConfig) -> Result<Value, String> {
    state.engine.lock().unwrap().set_reasoning_config(config)
}

#[tauri::command]
fn room_run(
    state: State<AppState>,
    config: RoomConfig,
    measurement: Option<MeasurementResults>,
    eq_moves: Option<Vec<ChannelEqMove>>,
) -> Result<Value, String> {
    state.engine.lock().unwrap().room_set(config, measurement, eq_moves.unwrap_or_default(), true)
}

#[tauri::command]
fn room_import_rt60(text: String) -> Result<Vec<f32>, String> {
    parse_rt60_text(&text).map_err(|e| e.to_string())
}

#[tauri::command]
fn room_import_response(text: String) -> Result<Vec<[f32; 2]>, String> {
    let pts = parse_frequency_response_text(&text).map_err(|e| e.to_string())?;
    Ok(pts.into_iter().map(|(f, db)| [f, db]).collect())
}

#[tauri::command]
fn save_venue(state: State<AppState>, name: String, notes: String) -> Result<Value, String> {
    state.engine.lock().unwrap().save_venue(&name, &notes)
}

#[tauri::command]
fn load_venue(state: State<AppState>, name: String) -> Result<Value, String> {
    state.engine.lock().unwrap().load_venue(&name)
}

#[tauri::command]
fn delete_venue(state: State<AppState>, name: String) -> Result<Value, String> {
    state.engine.lock().unwrap().delete_venue(&name)
}

#[tauri::command]
fn save_channel_profile(state: State<AppState>, profile: ChannelProfile) -> Result<Value, String> {
    state.engine.lock().unwrap().save_channel_profile(profile)
}

#[tauri::command]
fn delete_channel_profile(state: State<AppState>, channel: u8) -> Result<Value, String> {
    state.engine.lock().unwrap().delete_channel_profile(channel)
}

#[tauri::command]
fn singer_profiles(state: State<AppState>) -> Result<Value, String> {
    state.engine.lock().unwrap().singer_profiles()
}

#[tauri::command]
fn capture_singer_profile(
    state: State<AppState>,
    name: String,
    role: String,
    source_channel: u8,
    include_preamp: bool,
    include_mix: bool,
) -> Result<Value, String> {
    state.engine.lock().unwrap().capture_singer_profile(&name, &role, source_channel, include_preamp, include_mix)
}

#[tauri::command]
fn delete_singer_profile(state: State<AppState>, id: i64) -> Result<Value, String> {
    state.engine.lock().unwrap().delete_singer_profile(id)
}

#[tauri::command]
fn preview_singer_profile(
    state: State<AppState>,
    id: i64,
    target: u8,
    include_preamp: bool,
    include_mix: bool,
) -> Result<Value, String> {
    state.engine.lock().unwrap().singer_preview(id, target, include_preamp, include_mix)
}

async fn run_singer_job(
    engine: Arc<Mutex<core::Engine>>,
    job: core::SingerJob,
    confirmed: bool,
) -> Result<Value, String> {
    if !confirmed {
        return Err(format!(
            "Confirmation required before writing \"{}\" to channel {}.",
            job.profile_name, job.target
        ));
    }
    let Some(link) = job.link.clone() else {
        return Err("Not connected to a console.".into());
    };
    let mute_addr = format!("/ch/{:02}/mix/on", job.target);
    if let Err(e) = link.set_verified(&mute_addr, x32::osc::Value::Int(0), 0.0).await {
        let mut eng = engine.lock().unwrap();
        let _ = eng.singer_failed(&job, &format!("could not mute the target: {e}"));
        return Err(format!("Could not mute channel {} before applying: {e}", job.target));
    }
    for entry in &job.entries {
        let msgs = match engine::singer::messages(job.target, std::slice::from_ref(entry)) {
            Ok(m) => m,
            Err(e) => {
                let _ = link.send(&x32::osc::Message::with(&mute_addr, vec![x32::osc::Value::Int(0)])).await;
                engine.lock().unwrap().singer_failed(&job, &e)?;
                return Err(format!("{e}. Channel {} was left muted.", job.target));
            }
        };
        for (addr, value) in msgs {
            let tol = engine::singer::tolerance(&addr);
            if let Err(e) = link.set_verified(&addr, value, tol).await {
                let _ = link.send(&x32::osc::Message::with(&mute_addr, vec![x32::osc::Value::Int(0)])).await;
                let msg = format!("write or readback of {addr} failed: {e}");
                engine.lock().unwrap().singer_failed(&job, &msg)?;
                return Err(format!("Apply stopped: {msg}. Channel {} was left muted.", job.target));
            }
        }
    }
    let unmute = if job.include_mix {
        job.entries.iter().find(|e| e.key == "mix.on").and_then(|e| e.value.as_bool()).unwrap_or(true)
    } else {
        true
    };
    let final_mute_val = if unmute { 1 } else { 0 };
    if let Err(e) = link.set_verified(&mute_addr, x32::osc::Value::Int(final_mute_val), 0.0).await {
        let _ = link.send(&x32::osc::Message::with(&mute_addr, vec![x32::osc::Value::Int(0)])).await;
        let msg = format!("final mute-state readback failed: {e}");
        engine.lock().unwrap().singer_failed(&job, &msg)?;
        return Err(format!("Apply failed at unmute: {msg}. Channel {} was left muted.", job.target));
    }
    engine.lock().unwrap().singer_succeeded(&job, unmute)
}

#[tauri::command]
async fn apply_singer_profile(
    state: State<'_, AppState>,
    id: i64,
    target: u8,
    include_preamp: bool,
    include_mix: bool,
    confirmed: bool,
) -> Result<Value, String> {
    let engine = state.engine.clone();
    let job = { engine.lock().unwrap().singer_job(id, target, include_preamp, include_mix)? };
    run_singer_job(engine, job, confirmed).await
}

#[tauri::command]
async fn undo_singer_profile(
    state: State<'_, AppState>,
    target: u8,
    confirmed: bool,
) -> Result<Value, String> {
    let engine = state.engine.clone();
    let job = { engine.lock().unwrap().undo_job(target)? };
    run_singer_job(engine, job, confirmed).await
}

#[tauri::command]
fn save_scene(state: State<AppState>, name: String) -> Result<Value, String> {
    state.engine.lock().unwrap().save_scene(&name)
}

#[tauri::command]
fn delete_scene(state: State<AppState>, id: i64) -> Result<Value, String> {
    state.engine.lock().unwrap().delete_scene(id)
}

#[tauri::command]
fn restore_scene(state: State<AppState>, id: i64) -> Result<Value, String> {
    state.engine.lock().unwrap().restore_scene(id)
}

#[tauri::command]
fn save_settings(state: State<AppState>, settings: Value) -> Result<Value, String> {
    state.engine.lock().unwrap().save_settings(settings)
}

#[tauri::command]
fn backup_to(state: State<AppState>, path: String) -> Result<Value, String> {
    let mut e = state.engine.lock().unwrap();
    e.backup_to(&path)?;
    Ok(e.snapshot())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DeviceView {
    name: String,
    input_channels: usize,
    default_sample_rate: u32,
    default_sample_format: String,
    is_default: bool,
    looks_like_x32_usb: bool,
}

#[tauri::command]
fn list_capture_devices() -> Result<Vec<DeviceView>, String> {
    capture::list_input_devices()
        .map(|devs| {
            devs.into_iter()
                .map(|d| DeviceView {
                    name: d.name,
                    input_channels: d.input_channels,
                    default_sample_rate: d.default_sample_rate,
                    default_sample_format: d.default_sample_format,
                    is_default: d.is_default,
                    looks_like_x32_usb: d.looks_like_x32_usb,
                })
                .collect()
        })
        .map_err(|e| e.to_string())
}

pub fn run() {
    let db_path = data_dir().join("mixmaster.db");
    let _ = std::fs::create_dir_all(data_dir());
    let engine = Arc::new(Mutex::new(Engine::new(Some(db_path.to_string_lossy().as_ref()))));

    // Background observe→decide→apply→verify loop. One cycle per second while a
    // console link is up. Unlinked, it does nothing.
    let loop_engine = engine.clone();
    tauri::async_runtime::spawn(async move {
        let mut last_reconnect_ms: u64 = 0;
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            // Connection recovery: if a link was established and later dropped,
            // try to bring it back every 5 s until it succeeds or the operator
            // explicitly disconnects (which clears the link target).
            let target = {
                let e = loop_engine.lock().unwrap();
                if e.is_linked() { None } else { e.link_target() }
            };
            if let Some((host, port, sim)) = target {
                let now = core::now_ms();
                if now.saturating_sub(last_reconnect_ms) >= 5_000 {
                    last_reconnect_ms = now;
                    let link_state = Arc::new(tokio::sync::RwLock::new(ConsoleState::default()));
                    if let Ok(link) = X32Link::connect(&host, port, sim, link_state.clone()).await {
                        let synced = link.sync_state(32, Duration::from_millis(400)).await;
                        let link = Arc::new(link);
                        let mut e = loop_engine.lock().unwrap();
                        e.install_link(link, link_state, host.clone(), port, sim, synced);
                        e.push_activity(ActivityItem {
                            ts_ms: core::now_ms(),
                            level: "info".into(),
                            category: "link".into(),
                            message: format!("Automatic reconnect to {host}:{port} succeeded."),
                        });
                    }
                }
            }
            let eng = loop_engine.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                let mut e = eng.lock().unwrap();
                if e.is_linked() {
                    if let Err(err) = e.cycle() {
                        e.push_activity(ActivityItem {
                            ts_ms: core::now_ms(),
                            level: "error".into(),
                            category: "cycle".into(),
                            message: format!("Cycle error: {err}"),
                        });
                    }
                }
            })
            .await;
        }
    });

    let state = AppState { engine };

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            ping,
            snapshot,
            connect,
            disconnect,
            start_capture,
            stop_capture,
            cycle_now,
            set_mode,
            apply_recommendation,
            reject_recommendation,
            clear_rejections,
            undo_last,
            apply_param,
            set_channel_mute,
            set_channel_name,
            set_role,
            reasoning_local_plan,
            run_reasoning,
            set_reasoning_config,
            room_run,
            room_import_rt60,
            room_import_response,
            save_venue,
            load_venue,
            delete_venue,
            save_channel_profile,
            delete_channel_profile,
            singer_profiles,
            capture_singer_profile,
            delete_singer_profile,
            preview_singer_profile,
            apply_singer_profile,
            undo_singer_profile,
            save_scene,
            delete_scene,
            restore_scene,
            save_settings,
            backup_to,
            list_capture_devices
        ])
        .run(tauri::generate_context!())
        .expect("error while running MixMaster AI");
}

fn data_dir() -> std::path::PathBuf {
    if let Ok(p) = std::env::var("MIXMASTER_DATA_DIR") {
        return std::path::PathBuf::from(p);
    }
    if let Ok(p) = std::env::var("XDG_DATA_HOME") {
        if !p.is_empty() {
            return std::path::PathBuf::from(p).join("mixmaster-ai");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return std::path::PathBuf::from(home).join(".local/share/mixmaster-ai");
    }
    std::path::PathBuf::from(".mixmaster-ai")
}
