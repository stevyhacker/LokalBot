use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use anyhow::Result;
use chrono::{DateTime, Datelike, NaiveDate, TimeZone, Utc};
use regex::Regex;
use rusqlite::{Connection, params};
use serde::Serialize;
use uuid::Uuid;

use lokalbot_core::{Library, Meeting, ProjectCuration, ids};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS repeatmem_indexed_meetings (
    meeting_id TEXT PRIMARY KEY,
    source_mtime REAL NOT NULL,
    started_at REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS repeatmem_entities (
    entity_id INTEGER PRIMARY KEY AUTOINCREMENT,
    dimension TEXT NOT NULL,
    canonical_key TEXT NOT NULL,
    display_name TEXT NOT NULL,
    UNIQUE(dimension, canonical_key)
);
CREATE TABLE IF NOT EXISTS repeatmem_aliases (
    alias TEXT NOT NULL,
    entity_id INTEGER NOT NULL REFERENCES repeatmem_entities(entity_id) ON DELETE CASCADE,
    PRIMARY KEY(alias, entity_id)
);
CREATE TABLE IF NOT EXISTS repeatmem_postings (
    entity_id INTEGER NOT NULL REFERENCES repeatmem_entities(entity_id) ON DELETE CASCADE,
    meeting_id TEXT NOT NULL,
    started_at REAL NOT NULL,
    source_kind TEXT NOT NULL,
    action_status TEXT NOT NULL DEFAULT '',
    PRIMARY KEY(entity_id, meeting_id, source_kind)
);
CREATE INDEX IF NOT EXISTS idx_repeatmem_postings_meeting ON repeatmem_postings(meeting_id);
CREATE INDEX IF NOT EXISTS idx_repeatmem_aliases_alias ON repeatmem_aliases(alias);
";

#[derive(Clone, Debug, Serialize)]
pub struct IndexStats {
    pub indexed_meetings: usize,
    pub entities: usize,
    pub aliases: usize,
    pub postings: usize,
    pub sqlite_bytes_before: u64,
    pub sqlite_bytes_after: u64,
    pub sqlite_bytes_delta: i64,
    pub repeatmem_payload_bytes: u64,
    pub build_ms: f64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectionExpr {
    Key(i64),
    And(Vec<SelectionExpr>),
    Or(Vec<SelectionExpr>),
    Not(Box<SelectionExpr>),
    None,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct TruthCube {
    required: BTreeSet<i64>,
    forbidden: BTreeSet<i64>,
}

#[derive(Clone, Debug)]
pub struct RankedHit {
    pub meeting_id: Uuid,
    pub distance: usize,
    pub idf_sum: f64,
    pub started_at: f64,
}

#[derive(Clone, Debug)]
pub struct QueryPlan {
    pub expr: SelectionExpr,
    pub matched_keys: Vec<String>,
    pub excluded_meetings: HashSet<Uuid>,
}

pub fn ensure_schema(library: &Library) -> Result<()> {
    library.with_db(|db| {
        db.execute_batch(SCHEMA)?;
        Ok(())
    })
}

pub fn sqlite_file_bytes(library: &Library) -> u64 {
    let base = library.paths().database();
    let mut total = std::fs::metadata(&base).map(|m| m.len()).unwrap_or(0);
    for suffix in ["-wal", "-shm"] {
        let mut p = base.as_os_str().to_os_string();
        p.push(suffix);
        total += std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
    }
    total
}

fn fold_key(raw: &str) -> String {
    let folded = ids::fold(raw);
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn month_name(month: u32) -> &'static str {
    match month {
        1 => "january",
        2 => "february",
        3 => "march",
        4 => "april",
        5 => "may",
        6 => "june",
        7 => "july",
        8 => "august",
        9 => "september",
        10 => "october",
        11 => "november",
        12 => "december",
        _ => "",
    }
}

fn month_abbrev(month: u32) -> &'static str {
    match month {
        1 => "jan",
        2 => "feb",
        3 => "mar",
        4 => "apr",
        5 => "may",
        6 => "jun",
        7 => "jul",
        8 => "aug",
        9 => "sep",
        10 => "oct",
        11 => "nov",
        12 => "dec",
        _ => "",
    }
}

fn month_from_word(word: &str) -> Option<u32> {
    match word {
        "january" | "jan" => Some(1),
        "february" | "feb" => Some(2),
        "march" | "mar" => Some(3),
        "april" | "apr" => Some(4),
        "may" => Some(5),
        "june" | "jun" => Some(6),
        "july" | "jul" => Some(7),
        "august" | "aug" => Some(8),
        "september" | "sep" | "sept" => Some(9),
        "october" | "oct" => Some(10),
        "november" | "nov" => Some(11),
        "december" | "dec" => Some(12),
        _ => None,
    }
}

fn upsert_entity(
    db: &Connection,
    dimension: &str,
    canonical_key: &str,
    display_name: &str,
    aliases: &[String],
) -> Result<i64> {
    db.execute(
        "INSERT OR IGNORE INTO repeatmem_entities(dimension, canonical_key, display_name) VALUES (?1, ?2, ?3)",
        params![dimension, canonical_key, display_name],
    )?;
    let entity_id: i64 = db.query_row(
        "SELECT entity_id FROM repeatmem_entities WHERE dimension = ?1 AND canonical_key = ?2",
        params![dimension, canonical_key],
        |row| row.get(0),
    )?;
    let mut all_aliases = BTreeSet::new();
    if !canonical_key.is_empty() {
        all_aliases.insert(canonical_key.to_string());
    }
    for alias in aliases {
        let norm = fold_key(alias);
        if norm.len() >= 2 {
            all_aliases.insert(norm);
        }
    }
    for alias in all_aliases {
        db.execute(
            "INSERT OR IGNORE INTO repeatmem_aliases(alias, entity_id) VALUES (?1, ?2)",
            params![alias, entity_id],
        )?;
    }
    Ok(entity_id)
}

fn add_posting(
    db: &Connection,
    entity_id: i64,
    meeting_id_upper: &str,
    started_at: f64,
    source_kind: &str,
    action_status: &str,
) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO repeatmem_postings(entity_id, meeting_id, started_at, source_kind, action_status) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![entity_id, meeting_id_upper, started_at, source_kind, action_status],
    )?;
    Ok(())
}

