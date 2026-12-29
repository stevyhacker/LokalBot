use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::{App, Context, Entity, Global, SharedString};
use lokalbot_engine::{
    AskUpdate, BackgroundKind as EngineBackgroundKind, Command, CompanionCommand, DictationCommand,
    DictationUpdate, Engine, EngineEvent, FollowUpUpdate, RecordingUpdate, SpeechCommand, Stage,
};
use parking_lot::Mutex;

use crate::state::{
    AppData, AppEvent, AskStream, BackgroundItem, BackgroundKind, DictationHud, DictationPhase,
    DownloadProgress, FollowUpWriting, ModelStatus, ProcessingStage, RecordingMeters,
    RecordingState, Section, SettingsCategory,
};

const FRAME_INTERVAL: Duration = Duration::from_millis(16);

pub struct EngineHandle(pub Arc<Engine>);

impl Global for EngineHandle {}

pub fn send(command: Command, cx: &App) {
    if let Some(engine) = cx.try_global::<EngineHandle>() {
        engine.0.send(command);
    }
}

#[derive(Clone)]
struct EventInbox {
    pending: Arc<Mutex<Vec<EngineEvent>>>,
    wake: smol::channel::Sender<()>,
}

impl EventInbox {
    fn new() -> (Self, smol::channel::Receiver<()>) {
        let (wake, receiver) = smol::channel::bounded(1);
        (
            Self {
                pending: Arc::new(Mutex::new(Vec::new())),
                wake,
            },
            receiver,
        )
    }

    fn push(&self, event: EngineEvent) {
        {
            let mut queue = self.pending.lock();
            coalesce_push(&mut queue, event);
        }
        let _ = self.wake.try_send(());
    }

    fn drain(&self) -> Vec<EngineEvent> {
        let mut queue = self.pending.lock();
        std::mem::take(&mut *queue)
    }
}

fn replace_last<F, S>(queue: &mut Vec<EngineEvent>, event: EngineEvent, matches: F, stop: S)
where
    F: Fn(&EngineEvent) -> bool,
    S: Fn(&EngineEvent) -> bool,
{
    for existing in queue.iter_mut().rev() {
        if matches(existing) {
            *existing = event;
            return;
        }
        if stop(existing) {
            break;
        }
    }
    queue.push(event);
}

