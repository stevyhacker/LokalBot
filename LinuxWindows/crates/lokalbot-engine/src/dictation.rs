use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use chrono::Utc;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use parking_lot::Mutex;
use uuid::Uuid;

use lokalbot_ai::dictation::{
    ComposeProviders as _, DictationError, permissions_match, prepare_checked,
};
use lokalbot_ai::dictation_preview::{self as preview, InsertionVerdict};
use lokalbot_ai::dictation_screen_vocabulary;
use lokalbot_audio::MicCapture;
use lokalbot_core::Settings;
use lokalbot_core::dictation_history::{self, DictationHistory, Outcome};
use lokalbot_core::settings::{DictationIntent, DictationOutputMode};
use lokalbot_platform::autocomplete::focused;
use lokalbot_platform::focus::{self, DeliveryCheck, DeliveryTarget, FocusRead};
use lokalbot_platform::insert::paste_authorized;
use lokalbot_platform::{FrontApp, Frontmost, PasteOutcome};

use crate::dictation_context::{self as context, CapturedScreen, ContextTarget, LiveProviders};
use crate::models::Models;
use crate::{Command, DictationCommand, DictationUpdate, EngineEvent, Shared, secrets};

const PREPARATION_GRACE: Duration = Duration::from_millis(600);
const PRESS_WAIT: Duration = Duration::from_secs(2);
const PREVIEW_FIRST_WAIT: Duration = Duration::from_millis(1_200);
const PREVIEW_POLL: Duration = Duration::from_millis(450);
const PREVIEW_MIN_SECONDS: f64 = 1.25;
const SAMPLE_RATE: f64 = 16_000.0;
const READ_BACK_DEADLINE: Duration = Duration::from_millis(400);
const MEDIA_SETTLE: Duration = Duration::from_millis(250);
const MEDIA_CLEANUP_WAIT: Duration = Duration::from_millis(1500);

pub struct Dictation {
    shared: Arc<Shared>,
    models: Models,
    state: Arc<Mutex<State>>,
    media_cleanup: Mutex<Option<std::thread::JoinHandle<()>>>,
    recent: Arc<Recent>,
    session: Arc<AtomicU64>,
    active_cancel: Arc<Mutex<Arc<AtomicBool>>>,
    notice: Arc<Mutex<Option<String>>>,
    commands: Sender<Command>,
}

const WORTH_TRANSCRIBING_SECONDS: f64 = 1.0;
const STALLED_MICROPHONE_SECONDS: u64 = 12;

fn report_lost_microphone(
    capture: &MicCapture,
    elapsed: Duration,
    session: u64,
    commands: &Sender<Command>,
    reported: &mut bool,
) {
    let stalled =
        capture.silent_for().unwrap_or(elapsed) >= Duration::from_secs(STALLED_MICROPHONE_SECONDS);
    if !*reported && (capture.error().is_some() || stalled) {
        *reported = true;
        let _ = commands.send(Command::Dictation(DictationCommand::MicrophoneLost(
            session,
        )));
    }
}

#[derive(Default)]
pub(crate) enum State {
    #[default]
    Idle,
    Listening(Box<Listening>),
    Working,
    NeedsRetry(Box<Job>),
}

