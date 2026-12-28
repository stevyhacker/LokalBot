use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use lokalbot_core::personal::{Claim, ContextSelection};
use lokalbot_core::search::{DocKind, MatchMode, SearchHit};
use lokalbot_core::{Library, ids};

const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "but", "by", "can", "could", "did", "do", "does",
    "for", "from", "had", "has", "have", "how", "i", "if", "in", "into", "is", "it", "its", "me",
    "my", "not", "of", "on", "or", "our", "out", "she", "he", "so", "that", "the", "their", "them",
    "then", "there", "these", "they", "this", "those", "to", "us", "was", "we", "were", "what",
    "when", "where", "which", "who", "whom", "whose", "why", "will", "with", "would", "you",
    "your", "about", "tell", "say", "said", "please", "meeting", "meetings", "remind", "current",
];

pub fn cleaned_fts_query(raw: &str, mode: MatchMode) -> Option<String> {
    let normalized = raw.replace(['’', '‘'], "'");
    let mut terms: Vec<String> = Vec::new();
    for raw_tok in normalized.split_whitespace() {
        let trimmed = raw_tok.trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-');
        let without_possessive = trimmed
            .strip_suffix("'s")
            .or_else(|| trimmed.strip_suffix("'S"))
            .or_else(|| trimmed.strip_suffix('\''))
            .unwrap_or(trimmed);
        let cleaned = without_possessive.replace(['"', '\''], "");
        let cleaned = cleaned.trim_matches(|c: char| !c.is_alphanumeric() && c != '-');
        if cleaned.is_empty() {
            continue;
        }
        if !terms.iter().any(|t| t.eq_ignore_ascii_case(cleaned)) {
            terms.push(cleaned.to_string());
        }
    }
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

pub fn search_cleaned(
    library: &Library,
    raw_query: &str,
    mode: MatchMode,
    limit: usize,
    allowed: &HashSet<Uuid>,
) -> anyhow::Result<Vec<SearchHit>> {
    let Some(match_expr) = cleaned_fts_query(raw_query, mode) else {
        return Ok(Vec::new());
    };
    if limit == 0 || allowed.is_empty() {
        return Ok(Vec::new());
    }
    let scope = serde_json::to_string(&allowed.iter().map(ids::uuid_upper).collect::<Vec<_>>())?;
    let rows = library.with_db(|db| {
        let mut stmt = db.prepare(
            "SELECT meeting_id, kind, start, speaker, snippet(docs, 0, '«', '»', '…', 14), text, bm25(docs)
             FROM docs
             WHERE docs MATCH ?1
               AND meeting_id IN (SELECT value FROM json_each(?3))
               AND NOT EXISTS (
                   SELECT 1 FROM deleted_meetings AS deleted
                   WHERE deleted.meeting_id = docs.meeting_id
               )
             ORDER BY bm25(docs)
             LIMIT ?2",
        )?;
        let mapped = stmt.query_map(rusqlite::params![match_expr, i64::try_from(limit)?, scope], |row| {
            let mid: String = row.get(0)?;
            let kind_str: String = row.get(1)?;
            let start: Option<f64> = row.get(2)?;
            let speaker: Option<String> = row.get(3)?;
            let snippet: String = row.get(4)?;
            let text: String = row.get(5)?;
            let rank: f64 = row.get(6)?;
            Ok((mid, kind_str, start, speaker, snippet, text, rank))
        })?;
        let mut out = Vec::new();
        for item in mapped {
            let item = item?;
            let Ok(uuid) = Uuid::parse_str(&item.0) else {
                continue;
            };
            let kind = match item.1.as_str() {
                "title" => DocKind::Title,
                "segment" => DocKind::Segment,
                "summary" => DocKind::Summary,
                "notes" => DocKind::Notes,
                "outcome" => DocKind::Outcome,
                _ => DocKind::Segment,
            };
            out.push(SearchHit {
                meeting_id: uuid,
                kind,
                start: item.2,
                speaker: item.3.filter(|s| !s.is_empty()),
                snippet: item.4,
                text: item.5,
                rank: item.6,
            });
        }
        Ok(out)
    })?;
    Ok(rows)
}

pub fn rrf_fuse_deterministic(
    lists: &[&[Uuid]],
    kappa: f64,
    started_at_by_id: &HashMap<Uuid, f64>,
    prefer_newer_tiebreak: bool,
) -> Vec<(Uuid, f64)> {
    let mut scores: HashMap<Uuid, (f64, usize, usize)> = HashMap::new();
    for list in lists {
        let mut seen = HashSet::new();
        for (idx, &id) in list.iter().enumerate() {
            if !seen.insert(id) {
                continue;
            }
            let rank = idx + 1;
            let entry = scores.entry(id).or_insert((0.0, 0, usize::MAX));
            entry.0 += 1.0 / (kappa + rank as f64);
            entry.1 += 1;
            entry.2 = entry.2.min(rank);
        }
    }

    let mut ranked: Vec<(Uuid, f64, usize, usize, f64)> = scores
        .into_iter()
        .map(|(id, (score, count, best_rank))| {
            let ts = started_at_by_id.get(&id).copied().unwrap_or(0.0);
            (id, score, count, best_rank, ts)
        })
        .collect();

    ranked.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.3.cmp(&b.3))
            .then_with(|| {
                if prefer_newer_tiebreak {
                    b.4.total_cmp(&a.4)
                } else {
                    a.4.total_cmp(&b.4)
                }
            })
            .then_with(|| a.0.cmp(&b.0))
    });

    ranked
        .into_iter()
        .map(|(id, score, _, _, _)| (id, score))
        .collect()
}