fn coalesce_push(queue: &mut Vec<EngineEvent>, event: EngineEvent) {
    match event {
        EngineEvent::Recording(RecordingUpdate::Levels {
            mic,
            system,
            mic_status,
            system_status,
            elapsed_seconds,
            mut last_recovery,
        }) => {
            for existing in queue.iter_mut().rev() {
                match existing {
                    EngineEvent::Recording(RecordingUpdate::Levels {
                        last_recovery: prev_recovery,
                        ..
                    }) => {
                        if last_recovery.is_none() {
                            last_recovery = *prev_recovery;
                        }
                        *existing = EngineEvent::Recording(RecordingUpdate::Levels {
                            mic,
                            system,
                            mic_status,
                            system_status,
                            elapsed_seconds,
                            last_recovery,
                        });
                        return;
                    }
                    EngineEvent::Recording(_) => break,
                    _ => {}
                }
            }
            queue.push(EngineEvent::Recording(RecordingUpdate::Levels {
                mic,
                system,
                mic_status,
                system_status,
                elapsed_seconds,
                last_recovery,
            }));
        }
        EngineEvent::Ask(AskUpdate::Progress {
            conversation_id,
            question,
            text,
            activity,
            status,
        }) => {
            let next = EngineEvent::Ask(AskUpdate::Progress {
                conversation_id,
                question,
                text,
                activity,
                status,
            });
            replace_last(
                queue,
                next,
                |existing| {
                    matches!(
                        existing,
                        EngineEvent::Ask(AskUpdate::Progress { conversation_id: id, .. })
                            if *id == conversation_id
                    )
                },
                |existing| matches!(existing, EngineEvent::Ask(_)),
            );
        }
        EngineEvent::Download(update) if !update.finished && update.error.is_none() => {
            let id = update.id.clone();
            replace_last(
                queue,
                EngineEvent::Download(update),
                |existing| {
                    matches!(
                        existing,
                        EngineEvent::Download(prev)
                            if prev.id == id && !prev.finished && prev.error.is_none()
                    )
                },
                |existing| matches!(existing, EngineEvent::Download(prev) if prev.id == id),
            );
        }
        EngineEvent::Dictation(update @ DictationUpdate::Listening { .. }) => {
            replace_last(
                queue,
                EngineEvent::Dictation(update),
                |existing| {
                    matches!(
                        existing,
                        EngineEvent::Dictation(DictationUpdate::Listening { .. })
                    )
                },
                |existing| matches!(existing, EngineEvent::Dictation(_)),
            );
        }
        EngineEvent::Dictation(update @ DictationUpdate::Preparing { .. }) => {
            replace_last(
                queue,
                EngineEvent::Dictation(update),
                |existing| {
                    matches!(
                        existing,
                        EngineEvent::Dictation(DictationUpdate::Preparing { .. })
                    )
                },
                |existing| matches!(existing, EngineEvent::Dictation(_)),
            );
        }
        EngineEvent::LibraryChanged => {
            if !queue
                .iter()
                .any(|existing| matches!(existing, EngineEvent::LibraryChanged))
            {
                queue.push(EngineEvent::LibraryChanged);
            }
        }
        EngineEvent::Background(items) => replace_last(
            queue,
            EngineEvent::Background(items),
            |e| matches!(e, EngineEvent::Background(_)),
            |_| false,
        ),
        EngineEvent::LivePreview(preview) => replace_last(
            queue,
            EngineEvent::LivePreview(preview),
            |e| matches!(e, EngineEvent::LivePreview(_)),
            |_| false,
        ),
        EngineEvent::ModelChecks(status) => replace_last(
            queue,
            EngineEvent::ModelChecks(status),
            |e| matches!(e, EngineEvent::ModelChecks(_)),
            |_| false,
        ),
        EngineEvent::ConnectionCheck(check) => replace_last(
            queue,
            EngineEvent::ConnectionCheck(check),
            |e| matches!(e, EngineEvent::ConnectionCheck(_)),
            |_| false,
        ),
        EngineEvent::Screen(status) => replace_last(
            queue,
            EngineEvent::Screen(status),
            |e| matches!(e, EngineEvent::Screen(_)),
            |_| false,
        ),
        EngineEvent::ScreenText(status) => replace_last(
            queue,
            EngineEvent::ScreenText(status),
            |e| matches!(e, EngineEvent::ScreenText(_)),
            |e| matches!(e, EngineEvent::Models(_)),
        ),
        EngineEvent::Models(status) => replace_last(
            queue,
            EngineEvent::Models(status),
            |e| matches!(e, EngineEvent::Models(_)),
            |e| matches!(e, EngineEvent::ScreenText(_)),
        ),
        EngineEvent::Routines(status) => replace_last(
            queue,
            EngineEvent::Routines(status),
            |e| matches!(e, EngineEvent::Routines(_)),
            |_| false,
        ),
        EngineEvent::Dream(status) => replace_last(
            queue,
            EngineEvent::Dream(status),
            |e| matches!(e, EngineEvent::Dream(_)),
            |_| false,
        ),
        EngineEvent::Retention(status) => replace_last(
            queue,
            EngineEvent::Retention(status),
            |e| matches!(e, EngineEvent::Retention(_)),
            |_| false,
        ),
        EngineEvent::Calendar(snapshot) => replace_last(
            queue,
            EngineEvent::Calendar(snapshot),
            |e| matches!(e, EngineEvent::Calendar(_)),
            |_| false,
        ),
        EngineEvent::Files(status) => replace_last(
            queue,
            EngineEvent::Files(status),
            |e| matches!(e, EngineEvent::Files(_)),
            |_| false,
        ),
        EngineEvent::AgentNotes(status) => replace_last(
            queue,
            EngineEvent::AgentNotes(status),
            |e| matches!(e, EngineEvent::AgentNotes(_)),
            |_| false,
        ),
        EngineEvent::RecentDictations(entries) => replace_last(
            queue,
            EngineEvent::RecentDictations(entries),
            |e| matches!(e, EngineEvent::RecentDictations(_)),
            |_| false,
        ),
        EngineEvent::Digest { running } => replace_last(
            queue,
            EngineEvent::Digest { running },
            |e| matches!(e, EngineEvent::Digest { .. }),
            |_| false,
        ),
        other => queue.push(other),
    }
}

pub fn start(data: &Entity<AppData>, cx: &mut App) -> anyhow::Result<()> {
    let (library, settings) = {
        let data = data.read(cx);
        (data.library.clone(), data.settings.clone())
    };
    let (inbox, wake_rx) = EventInbox::new();
    let producer = inbox.clone();
    let engine = Engine::start(library, settings, move |event| {
        producer.push(event);
    })?;
    engine.send(Command::Companion(CompanionCommand::Enable));
    cx.set_global(EngineHandle(Arc::new(engine)));
    cx.observe(data, |data, cx| stop_reading_off_page(&data, cx))
        .detach();
    let data = data.clone();
    cx.spawn(async move |cx| {
        let mut last_flush: Option<Instant> = None;
        loop {
            let open = wake_rx.recv().await.is_ok();
            if let Some(last) = last_flush {
                let elapsed = last.elapsed();
                if elapsed < FRAME_INTERVAL {
                    smol::Timer::after(FRAME_INTERVAL - elapsed).await;
                }
            }
            let batch = inbox.drain();
            if !batch.is_empty() {
                cx.update(|cx| apply_batch(&data, batch, cx));
                last_flush = Some(Instant::now());
            }
            if !open {
                break;
            }
        }
    })
    .detach();
    Ok(())
}

