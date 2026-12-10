use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::ids::uuid_upper_serde;
use crate::model::outcomes::{ActionThread, Decision};
use crate::model::people::MeetingRef;
use crate::time::iso_seconds;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectCuration {
    #[serde(default = "one")]
    pub version: u32,
    #[serde(default)]
    pub tracked: Vec<TrackedProject>,
    #[serde(default)]
    pub hidden_names: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assignments: Vec<WorkAssignment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<MatchRule>,
}

fn one() -> u32 {
    1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedProject {
    #[serde(with = "uuid_upper_serde")]
    pub id: Uuid,
    pub name: String,
    #[serde(default)]
    pub other_names: Vec<String>,
    #[serde(with = "iso_seconds")]
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkAssignment {
    #[serde(with = "uuid_upper_serde")]
    pub id: Uuid,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        rename = "projectID",
        with = "uuid_upper_opt_serde"
    )]
    pub project_id: Option<Uuid>,
    pub day_key: String,
    #[serde(with = "iso_seconds")]
    pub start: DateTime<Utc>,
    #[serde(with = "iso_seconds")]
    pub end: DateTime<Utc>,
    #[serde(with = "iso_seconds")]
    pub created_at: DateTime<Utc>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MatchRuleKind {
    AgentProject,
    WindowTitle,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchRule {
    #[serde(with = "uuid_upper_serde")]
    pub id: Uuid,
    #[serde(rename = "projectID", with = "uuid_upper_serde")]
    pub project_id: Uuid,
    pub kind: MatchRuleKind,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(with = "iso_seconds")]
    pub created_at: DateTime<Utc>,
}

mod uuid_upper_opt_serde {
    use serde::{Deserialize, Deserializer, Serializer};
    use uuid::Uuid;

    pub fn serialize<S>(value: &Option<Uuid>, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match value {
            Some(id) => serializer.serialize_some(&crate::ids::uuid_upper(id)),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<Option<Uuid>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw: Option<String> = Option::deserialize(deserializer)?;
        match raw {
            Some(text) => Uuid::parse_str(&text)
                .map(Some)
                .map_err(serde::de::Error::custom),
            None => Ok(None),
        }
    }
}

impl TrackedProject {
    pub fn all_names(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.name).chain(self.other_names.iter())
    }
}

impl ProjectCuration {
    pub fn tracked_by_id(&self, id: Uuid) -> Option<&TrackedProject> {
        self.tracked.iter().find(|p| p.id == id)
    }

    pub fn tracked_named(&self, name: &str) -> Option<&TrackedProject> {
        let key = crate::people::normalized(name);
        if key.is_empty() {
            return None;
        }
        self.tracked
            .iter()
            .find(|p| p.all_names().any(|n| crate::people::normalized(n) == key))
    }

    pub fn assignments_for(&self, project_id: Uuid) -> Vec<&WorkAssignment> {
        self.assignments
            .iter()
            .filter(|a| a.project_id == Some(project_id))
            .collect()
    }

    pub fn rules_for(&self, project_id: Uuid) -> Vec<MatchRule> {
        self.rules
            .iter()
            .filter(|r| r.project_id == project_id)
            .cloned()
            .collect()
    }

    pub fn assignment_overlapping(
        &self,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> Option<&WorkAssignment> {
        self.assignments
            .iter()
            .filter(|a| a.end > start && a.start < end)
            .max_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id)))
    }

    pub fn assign_work(
        &mut self,
        day_key: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
        project_id: Option<Uuid>,
    ) -> bool {
        if end <= start {
            return false;
        }
        if let Some(id) = project_id
            && self.tracked_by_id(id).is_none()
        {
            return false;
        }
        carve_assignments(&mut self.assignments, day_key, start, end);
        self.assignments.push(WorkAssignment {
            id: Uuid::new_v4(),
            project_id,
            day_key: day_key.to_string(),
            start,
            end,
            created_at: crate::time::now_seconds(),
        });
        true
    }

    pub fn clear_work_assignment(
        &mut self,
        day_key: &str,
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    ) -> bool {
        if end <= start {
            return false;
        }
        carve_assignments(&mut self.assignments, day_key, start, end)
    }

    pub fn add_rule(
        &mut self,
        kind: MatchRuleKind,
        value: &str,
        app: Option<&str>,
        project_id: Uuid,
    ) -> bool {
        let cleaned: String = value.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.is_empty() || self.tracked_by_id(project_id).is_none() {
            return false;
        }
        let cleaned_app = app
            .map(|a| a.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|a| !a.is_empty());
        let match_key = rule_match_key(kind, &cleaned, cleaned_app.as_deref());
        self.rules
            .retain(|r| rule_match_key(r.kind, &r.value, r.app.as_deref()) != match_key);
        self.rules.push(MatchRule {
            id: Uuid::new_v4(),
            project_id,
            kind,
            value: cleaned,
            app: cleaned_app,
            created_at: crate::time::now_seconds(),
        });
        true
    }

    pub fn remove_rule(&mut self, id: Uuid) -> bool {
        let before = self.rules.len();
        self.rules.retain(|r| r.id != id);
        self.rules.len() != before
    }

    pub fn stop_tracking(&mut self, id: Uuid) -> bool {
        let before = self.tracked.len();
        self.tracked.retain(|p| p.id != id);
        if self.tracked.len() == before {
            return false;
        }
        self.assignments.retain(|a| a.project_id != Some(id));
        self.rules.retain(|r| r.project_id != id);
        true
    }

    pub fn merge(&mut self, source: Uuid, target: Uuid) -> bool {
        if source == target {
            return false;
        }
        let Some(source_project) = self.tracked.iter().find(|p| p.id == source).cloned() else {
            return false;
        };
        let Some(target_project) = self.tracked.iter_mut().find(|p| p.id == target) else {
            return false;
        };
        let names: Vec<String> = target_project
            .other_names
            .iter()
            .chain(source_project.all_names())
            .cloned()
            .collect();
        target_project.other_names = clean_other_names(&names, &target_project.name);
        self.tracked.retain(|p| p.id != source);
        for assignment in &mut self.assignments {
            if assignment.project_id == Some(source) {
                assignment.project_id = Some(target);
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut merged = Vec::new();
        for mut rule in std::mem::take(&mut self.rules) {
            if rule.project_id == source {
                rule.project_id = target;
            }
            let key = format!(
                "{}\u{1f}{}",
                rule.project_id,
                rule_match_key(rule.kind, &rule.value, rule.app.as_deref())
            );
            if seen.insert(key) {
                merged.push(rule);
            }
        }
        self.rules = merged;
        true
    }

    pub fn add_name(&mut self, name: &str, id: Uuid) -> bool {
        let Some(project) = self.tracked.iter_mut().find(|p| p.id == id) else {
            return false;
        };
        let mut names = project.other_names.clone();
        names.push(name.to_string());
        project.other_names = clean_other_names(&names, &project.name);
        true
    }
}

fn carve_assignments(
    assignments: &mut Vec<WorkAssignment>,
    day_key: &str,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
) -> bool {
    let mut changed = false;
    let mut next = Vec::with_capacity(assignments.len());
    for existing in assignments.drain(..) {
        if existing.day_key != day_key || existing.end <= start || existing.start >= end {
            next.push(existing);
            continue;
        }
        changed = true;
        if existing.start < start {
            next.push(WorkAssignment {
                id: Uuid::new_v4(),
                project_id: existing.project_id,
                day_key: existing.day_key.clone(),
                start: existing.start,
                end: start,
                created_at: existing.created_at,
            });
        }
        if existing.end > end {
            next.push(WorkAssignment {
                id: Uuid::new_v4(),
                project_id: existing.project_id,
                day_key: existing.day_key,
                start: end,
                end: existing.end,
                created_at: existing.created_at,
            });
        }
    }
    *assignments = next;
    changed
}

fn rule_match_key(kind: MatchRuleKind, value: &str, app: Option<&str>) -> String {
    let kind_name = match kind {
        MatchRuleKind::AgentProject => "agentProject",
        MatchRuleKind::WindowTitle => "windowTitle",
    };
    format!(
        "{kind_name}\u{1f}{}\u{1f}{}",
        crate::people::normalized(value),
        crate::people::normalized(app.unwrap_or(""))
    )
}

pub fn clean_other_names(names: &[String], excluding: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    seen.insert(crate::people::normalized(excluding));
    names
        .iter()
        .map(|n| n.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|n| {
            let key = crate::people::normalized(n);
            !key.is_empty() && seen.insert(key)
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ProjectSourceKind {
    Meeting,
    Review,
    Digest,
    Agent,
    Timeline,
    Moment,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    #[serde(rename = "projectID")]
    pub project_id: String,
    pub overview: String,
    #[serde(default)]
    pub points: Vec<ProjectPoint>,
    #[serde(default)]
    pub open_questions: Vec<String>,
    #[serde(default, rename = "meetingIDs")]
    pub meeting_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_day_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence_sources: Vec<ProjectSourceKind>,
    #[serde(default)]
    pub evidence_fingerprint: String,
    #[serde(with = "iso_seconds")]
    pub generated_at: DateTime<Utc>,
    #[serde(default)]
    pub engine_name: String,
    #[serde(default)]
    pub location: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPoint {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "meetingID")]
    pub meeting_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_kind: Option<ProjectSourceKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_title: Option<String>,
}

impl ProjectPoint {
    pub fn resolved_source_kind(&self) -> ProjectSourceKind {
        if let Some(kind) = self.source_kind {
            return kind;
        }
        if self.meeting_id.is_some() {
            ProjectSourceKind::Meeting
        } else if self.day_key.is_some() {
            ProjectSourceKind::Timeline
        } else {
            ProjectSourceKind::Review
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectKind {
    Tracked,
    Suggested,
    SuggestedReview,
    SuggestedWork,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewNote {
    pub name: String,
    pub status: String,
    pub last_active_day: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectMention {
    pub meeting_id: Uuid,
    pub text: String,
    pub seek: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectWindowTime {
    pub app: String,
    pub title: String,
    pub seconds: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectAgentWork {
    pub id: String,
    pub day_key: String,
    pub date: DateTime<Utc>,
    pub agent: String,
    pub project: String,
    pub branch: Option<String>,
    pub title: String,
    pub prompts: Vec<String>,
    pub final_reply: Option<String>,
    pub changed_file_count: usize,
    pub opened_pull_requests: Vec<String>,
    pub merged_pull_requests: usize,
    pub commits: usize,
    pub active_seconds: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectDigestKind {
    FocusBlock,
    Decision,
    Blocker,
    FollowUp,
    Highlight,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectDigestEntry {
    pub id: String,
    pub day_key: String,
    pub date: DateTime<Utc>,
    pub kind: ProjectDigestKind,
    pub title: Option<String>,
    pub text: String,
    pub status: Option<String>,
    pub time_range: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectWorkSession {
    pub id: String,
    pub day_key: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub duration: f64,
    pub title: String,
    pub apps: Vec<String>,
    pub is_assigned: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectScreenMoment {
    pub id: i64,
    pub day_key: String,
    pub timestamp: DateTime<Utc>,
    pub app: String,
    pub window_title: String,
    pub excerpt: String,
    pub is_saved: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProjectProfile {
    pub id: String,
    pub kind: ProjectKind,
    pub name: String,
    pub other_names: Vec<String>,
    pub meetings: Vec<MeetingRef>,
    pub mentions: Vec<ProjectMention>,
    pub my_actions: Vec<ActionThread>,
    pub others_actions: Vec<ActionThread>,
    pub older_others_actions: Vec<ActionThread>,
    pub decisions: Vec<(MeetingRef, Decision)>,
    pub people: Vec<String>,
    pub week_seconds: f64,
    pub days: Vec<(String, f64)>,
    pub windows: Vec<ProjectWindowTime>,
    pub window_count: usize,
    pub last_active: Option<DateTime<Utc>>,
    pub summary: Option<ProjectSummary>,
    pub review_notes: Vec<ReviewNote>,
    pub agent_work: Vec<ProjectAgentWork>,
    pub digest_entries: Vec<ProjectDigestEntry>,
    pub work_sessions: Vec<ProjectWorkSession>,
    pub screen_moments: Vec<ProjectScreenMoment>,
    pub rules: Vec<MatchRule>,
}

impl ProjectProfile {
    pub fn is_tracked(&self) -> bool {
        self.kind == ProjectKind::Tracked
    }

    pub fn has_timeline_work(&self) -> bool {
        !self.agent_work.is_empty()
            || !self.digest_entries.is_empty()
            || !self.work_sessions.is_empty()
            || !self.screen_moments.is_empty()
    }

    pub fn tracked_id(&self) -> Option<Uuid> {
        self.id
            .strip_prefix("tracked:")
            .and_then(|id| Uuid::parse_str(id).ok())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracked(id: u128, name: &str, others: &[&str]) -> TrackedProject {
        TrackedProject {
            id: Uuid::from_u128(id),
            name: name.to_string(),
            other_names: others.iter().map(|s| s.to_string()).collect(),
            created_at: chrono::TimeZone::with_ymd_and_hms(&Utc, 2026, 10, 1, 9, 0, 0).unwrap(),
        }
    }

    #[test]
    fn merging_moves_every_name_to_the_target() {
        let mut curation = ProjectCuration {
            version: 1,
            tracked: vec![
                tracked(1, "Atlas", &["Orion"]),
                tracked(2, "Project X", &["Atlas Web", "orion"]),
            ],
            hidden_names: Vec::new(),
            assignments: Vec::new(),
            rules: Vec::new(),
        };
        assert!(!curation.merge(Uuid::from_u128(1), Uuid::from_u128(1)));
        assert!(!curation.merge(Uuid::from_u128(9), Uuid::from_u128(1)));
        assert!(curation.merge(Uuid::from_u128(1), Uuid::from_u128(2)));
        assert_eq!(curation.tracked.len(), 1);
        assert_eq!(curation.tracked[0].name, "Project X");
        assert_eq!(
            curation.tracked[0].other_names,
            vec!["Atlas Web", "orion", "Atlas"],
            "a repeated name is kept once, spelled as the target had it"
        );
    }

    #[test]
    fn other_names_are_cleaned() {
        let names = vec![
            "  Atlas ".to_string(),
            "atlas".to_string(),
            "Orion".to_string(),
            "Project X".to_string(),
        ];
        assert_eq!(
            clean_other_names(&names, "Project X"),
            vec!["Atlas".to_string(), "Orion".to_string()]
        );
    }

    #[test]
    fn suggestions_become_other_names() {
        let mut curation = ProjectCuration {
            version: 1,
            tracked: vec![tracked(1, "Atlas", &[])],
            hidden_names: Vec::new(),
            assignments: Vec::new(),
            rules: Vec::new(),
        };
        assert!(curation.add_name("  Project   X ", Uuid::from_u128(1)));
        assert!(curation.add_name("atlas", Uuid::from_u128(1)));
        assert_eq!(curation.tracked[0].other_names, vec!["Project X"]);
        assert!(curation.tracked_named("project x").is_some());
        assert!(curation.tracked_named("ATLAS").is_some());
        assert!(curation.tracked_named("Orion").is_none());
    }

    #[test]
    fn curation_reads_and_writes_the_mac_format() {
        let mac = r#"{
  "hiddenNames" : [
    "standup"
  ],
  "tracked" : [
    {
      "createdAt" : "2026-10-01T09:00:00Z",
      "id" : "00000000-0000-0000-0000-00000000000A",
      "name" : "Atlas",
      "otherNames" : [
        "Orion"
      ]
    }
  ],
  "version" : 1
}"#;
        let curation: ProjectCuration = serde_json::from_str(mac).unwrap();
        assert_eq!(curation.tracked[0].other_names, vec!["Orion"]);
        let json = serde_json::to_value(&curation).unwrap();
        assert_eq!(
            json,
            serde_json::from_str::<serde_json::Value>(mac).unwrap()
        );
    }

    #[test]
    fn assign_and_clear_work_split_overlapping_intervals() {
        let atlas = Uuid::from_u128(1);
        let beta = Uuid::from_u128(2);
        let mut curation = ProjectCuration {
            version: 1,
            tracked: vec![tracked(1, "Atlas", &[]), tracked(2, "Beta", &[])],
            hidden_names: Vec::new(),
            assignments: Vec::new(),
            rules: Vec::new(),
        };
        let base = crate::time::parse_iso("2026-05-27T09:00:00Z").unwrap();
        let at = |mins: i64| base + chrono::Duration::minutes(mins);

        assert!(curation.assign_work("2026-05-27", at(0), at(90), None));
        assert!(curation.assign_work("2026-05-27", at(0), at(45), Some(atlas)));
        curation.assignments.sort_by_key(|a| a.start);
        assert_eq!(curation.assignments.len(), 2);
        assert_eq!(curation.assignments[0].project_id, Some(atlas));
        assert_eq!(
            (curation.assignments[0].start, curation.assignments[0].end),
            (at(0), at(45))
        );
        assert_eq!(curation.assignments[1].project_id, None);
        assert_eq!(
            (curation.assignments[1].start, curation.assignments[1].end),
            (at(45), at(90))
        );

        assert!(curation.assign_work("2026-05-27", at(15), at(30), Some(beta)));
        curation.assignments.sort_by_key(|a| a.start);
        assert_eq!(
            curation
                .assignments
                .iter()
                .map(|a| (a.project_id, a.start, a.end))
                .collect::<Vec<_>>(),
            vec![
                (Some(atlas), at(0), at(15)),
                (Some(beta), at(15), at(30)),
                (Some(atlas), at(30), at(45)),
                (None, at(45), at(90)),
            ]
        );

        assert!(curation.clear_work_assignment("2026-05-27", at(45), at(60)));
        curation.assignments.sort_by_key(|a| a.start);
        assert_eq!(curation.assignments.len(), 4);
        assert_eq!(curation.assignments[3].project_id, None);
        assert_eq!(
            (curation.assignments[3].start, curation.assignments[3].end),
            (at(60), at(90))
        );
    }
}
