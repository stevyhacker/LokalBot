use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, anyhow};
use lokalbot_infer_core::{
    AheadVerdict, AnchorId, AnchorKey, DecodeRows, DecodeSlotStep, MediaEmbeddingSlice,
    MediaEmbeddings, MediaInput, MemoryBudget, ModelBackend, ModelHandle, ModelLoadSpec,
    PREFILL_CHUNK_TOKENS, PrefillProgress, SlotId, ThinkingDialect, TokenBitmaskRef, VerifyOutcome,
};
use lokalbot_infer_proto::{BackendCapabilities, ChatMessage, KvQuant, SpecMode};

use crate::hardware::{ComputeKind, HardwareProfile};

pub trait GgmlExecutor: Send {
    fn open_model(
        &mut self,
        handle: ModelHandle,
        spec: &ModelLoadSpec,
        budget: &MemoryBudget,
    ) -> Result<()>;
    fn close_model(&mut self, handle: ModelHandle) -> Result<()>;
    fn tokenize(
        &mut self,
        handle: ModelHandle,
        text: &str,
        add_special: bool,
        parse_special: bool,
    ) -> Result<Vec<i32>>;
    fn token_to_bytes(
        &mut self,
        handle: ModelHandle,
        token: i32,
        special: bool,
    ) -> Result<Vec<u8>> {
        self.token_to_piece(handle, token, special)
            .map(String::into_bytes)
    }
    fn token_to_piece(&mut self, handle: ModelHandle, token: i32, special: bool) -> Result<String>;
    fn is_eog(&self, handle: ModelHandle, token: i32) -> bool;
    fn apply_chat_template(
        &self,
        handle: ModelHandle,
        messages: &[ChatMessage],
        add_generation_prompt: bool,
    ) -> Result<String>;
    fn apply_chat_template_with_effort(
        &self,
        handle: ModelHandle,
        messages: &[ChatMessage],
        add_generation_prompt: bool,
        reasoning_effort: Option<&str>,
    ) -> Result<String> {
        let _ = reasoning_effort;
        self.apply_chat_template(handle, messages, add_generation_prompt)
    }
    fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>>;
    fn vocab_token_bytes(&mut self, handle: ModelHandle) -> Result<Arc<Vec<Vec<u8>>>> {
        let pieces = self.vocab_pieces(handle)?;
        Ok(Arc::new(
            pieces.iter().map(|s| s.as_bytes().to_vec()).collect(),
        ))
    }
    fn thinking_dialect_override(&self, _handle: ModelHandle) -> Option<ThinkingDialect> {
        None
    }
    fn supports_partial_kv_rollback(&self, _handle: ModelHandle) -> bool {
        true
    }
    fn active_spec_mode(&self, _handle: ModelHandle) -> Option<SpecMode> {
        None
    }
    fn draft_block_limit(&self, _handle: ModelHandle) -> Option<usize> {
        None
    }
    fn propose_draft_tokens(
        &mut self,
        _handle: ModelHandle,
        _slot: SlotId,
        _pos0: u32,
        _last_token: i32,
        _limit: usize,
    ) -> Result<Vec<i32>> {
        Ok(Vec::new())
    }
    fn supports_dynamic_elastic_resize(&self) -> bool {
        false
    }
    fn copy_slot_kv(&mut self, _handle: ModelHandle, _from: SlotId, _to: SlotId) -> Result<bool> {
        Ok(false)
    }

    fn clear_slot_kv(&mut self, handle: ModelHandle, slot: SlotId, from_pos: u32) -> Result<()>;
    fn truncate_slot_kv(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        from_pos: u32,
    ) -> Result<bool> {
        self.clear_slot_kv(handle, slot, from_pos)?;
        Ok(true)
    }
    fn set_abort_flag(&mut self, handle: ModelHandle, flag: Option<Arc<AtomicBool>>) -> Result<()>;
    fn evaluate_prefill_chunk(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        chunk: &[i32],
        pos_start: u32,
        request_last_logits: bool,
    ) -> Result<()>;
    fn step_decode(
        &mut self,
        handle: ModelHandle,
        step: &DecodeSlotStep,
        grammar_mask: Option<&TokenBitmaskRef>,
    ) -> Result<VerifyOutcome>;
    fn step_decode_masked(
        &mut self,
        handle: ModelHandle,
        step: &DecodeSlotStep,
        row_masks: &[TokenBitmaskRef],
    ) -> Result<VerifyOutcome> {
        let single = match &step.rows {
            DecodeRows::Exact { pending_token, .. }
            | DecodeRows::FrontPrefetch { pending_token, .. } => DecodeSlotStep {
                rows: DecodeRows::Exact {
                    pending_token: *pending_token,
                    acceptable_proposals: Vec::new(),
                },
                ..step.clone()
            },
        };
        self.step_decode(handle, &single, row_masks.first())
    }
    fn step_decode_batch(
        &mut self,
        handle: ModelHandle,
        steps: &[DecodeSlotStep],
        grammar_masks: &[Option<TokenBitmaskRef>],
    ) -> Result<Vec<VerifyOutcome>> {
        let mut outcomes = Vec::with_capacity(steps.len());
        for (idx, step) in steps.iter().enumerate() {
            let mask = grammar_masks.get(idx).and_then(Option::as_ref);
            outcomes.push(self.step_decode(handle, step, mask)?);
        }
        Ok(outcomes)
    }
    fn save_slot_state(&mut self, handle: ModelHandle, slot: SlotId) -> Result<Vec<u8>>;
    fn restore_slot_state(&mut self, handle: ModelHandle, slot: SlotId, state: &[u8])
    -> Result<()>;
    fn compute_embeddings(
        &mut self,
        handle: ModelHandle,
        inputs: &[&[i32]],
    ) -> Result<Vec<Vec<f32>>>;
    fn encode_media(
        &mut self,
        handle: ModelHandle,
        media: &MediaInput,
        scratch_budget: u64,
    ) -> Result<MediaEmbeddings>;
}