impl State {
    pub(crate) fn is_busy(&self) -> bool {
        !matches!(self, State::Idle)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToggleAction {
    Start,
    Finish,
    Cancel,
    Retry,
    Ignore,
}

fn toggle_action(state: &State, from_shortcut: bool) -> ToggleAction {
    match state {
        State::Idle => ToggleAction::Start,
        State::Listening(_) => ToggleAction::Finish,
        State::Working | State::NeedsRetry(_) if !from_shortcut => ToggleAction::Cancel,
        State::NeedsRetry(_) => ToggleAction::Retry,
        State::Working => ToggleAction::Ignore,
    }
}

pub(crate) struct Listening {
    capture: MicCapture,
    media: lokalbot_platform::media::PausedMedia,
    started: Instant,
    ticker_stop: Arc<AtomicBool>,
    press: Press,
    settings: Settings,
    rehearsal: bool,
}

#[derive(Default)]
struct LivePreview {
    text: Option<String>,
    sensitive: bool,
}

impl LivePreview {
    fn start(&mut self, pressed: &PressedFocus) {
        if let Some(Frontmost::App(front)) = &pressed.front {
            if StartedIn::of(front).password_manager {
                self.sensitive = true;
                return;
            }
            self.text = Some(String::new());
            self.check(&pressed.read);
        }
    }

    fn check(&mut self, read: &FocusRead) -> bool {
        if let FocusRead::Snapshot(field) = read {
            self.sensitive |= field.secure || StartedIn::of(&field.front).password_manager;
            if field.accessible && !self.sensitive {
                return self.text.is_some();
            }
        }
        self.text = None;
        false
    }
}

struct Press {
    preview: Arc<Mutex<LivePreview>>,
    focus: Receiver<PressedFocus>,
    screen: Option<Receiver<Option<CapturedScreen>>>,
    cancel_screen: Arc<AtomicBool>,
}

#[derive(Clone, Debug)]
struct PressedFocus {
    front: Option<Frontmost>,
    read: FocusRead,
}

impl PressedFocus {
    fn nothing_known() -> Self {
        Self {
            front: None,
            read: FocusRead::TimedOut,
        }
    }
}

impl Press {
    fn start(shared: &Arc<Shared>, settings: &Settings) -> Self {
        let wants_screen = settings.dictation_intent == DictationIntent::Compose
            && settings.dictation_use_screen_context;
        let (focus_tx, focus) = bounded(1);
        let preview = Arc::new(Mutex::new(LivePreview::default()));
        let (screen_tx, screen_rx) = bounded(1);
        let cancel_screen = Arc::new(AtomicBool::new(false));
        {
            let shared = shared.clone();
            let settings = settings.clone();
            let cancel = cancel_screen.clone();
            let preview = preview.clone();
            std::thread::spawn(move || {
                let pressed = PressedFocus {
                    front: focus::frontmost(focus::DELIVERY_DEADLINE),
                    read: focus::read_focus(focus::DELIVERY_DEADLINE),
                };
                preview.lock().start(&pressed);
                let target = context_target(&pressed);
                let _ = focus_tx.send(pressed);
                let captured = wants_screen.then_some(target).flatten().and_then(|target| {
                    context::capture_screen(&target, &settings, shared.library.paths(), &cancel)
                });
                let _ = screen_tx.send(captured);
            });
        }
        Self {
            preview,
            focus,
            screen: wants_screen.then_some(screen_rx),
            cancel_screen,
        }
    }

    fn cancel(&self) {
        self.cancel_screen.store(true, Ordering::Relaxed);
    }
}

fn context_target(pressed: &PressedFocus) -> Option<ContextTarget> {
    match &pressed.read {
        FocusRead::Snapshot(snapshot) => ContextTarget::of(snapshot),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Binding {
    Target(DeliveryTarget),
    Issue(DeliveryCheck),
    Unknown,
}

impl Binding {
    fn of(read: &FocusRead) -> Self {
        match read {
            FocusRead::Unknown => Self::Unknown,
            FocusRead::Nothing | FocusRead::TimedOut => Self::Issue(DeliveryCheck::FieldUnreadable),
            FocusRead::Snapshot(snapshot) => match DeliveryTarget::captured(snapshot) {
                Some(target) => Self::Target(target),
                None => Self::Issue(DeliveryCheck::SecureField),
            },
        }
    }

    fn check(&self, read: impl FnOnce() -> FocusRead) -> DeliveryCheck {
        match self {
            Self::Issue(issue) => *issue,
            Self::Target(target) => match read() {
                FocusRead::Snapshot(snapshot) => target.check(&snapshot),
                _ => DeliveryCheck::FieldUnreadable,
            },
            Self::Unknown => match read() {
                FocusRead::Unknown => DeliveryCheck::Deliverable,
                FocusRead::Snapshot(snapshot) if snapshot.secure => DeliveryCheck::SecureField,
                FocusRead::Snapshot(_) => DeliveryCheck::Deliverable,
                _ => DeliveryCheck::FieldUnreadable,
            },
        }
    }
}

fn outcome_after_failure(binding: &Binding) -> Option<Outcome> {
    (*binding != Binding::Issue(DeliveryCheck::SecureField)).then_some(Outcome::NotInserted)
}

#[derive(Debug, thiserror::Error)]
#[error("Clipboard unavailable for a protected field")]
struct SecureClipboardFailure;

fn outcome_for_delivery(binding: &Binding, delivered: &Result<Delivered>) -> Option<Outcome> {
    if *binding == Binding::Issue(DeliveryCheck::SecureField) {
        return None;
    }
    match delivered {
        Ok(Delivered::Cancelled | Delivered::Withheld(DeliveryCheck::SecureField)) => None,
        Ok(Delivered::Inserted) => Some(Outcome::Inserted),
        Ok(Delivered::Shown) => Some(Outcome::Shown),
        Ok(Delivered::Copied(_) | Delivered::Withheld(_)) => Some(Outcome::Copied),
        Err(err) if err.is::<SecureClipboardFailure>() => None,
        Err(_) => outcome_after_failure(binding),
    }
}

fn should_suppress_ui_text(
    binding: &Binding,
    delivered: &Delivered,
    password_manager: bool,
) -> bool {
    password_manager
        || *binding == Binding::Issue(DeliveryCheck::SecureField)
        || matches!(delivered, Delivered::Withheld(DeliveryCheck::SecureField))
}

fn idle_microphone_status(silent_for: Option<Duration>, elapsed: Duration) -> Option<&'static str> {
    const PATIENCE: Duration = Duration::from_secs(2);
    match silent_for {
        Some(silent) => (silent >= PATIENCE).then_some("No audio from the microphone"),
        None => (elapsed >= PATIENCE).then_some("Waiting for the microphone"),
    }
}

fn clipboard_message(check: DeliveryCheck) -> &'static str {
    match check {
        DeliveryCheck::Deliverable => "Copied to the clipboard",
        DeliveryCheck::FocusMoved => {
            "Dictation finished after focus moved, so the text was copied to the clipboard instead of being inserted into another app."
        }
        DeliveryCheck::SelectionChanged => {
            "The selected text changed while you were dictating, so the text was copied to the clipboard instead of replacing it."
        }
        DeliveryCheck::SecureField => {
            "Dictation does not type into password fields, so the text was copied to the clipboard."
        }
        DeliveryCheck::FieldUnreadable => {
            "LokalBot could not confirm which field to paste into, so the text was copied to the clipboard."
        }
    }
}

pub(crate) struct Job {
    samples: Vec<f32>,
    settings: Settings,
    pressed: PressedFocus,
    sensitive: bool,
    screen: Option<Receiver<Option<CapturedScreen>>>,
    cancel_screen: Arc<AtomicBool>,
    rehearsal: bool,
}

impl Dictation {
    pub fn new(shared: Arc<Shared>, models: Models, commands: Sender<Command>) -> Self {
        let shared_state = shared.dictation_state.clone();
        let recent = shared.recent_dictations.clone();
        {
            let recent = recent.clone();
            let shared = shared.clone();
            std::thread::spawn(move || recent.load(&shared));
        }
        Self {
            shared,
            models,
            state: shared_state,
            media_cleanup: Mutex::new(None),
            recent,
            session: Arc::new(AtomicU64::new(0)),
            active_cancel: Arc::new(Mutex::new(Arc::new(AtomicBool::new(false)))),
            notice: Arc::new(Mutex::new(None)),
            commands,
        }
    }

    fn next_cancel(&self) -> Arc<AtomicBool> {
        let mut slot = self.active_cancel.lock();
        slot.store(true, Ordering::SeqCst);
        let next = Arc::new(AtomicBool::new(false));
        *slot = next.clone();
        next
    }

    pub fn handle(&self, command: DictationCommand) {
        let (listening, retrying, idle) = {
            let state = self.state.lock();
            (
                matches!(*state, State::Listening(_)),
                matches!(*state, State::NeedsRetry(_)),
                matches!(*state, State::Idle),
            )
        };
        match command {
            DictationCommand::Start if !listening => self.start(false),
            DictationCommand::Stop if listening => self.finish(),
            DictationCommand::Toggle | DictationCommand::ToggleFromMenu => {
                let from_shortcut = command == DictationCommand::Toggle;
                let action = toggle_action(&self.state.lock(), from_shortcut);
                match action {
                    ToggleAction::Start => self.start(false),
                    ToggleAction::Finish => self.finish(),
                    ToggleAction::Cancel => self.cancel(),
                    ToggleAction::Retry => self.retry(),
                    ToggleAction::Ignore => {
                        log::info!("the dictation shortcut was ignored while working")
                    }
                }
            }
            DictationCommand::ToggleRehearsal => {
                if listening {
                    self.finish()
                } else if idle {
                    self.start(true)
                } else {
                    self.cancel()
                }
            }
            DictationCommand::Cancel => {
                if idle {
                    *self.notice.lock() = None;
                    self.shared
                        .emit(EngineEvent::Dictation(DictationUpdate::Cancelled));
                } else {
                    self.cancel()
                }
            }
            DictationCommand::RetryPreparation if retrying => self.retry(),
            DictationCommand::MicrophoneLost(session) if listening => self.microphone_lost(session),
            DictationCommand::CopyRecent(id) => {
                let (recent, shared) = (self.recent.clone(), self.shared.clone());
                std::thread::spawn(move || recent.copy(id, &shared));
            }
            DictationCommand::ClearRecent => self.recent.clear(&self.shared),
            DictationCommand::CopyNotice => {
                let text = self.notice.lock().clone();
                if let Some(text) = text
                    && lokalbot_platform::copy_to_clipboard(&text).is_ok()
                {
                    self.shared
                        .emit(EngineEvent::Dictation(DictationUpdate::DeliveryNotice {
                            copied: true,
                        }));
                }
            }
            DictationCommand::DismissNotice => {
                *self.notice.lock() = None;
                self.shared
                    .emit(EngineEvent::Dictation(DictationUpdate::Cancelled));
            }
            _ => {}
        }
    }

    fn start(&self, rehearsal: bool) {
        if !matches!(*self.state.lock(), State::Idle) {
            return;
        }
        if self.shared.recording_active.load(Ordering::Relaxed) {
            self.shared.error(lokalbot_i18n::tr(
                "Stop the current meeting recording before starting dictation.",
            ));
            return;
        }
        let session = self.session.fetch_add(1, Ordering::SeqCst) + 1;
        *self.notice.lock() = None;
        self.shared
            .emit(EngineEvent::Dictation(DictationUpdate::Starting));
        let settings = self.shared.settings();
        let press = Press::start(&self.shared, &settings);
        self.finish_media_cleanup();
        let media = lokalbot_platform::media::pause_playing();
        if !media.is_empty() {
            std::thread::sleep(MEDIA_SETTLE);
        }
        let device = Some(settings.dictation_microphone_id.clone()).filter(|d| !d.is_empty());
        let capture = match MicCapture::start(device.as_deref()) {
            Ok(capture) => capture,
            Err(err) => {
                press.cancel();
                self.resume_media(media);
                self.shared
                    .emit(EngineEvent::Dictation(DictationUpdate::Failed {
                        message: format!("The microphone could not start: {err:#}"),
                    }));
                return;
            }
        };
        self.shared.capture_active.store(true, Ordering::Relaxed);
        let requirements = self.models.dictation_requirements();
        {
            let shared = self.shared.clone();
            let models = self.models.clone();
            let requirements = requirements.clone();
            let model = settings.transcription_model.clone();
            std::thread::spawn(move || {
                let prepared = models
                    .ensure_installed(&requirements)
                    .and_then(|()| shared.speech.with(&shared, &model, |_| Ok(())));
                if let Err(err) = prepared {
                    log::warn!("the dictation model is not ready yet: {err:#}");
                    if !models.missing(&requirements).is_empty() {
                        shared.error(lokalbot_i18n::tr(
                            "Could not prepare the dictation model. It will retry when recording ends.",
                        ));
                    }
                }
            });
        }
        let ticker_stop = Arc::new(AtomicBool::new(false));
        let preview_text = press.preview.clone();
        *self.state.lock() = State::Listening(Box::new(Listening {
            capture,
            media,
            started: Instant::now(),
            ticker_stop: ticker_stop.clone(),
            press,
            settings,
            rehearsal,
        }));
        {
            let state = self.state.clone();
            let shared = self.shared.clone();
            let stop = ticker_stop.clone();
            let text = preview_text.clone();
            let models = self.models.clone();
            let commands = self.commands.clone();
            std::thread::spawn(move || {
                let mut announced = false;
                let mut lost = false;
                while !stop.load(Ordering::Relaxed) {
                    if let State::Listening(listening) = &*state.lock() {
                        report_lost_microphone(
                            &listening.capture,
                            listening.started.elapsed(),
                            session,
                            &commands,
                            &mut lost,
                        );
                        let live = listening.capture.has_audio();
                        if live && !announced {
                            announced = true;
                            if shared.settings().dictation_plays_start_sound {
                                lokalbot_audio::cue::play_start();
                            }
                        }
                        let update = match models.download_progress(&requirements) {
                            Some(progress) => DictationUpdate::Preparing { progress },
                            None => DictationUpdate::Listening {
                                level: listening.capture.level(),
                                elapsed_seconds: listening.started.elapsed().as_secs_f64(),
                                preview: text.lock().text.clone().unwrap_or_default(),
                                microphone_live: live,
                                capture_status: idle_microphone_status(
                                    listening.capture.silent_for(),
                                    listening.started.elapsed(),
                                )
                                .map_or_else(String::new, |status| {
                                    lokalbot_i18n::tr(status).to_string()
                                }),
                            },
                        };
                        shared.emit(EngineEvent::Dictation(update));
                    }
                    std::thread::sleep(Duration::from_millis(80));
                }
            });
        }
        {
            let state = self.state.clone();
            let shared = self.shared.clone();
            let sessions = self.session.clone();
            std::thread::spawn(move || {
                run_preview(
                    &state,
                    &shared,
                    &sessions,
                    session,
                    &ticker_stop,
                    &preview_text,
                );
            });
        }
    }

    fn cancel(&self) {
        self.session.fetch_add(1, Ordering::SeqCst);
        self.active_cancel.lock().store(true, Ordering::SeqCst);
        let previous = std::mem::replace(&mut *self.state.lock(), State::Idle);
        match previous {
            State::Listening(listening) => {
                let Listening {
                    capture,
                    media,
                    ticker_stop,
                    press,
                    ..
                } = *listening;
                ticker_stop.store(true, Ordering::Relaxed);
                press.cancel();
                drop(capture.stop());
                self.resume_media(media);
            }
            State::NeedsRetry(job) => job.cancel_screen.store(true, Ordering::Relaxed),
            State::Idle | State::Working => {}
        }
        self.shared.capture_active.store(
            self.shared.recording_active.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
        self.shared
            .emit(EngineEvent::Dictation(DictationUpdate::Cancelled));
    }

    fn microphone_lost(&self, session: u64) {
        if self.session.load(Ordering::SeqCst) != session {
            return;
        }
        let (captured, error) = match &*self.state.lock() {
            State::Listening(listening) => (
                listening.capture.seconds(),
                listening
                    .capture
                    .error()
                    .unwrap_or_else(|| "No audio arrived from the microphone.".to_string()),
            ),
            _ => return,
        };
        log::warn!("dictation microphone recovery failed: {error}");
        if captured >= WORTH_TRANSCRIBING_SECONDS {
            self.shared.error(format!(
                "The microphone stopped, so dictation ended early. {error}"
            ));
            self.finish();
        } else {
            self.cancel();
            self.shared
                .emit(EngineEvent::Dictation(DictationUpdate::Failed {
                    message: format!(
                        "Dictation stopped because the microphone could not recover: {error}"
                    ),
                }));
        }
    }

    fn finish(&self) {
        let previous = std::mem::replace(&mut *self.state.lock(), State::Working);
        let State::Listening(listening) = previous else {
            *self.state.lock() = State::Idle;
            return;
        };
        self.shared.dictation_working.store(true, Ordering::Relaxed);
        let Listening {
            capture,
            media,
            ticker_stop,
            press,
            settings,
            rehearsal,
            ..
        } = *listening;
        ticker_stop.store(true, Ordering::Relaxed);
        let samples = capture.stop();
        self.resume_media(media);
        self.shared.capture_active.store(
            self.shared.recording_active.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
        self.shared
            .emit(EngineEvent::Dictation(DictationUpdate::Transcribing));
        let session = self.session.fetch_add(1, Ordering::SeqCst) + 1;
        let cancel = self.next_cancel();
        let runner = self.runner();
        std::thread::spawn(move || {
            let pressed = press
                .focus
                .recv_timeout(PRESS_WAIT)
                .unwrap_or_else(|_| PressedFocus::nothing_known());
            if runner.shared.settings().dictation_retain_audio {
                keep_audio(&runner.shared, &samples);
            }
            let sensitive = press.preview.lock().sensitive;
            runner.run(
                Job {
                    samples,
                    settings,
                    pressed,
                    sensitive,
                    screen: press.screen,
                    cancel_screen: press.cancel_screen,
                    rehearsal,
                },
                session,
                cancel,
            );
        });
    }

    fn resume_media(&self, media: lokalbot_platform::media::PausedMedia) {
        if media.is_empty() {
            return;
        }
        self.finish_media_cleanup();
        *self.media_cleanup.lock() = Some(std::thread::spawn(move || {
            lokalbot_platform::media::resume(media);
        }));
    }

    fn finish_media_cleanup(&self) {
        let Some(cleanup) = self.media_cleanup.lock().take() else {
            return;
        };
        let deadline = Instant::now() + MEDIA_CLEANUP_WAIT;
        while !cleanup.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn retry(&self) {
        let previous = std::mem::replace(&mut *self.state.lock(), State::Working);
        let State::NeedsRetry(job) = previous else {
            *self.state.lock() = previous;
            return;
        };
        self.shared.dictation_working.store(true, Ordering::Relaxed);
        self.shared
            .emit(EngineEvent::Dictation(DictationUpdate::Transcribing));
        let session = self.session.fetch_add(1, Ordering::SeqCst) + 1;
        let cancel = self.next_cancel();
        let runner = self.runner();
        std::thread::spawn(move || runner.run(*job, session, cancel));
    }

    fn runner(&self) -> Runner {
        Runner {
            shared: self.shared.clone(),
            models: self.models.clone(),
            state: self.state.clone(),
            sessions: self.session.clone(),
            recent: self.recent.clone(),
            notice: self.notice.clone(),
        }
    }
}

fn keep_audio(shared: &Shared, samples: &[f32]) {
    if samples.is_empty() {
        return;
    }
    let folder = shared.library.paths().root().join("dictations");
    let path = folder.join(format!(
        "dictation-{}-{}.wav",
        Utc::now().timestamp(),
        Uuid::new_v4()
    ));
    let written = std::fs::create_dir_all(&folder)
        .and_then(|()| lokalbot_audio::write_wav_16k(&path, samples));
    if let Err(err) = written {
        log::warn!("the dictation audio was not kept: {err}");
    }
}

struct StillWorking(Arc<Shared>);

impl Drop for StillWorking {
    fn drop(&mut self) {
        self.0.dictation_working.store(false, Ordering::Relaxed);
    }
}

struct Runner {
    shared: Arc<Shared>,
    models: Models,
    state: Arc<Mutex<State>>,
    sessions: Arc<AtomicU64>,
    recent: Arc<Recent>,
    notice: Arc<Mutex<Option<String>>>,
}

impl Runner {
    fn is_current(&self, session: u64) -> bool {
        self.sessions.load(Ordering::SeqCst) == session
    }

    fn run(self, job: Job, session: u64, cancel: Arc<AtomicBool>) {
        let working = StillWorking(self.shared.clone());
        if let Err(err) = self.prepare_model(&job.settings, session) {
            if !self.is_current(session) {
                return;
            }
            log::warn!("the dictation model did not load: {err:#}");
            *self.state.lock() = State::NeedsRetry(Box::new(job));
            self.shared
                .emit(EngineEvent::Dictation(DictationUpdate::PreparationFailed {
                    message: lokalbot_i18n::tr(
                        "Check your connection and free disk space, then try again.",
                    )
                    .to_string(),
                }));
            return;
        }
        if !self.is_current(session) {
            return;
        }
        self.shared
            .emit(EngineEvent::Dictation(DictationUpdate::Transcribing));
        let result = process(&self.shared, &job, &self.recent, &cancel, &|| {
            self.is_current(session)
        });
        drop(working);
        self.finish_run(session, result);
    }

    fn finish_run(&self, session: u64, result: Result<(DictationUpdate, Option<ReadBack>)>) {
        if !self.is_current(session) {
            return;
        }
        let (update, read_back) = match result {
            Ok(done) => done,
            Err(err)
                if matches!(
                    err.downcast_ref::<DictationError>(),
                    Some(DictationError::Cancelled)
                ) || matches!(
                    err.downcast_ref::<lokalbot_speech::SpeechError>(),
                    Some(lokalbot_speech::SpeechError::Cancelled)
                ) =>
            {
                (DictationUpdate::Cancelled, None)
            }
            Err(err) => (
                DictationUpdate::Failed {
                    message: format!("{err:#}"),
                },
                None,
            ),
        };
        *self.state.lock() = State::Idle;
        self.shared.emit(EngineEvent::Dictation(update));
        if let Some(read_back) = read_back {
            read_back.run(self, session);
        }
    }

    fn install_model(&self, session: u64) -> Result<()> {
        let requirements = self.models.dictation_requirements();
        if self.models.missing(&requirements).is_empty() {
            return Ok(());
        }
        let installing = {
            let (models, requirements) = (self.models.clone(), requirements.clone());
            std::thread::spawn(move || models.ensure_installed(&requirements))
        };
        while !installing.is_finished() {
            if !self.is_current(session) {
                return Ok(());
            }
            let progress = self.models.download_progress(&requirements);
            self.shared
                .emit(EngineEvent::Dictation(DictationUpdate::Preparing {
                    progress: progress.flatten(),
                }));
            std::thread::sleep(Duration::from_millis(150));
        }
        installing
            .join()
            .map_err(|_| anyhow::anyhow!("the model download stopped"))?
    }

    fn prepare_model(&self, settings: &Settings, session: u64) -> Result<()> {
        self.install_model(session)?;
        if !self.is_current(session) {
            return Ok(());
        }
        let done = Arc::new(AtomicBool::new(false));
        if !self.shared.speech.is_loaded(&settings.transcription_model) {
            let (shared, sessions, done) =
                (self.shared.clone(), self.sessions.clone(), done.clone());
            std::thread::spawn(move || {
                std::thread::sleep(PREPARATION_GRACE);
                if !done.load(Ordering::SeqCst) && sessions.load(Ordering::SeqCst) == session {
                    shared.emit(EngineEvent::Dictation(DictationUpdate::Preparing {
                        progress: None,
                    }));
                }
            });
        }
        let loaded = self
            .shared
            .speech
            .with(&self.shared, &settings.transcription_model, |_| Ok(()));
        done.store(true, Ordering::SeqCst);
        loaded
    }
}

fn run_preview(
    state: &Mutex<State>,
    shared: &Shared,
    sessions: &AtomicU64,
    session: u64,
    stop: &AtomicBool,
    preview_state: &Mutex<LivePreview>,
) {
    if lokalbot_speech::models::is_remote(&shared.settings().transcription_model) {
        return;
    }
    let stopped = || stop.load(Ordering::Relaxed) || sessions.load(Ordering::SeqCst) != session;
    let wait = |duration: Duration| {
        let until = Instant::now() + duration;
        while Instant::now() < until {
            if stopped() {
                return false;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        !stopped()
    };
    if !wait(PREVIEW_FIRST_WAIT) {
        return;
    }
    let mut previewed = 0.0_f64;
    loop {
        let settings = shared.settings();
        if lokalbot_speech::models::is_remote(&settings.transcription_model) {
            if let Some(text) = &mut preview_state.lock().text {
                text.clear();
            }
            return;
        }
        if !settings.dictation_show_overlay || !settings.dictation_live_preview {
            if let Some(text) = &mut preview_state.lock().text {
                text.clear();
            }
            if !wait(PREVIEW_POLL) {
                return;
            }
            continue;
        }
        if preview_state.lock().text.is_none() {
            return;
        }
        let focus = focus::read_focus(focus::DELIVERY_DEADLINE);
        if !preview_state.lock().check(&focus) || stopped() {
            return;
        }
        let window = {
            let guard = state.lock();
            let State::Listening(listening) = &*guard else {
                return;
            };
            let duration = listening.capture.seconds();
            if duration < PREVIEW_MIN_SECONDS
                || duration - previewed < preview::minimum_advance(duration)
            {
                None
            } else {
                preview::window_range(previewed, duration).map(|range| {
                    let index = |seconds: f64| (seconds * SAMPLE_RATE) as usize;
                    let samples = listening
                        .capture
                        .samples_between(index(range.start), index(range.end));
                    (duration, range, samples)
                })
            }
        };
        let Some((duration, range, samples)) = window else {
            if !wait(PREVIEW_POLL) {
                return;
            }
            continue;
        };
        let language =
            Some(settings.transcription_language.clone()).filter(|l| l != "auto" && !l.is_empty());
        let prompt = shared.speech.dictation_prompt(shared, &settings);
        let heard = shared
            .speech
            .with(shared, &settings.transcription_model, |t| {
                t.transcribe_dictation_with_prompt_cancellable(
                    &samples,
                    language.as_deref(),
                    Some(&prompt),
                    stop,
                )
            });
        if stopped() {
            return;
        }
        let focus = focus::read_focus(focus::DELIVERY_DEADLINE);
        if !preview_state.lock().check(&focus) || stopped() {
            return;
        }
        match heard {
            Ok(heard) => {
                previewed = range.end;
                let heard = heard.trim();
                if !heard.is_empty() {
                    let mut state = preview_state.lock();
                    let Some(text) = &mut state.text else { return };
                    *text = if range.start == 0.0 {
                        heard.to_string()
                    } else {
                        preview::stitch(text, heard)
                    };
                }
            }
            Err(err)
                if matches!(
                    err.downcast_ref::<lokalbot_speech::SpeechError>(),
                    Some(
                        lokalbot_speech::SpeechError::NoSpeech
                            | lokalbot_speech::SpeechError::TooShort
                    )
                ) =>
            {
                previewed = range.end;
            }
            Err(err) => log::debug!("dictation live preview skipped: {err:#}"),
        }
        if !wait(Duration::from_secs_f64(preview::interval_after(duration))) {
            return;
        }
    }
}

const ASR_SCREEN_WAIT: Duration = Duration::from_millis(150);

fn process(
    shared: &Arc<Shared>,
    job: &Job,
    recent: &Recent,
    cancel: &AtomicBool,
    is_current: &dyn Fn() -> bool,
) -> Result<(DictationUpdate, Option<ReadBack>)> {
    let settings = &job.settings;
    let started_in = match &job.pressed.front {
        Some(Frontmost::App(front)) => StartedIn::of(front),
        _ => StartedIn::default(),
    };
    let binding = if job.sensitive {
        Binding::Issue(DeliveryCheck::SecureField)
    } else {
        Binding::of(&job.pressed.read)
    };
    let sensitive_target =
        binding == Binding::Issue(DeliveryCheck::SecureField) || started_in.password_manager;
    let compose = settings.dictation_intent == DictationIntent::Compose;
    let target = context_target(&job.pressed);
    let language =
        Some(settings.transcription_language.clone()).filter(|l| l != "auto" && !l.is_empty());
    let base_prompt = shared.speech.dictation_prompt(shared, settings);
    let mut prompt = base_prompt.clone();
    let context_current = || !compose || permissions_match(settings, &shared.settings());
    let mut preloaded_screen: Option<Option<CapturedScreen>> = None;
    if compose
        && settings.dictation_use_screen_context
        && !sensitive_target
        && !lokalbot_speech::models::is_remote(&settings.transcription_model)
        && let Some(rx) = job.screen.as_ref()
    {
        match rx.recv_timeout(ASR_SCREEN_WAIT) {
            Ok(captured) => {
                if let Some(screen) = captured.as_ref().filter(|s| s.context.draft_excluded) {
                    let current = shared.settings();
                    if permissions_match(settings, &current)
                        && target
                            .as_ref()
                            .is_some_and(|t| screen.is_current(t, &current))
                        && context_current()
                        && is_current()
                    {
                        let terms = dictation_screen_vocabulary::asr_terms(&screen.context);
                        prompt =
                            dictation_screen_vocabulary::merge_into_asr_prompt(&prompt, &terms);
                    }
                }
                preloaded_screen = Some(captured);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => preloaded_screen = Some(None),
        }
    }
    let mut asr_name = String::new();
    let mut transcribe = |model: &str| {
        shared.speech.with(shared, model, |t| {
            asr_name = t.display_name().to_string();
            t.transcribe_dictation_with_prompt_outcome_cancellable(
                &job.samples,
                language.as_deref(),
                Some(&prompt),
                cancel,
            )
        })
    };
    let transcription = match transcribe(&settings.transcription_model) {
        Ok(outcome) => outcome,
        Err(server_err)
            if lokalbot_speech::models::is_remote(&settings.transcription_model)
                && !cancel.load(Ordering::Relaxed)
                && is_current() =>
        {
            let paths = shared.library.paths();
            let fallback = lokalbot_speech::models::transcription_models()
                .iter()
                .find(|model| {
                    language
                        .as_deref()
                        .is_none_or(|lang| model.supports_language(lang))
                        && lokalbot_speech::models::is_installed(paths, model)
                });
            let Some(model) = fallback else {
                return Err(server_err);
            };
            log::warn!(
                "remote dictation failed, using installed model {}",
                model.id
            );
            transcribe(model.id).map_err(|_| server_err)?
        }
        Err(err) => return Err(err),
    };
    let seeded = prompt != base_prompt && transcription.used_prompt;
    let spoken = transcription.text;
    if !is_current() {
        return Err(DictationError::Cancelled.into());
    }
    if spoken.trim().is_empty() {
        return Err(anyhow!("No speech detected."));
    }
    if !compose {
        job.cancel_screen.store(true, Ordering::Relaxed);
    }
    let recover = || -> Result<()> {
        if !is_current() {
            return Err(DictationError::Cancelled.into());
        }
        if sensitive_target {
            return Ok(());
        }
        if seeded {
            let clean = shared
                .speech
                .with(shared, &settings.transcription_model, |t| {
                    t.transcribe_dictation_with_prompt_cancellable(
                        &job.samples,
                        language.as_deref(),
                        Some(&base_prompt),
                        cancel,
                    )
                })?;
            if !is_current() {
                return Err(DictationError::Cancelled.into());
            }
            if clean.trim().is_empty() {
                return Ok(());
            }
            shared.emit(EngineEvent::Dictation(DictationUpdate::Spoken {
                text: clean.clone(),
            }));
            recent.keep(shared, &clean, Outcome::NotInserted, &started_in);
        } else {
            recent.keep(shared, &spoken, Outcome::NotInserted, &started_in);
        }
        Ok(())
    };
    if seeded && !context_current() {
        recover()?;
        return Err(DictationError::ContextChanged.into());
    }
    if compose {
        if !sensitive_target && !seeded {
            shared.emit(EngineEvent::Dictation(DictationUpdate::Spoken {
                text: spoken.clone(),
            }));
        }
        shared.emit(EngineEvent::Dictation(DictationUpdate::Composing));
    }
    let mut providers = LiveProviders::new(
        shared,
        target,
        job.screen.clone(),
        preloaded_screen,
        job.cancel_screen.clone(),
        seeded,
        is_current,
    );
    let prepared = prepare_checked(&spoken, settings, &mut providers).and_then(|checked| {
        let current = shared.settings();
        if compose
            && (!permissions_match(settings, &current)
                || !providers.memory_is_current(&checked.facts, &current))
        {
            return Err(DictationError::ContextChanged.into());
        }
        Ok(checked.prepared)
    });
    let prepared = match prepared {
        Ok(prepared) => prepared,
        Err(err)
            if matches!(
                err.downcast_ref::<DictationError>(),
                Some(DictationError::Cancelled)
            ) =>
        {
            return Err(err);
        }
        Err(err) => {
            recover()?;
            return Err(anyhow!(
                "{}: {err:#}",
                lokalbot_i18n::tr("Could not compose dictation")
            ));
        }
    };
    let requires_screen =
        prepared.used_screen_context || (prepared.was_writing_request && providers.has_screen());
    let source_valid = std::cell::Cell::new(true);
    let source_current = || {
        if requires_screen && source_valid.get() {
            source_valid.set(providers.screen_current(&shared.settings()));
        }
        source_valid.get()
    };
    let text = prepared.text;
    if !is_current() {
        return Err(DictationError::Cancelled.into());
    }
    let mode = if job.rehearsal {
        DictationOutputMode::ShowInApp
    } else {
        settings.dictation_output_mode
    };
    let access = DeliveryAccess {
        session: is_current,
        context: &context_current,
        source: &source_current,
    };
    let delivered = deliver(&text, mode, &binding, access);
    if matches!(&delivered, Ok(Delivered::Cancelled)) {
        recover()?;
        return Err(DictationError::ContextChanged.into());
    }
    let retain = access.can_publish();
    if !retain && matches!(delivered, Ok(Delivered::Shown)) {
        recover()?;
        return Err(DictationError::ContextChanged.into());
    }
    if retain && let Some(outcome) = outcome_for_delivery(&binding, &delivered) {
        recent.keep(shared, &text, outcome, &started_in);
    }
    let delivered = delivered?;
    let inserted = delivered == Delivered::Inserted;
    let read_back = if inserted && retain {
        let screen = requires_screen.then(|| Arc::new(settings.clone()));
        keep_for_learning(shared, &spoken, &job.pressed, screen.clone());
        ReadBack::of(&binding, &job.pressed, &text, shared, screen)
    } else {
        None
    };
    let suppress_text =
        !retain || should_suppress_ui_text(&binding, &delivered, started_in.password_manager);
    let notice = match delivered {
        Delivered::Inserted | Delivered::Shown | Delivered::Cancelled => None,
        Delivered::Copied(notice) => Some(notice),
        Delivered::Withheld(check) => Some(lokalbot_i18n::tr(clipboard_message(check)).to_string()),
    };
    let context = prepared.context_use.filter(|_| retain).map(|used| {
        used.summary(
            |key| lokalbot_i18n::tr(key).to_string(),
            |key, value| lokalbot_i18n::format(key, &[("0", value.to_string())]),
        )
    });
    let engine = match prepared.composition_model {
        Some(model) => format!("{asr_name} → {model}"),
        None => asr_name,
    };
    Ok((
        DictationUpdate::Finished {
            inserted,
            text: if suppress_text { String::new() } else { text },
            notice,
            spoken: if suppress_text {
                String::new()
            } else {
                spoken.trim().to_string()
            },
            engine,
            context,
        },
        read_back,
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Delivered {
    Inserted,
    Shown,
    Copied(String),
    Withheld(DeliveryCheck),
    Cancelled,
}

#[derive(Clone, Copy)]
struct DeliveryAccess<'a> {
    session: &'a dyn Fn() -> bool,
    context: &'a dyn Fn() -> bool,
    source: &'a dyn Fn() -> bool,
}

impl DeliveryAccess<'_> {
    fn current(self) -> bool {
        (self.session)() && (self.context)()
    }

    fn can_publish(self) -> bool {
        if !self.current() || !(self.source)() {
            return false;
        }
        self.current()
    }
}

fn deliver(
    text: &str,
    mode: DictationOutputMode,
    binding: &Binding,
    access: DeliveryAccess<'_>,
) -> Result<Delivered> {
    deliver_with(
        text,
        mode,
        binding,
        access,
        &|| focus::read_focus(focus::DELIVERY_DEADLINE),
        &|text, still_valid| paste_authorized(text, still_valid, &|| access.can_publish()),
        &lokalbot_platform::copy_to_clipboard,
    )
}

type PasteFn<'a> = &'a dyn Fn(&str, &mut dyn FnMut() -> bool) -> Result<PasteOutcome>;

fn deliver_with(
    text: &str,
    mode: DictationOutputMode,
    binding: &Binding,
    access: DeliveryAccess<'_>,
    read: &dyn Fn() -> FocusRead,
    paste: PasteFn<'_>,
    copy: &dyn Fn(&str) -> Result<()>,
) -> Result<Delivered> {
    if !access.current() {
        return Ok(Delivered::Cancelled);
    }
    let copied = lokalbot_i18n::tr("Copied to the clipboard").to_string();
    match mode {
        DictationOutputMode::ShowInApp => Ok(Delivered::Shown),
        DictationOutputMode::Clipboard => {
            if !access.can_publish() {
                return Ok(Delivered::Cancelled);
            }
            copy(text)?;
            Ok(Delivered::Copied(copied))
        }
        DictationOutputMode::Paste => {
            let withhold = |check| {
                if !access.can_publish() {
                    if check == DeliveryCheck::SecureField {
                        return Err(SecureClipboardFailure.into());
                    }
                    return Ok(Delivered::Cancelled);
                }
                copy(text).map_err(|err| {
                    if check == DeliveryCheck::SecureField {
                        err.context(SecureClipboardFailure)
                    } else {
                        err
                    }
                })?;
                Ok(Delivered::Withheld(check))
            };
            let check = binding.check(read);
            if !access.current() {
                if check == DeliveryCheck::SecureField {
                    return Err(SecureClipboardFailure.into());
                }
                return Ok(Delivered::Cancelled);
            }
            if check != DeliveryCheck::Deliverable {
                return withhold(check);
            }
            let mut queued = DeliveryCheck::Deliverable;
            let outcome = paste(text, &mut || {
                if !access.current() {
                    return false;
                }
                queued = binding.check(read);
                queued == DeliveryCheck::Deliverable && access.current()
            });
            let committed = matches!(
                outcome,
                Ok(PasteOutcome::Pasted | PasteOutcome::LeftOnClipboard)
            );
            if !(access.session)()
                || (!committed && !(access.context)())
                || (matches!(outcome, Ok(PasteOutcome::Skipped))
                    && queued == DeliveryCheck::Deliverable)
            {
                if queued == DeliveryCheck::SecureField {
                    return Err(SecureClipboardFailure.into());
                }
                return Ok(Delivered::Cancelled);
            }
            if queued == DeliveryCheck::SecureField {
                return withhold(queued);
            }
            match outcome {
                Ok(PasteOutcome::Pasted) => Ok(Delivered::Inserted),
                Ok(PasteOutcome::LeftOnClipboard) => Ok(Delivered::Copied(copied)),
                Ok(PasteOutcome::Skipped) => withhold(queued),
                Err(err) => {
                    if !access.can_publish() {
                        return Ok(Delivered::Cancelled);
                    }
                    copy(text)?;
                    Ok(Delivered::Copied(format!("{copied} ({err})")))
                }
            }
        }
    }
}

fn permits_deferred_read(front: &FrontApp, screen: Option<&Settings>, current: &Settings) -> bool {
    !context::is_excluded(front, current)
        && screen.is_none_or(|frozen| {
            current.dictation_use_screen_context && permissions_match(frozen, current)
        })
}

struct ReadBack {
    text: String,
    pid: u32,
    identity: String,
    front: FrontApp,
    screen: Option<Arc<Settings>>,
}

impl ReadBack {
    fn of(
        binding: &Binding,
        pressed: &PressedFocus,
        text: &str,
        shared: &Shared,
        screen: Option<Arc<Settings>>,
    ) -> Option<Self> {
        let Binding::Target(target) = binding else {
            return None;
        };
        let FocusRead::Snapshot(snapshot) = &pressed.read else {
            return None;
        };
        if !permits_deferred_read(&snapshot.front, screen.as_deref(), &shared.settings()) {
            return None;
        }
        Some(Self {
            front: snapshot.front.clone(),
            screen,
            text: text.to_string(),
            pid: target.pid?,
            identity: target.identity.clone().filter(|key| !key.is_empty())?,
        })
    }

    fn run(self, runner: &Runner, session: u64) {
        let mut waited = 0;
        for delay in preview::READ_DELAYS_MS {
            std::thread::sleep(Duration::from_millis(delay - waited));
            waited = delay;
            if !runner.is_current(session) {
                return;
            }
            let (pid, identity) = (self.pid, self.identity.clone());
            let shared = runner.shared.clone();
            let screen = self.screen.clone();
            let front = self.front.clone();
            let sessions = runner.sessions.clone();
            let before = focus::with_deadline(READ_BACK_DEADLINE, move || {
                if sessions.load(Ordering::SeqCst) != session
                    || !permits_deferred_read(&front, screen.as_deref(), &shared.settings())
                {
                    return None;
                }
                focused::text_before_caret(pid, &identity)
            })
            .flatten();
            match preview::insertion_verdict(before.as_deref(), &self.text) {
                InsertionVerdict::Landed | InsertionVerdict::Unknown => return,
                InsertionVerdict::Missing => {}
            }
        }
        let current = runner.shared.settings();
        if runner.is_current(session)
            && permits_deferred_read(&self.front, self.screen.as_deref(), &current)
        {
            log::info!("dictation paste was not found in the target field");
            *runner.notice.lock() = Some(self.text);
            runner
                .shared
                .emit(EngineEvent::Dictation(DictationUpdate::DeliveryNotice {
                    copied: false,
                }));
        }
    }
}

fn keep_for_learning(
    shared: &Arc<Shared>,
    spoken: &str,
    pressed: &PressedFocus,
    screen: Option<Arc<Settings>>,
) {
    let settings = shared.settings();
    if !settings.learns_from_dictation() {
        return;
    }
    let Some(Frontmost::App(front)) = pressed.front.clone() else {
        return;
    };
    if front.is_self() {
        return;
    }
    let shared = shared.clone();
    let spoken = spoken.to_string();
    let read = pressed.read.clone();
    std::thread::spawn(move || {
        let settings = shared.settings();
        if !settings.learns_from_dictation()
            || !permits_deferred_read(&front, screen.as_deref(), &settings)
        {
            return;
        }
        let Some((target, surface)) =
            crate::dictation_context::ContextTarget::of_learning(&read, front)
        else {
            return;
        };
        let settings = shared.settings();
        if !settings.learns_from_dictation()
            || !permits_deferred_read(&target.front, screen.as_deref(), &settings)
            || !context::learning_permits(&target, &surface, &settings)
        {
            return;
        }
        if let Err(err) = shared
            .library
            .dictation_log()
            .append(&spoken, &target.front.app_name)
        {
            log::warn!("dictation for learning not kept: {err:#}");
        }
    });
}

#[derive(Clone, Debug, Default)]
struct StartedIn {
    app_name: Option<String>,
    password_manager: bool,
}

impl StartedIn {
    fn of(front: &FrontApp) -> Self {
        if front.is_self() {
            return Self::default();
        }
        Self {
            password_manager: lokalbot_platform::privacy::is_password_manager(
                &front.app_name,
                &front.app_id,
            ),
            app_name: Some(front.app_name.clone()).filter(|name| !name.trim().is_empty()),
        }
    }
}

#[derive(Default)]
struct RecentState {
    history: DictationHistory,
    disk_loaded: bool,
    disk_dirty: bool,
}

pub(crate) struct Recent {
    path: PathBuf,
    state: Mutex<RecentState>,
    files: Mutex<()>,
    publish: Mutex<()>,
}

impl Recent {
    pub(crate) fn new(root: &std::path::Path) -> Self {
        Self {
            path: dictation_history::path(root),
            state: Mutex::new(RecentState::default()),
            files: Mutex::new(()),
            publish: Mutex::new(()),
        }
    }

    fn publish(&self, shared: &Shared) {
        let _publish = self.publish.lock();
        let snapshot = self.state.lock().history.entries().to_vec();
        shared.emit(EngineEvent::RecentDictations(snapshot));
    }

    fn load(&self, shared: &Shared) {
        let _files = self.files.lock();
        if self.state.lock().disk_loaded {
            return;
        }
        if !self.path.exists() {
            self.state.lock().disk_loaded = true;
            return;
        }
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                self.state.lock().disk_loaded = true;
                return;
            }
            Err(err) => {
                log::warn!("recent dictations not read: {err:#}");
                return;
            }
        };
        let key = match secrets::recent_dictations_key(false) {
            Ok(key) => key,
            Err(err) => {
                log::warn!("recent dictations not read: {err:#}");
                return;
            }
        };
        let Some(saved) = dictation_history::open(&key, &bytes) else {
            log::warn!("recent dictations could not be decrypted");
            return;
        };
        let now = Utc::now();
        let (snapshot, rewrite) = {
            let mut state = self.state.lock();
            if state.disk_loaded {
                return;
            }
            let mut entries = saved.clone();
            for entry in state.history.entries() {
                if !entries.iter().any(|existing| existing.id == entry.id) {
                    entries.push(entry.clone());
                }
            }
            state.history = DictationHistory::new(entries, now);
            state.disk_loaded = true;
            let snapshot = state.history.entries().to_vec();
            let rewrite = snapshot.as_slice() != saved.as_slice();
            state.disk_dirty = rewrite;
            (snapshot, rewrite)
        };
        if rewrite {
            match dictation_history::save(&self.path, &key, &snapshot) {
                Ok(()) => {
                    let mut state = self.state.lock();
                    if state.history.entries() == snapshot.as_slice() {
                        state.disk_dirty = false;
                    }
                }
                Err(err) => {
                    log::warn!("could not drop expired recent dictations: {err:#}");
                }
            }
        }
        drop(_files);
        self.publish(shared);
    }

    fn keep(&self, shared: &Shared, text: &str, outcome: Outcome, started_in: &StartedIn) {
        if started_in.password_manager {
            return;
        }
        {
            let mut state = self.state.lock();
            if !state
                .history
                .record(text, outcome, started_in.app_name.clone(), Utc::now())
            {
                return;
            }
            state.disk_dirty = true;
        }
        self.publish(shared);
        self.write();
    }

    fn copy(&self, id: Option<Uuid>, shared: &Shared) {
        let Some(text) = self
            .state
            .lock()
            .history
            .find(id)
            .map(|entry| entry.text.clone())
        else {
            return;
        };
        match lokalbot_platform::copy_to_clipboard(&text) {
            Ok(()) => shared.message(lokalbot_i18n::tr("Copied.")),
            Err(err) => shared.error(format!("{err:#}")),
        }
    }

    fn clear(self: &Arc<Self>, shared: &Shared) {
        {
            let mut state = self.state.lock();
            state.history.clear();
            state.disk_loaded = true;
            state.disk_dirty = true;
        }
        self.publish(shared);
        let recent = self.clone();
        std::thread::spawn(move || recent.write());
    }

    fn write(&self) {
        self.write_with(|| secrets::recent_dictations_key(true));
    }

    fn write_with(&self, key_source: impl FnOnce() -> Result<[u8; dictation_history::KEY_BYTES]>) {
        let _files = self.files.lock();
        let entries = self.state.lock().history.entries().to_vec();
        let result = if entries.is_empty() {
            dictation_history::delete(&self.path)
        } else {
            key_source().and_then(|key| dictation_history::save(&self.path, &key, &entries))
        };
        match result {
            Ok(()) => {
                let mut state = self.state.lock();
                if state.history.entries() == entries.as_slice() {
                    state.disk_dirty = false;
                }
            }
            Err(err) => {
                self.state.lock().disk_dirty = true;
                log::warn!("recent dictations kept in memory only: {err:#}");
            }
        }
    }

    pub(crate) fn prune(
        &self,
        shared: &Shared,
        now: chrono::DateTime<Utc>,
    ) -> Result<Option<Vec<dictation_history::Entry>>> {
        self.prune_and_publish(shared, now, || secrets::recent_dictations_key(false), || {})
    }

    fn prune_and_publish(
        &self,
        shared: &Shared,
        now: chrono::DateTime<Utc>,
        key_source: impl FnOnce() -> Result<[u8; dictation_history::KEY_BYTES]>,
        before_publish: impl FnOnce(),
    ) -> Result<Option<Vec<dictation_history::Entry>>> {
        let (result, mem_changed) = self.prune_inner(now, key_source);
        if mem_changed || matches!(result, Ok(Some(_))) {
            before_publish();
            self.publish(shared);
        }
        result
    }

    #[cfg(test)]
    pub(crate) fn prune_with(
        &self,
        now: chrono::DateTime<Utc>,
        key_source: impl FnOnce() -> Result<[u8; dictation_history::KEY_BYTES]>,
    ) -> Result<Option<Vec<dictation_history::Entry>>> {
        self.prune_inner(now, key_source).0
    }

    fn prune_inner(
        &self,
        now: chrono::DateTime<Utc>,
        key_source: impl FnOnce() -> Result<[u8; dictation_history::KEY_BYTES]>,
    ) -> (Result<Option<Vec<dictation_history::Entry>>>, bool) {
        let _files = self.files.lock();
        let mut key_source = Some(key_source);
        let mut cached_key: Option<[u8; dictation_history::KEY_BYTES]> = None;
        let mut get_key = || -> Result<[u8; dictation_history::KEY_BYTES]> {
            if let Some(key) = cached_key {
                return Ok(key);
            }
            let source = key_source
                .take()
                .ok_or_else(|| anyhow!("recent dictations key unavailable"))?;
            let key = source()?;
            cached_key = Some(key);
            Ok(key)
        };

        let disk_loaded = self.state.lock().disk_loaded;
        let loaded_from_disk = if !disk_loaded && self.path.exists() {
            let bytes = match std::fs::read(&self.path) {
                Ok(bytes) => bytes,
                Err(err) => return (Err(err.into()), false),
            };
            let key = match get_key() {
                Ok(key) => key,
                Err(err) => return (Err(err), false),
            };
            let Some(saved) = dictation_history::open(&key, &bytes) else {
                return (Err(anyhow!("could not decrypt recent dictations")), false);
            };
            Some(saved)
        } else {
            None
        };

        let (to_write, changed, mem_changed) = {
            let mut state = self.state.lock();
            if let Some(saved) = loaded_from_disk {
                if state.disk_loaded {
                    let before = state.history.entries();
                    let pruned = DictationHistory::new(before.to_vec(), now);
                    let mem_changed = pruned.entries() != before;
                    if mem_changed {
                        state.history = pruned;
                    }
                    state.disk_dirty = true;
                    (
                        Some(state.history.entries().to_vec()),
                        mem_changed,
                        mem_changed,
                    )
                } else {
                    let mut combined = saved.clone();
                    for entry in state.history.entries() {
                        if !combined.iter().any(|existing| existing.id == entry.id) {
                            combined.push(entry.clone());
                        }
                    }
                    let pruned = DictationHistory::new(combined, now);
                    let disk_changed = pruned.entries() != saved.as_slice();
                    let mem_changed = pruned.entries() != state.history.entries();
                    state.history = pruned;
                    state.disk_loaded = true;
                    state.disk_dirty = disk_changed;
                    let entries = state.history.entries().to_vec();
                    (
                        disk_changed.then_some(entries),
                        disk_changed || mem_changed,
                        mem_changed,
                    )
                }
            } else {
                state.disk_loaded = true;
                let before = state.history.entries();
                let pruned = DictationHistory::new(before.to_vec(), now);
                let mem_changed = pruned.entries() != before;
                if mem_changed {
                    state.history = pruned;
                }
                let should_write = mem_changed || state.disk_dirty;
                if should_write {
                    state.disk_dirty = true;
                }
                let entries = state.history.entries().to_vec();
                (should_write.then_some(entries), should_write, mem_changed)
            }
        };

        if let Some(entries) = to_write {
            let commit = if entries.is_empty() {
                dictation_history::delete(&self.path)
            } else {
                get_key().and_then(|key| dictation_history::save(&self.path, &key, &entries))
            };
            if let Err(err) = commit {
                return (Err(err), mem_changed);
            }
            let mut state = self.state.lock();
            if state.history.entries() == entries.as_slice() {
                state.disk_dirty = false;
            }
        }

        let result = if changed {
            Ok(Some(self.state.lock().history.entries().to_vec()))
        } else {
            Ok(None)
        };
        (result, mem_changed)
    }

    #[cfg(test)]
    pub(crate) fn keep_with(
        &self,
        shared: &Shared,
        text: &str,
        outcome: Outcome,
        now: chrono::DateTime<Utc>,
        key_source: impl FnOnce() -> Result<[u8; dictation_history::KEY_BYTES]>,
    ) {
        {
            let mut state = self.state.lock();
            if !state.history.record(text, outcome, None, now) {
                return;
            }
            state.disk_dirty = true;
        }
        self.publish(shared);
        self.write_with(key_source);
    }

    #[cfg(test)]
    pub(crate) fn entries(&self) -> Vec<dictation_history::Entry> {
        self.state.lock().history.entries().to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lokalbot_platform::focus::FocusSnapshot;
    use std::cell::{Cell, RefCell};

    fn coordinator() -> (
        tempfile::TempDir,
        Dictation,
        Arc<Shared>,
        Arc<Mutex<Vec<EngineEvent>>>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let log = events.clone();
        let shared = Shared::for_tests(library, Settings::default(), move |event| {
            log.lock().push(event)
        });
        let models = Models::new(shared.clone());
        let (commands, _) = crossbeam_channel::unbounded();
        let dictation = Dictation::new(shared.clone(), models, commands);
        (dir, dictation, shared, events)
    }

    fn waiting_for_the_model(dictation: &Dictation) -> Job {
        for id in dictation.models.dictation_requirements() {
            dictation.models.pretend_downloading(&id);
        }
        Job {
            samples: Vec::new(),
            settings: Settings::default(),
            pressed: PressedFocus::nothing_known(),
            sensitive: false,
            screen: None,
            cancel_screen: Arc::new(AtomicBool::new(false)),
            rehearsal: false,
        }
    }

    #[test]
    fn a_run_cancelled_while_its_model_loads_stops_counting_as_working() {
        let (_dir, dictation, shared, _events) = coordinator();
        let job = waiting_for_the_model(&dictation);
        shared.dictation_working.store(true, Ordering::Relaxed);
        let session = dictation.session.load(Ordering::SeqCst);
        dictation.session.fetch_add(1, Ordering::SeqCst);

        dictation
            .runner()
            .run(job, session, Arc::new(AtomicBool::new(false)));

        assert!(!shared.dictation_working.load(Ordering::Relaxed));
    }

    #[test]
    fn a_retry_counts_as_working_until_it_is_cancelled() {
        let (_dir, dictation, shared, _events) = coordinator();
        let job = waiting_for_the_model(&dictation);
        *shared.dictation_state.lock() = State::NeedsRetry(Box::new(job));

        dictation.retry();
        assert!(shared.dictation_working.load(Ordering::Relaxed));

        dictation.cancel();
        let cancelled = Instant::now();
        while shared.dictation_working.load(Ordering::Relaxed) {
            assert!(cancelled.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn finishing_with_nothing_listening_does_not_count_as_working() {
        let (_dir, dictation, shared, _events) = coordinator();
        dictation.finish();
        assert!(!shared.dictation_working.load(Ordering::Relaxed));
        assert!(!shared.dictation_state.lock().is_busy());
    }

    fn listen(dictation: &Dictation, seconds: f64, error: Option<&str>) -> u64 {
        let session = dictation.session.fetch_add(1, Ordering::SeqCst) + 1;
        let (_, focus) = bounded(1);
        *dictation.state.lock() = State::Listening(Box::new(Listening {
            capture: MicCapture::ended(
                vec![0.1; (seconds * SAMPLE_RATE) as usize],
                error.map(str::to_string),
            ),
            media: Default::default(),
            started: Instant::now(),
            ticker_stop: Arc::new(AtomicBool::new(false)),
            press: Press {
                preview: Arc::default(),
                focus,
                screen: None,
                cancel_screen: Arc::new(AtomicBool::new(false)),
            },
            settings: Settings::default(),
            rehearsal: false,
        }));
        session
    }

    #[test]
    fn a_lost_microphone_ends_the_dictation_and_keeps_what_was_said() {
        let (_dir, dictation, shared, events) = coordinator();
        for id in dictation.models.dictation_requirements() {
            dictation.models.pretend_downloading(&id);
        }
        let session = listen(&dictation, 2.0, Some("device unplugged"));

        dictation.handle(DictationCommand::MicrophoneLost(session));

        assert!(matches!(*shared.dictation_state.lock(), State::Working));
        {
            let events = events.lock();
            assert!(events.iter().any(|event| matches!(
                event,
                EngineEvent::Message { text, is_error: true }
                    if text == "The microphone stopped, so dictation ended early. device unplugged"
            )));
            assert!(events.iter().any(|event| matches!(
                event,
                EngineEvent::Dictation(DictationUpdate::Transcribing)
            )));
        }
        dictation.cancel();
        let cancelled = Instant::now();
        while shared.dictation_working.load(Ordering::Relaxed) {
            assert!(cancelled.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_microphone_lost_before_anything_was_said_cancels_the_dictation() {
        let (_dir, dictation, shared, events) = coordinator();
        let session = listen(&dictation, 0.4, Some("device unplugged"));

        dictation.handle(DictationCommand::MicrophoneLost(session));

        assert!(!shared.dictation_state.lock().is_busy());
        assert!(events.lock().iter().any(|event| matches!(
            event,
            EngineEvent::Dictation(DictationUpdate::Failed { message })
                if message == "Dictation stopped because the microphone could not recover: device unplugged"
        )));
    }

    #[test]
    fn a_lost_microphone_reported_for_an_earlier_dictation_changes_nothing() {
        let (_dir, dictation, shared, events) = coordinator();
        let session = listen(&dictation, 2.0, None);

        dictation.handle(DictationCommand::MicrophoneLost(session - 1));

        assert!(matches!(
            *shared.dictation_state.lock(),
            State::Listening(_)
        ));
        assert!(events.lock().is_empty());
        dictation.cancel();
    }

    #[test]
    fn a_lost_microphone_is_reported_to_the_engine_once() {
        let (commands, received) = crossbeam_channel::unbounded();
        let mut reported = false;
        let working = MicCapture::ended(Vec::new(), None);
        report_lost_microphone(
            &working,
            Duration::from_secs(1),
            3,
            &commands,
            &mut reported,
        );
        assert!(received.try_recv().is_err());

        let lost = MicCapture::ended(Vec::new(), Some("device unplugged".into()));
        report_lost_microphone(&lost, Duration::from_secs(1), 3, &commands, &mut reported);
        report_lost_microphone(&lost, Duration::from_secs(1), 3, &commands, &mut reported);
        assert!(matches!(
            received.try_recv(),
            Ok(Command::Dictation(DictationCommand::MicrophoneLost(3)))
        ));
        assert!(received.try_recv().is_err());

        let mut stalled_reported = false;
        report_lost_microphone(
            &working,
            Duration::from_secs(STALLED_MICROPHONE_SECONDS),
            4,
            &commands,
            &mut stalled_reported,
        );
        assert!(matches!(
            received.try_recv(),
            Ok(Command::Dictation(DictationCommand::MicrophoneLost(4)))
        ));
    }

    #[test]
    fn the_cancel_row_cancels_while_the_text_is_being_prepared() {
        let (_dir, dictation, shared, events) = coordinator();
        *shared.dictation_state.lock() = State::Working;
        dictation.handle(DictationCommand::ToggleFromMenu);
        assert!(!shared.dictation_state.lock().is_busy());
        assert!(
            events
                .lock()
                .iter()
                .any(|e| matches!(e, EngineEvent::Dictation(DictationUpdate::Cancelled)))
        );
    }

    #[test]
    fn the_shortcut_never_cancels_finished_speech() {
        let (_dir, dictation, shared, events) = coordinator();
        *shared.dictation_state.lock() = State::Working;
        dictation.handle(DictationCommand::Toggle);
        assert!(matches!(*shared.dictation_state.lock(), State::Working));
        assert!(events.lock().is_empty());
    }

    #[test]
    fn toggle_follows_the_macs_table() {
        for (state, shortcut, menu) in [
            (State::Idle, ToggleAction::Start, ToggleAction::Start),
            (State::Working, ToggleAction::Ignore, ToggleAction::Cancel),
        ] {
            assert_eq!(toggle_action(&state, true), shortcut);
            assert_eq!(toggle_action(&state, false), menu);
        }
    }

    #[test]
    fn dictation_does_not_start_during_a_meeting_recording() {
        let (_dir, dictation, shared, events) = coordinator();
        shared.recording_active.store(true, Ordering::Relaxed);
        for command in [
            DictationCommand::Start,
            DictationCommand::Toggle,
            DictationCommand::ToggleFromMenu,
            DictationCommand::ToggleRehearsal,
        ] {
            dictation.handle(command);
            assert!(!shared.dictation_state.lock().is_busy());
        }
        let events = events.lock();
        let refused = |event: &&EngineEvent| {
            matches!(event, EngineEvent::Message { text, is_error: true }
                if text == "Stop the current meeting recording before starting dictation.")
        };
        assert_eq!(events.iter().filter(refused).count(), 4);
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, EngineEvent::Dictation(DictationUpdate::Starting))),
            "{events:?}"
        );
    }

    fn snapshot(identity: Option<&str>) -> FocusSnapshot {
        FocusSnapshot {
            front: FrontApp {
                pid: Some(7),
                app_name: "Editor".into(),
                app_id: "editor".into(),
                window: Some(1),
                title: String::new(),
            },
            field_pid: Some(7),
            identity: identity.map(str::to_string),
            accessible: true,
            ..FocusSnapshot::default()
        }
    }

    struct Fakes {
        reads: RefCell<Vec<FocusRead>>,
        pasted: RefCell<Vec<String>>,
        copied: RefCell<Vec<String>>,
        paste_result: PasteOutcome,
        current: Cell<bool>,
        cancel_during_paste: Cell<bool>,
    }

    impl Fakes {
        fn new(reads: Vec<FocusRead>) -> Self {
            Self {
                reads: RefCell::new(reads),
                pasted: RefCell::new(Vec::new()),
                copied: RefCell::new(Vec::new()),
                paste_result: PasteOutcome::Pasted,
                current: Cell::new(true),
                cancel_during_paste: Cell::new(false),
            }
        }

        fn deliver(&self, mode: DictationOutputMode, binding: &Binding) -> Result<Delivered> {
            let is_current = || self.current.get();
            let read = || {
                let mut reads = self.reads.borrow_mut();
                if reads.is_empty() {
                    FocusRead::TimedOut
                } else {
                    reads.remove(0)
                }
            };
            let paste =
                |text: &str, still_valid: &mut dyn FnMut() -> bool| -> Result<PasteOutcome> {
                    if !still_valid() {
                        return Ok(PasteOutcome::Skipped);
                    }
                    if self.cancel_during_paste.get() {
                        self.current.set(false);
                    }
                    self.pasted.borrow_mut().push(text.to_string());
                    Ok(self.paste_result)
                };
            let copy = |text: &str| -> Result<()> {
                self.copied.borrow_mut().push(text.to_string());
                Ok(())
            };
            let access = DeliveryAccess {
                session: &is_current,
                context: &|| true,
                source: &|| true,
            };
            deliver_with("text", mode, binding, access, &read, &paste, &copy)
        }
    }

    fn at_field(identity: &str) -> Binding {
        Binding::of(&FocusRead::Snapshot(snapshot(Some(identity))))
    }

    fn still(identity: Option<&str>) -> FocusRead {
        FocusRead::Snapshot(snapshot(identity))
    }

    #[test]
    fn revocation_during_the_queued_focus_read_blocks_paste_and_copy() {
        let allowed = Cell::new(true);
        let queued = Cell::new(false);
        let result = deliver_with(
            "private",
            DictationOutputMode::Paste,
            &at_field("a"),
            DeliveryAccess {
                session: &|| true,
                context: &|| allowed.get(),
                source: &|| true,
            },
            &|| {
                if queued.replace(true) {
                    allowed.set(false);
                }
                still(Some("a"))
            },
            &|_, valid| {
                assert!(!valid());
                Ok(PasteOutcome::Skipped)
            },
            &|_| panic!("revoked text copied"),
        );
        assert!(!allowed.get());
        assert_eq!(result.unwrap(), Delivered::Cancelled);
    }

    #[test]
    fn a_changed_source_blocks_both_direct_copy_and_paste_error_fallback() {
        for mode in [DictationOutputMode::Clipboard, DictationOutputMode::Paste] {
            let result = deliver_with(
                "private",
                mode,
                &at_field("a"),
                DeliveryAccess {
                    session: &|| true,
                    context: &|| true,
                    source: &|| false,
                },
                &|| still(Some("a")),
                &|_, _| Err(anyhow!("paste unavailable")),
                &|_| panic!("stale text copied"),
            );
            assert_eq!(result.unwrap(), Delivered::Cancelled);
        }
    }

    #[test]
    fn deferred_reads_require_the_frozen_grant_and_current_exclusions() {
        let front = snapshot(Some("a")).front;
        let frozen = Settings {
            dictation_intent: DictationIntent::Compose,
            dictation_use_screen_context: true,
            ..Settings::default()
        };
        let mut current = frozen.clone();
        assert!(permits_deferred_read(&front, Some(&frozen), &current));
        current.dictation_use_screen_context = false;
        assert!(!permits_deferred_read(&front, Some(&frozen), &current));
        assert!(permits_deferred_read(&front, None, &current));
        current = frozen.clone();
        current.excluded_screen_domains = "example.com".into();
        assert!(!permits_deferred_read(&front, Some(&frozen), &current));
        current.excluded_apps = "Editor".into();
        assert!(!permits_deferred_read(&front, None, &current));
    }

    #[test]
    fn revocation_after_the_paste_does_not_invite_a_retry() {
        let allowed = Cell::new(true);
        let result = deliver_with(
            "private",
            DictationOutputMode::Paste,
            &at_field("a"),
            DeliveryAccess {
                session: &|| true,
                context: &|| allowed.get(),
                source: &|| true,
            },
            &|| still(Some("a")),
            &|_, valid| {
                assert!(valid());
                allowed.set(false);
                Ok(PasteOutcome::Pasted)
            },
            &|_| panic!("duplicate delivery"),
        );
        assert_eq!(result.unwrap(), Delivered::Inserted);
    }

    #[test]
    fn the_same_field_gets_the_paste() {
        let fakes = Fakes::new(vec![still(Some("a")), still(Some("a"))]);
        assert_eq!(
            fakes
                .deliver(DictationOutputMode::Paste, &at_field("a"))
                .unwrap(),
            Delivered::Inserted
        );
        assert_eq!(*fakes.pasted.borrow(), ["text"]);
        assert!(fakes.copied.borrow().is_empty());
    }

    #[test]
    fn moved_focus_copies_instead() {
        let fakes = Fakes::new(vec![still(Some("b"))]);
        assert_eq!(
            fakes
                .deliver(DictationOutputMode::Paste, &at_field("a"))
                .unwrap(),
            Delivered::Withheld(DeliveryCheck::FocusMoved)
        );
        assert!(fakes.pasted.borrow().is_empty());
        assert_eq!(*fakes.copied.borrow(), ["text"]);
    }

    #[test]
    fn live_preview_requires_readable_focus_and_stays_blank_after_a_sensitive_transition() {
        let mut preview = LivePreview::default();
        let mut pressed = PressedFocus::nothing_known();
        preview.start(&pressed);
        assert!(preview.text.is_none());
        let mut field = snapshot(Some("a"));
        pressed.front = Some(Frontmost::App(field.front.clone()));
        pressed.read = FocusRead::Snapshot(field.clone());
        preview.start(&pressed);
        assert!(preview.check(&pressed.read));
        preview.text = Some("previous words".into());
        field.secure = true;
        assert!(!preview.check(&FocusRead::Snapshot(field.clone())));
        assert!(preview.text.is_none());
        assert!(!preview.check(&pressed.read));
        assert!(preview.sensitive);

        for password_manager in [false, true] {
            let mut preview = LivePreview::default();
            if password_manager {
                field.secure = false;
                field.front.app_id = "keepassxc".into();
                field.front.app_name = "KeePassXC".into();
            }
            pressed.front = Some(Frontmost::App(field.front.clone()));
            pressed.read = FocusRead::Snapshot(field.clone());
            preview.start(&pressed);
            assert!(preview.text.is_none());
            assert!(preview.sensitive);
        }
    }

    #[test]
    fn a_failed_copy_after_a_secure_focus_change_never_enters_history() {
        let binding = at_field("a");
        for queued in [false, true] {
            let first = Cell::new(queued);
            let result = deliver_with(
                "sensitive",
                DictationOutputMode::Paste,
                &binding,
                DeliveryAccess {
                    session: &|| true,
                    context: &|| true,
                    source: &|| true,
                },
                &|| {
                    let mut field = snapshot(Some("a"));
                    field.secure = !first.replace(false);
                    FocusRead::Snapshot(field)
                },
                &|_, valid| {
                    assert!(!valid());
                    Ok(PasteOutcome::Skipped)
                },
                &|_| Err(anyhow!("clipboard failed")),
            );
            assert!(result.is_err());
            assert_eq!(outcome_for_delivery(&binding, &result), None);
        }
    }

    #[test]
    fn a_failed_dictation_meant_for_a_password_field_is_not_kept() {
        let mut secure = snapshot(None);
        secure.secure = true;
        let binding = Binding::of(&FocusRead::Snapshot(secure));
        assert_eq!(outcome_after_failure(&binding), None);
        assert_eq!(
            outcome_after_failure(&Binding::of(&still(None))),
            Some(Outcome::NotInserted)
        );
        assert_eq!(
            outcome_after_failure(&Binding::Unknown),
            Some(Outcome::NotInserted)
        );
        assert_eq!(
            outcome_after_failure(&Binding::Issue(DeliveryCheck::FieldUnreadable)),
            Some(Outcome::NotInserted)
        );
        assert!(should_suppress_ui_text(
            &binding,
            &Delivered::Copied("notice".into()),
            false
        ));
        assert!(should_suppress_ui_text(
            &Binding::of(&still(None)),
            &Delivered::Withheld(DeliveryCheck::SecureField),
            false
        ));
        assert!(should_suppress_ui_text(
            &Binding::of(&still(None)),
            &Delivered::Inserted,
            true
        ));
        assert!(!should_suppress_ui_text(
            &Binding::of(&still(None)),
            &Delivered::Inserted,
            false
        ));
        assert_eq!(
            outcome_for_delivery(&binding, &Ok(Delivered::Copied("copied".into()))),
            None
        );
        assert_eq!(outcome_for_delivery(&binding, &Ok(Delivered::Shown)), None);
        assert_eq!(
            outcome_for_delivery(
                &binding,
                &Ok(Delivered::Withheld(DeliveryCheck::SecureField))
            ),
            None
        );
        assert_eq!(
            outcome_for_delivery(&binding, &Err(anyhow!("clipboard failed"))),
            None
        );
        assert_eq!(
            outcome_for_delivery(
                &Binding::of(&still(None)),
                &Ok(Delivered::Copied("copied".into()))
            ),
            Some(Outcome::Copied)
        );
        assert_eq!(
            outcome_for_delivery(&Binding::of(&still(None)), &Ok(Delivered::Shown)),
            Some(Outcome::Shown)
        );
        assert_eq!(
            outcome_for_delivery(
                &Binding::of(&still(None)),
                &Ok(Delivered::Withheld(DeliveryCheck::SecureField))
            ),
            None
        );
    }

    #[test]
    fn a_password_field_is_never_pasted_into() {
        let mut secure = snapshot(None);
        secure.secure = true;
        let binding = Binding::of(&FocusRead::Snapshot(secure.clone()));
        assert_eq!(binding, Binding::Issue(DeliveryCheck::SecureField));
        let fakes = Fakes::new(Vec::new());
        assert_eq!(
            fakes.deliver(DictationOutputMode::Paste, &binding).unwrap(),
            Delivered::Withheld(DeliveryCheck::SecureField)
        );
        assert!(fakes.pasted.borrow().is_empty());
        let fakes = Fakes::new(vec![FocusRead::Snapshot(secure)]);
        let app_only = Binding::of(&still(None));
        assert_eq!(
            fakes
                .deliver(DictationOutputMode::Paste, &app_only)
                .unwrap(),
            Delivered::Withheld(DeliveryCheck::SecureField)
        );
        assert!(fakes.pasted.borrow().is_empty());
    }

    #[test]
    fn an_unreadable_field_copies() {
        for pressed in [FocusRead::TimedOut, FocusRead::Nothing] {
            let binding = Binding::of(&pressed);
            let fakes = Fakes::new(Vec::new());
            assert_eq!(
                fakes.deliver(DictationOutputMode::Paste, &binding).unwrap(),
                Delivered::Withheld(DeliveryCheck::FieldUnreadable)
            );
        }
        let fakes = Fakes::new(vec![FocusRead::TimedOut]);
        assert_eq!(
            fakes
                .deliver(DictationOutputMode::Paste, &at_field("a"))
                .unwrap(),
            Delivered::Withheld(DeliveryCheck::FieldUnreadable)
        );
    }

    #[test]
    fn a_desktop_that_says_nothing_still_pastes() {
        let binding = Binding::of(&FocusRead::Unknown);
        assert_eq!(binding, Binding::Unknown);
        let fakes = Fakes::new(vec![FocusRead::Unknown, FocusRead::Unknown]);
        assert_eq!(
            fakes.deliver(DictationOutputMode::Paste, &binding).unwrap(),
            Delivered::Inserted
        );
        let mut secure = snapshot(None);
        secure.secure = true;
        let fakes = Fakes::new(vec![FocusRead::Snapshot(secure)]);
        assert_eq!(
            fakes.deliver(DictationOutputMode::Paste, &binding).unwrap(),
            Delivered::Withheld(DeliveryCheck::SecureField)
        );
    }

    #[test]
    fn the_queue_checks_the_field_again() {
        let fakes = Fakes::new(vec![still(Some("a")), still(Some("b"))]);
        assert_eq!(
            fakes
                .deliver(DictationOutputMode::Paste, &at_field("a"))
                .unwrap(),
            Delivered::Withheld(DeliveryCheck::FocusMoved)
        );
        assert!(fakes.pasted.borrow().is_empty());
        assert_eq!(*fakes.copied.borrow(), ["text"]);
    }

    #[test]
    fn a_cancelled_dictation_touches_nothing() {
        let fakes = Fakes::new(vec![still(Some("a"))]);
        fakes.current.set(false);
        assert_eq!(
            fakes
                .deliver(DictationOutputMode::Paste, &at_field("a"))
                .unwrap(),
            Delivered::Cancelled
        );
        assert!(fakes.pasted.borrow().is_empty() && fakes.copied.borrow().is_empty());
        assert_eq!(
            fakes
                .deliver(DictationOutputMode::Clipboard, &at_field("a"))
                .unwrap(),
            Delivered::Cancelled
        );
        assert!(fakes.copied.borrow().is_empty());

        let fakes = Fakes::new(vec![still(Some("a")), still(Some("a"))]);
        fakes.cancel_during_paste.set(true);
        assert_eq!(
            fakes
                .deliver(DictationOutputMode::Paste, &at_field("a"))
                .unwrap(),
            Delivered::Cancelled
        );
        assert!(fakes.copied.borrow().is_empty());
    }

    #[test]
    fn other_output_modes_never_read_the_field() {
        let fakes = Fakes::new(vec![still(Some("b"))]);
        assert_eq!(
            fakes
                .deliver(DictationOutputMode::ShowInApp, &at_field("a"))
                .unwrap(),
            Delivered::Shown
        );
        assert!(fakes.copied.borrow().is_empty());
        assert_eq!(fakes.reads.borrow().len(), 1);
        assert!(matches!(
            fakes
                .deliver(DictationOutputMode::Clipboard, &at_field("a"))
                .unwrap(),
            Delivered::Copied(_)
        ));
        assert_eq!(*fakes.copied.borrow(), ["text"]);
        assert_eq!(fakes.reads.borrow().len(), 1);
    }

    #[test]
    fn a_paste_without_keystrokes_stays_on_the_clipboard() {
        let mut fakes = Fakes::new(vec![still(Some("a")), still(Some("a"))]);
        fakes.paste_result = PasteOutcome::LeftOnClipboard;
        assert!(matches!(
            fakes
                .deliver(DictationOutputMode::Paste, &at_field("a"))
                .unwrap(),
            Delivered::Copied(_)
        ));
    }

    #[test]
    fn a_silent_microphone_is_named_after_two_seconds() {
        let at = Duration::from_secs;
        assert_eq!(idle_microphone_status(None, at(1)), None);
        assert_eq!(
            idle_microphone_status(None, at(2)),
            Some("Waiting for the microphone")
        );
        assert_eq!(idle_microphone_status(Some(at(1)), at(30)), None);
        assert_eq!(
            idle_microphone_status(Some(at(2)), at(30)),
            Some("No audio from the microphone")
        );
    }

    #[test]
    fn started_in_never_names_lokalbot_and_flags_password_managers() {
        let mut front = snapshot(None).front;
        assert_eq!(StartedIn::of(&front).app_name.as_deref(), Some("Editor"));
        front.app_id = lokalbot_platform::privacy::SELF_APP_ID.into();
        assert_eq!(StartedIn::of(&front).app_name, None);
        front.app_id = "keepassxc".into();
        front.app_name = "KeePassXC".into();
        assert!(StartedIn::of(&front).password_manager);
    }

    #[test]
    fn live_preview_returns_immediately_for_remote_transcription() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let settings = Settings {
            transcription_model: lokalbot_core::remote_transcription::MODEL_ID.into(),
            dictation_live_preview: true,
            dictation_show_overlay: true,
            ..Default::default()
        };
        let shared = Shared::for_tests(library, settings, |_| {});
        let state = Mutex::new(State::Idle);
        let sessions = AtomicU64::new(1);
        let stop = AtomicBool::new(false);
        let preview = Mutex::new(LivePreview {
            text: Some(String::new()),
            sensitive: false,
        });
        let started = Instant::now();
        run_preview(&state, &shared, &sessions, 1, &stop, &preview);
        assert!(started.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn remote_cancellation_while_session_is_current_resets_state_to_idle_and_emits_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let shared = Shared::for_tests(library, Settings::default(), move |event| {
            sink.lock().push(event);
        });
        let models = Models::new(shared.clone());
        let state = Arc::new(Mutex::new(State::Working));
        let sessions = Arc::new(AtomicU64::new(7));
        let runner = Runner {
            shared,
            models,
            state: state.clone(),
            sessions: sessions.clone(),
            recent: Arc::new(Recent {
                path: dir.path().join("recent.bin"),
                state: Mutex::new(RecentState::default()),
                files: Mutex::new(()),
                publish: Mutex::new(()),
            }),
            notice: Arc::new(Mutex::new(None)),
        };

        runner.finish_run(6, Err(lokalbot_speech::SpeechError::Cancelled.into()));
        assert!(matches!(*state.lock(), State::Working));
        assert!(events.lock().is_empty());

        runner.finish_run(7, Err(lokalbot_speech::SpeechError::Cancelled.into()));
        assert!(matches!(*state.lock(), State::Idle));
        assert!(
            events
                .lock()
                .iter()
                .any(|e| matches!(e, EngineEvent::Dictation(DictationUpdate::Cancelled)))
        );
    }

    #[test]
    fn recent_prune_retries_disk_commit_after_failed_save_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let key = [4u8; dictation_history::KEY_BYTES];
        let t0 = Utc::now();
        let old = dictation_history::Entry {
            id: Uuid::new_v4(),
            text: "old".into(),
            date: t0 - chrono::Duration::days(2),
            outcome: Outcome::Copied,
            app_name: None,
        };
        let fresh = dictation_history::Entry {
            id: Uuid::new_v4(),
            text: "fresh".into(),
            date: t0,
            outcome: Outcome::Inserted,
            app_name: None,
        };
        let path = dictation_history::path(dir.path());
        let backup = dir.path().join("recent-backup.enc");
        dictation_history::save(&path, &key, &[old, fresh]).unwrap();

        let recent = Recent::new(dir.path());
        assert_eq!(recent.prune_with(t0, || Ok(key)).unwrap().unwrap().len(), 2);
        assert!(recent.state.lock().disk_loaded);
        assert!(!recent.state.lock().disk_dirty);
        assert_eq!(recent.entries().len(), 2);

        let t1 = t0 + chrono::Duration::days(dictation_history::MAXIMUM_AGE_DAYS - 1);
        std::fs::rename(&path, &backup).unwrap();
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("blocker"), b"busy").unwrap();

        assert!(recent.prune_with(t1, || Ok(key)).is_err());
        assert_eq!(recent.entries().len(), 1);
        assert_eq!(recent.entries()[0].text, "fresh");
        assert!(recent.state.lock().disk_dirty);

        std::fs::remove_dir_all(&path).unwrap();
        std::fs::rename(&backup, &path).unwrap();
        let stale_on_disk = dictation_history::open(&key, &std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(stale_on_disk.len(), 2);

        let retried = recent.prune_with(t1, || Ok(key)).unwrap().unwrap();
        assert_eq!(retried.len(), 1);
        assert_eq!(retried[0].text, "fresh");
        assert!(!recent.state.lock().disk_dirty);

        let committed = dictation_history::open(&key, &std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(committed.len(), 1);
        assert_eq!(committed[0].text, "fresh");

        assert!(
            recent
                .prune_with(t1, || Err(anyhow!("keyring should not be queried")))
                .unwrap()
                .is_none()
        );

        let t2 = t0 + chrono::Duration::days(dictation_history::MAXIMUM_AGE_DAYS + 1);
        std::fs::rename(&path, &backup).unwrap();
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("blocker"), b"busy").unwrap();

        assert!(
            recent
                .prune_with(t2, || Err(anyhow!("keyring should not be queried")))
                .is_err()
        );
        assert!(recent.entries().is_empty());
        assert!(recent.state.lock().disk_dirty);

        std::fs::remove_dir_all(&path).unwrap();
        std::fs::rename(&backup, &path).unwrap();
        assert!(path.exists());

        let emptied = recent
            .prune_with(t2, || Err(anyhow!("keyring should not be queried")))
            .unwrap()
            .unwrap();
        assert!(emptied.is_empty());
        assert!(!path.exists());
        assert!(!recent.state.lock().disk_dirty);
    }

    #[test]
    fn recent_prune_retries_disk_commit_after_failed_write_with_locked_keyring() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let shared = Shared::for_tests(library, Settings::default(), |_| {});
        let key = [5u8; dictation_history::KEY_BYTES];
        let now = Utc::now();
        let path = dictation_history::path(dir.path());

        let recent = Recent::new(dir.path());
        recent.keep_with(&shared, "fresh", Outcome::Inserted, now, || {
            Err(anyhow!("keyring locked"))
        });
        assert!(!path.exists());
        assert!(recent.state.lock().disk_dirty);
        assert_eq!(recent.entries().len(), 1);

        assert!(
            recent
                .prune_with(now, || Err(anyhow!("keyring locked")))
                .is_err()
        );
        assert!(recent.state.lock().disk_dirty);

        let committed = recent.prune_with(now, || Ok(key)).unwrap().unwrap();
        assert_eq!(committed.len(), 1);
        assert_eq!(committed[0].text, "fresh");
        assert!(!recent.state.lock().disk_dirty);

        let on_disk = dictation_history::open(&key, &std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(on_disk.len(), 1);
        assert_eq!(on_disk[0].text, "fresh");

        assert!(
            recent
                .prune_with(now, || Err(anyhow!("keyring should not be queried")))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn recent_prune_publishes_in_memory_changes_when_disk_persistence_fails() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let shared = Shared::for_tests(library, Settings::default(), move |event| {
            if let EngineEvent::RecentDictations(entries) = event {
                sink.lock().push(entries);
            }
        });
        let key = [6u8; dictation_history::KEY_BYTES];
        let t0 = Utc::now();
        let old = dictation_history::Entry {
            id: Uuid::new_v4(),
            text: "expired".into(),
            date: t0 - chrono::Duration::days(2),
            outcome: Outcome::Copied,
            app_name: None,
        };
        let fresh = dictation_history::Entry {
            id: Uuid::new_v4(),
            text: "fresh".into(),
            date: t0,
            outcome: Outcome::Inserted,
            app_name: None,
        };
        let path = dictation_history::path(dir.path());
        let backup = dir.path().join("recent-backup.enc");
        dictation_history::save(&path, &key, &[old, fresh]).unwrap();

        let recent = Recent::new(dir.path());
        assert_eq!(
            recent
                .prune_and_publish(&shared, t0, || Ok(key), || {})
                .unwrap()
                .unwrap()
                .len(),
            2
        );
        events.lock().clear();

        let t1 = t0 + chrono::Duration::days(dictation_history::MAXIMUM_AGE_DAYS - 1);
        std::fs::rename(&path, &backup).unwrap();
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("blocker"), b"busy").unwrap();

        assert!(
            recent
                .prune_and_publish(&shared, t1, || Ok(key), || {})
                .is_err()
        );
        assert_eq!(recent.entries().len(), 1);
        assert_eq!(recent.entries()[0].text, "fresh");
        assert!(recent.state.lock().disk_dirty);

        let emitted = events.lock().clone();
        assert_eq!(emitted.len(), 1);
        let texts: Vec<&str> = emitted[0].iter().map(|e| e.text.as_str()).collect();
        assert_eq!(texts, vec!["fresh"]);

        events.lock().clear();
        let t2 = t0 + chrono::Duration::days(dictation_history::MAXIMUM_AGE_DAYS + 1);
        assert!(
            recent
                .prune_and_publish(&shared, t2, || Ok(key), || {})
                .is_err()
        );
        assert!(recent.entries().is_empty());
        assert!(recent.state.lock().disk_dirty);
        let emitted = events.lock().clone();
        assert_eq!(emitted.len(), 1);
        assert!(emitted[0].is_empty());

        std::fs::remove_dir_all(&path).unwrap();
        std::fs::rename(&backup, &path).unwrap();
    }

    #[test]
    fn delayed_prune_racing_with_clear_never_overwrites_cleared_ui_list() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let shared = Shared::for_tests(library, Settings::default(), move |event| {
            if let EngineEvent::RecentDictations(entries) = event {
                sink.lock().push(entries);
            }
        });
        let key = [7u8; dictation_history::KEY_BYTES];
        let t0 = Utc::now();
        let old = dictation_history::Entry {
            id: Uuid::new_v4(),
            text: "expired".into(),
            date: t0 - chrono::Duration::days(2),
            outcome: Outcome::Copied,
            app_name: None,
        };
        let fresh = dictation_history::Entry {
            id: Uuid::new_v4(),
            text: "fresh".into(),
            date: t0,
            outcome: Outcome::Inserted,
            app_name: None,
        };
        let path = dictation_history::path(dir.path());
        dictation_history::save(&path, &key, &[old, fresh]).unwrap();

        let recent = Arc::new(Recent::new(dir.path()));
        recent
            .prune_and_publish(&shared, t0, || Ok(key), || {})
            .unwrap();
        events.lock().clear();

        let t1 = t0 + chrono::Duration::days(dictation_history::MAXIMUM_AGE_DAYS - 1);
        let (entered_tx, entered_rx) = bounded(1);
        let (release_tx, release_rx) = bounded(1);
        let prune_recent = recent.clone();
        let prune_shared = shared.clone();
        let prune_thread = std::thread::spawn(move || {
            prune_recent
                .prune_and_publish(
                    &prune_shared,
                    t1,
                    || Ok(key),
                    || {
                        entered_tx.send(()).unwrap();
                        let _ = release_rx.recv();
                    },
                )
                .unwrap()
        });

        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        recent.clear(&shared);
        assert_eq!(events.lock().len(), 1);
        assert!(events.lock()[0].is_empty());

        release_tx.send(()).unwrap();
        prune_thread.join().unwrap();

        let emitted = events.lock().clone();
        let first_empty = emitted.iter().position(Vec::is_empty).unwrap();
        assert!(emitted[first_empty..].iter().all(Vec::is_empty));
        assert!(recent.entries().is_empty());

        let dir2 = tempfile::tempdir().unwrap();
        let library2 =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir2.path())).unwrap();
        let events2 = Arc::new(Mutex::new(Vec::new()));
        let sink2 = events2.clone();
        let (emit_entered_tx, emit_entered_rx) = bounded(1);
        let (emit_release_tx, emit_release_rx) = bounded(1);
        let pause_first_non_empty = Arc::new(AtomicBool::new(false));
        let pause_flag = pause_first_non_empty.clone();
        let shared2 = Shared::for_tests(library2, Settings::default(), move |event| {
            if let EngineEvent::RecentDictations(entries) = event {
                if !entries.is_empty() && pause_flag.swap(false, Ordering::SeqCst) {
                    let _ = emit_entered_tx.send(());
                    let _ = emit_release_rx.recv();
                }
                sink2.lock().push(entries);
            }
        });
        let path2 = dictation_history::path(dir2.path());
        let old2 = dictation_history::Entry {
            id: Uuid::new_v4(),
            text: "expired".into(),
            date: t0 - chrono::Duration::days(2),
            outcome: Outcome::Copied,
            app_name: None,
        };
        let fresh2 = dictation_history::Entry {
            id: Uuid::new_v4(),
            text: "fresh".into(),
            date: t0,
            outcome: Outcome::Inserted,
            app_name: None,
        };
        dictation_history::save(&path2, &key, &[old2, fresh2]).unwrap();
        let recent2 = Arc::new(Recent::new(dir2.path()));
        recent2
            .prune_and_publish(&shared2, t0, || Ok(key), || {})
            .unwrap();
        events2.lock().clear();

        pause_first_non_empty.store(true, Ordering::SeqCst);
        let prune_recent2 = recent2.clone();
        let prune_shared2 = shared2.clone();
        let prune_thread2 = std::thread::spawn(move || {
            prune_recent2
                .prune_and_publish(&prune_shared2, t1, || Ok(key), || {})
                .unwrap()
        });

        emit_entered_rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap();
        let clear_recent2 = recent2.clone();
        let clear_shared2 = shared2.clone();
        let (clear_done_tx, clear_done_rx) = bounded(1);
        let clear_thread2 = std::thread::spawn(move || {
            clear_recent2.clear(&clear_shared2);
            let _ = clear_done_tx.send(());
        });
        assert!(
            clear_done_rx
                .recv_timeout(Duration::from_millis(80))
                .is_err()
        );

        emit_release_tx.send(()).unwrap();
        prune_thread2.join().unwrap();
        clear_thread2.join().unwrap();

        let emitted2 = events2.lock().clone();
        assert_eq!(emitted2.len(), 2);
        assert_eq!(emitted2[0].len(), 1);
        assert_eq!(emitted2[0][0].text, "fresh");
        assert!(emitted2[1].is_empty());
    }
}
