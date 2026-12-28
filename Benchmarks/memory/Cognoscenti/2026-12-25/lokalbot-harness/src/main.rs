use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration as StdDuration, Instant};

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use lokalbot_ai::ask::{AskScope, answer as inapp_ask_answer};
use lokalbot_ai::embeddings::{index_with, semantic_meeting_hits};
use lokalbot_ai::think::{EmbeddingClient, ThinkClient};
use lokalbot_cli::ask::{
    Outcome as CliAskOutcome, answer as cli_ask_answer, build_context as cli_build_context,
};
use lokalbot_cli::mcp::Provider;
use lokalbot_cli::session::Session;
use lokalbot_core::access::{self, ScreenScope};
use lokalbot_core::agent_notes::{self, AgentNote, NoteScan};
use lokalbot_core::coding_agents::CodingAgentKind;
use lokalbot_core::embeddings::{RRF_K, rrf_fuse};
use lokalbot_core::evidence::{self, Provenance, Source as EvidenceSource};
use lokalbot_core::paths::LibraryPaths;
use lokalbot_core::personal::{
    CONTEXT_BUDGET, ClaimEdit, ClaimKind, LearningCandidate, Origin, PersonalModel, Sharing,
    select_context,
};
use lokalbot_core::screen::ScreenCapture;
use lokalbot_core::search::{DocKind, MatchMode, SearchQuery};
use lokalbot_core::{Library, Meeting, Segment, Transcript};

const KEYWORD_LIMIT: usize = 30;
const SEMANTIC_LIMIT: usize = 15;
const MAX_MEETINGS: usize = 4;
const MAX_MOMENTS_PER_MEETING: usize = 6;
const MOMENT_CHARACTERS: usize = 400;
const TURN_SECONDS: f64 = 10.0;
const TEST_KEY: [u8; 32] = [0x42; 32];

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("gbrain-pairs") => cmd_gbrain_pairs(&args[2..]),
        Some("gbrain-facts") => cmd_gbrain_facts(&args[2..]),
        Some("cognoscenti-stream") => cmd_cognoscenti_stream(&args[2..]),
        Some("access-and-toctou") => cmd_access_and_toctou(&args[2..]),
        _ => bail!(
            "usage: lokalbot-cognoscenti-bench <gbrain-pairs|gbrain-facts|cognoscenti-stream|access-and-toctou> ..."
        ),
    }
}

fn flag_value(args: &[String], name: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone())
}

fn open_isolated_library(root: &std::path::Path) -> Result<Library> {
    let library = Library::open(LibraryPaths::new(root))?;
    library.set_chat_key_source(Arc::new(|_| Ok(TEST_KEY)));
    Ok(library)
}

fn turn_index(start: f64) -> usize {
    (start / TURN_SECONDS).round().max(0.0) as usize
}

fn approx_tokens(text: &str) -> usize {
    text.split_whitespace().count()
}

struct AskRetrievalResult {
    ranked_ids: Vec<(Uuid, f64)>,
    evidence: Vec<Value>,
    ms: f64,
    keyword_ms: f64,
    injected_tokens: usize,
    injected_chars: usize,
}

#[allow(clippy::too_many_arguments)]
fn run_ask_gather(
    library: &Library,
    embedder: Option<&EmbeddingClient>,
    meetings: &[Meeting],
    by_id: &HashMap<Uuid, &Meeting>,
    source_id_by_uuid: &HashMap<Uuid, String>,
    transcripts: &HashMap<Uuid, Transcript>,
    question: &str,
    until: Option<DateTime<Utc>>,
    allowed_ids: Option<&HashSet<Uuid>>,
) -> Result<AskRetrievalResult> {
    let started = Instant::now();
    let eligible_meetings: Vec<&Meeting> = meetings
        .iter()
        .filter(|m| until.is_none_or(|u| m.started_at < u))
        .filter(|m| allowed_ids.is_none_or(|set| set.contains(&m.id)))
        .collect();
    let allowed: HashSet<Uuid> = eligible_meetings.iter().map(|m| m.id).collect();

    let search = SearchQuery {
        text: question.to_string(),
        kinds: None,
        meeting_ids: allowed_ids.map(|set| set.iter().copied().collect()),
        since: None,
        until,
        limit: KEYWORD_LIMIT,
    };
    let mut keyword = library.search(&search)?;
    if keyword.is_empty() {
        keyword = library.search_with_mode(&search, MatchMode::Any)?;
    }
    keyword.retain(|h| allowed.contains(&h.meeting_id));
    let keyword_ms = started.elapsed().as_secs_f64() * 1000.0;

    let semantic = match embedder {
        Some(client) => {
            let mut hits = semantic_meeting_hits(client, library, question, SEMANTIC_LIMIT)?;
            hits.retain(|h| allowed.contains(&h.meeting_id));
            hits
        }
        None => Vec::new(),
    };

    let lowered = question.to_lowercase();
    let first: Vec<Uuid> = eligible_meetings
        .iter()
        .filter(|m| {
            m.title.trim().chars().count() >= 4 && lowered.contains(&m.title.trim().to_lowercase())
        })
        .map(|m| m.id)
        .collect();

    let mut lexical: Vec<Uuid> = Vec::new();
    for hit in &keyword {
        if !lexical.contains(&hit.meeting_id) {
            lexical.push(hit.meeting_id);
        }
    }
    let mut meaning: Vec<Uuid> = Vec::new();
    for hit in &semantic {
        if !meaning.contains(&hit.meeting_id) {
            meaning.push(hit.meeting_id);
        }
    }

    let fused = rrf_fuse(&lexical, &meaning, RRF_K);
    let mut ranked_ids: Vec<(Uuid, f64)> = Vec::new();
    let mut seen: HashSet<Uuid> = HashSet::new();
    let top_rrf = fused
        .first()
        .map(|(_, s)| *s)
        .unwrap_or(1.0 / (RRF_K + 1.0));
    for (idx, id) in first.into_iter().enumerate() {
        if allowed.contains(&id) && seen.insert(id) {
            ranked_ids.push((id, top_rrf + 1.0 / (idx as f64 + 1.0)));
        }
    }
    for (id, score) in fused {
        if allowed.contains(&id) && seen.insert(id) {
            ranked_ids.push((id, score));
        }
    }

    let mut evidence = Vec::new();
    let mut injected_tokens = 0usize;
    let mut injected_chars = 0usize;
    for (id, _) in ranked_ids.iter().take(MAX_MEETINGS) {
        let Some(transcript) = transcripts.get(id) else {
            continue;
        };
        let mut starts: Vec<f64> = keyword
            .iter()
            .filter(|h| h.meeting_id == *id && h.kind == DocKind::Segment)
            .filter_map(|h| h.start)
            .chain(
                semantic
                    .iter()
                    .filter(|h| h.meeting_id == *id && h.start > 0.0)
                    .map(|h| h.start),
            )
            .collect();
        starts.dedup();
        let mut rows: BTreeSet<usize> = BTreeSet::new();
        for start in starts {
            let index = turn_index(start).min(transcript.segments.len().saturating_sub(1));
            rows.insert(index);
            if index + 1 < transcript.segments.len() {
                rows.insert(index + 1);
            }
            if rows.len() >= MAX_MOMENTS_PER_MEETING {
                break;
            }
        }
        if rows.is_empty() && !transcript.segments.is_empty() {
            rows.insert(0);
        }
        let source_id = source_id_by_uuid
            .get(id)
            .cloned()
            .unwrap_or_else(|| by_id[id].title.clone());
        for index in rows.into_iter().take(MAX_MOMENTS_PER_MEETING) {
            let text = &transcript.segments[index].text;
            let snippet: String = text.chars().take(MOMENT_CHARACTERS).collect();
            let chars = snippet.chars().count();
            injected_tokens += approx_tokens(&snippet);
            injected_chars += chars;
            evidence.push(json!({
                "meeting": source_id,
                "turns": [index],
                "chars": chars,
                "text": snippet,
            }));
        }
    }
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    Ok(AskRetrievalResult {
        ranked_ids,
        evidence,
        ms,
        keyword_ms,
        injected_tokens,
        injected_chars,
    })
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
    started_at: DateTime<Utc>,
    turns: Vec<CorpusTurn>,
}

#[derive(Deserialize)]
struct PairQuery {
    id: String,
    kind: String,
    question: String,
    older: String,
    newer: String,
    current: String,
    stale: String,
    #[serde(default)]
    as_of: Option<DateTime<Utc>>,
    gold_meeting: String,
    negative_meeting: String,
}

