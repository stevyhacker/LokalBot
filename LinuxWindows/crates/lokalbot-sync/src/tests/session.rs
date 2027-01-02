use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::{Value, json};

use super::{DESIGN_REVIEW, Host, Phone, STANDUP, days_after_latest, fast_tuning};
use crate::messages::{Envelope, Message};
use crate::wire::{Channel, Inbox, PREFACE_SESSION, RawConn, session_handshake};
use crate::{AskListener, ClientConfig, OpOutcome, SyncClient, SyncError};

const DECK: &str = "act-1f2e3d4c";

fn recv_until(
    channel: &Channel,
    inbox: &mut Inbox,
    mut wanted: impl FnMut(&Message) -> bool,
) -> Vec<Message> {
    let tuning = fast_tuning();
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = Vec::new();
    loop {
        let message = inbox
            .recv(channel, &tuning, Some(deadline))
            .expect("a message");
        if message == Message::Ping {
            continue;
        }
        let done = wanted(&message);
        seen.push(message);
        if done {
            return seen;
        }
    }
}

fn wait_for(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn set_status_op(op_id: &str, status: &str) -> Value {
    json!({
        "type": "action.setStatus", "opId": op_id, "meetingId": DESIGN_REVIEW, "actionId": DECK,
        "actionText": "Send the revised pricing deck to Maya", "status": status, "at": "2026-10-31T07:12:00.000Z"
    })
}

fn apply_status_ops(host: &Host) {
    host.delegate.on_op(|server, op| {
        let applied = Host::set_status(
            server,
            op["meetingId"].as_str().unwrap(),
            op["actionId"].as_str().unwrap(),
            op["status"].as_str().unwrap(),
        );
        OpOutcome {
            status: if applied { "applied" } else { "unmatched" }.into(),
            message: None,
        }
    });
}

#[test]
fn a_paired_phone_receives_the_whole_library() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    let port = host.server.bound_port();
    let report = phone.client.sync(vec![]).unwrap();
    assert_eq!(report.received, 19);
    assert_eq!(report.deleted, 0);
    assert_eq!(report.ops_applied, 0);
    assert_eq!(report.cursor, host.server.current_seq().unwrap());
    assert_eq!(report.address, format!("127.0.0.1:{port}"));
    assert!(report.finished_at.ends_with('Z'));

    let status = phone.client.status().unwrap();
    assert_eq!(status.cursor, report.cursor);
    assert_eq!(
        status.last_sync_at.as_deref(),
        Some(report.finished_at.as_str())
    );
    assert_eq!(
        status.last_address.as_deref(),
        Some(report.address.as_str())
    );
    assert_eq!(status.mac_name.as_deref(), Some("Test Mac"));
    assert_eq!(status.pending_ops, 0);
    assert_eq!(phone.client.meetings(None, None, 0).unwrap().len(), 6);
    let manifest: Value = serde_json::from_str(&phone.client.manifest().unwrap().unwrap()).unwrap();
    assert_eq!(manifest["libraryName"], "Sample library");

    let again = phone.client.sync(vec![]).unwrap();
    assert_eq!(
        (again.received, again.deleted, again.cursor),
        (0, 0, report.cursor)
    );

    wait_for(|| host.server.connected_device_ids().is_empty());
    let device = &host.server.paired_devices().unwrap()[0];
    assert_eq!(device.last_address.as_deref(), Some("127.0.0.1"));
    assert!(device.last_seen_at.is_some());
}

#[test]
fn extra_addresses_come_first_and_dead_ones_are_skipped() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    let port = host.server.bound_port();
    let report = phone
        .client
        .sync(vec!["127.0.0.1:1".into(), format!("localhost:{port}")])
        .unwrap();
    assert_eq!(report.received, 19);
    assert!(report.address.ends_with(&format!(":{port}")));
}

#[test]
fn an_unknown_device_is_dropped_during_the_handshake() {
    let host = Host::new();
    let stranger = crate::generate_static_key();
    let stream = TcpStream::connect(("127.0.0.1", host.server.bound_port())).unwrap();
    let mut conn = RawConn::new(stream, &fast_tuning()).unwrap();
    conn.send_packet(&[PREFACE_SESSION]).unwrap();
    let private = crate::keys::key_array(&stranger.private_key, "k").unwrap();
    let mut handshake = session_handshake(&private, Some(&host.server.public_key())).unwrap();
    conn.write_handshake(&mut handshake).unwrap();
    assert!(matches!(conn.recv_packet(), Err(SyncError::Io(_))));

    let phone = Phone::paired(&host);
    let impostor = SyncClient::new(ClientConfig {
        db_path: phone
            .dir
            .path()
            .join("companion.sqlite")
            .to_string_lossy()
            .into_owned(),
        device_id: phone.device_id.clone(),
        device_name: "Impostor".into(),
        platform: "android".into(),
        static_private_key: stranger.private_key,
    })
    .unwrap();
    impostor.set_tuning(fast_tuning());
    assert!(matches!(
        impostor.sync(vec![]),
        Err(SyncError::Unreachable(_))
    ));
    assert!(host.server.connected_device_ids().is_empty());
}

#[test]
fn a_removed_device_is_revoked_and_erases_its_copy() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();
    assert_eq!(phone.client.meetings(None, None, 0).unwrap().len(), 6);
    phone
        .client
        .queue_question(r#"{"requestId":"q1","question":"What changed?"}"#.into())
        .unwrap();

    host.server.remove_device(phone.device_id.clone()).unwrap();
    assert!(host.server.paired_devices().unwrap().is_empty());
    assert!(matches!(
        phone.client.sync(vec![]),
        Err(SyncError::Revoked(_))
    ));

    let status = phone.client.status().unwrap();
    assert!(!status.paired);
    assert_eq!(status.cursor, 0);
    assert!(phone.client.meetings(None, None, 0).unwrap().is_empty());
    assert!(
        phone
            .client
            .search("pricing".into(), 10)
            .unwrap()
            .is_empty()
    );
    assert!(phone.client.queued_questions().unwrap().is_empty());
    assert!(phone.client.manifest().unwrap().is_none());
    assert!(matches!(
        phone.client.sync(vec![]),
        Err(SyncError::NotPaired(_))
    ));
}

#[test]
fn a_device_removed_while_connected_is_told_at_once() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    let (channel, mut inbox) = phone.client.open_live().unwrap();
    wait_for(|| host.server.connected_device_ids() == [phone.device_id.clone()]);
    host.server.remove_device(phone.device_id.clone()).unwrap();
    let seen = recv_until(&channel, &mut inbox, |m| *m == Message::Revoked);
    assert_eq!(seen.last(), Some(&Message::Revoked));
    wait_for(|| host.server.connected_device_ids().is_empty());
}

