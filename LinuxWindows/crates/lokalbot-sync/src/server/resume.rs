use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

const MAX_STEPS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Position {
    pub sort_key: String,
    pub rank: i64,
    pub seq: u64,
}

impl Ord for Position {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .sort_key
            .cmp(&self.sort_key)
            .then_with(|| self.rank.cmp(&other.rank))
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

impl PartialOrd for Position {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub(crate) struct ChangedKey {
    pub kind: String,
    pub key: String,
    pub position: Position,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Step {
    pub snapshot: u64,
    pub mark: String,
    pub upto: Position,
}

impl Step {
    fn covers(&self, position: &Position) -> bool {
        position.seq <= self.snapshot && *position <= self.upto
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Resume {
    pub after: u64,
    pub steps: Vec<Step>,
}

impl Resume {
    pub fn parse(token: &str) -> Option<Self> {
        serde_json::from_str(token).ok()
    }

    pub fn covers(&self, position: &Position) -> bool {
        self.steps.iter().any(|step| step.covers(position))
    }

    pub fn advanced(&self, newest: Step) -> Self {
        let mut deeper: Vec<Step> = self
            .steps
            .iter()
            .filter(|step| step.upto > newest.upto)
            .cloned()
            .collect();
        deeper.sort_by(|a, b| b.upto.cmp(&a.upto));
        deeper.truncate(MAX_STEPS - 1);
        deeper.push(newest);
        Self {
            after: self.after,
            steps: deeper,
        }
    }

    pub fn token(&self) -> Option<String> {
        serde_json::to_string(self).ok()
    }
}

pub(crate) struct CatchUp {
    pub snapshot: u64,
    pub resume: Resume,
    pub keys: Vec<ChangedKey>,
}
