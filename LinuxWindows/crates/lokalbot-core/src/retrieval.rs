use crate::{DocKind, Library, Meeting, SearchHit, SearchQuery, ids, time};
use anyhow::Result;
use chrono::{DateTime, Utc};
use lokalbot_retrieval::{Query, desktop};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[derive(Clone, Debug, Default)]
pub struct MeetingRetrieval {
    pub allowed: HashSet<Uuid>,
    pub actions: Vec<SearchHit>,
    pub projects: HashSet<Uuid>,
    pub aliases: Vec<String>,
    pub original: bool,
    pub mixed: bool,
    pub requests_actions: bool,
    pub started: HashMap<Uuid, DateTime<Utc>>,
}

impl MeetingRetrieval {
    pub fn matching_owners(question: &str, owners: &[String], mine: &[bool]) -> Vec<bool> {
        Query::parse(question).owner_matches(owners, mine)
    }

    pub fn is_mixed(question: &str) -> bool {
        Query::parse(question).mixed
    }

    pub fn has_date_filter(question: &str) -> bool {
        Query::parse(question).dates != Default::default()
    }

    pub fn new<'a>(
        library: &Library,
        question: &str,
        meetings: impl IntoIterator<Item = &'a Meeting>,
    ) -> Result<Self> {
        let query = Query::parse(question);
        let deleted = library.deleted_meeting_ids();
        let mut started: HashMap<_, _> = meetings
            .into_iter()
            .filter(|m| {
                !m.is_merged_source()
                    && !deleted.contains(&m.id)
                    && (query.dates == Default::default()
                        || query.dates.contains(time::local_day(m.started_at)))
            })
            .map(|m| (m.id, m.started_at))
            .collect();
        let ids = started.keys().map(ids::uuid_upper).collect();
        let evidence = library.with_db(|db| {
            if !crate::timeline::table_exists(db, "meeting_retrieval")? {
                return Ok(Default::default());
            }
            Ok(desktop::retrieve(db, library.paths().root(), &query, &ids)?)
        })?;
        started.retain(|id, _| !evidence.excluded.contains(&ids::uuid_upper(id)));
        let projects = evidence
            .projects
            .iter()
            .filter_map(|id| Uuid::parse_str(id).ok())
            .collect();
        let mut actions: Vec<_> = evidence
            .actions
            .into_iter()
            .filter_map(|(id, text)| {
                let meeting_id = Uuid::parse_str(&id).ok()?;
                Some(SearchHit {
                    meeting_id,
                    kind: DocKind::Outcome,
                    start: None,
                    speaker: None,
                    snippet: text.chars().take(600).collect(),
                    text,
                    rank: 0.0,
                })
            })
            .collect();
        actions.sort_by(|a, b| {
            let order = started[&b.meeting_id].cmp(&started[&a.meeting_id]);
            (if query.original {
                order.reverse()
            } else {
                order
            })
            .then(a.meeting_id.cmp(&b.meeting_id))
        });
        let mut seen = HashSet::new();
        let (mut first, rest): (Vec<_>, Vec<_>) = actions
            .into_iter()
            .partition(|hit| seen.insert(hit.meeting_id));
        first.extend(rest);
        let actions = first;
        Ok(Self {
            allowed: started.keys().copied().collect(),
            started,
            actions,
            projects,
            aliases: evidence.aliases,
            original: query.original,
            mixed: query.mixed,
            requests_actions: query.actions,
        })
    }

    pub fn scoped_ids(&self) -> HashSet<Uuid> {
        if self.mixed || self.actions.is_empty() {
            self.allowed.clone()
        } else {
            self.actions.iter().map(|a| a.meeting_id).collect()
        }
    }

    pub fn search(&self, library: &Library, query: &SearchQuery) -> Result<Vec<SearchHit>> {
        let in_scope = |id: &Uuid| {
            query
                .meeting_ids
                .as_ref()
                .is_none_or(|group| group.contains(id))
                && self.started.get(id).is_some_and(|date| {
                    query.since.is_none_or(|s| *date >= s) && query.until.is_none_or(|u| *date < u)
                })
        };
        let mut actions = Vec::new();
        if !self.actions.is_empty()
            && query
                .kinds
                .as_ref()
                .is_none_or(|k| k.contains(&DocKind::Outcome))
        {
            let deleted = library.deleted_meeting_ids();
            actions = self
                .actions
                .iter()
                .filter(|h| in_scope(&h.meeting_id) && !deleted.contains(&h.meeting_id))
                .take(query.limit)
                .cloned()
                .collect();
            if !self.mixed {
                return Ok(actions);
            }
        }
        let mut scoped = query.clone();
        scoped.meeting_ids = Some(self.allowed.iter().copied().filter(in_scope).collect());
        let mut hits = library.search(&scoped)?;
        if !self.projects.is_empty() {
            if !hits.iter().any(|h| self.projects.contains(&h.meeting_id)) {
                let mut alias_query = scoped.clone();
                alias_query.meeting_ids =
                    Some(self.projects.iter().copied().filter(in_scope).collect());
                alias_query.text = self.aliases.join(" ");
                let mut extra =
                    library.search_with_mode(&alias_query, crate::search::MatchMode::Any)?;
                extra.extend(hits);
                extra.truncate(query.limit);
                hits = extra;
            }
            hits.sort_by_key(|hit| !self.projects.contains(&hit.meeting_id));
        }
        if !actions.is_empty() {
            let keep = actions.len().min(query.limit.div_ceil(2));
            actions.splice(keep..keep, hits);
            actions.truncate(query.limit);
            return Ok(actions);
        }
        Ok(hits)
    }

    pub fn ranked(&self, lexical: &[Uuid], semantic: &[Uuid]) -> Vec<Uuid> {
        let mut fused = crate::embeddings::rrf_fuse(lexical, semantic, crate::embeddings::RRF_K);
        fused.retain(|(id, _)| self.allowed.contains(id));
        fused.sort_by(|(a, sa), (b, sb)| {
            let freshness = self.started[b].cmp(&self.started[a]);
            self.projects
                .contains(b)
                .cmp(&self.projects.contains(a))
                .then_with(|| sb.total_cmp(sa))
                .then(if self.original {
                    freshness.reverse()
                } else {
                    freshness
                })
                .then_with(|| a.cmp(b))
        });
        fused.into_iter().map(|(id, _)| id).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ActionItem, LibraryPaths, MeetingOutcomes, ProjectCuration, TrackedProject};

    #[test]
    fn corrected_evidence_tracks_scope_aliases_and_deletion() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let library = Library::open(LibraryPaths::new(dir.path()))?;
        let date = "2026-01-15T12:00:00Z".parse()?;
        let mut meeting = library.create_meeting("Atlas review", "Zoom", date)?;
        meeting.participant_name_hints = Some(vec!["Chris Lane".into()]);
        library.save_meeting(&meeting)?;
        let action = ActionItem::new(
            "Draft plan",
            Some("Alex"),
            None,
            Some(false),
            3,
            vec![],
            None,
        );
        let action_id = action.id.clone();
        library.save_outcomes(
            &meeting,
            &MeetingOutcomes {
                action_items: vec![action],
                ..Default::default()
            },
        )?;
        library.reindex_meeting(&meeting)?;
        library.correct_action(
            &meeting,
            &action_id,
            crate::actions::ActionCorrection {
                text: Some("Publish roadmap".into()),
                owner: Some(Some("Me".into())),
                due: None,
            },
        )?;
        library.save_project_curation(&ProjectCuration {
            tracked: vec![TrackedProject {
                id: Uuid::new_v4(),
                name: "Atlas".into(),
                other_names: vec!["Nimbus".into()],
                created_at: date,
            }],
            ..Default::default()
        })?;
        let ask = |q: &str| MeetingRetrieval::new(&library, q, [&meeting]);
        let question = "My commitments for Nimbus in meetings with Chris Lane in Q1 2026";
        let aliases = ask("Nimbus")?.search(&library, &SearchQuery::new("Nimbus", 2))?;
        assert_eq!(aliases[0].meeting_id, meeting.id);
        let other = library.create_meeting("Launch decisions", "Zoom", date)?;
        library.reindex_meeting(&other)?;
        let mixed = MeetingRetrieval::new(
            &library,
            "My action items and decisions",
            [&meeting, &other],
        )?;
        let hits = mixed.search(&library, &SearchQuery::new("decisions", 4))?;
        assert!(hits.iter().any(|h| h.meeting_id == meeting.id));
        assert!(hits.iter().any(|h| h.meeting_id == other.id));
        let plan = ask(question)?;
        assert_eq!(plan.actions.len(), 1);
        assert!(plan.actions[0].snippet.contains("Publish roadmap"));
        assert!(ask("Action items assigned to Alex")?.actions.is_empty());
        assert!(ask("My action items excluding Nimbus")?.allowed.is_empty());
        assert!(ask("My commitments before 2026-01-15")?.allowed.is_empty());
        assert!(
            MeetingRetrieval::new(&library, question, [])?
                .actions
                .is_empty()
        );
        assert_eq!(library.search(&SearchQuery::new("Atlas’s", 3))?.len(), 1);
        let mut narrowed = SearchQuery::new(question, 1);
        narrowed.meeting_ids = Some(Vec::new());
        assert!(plan.search(&library, &narrowed)?.is_empty());
        library.delete_meeting(&other)?;
        library.delete_meeting(&meeting)?;
        assert!(ask(question)?.actions.is_empty());
        assert!(
            plan.search(&library, &SearchQuery::new(question, 3))?
                .is_empty()
        );
        library.with_db(|db| {
            let count: i64 =
                db.query_row("SELECT count(*) FROM meeting_retrieval", [], |r| r.get(0))?;
            assert_eq!(count, 0);
            Ok(())
        })
    }

    #[test]
    fn tied_ranks_use_meeting_date_and_historical_intent() {
        let (early, late) = (Uuid::new_v4(), Uuid::new_v4());
        let mut plan = MeetingRetrieval {
            allowed: HashSet::from([early, late]),
            started: HashMap::from([
                (early, "2026-01-01T12:00:00Z".parse().unwrap()),
                (late, "2026-02-01T12:00:00Z".parse().unwrap()),
            ]),
            ..Default::default()
        };
        assert_eq!(plan.ranked(&[early, late], &[late, early]), [late, early]);
        plan.original = true;
        assert_eq!(plan.ranked(&[early, late], &[late, early]), [early, late]);
    }
}