#[test]
fn records_an_op_rebuilt_arrive_before_its_result() {
    let host = Host::new();
    apply_status_ops(&host);
    let phone = Phone::paired(&host);
    let cursor = phone.client.sync(vec![]).unwrap().cursor;
    let (channel, mut inbox) = phone.client.open_session("sync", cursor).unwrap();
    channel
        .send(&Message::Op {
            op: set_status_op("op-1", "done"),
        })
        .unwrap();
    let seen = recv_until(&channel, &mut inbox, |m| {
        matches!(m, Message::OpResult { .. })
    });

    let records: Vec<(usize, &Vec<Envelope>, bool)> = seen
        .iter()
        .enumerate()
        .filter_map(|(i, m)| match m {
            Message::Records { items, done, .. } => Some((i, items, *done)),
            _ => None,
        })
        .collect();
    assert!(records.iter().all(|(_, _, done)| *done));
    let (rebuilt_at, items, _) = records
        .iter()
        .find(|(_, items, _)| items.iter().any(|e| e.key == DESIGN_REVIEW))
        .expect("the rebuilt meeting arrives");
    let meeting = items
        .iter()
        .find(|e| e.key == DESIGN_REVIEW && e.kind == "meeting")
        .unwrap();
    assert_eq!(meeting.version, 2);
    let action = meeting.body["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == DECK)
        .unwrap();
    assert_eq!(action["status"], "done");
    let result_at = seen.len() - 1;
    assert!(*rebuilt_at < result_at);
    assert_eq!(
        seen[result_at],
        Message::OpResult {
            op_id: "op-1".into(),
            status: "applied".into(),
            message: None
        }
    );
}

#[test]
fn offline_renames_coalesce_and_roll_back_to_the_latest_host_title_on_rejection() {
    let host = Host::new();
    host.delegate.on_op(|_, _| OpOutcome {
        status: "rejected".into(),
        message: None,
    });
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();
    let meeting = || {
        serde_json::from_str::<Value>(&phone.client.meeting(DESIGN_REVIEW.into()).unwrap().unwrap())
            .unwrap()
    };
    let mut host_record = meeting();
    assert!(
        phone
            .client
            .rename_meeting(DESIGN_REVIEW.into(), "  ".into())
            .is_err()
    );
    for title in ["First", "  Meeting   about\nZircon "] {
        phone
            .client
            .rename_meeting(DESIGN_REVIEW.into(), title.into())
            .unwrap();
    }
    assert_eq!(phone.client.status().unwrap().pending_ops, 1);
    assert_eq!(meeting()["titlePending"], true);
    assert_eq!(
        phone.action(DESIGN_REVIEW, DECK)["meetingTitle"],
        "Meeting about Zircon"
    );
    assert_eq!(
        phone.client.search("Zircon".into(), 5).unwrap()[0].title,
        "Meeting about Zircon"
    );
    host_record["title"] = "New desktop title".into();
    host.server
        .publish(
            "meeting".into(),
            DESIGN_REVIEW.into(),
            host_record.to_string(),
        )
        .unwrap();
    phone.client.sync(vec![]).unwrap();
    assert_eq!(meeting()["title"], "New desktop title");
    assert_eq!(meeting()["titleSyncFailed"], true);
    assert!(phone.client.search("Zircon".into(), 5).unwrap().is_empty());
    assert_eq!(phone.client.status().unwrap().pending_ops, 0);
    let ops = host.delegate.ops.lock();
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0]["type"], "meeting.rename");
    assert_eq!(ops[0]["title"], "Meeting about Zircon");
}

#[test]
fn a_newer_title_published_before_confirmation_wins_over_the_local_edit() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();
    let mut latest: Value =
        serde_json::from_str(&phone.client.meeting(DESIGN_REVIEW.into()).unwrap().unwrap())
            .unwrap();
    latest["title"] = "Later desktop edit".into();
    host.delegate.on_op(move |server, _| {
        server
            .publish("meeting".into(), DESIGN_REVIEW.into(), latest.to_string())
            .unwrap();
        OpOutcome {
            status: "applied".into(),
            message: None,
        }
    });
    phone
        .client
        .rename_meeting(DESIGN_REVIEW.into(), "Zircon".into())
        .unwrap();
    phone.client.sync(vec![]).unwrap();
    assert_eq!(
        phone.action(DESIGN_REVIEW, DECK)["meetingTitle"],
        "Later desktop edit"
    );
    assert!(phone.client.search("Zircon".into(), 5).unwrap().is_empty());
    assert_eq!(phone.client.status().unwrap().pending_ops, 0);
}

#[test]
fn withdrawn_meetings_cannot_be_renamed_and_sample_renames_stay_local() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();
    phone
        .client
        .rename_meeting(DESIGN_REVIEW.into(), "Unshared".into())
        .unwrap();
    host.server
        .remove("meeting".into(), DESIGN_REVIEW.into())
        .unwrap();
    phone.client.sync(vec![]).unwrap();
    assert!(host.delegate.ops.lock().is_empty());
    assert!(
        phone
            .client
            .meeting(DESIGN_REVIEW.into())
            .unwrap()
            .is_none()
    );
    assert_eq!(phone.client.status().unwrap().pending_ops, 0);
    let sample = Phone::sample();
    sample
        .client
        .rename_meeting(DESIGN_REVIEW.into(), "Zircon".into())
        .unwrap();
    assert_eq!(
        sample.client.search("Zircon".into(), 5).unwrap()[0].title,
        "Zircon"
    );
    assert_eq!(sample.client.status().unwrap().pending_ops, 0);
}

#[test]
fn a_withdrawal_or_merge_drops_queued_edits_without_a_server_reply() {
    for deleted in [true, false] {
        let phone = Phone::new();
        phone.client.pair_with_key(&[1; 32], 1).unwrap();
        let mut meeting = serde_json::from_str::<Vec<Envelope>>(super::FIXTURE)
            .unwrap()
            .into_iter()
            .find(|item| item.kind == "meeting" && item.key == DESIGN_REVIEW)
            .unwrap();
        phone
            .client
            .apply_batch(std::slice::from_ref(&meeting), None)
            .unwrap();
        phone
            .client
            .rename_meeting(DESIGN_REVIEW.into(), "Offline".into())
            .unwrap();
        phone
            .client
            .set_action_status(DESIGN_REVIEW.into(), DECK.into(), "done".into())
            .unwrap();
        assert_eq!(phone.client.status().unwrap().pending_ops, 2);

        meeting.version += 1;
        meeting.seq += 1;
        if deleted {
            meeting.deleted = true;
            meeting.body = json!({});
        } else {
            meeting.body["mergedInto"] = STANDUP.into();
        }
        phone.client.apply_batch(&[meeting], None).unwrap();
        assert_eq!(
            phone.client.status().unwrap().pending_ops,
            0,
            "deleted={deleted}"
        );
    }
}

