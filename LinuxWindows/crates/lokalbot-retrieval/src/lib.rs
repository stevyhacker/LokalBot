use chrono::{Datelike, Local, NaiveDate};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub mod desktop;

pub fn terms(raw: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    tokens(raw)
        .filter(|word| seen.insert(word.to_lowercase()))
        .collect()
}

fn tokens(raw: &str) -> impl Iterator<Item = String> + '_ {
    raw.split_whitespace().filter_map(|word| {
        let word = word.replace('"', "").replace(['’', '‘'], "'");
        let trimmed = word.trim_matches(|c: char| !c.is_alphanumeric());
        let term = trimmed
            .strip_suffix("'s")
            .or_else(|| trimmed.strip_suffix("'S"))
            .unwrap_or(trimmed);
        (!term.is_empty()).then(|| term.to_string())
    })
}

fn key(text: &str) -> String {
    text.nfd()
        .filter(|c| !is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub since: Option<NaiveDate>,
    pub until: Option<NaiveDate>,
}

impl Window {
    fn intersect(&mut self, range: Self) {
        if let Some(start) = range.since {
            self.since = Some(self.since.map_or(start, |d| d.max(start)));
        }
        if let Some(end) = range.until {
            self.until = Some(self.until.map_or(end, |d| d.min(end)));
        }
    }

    pub fn contains(self, date: NaiveDate) -> bool {
        self.since.is_none_or(|s| date >= s) && self.until.is_none_or(|u| date < u)
    }
}

static DAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(as of|back on|on|through|before|since|after|from|to)\s+(?:(\d{4}-\d{2}-\d{2})|([a-z]+)\s+(\d{1,2})(?:st|nd|rd|th)?(?:,?\s+(\d{4}))?)\b"
).unwrap()
});
static PERIOD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(?:(as of|through|before|since|after|in|during|for|from)\s+)?(q[1-4]|[a-z]+)\s+(\d{4})\b"
).unwrap()
});

fn month(word: &str) -> Option<u32> {
    [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ]
    .iter()
    .position(|name| *name == word || &name[..3] == word)
    .map(|i| i as u32 + 1)
}

fn date_range(modifier: &str, start: NaiveDate, next: NaiveDate) -> Window {
    match modifier {
        "before" => Window {
            since: None,
            until: Some(start),
        },
        "after" => Window {
            since: Some(next),
            until: None,
        },
        "since" | "from" => Window {
            since: Some(start),
            until: None,
        },
        "through" | "as of" | "back on" | "to" => Window {
            since: None,
            until: Some(next),
        },
        _ => Window {
            since: Some(start),
            until: Some(next),
        },
    }
}

pub fn window(raw: &str, today: NaiveDate) -> Window {
    let query = raw.to_lowercase();
    let mut result = Window::default();
    for c in DAY.captures_iter(&query) {
        if &c[1] == "to" && result.since.is_none() {
            continue;
        }
        let date = if let Some(iso) = c.get(2) {
            NaiveDate::parse_from_str(iso.as_str(), "%Y-%m-%d").ok()
        } else {
            let Some(m) = month(&c[3]) else { continue };
            let d = c[4].parse().unwrap_or(0);
            let y = c
                .get(5)
                .and_then(|y| y.as_str().parse().ok())
                .unwrap_or_else(|| today.year() - i32::from((m, d) > (today.month(), today.day())));
            NaiveDate::from_ymd_opt(y, m, d)
        };
        if let Some(start) = date
            && let Some(next) = start.succ_opt()
        {
            let modifier =
                if &c[1] == "on" && (query.contains("what was ") || query.contains("what were ")) {
                    "as of"
                } else {
                    &c[1]
                };
            result.intersect(date_range(modifier, start, next));
        }
    }
    for c in PERIOD.captures_iter(&query) {
        let (m, span) = if let Some(q) = c[2].strip_prefix('q').and_then(|s| s.parse::<u32>().ok())
        {
            ((q - 1) * 3 + 1, 3)
        } else if let Some(m) = month(&c[2]) {
            (m, 1)
        } else {
            continue;
        };
        if let Ok(y) = c[3].parse()
            && let Some(start) = NaiveDate::from_ymd_opt(y, m, 1)
            && let Some(next) = start.checked_add_months(chrono::Months::new(span))
        {
            result.intersect(date_range(c.get(1).map_or("", |v| v.as_str()), start, next));
        }
    }
    result
}

static MINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"\b(i (?:commit(?:ted)?|promis(?:e|ed)|agree(?:d)? to|owe|am responsible)|am i responsible|(?:commitments?|promises?|action items?|follow ups?) (?:did )?i (?:made|make|have)|my (?:\w+ ){0,3}(?:commitments?|promises?|action items?|follow ups?|tasks?)|assigned to me)\b"
).unwrap()
});
static ACTION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"\b(commitments?|action items?|assigned to|owes?|promises|promised to|agreed? to deliver|follow ups?)\b"
).unwrap()
});

static OWNER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b[\p{L}\p{M}-]+['’]s\s+(?:commitments?|action items?|tasks?|promises?|follow[ -]ups?)\b").unwrap()
});

static OTHER_EVIDENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:decisions?|decided|summari[sz]e|summar(?:y|ies)|transcripts?|open questions?|discussed|discussion|notes)\b").unwrap()
});

#[derive(Debug)]
pub struct Query {
    pub dates: Window,
    pub original: bool,
    pub mine: bool,
    pub actions: bool,
    pub mixed: bool,
    explicit_owner: bool,
    pub text: String,
}

impl Query {
    pub fn parse(raw: &str) -> Self {
        let text = format!(" {} ", key(&tokens(raw).collect::<Vec<_>>().join(" ")));
        let mine = MINE.is_match(&text);
        let explicit_owner = OWNER.is_match(raw);
        let actions = mine || explicit_owner || ACTION.is_match(&text);
        let original = [
            "original",
            "originally",
            "earliest",
            "first mention",
            "first recorded",
            "initially",
            "originated",
        ]
        .iter()
        .any(|phrase| text.contains(&format!(" {phrase} ")));
        Self {
            dates: window(raw, Local::now().date_naive()),
            original,
            mine,
            actions,
            mixed: actions && OTHER_EVIDENCE.is_match(&text),
            explicit_owner,
            text,
        }
    }

    pub fn mentions(&self, name: &str) -> bool {
        let name = key(name);
        !name.is_empty() && self.text.contains(&format!(" {name} "))
    }

    pub fn excludes(&self, name: &str) -> bool {
        let name = key(name);
        ["excluding", "except", "not", "without", "other than"]
            .iter()
            .any(|prefix| self.text.contains(&format!(" {prefix} {name} ")))
    }

    pub fn owner_matches(&self, owners: &[String], mine: &[bool]) -> Vec<bool> {
        let named = !self.mine && owners.iter().any(|owner| self.person(owner, false));
        let specific = self.explicit_owner
            || named
            || self.text.contains(" assigned to ")
            || self.text.contains(" does ");
        owners
            .iter()
            .zip(mine)
            .map(|(owner, is_mine)| {
                if self.mine {
                    *is_mine
                } else {
                    !specific || self.person(owner, false)
                }
            })
            .collect()
    }

    fn person(&self, name: &str, attendee: bool) -> bool {
        let name = key(name);
        let Some(first) = name.split_whitespace().next() else {
            return false;
        };
        if matches!(first, "me" | "i" | "you" | "unknown" | "speaker") {
            return false;
        }
        let prefix = if attendee { " with " } else { " " };
        if !attendee && self.text.contains(&format!(" with {first} ")) {
            return false;
        }
        if name != first && self.text.contains(&format!("{prefix}{name} ")) {
            return true;
        }
        let Some((_, rest)) = self.text.split_once(&format!("{prefix}{first} ")) else {
            return false;
        };
        matches!(
            rest.split_whitespace().next(),
            None | Some(
                "in" | "about"
                    | "from"
                    | "on"
                    | "for"
                    | "as"
                    | "and"
                    | "at"
                    | "across"
                    | "before"
                    | "after"
                    | "since"
                    | "excluding"
                    | "except"
                    | "without"
                    | "not"
                    | "owe"
                    | "owes"
                    | "commit"
                    | "promise"
                    | "commitment"
                    | "commitments"
                    | "promises"
                    | "action"
                    | "follow"
                    | "tasks"
                    | "during"
            )
        )
    }

