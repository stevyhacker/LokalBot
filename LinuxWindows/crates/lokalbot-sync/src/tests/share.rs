use crate::share::*;

fn meeting() -> MeetingShare {
    MeetingShare {
        title: "API Launch & <Review>".into(),
        date: "Nov 19, 2026".into(),
        duration: "30 min".into(),
        app_name: Some("Zoom".into()),
        summary: Some("## Overview\n- **Agreed** on rollout plan — [00:01:02]\n\n## Decisions\n- Old decision\n## Action items\n### Me\n- Already finished\n## Open questions\n- Old question\n## Details\nMore about the rollout.".into()),
        decisions: vec!["Cap retries at 3 attempts".into()],
        actions: vec![
            ShareAction {
                text: "Ship v2 rate limiter".into(),
                owner: Some("Maya".into()),
                due: Some("Friday".into()),
                status: ShareStatus::Open,
            },
            ShareAction {
                text: "Already finished".into(),
                owner: None,
                due: None,
                status: ShareStatus::Done,
            },
        ],
        open_questions: vec!["Should legacy webhooks warn for 30 days?".into()],
        notes: Some("Private notes".into()),
        transcript: vec![ShareTurn {
            start: 3612.9,
            speaker: "Maya".into(),
            text: "Let's keep it <local>.".into(),
        }],
    }
}

#[test]
fn slack_recap_omits_attribution_by_default_and_includes_it_when_opted_in() {
    let plain = render_meeting_share(meeting(), ShareFormat::Recap, false).text;
    assert!(plain.contains("*API Launch & <Review>* — Nov 19, 2026 · 30 min · Zoom"));
    assert!(plain.contains("*Decisions*\n• Cap retries at 3 attempts"));
    assert!(plain.contains("*Action items*\n• [ ] Ship v2 rate limiter (Maya, due Friday)"));
    assert!(plain.contains("*Open questions*\n• Should legacy webhooks warn for 30 days?"));
    assert!(plain.contains("• Agreed on rollout plan"));
    for omitted in [
        "Old",
        "Already finished",
        "Private notes",
        "00:01:02",
        "Details",
        "lokalbot.com",
        "<local>",
        "**",
    ] {
        assert!(!plain.contains(omitted), "{plain}");
    }
    let attributed = render_meeting_share(meeting(), ShareFormat::Recap, true);
    assert!(attributed.text.contains(ATTRIBUTION));
}

#[test]
fn recap_preserves_inline_breaks_without_spacing_adjacent_words() {
    let mut input = meeting();
    input.summary = Some(
        "## Overview\nFirst line  \nSecond line\\\nfirst**second** and *third  \nfourth*".into(),
    );
    let recap = render_meeting_share(input, ShareFormat::Recap, false).text;
    assert!(
        recap.contains("First line\nSecond line\nfirstsecond and third\nfourth"),
        "{recap}"
    );
}

#[test]
fn documents_keep_full_detail_and_replace_only_the_structured_outcomes() {
    let md = render_meeting_share(meeting(), ShareFormat::Markdown, false);
    assert!(md.text.contains("## Details\n\nMore about the rollout."));
    assert!(md.text.contains("- [x] Already finished"));
    assert!(md.text.contains("`01:00:12` **Maya**"));
    assert!(md.text.contains("Private notes"));
    assert_eq!(md.text.matches("Already finished").count(), 1);
    assert!(!md.text.contains("Old"));
    assert!(!md.text.contains("lokalbot.com"));
    assert_eq!(md.filename.as_deref(), Some("meeting-api-launch-review.md"));
    let html = render_meeting_share(meeting(), ShareFormat::Html, false);
    assert_eq!(html.preview.as_deref(), Some(md.text.as_str()));
    assert!(html.text.contains("<strong>Agreed</strong>"));
    assert!(html.text.contains("Full transcript (1 segment)"));
    assert!(html.text.contains("Let&#39;s keep it &lt;local&gt;."));
    assert!(!html.text.contains("lokalbot.com"));
    let mut legacy = meeting();
    legacy.decisions.clear();
    legacy.actions.clear();
    legacy.transcript.clear();
    legacy.notes = None;
    let html = render_meeting_share(legacy, ShareFormat::Html, true).text;
    assert!(html.contains("Old decision"));
    assert!(html.contains("Already finished"));
    assert!(!html.contains("<details>"));
    assert!(!html.contains("Your notes"));
    assert!(html.contains(ATTRIBUTION));
}

