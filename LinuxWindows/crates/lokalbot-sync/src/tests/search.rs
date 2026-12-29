use serde_json::json;

use super::{DESIGN_REVIEW, Phone, meeting_field};
use crate::client::search_cjk as cjk;

#[test]
fn transcript_hits_carry_the_segment_start() {
    let phone = Phone::sample();
    let hits = phone.client.search("revised deck".into(), 20).unwrap();
    let segment = hits
        .iter()
        .find(|hit| hit.kind == "transcript")
        .expect("a transcript hit");
    assert_eq!(segment.key, DESIGN_REVIEW);
    assert_eq!(segment.meeting_id.as_deref(), Some(DESIGN_REVIEW));
    assert_eq!(segment.at, Some(721.4));
    assert_eq!(segment.title, "Design review — onboarding");
    let review_day = meeting_field(DESIGN_REVIEW, "day");
    assert_eq!(segment.date.as_deref(), Some(review_day.as_str()));
    assert!(
        segment.snippet.contains("«revised»") && segment.snippet.contains("«deck»"),
        "{}",
        segment.snippet
    );

    assert!(
        hits.iter()
            .any(|hit| hit.kind == "meeting" && hit.key == DESIGN_REVIEW && hit.at.is_none())
    );
    let digest = hits
        .iter()
        .find(|hit| hit.kind == "day")
        .expect("a digest hit");
    assert_eq!(digest.key, review_day);
    assert_eq!(digest.date.as_deref(), Some(review_day.as_str()));
    assert_eq!(digest.title, review_day);
    assert!(digest.meeting_id.is_none());
}

#[test]
fn search_covers_titles_notes_decisions_and_questions() {
    let phone = Phone::sample();
    let kinds = |query: &str| -> Vec<(String, String)> {
        phone
            .client
            .search(query.into(), 50)
            .unwrap()
            .into_iter()
            .map(|hit| (hit.kind, hit.key))
            .collect()
    };
    assert!(kinds("Northwind").contains(&(
        "meeting".into(),
        "3f6c2a10-8a4e-4d2b-9b1e-0a1b2c3d4e03".into()
    )));
    assert_eq!(
        kinds("legal about"),
        [("meeting".to_owned(), DESIGN_REVIEW.to_owned())]
    );
    assert!(kinds("customers go first").contains(&("meeting".into(), DESIGN_REVIEW.into())));
    assert!(!kinds("onboa").is_empty());
    assert!(!kinds("what about the flag").is_empty());
    assert!(kinds("zebra").is_empty());
    assert!(!kinds("\"deck)").is_empty());
    assert!(kinds("").is_empty());
    assert_eq!(phone.client.search("the".into(), 2).unwrap().len(), 2);
}

#[test]
fn suggestion_search_keeps_the_topic_in_the_first_two_hits() {
    let phone = Phone::sample();
    for (question, title) in [
        (
            "What came up about onboarding?",
            "Design review — onboarding",
        ),
        (
            "What came up about onboarding",
            "Design review — onboarding",
        ),
        ("What came up about pricing?", "Pricing workshop"),
        ("What came up in the Northwind call?", "Call with Northwind"),
    ] {
        let hits = phone.client.search(question.into(), 2).unwrap();
        assert!(
            hits.iter().any(|hit| hit.title == title),
            "{question}: {hits:?}"
        );
    }
}

#[test]
fn cjk_text_is_found_by_substring() {
    let phone = Phone::sample();
    let meeting = json!([{
        "kind": "meeting", "key": "cjk-1", "version": 1, "seq": 50, "deleted": false,
        "sortKey": "2026-10-28T09:00:00.000Z",
        "body": {
            "id": "cjk-1", "title": "设计评审", "startedAt": "2026-10-28T09:00:00.000Z", "day": "2026-10-28",
            "summaryMarkdown": "我们讨论了深色模式下设置页面的对比度问题。比如logo再大一点。下周四发布。",
            "actions": [], "decisions": [], "openQuestions": [], "people": [], "projects": []
        }
    }]);
    phone.client.import_records(meeting.to_string()).unwrap();

    let hits = phone.client.search("对比度".into(), 10).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].key, "cjk-1");
    assert_eq!(hits[0].title, "设计评审");
    assert!(hits[0].snippet.contains("«对比度»"), "{}", hits[0].snippet);

    let hits = phone.client.search("logo".into(), 10).unwrap();
    assert_eq!(
        hits.iter().map(|h| h.key.as_str()).collect::<Vec<_>>(),
        ["cjk-1"]
    );
    assert!(hits[0].snippet.contains("«logo»"));

    let hits = phone.client.search("下周四发布之前".into(), 10).unwrap();
    assert_eq!(hits.len(), 1);
}

