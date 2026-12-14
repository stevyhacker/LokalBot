use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;

use super::{DESIGN_REVIEW, Host, Phone, fast_tuning};
use crate::wire::Tuning;
use crate::{AskListener, CancelToken, OpOutcome, SyncError, UploadListener, UploadOutcome};

const SETTLE: Duration = Duration::from_millis(200);

fn quiet_tuning() -> Tuning {
    let mut tuning = fast_tuning();
    tuning.ping_interval = Duration::from_secs(20);
    tuning.idle_timeout = Duration::from_secs(30);
    tuning.ask_timeout = Duration::from_secs(30);
    tuning.upload_finish_timeout = Duration::from_secs(30);
    tuning
}

fn quiet(host: &Host, phone: &Phone) {
    host.server.set_tuning(quiet_tuning());
    phone.client.set_tuning(quiet_tuning());
}

#[test]
fn cancellation_during_receive_discards_a_late_answer_but_preserves_revocation() {
    use crate::messages::Message;
    use crate::wire::Inbox;

    let token = CancelToken::new();
    let answer = Message::AskDone {
        request_id: "q".into(),
        result: json!({}),
    };
    token.cancel();
    assert!(matches!(
        Inbox::received(answer, Some(&token)),
        Err(SyncError::Io(_))
    ));
    assert_eq!(
        Inbox::received(Message::Revoked, Some(&token)).unwrap(),
        Message::Revoked
    );
}

struct CollectDeltas(Arc<Mutex<Vec<String>>>);

impl AskListener for CollectDeltas {
    fn on_delta(&self, text: String) {
        self.0.lock().unwrap().push(text);
    }
}

struct NoProgress;

impl UploadListener for NoProgress {
    fn on_progress(&self, _recording_id: String, _sent_bytes: u64, _total_bytes: u64) {}
}

#[test]
fn precancelled_token_aborts_sync_ask_and_upload_immediately() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    let token = CancelToken::new();
    token.cancel();
    assert!(token.is_cancelled());

    let sync_err = phone
        .client
        .sync_cancellable(vec![], Arc::clone(&token))
        .unwrap_err();
    assert!(matches!(sync_err, SyncError::Io(_)));

    let request = json!({
        "requestId": "req-precancel",
        "conversationId": "conv-1",
        "question": "What happened?",
    });
    let deltas = Arc::new(Mutex::new(Vec::new()));
    let ask_err = phone
        .client
        .ask_cancellable(
            request.to_string(),
            vec![],
            Box::new(CollectDeltas(Arc::clone(&deltas))),
            Arc::clone(&token),
        )
        .unwrap_err();
    assert!(matches!(ask_err, SyncError::Io(_)));
    assert!(phone.client.queued_questions().unwrap().is_empty());
    assert!(phone.client.ask_history(10).unwrap().is_empty());

    let recording = phone.client.begin_recording(Some("Brief".into())).unwrap();
    std::fs::write(&recording.file_path, vec![0xFFu8; 256]).unwrap();
    phone
        .client
        .finish_recording(recording.id.clone(), 5.0)
        .unwrap();

    let upload_err = phone
        .client
        .upload_recordings_cancellable(vec![], Box::new(NoProgress), token)
        .unwrap_err();
    assert!(matches!(upload_err, SyncError::Io(_)));
    let rows = phone.client.recordings().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, "waiting");
}

#[test]
fn cancelling_ask_unblocks_promptly_without_queueing() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    quiet(&host, &phone);

    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    host.delegate.on_ask(move |_request, sink| {
        sink.delta("partial ".into());
        let _ = started_tx.send(());
        let _ = release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5));
        sink.done(
            json!({
                "requestId": "req-cancel",
                "answer": "final answer",
                "citations": [],
                "answeredAt": "2026-11-26T10:00:00.000Z",
                "location": "mac",
            })
            .to_string(),
        );
    });

    let token = CancelToken::new();
    let client = Arc::clone(&phone.client);
    let ask_token = Arc::clone(&token);
    let deltas = Arc::new(Mutex::new(Vec::new()));
    let listener = CollectDeltas(Arc::clone(&deltas));
    let request = json!({
        "requestId": "req-cancel",
        "conversationId": "conv-cancel",
        "question": "Summarize the meeting",
    });

    let handle = thread::spawn(move || {
        client.ask_cancellable(request.to_string(), vec![], Box::new(listener), ask_token)
    });

    started_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("ask reached host");
    thread::sleep(SETTLE);
    let cancel_at = Instant::now();
    token.cancel();
    let result = handle.join().unwrap();
    let elapsed = cancel_at.elapsed();
    let _ = release_tx.send(());

    assert!(matches!(result, Err(SyncError::Io(_))));
    assert!(elapsed < Duration::from_secs(2), "elapsed: {elapsed:?}");
    assert!(phone.client.queued_questions().unwrap().is_empty());
    assert!(phone.client.ask_history(10).unwrap().is_empty());
}

