use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::resume::{ChangedKey, Position, Resume, Step};
use super::store::DeviceRow;
use super::uploads::{self, Append, Begin, Incoming};
use super::{AskSink, OpOutcome, ServerInner, UploadOutcome};
use crate::error::{Result, SyncError};
use crate::keys::KEY_LEN;
use crate::messages::Message;
use crate::net::unmap;
use crate::records::{holdings_digest, now_iso};
use crate::wire::{
    Channel, Inbox, PAIRING_ID_LEN, PREFACE_PAIRING, PREFACE_SESSION, PROTOCOL_VERSION, RawConn,
    SCHEMA_VERSION, Tuning, pairing_handshake, remote_static, session_handshake,
};

const LINGER: Duration = Duration::from_secs(2);

pub(crate) enum Event {
    Message(Message),
    Invalid(String),
    Changed,
    Revoke,
    AskFinished,
    Closed,
}

pub(super) fn serve(inner: &Arc<ServerInner>, stream: TcpStream, peer: SocketAddr) -> Result<()> {
    let tuning = inner.tuning();
    let mut conn = RawConn::new(stream, &tuning)?;
    let preface = conn.recv_packet()?;
    match preface.as_slice() {
        [PREFACE_PAIRING, pairing_id @ ..] if pairing_id.len() == PAIRING_ID_LEN => {
            serve_pairing(inner, conn, pairing_id, &tuning)
        }
        [PREFACE_SESSION] => serve_session(inner, conn, peer, &tuning),
        _ => Ok(()),
    }
}

fn serve_pairing(
    inner: &Arc<ServerInner>,
    mut conn: RawConn,
    pairing_id: &[u8],
    tuning: &Tuning,
) -> Result<()> {
    let Some(offer) = inner.offer_for(pairing_id) else {
        return Ok(());
    };
    let mut handshake = pairing_handshake(false, &inner.private_key, &offer.secret)?;
    conn.read_handshake(&mut handshake)?;
    conn.write_handshake(&mut handshake)?;
    conn.read_handshake(&mut handshake)?;
    let device_key = remote_static(&handshake)?;
    if !inner.consume_offer(pairing_id) {
        return Ok(());
    }
    let (channel, mut inbox) = conn.into_channel(handshake.into_transport_mode()?)?;
    let result = pair_device(inner, &channel, &mut inbox, &device_key, tuning);
    channel.close();
    result
}

fn pair_device(
    inner: &Arc<ServerInner>,
    channel: &Channel,
    inbox: &mut Inbox,
    device_key: &[u8; KEY_LEN],
    tuning: &Tuning,
) -> Result<()> {
    let deadline = Instant::now() + tuning.handshake_timeout;
    let (device_id, device_name, platform) = loop {
        match inbox.recv(channel, tuning, Some(deadline))? {
            Message::PairRequest {
                device_id,
                device_name,
                platform,
            } => break (device_id, device_name, platform),
            Message::Ping | Message::Unknown => {}
            _ => return Err(SyncError::protocol("Expected a pairing request.")),
        }
    };
    if device_id.trim().is_empty() || !matches!(platform.as_str(), "ios" | "ipados" | "android") {
        let _ = channel.send(&Message::Error {
            code: "bad_request".into(),
            message:
                "The pairing request needs a device id and a platform of ios, ipados or android."
                    .into(),
        });
        return Err(SyncError::protocol("Malformed pairing request."));
    }
    let approved = await_approval(inner, channel, &device_name, &platform, tuning);
    if approved {
        let mut store = inner.store.lock();
        let previous = store.device_by_key(device_key)?;
        store.add_device(&device_id, &device_name, &platform, device_key, &now_iso())?;
        for session in inner.sessions.lock().values() {
            if session.device_id == device_id
                || previous
                    .as_ref()
                    .is_some_and(|old| old.device_id == session.device_id)
            {
                session.channel.close();
            }
        }
    }
    channel.send(&Message::PairResult {
        approved,
        mac_name: inner.mac_name.clone(),
    })?;
    if approved {
        inner.delegate.devices_changed();
    }
    linger_inbox(channel, inbox, tuning);
    Ok(())
}

