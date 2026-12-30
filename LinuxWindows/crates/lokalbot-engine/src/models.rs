use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context as _, Result, anyhow};
use parking_lot::{Condvar, Mutex};

use lokalbot_core::settings::SummarizerBackend;

use crate::{BackgroundItem, BackgroundKind, DownloadUpdate, EngineEvent, ModelStatus, Shared};

pub const RUNTIME_ID: &str = "llama-runtime";

#[derive(Default)]
struct RuntimeUpdateState {
    running: bool,
    recheck: bool,
}

#[derive(Clone)]
pub struct Models {
    shared: Arc<Shared>,
    active: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    active_changed: Arc<Condvar>,
    progress: Arc<Mutex<HashMap<String, f32>>>,
    runtime_update: Arc<Mutex<RuntimeUpdateState>>,
}

enum ModelRef {
    Gguf(&'static lokalbot_ai::catalog::ModelEntry),
    Speech(&'static lokalbot_speech::models::SpeechModel),
    TinyAsrPack(&'static lokalbot_speech::tinyasr_catalog::TinyAsrPack),
    Runtime,
    Ocr,
    OcrLanguages,
}

impl Models {
    pub fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            active: Arc::new(Mutex::new(HashMap::new())),
            active_changed: Arc::new(Condvar::new()),
            progress: Arc::new(Mutex::new(HashMap::new())),
            runtime_update: Arc::new(Mutex::new(RuntimeUpdateState::default())),
        }
    }

    fn resolve(id: &str) -> Option<ModelRef> {
        if id == RUNTIME_ID {
            return Some(ModelRef::Runtime);
        }
        if id == lokalbot_ai::ocr::OCR_MODEL_ID {
            return Some(ModelRef::Ocr);
        }
        if id == lokalbot_ai::ocr::OCR_LANGUAGES_ID {
            return Some(ModelRef::OcrLanguages);
        }
        if let Some(entry) = lokalbot_ai::catalog::entry(id) {
            return Some(ModelRef::Gguf(entry));
        }
        if let Some(pack) = lokalbot_speech::tinyasr_catalog::parse_pack_virtual_id(id)
            && pack.id != lokalbot_speech::tinyasr_catalog::TINYASR_DEFAULT_PACK
        {
            return Some(ModelRef::TinyAsrPack(pack));
        }
        lokalbot_speech::models::find(id).map(ModelRef::Speech)
    }

    pub fn is_installed(&self, id: &str) -> bool {
        let paths = self.shared.library.paths();
        match Self::resolve(id) {
            Some(ModelRef::Gguf(entry)) => lokalbot_ai::catalog::is_downloaded(paths, entry),
            Some(ModelRef::Speech(model)) => lokalbot_speech::models::is_installed(paths, model),
            Some(ModelRef::TinyAsrPack(pack)) => {
                lokalbot_speech::tinyasr_catalog::is_pack_installed(paths, pack)
            }
            Some(ModelRef::Runtime) => self.shared.runtime.usable_backend().is_some(),
            Some(ModelRef::Ocr) => lokalbot_ai::ocr::is_installed(paths),
            Some(ModelRef::OcrLanguages) => lokalbot_ai::ocr::status(paths)
                .download
                .is_none_or(|download| download.id != lokalbot_ai::ocr::OCR_LANGUAGES_ID),
            None => false,
        }
    }

    fn transcription_ids(settings: &lokalbot_core::Settings) -> Vec<String> {
        if lokalbot_speech::models::is_remote(&settings.transcription_model) {
            return Vec::new();
        }
        let mut ids = vec![settings.transcription_model.clone()];
        if lokalbot_speech::models::requires_llama_runtime(&settings.transcription_model) {
            ids.push(RUNTIME_ID.to_string());
        }
        if settings.transcription_model == lokalbot_speech::models::TINYASR_MODEL
            && let Some(pack) = lokalbot_speech::tinyasr_catalog::required_pack_for_language(
                &settings.transcription_language,
            )
        {
            ids.push(lokalbot_speech::tinyasr_catalog::pack_virtual_id(pack.id));
        }
        ids
    }

    pub fn transcription_server_blocked(&self) -> bool {
        let settings = self.shared.settings();
        lokalbot_speech::models::is_remote(&settings.transcription_model)
            && !lokalbot_core::remote_transcription::RemoteTranscription::from_settings(&settings)
                .is_ready()
    }

    pub fn meeting_requirements(&self, summarize: bool) -> Vec<String> {
        let settings = self.shared.settings();
        let mut ids = Self::transcription_ids(&settings);
        ids.extend(lokalbot_speech::models::supporting_ids(
            settings.multi_speaker_diarization,
        ));
        if summarize {
            ids.extend(self.think_requirements());
        }
        let mut seen = std::collections::HashSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        ids
    }

    pub fn think_requirements(&self) -> Vec<String> {
        let settings = self.shared.settings();
        match settings.summarizer_backend {
            SummarizerBackend::BuiltIn => {
                vec![settings.built_in_model_id.clone(), RUNTIME_ID.to_string()]
            }
            _ => Vec::new(),
        }
    }

    pub fn embedding_requirements(&self) -> Vec<String> {
        vec![
            lokalbot_ai::catalog::EMBEDDING_MODEL_ID.to_string(),
            RUNTIME_ID.to_string(),
        ]
    }

    pub fn screen_requirements(&self) -> Vec<String> {
        let settings = self.shared.settings();
        if settings.screen_context_capture_mode == lokalbot_core::ScreenContextMode::ActivityOnly {
            return Vec::new();
        }
        lokalbot_ai::ocr::status(self.shared.library.paths())
            .download
            .map(|download| download.id.to_string())
            .into_iter()
            .collect()
    }

    pub fn dictation_requirements(&self) -> Vec<String> {
        let settings = self.shared.settings();
        let mut ids = Self::transcription_ids(&settings);
        ids.extend(lokalbot_speech::models::supporting_ids(false));
        ids
    }

    pub fn is_downloading(&self, id: &str) -> bool {
        self.active.lock().contains_key(id)
    }

    #[cfg(test)]
    pub(crate) fn pretend_downloading(&self, id: &str) {
        self.active
            .lock()
            .insert(id.to_string(), Arc::new(AtomicBool::new(false)));
    }

    #[cfg(test)]
    pub(crate) fn finish_pretend_downloading(&self, id: &str) {
        self.active.lock().remove(id);
        self.active_changed.notify_all();
    }

    pub fn download_progress(&self, ids: &[String]) -> Option<Option<f32>> {
        let id = ids.iter().find(|id| self.is_downloading(id))?;
        Some(self.progress.lock().get(id).copied())
    }

    pub fn ensure_installed(&self, ids: &[String]) -> Result<()> {
        install_all(
            ids,
            |id| self.is_downloading(id),
            |id| self.is_installed(id),
            |id| self.download_blocking(id),
            || std::thread::sleep(std::time::Duration::from_millis(200)),
        )
    }

    pub fn missing(&self, ids: &[String]) -> Vec<String> {
        ids.iter()
            .filter(|id| !self.is_installed(id))
            .cloned()
            .collect()
    }

    pub fn publish_status(&self) {
        let settings = self.shared.settings();
        let mut installed: Vec<String> = lokalbot_ai::catalog::all_entries()
            .chain([
                &lokalbot_ai::catalog::LIVE_PROJECTOR,
                &lokalbot_ai::catalog::LIVE_QWEN4_PROJECTOR,
            ])
            .filter(|entry| lokalbot_ai::catalog::is_downloaded(self.shared.library.paths(), entry))
            .map(|entry| entry.id.to_string())
            .collect();
        installed.extend(
            lokalbot_speech::models::all()
                .iter()
                .filter(|model| {
                    lokalbot_speech::models::is_installed(self.shared.library.paths(), model)
                })
                .map(|model| model.id.to_string()),
        );
        installed.extend(
            lokalbot_speech::tinyasr_catalog::installed_packs(self.shared.library.paths())
                .into_iter()
                .filter(|pack| pack.id != lokalbot_speech::tinyasr_catalog::TINYASR_DEFAULT_PACK)
                .map(|pack| lokalbot_speech::tinyasr_catalog::pack_virtual_id(pack.id)),
        );
        let runtime_backend = self.shared.runtime.installed_backend();
        if self.shared.runtime.usable_backend().is_some() {
            installed.push(RUNTIME_ID.to_string());
        }
        let screen_text = lokalbot_ai::ocr::status(self.shared.library.paths());
        if lokalbot_ai::ocr::is_installed(self.shared.library.paths()) {
            installed.push(lokalbot_ai::ocr::OCR_MODEL_ID.to_string());
        }
        if lokalbot_ai::ocr::has_language_data(self.shared.library.paths()) {
            installed.push(lokalbot_ai::ocr::OCR_LANGUAGES_ID.to_string());
        }
        let ready = |ids: Vec<String>| ids.iter().all(|id| installed.contains(id));
        let status = ModelStatus {
            transcription_ready: ready(self.dictation_requirements())
                && !self.transcription_server_blocked(),
            think_ready: ready(self.think_requirements()),
            autocomplete_ready: match lokalbot_ai::autocomplete::server::route(&settings, None) {
                lokalbot_ai::autocomplete::server::Route::OnDevice => ready(vec![
                    settings.cotyping_built_in_model_id.clone(),
                    RUNTIME_ID.to_string(),
                ]),
                lokalbot_ai::autocomplete::server::Route::Server(_) => true,
                lokalbot_ai::autocomplete::server::Route::Unavailable(_) => false,
            },
            embeddings_ready: ready(self.embedding_requirements()),
            screen_text_ready: screen_text.is_ready(),
            screen_text,
            runtime_backend,
            runtime_needs_check: self.shared.runtime.runtime_needs_check(),
            runtime_storage: self.shared.runtime.storage(),
            installed,
        };
        self.shared.emit(EngineEvent::Models(status));
    }

    pub fn prepare_for_settings(&self) {
        let mut ids = self.meeting_requirements(true);
        if self.shared.settings().semantic_search_enabled {
            ids.extend(self.embedding_requirements());
        }
        ids.extend(self.screen_requirements());
        let mut seen = std::collections::HashSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        let missing = self.missing(&ids);
        if missing.is_empty() {
            self.shared
                .message("Everything this setup needs is already on this PC.");
            return;
        }
        let this = self.clone();
        std::thread::spawn(move || {
            for id in missing {
                if let Err(err) = this.download_blocking(&id) {
                    if !err.to_string().contains("cancelled") {
                        this.shared
                            .error(format!("Downloading {id} failed: {err:#}"));
                    }
                    break;
                }
            }
        });
    }

    pub fn download(&self, id: &str) {
        let this = self.clone();
        let id = id.to_string();
        std::thread::spawn(move || {
            if let Err(err) = this.download_blocking(&id)
                && !err.to_string().contains("cancelled")
            {
                this.shared
                    .error(format!("Downloading {id} failed: {err:#}"));
            }
        });
    }

    pub fn ensure(&self, ids: &[String], allow_download: bool) -> Result<bool> {
        let missing = self.missing(ids);
        if missing.is_empty() {
            return Ok(true);
        }
        if !allow_download {
            return Ok(false);
        }
        install_all(
            &missing,
            |id| self.is_downloading(id),
            |id| self.is_installed(id),
            |id| self.download_tracked(id, false),
            || std::thread::sleep(std::time::Duration::from_millis(200)),
        )?;
        Ok(true)
    }

    pub fn finish_runtime_update(&self) {
        if !self.shared.runtime.has_other_builds() && !self.shared.runtime.update_pending() {
            return;
        }
        {
            let mut state = self.runtime_update.lock();
            if state.running {
                state.recheck = true;
                return;
            }
            state.running = true;
            state.recheck = false;
        }
        let this = self.clone();
        let spawned = std::thread::Builder::new()
            .name("lokalbot-runtime-update".into())
            .spawn(move || {
                loop {
                    this.update_runtime();
                    let mut state = this.runtime_update.lock();
                    if state.recheck
                        && !this.shared.is_shutting_down()
                        && (this.shared.runtime.has_other_builds()
                            || this.shared.runtime.update_pending())
                    {
                        state.recheck = false;
                        continue;
                    }
                    state.running = false;
                    state.recheck = false;
                    break;
                }
            });
        if let Err(err) = spawned {
            let mut state = self.runtime_update.lock();
            state.running = false;
            state.recheck = false;
            log::warn!("could not start the llama.cpp update: {err}");
        }
    }

    pub fn runtime_updating(&self) -> bool {
        self.runtime_update.lock().running
    }

    fn update_runtime(&self) {
        let runtime = &self.shared.runtime;
        let pending = || runtime.update_pending() && !self.shared.is_shutting_down();
        retry_runtime_update(
            pending,
            || self.download_tracked(RUNTIME_ID, false),
            |delay| {
                let started = std::time::Instant::now();
                while started.elapsed() < delay && pending() {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                }
            },
        );
        if runtime.remove_other_builds() {
            self.shared.message(
                "LokalBot updated llama.cpp. Set up CUDA again in Settings → Models. \
                 Built-in models use Vulkan or CPU until then.",
            );
        }
        self.publish_status();
    }

    pub fn cancel(&self, id: &str) {
        if let Some(flag) = self.active.lock().get(id) {
            flag.store(true, Ordering::SeqCst);
        }
    }

    fn wait_until_not_downloading(&self, id: &str, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        let mut active = self.active.lock();
        while active.contains_key(id) {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return false;
            }
            self.active_changed.wait_for(&mut active, remaining);
        }
        true
    }

