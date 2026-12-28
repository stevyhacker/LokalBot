use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::LazyLock;

use anyhow::Result;
use chrono::{DateTime, Local, NaiveDate, Utc};
use regex::Regex;
use uuid::Uuid;

use crate::actions::{OutcomeProjection, attention_sorted, cluster_threads};
use crate::coding_agents::CodingAgentBurst;
use crate::coding_agents::attribution::{Attribution, Outcomes};
use crate::library::{Library, read_json, write_json};
use crate::model::*;
use crate::people::{self as people_mod, AppliedNames, PeopleInput, normalized};

pub const REVIEW_DAYS: i64 = 7;
pub const RECENT_WORK_DAYS: i64 = 30;
pub const MAXIMUM_WINDOWS: usize = 6;
pub const MAXIMUM_DECISIONS: usize = 8;
pub const MAXIMUM_MENTION_CHARACTERS: usize = 180;
pub const MAXIMUM_MENTIONS_PER_MEETING: usize = 3;
pub const RECENT_OTHERS_ACTION_DAYS: i64 = 14;
pub const MINIMUM_TOPIC_MEETINGS: usize = 3;
pub const MAXIMUM_TOPICS: usize = 10;
pub const MAXIMUM_AGENT_WORK: usize = 10;
pub const MAXIMUM_DIGEST_ENTRIES: usize = 12;
pub const MAXIMUM_WORK_SESSIONS: usize = 10;
pub const MAXIMUM_SCREEN_MOMENTS: usize = 8;
pub const MINIMUM_SUGGESTED_WORK_SECONDS: f64 = 15.0 * 60.0;
pub const MINIMUM_SUGGESTED_WORK_SESSIONS: usize = 2;
pub const MAXIMUM_SUGGESTED_WORK_PROJECTS: usize = 6;
const MAXIMUM_PERSON_PROJECTS: usize = 5;
const PERSON_PROJECT_MEETINGS: usize = 20;

const GENERIC_WORDS: &[&str] = &[
    "the",
    "and",
    "for",
    "with",
    "project",
    "work",
    "team",
    "new",
    "update",
    "updates",
    "review",
    "plan",
    "planning",
    "launch",
    "release",
    "meeting",
    "sync",
    "weekly",
    "migration",
    "improvements",
    "support",
    "feature",
    "features",
    "app",
];

pub fn significant_terms(name: &str) -> HashSet<String> {
    let key = normalized(name);
    let words: Vec<&str> = key.split(' ').filter(|w| !w.is_empty()).collect();
    let significant: HashSet<String> = words
        .iter()
        .filter(|w| w.chars().count() >= 3 && !GENERIC_WORDS.contains(w))
        .map(|w| w.to_string())
        .collect();
    if significant.is_empty() {
        words
            .iter()
            .filter(|w| w.chars().count() >= 2)
            .map(|w| w.to_string())
            .collect()
    } else {
        significant
    }
}

pub fn words(text: &str) -> HashSet<String> {
    normalized(text)
        .split(' ')
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

pub fn matches_words(term_sets: &[HashSet<String>], words: &HashSet<String>) -> bool {
    term_sets
        .iter()
        .any(|terms| !terms.is_empty() && terms.is_subset(words))
}

pub fn matches(term_sets: &[HashSet<String>], text: &str) -> bool {
    let folded = crate::ids::fold(text);
    let possible = term_sets
        .iter()
        .any(|terms| !terms.is_empty() && terms.iter().all(|t| folded.contains(t.as_str())));
    possible && matches_words(term_sets, &words(text))
}

static LINE_MARKER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(#+|[-*•]|\d+\.)\s*").expect("valid regex"));
static CHECKBOX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[[ xX]\]\s*").expect("valid regex"));
static LINE_STAMP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*[—–-]?\s*\[\d{1,2}:\d{2}(:\d{2})?\]").expect("valid regex"));
static LINE_SPEAKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(Them|Me|Local|Remote|Speaker)( \d+)?( · source \d+)?:\s*")
        .expect("valid regex")
});

fn cleaned_line(raw: &str) -> String {
    let line = LINE_MARKER.replace(raw, "");
    let line = CHECKBOX.replace(&line, "");
    let line = line.replace("**", "").replace('`', "");
    let line = LINE_STAMP.replace_all(&line, "");
    LINE_SPEAKER.replace(&line, "").trim().to_string()
}

pub fn excerpt(line: &str, term_sets: &[HashSet<String>], limit: usize) -> String {
    let text = line.trim();
    let chars: Vec<char> = text.chars().collect();
    let count = chars.len();
    if count <= limit {
        return text.to_string();
    }
    let all_terms: HashSet<&String> = term_sets.iter().flatten().collect();
    let mut anchor = 0;
    let mut index = 0;
    while index < count {
        if chars[index].is_alphanumeric() {
            let start = index;
            while index < count && chars[index].is_alphanumeric() {
                index += 1;
            }
            let word: String = chars[start..index].iter().collect();
            if words(&word).iter().any(|w| all_terms.contains(w)) {
                anchor = start;
                break;
            }
        } else {
            index += 1;
        }
    }
    let mut start = anchor
        .saturating_sub(50)
        .min(count.saturating_sub(limit - 2));
    if start > 0 && chars[start - 1] != ' ' {
        let mut next = start;
        while next < anchor && chars[next] != ' ' {
            next += 1;
        }
        start = if next < anchor { next + 1 } else { anchor };
    }
    let budget = limit - usize::from(start > 0) - 1;
    let mut end = count.min(start + budget);
    if end < count && chars[end] != ' ' {
        let mut previous = end - 1;
        while previous > anchor && chars[previous] != ' ' {
            previous -= 1;
        }
        if previous > anchor {
            end = previous;
        }
    }
    let mut result: String = chars[start..end]
        .iter()
        .collect::<String>()
        .trim()
        .to_string();
    if start > 0 {
        result = format!("…{result}");
    }
    if end < count {
        result.push('…');
    }
    result
}

const COMMON_APPS: &[&str] = &[
    "chrome",
    "google",
    "safari",
    "firefox",
    "slack",
    "zoom",
    "discord",
    "telegram",
    "notion",
    "github",
    "gitlab",
    "figma",
    "claude",
    "chatgpt",
    "openai",
    "anthropic",
    "cursor",
    "xcode",
    "finder",
    "meet",
    "teams",
    "microsoft",
    "apple",
    "mac",
    "macos",
    "ios",
    "iphone",
    "android",
    "whatsapp",
    "viber",
    "signal",
    "spotify",
    "youtube",
    "twitter",
    "linkedin",
    "gmail",
    "calendar",
    "jira",
    "linear",
    "loom",
    "docs",
    "sheets",
    "drive",
    "dropbox",
    "vscode",
    "zed",
    "windows",
    "linux",
    "ubuntu",
    "edge",
    "outlook",
    "libreoffice",
    "thunderbird",
    "davinci",
    "resolve",
    "explorer",
];

const TOPIC_STOP_WORDS: &[&str] = &[
    "the",
    "and",
    "for",
    "with",
    "from",
    "into",
    "onto",
    "about",
    "after",
    "before",
    "this",
    "that",
    "these",
    "those",
    "its",
    "our",
    "your",
    "their",
    "they",
    "them",
    "she",
    "his",
    "her",
    "him",
    "are",
    "was",
    "were",
    "been",
    "being",
    "does",
    "did",
    "done",
    "have",
    "has",
    "had",
    "will",
    "would",
    "should",
    "could",
    "can",
    "may",
    "might",
    "must",
    "not",
    "yes",
    "all",
    "any",
    "some",
    "each",
    "every",
    "both",
    "either",
    "neither",
    "other",
    "another",
    "such",
    "only",
    "also",
    "just",
    "very",
    "more",
    "most",
    "less",
    "least",
    "many",
    "much",
    "few",
    "first",
    "last",
    "next",
    "new",
    "old",
    "same",
    "different",
    "own",
    "there",
    "here",
    "then",
    "than",
    "when",
    "where",
    "what",
    "which",
    "who",
    "why",
    "how",
    "once",
    "while",
    "until",
    "because",
    "per",
    "via",
    "but",
    "nor",
    "yet",
    "please",
    "thanks",
    "thank",
    "okay",
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
    "january",
    "february",
    "march",
    "april",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
    "today",
    "tomorrow",
    "yesterday",
    "week",
    "weekly",
    "daily",
    "monthly",
    "quarter",
    "key",
    "points",
    "decisions",
    "decision",
    "action",
    "actions",
    "items",
    "item",
    "open",
    "questions",
    "question",
    "summary",
    "recap",
    "notes",
    "note",
    "steps",
    "step",
    "template",
    "language",
    "duration",
    "model",
    "words",
    "meeting",
    "meetings",
    "team",
    "discussion",
    "update",
    "updates",
    "review",
    "plan",
    "planning",
    "sync",
    "standup",
    "stand-up",
    "demo",
    "day",
    "call",
    "product",
    "agenda",
    "follow-up",
    "followup",
    "owner",
    "owners",
    "local",
    "speaker",
    "source",
    "unknown",
    "likely",
    "agreed",
    "discussed",
    "confirmed",
    "need",
    "needs",
    "check",
    "share",
    "send",
    "look",
    "ask",
    "set",
    "add",
    "use",
    "make",
    "keep",
    "get",
    "tldr",
    "api",
    "apis",
    "json",
    "sdk",
    "prs",
    "llm",
    "llms",
    "poc",
    "mvp",
    "eta",
    "ui",
    "ux",
    "url",
    "urls",
    "http",
    "https",
    "sql",
    "csv",
    "pdf",
    "ids",
    "okr",
    "okrs",
    "kpi",
    "kpis",
    "gpu",
    "cpu",
    "ram",
    "eod",
    "eow",
    "fyi",
    "tbd",
    "utc",
    "cet",
    "cest",
    "usd",
    "eur",
    "moe",
    "qa",
    "faq",
    "etc",
    "asap",
    "cto",
    "ceo",
    "cfo",
    "dev",
    "devs",
    "ops",
    "repo",
    "repos",
    "doc",
    "labs",
    "inc",
    "ltd",
    "llc",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Topic {
    pub name: String,
    pub meeting_ids: HashSet<Uuid>,
    pub last_mentioned: DateTime<Utc>,
}

fn topic_tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() || (c == '-' && !current.is_empty()) {
            current.push(c);
        } else if !current.is_empty() {
            out.push(current.trim_matches('-').to_string());
            current.clear();
        }
    }
    if !current.is_empty() {
        out.push(current.trim_matches('-').to_string());
    }
    out.retain(|w| !w.is_empty());
    out
}

fn within_one_edit(lhs: &str, rhs: &str) -> bool {
    let (left, right): (Vec<char>, Vec<char>) = (lhs.chars().collect(), rhs.chars().collect());
    if left.len().abs_diff(right.len()) > 1 {
        return false;
    }
    let (mut i, mut j, mut edits) = (0, 0, 0);
    while i < left.len() && j < right.len() {
        if left[i] == right[j] {
            i += 1;
            j += 1;
            continue;
        }
        edits += 1;
        if edits > 1 {
            return false;
        }
        match left.len().cmp(&right.len()) {
            std::cmp::Ordering::Greater => i += 1,
            std::cmp::Ordering::Less => j += 1,
            std::cmp::Ordering::Equal => {
                i += 1;
                j += 1;
            }
        }
    }
    edits + (left.len() - i) + (right.len() - j) <= 1
}