#[test]
fn sharing_guard_drops_offline_status_after_a_meeting_is_withdrawn() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();
    phone
        .client
        .set_action_status(DESIGN_REVIEW.into(), DECK.into(), "done".into())
        .unwrap();
    host.server
        .remove("meeting".into(), DESIGN_REVIEW.into())
        .unwrap();
    assert_eq!(phone.client.sync(vec![]).unwrap().ops_applied, 0);
    assert!(host.delegate.ops.lock().is_empty());
    assert_eq!(phone.client.status().unwrap().pending_ops, 0);
    assert!(
        phone
            .client
            .meeting(DESIGN_REVIEW.into())
            .unwrap()
            .is_none()
    );
}

#[test]
fn sharing_guard_rejects_a_status_change_after_a_merge() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();
    let mut merged: Value =
        serde_json::from_str(&phone.client.meeting(DESIGN_REVIEW.into()).unwrap().unwrap())
            .unwrap();
    merged["mergedInto"] = STANDUP.into();
    let change = || {
        phone
            .client
            .set_action_status(DESIGN_REVIEW.into(), DECK.into(), "done".into())
    };
    change().unwrap();
    host.server
        .publish("meeting".into(), DESIGN_REVIEW.into(), merged.to_string())
        .unwrap();
    assert_eq!(phone.client.sync(vec![]).unwrap().ops_applied, 0);
    assert!(host.delegate.ops.lock().is_empty());
    assert_eq!(phone.client.status().unwrap().pending_ops, 0);
    assert!(matches!(change(), Err(SyncError::InvalidInput(_))));
}

#[test]
fn a_status_change_from_the_phone_reaches_the_mac() {
    let host = Host::new();
    apply_status_ops(&host);
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();

    phone
        .client
        .set_action_status(DESIGN_REVIEW.into(), DECK.into(), "done".into())
        .unwrap();
    let row = phone.action(DESIGN_REVIEW, DECK);
    assert_eq!(row["action"]["status"], "done");
    assert_eq!(row["pending"], true);
    assert_eq!(phone.client.status().unwrap().pending_ops, 1);
    let meeting: Value =
        serde_json::from_str(&phone.client.meeting(DESIGN_REVIEW.into()).unwrap().unwrap())
            .unwrap();
    let action = meeting["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == DECK)
        .unwrap()
        .clone();
    assert_eq!(
        (action["status"].as_str(), action["pending"].as_bool()),
        (Some("done"), Some(true))
    );

    let report = phone.client.sync(vec![]).unwrap();
    assert_eq!(report.ops_applied, 1);
    assert_eq!(report.received, 1);
    let row = phone.action(DESIGN_REVIEW, DECK);
    assert_eq!(row["action"]["status"], "done");
    assert_eq!(row["pending"], false);
    assert_eq!(phone.client.status().unwrap().pending_ops, 0);

    let ops = host.delegate.ops.lock();
    assert_eq!(ops.len(), 1);
    assert_eq!(ops[0]["type"], "action.setStatus");
    assert_eq!(ops[0]["meetingId"], DESIGN_REVIEW);
    assert_eq!(ops[0]["actionId"], DECK);
    assert_eq!(
        ops[0]["actionText"],
        "Send the revised pricing deck to Maya"
    );
    assert_eq!(ops[0]["status"], "done");
    assert!(ops[0]["opId"].as_str().is_some_and(|id| id.len() == 36));
    assert!(ops[0]["at"].as_str().is_some_and(|at| at.ends_with('Z')));
}

#[test]
fn a_deferred_op_stays_pending_until_the_next_sync() {
    let host = Host::new();
    host.delegate.on_op(|_, _| OpOutcome {
        status: "deferred".into(),
        message: None,
    });
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();
    phone
        .client
        .set_action_status(DESIGN_REVIEW.into(), DECK.into(), "done".into())
        .unwrap();
    assert!(phone.client.sync(vec![]).is_err());
    assert_eq!(phone.client.status().unwrap().pending_ops, 1);
    assert_eq!(phone.action(DESIGN_REVIEW, DECK)["pending"], true);

    apply_status_ops(&host);
    assert_eq!(phone.client.sync(vec![]).unwrap().ops_applied, 1);
    assert_eq!(phone.client.status().unwrap().pending_ops, 0);
    assert_eq!(phone.action(DESIGN_REVIEW, DECK)["pending"], false);
}

#[test]
fn an_unmatched_op_reverts_and_keeps_a_note() {
    let host = Host::new();
    host.delegate.on_op(|_, _| OpOutcome {
        status: "unmatched".into(),
        message: Some("The action changed on the Mac.".into()),
    });
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();
    phone
        .client
        .set_action_status(DESIGN_REVIEW.into(), DECK.into(), "done".into())
        .unwrap();
    assert_eq!(phone.action(DESIGN_REVIEW, DECK)["pending"], true);

    let report = phone.client.sync(vec![]).unwrap();
    assert_eq!(report.ops_applied, 0);
    let row = phone.action(DESIGN_REVIEW, DECK);
    assert_eq!(row["action"]["status"], "open");
    assert_eq!(row["pending"], false);
    assert_eq!(row["syncNote"]["status"], "unmatched");
    assert_eq!(row["syncNote"]["requestedStatus"], "done");
    assert_eq!(row["syncNote"]["message"], "The action changed on the Mac.");
    assert_eq!(phone.client.status().unwrap().pending_ops, 0);

    Host::set_status(&host.server, DESIGN_REVIEW, "act-58ab2e19", "open");
    phone.client.sync(vec![]).unwrap();
    assert!(phone.action(DESIGN_REVIEW, DECK).get("syncNote").is_none());
}

#[test]
fn offline_changes_wait_for_the_mac_and_coalesce() {
    let host = Host::new();
    apply_status_ops(&host);
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();
    host.server.stop();
    assert!(!host.server.is_running());

    phone
        .client
        .set_action_status(DESIGN_REVIEW.into(), DECK.into(), "done".into())
        .unwrap();
    phone
        .client
        .set_action_status(DESIGN_REVIEW.into(), DECK.into(), "deferred".into())
        .unwrap();
    assert!(matches!(
        phone.client.sync(vec![]),
        Err(SyncError::Unreachable(_))
    ));
    assert_eq!(phone.client.status().unwrap().pending_ops, 1);
    assert_eq!(
        phone.action(DESIGN_REVIEW, DECK)["action"]["status"],
        "deferred"
    );
    assert_eq!(phone.action(DESIGN_REVIEW, DECK)["pending"], true);

    host.server.start().unwrap();
    let address = format!("127.0.0.1:{}", host.server.bound_port());
    let report = phone.client.sync(vec![address]).unwrap();
    assert_eq!(report.ops_applied, 1);
    assert_eq!(host.delegate.ops.lock().len(), 1);
    assert_eq!(host.delegate.ops.lock()[0]["status"], "deferred");
    let row = phone.action(DESIGN_REVIEW, DECK);
    assert_eq!(
        (row["action"]["status"].as_str(), row["pending"].as_bool()),
        (Some("deferred"), Some(false))
    );
}

#[test]
fn status_changes_need_a_known_action_and_status() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();
    let set = |meeting: &str, action: &str, status: &str| {
        phone
            .client
            .set_action_status(meeting.into(), action.into(), status.into())
    };
    assert!(matches!(
        set(DESIGN_REVIEW, DECK, "finished"),
        Err(SyncError::InvalidInput(_))
    ));
    assert!(matches!(
        set(DESIGN_REVIEW, "act-missing", "done"),
        Err(SyncError::InvalidInput(_))
    ));
    assert!(matches!(
        set("no-meeting", DECK, "done"),
        Err(SyncError::InvalidInput(_))
    ));
    assert!(matches!(
        Phone::new()
            .client
            .set_action_status(DESIGN_REVIEW.into(), DECK.into(), "done".into()),
        Err(SyncError::InvalidInput(_))
    ));
}

