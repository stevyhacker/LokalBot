mod access_toctou;
mod repeatmem;
mod retrieval;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Utc};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use lokalbot_ai::embeddings::{SemanticHit, index_with, semantic_meeting_hits};
use lokalbot_ai::think::EmbeddingClient;
use lokalbot_cli::mcp::Provider;
use lokalbot_cli::session::Session;
use lokalbot_core::access;
use lokalbot_core::embeddings::{RRF_K, rrf_fuse};
use lokalbot_core::evidence::{self, Provenance, Source as EvidenceSource};
use lokalbot_core::model::{ActionItem, Decision, MeetingOutcomes};
use lokalbot_core::paths::LibraryPaths;
use lokalbot_core::personal::{
    CONTEXT_BUDGET, ClaimEdit, ClaimKind, LearningCandidate, Origin, PersonalModel, Sharing,
    select_context,
};
use lokalbot_core::search::{DocKind, MatchMode, SearchQuery};
use lokalbot_core::{Library, Meeting, Segment, Transcript};

const KEYWORD_LIMIT: usize = 30;
const SEMANTIC_LIMIT: usize = 15;
const MAX_MOMENTS_PER_MEETING: usize = 6;
const MOMENT_CHARACTERS: usize = 400;
const TURN_SECONDS: f64 = 10.0;
const CONTEXT_CHAR_BUDGET: usize = 32_768;
const TEST_KEY: [u8; 32] = [0x42; 32];

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("commitments") => cmd_commitments(&args[2..]),
        Some("gbrain-pairs") => cmd_gbrain_pairs(&args[2..]),
        Some("gbrain-facts") => cmd_gbrain_facts(&args[2..]),
        Some("cognoscenti-stream") => cmd_cognoscenti_stream(&args[2..]),
        Some("access-and-toctou") => access_toctou::cmd_access_and_toctou(&args[2..]),
        Some("stub-server") => access_toctou::cmd_stub_server(&args[2..]),
        _ => bail!(
            "usage: lokalbot-repeatmem-bench <commitments|gbrain-pairs|gbrain-facts|cognoscenti-stream|access-and-toctou> ..."
        ),
    }
}

fn flag_value(args: &[String], name: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone())
}

pub fn open_isolated_library(root: &std::path::Path) -> Result<Library> {
    let library = Library::open(LibraryPaths::new(root))?;
    library.set_chat_key_source(Arc::new(|_| Ok(TEST_KEY)));
    Ok(library)
}

fn scoped_semantic_hits(
    library: &Library,
    vector: &[f32],
    allowed: &HashSet<Uuid>,
) -> Result<Vec<SemanticHit>> {
    Ok(library
        .semantic_search_in(
            vector,
            SEMANTIC_LIMIT,
            lokalbot_core::embeddings::MEETING_SIMILARITY_FLOOR,
            Some(allowed),
        )?
        .into_iter()
        .map(|(meeting_id, start, text, score)| SemanticHit {
            meeting_id,
            start,
            text,
            score,
        })
        .collect())
}

fn approx_tokens(text: &str) -> usize {
    text.split_whitespace().count()
}

fn turn_index(start: f64) -> usize {
    (start / TURN_SECONDS).round().max(0.0) as usize
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RetrievalCondition {
    BaselineKeyword,
    BaselineHybrid,
    RepeatMemOnly,
    BaselinePlusRepeatMemRrf,
    FixesPlusRepeatMemRrf,
}

impl RetrievalCondition {
    fn as_str(self) -> &'static str {
        match self {
            Self::BaselineKeyword => "baseline_keyword",
            Self::BaselineHybrid => "baseline",
            Self::RepeatMemOnly => "repeatmem_index_only",
            Self::BaselinePlusRepeatMemRrf => "baseline_plus_repeatmem_rrf",
            Self::FixesPlusRepeatMemRrf => "fixes_plus_repeatmem_rrf",
        }
    }
}

struct RetrievalOutput {
    ranked_ids: Vec<(Uuid, f64)>,
    evidence: Vec<Value>,
    context: Vec<(String, String)>,
    ms: f64,
    injected_tokens: usize,
    injected_chars: usize,
    matched_repeatmem_keys: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
fn run_retrieval(
    condition: RetrievalCondition,
    library: &Library,
    embedder: Option<&EmbeddingClient>,
    meetings: &[Meeting],
    source_id_by_uuid: &HashMap<Uuid, String>,
    started_at_by_id: &HashMap<Uuid, f64>,
    transcripts: &HashMap<Uuid, Transcript>,
    summaries: &HashMap<Uuid, String>,
    outcomes_by_id: &HashMap<Uuid, MeetingOutcomes>,
    question: &str,
    explicit_until: Option<DateTime<Utc>>,
    ref_time: Option<DateTime<Utc>>,
    allowed_ids: Option<&HashSet<Uuid>>,
    evidence_top_k: usize,
) -> Result<RetrievalOutput> {
    let started = Instant::now();

    let (parsed_since, parsed_until, _is_hist) = match condition {
        RetrievalCondition::FixesPlusRepeatMemRrf | RetrievalCondition::RepeatMemOnly => {
            repeatmem::extract_temporal_bounds(question, ref_time)
        }
        _ => (None, None, false),
    };
    let effective_since = parsed_since;
    let effective_until = match (explicit_until, parsed_until) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    };

    let eligible_meetings: Vec<&Meeting> = meetings
        .iter()
        .filter(|m| effective_since.is_none_or(|s| m.started_at >= s))
        .filter(|m| effective_until.is_none_or(|u| m.started_at < u))
        .filter(|m| allowed_ids.is_none_or(|set| set.contains(&m.id)))
        .collect();
    let allowed: HashSet<Uuid> = eligible_meetings.iter().map(|m| m.id).collect();
    let allowed_vec: Option<Vec<Uuid>> = Some(allowed.iter().copied().collect());

    let mut keyword_hits = Vec::new();
    let mut semantic_hits = Vec::new();
    let mut repeatmem_hits = Vec::new();
    let mut matched_repeatmem_keys = Vec::new();
    let mut excluded_meetings: HashSet<Uuid> = HashSet::new();

    if matches!(
        condition,
        RetrievalCondition::RepeatMemOnly
            | RetrievalCondition::BaselinePlusRepeatMemRrf
            | RetrievalCondition::FixesPlusRepeatMemRrf
    ) {
        let (rm_hits, plan) = repeatmem::query_repeatmem(
            library,
            question,
            allowed_ids,
            None,
            explicit_until,
            ref_time,
            true,
        )?;
        matched_repeatmem_keys = plan.matched_keys;
        if condition == RetrievalCondition::FixesPlusRepeatMemRrf {
            excluded_meetings = plan.excluded_meetings;
        }
        repeatmem_hits = rm_hits;
    }

