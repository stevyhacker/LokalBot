use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::time::Instant;

use chrono::{DateTime, Utc};
use lokalbot_core::settings::GenerationBudget;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CallTelemetry {
    pub stage: String,
    pub outcome: String,
    pub wall_seconds: f64,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub truncated: bool,
    pub content_chars: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationTelemetry {
    pub stage: String,
    pub complete_envelope: bool,
    pub has_more: Option<bool>,
    pub truncated: bool,
    pub raw_notes: usize,
    pub raw_actions: usize,
    pub raw_decisions: usize,
    pub notes: usize,
    pub actions: usize,
    pub decisions: usize,
    pub open_questions: usize,
    pub rejections: BTreeMap<String, usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsReport {
    pub version: u32,
    pub attempt_id: String,
    pub started_at: String,
    pub model: Option<String>,
    pub transcript_revision: Option<String>,
    pub planned_parts: Option<usize>,
    pub may_reason: bool,
    pub outcome: String,
    pub elapsed_seconds: f64,
    pub requests: usize,
    pub reserved_input_tokens: u64,
    pub accounted_output_tokens: u64,
    pub calls: Vec<CallTelemetry>,
    pub validations: Vec<ValidationTelemetry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllowanceGrant {
    id: u64,
    pub tokens: u32,
}

#[derive(Debug, thiserror::Error)]
#[error(
    "Notes reached their processing limit. Source-linked progress was saved; summarize again to continue."
)]
pub struct Exhausted;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub seconds: f64,
    pub requests: usize,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub scales_with_parts: bool,
}

impl Limits {
    pub fn for_preset(preset: GenerationBudget) -> Self {
        match preset {
            GenerationBudget::Conservative => Self {
                seconds: 300.0,
                requests: 6,
                input_tokens: 125_000,
                output_tokens: 12_288,
                scales_with_parts: false,
            },
            GenerationBudget::Standard => Self {
                seconds: 600.0,
                requests: 12,
                input_tokens: 250_000,
                output_tokens: 24_576,
                scales_with_parts: true,
            },
            GenerationBudget::Generous => Self {
                seconds: 1_800.0,
                requests: 36,
                input_tokens: 750_000,
                output_tokens: 73_728,
                scales_with_parts: true,
            },
            GenerationBudget::Unlimited => Self {
                seconds: 21_600.0,
                requests: 10_000,
                input_tokens: 100_000_000,
                output_tokens: 10_000_000,
                scales_with_parts: false,
            },
        }
    }
}

const PARTS_PER_BUDGET: f64 = 4.0;
const TOKENS_PER_SECOND: f64 = 35.0;

pub struct Budget {
    limits: Limits,
    attempt_id: Uuid,
    started_at: DateTime<Utc>,
    started: Instant,
    model: Option<String>,
    transcript_revision: Option<String>,
    planned_parts: Option<usize>,
    requests: usize,
    input_tokens: u64,
    output_tokens: u64,
    scale: f64,
    may_reason: bool,
    next_grant_id: u64,
    held_allowances: HashMap<u64, u64>,
    calls: Vec<CallTelemetry>,
    validations: Vec<ValidationTelemetry>,
}

