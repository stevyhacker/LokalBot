use std::collections::HashMap;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension as _, Transaction, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::Result;
use crate::keys::KEY_LEN;
use crate::messages::Envelope;
use crate::records::{DAY, MEETING, TRANSCRIPT, str_field};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS records (
    kind TEXT NOT NULL,
    key TEXT NOT NULL,
    version INTEGER NOT NULL,
    seq INTEGER NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0,
    sort_key TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (kind, key)
);
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS ops (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    op_id TEXT NOT NULL UNIQUE,
    meeting_id TEXT NOT NULL,
    action_id TEXT NOT NULL,
    status TEXT NOT NULL,
    body TEXT NOT NULL,
    sent INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS action_overrides (
    meeting_id TEXT NOT NULL,
    action_id TEXT NOT NULL,
    status TEXT NOT NULL,
    op_id TEXT NOT NULL,
    PRIMARY KEY (meeting_id, action_id)
);
CREATE TABLE IF NOT EXISTS action_notes (
    meeting_id TEXT NOT NULL,
    action_id TEXT NOT NULL,
    requested_status TEXT NOT NULL,
    result TEXT NOT NULL,
    message TEXT,
    meeting_version INTEGER NOT NULL,
    at TEXT NOT NULL,
    PRIMARY KEY (meeting_id, action_id)
);
CREATE TABLE IF NOT EXISTS review_op_failures (
    op_id TEXT PRIMARY KEY,
    op_type TEXT NOT NULL,
    dedup_key TEXT NOT NULL,
    body TEXT NOT NULL,
    result TEXT NOT NULL,
    message TEXT,
    failed_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS questions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    request_id TEXT NOT NULL UNIQUE,
    request TEXT NOT NULL,
    queued_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ask_history (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    request_id TEXT NOT NULL,
    request TEXT NOT NULL,
    result TEXT NOT NULL,
    answered_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS recordings (
    id TEXT PRIMARY KEY,
    title TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL,
    started_at TEXT NOT NULL,
    duration_seconds REAL,
    byte_count INTEGER NOT NULL DEFAULT 0,
    sent_bytes INTEGER NOT NULL DEFAULT 0,
    message TEXT,
    uploaded_at TEXT
);
CREATE TABLE IF NOT EXISTS doc_meta (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    record_kind TEXT NOT NULL,
    record_key TEXT NOT NULL,
    field TEXT NOT NULL,
    meeting_id TEXT,
    at REAL,
    date TEXT
);
CREATE INDEX IF NOT EXISTS doc_meta_record ON doc_meta(record_kind, record_key);
CREATE VIRTUAL TABLE IF NOT EXISTS docs USING fts5(text, tokenize = 'unicode61 remove_diacritics 2');
";

const CURSOR: &str = "cursor";
const SAMPLE: &str = "sample";
const PAIRING: &str = "pairing";
const LAST_SYNC_AT: &str = "last_sync_at";
const LAST_ADDRESS: &str = "last_address";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Pairing {
    pub mac_name: String,
    pub mac_key: String,
    pub addresses: Vec<String>,
    pub port: u16,
    pub paired_at: String,
}

impl Pairing {
    pub fn mac_key(&self) -> Result<[u8; KEY_LEN]> {
        crate::keys::key_array(
            &crate::keys::b64url_decode(&self.mac_key)?,
            "computer's key",
        )
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RecordingRow {
    pub id: String,
    pub title: String,
    pub state: String,
    pub started_at: String,
    pub duration_seconds: Option<f64>,
    pub byte_count: u64,
    pub sent_bytes: u64,
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReviewOpFailureRow {
    pub op_id: String,
    pub op_type: String,
    pub dedup_key: String,
    pub body_json: String,
    pub result: String,
    pub message: Option<String>,
    pub failed_at: String,
}

pub(crate) const RECORDING_ACTIVE: &str = "recording";
pub(crate) const RECORDING_WAITING: &str = "waiting";
pub(crate) const RECORDING_FAILED: &str = "failed";
pub(crate) const RECORDING_UPLOADED: &str = "uploaded";

const RECORDING_COLUMNS: &str =
    "id, title, state, started_at, duration_seconds, byte_count, sent_bytes, message";

fn recording_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RecordingRow> {
    Ok(RecordingRow {
        id: row.get(0)?,
        title: row.get(1)?,
        state: row.get(2)?,
        started_at: row.get(3)?,
        duration_seconds: row.get(4)?,
        byte_count: row.get::<_, i64>(5)? as u64,
        sent_bytes: row.get::<_, i64>(6)? as u64,
        message: row.get(7)?,
    })
}

pub(crate) struct QueuedOp {
    pub op_id: String,
    pub body: Value,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ActionState {
    pub pending_status: Option<String>,
    pub note: Option<Value>,
}

#[derive(Default)]
pub(crate) struct Applied {
    pub received: u32,
    pub deleted: u32,
}

pub(crate) struct ClientStore {
    pub(super) db: Connection,
}

impl ClientStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA secure_delete=ON;",
        )?;
        db.execute_batch(SCHEMA)?;
        Ok(Self { db })
    }

    fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn pairing(&self) -> Result<Option<Pairing>> {
        Ok(self
            .meta(PAIRING)?
            .and_then(|json| serde_json::from_str(&json).ok()))
    }

    pub fn set_pairing(&self, pairing: &Pairing) -> Result<()> {
        self.set_meta(
            PAIRING,
            &serde_json::to_string(pairing).expect("pairing serialises"),
        )
    }

    pub fn cursor(&self) -> Result<u64> {
        Ok(self.meta(CURSOR)?.and_then(|v| v.parse().ok()).unwrap_or(0))
    }

    pub fn set_cursor(&self, cursor: u64) -> Result<()> {
        self.set_meta(CURSOR, &cursor.to_string())
    }

    pub fn is_sample(&self) -> Result<bool> {
        Ok(self.meta(SAMPLE)?.as_deref() == Some("1"))
    }

    pub fn set_sample(&self) -> Result<()> {
        self.set_meta(SAMPLE, "1")
    }

    pub fn last_sync(&self) -> Result<(Option<String>, Option<String>)> {
        Ok((self.meta(LAST_SYNC_AT)?, self.meta(LAST_ADDRESS)?))
    }

    pub fn record_sync(&self, at: &str, address: &str) -> Result<()> {
        self.set_meta(LAST_SYNC_AT, at)?;
        self.set_meta(LAST_ADDRESS, address)
    }

    pub fn set_last_address(&self, address: &str) -> Result<()> {
        self.set_meta(LAST_ADDRESS, address)
    }

    pub fn wipe(&self) -> Result<()> {
        self.db.execute("DELETE FROM recordings", [])?;
        self.wipe_library()
    }

    pub fn wipe_library(&self) -> Result<()> {
        self.db.execute_batch(
            "BEGIN;
             DELETE FROM records; DELETE FROM meta; DELETE FROM ops; DELETE FROM action_overrides;
             DELETE FROM action_notes; DELETE FROM review_op_failures; DELETE FROM questions; DELETE FROM ask_history;
             DELETE FROM doc_meta; DELETE FROM docs;
             COMMIT;",
        )?;
        self.db
            .execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    pub fn insert_recording(&self, id: &str, title: &str, started_at: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO recordings (id, title, state, started_at) VALUES (?1, ?2, ?3, ?4)",
            params![id, title, RECORDING_ACTIVE, started_at],
        )?;
        Ok(())
    }

    pub fn recording(&self, id: &str) -> Result<Option<RecordingRow>> {
        Ok(self
            .db
            .query_row(
                &format!("SELECT {RECORDING_COLUMNS} FROM recordings WHERE id = ?1"),
                [id],
                recording_row,
            )
            .optional()?)
    }

    pub fn recordings(&self, prune_before: &str) -> Result<Vec<RecordingRow>> {
        self.db.execute(
            "DELETE FROM recordings WHERE state = ?1 AND (uploaded_at < ?2 OR lower(id) IN \
             (SELECT lower(key) FROM records WHERE kind = 'meeting' AND deleted = 0))",
            params![RECORDING_UPLOADED, prune_before],
        )?;
        self.recordings_where("1 = 1", "started_at DESC")
    }

    pub fn recordings_waiting(&self) -> Result<Vec<RecordingRow>> {
        self.recordings_where(&format!("state = '{RECORDING_WAITING}'"), "started_at ASC")
    }

    pub fn recordings_active(&self) -> Result<Vec<RecordingRow>> {
        self.recordings_where(&format!("state = '{RECORDING_ACTIVE}'"), "started_at ASC")
    }

    fn recordings_where(&self, filter: &str, order: &str) -> Result<Vec<RecordingRow>> {
        let mut statement = self.db.prepare(&format!(
            "SELECT {RECORDING_COLUMNS} FROM recordings WHERE {filter} ORDER BY {order}"
        ))?;
        let rows = statement
            .query_map([], recording_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn finish_recording(
        &self,
        id: &str,
        duration_seconds: Option<f64>,
        byte_count: u64,
    ) -> Result<()> {
        self.db.execute(
            "UPDATE recordings SET state = ?2, duration_seconds = ?3, byte_count = ?4 WHERE id = ?1",
            params![id, RECORDING_WAITING, duration_seconds, byte_count as i64],
        )?;
        Ok(())
    }

    pub fn delete_recording(&self, id: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM recordings WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn set_recording_title(&self, id: &str, title: &str) -> Result<()> {
        self.db.execute(
            "UPDATE recordings SET title = ?2 WHERE id = ?1",
            params![id, title],
        )?;
        Ok(())
    }

    pub fn set_recording_progress(&self, id: &str, sent_bytes: u64, byte_count: u64) -> Result<()> {
        self.db.execute(
            "UPDATE recordings SET sent_bytes = ?2, byte_count = ?3 WHERE id = ?1",
            params![id, sent_bytes as i64, byte_count as i64],
        )?;
        Ok(())
    }

    pub fn set_recording_message(&self, id: &str, message: Option<&str>) -> Result<()> {
        self.db.execute(
            "UPDATE recordings SET message = ?2 WHERE id = ?1",
            params![id, message],
        )?;
        Ok(())
    }

    pub fn fail_recording(&self, id: &str, message: Option<&str>) -> Result<()> {
        self.db.execute(
            "UPDATE recordings SET state = ?2, message = ?3 WHERE id = ?1",
            params![id, RECORDING_FAILED, message],
        )?;
        Ok(())
    }

    pub fn retry_recording(&self, id: &str) -> Result<()> {
        self.db.execute(
            "UPDATE recordings SET state = ?2, message = NULL, sent_bytes = 0 WHERE id = ?1 AND state = ?3",
            params![id, RECORDING_WAITING, RECORDING_FAILED],
        )?;
        Ok(())
    }

    pub fn mark_recording_uploaded(&self, id: &str, now: &str) -> Result<()> {
        self.db.execute(
            "UPDATE recordings SET state = ?2, message = NULL, sent_bytes = byte_count, uploaded_at = ?3 WHERE id = ?1",
            params![id, RECORDING_UPLOADED, now],
        )?;
        Ok(())
    }

    pub fn apply(&mut self, items: &[Envelope]) -> Result<Applied> {
        let tx = self.db.transaction()?;
        let mut applied = Applied::default();
        for envelope in items {
            if upsert(&tx, envelope)? {
                if envelope.deleted {
                    applied.deleted += 1;
                } else {
                    applied.received += 1;
                }
            }
        }
        tx.commit()?;
        Ok(applied)
    }

    pub fn body(&self, kind: &str, key: &str) -> Result<Option<Value>> {
        let body: Option<String> = self
            .db
            .query_row(
                "SELECT body FROM records WHERE kind = ?1 AND key = ?2 AND deleted = 0",
                params![kind, key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(body.and_then(|body| serde_json::from_str(&body).ok()))
    }

    pub fn version(&self, kind: &str, key: &str) -> Result<Option<u64>> {
        let version: Option<i64> = self
            .db
            .query_row(
                "SELECT version FROM records WHERE kind = ?1 AND key = ?2",
                params![kind, key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(version.map(|v| v as u64))
    }

    pub fn bodies(&self, kind: &str, order_by: &str) -> Result<Vec<(String, Value)>> {
        let mut statement = self.db.prepare(&format!(
            "SELECT key, body FROM records WHERE kind = ?1 AND deleted = 0 ORDER BY {order_by}"
        ))?;
        let rows = statement
            .query_map([kind], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(key, body)| serde_json::from_str(&body).ok().map(|body| (key, body)))
            .collect())
    }

    pub fn bodies_matching(
        &self,
        kind: &str,
        condition: &str,
        values: &[&dyn rusqlite::ToSql],
        order_by: &str,
        limit: u32,
    ) -> Result<Vec<(String, Value)>> {
        let mut statement = self.db.prepare(&format!(
            "SELECT key, body FROM records WHERE kind = ?1 AND deleted = 0 AND ({condition}) \
             ORDER BY {order_by} LIMIT ?2"
        ))?;
        let limit = if limit == 0 { -1 } else { i64::from(limit) };
        let mut bound: Vec<&dyn rusqlite::ToSql> = vec![&kind, &limit];
        bound.extend_from_slice(values);
        let rows = statement
            .query_map(bound.as_slice(), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(key, body)| serde_json::from_str(&body).ok().map(|body| (key, body)))
            .collect())
    }

    pub fn replace_body(&self, kind: &str, key: &str, body: &Value) -> Result<()> {
        self.db.execute(
            "UPDATE records SET body = ?3 WHERE kind = ?1 AND key = ?2",
            params![kind, key, body.to_string()],
        )?;
        Ok(())
    }

    pub fn queue_op(
        &mut self,
        meeting_id: &str,
        action_id: &str,
        status: &str,
        op: &Value,
        now: &str,
    ) -> Result<()> {
        let op_id = str_field(op, "opId").unwrap_or_default();
        let tx = self.db.transaction()?;
        tx.execute(
            "DELETE FROM ops WHERE meeting_id = ?1 AND action_id = ?2 AND sent = 0",
            params![meeting_id, action_id],
        )?;
        tx.execute(
            "INSERT INTO ops (op_id, meeting_id, action_id, status, body, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![op_id, meeting_id, action_id, status, op.to_string(), now],
        )?;
        tx.execute(
            "INSERT INTO action_overrides (meeting_id, action_id, status, op_id) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(meeting_id, action_id) DO UPDATE SET status = excluded.status, op_id = excluded.op_id",
            params![meeting_id, action_id, status, op_id],
        )?;
        tx.execute(
            "DELETE FROM action_notes WHERE meeting_id = ?1 AND action_id = ?2",
            params![meeting_id, action_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn queue_review_op(
        &mut self,
        op_type: &str,
        dedup_key: &str,
        op: &Value,
        now: &str,
    ) -> Result<()> {
        let op_id = str_field(op, "opId").unwrap_or_default();
        let scope_key = format!("review:{op_type}");
        let mut merged = op.clone();
        let tx = self.db.transaction()?;
        if op_type == "review.updateFollowUp" {
            let previous: Option<String> = tx
                .query_row(
                    "SELECT body FROM ops WHERE meeting_id = ?1 AND action_id = ?2 AND sent = 0 ORDER BY id DESC LIMIT 1",
                    params![scope_key, dedup_key],
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(prev_raw) = previous
                && let Ok(Value::Object(prev_obj)) = serde_json::from_str::<Value>(&prev_raw)
                && let Some(new_obj) = merged.as_object_mut()
            {
                for field in ["status", "note"] {
                    let missing_or_null = new_obj.get(field).is_none_or(Value::is_null);
                    if missing_or_null
                        && let Some(prev_val) = prev_obj.get(field)
                        && !prev_val.is_null()
                    {
                        new_obj.insert(field.into(), prev_val.clone());
                    }
                }
            }
        }
        tx.execute(
            "DELETE FROM ops WHERE meeting_id = ?1 AND action_id = ?2 AND sent = 0",
            params![scope_key, dedup_key],
        )?;
        tx.execute(
            "DELETE FROM review_op_failures WHERE op_type = ?1 AND dedup_key = ?2",
            params![op_type, dedup_key],
        )?;
        tx.execute(
            "INSERT INTO ops (op_id, meeting_id, action_id, status, body, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![op_id, scope_key, dedup_key, op_type, merged.to_string(), now],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn take_ops_for_sending(&self) -> Result<Vec<QueuedOp>> {
        let mut statement = self.db.prepare("SELECT op_id, body FROM ops ORDER BY id")?;
        let ops = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        self.db.execute("UPDATE ops SET sent = 1", [])?;
        Ok(ops
            .into_iter()
            .filter_map(|(op_id, body)| {
                serde_json::from_str(&body)
                    .ok()
                    .map(|body| QueuedOp { op_id, body })
            })
            .collect())
    }

    pub fn pending_op_count(&self) -> Result<u32> {
        let count: i64 = self
            .db
            .query_row("SELECT COUNT(*) FROM ops", [], |row| row.get(0))?;
        Ok(count as u32)
    }

    pub fn finish_op(
        &mut self,
        op_id: &str,
        result: &str,
        message: Option<&str>,
        now: &str,
    ) -> Result<()> {
        let op: Option<(String, String, String, String)> = self
            .db
            .query_row(
                "SELECT meeting_id, action_id, status, body FROM ops WHERE op_id = ?1",
                [op_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((meeting_id, action_id, requested, body)) = op else {
            return Ok(());
        };
        let meeting_version = self.version(MEETING, &meeting_id)?.unwrap_or(0) as i64;
        let tx = self.db.transaction()?;
        tx.execute("DELETE FROM ops WHERE op_id = ?1", [op_id])?;
        if let Some(op_type) = meeting_id.strip_prefix("review:") {
            tx.execute(
                "DELETE FROM review_op_failures WHERE op_id = ?1 OR (op_type = ?2 AND dedup_key = ?3)",
                params![op_id, op_type, action_id],
            )?;
            if result != "applied" {
                tx.execute(
                    "INSERT OR REPLACE INTO review_op_failures \
                     (op_id, op_type, dedup_key, body, result, message, failed_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![op_id, op_type, action_id, body, result, message, now],
                )?;
            }
        } else {
            tx.execute(
                "DELETE FROM action_overrides WHERE meeting_id = ?1 AND action_id = ?2 AND op_id = ?3",
                params![meeting_id, action_id, op_id],
            )?;
            if result != "applied" {
                tx.execute(
                    "INSERT OR REPLACE INTO action_notes \
                     (meeting_id, action_id, requested_status, result, message, meeting_version, at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![
                        meeting_id,
                        action_id,
                        requested,
                        result,
                        message,
                        meeting_version,
                        now
                    ],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn failed_review_ops(&self) -> Result<Vec<ReviewOpFailureRow>> {
        let mut statement = self.db.prepare(
            "SELECT op_id, op_type, dedup_key, body, result, message, failed_at \
             FROM review_op_failures ORDER BY failed_at DESC",
        )?;
        let rows = statement
            .query_map([], |row| {
                Ok(ReviewOpFailureRow {
                    op_id: row.get(0)?,
                    op_type: row.get(1)?,
                    dedup_key: row.get(2)?,
                    body_json: row.get(3)?,
                    result: row.get(4)?,
                    message: row.get(5)?,
                    failed_at: row.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn retry_failed_review_op(
        &mut self,
        op_id: &str,
        new_op_id: &str,
        now: &str,
    ) -> Result<bool> {
        let row: Option<(String, String, String)> = self
            .db
            .query_row(
                "SELECT op_type, dedup_key, body FROM review_op_failures WHERE op_id = ?1",
                [op_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let Some((op_type, dedup_key, body_raw)) = row else {
            return Ok(false);
        };
        let mut body: Value = serde_json::from_str(&body_raw).map_err(|e| {
            crate::error::SyncError::invalid(format!("Invalid stored review op: {e}"))
        })?;
        let scope_key = format!("review:{op_type}");
        let tx = self.db.transaction()?;
        let existing_unsent: Option<String> = tx
            .query_row(
                "SELECT body FROM ops WHERE meeting_id = ?1 AND action_id = ?2 AND sent = 0 ORDER BY id DESC LIMIT 1",
                params![scope_key, dedup_key],
                |row| row.get(0),
            )
            .optional()?;
        tx.execute("DELETE FROM review_op_failures WHERE op_id = ?1", [op_id])?;
        if let Some(newer_raw) = existing_unsent {
            if op_type == "review.updateFollowUp"
                && let Ok(Value::Object(newer_obj)) = serde_json::from_str::<Value>(&newer_raw)
                && let Some(failed_obj) = body.as_object_mut()
            {
                for field in ["status", "note"] {
                    if let Some(newer_val) = newer_obj.get(field)
                        && !newer_val.is_null()
                    {
                        failed_obj.insert(field.into(), newer_val.clone());
                    }
                }
                failed_obj.insert("opId".into(), Value::String(new_op_id.to_owned()));
                failed_obj.insert("at".into(), Value::String(now.to_owned()));
                tx.execute(
                    "DELETE FROM ops WHERE meeting_id = ?1 AND action_id = ?2 AND sent = 0",
                    params![scope_key, dedup_key],
                )?;
                tx.execute(
                    "INSERT INTO ops (op_id, meeting_id, action_id, status, body, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![new_op_id, scope_key, dedup_key, op_type, body.to_string(), now],
                )?;
            }
        } else {
            if let Some(obj) = body.as_object_mut() {
                obj.insert("opId".into(), Value::String(new_op_id.to_owned()));
                obj.insert("at".into(), Value::String(now.to_owned()));
            }
            tx.execute(
                "INSERT INTO ops (op_id, meeting_id, action_id, status, body, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![new_op_id, scope_key, dedup_key, op_type, body.to_string(), now],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub fn discard_failed_review_op(&mut self, op_id: &str) -> Result<bool> {
        let deleted = self
            .db
            .execute("DELETE FROM review_op_failures WHERE op_id = ?1", [op_id])?;
        Ok(deleted > 0)
    }

    pub fn action_states(&self) -> Result<HashMap<(String, String), ActionState>> {
        let mut states: HashMap<(String, String), ActionState> = HashMap::new();
        let mut statement = self
            .db
            .prepare("SELECT meeting_id, action_id, status FROM action_overrides")?;
        for row in statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })? {
            let (meeting, action, status) = row?;
            states.entry((meeting, action)).or_default().pending_status = Some(status);
        }
        let mut statement = self.db.prepare(
            "SELECT meeting_id, action_id, requested_status, result, message, at FROM action_notes",
        )?;
        for row in statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
            ))
        })? {
            let (meeting, action, requested, result, message, at) = row?;
            let mut note =
                serde_json::json!({ "status": result, "requestedStatus": requested, "at": at });
            if let Some(message) = message {
                note["message"] = Value::String(message);
            }
            states.entry((meeting, action)).or_default().note = Some(note);
        }
        Ok(states)
    }

    pub fn queue_question(&self, request_id: &str, request: &Value, now: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO questions (request_id, request, queued_at) VALUES (?1, ?2, ?3) \
             ON CONFLICT(request_id) DO UPDATE SET request = excluded.request",
            params![request_id, request.to_string(), now],
        )?;
        Ok(())
    }

    pub fn queued_questions(&self) -> Result<Vec<String>> {
        let mut statement = self
            .db
            .prepare("SELECT request FROM questions ORDER BY id")?;
        let questions = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(questions)
    }

    pub fn save_answer(
        &self,
        request_id: &str,
        request: &Value,
        result: &Value,
        now: &str,
    ) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO ask_history (request_id, request, result, answered_at) \
             SELECT ?1, ?2, ?3, ?4 WHERE NOT EXISTS (SELECT 1 FROM ask_history WHERE request_id = ?1)",
            params![request_id, request.to_string(), result.to_string(), now],
        )?;
        tx.execute("DELETE FROM questions WHERE request_id = ?1", [request_id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn ask_history(&self, limit: u32) -> Result<Vec<String>> {
        let limit = if limit == 0 { -1 } else { i64::from(limit) };
        let mut statement = self
            .db
            .prepare("SELECT request, result FROM ask_history ORDER BY id DESC LIMIT ?1")?;
        let rows = statement
            .query_map([limit], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows
            .into_iter()
            .map(|(request, result)| {
                let request: Value = serde_json::from_str(&request).unwrap_or(Value::Null);
                let result: Value = serde_json::from_str(&result).unwrap_or(Value::Null);
                serde_json::json!({ "request": request, "result": result }).to_string()
            })
            .collect())
    }
}

fn upsert(tx: &Transaction<'_>, envelope: &Envelope) -> Result<bool> {
    let stored: Option<i64> = tx
        .query_row(
            "SELECT version FROM records WHERE kind = ?1 AND key = ?2",
            params![envelope.kind, envelope.key],
            |row| row.get(0),
        )
        .optional()?;
    if stored.is_some_and(|version| version as u64 >= envelope.version) {
        return Ok(false);
    }
    let body = if envelope.deleted {
        Value::Object(Default::default())
    } else {
        envelope.body.clone()
    };
    tx.execute(
        "INSERT INTO records (kind, key, version, seq, deleted, sort_key, body) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         ON CONFLICT(kind, key) DO UPDATE SET version = excluded.version, seq = excluded.seq, \
         deleted = excluded.deleted, sort_key = excluded.sort_key, body = excluded.body",
        params![
            envelope.kind,
            envelope.key,
            envelope.version as i64,
            envelope.seq as i64,
            envelope.deleted,
            envelope.sort_key,
            body.to_string()
        ],
    )?;
    super::search::reindex(
        tx,
        &envelope.kind,
        &envelope.key,
        (!envelope.deleted).then_some(&body),
    )?;
    if envelope.kind == MEETING {
        settle_actions(
            tx,
            &envelope.key,
            envelope.version,
            (!envelope.deleted).then_some(&body),
        )?;
    }
    Ok(true)
}

fn settle_actions(
    tx: &Transaction<'_>,
    meeting_id: &str,
    version: u64,
    body: Option<&Value>,
) -> Result<()> {
    tx.execute(
        "DELETE FROM action_notes WHERE meeting_id = ?1 AND meeting_version < ?2",
        params![meeting_id, version as i64],
    )?;
    let Some(body) = body else {
        tx.execute(
            "DELETE FROM action_overrides WHERE meeting_id = ?1",
            [meeting_id],
        )?;
        return Ok(());
    };
    let statuses: HashMap<&str, &str> = body
        .get("actions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|action| Some((str_field(action, "id")?, str_field(action, "status")?)))
        .collect();
    let mut statement =
        tx.prepare("SELECT action_id, status FROM action_overrides WHERE meeting_id = ?1")?;
    let overrides = statement
        .query_map([meeting_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (action_id, status) in overrides {
        if statuses.get(action_id.as_str()) == Some(&status.as_str()) {
            tx.execute(
                "DELETE FROM action_overrides WHERE meeting_id = ?1 AND action_id = ?2",
                params![meeting_id, action_id],
            )?;
        }
    }
    Ok(())
}

pub(crate) fn is_indexed(kind: &str) -> bool {
    matches!(kind, MEETING | TRANSCRIPT | DAY)
}
