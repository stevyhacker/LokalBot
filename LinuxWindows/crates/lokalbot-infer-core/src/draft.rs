use lokalbot_infer_proto::SpecMode;
use serde::{Deserialize, Serialize};

const MIN_EVAL_PROPOSED: u32 = 32;
const DEFAULT_BREAK_EVEN_ACCEPTANCE: f64 = 0.25;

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
        } else if lower.contains("27b") || lower.contains("12b") {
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
}

impl SpecDraftController {
    pub fn with_mode(mode: SpecMode) -> Self {
        Self {
            configured_mode: mode,
            active_mode: mode,
            proposed: 0,
            accepted: 0,
            break_even_rate: DEFAULT_BREAK_EVEN_ACCEPTANCE,
        }
    }

    pub fn for_model(model_id: &str, has_weight_drafter: bool) -> Self {
        let mode = ModelArchClass::from_model_id(model_id).default_spec_mode(has_weight_drafter);
        Self::with_mode(mode)
    }

    pub fn active_mode(&self) -> SpecMode {
        self.active_mode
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
        self.proposed = self.proposed.saturating_add(proposed);
        self.accepted = self.accepted.saturating_add(accepted.min(proposed));
        if self.proposed >= MIN_EVAL_PROPOSED && self.acceptance_rate() < self.break_even_rate {
            self.active_mode = SpecMode::Disabled;
        }
        self.active_mode
    }

    pub fn reset_for_request(&mut self) {
        self.active_mode = self.configured_mode;
        self.proposed = 0;
        self.accepted = 0;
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
            max_n: 4,
            max_draft: 4,
        }
    }
}

impl NgramDrafter {
    pub fn propose(&self, history: &[i32]) -> Vec<i32> {
        let len = history.len();
        if self.max_draft == 0 || self.min_n == 0 || len <= self.min_n {
            return Vec::new();
        }
        let max_n = self.max_n.min(len.saturating_sub(1));
        for n in (self.min_n..=max_n).rev() {
            let needle = &history[len - n..];
            let search_end = len - n;
            for start in (0..search_end).rev() {
                if &history[start..start + n] == needle {
                    let avail = search_end.saturating_sub(start + n);
                    let take = avail.min(self.max_draft);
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
        assert_eq!(ctrl.record_step(40, 28), SpecMode::NgramMod);
    }
}