pub fn format_chatml_fallback(messages: &[ChatMessage], add_generation_prompt: bool) -> String {
    let mut out = String::new();
    for msg in messages {
        out.push_str("<|im_start|>");
        out.push_str(&msg.role);
        out.push('\n');
        out.push_str(&msg.content);
        out.push_str("<|im_end|>\n");
    }
    if add_generation_prompt {
        out.push_str("<|im_start|>assistant\n");
    }
    out
}

pub fn format_gemma4_fallback(messages: &[ChatMessage], add_generation_prompt: bool) -> String {
    let mut out = String::new();
    for msg in messages {
        let role = if msg.role == "assistant" {
            "model"
        } else {
            msg.role.as_str()
        };
        out.push_str("<|turn>");
        out.push_str(role);
        out.push('\n');
        out.push_str(&msg.content);
        out.push_str("<turn|>\n");
    }
    if add_generation_prompt {
        out.push_str("<|turn>model\n");
    }
    out
}

pub fn format_gemma_turn_fallback(messages: &[ChatMessage], add_generation_prompt: bool) -> String {
    let mut out = String::new();
    for msg in messages {
        let role = if msg.role == "assistant" {
            "model"
        } else {
            msg.role.as_str()
        };
        out.push_str("<start_of_turn>");
        out.push_str(role);
        out.push('\n');
        out.push_str(&msg.content);
        out.push_str("<end_of_turn>\n");
    }
    if add_generation_prompt {
        out.push_str("<start_of_turn>model\n");
    }
    out
}

fn escape_muse_glimmer_content(value: &str) -> String {
    value
        .replace("<|", "< |")
        .replace("<image>", "< image>")
        .replace("<video>", "< video>")
}

pub fn format_muse_glimmer_fallback(
    messages: &[ChatMessage],
    add_generation_prompt: bool,
    reasoning_effort: Option<&str>,
) -> String {
    let strength = match reasoning_effort.map(str::trim) {
        Some("low") => 8,
        Some("medium") => 32,
        Some("high") => 256,
        Some("xhigh") | None => 512,
        Some(_) => 8,
    };
    let (instructions, rest): (Option<String>, &[ChatMessage]) = match messages.first() {
        Some(first) if matches!(first.role.as_str(), "system" | "developer") => {
            let escaped = escape_muse_glimmer_content(&first.content)
                .replace("Reasoning effort", "Reasoning strength")
                .replace("Reasoning Effort", "Reasoning Strength")
                .replace("reasoning effort", "reasoning strength")
                .replace("REASONING EFFORT", "REASONING STRENGTH");
            (Some(escaped), &messages[1..])
        }
        _ => (None, messages),
    };
    let mut parts: Vec<String> = vec![
        "You are an open source large language model trained by Meta Superintelligence Labs"
            .to_string(),
        "Knowledge cutoff: 2026-02-28.".to_string(),
    ];
    let has_strength = instructions
        .as_deref()
        .is_some_and(|s| s.to_ascii_lowercase().contains("reasoning strength:"));
    if let Some(inst) = instructions
        && !inst.is_empty()
    {
        parts.push(inst);
    }
    if !has_strength {
        parts.push(format!("Reasoning strength: {strength}."));
    }
    parts.push(
        "Use the appropriate recipient for each message:\n\n\
         - \"self\": private reasoning and tool planning.\n\
         - \"commentary\": user-visible intermediate updates while the assistant will continue working, including messages sent to the user before or between tool calls.\n\
         - \"user\": messages that end the assistant turn, such as a completed response or clarification question that waits for the user's reply; do not use for pre-tool updates or partial responses.\n\n\
         # Valid recipients: \"self\", \"commentary\", \"user\"."
            .to_string(),
    );
    let mut out = String::new();
    out.push_str("<|start|>system<|message|>");
    out.push_str(&parts.join("\n\n"));
    out.push_str("<|eot|>");
    for msg in rest {
        let body = escape_muse_glimmer_content(&msg.content);
        match msg.role.as_str() {
            "system" | "developer" => {
                out.push_str("<|start|>");
                out.push_str(&msg.role);
                out.push_str("<|message|>");
                out.push_str(&body);
                out.push_str("<|eot|>");
            }
            "user" => {
                out.push_str("<|start|>user<|message|>");
                out.push_str(&body);
                out.push_str("<|eot|>");
            }
            "assistant" => {
                out.push_str("<|start|>assistant to=user<|message|>");
                out.push_str(&body);
                out.push_str("<|eot|>");
            }
            other => {
                out.push_str("<|start|>");
                out.push_str(other);
                out.push_str("<|message|>");
                out.push_str(&body);
                out.push_str("<|eot|>");
            }
        }
    }
    if add_generation_prompt {
        out.push_str("<|start|>assistant");
    }
    out
}

const IN_MEMORY_EOG_TOKEN: i32 = 2;
const IN_MEMORY_VOCAB: [&str; 8] = ["<bos>", "<pad>", "<eos>", "{", "\"ok\"", ":", "true", "}"];

fn bitmask_allows(mask: &TokenBitmaskRef, token: i32) -> bool {
    if token < 0 {
        return false;
    }
    let idx = token as usize;
    if idx >= mask.vocab_size as usize {
        return false;
    }
    mask.words
        .get(idx / 32)
        .is_some_and(|w| (w & (1u32 << (idx % 32))) != 0)
}