fn person_aliases(name: &str) -> Vec<String> {
    let norm = fold_key(name);
    let mut out = vec![norm.clone()];
    let parts: Vec<&str> = norm.split_whitespace().collect();
    if parts.len() >= 2 && parts[0].len() >= 3 {
        out.push(parts[0].to_string());
    }
    out
}

pub struct ProjectMatcher {
    defs: Vec<(String, Vec<String>, Vec<HashSet<String>>)>,
}

impl ProjectMatcher {
    pub fn from_library(library: &Library, extra_project_names: &[String]) -> Self {
        let curation = library.project_curation().unwrap_or_default();
        let mut defs: Vec<(String, Vec<String>, Vec<HashSet<String>>)> = Vec::new();
        for tracked in &curation.tracked {
            let mut aliases: Vec<String> = tracked.other_names.clone();
            aliases.push(tracked.name.clone());
            let term_sets: Vec<HashSet<String>> = aliases
                .iter()
                .map(|a| lokalbot_core::projects::significant_terms(a))
                .filter(|s| !s.is_empty())
                .collect();
            defs.push((tracked.name.clone(), aliases, term_sets));
        }
        for name in extra_project_names {
            let norm = fold_key(name);
            if !defs.iter().any(|(n, _, _)| fold_key(n) == norm) {
                let terms = lokalbot_core::projects::significant_terms(name);
                if !terms.is_empty() {
                    defs.push((name.clone(), vec![name.clone()], vec![terms]));
                }
            }
        }
        Self { defs }
    }
}

pub fn index_one(library: &Library, meeting: &Meeting, matcher: &ProjectMatcher) -> Result<()> {
    index_meeting(library, meeting, &matcher.defs)
}

pub fn collect_stats(library: &Library, bytes_before: u64, build_ms: f64) -> Result<IndexStats> {
    let bytes_after = sqlite_file_bytes(library);
    let (indexed_meetings, entities, aliases, postings, payload_bytes) = library.with_db(|db| {
        let im: i64 =
            db.query_row("SELECT COUNT(*) FROM repeatmem_indexed_meetings", [], |r| r.get(0))?;
        let en: i64 = db.query_row("SELECT COUNT(*) FROM repeatmem_entities", [], |r| r.get(0))?;
        let al: i64 = db.query_row("SELECT COUNT(*) FROM repeatmem_aliases", [], |r| r.get(0))?;
        let po: i64 = db.query_row("SELECT COUNT(*) FROM repeatmem_postings", [], |r| r.get(0))?;
        let payload: i64 = db.query_row(
            "SELECT
                COALESCE((SELECT SUM(LENGTH(meeting_id) + 16) FROM repeatmem_indexed_meetings), 0) +
                COALESCE((SELECT SUM(8 + LENGTH(dimension) + LENGTH(canonical_key) + LENGTH(display_name)) FROM repeatmem_entities), 0) +
                COALESCE((SELECT SUM(LENGTH(alias) + 8) FROM repeatmem_aliases), 0) +
                COALESCE((SELECT SUM(8 + LENGTH(meeting_id) + 8 + LENGTH(source_kind) + LENGTH(action_status)) FROM repeatmem_postings), 0)",
            [],
            |r| r.get(0),
        )?;
        Ok((im as usize, en as usize, al as usize, po as usize, payload as u64))
    })?;
    Ok(IndexStats {
        indexed_meetings,
        entities,
        aliases,
        postings,
        sqlite_bytes_before: bytes_before,
        sqlite_bytes_after: bytes_after,
        sqlite_bytes_delta: bytes_after as i64 - bytes_before as i64,
        repeatmem_payload_bytes: payload_bytes,
        build_ms,
    })
}

pub fn index_all(library: &Library, extra_project_names: &[String]) -> Result<IndexStats> {
    let bytes_before = sqlite_file_bytes(library);
    let started = std::time::Instant::now();
    ensure_schema(library)?;
    let matcher = ProjectMatcher::from_library(library, extra_project_names);
    let meetings = library.list_meetings()?;

    for meeting in &meetings {
        index_one(library, meeting, &matcher)?;
    }

    let build_ms = started.elapsed().as_secs_f64() * 1000.0;
    collect_stats(library, bytes_before, build_ms)
}

