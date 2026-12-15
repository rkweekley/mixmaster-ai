//! Behringer X32 fader law.
//!
//! The console's `/ch/NN/mix/fader` parameter is a pseudo-log position in `[0.0, 1.0]`.
//! The official protocol documentation splits it into four linear-in-dB segments:
//!
//! | position      | dB range        |
//! |---------------|-----------------|
//! | 0.0000 – 0.0625 | -90 … -60   |
//! | 0.0625 – 0.25   | -60 … -30   |
//! | 0.25   – 0.5    | -30 … -10   |
//! | 0.5    – 1.0    | -10 … +10   |
//!
//! Position `0.0` is `-inf` on the console. We return `f32::NEG_INFINITY` for exactly
//! zero and clamp everything else into the documented range. The same law is used for
//! send levels (bus sends are `-inf … +10 dB` too).

pub const FADER_MIN_DB: f32 = -90.0;
pub const FADER_MAX_DB: f32 = 10.0;

/// Convert a fader position `0.0..=1.0` into dB.
pub fn fader_to_db(pos: f32) -> f32 {
    let p = pos.clamp(0.0, 1.0);
    if p <= 1.0 / 4096.0 {
        return f32::NEG_INFINITY;
    }
    let db = if p < 0.0625 {
        480.0 * p - 90.0
    } else if p < 0.25 {
        160.0 * p - 70.0
    } else if p < 0.5 {
        80.0 * p - 50.0
    } else {
        40.0 * p - 30.0
    };
    db.clamp(FADER_MIN_DB, FADER_MAX_DB)
}

/// Convert dB into a fader position `0.0..=1.0`. Values at or below -90 dB map to 0.0.
pub fn db_to_fader(db: f32) -> f32 {
    if !db.is_finite() || db <= FADER_MIN_DB {
        return 0.0;
    }
    let d = db.clamp(FADER_MIN_DB, FADER_MAX_DB);
    let p = if d < -60.0 {
        (d + 90.0) / 480.0
    } else if d < -30.0 {
        (d + 70.0) / 160.0
    } else if d < -10.0 {
        (d + 50.0) / 80.0
    } else {
        (d + 30.0) / 40.0
    };
    p.clamp(0.0, 1.0)
}

/// Format a fader dB value for display (`-∞` at silence).
pub fn fmt_db(db: f32) -> String {
    if !db.is_finite() {
        return "-∞".to_string();
    }
    if db > 0.005 {
        format!("+{db:.1}")
    } else {
        format!("{db:.1}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_points() {
        assert!((fader_to_db(0.0625) - -60.0).abs() < 0.01);
        assert!((fader_to_db(0.25) - -30.0).abs() < 0.01);
        assert!((fader_to_db(0.5) - -10.0).abs() < 0.01);
        assert!((fader_to_db(1.0) - 10.0).abs() < 0.01);
        assert!((fader_to_db(0.75) - 0.0).abs() < 0.01);
        assert!((fader_to_db(0.875) - 5.0).abs() < 0.01);
        assert!(fader_to_db(0.0).is_infinite());
    }

    #[test]
    fn round_trip() {
        for &db in &[-89.5, -80.0, -60.0, -45.0, -30.0, -20.0, -10.0, -3.0, 0.0, 6.0, 10.0] {
            let p = db_to_fader(db);
            assert!((fader_to_db(p) - db).abs() < 0.05, "db={db} p={p}");
        }
    }

    #[test]
    fn monotonic() {
        let mut prev = f32::NEG_INFINITY;
        for i in 0..=1000 {
            let p = i as f32 / 1000.0;
            let db = fader_to_db(p);
            assert!(db >= prev - 1e-6, "not monotonic at {p}");
            prev = db;
        }
    }
}