#[test]
fn cjk_helpers_match_the_mac() {
    assert!(cjk::contains_cjk("深色"));
    assert!(cjk::contains_cjk("カタカナ"));
    assert!(cjk::contains_cjk("한국어"));
    assert!(!cjk::contains_cjk("Ünïcödé"));
    assert_eq!(cjk::terms("深色，模式 深色"), ["深色", "模式"]);
    assert_eq!(
        cjk::relaxed_terms("下周四发布"),
        ["下周", "周四", "四发", "发布"]
    );
    assert_eq!(cjk::relaxed_terms("a 下"), ["a", "下"]);
    assert_eq!(cjk::like_pattern("50%_a\\b"), "%50\\%\\_a\\\\b%");
    assert_eq!(
        cjk::snippet("Hello World, hello again", &["hello".into()]).unwrap(),
        "«Hello» World, «hello» again"
    );
    let long = format!("{}target{}", "x".repeat(40), "y".repeat(80));
    let snippet = cjk::snippet(&long, &["target".into()]).unwrap();
    assert!(snippet.starts_with('…') && snippet.ends_with('…'));
    assert_eq!(snippet.chars().filter(|c| *c == 'x').count(), 18);
    assert_eq!(snippet.chars().filter(|c| *c == 'y').count(), 54);
    assert!(cjk::snippet("nothing here", &["zebra".into()]).is_none());
}

#[test]
fn commitments_respect_owner_participant_and_date_before_limiting() {
    let phone = Phone::sample();
    let records = [
        ("jan", "2026-01-20", "Alex West"),
        ("feb", "2026-02-01", "Alex East"),
        ("apr", "2026-04-01", "Alex West"),
    ]
    .iter()
    .enumerate()
    .map(|(idx, (id, day, name))| {
        let start = format!("{day}T12:30:00.000Z");
        json!({"kind":"meeting","key":id,"seq":100+idx,"version":1,"deleted":false,"sortKey":start,
          "body":{"id":id,"title":"Mercury","startedAt":start,"day":day,
            "people":[{"displayName":name}],"projects":[{"name":"Mercury"}],
            "actions":[{"text":"Other assignment","owner":"Chris","ownerIsUser":false},
                {"text":"Unconfirmed assignment","ownerIsUser":true,"ownerUnclear":true},
                {"text":"Write briefing","ownerIsUser":true,"owner":"You"}]}})
    })
    .collect::<Vec<_>>();
    phone
        .client
        .import_records(json!(records).to_string())
        .unwrap();
    let hits = phone
        .client
        .search(
            "My commitments for Mercury in meetings with Alex West in Q1 2026".into(),
            1,
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].key, "jan");
    assert_eq!(hits[0].snippet, "Write briefing");
    let oldest = phone
        .client
        .search("original commitments for Mercury in Q1 2026".into(), 1)
        .unwrap();
    assert_eq!(oldest[0].key, "jan");
    let hits = phone
        .client
        .search(
            "Action items assigned to Chris for Mercury as of January 31, 2026".into(),
            10,
        )
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].snippet, "Other assignment");
    let excluded = phone
        .client
        .search("My commitments in Q1 2026 excluding Mercury".into(), 10)
        .unwrap();
    assert!(excluded.is_empty(), "{excluded:?}");
    let hits = phone
        .client
        .search("Mercury’s before 2026-02-01".into(), 1)
        .unwrap();
    assert_eq!(hits[0].key, "jan");
}