    pub fn action_topic(&self) -> Option<&str> {
        if !self.actions {
            return None;
        }
        let mut words = self.text.split_whitespace();
        while let Some(w) = words.next() {
            if !matches!(w, "for" | "about" | "on" | "regarding" | "across") {
                continue;
            }
            let Some(next) = words.clone().next() else {
                continue;
            };
            if !matches!(
                next,
                "on" | "in"
                    | "with"
                    | "my"
                    | "all"
                    | "the"
                    | "me"
                    | "our"
                    | "meetings"
                    | "meeting"
                    | "this"
                    | "last"
                    | "next"
                    | "today"
                    | "tomorrow"
                    | "yesterday"
                    | "q1"
                    | "q2"
                    | "q3"
                    | "q4"
            ) && month(next).is_none()
                && next.chars().next().is_some_and(char::is_alphabetic)
            {
                return Some(next);
            }
        }
        None
    }
}

#[derive(Default)]
pub struct Evidence {
    pub aliases: Vec<String>,
    pub actions: Vec<(String, String)>,
    pub excluded: HashSet<String>,
    pub projects: HashSet<String>,
}

#[derive(Default)]
pub struct Candidates {
    pub participants: HashMap<String, Vec<String>>,
    pub actions: Vec<(String, bool, String, String)>,
    pub excluded: HashSet<String>,
    pub projects: HashSet<String>,
    pub project_requested: bool,
}

impl Candidates {
    pub fn select(self, query: &Query) -> Evidence {
        let mut evidence = Evidence {
            excluded: self.excluded,
            projects: self.projects,
            ..Default::default()
        };
        let has_participant = self
            .participants
            .values()
            .flatten()
            .any(|p| query.person(p, true));
        if query.text.contains(" with ") && !has_participant {
            return evidence;
        }
        let (owners, mine): (Vec<_>, Vec<_>) = self
            .actions
            .iter()
            .map(|(_, mine, owner, _)| (owner.clone(), *mine))
            .unzip();
        let matches = query.owner_matches(&owners, &mine);
        let topic = query.action_topic().filter(|_| !self.project_requested);
        for ((id, _, _, text), owner_matches) in self.actions.into_iter().zip(matches) {
            if evidence.excluded.contains(&id)
                || (self.project_requested && !evidence.projects.contains(&id))
                || topic.is_some_and(|word| !key(&text).split_whitespace().any(|w| w == word))
                || !owner_matches
                || (has_participant
                    && !self
                        .participants
                        .get(&id)
                        .is_some_and(|ps| ps.iter().any(|p| query.person(p, true))))
            {
                continue;
            }
            evidence.actions.push((id, text));
        }
        evidence
    }
}