struct Collector(Arc<Mutex<Vec<String>>>);

impl AskListener for Collector {
    fn on_delta(&self, text: String) {
        self.0.lock().push(text);
    }
}

fn question(request_id: &str) -> String {
    json!({
        "requestId": request_id, "conversationId": "c1",
        "question": "What did we decide about onboarding this week?",
        "history": [], "scope": { "day": "2026-10-30" }
    })
    .to_string()
}

#[test]
fn sample_ask_answers_from_the_real_store_without_connecting() {
    let phone = Phone::sample();
    let request = question("sample-q1");
    phone.client.queue_question(request.clone()).unwrap();

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let deltas = Arc::new(Mutex::new(Vec::new()));
    let result = phone
        .client
        .ask(
            request,
            vec![listener.local_addr().unwrap().to_string()],
            Box::new(Collector(Arc::clone(&deltas))),
        )
        .unwrap();
    let result: Value = serde_json::from_str(&result).unwrap();
    let answer = result["answer"].as_str().unwrap();
    assert!(answer.to_lowercase().contains("onboarding"), "{answer}");
    assert_eq!(result["requestId"], "sample-q1");
    assert_eq!(result["engineLabel"], "Sample library");
    let citations = result["citations"].as_array().unwrap();
    assert!(!citations.is_empty());
    assert!(citations.iter().any(|citation| {
        citation["meetingId"] == super::STANDUP || citation["meetingId"] == DESIGN_REVIEW
    }));
    for citation in citations {
        assert!(answer.contains(&format!("[{}]", citation["index"])));
        assert!(
            phone
                .client
                .meeting(citation["meetingId"].as_str().unwrap().into())
                .unwrap()
                .is_some()
        );
    }
    assert_eq!(deltas.lock().concat(), answer);
    assert!(
        matches!(listener.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock)
    );
    assert!(phone.client.queued_questions().unwrap().is_empty());
    let history = phone.client.ask_history(10).unwrap();
    assert_eq!(history.len(), 1);
    let saved: Value = serde_json::from_str(&history[0]).unwrap();
    assert_eq!(saved["result"], result);
}

#[test]
fn sample_ask_handles_unknown_topics_without_changing_unpaired_behavior() {
    let request = json!({
        "requestId": "sample-q2", "conversationId": "c1",
        "question": "Do platypuses fly spacecraft?", "history": []
    })
    .to_string();
    let phone = Phone::sample();
    let answer = phone
        .client
        .ask(request.clone(), vec![], Box::new(Collector(Arc::default())))
        .unwrap();
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert!(
        answer["answer"]
            .as_str()
            .unwrap()
            .contains("sample library")
    );
    assert!(answer["citations"].as_array().unwrap().is_empty());
    assert!(matches!(
        Phone::new()
            .client
            .ask(request, vec![], Box::new(Collector(Arc::default()))),
        Err(SyncError::NotPaired(_))
    ));
}

#[test]
fn sample_ask_ios_suggestions_return_cited_fixture_facts() {
    let cases = [
        (
            "What came up about onboarding?",
            "Test the onboarding flow with five customers before release",
            super::STANDUP,
        ),
        (
            "What came up about pricing?",
            "Share pricing tiers with legal",
            "3f6c2a10-8a4e-4d2b-9b1e-0a1b2c3d4e03",
        ),
        (
            "What came up in the Northwind call?",
            "Annual plan gets a 15% discount",
            "3f6c2a10-8a4e-4d2b-9b1e-0a1b2c3d4e03",
        ),
    ];
    let phone = Phone::sample();
    for (index, (question, expected, meeting_id)) in cases.into_iter().enumerate() {
        let request = json!({
            "requestId": format!("sample-suggestion-{index}"), "conversationId": "suggestions",
            "question": question, "history": []
        })
        .to_string();
        let result = phone
            .client
            .ask(request, vec![], Box::new(Collector(Arc::default())))
            .unwrap();
        let result: Value = serde_json::from_str(&result).unwrap();
        let answer = result["answer"].as_str().unwrap();
        assert!(
            result["citations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|citation| {
                    citation["meetingId"] == meeting_id
                        && answer.contains(&format!("{expected} [{}]", citation["index"]))
                }),
            "{question}: {result}"
        );
    }
}

#[test]
fn asking_after_pairing_the_sample_uses_the_computer() {
    let host = Host::new();
    let asked = Arc::new(AtomicUsize::new(0));
    let asked_by_host = Arc::clone(&asked);
    host.delegate.on_ask(move |request, sink| {
        asked_by_host.fetch_add(1, Ordering::SeqCst);
        sink.done(
            json!({
                "requestId": request["requestId"], "answer": "Computer answer.",
                "citations": [], "engineLabel": "Remote test engine", "location": "remote",
                "answeredAt": "2026-10-31T07:15:02.000Z"
            })
            .to_string(),
        );
    });
    let phone = Phone::sample();
    phone
        .client
        .ask(
            question("sample-before-pairing"),
            vec![],
            Box::new(Collector(Arc::default())),
        )
        .unwrap();
    assert_eq!(phone.client.ask_history(0).unwrap().len(), 1);
    phone.client.pair(host.offer()).unwrap();
    assert!(!phone.client.is_sample().unwrap());
    assert!(phone.client.ask_history(0).unwrap().is_empty());

    let answer = phone
        .client
        .ask(
            question("paired-after-sample"),
            vec![],
            Box::new(Collector(Arc::default())),
        )
        .unwrap();
    let answer: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(answer["answer"], "Computer answer.");
    assert_eq!(answer["location"], "remote");
}

