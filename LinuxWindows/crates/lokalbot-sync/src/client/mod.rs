mod queries;
mod recordings;
mod sample;
mod search;
mod store;

use std::collections::HashSet;
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Mutex, MutexGuard};
use serde_json::{Value, json};

use crate::cancel::{self, CancelToken};
use crate::error::{Result, SyncError};
use crate::keys::{self, KEY_LEN};
use crate::messages::{Envelope, Message};
use crate::net;
use crate::pairing::Payload;
use crate::records::{MEETING, local_today, now_iso, str_field, unix_now};
use crate::wire::{
    Channel, Inbox, PREFACE_PAIRING, PREFACE_SESSION, PROTOCOL_VERSION, RawConn, SCHEMA_VERSION,
    Tuning, pairing_handshake, remote_static, session_handshake,
};

pub use self::queries::ActionFilter;
pub use self::recordings::{RecordingInfo, UploadListener, UploadReport};
pub use self::search::SearchHit;
#[cfg(test)]
pub(crate) use self::search::cjk as search_cjk;
use self::store::{ClientStore, Pairing, Progress};

const EXPIRY_GRACE_SECS: i64 = 120;

#[derive(Clone, Debug, uniffi::Record)]
pub struct ClientConfig {
    pub db_path: String,
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub static_private_key: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PairedMac {
    pub mac_name: String,
    pub mac_key_b64: String,
    pub addresses: Vec<String>,
    pub port: u16,
    pub paired_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SyncReport {
    pub received: u32,
    pub deleted: u32,
    pub ops_applied: u32,
    pub cursor: u64,
    pub address: String,
    pub finished_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SyncStatus {
    pub paired: bool,
    pub last_sync_at: Option<String>,
    pub last_address: Option<String>,
    pub cursor: u64,
    pub pending_ops: u32,
    pub mac_name: Option<String>,
}

#[uniffi::export(callback_interface)]
pub trait AskListener: Send + Sync {
    fn on_delta(&self, text: String);
}

#[derive(uniffi::Object)]
pub struct SyncClient {
    device_id: String,
    device_name: String,
    platform: String,
    private_key: [u8; KEY_LEN],
    store: Mutex<ClientStore>,
    sync_lock: Mutex<()>,
    upload_lock: Mutex<()>,
    recordings_dir: PathBuf,
    tuning: Mutex<Tuning>,
}

enum PairAttempt {
    NoHandshake,
    WrongMac,
    Done(Result<String>),
}

#[uniffi::export]
impl SyncClient {
    #[uniffi::constructor]
    pub fn new(config: ClientConfig) -> Result<Arc<Self>> {
        let private_key = keys::key_array(&config.static_private_key, "static private key")?;
        if config.device_id.trim().is_empty() {
            return Err(SyncError::invalid("The device id cannot be empty."));
        }
        if !matches!(config.platform.as_str(), "ios" | "ipados" | "android") {
            return Err(SyncError::invalid(
                "The platform must be ios, ipados or android.",
            ));
        }
        let db_path = PathBuf::from(&config.db_path);
        let store = ClientStore::open(&db_path)?;
        let recordings_dir = db_path.with_file_name(recordings::DIRECTORY);
        Ok(Arc::new(Self {
            device_id: config.device_id,
            device_name: config.device_name,
            platform: config.platform,
            private_key,
            store: Mutex::new(store),
            sync_lock: Mutex::new(()),
            upload_lock: Mutex::new(()),
            recordings_dir,
            tuning: Mutex::new(Tuning::default()),
        }))
    }

    pub fn pair(&self, payload: String) -> Result<PairedMac> {
        let _sync = self.sync_lock.lock();
        let payload = Payload::parse(&payload)?;
        if payload.expires_at + EXPIRY_GRACE_SECS < unix_now() {
            return Err(SyncError::PairingExpired(
                "This code has expired. Show a new one on your computer.".into(),
            ));
        }
        let tuning = self.tuning();
        let mut reached_wrong_mac = false;
        let mut reached_mac = false;
        for (socket, stream) in connections(&payload.addresses, payload.port, &tuning, None) {
            match self.pair_over(stream, &payload, &tuning) {
                PairAttempt::NoHandshake => reached_mac = true,
                PairAttempt::WrongMac => reached_wrong_mac = true,
                PairAttempt::Done(result) => {
                    let mac_name = result?;
                    return self.save_pairing(&payload, mac_name, socket);
                }
            }
        }
        Err(if reached_wrong_mac {
            SyncError::crypto("The computer that answered is not the one in this code.")
        } else if reached_mac {
            SyncError::PairingExpired(
                "Your computer did not accept this code. It may have expired or been used; show a new one.".into(),
            )
        } else {
            SyncError::Unreachable(
                "Couldn't reach your computer. Check that both are on the same network or Tailscale."
                    .into(),
            )
        })
    }

    pub fn paired_mac(&self) -> Result<Option<PairedMac>> {
        Ok(self.store.lock().pairing()?.map(|pairing| PairedMac {
            mac_name: pairing.mac_name,
            mac_key_b64: pairing.mac_key,
            addresses: pairing.addresses,
            port: pairing.port,
            paired_at: pairing.paired_at,
        }))
    }

    pub fn sync(&self, extra_addresses: Vec<String>) -> Result<SyncReport> {
        self.sync_with(&extra_addresses, None)
    }

    pub fn sync_cancellable(
        &self,
        extra_addresses: Vec<String>,
        cancel: Arc<CancelToken>,
    ) -> Result<SyncReport> {
        self.sync_with(&extra_addresses, Some(&*cancel))
    }

    pub fn unpair(&self) -> Result<()> {
        let _sync = self.sync_lock.lock();
        let paired = self.store.lock().pairing()?.is_some();
        if paired {
            self.store.lock().wipe()?;
            recordings::delete_all_files(&self.recordings_dir);
            Ok(())
        } else {
            self.store.lock().wipe_library()
        }
    }

    pub fn status(&self) -> Result<SyncStatus> {
        let store = self.store.lock();
        let pairing = store.pairing()?;
        let (last_sync_at, last_address) = store.last_sync()?;
        Ok(SyncStatus {
            paired: pairing.is_some(),
            last_sync_at,
            last_address,
            cursor: store.cursor()?,
            pending_ops: store.pending_op_count()?,
            mac_name: pairing.map(|p| p.mac_name),
        })
    }

    pub fn rename_meeting(&self, meeting_id: String, title: String) -> Result<()> {
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        if title.is_empty() || title.chars().any(char::is_control) {
            return Err(SyncError::invalid("Enter a meeting title."));
        }
        let mut store = self.store.lock();
        let meeting = store
            .body(MEETING, &meeting_id)?
            .filter(|body| body["mergedInto"].is_null())
            .ok_or_else(|| SyncError::invalid("There is no such meeting."))?;
        if meeting["title"] == title {
            return Ok(());
        }
        let paired = store.pairing()?.is_some();
        if !paired && !store.is_sample()? {
            return Err(SyncError::not_paired());
        }
        store.rename_meeting(&meeting_id, meeting, title, paired)
    }

    pub fn set_action_status(
        &self,
        meeting_id: String,
        action_id: String,
        status: String,
    ) -> Result<()> {
        if !matches!(status.as_str(), "open" | "done" | "deferred") {
            return Err(SyncError::invalid(
                "The status must be open, done or deferred.",
            ));
        }
        let mut store = self.store.lock();
        let mut meeting = store
            .body(MEETING, &meeting_id)?
            .filter(|body| body["mergedInto"].is_null())
            .ok_or_else(|| SyncError::invalid("There is no such meeting."))?;
        let action = meeting
            .get_mut("actions")
            .and_then(Value::as_array_mut)
            .and_then(|actions| {
                actions
                    .iter_mut()
                    .find(|a| str_field(a, "id") == Some(action_id.as_str()))
            })
            .ok_or_else(|| SyncError::invalid("There is no such action item."))?;
        if store.is_sample()? && store.pairing()?.is_none() {
            action["status"] = Value::String(status);
            return store.replace_body(MEETING, &meeting_id, &meeting);
        }
        if store.pairing()?.is_none() {
            return Err(SyncError::not_paired());
        }
        let op = json!({
            "type": "action.setStatus",
            "opId": uuid::Uuid::new_v4().to_string(),
            "meetingId": meeting_id,
            "actionId": action_id,
            "actionText": str_field(action, "text").unwrap_or_default(),
            "status": status,
            "at": now_iso(),
        });
        store.queue_op(&meeting_id, &action_id, &status, &op, &now_iso())
    }

    pub fn ask(
        &self,
        request_json: String,
        extra_addresses: Vec<String>,
        listener: Box<dyn AskListener>,
    ) -> Result<String> {
        self.ask_with(&request_json, &extra_addresses, &*listener, None)
    }

    pub fn ask_cancellable(
        &self,
        request_json: String,
        extra_addresses: Vec<String>,
        listener: Box<dyn AskListener>,
        cancel: Arc<CancelToken>,
    ) -> Result<String> {
        self.ask_with(&request_json, &extra_addresses, &*listener, Some(&*cancel))
    }

    pub fn queue_question(&self, request_json: String) -> Result<()> {
        let (request_id, request) = parse_request(&request_json)?;
        self.store
            .lock()
            .queue_question(&request_id, &request, &now_iso())
    }

    pub fn queued_questions(&self) -> Result<Vec<String>> {
        self.store.lock().queued_questions()
    }

    pub fn ask_history(&self, limit: u32) -> Result<Vec<String>> {
        self.store.lock().ask_history(limit)
    }

    pub fn ask_exchanges(&self, request_ids: Vec<String>) -> Result<Vec<String>> {
        self.store.lock().ask_exchanges(&request_ids)
    }

    pub fn manifest(&self) -> Result<Option<String>> {
        self.store.lock().manifest()
    }

    pub fn meetings(
        &self,
        from_day: Option<String>,
        to_day: Option<String>,
        limit: u32,
    ) -> Result<Vec<String>> {
        self.store
            .lock()
            .meetings(from_day.as_deref(), to_day.as_deref(), limit)
    }

    pub fn meeting(&self, id: String) -> Result<Option<String>> {
        self.store.lock().meeting(&id)
    }

    pub fn transcript(&self, meeting_id: String) -> Result<Option<String>> {
        self.store.lock().transcript(&meeting_id)
    }

    pub fn days(&self, limit: u32) -> Result<Vec<String>> {
        self.store.lock().days(limit)
    }

    pub fn day(&self, date: String) -> Result<Option<String>> {
        self.store.lock().day(&date)
    }

    pub fn actions(&self, filter: ActionFilter) -> Result<Vec<String>> {
        self.store.lock().actions(&filter, &local_today())
    }

    pub fn people(&self) -> Result<Vec<String>> {
        self.store.lock().people()
    }

    pub fn person(&self, id: String) -> Result<Option<String>> {
        self.store.lock().person(&id)
    }

    pub fn projects(&self) -> Result<Vec<String>> {
        self.store.lock().projects()
    }

    pub fn project(&self, id: String) -> Result<Option<String>> {
        self.store.lock().project(&id)
    }

    pub fn search(&self, query: String, limit: u32) -> Result<Vec<SearchHit>> {
        let limit = if limit == 0 {
            50
        } else {
            (limit as usize).min(500)
        };
        search::search(&self.store.lock().db, &query, limit)
    }

    pub fn import_records(&self, envelopes_json: String) -> Result<u32> {
        let envelopes: Vec<Envelope> = serde_json::from_str(&envelopes_json)
            .map_err(|e| SyncError::invalid(format!("Not an array of record envelopes: {e}")))?;
        let mut store = self.store.lock();
        if store.pairing()?.is_some() {
            return Err(SyncError::invalid(
                "This device is paired with a computer; unpair it first.",
            ));
        }
        let applied = store.apply(&envelopes, Progress::Unchanged)?;
        store.set_sample()?;
        Ok(applied.received + applied.deleted)
    }

    pub fn is_sample(&self) -> Result<bool> {
        self.store.lock().is_sample()
    }
}

impl SyncReport {
    fn to(address: &str) -> Self {
        Self {
            received: 0,
            deleted: 0,
            ops_applied: 0,
            cursor: 0,
            address: address.to_owned(),
            finished_at: String::new(),
        }
    }
}

#[cfg(test)]
impl SyncClient {
    pub(crate) fn set_tuning(&self, tuning: Tuning) {
        *self.tuning.lock() = tuning;
    }

    pub(crate) fn pair_with_key(&self, mac_key: &[u8; KEY_LEN], port: u16) -> Result<()> {
        self.store.lock().set_pairing(&Pairing {
            mac_name: "Old Mac".into(),
            mac_key: keys::b64url(mac_key),
            addresses: vec!["127.0.0.1".into()],
            port,
            paired_at: now_iso(),
        })
    }

    pub(crate) fn actions_on(&self, filter: &ActionFilter, today: &str) -> Result<Vec<String>> {
        self.store.lock().actions(filter, today)
    }

    pub(crate) fn open_live(&self) -> Result<(Arc<Channel>, Inbox)> {
        let tuning = self.tuning();
        let pairing = self
            .store
            .lock()
            .pairing()?
            .ok_or_else(SyncError::not_paired)?;
        let (channel, mut inbox, address) = self.connect(&pairing, &[], &tuning, None)?;
        let mut report = SyncReport::to(&address);
        let result = self.run_sync(&channel, &mut inbox, &tuning, None, &mut report);
        self.finish(result)?;
        Ok((channel, inbox))
    }

    pub(crate) fn connect_raw(&self) -> Result<(Arc<Channel>, Inbox)> {
        let tuning = self.tuning();
        let pairing = self
            .store
            .lock()
            .pairing()?
            .ok_or_else(SyncError::not_paired)?;
        let (channel, inbox, _) = self.connect(&pairing, &[], &tuning, None)?;
        Ok((channel, inbox))
    }

    pub(crate) fn open_session(&self, purpose: &str, cursor: u64) -> Result<(Arc<Channel>, Inbox)> {
        let (channel, mut inbox) = self.connect_raw()?;
        self.hello(&channel, &mut inbox, &self.tuning(), cursor, purpose, None)?;
        Ok((channel, inbox))
    }

    pub(crate) fn apply_batch(&self, items: &[Envelope], done_last_seq: Option<u64>) -> Result<()> {
        let progress = done_last_seq.map_or(Progress::Unchanged, |last_seq| Progress::CaughtUp {
            last_seq,
            expected: None,
        });
        self.store.lock().apply(items, progress)?;
        Ok(())
    }
}

impl SyncClient {
    fn tuning(&self) -> Tuning {
        self.tuning.lock().clone()
    }

    fn finish<T>(&self, result: Result<T>) -> Result<T> {
        if let Err(SyncError::Revoked(_)) = &result {
            self.store.lock().wipe_library()?;
        }
        result
    }

    fn pair_over(&self, stream: TcpStream, payload: &Payload, tuning: &Tuning) -> PairAttempt {
        let Ok(mut conn) = RawConn::new(stream, tuning) else {
            return PairAttempt::NoHandshake;
        };
        let mut preface = vec![PREFACE_PAIRING];
        preface.extend_from_slice(&payload.pairing_id);
        let handshake = (|| -> Result<_> {
            conn.send_packet(&preface)?;
            let mut handshake = pairing_handshake(true, &self.private_key, &payload.psk)?;
            conn.write_handshake(&mut handshake)?;
            conn.read_handshake(&mut handshake)?;
            Ok(handshake)
        })();
        let Ok(mut handshake) = handshake else {
            return PairAttempt::NoHandshake;
        };
        match remote_static(&handshake) {
            Ok(key) if key == payload.mac_key => {}
            _ => return PairAttempt::WrongMac,
        }
        let transport = (|| -> Result<_> {
            conn.write_handshake(&mut handshake)?;
            Ok(handshake.into_transport_mode()?)
        })();
        let Ok(transport) = transport else {
            return PairAttempt::NoHandshake;
        };
        let Ok((channel, mut inbox)) = conn.into_channel(transport) else {
            return PairAttempt::NoHandshake;
        };
        let result = self.request_pairing(&channel, &mut inbox, tuning);
        let _ = channel.send(&Message::Bye);
        channel.close();
        PairAttempt::Done(result)
    }

    fn request_pairing(
        &self,
        channel: &Channel,
        inbox: &mut Inbox,
        tuning: &Tuning,
    ) -> Result<String> {
        let not_accepted = || {
            SyncError::PairingExpired(
                "Your computer did not accept this code. It may have expired or been used; show a new one.".into(),
            )
        };
        channel
            .send(&Message::PairRequest {
                device_id: self.device_id.clone(),
                device_name: self.device_name.clone(),
                platform: self.platform.clone(),
            })
            .map_err(|_| not_accepted())?;
        let deadline = Instant::now() + tuning.approval_timeout + tuning.handshake_timeout;
        loop {
            match inbox.recv(channel, tuning, Some(deadline)) {
                Ok(Message::PairResult {
                    approved: true,
                    mac_name,
                }) => return Ok(mac_name),
                Ok(Message::PairResult {
                    approved: false, ..
                }) => {
                    return Err(SyncError::PairingRejected(
                        "Pairing wasn't allowed on your computer.".into(),
                    ));
                }
                Ok(Message::Error { message, .. }) => return Err(SyncError::protocol(message)),
                Ok(_) => {}
                Err(_) => return Err(not_accepted()),
            }
        }
    }

    fn save_pairing(
        &self,
        payload: &Payload,
        mac_name: String,
        socket: SocketAddr,
    ) -> Result<PairedMac> {
        let pairing = Pairing {
            mac_name: if mac_name.is_empty() {
                payload.mac_name.clone()
            } else {
                mac_name
            },
            mac_key: keys::b64url(&payload.mac_key),
            addresses: payload.addresses.clone(),
            port: payload.port,
            paired_at: now_iso(),
        };
        let store = self.store.lock();
        store.wipe_library()?;
        store.set_pairing(&pairing)?;
        store.set_last_address(&socket.to_string())?;
        Ok(PairedMac {
            mac_name: pairing.mac_name,
            mac_key_b64: pairing.mac_key,
            addresses: pairing.addresses,
            port: pairing.port,
            paired_at: pairing.paired_at,
        })
    }

    fn lock_sync(&self, cancel: Option<&CancelToken>) -> Result<MutexGuard<'_, ()>> {
        if cancel.is_none() {
            return Ok(self.sync_lock.lock());
        }
        loop {
            cancel::check(cancel)?;
            if let Some(guard) = self.sync_lock.try_lock_for(Duration::from_millis(25)) {
                return Ok(guard);
            }
        }
    }

    fn sync_with(
        &self,
        extra_addresses: &[String],
        cancel: Option<&CancelToken>,
    ) -> Result<SyncReport> {
        let _sync = self.lock_sync(cancel)?;
        let tuning = self.tuning();
        let pairing = self
            .store
            .lock()
            .pairing()?
            .ok_or_else(SyncError::not_paired)?;
        let mut report = SyncReport::to("");
        for _ in 0..2 {
            let (channel, mut inbox, address) =
                self.connect(&pairing, extra_addresses, &tuning, cancel)?;
            let _guard = cancel::guard_channel(cancel, &channel)?;
            report.address = address;
            let result = self.run_sync(&channel, &mut inbox, &tuning, cancel, &mut report);
            if result.is_ok() {
                let _ = channel.send(&Message::Bye);
            }
            channel.close();
            if cancel::settle(cancel, self.finish(result))? {
                return Ok(report);
            }
            log::warn!("companion sync: the resumed library was incomplete; sending it again");
        }
        Err(SyncError::io(
            "The library on this device didn't match your computer's. Sync again.",
        ))
    }

    fn ask_with(
        &self,
        request_json: &str,
        extra_addresses: &[String],
        listener: &dyn AskListener,
        cancel: Option<&CancelToken>,
    ) -> Result<String> {
        let (request_id, request) = parse_request(request_json)?;
        let pairing = {
            let store = self.store.lock();
            match store.pairing()? {
                Some(pairing) => pairing,
                None if store.is_sample()? => {
                    let now = now_iso();
                    let result = sample::answer(&store, &request_id, &request, &now)?;
                    store.save_answer(&request_id, &request, &result, &now)?;
                    drop(store);
                    if let Some(answer) = str_field(&result, "answer") {
                        listener.on_delta(answer.to_owned());
                    }
                    return Ok(result.to_string());
                }
                None => return Err(SyncError::not_paired()),
            }
        };
        let tuning = self.tuning();
        let (channel, mut inbox, _) = self.connect(&pairing, extra_addresses, &tuning, cancel)?;
        let _guard = cancel::guard_channel(cancel, &channel)?;
        let result = run_ask(
            &channel,
            &mut inbox,
            &tuning,
            &self.device_id,
            &request_id,
            &request,
            listener,
            cancel,
        );
        channel.close();
        let result = cancel::settle(cancel, result);
        if let Err(SyncError::Interrupted(_)) = &result {
            self.store
                .lock()
                .queue_question(&request_id, &request, &now_iso())?;
        }
        let result = self.finish(result)?;
        self.store
            .lock()
            .save_answer(&request_id, &request, &result, &now_iso())?;
        Ok(result.to_string())
    }

    fn connect(
        &self,
        pairing: &Pairing,
        extra: &[String],
        tuning: &Tuning,
        cancel: Option<&CancelToken>,
    ) -> Result<(Arc<Channel>, Inbox, String)> {
        cancel::check(cancel)?;
        let mac_key = pairing.mac_key()?;
        let (_, last_address) = self.store.lock().last_sync()?;
        let mut addresses: Vec<String> = extra.to_vec();
        addresses.extend(last_address);
        addresses.extend(pairing.addresses.iter().cloned());
        for (socket, stream) in connections(&addresses, pairing.port, tuning, cancel) {
            if let Ok((channel, inbox)) = self.session_over(stream, &mac_key, tuning, cancel) {
                return Ok((channel, inbox, socket.to_string()));
            }
        }
        cancel::check(cancel)?;
        Err(SyncError::Unreachable(
            "Couldn't reach your computer. It may be asleep, or not on this network or Tailscale."
                .into(),
        ))
    }

    fn session_over(
        &self,
        stream: TcpStream,
        mac_key: &[u8; KEY_LEN],
        tuning: &Tuning,
        cancel: Option<&CancelToken>,
    ) -> Result<(Arc<Channel>, Inbox)> {
        let _guard = cancel::guard_stream(cancel, &stream)?;
        let mut conn = RawConn::new_cancellable(stream, tuning, cancel)?;
        conn.send_packet(&[PREFACE_SESSION])?;
        let mut handshake = session_handshake(&self.private_key, Some(mac_key))?;
        conn.write_handshake(&mut handshake)?;
        conn.read_handshake_cancellable(&mut handshake, cancel)?;
        conn.into_channel(handshake.into_transport_mode()?)
    }

    fn hello(
        &self,
        channel: &Channel,
        inbox: &mut Inbox,
        tuning: &Tuning,
        cursor: u64,
        purpose: &str,
        cancel: Option<&CancelToken>,
    ) -> Result<String> {
        let deflate = purpose == "sync" && cursor == 0;
        if deflate {
            inbox.accept_deflate();
        }
        let resume = match purpose {
            "sync" => Some(self.store.lock().resume()?.unwrap_or_default()),
            _ => None,
        };
        channel.send(&Message::Hello {
            protocol_version: PROTOCOL_VERSION,
            schema_version: crate::wire::SCHEMA_VERSION,
            device_id: self.device_id.clone(),
            cursor,
            purpose: purpose.into(),
            deflate,
            resume,
        })?;
        let deadline = Instant::now() + tuning.handshake_timeout;
        loop {
            match inbox.recv_cancellable(channel, tuning, Some(deadline), cancel)? {
                Message::Welcome { mac_name, .. } => return Ok(mac_name),
                Message::Revoked => return Err(SyncError::revoked()),
                Message::Error { code, message } => {
                    return Err(SyncError::protocol(format!("{code}: {message}")));
                }
                _ => {}
            }
        }
    }

    fn run_sync(
        &self,
        channel: &Channel,
        inbox: &mut Inbox,
        tuning: &Tuning,
        cancel: Option<&CancelToken>,
        report: &mut SyncReport,
    ) -> Result<bool> {
        let cursor = self.store.lock().cursor()?;
        let mac_name = self.hello(channel, inbox, tuning, cursor, "sync", cancel)?;
        self.update_mac_name(&mac_name)?;
        let ops = self.store.lock().take_ops_for_sending()?;
        let mut waiting: HashSet<String> = HashSet::new();
        for op in ops {
            channel.send(&Message::Op { op: op.body })?;
            waiting.insert(op.op_id);
        }
        let mut caught_up = false;
        while !caught_up || !waiting.is_empty() {
            match inbox.recv_cancellable(channel, tuning, None, cancel)? {
                Message::Records {
                    items,
                    last_seq,
                    done,
                    resume,
                } => {
                    let progress = match resume {
                        expected if done => Progress::CaughtUp { last_seq, expected },
                        Some(token) => Progress::Resumable(token),
                        None => Progress::Unchanged,
                    };
                    let mut store = self.store.lock();
                    let applied = store.apply(&items, progress)?;
                    report.received += applied.received;
                    report.deleted += applied.deleted;
                    if applied.incomplete {
                        return Ok(false);
                    }
                    if done {
                        report.cursor = store.cursor()?;
                        caught_up = true;
                    }
                }
                Message::OpResult {
                    op_id,
                    status,
                    message,
                } => {
                    if status == "applied" {
                        report.ops_applied += 1;
                    }
                    self.store
                        .lock()
                        .finish_op(&op_id, &status, message.as_deref(), &now_iso())?;
                    waiting.remove(&op_id);
                }
                Message::Revoked => return Err(SyncError::revoked()),
                Message::Error { code, message } => {
                    return Err(SyncError::protocol(format!("{code}: {message}")));
                }
                _ => {}
            }
        }
        report.finished_at = now_iso();
        self.store
            .lock()
            .record_sync(&report.finished_at, &report.address)?;
        Ok(true)
    }

    fn update_mac_name(&self, mac_name: &str) -> Result<()> {
        let store = self.store.lock();
        if let Some(mut pairing) = store.pairing()?
            && !mac_name.is_empty()
            && pairing.mac_name != mac_name
        {
            pairing.mac_name = mac_name.to_owned();
            store.set_pairing(&pairing)?;
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn run_ask(
    channel: &Channel,
    inbox: &mut Inbox,
    tuning: &Tuning,
    device_id: &str,
    request_id: &str,
    request: &Value,
    listener: &dyn AskListener,
    cancel: Option<&CancelToken>,
) -> Result<Value> {
    channel.send(&Message::Hello {
        protocol_version: PROTOCOL_VERSION,
        schema_version: SCHEMA_VERSION,
        device_id: device_id.to_owned(),
        cursor: 0,
        purpose: "ask".into(),
        deflate: false,
        resume: None,
    })?;
    let mut asked = false;
    let mut deadline = Instant::now() + tuning.handshake_timeout;
    loop {
        let message = inbox
            .recv_cancellable(channel, tuning, Some(deadline), cancel)
            .map_err(|e| match e {
                SyncError::Io(_) if asked => SyncError::Interrupted(
                    "The connection to your computer dropped while it was answering. \
                     It keeps working, and the answer arrives when this device reconnects."
                        .into(),
                ),
                other => other,
            })?;
        match message {
            Message::Welcome { .. } if !asked => {
                channel.send(&Message::Ask {
                    request: request.clone(),
                })?;
                asked = true;
                deadline = Instant::now() + tuning.ask_timeout;
            }
            Message::AskDelta {
                request_id: id,
                text,
            } if id == request_id => {
                cancel::check(cancel)?;
                listener.on_delta(text);
                deadline = Instant::now() + tuning.ask_timeout;
            }
            Message::AskDone {
                request_id: id,
                result,
            } if id == request_id => {
                let _ = channel.send(&Message::Bye);
                return Ok(result);
            }
            Message::AskFailed {
                request_id: id,
                message,
            } if id == request_id => {
                let _ = channel.send(&Message::Bye);
                return Err(SyncError::protocol(message));
            }
            Message::Revoked => return Err(SyncError::revoked()),
            Message::Error { code, message } => {
                return Err(SyncError::protocol(format!("{code}: {message}")));
            }
            _ => {}
        }
    }
}

fn parse_request(request_json: &str) -> Result<(String, Value)> {
    let request: Value = serde_json::from_str(request_json)
        .map_err(|e| SyncError::invalid(format!("The question is not JSON: {e}")))?;
    let request_id = str_field(&request, "requestId")
        .filter(|id| !id.is_empty())
        .ok_or_else(|| SyncError::invalid("The question needs a requestId."))?
        .to_owned();
    if str_field(&request, "question").is_none_or(|q| q.trim().is_empty()) {
        return Err(SyncError::invalid("The question is empty."));
    }
    Ok((request_id, request))
}

fn connections<'a>(
    addresses: &'a [String],
    port: u16,
    tuning: &'a Tuning,
    cancel: Option<&'a CancelToken>,
) -> impl Iterator<Item = (SocketAddr, TcpStream)> + 'a {
    let mut seen: HashSet<SocketAddr> = HashSet::new();
    addresses
        .iter()
        .take_while(move |_| !cancel::cancelled(cancel))
        .flat_map(move |address| net::resolve(address, port))
        .filter(move |socket| net::is_allowed_peer(socket.ip()) && seen.insert(*socket))
        .filter_map(move |socket| {
            if cancel::cancelled(cancel) {
                return None;
            }
            net::connect(socket, tuning.connect_timeout)
                .ok()
                .map(|stream| (socket, stream))
        })
}
