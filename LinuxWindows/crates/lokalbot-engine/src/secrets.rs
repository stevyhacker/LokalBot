use std::collections::HashMap;
use std::ops::Deref;
use std::sync::{Arc, OnceLock};

use anyhow::{Context as _, Result};

const SERVICE: &str = "com.lokalbot.LokalBot";
const OPENAI_COMPATIBLE: &str = "openai-compatible-api-key";

fn zeroize_bytes(bytes: &mut [u8]) {
    for byte in bytes.iter_mut() {
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

struct SecretString(String);

impl SecretString {
    fn as_str(&self) -> &str {
        self.0.as_str()
    }

    fn zeroize(&mut self) {
        unsafe { zeroize_bytes(self.0.as_bytes_mut()) };
    }
}

impl Deref for SecretString {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        self.zeroize();
    }
}

struct SecretKey([u8; KEY_BYTES]);

impl SecretKey {
    fn zeroize(&mut self) {
        zeroize_bytes(&mut self.0);
    }
}

impl Drop for SecretKey {
    fn drop(&mut self) {
        self.zeroize();
    }
}

enum StoreRead {
    Found(SecretString),
    Missing,
}

trait KeyBackend {
    fn get(&self, account: &str) -> Result<StoreRead>;
    fn set(&self, account: &str, value: &str) -> Result<()>;
}

struct KeyringBackend;

impl KeyBackend for KeyringBackend {
    fn get(&self, account: &str) -> Result<StoreRead> {
        match entry(account)?.get_password() {
            Ok(value) => Ok(StoreRead::Found(SecretString(value))),
            Err(keyring::Error::NoEntry) => Ok(StoreRead::Missing),
            Err(err) => Err(err.into()),
        }
    }

    fn set(&self, account: &str, value: &str) -> Result<()> {
        entry(account)?.set_password(value)?;
        Ok(())
    }
}

fn entry(account: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, account).context("the system credential store is not available")
}

fn read_api_key_from(
    backend: &impl KeyBackend,
    account: &str,
    what: &str,
) -> Result<Option<String>> {
    match backend
        .get(account)
        .with_context(|| format!("reading the {what}"))?
    {
        StoreRead::Missing => Ok(None),
        StoreRead::Found(secret) => {
            let trimmed = secret.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
    }
}

pub fn save_openai_api_key(key: &str) -> Result<()> {
    let entry = entry(OPENAI_COMPATIBLE)?;
    if key.trim().is_empty() {
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err).context("removing the API key"),
        }
    } else {
        entry.set_password(key.trim()).context("saving the API key")
    }
}

pub fn openai_api_key() -> Result<Option<String>> {
    read_api_key_from(&KeyringBackend, OPENAI_COMPATIBLE, "API key")
}

pub fn tolerates_unreadable_store(base_url: &str) -> bool {
    lokalbot_core::access::is_loopback_url(base_url)
        || lokalbot_core::access::is_private_network_url(base_url)
}

pub fn api_key_for_server(
    base_url: &str,
    purpose: &str,
    lookup: Result<Option<String>>,
) -> Result<Option<String>> {
    match lookup {
        Ok(key) => Ok(key),
        Err(err) if tolerates_unreadable_store(base_url) => {
            log::warn!("{purpose}: {err:#}");
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

const REMOTE_TRANSCRIPTION: &str = "remote-transcription-api-key";

pub fn save_remote_transcription_api_key(key: &str) -> Result<()> {
    let entry = entry(REMOTE_TRANSCRIPTION)?;
    if key.trim().is_empty() {
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err).context("removing the API key"),
        }
    } else {
        entry.set_password(key.trim()).context("saving the API key")
    }
}

pub fn remote_transcription_api_key() -> Result<Option<String>> {
    read_api_key_from(
        &KeyringBackend,
        REMOTE_TRANSCRIPTION,
        "remote transcription API key",
    )
}

pub struct PlanStore;

impl lokalbot_ai::plans::chatgpt::Store for PlanStore {
    fn get(&self, account: &str) -> Result<Option<String>> {
        match entry(account)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err).context("reading the ChatGPT sign-in"),
        }
    }

    fn set(&self, account: &str, value: Option<&str>) -> Result<()> {
        let entry = entry(account)?;
        match value {
            Some(value) => entry
                .set_password(value)
                .context("saving the ChatGPT sign-in"),
            None => match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(err) => Err(err).context("removing the ChatGPT sign-in"),
            },
        }
    }
}

