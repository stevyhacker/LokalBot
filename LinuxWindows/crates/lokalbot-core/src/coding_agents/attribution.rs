use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{DateTime, Utc};
use uuid::Uuid;

use super::{CodingAgentAction, CodingAgentBurst, CodingAgentKind};
use crate::model::{ActivityBlock, MatchRuleKind, ProjectCuration, WorkAssignment};
use crate::projects::{matches_words, significant_terms, words};

const EDGE_MARGIN_SECONDS: i64 = 2 * 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Share {
    pub project: String,
    pub seconds: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DaySplit {
    pub projects: Vec<Share>,
    pub unattributed_seconds: f64,
}

#[derive(Clone, Debug)]
struct WindowRule {
    project_name: String,
    app_normalized: Option<String>,
    value_folded: String,
    terms: HashSet<String>,
}

#[derive(Clone, Debug)]
struct AssignmentEntry {
    assignment: WorkAssignment,
    project_name: Option<String>,
}

#[derive(Clone, Debug)]
struct TrackedMatcher {
    id: Uuid,
    name: String,
    normalized_names: HashSet<String>,
    term_sets: Vec<HashSet<String>>,
}

#[derive(Clone, Debug, Default)]
pub struct Attribution {
    pub bursts: Vec<CodingAgentBurst>,
    projects: Vec<(String, Vec<HashSet<String>>)>,
    burst_projects: Vec<Option<String>>,
    canonical_names: HashMap<String, Option<String>>,
    assignments: Vec<AssignmentEntry>,
    window_rules: Vec<WindowRule>,
    agent_project_rules: HashMap<String, String>,
    tracked_matchers: Vec<TrackedMatcher>,
}

fn seconds(delta: chrono::Duration) -> f64 {
    delta.num_milliseconds() as f64 / 1000.0
}

pub fn ranked(mut shares: Vec<Share>) -> Vec<Share> {
    shares.sort_by(|a, b| {
        b.seconds
            .partial_cmp(&a.seconds)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.project.cmp(&b.project))
    });
    shares
}

#[cfg(test)]
pub(crate) mod linking_work {
    use std::cell::Cell;

    thread_local! {
        static SHARES: Cell<usize> = const { Cell::new(0) };
        static NAMES: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn record_share_computation() {
        SHARES.set(SHARES.get() + 1);
    }

    pub(super) fn record_name_lookup() {
        NAMES.set(NAMES.get() + 1);
    }

    pub(crate) fn take() -> (usize, usize) {
        (SHARES.take(), NAMES.take())
    }
}

fn sorted_terms(terms: &HashSet<String>) -> Vec<String> {
    let mut sorted: Vec<String> = terms.iter().cloned().collect();
    sorted.sort();
    sorted
}

impl Attribution {
    pub fn new(source: &[CodingAgentBurst]) -> Self {
        Self::with_curation(source, &ProjectCuration::default())
    }