fn summary_body(summary: &str) -> String {
    summary
        .lines()
        .filter(|line| {
            let trimmed = line.trim();
            !trimmed.starts_with("# ")
                && !trimmed.contains("**Duration:**")
                && !trimmed.contains("**Template:**")
                && !trimmed.contains("**Model:**")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn detect_topics(
    meetings: &[&Meeting],
    summaries: &HashMap<Uuid, String>,
    projections: &HashMap<Uuid, &OutcomeProjection>,
    excluded_words: &HashSet<String>,
) -> Vec<Topic> {
    let excluded: HashSet<String> = excluded_words
        .iter()
        .map(|w| w.to_lowercase())
        .chain(TOPIC_STOP_WORDS.iter().map(|w| w.to_string()))
        .chain(COMMON_APPS.iter().map(|w| w.to_string()))
        .collect();
    let near_names: Vec<String> = excluded_words
        .iter()
        .map(|w| w.to_lowercase())
        .filter(|w| w.chars().count() >= 5)
        .collect();
    let mut surface: HashMap<String, BTreeMap<String, usize>> = HashMap::new();
    let mut meetings_by_term: HashMap<String, HashSet<Uuid>> = HashMap::new();
    let mut last: HashMap<String, DateTime<Utc>> = HashMap::new();
    let mut capitalized: HashMap<String, usize> = HashMap::new();
    let mut lowercase: HashMap<String, usize> = HashMap::new();
    let mut sentence_starts: HashMap<String, HashSet<Uuid>> = HashMap::new();
    let mut sentence_dates: HashMap<String, DateTime<Utc>> = HashMap::new();

    let mut scan = |text: &str, meeting: &Meeting, skip_sentence_start: bool| {
        for sentence in text.split(['.', '!', '?', ':', ';', '\n']) {
            for (index, word) in topic_tokens(sentence).into_iter().enumerate() {
                let key = word.to_lowercase();
                if word == key {
                    *lowercase.entry(word).or_default() += 1;
                    continue;
                }
                if skip_sentence_start && index == 0 {
                    if word.chars().count() >= 3 && !excluded.contains(&key) {
                        sentence_starts
                            .entry(key.clone())
                            .or_default()
                            .insert(meeting.id);
                        let date = sentence_dates.entry(key).or_insert(meeting.started_at);
                        *date = (*date).max(meeting.started_at);
                    }
                    continue;
                }
                if word.chars().count() < 3
                    || excluded.contains(&key)
                    || !word.chars().any(char::is_uppercase)
                    || !word.chars().any(char::is_alphabetic)
                {
                    continue;
                }
                *capitalized.entry(key.clone()).or_default() += 1;
                *surface
                    .entry(key.clone())
                    .or_default()
                    .entry(word.clone())
                    .or_default() += 1;
                meetings_by_term
                    .entry(key.clone())
                    .or_default()
                    .insert(meeting.id);
                let date = last.entry(key).or_insert(meeting.started_at);
                *date = (*date).max(meeting.started_at);
            }
        }
    };
    for meeting in meetings.iter().filter(|m| !m.is_merged_source()) {
        scan(
            meeting.calendar_title.as_deref().unwrap_or(&meeting.title),
            meeting,
            false,
        );
        if let Some(summary) = summaries.get(&meeting.id) {
            scan(&summary_body(summary), meeting, true);
        }
        if let Some(projection) = projections.get(&meeting.id) {
            for reference in projection.action_references() {
                scan(&reference.text, meeting, true);
            }
            for decision in &projection.outcomes.decision_records {
                scan(&decision.text, meeting, true);
            }
        }
    }
    for (key, ids) in sentence_starts {
        if let Some(set) = meetings_by_term.get_mut(&key) {
            set.extend(ids);
            if let Some(date) = sentence_dates.get(&key) {
                let entry = last.entry(key).or_insert(*date);
                *entry = (*entry).max(*date);
            }
        }
    }
    let mut topics: Vec<Topic> = meetings_by_term
        .into_iter()
        .filter_map(|(key, ids)| {
            if ids.len() < MINIMUM_TOPIC_MEETINGS
                || capitalized.get(&key).copied().unwrap_or(0)
                    < 3 * lowercase.get(&key).copied().unwrap_or(0)
                || (key.chars().count() >= 5
                    && near_names.iter().any(|n| {
                        n.chars().next() == key.chars().next() && within_one_edit(n, &key)
                    }))
            {
                return None;
            }
            let forms = surface.get(&key)?;
            let form = forms
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
                .map(|(f, _)| f.clone())?;
            Some(Topic {
                name: form,
                last_mentioned: last.get(&key).copied().unwrap_or_default(),
                meeting_ids: ids,
            })
        })
        .collect();
    topics.sort_by(|a, b| {
        b.meeting_ids
            .len()
            .cmp(&a.meeting_ids.len())
            .then(b.last_mentioned.cmp(&a.last_mentioned))
            .then(a.name.cmp(&b.name))
    });
    topics.truncate(MAXIMUM_TOPICS);
    topics
}

struct MeetingText<'a> {
    meeting: &'a Meeting,
    title_words: HashSet<String>,
    words: HashSet<String>,
    summary_lines: Vec<String>,
    outcome_texts: Vec<String>,
    transcript: Vec<(f64, String)>,
    transcript_words: HashSet<String>,
}

static SCREEN_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*\[screen:\d+\]").expect("valid regex"));

struct DaySessionEntry {
    day_key: String,
    session: WorkSession,
}

struct ParsedDayDigest {
    day_key: String,
    day: NaiveDate,
    date: DateTime<Utc>,
    digest: DayDigest,
}

struct AttributedBlock {
    block: ActivityBlock,
    shares: Vec<(String, f64)>,
}

fn attributed_blocks(
    activity: &[ActivityBlock],
    attribution: &Attribution,
    window_start: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Vec<AttributedBlock> {
    let clipped: Vec<ActivityBlock> = activity
        .iter()
        .filter(|b| {
            b.end > window_start && b.start < now && !crate::timeline::is_system_app(&b.app)
        })
        .map(|b| ActivityBlock {
            id: b.id,
            app: b.app.clone(),
            title: b.title.clone(),
            start: b.start.max(window_start),
            end: b.end.min(now),
        })
        .filter(|b| b.end > b.start)
        .collect();
    let shares = if attribution.is_empty() {
        vec![Vec::new(); clipped.len()]
    } else {
        attribution.shares_of(&clipped.iter().collect::<Vec<_>>())
    };
    let mut keys: HashMap<String, String> = HashMap::new();
    clipped
        .into_iter()
        .zip(shares)
        .map(|(block, shares)| AttributedBlock {
            block,
            shares: shares
                .into_iter()
                .map(|share| {
                    let key = keys
                        .entry(share.project)
                        .or_insert_with_key(|project| normalized(project));
                    (key.clone(), share.seconds)
                })
                .collect(),
        })
        .collect()
}

struct Context<'a> {
    texts: Vec<MeetingText<'a>>,
    threads: Vec<ActionThread>,
    projections: &'a [OutcomeProjection],
    activity: &'a [ActivityBlock],
    attributed: std::cell::OnceCell<Vec<AttributedBlock>>,
    curation: &'a ProjectCuration,
    attribution: &'a Attribution,
    day_sessions: Vec<DaySessionEntry>,
    digests: Vec<ParsedDayDigest>,
    saved_moments: Vec<ScreenMoment>,
    screen_excerpts: HashMap<Uuid, Vec<ProjectScreenMoment>>,
    people: &'a [PersonProfile],
    window_start: DateTime<Utc>,
    recent_work_start: DateTime<Utc>,
    now: DateTime<Utc>,
    today: NaiveDate,
}

impl Context<'_> {
    fn attributed_activity(&self) -> &[AttributedBlock] {
        self.attributed.get_or_init(|| {
            attributed_blocks(self.activity, self.attribution, self.window_start, self.now)
        })
    }
}

fn summary_mentions(
    term_sets: &[HashSet<String>],
    meeting_id: Uuid,
    lines: &[String],
) -> Vec<ProjectMention> {
    let mut out = Vec::new();
    for raw in lines {
        if raw.starts_with("# ") || !matches_words(term_sets, &words(raw)) {
            continue;
        }
        let line = cleaned_line(raw);
        if line.chars().count() < 12 || !matches(term_sets, &line) {
            continue;
        }
        out.push(ProjectMention {
            meeting_id,
            text: excerpt(&line, term_sets, MAXIMUM_MENTION_CHARACTERS),
            seek: None,
        });
        if out.len() == MAXIMUM_MENTIONS_PER_MEETING {
            break;
        }
    }
    out
}

fn transcript_mentions(
    term_sets: &[HashSet<String>],
    meeting_id: Uuid,
    lines: &[(f64, String)],
) -> Vec<ProjectMention> {
    let mut out = Vec::new();
    let mut index = 0;
    while index < lines.len() && out.len() < MAXIMUM_MENTIONS_PER_MEETING {
        if !matches(term_sets, &lines[index].1) {
            index += 1;
            continue;
        }
        let mut text = lines[index].1.clone();
        let mut next = index + 1;
        while text.chars().count() < 100 && next < lines.len() && next <= index + 2 {
            text = format!("{text} {}", lines[next].1);
            next += 1;
        }
        out.push(ProjectMention {
            meeting_id,
            text: excerpt(&text, term_sets, MAXIMUM_MENTION_CHARACTERS),
            seek: Some(lines[index].0),
        });
        index = next;
    }
    out
}

fn is_recent(thread: &ActionThread, today: NaiveDate) -> bool {
    if thread.resolved_due_date.is_some_and(|due| due >= today) {
        return true;
    }
    let cutoff = today - chrono::Duration::days(RECENT_OTHERS_ACTION_DAYS);
    crate::time::local_day(thread.latest().meeting_started_at) >= cutoff
}

#[allow(clippy::too_many_arguments)]
fn profile(
    id: String,
    name: String,
    kind: ProjectKind,
    other_names: Vec<String>,
    term_sets: Vec<HashSet<String>>,
    review_notes: Vec<ReviewNote>,
    rules: Vec<MatchRule>,
    context: &Context,
) -> ProjectProfile {
    let tracked_id = if kind == ProjectKind::Tracked {
        id.strip_prefix("tracked:")
            .and_then(|raw| Uuid::parse_str(raw).ok())
    } else {
        None
    };
    let mut linked: Vec<(&Meeting, Vec<ProjectMention>)> = Vec::new();
    let mut titled: HashSet<Uuid> = HashSet::new();
    for text in &context.texts {
        if matches_words(&term_sets, &text.title_words) {
            titled.insert(text.meeting.id);
        }
        let in_text = matches_words(&term_sets, &text.words);
        let in_transcript = matches_words(&term_sets, &text.transcript_words);
        if !in_text && !in_transcript {
            continue;
        }
        let mut mentions = summary_mentions(&term_sets, text.meeting.id, &text.summary_lines);
        if mentions.is_empty() {
            mentions = transcript_mentions(&term_sets, text.meeting.id, &text.transcript);
        }
        if mentions.is_empty()
            && let Some(outcome) = text.outcome_texts.iter().find(|o| matches(&term_sets, o))
        {
            mentions.push(ProjectMention {
                meeting_id: text.meeting.id,
                text: excerpt(outcome, &term_sets, MAXIMUM_MENTION_CHARACTERS),
                seek: None,
            });
        }
        linked.push((text.meeting, mentions));
    }
    linked.sort_by_key(|(m, _)| std::cmp::Reverse(m.started_at));
    let linked_ids: HashSet<Uuid> = linked.iter().map(|(m, _)| m.id).collect();

    let actions: Vec<ActionThread> = context
        .threads
        .iter()
        .filter(|t| {
            matches(&term_sets, &t.text)
                || t.references.iter().any(|r| titled.contains(&r.meeting_id))
        })
        .cloned()
        .collect();
    let (mut mine, mut others, mut older) = (Vec::new(), Vec::new(), Vec::new());
    for thread in attention_sorted(actions, context.today) {
        if thread.is_for_user() {
            mine.push(thread);
        } else if is_recent(&thread, context.today) {
            others.push(thread);
        } else {
            older.push(thread);
        }
    }

    let project_key = normalized(&name);
    let mut per_day: BTreeMap<String, f64> = BTreeMap::new();
    let mut per_window: HashMap<(String, String), f64> = HashMap::new();
    for AttributedBlock { block, shares } in context.attributed_activity() {
        let (start, end) = (block.start, block.end);
        let seconds = if !context.attribution.is_empty() {
            let matched = shares
                .iter()
                .find(|(key, _)| key == &project_key)
                .map_or(0.0, |(_, seconds)| *seconds);
            if matched > 0.0 {
                matched
            } else if tracked_id.is_none()
                && context
                    .attribution
                    .explicit_assignment(start, end)
                    .is_none()
                && shares.is_empty()
                && matches(&term_sets, &block.title)
            {
                (end - start).num_milliseconds() as f64 / 1000.0
            } else {
                continue;
            }
        } else {
            if !matches(&term_sets, &block.title) {
                continue;
            }
            (end - start).num_milliseconds() as f64 / 1000.0
        };
        if seconds <= 0.0 {
            continue;
        }
        *per_day
            .entry(crate::time::local_day(start).format("%Y-%m-%d").to_string())
            .or_default() += seconds;
        let title = crate::timeline::strip_browser_chrome(&block.title);
        *per_window.entry((block.app.clone(), title)).or_default() += seconds;
    }
    let mut days: Vec<(String, f64)> = per_day.into_iter().collect();
    days.sort_by(|a, b| b.0.cmp(&a.0));
    let mut windows: Vec<ProjectWindowTime> = per_window
        .into_iter()
        .map(|((app, title), seconds)| ProjectWindowTime {
            app,
            title,
            seconds,
        })
        .collect();
    windows.sort_by(|a, b| {
        b.seconds
            .partial_cmp(&a.seconds)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.title.cmp(&b.title))
    });
    let window_count = windows.len();
    windows.truncate(MAXIMUM_WINDOWS);

    let work_sessions = linked_work_sessions(&name, tracked_id, &term_sets, context);
    let agent_work = linked_agent_work(&name, tracked_id, &term_sets, context);
    let digest_entries = linked_digest_entries(tracked_id, &term_sets, &rules, context);
    let screen_moments = linked_screen_moments(tracked_id, &term_sets, &rules, context);

    let mut decisions: Vec<(MeetingRef, Decision)> = context
        .projections
        .iter()
        .filter(|p| linked_ids.contains(&p.meeting.id))
        .flat_map(|p| {
            p.outcomes
                .decision_records
                .iter()
                .filter(|d| matches(&term_sets, &d.text))
                .map(move |d| (people_mod::meeting_ref(&p.meeting), d.clone()))
        })
        .collect();
    decisions.sort_by_key(|(m, _)| std::cmp::Reverse(m.started_at));
    decisions.truncate(MAXIMUM_DECISIONS);

    let mut related: Vec<(&PersonProfile, usize)> = context
        .people
        .iter()
        .map(|p| {
            (
                p,
                p.meetings
                    .iter()
                    .filter(|m| linked_ids.contains(&m.id))
                    .count(),
            )
        })
        .filter(|(_, n)| *n > 0)
        .collect();
    related.sort_by_key(|a| std::cmp::Reverse(a.1));
    let people: Vec<String> = related
        .into_iter()
        .take(8)
        .map(|(p, _)| p.name.clone())
        .collect();

    let mut last_active = linked.first().map(|(m, _)| m.started_at);
    if let Some((day, _)) = days.first()
        && let Ok(date) = NaiveDate::parse_from_str(day, "%Y-%m-%d")
    {
        let start = crate::time::local_day_bounds(date).0;
        last_active = Some(last_active.map_or(start, |l| l.max(start)));
    }
    let week_seconds = days.iter().map(|(_, s)| s).sum();
    for note in &review_notes {
        if let Ok(date) = NaiveDate::parse_from_str(&note.last_active_day, "%Y-%m-%d") {
            let start = crate::time::local_day_bounds(date).0;
            last_active = Some(last_active.map_or(start, |l| l.max(start)));
        }
    }
    for day_key in work_sessions
        .first()
        .map(|s| s.day_key.as_str())
        .into_iter()
        .chain(agent_work.first().map(|w| w.day_key.as_str()))
        .chain(digest_entries.first().map(|e| e.day_key.as_str()))
        .chain(screen_moments.first().map(|m| m.day_key.as_str()))
    {
        if let Ok(date) = NaiveDate::parse_from_str(day_key, "%Y-%m-%d") {
            let start = crate::time::local_day_bounds(date).0;
            last_active = Some(last_active.map_or(start, |l| l.max(start)));
        }
    }
    ProjectProfile {
        id,
        kind,
        name,
        other_names,
        meetings: linked
            .iter()
            .map(|(m, _)| people_mod::meeting_ref(m))
            .collect(),
        mentions: linked
            .into_iter()
            .flat_map(|(_, mentions)| mentions)
            .collect(),
        my_actions: mine,
        others_actions: others,
        older_others_actions: older,
        decisions,
        people,
        week_seconds,
        days,
        windows,
        window_count,
        last_active,
        summary: None,
        review_notes,
        agent_work,
        digest_entries,
        work_sessions,
        screen_moments,
        rules,
    }
}

