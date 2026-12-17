//! OSC address <-> console model routing.
//!
//! `apply_osc` parses any supported X32 parameter address and writes into
//! [`ConsoleState`]. `get_param` is the inverse: it formats the current value for a
//! given address, which is exactly what the simulator answers to read queries and what
//! lets the sync test compare a freshly synced model against the simulator's own state.

use crate::model::*;
use crate::osc::{Message, Value};

fn b(v: Option<f32>) -> bool {
    v.map(|x| x != 0.0).unwrap_or(false)
}

fn num(parts: &[&str], i: usize) -> Option<usize> {
    parts.get(i).and_then(|s| s.parse::<usize>().ok())
}

/// Build `/ch/07/mix/fader` style addresses.
pub fn ch_addr(ch: u8, suffix: &str) -> String {
    format!("/ch/{:02}/{}", ch, suffix)
}
pub fn bus_addr(bus: u8, suffix: &str) -> String {
    format!("/bus/{:02}/{}", bus, suffix)
}
pub fn fx_addr(fx: u8, suffix: &str) -> String {
    format!("/fxrtn/{:02}/{}", fx, suffix)
}
pub fn mtx_addr(m: u8, suffix: &str) -> String {
    format!("/mtx/{:02}/{}", m, suffix)
}
pub fn dca_addr(d: u8, suffix: &str) -> String {
    format!("/dca/{:02}/{}", d, suffix)
}
pub fn scene_name_addr(scene: u32) -> String {
    format!("/-show/showfile/scene/{:03}/name", scene.clamp(1, 100))
}

