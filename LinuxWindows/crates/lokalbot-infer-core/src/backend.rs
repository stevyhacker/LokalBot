use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::Result;
use lokalbot_infer_proto::{
    BackendCapabilities, ChatMessage, KvQuant, Role, SamplingParams, SpecMode,
};
use serde::{Deserialize, Serialize};

use crate::thinking::ThinkingDialect;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ModelHandle(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SlotId(pub u16);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AnchorId(pub u64);

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AnchorKey {
    pub model_hash: String,
    pub prefix_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelLoadSpec {
    pub model_id: String,
    pub model_path: PathBuf,
    pub projector_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_model_path: Option<PathBuf>,
    pub role: Role,
    pub context_tokens: u32,
    pub kv_quant: KvQuant,
    pub spec_mode: SpecMode,
    #[serde(default)]
    pub cpu_moe: bool,
    #[serde(default)]
    pub cpu_only: bool,
    pub moe_cache_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryBudget {
    pub gpu_bytes: u64,
    pub host_ram_bytes: u64,
    pub allow_direct_ssd_stream: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaEmbeddingSlice {
    pub token_offset: u32,
    pub embedding_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaInput {
    pub kind: Role,
    pub bytes: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MediaEmbeddings {
    pub token_count: u32,
    pub hidden_dim: u32,
    pub values: Vec<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrefillProgress {
    pub tokens_processed: u32,
    pub yielded: bool,
    pub next_position: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DecodeRows {
    Exact {
        pending_token: i32,
        acceptable_proposals: Vec<i32>,
    },
    FrontPrefetch {
        pending_token: i32,
        lookahead_guesses: Vec<i32>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DecodeSlotStep {
    pub slot: SlotId,
    pub position: u32,
    #[serde(default)]
    pub prompt_prefix: Vec<i32>,
    pub rows: DecodeRows,
    #[serde(default)]
    pub sampling: SamplingParams,
    #[serde(default)]
    pub n_probs: u16,
    #[serde(default)]
    pub compute_confidence: bool,
    #[serde(default)]
    pub recent_tokens: Vec<i32>,
    #[serde(default)]
    pub step_index: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenBitmaskRef {
    pub vocab_size: u32,
    pub words: Vec<u32>,
}

impl TokenBitmaskRef {
    pub fn allows(&self, token: i32) -> bool {
        if token < 0 {
            return false;
        }
        let idx = token as usize;
        if idx >= self.vocab_size as usize {
            return false;
        }
        self.words
            .get(idx / 32)
            .is_some_and(|w| (w & (1u32 << (idx % 32))) != 0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AheadVerdict {
    pub proposed_tokens: Vec<i32>,
    pub accepted_prefix: u32,
    pub front_lookahead_hits: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct VerifyOutcome {
    pub slot: SlotId,
    pub committed_tokens: Vec<i32>,
    pub emitted_token: i32,
    pub first_word_confidence: Option<f32>,
    #[serde(default)]
    pub emitted_logprob: Option<f32>,
    #[serde(default)]
    pub top_logprobs: Vec<(i32, f32)>,
    pub verdict: AheadVerdict,
}

pub trait ModelBackend: Send {
    fn id(&self) -> &'static str;
    fn capabilities(&self) -> BackendCapabilities;

    fn load_model(&mut self, spec: &ModelLoadSpec, arena: &MemoryBudget) -> Result<ModelHandle>;
    fn unload_model(&mut self, handle: ModelHandle) -> Result<()>;

    fn resize_elastic_cache(&mut self, handle: ModelHandle, target_bytes: u64) -> Result<u64>;

    fn model_context_tokens(&self, handle: ModelHandle) -> Option<u32> {
        let _ = handle;
        None
    }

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

    fn thinking_dialect_override(&self, handle: ModelHandle) -> Option<ThinkingDialect> {
        let _ = handle;
        None
    }

    fn supports_partial_kv_rollback(&self, handle: ModelHandle) -> bool {
        let _ = handle;
        true
    }

    fn prefill_splits_are_exact(&self) -> bool {
        false
    }

    fn active_spec_mode(&self, handle: ModelHandle) -> Option<SpecMode> {
        let _ = handle;
        None
    }

    fn draft_block_limit(&self, handle: ModelHandle) -> Option<usize> {
        let _ = handle;
        None
    }

    fn propose_draft_tokens(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        pos0: u32,
        last_token: i32,
        limit: usize,
    ) -> Result<Vec<i32>> {
        let _ = (handle, slot, pos0, last_token, limit);
        Ok(Vec::new())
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

    fn prefill_chunk(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        tokens: &[i32],
        media_slices: &[MediaEmbeddingSlice],
        pos_start: u32,
        yield_requested: &AtomicBool,
    ) -> Result<PrefillProgress>;

    fn verify_and_sample(
        &mut self,
        handle: ModelHandle,
        batch: &[DecodeSlotStep],
        grammar_masks: &[Option<TokenBitmaskRef>],
    ) -> Result<Vec<VerifyOutcome>>;

    fn verify_and_sample_masked(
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
        let mask = row_masks.first().cloned();
        let mut outcomes = self.verify_and_sample(handle, &[single], &[mask])?;
        outcomes
            .pop()
            .ok_or_else(|| anyhow::anyhow!("verify_and_sample returned empty outcomes"))
    }

    fn save_prefix_anchor(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        token_count: u32,
        key: AnchorKey,
    ) -> Result<(AnchorId, u64)>;

    fn evict_prefix_anchor(&mut self, anchor: AnchorId) -> Result<()> {
        let _ = anchor;
        Ok(())
    }

    fn restore_prefix_anchor(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        anchor: AnchorId,
    ) -> Result<u32>;

    fn embed_batch(&mut self, handle: ModelHandle, inputs: &[&[i32]]) -> Result<Vec<Vec<f32>>>;

    fn encode_media(
        &mut self,
        handle: ModelHandle,
        media: &MediaInput,
        scratch_budget: u64,
    ) -> Result<MediaEmbeddings>;
}
