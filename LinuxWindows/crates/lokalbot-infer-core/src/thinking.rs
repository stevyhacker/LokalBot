use lokalbot_infer_proto::ThinkingMode;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ThinkingDialect {
    None,
    QwenThinkTag,
    GemmaChannelThought,
    InklingContentThinking,
    MuseGlimmer,
}

impl ThinkingDialect {
    pub fn from_model_id(model_id: &str) -> Self {
        let lower = model_id.to_ascii_lowercase();
        if lower.contains("glimmer") {
            Self::MuseGlimmer
        } else if lower.contains("inkling") {
            Self::InklingContentThinking
        } else if lower.contains("gemma") {
            Self::GemmaChannelThought
        } else {
            Self::QwenThinkTag
        }
    }

    pub fn from_chat_template(template: &str) -> Self {
        if template.contains("<|start|>assistant to=self<|message|>") {
            Self::MuseGlimmer
        } else if template.contains("<|content_thinking|>") {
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
            Self::MuseGlimmer => " to=self<|message|>",
        }
    }

    pub fn close_marker(self) -> &'static str {
        match self {
            Self::None => "",
            Self::QwenThinkTag => "</think>\n",
            Self::GemmaChannelThought => "<channel|>",
            Self::InklingContentThinking => "<|end_message|>",
            Self::MuseGlimmer => "<|eom|><|start|>assistant to=user<|message|>",
        }
    }

    pub fn empty_thought_prefix(self) -> &'static str {
        match self {
            Self::None => "",
            Self::QwenThinkTag => "<think>\n\n</think>\n",
            Self::GemmaChannelThought => "<|channel>thought\n<channel|>",
            Self::InklingContentThinking => "",
            Self::MuseGlimmer => " to=user<|message|>",
        }
    }

    pub fn answer_open_marker(self) -> &'static str {
        match self {
            Self::MuseGlimmer => " to=user<|message|>",
            _ => "",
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
    EmitThinkingAndAnswer { thinking: String, answer: String },
    InjectCloseAndSwitchToAnswer(String),
    Suppress,
}

#[derive(Clone, Debug)]
pub struct ThinkingBudgetFsm {
    dialect: ThinkingDialect,
    mode: ThinkingMode,
    phase: ThinkingPhase,
    thinking_tokens: u32,
    pending_open: String,
    pending_close: String,
}