#[derive(Default)]
pub struct InMemoryGgmlExecutor {
    pub prefill_chunks_executed: usize,
    pub decode_steps_executed: usize,
    pub batched_decode_calls: usize,
    pub max_batch_slots_seen: usize,
    pub reject_partial_truncate: bool,
    pub prefill_ranges: Vec<(u32, u32)>,
    pub fail_restores: Arc<AtomicBool>,
    pub dflash2_proposals: Vec<i32>,
    pub draft_proposals_requested: usize,
    pub masked_spec_steps_executed: usize,
    decode_counts: HashMap<(ModelHandle, SlotId), u32>,
    dflash2_models: HashMap<ModelHandle, usize>,
}

impl InMemoryGgmlExecutor {
    pub fn with_dflash2_proposals(mut self, proposals: Vec<i32>) -> Self {
        self.dflash2_proposals = proposals;
        self
    }

    fn sample_in_memory_mask(mask: &TokenBitmaskRef) -> i32 {
        if bitmask_allows(mask, IN_MEMORY_EOG_TOKEN) {
            IN_MEMORY_EOG_TOKEN
        } else {
            const PREFERRED: [i32; 5] = [6, 4, 5, 7, 3];
            PREFERRED
                .into_iter()
                .find(|&tok| bitmask_allows(mask, tok))
                .or_else(|| {
                    (0..mask.vocab_size as i32)
                        .find(|&tok| tok != IN_MEMORY_EOG_TOKEN && bitmask_allows(mask, tok))
                })
                .unwrap_or(IN_MEMORY_EOG_TOKEN)
        }
    }
}

impl GgmlExecutor for InMemoryGgmlExecutor {
    fn open_model(
        &mut self,
        handle: ModelHandle,
        spec: &ModelLoadSpec,
        _budget: &MemoryBudget,
    ) -> Result<()> {
        if spec.draft_model_path.is_some() || spec.spec_mode == SpecMode::DFlash2 {
            self.dflash2_models.insert(handle, 15);
        }
        Ok(())
    }

    fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
        self.decode_counts.retain(|(h, _), _| *h != handle);
        self.dflash2_models.remove(&handle);
        Ok(())
    }

    fn tokenize(
        &mut self,
        _handle: ModelHandle,
        text: &str,
        _add_special: bool,
        _parse_special: bool,
    ) -> Result<Vec<i32>> {
        if text.is_empty() {
            return Ok(vec![10]);
        }
        Ok(text
            .split_whitespace()
            .enumerate()
            .map(|(i, word)| ((word.len() as i32) * 31).wrapping_add(i as i32 + 10))
            .collect())
    }

    fn token_to_piece(
        &mut self,
        _handle: ModelHandle,
        token: i32,
        _special: bool,
    ) -> Result<String> {
        if token == IN_MEMORY_EOG_TOKEN {
            Ok(String::new())
        } else if (0..IN_MEMORY_VOCAB.len() as i32).contains(&token) {
            Ok(IN_MEMORY_VOCAB[token as usize].to_string())
        } else {
            Ok(format!("token:{token}"))
        }
    }

    fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
        token == IN_MEMORY_EOG_TOKEN
    }

    fn apply_chat_template(
        &self,
        _handle: ModelHandle,
        messages: &[ChatMessage],
        add_generation_prompt: bool,
    ) -> Result<String> {
        Ok(format_chatml_fallback(messages, add_generation_prompt))
    }

    fn vocab_pieces(&mut self, _handle: ModelHandle) -> Result<Arc<Vec<String>>> {
        Ok(Arc::new(
            IN_MEMORY_VOCAB.iter().map(|s| (*s).to_string()).collect(),
        ))
    }

    fn supports_dynamic_elastic_resize(&self) -> bool {
        true
    }

    fn copy_slot_kv(&mut self, handle: ModelHandle, from: SlotId, to: SlotId) -> Result<bool> {
        let count = self
            .decode_counts
            .get(&(handle, from))
            .copied()
            .unwrap_or_default();
        self.decode_counts.insert((handle, to), count);
        Ok(true)
    }

    fn supports_partial_kv_rollback(&self, _handle: ModelHandle) -> bool {
        !self.reject_partial_truncate
    }

    fn active_spec_mode(&self, handle: ModelHandle) -> Option<SpecMode> {
        self.dflash2_models
            .contains_key(&handle)
            .then_some(SpecMode::DFlash2)
    }

    fn draft_block_limit(&self, handle: ModelHandle) -> Option<usize> {
        self.dflash2_models.get(&handle).copied()
    }

    fn propose_draft_tokens(
        &mut self,
        handle: ModelHandle,
        _slot: SlotId,
        _pos0: u32,
        last_token: i32,
        limit: usize,
    ) -> Result<Vec<i32>> {
        let Some(&block_limit) = self.dflash2_models.get(&handle) else {
            return Ok(Vec::new());
        };
        let cap = limit.min(block_limit);
        if cap == 0 {
            return Ok(Vec::new());
        }
        self.draft_proposals_requested += 1;
        if !self.dflash2_proposals.is_empty() {
            return Ok(self.dflash2_proposals.iter().copied().take(cap).collect());
        }
        Ok((1..=cap)
            .map(|i| last_token.saturating_add(i as i32))
            .collect())
    }

    fn clear_slot_kv(&mut self, handle: ModelHandle, slot: SlotId, from_pos: u32) -> Result<()> {
        if from_pos == 0 {
            self.decode_counts.remove(&(handle, slot));
        }
        Ok(())
    }

    fn truncate_slot_kv(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        from_pos: u32,
    ) -> Result<bool> {
        if from_pos > 0 && self.reject_partial_truncate {
            return Ok(false);
        }
        self.clear_slot_kv(handle, slot, from_pos)?;
        Ok(true)
    }

    fn set_abort_flag(
        &mut self,
        _handle: ModelHandle,
        _flag: Option<Arc<AtomicBool>>,
    ) -> Result<()> {
        Ok(())
    }

    fn evaluate_prefill_chunk(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        chunk: &[i32],
        pos_start: u32,
        _request_last_logits: bool,
    ) -> Result<()> {
        if pos_start == 0 {
            self.decode_counts.remove(&(handle, slot));
        }
        self.prefill_chunks_executed += 1;
        self.prefill_ranges
            .push((pos_start, pos_start + chunk.len() as u32));
        Ok(())
    }

    fn step_decode(
        &mut self,
        handle: ModelHandle,
        step: &DecodeSlotStep,
        grammar_mask: Option<&TokenBitmaskRef>,
    ) -> Result<VerifyOutcome> {
        self.decode_steps_executed += 1;
        let count = self.decode_counts.entry((handle, step.slot)).or_insert(0);
        *count += 1;
        let emitted = if let Some(mask) = grammar_mask {
            Self::sample_in_memory_mask(mask)
        } else if *count >= 2 {
            IN_MEMORY_EOG_TOKEN
        } else {
            match &step.rows {
                DecodeRows::Exact { pending_token, .. }
                | DecodeRows::FrontPrefetch { pending_token, .. } => {
                    pending_token.saturating_add(1)
                }
            }
        };
        let emitted_logprob = (step.n_probs > 0).then_some(-0.083_381_61f32);
        let top_logprobs = if step.n_probs > 0 {
            let mut list = vec![(emitted, -0.083_381_61f32)];
            for cand in 0..IN_MEMORY_VOCAB.len() as i32 {
                if cand != emitted && (list.len() as u16) < step.n_probs {
                    let allowed = grammar_mask.is_none_or(|m| bitmask_allows(m, cand));
                    if allowed {
                        list.push((cand, -3.5 - f32::from(list.len() as u16) * 0.25));
                    }
                }
            }
            list
        } else {
            Vec::new()
        };
        match &step.rows {
            DecodeRows::Exact {
                pending_token,
                acceptable_proposals,
            } => {
                let mut committed = vec![*pending_token];
                committed.extend_from_slice(acceptable_proposals);
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: committed,
                    emitted_token: emitted,
                    first_word_confidence: Some(0.92),
                    emitted_logprob,
                    top_logprobs,
                    verdict: AheadVerdict {
                        proposed_tokens: acceptable_proposals.clone(),
                        accepted_prefix: acceptable_proposals.len() as u32,
                        front_lookahead_hits: 0,
                    },
                })
            }
            DecodeRows::FrontPrefetch {
                pending_token,
                lookahead_guesses,
            } => Ok(VerifyOutcome {
                slot: step.slot,
                committed_tokens: vec![*pending_token],
                emitted_token: emitted,
                first_word_confidence: None,
                emitted_logprob,
                top_logprobs,
                verdict: AheadVerdict {
                    proposed_tokens: lookahead_guesses.clone(),
                    accepted_prefix: 0,
                    front_lookahead_hits: lookahead_guesses.len() as u32,
                },
            }),
        }
    }

    fn step_decode_masked(
        &mut self,
        handle: ModelHandle,
        step: &DecodeSlotStep,
        row_masks: &[TokenBitmaskRef],
    ) -> Result<VerifyOutcome> {
        let (pending_token, proposals): (i32, &[i32]) = match &step.rows {
            DecodeRows::Exact {
                pending_token,
                acceptable_proposals,
            } => (*pending_token, acceptable_proposals.as_slice()),
            DecodeRows::FrontPrefetch { pending_token, .. } => (*pending_token, &[]),
        };
        let capped_len = proposals.len().min(row_masks.len().saturating_sub(1));
        if capped_len == 0 || self.reject_partial_truncate {
            let single = DecodeSlotStep {
                rows: DecodeRows::Exact {
                    pending_token,
                    acceptable_proposals: Vec::new(),
                },
                ..step.clone()
            };
            return self.step_decode(handle, &single, row_masks.first());
        }
        self.decode_steps_executed += 1;
        self.masked_spec_steps_executed += 1;
        let count = self.decode_counts.entry((handle, step.slot)).or_insert(0);
        *count += 1;
        let capped = &proposals[..capped_len];
        let mut accepted = 0usize;
        let mut emitted = IN_MEMORY_EOG_TOKEN;
        for row in 0..=capped.len() {
            let tok = Self::sample_in_memory_mask(&row_masks[row]);
            if row < capped.len() && tok == capped[row] && tok != IN_MEMORY_EOG_TOKEN {
                accepted += 1;
            } else {
                emitted = tok;
                break;
            }
        }
        let mut committed = Vec::with_capacity(1 + accepted);
        committed.push(pending_token);
        committed.extend_from_slice(&capped[..accepted]);
        Ok(VerifyOutcome {
            slot: step.slot,
            committed_tokens: committed,
            emitted_token: emitted,
            first_word_confidence: Some(0.92),
            emitted_logprob: None,
            top_logprobs: Vec::new(),
            verdict: AheadVerdict {
                proposed_tokens: capped.to_vec(),
                accepted_prefix: accepted as u32,
                front_lookahead_hits: 0,
            },
        })
    }

    fn step_decode_batch(
        &mut self,
        handle: ModelHandle,
        steps: &[DecodeSlotStep],
        grammar_masks: &[Option<TokenBitmaskRef>],
    ) -> Result<Vec<VerifyOutcome>> {
        if steps.len() > 1 {
            self.batched_decode_calls += 1;
        }
        if steps.len() > self.max_batch_slots_seen {
            self.max_batch_slots_seen = steps.len();
        }
        let mut outcomes = Vec::with_capacity(steps.len());
        for (idx, step) in steps.iter().enumerate() {
            let mask = grammar_masks.get(idx).and_then(Option::as_ref);
            outcomes.push(self.step_decode(handle, step, mask)?);
        }
        Ok(outcomes)
    }

    fn save_slot_state(&mut self, _handle: ModelHandle, slot: SlotId) -> Result<Vec<u8>> {
        Ok(slot.0.to_le_bytes().to_vec())
    }

    fn restore_slot_state(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        _state: &[u8],
    ) -> Result<()> {
        if self.fail_restores.load(Ordering::Acquire) {
            return Err(anyhow!("restore failed"));
        }
        self.decode_counts.remove(&(handle, slot));
        Ok(())
    }

    fn compute_embeddings(
        &mut self,
        _handle: ModelHandle,
        inputs: &[&[i32]],
    ) -> Result<Vec<Vec<f32>>> {
        Ok(inputs
            .iter()
            .map(|tokens| {
                let sum: i64 = tokens.iter().map(|t| i64::from(*t)).sum();
                vec![(sum as f32) / (tokens.len().max(1) as f32), 1.0]
            })
            .collect())
    }

    fn encode_media(
        &mut self,
        _handle: ModelHandle,
        media: &MediaInput,
        scratch_budget: u64,
    ) -> Result<MediaEmbeddings> {
        if scratch_budget == 0 {
            return Err(anyhow!("media encoding requires positive scratch budget"));
        }
        let token_count = ((media.bytes.len() / 64).max(1)) as u32;
        Ok(MediaEmbeddings {
            token_count,
            hidden_dim: 4,
            values: vec![0.0; (token_count as usize) * 4],
        })
    }
}

