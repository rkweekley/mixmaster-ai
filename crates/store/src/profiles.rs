//! Venue profiles, operator preferences, event log and backup/restore (spec §18/§19).
//!
//! Venue settings are never assumed to transfer between rooms: every venue is a
//! separate row, and `apply_venue_profile` only returns a copy of what was stored
//! — nothing is overwritten unless the caller explicitly upserts.

use crate::Store;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

pub const MIGRATION_V2: &str = r#"
CREATE TABLE IF NOT EXISTS venues (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT NOT NULL,
    room        TEXT NOT NULL DEFAULT '{}',
    pa          TEXT NOT NULL DEFAULT '{}',
    notes       TEXT NOT NULL DEFAULT '',
    created_ms  INTEGER NOT NULL,
    updated_ms  INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_venues_name ON venues(name);

CREATE TABLE IF NOT EXISTS settings (
    key         TEXT PRIMARY KEY,
    value       TEXT NOT NULL,
    updated_ms  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS event_log (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    ts_ms       INTEGER NOT NULL,
    level       TEXT NOT NULL,
    category    TEXT NOT NULL,
    message     TEXT NOT NULL,
    data        TEXT
);
CREATE INDEX IF NOT EXISTS idx_event_log_time ON event_log(ts_ms DESC);
"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VenueProfile {
    pub id: i64,
    pub name: String,
    /// Room dimensions, capacity, speaker and subwoofer positions, measurement mic.
    pub room: serde_json::Value,
    /// PA configuration and measurement results.
    pub pa: serde_json::Value,
    pub notes: String,
    pub created_ms: u64,
    pub updated_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventLogEntry {
    pub id: i64,
    pub ts_ms: u64,
    pub level: String,
    pub category: String,
    pub message: String,
    pub data: Option<serde_json::Value>,
}

impl Store {
    pub(crate) fn migrate_extras(&self) -> rusqlite::Result<()> {
        self.conn().execute_batch(MIGRATION_V2)?;
        self.conn().execute_batch(crate::singer::MIGRATION_V3)
    }

    // ---- Venue profiles ----------------------------------------------------

    /// Create or replace a venue by name. Existing row keeps its id and created_ms.
    pub fn upsert_venue(
        &self,
        name: &str,
        room: &serde_json::Value,
        pa: &serde_json::Value,
        notes: &str,
        now_ms: u64,
    ) -> rusqlite::Result<i64> {
        let room_s = room.to_string();
        let pa_s = pa.to_string();
        let existing: Option<(i64, i64)> = self
            .conn()
            .query_row("SELECT id, created_ms FROM venues WHERE name = ?1", params![name], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        if let Some((id, created)) = existing {
            self.conn().execute(
                "UPDATE venues SET room = ?1, pa = ?2, notes = ?3, updated_ms = ?4 WHERE id = ?5",
                params![room_s, pa_s, notes, now_ms as i64, id],
            )?;
            let _ = created;
            Ok(id)
        } else {
            self.conn().execute(
                "INSERT INTO venues (name, room, pa, notes, created_ms, updated_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![name, room_s, pa_s, notes, now_ms as i64, now_ms as i64],
            )?;
            Ok(self.conn().last_insert_rowid())
        }
    }

    pub fn venue_by_name(&self, name: &str) -> rusqlite::Result<Option<VenueProfile>> {
        let row = self.conn().query_row(
            "SELECT id, name, room, pa, notes, created_ms, updated_ms FROM venues WHERE name = ?1",
            params![name],
            map_venue,
        );
        match row {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn venues(&self) -> rusqlite::Result<Vec<VenueProfile>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, name, room, pa, notes, created_ms, updated_ms FROM venues ORDER BY name",
        )?;
        let rows = stmt.query_map([], map_venue)?;
        rows.collect()
    }

    pub fn delete_venue(&self, name: &str) -> rusqlite::Result<bool> {
        Ok(self.conn().execute("DELETE FROM venues WHERE name = ?1", params![name])? > 0)
    }

    // ---- Settings / operator preferences -----------------------------------

    pub fn set_setting(&self, key: &str, value: &serde_json::Value, now_ms: u64) -> rusqlite::Result<()> {
        self.conn().execute(
            "INSERT INTO settings (key, value, updated_ms) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_ms = excluded.updated_ms",
            params![key, value.to_string(), now_ms as i64],
        )?;
        Ok(())
    }

    pub fn setting(&self, key: &str) -> rusqlite::Result<Option<serde_json::Value>> {
        let raw: Option<String> = self
            .conn()
            .query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get(0))
            .optional()?;
        Ok(raw.map(|s| serde_json::from_str(&s).unwrap_or(serde_json::Value::Null)))
    }

    // ---- Event log ---------------------------------------------------------

    pub fn log_event(
        &self,
        ts_ms: u64,
        level: &str,
        category: &str,
        message: &str,
        data: Option<&serde_json::Value>,
    ) -> rusqlite::Result<i64> {
        self.conn().execute(
            "INSERT INTO event_log (ts_ms, level, category, message, data) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![ts_ms as i64, level, category, message, data.map(|d| d.to_string())],
        )?;
        Ok(self.conn().last_insert_rowid())
    }

    pub fn events(&self, limit: usize) -> rusqlite::Result<Vec<EventLogEntry>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, ts_ms, level, category, message, data FROM event_log ORDER BY ts_ms DESC, id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            let data_s: Option<String> = r.get(5)?;
            Ok(EventLogEntry {
                id: r.get(0)?,
                ts_ms: r.get::<_, i64>(1)? as u64,
                level: r.get(2)?,
                category: r.get(3)?,
                message: r.get(4)?,
                data: data_s.and_then(|s| serde_json::from_str(&s).ok()),
            })
        })?;
        rows.collect()
    }

    // ---- Backup / restore --------------------------------------------------

    /// Consistent online backup to a separate SQLite file.
    pub fn backup_to(&self, path: &str) -> rusqlite::Result<()> {
        // VACUUM INTO requires a quoted literal; escape single quotes.
        let escaped = path.replace('\'', "''");
        self.conn().execute_batch(&format!("VACUUM INTO '{escaped}'"))
    }

    /// Copy a backup file to a new database path after verifying it opens and
    /// passes SQLite's integrity check. Never touches an existing target.
    pub fn restore_from(backup_path: &str, target_path: &str) -> Result<(), String> {
        if std::path::Path::new(target_path).exists() {
            return Err(format!("refusing to overwrite existing database at {target_path}"));
        }
        let check = rusqlite::Connection::open(backup_path).map_err(|e| format!("open backup: {e}"))?;
        let ok: String = check
            .query_row("PRAGMA integrity_check", [], |r| r.get(0))
            .map_err(|e| format!("integrity check: {e}"))?;
        if ok != "ok" {
            return Err(format!("backup failed integrity_check: {ok}"));
        }
        let tables: i64 = check
            .query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table'", [], |r| r.get(0))
            .unwrap_or(0);
        if tables == 0 {
            return Err("backup contains no tables".into());
        }
        drop(check);
        std::fs::copy(backup_path, target_path).map_err(|e| format!("copy: {e}"))?;
        Ok(())
    }
}