/// Apply one console message to the model. Returns true when the address was recognised.
pub fn apply_osc(state: &mut ConsoleState, msg: &Message) -> bool {
    let addr = msg.addr.as_str();
    let parts: Vec<&str> = addr.split('/').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return false;
    }
    let f = msg.first_f32();
    let i = msg.first_i32();
    let s = msg.first_str();
    let ok = match parts[0] {
        "ch" => {
            let Some(idx) = num(&parts, 1).filter(|n| (1..=NUM_CHANNELS).contains(n)) else { return false };
            let ch = &mut state.channels[idx - 1];
            if parts.len() < 3 {
                return false;
            }
            match parts[2] {
                "config" => match parts.get(3).copied() {
                    Some("name") => {
                        if let Some(n) = s {
                            ch.name = n.trim_end_matches('\0').to_string();
                            true
                        } else {
                            false
                        }
                    }
                    Some("color") => {
                        if let Some(v) = i {
                            ch.color = v.clamp(0, 15) as u8;
                            true
                        } else {
                            false
                        }
                    }
                    Some("source") => {
                        if let Some(v) = i {
                            ch.source = v.max(0) as u32;
                            true
                        } else {
                            false
                        }
                    }
                    _ => false,
                },
                "preamp" => match parts.get(3).copied() {
                    Some("gain") => f.map(|v| ch.gain_db = v).is_some(),
                    Some("trim") => f.map(|v| ch.trim_db = v).is_some(),
                    Some("invert") => {
                        ch.invert = b(f.or(i.map(|x| x as f32)));
                        true
                    }
                    Some("hpon") => {
                        ch.hpf_on = b(f.or(i.map(|x| x as f32)));
                        true
                    }
                    Some("hpf") => f.map(|v| ch.hpf_hz = v).is_some(),
                    _ => false,
                },
                "eq" => match parts.get(3).copied() {
                    Some("on") => {
                        ch.eq_on = b(f.or(i.map(|x| x as f32)));
                        true
                    }
                    Some(band) => {
                        let Some(bi) = band.parse::<usize>().ok().filter(|n| (1..=CH_EQ_BANDS).contains(n))
                        else {
                            return false;
                        };
                        let bd = &mut ch.eq[bi - 1];
                        match parts.get(4).copied() {
                            Some("f") => f.map(|v| bd.freq = v).is_some(),
                            Some("g") => f.map(|v| bd.gain = v).is_some(),
                            Some("q") => f.map(|v| bd.q = v).is_some(),
                            Some("type") => {
                                if let Some(v) = i.or(f.map(|x| x as i32)) {
                                    bd.typ = v.clamp(0, 5) as u8;
                                    true
                                } else {
                                    false
                                }
                            }
                            _ => false,
                        }
                    }
                    None => false,
                },
                "gate" => match parts.get(3).copied() {
                    Some("on") => {
                        ch.gate.on = b(f.or(i.map(|x| x as f32)));
                        true
                    }
                    Some("thr") => f.map(|v| ch.gate.thr_db = v).is_some(),
                    Some("range") => f.map(|v| ch.gate.range_db = v).is_some(),
                    Some("attack") => f.map(|v| ch.gate.attack_ms = v).is_some(),
                    Some("hold") => f.map(|v| ch.gate.hold_ms = v).is_some(),
                    Some("release") => f.map(|v| ch.gate.release_ms = v).is_some(),
                    _ => false,
                },
                "dyn" => match parts.get(3).copied() {
                    Some("on") => {
                        ch.dyn_state.on = b(f.or(i.map(|x| x as f32)));
                        true
                    }
                    Some("thr") => f.map(|v| ch.dyn_state.thr_db = v).is_some(),
                    Some("ratio") => {
                        if let Some(v) = i.or(f.map(|x| x.round() as i32)) {
                            ch.dyn_state.ratio_idx = v.clamp(0, 11) as u8;
                            ch.dyn_state.ratio = ratio_from_idx(ch.dyn_state.ratio_idx);
                            true
                        } else {
                            false
                        }
                    }
                    Some("attack") => f.map(|v| ch.dyn_state.attack_ms = v).is_some(),
                    Some("hold") => f.map(|v| ch.dyn_state.hold_ms = v).is_some(),
                    Some("release") => f.map(|v| ch.dyn_state.release_ms = v).is_some(),
                    Some("mgain") => f.map(|v| ch.dyn_state.gain_db = v).is_some(),
                    Some("mix") => f.map(|v| ch.dyn_state.mix_pct = v).is_some(),
                    Some("mode") => {
                        if let Some(v) = i.or(f.map(|x| x as i32)) {
                            ch.dyn_state.mode_idx = v.clamp(0, 1) as u8;
                            true
                        } else {
                            false
                        }
                    }
                    _ => false,
                },
                "insert" => match parts.get(3).copied() {
                    Some("on") => { ch.insert_on = b(f.or(i.map(|x| x as f32))); true }
                    Some("pos") => {
                        if let Some(v) = i.or(f.map(|x| x as i32)) {
                            ch.insert_post = v != 0; true
                        } else { false }
                    }
                    _ => false,
                },
                "mix" => match parts.get(3).copied() {
                    Some("on") => {
                        ch.muted = !b(f.or(i.map(|x| x as f32)));
                        true
                    }
                    Some("fader") => {
                        if let Some(v) = f {
                            ch.set_fader(v);
                            true
                        } else {
                            false
                        }
                    }
                    Some("pan") => f.map(|v| ch.pan = v).is_some(),
                    Some(sn) => {
                        let Some(si) = sn.parse::<usize>().ok().filter(|n| (1..=NUM_BUSES).contains(n)) else {
                            return false;
                        };
                        match parts.get(4).copied() {
                            Some("on") => {
                                ch.sends[si - 1].on = b(f.or(i.map(|x| x as f32)));
                                true
                            }
                            Some("level") => {
                                if let Some(v) = f {
                                    ch.sends[si - 1].level = v.clamp(0.0, 1.0);
                                    true
                                } else {
                                    false
                                }
                            }
                            Some("pre") => {
                                if let Some(v) = i.or(f.map(|x| x as i32)) {
                                    ch.sends[si - 1].pre = v.clamp(0, 2) as u8;
                                    true
                                } else { false }
                            }
                            _ => false,
                        }
                    }
                    None => false,
                },
                _ => false,
            }
        }
        "bus" => {
            let Some(idx) = num(&parts, 1).filter(|n| (1..=NUM_BUSES).contains(n)) else { return false };
            let bus = &mut state.buses[idx - 1];
            if parts.len() < 3 {
                return false;
            }
            match parts[2] {
                "config" => match parts.get(3).copied() {
                    Some("name") => s.map(|n| bus.name = n.trim_end_matches('\0').to_string()).is_some(),
                    Some("color") => i.map(|v| bus.color = v.clamp(0, 15) as u8).is_some(),
                    _ => false,
                },
                "mix" => match parts.get(3).copied() {
                    Some("on") => {
                        bus.muted = !b(f.or(i.map(|x| x as f32)));
                        true
                    }
                    Some("fader") => f
                        .map(|v| {
                            bus.set_fader(v);
                        })
                        .is_some(),
                    Some("pan") => f.map(|v| bus.pan = v).is_some(),
                    Some(sn) => {
                        let Some(si) = sn.parse::<usize>().ok().filter(|n| (1..=NUM_MATRIX).contains(n)) else {
                            return false;
                        };
                        match parts.get(4).copied() {
                            Some("on") => {
                                bus.sends[si - 1].on = b(f.or(i.map(|x| x as f32)));
                                true
                            }
                            Some("level") => f
                                .map(|v| bus.sends[si - 1].level = v.clamp(0.0, 1.0))
                                .is_some(),
                            _ => false,
                        }
                    }
                    None => false,
                },
                "eq" => match parts.get(3).copied() {
                    Some("on") => {
                        bus.eq_on = b(f.or(i.map(|x| x as f32)));
                        true
                    }
                    Some(band) => {
                        let Some(bi) = band.parse::<usize>().ok().filter(|n| (1..=CH_EQ_BANDS).contains(n)) else {
                            return false;
                        };
                        let bd = &mut bus.eq[bi - 1];
                        match parts.get(4).copied() {
                            Some("f") => f.map(|v| bd.freq = v).is_some(),
                            Some("g") => f.map(|v| bd.gain = v).is_some(),
                            Some("q") => f.map(|v| bd.q = v).is_some(),
                            Some("type") => i
                                .or(f.map(|x| x as i32))
                                .map(|v| bd.typ = v.clamp(0, 5) as u8)
                                .is_some(),
                            _ => false,
                        }
                    }
                    None => false,
                },
                "dyn" => match parts.get(3).copied() {
                    Some("on") => {
                        bus.dyn_state.on = b(f.or(i.map(|x| x as f32)));
                        true
                    }
                    Some("thr") => f.map(|v| bus.dyn_state.thr_db = v).is_some(),
                    Some("ratio") => i
                        .or(f.map(|x| x.round() as i32))
                        .map(|v| {
                            bus.dyn_state.ratio_idx = v.clamp(0, 11) as u8;
                            bus.dyn_state.ratio = ratio_from_idx(bus.dyn_state.ratio_idx);
                        })
                        .is_some(),
                    Some("attack") => f.map(|v| bus.dyn_state.attack_ms = v).is_some(),
                    Some("hold") => f.map(|v| bus.dyn_state.hold_ms = v).is_some(),
                    Some("release") => f.map(|v| bus.dyn_state.release_ms = v).is_some(),
                    Some("mgain") => f.map(|v| bus.dyn_state.gain_db = v).is_some(),
                    Some("mix") => f.map(|v| bus.dyn_state.mix_pct = v).is_some(),
                    _ => false,
                },
                _ => false,
            }
        }
        "fxrtn" => {
            let Some(idx) = num(&parts, 1).filter(|n| (1..=NUM_FX_RETURNS).contains(n)) else { return false };
            let fx = &mut state.fx_returns[idx - 1];
            match (parts.get(2).copied(), parts.get(3).copied()) {
                (Some("config"), Some("name")) => s.map(|n| fx.name = n.trim_end_matches('\0').to_string()).is_some(),
                (Some("config"), Some("color")) => i.map(|v| fx.color = v.clamp(0, 15) as u8).is_some(),
                (Some("mix"), Some("fader")) => f
                    .map(|v| {
                        fx.set_fader(v);
                    })
                    .is_some(),
                (Some("mix"), Some("on")) => {
                    fx.muted = !b(f.or(i.map(|x| x as f32)));
                    true
                }
                (Some("eq"), Some("on")) => {
                    fx.eq_on = b(f.or(i.map(|x| x as f32)));
                    true
                }
                (Some("eq"), Some(band)) => {
                    let Some(bi) = band.parse::<usize>().ok().filter(|n| (1..=CH_EQ_BANDS).contains(n)) else {
                        return false;
                    };
                    let bd = &mut fx.eq[bi - 1];
                    match parts.get(4).copied() {
                        Some("f") => f.map(|v| bd.freq = v).is_some(),
                        Some("g") => f.map(|v| bd.gain = v).is_some(),
                        Some("q") => f.map(|v| bd.q = v).is_some(),
                        Some("type") => i
                            .or(f.map(|x| x as i32))
                            .map(|v| bd.typ = v.clamp(0, 5) as u8)
                            .is_some(),
                        _ => false,
                    }
                }
                _ => false,
            }
        }
        "main" => {
            let Some(which) = parts.get(1).copied() else { return false };
            if !matches!(which, "st" | "m") {
                return false;
            }
            match (parts.get(2).copied(), parts.get(3).copied()) {
                (Some("mix"), Some("fader")) => {
                    if let Some(v) = f {
                        let v = v.clamp(0.0, 1.0);
                        if which == "st" {
                            state.main.st_fader = v;
                            state.main.st_db = crate::fader::fader_to_db(v);
                        } else {
                            state.main.m_fader = v;
                            state.main.m_db = crate::fader::fader_to_db(v);
                        }
                        true
                    } else {
                        false
                    }
                }
                (Some("mix"), Some("on")) => {
                    let muted = !b(f.or(i.map(|x| x as f32)));
                    if which == "st" {
                        state.main.st_muted = muted;
                    } else {
                        state.main.m_muted = muted;
                    }
                    true
                }
                (Some("eq"), Some("on")) => {
                    state.main.eq_on = b(f.or(i.map(|x| x as f32)));
                    true
                }
                (Some("eq"), Some(band)) => {
                    let Some(bi) = band.parse::<usize>().ok().filter(|n| (1..=MAIN_EQ_BANDS).contains(n)) else {
                        return false;
                    };
                    let bd = &mut state.main.eq[bi - 1];
                    match parts.get(4).copied() {
                        Some("f") => f.map(|v| bd.freq = v).is_some(),
                        Some("g") => f.map(|v| bd.gain = v).is_some(),
                        Some("q") => f.map(|v| bd.q = v).is_some(),
                        Some("type") => i
                            .or(f.map(|x| x as i32))
                            .map(|v| bd.typ = v.clamp(0, 5) as u8)
                            .is_some(),
                        _ => false,
                    }
                }
                _ => false,
            }
        }
        "mtx" => {
            let Some(idx) = num(&parts, 1).filter(|n| (1..=NUM_MATRIX).contains(n)) else { return false };
            let m = &mut state.matrix[idx - 1];
            match (parts.get(2).copied(), parts.get(3).copied()) {
                (Some("config"), Some("name")) => s.map(|n| m.name = n.trim_end_matches('\0').to_string()).is_some(),
                (Some("mix"), Some("fader")) => f
                    .map(|v| {
                        m.fader = v.clamp(0.0, 1.0);
                        m.db = crate::fader::fader_to_db(m.fader);
                    })
                    .is_some(),
                (Some("mix"), Some("on")) => {
                    m.muted = !b(f.or(i.map(|x| x as f32)));
                    true
                }
                (Some("eq"), Some("on")) => {
                    m.eq_on = b(f.or(i.map(|x| x as f32)));
                    true
                }
                _ => false,
            }
        }
        "dca" => {
            let Some(idx) = num(&parts, 1).filter(|n| (1..=NUM_DCAS).contains(n)) else { return false };
            let d = &mut state.dcas[idx - 1];
            match (parts.get(2).copied(), parts.get(3).copied()) {
                (Some("fader"), _) | (Some("mix"), Some("fader")) => f
                    .map(|v| {
                        d.fader = v.clamp(0.0, 1.0);
                        d.db = crate::fader::fader_to_db(d.fader);
                    })
                    .is_some(),
                (Some("on"), _) | (Some("mix"), Some("on")) => {
                    d.muted = !b(f.or(i.map(|x| x as f32)));
                    true
                }
                (Some("config"), Some("name")) => s.map(|n| d.name = n.trim_end_matches('\0').to_string()).is_some(),
                _ => false,
            }
        }
        "-stat" => match parts.get(1).copied() {
            Some("solosw") | Some("solo") => {
                // /-stat/solosw or /-stat/solosw/NN
                if let Some(ci) = num(&parts, 2) {
                    let on = b(f.or(i.map(|x| x as f32)));
                    if on {
                        state.solo_channel = Some(ci as u8);
                    } else if state.solo_channel == Some(ci as u8) {
                        state.solo_channel = None;
                    }
                    true
                } else {
                    let on = b(f.or(i.map(|x| x as f32)));
                    if !on {
                        state.solo_channel = None;
                    }
                    true
                }
            }
            _ => false,
        },
        "-show" => {
            // /-show/showfile/scene/NNN/name
            if parts.get(1) == Some(&"showfile")
                && parts.get(2) == Some(&"scene")
                && parts.get(4) == Some(&"name")
            {
                if let (Some(n), Some(name)) = (num(&parts, 3), s) {
                    if n as u32 == state.scene {
                        state.scene_name = name.trim_end_matches('\0').to_string();
                    }
                    true
                } else {
                    false
                }
            } else {
                false
            }
        }
        "-action" => {
            if parts.get(1) == Some(&"goscene") {
                if let Some(n) = i.or(f.map(|x| x as i32)) {
                    state.scene = n.clamp(1, 100) as u32;
                    true
                } else {
                    false
                }
            } else {
                false
            }
        }
        _ => false,
    };
    if ok && !msg.addr.starts_with("-stat") {
        state.updated_ms = crate::client::now_ms();
    }
    ok
}