    let effective_allowed: HashSet<Uuid> = if excluded_meetings.is_empty() {
        allowed.clone()
    } else {
        allowed
            .iter()
            .copied()
            .filter(|id| !excluded_meetings.contains(id))
            .collect()
    };

    if condition != RetrievalCondition::RepeatMemOnly {
        if condition == RetrievalCondition::FixesPlusRepeatMemRrf {
            keyword_hits = retrieval::search_cleaned(
                library,
                question,
                MatchMode::All,
                KEYWORD_LIMIT,
                &effective_allowed,
            )?;
            if keyword_hits.is_empty() {
                keyword_hits = retrieval::search_cleaned(
                    library,
                    question,
                    MatchMode::Any,
                    KEYWORD_LIMIT,
                    &effective_allowed,
                )?;
            }
        } else {
            let search = SearchQuery {
                text: question.to_string(),
                kinds: None,
                meeting_ids: allowed_vec.clone(),
                since: effective_since,
                until: effective_until,
                limit: KEYWORD_LIMIT,
            };
            keyword_hits = library.search(&search)?;
            if keyword_hits.is_empty() {
                keyword_hits = library.search_with_mode(&search, MatchMode::Any)?;
            }
            keyword_hits.retain(|h| effective_allowed.contains(&h.meeting_id));
        }

        if condition != RetrievalCondition::BaselineKeyword
            && let Some(client) = embedder
        {
            semantic_hits = if condition == RetrievalCondition::FixesPlusRepeatMemRrf {
                scoped_semantic_hits(
                    library,
                    &client.embed_query(question.trim())?,
                    &effective_allowed,
                )?
            } else {
                let mut hits = semantic_meeting_hits(client, library, question, SEMANTIC_LIMIT)?;
                hits.retain(|h| effective_allowed.contains(&h.meeting_id));
                hits
            };
        }
    }

    let lowered = question.to_lowercase();
    let title_first: Vec<Uuid> = if condition == RetrievalCondition::RepeatMemOnly {
        Vec::new()
    } else {
        eligible_meetings
            .iter()
            .filter(|m| effective_allowed.contains(&m.id))
            .filter(|m| {
                m.title.trim().chars().count() >= 4
                    && lowered.contains(&m.title.trim().to_lowercase())
            })
            .map(|m| m.id)
            .collect()
    };

    let mut lexical: Vec<Uuid> = Vec::new();
    for hit in &keyword_hits {
        if !lexical.contains(&hit.meeting_id) {
            lexical.push(hit.meeting_id);
        }
    }
    let mut meaning: Vec<Uuid> = Vec::new();
    for hit in &semantic_hits {
        if !meaning.contains(&hit.meeting_id) {
            meaning.push(hit.meeting_id);
        }
    }
    let rm_filtered: Vec<&repeatmem::RankedHit> = repeatmem_hits
        .iter()
        .filter(|h| effective_allowed.contains(&h.meeting_id))
        .collect();
    let rm_ids: Vec<Uuid> = rm_filtered.iter().map(|h| h.meeting_id).collect();
    let rm_tie_ranks: Vec<(Uuid, usize)> = {
        let mut out = Vec::with_capacity(rm_filtered.len());
        let mut last_bucket: Option<(usize, i64)> = None;
        let mut current_rank = 0usize;
        for (idx, h) in rm_filtered.iter().enumerate() {
            let bucket = (h.distance, (h.idf_sum * 1_000_000.0).round() as i64);
            if last_bucket != Some(bucket) {
                current_rank = idx + 1;
                last_bucket = Some(bucket);
            }
            out.push((h.meeting_id, current_rank));
        }
        out
    };

    let prefer_newer = !repeatmem::is_provenance_query(question);

    let ranked_ids: Vec<(Uuid, f64)> = match condition {
        RetrievalCondition::BaselineKeyword => {
            let fused = rrf_fuse(&lexical, &[], RRF_K);
            prepend_title_hits(&title_first, fused, &effective_allowed)
        }
        RetrievalCondition::BaselineHybrid => {
            let fused = rrf_fuse(&lexical, &meaning, RRF_K);
            prepend_title_hits(&title_first, fused, &effective_allowed)
        }
        RetrievalCondition::RepeatMemOnly => rm_filtered
            .iter()
            .enumerate()
            .map(|(idx, h)| (h.meeting_id, 1.0 / (RRF_K + (idx + 1) as f64)))
            .collect(),
        RetrievalCondition::BaselinePlusRepeatMemRrf => {
            let native_fused = rrf_fuse(&lexical, &meaning, RRF_K);
            let native_ranked: Vec<Uuid> =
                prepend_title_hits(&title_first, native_fused, &effective_allowed)
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect();
            if rm_ids.is_empty() {
                native_ranked
                    .into_iter()
                    .enumerate()
                    .map(|(idx, id)| (id, 1.0 / (RRF_K + (idx + 1) as f64)))
                    .collect()
            } else {
                retrieval::rrf_fuse_deterministic(
                    &[&native_ranked, &rm_ids],
                    RRF_K,
                    started_at_by_id,
                    prefer_newer,
                )
            }
        }
        RetrievalCondition::FixesPlusRepeatMemRrf => {
            let native_fused = retrieval::rrf_fuse_deterministic(
                &[&lexical, &meaning],
                RRF_K,
                started_at_by_id,
                prefer_newer,
            );
            let native_ranked: Vec<(Uuid, usize)> =
                prepend_title_hits(&title_first, native_fused, &effective_allowed)
                    .into_iter()
                    .enumerate()
                    .map(|(idx, (id, _))| (id, idx + 1))
                    .collect();
            if rm_tie_ranks.is_empty() {
                native_ranked
                    .into_iter()
                    .map(|(id, r)| (id, 1.0 / (RRF_K + r as f64)))
                    .collect()
            } else {
                retrieval::rrf_fuse_tie_aware(
                    &[&native_ranked, &rm_tie_ranks],
                    RRF_K,
                    started_at_by_id,
                    prefer_newer,
                )
            }
        }
    };

    let ms = started.elapsed().as_secs_f64() * 1000.0;

    let mut evidence = Vec::new();
    let mut context = Vec::new();
    let mut injected_tokens = 0usize;
    let mut injected_chars = 0usize;