    pub fn with_curation(source: &[CodingAgentBurst], curation: &ProjectCuration) -> Self {
        let tracked_by_id: HashMap<Uuid, &crate::model::TrackedProject> =
            curation.tracked.iter().map(|t| (t.id, t)).collect();
        let tracked_matchers: Vec<TrackedMatcher> = curation
            .tracked
            .iter()
            .map(|tracked| {
                let normalized_names: HashSet<String> = tracked
                    .all_names()
                    .map(|n| crate::people::normalized(n))
                    .filter(|n| !n.is_empty())
                    .collect();
                let term_sets: Vec<HashSet<String>> = tracked
                    .all_names()
                    .map(|n| significant_terms(n))
                    .filter(|set| !set.is_empty())
                    .collect();
                TrackedMatcher {
                    id: tracked.id,
                    name: tracked.name.clone(),
                    normalized_names,
                    term_sets,
                }
            })
            .collect();
        let mut agent_project_rules: HashMap<String, String> = HashMap::new();
        let mut window_rules: Vec<WindowRule> = Vec::new();
        for rule in &curation.rules {
            let Some(tracked) = tracked_by_id.get(&rule.project_id) else {
                continue;
            };
            match rule.kind {
                MatchRuleKind::AgentProject => {
                    let key = crate::people::normalized(&rule.value);
                    if !key.is_empty() {
                        agent_project_rules.insert(key, tracked.name.clone());
                    }
                }
                MatchRuleKind::WindowTitle => {
                    let folded = crate::ids::fold(&rule.value).trim().to_string();
                    if folded.is_empty() {
                        continue;
                    }
                    let app_normalized = rule
                        .app
                        .as_deref()
                        .map(|a| a.trim().to_lowercase())
                        .filter(|a| !a.is_empty());
                    window_rules.push(WindowRule {
                        project_name: tracked.name.clone(),
                        app_normalized,
                        value_folded: folded,
                        terms: significant_terms(&rule.value),
                    });
                }
            }
        }
        let mut assignments: Vec<AssignmentEntry> = curation
            .assignments
            .iter()
            .filter_map(|assignment| {
                if assignment.end <= assignment.start {
                    return None;
                }
                if let Some(project_id) = assignment.project_id {
                    let tracked = tracked_by_id.get(&project_id)?;
                    Some(AssignmentEntry {
                        assignment: assignment.clone(),
                        project_name: Some(tracked.name.clone()),
                    })
                } else {
                    Some(AssignmentEntry {
                        assignment: assignment.clone(),
                        project_name: None,
                    })
                }
            })
            .collect();
        assignments.sort_by(|a, b| {
            b.assignment
                .created_at
                .cmp(&a.assignment.created_at)
                .then(b.assignment.id.cmp(&a.assignment.id))
        });

        let mut bursts: Vec<CodingAgentBurst> = source
            .iter()
            .filter(|b| !b.is_scheduled_run() && b.end > b.start)
            .cloned()
            .collect();
        bursts.sort_by_key(|b| b.start);
        let mut canonical_names: HashMap<String, Option<String>> = HashMap::new();
        let burst_projects: Vec<Option<String>> = bursts
            .iter()
            .map(|burst| {
                let raw = burst.work_project()?;
                if let Some(known) = canonical_names.get(&raw) {
                    return known.clone();
                }
                let name = Self::canonicalize(&raw, &agent_project_rules, &tracked_matchers);
                canonical_names.insert(raw, name.clone());
                name
            })
            .collect();
        let mut active: HashMap<String, f64> = HashMap::new();
        let mut links: BTreeMap<Vec<String>, BTreeMap<String, usize>> = BTreeMap::new();
        for (burst, project) in bursts.iter().zip(&burst_projects) {
            let Some(project) = project else { continue };
            *active.entry(project.clone()).or_default() += burst.active_duration;
            for pull_request in burst.pull_request_references() {
                let terms = sorted_terms(&significant_terms(&pull_request.repository));
                *links
                    .entry(terms)
                    .or_default()
                    .entry(project.clone())
                    .or_default() += 1;
            }
        }
        let mut names: Vec<String> = active.keys().cloned().collect();
        names.sort_by(|a, b| {
            active[b]
                .partial_cmp(&active[a])
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.cmp(b))
        });
        let mut seen_names: HashSet<String> = names.iter().cloned().collect();
        for matcher in &tracked_matchers {
            if seen_names.insert(matcher.name.clone()) {
                names.push(matcher.name.clone());
            }
        }
        let mut term_sets: HashMap<String, Vec<HashSet<String>>> = names
            .iter()
            .map(|name| (name.clone(), vec![significant_terms(name)]))
            .collect();
        for matcher in &tracked_matchers {
            let entry = term_sets.entry(matcher.name.clone()).or_default();
            for set in &matcher.term_sets {
                if !entry.contains(set) {
                    entry.push(set.clone());
                }
            }
        }
        let project_names: HashSet<Vec<String>> = names
            .iter()
            .flat_map(|name| {
                term_sets
                    .get(name)
                    .into_iter()
                    .flatten()
                    .map(sorted_terms)
                    .collect::<Vec<_>>()
            })
            .collect();
        for (repository, linked) in links {
            if repository.is_empty() || project_names.contains(&repository) {
                continue;
            }
            let mut owner: Option<(&String, usize)> = None;
            for (project, count) in &linked {
                if let Some((current, most)) = owner
                    && (most > *count || (most == *count && current < project))
                {
                    continue;
                }
                owner = Some((project, *count));
            }
            if let Some((project, _)) = owner {
                term_sets
                    .entry(project.clone())
                    .or_default()
                    .push(repository.into_iter().collect());
            }
        }
        let projects = names
            .into_iter()
            .map(|name| {
                let sets = term_sets
                    .remove(&name)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|set| !set.is_empty())
                    .collect();
                (name, sets)
            })
            .collect();
        Self {
            bursts,
            projects,
            burst_projects,
            canonical_names,
            assignments,
            window_rules,
            agent_project_rules,
            tracked_matchers,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.projects.is_empty() && self.assignments.is_empty() && self.window_rules.is_empty()
    }

