pub mod agent_notes;
mod ask;
mod autocomplete;
mod autocomplete_measure;
mod autocomplete_window_text;
mod calendar;
mod capture_health;
pub mod coding_agents;
pub mod companion;
mod daymemory;
mod detector;
pub mod diagnostics;
mod dictation;
mod dictation_context;
mod digest;
pub mod dreaming;
pub mod events;
pub mod exports;
pub mod files;
pub mod health_check;
mod indexing;
pub mod library_ops;
mod live;
mod model_checks;
mod models;
mod pipeline;
mod project_notes;
mod recording;
mod resources;
mod retention;
pub mod routines;
pub mod sample;
mod screen;
pub mod screen_vectors;
pub mod secrets;
mod selection;
pub mod shadow;
mod speak;
mod speech;
mod upcoming;
pub mod voice;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use anyhow::Result;
use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::{Mutex, RwLock};

use chrono::Utc;
use lokalbot_core::{Library, Settings};
use recording::{RecordingStart, StartSource};

pub use autocomplete::saved_facts as autocomplete_saved_facts;
pub use calendar::{CalendarSnapshot, CalendarStatus};
pub use companion::{
    CompanionCommand, CompanionDevice, CompanionNetwork, CompanionPairing, CompanionSnapshot,
    CompanionStatus, PairingRequest,
};
pub use events::*;
pub use models::RUNTIME_ID;
pub use recording::recover_unfinished_recordings;
pub use resources::{GenerationMetric, LoadedModel, ResourceSampler, ResourceSnapshot};
pub use selection::{SelectionPhase, SelectionView};
pub use speak::EXPORT_KEY as SPEECH_EXPORT_KEY;

