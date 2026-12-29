use std::path::Path;

use anyhow::{Result, bail};
use chrono::{DateTime, NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension as _, params, params_from_iter};
use uuid::Uuid;

use crate::embeddings::NOTES_CHUNK_MARKER;
use crate::library::Library;
use crate::model::*;
use crate::time::to_epoch;
use crate::timeline::table_exists;

pub const SOURCE_FILES: &[&str] = &[
    "meta.json",
    "transcript.json",
    "summary.md",
    "notes.md",
    "outcomes.json",
    "outcome-state.json",
];

const STORED_MEETING_IDS_SQL: &str = "SELECT meeting_id FROM ( \
        SELECT DISTINCT stored.c1 AS meeting_id \
        FROM docs CROSS JOIN docs_content AS stored ON stored.id = docs.rowid \
        WHERE docs MATCH ?1 \
    ) AS matched \
    WHERE NOT EXISTS (SELECT 1 FROM deleted_meetings AS deleted \
        WHERE deleted.meeting_id = matched.meeting_id)";
const FULL_ROW_MEETING_IDS_SQL: &str = "SELECT DISTINCT meeting_id FROM docs WHERE docs MATCH ?1 \
    AND NOT EXISTS (SELECT 1 FROM deleted_meetings AS deleted \
        WHERE deleted.meeting_id = docs.meeting_id)";
const DOCUMENT_ROWS_MIGRATION: &str = "search-document-rows-v1";
const NOTES_OUTCOMES_MIGRATION: &str = "search-notes-outcomes-v1";