fn build_day_sessions(
    activity: &[ActivityBlock],
    attribution: &Attribution,
    since: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Vec<DaySessionEntry> {
    let mut by_day: BTreeMap<String, Vec<ActivityBlock>> = BTreeMap::new();
    for block in activity
        .iter()
        .filter(|b| b.end > since && b.start < now && !crate::timeline::is_system_app(&b.app))
    {
        let start = block.start.max(since);
        let end = block.end.min(now);
        if end <= start {
            continue;
        }
        let key = crate::time::local_day(start).format("%Y-%m-%d").to_string();
        by_day.entry(key).or_default().push(ActivityBlock {
            id: block.id,
            app: block.app.clone(),
            title: block.title.clone(),
            start,
            end,
        });
    }
    let mut entries = Vec::new();
    for (day_key, blocks) in by_day.into_iter().rev() {
        let sessions = crate::timeline::attributed_sessions(&blocks, Some(attribution));
        for session in sessions {
            entries.push(DaySessionEntry {
                day_key: day_key.clone(),
                session,
            });
        }
    }
    entries.sort_by_key(|e| std::cmp::Reverse(e.session.start));
    entries
}

fn linked_work_sessions(
    project_name: &str,
    tracked_id: Option<Uuid>,
    term_sets: &[HashSet<String>],
    context: &Context,
) -> Vec<ProjectWorkSession> {
    let project_key = normalized(project_name);
    let mut result = Vec::new();
    for entry in &context.day_sessions {
        let session = &entry.session;
        let assignment = context
            .attribution
            .explicit_assignment(session.start, session.end);
        let is_assigned =
            tracked_id.is_some() && assignment.and_then(|a| a.project_id) == tracked_id;
        let matched_by_share = session
            .project_shares
            .iter()
            .any(|s| normalized(&s.project) == project_key && (s.seconds >= 60.0 || is_assigned));
        let matched_by_title = tracked_id.is_none()
            && assignment.is_none()
            && session.project_shares.is_empty()
            && session.notable_titles.iter().any(|t| matches(term_sets, t));
        if !(is_assigned || matched_by_share || matched_by_title) {
            continue;
        }
        if !is_assigned && session.active_seconds < 60.0 {
            continue;
        }
        let title = if session.title_names_project
            && let Some((_, task)) = session.title.split_once(" · ")
        {
            task.to_string()
        } else if !session.title.is_empty() {
            session.title.clone()
        } else {
            crate::timeline::app_summary(&session.apps)
        };
        result.push(ProjectWorkSession {
            id: format!("{}:{}", entry.day_key, session.id),
            day_key: entry.day_key.clone(),
            start: session.start,
            end: session.end,
            duration: session.active_seconds,
            title: crate::text::redact(&title),
            apps: session.apps.iter().take(4).cloned().collect(),
            is_assigned,
        });
        if result.len() == MAXIMUM_WORK_SESSIONS {
            break;
        }
    }
    result
}

fn linked_agent_work(
    project_name: &str,
    tracked_id: Option<Uuid>,
    term_sets: &[HashSet<String>],
    context: &Context,
) -> Vec<ProjectAgentWork> {
    let project_key = normalized(project_name);
    let mut order: Vec<String> = Vec::new();
    let mut grouped: HashMap<String, Vec<&CodingAgentBurst>> = HashMap::new();
    for burst in context
        .attribution
        .bursts
        .iter()
        .filter(|b| b.end > context.recent_work_start && b.start < context.now)
    {
        if let Some(assignment) = context
            .attribution
            .explicit_assignment(burst.start, burst.end)
        {
            if tracked_id.is_none() || assignment.project_id != tracked_id {
                continue;
            }
        } else {
            let canonical = context.attribution.canonical_project(burst);
            let matches_canonical = canonical
                .as_deref()
                .is_some_and(|c| normalized(c) == project_key);
            let matches_repo = burst
                .pull_request_references()
                .iter()
                .any(|pr| matches(term_sets, &pr.repository));
            let matches_raw = burst
                .work_project()
                .as_deref()
                .is_some_and(|p| matches(term_sets, p));
            if tracked_id.is_some() {
                if !matches_canonical
                    && !(canonical == burst.work_project() && (matches_repo || matches_raw))
                {
                    continue;
                }
            } else if !matches_canonical && !matches_repo && !matches_raw {
                continue;
            }
        }
        let day_key = crate::time::local_day(burst.start)
            .format("%Y-%m-%d")
            .to_string();
        let key = format!("{day_key}:{}:{}", burst.agent.raw_value(), burst.session_id);
        if !grouped.contains_key(&key) {
            order.push(key.clone());
        }
        grouped.entry(key).or_default().push(burst);
    }
    let mut refs = Vec::new();
    for key in order {
        let Some(bursts) = grouped.get(&key) else {
            continue;
        };
        let Some(first) = bursts.first().copied() else {
            continue;
        };
        let latest = bursts.last().copied().unwrap_or(first);
        let day_key = crate::time::local_day(first.start)
            .format("%Y-%m-%d")
            .to_string();
        let outcomes = Outcomes::of(bursts.iter().copied());
        let mut prompts = Vec::new();
        for burst in bursts {
            for prompt in &burst.prompts {
                if prompts.len() >= 3 {
                    break;
                }
                let cleaned = crate::text::redact(prompt).trim().to_string();
                if cleaned.is_empty() || prompts.contains(&cleaned) {
                    continue;
                }
                prompts.push(excerpt(&cleaned, term_sets, 180));
            }
        }
        let final_reply = bursts
            .iter()
            .rev()
            .find_map(|b| b.final_reply.as_deref())
            .map(|raw| {
                crate::text::redact(raw)
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(240)
                    .collect::<String>()
            })
            .filter(|s| !s.is_empty());
        let branch = bursts
            .iter()
            .rev()
            .find_map(|b| b.branch.as_deref().filter(|s| !s.is_empty()))
            .map(str::to_string);
        let changed_file_count = bursts
            .iter()
            .map(|b| b.changed_file_count)
            .max()
            .unwrap_or(0);
        let active_seconds = bursts.iter().map(|b| b.active_duration).sum();
        let date = bursts.iter().map(|b| b.end).max().unwrap_or(first.end);
        refs.push(ProjectAgentWork {
            id: key,
            day_key,
            date,
            agent: first.agent.display_name().to_string(),
            project: first
                .work_project()
                .unwrap_or_else(|| first.project.clone()),
            branch,
            title: crate::text::redact(&latest.work_title()),
            prompts,
            final_reply,
            changed_file_count,
            opened_pull_requests: outcomes
                .opened_pull_requests
                .iter()
                .map(|pr| crate::text::redact(pr))
                .collect(),
            merged_pull_requests: outcomes.merged_pull_requests,
            commits: outcomes.commits,
            active_seconds,
        });
    }
    refs.sort_by_key(|r| std::cmp::Reverse(r.date));
    refs.truncate(MAXIMUM_AGENT_WORK);
    refs
}

fn strip_screen_tokens(text: &str) -> String {
    cleaned_line(&SCREEN_TOKEN.replace_all(text, ""))
}

fn parse_time_range(range: &str, day: NaiveDate) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let numbers: Vec<u32> = range
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<u32>().ok())
        .collect();
    if numbers.len() != 4
        || numbers[0] >= 24
        || numbers[2] >= 24
        || numbers[1] >= 60
        || numbers[3] >= 60
    {
        return None;
    }
    let (day_start, day_end) = crate::time::local_day_bounds(day);
    let start = day_start
        + chrono::Duration::hours(i64::from(numbers[0]))
        + chrono::Duration::minutes(i64::from(numbers[1]));
    let raw_end = day_start
        + chrono::Duration::hours(i64::from(numbers[2]))
        + chrono::Duration::minutes(i64::from(numbers[3]));
    let end = if raw_end > start { raw_end } else { day_end };
    (end > start).then_some((start, end))
}