pub fn install_plan_store() {
    lokalbot_ai::plans::chatgpt::install_store(Arc::new(
        lokalbot_ai::plans::chatgpt::Chunked::new(PlanStore),
    ));
}

const SCREENSHOT_KEY: &str = "screenshot-key";
const RECENT_DICTATIONS_KEY: &str = "recent-dictations-key";
const SPEAKER_IDENTITY_KEY: &str = "speaker-identity-key";

pub fn screen_image_key(create: bool) -> Result<[u8; lokalbot_core::screen::IMAGE_KEY_BYTES]> {
    sealing_key(SCREENSHOT_KEY, "screen image key", create)
}

pub fn recent_dictations_key(
    create: bool,
) -> Result<[u8; lokalbot_core::dictation_history::KEY_BYTES]> {
    sealing_key(RECENT_DICTATIONS_KEY, "recent dictations key", create)
}

pub fn speaker_identity_key(create: bool) -> Result<[u8; KEY_BYTES]> {
    sealing_key(SPEAKER_IDENTITY_KEY, "speaker identity key", create)
}

const CHAT_KEY: &str = "chat-key";

pub fn chat_key(create: bool) -> Result<[u8; KEY_BYTES]> {
    sealing_key(CHAT_KEY, "key for saved conversations", create)
}

const COTYPING_LEARNING_KEY: &str = "cotyping-learning-key";

pub fn cotyping_learning_key(create: bool) -> Result<[u8; KEY_BYTES]> {
    sealing_key(COTYPING_LEARNING_KEY, "autocomplete learning key", create)
}

pub fn save_autocomplete_server_api_key(key: &str) -> Result<()> {
    let entry = entry(lokalbot_ai::autocomplete::server::API_KEY_ACCOUNT)?;
    if key.trim().is_empty() {
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(err).context("removing the API key"),
        }
    } else {
        entry.set_password(key.trim()).context("saving the API key")
    }
}

pub fn autocomplete_server_api_key() -> Result<Option<String>> {
    read_api_key_from(
        &KeyringBackend,
        lokalbot_ai::autocomplete::server::API_KEY_ACCOUNT,
        "autocomplete server API key",
    )
}

const KEY_BYTES: usize = 32;
const _: () = assert!(
    KEY_BYTES == lokalbot_core::screen::IMAGE_KEY_BYTES
        && KEY_BYTES == lokalbot_core::dictation_history::KEY_BYTES
);

enum FlightOutcome {
    Loaded(SecretKey),
    Missing,
    Failed(String),
}

enum WaitOutcome {
    Loaded([u8; KEY_BYTES]),
    Missing,
    Failed(String),
}

struct Flight {
    done: parking_lot::Mutex<Option<FlightOutcome>>,
    ready: parking_lot::Condvar,
}

impl Flight {
    fn new() -> Self {
        Self {
            done: parking_lot::Mutex::new(None),
            ready: parking_lot::Condvar::new(),
        }
    }

    fn wait(&self) -> WaitOutcome {
        let mut done = self.done.lock();
        loop {
            if let Some(outcome) = done.as_ref() {
                return match outcome {
                    FlightOutcome::Loaded(key) => WaitOutcome::Loaded(key.0),
                    FlightOutcome::Missing => WaitOutcome::Missing,
                    FlightOutcome::Failed(message) => WaitOutcome::Failed(message.clone()),
                };
            }
            self.ready.wait(&mut done);
        }
    }

    fn finish(&self, outcome: FlightOutcome) {
        let mut done = self.done.lock();
        *done = Some(outcome);
        self.ready.notify_all();
    }
}

#[derive(Default)]
struct CacheState {
    cached: HashMap<&'static str, SecretKey>,
    in_flight: HashMap<&'static str, Arc<Flight>>,
}

struct InFlightGuard<'a> {
    state: &'a parking_lot::Mutex<CacheState>,
    account: &'static str,
    flight: Arc<Flight>,
    completed: bool,
}

impl<'a> InFlightGuard<'a> {
    fn complete(mut self, outcome: FlightOutcome) {
        self.completed = true;
        {
            let mut state = self.state.lock();
            if let FlightOutcome::Loaded(key) = &outcome {
                state.cached.insert(self.account, SecretKey(key.0));
            }
            state.in_flight.remove(self.account);
        }
        self.flight.finish(outcome);
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        self.state.lock().in_flight.remove(self.account);
        self.flight.finish(FlightOutcome::Failed(
            "credential lookup did not complete".to_string(),
        ));
    }
}