pub(crate) struct Shared {
    pub library: Library,
    settings: Arc<RwLock<Settings>>,
    emit: Box<dyn Fn(EngineEvent) + Send + Sync>,
    pub capture_active: AtomicBool,
    pub recording_active: AtomicBool,
    pub recording_meeting: Mutex<Option<uuid::Uuid>>,
    pub autocomplete_visible: AtomicBool,
    pub autocomplete_generating: AtomicBool,
    pub dictation_working: AtomicBool,
    pub shadow_activity: shadow::Activity,
    pub dictation_state: Arc<Mutex<dictation::State>>,
    pub recent_dictations: Arc<dictation::Recent>,
    pub autocomplete_prune: Mutex<Option<autocomplete::LearningPruner>>,
    pub speech: Arc<speech::SpeechCache>,
    pub generation_metrics: resources::GenerationMetrics,
    pub runtime: lokalbot_ai::runtime::RuntimeManager,
    background: Mutex<Vec<BackgroundItem>>,
    pub shutting_down: AtomicBool,
    pub calendar: calendar::Calendar,
    pub detected_call: Mutex<Option<detector::DetectedCall>>,
    pub detected_meeting: Mutex<Option<lokalbot_platform::DetectedMeeting>>,
    pub coding_agents: coding_agents::Ingestor,
    pub agent_notes: agent_notes::Ingestor,
    pub exports: exports::Exports,
    pub routines: routines::Routines,
    pub dreams: dreaming::Dreams,
    pub digest_invalidated: Mutex<std::collections::HashSet<chrono::NaiveDate>>,
    pub pipeline_busy: AtomicBool,
    pub retention: Mutex<RetentionStatus>,
    pub companion: companion::Companion,
    pub files: Mutex<Option<files::FileSearch>>,
    pub moments: Mutex<Option<Arc<files::moments::MomentTranscriber>>>,
    pub screen_vectors: Mutex<Option<screen_vectors::ScreenVectors>>,
    pub speaker_evict: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl Shared {
    fn new(
        library: Library,
        settings: Settings,
        runtime: lokalbot_ai::runtime::RuntimeManager,
        emit: Box<dyn Fn(EngineEvent) + Send + Sync>,
    ) -> Arc<Self> {
        let recent_dictations = Arc::new(dictation::Recent::new(library.paths().root()));
        Arc::new(Shared {
            library,
            settings: Arc::new(RwLock::new(settings)),
            emit,
            capture_active: AtomicBool::new(false),
            recording_active: AtomicBool::new(false),
            recording_meeting: Mutex::new(None),
            autocomplete_visible: AtomicBool::new(false),
            autocomplete_generating: AtomicBool::new(false),
            dictation_working: AtomicBool::new(false),
            shadow_activity: shadow::Activity::default(),
            dictation_state: Default::default(),
            recent_dictations,
            autocomplete_prune: Mutex::new(None),
            speech: Arc::new(speech::SpeechCache::default()),
            generation_metrics: Default::default(),
            runtime,
            background: Mutex::new(Vec::new()),
            shutting_down: AtomicBool::new(false),
            calendar: calendar::Calendar::default(),
            detected_call: Mutex::new(None),
            detected_meeting: Mutex::new(None),
            coding_agents: coding_agents::Ingestor::default(),
            agent_notes: agent_notes::Ingestor::default(),
            exports: exports::Exports::default(),
            routines: routines::Routines::default(),
            dreams: dreaming::Dreams::default(),
            digest_invalidated: Default::default(),
            pipeline_busy: AtomicBool::new(false),
            retention: Mutex::new(RetentionStatus::default()),
            companion: companion::Companion::default(),
            files: Mutex::new(None),
            moments: Mutex::new(None),
            screen_vectors: Mutex::new(None),
            speaker_evict: Mutex::new(None),
        })
    }

    #[cfg(test)]
    pub(crate) fn for_tests(
        library: Library,
        settings: Settings,
        emit: impl Fn(EngineEvent) + Send + Sync + 'static,
    ) -> Arc<Self> {
        let runtime = lokalbot_ai::runtime::RuntimeManager::new(library.paths().clone(), &settings);
        Self::new(library, settings, runtime, Box::new(emit))
    }

    pub fn emit(&self, event: EngineEvent) {
        if matches!(event, EngineEvent::LibraryChanged) {
            self.companion.library_changed();
        }
        (self.emit)(event);
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().clone()
    }

    pub fn settings_handle(&self) -> Arc<RwLock<Settings>> {
        self.settings.clone()
    }

    pub fn message(&self, text: impl Into<String>) {
        self.emit(EngineEvent::Message {
            text: text.into(),
            is_error: false,
        });
    }

    pub fn error(&self, text: impl Into<String>) {
        self.emit(EngineEvent::Message {
            text: text.into(),
            is_error: true,
        });
    }

    pub fn set_background(&self, item: BackgroundItem) {
        let snapshot = {
            let mut items = self.background.lock();
            match items.iter_mut().find(|existing| existing.id == item.id) {
                Some(existing) => *existing = item,
                None => items.push(item),
            }
            items.clone()
        };
        self.emit(EngineEvent::Background(snapshot));
    }

    pub fn clear_background(&self, id: &str) {
        let snapshot = {
            let mut items = self.background.lock();
            items.retain(|item| item.id != id);
            items.clone()
        };
        self.emit(EngineEvent::Background(snapshot));
    }

    pub fn think(&self, settings: &Settings) -> Result<lokalbot_ai::think::ThinkClient> {
        let client = lokalbot_ai::think::ThinkClient::new(&self.runtime, settings)?;
        let client = match settings.summarizer_backend {
            lokalbot_core::settings::SummarizerBackend::OpenAICompatible => {
                let key = secrets::api_key_for_server(
                    &settings.openai_base_url,
                    "think",
                    secrets::openai_api_key(),
                )?;
                client.with_api_key(key)
            }
            _ => client,
        };
        if let Some(check) = live_think_consent_check(self.settings.clone(), settings) {
            return Ok(client.with_consent_check(check));
        }
        Ok(client)
    }

    pub fn background_conditions_changed(&self) {
        if let Some(files) = self.files.lock().as_ref() {
            files.conditions_changed();
        }
        if let Some(vectors) = self.screen_vectors.lock().as_ref() {
            vectors.conditions_changed();
        }
    }

    pub fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::Relaxed)
    }

    pub fn evict_speaker(&self) {
        let hook = self.speaker_evict.lock().clone();
        if let Some(evict) = hook {
            evict();
        }
    }

    fn evidence_changed(&self, dates: &[chrono::DateTime<Utc>]) {
        let mut days: Vec<chrono::NaiveDate> = dates
            .iter()
            .map(|at| lokalbot_core::time::local_day(*at))
            .collect();
        days.sort_unstable();
        days.dedup();
        lokalbot_ai::digest::purge_cache(&days);
        self.digest_invalidated.lock().extend(days.iter().copied());
        self.exports.reconsider_daily(&days);
        self.exports.reconsider_notes();
        self.routines.reconsider_evidence();
        self.companion.evidence_changed(&days);
        self.library.personal().retract_if_loaded();
        self.dreams.reconsider(&days);
    }

    fn workflow_state_changed(&self, dates: &[chrono::DateTime<Utc>]) {
        let mut days: Vec<chrono::NaiveDate> = dates
            .iter()
            .map(|at| lokalbot_core::time::local_day(*at))
            .collect();
        days.sort_unstable();
        days.dedup();
        self.exports.reconsider_notes();
        self.routines.reconsider_evidence();
        self.companion.evidence_changed(&days);
    }
}

static RUNNING: std::sync::RwLock<std::sync::Weak<Shared>> =
    std::sync::RwLock::new(std::sync::Weak::new());

