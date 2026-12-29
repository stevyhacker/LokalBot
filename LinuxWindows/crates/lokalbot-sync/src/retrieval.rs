use lokalbot_retrieval::{Candidates, Query, desktop};

#[derive(uniffi::Record)]
pub struct MeetingIntent {
    pub since_day: Option<String>,
    pub until_day: Option<String>,
    pub oldest_first: bool,
    pub requests_actions: bool,
    pub mixed: bool,
}

#[derive(uniffi::Record)]
pub struct RetrievedAction {
    pub meeting_id: String,
    pub text: String,
}

#[derive(uniffi::Record)]
pub struct MeetingFilter {
    pub include: String,
    pub exclude: String,
    pub aliases: Vec<String>,
    pub project_sql: String,
    pub facets_sql: String,
}

#[derive(uniffi::Record)]
pub struct MeetingFacet {
    pub meeting_id: String,
    pub facet: String,
    pub value: String,
    pub text: Option<String>,
}

#[uniffi::export]
pub fn matching_action_owners(raw: String, owners: Vec<String>, mine: Vec<bool>) -> Vec<bool> {
    Query::parse(&raw).owner_matches(&owners, &mine)
}

#[uniffi::export]
pub fn meeting_search_terms(raw: String) -> Vec<String> {
    lokalbot_retrieval::terms(&raw)
}

#[uniffi::export]
pub fn meeting_intent(raw: String) -> MeetingIntent {
    let query = Query::parse(&raw);
    MeetingIntent {
        since_day: query.dates.since.map(|d| d.to_string()),
        until_day: query.dates.until.map(|d| d.to_string()),
        oldest_first: query.original,
        requests_actions: query.actions,
        mixed: query.mixed,
    }
}

#[uniffi::export]
pub fn meeting_retrieval_schema() -> String {
    desktop::SCHEMA.into()
}

#[uniffi::export]
pub fn meeting_filter(root: String, raw: String) -> MeetingFilter {
    let filter = desktop::project_filter(std::path::Path::new(&root), &Query::parse(&raw));
    MeetingFilter {
        include: desktop::ProjectFilter::expression(&filter.include),
        exclude: desktop::ProjectFilter::expression(&filter.exclude),
        aliases: filter.include,
        project_sql: desktop::PROJECT_SQL.to_owned(),
        facets_sql: desktop::FACETS_SQL.to_owned(),
    }
}

#[uniffi::export]
pub fn matching_meeting_actions(
    raw: String,
    rows: Vec<MeetingFacet>,
    project_requested: bool,
    projects: Vec<String>,
    excluded: Vec<String>,
) -> Vec<RetrievedAction> {
    let mut candidates = Candidates {
        project_requested,
        projects: projects.into_iter().collect(),
        excluded: excluded.into_iter().collect(),
        ..Default::default()
    };
    for row in rows {
        candidates.add_row(row.meeting_id, &row.facet, row.value, row.text);
    }
    candidates
        .select(&Query::parse(&raw))
        .actions
        .into_iter()
        .map(|(meeting_id, text)| RetrievedAction { meeting_id, text })
        .collect()
}

#[uniffi::export]
pub fn restated_claims(
    texts: Vec<String>,
    kinds: Vec<String>,
    pinned: Vec<bool>,
    times: Vec<i64>,
) -> Vec<u32> {
    lokalbot_retrieval::restated_indices(&texts, &kinds, &pinned, &times)
}