pub fn delete_meeting_postings(library: &Library, meeting_id: Uuid) -> Result<()> {
    let upper = ids::uuid_upper(&meeting_id);
    library.with_db(|db| {
        db.execute(
            "DELETE FROM repeatmem_postings WHERE meeting_id = ?1",
            [&upper],
        )?;
        db.execute(
            "DELETE FROM repeatmem_indexed_meetings WHERE meeting_id = ?1",
            [&upper],
        )?;
        Ok(())
    })
}

fn index_meeting(
    library: &Library,
    meeting: &Meeting,
    project_defs: &[(String, Vec<String>, Vec<HashSet<String>>)],
) -> Result<()> {
    let upper = ids::uuid_upper(&meeting.id);
    let started_epoch = lokalbot_core::time::to_epoch(meeting.started_at);
    let mtime = lokalbot_core::search::source_mtime(&library.meeting_dir(meeting));
    let summary = library.summary(meeting)?.unwrap_or_default();
    let transcript = library.transcript(meeting)?;
    let outcomes = library.outcomes(meeting)?;

    let mut searchable_text = format!("{}\n{}", meeting.title, summary);
    if let Some(ref tr) = transcript {
        for seg in &tr.segments {
            searchable_text.push('\n');
            searchable_text.push_str(&seg.text);
        }
    }
    if let Some(ref oc) = outcomes {
        for a in &oc.action_items {
            searchable_text.push('\n');
            searchable_text.push_str(&a.text);
        }
        for d in &oc.decision_records {
            searchable_text.push('\n');
            searchable_text.push_str(&d.text);
        }
    }
    let words = lokalbot_core::projects::words(&searchable_text);

    let mut matched_projects: Vec<&(String, Vec<String>, Vec<HashSet<String>>)> = Vec::new();
    for def in project_defs {
        if lokalbot_core::projects::matches_words(&def.2, &words) {
            matched_projects.push(def);
        }
    }

    let mut participants: BTreeSet<String> = BTreeSet::new();
    if let Some(hints) = &meeting.participant_name_hints {
        for hint in hints {
            let trimmed = hint.trim();
            if !trimmed.is_empty() {
                participants.insert(trimmed.to_string());
            }
        }
    }
    if let Some(cal) = &meeting.calendar_participant_identities {
        for person in cal {
            if let Some(name) = person
                .name
                .as_deref()
                .map(str::trim)
                .filter(|n| !n.is_empty())
            {
                participants.insert(name.to_string());
            }
        }
    }
    if let Some(ref tr) = transcript {
        let roster = tr.speaker_roster();
        for name in roster.values() {
            let trimmed = name.trim();
            let lower = trimmed.to_lowercase();
            if !trimmed.is_empty()
                && !matches!(
                    lower.as_str(),
                    "me" | "local" | "them" | "remote" | "speaker"
                )
                && !lower.starts_with("speaker ")
                && !lower.starts_with("local ")
                && !lower.starts_with("remote ")
            {
                participants.insert(trimmed.to_string());
            }
        }
    }

    let y = meeting.started_at.year();
    let m = meeting.started_at.month();
    let d = meeting.started_at.day();
    let q = (m - 1) / 3 + 1;
    let date_entries: Vec<(String, String, Vec<String>)> = vec![
        (
            format!("{y:04}-{m:02}-{d:02}"),
            format!("{y:04}-{m:02}-{d:02}"),
            vec![format!("{y:04}-{m:02}-{d:02}")],
        ),
        (
            format!("{y:04}-{m:02}"),
            format!("{} {y:04}", month_name(m)),
            vec![
                format!("{y:04}-{m:02}"),
                format!("{} {y:04}", month_name(m)),
                format!("{} {y:04}", month_abbrev(m)),
            ],
        ),
        (
            format!("{y:04}-q{q}"),
            format!("Q{q} {y:04}"),
            vec![
                format!("{y:04}-q{q}"),
                format!("q{q} {y:04}"),
                format!("{y:04} q{q}"),
            ],
        ),
        (
            format!("{y:04}"),
            format!("{y:04}"),
            vec![format!("{y:04}")],
        ),
    ];

    library.with_db(|db| {
        db.execute("DELETE FROM repeatmem_postings WHERE meeting_id = ?1", [&upper])?;
        db.execute(
            "INSERT OR REPLACE INTO repeatmem_indexed_meetings(meeting_id, source_mtime, started_at) VALUES (?1, ?2, ?3)",
            params![upper, mtime, started_epoch],
        )?;

        for (name, aliases, _) in &matched_projects {
            let key = fold_key(name);
            if !key.is_empty() {
                let eid = upsert_entity(db, "project", &key, name, aliases)?;
                add_posting(db, eid, &upper, started_epoch, "project", "")?;
            }
        }

        for person in &participants {
            let key = fold_key(person);
            if !key.is_empty() {
                let aliases = person_aliases(person);
                let eid = upsert_entity(db, "participant", &key, person, &aliases)?;
                add_posting(db, eid, &upper, started_epoch, "participant", "")?;
            }
        }

        for (key, display, aliases) in &date_entries {
            let eid = upsert_entity(db, "date", key, display, aliases)?;
            add_posting(db, eid, &upper, started_epoch, "date", "")?;
        }

        if let Some(ref oc) = outcomes {
            if oc.action_items.iter().any(|a| a.is_for_user) {
                let aliases = vec!["me".to_string(), "user".to_string(), "self".to_string()];
                let eid = upsert_entity(db, "action_owner", "me", "Me", &aliases)?;
                add_posting(db, eid, &upper, started_epoch, "outcome_user", "open")?;
            }
            for item in oc.other_action_items() {
                if let Some(owner) = item.owner.as_deref().map(str::trim).filter(|o| !o.is_empty()) {
                    let key = fold_key(owner);
                    if !key.is_empty() {
                        let aliases = person_aliases(owner);
                        let eid = upsert_entity(db, "action_owner", &key, owner, &aliases)?;
                        add_posting(db, eid, &upper, started_epoch, "outcome_other", "open")?;
                    }
                }
            }
        }
        Ok(())
    })
}

