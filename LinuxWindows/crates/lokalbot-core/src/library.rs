use std::collections::HashMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context as _, Result, bail};
use chrono::{DateTime, Datelike as _, Local, Utc};
use parking_lot::Mutex;
use rusqlite::Connection;
use uuid::Uuid;

use crate::ids;
use crate::model::*;
use crate::paths::LibraryPaths;

pub const META_FILE: &str = "meta.json";
pub const TRANSCRIPT_FILE: &str = "transcript.json";
pub const TRANSCRIPT_MD_FILE: &str = "transcript.md";
pub const SUMMARY_FILE: &str = "summary.md";
pub const NOTES_FILE: &str = "notes.md";
pub const OUTCOMES_FILE: &str = "outcomes.json";
pub const OUTCOME_STATE_FILE: &str = "outcome-state.json";
pub const MIC_TRACK: &str = "mic.wav";
pub const SYSTEM_TRACK: &str = "system.wav";

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS indexed_meetings (meeting_id TEXT PRIMARY KEY, source_mtime REAL NOT NULL);
CREATE VIRTUAL TABLE IF NOT EXISTS docs USING fts5(
    text, meeting_id UNINDEXED, kind UNINDEXED, start UNINDEXED, speaker UNINDEXED,
    tokenize='unicode61 remove_diacritics 2');
