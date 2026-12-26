use std::cell::OnceCell;
use std::collections::HashSet;

use chrono::{DateTime, Duration, Utc};
use lokalbot_core::time::swift_date;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use uuid::Uuid;

use super::booster::{PersonalizationBooster, PersonalizationSnapshot, memory_vocabulary};
use super::normalize::looks_like_prompt_scaffolding;
use super::surface::{self, SurfaceClass};
use super::text::is_control;

pub const FILE_NAME: &str = "cotyping-learning.enc";

const MAX_ACCEPTED_CHARACTERS: usize = 240;
const MAX_PREFIX_CHARACTERS: usize = 180;
const MAX_CONTEXT_CHARACTERS: usize = 180;
const MINIMUM_RANK_SCORE: usize = 5;
const MAX_EXAMPLES: usize = 500;
pub const RETENTION_DAYS: i64 = 30;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub app_name: String,
    pub app_id: String,
    pub window_title: String,
    pub url: Option<String>,
    pub before: String,
}

impl Place {
    pub fn scope_key(&self) -> Option<String> {
        if SurfaceClass::of(&self.app_id, &self.app_name) != SurfaceClass::Browser {
            return None;
        }
        let url = self.url.as_deref()?.trim();
        let rest = url.strip_prefix("https://docs.google.com/document/d/")?;
        let id = rest
            .split(['/', '?', '#'])
            .next()
            .filter(|id| !id.is_empty())?;
        let identity = format!("https://docs.google.com/document/d/{id}");
        let app = surface::normalized_app_id(&self.app_id);
        let digest = Sha256::digest(format!("{app}\u{1f}{identity}").as_bytes());
        Some(hex::encode(digest))
    }

    fn surface(&self) -> SurfaceClass {
        SurfaceClass::of(&self.app_id, &self.app_name)
    }

    fn can_learn(&self) -> bool {
        self.scope_key().is_some()
            && !matches!(
                self.surface(),
                SurfaceClass::CodeEditor
                    | SurfaceClass::Terminal
                    | SurfaceClass::Email
                    | SurfaceClass::Chat
            )
    }

    fn context_hint(&self) -> Option<String> {
        let surface = surface::compose(&self.app_name, &self.app_id, &self.window_title)?;
        clean(
            &surface::preface_lines(&surface).join(" "),
            MAX_CONTEXT_CHARACTERS,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Example {
    #[serde(with = "uppercase_uuid")]
    pub id: Uuid,
    #[serde(with = "swift_date")]
    pub created_at: DateTime<Utc>,
    pub app_name: String,
    #[serde(rename = "bundleID", default, skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
    pub surface_class: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_hint: Option<String>,
    pub prefix_tail: String,
    pub accepted_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_key: Option<String>,
}

mod uppercase_uuid {
    use serde::{Deserialize as _, Deserializer, Serializer};
    use uuid::Uuid;

    pub fn serialize<S: Serializer>(value: &Uuid, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&value.to_string().to_uppercase())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Uuid, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Uuid::parse_str(&raw).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    #[serde(default)]
    pub examples: Vec<Example>,
    #[serde(default, skip_serializing_if = "PersonalizationSnapshot::is_empty")]
    pub personalization: PersonalizationSnapshot,
}

fn is_retained(example: &Example, now: DateTime<Utc>) -> bool {
    example.scope_key.as_deref().is_some_and(|k| !k.is_empty())
        && example.created_at <= now
        && now - example.created_at < Duration::days(RETENTION_DAYS)
}

fn same_bundle(a: Option<&str>, b: &str) -> bool {
    a.is_some_and(|a| !a.is_empty() && !b.is_empty() && a.eq_ignore_ascii_case(b))
}

struct RankingTerms {
    accepted_text: String,
    prefix: HashSet<String>,
    context: HashSet<String>,
}

struct LearnedExample {
    example: Example,
    terms: OnceCell<Option<RankingTerms>>,
}

impl LearnedExample {
    fn new(example: Example) -> Self {
        Self {
            example,
            terms: OnceCell::new(),
        }
    }

    fn ranking_terms(&self) -> Option<&RankingTerms> {
        self.terms
            .get_or_init(|| {
                Some(RankingTerms {
                    accepted_text: accepted_text(&self.example.accepted_text)?,
                    prefix: terms(&self.example.prefix_tail),
                    context: self
                        .example
                        .context_hint
                        .as_deref()
                        .map(terms)
                        .unwrap_or_default(),
                })
            })
            .as_ref()
    }
}

#[derive(Default)]
pub struct LearningStore {
    examples: Vec<LearnedExample>,
    booster: PersonalizationBooster,
}

impl LearningStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.examples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.examples.is_empty()
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            examples: self.examples.iter().map(|e| e.example.clone()).collect(),
            personalization: self.booster.snapshot(),
        }
    }