#[test]
fn cancelling_sync_unblocks_promptly_and_releases_sync_lock() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();

    quiet(&host, &phone);

    phone
        .client
        .set_action_status(DESIGN_REVIEW.into(), "act-1f2e3d4c".into(), "done".into())
        .unwrap();

    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    host.delegate.on_op(move |_server, _op| {
        let _ = started_tx.send(());
        let _ = release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5));
        OpOutcome {
            status: "applied".into(),
            message: None,
        }
    });

    let token = CancelToken::new();
    let client = Arc::clone(&phone.client);
    let sync_token = Arc::clone(&token);
    let handle = thread::spawn(move || client.sync_cancellable(vec![], sync_token));

    started_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("sync op reached host");
    thread::sleep(SETTLE);
    let cancel_at = Instant::now();
    token.cancel();
    let result = handle.join().unwrap();
    let elapsed = cancel_at.elapsed();
    let _ = release_tx.send(());

    assert!(matches!(result, Err(SyncError::Io(_))));
    assert!(elapsed < Duration::from_secs(2), "elapsed: {elapsed:?}");
    assert_eq!(phone.client.status().unwrap().pending_ops, 1);

    host.delegate.on_op(|_server, _op| OpOutcome {
        status: "applied".into(),
        message: None,
    });
    assert!(phone.client.sync(vec![]).is_ok());
    assert_eq!(phone.client.status().unwrap().pending_ops, 0);
}

#[test]
fn cancelling_a_sync_queued_behind_another_returns_promptly() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    phone.client.sync(vec![]).unwrap();
    phone
        .client
        .set_action_status(DESIGN_REVIEW.into(), "act-1f2e3d4c".into(), "done".into())
        .unwrap();

    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    host.delegate.on_op(move |_server, _op| {
        let _ = started_tx.send(());
        let _ = release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5));
        OpOutcome {
            status: "applied".into(),
            message: None,
        }
    });

    let first_client = Arc::clone(&phone.client);
    let first = thread::spawn(move || first_client.sync(vec![]));
    started_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("the first sync holds the lock");

    let token = CancelToken::new();
    let queued_client = Arc::clone(&phone.client);
    let queued_token = Arc::clone(&token);
    let queued = thread::spawn(move || queued_client.sync_cancellable(vec![], queued_token));
    thread::sleep(SETTLE);
    let cancel_at = Instant::now();
    token.cancel();
    let result = queued.join().unwrap();
    let elapsed = cancel_at.elapsed();
    let _ = release_tx.send(());

    assert!(matches!(result, Err(SyncError::Io(_))));
    assert!(elapsed < Duration::from_secs(1), "elapsed: {elapsed:?}");
    assert!(first.join().unwrap().is_ok());
}

#[test]
fn cancelling_upload_unblocks_promptly_and_leaves_recording_waiting() {
    let host = Host::new();
    let phone = Phone::paired(&host);
    quiet(&host, &phone);

    let recording = phone
        .client
        .begin_recording(Some("Field notes".into()))
        .unwrap();
    std::fs::write(&recording.file_path, vec![0xABu8; 4096]).unwrap();
    phone
        .client
        .finish_recording(recording.id.clone(), 12.0)
        .unwrap();

    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Arc::new(Mutex::new(release_rx));
    host.delegate.on_recording(move |rec, _path| {
        let _ = started_tx.send(());
        let _ = release_rx
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5));
        UploadOutcome {
            status: "accepted".into(),
            meeting_id: rec["id"].as_str().map(str::to_owned),
            message: None,
        }
    });

    let token = CancelToken::new();
    let client = Arc::clone(&phone.client);
    let upload_token = Arc::clone(&token);
    let handle = thread::spawn(move || {
        client.upload_recordings_cancellable(vec![], Box::new(NoProgress), upload_token)
    });

    started_rx
        .recv_timeout(Duration::from_secs(3))
        .expect("upload reached host");
    thread::sleep(SETTLE);
    let cancel_at = Instant::now();
    token.cancel();
    let result = handle.join().unwrap();
    let elapsed = cancel_at.elapsed();
    let _ = release_tx.send(());

    assert!(matches!(result, Err(SyncError::Io(_))));
    assert!(elapsed < Duration::from_secs(2), "elapsed: {elapsed:?}");
    let rows = phone.client.recordings().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, "waiting");
}
