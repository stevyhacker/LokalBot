use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use lokalbot_ai::qwen_asr::{QwenAsrClient, max_concurrent};
use lokalbot_ai::remote_transcription::{Client, ServerError};
use lokalbot_core::Settings;
use lokalbot_core::remote_transcription::{RemoteTranscription, request_key};
use parking_lot::Mutex;

use lokalbot_speech::models::{accepts_vocabulary, is_remote, requires_llama_runtime};
use lokalbot_speech::{SpeechError, SpeechServer, Transcriber};

use crate::Shared;

const IDLE_UNLOAD: Duration = Duration::from_secs(120);

pub struct SpeechCache {
    loaded: Mutex<Option<Loaded>>,
    loading: Mutex<()>,
    in_flight: Mutex<Option<ActiveLoad>>,
    remote_cancel: Mutex<Arc<AtomicBool>>,
    urgent: AtomicUsize,
    dictation_terms: Mutex<Option<(String, Vec<String>)>>,
    voice_loaded: AtomicBool,
}

impl Default for SpeechCache {
    fn default() -> Self {
        Self {
            loaded: Mutex::new(None),
            loading: Mutex::new(()),
            in_flight: Mutex::new(None),
            remote_cancel: Mutex::new(Arc::new(AtomicBool::new(false))),
            urgent: AtomicUsize::new(0),
            dictation_terms: Mutex::new(None),
            voice_loaded: AtomicBool::new(false),
        }
    }
}

struct ActiveLoad {
    base_model_id: String,
    cancel: Arc<AtomicBool>,
}

struct ActiveLoadGuard<'a> {
    slot: &'a Mutex<Option<ActiveLoad>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for ActiveLoadGuard<'_> {
    fn drop(&mut self) {
        let mut active = self.slot.lock();
        if active
            .as_ref()
            .is_some_and(|entry| Arc::ptr_eq(&entry.cancel, &self.cancel))
        {
            *active = None;
        }
    }
}

fn base_model_id(identity: &str) -> &str {
    identity.split('|').next().unwrap_or(identity)
}

fn is_supporting_model(model_id: &str) -> bool {
    lokalbot_speech::models::find(model_id).is_some_and(|model| {
        !matches!(
            model.kind,
            lokalbot_speech::models::ModelKind::Transcription(_)
                | lokalbot_speech::models::ModelKind::SpeechSynthesis
        )
    })
}

struct Loaded {
    model_id: String,
    transcriber: Arc<Transcriber>,
    last_used: Instant,
}

struct Urgent<'a>(&'a AtomicUsize);

impl<'a> Urgent<'a> {
    fn begin(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count)
    }
}

impl Drop for Urgent<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn server_client(
    shared: &Shared,
    settings: &Settings,
    remote_cancel: Arc<AtomicBool>,
) -> Result<Client> {
    let local_transcription =
        crate::secrets::tolerates_unreadable_store(&settings.remote_transcription_base_url);
    let remote_key = match crate::secrets::remote_transcription_api_key() {
        Ok(key) => key.unwrap_or_default(),
        Err(err) if local_transcription => {
            log::warn!("remote transcription: {err:#}");
            String::new()
        }
        Err(err) => return Err(err),
    };
    let mut fallback_error = None;
    let key = request_key(
        &settings.remote_transcription_base_url,
        &settings.openai_base_url,
        &remote_key,
        || match crate::secrets::openai_api_key() {
            Ok(key) => key.unwrap_or_default(),
            Err(err) if local_transcription => {
                log::warn!("remote transcription: {err:#}");
                String::new()
            }
            Err(err) => {
                fallback_error = Some(err);
                String::new()
            }
        },
    );
    if let Some(err) = fallback_error {
        return Err(err);
    }
    let config = RemoteTranscription::from_settings(settings);
    let expected_endpoint = config.validated_endpoint()?;
    let live_settings = shared.settings_handle();
    let client = Client::new(&config, key)?.with_consent_check(move || {
        if remote_cancel.load(Ordering::Relaxed) {
            return Err("Remote transcription was cancelled.".to_string());
        }
        let live = live_settings.read().clone();
        if !is_remote(&live.transcription_model) {
            return Err("Remote transcription was turned off.".to_string());
        }
        match RemoteTranscription::from_settings(&live).validated_endpoint() {
            Ok(endpoint) if endpoint == expected_endpoint => Ok(()),
            Ok(_) => Err("The remote transcription server URL changed.".to_string()),
            Err(err) => Err(err.to_string()),
        }
    });
    Ok(client)
}