CREATE TABLE IF NOT EXISTS search_document_rows (doc_rowid INTEGER PRIMARY KEY, meeting_id TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS idx_search_document_rows_meeting_id ON search_document_rows(meeting_id);
CREATE TABLE IF NOT EXISTS search_index_migrations (name TEXT PRIMARY KEY);
CREATE TABLE IF NOT EXISTS deleted_meetings (meeting_id TEXT PRIMARY KEY, deleted_at REAL NOT NULL);

CREATE TABLE IF NOT EXISTS embeddings (meeting_id TEXT NOT NULL, start REAL NOT NULL, text TEXT NOT NULL, vec BLOB NOT NULL);
CREATE TABLE IF NOT EXISTS embedded_meetings (meeting_id TEXT PRIMARY KEY, source_mtime REAL NOT NULL, model_id TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS idx_embeddings_meeting_id ON embeddings(meeting_id);

CREATE TABLE IF NOT EXISTS activity_blocks (id INTEGER PRIMARY KEY AUTOINCREMENT,
    app TEXT NOT NULL, title TEXT NOT NULL, start REAL NOT NULL, end REAL NOT NULL);
CREATE INDEX IF NOT EXISTS idx_activity_start ON activity_blocks(start);
CREATE TABLE IF NOT EXISTS screenshots (id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts REAL NOT NULL, path TEXT NOT NULL, app TEXT NOT NULL,
    window_title TEXT NOT NULL DEFAULT '', capture_trigger TEXT NOT NULL DEFAULT 'interval',
    perceptual_hash TEXT NOT NULL DEFAULT '', similarity_group INTEGER NOT NULL DEFAULT 0,
    source_url TEXT NOT NULL DEFAULT '', document_name TEXT NOT NULL DEFAULT '',
    meeting_id TEXT NOT NULL DEFAULT '', privacy_redactions INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS screen_bookmarks (snapshot_id INTEGER PRIMARY KEY,
    note TEXT NOT NULL DEFAULT '', created_at REAL NOT NULL,
    FOREIGN KEY(snapshot_id) REFERENCES screenshots(id) ON DELETE CASCADE);
CREATE INDEX IF NOT EXISTS idx_screenshot_ts ON screenshots(ts);
CREATE INDEX IF NOT EXISTS idx_screenshot_app_ts ON screenshots(app, ts);
CREATE INDEX IF NOT EXISTS idx_screen_bookmarks_created ON screen_bookmarks(created_at);
CREATE TABLE IF NOT EXISTS coding_agent_bursts (id TEXT PRIMARY KEY, agent TEXT NOT NULL,
    start REAL NOT NULL, end REAL NOT NULL, payload TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS idx_coding_agent_bursts_start ON coding_agent_bursts(start);
CREATE TABLE IF NOT EXISTS memory_routine_runs (id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL, run_token TEXT NOT NULL UNIQUE, started_at REAL NOT NULL,
    completed_at REAL, status TEXT NOT NULL, output_path TEXT NOT NULL DEFAULT '',
    error TEXT NOT NULL DEFAULT '', meeting_id TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS idx_memory_routine_runs_started ON memory_routine_runs(started_at DESC);
CREATE VIRTUAL TABLE IF NOT EXISTS ocr_fts USING fts5(
    text, window_title, ts UNINDEXED, app UNINDEXED,
    text_source UNINDEXED, snapshot_id UNINDEXED,
    tokenize='unicode61 remove_diacritics 2');
CREATE TABLE IF NOT EXISTS screen_embeddings (
    snapshot_id INTEGER PRIMARY KEY, ts REAL NOT NULL, app TEXT NOT NULL, text TEXT NOT NULL,
    vec BLOB NOT NULL, model_id TEXT NOT NULL DEFAULT '',
    FOREIGN KEY(snapshot_id) REFERENCES screenshots(id) ON DELETE CASCADE);
CREATE INDEX IF NOT EXISTS idx_screen_embeddings_ts ON screen_embeddings(ts);
CREATE INDEX IF NOT EXISTS idx_screen_embeddings_app_ts ON screen_embeddings(app, ts);
CREATE INDEX IF NOT EXISTS idx_screen_embeddings_model ON screen_embeddings(model_id);
CREATE TABLE IF NOT EXISTS screen_image_embeddings (
    snapshot_id INTEGER PRIMARY KEY, vec BLOB NOT NULL, model_id TEXT NOT NULL DEFAULT '',
    FOREIGN KEY(snapshot_id) REFERENCES screenshots(id) ON DELETE CASCADE);

CREATE TABLE IF NOT EXISTS pipeline_jobs (meeting_id TEXT PRIMARY KEY, transcribe INTEGER NOT NULL,
    transcription_completed INTEGER NOT NULL DEFAULT 0, summarize INTEGER NOT NULL,
    summary_follows_setting INTEGER NOT NULL DEFAULT 1, attempts INTEGER NOT NULL DEFAULT 0,
    enqueued_at REAL NOT NULL, last_error TEXT);
"#;

#[derive(Clone)]
pub struct Library {
    inner: Arc<Inner>,
}

struct Inner {
    paths: LibraryPaths,
    db: Mutex<Connection>,
    read_only: bool,
    chat_keys: parking_lot::RwLock<Option<crate::sealed::KeySource>>,
    unsaved_chats: Mutex<HashMap<Uuid, Conversation>>,
    personal: Mutex<crate::personal::controller::State>,
    dictation_log: Mutex<()>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeetingAudio {
    pub mic: Option<PathBuf>,
    pub system: Option<PathBuf>,
}

#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum MeetingLookup {
    Found(Meeting),
    NotFound,
    Ambiguous(Vec<String>),
}

impl MeetingLookup {
    pub fn find(meetings: &[Meeting], reference: &str) -> Self {
        let reference = reference.trim().to_lowercase();
        if reference == "latest" {
            return meetings
                .first()
                .cloned()
                .map(Self::Found)
                .unwrap_or(Self::NotFound);
        }
        if let Ok(id) = Uuid::parse_str(&reference) {
            return meetings
                .iter()
                .find(|m| m.id == id)
                .cloned()
                .map(Self::Found)
                .unwrap_or(Self::NotFound);
        }
        let prefix = reference.replace('-', "");
        let matches: Vec<&Meeting> = meetings
            .iter()
            .filter(|m| m.id.simple().to_string().starts_with(&prefix))
            .collect();
        match matches.as_slice() {
            [] => Self::NotFound,
            [only] => Self::Found((*only).clone()),
            _ => Self::Ambiguous(matches.iter().map(|m| m.short_id()).collect()),
        }
    }
}

impl Library {
    pub(crate) fn chat_key_slot(&self) -> &parking_lot::RwLock<Option<crate::sealed::KeySource>> {
        &self.inner.chat_keys
    }

    pub(crate) fn unsaved_chats(&self) -> &Mutex<HashMap<Uuid, Conversation>> {
        &self.inner.unsaved_chats
    }

    pub(crate) fn personal_state(&self) -> &Mutex<crate::personal::controller::State> {
        &self.inner.personal
    }

    pub(crate) fn dictation_log_lock(&self) -> &Mutex<()> {
        &self.inner.dictation_log
    }

    pub fn open(paths: LibraryPaths) -> Result<Self> {
        crate::access::ensure_private_root(paths.root())
            .with_context(|| format!("creating {}", paths.root().display()))?;
        crate::access::ensure_private_dir(&paths.meetings_dir())?;
        let db = Connection::open(paths.database()).context("opening lokalbotv3.sqlite")?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA foreign_keys=ON;",
        )?;
        db.execute_batch(SCHEMA).context("creating schema")?;
        crate::jobs::migrate(&db).context("updating the processing queue")?;
        crate::screen::migrate(&db).context("updating the screen context tables")?;
        migrate_ocr_metadata(&db).context("indexing screen text metadata")?;
        crate::search::migrate(&db).context("migrating the search index")?;
        crate::access::restrict_sqlite_files(&paths.database())
            .context("restricting lokalbotv3.sqlite permissions")?;
        Ok(Self {
            inner: Arc::new(Inner {
                paths,
                db: Mutex::new(db),
                read_only: false,
                chat_keys: Default::default(),
                unsaved_chats: Default::default(),
                personal: Default::default(),
                dictation_log: Mutex::new(()),
            }),
        })
    }

    pub fn open_read_only(paths: LibraryPaths) -> Result<Self> {
        let db = if paths.database().is_file() {
            Connection::open_with_flags(
                paths.database(),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?
        } else {
            Connection::open_in_memory()?
        };
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(Self {
            inner: Arc::new(Inner {
                paths,
                db: Mutex::new(db),
                read_only: true,
                chat_keys: Default::default(),
                unsaved_chats: Default::default(),
                personal: Default::default(),
                dictation_log: Mutex::new(()),
            }),
        })
    }

    pub fn paths(&self) -> &LibraryPaths {
        &self.inner.paths
    }

    pub fn is_read_only(&self) -> bool {
        self.inner.read_only
    }

    pub fn with_db<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let db = self.inner.db.lock();
        f(&db)
    }

    pub fn list_meetings(&self) -> Result<Vec<Meeting>> {
        let mut meetings = self.list_all_meetings()?;
        let resolved = resolve_merge_relationships(&meetings);
        for (meeting, parent) in meetings.iter_mut().zip(resolved) {
            if meeting.merged_into_meeting_id == parent {
                continue;
            }
            if self.is_read_only() {
                meeting.merged_into_meeting_id = parent;
                continue;
            }
            let repaired = if parent.is_none() {
                self.restore_merged_source(meeting)
            } else {
                let mut updated = meeting.clone();
                updated.merged_into_meeting_id = parent;
                self.save_meeting(&updated).map(|()| updated)
            };
            match repaired {
                Ok(updated) => *meeting = updated,
                Err(err) => log::warn!("meeting merge recovery failed: {err:#}"),
            }
        }
        meetings.retain(|m| !m.is_merged_source());
        meetings.sort_by_key(|m| std::cmp::Reverse(m.started_at));
        Ok(meetings)
    }

    pub fn restore_merged_source(&self, source: &Meeting) -> Result<Meeting> {
        let Some(merged) = source.merged_into_meeting_id else {
            return Ok(source.clone());
        };
        self.with_db(|db| {
            let tx = db.unchecked_transaction()?;
            tx.execute(
                "INSERT OR IGNORE INTO deleted_meetings(meeting_id, deleted_at) VALUES (?1, ?2)",
                rusqlite::params![ids::uuid_upper(&merged), crate::time::to_epoch(Utc::now())],
            )?;
            tx.execute(
                "DELETE FROM deleted_meetings WHERE meeting_id = ?1",
                [ids::uuid_upper(&source.id)],
            )?;
            tx.commit()?;
            Ok(())
        })?;
        let mut restored = source.clone();
        restored.merged_into_meeting_id = None;
        self.save_meeting(&restored)?;
        Ok(restored)
    }

    pub fn set_meeting_boundaries(
        &self,
        meeting: &Meeting,
        range: ContentRange,
    ) -> Result<Meeting> {
        if self.is_read_only() {
            bail!("the library is open read-only");
        }
        let duration = meeting.duration_seconds();
        if meeting.is_live() || !range.is_valid() || range.end > duration + 0.001 {
            bail!(BoundaryError);
        }
        let mut updated = meeting.clone();
        updated.content_range = Some(range);
        updated.content_range_source = Some(ContentRangeSource::UserReviewed);
        let dir = self.meeting_dir(&updated);
        let transcript = self.transcript(meeting)?;
        crate::evidence::with_meeting_removal(self.paths().root(), &[meeting], || {
            invalidate_generated_notes(&dir)?;
            if let Some(mut transcript) = transcript {
                range.apply(&mut transcript);
                write_json(&dir.join(TRANSCRIPT_FILE), &transcript)?;
                write_atomic(
                    &dir.join(TRANSCRIPT_MD_FILE),
                    transcript.markdown().as_bytes(),
                )?;
            }
            self.save_meeting(&updated)
        })?;
        let id = ids::uuid_upper(&updated.id);
        self.with_db(|db| {
            db.execute("DELETE FROM embeddings WHERE meeting_id = ?1", [&id])?;
            db.execute("DELETE FROM embedded_meetings WHERE meeting_id = ?1", [&id])?;
            Ok(())
        })?;
        Ok(updated)
    }

    pub fn list_own_meetings(&self) -> Result<Vec<Meeting>> {
        let mut meetings = self.list_meetings()?;
        meetings.retain(Meeting::is_own_work);
        Ok(meetings)
    }

    pub fn sample_meeting(&self) -> Result<Option<Meeting>> {
        Ok(self.list_meetings()?.into_iter().find(Meeting::is_sample))
    }

    pub fn meeting(&self, id: Uuid) -> Result<Option<Meeting>> {
        Ok(self.list_all_meetings()?.into_iter().find(|m| m.id == id))
    }

    pub fn list_all_meetings(&self) -> Result<Vec<Meeting>> {
        let mut out = Vec::new();
        for meta in meeting_meta_files(&self.paths().meetings_dir()) {
            if let Ok(Some(mut meeting)) = read_json::<Meeting>(&meta) {
                if let Some(folder) = meta.parent()
                    && let Ok(relative) = folder.strip_prefix(self.paths().root())
                {
                    meeting.relative_path = relative.to_string_lossy().replace('\\', "/");
                }
                out.push(meeting);
            }
        }
        Ok(out)
    }

    pub fn find_meeting(&self, reference: &str) -> Result<MeetingLookup> {
        Ok(MeetingLookup::find(&self.list_meetings()?, reference))
    }

    pub fn create_meeting(
        &self,
        title: &str,
        app_name: &str,
        started_at: DateTime<Utc>,
    ) -> Result<Meeting> {
        let relative = self.reserve_meeting_folder(title, started_at)?;
        let meeting = Meeting::new(title, app_name, started_at, &relative);
        self.save_meeting(&meeting)?;
        Ok(meeting)
    }

    pub fn reserve_meeting_folder(&self, title: &str, started_at: DateTime<Utc>) -> Result<String> {
        let local = started_at.with_timezone(&Local);
        let base = format!(
            "meetings/{:04}/{:02}/{:02}-{}",
            local.year(),
            local.month(),
            local.day(),
            ids::slugify(title)
        );
        let mut relative = base.clone();
        let mut n = 2;
        loop {
            let dir = self.paths().meeting_dir(&relative);
            if let Some(parent) = dir.parent() {
                fs::create_dir_all(parent).with_context(|| format!("creating {relative}"))?;
            }
            match fs::create_dir(&dir) {
                Ok(()) => return Ok(relative),
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    relative = format!("{base}-{n}");
                    n += 1;
                }
                Err(err) => {
                    return Err(err).with_context(|| format!("creating {relative}"));
                }
            }
        }
    }

    pub fn save_meeting(&self, meeting: &Meeting) -> Result<()> {
        write_json(&self.meeting_dir(meeting).join(META_FILE), meeting)
    }

    pub fn rename_meeting(&self, meeting: &Meeting, title: &str) -> Result<()> {
        if self.is_read_only() {
            bail!("the library is open read-only");
        }
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() || title.chars().any(char::is_control) {
            bail!("Enter a meeting title.");
        }
        let path = self.meeting_dir(meeting).join(META_FILE);
        let updated =
            crate::evidence::with_meeting_mutation(self.paths().root(), &[meeting], || {
                let mut current = read_json::<Meeting>(&path)?
                    .filter(|m| m.id == meeting.id && !m.is_live() && !m.is_merged_source())
                    .context("This meeting is no longer available.")?;
                current.relative_path.clone_from(&meeting.relative_path);
                current.title = title;
                current.title_edited = Some(true);
                self.save_meeting(&current)?;
                Ok(current)
            })?;
        if let Err(err) = self.reindex_meeting(&updated) {
            log::warn!("could not index the renamed meeting: {err:#}");
        }
        Ok(())
    }

    pub fn meeting_dir(&self, meeting: &Meeting) -> PathBuf {
        self.paths().meeting_dir(&meeting.relative_path)
    }

    pub fn audio(&self, meeting: &Meeting) -> MeetingAudio {
        let dir = self.meeting_dir(meeting);
        MeetingAudio {
            mic: crate::audio_files::track_file(&dir, crate::audio_files::Track::Mic),
            system: crate::audio_files::track_file(&dir, crate::audio_files::Track::System),
        }
    }

    pub fn delete_meeting(&self, meeting: &Meeting) -> Result<()> {
        if self.is_read_only() {
            bail!("the library is open read-only");
        }
        let order = self.deletion_order(meeting)?;
        let affected: Vec<&Meeting> = order.iter().collect();
        crate::evidence::with_meeting_removal(self.paths().root(), &affected, || {
            for meeting in &order {
                self.remove_meeting(meeting)?;
            }
            Ok(())
        })
    }

    pub fn deletion_order(&self, meeting: &Meeting) -> Result<Vec<Meeting>> {
        let all: std::collections::HashMap<Uuid, Meeting> = self
            .list_all_meetings()?
            .into_iter()
            .map(|m| (m.id, m))
            .collect();
        fn visit(
            current: &Meeting,
            all: &std::collections::HashMap<Uuid, Meeting>,
            visiting: &mut std::collections::HashSet<Uuid>,
            ordered: &mut Vec<Meeting>,
        ) -> Result<()> {
            if ordered.iter().any(|m| m.id == current.id) {
                return Ok(());
            }
            if !visiting.insert(current.id) {
                bail!("merged meetings refer to each other in a loop");
            }
            for id in current.merged_source_meeting_ids.iter().flatten() {
                let Some(source) = all.get(id) else { continue };
                if source.merged_into_meeting_id != Some(current.id) {
                    bail!("a merged meeting's source belongs to another meeting");
                }
                visit(source, all, visiting, ordered)?;
            }
            visiting.remove(&current.id);
            ordered.push(current.clone());
            Ok(())
        }
        let mut ordered = Vec::new();
        let start = all.get(&meeting.id).unwrap_or(meeting);
        visit(start, &all, &mut Default::default(), &mut ordered)?;
        Ok(ordered)
    }

    pub fn tombstone_meetings(&self, meetings: &[Meeting]) -> Result<()> {
        self.with_db(|db| {
            for meeting in meetings {
                let id = ids::uuid_upper(&meeting.id);
                db.execute(
                    "INSERT OR REPLACE INTO deleted_meetings(meeting_id, deleted_at) VALUES (?1, ?2)",
                    rusqlite::params![id, crate::time::to_epoch(Utc::now())],
                )?;
                crate::search::delete_documents(db, &id)?;
                db.execute("DELETE FROM indexed_meetings WHERE meeting_id = ?1", [&id])?;
                db.execute("DELETE FROM embeddings WHERE meeting_id = ?1", [&id])?;
                db.execute("DELETE FROM embedded_meetings WHERE meeting_id = ?1", [&id])?;
                db.execute("DELETE FROM pipeline_jobs WHERE meeting_id = ?1", [&id])?;
            }
            Ok(())
        })
    }

    pub fn deleted_meeting_ids(&self) -> std::collections::HashSet<Uuid> {
        let read_from = |db: &Connection| -> Option<std::collections::HashSet<Uuid>> {
            let mut stmt = db.prepare("SELECT meeting_id FROM deleted_meetings").ok()?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .ok()?
                .flatten()
                .filter_map(|raw| Uuid::parse_str(&raw).ok())
                .collect();
            Some(rows)
        };
        if let Ok(Some(ids)) = self.with_db(|db| Ok(read_from(db))) {
            return ids;
        }
        if self.is_read_only()
            && self.paths().database().is_file()
            && let Ok(db) = Connection::open_with_flags(
                self.paths().database(),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            && let Some(ids) = read_from(&db)
        {
            return ids;
        }
        std::collections::HashSet::new()
    }

    pub fn any_meeting_tombstoned(&self, ids: &[Uuid]) -> bool {
        if ids.is_empty() {
            return false;
        }
        let deleted = self.deleted_meeting_ids();
        ids.iter().any(|id| deleted.contains(id))
    }

    pub fn has_deleted_meetings(&self, ids: &[Uuid]) -> bool {
        if ids.is_empty() {
            return false;
        }
        if self.any_meeting_tombstoned(ids) {
            return true;
        }
        let Ok(live) = self.list_meetings() else {
            return true;
        };
        let live_ids: std::collections::HashSet<Uuid> = live.into_iter().map(|m| m.id).collect();
        ids.iter().any(|id| !live_ids.contains(id))
    }

    pub fn has_deleted_screenshots(&self, ids: &[i64]) -> bool {
        if ids.is_empty() {
            return false;
        }
        let check = |db: &Connection| -> Option<bool> {
            let mut stmt = db
                .prepare("SELECT 1 FROM screenshots WHERE id = ?1 LIMIT 1")
                .ok()?;
            for id in ids {
                match stmt.query_row([id], |_| Ok(())) {
                    Ok(()) => {}
                    Err(rusqlite::Error::QueryReturnedNoRows) => return Some(true),
                    Err(_) => return None,
                }
            }
            Some(false)
        };
        if let Ok(Some(missing)) = self.with_db(|db| Ok(check(db))) {
            return missing;
        }
        if self.is_read_only()
            && self.paths().database().is_file()
            && let Ok(db) = Connection::open_with_flags(
                self.paths().database(),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
                    | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            && let Some(missing) = check(&db)
        {
            return missing;
        }
        true
    }

    pub(crate) fn remove_meeting(&self, meeting: &Meeting) -> Result<()> {
        self.tombstone_meetings(std::slice::from_ref(meeting))?;
        let dir = self.meeting_dir(meeting);
        if dir.starts_with(self.paths().meetings_dir()) && dir.is_dir() {
            fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
        }
        Ok(())
    }

    pub fn transcript(&self, meeting: &Meeting) -> Result<Option<Transcript>> {
        read_json(&self.meeting_dir(meeting).join(TRANSCRIPT_FILE))
    }

    pub fn save_transcript(&self, meeting: &Meeting, transcript: &Transcript) -> Result<()> {
        let dir = self.meeting_dir(meeting);
        crate::evidence::with_meeting_mutation(self.paths().root(), &[meeting], || {
            write_json(&dir.join(TRANSCRIPT_FILE), transcript)?;
            write_atomic(
                &dir.join(TRANSCRIPT_MD_FILE),
                transcript.markdown().as_bytes(),
            )?;
            Ok(())
        })
    }

    pub fn save_new_transcript(&self, meeting: &Meeting, transcript: &Transcript) -> Result<()> {
        let dir = self.meeting_dir(meeting);
        crate::evidence::with_meeting_mutation(self.paths().root(), &[meeting], || {
            if self
                .transcript(meeting)?
                .is_some_and(|saved| saved != *transcript)
            {
                invalidate_generated_notes(&dir)?;
            }
            write_json(&dir.join(TRANSCRIPT_FILE), transcript)?;
            write_atomic(
                &dir.join(TRANSCRIPT_MD_FILE),
                transcript.markdown().as_bytes(),
            )?;
            Ok(())
        })
    }

    pub fn summary(&self, meeting: &Meeting) -> Result<Option<String>> {
        read_text(&self.meeting_dir(meeting).join(SUMMARY_FILE))
    }

    pub fn save_summary(&self, meeting: &Meeting, markdown: &str) -> Result<()> {
        write_atomic(
            &self.meeting_dir(meeting).join(SUMMARY_FILE),
            markdown.as_bytes(),
        )?;
        Ok(())
    }

    pub fn notes(&self, meeting: &Meeting) -> Result<String> {
        Ok(read_text(&self.meeting_dir(meeting).join(NOTES_FILE))?.unwrap_or_default())
    }

    pub fn save_notes(&self, meeting: &Meeting, notes: &str) -> Result<()> {
        let path = self.meeting_dir(meeting).join(NOTES_FILE);
        if notes.trim().is_empty() {
            match fs::remove_file(&path) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
                _ => return Ok(()),
            }
        }
        write_atomic(&path, notes.as_bytes())?;
        Ok(())
    }

    pub fn outcomes(&self, meeting: &Meeting) -> Result<Option<MeetingOutcomes>> {
        Ok(
            read_json::<MeetingOutcomes>(&self.meeting_dir(meeting).join(OUTCOMES_FILE))?
                .map(MeetingOutcomes::prioritized),
        )
    }

    pub fn save_outcomes(&self, meeting: &Meeting, outcomes: &MeetingOutcomes) -> Result<()> {
        crate::evidence::with_meeting_mutation(self.paths().root(), &[meeting], || {
            write_json(&self.meeting_dir(meeting).join(OUTCOMES_FILE), outcomes)
        })
    }

    pub fn outcome_state(&self, meeting: &Meeting) -> Result<OutcomeState> {
        Ok(read_json(&self.meeting_dir(meeting).join(OUTCOME_STATE_FILE))?.unwrap_or_default())
    }

    pub fn save_outcome_state(&self, meeting: &Meeting, state: &OutcomeState) -> Result<()> {
        crate::evidence::with_meeting_mutation(self.paths().root(), &[meeting], || {
            write_json(&self.meeting_dir(meeting).join(OUTCOME_STATE_FILE), state)
        })
    }

    pub fn save_outcome_state_workflow(
        &self,
        meeting: &Meeting,
        state: &OutcomeState,
    ) -> Result<()> {
        write_json(&self.meeting_dir(meeting).join(OUTCOME_STATE_FILE), state)?;
        crate::evidence::notify_workflow(self.paths().root(), &[meeting.started_at]);
        Ok(())
    }

    pub fn latest_outcome_correction_at(&self, meeting: &Meeting) -> Option<DateTime<Utc>> {
        let dir = self.meeting_dir(meeting);
        if !dir.join(OUTCOMES_FILE).is_file() || !dir.join(OUTCOME_STATE_FILE).is_file() {
            return None;
        }
        let state = self.outcome_state(meeting).ok()?;
        state
            .actions
            .values()
            .flat_map(|action| {
                [
                    action.text_corrected_at,
                    action.owner_corrected_at,
                    action.due_corrected_at,
                ]
            })
            .flatten()
            .max()
    }

    pub fn follow_up_draft(&self, meeting: &Meeting) -> Result<Option<FollowUpDraft>> {
        read_json(&self.meeting_dir(meeting).join(FOLLOW_UP_FILE))
    }

    pub fn save_follow_up_draft(&self, meeting: &Meeting, draft: &FollowUpDraft) -> Result<()> {
        let mut draft = draft.clone();
        draft.updated_at = crate::time::now_millis();
        draft.seeded = false;
        draft.source_meeting_id = Some(meeting.id);
        write_json(&self.meeting_dir(meeting).join(FOLLOW_UP_FILE), &draft)?;
        crate::evidence::notify_workflow(self.paths().root(), &[meeting.started_at]);
        Ok(())
    }

    pub fn set_action_status(
        &self,
        meeting: &Meeting,
        action_id: &str,
        status: ActionStatus,
    ) -> Result<()> {
        let mut state = self.outcome_state(meeting)?;
        let entry = state
            .actions
            .entry(action_id.to_string())
            .or_insert_with(|| ActionState::new(status));
        entry.status = status;
        entry.updated_at = Utc::now();
        entry.user_edited = true;
        self.save_outcome_state_workflow(meeting, &state)
    }

    pub fn journal_path(&self, day: chrono::NaiveDate) -> PathBuf {
        self.paths()
            .journal_dir()
            .join(format!("{}.md", day.format("%Y-%m-%d")))
    }

    pub fn journal_markdown(&self, day: chrono::NaiveDate) -> Result<Option<String>> {
        read_text(&self.journal_path(day))
    }

    pub fn digest_meta(&self, day: chrono::NaiveDate) -> Result<Option<DigestMeta>> {
        read_json(
            &self
                .paths()
                .journal_dir()
                .join(format!("{}.meta.json", day.format("%Y-%m-%d"))),
        )
    }

    pub fn save_digest(
        &self,
        day: chrono::NaiveDate,
        markdown: &str,
        meta: &DigestMeta,
    ) -> Result<()> {
        let journal = self.journal_path(day);
        write_atomic(&journal, markdown.as_bytes())?;
        let mut meta = meta.clone();
        if meta.journal_digest.is_empty() {
            meta.journal_digest = sha256_hex(markdown.as_bytes());
        }
        if meta.journal_modified_at.is_none() {
            meta.journal_modified_at = fs::metadata(&journal)
                .and_then(|m| m.modified())
                .ok()
                .map(DateTime::<Utc>::from);
        }
        write_json(
            &self
                .paths()
                .journal_dir()
                .join(format!("{}.meta.json", day.format("%Y-%m-%d"))),
            &meta,
        )
    }
}

#[derive(Debug, thiserror::Error)]
#[error("Choose a start and end within the recorded audio, with the end after the start.")]
pub struct BoundaryError;

pub const REFRESH_MARKER: &str = "attribution-refresh-needed.json";

fn invalidate_generated_notes(dir: &Path) -> Result<()> {
    for (current, previous) in [
        (SUMMARY_FILE, "summary.previous.md"),
        ("summary-claims.json", "summary-claims.previous.json"),
        (OUTCOMES_FILE, "outcomes.previous.json"),
    ] {
        let path = dir.join(current);
        if path.is_file() {
            write_atomic(&dir.join(previous), &fs::read(&path)?)?;
            fs::remove_file(&path)?;
        }
    }
    write_atomic(&dir.join(REFRESH_MARKER), br#"{"needs_refresh":true}"#)?;
    for partial in [
        "notes.parts.partial.json",
        "summary.parts.partial.json",
        "outcomes.parts.partial.json",
        "summary.partial.md",
        "outcomes.partial.json",
        "summary.claims.partial.json",
        "notes.partial.json",
    ] {
        let _ = fs::remove_file(dir.join(partial));
    }
    Ok(())
}

pub fn resolve_merge_relationships(meetings: &[Meeting]) -> Vec<Option<Uuid>> {
    use std::collections::{HashMap, HashSet};
    let mut by_id: Vec<&Meeting> = meetings.iter().collect();
    by_id.sort_by_key(|m| ids::uuid_upper(&m.id));
    let mut parents: HashMap<Uuid, Uuid> = HashMap::new();
    let mut sources: HashMap<Uuid, HashSet<Uuid>> = HashMap::new();
    for parent in by_id {
        let listed = parent.merged_source_meeting_ids.iter().flatten();
        sources.insert(parent.id, listed.clone().copied().collect());
        for source in listed.filter(|id| **id != parent.id) {
            parents.insert(*source, parent.id);
        }
    }
    meetings
        .iter()
        .map(|meeting| match meeting.merged_into_meeting_id {
            Some(parent)
                if parent != meeting.id
                    && sources
                        .get(&parent)
                        .is_some_and(|s| s.contains(&meeting.id)) =>
            {
                Some(parent)
            }
            _ => parents.get(&meeting.id).copied(),
        })
        .collect()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    hex::encode(sha2::Sha256::digest(bytes))
}

fn migrate_ocr_metadata(db: &Connection) -> Result<()> {
    let exists = db
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE name = 'ocr_metadata'",
            [],
            |_| Ok(()),
        )
        .is_ok();
    if exists {
        return Ok(());
    }
    db.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE ocr_metadata (rowid INTEGER PRIMARY KEY, snapshot_id INTEGER NOT NULL, ts REAL NOT NULL);
         CREATE INDEX idx_ocr_metadata_snapshot ON ocr_metadata(snapshot_id, rowid);
         CREATE INDEX idx_ocr_metadata_ts ON ocr_metadata(ts, snapshot_id);
         INSERT INTO ocr_metadata SELECT rowid, CAST(snapshot_id AS INTEGER), CAST(ts AS REAL) FROM ocr_fts;
         COMMIT;",
    )?;
    Ok(())
}

fn meeting_meta_files(meetings_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(years) = fs::read_dir(meetings_dir) else {
        return out;
    };
    for year in years.flatten().filter(|e| e.path().is_dir()) {
        let Ok(months) = fs::read_dir(year.path()) else {
            continue;
        };
        for month in months.flatten().filter(|e| e.path().is_dir()) {
            let Ok(folders) = fs::read_dir(month.path()) else {
                continue;
            };
            for folder in folders.flatten().filter(|e| e.path().is_dir()) {
                let meta = folder.path().join(META_FILE);
                if meta.is_file() {
                    out.push(meta);
                }
            }
        }
    }
    out
}

pub fn read_text(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("reading {}", path.display())),
    }
}

pub fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .with_context(|| format!("decoding {}", path.display())),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("reading {}", path.display())),
    }
}