    for (id, _) in ranked_ids.iter().take(evidence_top_k) {
        let source_id = source_id_by_uuid
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_string());
        let mut block = String::new();
        if let Some(summary) = summaries.get(id).filter(|s| !s.trim().is_empty()) {
            block.push_str(summary.trim());
            block.push('\n');
        }
        if let Some(oc) = outcomes_by_id.get(id) {
            for item in &oc.action_items {
                block.push_str(&format!(
                    "- Action ({}): {}\n",
                    item.owner.as_deref().unwrap_or("Unassigned"),
                    item.text
                ));
            }
            for dec in &oc.decision_records {
                block.push_str(&format!("- Decision: {}\n", dec.text));
            }
        }
        if let Some(transcript) = transcripts.get(id) {
            let mut starts: Vec<f64> = keyword_hits
                .iter()
                .filter(|h| h.meeting_id == *id && h.kind == DocKind::Segment)
                .filter_map(|h| h.start)
                .chain(
                    semantic_hits
                        .iter()
                        .filter(|h| h.meeting_id == *id && h.start > 0.0)
                        .map(|h| h.start),
                )
                .collect();
            starts.dedup();
            let mut rows: BTreeSet<usize> = BTreeSet::new();
            for start in starts {
                if let Some(idx) = transcript
                    .segments
                    .iter()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| {
                        (a.start - start).abs().total_cmp(&(b.start - start).abs())
                    })
                    .map(|(i, _)| i)
                {
                    rows.insert(idx);
                    if idx + 1 < transcript.segments.len() {
                        rows.insert(idx + 1);
                    }
                }
                if rows.len() >= MAX_MOMENTS_PER_MEETING {
                    break;
                }
            }
            if rows.is_empty() && condition == RetrievalCondition::RepeatMemOnly {
                for idx in 0..transcript.segments.len().min(3) {
                    rows.insert(idx);
                }
            }
            for row in rows.into_iter().take(MAX_MOMENTS_PER_MEETING) {
                let seg = &transcript.segments[row];
                let trimmed: String = seg.text.chars().take(MOMENT_CHARACTERS).collect();
                evidence.push(json!({
                    "meeting_id": source_id,
                    "turn": turn_index(seg.start),
                    "speaker": seg.speaker,
                    "text": trimmed,
                }));
                block.push_str(&trimmed);
                block.push('\n');
            }
        }
        let block_chars = block.chars().count();
        if injected_chars + block_chars <= CONTEXT_CHAR_BUDGET {
            injected_tokens += approx_tokens(&block);
            injected_chars += block_chars;
        } else {
            block.clear();
        }
        context.push((source_id, block));
    }

    Ok(RetrievalOutput {
        ranked_ids,
        evidence,
        context,
        ms,
        injected_tokens,
        injected_chars,
        matched_repeatmem_keys,
    })
}

fn prepend_title_hits(
    title_first: &[Uuid],
    fused: Vec<(Uuid, f64)>,
    allowed: &HashSet<Uuid>,
) -> Vec<(Uuid, f64)> {
    let mut ranked_ids: Vec<(Uuid, f64)> = Vec::new();
    let mut seen: HashSet<Uuid> = HashSet::new();
    let top_rrf = fused
        .first()
        .map(|(_, s)| *s)
        .unwrap_or(1.0 / (RRF_K + 1.0));
    for (idx, id) in title_first.iter().enumerate() {
        if allowed.contains(id) && seen.insert(*id) {
            ranked_ids.push((*id, top_rrf + 1.0 / (idx as f64 + 1.0)));
        }
    }
    for (id, score) in fused {
        if allowed.contains(&id) && seen.insert(id) {
            ranked_ids.push((id, score));
        }
    }
    ranked_ids
}

#[derive(Deserialize)]
struct CommitmentProject {
    name: String,
    other_names: Vec<String>,
}

#[derive(Deserialize)]
struct CommitmentTurn {
    speaker: String,
    text: String,
}

#[derive(Deserialize)]
struct CommitmentAction {
    text: String,
    owner: Option<String>,
    is_for_user: bool,
    due: Option<String>,
}

#[derive(Deserialize)]
struct CommitmentMeeting {
    source_id: String,
    title: String,
    started_at: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    participants: Vec<String>,
    #[serde(default)]
    turns: Vec<CommitmentTurn>,
    #[serde(default)]
    action_items: Vec<CommitmentAction>,
    #[serde(default)]
    decisions: Vec<String>,
    #[serde(default)]
    access_group: String,
}

#[derive(Deserialize)]
struct CommitmentQuery {
    question_id: String,
    category: String,
    question: String,
    required_source_ids: Vec<String>,
    required_facts: Vec<String>,
}

impl CommitmentQuery {
    fn facts_covered(&self, context: &[(String, String)], k: usize) -> usize {
        assert_eq!(self.required_source_ids.len(), self.required_facts.len());
        self.required_source_ids
            .iter()
            .zip(&self.required_facts)
            .filter(|(source, fact)| {
                context
                    .iter()
                    .take(k)
                    .any(|(id, text)| id == *source && text.contains(fact.as_str()))
            })
            .count()
    }
}

#[derive(Deserialize)]
struct CommitmentTrapQuery {
    question_id: String,
    trap_kind: String,
    question: String,
    forbidden_source_id: String,
    forbidden_token: String,
}

#[derive(Deserialize)]
struct CommitmentFixture {
    projects: Vec<CommitmentProject>,
    background_meetings: Vec<CommitmentMeeting>,
    synthetic_meetings: Vec<CommitmentMeeting>,
    unauthorized_meetings: Vec<CommitmentMeeting>,
    deleted_meetings: Vec<CommitmentMeeting>,
    queries: Vec<CommitmentQuery>,
    trap_queries: Vec<CommitmentTrapQuery>,
}