#[test]
fn asking_streams_the_answer_and_keeps_it() {
    let host = Host::new();
    host.delegate.on_ask(|request, sink| {
        std::thread::spawn(move || {
            for part in ["You agreed to cut ", "onboarding to three steps ", "[1]."] {
                std::thread::sleep(Duration::from_millis(30));
                sink.delta(part.into());
            }
            let result = json!({
                "requestId": request["requestId"],
                "answer": "You agreed to cut onboarding to three steps [1].",
                "citations": [ { "index": 1, "meetingId": DESIGN_REVIEW, "at": 724, "label": "Design review — onboarding · 12:04" } ],
                "engineLabel": "Test engine", "location": "mac", "answeredAt": "2026-10-31T07:15:02.000Z"
            });
            sink.done(result.to_string());
            sink.delta("ignored".into());
            sink.failed("ignored".into());
        });
    });
    let phone = Phone::paired(&host);
    phone.client.queue_question(question("q1")).unwrap();
    assert_eq!(phone.client.queued_questions().unwrap().len(), 1);

    let deltas = Arc::new(Mutex::new(Vec::new()));
    let result = phone
        .client
        .ask(
            question("q1"),
            vec![],
            Box::new(Collector(Arc::clone(&deltas))),
        )
        .unwrap();
    assert_eq!(
        *deltas.lock(),
        ["You agreed to cut ", "onboarding to three steps ", "[1]."]
    );
    let result: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(result["requestId"], "q1");
    assert_eq!(result["citations"][0]["meetingId"], DESIGN_REVIEW);
    assert_eq!(result["location"], "mac");

    let history = phone.client.ask_history(10).unwrap();
    assert_eq!(history.len(), 1);
    let entry: Value = serde_json::from_str(&history[0]).unwrap();
    assert_eq!(
        entry["request"]["question"],
        "What did we decide about onboarding this week?"
    );
    assert_eq!(
        entry["result"]["answer"],
        "You agreed to cut onboarding to three steps [1]."
    );
    assert!(phone.client.queued_questions().unwrap().is_empty());

    phone
        .client
        .ask(question("q2"), vec![], Box::new(Collector(Arc::default())))
        .unwrap();
    let history = phone.client.ask_history(0).unwrap();
    assert_eq!(history.len(), 2);
    assert!(history[0].contains("\"q2\""));
    assert_eq!(phone.client.ask_history(1).unwrap().len(), 1);
}

#[test]
fn a_slow_answer_without_text_keeps_the_connection() {
    let host = Host::new();
    host.delegate.on_ask(|request, sink| {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(4));
            let result = json!({
                "requestId": request["requestId"], "answer": "Done.", "citations": [],
                "engineLabel": "Test engine", "location": "mac", "answeredAt": "2026-10-31T07:15:02.000Z"
            });
            sink.done(result.to_string());
        });
    });
    let phone = Phone::paired(&host);
    let slow = crate::wire::Tuning {
        idle_timeout: Duration::from_secs(2),
        ask_timeout: Duration::from_secs(30),
        ..fast_tuning()
    };
    host.server.set_tuning(slow.clone());
    phone.client.set_tuning(slow);
    let result = phone
        .client
        .ask(question("q1"), vec![], Box::new(Collector(Arc::default())))
        .unwrap();
    let result: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(result["answer"], "Done.");
}

#[test]
fn a_failed_answer_is_an_error_and_is_not_kept() {
    let host = Host::new();
    host.delegate
        .on_ask(|_, sink| sink.failed("The model is not loaded.".into()));
    let phone = Phone::paired(&host);
    let error = phone
        .client
        .ask(question("q1"), vec![], Box::new(Collector(Arc::default())))
        .unwrap_err();
    assert_eq!(
        error,
        SyncError::Protocol("The model is not loaded.".into())
    );
    assert!(phone.client.ask_history(0).unwrap().is_empty());

    host.delegate.on_ask(|_, sink| sink.done("not json".into()));
    assert!(matches!(
        phone
            .client
            .ask(question("q2"), vec![], Box::new(Collector(Arc::default()))),
        Err(SyncError::Protocol(_))
    ));
}

fn answer_slowly(
    asked: &Arc<AtomicUsize>,
    pause: Duration,
) -> impl Fn(Value, Arc<crate::AskSink>) + Send + Sync + 'static + use<> {
    let asked = Arc::clone(asked);
    move |request, sink| {
        asked.fetch_add(1, Ordering::SeqCst);
        sink.delta("Three ".into());
        std::thread::spawn(move || {
            std::thread::sleep(pause);
            sink.delta("steps.".into());
            let result = json!({
                "requestId": request["requestId"], "answer": "Three steps.", "citations": [],
                "engineLabel": "Test engine", "location": "mac", "answeredAt": "2026-10-31T07:15:02.000Z"
            });
            sink.done(result.to_string());
        });
    }
}

fn impatient(phone: &Phone, wait: Duration) {
    phone.client.set_tuning(crate::wire::Tuning {
        ask_timeout: wait,
        ..fast_tuning()
    });
}