    pub fn delete(&self, id: &str) {
        self.cancel(id);
        if !self.wait_until_not_downloading(id, std::time::Duration::from_secs(10)) {
            log::warn!("delete {id}: timed out waiting for cancelled download to exit");
        }
        self.shared.runtime.stop_model(id);
        match Self::resolve(id) {
            Some(ModelRef::Speech(model)) => {
                if model.id == lokalbot_speech::models::KOKORO_MODEL {
                    self.shared.evict_speaker();
                } else {
                    self.shared.speech.evict_model(model.id);
                }
            }
            Some(ModelRef::TinyAsrPack(_)) => {
                self.shared
                    .speech
                    .evict_model(lokalbot_speech::models::TINYASR_MODEL);
            }
            Some(ModelRef::Runtime) => {
                self.shared.speech.evict_llama_models();
            }
            _ => {}
        }
        let paths = self.shared.library.paths().clone();
        let result = match Self::resolve(id) {
            Some(ModelRef::Gguf(entry)) => {
                lokalbot_ai::catalog::delete_model(&paths, entry).map_err(anyhow::Error::from)
            }
            Some(ModelRef::Speech(model)) => lokalbot_speech::models::uninstall(&paths, model),
            Some(ModelRef::TinyAsrPack(pack)) => {
                lokalbot_speech::tinyasr_catalog::uninstall_pack(&paths, pack)
            }
            Some(ModelRef::Runtime) => self.shared.runtime.uninstall(),
            Some(ModelRef::Ocr) => lokalbot_ai::ocr::delete(&paths).map_err(anyhow::Error::from),
            Some(ModelRef::OcrLanguages) => {
                lokalbot_ai::ocr::delete_languages(&paths).map_err(anyhow::Error::from)
            }
            None => Err(anyhow!("unknown model {id}")),
        };
        if let Err(err) = result {
            self.shared.error(format!("Removing {id} failed: {err:#}"));
        }
        self.publish_status();
    }