fn await_approval(
    inner: &Arc<ServerInner>,
    channel: &Channel,
    name: &str,
    platform: &str,
    tuning: &Tuning,
) -> bool {
    let (answer, answered) = mpsc::channel();
    let delegate = Arc::clone(&inner.delegate);
    let (name, platform) = (name.to_owned(), platform.to_owned());
    let spawned = std::thread::Builder::new()
        .name("lokalbot-sync-approval".into())
        .spawn(move || {
            let _ = answer.send(delegate.approve_pairing(name, platform));
        });
    if spawned.is_err() {
        return false;
    }
    let deadline = Instant::now() + tuning.approval_timeout;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        match answered.recv_timeout(tuning.tick().min(left)) {
            Ok(approved) => return approved,
            Err(RecvTimeoutError::Disconnected) => return false,
            Err(RecvTimeoutError::Timeout) => {
                if channel.since_last_sent() >= tuning.ping_interval
                    && channel.send(&Message::Ping).is_err()
                {
                    return false;
                }
            }
        }
    }
}

fn serve_session(
    inner: &Arc<ServerInner>,
    mut conn: RawConn,
    peer: SocketAddr,
    tuning: &Tuning,
) -> Result<()> {
    let mut handshake = session_handshake(&inner.private_key, None)?;
    conn.read_handshake(&mut handshake)?;
    let device_key = remote_static(&handshake)?;
    let (device, revoked) = {
        let store = inner.store.lock();
        let device = store.device_by_key(&device_key)?;
        let revoked = device.is_none() && store.is_revoked(&device_key)?;
        (device, revoked)
    };
    if device.is_none() && !revoked {
        return Ok(());
    }
    conn.write_handshake(&mut handshake)?;
    let (channel, mut inbox) = conn.into_channel(handshake.into_transport_mode()?)?;
    let Some(device) = device else {
        let _ = channel.send(&Message::Revoked);
        linger_inbox(&channel, &mut inbox, tuning);
        channel.close();
        return Ok(());
    };
    run_session(inner, channel, inbox, device, peer, tuning)
}

fn run_session(
    inner: &Arc<ServerInner>,
    channel: Arc<Channel>,
    mut inbox: Inbox,
    device: DeviceRow,
    peer: SocketAddr,
    tuning: &Tuning,
) -> Result<()> {
    let device_id = device.device_id.clone();
    let (events, received) = mpsc::channel();
    let session_id = {
        let store = inner.store.lock();
        if !store.has_pairing(&device)? {
            channel.close();
            return Ok(());
        }
        inner.register(&device_id, events.clone(), Arc::clone(&channel))
    };
    if !inner.running() {
        inner.unregister(session_id);
        channel.close();
        return Ok(());
    }
    let address = unmap(peer.ip()).to_string();
    let _ = inner
        .store
        .lock()
        .touch_device(&device_id, &now_iso(), Some(&address));
    inner.delegate.devices_changed();

    let reader = {
        let channel = Arc::clone(&channel);
        let events = events.clone();
        let tuning = tuning.clone();
        std::thread::Builder::new()
            .name("lokalbot-sync-reader".into())
            .spawn(move || read_loop(&channel, &mut inbox, &events, &tuning))?
    };
    let mut worker = Worker {
        inner,
        device,
        channel: Arc::clone(&channel),
        events,
        received,
        tuning: tuning.clone(),
        sent_seq: 0,
        syncing: false,
        deflate_upto: 0,
        asked: false,
        uploading: false,
        incoming: None,
    };
    let result = worker.run();
    channel.close();
    inner.unregister(session_id);
    let _ = inner
        .store
        .lock()
        .touch_device(&device_id, &now_iso(), None);
    inner.delegate.devices_changed();
    let _ = reader.join();
    result
}