fn map_venue(r: &rusqlite::Row<'_>) -> rusqlite::Result<VenueProfile> {
    let room_s: String = r.get(2)?;
    let pa_s: String = r.get(3)?;
    Ok(VenueProfile {
        id: r.get(0)?,
        name: r.get(1)?,
        room: serde_json::from_str(&room_s).unwrap_or(serde_json::Value::Null),
        pa: serde_json::from_str(&pa_s).unwrap_or(serde_json::Value::Null),
        notes: r.get(4)?,
        created_ms: r.get::<_, i64>(5)? as u64,
        updated_ms: r.get::<_, i64>(6)? as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    fn store() -> Store {
        let s = Store::open_in_memory().unwrap();
        s.migrate_extras().unwrap();
        s
    }

    #[test]
    fn venue_profiles_round_trip_and_update_in_place() {
        let s = store();
        let room = serde_json::json!({"lengthM": 14.0, "widthM": 9.0, "capacity": 180});
        let pa = serde_json::json!({"mains": "2x QSC K12", "subs": 1});
        let id = s.upsert_venue("Beverly Methodist", &room, &pa, "stage left outlet dead", 1_000).unwrap();
        let v = s.venue_by_name("Beverly Methodist").unwrap().unwrap();
        assert_eq!(v.id, id);
        assert_eq!(v.room["capacity"], 180);
        assert_eq!(v.pa["subs"], 1);
        assert_eq!(v.created_ms, 1_000);
        // Update keeps id, changes updated_ms and contents.
        let room2 = serde_json::json!({"lengthM": 14.0, "widthM": 9.0, "capacity": 200});
        let id2 = s.upsert_venue("Beverly Methodist", &room2, &pa, "new note", 2_000).unwrap();
        assert_eq!(id, id2);
        let v = s.venue_by_name("Beverly Methodist").unwrap().unwrap();
        assert_eq!(v.room["capacity"], 200);
        assert_eq!(v.created_ms, 1_000);
        assert_eq!(v.updated_ms, 2_000);
        // A second venue is independent and listed too.
        s.upsert_venue("The Barn", &serde_json::json!({}), &serde_json::json!({}), "", 3_000).unwrap();
        assert_eq!(s.venues().unwrap().len(), 2);
        assert!(s.venue_by_name("Nowhere").unwrap().is_none());
        assert!(s.delete_venue("The Barn").unwrap());
        assert!(!s.delete_venue("The Barn").unwrap());
    }

    #[test]
    fn settings_are_typed_json_values() {
        let s = store();
        s.set_setting("operator.mode", &serde_json::json!("assisted"), 10).unwrap();
        s.set_setting("safety.maxStepDb", &serde_json::json!(3.0), 10).unwrap();
        s.set_setting("operator.mode", &serde_json::json!("autonomous"), 20).unwrap();
        assert_eq!(s.setting("operator.mode").unwrap().unwrap(), "autonomous");
        assert_eq!(s.setting("safety.maxStepDb").unwrap().unwrap(), 3.0);
        assert!(s.setting("missing").unwrap().is_none());
    }

    #[test]
    fn events_are_ordered_newest_first_with_json_data() {
        let s = store();
        s.log_event(100, "info", "pipeline", "cycle complete", Some(&serde_json::json!({"mud": 0.31}))).unwrap();
        s.log_event(200, "warn", "safety", "denied fader move", None).unwrap();
        let evs = s.events(10).unwrap();
        assert_eq!(evs.len(), 2);
        assert_eq!(evs[0].ts_ms, 200);
        assert_eq!(evs[0].level, "warn");
        assert!(evs[0].data.is_none());
        assert_eq!(evs[1].data.as_ref().unwrap()["mud"], 0.31);
        assert_eq!(s.events(1).unwrap().len(), 1);
    }

    #[test]
    fn backup_and_restore_preserve_data_and_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("mm-backup-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("live.sqlite3");
        let bak = dir.join("backup.sqlite3");
        let dst = dir.join("restored.sqlite3");
        {
            let s = Store::open(src.to_str().unwrap()).unwrap();
            s.save_snapshot("show", 5, &serde_json::json!({"ok": true})).unwrap();
            s.backup_to(bak.to_str().unwrap()).unwrap();
        }
        Store::restore_from(bak.to_str().unwrap(), dst.to_str().unwrap()).unwrap();
        let restored = Store::open(dst.to_str().unwrap()).unwrap();
        assert_eq!(restored.latest_snapshot("show").unwrap().unwrap().2["ok"], true);
        // Second restore to the same target must be refused.
        let err = Store::restore_from(bak.to_str().unwrap(), dst.to_str().unwrap()).unwrap_err();
        assert!(err.contains("refusing to overwrite"));
        // A junk file fails integrity/table checks.
        let junk = dir.join("junk.sqlite3");
        std::fs::write(&junk, b"not a database").unwrap();
        assert!(Store::restore_from(junk.to_str().unwrap(), dir.join("x.sqlite3").to_str().unwrap()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
