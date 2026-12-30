// Contains code ported from Cotabby (https://github.com/FuJacob/cotabby),
// copyright the Cotabby authors, under the GNU AGPL v3.0
// (LICENSES/AGPL-3.0.txt). Modified for LokalBot since 23 June 2026.
// See THIRD_PARTY_NOTICES.md.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use parking_lot::Mutex;

use lokalbot_ai::autocomplete::learning::{self, AcceptedBatch, LearningStore, Place};
use lokalbot_ai::autocomplete::memory::{self, Lookup, MemoryGuard, Policy, Query, Selection};
use lokalbot_ai::autocomplete::server::{self, Route, ServerMemory, ServerProblem};
use lokalbot_ai::autocomplete::surface::SurfaceClass;
use lokalbot_ai::autocomplete::typo::{SpellSource, Speller, TypoDecision};
use lokalbot_ai::autocomplete::window_text::{self, Capture, Frame, Snapshot, Ticket};
use lokalbot_ai::autocomplete::{
    self as ac, Completer, Completion, Extras, Personalization, PickerItem, Reconciled, Request,
    Sampling, Session, SuggestionKind, clipboard, debounce, emoji, macros, seam, session, synonyms,
};
use lokalbot_ai::catalog::{self, ModelKind};
use lokalbot_core::cotyping_stats::{self, CotypingStats, UsageHistory};
use lokalbot_core::settings::CotypingBackend;
use lokalbot_core::{Library, Settings};
use lokalbot_platform::autocomplete::clipboard::ClipboardReader;
use lokalbot_platform::autocomplete::policy::ReadPolicy;
use lokalbot_platform::autocomplete::spell::SpellChecker;
use lokalbot_platform::privacy::SELF_APP_ID;

use crate::autocomplete_measure::Measures;
use crate::autocomplete_window_text::{WindowRead, WindowReader, WindowRequest};
use crate::models::{Models, RUNTIME_ID};
use crate::{
    AutocompleteCommand, AutocompleteLearning, AutocompleteMeasures, AutocompleteUpdate,
    EngineEvent, FieldContext, Shared,
};

const IDLE_SUGGESTION_LIFETIME: Duration = Duration::from_secs(60);

pub(crate) trait Host: Send + Sync + 'static {
    fn settings(&self) -> Settings;
    fn emit(&self, update: AutocompleteUpdate);
    fn recording(&self) -> bool;
    fn ready(&self, settings: &Settings) -> bool;
    fn server_running(&self) -> bool;
    fn run(&self, job: &JobKind, settings: &Settings, cancel: &AtomicBool) -> Outcome;
    fn stop_server(&self);
    fn memory(&self, query: &Query, policy: Policy) -> Lookup;
    fn prefills(&self, _settings: &Settings) -> bool {
        true
    }
    fn clipboard(&self) -> Option<clipboard::Snapshot> {
        None
    }
    fn forget_clipboard(&self) {}
    fn speller(&self) -> Option<Arc<Speller>> {
        None
    }
    fn window_text_ready(&self) -> bool {
        false
    }
    fn read_window(&self, _request: &WindowRequest) -> Option<WindowRead> {
        None
    }
    fn forget_window(&self, _unload: bool) {}
    fn open_learning(&self) -> LearningOpen {
        LearningOpen::Loaded(learning::Snapshot::default())
    }
    fn save_learning(&self, _snapshot: learning::Snapshot, done: Box<dyn FnOnce(bool) + Send>) {
        done(true);
    }
    fn forget_learning(&self, done: Box<dyn FnOnce(bool) + Send>) {
        done(true);
    }
    fn prune_learning_file(
        &self,
        _now: chrono::DateTime<chrono::Utc>,
        done: Box<dyn FnOnce(anyhow::Result<bool>) + Send>,
    ) {
        done(Ok(false));
    }
    fn save_pruned_learning(
        &self,
        _snapshot: learning::Snapshot,
        done: Box<dyn FnOnce(anyhow::Result<bool>) + Send>,
    ) {
        done(Ok(false));
    }
    fn load_measures(&self) -> (CotypingStats, UsageHistory) {
        Default::default()
    }
    fn save_measures(&self, _stats: CotypingStats, _usage: Option<UsageHistory>) {}
    fn remove_measures(&self, _stats: bool, _usage: bool) {}
    fn flush(&self) {}
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LearningOpen {
    Loaded(learning::Snapshot),
    Blocked(String),
}

enum Write {
    Stats(CotypingStats),
    Usage(UsageHistory),
    RemoveStats,
    RemoveUsage,
    Learning {
        snapshot: learning::Snapshot,
        done: Box<dyn FnOnce(bool) + Send>,
    },
    PruneLearningFile {
        now: chrono::DateTime<chrono::Utc>,
        done: Box<dyn FnOnce(anyhow::Result<bool>) + Send>,
    },
    PruneLearningSnapshot {
        snapshot: learning::Snapshot,
        done: Box<dyn FnOnce(anyhow::Result<bool>) + Send>,
    },
    ForgetLearning(Box<dyn FnOnce(bool) + Send>),
    Flush(Sender<()>),
}

fn start_writer(shared: Arc<Shared>) -> Option<Sender<Write>> {
    let root = shared.library.paths().root().to_path_buf();
    start_writer_with(
        root,
        move || {
            shared.emit(EngineEvent::Autocomplete(AutocompleteUpdate::Learning(
                AutocompleteLearning {
                    problem: Some(learning_blocked_message()),
                    ..AutocompleteLearning::default()
                },
            )));
        },
        crate::secrets::cotyping_learning_key,
    )
}

fn start_writer_with(
    root: std::path::PathBuf,
    on_learning_error: impl Fn() + Send + 'static,
    learning_key: impl Fn(bool) -> anyhow::Result<[u8; 32]> + Send + 'static,
) -> Option<Sender<Write>> {
    let (writes, receiver) = unbounded::<Write>();
    std::thread::Builder::new()
        .name("lokalbot-autocomplete-store".into())
        .spawn(move || {
            let mut learning_failed = false;
            while let Ok(write) = receiver.recv() {
                let result = match write {
                    Write::Stats(stats) => cotyping_stats::save_stats(&root, &stats),
                    Write::Usage(usage) => cotyping_stats::save_usage(&root, &usage),
                    Write::RemoveStats => {
                        cotyping_stats::remove_stats(&root).map_err(anyhow::Error::from)
                    }
                    Write::RemoveUsage => {
                        cotyping_stats::remove_usage(&root).map_err(anyhow::Error::from)
                    }
                    Write::Learning { snapshot, done } => {
                        if learning_failed {
                            done(false);
                            continue;
                        }
                        let saved =
                            save_learning_file_with(&root, &snapshot, || learning_key(true));
                        if let Err(err) = &saved {
                            learning_failed = true;
                            log::warn!("autocomplete: could not save learned examples: {err:#}");
                            on_learning_error();
                        }
                        done(saved.is_ok());
                        saved
                    }
                    Write::PruneLearningFile { now, done } => {
                        let now = now.max(chrono::Utc::now());
                        done(prune_learning_file(&root, now, || learning_key(false)));
                        continue;
                    }
                    Write::PruneLearningSnapshot { snapshot, done } => {
                        done(
                            save_learning_file_with(&root, &snapshot, || learning_key(false))
                                .map(|()| true),
                        );
                        continue;
                    }
                    Write::ForgetLearning(done) => {
                        let path = root.join(learning::FILE_NAME);
                        let removed = !matches!(
                            std::fs::remove_file(&path),
                            Err(err) if err.kind() != std::io::ErrorKind::NotFound
                        );
                        if removed {
                            learning_failed = false;
                        }
                        done(removed);
                        continue;
                    }
                    Write::Flush(done) => {
                        let _ = done.send(());
                        continue;
                    }
                };
                if let Err(err) = result {
                    log::warn!("autocomplete: could not save: {err:#}");
                }
            }
        })
        .map_err(|err| log::warn!("could not start autocomplete's store: {err}"))
        .ok()?;
    Some(writes)
}

fn save_learning_file_with(
    root: &std::path::Path,
    snapshot: &learning::Snapshot,
    key_source: impl FnOnce() -> anyhow::Result<[u8; 32]>,
) -> anyhow::Result<()> {
    let path = root.join(learning::FILE_NAME);
    if snapshot.examples.is_empty() && snapshot.personalization.is_empty() {
        match std::fs::remove_file(&path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
            _ => return Ok(()),
        }
    }
    let key = key_source()?;
    let sealed = lokalbot_core::screen::seal_image(&key, &serde_json::to_vec(snapshot)?)?;
    lokalbot_core::library::write_atomic(&path, &sealed)?;
    Ok(())
}

pub(crate) fn prune_learning_file(
    root: &std::path::Path,
    now: chrono::DateTime<chrono::Utc>,
    key_source: impl FnOnce() -> anyhow::Result<[u8; 32]>,
) -> anyhow::Result<bool> {
    let now = now.max(chrono::Utc::now());
    let path = root.join(learning::FILE_NAME);
    if !path.exists() {
        return Ok(false);
    }
    let sealed = std::fs::read(&path)?;
    let key = key_source()?;
    let plain = lokalbot_core::screen::open_image(&key, &sealed)?;
    let snapshot: learning::Snapshot = serde_json::from_slice(&plain)?;
    let mut store = LearningStore::new();
    store.merge_loaded(snapshot.clone(), now);
    let updated = store.snapshot();
    if updated == snapshot {
        return Ok(false);
    }
    save_learning_file_with(root, &updated, || Ok(key))?;
    Ok(true)
}

fn learning_blocked_message() -> String {
    lokalbot_i18n::tr(
        "Learned text can't be opened here, so it is left as it is and new learning stays in memory until LokalBot quits.",
    )
    .to_string()
}

fn open_learning_file(root: &std::path::Path) -> LearningOpen {
    let path = root.join(learning::FILE_NAME);
    let sealed = match std::fs::read(&path) {
        Ok(sealed) => sealed,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return LearningOpen::Loaded(learning::Snapshot::default());
        }
        Err(_) => return LearningOpen::Blocked(learning_blocked_message()),
    };
    open_sealed_learning(&sealed, crate::secrets::cotyping_learning_key(false).ok())
}

fn open_sealed_learning(sealed: &[u8], key: Option<[u8; 32]>) -> LearningOpen {
    let opened = key
        .and_then(|key| lokalbot_core::screen::open_image(&key, sealed).ok())
        .and_then(|plain| serde_json::from_slice::<learning::Snapshot>(&plain).ok());
    match opened {
        Some(snapshot) => LearningOpen::Loaded(snapshot),
        None => LearningOpen::Blocked(learning_blocked_message()),
    }
}

struct SystemSpelling(SpellChecker);

impl SpellSource for SystemSpelling {
    fn languages(&self) -> Vec<String> {
        self.0.languages()
    }

    fn is_typo(&self, word: &str) -> bool {
        self.0.is_typo(word)
    }

    fn guesses(&self, word: &str) -> Vec<String> {
        self.0.guesses(word)
    }

    fn is_completable_prefix(&self, word: &str) -> bool {
        self.0.is_completable_prefix(word)
    }
}

struct EngineHost {
    shared: Arc<Shared>,
    models: Models,
    failing: Mutex<bool>,
    writes: Option<Sender<Write>>,
    clipboard: Mutex<ClipboardReader>,
    speller: Mutex<Option<Arc<Speller>>>,
    window: Mutex<WindowReader>,
    server_memory: ServerMemory,
    server_problem: Mutex<Option<ServerProblem>>,
}

impl Host for EngineHost {
    fn settings(&self) -> Settings {
        self.shared.settings()
    }

    fn emit(&self, update: AutocompleteUpdate) {
        match update {
            AutocompleteUpdate::Suggestion { .. } => self
                .shared
                .autocomplete_visible
                .store(true, Ordering::Relaxed),
            AutocompleteUpdate::Clear => self
                .shared
                .autocomplete_visible
                .store(false, Ordering::Relaxed),
            _ => {}
        }
        self.shared.emit(EngineEvent::Autocomplete(update));
    }

    fn recording(&self) -> bool {
        self.shared.recording_active.load(Ordering::Relaxed)
    }

    fn ready(&self, settings: &Settings) -> bool {
        match server::route(settings, None) {
            Route::Server(_) => true,
            Route::Unavailable(_) => false,
            Route::OnDevice => model_entry(settings).is_some_and(|entry| {
                self.models.is_installed(entry.id) && self.models.is_installed(RUNTIME_ID)
            }),
        }
    }

    fn server_running(&self) -> bool {
        if self.shared.settings().cotyping_backend != CotypingBackend::OnDevice {
            return true;
        }
        self.shared
            .runtime
            .server(lokalbot_ai::runtime::Role::Autocomplete)
            .status()
            .running
    }

    fn prefills(&self, settings: &Settings) -> bool {
        settings.cotyping_backend == CotypingBackend::OnDevice
    }

    fn clipboard(&self) -> Option<clipboard::Snapshot> {
        let read = self.clipboard.lock().read()?;
        Some(clipboard::Snapshot {
            count: read.change_count,
            text: read.text,
        })
    }

    fn forget_clipboard(&self) {
        self.clipboard.lock().forget();
    }

    fn speller(&self) -> Option<Arc<Speller>> {
        let mut speller = self.speller.lock();
        Some(
            speller
                .get_or_insert_with(|| {
                    Arc::new(Speller::new(Arc::new(
                        SystemSpelling(SpellChecker::start()),
                    )))
                })
                .clone(),
        )
    }

    fn window_text_ready(&self) -> bool {
        lokalbot_ai::ocr::is_ready(self.shared.library.paths())
    }

    fn read_window(&self, request: &WindowRequest) -> Option<WindowRead> {
        self.window
            .lock()
            .read(self.shared.library.paths(), request)
    }

    fn forget_window(&self, unload: bool) {
        let mut window = self.window.lock();
        if unload {
            window.unload();
            *self.speller.lock() = None;
        } else {
            window.forget();
        }
    }

    fn open_learning(&self) -> LearningOpen {
        open_learning_file(self.shared.library.paths().root())
    }

    fn save_learning(&self, snapshot: learning::Snapshot, done: Box<dyn FnOnce(bool) + Send>) {
        match &self.writes {
            Some(writes) => {
                if let Err(err) = writes.send(Write::Learning { snapshot, done })
                    && let Write::Learning { done, .. } = err.0
                {
                    done(false);
                }
            }
            None => done(false),
        }
    }

    fn forget_learning(&self, done: Box<dyn FnOnce(bool) + Send>) {
        match &self.writes {
            Some(writes) => {
                if let Err(err) = writes.send(Write::ForgetLearning(done))
                    && let Write::ForgetLearning(done) = err.0
                {
                    done(false);
                }
            }
            None => done(false),
        }
    }

    fn prune_learning_file(
        &self,
        now: chrono::DateTime<chrono::Utc>,
        done: Box<dyn FnOnce(anyhow::Result<bool>) + Send>,
    ) {
        match &self.writes {
            Some(writes) => {
                if let Err(err) = writes.send(Write::PruneLearningFile { now, done })
                    && let Write::PruneLearningFile { done, .. } = err.0
                {
                    done(Ok(false));
                }
            }
            None => done(Ok(false)),
        }
    }

    fn save_pruned_learning(
        &self,
        snapshot: learning::Snapshot,
        done: Box<dyn FnOnce(anyhow::Result<bool>) + Send>,
    ) {
        match &self.writes {
            Some(writes) => {
                if let Err(err) = writes.send(Write::PruneLearningSnapshot { snapshot, done })
                    && let Write::PruneLearningSnapshot { done, .. } = err.0
                {
                    done(Ok(false));
                }
            }
            None => done(Ok(false)),
        }
    }

    fn load_measures(&self) -> (CotypingStats, UsageHistory) {
        cotyping_stats::load(self.shared.library.paths().root())
    }

    fn save_measures(&self, stats: CotypingStats, usage: Option<UsageHistory>) {
        self.write(Write::Stats(stats));
        if let Some(usage) = usage {
            self.write(Write::Usage(usage));
        }
    }

    fn remove_measures(&self, stats: bool, usage: bool) {
        if stats {
            self.write(Write::RemoveStats);
        }
        if usage {
            self.write(Write::RemoveUsage);
        }
    }

    fn flush(&self) {
        let (done, finished) = crossbeam_channel::bounded(1);
        self.write(Write::Flush(done));
        let _ = finished.recv_timeout(Duration::from_secs(2));
    }

    fn run(&self, job: &JobKind, settings: &Settings, cancel: &AtomicBool) -> Outcome {
        let read_think = || match crate::secrets::openai_api_key() {
            Ok(key) => key,
            Err(err) => {
                log::warn!("autocomplete: {err:#}");
                None
            }
        };
        let read_server = || match crate::secrets::autocomplete_server_api_key() {
            Ok(key) => key,
            Err(err) => {
                log::warn!("autocomplete: {err:#}");
                None
            }
        };
        let keys = server::Keys {
            think: &read_think,
            server: &read_server,
        };
        match server::route(settings, Some(&keys)) {
            Route::OnDevice => {}
            Route::Unavailable(_) => return Outcome::NotReady,
            Route::Server(endpoint) => return self.run_on_server(&endpoint, job, cancel),
        }
        let Some(entry) = model_entry(settings) else {
            return Outcome::NotReady;
        };
        let lease = match self.shared.runtime.autocomplete_server(entry) {
            Ok(lease) => lease,
            Err(err) => {
                return match err.downcast_ref::<lokalbot_ai::AiError>() {
                    Some(lokalbot_ai::AiError::ModelMissing(_))
                    | Some(lokalbot_ai::AiError::Unavailable(_))
                    | Some(lokalbot_ai::AiError::NoModel) => Outcome::NotReady,
                    _ => self.failed(&err),
                };
            }
        };
        if cancel.load(Ordering::Relaxed) {
            return Outcome::Cancelled;
        }
        let completer = Completer::new(&lease.root_url(), lease.token());
        let outcome = match job {
            JobKind::Prefill { request, .. } => match completer.prefill(request) {
                Ok(()) => Outcome::Prefilled,
                Err(err) => self.failed(&err),
            },
            JobKind::Fresh { request, .. }
            | JobKind::TopUp { request, .. }
            | JobKind::Synonyms { request, .. } => {
                let generating = &self.shared.autocomplete_generating;
                generating.store(true, Ordering::Relaxed);
                let completed = completer.complete(request, &|| cancel.load(Ordering::Relaxed));
                generating.store(false, Ordering::Relaxed);
                match completed {
                    Ok(completion) => Outcome::Completion(Box::new(completion)),
                    Err(err) if err.downcast_ref::<ac::Cancelled>().is_some() => Outcome::Cancelled,
                    Err(err) => {
                        lease.mark_unreachable();
                        self.failed(&err)
                    }
                }
            }
        };
        if !matches!(outcome, Outcome::Failed) {
            *self.failing.lock() = false;
        }
        outcome
    }

    fn stop_server(&self) {
        self.shared
            .runtime
            .server(lokalbot_ai::runtime::Role::Autocomplete)
            .stop();
    }

    fn memory(&self, query: &Query, policy: Policy) -> Lookup {
        look_up_guarded(&self.shared.library, query, policy)
    }
}

impl EngineHost {
    fn write(&self, write: Write) {
        if let Some(writes) = &self.writes {
            let _ = writes.send(write);
        }
    }

    fn run_on_server(
        &self,
        endpoint: &server::Endpoint,
        job: &JobKind,
        cancel: &AtomicBool,
    ) -> Outcome {
        let request = match job {
            JobKind::Prefill { .. } => return Outcome::Prefilled,
            JobKind::Fresh { request, .. }
            | JobKind::TopUp { request, .. }
            | JobKind::Synonyms { request, .. } => request,
        };
        match server::complete(endpoint, request, cancel, &self.server_memory) {
            Ok((completion, failure)) => {
                self.report_problem(endpoint, failure);
                *self.failing.lock() = false;
                Outcome::Completion(Box::new(completion))
            }
            Err(err) if err.downcast_ref::<ac::Cancelled>().is_some() => Outcome::Cancelled,
            Err(err) => {
                self.report_problem(endpoint, server::failure_of(&err));
                self.failed(&err)
            }
        }
    }

    fn report_problem(&self, endpoint: &server::Endpoint, failure: Option<server::Failure>) {
        let problem = failure.map(|failure| ServerProblem {
            identity: endpoint.identity(),
            model: endpoint.model.clone(),
            failure,
        });
        let mut last = self.server_problem.lock();
        if *last != problem {
            last.clone_from(&problem);
            self.emit(AutocompleteUpdate::ServerProblem(problem));
        }
    }
}

pub(crate) fn look_up(library: &Library, query: &Query, policy: Policy) -> Selection {
    if !policy.enabled() || query.all.is_empty() {
        return Selection::default();
    }
    let now = chrono::Utc::now();
    let mut items = work_memory_items(library.paths().root());
    if policy.meetings {
        items.extend(meeting_items(library, query, now));
    }
    memory::select(&items, query, policy, now, true)
}

