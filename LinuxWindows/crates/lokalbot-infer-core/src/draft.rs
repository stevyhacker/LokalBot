use lokalbot_infer_proto::SpecMode;
use serde::{Deserialize, Serialize};

const MIN_EVAL_PROPOSED: u32 = 32;
const DEFAULT_BREAK_EVEN_ACCEPTANCE: f64 = 0.25;
const DFLASH2_BREAK_EVEN_ACCEPTANCE: f64 = 0.08;
const INITIAL_DRAFT_LEN: usize = 8;
const MIN_DRAFT_LEN: usize = 4;
const MAX_DRAFT_LEN: usize = 16;
const DFLASH2_DEFAULT_DRAFT_LEN: usize = 15;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModelArchClass {
    DenseSmall,
    HybridGdnSmall,
    LargeMoe,
    DenseLarge,
}

impl ModelArchClass {
    pub fn from_model_id(model_id: &str) -> Self {
        let lower = model_id.to_ascii_lowercase();
        if lower.contains("35b-a3b") || lower.contains("inkling-2") {
            Self::LargeMoe
        } else if lower.contains("qwen3.5-") {
            Self::HybridGdnSmall
        } else if lower.contains("27b")
            || lower.contains("12b")
            || lower.contains("30b")
            || lower.contains("glimmer")
        {
            Self::DenseLarge
        } else {
            Self::DenseSmall
        }
    }

    pub fn default_spec_mode(self, has_weight_drafter: bool) -> SpecMode {
        if has_weight_drafter {
            return SpecMode::Mtp;
        }
        match self {
            Self::LargeMoe => SpecMode::NgramMod,
            Self::HybridGdnSmall | Self::DenseSmall | Self::DenseLarge => SpecMode::Disabled,
        }
    }
}

pub struct SpecDraftController {
    configured_mode: SpecMode,
    active_mode: SpecMode,
    proposed: u32,
    accepted: u32,
    break_even_rate: f64,
    initial_draft_len: usize,
    max_draft_len: usize,
    fixed_block_len: bool,
    draft_len: usize,
}

impl SpecDraftController {
    pub fn with_mode(mode: SpecMode) -> Self {
        let default_max = match mode {
            SpecMode::DFlash2 | SpecMode::DSpark => DFLASH2_DEFAULT_DRAFT_LEN,
            _ => MAX_DRAFT_LEN,
        };
        Self::with_mode_and_limit(mode, default_max)
    }

    pub fn with_mode_and_limit(mode: SpecMode, max_draft_len: usize) -> Self {
        let fixed_block_len = matches!(mode, SpecMode::DFlash2 | SpecMode::DSpark);
        let max_len = max_draft_len.clamp(1, MAX_DRAFT_LEN);
        let initial_draft_len = if fixed_block_len {
            max_len
        } else {
            INITIAL_DRAFT_LEN.min(max_len)
        };
        let break_even_rate = if fixed_block_len {
            DFLASH2_BREAK_EVEN_ACCEPTANCE
        } else {
            DEFAULT_BREAK_EVEN_ACCEPTANCE
        };
        Self {
            configured_mode: mode,
            active_mode: mode,
            proposed: 0,
            accepted: 0,
            break_even_rate,
            initial_draft_len,
            max_draft_len: max_len,
            fixed_block_len,
            draft_len: initial_draft_len,
        }
    }

    pub fn for_model(model_id: &str, has_weight_drafter: bool) -> Self {
        let mode = ModelArchClass::from_model_id(model_id).default_spec_mode(has_weight_drafter);
        Self::with_mode(mode)
    }

    pub fn active_mode(&self) -> SpecMode {
        self.active_mode
    }

    pub fn current_draft_len(&self) -> usize {
        self.draft_len
    }

    pub fn acceptance_rate(&self) -> f64 {
        if self.proposed == 0 {
            1.0
        } else {
            f64::from(self.accepted) / f64::from(self.proposed)
        }
    }

    pub fn record_step(&mut self, proposed: u32, accepted: u32) -> SpecMode {
        if self.active_mode == SpecMode::Disabled {
            return SpecMode::Disabled;
        }
        let clamped_acc = accepted.min(proposed);
        self.proposed = self.proposed.saturating_add(proposed);
        self.accepted = self.accepted.saturating_add(clamped_acc);
        if proposed > 0 && !self.fixed_block_len {
            if clamped_acc == proposed {
                self.draft_len = (self.draft_len + 4).min(self.max_draft_len);
            } else if clamped_acc.saturating_mul(2) < proposed {
                self.draft_len = (self.draft_len / 2).max(MIN_DRAFT_LEN.min(self.max_draft_len));
            }
        }
        if self.proposed >= MIN_EVAL_PROPOSED && self.acceptance_rate() < self.break_even_rate {
            self.active_mode = SpecMode::Disabled;
        }
        self.active_mode
    }

    pub fn reset_for_request(&mut self) {
        self.active_mode = self.configured_mode;
        self.proposed = 0;
        self.accepted = 0;
        self.draft_len = self.initial_draft_len;
    }
}