fn read_loop(channel: &Channel, inbox: &mut Inbox, events: &Sender<Event>, tuning: &Tuning) {
    loop {
        match inbox.poll(channel) {
            Ok(Some(message)) => {
                if events.send(Event::Message(message)).is_err() {
                    return;
                }
            }
            Ok(None) => {
                if channel.is_closed() {
                    return;
                }
                if inbox.idle() >= tuning.idle_timeout {
                    let _ = events.send(Event::Closed);
                    return;
                }
            }
            Err(SyncError::Protocol(message)) => {
                let _ = events.send(Event::Invalid(message));
                return;
            }
            Err(_) => {
                let _ = events.send(Event::Closed);
                return;
            }
        }
    }
}

fn linger_inbox(channel: &Channel, inbox: &mut Inbox, tuning: &Tuning) {
    let deadline = Instant::now() + LINGER;
    while let Ok(message) = inbox.recv(channel, tuning, Some(deadline)) {
        if message == Message::Bye {
            break;
        }
    }
}

struct Worker<'a> {
    inner: &'a Arc<ServerInner>,
    device: DeviceRow,
    channel: Arc<Channel>,
    events: Sender<Event>,
    received: Receiver<Event>,
    tuning: Tuning,
    sent_seq: u64,
    syncing: bool,
    deflate_upto: u64,
    asked: bool,
    uploading: bool,
    incoming: Option<Incoming>,
}