fn build_digest_block_text(title: Option<&str>, summary: &str, next_step: Option<&str>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(title) = title.filter(|t| !t.is_empty()) {
        parts.push(title.to_string());
    }
    if !summary.is_empty() && Some(summary) != title {
        parts.push(summary.to_string());
    }
    if let Some(next) = next_step.filter(|n| !n.is_empty()) {
        parts.push(format!("Next: {next}"));
    }
    parts.join(" — ").chars().take(260).collect()
}

fn linked_digest_entries(
    tracked_id: Option<Uuid>,
    term_sets: &[HashSet<String>],
    rules: &[MatchRule],
    context: &Context,
) -> Vec<ProjectDigestEntry> {
    let assignments: Vec<&WorkAssignment> = tracked_id
        .map(|id| context.curation.assignments_for(id))
        .unwrap_or_default();
    let matches_text = |text: &str| -> bool {
        if matches(term_sets, text) {
            return true;
        }
        let folded = crate::ids::fold(text);
        rules.iter().any(|r| {
            let needle = crate::ids::fold(&r.value);
            !needle.is_empty() && folded.contains(needle.as_str())
        })
    };
    let overlaps_assignment = |range: Option<&str>, day_key: &str, day: NaiveDate| -> bool {
        let Some(range) = range else {
            return false;
        };
        if assignments.is_empty() {
            return false;
        }
        let Some((start, end)) = parse_time_range(range, day) else {
            return false;
        };
        assignments
            .iter()
            .any(|a| a.day_key == day_key && a.end > start && a.start < end)
    };
    let mut result = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    fn push_entry(
        result: &mut Vec<ProjectDigestEntry>,
        seen: &mut HashSet<String>,
        entry: ProjectDigestEntry,
    ) {
        if result.len() >= MAXIMUM_DIGEST_ENTRIES {
            return;
        }
        let key = format!(
            "{}|{:?}|{}",
            entry.day_key,
            entry.kind,
            normalized(&entry.text)
        );
        if seen.insert(key) {
            result.push(entry);
        }
    }
    for parsed in &context.digests {
        for (index, task) in parsed.digest.tasks.iter().enumerate() {
            let raw_title = (!task.title.is_empty()).then(|| strip_screen_tokens(&task.title));
            let raw_summary = strip_screen_tokens(&task.summary);
            let raw_next = task.next_step.as_deref().map(strip_screen_tokens);
            let combined = format!(
                "{} {} {}",
                raw_title.as_deref().unwrap_or(""),
                raw_summary,
                raw_next.as_deref().unwrap_or("")
            );
            if !matches_text(&combined)
                && !overlaps_assignment(task.time_range.as_deref(), &parsed.day_key, parsed.day)
            {
                continue;
            }
            let text =
                build_digest_block_text(raw_title.as_deref(), &raw_summary, raw_next.as_deref());
            if text.is_empty() {
                continue;
            }
            let status = match task.status {
                TaskStatus::Completed => Some("completed".to_string()),
                TaskStatus::InProgress => Some("in_progress".to_string()),
                TaskStatus::Blocked => Some("blocked".to_string()),
                TaskStatus::Unknown => None,
            };
            push_entry(
                &mut result,
                &mut seen,
                ProjectDigestEntry {
                    id: format!("{}:focus:{index}", parsed.day_key),
                    day_key: parsed.day_key.clone(),
                    date: parsed.date,
                    kind: ProjectDigestKind::FocusBlock,
                    title: raw_title.map(|t| crate::text::redact(&t)),
                    text: crate::text::redact(&text),
                    status,
                    time_range: task.time_range.clone(),
                },
            );
        }
        for (index, decision) in parsed.digest.decisions.iter().enumerate() {
            let cleaned = strip_screen_tokens(decision);
            if !cleaned.is_empty() && matches_text(&cleaned) {
                push_entry(
                    &mut result,
                    &mut seen,
                    ProjectDigestEntry {
                        id: format!("{}:decision:{index}", parsed.day_key),
                        day_key: parsed.day_key.clone(),
                        date: parsed.date,
                        kind: ProjectDigestKind::Decision,
                        title: None,
                        text: crate::text::redact(&cleaned),
                        status: None,
                        time_range: None,
                    },
                );
            }
        }
        for (index, blocker) in parsed.digest.blockers.iter().enumerate() {
            let cleaned = strip_screen_tokens(blocker);
            if !cleaned.is_empty() && matches_text(&cleaned) {
                push_entry(
                    &mut result,
                    &mut seen,
                    ProjectDigestEntry {
                        id: format!("{}:blocker:{index}", parsed.day_key),
                        day_key: parsed.day_key.clone(),
                        date: parsed.date,
                        kind: ProjectDigestKind::Blocker,
                        title: None,
                        text: crate::text::redact(&cleaned),
                        status: Some("blocked".to_string()),
                        time_range: None,
                    },
                );
            }
        }
        for (index, task) in parsed.digest.follow_up_tasks.iter().enumerate() {
            let raw_title = (!task.title.is_empty()).then(|| strip_screen_tokens(&task.title));
            let raw_summary = strip_screen_tokens(&task.summary);
            let combined = format!("{} {}", raw_title.as_deref().unwrap_or(""), raw_summary);
            if !matches_text(&combined)
                && !overlaps_assignment(task.time_range.as_deref(), &parsed.day_key, parsed.day)
            {
                continue;
            }
            let text = build_digest_block_text(raw_title.as_deref(), &raw_summary, None);
            if text.is_empty() {
                continue;
            }
            push_entry(
                &mut result,
                &mut seen,
                ProjectDigestEntry {
                    id: format!("{}:followup:{index}", parsed.day_key),
                    day_key: parsed.day_key.clone(),
                    date: parsed.date,
                    kind: ProjectDigestKind::FollowUp,
                    title: raw_title.map(|t| crate::text::redact(&t)),
                    text: crate::text::redact(&text),
                    status: None,
                    time_range: task.time_range.clone(),
                },
            );
        }
        for (index, line) in parsed.digest.at_a_glance_markdown.lines().enumerate() {
            let cleaned = strip_screen_tokens(line);
            if cleaned.chars().count() >= 12 && matches_text(&cleaned) {
                push_entry(
                    &mut result,
                    &mut seen,
                    ProjectDigestEntry {
                        id: format!("{}:highlight:{index}", parsed.day_key),
                        day_key: parsed.day_key.clone(),
                        date: parsed.date,
                        kind: ProjectDigestKind::Highlight,
                        title: None,
                        text: crate::text::redact(&excerpt(&cleaned, term_sets, 220)),
                        status: None,
                        time_range: None,
                    },
                );
            }
        }
        if result.len() >= MAXIMUM_DIGEST_ENTRIES {
            break;
        }
    }
    result
}

fn linked_screen_moments(
    tracked_id: Option<Uuid>,
    term_sets: &[HashSet<String>],
    rules: &[MatchRule],
    context: &Context,
) -> Vec<ProjectScreenMoment> {
    let mut by_id: HashMap<i64, ProjectScreenMoment> = HashMap::new();
    let matches_rule = |app: &str, title: &str| -> bool {
        let app_norm = app.trim().to_lowercase();
        let folded = crate::ids::fold(title);
        rules.iter().any(|rule| {
            if rule.kind != MatchRuleKind::WindowTitle {
                return false;
            }
            if let Some(rule_app) = rule.app.as_deref().map(|a| a.trim().to_lowercase())
                && !rule_app.is_empty()
                && rule_app != app_norm
            {
                return false;
            }
            let needle = crate::ids::fold(&rule.value);
            !needle.is_empty() && folded.contains(needle.as_str())
        })
    };
    for moment in context
        .saved_moments
        .iter()
        .filter(|m| m.ts >= context.recent_work_start && m.ts <= context.now)
    {
        if let Some(assignment) = context
            .attribution
            .explicit_assignment(moment.ts, moment.ts + chrono::Duration::seconds(1))
        {
            if tracked_id.is_none() || assignment.project_id != tracked_id {
                continue;
            }
        } else {
            let note = moment.saved_note.as_deref().unwrap_or("");
            let combined = format!("{note} {}", moment.window_title);
            if !matches(term_sets, &combined) && !matches_rule(&moment.app, &moment.window_title) {
                continue;
            }
        }
        let note = moment
            .saved_note
            .as_deref()
            .map(|n| crate::text::redact(n).trim().to_string())
            .unwrap_or_default();
        let title = crate::timeline::strip_browser_chrome(&moment.window_title);
        let excerpt_text = if note.is_empty() {
            crate::text::redact(if title.is_empty() {
                &moment.app
            } else {
                &title
            })
        } else {
            note
        };
        by_id.insert(
            moment.id,
            ProjectScreenMoment {
                id: moment.id,
                day_key: crate::time::local_day(moment.ts)
                    .format("%Y-%m-%d")
                    .to_string(),
                timestamp: moment.ts,
                app: moment.app.clone(),
                window_title: crate::text::redact(&title),
                excerpt: excerpt_text.chars().take(200).collect(),
                is_saved: true,
            },
        );
    }
    if let Some(tracked_id) = tracked_id
        && let Some(excerpts) = context.screen_excerpts.get(&tracked_id)
    {
        for item in excerpts
            .iter()
            .filter(|m| m.timestamp >= context.recent_work_start && m.timestamp <= context.now)
        {
            if let Some(assignment) = context.attribution.explicit_assignment(
                item.timestamp,
                item.timestamp + chrono::Duration::seconds(1),
            ) && assignment.project_id != Some(tracked_id)
            {
                continue;
            }
            by_id.entry(item.id).or_insert_with(|| item.clone());
        }
    }
    let mut items: Vec<ProjectScreenMoment> = by_id.into_values().collect();
    items.sort_by(|a, b| {
        b.is_saved
            .cmp(&a.is_saved)
            .then_with(|| b.timestamp.cmp(&a.timestamp))
    });
    items.truncate(MAXIMUM_SCREEN_MOMENTS);
    items
}