fn stop_reading_off_page(data: &Entity<AppData>, cx: &mut App) {
    let data = data.read(cx);
    let Some(key) = data.speech.reading.as_deref() else {
        return;
    };
    let stays = if key.starts_with("meeting:") {
        data.section == Section::Meetings
    } else if key.starts_with("answer:") {
        data.section == Section::Ask
    } else {
        data.settings_showing(SettingsCategory::Models)
    };
    if !stays {
        send(Command::Speech(SpeechCommand::Stop), cx);
    }
}

pub fn handle_request(event: &AppEvent, cx: &mut App) -> bool {
    let command = match event {
        AppEvent::LearnSpeakerVoices => Command::LearnSpeakerVoices,
        AppEvent::StartRecording {
            follow_current_call,
        } => Command::StartRecording {
            follow_current_call: *follow_current_call,
            title: None,
            app_name: None,
        },
        AppEvent::StopRecording => Command::StopRecording,
        AppEvent::ProcessMeeting {
            meeting_id,
            transcribe,
            summarize,
        } => Command::ProcessMeeting {
            meeting_id: *meeting_id,
            transcribe: *transcribe,
            summarize: *summarize,
        },
        AppEvent::RegenerateDigest(day) => Command::RegenerateDigest(*day),
        AppEvent::AskQuestion {
            conversation_id,
            question,
            scope,
            retry_of,
        } => Command::Ask {
            conversation_id: *conversation_id,
            question: question.clone(),
            retry_of: *retry_of,
            scope: lokalbot_engine::AskScope {
                meeting_ids: scope.meeting_ids.clone(),
                include_meetings: scope.include_meetings,
                include_activity: scope.include_activity,
                include_screen: scope.include_screen,
                include_files: scope.include_files,
                include_agent_notes: scope.include_agent_notes,
                screen_ids: scope.screen_ids.clone(),
                attached_screens: scope.attached_screens,
                screen_app: scope.screen_app.clone(),
                since: scope.since,
                until: scope.until,
                saved: scope.saved.clone(),
            },
        },
        AppEvent::StopAnswer => Command::StopAnswer,
        AppEvent::DownloadModel(id) => Command::DownloadModel(id.clone()),
        AppEvent::CancelDownload(id) => Command::CancelDownload(id.clone()),
        AppEvent::DeleteModel(id) => Command::DeleteModel(id.clone()),
        AppEvent::PrepareModels => Command::PrepareModels,
        AppEvent::SetDayMemoryPaused(paused) => Command::SetDayMemoryPaused(*paused),
        AppEvent::WriteProjectNote(id) => Command::WriteProjectNote(id.clone()),
        AppEvent::WriteFollowUp(meeting_id) => Command::WriteFollowUp(*meeting_id),
        AppEvent::LivePreview(command) => Command::LivePreview(*command),
        AppEvent::ToggleDictation => Command::Dictation(DictationCommand::ToggleRehearsal),
        AppEvent::CancelDictation => Command::Dictation(DictationCommand::Cancel),
        AppEvent::CaptureScreenNow => Command::CaptureScreenNow,
        AppEvent::RecordCalendarEvent(event) => Command::RecordCalendarEvent(event.clone()),
        AppEvent::SetCalendarLinks(links) => Command::SetCalendarLinks(links.clone()),
        AppEvent::RefreshCalendar => Command::RefreshCalendar,
        AppEvent::PrepareMeeting { event, generate } => Command::PrepareMeeting {
            event: event.clone(),
            generate: *generate,
        },
        AppEvent::PrepareMeetings { events, primary_id } => Command::PrepareMeetings {
            events: events.clone(),
            primary_id: primary_id.clone(),
        },
        AppEvent::RunRoutine(kind) => Command::RunRoutine(*kind),
        AppEvent::RunRetentionNow => Command::RunRetentionNow,
        AppEvent::RestartMemoryCapture => Command::RestartMemoryCapture,
        AppEvent::ReviewNow => Command::ReviewNow,
        AppEvent::ClearWorkMemory => Command::ClearWorkMemory,
        AppEvent::SettingsChanged => {
            let settings = AppData::global(cx).read(cx).settings.clone();
            Command::UpdateSettings(Box::new(settings))
        }
        _ => return false,
    };
    send(command, cx);
    true
}

#[derive(Default)]
struct BatchOutcome {
    app_changed: bool,
    settings_ui_changed: bool,
    dictation_changed: bool,
}

fn assign<T: PartialEq>(slot: &mut T, next: T) -> bool {
    if *slot == next {
        false
    } else {
        *slot = next;
        true
    }
}

