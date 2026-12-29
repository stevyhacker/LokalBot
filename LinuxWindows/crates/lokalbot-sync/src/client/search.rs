use std::collections::HashMap;

use rusqlite::{Connection, Transaction, params, params_from_iter};
use serde_json::Value;

use super::store::is_indexed;
use crate::error::Result;
use crate::records::{DAY, MEETING, TRANSCRIPT, str_field};

#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct SearchHit {
    pub kind: String,
    pub key: String,
    pub meeting_id: Option<String>,
    pub title: String,
    pub snippet: String,
    pub at: Option<f64>,
    pub date: Option<String>,
}

const STOP_WORDS: &[&str] = &[
    "a", "an", "the", "and", "or", "but", "if", "of", "to", "in", "on", "at", "for", "with",
    "about", "as", "by", "from", "into", "is", "are", "was", "were", "be", "been", "being", "do",
    "does", "did", "doing", "have", "has", "had", "what", "when", "where", "who", "whom", "which",
    "why", "how", "we", "i", "you", "he", "she", "it", "they", "me", "us", "them", "my", "our",
    "your", "this", "that", "these", "those", "can", "could", "would", "should", "will", "shall",
    "may", "might", "must", "any", "some", "there", "up",
];

struct Document {
    field: &'static str,
    text: String,
    meeting_id: Option<String>,
    at: Option<f64>,
    date: Option<String>,
}

fn documents(kind: &str, key: &str, body: &Value) -> Vec<Document> {
    let mut docs = Vec::new();
    match kind {
        MEETING => {
            if body.get("mergedInto").is_some_and(|v| !v.is_null()) {
                return docs;
            }
            let date = str_field(body, "day").map(str::to_owned);
            let mut push = |field: &'static str, text: Option<&str>| {
                if let Some(text) = text.filter(|t| !t.trim().is_empty()) {
                    docs.push(Document {
                        field,
                        text: text.to_owned(),
                        meeting_id: Some(key.to_owned()),
                        at: None,
                        date: date.clone(),
                    });
                }
            };
            push("title", str_field(body, "title"));
            push("summary", str_field(body, "summaryMarkdown"));
            push("notes", str_field(body, "notesMarkdown"));
            for (list, field) in [
                ("actions", "action"),
                ("decisions", "decision"),
                ("openQuestions", "openQuestion"),
            ] {
                for item in body
                    .get(list)
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    push(field, str_field(item, "text"));
                }
            }
        }
        TRANSCRIPT => {
            let meeting_id = str_field(body, "meetingId").unwrap_or(key).to_owned();
            for segment in body
                .get("segments")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(text) = str_field(segment, "text").filter(|t| !t.trim().is_empty()) {
                    docs.push(Document {
                        field: "segment",
                        text: text.to_owned(),
                        meeting_id: Some(meeting_id.clone()),
                        at: segment.get("start").and_then(Value::as_f64),
                        date: None,
                    });
                }
            }
        }
        DAY => {
            if let Some(markdown) = body.pointer("/digest/markdown").and_then(Value::as_str) {
                docs.push(Document {
                    field: "digest",
                    text: markdown.to_owned(),
                    meeting_id: None,
                    at: None,
                    date: Some(str_field(body, "date").unwrap_or(key).to_owned()),
                });
            }
        }
        _ => {}
    }
    docs
}

