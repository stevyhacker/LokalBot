use super::*;
use chrono::TimeZone;

#[test]
fn learned_retraction_requires_every_source_to_be_usable() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let input = tmp.path().join("facts.json");
    let output = tmp.path().join("results.json");
    let run = |second: &str| -> Result<()> {
        let suite = json!({
            "facts": [], "distractors": [],
            "learned_meetings": [
                {"id":"a", "topic":"launch", "older":"The launch is on Monday.", "stale":"Monday", "question":"When?"},
                {"id":"b", "topic":"lead", "older":second, "stale":"Priya", "question":"Who?"}
            ]
        });
        std::fs::write(&input, suite.to_string())?;
        cmd_gbrain_facts(&[input.display().to_string(), output.display().to_string()])
    };
    run("Priya owns the migration.")?;
    let result: Value = serde_json::from_slice(&std::fs::read(output.as_path())?)?;
    let rows = result["learned_retraction"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r["leaked_after_delete"] == false));
    assert!(
        run("The launch is on Monday.")
            .unwrap_err()
            .to_string()
            .contains("Missing usable claim for b")
    );
    Ok(())
}

#[test]
fn fact_credit_requires_the_right_meeting_and_rank() {
    let query = CommitmentQuery {
        question_id: "q".into(),
        category: "commitments".into(),
        question: "What did I promise?".into(),
        required_source_ids: vec!["atlas".into(), "cinder".into()],
        required_facts: vec!["draft".into(), "review".into()],
    };
    let mut context = vec![
        ("unrelated".into(), "draft and review".into()),
        ("atlas".into(), "review".into()),
        ("cinder".into(), "review".into()),
    ];
    assert_eq!(query.facts_covered(&context, 2), 0);
    assert_eq!(query.facts_covered(&context, 3), 1);
    context[1].1 = "draft".into();
    assert_eq!(query.facts_covered(&context, 3), 2);
}

#[test]
fn strict_before_excludes_the_named_day() {
    let start = Utc.with_ymd_and_hms(2026, 7, 15, 0, 0, 0).unwrap();
    for date in ["2026-07-15", "July 15, 2026", "Jul 15"] {
        for (prefix, end) in [
            ("before", start),
            ("PRIOR TO", start),
            ("on", start + Duration::days(1)),
            ("as of", start + Duration::days(1)),
        ] {
            let query = format!("Show decisions {prefix} {date}");
            assert_eq!(
                repeatmem::extract_temporal_bounds(&query, Some(start)).1,
                Some(end),
                "{query}"
            );
        }
    }
}

#[test]
fn out_of_scope_matches_cannot_fill_the_fts_limit() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let library = open_isolated_library(tmp.path())?;
    let allowed = Uuid::new_v4();
    let other = Uuid::new_v4();
    library.with_db(|db| {
        let mut insert =
            db.prepare("INSERT INTO docs(text,meeting_id,kind) VALUES (?1,?2,'summary')")?;
        for _ in 0..125 {
            insert.execute(("orion orion", lokalbot_core::ids::uuid_upper(&other)))?;
        }
        insert.execute(("orion update", lokalbot_core::ids::uuid_upper(&allowed)))?;
        Ok(())
    })?;
    let hits = retrieval::search_cleaned(
        &library,
        "orion",
        MatchMode::All,
        30,
        &HashSet::from([allowed]),
    )?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].meeting_id, allowed);
    assert!(
        retrieval::search_cleaned(&library, "orion", MatchMode::All, 30, &HashSet::new())?
            .is_empty()
    );
    Ok(())
}

#[test]
fn out_of_scope_passages_cannot_fill_the_semantic_limit() -> Result<()> {
    use lokalbot_core::embeddings::MODEL_ID;
    let tmp = tempfile::tempdir()?;
    let library = open_isolated_library(tmp.path())?;
    let allowed = Uuid::new_v4();
    let other = Uuid::new_v4();
    let higher = (0..SEMANTIC_LIMIT)
        .map(|i| (i as f64, "irrelevant".into(), vec![1.0, 0.0]))
        .collect::<Vec<_>>();
    library.store_meeting_embeddings(other, 1.0, MODEL_ID, &higher)?;
    library.store_meeting_embeddings(
        allowed,
        1.0,
        MODEL_ID,
        &[(0.0, "relevant".into(), vec![0.8, 0.6])],
    )?;
    let query = [1.0, 0.0];
    let hits = scoped_semantic_hits(&library, &query, &HashSet::from([allowed]))?;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].meeting_id, allowed);
    assert!(scoped_semantic_hits(&library, &query, &HashSet::new())?.is_empty());
    Ok(())
}

#[test]
fn answer_replacements_cannot_hide_streamed_text() {
    use lokalbot_ai::ask::AskEvent::{Answer, Delta};
    let leaked = |events: &[lokalbot_ai::ask::AskEvent]| {
        access_toctou::answer_leaked(events, "not found", "secret", "source-id")
    };
    assert!(leaked(&[
        Delta("sec".into()),
        Delta("ret".into()),
        Answer(String::new())
    ]));
    assert!(leaked(&[Answer("source-id".into()), Answer(String::new())]));
    assert!(!leaked(&[Delta("sec".into()), Answer("ret".into())]));
}