#[derive(Default)]
struct SealingKeyCache {
    state: parking_lot::Mutex<CacheState>,
}

enum LoadResult {
    Loaded(SecretKey),
    Missing,
}

impl SealingKeyCache {
    fn get_or_load(
        &self,
        backend: &impl KeyBackend,
        account: &'static str,
        what: &str,
        create: bool,
    ) -> Result<[u8; KEY_BYTES]> {
        loop {
            let existing_flight = {
                let mut state = self.state.lock();
                if let Some(key) = state.cached.get(account) {
                    return Ok(key.0);
                }
                if let Some(flight) = state.in_flight.get(account) {
                    Some(flight.clone())
                } else {
                    let flight = Arc::new(Flight::new());
                    state.in_flight.insert(account, flight.clone());
                    let guard = InFlightGuard {
                        state: &self.state,
                        account,
                        flight,
                        completed: false,
                    };
                    drop(state);
                    return match load_or_create_sealing_key(backend, account, what, create) {
                        Ok(LoadResult::Loaded(key)) => {
                            let bytes = key.0;
                            guard.complete(FlightOutcome::Loaded(key));
                            Ok(bytes)
                        }
                        Ok(LoadResult::Missing) => {
                            guard.complete(FlightOutcome::Missing);
                            anyhow::bail!("no {what} has been created");
                        }
                        Err(err) => {
                            guard.complete(FlightOutcome::Failed(format!("{err:#}")));
                            Err(err)
                        }
                    };
                }
            };
            if let Some(flight) = existing_flight {
                match flight.wait() {
                    WaitOutcome::Loaded(key) => return Ok(key),
                    WaitOutcome::Missing if !create => anyhow::bail!("no {what} has been created"),
                    WaitOutcome::Missing => continue,
                    WaitOutcome::Failed(message) => return Err(anyhow::anyhow!(message)),
                }
            }
        }
    }
}

fn load_or_create_sealing_key(
    backend: &impl KeyBackend,
    account: &str,
    what: &str,
    create: bool,
) -> Result<LoadResult> {
    match backend
        .get(account)
        .with_context(|| format!("reading the {what}"))?
    {
        StoreRead::Found(stored) => {
            let key = decode_key(&stored)
                .with_context(|| format!("the stored {what} is not readable"))?;
            Ok(LoadResult::Loaded(SecretKey(key)))
        }
        StoreRead::Missing if create => {
            let key = SecretKey(lokalbot_core::screen::new_image_key());
            let encoded = SecretString(hex::encode(key.0));
            backend
                .set(account, &encoded)
                .with_context(|| format!("saving the {what}"))?;
            let stored = match backend
                .get(account)
                .with_context(|| format!("reading the {what} back"))?
            {
                StoreRead::Found(stored) => stored,
                StoreRead::Missing => {
                    anyhow::bail!("the credential store did not keep the {what}")
                }
            };
            anyhow::ensure!(
                decode_key(&stored) == Some(key.0),
                "the credential store did not keep the {what}"
            );
            Ok(LoadResult::Loaded(key))
        }
        StoreRead::Missing => Ok(LoadResult::Missing),
    }
}

fn sealing_key(account: &'static str, what: &str, create: bool) -> Result<[u8; KEY_BYTES]> {
    static CACHE: OnceLock<SealingKeyCache> = OnceLock::new();
    CACHE
        .get_or_init(SealingKeyCache::default)
        .get_or_load(&KeyringBackend, account, what, create)
}

fn decode_key(stored: &str) -> Option<[u8; KEY_BYTES]> {
    let mut decoded = [0u8; KEY_BYTES];
    if hex::decode_to_slice(stored.trim(), &mut decoded).is_ok() {
        Some(decoded)
    } else {
        zeroize_bytes(&mut decoded);
        None
    }
}

const COMPANION_STATIC_KEY: &str = "companion-static-key";

pub fn companion_static_key() -> Result<[u8; KEY_BYTES]> {
    sealing_key(COMPANION_STATIC_KEY, "sharing key", true)
}

const CALENDAR_LINKS: &str = "calendar-links";

struct CalendarItems;

impl lokalbot_ai::plans::chatgpt::Store for CalendarItems {
    fn get(&self, account: &str) -> Result<Option<String>> {
        match entry(account)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(err).context("reading the calendar links"),
        }
    }

    fn set(&self, account: &str, value: Option<&str>) -> Result<()> {
        let entry = entry(account)?;
        match value {
            Some(value) => entry
                .set_password(value)
                .context("saving the calendar links"),
            None => match entry.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(err) => Err(err).context("removing the calendar links"),
            },
        }
    }
}