pub fn query_vector(text: &str) -> Option<Vec<f32>> {
    let shared = RUNNING.read().ok()?.upgrade()?;
    if !shared.settings().semantic_search_enabled
        || !lokalbot_ai::catalog::is_downloaded(
            shared.library.paths(),
            lokalbot_ai::catalog::embedding_entry(),
        )
    {
        return None;
    }
    lokalbot_ai::think::EmbeddingClient::new(&shared.runtime)
        .embed_query(text)
        .map_err(|err| log::debug!("no query vector: {err:#}"))
        .ok()
}

pub struct Engine {
    commands: Sender<Command>,
    shared: Arc<Shared>,
    dispatcher: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start(
        library: Library,
        settings: Settings,
        on_event: impl Fn(EngineEvent) + Send + Sync + 'static,
    ) -> Result<Engine> {
        let runtime = lokalbot_ai::runtime::RuntimeManager::new(library.paths().clone(), &settings);
        secrets::install_plan_store();
        library.set_chat_key_source(Arc::new(secrets::chat_key));
        lokalbot_core::SpeakerAttribution::set_microphone_is_user(settings.microphone_is_user);
        lokalbot_ai::download_source::set_source(settings.model_download_source);
        lokalbot_ai::catalog::set_custom(&settings.custom_built_in_models);
        let shared = Shared::new(library, settings, runtime, Box::new(on_event));
        let observed = Arc::downgrade(&shared);
        lokalbot_core::evidence::observe(move |root, dates| {
            if let Some(shared) = observed.upgrade()
                && shared.library.paths().root() == root
            {
                shared.evidence_changed(dates);
            }
        });
        let observed_workflow = Arc::downgrade(&shared);
        lokalbot_core::evidence::observe_workflow(move |root, dates| {
            if let Some(shared) = observed_workflow.upgrade()
                && shared.library.paths().root() == root
            {
                shared.workflow_state_changed(dates);
            }
        });
        if let Ok(mut running) = RUNNING.write() {
            *running = Arc::downgrade(&shared);
        }
        let (commands, receiver) = unbounded();
        let dispatcher = {
            let shared = shared.clone();
            let commands = commands.clone();
            std::thread::Builder::new()
                .name("lokalbot-engine".into())
                .spawn(move || dispatch(shared, commands, receiver))?
        };
        Ok(Engine {
            commands,
            shared,
            dispatcher: Some(dispatcher),
        })
    }

    pub fn send(&self, command: Command) {
        if self.commands.send(command).is_err() {
            log::warn!("engine is not running");
        }
    }

    pub fn prepare_for_quit(&self) -> bool {
        let (reply, answer) = crossbeam_channel::bounded(1);
        if self.commands.send(Command::PrepareForQuit(reply)).is_err() {
            return true;
        }
        answer.recv().unwrap_or(true)
    }

    pub fn prepare_for_quit_within(&self, wait: std::time::Duration) -> bool {
        let (reply, answer) = crossbeam_channel::bounded(1);
        if self.commands.send(Command::PrepareForQuit(reply)).is_err() {
            return true;
        }
        answer.recv_timeout(wait).unwrap_or(false)
    }

    pub fn sender(&self) -> Sender<Command> {
        self.commands.clone()
    }

    pub fn library(&self) -> &Library {
        &self.shared.library
    }

    pub fn runtime(&self) -> &lokalbot_ai::runtime::RuntimeManager {
        &self.shared.runtime
    }

    pub fn loaded_speech_models(&self) -> Vec<(&'static str, String)> {
        self.shared.speech.loaded_models()
    }

    pub fn recent_generations(&self) -> Vec<GenerationMetric> {
        self.shared.generation_metrics.recent()
    }

    pub fn is_recording(&self) -> bool {
        self.shared.recording_active.load(Ordering::Relaxed)
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
        if let Some(dispatcher) = self.dispatcher.take() {
            let _ = dispatcher.join();
        }
    }
}

fn calendar_settings_changed(old: &Settings, new: &Settings) -> bool {
    old.calendar_detection_enabled != new.calendar_detection_enabled
        || old.calendar_evolution_enabled != new.calendar_evolution_enabled
        || old.calendar_my_email_addresses != new.calendar_my_email_addresses
}

fn newly_recording(
    before: Option<std::path::PathBuf>,
    after: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    after.filter(|folder| before.as_ref() != Some(folder))
}

fn detected_app_name(shared: &Shared) -> Option<String> {
    shared
        .detected_call
        .lock()
        .as_ref()
        .map(|call| call.meeting.app_name.clone())
}

