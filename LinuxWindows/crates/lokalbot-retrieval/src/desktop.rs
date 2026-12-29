use super::{Candidates, Evidence, Query, terms};
use rusqlite::Connection;
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meeting_retrieval(
    meeting_id TEXT NOT NULL,
    facet TEXT NOT NULL,
    value TEXT NOT NULL,
    doc_rowid INTEGER NOT NULL,
    PRIMARY KEY(meeting_id,facet,value,doc_rowid)
) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS delete_meeting_retrieval AFTER DELETE ON indexed_meetings
BEGIN DELETE FROM meeting_retrieval WHERE meeting_id=OLD.meeting_id; END;";

pub const PROJECT_SQL: &str = "SELECT DISTINCT meeting_id FROM docs WHERE docs MATCH ?1
    AND meeting_id IN (SELECT value FROM json_each(?2))
    AND NOT EXISTS (SELECT 1 FROM deleted_meetings d WHERE d.meeting_id=docs.meeting_id)";

pub const FACETS_SQL: &str = "SELECT r.meeting_id, r.facet, r.value, d.text
    FROM meeting_retrieval r LEFT JOIN docs d ON d.rowid=r.doc_rowid AND d.meeting_id=r.meeting_id AND d.kind='outcome'
    WHERE r.facet IN ('person','mine','owner') AND r.meeting_id IN (SELECT value FROM json_each(?1))
    AND NOT EXISTS (SELECT 1 FROM deleted_meetings t WHERE t.meeting_id=r.meeting_id)
    ORDER BY r.meeting_id, r.doc_rowid";

#[derive(Default)]
pub struct ProjectFilter {
    pub include: Vec<String>,
    pub exclude: Vec<String>,
}

impl ProjectFilter {
    pub fn expression(names: &[String]) -> String {
        names
            .iter()
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<_>>()
            .join(" OR ")
    }
}

pub fn project_filter(root: &Path, query: &Query) -> ProjectFilter {
    let mut filter = ProjectFilter::default();
    let data = std::fs::read(root.join("projects/tracked.json"))
        .ok()
        .and_then(|data| serde_json::from_slice::<Value>(&data).ok())
        .unwrap_or_default();
    for project in data["tracked"].as_array().into_iter().flatten() {
        let names: Vec<_> = std::iter::once(&project["name"])
            .chain(project["otherNames"].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .collect();
        if !names.iter().any(|s| query.mentions(s)) {
            continue;
        }
        let list = if names.iter().any(|s| query.excludes(s)) {
            &mut filter.exclude
        } else {
            &mut filter.include
        };
        for name in names {
            let cleaned = terms(name).join(" ");
            if !cleaned.is_empty() && !list.contains(&cleaned) {
                list.push(cleaned);
            }
        }
    }
    if filter.include.is_empty()
        && let Some(topic) = query.action_topic()
    {
        filter.include.push(topic.to_owned());
    }
    filter
}

impl Candidates {
    pub fn add_row(&mut self, id: String, facet: &str, value: String, text: Option<String>) {
        if facet == "person" {
            self.participants.entry(id).or_default().push(value);
        } else if let Some(text) = text
            && matches!(facet, "mine" | "owner")
        {
            self.actions.push((id, facet == "mine", value, text));
        }
    }
}

pub fn retrieve(
    db: &Connection,
    root: &Path,
    query: &Query,
    allowed: &HashSet<String>,
) -> rusqlite::Result<Evidence> {
    if allowed.is_empty() {
        return Ok(Evidence::default());
    }
    let filter = project_filter(root, query);
    if !query.actions && filter.include.is_empty() && filter.exclude.is_empty() {
        return Ok(Evidence::default());
    }
    let scope = serde_json::json!(allowed).to_string();
    let mut candidates = Candidates {
        project_requested: !filter.include.is_empty(),
        ..Default::default()
    };
    for (names, ids) in [
        (&filter.include, &mut candidates.projects),
        (&filter.exclude, &mut candidates.excluded),
    ] {
        if names.is_empty() {
            continue;
        }
        let mut statement = db.prepare(PROJECT_SQL)?;
        let expression = ProjectFilter::expression(names);
        for row in statement.query_map([&expression, &scope], |row| row.get::<_, String>(0))? {
            ids.insert(row?);
        }
    }
    if query.actions {
        let mut statement = db.prepare(FACETS_SQL)?;
        let mut rows = statement.query([scope])?;
        while let Some(row) = rows.next()? {
            candidates.add_row(
                row.get(0)?,
                &row.get::<_, String>(1)?,
                row.get(2)?,
                row.get(3)?,
            );
        }
    }
    let mut evidence = candidates.select(query);
    evidence.aliases = filter.include;
    Ok(evidence)
}
