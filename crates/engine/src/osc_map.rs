//! Maps the AI's typed parameters to real X32 OSC addresses and values.
//!
//! Every address pattern here comes from the official X32 OSC table and matches
//! what [`x32::params::apply_osc`] parses. Faders and sends are converted from dB
//! to the console's 0..1 fader law; HPF changes also switch the HPF on; compressor
//! ratio is snapped to the console's 12-entry ratio table.

use brain::Param;
use x32::model::{CH_EQ_BANDS, DYN_RATIOS, NUM_BUSES, NUM_CHANNELS, NUM_FX_RETURNS};
use x32::{params::*, Value};

/// Number of OSC messages needed to apply `param = value`. Empty when the
/// parameter index or value is out of range for an X32.
pub fn param_messages(param: &Param, value: f32) -> Vec<(String, Value)> {
    if !value.is_finite() {
        return Vec::new();
    }
    let fader_val = |db: f32| Value::Float(x32::fader::db_to_fader(db).clamp(0.0, 1.0));
    match *param {
        Param::FaderDb { channel } if valid_ch(channel) => {
            vec![(ch_addr(channel, "mix/fader"), fader_val(value))]
        }
        Param::MasterDb => vec![("/main/st/mix/fader".into(), fader_val(value))],
        Param::HpfHz { channel } if valid_ch(channel) => vec![
            (ch_addr(channel, "preamp/hpon"), Value::Int(1)),
            (ch_addr(channel, "preamp/hpf"), Value::Float(value.clamp(20.0, 400.0))),
        ],
        Param::EqGain { channel, band } if valid_eq(channel, band) => {
            vec![(ch_addr(channel, &format!("eq/{}/g", band + 1)), Value::Float(value))]
        }
        Param::EqFreq { channel, band } if valid_eq(channel, band) => {
            vec![(ch_addr(channel, &format!("eq/{}/f", band + 1)), Value::Float(value.clamp(20.0, 20000.0)))]
        }
        Param::EqQ { channel, band } if valid_eq(channel, band) => {
            vec![(ch_addr(channel, &format!("eq/{}/q", band + 1)), Value::Float(value.clamp(0.3, 10.0)))]
        }
        Param::CompThreshold { channel } if valid_ch(channel) => vec![
            (ch_addr(channel, "dyn/on"), Value::Int(1)),
            (ch_addr(channel, "dyn/thr"), Value::Float(value)),
        ],
        Param::CompRatio { channel } if valid_ch(channel) => {
            let idx = nearest_ratio_idx(value);
            vec![
                (ch_addr(channel, "dyn/on"), Value::Int(1)),
                (ch_addr(channel, "dyn/ratio"), Value::Int(idx as i32)),
            ]
        }
        Param::SendDb { channel, bus } if valid_ch(channel) && valid_bus(bus) => {
            vec![(ch_addr(channel, &format!("mix/{:02}/level", bus + 1)), fader_val(value))]
        }
        Param::BusFaderDb { bus } if valid_bus(bus) => {
            vec![(bus_addr(bus + 1, "mix/fader"), fader_val(value))]
        }
        Param::GateThreshold { channel } if valid_ch(channel) => vec![
            (ch_addr(channel, "gate/on"), Value::Int(1)),
            (ch_addr(channel, "gate/thr"), Value::Float(value.clamp(-80.0, 0.0))),
        ],
        Param::GateRange { channel } if valid_ch(channel) => vec![
            (ch_addr(channel, "gate/on"), Value::Int(1)),
            (ch_addr(channel, "gate/range"), Value::Float(value.clamp(0.0, 60.0))),
        ],
        Param::DynGain { channel } if valid_ch(channel) => vec![
            (ch_addr(channel, "dyn/on"), Value::Int(1)),
            (ch_addr(channel, "dyn/mgain"), Value::Float(value)),
        ],
        Param::FxReturnDb { fx } if valid_fx(fx) => {
            vec![(fx_addr(fx + 1, "mix/fader"), fader_val(value))]
        }
        _ => Vec::new(),
    }
}

/// Closest entry in the X32's fixed `DYN_RATIOS` table.
pub fn nearest_ratio_idx(ratio: f32) -> u8 {
    let mut best = 0usize;
    let mut best_d = f32::MAX;
    for (i, r) in DYN_RATIOS.iter().enumerate() {
        let d = (r - ratio).abs();
        if d < best_d {
            best_d = d;
            best = i;
        }
    }
    best as u8
}

fn valid_ch(channel: u8) -> bool {
    (1..=NUM_CHANNELS as u8).contains(&channel)
}

/// Buses are zero-based in `Param` (bus 0 -> `/bus/00`), unlike channels which
/// are one-based on the console (`channel 1` -> `/ch/01`).
fn valid_bus(bus: u8) -> bool {
    (bus as usize) < NUM_BUSES
}

fn valid_eq(channel: u8, band: u8) -> bool {
    valid_ch(channel) && (band as usize) < CH_EQ_BANDS
}