#[test]
fn an_answer_the_phone_left_is_finished_and_picked_up() {
    let host = Host::new();
    let asked = Arc::new(AtomicUsize::new(0));
    host.delegate
        .on_ask(answer_slowly(&asked, Duration::from_millis(800)));
    let phone = Phone::paired(&host);
    impatient(&phone, Duration::from_millis(200));
    let error = phone
        .client
        .ask(question("q1"), vec![], Box::new(Collector(Arc::default())))
        .unwrap_err();
    assert!(matches!(error, SyncError::Interrupted(_)), "{error:?}");
    assert_eq!(phone.client.queued_questions().unwrap().len(), 1);
    assert!(phone.client.ask_history(0).unwrap().is_empty());

    std::thread::sleep(Duration::from_millis(1200));
    impatient(&phone, Duration::from_secs(5));
    let deltas = Arc::new(Mutex::new(Vec::new()));
    let result = phone
        .client
        .ask(
            question("q1"),
            vec![],
            Box::new(Collector(Arc::clone(&deltas))),
        )
        .unwrap();
    assert_eq!(*deltas.lock(), ["Three steps."]);
    let result: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(result["answer"], "Three steps.");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(phone.client.queued_questions().unwrap().is_empty());
    assert_eq!(phone.client.ask_history(0).unwrap().len(), 1);

    phone
        .client
        .ask(question("q1"), vec![], Box::new(Collector(Arc::default())))
        .unwrap();
    assert_eq!(phone.client.ask_history(0).unwrap().len(), 1);
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

#[test]
fn asking_again_while_the_mac_is_answering_continues_the_answer() {
    let host = Host::new();
    let asked = Arc::new(AtomicUsize::new(0));
    host.delegate
        .on_ask(answer_slowly(&asked, Duration::from_millis(1500)));
    let phone = Phone::paired(&host);
    impatient(&phone, Duration::from_millis(300));
    assert!(matches!(
        phone
            .client
            .ask(question("q1"), vec![], Box::new(Collector(Arc::default()))),
        Err(SyncError::Interrupted(_))
    ));

    impatient(&phone, Duration::from_secs(5));
    let deltas = Arc::new(Mutex::new(Vec::new()));
    let result = phone
        .client
        .ask(
            question("q1"),
            vec![],
            Box::new(Collector(Arc::clone(&deltas))),
        )
        .unwrap();
    assert_eq!(*deltas.lock(), ["Three ", "steps."]);
    let result: Value = serde_json::from_str(&result).unwrap();
    assert_eq!(result["requestId"], "q1");
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

#[test]
fn kept_answers_are_per_device_and_expire() {
    let host = Host::new();
    let asked = Arc::new(AtomicUsize::new(0));
    host.delegate.on_ask(answer_slowly(&asked, Duration::ZERO));
    let phone = Phone::paired(&host);
    let ask = |phone: &Phone| {
        phone
            .client
            .ask(question("q1"), vec![], Box::new(Collector(Arc::default())))
            .unwrap()
    };
    ask(&phone);
    ask(&phone);
    assert_eq!(asked.load(Ordering::SeqCst), 1);

    let tablet = Phone::paired(&host);
    ask(&tablet);
    assert_eq!(asked.load(Ordering::SeqCst), 2);

    host.server.set_tuning(crate::wire::Tuning {
        answer_retention: Duration::ZERO,
        ..fast_tuning()
    });
    ask(&phone);
    assert_eq!(asked.load(Ordering::SeqCst), 3);
}

#[test]
fn revoking_ask_or_clearing_answers_prevents_cached_replay() {
    let host = Host::new();
    let asked = Arc::new(AtomicUsize::new(0));
    host.delegate.on_ask(answer_slowly(&asked, Duration::ZERO));
    let phone = Phone::paired(&host);
    let ask = || {
        phone
            .client
            .ask(question("q1"), vec![], Box::new(Collector(Arc::default())))
    };
    ask().unwrap();
    assert_eq!(asked.load(Ordering::SeqCst), 1);

    host.delegate
        .accepts_questions
        .store(false, Ordering::SeqCst);
    let refused = ask();
    assert!(
        matches!(refused, Err(SyncError::Protocol(ref msg)) if msg.contains("turned off")),
        "{refused:?}"
    );
    assert_eq!(asked.load(Ordering::SeqCst), 1);

    host.delegate
        .accepts_questions
        .store(true, Ordering::SeqCst);
    host.server.clear_answers();
    ask().unwrap();
    assert_eq!(
        asked.load(Ordering::SeqCst),
        2,
        "clearing answers forces a fresh ask instead of replaying the cached answer"
    );
}

#[test]
fn queued_questions_leave_the_queue_only_once_answered() {
    let host = Host::new();
    let asked = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&asked);
    host.delegate.on_ask(move |_, sink| {
        counter.fetch_add(1, Ordering::SeqCst);
        sink.failed("The model is not loaded.".into());
    });
    let phone = Phone::paired(&host);
    let queued = |phone: &Phone| -> Vec<String> {
        phone
            .client
            .queued_questions()
            .unwrap()
            .iter()
            .map(|q| {
                serde_json::from_str::<Value>(q).unwrap()["requestId"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect()
    };
    phone.client.queue_question(question("q1")).unwrap();
    phone.client.queue_question(question("q2")).unwrap();

    phone.client.sync(vec![]).unwrap();
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    assert_eq!(queued(&phone), ["q1", "q2"]);

    let ask = |phone: &Phone, id: &str, extra: Vec<String>| {
        phone
            .client
            .ask(question(id), extra, Box::new(Collector(Arc::default())))
    };
    assert!(matches!(
        ask(&phone, "q1", vec![]),
        Err(SyncError::Protocol(_))
    ));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert_eq!(queued(&phone), ["q1", "q2"]);

    host.server.stop();
    assert!(matches!(
        ask(&phone, "q1", vec![]),
        Err(SyncError::Unreachable(_))
    ));
    assert_eq!(queued(&phone), ["q1", "q2"]);

    host.server.start().unwrap();
    host.delegate.on_ask(|request, sink| {
        let result = json!({ "requestId": request["requestId"], "answer": "Three steps.", "citations": [],
                             "engineLabel": "Test engine", "location": "mac", "answeredAt": "2026-10-31T07:15:02.000Z" });
        sink.done(result.to_string());
    });
    let address = format!("127.0.0.1:{}", host.server.bound_port());
    ask(&phone, "q1", vec![address.clone()]).unwrap();
    assert_eq!(queued(&phone), ["q2"]);
    assert_eq!(phone.client.ask_history(0).unwrap().len(), 1);
    ask(&phone, "q3", vec![address]).unwrap();
    assert_eq!(queued(&phone), ["q2"]);
}

#[test]
fn ask_needs_a_pairing_and_a_well_formed_question() {
    let phone = Phone::new();
    let ask = |json: &str| {
        phone
            .client
            .ask(json.into(), vec![], Box::new(Collector(Arc::default())))
    };
    assert!(matches!(ask(&question("q")), Err(SyncError::NotPaired(_))));
    assert!(matches!(ask("nope"), Err(SyncError::InvalidInput(_))));
    assert!(matches!(
        ask(r#"{"question":"Why?"}"#),
        Err(SyncError::InvalidInput(_))
    ));
    assert!(matches!(
        ask(r#"{"requestId":"q","question":" "}"#),
        Err(SyncError::InvalidInput(_))
    ));
    assert!(matches!(
        phone.client.queue_question("{}".into()),
        Err(SyncError::InvalidInput(_))
    ));
}

#[test]
fn records_published_while_connected_are_pushed() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    let (channel, mut inbox) = phone.client.open_live().unwrap();
    let date = days_after_latest(1);
    let day = json!({ "date": date, "timeline": { "trackedSeconds": 60, "sessions": [] }, "meetingIds": [] });
    assert!(
        host.server
            .publish("day".into(), date.clone(), day.to_string())
            .unwrap()
    );
    let seen = recv_until(&channel, &mut inbox, |m| {
        matches!(m, Message::Records { .. })
    });
    let Some(Message::Records {
        items,
        last_seq,
        done,
        ..
    }) = seen.last()
    else {
        panic!("expected records")
    };
    assert!(*done);
    assert_eq!(*last_seq, host.server.current_seq().unwrap());
    assert_eq!(items.len(), 1);
    assert_eq!(
        (items[0].kind.as_str(), items[0].key.as_str()),
        ("day", date.as_str())
    );
    assert_eq!(items[0].body, day);

    assert!(host.server.remove("day".into(), date).unwrap());
    let seen = recv_until(&channel, &mut inbox, |m| {
        matches!(m, Message::Records { .. })
    });
    let Some(Message::Records { items, .. }) = seen.last() else {
        panic!("expected records")
    };
    assert!(items[0].deleted);
    assert_eq!(items[0].version, 2);
}

#[test]
fn an_interrupted_catch_up_repeats_safely() {
    let host = Host::new();
    let mut tuning = fast_tuning();
    tuning.batch_bytes = 2048;
    host.server.set_tuning(tuning);
    let phone = Phone::paired(&host);
    let (channel, mut inbox) = phone.client.open_session("sync", 0).unwrap();
    let seen = recv_until(&channel, &mut inbox, |m| {
        matches!(m, Message::Records { .. })
    });
    let Some(Message::Records { items, done, .. }) = seen.last() else {
        panic!("expected records")
    };
    assert!(!done, "a small batch size splits the catch-up");
    assert!(!items.is_empty() && items.len() < 19);
    phone.client.apply_batch(items, None).unwrap();
    channel.close();
    drop(inbox);
    assert_eq!(phone.client.status().unwrap().cursor, 0);

    let report = phone.client.sync(vec![]).unwrap();
    assert_eq!(report.cursor, host.server.current_seq().unwrap());
    assert_eq!(report.received as usize, 19 - items.len());
    assert_eq!(phone.client.meetings(None, None, 0).unwrap().len(), 6);
    assert_eq!(phone.client.days(0).unwrap().len(), 4);
    assert_eq!(phone.client.people().unwrap().len(), 4);
    assert!(
        phone
            .client
            .transcript(DESIGN_REVIEW.into())
            .unwrap()
            .is_some()
    );
}

#[test]
fn catch_up_is_newest_first_in_batches() {
    let host = Host::new();
    let mut tuning = fast_tuning();
    tuning.batch_bytes = 4096;
    host.server.set_tuning(tuning);
    let phone = Phone::paired(&host);
    let (channel, mut inbox) = phone.client.open_session("sync", 0).unwrap();
    let seen = recv_until(&channel, &mut inbox, |m| {
        matches!(m, Message::Records { done: true, .. })
    });
    let items: Vec<&Envelope> = seen
        .iter()
        .flat_map(|m| match m {
            Message::Records { items, .. } => items.iter().collect(),
            _ => Vec::new(),
        })
        .collect();
    assert!(seen.len() > 2);
    assert_eq!(items.len(), 19);
    assert!(
        items
            .windows(2)
            .all(|pair| pair[0].sort_key >= pair[1].sort_key)
    );
    let position = |kind: &str| {
        items
            .iter()
            .position(|e| e.kind == kind && e.key == DESIGN_REVIEW)
            .unwrap()
    };
    assert!(position("meeting") < position("transcript"));
    for message in &seen[..seen.len() - 1] {
        if let Message::Records { items, done, .. } = message {
            assert!(!done);
            let size: usize = items
                .iter()
                .map(|e| serde_json::to_string(e).unwrap().len() + 1)
                .sum();
            assert!(size <= 4096 || items.len() == 1, "{size}");
        }
    }
}

#[test]
fn tombstones_reach_the_phone() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();
    assert!(
        host.server
            .remove("meeting".into(), DESIGN_REVIEW.into())
            .unwrap()
    );
    assert!(
        host.server
            .remove("transcript".into(), DESIGN_REVIEW.into())
            .unwrap()
    );
    let report = phone.client.sync(vec![]).unwrap();
    assert_eq!((report.received, report.deleted), (0, 2));
    assert!(
        phone
            .client
            .meeting(DESIGN_REVIEW.into())
            .unwrap()
            .is_none()
    );
    assert!(
        phone
            .client
            .transcript(DESIGN_REVIEW.into())
            .unwrap()
            .is_none()
    );
    assert_eq!(phone.client.meetings(None, None, 0).unwrap().len(), 5);
    assert!(
        phone
            .client
            .search("revised deck".into(), 10)
            .unwrap()
            .iter()
            .all(|hit| hit.meeting_id.as_deref() != Some(DESIGN_REVIEW))
    );
    assert!(
        phone
            .client
            .actions(Default::default())
            .unwrap()
            .iter()
            .all(|row| !row.contains(DECK))
    );
}

#[test]
fn a_newer_protocol_version_is_refused() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    let (channel, mut inbox) = phone.client.connect_raw().unwrap();
    channel
        .send(&Message::Hello {
            protocol_version: 2,
            schema_version: 1,
            device_id: phone.device_id.clone(),
            cursor: 0,
            purpose: "sync".into(),
            deflate: false,
            resume: None,
        })
        .unwrap();
    let seen = recv_until(&channel, &mut inbox, |m| matches!(m, Message::Error { .. }));
    let Some(Message::Error { code, .. }) = seen.last() else {
        panic!("expected an error")
    };
    assert_eq!(code, "unsupported_version");
}

#[test]
fn quiet_connections_are_closed() {
    let host = Host::new();
    let mut tuning = fast_tuning();
    tuning.idle_timeout = Duration::from_millis(700);
    host.server.set_tuning(tuning);
    let phone = Phone::paired(&host);
    let (channel, mut inbox) = phone.client.open_session("ask", 0).unwrap();
    let started = Instant::now();
    while inbox.poll(&channel).is_ok() {
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "the Mac kept the connection open"
        );
    }
    assert!(started.elapsed() >= Duration::from_millis(500));
}

#[test]
fn stopping_the_server_closes_sessions_and_it_can_start_again() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    let (channel, mut inbox) = phone.client.open_live().unwrap();
    wait_for(|| !host.server.connected_device_ids().is_empty());
    host.server.stop();
    assert!(!host.server.is_running());
    let tuning = fast_tuning();
    let deadline = Some(Instant::now() + Duration::from_secs(5));
    while inbox.recv(&channel, &tuning, deadline).is_ok() {}
    wait_for(|| host.server.connected_device_ids().is_empty());
    host.server.start().unwrap();
    assert!(host.server.is_running());
    let address = format!("127.0.0.1:{}", host.server.bound_port());
    assert_eq!(phone.client.sync(vec![address]).unwrap().received, 0);
}

fn publish_transcript(host: &Host, meeting: &str, word: &str) -> usize {
    let segments: Vec<Value> = (0..4_000)
        .map(|i| json!({ "start": i, "end": i + 1, "speaker": "Maya", "text": format!("{word} {i}") }))
        .collect();
    let body = json!({ "meetingId": meeting, "segments": segments }).to_string();
    host.server
        .publish("transcript".into(), meeting.into(), body.clone())
        .unwrap();
    body.len()
}

fn publish_long_transcript(host: &Host) -> usize {
    publish_transcript(host, DESIGN_REVIEW, "line")
}

fn bytes_from_host(host: &Host, sync: impl FnOnce(String)) -> usize {
    let (address, from_host) = counting_proxy(host.server.bound_port());
    sync(address);
    from_host.load(Ordering::SeqCst)
}

fn say_hello(phone: &Phone, cursor: u64) -> (Arc<Channel>, Inbox) {
    let (channel, inbox) = phone.client.connect_raw().unwrap();
    channel
        .send(&Message::Hello {
            protocol_version: 1,
            schema_version: 1,
            device_id: phone.device_id.clone(),
            cursor,
            purpose: "sync".into(),
            deflate: true,
            resume: None,
        })
        .unwrap();
    (channel, inbox)
}

fn sends_compressed(phone: &Phone, cursor: u64) -> bool {
    let (channel, mut inbox) = say_hello(phone, cursor);
    let deadline = Some(Instant::now() + Duration::from_secs(10));
    loop {
        match inbox.recv(&channel, &fast_tuning(), deadline) {
            Ok(Message::Records { done: true, .. }) => return false,
            Ok(_) => {}
            Err(SyncError::Protocol(reason))
                if reason
                    == "A compressed message arrived that this side did not offer to read." =>
            {
                return true;
            }
            Err(other) => panic!("{other:?}"),
        }
    }
}

fn counting_proxy(host_port: u16) -> (String, Arc<AtomicUsize>) {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let from_host = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&from_host);
    std::thread::spawn(move || {
        let (mut phone, _) = listener.accept().unwrap();
        let mut host = TcpStream::connect(("127.0.0.1", host_port)).unwrap();
        let (mut phone_in, mut host_out) = (phone.try_clone().unwrap(), host.try_clone().unwrap());
        std::thread::spawn(move || std::io::copy(&mut phone_in, &mut host_out));
        let mut buffer = [0u8; 16 * 1024];
        while let Ok(read) = host.read(&mut buffer) {
            if read == 0 {
                break;
            }
            count.fetch_add(read, Ordering::SeqCst);
            if phone.write_all(&buffer[..read]).is_err() {
                break;
            }
        }
    });
    (address, from_host)
}