fn suggested_work_projects(
    bursts: &[CodingAgentBurst],
    attribution: &Attribution,
    hidden: &HashSet<String>,
    covered_keys: &HashSet<String>,
    covered_terms: &[HashSet<String>],
    since: DateTime<Utc>,
) -> Vec<String> {
    let mut seconds_by_key: HashMap<String, f64> = HashMap::new();
    let mut sessions_by_key: HashMap<String, HashSet<String>> = HashMap::new();
    let mut display_name: HashMap<String, String> = HashMap::new();
    for burst in bursts.iter().filter(|b| b.end > since) {
        let Some(raw) = burst.work_project() else {
            continue;
        };
        let canonical = attribution.canonical_project(burst).unwrap_or(raw);
        if attribution.tracked_project_id(&canonical).is_some() {
            continue;
        }
        let key = normalized(&canonical);
        if key.is_empty() || hidden.contains(&key) || covered_keys.contains(&key) {
            continue;
        }
        let terms = significant_terms(&canonical);
        if !terms.is_empty()
            && covered_terms
                .iter()
                .any(|t| !t.is_empty() && (t == &terms || t.is_subset(&terms)))
        {
            continue;
        }
        *seconds_by_key.entry(key.clone()).or_default() += burst.active_duration;
        sessions_by_key
            .entry(key.clone())
            .or_default()
            .insert(format!("{}:{}", burst.agent.raw_value(), burst.session_id));
        display_name.entry(key).or_insert(canonical);
    }
    let mut keys: Vec<String> = seconds_by_key
        .keys()
        .filter(|k| {
            seconds_by_key.get(*k).copied().unwrap_or(0.0) >= MINIMUM_SUGGESTED_WORK_SECONDS
                || sessions_by_key.get(*k).map_or(0, HashSet::len)
                    >= MINIMUM_SUGGESTED_WORK_SESSIONS
        })
        .cloned()
        .collect();
    keys.sort_by(|a, b| {
        seconds_by_key
            .get(b)
            .copied()
            .unwrap_or(0.0)
            .partial_cmp(&seconds_by_key.get(a).copied().unwrap_or(0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| display_name.get(a).cmp(&display_name.get(b)))
    });
    keys.truncate(MAXIMUM_SUGGESTED_WORK_PROJECTS);
    keys.into_iter()
        .filter_map(|k| display_name.remove(&k))
        .collect()
}

pub fn build_people_and_projects(
    library: &Library,
) -> Result<(Vec<PersonProfile>, Vec<ProjectProfile>)> {
    build_people_and_projects_with_options(library, library.list_own_meetings()?, true)
}

pub fn build_people_and_projects_from(
    library: &Library,
    meetings: Vec<Meeting>,
) -> Result<(Vec<PersonProfile>, Vec<ProjectProfile>)> {
    build_people_and_projects_with_options(library, meetings, true)
}

pub fn build_people_and_projects_with_options(
    library: &Library,
    meetings: Vec<Meeting>,
    include_screen_text: bool,
) -> Result<(Vec<PersonProfile>, Vec<ProjectProfile>)> {
    let projections: Vec<OutcomeProjection> = meetings
        .iter()
        .filter_map(|m| library.outcome_projection(m).ok().flatten())
        .collect();
    let applied: HashMap<Uuid, AppliedNames> = library.applied_names(&meetings);
    let self_names = library.self_names();
    let curation = library.people_curation().unwrap_or_default();
    let now = Utc::now();
    let today = Local::now().date_naive();
    let mut people = people_mod::build_people(&PeopleInput {
        meetings: &meetings,
        projections: &projections,
        applied: &applied,
        self_names: &self_names,
        curation: &curation,
        today,
    });

    let summaries: HashMap<Uuid, String> = meetings
        .iter()
        .filter_map(|m| library.summary(m).ok().flatten().map(|s| (m.id, s)))
        .collect();
    let transcripts: HashMap<Uuid, Transcript> = meetings
        .iter()
        .filter_map(|m| library.transcript(m).ok().flatten().map(|t| (m.id, t)))
        .collect();
    let window_start =
        crate::time::local_day_bounds(today - chrono::Duration::days(REVIEW_DAYS - 1)).0;
    let recent_work_start =
        crate::time::local_day_bounds(today - chrono::Duration::days(RECENT_WORK_DAYS - 1)).0;
    let activity = library
        .activity_blocks(recent_work_start, now)
        .unwrap_or_default();
    let agent_bursts = library
        .coding_agent_bursts(recent_work_start, now)
        .unwrap_or_default();
    let project_curation = library.project_curation().unwrap_or_default();
    let attribution = Attribution::with_curation(&agent_bursts, &project_curation);
    let day_sessions = build_day_sessions(&activity, &attribution, recent_work_start, now);
    let digests = load_recent_digests(library, today);
    let saved_moments: Vec<ScreenMoment> = library
        .screen_moments(recent_work_start, now)
        .unwrap_or_default()
        .into_iter()
        .filter(|m| m.is_saved)
        .collect();
    let screen_excerpts = if include_screen_text {
        load_screen_excerpts(library, &project_curation, recent_work_start, now)
    } else {
        HashMap::new()
    };
    let mut outcome_texts: HashMap<Uuid, Vec<String>> = HashMap::new();
    for projection in &projections {
        let mut texts: Vec<String> = projection
            .action_references()
            .into_iter()
            .map(|r| r.text)
            .collect();
        texts.extend(
            projection
                .outcomes
                .decision_records
                .iter()
                .map(|d| d.text.clone()),
        );
        outcome_texts
            .entry(projection.meeting.id)
            .or_default()
            .extend(texts);
    }
    let texts: Vec<MeetingText> = meetings
        .iter()
        .map(|meeting| {
            let summary = summaries.get(&meeting.id).cloned().unwrap_or_default();
            let outcomes = outcome_texts.remove(&meeting.id).unwrap_or_default();
            let mut title_words = words(&meeting.display_title());
            title_words.extend(words(meeting.calendar_title.as_deref().unwrap_or("")));
            let mut all_words = title_words.clone();
            all_words.extend(words(&summary));
            for text in &outcomes {
                all_words.extend(words(text));
            }
            let transcript: Vec<(f64, String)> = transcripts
                .get(&meeting.id)
                .map(|t| {
                    t.segments
                        .iter()
                        .map(|s| (s.start, Transcript::display_text(&s.text)))
                        .filter(|(_, text)| !text.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let transcript_words = transcript.iter().flat_map(|(_, t)| words(t)).collect();
            MeetingText {
                meeting,
                title_words,
                words: all_words,
                summary_lines: summary.lines().map(str::to_string).collect(),
                outcome_texts: outcomes,
                transcript,
                transcript_words,
            }
        })
        .collect();
    let threads: Vec<ActionThread> = cluster_threads(
        projections
            .iter()
            .flat_map(|p| p.action_references())
            .collect(),
    )
    .into_iter()
    .filter(|t| t.status() != ActionStatus::Done)
    .collect();
    let context = Context {
        texts,
        threads,
        projections: &projections,
        activity: &activity,
        attributed: Default::default(),
        curation: &project_curation,
        attribution: &attribution,
        day_sessions,
        digests,
        saved_moments,
        screen_excerpts,
        people: &people,
        window_start,
        recent_work_start,
        now,
        today,
    };

    let saved_summaries = library.project_summaries().unwrap_or_default();
    let review_projects: Vec<crate::dream::MemoryProject> =
        crate::evidence::read_work_memory(library.paths().root())
            .and_then(|bytes| serde_json::from_slice::<crate::dream::DreamMemory>(&bytes).ok())
            .map(|memory| memory.active_projects)
            .unwrap_or_default();
    let note_of = |project: &crate::dream::MemoryProject| ReviewNote {
        name: project.name.clone(),
        status: project.status.clone(),
        last_active_day: project.last_active_day.clone(),
    };
    let mut attached_review_names: HashSet<&str> = HashSet::new();
    let mut projects: Vec<ProjectProfile> = Vec::new();
    let mut tracked_terms: Vec<HashSet<String>> = Vec::new();
    for project in &project_curation.tracked {
        let names: Vec<String> = std::iter::once(project.name.clone())
            .chain(project.other_names.clone())
            .collect();
        let term_sets: Vec<HashSet<String>> = names.iter().map(|n| significant_terms(n)).collect();
        tracked_terms.extend(term_sets.iter().cloned());
        let notes: Vec<ReviewNote> = review_projects
            .iter()
            .filter(|review| matches(&term_sets, &review.name))
            .inspect(|review| {
                attached_review_names.insert(review.name.as_str());
            })
            .map(note_of)
            .collect();
        projects.push(profile(
            format!("tracked:{}", crate::ids::uuid_upper(&project.id)),
            project.name.clone(),
            ProjectKind::Tracked,
            project.other_names.clone(),
            term_sets,
            notes,
            project_curation.rules_for(project.id),
            &context,
        ));
    }

    let mut excluded: HashSet<String> = HashSet::new();
    for person in context.people {
        for name in std::iter::once(&person.name).chain(&person.other_names) {
            excluded.extend(words(name));
        }
    }
    for name in &self_names {
        excluded.extend(words(name));
    }
    for block in &activity {
        excluded.extend(words(&block.app));
    }
    for meeting in &meetings {
        excluded.extend(words(&meeting.app_name));
    }
    excluded.extend(
        project_curation
            .hidden_names
            .iter()
            .filter(|n| !n.contains(' '))
            .cloned(),
    );
    for terms in tracked_terms.iter().filter(|t| t.len() == 1) {
        excluded.extend(terms.iter().cloned());
    }
    let meeting_refs: Vec<&Meeting> = meetings.iter().collect();
    let projection_map: HashMap<Uuid, &OutcomeProjection> =
        projections.iter().map(|p| (p.meeting.id, p)).collect();
    let hidden: HashSet<String> = project_curation
        .hidden_names
        .iter()
        .map(|n| normalized(n))
        .collect();
    let review_suggestions: Vec<&crate::dream::MemoryProject> = review_projects
        .iter()
        .filter(|project| {
            !attached_review_names.contains(project.name.as_str())
                && !hidden.contains(&normalized(&project.name))
        })
        .collect();
    let review_terms: Vec<HashSet<String>> = review_suggestions
        .iter()
        .map(|project| significant_terms(&project.name))
        .collect();
    let mut topic_profiles: Vec<ProjectProfile> = Vec::new();
    for topic in detect_topics(&meeting_refs, &summaries, &projection_map, &excluded) {
        let key = normalized(&topic.name);
        if hidden.contains(&key)
            || tracked_terms.iter().any(|t| t.contains(&key))
            || review_terms.iter().any(|t| t.contains(&key))
        {
            continue;
        }
        topic_profiles.push(profile(
            format!("topic:{key}"),
            topic.name.clone(),
            ProjectKind::Suggested,
            Vec::new(),
            vec![HashSet::from([key])],
            Vec::new(),
            Vec::new(),
            &context,
        ));
    }
    topic_profiles.sort_by(|a, b| {
        b.meetings
            .len()
            .cmp(&a.meetings.len())
            .then(b.last_active.cmp(&a.last_active))
    });
    projects.extend(topic_profiles);
    for project in review_suggestions {
        projects.push(profile(
            format!("review:{}", normalized(&project.name)),
            project.name.clone(),
            ProjectKind::SuggestedReview,
            Vec::new(),
            vec![significant_terms(&project.name)],
            vec![note_of(project)],
            Vec::new(),
            &context,
        ));
    }
    let covered_keys: HashSet<String> = projects
        .iter()
        .flat_map(|p| std::iter::once(&p.name).chain(&p.other_names))
        .map(|n| normalized(n))
        .collect();
    let mut covered_terms = tracked_terms;
    covered_terms.extend(review_terms);
    for project in &projects {
        covered_terms.push(significant_terms(&project.name));
    }
    for candidate in suggested_work_projects(
        &attribution.bursts,
        &attribution,
        &hidden,
        &covered_keys,
        &covered_terms,
        recent_work_start,
    ) {
        projects.push(profile(
            format!("work:{}", normalized(&candidate)),
            candidate.clone(),
            ProjectKind::SuggestedWork,
            Vec::new(),
            vec![significant_terms(&candidate)],
            Vec::new(),
            Vec::new(),
            &context,
        ));
    }
    let live: HashSet<String> = meetings
        .iter()
        .map(|m| crate::ids::uuid_upper(&m.id))
        .collect();
    for project in &mut projects {
        project.summary = saved_summaries
            .iter()
            .find(|s| {
                s.project_id == project.id
                    && s.meeting_ids
                        .iter()
                        .all(|id| live.contains(&id.to_uppercase()))
            })
            .cloned();
    }

    let lines: HashMap<Uuid, Vec<people_mod::SummaryLine>> = summaries
        .iter()
        .map(|(id, summary)| (*id, people_mod::summary_lines(summary)))
        .collect();
    for person in &mut people {
        if let Some(notes) = people_mod::recent_notes(person, &lines, &applied) {
            person.notes_meeting = Some(notes.meeting);
            person.notes_is_latest_meeting = notes.is_latest_meeting;
            person.recent_notes = notes.points;
        }
        let mut texts: Vec<String> = Vec::new();
        for occasion in people_mod::occasions(&person.meetings)
            .iter()
            .take(PERSON_PROJECT_MEETINGS)
        {
            for recording in occasion {
                for line in lines.get(&recording.id).into_iter().flatten() {
                    if people_mod::line_is_about(line, person, applied.get(&recording.id)) {
                        texts.push(line.text.clone());
                    }
                }
            }
        }
        texts.extend(person.their_actions.iter().map(|t| t.text.clone()));
        texts.extend(person.my_actions.iter().map(|t| t.text.clone()));
        texts.extend(person.decisions.iter().map(|(_, d)| d.text.clone()));
        let word_sets: Vec<HashSet<String>> = texts.iter().map(|t| words(t)).collect();
        let mut links: Vec<ProjectLink> = projects
            .iter()
            .filter_map(|project| {
                let term_sets: Vec<HashSet<String>> = std::iter::once(&project.name)
                    .chain(&project.other_names)
                    .map(|n| significant_terms(n))
                    .collect();
                let mentions = word_sets
                    .iter()
                    .filter(|w| matches_words(&term_sets, w))
                    .count();
                (mentions > 0).then(|| ProjectLink {
                    id: project.id.clone(),
                    name: project.name.clone(),
                    is_tracked: project.is_tracked(),
                    mentions,
                })
            })
            .collect();
        links.sort_by(|a, b| {
            b.is_tracked
                .cmp(&a.is_tracked)
                .then(b.mentions.cmp(&a.mentions))
                .then(a.name.cmp(&b.name))
        });
        links.truncate(MAXIMUM_PERSON_PROJECTS);
        person.projects = links.iter().map(|l| l.name.clone()).collect();
        person.project_links = links;
    }
    Ok((people, projects))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectSummarySave {
    Saved,
    Invalidated,
    Unavailable,
}

impl Library {
    pub fn projects(&self) -> Result<Vec<ProjectProfile>> {
        Ok(build_people_and_projects(self)?.1)
    }

    pub fn project_curation(&self) -> Result<ProjectCuration> {
        Ok(read_json(&self.paths().projects_dir().join("tracked.json"))?.unwrap_or_default())
    }

    pub fn save_project_curation(&self, curation: &ProjectCuration) -> Result<()> {
        let _lock = crate::evidence::StoreLock::acquire(self.paths().root())?;
        write_json(&self.paths().projects_dir().join("tracked.json"), curation)
    }

    pub fn update_project_curation(
        &self,
        mutate: impl FnOnce(&mut ProjectCuration) -> bool,
    ) -> Result<bool> {
        let _lock = crate::evidence::StoreLock::acquire(self.paths().root())?;
        let mut curation = self.project_curation()?;
        if !mutate(&mut curation) {
            return Ok(false);
        }
        write_json(&self.paths().projects_dir().join("tracked.json"), &curation)?;
        Ok(true)
    }

    pub fn project_summaries(&self) -> Result<Vec<ProjectSummary>> {
        let stored: Vec<ProjectSummary> =
            read_json(&self.paths().projects_dir().join("summaries.json"))?.unwrap_or_default();
        Ok(stored.into_iter().map(summary_from_disk).collect())
    }

    pub fn save_project_summary(&self, summary: ProjectSummary) -> Result<()> {
        let _lock = crate::evidence::StoreLock::acquire(self.paths().root())?;
        self.save_project_summary_locked(summary)
    }

    pub fn save_project_summary_if_unrevoked(
        &self,
        summary: ProjectSummary,
        started_revision: u64,
    ) -> Result<ProjectSummarySave> {
        let _lock = crate::evidence::StoreLock::acquire(self.paths().root())?;
        let Some(state) = crate::evidence::read_state(self.paths().root()) else {
            return Ok(ProjectSummarySave::Unavailable);
        };
        if summary_invalidated_since(&summary, &state, started_revision) {
            return Ok(ProjectSummarySave::Invalidated);
        }
        if let Some(tracked_id) = summary
            .project_id
            .strip_prefix("tracked:")
            .and_then(|raw| Uuid::parse_str(raw).ok())
            && self.project_curation()?.tracked_by_id(tracked_id).is_none()
        {
            return Ok(ProjectSummarySave::Invalidated);
        }
        self.save_project_summary_locked(summary)?;
        Ok(ProjectSummarySave::Saved)
    }

    fn save_project_summary_locked(&self, summary: ProjectSummary) -> Result<()> {
        let mut all = self.project_summaries()?;
        all.retain(|s| s.project_id != summary.project_id);
        all.push(summary);
        write_project_summaries(&self.paths().projects_dir().join("summaries.json"), all)
    }

    pub fn remove_project_summary(&self, project_id: &str) -> Result<()> {
        let _lock = crate::evidence::StoreLock::acquire(self.paths().root())?;
        let path = self.paths().projects_dir().join("summaries.json");
        let mut all = self.project_summaries()?;
        let before = all.len();
        all.retain(|s| s.project_id != project_id);
        if all.len() == before {
            return Ok(());
        }
        if all.is_empty() {
            return match std::fs::remove_file(&path) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
                _ => Ok(()),
            };
        }
        write_project_summaries(&path, all)
    }

    pub fn withdraw_project_summaries_citing_days(&self, day_keys: &HashSet<String>) -> Result<()> {
        let _lock = crate::evidence::StoreLock::acquire(self.paths().root())?;
        withdraw_summaries_citing_days(self.paths().root(), day_keys)
    }
}

fn summary_invalidated_since(
    summary: &ProjectSummary,
    state: &crate::evidence::EvidenceState,
    started_revision: u64,
) -> bool {
    if state.revision <= started_revision {
        return false;
    }
    let activity = state.invalidated_activity_days.as_ref();
    if summary.source_day_keys.iter().any(|day| {
        let day_rev = state.invalidated_days.get(day).copied().unwrap_or(0);
        let act_rev = activity.and_then(|m| m.get(day)).copied().unwrap_or(0);
        day_rev.max(act_rev) > started_revision
    }) {
        return true;
    }
    if let Some(meetings) = state.invalidated_meetings.as_ref()
        && summary
            .meeting_ids
            .iter()
            .any(|id| meetings.get(&id.to_uppercase()).copied().unwrap_or(0) > started_revision)
    {
        return true;
    }
    (summary
        .evidence_sources
        .contains(&ProjectSourceKind::Review)
        || (summary.meeting_ids.is_empty() && summary.source_day_keys.is_empty()))
        && state.memory_cleared_revision.unwrap_or(0) > started_revision
}

pub(crate) fn withdraw_summaries_citing_days(
    root: &std::path::Path,
    day_keys: &HashSet<String>,
) -> Result<()> {
    withdraw_summaries(root, &HashSet::new(), day_keys)
}

pub(crate) fn withdraw_summaries(
    root: &std::path::Path,
    meeting_ids: &HashSet<String>,
    day_keys: &HashSet<String>,
) -> Result<()> {
    if meeting_ids.is_empty() && day_keys.is_empty() {
        return Ok(());
    }
    let upper_meetings: HashSet<String> = meeting_ids.iter().map(|id| id.to_uppercase()).collect();
    let path = root.join("projects").join("summaries.json");
    let stored: Vec<ProjectSummary> = read_json(&path)?.unwrap_or_default();
    let mut all: Vec<ProjectSummary> = stored.into_iter().map(summary_from_disk).collect();
    let before = all.len();
    all.retain(|summary| {
        summary
            .meeting_ids
            .iter()
            .all(|id| !upper_meetings.contains(&id.to_uppercase()))
            && summary
                .source_day_keys
                .iter()
                .all(|key| !day_keys.contains(key))
    });
    if all.len() == before {
        return Ok(());
    }
    if all.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
            _ => Ok(()),
        };
    }
    write_project_summaries(&path, all)
}

fn load_recent_digests(library: &Library, today: NaiveDate) -> Vec<ParsedDayDigest> {
    let mut result = Vec::new();
    for offset in 0..RECENT_WORK_DAYS {
        let day = today - chrono::Duration::days(offset);
        let Ok(Some(digest)) = library.day_digest(day) else {
            continue;
        };
        if digest.markdown.trim().is_empty() {
            continue;
        }
        let date = crate::time::local_day_bounds(day).0;
        result.push(ParsedDayDigest {
            day_key: day.format("%Y-%m-%d").to_string(),
            day,
            date,
            digest,
        });
    }
    result
}

fn load_screen_excerpts(
    library: &Library,
    curation: &ProjectCuration,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> HashMap<Uuid, Vec<ProjectScreenMoment>> {
    let mut result: HashMap<Uuid, Vec<ProjectScreenMoment>> = HashMap::new();
    for project in &curation.tracked {
        let mut by_id: HashMap<i64, ProjectScreenMoment> = HashMap::new();
        for name in project.all_names() {
            let query = name.trim();
            if query.chars().count() < 3 {
                continue;
            }
            let Ok(hits) = library.search_ocr(
                query,
                crate::search::MatchMode::All,
                Some((start, end)),
                None,
                4,
            ) else {
                continue;
            };
            for hit in hits {
                if by_id.contains_key(&hit.moment.id) {
                    continue;
                }
                let cleaned = crate::text::redact(&hit.snippet.replace(['«', '»'], ""))
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                if cleaned.is_empty() {
                    continue;
                }
                let title = crate::timeline::strip_browser_chrome(&hit.moment.window_title);
                by_id.insert(
                    hit.moment.id,
                    ProjectScreenMoment {
                        id: hit.moment.id,
                        day_key: crate::time::local_day(hit.moment.ts)
                            .format("%Y-%m-%d")
                            .to_string(),
                        timestamp: hit.moment.ts,
                        app: hit.moment.app,
                        window_title: crate::text::redact(&title),
                        excerpt: cleaned.chars().take(200).collect(),
                        is_saved: false,
                    },
                );
                if by_id.len() >= 4 {
                    break;
                }
            }
            if by_id.len() >= 4 {
                break;
            }
        }
        let mut assignments: Vec<&WorkAssignment> = curation
            .assignments_for(project.id)
            .into_iter()
            .filter(|a| a.end > start && a.start < end)
            .collect();
        assignments.sort_by_key(|a| std::cmp::Reverse(a.start));
        for assignment in assignments.into_iter().take(4) {
            if by_id
                .values()
                .any(|m| m.timestamp >= assignment.start && m.timestamp <= assignment.end)
            {
                continue;
            }
            let Ok(moments) = library.screen_moments(assignment.start, assignment.end) else {
                continue;
            };
            let Some(moment) = moments
                .into_iter()
                .find(|m| m.text.as_deref().is_some_and(|t| t.trim().len() >= 16))
            else {
                continue;
            };
            let Some(text) = moment.text.as_deref() else {
                continue;
            };
            let cleaned = crate::text::redact(text)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if cleaned.len() < 16 {
                continue;
            }
            let title = crate::timeline::strip_browser_chrome(&moment.window_title);
            by_id.insert(
                moment.id,
                ProjectScreenMoment {
                    id: moment.id,
                    day_key: assignment.day_key.clone(),
                    timestamp: moment.ts,
                    app: moment.app,
                    window_title: crate::text::redact(&title),
                    excerpt: cleaned.chars().take(200).collect(),
                    is_saved: moment.is_saved,
                },
            );
        }
        if !by_id.is_empty() {
            let mut list: Vec<ProjectScreenMoment> = by_id.into_values().collect();
            list.sort_by_key(|m| std::cmp::Reverse(m.timestamp));
            result.insert(project.id, list);
        }
    }
    result
}

pub(crate) fn write_project_summaries(
    path: &std::path::Path,
    summaries: Vec<ProjectSummary>,
) -> Result<()> {
    let mut disk: Vec<ProjectSummary> = summaries.into_iter().filter_map(summary_to_disk).collect();
    disk.sort_by(|a, b| a.project_id.cmp(&b.project_id));
    write_json(path, &disk)
}

fn summary_from_disk(mut summary: ProjectSummary) -> ProjectSummary {
    if let Ok(id) = Uuid::parse_str(&summary.project_id) {
        summary.project_id = format!("tracked:{}", crate::ids::uuid_upper(&id));
    }
    for point in &mut summary.points {
        if let Some(date) = point
            .meeting_date
            .as_deref()
            .and_then(crate::time::parse_iso)
        {
            point.meeting_date = Some(crate::time::local_day(date).format("%Y-%m-%d").to_string());
        }
    }
    summary
}

fn summary_to_disk(mut summary: ProjectSummary) -> Option<ProjectSummary> {
    let id = summary
        .project_id
        .strip_prefix("tracked:")
        .unwrap_or(&summary.project_id);
    let Ok(id) = Uuid::parse_str(id) else {
        log::warn!(
            "not saving a project note for untracked project {}",
            summary.project_id
        );
        return None;
    };
    summary.project_id = crate::ids::uuid_upper(&id);
    for point in &mut summary.points {
        if let Some(raw) = point.meeting_date.take() {
            point.meeting_date = if crate::time::parse_iso(&raw).is_some() {
                Some(raw)
            } else {
                NaiveDate::parse_from_str(&raw, "%Y-%m-%d").ok().map(|day| {
                    crate::time::local_day_bounds(day)
                        .0
                        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
                })
            };
        }
    }
    Some(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_memory(library: &Library, names: &[&str]) {
        let projects: Vec<serde_json::Value> = names
            .iter()
            .map(|name| {
                serde_json::json!({
                    "name": name, "status": "Waiting on review", "lastActiveDay": "2026-10-19",
                    "evidence": [], "pinned": false,
                    "provenance": {"sources": [], "revision": 0, "includesUnattributedContext": false}
                })
            })
            .collect();
        let path = library.paths().root().join("memory/memory.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            serde_json::json!({
                "version": 2, "updatedAt": "2026-10-20T04:00:00Z", "activeProjects": projects,
                "workGoals": [], "recurringPatterns": []
            })
            .to_string(),
        )
        .unwrap();
    }

    #[test]
    fn a_project_lists_its_longest_windows_and_counts_them_all() {
        let now = Utc::now();
        let activity: Vec<ActivityBlock> = (0..8)
            .map(|index| ActivityBlock {
                id: index,
                app: "Editor".into(),
                title: format!("Atlas notes {index}"),
                start: now - chrono::Duration::minutes(10 * (index + 1)),
                end: now - chrono::Duration::minutes(10 * index),
            })
            .collect();
        let curation = ProjectCuration::default();
        let attribution = Attribution::new(&[]);
        let context = Context {
            texts: Vec::new(),
            threads: Vec::new(),
            projections: &[],
            activity: &activity,
            attributed: Default::default(),
            curation: &curation,
            attribution: &attribution,
            day_sessions: Vec::new(),
            digests: Vec::new(),
            saved_moments: Vec::new(),
            screen_excerpts: HashMap::new(),
            people: &[],
            window_start: now - chrono::Duration::days(REVIEW_DAYS),
            recent_work_start: now - chrono::Duration::days(RECENT_WORK_DAYS),
            now,
            today: crate::time::local_day(now),
        };
        let project = profile(
            "tracked:A".into(),
            "Atlas".into(),
            ProjectKind::Tracked,
            Vec::new(),
            vec![significant_terms("Atlas")],
            Vec::new(),
            Vec::new(),
            &context,
        );
        assert_eq!(project.windows.len(), MAXIMUM_WINDOWS);
        assert_eq!(project.window_count, 8, "every window counts");
        assert_eq!(project.week_seconds.round(), 80. * 60.);
    }

    #[test]
    fn the_overnight_review_feeds_tracked_projects_and_suggests_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        let library = crate::Library::open(crate::LibraryPaths::new(dir.path())).unwrap();
        library
            .save_project_curation(&ProjectCuration {
                tracked: vec![TrackedProject {
                    id: uuid::Uuid::new_v4(),
                    name: "Atlas launch".into(),
                    other_names: Vec::new(),
                    created_at: Utc::now(),
                }],
                hidden_names: vec![normalized("Hidden work")],
                ..Default::default()
            })
            .unwrap();
        write_memory(
            &library,
            &["Atlas launch", "Billing rewrite", "Hidden work"],
        );
        let projects = library.projects().unwrap();
        let tracked = projects.iter().find(|p| p.is_tracked()).unwrap();
        assert_eq!(tracked.review_notes.len(), 1);
        assert_eq!(tracked.review_notes[0].status, "Waiting on review");
        assert!(tracked.last_active.is_some());
        let suggested: Vec<&ProjectProfile> = projects
            .iter()
            .filter(|p| p.kind == ProjectKind::SuggestedReview)
            .collect();
        assert_eq!(suggested.len(), 1, "hidden names stay hidden");
        assert_eq!(suggested[0].name, "Billing rewrite");
        assert!(suggested[0].id.starts_with("review:"));

        std::fs::write(dir.path().join(crate::evidence::PENDING_FILE), "[]").unwrap();
        let projects = library.projects().unwrap();
        assert!(projects.iter().all(|p| p.review_notes.is_empty()));
    }

    #[test]
    fn project_summaries_are_stored_the_way_macos_reads_them() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(crate::LibraryPaths::new(dir.path())).unwrap();
        let id = Uuid::new_v4();
        let summary = ProjectSummary {
            project_id: format!("tracked:{}", crate::ids::uuid_upper(&id)),
            overview: "The order waits for the quote.".into(),
            points: vec![ProjectPoint {
                text: "Exports are slow.".into(),
                meeting_id: Some(crate::ids::uuid_upper(&Uuid::new_v4())),
                meeting_title: Some("Laptop refresh".into()),
                meeting_date: Some("2026-10-15".into()),
                source_kind: None,
                day_key: None,
                source_title: None,
            }],
            open_questions: Vec::new(),
            meeting_ids: Vec::new(),
            source_day_keys: Vec::new(),
            evidence_sources: vec![ProjectSourceKind::Meeting, ProjectSourceKind::Agent],
            evidence_fingerprint: "abc".into(),
            generated_at: crate::time::parse_iso("2026-10-18T09:00:00Z").unwrap(),
            engine_name: "Qwen3.5 4B".into(),
            location: "on this PC".into(),
        };
        library.save_project_summary(summary.clone()).unwrap();
        let mut untracked = summary.clone();
        untracked.project_id = "topic:northwind".into();
        library.save_project_summary(untracked).unwrap();

        let path = dir.path().join("projects").join("summaries.json");
        let raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let entries = raw.as_array().unwrap();
        assert_eq!(
            entries.len(),
            1,
            "untracked notes would break the macOS decoder"
        );
        assert_eq!(entries[0]["projectID"], crate::ids::uuid_upper(&id));
        assert_eq!(
            entries[0]["evidenceSources"],
            serde_json::json!(["meeting", "agent"])
        );
        let date = entries[0]["points"][0]["meetingDate"].as_str().unwrap();
        assert!(crate::time::parse_iso(date).is_some(), "{date}");

        let loaded = library.project_summaries().unwrap();
        assert_eq!(loaded, vec![summary]);
    }

    #[test]
    fn significant_terms_skip_generic_words() {
        let terms = significant_terms("Laptop refresh project");
        assert!(
            terms.contains("laptop") && terms.contains("refresh") && !terms.contains("project")
        );
        assert_eq!(significant_terms("QA"), HashSet::from(["qa".to_string()]));
        let sets = vec![significant_terms("Laptop refresh")];
        assert!(matches(&sets, "Price the laptop REFRESH configs"));
        assert!(!matches(&sets, "Price the laptops"));
    }

    #[test]
    fn excerpt_cuts_around_the_name() {
        let line = format!(
            "{} Northwind needs captions before launch {}",
            "word ".repeat(40),
            "tail ".repeat(40)
        );
        let cut = excerpt(&line, &[significant_terms("Northwind")], 60);
        assert!(cut.starts_with('…') && cut.ends_with('…'), "{cut}");
        assert!(cut.contains("Northwind"));
        assert!(cut.chars().count() <= 60);
    }

    #[test]
    fn one_edit_apart() {
        assert!(within_one_edit("milena", "milana"));
        assert!(within_one_edit("milena", "milen"));
        assert!(!within_one_edit("milena", "marko"));
    }

    #[test]
    fn projects_aggregate_timeline_digests_agent_work_moments_and_assignments() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(crate::LibraryPaths::new(dir.path())).unwrap();
        let now = Utc::now();
        let start = now - chrono::Duration::hours(2);
        let end = now - chrono::Duration::hours(1);
        let day_key = crate::time::local_day(now).format("%Y-%m-%d").to_string();
        let atlas_id = Uuid::new_v4();
        let mut curation = ProjectCuration::default();
        curation.tracked.push(TrackedProject {
            id: atlas_id,
            name: "Atlas".into(),
            other_names: Vec::new(),
            created_at: now,
        });
        curation.assign_work(&day_key, start, end, Some(atlas_id));
        curation.add_rule(MatchRuleKind::AgentProject, "atlas-backend", None, atlas_id);
        library.save_project_curation(&curation).unwrap();

        library
            .append_activity("Figma", "Wireframes v3", start, end)
            .unwrap();
        library
            .upsert_coding_agent_bursts(&[
                crate::coding_agents::CodingAgentBurst {
                    agent: crate::coding_agents::CodingAgentKind::ClaudeCode,
                    session_id: "s1".into(),
                    title: "Webhook retry fix".into(),
                    project: "atlas-backend".into(),
                    branch: Some("feat/retry".into()),
                    start,
                    end: start + chrono::Duration::minutes(30),
                    active_duration: 1800.0,
                    prompts: vec!["Add backoff".into()],
                    prompt_count: 1,
                    final_reply: Some("Added retry loop.".into()),
                    changed_files: vec!["retry.rs".into()],
                    changed_file_count: 1,
                    actions: vec![crate::coding_agents::CodingAgentAction::Commit {
                        message: "Add retry".into(),
                    }],
                    pull_requests: Vec::new(),
                    tool_call_count: 2,
                },
                crate::coding_agents::CodingAgentBurst {
                    agent: crate::coding_agents::CodingAgentKind::Codex,
                    session_id: "s2".into(),
                    title: "Standalone CLI".into(),
                    project: "standalone-cli".into(),
                    branch: Some("main".into()),
                    start: now - chrono::Duration::hours(5),
                    end: now - chrono::Duration::hours(4),
                    active_duration: 2400.0,
                    prompts: vec!["Add parser".into()],
                    prompt_count: 1,
                    final_reply: None,
                    changed_files: Vec::new(),
                    changed_file_count: 0,
                    actions: Vec::new(),
                    pull_requests: Vec::new(),
                    tool_call_count: 1,
                },
            ])
            .unwrap();
        let shot = library
            .record_screen_moment(&crate::timeline::NewScreenMoment {
                ts: start + chrono::Duration::minutes(5),
                app: "Figma".into(),
                window_title: "Wireframes v3".into(),
                trigger: "manual".into(),
                path: String::new(),
                text: "Atlas rollout metrics".into(),
                text_source: "ocr".into(),
                ..Default::default()
            })
            .unwrap();
        library
            .save_moment(shot, "Approved checkout layout")
            .unwrap();
        let journal = library.journal_path(crate::time::local_day(now));
        std::fs::create_dir_all(journal.parent().unwrap()).unwrap();
        std::fs::write(
            &journal,
            "## Day summary\n\n### At a glance\n- Wrapped up Atlas retries.\n\n### Decisions and next steps\n- Decision: Cap Atlas backoff at 30s.\n- Blocker: Waiting on Atlas staging keys.\n",
        )
        .unwrap();

        let projects = library.projects().unwrap();
        let atlas = projects
            .iter()
            .find(|p| p.tracked_id() == Some(atlas_id))
            .unwrap();
        assert!(atlas.week_seconds >= 3599.0);
        assert_eq!(atlas.work_sessions.len(), 1);
        assert!(atlas.work_sessions[0].is_assigned);
        assert_eq!(atlas.agent_work.len(), 1);
        assert_eq!(atlas.agent_work[0].commits, 1);
        assert!(!atlas.digest_entries.is_empty());
        assert!(!atlas.screen_moments.is_empty());
        assert!(atlas.screen_moments[0].is_saved);
        assert!(
            projects
                .iter()
                .any(|p| p.name == "standalone-cli" && p.kind == ProjectKind::SuggestedWork)
        );
    }

    #[test]
    fn one_build_shares_activity_and_burst_names_between_projects() {
        use crate::coding_agents::{CodingAgentBurst, CodingAgentKind, attribution::linking_work};
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(crate::LibraryPaths::new(dir.path())).unwrap();
        let start = crate::time::local_day_bounds(Local::now().date_naive()).0;
        let names = ["atlas", "borealis", "cobalt", "dynamo", "ember"];
        let blocks = 60;
        for index in 0..blocks {
            let at = start - chrono::Duration::minutes(40 * (index + 1));
            let title = if index % 3 == 0 { "Cobalt plan" } else { "" };
            let app = if index % 3 == 0 { "Firefox" } else { "claude" };
            library
                .append_activity(app, title, at, at + chrono::Duration::minutes(20))
                .unwrap();
        }
        let bursts: Vec<CodingAgentBurst> = (0..40)
            .map(|index| {
                let at = start - chrono::Duration::hours(index + 1);
                CodingAgentBurst {
                    agent: CodingAgentKind::ClaudeCode,
                    session_id: format!("session-{index}"),
                    title: format!("Synthetic task {index}"),
                    project: names[index as usize % names.len()].into(),
                    branch: None,
                    start: at,
                    end: at + chrono::Duration::minutes(30),
                    active_duration: 1800.0,
                    prompts: vec!["Synthetic request".into()],
                    prompt_count: 1,
                    final_reply: None,
                    changed_files: Vec::new(),
                    changed_file_count: 0,
                    actions: Vec::new(),
                    pull_requests: Vec::new(),
                    tool_call_count: 1,
                }
            })
            .collect();
        library.upsert_coding_agent_bursts(&bursts).unwrap();
        let build = |tracked: &[&str]| {
            library
                .save_project_curation(&ProjectCuration {
                    tracked: tracked
                        .iter()
                        .map(|name| TrackedProject {
                            id: Uuid::new_v4(),
                            name: (*name).into(),
                            other_names: Vec::new(),
                            created_at: start,
                        })
                        .collect(),
                    ..Default::default()
                })
                .unwrap();
            linking_work::take();
            let projects = library.projects().unwrap();
            (projects, linking_work::take())
        };

        let (_, one) = build(&["Atlas"]);
        let (projects, five) = build(&["Atlas", "Borealis", "Cobalt", "Dynamo", "Ember"]);
        assert_eq!(one, (2 * blocks as usize, names.len()));
        assert_eq!(five, one, "more projects ask for no more work");
        let tracked: Vec<&ProjectProfile> = projects.iter().filter(|p| p.is_tracked()).collect();
        assert_eq!(tracked.len(), 5);
        let attribution = Attribution::with_curation(&bursts, &library.project_curation().unwrap());
        let activity = library
            .activity_blocks(start - chrono::Duration::days(2), start)
            .unwrap();
        for project in tracked {
            let expected: f64 = activity
                .iter()
                .flat_map(|block| attribution.shares(block))
                .filter(|share| share.project == project.name)
                .map(|share| share.seconds)
                .sum();
            assert!(expected > 0.0);
            assert!((project.week_seconds - expected).abs() < 0.001);
        }
    }

    #[test]
    fn withdraw_summaries_citing_days_removes_only_affected_summaries() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(crate::LibraryPaths::new(dir.path())).unwrap();
        let first_id = Uuid::new_v4();
        let second_id = Uuid::new_v4();
        let make = |id: Uuid, days: Vec<String>| ProjectSummary {
            project_id: format!("tracked:{}", crate::ids::uuid_upper(&id)),
            overview: "Status".into(),
            points: Vec::new(),
            open_questions: Vec::new(),
            meeting_ids: Vec::new(),
            source_day_keys: days,
            evidence_sources: Vec::new(),
            evidence_fingerprint: "fp".into(),
            generated_at: Utc::now(),
            engine_name: "Test".into(),
            location: "on this PC".into(),
        };
        library
            .save_project_summary(make(first_id, vec!["2026-10-15".into()]))
            .unwrap();
        library
            .save_project_summary(make(second_id, vec!["2026-10-16".into()]))
            .unwrap();

        let days = HashSet::from(["2026-10-15".to_string()]);
        withdraw_summaries_citing_days(dir.path(), &days).unwrap();

        let remaining = library.project_summaries().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(
            remaining[0].project_id,
            format!("tracked:{}", crate::ids::uuid_upper(&second_id))
        );
    }

    #[test]
    fn update_project_curation_serializes_concurrent_edits_without_clobbering() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        let library = Library::open(crate::LibraryPaths::new(&root)).unwrap();
        let atlas = Uuid::new_v4();
        let beta = Uuid::new_v4();
        let curation = ProjectCuration {
            version: 1,
            tracked: vec![
                TrackedProject {
                    id: atlas,
                    name: "Atlas".into(),
                    other_names: Vec::new(),
                    created_at: Utc::now(),
                },
                TrackedProject {
                    id: beta,
                    name: "Beta".into(),
                    other_names: Vec::new(),
                    created_at: Utc::now(),
                },
            ],
            hidden_names: Vec::new(),
            assignments: Vec::new(),
            rules: Vec::new(),
        };
        library.save_project_curation(&curation).unwrap();

        let base = crate::time::parse_iso("2026-05-27T09:00:00Z").unwrap();
        let lib_a = library.clone();
        let lib_b = library.clone();
        let handle_a = std::thread::spawn(move || {
            lib_a
                .update_project_curation(|c| {
                    c.assign_work(
                        "2026-05-27",
                        base,
                        base + chrono::Duration::minutes(30),
                        Some(atlas),
                    )
                })
                .unwrap()
        });
        let handle_b = std::thread::spawn(move || {
            lib_b
                .update_project_curation(|c| {
                    c.assign_work(
                        "2026-05-27",
                        base + chrono::Duration::minutes(30),
                        base + chrono::Duration::minutes(60),
                        Some(beta),
                    )
                })
                .unwrap()
        });
        assert!(handle_a.join().unwrap());
        assert!(handle_b.join().unwrap());

        let final_curation = library.project_curation().unwrap();
        assert_eq!(final_curation.assignments.len(), 2);
        assert!(
            final_curation
                .assignments
                .iter()
                .any(|a| a.project_id == Some(atlas))
        );
        assert!(
            final_curation
                .assignments
                .iter()
                .any(|a| a.project_id == Some(beta))
        );
    }

    #[test]
    fn save_project_summary_if_unrevoked_discards_stale_in_flight_writes() {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(crate::LibraryPaths::new(dir.path())).unwrap();
        let atlas = Uuid::new_v4();
        let curation = ProjectCuration {
            version: 1,
            tracked: vec![TrackedProject {
                id: atlas,
                name: "Atlas".into(),
                other_names: Vec::new(),
                created_at: Utc::now(),
            }],
            hidden_names: Vec::new(),
            assignments: Vec::new(),
            rules: Vec::new(),
        };
        library.save_project_curation(&curation).unwrap();

        let at = crate::time::parse_iso("2026-10-15T12:00:00Z").unwrap();
        let day_key = crate::time::local_day(at).format("%Y-%m-%d").to_string();
        let started_revision = crate::evidence::current_revision_locked(dir.path())
            .unwrap()
            .unwrap();

        crate::evidence::with_screen_mutation(
            dir.path(),
            &[at],
            crate::evidence::EvidenceChange::Removal,
            || Ok(()),
        )
        .unwrap();

        let stale = ProjectSummary {
            project_id: format!("tracked:{}", crate::ids::uuid_upper(&atlas)),
            overview: "Stale".into(),
            points: Vec::new(),
            open_questions: Vec::new(),
            meeting_ids: Vec::new(),
            source_day_keys: vec![day_key.clone()],
            evidence_sources: vec![ProjectSourceKind::Timeline],
            evidence_fingerprint: "fp1".into(),
            generated_at: Utc::now(),
            engine_name: "Test".into(),
            location: "on this PC".into(),
        };
        assert_eq!(
            library
                .save_project_summary_if_unrevoked(stale.clone(), started_revision)
                .unwrap(),
            ProjectSummarySave::Invalidated
        );
        assert!(library.project_summaries().unwrap().is_empty());

        let post_revision = crate::evidence::current_revision_locked(dir.path())
            .unwrap()
            .unwrap();
        assert_eq!(
            library
                .save_project_summary_if_unrevoked(stale.clone(), post_revision)
                .unwrap(),
            ProjectSummarySave::Saved
        );
        assert_eq!(library.project_summaries().unwrap().len(), 1);

        std::fs::write(dir.path().join(crate::evidence::EVIDENCE_FILE), "not json").unwrap();
        assert_eq!(
            crate::evidence::current_revision_locked(dir.path()).unwrap(),
            None
        );
        assert_eq!(
            library
                .save_project_summary_if_unrevoked(stale, post_revision)
                .unwrap(),
            ProjectSummarySave::Unavailable
        );
        std::fs::remove_file(dir.path().join(crate::evidence::EVIDENCE_FILE)).unwrap();

        let meeting = library.create_meeting("Atlas sync", "Zoom", at).unwrap();
        let meeting_only = ProjectSummary {
            project_id: format!("tracked:{}", crate::ids::uuid_upper(&atlas)),
            overview: "Meeting only".into(),
            points: Vec::new(),
            open_questions: Vec::new(),
            meeting_ids: vec![crate::ids::uuid_upper(&meeting.id)],
            source_day_keys: Vec::new(),
            evidence_sources: vec![ProjectSourceKind::Meeting],
            evidence_fingerprint: "fp2".into(),
            generated_at: Utc::now(),
            engine_name: "Test".into(),
            location: "on this PC".into(),
        };
        library.save_project_summary(meeting_only).unwrap();
        library.delete_meeting(&meeting).unwrap();
        assert!(library.project_summaries().unwrap().is_empty());
    }
}
