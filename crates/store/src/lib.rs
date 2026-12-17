//! Persistence layer: console snapshots, channel profiles, and the adjustment
//! journal with verification results (spec §16/§17). Backed by SQLite so the app
//! has a single local file it can back up and inspect.

use brain::{Adjustment, Risk, Verification};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

pub mod profiles;
pub mod singer;

pub const MIGRATION_V1: &str = r#"
CREATE TABLE IF NOT EXISTS snapshots (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT NOT NULL,
    created_ms  INTEGER NOT NULL,
    data        TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_snapshots_name ON snapshots(name, created_ms DESC);

CREATE TABLE IF NOT EXISTS channel_profiles (
    channel     INTEGER PRIMARY KEY,
    name        TEXT NOT NULL,
    role        TEXT NOT NULL,
    processing  TEXT NOT NULL DEFAULT '{}',
    locked      INTEGER NOT NULL DEFAULT 0,
    updated_ms  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS adjustments (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    applied_ms       INTEGER NOT NULL,
    channel          INTEGER,
    rule             TEXT NOT NULL,
    param            TEXT NOT NULL,
    from_value       REAL NOT NULL,
    to_value         REAL NOT NULL,
    reason           TEXT NOT NULL,
    expected_effect  TEXT NOT NULL,
    confidence       REAL NOT NULL,
    risk             TEXT NOT NULL,
    verified_ms      INTEGER,
    success          INTEGER,
    verification_note TEXT,
    reverted         INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_adjustments_rule ON adjustments(rule);
CREATE INDEX IF NOT EXISTS idx_adjustments_time ON adjustments(applied_ms DESC);
"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelProfile {
    pub channel: u8,
    pub name: String,
    pub role: String,
    /// JSON blob of starting-point processing for this channel type.
    pub processing: serde_json::Value,
    pub locked: bool,
    pub updated_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoggedAdjustment {
    pub id: i64,
    pub applied_ms: u64,
    pub channel: Option<u8>,
    pub rule: String,
    pub adjustment: Adjustment,
    pub verification: Option<Verification>,
    pub reverted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotInfo {
    pub id: i64,
    pub name: String,
    pub created_ms: u64,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RuleStats {
    pub rule: String,
    pub applied: u64,
    pub verified: u64,
    pub successes: u64,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &str) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        let s = Self { conn };
        s.migrate()?;
        Ok(s)
    }

    pub fn open_in_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        let s = Self { conn };
        s.migrate()?;
        Ok(s)
    }

    fn migrate(&self) -> rusqlite::Result<()> {
        self.conn.execute_batch(MIGRATION_V1)?;
        self.migrate_extras()
    }

    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }

    // ---- Snapshots ---------------------------------------------------------

    pub fn save_snapshot(&self, name: &str, created_ms: u64, data: &serde_json::Value) -> rusqlite::Result<i64> {
        let json = serde_json::to_string(data).unwrap_or_else(|_| "null".into());
        self.conn.execute(
            "INSERT INTO snapshots (name, created_ms, data) VALUES (?1, ?2, ?3)",
            params![name, created_ms as i64, json],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Most recent snapshot with this name.
    pub fn latest_snapshot(&self, name: &str) -> rusqlite::Result<Option<(i64, u64, serde_json::Value)>> {
        let row: Option<(i64, i64, String)> = self
            .conn
            .query_row(
                "SELECT id, created_ms, data FROM snapshots WHERE name = ?1 ORDER BY created_ms DESC, id DESC LIMIT 1",
                params![name],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        Ok(row.map(|(id, ms, json)| (id, ms as u64, serde_json::from_str(&json).unwrap_or(serde_json::Value::Null))))
    }

    /// Put a pre-change snapshot on record before any automated change.
    pub fn baseline_snapshot(&self, created_ms: u64, data: &serde_json::Value) -> rusqlite::Result<i64> {
        self.save_snapshot("baseline", created_ms, data)
    }

    /// Metadata for saved snapshots (newest first), excluding the internal
    /// `baseline` rows. Used by the Scenes & Profiles view.
    pub fn snapshots(&self, limit: usize) -> rusqlite::Result<Vec<SnapshotInfo>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, created_ms, length(data) FROM snapshots
             WHERE name != 'baseline' ORDER BY created_ms DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(SnapshotInfo {
                id: r.get(0)?,
                name: r.get(1)?,
                created_ms: r.get::<_, i64>(2)? as u64,
                size_bytes: r.get::<_, i64>(3)? as u64,
            })
        })?;
        rows.collect()
    }

    /// Full data for one saved snapshot.
    pub fn snapshot_by_id(&self, id: i64) -> rusqlite::Result<Option<serde_json::Value>> {
        let row: Option<String> = self
            .conn
            .query_row("SELECT data FROM snapshots WHERE id = ?1", params![id], |r| r.get(0))
            .optional()?;
        Ok(row.map(|json| serde_json::from_str(&json).unwrap_or(serde_json::Value::Null)))
    }

    pub fn delete_snapshot(&self, id: i64) -> rusqlite::Result<bool> {
        let n = self.conn.execute("DELETE FROM snapshots WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    // ---- Channel profiles --------------------------------------------------

    pub fn upsert_channel_profile(&self, p: &ChannelProfile) -> rusqlite::Result<()> {
        let processing = p.processing.to_string();
        self.conn.execute(
            "INSERT INTO channel_profiles (channel, name, role, processing, locked, updated_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(channel) DO UPDATE SET
               name = excluded.name, role = excluded.role, processing = excluded.processing,
               locked = excluded.locked, updated_ms = excluded.updated_ms",
            params![p.channel as i64, p.name, p.role, processing, p.locked as i64, p.updated_ms as i64],
        )?;
        Ok(())
    }

    pub fn channel_profile(&self, channel: u8) -> rusqlite::Result<Option<ChannelProfile>> {
        let row: Option<(i64, String, String, String, i64, i64)> = self
            .conn
            .query_row(
                "SELECT channel, name, role, processing, locked, updated_ms FROM channel_profiles WHERE channel = ?1",
                params![channel as i64],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
            )
            .optional()?;
        Ok(row.map(|(ch, name, role, proc_json, locked, ms)| ChannelProfile {
            channel: ch as u8,
            name,
            role,
            processing: serde_json::from_str(&proc_json).unwrap_or(serde_json::Value::Null),
            locked: locked != 0,
            updated_ms: ms as u64,
        }))
    }

    pub fn delete_channel_profile(&self, channel: u8) -> rusqlite::Result<()> {
        self.conn.execute("DELETE FROM channel_profiles WHERE channel = ?1", params![channel as i64])?;
        Ok(())
    }

    // ---- Adjustment journal ------------------------------------------------

    pub fn log_adjustment(
        &self,
        applied_ms: u64,
        channel: Option<u8>,
        rule: &str,
        adj: &Adjustment,
    ) -> rusqlite::Result<i64> {
        let param = serde_json::to_string(&adj.param).unwrap_or_else(|_| "null".into());
        let risk = match adj.risk {
            Risk::Low => "low",
            Risk::Medium => "medium",
            Risk::High => "high",
        };
        self.conn.execute(
            "INSERT INTO adjustments
             (applied_ms, channel, rule, param, from_value, to_value, reason, expected_effect, confidence, risk)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                applied_ms as i64,
                channel.map(|c| c as i64),
                rule,
                param,
                adj.from as f64,
                adj.to as f64,
                adj.reason,
                adj.expected_effect,
                adj.confidence as f64,
                risk
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Record the verification engine's outcome for a logged adjustment.
    pub fn set_verification(&self, id: i64, verified_ms: u64, success: bool, note: &str) -> rusqlite::Result<bool> {
        let n = self.conn.execute(
            "UPDATE adjustments SET verified_ms = ?1, success = ?2, verification_note = ?3 WHERE id = ?4",
            params![verified_ms as i64, success as i64, note, id],
        )?;
        Ok(n > 0)
    }

    pub fn mark_reverted(&self, id: i64) -> rusqlite::Result<bool> {
        let n = self.conn.execute("UPDATE adjustments SET reverted = 1 WHERE id = ?1", params![id])?;
        Ok(n > 0)
    }

    pub fn adjustments(&self, limit: usize) -> rusqlite::Result<Vec<LoggedAdjustment>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, applied_ms, channel, rule, param, from_value, to_value, reason, expected_effect,
                    confidence, risk, verified_ms, success, verification_note, reverted
             FROM adjustments ORDER BY applied_ms DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], Self::map_adjustment)?;
        rows.collect()
    }

    pub fn adjustments_for_channel(&self, channel: u8, limit: usize) -> rusqlite::Result<Vec<LoggedAdjustment>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, applied_ms, channel, rule, param, from_value, to_value, reason, expected_effect,
                    confidence, risk, verified_ms, success, verification_note, reverted
             FROM adjustments WHERE channel = ?1 ORDER BY applied_ms DESC, id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![channel as i64, limit as i64], Self::map_adjustment)?;
        rows.collect()
    }

    fn map_adjustment(r: &rusqlite::Row<'_>) -> rusqlite::Result<LoggedAdjustment> {
        let param_json: String = r.get(4)?;
        let from: f64 = r.get(5)?;
        let to: f64 = r.get(6)?;
        let confidence: f64 = r.get(9)?;
        let risk_s: String = r.get(10)?;
        let verified_ms: Option<i64> = r.get(11)?;
        let success: Option<i64> = r.get(12)?;
        let note: Option<String> = r.get(13)?;
        let reverted: i64 = r.get(14)?;
        let param = serde_json::from_str(&param_json).unwrap_or(brain::Param::MasterDb);
        let risk = match risk_s.as_str() {
            "low" => Risk::Low,
            "high" => Risk::High,
            _ => Risk::Medium,
        };
        Ok(LoggedAdjustment {
            id: r.get(0)?,
            applied_ms: r.get::<_, i64>(1)? as u64,
            channel: r.get::<_, Option<i64>>(2)?.map(|c| c as u8),
            rule: r.get(3)?,
            adjustment: Adjustment {
                param,
                from: from as f32,
                to: to as f32,
                reason: r.get(7)?,
                expected_effect: r.get(8)?,
                confidence: confidence as f32,
                risk,
            },
            verification: verified_ms.map(|ms| Verification {
                verified_ms: ms as u64,
                success: success.unwrap_or(0) != 0,
                note: note.unwrap_or_default(),
            }),
            reverted: reverted != 0,
        })
    }

    // ---- Learning: per-rule outcome statistics -----------------------------

    /// Verified success rate per rule — used to tune confidence thresholds over time.
    pub fn rule_stats(&self) -> rusqlite::Result<Vec<RuleStats>> {
        let mut stmt = self.conn.prepare(
            "SELECT rule,
                    COUNT(*) AS applied,
                    SUM(CASE WHEN verified_ms IS NOT NULL THEN 1 ELSE 0 END) AS verified,
                    SUM(CASE WHEN success = 1 THEN 1 ELSE 0 END) AS successes
             FROM adjustments GROUP BY rule ORDER BY rule",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(RuleStats {
                rule: r.get(0)?,
                applied: r.get::<_, i64>(1)? as u64,
                verified: r.get::<_, Option<i64>>(2)?.unwrap_or(0) as u64,
                successes: r.get::<_, Option<i64>>(3)?.unwrap_or(0) as u64,
            })
        })?;
        rows.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brain::{Param, Risk};

    fn adj() -> Adjustment {
        Adjustment {
            param: Param::EqGain { channel: 1, band: 2 },
            from: 0.0,
            to: -2.5,
            reason: "test cut".into(),
            expected_effect: "less mud".into(),
            confidence: 0.8,
            risk: Risk::Low,
        }
    }

    #[test]
    fn snapshot_round_trip_returns_latest() {
        let s = Store::open_in_memory().unwrap();
        let a = serde_json::json!({"channels": [{"id": 1, "fader": -3.0}]});
        let b = serde_json::json!({"channels": [{"id": 1, "fader": -6.0}]});
        s.save_snapshot("show-1", 1_000, &a).unwrap();
        s.save_snapshot("show-1", 2_000, &b).unwrap();
        let (_, ms, data) = s.latest_snapshot("show-1").unwrap().expect("snapshot");
        assert_eq!(ms, 2_000);
        assert_eq!(data["channels"][0]["fader"], -6.0);
        assert!(s.latest_snapshot("nope").unwrap().is_none());
        let base = s.baseline_snapshot(500, &a).unwrap();
        assert!(base > 0);
        assert_eq!(s.latest_snapshot("baseline").unwrap().unwrap().2, a);
    }

    #[test]
    fn channel_profile_upsert_and_fetch() {
        let s = Store::open_in_memory().unwrap();
        let mut p = ChannelProfile {
            channel: 4,
            name: "Lead vocal".into(),
            role: "Vocal".into(),
            processing: serde_json::json!({"hpfHz": 100, "eqCutHz": 300}),
            locked: false,
            updated_ms: 100,
        };
        s.upsert_channel_profile(&p).unwrap();
        p.role = "Vocal".into();
        p.locked = true;
        p.updated_ms = 200;
        p.processing = serde_json::json!({"hpfHz": 110});
        s.upsert_channel_profile(&p).unwrap();
        let got = s.channel_profile(4).unwrap().unwrap();
        assert_eq!(got.locked, true);
        assert_eq!(got.updated_ms, 200);
        assert_eq!(got.processing["hpfHz"], 110);
        s.delete_channel_profile(4).unwrap();
        assert!(s.channel_profile(4).unwrap().is_none());
    }

    #[test]
    fn adjustment_journal_round_trip_with_verification() {
        let s = Store::open_in_memory().unwrap();
        let id = s.log_adjustment(5_000, Some(1), "vocal-mud", &adj()).unwrap();
        let rows = s.adjustments(10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, id);
        assert_eq!(rows[0].channel, Some(1));
        assert_eq!(rows[0].adjustment, adj());
        assert!(rows[0].verification.is_none());
        assert!(!rows[0].reverted);
        assert!(s.set_verification(id, 9_000, true, "mud 34% -> 21%").unwrap());
        let rows = s.adjustments(10).unwrap();
        let v = rows[0].verification.as_ref().unwrap();
        assert!(v.success);
        assert_eq!(v.verified_ms, 9_000);
        assert_eq!(v.note, "mud 34% -> 21%");
        assert!(s.mark_reverted(id).unwrap());
        assert!(s.adjustments(10).unwrap()[0].reverted);
        assert!(s.adjustments_for_channel(1, 10).unwrap().len() == 1);
        assert!(s.adjustments_for_channel(2, 10).unwrap().is_empty());
        assert!(!s.set_verification(9999, 0, true, "missing").unwrap());
    }

    #[test]
    fn rule_stats_count_applied_verified_and_successes() {
        let s = Store::open_in_memory().unwrap();
        let a = adj();
        let id1 = s.log_adjustment(1_000, Some(1), "vocal-mud", &a).unwrap();
        let id2 = s.log_adjustment(2_000, Some(1), "vocal-mud", &a).unwrap();
        let _id3 = s.log_adjustment(3_000, Some(1), "vocal-mud", &a).unwrap();
        s.log_adjustment(4_000, Some(2), "headroom", &a).unwrap();
        s.set_verification(id1, 1_500, true, "ok").unwrap();
        s.set_verification(id2, 2_500, false, "no change").unwrap();
        let stats = s.rule_stats().unwrap();
        let mud = stats.iter().find(|r| r.rule == "vocal-mud").unwrap();
        assert_eq!(mud.applied, 3);
        assert_eq!(mud.verified, 2);
        assert_eq!(mud.successes, 1);
        let hr = stats.iter().find(|r| r.rule == "headroom").unwrap();
        assert_eq!((hr.applied, hr.verified, hr.successes), (1, 0, 0));
        // We cannot tap success_rate directly from SQL; it is computed by callers.
        let _ = id1;
    }

    #[test]
    fn persists_across_reopen_on_disk() {
        let dir = std::env::temp_dir().join(format!("mixmaster-store-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.sqlite3");
        let path_s = path.to_str().unwrap().to_string();
        {
            let s = Store::open(&path_s).unwrap();
            s.save_snapshot("persisted", 42, &serde_json::json!({"ok": true})).unwrap();
        }
        {
            let s = Store::open(&path_s).unwrap();
            let (_, ms, data) = s.latest_snapshot("persisted").unwrap().unwrap();
            assert_eq!(ms, 42);
            assert_eq!(data["ok"], true);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