/// Read a parameter from the model in the same shape the console would reply with.
pub fn get_param(state: &ConsoleState, addr: &str) -> Option<Message> {
    let parts: Vec<&str> = addr.split('/').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return None;
    }
    let mf = |v: f32| Some(Message::f(addr, v));
    let mi = |v: i32| Some(Message::i(addr, v));
    let ms = |v: &str| Some(Message::s(addr, v));
    match parts[0] {
        "ch" => {
            let idx = num(&parts, 1).filter(|n| (1..=NUM_CHANNELS).contains(n))?;
            let ch = &state.channels[idx - 1];
            match (parts.get(2).copied(), parts.get(3).copied(), parts.get(4).copied()) {
                (Some("config"), Some("name"), _) => ms(&ch.name),
                (Some("config"), Some("color"), _) => mi(ch.color as i32),
                (Some("config"), Some("source"), _) => mi(ch.source as i32),
                (Some("preamp"), Some("gain"), _) => mf(ch.gain_db),
                (Some("preamp"), Some("trim"), _) => mf(ch.trim_db),
                (Some("preamp"), Some("invert"), _) => mi(ch.invert as i32),
                (Some("preamp"), Some("hpon"), _) => mi(ch.hpf_on as i32),
                (Some("preamp"), Some("hpf"), _) => mf(ch.hpf_hz),
                (Some("eq"), Some("on"), _) => mi(ch.eq_on as i32),
                (Some("eq"), Some(band), Some(field)) => {
                    let bi = band.parse::<usize>().ok().filter(|n| (1..=CH_EQ_BANDS).contains(n))?;
                    let bd = &ch.eq[bi - 1];
                    match field {
                        "f" => mf(bd.freq),
                        "g" => mf(bd.gain),
                        "q" => mf(bd.q),
                        "type" => mi(bd.typ as i32),
                        _ => None,
                    }
                }
                (Some("gate"), Some(field), _) => match field {
                    "on" => mi(ch.gate.on as i32),
                    "thr" => mf(ch.gate.thr_db),
                    "range" => mf(ch.gate.range_db),
                    "attack" => mf(ch.gate.attack_ms),
                    "hold" => mf(ch.gate.hold_ms),
                    "release" => mf(ch.gate.release_ms),
                    _ => None,
                },
                (Some("dyn"), Some(field), _) => match field {
                    "on" => mi(ch.dyn_state.on as i32),
                    "thr" => mf(ch.dyn_state.thr_db),
                    "ratio" => mi(ch.dyn_state.ratio_idx as i32),
                    "attack" => mf(ch.dyn_state.attack_ms),
                    "hold" => mf(ch.dyn_state.hold_ms),
                    "release" => mf(ch.dyn_state.release_ms),
                    "mgain" => mf(ch.dyn_state.gain_db),
                    "mix" => mf(ch.dyn_state.mix_pct),
                    "mode" => mi(ch.dyn_state.mode_idx as i32),
                    _ => None,
                },
                (Some("insert"), Some("on"), _) => mi(ch.insert_on as i32),
                (Some("insert"), Some("pos"), _) => mi(ch.insert_post as i32),
                (Some("mix"), Some("on"), _) => mi(!ch.muted as i32),
                (Some("mix"), Some("fader"), _) => mf(ch.fader),
                (Some("mix"), Some("pan"), _) => mf(ch.pan),
                (Some("mix"), Some(send), Some(field)) => {
                    let si = send.parse::<usize>().ok().filter(|n| (1..=NUM_BUSES).contains(n))?;
                    match field {
                        "on" => mi(ch.sends[si - 1].on as i32),
                        "level" => mf(ch.sends[si - 1].level),
                        "pre" => mi(ch.sends[si - 1].pre as i32),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
        "bus" => {
            let idx = num(&parts, 1).filter(|n| (1..=NUM_BUSES).contains(n))?;
            let bus = &state.buses[idx - 1];
            match (parts.get(2).copied(), parts.get(3).copied(), parts.get(4).copied()) {
                (Some("config"), Some("name"), _) => ms(&bus.name),
                (Some("config"), Some("color"), _) => mi(bus.color as i32),
                (Some("mix"), Some("on"), _) => mi(!bus.muted as i32),
                (Some("mix"), Some("fader"), _) => mf(bus.fader),
                (Some("mix"), Some("pan"), _) => mf(bus.pan),
                (Some("mix"), Some(send), Some(field)) => {
                    let si = send.parse::<usize>().ok().filter(|n| (1..=NUM_MATRIX).contains(n))?;
                    match field {
                        "on" => mi(bus.sends[si - 1].on as i32),
                        "level" => mf(bus.sends[si - 1].level),
                        _ => None,
                    }
                }
                (Some("eq"), Some("on"), _) => mi(bus.eq_on as i32),
                (Some("eq"), Some(band), Some(field)) => {
                    let bi = band.parse::<usize>().ok().filter(|n| (1..=CH_EQ_BANDS).contains(n))?;
                    let bd = &bus.eq[bi - 1];
                    match field {
                        "f" => mf(bd.freq),
                        "g" => mf(bd.gain),
                        "q" => mf(bd.q),
                        "type" => mi(bd.typ as i32),
                        _ => None,
                    }
                }
                (Some("dyn"), Some(field), _) => match field {
                    "on" => mi(bus.dyn_state.on as i32),
                    "thr" => mf(bus.dyn_state.thr_db),
                    "ratio" => mi(bus.dyn_state.ratio_idx as i32),
                    "attack" => mf(bus.dyn_state.attack_ms),
                    "release" => mf(bus.dyn_state.release_ms),
                    "mgain" => mf(bus.dyn_state.gain_db),
                    "mix" => mf(bus.dyn_state.mix_pct),
                    _ => None,
                },
                _ => None,
            }
        }
        "fxrtn" => {
            let idx = num(&parts, 1).filter(|n| (1..=NUM_FX_RETURNS).contains(n))?;
            let fx = &state.fx_returns[idx - 1];
            match (parts.get(2).copied(), parts.get(3).copied(), parts.get(4).copied()) {
                (Some("config"), Some("name"), _) => ms(&fx.name),
                (Some("config"), Some("color"), _) => mi(fx.color as i32),
                (Some("mix"), Some("fader"), _) => mf(fx.fader),
                (Some("mix"), Some("on"), _) => mi(!fx.muted as i32),
                (Some("eq"), Some("on"), _) => mi(fx.eq_on as i32),
                (Some("eq"), Some(band), Some(field)) => {
                    let bi = band.parse::<usize>().ok().filter(|n| (1..=CH_EQ_BANDS).contains(n))?;
                    let bd = &fx.eq[bi - 1];
                    match field {
                        "f" => mf(bd.freq),
                        "g" => mf(bd.gain),
                        "q" => mf(bd.q),
                        "type" => mi(bd.typ as i32),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
        "main" => {
            let which = parts.get(1).copied()?;
            match (parts.get(2).copied(), parts.get(3).copied(), parts.get(4).copied()) {
                (Some("mix"), Some("fader"), _) => mf(if which == "st" { state.main.st_fader } else { state.main.m_fader }),
                (Some("mix"), Some("on"), _) => {
                    mi(!if which == "st" { state.main.st_muted } else { state.main.m_muted } as i32)
                }
                (Some("eq"), Some("on"), _) => mi(state.main.eq_on as i32),
                (Some("eq"), Some(band), Some(field)) => {
                    let bi = band.parse::<usize>().ok().filter(|n| (1..=MAIN_EQ_BANDS).contains(n))?;
                    let bd = &state.main.eq[bi - 1];
                    match field {
                        "f" => mf(bd.freq),
                        "g" => mf(bd.gain),
                        "q" => mf(bd.q),
                        "type" => mi(bd.typ as i32),
                        _ => None,
                    }
                }
                _ => None,
            }
        }
        "mtx" => {
            let idx = num(&parts, 1).filter(|n| (1..=NUM_MATRIX).contains(n))?;
            let m = &state.matrix[idx - 1];
            match (parts.get(2).copied(), parts.get(3).copied()) {
                (Some("config"), Some("name")) => ms(&m.name),
                (Some("mix"), Some("fader")) => mf(m.fader),
                (Some("mix"), Some("on")) => mi(!m.muted as i32),
                (Some("eq"), Some("on")) => mi(m.eq_on as i32),
                _ => None,
            }
        }
        "dca" => {
            let idx = num(&parts, 1).filter(|n| (1..=NUM_DCAS).contains(n))?;
            let d = &state.dcas[idx - 1];
            match (parts.get(2).copied(), parts.get(3).copied()) {
                (Some("fader"), _) | (Some("mix"), Some("fader")) => mf(d.fader),
                (Some("on"), _) | (Some("mix"), Some("on")) => mi(!d.muted as i32),
                (Some("config"), Some("name")) => ms(&d.name),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Full set of addresses read during a state sync. Order matters only for readability:
/// channels first (that is what the operator watches), then buses, FX, main, matrix, DCA.
pub fn sync_addresses() -> Vec<String> {
    let mut v = Vec::with_capacity(4200);
    for c in 1..=NUM_CHANNELS as u8 {
        let c16 = c as usize;
        let p = format!("/ch/{:02}", c16);
        for suffix in ["config/name", "config/color", "config/source", "preamp/gain", "preamp/trim", "preamp/invert", "preamp/hpon", "preamp/hpf", "insert/on", "insert/pos", "eq/on"] {
            v.push(format!("{p}/{suffix}"));
        }
        for b in 1..=CH_EQ_BANDS {
            for field in ["type", "f", "g", "q"] {
                v.push(format!("{p}/eq/{b}/{field}"));
            }
        }
        for suffix in ["gate/on", "gate/thr", "gate/range", "gate/attack", "gate/hold", "gate/release"] {
            v.push(format!("{p}/{suffix}"));
        }
        for suffix in [
            "dyn/on",
            "dyn/thr",
            "dyn/ratio",
            "dyn/attack",
            "dyn/hold",
            "dyn/release",
            "dyn/mgain",
            "dyn/mix",
            "mix/on",
            "mix/fader",
            "mix/pan",
        ] {
            v.push(format!("{p}/{suffix}"));
        }
        for s in 1..=NUM_BUSES {
            v.push(format!("{p}/mix/{:02}/on", s));
            v.push(format!("{p}/mix/{:02}/level", s));
            v.push(format!("{p}/mix/{:02}/pre", s));
        }
    }
    for b in 1..=NUM_BUSES as u8 {
        let p = format!("/bus/{:02}", b);
        for suffix in ["config/name", "config/color", "mix/on", "mix/fader", "mix/pan", "eq/on"] {
            v.push(format!("{p}/{suffix}"));
        }
        for band in 1..=CH_EQ_BANDS {
            for field in ["type", "f", "g", "q"] {
                v.push(format!("{p}/eq/{band}/{field}"));
            }
        }
        for suffix in ["dyn/on", "dyn/thr", "dyn/ratio", "dyn/attack", "dyn/release", "dyn/mgain", "dyn/mix"] {
            v.push(format!("{p}/{suffix}"));
        }
    }
    for f in 1..=NUM_FX_RETURNS as u8 {
        let p = format!("/fxrtn/{:02}", f);
        for suffix in ["config/name", "config/color", "mix/on", "mix/fader", "eq/on"] {
            v.push(format!("{p}/{suffix}"));
        }
        for band in 1..=CH_EQ_BANDS {
            for field in ["type", "f", "g", "q"] {
                v.push(format!("{p}/eq/{band}/{field}"));
            }
        }
    }
    for which in ["st", "m"] {
        for suffix in ["mix/on", "mix/fader", "eq/on"] {
            v.push(format!("/main/{which}/{suffix}"));
        }
        for band in 1..=MAIN_EQ_BANDS {
            for field in ["type", "f", "g", "q"] {
                v.push(format!("/main/{which}/eq/{band}/{field}"));
            }
        }
    }
    for m in 1..=NUM_MATRIX as u8 {
        let p = format!("/mtx/{:02}", m);
        for suffix in ["config/name", "mix/on", "mix/fader", "eq/on"] {
            v.push(format!("{p}/{suffix}"));
        }
    }
    for d in 1..=NUM_DCAS as u8 {
        let p = format!("/dca/{:02}", d);
        for suffix in ["config/name", "mix/on", "mix/fader"] {
            v.push(format!("{p}/{suffix}"));
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_and_get_channel_params() {
        let mut st = ConsoleState::default();
        assert!(apply_osc(&mut st, &Message::s("/ch/03/config/name", "Lead Vocal")));
        assert!(apply_osc(&mut st, &Message::f("/ch/03/mix/fader", 0.5)));
        assert!(apply_osc(&mut st, &Message::i("/ch/03/mix/on", 0)));
        assert!(apply_osc(&mut st, &Message::f("/ch/03/eq/2/g", -3.5)));
        assert!(apply_osc(&mut st, &Message::f("/ch/03/mix/05/level", 0.6)));
        let ch = &st.channels[2];
        assert_eq!(ch.name, "Lead Vocal");
        assert!((ch.db + 10.0).abs() < 0.01);
        assert!(ch.muted);
        assert_eq!(ch.eq[1].gain, -3.5);
        assert_eq!(get_param(&st, "/ch/03/mix/fader").unwrap().first_f32(), Some(0.5));
        assert_eq!(get_param(&st, "/ch/03/mix/on").unwrap().first_i32(), Some(0));
        assert_eq!(get_param(&st, "/ch/03/config/name").unwrap().first_str(), Some("Lead Vocal"));
        assert_eq!(get_param(&st, "/ch/03/mix/05/level").unwrap().first_f32(), Some(0.6));
        assert!(get_param(&st, "/ch/03/eq/2/g").is_some());
    }

    #[test]
    fn every_sync_address_round_trips() {
        let mut st = ConsoleState::default();
        st.channels[0].name = "Kick".into();
        st.channels[0].set_fader(0.6);
        st.main.st_muted = true;
        st.buses[4].eq_on = true;
        let addrs = sync_addresses();
        assert!(addrs.len() > 3000, "got {}", addrs.len());
        for a in &addrs {
            let m = get_param(&st, a).unwrap_or_else(|| panic!("no get_param for {a}"));
            assert!(apply_osc(&mut st, &m), "apply failed for {a}");
        }
        assert_eq!(st.channels[0].name, "Kick");
        assert!(st.main.st_muted);
        assert!(st.buses[4].eq_on);
    }

    #[test]
    fn unknown_address_is_ignored() {
        let mut st = ConsoleState::default();
        assert!(!apply_osc(&mut st, &Message::f("/ch/99/mix/fader", 0.5)));
        assert!(!apply_osc(&mut st, &Message::f("/routing/foo", 0.5)));
    }
}
