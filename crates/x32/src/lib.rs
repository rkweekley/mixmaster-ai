//! Behringer X32/M32 OSC protocol support: codec, fader law, console model,
//! live client (with `/xremote` lease renewal and read-back verification) and a
//! deterministic console simulator used for tests and clearly-labelled demo mode.

pub mod client;
pub mod fader;
pub mod meters;
pub mod model;
pub mod osc;
pub mod params;
pub mod sim;

pub use client::{LinkStats, SyncReport, X32Error, X32Link};
pub use model::*;
pub use osc::{Message, Value};

/// Note on scope: this crate talks to real X32/M32 hardware over UDP/OSC.
/// The simulator in [`sim`] is a separate, explicit module and is never started
/// unless a caller asks for it (`sim: true` connections / `x32-sim` binary).
pub const PROTOCOL_REVISION: &str = "X32 OSC (official, 2018)";