struct ServerClient {
    client: Client,
    remote_cancel: Arc<AtomicBool>,
}

impl ServerClient {
    fn map_error(&self, err: ServerError) -> anyhow::Error {
        if matches!(err, ServerError::Cancelled)
            || (matches!(err, ServerError::ConsentRevoked(_))
                && self.remote_cancel.load(Ordering::SeqCst))
        {
            SpeechError::Cancelled.into()
        } else {
            err.into()
        }
    }
}

impl SpeechServer for ServerClient {
    fn transcribe(
        &self,
        samples: &[f32],
        language: Option<&str>,
        prompt: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<String> {
        if self.remote_cancel.load(Ordering::SeqCst) {
            return Err(SpeechError::Cancelled.into());
        }
        let wav = lokalbot_audio::wav_bytes(samples, lokalbot_audio::SAMPLE_RATE);
        self.client
            .transcribe(&wav, language, prompt, cancel)
            .map_err(|err| self.map_error(err))
    }

    fn provides_word_timings(&self) -> bool {
        self.client.provides_word_timings()
    }

    fn transcribe_timed(
        &self,
        samples: &[f32],
        language: Option<&str>,
        prompt: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<lokalbot_core::remote_transcription::WindowTranscription> {
        if self.remote_cancel.load(Ordering::SeqCst) {
            return Err(SpeechError::Cancelled.into());
        }
        let wav = lokalbot_audio::wav_bytes(samples, lokalbot_audio::SAMPLE_RATE);
        self.client
            .transcribe_timed(&wav, language, prompt, cancel)
            .map_err(|err| self.map_error(err))
    }
}

struct LlamaQwenClient(QwenAsrClient);

impl SpeechServer for LlamaQwenClient {
    fn transcribe(
        &self,
        samples: &[f32],
        language: Option<&str>,
        prompt: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<String> {
        self.0.transcribe(
            samples,
            lokalbot_audio::SAMPLE_RATE,
            language,
            prompt,
            cancel,
        )
    }
}

impl SpeechCache {
    pub fn with<T>(
        &self,
        shared: &Shared,
        model_id: &str,
        f: impl FnOnce(&Transcriber) -> Result<T>,
    ) -> Result<T> {
        let transcriber = self.transcriber(shared, model_id)?;
        let _urgent = Urgent::begin(&self.urgent);
        let result = f(&transcriber);
        self.used(&transcriber);
        result
    }

    pub fn with_in_background<T>(
        &self,
        shared: &Shared,
        model_id: &str,
        f: impl FnOnce(&Transcriber) -> Result<T>,
    ) -> Result<T> {
        let transcriber = self.transcriber(shared, model_id)?;
        let result = f(&transcriber);
        self.used(&transcriber);
        result
    }

    pub fn stand_aside(&self) {
        while self.urgent.load(Ordering::SeqCst) > 0 {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    pub fn cancel_and_evict_remote(&self) {
        let dropped = {
            let mut loaded = self.loaded.lock();
            let mut cancel_slot = self.remote_cancel.lock();
            cancel_slot.store(true, Ordering::SeqCst);
            *cancel_slot = Arc::new(AtomicBool::new(false));
            if loaded
                .as_ref()
                .is_some_and(|entry| entry.model_id.split('|').next().is_some_and(is_remote))
            {
                loaded.take()
            } else {
                None
            }
        };
        drop(dropped);
    }

    pub fn evict_model(&self, model_id: &str) {
        let supporting = is_supporting_model(model_id);
        let dropped = {
            let mut loaded = self.loaded.lock();
            if let Some(active) = self.in_flight.lock().as_ref()
                && (supporting || active.base_model_id == model_id)
            {
                active.cancel.store(true, Ordering::SeqCst);
            }
            let should_evict = loaded
                .as_ref()
                .is_some_and(|entry| supporting || base_model_id(&entry.model_id) == model_id);
            if should_evict { loaded.take() } else { None }
        };
        drop(dropped);
    }

    pub fn evict_llama_models(&self) {
        let dropped = {
            let mut loaded = self.loaded.lock();
            if let Some(active) = self.in_flight.lock().as_ref()
                && requires_llama_runtime(&active.base_model_id)
            {
                active.cancel.store(true, Ordering::SeqCst);
            }
            let should_evict = loaded
                .as_ref()
                .is_some_and(|entry| requires_llama_runtime(base_model_id(&entry.model_id)));
            if should_evict { loaded.take() } else { None }
        };
        drop(dropped);
    }

    fn remote_cancel_still_current(&self, candidate: &Arc<AtomicBool>) -> bool {
        let current = self.remote_cancel.lock();
        Arc::ptr_eq(candidate, &current) && !candidate.load(Ordering::SeqCst)
    }

    fn install_loaded(
        &self,
        loaded: &mut Option<Loaded>,
        identity: String,
        transcriber: Arc<Transcriber>,
        remote_cancel: Option<&Arc<AtomicBool>>,
    ) -> Result<Arc<Transcriber>> {
        if let Some(candidate) = remote_cancel
            && !self.remote_cancel_still_current(candidate)
        {
            return Err(SpeechError::Cancelled.into());
        }
        *loaded = Some(Loaded {
            model_id: identity,
            transcriber: transcriber.clone(),
            last_used: Instant::now(),
        });
        Ok(transcriber)
    }

    fn load_or_cached(
        &self,
        identity: String,
        remote_token: Option<&Arc<AtomicBool>>,
        load: impl FnOnce() -> Result<Transcriber>,
    ) -> Result<Arc<Transcriber>> {
        {
            let mut loaded = self.loaded.lock();
            if let Some(candidate) = remote_token
                && !self.remote_cancel_still_current(candidate)
            {
                return Err(SpeechError::Cancelled.into());
            }
            if let Some(entry) = loaded.as_mut().filter(|l| l.model_id == identity) {
                entry.last_used = Instant::now();
                return Ok(entry.transcriber.clone());
            }
        }
        let _load_guard = self.loading.lock();
        let active_cancel = {
            let mut loaded = self.loaded.lock();
            while loaded
                .as_ref()
                .is_some_and(|l| l.model_id != identity && Arc::strong_count(&l.transcriber) > 1)
            {
                drop(loaded);
                std::thread::sleep(Duration::from_millis(50));
                loaded = self.loaded.lock();
            }
            if let Some(candidate) = remote_token
                && !self.remote_cancel_still_current(candidate)
            {
                return Err(SpeechError::Cancelled.into());
            }
            if let Some(entry) = loaded.as_mut().filter(|l| l.model_id == identity) {
                entry.last_used = Instant::now();
                return Ok(entry.transcriber.clone());
            }
            let evicted = loaded.take();
            let cancel = Arc::new(AtomicBool::new(false));
            *self.in_flight.lock() = Some(ActiveLoad {
                base_model_id: base_model_id(&identity).to_string(),
                cancel: cancel.clone(),
            });
            drop(loaded);
            drop(evicted);
            cancel
        };
        let _active_guard = ActiveLoadGuard {
            slot: &self.in_flight,
            cancel: active_cancel.clone(),
        };
        let transcriber = Arc::new(load()?);
        let mut loaded = self.loaded.lock();
        let cancelled = {
            let mut active = self.in_flight.lock();
            if active
                .as_ref()
                .is_some_and(|entry| Arc::ptr_eq(&entry.cancel, &active_cancel))
            {
                *active = None;
            }
            active_cancel.load(Ordering::SeqCst)
        };
        if cancelled {
            return Err(SpeechError::Cancelled.into());
        }
        self.install_loaded(&mut loaded, identity, transcriber, remote_token)
    }

    fn transcriber(&self, shared: &Shared, model_id: &str) -> Result<Arc<Transcriber>> {
        let settings = shared.settings();
        let remote_cancel = self.remote_cancel.lock().clone();
        let server = is_remote(model_id)
            .then(|| server_client(shared, &settings, remote_cancel.clone()))
            .transpose()?;
        let identity = match &server {
            Some(client) => format!("{model_id}|{}", client.identity()),
            None if requires_llama_runtime(model_id) => {
                format!("{model_id}|{}", settings.llama_backend)
            }
            None => model_id.to_string(),
        };
        let remote_token = is_remote(model_id).then_some(&remote_cancel);
        self.load_or_cached(identity, remote_token, || {
            let threads = std::thread::available_parallelism()
                .map(|n| n.get().clamp(2, 8))
                .unwrap_or(4);
            let paths = shared.library.paths();
            match server {
                Some(client) => Ok(Transcriber::with_server(
                    paths,
                    threads,
                    RemoteTranscription::from_settings(&settings).transcript_engine(),
                    Arc::new(ServerClient {
                        client,
                        remote_cancel: remote_cancel.clone(),
                    }),
                )),
                None => match lokalbot_speech::models::find(model_id) {
                    Some(model) if model.uses_llama_runtime() => {
                        if !lokalbot_speech::models::is_installed(paths, model) {
                            return Err(
                                SpeechError::NotInstalled(model.display_name.to_string()).into()
                            );
                        }
                        let (model_path, projector_path) =
                            lokalbot_speech::models::llama_paths(paths, model).ok_or_else(
                                || anyhow!("{} has no GGUF weights configured", model.display_name),
                            )?;
                        let client = QwenAsrClient::new(
                            shared.runtime.clone(),
                            model.id.to_string(),
                            model_path,
                            projector_path,
                        );
                        let backend = client.prepare()?;
                        Ok(Transcriber::with_local_server(
                            paths,
                            threads,
                            model,
                            Arc::new(LlamaQwenClient(client)),
                            max_concurrent(backend),
                        ))
                    }
                    _ => Transcriber::load(paths, model_id, threads),
                },
            }
        })
    }

    fn used(&self, transcriber: &Arc<Transcriber>) {
        if let Some(entry) = self.loaded.lock().as_mut()
            && Arc::ptr_eq(&entry.transcriber, transcriber)
        {
            entry.last_used = Instant::now();
        }
    }

    pub fn is_loaded(&self, model_id: &str) -> bool {
        self.loaded.try_lock().is_some_and(|loaded| {
            loaded
                .as_ref()
                .is_some_and(|l| l.model_id.split('|').next() == Some(model_id))
        })
    }

    pub fn set_voice_loaded(&self, loaded: bool) {
        self.voice_loaded.store(loaded, Ordering::Relaxed);
    }

    pub fn loaded_models(&self) -> Vec<(&'static str, String)> {
        let mut models = Vec::new();
        if let Some(loaded) = self.loaded.try_lock()
            && let Some(loaded) = loaded.as_ref()
            && let id = loaded.model_id.split('|').next().unwrap_or_default()
            && !is_remote(id)
            && !requires_llama_runtime(id)
        {
            models.push((
                "Speech recognition",
                loaded.transcriber.display_name().to_string(),
            ));
        }
        if self.voice_loaded.load(Ordering::Relaxed) {
            models.push(("Speech synthesis", "Kokoro 82M".to_string()));
        }
        models
    }

    pub fn dictation_prompt(&self, shared: &Shared, settings: &Settings) -> String {
        if !settings.auto_transcription_vocabulary
            || !accepts_vocabulary(&settings.transcription_model)
        {
            return settings.transcription_prompt.clone();
        }
        let meetings = shared.library.list_all_meetings().unwrap_or_default();
        let key = format!(
            "{}|{}|{:?}",
            chrono::Local::now().date_naive(),
            meetings.len(),
            meetings.iter().map(|m| m.started_at).max()
        );
        let mut cached = self.dictation_terms.lock();
        let terms = match cached.as_ref() {
            Some((cached_key, terms)) if *cached_key == key => terms.clone(),
            _ => {
                let terms =
                    lokalbot_core::vocabulary::terms(&lokalbot_core::vocabulary::recent_sources(
                        &meetings,
                        shared.library.paths(),
                        chrono::Utc::now(),
                    ));
                *cached = Some((key, terms.clone()));
                terms
            }
        };
        lokalbot_core::vocabulary::prompt(&settings.transcription_prompt, &terms)
    }

    pub fn release_if_idle(&self) {
        if let Some(mut loaded) = self.loaded.try_lock()
            && loaded.as_ref().is_some_and(|l| {
                Arc::strong_count(&l.transcriber) == 1 && l.last_used.elapsed() > IDLE_UNLOAD
            })
        {
            *loaded = None;
        }
    }
}

pub fn start_idle_release(cache: Arc<SpeechCache>, shared: Arc<Shared>) {
    std::thread::spawn(move || {
        while !shared.is_shutting_down() {
            std::thread::sleep(Duration::from_secs(30));
            cache.release_if_idle();
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::channel;

    use super::*;

    const MODEL: &str = lokalbot_speech::models::DEFAULT_TRANSCRIPTION_MODEL;

    struct NoWords;

    impl SpeechServer for NoWords {
        fn transcribe(
            &self,
            _samples: &[f32],
            _language: Option<&str>,
            _prompt: Option<&str>,
            _cancel: &AtomicBool,
        ) -> Result<String> {
            Ok(String::new())
        }
    }

    fn loaded() -> (tempfile::TempDir, Arc<Shared>) {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let settings = Settings::default();
        let identity = if requires_llama_runtime(MODEL) {
            format!("{MODEL}|{}", settings.llama_backend)
        } else {
            MODEL.into()
        };
        let shared = Shared::for_tests(library, settings, |_| {});
        let transcriber =
            Transcriber::with_server(shared.library.paths(), 1, "test".into(), Arc::new(NoWords));
        *shared.speech.loaded.lock() = Some(Loaded {
            model_id: identity,
            transcriber: Arc::new(transcriber),
            last_used: Instant::now(),
        });
        (dir, shared)
    }

    #[test]
    fn a_dictation_is_answered_while_a_meeting_pass_has_the_model() {
        let (_dir, shared) = loaded();
        let (started, pass_started) = channel();
        let (finish, finished) = channel::<()>();
        let pass = {
            let shared = shared.clone();
            std::thread::spawn(move || {
                shared.speech.with_in_background(&shared, MODEL, |_| {
                    started.send(()).unwrap();
                    let _ = finished.recv();
                    Ok(())
                })
            })
        };
        pass_started.recv().unwrap();

        let (answered, answer) = channel();
        {
            let shared = shared.clone();
            std::thread::spawn(move || {
                let text = shared.speech.with(&shared, MODEL, |_| Ok(7));
                let _ = answered.send(text.ok());
            });
        }
        let got = answer.recv_timeout(Duration::from_secs(5));
        finish.send(()).unwrap();
        pass.join().unwrap().unwrap();
        assert_eq!(got, Ok(Some(7)), "the dictation waited for the pass to end");
    }

    #[test]
    fn a_meeting_pass_stands_aside_until_the_dictation_has_its_text() {
        let (_dir, shared) = loaded();
        let (entered, dictating) = channel();
        let (release, released) = channel::<()>();
        let dictation = {
            let shared = shared.clone();
            std::thread::spawn(move || {
                shared.speech.with(&shared, MODEL, |_| {
                    entered.send(()).unwrap();
                    let _ = released.recv();
                    Ok(())
                })
            })
        };
        dictating.recv().unwrap();

        let resumed = Arc::new(AtomicBool::new(false));
        let pass = {
            let (shared, resumed) = (shared.clone(), resumed.clone());
            std::thread::spawn(move || {
                shared.speech.stand_aside();
                resumed.store(true, Ordering::SeqCst);
            })
        };
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            !resumed.load(Ordering::SeqCst),
            "the pass went on while the dictation was being transcribed"
        );
        release.send(()).unwrap();
        dictation.join().unwrap().unwrap();
        pass.join().unwrap();
        assert!(resumed.load(Ordering::SeqCst));
        shared.speech.stand_aside();
    }

    #[test]
    fn a_call_for_another_model_waits_for_the_pass_and_does_not_stop_it() {
        let (_dir, shared) = loaded();
        let (started, pass_started) = channel();
        let (go_on, told) = channel::<()>();
        let pass = {
            let shared = shared.clone();
            std::thread::spawn(move || {
                shared.speech.with_in_background(&shared, MODEL, |_| {
                    started.send(()).unwrap();
                    let _ = told.recv();
                    shared.speech.stand_aside();
                    Ok(())
                })
            })
        };
        pass_started.recv().unwrap();

        let (answered, answer) = channel();
        {
            let shared = shared.clone();
            std::thread::spawn(move || {
                let other = shared.speech.with(&shared, "parakeet-v3", |_| Ok(()));
                let _ = answered.send(other.is_err());
            });
        }
        assert!(
            answer.recv_timeout(Duration::from_millis(300)).is_err(),
            "the first model was dropped while the pass still used it"
        );
        go_on.send(()).unwrap();
        pass.join().unwrap().unwrap();
        assert_eq!(answer.recv_timeout(Duration::from_secs(5)), Ok(true));
    }

    #[test]
    fn cancel_and_evict_remote_trips_cancel_flag_and_drops_remote_entry() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let remote_id = lokalbot_core::remote_transcription::MODEL_ID;
        let settings = Settings {
            transcription_model: remote_id.into(),
            ..Default::default()
        };
        let shared = Shared::for_tests(library, settings, |_| {});
        let active_cancel = shared.speech.remote_cancel.lock().clone();
        let transcriber = Transcriber::with_server(
            shared.library.paths(),
            1,
            "remote".into(),
            Arc::new(NoWords),
        );
        *shared.speech.loaded.lock() = Some(Loaded {
            model_id: format!("{remote_id}|http://127.0.0.1:9999/v1/audio/transcriptions|w|k"),
            transcriber: Arc::new(transcriber),
            last_used: Instant::now(),
        });
        assert!(shared.speech.is_loaded(remote_id));
        shared.speech.cancel_and_evict_remote();
        assert!(active_cancel.load(Ordering::SeqCst));
        assert!(!shared.speech.is_loaded(remote_id));
        assert!(!shared.speech.remote_cancel.lock().load(Ordering::SeqCst));
    }

    #[test]
    fn stale_remote_cancel_cannot_be_installed_into_speech_cache_after_eviction() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let remote_id = lokalbot_core::remote_transcription::MODEL_ID;
        let settings = Settings {
            transcription_model: remote_id.into(),
            ..Default::default()
        };
        let shared = Shared::for_tests(library, settings, |_| {});
        let stale_cancel = shared.speech.remote_cancel.lock().clone();
        shared.speech.cancel_and_evict_remote();

        let transcriber = Arc::new(Transcriber::with_server(
            shared.library.paths(),
            1,
            "remote".into(),
            Arc::new(NoWords),
        ));
        let identity = format!("{remote_id}|http://127.0.0.1:9999/v1/audio/transcriptions|w|k");
        let err = {
            let mut loaded = shared.speech.loaded.lock();
            match shared.speech.install_loaded(
                &mut loaded,
                identity.clone(),
                transcriber.clone(),
                Some(&stale_cancel),
            ) {
                Ok(_) => panic!("stale remote_cancel must not install into SpeechCache"),
                Err(err) => err,
            }
        };
        assert!(matches!(
            err.downcast_ref::<SpeechError>(),
            Some(SpeechError::Cancelled)
        ));
        assert!(!shared.speech.is_loaded(remote_id));

        let fresh_cancel = shared.speech.remote_cancel.lock().clone();
        {
            let mut loaded = shared.speech.loaded.lock();
            shared
                .speech
                .install_loaded(&mut loaded, identity, transcriber, Some(&fresh_cancel))
                .unwrap();
        }
        assert!(shared.speech.is_loaded(remote_id));
    }

    #[test]
    fn server_client_maps_mid_flight_revocation_and_cancel_to_speech_cancelled() {
        let settings = Settings {
            transcription_model: lokalbot_core::remote_transcription::MODEL_ID.into(),
            remote_transcription_base_url: "http://127.0.0.1:9".into(),
            remote_transcription_model: "whisper-1".into(),
            approved_remote_transcription_origins: vec!["http://127.0.0.1:9".into()],
            ..Default::default()
        };
        let config = RemoteTranscription::from_settings(&settings);
        let remote_cancel = Arc::new(AtomicBool::new(false));
        let trip = remote_cancel.clone();
        let client = Client::new(&config, String::new())
            .unwrap()
            .with_consent_check(move || {
                trip.store(true, Ordering::SeqCst);
                Err("Remote transcription was turned off.".into())
            });
        let server = ServerClient {
            client,
            remote_cancel: remote_cancel.clone(),
        };
        let cancel = AtomicBool::new(false);
        let err = server
            .transcribe(&[0.0; 160], None, None, &cancel)
            .unwrap_err();
        assert!(matches!(
            err.downcast_ref::<SpeechError>(),
            Some(SpeechError::Cancelled)
        ));

        remote_cancel.store(false, Ordering::SeqCst);
        let timed_err = server
            .transcribe_timed(&[0.0; 160], None, None, &cancel)
            .unwrap_err();
        assert!(matches!(
            timed_err.downcast_ref::<SpeechError>(),
            Some(SpeechError::Cancelled)
        ));

        assert!(matches!(
            server
                .map_error(ServerError::Cancelled)
                .downcast_ref::<SpeechError>(),
            Some(SpeechError::Cancelled)
        ));
        remote_cancel.store(false, Ordering::SeqCst);
        let non_cancelled = server.map_error(ServerError::ConsentRevoked("origin denied".into()));
        assert!(non_cancelled.downcast_ref::<SpeechError>().is_none());
        assert!(non_cancelled.to_string().contains("origin denied"));
    }

    #[test]
    fn cancel_and_evict_remote_does_not_stall_during_blocking_load() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let shared = Shared::for_tests(library, Settings::default(), |_| {});
        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel::<()>();
        let loader = {
            let shared = shared.clone();
            std::thread::spawn(move || {
                shared
                    .speech
                    .load_or_cached("parakeet-v3".into(), None, || {
                        entered_tx.send(()).unwrap();
                        let _ = release_rx.recv();
                        Ok(Transcriber::with_server(
                            shared.library.paths(),
                            1,
                            "test".into(),
                            Arc::new(NoWords),
                        ))
                    })
            })
        };
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        let started = Instant::now();
        shared.speech.cancel_and_evict_remote();
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "cancel_and_evict_remote stalled for {:?}",
            started.elapsed()
        );

        release_tx.send(()).unwrap();
        assert!(loader.join().unwrap().is_ok());
        assert!(shared.speech.is_loaded("parakeet-v3"));
    }

    #[test]
    fn evict_drops_loaded_model_and_blocks_in_flight_load_install() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let shared = Shared::for_tests(library, Settings::default(), |_| {});
        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel::<()>();
        let loader = {
            let shared = shared.clone();
            std::thread::spawn(move || {
                shared.speech.load_or_cached(
                    lokalbot_speech::models::TINYASR_MODEL.into(),
                    None,
                    || {
                        entered_tx.send(()).unwrap();
                        let _ = release_rx.recv();
                        Ok(Transcriber::with_server(
                            shared.library.paths(),
                            1,
                            "tinyasr".into(),
                            Arc::new(NoWords),
                        ))
                    },
                )
            })
        };
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        shared
            .speech
            .evict_model(lokalbot_speech::models::TINYASR_MODEL);
        release_tx.send(()).unwrap();
        let err = match loader.join().unwrap() {
            Ok(_) => panic!("evicted in-flight load must not install"),
            Err(err) => err,
        };
        assert!(matches!(
            err.downcast_ref::<SpeechError>(),
            Some(SpeechError::Cancelled)
        ));
        assert!(
            !shared
                .speech
                .is_loaded(lokalbot_speech::models::TINYASR_MODEL)
        );
    }

    #[test]
    fn evict_llama_models_only_cancels_llama_backed_in_flight_loads() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let shared = Shared::for_tests(library, Settings::default(), |_| {});

        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel::<()>();
        let parakeet_loader = {
            let shared = shared.clone();
            std::thread::spawn(move || {
                shared
                    .speech
                    .load_or_cached("parakeet-v3".into(), None, || {
                        entered_tx.send(()).unwrap();
                        let _ = release_rx.recv();
                        Ok(Transcriber::with_server(
                            shared.library.paths(),
                            1,
                            "parakeet".into(),
                            Arc::new(NoWords),
                        ))
                    })
            })
        };
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        shared.speech.evict_llama_models();
        release_tx.send(()).unwrap();
        assert!(parakeet_loader.join().unwrap().is_ok());
        assert!(shared.speech.is_loaded("parakeet-v3"));

        let llama_id = lokalbot_speech::models::DEFAULT_TRANSCRIPTION_MODEL;
        assert!(requires_llama_runtime(llama_id));
        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel::<()>();
        let llama_loader = {
            let shared = shared.clone();
            let identity = format!("{llama_id}|cpu");
            std::thread::spawn(move || {
                shared.speech.load_or_cached(identity, None, || {
                    entered_tx.send(()).unwrap();
                    let _ = release_rx.recv();
                    Ok(Transcriber::with_server(
                        shared.library.paths(),
                        1,
                        "qwen".into(),
                        Arc::new(NoWords),
                    ))
                })
            })
        };
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        shared.speech.evict_llama_models();
        release_tx.send(()).unwrap();
        let err = match llama_loader.join().unwrap() {
            Ok(_) => panic!("llama-backed load must be cancelled when llama runtime is evicted"),
            Err(err) => err,
        };
        assert!(matches!(
            err.downcast_ref::<SpeechError>(),
            Some(SpeechError::Cancelled)
        ));
        assert!(!shared.speech.is_loaded(llama_id));
    }

    #[test]
    fn evict_model_ignores_unrelated_models_but_cancels_self_and_supporting_models() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let shared = Shared::for_tests(library, Settings::default(), |_| {});

        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel::<()>();
        let unrelated_loader = {
            let shared = shared.clone();
            std::thread::spawn(move || {
                shared
                    .speech
                    .load_or_cached("parakeet-v3".into(), None, || {
                        entered_tx.send(()).unwrap();
                        let _ = release_rx.recv();
                        Ok(Transcriber::with_server(
                            shared.library.paths(),
                            1,
                            "parakeet".into(),
                            Arc::new(NoWords),
                        ))
                    })
            })
        };
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        shared.speech.evict_model("whisper-large-v3-turbo");
        release_tx.send(()).unwrap();
        assert!(unrelated_loader.join().unwrap().is_ok());
        assert!(shared.speech.is_loaded("parakeet-v3"));

        shared.speech.evict_model("parakeet-v3");
        assert!(!shared.speech.is_loaded("parakeet-v3"));

        for evicted in ["parakeet-v3", lokalbot_speech::models::VAD_MODEL] {
            let (entered_tx, entered_rx) = channel();
            let (release_tx, release_rx) = channel::<()>();
            let loader = {
                let shared = shared.clone();
                std::thread::spawn(move || {
                    shared
                        .speech
                        .load_or_cached("parakeet-v3".into(), None, || {
                            entered_tx.send(()).unwrap();
                            let _ = release_rx.recv();
                            Ok(Transcriber::with_server(
                                shared.library.paths(),
                                1,
                                "parakeet".into(),
                                Arc::new(NoWords),
                            ))
                        })
                })
            };
            entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
            shared.speech.evict_model(evicted);
            release_tx.send(()).unwrap();
            let err = match loader.join().unwrap() {
                Ok(_) => panic!("evicting {evicted} must cancel in-flight parakeet-v3 load"),
                Err(err) => err,
            };
            assert!(matches!(
                err.downcast_ref::<SpeechError>(),
                Some(SpeechError::Cancelled)
            ));
            assert!(!shared.speech.is_loaded("parakeet-v3"));
        }
    }
}
