use std::path::Path;

use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::Value;

use super::PairedDevice;
use super::resume::{CatchUp, ChangedKey, Position, Resume};
use crate::error::Result;
use crate::keys;
use crate::messages::Envelope;
use crate::records::{
    self, DAY, MANIFEST, MANIFEST_KEY, MEETING, TRANSCRIPT, canonical_json, content_hash, str_field,
};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS records (
    kind TEXT NOT NULL,
    key TEXT NOT NULL,
    version INTEGER NOT NULL,
    seq INTEGER NOT NULL,
    deleted INTEGER NOT NULL DEFAULT 0,
    sort_key TEXT NOT NULL,
    body TEXT NOT NULL,
    body_hash TEXT NOT NULL,
    PRIMARY KEY (kind, key)
);
CREATE INDEX IF NOT EXISTS records_seq ON records(seq);
CREATE TABLE IF NOT EXISTS counters (name TEXT PRIMARY KEY, value INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS devices (
    device_id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    platform TEXT NOT NULL,
    public_key BLOB NOT NULL UNIQUE,
    paired_at TEXT NOT NULL,
    last_seen_at TEXT,
    last_address TEXT
);
CREATE TABLE IF NOT EXISTS revoked_keys (
    public_key BLOB PRIMARY KEY,
    device_id TEXT NOT NULL,
    revoked_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS received_uploads (
    upload_id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL,
    meeting_id TEXT,
    received_at TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS sync_pairings (
    pairing_id INTEGER PRIMARY KEY AUTOINCREMENT,
    device_id TEXT NOT NULL UNIQUE,
    snapshot INTEGER
);
CREATE TRIGGER IF NOT EXISTS forget_sync_pairing AFTER DELETE ON devices
BEGIN
    DELETE FROM sync_pairings WHERE device_id = OLD.device_id;
END;
INSERT INTO sync_pairings (device_id, snapshot)
    SELECT device_id, 0 FROM devices
    WHERE NOT EXISTS (SELECT 1 FROM sync_pairings WHERE device_id = devices.device_id);
CREATE TABLE IF NOT EXISTS sync_snapshots (
    seq INTEGER PRIMARY KEY,
    mark TEXT NOT NULL,
    record_order TEXT NOT NULL
);
";

pub(crate) const KEPT_SNAPSHOTS: i64 = 64;

fn record_order() -> String {
    records::KINDS.join(",")
}

#[derive(Clone, Debug)]
pub(crate) struct DeviceRow {
    pub pairing_id: i64,
    pub device_id: String,
    pub name: String,
    pub platform: String,
}

pub(crate) struct HostStore {
    db: Connection,
}

impl HostStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let db = Connection::open(path)?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA secure_delete=ON;",
        )?;
        let tx = db.unchecked_transaction()?;
        tx.execute_batch(SCHEMA)?;
        tx.commit()?;
        let mut store = Self { db };
        for kind in records::REMOVED_KINDS {
            for key in store.record_keys(kind)? {
                store.remove(kind, &key)?;
            }
        }
        Ok(store)
    }

    pub fn current_seq(&self) -> Result<u64> {
        let seq: Option<i64> = self
            .db
            .query_row("SELECT value FROM counters WHERE name = 'seq'", [], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(seq.unwrap_or(0) as u64)
    }

    fn next_seq(&self) -> Result<u64> {
        let seq = self.current_seq()? + 1;
        self.db.execute(
            "INSERT INTO counters (name, value) VALUES ('seq', ?1) \
             ON CONFLICT(name) DO UPDATE SET value = excluded.value",
            [seq as i64],
        )?;
        Ok(seq)
    }

    pub fn publish(
        &mut self,
        kind: &str,
        key: &str,
        body: &Value,
        now: &str,
    ) -> Result<Option<u64>> {
        let canonical = canonical_json(body);
        let hash = content_hash(&canonical);
        let existing: Option<(i64, bool, String)> = self
            .db
            .query_row(
                "SELECT version, deleted, body_hash FROM records WHERE kind = ?1 AND key = ?2",
                params![kind, key],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        if let Some((_, false, ref stored)) = existing
            && *stored == hash
        {
            return Ok(None);
        }
        let version = existing.map_or(1, |(version, ..)| version + 1);
        let sort_key = self.sort_key(kind, key, body, now)?;
        let tx = self.db.unchecked_transaction()?;
        let seq = self.next_seq()?;
        tx.execute(
            "INSERT INTO records (kind, key, version, seq, deleted, sort_key, body, body_hash) \
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?7) \
             ON CONFLICT(kind, key) DO UPDATE SET version = excluded.version, seq = excluded.seq, \
             deleted = 0, sort_key = excluded.sort_key, body = excluded.body, body_hash = excluded.body_hash",
            params![kind, key, version, seq as i64, sort_key, canonical, hash],
        )?;
        tx.commit()?;
        Ok(Some(seq))
    }

    fn sort_key(&self, kind: &str, key: &str, body: &Value, now: &str) -> Result<String> {
        let derived = match kind {
            MEETING => str_field(body, "startedAt").map(str::to_owned),
            DAY => Some(str_field(body, "date").unwrap_or(key).to_owned()),
            TRANSCRIPT => {
                let meeting_id = str_field(body, "meetingId").unwrap_or(key);
                let meeting: Option<String> = self
                    .db
                    .query_row(
                        "SELECT body FROM records WHERE kind = ?1 AND key = ?2 AND deleted = 0",
                        params![MEETING, meeting_id],
                        |row| row.get(0),
                    )
                    .optional()?;
                meeting
                    .and_then(|body| serde_json::from_str::<Value>(&body).ok())
                    .and_then(|body| str_field(&body, "startedAt").map(str::to_owned))
            }
            _ => None,
        };
        Ok(derived.unwrap_or_else(|| now.to_owned()))
    }

    pub fn remove(&mut self, kind: &str, key: &str) -> Result<Option<u64>> {
        let version: Option<i64> = self
            .db
            .query_row(
                "SELECT version FROM records WHERE kind = ?1 AND key = ?2 AND deleted = 0",
                params![kind, key],
                |row| row.get(0),
            )
            .optional()?;
        let Some(version) = version else {
            return Ok(None);
        };
        let empty = canonical_json(&Value::Object(Default::default()));
        let tx = self.db.unchecked_transaction()?;
        let seq = self.next_seq()?;
        tx.execute(
            "UPDATE records SET version = ?3, seq = ?4, deleted = 1, body = ?5, body_hash = ?6 \
             WHERE kind = ?1 AND key = ?2",
            params![
                kind,
                key,
                version + 1,
                seq as i64,
                empty,
                content_hash(&empty)
            ],
        )?;
        tx.commit()?;
        Ok(Some(seq))
    }

    pub fn record_keys(&self, kind: &str) -> Result<Vec<String>> {
        let mut statement = self
            .db
            .prepare("SELECT key FROM records WHERE kind = ?1 AND deleted = 0 ORDER BY key")?;
        let keys = statement
            .query_map([kind], |row| row.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(keys)
    }

    pub fn manifest(&self) -> Result<Option<Value>> {
        Ok(self
            .envelope(MANIFEST, MANIFEST_KEY)?
            .filter(|envelope| !envelope.deleted)
            .map(|envelope| envelope.body))
    }

    pub fn changed_keys(&self, after: u64, upto: u64) -> Result<Vec<ChangedKey>> {
        let mut statement = self
            .db
            .prepare("SELECT kind, key, sort_key, seq FROM records WHERE seq > ?1 AND seq <= ?2")?;
        let mut rows = statement
            .query_map(params![after as i64, upto as i64], |row| {
                let kind: String = row.get(0)?;
                Ok(ChangedKey {
                    position: Position {
                        sort_key: row.get(2)?,
                        rank: records::kind_rank(&kind),
                        seq: row.get::<_, i64>(3)? as u64,
                    },
                    kind,
                    key: row.get(1)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.sort_by(|a, b| a.position.cmp(&b.position));
        Ok(rows)
    }

    pub fn catch_up(&self, cursor: u64, token: Option<&str>) -> Result<CatchUp> {
        let snapshot = self.current_seq()?;
        let cursor = if cursor > snapshot { 0 } else { cursor };
        let mut resume = Resume::default();
        if let Some(offered) = token.and_then(Resume::parse) {
            for step in offered.steps {
                if self.snapshot_mark(step.snapshot)?.as_ref() == Some(&step.mark) {
                    resume.steps.push(step);
                }
            }
        }
        let (skipped, keys) = self
            .changed_keys(cursor, snapshot)?
            .into_iter()
            .partition(|changed| resume.covers(&changed.position));
        Ok(CatchUp {
            snapshot,
            resume,
            keys,
            skipped,
        })
    }

    fn snapshot_mark(&self, seq: u64) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row(
                "SELECT mark FROM sync_snapshots WHERE seq = ?1 AND record_order = ?2",
                params![seq as i64, record_order()],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn mark_snapshot(&self, seq: u64) -> Result<String> {
        if let Some(mark) = self.snapshot_mark(seq)? {
            return Ok(mark);
        }
        let mark = keys::b64url(&keys::random_bytes::<16>());
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO sync_snapshots (seq, mark, record_order) VALUES (?1, ?2, ?3)",
            params![seq as i64, mark, record_order()],
        )?;
        tx.execute(
            "DELETE FROM sync_snapshots WHERE seq NOT IN \
             (SELECT seq FROM sync_snapshots ORDER BY seq DESC LIMIT ?1)",
            [KEPT_SNAPSHOTS],
        )?;
        tx.commit()?;
        Ok(mark)
    }

    pub fn envelope(&self, kind: &str, key: &str) -> Result<Option<Envelope>> {
        let row: Option<(i64, i64, bool, String, String)> = self
            .db
            .query_row(
                "SELECT version, seq, deleted, sort_key, body FROM records WHERE kind = ?1 AND key = ?2",
                params![kind, key],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
            )
            .optional()?;
        Ok(row.map(|(version, seq, deleted, sort_key, body)| Envelope {
            kind: kind.to_owned(),
            key: key.to_owned(),
            version: version as u64,
            seq: seq as u64,
            deleted,
            sort_key,
            body: serde_json::from_str(&body).unwrap_or_else(|_| Value::Object(Default::default())),
        }))
    }

    pub fn envelopes<'a>(&self, keys: &'a [ChangedKey]) -> Result<Vec<(&'a Position, Envelope)>> {
        let mut envelopes = Vec::with_capacity(keys.len());
        for changed in keys {
            let envelope = self.envelope(&changed.kind, &changed.key)?;
            envelopes.extend(envelope.map(|envelope| (&changed.position, envelope)));
        }
        Ok(envelopes)
    }

    pub fn devices(&self) -> Result<Vec<PairedDevice>> {
        let mut statement = self.db.prepare(
            "SELECT device_id, name, platform, paired_at, last_seen_at, last_address FROM devices \
             ORDER BY paired_at, device_id",
        )?;
        let devices = statement
            .query_map([], |row| {
                Ok(PairedDevice {
                    device_id: row.get(0)?,
                    name: row.get(1)?,
                    platform: row.get(2)?,
                    paired_at: row.get(3)?,
                    last_seen_at: row.get(4)?,
                    last_address: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(devices)
    }

    pub fn device_by_key(&self, public_key: &[u8]) -> Result<Option<DeviceRow>> {
        Ok(self
            .db
            .query_row(
                "SELECT device_id, name, platform, pairing_id FROM devices \
                 JOIN sync_pairings USING (device_id) WHERE public_key = ?1",
                [public_key],
                |row| {
                    Ok(DeviceRow {
                        pairing_id: row.get(3)?,
                        device_id: row.get(0)?,
                        name: row.get(1)?,
                        platform: row.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    pub fn is_revoked(&self, public_key: &[u8]) -> Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM revoked_keys WHERE public_key = ?1",
                [public_key],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn add_device(
        &mut self,
        device_id: &str,
        name: &str,
        platform: &str,
        public_key: &[u8],
        now: &str,
    ) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM devices WHERE device_id = ?1 OR public_key = ?2",
            params![device_id, public_key],
        )?;
        tx.execute(
            "INSERT INTO devices (device_id, name, platform, public_key, paired_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![device_id, name, platform, public_key, now],
        )?;
        tx.execute(
            "INSERT INTO sync_pairings (device_id) VALUES (?1)",
            [device_id],
        )?;
        tx.execute(
            "DELETE FROM revoked_keys WHERE public_key = ?1",
            [public_key],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn remove_device(&mut self, device_id: &str, now: &str) -> Result<bool> {
        let key: Option<Vec<u8>> = self
            .db
            .query_row(
                "SELECT public_key FROM devices WHERE device_id = ?1",
                [device_id],
                |row| row.get(0),
            )
            .optional()?;
        let Some(key) = key else {
            return Ok(false);
        };
        let tx = self.db.unchecked_transaction()?;
        tx.execute("DELETE FROM devices WHERE device_id = ?1", [device_id])?;
        tx.execute(
            "INSERT OR REPLACE INTO revoked_keys (public_key, device_id, revoked_at) VALUES (?1, ?2, ?3)",
            params![key, device_id, now],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn has_pairing(&self, device: &DeviceRow) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_pairings WHERE pairing_id = ?1)",
            [device.pairing_id],
            |row| row.get(0),
        )?)
    }

    pub fn first_sync_snapshot(&self, device: &DeviceRow, cursor: u64) -> Result<u64> {
        let saved: Option<i64> = self.db.query_row(
            "SELECT snapshot FROM sync_pairings WHERE pairing_id = ?1",
            [device.pairing_id],
            |row| row.get(0),
        )?;
        if let Some(snapshot) = saved {
            return Ok(snapshot as u64);
        }
        let snapshot = if cursor == 0 { self.current_seq()? } else { 0 };
        let frozen: i64 = self.db.query_row(
            "UPDATE sync_pairings SET snapshot = COALESCE(snapshot, ?1) WHERE pairing_id = ?2 RETURNING snapshot",
            params![snapshot as i64, device.pairing_id],
            |row| row.get(0),
        )?;
        Ok(frozen as u64)
    }

    pub fn received_upload(&self, upload_id: &str) -> Result<Option<Option<String>>> {
        Ok(self
            .db
            .query_row(
                "SELECT meeting_id FROM received_uploads WHERE upload_id = ?1",
                [upload_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn record_received_upload(
        &self,
        upload_id: &str,
        device_id: &str,
        meeting_id: Option<&str>,
        now: &str,
    ) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO received_uploads (upload_id, device_id, meeting_id, received_at) \
             VALUES (?1, ?2, ?3, ?4)",
            params![upload_id, device_id, meeting_id, now],
        )?;
        Ok(())
    }

    pub fn touch_device(&self, device_id: &str, now: &str, address: Option<&str>) -> Result<()> {
        self.db.execute(
            "UPDATE devices SET last_seen_at = ?2, last_address = COALESCE(?3, last_address) WHERE device_id = ?1",
            params![device_id, now, address],
        )?;
        Ok(())
    }
}