fn look_up_guarded(library: &Library, query: &Query, policy: Policy) -> Lookup {
    if !policy.enabled() || query.all.is_empty() {
        return Lookup::default();
    }
    let root = library.paths().root();
    let now = chrono::Utc::now();
    let mut paths: Vec<std::path::PathBuf> = [
        lokalbot_core::evidence::EVIDENCE_FILE,
        lokalbot_core::evidence::MEMORY_FILE,
        lokalbot_core::evidence::PENDING_FILE,
    ]
    .iter()
    .map(|file| root.join(file))
    .collect();
    let meetings = if policy.meetings {
        meeting_candidates(library, query, now)
    } else {
        Vec::new()
    };
    for meeting in &meetings {
        let folder = library.meeting_dir(meeting);
        for file in MEETING_SOURCE_FILES {
            paths.push(folder.join(file));
        }
    }
    let guard = MemoryGuard::stamp(policy, root, paths);
    let mut items = work_memory_items(root);
    items.extend(items_from_meetings(library, &meetings, query));
    let lookup = Lookup {
        selection: memory::select(&items, query, policy, now, true),
        guard,
    };
    if lookup.is_current(policy) {
        lookup
    } else {
        Lookup::default()
    }
}

const MEETING_SOURCE_FILES: [&str; 7] = [
    "meta.json",
    "summary.md",
    "notes.md",
    "outcomes.json",
    "outcome-state.json",
    "transcript.json",
    "follow-up-draft.json",
];

fn query_for(field: &FieldContext, settings: &Settings, visible: &str) -> Query {
    if field.integrated_terminal {
        return Query::default();
    }
    let title = if settings.cotyping_use_app_context {
        field.window_title.as_str()
    } else {
        ""
    };
    Query::for_field(
        memory::finished_words(&field.before),
        title,
        visible,
        &field.app_name,
        &field.app_id,
    )
}

pub fn saved_facts(
    library: &Library,
    field: &FieldContext,
    settings: &Settings,
) -> Vec<(String, String)> {
    let policy = Policy::from_settings(settings);
    let query = query_for(field, settings, field.visible_text.as_deref().unwrap_or(""));
    look_up(library, &query, policy)
        .items
        .into_iter()
        .map(|item| (item.title, item.text))
        .collect()
}

impl EngineHost {
    fn failed(&self, err: &anyhow::Error) -> Outcome {
        let mut failing = self.failing.lock();
        if !*failing {
            let reason = match err.downcast_ref::<lokalbot_ai::AiError>() {
                Some(lokalbot_ai::AiError::HttpStatus { code, .. }) => format!("HTTP {code}"),
                Some(lokalbot_ai::AiError::ServerUnreachable(_)) => "server unreachable".into(),
                Some(lokalbot_ai::AiError::BadResponse(_)) => "unreadable response".into(),
                Some(lokalbot_ai::AiError::ServerStart(_)) => "server did not start".into(),
                _ => "error".into(),
            };
            log::warn!("autocomplete: request failed ({reason})");
            *failing = true;
        }
        Outcome::Failed
    }
}

fn model_entry(settings: &Settings) -> Option<&'static catalog::ModelEntry> {
    catalog::entry(&settings.cotyping_built_in_model_id).filter(|e| e.kind == ModelKind::Text)
}

#[derive(Clone, Debug)]
pub(crate) enum JobKind {
    Fresh {
        field: FieldContext,
        request: Request,
        fingerprint: String,
        used_context: bool,
        guard: Option<Arc<MemoryGuard>>,
    },
    TopUp {
        field_id: u64,
        full_text: String,
        prefix: String,
        request: Request,
    },
    Synonyms {
        field_id: u64,
        before: String,
        selected: String,
        after: String,
        request: Request,
    },
    Prefill {
        request: Request,
    },
}

pub(crate) enum Outcome {
    Completion(Box<Completion>),
    Prefilled,
    NotReady,
    Failed,
    Cancelled,
}

enum Message {
    Command(AutocompleteCommand),
    SettingsChanged {
        learning_off: bool,
    },
    Finished {
        job: u64,
        kind: JobKind,
        outcome: Outcome,
        elapsed: Duration,
    },
    Memory {
        anchor: String,
        query: Query,
        lookup: Lookup,
    },
    WindowText {
        ticket: Ticket,
        key: String,
        snapshot: Option<Snapshot>,
    },
    LearningOpened {
        generation: u64,
        open: LearningOpen,
    },
    LearningForgotten(bool),
    PruneLearning {
        now: chrono::DateTime<chrono::Utc>,
        reply: Sender<anyhow::Result<bool>>,
    },
    LearningSaved {
        generation: u64,
        seq: u64,
        ok: bool,
    },
    Stop,
}

#[derive(Clone)]
pub(crate) struct LearningPruner {
    sender: Sender<Message>,
}

impl LearningPruner {
    pub(crate) fn prune(&self, now: chrono::DateTime<chrono::Utc>) -> anyhow::Result<bool> {
        let (reply, done) = crossbeam_channel::bounded(1);
        if self
            .sender
            .send(Message::PruneLearning { now, reply })
            .is_err()
        {
            return Ok(false);
        }
        match done.recv() {
            Ok(result) => result,
            Err(_) => Ok(false),
        }
    }
}

pub struct Autocomplete {
    sender: Sender<Message>,
    thread: Option<JoinHandle<()>>,
}

impl Autocomplete {
    pub(crate) fn pruner(&self) -> LearningPruner {
        LearningPruner {
            sender: self.sender.clone(),
        }
    }
    pub(crate) fn start(shared: Arc<Shared>, models: Models) -> Self {
        let writes = start_writer(shared.clone());
        Self::with_host(Arc::new(EngineHost {
            shared,
            models,
            failing: Mutex::new(false),
            writes,
            clipboard: Mutex::new(ClipboardReader::new()),
            speller: Mutex::new(None),
            window: Mutex::new(WindowReader::default()),
            server_memory: ServerMemory::default(),
            server_problem: Mutex::new(None),
        }))
    }

    pub(crate) fn with_host(host: Arc<dyn Host>) -> Self {
        let (sender, receiver) = unbounded();
        let worker = Worker::new(host, sender.clone());
        let thread = std::thread::Builder::new()
            .name("lokalbot-autocomplete".into())
            .spawn(move || worker.run(receiver))
            .map_err(|err| log::warn!("could not start autocomplete: {err}"))
            .ok();
        Self { sender, thread }
    }

    pub fn handle(&self, command: AutocompleteCommand) {
        let _ = self.sender.send(Message::Command(command));
    }

    pub fn settings_changed(&self, settings: &Settings) {
        let _ = self.sender.send(Message::SettingsChanged {
            learning_off: !settings.cotyping_enabled || !settings.cotyping_use_local_learning,
        });
    }