fn trailing_prefix_overlap(haystack: &str, needle: &str) -> usize {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    let max_len = h.len().min(n.len().saturating_sub(1));
    for len in (1..=max_len).rev() {
        let start = h.len() - len;
        if haystack.is_char_boundary(start) && h[start..] == n[..len] {
            return len;
        }
    }
    0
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
            pending_open: String::new(),
            pending_close: String::new(),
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

    pub fn is_buffering_open(&self) -> bool {
        self.phase == ThinkingPhase::WaitingOpen && !self.pending_open.is_empty()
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

    pub fn flush(&mut self) -> Option<ThinkingAction> {
        if self.phase == ThinkingPhase::WaitingOpen && !self.pending_open.is_empty() {
            self.phase = ThinkingPhase::Answer;
            return Some(ThinkingAction::EmitAnswer(std::mem::take(
                &mut self.pending_open,
            )));
        }
        if self.phase == ThinkingPhase::InThinking && !self.pending_close.is_empty() {
            return Some(ThinkingAction::EmitThinking(std::mem::take(
                &mut self.pending_close,
            )));
        }
        None
    }

    fn process_in_thinking(&mut self, piece: &str) -> ThinkingAction {
        let close = self.dialect.close_marker();
        let close_core = close.trim_end_matches('\n');
        self.pending_close.push_str(piece);

        if !close_core.is_empty()
            && let Some(pos) = self.pending_close.find(close_core)
        {
            let before = self.pending_close[..pos].to_string();
            let after_raw = &self.pending_close[pos + close_core.len()..];
            let after = if close.ends_with('\n') {
                after_raw
                    .strip_prefix('\n')
                    .unwrap_or(after_raw)
                    .to_string()
            } else {
                after_raw.to_string()
            };
            self.pending_close.clear();
            self.phase = ThinkingPhase::Answer;
            return match (before.is_empty(), after.is_empty()) {
                (true, true) => ThinkingAction::Suppress,
                (false, true) => ThinkingAction::EmitThinking(before),
                (true, false) => ThinkingAction::EmitAnswer(after),
                (false, false) => ThinkingAction::EmitThinkingAndAnswer {
                    thinking: before,
                    answer: after,
                },
            };
        }

        let hold = if close_core.is_empty() {
            0
        } else {
            trailing_prefix_overlap(&self.pending_close, close_core)
        };
        let keep_from = self.pending_close.len().saturating_sub(hold);
        let emit_now = self.pending_close[..keep_from].to_string();
        self.pending_close.drain(..keep_from);

        self.thinking_tokens = self.thinking_tokens.saturating_add(1);
        if let ThinkingMode::BudgetTokens(limit) = self.mode
            && self.thinking_tokens >= limit
        {
            self.pending_close.clear();
            self.phase = ThinkingPhase::Answer;
            return ThinkingAction::InjectCloseAndSwitchToAnswer(close.to_string());
        }
        if emit_now.is_empty() {
            ThinkingAction::Suppress
        } else {
            ThinkingAction::EmitThinking(emit_now)
        }
    }

    pub fn on_token(&mut self, piece: &str) -> ThinkingAction {
        match self.phase {
            ThinkingPhase::Answer => ThinkingAction::EmitAnswer(piece.to_string()),
            ThinkingPhase::WaitingOpen => {
                let open = self.dialect.open_marker();
                if open.is_empty() {
                    self.phase = ThinkingPhase::Answer;
                    return ThinkingAction::EmitAnswer(piece.to_string());
                }
                self.pending_open.push_str(piece);
                if self.pending_open == open {
                    self.pending_open.clear();
                    self.phase = ThinkingPhase::InThinking;
                    return ThinkingAction::Suppress;
                }
                if let Some(rest) = self.pending_open.strip_prefix(open).map(str::to_owned) {
                    self.pending_open.clear();
                    self.phase = ThinkingPhase::InThinking;
                    return if rest.is_empty() {
                        ThinkingAction::Suppress
                    } else {
                        self.process_in_thinking(&rest)
                    };
                }
                if open.starts_with(&self.pending_open) {
                    return ThinkingAction::Suppress;
                }
                let answer_open = self.dialect.answer_open_marker();
                if !answer_open.is_empty() {
                    if self.pending_open == answer_open {
                        self.pending_open.clear();
                        self.phase = ThinkingPhase::Answer;
                        return ThinkingAction::Suppress;
                    }
                    if let Some(rest) = self
                        .pending_open
                        .strip_prefix(answer_open)
                        .map(str::to_owned)
                    {
                        self.pending_open.clear();
                        self.phase = ThinkingPhase::Answer;
                        return if rest.is_empty() {
                            ThinkingAction::Suppress
                        } else {
                            ThinkingAction::EmitAnswer(rest)
                        };
                    }
                    if answer_open.starts_with(&self.pending_open) {
                        return ThinkingAction::Suppress;
                    }
                }
                let flushed = std::mem::take(&mut self.pending_open);
                self.phase = ThinkingPhase::Answer;
                ThinkingAction::EmitAnswer(flushed)
            }
            ThinkingPhase::InThinking => self.process_in_thinking(piece),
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
    fn gemma_multi_token_open_and_close_markers_do_not_leak_reasoning() {
        let mut fsm = ThinkingBudgetFsm::new(
            ThinkingDialect::GemmaChannelThought,
            ThinkingMode::ModelDefault,
        );
        assert_eq!(fsm.on_token("<|channel>"), ThinkingAction::Suppress);
        assert_eq!(fsm.phase(), ThinkingPhase::WaitingOpen);
        assert!(fsm.is_buffering_open());
        assert_eq!(fsm.on_token("thought"), ThinkingAction::Suppress);
        assert_eq!(fsm.phase(), ThinkingPhase::WaitingOpen);
        assert_eq!(fsm.on_token("\n"), ThinkingAction::Suppress);
        assert_eq!(fsm.phase(), ThinkingPhase::InThinking);
        assert!(!fsm.grammar_active());

        assert_eq!(
            fsm.on_token("checking details"),
            ThinkingAction::EmitThinking("checking details".into())
        );
        assert_eq!(fsm.on_token("<channel"), ThinkingAction::Suppress);
        assert_eq!(fsm.phase(), ThinkingPhase::InThinking);
        assert_eq!(fsm.on_token("|>"), ThinkingAction::Suppress);
        assert_eq!(fsm.phase(), ThinkingPhase::Answer);
        assert!(fsm.grammar_active());
        assert_eq!(
            fsm.on_token("{\"ok\":true}"),
            ThinkingAction::EmitAnswer("{\"ok\":true}".into())
        );
    }

    #[test]
    fn non_matching_open_prefix_flushes_cleanly_to_answer() {
        let mut fsm = ThinkingBudgetFsm::new(
            ThinkingDialect::GemmaChannelThought,
            ThinkingMode::ModelDefault,
        );
        assert_eq!(fsm.on_token("<|channel>"), ThinkingAction::Suppress);
        assert_eq!(
            fsm.on_token("answer"),
            ThinkingAction::EmitAnswer("<|channel>answer".into())
        );
        assert_eq!(fsm.phase(), ThinkingPhase::Answer);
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

    #[test]
    fn muse_glimmer_dialect_parses_self_thinking_user_answer_and_direct_answer() {
        assert_eq!(
            ThinkingDialect::from_model_id("muse-glimmer-1.5-30b"),
            ThinkingDialect::MuseGlimmer
        );
        assert_eq!(
            ThinkingDialect::from_chat_template("<|start|>assistant to=self<|message|>"),
            ThinkingDialect::MuseGlimmer
        );

        let mut fsm =
            ThinkingBudgetFsm::new(ThinkingDialect::MuseGlimmer, ThinkingMode::ModelDefault);
        assert_eq!(fsm.on_token(" to="), ThinkingAction::Suppress);
        assert_eq!(fsm.on_token("self"), ThinkingAction::Suppress);
        assert_eq!(fsm.on_token("<|message|>"), ThinkingAction::Suppress);
        assert_eq!(fsm.phase(), ThinkingPhase::InThinking);
        assert!(!fsm.grammar_active());
        assert_eq!(
            fsm.on_token("plan step"),
            ThinkingAction::EmitThinking("plan step".into())
        );
        assert_eq!(fsm.on_token("<|eom|>"), ThinkingAction::Suppress);
        assert_eq!(fsm.on_token("<|start|>assistant"), ThinkingAction::Suppress);
        assert_eq!(
            fsm.on_token(" to=user<|message|>"),
            ThinkingAction::Suppress
        );
        assert_eq!(fsm.phase(), ThinkingPhase::Answer);
        assert!(fsm.grammar_active());
        assert_eq!(
            fsm.on_token("{\"ok\":true}"),
            ThinkingAction::EmitAnswer("{\"ok\":true}".into())
        );

        let mut direct =
            ThinkingBudgetFsm::new(ThinkingDialect::MuseGlimmer, ThinkingMode::ModelDefault);
        assert_eq!(direct.on_token(" to="), ThinkingAction::Suppress);
        assert_eq!(direct.on_token("user<|message|>"), ThinkingAction::Suppress);
        assert_eq!(direct.phase(), ThinkingPhase::Answer);
        assert!(direct.grammar_active());

        let hard_off = ThinkingBudgetFsm::new(ThinkingDialect::MuseGlimmer, ThinkingMode::HardOff);
        assert_eq!(hard_off.prompt_prefix(), " to=user<|message|>");
        assert!(hard_off.grammar_active());
    }
}