    fn download_blocking(&self, id: &str) -> Result<()> {
        self.download_tracked(id, true)
    }

    fn download_tracked(&self, id: &str, explicit: bool) -> Result<()> {
        struct ActiveGuard<'a> {
            models: &'a Models,
            id: &'a str,
        }
        impl Drop for ActiveGuard<'_> {
            fn drop(&mut self) {
                self.models.active.lock().remove(self.id);
                self.models.active_changed.notify_all();
                self.models.progress.lock().remove(self.id);
                self.models
                    .shared
                    .clear_background(&format!("download:{}", self.id));
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut active = self.active.lock();
            if active.contains_key(id) {
                return Ok(());
            }
            active.insert(id.to_string(), cancel.clone());
        }
        let _guard = ActiveGuard { models: self, id };
        let result = self.download_inner(id, &cancel, explicit);
        drop(_guard);
        let error = result.as_ref().err().map(|err| format!("{err:#}"));
        self.shared.emit(EngineEvent::Download(DownloadUpdate {
            id: id.to_string(),
            done_bytes: 0,
            total_bytes: 0,
            finished: result.is_ok(),
            error,
        }));
        self.publish_status();
        result
    }

    fn download_inner(&self, id: &str, cancel: &AtomicBool, explicit: bool) -> Result<()> {
        let paths = self.shared.library.paths().clone();
        let model = Self::resolve(id).with_context(|| format!("unknown model {id}"))?;
        let name = match &model {
            ModelRef::Gguf(entry) => entry.display_name.to_string(),
            ModelRef::Speech(model) => model.display_name.to_string(),
            ModelRef::TinyAsrPack(pack) => pack.display_name.to_string(),
            ModelRef::Runtime => "the llama.cpp runtime".to_string(),
            ModelRef::Ocr => lokalbot_ai::ocr::OCR_DISPLAY_NAME.to_string(),
            ModelRef::OcrLanguages => lokalbot_ai::ocr::OCR_LANGUAGES_DISPLAY_NAME.to_string(),
        };
        let shared = self.shared.clone();
        let id_owned = id.to_string();
        let share = self.progress.clone();
        let mut last_emit = std::time::Instant::now() - std::time::Duration::from_secs(1);
        let mut progress = move |done: u64, total: u64| {
            if last_emit.elapsed() < std::time::Duration::from_millis(250) && done < total {
                return;
            }
            last_emit = std::time::Instant::now();
            let fraction = if total > 0 {
                done as f32 / total as f32
            } else {
                0.0
            };
            share.lock().insert(id_owned.clone(), fraction);
            shared.set_background(BackgroundItem {
                id: format!("download:{id_owned}"),
                kind: BackgroundKind::Download,
                title: format!("Downloading {name}"),
                detail: format!("{:.0}%", fraction * 100.0),
                progress: Some(fraction),
            });
            shared.emit(EngineEvent::Download(DownloadUpdate {
                id: id_owned.clone(),
                done_bytes: done,
                total_bytes: total,
                finished: false,
                error: None,
            }));
        };
        match model {
            ModelRef::Gguf(entry) => {
                lokalbot_ai::catalog::download_model(&paths, entry, cancel, &mut progress)
            }
            ModelRef::Speech(model) => {
                let items = lokalbot_speech::models::downloads(&paths, model);
                let specs: Vec<lokalbot_ai::download::DownloadSpec> = items
                    .iter()
                    .map(|item| lokalbot_ai::download::DownloadSpec {
                        url: item.url.clone(),
                        sha256: item.sha256.clone(),
                        size: item.size,
                        dest: item.dest.clone(),
                    })
                    .collect();
                for spec in &specs {
                    if let Some(parent) = spec.dest.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                }
                lokalbot_ai::download::download_all(&specs, cancel, &mut progress)?;
                for item in &items {
                    if item.archive {
                        let target = lokalbot_speech::models::model_dir(&paths, model);
                        lokalbot_ai::download::extract_archive(&item.dest, &target)?;
                        let _ = std::fs::remove_file(&item.dest);
                    }
                }
                lokalbot_speech::models::finish_install(&paths, model)
            }
            ModelRef::TinyAsrPack(pack) => {
                let item = lokalbot_speech::tinyasr_catalog::pack_download(&paths, pack);
                if let Some(parent) = item.dest.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let specs = [lokalbot_ai::download::DownloadSpec {
                    url: item.url,
                    sha256: item.sha256,
                    size: item.size,
                    dest: item.dest,
                }];
                lokalbot_ai::download::download_all(&specs, cancel, &mut progress)?;
                lokalbot_speech::tinyasr_catalog::finish_pack_install(&paths, pack)
            }
            ModelRef::Runtime => {
                let settings = self.shared.settings();
                let runtime = &self.shared.runtime;
                if explicit {
                    runtime.ensure_runtime(&settings, cancel, &mut progress)
                } else {
                    runtime.install_for_built_in_models(&settings, cancel, &mut progress)
                }
            }
            ModelRef::Ocr => lokalbot_ai::ocr::download(&paths, cancel, &mut progress),
            ModelRef::OcrLanguages => {
                lokalbot_ai::ocr::download_languages(&paths, cancel, &mut progress)
            }
        }
    }
}