    pub fn merge_loaded(&mut self, snapshot: Snapshot, now: DateTime<Utc>) {
        let mut examples: Vec<_> = snapshot
            .examples
            .into_iter()
            .map(LearnedExample::new)
            .collect();
        examples.append(&mut self.examples);
        self.examples = examples;
        if self.booster.snapshot().is_empty() && !snapshot.personalization.is_empty() {
            self.booster = PersonalizationBooster::from_snapshot(snapshot.personalization);
        }
        self.trim();
        self.prune(now);
    }

    pub fn record(&mut self, place: &Place, accepted: &str, now: DateTime<Utc>) -> bool {
        let pruned = self.prune(now);
        let mut changed = pruned;
        if place.surface() != SurfaceClass::Terminal
            && let Some(cleaned) = accepted_text(accepted)
            && self.booster.record(&place.before, &cleaned, now)
        {
            changed = true;
        }
        if let (true, Some(scope), Some(accepted)) = (
            place.can_learn(),
            place.scope_key(),
            accepted_text(accepted),
        ) {
            self.examples.push(LearnedExample::new(Example {
                id: Uuid::new_v4(),
                created_at: now,
                app_name: place.app_name.clone(),
                bundle_id: Some(surface::normalized_app_id(&place.app_id)),
                surface_class: place.surface().raw_name().to_string(),
                context_hint: place.context_hint(),
                prefix_tail: prefix_tail(&place.before).unwrap_or_default(),
                accepted_text: accepted,
                scope_key: Some(scope),
            }));
            self.trim();
            changed = true;
        }
        changed
    }

    pub fn logit_boosts(
        &self,
        before: &str,
        memory_text: Option<&str>,
        now: DateTime<Utc>,
    ) -> Vec<(String, f32)> {
        let vocab = memory_vocabulary(memory_text);
        self.booster.logit_boosts(before, &vocab, now)
    }

    pub fn examples(&self, place: &Place, limit: usize, now: DateTime<Utc>) -> Vec<String> {
        let Some(scope) = place.scope_key().filter(|_| place.can_learn() && limit > 0) else {
            return Vec::new();
        };
        let app_id = surface::normalized_app_id(&place.app_id);
        let surface_class = place.surface().raw_name();
        let prefix_terms = terms(&place.before);
        let context_terms = place.context_hint().map(|h| terms(&h)).unwrap_or_default();
        let mut ranked: Vec<(usize, DateTime<Utc>, &str)> = self
            .examples
            .iter()
            .filter(|learned| {
                let e = &learned.example;
                e.scope_key.as_deref() == Some(scope.as_str())
                    && same_bundle(e.bundle_id.as_deref(), &app_id)
                    && is_retained(e, now)
            })
            .filter_map(|learned| {
                let e = &learned.example;
                let saved = learned.ranking_terms()?;
                let overlap = prefix_terms.intersection(&saved.prefix).count();
                if overlap < 2 {
                    return None;
                }
                let mut score = 8 + overlap.min(5);
                if e.surface_class == surface_class {
                    score += 3;
                }
                score += context_terms.intersection(&saved.context).count().min(4);
                if e.app_name
                    .trim()
                    .eq_ignore_ascii_case(place.app_name.trim())
                {
                    score += 2;
                }
                (score >= MINIMUM_RANK_SCORE).then_some((
                    score,
                    e.created_at,
                    saved.accepted_text.as_str(),
                ))
            })
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        let mut seen = HashSet::new();
        ranked
            .into_iter()
            .map(|(_, _, text)| text)
            .filter(|text| seen.insert(text.to_lowercase()))
            .take(limit)
            .map(str::to_string)
            .collect()
    }

    pub fn holds_ranking_terms(&self) -> bool {
        self.examples.iter().any(|e| e.terms.get().is_some())
    }

