use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossbeam_channel::Sender;
use parking_lot::Mutex;

use lokalbot_core::calendar::{self as policy, CalendarEvent, SwitchAction};
use lokalbot_core::settings::AutoRecordMode;
use lokalbot_platform::{CalendarHint, DetectedMeeting, DetectorEvent, MeetingDetector};
use uuid::Uuid;

use crate::{Command, Shared};

#[derive(Clone)]
pub(crate) struct DetectedCall {
    pub id: Uuid,
    pub current: bool,
    pub meeting: DetectedMeeting,
}

const POLL_INTERVAL: Duration = Duration::from_secs(2);

pub struct Detector {
    stop: Arc<AtomicBool>,
}

impl Detector {
    pub fn start(
        shared: Arc<Shared>,
        commands: Sender<Command>,
        detector: Arc<Mutex<MeetingDetector>>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        if let Err(err) = std::thread::Builder::new()
            .name("lokalbot-meeting-detector".into())
            .spawn(move || run(shared, commands, flag, detector))
        {
            log::error!("could not start the meeting detector thread: {err}");
        }
        Self { stop }
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

struct Call {
    id: Uuid,
    meeting: DetectedMeeting,
    event_id: Option<String>,
    recording: bool,
}

fn run(
    shared: Arc<Shared>,
    commands: Sender<Command>,
    stop: Arc<AtomicBool>,
    detector: Arc<Mutex<MeetingDetector>>,
) {
    let mut call: Option<Call> = None;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(POLL_INTERVAL);
        let settings = shared.settings();
        if !settings.onboarding_completed {
            continue;
        }
        let now = chrono::Utc::now();
        let event = shared.calendar.active_event(&settings, now);
        let (events, current) = {
            let mut detector = detector.lock();
            detector.set_start_confirmation_seconds(settings.start_confirmation_seconds);
            detector.set_stop_debounce(Duration::from_secs_f64(
                settings.stop_debounce_seconds.clamp(5.0, 120.0),
            ));
            detector.set_calendar(hint(&settings, event.as_ref()));
            if cfg!(windows) {
                detector.set_call_detection(
                    settings.detect_other_browser_calls,
                    &settings.additional_call_apps,
                );
            }
            let events = detector.poll();
            *shared.detected_meeting.lock() = detector.active().cloned();
            let current = detector.active_is_current();
            (events, current)
        };
        for detected in events {
            handle_event(
                &shared,
                &commands,
                &settings,
                &mut call,
                event.as_ref(),
                detected,
            );
        }
        if let Some(tracked) = &call
            && let Some(published) = shared.detected_call.lock().as_mut()
            && published.id == tracked.id
        {
            published.current = current;
        }
        if let (Some(current_call), Some(next)) = (&mut call, &event) {
            hand_over(&shared, &commands, &settings, current_call, next);
        }
    }
}

fn handle_event(
    shared: &Shared,
    commands: &Sender<Command>,
    settings: &lokalbot_core::Settings,
    call: &mut Option<Call>,
    event: Option<&CalendarEvent>,
    detected: DetectorEvent,
) {
    match detected {
        DetectorEvent::Started(meeting) => {
            let id = Uuid::new_v4();
            let mode = start_mode(settings.auto_record_mode, &meeting);
            *call = Some(Call {
                id,
                meeting: meeting.clone(),
                event_id: event.map(|item| item.external_id.clone()),
                recording: false,
            });
            *shared.detected_call.lock() = Some(DetectedCall {
                id,
                current: true,
                meeting: meeting.clone(),
            });
            let title = title(settings, &meeting, event);
            match mode {
                AutoRecordMode::Automatic => {
                    if let Some(call) = call.as_mut() {
                        call.recording = true;
                    }
                    let _ = commands.send(Command::StartDetectedRecording {
                        call_id: id,
                        title,
                        app_name: meeting.app_name,
                        calendar: event.cloned().map(Box::new),
                    });
                }
                AutoRecordMode::Ask => {
                    let _ = commands.send(Command::OfferDetectedRecording { call_id: id, title });
                }
                AutoRecordMode::Manual => {}
            }
        }
        DetectorEvent::Ended(_) => {
            if let Some(ended) = call.take() {
                *shared.detected_call.lock() = None;
                let _ = commands.send(Command::CallEnded(ended.id));
            }
        }
    }
}

pub(crate) fn start_mode(habit: AutoRecordMode, meeting: &DetectedMeeting) -> AutoRecordMode {
    if meeting.needs_confirmation && habit == AutoRecordMode::Automatic {
        AutoRecordMode::Ask
    } else {
        habit
    }
}

fn hand_over(
    shared: &Shared,
    commands: &Sender<Command>,
    settings: &lokalbot_core::Settings,
    call: &mut Call,
    next: &CalendarEvent,
) {
    if !policy::should_split_for_calendar_handoff(
        call.event_id.as_deref(),
        Some(next.external_id.as_str()),
    ) {
        if call.event_id.is_none() {
            call.event_id = Some(next.external_id.clone());
        }
        return;
    }
    call.event_id = Some(next.external_id.clone());
    if settings.auto_record_mode != AutoRecordMode::Automatic {
        return;
    }
    let recording_active = shared.recording_active.load(Ordering::Relaxed);
    let owns_recording = call.recording && recording_active;
    match policy::switch_action(policy::CALENDAR_HANDOFF, owns_recording, recording_active) {
        SwitchAction::Split => {
            log::info!("calendar handoff: splitting the recording for the next event");
            let _ = commands.send(Command::SplitForCalendarHandoff {
                call_id: call.id,
                title: title(settings, &call.meeting, Some(next)),
                app_name: call.meeting.app_name.clone(),
                calendar: Box::new(next.clone()),
            });
        }
        SwitchAction::Start => {
            call.recording = true;
            let _ = commands.send(Command::StartDetectedRecording {
                call_id: call.id,
                title: title(settings, &call.meeting, Some(next)),
                app_name: call.meeting.app_name.clone(),
                calendar: Some(Box::new(next.clone())),
            });
        }
        SwitchAction::Ignore => {}
    }
}

fn title(
    settings: &lokalbot_core::Settings,
    meeting: &DetectedMeeting,
    event: Option<&CalendarEvent>,
) -> String {
    let calendar_title = event.map(|e| e.title.as_str());
    if settings.use_calendar_titles && calendar_title.is_some_and(|t| !t.trim().is_empty()) {
        return policy::recording_title(calendar_title, true, Some(&meeting.app_name));
    }
    meeting
        .title_hint
        .clone()
        .unwrap_or_else(|| policy::recording_title(None, false, Some(&meeting.app_name)))
}

fn hint(settings: &lokalbot_core::Settings, event: Option<&CalendarEvent>) -> CalendarHint {
    if !settings.calendar_detection_enabled {
        return CalendarHint::default();
    }
    CalendarHint {
        active: event.is_some(),
        meeting_url: event.and_then(|e| e.meeting_url.clone()),
        require_for_browser: settings.require_calendar_for_browser,
        grace: event.map(|_| policy::CALENDAR_BACKED_GRACE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone as _;

    fn event(title: &str) -> CalendarEvent {
        CalendarEvent {
            provider: "ics".into(),
            external_id: format!("{title}#1"),
            title: title.into(),
            start: chrono::Utc.timestamp_opt(0, 0).unwrap(),
            end: chrono::Utc.timestamp_opt(3_600, 0).unwrap(),
            meeting_url: Some("https://zoom.us/j/1".into()),
            source_calendar_title: None,
            participant_names: Vec::new(),
            participant_identities: Vec::new(),
            agenda: None,
        }
    }

    fn meet(hint: Option<&str>) -> DetectedMeeting {
        DetectedMeeting {
            app_name: "Google Meet".into(),
            process_name: "chrome".into(),
            pid: 1,
            audio_pid: 1,
            meeting_url: None,
            title_hint: hint.map(str::to_string),
            microphone_detected: false,
            needs_confirmation: false,
        }
    }

    #[test]
    fn an_asked_call_reports_its_end_even_if_the_audio_pid_changes() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let settings = lokalbot_core::Settings::default();
        let shared = Shared::for_tests(library, settings.clone(), |_| {});
        let (commands, received) = crossbeam_channel::unbounded();
        let mut call = None;
        let meeting = meet(None);
        handle_event(
            &shared,
            &commands,
            &settings,
            &mut call,
            None,
            DetectorEvent::Started(meeting.clone()),
        );
        let id = shared.detected_call.lock().as_ref().unwrap().id;
        assert!(
            matches!(received.try_recv(), Ok(Command::OfferDetectedRecording { call_id, .. }) if call_id == id)
        );

        let mut ended = meeting;
        ended.pid += 1;
        handle_event(
            &shared,
            &commands,
            &settings,
            &mut call,
            None,
            DetectorEvent::Ended(ended),
        );
        assert!(matches!(received.try_recv(), Ok(Command::CallEnded(ended)) if ended == id));
        assert!(shared.detected_call.lock().is_none());
        assert!(call.is_none());
    }

    #[test]
    fn replacement_waits_in_the_queue_behind_the_previous_end() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        for mode in [AutoRecordMode::Automatic, AutoRecordMode::Ask] {
            let settings = lokalbot_core::Settings {
                auto_record_mode: mode,
                ..Default::default()
            };
            let shared = Shared::for_tests(library.clone(), settings.clone(), |_| {});
            let (commands, received) = crossbeam_channel::unbounded();
            let mut call = None;
            let mut send =
                |event| handle_event(&shared, &commands, &settings, &mut call, None, event);
            send(DetectorEvent::Started(meet(None)));
            let first = shared.detected_call.lock().as_ref().unwrap().id;
            received.try_recv().unwrap();
            shared.recording_active.store(true, Ordering::Relaxed);
            send(DetectorEvent::Ended(meet(None)));
            let mut next = meet(None);
            next.app_name = "Zoom".into();
            send(DetectorEvent::Started(next));
            let second = shared.detected_call.lock().as_ref().unwrap().id;
            assert_ne!(first, second);
            assert!(matches!(received.try_recv(), Ok(Command::CallEnded(id)) if id == first));
            match received.try_recv().unwrap() {
                Command::StartDetectedRecording { call_id, .. }
                    if mode == AutoRecordMode::Automatic =>
                {
                    assert_eq!(call_id, second)
                }
                Command::OfferDetectedRecording { call_id, .. } if mode == AutoRecordMode::Ask => {
                    assert_eq!(call_id, second)
                }
                _ => panic!("missing replacement"),
            }
        }
    }

    #[test]
    fn automatic_recording_keeps_the_same_call_id_until_the_call_ends() {
        let dir = tempfile::tempdir().unwrap();
        let library =
            lokalbot_core::Library::open(lokalbot_core::LibraryPaths::new(dir.path())).unwrap();
        let settings = lokalbot_core::Settings {
            auto_record_mode: AutoRecordMode::Automatic,
            ..lokalbot_core::Settings::default()
        };
        let shared = Shared::for_tests(library, settings.clone(), |_| {});
        let (commands, received) = crossbeam_channel::unbounded();
        let mut call = None;
        let meeting = meet(None);
        handle_event(
            &shared,
            &commands,
            &settings,
            &mut call,
            None,
            DetectorEvent::Started(meeting),
        );
        let id = shared.detected_call.lock().as_ref().unwrap().id;
        assert!(
            matches!(received.try_recv(), Ok(Command::StartDetectedRecording { call_id, .. }) if call_id == id)
        );
        handle_event(
            &shared,
            &commands,
            &settings,
            &mut call,
            None,
            DetectorEvent::Ended(meet(None)),
        );
        assert!(matches!(received.try_recv(), Ok(Command::CallEnded(ended)) if ended == id));
    }

    #[test]
    fn an_unconfirmed_private_state_asks_instead_of_recording_automatically() {
        let mut unconfirmed = meet(None);
        unconfirmed.needs_confirmation = true;
        assert_eq!(
            start_mode(AutoRecordMode::Automatic, &unconfirmed),
            AutoRecordMode::Ask
        );
        assert_eq!(
            start_mode(AutoRecordMode::Manual, &unconfirmed),
            AutoRecordMode::Manual
        );
        assert_eq!(
            start_mode(AutoRecordMode::Automatic, &meet(None)),
            AutoRecordMode::Automatic
        );
    }

    #[test]
    fn titles_prefer_the_calendar_then_the_tab_then_the_app() {
        let mut settings = lokalbot_core::Settings::default();
        let planning = event("Sprint planning");
        assert_eq!(
            title(&settings, &meet(Some("Weekly sync")), Some(&planning)),
            "Sprint planning"
        );
        settings.use_calendar_titles = false;
        assert_eq!(
            title(&settings, &meet(Some("Weekly sync")), Some(&planning)),
            "Weekly sync"
        );
        assert_eq!(title(&settings, &meet(None), None), "Google Meet meeting");
    }

    #[test]
    fn the_hint_is_empty_while_calendar_detection_is_off() {
        let mut settings = lokalbot_core::Settings {
            require_calendar_for_browser: true,
            ..Default::default()
        };
        let planning = event("Sprint planning");
        assert_eq!(hint(&settings, Some(&planning)), CalendarHint::default());
        settings.calendar_detection_enabled = true;
        let backed = hint(&settings, Some(&planning));
        assert!(backed.active && backed.require_for_browser);
        assert_eq!(backed.meeting_url.as_deref(), Some("https://zoom.us/j/1"));
        assert_eq!(backed.grace, Some(policy::CALENDAR_BACKED_GRACE));
        assert!(!hint(&settings, None).active);
    }
}