struct LoadedModel {
    spec: ModelLoadSpec,
    elastic_cache_bytes: u64,
}

struct StoredAnchor {
    handle: ModelHandle,
    token_count: u32,
    state_bytes: Vec<u8>,
}

pub struct GgmlBackend<E: GgmlExecutor> {
    hardware: HardwareProfile,
    executor: E,
    next_handle: u64,
    next_anchor: u64,
    models: HashMap<ModelHandle, LoadedModel>,
    anchors: HashMap<AnchorId, StoredAnchor>,
    anchor_keys: HashMap<AnchorKey, AnchorId>,
    slot_positions: HashMap<(ModelHandle, SlotId), u32>,
}

impl<E: GgmlExecutor> GgmlBackend<E> {
    pub fn new(hardware: HardwareProfile, executor: E) -> Self {
        Self {
            hardware,
            executor,
            next_handle: 1,
            next_anchor: 1,
            models: HashMap::new(),
            anchors: HashMap::new(),
            anchor_keys: HashMap::new(),
            slot_positions: HashMap::new(),
        }
    }

    pub fn hardware(&self) -> &HardwareProfile {
        &self.hardware
    }

    pub fn executor(&self) -> &E {
        &self.executor
    }

    pub fn loaded_model_spec(&self, handle: ModelHandle) -> Option<&ModelLoadSpec> {
        self.models.get(&handle).map(|m| &m.spec)
    }

    pub fn anchor_count(&self) -> usize {
        self.anchors.len()
    }

    pub fn anchor_bytes(&self) -> usize {
        self.anchors.values().map(|a| a.state_bytes.len()).sum()
    }

    fn ensure_handle(&self, handle: ModelHandle) -> Result<()> {
        if self.models.contains_key(&handle) {
            Ok(())
        } else {
            Err(anyhow!("unknown model handle {}", handle.0))
        }
    }
}

