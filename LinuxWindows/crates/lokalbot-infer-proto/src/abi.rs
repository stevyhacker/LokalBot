use std::ffi::c_char;

use crate::types::{GrammarKind, InferEventKind, Priority, Role};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LbInferRole {
    Think = 0,
    Autocomplete = 1,
    Embedder = 2,
    MediaEmbedder = 3,
    Asr = 4,
    Vision = 5,
}

impl From<Role> for LbInferRole {
    fn from(value: Role) -> Self {
        match value {
            Role::Think => Self::Think,
            Role::Autocomplete => Self::Autocomplete,
            Role::Embedder => Self::Embedder,
            Role::MediaEmbedder => Self::MediaEmbedder,
            Role::Asr => Self::Asr,
            Role::Vision => Self::Vision,
        }
    }
}

impl From<LbInferRole> for Role {
    fn from(value: LbInferRole) -> Self {
        match value {
            LbInferRole::Think => Self::Think,
            LbInferRole::Autocomplete => Self::Autocomplete,
            LbInferRole::Embedder => Self::Embedder,
            LbInferRole::MediaEmbedder => Self::MediaEmbedder,
            LbInferRole::Asr => Self::Asr,
            LbInferRole::Vision => Self::Vision,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LbInferPriority {
    Autocomplete = 0,
    Interactive = 1,
    Processing = 2,
    Background = 3,
}

impl From<Priority> for LbInferPriority {
    fn from(value: Priority) -> Self {
        match value {
            Priority::Autocomplete => Self::Autocomplete,
            Priority::Interactive => Self::Interactive,
            Priority::Processing => Self::Processing,
            Priority::Background => Self::Background,
        }
    }
}

impl From<LbInferPriority> for Priority {
    fn from(value: LbInferPriority) -> Self {
        match value {
            LbInferPriority::Autocomplete => Self::Autocomplete,
            LbInferPriority::Interactive => Self::Interactive,
            LbInferPriority::Processing => Self::Processing,
            LbInferPriority::Background => Self::Background,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LbInferGrammarKind {
    None = 0,
    JsonSchema = 1,
    TokenHealPrefix = 2,
    Lark = 3,
}

impl From<GrammarKind> for LbInferGrammarKind {
    fn from(value: GrammarKind) -> Self {
        match value {
            GrammarKind::None => Self::None,
            GrammarKind::JsonSchema => Self::JsonSchema,
            GrammarKind::TokenHealPrefix => Self::TokenHealPrefix,
            GrammarKind::Lark => Self::Lark,
        }
    }
}

impl From<LbInferGrammarKind> for GrammarKind {
    fn from(value: LbInferGrammarKind) -> Self {
        match value {
            LbInferGrammarKind::None => Self::None,
            LbInferGrammarKind::JsonSchema => Self::JsonSchema,
            LbInferGrammarKind::TokenHealPrefix => Self::TokenHealPrefix,
            LbInferGrammarKind::Lark => Self::Lark,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LbInferRequest {
    pub abi_version: u32,
    pub role: LbInferRole,
    pub priority: LbInferPriority,
    pub model_path: *const c_char,
    pub projector_path: *const c_char,
    pub prompt_utf8: *const c_char,
    pub prompt_len: usize,
    pub shared_prefix_key: *const c_char,
    pub shared_prefix_bytes: u32,
    pub grammar_kind: LbInferGrammarKind,
    pub grammar_payload: *const c_char,
    pub max_answer_tokens: i32,
    pub max_thinking_tokens: i32,
    pub temperature: f32,
    pub top_p: f32,
    pub top_k: i32,
    pub min_p: f32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct LbInferEvent {
    pub event_kind: u8,
    pub text_utf8: *const c_char,
    pub text_len: usize,
    pub first_word_confidence: f32,
    pub prompt_tokens: u32,
    pub cached_tokens: u32,
    pub generated_tokens: u32,
    pub draft_accepted: u32,
    pub draft_proposed: u32,
    pub ttft_ms: f64,
    pub decode_tps: f64,
}

impl LbInferEvent {
    pub fn kind_code(kind: InferEventKind) -> u8 {
        kind as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ThinkingMode;

    #[test]
    fn abi_discriminants_match_spec() {
        assert_eq!(LbInferRole::Think as u32, 0);
        assert_eq!(LbInferRole::Vision as u32, 5);
        assert_eq!(LbInferPriority::Autocomplete as u32, 0);
        assert_eq!(LbInferPriority::Background as u32, 3);
        assert_eq!(LbInferGrammarKind::None as u32, 0);
        assert_eq!(LbInferGrammarKind::Lark as u32, 3);
        assert_eq!(LbInferEvent::kind_code(InferEventKind::ThinkingDelta), 0);
        assert_eq!(LbInferEvent::kind_code(InferEventKind::Error), 4);
        assert_eq!(ThinkingMode::from_c_budget(0), ThinkingMode::HardOff);
        assert_eq!(ThinkingMode::from_c_budget(-1), ThinkingMode::ModelDefault);
        assert_eq!(
            ThinkingMode::from_c_budget(512),
            ThinkingMode::BudgetTokens(512)
        );
        assert_eq!(ThinkingMode::BudgetTokens(512).to_c_budget(), 512);
    }
}