pub fn save_curation_projects(library: &Library, projects: &[(String, Vec<String>)]) -> Result<()> {
    let mut curation = ProjectCuration::default();
    let now = Utc::now();
    for (name, other_names) in projects {
        curation.tracked.push(lokalbot_core::model::TrackedProject {
            id: Uuid::new_v4(),
            name: name.clone(),
            other_names: other_names.clone(),
            created_at: now,
        });
    }
    library.save_project_curation(&curation)
}

#[derive(Clone, Debug)]
struct EntityRow {
    entity_id: i64,
    dimension: String,
    canonical_key: String,
    aliases: Vec<String>,
}

fn load_permitted_entities(
    library: &Library,
    allowed_ids: Option<&HashSet<Uuid>>,
    since: Option<DateTime<Utc>>,
    until: Option<DateTime<Utc>>,
) -> Result<(
    Vec<EntityRow>,
    HashMap<i64, HashSet<Uuid>>,
    HashMap<Uuid, f64>,
)> {
    let allowed_upper: Option<HashSet<String>> =
        allowed_ids.map(|set| set.iter().map(ids::uuid_upper).collect());
    let since_epoch = since.map(lokalbot_core::time::to_epoch);
    let until_epoch = until.map(lokalbot_core::time::to_epoch);

    library.with_db(|db| {
        let mut live_meetings: HashMap<Uuid, f64> = HashMap::new();
        {
            let mut stmt = db.prepare(
                "SELECT m.meeting_id, m.started_at
                 FROM repeatmem_indexed_meetings m
                 WHERE NOT EXISTS (
                     SELECT 1 FROM deleted_meetings d WHERE d.meeting_id = m.meeting_id
                 )",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)?))
            })?;
            for row in rows.flatten() {
                let (mid_str, ts) = row;
                if let Some(ref allowed) = allowed_upper
                    && !allowed.contains(&mid_str)
                {
                    continue;
                }
                if let Some(s) = since_epoch
                    && ts < s
                {
                    continue;
                }
                if let Some(u) = until_epoch
                    && ts >= u
                {
                    continue;
                }
                if let Ok(uuid) = Uuid::parse_str(&mid_str) {
                    live_meetings.insert(uuid, ts);
                }
            }
        }

        let mut postings: HashMap<i64, HashSet<Uuid>> = HashMap::new();
        {
            let mut stmt = db.prepare(
                "SELECT p.entity_id, p.meeting_id, p.started_at
                 FROM repeatmem_postings p
                 WHERE NOT EXISTS (
                     SELECT 1 FROM deleted_meetings d WHERE d.meeting_id = p.meeting_id
                 )",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, f64>(2)?,
                ))
            })?;
            for row in rows.flatten() {
                let (eid, mid_str, _ts) = row;
                let Ok(uuid) = Uuid::parse_str(&mid_str) else {
                    continue;
                };
                if !live_meetings.contains_key(&uuid) {
                    continue;
                }
                postings.entry(eid).or_default().insert(uuid);
            }
        }

        let mut aliases_by_eid: HashMap<i64, Vec<String>> = HashMap::new();
        {
            let mut stmt = db.prepare("SELECT alias, entity_id FROM repeatmem_aliases")?;
            let rows = stmt.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)))?;
            for row in rows.flatten() {
                if postings.contains_key(&row.1) {
                    aliases_by_eid.entry(row.1).or_default().push(row.0);
                }
            }
        }

        let mut entities: Vec<EntityRow> = Vec::new();
        {
            let mut stmt = db.prepare(
                "SELECT entity_id, dimension, canonical_key FROM repeatmem_entities ORDER BY entity_id",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?;
            for row in rows.flatten() {
                if !postings.contains_key(&row.0) {
                    continue;
                }
                let aliases = aliases_by_eid.remove(&row.0).unwrap_or_default();
                entities.push(EntityRow {
                    entity_id: row.0,
                    dimension: row.1,
                    canonical_key: row.2,
                    aliases,
                });
            }
        }

        Ok((entities, postings, live_meetings))
    })
}