pub fn write_json<T: serde::Serialize>(path: &Path, value: &T) -> Result<()> {
    let value = serde_json::to_value(value)?;
    let bytes = serde_json::to_vec_pretty(&sort_keys(value))?;
    write_atomic(path, &bytes)?;
    Ok(())
}

pub(crate) fn sort_keys(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let sorted: std::collections::BTreeMap<String, serde_json::Value> =
                map.into_iter().map(|(k, v)| (k, sort_keys(v))).collect();
            serde_json::Value::Object(sorted.into_iter().collect())
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(sort_keys).collect())
        }
        other => other,
    }
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_with(path, |file| {
        file.write_all(bytes)?;
        file.sync_all()
    })
}

fn write_atomic_with(
    path: &Path,
    write_and_sync: impl FnOnce(&mut fs::File) -> std::io::Result<()>,
) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let tmp = dir.join(format!(".{file_name}.{}.tmp", Uuid::new_v4().simple()));
    let staged = {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut file = options.open(&tmp)?;
        write_and_sync(&mut file)
    };
    match staged.and_then(|()| fs::rename(&tmp, path)) {
        Ok(()) => Ok(()),
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_atomic_writes_leave_only_the_original_destination() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("meeting.md");
        fs::write(&path, "original").unwrap();
        let failure = write_atomic_with(&path, |file| {
            file.write_all(b"private notes")?;
            Err(std::io::Error::other("sync failed"))
        })
        .unwrap_err();
        assert_eq!(failure.to_string(), "sync failed");
        assert_eq!(fs::read_to_string(&path).unwrap(), "original");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_file_where_a_month_folder_belongs_is_an_error() {
        let (sender, answer) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let dir = tempfile::tempdir().unwrap();
            let library = Library::open(LibraryPaths::new(dir.path().join("library"))).unwrap();
            let started_at = Utc::now();
            let local = started_at.with_timezone(&Local);
            let month = library.paths().meeting_dir(&format!(
                "meetings/{:04}/{:02}",
                local.year(),
                local.month()
            ));
            fs::create_dir_all(month.parent().unwrap()).unwrap();
            fs::write(&month, b"").unwrap();
            let reserved = library.reserve_meeting_folder("Standup", started_at);
            sender.send(reserved.is_err()).unwrap();
        });
        let refused = answer
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("it kept trying other names");
        assert!(refused);
    }

    fn fixture_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../LokalBotTests/Fixtures/upgrade/0.10.9/library")
    }

    fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    #[test]
    fn reads_the_macos_upgrade_fixture() {
        let root = fixture_root();
        if !root.is_dir() {
            eprintln!("fixture missing at {}", root.display());
            return;
        }
        let copy = tempfile::tempdir().unwrap();
        copy_tree(&root, copy.path());
        let library = Library::open_read_only(LibraryPaths::new(copy.path())).unwrap();
        let meetings = library.list_meetings().unwrap();
        assert!(meetings.len() >= 10, "found {} meetings", meetings.len());
        let northwind = meetings
            .iter()
            .find(|m| m.title == "Customer call - Northwind")
            .unwrap();
        let transcript = library.transcript(northwind).unwrap().unwrap();
        assert_eq!(transcript.segments.len(), 3);
        let outcomes = library.outcomes(northwind).unwrap().unwrap();
        assert_eq!(outcomes.action_items.len(), 2);
        assert!(
            library
                .summary(northwind)
                .unwrap()
                .unwrap()
                .contains("## TL;DR")
        );
        let chats = library.conversations().unwrap();
        assert_eq!(chats.len(), 2);
    }

    #[test]
    fn macos_meta_keys_survive_a_save_here() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(LibraryPaths::new(dir.path())).unwrap();
        let folder = dir.path().join("meetings/2026/10/17-pricing-review");
        fs::create_dir_all(&folder).unwrap();
        let written = serde_json::json!({
            "appName": "Imported file",
            "calendarAgenda": "Pricing for Q1",
            "calendarEventID": "ABC#1792224000",
            "calendarParticipantIdentities": [{"emailAddress": "ana@example.com", "id": "p1", "name": "Ana"}],
            "calendarProvider": "eventkit",
            "calendarTitle": "Pricing review",
            "captureIntent": {"appBundleID": "us.zoom.xos", "systemAudioRequested": true},
            "contentRange": {"end": 851.5, "start": 12.25},
            "contentRangeSource": "userReviewed",
            "endedAt": "2026-10-17T05:01:56Z",
            "hasSystemTrack": true,
            "id": "22222222-2222-4222-8222-222222222222",
            "importedFileNames": ["Pricing review.m4a"],
            "meetingURL": "https://zoom.us/j/123",
            "mergedSourceMeetingIDs": ["33333333-3333-4333-8333-333333333333"],
            "participantNameHints": ["Ana"],
            "recordedDuration": 900.5,
            "relativePath": "meetings/2026/10/17-pricing-review",
            "scheduledEndAt": "2026-10-17T05:30:00Z",
            "scheduledStartAt": "2026-10-17T04:30:00Z",
            "startedAt": "2026-10-17T04:36:56Z",
            "title": "Pricing review",
            "aKeyFromANewerMac": {"nested": [1, 2]}
        });
        fs::write(folder.join(META_FILE), written.to_string()).unwrap();

        let meeting = library.list_all_meetings().unwrap().pop().unwrap();
        assert!(meeting.is_imported());
        assert_eq!(meeting.valid_content_range().unwrap().end, 851.5);
        library.save_meeting(&meeting).unwrap();
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(folder.join(META_FILE)).unwrap()).unwrap();
        assert_eq!(saved, written);
    }

    #[test]
    fn a_changed_transcription_moves_its_old_notes_aside() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(LibraryPaths::new(dir.path())).unwrap();
        let meeting = library
            .create_meeting("Planning", "Zoom", crate::time::now_seconds())
            .unwrap();
        let said = |text: &str| Transcript {
            segments: vec![
                serde_json::from_value(serde_json::json!({
                    "start": 0.0, "end": 4.0, "speaker": "them", "text": text
                }))
                .unwrap(),
            ],
            ..Default::default()
        };
        let notes = |library: &Library| {
            library.save_summary(&meeting, "We ship Friday.").unwrap();
            library
                .save_outcomes(
                    &meeting,
                    &MeetingOutcomes {
                        open_questions: vec!["Ship Friday?".into()],
                        ..Default::default()
                    },
                )
                .unwrap();
        };
        library
            .save_new_transcript(&meeting, &said("We ship Friday."))
            .unwrap();
        notes(&library);

        library
            .save_new_transcript(&meeting, &said("We ship Friday."))
            .unwrap();
        assert!(library.outcomes(&meeting).unwrap().is_some());

        library
            .save_new_transcript(&meeting, &said("Friday is cancelled."))
            .unwrap();
        let folder = library.meeting_dir(&meeting);
        assert_eq!(library.outcomes(&meeting).unwrap(), None);
        assert_eq!(library.summary(&meeting).unwrap(), None);
        assert!(folder.join("outcomes.previous.json").is_file());
        assert!(folder.join("summary.previous.md").is_file());
        assert!(folder.join(REFRESH_MARKER).is_file());
        assert_eq!(
            library.transcript(&meeting).unwrap().unwrap().segments[0].text,
            "Friday is cancelled."
        );
    }

    #[cfg(unix)]
    #[test]
    fn library_files_are_private_to_their_owner() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("LokalBot");
        fs::create_dir_all(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();

        let library = Library::open(LibraryPaths::new(&root)).unwrap();
        assert_eq!(mode(&root), 0o700);
        let meeting = library
            .create_meeting("Standup", "Zoom", crate::time::now_seconds())
            .unwrap();
        library
            .save_transcript(&meeting, &Transcript::default())
            .unwrap();
        library.save_notes(&meeting, "private").unwrap();
        let folder = library.meeting_dir(&meeting);
        for file in [META_FILE, TRANSCRIPT_FILE, TRANSCRIPT_MD_FILE, NOTES_FILE] {
            assert_eq!(mode(&folder.join(file)), 0o600, "{file}");
        }
    }

    fn library_with_merge(dir: &Path) -> (Library, Meeting, Meeting, Meeting) {
        let library = Library::open(LibraryPaths::new(dir)).unwrap();
        let started = crate::time::now_seconds();
        let mut first = library.create_meeting("Part one", "Zoom", started).unwrap();
        let mut second = library.create_meeting("Part two", "Zoom", started).unwrap();
        let mut merged = library
            .create_meeting("Whole call", "Merged meetings", started)
            .unwrap();
        merged.merged_source_meeting_ids = Some(vec![first.id, second.id]);
        for source in [&mut first, &mut second] {
            source.merged_into_meeting_id = Some(merged.id);
            library.save_meeting(source).unwrap();
        }
        library.save_meeting(&merged).unwrap();
        library
            .with_db(|db| {
                for id in [first.id, second.id] {
                    db.execute(
                        "INSERT INTO deleted_meetings(meeting_id, deleted_at) VALUES (?1, 0)",
                        [ids::uuid_upper(&id)],
                    )?;
                }
                Ok(())
            })
            .unwrap();
        (library, first, second, merged)
    }

    fn tombstoned(library: &Library) -> Vec<String> {
        library
            .with_db(|db| {
                let mut statement =
                    db.prepare("SELECT meeting_id FROM deleted_meetings ORDER BY meeting_id")?;
                let rows = statement.query_map([], |row| row.get(0))?;
                Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
            })
            .unwrap()
    }

    #[test]
    fn merge_sources_come_back_when_their_merged_meeting_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let (library, first, second, merged) = library_with_merge(dir.path());
        let visible: Vec<Uuid> = library
            .list_meetings()
            .unwrap()
            .iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(visible, [merged.id]);

        fs::remove_dir_all(library.meeting_dir(&merged)).unwrap();
        let mut visible: Vec<Uuid> = library
            .list_meetings()
            .unwrap()
            .iter()
            .map(|m| m.id)
            .collect();
        visible.sort();
        let mut expected = vec![first.id, second.id];
        expected.sort();
        assert_eq!(visible, expected);
        let on_disk: Meeting = read_json(&library.meeting_dir(&first).join(META_FILE))
            .unwrap()
            .unwrap();
        assert_eq!(on_disk.merged_into_meeting_id, None);
        assert_eq!(tombstoned(&library), [ids::uuid_upper(&merged.id)]);
    }

    #[test]
    fn a_source_the_merge_never_marked_is_still_folded() {
        let dir = tempfile::tempdir().unwrap();
        let (library, first, _, merged) = library_with_merge(dir.path());
        let mut unmarked = first.clone();
        unmarked.merged_into_meeting_id = None;
        library.save_meeting(&unmarked).unwrap();

        let read_only = Library::open_read_only(LibraryPaths::new(dir.path())).unwrap();
        assert_eq!(read_only.list_meetings().unwrap().len(), 1);
        let untouched: Meeting = read_json(&library.meeting_dir(&first).join(META_FILE))
            .unwrap()
            .unwrap();
        assert_eq!(
            untouched.merged_into_meeting_id, None,
            "read-only libraries never write"
        );

        assert_eq!(library.list_meetings().unwrap().len(), 1);
        let repaired: Meeting = read_json(&library.meeting_dir(&first).join(META_FILE))
            .unwrap()
            .unwrap();
        assert_eq!(repaired.merged_into_meeting_id, Some(merged.id));
    }

    #[test]
    fn deleting_a_merged_meeting_deletes_its_sources_and_withdraws_memory() {
        let dir = tempfile::tempdir().unwrap();
        let (library, first, second, merged) = library_with_merge(dir.path());
        library.delete_meeting(&merged).unwrap();
        assert!(library.list_all_meetings().unwrap().is_empty());
        let mut expected: Vec<String> = [first.id, second.id, merged.id]
            .iter()
            .map(ids::uuid_upper)
            .collect();
        expected.sort();
        assert_eq!(tombstoned(&library), expected);
        let state = crate::evidence::read_state(dir.path()).unwrap();
        assert_eq!(state.revision, 1);
        let meetings: Vec<String> = state.invalidated_meetings.unwrap().into_keys().collect();
        assert_eq!(meetings, expected);
    }

    #[test]
    fn a_source_pointing_at_another_merge_stops_the_delete() {
        let dir = tempfile::tempdir().unwrap();
        let (library, mut first, _, merged) = library_with_merge(dir.path());
        first.merged_into_meeting_id = Some(Uuid::new_v4());
        library.save_meeting(&first).unwrap();
        assert!(library.delete_meeting(&merged).is_err());
        assert_eq!(library.list_all_meetings().unwrap().len(), 3);
    }

    #[test]
    fn transcript_and_correction_writes_withdraw_memory_but_workflow_edits_do_not() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let library = Library::open(LibraryPaths::new(&root)).unwrap();
        let started = crate::time::now_seconds();
        let mut meeting = library
            .create_meeting("Design review", "Zoom", started)
            .unwrap();
        meeting.ended_at = Some(started + chrono::Duration::minutes(30));
        library.save_meeting(&meeting).unwrap();
        library
            .save_transcript(&meeting, &Transcript::default())
            .unwrap();
        let action = ActionItem::new("Ship the fix", Some("Me"), None, None, 3, Vec::new(), None);
        let outcomes = MeetingOutcomes {
            action_items: vec![action.clone()],
            ..Default::default()
        };
        library.save_outcomes(&meeting, &outcomes).unwrap();
        let day = crate::time::local_day(meeting.started_at);
        let evidence_before = library.latest_evidence_at(day).unwrap();
        let workflow_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits = workflow_hits.clone();
        let watched = root.clone();
        crate::evidence::observe_workflow(move |changed_root, _| {
            if changed_root == watched {
                hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
        });

        library
            .set_action_status(&meeting, &action.id, ActionStatus::Done)
            .unwrap();
        library
            .set_thread_excluded(&meeting, &action.id, true)
            .unwrap();
        library
            .save_follow_up_draft(&meeting, &FollowUpDraft::seeded(&meeting, &outcomes))
            .unwrap();
        let state = crate::evidence::read_state(dir.path()).unwrap();
        assert_eq!(state.revision, 2);
        assert_eq!(
            state.invalidated_meetings.unwrap()[&ids::uuid_upper(&meeting.id)],
            2
        );
        assert_eq!(library.latest_evidence_at(day).unwrap(), evidence_before);
        assert_eq!(workflow_hits.load(std::sync::atomic::Ordering::SeqCst), 3);

        library
            .correct_action(
                &meeting,
                &action.id,
                crate::ActionCorrection {
                    text: Some("Ship the verified fix".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let state = crate::evidence::read_state(dir.path()).unwrap();
        assert_eq!(state.revision, 3);
        assert_eq!(
            state.invalidated_meetings.unwrap()[&ids::uuid_upper(&meeting.id)],
            3
        );
        assert!(library.latest_outcome_correction_at(&meeting).is_some());
    }

    #[test]
    fn create_save_and_delete_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(LibraryPaths::new(dir.path())).unwrap();
        let started = crate::time::now_seconds();
        let meeting = library
            .create_meeting("Design review", "Zoom", started)
            .unwrap();
        let second = library
            .create_meeting("Design review", "Zoom", started)
            .unwrap();
        assert!(second.relative_path.ends_with("-2"));
        library
            .save_notes(&meeting, "Remember the caching layer")
            .unwrap();
        assert_eq!(
            library.notes(&meeting).unwrap(),
            "Remember the caching layer"
        );
        library.save_notes(&meeting, "   ").unwrap();
        assert_eq!(library.notes(&meeting).unwrap(), "");
        let meta = fs::read_to_string(library.meeting_dir(&meeting).join(META_FILE)).unwrap();
        assert!(meta.contains(&ids::uuid_upper(&meeting.id)));
        assert_eq!(library.list_meetings().unwrap().len(), 2);
        library.delete_meeting(&meeting).unwrap();
        assert_eq!(library.list_meetings().unwrap().len(), 1);
        assert!(
            matches!(library.find_meeting("latest").unwrap(), MeetingLookup::Found(m) if m.id == second.id)
        );
    }

    #[cfg(unix)]
    #[test]
    fn opening_library_restricts_sqlite_and_sidecar_permissions() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path().join("lib"));
        let _library = Library::open(paths.clone()).unwrap();
        assert_eq!(
            fs::metadata(paths.database()).unwrap().permissions().mode() & 0o077,
            0
        );
        for suffix in ["-wal", "-shm"] {
            let mut sidecar = paths.database().as_os_str().to_os_string();
            sidecar.push(suffix);
            let path = PathBuf::from(sidecar);
            if path.exists() {
                assert_eq!(
                    fs::metadata(&path).unwrap().permissions().mode() & 0o077,
                    0,
                    "{}",
                    path.display()
                );
            }
        }
    }
}