fn user_recording_start(
    shared: &Shared,
    title: Option<String>,
    app_name: Option<String>,
    follow_current_call: bool,
) -> RecordingStart {
    let settings = shared.settings();
    let (app_name, call_id) = {
        let detected = shared.detected_call.lock();
        let call = detected.as_ref();
        let call_id = call
            .filter(|call| {
                follow_current_call
                    && settings.auto_record_mode != lokalbot_core::settings::AutoRecordMode::Manual
                    && call.current
                    && app_name
                        .as_ref()
                        .is_none_or(|name| name == &call.meeting.app_name)
            })
            .map(|call| call.id);
        (
            app_name.or_else(|| call.map(|call| call.meeting.app_name.clone())),
            call_id,
        )
    };
    let calendar = app_name
        .as_ref()
        .and_then(|_| shared.calendar.active_event(&settings, Utc::now()));
    RecordingStart {
        title,
        app_name,
        calendar,
        source: StartSource::User,
        call_id,
    }
}

fn dispatch(shared: Arc<Shared>, commands: Sender<Command>, receiver: Receiver<Command>) {
    let models = models::Models::new(shared.clone());
    models.finish_runtime_update();
    let pipeline = pipeline::Pipeline::start(shared.clone(), models.clone());
    let recording =
        recording::Recording::new(shared.clone(), pipeline.clone()).with_commands(commands.clone());
    let ask = ask::AskWorker::new(shared.clone(), models.clone());
    let project_notes = project_notes::ProjectNotes::new(shared.clone(), models.clone());
    let digest = digest::DigestScheduler::start(shared.clone(), models.clone());
    let meeting_detector = Arc::new(Mutex::new(lokalbot_platform::MeetingDetector::new()));
    let screen = screen::ScreenContext::new(shared.clone());
    let day_memory = daymemory::DayMemory::start(
        shared.clone(),
        meeting_detector.clone(),
        screen.boundary_hook(),
    );
    screen.start(day_memory.paused_flag());
    let calendar = calendar::start(shared.clone());
    let preparation = upcoming::Preparation::start(shared.clone(), models.clone());
    let detector = detector::Detector::start(shared.clone(), commands.clone(), meeting_detector);
    let dictation = dictation::Dictation::new(shared.clone(), models.clone(), commands.clone());
    let selection_actions =
        selection::Controller::new(selection::LiveHost::new(shared.clone(), models.clone()));
    let live = live::LiveTranscriber::new(shared.clone(), models.clone());
    let speaker = speak::Speaker::new(shared.clone(), models.clone());
    *shared.speaker_evict.lock() = Some(speaker.evict_hook());
    let model_checks = model_checks::ModelChecks::new(shared.clone(), models.clone());
    let mut autocomplete = autocomplete::Autocomplete::start(shared.clone(), models.clone());
    *shared.autocomplete_prune.lock() = Some(autocomplete.pruner());
    models.publish_status();
    indexing::start(shared.clone(), models.clone());
    *shared.moments.lock() = Some(Arc::new(files::moments::MomentTranscriber::new(&shared)));
    let file_search = files::FileSearch::start(shared.clone(), models.clone());
    *shared.files.lock() = Some(file_search.clone());
    let screen_vectors = screen_vectors::ScreenVectors::start(shared.clone(), models.clone());
    *shared.screen_vectors.lock() = Some(screen_vectors.clone());
    retention::start(shared.clone());
    coding_agents::start(shared.clone());
    agent_notes::start(shared.clone());
    exports::start(shared.clone());
    routines::start(shared.clone());
    dreaming::start(shared.clone(), models.clone());
    health_check::start(shared.clone());
    let voices = voice::VoiceWorker::start(shared.clone(), pipeline.clone());
    companion::start(shared.clone(), models.clone(), pipeline.clone());

    while let Ok(command) = receiver.recv() {
        if !matches!(command, Command::Autocomplete(_)) {
            log::debug!("engine command: {command:?}");
        }
        match command {
            Command::StartRecording {
                title,
                app_name,
                follow_current_call,
            } => {
                let before = recording.active_folder();
                recording.start(user_recording_start(
                    &shared,
                    title,
                    app_name,
                    follow_current_call,
                ));
                if let Some(folder) = newly_recording(before, recording.active_folder()) {
                    live.prepare(folder);
                }
            }
            Command::RecordCalendarEvent(event) => {
                let before = recording.active_folder();
                recording.start(RecordingStart {
                    title: None,
                    app_name: detected_app_name(&shared),
                    calendar: Some(*event),
                    source: StartSource::User,
                    call_id: None,
                });
                if let Some(folder) = newly_recording(before, recording.active_folder()) {
                    live.prepare(folder);
                }
            }
            Command::StartDetectedRecording {
                call_id,
                title,
                app_name,
                calendar,
            } => {
                let before = recording.active_folder();
                recording.start(RecordingStart {
                    title: Some(title),
                    app_name: Some(app_name),
                    calendar: calendar.map(|event| *event),
                    source: StartSource::Detector,
                    call_id: Some(call_id),
                });
                if let Some(folder) = newly_recording(before, recording.active_folder()) {
                    live.prepare(folder);
                }
            }
            Command::OfferDetectedRecording { call_id, title } => {
                let current = shared.detected_call.lock().clone();
                if !shared.recording_active.load(Ordering::Relaxed)
                    && current.is_some_and(|call| {
                        call.id == call_id
                            && call.current
                            && detector::start_mode(
                                shared.settings().auto_record_mode,
                                &call.meeting,
                            ) == lokalbot_core::settings::AutoRecordMode::Ask
                    })
                {
                    shared.emit(EngineEvent::MeetingDetected { call_id, title });
                }
            }
            Command::AcceptDetectedRecording { call_id, title } => {
                let before = recording.active_folder();
                recording.start(RecordingStart {
                    title: Some(title),
                    app_name: detected_app_name(&shared),
                    calendar: shared.calendar.active_event(&shared.settings(), Utc::now()),
                    source: StartSource::Confirmed,
                    call_id: Some(call_id),
                });
                if let Some(folder) = newly_recording(before, recording.active_folder()) {
                    live.prepare(folder);
                }
            }
            Command::CallEnded(call_id) => {
                if recording.follows_call(call_id) {
                    live.stop();
                    recording.call_ended();
                }
            }
            Command::SplitForCalendarHandoff {
                call_id,
                title,
                app_name,
                calendar,
            } => {
                if recording.can_handoff(call_id) {
                    live.stop();
                    recording.split_for_calendar_handoff(RecordingStart {
                        title: Some(title),
                        app_name: Some(app_name),
                        calendar: Some(*calendar),
                        source: StartSource::CalendarHandoff,
                        call_id: Some(call_id),
                    });
                    if let Some(folder) = recording.active_folder() {
                        live.prepare(folder);
                    }
                }
            }
            Command::SetCalendarLinks(links) => match shared.calendar.set_links(links) {
                Ok(()) => {}
                Err(err) => shared.error(format!("The calendar links were not saved: {err:#}")),
            },
            Command::RefreshCalendar => shared.calendar.reload(),
            Command::PrepareMeeting { event, generate } => preparation.prepare(*event, generate),
            Command::PrepareMeetings { events, primary_id } => {
                preparation.prepare_schedule(events, primary_id)
            }
            Command::StopRecording => {
                live.stop();
                recording.stop();
            }
            Command::StopRecordingFromReminder(meeting_id) => {
                if recording::reminder_applies(meeting_id, recording.active_meeting_id()) {
                    live.stop();
                    recording.stop();
                }
            }
            Command::StopRecordingForInactivity(meeting_id) => {
                if recording.active_meeting_id() == Some(meeting_id) {
                    log::info!("recording stopping: no one spoke for 15 minutes");
                    shared.message("Recording stopped: no one spoke for 15 minutes.");
                    live.stop();
                    recording.stop();
                }
            }
            Command::PrepareForQuit(reply) => {
                live.stop();
                let _ = reply.send(recording.prepare_for_quit());
            }
            Command::ProcessMeeting {
                meeting_id,
                transcribe,
                summarize,
            } => {
                pipeline.enqueue(meeting_id, transcribe, summarize, true);
            }
            Command::RegenerateDigest(day) => digest.regenerate(day),
            Command::Ask {
                conversation_id,
                question,
                scope,
                retry_of,
            } => ask.ask(conversation_id, question, scope, retry_of),
            Command::StopAnswer => ask.stop(),
            Command::DownloadModel(id) => models.download(&id),
            Command::CancelDownload(id) => models.cancel(&id),
            Command::DeleteModel(id) => {
                models.delete(&id);
                model_checks.invalidate_model(&id);
            }
            Command::PrepareModels => models.prepare_for_settings(),
            Command::SetDayMemoryPaused(paused) => day_memory.set_paused(paused),
            Command::WriteProjectNote(project_id) => project_notes.write(project_id),
            Command::ProjectOpened(project_id) => project_notes.opened(project_id),
            Command::WriteFollowUp(meeting_id) => ask.write_follow_up(meeting_id),
            Command::UpdateSettings(settings) => {
                let before = shared.settings();
                let calendar_changed = calendar_settings_changed(&before, &settings);
                let calendar_turned_on =
                    settings.calendar_detection_enabled && !before.calendar_detection_enabled;
                let read_sessions = !settings.enabled_coding_agents().is_empty()
                    && (before.enabled_coding_agents() != settings.enabled_coding_agents()
                        || before.coding_agent_excluded_folders
                            != settings.coding_agent_excluded_folders);
                let read_notes = agent_notes::Configuration::new(&before)
                    != agent_notes::Configuration::new(&settings);
                let think_revoked = remote_think_revoked(&before, &settings);
                let reviews_changed = before.dreaming_enabled != settings.dreaming_enabled
                    || before.dreaming_hour != settings.dreaming_hour
                    || before.dreaming_first_eligible_day_key()
                        != settings.dreaming_first_eligible_day_key()
                    || before.summarizer_backend != settings.summarizer_backend
                    || before.ollama_base_url != settings.ollama_base_url
                    || before.openai_base_url != settings.openai_base_url
                    || before.approved_remote_inference_origins
                        != settings.approved_remote_inference_origins
                    || before.chatgpt_plan_notice_acknowledged
                        != settings.chatgpt_plan_notice_acknowledged;
                let dictation_learning = settings.learns_from_dictation();
                let dictation_learning_changed =
                    before.learns_from_dictation() != dictation_learning;
                let backend_changed = before.llama_backend.trim() != settings.llama_backend.trim();
                shared
                    .runtime
                    .set_backend_preference(&settings.llama_backend);
                shared
                    .runtime
                    .set_unified_inference_enabled(settings.unified_inference_enabled);
                lokalbot_core::SpeakerAttribution::set_microphone_is_user(
                    settings.microphone_is_user,
                );
                lokalbot_ai::download_source::set_source(settings.model_download_source);
                lokalbot_ai::catalog::set_custom(&settings.custom_built_in_models);
                *shared.settings.write() = *settings;
                let after = shared.settings();
                if remote_transcription_revoked(&before, &after) {
                    shared.speech.cancel_and_evict_remote();
                }
                if think_revoked {
                    pipeline.cancel_active();
                    ask.stop();
                    shared.dreams.abandon();
                    selection_actions.cancel_active();
                    shared.companion.cancel_active_questions();
                } else if !after.dreaming_enabled {
                    shared.dreams.abandon();
                }
                if backend_changed {
                    models.finish_runtime_update();
                }
                file_search.settings_changed(&after);
                screen_vectors.conditions_changed();
                model_checks.settings_changed();
                if calendar_turned_on {
                    shared.calendar.reload();
                } else if calendar_changed {
                    shared.calendar.refresh();
                }
                models.publish_status();
                autocomplete.settings_changed(&shared.settings());
                shared.companion.settings_changed(&shared.settings());
                shared.exports.settings_changed();
                shared.routines.reconsider_evidence();
                if reviews_changed {
                    shared.dreams.settings_changed();
                }
                if dictation_learning_changed {
                    let log = shared.library.dictation_log();
                    let cleaned = if dictation_learning {
                        log.prune()
                    } else {
                        log.delete_all()
                    };
                    if let Err(err) = cleaned {
                        log::warn!("dictation learning log cleanup failed: {err:#}");
                    }
                }
                if read_sessions {
                    let shared = shared.clone();
                    std::thread::spawn(move || coding_agents::refresh(&shared, None));
                }
                if read_notes {
                    let shared = shared.clone();
                    std::thread::spawn(move || agent_notes::refresh(&shared));
                }
            }
            Command::Dictation(command) => dictation.handle(command),
            Command::Selection(command) => selection_actions.handle(command),
            Command::Autocomplete(command) => autocomplete.handle(command),
            Command::LivePreview(command) => match command {
                LivePreviewCommand::Start { from_beginning } => live.start(from_beginning),
                LivePreviewCommand::Pause => live.pause(),
            },
            Command::CaptureScreenNow => screen.capture_now(),
            Command::RunRoutine(kind) => shared.routines.run_now(kind),
            Command::ReviewNow => shared.dreams.review_now(),
            Command::ClearWorkMemory => {
                let shared = shared.clone();
                std::thread::spawn(move || dreaming::clear_work_memory(&shared));
            }
            Command::RunRetentionNow => retention::run_now(shared.clone()),
            Command::RestartMemoryCapture => {
                day_memory.restart();
                screen.restart();
            }
            Command::LearnSpeakerVoices => voices.learn_soon(),
            Command::Speech(command) => speaker.handle(command),
            Command::CheckModels(roles) => model_checks.run(roles),
            Command::CancelModelChecks => model_checks.cancel(),
            Command::CheckConnection(backend) => model_checks.check_connection(backend),
            Command::Companion(command) => shared.companion.command(command, &shared.settings()),
            Command::Shutdown => break,
        }
    }

    shared.shutting_down.store(true, Ordering::Relaxed);
    pipeline.stop();
    shared.companion.stop();
    file_search.shutdown();
    speaker.evict();
    live.stop();
    *shared.autocomplete_prune.lock() = None;
    autocomplete.stop();
    recording.prepare_for_quit();
    detector.stop();
    calendar.stop();
    day_memory.stop();
    screen.stop();
    digest.stop();
    dreaming::stop(&shared);
    *shared.files.lock() = None;
    *shared.moments.lock() = None;
    *shared.screen_vectors.lock() = None;
    *shared.speaker_evict.lock() = None;
    shared.runtime.shutdown();
}