#[test]
fn a_sync_sends_large_batches_compressed() {
    let host = Host::new();
    let transcript = publish_long_transcript(&host);
    let phone = Phone::paired(&host);
    let (address, from_host) = counting_proxy(host.server.bound_port());
    let report = phone.client.sync(vec![address.clone()]).unwrap();
    assert_eq!(report.address, address);
    let sent = from_host.load(Ordering::SeqCst);
    assert!(sent > 0 && sent < transcript / 2, "{sent} of {transcript}");
    let received = phone.client.transcript(DESIGN_REVIEW.into()).unwrap();
    assert!(received.unwrap().contains("line 3999"));
}

#[test]
fn a_phone_that_does_not_offer_compression_gets_plain_records() {
    let host = Host::new();
    publish_long_transcript(&host);
    let phone = Phone::paired(&host);
    let (channel, mut inbox) = phone.client.connect_raw().unwrap();
    channel
        .send(&Message::Hello {
            protocol_version: 1,
            schema_version: 1,
            device_id: phone.device_id.clone(),
            cursor: 0,
            purpose: "sync".into(),
            deflate: false,
            resume: None,
        })
        .unwrap();
    let seen = recv_until(&channel, &mut inbox, |m| {
        matches!(m, Message::Records { done: true, .. })
    });
    let items = seen.iter().map(|m| match m {
        Message::Records { items, .. } => items.len(),
        _ => 0,
    });
    assert_eq!(items.sum::<usize>(), 19);
}