    pub fn drop_ranking_terms(&mut self) {
        for learned in &mut self.examples {
            learned.terms.take();
        }
    }

    pub fn clear(&mut self) {
        self.examples.clear();
        self.booster.reset();
    }

    pub fn prune(&mut self, now: DateTime<Utc>) -> bool {
        let before = self.examples.len();
        self.examples.retain(|e| is_retained(&e.example, now));
        let booster_pruned = self.booster.prune(now);
        self.examples.len() != before || booster_pruned
    }

    fn trim(&mut self) {
        if self.examples.len() > MAX_EXAMPLES {
            let excess = self.examples.len() - MAX_EXAMPLES;
            self.examples.drain(..excess);
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AcceptedBatch {
    place: Option<Place>,
    text: String,
}

impl AcceptedBatch {
    pub fn append(&mut self, place: &Place, accepted: &str, learn: bool) {
        if accepted.is_empty() || !learn {
            return;
        }
        if self.place.is_none() {
            self.place = Some(place.clone());
        }
        self.text.push_str(accepted);
    }

    pub fn discard(&mut self) {
        *self = Self::default();
    }

    pub fn complete(&mut self) -> Option<(Place, String)> {
        let batch = std::mem::take(self);
        batch.place.map(|place| (place, batch.text))
    }
}

fn accepted_text(text: &str) -> Option<String> {
    let cleaned = clean(text, MAX_ACCEPTED_CHARACTERS)?;
    (cleaned.chars().count() >= 3 && !looks_like_prompt_scaffolding(&cleaned)).then_some(cleaned)
}

fn prefix_tail(text: &str) -> Option<String> {
    let count = text.chars().count();
    let tail: String = text
        .chars()
        .skip(count.saturating_sub(MAX_PREFIX_CHARACTERS))
        .collect();
    clean(&tail, MAX_PREFIX_CHARACTERS)
}

fn clean(text: &str, max_characters: usize) -> Option<String> {
    let replaced: String = text
        .chars()
        .map(|c| if is_control(c) { ' ' } else { c })
        .collect();
    let collapsed = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    (!collapsed.is_empty()).then(|| collapsed.chars().take(max_characters).collect())
}

fn terms(text: &str) -> HashSet<String> {
    const SKIP: [&str; 8] = ["the", "and", "for", "that", "this", "with", "you", "your"];
    text.to_lowercase()
        .split(|c: char| !super::text::is_word_char(c))
        .filter(|w| w.chars().count() >= 3 && !SKIP.contains(w))
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(before: &str) -> Place {
        Place {
            app_name: "Firefox".into(),
            app_id: "firefox".into(),
            window_title: "Q3 plan - Google Docs — Mozilla Firefox".into(),
            url: Some("https://docs.google.com/document/d/abc123/edit?tab=t.0".into()),
            before: before.into(),
        }
    }

    #[test]
    fn only_identified_documents_have_a_scope() {
        assert!(doc("x").scope_key().is_some());
        let same = Place {
            url: Some("https://docs.google.com/document/d/abc123/".into()),
            ..doc("y")
        };
        assert_eq!(doc("x").scope_key(), same.scope_key());
        let other = Place {
            url: Some("https://docs.google.com/document/d/other/edit".into()),
            ..doc("x")
        };
        assert_ne!(doc("x").scope_key(), other.scope_key());
        for url in [
            None,
            Some("https://mail.google.com/mail/u/0"),
            Some("http://docs.google.com/document/d/abc123"),
        ] {
            let place = Place {
                url: url.map(String::from),
                ..doc("x")
            };
            assert_eq!(place.scope_key(), None, "{url:?}");
        }
        let native = Place {
            app_name: "Writer".into(),
            app_id: "soffice".into(),
            ..doc("x")
        };
        assert_eq!(native.scope_key(), None);
    }

    #[test]
    fn examples_are_ranked_by_shared_context_in_the_same_document() {
        let now = Utc::now();
        let mut store = LearningStore::new();
        let before = "The quarterly revenue review showed churn in the enterprise segment, so";
        store.record(
            &doc(before),
            " we should prioritize the retention playbook",
            now,
        );
        store.record(&doc("Unrelated grocery list"), " eggs and flour", now);
        assert!(!store.record(&doc(before), "Previously accepted completion: x", now));
        assert!(!store.record(&doc(before), "ok", now));
        assert_eq!(store.len(), 2);
        let examples = store.examples(&doc("For the enterprise segment the revenue churn"), 3, now);
        assert_eq!(examples, ["we should prioritize the retention playbook"]);
        let other = Place {
            url: Some("https://docs.google.com/document/d/other/edit".into()),
            ..doc("For the enterprise segment the revenue churn")
        };
        assert!(store.examples(&other, 3, now).is_empty());
        assert!(
            store
                .examples(
                    &doc("enterprise revenue churn"),
                    3,
                    now + Duration::days(RETENTION_DAYS)
                )
                .is_empty()
        );
        store.record(&doc(before), " again", now);
        store.clear();
        assert!(store.is_empty());
    }

    #[test]
    fn the_macs_encoding_reads_and_writes_back_the_same() {
        let json = r#"{"examples":[{"id":"E621E1F8-C36C-495A-93FC-0C247A3E6E5F","createdAt":815000000.5,"appName":"Firefox","bundleID":"firefox","surfaceClass":"browser","contextHint":"Topic: Q3 plan","prefixTail":"we should","acceptedText":"prioritize retention","scopeKey":"abc"},{"id":"16FD2706-8BAF-433B-82EB-8C7FADA847DA","createdAt":815000001.25,"appName":"Word","surfaceClass":"other","prefixTail":"","acceptedText":"thanks"}]}"#;
        let snapshot: Snapshot = serde_json::from_str(json).unwrap();
        assert_eq!(snapshot.examples[0].bundle_id.as_deref(), Some("firefox"));
        assert_eq!(snapshot.examples[0].created_at.timestamp(), 1_793_307_200);
        assert_eq!(snapshot.examples[1].scope_key, None);
        assert_eq!(serde_json::to_string(&snapshot).unwrap(), json);
    }

    #[test]
    fn expired_and_future_examples_go_when_loaded() {
        let now = Utc::now();
        let example = |created_at| Example {
            id: Uuid::new_v4(),
            created_at,
            app_name: "Firefox".into(),
            bundle_id: Some("firefox".into()),
            surface_class: "browser".into(),
            context_hint: None,
            prefix_tail: "a b c".into(),
            accepted_text: "kept text".into(),
            scope_key: Some("k".into()),
        };
        let mut store = LearningStore::new();
        store.merge_loaded(
            Snapshot {
                examples: vec![
                    example(now),
                    example(now - Duration::days(RETENTION_DAYS)),
                    example(now + Duration::hours(1)),
                ],
                ..Snapshot::default()
            },
            now,
        );
        assert_eq!(store.len(), 1);
    }

    #[test]
    fn the_store_keeps_the_newest_five_hundred() {
        let now = Utc::now();
        let mut store = LearningStore::new();
        for index in 0..510 {
            assert!(store.record(&doc("x"), &format!("number {index}"), now));
        }
        assert_eq!(store.len(), MAX_EXAMPLES);
        assert_eq!(store.snapshot().examples[0].accepted_text, "number 10");
    }

    fn read(store: &LearningStore) -> Vec<bool> {
        store
            .examples
            .iter()
            .map(|e| e.terms.get().is_some())
            .collect()
    }

    #[test]
    fn saved_text_is_read_once_and_its_terms_go_with_it() {
        let now = Utc::now();
        let before = "renewal contract review";
        let mut store = LearningStore::new();
        store.record(&doc(before), "the first numbers", now - Duration::days(29));
        store.record(&doc(before), "the second numbers", now);
        assert_eq!(read(&store), [false, false]);
        let other = Place {
            url: Some("https://docs.google.com/document/d/other/edit".into()),
            ..doc(before)
        };
        assert!(store.examples(&other, 5, now).is_empty());
        assert_eq!(read(&store), [false, false]);
        assert_eq!(store.examples(&doc(before), 5, now).len(), 2);
        assert_eq!(read(&store), [true, true]);
        store.record(&doc(before), "the third numbers", now);
        assert_eq!(read(&store), [true, true, false]);

        let saved = serde_json::to_string(&store.snapshot().examples[0]).unwrap();
        let fields: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&saved).unwrap();
        assert_eq!(fields.len(), 9);

        assert!(store.prune(now + Duration::days(2)));
        assert_eq!(read(&store), [true, false]);
        store.drop_ranking_terms();
        assert_eq!(read(&store), [false, false]);
        assert_eq!(store.examples(&doc(before), 5, now).len(), 2);
        for index in 0..MAX_EXAMPLES - 1 {
            store.record(&doc(before), &format!("number {index}"), now);
        }
        assert_eq!(store.len(), MAX_EXAMPLES);
        assert_eq!(read(&store).iter().filter(|read| **read).count(), 1);
        store.clear();
        assert!(read(&store).is_empty());
    }

    #[test]
    fn ranking_matches_reading_every_example_again() {
        const WORDS: [&str; 20] = [
            "renewal",
            "Contract",
            "the",
            "ok",
            "договор",
            "Обнова",
            "čćžšđ",
            "CAFÉ",
            "cafe\u{301}",
            "straße",
            "İstanbul",
            "会议记录",
            "明日の予定",
            "회의록",
            "👩‍👩‍👧‍👦",
            "🇲🇪🇲🇪",
            "a1b2",
            "٣٤٥",
            "\u{0}tab\t",
            "On the clipboard:",
        ];
        let mut state = 42_u64;
        let mut next = |below: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 33) as usize % below
        };
        let mut text = |longest: usize| {
            let separator = [" ", ", ", "\n", ""][next(4)];
            let words: Vec<_> = (0..next(longest + 1))
                .map(|_| WORDS[next(WORDS.len())])
                .collect();
            words.join(separator)
        };
        let now = Utc::now();
        let mut found = 0;
        for _ in 0..40 {
            let examples: Vec<Example> = (0..40)
                .map(|index| Example {
                    id: Uuid::new_v4(),
                    created_at: now - Duration::minutes(index),
                    app_name: ["Firefox", " firefox ", "Other"][index as usize % 3].into(),
                    bundle_id: Some("firefox".into()),
                    surface_class: ["browser", "other"][index as usize % 2].into(),
                    context_hint: (index % 4 > 0).then(|| text(8)),
                    prefix_tail: text(20),
                    accepted_text: text(6),
                    scope_key: doc("").scope_key(),
                })
                .collect();
            let mut store = LearningStore::new();
            store.merge_loaded(
                Snapshot {
                    examples: examples.clone(),
                    ..Snapshot::default()
                },
                now,
            );
            for _ in 0..5 {
                let place = Place {
                    window_title: text(5),
                    ..doc(&text(30))
                };
                let expected = rank_rereading(&examples, &place, 5);
                assert_eq!(store.examples(&place, 5, now), expected);
                found += expected.len();
            }
        }
        assert!(found > 200, "{found}");
    }

