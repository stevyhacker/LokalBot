use std::collections::{HashMap, VecDeque};

use lokalbot_infer_core::{AnchorId, AnchorKey, PREFILL_CHUNK_TOKENS};

pub(crate) const SLOTS: usize = 2;
const MAX_TOTAL_BYTES: u64 = 256 * 1_048_576;
const RECENT_PROMPTS: usize = 4;
const MIN_TOKENS: usize = 256;
const BLOCK_TOKENS: usize = 64;
const SPLIT_TOKENS: usize = PREFILL_CHUNK_TOKENS as usize;

#[derive(Default)]
pub(crate) struct RecentPrompts {
    model: Option<String>,
    anchors: VecDeque<AnchorId>,
}

impl RecentPrompts {
    pub(crate) fn is_current(&self, model: &str) -> bool {
        self.model.as_deref() == Some(model)
    }

    pub(crate) fn select_model(&mut self, model: &str) -> Option<String> {
        if self.is_current(model) {
            return None;
        }
        self.anchors.clear();
        self.model.replace(model.to_owned())
    }

    pub(crate) fn forget_model(&mut self, model: &str) {
        if self.is_current(model) {
            *self = Self::default();
        }
    }

    pub(crate) fn remember(&mut self, id: AnchorId) {
        self.anchors.retain(|&seen| seen != id);
        if self.anchors.len() >= RECENT_PROMPTS {
            self.anchors.pop_front();
        }
        self.anchors.push_back(id);
    }

    pub(crate) fn boundary(
        &self,
        tokens: &HashMap<AnchorId, Vec<i32>>,
        system: &[i32],
        user_end: usize,
        exact_splits: bool,
    ) -> Option<usize> {
        let shared = self
            .anchors
            .iter()
            .filter_map(|id| tokens.get(id))
            .map(|seen| common_len(seen, system))
            .filter(|&len| len >= MIN_TOKENS)
            .max();
        shared
            .into_iter()
            .chain([system.len()])
            .find_map(|len| last_boundary(len, user_end, exact_splits))
    }
}

fn last_boundary(len: usize, user_end: usize, exact_splits: bool) -> Option<usize> {
    (MIN_TOKENS.div_ceil(BLOCK_TOKENS)..=len / BLOCK_TOKENS)
        .rev()
        .map(|blocks| blocks * BLOCK_TOKENS)
        .find(|&end| keeps_other_splits(end, user_end, exact_splits))
}

pub(crate) fn max_snapshot_bytes(anchor_budget: u64) -> u64 {
    MAX_TOTAL_BYTES.min(anchor_budget / 2) / SLOTS as u64
}

pub(crate) fn next_split(cursor: usize) -> usize {
    (cursor / SPLIT_TOKENS + 1) * SPLIT_TOKENS
}

pub(crate) fn keeps_other_splits(end: usize, user_end: usize, exact_splits: bool) -> bool {
    if end.is_multiple_of(SPLIT_TOKENS) {
        end <= user_end
    } else {
        exact_splits && next_split(end).min(user_end) >= end + BLOCK_TOKENS
    }
}

pub(crate) fn key(model: &str, slot: usize) -> AnchorKey {
    AnchorKey {
        model_hash: model.to_owned(),
        prefix_key: format!("system:{slot}"),
    }
}