fn update_entity_if_changed<T: PartialEq + 'static>(
    entity: &Entity<T>,
    next: T,
    cx: &mut App,
) -> bool {
    entity.update(cx, |state, cx| {
        if assign(state, next) {
            cx.notify();
            true
        } else {
            false
        }
    })
}

fn apply_batch(data: &Entity<AppData>, events: Vec<EngineEvent>, cx: &mut App) {
    let outcome = data.update(cx, |data, cx| {
        let mut outcome = BatchOutcome::default();
        for event in events {
            apply_event(data, event, &mut outcome, cx);
        }
        if outcome.settings_ui_changed {
            data.mark_settings_ui_changed();
        }
        if outcome.app_changed {
            cx.notify();
        }
        outcome
    });
    if outcome.dictation_changed {
        crate::hud::sync(cx);
        crate::desktop::sync_dictation_cancel_keys(cx);
    }
}

fn apply_event(
    data: &mut AppData,
    event: EngineEvent,
    outcome: &mut BatchOutcome,
    cx: &mut Context<AppData>,
) {
    match event {
        EngineEvent::Recording(update) => match update {
            RecordingUpdate::Started {
                meeting,
                has_system_audio,
            } => {
                crate::windows::shadow::revoke(cx);
                crate::desktop::dismiss_recording_reminder(cx);
                data.recording = RecordingState::Recording {
                    meeting,
                    started: Instant::now(),
                    has_system_audio,
                };
                update_entity_if_changed(&data.recording_meters, RecordingMeters::default(), cx);
                data.last_audio_recovery = None;
                data.recording_statuses = Some((
                    "Waiting for audio".into(),
                    if has_system_audio {
                        "Waiting for audio".into()
                    } else {
                        "Not attached".into()
                    },
                ));
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
                data.reload(cx);
            }
            RecordingUpdate::Levels {
                mic,
                system,
                mic_status,
                system_status,
                elapsed_seconds,
                last_recovery,
            } => {
                if last_recovery.is_some() && assign(&mut data.last_audio_recovery, last_recovery) {
                    outcome.app_changed = true;
                    outcome.settings_ui_changed = true;
                }
                update_entity_if_changed(
                    &data.recording_meters,
                    RecordingMeters {
                        mic_level: mic,
                        system_level: system,
                        elapsed_secs: elapsed_seconds.max(0.0) as u64,
                    },
                    cx,
                );
                let statuses = Some((mic_status.into(), system_status.into()));
                if assign(&mut data.recording_statuses, statuses) {
                    outcome.app_changed = true;
                    outcome.settings_ui_changed = true;
                }
            }
            RecordingUpdate::Stopped {
                warnings, saved, ..
            } => {
                crate::desktop::dismiss_recording_reminder(cx);
                if let Some(saved) = saved {
                    crate::desktop::notify_recording_saved(saved);
                }
                let recording_changed = assign(&mut data.recording, RecordingState::Idle);
                update_entity_if_changed(&data.recording_meters, RecordingMeters::default(), cx);
                let statuses_changed = assign(&mut data.recording_statuses, None);
                let warnings_changed = !data.capture_warnings.is_empty();
                data.capture_warnings.clear();
                if recording_changed || statuses_changed || warnings_changed {
                    outcome.app_changed = true;
                }
                if statuses_changed {
                    outcome.settings_ui_changed = true;
                }
                if let Some(first) = warnings.first() {
                    data.show_error(first.clone(), cx);
                }
                data.reload(cx);
            }
            RecordingUpdate::SpeechReminder(id) => {
                if data
                    .recording
                    .meeting()
                    .is_some_and(|meeting| meeting.id == id)
                {
                    crate::desktop::notify_recording_reminder(id, cx);
                }
            }
            RecordingUpdate::SpeechReminderDismissed(id) => {
                if data
                    .recording
                    .meeting()
                    .is_some_and(|meeting| meeting.id == id)
                {
                    crate::desktop::dismiss_recording_reminder(cx);
                }
            }
            RecordingUpdate::CaptureWarnings { warnings, notify } => {
                let next: Vec<SharedString> = warnings
                    .iter()
                    .map(|warning| lokalbot_i18n::tr(warning).to_string().into())
                    .collect();
                if assign(&mut data.capture_warnings, next) {
                    outcome.app_changed = true;
                }
                for message in notify {
                    crate::desktop::notify_capture_needs_attention(message);
                }
            }
            RecordingUpdate::Failed { message } => {
                if assign(&mut data.recording, RecordingState::Idle) {
                    outcome.app_changed = true;
                }
                update_entity_if_changed(&data.recording_meters, RecordingMeters::default(), cx);
                data.show_error(message, cx);
            }
        },
        EngineEvent::Processing { meeting_id, stage } => match stage {
            Some(stage) => {
                let next = convert_stage(stage);
                if data.processing.get(&meeting_id) != Some(&next) {
                    data.processing.insert(meeting_id, next);
                    outcome.app_changed = true;
                    outcome.settings_ui_changed = true;
                }
            }
            None => {
                let removed = data.processing.remove(&meeting_id);
                if removed.is_some() {
                    outcome.app_changed = true;
                    outcome.settings_ui_changed = true;
                }
                let summarized = matches!(removed, Some(ProcessingStage::Summarizing));
                if summarized
                    && !data.settings.github_star_summary_completed
                    && data.meeting(meeting_id).is_some_and(|m| !m.is_sample())
                {
                    data.update_settings(|s| s.github_star_summary_completed = true, cx);
                }
            }
        },
        EngineEvent::LibraryChanged => data.reload(cx),
        EngineEvent::Ask(update) => match update {
            AskUpdate::Progress {
                conversation_id,
                question,
                text,
                activity,
                status,
            } => {
                let next = Some(AskStream {
                    conversation_id,
                    question,
                    text,
                    activity,
                    status: status.map(SharedString::from),
                    error: None,
                });
                data.ask_stream.update(cx, |state, cx| {
                    if assign(&mut state.stream, next) {
                        cx.notify();
                    }
                });
            }
            AskUpdate::Finished { .. } => {
                data.ask_stream.update(cx, |state, cx| {
                    if state.stream.take().is_some() {
                        cx.notify();
                    }
                });
                data.revision += 1;
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
            AskUpdate::Failed {
                conversation_id,
                message,
            } => {
                data.ask_stream.update(cx, |state, cx| {
                    let question = state
                        .stream
                        .as_ref()
                        .map(|s| s.question.clone())
                        .unwrap_or_default();
                    let next = Some(AskStream {
                        conversation_id,
                        question,
                        text: String::new(),
                        activity: Vec::new(),
                        status: None,
                        error: Some(message.into()),
                    });
                    if assign(&mut state.stream, next) {
                        cx.notify();
                    }
                });
            }
        },
        EngineEvent::Download(update) => {
            if update.finished {
                if data.downloads.remove(&update.id).is_some() {
                    outcome.app_changed = true;
                    outcome.settings_ui_changed = true;
                }
                data.sample_models_changed(cx);
            } else if update
                .error
                .as_deref()
                .is_some_and(|error| error.contains("cancelled"))
            {
                let removed = data.downloads.remove(&update.id).is_some();
                let pushed = if !data.cancelled_downloads.contains(&update.id) {
                    data.cancelled_downloads.push(update.id);
                    true
                } else {
                    false
                };
                if removed || pushed {
                    outcome.app_changed = true;
                    outcome.settings_ui_changed = true;
                }
            } else if let Some(error) = update.error {
                let next = DownloadProgress {
                    done_bytes: 0,
                    total_bytes: 0,
                    error: Some(error.into()),
                };
                if data.downloads.get(&update.id) != Some(&next) {
                    data.downloads.insert(update.id, next);
                    outcome.app_changed = true;
                    outcome.settings_ui_changed = true;
                }
            } else {
                let next = DownloadProgress {
                    done_bytes: update.done_bytes,
                    total_bytes: update.total_bytes,
                    error: None,
                };
                if data.downloads.get(&update.id) != Some(&next) {
                    data.downloads.insert(update.id, next);
                    outcome.app_changed = true;
                    outcome.settings_ui_changed = true;
                }
            }
        }
        EngineEvent::Models(status) => {
            let next = ModelStatus {
                installed: status.installed,
                transcription_ready: status.transcription_ready,
                think_ready: status.think_ready,
                autocomplete_ready: status.autocomplete_ready,
                embeddings_ready: status.embeddings_ready,
                screen_text_ready: status.screen_text_ready,
                screen_text: status.screen_text,
                runtime_backend: status.runtime_backend.map(SharedString::from),
                runtime_needs_check: status.runtime_needs_check,
                runtime_storage: status.runtime_storage,
            };
            if assign(&mut data.models, next) {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
            data.sample_models_changed(cx);
        }
        EngineEvent::Digest { running } => {
            if assign(&mut data.digest_running, running) {
                outcome.app_changed = true;
            }
        }
        EngineEvent::ProjectNote {
            project_id,
            running,
        } => {
            let had = data.project_notes_running.contains(&project_id);
            if running && !had {
                data.project_notes_running.push(project_id);
                outcome.app_changed = true;
            } else if !running && had {
                data.project_notes_running.retain(|id| id != &project_id);
                outcome.app_changed = true;
            }
        }
        EngineEvent::Background(items) => {
            let next: Vec<BackgroundItem> = items
                .into_iter()
                .map(|item| BackgroundItem {
                    id: item.id.into(),
                    kind: match item.kind {
                        EngineBackgroundKind::Meeting => BackgroundKind::Meeting,
                        EngineBackgroundKind::Digest => BackgroundKind::Digest,
                        EngineBackgroundKind::Download => BackgroundKind::Download,
                        EngineBackgroundKind::Reindex => BackgroundKind::Reindex,
                    },
                    title: item.title.into(),
                    detail: item.detail.into(),
                    progress: item.progress,
                })
                .collect();
            if assign(&mut data.background, next) {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::Message { text, is_error } => {
            if is_error {
                data.show_error(text, cx);
            } else {
                data.show_message(text, cx);
            }
        }
        EngineEvent::MeetingDetected { call_id, title } => {
            cx.emit(AppEvent::MeetingDetected { call_id, title });
        }
        EngineEvent::Autocomplete(update) => crate::autocomplete::engine_update(update, cx),
        EngineEvent::LivePreview(preview) => {
            update_entity_if_changed(&data.live_preview, preview, cx);
        }
        EngineEvent::Speech(status) => {
            if status.error != data.speech.error
                && let Some((key, message)) = &status.error
                && !key.starts_with("answer:")
                && key != "sample"
            {
                data.show_error(lokalbot_i18n::tr(message).to_string(), cx);
            }
            if assign(&mut data.speech, status) {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::ModelChecks(status) => {
            if assign(&mut data.model_checks, status) {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::ConnectionCheck(check) => {
            if assign(&mut data.connection_check, check) {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::Screen(status) => {
            if assign(&mut data.screen, status) {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::ScreenText(status) => {
            let ready = status.is_ready();
            let ready_changed = assign(&mut data.models.screen_text_ready, ready);
            let status_changed = assign(&mut data.models.screen_text, status);
            if ready_changed || status_changed {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::Routines(status) => {
            if assign(&mut data.routines, *status) {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::Dream(status) => {
            if assign(&mut data.dream, *status) {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::Retention(status) => {
            if assign(&mut data.retention, status) {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::Calendar(snapshot) => {
            if assign(&mut data.calendar, snapshot) {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::Companion(snapshot) => {
            if data.companion != *snapshot {
                let before = std::mem::replace(&mut data.companion, *snapshot);
                if before.approval != data.companion.approval {
                    let request = data.companion.approval.clone();
                    let entity = cx.entity();
                    cx.defer(move |cx| {
                        crate::pages::settings::pairing_prompt_changed(entity, request, cx)
                    });
                }
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::Files(status) => {
            if assign(&mut data.files, status) {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::AgentNotes(status) => {
            if assign(&mut data.agent_notes, status) {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::RecentDictations(entries) => {
            if assign(&mut data.recent_dictations, entries) {
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
        EngineEvent::MeetingPreparation(preparation) => {
            if data.meeting_preparations.get(&preparation.event_id) != Some(&preparation) {
                data.meeting_preparations
                    .insert(preparation.event_id.clone(), preparation);
                outcome.app_changed = true;
            }
        }
        EngineEvent::FollowUp(update) => {
            let next = Some(match update {
                FollowUpUpdate::Writing { meeting_id } => (meeting_id, FollowUpWriting::Writing),
                FollowUpUpdate::Written {
                    meeting_id,
                    subject,
                    body,
                    model,
                } => (
                    meeting_id,
                    FollowUpWriting::Written {
                        subject: subject.into(),
                        body: body.into(),
                        model: model.into(),
                    },
                ),
                FollowUpUpdate::Failed {
                    meeting_id,
                    message,
                } => (meeting_id, FollowUpWriting::Failed(message.into())),
            });
            if assign(&mut data.follow_up, next) {
                outcome.app_changed = true;
            }
        }
        EngineEvent::Selection { view, open_panel } => {
            if assign(&mut data.selection_actions, view) {
                outcome.app_changed = true;
            }
            if open_panel {
                cx.defer(crate::windows::selection_actions::open);
            }
        }
        EngineEvent::Dictation(update) => {
            use lokalbot_ai::dictation_preview::LiveTranscript;
            let (next_hud, next_transcript) = match update {
                DictationUpdate::Starting => (
                    Some(DictationHud::Starting),
                    Some(LiveTranscript::default()),
                ),
                DictationUpdate::Listening {
                    level,
                    elapsed_seconds,
                    preview,
                    microphone_live,
                    capture_status,
                } => (
                    Some(DictationHud::Listening {
                        level,
                        elapsed: elapsed_seconds,
                        microphone_live,
                        capture_status: capture_status.into(),
                    }),
                    Some(LiveTranscript::preview(&preview)),
                ),
                DictationUpdate::Transcribing => (Some(DictationHud::Transcribing), None),
                DictationUpdate::Preparing { progress } => {
                    (Some(DictationHud::Preparing(progress)), None)
                }
                DictationUpdate::PreparationFailed { message } => {
                    (Some(DictationHud::PreparationFailed(message.into())), None)
                }
                DictationUpdate::Spoken { text } => (None, Some(LiveTranscript::final_text(&text))),
                DictationUpdate::Composing => (Some(DictationHud::Composing), None),
                DictationUpdate::Finished {
                    text,
                    notice,
                    spoken,
                    engine,
                    context,
                    ..
                } => {
                    let details = Some(crate::state::LastDictationDetails {
                        spoken: (spoken != text).then(|| spoken.into()),
                        context: context.map(Into::into),
                        engine: Some(engine.into()),
                    });
                    let last = Some(text.into());
                    if assign(&mut data.last_dictation_details, details)
                        | assign(&mut data.last_dictation, last)
                    {
                        outcome.app_changed = true;
                        outcome.settings_ui_changed = true;
                    }
                    schedule_hud_dismiss(
                        data,
                        cx,
                        Duration::from_millis(if notice.is_some() { 2600 } else { 0 }),
                    );
                    let hud = match notice {
                        Some(notice) => DictationHud::Notice(notice.into()),
                        None => DictationHud::Idle,
                    };
                    (Some(hud), None)
                }
                DictationUpdate::DeliveryNotice { copied } => {
                    schedule_hud_dismiss(
                        data,
                        cx,
                        Duration::from_secs(if copied { 2 } else { 12 }),
                    );
                    (Some(DictationHud::Undelivered { copied }), None)
                }
                DictationUpdate::Failed { message } => {
                    schedule_hud_dismiss(data, cx, Duration::from_secs(4));
                    (Some(DictationHud::Failed(message.into())), None)
                }
                DictationUpdate::Cancelled => (Some(DictationHud::Idle), None),
            };
            let next_phase = next_hud.as_ref().map(DictationHud::phase);
            let live_changed = data.dictation_live.update(cx, |live, cx| {
                let mut changed = false;
                if let Some(hud) = next_hud {
                    changed |= assign(&mut live.hud, hud);
                }
                if let Some(transcript) = next_transcript {
                    changed |= assign(&mut live.transcript, transcript);
                }
                if changed {
                    cx.notify();
                }
                changed
            });
            if live_changed {
                outcome.dictation_changed = true;
            }
            if let Some(phase) = next_phase
                && assign(&mut data.dictation_phase, phase)
            {
                if !crate::windows::shadow::dictation_idle(data.dictation_phase) {
                    crate::windows::shadow::revoke(cx);
                }
                outcome.app_changed = true;
                outcome.settings_ui_changed = true;
            }
        }
    }
}

fn schedule_hud_dismiss(data: &mut AppData, cx: &mut Context<AppData>, after: Duration) {
    data.dictation_notice_serial += 1;
    let serial = data.dictation_notice_serial;
    cx.spawn(async move |this, cx| {
        smol::Timer::after(after).await;
        let dismissed = this
            .update(cx, |data, cx| {
                if data.dictation_notice_serial != serial {
                    return false;
                }
                let cleared = data.dictation_live.update(cx, |live, cx| {
                    if matches!(
                        live.hud,
                        DictationHud::Notice(_)
                            | DictationHud::Undelivered { .. }
                            | DictationHud::Failed(_)
                    ) {
                        live.hud = DictationHud::Idle;
                        cx.notify();
                        true
                    } else {
                        false
                    }
                });
                if cleared {
                    if assign(&mut data.dictation_phase, DictationPhase::Idle) {
                        data.mark_settings_ui_changed();
                        cx.notify();
                    }
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if dismissed {
            cx.update(crate::hud::sync);
        }
    })
    .detach();
}

fn convert_stage(stage: Stage) -> ProcessingStage {
    match stage {
        Stage::Queued => ProcessingStage::Queued,
        Stage::WaitingForModels => ProcessingStage::WaitingForModels,
        Stage::PreparingModel(name) => ProcessingStage::PreparingModel(name.into()),
        Stage::Transcribing => ProcessingStage::Transcribing,
        Stage::IdentifyingSpeakers => ProcessingStage::IdentifyingSpeakers,
        Stage::Summarizing => ProcessingStage::Summarizing,
        Stage::Failed(message) => ProcessingStage::Failed(message.into()),
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use lokalbot_engine::{DownloadUpdate, ModelStatus as EngineModelStatus};
    use uuid::Uuid;

    use super::*;

    fn levels(mic: f32, recovery: Option<chrono::DateTime<Utc>>) -> EngineEvent {
        EngineEvent::Recording(RecordingUpdate::Levels {
            mic,
            system: 0.0,
            mic_status: "Receiving audio".into(),
            system_status: "Waiting for audio".into(),
            elapsed_seconds: 1.0,
            last_recovery: recovery,
        })
    }

    #[test]
    fn coalescing_collapses_levels_and_preserves_recovery_and_lifecycle_order() {
        let (inbox, _rx) = EventInbox::new();
        let recovered_at = Utc::now();
        let meeting_id = Uuid::new_v4();
        inbox.push(levels(0.1, Some(recovered_at)));
        inbox.push(levels(0.5, None));
        inbox.push(EngineEvent::Recording(RecordingUpdate::Stopped {
            meeting_id,
            warnings: Vec::new(),
            saved: None,
        }));
        inbox.push(levels(0.2, None));

        let batch = inbox.drain();
        assert_eq!(batch.len(), 3);
        match &batch[0] {
            EngineEvent::Recording(RecordingUpdate::Levels {
                mic, last_recovery, ..
            }) => {
                assert_eq!(*mic, 0.5);
                assert_eq!(*last_recovery, Some(recovered_at));
            }
            other => panic!("expected coalesced levels first, got {other:?}"),
        }
        assert!(matches!(
            &batch[1],
            EngineEvent::Recording(RecordingUpdate::Stopped { .. })
        ));
        assert!(matches!(
            &batch[2],
            EngineEvent::Recording(RecordingUpdate::Levels { mic, .. }) if (*mic - 0.2).abs() < f32::EPSILON
        ));
    }

    #[test]
    fn coalescing_collapses_streaming_progress_without_dropping_terminal_events() {
        let (inbox, _rx) = EventInbox::new();
        let conv = Uuid::new_v4();
        for n in 1..=5 {
            inbox.push(EngineEvent::Ask(AskUpdate::Progress {
                conversation_id: conv,
                question: "q".into(),
                text: format!("chunk {n}"),
                activity: Vec::new(),
                status: None,
            }));
        }
        inbox.push(EngineEvent::Ask(AskUpdate::Finished {
            conversation_id: conv,
        }));

        for bytes in [100u64, 200, 300] {
            inbox.push(EngineEvent::Download(DownloadUpdate {
                id: "model-a".into(),
                done_bytes: bytes,
                total_bytes: 1_000,
                finished: false,
                error: None,
            }));
        }
        inbox.push(EngineEvent::Download(DownloadUpdate {
            id: "model-a".into(),
            done_bytes: 1_000,
            total_bytes: 1_000,
            finished: true,
            error: None,
        }));

        for i in 0..4 {
            inbox.push(EngineEvent::Dictation(DictationUpdate::Listening {
                level: i as f32 * 0.1,
                elapsed_seconds: i as f64,
                preview: format!("word {i}"),
                microphone_live: true,
                capture_status: String::new(),
            }));
        }
        inbox.push(EngineEvent::Dictation(DictationUpdate::Transcribing));

        let batch = inbox.drain();
        assert_eq!(batch.len(), 6);
        assert!(matches!(
            &batch[0],
            EngineEvent::Ask(AskUpdate::Progress { text, .. }) if text == "chunk 5"
        ));
        assert!(matches!(
            &batch[1],
            EngineEvent::Ask(AskUpdate::Finished { .. })
        ));
        assert!(matches!(
            &batch[2],
            EngineEvent::Download(DownloadUpdate {
                done_bytes: 300,
                finished: false,
                ..
            })
        ));
        assert!(matches!(
            &batch[3],
            EngineEvent::Download(DownloadUpdate { finished: true, .. })
        ));
        assert!(matches!(
            &batch[4],
            EngineEvent::Dictation(DictationUpdate::Listening { preview, .. }) if preview == "word 3"
        ));
        assert!(matches!(
            &batch[5],
            EngineEvent::Dictation(DictationUpdate::Transcribing)
        ));
    }

    #[test]
    fn coalescing_deduplicates_library_changed_and_respects_models_screen_text_order() {
        let (inbox, _rx) = EventInbox::new();
        inbox.push(EngineEvent::LibraryChanged);
        inbox.push(EngineEvent::LibraryChanged);
        inbox.push(EngineEvent::Models(EngineModelStatus::default()));
        inbox.push(EngineEvent::ScreenText(
            lokalbot_ai::ocr::OcrStatus::default(),
        ));
        inbox.push(EngineEvent::Models(EngineModelStatus {
            think_ready: true,
            ..Default::default()
        }));

        let batch = inbox.drain();
        assert_eq!(batch.len(), 4);
        assert!(matches!(&batch[0], EngineEvent::LibraryChanged));
        assert!(matches!(&batch[1], EngineEvent::Models(_)));
        assert!(matches!(&batch[2], EngineEvent::ScreenText(_)));
        assert!(matches!(
            &batch[3],
            EngineEvent::Models(status) if status.think_ready
        ));
    }

    #[test]
    fn assign_notifies_only_when_value_changes() {
        let mut value = 10u32;
        assert!(!assign(&mut value, 10));
        assert!(assign(&mut value, 11));
        assert_eq!(value, 11);
        assert!(!assign(&mut value, 11));
    }
}