    fn rank_rereading(examples: &[Example], place: &Place, limit: usize) -> Vec<String> {
        let prefix_terms = terms(&place.before);
        let context_terms = place.context_hint().map(|h| terms(&h)).unwrap_or_default();
        let mut ranked: Vec<(usize, DateTime<Utc>, String)> = examples
            .iter()
            .filter_map(|e| {
                let text = accepted_text(&e.accepted_text)?;
                let overlap = prefix_terms.intersection(&terms(&e.prefix_tail)).count();
                if overlap < 2 {
                    return None;
                }
                let mut score = 8 + overlap.min(5);
                if e.surface_class == "browser" {
                    score += 3;
                }
                if let Some(hint) = &e.context_hint {
                    score += context_terms.intersection(&terms(hint)).count().min(4);
                }
                if e.app_name.trim().eq_ignore_ascii_case(&place.app_name) {
                    score += 2;
                }
                Some((score, e.created_at, text))
            })
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
        let mut seen = HashSet::new();
        ranked
            .into_iter()
            .map(|(_, _, text)| text)
            .filter(|text| seen.insert(text.to_lowercase()))
            .take(limit)
            .collect()
    }

    #[test]
    fn a_batch_learns_once_and_only_when_allowed() {
        let mut batch = AcceptedBatch::default();
        batch.append(&doc("x"), " up", true);
        batch.append(&doc("x y"), " on", true);
        assert_eq!(batch.complete(), Some((doc("x"), " up on".to_string())));
        assert_eq!(batch.complete(), None);
        batch.append(&doc("x"), " up", false);
        assert_eq!(batch.complete(), None);
        batch.append(&doc("x"), " up", true);
        batch.discard();
        assert_eq!(batch.complete(), None);
    }
}