    pub fn canonical_project(&self, burst: &CodingAgentBurst) -> Option<String> {
        let raw = burst.work_project()?;
        if let Some(known) = self.canonical_names.get(&raw) {
            return known.clone();
        }
        Self::canonicalize(&raw, &self.agent_project_rules, &self.tracked_matchers)
    }

    pub fn tracked_project_id(&self, name: &str) -> Option<Uuid> {
        let key = crate::people::normalized(name);
        if key.is_empty() {
            return None;
        }
        self.tracked_matchers
            .iter()
            .find(|m| m.normalized_names.contains(&key))
            .map(|m| m.id)
    }

    pub fn explicit_assignment(
        &self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Option<&WorkAssignment> {
        self.assignments
            .iter()
            .find(|entry| entry.assignment.end > start && entry.assignment.start < end)
            .map(|entry| &entry.assignment)
    }

    pub fn shares(&self, block: &ActivityBlock) -> Vec<Share> {
        let named = self.named_project(&block.title, &block.app);
        self.shares_with(block, named.as_deref())
    }

    pub fn shares_of(&self, blocks: &[&ActivityBlock]) -> Vec<Vec<Share>> {
        let mut named: HashMap<(&str, &str), Option<String>> = HashMap::new();
        blocks
            .iter()
            .map(|block| {
                let project = named
                    .entry((block.app.as_str(), block.title.as_str()))
                    .or_insert_with(|| self.named_project(&block.title, &block.app));
                self.shares_with(block, project.as_deref())
            })
            .collect()
    }

    pub fn split(&self, blocks: &[ActivityBlock]) -> DaySplit {
        let counted: Vec<&ActivityBlock> = blocks
            .iter()
            .filter(|b| !crate::timeline::is_system_app(&b.app))
            .collect();
        let shares = self.shares_of(&counted);
        let mut totals: HashMap<String, f64> = HashMap::new();
        let mut unattributed = 0.0;
        for (block, shares) in counted.iter().zip(shares) {
            let mut attributed = 0.0;
            for share in shares {
                *totals.entry(share.project).or_default() += share.seconds;
                attributed += share.seconds;
            }
            unattributed += (block.duration_seconds() - attributed).max(0.0);
        }
        DaySplit {
            projects: ranked(
                totals
                    .into_iter()
                    .filter(|(_, seconds)| *seconds > 0.0)
                    .map(|(project, seconds)| Share { project, seconds })
                    .collect(),
            ),
            unattributed_seconds: unattributed,
        }
    }

    fn shares_with(&self, block: &ActivityBlock, named: Option<&str>) -> Vec<Share> {
        #[cfg(test)]
        linking_work::record_share_computation();
        let duration = seconds(block.end - block.start);
        if duration <= 0.0 || self.is_empty() {
            return Vec::new();
        }
        if !self.assignments.is_empty()
            && let Some(resolved) = self.assignment_shares(block, named)
        {
            return resolved;
        }
        self.automatic_shares(block, duration, named)
    }

    fn assignment_shares(&self, block: &ActivityBlock, named: Option<&str>) -> Option<Vec<Share>> {
        let mut remaining: Vec<(DateTime<Utc>, DateTime<Utc>)> = vec![(block.start, block.end)];
        let mut assigned: HashMap<String, f64> = HashMap::new();
        let mut hit_any = false;
        for entry in &self.assignments {
            if entry.assignment.end <= block.start || entry.assignment.start >= block.end {
                continue;
            }
            let mut next = Vec::new();
            for (slice_start, slice_end) in remaining {
                let overlap_start = slice_start.max(entry.assignment.start);
                let overlap_end = slice_end.min(entry.assignment.end);
                if overlap_end <= overlap_start {
                    next.push((slice_start, slice_end));
                    continue;
                }
                hit_any = true;
                if let Some(name) = &entry.project_name {
                    *assigned.entry(name.clone()).or_default() +=
                        seconds(overlap_end - overlap_start);
                }
                if slice_start < overlap_start {
                    next.push((slice_start, overlap_start));
                }
                if overlap_end < slice_end {
                    next.push((overlap_end, slice_end));
                }
            }
            remaining = next;
            if remaining.is_empty() {
                break;
            }
        }
        if !hit_any {
            return None;
        }
        for (slice_start, slice_end) in remaining {
            let sub = ActivityBlock {
                id: block.id,
                app: block.app.clone(),
                title: block.title.clone(),
                start: slice_start,
                end: slice_end,
            };
            let duration = seconds(slice_end - slice_start);
            for share in self.automatic_shares(&sub, duration, named) {
                *assigned.entry(share.project).or_default() += share.seconds;
            }
        }
        Some(ranked(
            assigned
                .into_iter()
                .filter(|(_, secs)| *secs > 0.0)
                .map(|(project, seconds)| Share { project, seconds })
                .collect(),
        ))
    }

    fn automatic_shares(
        &self,
        block: &ActivityBlock,
        duration: f64,
        named: Option<&str>,
    ) -> Vec<Share> {
        if let Some(project) = self.matching_window_rule(&block.title, &block.app) {
            return vec![Share {
                project,
                seconds: duration,
            }];
        }
        if let Some(project) = named {
            return vec![Share {
                project: project.to_string(),
                seconds: duration,
            }];
        }
        self.agent_shares(block, duration)
    }

    fn matching_window_rule(&self, title: &str, app: &str) -> Option<String> {
        if self.window_rules.is_empty() {
            return None;
        }
        let app_norm = app.trim().to_lowercase();
        let cleaned =
            crate::timeline::cleaned_title(title, app).unwrap_or_else(|| title.to_string());
        let folded = crate::ids::fold(&cleaned);
        if folded.is_empty() {
            return None;
        }
        let title_words = words(&cleaned);
        for rule in &self.window_rules {
            if let Some(rule_app) = &rule.app_normalized
                && rule_app != &app_norm
            {
                continue;
            }
            if folded.contains(rule.value_folded.as_str()) {
                return Some(rule.project_name.clone());
            }
            if !rule.terms.is_empty()
                && matches_words(std::slice::from_ref(&rule.terms), &title_words)
            {
                return Some(rule.project_name.clone());
            }
        }
        None
    }

    fn named_project(&self, title: &str, app: &str) -> Option<String> {
        if self.projects.is_empty() {
            return None;
        }
        let cleaned = crate::timeline::cleaned_title(title, app)?;
        let title_words = words(&cleaned);
        self.projects
            .iter()
            .find(|(_, sets)| matches_words(sets, &title_words))
            .map(|(name, _)| name.clone())
    }

    fn canonicalize(
        raw: &str,
        agent_rules: &HashMap<String, String>,
        matchers: &[TrackedMatcher],
    ) -> Option<String> {
        #[cfg(test)]
        linking_work::record_name_lookup();
        let norm = crate::people::normalized(raw);
        if norm.is_empty() {
            return None;
        }
        if let Some(mapped) = agent_rules.get(&norm) {
            return Some(mapped.clone());
        }
        if let Some(exact) = matchers.iter().find(|m| m.normalized_names.contains(&norm)) {
            return Some(exact.name.clone());
        }
        let raw_words = words(raw);
        if let Some(matched) = matchers
            .iter()
            .find(|m| matches_words(&m.term_sets, &raw_words))
        {
            return Some(matched.name.clone());
        }
        Some(raw.to_string())
    }

    fn agent_shares(&self, block: &ActivityBlock, duration: f64) -> Vec<Share> {
        let hosted: Vec<CodingAgentKind> = CodingAgentKind::ALL
            .into_iter()
            .filter(|&agent| hosts(&block.app, agent))
            .collect();
        if hosted.is_empty() {
            return Vec::new();
        }
        let margin = chrono::Duration::seconds(EDGE_MARGIN_SECONDS);
        let (window_start, window_end) = (block.start - margin, block.end + margin);
        let mut weights: HashMap<&str, f64> = HashMap::new();
        let mut covered: Vec<(DateTime<Utc>, DateTime<Utc>)> = Vec::new();
        for (burst, project) in self.bursts.iter().zip(&self.burst_projects) {
            if burst.start - margin >= window_end {
                break;
            }
            let runs_agent = hosted.contains(&burst.agent);
            let Some(project) = project.as_deref().filter(|_| runs_agent) else {
                continue;
            };
            let start = (burst.start - margin).max(window_start);
            let end = (burst.end + margin).min(window_end);
            if end <= start {
                continue;
            }
            *weights.entry(project).or_default() += seconds(end - start);
            let (covered_start, covered_end) = (start.max(block.start), end.min(block.end));
            if covered_end > covered_start {
                covered.push((covered_start, covered_end));
            }
        }
        let total: f64 = weights.values().sum();
        let covered_seconds = duration.min(merged_duration(covered));
        if total <= 0.0 || covered_seconds <= 0.0 {
            return Vec::new();
        }
        ranked(
            weights
                .into_iter()
                .map(|(project, weight)| Share {
                    project: project.to_string(),
                    seconds: covered_seconds * weight / total,
                })
                .collect(),
        )
    }
}

fn merged_duration(mut intervals: Vec<(DateTime<Utc>, DateTime<Utc>)>) -> f64 {
    intervals.sort_by_key(|i| i.0);
    let Some(&(mut start, mut end)) = intervals.first() else {
        return 0.0;
    };
    let mut total = 0.0;
    for &(next_start, next_end) in intervals.iter().skip(1) {
        if next_start <= end {
            end = end.max(next_end);
        } else {
            total += seconds(end - start);
            (start, end) = (next_start, next_end);
        }
    }
    total + seconds(end - start)
}

const SHARED_HOSTS: &[&str] = &[
    "terminal",
    "iterm",
    "iterm2",
    "ghostty",
    "warp",
    "wezterm",
    "kitty",
    "alacritty",
    "hyper",
    "tabby",
    "xcode",
    "code",
    "visual studio code",
    "cursor",
    "windsurf",
    "zed",
    "conductor",
    "herdr",
    "opencodex",
    "gnome-terminal",
    "gnome-terminal-server",
    "gnome terminal",
    "ptyxis",
    "konsole",
    "xterm",
    "xfce4-terminal",
    "tilix",
    "terminator",
    "foot",
    "rio",
    "cosmic-term",
    "code - oss",
    "code-oss",
    "vscodium",
    "windows terminal",
    "windowsterminal",
    "command prompt",
    "cmd",
    "powershell",
    "pwsh",
];

const SHARED_HOST_PREFIXES: &[&str] = &["t3 code", "zed "];

pub fn hosts(app: &str, agent: CodingAgentKind) -> bool {
    let name = app.trim().to_lowercase();
    if agent == CodingAgentKind::T3Code {
        return name.starts_with("t3 code");
    }
    if SHARED_HOSTS.contains(&name.as_str())
        || SHARED_HOST_PREFIXES.iter().any(|p| name.starts_with(p))
    {
        return true;
    }
    match agent {
        CodingAgentKind::ClaudeCode => name == "claude",
        CodingAgentKind::Codex => name == "codex" || name == "chatgpt",
        CodingAgentKind::Antigravity => name == "antigravity" || name.starts_with("antigravity "),
        CodingAgentKind::T3Code => false,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcomes {
    pub opened_pull_requests: Vec<String>,
    pub merged_pull_requests: usize,
    pub commits: usize,
}

impl Outcomes {
    pub fn of<'a>(bursts: impl IntoIterator<Item = &'a CodingAgentBurst>) -> Self {
        let mut outcomes = Self::default();
        for burst in bursts {
            for action in &burst.actions {
                match action {
                    CodingAgentAction::OpenedPullRequest { title } => {
                        outcomes.opened_pull_requests.push(title.clone());
                    }
                    CodingAgentAction::MergedPullRequest { .. } => {
                        outcomes.merged_pull_requests += 1;
                    }
                    CodingAgentAction::Commit { .. } => outcomes.commits += 1,
                    _ => {}
                }
            }
        }
        outcomes
    }

    pub fn is_empty(&self) -> bool {
        self.opened_pull_requests.is_empty() && self.merged_pull_requests == 0 && self.commits == 0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct AgentTask {
    pub bursts: Vec<CodingAgentBurst>,
}

impl AgentTask {
    pub fn from_bursts(bursts: &[CodingAgentBurst]) -> Vec<Self> {
        super::sessions(bursts)
            .into_iter()
            .map(|bursts| Self { bursts })
            .collect()
    }

    pub fn title(&self) -> String {
        self.bursts
            .last()
            .map(CodingAgentBurst::work_title)
            .unwrap_or_default()
    }

    pub fn project(&self) -> Option<String> {
        self.bursts.iter().find_map(CodingAgentBurst::work_project)
    }

    pub fn agent(&self) -> Option<CodingAgentKind> {
        self.bursts.first().map(|b| b.agent)
    }

    pub fn start(&self) -> Option<DateTime<Utc>> {
        self.bursts.first().map(|b| b.start)
    }

    pub fn end(&self) -> Option<DateTime<Utc>> {
        self.bursts.iter().map(|b| b.end).max()
    }

    pub fn request(&self) -> Option<&str> {
        self.bursts
            .iter()
            .find_map(|b| b.prompts.first().map(String::as_str))
    }

    pub fn merged_numbers(&self) -> Vec<Option<i64>> {
        self.bursts
            .iter()
            .flat_map(|b| &b.actions)
            .filter_map(|action| match action {
                CodingAgentAction::MergedPullRequest { number } => Some(*number),
                _ => None,
            })
            .collect()
    }
}