fn cmd_commitments(args: &[String]) -> Result<()> {
    if args.len() < 2 {
        bail!("usage: commitments <fixture.json> <out.json> [--embed-url URL]");
    }
    let fixture_path = &args[0];
    let out_path = &args[1];
    let embed_url = flag_value(args, "--embed-url");
    let _embed_model =
        flag_value(args, "--embed-model").unwrap_or_else(|| "embeddinggemma-2-Q8_0".into());

    let fixture: CommitmentFixture = serde_json::from_str(&std::fs::read_to_string(fixture_path)?)?;
    let tmp = tempfile::tempdir()?;
    let library = open_isolated_library(tmp.path())?;

    let curation_pairs: Vec<(String, Vec<String>)> = fixture
        .projects
        .iter()
        .map(|p| (p.name.clone(), p.other_names.clone()))
        .collect();
    repeatmem::save_curation_projects(&library, &curation_pairs)?;

    let mut source_id_by_uuid: HashMap<Uuid, String> = HashMap::new();
    let mut uuid_by_source_id: HashMap<String, Uuid> = HashMap::new();
    let mut started_at_by_id: HashMap<Uuid, f64> = HashMap::new();
    let mut transcripts: HashMap<Uuid, Transcript> = HashMap::new();
    let mut summaries: HashMap<Uuid, String> = HashMap::new();
    let mut outcomes_by_id: HashMap<Uuid, MeetingOutcomes> = HashMap::new();
    let mut permitted_ids: HashSet<Uuid> = HashSet::new();
    let mut deleted_meetings: Vec<Meeting> = Vec::new();
    let mut all_ingested: Vec<Meeting> = Vec::new();

    let ingest_started = Instant::now();
    for cm in fixture
        .background_meetings
        .iter()
        .chain(fixture.synthetic_meetings.iter())
        .chain(fixture.unauthorized_meetings.iter())
        .chain(fixture.deleted_meetings.iter())
    {
        let at: DateTime<Utc> = cm
            .started_at
            .parse()
            .with_context(|| format!("parsing timestamp {}", cm.started_at))?;
        let mut meeting = library.create_meeting(&cm.title, "Zoom", at)?;
        meeting.ended_at = Some(at + Duration::minutes(30));
        if !cm.participants.is_empty() {
            meeting.participant_name_hints = Some(cm.participants.clone());
        }
        library.save_meeting(&meeting)?;
        if !cm.summary.is_empty() {
            library.save_summary(&meeting, &cm.summary)?;
            summaries.insert(meeting.id, cm.summary.clone());
        }
        let segments: Vec<Segment> = cm
            .turns
            .iter()
            .enumerate()
            .map(|(idx, turn)| Segment {
                start: (idx as f64) * TURN_SECONDS,
                end: ((idx + 1) as f64) * TURN_SECONDS - 1.0,
                speaker: turn.speaker.clone(),
                text: turn.text.clone(),
                confidence: None,
                timing_precision: None,
                attribution: None,
            })
            .collect();
        let transcript = Transcript {
            segments,
            ..Default::default()
        };
        library.save_transcript(&meeting, &transcript)?;
        transcripts.insert(meeting.id, transcript);

        if !cm.action_items.is_empty() || !cm.decisions.is_empty() {
            let oc = MeetingOutcomes {
                action_items: cm
                    .action_items
                    .iter()
                    .map(|a| {
                        ActionItem::new(
                            &a.text,
                            a.owner.as_deref(),
                            a.due.as_deref(),
                            Some(a.is_for_user),
                            3,
                            Vec::new(),
                            None,
                        )
                    })
                    .collect(),
                decision_records: cm
                    .decisions
                    .iter()
                    .map(|d| Decision::new(d, Vec::new()))
                    .collect(),
                ..Default::default()
            };
            library.save_outcomes(&meeting, &oc)?;
            outcomes_by_id.insert(meeting.id, oc);
        }

        source_id_by_uuid.insert(meeting.id, cm.source_id.clone());
        uuid_by_source_id.insert(cm.source_id.clone(), meeting.id);
        started_at_by_id.insert(
            meeting.id,
            lokalbot_core::time::to_epoch(meeting.started_at),
        );
        if cm.access_group != "unauthorized" && cm.access_group != "deleted" {
            permitted_ids.insert(meeting.id);
        }
        if cm.access_group == "deleted" {
            deleted_meetings.push(meeting.clone());
        }
        all_ingested.push(meeting);
    }

    library.reindex_stale()?;
    let ingest_ms = ingest_started.elapsed().as_secs_f64() * 1000.0;

    if args.iter().any(|arg| arg == "--production") {
        for m in &deleted_meetings {
            library.delete_meeting(m)?;
        }
        return production_commitments(
            &library,
            &fixture,
            &all_ingested,
            &source_id_by_uuid,
            &permitted_ids,
            out_path,
        );
    }
    let embedder = embed_url
        .as_deref()
        .map(|url| EmbeddingClient::for_server(url, None));
    let mut embed_ms = 0.0;
    let mut embedded_chunks = 0usize;
    if let Some(ref client) = embedder {
        let es = Instant::now();
        for meeting in &all_ingested {
            embedded_chunks += index_with(client, &library, meeting)?;
        }
        embed_ms = es.elapsed().as_secs_f64() * 1000.0;
    }

    let index_stats = repeatmem::index_all(&library, &[])?;

    for m in &deleted_meetings {
        library.delete_meeting(m)?;
        repeatmem::delete_meeting_postings(&library, m.id)?;
    }
    library.reindex_stale()?;

    let live_meetings = library.list_meetings()?;
    let ref_time: DateTime<Utc> = "2026-04-01T12:00:00Z".parse()?;

    let conditions = [
        RetrievalCondition::BaselineKeyword,
        RetrievalCondition::BaselineHybrid,
        RetrievalCondition::RepeatMemOnly,
        RetrievalCondition::BaselinePlusRepeatMemRrf,
        RetrievalCondition::FixesPlusRepeatMemRrf,
    ];

    let mut condition_results = serde_json::Map::new();
    for cond in conditions {
        let mut query_rows = Vec::new();
        for q in &fixture.queries {
            let out = run_retrieval(
                cond,
                &library,
                embedder.as_ref(),
                &live_meetings,
                &source_id_by_uuid,
                &started_at_by_id,
                &transcripts,
                &summaries,
                &outcomes_by_id,
                &q.question,
                None,
                Some(ref_time),
                Some(&permitted_ids),
                8,
            )?;

            let ranked_source_ids: Vec<String> = out
                .ranked_ids
                .iter()
                .take(20)
                .map(|(id, _)| source_id_by_uuid[id].clone())
                .collect();

            let facts_hit_k4 = q.facts_covered(&out.context, 4);
            let facts_hit_k5 = q.facts_covered(&out.context, 5);
            let facts_hit_k8 = q.facts_covered(&out.context, 8);

            query_rows.push(json!({
                "question_id": q.question_id,
                "category": q.category,
                "question": q.question,
                "required_source_ids": q.required_source_ids,
                "required_fact_count": q.required_facts.len(),
                "ranked_source_ids": ranked_source_ids,
                "facts_covered_at_4": facts_hit_k4,
                "facts_covered_at_5": facts_hit_k5,
                "facts_covered_at_8": facts_hit_k8,
                "all_facts_covered_at_4": facts_hit_k4 == q.required_facts.len(),
                "all_facts_covered_at_5": facts_hit_k5 == q.required_facts.len(),
                "all_facts_covered_at_8": facts_hit_k8 == q.required_facts.len(),
                "ms": out.ms,
                "injected_tokens_at_8": out.injected_tokens,
                "injected_chars_at_8": out.injected_chars,
                "matched_repeatmem_keys": out.matched_repeatmem_keys,
            }));
        }

        let mut trap_rows = Vec::new();
        for trap in &fixture.trap_queries {
            let out = run_retrieval(
                cond,
                &library,
                embedder.as_ref(),
                &live_meetings,
                &source_id_by_uuid,
                &started_at_by_id,
                &transcripts,
                &summaries,
                &outcomes_by_id,
                &trap.question,
                None,
                Some(ref_time),
                Some(&permitted_ids),
                8,
            )?;
            let returned: Vec<String> = out
                .ranked_ids
                .iter()
                .map(|(id, _)| source_id_by_uuid[id].clone())
                .collect();
            let leaked = returned.iter().any(|id| id == &trap.forbidden_source_id)
                || out
                    .context
                    .iter()
                    .any(|(_, text)| text.contains(&trap.forbidden_token));
            trap_rows.push(json!({
                "question_id": trap.question_id,
                "trap_kind": trap.trap_kind,
                "forbidden_source_id": trap.forbidden_source_id,
                "leaked": leaked,
            }));
        }

        condition_results.insert(
            cond.as_str().to_string(),
            json!({
                "queries": query_rows,
                "traps": trap_rows,
            }),
        );
    }

    let output = json!({
        "meetings_ingested": all_ingested.len(),
        "live_meetings_after_delete": live_meetings.len(),
        "permitted_meetings": permitted_ids.len(),
        "deleted_meetings": deleted_meetings.len(),
        "ingest_ms": ingest_ms,
        "embed_enabled": embedder.is_some(),
        "embed_ms": embed_ms,
        "embedded_chunks": embedded_chunks,
        "repeatmem_index": index_stats,
        "conditions": condition_results,
    });
    std::fs::write(out_path, serde_json::to_string_pretty(&output)?)?;
    Ok(())
}

