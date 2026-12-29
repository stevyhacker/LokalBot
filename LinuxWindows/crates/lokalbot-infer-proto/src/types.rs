use serde::{Deserialize, Serialize};

pub const ABI_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u32)]
pub enum Role {
    Think = 0,
    Autocomplete = 1,
    Embedder = 2,
    MediaEmbedder = 3,
    Asr = 4,
    Vision = 5,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u32)]
pub enum Priority {
    Autocomplete = 0,
    Interactive = 1,
    Processing = 2,
    Background = 3,
}

impl Priority {
    pub const ALL: [Priority; 4] = [
        Priority::Autocomplete,
        Priority::Interactive,
        Priority::Processing,
        Priority::Background,
    ];

    pub fn lane_index(self) -> usize {
        self as usize
    }

    pub fn preempts(self, running: Priority) -> bool {
        self < running
    }

    pub fn triggers_prefill_yield(self, running: Priority) -> bool {
        matches!(self, Priority::Autocomplete | Priority::Interactive)
            && matches!(running, Priority::Processing | Priority::Background)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KvQuant {
    Fp16,
    Q8_0,
    K8V5,
}

impl KvQuant {
    pub fn llama_cli_types(self) -> (&'static str, &'static str) {
        match self {
            KvQuant::Fp16 => ("f16", "f16"),
            KvQuant::Q8_0 => ("q8_0", "q8_0"),
            KvQuant::K8V5 => ("q8_0", "q5_0"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecMode {
    Disabled,
    PromptLookup,
    NgramMod,
    Mtp,
    DFlash2,
    DSpark,
}

impl SpecMode {
    pub fn llama_spec_type(self) -> Option<&'static str> {
        match self {
            SpecMode::Disabled => None,
            SpecMode::PromptLookup => Some("ngram-simple"),
            SpecMode::NgramMod => Some("ngram-mod"),
            SpecMode::Mtp => Some("draft-mtp"),
            SpecMode::DFlash2 => Some("draft-dflash2"),
            SpecMode::DSpark => Some("draft-dspark"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u32)]
pub enum GrammarKind {
    None = 0,
    JsonSchema = 1,
    TokenHealPrefix = 2,
    Lark = 3,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrammarSpec {
    pub kind: GrammarKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<String>,
}

impl Default for GrammarSpec {
    fn default() -> Self {
        Self {
            kind: GrammarKind::None,
            payload: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "mode", content = "tokens", rename_all = "snake_case")]
pub enum ThinkingMode {
    HardOff,
    ModelDefault,
    BudgetTokens(u32),
}

impl ThinkingMode {
    pub fn from_c_budget(raw: i32) -> Self {
        match raw {
            ..=0 if raw == 0 => ThinkingMode::HardOff,
            ..=-1 => ThinkingMode::ModelDefault,
            positive => ThinkingMode::BudgetTokens(positive as u32),
        }
    }

    pub fn to_c_budget(self) -> i32 {
        match self {
            ThinkingMode::HardOff => 0,
            ThinkingMode::ModelDefault => -1,
            ThinkingMode::BudgetTokens(tokens) => i32::try_from(tokens).unwrap_or(i32::MAX),
        }
    }
}

fn default_repeat_last_n() -> i32 {
    64
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SamplingParams {
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: i32,
    pub min_p: f32,
    pub repeat_penalty: f32,
    #[serde(default = "default_repeat_last_n")]
    pub repeat_last_n: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
}

impl Default for SamplingParams {
    fn default() -> Self {
        Self {
            temperature: 0.2,
            top_p: 0.95,
            top_k: 40,
            min_p: 0.05,
            repeat_penalty: 1.0,
            repeat_last_n: default_repeat_last_n(),
            seed: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InferFlags(pub u32);

impl InferFlags {
    pub const STREAM_THINKING: u32 = 1 << 0;
    pub const RETURN_FIRST_WORD_CONFIDENCE: u32 = 1 << 1;
    pub const ENABLE_SPECULATIVE: u32 = 1 << 2;
    pub const USER_PREFIX_BYTES: u32 = 1 << 3;

    pub fn user_prefix_bytes(self) -> bool {
        (self.0 & Self::USER_PREFIX_BYTES) != 0
    }

    pub fn stream_thinking(self) -> bool {
        (self.0 & Self::STREAM_THINKING) != 0
    }

    pub fn return_first_word_confidence(self) -> bool {
        (self.0 & Self::RETURN_FIRST_WORD_CONFIDENCE) != 0
    }

    pub fn enable_speculative(self) -> bool {
        (self.0 & Self::ENABLE_SPECULATIVE) != 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TokenCandidateProb {
    pub id: i32,
    pub bytes: Vec<u8>,
    pub logprob: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TokenProbStep {
    pub id: i32,
    pub bytes: Vec<u8>,
    pub logprob: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top_logprobs: Vec<TokenCandidateProb>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InferRequest {
    pub request_id: u64,
    pub role: Role,
    pub priority: Priority,
    pub model_id: String,
    pub model_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projector_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_model_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompt_suffix_tokens: Vec<i32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub messages: Vec<ChatMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_prefix_key: Option<String>,
    #[serde(default)]
    pub shared_prefix_bytes: u32,
    #[serde(default)]
    pub grammar: GrammarSpec,
    pub max_answer_tokens: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_total_tokens: Option<u32>,
    pub thinking_mode: ThinkingMode,
    #[serde(default)]
    pub sampling: SamplingParams,
    #[serde(default)]
    pub flags: InferFlags,
    #[serde(default)]
    pub n_probs: u16,
    #[serde(default)]
    pub prefill_only: bool,
    #[serde(default)]
    pub skip_kv_reuse: bool,
}

impl Default for InferRequest {
    fn default() -> Self {
        Self {
            request_id: 0,
            role: Role::Think,
            priority: Priority::Interactive,
            model_id: String::new(),
            model_path: String::new(),
            projector_path: None,
            draft_model_path: None,
            reasoning_effort: None,
            prompt: String::new(),
            prompt_suffix_tokens: Vec::new(),
            messages: Vec::new(),
            conversation_id: None,
            shared_prefix_key: None,
            shared_prefix_bytes: 0,
            grammar: GrammarSpec::default(),
            max_answer_tokens: 1_024,
            max_total_tokens: None,
            thinking_mode: ThinkingMode::HardOff,
            sampling: SamplingParams::default(),
            flags: InferFlags::default(),
            n_probs: 0,
            prefill_only: false,
            skip_kv_reuse: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum InferEventKind {
    ThinkingDelta = 0,
    AnswerDelta = 1,
    Stats = 2,
    Done = 3,
    Error = 4,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InferStats {
    pub first_word_confidence: f32,
    pub prompt_tokens: u32,
    pub cached_tokens: u32,
    pub generated_tokens: u32,
    #[serde(default)]
    pub thinking_tokens: u32,
    #[serde(default)]
    pub answer_tokens: u32,
    pub draft_accepted: u32,
    pub draft_proposed: u32,
    pub ttft_ms: f64,
    #[serde(default)]
    pub prompt_ms: f64,
    pub decode_tps: f64,
    #[serde(default)]
    pub hit_length_limit: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InferEvent {
    pub request_id: u64,
    pub kind: InferEventKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default)]
    pub stats: InferStats,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_prob: Option<TokenProbStep>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResidentEntry {
    pub id: String,
    pub role: Role,
    pub model_id: String,
    pub base_bytes: u64,
    pub elastic_cache_bytes: u64,
    pub pinned: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResidencySnapshot {
    pub total_budget_bytes: u64,
    pub used_bytes: u64,
    pub borrowed_media_bytes: u64,
    pub active_slots: u16,
    pub residents: Vec<ResidentEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackendCapabilities {
    pub supports_cooperative_yield: bool,
    pub supports_elastic_cache_resize: bool,
    pub supports_kv_prefix_anchor: bool,
    pub supports_speculative_verify: bool,
    pub supports_media_borrow: bool,
    pub supported_kv_types: Vec<KvQuant>,
    pub max_parallel_slots: u16,
}