fn live_think_consent_check(
    settings_lock: Arc<RwLock<Settings>>,
    initial: &Settings,
) -> Option<Arc<dyn Fn() -> Result<()> + Send + Sync>> {
    use lokalbot_core::access::{is_loopback_url, origin_of, remote_block_reason};
    use lokalbot_core::settings::SummarizerBackend;

    match initial.summarizer_backend {
        SummarizerBackend::BuiltIn => None,
        SummarizerBackend::Ollama | SummarizerBackend::OpenAICompatible => {
            let backend = initial.summarizer_backend;
            let base = match backend {
                SummarizerBackend::Ollama => initial.ollama_base_url.trim().trim_end_matches('/'),
                _ => initial.openai_base_url.trim().trim_end_matches('/'),
            }
            .to_string();
            if is_loopback_url(&base) {
                return None;
            }
            let expected_origin = origin_of(&base);
            Some(Arc::new(move || {
                let current = settings_lock.read();
                let current_base = match backend {
                    SummarizerBackend::Ollama => {
                        current.ollama_base_url.trim().trim_end_matches('/')
                    }
                    _ => current.openai_base_url.trim().trim_end_matches('/'),
                };
                if current.summarizer_backend != backend
                    || origin_of(current_base) != expected_origin
                {
                    return Err(lokalbot_ai::AiError::ConsentRequired(
                        "Remote Think server approval was revoked.".into(),
                    )
                    .into());
                }
                if let Some(reason) =
                    remote_block_reason(&base, &current.approved_remote_inference_origins)
                {
                    return Err(lokalbot_ai::AiError::ConsentRequired(reason).into());
                }
                Ok(())
            }))
        }
        SummarizerBackend::ChatGptPlan
        | SummarizerBackend::ClaudePlan
        | SummarizerBackend::AntigravityPlan
        | SummarizerBackend::GeminiPlan => {
            let plan = initial.think_plan()?;
            Some(Arc::new(move || {
                let current = settings_lock.read();
                if current.think_plan() != Some(plan) || !plan.is_approved(&current) {
                    return Err(lokalbot_ai::AiError::ConsentRequired(
                        plan.approval_required_message(),
                    )
                    .into());
                }
                Ok(())
            }))
        }
    }
}