pub(crate) fn reindex(
    tx: &Transaction<'_>,
    kind: &str,
    key: &str,
    body: Option<&Value>,
) -> Result<()> {
    if !is_indexed(kind) {
        return Ok(());
    }
    tx.execute(
        "DELETE FROM docs WHERE rowid IN (SELECT id FROM doc_meta WHERE record_kind = ?1 AND record_key = ?2)",
        params![kind, key],
    )?;
    tx.execute(
        "DELETE FROM doc_meta WHERE record_kind = ?1 AND record_key = ?2",
        params![kind, key],
    )?;
    let Some(body) = body else {
        return Ok(());
    };
    let mut insert_meta = tx.prepare(
        "INSERT INTO doc_meta (record_kind, record_key, field, meeting_id, at, date) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
    )?;
    let mut insert_doc = tx.prepare("INSERT INTO docs (rowid, text) VALUES (?1, ?2)")?;
    for doc in documents(kind, key, body) {
        insert_meta.execute(params![
            kind,
            key,
            doc.field,
            doc.meeting_id,
            doc.at,
            doc.date
        ])?;
        insert_doc.execute(params![tx.last_insert_rowid(), doc.text])?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MatchMode {
    All,
    Any,
}

fn fts_query(raw: &str, mode: MatchMode) -> Option<String> {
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

struct Visibility {
    condition: String,
    values: Vec<String>,
}

fn visible(
    query: &lokalbot_retrieval::Query,
    excluded: &std::collections::HashSet<String>,
) -> Visibility {
    let mut sql = "(m.meeting_id IS NULL OR EXISTS (SELECT 1 FROM records r WHERE r.kind='meeting' AND r.key=m.meeting_id AND r.deleted=0 AND json_extract(r.body,'$.mergedInto') IS NULL))".to_owned();
    let day = "COALESCE(m.date,(SELECT json_extract(r.body,'$.day') FROM records r WHERE r.kind='meeting' AND r.key=m.meeting_id AND r.deleted=0))";
    if let Some(start) = query.dates.since {
        sql.push_str(&format!(" AND {day} >= '{start}'"));
    }
    if let Some(end) = query.dates.until {
        sql.push_str(&format!(" AND {day} < '{end}'"));
    }
    let mut values = Vec::new();
    if !excluded.is_empty() {
        values.push(serde_json::json!(excluded).to_string());
        sql.push_str(" AND m.meeting_id IS NOT NULL AND m.meeting_id NOT IN (SELECT value FROM json_each(?1))");
    }
    Visibility {
        condition: sql,
        values,
    }
}

fn actions(
    db: &Connection,
    query: &lokalbot_retrieval::Query,
    limit: usize,
) -> Result<(Vec<Row>, std::collections::HashSet<String>)> {
    let order = if query.original { "ASC" } else { "DESC" };
    let mut statement=db.prepare(&format!("SELECT key, json_extract(body,'$.people'), json_extract(body,'$.projects'),json_extract(body,'$.actions')
        FROM records WHERE kind='meeting' AND deleted=0 AND json_extract(body,'$.mergedInto') IS NULL
        AND (?1 IS NULL OR json_extract(body,'$.day')>=?1) AND (?2 IS NULL OR json_extract(body,'$.day')<?2)
        ORDER BY sort_key {order}, key"))?;
    let mut rows = statement.query(params![
        query.dates.since.map(|d| d.to_string()),
        query.dates.until.map(|d| d.to_string())
    ])?;
    let mut candidates = lokalbot_retrieval::Candidates::default();
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let items = |col| -> rusqlite::Result<Vec<Value>> {
            Ok(row
                .get::<_, Option<String>>(col)?
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default())
        };
        for person in items(1)? {
            if let Some(name) = str_field(&person, "displayName") {
                candidates
                    .participants
                    .entry(id.clone())
                    .or_default()
                    .push(name.to_owned());
            }
        }
        for project in items(2)? {
            if let Some(name) = str_field(&project, "name")
                && query.mentions(name)
            {
                if query.excludes(name) {
                    candidates.excluded.insert(id.clone());
                } else {
                    candidates.project_requested = true;
                    candidates.projects.insert(id.clone());
                }
            }
        }
        for action in items(3)? {
            if let Some(text) = str_field(&action, "text") {
                let mine = action["ownerIsUser"] == true && action["ownerUnclear"] != true;
                let owner = str_field(&action, "owner").unwrap_or_default();
                candidates
                    .actions
                    .push((id.clone(), mine, owner.to_owned(), text.to_owned()));
            }
        }
    }
    let mut seen = std::collections::HashSet::new();
    let evidence = candidates.select(query);
    let (mut first, others): (Vec<_>, Vec<_>) = evidence
        .actions
        .into_iter()
        .partition(|(id, _)| seen.insert(id.clone()));
    first.extend(others);
    Ok((
        first
            .into_iter()
            .take(limit)
            .map(|(id, text)| Row {
                kind: MEETING.into(),
                key: id.clone(),
                meeting_id: Some(id),
                at: None,
                date: None,
                snippet: text.chars().take(600).collect(),
            })
            .collect(),
        evidence.excluded,
    ))
}

struct Row {
    kind: String,
    key: String,
    meeting_id: Option<String>,
    at: Option<f64>,
    date: Option<String>,
    snippet: String,
}

pub(crate) fn search(db: &Connection, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let intent = lokalbot_retrieval::Query::parse(query);
    let (structured, excluded) = if intent.actions {
        actions(db, &intent, limit)?
    } else {
        Default::default()
    };
    let condition = visible(&intent, &excluded);
    let mut rows = if !structured.is_empty() && !intent.mixed {
        Vec::new()
    } else if cjk::contains_cjk(query) {
        let mut rows = substring_search(db, query, &condition, limit, true, false)?;
        if rows.is_empty() {
            rows = substring_search(db, query, &condition, limit, false, false)?;
        }
        rows
    } else {
        let mut rows = fts_search(db, query, &condition, MatchMode::All, limit)?;
        if rows.is_empty() {
            rows = fts_search(db, query, &condition, MatchMode::Any, limit)?;
        }
        if rows.is_empty() {
            rows = substring_search(db, query, &condition, limit, true, true)?;
        }
        rows
    };
    rows.splice(
        ..0,
        structured.into_iter().take(if intent.mixed {
            limit.div_ceil(2)
        } else {
            limit
        }),
    );
    rows.truncate(limit);
    let mut titles: HashMap<String, Option<(String, Option<String>)>> = HashMap::new();
    let mut hits = Vec::with_capacity(rows.len());
    for row in rows {
        let (title, date) = match &row.meeting_id {
            Some(meeting_id) => {
                let meeting = match titles.get(meeting_id) {
                    Some(found) => found.clone(),
                    None => {
                        let found = meeting_title(db, meeting_id)?;
                        titles.insert(meeting_id.clone(), found.clone());
                        found
                    }
                };
                let (title, day) = meeting.unwrap_or_default();
                (title, row.date.clone().or(day))
            }
            None => (
                row.date.clone().unwrap_or_else(|| row.key.clone()),
                row.date.clone(),
            ),
        };
        hits.push(SearchHit {
            kind: row.kind,
            key: row.key,
            meeting_id: row.meeting_id,
            title,
            snippet: row.snippet,
            at: row.at,
            date,
        });
    }
    Ok(hits)
}

fn meeting_title(db: &Connection, meeting_id: &str) -> Result<Option<(String, Option<String>)>> {
    let mut statement = db.prepare(
        "SELECT json_extract(body, '$.title'), json_extract(body, '$.day') FROM records \
         WHERE kind = 'meeting' AND key = ?1 AND deleted = 0",
    )?;
    let mut rows = statement.query([meeting_id])?;
    Ok(match rows.next()? {
        Some(row) => Some((
            row.get::<_, Option<String>>(0)?.unwrap_or_default(),
            row.get(1)?,
        )),
        None => None,
    })
}

fn fts_search(
    db: &Connection,
    query: &str,
    visible: &Visibility,
    mode: MatchMode,
    limit: usize,
) -> Result<Vec<Row>> {
    let Some(expression) = fts_query(query, mode) else {
        return Ok(Vec::new());
    };
    let condition = &visible.condition;
    let mut values = visible.values.clone();
    values.push(expression);
    let param = values.len();
    let sql = format!(
        "SELECT m.record_kind, m.record_key, m.meeting_id, m.at, m.date, snippet(docs, 0, '«', '»', '…', 14) \
         FROM docs JOIN doc_meta AS m ON m.id = docs.rowid \
         WHERE docs MATCH ?{param} AND {condition} ORDER BY docs.rank, m.date DESC, m.meeting_id, m.id LIMIT {limit}"
    );
    let mut statement = db.prepare(&sql)?;
    let rows = statement
        .query_map(params_from_iter(values.iter()), |row| {
            Ok(Row {
                kind: row.get(0)?,
                key: row.get(1)?,
                meeting_id: row.get(2)?,
                at: row.get(3)?,
                date: row.get(4)?,
                snippet: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn substring_search(
    db: &Connection,
    query: &str,
    visible: &Visibility,
    limit: usize,
    match_all: bool,
    cjk_rows_only: bool,
) -> Result<Vec<Row>> {
    let terms = if match_all {
        cjk::terms(query)
    } else {
        cjk::relaxed_terms(query)
    };
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let mut values = visible.values.clone();
    let clauses: Vec<String> = terms
        .iter()
        .map(|term| {
            values.push(cjk::like_pattern(term));
            format!("docs.text LIKE ?{} ESCAPE '\\'", values.len())
        })
        .collect();
    let mut conditions = vec![format!(
        "({})",
        clauses.join(if match_all { " AND " } else { " OR " })
    )];
    if cjk_rows_only {
        values.push(cjk::ROW_GLOB.to_owned());
        conditions.push(format!("docs.text GLOB ?{}", values.len()));
    }
    conditions.push(visible.condition.clone());
    let sql = format!(
        "SELECT m.record_kind, m.record_key, m.meeting_id, m.at, m.date, docs.text \
         FROM docs JOIN doc_meta AS m ON m.id = docs.rowid WHERE {} ORDER BY length(docs.text), m.id LIMIT {}",
        conditions.join(" AND "),
        if match_all {
            limit
        } else {
            limit.saturating_mul(4)
        }
    );
    let mut statement = db.prepare(&sql)?;
    let found = statement
        .query_map(params_from_iter(values.iter()), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<f64>>(3)?,
                row.get::<_, Option<String>>(4)?,
                row.get::<_, String>(5)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut rows: Vec<(usize, Row)> = found
        .into_iter()
        .filter_map(|(kind, key, meeting_id, at, date, text)| {
            let snippet = cjk::snippet(&text, &terms)?;
            let matched = cjk::matched_term_count(&text, &terms);
            Some((
                matched,
                Row {
                    kind,
                    key,
                    meeting_id,
                    at,
                    date,
                    snippet,
                },
            ))
        })
        .collect();
    if !match_all {
        rows.sort_by_key(|row| std::cmp::Reverse(row.0));
    }
    rows.truncate(limit);
    Ok(rows.into_iter().map(|(_, row)| row).collect())
}

pub(crate) mod cjk {
    pub const ROW_GLOB: &str = "*[\u{1100}-\u{11FF}\u{3040}-\u{30FF}\u{3100}-\u{318F}\u{31A0}-\u{31FF}\u{3400}-\u{4DBF}\u{4E00}-\u{9FFF}\u{AC00}-\u{D7AF}\u{F900}-\u{FAFF}\u{FF66}-\u{FF9F}]*";

    const MAXIMUM_RELAXED_TERMS: usize = 8;
    const SEPARATORS: &str =
        ",;:!?()[]{}<>\"“”‘’「」『』（）《》〈〉【】〔〕［］｛｝，。、；：！？…—～·";

    pub fn is_cjk(c: char) -> bool {
        matches!(u32::from(c),
            0x1100..=0x11FF
            | 0x3040..=0x309F
            | 0x30A0..=0x30FF
            | 0x3100..=0x312F
            | 0x3130..=0x318F
            | 0x31A0..=0x31BF
            | 0x31F0..=0x31FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFF66..=0xFF9F
            | 0x20000..=0x3134F)
    }

    pub fn contains_cjk(text: &str) -> bool {
        text.chars().any(is_cjk)
    }

    pub fn terms(query: &str) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        query
            .split(|c: char| c.is_whitespace() || SEPARATORS.contains(c))
            .filter(|t| !t.is_empty() && seen.insert(t.to_lowercase()))
            .map(str::to_owned)
            .collect()
    }

    pub fn relaxed_terms(query: &str) -> Vec<String> {
        let mut seen = std::collections::HashSet::new();
        let mut pieces: Vec<String> = Vec::new();
        for term in terms(query) {
            for piece in pieces_of(&term) {
                if seen.insert(piece.to_lowercase()) {
                    pieces.push(piece);
                }
            }
        }
        let distinctive: Vec<String> = pieces
            .iter()
            .filter(|p| p.chars().count() > 1)
            .cloned()
            .collect();
        let chosen = if distinctive.is_empty() {
            pieces
        } else {
            distinctive
        };
        chosen.into_iter().take(MAXIMUM_RELAXED_TERMS).collect()
    }

    fn pieces_of(term: &str) -> Vec<String> {
        let mut runs: Vec<(bool, Vec<char>)> = Vec::new();
        for c in term.chars() {
            let cjk = is_cjk(c);
            match runs.last_mut() {
                Some((last, chars)) if *last == cjk => chars.push(c),
                _ => runs.push((cjk, vec![c])),
            }
        }
        runs.into_iter()
            .flat_map(|(cjk, chars)| {
                if !cjk || chars.len() <= 2 {
                    vec![chars.into_iter().collect::<String>()]
                } else {
                    chars.windows(2).map(|pair| pair.iter().collect()).collect()
                }
            })
            .collect()
    }

    pub fn like_pattern(term: &str) -> String {
        let mut escaped = String::with_capacity(term.len() + 2);
        escaped.push('%');
        for c in term.chars() {
            if matches!(c, '\\' | '%' | '_') {
                escaped.push('\\');
            }
            escaped.push(c);
        }
        escaped.push('%');
        escaped
    }

    pub fn matched_term_count(text: &str, terms: &[String]) -> usize {
        let text: Vec<char> = text.chars().collect();
        terms
            .iter()
            .filter(|term| !find_all(&text, term).is_empty())
            .count()
    }

    pub fn snippet(text: &str, terms: &[String]) -> Option<String> {
        const BEFORE: usize = 18;
        const AFTER: usize = 54;
        let chars: Vec<char> = text.chars().collect();
        let ranges = match_ranges(&chars, terms);
        let first = *ranges.first()?;
        let start = first.0.saturating_sub(BEFORE);
        let end = (first.1 + AFTER).min(chars.len());
        let mut excerpt = String::new();
        if start > 0 {
            excerpt.push('…');
        }
        let mut cursor = start;
        for &(lower, upper) in &ranges {
            if lower >= cursor && upper <= end {
                excerpt.extend(&chars[cursor..lower]);
                excerpt.push('«');
                excerpt.extend(&chars[lower..upper]);
                excerpt.push('»');
                cursor = upper;
            }
        }
        excerpt.extend(&chars[cursor..end]);
        if end < chars.len() {
            excerpt.push('…');
        }
        Some(excerpt)
    }

    fn match_ranges(text: &[char], terms: &[String]) -> Vec<(usize, usize)> {
        let mut found: Vec<(usize, usize)> =
            terms.iter().flat_map(|term| find_all(text, term)).collect();
        found.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (lower, upper) in found {
            match merged.last_mut() {
                Some(last) if lower <= last.1 => last.1 = last.1.max(upper),
                _ => merged.push((lower, upper)),
            }
        }
        merged
    }

    fn find_all(text: &[char], term: &str) -> Vec<(usize, usize)> {
        let term: Vec<char> = term.chars().collect();
        if term.is_empty() || term.len() > text.len() {
            return Vec::new();
        }
        let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
        let mut found = Vec::new();
        let mut i = 0;
        while i + term.len() <= text.len() {
            if text[i..i + term.len()]
                .iter()
                .zip(&term)
                .all(|(&a, &b)| same(a, b))
            {
                found.push((i, i + term.len()));
                i += term.len();
            } else {
                i += 1;
            }
        }
        found
    }
}
