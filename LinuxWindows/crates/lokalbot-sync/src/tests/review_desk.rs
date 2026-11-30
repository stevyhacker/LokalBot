use serde_json::{Value, json};

use super::{Host, Phone};
use crate::{OpOutcome, SyncError};

fn sample_review_doc(id: &str, rev_hash: &str, updated_at: &str) -> Value {
    json!({
        "id": id,
        "title": "Plan: Onboarding three-step flow",
        "kind": "plan",
        "status": "open",
        "sourceKind": "agentPlan",
        "sourceId": "claude-code",
        "sourceLabel": "Claude Code",
        "currentRevisionHash": rev_hash,
        "createdAt": "2026-10-30T09:15:00.000Z",
        "updatedAt": updated_at,
        "revisions": [{
            "revisionHash": rev_hash,
            "shortHash": &rev_hash[..8],
            "sourceMarkdown": "# Plan\n\nShip behind a flag.",
            "pagePreset": "a5",
            "laidOutPageCount": 1,
            "truncated": false,
            "overOnePageWarning": false,
            "createdAt": "2026-10-30T09:15:00.000Z",
            "pages": [{
                "pageIndex": 0,
                "widthPoints": 419.53,
                "heightPoints": 595.28,
                "marginPoints": 56.69,
                "plainText": "Plan\nShip behind a flag.",
                "lines": []
            }]
        }],
        "annotations": []
    })
}

fn sample_follow_up(id: &str, updated_at: &str) -> Value {
    json!({
        "id": id,
        "sourceKind": "codingAgentSession",
        "sourceId": "burst-1",
        "sourceHash": "aaaa1111bbbb2222",
        "sourceLabel": "Claude Code · Onboarding",
        "kind": "failingTest",
        "title": "Failing export test",
        "reason": "Session ended with failing unit test.",
        "excerpt": "testExportOrdering failed",
        "confidence": 0.9,
        "status": "open",
        "updatedAt": updated_at
    })
}

#[test]
fn review_documents_and_follow_ups_sync_and_query_newest_first() {
    let host = Host::empty();
    let doc_old = sample_review_doc("doc-1", "1111aaaa2222bbbb", "2026-10-29T10:00:00.000Z");
    let doc_new = sample_review_doc("doc-2", "3333cccc4444dddd", "2026-10-30T11:00:00.000Z");
    let fu = sample_follow_up("fu-1", "2026-10-30T12:00:00.000Z");

    host.server
        .publish("reviewDocument".into(), "doc-1".into(), doc_old.to_string())
        .unwrap();
    host.server
        .publish("reviewDocument".into(), "doc-2".into(), doc_new.to_string())
        .unwrap();
    host.server
        .publish("reviewFollowUp".into(), "fu-1".into(), fu.to_string())
        .unwrap();

    let phone = Phone::paired(&host);
    let report = phone.client.sync(vec![]).unwrap();
    assert_eq!(report.received, 3);

    let docs: Vec<Value> = phone
        .client
        .review_documents()
        .unwrap()
        .into_iter()
        .map(|s| serde_json::from_str(&s).unwrap())
        .collect();
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[0]["id"], "doc-2");
    assert_eq!(docs[1]["id"], "doc-1");

    let fetched: Value = serde_json::from_str(
        &phone
            .client
            .review_document("doc-1".into())
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(fetched["currentRevisionHash"], "1111aaaa2222bbbb");

    let follow_ups: Vec<Value> = phone
        .client
        .review_follow_ups()
        .unwrap()
        .into_iter()
        .map(|s| serde_json::from_str(&s).unwrap())
        .collect();
    assert_eq!(follow_ups.len(), 1);
    assert_eq!(follow_ups[0]["id"], "fu-1");
    assert!(
        phone
            .client
            .review_follow_up("fu-1".into())
            .unwrap()
            .is_some()
    );
    assert!(
        phone
            .client
            .review_follow_up("missing".into())
            .unwrap()
            .is_none()
    );
}

#[test]
fn review_ops_round_trip_and_deliver_republished_document() {
    let host = Host::empty();
    let initial = sample_review_doc("doc-1", "1111aaaa2222bbbb", "2026-10-30T09:00:00.000Z");
    host.server
        .publish("reviewDocument".into(), "doc-1".into(), initial.to_string())
        .unwrap();

    host.delegate.on_op(move |server, op| {
        if op["type"] == "review.setStatus" && op["documentId"] == "doc-1" {
            let mut updated =
                sample_review_doc("doc-1", "1111aaaa2222bbbb", "2026-10-30T10:00:00.000Z");
            updated["status"] = op["status"].clone();
            server
                .publish("reviewDocument".into(), "doc-1".into(), updated.to_string())
                .unwrap();
            return OpOutcome {
                status: "applied".into(),
                message: None,
            };
        }
        OpOutcome {
            status: "rejected".into(),
            message: Some("unexpected".into()),
        }
    });

    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();

    let op = json!({
        "opId": "op-review-1",
        "documentId": "doc-1",
        "status": "reviewed",
        "at": "2026-10-30T10:00:00.000Z"
    });
    phone
        .client
        .submit_review_op("review.setStatus".into(), "doc-1".into(), op.to_string())
        .unwrap();
    assert_eq!(phone.client.status().unwrap().pending_ops, 1);

    let report = phone.client.sync(vec![]).unwrap();
    assert_eq!(report.ops_applied, 1);
    assert_eq!(phone.client.status().unwrap().pending_ops, 0);
    assert_eq!(host.delegate.ops.lock().len(), 1);
    assert_eq!(host.delegate.ops.lock()[0]["type"], "review.setStatus");

    let synced: Value = serde_json::from_str(
        &phone
            .client
            .review_document("doc-1".into())
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(synced["status"], "reviewed");
}

#[test]
fn submit_review_op_rejects_invalid_json_and_unpaired_client() {
    let phone = Phone::new();
    assert!(matches!(
        phone
            .client
            .submit_review_op("review.setStatus".into(), "doc-1".into(), "not json".into()),
        Err(SyncError::InvalidInput(_))
    ));
    assert!(matches!(
        phone.client.submit_review_op(
            "review.setStatus".into(),
            "doc-1".into(),
            r#"{"documentId":"doc-1","status":"reviewed"}"#.into()
        ),
        Err(SyncError::NotPaired(_))
    ));
}
