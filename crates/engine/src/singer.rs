//! Singer profiles: capture the operator-facing channel sound and re-apply it
//! through a fixed OSC address table. Profiles never store arbitrary addresses.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
use x32::model::{Channel, ConsoleState, NUM_BUSES};
use x32::osc::Value;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry { pub key: String, pub value: Json }

fn num(v: f32) -> Json { json!(v) }
fn int(v: i64) -> Json { json!(v) }
fn yes(v: bool) -> Json { json!(v) }

pub fn capture(ch: &Channel) -> Vec<Entry> {
    let mut e = Vec::with_capacity(120);
    let mut add = |k: String, v: Json| e.push(Entry { key: k, value: v });
    add("preamp.invert".into(), yes(ch.invert));
    add("preamp.hpf.on".into(), yes(ch.hpf_on));
    add("preamp.hpf.hz".into(), num(ch.hpf_hz));
    add("preamp.gain".into(), num(ch.gain_db));
    add("preamp.trim".into(), num(ch.trim_db));
    add("eq.on".into(), yes(ch.eq_on));
    for (i, b) in ch.eq.iter().enumerate().take(4) {
        let p = format!("eq.{}", i + 1);
        add(format!("{p}.type"), int(b.typ as i64));
        add(format!("{p}.f"), num(b.freq));
        add(format!("{p}.g"), num(b.gain));
        add(format!("{p}.q"), num(b.q));
    }
    add("gate.on".into(), yes(ch.gate.on));
    add("gate.thr".into(), num(ch.gate.thr_db));
    add("gate.range".into(), num(ch.gate.range_db));
    add("gate.attack".into(), num(ch.gate.attack_ms));
    add("gate.hold".into(), num(ch.gate.hold_ms));
    add("gate.release".into(), num(ch.gate.release_ms));
    let d = &ch.dyn_state;
    add("dyn.on".into(), yes(d.on));
    add("dyn.thr".into(), num(d.thr_db));
    add("dyn.ratio".into(), int(d.ratio_idx as i64));
    add("dyn.attack".into(), num(d.attack_ms));
    add("dyn.hold".into(), num(d.hold_ms));
    add("dyn.release".into(), num(d.release_ms));
    add("dyn.mgain".into(), num(d.gain_db));
    add("dyn.mix".into(), num(d.mix_pct));
    add("dyn.mode".into(), int(d.mode_idx as i64));
    for s in 0..NUM_BUSES.min(ch.sends.len()) {
        let p = format!("send.{}.", s + 1);
        add(format!("{p}on"), yes(ch.sends[s].on));
        add(format!("{p}level"), num(ch.sends[s].level));
        add(format!("{p}pre"), int(ch.sends[s].pre as i64));
    }
    add("insert.on".into(), yes(ch.insert_on));
    add("insert.pos".into(), int(ch.insert_post as i64));
    add("mix.fader".into(), num(ch.fader));
    add("mix.on".into(), yes(!ch.muted));
    add("mix.pan".into(), num(ch.pan));
    e
}

pub fn filter_entries(entries: &[Entry], include_preamp: bool, include_mix: bool) -> Vec<Entry> {
    entries.iter().filter(|e| {
        if !include_preamp && (e.key == "preamp.gain" || e.key == "preamp.trim") { return false; }
        if !include_mix && (e.key == "mix.fader" || e.key == "mix.on" || e.key == "mix.pan") { return false; }
        true
    }).cloned().collect()
}