fn install_all(
    ids: &[String],
    downloading: impl Fn(&str) -> bool,
    installed: impl Fn(&str) -> bool,
    download: impl Fn(&str) -> Result<()>,
    wait: impl Fn(),
) -> Result<()> {
    for id in ids {
        while downloading(id) {
            wait();
        }
        if !installed(id) {
            download(id)?;
        }
        if !installed(id) {
            return Err(anyhow!("{id} is not installed"));
        }
    }
    Ok(())
}

fn runtime_update_delay(failures: u32) -> std::time::Duration {
    std::time::Duration::from_secs(match failures {
        0 | 1 => 60,
        2 => 5 * 60,
        3 => 15 * 60,
        _ => 60 * 60,
    })
}

fn retry_runtime_update(
    pending: impl Fn() -> bool,
    mut fetch: impl FnMut() -> Result<()>,
    mut wait: impl FnMut(std::time::Duration),
) {
    let mut failures = 0;
    while pending() {
        match fetch() {
            Ok(()) => return,
            Err(err) if format!("{err:#}").contains("cancelled") => return,
            Err(err) => log::warn!("updating the llama.cpp runtime failed: {err:#}"),
        }
        failures += 1;
        wait(runtime_update_delay(failures));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    fn ids(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn a_failed_runtime_update_is_tried_again_later() {
        let attempts = Cell::new(0);
        let mut waits = Vec::new();
        retry_runtime_update(
            || true,
            || {
                attempts.set(attempts.get() + 1);
                if attempts.get() < 5 {
                    Err(anyhow!("network unreachable"))
                } else {
                    Ok(())
                }
            },
            |delay| waits.push(delay.as_secs()),
        );
        assert_eq!(attempts.get(), 5);
        assert_eq!(waits, [60, 300, 900, 3600]);
    }

    #[test]
    fn cancelling_a_runtime_update_ends_it_for_this_launch() {
        let attempts = Cell::new(0);
        retry_runtime_update(
            || true,
            || {
                attempts.set(attempts.get() + 1);
                Err(anyhow!("download cancelled"))
            },
            |_| panic!("waited after a cancel"),
        );
        assert_eq!(attempts.get(), 1);
    }

    #[test]
    fn a_runtime_update_stops_once_nothing_is_pending() {
        let attempts = Cell::new(0);
        retry_runtime_update(
            || attempts.get() < 2,
            || {
                attempts.set(attempts.get() + 1);
                Err(anyhow!("network unreachable"))
            },
            |_| {},
        );
        assert_eq!(attempts.get(), 2, "someone set it up meanwhile, or quit");
    }

    #[cfg(unix)]
    fn updated_library(
        backend: &str,
        older: &str,
    ) -> (
        tempfile::TempDir,
        Models,
        std::path::PathBuf,
        Arc<Mutex<Vec<EngineEvent>>>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let settings = lokalbot_core::Settings {
            llama_backend: backend.into(),
            ..Default::default()
        };
        let root = library.paths().runtimes_dir().join("llama-cpp");
        let folder = root.join(older);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("install.json"), b"{}").unwrap();
        std::fs::write(
            root.join("backend.json"),
            br#"{"build":"b11669","backend":"cpu"}"#,
        )
        .unwrap();

        let asset = lokalbot_ai::runtime::asset(lokalbot_ai::runtime::LlamaBackend::Cpu).unwrap();
        let downloads = root.join(".downloads");
        std::fs::create_dir_all(&downloads).unwrap();
        let archive = downloads.join(asset.name);
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            std::fs::File::create(&archive).unwrap(),
            flate2::Compression::fast(),
        ));
        let script = b"#!/bin/sh\necho 'version: test'\n";
        let mut header = tar::Header::new_gnu();
        header.set_size(script.len() as u64);
        header.set_mode(0o755);
        builder
            .append_data(&mut header, "upstream/llama-server", script.as_slice())
            .unwrap();
        let file = builder.into_inner().unwrap().finish().unwrap();
        file.set_len(asset.size).unwrap();
        lokalbot_ai::download::write_sidecar(&archive, asset.sha256).unwrap();

        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let shared = Shared::for_tests(library, settings, move |event| seen.lock().push(event));
        (dir, Models::new(shared), folder, events)
    }

    #[cfg(unix)]
    fn wait_for_update(models: &Models) {
        let started = std::time::Instant::now();
        while models.runtime_updating() {
            assert!(started.elapsed().as_secs() < 60, "the update never ended");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    fn messages(events: &Mutex<Vec<EngineEvent>>) -> Vec<String> {
        events
            .lock()
            .iter()
            .filter_map(|event| match event {
                EngineEvent::Message { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    #[cfg(unix)]
    fn launching_after_an_update_brings_the_runtime_back() {
        let (_dir, models, older, events) = updated_library("auto", "b11669-ubuntu-x64");
        assert!(!models.is_installed(RUNTIME_ID));

        models.finish_runtime_update();
        wait_for_update(&models);

        assert!(models.is_installed(RUNTIME_ID));
        assert!(!older.exists());
        assert!(!models.shared.runtime.has_other_builds());
        assert_eq!(messages(&events), Vec::<String>::new());
    }

    #[test]
    #[cfg(unix)]
    fn an_update_tells_someone_on_cuda_to_set_it_up_again() {
        let (_dir, models, older, events) = updated_library("cuda", "b11669-ubuntu-cuda-13.4-x64");

        models.finish_runtime_update();
        wait_for_update(&models);

        assert!(models.is_installed(RUNTIME_ID), "built-in models work");
        assert_eq!(models.shared.runtime.installed_backend(), None);
        assert!(!older.exists());
        let told = messages(&events);
        assert_eq!(told.len(), 1, "{told:?}");
        assert!(told[0].contains("Set up CUDA again"), "{told:?}");
    }

    #[test]
    #[cfg(unix)]
    fn background_work_never_starts_a_cuda_download() {
        let (_dir, models, _older, _events) = updated_library("cuda", "b11669-ubuntu-x64");

        assert!(models.ensure(&ids(&[RUNTIME_ID]), true).unwrap());

        assert!(models.is_installed(RUNTIME_ID));
        assert_eq!(models.shared.runtime.installed_backend(), None);
    }

    #[test]
    #[cfg(unix)]
    fn ensure_waits_for_a_download_someone_else_started() {
        let (_dir, models, _older, _events) = updated_library("auto", "b11669-ubuntu-x64");
        models.pretend_downloading(RUNTIME_ID);
        let other = {
            let models = models.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(300));
                models.active.lock().remove(RUNTIME_ID);
            })
        };

        assert!(models.ensure(&ids(&[RUNTIME_ID]), true).unwrap());

        assert!(models.is_installed(RUNTIME_ID));
        other.join().unwrap();
    }

    #[test]
    fn deleting_a_model_removes_its_digest_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let shared = Shared::for_tests(library, Default::default(), |_| {});
        let entry = lokalbot_ai::catalog::all_entries().next().unwrap();
        let path = lokalbot_ai::catalog::model_path(shared.library.paths(), entry);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"GGUF").unwrap();
        lokalbot_ai::download::write_sidecar(&path, entry.sha256).unwrap();
        let sidecar = lokalbot_ai::download::sidecar_path(&path);
        assert!(sidecar.exists());

        Models::new(shared).delete(entry.id);

        assert!(!path.exists());
        assert!(!sidecar.exists());
    }

    #[test]
    fn nothing_starts_at_launch_without_an_older_runtime() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let shared = Shared::for_tests(library, Default::default(), |_| {});
        let models = Models::new(shared);
        models.finish_runtime_update();
        assert!(!models.runtime_updating());
    }

    #[test]
    #[cfg(unix)]
    fn backend_change_while_worker_is_running_sets_recheck() {
        let (_dir, models, _older, _events) = updated_library("auto", "b11669-ubuntu-x64");
        {
            let mut state = models.runtime_update.lock();
            state.running = true;
            state.recheck = false;
        }
        models.finish_runtime_update();
        let state = models.runtime_update.lock();
        assert!(state.running);
        assert!(state.recheck);
    }

    #[test]
    fn a_missing_model_downloads_and_an_installed_one_does_not() {
        let installed = RefCell::new(vec!["vad".to_string()]);
        let downloads = RefCell::new(Vec::new());
        install_all(
            &ids(&["vad", "asr"]),
            |_| false,
            |id| installed.borrow().iter().any(|known| known == id),
            |id| {
                downloads.borrow_mut().push(id.to_string());
                installed.borrow_mut().push(id.to_string());
                Ok(())
            },
            || {},
        )
        .unwrap();
        assert_eq!(*downloads.borrow(), ["asr"]);
    }

    #[test]
    fn a_download_already_running_is_waited_for_not_repeated() {
        let waits = Cell::new(0);
        install_all(
            &ids(&["asr"]),
            |_| waits.get() < 3,
            |_| waits.get() >= 3,
            |_| panic!("the running download finishes it"),
            || waits.set(waits.get() + 1),
        )
        .unwrap();
        assert_eq!(waits.get(), 3);
    }

    #[test]
    fn a_failed_or_empty_download_is_an_error() {
        let failed = install_all(
            &ids(&["asr"]),
            |_| false,
            |_| false,
            |_| Err(anyhow!("no network")),
            || {},
        );
        assert_eq!(failed.unwrap_err().to_string(), "no network");
        let empty = install_all(&ids(&["asr"]), |_| false, |_| false, |_| Ok(()), || {});
        assert_eq!(empty.unwrap_err().to_string(), "asr is not installed");
    }

    #[test]
    fn tinyasr_publish_status_omits_bundled_default_pack_and_blocks_its_deletion() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let shared = Shared::for_tests(library, Default::default(), move |event| {
            seen.lock().push(event);
        });
        let paths = shared.library.paths().clone();

        let base_model =
            lokalbot_speech::models::find(lokalbot_speech::models::TINYASR_MODEL).unwrap();
        for file in base_model.files {
            let unpacked = lokalbot_speech::tinyasr_catalog::installed_path(file);
            let target = lokalbot_speech::models::model_file(&paths, base_model, unpacked);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(&target, b"synthetic-base").unwrap();
        }
        lokalbot_speech::models::finish_install(&paths, base_model).unwrap();

        let extra_pack = lokalbot_speech::tinyasr_catalog::find_pack("fr-de").unwrap();
        let extra_path = lokalbot_speech::tinyasr_catalog::pack_unpacked_path(&paths, extra_pack);
        std::fs::create_dir_all(extra_path.parent().unwrap()).unwrap();
        std::fs::write(&extra_path, b"synthetic-fr-de").unwrap();
        lokalbot_speech::tinyasr_catalog::finish_pack_install(&paths, extra_pack).unwrap();

        let models = Models::new(shared);
        models.publish_status();
        let installed = events
            .lock()
            .iter()
            .rev()
            .find_map(|event| match event {
                EngineEvent::Models(status) => Some(status.installed.clone()),
                _ => None,
            })
            .unwrap();
        assert!(installed.iter().any(|id| id == "tinyasr"));
        assert!(installed.iter().any(|id| id == "tinyasr-pack:fr-de"));
        assert!(!installed.iter().any(|id| id == "tinyasr-pack:en-ru-uk"));

        let default_pack = lokalbot_speech::tinyasr_catalog::default_pack();
        let default_unpacked =
            lokalbot_speech::tinyasr_catalog::pack_unpacked_path(&paths, default_pack);
        models.delete("tinyasr-pack:en-ru-uk");
        assert!(default_unpacked.is_file());
        assert!(models.is_installed("tinyasr"));
    }

    #[test]
    fn delete_awaits_cancelled_download_and_evicts_cached_speaker_and_speech() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let shared = Shared::for_tests(library, Default::default(), |_| {});
        let speaker_evicted = Arc::new(AtomicBool::new(false));
        let speaker_evicted_flag = speaker_evicted.clone();
        *shared.speaker_evict.lock() = Some(Arc::new(move || {
            speaker_evicted_flag.store(true, Ordering::SeqCst);
        }));

        let kokoro = lokalbot_speech::models::find(lokalbot_speech::models::KOKORO_MODEL).unwrap();
        let kokoro_dir = lokalbot_speech::models::model_dir(shared.library.paths(), kokoro);
        std::fs::create_dir_all(&kokoro_dir).unwrap();
        let marker = kokoro_dir.join("dummy.onnx");
        std::fs::write(&marker, b"onnx").unwrap();

        let models = Models::new(shared.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        models
            .active
            .lock()
            .insert(kokoro.id.to_string(), cancel.clone());
        let downloader = {
            let models = models.clone();
            let dir_copy = kokoro_dir.clone();
            std::thread::spawn(move || {
                while !cancel.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
                std::fs::write(dir_copy.join("late.part"), b"x").unwrap();
                models.finish_pretend_downloading(kokoro.id);
            })
        };

        models.delete(kokoro.id);
        downloader.join().unwrap();

        assert!(speaker_evicted.load(Ordering::SeqCst));
        assert!(
            !kokoro_dir.exists(),
            "delete ran before cancelled download finished"
        );
        assert!(!models.is_downloading(kokoro.id));
    }
}