pub fn calendar_links() -> Result<Vec<String>> {
    read_calendar_links(&lokalbot_ai::plans::chatgpt::Chunked::new(CalendarItems))
}

pub fn save_calendar_links(links: &[String]) -> Result<()> {
    write_calendar_links(
        &lokalbot_ai::plans::chatgpt::Chunked::new(CalendarItems),
        links,
    )
}

fn read_calendar_links(store: &impl lokalbot_ai::plans::chatgpt::Store) -> Result<Vec<String>> {
    let raw = store.get(CALENDAR_LINKS)?.map(SecretString);
    Ok(raw
        .as_deref()
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect())
}

fn write_calendar_links(
    store: &impl lokalbot_ai::plans::chatgpt::Store,
    links: &[String],
) -> Result<()> {
    let joined = SecretString(
        links
            .iter()
            .map(|link| link.trim())
            .filter(|link| !link.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
    );
    store.set(
        CALENDAR_LINKS,
        (!joined.is_empty()).then_some(joined.as_str()),
    )
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use lokalbot_ai::plans::chatgpt::{Chunked, MemoryStore, Store};

    use super::*;

    #[derive(Default)]
    struct SmallItems(MemoryStore);

    impl Store for SmallItems {
        fn get(&self, account: &str) -> Result<Option<String>> {
            self.0.get(account)
        }

        fn set(&self, account: &str, value: Option<&str>) -> Result<()> {
            anyhow::ensure!(
                value.is_none_or(|value| value.encode_utf16().count() <= 1_280),
                "TooLong"
            );
            self.0.set(account, value)
        }
    }

    #[test]
    fn many_calendar_links_fit_a_store_with_small_items() {
        let store = Chunked::new(SmallItems::default());
        let links: Vec<String> = (0..12)
            .map(|n| {
                format!(
                    "https://calendar.example.com/ical/{n}/{}/basic.ics",
                    "k".repeat(150)
                )
            })
            .collect();
        write_calendar_links(&store, &links).unwrap();
        assert_eq!(read_calendar_links(&store).unwrap(), links);
        write_calendar_links(&store, &links[..1]).unwrap();
        assert_eq!(read_calendar_links(&store).unwrap(), links[..1]);
        write_calendar_links(&store, &[]).unwrap();
        assert!(read_calendar_links(&store).unwrap().is_empty());
    }

    #[test]
    fn links_saved_as_one_item_are_still_read() {
        let items = SmallItems::default();
        items
            .set(
                CALENDAR_LINKS,
                Some("https://a.example/x.ics\nhttps://b.example/y.ics"),
            )
            .unwrap();
        assert_eq!(
            read_calendar_links(&Chunked::new(items)).unwrap(),
            ["https://a.example/x.ics", "https://b.example/y.ics"]
        );
    }

    struct MockBackend {
        values: parking_lot::Mutex<HashMap<String, Result<Option<String>, String>>>,
        get_calls: AtomicUsize,
        set_calls: AtomicUsize,
        block_account: Option<&'static str>,
        entered: Option<crossbeam_channel::Sender<()>>,
        release: Option<crossbeam_channel::Receiver<()>>,
    }

    impl MockBackend {
        fn new() -> Self {
            Self {
                values: parking_lot::Mutex::new(HashMap::new()),
                get_calls: AtomicUsize::new(0),
                set_calls: AtomicUsize::new(0),
                block_account: None,
                entered: None,
                release: None,
            }
        }

        fn insert_key(&self, account: &str, key: [u8; KEY_BYTES]) {
            self.values
                .lock()
                .insert(account.to_string(), Ok(Some(hex::encode(key))));
        }

        fn insert_raw(&self, account: &str, value: &str) {
            self.values
                .lock()
                .insert(account.to_string(), Ok(Some(value.to_string())));
        }

        fn insert_error(&self, account: &str, error: &str) {
            self.values
                .lock()
                .insert(account.to_string(), Err(error.to_string()));
        }
    }

    impl KeyBackend for MockBackend {
        fn get(&self, account: &str) -> Result<StoreRead> {
            self.get_calls.fetch_add(1, Ordering::SeqCst);
            if self.block_account == Some(account) {
                if let Some(entered) = &self.entered {
                    let _ = entered.send(());
                }
                if let Some(release) = &self.release {
                    let _ = release.recv();
                }
            }
            match self.values.lock().get(account).cloned() {
                Some(Ok(Some(value))) => Ok(StoreRead::Found(SecretString(value))),
                Some(Ok(None)) | None => Ok(StoreRead::Missing),
                Some(Err(err)) => Err(anyhow::anyhow!(err)),
            }
        }

        fn set(&self, account: &str, value: &str) -> Result<()> {
            self.set_calls.fetch_add(1, Ordering::SeqCst);
            self.values
                .lock()
                .insert(account.to_string(), Ok(Some(value.to_string())));
            Ok(())
        }
    }

    #[test]
    fn cached_and_other_accounts_do_not_block_on_in_flight_ipc() {
        let (entered_tx, entered_rx) = crossbeam_channel::bounded(1);
        let (release_tx, release_rx) = crossbeam_channel::bounded(1);
        let backend = Arc::new(MockBackend {
            values: parking_lot::Mutex::new(HashMap::new()),
            get_calls: AtomicUsize::new(0),
            set_calls: AtomicUsize::new(0),
            block_account: Some(SCREENSHOT_KEY),
            entered: Some(entered_tx),
            release: Some(release_rx),
        });
        let chat = [0x11; KEY_BYTES];
        let screenshot = [0x22; KEY_BYTES];
        let companion = [0x33; KEY_BYTES];
        backend.insert_key(CHAT_KEY, chat);
        backend.insert_key(SCREENSHOT_KEY, screenshot);
        backend.insert_key(COMPANION_STATIC_KEY, companion);

        let cache = Arc::new(SealingKeyCache::default());
        assert_eq!(
            cache
                .get_or_load(&*backend, CHAT_KEY, "chat", false)
                .unwrap(),
            chat
        );

        let blocked_cache = cache.clone();
        let blocked_backend = backend.clone();
        let blocked = std::thread::spawn(move || {
            blocked_cache
                .get_or_load(&*blocked_backend, SCREENSHOT_KEY, "screenshot", false)
                .unwrap()
        });
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let (done_tx, done_rx) = crossbeam_channel::bounded(2);
        let cache_hit = cache.clone();
        let backend_hit = backend.clone();
        let tx_hit = done_tx.clone();
        std::thread::spawn(move || {
            let key = cache_hit
                .get_or_load(&*backend_hit, CHAT_KEY, "chat", false)
                .unwrap();
            let _ = tx_hit.send(("chat", key));
        });
        let cache_other = cache.clone();
        let backend_other = backend.clone();
        std::thread::spawn(move || {
            let key = cache_other
                .get_or_load(&*backend_other, COMPANION_STATIC_KEY, "companion", false)
                .unwrap();
            let _ = done_tx.send(("companion", key));
        });

        let mut results = HashMap::new();
        for _ in 0..2 {
            let (name, key) = done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            results.insert(name, key);
        }
        assert_eq!(results.get("chat"), Some(&chat));
        assert_eq!(results.get("companion"), Some(&companion));

        release_tx.send(()).unwrap();
        assert_eq!(blocked.join().unwrap(), screenshot);
    }

    #[test]
    fn concurrent_same_account_calls_coalesce_into_single_flight() {
        let (entered_tx, entered_rx) = crossbeam_channel::bounded(4);
        let (release_tx, release_rx) = crossbeam_channel::bounded(4);
        let backend = Arc::new(MockBackend {
            values: parking_lot::Mutex::new(HashMap::new()),
            get_calls: AtomicUsize::new(0),
            set_calls: AtomicUsize::new(0),
            block_account: Some(RECENT_DICTATIONS_KEY),
            entered: Some(entered_tx),
            release: Some(release_rx),
        });
        let cache = Arc::new(SealingKeyCache::default());
        let mut handles = Vec::new();
        for _ in 0..4 {
            let cache = cache.clone();
            let backend = backend.clone();
            handles.push(std::thread::spawn(move || {
                cache
                    .get_or_load(&*backend, RECENT_DICTATIONS_KEY, "recent dictations", true)
                    .unwrap()
            }));
        }
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        release_tx.send(()).unwrap();
        release_tx.send(()).unwrap();

        let keys: Vec<[u8; KEY_BYTES]> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(keys.iter().all(|key| *key == keys[0]));
        assert_eq!(backend.set_calls.load(Ordering::SeqCst), 1);
        assert_eq!(backend.get_calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn api_key_lookup_surfaces_errors_and_handles_missing_entries() {
        let backend = MockBackend::new();
        assert_eq!(
            read_api_key_from(&backend, OPENAI_COMPATIBLE, "API key").unwrap(),
            None
        );

        backend.insert_raw(OPENAI_COMPATIBLE, "   \n  ");
        assert_eq!(
            read_api_key_from(&backend, OPENAI_COMPATIBLE, "API key").unwrap(),
            None
        );

        backend.insert_raw(OPENAI_COMPATIBLE, "  sk-test-123  ");
        assert_eq!(
            read_api_key_from(&backend, OPENAI_COMPATIBLE, "API key").unwrap(),
            Some("sk-test-123".to_string())
        );

        backend.insert_error(OPENAI_COMPATIBLE, "secret service locked");
        let err = read_api_key_from(&backend, OPENAI_COMPATIBLE, "API key").unwrap_err();
        assert!(format!("{err:#}").contains("secret service locked"));
    }

    #[test]
    fn an_unreadable_store_still_reaches_local_and_private_servers_without_a_key() {
        let keyless = [
            "http://127.0.0.1:8080/v1",
            "http://localhost:11434/v1",
            "http://192.168.1.20:8000/v1",
            "http://100.101.102.103:8000/v1",
            "https://box.tailnet.ts.net/v1",
            "http://studio.local:8000/v1",
        ];
        for url in keyless {
            let key = api_key_for_server(url, "test", Err(anyhow::anyhow!("no secret service")))
                .unwrap_or_else(|err| panic!("{url}: {err:#}"));
            assert_eq!(key, None, "{url}");
        }

        let public = "https://api.openai.com/v1";
        let err = api_key_for_server(public, "test", Err(anyhow::anyhow!("no secret service")))
            .unwrap_err();
        assert!(format!("{err:#}").contains("no secret service"));

        let saved = api_key_for_server(public, "test", Ok(Some("sk-test".to_string()))).unwrap();
        assert_eq!(saved.as_deref(), Some("sk-test"));
    }

    #[test]
    fn missing_read_in_flight_lets_concurrent_creator_proceed() {
        let (entered_tx, entered_rx) = crossbeam_channel::bounded(4);
        let (release_tx, release_rx) = crossbeam_channel::bounded(4);
        let backend = Arc::new(MockBackend {
            values: parking_lot::Mutex::new(HashMap::new()),
            get_calls: AtomicUsize::new(0),
            set_calls: AtomicUsize::new(0),
            block_account: Some(SPEAKER_IDENTITY_KEY),
            entered: Some(entered_tx),
            release: Some(release_rx),
        });
        let cache = Arc::new(SealingKeyCache::default());

        let reader_cache = cache.clone();
        let reader_backend = backend.clone();
        let reader = std::thread::spawn(move || {
            reader_cache.get_or_load(&*reader_backend, SPEAKER_IDENTITY_KEY, "speaker", false)
        });
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let creator_cache = cache.clone();
        let creator_backend = backend.clone();
        let creator = std::thread::spawn(move || {
            creator_cache
                .get_or_load(&*creator_backend, SPEAKER_IDENTITY_KEY, "speaker", true)
                .unwrap()
        });
        std::thread::sleep(Duration::from_millis(20));

        release_tx.send(()).unwrap();
        release_tx.send(()).unwrap();
        release_tx.send(()).unwrap();

        assert!(reader.join().unwrap().is_err());
        let created = creator.join().unwrap();
        assert_eq!(
            cache
                .get_or_load(&*backend, SPEAKER_IDENTITY_KEY, "speaker", false)
                .unwrap(),
            created
        );
        assert_eq!(backend.set_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn secret_buffers_are_zeroized_on_drop() {
        let mut raw = [0xAAu8; KEY_BYTES];
        zeroize_bytes(&mut raw);
        assert_eq!(raw, [0u8; KEY_BYTES]);

        let mut key = SecretKey([0x55u8; KEY_BYTES]);
        key.zeroize();
        assert_eq!(key.0, [0u8; KEY_BYTES]);

        let mut text = SecretString("super-secret-token".to_string());
        text.zeroize();
        assert!(text.as_bytes().iter().all(|byte| *byte == 0));

        assert_eq!(
            decode_key(&hex::encode([0x42u8; KEY_BYTES])),
            Some([0x42u8; KEY_BYTES])
        );
        assert_eq!(decode_key("not-hex"), None);
    }
}