    pub fn stop(&mut self) {
        let _ = self.sender.send(Message::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Autocomplete {
    fn drop(&mut self) {
        self.stop();
    }
}

const ACCEPT_CATCHUP_WINDOW: Duration = Duration::from_millis(750);

struct Shown {
    field_id: u64,
    session: Session,
    fingerprint: String,
    used_context: bool,
    guard: Option<Arc<MemoryGuard>>,
    last_accepted_at: Option<Instant>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum LearningState {
    Closed,
    Opening,
    Ready,
    Blocked(String),
}

#[derive(Default)]
struct MemoryLookup {
    anchor: Option<String>,
    requested: Option<Query>,
    lookup: Lookup,
}

impl MemoryLookup {
    fn needs_lookup(&self, anchor: &str, query: &Query) -> bool {
        self.anchor.as_deref() != Some(anchor) || self.requested.as_ref() != Some(query)
    }

    fn begin(&mut self, anchor: &str, query: &Query) {
        if self.anchor.as_deref() != Some(anchor) {
            self.lookup = Lookup::default();
        }
        self.anchor = Some(anchor.to_string());
        self.requested = Some(query.clone());
    }

    fn finish(&mut self, anchor: &str, query: &Query, lookup: Lookup) -> bool {
        if self.anchor.as_deref() != Some(anchor) || self.requested.as_ref() != Some(query) {
            return false;
        }
        let changed = self.lookup.selection != lookup.selection;
        self.lookup = lookup;
        changed
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

struct Running {
    id: u64,
    cancel: Arc<AtomicBool>,
    prefill: bool,
    before: Option<String>,
}

impl Running {
    fn superseded_by(&self, before: Option<&str>) -> bool {
        if self.prefill {
            return false;
        }
        match (&self.before, before) {
            (Some(asked), Some(now)) => session::typed_since(asked.as_str(), now).is_none(),
            _ => true,
        }
    }
}

struct Worker {
    host: Arc<dyn Host>,
    sender: Sender<Message>,
    field: Option<FieldContext>,
    shown: Option<Shown>,
    visible: bool,
    work: u64,
    due: Option<(u64, Instant)>,
    running: Option<Running>,
    queued: Option<JobKind>,
    pending: Option<u64>,
    jobs: u64,
    last_latency_ms: Option<u64>,
    last_activity: Option<Instant>,
    anchors: session::AnchorCache,
    accepted_tail: Option<(String, String)>,
    memory: MemoryLookup,
    learning: LearningStore,
    learning_state: LearningState,
    learning_generation: u64,
    learning_save_seq: u64,
    last_learning_prune: Option<chrono::DateTime<chrono::Utc>>,
    learning_prune_dirty: bool,
    pending_learning_prunes: Vec<(chrono::DateTime<chrono::Utc>, Sender<anyhow::Result<bool>>)>,
    forgetting: bool,
    forgotten: Option<bool>,
    batch: AcceptedBatch,
    accepted_any: bool,
    enabled: bool,
    privacy: Option<PrivacySettings>,
    measures: Measures,
    clipboard: clipboard::Preface,
    window_text: Capture,
    active_memory: Option<Arc<MemoryGuard>>,
    active_visible: bool,
    memory_use: (Vec<String>, bool),
    force_activated_field: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PrivacySettings {
    read: ReadPolicy,
    memory: Policy,
    backend: CotypingBackend,
    remote_route: Option<String>,
}

impl PrivacySettings {
    fn of(settings: &Settings) -> Self {
        let remote_route = match server::route(settings, None) {
            server::Route::Server(endpoint)
                if !lokalbot_core::access::is_loopback_url(&endpoint.base_url) =>
            {
                Some(endpoint.identity())
            }
            _ => None,
        };
        Self {
            read: ReadPolicy::from_settings(settings, settings.cotyping_enabled),
            memory: Policy::from_settings(settings),
            backend: settings.cotyping_backend,
            remote_route,
        }
    }
}

impl Worker {
    fn new(host: Arc<dyn Host>, sender: Sender<Message>) -> Self {
        Self {
            host,
            sender,
            field: None,
            shown: None,
            visible: false,
            work: 0,
            due: None,
            running: None,
            queued: None,
            pending: None,
            jobs: 0,
            last_latency_ms: None,
            last_activity: None,
            anchors: session::AnchorCache::new(),
            accepted_tail: None,
            memory: MemoryLookup::default(),
            learning: LearningStore::new(),
            learning_state: LearningState::Closed,
            learning_generation: 0,
            learning_save_seq: 0,
            last_learning_prune: None,
            learning_prune_dirty: false,
            pending_learning_prunes: Vec::new(),
            forgetting: false,
            forgotten: None,
            batch: AcceptedBatch::default(),
            accepted_any: false,
            enabled: false,
            privacy: None,
            measures: Measures::new(CotypingStats::default(), UsageHistory::default()),
            clipboard: clipboard::Preface::default(),
            window_text: Capture::default(),
            active_memory: None,
            active_visible: false,
            memory_use: (Vec::new(), false),
            force_activated_field: None,
        }
    }

    fn run(mut self, receiver: Receiver<Message>) {
        let settings = self.host.settings();
        self.enabled = settings.cotyping_enabled;
        self.privacy = Some(PrivacySettings::of(&settings));
        let (stats, usage) = self.host.load_measures();
        self.measures = Measures::new(stats, usage);
        self.emit_measures();
        loop {
            let first = match self.deadline() {
                Some(deadline) => match receiver.recv_deadline(deadline) {
                    Ok(message) => Some(message),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                },
                None => match receiver.recv() {
                    Ok(message) => Some(message),
                    Err(_) => break,
                },
            };
            let mut batch: Vec<Message> = first.into_iter().collect();
            batch.extend(receiver.try_iter());
            let (finished, others): (Vec<Message>, Vec<Message>) = batch
                .into_iter()
                .partition(|m| matches!(m, Message::Finished { .. }));
            for message in others.into_iter().chain(finished) {
                match message {
                    Message::Command(command) => self.on_command(command),
                    Message::SettingsChanged { learning_off } => {
                        self.on_settings_changed(learning_off)
                    }
                    Message::Finished {
                        job,
                        kind,
                        outcome,
                        elapsed,
                    } => self.on_finished(job, kind, outcome, elapsed),
                    Message::Memory {
                        anchor,
                        query,
                        lookup,
                    } => self.on_memory(&anchor, &query, lookup),
                    Message::WindowText {
                        ticket,
                        key,
                        snapshot,
                    } => self.on_window_text(ticket, &key, snapshot),
                    Message::LearningOpened { generation, open } => {
                        self.on_learning_opened(generation, open)
                    }
                    Message::LearningForgotten(ok) => self.on_learning_forgotten(ok),
                    Message::PruneLearning { now, reply } => self.on_prune_learning(now, reply),
                    Message::LearningSaved {
                        generation,
                        seq,
                        ok,
                    } => self.on_learning_saved(generation, seq, ok),
                    Message::Stop => {
                        self.shut_down();
                        return;
                    }
                }
            }
            self.on_tick(Instant::now());
        }
        self.shut_down();
    }

    fn shut_down(&mut self) {
        for (_, reply) in self.pending_learning_prunes.drain(..) {
            let _ = reply.send(Ok(false));
        }
        self.cancel_all();
        self.persist();
        self.host.flush();
    }

    fn deadline(&self) -> Option<Instant> {
        let expiry = self
            .visible
            .then_some(self.last_activity)
            .flatten()
            .map(|at| at + IDLE_SUGGESTION_LIFETIME);
        [
            self.due.map(|(_, at)| at),
            expiry,
            self.measures.check_due(),
            self.window_text.adoption_due(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn on_command(&mut self, command: AutocompleteCommand) {
        match command {
            AutocompleteCommand::Context(context) => self.on_context(context),
            AutocompleteCommand::ForceActivate(context) => self.on_force_activate(context),
            AutocompleteCommand::RequestSynonyms {
                field_id,
                app_name,
                app_id,
                window_title,
                url,
                before,
                selected,
                after,
                is_integrated_terminal,
                is_code_buffer,
                force_activated,
            } => self.on_request_synonyms(
                field_id,
                &app_name,
                &app_id,
                window_title,
                url,
                before,
                selected,
                after,
                is_integrated_terminal,
                is_code_buffer,
                force_activated,
            ),
            AutocompleteCommand::Accepted {
                field_id,
                text,
                inserted,
            } => self.on_accepted(field_id, &text, &inserted),
            AutocompleteCommand::Dismiss => {
                self.cancel_all();
                self.clear_suggestion();
            }
            AutocompleteCommand::LeftField => self.on_left_field(),
            AutocompleteCommand::ClearUsage => {
                self.measures.clear_usage();
                self.host.remove_measures(false, true);
                self.emit_measures();
            }
            AutocompleteCommand::ResetMeasures => {
                self.measures.reset_stats();
                self.host.remove_measures(true, false);
                self.emit_measures();
            }
            AutocompleteCommand::ForgetLearned => self.forget_learned(),
            AutocompleteCommand::RequestStatus => {
                self.emit_measures();
                self.emit_learning();
            }
        }
    }

    fn on_left_field(&mut self) {
        self.cancel_all();
        if self.active_visible {
            self.batch.discard();
            self.anchors.clear();
            self.active_visible = false;
        }
        self.clear_suggestion();
        self.field = None;
        self.force_activated_field = None;
        self.window_text.remove_all();
        self.host.forget_window(false);
        self.measures.note_left_field(Instant::now());
        self.persist();
    }

    fn forget_learned(&mut self) {
        self.cancel_all();
        self.batch.discard();
        self.clear_suggestion();
        self.anchors.clear();
        self.accepted_tail = None;
        self.learning.clear();
        self.learning_generation += 1;
        self.last_learning_prune = None;
        self.learning_prune_dirty = false;
        if self.learning_state == LearningState::Opening {
            self.learning_state = LearningState::Closed;
        }
        for (_, reply) in self.pending_learning_prunes.drain(..) {
            let _ = reply.send(Ok(false));
        }
        self.forgetting = true;
        self.forgotten = None;
        self.emit_learning();
        let sender = self.sender.clone();
        self.host.forget_learning(Box::new(move |ok| {
            let _ = sender.send(Message::LearningForgotten(ok));
        }));
    }

    fn on_learning_forgotten(&mut self, ok: bool) {
        self.forgetting = false;
        self.forgotten = Some(ok);
        if ok {
            self.learning_state = LearningState::Ready;
        }
        self.emit_learning();
    }

    fn on_learning_saved(&mut self, generation: u64, seq: u64, ok: bool) {
        if generation == self.learning_generation && seq == self.learning_save_seq {
            self.learning_prune_dirty = !ok;
        }
    }

    fn on_prune_learning(
        &mut self,
        now: chrono::DateTime<chrono::Utc>,
        reply: Sender<anyhow::Result<bool>>,
    ) {
        if self.forgetting {
            let _ = reply.send(Ok(false));
            return;
        }
        let now = now.max(chrono::Utc::now());
        match self.learning_state {
            LearningState::Opening => {
                self.pending_learning_prunes.push((now, reply));
            }
            LearningState::Ready => {
                let pruned = self.learning.prune(now);
                self.last_learning_prune = Some(now);
                if pruned || self.learning_prune_dirty {
                    self.learning_prune_dirty = true;
                    let snapshot = self.learning.snapshot();
                    let sender = self.sender.clone();
                    let generation = self.learning_generation;
                    self.learning_save_seq += 1;
                    let seq = self.learning_save_seq;
                    self.host.save_pruned_learning(
                        snapshot,
                        Box::new(move |result| {
                            let _ = sender.send(Message::LearningSaved {
                                generation,
                                seq,
                                ok: result.is_ok(),
                            });
                            let _ = reply.send(result);
                        }),
                    );
                } else {
                    let _ = reply.send(Ok(false));
                }
            }
            LearningState::Closed | LearningState::Blocked(_) => {
                self.learning.prune(now);
                self.last_learning_prune = Some(now);
                self.host.prune_learning_file(
                    now,
                    Box::new(move |result| {
                        let _ = reply.send(result);
                    }),
                );
            }
        }
    }

    fn on_learning_opened(&mut self, generation: u64, open: LearningOpen) {
        if generation != self.learning_generation {
            return;
        }
        match open {
            LearningOpen::Loaded(snapshot) => {
                let had_new = !self.learning.is_empty();
                let loaded = snapshot.examples.len();
                let now = chrono::Utc::now();
                self.learning.merge_loaded(snapshot, now);
                self.last_learning_prune = Some(now);
                self.learning_state = LearningState::Ready;
                if had_new || self.learning.len() != loaded {
                    self.save_learning();
                }
            }
            LearningOpen::Blocked(reason) => {
                self.learning_state = LearningState::Blocked(reason);
            }
        }
        self.emit_learning();
        for (now, reply) in std::mem::take(&mut self.pending_learning_prunes) {
            self.on_prune_learning(now, reply);
        }
    }

    fn save_learning(&mut self) {
        if self.learning_state == LearningState::Ready {
            self.learning_save_seq += 1;
            let seq = self.learning_save_seq;
            let generation = self.learning_generation;
            let sender = self.sender.clone();
            self.host.save_learning(
                self.learning.snapshot(),
                Box::new(move |ok| {
                    let _ = sender.send(Message::LearningSaved {
                        generation,
                        seq,
                        ok,
                    });
                }),
            );
        }
    }

    fn open_learning_if_needed(&mut self, settings: &Settings, place: &Place) {
        if self.learning_state != LearningState::Closed
            || self.forgetting
            || !settings.cotyping_enabled
            || !settings.cotyping_use_local_learning
            || place.scope_key().is_none()
        {
            return;
        }
        self.learning_state = LearningState::Opening;
        let host = self.host.clone();
        let sender = self.sender.clone();
        let generation = self.learning_generation;
        let spawned = std::thread::Builder::new()
            .name("lokalbot-autocomplete-learning".into())
            .spawn(move || {
                let open = host.open_learning();
                let _ = sender.send(Message::LearningOpened { generation, open });
            });
        if let Err(err) = spawned {
            log::warn!("autocomplete: could not open learned examples: {err}");
            self.learning_state = LearningState::Closed;
        }
    }

    fn emit_learning(&self) {
        let problem = match &self.learning_state {
            LearningState::Blocked(reason) => Some(reason.clone()),
            _ => None,
        };
        self.host
            .emit(AutocompleteUpdate::Learning(AutocompleteLearning {
                problem,
                forgetting: self.forgetting,
                forgotten: self.forgotten,
            }));
    }

    fn emit_measures(&self) {
        self.host.emit(AutocompleteUpdate::Measures(Box::new(
            AutocompleteMeasures {
                stats: self.measures.stats.clone(),
                usage: self.measures.usage.clone(),
            },
        )));
    }

    fn persist(&mut self) {
        if let Some((stats, usage)) = self.measures.take_unsaved() {
            self.host.save_measures(stats, usage);
        }
    }

    fn discard_revoked_memory(&mut self, settings: &Settings) -> bool {
        let policy = Policy::from_settings(settings);
        let current = self
            .active_memory
            .as_ref()
            .is_none_or(|guard| guard.is_current(policy));
        if current {
            return false;
        }
        self.memory.reset();
        self.cancel_all();
        self.batch.discard();
        self.clear_suggestion();
        self.anchors.clear();
        self.accepted_tail = None;
        self.active_memory = None;
        self.active_visible = false;
        self.emit_memory_use(Vec::new(), false);
        true
    }

    fn emit_memory_use(&mut self, sources: Vec<String>, searched: bool) {
        if self.memory_use != (sources.clone(), searched) {
            self.memory_use = (sources.clone(), searched);
            self.host
                .emit(AutocompleteUpdate::MemoryUse { sources, searched });
        }
    }

    fn measured(field: &FieldContext) -> bool {
        field.app_id != SELF_APP_ID
    }

    fn on_context(&mut self, context: FieldContext) {
        let field_id = context.field_id;
        self.read_field(context);
        if self.field.as_ref().is_some_and(|f| f.field_id == field_id) && self.server_starting() {
            self.pending = Some(field_id);
        }
    }

    fn read_field(&mut self, context: FieldContext) {
        let settings = self.host.settings();
        self.discard_revoked_memory(&settings);
        if !self.allowed(&settings, &context) {
            self.cancel_all();
            self.clear_suggestion();
            self.field = None;
            self.measures.note_left_field(Instant::now());
            return;
        }
        let previous = self.field.replace(context.clone());
        if let Some(previous) = previous.as_ref().filter(|p| p.field_id == context.field_id) {
            let now = Instant::now();
            self.measures.note_read(
                (&previous.before, &previous.after),
                (&context.before, &context.after),
                context.pid,
                context.field_id,
                Self::measured(&context),
                now,
            );
            if previous.before != context.before {
                self.window_text.note_typing(now);
            }
        } else {
            self.measures.note_left_field(Instant::now());
        }
        let Some(previous) = previous.filter(|p| p.field_id == context.field_id) else {
            self.cancel_all();
            self.clear_suggestion();
            self.accepted_tail = None;
            let window = self.window_context(&context, &settings);
            let visible = surrounding_text(&context, &settings, window.as_deref());
            let _ = self.memory_text(&context, &settings, &visible);
            self.prefill(&settings);
            return;
        };
        if previous.before == context.before
            && session::inline_after(&previous.after) == session::inline_after(&context.after)
        {
            if let Some(shown) = self.shown.as_mut() {
                shown.session.after = context.after.clone();
                self.emit_suggestion();
            } else if (previous.visible_text != context.visible_text
                || previous.window_title != context.window_title)
                && self.running.is_none()
                && self.due.is_none()
            {
                self.prefill(&settings);
            }
            return;
        }
        if let Some(shown) = self.shown.as_mut() {
            match session::reconcile(&shown.session, &context.before, &context.after) {
                Reconciled::Unchanged => {
                    shown.session.after = context.after.clone();
                    self.emit_suggestion();
                    return;
                }
                Reconciled::Advanced(next) if !next.is_exhausted() => {
                    shown.session = next;
                    self.cancel_pending();
                    self.emit_suggestion();
                    self.note_activity();
                    self.maybe_extend(&settings);
                    return;
                }
                Reconciled::Stale
                    if shown
                        .last_accepted_at
                        .is_some_and(|at| at.elapsed() < ACCEPT_CATCHUP_WINDOW)
                        && session::is_catching_up(
                            &shown.session,
                            &previous.before,
                            &context.before,
                            &context.after,
                        ) =>
                {
                    shown.session.after = context.after.clone();
                    return;
                }
                Reconciled::Advanced(_) | Reconciled::Stale => self.clear_suggestion(),
            }
        }
        let caret_moved = previous.before.len() + previous.after.len()
            == context.before.len() + context.after.len()
            && format!("{}{}", previous.before, previous.after)
                == format!("{}{}", context.before, context.after);
        if caret_moved {
            self.cancel_generation(None);
            return;
        }
        self.schedule(&settings, &context.before);
    }

    fn on_accepted(&mut self, field_id: u64, text: &str, inserted: &str) {
        let settings = self.host.settings();
        if self.discard_revoked_memory(&settings) {
            return;
        }
        let Some(shown) = self.shown.as_ref().filter(|s| s.field_id == field_id) else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let current = &shown.session;
        let advanced = match &current.kind {
            SuggestionKind::Emoji
            | SuggestionKind::Macro { .. }
            | SuggestionKind::Correction { .. }
            | SuggestionKind::Synonym { .. } => {
                (text == current.full_text).then(|| current.advanced(current.full_text.len()))
            }
            SuggestionKind::Continuation => {
                let remaining = current.remaining();
                if remaining.starts_with(text) {
                    Some(current.advanced(text.len()))
                } else {
                    let spaces = remaining.len() - remaining.trim_start().len();
                    remaining[spaces..]
                        .starts_with(text.trim_start())
                        .then(|| current.advanced(spaces + text.trim_start().len()))
                }
            }
        };
        let before_accept = current.expected_before();
        let continuation = current.kind == SuggestionKind::Continuation;
        if let (Some(next), Some(field)) = (&advanced, self.field.clone())
            && continuation
        {
            let accepted = next.full_text[current.consumed..next.consumed].to_string();
            let where_accepted = place(&field, &before_accept, &settings);
            let learn = settings.cotyping_use_local_learning && !shown.used_context;
            self.batch.append(&where_accepted, &accepted, learn);
            self.accepted_any = true;
            self.open_learning_if_needed(&settings, &where_accepted);
            if Self::measured(&field) {
                self.measures.note_accept(
                    surface_key(&field),
                    &server::statistics_model_id(&settings),
                    &field.before,
                    inserted,
                    accepted.chars().count() as i64,
                    ac::accept::accepted_word_count(&accepted) as i64,
                    field.pid,
                    field.field_id,
                    Instant::now(),
                );
                self.emit_measures();
            }
            self.window_text.note_typing(Instant::now());
        } else if advanced.is_some() && matches!(current.kind, SuggestionKind::Correction { .. }) {
            self.measures.note_typo_fixed();
            self.persist();
            self.emit_measures();
        }
        let current_kind_continues = continuation;
        match advanced {
            None => self.clear_suggestion(),
            Some(next) if next.is_exhausted() => {
                if current_kind_continues {
                    self.accepted_tail = Some((text.to_string(), before_accept));
                }
                self.clear_suggestion();
            }
            Some(next) => {
                if let Some(shown) = self.shown.as_mut() {
                    shown.session = next;
                    shown.last_accepted_at = Some(Instant::now());
                }
                self.emit_suggestion();
                self.note_activity();
                self.maybe_extend(&settings);
            }
        }
    }

    fn on_settings_changed(&mut self, learning_off: bool) {
        if learning_off {
            self.learning.drop_ranking_terms();
        }
        let settings = self.host.settings();
        let was_enabled = std::mem::replace(&mut self.enabled, settings.cotyping_enabled);
        let privacy = PrivacySettings::of(&settings);
        if self.privacy.as_ref() != Some(&privacy) {
            self.privacy = Some(privacy);
            self.cancel_all();
            self.batch.discard();
            self.clear_suggestion();
            self.memory.reset();
            self.anchors.clear();
            self.active_memory = None;
            self.active_visible = false;
            self.window_text.remove_all();
            self.host.forget_window(false);
            self.emit_memory_use(Vec::new(), false);
        }
        if !settings.cotyping_enabled {
            self.cancel_all();
            self.clear_suggestion();
            self.field = None;
            self.anchors.clear();
            self.memory.reset();
            self.learning.clear();
            self.learning_generation += 1;
            self.last_learning_prune = None;
            self.learning_prune_dirty = false;
            if !matches!(self.learning_state, LearningState::Blocked(_)) {
                self.learning_state = LearningState::Closed;
            }
            for (now, reply) in std::mem::take(&mut self.pending_learning_prunes) {
                self.on_prune_learning(now, reply);
            }
            self.clipboard.clear();
            self.host.forget_clipboard();
            self.window_text.remove_all();
            self.host.forget_window(true);
            self.measures.reset_pending();
            self.persist();
            if was_enabled {
                self.host.stop_server();
            }
            return;
        }
        if !settings.cotyping_use_clipboard {
            self.clipboard.clear();
            self.host.forget_clipboard();
        }
        if let Some(field) = self.field.clone()
            && !self.allowed(&settings, &field)
        {
            self.cancel_all();
            self.clear_suggestion();
            self.field = None;
        }
    }

    fn on_tick(&mut self, now: Instant) {
        if self.measures.check_due().is_some_and(|due| now >= due) {
            let field = self.field.clone();
            let live = field
                .as_ref()
                .map(|f| (f.pid, f.field_id, f.before.as_str()));
            self.measures.resolve(live, now, true);
            self.persist();
        }
        if self
            .window_text
            .adoption_due()
            .is_some_and(|due| now >= due)
            && self.window_text.adopt_pending_if_quiet(now) == window_text::Finished::Changed
        {
            self.window_text_changed();
        }
        if let Some((work, at)) = self.due
            && at <= now
        {
            self.due = None;
            if work == self.work {
                self.request_suggestion();
            }
        }
        if self.visible
            && self
                .last_activity
                .is_some_and(|at| now >= at + IDLE_SUGGESTION_LIFETIME)
        {
            self.clear_suggestion();
        }
    }

    fn allowed(&self, settings: &Settings, field: &FieldContext) -> bool {
        use lokalbot_core::settings::CotypingAppMode;
        if !settings.cotyping_enabled || self.host.recording() {
            return false;
        }
        let name = field.app_name.trim();
        let id = field.app_id.trim();
        if name.eq_ignore_ascii_case("unknown app")
            && (id.is_empty() || id.eq_ignore_ascii_case("unknown app"))
        {
            return false;
        }
        if lokalbot_platform::privacy::is_password_manager(&field.app_name, &field.app_id) {
            return false;
        }
        if lokalbot_platform::privacy::is_private_window(&field.window_title) {
            return false;
        }
        let app_override = settings
            .cotyping_app_overrides
            .iter()
            .find(|entry| entry.matches(&field.app_name, &field.app_id));
        if app_override.is_some_and(|o| o.mode == CotypingAppMode::Disabled) {
            return false;
        }
        let force_active = self.force_activated_field == Some(field.field_id);
        let is_terminal =
            SurfaceClass::of(&field.app_id, &field.app_name) == SurfaceClass::Terminal;
        if is_terminal {
            let terminal_ok = force_active
                || app_override
                    .is_some_and(|o| o.complete_in_terminal || o.mode == CotypingAppMode::Enabled);
            if !terminal_ok {
                return false;
            }
        } else {
            let explicitly_allowed = app_override.is_some_and(|o| {
                o.mode == CotypingAppMode::Enabled
                    || o.complete_in_terminal
                    || o.complete_in_code_editors
            });
            if !explicitly_allowed
                && (is_excluded(
                    &settings.cotyping_excluded_apps,
                    &field.app_name,
                    &field.app_id,
                ) || lokalbot_platform::privacy::is_excluded_app(
                    &field.app_name,
                    &field.app_id,
                    &settings.excluded_app_list(),
                ))
            {
                return false;
            }
        }
        let excluded_domains = settings.cotyping_excluded_domain_list();
        let capture_domains = settings.excluded_domain_list();
        let host = field
            .url
            .as_deref()
            .and_then(lokalbot_platform::autocomplete::policy::host_from_url);
        if lokalbot_platform::autocomplete::policy::is_host_disabled(
            host.as_deref(),
            &excluded_domains,
        ) || lokalbot_platform::privacy::is_excluded_url(field.url.as_deref(), &capture_domains)
        {
            return false;
        }
        let has_site_rules = excluded_domains.iter().any(|d| !d.trim().is_empty())
            || capture_domains.iter().any(|d| !d.trim().is_empty());
        if has_site_rules
            && lokalbot_platform::privacy::is_browser(&field.app_name, &field.app_id)
            && host.is_none()
        {
            return false;
        }
        if field.integrated_terminal {
            let integrated_ok = settings.cotyping_suggest_in_integrated_terminals
                || force_active
                || app_override
                    .is_some_and(|o| o.complete_in_terminal || o.mode == CotypingAppMode::Enabled);
            if !integrated_ok {
                return false;
            }
        }
        true
    }

    fn on_force_activate(&mut self, context: FieldContext) {
        let settings = self.host.settings();
        if !settings.cotyping_enabled || self.host.recording() {
            return;
        }
        self.force_activated_field = Some(context.field_id);
        if !self.allowed(&settings, &context) {
            self.force_activated_field = None;
            return;
        }
        self.cancel_all();
        self.clear_suggestion();
        self.field = Some(context);
        self.request_suggestion();
    }

    #[allow(clippy::too_many_arguments)]
    fn on_request_synonyms(
        &mut self,
        field_id: u64,
        app_name: &str,
        app_id: &str,
        window_title: String,
        url: Option<String>,
        before: String,
        selected: String,
        after: String,
        is_integrated_terminal: bool,
        is_code_buffer: bool,
        force_activated: bool,
    ) {
        let settings = self.host.settings();
        if !settings.cotyping_enabled
            || !settings.cotyping_selection_synonyms
            || self.host.recording()
            || !self.host.ready(&settings)
        {
            return;
        }
        let policy = ReadPolicy::from_settings(&settings, settings.cotyping_enabled);
        let focus = lokalbot_platform::autocomplete::FocusSnapshot {
            app_name: app_name.to_string(),
            app_id: app_id.to_string(),
            capability: lokalbot_platform::autocomplete::Capability::Supported,
            field: Some(lokalbot_platform::autocomplete::FieldSnapshot {
                app_name: app_name.to_string(),
                app_id: app_id.to_string(),
                window_title,
                url,
                is_integrated_terminal,
                is_code_buffer,
                ..Default::default()
            }),
            focus_key: None,
            selection: None,
        };
        if lokalbot_platform::autocomplete::policy::disabled_reason_with_force(
            &policy,
            &focus,
            force_activated,
        )
        .is_some()
        {
            return;
        }
        let Some(eligible) = synonyms::eligible_selection(&selected) else {
            return;
        };
        let prompt = synonyms::prompt(&before, eligible, &after, synonyms::DEFAULT_LIMIT);
        let request = Request {
            prompt,
            prefix: before.clone(),
            after: after.clone(),
            multi_line: true,
            max_tokens: 48,
            max_words: 20,
            sampling: Sampling {
                temperature: 0.3,
                top_p: 0.85,
                top_k: 30,
                min_p: 0.05,
                repeat_penalty: 1.1,
                ..Sampling::default()
            },
            force_word_continuation: false,
            word_prefix: String::new(),
            word_prefix_is_valid_word: true,
            conditioning_preface: None,
            current_word_only: false,
            use_smart_quotes: false,
            is_raw_prompt: true,
            logit_boosts: Vec::new(),
        };
        self.cancel_all();
        self.clear_suggestion();
        self.launch(JobKind::Synonyms {
            field_id,
            before,
            selected: eligible.to_string(),
            after,
            request,
        });
    }

    fn schedule(&mut self, settings: &Settings, before: &str) {
        self.clear_suggestion();
        self.cancel_generation(Some(before));
        self.work += 1;
        self.active_memory = None;
        self.active_visible = false;
        if self.field.as_ref().is_some_and(Self::measured) {
            self.measures.note_asked(Instant::now());
        }
        let local_match = (settings.cotyping_emoji && emoji::match_trailing(before).is_some())
            || (settings.cotyping_macros && macros::match_trailing(before).is_some());
        let delay = if local_match {
            20
        } else {
            debounce::milliseconds(
                self.last_latency_ms,
                u64::from(settings.cotyping_debounce_ms),
                0,
            )
        };
        self.due = Some((self.work, Instant::now() + Duration::from_millis(delay)));
    }

    fn request_suggestion(&mut self) {
        self.pending = None;
        let settings = self.host.settings();
        let Some(field) = self.field.clone() else {
            return;
        };
        if !self.allowed(&settings, &field) {
            return;
        }
        if settings.cotyping_emoji {
            let hits = emoji::matches_trailing(&field.before, 5);
            if let Some(first) = hits.first() {
                let mut session = Session::new(
                    &field.before,
                    &field.after,
                    first.glyph,
                    SuggestionKind::Emoji,
                );
                if hits.len() > 1 {
                    session.picker_items = hits
                        .iter()
                        .map(|hit| PickerItem {
                            label: hit.glyph.to_string(),
                            insertion: hit.glyph.to_string(),
                            detail: Some(format!(":{}:", hit.shortcode)),
                            highlight_start: hit.match_start,
                            highlight_len: hit.match_len,
                        })
                        .collect();
                }
                self.present(field.field_id, session, String::new(), true, None);
                return;
            }
        }
        if settings.cotyping_macros
            && let Some(hit) = macros::match_trailing(&field.before)
        {
            self.present(
                field.field_id,
                Session::new(
                    &field.before,
                    &field.after,
                    &hit.result.insertion,
                    SuggestionKind::Macro {
                        query: hit.query,
                        preview: hit.result.preview,
                    },
                ),
                String::new(),
                true,
                None,
            );
            return;
        }
        let speller = self.host.speller();
        if let Some(speller) = &speller {
            match speller.typo_decision(&field.before, settings.cotyping_autocorrect) {
                TypoDecision::Offer { word, corrected } => {
                    self.present(
                        field.field_id,
                        Session::new(
                            &field.before,
                            &field.after,
                            &corrected,
                            SuggestionKind::Correction { typo: word },
                        ),
                        String::new(),
                        true,
                        None,
                    );
                    return;
                }
                TypoDecision::Suppress => {
                    self.clear_suggestion();
                    return;
                }
                TypoDecision::Proceed => {}
            }
        }
        if !self.host.ready(&settings) {
            return;
        }
        let window = self.window_context(&field, &settings);
        let visible = surrounding_text(&field, &settings, window.as_deref());
        let memory = self.memory_text(&field, &settings, &visible);
        let policy = Policy::from_settings(&settings);
        let guard = (!self.memory.lookup.selection.items.is_empty() && memory.is_some())
            .then(|| Arc::new(self.memory.lookup.guard.clone()));
        self.active_memory.clone_from(&guard);
        self.active_visible = window.is_some() || !visible.is_empty();
        let sources = if memory.is_some() {
            self.memory.lookup.selection.source_titles()
        } else {
            Vec::new()
        };
        self.emit_memory_use(sources, policy.enabled());
        let used_context = memory.is_some() || self.active_visible;
        let extras = self.extras(&field, &settings, memory, window, false);
        let Some(request) = build(&field, &settings, settings.cotyping_max_words, extras) else {
            return;
        };
        let fingerprint = fingerprint(&request, &settings);
        let identity = identity(&field);
        let now = Instant::now();
        if let Some(restored) = self
            .anchors
            .restoration(&identity, &fingerprint, &field.before, now)
            .filter(|r| !ac::normalize::duplicates_trailing_text(&r.text, &field.after))
            .filter(|r| !self.is_acceptance_echo(&r.text, &field.before))
            .filter(|r| self.seam_allows(speller.as_deref(), &field.before, &r.text))
        {
            let mut restored_session = Session::new(
                &field.before,
                &field.after,
                &restored.text,
                SuggestionKind::Continuation,
            );
            restored_session.open_ended = restored.open_ended;
            self.accepted_tail = None;
            self.present(
                field.field_id,
                restored_session,
                fingerprint,
                used_context,
                guard,
            );
            return;
        }
        self.launch(JobKind::Fresh {
            field,
            request,
            fingerprint,
            used_context,
            guard,
        });
    }

    fn seam_allows(&self, speller: Option<&Speller>, before: &str, text: &str) -> bool {
        seam::verdict(before, text, |word| {
            speller.is_none_or(|speller| speller.is_known_word(before, word))
        }) == seam::SeamVerdict::Allow
    }

    fn extras(
        &mut self,
        field: &FieldContext,
        settings: &Settings,
        memory: Option<String>,
        window: Option<String>,
        allows_blank_prefix: bool,
    ) -> Extras {
        let learned = self.learned_examples(field, settings);
        let logit_boosts = if settings.cotyping_use_local_learning {
            self.learning
                .logit_boosts(&field.before, memory.as_deref(), chrono::Utc::now())
        } else if memory.is_some() {
            let vocab = lokalbot_ai::autocomplete::booster::memory_vocabulary(memory.as_deref());
            lokalbot_ai::autocomplete::booster::PersonalizationBooster::default().logit_boosts(
                &field.before,
                &vocab,
                chrono::Utc::now(),
            )
        } else {
            Vec::new()
        };
        let clipboard = self.pinned_clipboard(field, settings);
        let word_prefix_is_valid_word = self
            .host
            .speller()
            .is_none_or(|speller| speller.word_prefix_is_valid_word(&field.before));
        Extras {
            memory,
            learned_examples: learned,
            logit_boosts,
            clipboard,
            window,
            word_prefix_is_valid_word,
            allows_blank_prefix,
        }
    }

    fn pinned_clipboard(&mut self, field: &FieldContext, settings: &Settings) -> Option<String> {
        if !settings.cotyping_use_clipboard {
            self.clipboard.clear();
            return None;
        }
        if field.app_id == SELF_APP_ID {
            return None;
        }
        let snapshot = self.host.clipboard();
        let prefix = ac::window::truncated_prefix(
            &field.before,
            ac::prompt::MAX_PREFIX_CHARACTERS,
            ac::prompt::MAX_PREFIX_WORDS,
        );
        self.clipboard
            .resolve(snapshot.as_ref(), &prefix, &identity(field), Instant::now())
    }

    fn window_context(&mut self, field: &FieldContext, settings: &Settings) -> Option<String> {
        let policy = ReadPolicy::from_settings(settings, settings.cotyping_enabled);
        if field.app_id == SELF_APP_ID
            || !policy.allows_window_text(
                &field.app_name,
                &field.app_id,
                &field.window_title,
                field.url.as_deref(),
                field.integrated_terminal,
            )
            || !self.host.window_text_ready()
        {
            return None;
        }
        let rect = field.field_frame?;
        let frame = Frame::new(
            f64::from(rect.x),
            f64::from(rect.y),
            f64::from(rect.width),
            f64::from(rect.height),
        );
        let key = window_text::key(field.pid, "text", &field.window_title, frame);
        let (snapshot, ticket) = self.window_text.snapshot(&key, Instant::now());
        let text = snapshot.and_then(Snapshot::text);
        if let Some(ticket) = ticket {
            let request = WindowRequest {
                key,
                pid: field.pid,
                title: field.window_title.clone(),
                url: field.url.clone(),
                field: frame,
            };
            self.start_window_read(ticket, request);
        }
        text
    }

    fn start_window_read(&mut self, ticket: Ticket, request: WindowRequest) {
        let host = self.host.clone();
        let sender = self.sender.clone();
        let spawned = std::thread::Builder::new()
            .name("lokalbot-autocomplete-window".into())
            .spawn(move || {
                let read = host.read_window(&request);
                let snapshot = read.map(|read| Snapshot {
                    title: request.title.clone(),
                    url: request.url.clone(),
                    excerpts: window_text::excerpts(
                        &read.lines,
                        request.field,
                        read.window,
                        window_text::MAXIMUM_CHARACTERS,
                    ),
                });
                let _ = sender.send(Message::WindowText {
                    ticket,
                    key: request.key,
                    snapshot,
                });
            });
        if let Err(err) = spawned {
            log::warn!("autocomplete: could not read the window: {err}");
        }
    }

    fn on_window_text(&mut self, ticket: Ticket, key: &str, snapshot: Option<Snapshot>) {
        if self
            .window_text
            .finish(ticket, key, snapshot, Instant::now())
            == window_text::Finished::Changed
        {
            self.window_text_changed();
        }
    }

    fn window_text_changed(&mut self) {
        let settings = self.host.settings();
        if self.running.is_none() && self.due.is_none() {
            self.prefill(&settings);
        }
    }

    fn memory_text(
        &mut self,
        field: &FieldContext,
        settings: &Settings,
        visible: &str,
    ) -> Option<String> {
        let policy = Policy::from_settings(settings);
        if !policy.enabled() {
            self.memory.reset();
            return None;
        }
        if !self.memory.lookup.is_current(policy) {
            self.memory.reset();
        }
        let anchor = identity(field);
        let query = query_for(field, settings, visible);
        if self.memory.needs_lookup(&anchor, &query) {
            self.memory.begin(&anchor, &query);
            if !query.all.is_empty() {
                let host = self.host.clone();
                let sender = self.sender.clone();
                let spawned = std::thread::Builder::new()
                    .name("lokalbot-autocomplete-memory".into())
                    .spawn(move || {
                        let lookup = host.memory(&query, policy);
                        let _ = sender.send(Message::Memory {
                            anchor,
                            query,
                            lookup,
                        });
                    });
                if let Err(err) = spawned {
                    log::warn!("autocomplete: could not look up saved facts: {err}");
                }
            }
        }
        self.memory.lookup.selection.text()
    }

    fn on_memory(&mut self, anchor: &str, query: &Query, lookup: Lookup) {
        let settings = self.host.settings();
        if !Policy::from_settings(&settings).enabled() {
            return;
        }
        let changed = self.memory.finish(anchor, query, lookup);
        let fresh_running = self.running.as_ref().is_some_and(|r| !r.prefill);
        if changed && self.shown.is_none() && !fresh_running && self.due.is_none() {
            self.prefill(&settings);
        }
    }

    fn learned_examples(&mut self, field: &FieldContext, settings: &Settings) -> Vec<String> {
        if !settings.cotyping_use_local_learning {
            return Vec::new();
        }
        let finished = memory::finished_words(&field.before).to_string();
        let where_typed = place(field, &finished, settings);
        self.open_learning_if_needed(settings, &where_typed);
        let now = chrono::Utc::now();
        let prune_due = self
            .last_learning_prune
            .is_none_or(|last| now - last >= chrono::Duration::hours(1));
        if prune_due {
            self.last_learning_prune = Some(now);
            if self.learning.prune(now) {
                self.save_learning();
            }
        }
        let limit = settings.cotyping_learning_examples_in_prompt.clamp(1, 5) as usize;
        self.learning.examples(&where_typed, limit, now)
    }

    fn prefill(&mut self, settings: &Settings) {
        if self.queued.is_some() || !self.host.ready(settings) || !self.host.prefills(settings) {
            return;
        }
        let Some(field) = self.field.clone() else {
            return;
        };
        let memory = self.memory.lookup.selection.text();
        let window = self.window_context(&field, settings);
        let extras = self.extras(&field, settings, memory, window, true);
        if let Some(request) = build(&field, settings, settings.cotyping_max_words, extras) {
            self.launch(JobKind::Prefill { request });
        }
    }

    fn maybe_extend(&mut self, settings: &Settings) {
        if self.running.is_some() || self.queued.is_some() || self.due.is_some() {
            return;
        }
        let word_limit = settings.cotyping_max_words.max(1) as usize;
        let (Some(shown), Some(field)) = (self.shown.as_ref(), self.field.as_ref()) else {
            return;
        };
        if !session::should_extend(&shown.session, word_limit) || !self.host.ready(settings) {
            return;
        }
        let prefix = session::continuation_prefix(&shown.session);
        let mut continued = field.clone();
        continued.before = prefix.clone();
        continued.after = shown.session.after.clone();
        let (field_id, full_text) = (shown.field_id, shown.session.full_text.clone());
        let limit = session::top_up_word_limit(word_limit) as u32;
        let memory = self.memory.lookup.selection.text();
        let window = self.window_context(&continued, settings);
        let extras = self.extras(&continued, settings, memory, window, false);
        let Some(request) = build(&continued, settings, limit, extras) else {
            return;
        };
        self.launch(JobKind::TopUp {
            field_id,
            full_text,
            prefix,
            request,
        });
    }

    fn launch(&mut self, kind: JobKind) {
        if let Some(running) = &self.running {
            let before = match &kind {
                JobKind::Fresh { field, .. } => Some(field.before.as_str()),
                _ => None,
            };
            if running.superseded_by(before) {
                running.cancel.store(true, Ordering::Relaxed);
            }
            self.queued = Some(kind);
            return;
        }
        self.start(kind);
    }

    fn start(&mut self, kind: JobKind) {
        self.jobs += 1;
        let id = self.jobs;
        let cancel = Arc::new(AtomicBool::new(false));
        let prefill = matches!(kind, JobKind::Prefill { .. });
        let before = match &kind {
            JobKind::Fresh { field, .. } => Some(field.before.clone()),
            _ => None,
        };
        let host = self.host.clone();
        let sender = self.sender.clone();
        let flag = cancel.clone();
        let settings = self.host.settings();
        let spawned = std::thread::Builder::new()
            .name("lokalbot-autocomplete-request".into())
            .spawn(move || {
                let started = Instant::now();
                let outcome = host.run(&kind, &settings, &flag);
                let _ = sender.send(Message::Finished {
                    job: id,
                    kind,
                    outcome,
                    elapsed: started.elapsed(),
                });
            });
        match spawned {
            Ok(_) => {
                self.running = Some(Running {
                    id,
                    cancel,
                    prefill,
                    before,
                })
            }
            Err(err) => log::warn!("autocomplete: could not start a request: {err}"),
        }
    }

    fn on_finished(&mut self, job: u64, kind: JobKind, outcome: Outcome, elapsed: Duration) {
        if self.running.as_ref().is_some_and(|r| r.id == job) {
            self.running = None;
        }
        if let Outcome::Completion(completion) = &outcome {
            let settings = self.host.settings();
            match kind.clone() {
                JobKind::Fresh {
                    field,
                    request: _,
                    fingerprint,
                    used_context,
                    guard,
                } => {
                    self.last_latency_ms = Some(elapsed.as_millis() as u64);
                    let timings = &completion.timings;
                    log::debug!(
                        "autocomplete: request took {:.0} ms (first token {:.0} ms, {} prompt tokens read, {} reused, {} generated{}){}",
                        elapsed.as_secs_f64() * 1000.0,
                        timings.first_token_ms.unwrap_or(f64::NAN),
                        timings.prompt_tokens.unwrap_or(0),
                        timings.cached_tokens.unwrap_or(0),
                        timings.predicted_tokens.unwrap_or(0),
                        if used_context { ", with context" } else { "" },
                        completion
                            .result
                            .suppression
                            .map(|r| match r {
                                ac::Suppression::UnsafeToInsert => {
                                    match ac::normalize::first_unsafe_codepoint(&completion.raw) {
                                        Some(code) => {
                                            format!(", no suggestion: {r:?} (U+{code:04X})")
                                        }
                                        None => format!(", no suggestion: {r:?}"),
                                    }
                                }
                                _ => format!(", no suggestion: {r:?}"),
                            })
                            .unwrap_or_default()
                    );
                    if !Self::measured(&field) {
                        let rehearsal = self.rehearsal_report(&field, &settings, completion);
                        self.host.emit(AutocompleteUpdate::Rehearsal(rehearsal));
                    }
                    self.on_suggestion(
                        &settings,
                        field,
                        completion,
                        fingerprint,
                        used_context,
                        guard,
                        elapsed,
                    );
                }
                JobKind::TopUp {
                    field_id,
                    full_text,
                    prefix,
                    ..
                } => self.on_top_up(&settings, field_id, &full_text, &prefix, completion),
                JobKind::Synonyms {
                    field_id,
                    before,
                    selected,
                    after,
                    ..
                } => {
                    if settings.cotyping_enabled && settings.cotyping_selection_synonyms {
                        self.on_synonyms(field_id, &before, &selected, &after, completion);
                    }
                }
                JobKind::Prefill { .. } => {}
            }
        } else if let (Outcome::Failed, JobKind::Fresh { field, .. }) = (&outcome, &kind)
            && Self::measured(field)
        {
            self.measures.note_error();
            self.persist();
            self.emit_measures();
        }
        if self.running.is_none()
            && let Some(next) = self.queued.take()
        {
            self.start(next);
        }
        if self.running.is_none() {
            self.serve_pending();
        }
    }

    fn rehearsal_report(
        &self,
        field: &FieldContext,
        settings: &Settings,
        completion: &Completion,
    ) -> crate::events::AutocompleteRehearsal {
        let titles = |admitted: fn(&lokalbot_ai::autocomplete::memory::Item) -> bool| {
            let mut titles: Vec<String> = self
                .memory
                .lookup
                .selection
                .items
                .iter()
                .filter(|item| admitted(item))
                .map(|item| item.title.clone())
                .collect();
            titles.sort();
            titles.dedup();
            titles
        };
        let used_memory = !self.memory_use.0.is_empty();
        crate::events::AutocompleteRehearsal {
            suppression: completion.result.suppression,
            visible_text: !surrounding_text(field, settings, None).is_empty(),
            meeting_sources: if used_memory {
                titles(|item| item.requires_meetings)
            } else {
                Vec::new()
            },
            screen_sources: if used_memory {
                titles(|item| item.requires_screen_memory)
            } else {
                Vec::new()
            },
            searched_memory: self.memory_use.1,
        }
    }

    fn server_starting(&self) -> bool {
        (self.running.is_some() || self.queued.is_some()) && !self.host.server_running()
    }

    fn serve_pending(&mut self) {
        let Some(field_id) = self.pending.take() else {
            return;
        };
        let current = self.field.as_ref().is_some_and(|f| f.field_id == field_id);
        if current && self.shown.is_none() && self.due.is_none() && self.host.server_running() {
            self.request_suggestion();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn on_suggestion(
        &mut self,
        settings: &Settings,
        asked: FieldContext,
        completion: &Completion,
        fingerprint: String,
        used_context: bool,
        guard: Option<Arc<MemoryGuard>>,
        elapsed: Duration,
    ) {
        let text = &completion.result.text;
        if let Some(reason) = completion.result.suppression {
            log::debug!("autocomplete: no suggestion ({reason:?})");
        }
        if self.discard_revoked_memory(settings) {
            return;
        }
        let Some(live) = self.field.clone().filter(|f| f.field_id == asked.field_id) else {
            return;
        };
        if !self.allowed(settings, &live) {
            return;
        }
        if Self::measured(&asked) {
            self.measures.note_generation(elapsed.as_millis() as i64);
            self.persist();
            self.emit_measures();
        }
        if text.is_empty() {
            return;
        }
        let speller = self.host.speller();
        if self.is_acceptance_echo(text, &asked.before)
            || !self.seam_allows(speller.as_deref(), &asked.before, text)
        {
            return;
        }
        let word_limit = settings.cotyping_max_words.max(1) as usize;
        let mut fresh = Session::new(
            &asked.before,
            &asked.after,
            text,
            SuggestionKind::Continuation,
        );
        fresh.open_ended =
            !settings.cotyping_current_word_only && session::is_open_ended(text, word_limit);
        self.anchors.record(
            &identity(&asked),
            &fingerprint,
            &asked.before,
            text,
            fresh.open_ended,
            Instant::now(),
        );
        let current = match session::reconcile(&fresh, &live.before, &live.after) {
            Reconciled::Unchanged => fresh,
            Reconciled::Advanced(next) if !next.is_exhausted() => next,
            _ => return,
        };
        self.cancel_pending();
        self.accepted_tail = None;
        self.present(asked.field_id, current, fingerprint, used_context, guard);
    }

    fn on_top_up(
        &mut self,
        settings: &Settings,
        field_id: u64,
        full_text: &str,
        prefix: &str,
        completion: &Completion,
    ) {
        let word_limit = settings.cotyping_max_words.max(1) as usize;
        let Some(shown) = self.shown.as_mut() else {
            return;
        };
        if shown.field_id != field_id
            || shown.session.full_text != full_text
            || shown.session.kind != SuggestionKind::Continuation
            || shown.session.is_exhausted()
        {
            return;
        }
        let Some(addition) = session::addition(&completion.result.text, full_text) else {
            return;
        };
        let speller = self.host.speller();
        let known = |word: &str| {
            speller
                .as_ref()
                .is_none_or(|speller| speller.is_known_word(prefix, word))
        };
        if seam::verdict(prefix, &addition, known) != seam::SeamVerdict::Allow {
            return;
        }
        shown.session.full_text.push_str(&addition);
        shown.session.open_ended =
            session::is_open_ended(&addition, session::top_up_word_limit(word_limit));
        let (identity_key, fingerprint) = (
            self.field.as_ref().map(identity).unwrap_or_default(),
            shown.fingerprint.clone(),
        );
        let (before, text, open_ended) = (
            shown.session.before.clone(),
            shown.session.full_text.clone(),
            shown.session.open_ended,
        );
        self.anchors.record(
            &identity_key,
            &fingerprint,
            &before,
            &text,
            open_ended,
            Instant::now(),
        );
        self.emit_suggestion();
        self.maybe_extend(settings);
    }

    fn is_acceptance_echo(&self, text: &str, before: &str) -> bool {
        self.accepted_tail
            .as_ref()
            .is_some_and(|(chunk, accepted_before)| {
                session::is_stale_acceptance_echo(text, chunk, before, accepted_before)
            })
    }

    fn present(
        &mut self,
        field_id: u64,
        session: Session,
        fingerprint: String,
        used_context: bool,
        guard: Option<Arc<MemoryGuard>>,
    ) {
        let continuation = session.kind == SuggestionKind::Continuation;
        self.shown = Some(Shown {
            field_id,
            session,
            fingerprint,
            used_context,
            guard,
            last_accepted_at: None,
        });
        self.emit_suggestion();
        self.note_activity();
        if continuation && let Some(field) = self.field.clone().filter(Self::measured) {
            let settings = self.host.settings();
            self.measures.note_shown(
                surface_key(&field),
                &server::statistics_model_id(&settings),
                Instant::now(),
            );
            self.emit_measures();
        }
    }

    fn on_synonyms(
        &mut self,
        field_id: u64,
        before: &str,
        selected: &str,
        after: &str,
        completion: &Completion,
    ) {
        let candidates =
            synonyms::parse_candidates(&completion.raw, selected, synonyms::DEFAULT_LIMIT);
        let Some(first) = candidates.first() else {
            return;
        };
        let mut session = Session::new(
            before,
            after,
            first,
            SuggestionKind::Synonym {
                selected: selected.to_string(),
            },
        );
        session.picker_items = candidates
            .into_iter()
            .map(|word| PickerItem {
                label: word.clone(),
                insertion: word,
                detail: None,
                highlight_start: None,
                highlight_len: 0,
            })
            .collect();
        self.present(field_id, session, String::new(), true, None);
    }

    fn emit_suggestion(&mut self) {
        let Some(shown) = &self.shown else {
            return;
        };
        let text = shown.session.remaining();
        if text.is_empty() {
            return;
        }
        self.host.emit(AutocompleteUpdate::Suggestion {
            field_id: shown.field_id,
            text: text.to_string(),
            kind: shown.session.kind.clone(),
            picker_items: shown.session.picker_items.clone(),
            guard: shown.guard.clone(),
        });
        self.visible = true;
    }

    fn clear_suggestion(&mut self) {
        if let Some((place, text)) = self.batch.complete()
            && !self.forgetting
        {
            let now = chrono::Utc::now();
            self.last_learning_prune = Some(now);
            if self.learning.record(&place, &text, now) {
                self.save_learning();
            }
        }
        if std::mem::take(&mut self.accepted_any) {
            self.persist();
        }
        self.shown = None;
        self.last_activity = None;
        if self.visible {
            self.visible = false;
            self.host.emit(AutocompleteUpdate::Clear);
        }
    }

    fn note_activity(&mut self) {
        self.last_activity = Some(Instant::now());
    }

    fn cancel_pending(&mut self) {
        self.due = None;
        if matches!(self.queued, Some(JobKind::Fresh { .. })) {
            self.queued = None;
        }
    }

    fn cancel_generation(&mut self, before: Option<&str>) {
        self.due = None;
        if let Some(running) = &self.running
            && running.superseded_by(before)
        {
            running.cancel.store(true, Ordering::Relaxed);
        }
        if !matches!(self.queued, Some(JobKind::Prefill { .. })) {
            self.queued = None;
        }
    }

    fn cancel_all(&mut self) {
        self.due = None;
        self.queued = None;
        self.pending = None;
        if let Some(running) = &self.running {
            running.cancel.store(true, Ordering::Relaxed);
        }
    }
}

fn is_excluded(list: &str, app_name: &str, app_id: &str) -> bool {
    let haystacks = [app_name.to_lowercase(), app_id.to_lowercase()];
    list.split(',')
        .map(|n| n.trim().to_lowercase())
        .filter(|n| !n.is_empty())
        .any(|needle| {
            haystacks
                .iter()
                .any(|h| !h.is_empty() && h.contains(&needle))
        })
}

fn build(
    field: &FieldContext,
    settings: &Settings,
    max_words: u32,
    extras: Extras,
) -> Option<Request> {
    let visible_text = if settings.cotyping_use_visible_context && !field.integrated_terminal {
        field.visible_text.clone()
    } else {
        None
    };
    let field = ac::Field {
        app_name: field.app_name.clone(),
        app_id: field.app_id.clone(),
        window_title: field.window_title.clone(),
        before: field.before.clone(),
        after: field.after.clone(),
        visible_text,
        single_line: field.single_line,
        integrated_terminal: field.integrated_terminal,
    };
    ac::build_request(
        &field,
        max_words.max(1),
        &Personalization::from_settings(settings),
        &extras,
    )
}

fn place(field: &FieldContext, before: &str, settings: &Settings) -> Place {
    Place {
        app_name: field.app_name.clone(),
        app_id: field.app_id.clone(),
        window_title: if settings.cotyping_use_app_context {
            field.window_title.clone()
        } else {
            String::new()
        },
        url: field.url.clone(),
        before: before.to_string(),
    }
}

fn surface_key(field: &FieldContext) -> &'static str {
    SurfaceClass::of_field(&field.app_id, &field.app_name, field.integrated_terminal).raw_name()
}

fn surrounding_text(field: &FieldContext, settings: &Settings, window: Option<&str>) -> String {
    if field.integrated_terminal {
        return String::new();
    }
    match window {
        Some(window) => window.to_string(),
        None if settings.cotyping_use_visible_context => {
            field.visible_text.clone().unwrap_or_default()
        }
        None => String::new(),
    }
}

fn meeting_items(
    library: &Library,
    query: &Query,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<memory::Item> {
    items_from_meetings(library, &meeting_candidates(library, query, now), query)
}

fn meeting_candidates(
    library: &Library,
    query: &Query,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<lokalbot_core::Meeting> {
    let Ok(meetings) = library.list_meetings() else {
        return Vec::new();
    };
    let mut eligible: Vec<_> = meetings
        .into_iter()
        .filter(|m| {
            m.is_own_work() && m.ended_at.is_some() && now - m.started_at <= memory::max_age()
        })
        .collect();
    eligible.sort_by_key(|m| std::cmp::Reverse(m.started_at));
    let hits: std::collections::HashSet<uuid::Uuid> =
        if query.search.is_empty() || eligible.is_empty() {
            Default::default()
        } else {
            let search = lokalbot_core::search::SearchQuery {
                text: query.search.join(" "),
                meeting_ids: Some(eligible.iter().map(|m| m.id).collect()),
                limit: 12,
                ..Default::default()
            };
            library
                .search_with_mode(&search, lokalbot_core::search::MatchMode::Any)
                .unwrap_or_default()
                .into_iter()
                .map(|hit| hit.meeting_id)
                .collect()
        };
    eligible
        .into_iter()
        .filter(|m| hits.contains(&m.id) || memory::names(&m.title, query).is_some())
        .take(4)
        .collect()
}

fn items_from_meetings(
    library: &Library,
    meetings: &[lokalbot_core::Meeting],
    query: &Query,
) -> Vec<memory::Item> {
    let mut items = Vec::new();
    for meeting in meetings {
        let folder = library.meeting_dir(meeting);
        let modified = |file: &str| {
            std::fs::metadata(folder.join(file))
                .and_then(|m| m.modified())
                .map(chrono::DateTime::<chrono::Utc>::from)
                .unwrap_or(meeting.started_at)
        };
        let mut sources: Vec<(String, chrono::DateTime<chrono::Utc>)> = Vec::new();
        if let Ok(notes) = library.notes(meeting)
            && !notes.trim().is_empty()
        {
            sources.push((bounded(notes), modified("notes.md")));
        }
        if let Ok(Some(summary)) = library.summary(meeting) {
            sources.push((bounded(summary), modified("summary.md")));
        }
        let outcomes_date = modified("outcomes.json");
        for text in library.outcome_search_texts(meeting).unwrap_or_default() {
            sources.push((text, outcomes_date));
        }
        for (index, (text, updated_at)) in sources.iter().enumerate() {
            for (line_number, line) in text.lines().enumerate() {
                let Some(fact) = memory::fact_line(line) else {
                    continue;
                };
                if memory::relevance(&fact, &meeting.title, query, true, false).is_none() {
                    continue;
                }
                items.push(memory::Item {
                    id: format!("{}:{index}:{line_number}", meeting.id),
                    title: meeting.title.clone(),
                    text: fact,
                    updated_at: *updated_at,
                    requires_meetings: true,
                    requires_screen_memory: false,
                    is_work_memory: false,
                });
            }
        }
    }
    items
}

fn bounded(mut text: String) -> String {
    const LIMIT: usize = 32_768;
    if text.len() > LIMIT {
        let mut end = LIMIT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

fn work_memory_items(root: &std::path::Path) -> Vec<memory::Item> {
    lokalbot_core::evidence::read_work_memory(root)
        .map(|bytes| memory::work_memory_items(&bytes))
        .unwrap_or_default()
}

fn identity(field: &FieldContext) -> String {
    format!("{}\u{1f}{}", field.field_id, field.app_id)
}

fn fingerprint(request: &Request, settings: &Settings) -> String {
    let personalization = Personalization::from_settings(settings);
    let mut hasher = DefaultHasher::new();
    settings.cotyping_built_in_model_id.hash(&mut hasher);
    server::fingerprint(settings).hash(&mut hasher);
    settings.cotyping_use_clipboard.hash(&mut hasher);
    settings.cotyping_use_local_learning.hash(&mut hasher);
    settings.cotyping_use_meeting_memory.hash(&mut hasher);
    settings.cotyping_use_screen_memory.hash(&mut hasher);
    settings
        .cotyping_learning_examples_in_prompt
        .hash(&mut hasher);
    personalization.user_name.hash(&mut hasher);
    personalization.style_note.hash(&mut hasher);
    personalization.language_hint.hash(&mut hasher);
    personalization.multi_line.hash(&mut hasher);
    personalization.app_context.hash(&mut hasher);
    personalization.extended_context.hash(&mut hasher);
    request.conditioning_preface.hash(&mut hasher);
    request.after.hash(&mut hasher);
    request.multi_line.hash(&mut hasher);
    request.max_tokens.hash(&mut hasher);
    request.max_words.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicU64;

    use crossbeam_channel::Receiver;
    use lokalbot_ai::autocomplete::{Normalized, Timings, normalize};

    struct FakeHost {
        settings: Mutex<Settings>,
        events: Sender<AutocompleteUpdate>,
        recording: AtomicBool,
        ready: AtomicBool,
        fail_runs: AtomicBool,
        replies: Mutex<VecDeque<String>>,
        delay: Duration,
        requests: Mutex<Vec<(String, String)>>,
        prompts: Mutex<Vec<String>>,
        raw_prompts: Mutex<Vec<bool>>,
        stopped: AtomicBool,
        facts: Mutex<Vec<memory::Item>>,
        server_up: AtomicBool,
        start_ms: AtomicU64,
        others: Mutex<Vec<AutocompleteUpdate>>,
        fact_guard: Mutex<Option<MemoryGuard>>,
        clipboard_now: Mutex<Option<clipboard::Snapshot>>,
        spelling: Mutex<Option<Arc<Speller>>>,
        window_ready: AtomicBool,
        window_reads: AtomicU64,
        window_lines: Mutex<Option<WindowRead>>,
        learning_file: Mutex<LearningOpen>,
        learning_saves: Mutex<Vec<learning::Snapshot>>,
        forget_calls: AtomicU64,
        measures_file: Mutex<(CotypingStats, UsageHistory)>,
        saved_measures: Mutex<Vec<(CotypingStats, Option<UsageHistory>)>>,
    }

    impl Host for FakeHost {
        fn settings(&self) -> Settings {
            self.settings.lock().clone()
        }
        fn emit(&self, update: AutocompleteUpdate) {
            match update {
                AutocompleteUpdate::Suggestion { .. } | AutocompleteUpdate::Clear => {
                    let _ = self.events.send(update);
                }
                other => self.others.lock().push(other),
            }
        }
        fn recording(&self) -> bool {
            self.recording.load(Ordering::Relaxed)
        }
        fn ready(&self, _: &Settings) -> bool {
            self.ready.load(Ordering::Relaxed)
        }
        fn server_running(&self) -> bool {
            self.server_up.load(Ordering::Relaxed)
        }
        fn run(&self, job: &JobKind, _: &Settings, cancel: &AtomicBool) -> Outcome {
            let (kind, request) = match job {
                JobKind::Fresh { request, .. } => ("fresh", request),
                JobKind::TopUp { request, .. } => ("top-up", request),
                JobKind::Synonyms { request, .. } => ("synonyms", request),
                JobKind::Prefill { request, .. } => ("prefill", request),
            };
            self.requests
                .lock()
                .push((kind.to_string(), request.prefix.clone()));
            self.prompts.lock().push(request.prompt.clone());
            self.raw_prompts.lock().push(request.is_raw_prompt);
            if !self.server_up.load(Ordering::Relaxed) {
                let start = self.start_ms.load(Ordering::Relaxed);
                std::thread::sleep(Duration::from_millis(start));
                self.server_up.store(true, Ordering::Relaxed);
            }
            if kind == "prefill" {
                return Outcome::Prefilled;
            }
            std::thread::sleep(self.delay);
            if cancel.load(Ordering::Relaxed) {
                return Outcome::Cancelled;
            }
            if self.fail_runs.load(Ordering::Relaxed) {
                return Outcome::Failed;
            }
            let raw = self.replies.lock().pop_front().unwrap_or_default();
            Outcome::Completion(Box::new(Completion {
                result: normalize::normalize_detailed(&raw, request),
                raw,
                hit_limit: true,
                timings: Timings::default(),
            }))
        }
        fn stop_server(&self) {
            self.stopped.store(true, Ordering::Relaxed);
        }
        fn memory(&self, query: &Query, policy: Policy) -> Lookup {
            Lookup {
                selection: memory::select(
                    &self.facts.lock(),
                    query,
                    policy,
                    chrono::Utc::now(),
                    true,
                ),
                guard: self.fact_guard.lock().clone().unwrap_or(MemoryGuard {
                    policy,
                    ..MemoryGuard::default()
                }),
            }
        }
        fn clipboard(&self) -> Option<clipboard::Snapshot> {
            self.clipboard_now.lock().clone()
        }
        fn speller(&self) -> Option<Arc<Speller>> {
            self.spelling.lock().clone()
        }
        fn window_text_ready(&self) -> bool {
            self.window_ready.load(Ordering::Relaxed)
        }
        fn read_window(&self, _: &WindowRequest) -> Option<WindowRead> {
            self.window_reads.fetch_add(1, Ordering::Relaxed);
            self.window_lines.lock().clone()
        }
        fn open_learning(&self) -> LearningOpen {
            self.learning_file.lock().clone()
        }
        fn save_learning(&self, snapshot: learning::Snapshot, done: Box<dyn FnOnce(bool) + Send>) {
            self.learning_saves.lock().push(snapshot);
            done(true);
        }
        fn forget_learning(&self, done: Box<dyn FnOnce(bool) + Send>) {
            self.forget_calls.fetch_add(1, Ordering::Relaxed);
            done(true);
        }
        fn load_measures(&self) -> (CotypingStats, UsageHistory) {
            self.measures_file.lock().clone()
        }
        fn save_measures(&self, stats: CotypingStats, usage: Option<UsageHistory>) {
            self.saved_measures.lock().push((stats, usage));
        }
    }

    struct Harness {
        host: Arc<FakeHost>,
        events: Receiver<AutocompleteUpdate>,
        autocomplete: Autocomplete,
    }

    fn harness(replies: &[&str], delay_ms: u64) -> Harness {
        let (events_tx, events) = unbounded();
        let host = Arc::new(FakeHost {
            settings: Mutex::new(Settings {
                cotyping_enabled: true,
                cotyping_debounce_ms: 20,
                ..Settings::default()
            }),
            events: events_tx,
            recording: AtomicBool::new(false),
            ready: AtomicBool::new(true),
            fail_runs: AtomicBool::new(false),
            replies: Mutex::new(replies.iter().map(|r| r.to_string()).collect()),
            delay: Duration::from_millis(delay_ms),
            requests: Mutex::new(Vec::new()),
            prompts: Mutex::new(Vec::new()),
            raw_prompts: Mutex::new(Vec::new()),
            stopped: AtomicBool::new(false),
            facts: Mutex::new(Vec::new()),
            server_up: AtomicBool::new(true),
            start_ms: AtomicU64::new(0),
            others: Mutex::new(Vec::new()),
            fact_guard: Mutex::new(None),
            clipboard_now: Mutex::new(None),
            spelling: Mutex::new(None),
            window_ready: AtomicBool::new(false),
            window_reads: AtomicU64::new(0),
            window_lines: Mutex::new(None),
            learning_file: Mutex::new(LearningOpen::Loaded(learning::Snapshot::default())),
            learning_saves: Mutex::new(Vec::new()),
            forget_calls: AtomicU64::new(0),
            measures_file: Mutex::new(Default::default()),
            saved_measures: Mutex::new(Vec::new()),
        });
        let autocomplete = Autocomplete::with_host(host.clone());
        Harness {
            host,
            events,
            autocomplete,
        }
    }

    fn context(field_id: u64, before: &str) -> FieldContext {
        FieldContext {
            field_id,
            app_name: "Text Editor".into(),
            app_id: "org.gnome.TextEditor".into(),
            before: before.into(),
            ..FieldContext::default()
        }
    }

    impl Harness {
        fn settings_changed(&self) {
            self.autocomplete
                .settings_changed(&self.host.settings.lock().clone());
        }

        fn send(&self, context: FieldContext) {
            self.autocomplete
                .handle(AutocompleteCommand::Context(context));
        }

        fn type_text(&self, field_id: u64, before: &str) {
            self.send(context(field_id, before));
        }

        fn next(&self) -> Option<AutocompleteUpdate> {
            self.events.recv_timeout(Duration::from_millis(600)).ok()
        }

        fn quiet(&self, ms: u64) -> Vec<AutocompleteUpdate> {
            std::thread::sleep(Duration::from_millis(ms));
            self.events.try_iter().collect()
        }

        fn suggestion(&self) -> String {
            loop {
                match self.next() {
                    Some(AutocompleteUpdate::Suggestion { text, .. }) => return text,
                    Some(_) => continue,
                    None => panic!("no suggestion"),
                }
            }
        }

        fn server_down(&self, ms: u64) {
            self.host.start_ms.store(ms, Ordering::Relaxed);
            self.host.server_up.store(false, Ordering::Relaxed);
        }

        fn kinds(&self) -> Vec<String> {
            self.host
                .requests
                .lock()
                .iter()
                .map(|(k, _)| k.clone())
                .collect()
        }
    }

    fn shown(text: &str, field_id: u64) -> AutocompleteUpdate {
        AutocompleteUpdate::Suggestion {
            field_id,
            text: text.into(),
            kind: SuggestionKind::Continuation,
            picker_items: Vec::new(),
            guard: None,
        }
    }

    fn accepted(field_id: u64, text: &str) -> AutocompleteCommand {
        AutocompleteCommand::Accepted {
            field_id,
            text: text.into(),
            inserted: text.into(),
        }
    }

    #[test]
    fn typing_asks_for_a_suggestion_after_the_debounce() {
        let h = harness(&[" up on the timeline"], 0);
        h.type_text(1, "Hi Ana, I wanted to follow");
        assert_eq!(h.quiet(80), vec![]);
        h.type_text(1, "Hi Ana, I wanted to follow ");
        assert_eq!(h.suggestion(), "up on the timeline");
        assert_eq!(h.kinds(), ["prefill", "fresh"]);
    }

    #[test]
    fn typing_through_and_accepting_walk_the_suggestion() {
        let h = harness(&[" up on the timeline"], 0);
        h.type_text(1, "I wanted to");
        h.type_text(1, "I wanted to follow");
        assert_eq!(h.suggestion(), " up on the timeline");
        h.type_text(1, "I wanted to follow up");
        assert_eq!(h.next(), Some(shown(" on the timeline", 1)));
        h.autocomplete.handle(accepted(1, " on"));
        assert_eq!(h.next(), Some(shown(" the timeline", 1)));
        h.type_text(1, "I wanted to follow up on");
        assert_eq!(h.next(), Some(shown(" the timeline", 1)));
        h.autocomplete.handle(accepted(1, " the timeline"));
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));
    }

    #[test]
    fn a_key_that_leaves_the_suggestion_takes_it_down() {
        let h = harness(&[" up on the timeline", " meeting"], 0);
        h.type_text(1, "I wanted to");
        h.type_text(1, "I wanted to follow");
        assert_eq!(h.suggestion(), " up on the timeline");
        h.type_text(1, "I wanted to follow t");
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));
        assert_eq!(h.suggestion(), " meeting");
    }

    #[test]
    fn a_late_result_is_shown_only_if_the_field_still_continues_it() {
        let h = harness(&[" up on the timeline"], 150);
        h.type_text(1, "I wanted to");
        h.type_text(1, "I wanted to follow");
        std::thread::sleep(Duration::from_millis(60));
        h.type_text(1, "I wanted to follow up");
        assert_eq!(h.suggestion(), " on the timeline");
        let h = harness(&[" up on the timeline", " soon"], 150);
        h.type_text(1, "I wanted to");
        h.type_text(1, "I wanted to follow");
        std::thread::sleep(Duration::from_millis(60));
        h.type_text(1, "I wanted to follow x");
        assert_eq!(h.suggestion(), " soon", "the stale result was dropped");
    }

    #[test]
    fn a_caret_move_clears_without_asking() {
        let h = harness(&[" up"], 0);
        h.type_text(1, "I wanted to");
        h.type_text(1, "I wanted to follow");
        assert_eq!(h.suggestion(), " up");
        let mut moved = context(1, "I wanted to fol");
        moved.after = "low".into();
        h.send(moved);
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));
        assert_eq!(h.quiet(100), vec![]);
        assert_eq!(h.kinds(), ["prefill", "fresh"]);
    }

    #[test]
    fn a_read_while_the_server_starts_is_answered_once_it_is_up() {
        let h = harness(&[" up on the timeline"], 0);
        h.server_down(200);
        let mut clicked = context(1, "Hi Sarah, I wanted to");
        clicked.after = " follow".into();
        h.send(clicked);
        h.type_text(1, "Hi Sarah, I wanted to follow");
        assert_eq!(h.quiet(100), vec![]);
        assert_eq!(h.next(), Some(shown(" up on the timeline", 1)));
        assert_eq!(h.kinds(), ["prefill", "fresh"]);
        assert_eq!(h.host.requests.lock()[1].1, "Hi Sarah, I wanted to follow");
    }

    #[test]
    fn a_read_dismissed_while_the_server_starts_is_not_answered() {
        let h = harness(&[" up on the timeline"], 0);
        h.server_down(150);
        h.type_text(1, "Hi Sarah, I wanted to follow");
        h.autocomplete.handle(AutocompleteCommand::Dismiss);
        assert_eq!(h.quiet(300), vec![]);
        assert_eq!(h.kinds(), ["prefill"]);
    }

    #[test]
    fn only_the_field_focused_last_is_answered_once_the_server_is_up() {
        let h = harness(&[" up on the timeline"], 0);
        h.server_down(150);
        h.type_text(1, "Notes from the review");
        h.type_text(2, "Hi Sarah, I wanted to follow");
        assert_eq!(h.next(), Some(shown(" up on the timeline", 2)));
        assert_eq!(h.quiet(100), vec![]);
        assert_eq!(h.kinds(), ["prefill", "prefill", "fresh"]);
        assert_eq!(h.host.requests.lock()[2].1, "Hi Sarah, I wanted to follow");
    }

    #[test]
    fn typing_while_the_server_starts_asks_only_once() {
        let h = harness(&[" up on the timeline", " soon"], 0);
        h.server_down(150);
        h.type_text(1, "I wanted to");
        h.type_text(1, "I wanted to follow");
        assert_eq!(h.next(), Some(shown(" up on the timeline", 1)));
        assert_eq!(h.quiet(150), vec![]);
        assert_eq!(h.kinds(), ["prefill", "fresh"]);
    }

    #[test]
    fn dismiss_takes_the_suggestion_down() {
        let h = harness(&[" up"], 0);
        h.type_text(1, "I wanted to");
        h.type_text(1, "I wanted to follow");
        assert_eq!(h.suggestion(), " up");
        h.autocomplete.handle(AutocompleteCommand::Dismiss);
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));
        assert_eq!(h.quiet(60), vec![]);
    }

    #[test]
    fn nothing_runs_when_off_excluded_recording_or_without_the_model() {
        let h = harness(&[" up"], 0);
        h.host.settings.lock().cotyping_enabled = false;
        h.type_text(1, "I wanted to");
        h.type_text(1, "I wanted to follow");
        h.host.settings.lock().cotyping_enabled = true;
        let mut excluded = context(2, "secret");
        excluded.app_name = "KeePassXC".into();
        h.send(excluded.clone());
        excluded.before = "secret t".into();
        h.send(excluded);
        let mut terminal = context(5, "cargo bui");
        terminal.app_id = "org.gnome.Console".into();
        terminal.app_name = "Console".into();
        h.send(terminal.clone());
        terminal.before = "cargo buil".into();
        h.send(terminal);
        h.host.recording.store(true, Ordering::Relaxed);
        h.type_text(3, "I wanted to");
        h.type_text(3, "I wanted to follow");
        h.host.recording.store(false, Ordering::Relaxed);
        h.host.ready.store(false, Ordering::Relaxed);
        h.type_text(4, "I wanted to");
        h.type_text(4, "I wanted to follow");
        assert_eq!(h.quiet(120), vec![]);
        assert!(h.kinds().is_empty());
    }

    #[test]
    fn an_emoji_shortcode_wins_over_the_model() {
        let h = harness(&[], 0);
        h.type_text(1, "Ship it");
        h.type_text(1, "Ship it :roc");
        assert_eq!(h.suggestion(), "🚀");
        assert_eq!(h.kinds(), ["prefill"]);
        h.autocomplete.handle(accepted(1, "🚀"));
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));
    }

    #[test]
    fn accepting_tops_the_suggestion_up_once_two_words_are_left() {
        let h = harness(&[" between the number", " of menu items"], 0);
        h.host.settings.lock().cotyping_max_words = 3;
        h.type_text(1, "The main tradeoff");
        h.type_text(1, "The main tradeoff is");
        assert_eq!(h.suggestion(), " between the number");
        h.autocomplete.handle(accepted(1, " between"));
        assert_eq!(h.next(), Some(shown(" the number", 1)));
        assert_eq!(h.next(), Some(shown(" the number of menu", 1)));
        let requests = h.host.requests.lock().clone();
        assert_eq!(
            requests.last().map(|(k, p)| (k.as_str(), p.as_str())),
            Some(("top-up", "The main tradeoff is between the number"))
        );
    }

    #[test]
    fn backspace_brings_back_the_earlier_suggestion_without_the_model() {
        let h = harness(&[" up on the timeline", " zzz"], 0);
        h.type_text(1, "I wanted to");
        h.type_text(1, "I wanted to follow");
        assert_eq!(h.suggestion(), " up on the timeline");
        h.type_text(1, "I wanted to followx");
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));
        let _ = h.suggestion();
        h.type_text(1, "I wanted to follow");
        assert_eq!(h.suggestion(), " up on the timeline");
        assert_eq!(h.kinds(), ["prefill", "fresh", "fresh"]);
    }

    #[test]
    fn turning_autocomplete_off_clears_and_stops_the_server() {
        let h = harness(&[" up"], 0);
        h.type_text(1, "I wanted to");
        h.type_text(1, "I wanted to follow");
        assert_eq!(h.suggestion(), " up");
        h.host.settings.lock().cotyping_enabled = false;
        h.settings_changed();
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));
        std::thread::sleep(Duration::from_millis(20));
        assert!(h.host.stopped.load(Ordering::Relaxed));
    }

    #[test]
    fn saved_facts_join_the_prompt_only_with_their_grant() {
        let h = harness(&[" is due by Thursday", " is due by Thursday"], 0);
        *h.host.facts.lock() = vec![memory::Item {
            id: "m:1".into(),
            title: "Laptop refresh planning".into(),
            text: "A business quote is due by Thursday.".into(),
            updated_at: chrono::Utc::now(),
            requires_meetings: true,
            requires_screen_memory: false,
            is_work_memory: false,
        }];
        h.type_text(1, "Status on the Laptop refresh: the business quote");
        h.type_text(1, "Status on the Laptop refresh: the business quote ");
        assert_eq!(h.suggestion(), "is due by Thursday");
        assert!(
            h.host
                .prompts
                .lock()
                .iter()
                .all(|p| !p.contains("saved facts"))
        );

        h.host.settings.lock().cotyping_use_meeting_memory = true;
        h.type_text(2, "Status on the Laptop refresh: the business quote");
        std::thread::sleep(Duration::from_millis(60));
        h.type_text(2, "Status on the Laptop refresh: the business quote ");
        assert_eq!(h.suggestion(), "is due by Thursday");
        let prompts = h.host.prompts.lock().clone();
        assert!(
            prompts.last().unwrap().starts_with(
                "Topic: Laptop refresh\nRelevant saved facts: A business quote is due by Thursday."
            ) || prompts
                .last()
                .unwrap()
                .starts_with("Relevant saved facts: A business quote is due by Thursday."),
            "{:?}",
            prompts.last()
        );
    }

    #[test]
    fn accepted_text_in_an_identified_document_is_learned_in_memory() {
        let h = harness(&[" the retention playbook first", " soon"], 0);
        let doc = |before: &str| FieldContext {
            field_id: 7,
            app_name: "Firefox".into(),
            app_id: "firefox".into(),
            window_title: "Q3 plan - Google Docs — Mozilla Firefox".into(),
            url: Some("https://docs.google.com/document/d/abc123/edit".into()),
            before: before.into(),
            ..FieldContext::default()
        };
        let first = "Churn in the enterprise segment grew, so we should prioritize";
        h.send(doc("Churn in the enterprise segment grew, so we should"));
        h.send(doc(first));
        assert_eq!(h.suggestion(), " the retention playbook first");
        h.autocomplete
            .handle(accepted(7, " the retention playbook first"));
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));
        h.send(doc(&format!(
            "{first} the retention playbook first.\n\nFor the enterprise segment churn"
        )));
        let _ = h.suggestion();
        let prompts = h.host.prompts.lock().clone();
        assert!(
            prompts
                .last()
                .unwrap()
                .contains("Previously accepted completion: the retention playbook first"),
            "{:?}",
            prompts.last()
        );
    }

    fn window_field(field_id: u64, before: &str) -> FieldContext {
        FieldContext {
            field_id,
            pid: 7,
            window_title: "Chat with Ana".into(),
            field_frame: Some(lokalbot_platform::autocomplete::Rect::new(
                100.0, 500.0, 400.0, 40.0,
            )),
            ..context(field_id, before)
        }
    }

    fn window_read(text: &str) -> WindowRead {
        WindowRead {
            lines: vec![window_text::Line {
                text: text.to_string(),
                frame: Frame::new(100.0, 400.0, 300.0, 20.0),
            }],
            window: Frame::new(0.0, 0.0, 800.0, 600.0),
        }
    }

    #[test]
    fn window_text_is_read_in_the_background_and_starts_the_next_prompt() {
        let h = harness(&[" soon", " later"], 0);
        h.host.window_ready.store(true, Ordering::Relaxed);
        *h.host.window_lines.lock() = Some(window_read("Ana: the cutover plan is ready"));
        h.send(window_field(1, "I will read"));
        std::thread::sleep(Duration::from_millis(60));
        h.send(window_field(1, "I will read it"));
        let _ = h.suggestion();
        let prompts = h.host.prompts.lock().clone();
        assert!(
            prompts
                .last()
                .unwrap()
                .starts_with("Visible in this window:\nAna: the cutover plan is ready"),
            "{:?}",
            prompts.last()
        );
        assert_eq!(h.host.window_reads.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn window_text_needs_its_grant_and_the_model_and_never_downloads() {
        let h = harness(&[" soon"], 0);
        *h.host.window_lines.lock() = Some(window_read("Ana: the cutover plan"));
        h.send(window_field(1, "I will read"));
        h.send(window_field(1, "I will read it"));
        let _ = h.suggestion();
        assert_eq!(h.host.window_reads.load(Ordering::Relaxed), 0);
        let h = harness(&[" soon"], 0);
        h.host.window_ready.store(true, Ordering::Relaxed);
        h.host.settings.lock().cotyping_use_window_text = false;
        h.send(window_field(1, "I will read"));
        h.send(window_field(1, "I will read it"));
        let _ = h.suggestion();
        assert_eq!(h.host.window_reads.load(Ordering::Relaxed), 0);
        let h = harness(&[" soon", " soon", " soon"], 0);
        h.host.window_ready.store(true, Ordering::Relaxed);
        let private = FieldContext {
            window_title: "Inbox - Private Browsing".into(),
            ..window_field(2, "I will read")
        };
        h.send(private.clone());
        h.send(FieldContext {
            before: "I will read it".into(),
            ..private
        });
        let browser = FieldContext {
            app_name: "Firefox".into(),
            app_id: "firefox".into(),
            ..window_field(3, "I will read")
        };
        h.send(browser.clone());
        h.send(FieldContext {
            before: "I will read it".into(),
            ..browser
        });
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(h.host.window_reads.load(Ordering::Relaxed), 0);
        let own = FieldContext {
            app_id: SELF_APP_ID.into(),
            ..window_field(4, "I will read")
        };
        h.send(own);
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(h.host.window_reads.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn revoking_the_window_grant_forgets_the_text() {
        let h = harness(&[" soon", " later"], 0);
        h.host.window_ready.store(true, Ordering::Relaxed);
        *h.host.window_lines.lock() = Some(window_read("Ana: the cutover plan is ready"));
        h.send(window_field(1, "I will read"));
        std::thread::sleep(Duration::from_millis(60));
        h.host.settings.lock().cotyping_use_window_text = false;
        h.settings_changed();
        std::thread::sleep(Duration::from_millis(20));
        h.send(window_field(1, "I will read it"));
        let _ = h.suggestion();
        assert!(
            h.host
                .prompts
                .lock()
                .iter()
                .last()
                .is_none_or(|p| !p.contains("cutover"))
        );
    }

    #[test]
    fn a_fresh_related_copy_joins_the_prompt_only_with_its_grant() {
        let h = harness(&[" soon", " later", " again"], 0);
        h.host.settings.lock().cotyping_use_clipboard = true;
        h.settings_changed();
        std::thread::sleep(Duration::from_millis(20));
        let copied = |count: u64| clipboard::Snapshot {
            count,
            text: "The cutover moved to Thursday".to_string(),
        };
        *h.host.clipboard_now.lock() = Some(copied(1));
        h.type_text(1, "About the cutover");
        h.type_text(1, "About the cutover ");
        assert_eq!(h.suggestion(), "soon");
        assert!(
            h.host
                .prompts
                .lock()
                .iter()
                .all(|p| !p.contains("clipboard"))
        );
        *h.host.clipboard_now.lock() = Some(copied(2));
        h.type_text(1, "About the cutover t");
        let _ = h.suggestion();
        assert!(
            h.host
                .prompts
                .lock()
                .last()
                .unwrap()
                .contains("On the clipboard: The cutover moved to Thursday"),
            "{:?}",
            h.host.prompts.lock().last()
        );
        h.host.settings.lock().cotyping_use_clipboard = false;
        h.settings_changed();
        std::thread::sleep(Duration::from_millis(20));
        h.type_text(1, "About the cutover tt");
        let _ = h.suggestion();
        assert!(!h.host.prompts.lock().last().unwrap().contains("clipboard"));
    }

    #[test]
    fn emoji_and_macros_follow_their_settings() {
        let h = harness(&[" reply"], 0);
        h.host.settings.lock().cotyping_emoji = false;
        h.type_text(1, "Ship it");
        h.type_text(1, "Ship it :roc");
        assert_eq!(h.suggestion(), " reply");

        let h = harness(&[], 0);
        h.type_text(1, "Total");
        h.type_text(1, "Total /5+5");
        let Some(AutocompleteUpdate::Suggestion { text, kind, .. }) = h.next() else {
            panic!("no suggestion");
        };
        assert_eq!(text, "10");
        assert_eq!(
            kind,
            SuggestionKind::Macro {
                query: "5+5".into(),
                preview: "= 10".into()
            }
        );
        assert_eq!(h.kinds(), ["prefill"]);
        h.autocomplete.handle(accepted(1, "10"));
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));

        let h = harness(&[" and more"], 0);
        h.host.settings.lock().cotyping_macros = false;
        h.type_text(1, "Total");
        h.type_text(1, "Total /5+5");
        assert_eq!(h.suggestion(), " and more");
    }

    struct TwoWords;
    impl SpellSource for TwoWords {
        fn languages(&self) -> Vec<String> {
            vec!["en_US".into()]
        }
        fn is_typo(&self, word: &str) -> bool {
            !matches!(word, "follow" | "hello")
        }
        fn guesses(&self, word: &str) -> Vec<String> {
            if word == "folow" {
                vec!["follow".into()]
            } else {
                Vec::new()
            }
        }
        fn is_completable_prefix(&self, word: &str) -> bool {
            "follow".starts_with(word) && word.len() < 6
        }
    }

    #[test]
    fn a_typo_is_offered_before_the_model_and_counts_when_fixed() {
        let h = harness(&[" up", " up"], 0);
        *h.host.spelling.lock() = Some(Arc::new(Speller::new(Arc::new(TwoWords))));
        h.type_text(1, "I");
        h.type_text(1, "I folow");
        let Some(AutocompleteUpdate::Suggestion { text, kind, .. }) = h.next() else {
            panic!("no suggestion");
        };
        assert_eq!(text, "follow");
        assert_eq!(
            kind,
            SuggestionKind::Correction {
                typo: "folow".into()
            }
        );
        assert_eq!(h.kinds(), ["prefill"]);
        h.autocomplete.handle(accepted(1, "follow"));
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(
            h.host
                .saved_measures
                .lock()
                .last()
                .and_then(|(_, usage)| usage.clone())
                .and_then(|usage| usage.days.values().next().map(|d| d.typos_fixed)),
            Some(1)
        );

        let h = harness(&["w up"], 0);
        *h.host.spelling.lock() = Some(Arc::new(Speller::new(Arc::new(TwoWords))));
        h.type_text(1, "I");
        h.type_text(1, "I follo");
        assert_eq!(h.suggestion(), "w up");
        let h = harness(&[" up"], 0);
        *h.host.spelling.lock() = Some(Arc::new(Speller::new(Arc::new(TwoWords))));
        h.type_text(1, "I");
        h.type_text(1, "I qqq");
        assert_eq!(h.quiet(80), vec![]);
        assert_eq!(h.kinds(), ["prefill"]);
    }

    #[test]
    fn the_seam_guard_uses_the_dictionary() {
        let h = harness(&["w up"], 0);
        *h.host.spelling.lock() = Some(Arc::new(Speller::new(Arc::new(TwoWords))));
        h.type_text(1, "I");
        h.type_text(1, "I follo");
        assert_eq!(h.suggestion(), "w up");
        let h = harness(&["xx up"], 0);
        *h.host.spelling.lock() = Some(Arc::new(Speller::new(Arc::new(TwoWords))));
        h.type_text(1, "I");
        h.type_text(1, "I follo");
        assert_eq!(h.quiet(80), vec![]);
    }

    #[test]
    fn an_integrated_terminal_gets_nothing_unless_allowed() {
        let h = harness(&[" up"], 0);
        let terminal = |before: &str| FieldContext {
            integrated_terminal: true,
            ..context(1, before)
        };
        h.send(terminal("cargo"));
        h.send(terminal("cargo b"));
        assert_eq!(h.quiet(80), vec![]);
        assert!(h.kinds().is_empty());
        h.host
            .settings
            .lock()
            .cotyping_suggest_in_integrated_terminals = true;
        h.send(terminal("cargo bu"));
        h.send(terminal("cargo bui"));
        assert_eq!(h.suggestion(), " up");
    }

    #[test]
    fn languages_notes_and_app_context_reach_the_prompt() {
        let h = harness(&[" soon"], 0);
        {
            let mut settings = h.host.settings.lock();
            settings.cotyping_languages = "English, German".into();
            settings.cotyping_extended_context = "Atlas is our CRM.".into();
            settings.cotyping_use_app_context = false;
        }
        let titled = |before: &str| FieldContext {
            app_name: "Firefox".into(),
            app_id: "firefox".into(),
            url: Some("https://example.com/".into()),
            window_title: "Quarterly plan - Mozilla Firefox".into(),
            ..context(1, before)
        };
        h.send(titled("About the plan"));
        h.send(titled("About the plan,"));
        let _ = h.suggestion();
        let prompts = h.host.prompts.lock().clone();
        let prompt = prompts.last().unwrap();
        assert!(prompt.contains("The text is usually written in English, German."));
        assert!(prompt.contains("Notes the writer keeps in mind: Atlas is our CRM."));
        assert!(!prompt.contains("Quarterly plan"), "{prompt}");
    }

    #[test]
    fn a_source_edited_after_the_lookup_takes_the_suggestion_down() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("notes.md");
        std::fs::write(&source, "A business quote is due by Thursday.").unwrap();
        let policy = Policy {
            meetings: true,
            screen_derived: false,
        };
        let h = harness(&[" is due by Thursday", " zzz"], 0);
        h.host.settings.lock().cotyping_use_meeting_memory = true;
        *h.host.fact_guard.lock() = Some(MemoryGuard::stamp(policy, dir.path(), [source.clone()]));
        *h.host.facts.lock() = vec![memory::Item {
            id: "m:1".into(),
            title: "Laptop refresh planning".into(),
            text: "A business quote is due by Thursday.".into(),
            updated_at: chrono::Utc::now(),
            requires_meetings: true,
            requires_screen_memory: false,
            is_work_memory: false,
        }];
        h.type_text(1, "Status on the Laptop refresh: the business quote");
        std::thread::sleep(Duration::from_millis(60));
        h.type_text(1, "Status on the Laptop refresh: the business quote ");
        let Some(AutocompleteUpdate::Suggestion { guard, .. }) = h.next() else {
            panic!("no suggestion");
        };
        assert!(guard.is_some(), "the desktop can check it again at accept");
        std::fs::write(&source, "It moved.").unwrap();
        h.type_text(1, "Status on the Laptop refresh: the business quote is");
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));
    }

    fn google_doc(before: &str) -> FieldContext {
        FieldContext {
            field_id: 7,
            app_name: "Firefox".into(),
            app_id: "firefox".into(),
            window_title: "Q3 plan - Google Docs — Mozilla Firefox".into(),
            url: Some("https://docs.google.com/document/d/abc123/edit".into()),
            before: before.into(),
            ..FieldContext::default()
        }
    }

    #[test]
    fn accepted_text_is_saved_only_with_the_store_open_and_learning_on() {
        let first = "Churn in the enterprise segment grew, so we should prioritize";
        let h = harness(&[" the retention playbook first"], 0);
        h.send(google_doc(
            "Churn in the enterprise segment grew, so we should",
        ));
        h.send(google_doc(first));
        assert_eq!(h.suggestion(), " the retention playbook first");
        h.autocomplete
            .handle(accepted(7, " the retention playbook first"));
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));
        std::thread::sleep(Duration::from_millis(40));
        let saves = h.host.learning_saves.lock().clone();
        assert_eq!(
            saves.last().map(|s| s.examples[0].accepted_text.as_str()),
            Some("the retention playbook first")
        );

        let h = harness(&[" the retention playbook first"], 0);
        h.host.settings.lock().cotyping_use_local_learning = false;
        h.send(google_doc(
            "Churn in the enterprise segment grew, so we should",
        ));
        h.send(google_doc(first));
        let _ = h.suggestion();
        h.autocomplete
            .handle(accepted(7, " the retention playbook first"));
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));
        std::thread::sleep(Duration::from_millis(40));
        assert!(h.host.learning_saves.lock().is_empty());
    }

    #[test]
    fn turning_learning_or_autocomplete_off_and_on_again_drops_only_the_ranking_terms() {
        let off: [fn(&mut Settings); 2] = [
            |settings| settings.cotyping_use_local_learning = false,
            |settings| settings.cotyping_enabled = false,
        ];
        for turn_off in off {
            let h = harness(&[], 0);
            let (sender, receiver) = unbounded();
            let autocomplete = Autocomplete {
                sender: sender.clone(),
                thread: None,
            };
            let mut worker = Worker::new(h.host.clone(), sender);
            let on = h.host.settings.lock().clone();
            let field = google_doc("renewal contract review");
            let place = place(&field, &field.before, &on);
            let now = chrono::Utc::now();
            worker.learning.record(&place, "the usual next step", now);
            assert_eq!(worker.learning.examples(&place, 1, now).len(), 1);
            let handle_queued = |worker: &mut Worker| {
                for message in receiver.try_iter() {
                    if let Message::SettingsChanged { learning_off } = message {
                        worker.on_settings_changed(learning_off);
                    }
                }
            };

            autocomplete.settings_changed(&on);
            handle_queued(&mut worker);
            assert!(worker.learning.holds_ranking_terms());

            let mut changed = on.clone();
            turn_off(&mut changed);
            autocomplete.settings_changed(&changed);
            autocomplete.settings_changed(&on);
            handle_queued(&mut worker);
            assert!(!worker.learning.holds_ranking_terms());
            assert_eq!(worker.learning.len(), 1);
        }
    }

    #[test]
    fn a_store_that_cannot_open_says_so_and_is_never_written_over() {
        let first = "Churn in the enterprise segment grew, so we should prioritize";
        let h = harness(&[" the retention playbook first"], 0);
        *h.host.learning_file.lock() = LearningOpen::Blocked("cannot open".into());
        h.send(google_doc(
            "Churn in the enterprise segment grew, so we should",
        ));
        std::thread::sleep(Duration::from_millis(30));
        h.send(google_doc(first));
        let _ = h.suggestion();
        h.autocomplete
            .handle(accepted(7, " the retention playbook first"));
        assert_eq!(h.next(), Some(AutocompleteUpdate::Clear));
        std::thread::sleep(Duration::from_millis(40));
        assert!(h.host.learning_saves.lock().is_empty());
        assert!(h.host.others.lock().iter().any(|update| matches!(
            update,
            AutocompleteUpdate::Learning(AutocompleteLearning {
                problem: Some(_),
                ..
            })
        )));
        h.autocomplete.handle(AutocompleteCommand::ForgetLearned);
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(h.host.forget_calls.load(Ordering::Relaxed), 1);
        assert!(h.host.others.lock().iter().any(|update| matches!(
            update,
            AutocompleteUpdate::Learning(AutocompleteLearning {
                problem: None,
                forgetting: false,
                forgotten: Some(true)
            })
        )));
    }

    #[test]
    fn a_sealed_file_opens_only_with_its_key_and_is_otherwise_left_alone() {
        let key = [7u8; 32];
        let other = [8u8; 32];
        let snapshot = learning::Snapshot {
            examples: vec![learning::Example {
                id: uuid::Uuid::new_v4(),
                created_at: chrono::DateTime::from_timestamp(1_793_307_200, 0).unwrap(),
                app_name: "Firefox".into(),
                bundle_id: Some("firefox".into()),
                surface_class: "browser".into(),
                context_hint: None,
                prefix_tail: "we should".into(),
                accepted_text: "prioritize retention".into(),
                scope_key: Some("abc".into()),
            }],
            personalization: Default::default(),
        };
        let sealed = lokalbot_core::screen::seal_image(
            &key,
            serde_json::to_string(&snapshot).unwrap().as_bytes(),
        )
        .unwrap();
        assert_eq!(
            sealed.len(),
            12 + serde_json::to_vec(&snapshot).unwrap().len() + 16
        );
        assert_eq!(
            open_sealed_learning(&sealed, Some(key)),
            LearningOpen::Loaded(snapshot)
        );
        let blocked = LearningOpen::Blocked(learning_blocked_message());
        assert_eq!(open_sealed_learning(&sealed, Some(other)), blocked);
        assert_eq!(open_sealed_learning(&sealed, None), blocked);
        assert_eq!(open_sealed_learning(b"junk", Some(key)), blocked);
        let not_json = lokalbot_core::screen::seal_image(&key, b"not json").unwrap();
        assert_eq!(open_sealed_learning(&not_json, Some(key)), blocked);
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            open_learning_file(dir.path()),
            LearningOpen::Loaded(learning::Snapshot::default())
        );
    }

    #[test]
    fn the_store_is_not_opened_outside_an_identified_document() {
        let h = harness(&[" up"], 0);
        *h.host.learning_file.lock() = LearningOpen::Blocked("cannot open".into());
        h.type_text(1, "I wanted to");
        h.type_text(1, "I wanted to follow");
        let _ = h.suggestion();
        assert!(!h.host.others.lock().iter().any(|update| matches!(
            update,
            AutocompleteUpdate::Learning(AutocompleteLearning {
                problem: Some(_),
                ..
            })
        )));
    }

    #[test]
    fn statistics_count_other_apps_and_never_the_practice_editor() {
        let h = harness(&[" up on the plan"], 0);
        h.type_text(1, "I wanted to");
        h.type_text(1, "I wanted to follow");
        let _ = h.suggestion();
        h.autocomplete.handle(AutocompleteCommand::Accepted {
            field_id: 1,
            text: " up".into(),
            inserted: " up".into(),
        });
        std::thread::sleep(Duration::from_millis(30));
        let measures = |h: &Harness| {
            h.host
                .others
                .lock()
                .iter()
                .rev()
                .find_map(|update| match update {
                    AutocompleteUpdate::Measures(measures) => Some(measures.clone()),
                    _ => None,
                })
                .unwrap()
        };
        let counted = measures(&h);
        assert_eq!(counted.stats.generations, 1);
        assert_eq!(counted.stats.accepts, 1);
        assert_eq!(counted.stats.chars_accepted, 3);
        let day = counted.usage.days.values().next().unwrap();
        assert_eq!(day.suggestions.shown, 1);
        assert_eq!(day.suggestions.used, 1);
        assert_eq!(day.suggestions.words, 1);
        assert_eq!(day.surfaces["other"].shown, 1);
        assert_eq!(
            day.models.keys().next().map(String::as_str),
            Some("gemma4-e2b-lokalbot-v4-q5")
        );

        let h = harness(&[" up on the plan"], 0);
        let own = |before: &str| FieldContext {
            app_id: SELF_APP_ID.into(),
            ..context(1, before)
        };
        h.send(own("I wanted to"));
        h.send(own("I wanted to follow"));
        let _ = h.suggestion();
        h.autocomplete.handle(accepted(1, " up"));
        std::thread::sleep(Duration::from_millis(30));
        let practiced = measures(&h);
        assert_eq!(practiced.stats, CotypingStats::default());
        assert!(practiced.usage.is_empty());
    }

    #[test]
    fn a_failed_request_counts_as_an_error_and_clearing_leaves_the_other_counters() {
        let h = harness(&[" up on the plan"], 0);
        h.type_text(1, "I wanted to");
        h.type_text(1, "I wanted to follow");
        assert_eq!(h.suggestion(), " up on the plan");
        h.autocomplete.handle(accepted(1, " up"));
        h.host.fail_runs.store(true, Ordering::Relaxed);
        h.type_text(1, "I wanted to follow up ");
        h.type_text(1, "I wanted to follow up soon");
        let wait_for_measures =
            |predicate: &dyn Fn(&AutocompleteMeasures) -> bool| -> AutocompleteMeasures {
                let deadline = Instant::now() + Duration::from_secs(2);
                loop {
                    if let Some(found) =
                        h.host
                            .others
                            .lock()
                            .iter()
                            .rev()
                            .find_map(|update| match update {
                                AutocompleteUpdate::Measures(measures) => {
                                    Some(measures.as_ref().clone())
                                }
                                _ => None,
                            })
                        && predicate(&found)
                    {
                        return found;
                    }
                    assert!(
                        Instant::now() < deadline,
                        "measures did not reach expected state"
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
            };
        let after_error = wait_for_measures(&|m| m.stats.generations >= 1 && m.stats.errors == 1);
        assert_eq!(after_error.stats.errors, 1);
        assert_eq!(after_error.stats.generations, 1);
        assert!(!after_error.usage.is_empty());

        h.autocomplete.handle(AutocompleteCommand::ClearUsage);
        let after_clear = wait_for_measures(&|m| m.usage.is_empty());
        assert_eq!(after_clear.stats.generations, 1);
        assert_eq!(after_clear.stats.errors, 1);

        h.autocomplete.handle(AutocompleteCommand::ResetMeasures);
        let after_reset = wait_for_measures(&|m| m.stats == CotypingStats::default());
        assert_eq!(after_reset.stats, CotypingStats::default());
        assert!(after_reset.usage.is_empty());
    }

    #[test]
    fn excluded_apps_match_names_and_ids() {
        assert!(is_excluded(
            "1Password, KeePassXC",
            "KeePassXC",
            "keepassxc"
        ));
        assert!(is_excluded("bitwarden", "", "com.bitwarden.desktop"));
        assert!(!is_excluded("1Password", "LokalBot", "lokalbot"));
        assert!(!is_excluded(" , ", "Anything", "x"));
        let _ = Normalized::shown("");
    }

    #[test]
    fn below_line_after_updates_stay_quiet() {
        let h = harness(&[" check the logs", " unexpected"], 0);
        let mut edited = context(7, "Hey");
        edited.after = "\nFormatting toolbar".into();
        h.autocomplete
            .handle(AutocompleteCommand::Context(edited.clone()));
        edited.before = "Hey please ".into();
        h.autocomplete
            .handle(AutocompleteCommand::Context(edited.clone()));
        assert_eq!(h.suggestion(), "check the logs");
        assert_eq!(h.kinds(), ["prefill", "fresh"]);

        edited.after = "\nUpdated live preview below".into();
        h.autocomplete.handle(AutocompleteCommand::Context(edited));
        assert_eq!(h.suggestion(), "check the logs");
        assert_eq!(h.kinds(), ["prefill", "fresh"]);
    }

    #[test]
    fn synonyms_respect_private_windows_excluded_domains_and_apps_and_use_raw_prompt() {
        let h = harness(&[" rapid\n2. swift\n3. quick", " brisk\n2. speedy"], 0);
        {
            let mut settings = h.host.settings.lock();
            settings.cotyping_selection_synonyms = true;
            settings.cotyping_excluded_domains = "bank.example.com".into();
            settings.cotyping_excluded_apps = "SecretApp".into();
            settings.cotyping_app_overrides = vec![lokalbot_core::settings::CotypingAppOverride {
                app_identifier: "blocked-note".into(),
                display_name: "BlockedNote".into(),
                mode: lokalbot_core::settings::CotypingAppMode::Disabled,
                complete_in_code_editors: false,
                complete_in_terminal: false,
            }];
        }
        for (app_name, app_id, window_title, url) in [
            (
                "Google Chrome",
                "google-chrome",
                "Inbox - Incognito",
                Some("https://mail.example.com"),
            ),
            (
                "Google Chrome",
                "google-chrome",
                "Banking",
                Some("https://app.bank.example.com/transfer"),
            ),
            ("Google Chrome", "google-chrome", "Untitled", None),
            ("SecretApp", "secret-app", "Doc", None),
            ("BlockedNote", "blocked-note", "Note", None),
        ] {
            h.autocomplete.handle(AutocompleteCommand::RequestSynonyms {
                field_id: 1,
                app_name: app_name.into(),
                app_id: app_id.into(),
                window_title: window_title.into(),
                url: url.map(str::to_string),
                before: "This was very ".into(),
                selected: "fast".into(),
                after: " today.".into(),
                is_integrated_terminal: false,
                is_code_buffer: false,
                force_activated: true,
            });
        }
        for (is_integrated_terminal, is_code_buffer) in [(true, false), (false, true)] {
            h.autocomplete.handle(AutocompleteCommand::RequestSynonyms {
                field_id: 1,
                app_name: "Visual Studio Code".into(),
                app_id: "code".into(),
                window_title: "main.rs".into(),
                url: None,
                before: "This was very ".into(),
                selected: "fast".into(),
                after: " today.".into(),
                is_integrated_terminal,
                is_code_buffer,
                force_activated: false,
            });
        }
        assert!(h.host.raw_prompts.lock().is_empty());
        h.autocomplete.handle(AutocompleteCommand::RequestSynonyms {
            field_id: 2,
            app_name: "Google Chrome".into(),
            app_id: "google-chrome".into(),
            window_title: "Draft".into(),
            url: Some("https://docs.example.com/draft".into()),
            before: "This was very ".into(),
            selected: "fast".into(),
            after: " today.".into(),
            is_integrated_terminal: false,
            is_code_buffer: false,
            force_activated: false,
        });
        assert_eq!(h.suggestion(), "rapid");
        assert_eq!(h.kinds(), ["synonyms"]);
        assert_eq!(*h.host.raw_prompts.lock(), [true]);

        h.autocomplete.handle(AutocompleteCommand::RequestSynonyms {
            field_id: 3,
            app_name: "Visual Studio Code".into(),
            app_id: "code".into(),
            window_title: "main.rs".into(),
            url: None,
            before: "This was very ".into(),
            selected: "fast".into(),
            after: " today.".into(),
            is_integrated_terminal: true,
            is_code_buffer: false,
            force_activated: true,
        });
        assert_eq!(h.suggestion(), "brisk");
        assert_eq!(*h.host.raw_prompts.lock(), [true, true]);
    }

    #[test]
    fn privacy_settings_track_remote_autocomplete_origins_and_backend() {
        let mut a = Settings {
            cotyping_enabled: true,
            cotyping_backend: CotypingBackend::Server,
            cotyping_server_base_url: "https://ac.example.com/v1".into(),
            cotyping_server_model: "tiny".into(),
            approved_remote_autocomplete_origins: vec!["https://ac.example.com".into()],
            ..Settings::default()
        };
        let before = PrivacySettings::of(&a);
        a.approved_remote_autocomplete_origins.clear();
        assert_ne!(before, PrivacySettings::of(&a));

        let mut b = Settings {
            cotyping_enabled: true,
            cotyping_backend: CotypingBackend::Server,
            cotyping_server_base_url: "https://ac.example.com/v1".into(),
            cotyping_server_model: "tiny".into(),
            approved_remote_autocomplete_origins: vec!["https://ac.example.com".into()],
            ..Settings::default()
        };
        let before_b = PrivacySettings::of(&b);
        b.cotyping_backend = CotypingBackend::OnDevice;
        assert_ne!(before_b, PrivacySettings::of(&b));

        let local_before = Settings {
            cotyping_enabled: true,
            cotyping_backend: CotypingBackend::OnDevice,
            approved_remote_autocomplete_origins: vec!["https://unused.example.com".into()],
            ..Settings::default()
        };
        let mut local_after = local_before.clone();
        local_after.approved_remote_autocomplete_origins.clear();
        assert_eq!(
            PrivacySettings::of(&local_before),
            PrivacySettings::of(&local_after)
        );

        let mut other_approved = Settings {
            cotyping_enabled: true,
            cotyping_backend: CotypingBackend::Server,
            cotyping_server_base_url: "https://ac.example.com/v1".into(),
            cotyping_server_model: "tiny".into(),
            approved_remote_autocomplete_origins: vec![
                "https://ac.example.com".into(),
                "https://unused.example.com".into(),
            ],
            ..Settings::default()
        };
        let before_other = PrivacySettings::of(&other_approved);
        other_approved
            .approved_remote_autocomplete_origins
            .retain(|o| o != "https://unused.example.com");
        assert_eq!(before_other, PrivacySettings::of(&other_approved));
    }

    struct WriterBackedHost {
        settings: Settings,
        root: std::path::PathBuf,
        key: [u8; 32],
        writes: Sender<Write>,
        forgotten_tx: Sender<bool>,
    }

    impl Host for WriterBackedHost {
        fn settings(&self) -> Settings {
            self.settings.clone()
        }
        fn emit(&self, update: AutocompleteUpdate) {
            if let AutocompleteUpdate::Learning(AutocompleteLearning {
                forgetting: false,
                forgotten: Some(ok),
                ..
            }) = update
            {
                let _ = self.forgotten_tx.send(ok);
            }
        }
        fn recording(&self) -> bool {
            false
        }
        fn ready(&self, _: &Settings) -> bool {
            false
        }
        fn server_running(&self) -> bool {
            false
        }
        fn run(&self, _: &JobKind, _: &Settings, _: &AtomicBool) -> Outcome {
            Outcome::NotReady
        }
        fn stop_server(&self) {}
        fn memory(&self, _: &Query, _: Policy) -> Lookup {
            Lookup::default()
        }
        fn open_learning(&self) -> LearningOpen {
            let path = self.root.join(learning::FILE_NAME);
            let Ok(sealed) = std::fs::read(&path) else {
                return LearningOpen::Loaded(learning::Snapshot::default());
            };
            open_sealed_learning(&sealed, Some(self.key))
        }
        fn save_learning(&self, snapshot: learning::Snapshot, done: Box<dyn FnOnce(bool) + Send>) {
            if let Err(err) = self.writes.send(Write::Learning { snapshot, done })
                && let Write::Learning { done, .. } = err.0
            {
                done(false);
            }
        }
        fn forget_learning(&self, done: Box<dyn FnOnce(bool) + Send>) {
            let _ = self.writes.send(Write::ForgetLearning(done));
        }
        fn prune_learning_file(
            &self,
            now: chrono::DateTime<chrono::Utc>,
            done: Box<dyn FnOnce(anyhow::Result<bool>) + Send>,
        ) {
            let _ = self.writes.send(Write::PruneLearningFile { now, done });
        }
        fn save_pruned_learning(
            &self,
            snapshot: learning::Snapshot,
            done: Box<dyn FnOnce(anyhow::Result<bool>) + Send>,
        ) {
            let _ = self
                .writes
                .send(Write::PruneLearningSnapshot { snapshot, done });
        }
        fn flush(&self) {
            let (done, finished) = crossbeam_channel::bounded(1);
            let _ = self.writes.send(Write::Flush(done));
            let _ = finished.recv_timeout(Duration::from_secs(2));
        }
    }

    #[test]
    fn forget_racing_with_retention_prune_never_resurrects_forgotten_learning() {
        let dir = tempfile::tempdir().unwrap();
        let key = [5u8; 32];
        let now = chrono::Utc::now();
        let example = |age_days: i64, text: &str| learning::Example {
            id: uuid::Uuid::new_v4(),
            created_at: now - chrono::Duration::days(age_days),
            app_name: "Firefox".into(),
            bundle_id: Some("firefox".into()),
            surface_class: "browser".into(),
            context_hint: None,
            prefix_tail: "hello world ".into(),
            accepted_text: text.into(),
            scope_key: Some("scope-1".into()),
        };
        let snapshot = learning::Snapshot {
            examples: vec![
                example(learning::RETENTION_DAYS + 2, "expired text"),
                example(2, "fresh text"),
            ],
            personalization: Default::default(),
        };
        let path = dir.path().join(learning::FILE_NAME);
        save_learning_file_with(dir.path(), &snapshot, || Ok(key)).unwrap();
        assert!(path.exists());

        let (entered_tx, entered_rx) = crossbeam_channel::bounded(1);
        let (release_tx, release_rx) = crossbeam_channel::bounded(1);
        let armed = Arc::new(AtomicBool::new(true));
        let armed_for_key = armed.clone();
        let writes = start_writer_with(
            dir.path().to_path_buf(),
            || {},
            move |create| {
                assert!(!create, "retention prune must not create a keyring entry");
                if armed_for_key.swap(false, Ordering::SeqCst) {
                    let _ = entered_tx.send(());
                    let _ = release_rx.recv();
                }
                Ok(key)
            },
        )
        .unwrap();
        let (forgotten_tx, forgotten_rx) = crossbeam_channel::unbounded();
        let host = Arc::new(WriterBackedHost {
            settings: Settings {
                cotyping_enabled: true,
                cotyping_use_local_learning: true,
                ..Settings::default()
            },
            root: dir.path().to_path_buf(),
            key,
            writes,
            forgotten_tx,
        });
        let mut autocomplete = Autocomplete::with_host(host);
        let pruner = autocomplete.pruner();

        let prune_thread = std::thread::spawn(move || pruner.prune(now));
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        autocomplete.handle(AutocompleteCommand::ForgetLearned);
        assert!(
            forgotten_rx
                .recv_timeout(Duration::from_millis(80))
                .is_err()
        );

        release_tx.send(()).unwrap();
        assert!(prune_thread.join().unwrap().unwrap());
        assert_eq!(forgotten_rx.recv_timeout(Duration::from_secs(2)), Ok(true));
        assert!(!path.exists());

        let pruner = autocomplete.pruner();
        assert!(!pruner.prune(now).unwrap());
        assert!(!path.exists());
        autocomplete.stop();
        assert!(!path.exists());
    }

    #[test]
    fn retention_prune_in_ready_state_updates_memory_and_serializes_with_forget() {
        let dir = tempfile::tempdir().unwrap();
        let key = [6u8; 32];
        let now = chrono::Utc::now();
        let field = google_doc("Churn in the enterprise segment grew, so we should prioritize");
        let scope_key = place(&field, &field.before, &Settings::default())
            .scope_key()
            .unwrap();
        let example = |age_days: i64, text: &str| learning::Example {
            id: uuid::Uuid::new_v4(),
            created_at: now - chrono::Duration::days(age_days),
            app_name: "Firefox".into(),
            bundle_id: Some("firefox".into()),
            surface_class: "browser".into(),
            context_hint: None,
            prefix_tail: "Churn in the enterprise segment grew, so we should".into(),
            accepted_text: text.into(),
            scope_key: Some(scope_key.clone()),
        };
        let snapshot = learning::Snapshot {
            examples: vec![
                example(learning::RETENTION_DAYS - 1, "soon expiring"),
                example(1, "still fresh"),
            ],
            personalization: Default::default(),
        };
        let path = dir.path().join(learning::FILE_NAME);
        save_learning_file_with(dir.path(), &snapshot, || Ok(key)).unwrap();

        let (entered_tx, entered_rx) = crossbeam_channel::bounded(1);
        let (release_tx, release_rx) = crossbeam_channel::bounded(1);
        let armed = Arc::new(AtomicBool::new(false));
        let armed_for_key = armed.clone();
        let writes = start_writer_with(
            dir.path().to_path_buf(),
            || {},
            move |create| {
                if !create && armed_for_key.swap(false, Ordering::SeqCst) {
                    let _ = entered_tx.send(());
                    let _ = release_rx.recv();
                }
                Ok(key)
            },
        )
        .unwrap();
        let (forgotten_tx, forgotten_rx) = crossbeam_channel::unbounded();
        let host = Arc::new(WriterBackedHost {
            settings: Settings {
                cotyping_enabled: true,
                cotyping_use_local_learning: true,
                cotyping_debounce_ms: 5,
                ..Settings::default()
            },
            root: dir.path().to_path_buf(),
            key,
            writes,
            forgotten_tx,
        });
        let (sender, receiver) = unbounded();
        let mut worker = Worker::new(host.clone(), sender.clone());
        let open = host.open_learning();
        worker.on_learning_opened(0, open);
        assert_eq!(worker.learning_state, LearningState::Ready);
        assert_eq!(worker.learning.len(), 2);

        let later = now + chrono::Duration::days(2);
        let (reply_tx, reply_rx) = crossbeam_channel::bounded(1);
        armed.store(true, Ordering::SeqCst);
        worker.on_prune_learning(later, reply_tx);
        assert_eq!(worker.learning.len(), 1);
        assert_eq!(
            worker.learning.snapshot().examples[0].accepted_text,
            "still fresh"
        );
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();

        worker.forget_learned();
        assert!(worker.learning.is_empty());
        assert!(
            forgotten_rx
                .recv_timeout(Duration::from_millis(80))
                .is_err()
        );

        release_tx.send(()).unwrap();
        assert!(
            reply_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .unwrap()
        );
        let mut forgotten_seen = false;
        let deadline = Instant::now() + Duration::from_secs(2);
        while !forgotten_seen && Instant::now() < deadline {
            if let Ok(msg) = receiver.recv_timeout(Duration::from_millis(50)) {
                match msg {
                    Message::LearningForgotten(ok) => {
                        worker.on_learning_forgotten(ok);
                        forgotten_seen = ok;
                    }
                    Message::LearningSaved {
                        generation,
                        seq,
                        ok,
                    } => {
                        worker.on_learning_saved(generation, seq, ok);
                    }
                    _ => {}
                }
            }
        }
        assert!(forgotten_seen);
        assert!(!path.exists());
        assert!(worker.learning.is_empty());
        worker.shut_down();
        assert!(!path.exists());
    }

    struct OpeningLearningHost {
        settings: Mutex<Settings>,
        root: std::path::PathBuf,
        key: [u8; 32],
        writes: Sender<Write>,
        open_entered: Sender<()>,
        open_release: Receiver<()>,
        forget_ok: AtomicBool,
    }

    impl Host for OpeningLearningHost {
        fn settings(&self) -> Settings {
            self.settings.lock().clone()
        }
        fn emit(&self, _: AutocompleteUpdate) {}
        fn recording(&self) -> bool {
            false
        }
        fn ready(&self, _: &Settings) -> bool {
            true
        }
        fn server_running(&self) -> bool {
            true
        }
        fn run(&self, _: &JobKind, _: &Settings, _: &AtomicBool) -> Outcome {
            Outcome::Prefilled
        }
        fn stop_server(&self) {}
        fn memory(&self, _: &Query, _: Policy) -> Lookup {
            Lookup::default()
        }
        fn open_learning(&self) -> LearningOpen {
            let path = self.root.join(learning::FILE_NAME);
            let open = match std::fs::read(&path) {
                Ok(sealed) => open_sealed_learning(&sealed, Some(self.key)),
                Err(_) => LearningOpen::Loaded(learning::Snapshot::default()),
            };
            let _ = self.open_entered.send(());
            let _ = self.open_release.recv();
            open
        }
        fn save_learning(&self, snapshot: learning::Snapshot, done: Box<dyn FnOnce(bool) + Send>) {
            if let Err(err) = self.writes.send(Write::Learning { snapshot, done })
                && let Write::Learning { done, .. } = err.0
            {
                done(false);
            }
        }
        fn forget_learning(&self, done: Box<dyn FnOnce(bool) + Send>) {
            done(self.forget_ok.load(Ordering::Relaxed));
        }
        fn prune_learning_file(
            &self,
            now: chrono::DateTime<chrono::Utc>,
            done: Box<dyn FnOnce(anyhow::Result<bool>) + Send>,
        ) {
            let _ = self.writes.send(Write::PruneLearningFile { now, done });
        }
        fn save_pruned_learning(
            &self,
            snapshot: learning::Snapshot,
            done: Box<dyn FnOnce(anyhow::Result<bool>) + Send>,
        ) {
            let _ = self
                .writes
                .send(Write::PruneLearningSnapshot { snapshot, done });
        }
        fn flush(&self) {
            let (done, finished) = crossbeam_channel::bounded(1);
            let _ = self.writes.send(Write::Flush(done));
            let _ = finished.recv_timeout(Duration::from_secs(2));
        }
    }

    #[test]
    fn disabling_autocomplete_while_learning_is_opening_resolves_pending_prune_and_prunes_disk() {
        let dir = tempfile::tempdir().unwrap();
        let key = [7u8; 32];
        let now = chrono::Utc::now();
        let example = |age_days: i64, text: &str| learning::Example {
            id: uuid::Uuid::new_v4(),
            created_at: now - chrono::Duration::days(age_days),
            app_name: "Firefox".into(),
            bundle_id: Some("firefox".into()),
            surface_class: "browser".into(),
            context_hint: None,
            prefix_tail: "hello world ".into(),
            accepted_text: text.into(),
            scope_key: Some("scope-1".into()),
        };
        let snapshot = learning::Snapshot {
            examples: vec![
                example(learning::RETENTION_DAYS + 2, "expired text"),
                example(2, "fresh text"),
            ],
            personalization: Default::default(),
        };
        let path = dir.path().join(learning::FILE_NAME);
        save_learning_file_with(dir.path(), &snapshot, || Ok(key)).unwrap();

        let writes = start_writer_with(dir.path().to_path_buf(), || {}, move |_| Ok(key)).unwrap();
        let (open_entered_tx, open_entered_rx) = crossbeam_channel::bounded(1);
        let (open_release_tx, open_release_rx) = crossbeam_channel::bounded(1);
        let host = Arc::new(OpeningLearningHost {
            settings: Mutex::new(Settings {
                cotyping_enabled: true,
                cotyping_use_local_learning: true,
                cotyping_debounce_ms: 5,
                ..Settings::default()
            }),
            root: dir.path().to_path_buf(),
            key,
            writes,
            open_entered: open_entered_tx,
            open_release: open_release_rx,
            forget_ok: AtomicBool::new(true),
        });
        let mut autocomplete = Autocomplete::with_host(host.clone());
        let pruner = autocomplete.pruner();

        autocomplete.handle(AutocompleteCommand::Context(google_doc(
            "Churn in the enterprise segment grew, so we should prioritize",
        )));
        open_entered_rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap();

        let (prune_done_tx, prune_done_rx) = crossbeam_channel::bounded(1);
        let pruner_for_thread = pruner.clone();
        let prune_thread = std::thread::spawn(move || {
            let _ = prune_done_tx.send(pruner_for_thread.prune(now));
        });
        assert!(
            prune_done_rx
                .recv_timeout(Duration::from_millis(80))
                .is_err()
        );

        let disabled = {
            let mut settings = host.settings.lock();
            settings.cotyping_enabled = false;
            settings.clone()
        };
        autocomplete.settings_changed(&disabled);

        assert!(
            prune_done_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .unwrap()
        );
        prune_thread.join().unwrap();

        open_release_tx.send(()).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(!pruner.prune(now).unwrap());
        autocomplete.stop();

        let plain =
            lokalbot_core::screen::open_image(&key, &std::fs::read(&path).unwrap()).unwrap();
        let remaining: learning::Snapshot = serde_json::from_slice(&plain).unwrap();
        assert_eq!(remaining.examples.len(), 1);
        assert_eq!(remaining.examples[0].accepted_text, "fresh text");
    }

    #[test]
    fn worker_opening_transitions_for_disable_forget_failure_and_shutdown_never_strand_prunes() {
        let dir = tempfile::tempdir().unwrap();
        let key = [8u8; 32];
        let now = chrono::Utc::now();
        let example = |age_days: i64, text: &str| learning::Example {
            id: uuid::Uuid::new_v4(),
            created_at: now - chrono::Duration::days(age_days),
            app_name: "Firefox".into(),
            bundle_id: Some("firefox".into()),
            surface_class: "browser".into(),
            context_hint: None,
            prefix_tail: "hello world ".into(),
            accepted_text: text.into(),
            scope_key: Some("scope-1".into()),
        };
        let snapshot = learning::Snapshot {
            examples: vec![
                example(learning::RETENTION_DAYS + 2, "expired text"),
                example(2, "fresh text"),
            ],
            personalization: Default::default(),
        };
        let path = dir.path().join(learning::FILE_NAME);
        save_learning_file_with(dir.path(), &snapshot, || Ok(key)).unwrap();

        let writes = start_writer_with(dir.path().to_path_buf(), || {}, move |_| Ok(key)).unwrap();
        let (open_entered_tx, _) = crossbeam_channel::bounded(1);
        let (_, open_release_rx) = crossbeam_channel::bounded(1);
        let host = Arc::new(OpeningLearningHost {
            settings: Mutex::new(Settings {
                cotyping_enabled: true,
                cotyping_use_local_learning: true,
                ..Settings::default()
            }),
            root: dir.path().to_path_buf(),
            key,
            writes,
            open_entered: open_entered_tx,
            open_release: open_release_rx,
            forget_ok: AtomicBool::new(false),
        });
        let (sender, _) = unbounded();
        let mut worker = Worker::new(host.clone(), sender);

        worker.learning_state = LearningState::Opening;
        worker.learning_prune_dirty = true;
        let (reply_tx, reply_rx) = crossbeam_channel::bounded(1);
        worker.on_prune_learning(now, reply_tx);
        assert!(reply_rx.try_recv().is_err());

        host.settings.lock().cotyping_enabled = false;
        worker.on_settings_changed(true);
        assert!(
            reply_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .unwrap()
        );
        assert!(!worker.learning_prune_dirty);
        assert_eq!(worker.learning_state, LearningState::Closed);

        worker.on_learning_opened(0, LearningOpen::Loaded(snapshot.clone()));
        assert_eq!(worker.learning_state, LearningState::Closed);
        assert!(worker.learning.is_empty());
        assert!(worker.pending_learning_prunes.is_empty());

        let plain =
            lokalbot_core::screen::open_image(&key, &std::fs::read(&path).unwrap()).unwrap();
        let remaining: learning::Snapshot = serde_json::from_slice(&plain).unwrap();
        assert_eq!(remaining.examples.len(), 1);
        assert_eq!(remaining.examples[0].accepted_text, "fresh text");

        worker.learning_state = LearningState::Opening;
        let (forget_prune_tx, forget_prune_rx) = crossbeam_channel::bounded(1);
        worker.on_prune_learning(now, forget_prune_tx);
        worker.forget_learned();
        assert!(
            !forget_prune_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .unwrap()
        );
        worker.on_learning_forgotten(false);
        assert_eq!(worker.learning_state, LearningState::Closed);
        let (after_forget_tx, after_forget_rx) = crossbeam_channel::bounded(1);
        worker.on_prune_learning(now, after_forget_tx);
        assert!(
            !after_forget_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .unwrap()
        );

        worker.learning_state = LearningState::Opening;
        let (shutdown_tx, shutdown_rx) = crossbeam_channel::bounded(1);
        worker.on_prune_learning(now, shutdown_tx);
        worker.shut_down();
        assert!(
            !shutdown_rx
                .recv_timeout(Duration::from_secs(2))
                .unwrap()
                .unwrap()
        );
    }

    type PendingPrunedSave = (
        learning::Snapshot,
        Box<dyn FnOnce(anyhow::Result<bool>) + Send>,
    );
    type PendingLearningSave = (learning::Snapshot, Box<dyn FnOnce(bool) + Send>);

    struct DeferredSaveHost {
        settings: Settings,
        pruned_saves: Mutex<Vec<PendingPrunedSave>>,
        learning_saves: Mutex<Vec<PendingLearningSave>>,
    }

    impl DeferredSaveHost {
        fn new() -> Self {
            Self {
                settings: Settings {
                    cotyping_enabled: true,
                    cotyping_use_local_learning: true,
                    ..Settings::default()
                },
                pruned_saves: Mutex::new(Vec::new()),
                learning_saves: Mutex::new(Vec::new()),
            }
        }
    }

    impl Host for DeferredSaveHost {
        fn settings(&self) -> Settings {
            self.settings.clone()
        }
        fn emit(&self, _: AutocompleteUpdate) {}
        fn recording(&self) -> bool {
            false
        }
        fn ready(&self, _: &Settings) -> bool {
            false
        }
        fn server_running(&self) -> bool {
            false
        }
        fn run(&self, _: &JobKind, _: &Settings, _: &AtomicBool) -> Outcome {
            Outcome::NotReady
        }
        fn stop_server(&self) {}
        fn memory(&self, _: &Query, _: Policy) -> Lookup {
            Lookup::default()
        }
        fn save_learning(&self, snapshot: learning::Snapshot, done: Box<dyn FnOnce(bool) + Send>) {
            self.learning_saves.lock().push((snapshot, done));
        }
        fn save_pruned_learning(
            &self,
            snapshot: learning::Snapshot,
            done: Box<dyn FnOnce(anyhow::Result<bool>) + Send>,
        ) {
            self.pruned_saves.lock().push((snapshot, done));
        }
    }

    fn drain_learning_saved(worker: &mut Worker, receiver: &Receiver<Message>) {
        while let Ok(message) = receiver.try_recv() {
            if let Message::LearningSaved {
                generation,
                seq,
                ok,
            } = message
            {
                worker.on_learning_saved(generation, seq, ok);
            }
        }
    }

    #[test]
    fn earlier_successful_learning_save_never_clears_dirty_flag_for_later_failed_save() {
        let host = Arc::new(DeferredSaveHost::new());
        let (sender, receiver) = unbounded();
        let mut worker = Worker::new(host.clone(), sender);
        let now = chrono::Utc::now();
        let field = google_doc("Churn in the enterprise segment grew, so we should prioritize");
        let scope_key = place(&field, &field.before, &Settings::default())
            .scope_key()
            .unwrap();
        let example = |age_days: i64, text: &str| learning::Example {
            id: uuid::Uuid::new_v4(),
            created_at: now - chrono::Duration::days(age_days),
            app_name: "Firefox".into(),
            bundle_id: Some("firefox".into()),
            surface_class: "browser".into(),
            context_hint: None,
            prefix_tail: "Churn in the enterprise segment grew, so we should".into(),
            accepted_text: text.into(),
            scope_key: Some(scope_key.clone()),
        };
        let initial = learning::Snapshot {
            examples: vec![
                example(learning::RETENTION_DAYS - 1, "first expiring"),
                example(learning::RETENTION_DAYS - 3, "second expiring"),
                example(1, "kept example"),
            ],
            personalization: Default::default(),
        };
        worker.on_learning_opened(0, LearningOpen::Loaded(initial));
        assert_eq!(worker.learning_state, LearningState::Ready);

        let (reply_a_tx, reply_a_rx) = crossbeam_channel::bounded(1);
        worker.on_prune_learning(now + chrono::Duration::days(2), reply_a_tx);
        assert!(worker.learning_prune_dirty);
        assert_eq!(host.pruned_saves.lock().len(), 1);

        let (reply_b_tx, reply_b_rx) = crossbeam_channel::bounded(1);
        worker.on_prune_learning(now + chrono::Duration::days(4), reply_b_tx);
        assert_eq!(host.pruned_saves.lock().len(), 2);

        let (_, done_a) = host.pruned_saves.lock().remove(0);
        done_a(Ok(true));
        assert!(reply_a_rx.recv().unwrap().unwrap());
        drain_learning_saved(&mut worker, &receiver);
        assert!(worker.learning_prune_dirty);

        let (_, done_b) = host.pruned_saves.lock().remove(0);
        done_b(Err(anyhow::anyhow!("disk full")));
        assert!(reply_b_rx.recv().unwrap().is_err());
        drain_learning_saved(&mut worker, &receiver);
        assert!(worker.learning_prune_dirty);

        let (reply_c_tx, reply_c_rx) = crossbeam_channel::bounded(1);
        worker.on_prune_learning(now + chrono::Duration::days(4), reply_c_tx);
        assert_eq!(host.pruned_saves.lock().len(), 1);

        let (_, done_c) = host.pruned_saves.lock().remove(0);
        done_c(Ok(true));
        assert!(reply_c_rx.recv().unwrap().unwrap());
        drain_learning_saved(&mut worker, &receiver);
        assert!(!worker.learning_prune_dirty);

        let (reply_d_tx, reply_d_rx) = crossbeam_channel::bounded(1);
        worker.learning_prune_dirty = true;
        worker.on_prune_learning(now + chrono::Duration::days(4), reply_d_tx);
        assert_eq!(host.pruned_saves.lock().len(), 1);
        worker.save_learning();
        assert_eq!(host.learning_saves.lock().len(), 1);

        let (_, done_d) = host.pruned_saves.lock().remove(0);
        done_d(Ok(true));
        assert!(reply_d_rx.recv().unwrap().unwrap());
        drain_learning_saved(&mut worker, &receiver);
        assert!(worker.learning_prune_dirty);

        let (_, done_e) = host.learning_saves.lock().remove(0);
        done_e(false);
        drain_learning_saved(&mut worker, &receiver);
        assert!(worker.learning_prune_dirty);

        let (reply_f_tx, reply_f_rx) = crossbeam_channel::bounded(1);
        worker.on_prune_learning(now + chrono::Duration::days(4), reply_f_tx);
        assert_eq!(host.pruned_saves.lock().len(), 1);
        let (_, done_f) = host.pruned_saves.lock().remove(0);
        done_f(Ok(true));
        assert!(reply_f_rx.recv().unwrap().unwrap());
        drain_learning_saved(&mut worker, &receiver);
        assert!(!worker.learning_prune_dirty);
    }

    #[test]
    fn retention_prune_uses_fresh_execution_time_for_direct_and_pending_prunes() {
        let host = Arc::new(DeferredSaveHost::new());
        let (sender, _) = unbounded();
        let mut worker = Worker::new(host.clone(), sender);
        let field = google_doc("Churn in the enterprise segment grew, so we should prioritize");
        let where_accepted = place(&field, &field.before, &Settings::default());
        let scope_key = where_accepted.scope_key().unwrap();
        let stale_now = chrono::Utc::now() - chrono::Duration::minutes(5);
        let expired = learning::Example {
            id: uuid::Uuid::new_v4(),
            created_at: stale_now - chrono::Duration::days(learning::RETENTION_DAYS + 2),
            app_name: "Firefox".into(),
            bundle_id: Some("firefox".into()),
            surface_class: "browser".into(),
            context_hint: None,
            prefix_tail: "Churn in the enterprise segment grew, so we should".into(),
            accepted_text: "expired entry".into(),
            scope_key: Some(scope_key.clone()),
        };

        worker.on_learning_opened(
            0,
            LearningOpen::Loaded(learning::Snapshot {
                examples: vec![expired.clone()],
                personalization: Default::default(),
            }),
        );
        host.learning_saves.lock().clear();

        let accepted_direct = chrono::Utc::now();
        assert!(worker.learning.record(
            &where_accepted,
            "fresh direct completion",
            accepted_direct
        ));
        let (reply_tx, reply_rx) = crossbeam_channel::bounded(1);
        worker.on_prune_learning(stale_now, reply_tx);
        assert_eq!(worker.learning.len(), 1);
        assert_eq!(
            worker.learning.snapshot().examples[0].accepted_text,
            "fresh direct completion"
        );
        assert!(!reply_rx.recv().unwrap().unwrap());

        let (sender2, _) = unbounded();
        let mut opening_worker = Worker::new(host.clone(), sender2);
        opening_worker.learning_state = LearningState::Opening;
        let (pending_tx, pending_rx) = crossbeam_channel::bounded(1);
        opening_worker.on_prune_learning(stale_now, pending_tx);
        assert_eq!(opening_worker.pending_learning_prunes.len(), 1);

        std::thread::sleep(Duration::from_millis(5));
        let accepted_while_opening = chrono::Utc::now();
        assert!(opening_worker.learning.record(
            &where_accepted,
            "accepted while opening",
            accepted_while_opening
        ));
        opening_worker.on_learning_opened(
            0,
            LearningOpen::Loaded(learning::Snapshot {
                examples: vec![expired.clone()],
                personalization: Default::default(),
            }),
        );
        assert!(opening_worker.pending_learning_prunes.is_empty());
        assert_eq!(opening_worker.learning.len(), 1);
        assert_eq!(
            opening_worker.learning.snapshot().examples[0].accepted_text,
            "accepted while opening"
        );
        assert!(!pending_rx.recv().unwrap().unwrap());

        let dir = tempfile::tempdir().unwrap();
        let key = [11u8; 32];
        let fresh_disk = learning::Example {
            id: uuid::Uuid::new_v4(),
            created_at: chrono::Utc::now(),
            app_name: "Firefox".into(),
            bundle_id: Some("firefox".into()),
            surface_class: "browser".into(),
            context_hint: None,
            prefix_tail: "Churn in the enterprise segment grew, so we should".into(),
            accepted_text: "saved during cleanup".into(),
            scope_key: Some(scope_key),
        };
        save_learning_file_with(
            dir.path(),
            &learning::Snapshot {
                examples: vec![expired, fresh_disk],
                personalization: Default::default(),
            },
            || Ok(key),
        )
        .unwrap();
        assert!(prune_learning_file(dir.path(), stale_now, || Ok(key)).unwrap());
        let plain = lokalbot_core::screen::open_image(
            &key,
            &std::fs::read(dir.path().join(learning::FILE_NAME)).unwrap(),
        )
        .unwrap();
        let remaining: learning::Snapshot = serde_json::from_slice(&plain).unwrap();
        assert_eq!(remaining.examples.len(), 1);
        assert_eq!(remaining.examples[0].accepted_text, "saved during cleanup");
    }
}