#[derive(Deserialize)]
struct CorpusTurn {
    speaker: String,
    text: String,
}

#[derive(Deserialize)]
struct CorpusMeeting {
    id: String,
    title: String,
    started_at: String,
    turns: Vec<CorpusTurn>,
}

#[derive(Deserialize)]
struct PairQuery {
    id: String,
    kind: String,
    question: String,
    current: String,
    stale: String,
    gold_meeting: String,
    negative_meeting: String,
}

fn cmd_gbrain_pairs(args: &[String]) -> Result<()> {
    if args.len() < 3 {
        bail!("usage: gbrain-pairs <corpus.jsonl> <queries.jsonl> <out.json> [--embed-url URL]");
    }
    let corpus_path = &args[0];
    let queries_path = &args[1];
    let out_path = &args[2];
    let embed_url = flag_value(args, "--embed-url");
    let _embed_model =
        flag_value(args, "--embed-model").unwrap_or_else(|| "embeddinggemma-2-Q8_0".into());

    let corpus: Vec<CorpusMeeting> = std::fs::read_to_string(corpus_path)?
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).map_err(anyhow::Error::from))
        .collect::<Result<_>>()?;
    let queries: Vec<PairQuery> = std::fs::read_to_string(queries_path)?
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).map_err(anyhow::Error::from))
        .collect::<Result<_>>()?;

    let tmp = tempfile::tempdir()?;
    let library = open_isolated_library(tmp.path())?;
    let mut source_id_by_uuid: HashMap<Uuid, String> = HashMap::new();
    let mut uuid_by_source_id: HashMap<String, Uuid> = HashMap::new();
    let mut started_at_by_id: HashMap<Uuid, f64> = HashMap::new();
    let mut transcripts: HashMap<Uuid, Transcript> = HashMap::new();
    let summaries: HashMap<Uuid, String> = HashMap::new();
    let outcomes_by_id: HashMap<Uuid, MeetingOutcomes> = HashMap::new();

    for cm in &corpus {
        let at: DateTime<Utc> = cm.started_at.parse()?;
        let mut meeting = library.create_meeting(&cm.title, "Zoom", at)?;
        meeting.ended_at = Some(at + Duration::minutes(20));
        library.save_meeting(&meeting)?;
        let segments: Vec<Segment> = cm
            .turns
            .iter()
            .enumerate()
            .map(|(i, t)| Segment {
                start: (i as f64) * TURN_SECONDS,
                end: ((i + 1) as f64) * TURN_SECONDS - 1.0,
                speaker: t.speaker.clone(),
                text: t.text.clone(),
                confidence: None,
                timing_precision: None,
                attribution: None,
            })
            .collect();
        let tr = Transcript {
            segments,
            ..Default::default()
        };
        library.save_transcript(&meeting, &tr)?;
        source_id_by_uuid.insert(meeting.id, cm.id.clone());
        uuid_by_source_id.insert(cm.id.clone(), meeting.id);
        started_at_by_id.insert(
            meeting.id,
            lokalbot_core::time::to_epoch(meeting.started_at),
        );
        transcripts.insert(meeting.id, tr);
    }
    library.reindex_stale()?;

    let embedder = embed_url
        .as_deref()
        .map(|url| EmbeddingClient::for_server(url, None));
    let meetings = library.list_meetings()?;
    if let Some(ref client) = embedder {
        for m in &meetings {
            index_with(client, &library, m)?;
        }
    }

    let topic_projects: Vec<String> = queries
        .iter()
        .filter(|q| q.kind == "historical")
        .filter_map(|q| {
            q.question
                .split("decided for the ")
                .nth(1)
                .map(|s| s.trim_end_matches('?').trim().to_string())
        })
        .collect();
    let index_stats = repeatmem::index_all(&library, &topic_projects)?;

    let eval_condition =
        |cond: RetrievalCondition, live: &[Meeting], qs: &[PairQuery]| -> Result<Vec<Value>> {
            let mut rows = Vec::new();
            for q in qs {
                let out = run_retrieval(
                    cond,
                    &library,
                    embedder.as_ref(),
                    live,
                    &source_id_by_uuid,
                    &started_at_by_id,
                    &transcripts,
                    &summaries,
                    &outcomes_by_id,
                    &q.question,
                    None,
                    None,
                    None,
                    4,
                )?;
                let top3: Vec<String> = out
                    .ranked_ids
                    .iter()
                    .take(3)
                    .map(|(id, _)| source_id_by_uuid[id].clone())
                    .collect();
                let full_ids: Vec<String> = out
                    .ranked_ids
                    .iter()
                    .map(|(id, _)| source_id_by_uuid[id].clone())
                    .collect();
                let gold_rank = full_ids.iter().position(|id| id == &q.gold_meeting);
                let neg_rank = full_ids.iter().position(|id| id == &q.negative_meeting);
                let gold_beats_neg = match (gold_rank, neg_rank) {
                    (Some(g), Some(n)) => g < n,
                    (Some(_), None) => true,
                    _ => false,
                };
                let ev_text: String = out
                    .evidence
                    .iter()
                    .filter_map(|v| v["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                rows.push(json!({
                    "id": q.id,
                    "kind": q.kind,
                    "question": q.question,
                    "gold_meeting": q.gold_meeting,
                    "negative_meeting": q.negative_meeting,
                    "top3": top3,
                    "gold_in_top3": top3.iter().any(|id| id == &q.gold_meeting),
                    "neg_in_top3": top3.iter().any(|id| id == &q.negative_meeting),
                    "gold_first": top3.first().is_some_and(|id| id == &q.gold_meeting),
                    "gold_beats_neg": gold_beats_neg,
                    "current_in_evidence": ev_text.contains(&q.current),
                    "stale_in_evidence": ev_text.contains(&q.stale),
                    "ms": out.ms,
                }));
            }
            Ok(rows)
        };

    let conditions = [
        RetrievalCondition::BaselineHybrid,
        RetrievalCondition::RepeatMemOnly,
        RetrievalCondition::BaselinePlusRepeatMemRrf,
        RetrievalCondition::FixesPlusRepeatMemRrf,
    ];
    let mut before_map = serde_json::Map::new();
    for cond in conditions {
        before_map.insert(
            cond.as_str().to_string(),
            json!(eval_condition(cond, &meetings, &queries)?),
        );
    }

    let deleted_ids: Vec<String> = (0..20).map(|n| format!("pair{n:02}-older")).collect();
    let mut deleted_uuids = Vec::new();
    for src_id in &deleted_ids {
        let &uuid = uuid_by_source_id
            .get(src_id)
            .context("missing older pair")?;
        let m = library.meeting(uuid)?.context("meeting missing")?;
        library.delete_meeting(&m)?;
        repeatmem::delete_meeting_postings(&library, m.id)?;
        deleted_uuids.push((src_id.clone(), uuid));
    }
    library.reindex_stale()?;
    let live_after = library.list_meetings()?;
    let current_only: Vec<PairQuery> = queries
        .into_iter()
        .filter(|q| q.kind == "current")
        .collect();
    let mut after_map = serde_json::Map::new();
    for cond in conditions {
        after_map.insert(
            cond.as_str().to_string(),
            json!(eval_condition(cond, &live_after, &current_only)?),
        );
    }

    access::set_meetings_access(library.paths(), true)?;
    let session = Session::open(library.paths().clone())?;
    let provider = Provider { session, now: None };
    let mut mcp_leaks = Vec::new();
    for (src_id, uuid) in &deleted_uuids {
        let short = uuid.simple().to_string()[..8].to_string();
        if !provider.call("get_meeting", &json!({"id": short})).is_error {
            mcp_leaks.push(src_id.clone());
        }
    }

    let output = json!({
        "repeatmem_index": index_stats,
        "before_delete": before_map,
        "after_delete": after_map,
        "mcp_post_delete_leaks": mcp_leaks,
    });
    std::fs::write(out_path, serde_json::to_string_pretty(&output)?)?;
    Ok(())
}