pub fn restated_indices(
    texts: &[String],
    kinds: &[String],
    pinned: &[bool],
    times: &[i64],
) -> Vec<u32> {
    let mut kept: Vec<(usize, HashSet<String>, bool)> = Vec::new();
    let mut skip = Vec::new();
    let mut order: Vec<_> = (0..texts.len()).collect();
    order.sort_by_key(|&i| std::cmp::Reverse(times.get(i).copied()));
    for index in order {
        let text = &texts[index];
        let normalized = key(text);
        let subjects: HashSet<_> = normalized
            .split_whitespace()
            .filter(|w| {
                w.chars().count() >= 2
                    && !matches!(
                        *w,
                        "on" | "the"
                            | "to"
                            | "we"
                            | "our"
                            | "for"
                            | "my"
                            | "is"
                            | "in"
                            | "are"
                            | "of"
                            | "was"
                            | "at"
                            | "it"
                            | "now"
                            | "from"
                            | "has"
                            | "with"
                            | "and"
                            | "by"
                            | "this"
                            | "that"
                            | "as"
                            | "be"
                    )
            })
            .map(str::to_owned)
            .collect();
        let changed = normalized.contains("no longer ")
            || normalized.split_whitespace().any(|w| {
                matches!(
                    w,
                    "now"
                        | "instead"
                        | "moved"
                        | "renamed"
                        | "changed"
                        | "migrated"
                        | "switched"
                        | "replaced"
                        | "raised"
                        | "cut"
                        | "reduced"
                        | "increased"
                        | "pushed"
                        | "passed"
                        | "left"
                        | "frozen"
                        | "tightened"
                        | "updated"
                        | "became"
                )
            });
        if !pinned.get(index).copied().unwrap_or(true)
            && kept.iter().any(|(i, other, revision)| {
                if kinds.get(*i) != kinds.get(index) || times.get(*i) <= times.get(index) {
                    return false;
                }
                if texts[*i].trim().eq_ignore_ascii_case(text.trim()) {
                    return true;
                }
                if !revision
                    || key(&texts[*i]).split_whitespace().next()
                        != normalized.split_whitespace().next()
                {
                    return false;
                }
                let shared = subjects.intersection(other).count();
                shared >= 2 && shared + 1 >= subjects.len() && shared + 2 >= other.len()
            })
        {
            skip.push(index as u32);
        } else {
            kept.push((index, subjects, changed));
        }
    }
    skip.sort_unstable();
    skip
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_preserve_names_and_strip_possessives() {
        assert_eq!(
            terms("‘Atlas’s’ Atlas! (O’Neil's) \"ETA?\""),
            ["Atlas", "O'Neil", "ETA"]
        );
        assert!(terms(".. ???").is_empty());
        assert!(!Query::parse("Do I agree with the plan?").actions);
    }

    #[test]
    fn calendar_windows_respect_boundaries_and_year_rollover() {
        let today = NaiveDate::from_ymd_opt(2026, 1, 20).unwrap();
        let day = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        let last = window("as of December 31st", today);
        assert!(last.contains(day("2025-12-31")));
        assert!(!last.contains(day("2026-01-01")));
        let range = window("from 2026-01-01 to 2026-01-15", today);
        assert!(range.contains(day("2026-01-15")));
        assert!(!range.contains(day("2026-01-16")));
        assert!(!range.contains(day("2025-12-31")));
        assert_eq!(window("as of February 30, 2026", today), Window::default());
        let february = window("after January 2026 and before March 2026", today);
        assert_eq!(february.since, Some(day("2026-02-01")));
        assert_eq!(february.until, Some(day("2026-03-01")));
        let partial = window("after January 2026 and before February 12, 2026", today);
        assert_eq!(partial.since, Some(day("2026-02-01")));
        assert_eq!(partial.until, Some(day("2026-02-12")));
        let quarter = window("in Q4 2025", today);
        assert!(quarter.contains(day("2025-10-01")));
        assert!(!quarter.contains(day("2026-01-01")));
    }

    #[test]
    fn an_unknown_participant_or_topic_cannot_match_every_action() {
        for question in [
            "my commitments in meetings with Luis",
            "action items assigned to Sasha",
            "Show Sasha’s commitments",
            "Sasha's tasks",
            "my commitments for Neptune",
        ] {
            let candidates = Candidates {
                actions: vec![("a".into(), true, "Me".into(), "Send summary".into())],
                ..Default::default()
            };
            assert!(
                candidates
                    .select(&Query::parse(question))
                    .actions
                    .is_empty()
            );
        }
    }

    #[test]
    fn mixed_questions_and_different_people_retain_their_evidence() {
        assert!(Query::parse("My commitments; summarize Atlas review").mixed);
        assert!(Query::parse("My action items and decisions").mixed);
        assert!(!Query::parse("What did I promise?").mixed);
        let texts = ["Bob now works on Atlas", "Alice works on Atlas"];
        assert!(
            restated_indices(
                &texts.map(str::to_owned),
                &["fact".into(), "fact".into()],
                &[false; 2],
                &[2, 1]
            )
            .is_empty()
        );
    }

    #[test]
    fn revisions_keep_pins_unrelated_facts_and_different_authority() {
        let texts = [
            "Atlas launch is now Tuesday",
            "Atlas launch is Monday",
            "Atlas launch owner is Elena",
            "Atlas launch is Monday",
            "Atlas launch is Monday",
        ];
        let kinds = [
            "fact:stated",
            "fact:stated",
            "fact:stated",
            "fact:stated",
            "fact:learned",
        ];
        assert_eq!(
            restated_indices(
                &texts.map(str::to_owned),
                &kinds.map(str::to_owned),
                &[false, false, false, true, false],
                &[5, 4, 3, 2, 1]
            ),
            [1]
        );
    }
}