#[test]
fn static_html_is_self_contained_and_escapes_markup() {
    let mut input = meeting();
    input.actions[0].text = "Audit <script>alert(1)</script>".into();
    input.notes = Some("![track](https://tracker.test/pixel)\n\n<script>fetch(1)</script>\n\n[x](javascript:alert)\n\n|A|B|\n|---|---|\n|1|2|".into());
    input.transcript[0].speaker = "</b><img src=x>".into();
    let html = render_meeting_share(input, ShareFormat::Html, false).text;
    assert!(html.starts_with("<!doctype html>"));
    assert!(html.contains("API Launch &amp; &lt;Review&gt;"));
    assert!(html.contains("Audit &lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("default-src 'none'"));
    assert!(html.contains("<table>"));
    for forbidden in ["<script", "<img", "<link", "href=\"javascript:"] {
        assert!(!html.contains(forbidden));
    }
}

#[test]
fn individual_formats_are_scoped_and_empty_shares_never_emit_a_header_or_footer() {
    let mut input = meeting();
    input.actions[0].due = Some("by Monday".into());
    input.actions[0].status = ShareStatus::Deferred;
    let actions = render_meeting_share(input, ShareFormat::Actions, true).text;
    assert!(actions.contains("Ship v2 rate limiter (Maya, by Monday, deferred)"));
    assert!(!actions.contains("Already finished"));
    assert!(!actions.contains("Decisions"));
    assert_eq!(
        render_meeting_share(meeting(), ShareFormat::Transcript, true).text,
        "[01:00:12] Maya: Let's keep it <local>."
    );
    assert_eq!(
        render_meeting_share(meeting(), ShareFormat::Notes, true).text,
        "Private notes"
    );
    assert_eq!(
        render_meeting_share(meeting(), ShareFormat::Summary, true).text,
        meeting().summary.unwrap()
    );
    for format in [
        ShareFormat::Recap,
        ShareFormat::Actions,
        ShareFormat::Markdown,
        ShareFormat::Html,
        ShareFormat::Transcript,
    ] {
        let empty = MeetingShare {
            title: "Empty".into(),
            summary: Some("  ".into()),
            decisions: vec![" ".into()],
            ..Default::default()
        };
        let output = render_meeting_share(empty, format, true);
        assert!(output.text.is_empty() && output.filename.is_none());
    }
}

#[test]
fn unicode_filenames_and_synced_action_changes_survive_formatting() {
    let mut input = meeting();
    input.summary = Some(super::meeting_field(super::STANDUP, "summaryMarkdown"));
    input.title = " ../本週 📆/Förslag".into();
    let md = render_meeting_share(input, ShareFormat::Markdown, false);
    assert_eq!(md.filename.as_deref(), Some("meeting-本週-förslag.md"));
    assert!(md.text.contains("Onboarding is on track"));
    assert!(!md.text.contains("Review the export PR"));
    assert!(md.text.contains("Ship v2 rate limiter"));
}

#[test]
fn older_recaps_keep_their_only_copy_of_outcomes() {
    let source = MeetingShare {
        title: "Déploiement".into(),
        summary: Some("## TL;DR\nPrêt à livrer.\n\n## Action items\n### Me\n- [x] Finished\n- [ ] Send the plan\n## Decisions\n- Roll out on Tuesday\n## Details\nLong discussion".into()),
        ..Default::default()
    };
    let brief = render_meeting_share(source, ShareFormat::Recap, false).text;
    assert!(
        brief.starts_with("*Déploiement*\n\nPrêt à livrer."),
        "{brief}"
    );
    assert!(brief.contains("Send the plan"));
    assert!(brief.contains("Roll out on Tuesday"));
    assert!(!brief.contains("Long discussion"));
    assert!(!brief.contains("Finished"));
}