pub const STOP_WORDS: &[&str] = &[
    "a", "an", "the", "and", "or", "but", "if", "of", "to", "in", "on", "at", "for", "with",
    "about", "as", "by", "from", "into", "is", "are", "was", "were", "be", "been", "being", "do",
    "does", "did", "doing", "have", "has", "had", "what", "when", "where", "who", "whom", "which",
    "why", "how", "we", "i", "you", "he", "she", "it", "they", "me", "us", "them", "my", "our",
    "your", "this", "that", "these", "those", "can", "could", "would", "should", "will", "shall",
    "may", "might", "must", "any", "some", "there",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DocKind {
    Title,
    Segment,
    Summary,
    Notes,
    Outcome,
}

impl DocKind {
    pub const ALL: [DocKind; 5] = [
        Self::Title,
        Self::Segment,
        Self::Summary,
        Self::Notes,
        Self::Outcome,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            DocKind::Title => "title",
            DocKind::Segment => "segment",
            DocKind::Summary => "summary",
            DocKind::Notes => "notes",
            DocKind::Outcome => "outcome",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == raw)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchQuery {
    pub text: String,
    pub kinds: Option<Vec<DocKind>>,
    pub meeting_ids: Option<Vec<Uuid>>,
    pub since: Option<DateTime<Utc>>,
    pub until: Option<DateTime<Utc>>,
    pub limit: usize,
}

impl SearchQuery {
    pub fn new(text: impl Into<String>, limit: usize) -> Self {
        Self {
            text: text.into(),
            limit,
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub meeting_id: Uuid,
    pub kind: DocKind,
    pub start: Option<f64>,
    pub speaker: Option<String>,
    pub snippet: String,
    pub text: String,
    pub rank: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatchMode {
    All,
    Any,
}

pub fn fts_query(raw: &str, mode: MatchMode) -> Option<String> {
    let mut terms = lokalbot_retrieval::terms(raw);
    if mode == MatchMode::Any {
        let content: Vec<String> = terms
            .iter()
            .filter(|t| !STOP_WORDS.contains(&t.to_lowercase().as_str()))
            .cloned()
            .collect();
        if !content.is_empty() {
            terms = content;
        }
    }
    if terms.is_empty() {
        return None;
    }
    Some(match mode {
        MatchMode::Any => terms
            .iter()
            .map(|t| format!("\"{t}\""))
            .collect::<Vec<_>>()
            .join(" OR "),
        MatchMode::All => {
            let last = terms.len() - 1;
            terms
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    if i == last {
                        format!("\"{t}\" *")
                    } else {
                        format!("\"{t}\"")
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        }
    })
}

type IndexedOutcome = (String, Option<(bool, String)>);

struct Document {
    action: Option<(bool, String)>,
    text: String,
    kind: DocKind,
    start: f64,
    speaker: String,
}

fn source_revision(folder: &Path) -> (f64, String) {
    let mut latest = 0.0_f64;
    let mut revision = String::new();
    for (index, name) in SOURCE_FILES.iter().enumerate() {
        let Ok(metadata) = std::fs::metadata(folder.join(name)) else {
            continue;
        };
        let Ok(modified) = metadata.modified() else {
            continue;
        };
        let date = DateTime::<Utc>::from(modified);
        latest = latest.max(to_epoch(date));
        #[cfg(unix)]
        let identity = std::os::unix::fs::MetadataExt::ino(&metadata);
        #[cfg(windows)]
        let identity = std::os::windows::fs::MetadataExt::creation_time(&metadata);
        #[cfg(not(any(unix, windows)))]
        let identity = 0;
        revision.push_str(&format!(
            "{index}:{identity}:{}:{}:{}|",
            metadata.len(),
            date.timestamp(),
            date.timestamp_subsec_nanos()
        ));
    }
    (latest, revision)
}

pub fn source_mtime(folder: &Path) -> f64 {
    source_revision(folder).0
}

fn query_plan(db: &Connection, sql: &str, expression: &str) -> Result<Vec<String>> {
    let mut statement = db.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
    let steps = statement
        .query_map([expression], |row| row.get(3))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(steps)
}

fn matching_meeting_ids_sql(db: &Connection, expression: &str) -> &'static str {
    let reads_by_rowid = query_plan(db, STORED_MEETING_IDS_SQL, expression).is_ok_and(|plan| {
        plan.iter()
            .any(|step| step.starts_with("SEARCH stored USING INTEGER PRIMARY KEY"))
    });
    if reads_by_rowid {
        STORED_MEETING_IDS_SQL
    } else {
        FULL_ROW_MEETING_IDS_SQL
    }
}

pub(crate) fn migrate(db: &Connection) -> Result<()> {
    let done = |name: &str| -> Result<bool> {
        Ok(db
            .query_row(
                "SELECT 1 FROM search_index_migrations WHERE name = ?1",
                [name],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    };
    if !done(DOCUMENT_ROWS_MIGRATION)? {
        let tx = db.unchecked_transaction()?;
        tx.execute("DELETE FROM search_document_rows", [])?;
        tx.execute(
            "INSERT INTO search_document_rows (doc_rowid, meeting_id) SELECT rowid, meeting_id FROM docs \
             WHERE meeting_id IS NOT NULL AND meeting_id != ''",
            [],
        )?;
        tx.execute(
            "INSERT INTO search_index_migrations (name) VALUES (?1)",
            [DOCUMENT_ROWS_MIGRATION],
        )?;
        tx.commit()?;
    }
    if !done(NOTES_OUTCOMES_MIGRATION)? {
        let tx = db.unchecked_transaction()?;
        tx.execute("UPDATE indexed_meetings SET source_mtime = 0", [])?;
        tx.execute(
            "INSERT INTO search_index_migrations (name) VALUES (?1)",
            [NOTES_OUTCOMES_MIGRATION],
        )?;
        tx.commit()?;
    }
    db.execute_batch(lokalbot_retrieval::desktop::SCHEMA)?;
    let migration = "meeting-retrieval-v1";
    if !done(migration)? {
        let tx = db.unchecked_transaction()?;
        tx.execute("UPDATE indexed_meetings SET source_mtime = 0", [])?;
        tx.execute(
            "INSERT INTO search_index_migrations (name) VALUES (?1)",
            [migration],
        )?;
        tx.commit()?;
    }
    reconcile_deleted(db)?;
    Ok(())
}

fn reconcile_deleted(db: &Connection) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM docs WHERE rowid IN (SELECT doc_rowid FROM search_document_rows \
         WHERE meeting_id IN (SELECT meeting_id FROM deleted_meetings))",
        [],
    )?;
    tx.execute(
        "DELETE FROM search_document_rows WHERE meeting_id IN (SELECT meeting_id FROM deleted_meetings)",
        [],
    )?;
    tx.execute(
        "DELETE FROM indexed_meetings WHERE meeting_id IN (SELECT meeting_id FROM deleted_meetings)",
        [],
    )?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn delete_documents(db: &Connection, meeting_id: &str) -> Result<()> {
    db.execute(
        "DELETE FROM docs WHERE rowid IN (SELECT doc_rowid FROM search_document_rows WHERE meeting_id = ?1)",
        [meeting_id],
    )?;
    db.execute(
        "DELETE FROM search_document_rows WHERE meeting_id = ?1",
        [meeting_id],
    )?;
    Ok(())
}

fn already_indexed(db: &Connection, id: &str, mtime: f64, revision: &str) -> Result<bool> {
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM indexed_meetings i JOIN meeting_retrieval r ON i.meeting_id=r.meeting_id
    WHERE i.meeting_id=?1 AND i.source_mtime=?2 AND r.facet='revision' AND r.value=?3)",params![id,mtime,revision],|r|r.get(0))?)
}

fn is_tombstoned(db: &Connection, meeting_id: &str) -> Result<bool> {
    Ok(db
        .query_row(
            "SELECT 1 FROM deleted_meetings WHERE meeting_id = ?1",
            [meeting_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

impl Library {
    pub fn outcome_search_texts(&self, meeting: &Meeting) -> Result<Vec<String>> {
        Ok(self
            .indexed_outcomes(meeting)?
            .into_iter()
            .map(|(text, _)| text)
            .collect())
    }

    fn indexed_outcomes(&self, meeting: &Meeting) -> Result<Vec<IndexedOutcome>> {
        let Some(projection) = self.outcome_projection(meeting)? else {
            return Ok(Vec::new());
        };
        let mut out: Vec<_> = projection
            .outcomes
            .decision_records
            .iter()
            .map(|d| (format!("Decision: {}", d.text), None))
            .collect();
        for reference in projection.action_references() {
            let mut details = Vec::new();
            if let Some(owner) = reference
                .owner
                .as_deref()
                .map(str::trim)
                .filter(|o| !o.is_empty())
            {
                details.push(format!("owner {owner}"));
            }
            if let Some(due) = reference
                .due
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
            {
                details.push(format!("due {due}"));
            }
            let suffix = if details.is_empty() {
                String::new()
            } else {
                format!(" ({})", details.join(", "))
            };
            out.push((
                format!("Action: {}{suffix}", reference.text),
                Some((reference.is_for_user, reference.owner.unwrap_or_default())),
            ));
        }
        out.extend(
            projection
                .outcomes
                .open_questions
                .iter()
                .map(|q| (format!("Open question: {q}"), None)),
        );
        Ok(out)
    }

    pub fn reindex_meeting(&self, meeting: &Meeting) -> Result<()> {
        self.reindex_if_stale(meeting).map(|_| ())
    }

    fn reindex_if_stale(&self, meeting: &Meeting) -> Result<bool> {
        if self.is_read_only() {
            bail!("the library is open read-only");
        }
        let folder = self.meeting_dir(meeting);
        if !folder.is_dir() {
            return Ok(false);
        }
        let id = crate::ids::uuid_upper(&meeting.id);
        let (mtime, revision) = source_revision(&folder);
        if self.with_db(|db| already_indexed(db, &id, mtime, &revision))? {
            return Ok(false);
        }

        let current =
            crate::library::read_json::<Meeting>(&folder.join(crate::library::META_FILE))?
                .filter(|saved| saved.id == meeting.id);
        let saved = current.as_ref().unwrap_or(meeting);
        let title = &saved.title;
        let mut people: std::collections::BTreeSet<_> = saved
            .participant_name_hints
            .iter()
            .flatten()
            .cloned()
            .chain(
                saved
                    .calendar_participant_identities
                    .iter()
                    .flatten()
                    .filter_map(|p| p.name.clone()),
            )
            .collect();
        let mut documents = vec![Document {
            action: None,
            text: format!("{} {}", title, meeting.app_name),
            kind: DocKind::Title,
            start: 0.0,
            speaker: String::new(),
        }];
        if let Ok(Some(transcript)) = self.transcript(meeting) {
            let roster = transcript.speaker_roster();
            people.extend(roster.values().cloned());
            for segment in &transcript.segments {
                documents.push(Document {
                    action: None,
                    text: segment.text.clone(),
                    kind: DocKind::Segment,
                    start: segment.start,
                    speaker: transcript.speaker_name_in(&roster, &segment.speaker),
                });
            }
        }
        if let Ok(Some(summary)) = self.summary(meeting) {
            documents.push(Document {
                action: None,
                text: summary,
                kind: DocKind::Summary,
                start: 0.0,
                speaker: String::new(),
            });
        }
        let notes = self.notes(meeting).unwrap_or_default();
        if !notes.trim().is_empty() {
            documents.push(Document {
                action: None,
                text: notes,
                kind: DocKind::Notes,
                start: 0.0,
                speaker: String::new(),
            });
        }
        documents.retain_mut(|d| {
            d.text = d.text.trim().to_string();
            !d.text.is_empty()
        });

        for (text, action) in self.indexed_outcomes(meeting).unwrap_or_default() {
            documents.push(Document {
                action,
                text: text.trim().to_owned(),
                kind: DocKind::Outcome,
                start: 0.0,
                speaker: String::new(),
            });
        }
        self.with_db(|db| {
            let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
            if is_tombstoned(&tx,&id)? || !folder.exists() || already_indexed(&tx,&id,mtime,&revision)?
                || source_revision(&folder).1 != revision {
                return Ok(false);
            }
            delete_documents(&tx, &id)?;
            tx.execute("DELETE FROM meeting_retrieval WHERE meeting_id=?1", [&id])?;
            {
                let mut facet = tx.prepare("INSERT OR IGNORE INTO meeting_retrieval(meeting_id,facet,value,doc_rowid) VALUES (?1,?2,?3,?4)")?;
                facet.execute(params![id,"revision",revision,0])?;
                for name in &people {
                    if !name.trim().is_empty() && !name.contains('@') {
                        facet.execute(params![id,"person",name,0])?;
                    }
                }
                let mut insert_doc =
                    tx.prepare("INSERT INTO docs (text, meeting_id, kind, start, speaker) VALUES (?1, ?2, ?3, ?4, ?5)")?;
                let mut insert_row =
                    tx.prepare("INSERT INTO search_document_rows (doc_rowid, meeting_id) VALUES (?1, ?2)")?;
                for document in &documents {
                    insert_doc.execute(params![document.text, id, document.kind.as_str(), document.start, document.speaker])?;
                    let rowid=tx.last_insert_rowid();
                    insert_row.execute(params![rowid, id])?;
                    if let Some((mine, owner)) = &document.action {
                        facet.execute(params![id,if *mine {"mine"} else {"owner"},owner,rowid])?;
                    }
                }
            }
            tx.execute(
                "INSERT INTO indexed_meetings (meeting_id, source_mtime) VALUES (?1, ?2) ON CONFLICT(meeting_id) DO UPDATE SET source_mtime=excluded.source_mtime",
                params![id, mtime],
            )?;
            tx.commit()?;
            Ok(true)
        })
    }

    pub fn reindex_stale(&self) -> Result<usize> {
        if self.is_read_only() {
            bail!("the library is open read-only");
        }
        let all = self.list_all_meetings()?;
        let visible = self.list_meetings()?;
        let mut count = 0;
        for meeting in &visible {
            match self.reindex_if_stale(meeting) {
                Ok(changed) => count += usize::from(changed),
                Err(err) => log::warn!("indexing {} failed: {err:#}", meeting.short_id()),
            }
        }
        let live: std::collections::HashSet<String> =
            all.iter().map(|m| crate::ids::uuid_upper(&m.id)).collect();
        self.with_db(|db| {
            let mut statement = db.prepare("SELECT meeting_id FROM indexed_meetings")?;
            let indexed: Vec<String> = statement
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            for id in indexed.iter().filter(|id| !live.contains(*id)) {
                let tx = db.unchecked_transaction()?;
                delete_documents(&tx, id)?;
                tx.execute("DELETE FROM indexed_meetings WHERE meeting_id = ?1", [id])?;
                tx.commit()?;
            }
            Ok(())
        })?;
        Ok(count)
    }

    pub fn search(&self, query: &SearchQuery) -> Result<Vec<SearchHit>> {
        let hits = self.search_with_mode(query, MatchMode::All)?;
        if !hits.is_empty() {
            return Ok(hits);
        }
        self.search_with_mode(query, MatchMode::Any)
    }

    pub fn search_with_mode(&self, query: &SearchQuery, mode: MatchMode) -> Result<Vec<SearchHit>> {
        if query.limit == 0 {
            return Ok(Vec::new());
        }
        let Some(expression) = fts_query(&query.text, mode) else {
            return Ok(Vec::new());
        };
        let mut scope: Option<Vec<String>> = query
            .meeting_ids
            .as_ref()
            .map(|ids| ids.iter().map(crate::ids::uuid_upper).collect());
        if query.since.is_some() || query.until.is_some() {
            let in_range: Vec<String> = self
                .list_meetings()?
                .into_iter()
                .filter(|m| {
                    query.since.is_none_or(|s| m.started_at >= s)
                        && query.until.is_none_or(|u| m.started_at < u)
                })
                .map(|m| crate::ids::uuid_upper(&m.id))
                .collect();
            scope = Some(match scope {
                Some(ids) => ids.into_iter().filter(|id| in_range.contains(id)).collect(),
                None => in_range,
            });
        }
        if scope.as_ref().is_some_and(Vec::is_empty)
            || query.kinds.as_ref().is_some_and(Vec::is_empty)
        {
            return Ok(Vec::new());
        }
        self.with_db(|db| {
            if !table_exists(db, "docs")? {
                return Ok(Vec::new());
            }
            let mut sql = String::from(
                "SELECT meeting_id, kind, start, speaker, snippet(docs, 0, '«', '»', '…', 14), text, rank \
                 FROM docs WHERE docs MATCH ?1 AND NOT EXISTS (SELECT 1 FROM deleted_meetings AS deleted \
                 WHERE deleted.meeting_id = docs.meeting_id)",
            );
            let mut values: Vec<String> = vec![expression];
            if let Some(kinds) = &query.kinds {
                let placeholders: Vec<String> = kinds
                    .iter()
                    .map(|kind| {
                        values.push(kind.as_str().to_string());
                        format!("?{}", values.len())
                    })
                    .collect();
                sql.push_str(&format!(" AND kind IN ({})", placeholders.join(", ")));
            }
            if let Some(ids) = &scope {
                let mut sorted = ids.clone();
                sorted.sort();
                let placeholders: Vec<String> = sorted
                    .into_iter()
                    .map(|id| {
                        values.push(id);
                        format!("?{}", values.len())
                    })
                    .collect();
                sql.push_str(&format!(" AND meeting_id IN ({})", placeholders.join(", ")));
            }
            sql.push_str(&format!(" ORDER BY rank LIMIT {}", query.limit));
            let mut statement = db.prepare(&sql)?;
            let rows = statement.query_map(params_from_iter(values.iter()), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<f64>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, f64>(6)?,
                ))
            })?;
            let mut hits = Vec::new();
            for row in rows {
                let (id, kind, start, speaker, snippet, text, rank) = row?;
                let (Ok(meeting_id), Some(kind)) = (Uuid::parse_str(&id), DocKind::parse(&kind)) else { continue };
                hits.push(SearchHit {
                    meeting_id,
                    kind,
                    start: (kind == DocKind::Segment).then_some(start.unwrap_or(0.0)),
                    speaker: speaker.filter(|s| !s.is_empty()),
                    snippet,
                    text,
                    rank,
                });
            }
            Ok(hits)
        })
    }

    pub fn semantic_passage(
        &self,
        meeting_id: Uuid,
        start: f64,
        text: &str,
        query: &str,
    ) -> Result<Option<SearchHit>> {
        let id = crate::ids::uuid_upper(&meeting_id);
        let candidates: Vec<(String, DocKind, f64, String)> = self.with_db(|db| {
            if !table_exists(db, "docs")? {
                return Ok(Vec::new());
            }
            let mut statement = db.prepare(
                "SELECT text, kind, start, speaker FROM search_document_rows AS source \
                 JOIN docs ON docs.rowid = source.doc_rowid \
                 WHERE source.meeting_id = ?1 \
                   AND (kind IN ('summary', 'notes') OR (kind = 'segment' AND start >= ?2 AND start < ?3)) \
                   AND NOT EXISTS (SELECT 1 FROM deleted_meetings WHERE meeting_id = ?1) \
                 LIMIT 100",
            )?;
            let rows = statement.query_map(params![id, start, start + 120.0], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<f64>>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (body, kind, start, speaker) = row?;
                if let Some(kind) = DocKind::parse(&kind) {
                    out.push((body, kind, start.unwrap_or(0.0), speaker.unwrap_or_default()));
                }
            }
            Ok(out)
        })?;
        let prefix = |value: &str, count: usize| value.chars().take(count).collect::<String>();
        let body = text.strip_prefix(NOTES_CHUNK_MARKER).unwrap_or(text);
        let opening = prefix(body, 100);
        let fragments: Vec<String> = text
            .split('\n')
            .map(|line| line.split_once(": ").map_or(line, |(_, rest)| rest))
            .filter(|line| !line.is_empty())
            .map(|line| prefix(line, 80))
            .collect();
        let summaries: Vec<_> = candidates
            .iter()
            .filter(|(body, kind, ..)| {
                matches!(kind, DocKind::Summary | DocKind::Notes) && body.contains(&opening)
            })
            .collect();
        let matching = if summaries.is_empty() {
            candidates
                .iter()
                .filter(|(body, kind, ..)| {
                    *kind == DocKind::Segment
                        && fragments.iter().any(|fragment| body.contains(fragment))
                })
                .collect()
        } else {
            summaries
        };
        let mut hits: Vec<(usize, f64, SearchHit)> = matching
            .into_iter()
            .filter_map(|(body, kind, start, speaker)| {
                let snippet = crate::screen_search::excerpt(body, query, 320)?;
                let matched = crate::screen_search::query_match_count(&snippet, query);
                Some((
                    matched,
                    *start,
                    SearchHit {
                        meeting_id,
                        kind: *kind,
                        start: (*kind == DocKind::Segment).then_some(*start),
                        speaker: Some(speaker.clone()).filter(|s| !s.is_empty()),
                        snippet,
                        text: body.clone(),
                        rank: 0.0,
                    },
                ))
            })
            .collect();
        hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.total_cmp(&b.1)));
        Ok(hits.into_iter().next().map(|(_, _, hit)| hit))
    }

    pub fn matching_meeting_ids(&self, text: &str) -> Result<Vec<Uuid>> {
        let Some(expression) = fts_query(text, MatchMode::All) else {
            return Ok(Vec::new());
        };
        self.with_db(|db| {
            if !table_exists(db, "docs")? {
                return Ok(Vec::new());
            }
            let mut statement = db.prepare(matching_meeting_ids_sql(db, &expression))?;
            let ids: Vec<String> = statement
                .query_map([expression], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            Ok(ids
                .iter()
                .filter_map(|id| Uuid::parse_str(id).ok())
                .collect())
        })
    }

    pub fn search_screen(
        &self,
        text: &str,
        day: Option<NaiveDate>,
        app: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ScreenMoment>> {
        Ok(self
            .search_screen_hits(text, day, app, limit)?
            .into_iter()
            .map(|h| h.moment)
            .collect())
    }

    pub fn search_screen_hits(
        &self,
        text: &str,
        day: Option<NaiveDate>,
        app: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ScreenHit>> {
        let interval = day.map(crate::time::local_day_bounds);
        let hits = self.search_ocr(text, MatchMode::All, interval, app, limit)?;
        if !hits.is_empty() {
            return Ok(hits);
        }
        self.search_ocr(text, MatchMode::Any, interval, app, limit)
    }

    pub fn search_ocr(
        &self,
        text: &str,
        mode: MatchMode,
        interval: Option<(DateTime<Utc>, DateTime<Utc>)>,
        app: Option<&str>,
        limit: usize,
    ) -> Result<Vec<ScreenHit>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let Some(expression) = fts_query(text, mode) else {
            return Ok(Vec::new());
        };
        self.with_db(|db| {
            if !table_exists(db, "ocr_fts")? || !table_exists(db, "screenshots")? {
                return Ok(Vec::new());
            }
            let ranked = ranked_screen_text(db, &expression, interval, app, limit)?;
            screen_hits(db, &expression, ranked)
        })
    }

    pub fn saved_moments(&self) -> Result<Vec<ScreenMoment>> {
        self.with_db(|db| {
            if !table_exists(db, "screen_bookmarks")? {
                return Ok(Vec::new());
            }
            let columns = crate::timeline::screen_columns(db)?;
            let mut statement = db.prepare(&format!(
                "SELECT {columns} FROM screenshots AS shot JOIN screen_bookmarks AS bookmark \
                 ON bookmark.snapshot_id = shot.id ORDER BY bookmark.created_at DESC"
            ))?;
            let rows = statement.query_map([], crate::timeline::screen_moment_from_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }
}

type RankedText = (i64, i64, f64, i64);

fn ranked_screen_text(
    db: &Connection,
    expression: &str,
    interval: Option<(DateTime<Utc>, DateTime<Utc>)>,
    app: Option<&str>,
    limit: usize,
) -> Result<Vec<RankedText>> {
    let mut conditions = vec![
        "ocr_fts MATCH ?1".to_string(),
        "CAST(ocr_fts.snapshot_id AS INTEGER) > 0".to_string(),
    ];
    let mut values: Vec<rusqlite::types::Value> = vec![expression.to_string().into()];
    if let Some((start, end)) = interval {
        values.push(to_epoch(start).into());
        conditions.push(format!("CAST(ocr_fts.ts AS REAL) >= ?{}", values.len()));
        values.push(to_epoch(end).into());
        conditions.push(format!("CAST(ocr_fts.ts AS REAL) < ?{}", values.len()));
    }
    if let Some(app) = app.map(str::trim).filter(|a| !a.is_empty()) {
        values.push(app.to_string().into());
        conditions.push(format!("ocr_fts.app = ?{} COLLATE NOCASE", values.len()));
    }
    let sql = format!(
        "WITH candidates AS (
            SELECT CAST(ocr_fts.snapshot_id AS INTEGER) AS snapshot_id,
                   CAST(ocr_fts.ts AS REAL) AS captured_at,
                   ocr_fts.rowid AS text_row,
                   ocr_fts.rank AS match_rank,
                   CASE WHEN shot.similarity_group > 0
                        THEN 'group:' || CAST(shot.similarity_group AS TEXT)
                        ELSE 'fallback:' || lower(CAST(ocr_fts.app AS TEXT)) || char(31)
                             || lower(CAST(ocr_fts.window_title AS TEXT)) || char(31)
                             || strftime('%Y-%m-%d', CAST(ocr_fts.ts AS REAL), 'unixepoch', 'localtime')
                   END AS deduplication_key
            FROM ocr_fts JOIN screenshots AS shot ON shot.id = CAST(ocr_fts.snapshot_id AS INTEGER)
            WHERE {}
        ), grouped AS (
            SELECT *, ROW_NUMBER() OVER (PARTITION BY deduplication_key
                                         ORDER BY match_rank, captured_at DESC, snapshot_id) AS evidence_rank,
                      COUNT(*) OVER (PARTITION BY deduplication_key) AS capture_count
            FROM candidates
        )
        SELECT snapshot_id, text_row, match_rank, capture_count FROM grouped
        WHERE evidence_rank = 1 ORDER BY match_rank, captured_at DESC, snapshot_id LIMIT {limit}",
        conditions.join(" AND ")
    );
    let mut statement = db.prepare(&sql)?;
    let rows = statement
        .query_map(params_from_iter(values.iter()), |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

fn screen_hits(
    db: &Connection,
    expression: &str,
    ranked: Vec<RankedText>,
) -> Result<Vec<ScreenHit>> {
    let columns = crate::timeline::screen_columns(db)?;
    let mut moment_statement = db.prepare(&format!(
        "SELECT {columns} FROM screenshots AS shot \
         LEFT JOIN screen_bookmarks AS bookmark ON bookmark.snapshot_id = shot.id WHERE shot.id = ?1"
    ))?;
    let mut snippet_statement = db.prepare(
        "SELECT snippet(ocr_fts, 0, '«', '»', '…', 14) FROM ocr_fts WHERE ocr_fts MATCH ?1 AND rowid = ?2 \
         AND CAST(ocr_fts.snapshot_id AS INTEGER) = ?3",
    )?;
    let mut hits = Vec::new();
    for (id, text_row, rank, count) in ranked {
        let snippet: Option<String> = snippet_statement
            .query_row(rusqlite::params![expression, text_row, id], |row| {
                row.get(0)
            })
            .optional()?;
        let Some(snippet) = snippet else { continue };
        if let Some(moment) = moment_statement
            .query_row([id], crate::timeline::screen_moment_from_row)
            .optional()?
        {
            hits.push(ScreenHit {
                moment,
                snippet,
                rank,
                capture_count: count.max(1) as usize,
            });
        }
    }
    Ok(hits)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScreenHit {
    pub moment: ScreenMoment,
    pub snippet: String,
    pub rank: f64,
    pub capture_count: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_builder_matches_swift() {
        assert_eq!(
            fts_query("redis cluster", MatchMode::All).as_deref(),
            Some("\"redis\" \"cluster\" *")
        );
        assert_eq!(
            fts_query("  \"quoted\"  ", MatchMode::All).as_deref(),
            Some("\"quoted\" *")
        );
        assert_eq!(
            fts_query("what did we decide about caching", MatchMode::Any).as_deref(),
            Some("\"decide\" OR \"caching\"")
        );
        assert_eq!(
            fts_query("what is it", MatchMode::Any).as_deref(),
            Some("\"what\" OR \"is\" OR \"it\"")
        );
        assert_eq!(fts_query("   ", MatchMode::All), None);
    }

    #[test]
    fn a_snippet_never_comes_from_text_that_reused_the_row_after_ranking() {
        let dir = tempfile::tempdir().unwrap();
        let paths = crate::LibraryPaths::new(dir.path());
        let library = Library::open(paths.clone()).unwrap();
        let writer = Library::open(paths).unwrap();
        let capture = |app: &str, text: &str| crate::screen::ScreenCapture {
            ts: DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
            app: app.into(),
            text: text.into(),
            text_source: "ocr".into(),
            ..Default::default()
        };
        let first = library
            .insert_screen_capture(&capture("First", "report on first invoice"))
            .unwrap();
        let expression = fts_query("report", MatchMode::All).unwrap();
        let text_row = |library: &Library, id: i64| -> i64 {
            library
                .with_db(|db| {
                    Ok(db.query_row(
                        "SELECT rowid FROM ocr_metadata WHERE snapshot_id = ?1",
                        [id],
                        |row| row.get(0),
                    )?)
                })
                .unwrap()
        };
        let freed = text_row(&library, first);
        library
            .with_db(|db| {
                let rank = || ranked_screen_text(db, &expression, None, Some("First"), 6);
                let undisturbed = screen_hits(db, &expression, rank()?)?;
                assert_eq!(undisturbed.len(), 1);
                assert_eq!(undisturbed[0].snippet, "«report» on first invoice");

                let ranked = rank()?;
                writer.with_db(|other| {
                    other.execute("DELETE FROM ocr_fts WHERE rowid = ?1", [freed])?;
                    other.execute("DELETE FROM ocr_metadata WHERE rowid = ?1", [freed])?;
                    Ok(())
                })?;
                let second =
                    writer.insert_screen_capture(&capture("Second", "report on second invoice"))?;
                assert_eq!(
                    text_row(&writer, second),
                    freed,
                    "the row id must be reused"
                );

                assert_eq!(screen_hits(db, &expression, ranked)?, []);
                Ok(())
            })
            .unwrap();
        let left = library.screen_moment(first).unwrap();
        assert!(left.is_some(), "the screenshot outlives its text");
    }

    fn semantic_library() -> (tempfile::TempDir, Library, Meeting) {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(crate::LibraryPaths::new(dir.path())).unwrap();
        let meeting = library
            .create_meeting("Design review", "Zoom", crate::time::now_seconds())
            .unwrap();
        let segment = |start: f64, text: &str| Segment {
            start,
            end: start + 5.0,
            speaker: "them".into(),
            text: text.into(),
            confidence: None,
            timing_precision: None,
            attribution: None,
        };
        library
            .save_transcript(
                &meeting,
                &Transcript {
                    segments: vec![
                        segment(10.0, "We should keep the launch small."),
                        segment(20.0, "Pricing stays the same until spring."),
                        segment(400.0, "Pricing comes back in the next call."),
                    ],
                    ..Default::default()
                },
            )
            .unwrap();
        library
            .save_summary(
                &meeting,
                "We agreed to keep the launch small.\n\nNo new pricing.",
            )
            .unwrap();
        library
            .save_notes(&meeting, "Remember the launch list")
            .unwrap();
        library.reindex_meeting(&meeting).unwrap();
        (dir, library, meeting)
    }

    #[test]
    fn a_meaning_match_finds_the_transcript_rows_it_covers() {
        let (_dir, library, meeting) = semantic_library();
        let chunk =
            "them: We should keep the launch small.\nthem: Pricing stays the same until spring.";
        let hit = library
            .semantic_passage(meeting.id, 10.0, chunk, "pricing")
            .unwrap()
            .unwrap();
        assert_eq!(hit.kind, DocKind::Segment);
        assert_eq!(hit.start, Some(20.0));
        assert!(hit.snippet.contains("Pricing stays"), "{}", hit.snippet);
        assert_eq!(hit.meeting_id, meeting.id);
    }

    #[test]
    fn a_meaning_match_on_a_summary_or_notes_shows_that_passage() {
        let (_dir, library, meeting) = semantic_library();
        let hit = library
            .semantic_passage(
                meeting.id,
                0.0,
                "We agreed to keep the launch small.",
                "launch",
            )
            .unwrap()
            .unwrap();
        assert_eq!(hit.kind, DocKind::Summary);
        assert_eq!(hit.start, None);
        let notes = format!("{NOTES_CHUNK_MARKER}Remember the launch list");
        let hit = library
            .semantic_passage(meeting.id, 0.0, &notes, "launch")
            .unwrap()
            .unwrap();
        assert_eq!(hit.kind, DocKind::Notes);
    }

    #[test]
    fn a_meaning_match_without_a_passage_or_on_a_deleted_meeting_is_dropped() {
        let (_dir, library, meeting) = semantic_library();
        assert!(
            library
                .semantic_passage(meeting.id, 10.0, "them: something never said", "x")
                .unwrap()
                .is_none()
        );
        let text = "We agreed to keep the launch small.";
        assert!(
            library
                .semantic_passage(meeting.id, 0.0, text, "launch")
                .unwrap()
                .is_some()
        );
        library.delete_meeting(&meeting).unwrap();
        assert!(
            library
                .semantic_passage(meeting.id, 0.0, text, "launch")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn corrections_are_indexed_when_the_newest_file_time_is_unchanged() {
        let (_dir, library, meeting) = semantic_library();
        let folder = library.meeting_dir(&meeting);
        let future = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(folder.join("transcript.json"))
            .unwrap()
            .set_modified(future)
            .unwrap();
        library.reindex_meeting(&meeting).unwrap();
        let before = source_mtime(&folder);
        library
            .save_notes(&meeting, "Revised zircon notes")
            .unwrap();
        assert_eq!(before, source_mtime(&folder));
        library.reindex_meeting(&meeting).unwrap();
        assert_eq!(
            library
                .search(&SearchQuery::new("zircon", 10))
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn renaming_preserves_artifacts_and_replaces_the_searchable_title() {
        let (_dir, library, mut meeting) = semantic_library();
        assert!(library.rename_meeting(&meeting, "Live").is_err());
        meeting.ended_at = Some(meeting.started_at + chrono::Duration::minutes(30));
        meeting.calendar_title = Some("Calendar".into());
        library.save_meeting(&meeting).unwrap();
        let notes = library.notes(&meeting).unwrap();
        let transcript = library.transcript(&meeting).unwrap();
        assert!(library.rename_meeting(&meeting, "\t   \n").is_err());
        library
            .rename_meeting(&meeting, "  Meeting  about\nZircon / 設計  ")
            .unwrap();
        let updated = library.meeting(meeting.id).unwrap().unwrap();
        assert_eq!(updated.display_title(), "Meeting about Zircon / 設計");
        assert_eq!(updated.relative_path, meeting.relative_path);
        assert_eq!(updated.calendar_title, meeting.calendar_title);
        assert_eq!(library.notes(&updated).unwrap(), notes);
        assert_eq!(library.transcript(&updated).unwrap(), transcript);
        assert!(
            !library
                .search(&SearchQuery::new("Zircon", 10))
                .unwrap()
                .is_empty()
        );
        assert!(
            library
                .search(&SearchQuery::new("Design", 10))
                .unwrap()
                .is_empty()
        );
        library.save_notes(&meeting, "Delayed notes").unwrap();
        library.reindex_meeting(&meeting).unwrap();
        assert_eq!(
            library
                .search(&SearchQuery::new("Delayed", 10))
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            library
                .search(&SearchQuery::new("Zircon", 10))
                .unwrap()
                .len(),
            1
        );
        library.delete_meeting(&updated).unwrap();
        assert!(library.rename_meeting(&meeting, "Gone").is_err());
        assert!(!library.meeting_dir(&meeting).exists());
    }

    #[test]
    fn the_meetings_filter_finds_the_meetings_stored_with_the_text() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(crate::LibraryPaths::new(dir.path())).unwrap();
        let meetings: Vec<String> = (0..8)
            .map(|_| crate::ids::uuid_upper(&Uuid::new_v4()))
            .collect();
        let long = "long summary about pricing ".repeat(2_000);
        let texts = [
            "Pricing plan for the spring launch",
            "The plan changes pricing",
            "Sastanak je u četvrtak, ponuda ide sutra",
            "Састанак о понуди: понуда је спремна",
            "Café naïve résumé",
            "pricing AND plan NEAR(topic)",
            "a_b path\\name isn't here, 50% done",
            "深色模式下设置页面有几行字对比度太低",
            long.as_str(),
        ];
        library
            .with_db(|db| {
                for (row, text) in texts.iter().cycle().take(texts.len() * 3).enumerate() {
                    let owner = &meetings[row % meetings.len()];
                    db.execute(
                        "INSERT INTO docs (text, meeting_id, kind, start, speaker) VALUES (?1, ?2, 'segment', 0.0, 'Me')",
                        params![text, owner],
                    )?;
                    let mapped = match row % 3 {
                        0 => Some(owner),
                        1 => None,
                        _ => Some(&meetings[(row + 1) % meetings.len()]),
                    };
                    if let Some(mapped) = mapped {
                        db.execute(
                            "INSERT INTO search_document_rows (doc_rowid, meeting_id) VALUES (?1, ?2)",
                            params![db.last_insert_rowid(), mapped],
                        )?;
                    }
                }
                db.execute(
                    "INSERT INTO deleted_meetings (meeting_id, deleted_at) VALUES (?1, 1.0)",
                    [&meetings[0]],
                )?;
                Ok(())
            })
            .unwrap();
        let removed = Uuid::parse_str(&meetings[0]).unwrap();
        let from_full_rows = |query: &str| -> Vec<Uuid> {
            let Some(expression) = fts_query(query, MatchMode::All) else {
                return Vec::new();
            };
            library
                .with_db(|db| {
                    let mut statement = db.prepare(
                        "SELECT DISTINCT meeting_id FROM docs WHERE docs MATCH ?1 AND NOT EXISTS \
                         (SELECT 1 FROM deleted_meetings AS deleted WHERE deleted.meeting_id = docs.meeting_id)",
                    )?;
                    let ids: Vec<String> = statement
                        .query_map([expression], |row| row.get(0))?
                        .collect::<rusqlite::Result<_>>()?;
                    Ok(ids.iter().filter_map(|id| Uuid::parse_str(id).ok()).collect())
                })
                .unwrap()
        };
        let long_query = "pricing ".repeat(400);
        let long_word = "x".repeat(20_000);
        let mut answered = 0;
        for query in [
            "p",
            "pri",
            "pricing",
            "pricing plan",
            "plan pricing",
            "PRICING",
            "missing",
            "čet",
            "cet",
            "четвртак",
            "понуда",
            "пон",
            "café",
            "cafe",
            "\"pricing\"",
            "pricing\"",
            "\"",
            "pricing AND plan",
            "NOT pricing",
            "NEAR(pricing plan)",
            "text:pricing",
            "pric*",
            "*",
            "(pricing",
            "50%",
            "a_b",
            "'",
            "",
            " ",
            "深色",
            "对比度",
            long_query.as_str(),
            long_word.as_str(),
        ] {
            let found = library.matching_meeting_ids(query).unwrap();
            assert_eq!(found, from_full_rows(query), "{query:.40}");
            assert!(!found.contains(&removed));
            answered += usize::from(!found.is_empty());
        }
        assert!(answered > 15, "{answered}");
    }

    #[test]
    fn the_meetings_filter_reads_stored_rows_directly_with_and_without_planner_statistics() {
        let (_dir, library, meeting) = semantic_library();
        assert_eq!(
            library.matching_meeting_ids("pricing").unwrap(),
            vec![meeting.id]
        );
        library
            .with_db(|db| {
                for analyzed in [false, true] {
                    if analyzed {
                        db.execute_batch("ANALYZE")?;
                    }
                    assert_eq!(table_exists(db, "sqlite_stat1")?, analyzed);
                    let sql = matching_meeting_ids_sql(db, "\"a\" *");
                    let plan = query_plan(db, sql, "\"a\" *")?;
                    assert!(
                        plan.iter().any(|step| step
                            == "SEARCH stored USING INTEGER PRIMARY KEY (rowid=?)"),
                        "{plan:?}"
                    );
                }
                Ok(())
            })
            .unwrap();
        library.delete_meeting(&meeting).unwrap();
        assert!(library.matching_meeting_ids("pricing").unwrap().is_empty());
    }

    #[test]
    fn stale_statistics_never_scan_the_stored_rows_for_every_match() {
        let dir = tempfile::tempdir().unwrap();
        let open = || Library::open(crate::LibraryPaths::new(dir.path())).unwrap();
        let meetings: Vec<Uuid> = (0..501).map(|_| Uuid::new_v4()).collect();
        let add = |db: &Connection, id: &Uuid| {
            db.execute(
                "INSERT INTO docs (text, meeting_id, kind, start, speaker) VALUES ('pricing', ?1, 'segment', 0.0, 'Me')",
                [crate::ids::uuid_upper(id)],
            )
        };
        open()
            .with_db(|db| {
                add(db, &meetings[0])?;
                db.execute_batch("ANALYZE")?;
                for id in &meetings[1..] {
                    add(db, id)?;
                }
                Ok(())
            })
            .unwrap();
        let library = open();
        library
            .with_db(|db| {
                let sql = matching_meeting_ids_sql(db, "\"pricing\" *");
                let plan = query_plan(db, sql, "\"pricing\" *")?;
                assert!(
                    !plan.iter().any(|step| step.starts_with("SCAN stored")),
                    "{plan:?}"
                );
                Ok(())
            })
            .unwrap();
        assert_eq!(library.matching_meeting_ids("pricing").unwrap(), meetings);
    }

    #[test]
    fn indexes_searches_and_tombstones() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(crate::LibraryPaths::new(dir.path())).unwrap();
        let meeting = library
            .create_meeting("Design review", "Zoom", crate::time::now_seconds())
            .unwrap();
        library
            .save_transcript(
                &meeting,
                &Transcript {
                    segments: vec![Segment {
                        start: 12.0,
                        end: 20.0,
                        speaker: "them".into(),
                        text: "Let's lock the caching layer with Redis.".into(),
                        confidence: None,
                        timing_precision: None,
                        attribution: None,
                    }],
                    speaker_aliases: [("them".to_string(), "Maya Chen".to_string())]
                        .into_iter()
                        .collect(),
                    ..Default::default()
                },
            )
            .unwrap();
        library.save_notes(&meeting, "Café décor budget").unwrap();
        assert_eq!(library.reindex_stale().unwrap(), 1);
        assert_eq!(library.reindex_stale().unwrap(), 0);

        let hits = library.search(&SearchQuery::new("redis cach", 10)).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].kind, DocKind::Segment);
        assert_eq!(hits[0].start, Some(12.0));
        assert_eq!(hits[0].speaker.as_deref(), Some("Maya Chen"));
        assert!(hits[0].snippet.contains("«Redis»"), "{}", hits[0].snippet);

        assert_eq!(
            library.search(&SearchQuery::new("cafe decor", 10)).unwrap()[0].kind,
            DocKind::Notes
        );
        let titles = SearchQuery {
            kinds: Some(vec![DocKind::Title]),
            ..SearchQuery::new("design", 10)
        };
        assert_eq!(library.search(&titles).unwrap().len(), 1);
        assert_eq!(
            library
                .search(&SearchQuery::new("what about redis", 10))
                .unwrap()
                .len(),
            1
        );

        library.save_notes(&meeting, "").unwrap();
        library.reindex_meeting(&meeting).unwrap();
        assert!(
            library
                .search(&SearchQuery::new("decor", 10))
                .unwrap()
                .is_empty()
        );

        library.delete_meeting(&meeting).unwrap();
        assert!(
            library
                .search(&SearchQuery::new("redis", 10))
                .unwrap()
                .is_empty()
        );
    }
}