#[derive(Clone, Copy, Debug)]
pub struct NgramDrafter {
    pub min_n: usize,
    pub max_n: usize,
    pub max_draft: usize,
}

impl Default for NgramDrafter {
    fn default() -> Self {
        Self {
            min_n: 3,
            max_n: 6,
            max_draft: MAX_DRAFT_LEN,
        }
    }
}

impl NgramDrafter {
    pub fn propose(&self, history: &[i32]) -> Vec<i32> {
        self.propose_up_to(history, self.max_draft)
    }

    pub fn propose_up_to(&self, history: &[i32], limit: usize) -> Vec<i32> {
        let len = history.len();
        let cap = limit.min(self.max_draft);
        if cap == 0 || self.min_n == 0 || len <= self.min_n {
            return Vec::new();
        }
        let max_n = self.max_n.min(len.saturating_sub(1));
        for n in (self.min_n..=max_n).rev() {
            let needle = &history[len - n..];
            let search_end = len - n;
            for start in (0..search_end).rev() {
                if &history[start..start + n] == needle {
                    let avail = search_end.saturating_sub(start + n);
                    let take = avail.min(cap);
                    if take > 0 {
                        return history[start + n..start + n + take].to_vec();
                    }
                }
            }
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ngram_drafter_finds_latest_continuation_and_falls_back_to_shorter_n() {
        let drafter = NgramDrafter::default();
        let history = vec![10, 20, 30, 40, 50, 60, 10, 20, 30, 99, 100, 10, 20, 30];
        assert_eq!(drafter.propose(&history), vec![99, 100]);

        let four_gram = vec![1, 2, 3, 4, 5, 6, 7, 8, 1, 2, 3, 4];
        assert_eq!(drafter.propose(&four_gram), vec![5, 6, 7, 8]);

        let no_match = vec![1, 2, 3, 4, 5, 6];
        assert!(drafter.propose(&no_match).is_empty());
    }

    #[test]
    fn skips_ngram_for_small_hybrid_gdn_and_enables_for_large_moe() {
        let qwen4 = SpecDraftController::for_model("qwen4-35b-a3b", false);
        assert_eq!(qwen4.active_mode(), SpecMode::NgramMod);

        let qwen35 = SpecDraftController::for_model("qwen3.5-4b-lokalbot-v4", false);
        assert_eq!(qwen35.active_mode(), SpecMode::Disabled);

        let mtp = SpecDraftController::for_model("qwen3.5-4b-lokalbot-v4", true);
        assert_eq!(mtp.active_mode(), SpecMode::Mtp);
    }

    #[test]
    fn self_gates_off_when_acceptance_drops_below_break_even() {
        let mut ctrl = SpecDraftController::for_model("qwen4-35b-a3b", false);
        assert_eq!(ctrl.record_step(16, 2), SpecMode::NgramMod);
        assert_eq!(ctrl.record_step(16, 2), SpecMode::Disabled);
        assert!(ctrl.acceptance_rate() < 0.25);

        ctrl.reset_for_request();
        assert_eq!(ctrl.active_mode(), SpecMode::NgramMod);
        assert_eq!(ctrl.current_draft_len(), 8);
        assert_eq!(ctrl.record_step(8, 8), SpecMode::NgramMod);
        assert_eq!(ctrl.current_draft_len(), 12);
        assert_eq!(ctrl.record_step(12, 12), SpecMode::NgramMod);
        assert_eq!(ctrl.current_draft_len(), 16);
        assert_eq!(ctrl.record_step(16, 4), SpecMode::NgramMod);
        assert_eq!(ctrl.current_draft_len(), 8);
    }

    #[test]
    fn dflash2_keeps_fixed_block_length_and_lower_break_even() {
        let mut ctrl = SpecDraftController::with_mode_and_limit(SpecMode::DFlash2, 15);
        assert_eq!(ctrl.active_mode(), SpecMode::DFlash2);
        assert_eq!(ctrl.current_draft_len(), 15);
        assert_eq!(ctrl.record_step(15, 3), SpecMode::DFlash2);
        assert_eq!(ctrl.current_draft_len(), 15);
        assert_eq!(ctrl.record_step(15, 2), SpecMode::DFlash2);
        assert_eq!(ctrl.record_step(15, 2), SpecMode::DFlash2);
        assert_eq!(ctrl.current_draft_len(), 15);

        let mut cold = SpecDraftController::with_mode_and_limit(SpecMode::DFlash2, 15);
        assert_eq!(cold.record_step(15, 0), SpecMode::DFlash2);
        assert_eq!(cold.record_step(15, 1), SpecMode::DFlash2);
        assert_eq!(cold.record_step(15, 0), SpecMode::Disabled);
        cold.reset_for_request();
        assert_eq!(cold.active_mode(), SpecMode::DFlash2);
        assert_eq!(cold.current_draft_len(), 15);
    }
}