static AS_OF_ISO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?P<bound>as of|before|prior to|by|until|on)\s+(\d{4}-\d{2}-\d{2})\b")
        .expect("valid regex")
});
static AS_OF_MONTH_DAY_YEAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?P<bound>as of|before|prior to|by|until|on)\s+(january|february|march|april|may|june|july|august|september|october|november|december|jan|feb|mar|apr|jun|jul|aug|sep|sept|oct|nov|dec)\s+(\d{1,2}),?\s+(\d{4})\b")
        .expect("valid regex")
});
static AS_OF_MONTH_DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?P<bound>as of|before|prior to|by|until|on)\s+(january|february|march|april|may|june|july|august|september|october|november|december|jan|feb|mar|apr|jun|jul|aug|sep|sept|oct|nov|dec)\s+(\d{1,2})\b")
        .expect("valid regex")
});
static MONTH_YEAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(january|february|march|april|may|june|july|august|september|october|november|december|jan|feb|mar|apr|jun|jul|aug|sep|sept|oct|nov|dec)\s+(\d{4})\b")
        .expect("valid regex")
});
static QUARTER_YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bQ([1-4])\s+(\d{4})\b").expect("valid regex"));

fn exclusive_end(date: NaiveDate, bound: &str) -> Option<NaiveDate> {
    if bound.eq_ignore_ascii_case("before") || bound.eq_ignore_ascii_case("prior to") {
        Some(date)
    } else {
        date.succ_opt()
    }
}

pub fn extract_temporal_bounds(
    query: &str,
    ref_time: Option<DateTime<Utc>>,
) -> (Option<DateTime<Utc>>, Option<DateTime<Utc>>, bool) {
    if let Some(caps) = AS_OF_ISO.captures(query)
        && let Ok(date) = NaiveDate::parse_from_str(&caps[2], "%Y-%m-%d")
        && let Some(end) = exclusive_end(date, &caps["bound"])
        && let Some(ndt) = end.and_hms_opt(0, 0, 0)
    {
        return (None, Some(Utc.from_utc_datetime(&ndt)), true);
    }
    if let Some(caps) = AS_OF_MONTH_DAY_YEAR.captures(query)
        && let Some(month) = month_from_word(&caps[2].to_lowercase())
        && let (Ok(day), Ok(year)) = (caps[3].parse::<u32>(), caps[4].parse::<i32>())
        && let Some(date) = NaiveDate::from_ymd_opt(year, month, day)
        && let Some(end) = exclusive_end(date, &caps["bound"])
        && let Some(ndt) = end.and_hms_opt(0, 0, 0)
    {
        return (None, Some(Utc.from_utc_datetime(&ndt)), true);
    }
    if let Some(caps) = AS_OF_MONTH_DAY.captures(query)
        && let Some(month) = month_from_word(&caps[2].to_lowercase())
        && let Ok(day) = caps[3].parse::<u32>()
    {
        let ref_dt = ref_time.unwrap_or_else(Utc::now);
        let mut year = ref_dt.year();
        if let Some(candidate) = NaiveDate::from_ymd_opt(year, month, day)
            && candidate > ref_dt.date_naive()
        {
            year -= 1;
        }
        if let Some(date) = NaiveDate::from_ymd_opt(year, month, day)
            && let Some(end) = exclusive_end(date, &caps["bound"])
            && let Some(ndt) = end.and_hms_opt(0, 0, 0)
        {
            return (None, Some(Utc.from_utc_datetime(&ndt)), true);
        }
    }
    if let Some(caps) = MONTH_YEAR.captures(query)
        && let Some(month) = month_from_word(&caps[1].to_lowercase())
        && let Ok(year) = caps[2].parse::<i32>()
        && let Some(start_date) = NaiveDate::from_ymd_opt(year, month, 1)
    {
        let (ny, nm) = if month == 12 {
            (year + 1, 1)
        } else {
            (year, month + 1)
        };
        if let Some(end_date) = NaiveDate::from_ymd_opt(ny, nm, 1)
            && let (Some(s), Some(e)) = (
                start_date.and_hms_opt(0, 0, 0),
                end_date.and_hms_opt(0, 0, 0),
            )
        {
            return (
                Some(Utc.from_utc_datetime(&s)),
                Some(Utc.from_utc_datetime(&e)),
                false,
            );
        }
    }
    if let Some(caps) = QUARTER_YEAR.captures(query)
        && let (Ok(q), Ok(year)) = (caps[1].parse::<u32>(), caps[2].parse::<i32>())
    {
        let start_month = (q - 1) * 3 + 1;
        let (ny, nm) = if q == 4 {
            (year + 1, 1)
        } else {
            (year, start_month + 3)
        };
        if let (Some(sd), Some(ed)) = (
            NaiveDate::from_ymd_opt(year, start_month, 1),
            NaiveDate::from_ymd_opt(ny, nm, 1),
        ) && let (Some(s), Some(e)) = (sd.and_hms_opt(0, 0, 0), ed.and_hms_opt(0, 0, 0))
        {
            return (
                Some(Utc.from_utc_datetime(&s)),
                Some(Utc.from_utc_datetime(&e)),
                false,
            );
        }
    }
    (None, None, false)
}