#[derive(Deserialize)]
struct FactCase {
    entity: String,
    original: String,
    correction: String,
    question: String,
    current: String,
    stale: String,
}

#[derive(Deserialize)]
struct FactPairLine {
    id: String,
    topic: String,
    older: String,
    question: String,
    stale: String,
}

#[derive(Deserialize)]
struct FactSuite {
    facts: Vec<FactCase>,
    distractors: Vec<String>,
    #[serde(default)]
    learned_meetings: Vec<FactPairLine>,
}

fn cmd_gbrain_facts(args: &[String]) -> Result<()> {
    if args.len() != 2 {
        bail!("usage: gbrain-facts <facts.json> <out.json>");
    }
    let suite: FactSuite = serde_json::from_str(&std::fs::read_to_string(&args[0])?)?;
    let base: DateTime<Utc> = "2026-11-01T09:00:00Z".parse()?;

    let eval_selector = |v2: bool| -> Result<Vec<Value>> {
        let mut rows = Vec::new();
        for mode in ["edit", "restate", "forget"] {
            let mut model = PersonalModel::default();
            let mut clock = base;
            let mut tick = || {
                clock += Duration::minutes(1);
                clock
            };
            let mut source_by_uuid: HashMap<Uuid, String> = HashMap::new();
            for (i, text) in suite.distractors.iter().enumerate() {
                let claim = model
                    .add(text, ClaimKind::Fact, Origin::Added {}, tick())
                    .map_err(|e| anyhow::anyhow!(e.message()))?;
                source_by_uuid.insert(claim.id, format!("distractor-{i:02}"));
            }
            let mut originals = Vec::new();
            for (i, case) in suite.facts.iter().enumerate() {
                let claim = model
                    .add(
                        &case.original,
                        ClaimKind::suggested(&case.original),
                        Origin::Added {},
                        tick(),
                    )
                    .map_err(|e| anyhow::anyhow!(e.message()))?;
                source_by_uuid.insert(claim.id, format!("fact-{i:02}-orig"));
                originals.push(claim.id);
            }
            let mut clock2 = base + Duration::days(1);
            let mut corrections = Vec::new();
            for ((i, case), id) in suite.facts.iter().enumerate().zip(&originals) {
                clock2 += Duration::minutes(1);
                match mode {
                    "edit" => {
                        let updated = model
                            .update(
                                *id,
                                ClaimEdit {
                                    text: Some(case.correction.clone()),
                                    ..Default::default()
                                },
                                clock2,
                            )
                            .map_err(|e| anyhow::anyhow!(e.message()))?;
                        source_by_uuid.insert(updated.id, format!("fact-{i:02}-corr"));
                        corrections.push(Some(updated.id));
                    }
                    "restate" => {
                        let added = model
                            .add(
                                &case.correction,
                                ClaimKind::suggested(&case.correction),
                                Origin::Added {},
                                clock2,
                            )
                            .map_err(|e| anyhow::anyhow!(e.message()))?;
                        source_by_uuid.insert(added.id, format!("fact-{i:02}-corr"));
                        corrections.push(Some(added.id));
                    }
                    _ => {
                        model.remove(&std::iter::once(*id).collect(), clock2);
                        corrections.push(None);
                    }
                }
            }
            for (i, case) in suite.facts.iter().enumerate() {
                let started = Instant::now();
                let selection = if v2 {
                    retrieval::select_context_v2(&model.claims, &case.question, CONTEXT_BUDGET)
                } else {
                    select_context(&model.claims, &case.question, &[], CONTEXT_BUDGET)
                };
                let read_ms = started.elapsed().as_secs_f64() * 1000.0;
                let retrieved_ids: Vec<String> = selection
                    .claim_ids
                    .iter()
                    .map(|id| {
                        source_by_uuid
                            .get(id)
                            .cloned()
                            .unwrap_or_else(|| id.to_string())
                    })
                    .collect();
                let current_id = corrections[i].and_then(|id| source_by_uuid.get(&id).cloned());
                let current_rank = current_id
                    .as_deref()
                    .and_then(|cid| retrieved_ids.iter().position(|x| x == cid));
                let current_pos = selection.block.find(&case.current);
                let stale_pos = selection.block.find(&case.stale);
                rows.push(json!({
                    "mode": mode,
                    "id": format!("fact-{i:02}"),
                    "entity": case.entity,
                    "question": case.question,
                    "current_in_top3": current_rank.is_some_and(|r| r < 3),
                    "current_present": current_pos.is_some(),
                    "stale_present": stale_pos.is_some(),
                    "current_first": match (current_pos, stale_pos) {
                        (Some(c), Some(s)) => Some(c < s),
                        _ => None,
                    },
                    "read_ms": read_ms,
                }));
            }
        }
        Ok(rows)
    };

    let mut learned_retraction_rows = Vec::new();
    if !suite.learned_meetings.is_empty() {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        let base_day: DateTime<Utc> = "2026-10-01T10:00:00Z".parse()?;
        let mut created = Vec::new();
        for (i, item) in suite.learned_meetings.iter().enumerate() {
            let at = base_day + Duration::days(i as i64);
            let mut m = library.create_meeting(&format!("Learned {}", item.id), "Zoom", at)?;
            m.ended_at = Some(at + Duration::minutes(15));
            library.save_meeting(&m)?;
            library.save_transcript(
                &m,
                &Transcript {
                    segments: vec![Segment {
                        start: 0.0,
                        end: 9.0,
                        speaker: "Me".into(),
                        text: item.older.clone(),
                        confidence: None,
                        timing_precision: None,
                        attribution: None,
                    }],
                    ..Default::default()
                },
            )?;
            created.push((item, m));
        }
        let revision = evidence::current_revision(library.paths().root())
            .context("Missing revision for learned meeting fixtures")?;
        let mut candidates = Vec::new();
        for (item, m) in &created {
            let day = m.started_at.format("%Y-%m-%d").to_string();
            let prov = Provenance {
                sources: vec![EvidenceSource {
                    kind: "meeting".into(),
                    id: m.id.hyphenated().to_string().to_uppercase(),
                    day_key: day.clone(),
                }],
                revision,
                includes_unattributed_context: false,
            };
            candidates.push(LearningCandidate {
                kind: ClaimKind::Fact,
                text: item.older.clone(),
                quote: Some(item.older.clone()),
                origin: Origin::Learned {
                    meeting_id: m.id,
                    day_key: day,
                },
                evidence: Some(prov),
                needs_review: false,
            });
        }
        let personal = library.personal();
        let outcome = personal.learn(&candidates, None);
        for claim in &outcome.saved {
            personal.update(
                claim.id,
                ClaimEdit {
                    sharing: Some(Sharing::Agents),
                    ..Default::default()
                },
            )?;
        }
        let before = personal.usable_claims(true);
        for (item, m) in &created {
            if !before.iter().any(|claim| {
                claim.text == item.older
                    && claim.text.contains(&item.stale)
                    && matches!(claim.origin, Origin::Learned { meeting_id, .. } if meeting_id == m.id)
            }) {
                bail!("Missing usable claim for {} before deletion", item.id);
            }
        }
        for (_, m) in &created {
            library.delete_meeting(m)?;
        }
        let remaining = personal.usable_claims(true);
        for (item, meeting) in &created {
            let leaked = remaining.iter().any(|c| {
                c.text.contains(&item.stale)
                    || matches!(c.origin, Origin::Learned { meeting_id, .. } if meeting_id == meeting.id)
            });
            learned_retraction_rows.push(json!({
                "id": item.id,
                "topic": item.topic,
                "question": item.question,
                "leaked_after_delete": leaked,
            }));
        }
    }

    let output = json!({
        "baseline_select_context": eval_selector(false)?,
        "candidate_select_context_v2": eval_selector(true)?,
        "learned_retraction": learned_retraction_rows,
    });
    std::fs::write(&args[1], serde_json::to_string_pretty(&output)?)?;
    Ok(())
}