impl<E: GgmlExecutor> ModelBackend for GgmlBackend<E> {
    fn id(&self) -> &'static str {
        "lokalbot-infer-ggml"
    }

    fn capabilities(&self) -> BackendCapabilities {
        BackendCapabilities {
            supports_cooperative_yield: true,
            supports_elastic_cache_resize: self.executor.supports_dynamic_elastic_resize(),
            supports_kv_prefix_anchor: true,
            supports_speculative_verify: true,
            supports_media_borrow: true,
            supported_kv_types: vec![KvQuant::Fp16, KvQuant::Q8_0, KvQuant::K8V5],
            max_parallel_slots: 3,
        }
    }

    fn load_model(&mut self, spec: &ModelLoadSpec, arena: &MemoryBudget) -> Result<ModelHandle> {
        let handle = ModelHandle(self.next_handle);
        self.next_handle = self.next_handle.saturating_add(1);
        self.executor.open_model(handle, spec, arena)?;
        self.models.insert(
            handle,
            LoadedModel {
                spec: spec.clone(),
                elastic_cache_bytes: spec.moe_cache_bytes.unwrap_or(0),
            },
        );
        Ok(handle)
    }

    fn unload_model(&mut self, handle: ModelHandle) -> Result<()> {
        if self.models.remove(&handle).is_none() {
            return Err(anyhow!("unknown model handle {}", handle.0));
        }
        self.slot_positions.retain(|(h, _), _| *h != handle);
        self.anchors.retain(|_, a| a.handle != handle);
        self.anchor_keys
            .retain(|_, id| self.anchors.contains_key(id));
        self.executor.close_model(handle)
    }

    fn resize_elastic_cache(&mut self, handle: ModelHandle, target_bytes: u64) -> Result<u64> {
        let can_resize = self.executor.supports_dynamic_elastic_resize();
        let model = self
            .models
            .get_mut(&handle)
            .ok_or_else(|| anyhow!("unknown model handle {}", handle.0))?;
        if can_resize {
            model.elastic_cache_bytes = target_bytes;
        }
        Ok(model.elastic_cache_bytes)
    }

    fn model_context_tokens(&self, handle: ModelHandle) -> Option<u32> {
        self.models.get(&handle).map(|m| m.spec.context_tokens)
    }

    fn tokenize(
        &mut self,
        handle: ModelHandle,
        text: &str,
        add_special: bool,
        parse_special: bool,
    ) -> Result<Vec<i32>> {
        self.ensure_handle(handle)?;
        self.executor
            .tokenize(handle, text, add_special, parse_special)
    }

    fn token_to_bytes(
        &mut self,
        handle: ModelHandle,
        token: i32,
        special: bool,
    ) -> Result<Vec<u8>> {
        self.ensure_handle(handle)?;
        self.executor.token_to_bytes(handle, token, special)
    }

    fn token_to_piece(&mut self, handle: ModelHandle, token: i32, special: bool) -> Result<String> {
        self.ensure_handle(handle)?;
        self.executor.token_to_piece(handle, token, special)
    }

    fn is_eog(&self, handle: ModelHandle, token: i32) -> bool {
        self.models.contains_key(&handle) && self.executor.is_eog(handle, token)
    }

    fn apply_chat_template(
        &self,
        handle: ModelHandle,
        messages: &[ChatMessage],
        add_generation_prompt: bool,
    ) -> Result<String> {
        self.ensure_handle(handle)?;
        self.executor
            .apply_chat_template(handle, messages, add_generation_prompt)
    }

    fn apply_chat_template_with_effort(
        &self,
        handle: ModelHandle,
        messages: &[ChatMessage],
        add_generation_prompt: bool,
        reasoning_effort: Option<&str>,
    ) -> Result<String> {
        self.ensure_handle(handle)?;
        self.executor.apply_chat_template_with_effort(
            handle,
            messages,
            add_generation_prompt,
            reasoning_effort,
        )
    }

    fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
        self.ensure_handle(handle)?;
        self.executor.vocab_pieces(handle)
    }

    fn vocab_token_bytes(&mut self, handle: ModelHandle) -> Result<Arc<Vec<Vec<u8>>>> {
        self.ensure_handle(handle)?;
        self.executor.vocab_token_bytes(handle)
    }

    fn thinking_dialect_override(&self, handle: ModelHandle) -> Option<ThinkingDialect> {
        if self.models.contains_key(&handle) {
            self.executor.thinking_dialect_override(handle)
        } else {
            None
        }
    }

    fn supports_partial_kv_rollback(&self, handle: ModelHandle) -> bool {
        self.models.contains_key(&handle) && self.executor.supports_partial_kv_rollback(handle)
    }

    fn prefill_splits_are_exact(&self) -> bool {
        self.hardware.compute == ComputeKind::Cpu
    }

    fn active_spec_mode(&self, handle: ModelHandle) -> Option<SpecMode> {
        if self.models.contains_key(&handle) {
            self.executor.active_spec_mode(handle)
        } else {
            None
        }
    }

    fn draft_block_limit(&self, handle: ModelHandle) -> Option<usize> {
        if self.models.contains_key(&handle) {
            self.executor.draft_block_limit(handle)
        } else {
            None
        }
    }

    fn propose_draft_tokens(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        pos0: u32,
        last_token: i32,
        limit: usize,
    ) -> Result<Vec<i32>> {
        self.ensure_handle(handle)?;
        self.executor
            .propose_draft_tokens(handle, slot, pos0, last_token, limit)
    }

    fn copy_slot_kv(&mut self, handle: ModelHandle, from: SlotId, to: SlotId) -> Result<bool> {
        self.ensure_handle(handle)?;
        let Some(position) = self.slot_positions.get(&(handle, from)).copied() else {
            return Ok(false);
        };
        if self.executor.copy_slot_kv(handle, from, to)? {
            self.slot_positions.insert((handle, to), position);
            return Ok(true);
        }
        Ok(false)
    }

    fn clear_slot_kv(&mut self, handle: ModelHandle, slot: SlotId, from_pos: u32) -> Result<()> {
        self.ensure_handle(handle)?;
        self.executor.clear_slot_kv(handle, slot, from_pos)?;
        self.slot_positions.insert((handle, slot), from_pos);
        Ok(())
    }

    fn truncate_slot_kv(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        from_pos: u32,
    ) -> Result<bool> {
        self.ensure_handle(handle)?;
        let ok = self.executor.truncate_slot_kv(handle, slot, from_pos)?;
        if ok {
            self.slot_positions.insert((handle, slot), from_pos);
        }
        Ok(ok)
    }

    fn set_abort_flag(&mut self, handle: ModelHandle, flag: Option<Arc<AtomicBool>>) -> Result<()> {
        self.ensure_handle(handle)?;
        self.executor.set_abort_flag(handle, flag)
    }

    fn prefill_chunk(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        tokens: &[i32],
        _media_slices: &[MediaEmbeddingSlice],
        pos_start: u32,
        yield_requested: &AtomicBool,
    ) -> Result<PrefillProgress> {
        self.ensure_handle(handle)?;
        let chunk_size = PREFILL_CHUNK_TOKENS as usize;
        let mut processed = 0usize;
        let mut yielded = false;
        while processed < tokens.len() {
            if processed > 0 && yield_requested.load(Ordering::Acquire) {
                yielded = true;
                break;
            }
            let end = (processed + chunk_size).min(tokens.len());
            let chunk = &tokens[processed..end];
            let chunk_pos = pos_start.saturating_add(processed as u32);
            let is_final = end == tokens.len();
            self.executor
                .evaluate_prefill_chunk(handle, slot, chunk, chunk_pos, is_final)?;
            processed = end;
        }
        let next_position = pos_start.saturating_add(processed as u32);
        self.slot_positions.insert((handle, slot), next_position);
        Ok(PrefillProgress {
            tokens_processed: processed as u32,
            yielded,
            next_position,
        })
    }

    fn verify_and_sample(
        &mut self,
        handle: ModelHandle,
        batch: &[DecodeSlotStep],
        grammar_masks: &[Option<TokenBitmaskRef>],
    ) -> Result<Vec<VerifyOutcome>> {
        self.ensure_handle(handle)?;
        let outcomes = self
            .executor
            .step_decode_batch(handle, batch, grammar_masks)?;
        for (step, outcome) in batch.iter().zip(outcomes.iter()) {
            let next_pos = step
                .position
                .saturating_add(step.prompt_prefix.len() as u32)
                .saturating_add(outcome.committed_tokens.len() as u32);
            self.slot_positions.insert((handle, step.slot), next_pos);
        }
        Ok(outcomes)
    }

    fn verify_and_sample_masked(
        &mut self,
        handle: ModelHandle,
        step: &DecodeSlotStep,
        row_masks: &[TokenBitmaskRef],
    ) -> Result<VerifyOutcome> {
        self.ensure_handle(handle)?;
        let outcome = self.executor.step_decode_masked(handle, step, row_masks)?;
        let next_pos = step
            .position
            .saturating_add(step.prompt_prefix.len() as u32)
            .saturating_add(outcome.committed_tokens.len() as u32);
        self.slot_positions.insert((handle, step.slot), next_pos);
        Ok(outcome)
    }

    fn save_prefix_anchor(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        token_count: u32,
        key: AnchorKey,
    ) -> Result<(AnchorId, u64)> {
        self.ensure_handle(handle)?;
        let current = self
            .slot_positions
            .get(&(handle, slot))
            .copied()
            .unwrap_or(0);
        if token_count > current {
            return Err(anyhow!(
                "anchor token count {token_count} exceeds slot position {current}"
            ));
        }
        let state_bytes = self.executor.save_slot_state(handle, slot)?;
        let saved_bytes = state_bytes.len() as u64;
        if let Some(existing) = self.anchor_keys.get(&key).copied() {
            if let Some(entry) = self.anchors.get_mut(&existing) {
                entry.token_count = token_count;
                entry.state_bytes = state_bytes;
            }
            return Ok((existing, saved_bytes));
        }
        let id = AnchorId(self.next_anchor);
        self.next_anchor = self.next_anchor.saturating_add(1);
        self.anchors.insert(
            id,
            StoredAnchor {
                handle,
                token_count,
                state_bytes,
            },
        );
        self.anchor_keys.insert(key, id);
        Ok((id, saved_bytes))
    }

    fn evict_prefix_anchor(&mut self, anchor: AnchorId) -> Result<()> {
        self.anchors.remove(&anchor);
        self.anchor_keys.retain(|_, id| *id != anchor);
        Ok(())
    }

    fn restore_prefix_anchor(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        anchor: AnchorId,
    ) -> Result<u32> {
        self.ensure_handle(handle)?;
        let stored = self
            .anchors
            .get(&anchor)
            .ok_or_else(|| anyhow!("unknown prefix anchor {}", anchor.0))?;
        if stored.handle != handle {
            return Err(anyhow!(
                "prefix anchor {} belongs to another model",
                anchor.0
            ));
        }
        let token_count = stored.token_count;
        self.executor
            .restore_slot_state(handle, slot, &stored.state_bytes)?;
        self.slot_positions.insert((handle, slot), token_count);
        Ok(token_count)
    }

    fn embed_batch(&mut self, handle: ModelHandle, inputs: &[&[i32]]) -> Result<Vec<Vec<f32>>> {
        self.ensure_handle(handle)?;
        self.executor.compute_embeddings(handle, inputs)
    }

    fn encode_media(
        &mut self,
        handle: ModelHandle,
        media: &MediaInput,
        scratch_budget: u64,
    ) -> Result<MediaEmbeddings> {
        self.ensure_handle(handle)?;
        self.executor.encode_media(handle, media, scratch_budget)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use lokalbot_infer_proto::{Role, SamplingParams, SpecMode};

    fn test_spec() -> ModelLoadSpec {
        ModelLoadSpec {
            model_id: "qwen4-35b-a3b".into(),
            model_path: PathBuf::from("/models/qwen4.gguf"),
            projector_path: None,
            draft_model_path: None,
            role: Role::Think,
            context_tokens: 32_768,
            kv_quant: KvQuant::Q8_0,
            spec_mode: SpecMode::NgramMod,
            cpu_moe: false,
            cpu_only: false,
            moe_cache_bytes: Some(12_800 * 1_048_576),
        }
    }

    fn test_budget() -> MemoryBudget {
        MemoryBudget {
            gpu_bytes: 16 * 1_073_741_824,
            host_ram_bytes: 8 * 1_073_741_824,
            allow_direct_ssd_stream: true,
        }
    }

    #[test]
    fn prefill_yields_cleanly_at_2k_chunk_boundary_and_resumes_from_anchor() {
        let hw = HardwareProfile::metal("Apple M4 Pro", 24_576);
        let mut backend = GgmlBackend::new(hw, InMemoryGgmlExecutor::default());
        let handle = backend.load_model(&test_spec(), &test_budget()).unwrap();

        let tokens = vec![10i32; 5_000];
        let yield_flag = AtomicBool::new(true);
        let first = backend
            .prefill_chunk(handle, SlotId(1), &tokens, &[], 0, &yield_flag)
            .unwrap();
        assert_eq!(first.tokens_processed, PREFILL_CHUNK_TOKENS);
        assert!(first.yielded);
        assert_eq!(first.next_position, PREFILL_CHUNK_TOKENS);

        let (anchor, saved_bytes) = backend
            .save_prefix_anchor(
                handle,
                SlotId(1),
                PREFILL_CHUNK_TOKENS,
                AnchorKey {
                    model_hash: "qwen4".into(),
                    prefix_key: "meeting-transcript".into(),
                },
            )
            .unwrap();
        assert!(saved_bytes > 0);
        assert_eq!(backend.anchor_count(), 1);

        yield_flag.store(false, Ordering::Release);
        let rest = backend
            .prefill_chunk(
                handle,
                SlotId(1),
                &tokens[first.tokens_processed as usize..],
                &[],
                first.next_position,
                &yield_flag,
            )
            .unwrap();
        assert!(!rest.yielded);
        assert_eq!(rest.next_position, 5_000);
        assert_eq!(backend.executor().prefill_chunks_executed, 3);

        let restored_pos = backend
            .restore_prefix_anchor(handle, SlotId(1), anchor)
            .unwrap();
        assert_eq!(restored_pos, PREFILL_CHUNK_TOKENS);

        backend.evict_prefix_anchor(anchor).unwrap();
        assert_eq!(backend.anchor_count(), 0);
        assert_eq!(backend.anchor_bytes(), 0);
        assert!(
            backend
                .restore_prefix_anchor(handle, SlotId(1), anchor)
                .is_err()
        );

        let resized = backend
            .resize_elastic_cache(handle, 6_144 * 1_048_576)
            .unwrap();
        assert_eq!(resized, 6_144 * 1_048_576);
        backend.unload_model(handle).unwrap();
    }

    #[test]
    fn verifies_exact_and_front_prefetch_rows() {
        let hw = HardwareProfile::metal("Apple M4 Pro", 24_576);
        let mut backend = GgmlBackend::new(hw, InMemoryGgmlExecutor::default());
        let handle = backend.load_model(&test_spec(), &test_budget()).unwrap();
        let outcomes = backend
            .verify_and_sample(
                handle,
                &[
                    DecodeSlotStep {
                        slot: SlotId(0),
                        position: 100,
                        prompt_prefix: Vec::new(),
                        rows: DecodeRows::Exact {
                            pending_token: 10,
                            acceptable_proposals: vec![11, 12],
                        },
                        sampling: SamplingParams::default(),
                        n_probs: 0,
                        compute_confidence: true,
                        recent_tokens: Vec::new(),
                        step_index: 0,
                    },
                    DecodeSlotStep {
                        slot: SlotId(1),
                        position: 50,
                        prompt_prefix: Vec::new(),
                        rows: DecodeRows::FrontPrefetch {
                            pending_token: 20,
                            lookahead_guesses: vec![21, 22, 23],
                        },
                        sampling: SamplingParams::default(),
                        n_probs: 0,
                        compute_confidence: false,
                        recent_tokens: Vec::new(),
                        step_index: 0,
                    },
                ],
                &[None, None],
            )
            .unwrap();
        assert_eq!(outcomes.len(), 2);
        assert_eq!(outcomes[0].committed_tokens, [10, 11, 12]);
        assert_eq!(outcomes[0].verdict.accepted_prefix, 2);
        assert_eq!(outcomes[1].committed_tokens, [20]);
        assert_eq!(outcomes[1].verdict.front_lookahead_hits, 3);
    }

    #[test]
    fn dflash2_draft_proposals_and_masked_verification_advance_slot_position() {
        let hw = HardwareProfile::metal("Apple M4 Pro", 24_576);
        let exec = InMemoryGgmlExecutor {
            dflash2_proposals: vec![3, 4, 5, 6, 7],
            ..Default::default()
        };
        let mut backend = GgmlBackend::new(hw, exec);
        let mut spec = test_spec();
        spec.model_id = "muse-glimmer-1.5-30b".into();
        spec.draft_model_path = Some(PathBuf::from("/models/dflash-glimmer.gguf"));
        spec.spec_mode = SpecMode::DFlash2;
        let handle = backend.load_model(&spec, &test_budget()).unwrap();
        assert_eq!(backend.active_spec_mode(handle), Some(SpecMode::DFlash2));
        assert_eq!(backend.draft_block_limit(handle), Some(15));

        let proposals = backend
            .propose_draft_tokens(handle, SlotId(0), 10, 1, 5)
            .unwrap();
        assert_eq!(proposals, vec![3, 4, 5, 6, 7]);

        let mask_for = |tok: i32| TokenBitmaskRef {
            vocab_size: 8,
            words: vec![1u32 << (tok as u32)],
        };
        let row_masks = vec![
            mask_for(3),
            mask_for(4),
            mask_for(5),
            mask_for(6),
            mask_for(7),
            mask_for(2),
        ];
        let step = DecodeSlotStep {
            slot: SlotId(0),
            position: 10,
            prompt_prefix: Vec::new(),
            rows: DecodeRows::Exact {
                pending_token: 1,
                acceptable_proposals: proposals,
            },
            sampling: SamplingParams::default(),
            n_probs: 0,
            compute_confidence: true,
            recent_tokens: Vec::new(),
            step_index: 0,
        };
        let outcome = backend
            .verify_and_sample_masked(handle, &step, &row_masks)
            .unwrap();
        assert_eq!(outcome.committed_tokens, vec![1, 3, 4, 5, 6, 7]);
        assert_eq!(outcome.emitted_token, 2);
        assert_eq!(outcome.verdict.accepted_prefix, 5);
        assert_eq!(backend.executor().masked_spec_steps_executed, 1);
    }

    #[test]
    fn muse_glimmer_template_formatter_emits_strength_and_escapes_control_tokens() {
        let msgs = vec![
            ChatMessage {
                role: "system".into(),
                content: "Extract notes.".into(),
            },
            ChatMessage {
                role: "user".into(),
                content: "Check <|eot|> tag".into(),
            },
        ];
        let low = format_muse_glimmer_fallback(&msgs, true, Some("low"));
        assert!(low.contains("Reasoning strength: 8."));
        assert!(low.contains("<|start|>user<|message|>Check < |eot|> tag<|eot|>"));
        assert!(low.ends_with("<|start|>assistant"));
        let high = format_muse_glimmer_fallback(&msgs, true, Some("high"));
        assert!(high.contains("Reasoning strength: 256."));
        let default_xhigh = format_muse_glimmer_fallback(&msgs, true, None);
        assert!(default_xhigh.contains("Reasoning strength: 512."));
    }
}