fn strip_possessive(text: &str) -> String {
    let lowered = ids::fold(text).replace(['’', '\''], "'");
    let cleaned = lowered.replace("'s", "");
    fold_key(&cleaned)
}

fn contains_phrase(haystack_padded: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let pat = format!(" {needle} ");
    haystack_padded.contains(&pat)
}

fn is_excluded_phrase(haystack_padded: &str, needle: &str) -> bool {
    for prefix in ["excluding ", "except ", "not ", "without ", "other than "] {
        if haystack_padded.contains(&format!(" {prefix}{needle} ")) {
            return true;
        }
    }
    false
}

fn has_user_commitment_intent(padded: &str) -> bool {
    let explicit_first_person_commit = [
        " commitment i ",
        " commitments i ",
        " i made ",
        " i commit ",
        " i committed ",
        " i promise ",
        " i promised ",
        " i agree ",
        " i agreed ",
        " i owe ",
        " did i promise ",
        " did i commit ",
        " did i agree ",
        " did i make ",
        " my commitment ",
        " my commitments ",
        " my action item ",
        " my action items ",
        " my follow up ",
        " my follow ups ",
        " am i responsible ",
        " i am responsible ",
    ]
    .iter()
    .any(|w| padded.contains(w));
    if explicit_first_person_commit {
        return true;
    }
    let has_my_commitment = padded.contains(" my ")
        && (padded.contains(" commitments ") || padded.contains(" action items "))
        && !padded.contains(" my meetings ");
    has_my_commitment
}

fn has_other_owner_intent(padded: &str) -> bool {
    [
        " owe ",
        " owes ",
        " assigned to ",
        " agree to deliver ",
        " agreed to deliver ",
        " promise ",
        " promised ",
        " commitments does ",
        " action items ",
        " action item ",
    ]
    .iter()
    .any(|w| padded.contains(w))
}

pub fn is_provenance_query(query: &str) -> bool {
    let cleaned = strip_possessive(query);
    let padded = format!(" {cleaned} ");
    [
        " original ",
        " originally ",
        " originate ",
        " originated ",
        " earliest ",
        " first record ",
        " first recorded ",
        " first wrote ",
        " first mention ",
        " first mentioned ",
        " established ",
        " origin ",
        " initially ",
        " source of ",
        " come from ",
        " came from ",
        " trace ",
        " traced ",
    ]
    .iter()
    .any(|w| padded.contains(w))
}

fn compile_query(
    query: &str,
    entities: &[EntityRow],
    ref_time: Option<DateTime<Utc>>,
) -> QueryPlan {
    let (_since, _until, is_historical) = extract_temporal_bounds(query, ref_time);
    let cleaned = strip_possessive(query);
    let padded = format!(" {cleaned} ");

    let mut pos_projects: Vec<i64> = Vec::new();
    let mut neg_projects: Vec<i64> = Vec::new();
    let mut pos_participants: Vec<i64> = Vec::new();
    let mut neg_participants: Vec<i64> = Vec::new();
    let mut pos_dates: Vec<i64> = Vec::new();
    let mut pos_owners: Vec<i64> = Vec::new();
    let mut matched_keys: Vec<String> = Vec::new();

    let user_commit = has_user_commitment_intent(&padded);
    let other_owner_signal = has_other_owner_intent(&padded);

    let mut matched_person_owners: Vec<i64> = Vec::new();
    for ent in entities {
        if ent.dimension == "action_owner" && ent.canonical_key != "me" {
            let hit = ent
                .aliases
                .iter()
                .filter(|a| a.len() >= 3)
                .any(|a| contains_phrase(&padded, a));
            if hit && other_owner_signal && !user_commit {
                matched_person_owners.push(ent.entity_id);
                matched_keys.push(format!("action_owner:{}", ent.canonical_key));
            }
        }
    }

    if user_commit
        && let Some(me) = entities
            .iter()
            .find(|e| e.dimension == "action_owner" && e.canonical_key == "me")
    {
        pos_owners.push(me.entity_id);
        matched_keys.push("action_owner:me".to_string());
    }
    for eid in matched_person_owners {
        if !pos_owners.contains(&eid) {
            pos_owners.push(eid);
        }
    }

    let owner_canonicals: HashSet<&str> = entities
        .iter()
        .filter(|e| pos_owners.contains(&e.entity_id))
        .map(|e| e.canonical_key.as_str())
        .collect();

    for ent in entities {
        match ent.dimension.as_str() {
            "project" => {
                let mut matched_alias: Option<&str> = None;
                for alias in &ent.aliases {
                    if alias.len() >= 3 && contains_phrase(&padded, alias) {
                        matched_alias = Some(alias.as_str());
                        break;
                    }
                }
                if let Some(alias) = matched_alias {
                    if is_excluded_phrase(&padded, alias) {
                        neg_projects.push(ent.entity_id);
                        matched_keys.push(format!("not project:{}", ent.canonical_key));
                    } else {
                        pos_projects.push(ent.entity_id);
                        matched_keys.push(format!("project:{}", ent.canonical_key));
                    }
                }
            }
            "participant" => {
                if owner_canonicals.contains(ent.canonical_key.as_str()) {
                    continue;
                }
                let mut matched_alias: Option<&str> = None;
                for alias in &ent.aliases {
                    if alias.len() >= 3 && contains_phrase(&padded, alias) {
                        matched_alias = Some(alias.as_str());
                        break;
                    }
                }
                if let Some(alias) = matched_alias {
                    if is_excluded_phrase(&padded, alias) {
                        neg_participants.push(ent.entity_id);
                        matched_keys.push(format!("not participant:{}", ent.canonical_key));
                    } else {
                        pos_participants.push(ent.entity_id);
                        matched_keys.push(format!("participant:{}", ent.canonical_key));
                    }
                }
            }
            "date" => {
                if is_historical {
                    continue;
                }
                let is_specific = ent.canonical_key.contains('-');
                if !is_specific {
                    continue;
                }
                let hit = ent.aliases.iter().any(|a| contains_phrase(&padded, a));
                if hit {
                    pos_dates.push(ent.entity_id);
                    matched_keys.push(format!("date:{}", ent.canonical_key));
                }
            }
            _ => {}
        }
    }

    let mut conjuncts: Vec<SelectionExpr> = Vec::new();
    let group_expr = |ids: Vec<i64>| -> Option<SelectionExpr> {
        match ids.len() {
            0 => None,
            1 => Some(SelectionExpr::Key(ids[0])),
            _ => Some(SelectionExpr::Or(
                ids.into_iter().map(SelectionExpr::Key).collect(),
            )),
        }
    };

    if let Some(e) = group_expr(pos_projects) {
        conjuncts.push(e);
    }
    if let Some(e) = group_expr(pos_participants) {
        conjuncts.push(e);
    }
    if let Some(e) = group_expr(pos_dates) {
        conjuncts.push(e);
    }
    if let Some(e) = group_expr(pos_owners) {
        conjuncts.push(e);
    }
    for eid in neg_projects.into_iter().chain(neg_participants) {
        conjuncts.push(SelectionExpr::Not(Box::new(SelectionExpr::Key(eid))));
    }

    let expr = match conjuncts.len() {
        0 => SelectionExpr::None,
        1 => conjuncts.remove(0),
        _ => SelectionExpr::And(conjuncts),
    };

    QueryPlan {
        expr,
        matched_keys,
        excluded_meetings: HashSet::new(),
    }
}