pub(crate) fn remote_think_revoked(before: &Settings, after: &Settings) -> bool {
    use lokalbot_core::access::{is_loopback_url, origin_of, remote_block_reason};
    use lokalbot_core::settings::SummarizerBackend;

    let remote_target = |s: &Settings| -> Option<(SummarizerBackend, Option<String>)> {
        match s.summarizer_backend {
            SummarizerBackend::BuiltIn => None,
            SummarizerBackend::Ollama => {
                let base = s.ollama_base_url.trim().trim_end_matches('/');
                (!is_loopback_url(base)).then(|| (s.summarizer_backend, origin_of(base)))
            }
            SummarizerBackend::OpenAICompatible => {
                let base = s.openai_base_url.trim().trim_end_matches('/');
                (!is_loopback_url(base)).then(|| (s.summarizer_backend, origin_of(base)))
            }
            plan_backend => Some((plan_backend, None)),
        }
    };
    let Some(before_target) = remote_target(before) else {
        return false;
    };
    if remote_target(after) != Some(before_target.clone()) {
        return true;
    }
    if let Some(plan) = before.think_plan() {
        return plan.is_approved(before) && !plan.is_approved(after);
    }
    let Some(target_origin) = before_target.1 else {
        return false;
    };
    remote_block_reason(&target_origin, &before.approved_remote_inference_origins).is_none()
        && remote_block_reason(&target_origin, &after.approved_remote_inference_origins).is_some()
}

