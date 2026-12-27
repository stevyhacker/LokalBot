use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lokalbot_infer_proto::{InferRequest, Priority, Role};
use serde::{Deserialize, Serialize};

use crate::backend::SlotId;

pub const PREFILL_CHUNK_TOKENS: u32 = 2_048;
pub const INTERACTIVE_PIN_MIN_TOKENS: u32 = 2_048;
pub const INTERACTIVE_PIN_TTL_SECS: u64 = 600;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WorkPhase {
    Prefill,
    Decode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SlotKind {
    Interactive = 0,
    Processing = 1,
    Autocomplete = 2,
}

pub const AUTOCOMPLETE_HISTORY: [SlotId; 2] = [SlotId(3), SlotId(4)];

impl SlotKind {
    pub fn slot_id(self) -> SlotId {
        SlotId(self as u16)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotState {
    pub slot_id: SlotId,
    pub kind: SlotKind,
    pub active_request: Option<u64>,
    pub conversation_id: Option<String>,
    pub cached_tokens: u32,
    pub last_used_epoch_secs: u64,
}

impl SlotState {
    pub fn is_conversation_pinned(&self, now_epoch_secs: u64) -> bool {
        self.kind == SlotKind::Interactive
            && self.conversation_id.is_some()
            && self.cached_tokens >= INTERACTIVE_PIN_MIN_TOKENS
            && now_epoch_secs.saturating_sub(self.last_used_epoch_secs) <= INTERACTIVE_PIN_TTL_SECS
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TentativeAdvance {
    pub base_position: u32,
    pub candidate_tokens: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SequenceCheckpoint {
    pub committed_position: u32,
    pub accepted_tokens: Vec<i32>,
    pub shared_span_id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SequenceState {
    pub request_id: u64,
    pub committed_position: u32,
    pub accepted_tokens: Vec<i32>,
    pub tentative: Option<TentativeAdvance>,
    pub physical_evicted: bool,
    pub shared_span_id: u64,
}

impl SequenceState {
    pub fn new(request_id: u64, shared_span_id: u64) -> Self {
        Self {
            request_id,
            committed_position: 0,
            accepted_tokens: Vec::new(),
            tentative: None,
            physical_evicted: false,
            shared_span_id,
        }
    }

    pub fn begin_tentative(&mut self, candidate_tokens: u32) -> Result<(), &'static str> {
        if self.tentative.is_some() {
            return Err("sequence already has an unresolved tentative advance");
        }
        self.tentative = Some(TentativeAdvance {
            base_position: self.committed_position,
            candidate_tokens,
        });
        Ok(())
    }

    pub fn commit_tentative(&mut self, accepted: &[i32]) -> Result<(), &'static str> {
        let Some(pending) = self.tentative.take() else {
            return Err("no tentative advance to commit");
        };
        if accepted.len() > pending.candidate_tokens as usize {
            self.tentative = Some(pending);
            return Err("committed tokens exceed tentative advance");
        }
        self.committed_position = self
            .committed_position
            .saturating_add(accepted.len() as u32);
        self.accepted_tokens.extend_from_slice(accepted);
        self.physical_evicted = false;
        Ok(())
    }

    pub fn reject_tentative(&mut self) {
        self.tentative = None;
    }

    pub fn checkpoint(&self) -> Result<SequenceCheckpoint, &'static str> {
        if self.tentative.is_some() {
            return Err("cannot checkpoint unresolved tentative advance");
        }
        Ok(SequenceCheckpoint {
            committed_position: self.committed_position,
            accepted_tokens: self.accepted_tokens.clone(),
            shared_span_id: self.shared_span_id,
        })
    }

    pub fn fork_from(checkpoint: &SequenceCheckpoint, new_request_id: u64) -> Self {
        Self {
            request_id: new_request_id,
            committed_position: checkpoint.committed_position,
            accepted_tokens: checkpoint.accepted_tokens.clone(),
            tentative: None,
            physical_evicted: false,
            shared_span_id: checkpoint.shared_span_id,
        }
    }

    pub fn mark_physically_evicted(&mut self) {
        self.tentative = None;
        self.physical_evicted = true;
    }

    pub fn replay_tokens_needed(&self) -> u32 {
        if self.physical_evicted {
            self.committed_position
        } else {
            0
        }
    }
}

#[derive(Clone, Debug)]
pub struct DecodeDebtFairness {
    decode_share: f64,
    decode_debt_ns: f64,
    contended: bool,
}

impl DecodeDebtFairness {
    pub fn new(decode_share: f64) -> Self {
        let clamped = decode_share.clamp(0.05, 0.95);
        Self {
            decode_share: clamped,
            decode_debt_ns: 0.0,
            contended: false,
        }
    }

    pub fn decode_owed_ratio(&self) -> f64 {
        self.decode_share / (1.0 - self.decode_share)
    }

    pub fn debt_ns(&self) -> f64 {
        self.decode_debt_ns
    }

    pub fn choose_phase(&mut self, decode_ready: bool, prefill_ready: bool) -> Option<WorkPhase> {
        let contended = decode_ready && prefill_ready;
        if !contended || !self.contended {
            self.decode_debt_ns = 0.0;
        }
        self.contended = contended;
        match (decode_ready, prefill_ready) {
            (false, false) => None,
            (true, false) => Some(WorkPhase::Decode),
            (false, true) => Some(WorkPhase::Prefill),
            (true, true) => {
                if self.decode_debt_ns >= 0.0 {
                    Some(WorkPhase::Decode)
                } else {
                    Some(WorkPhase::Prefill)
                }
            }
        }
    }

    pub fn record_completion(&mut self, phase: WorkPhase, elapsed_ns: u64, was_contended: bool) {
        if !was_contended {
            self.decode_debt_ns = 0.0;
            return;
        }
        let elapsed = elapsed_ns as f64;
        match phase {
            WorkPhase::Prefill => {
                self.decode_debt_ns += elapsed * self.decode_owed_ratio();
            }
            WorkPhase::Decode => {
                self.decode_debt_ns -= elapsed;
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct QueuedRequest {
    pub request: InferRequest,
    pub abort_flag: Arc<AtomicBool>,
}

pub struct PriorityScheduler {
    lanes: [VecDeque<QueuedRequest>; 4],
    abort_flags: HashMap<u64, Arc<AtomicBool>>,
    active_priority: Option<Priority>,
    active_phase: Option<WorkPhase>,
    yield_requested: Arc<AtomicBool>,
    fairness: DecodeDebtFairness,
    slots: [SlotState; 3],
}

impl Default for PriorityScheduler {
    fn default() -> Self {
        Self::new(0.7)
    }
}

impl PriorityScheduler {
    pub fn new(decode_share: f64) -> Self {
        Self {
            lanes: std::array::from_fn(|_| VecDeque::new()),
            abort_flags: HashMap::new(),
            active_priority: None,
            active_phase: None,
            yield_requested: Arc::new(AtomicBool::new(false)),
            fairness: DecodeDebtFairness::new(decode_share),
            slots: [
                SlotState {
                    slot_id: SlotKind::Interactive.slot_id(),
                    kind: SlotKind::Interactive,
                    active_request: None,
                    conversation_id: None,
                    cached_tokens: 0,
                    last_used_epoch_secs: 0,
                },
                SlotState {
                    slot_id: SlotKind::Processing.slot_id(),
                    kind: SlotKind::Processing,
                    active_request: None,
                    conversation_id: None,
                    cached_tokens: 0,
                    last_used_epoch_secs: 0,
                },
                SlotState {
                    slot_id: SlotKind::Autocomplete.slot_id(),
                    kind: SlotKind::Autocomplete,
                    active_request: None,
                    conversation_id: None,
                    cached_tokens: 0,
                    last_used_epoch_secs: 0,
                },
            ],
        }
    }

    pub fn yield_signal(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.yield_requested)
    }

    pub fn fairness(&self) -> &DecodeDebtFairness {
        &self.fairness
    }

    pub fn fairness_mut(&mut self) -> &mut DecodeDebtFairness {
        &mut self.fairness
    }

    pub fn submit(&mut self, request: InferRequest) -> Arc<AtomicBool> {
        let abort_flag = Arc::new(AtomicBool::new(false));
        let priority = request.priority;
        let id = request.request_id;
        self.abort_flags.insert(id, Arc::clone(&abort_flag));
        self.lanes[priority.lane_index()].push_back(QueuedRequest {
            request,
            abort_flag: Arc::clone(&abort_flag),
        });
        if let Some(running) = self.active_priority
            && self.active_phase == Some(WorkPhase::Prefill)
            && priority.triggers_prefill_yield(running)
        {
            self.yield_requested.store(true, Ordering::Release);
        }
        abort_flag
    }

    pub fn abort(&mut self, request_id: u64) -> bool {
        let Some(flag) = self.abort_flags.get(&request_id) else {
            return false;
        };
        flag.store(true, Ordering::Release);
        for lane in &mut self.lanes {
            lane.retain(|item| item.request.request_id != request_id);
        }
        true
    }

    pub fn begin_active(&mut self, priority: Priority, phase: WorkPhase) {
        self.active_priority = Some(priority);
        self.active_phase = Some(phase);
        self.yield_requested.store(false, Ordering::Release);
    }

    pub fn finish_active(&mut self, request_id: u64) {
        self.active_priority = None;
        self.active_phase = None;
        self.yield_requested.store(false, Ordering::Release);
        self.abort_flags.remove(&request_id);
        for slot in &mut self.slots {
            if slot.active_request == Some(request_id) {
                slot.active_request = None;
            }
        }
    }

    pub fn next_dispatch(&mut self) -> Option<QueuedRequest> {
        for lane in &mut self.lanes {
            while let Some(item) = lane.pop_front() {
                if !item.abort_flag.load(Ordering::Acquire) {
                    return Some(item);
                }
                self.abort_flags.remove(&item.request.request_id);
            }
        }
        None
    }

    pub fn pending_count(&self) -> usize {
        self.lanes.iter().map(VecDeque::len).sum()
    }

    pub fn allocate_slot(
        &mut self,
        request_id: u64,
        role: Role,
        priority: Priority,
        conversation_id: Option<&str>,
        cached_tokens: u32,
        now_epoch_secs: u64,
    ) -> SlotId {
        let interactive = &self.slots[SlotKind::Interactive as usize];
        let processing = &self.slots[SlotKind::Processing as usize];
        let can_borrow_interactive = processing.active_request.is_some()
            && interactive.active_request.is_none()
            && !interactive.is_conversation_pinned(now_epoch_secs);
        let can_borrow_processing = priority == Priority::Interactive
            && interactive.active_request.is_some()
            && processing.active_request.is_none();
        let target_index = if role == Role::Autocomplete || priority == Priority::Autocomplete {
            SlotKind::Autocomplete as usize
        } else if can_borrow_processing {
            SlotKind::Processing as usize
        } else if priority == Priority::Interactive || can_borrow_interactive {
            SlotKind::Interactive as usize
        } else {
            SlotKind::Processing as usize
        };
        let slot_id = self.slots[target_index].slot_id;
        self.allocate_specific_slot(
            slot_id,
            request_id,
            conversation_id,
            cached_tokens,
            now_epoch_secs,
        )
    }

    pub fn allocate_specific_slot(
        &mut self,
        slot_id: SlotId,
        request_id: u64,
        conversation_id: Option<&str>,
        cached_tokens: u32,
        now_epoch_secs: u64,
    ) -> SlotId {
        let target_index = usize::from(slot_id.0).min(self.slots.len().saturating_sub(1));
        let slot = &mut self.slots[target_index];
        slot.active_request = Some(request_id);
        if let Some(conv) = conversation_id {
            slot.conversation_id = Some(conv.to_string());
        }
        slot.cached_tokens = cached_tokens;
        slot.last_used_epoch_secs = now_epoch_secs;
        slot.slot_id
    }

    pub fn release_slot(&mut self, request_id: u64) {
        for slot in &mut self.slots {
            if slot.active_request == Some(request_id) {
                slot.active_request = None;
            }
        }
    }

    pub fn clear_cached_tokens(&mut self, slot_id: SlotId) {
        for slot in &mut self.slots {
            if slot.slot_id == slot_id {
                slot.cached_tokens = 0;
                slot.conversation_id = None;
            }
        }
    }

    pub fn slot(&self, kind: SlotKind) -> &SlotState {
        &self.slots[kind as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lokalbot_infer_proto::{GrammarSpec, InferFlags, SamplingParams, ThinkingMode};

    fn make_request(id: u64, role: Role, priority: Priority) -> InferRequest {
        InferRequest {
            request_id: id,
            role,
            priority,
            model_id: "qwen4-35b-a3b".into(),
            model_path: "/models/qwen4.gguf".into(),
            projector_path: None,
            prompt: "hello".into(),
            messages: Vec::new(),
            conversation_id: None,
            shared_prefix_key: None,
            shared_prefix_bytes: 0,
            grammar: GrammarSpec::default(),
            max_answer_tokens: 256,
            thinking_mode: ThinkingMode::HardOff,
            sampling: SamplingParams::default(),
            flags: InferFlags::default(),
            ..Default::default()
        }
    }

    #[test]
    fn dispatches_strictly_by_priority_and_cancels_instantly() {
        let mut scheduler = PriorityScheduler::default();
        scheduler.submit(make_request(1, Role::Think, Priority::Background));
        let canceled_flag = scheduler.submit(make_request(2, Role::Think, Priority::Interactive));
        scheduler.submit(make_request(3, Role::Autocomplete, Priority::Autocomplete));
        scheduler.submit(make_request(4, Role::Think, Priority::Processing));

        assert!(scheduler.abort(2));
        assert!(canceled_flag.load(Ordering::Acquire));

        let order: Vec<u64> = std::iter::from_fn(|| scheduler.next_dispatch())
            .map(|q| q.request.request_id)
            .collect();
        assert_eq!(order, [3, 4, 1]);
    }

    #[test]
    fn interactive_arrival_triggers_cooperative_prefill_yield() {
        let mut scheduler = PriorityScheduler::default();
        let signal = scheduler.yield_signal();
        scheduler.begin_active(Priority::Processing, WorkPhase::Prefill);
        assert!(!signal.load(Ordering::Acquire));

        scheduler.submit(make_request(10, Role::Think, Priority::Background));
        assert!(!signal.load(Ordering::Acquire));

        scheduler.submit(make_request(11, Role::Think, Priority::Interactive));
        assert!(signal.load(Ordering::Acquire));
    }

    #[test]
    fn pinned_interactive_slot_is_never_evicted_by_background_work() {
        let mut scheduler = PriorityScheduler::default();
        let s0 = scheduler.allocate_slot(
            1,
            Role::Think,
            Priority::Interactive,
            Some("chat-42"),
            4_096,
            1_000,
        );
        assert_eq!(s0, SlotKind::Interactive.slot_id());
        scheduler.finish_active(1);
        assert!(
            scheduler
                .slot(SlotKind::Interactive)
                .is_conversation_pinned(1_200)
        );

        let bg = scheduler.allocate_slot(2, Role::Think, Priority::Background, None, 8_192, 1_200);
        assert_eq!(bg, SlotKind::Processing.slot_id());
        assert_eq!(
            scheduler
                .slot(SlotKind::Interactive)
                .conversation_id
                .as_deref(),
            Some("chat-42")
        );

        let ac = scheduler.allocate_slot(
            3,
            Role::Autocomplete,
            Priority::Autocomplete,
            None,
            512,
            1_205,
        );
        assert_eq!(ac, SlotKind::Autocomplete.slot_id());

        let bg_while_pinned =
            scheduler.allocate_slot(4, Role::Think, Priority::Processing, None, 1_024, 1_210);
        assert_eq!(bg_while_pinned, SlotKind::Processing.slot_id());

        let bg_after_ttl =
            scheduler.allocate_slot(5, Role::Think, Priority::Processing, None, 1_024, 2_000);
        assert_eq!(bg_after_ttl, SlotKind::Interactive.slot_id());
    }

    #[test]
    fn decode_debt_fairness_balances_prefill_and_decode_under_contention() {
        let mut fairness = DecodeDebtFairness::new(0.75);
        assert_eq!(fairness.choose_phase(true, true), Some(WorkPhase::Decode));
        fairness.record_completion(WorkPhase::Decode, 30_000_000, true);
        assert_eq!(fairness.choose_phase(true, true), Some(WorkPhase::Prefill));
        fairness.record_completion(WorkPhase::Prefill, 20_000_000, true);
        assert!(fairness.debt_ns() > 0.0);
        assert_eq!(fairness.choose_phase(true, true), Some(WorkPhase::Decode));
    }

    #[test]
    fn transactional_sequence_state_supports_cow_checkpoints_and_eviction_replay() {
        let mut seq = SequenceState::new(1, 77);
        seq.begin_tentative(3).unwrap();
        assert!(seq.checkpoint().is_err());
        seq.commit_tentative(&[101, 102]).unwrap();
        assert_eq!(seq.committed_position, 2);

        let cp = seq.checkpoint().unwrap();
        let mut forked = SequenceState::fork_from(&cp, 2);
        forked.begin_tentative(1).unwrap();
        forked.commit_tentative(&[999]).unwrap();
        assert_eq!(seq.accepted_tokens, [101, 102]);
        assert_eq!(forked.accepted_tokens, [101, 102, 999]);
        assert_eq!(forked.shared_span_id, 77);

        seq.mark_physically_evicted();
        assert_eq!(seq.replay_tokens_needed(), 2);
    }

    #[test]
    fn second_interactive_request_borrows_idle_processing_slot() {
        let mut scheduler = PriorityScheduler::default();
        let s0 = scheduler.allocate_slot(
            1,
            Role::Think,
            Priority::Interactive,
            Some("chat-1"),
            512,
            1_000,
        );
        assert_eq!(s0, SlotKind::Interactive.slot_id());

        let s1 = scheduler.allocate_slot(
            2,
            Role::Think,
            Priority::Interactive,
            Some("chat-2"),
            512,
            1_001,
        );
        assert_eq!(s1, SlotKind::Processing.slot_id());
        assert_eq!(
            scheduler.slot(SlotKind::Interactive).active_request,
            Some(1)
        );
        assert_eq!(scheduler.slot(SlotKind::Processing).active_request, Some(2));

        scheduler.finish_active(1);
        let s2 = scheduler.allocate_slot(3, Role::Think, Priority::Interactive, None, 256, 1_002);
        assert_eq!(s2, SlotKind::Interactive.slot_id());
    }
}
