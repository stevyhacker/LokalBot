mod answers;
pub(crate) mod resume;
mod session;
pub(crate) mod store;
mod uploads;

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::Value;

use crate::error::{Result, SyncError};
use crate::keys::{self, KEY_LEN};
use crate::pairing::Payload;
use crate::records::{KINDS, MANIFEST, MANIFEST_KEY, iso_from_unix, now_iso, unix_now};
use crate::wire::{Channel, PAIRING_ID_LEN, Tuning};

use self::answers::{Answer, Answers};
use self::store::HostStore;

const MAX_CONNECTIONS: usize = 64;
const MAX_CONNECTIONS_PER_IP: usize = 4;
const MAX_ATTEMPTS_PER_IP_WINDOW: usize = 20;
const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(10);
const MAX_TRACKED_RATE_LIMIT_IPS: usize = 512;

#[derive(Clone, Debug, uniffi::Record)]
pub struct ServerConfig {
    pub db_path: String,
    pub mac_name: String,
    pub static_private_key: Vec<u8>,
    pub port: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PairingOffer {
    pub qr_payload: String,
    pub pairing_id: String,
    pub expires_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PairedDevice {
    pub device_id: String,
    pub name: String,
    pub platform: String,
    pub paired_at: String,
    pub last_seen_at: Option<String>,
    pub last_address: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct OpOutcome {
    pub status: String,
    pub message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct UploadOutcome {
    pub status: String,
    pub meeting_id: Option<String>,
    pub message: Option<String>,
}

#[uniffi::export(callback_interface)]
pub trait ServerDelegate: Send + Sync {
    fn approve_pairing(&self, device_name: String, platform: String) -> bool;
    fn apply_op(&self, op_json: String) -> OpOutcome;
    fn accepts_questions(&self) -> bool;
    fn ask(&self, request_json: String, sink: Arc<AskSink>);
    fn devices_changed(&self);
    fn accepts_recordings(&self) -> bool;
    fn receive_recording(&self, recording_json: String, file_path: String) -> UploadOutcome;
}

#[derive(uniffi::Object)]
pub struct AskSink {
    answer: Arc<Answer>,
    answers: Arc<Answers>,
    finished: AtomicBool,
}

#[uniffi::export]
impl AskSink {
    pub fn delta(&self, text: String) {
        if self.finished.load(Ordering::SeqCst) {
            return;
        }
        self.answer.delta(text);
    }

    pub fn done(&self, result_json: String) {
        if self.finished.swap(true, Ordering::SeqCst) {
            return;
        }
        match serde_json::from_str::<Value>(&result_json) {
            Ok(Value::Object(mut result)) => {
                let request_id = self.answer.request_id().to_owned();
                result.insert("requestId".into(), Value::String(request_id));
                self.answer.done(Value::Object(result));
            }
            _ => self.answer.failed(
                &self.answers,
                "The computer produced an unreadable answer.".into(),
            ),
        }
    }

    pub fn failed(&self, message: String) {
        if self.finished.swap(true, Ordering::SeqCst) {
            return;
        }
        self.answer.failed(&self.answers, message);
    }
}

impl AskSink {
    fn new(answer: Arc<Answer>, answers: Arc<Answers>) -> Self {
        Self {
            answer,
            answers,
            finished: AtomicBool::new(false),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Offer {
    pairing_id: [u8; PAIRING_ID_LEN],
    secret: [u8; KEY_LEN],
    expires_at: i64,
}

struct SessionHandle {
    device_id: String,
    events: Sender<session::Event>,
    channel: Arc<Channel>,
}

#[derive(Default)]
struct Listening {
    stop: Option<Arc<AtomicBool>>,
    threads: Vec<JoinHandle<()>>,
    port: u16,
}

pub(crate) struct ServerInner {
    mac_name: String,
    configured_port: u16,
    private_key: [u8; KEY_LEN],
    public_key: [u8; KEY_LEN],
    store: Mutex<HostStore>,
    delegate: Arc<dyn ServerDelegate>,
    tuning: Mutex<Tuning>,
    loopback_only: AtomicBool,
    listening: Mutex<Listening>,
    offer: Mutex<Option<Offer>>,
    sessions: Mutex<HashMap<u64, SessionHandle>>,
    next_session: AtomicU64,
    connections: AtomicUsize,
    connections_by_ip: Mutex<HashMap<IpAddr, usize>>,
    recent_attempts_by_ip: Mutex<HashMap<IpAddr, VecDeque<Instant>>>,
    answers: Arc<Answers>,
    uploads_dir: PathBuf,
    active_uploads: Mutex<HashSet<String>>,
}

#[derive(uniffi::Object)]
pub struct SyncServer {
    inner: Arc<ServerInner>,
}

#[uniffi::export]
impl SyncServer {
    #[uniffi::constructor]
    pub fn new(config: ServerConfig, delegate: Box<dyn ServerDelegate>) -> Result<Arc<Self>> {
        let private_key = keys::key_array(&config.static_private_key, "static private key")?;
        let public_key = keys::public_key(&private_key)?;
        let db_path = PathBuf::from(&config.db_path);
        let store = HostStore::open(&db_path)?;
        let uploads_dir = db_path.with_file_name(uploads::DIRECTORY);
        Ok(Arc::new(Self {
            inner: Arc::new(ServerInner {
                mac_name: config.mac_name,
                configured_port: config.port,
                private_key,
                public_key,
                store: Mutex::new(store),
                delegate: Arc::from(delegate),
                tuning: Mutex::new(Tuning::default()),
                loopback_only: AtomicBool::new(false),
                listening: Mutex::new(Listening::default()),
                offer: Mutex::new(None),
                sessions: Mutex::new(HashMap::new()),
                next_session: AtomicU64::new(1),
                connections: AtomicUsize::new(0),
                connections_by_ip: Mutex::new(HashMap::new()),
                recent_attempts_by_ip: Mutex::new(HashMap::new()),
                answers: Arc::default(),
                uploads_dir,
                active_uploads: Mutex::new(HashSet::new()),
            }),
        }))
    }

    pub fn start(&self) -> Result<()> {
        ServerInner::start(&self.inner)
    }

    pub fn stop(&self) {
        self.inner.stop();
    }

    pub fn is_running(&self) -> bool {
        self.inner.running()
    }

    pub fn bound_port(&self) -> u16 {
        self.inner.port()
    }

    pub fn set_loopback_only(&self, loopback_only: bool) {
        self.inner
            .loopback_only
            .store(loopback_only, Ordering::SeqCst);
    }

    pub fn publish(&self, kind: String, key: String, body_json: String) -> Result<bool> {
        validate_kind_key(&kind, &key)?;
        let body: Value = serde_json::from_str(&body_json)
            .map_err(|e| SyncError::invalid(format!("The body is not JSON: {e}")))?;
        if !body.is_object() {
            return Err(SyncError::invalid("The body must be a JSON object."));
        }
        let changed = self
            .inner
            .store
            .lock()
            .publish(&kind, &key, &body, &now_iso())?
            .is_some();
        if changed {
            self.inner.broadcast(|| session::Event::Changed);
        }
        Ok(changed)
    }

    pub fn remove(&self, kind: String, key: String) -> Result<bool> {
        validate_kind_key(&kind, &key)?;
        let removed = self.inner.store.lock().remove(&kind, &key)?.is_some();
        if removed {
            self.inner.broadcast(|| session::Event::Changed);
        }
        Ok(removed)
    }

    pub fn set_manifest(&self, body_json: String) -> Result<()> {
        self.publish(MANIFEST.into(), MANIFEST_KEY.into(), body_json)
            .map(|_| ())
    }

    pub fn record_keys(&self, kind: String) -> Result<Vec<String>> {
        self.inner.store.lock().record_keys(&kind)
    }

    pub fn current_seq(&self) -> Result<u64> {
        self.inner.store.lock().current_seq()
    }

    pub fn begin_pairing(&self, addresses: Vec<String>) -> PairingOffer {
        let lifetime = self.inner.tuning.lock().offer_lifetime_secs;
        let offer = Offer {
            pairing_id: keys::random_bytes(),
            secret: keys::random_bytes(),
            expires_at: unix_now() + lifetime,
        };
        let addresses = if addresses.is_empty() {
            crate::net::local_addresses()
        } else {
            addresses
        };
        let payload = Payload {
            mac_name: self.inner.mac_name.clone(),
            mac_key: self.inner.public_key,
            addresses,
            port: self.inner.port(),
            pairing_id: offer.pairing_id,
            psk: offer.secret,
            expires_at: offer.expires_at,
        };
        *self.inner.offer.lock() = Some(offer.clone());
        PairingOffer {
            qr_payload: payload.encode(),
            pairing_id: keys::b64url(&offer.pairing_id),
            expires_at: iso_from_unix(offer.expires_at),
        }
    }

    pub fn cancel_pairing(&self) {
        *self.inner.offer.lock() = None;
    }

    pub fn clear_answers(&self) {
        self.inner.answers.clear_all();
    }

    pub fn paired_devices(&self) -> Result<Vec<PairedDevice>> {
        self.inner.store.lock().devices()
    }

    pub fn remove_device(&self, device_id: String) -> Result<()> {
        let removed = self
            .inner
            .store
            .lock()
            .remove_device(&device_id, &now_iso())?;
        self.inner.answers.forget_device(&device_id);
        uploads::forget_device(&self.inner.uploads_dir, &device_id);
        let sessions: Vec<Sender<session::Event>> = self
            .inner
            .sessions
            .lock()
            .values()
            .filter(|handle| handle.device_id == device_id)
            .map(|handle| handle.events.clone())
            .collect();
        for events in sessions {
            let _ = events.send(session::Event::Revoke);
        }
        if removed {
            self.inner.delegate.devices_changed();
        }
        Ok(())
    }

    pub fn connected_device_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .inner
            .sessions
            .lock()
            .values()
            .map(|handle| handle.device_id.clone())
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }
}

#[cfg(test)]
impl SyncServer {
    pub(crate) fn set_tuning(&self, tuning: Tuning) {
        *self.inner.tuning.lock() = tuning;
    }

    pub(crate) fn expire_offer(&self) {
        if let Some(offer) = self.inner.offer.lock().as_mut() {
            offer.expires_at = unix_now() - 1;
        }
    }

    pub(crate) fn public_key(&self) -> [u8; KEY_LEN] {
        self.inner.public_key
    }

    pub(crate) fn store(&self) -> parking_lot::MutexGuard<'_, HostStore> {
        self.inner.store.lock()
    }
}

impl Drop for SyncServer {
    fn drop(&mut self) {
        self.inner.stop();
    }
}

fn validate_kind_key(kind: &str, key: &str) -> Result<()> {
    if !KINDS.contains(&kind) {
        return Err(SyncError::invalid(format!(
            "Unknown record kind \"{kind}\"."
        )));
    }
    if key.is_empty() {
        return Err(SyncError::invalid("A record key cannot be empty."));
    }
    Ok(())
}

impl ServerInner {
    fn running(&self) -> bool {
        self.listening.lock().stop.is_some()
    }

    fn port(&self) -> u16 {
        let listening = self.listening.lock();
        if listening.stop.is_some() {
            listening.port
        } else {
            self.configured_port
        }
    }

    fn tuning(&self) -> Tuning {
        self.tuning.lock().clone()
    }

    fn start(this: &Arc<Self>) -> Result<()> {
        let mut listening = this.listening.lock();
        if listening.stop.is_some() {
            return Ok(());
        }
        let listeners = bind(
            this.configured_port,
            this.loopback_only.load(Ordering::SeqCst),
        )?;
        let port = listeners[0].local_addr()?.port();
        uploads::remove_stale(&this.uploads_dir);
        let stop = Arc::new(AtomicBool::new(false));
        let mut threads = Vec::new();
        for listener in listeners {
            listener.set_nonblocking(true)?;
            let inner = Arc::clone(this);
            let stop = Arc::clone(&stop);
            threads.push(
                std::thread::Builder::new()
                    .name("lokalbot-sync-listener".into())
                    .spawn(move || inner.accept_loop(&listener, &stop))?,
            );
        }
        *listening = Listening {
            stop: Some(stop),
            threads,
            port,
        };
        Ok(())
    }

    fn stop(&self) {
        let (stop, threads) = {
            let mut listening = self.listening.lock();
            (
                listening.stop.take(),
                std::mem::take(&mut listening.threads),
            )
        };
        if let Some(stop) = stop {
            stop.store(true, Ordering::SeqCst);
        }
        self.answers.clear_all();
        for thread in threads {
            let _ = thread.join();
        }
        let sessions: Vec<(Sender<session::Event>, Arc<Channel>)> = self
            .sessions
            .lock()
            .values()
            .map(|handle| (handle.events.clone(), Arc::clone(&handle.channel)))
            .collect();
        for (events, channel) in sessions {
            let _ = events.send(session::Event::Closed);
            channel.close();
        }
    }

    fn accept_loop(self: &Arc<Self>, listener: &TcpListener, stop: &AtomicBool) {
        let mut swept = std::time::Instant::now();
        while !stop.load(Ordering::SeqCst) {
            if swept.elapsed() >= uploads::SWEEP_EVERY {
                uploads::remove_stale(&self.uploads_dir);
                swept = std::time::Instant::now();
            }
            match listener.accept() {
                Ok((stream, peer)) => self.accept(stream, peer),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                Err(e) => {
                    log::warn!("companion listener: accept failed: {e}");
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    }

    fn accept(self: &Arc<Self>, stream: TcpStream, peer: SocketAddr) {
        let ip = crate::net::unmap(peer.ip());
        if !crate::net::is_allowed_peer(ip) {
            log::info!("companion listener: refused {peer}, outside the allowed address ranges");
            return;
        }
        if !self.allow_connection_attempt(ip) {
            log::info!("companion listener: rate-limited {peer}");
            return;
        }
        if !self.try_acquire_ip_slot(ip) {
            log::info!("companion listener: per-IP connection cap reached for {peer}");
            return;
        }
        if self.connections.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
            self.connections.fetch_sub(1, Ordering::SeqCst);
            self.release_ip_slot(ip);
            return;
        }
        let inner = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("lokalbot-sync-connection".into())
            .spawn(move || {
                if let Err(e) = session::serve(&inner, stream, peer) {
                    log::debug!("companion connection from {peer} ended: {e}");
                }
                inner.connections.fetch_sub(1, Ordering::SeqCst);
                inner.release_ip_slot(ip);
            });
        if spawned.is_err() {
            self.connections.fetch_sub(1, Ordering::SeqCst);
            self.release_ip_slot(ip);
        }
    }

    fn allow_connection_attempt(&self, ip: IpAddr) -> bool {
        let ip = crate::net::unmap(ip);
        if ip.is_loopback() {
            return true;
        }
        let now = Instant::now();
        let cutoff = now.checked_sub(RATE_LIMIT_WINDOW).unwrap_or(now);
        let mut map = self.recent_attempts_by_ip.lock();
        if map.len() >= MAX_TRACKED_RATE_LIMIT_IPS && !map.contains_key(&ip) {
            map.retain(|_, attempts| {
                while attempts.front().is_some_and(|t| *t < cutoff) {
                    attempts.pop_front();
                }
                !attempts.is_empty()
            });
            if map.len() >= MAX_TRACKED_RATE_LIMIT_IPS {
                return false;
            }
        }
        let attempts = map.entry(ip).or_default();
        while attempts.front().is_some_and(|t| *t < cutoff) {
            attempts.pop_front();
        }
        if attempts.len() >= MAX_ATTEMPTS_PER_IP_WINDOW {
            return false;
        }
        attempts.push_back(now);
        true
    }

    fn try_acquire_ip_slot(&self, ip: IpAddr) -> bool {
        let ip = crate::net::unmap(ip);
        let mut counts = self.connections_by_ip.lock();
        let limit = if ip.is_loopback() {
            MAX_CONNECTIONS
        } else {
            MAX_CONNECTIONS_PER_IP
        };
        let entry = counts.entry(ip).or_insert(0);
        if *entry >= limit {
            return false;
        }
        *entry += 1;
        true
    }

    fn release_ip_slot(&self, ip: IpAddr) {
        let ip = crate::net::unmap(ip);
        let mut counts = self.connections_by_ip.lock();
        if let Some(count) = counts.get_mut(&ip) {
            if *count <= 1 {
                counts.remove(&ip);
            } else {
                *count -= 1;
            }
        }
    }

    fn broadcast(&self, event: impl Fn() -> session::Event) {
        for handle in self.sessions.lock().values() {
            let _ = handle.events.send(event());
        }
    }

    fn register(
        &self,
        device_id: &str,
        events: Sender<session::Event>,
        channel: Arc<Channel>,
    ) -> u64 {
        let id = self.next_session.fetch_add(1, Ordering::SeqCst);
        self.sessions.lock().insert(
            id,
            SessionHandle {
                device_id: device_id.to_owned(),
                events,
                channel,
            },
        );
        id
    }

    fn unregister(&self, id: u64) {
        self.sessions.lock().remove(&id);
    }

    fn offer_for(&self, pairing_id: &[u8]) -> Option<Offer> {
        self.offer
            .lock()
            .clone()
            .filter(|offer| offer.pairing_id == pairing_id && offer.expires_at > unix_now())
    }

    fn consume_offer(&self, pairing_id: &[u8]) -> bool {
        let mut slot = self.offer.lock();
        if slot
            .as_ref()
            .is_some_and(|offer| offer.pairing_id == pairing_id)
        {
            *slot = None;
            true
        } else {
            false
        }
    }
}

pub(crate) fn listen_hosts(loopback_only: bool) -> (&'static str, &'static str) {
    if loopback_only {
        ("[::1]", "127.0.0.1")
    } else {
        ("[::]", "0.0.0.0")
    }
}

pub(crate) const LOOPBACK_PORT_ATTEMPTS: usize = 16;

fn bind(port: u16, loopback_only: bool) -> Result<Vec<TcpListener>> {
    bind_with(port, loopback_only, &mut |address| {
        TcpListener::bind(address)
    })
}

pub(crate) fn bind_with(
    port: u16,
    loopback_only: bool,
    bind_one: &mut dyn FnMut(SocketAddr) -> std::io::Result<TcpListener>,
) -> Result<Vec<TcpListener>> {
    if loopback_only {
        bind_loopback(port, bind_one)
    } else {
        bind_wildcard(port, bind_one)
    }
}

fn bind_wildcard(
    port: u16,
    bind_one: &mut dyn FnMut(SocketAddr) -> std::io::Result<TcpListener>,
) -> Result<Vec<TcpListener>> {
    let (v6, v4) = listen_hosts(false);
    let mut listeners = Vec::new();
    let mut errors = Vec::new();
    match bind_one(socket(v6, port)) {
        Ok(listener) => listeners.push(listener),
        Err(e) => errors.push(format!("{v6}: {e}")),
    }
    let port = match listeners.first() {
        Some(listener) => listener.local_addr()?.port(),
        None => port,
    };
    match bind_one(socket(v4, port)) {
        Ok(listener) => listeners.push(listener),
        Err(e) => errors.push(format!("{v4}: {e}")),
    }
    if listeners.is_empty() {
        return Err(SyncError::io(format!(
            "Couldn't listen on port {port}: {}",
            errors.join("; ")
        )));
    }
    if !errors.is_empty() {
        log::info!("companion listener: {}", errors.join("; "));
    }
    Ok(listeners)
}

fn bind_loopback(
    port: u16,
    bind_one: &mut dyn FnMut(SocketAddr) -> std::io::Result<TcpListener>,
) -> Result<Vec<TcpListener>> {
    let (v6, v4) = listen_hosts(true);
    let attempts = if port == 0 { LOOPBACK_PORT_ATTEMPTS } else { 1 };
    let mut taken = Vec::new();
    let mut rejected = Vec::new();
    for _ in 0..attempts {
        let ipv6 = match bind_one(socket(v6, port)) {
            Ok(listener) => listener,
            Err(e) => {
                let ipv4 = bind_one(socket(v4, port)).map_err(|e4| {
                    SyncError::io(format!(
                        "Couldn't listen on port {port}: {v6}: {e}; {v4}: {e4}"
                    ))
                })?;
                log::info!("companion listener: {v6}: {e}; serving {v4} only");
                return Ok(vec![ipv4]);
            }
        };
        let chosen = ipv6.local_addr()?.port();
        match bind_one(socket(v4, chosen)) {
            Ok(ipv4) => return Ok(vec![ipv6, ipv4]),
            Err(e)
                if port == 0
                    && matches!(e.kind(), ErrorKind::AddrInUse | ErrorKind::PermissionDenied) =>
            {
                log::debug!("companion listener: {v4} port {chosen}: {e}; trying another port");
                taken.push(chosen);
                rejected.push(ipv6);
            }
            Err(e) => {
                return Err(SyncError::io(format!(
                    "Couldn't listen on {v4} port {chosen}: {e}"
                )));
            }
        }
    }
    Err(SyncError::io(format!(
        "Couldn't find a port free on both {v6} and {v4}; {v4} had {taken:?} taken."
    )))
}

fn socket(host: &str, port: u16) -> SocketAddr {
    format!("{host}:{port}")
        .parse()
        .expect("listen hosts are IP literals")
}

#[cfg(test)]
mod ip_limit_tests {
    use super::*;

    struct NoopDelegate;

    impl ServerDelegate for NoopDelegate {
        fn approve_pairing(&self, _: String, _: String) -> bool {
            false
        }
        fn apply_op(&self, _: String) -> OpOutcome {
            OpOutcome {
                status: "rejected".into(),
                message: None,
            }
        }
        fn accepts_questions(&self) -> bool {
            false
        }
        fn ask(&self, _: String, sink: Arc<AskSink>) {
            sink.failed("no".into());
        }
        fn devices_changed(&self) {}
        fn accepts_recordings(&self) -> bool {
            false
        }
        fn receive_recording(&self, _: String, _: String) -> UploadOutcome {
            UploadOutcome {
                status: "rejected".into(),
                meeting_id: None,
                message: None,
            }
        }
    }

    #[test]
    fn ipv4_mapped_ipv6_shares_rate_limit_and_connection_buckets_with_ipv4() {
        let dir = tempfile::tempdir().unwrap();
        let server = SyncServer::new(
            ServerConfig {
                db_path: dir
                    .path()
                    .join("companion.sqlite")
                    .to_string_lossy()
                    .into_owned(),
                mac_name: "Test".into(),
                static_private_key: crate::generate_static_key().private_key,
                port: 0,
            },
            Box::new(NoopDelegate),
        )
        .unwrap();
        let v4: IpAddr = "192.168.1.5".parse().unwrap();
        let mapped: IpAddr = "::ffff:192.168.1.5".parse().unwrap();
        let mapped_loopback: IpAddr = "::ffff:127.0.0.1".parse().unwrap();

        for _ in 0..(MAX_ATTEMPTS_PER_IP_WINDOW / 2) {
            assert!(server.inner.allow_connection_attempt(v4));
            assert!(server.inner.allow_connection_attempt(mapped));
        }
        assert!(!server.inner.allow_connection_attempt(v4));
        assert!(!server.inner.allow_connection_attempt(mapped));

        for _ in 0..(MAX_CONNECTIONS_PER_IP / 2) {
            assert!(server.inner.try_acquire_ip_slot(v4));
            assert!(server.inner.try_acquire_ip_slot(mapped));
        }
        assert!(!server.inner.try_acquire_ip_slot(v4));
        assert!(!server.inner.try_acquire_ip_slot(mapped));

        server.inner.release_ip_slot(mapped);
        assert!(server.inner.try_acquire_ip_slot(v4));

        for _ in 0..(MAX_ATTEMPTS_PER_IP_WINDOW + 5) {
            assert!(server.inner.allow_connection_attempt(mapped_loopback));
        }
        for _ in 0..(MAX_CONNECTIONS_PER_IP + 2) {
            assert!(server.inner.try_acquire_ip_slot(mapped_loopback));
        }
    }
}
