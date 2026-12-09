use lokalbot_infer_proto::ThinkingMode;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThinkingDialect {
    None,
    QwenThinkTag,
    GemmaChannelThought,
    InklingContentThinking,
}

impl ThinkingDialect {
    pub fn from_model_id(model_id: &str) -> Self {
        let lower = model_id.to_ascii_lowercase();
        if lower.contains("inkling") {
            Self::InklingContentThinking
        } else if lower.contains("gemma") {
            Self::GemmaChannelThought
        } else {
            Self::QwenThinkTag
        }
    }

    pub fn from_chat_template(template: &str) -> Self {
        if template.contains("<|content_thinking|>") {
            Self::InklingContentThinking
        } else if template.contains("<|channel>thought") || template.contains("<|thought>") {
            Self::GemmaChannelThought
        } else if template.contains("<think>") {
            Self::QwenThinkTag
        } else {
            Self::None
        }
    }

    pub fn open_marker(self) -> &'static str {
        match self {
            Self::None => "",
            Self::QwenThinkTag => "<think>",
            Self::GemmaChannelThought => "<|channel>thought\n",
            Self::InklingContentThinking => "<|content_thinking|>",
        }
    }

    pub fn close_marker(self) -> &'static str {
        match self {
            Self::None => "",
            Self::QwenThinkTag => "</think>\n",
            Self::GemmaChannelThought => "<channel|>",
            Self::InklingContentThinking => "<|end_message|>",
        }
    }

    pub fn empty_thought_prefix(self) -> &'static str {
        match self {
            Self::None => "",
            Self::QwenThinkTag => "<think>\n\n</think>\n",
            Self::GemmaChannelThought => "<|channel>thought\n<channel|>",
            Self::InklingContentThinking => "",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThinkingPhase {
    WaitingOpen,
    InThinking,
    Answer,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThinkingAction {
    EmitThinking(String),
    EmitAnswer(String),
    InjectCloseAndSwitchToAnswer(String),
    Suppress,
}

pub struct ThinkingBudgetFsm {
    dialect: ThinkingDialect,
    mode: ThinkingMode,
    phase: ThinkingPhase,
    thinking_tokens: u32,
}

impl ThinkingBudgetFsm {
    pub fn new(dialect: ThinkingDialect, mode: ThinkingMode) -> Self {
        let phase = if dialect == ThinkingDialect::None {
            ThinkingPhase::Answer
        } else {
            match mode {
                ThinkingMode::HardOff => ThinkingPhase::Answer,
                ThinkingMode::ModelDefault | ThinkingMode::BudgetTokens(_) => {
                    ThinkingPhase::WaitingOpen
                }
            }
        };
        Self {
            dialect,
            mode,
            phase,
            thinking_tokens: 0,
        }
    }

    pub fn dialect(&self) -> ThinkingDialect {
        self.dialect
    }

    pub fn phase(&self) -> ThinkingPhase {
        self.phase
    }

    pub fn thinking_tokens(&self) -> u32 {
        self.thinking_tokens
    }

    pub fn grammar_active(&self) -> bool {
        self.phase == ThinkingPhase::Answer
    }

    pub fn prompt_prefix(&self) -> &'static str {
        match self.mode {
            ThinkingMode::HardOff => self.dialect.empty_thought_prefix(),
            ThinkingMode::ModelDefault | ThinkingMode::BudgetTokens(_) => "",
        }
    }

    pub fn on_token(&mut self, piece: &str) -> ThinkingAction {
        match self.phase {
            ThinkingPhase::Answer => ThinkingAction::EmitAnswer(piece.to_string()),
            ThinkingPhase::WaitingOpen => {
                let open = self.dialect.open_marker();
                if piece == open || piece.trim() == open.trim() {
                    self.phase = ThinkingPhase::InThinking;
                    return ThinkingAction::Suppress;
                }
                self.phase = ThinkingPhase::Answer;
                ThinkingAction::EmitAnswer(piece.to_string())
            }
            ThinkingPhase::InThinking => {
                let close = self.dialect.close_marker();
                if piece == close || piece.trim() == close.trim() {
                    self.phase = ThinkingPhase::Answer;
                    return ThinkingAction::Suppress;
                }
                self.thinking_tokens = self.thinking_tokens.saturating_add(1);
                if let ThinkingMode::BudgetTokens(limit) = self.mode
                    && self.thinking_tokens >= limit
                {
                    self.phase = ThinkingPhase::Answer;
                    return ThinkingAction::InjectCloseAndSwitchToAnswer(close.to_string());
                }
                ThinkingAction::EmitThinking(piece.to_string())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hard_off_enables_grammar_immediately_with_empty_thought_prefix() {
        let mut fsm = ThinkingBudgetFsm::new(
            ThinkingDialect::from_model_id("qwen4-35b-a3b"),
            ThinkingMode::HardOff,
        );
        assert!(fsm.grammar_active());
        assert_eq!(fsm.prompt_prefix(), "<think>\n\n</think>\n");
        assert_eq!(
            fsm.on_token("{\"ok\":true}"),
            ThinkingAction::EmitAnswer("{\"ok\":true}".into())
        );
    }

    #[test]
    fn budgeted_thinking_keeps_grammar_off_until_close_or_budget_exhaustion() {
        let mut fsm = ThinkingBudgetFsm::new(
            ThinkingDialect::from_model_id("qwen4-35b-a3b"),
            ThinkingMode::BudgetTokens(2),
        );
        assert!(!fsm.grammar_active());
        assert_eq!(fsm.on_token("<think>"), ThinkingAction::Suppress);
        assert_eq!(fsm.phase(), ThinkingPhase::InThinking);
        assert!(!fsm.grammar_active());

        assert_eq!(
            fsm.on_token("step 1"),
            ThinkingAction::EmitThinking("step 1".into())
        );
        assert!(!fsm.grammar_active());

        assert_eq!(
            fsm.on_token("step 2"),
            ThinkingAction::InjectCloseAndSwitchToAnswer("</think>\n".into())
        );
        assert!(fsm.grammar_active());
        assert_eq!(
            fsm.on_token("{\"items\":[]}"),
            ThinkingAction::EmitAnswer("{\"items\":[]}".into())
        );
    }

    #[test]
    fn inkling_dialect_closes_cleanly_on_end_message() {
        let mut fsm = ThinkingBudgetFsm::new(
            ThinkingDialect::from_model_id("inkling-2-mini"),
            ThinkingMode::ModelDefault,
        );
        assert_eq!(
            fsm.on_token("<|content_thinking|>"),
            ThinkingAction::Suppress
        );
        assert!(!fsm.grammar_active());
        assert_eq!(fsm.on_token("<|end_message|>"), ThinkingAction::Suppress);
        assert!(fsm.grammar_active());
    }

    #[test]
    fn chat_template_detection_skips_thinking_markers_for_non_thinking_models() {
        assert_eq!(
            ThinkingDialect::from_chat_template("...<think>...</think>..."),
            ThinkingDialect::QwenThinkTag
        );
        assert_eq!(
            ThinkingDialect::from_chat_template("<|turn>model\n<|channel>thought\n<channel|>"),
            ThinkingDialect::GemmaChannelThought
        );
        assert_eq!(
            ThinkingDialect::from_chat_template("<|im_start|>user\n{{ content }}<|im_end|>"),
            ThinkingDialect::None
        );

        let fsm = ThinkingBudgetFsm::new(ThinkingDialect::None, ThinkingMode::HardOff);
        assert_eq!(fsm.prompt_prefix(), "");
        assert!(fsm.grammar_active());
    }
}