impl Budget {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            attempt_id: Uuid::new_v4(),
            started_at: Utc::now(),
            started: Instant::now(),
            model: None,
            transcript_revision: None,
            planned_parts: None,
            requests: 0,
            input_tokens: 0,
            output_tokens: 0,
            scale: 1.0,
            may_reason: false,
            next_grant_id: 0,
            held_allowances: HashMap::new(),
            calls: Vec::new(),
            validations: Vec::new(),
        }
    }

    fn held_requests(&self) -> usize {
        self.held_allowances.len()
    }

    fn held_output_tokens(&self) -> u64 {
        self.held_allowances.values().copied().sum()
    }

    pub fn allow_reasoning(&mut self) {
        self.may_reason = true;
    }

    fn reasoning_factor(&self) -> f64 {
        if self.may_reason { 2.0 } else { 1.0 }
    }

    pub fn record_plan(&mut self, parts: usize, standard_parts: f64) {
        self.planned_parts = Some(parts);
        if self.limits.scales_with_parts {
            self.scale =
                (parts as f64).max(standard_parts).max(PARTS_PER_BUDGET) / PARTS_PER_BUDGET;
        }
    }

    pub fn record_metadata(&mut self, model: String, transcript_revision: String) {
        self.model = Some(model);
        self.transcript_revision = Some(transcript_revision);
    }

    pub fn record_call(&mut self, call: CallTelemetry) {
        self.calls.push(call);
    }

    pub fn record_validation(&mut self, validation: ValidationTelemetry) {
        self.validations.push(validation);
    }

    pub fn report(&self, outcome: &str) -> MetricsReport {
        MetricsReport {
            version: 2,
            attempt_id: self.attempt_id.to_string(),
            started_at: self.started_at.to_rfc3339(),
            model: self.model.clone(),
            transcript_revision: self.transcript_revision.clone(),
            planned_parts: self.planned_parts,
            may_reason: self.may_reason,
            outcome: outcome.to_string(),
            elapsed_seconds: (self.started.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
            requests: self.requests,
            reserved_input_tokens: self.input_tokens,
            accounted_output_tokens: self.output_tokens,
            calls: self.calls.clone(),
            validations: self.validations.clone(),
        }
    }

    pub fn save_metrics(&self, dir: &Path, outcome: &str) {
        if !dir.exists() {
            return;
        }
        let report = self.report(outcome);
        if let Ok(bytes) = serde_json::to_vec_pretty(&report) {
            let tmp = dir.join(format!(".notes-generation-metrics-{}.tmp", self.attempt_id));
            if std::fs::write(&tmp, &bytes).is_ok() {
                let _ = std::fs::rename(&tmp, dir.join("notes-generation-metrics.json"));
            }
        }
    }

    fn request_limit(&self) -> usize {
        (self.limits.requests as f64 * self.scale).ceil() as usize
    }

    fn input_limit(&self) -> u64 {
        (self.limits.input_tokens as f64 * self.scale).ceil() as u64
    }

    fn output_limit(&self) -> u64 {
        (self.limits.output_tokens as f64 * self.scale * self.reasoning_factor()).ceil() as u64
    }

    pub fn remaining_seconds(&self) -> f64 {
        (self.limits.seconds * self.scale * self.reasoning_factor()
            - self.started.elapsed().as_secs_f64())
        .max(0.0)
    }

    pub fn allowance(
        &self,
        remaining_parts: usize,
        desired: u32,
        minimum: u32,
    ) -> Result<u32, Exhausted> {
        let limit = self.request_limit();
        let active_requests = self.requests + self.held_requests();
        let processable = ((limit + 1).saturating_sub(active_requests) / 2).max(1);
        let parts = remaining_parts.max(1).min(processable) as u64;
        let share = self.reasoning_factor() as u64;
        let remaining_output = self
            .output_limit()
            .saturating_sub(self.output_tokens + self.held_output_tokens());
        let output_room = remaining_output / parts / share;
        let time_room =
            (self.remaining_seconds() * TOKENS_PER_SECOND / parts as f64) as u64 / share;
        let available = u64::from(desired).min(output_room).min(time_room);
        if active_requests >= limit || available < u64::from(minimum.max(512)) {
            return Err(Exhausted);
        }
        Ok(available as u32)
    }

    pub fn hold_allowance(
        &mut self,
        remaining_parts: usize,
        desired: u32,
        minimum: u32,
    ) -> Result<AllowanceGrant, Exhausted> {
        let tokens = self.allowance(remaining_parts, desired, minimum)?;
        let share = self.reasoning_factor() as u64;
        self.next_grant_id += 1;
        let id = self.next_grant_id;
        self.held_allowances.insert(id, u64::from(tokens) * share);
        Ok(AllowanceGrant { id, tokens })
    }

    pub fn release_allowance(&mut self, grant: AllowanceGrant) {
        self.held_allowances.remove(&grant.id);
    }

    pub fn reserve(&mut self, input: u64, output: u64) -> Result<(), Exhausted> {
        self.reserve_with_grant(None, input, output)
    }

    pub fn reserve_with_grant(
        &mut self,
        grant: Option<AllowanceGrant>,
        input: u64,
        output: u64,
    ) -> Result<(), Exhausted> {
        if let Some(grant) = grant {
            self.held_allowances.remove(&grant.id);
        }
        if self.remaining_seconds() <= 0.0
            || self.requests + self.held_requests() >= self.request_limit()
            || self.input_tokens + input > self.input_limit()
            || self.output_tokens + self.held_output_tokens() + output > self.output_limit()
        {
            return Err(Exhausted);
        }
        self.requests += 1;
        self.input_tokens += input;
        self.output_tokens += output;
        Ok(())
    }

    pub fn finish(&mut self, reserved: u64, actual: Option<u64>) {
        if let Some(actual) = actual {
            self.output_tokens = (self.output_tokens + actual).saturating_sub(reserved);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_limits_scale_with_long_meetings() {
        let mut budget = Budget::new(Limits::for_preset(GenerationBudget::Standard));
        budget.record_plan(8, 8.0);
        assert_eq!(budget.request_limit(), 24);
        assert_eq!(budget.allowance(8, 4_096, 512).unwrap(), 4_096);
        let mut small = Budget::new(Limits::for_preset(GenerationBudget::Conservative));
        small.record_plan(8, 8.0);
        assert_eq!(small.request_limit(), 6);
        let allowance = small.allowance(8, 8_192, 512).unwrap();
        assert!((3_400..=3_500).contains(&allowance), "{allowance}");
    }

    #[test]
    fn reservations_exhaust_the_job() {
        let mut budget = Budget::new(Limits {
            seconds: 600.0,
            requests: 2,
            input_tokens: 1_000,
            output_tokens: 2_000,
            scales_with_parts: false,
        });
        budget.reserve(400, 1_000).unwrap();
        budget.finish(1_000, Some(200));
        budget.reserve(400, 1_000).unwrap();
        assert!(budget.reserve(1, 1).is_err());
        assert!(budget.allowance(1, 4_096, 512).is_err());
    }

    #[test]
    fn a_job_that_may_reason_doubles_its_limits_and_keeps_answer_sizes() {
        let limits = Limits {
            seconds: 600.0,
            requests: 4,
            input_tokens: 10_000,
            output_tokens: 8_000,
            scales_with_parts: false,
        };
        let plain = Budget::new(limits);
        let mut reasoning = Budget::new(limits);
        reasoning.allow_reasoning();
        assert_eq!(
            plain.allowance(2, 16_384, 512).unwrap(),
            reasoning.allowance(2, 16_384, 512).unwrap()
        );
        assert_eq!(reasoning.allowance(2, 16_384, 512).unwrap(), 4_000);
        assert!(reasoning.remaining_seconds() > 600.0);
        assert!(Budget::new(limits).reserve(0, 16_000).is_err());
        reasoning.reserve(0, 16_000).unwrap();
    }

    #[test]
    fn a_retried_request_charges_both_attempts() {
        let mut budget = Budget::new(Limits {
            seconds: 600.0,
            requests: 3,
            input_tokens: 1_000,
            output_tokens: 3_000,
            scales_with_parts: false,
        });
        budget.reserve(400, 2_000).unwrap();
        budget.finish(2_000, Some(2_000));
        budget.reserve(400, 1_000).unwrap();
        budget.finish(1_000, Some(300));
        assert!(
            budget.reserve(201, 0).is_err(),
            "both attempts' input counts"
        );
        assert!(
            budget.reserve(0, 701).is_err(),
            "both attempts' output counts"
        );
        budget.reserve(200, 700).unwrap();
        assert!(
            budget.reserve(0, 0).is_err(),
            "two attempts count as two requests"
        );
    }

    #[test]
    fn held_allowances_prevent_overlapping_reservations() {
        let mut budget = Budget::new(Limits {
            seconds: 600.0,
            requests: 4,
            input_tokens: 10_000,
            output_tokens: 6_000,
            scales_with_parts: false,
        });
        let first = budget.hold_allowance(2, 4_096, 512).unwrap();
        assert_eq!(first.tokens, 3_000);
        let second = budget.hold_allowance(1, 4_096, 512).unwrap();
        assert_eq!(second.tokens, 3_000);
        assert!(budget.hold_allowance(1, 4_096, 512).is_err());
        budget
            .reserve_with_grant(Some(first), 1_000, u64::from(first.tokens))
            .unwrap();
        budget
            .reserve_with_grant(Some(second), 1_000, u64::from(second.tokens))
            .unwrap();
    }

    #[test]
    fn metrics_report_records_calls_validations_and_saves_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut budget = Budget::new(Limits::for_preset(GenerationBudget::Standard));
        budget.record_metadata("test-model".into(), "rev-abc".into());
        budget.record_plan(2, 2.0);
        budget.reserve(500, 1_000).unwrap();
        budget.finish(1_000, Some(320));
        budget.record_call(CallTelemetry {
            stage: "extract-1".into(),
            outcome: "ok".into(),
            wall_seconds: 1.25,
            input_tokens: Some(480),
            output_tokens: Some(320),
            truncated: false,
            content_chars: 900,
        });
        let mut rejections = BTreeMap::new();
        rejections.insert("unsupported_commitment".into(), 2);
        budget.record_validation(ValidationTelemetry {
            stage: "extract-1".into(),
            complete_envelope: true,
            has_more: Some(false),
            truncated: false,
            raw_notes: 4,
            raw_actions: 3,
            raw_decisions: 1,
            notes: 4,
            actions: 1,
            decisions: 1,
            open_questions: 0,
            rejections,
        });
        budget.save_metrics(dir.path(), "complete");
        let saved: MetricsReport = serde_json::from_slice(
            &std::fs::read(dir.path().join("notes-generation-metrics.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(saved.version, 2);
        assert_eq!(saved.requests, 1);
        assert_eq!(saved.planned_parts, Some(2));
        assert_eq!(saved.calls.len(), 1);
        assert_eq!(saved.validations.len(), 1);
        assert_eq!(saved.validations[0].raw_actions, 3);
        assert_eq!(saved.validations[0].actions, 1);
        assert_eq!(
            saved.validations[0]
                .rejections
                .get("unsupported_commitment"),
            Some(&2)
        );
    }
}