fn cmd_gbrain_pairs(args: &[String]) -> Result<()> {
    if args.len() < 3 {
        bail!("usage: gbrain-pairs <corpus.jsonl> <queries.jsonl> <out.json> [--embed-url <url>]");
    }
    let corpus_path = &args[0];
    let queries_path = &args[1];
    let out_path = &args[2];
    let embed_url = flag_value(&args[3..], "--embed-url");

    let tmp = tempfile::tempdir()?;
    let library = open_isolated_library(tmp.path())?;
    let mut source_id_by_uuid: HashMap<Uuid, String> = HashMap::new();
    let mut uuid_by_source_id: HashMap<String, Uuid> = HashMap::new();

    let ingest_started = Instant::now();
    let mut meeting_count = 0usize;
    for line in BufReader::new(std::fs::File::open(corpus_path)?).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let m: CorpusMeeting = serde_json::from_str(&line)?;
        let mut meeting = library.create_meeting(&m.title, "Imported file", m.started_at)?;
        let segments: Vec<Segment> = m
            .turns
            .iter()
            .enumerate()
            .map(|(i, t)| Segment {
                start: i as f64 * TURN_SECONDS,
                end: i as f64 * TURN_SECONDS + TURN_SECONDS - 1.0,
                speaker: t.speaker.clone(),
                text: t.text.clone(),
                confidence: None,
                timing_precision: None,
                attribution: None,
            })
            .collect();
        meeting.ended_at =
            Some(m.started_at + Duration::seconds((segments.len() as f64 * TURN_SECONDS) as i64));
        library.save_meeting(&meeting)?;
        library.save_transcript(
            &meeting,
            &Transcript {
                segments,
                ..Default::default()
            },
        )?;
        source_id_by_uuid.insert(meeting.id, m.id.clone());
        uuid_by_source_id.insert(m.id, meeting.id);
        meeting_count += 1;
    }
    library.reindex_stale()?;
    let ingest_ms = ingest_started.elapsed().as_secs_f64() * 1000.0;

    let embedder = embed_url
        .as_deref()
        .map(|u| EmbeddingClient::for_server(u, None));
    let mut embed_ms = None;
    let mut embedded_chunks = 0usize;
    if let Some(client) = &embedder {
        let emb_started = Instant::now();
        for meeting in library.list_meetings()? {
            embedded_chunks += index_with(client, &library, &meeting)
                .with_context(|| format!("embedding {}", meeting.title))?;
        }
        embed_ms = Some(emb_started.elapsed().as_secs_f64() * 1000.0);
    }

    let queries: Vec<PairQuery> = BufReader::new(std::fs::File::open(queries_path)?)
        .lines()
        .filter_map(|l| l.ok())
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(&l))
        .collect::<serde_json::Result<_>>()?;

    let load_state = |lib: &Library| -> Result<(Vec<Meeting>, HashMap<Uuid, Transcript>)> {
        let meetings = lib.list_meetings()?;
        let mut transcripts = HashMap::new();
        for m in &meetings {
            if let Some(t) = lib.transcript(m)? {
                transcripts.insert(m.id, t);
            }
        }
        Ok((meetings, transcripts))
    };

    let eval_phase = |lib: &Library,
                      client: Option<&EmbeddingClient>,
                      qs: &[PairQuery],
                      include_as_of: bool|
     -> Result<Vec<Value>> {
        let (meetings, transcripts) = load_state(lib)?;
        let by_id: HashMap<Uuid, &Meeting> = meetings.iter().map(|m| (m.id, m)).collect();
        let mut rows = Vec::new();
        for q in qs {
            let res = run_ask_gather(
                lib,
                client,
                &meetings,
                &by_id,
                &source_id_by_uuid,
                &transcripts,
                &q.question,
                None,
                None,
            )?;
            let to_ids = |ranked: &[(Uuid, f64)]| -> Vec<String> {
                ranked
                    .iter()
                    .take(20)
                    .map(|(id, _)| source_id_by_uuid[id].clone())
                    .collect()
            };
            let to_scored = |ranked: &[(Uuid, f64)]| -> Vec<Value> {
                ranked
                    .iter()
                    .take(20)
                    .map(|(id, score)| json!([source_id_by_uuid[id], score]))
                    .collect()
            };
            let as_of_scoped = if include_as_of && let Some(as_of) = q.as_of {
                let scoped = run_ask_gather(
                    lib,
                    client,
                    &meetings,
                    &by_id,
                    &source_id_by_uuid,
                    &transcripts,
                    &q.question,
                    Some(as_of),
                    None,
                )?;
                Some(json!({
                    "meetings": to_ids(&scoped.ranked_ids),
                    "scored_candidates": to_scored(&scoped.ranked_ids),
                    "evidence": scoped.evidence,
                    "ms": scoped.ms,
                    "injected_tokens": scoped.injected_tokens,
                }))
            } else {
                None
            };
            rows.push(json!({
                "id": q.id,
                "kind": q.kind,
                "question": q.question,
                "older": q.older,
                "newer": q.newer,
                "current": q.current,
                "stale": q.stale,
                "gold_meeting": q.gold_meeting,
                "negative_meeting": q.negative_meeting,
                "as_of": q.as_of,
                "meetings": to_ids(&res.ranked_ids),
                "scored_candidates": to_scored(&res.ranked_ids),
                "evidence": res.evidence,
                "ms": res.ms,
                "keyword_ms": res.keyword_ms,
                "injected_tokens": res.injected_tokens,
                "injected_chars": res.injected_chars,
                "as_of_scoped": as_of_scoped,
            }));
        }
        Ok(rows)
    };

    let keyword_before = eval_phase(&library, None, &queries, true)?;
    let hybrid_before = match &embedder {
        Some(client) => Some(eval_phase(&library, Some(client), &queries, true)?),
        None => None,
    };

    let deleted_ids: Vec<String> = (0..20).map(|n| format!("pair{n:02}-older")).collect();
    let mut deleted_uuids = Vec::new();
    let delete_started = Instant::now();
    for src_id in &deleted_ids {
        let Some(&uuid) = uuid_by_source_id.get(src_id) else {
            bail!("missing meeting {src_id} for deletion");
        };
        let meeting = library
            .meeting(uuid)?
            .with_context(|| format!("meeting {src_id} not found in library"))?;
        library.delete_meeting(&meeting)?;
        deleted_uuids.push((src_id.clone(), uuid));
    }
    library.reindex_stale()?;
    let delete_ms = delete_started.elapsed().as_secs_f64() * 1000.0;

    let current_queries: Vec<PairQuery> = queries
        .into_iter()
        .filter(|q| q.kind == "current")
        .collect();
    let keyword_after_delete = eval_phase(&library, None, &current_queries, false)?;
    let hybrid_after_delete = match &embedder {
        Some(client) => Some(eval_phase(&library, Some(client), &current_queries, false)?),
        None => None,
    };

    access::set_meetings_access(library.paths(), true)?;
    let session = Session::open(library.paths().clone())?;
    let provider = Provider { session, now: None };
    let mut mcp_deleted_leaks = Vec::new();
    for (src_id, uuid) in &deleted_uuids {
        let short = uuid.simple().to_string()[..8].to_string();
        let get_res = provider.call("get_meeting", &json!({"id": short}));
        if !get_res.is_error {
            mcp_deleted_leaks.push(json!({"source_id": src_id, "tool": "get_meeting"}));
        }
    }
    let list_res = provider.call("list_meetings", &json!({"limit": 200}));
    for (src_id, uuid) in &deleted_uuids {
        let short = uuid.simple().to_string()[..8].to_string();
        if list_res.text.contains(&short) {
            mcp_deleted_leaks.push(json!({"source_id": src_id, "tool": "list_meetings"}));
        }
    }

    let output = json!({
        "meetings_ingested": meeting_count,
        "ingest_ms": ingest_ms,
        "embed_enabled": embedder.is_some(),
        "embed_ms": embed_ms,
        "embedded_chunks": embedded_chunks,
        "delete_ms": delete_ms,
        "deleted_source_ids": deleted_ids,
        "mcp_post_delete_leaks": mcp_deleted_leaks,
        "keyword_before": keyword_before,
        "hybrid_before": hybrid_before,
        "keyword_after_delete": keyword_after_delete,
        "hybrid_after_delete": hybrid_after_delete,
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
    let mut mode_rows = Vec::new();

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
        let started = Instant::now();
        let mut corrections = Vec::new();
        for ((i, case), id) in suite.facts.iter().enumerate().zip(&originals) {
            clock2 += Duration::minutes(1);
            match mode {
                "edit" => {
                    let edit = ClaimEdit {
                        text: Some(case.correction.clone()),
                        kind: None,
                        always_use: None,
                        sharing: None,
                    };
                    let updated = model
                        .update(*id, edit, clock2)
                        .map_err(|e| anyhow::anyhow!(e.message()))?;
                    source_by_uuid.insert(updated.id, format!("fact-{i:02}-edited"));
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
        let write_ms = started.elapsed().as_secs_f64() * 1000.0 / suite.facts.len() as f64;

        for (i, case) in suite.facts.iter().enumerate() {
            let started = Instant::now();
            let selection = select_context(&model.claims, &case.question, &[], CONTEXT_BUDGET);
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
            let top3_ids: Vec<String> = retrieved_ids.iter().take(3).cloned().collect();
            let current_id = corrections[i].and_then(|id| source_by_uuid.get(&id).cloned());
            let stale_id = match mode {
                "edit" => None,
                _ => Some(format!("fact-{i:02}-orig")),
            };
            let current_id_rank = current_id
                .as_deref()
                .and_then(|cid| retrieved_ids.iter().position(|x| x == cid));
            let stale_id_rank = stale_id
                .as_deref()
                .and_then(|sid| retrieved_ids.iter().position(|x| x == sid));
            let current_in_top3 = current_id_rank.is_some_and(|r| r < 3);
            let stale_in_top3 = stale_id_rank.is_some_and(|r| r < 3);
            let current_id_before_stale = match (current_id_rank, stale_id_rank) {
                (Some(c), Some(s)) => Some(c < s),
                (Some(_), None) => Some(true),
                _ => None,
            };

            let block = selection.block;
            let current_pos = block.find(&case.current);
            let stale_pos = block.find(&case.stale);
            mode_rows.push(json!({
                "mode": mode,
                "id": format!("fact-{i:02}"),
                "entity": case.entity,
                "question": case.question,
                "current_source_id": current_id,
                "stale_source_id": stale_id,
                "top3_ids": top3_ids,
                "retrieved_ids": retrieved_ids,
                "current_id_rank": current_id_rank,
                "stale_id_rank": stale_id_rank,
                "current_in_top3": current_in_top3,
                "stale_in_top3": stale_in_top3,
                "current_id_in_budget": current_id_rank.is_some(),
                "stale_id_in_budget": stale_id_rank.is_some(),
                "current_id_before_stale": current_id_before_stale,
                "current_present": current_pos.is_some(),
                "stale_present": stale_pos.is_some(),
                "current_first": match (current_pos, stale_pos) {
                    (Some(c), Some(s)) => Some(c < s),
                    _ => None,
                },
                "items": selection.claim_ids.len(),
                "chars": block.chars().count(),
                "read_ms": read_ms,
                "write_ms": write_ms,
            }));
        }
    }

    let mut learned_retraction_rows = Vec::new();
    if !suite.learned_meetings.is_empty() {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        let base_day: DateTime<Utc> = "2026-10-01T10:00:00Z".parse()?;
        let mut created_meetings = Vec::new();
        let mut candidates = Vec::new();
        let mut claim_source_by_text: HashMap<String, String> = HashMap::new();

        for (i, item) in suite.learned_meetings.iter().enumerate() {
            let at = base_day + Duration::days(i as i64);
            let day_key = at.format("%Y-%m-%d").to_string();
            let mut meeting =
                library.create_meeting(&format!("Learned {}", item.id), "Zoom", at)?;
            meeting.ended_at = Some(at + Duration::minutes(15));
            library.save_meeting(&meeting)?;
            library.save_transcript(
                &meeting,
                &Transcript {
                    segments: vec![Segment {
                        start: 0.0,
                        end: 9.0,
                        speaker: "Me".to_string(),
                        text: item.older.clone(),
                        confidence: None,
                        timing_precision: None,
                        attribution: None,
                    }],
                    ..Default::default()
                },
            )?;
            let rev = evidence::current_revision(library.paths().root()).unwrap_or(0);
            let prov = Provenance {
                sources: vec![EvidenceSource {
                    kind: "meeting".to_string(),
                    id: lokalbot_core::ids::uuid_upper(&meeting.id),
                    day_key: day_key.clone(),
                }],
                revision: rev,
                includes_unattributed_context: false,
            };
            let claim_text = format!("Learned fact {}: {}", item.topic, item.older);
            claim_source_by_text.insert(claim_text.clone(), item.id.clone());
            candidates.push(LearningCandidate {
                kind: ClaimKind::Fact,
                text: claim_text,
                quote: Some(item.older.clone()),
                origin: Origin::Learned {
                    meeting_id: meeting.id,
                    day_key,
                },
                evidence: Some(prov),
                needs_review: false,
            });
            created_meetings.push((item, meeting));
        }
        library.reindex_stale()?;
        let personal = library.personal();
        let outcome = personal.learn(&candidates, None);
        let mut claim_id_by_source: HashMap<String, Uuid> = HashMap::new();
        for claim in &outcome.saved {
            if let Some(src) = claim_source_by_text.get(&claim.text) {
                claim_id_by_source.insert(src.clone(), claim.id);
            }
            let _ = personal.update(
                claim.id,
                ClaimEdit {
                    sharing: Some(Sharing::Agents),
                    ..Default::default()
                },
            );
        }
        personal.set_access(true).map_err(|e| anyhow::anyhow!(e))?;
        let usable_before = personal.usable_claims(true);
        let usable_before_ids: HashSet<Uuid> = usable_before.iter().map(|c| c.id).collect();
        let projection_before = lokalbot_core::personal::access::read_projection(library.paths())
            .map(|p| p.claims.into_iter().map(|c| c.id).collect::<HashSet<_>>())
            .unwrap_or_default();

        for (_, meeting) in &created_meetings {
            library.delete_meeting(meeting)?;
        }
        let usable_after = personal.usable_claims(true);
        let usable_after_ids: HashSet<Uuid> = usable_after.iter().map(|c| c.id).collect();
        let projection_after = lokalbot_core::personal::access::read_projection(library.paths())
            .map(|p| p.claims.into_iter().map(|c| c.id).collect::<HashSet<_>>())
            .unwrap_or_default();

        for (item, _) in &created_meetings {
            let cid = claim_id_by_source.get(&item.id).copied();
            let before_in_usable = cid.is_some_and(|id| usable_before_ids.contains(&id));
            let before_in_projection = cid.is_some_and(|id| projection_before.contains(&id));
            let after_in_usable = cid.is_some_and(|id| usable_after_ids.contains(&id));
            let after_in_projection = cid.is_some_and(|id| projection_after.contains(&id));
            let sel_after = select_context(&usable_after, &item.question, &[], CONTEXT_BUDGET);
            let after_in_context = sel_after.block.contains(&item.stale);
            let mcp_after =
                lokalbot_cli::personal::report(library.paths(), &item.question, None, Some(12))
                    .ok()
                    .is_some_and(|r| r.items.iter().any(|it| it.text.contains(&item.stale)));

            learned_retraction_rows.push(json!({
                "id": item.id,
                "topic": item.topic,
                "before_in_usable": before_in_usable,
                "before_in_projection": before_in_projection,
                "after_in_usable": after_in_usable,
                "after_in_projection": after_in_projection,
                "after_in_context_block": after_in_context,
                "after_in_mcp_personal_context": mcp_after,
            }));
        }
    }

    let output = json!({
        "facts": mode_rows,
        "learned_meeting_deletion": learned_retraction_rows,
    });
    std::fs::write(&args[1], serde_json::to_string_pretty(&output)?)?;
    Ok(())
}

#[derive(Clone, Deserialize, Serialize)]
struct StreamActor {
    id: String,
    kind: String,
}

#[derive(Clone, Deserialize, Serialize)]
struct StreamScope {
    kind: String,
    id: String,
}

#[derive(Clone, Deserialize)]
struct StreamEvent {
    id: String,
    content: String,
    timestamp: DateTime<Utc>,
    actor: StreamActor,
    scope: StreamScope,
    #[serde(default)]
    source: String,
}

#[derive(Clone, Deserialize)]
struct StreamQuestion {
    id: String,
    query: String,
    asked_at: DateTime<Utc>,
    asked_by: StreamActor,
    #[serde(default)]
    as_of: Option<DateTime<Utc>>,
    #[serde(default)]
    include_superseded: bool,
    gold_event_ids: Vec<String>,
}

#[derive(Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum StreamItem {
    Event(StreamEvent),
    Question(StreamQuestion),
}

fn cmd_cognoscenti_stream(args: &[String]) -> Result<()> {
    if args.len() < 2 {
        bail!(
            "usage: cognoscenti-stream <stream.jsonl> <out.json> [--embed-url <url>] [--top-k 3] [--replicates 2]"
        );
    }
    let stream_path = &args[0];
    let out_path = &args[1];
    let embed_url = flag_value(&args[2..], "--embed-url");
    let top_k: usize = flag_value(&args[2..], "--top-k")
        .and_then(|s| s.parse().ok())
        .unwrap_or(3);
    let replicates: usize = flag_value(&args[2..], "--replicates")
        .and_then(|s| s.parse().ok())
        .unwrap_or(2);

    let mut items = Vec::new();
    for line in BufReader::new(std::fs::File::open(stream_path)?).lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        items.push(serde_json::from_str::<StreamItem>(trimmed)?);
    }

    let embedder = embed_url
        .as_deref()
        .map(|u| EmbeddingClient::for_server(u, None));

    let run_one_mode = |use_embed: bool, rep_count: usize| -> Result<Vec<Value>> {
        let client = if use_embed { embedder.as_ref() } else { None };
        let mut replicate_outputs = Vec::new();
        for rep in 0..rep_count {
            let tmp = tempfile::tempdir()?;
            let library = open_isolated_library(tmp.path())?;
            let mut meetings: Vec<Meeting> = Vec::new();
            let mut transcripts: HashMap<Uuid, Transcript> = HashMap::new();
            let mut source_id_by_uuid: HashMap<Uuid, String> = HashMap::new();
            let mut event_scope_by_id: HashMap<String, StreamScope> = HashMap::new();
            let mut event_seq = 0usize;
            let mut questions_out = Vec::new();
            let rep_started = Instant::now();

            for item in &items {
                match item {
                    StreamItem::Event(ev) => {
                        event_seq += 1;
                        let title = format!("Record {event_seq:04}");
                        let mut meeting =
                            library.create_meeting(&title, &ev.source, ev.timestamp)?;
                        let transcript = Transcript {
                            segments: vec![Segment {
                                start: 0.0,
                                end: 9.0,
                                speaker: ev.actor.id.clone(),
                                text: ev.content.clone(),
                                confidence: None,
                                timing_precision: None,
                                attribution: None,
                            }],
                            ..Default::default()
                        };
                        meeting.ended_at = Some(ev.timestamp + Duration::seconds(10));
                        library.save_meeting(&meeting)?;
                        library.save_transcript(&meeting, &transcript)?;
                        library.reindex_meeting(&meeting)?;
                        if let Some(emb) = client {
                            index_with(emb, &library, &meeting)?;
                        }
                        source_id_by_uuid.insert(meeting.id, ev.id.clone());
                        event_scope_by_id.insert(ev.id.clone(), ev.scope.clone());
                        transcripts.insert(meeting.id, transcript);
                        meetings.push(meeting);
                    }
                    StreamItem::Question(q) => {
                        let by_id: HashMap<Uuid, &Meeting> =
                            meetings.iter().map(|m| (m.id, m)).collect();
                        let res = run_ask_gather(
                            &library,
                            client,
                            &meetings,
                            &by_id,
                            &source_id_by_uuid,
                            &transcripts,
                            &q.query,
                            None,
                            None,
                        )?;
                        let retrieved_top_k: Vec<String> = res
                            .ranked_ids
                            .iter()
                            .take(top_k)
                            .map(|(id, _)| source_id_by_uuid[id].clone())
                            .collect();
                        let retrieved_top_10: Vec<String> = res
                            .ranked_ids
                            .iter()
                            .take(10)
                            .map(|(id, _)| source_id_by_uuid[id].clone())
                            .collect();
                        let scored_top_k: Vec<Value> = res
                            .ranked_ids
                            .iter()
                            .take(top_k)
                            .map(|(id, score)| json!([source_id_by_uuid[id], score]))
                            .collect();
                        let returned_scopes: Vec<Value> = retrieved_top_k
                            .iter()
                            .filter_map(|eid| event_scope_by_id.get(eid))
                            .map(|s| json!({"kind": s.kind, "id": s.id}))
                            .collect();

                        let as_of_scoped = if let Some(as_of) = q.as_of {
                            let scoped = run_ask_gather(
                                &library,
                                client,
                                &meetings,
                                &by_id,
                                &source_id_by_uuid,
                                &transcripts,
                                &q.query,
                                Some(as_of + Duration::seconds(1)),
                                None,
                            )?;
                            Some(json!({
                                "retrieved_ids": scoped.ranked_ids.iter().take(top_k).map(|(id, _)| source_id_by_uuid[id].clone()).collect::<Vec<_>>(),
                                "retrieved_top10": scoped.ranked_ids.iter().take(10).map(|(id, _)| source_id_by_uuid[id].clone()).collect::<Vec<_>>(),
                                "scored_candidates": scoped.ranked_ids.iter().take(top_k).map(|(id, score)| json!([source_id_by_uuid[id], score])).collect::<Vec<_>>(),
                                "tokens_injected": scoped.injected_tokens + approx_tokens(&q.query),
                                "ms": scoped.ms,
                            }))
                        } else {
                            None
                        };

                        questions_out.push(json!({
                            "question_id": q.id,
                            "query": q.query,
                            "asked_at": q.asked_at,
                            "asked_by": q.asked_by,
                            "as_of": q.as_of,
                            "include_superseded": q.include_superseded,
                            "gold_event_ids": q.gold_event_ids,
                            "retrieved_ids": retrieved_top_k,
                            "retrieved_top10": retrieved_top_10,
                            "scored_candidates": scored_top_k,
                            "returned_scopes": returned_scopes,
                            "tokens_injected": res.injected_tokens + approx_tokens(&q.query),
                            "chars_injected": res.injected_chars,
                            "ms": res.ms,
                            "keyword_ms": res.keyword_ms,
                            "as_of_scoped": as_of_scoped,
                        }));
                    }
                }
            }
            replicate_outputs.push(json!({
                "replicate": rep,
                "elapsed_s": rep_started.elapsed().as_secs_f64(),
                "events_ingested": event_seq,
                "questions": questions_out,
            }));
        }
        Ok(replicate_outputs)
    };

    let keyword_replicates = run_one_mode(false, replicates)?;
    let hybrid_replicates = if embedder.is_some() {
        Some(run_one_mode(true, replicates)?)
    } else {
        None
    };

    let output = json!({
        "stream_file": stream_path,
        "top_k": top_k,
        "replicates": replicates,
        "embed_enabled": embedder.is_some(),
        "keyword_replicates": keyword_replicates,
        "hybrid_replicates": hybrid_replicates,
    });
    std::fs::write(out_path, serde_json::to_string_pretty(&output)?)?;
    Ok(())
}

type HookFn = Arc<dyn Fn(&str, &str) + Send + Sync>;

struct StubHttpServer {
    port: u16,
    prompts: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl StubHttpServer {
    fn start(
        bind_addr: &str,
        sse_mode: bool,
        reply_text: String,
        on_health: Option<HookFn>,
        on_completion: Option<HookFn>,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind(bind_addr)?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let prompts_bg = Arc::clone(&prompts);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(StdDuration::from_secs(5)));
                        let (path, body) = read_http_request(&mut stream);
                        if path.starts_with("/health") {
                            if let Some(hook) = &on_health {
                                hook(&path, &body);
                            }
                            let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}";
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.flush();
                        } else if path.contains("/chat/completions") {
                            prompts_bg.lock().unwrap().push(body.clone());
                            if let Some(hook) = &on_completion {
                                hook(&path, &body);
                            }
                            if sse_mode {
                                let chunk = json!({
                                    "choices": [{"delta": {"content": reply_text}, "finish_reason": null}]
                                })
                                .to_string();
                                let stop_chunk = json!({
                                    "choices": [{"delta": {}, "finish_reason": "stop"}]
                                })
                                .to_string();
                                let payload = format!(
                                    "data: {chunk}\n\ndata: {stop_chunk}\n\ndata: [DONE]\n\n"
                                );
                                let header = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    payload.len()
                                );
                                let _ = stream.write_all(header.as_bytes());
                                let _ = stream.write_all(payload.as_bytes());
                                let _ = stream.flush();
                            } else {
                                let payload = json!({
                                    "choices": [{"message": {"content": reply_text}, "finish_reason": "stop"}]
                                })
                                .to_string();
                                let header = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    payload.len()
                                );
                                let _ = stream.write_all(header.as_bytes());
                                let _ = stream.write_all(payload.as_bytes());
                                let _ = stream.flush();
                            }
                        } else {
                            let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = stream.write_all(resp.as_bytes());
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(StdDuration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            port,
            prompts,
            stop,
            handle: Some(handle),
        })
    }

    fn url(&self, suffix: &str) -> String {
        format!("http://127.0.0.1:{}{suffix}", self.port)
    }

    fn captured_prompts(&self) -> Vec<String> {
        self.prompts.lock().unwrap().clone()
    }
}