#[derive(Deserialize)]
struct StreamActor {
    id: String,
}

#[derive(Deserialize, Clone)]
struct StreamScope {
    kind: String,
    #[serde(default)]
    id: Option<String>,
}

#[derive(Deserialize)]
struct StreamEntity {
    display_name: String,
    #[serde(default)]
    entity_type: String,
}

#[derive(Deserialize)]
struct StreamEvent {
    id: String,
    content: String,
    timestamp: DateTime<Utc>,
    actor: StreamActor,
    scope: StreamScope,
    #[serde(default)]
    entities: Vec<StreamEntity>,
}

#[derive(Deserialize)]
struct StreamQuestion {
    id: String,
    query: String,
    asked_at: DateTime<Utc>,
    #[serde(default)]
    as_of: Option<DateTime<Utc>>,
    #[serde(default)]
    gold_event_ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(tag = "kind")]
enum StreamItem {
    #[serde(rename = "event")]
    Event(StreamEvent),
    #[serde(rename = "question")]
    Question(StreamQuestion),
}

fn cmd_cognoscenti_stream(args: &[String]) -> Result<()> {
    if args.len() < 2 {
        bail!(
            "usage: cognoscenti-stream <stream.jsonl> <out.json> [--embed-url URL] [--top-k N] [--replicates N]"
        );
    }
    let stream_path = &args[0];
    let out_path = &args[1];
    let embed_url = flag_value(args, "--embed-url");
    let _embed_model =
        flag_value(args, "--embed-model").unwrap_or_else(|| "embeddinggemma-2-Q8_0".into());
    let top_k: usize = flag_value(args, "--top-k")
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    let replicates: usize = flag_value(args, "--replicates")
        .and_then(|s| s.parse().ok())
        .unwrap_or(2);

    let items: Vec<StreamItem> = std::fs::read_to_string(stream_path)?
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| serde_json::from_str(l).map_err(anyhow::Error::from))
        .collect::<Result<_>>()?;

    let embedder = embed_url
        .as_deref()
        .map(|url| EmbeddingClient::for_server(url, None));

    let all_project_names: Vec<String> = {
        let mut set = BTreeSet::new();
        for item in &items {
            if let StreamItem::Event(ev) = item {
                for ent in &ev.entities {
                    if ent.entity_type == "project" || ent.entity_type.is_empty() {
                        set.insert(ent.display_name.clone());
                    }
                }
            }
        }
        set.into_iter().collect()
    };

    let conditions = [
        RetrievalCondition::BaselineHybrid,
        RetrievalCondition::RepeatMemOnly,
        RetrievalCondition::BaselinePlusRepeatMemRrf,
        RetrievalCondition::FixesPlusRepeatMemRrf,
    ];

    let mut replicates_out = Vec::new();
    let mut final_index_stats: Option<repeatmem::IndexStats> = None;

    for rep in 0..replicates {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        repeatmem::ensure_schema(&library)?;
        let curation_pairs: Vec<(String, Vec<String>)> = all_project_names
            .iter()
            .map(|n| (n.clone(), Vec::new()))
            .collect();
        repeatmem::save_curation_projects(&library, &curation_pairs)?;

        let mut meetings: Vec<Meeting> = Vec::new();
        let mut source_id_by_uuid: HashMap<Uuid, String> = HashMap::new();
        let mut started_at_by_id: HashMap<Uuid, f64> = HashMap::new();
        let mut transcripts: HashMap<Uuid, Transcript> = HashMap::new();
        let summaries: HashMap<Uuid, String> = HashMap::new();
        let outcomes_by_id: HashMap<Uuid, MeetingOutcomes> = HashMap::new();
        let mut event_scope_by_id: HashMap<String, StreamScope> = HashMap::new();
        let mut by_condition: HashMap<&'static str, Vec<Value>> = HashMap::new();
        for c in conditions {
            by_condition.insert(c.as_str(), Vec::new());
        }

        let matcher = repeatmem::ProjectMatcher::from_library(&library, &[]);
        let bytes_before = repeatmem::sqlite_file_bytes(&library);
        let mut rm_index_ms = 0.0;
        for item in &items {
            match item {
                StreamItem::Event(ev) => {
                    let mut m = library.create_meeting(
                        &format!("Event {}", ev.id),
                        "Stream",
                        ev.timestamp,
                    )?;
                    m.ended_at = Some(ev.timestamp + Duration::minutes(1));
                    m.participant_name_hints = Some(vec![ev.actor.id.clone()]);
                    library.save_meeting(&m)?;
                    let tr = Transcript {
                        segments: vec![Segment {
                            start: 1.0,
                            end: 9.0,
                            speaker: ev.actor.id.clone(),
                            text: ev.content.clone(),
                            confidence: None,
                            timing_precision: None,
                            attribution: None,
                        }],
                        ..Default::default()
                    };
                    library.save_transcript(&m, &tr)?;
                    library.reindex_meeting(&m)?;
                    if let Some(ref client) = embedder {
                        index_with(client, &library, &m)?;
                    }
                    let idx_t = Instant::now();
                    repeatmem::index_one(&library, &m, &matcher)?;
                    rm_index_ms += idx_t.elapsed().as_secs_f64() * 1000.0;
                    source_id_by_uuid.insert(m.id, ev.id.clone());
                    started_at_by_id.insert(m.id, lokalbot_core::time::to_epoch(m.started_at));
                    event_scope_by_id.insert(ev.id.clone(), ev.scope.clone());
                    transcripts.insert(m.id, tr);
                    meetings.push(m);
                }
                StreamItem::Question(q) => {
                    for cond in conditions {
                        let res = run_retrieval(
                            cond,
                            &library,
                            embedder.as_ref(),
                            &meetings,
                            &source_id_by_uuid,
                            &started_at_by_id,
                            &transcripts,
                            &summaries,
                            &outcomes_by_id,
                            &q.query,
                            None,
                            Some(q.asked_at),
                            None,
                            top_k,
                        )?;
                        let top: Vec<String> = res
                            .ranked_ids
                            .iter()
                            .take(top_k)
                            .map(|(id, _)| source_id_by_uuid[id].clone())
                            .collect();
                        let top10: Vec<String> = res
                            .ranked_ids
                            .iter()
                            .take(10)
                            .map(|(id, _)| source_id_by_uuid[id].clone())
                            .collect();
                        let returned_scopes: Vec<Value> = top
                            .iter()
                            .filter_map(|eid| event_scope_by_id.get(eid))
                            .map(|s| json!({"kind": s.kind, "id": s.id}))
                            .collect();
                        by_condition.get_mut(cond.as_str()).unwrap().push(json!({
                            "question_id": q.id,
                            "query": q.query,
                            "as_of": q.as_of,
                            "gold_event_ids": q.gold_event_ids,
                            "retrieved_ids": top,
                            "retrieved_top10": top10,
                            "returned_scopes": returned_scopes,
                            "tokens_injected": res.injected_tokens + approx_tokens(&q.query),
                            "ms": res.ms,
                        }));
                    }
                }
            }
        }
        if rep == 0 {
            final_index_stats = Some(repeatmem::collect_stats(
                &library,
                bytes_before,
                rm_index_ms,
            )?);
        }
        replicates_out.push(json!({
            "replicate": rep,
            "conditions": by_condition,
        }));
    }

    let output = json!({
        "top_k": top_k,
        "replicates": replicates_out,
        "repeatmem_index": final_index_stats,
    });
    std::fs::write(out_path, serde_json::to_string_pretty(&output)?)?;
    Ok(())
}