pub(crate) fn remote_transcription_revoked(before: &Settings, after: &Settings) -> bool {
    let was_remote = lokalbot_speech::models::is_remote(&before.transcription_model);
    let is_remote_now = lokalbot_speech::models::is_remote(&after.transcription_model);
    if was_remote && !is_remote_now {
        return true;
    }
    let before_endpoint =
        lokalbot_core::remote_transcription::RemoteTranscription::from_settings(before)
            .validated_endpoint()
            .ok();
    let after_endpoint =
        lokalbot_core::remote_transcription::RemoteTranscription::from_settings(after)
            .validated_endpoint()
            .ok();
    if before_endpoint != after_endpoint {
        return true;
    }
    let after_origins: std::collections::HashSet<String> = after
        .approved_remote_transcription_origins
        .iter()
        .map(|o| o.trim().to_ascii_lowercase())
        .collect();
    before
        .approved_remote_transcription_origins
        .iter()
        .any(|o| !after_origins.contains(&o.trim().to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        live_think_consent_check, newly_recording, remote_think_revoked,
        remote_transcription_revoked,
    };

    #[test]
    fn remote_think_revocation_and_live_consent_detect_origin_url_and_plan_changes() {
        use lokalbot_core::settings::SummarizerBackend;
        let before = lokalbot_core::Settings {
            summarizer_backend: SummarizerBackend::OpenAICompatible,
            openai_base_url: "https://api.example.com/v1".into(),
            openai_model: "m".into(),
            approved_remote_inference_origins: vec!["https://api.example.com".into()],
            ..Default::default()
        };
        assert!(!remote_think_revoked(&before, &before));

        let mut origin_revoked = before.clone();
        origin_revoked.approved_remote_inference_origins.clear();
        assert!(remote_think_revoked(&before, &origin_revoked));

        let mut switched_local = before.clone();
        switched_local.summarizer_backend = SummarizerBackend::BuiltIn;
        assert!(remote_think_revoked(&before, &switched_local));

        let mut url_changed = before.clone();
        url_changed.openai_base_url = "https://other.example.com/v1".into();
        url_changed
            .approved_remote_inference_origins
            .push("https://other.example.com".into());
        assert!(remote_think_revoked(&before, &url_changed));

        let lock = std::sync::Arc::new(parking_lot::RwLock::new(before.clone()));
        let check = live_think_consent_check(lock.clone(), &before).unwrap();
        assert!(check().is_ok());
        lock.write().approved_remote_inference_origins.clear();
        assert!(check().is_err());

        let plan_before = lokalbot_core::Settings {
            summarizer_backend: SummarizerBackend::ChatGptPlan,
            approved_remote_inference_origins: vec![
                lokalbot_core::settings::SubscriptionPlan::ChatGpt
                    .consent_key()
                    .to_string(),
            ],
            ..Default::default()
        };
        let mut plan_revoked = plan_before.clone();
        plan_revoked.approved_remote_inference_origins.clear();
        assert!(remote_think_revoked(&plan_before, &plan_revoked));

        let local_before = lokalbot_core::Settings {
            summarizer_backend: SummarizerBackend::BuiltIn,
            approved_remote_inference_origins: vec!["https://unused.example.com".into()],
            ..Default::default()
        };
        let mut local_after = local_before.clone();
        local_after.approved_remote_inference_origins.clear();
        assert!(!remote_think_revoked(&local_before, &local_after));

        let mut other_origin_before = before.clone();
        other_origin_before
            .approved_remote_inference_origins
            .push("https://unused.example.com".into());
        assert!(!remote_think_revoked(&other_origin_before, &before));
    }

    #[test]
    fn remote_transcription_revocation_detects_model_origin_and_url_changes() {
        let mut before = lokalbot_core::Settings {
            transcription_model: lokalbot_core::remote_transcription::MODEL_ID.into(),
            remote_transcription_base_url: "https://asr.example.com/v1".into(),
            approved_remote_transcription_origins: vec!["https://asr.example.com".into()],
            ..Default::default()
        };
        assert!(!remote_transcription_revoked(&before, &before));

        let mut switched_off = before.clone();
        switched_off.transcription_model =
            lokalbot_speech::models::DEFAULT_TRANSCRIPTION_MODEL.into();
        assert!(remote_transcription_revoked(&before, &switched_off));

        let mut origin_revoked = before.clone();
        origin_revoked.approved_remote_transcription_origins.clear();
        assert!(remote_transcription_revoked(&before, &origin_revoked));

        let mut url_changed = before.clone();
        url_changed.remote_transcription_base_url = "https://other.example.com/v1".into();
        url_changed
            .approved_remote_transcription_origins
            .push("https://other.example.com".into());
        assert!(remote_transcription_revoked(&before, &url_changed));

        before.transcription_model = lokalbot_speech::models::DEFAULT_TRANSCRIPTION_MODEL.into();
        let mut added_origin = before.clone();
        added_origin
            .approved_remote_transcription_origins
            .push("https://new.example.com".into());
        assert!(!remote_transcription_revoked(&before, &added_origin));
    }

    #[test]
    fn a_refused_start_is_not_a_new_recording() {
        let (first, second) = (PathBuf::from("meetings/a"), PathBuf::from("meetings/b"));
        assert_eq!(
            newly_recording(None, Some(first.clone())),
            Some(first.clone())
        );
        assert_eq!(
            newly_recording(Some(first.clone()), Some(first.clone())),
            None
        );
        assert_eq!(
            newly_recording(Some(first.clone()), Some(second.clone())),
            Some(second)
        );
        assert_eq!(newly_recording(Some(first), None), None);
        assert_eq!(newly_recording(None, None), None);
    }
}
