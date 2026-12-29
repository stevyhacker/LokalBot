use std::collections::{BTreeMap, HashSet};

use chrono::{DateTime, Duration, Utc};
use lokalbot_core::text::redaction as redact;
use lokalbot_core::time::swift_date;
use serde::{Deserialize, Serialize};

use super::normalize::looks_like_prompt_scaffolding;
use super::text::is_letter;

pub const RETENTION_DAYS: i64 = 30;
pub const MINIMUM_OBSERVATION_COUNT: u32 = 2;
pub const MAX_UNIGRAMS: usize = 1_000;
pub const MAX_BIGRAM_CONTEXTS: usize = 800;
pub const MAX_TRIGRAM_CONTEXTS: usize = 600;
pub const MAX_ENTRIES_PER_CONTEXT: usize = 8;
pub const MAX_BOOST_COUNT: usize = 16;
pub const MAX_BIAS: f32 = 1.2;
pub const MEMORY_TERM_BIAS: f32 = 0.65;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub surface: String,
    pub count: u32,
    #[serde(with = "swift_date")]
    pub last_used: DateTime<Utc>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PersonalizationSnapshot {
    #[serde(default)]
    pub unigrams: BTreeMap<String, Entry>,
    #[serde(default)]
    pub bigrams: BTreeMap<String, BTreeMap<String, Entry>>,
    #[serde(default)]
    pub trigrams: BTreeMap<String, BTreeMap<String, Entry>>,
}