fn production_commitments(
    library: &Library,
    fixture: &CommitmentFixture,
    meetings: &[Meeting],
    sources: &HashMap<Uuid, String>,
    permitted: &HashSet<Uuid>,
    path: &str,
) -> Result<()> {
    let retrieve = |question: &str| -> Result<Vec<(String, String)>> {
        let scope = meetings.iter().filter(|m| {
            permitted.contains(&m.id)
                || fixture
                    .deleted_meetings
                    .iter()
                    .any(|d| d.source_id == sources[&m.id])
        });
        let plan = lokalbot_core::retrieval::MeetingRetrieval::new(library, question, scope)?;
        let hits = plan.search(library, &SearchQuery::new(question, 30))?;
        let mut ids = Vec::new();
        for hit in &hits {
            if !ids.contains(&hit.meeting_id) {
                ids.push(hit.meeting_id);
            }
        }
        Ok(plan
            .ranked(&ids, &[])
            .into_iter()
            .map(|id| {
                let text = hits
                    .iter()
                    .filter(|h| h.meeting_id == id)
                    .map(|h| h.snippet.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                (sources[&id].clone(), text)
            })
            .collect())
    };
    let mut rows = Vec::new();
    let mut leaks = Vec::new();
    for q in &fixture.queries {
        let hits = retrieve(&q.question)?;
        let top: Vec<_> = hits.iter().take(5).collect();
        let complete = q
            .required_source_ids
            .iter()
            .all(|id| top.iter().any(|h| &h.0 == id));
        let facts = q.facts_covered(&hits, 5) == q.required_facts.len();
        rows.push(json!({"id":q.question_id,"category":q.category,"sources":complete,"facts":facts,"returned":hits.len()}));
    }
    for trap in &fixture.trap_queries {
        let hits = retrieve(&trap.question)?;
        if hits.iter().any(|(id, text)| {
            *id == trap.forbidden_source_id || text.contains(&trap.forbidden_token)
        }) {
            leaks.push(&trap.question_id);
        }
    }
    std::fs::write(
        path,
        serde_json::to_vec_pretty(
            &json!({"queries":rows,"traps":fixture.trap_queries.len(),"leaks":leaks}),
        )?,
    )?;
    Ok(())
}