impl Worker<'_> {
    fn run(&mut self) -> Result<()> {
        let deadline = Instant::now() + self.tuning.handshake_timeout;
        let (cursor, purpose, deflate, resume) = loop {
            match self.next(Some(deadline)) {
                Some(Event::Message(Message::Hello {
                    protocol_version,
                    schema_version,
                    cursor,
                    purpose,
                    deflate,
                    resume,
                    ..
                })) => {
                    if protocol_version > PROTOCOL_VERSION || schema_version > SCHEMA_VERSION {
                        self.fail(
                            "unsupported_version",
                            format!("This computer speaks protocol {PROTOCOL_VERSION} and schema {SCHEMA_VERSION}."),
                        );
                        return Ok(());
                    }
                    break (cursor, purpose, deflate, resume);
                }
                Some(
                    Event::Message(Message::Ping | Message::Unknown)
                    | Event::Changed
                    | Event::AskFinished,
                ) => {}
                Some(Event::Message(_)) => {
                    self.fail(
                        "unexpected_message",
                        "The first message must be hello.".into(),
                    );
                    return Ok(());
                }
                Some(Event::Invalid(message)) => {
                    self.fail("bad_message", message);
                    return Ok(());
                }
                Some(Event::Revoke) => {
                    self.revoke();
                    return Ok(());
                }
                Some(Event::Closed) | None => return Ok(()),
            }
        };
        let manifest = {
            let store = self.inner.store.lock();
            if purpose == "sync" {
                let first_sync = store.first_sync_snapshot(&self.device, cursor)?;
                if deflate && cursor == 0 {
                    self.deflate_upto = first_sync;
                }
            }
            store.manifest()?
        };
        self.channel.send(&Message::Welcome {
            mac_name: self.inner.mac_name.clone(),
            server_time: now_iso(),
            manifest,
        })?;
        match purpose.as_str() {
            "sync" => {
                self.syncing = true;
                self.catch_up(cursor, resume.as_deref())?;
            }
            "ask" => {}
            "upload" => self.uploading = true,
            other => {
                self.fail(
                    "unsupported_purpose",
                    format!("Unknown session purpose \"{other}\"."),
                );
                return Ok(());
            }
        }
        loop {
            match self.next(None) {
                Some(Event::Message(message)) => match message {
                    Message::Op { op } if self.syncing => self.apply(op)?,
                    Message::Ask { request } if !self.syncing && !self.asked => self.ask(request),
                    Message::UploadBegin {
                        upload_id,
                        byte_count,
                        sha256,
                        recording,
                    } if self.uploading => {
                        self.upload_begin(&upload_id, byte_count, &sha256, recording)?;
                    }
                    Message::UploadChunk {
                        upload_id,
                        offset,
                        data,
                    } if self.uploading => self.upload_chunk(&upload_id, offset, &data)?,
                    Message::UploadFinish { upload_id } if self.uploading => {
                        self.upload_finish(&upload_id)?;
                    }
                    Message::Bye => return Ok(()),
                    _ => {}
                },
                Some(Event::Changed) => {
                    if self.syncing {
                        self.flush()?;
                    }
                }
                Some(Event::AskFinished) => {
                    self.linger();
                    return Ok(());
                }
                Some(Event::Invalid(message)) => {
                    self.fail("bad_message", message);
                    return Ok(());
                }
                Some(Event::Revoke) => {
                    self.revoke();
                    return Ok(());
                }
                Some(Event::Closed) | None => return Ok(()),
            }
        }
    }

    fn next(&self, deadline: Option<Instant>) -> Option<Event> {
        loop {
            let mut wait = self
                .tuning
                .ping_interval
                .saturating_sub(self.channel.since_last_sent());
            if let Some(deadline) = deadline {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return None;
                }
                wait = wait.min(left);
            }
            match self
                .received
                .recv_timeout(wait.max(Duration::from_millis(1)))
            {
                Ok(event) => return Some(event),
                Err(RecvTimeoutError::Timeout) => {
                    if self.channel.since_last_sent() >= self.tuning.ping_interval
                        && self.channel.send(&Message::Ping).is_err()
                    {
                        return Some(Event::Closed);
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    fn catch_up(&mut self, cursor: u64, token: Option<&str>) -> Result<()> {
        let catch_up = self.inner.store.lock().catch_up(cursor, token)?;
        let resume = token
            .is_some()
            .then_some((&catch_up.resume, catch_up.skipped.as_slice()));
        self.send_records(&catch_up.keys, catch_up.snapshot, resume)?;
        self.sent_seq = catch_up.snapshot;
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        let (latest, keys) = {
            let store = self.inner.store.lock();
            let latest = store.current_seq()?;
            if latest <= self.sent_seq {
                return Ok(());
            }
            (latest, store.changed_keys(self.sent_seq, latest)?)
        };
        self.send_records(&keys, latest, None)?;
        self.sent_seq = latest;
        Ok(())
    }

    fn resume_token(&self, resume: &Resume, snapshot: u64, upto: &Position) -> Option<String> {
        let mark = self.inner.store.lock().mark_snapshot(snapshot);
        let mark = mark
            .inspect_err(|e| log::warn!("companion session: no resume marker saved: {e}"))
            .ok()?;
        resume
            .advanced(Step {
                snapshot,
                mark,
                upto: upto.clone(),
            })
            .token()
    }

    fn send_records(
        &self,
        keys: &[ChangedKey],
        last_seq: u64,
        resume: Option<(&Resume, &[ChangedKey])>,
    ) -> Result<()> {
        let mut held: Vec<(String, String, u64)> = resume
            .iter()
            .flat_map(|(_, skipped)| skipped.iter())
            .map(|skipped| {
                let ChangedKey {
                    kind,
                    key,
                    position,
                } = skipped;
                (kind.clone(), key.clone(), position.seq)
            })
            .collect();
        let confirm = !held.is_empty();
        let mut batch: Vec<String> = Vec::new();
        let mut batched_upto: Option<&Position> = None;
        let mut size = 0;
        let mut newest = 0;
        for chunk in keys.chunks(64) {
            let envelopes = self.inner.store.lock().envelopes(chunk)?;
            for (position, envelope) in envelopes {
                let json = serde_json::to_string(&envelope)
                    .map_err(|e| SyncError::protocol(e.to_string()))?;
                if !batch.is_empty() && size + json.len() > self.tuning.batch_bytes {
                    let token = resume
                        .zip(batched_upto)
                        .and_then(|((resume, _), upto)| self.resume_token(resume, last_seq, upto));
                    self.send_batch(&batch, last_seq, false, token.as_deref(), newest)?;
                    batch.clear();
                    size = 0;
                    newest = 0;
                }
                if confirm {
                    held.push((envelope.kind, envelope.key, envelope.seq));
                }
                size += json.len() + 1;
                newest = envelope.seq.max(newest);
                batch.push(json);
                batched_upto = Some(position);
            }
        }
        let digest = confirm.then(|| holdings_digest(held));
        self.send_batch(&batch, last_seq, true, digest.as_deref(), newest)
    }

    fn send_batch(
        &self,
        items: &[String],
        last_seq: u64,
        done: bool,
        resume: Option<&str>,
        newest: u64,
    ) -> Result<()> {
        let resume = resume.map_or_else(String::new, |token| {
            format!(r#","resume":{}"#, Value::from(token))
        });
        let json = format!(
            r#"{{"type":"records","items":[{}],"lastSeq":{last_seq},"done":{done}{resume}}}"#,
            items.join(",")
        );
        if self.deflate_upto > 0 && newest <= self.deflate_upto {
            self.channel.send_bulk_json(json.as_bytes())
        } else {
            self.channel.send_json(json.as_bytes())
        }
    }

    fn apply(&mut self, op: Value) -> Result<()> {
        let Some(op_id) = op.get("opId").and_then(Value::as_str).map(str::to_owned) else {
            log::info!("companion session: ignored an op without opId");
            return Ok(());
        };
        let supported = match op["type"].as_str() {
            Some("action.setStatus") => {
                let key = op["meetingId"].as_str().unwrap_or_default();
                !key.is_empty()
                    && self
                        .inner
                        .store
                        .lock()
                        .envelope(crate::records::MEETING, key)?
                        .is_some_and(|record| !record.deleted)
            }
            Some("meeting.rename") => {
                let key = op["meetingId"].as_str().unwrap_or_default();
                !key.is_empty()
                    && self
                        .inner
                        .store
                        .lock()
                        .envelope(crate::records::MEETING, key)?
                        .is_some_and(|record| {
                            !record.deleted && record.body["mergedInto"].is_null()
                        })
            }
            _ => false,
        };
        let outcome = if supported {
            self.inner.delegate.apply_op(op.to_string())
        } else {
            OpOutcome {
                status: "rejected".into(),
                message: Some("This computer does not know this kind of change.".into()),
            }
        };
        if outcome.status == "deferred" {
            return Err(SyncError::io(
                "The computer is busy. Retry on the next sync.",
            ));
        }
        self.flush()?;
        let status = match outcome.status.as_str() {
            "applied" | "unmatched" | "rejected" => outcome.status,
            _ => "rejected".into(),
        };
        self.channel.send(&Message::OpResult {
            op_id,
            status,
            message: outcome.message,
        })
    }

    fn ask(&mut self, request: Value) {
        self.asked = true;
        let request_id = request
            .get("requestId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if request_id.is_empty() {
            let _ = self.channel.send(&Message::AskFailed {
                request_id,
                message: "The question had no requestId.".into(),
            });
            let _ = self.events.send(Event::AskFinished);
            return;
        }
        if !self.inner.delegate.accepts_questions() {
            let _ = self.channel.send(&Message::AskFailed {
                request_id,
                message: "Answering questions from your devices is turned off on this computer."
                    .into(),
            });
            let _ = self.events.send(Event::AskFinished);
            return;
        }
        let answers = &self.inner.answers;
        let Some((answer, new)) = answers.begin(
            &self.device.device_id,
            &request_id,
            self.tuning.answer_retention,
        ) else {
            let _ = self.channel.send(&Message::AskFailed {
                request_id,
                message: "Too many questions are already running. Wait a moment and try again."
                    .into(),
            });
            let _ = self.events.send(Event::AskFinished);
            return;
        };
        if !answer.attach(&self.channel, &self.events) {
            return;
        }
        if new {
            let sink = AskSink::new(answer, Arc::clone(answers));
            self.inner.delegate.ask(request.to_string(), Arc::new(sink));
        }
    }

    fn upload_begin(
        &mut self,
        upload_id: &str,
        byte_count: u64,
        sha256: &str,
        recording: Value,
    ) -> Result<()> {
        self.incoming = None;
        let begun = uploads::begin(
            self.inner,
            &self.device.device_id,
            upload_id,
            byte_count,
            sha256,
            recording,
        );
        match begun {
            Begin::Done(outcome) => self.send_upload_done(upload_id, outcome),
            Begin::Ready(incoming) => {
                let ready = Message::UploadReady {
                    upload_id: incoming.id().to_owned(),
                    offset: incoming.offset(),
                };
                self.incoming = Some(incoming);
                self.channel.send(&ready)
            }
        }
    }

    fn upload_chunk(&mut self, upload_id: &str, offset: u64, data: &str) -> Result<()> {
        let Some(incoming) = self.incoming.as_mut().filter(|i| i.matches(upload_id)) else {
            return self.send_upload_done(upload_id, UploadOutcome::deferred(uploads::NOT_BEGUN));
        };
        match incoming.append(offset, data) {
            Append::Written(offset) => self.channel.send(&Message::UploadAck {
                upload_id: upload_id.to_owned(),
                offset,
            }),
            Append::Elsewhere(offset) => self.channel.send(&Message::UploadReady {
                upload_id: upload_id.to_owned(),
                offset,
            }),
            Append::Failed(outcome) => {
                self.incoming = None;
                self.send_upload_done(upload_id, outcome)
            }
        }
    }

    fn upload_finish(&mut self, upload_id: &str) -> Result<()> {
        let Some(incoming) = self.incoming.take().filter(|i| i.matches(upload_id)) else {
            return self.send_upload_done(upload_id, UploadOutcome::deferred(uploads::NOT_BEGUN));
        };
        if !incoming.is_whole() {
            let ready = Message::UploadReady {
                upload_id: upload_id.to_owned(),
                offset: incoming.offset(),
            };
            self.incoming = Some(incoming);
            return self.channel.send(&ready);
        }
        let (answer, answered) = mpsc::channel();
        let inner = Arc::clone(self.inner);
        let device = self.device.clone();
        let spawned = std::thread::Builder::new()
            .name("lokalbot-sync-recording".into())
            .spawn(move || {
                let _ = answer.send(uploads::complete(&inner, incoming, &device));
            });
        if spawned.is_err() {
            return self.send_upload_done(
                upload_id,
                UploadOutcome::deferred("This computer is busy. It will try again."),
            );
        }
        loop {
            match answered.recv_timeout(self.tuning.tick()) {
                Ok(outcome) => return self.send_upload_done(upload_id, outcome),
                Err(RecvTimeoutError::Disconnected) => {
                    return self.send_upload_done(
                        upload_id,
                        UploadOutcome::deferred("This computer couldn't finish the recording."),
                    );
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.channel.is_closed() {
                        return Ok(());
                    }
                    if self.channel.since_last_sent() >= self.tuning.ping_interval {
                        self.channel.send(&Message::Ping)?;
                    }
                }
            }
        }
    }

    fn send_upload_done(&self, upload_id: &str, outcome: UploadOutcome) -> Result<()> {
        self.channel.send(&Message::UploadDone {
            upload_id: upload_id.to_owned(),
            status: outcome.status,
            meeting_id: outcome.meeting_id,
            message: outcome.message,
        })
    }

    fn fail(&self, code: &str, message: String) {
        let _ = self.channel.send(&Message::Error {
            code: code.into(),
            message,
        });
        self.linger();
    }

    fn revoke(&self) {
        let _ = self.channel.send(&Message::Revoked);
        self.linger();
    }

    fn linger(&self) {
        let deadline = Instant::now() + LINGER;
        while let Some(event) = self.next(Some(deadline)) {
            if matches!(event, Event::Closed | Event::Message(Message::Bye)) {
                break;
            }
        }
    }
}