fn merge_cubes(left: &TruthCube, right: &TruthCube) -> Option<TruthCube> {
    let required: BTreeSet<i64> = left.required.union(&right.required).copied().collect();
    let forbidden: BTreeSet<i64> = left.forbidden.union(&right.forbidden).copied().collect();
    if required.intersection(&forbidden).next().is_some() {
        return None;
    }
    Some(TruthCube {
        required,
        forbidden,
    })
}

fn minimize_cubes(cubes: Vec<TruthCube>) -> Vec<TruthCube> {
    let mut unique: Vec<TruthCube> = cubes
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    unique.sort_by(|a, b| {
        (a.required.len() + a.forbidden.len())
            .cmp(&(b.required.len() + b.forbidden.len()))
            .then_with(|| a.required.cmp(&b.required))
            .then_with(|| a.forbidden.cmp(&b.forbidden))
    });
    let mut kept: Vec<TruthCube> = Vec::new();
    for cube in unique {
        if kept.iter().any(|prev| {
            prev.required.is_subset(&cube.required) && prev.forbidden.is_subset(&cube.forbidden)
        }) {
            continue;
        }
        kept.push(cube);
    }
    kept
}

fn truth_cubes(expr: &SelectionExpr, negated: bool) -> Vec<TruthCube> {
    match expr {
        SelectionExpr::None => {
            if negated {
                vec![TruthCube {
                    required: BTreeSet::new(),
                    forbidden: BTreeSet::new(),
                }]
            } else {
                Vec::new()
            }
        }
        SelectionExpr::Key(id) => {
            let mut required = BTreeSet::new();
            let mut forbidden = BTreeSet::new();
            if negated {
                forbidden.insert(*id);
            } else {
                required.insert(*id);
            }
            vec![TruthCube {
                required,
                forbidden,
            }]
        }
        SelectionExpr::Not(inner) => truth_cubes(inner, !negated),
        SelectionExpr::And(children) | SelectionExpr::Or(children) => {
            let is_and = matches!(expr, SelectionExpr::And(_)) != negated;
            let child_cubes: Vec<Vec<TruthCube>> =
                children.iter().map(|c| truth_cubes(c, negated)).collect();
            if !is_and {
                return minimize_cubes(child_cubes.into_iter().flatten().collect());
            }
            let mut acc = vec![TruthCube {
                required: BTreeSet::new(),
                forbidden: BTreeSet::new(),
            }];
            for alts in child_cubes {
                let mut merged = Vec::new();
                for left in &acc {
                    for right in &alts {
                        if let Some(cube) = merge_cubes(left, right) {
                            merged.push(cube);
                        }
                    }
                }
                acc = minimize_cubes(merged);
                if acc.is_empty() {
                    break;
                }
            }
            acc
        }
    }
}

