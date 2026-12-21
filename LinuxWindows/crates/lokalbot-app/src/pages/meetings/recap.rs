use std::path::{Path, PathBuf};

use lokalbot_core::ActionStatus;
use lokalbot_sync::share::{ATTRIBUTION, MeetingShare, ShareAction, ShareStatus, ShareTurn};
use serde::{Deserialize, Serialize};

use super::model::{MeetingDoc, date_label, duration_label};

pub const ATTRIBUTION_TOGGLE_LABEL: &str =
    "Include 'Captured locally with LokalBot (no meeting bot)'";

const PREFS_FILE: &str = "recap-preferences.json";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RecapPreferences {
    #[serde(default)]
    include_recap_attribution: bool,
}

fn prefs_path(root: &Path) -> PathBuf {
    root.join(PREFS_FILE)
}

pub fn load_include_attribution(root: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(prefs_path(root)) else {
        return false;
    };
    serde_json::from_str::<RecapPreferences>(&text)
        .map(|prefs| prefs.include_recap_attribution)
        .unwrap_or(false)
}

pub fn save_include_attribution(root: &Path, include: bool) {
    let prefs = RecapPreferences {
        include_recap_attribution: include,
    };
    let Ok(text) = serde_json::to_string(&prefs) else {
        return;
    };
    if let Err(err) = lokalbot_core::library::write_atomic(&prefs_path(root), text.as_bytes()) {
        log::warn!("could not save recap attribution preference: {err:#}");
    }
}

pub fn follow_up_copy_text(subject: &str, body: &str, include_attribution: bool) -> String {
    let base = format!("Subject: {subject}\n\n{body}");
    if include_attribution {
        format!("{base}\n\n{ATTRIBUTION}")
    } else {
        base
    }
}

pub fn has_recap(doc: &MeetingDoc) -> bool {
    doc.has_summary()
        || doc
            .shown_decisions()
            .iter()
            .any(|d| !d.text.trim().is_empty())
        || doc.shown_questions().iter().any(|q| !q.trim().is_empty())
        || doc
            .shown_actions()
            .iter()
            .any(|a| a.status != ActionStatus::Done && !a.text.trim().is_empty())
}

pub fn input(doc: &MeetingDoc, notes: Option<String>, include_transcript: bool) -> MeetingShare {
    let meeting = &doc.meeting;
    MeetingShare {
        title: meeting.display_title().to_string(),
        date: date_label(meeting.started_at),
        duration: duration_label(meeting),
        app_name: (!meeting.is_merged_meeting()).then(|| meeting.app_name.clone()),
        summary: doc
            .summary
            .as_deref()
            .and_then(|s| lokalbot_engine::companion::shareable_summary(s, meeting))
            .map(|s| lokalbot_engine::companion::rewriting_screen_citations(&s, &|_| None)),
        decisions: doc
            .shown_decisions()
            .iter()
            .map(|d| d.text.clone())
            .collect(),
        actions: doc
            .shown_actions()
            .iter()
            .map(|a| ShareAction {
                text: a.text.clone(),
                owner: if a.is_for_user {
                    Some("Me".into())
                } else {
                    a.owner_label.clone()
                },
                due: a
                    .resolved_due_date
                    .map(|date| date.to_string())
                    .or_else(|| a.due.clone()),
                status: match a.status {
                    ActionStatus::Open => ShareStatus::Open,
                    ActionStatus::Done => ShareStatus::Done,
                    ActionStatus::Deferred => ShareStatus::Deferred,
                },
            })
            .collect(),
        open_questions: doc.shown_questions().to_vec(),
        notes,
        transcript: if include_transcript {
            doc.rows
                .iter()
                .map(|row| ShareTurn {
                    start: row.start,
                    speaker: row.name.to_string(),
                    text: row.text.to_string(),
                })
                .collect()
        } else {
            Vec::new()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharing_uses_current_edits_and_excludes_private_sections_until_selected() {
        use super::super::model;
        use lokalbot_core::{
            ActionItem, ActionState, Library, LibraryPaths, MeetingOutcomes, OutcomeState,
        };
        use lokalbot_sync::share::{ShareFormat, render_meeting_share};

        let root = tempfile::tempdir().unwrap();
        let library = Library::open(LibraryPaths::new(root.path())).unwrap();
        let meeting = library
            .create_meeting("Product sync", "Zoom", chrono::Utc::now())
            .unwrap();
        library
            .save_summary(
                &meeting,
                "# Product sync\n\n## Recap\nReady [screen:182]\n\n## Action items\n- Old task",
            )
            .unwrap();
        library.save_notes(&meeting, "Saved notes").unwrap();
        let action = ActionItem::new("Old task", None, None, None, 3, vec![], None);
        let mut state = OutcomeState::default();
        let mut edit = ActionState::new(ActionStatus::Open);
        edit.owner_override = Some("Maya".into());
        edit.text_correction = Some("Send the plan".into());
        state.actions.insert(action.id.clone(), edit);
        library
            .save_outcomes(
                &meeting,
                &MeetingOutcomes {
                    action_items: vec![action],
                    ..Default::default()
                },
            )
            .unwrap();
        library.save_outcome_state(&meeting, &state).unwrap();
        let doc = model::load(&library, meeting);
        let short =
            render_meeting_share(input(&doc, None, false), ShareFormat::Markdown, false).text;
        assert!(short.contains("Send the plan (Maya)"), "{short}");
        assert!(!short.contains("Old task"));
        assert!(!short.contains("screen:182"));
        assert!(!short.contains("Saved notes"));
        let document = input(&doc, Some("Unsaved edits".into()), false);
        let html = render_meeting_share(document, ShareFormat::Html, false).text;
        assert!(html.contains("Unsaved edits"));
        assert!(!html.contains("Saved notes"));
    }

    #[test]
    fn follow_up_copy_text_respects_opt_in_attribution() {
        let plain = follow_up_copy_text("Sync notes", "Action items below.", false);
        assert_eq!(plain, "Subject: Sync notes\n\nAction items below.");
        assert!(!plain.contains("lokalbot.com"));

        let attributed = follow_up_copy_text("Sync notes", "Action items below.", true);
        assert!(attributed.contains(ATTRIBUTION));
    }

    #[test]
    fn attribution_preference_defaults_off_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!load_include_attribution(dir.path()));
        save_include_attribution(dir.path(), true);
        assert!(load_include_attribution(dir.path()));
        save_include_attribution(dir.path(), false);
        assert!(!load_include_attribution(dir.path()));
    }
}