#[test]
fn syncs_after_the_first_are_plain() {
    let host = Host::new();
    publish_long_transcript(&host);
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();
    let changed = publish_transcript(&host, DESIGN_REVIEW, "changed");
    let sent = bytes_from_host(&host, |address| {
        assert_eq!(phone.client.sync(vec![address]).unwrap().received, 1);
    });
    assert!(sent > changed, "{sent} of {changed}");
}

#[test]
fn a_device_that_always_claims_a_first_sync_gets_changed_records_plain() {
    let host = Host::empty();
    publish_transcript(&host, DESIGN_REVIEW, "before");
    publish_long_transcript(&host);
    let phone = Phone::paired(&host);
    assert!(sends_compressed(&phone, 0));
    assert!(!sends_compressed(&phone, 1));
    assert!(sends_compressed(&phone, 0));
    publish_transcript(&host, DESIGN_REVIEW, "changed");
    assert!(!sends_compressed(&phone, 0));
    assert!(!sends_compressed(&phone, 0));
}

#[test]
fn a_device_that_synced_before_compression_existed_stays_plain() {
    let host = Host::empty();
    publish_long_transcript(&host);
    let phone = Phone::paired(&host);
    assert!(!sends_compressed(&phone, 1));
    assert!(!sends_compressed(&phone, 0));
}

#[test]
fn a_first_sync_must_save_its_cutoff_before_welcome() {
    let host = Host::empty();
    publish_long_transcript(&host);
    let phone = Phone::paired(&host);
    let db =
        rusqlite::Connection::open(host._dir.path().join("companion/companion.sqlite")).unwrap();
    db.execute_batch(
        "CREATE TRIGGER reject_cutoff BEFORE UPDATE OF snapshot ON sync_pairings
         BEGIN SELECT RAISE(ABORT, 'cutoff unavailable'); END;",
    )
    .unwrap();
    let (channel, mut inbox) = say_hello(&phone, 0);
    let deadline = Some(Instant::now() + Duration::from_secs(5));
    let first = inbox.recv(&channel, &fast_tuning(), deadline);
    assert!(first.is_err(), "unexpected reply before cutoff: {first:?}");
    db.execute_batch("DROP TRIGGER reject_cutoff").unwrap();
    assert!(sends_compressed(&phone, 0));
}

#[test]
fn pairing_again_retires_a_connection_waiting_for_hello() {
    let host = Host::empty();
    publish_long_transcript(&host);
    let phone = Phone::paired(&host);
    let (channel, mut inbox) = phone.client.connect_raw().unwrap();
    wait_for(|| {
        host.server
            .connected_device_ids()
            .contains(&phone.device_id)
    });
    phone.client.pair(host.offer()).unwrap();
    let deadline = Some(Instant::now() + Duration::from_secs(5));
    assert!(inbox.recv(&channel, &fast_tuning(), deadline).is_err());
    assert!(sends_compressed(&phone, 0));
}

#[test]
fn a_cut_first_sync_retries_compressed_except_for_changed_records() {
    let host = Host::new();
    let mut tuning = fast_tuning();
    tuning.batch_bytes = 2048;
    host.server.set_tuning(tuning);
    let unchanged = publish_transcript(&host, STANDUP, "line");
    publish_long_transcript(&host);
    let phone = Phone::paired(&host);
    let (channel, mut inbox) = say_hello(&phone, 0);
    inbox.accept_deflate();
    recv_until(&channel, &mut inbox, |m| {
        matches!(m, Message::Records { done: false, .. })
    });
    channel.close();
    let changed = publish_transcript(&host, DESIGN_REVIEW, "changed");
    let sent = bytes_from_host(&host, |address| {
        phone.client.sync(vec![address]).unwrap();
    });
    assert!(sent > changed, "{sent} of {changed}");
    assert!(
        sent < changed + unchanged / 2,
        "{sent} of {changed} + {unchanged}"
    );
}
