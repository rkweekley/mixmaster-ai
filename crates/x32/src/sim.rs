//! Deterministic X32 console simulator (UDP/OSC server).
//!
//! Speaks enough of the real protocol for the client, the DSP demo and the test suite:
//! read queries, writes (echoed back like the hardware), `/xinfo`, `/xremote` and scene
//! recall. It is **only** started when a caller explicitly asks for a simulated link.
//! Anything the UI shows from a simulated console is labelled "Simulated".

use crate::model::*;
use crate::osc::{decode_packet, encode, Message, Value};
use crate::params;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::net::UdpSocket;
use tokio::sync::RwLock;

#[derive(Clone)]
pub struct SimHandle {
    pub port: u16,
    pub addr: SocketAddr,
    pub state: Arc<RwLock<ConsoleState>>,
}

/// A realistic starting point for the demo console: a 12-input band plus playback.
pub fn demo_console_state() -> ConsoleState {
    let mut st = ConsoleState::default();
    st.info = Some(XInfo {
        address: "127.0.0.1".into(),
        name: "X32-SIM".into(),
        model: "X32".into(),
        version: "SIM 4.06".into(),
    });
    st.scene = 1;
    st.scene_name = "House Demo".into();
    let names = [
        "Lead Vocal", "Backing Vox 1", "Backing Vox 2", "Electric Guitar", "Acoustic Guitar", "Bass DI",
        "Kick In", "Snare Top", "Overhead L", "Overhead R", "Keys L", "Keys R", "Playback L", "Playback R",
        "Talkback", "Spare 16",
    ];
    for (i, name) in names.iter().enumerate() {
        let ch = &mut st.channels[i];
        ch.name = (*name).to_string();
        ch.color = (i % 8) as u8;
    }
    // A sensible starting fader mix for the demo.
    let gains_db: [f32; 16] = [-2.0, -8.0, -9.0, -10.0, -9.0, -6.0, -4.0, -5.0, -12.0, -12.0, -10.0, -10.0, -14.0, -14.0, -20.0, -12.0];
    for (i, db) in gains_db.iter().enumerate() {
        st.channels[i].set_db(*db);
    }
    // Some light processing so the FX view has content.
    st.channels[0].hpf_on = true;
    st.channels[0].hpf_hz = 110.0;
    st.channels[6].hpf_on = true;
    st.channels[6].hpf_hz = 35.0;
    st.channels[0].eq_on = true;
    st.channels[0].eq[2].gain = 1.5;
    st.channels[0].eq[2].freq = 3200.0;
    st.channels[0].gate.on = true;
    st.channels[0].dyn_state.on = true;
    st.channels[0].dyn_state.thr_db = -18.0;
    // Sends: vocal to FX1/FX2, everything relevant to the 2 monitor mixes.
    for (i, ch) in st.channels.iter_mut().enumerate() {
        if i < 14 {
            for (bus, level) in [(0usize, 0.72f32), (1, 0.72), (2, 0.66)] {
                if bus < ch.sends.len() {
                    ch.sends[bus].on = i != 6;
                    ch.sends[bus].level = level;
                }
            }
        }
    }
    st.buses[0].name = "Monitor A".into();
    st.buses[1].name = "Monitor B".into();
    st.buses[2].name = "Broadcast".into();
    st.buses[3].name = "FX 1".into();
    st.buses[4].name = "FX 2".into();
    st.main.st_db = 0.0;
    st.normalize();
    st
}

/// Start the simulator on `port` (0 = pick a free port) with its own fresh state.
pub async fn spawn(port: u16) -> std::io::Result<SimHandle> {
    let st = Arc::new(RwLock::new(demo_console_state()));
    spawn_with_state(port, st).await
}

/// Start the simulator sharing a state object with the caller (used for tests and for the
/// demo audio feed, which reads fader/mute values straight from the live model).
pub async fn spawn_with_state(port: u16, state: Arc<RwLock<ConsoleState>>) -> std::io::Result<SimHandle> {
    let sock = Arc::new(UdpSocket::bind(("0.0.0.0", port)).await?);
    let local = sock.local_addr()?;
    let st = state.clone();
    tokio::spawn(async move {
        let mut buf = [0u8; 8192];
        loop {
            let (n, src) = match sock.recv_from(&mut buf).await {
                Ok(v) => v,
                Err(e) => {
                    tracing::debug!("sim recv error: {e}");
                    continue;
                }
            };
            for m in decode_packet(&buf[..n]) {
                match m.addr.as_str() {
                    "/xinfo" => {
                        let info = {
                            let g = st.read().await;
                            info_or_default(&g)
                        };
                        let reply = Message::with(
                            "/xinfo",
                            vec![
                                Value::Str(info.address),
                                Value::Str(info.name),
                                Value::Str(info.model),
                                Value::Str(info.version),
                            ],
                        );
                        let _ = sock.send_to(&encode(&reply), src).await;
                    }
                    "/xremote" | "/xremote_stop" | "/subscribe" => {}
                    addr if addr == "/meters" || addr.starts_with("/meters/") => {
                        // `/meters/1` shape: 96 LE floats — 32 input channel post-fader
                        // levels, 32 gate gain reductions, 32 dynamics gain reductions.
                        // Demo levels are derived from the model so the network-side
                        // signal path works without audio capture. A fader position
                        // is not a signal measurement: unity fader means a nominal
                        // programme level 12 dB below full scale, not 0 dBFS.
                        let g = st.read().await;
                        let mut vals = vec![0.0f32; 96];
                        for (i, v) in vals.iter_mut().take(32).enumerate() {
                            if let Some(ch) = g.channels.get(i) {
                                if !ch.muted {
                                    let db = (ch.db - 12.0).clamp(-90.0, 0.0);
                                    *v = 10f32.powf(db / 20.0);
                                }
                            }
                        }
                        let reply = Message::with("/meters/1", vec![Value::Blob(crate::meters::encode_blob(&vals))]);
                        let _ = sock.send_to(&encode(&reply), src).await;
                    }
                    _ => {
                        if m.args.is_empty() {
                            let g = st.read().await;
                            if let Some(reply) = params::get_param(&g, &m.addr) {
                                let _ = sock.send_to(&encode(&reply), src).await;
                            }
                        } else {
                            let mut g = st.write().await;
                            if params::apply_osc(&mut g, &m) {
                                if m.addr.starts_with("/-action/goscene") {
                                    // Console echoes the scene change notification to /xremote
                                    // subscribers; not needed for correctness here.
                                }
                                if let Some(reply) = params::get_param(&g, &m.addr) {
                                    drop(g);
                                    let _ = sock.send_to(&encode(&reply), src).await;
                                }
                            }
                        }
                    }
                }
            }
        }
    });
    Ok(SimHandle { port: local.port(), addr: local, state })
}

fn info_or_default(st: &ConsoleState) -> XInfo {
    st.info.clone().unwrap_or_else(|| XInfo {
        address: "127.0.0.1".into(),
        name: "X32-SIM".into(),
        model: "X32".into(),
        version: "SIM 4.06".into(),
    })
}