/// FX returns are zero-based in `Param` (fx 0 -> `/fxrtn/01`), like buses.
fn valid_fx(fx: u8) -> bool {
    (fx as usize) < NUM_FX_RETURNS
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain::Param;

    #[test]
    fn fader_message_uses_the_console_fader_law() {
        let msgs = param_messages(&Param::FaderDb { channel: 3 }, -6.0);
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0].0, "/ch/03/mix/fader");
        match msgs[0].1 {
            Value::Float(v) => {
                let back = x32::fader::fader_to_db(v);
                assert!((back + 6.0).abs() < 0.15, "round-trip {back}");
            }
            ref other => panic!("expected float, got {other:?}"),
        }
    }

    #[test]
    fn hpf_switches_filter_on_before_setting_frequency() {
        let msgs = param_messages(&Param::HpfHz { channel: 12 }, 110.0);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].0, "/ch/12/preamp/hpon");
        assert_eq!(msgs[0].1, Value::Int(1));
        assert_eq!(msgs[1].0, "/ch/12/preamp/hpf");
        assert_eq!(msgs[1].1, Value::Float(110.0));
    }

    #[test]
    fn eq_messages_target_the_one_based_band_number() {
        let msgs = param_messages(&Param::EqGain { channel: 5, band: 2 }, -2.5);
        assert_eq!(msgs, vec![("/ch/05/eq/3/g".to_string(), Value::Float(-2.5))]);
        let msgs = param_messages(&Param::EqFreq { channel: 5, band: 2 }, 4200.0);
        assert_eq!(msgs, vec![("/ch/05/eq/3/f".to_string(), Value::Float(4200.0))]);
    }

    #[test]
    fn system_params_map_to_known_addresses() {
        assert_eq!(param_messages(&Param::MasterDb, -3.0)[0].0, "/main/st/mix/fader");
        // Param bus is zero-based; the console address for the first bus is /bus/01.
        assert_eq!(param_messages(&Param::BusFaderDb { bus: 0 }, -3.0)[0].0, "/bus/01/mix/fader");
        let send = param_messages(&Param::SendDb { channel: 1, bus: 4 }, -12.0);
        assert_eq!(send[0].0, "/ch/01/mix/05/level");
        let comp = param_messages(&Param::CompThreshold { channel: 2 }, -18.0);
        assert_eq!(comp[0].0, "/ch/02/dyn/on");
        assert_eq!(comp[1], ("/ch/02/dyn/thr".into(), Value::Float(-18.0)));
    }

    #[test]
    fn compressor_ratio_snaps_to_the_console_table() {
        assert_eq!(nearest_ratio_idx(3.0), 5);
        assert_eq!(nearest_ratio_idx(4.4), 6);
        let msgs = param_messages(&Param::CompRatio { channel: 9 }, 3.0);
        assert_eq!(msgs[1].0, "/ch/09/dyn/ratio");
        assert_eq!(msgs[1].1, Value::Int(5));
        assert_eq!(DYN_RATIOS[5], 3.0);
    }

    #[test]
    fn gate_dyn_and_fx_params_map_to_known_addresses() {
        let gate = param_messages(&Param::GateThreshold { channel: 6 }, -40.0);
        assert_eq!(gate[0].0, "/ch/06/gate/on");
        assert_eq!(gate[1], ("/ch/06/gate/thr".into(), Value::Float(-40.0)));
        let range = param_messages(&Param::GateRange { channel: 6 }, 15.0);
        assert_eq!(range[1], ("/ch/06/gate/range".into(), Value::Float(15.0)));
        let mg = param_messages(&Param::DynGain { channel: 6 }, 3.0);
        assert_eq!(mg[0].0, "/ch/06/dyn/on");
        assert_eq!(mg[1], ("/ch/06/dyn/mgain".into(), Value::Float(3.0)));
        let fx = param_messages(&Param::FxReturnDb { fx: 2 }, -6.0);
        assert_eq!(fx[0].0, "/fxrtn/03/mix/fader");
        // FX index 8 is out of range (only 8 returns, 0..=7).
        assert!(param_messages(&Param::FxReturnDb { fx: 8 }, 0.0).is_empty());
        // Gate/dyn/makeup round-trip through the real console parser.
        let mut st = x32::ConsoleState::default();
        for (addr, val) in gate.iter().chain(&mg) {
            let msg = x32::Message::with(addr.clone(), vec![val.clone()]);
            assert!(x32::params::apply_osc(&mut st, &msg), "parser rejected {addr}");
        }
        assert!(st.channels[5].gate.on);
        assert_eq!(st.channels[5].gate.thr_db, -40.0);
        assert!(st.channels[5].dyn_state.on);
        assert_eq!(st.channels[5].dyn_state.gain_db, 3.0);
    }

    #[test]
    fn invalid_indices_and_non_finite_values_yield_no_messages() {
        assert!(param_messages(&Param::FaderDb { channel: 0 }, 0.0).is_empty());
        assert!(param_messages(&Param::FaderDb { channel: 33 }, 0.0).is_empty());
        assert!(param_messages(&Param::EqGain { channel: 1, band: 4 }, 0.0).is_empty());
        assert!(param_messages(&Param::BusFaderDb { bus: 16 }, 0.0).is_empty());
        assert!(param_messages(&Param::FaderDb { channel: 1 }, f32::NAN).is_empty());
    }

    #[test]
    fn addresses_are_accepted_by_the_console_parser() {
        // Round-trip: apply the generated message to a default console state and
        // confirm the real parameter parser recognizes it.
        let mut st = x32::ConsoleState::default();
        let msgs = param_messages(&Param::EqGain { channel: 4, band: 1 }, -2.0);
        for (addr, val) in &msgs {
            let msg = x32::Message::with(addr.clone(), vec![val.clone()]);
            assert!(x32::params::apply_osc(&mut st, &msg), "parser rejected {addr}");
        }
        assert_eq!(st.channels[3].eq[1].gain, -2.0);
        let msgs = param_messages(&Param::HpfHz { channel: 4 }, 100.0);
        for (addr, val) in &msgs {
            let msg = x32::Message::with(addr.clone(), vec![val.clone()]);
            assert!(x32::params::apply_osc(&mut st, &msg), "parser rejected {addr}");
        }
        assert!(st.channels[3].hpf_on);
        assert_eq!(st.channels[3].hpf_hz, 100.0);
    }
}