pub fn rrf_fuse_tie_aware(
    lists: &[&[(Uuid, usize)]],
    kappa: f64,
    started_at_by_id: &HashMap<Uuid, f64>,
    prefer_newer_tiebreak: bool,
) -> Vec<(Uuid, f64)> {
    let mut scores: HashMap<Uuid, (f64, usize, usize)> = HashMap::new();
    for list in lists {
        let mut seen = HashSet::new();
        for &(id, rank) in *list {
            if !seen.insert(id) {
                continue;
            }
            let r = rank.max(1);
            let entry = scores.entry(id).or_insert((0.0, 0, usize::MAX));
            entry.0 += 1.0 / (kappa + r as f64);
            entry.1 += 1;
            entry.2 = entry.2.min(r);
        }
    }

    let mut ranked: Vec<(Uuid, f64, usize, usize, f64)> = scores
        .into_iter()
        .map(|(id, (score, count, best_rank))| {
            let ts = started_at_by_id.get(&id).copied().unwrap_or(0.0);
            (id, score, count, best_rank, ts)
        })
        .collect();

    ranked.sort_by(|a, b| {
        b.1.total_cmp(&a.1)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| a.3.cmp(&b.3))
            .then_with(|| {
                if prefer_newer_tiebreak {
                    b.4.total_cmp(&a.4)
                } else {
                    a.4.total_cmp(&b.4)
                }
            })
            .then_with(|| a.0.cmp(&b.0))
    });

    ranked
        .into_iter()
        .map(|(id, score, _, _, _)| (id, score))
        .collect()
}

fn content_words_v2(text: &str) -> HashSet<String> {
    let mut out = HashSet::new();
    for raw in text.split(|c: char| !c.is_alphanumeric()) {
        if raw.is_empty() {
            continue;
        }
        let is_short_acronym = raw.len() == 2 && raw.chars().all(|c| c.is_ascii_uppercase());
        let lowered = ids::fold(raw);
        if is_short_acronym
            || (lowered.chars().count() >= 3 && !STOP_WORDS.contains(&lowered.as_str()))
        {
            out.insert(lowered);
        }
    }
    out
}

fn claim_subject_words(text: &str) -> HashSet<String> {
    content_words_v2(text)
}

pub fn select_context_v2(claims: &[Claim], question: &str, max_chars: usize) -> ContextSelection {
    let q_words = content_words_v2(question);
    let mut newest: Vec<&Claim> = claims.iter().collect();
    newest.sort_by(|a, b| {
        b.updated_at
            .cmp(&a.updated_at)
            .then_with(|| ids::uuid_upper(&a.id).cmp(&ids::uuid_upper(&b.id)))
    });

    let mut deduped: Vec<(&Claim, HashSet<String>)> = Vec::new();
    for claim in newest {
        let words = claim_subject_words(&claim.text);
        let superseded = deduped.iter().any(|(newer, newer_words)| {
            if newer.kind != claim.kind {
                return false;
            }
            let exact_shared = newer_words.intersection(&words).count();
            let smaller = newer_words.len().min(words.len()).max(1) as f64;
            exact_shared >= 2 && (exact_shared as f64 / smaller) >= 0.50
        });
        if !superseded {
            deduped.push((claim, words));
        }
    }

    let mut placed: HashSet<Uuid> = HashSet::new();
    let mut out: Vec<&Claim> = Vec::new();

    for (claim, _) in deduped.iter().filter(|(c, _)| c.always_use) {
        if placed.insert(claim.id) {
            out.push(claim);
        }
    }
    for (claim, _) in deduped.iter().filter(|(c, _)| {
        matches!(
            c.kind,
            lokalbot_core::personal::ClaimKind::Principle
                | lokalbot_core::personal::ClaimKind::Preference
        )
    }) {
        if placed.insert(claim.id) {
            out.push(claim);
        }
    }

    let mut matches: Vec<(&Claim, HashSet<String>, usize)> = deduped
        .iter()
        .filter(|(c, _)| !placed.contains(&c.id))
        .map(|(c, w)| (*c, w.clone(), w.intersection(&q_words).count()))
        .filter(|(_, _, score)| *score > 0)
        .collect();
    matches.sort_by(|a, b| {
        b.2.cmp(&a.2)
            .then_with(|| b.0.updated_at.cmp(&a.0.updated_at))
            .then_with(|| ids::uuid_upper(&a.0.id).cmp(&ids::uuid_upper(&b.0.id)))
    });

    let mut i = 0;
    while i < matches.len() {
        let mut promoted = false;
        for j in (i + 1)..matches.len() {
            if matches[j].0.updated_at > matches[i].0.updated_at
                && matches[j].1.intersection(&matches[i].1).count() >= 1
            {
                let item = matches.remove(j);
                matches.insert(i, item);
                promoted = true;
                break;
            }
        }
        if !promoted {
            i += 1;
        }
    }

    for (claim, _, _) in matches {
        if placed.insert(claim.id) {
            out.push(claim);
        }
    }
    for (claim, _) in &deduped {
        if placed.insert(claim.id) {
            out.push(claim);
        }
    }

    let mut lines = Vec::new();
    let mut claim_ids = Vec::new();
    let mut chars = 0usize;
    for claim in out {
        let line = format!("- {}", claim.text.trim());
        let extra = line.chars().count() + usize::from(!lines.is_empty());
        if chars + extra > max_chars {
            continue;
        }
        chars += extra;
        lines.push(line);
        claim_ids.push(claim.id);
    }

    ContextSelection {
        block: lines.join("\n"),
        claim_ids,
    }
}
