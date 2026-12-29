use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use crossbeam_channel::Sender;
use parking_lot::Mutex;

use chrono::{DateTime, Utc};
use lokalbot_audio::{AppAudioTarget, Recorder, RecorderOptions, next_target};
use lokalbot_core::calendar::{self as calendar_policy, CalendarEvent};
use lokalbot_core::meeting_review::{recording_advisory, short_capture_warning};
use lokalbot_core::{Library, Meeting, Settings};
use uuid::Uuid;

use crate::pipeline::Pipeline;
use crate::{Command, EngineEvent, RecordingSaved, RecordingUpdate, Shared};

const SILENCE_QUIET_LIMIT: Duration = Duration::from_secs(15 * 60);
const SILENCE_ACTIVITY_WINDOW: Duration = Duration::from_secs(60);
const SILENCE_MINIMUM_SOUND_SECONDS: f64 = 2.0;
const SILENCE_LEVEL_THRESHOLD: f32 = 0.015;
const SILENCE_TICK_SECONDS: f64 = 0.2;
const SPEECH_REMINDER_QUIET_LIMIT: Duration = Duration::from_secs(5 * 60);

pub(crate) fn reminder_applies(id: Uuid, active: Option<Uuid>) -> bool {
    active == Some(id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpeechReminderAction {
    None,
    Notify,
    Dismiss,
}

#[derive(Default)]
struct SpeechReminder {
    active: bool,
}

impl SpeechReminder {
    fn observe(&mut self, quiet: Duration) -> SpeechReminderAction {
        if quiet < SPEECH_REMINDER_QUIET_LIMIT {
            if self.active {
                self.active = false;
                return SpeechReminderAction::Dismiss;
            }
            return SpeechReminderAction::None;
        }
        if self.active {
            return SpeechReminderAction::None;
        }
        self.active = true;
        SpeechReminderAction::Notify
    }
}

struct SilenceWatch {
    last_activity: Instant,
    sound_seconds: f64,
    samples: std::collections::VecDeque<(Instant, f64)>,
}

impl SilenceWatch {
    fn new(started: Instant) -> Self {
        Self {
            last_activity: started,
            sound_seconds: 0.0,
            samples: std::collections::VecDeque::new(),
        }
    }

    fn observe(&mut self, peak_level: f32, now: Instant) -> bool {
        if peak_level >= SILENCE_LEVEL_THRESHOLD {
            self.sound_seconds += SILENCE_TICK_SECONDS;
        }
        self.samples.push_back((now, self.sound_seconds));
        let window_start = now.checked_sub(SILENCE_ACTIVITY_WINDOW).unwrap_or(now);
        while self.samples.len() > 1 && self.samples[1].0 <= window_start {
            self.samples.pop_front();
        }
        if let Some((_, oldest)) = self.samples.front()
            && self.sound_seconds - oldest >= SILENCE_MINIMUM_SOUND_SECONDS
        {
            self.last_activity = now;
        }
        now.saturating_duration_since(self.last_activity) >= SILENCE_QUIET_LIMIT
    }
}

pub struct Recording {
    shared: Arc<Shared>,
    pipeline: Pipeline,
    commands: Option<Sender<Command>>,
    active: Arc<Mutex<Option<Active>>>,
    last_stopped_event: Mutex<Option<(String, DateTime<Utc>)>>,
    pending: Mutex<HashMap<Uuid, PendingFinalization>>,
    free_bytes: fn(&Path) -> Option<u64>,
}

struct PendingFinalization {
    meeting: Meeting,
    transcribe: bool,
    summarize: bool,
    metadata_saved: bool,
}

struct Active {
    meeting: Meeting,
    recorder: Recorder,
    ticker_stop: Arc<AtomicBool>,
    ticker: Option<JoinHandle<()>>,
    automatic: bool,
    call_id: Option<Uuid>,
    health: crate::capture_health::CaptureMonitor,
    system_app: Option<AppAudioTarget>,
}

fn start_authorized(shared: &Shared, call_id: Option<Uuid>, source: StartSource) -> bool {
    if source == StartSource::User && call_id.is_none() {
        return true;
    }
    let Some(call_id) = call_id else {
        return false;
    };
    let mode = shared.settings().auto_record_mode;
    shared.detected_call.lock().as_ref().is_some_and(|call| {
        call.id == call_id
            && call.current
            && match source {
                StartSource::User | StartSource::Confirmed => {
                    mode != lokalbot_core::settings::AutoRecordMode::Manual
                }
                StartSource::Detector | StartSource::CalendarHandoff => {
                    crate::detector::start_mode(mode, &call.meeting)
                        == lokalbot_core::settings::AutoRecordMode::Automatic
                }
            }
    })
}

fn audio_target(meeting: &lokalbot_platform::DetectedMeeting) -> AppAudioTarget {
    AppAudioTarget {
        pid: meeting.audio_pid,
        process_name: meeting.process_name.clone(),
        app_name: meeting.app_name.clone(),
        keep_app_scope: meeting.microphone_detected,
    }
}

fn accepts_call(recording_url: Option<&str>, detected_url: Option<&str>) -> bool {
    let room = |url: &str| {
        lokalbot_core::calendar::meeting_room(url).map_or_else(|| url.to_string(), |room| room.url)
    };
    match (recording_url, detected_url) {
        (Some(recording), Some(detected)) => room(recording) == room(detected),
        _ => true,
    }
}

fn bind_detected_call(
    active: &mut Active,
    detected: &lokalbot_platform::DetectedMeeting,
    library: &Library,
) {
    if !accepts_call(
        active.meeting.meeting_url.as_deref(),
        detected.meeting_url.as_deref(),
    ) {
        return;
    }
    let bound_app = active.system_app.is_none();
    if let Some(next) = next_target(active.system_app.as_ref(), Some(&audio_target(detected))) {
        active.recorder.set_system_app(next.clone());
        active.system_app = Some(next);
    }
    let same_app = !bound_app
        && active
            .system_app
            .as_ref()
            .is_some_and(|app| app.same_app(&audio_target(detected)));
    if (bound_app || same_app)
        && active.meeting.meeting_url.is_none()
        && detected.meeting_url.is_some()
    {
        active.meeting.meeting_url = detected.meeting_url.clone();
        if let Err(err) = library.save_meeting(&active.meeting) {
            log::warn!("could not save the room of the recording: {err:#}");
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct RecordingStart {
    pub title: Option<String>,
    pub app_name: Option<String>,
    pub calendar: Option<CalendarEvent>,
    pub source: StartSource,
    pub call_id: Option<Uuid>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StartSource {
    #[default]
    User,
    Detector,
    Confirmed,
    CalendarHandoff,
}

impl Recording {
    pub fn new(shared: Arc<Shared>, pipeline: Pipeline) -> Self {
        Self {
            shared,
            pipeline,
            commands: None,
            active: Arc::new(Mutex::new(None)),
            last_stopped_event: Mutex::new(None),
            pending: Mutex::new(HashMap::new()),
            free_bytes: lokalbot_platform::disk::available_bytes,
        }
    }

    pub fn with_commands(mut self, commands: Sender<Command>) -> Self {
        self.commands = Some(commands);
        self
    }

    pub fn active_meeting_id(&self) -> Option<Uuid> {
        self.active.lock().as_ref().map(|a| a.meeting.id)
    }

    pub fn start(&self, request: RecordingStart) {
        if request.source != StartSource::CalendarHandoff
            && self.shared.dictation_state.lock().is_busy()
        {
            self.refuse(lokalbot_i18n::tr(
                "Finish or cancel dictation before starting a meeting recording.",
            ));
            return;
        }
        if self.active.lock().is_some() {
            if request.source == StartSource::User {
                self.shared.message("LokalBot is already recording.");
            }
            return;
        }
        if request.source == StartSource::Detector {
            let last = self.last_stopped_event.lock().clone();
            if calendar_policy::should_suppress_repeat(
                request.calendar.as_ref().map(|e| e.external_id.as_str()),
                last.as_ref().map(|(id, _)| id.as_str()),
                last.as_ref().map(|(_, at)| *at),
                Utc::now(),
                calendar_policy::REPEAT_COOLDOWN,
            ) {
                log::info!("not recording again a calendar event the user just stopped");
                return;
            }
        }
        let root = self.shared.library.paths().root();
        if !start_authorized(&self.shared, request.call_id, request.source) {
            if request.source == StartSource::User {
                self.refuse(lokalbot_i18n::tr(
                    "The detected call changed. Press Record again to start recording.",
                ));
            }
            return;
        }
        if let Some(advisory) = recording_advisory((self.free_bytes)(root)) {
            log::warn!("not recording: low disk space");
            self.refuse(&advisory);
            return;
        }
        if let Err(err) = self.try_start(request) {
            log::error!("could not start recording: {err:#}");
            self.shared
                .emit(EngineEvent::Recording(RecordingUpdate::Failed {
                    message: format!("Recording could not start: {err:#}"),
                }));
        }
    }

    fn refuse(&self, message: &str) {
        self.shared
            .emit(EngineEvent::Recording(RecordingUpdate::Failed {
                message: message.to_string(),
            }));
    }

    fn try_start(&self, request: RecordingStart) -> Result<()> {
        let settings = self.shared.settings();
        let library = &self.shared.library;
        let calendar_title = request
            .calendar
            .as_ref()
            .filter(|_| settings.use_calendar_titles)
            .map(|event| event.title.trim())
            .filter(|title| !title.is_empty());
        let title = match calendar_title {
            Some(title) => title.to_string(),
            None => request.title.clone().unwrap_or_else(|| {
                calendar_policy::recording_title(None, false, request.app_name.as_deref())
            }),
        };
        let app_name = request.app_name.unwrap_or_else(|| "Recording".to_string());
        let mut meeting =
            library.create_meeting(&title, &app_name, lokalbot_core::time::now_seconds())?;
        if let Some(event) = &request.calendar {
            calendar_policy::stamp_meeting(&mut meeting, event, settings.use_calendar_agenda);
            if let Err(err) = library.save_meeting(&meeting) {
                log::warn!("could not save the calendar details of the recording: {err:#}");
            }
        }
        let detected = self.shared.detected_meeting.lock().clone().filter(|call| {
            accepts_call(meeting.meeting_url.as_deref(), call.meeting_url.as_deref())
        });
        let system_app = detected
            .as_ref()
            .filter(|_| settings.record_system_audio)
            .map(audio_target);
        if meeting.meeting_url.is_none()
            && let Some(url) = detected.as_ref().and_then(|call| call.meeting_url.clone())
        {
            meeting.meeting_url = Some(url);
            if let Err(err) = library.save_meeting(&meeting) {
                log::warn!("could not save the room of the recording: {err:#}");
            }
        }
        let options = RecorderOptions {
            mic_device: Some(settings.microphone_device.clone()).filter(|d| !d.is_empty()),
            capture_system: settings.record_system_audio,
            system_app: system_app.clone(),
        };
        let recorder = match Recorder::start(&library.meeting_dir(&meeting), options) {
            Ok(recorder) => recorder,
            Err(err) => {
                let _ = library.delete_meeting(&meeting);
                return Err(err).context("opening the microphone");
            }
        };
        let has_system_audio = recorder.has_system_audio();
        let ticker_stop = Arc::new(AtomicBool::new(false));
        let ticker = {
            let active = self.active.clone();
            let shared = self.shared.clone();
            let stop = ticker_stop.clone();
            let commands = self.commands.clone();
            let watched_meeting_id = meeting.id;
            std::thread::Builder::new()
                .name("lokalbot-recording-levels".into())
                .spawn(move || {
                    let mut silence_watch = SilenceWatch::new(Instant::now());
                    let mut reminder = SpeechReminder::default();
                    let mut silence_stop_sent = false;
                    while !stop.load(Ordering::Relaxed) {
                        let mut should_stop_for_silence = false;
                        if let Some(active) = active.lock().as_mut() {
                            let detected = shared.detected_meeting.lock().clone();
                            if let Some(detected) = &detected
                                && active.recorder.has_system_audio()
                            {
                                bind_detected_call(active, detected, &shared.library);
                            }
                            if let Some((warnings, notify)) = active.health.tick(&active.recorder) {
                                shared.emit(EngineEvent::Recording(
                                    RecordingUpdate::CaptureWarnings { warnings, notify },
                                ));
                            }
                            let levels = active.recorder.levels();
                            let status = active.recorder.status();
                            if !silence_stop_sent
                                && silence_watch
                                    .observe(levels.mic.max(levels.system), Instant::now())
                            {
                                silence_stop_sent = true;
                                should_stop_for_silence = true;
                            }
                            if !silence_stop_sent {
                                match reminder.observe(active.recorder.time_without_speech()) {
                                    SpeechReminderAction::Notify => {
                                        shared.emit(EngineEvent::Recording(
                                            RecordingUpdate::SpeechReminder(watched_meeting_id),
                                        ));
                                    }
                                    SpeechReminderAction::Dismiss => {
                                        shared.emit(EngineEvent::Recording(
                                            RecordingUpdate::SpeechReminderDismissed(
                                                watched_meeting_id,
                                            ),
                                        ));
                                    }
                                    SpeechReminderAction::None => {}
                                }
                            }
                            shared.emit(EngineEvent::Recording(RecordingUpdate::Levels {
                                mic: levels.mic,
                                system: levels.system,
                                mic_status: status.mic.label().to_string(),
                                system_status: status.system.label().to_string(),
                                elapsed_seconds: active.recorder.elapsed().as_secs_f64(),
                                last_recovery: active.recorder.since_recovery().and_then(|since| {
                                    chrono::Duration::from_std(since)
                                        .ok()
                                        .map(|since| chrono::Utc::now() - since)
                                }),
                            }));
                        }
                        if should_stop_for_silence && let Some(commands) = &commands {
                            let _ = commands
                                .send(Command::StopRecordingForInactivity(watched_meeting_id));
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                })?
        };
        self.shared.capture_active.store(true, Ordering::Relaxed);
        self.shared.recording_active.store(true, Ordering::Relaxed);
        self.shared.background_conditions_changed();
        *self.shared.recording_meeting.lock() = Some(meeting.id);
        self.shared
            .emit(EngineEvent::Recording(RecordingUpdate::Started {
                meeting: meeting.clone(),
                has_system_audio,
            }));
        self.shared.emit(EngineEvent::LibraryChanged);
        let health = crate::capture_health::CaptureMonitor::new(
            library.meeting_dir(&meeting),
            library.paths().root().to_path_buf(),
            settings.record_system_audio,
        );
        *self.active.lock() = Some(Active {
            meeting,
            recorder,
            ticker_stop,
            ticker: Some(ticker),
            automatic: request.source != StartSource::User,
            call_id: request.call_id,
            health,
            system_app,
        });
        Ok(())
    }

    pub fn stop(&self) {
        let event = self
            .active
            .lock()
            .as_ref()
            .and_then(|active| active.meeting.calendar_event_id.clone());
        if let Some(event) = event {
            *self.last_stopped_event.lock() = Some((event, Utc::now()));
        }
        self.finish(true);
    }

    pub fn follows_call(&self, call_id: Uuid) -> bool {
        self.active
            .lock()
            .as_ref()
            .is_some_and(|active| active.call_id == Some(call_id))
    }

    pub fn can_handoff(&self, call_id: Uuid) -> bool {
        self.active
            .lock()
            .as_ref()
            .is_some_and(|active| active.automatic && active.call_id == Some(call_id))
    }

    pub fn call_ended(&self) {
        if self
            .active
            .lock()
            .as_ref()
            .is_some_and(|a| a.call_id.is_some())
        {
            *self.last_stopped_event.lock() = None;
            self.finish(true);
        }
    }

    pub fn split_for_calendar_handoff(&self, next: RecordingStart) {
        let current = self
            .active
            .lock()
            .as_ref()
            .map(|active| (active.automatic, active.meeting.calendar_event_id.clone()));
        let Some((true, current_event)) = current else {
            return;
        };
        let next_event = next.calendar.as_ref().map(|e| e.external_id.as_str());
        if !calendar_policy::should_split_for_calendar_handoff(current_event.as_deref(), next_event)
        {
            return;
        }
        log::info!("calendar handoff: starting a new recording for the next event");
        self.finish(true);
        self.start(RecordingStart {
            source: StartSource::CalendarHandoff,
            ..next
        });
    }

    pub fn active_folder(&self) -> Option<std::path::PathBuf> {
        let active = self.active.lock();
        active
            .as_ref()
            .map(|active| self.shared.library.meeting_dir(&active.meeting))
    }

    pub fn prepare_for_quit(&self) -> bool {
        let retry: Vec<Uuid> = self.pending.lock().keys().copied().collect();
        self.finish(false);
        for id in retry {
            self.persist(id, true);
        }
        self.pending.lock().is_empty()
    }

    fn finish(&self, process_now: bool) {
        let Some(mut active) = self.active.lock().take() else {
            return;
        };
        active.ticker_stop.store(true, Ordering::Relaxed);
        if let Some(ticker) = active.ticker.take() {
            let _ = ticker.join();
        }
        self.shared.recording_active.store(false, Ordering::Relaxed);
        self.shared.background_conditions_changed();
        self.shared.capture_active.store(false, Ordering::Relaxed);
        *self.shared.recording_meeting.lock() = None;
        let meeting = active.meeting;
        let mut health = active.health;
        let stopped = active.recorder.stop();
        let write_failed = match &stopped {
            Ok(result) => {
                result.write_failed
                    || result
                        .warnings
                        .iter()
                        .any(|w| w.contains("could not finish"))
            }
            Err(_) => true,
        };
        health.finish(write_failed);
        self.finish_stopped(meeting, stopped, process_now);
    }

    fn finish_stopped(
        &self,
        mut meeting: Meeting,
        stopped: Result<lokalbot_audio::RecordingResult>,
        process_now: bool,
    ) -> bool {
        let write_failed = match &stopped {
            Ok(result) => {
                result.write_failed
                    || result
                        .warnings
                        .iter()
                        .any(|w| w.contains("could not finish"))
            }
            Err(_) => true,
        };
        let mut warnings = match stopped {
            Ok(result) => {
                meeting.has_system_track = result.has_system_audio && result.system.is_some();
                meeting.recorded_duration = Some(result.mic_seconds.max(result.system_seconds));
                result.warnings
            }
            Err(err) => vec![format!("Saving the recording reported an error: {err:#}")],
        };
        let unfinalized = write_failed
            && reconcile_after_write_failure(&self.shared.library, &mut meeting, &mut warnings);
        if unfinalized {
            let id = meeting.id;
            self.shared
                .emit(EngineEvent::Recording(RecordingUpdate::Stopped {
                    meeting_id: id,
                    warnings,
                    saved: None,
                }));
            self.shared.emit(EngineEvent::LibraryChanged);
            return false;
        }
        let ended = lokalbot_core::time::now_seconds();
        meeting.ended_at = Some(ended);
        if let Some(recorded) = meeting.recorded_duration {
            let session = (ended - meeting.started_at).num_milliseconds() as f64 / 1000.0;
            if let Some(warning) = short_capture_warning(recorded, session) {
                warnings.insert(0, warning);
            }
        }
        self.finalize(meeting, process_now, warnings)
    }

    fn finalize(&self, meeting: Meeting, process_now: bool, warnings: Vec<String>) -> bool {
        let settings = self.shared.settings();
        let id = meeting.id;
        let library = &self.shared.library;
        self.pending.lock().insert(
            id,
            PendingFinalization {
                meeting: meeting.clone(),
                transcribe: settings.auto_transcribe,
                summarize: settings.auto_summarize,
                metadata_saved: false,
            },
        );
        let saved = self.persist(id, !process_now);
        let meeting = current_metadata(library, &meeting).unwrap_or(meeting);
        if let Err(err) = library.reindex_meeting(&meeting) {
            log::warn!("indexing the new meeting failed: {err:#}");
        }
        let notice = (saved && process_now).then(|| {
            let waiting = settings.auto_transcribe && !self.pipeline.transcription_ready();
            RecordingSaved {
                title: meeting.display_title(),
                duration_seconds: meeting.duration_seconds(),
                will_transcribe: settings.auto_transcribe && !waiting,
                waiting_for_models: waiting,
            }
        });
        self.shared
            .emit(EngineEvent::Recording(RecordingUpdate::Stopped {
                meeting_id: id,
                warnings,
                saved: notice,
            }));
        self.shared.emit(EngineEvent::LibraryChanged);
        saved
    }

    fn persist(&self, id: Uuid, defer_processing: bool) -> bool {
        let mut pending = self.pending.lock();
        let Some(entry) = pending.get_mut(&id) else {
            return true;
        };
        let library = &self.shared.library;
        let folder = library.meeting_dir(&entry.meeting);
        if !folder.is_dir() {
            pending.remove(&id);
            return true;
        }
        if let Some(current) = current_metadata(library, &entry.meeting) {
            entry.meeting = merging_finalization(&entry.meeting, current);
        }
        if !entry.metadata_saved {
            if let Err(err) = library.save_meeting(&entry.meeting) {
                self.shared.error(lokalbot_i18n::format(
                    "Capture stopped and audio was retained, but meeting details could not be saved: {err}. Resolve the storage error, then retry quitting to save them.",
                    &[("err", format!("{err:#}"))],
                ));
                return false;
            }
            entry.metadata_saved = true;
        }
        if entry.transcribe {
            let queued = if defer_processing {
                self.pipeline
                    .defer_until_next_launch(id, entry.summarize)
                    .inspect_err(|err| log::warn!("could not queue {id}: {err:#}"))
                    .is_ok()
            } else {
                self.pipeline.enqueue(id, true, entry.summarize, false)
            };
            if !queued {
                self.shared.error(lokalbot_i18n::tr(
                    "Recording saved, but its processing job could not be saved. Resolve the storage error, then retry quitting to keep automatic processing queued.",
                ));
                return false;
            }
        }
        pending.remove(&id);
        true
    }
}

fn reconcile_after_write_failure(
    library: &Library,
    meeting: &mut Meeting,
    warnings: &mut Vec<String>,
) -> bool {
    let folder = library.meeting_dir(meeting);
    let mut unfinalized = false;
    let mut longest = meeting.recorded_duration.unwrap_or(0.0);
    let mut has_system = meeting.has_system_track;
    for (file, is_system) in [
        (lokalbot_audio::MIC_FILE, false),
        (lokalbot_audio::SYSTEM_FILE, true),
    ] {
        let path = folder.join(file);
        if !path.is_file() {
            continue;
        }
        match lokalbot_audio::repair_wav(&path) {
            Ok(_) => {
                let seconds = lokalbot_audio::duration_seconds(&path).unwrap_or(0.0);
                longest = longest.max(seconds);
                if is_system && seconds > 0.0 {
                    has_system = true;
                }
            }
            Err(err) => {
                log::warn!(
                    "could not repair {} after write failure: {err}",
                    path.display()
                );
                unfinalized = true;
            }
        }
    }
    meeting.has_system_track = has_system;
    if longest > 0.0 {
        meeting.recorded_duration = Some(longest);
    }
    if unfinalized {
        warnings.push(
            "Some audio could not be finalized because of a storage error; LokalBot will recover it on the next launch once space is available."
                .into(),
        );
    }
    unfinalized
}

fn current_metadata(library: &Library, meeting: &Meeting) -> Option<Meeting> {
    let path = library
        .meeting_dir(meeting)
        .join(lokalbot_core::library::META_FILE);
    let mut current: Meeting = lokalbot_core::library::read_json(&path).ok().flatten()?;
    current.relative_path = meeting.relative_path.clone();
    (current.id == meeting.id).then_some(current)
}

fn merging_finalization(finalized: &Meeting, current: Meeting) -> Meeting {
    let mut merged = current;
    if merged.ended_at.is_none() {
        merged.ended_at = finalized.ended_at;
        merged.has_system_track |= finalized.has_system_track;
        if merged.recorded_duration.is_none() {
            merged.recorded_duration = finalized.recorded_duration;
        }
        if merged.content_range.is_none()
            && merged.content_range_source != Some(lokalbot_core::ContentRangeSource::UserReviewed)
        {
            merged.content_range = finalized.content_range;
            merged.content_range_source = finalized.content_range_source;
        }
        if merged.capture_intent.is_none() {
            merged.capture_intent = finalized.capture_intent.clone();
        }
    }
    merged
}

pub fn recover_unfinished_recordings(library: &Library, settings: &Settings) -> Vec<Uuid> {
    if library.is_read_only() {
        return Vec::new();
    }
    let meetings = match library.list_meetings() {
        Ok(meetings) => meetings,
        Err(err) => {
            log::warn!("could not look for unfinished recordings: {err:#}");
            return Vec::new();
        }
    };
    let mut recovered = Vec::new();
    for mut meeting in meetings.into_iter().filter(Meeting::is_live) {
        let audio = library.audio(&meeting);
        let mut last_write: Option<DateTime<Utc>> = None;
        let mut longest = 0.0f64;
        let mut system_seconds = 0.0f64;
        for (path, system) in [(audio.mic, false), (audio.system, true)] {
            let Some(path) = path else { continue };
            let Ok(modified) = std::fs::metadata(&path).and_then(|m| m.modified()) else {
                continue;
            };
            last_write = last_write.max(Some(DateTime::<Utc>::from(modified)));
            let wav = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("wav"));
            if wav && let Err(err) = lokalbot_audio::repair_wav(&path) {
                log::warn!("could not repair {}: {err}", path.display());
                continue;
            }
            let seconds = lokalbot_audio::duration_seconds(&path).unwrap_or(0.0);
            longest = longest.max(seconds);
            if system {
                system_seconds = seconds;
            }
        }
        let audio_end =
            meeting.started_at + chrono::Duration::milliseconds((longest * 1000.0).round() as i64);
        meeting.ended_at = Some(
            last_write
                .map_or(audio_end, |write| write.max(audio_end))
                .max(meeting.started_at),
        );
        meeting.has_system_track = system_seconds > 0.0;
        if longest > 0.0 {
            meeting.recorded_duration = Some(longest);
        }
        if let Err(err) = library.save_meeting(&meeting) {
            log::warn!(
                "could not close the unfinished recording {}: {err:#}",
                meeting.id
            );
            continue;
        }
        if let Err(err) = library.reindex_meeting(&meeting) {
            log::warn!("indexing the recovered recording failed: {err:#}");
        }
        log::info!(
            "closed recording {} that an earlier run left open ({longest:.1} s of audio)",
            meeting.id
        );
        if longest > 0.0
            && settings.auto_transcribe
            && let Err(err) = library.enqueue_job(meeting.id, true, settings.auto_summarize, false)
        {
            log::warn!("could not queue the recovered recording: {err:#}");
        }
        recovered.push(meeting.id);
    }
    recovered
}

#[cfg(test)]
mod tests {
    use super::*;
    use lokalbot_core::LibraryPaths;

    #[test]
    fn a_recording_that_names_a_room_accepts_only_that_room() {
        let room = "https://meet.google.com/abc-defg-hij";
        assert!(accepts_call(None, Some(room)));
        assert!(accepts_call(Some(room), None));
        assert!(accepts_call(Some(room), Some(room)));
        assert!(accepts_call(
            Some("https://meet.google.com/abc-defg-hij?authuser=0"),
            Some(room)
        ));
        assert!(!accepts_call(
            Some("https://meet.google.com/xyz-xyzx-xyz"),
            Some(room)
        ));
        assert!(!accepts_call(Some("https://zoom.us/j/1"), Some(room)));
    }

    #[test]
    fn the_sound_target_is_the_top_process_of_the_call() {
        let target = audio_target(&lokalbot_platform::DetectedMeeting {
            app_name: "Teams".into(),
            process_name: "msedgewebview2.exe".into(),
            pid: 30,
            audio_pid: 10,
            meeting_url: None,
            title_hint: None,
            microphone_detected: false,
            needs_confirmation: false,
        });
        assert_eq!(target.pid, 10);
        assert_eq!(target.app_name, "Teams");
        assert!(!target.keep_app_scope);
        let express = audio_target(&lokalbot_platform::DetectedMeeting {
            app_name: "eXpress".into(),
            process_name: "eXpress.exe".into(),
            pid: 10,
            audio_pid: 10,
            meeting_url: None,
            title_hint: None,
            microphone_detected: true,
            needs_confirmation: false,
        });
        assert!(express.keep_app_scope);
    }

    fn crashed_recording(library: &Library, seconds: f64, system: bool) -> Meeting {
        let started = lokalbot_core::time::now_seconds() - chrono::Duration::seconds(600);
        let meeting = library
            .create_meeting("Manual recording", "Recording", started)
            .unwrap();
        let folder = library.meeting_dir(&meeting);
        let samples = vec![0.25f32; (seconds * 16_000.0) as usize];
        let mut tracks = vec![lokalbot_audio::MIC_FILE];
        if system {
            tracks.push(lokalbot_audio::SYSTEM_FILE);
        }
        for track in tracks {
            let path = folder.join(track);
            lokalbot_audio::write_wav_16k(&path, &samples).unwrap();
            let mut bytes = std::fs::read(&path).unwrap();
            bytes[4..8].copy_from_slice(&36u32.to_le_bytes());
            bytes[40..44].copy_from_slice(&0u32.to_le_bytes());
            std::fs::write(&path, bytes).unwrap();
        }
        meeting
    }

    fn library() -> (tempfile::TempDir, Library) {
        let dir = tempfile::tempdir().unwrap();
        let library = Library::open(LibraryPaths::new(dir.path())).unwrap();
        (dir, library)
    }

    struct Harness {
        _dir: tempfile::TempDir,
        recording: Recording,
        pipeline: Pipeline,
        shared: Arc<Shared>,
        events: Arc<Mutex<Vec<EngineEvent>>>,
    }

    impl Harness {
        fn new(settings: Settings) -> Self {
            let (dir, library) = library();
            let events = Arc::new(Mutex::new(Vec::new()));
            let log = events.clone();
            let shared = Shared::for_tests(library, settings, move |event| log.lock().push(event));
            let models = crate::models::Models::new(shared.clone());
            let pipeline = Pipeline::start(shared.clone(), models);
            pipeline.stop();
            let mut recording = Recording::new(shared.clone(), pipeline.clone());
            recording.free_bytes = |_| Some(50_000_000_000);
            Self {
                _dir: dir,
                recording,
                pipeline,
                shared,
                events,
            }
        }

        fn library(&self) -> &Library {
            &self.shared.library
        }

        fn stopped_meeting(&self, seconds: f64) -> Meeting {
            let started = lokalbot_core::time::now_seconds() - chrono::Duration::seconds(600);
            let mut meeting = self
                .library()
                .create_meeting("Weekly sync", "Zoom", started)
                .unwrap();
            lokalbot_audio::write_wav_16k(
                &self
                    .library()
                    .meeting_dir(&meeting)
                    .join(lokalbot_audio::MIC_FILE),
                &vec![0.25f32; (seconds * 16_000.0) as usize],
            )
            .unwrap();
            meeting.ended_at = Some(lokalbot_core::time::now_seconds());
            meeting.recorded_duration = Some(seconds);
            meeting
        }

        fn stops(&self) -> Vec<(Vec<String>, Option<RecordingSaved>)> {
            self.events
                .lock()
                .iter()
                .filter_map(|event| match event {
                    EngineEvent::Recording(RecordingUpdate::Stopped {
                        warnings, saved, ..
                    }) => Some((warnings.clone(), saved.clone())),
                    _ => None,
                })
                .collect()
        }

        fn refusals(&self) -> Vec<String> {
            self.events
                .lock()
                .iter()
                .filter_map(|event| match event {
                    EngineEvent::Recording(RecordingUpdate::Failed { message }) => {
                        Some(message.clone())
                    }
                    _ => None,
                })
                .collect()
        }

        #[cfg(unix)]
        fn errors(&self) -> Vec<String> {
            self.events
                .lock()
                .iter()
                .filter_map(|event| match event {
                    EngineEvent::Message {
                        text,
                        is_error: true,
                    } => Some(text.clone()),
                    _ => None,
                })
                .collect()
        }
    }

    fn manual_start() -> RecordingStart {
        RecordingStart::default()
    }

    fn published_call(id: Uuid, current: bool) -> crate::detector::DetectedCall {
        crate::detector::DetectedCall {
            id,
            current,
            meeting: lokalbot_platform::DetectedMeeting {
                app_name: "Teams".into(),
                process_name: "teams-for-linux".into(),
                pid: 4,
                audio_pid: 4,
                meeting_url: None,
                title_hint: None,
                microphone_detected: false,
                needs_confirmation: false,
            },
        }
    }

    #[test]
    fn reminder_stop_cannot_end_a_later_recording() {
        let id = Uuid::new_v4();
        assert!(reminder_applies(id, Some(id)));
        assert!(!reminder_applies(id, Some(Uuid::new_v4())));
        assert!(!reminder_applies(id, None));
    }

    #[test]
    fn reminder_fires_once_per_quiet_stretch_and_rearms_after_sustained_speech() {
        let mut reminder = SpeechReminder::default();
        assert_eq!(
            reminder.observe(Duration::from_secs(299)),
            SpeechReminderAction::None
        );
        assert_eq!(reminder.observe(Duration::ZERO), SpeechReminderAction::None);
        assert_eq!(
            reminder.observe(Duration::from_secs(299)),
            SpeechReminderAction::None
        );
        assert_eq!(
            reminder.observe(Duration::from_secs(300)),
            SpeechReminderAction::Notify
        );
        assert_eq!(
            reminder.observe(Duration::from_secs(301)),
            SpeechReminderAction::None
        );
        assert_eq!(
            reminder.observe(Duration::ZERO),
            SpeechReminderAction::Dismiss
        );
        assert_eq!(
            reminder.observe(Duration::from_secs(299)),
            SpeechReminderAction::None
        );
        assert_eq!(
            reminder.observe(Duration::from_secs(300)),
            SpeechReminderAction::Notify
        );
        assert_eq!(
            reminder.observe(Duration::from_secs(301)),
            SpeechReminderAction::None
        );
        assert_eq!(
            SpeechReminder::default().observe(Duration::from_secs(301)),
            SpeechReminderAction::Notify
        );
    }

    #[test]
    fn silence_still_ends_a_recording_after_fifteen_quiet_minutes() {
        let start = Instant::now();
        let mut quiet = SilenceWatch::new(start);
        assert!(!quiet.observe(0.0, start + Duration::from_secs(15 * 60 - 1)));
        assert!(quiet.observe(0.0, start + Duration::from_secs(15 * 60)));

        let mut talking = SilenceWatch::new(start);
        for second in 0..12 {
            assert!(
                !talking.observe(1.0, start + Duration::from_secs(second)),
                "second {second}"
            );
        }
        assert!(!talking.observe(0.0, start + Duration::from_secs(15 * 60)));
        assert!(talking.observe(0.0, start + Duration::from_secs(15 * 60 + 12)));
    }

    #[test]
    fn record_can_follow_only_the_current_call() {
        let harness = Harness::new(Settings {
            auto_record_mode: lokalbot_core::settings::AutoRecordMode::Ask,
            ..Settings::default()
        });
        let id = Uuid::new_v4();
        let allowed = || start_authorized(&harness.shared, Some(id), StartSource::User);
        assert!(!allowed());
        *harness.shared.detected_call.lock() = Some(published_call(id, true));
        assert!(allowed());
        *harness.shared.detected_call.lock() = Some(published_call(id, false));
        assert!(!allowed());
        *harness.shared.detected_call.lock() = Some(published_call(Uuid::new_v4(), true));
        assert!(!allowed());
    }

    #[test]
    fn record_uses_the_call_at_start_unless_independent_or_manual() {
        use lokalbot_core::settings::AutoRecordMode;
        for mode in [
            AutoRecordMode::Ask,
            AutoRecordMode::Automatic,
            AutoRecordMode::Manual,
        ] {
            let harness = Harness::new(Settings {
                auto_record_mode: mode,
                ..Settings::default()
            });
            let start = |follow| crate::user_recording_start(&harness.shared, None, None, follow);
            let before = start(true);
            let id = Uuid::new_v4();
            *harness.shared.detected_call.lock() = Some(published_call(id, true));
            assert_eq!(before.call_id, None);
            let restart = start(true);
            assert_eq!(restart.source, StartSource::User);
            assert_eq!(
                restart.call_id,
                (mode != AutoRecordMode::Manual).then_some(id)
            );
            assert_eq!(restart.app_name.as_deref(), Some("Teams"));
            assert_eq!(start(false).call_id, None);
            assert_eq!(
                crate::user_recording_start(&harness.shared, None, Some("Zoom".into()), true)
                    .call_id,
                None
            );
            *harness.shared.detected_call.lock() = Some(published_call(id, false));
            assert_eq!(start(true).call_id, None);
        }
    }

    #[test]
    fn stale_user_start_reports_why_recording_did_not_start() {
        let harness = Harness::new(Settings::default());
        harness.recording.start(RecordingStart {
            call_id: Some(Uuid::new_v4()),
            ..manual_start()
        });
        assert_eq!(harness.refusals().len(), 1);
        assert!(harness.library().list_meetings().unwrap().is_empty());
    }

    #[test]
    fn a_notification_for_a_call_that_has_ended_does_not_start() {
        let mut harness = Harness::new(Settings::default());
        harness.recording.free_bytes =
            |_| panic!("a finished call reached the recording preflight");
        let id = Uuid::new_v4();
        *harness.shared.detected_call.lock() = Some(published_call(id, false));
        harness.recording.start(RecordingStart {
            source: StartSource::Confirmed,
            call_id: Some(id),
            ..Default::default()
        });
        *harness.shared.detected_call.lock() = Some(published_call(Uuid::new_v4(), true));
        harness.recording.start(RecordingStart {
            source: StartSource::Confirmed,
            call_id: Some(id),
            ..Default::default()
        });
        harness.recording.start(RecordingStart {
            source: StartSource::Detector,
            call_id: Some(id),
            ..Default::default()
        });
        assert!(harness.library().list_meetings().unwrap().is_empty());
    }

    #[test]
    fn manual_mode_does_not_accept_the_detection_notification() {
        let mut harness = Harness::new(Settings {
            auto_record_mode: lokalbot_core::settings::AutoRecordMode::Manual,
            ..Settings::default()
        });
        harness.recording.free_bytes = |_| panic!("manual mode reached the recording preflight");
        let id = Uuid::new_v4();
        *harness.shared.detected_call.lock() = Some(published_call(id, true));
        harness.recording.start(RecordingStart {
            source: StartSource::Confirmed,
            call_id: Some(id),
            ..Default::default()
        });
        assert!(harness.library().list_meetings().unwrap().is_empty());
    }

    #[test]
    fn a_nearly_full_disk_refuses_the_recording_up_front() {
        let mut harness = Harness::new(Settings::default());
        harness.recording.free_bytes = |_| Some(250_000_000);
        harness.recording.start(manual_start());
        let refusals = harness.refusals();
        assert_eq!(refusals.len(), 1, "{refusals:?}");
        assert!(
            refusals[0].contains("1 GB") && refusals[0].contains("250 MB"),
            "{refusals:?}"
        );
        assert!(harness.library().list_meetings().unwrap().is_empty());
        assert!(!harness.shared.recording_active.load(Ordering::Relaxed));
    }

    #[test]
    fn a_disk_that_cannot_say_does_not_refuse() {
        assert_eq!(recording_advisory(None), None);
        assert_eq!(recording_advisory(Some(1_000_000_000)), None);
    }

    #[test]
    fn no_entry_point_starts_a_recording_during_dictation() {
        for (source, calendar) in [
            (StartSource::User, None),
            (StartSource::Detector, None),
            (StartSource::User, Some(calendar_event("standup"))),
        ] {
            let harness = Harness::new(Settings::default());
            *harness.shared.dictation_state.lock() = crate::dictation::State::Working;
            harness.recording.start(RecordingStart {
                source,
                calendar,
                ..Default::default()
            });
            assert_eq!(
                harness.refusals(),
                vec!["Finish or cancel dictation before starting a meeting recording.".to_string()]
            );
            assert!(harness.library().list_meetings().unwrap().is_empty());
        }
    }

    fn calendar_event(id: &str) -> CalendarEvent {
        let now = Utc::now();
        CalendarEvent {
            provider: "ical".into(),
            external_id: id.into(),
            title: "Standup".into(),
            start: now,
            end: now + chrono::Duration::minutes(30),
            meeting_url: None,
            source_calendar_title: None,
            participant_names: Vec::new(),
            participant_identities: Vec::new(),
            agenda: None,
        }
    }

    #[test]
    fn quitting_saves_the_recording_and_defers_its_processing() {
        let harness = Harness::new(Settings {
            auto_transcribe: true,
            auto_summarize: true,
            ..Settings::default()
        });
        let meeting = harness.stopped_meeting(4.0);
        assert!(
            harness
                .recording
                .finalize(meeting.clone(), false, Vec::new())
        );
        assert!(harness.recording.prepare_for_quit());

        let saved = harness.library().meeting(meeting.id).unwrap().unwrap();
        assert!(!saved.is_live());
        assert_eq!(saved.recorded_duration, Some(4.0));
        let jobs = harness.library().pending_jobs().unwrap();
        assert_eq!(jobs.len(), 1);
        assert!(jobs[0].transcribe && jobs[0].summarize);
        assert!(!harness.pipeline.is_processing(meeting.id));
        assert_eq!(harness.stops(), vec![(Vec::new(), None)]);
    }

    #[test]
    fn a_durable_request_outranks_the_deferred_one() {
        let harness = Harness::new(Settings::default());
        let meeting = harness.stopped_meeting(4.0);
        harness
            .library()
            .enqueue_job(meeting.id, true, false, true)
            .unwrap();
        assert!(
            harness
                .recording
                .finalize(meeting.clone(), false, Vec::new())
        );
        let job = harness.library().job(meeting.id).unwrap().unwrap();
        assert!(!job.summarize && !job.summary_follows_setting);
    }

    #[cfg(unix)]
    #[test]
    fn quit_is_refused_until_the_details_are_saved() {
        use std::os::unix::fs::PermissionsExt as _;
        let harness = Harness::new(Settings::default());
        let meeting = harness.stopped_meeting(4.0);
        let folder = harness.library().meeting_dir(&meeting);
        let lock = |mode| {
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        lock(0o500);
        assert!(
            !harness
                .recording
                .finalize(meeting.clone(), false, Vec::new())
        );
        assert!(!harness.recording.prepare_for_quit());
        let errors = harness.errors();
        assert!(
            errors.iter().all(|e| e.contains("retry quitting")) && errors.len() == 2,
            "{errors:?}"
        );
        assert!(harness.library().pending_jobs().unwrap().is_empty());
        lock(0o700);

        assert!(harness.recording.prepare_for_quit());
        assert!(
            !harness
                .library()
                .meeting(meeting.id)
                .unwrap()
                .unwrap()
                .is_live()
        );
        assert_eq!(harness.library().pending_jobs().unwrap().len(), 1);
    }

    #[test]
    fn a_deleted_meeting_no_longer_blocks_quitting() {
        let harness = Harness::new(Settings::default());
        let meeting = harness.stopped_meeting(4.0);
        harness.recording.pending.lock().insert(
            meeting.id,
            PendingFinalization {
                meeting: meeting.clone(),
                transcribe: true,
                summarize: true,
                metadata_saved: false,
            },
        );
        std::fs::remove_dir_all(harness.library().meeting_dir(&meeting)).unwrap();
        assert!(harness.recording.prepare_for_quit());
    }

    #[test]
    fn the_details_saved_during_a_recording_win() {
        let harness = Harness::new(Settings::default());
        let meeting = harness.stopped_meeting(4.0);
        let mut edited = meeting.clone();
        edited.ended_at = None;
        edited.recorded_duration = None;
        edited.title = "Renamed while recording".into();
        harness.library().save_meeting(&edited).unwrap();

        assert!(
            harness
                .recording
                .finalize(meeting.clone(), false, Vec::new())
        );

        let saved = harness.library().meeting(meeting.id).unwrap().unwrap();
        assert_eq!(saved.title, "Renamed while recording");
        assert_eq!(saved.ended_at, meeting.ended_at);
        assert_eq!(saved.recorded_duration, Some(4.0));
    }

    #[test]
    fn the_notification_says_transcribing_only_when_true() {
        let harness = Harness::new(Settings {
            auto_transcribe: false,
            ..Settings::default()
        });
        let meeting = harness.stopped_meeting(125.0);
        assert!(harness.recording.finalize(meeting, true, Vec::new()));
        let (_, saved) = harness.stops().remove(0);
        let saved = saved.unwrap();
        assert!(!saved.will_transcribe && !saved.waiting_for_models);
        assert_eq!(saved.body(), "Weekly sync · 2 min");
        assert!(harness.library().pending_jobs().unwrap().is_empty());

        let harness = Harness::new(Settings {
            auto_transcribe: true,
            ..Settings::default()
        });
        let meeting = harness.stopped_meeting(125.0);
        assert!(harness.recording.finalize(meeting, true, Vec::new()));
        let (_, saved) = harness.stops().remove(0);
        let saved = saved.unwrap();
        assert!(!saved.will_transcribe && saved.waiting_for_models);
        assert_eq!(
            saved.body(),
            "Weekly sync · 2 min · processes after models download"
        );
        assert_eq!(harness.library().pending_jobs().unwrap().len(), 1);
    }

    #[test]
    fn the_notification_says_transcribing_when_it_will() {
        let saved = RecordingSaved {
            title: "Weekly sync".into(),
            duration_seconds: 59.0,
            will_transcribe: true,
            waiting_for_models: false,
        };
        assert_eq!(saved.body(), "Weekly sync · 1 min · transcribing…");
    }

    #[test]
    fn a_session_with_much_less_audio_says_so() {
        assert_eq!(
            short_capture_warning(120.0, 3600.0).as_deref(),
            Some("Recording saved, but only 2 min of audio was captured from a 60 min session.")
        );
        assert_eq!(
            short_capture_warning(4500.0, 7200.0).as_deref(),
            Some(
                "Recording saved, but only 1 hr 15 min of audio was captured from a 120 min session."
            )
        );
        assert_eq!(short_capture_warning(30.0, 80.0), None);
        assert_eq!(short_capture_warning(3000.0, 3600.0), None);
        assert_eq!(short_capture_warning(3599.0, 3600.0), None);
    }

    #[test]
    fn a_library_recovered_on_this_platform_follows_automatic_transcription() {
        let (_dir, library) = library();
        let meeting = crashed_recording(&library, 2.5, false);
        let settings = Settings {
            auto_transcribe: false,
            auto_summarize: true,
            ..Settings::default()
        };
        assert_eq!(
            recover_unfinished_recordings(&library, &settings),
            vec![meeting.id]
        );
        assert!(library.pending_jobs().unwrap().is_empty());
    }

    #[test]
    fn closes_a_mac_recording_from_its_crash_audio() {
        let (_dir, library) = library();
        let started = lokalbot_core::time::now_seconds() - chrono::Duration::seconds(600);
        let meeting = library
            .create_meeting("Crashed on a Mac", "Zoom", started)
            .unwrap();
        let folder = library.meeting_dir(&meeting);
        std::fs::write(folder.join("mic.m4a"), b"\0\0\0\x10ftypM4A \0\0\0\0").unwrap();
        let samples = vec![0.25f32; 16_000 * 3];
        std::fs::write(folder.join("mic.live.caf"), growing_caf(&samples)).unwrap();
        let settings = Settings::default();

        assert_eq!(
            recover_unfinished_recordings(&library, &settings),
            vec![meeting.id]
        );

        let closed = library.meeting(meeting.id).unwrap().unwrap();
        assert!(!closed.is_live());
        assert!(!closed.has_system_track);
        assert!((closed.recorded_duration.unwrap() - 3.0).abs() < 0.01);
        let audio = library.audio(&closed);
        assert_eq!(audio.mic, Some(folder.join("mic.live.caf")));
        let decoded = lokalbot_audio::read_mono_16k(audio.mic.as_deref().unwrap()).unwrap();
        assert_eq!(decoded.len(), samples.len());
        assert!((decoded[100] - 0.25).abs() < 0.001);
    }

    fn growing_caf(samples: &[f32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"caff");
        bytes.extend_from_slice(&1u16.to_be_bytes());
        bytes.extend_from_slice(&0u16.to_be_bytes());
        bytes.extend_from_slice(b"desc");
        bytes.extend_from_slice(&32i64.to_be_bytes());
        bytes.extend_from_slice(&16_000f64.to_be_bytes());
        bytes.extend_from_slice(b"lpcm");
        bytes.extend_from_slice(&3u32.to_be_bytes());
        bytes.extend_from_slice(&4u32.to_be_bytes());
        bytes.extend_from_slice(&1u32.to_be_bytes());
        bytes.extend_from_slice(&1u32.to_be_bytes());
        bytes.extend_from_slice(&32u32.to_be_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&(-1i64).to_be_bytes());
        bytes.extend_from_slice(&0u32.to_be_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn closes_a_recording_left_open_and_queues_it() {
        let (_dir, library) = library();
        let meeting = crashed_recording(&library, 2.5, true);
        let settings = Settings {
            auto_transcribe: true,
            auto_summarize: true,
            ..Settings::default()
        };

        assert_eq!(
            recover_unfinished_recordings(&library, &settings),
            vec![meeting.id]
        );

        let closed = library.meeting(meeting.id).unwrap().unwrap();
        assert!(!closed.is_live());
        let ended = closed.ended_at.unwrap();
        assert!(ended >= meeting.started_at + chrono::Duration::milliseconds(2_500));
        assert!(closed.has_system_track);
        assert_eq!(closed.recorded_duration, Some(2.5));
        let mic = library.meeting_dir(&meeting).join(lokalbot_audio::MIC_FILE);
        assert_eq!(lokalbot_audio::duration_seconds(&mic).unwrap(), 2.5);
        let jobs = library.pending_jobs().unwrap();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].meeting_id, meeting.id);
        assert!(jobs[0].transcribe && jobs[0].summarize);

        assert!(recover_unfinished_recordings(&library, &settings).is_empty());
        assert_eq!(library.pending_jobs().unwrap().len(), 1);
    }

    #[test]
    fn a_recording_without_audio_is_closed_but_not_queued() {
        let (_dir, library) = library();
        let started = lokalbot_core::time::now_seconds() - chrono::Duration::seconds(60);
        let meeting = library
            .create_meeting("Manual recording", "Recording", started)
            .unwrap();
        let settings = Settings {
            auto_transcribe: true,
            ..Settings::default()
        };

        assert_eq!(
            recover_unfinished_recordings(&library, &settings),
            vec![meeting.id]
        );

        let closed = library.meeting(meeting.id).unwrap().unwrap();
        assert_eq!(closed.ended_at, Some(meeting.started_at));
        assert!(!closed.has_system_track);
        assert!(library.pending_jobs().unwrap().is_empty());
    }

    #[test]
    fn finished_meetings_are_left_alone() {
        let (_dir, library) = library();
        let mut meeting = crashed_recording(&library, 1.0, false);
        let ended = meeting.started_at + chrono::Duration::seconds(30);
        meeting.ended_at = Some(ended);
        library.save_meeting(&meeting).unwrap();

        assert!(recover_unfinished_recordings(&library, &Settings::default()).is_empty());
        assert_eq!(
            library.meeting(meeting.id).unwrap().unwrap().ended_at,
            Some(ended)
        );
    }

    #[test]
    fn write_failure_repairs_unfinalized_wavs_when_writable() {
        let harness = Harness::new(Settings {
            auto_transcribe: true,
            auto_summarize: true,
            ..Settings::default()
        });
        let meeting = crashed_recording(harness.library(), 2.5, true);
        let saved = harness.recording.finish_stopped(
            meeting.clone(),
            Err(anyhow::anyhow!("no space left on device")),
            true,
        );
        assert!(saved);

        let closed = harness.library().meeting(meeting.id).unwrap().unwrap();
        assert!(!closed.is_live());
        assert!(closed.has_system_track);
        assert_eq!(closed.recorded_duration, Some(2.5));
        let mic = harness
            .library()
            .meeting_dir(&meeting)
            .join(lokalbot_audio::MIC_FILE);
        let system = harness
            .library()
            .meeting_dir(&meeting)
            .join(lokalbot_audio::SYSTEM_FILE);
        assert_eq!(lokalbot_audio::duration_seconds(&mic).unwrap(), 2.5);
        assert_eq!(lokalbot_audio::duration_seconds(&system).unwrap(), 2.5);
    }

    #[cfg(unix)]
    #[test]
    fn unrepairable_write_failure_keeps_meeting_live_for_startup_recovery() {
        use std::os::unix::fs::PermissionsExt as _;

        let harness = Harness::new(Settings {
            auto_transcribe: true,
            auto_summarize: true,
            ..Settings::default()
        });
        let meeting = crashed_recording(harness.library(), 2.5, true);
        let folder = harness.library().meeting_dir(&meeting);
        let mic = folder.join(lokalbot_audio::MIC_FILE);
        let system = folder.join(lokalbot_audio::SYSTEM_FILE);
        std::fs::set_permissions(&mic, std::fs::Permissions::from_mode(0o400)).unwrap();
        std::fs::set_permissions(&system, std::fs::Permissions::from_mode(0o400)).unwrap();

        let saved = harness.recording.finish_stopped(
            meeting.clone(),
            Err(anyhow::anyhow!("no space left on device")),
            true,
        );
        assert!(!saved);

        let still_live = harness.library().meeting(meeting.id).unwrap().unwrap();
        assert!(still_live.is_live());
        assert!(harness.library().pending_jobs().unwrap().is_empty());

        std::fs::set_permissions(&mic, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::set_permissions(&system, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(
            recover_unfinished_recordings(harness.library(), &harness.shared.settings()),
            vec![meeting.id]
        );
        let recovered = harness.library().meeting(meeting.id).unwrap().unwrap();
        assert!(!recovered.is_live());
        assert!(recovered.has_system_track);
        assert_eq!(recovered.recorded_duration, Some(2.5));
        assert_eq!(lokalbot_audio::duration_seconds(&mic).unwrap(), 2.5);
        assert_eq!(lokalbot_audio::duration_seconds(&system).unwrap(), 2.5);
        assert_eq!(harness.library().pending_jobs().unwrap().len(), 1);
    }
}