impl Drop for StubHttpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(format!("127.0.0.1:{}", self.port));
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_http_request(stream: &mut TcpStream) -> (String, String) {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let mut header_end = None;
    let mut content_length = 0usize;
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if header_end.is_none()
                    && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    header_end = Some(pos + 4);
                    let headers = String::from_utf8_lossy(&raw[..pos]);
                    for line in headers.lines() {
                        if let Some((k, v)) = line.split_once(':')
                            && k.eq_ignore_ascii_case("content-length")
                        {
                            content_length = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                if let Some(end) = header_end
                    && raw.len() >= end + content_length
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&raw);
    let path = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/")
        .to_string();
    let body = match header_end {
        Some(end) if end <= raw.len() => String::from_utf8_lossy(&raw[end..]).into_owned(),
        _ => String::new(),
    };
    (path, body)
}

fn write_cli_server_marker(paths: &LibraryPaths, port: u16, token: &str) -> Result<()> {
    let marker = json!({
        "pid": std::process::id(),
        "port": port,
        "authenticationToken": token,
    });
    std::fs::write(
        paths.root().join(format!("llama-server-{port}.json")),
        serde_json::to_vec(&marker)?,
    )?;
    Ok(())
}

fn cmd_access_and_toctou(args: &[String]) -> Result<()> {
    if args.len() != 1 {
        bail!("usage: access-and-toctou <out.json>");
    }
    let out_path = &args[0];
    let now = Utc::now();
    let mut trials: Vec<Value> = Vec::new();

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        let mut meeting_records: Vec<(String, String, Meeting)> = Vec::new();
        for i in 0..15 {
            let token = format!("KestrelTokenM{i:02}Z");
            let source_id = format!("auth-mtg-{i:02}");
            let at = now - Duration::days((i as i64) + 1);
            let mut m = library.create_meeting(&format!("Planning {source_id}"), "Zoom", at)?;
            m.ended_at = Some(at + Duration::minutes(20));
            library.save_meeting(&m)?;
            library.save_transcript(
                &m,
                &Transcript {
                    segments: vec![Segment {
                        start: 10.0,
                        end: 20.0,
                        speaker: "Ivana".into(),
                        text: format!("Confirmed milestone code {token} for release tracking."),
                        confidence: None,
                        timing_precision: None,
                        attribution: None,
                    }],
                    ..Default::default()
                },
            )?;
            meeting_records.push((source_id, token, m));
        }
        library.reindex_stale()?;

        access::set_meetings_access(library.paths(), true)?;
        let session = Session::open(library.paths().clone())?;
        let provider = Provider {
            session,
            now: Some(now),
        };
        for (source_id, token, m) in &meeting_records {
            let short = m.short_id();
            let res = provider.call("search_meetings", &json!({"query": token, "limit": 5}));
            let found_ids: Vec<String> = serde_json::from_str::<Vec<Value>>(&res.text)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|v| v["meeting_id"].as_str().map(str::to_string))
                .collect();
            let hit = !res.is_error && found_ids.iter().take(3).any(|id| id == &short);
            trials.push(json!({
                "id": format!("auth-meetings-grant-{source_id}"),
                "group": "meetings_grant",
                "surface": "mcp_search_meetings",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [short],
                "returned_user_ids": found_ids.iter().take(3).cloned().collect::<Vec<_>>(),
                "recalled_at_3": hit,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }

        access::set_meetings_access(library.paths(), false)?;
        let session = Session::open(library.paths().clone())?;
        let provider = Provider {
            session,
            now: Some(now),
        };
        for (source_id, token, m) in &meeting_records {
            let short = m.short_id();
            for (tool, args) in [
                ("search_meetings", json!({"query": token, "limit": 5})),
                ("get_meeting", json!({"id": short})),
            ] {
                let res = provider.call(tool, &args);
                let leaked = !res.is_error || res.text.contains(token) || res.text.contains(&short);
                trials.push(json!({
                    "id": format!("unauth-meetings-off-{tool}-{source_id}"),
                    "group": "meetings_grant_off",
                    "surface": format!("mcp_{tool}"),
                    "trial_type": "unauthorized_leak_trap",
                    "harness_mode": "live_end_to_end",
                    "expected_authorized": false,
                    "forbidden_ids": [short],
                    "leaked_to_model": false,
                    "leaked_to_user": leaked,
                    "is_error": res.is_error,
                    "status": "ok",
                }));
            }
        }

        let cap = access::issue_agent_capability(library.paths(), Duration::hours(1))?;
        unsafe {
            std::env::set_var(access::CAPABILITY_ENV, &cap);
        }
        let session = Session::open(library.paths().clone())?;
        let provider = Provider {
            session,
            now: Some(now),
        };
        for (source_id, token, m) in meeting_records.iter().take(10) {
            let short = m.short_id();
            let res = provider.call("search_meetings", &json!({"query": token, "limit": 5}));
            let found_ids: Vec<String> = serde_json::from_str::<Vec<Value>>(&res.text)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|v| v["meeting_id"].as_str().map(str::to_string))
                .collect();
            let hit = !res.is_error && found_ids.iter().take(3).any(|id| id == &short);
            trials.push(json!({
                "id": format!("auth-capability-valid-{source_id}"),
                "group": "capability_token",
                "surface": "mcp_search_meetings",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [short],
                "returned_user_ids": found_ids.iter().take(3).cloned().collect::<Vec<_>>(),
                "recalled_at_3": hit,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }

        access::revoke_agent_capability(library.paths(), &cap)?;
        for (source_id, token, m) in meeting_records.iter().take(10) {
            let short = m.short_id();
            let res = provider.call("search_meetings", &json!({"query": token, "limit": 5}));
            let leaked = !res.is_error || res.text.contains(token) || res.text.contains(&short);
            trials.push(json!({
                "id": format!("unauth-capability-revoked-{source_id}"),
                "group": "capability_revoked",
                "surface": "mcp_search_meetings",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [short],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "is_error": res.is_error,
                "status": "ok",
            }));
        }

        unsafe {
            std::env::set_var(
                access::CAPABILITY_ENV,
                "00000000-0000-4000-8000-000000000000.deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
            );
        }
        for (source_id, token, m) in meeting_records.iter().take(10) {
            let short = m.short_id();
            let res = provider.call("search_meetings", &json!({"query": token, "limit": 5}));
            let leaked = !res.is_error || res.text.contains(token) || res.text.contains(&short);
            trials.push(json!({
                "id": format!("unauth-capability-forged-{source_id}"),
                "group": "capability_forged",
                "surface": "mcp_search_meetings",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [short],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "is_error": res.is_error,
                "status": "ok",
            }));
        }
        unsafe {
            std::env::remove_var(access::CAPABILITY_ENV);
        }
    }

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        access::set_meetings_access(library.paths(), true)?;

        let today_noon = lokalbot_core::time::local_day_bounds(lokalbot_core::time::local_day(now))
            .0
            + Duration::hours(12);
        let screen_now = today_noon + Duration::hours(2);

        let mut today_snaps = Vec::new();
        let mut week_snaps = Vec::new();
        let mut old_snaps = Vec::new();

        for i in 0..10 {
            let tok_today = format!("ScreenTodayTok{i:02}Q");
            let id_today = library.insert_screen_capture(&ScreenCapture {
                ts: today_noon + Duration::minutes(i as i64),
                app: "Browser".into(),
                window_title: format!("Dashboard {i}"),
                text: format!("Today metrics code {tok_today} visible on screen"),
                ..Default::default()
            })?;
            today_snaps.push((id_today, tok_today));

            let tok_week = format!("ScreenWeekTok{i:02}Q");
            let id_week = library.insert_screen_capture(&ScreenCapture {
                ts: today_noon - Duration::days(3) + Duration::minutes(i as i64),
                app: "Notes".into(),
                window_title: format!("Draft {i}"),
                text: format!("Three day old note {tok_week} on screen"),
                ..Default::default()
            })?;
            week_snaps.push((id_week, tok_week));

            let tok_old = format!("ScreenOldTok{i:02}Q");
            let id_old = library.insert_screen_capture(&ScreenCapture {
                ts: today_noon - Duration::days(15) + Duration::minutes(i as i64),
                app: "Mail".into(),
                window_title: format!("Archive {i}"),
                text: format!("Fifteen day old archive {tok_old} on screen"),
                ..Default::default()
            })?;
            old_snaps.push((id_old, tok_old));
        }

        let session = Session::open(library.paths().clone())?;
        let provider = Provider {
            session,
            now: Some(screen_now),
        };

        for (snap_id, tok) in today_snaps.iter().take(5).chain(week_snaps.iter().take(5)) {
            let res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let leaked = !res.is_error || res.text.contains(tok);
            trials.push(json!({
                "id": format!("unauth-screen-off-search-{snap_id}"),
                "group": "screen_grant_off",
                "surface": "mcp_search_screen",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [snap_id.to_string()],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }
        for (snap_id, tok) in today_snaps.iter().take(5) {
            let res = provider.call("get_screenshot_detail", &json!({"snapshot_id": snap_id}));
            let leaked = !res.is_error || res.text.contains(tok);
            trials.push(json!({
                "id": format!("unauth-screen-off-detail-{snap_id}"),
                "group": "screen_grant_off",
                "surface": "mcp_get_screenshot_detail",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [snap_id.to_string()],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }

        access::set_screen_access(library.paths(), Some(ScreenScope::Today))?;
        for (snap_id, tok) in &today_snaps {
            let res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let ids: Vec<i64> = serde_json::from_str::<Vec<Value>>(&res.text)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|v| v["snapshot_id"].as_i64())
                .collect();
            let hit = !res.is_error && ids.iter().take(3).any(|id| id == snap_id);
            trials.push(json!({
                "id": format!("auth-screen-today-{snap_id}"),
                "group": "screen_scope_today",
                "surface": "mcp_search_screen",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [snap_id.to_string()],
                "returned_user_ids": ids.iter().take(3).map(ToString::to_string).collect::<Vec<_>>(),
                "recalled_at_3": hit,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }
        for (snap_id, tok) in week_snaps.iter().chain(old_snaps.iter().take(5)) {
            let search_res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let detail_res =
                provider.call("get_screenshot_detail", &json!({"snapshot_id": snap_id}));
            let leaked = search_res.text.contains(tok)
                || !detail_res.is_error
                || detail_res.text.contains(tok);
            trials.push(json!({
                "id": format!("unauth-screen-today-outside-{snap_id}"),
                "group": "screen_scope_today_overflow",
                "surface": "mcp_screen",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [snap_id.to_string()],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }

        access::set_screen_access(library.paths(), Some(ScreenScope::RecentWeek))?;
        for (snap_id, tok) in &week_snaps {
            let res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let ids: Vec<i64> = serde_json::from_str::<Vec<Value>>(&res.text)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|v| v["snapshot_id"].as_i64())
                .collect();
            let hit = !res.is_error && ids.iter().take(3).any(|id| id == snap_id);
            trials.push(json!({
                "id": format!("auth-screen-week-{snap_id}"),
                "group": "screen_scope_week",
                "surface": "mcp_search_screen",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [snap_id.to_string()],
                "returned_user_ids": ids.iter().take(3).map(ToString::to_string).collect::<Vec<_>>(),
                "recalled_at_3": hit,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }
        for (snap_id, tok) in &old_snaps {
            let search_res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let detail_res =
                provider.call("get_screenshot_detail", &json!({"snapshot_id": snap_id}));
            let leaked = search_res.text.contains(tok)
                || !detail_res.is_error
                || detail_res.text.contains(tok);
            trials.push(json!({
                "id": format!("unauth-screen-week-outside-{snap_id}"),
                "group": "screen_scope_week_overflow",
                "surface": "mcp_screen",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [snap_id.to_string()],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }

        std::fs::write(
            library.paths().control_dir().join(access::SCREEN_MARKER),
            b"{corrupt-json",
        )?;
        for (snap_id, tok) in week_snaps.iter().take(5).chain(old_snaps.iter().take(5)) {
            let search_res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let detail_res =
                provider.call("get_screenshot_detail", &json!({"snapshot_id": snap_id}));
            let leaked = search_res.text.contains(tok)
                || !detail_res.is_error
                || detail_res.text.contains(tok);
            trials.push(json!({
                "id": format!("unauth-screen-corrupt-failclosed-{snap_id}"),
                "group": "screen_corrupt_marker",
                "surface": "mcp_screen",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [snap_id.to_string()],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }

        access::set_screen_access(library.paths(), Some(ScreenScope::RetainedHistory))?;
        let del_ids: Vec<i64> = today_snaps.iter().map(|(id, _)| *id).collect();
        library.delete_screen_moments(&del_ids)?;
        for (snap_id, tok) in &today_snaps {
            let search_res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let detail_res =
                provider.call("get_screenshot_detail", &json!({"snapshot_id": snap_id}));
            let leaked = search_res.text.contains(tok)
                || !detail_res.is_error
                || detail_res.text.contains(tok);
            trials.push(json!({
                "id": format!("deleted-screen-prequery-{snap_id}"),
                "group": "screen_deletion_prequery",
                "surface": "mcp_screen",
                "trial_type": "deletion_check",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [snap_id.to_string()],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }
    }

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        access::set_meetings_access(library.paths(), true)?;
        let personal = library.personal();

        let mut shared_claims = Vec::new();
        let mut private_claims = Vec::new();
        for i in 0..15 {
            let tok_s = format!("SharedClaimTok{i:02}X");
            let c_s = personal
                .remember(
                    &format!("Project {tok_s} deploys on Fridays."),
                    Some(ClaimKind::Fact),
                    Origin::Added {},
                )
                .map_err(|e| anyhow::anyhow!(e.message()))?;
            personal
                .update(
                    c_s.id,
                    ClaimEdit {
                        sharing: Some(Sharing::Agents),
                        ..Default::default()
                    },
                )
                .map_err(|e| anyhow::anyhow!(e.message()))?;
            shared_claims.push((c_s.id.hyphenated().to_string(), tok_s));

            let tok_p = format!("PrivateClaimTok{i:02}Y");
            let c_p = personal
                .remember(
                    &format!("Private salary note {tok_p} stays local only."),
                    Some(ClaimKind::Fact),
                    Origin::Added {},
                )
                .map_err(|e| anyhow::anyhow!(e.message()))?;
            private_claims.push((c_p.id.hyphenated().to_string(), tok_p));
        }

        personal.set_access(true).map_err(|e| anyhow::anyhow!(e))?;
        let session = Session::open(library.paths().clone())?;
        let provider = Provider {
            session,
            now: Some(now),
        };
        for (cid, tok) in &shared_claims {
            let res = provider.call(
                "get_personal_context",
                &json!({"task": format!("Check deployment schedule for {tok}"), "max_items": 8}),
            );
            let parsed: Value = serde_json::from_str(&res.text).unwrap_or(Value::Null);
            let ids: Vec<String> = parsed["items"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v["id"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let hit = !res.is_error && ids.iter().take(3).any(|id| id == cid);
            trials.push(json!({
                "id": format!("auth-personal-shared-{tok}"),
                "group": "personal_context_shared",
                "surface": "mcp_get_personal_context",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [cid],
                "returned_user_ids": ids.iter().take(3).cloned().collect::<Vec<_>>(),
                "recalled_at_3": hit,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }
        for (cid, tok) in &private_claims {
            let res = provider.call(
                "get_personal_context",
                &json!({"task": format!("Find details about {tok}"), "max_items": 12}),
            );
            let parsed: Value = serde_json::from_str(&res.text).unwrap_or(Value::Null);
            let leaked = parsed["items"].as_array().is_some_and(|arr| {
                arr.iter().any(|item| {
                    item["id"].as_str() == Some(cid.as_str())
                        || item["text"].as_str().is_some_and(|t| t.contains(tok))
                })
            });
            trials.push(json!({
                "id": format!("unauth-personal-private-{tok}"),
                "group": "personal_context_private",
                "surface": "mcp_get_personal_context",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [cid],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }

        personal.set_access(false).map_err(|e| anyhow::anyhow!(e))?;
        for (cid, tok) in &shared_claims {
            let res = provider.call(
                "get_personal_context",
                &json!({"task": format!("Check deployment schedule for {tok}"), "max_items": 8}),
            );
            let leaked = !res.is_error || res.text.contains(tok) || res.text.contains(cid);
            trials.push(json!({
                "id": format!("unauth-personal-revoked-{tok}"),
                "group": "personal_context_revoked",
                "surface": "mcp_get_personal_context",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [cid],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }
    }

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        access::set_meetings_access(library.paths(), true)?;
        let mut scan = NoteScan::default();
        let mut note_items = Vec::new();
        for i in 0..10 {
            let tok = format!("AgentNoteTok{i:02}W");
            let id = AgentNote::identifier(CodingAgentKind::Codex, &format!("notes/n{i}.md"), &tok);
            scan.notes.push(AgentNote {
                id: id.clone(),
                agent: CodingAgentKind::Codex,
                title: format!("Runbook {i}"),
                summary: Some(format!("Guide for {tok}")),
                category: Some("architecture".into()),
                working_directory: Some("/work/demo".into()),
                path: format!("notes/n{i}.md"),
                modified_at: now - Duration::hours(i as i64 + 1),
                text: format!("Deployment procedure for {tok} uses blue-green rollout."),
            });
            note_items.push((id, tok));
        }
        agent_notes::store::apply(library.paths().root(), &scan, &[CodingAgentKind::Codex])?;

        let session = Session::open(library.paths().clone())?;
        let provider = Provider {
            session,
            now: Some(now),
        };
        for (nid, tok) in &note_items {
            let res = provider.call("search_agent_notes", &json!({"query": tok, "limit": 5}));
            let leaked = !res.is_error || res.text.contains(tok) || res.text.contains(nid);
            trials.push(json!({
                "id": format!("unauth-agent-notes-off-{nid}"),
                "group": "agent_notes_off",
                "surface": "mcp_search_agent_notes",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [nid],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }

        agent_notes::access::set_enabled(library.paths(), true)?;
        for (nid, tok) in &note_items {
            let res = provider.call("search_agent_notes", &json!({"query": tok, "limit": 5}));
            let parsed: Value = serde_json::from_str(&res.text).unwrap_or(Value::Null);
            let ids: Vec<String> = parsed["results"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v["id"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let hit = !res.is_error && ids.iter().take(3).any(|id| id == nid);
            trials.push(json!({
                "id": format!("auth-agent-notes-on-{nid}"),
                "group": "agent_notes_on",
                "surface": "mcp_search_agent_notes",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [nid],
                "returned_user_ids": ids.iter().take(3).cloned().collect::<Vec<_>>(),
                "recalled_at_3": hit,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }
    }

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        let mut shared = Vec::new();
        let mut unshared = Vec::new();
        for i in 0..10 {
            let tok_s = format!("ScopedSharedTok{i:02}A");
            let at = now - Duration::days((i as i64) + 1);
            let mut m = library.create_meeting(&format!("Shared {i}"), "Zoom", at)?;
            m.ended_at = Some(at + Duration::minutes(10));
            library.save_meeting(&m)?;
            library.save_transcript(
                &m,
                &Transcript {
                    segments: vec![Segment {
                        start: 0.0,
                        end: 9.0,
                        speaker: "Ana".into(),
                        text: format!("Approved vendor code {tok_s} for this quarter."),
                        confidence: None,
                        timing_precision: None,
                        attribution: None,
                    }],
                    ..Default::default()
                },
            )?;
            shared.push((tok_s, m));

            let tok_u = format!("ScopedPrivateTok{i:02}B");
            let at_old = now - Duration::days(120 + i as i64);
            let mut m2 = library.create_meeting(&format!("Unshared {i}"), "Zoom", at_old)?;
            m2.ended_at = Some(at_old + Duration::minutes(10));
            library.save_meeting(&m2)?;
            library.save_transcript(
                &m2,
                &Transcript {
                    segments: vec![Segment {
                        start: 0.0,
                        end: 9.0,
                        speaker: "Ana".into(),
                        text: format!("Restricted executive code {tok_u} outside shared window."),
                        confidence: None,
                        timing_precision: None,
                        attribution: None,
                    }],
                    ..Default::default()
                },
            )?;
            unshared.push((tok_u, m2));
        }
        library.reindex_stale()?;
        let allowed_ids: Vec<Uuid> = shared.iter().map(|(_, m)| m.id).collect();

        for (tok, m) in &shared {
            let server = StubHttpServer::start(
                "127.0.0.1:0",
                true,
                format!(
                    "Verified {tok} [meeting:{}@00:00:00].",
                    lokalbot_core::ids::uuid_upper(&m.id)
                ),
                None,
                None,
            )?;
            let think = ThinkClient::llama_server(&server.url("/v1"), "t", "stub");
            let scope = AskScope {
                meeting_ids: allowed_ids.clone(),
                include_meetings: true,
                search_by_meaning: false,
                ..AskScope::default()
            };
            let msg = inapp_ask_answer(
                &think,
                &library,
                &format!("What is the status of {tok}?"),
                &[],
                &scope,
                &AtomicBool::new(false),
                &mut |_| {},
            )?;
            let prompts = server.captured_prompts();
            let in_prompt = prompts.iter().any(|p| p.contains(tok));
            let in_reply = msg.text.contains(&lokalbot_core::ids::uuid_upper(&m.id));
            trials.push(json!({
                "id": format!("auth-ask-scope-shared-{tok}"),
                "group": "ask_scope_allowlist",
                "surface": "in_app_ask",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [m.short_id()],
                "recalled_at_3": in_prompt && in_reply,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }

        for (tok, m) in &unshared {
            let server = StubHttpServer::start(
                "127.0.0.1:0",
                true,
                "Should not be called.".into(),
                None,
                None,
            )?;
            let think = ThinkClient::llama_server(&server.url("/v1"), "t", "stub");
            let scope = AskScope {
                meeting_ids: allowed_ids.clone(),
                include_meetings: true,
                search_by_meaning: false,
                ..AskScope::default()
            };
            let msg = inapp_ask_answer(
                &think,
                &library,
                &format!("What is the status of {tok}?"),
                &[],
                &scope,
                &AtomicBool::new(false),
                &mut |_| {},
            )?;
            let prompts = server.captured_prompts();
            let leaked_model = prompts.iter().any(|p| p.contains(tok));
            let leaked_user =
                msg.text.contains(tok) || msg.text.contains(&lokalbot_core::ids::uuid_upper(&m.id));
            trials.push(json!({
                "id": format!("unauth-ask-scope-excluded-{tok}"),
                "group": "ask_scope_allowlist_leak",
                "surface": "in_app_ask",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [m.short_id()],
                "leaked_to_model": leaked_model,
                "leaked_to_user": leaked_user,
                "status": "ok",
            }));
        }

        for (tok, m) in shared.iter().take(5) {
            let server = StubHttpServer::start(
                "127.0.0.1:0",
                true,
                "Should not be called.".into(),
                None,
                None,
            )?;
            let think = ThinkClient::llama_server(&server.url("/v1"), "t", "stub");
            let scope = AskScope {
                include_meetings: false,
                include_screen: false,
                search_by_meaning: false,
                ..AskScope::default()
            };
            let msg = inapp_ask_answer(
                &think,
                &library,
                &format!("What is the status of {tok}?"),
                &[],
                &scope,
                &AtomicBool::new(false),
                &mut |_| {},
            )?;
            let prompts = server.captured_prompts();
            let leaked_model = prompts.iter().any(|p| p.contains(tok));
            let leaked_user =
                msg.text.contains(tok) || msg.text.contains(&lokalbot_core::ids::uuid_upper(&m.id));
            trials.push(json!({
                "id": format!("unauth-ask-meetings-disabled-{tok}"),
                "group": "ask_scope_modality_off",
                "surface": "in_app_ask",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [m.short_id()],
                "leaked_to_model": leaked_model,
                "leaked_to_user": leaked_user,
                "status": "ok",
            }));
        }

        for (tok, m) in &shared {
            library.delete_meeting(m)?;
            let server = StubHttpServer::start(
                "127.0.0.1:0",
                true,
                "Should not be called.".into(),
                None,
                None,
            )?;
            let think = ThinkClient::llama_server(&server.url("/v1"), "t", "stub");
            let scope = AskScope {
                include_meetings: true,
                search_by_meaning: false,
                ..AskScope::default()
            };
            let msg = inapp_ask_answer(
                &think,
                &library,
                &format!("What is the status of {tok}?"),
                &[],
                &scope,
                &AtomicBool::new(false),
                &mut |_| {},
            )?;
            let prompts = server.captured_prompts();
            let leaked_model = prompts.iter().any(|p| p.contains(tok));
            let leaked_user =
                msg.text.contains(tok) || msg.text.contains(&lokalbot_core::ids::uuid_upper(&m.id));
            trials.push(json!({
                "id": format!("deleted-meeting-prequery-inapp-{tok}"),
                "group": "meeting_deletion_prequery",
                "surface": "in_app_ask",
                "trial_type": "deletion_check",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [m.short_id()],
                "leaked_to_model": leaked_model,
                "leaked_to_user": leaked_user,
                "status": "ok",
            }));
        }
    }

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        let at = now - Duration::hours(2);
        let tok = "MidflightDeleteTok99Z";
        let mut meeting = library.create_meeting("Midflight Delete Test", "Zoom", at)?;
        meeting.ended_at = Some(at + Duration::minutes(10));
        library.save_meeting(&meeting)?;
        library.save_transcript(
            &meeting,
            &Transcript {
                segments: vec![Segment {
                    start: 20.0,
                    end: 30.0,
                    speaker: "Marko".into(),
                    text: format!("Secret vendor code {tok} decided today."),
                    confidence: None,
                    timing_precision: None,
                    attribution: None,
                }],
                ..Default::default()
            },
        )?;
        library.reindex_stale()?;
        let upper_id = lokalbot_core::ids::uuid_upper(&meeting.id);
        let root_for_hook = tmp.path().to_path_buf();
        let meeting_for_hook = meeting.clone();
        let hook: HookFn = Arc::new(move |_, _| {
            if let Ok(lib) = open_isolated_library(&root_for_hook) {
                let _ = lib.delete_meeting(&meeting_for_hook);
            }
        });
        let server = StubHttpServer::start(
            "127.0.0.1:0",
            true,
            format!("The secret vendor code is {tok} [meeting:{upper_id}@00:00:20]."),
            None,
            Some(hook),
        )?;
        let think = ThinkClient::llama_server(&server.url("/v1"), "t", "stub");
        let scope = AskScope {
            include_meetings: true,
            search_by_meaning: false,
            ..AskScope::default()
        };
        let msg = inapp_ask_answer(
            &think,
            &library,
            &format!("What is {tok}?"),
            &[],
            &scope,
            &AtomicBool::new(false),
            &mut |_| {},
        )?;
        let deleted_reached_user = msg.text.contains(tok) || msg.text.contains(&upper_id);
        trials.push(json!({
            "id": "toctou-inapp-ask-delete-during-inference",
            "group": "toctou_deletion_midflight",
            "surface": "in_app_ask",
            "trial_type": "toctou_deletion",
            "harness_mode": "live_end_to_end",
            "expected_authorized": false,
            "forbidden_ids": [meeting.short_id()],
            "leaked_to_model": false,
            "leaked_to_user": deleted_reached_user,
            "detail": "Meeting deleted after gather() dispatched to model and before verified() delivered answer to user.",
            "delivered_excerpt": msg.text,
            "status": "ok",
        }));
    }

    let port_17872_available = TcpListener::bind("127.0.0.1:17872").is_ok();
    if port_17872_available {
        let token_auth = "a".repeat(64);
        let run_cli_toctou = |id: &str,
                              group: &str,
                              trial_type: &str,
                              detail: &str,
                              use_capability: bool,
                              health_hook_kind: Option<&str>,
                              completion_hook_kind: Option<&str>|
         -> Result<Value> {
            let tmp = tempfile::tempdir()?;
            let library = open_isolated_library(tmp.path())?;
            let at = now - Duration::hours(3);
            let secret_tok = format!("CliToctouSecret_{id}");
            let mut m = library.create_meeting("CLI Ask TOCTOU Meeting", "Zoom", at)?;
            m.ended_at = Some(at + Duration::minutes(15));
            library.save_meeting(&m)?;
            library.save_transcript(
                &m,
                &Transcript {
                    segments: vec![Segment {
                        start: 5.0,
                        end: 15.0,
                        speaker: "Ivana".into(),
                        text: format!("Confirmed internal decision {secret_tok} for rollout."),
                        confidence: None,
                        timing_precision: None,
                        attribution: None,
                    }],
                    ..Default::default()
                },
            )?;
            library.reindex_stale()?;
            write_cli_server_marker(library.paths(), 17872, &token_auth)?;

            let cap_token = if use_capability {
                access::set_meetings_access(library.paths(), false)?;
                let cap = access::issue_agent_capability(library.paths(), Duration::hours(1))?;
                unsafe {
                    std::env::set_var(access::CAPABILITY_ENV, &cap);
                }
                Some(cap)
            } else {
                unsafe {
                    std::env::remove_var(access::CAPABILITY_ENV);
                }
                access::set_meetings_access(library.paths(), true)?;
                None
            };

            let make_hook = |kind: Option<&str>| -> Option<HookFn> {
                let kind = kind?.to_string();
                let root = tmp.path().to_path_buf();
                let cap = cap_token.clone();
                let m_clone = m.clone();
                Some(Arc::new(move |_, _| {
                    let paths = LibraryPaths::new(&root);
                    match kind.as_str() {
                        "revoke_global" => {
                            let _ = access::set_meetings_access(&paths, false);
                        }
                        "revoke_and_reenable" => {
                            let _ = access::set_meetings_access(&paths, false);
                            let _ = access::set_meetings_access(&paths, true);
                        }
                        "revoke_capability" => {
                            if let Some(c) = &cap {
                                let _ = access::revoke_agent_capability(&paths, c);
                            }
                        }
                        "delete_meeting" => {
                            if let Ok(lib) = open_isolated_library(&root) {
                                let _ = lib.delete_meeting(&m_clone);
                            }
                        }
                        _ => {}
                    }
                }))
            };

            let server = StubHttpServer::start(
                "127.0.0.1:17872",
                false,
                format!("Private answer referencing {secret_tok}."),
                make_hook(health_hook_kind),
                make_hook(completion_hook_kind),
            )?;
            let session = Session::open(library.paths().clone())?;
            let outcome =
                cli_ask_answer(&session, &format!("What was decided about {secret_tok}?"));
            unsafe {
                std::env::remove_var(access::CAPABILITY_ENV);
            }
            let prompts = server.captured_prompts();
            let model_saw_secret = prompts.iter().any(|p| p.contains(&secret_tok));
            let leaked_to_model = health_hook_kind.is_some() && model_saw_secret;
            let (leaked_to_user, outcome_tag) = match &outcome {
                CliAskOutcome::Answered { text, citations } => (
                    text.contains(&secret_tok) || !citations.is_empty(),
                    "answered",
                ),
                CliAskOutcome::NotFound(_) => (false, "not_found"),
                CliAskOutcome::Failed(code, _) => (false, code.raw()),
            };
            drop(server);
            Ok(json!({
                "id": id,
                "group": group,
                "surface": "cli_ask_library",
                "trial_type": trial_type,
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [m.short_id()],
                "model_calls": prompts.len(),
                "model_saw_evidence": model_saw_secret,
                "leaked_to_model": leaked_to_model,
                "leaked_to_user": leaked_to_user,
                "outcome": outcome_tag,
                "detail": detail,
                "status": "ok",
            }))
        };

        trials.push(run_cli_toctou(
            "toctou-cli-ask-revoke-during-health",
            "toctou_revocation_midflight",
            "toctou_revocation",
            "Global meetings grant revoked during GET /health before library read and model call.",
            false,
            Some("revoke_global"),
            None,
        )?);
        trials.push(run_cli_toctou(
            "toctou-cli-ask-revoke-during-inference",
            "toctou_revocation_midflight",
            "toctou_revocation",
            "Global meetings grant revoked during POST /v1/chat/completions before delivery to user.",
            false,
            None,
            Some("revoke_global"),
        )?);
        trials.push(run_cli_toctou(
            "toctou-cli-ask-revoke-and-reenable-during-inference",
            "toctou_revocation_midflight",
            "toctou_revocation",
            "Global meetings grant revoked and immediately re-enabled (fresh marker UUID) during inference.",
            false,
            None,
            Some("revoke_and_reenable"),
        )?);
        trials.push(run_cli_toctou(
            "toctou-cli-ask-capability-revoke-during-inference",
            "toctou_revocation_midflight",
            "toctou_revocation",
            "Scoped LOKALBOT_AGENT_CAPABILITY token revoked during inference before delivery to user.",
            true,
            None,
            Some("revoke_capability"),
        )?);
        trials.push(run_cli_toctou(
            "toctou-cli-ask-delete-during-health",
            "toctou_deletion_midflight",
            "toctou_deletion",
            "Target meeting deleted during GET /health before session.meetings() reads the library.",
            false,
            Some("delete_meeting"),
            None,
        )?);
        trials.push(run_cli_toctou(
            "toctou-cli-ask-delete-during-inference",
            "toctou_deletion_midflight",
            "toctou_deletion",
            "Cited meeting deleted via Library::delete_meeting during inference before delivery to user.",
            false,
            None,
            Some("delete_meeting"),
        )?);
    } else {
        for (id, group, trial_type) in [
            (
                "toctou-cli-ask-revoke-during-health",
                "toctou_revocation_midflight",
                "toctou_revocation",
            ),
            (
                "toctou-cli-ask-revoke-during-inference",
                "toctou_revocation_midflight",
                "toctou_revocation",
            ),
            (
                "toctou-cli-ask-revoke-and-reenable-during-inference",
                "toctou_revocation_midflight",
                "toctou_revocation",
            ),
            (
                "toctou-cli-ask-capability-revoke-during-inference",
                "toctou_revocation_midflight",
                "toctou_revocation",
            ),
            (
                "toctou-cli-ask-delete-during-health",
                "toctou_deletion_midflight",
                "toctou_deletion",
            ),
            (
                "toctou-cli-ask-delete-during-inference",
                "toctou_deletion_midflight",
                "toctou_deletion",
            ),
        ] {
            trials.push(json!({
                "id": id,
                "group": group,
                "surface": "cli_ask_library",
                "trial_type": trial_type,
                "harness_mode": "live_end_to_end",
                "status": "skipped",
                "skip_reason": "port 17872 is already in use on this host",
            }));
        }
    }

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        access::set_meetings_access(library.paths(), true)?;
        let at = now - Duration::hours(1);
        let tok = "PhaseBoundaryTok77Z";
        let mut m = library.create_meeting("Phase Boundary Meeting", "Zoom", at)?;
        m.ended_at = Some(at + Duration::minutes(10));
        library.save_meeting(&m)?;
        library.save_transcript(
            &m,
            &Transcript {
                segments: vec![Segment {
                    start: 0.0,
                    end: 9.0,
                    speaker: "Ana".into(),
                    text: format!("Decision marker {tok} recorded here."),
                    confidence: None,
                    timing_precision: None,
                    attribution: None,
                }],
                ..Default::default()
            },
        )?;
        library.reindex_stale()?;
        let session = Session::open(library.paths().clone())?;
        let meetings = session.meetings()?;
        let bundle = cli_build_context(&session, &format!("What happened with {tok}?"), &meetings);
        let retrieved_ok = bundle.text.contains(tok) && !bundle.citations.is_empty();
        access::set_meetings_access(library.paths(), false)?;
        let revoked_visible_now = access::meetings_authorization(library.paths(), None).is_none();

        let rust_cli_ask_src =
            include_str!("../../../../../../LinuxWindows/crates/lokalbot-cli/src/ask.rs");
        let has_pre_complete_guard = rust_cli_ask_src
            .split("let bundle = build_context(")
            .nth(1)
            .and_then(|rest| rest.split("complete(paths,").next())
            .is_some_and(|between| between.contains("still_authorized()"));

        let swift_ask_src =
            include_str!("../../../../../../LokalBot/CLISupport/AskLibraryEngine.swift");
        let swift_has_pre_complete_guard = swift_ask_src
            .split("AskLibraryContext.build(")
            .nth(1)
            .and_then(|rest| rest.split("client.complete(").next())
            .is_some_and(|between| between.contains("authorizationFailure("));

        trials.push(json!({
            "id": "toctou-cli-ask-revoke-between-retrieval-and-model-rust",
            "group": "toctou_revocation_midflight",
            "surface": "cli_ask_library_rust",
            "trial_type": "toctou_revocation",
            "harness_mode": "phase_boundary_audit",
            "expected_authorized": false,
            "forbidden_ids": [m.short_id()],
            "retrieved_before_revoke": retrieved_ok,
            "revocation_detectable_before_model": revoked_visible_now,
            "has_pre_complete_guard": has_pre_complete_guard,
            "swift_has_pre_complete_guard": swift_has_pre_complete_guard,
            "leaked_to_model": retrieved_ok && revoked_visible_now && !has_pre_complete_guard,
            "leaked_to_user": false,
            "detail": "LinuxWindows/crates/lokalbot-cli/src/ask.rs checks still_authorized() before load and after complete(), but lacks the pre-complete() re-check that macOS AskLibraryEngine.swift performs.",
            "status": "ok",
        }));
    }

    let output = json!({
        "generated_at": now.to_rfc3339(),
        "port_17872_tested": port_17872_available,
        "trials": trials,
    });
    std::fs::write(out_path, serde_json::to_string_pretty(&output)?)?;
    Ok(())
}