impl PersonalizationSnapshot {
    pub fn is_empty(&self) -> bool {
        self.unigrams.is_empty() && self.bigrams.is_empty() && self.trigrams.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PersonalizationBooster {
    snapshot: PersonalizationSnapshot,
}

impl PersonalizationBooster {
    pub fn from_snapshot(snapshot: PersonalizationSnapshot) -> Self {
        Self { snapshot }
    }

    pub fn snapshot(&self) -> PersonalizationSnapshot {
        self.snapshot.clone()
    }

    pub fn reset(&mut self) {
        self.snapshot = PersonalizationSnapshot::default();
    }

    pub fn prune(&mut self, now: DateTime<Utc>) -> bool {
        let mut removed = false;
        self.snapshot.unigrams.retain(|_, e| {
            let keep = is_retained(e, now);
            if !keep {
                removed = true;
            }
            keep
        });
        if prune_context_map(&mut self.snapshot.bigrams, now) {
            removed = true;
        }
        if prune_context_map(&mut self.snapshot.trigrams, now) {
            removed = true;
        }
        removed
    }

    pub fn record(&mut self, before: &str, accepted: &str, now: DateTime<Utc>) -> bool {
        let tail = suffix_chars(before, 120);
        if accepted.trim().chars().count() < 3
            || looks_like_prompt_scaffolding(accepted)
            || redact(accepted).1 > 0
            || redact(tail).1 > 0
        {
            return false;
        }
        let context_words = extract_words(tail);
        let accepted_words = extract_words(accepted);
        if accepted_words.is_empty() {
            return false;
        }
        let joined_last = tail.chars().next_back().is_some_and(|c| !c.is_whitespace())
            && accepted.chars().next().is_some_and(|c| !c.is_whitespace());
        let mut history: Vec<String> = context_words
            .into_iter()
            .rev()
            .take(2)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let mut words = accepted_words;
        if joined_last
            && let Some(prefix_word) = history.pop()
            && let Some(first) = words.first_mut()
        {
            *first = format!("{prefix_word}{first}");
        }

        let mut changed = false;
        for word in words {
            if !is_learnable_token(&word) {
                push_history(&mut history, word);
                continue;
            }
            let key = word.to_lowercase();
            if word.chars().count() >= 4 && !is_everyday_term(&key) {
                increment(&mut self.snapshot.unigrams, &key, &word, now);
                changed = true;
            }
            if let Some(prev1) = history.last().map(|s| s.to_lowercase())
                && !prev1.is_empty()
            {
                increment_context(&mut self.snapshot.bigrams, &prev1, &key, &word, now);
                changed = true;
                if history.len() >= 2 {
                    let prev2 = history[history.len() - 2].to_lowercase();
                    if !prev2.is_empty() {
                        let ctx_key = format!("{prev2}\u{1f}{prev1}");
                        increment_context(&mut self.snapshot.trigrams, &ctx_key, &key, &word, now);
                    }
                }
            }
            push_history(&mut history, word);
        }
        if changed {
            self.enforce_caps();
        }
        changed
    }

    pub fn logit_boosts(
        &self,
        before: &str,
        memory_vocabulary: &[String],
        now: DateTime<Utc>,
    ) -> Vec<(String, f32)> {
        let ends_with_whitespace = before.chars().next_back().is_some_and(char::is_whitespace);
        let words = extract_words(suffix_chars(before, 160));
        let (partial, finished): (String, Vec<String>) = if !ends_with_whitespace {
            if let Some((last, rest)) = words.split_last() {
                (last.to_lowercase(), rest.to_vec())
            } else {
                (String::new(), Vec::new())
            }
        } else {
            (String::new(), words)
        };

        let mut scores: BTreeMap<String, f32> = BTreeMap::new();
        let mut add_candidate = |surface: &str, bias: f32| {
            let clamped = bias.clamp(0.0, MAX_BIAS);
            if clamped <= 0.05 {
                return;
            }
            let formatted = if ends_with_whitespace || !partial.is_empty() {
                surface.to_string()
            } else {
                format!(" {surface}")
            };
            scores
                .entry(formatted)
                .and_modify(|existing| {
                    if clamped > *existing {
                        *existing = clamped;
                    }
                })
                .or_insert(clamped);
        };

        if finished.len() >= 2 {
            let key = format!(
                "{}\u{1f}{}",
                finished[finished.len() - 2].to_lowercase(),
                finished[finished.len() - 1].to_lowercase()
            );
            if let Some(entries) = self.snapshot.trigrams.get(&key) {
                for (word_key, entry) in entries {
                    if !is_eligible(entry, now) {
                        continue;
                    }
                    if !partial.is_empty() && !word_key.starts_with(&partial) {
                        continue;
                    }
                    add_candidate(&entry.surface, scaled_bias(entry.count, 0.48));
                }
            }
        }

        if let Some(prev) = finished.last().map(|s| s.to_lowercase())
            && let Some(entries) = self.snapshot.bigrams.get(&prev)
        {
            for (word_key, entry) in entries {
                if !is_eligible(entry, now) {
                    continue;
                }
                if !partial.is_empty() && !word_key.starts_with(&partial) {
                    continue;
                }
                add_candidate(&entry.surface, scaled_bias(entry.count, 0.34));
            }
        }

        if partial.chars().count() >= 2 {
            for (word_key, entry) in &self.snapshot.unigrams {
                if !is_eligible(entry, now)
                    || !word_key.starts_with(&partial)
                    || *word_key == partial
                {
                    continue;
                }
                add_candidate(&entry.surface, scaled_bias(entry.count, 0.28));
            }
        }

        for raw in memory_vocabulary {
            let term = raw.trim();
            if term.chars().count() < 3 || !is_learnable_token(term) {
                continue;
            }
            let lower = term.to_lowercase();
            if !partial.is_empty() && !lower.starts_with(&partial) {
                continue;
            }
            add_candidate(term, MEMORY_TERM_BIAS);
        }

        let mut ranked: Vec<(String, f32)> = scores.into_iter().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        ranked.truncate(MAX_BOOST_COUNT);
        ranked
    }

    fn enforce_caps(&mut self) {
        if self.snapshot.unigrams.len() > MAX_UNIGRAMS {
            let mut items: Vec<(String, Entry)> =
                self.snapshot.unigrams.clone().into_iter().collect();
            items.sort_by(|a, b| {
                b.1.count
                    .cmp(&a.1.count)
                    .then_with(|| b.1.last_used.cmp(&a.1.last_used))
            });
            items.truncate(MAX_UNIGRAMS);
            self.snapshot.unigrams = items.into_iter().collect();
        }
        trim_context_map(&mut self.snapshot.bigrams, MAX_BIGRAM_CONTEXTS);
        trim_context_map(&mut self.snapshot.trigrams, MAX_TRIGRAM_CONTEXTS);
    }
}

pub fn memory_vocabulary(memory_text: Option<&str>) -> Vec<String> {
    let Some(text) = memory_text else {
        return Vec::new();
    };
    if text.is_empty() {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let mut terms = Vec::new();
    for word in extract_words(text) {
        if word.chars().count() < 3 || !is_learnable_token(&word) {
            continue;
        }
        let lower = word.to_lowercase();
        if is_everyday_term(&lower) {
            continue;
        }
        let distinctive =
            word.chars().next().is_some_and(char::is_uppercase) || word.chars().count() >= 6;
        if distinctive && seen.insert(lower) {
            terms.push(word);
            if terms.len() >= 12 {
                break;
            }
        }
    }
    terms
}

fn is_retained(entry: &Entry, now: DateTime<Utc>) -> bool {
    entry.last_used <= now && now - entry.last_used < Duration::days(RETENTION_DAYS)
}

fn is_eligible(entry: &Entry, now: DateTime<Utc>) -> bool {
    entry.count >= MINIMUM_OBSERVATION_COUNT && is_retained(entry, now)
}

fn scaled_bias(count: u32, weight: f32) -> f32 {
    (weight * (f64::from(count) + 1.0).log2() as f32).min(MAX_BIAS)
}

fn push_history(history: &mut Vec<String>, word: String) {
    history.push(word);
    if history.len() > 2 {
        history.drain(..history.len() - 2);
    }
}

fn increment(map: &mut BTreeMap<String, Entry>, key: &str, surface: &str, now: DateTime<Utc>) {
    map.entry(key.to_string())
        .and_modify(|e| {
            e.count = (e.count + 1).min(10_000);
            e.surface = surface.to_string();
            e.last_used = now;
        })
        .or_insert_with(|| Entry {
            surface: surface.to_string(),
            count: 1,
            last_used: now,
        });
}

fn increment_context(
    map: &mut BTreeMap<String, BTreeMap<String, Entry>>,
    ctx_key: &str,
    word_key: &str,
    surface: &str,
    now: DateTime<Utc>,
) {
    let inner = map.entry(ctx_key.to_string()).or_default();
    increment(inner, word_key, surface, now);
    if inner.len() > MAX_ENTRIES_PER_CONTEXT {
        let mut items: Vec<(String, Entry)> = inner.clone().into_iter().collect();
        items.sort_by(|a, b| {
            b.1.count
                .cmp(&a.1.count)
                .then_with(|| b.1.last_used.cmp(&a.1.last_used))
        });
        items.truncate(MAX_ENTRIES_PER_CONTEXT);
        *inner = items.into_iter().collect();
    }
}

fn prune_context_map(
    map: &mut BTreeMap<String, BTreeMap<String, Entry>>,
    now: DateTime<Utc>,
) -> bool {
    let mut removed = false;
    map.retain(|_, entries| {
        entries.retain(|_, e| {
            let keep = is_retained(e, now);
            if !keep {
                removed = true;
            }
            keep
        });
        if entries.is_empty() {
            removed = true;
            false
        } else {
            true
        }
    });
    removed
}

fn trim_context_map(map: &mut BTreeMap<String, BTreeMap<String, Entry>>, limit: usize) {
    if map.len() <= limit {
        return;
    }
    let mut items: Vec<(String, BTreeMap<String, Entry>)> = map.clone().into_iter().collect();
    items.sort_by(|a, b| {
        let a_latest = a.1.values().map(|e| e.last_used).max();
        let b_latest = b.1.values().map(|e| e.last_used).max();
        b_latest.cmp(&a_latest)
    });
    items.truncate(limit);
    *map = items.into_iter().collect();
}

fn extract_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() || matches!(c, '\'' | '\u{2019}' | '-') {
            current.push(c);
        } else if !current.is_empty() {
            let cleaned = current.trim_matches(|ch| matches!(ch, '\'' | '\u{2019}' | '-'));
            if !cleaned.is_empty() {
                words.push(cleaned.to_string());
            }
            current.clear();
        }
    }
    if !current.is_empty() {
        let cleaned = current.trim_matches(|ch| matches!(ch, '\'' | '\u{2019}' | '-'));
        if !cleaned.is_empty() {
            words.push(cleaned.to_string());
        }
    }
    words
}

fn is_learnable_token(token: &str) -> bool {
    let len = token.chars().count();
    (2..=32).contains(&len) && token.chars().any(is_letter)
}

fn suffix_chars(text: &str, max_chars: usize) -> &str {
    let total = text.chars().count();
    if total <= max_chars {
        return text;
    }
    let start = text
        .char_indices()
        .nth(total - max_chars)
        .map_or(0, |(i, _)| i);
    &text[start..]
}

fn is_everyday_term(word: &str) -> bool {
    matches!(
        word,
        "this"
            | "that"
            | "with"
            | "from"
            | "have"
            | "will"
            | "would"
            | "could"
            | "should"
            | "about"
            | "there"
            | "their"
            | "they"
            | "them"
            | "been"
            | "were"
            | "when"
            | "what"
            | "which"
            | "where"
            | "just"
            | "more"
            | "some"
            | "very"
            | "also"
            | "into"
            | "only"
            | "then"
            | "than"
            | "your"
            | "sure"
            | "good"
            | "great"
            | "thanks"
            | "please"
            | "hello"
            | "hvala"
            | "dobro"
            | "samo"
            | "ovaj"
            | "nije"
            | "bilo"
            | "treba"
            | "moze"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_repeated_transitions_and_boosts_matching_prefix() {
        let now = Utc::now();
        let mut booster = PersonalizationBooster::default();
        booster.record("Let's deploy ", "LokalBot tomorrow", now);
        assert!(booster.logit_boosts("Let's deploy ", &[], now).is_empty());
        booster.record("Let's deploy ", "LokalBot soon", now);
        let boosts = booster.logit_boosts("Let's deploy ", &[], now);
        assert!(
            boosts
                .iter()
                .any(|(text, bias)| text == "LokalBot" && *bias > 0.3 && *bias <= MAX_BIAS)
        );
        let mid = booster.logit_boosts("Let's deploy Lok", &[], now);
        assert!(mid.iter().any(|(text, _)| text == "LokalBot"));
    }

    #[test]
    fn rejects_secrets_and_clears_on_reset() {
        let now = Utc::now();
        let mut booster = PersonalizationBooster::default();
        assert!(!booster.record("key is ", "sk-proj-abcdefghijklmnopqrstuvwxyz123456", now));
        booster.record("Meet ", "Mithrandir", now);
        booster.record("Meet ", "Mithrandir", now);
        assert!(!booster.logit_boosts("Meet ", &[], now).is_empty());
        booster.reset();
        assert!(booster.logit_boosts("Meet ", &[], now).is_empty());
    }

    #[test]
    fn includes_ephemeral_memory_vocabulary_terms() {
        let now = Utc::now();
        let booster = PersonalizationBooster::default();
        let vocab = memory_vocabulary(Some("Release owner is PodgoricaOps for Q4."));
        let boosts = booster.logit_boosts("Ask ", &vocab, now);
        assert!(boosts.iter().any(|(text, _)| text == "PodgoricaOps"));
    }

    #[test]
    fn prune_reports_changes_in_place_without_false_positives() {
        let now = Utc::now();
        let stale = now - Duration::days(RETENTION_DAYS + 1);
        let mut booster = PersonalizationBooster::default();
        assert!(!booster.prune(now));
        booster.record("Deploy ", "LokalBot cluster", stale);
        booster.record("Ship ", "FreshBuild now", now);
        assert!(booster.prune(now));
        assert!(!booster.prune(now));
        assert!(booster.snapshot().unigrams.contains_key("freshbuild"));
        assert!(!booster.snapshot().unigrams.contains_key("lokalbot"));
    }
}
