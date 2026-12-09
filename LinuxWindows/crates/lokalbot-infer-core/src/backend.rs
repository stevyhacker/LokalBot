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
    pub role: Role,
    pub context_tokens: u32,
    pub kv_quant: KvQuant,
    pub spec_mode: SpecMode,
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
    pub rows: DecodeRows,
    #[serde(default)]
    pub sampling: SamplingParams,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenBitmaskRef {
    pub vocab_size: u32,
    pub words: Vec<u32>,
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
    pub verdict: AheadVerdict,
}

pub trait ModelBackend: Send + Sync {
    fn id(&self) -> &'static str;
    fn capabilities(&self) -> BackendCapabilities;

    fn load_model(&mut self, spec: &ModelLoadSpec, arena: &MemoryBudget) -> Result<ModelHandle>;
    fn unload_model(&mut self, handle: ModelHandle) -> Result<()>;

    fn resize_elastic_cache(&mut self, handle: ModelHandle, target_bytes: u64) -> Result<u64>;

    fn tokenize(
        &mut self,
        handle: ModelHandle,
        text: &str,
        add_special: bool,
        parse_special: bool,
    ) -> Result<Vec<i32>>;

    fn token_to_piece(&mut self, handle: ModelHandle, token: i32, special: bool) -> Result<String>;

    fn is_eog(&self, handle: ModelHandle, token: i32) -> bool;

    fn apply_chat_template(
        &self,
        handle: ModelHandle,
        messages: &[ChatMessage],
        add_generation_prompt: bool,
    ) -> Result<String>;

    fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>>;

    fn thinking_dialect_override(&self, handle: ModelHandle) -> Option<ThinkingDialect> {
        let _ = handle;
        None
    }

    fn supports_partial_kv_rollback(&self, handle: ModelHandle) -> bool {
        let _ = handle;
        true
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

    fn save_prefix_anchor(
        &mut self,
        handle: ModelHandle,
        slot: SlotId,
        token_count: u32,
        key: AnchorKey,
    ) -> Result<AnchorId>;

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