fn common_len(a: &[i32], b: &[i32]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use lokalbot_infer_core::MemoryPlatform;
    use lokalbot_infer_ggml::{ComputeKind, GgmlBackend, HardwareProfile, InMemoryGgmlExecutor};
    use lokalbot_infer_ipc::IpcHandler as _;
    use lokalbot_infer_proto::{ChatMessage, InferFlags, InferRequest, Priority, Role};

    use super::*;
    use crate::UnifiedEngine;

    type Engine = UnifiedEngine<GgmlBackend<InMemoryGgmlExecutor>>;

    fn engine(executor: InMemoryGgmlExecutor, memory_mib: u64) -> Engine {
        let hardware = HardwareProfile {
            compute: ComputeKind::Cpu,
            ..HardwareProfile::metal("CPU", memory_mib)
        };
        engine_on(hardware, executor, memory_mib)
    }

    fn engine_on(
        hardware: HardwareProfile,
        executor: InMemoryGgmlExecutor,
        memory_mib: u64,
    ) -> Engine {
        UnifiedEngine::new(
            GgmlBackend::new(hardware, executor),
            MemoryPlatform::MacOsUnified,
            memory_mib * 1_048_576,
        )
        .unwrap()
    }

    fn hybrid() -> InMemoryGgmlExecutor {
        let mut executor = InMemoryGgmlExecutor::default();
        executor.reject_partial_truncate = true;
        executor
    }

    struct Ask<'a> {
        model: &'a str,
        key: &'a str,
        system: &'a str,
        user: String,
    }

    impl<'a> Ask<'a> {
        fn new(key: &'a str, system: &'a str, words: usize) -> Self {
            Self {
                model: "qwen3.5",
                key,
                system,
                user: format!("{}\n\n{key}", "history ".repeat(words)),
            }
        }

        fn run(self, engine: &Engine) -> (usize, Vec<(u32, u32)>) {
            let ranges = |e: &Engine| e.with_backend_ref(|b| b.executor().prefill_ranges.clone());
            let before = ranges(engine).len();
            let mut cached = 0;
            engine
                .submit(
                    InferRequest {
                        role: Role::Think,
                        priority: Priority::Interactive,
                        model_id: self.model.into(),
                        model_path: format!("/models/{}.gguf", self.model),
                        shared_prefix_bytes: (self.user.len() - self.key.len()) as u32,
                        messages: vec![
                            ChatMessage {
                                role: "system".into(),
                                content: self.system.into(),
                            },
                            ChatMessage {
                                role: "user".into(),
                                content: self.user,
                            },
                        ],
                        shared_prefix_key: Some(self.key.into()),
                        max_answer_tokens: 4,
                        flags: InferFlags(InferFlags::USER_PREFIX_BYTES),
                        ..Default::default()
                    },
                    &mut |event| cached = cached.max(event.stats.cached_tokens as usize),
                )
                .unwrap();
            (cached, ranges(engine)[before..].to_vec())
        }
    }

    fn system(words: usize, rest: &str) -> String {
        format!("{}{}", "rule ".repeat(words), rest.repeat(200))
    }

    fn splits(ranges: &[(u32, u32)]) -> Vec<u32> {
        ranges.iter().map(|(_, end)| *end).collect()
    }

    #[test]
    fn follow_up_skips_the_system_prompt_and_keeps_every_later_split() {
        for (rules, user_words) in [(300, 40), (1_700, 60), (1_700, 5_000), (2_100, 700)] {
            let system = system(rules, "memory ");
            let warm = engine(hybrid(), 24_576);
            let (first, ranges) = Ask::new("one", &system, user_words).run(&warm);
            assert_eq!(first, 0);
            let (cached, follow_up) = Ask::new("two", &system, user_words * 2).run(&warm);
            assert!(cached > rules + 200 - 3 * BLOCK_TOKENS, "{cached}");
            assert_eq!(follow_up[0].0 as usize, cached);

            let mut today = vec![0];
            today.extend(
                splits(&ranges)
                    .iter()
                    .filter(|&&end| end as usize != cached),
            );
            let short = today
                .windows(2)
                .filter(|w| w[1] - w[0] != PREFILL_CHUNK_TOKENS);
            assert!(short.count() <= 2, "{today:?}");

            let cold = engine(hybrid(), 24_576);
            let mut later = splits(&Ask::new("two", &system, user_words * 2).run(&cold).1);
            later.retain(|&end| end as usize > cached);
            assert_eq!(splits(&follow_up), later);
        }
    }

    #[test]
    fn inexact_backends_reuse_only_an_existing_split() {
        let engine = engine_on(HardwareProfile::metal("GPU", 24_576), hybrid(), 24_576);
        let short = system(1_700, "memory ");
        let (_, today) = Ask::new("one", &short, 80).run(&engine);
        assert_eq!(today.len(), 2);
        let (cached, again) = Ask::new("two", &short, 80).run(&engine);
        assert_eq!((cached, again), (0, today));
        let long = system(2_300, "memory ");
        let (_, today) = Ask::new("three", &long, 80).run(&engine);
        assert_eq!(today[0], (0, 2_048));
        let (cached, again) = Ask::new("four", &long, 80).run(&engine);
        assert_eq!((cached, again), (2_048, today[1..].to_vec()));
    }

    #[test]
    fn a_shared_snapshot_cannot_displace_the_question_key_at_the_same_boundary() {
        let engine = engine_on(HardwareProfile::metal("GPU", 24_576), hybrid(), 24_576);
        let system = "rule ".repeat(SPLIT_TOKENS);
        Ask::new("long", &system, 100).run(&engine);
        assert_eq!(engine.with_backend_ref(|b| b.anchor_count()), 2);
        Ask::new("short", &system, 4).run(&engine);
        assert_eq!(engine.with_backend_ref(|b| b.anchor_count()), 3);
        for word in ["a ", "different "] {
            Ask::new(word, &word.repeat(SPLIT_TOKENS), 100).run(&engine);
        }
        let (cached, _) = Ask::new("short", &system, 4).run(&engine);
        assert_eq!(cached, SPLIT_TOKENS);
    }

    #[test]
    fn a_changed_system_prompt_reuses_only_the_text_both_contain() {
        let engine = engine(hybrid(), 24_576);
        let [one, two, three] =
            ["memory ", "personal ", "calendars "].map(|rest| system(1_000, rest));
        assert_eq!(Ask::new("one", &one, 80).run(&engine).0, 0);
        assert_eq!(Ask::new("two", &two, 80).run(&engine).0, 0);
        assert_eq!(Ask::new("three", &three, 80).run(&engine).0, 960);
        assert_eq!(Ask::new("four", &three, 80).run(&engine).0, 960);
        assert_eq!(Ask::new("five", &three, 80).run(&engine).0, 1_152);
        let edited = one.replacen("rule", "changed", 1);
        assert_eq!(Ask::new("six", &edited, 80).run(&engine).0, 0);
    }

    #[test]
    fn a_failed_restore_reads_the_whole_prompt_and_drops_the_snapshot() {
        let executor = hybrid();
        let fail: Arc<AtomicBool> = Arc::clone(&executor.fail_restores);
        let engine = engine(executor, 24_576);
        let system = system(1_000, "memory ");
        let (_, today) = Ask::new("one", &system, 80).run(&engine);
        fail.store(true, Ordering::Release);
        let (cached, ranges) = Ask::new("two", &system, 80).run(&engine);
        assert_eq!((cached, splits(&ranges)), (0, splits(&today)));
        fail.store(false, Ordering::Release);
        assert!(Ask::new("three", &system, 80).run(&engine).0 > 1_000);
    }

    #[test]
    fn snapshots_are_capped_and_leave_with_their_model() {
        let engine = engine(hybrid(), 1_024);
        for rest in ["a ", "bb ", "ccc ", "dddd ", "eeeee "] {
            let system = rest.repeat(700);
            Ask::new("same", &system, 80).run(&engine);
        }
        assert_eq!(engine.with_backend_ref(|b| b.anchor_count()), SLOTS + 1);
        let system = "eeeee ".repeat(700);
        Ask {
            model: "qwen3.5-other",
            ..Ask::new("other", &system, 80)
        }
        .run(&engine);
        assert_eq!(engine.loaded_models(), vec!["qwen3.5-other".to_owned()]);
        assert_eq!(engine.with_backend_ref(|b| b.anchor_count()), 2);
        assert_eq!(Ask::new("back", &system, 80).run(&engine).0, 0);
    }

    #[test]
    fn evicting_a_prompt_also_forgets_its_shared_boundary() {
        let mut recent = RecentPrompts::default();
        let system = vec![1; 1_200];
        let id = AnchorId(7);
        let mut anchors = HashMap::from([(id, system[..1_000].to_vec())]);
        recent.remember(id);
        assert_eq!(recent.boundary(&anchors, &system, 1_280, true), Some(960));
        anchors.remove(&id);
        assert_eq!(recent.boundary(&anchors, &system, 1_280, true), Some(1_152));
    }

    #[test]
    fn switching_models_drops_system_snapshots_even_when_both_models_fit() {
        let engine = engine(hybrid(), 24_576);
        let system = system(1_000, "memory ");
        let different = "different ".repeat(1_200);
        for model in ["qwen3.5", "qwen3.5-other"] {
            for (key, prompt) in [("first", &system), ("second", &different)] {
                let (cached, _) = Ask {
                    model,
                    ..Ask::new(key, prompt, 80)
                }
                .run(&engine);
                assert_eq!(cached, 0);
            }
        }
        assert_eq!(engine.loaded_models().len(), 2);
        assert_eq!(engine.with_backend_ref(|b| b.anchor_count()), 4 + SLOTS);
        assert_eq!(Ask::new("back", &system, 90).run(&engine).0, 0);
    }

    #[test]
    fn models_that_can_truncate_save_no_system_snapshot() {
        let engine = engine(InMemoryGgmlExecutor::default(), 24_576);
        let system = system(1_000, "memory ");
        Ask::new("one", &system, 80).run(&engine);
        assert!(Ask::new("two", &system, 90).run(&engine).0 > 1_200);
        assert_eq!(engine.with_backend_ref(|b| b.anchor_count()), 0);
    }

    #[test]
    fn a_boundary_never_leaves_a_short_batch_or_moves_a_later_split() {
        let anchors = HashMap::new();
        for system in (200..5_000).step_by(7) {
            for extra in [0, 13, 31, 32, 64, 65, 700] {
                let user_end = (system + extra) / 32 * 32;
                let tokens = vec![1; system];
                let boundary =
                    |exact| RecentPrompts::default().boundary(&anchors, &tokens, user_end, exact);
                assert_eq!(
                    boundary(false),
                    (system >= SPLIT_TOKENS).then(|| system - system % SPLIT_TOKENS)
                );
                let Some(end) = boundary(true) else {
                    assert!(system < MIN_TOKENS + 2 * BLOCK_TOKENS);
                    continue;
                };
                assert!(end.is_multiple_of(BLOCK_TOKENS) && end <= system);
                assert!(system - end < 3 * BLOCK_TOKENS);
                assert!(
                    end.is_multiple_of(SPLIT_TOKENS)
                        || next_split(end).min(user_end) >= end + BLOCK_TOKENS
                );
            }
        }
    }
}
