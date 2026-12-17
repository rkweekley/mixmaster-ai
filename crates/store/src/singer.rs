//! Named, reusable singer profiles and per-channel apply undo snapshots.

use crate::Store;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

pub const MIGRATION_V3: &str = r#"
CREATE TABLE IF NOT EXISTS singer_profiles (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    name           TEXT NOT NULL UNIQUE,
    role           TEXT NOT NULL DEFAULT '',
    source_channel INTEGER NOT NULL,
    data           TEXT NOT NULL,
    created_ms     INTEGER NOT NULL,
    updated_ms     INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS singer_profile_undos (
    channel      INTEGER PRIMARY KEY,
    profile_name TEXT NOT NULL,
    data         TEXT NOT NULL,
    applied_ms   INTEGER NOT NULL
);
"#;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SingerProfile {
    pub id: i64,
    pub name: String,
    pub role: String,
    pub source_channel: i64,
    pub data: serde_json::Value,
    pub created_ms: u64,
    pub updated_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SingerUndo {
    pub channel: i64,
    pub profile_name: String,
    pub data: serde_json::Value,
    pub applied_ms: u64,
}

fn map_profile(r: &rusqlite::Row<'_>) -> rusqlite::Result<SingerProfile> {
    let data: String = r.get(4)?;
    Ok(SingerProfile {
        id: r.get(0)?,
        name: r.get(1)?,
        role: r.get(2)?,
        source_channel: r.get(3)?,
        data: serde_json::from_str(&data).unwrap_or_else(|_| serde_json::json!([])),
        created_ms: r.get::<_, i64>(5)? as u64,
        updated_ms: r.get::<_, i64>(6)? as u64,
    })
}

impl Store {
    pub fn upsert_singer_profile(
        &self,
        name: &str,
        role: &str,
        source_channel: i64,
        data: &serde_json::Value,
        now_ms: u64,
    ) -> rusqlite::Result<i64> {
        let data_s = data.to_string();
        let existing: Option<i64> = self
            .conn()
            .query_row("SELECT id FROM singer_profiles WHERE name = ?1", params![name], |r| r.get(0))
            .optional()?;
        if let Some(id) = existing {
            self.conn().execute(
                "UPDATE singer_profiles SET role = ?1, source_channel = ?2, data = ?3, updated_ms = ?4 WHERE id = ?5",
                params![role, source_channel, data_s, now_ms as i64, id],
            )?;
            Ok(id)
        } else {
            self.conn().execute(
                "INSERT INTO singer_profiles (name, role, source_channel, data, created_ms, updated_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![name, role, source_channel, data_s, now_ms as i64, now_ms as i64],
            )?;
            Ok(self.conn().last_insert_rowid())
        }
    }

    pub fn singer_profiles(&self) -> rusqlite::Result<Vec<SingerProfile>> {
        let mut stmt = self.conn().prepare(
            "SELECT id, name, role, source_channel, data, created_ms, updated_ms
             FROM singer_profiles ORDER BY name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], map_profile)?;
        rows.collect()
    }

    pub fn singer_profile(&self, id: i64) -> rusqlite::Result<Option<SingerProfile>> {
        match self.conn().query_row(
            "SELECT id, name, role, source_channel, data, created_ms, updated_ms
             FROM singer_profiles WHERE id = ?1",
            params![id],
            map_profile,
        ) {
            Ok(p) => Ok(Some(p)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn delete_singer_profile(&self, id: i64) -> rusqlite::Result<bool> {
        Ok(self.conn().execute("DELETE FROM singer_profiles WHERE id = ?1", params![id])? > 0)
    }

    pub fn save_singer_undo(
        &self,
        channel: i64,
        profile_name: &str,
        data: &serde_json::Value,
        now_ms: u64,
    ) -> rusqlite::Result<()> {
        self.conn().execute(
            "INSERT INTO singer_profile_undos (channel, profile_name, data, applied_ms)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(channel) DO UPDATE SET profile_name = excluded.profile_name,
                data = excluded.data, applied_ms = excluded.applied_ms",
            params![channel, profile_name, data.to_string(), now_ms as i64],
        )?;
        Ok(())
    }

    pub fn singer_undo(&self, channel: i64) -> rusqlite::Result<Option<SingerUndo>> {
        let row = self.conn().query_row(
            "SELECT channel, profile_name, data, applied_ms FROM singer_profile_undos WHERE channel = ?1",
            params![channel],
            |r| {
                let data: String = r.get(2)?;
                Ok(SingerUndo {
                    channel: r.get(0)?,
                    profile_name: r.get(1)?,
                    data: serde_json::from_str(&data).unwrap_or_else(|_| serde_json::json!([])),
                    applied_ms: r.get::<_, i64>(3)? as u64,
                })
            },
        );
        match row {
            Ok(u) => Ok(Some(u)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn clear_singer_undo(&self, channel: i64) -> rusqlite::Result<()> {
        self.conn()
            .execute("DELETE FROM singer_profile_undos WHERE channel = ?1", params![channel])?;
        Ok(())
    }
}