fn bool_key(k: &str) -> bool {
    matches!(k, "preamp.invert" | "preamp.hpf.on" | "eq.on" | "gate.on" | "dyn.on" | "insert.on" | "mix.on")
        || (k.starts_with("send.") && k.ends_with(".on"))
}
fn int_bounds(k: &str) -> Option<(i64, i64)> {
    if k.ends_with(".type") { return Some((0, 5)); }
    if k == "dyn.ratio" { return Some((0, 11)); }
    if k == "dyn.mode" { return Some((0, 1)); }
    if k.ends_with(".pre") { return Some((0, 2)); }
    if k == "insert.pos" { return Some((0, 1)); }
    None
}
fn float_bounds(k: &str) -> Option<(f32, f32)> {
    if k == "preamp.hpf.hz" { return Some((20.0, 400.0)); }
    if k == "preamp.gain" { return Some((-12.0, 60.0)); }
    if k == "preamp.trim" { return Some((-18.0, 18.0)); }
    if k.ends_with(".f") { return Some((20.0, 20000.0)); }
    if k.ends_with(".g") { return Some((-18.0, 18.0)); }
    if k.ends_with(".q") { return Some((0.3, 10.0)); }
    if k == "gate.thr" { return Some((-80.0, 0.0)); }
    if k == "gate.range" { return Some((0.0, 60.0)); }
    if k == "gate.attack" || k == "dyn.attack" { return Some((0.0, 120.0)); }
    if k == "gate.hold" || k == "dyn.hold" { return Some((0.0, 2000.0)); }
    if k == "gate.release" || k == "dyn.release" { return Some((5.0, 2000.0)); }
    if k == "dyn.thr" { return Some((-60.0, 0.0)); }
    if k == "dyn.mgain" { return Some((-12.0, 12.0)); }
    if k == "dyn.mix" { return Some((0.0, 100.0)); }
    if k.ends_with(".level") { return Some((0.0, 1.0)); }
    if k == "mix.fader" { return Some((0.0, 1.0)); }
    if k == "mix.pan" { return Some((-1.0, 1.0)); }
    None
}

/// Validate logical keys and values against the fixed table and physical limits.
pub fn validate(entries: &[Entry]) -> Result<(), String> {
    let cs = ConsoleState::default();
    let allowed: Vec<String> = capture(&cs.channels[0]).into_iter().map(|e| e.key).collect();
    for e in entries {
        if !allowed.contains(&e.key) {
            return Err(format!("address '{}' is not in the singer-profile table", e.key));
        }
        if bool_key(&e.key) {
            if !e.value.is_boolean() { return Err(format!("{} must be on/off", e.key)); }
        } else if let Some((lo, hi)) = int_bounds(&e.key) {
            let Some(v) = e.value.as_i64() else { return Err(format!("{} must be an integer", e.key)); };
            if v < lo || v > hi { return Err(format!("{} = {} outside {}..{}", e.key, v, lo, hi)); }
        } else if let Some((lo, hi)) = float_bounds(&e.key) {
            let Some(v) = e.value.as_f64().map(|x| x as f32) else { return Err(format!("{} must be numeric", e.key)); };
            if !v.is_finite() || v < lo || v > hi { return Err(format!("{} = {} outside {}..{}", e.key, v, lo, hi)); }
        } else {
            return Err(format!("address '{}' is not a writable singer-profile field", e.key));
        }
    }
    Ok(())
}

fn osc_value(e: &Entry) -> Value {
    if bool_key(&e.key) { return Value::Int(if e.value.as_bool().unwrap_or(false) { 1 } else { 0 }); }
    if let Some(v) = e.value.as_i64() { return Value::Int(v as i32); }
    Value::Float(e.value.as_f64().unwrap_or(0.0) as f32)
}