fn collect_keys(
    expr: &SelectionExpr,
    negated: bool,
    pos: &mut BTreeSet<i64>,
    all: &mut BTreeSet<i64>,
) {
    match expr {
        SelectionExpr::None => {}
        SelectionExpr::Key(id) => {
            all.insert(*id);
            if !negated {
                pos.insert(*id);
            }
        }
        SelectionExpr::Not(inner) => collect_keys(inner, !negated, pos, all),
        SelectionExpr::And(xs) | SelectionExpr::Or(xs) => {
            for x in xs {
                collect_keys(x, negated, pos, all);
            }
        }
    }
}

pub fn query_repeatmem(
    library: &Library,
    query: &str,
    allowed_ids: Option<&HashSet<Uuid>>,
    explicit_since: Option<DateTime<Utc>>,
    explicit_until: Option<DateTime<Utc>>,
    ref_time: Option<DateTime<Utc>>,
    include_meetings: bool,
) -> Result<(Vec<RankedHit>, QueryPlan)> {
    if !include_meetings {
        return Ok((
            Vec::new(),
            QueryPlan {
                expr: SelectionExpr::None,
                matched_keys: Vec::new(),
                excluded_meetings: HashSet::new(),
            },
        ));
    }

    let (parsed_since, parsed_until, _is_hist) = extract_temporal_bounds(query, ref_time);
    let effective_since = match (explicit_since, parsed_since) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    let effective_until = match (explicit_until, parsed_until) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };

    let (entities, postings, live_meetings) =
        load_permitted_entities(library, allowed_ids, effective_since, effective_until)?;
    let plan = compile_query(query, &entities, ref_time);
    let cubes = truth_cubes(&plan.expr, false);
    if cubes.is_empty() {
        return Ok((Vec::new(), plan));
    }

    let mut positive_keys = BTreeSet::new();
    let mut referenced_keys = BTreeSet::new();
    collect_keys(&plan.expr, false, &mut positive_keys, &mut referenced_keys);

    let mut candidates: HashSet<Uuid> = HashSet::new();
    for cube in &cubes {
        if !cube.required.is_empty() {
            for eid in &cube.required {
                if let Some(docs) = postings.get(eid) {
                    candidates.extend(docs.iter().copied());
                }
            }
        } else {
            let mut excluded: HashSet<Uuid> = HashSet::new();
            for eid in &cube.forbidden {
                if let Some(docs) = postings.get(eid) {
                    excluded.extend(docs.iter().copied());
                }
            }
            for mid in live_meetings.keys() {
                if !excluded.contains(mid) {
                    candidates.insert(*mid);
                }
            }
        }
    }

    let n_docs = live_meetings.len() as f64;
    let mut idf_by_key: BTreeMap<i64, f64> = BTreeMap::new();
    for eid in &positive_keys {
        let df = postings.get(eid).map_or(0, HashSet::len) as f64;
        let idf = ((n_docs + 1.0) / (df + 1.0)).ln() + 1.0;
        idf_by_key.insert(*eid, idf);
    }

    let mut hits: Vec<RankedHit> = Vec::with_capacity(candidates.len());
    for mid in candidates {
        let present: BTreeSet<i64> = referenced_keys
            .iter()
            .copied()
            .filter(|eid| postings.get(eid).is_some_and(|docs| docs.contains(&mid)))
            .collect();
        let distance = cubes
            .iter()
            .map(|cube| {
                let missing = cube.required.difference(&present).count();
                let violated = cube.forbidden.intersection(&present).count();
                missing + violated
            })
            .min()
            .unwrap_or(usize::MAX);
        let idf_sum: f64 = positive_keys
            .iter()
            .filter(|eid| present.contains(eid))
            .map(|eid| idf_by_key.get(eid).copied().unwrap_or(0.0))
            .sum();
        let started_at = live_meetings.get(&mid).copied().unwrap_or(0.0);
        hits.push(RankedHit {
            meeting_id: mid,
            distance,
            idf_sum,
            started_at,
        });
    }

    let mut excluded_meetings: HashSet<Uuid> = HashSet::new();
    if !cubes.is_empty() {
        let common_forbidden: BTreeSet<i64> = cubes
            .iter()
            .skip(1)
            .fold(cubes[0].forbidden.clone(), |acc, cube| {
                acc.intersection(&cube.forbidden).copied().collect()
            });
        for eid in common_forbidden {
            if let Some(docs) = postings.get(&eid) {
                excluded_meetings.extend(docs.iter().copied());
            }
        }
    }

    let mut plan = plan;
    plan.excluded_meetings = excluded_meetings;

    let prefer_older = is_provenance_query(query);
    hits.sort_by(|a, b| {
        a.distance
            .cmp(&b.distance)
            .then_with(|| b.idf_sum.total_cmp(&a.idf_sum))
            .then_with(|| {
                if prefer_older {
                    a.started_at.total_cmp(&b.started_at)
                } else {
                    b.started_at.total_cmp(&a.started_at)
                }
            })
            .then_with(|| a.meeting_id.cmp(&b.meeting_id))
    });

    Ok((hits, plan))
}