/// Fixed key -> OSC address mapping for a target channel.
pub fn address_for(key: &str, ch: u8) -> Option<String> {
    let p = format!("/ch/{:02}", ch);
    let a = match key {
        "preamp.invert" => format!("{p}/preamp/invert"),
        "preamp.hpf.on" => format!("{p}/preamp/hpon"),
        "preamp.hpf.hz" => format!("{p}/preamp/hpf"),
        "preamp.gain" => format!("{p}/preamp/gain"),
        "preamp.trim" => format!("{p}/preamp/trim"),
        "eq.on" => format!("{p}/eq/on"),
        "gate.on" => format!("{p}/gate/on"),
        "gate.thr" => format!("{p}/gate/thr"),
        "gate.range" => format!("{p}/gate/range"),
        "gate.attack" => format!("{p}/gate/attack"),
        "gate.hold" => format!("{p}/gate/hold"),
        "gate.release" => format!("{p}/gate/release"),
        "dyn.on" => format!("{p}/dyn/on"),
        "dyn.thr" => format!("{p}/dyn/thr"),
        "dyn.ratio" => format!("{p}/dyn/ratio"),
        "dyn.attack" => format!("{p}/dyn/attack"),
        "dyn.hold" => format!("{p}/dyn/hold"),
        "dyn.release" => format!("{p}/dyn/release"),
        "dyn.mgain" => format!("{p}/dyn/mgain"),
        "dyn.mix" => format!("{p}/dyn/mix"),
        "dyn.mode" => format!("{p}/dyn/mode"),
        "insert.on" => format!("{p}/insert/on"),
        "insert.pos" => format!("{p}/insert/pos"),
        "mix.fader" => format!("{p}/mix/fader"),
        "mix.on" => format!("{p}/mix/on"),
        "mix.pan" => format!("{p}/mix/pan"),
        _ => {
            let parts: Vec<&str> = key.split('.').collect();
            match parts.as_slice() {
                ["eq", band, field] => {
                    let b: u8 = band.parse().ok().filter(|b| (1..=4).contains(b))?;
                    if !["type", "f", "g", "q"].contains(field) { return None; }
                    format!("{p}/eq/{b}/{field}")
                }
                ["send", bus, field] => {
                    let b: u8 = bus.parse().ok().filter(|b| (1..=NUM_BUSES as u8).contains(b))?;
                    if !["on", "level", "pre"].contains(field) { return None; }
                    format!("{p}/mix/{:02}/{field}", b)
                }
                _ => return None,
            }
        }
    };
    Some(a)
}

pub fn messages(target: u8, entries: &[Entry]) -> Result<Vec<(String, Value)>, String> {
    validate(entries)?;
    let mut out = Vec::with_capacity(entries.len());
    for e in entries {
        let addr = address_for(&e.key, target).ok_or_else(|| format!("no address for {}", e.key))?;
        out.push((addr, osc_value(e)));
    }
    Ok(out)
}

pub fn mute_message(target: u8, on: bool) -> (String, Value) {
    (format!("/ch/{:02}/mix/on", target), Value::Int(if on { 1 } else { 0 }))
}

pub fn tolerance(addr: &str) -> f32 {
    if addr.ends_with("/mix/fader") || addr.ends_with("/level") { 0.002 } else { 0.02 }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_has_no_addresses_and_round_trips() {
        let cs = ConsoleState::default();
        let e = capture(&cs.channels[0]);
        assert!(validate(&e).is_ok());
        assert!(e.iter().all(|x| !x.key.starts_with('/')));
        let msgs = messages(7, &filter_entries(&e, false, false)).unwrap();
        assert!(msgs.iter().any(|(a, _)| a == "/ch/07/mix/01/pre"));
        assert!(!msgs.iter().any(|(a, _)| a.contains("config") || a.contains("source") || a.contains("preamp/gain") || a.contains("preamp/trim")));
    }
    #[test]
    fn rejects_arbitrary_addresses() {
        let e = vec![Entry { key: "/ch/02/config/source".into(), value: int(3) }];
        assert!(validate(&e).is_err());
    }
    #[test]
    fn preamp_and_mix_are_opt_in() {
        let cs = ConsoleState::default();
        let e = capture(&cs.channels[0]);
        let f = filter_entries(&e, false, false);
        assert!(!f.iter().any(|x| x.key.starts_with("mix.")));
        assert!(!f.iter().any(|x| x.key == "preamp.gain" || x.key == "preamp.trim"));
        assert!(f.iter().any(|x| x.key == "eq.on"));
        assert!(f.iter().any(|x| x.key == "send.1.pre"));
    }
    #[test]
    fn send_payload_passes_fixed_address() {
        let m = messages(1, &[Entry { key: "send.5.pre".into(), value: int(2) }]).unwrap();
        assert_eq!(m[0].0, "/ch/01/mix/05/pre");
        assert_eq!(m[0].1, Value::Int(2));
    }
}
