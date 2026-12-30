use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::{AnyWindowHandle, App, Entity, Global, SharedString};
use parking_lot::Mutex;

use lokalbot_core::settings::DictationTriggerMode;
use lokalbot_engine::{Command, DictationCommand, SelectionCommand};
use lokalbot_platform::chord::ChordAction;
use lokalbot_platform::shortcuts::{GlobalShortcuts, Shortcut, ShortcutError, ShortcutEvent};
use lokalbot_platform::tray::{
    self, Tray, TrayEvent, TrayMenuState, TrayUpdate, TrayUpdateAction, item_ids,
};
use lokalbot_platform::{IpcCommand, IpcServer};

use crate::state::{AppData, AppEvent, DictationPhase, MeetingTab, SettingsCategory};

const DICTATION_ID: &str = "dictation";
const QUICK_RECALL_ID: &str = "quick-recall";
const SHADOW_ID: &str = "shadow-local";
const SHADOW_KEY: &str = "Ctrl+Alt+J";
const SELECTION_ACTIONS_ID: &str = "selection-actions";
const AUTOCOMPLETE_FORCE_ID: &str = "autocomplete-force";
const DICTATION_CANCEL_ID: &str = "dictation-cancel";
const DICTATION_CANCEL_HELD_ID: &str = "dictation-cancel-held";
const TAP_THRESHOLD: Duration = Duration::from_millis(300);

enum DesktopEvent {
    Tray(TrayEvent),
    Shortcut(ShortcutEvent),
    Ipc(IpcCommand),
    RecordDetected {
        call_id: uuid::Uuid,
        title: String,
    },
    StopFromReminder(uuid::Uuid),
    ShowUpdate,
    ShortcutsApplied(Vec<ShortcutOutcome>),
    ShortcutsUnavailable,
    #[cfg(any(target_os = "linux", windows))]
    Terminate,
}

pub struct ShortcutOutcome {
    id: &'static str,
    shortcut: Shortcut,
    refusal: Option<Refusal>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Rule,
    Taken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RefusalAnswer {
    Leave,
    Restore(String),
    TurnOff,
}

pub fn refusal_answer(refusal: Refusal, refused: &str, working: Option<&str>) -> RefusalAnswer {
    match (refusal, working) {
        (Refusal::Rule, _) => RefusalAnswer::Leave,
        (Refusal::Taken, Some(working)) if working != refused => {
            RefusalAnswer::Restore(working.to_string())
        }
        (Refusal::Taken, _) => RefusalAnswer::TurnOff,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WantedShortcuts {
    dictation: Option<Shortcut>,
    quick_recall: Option<Shortcut>,
    shadow: Option<Shortcut>,
    selection_actions: Option<Shortcut>,
    autocomplete_force: Option<Shortcut>,
    mode: DictationTriggerMode,
    paused: bool,
}

#[derive(Default)]
struct ShortcutSyncs {
    calls: u64,
    registered: Option<WantedShortcuts>,
}

impl ShortcutSyncs {
    fn request(&mut self, wanted: WantedShortcuts) -> Option<u64> {
        self.calls += 1;
        (self.registered != Some(wanted)).then_some(self.calls)
    }

    fn begin(&mut self, number: u64) -> bool {
        if self.calls != number {
            return false;
        }
        self.registered = None;
        true
    }

    fn finish(&mut self, number: u64, wanted: WantedShortcuts, accepted: bool) {
        if self.calls == number && accepted {
            self.registered = Some(wanted);
        }
    }
}

struct ReminderNotification<H> {
    generation: u64,
    handle: Option<H>,
}

impl<H> Default for ReminderNotification<H> {
    fn default() -> Self {
        Self {
            generation: 0,
            handle: None,
        }
    }
}

impl<H> ReminderNotification<H> {
    fn begin(&mut self) -> (u64, Option<H>) {
        self.generation = self.generation.wrapping_add(1);
        (self.generation, self.handle.take())
    }

    fn finish(&mut self, generation: u64, handle: H) -> Option<H> {
        if self.generation == generation {
            self.handle.replace(handle)
        } else {
            Some(handle)
        }
    }

    fn dismiss(&mut self) -> Option<H> {
        self.generation = self.generation.wrapping_add(1);
        self.handle.take()
    }
}

pub struct Desktop {
    tray: Option<Tray>,
    tray_state: Mutex<Option<TrayMenuState>>,
    shortcuts: Arc<Mutex<Option<GlobalShortcuts>>>,
    shortcut_syncs: Arc<Mutex<ShortcutSyncs>>,
    _ipc: Option<IpcServer>,
    sender: smol::channel::Sender<DesktopEvent>,
    dictation_pressed_at: Mutex<Option<Instant>>,
    dictation_cancel_keys: Arc<AtomicBool>,
    pub main_window: Mutex<Option<AnyWindowHandle>>,
    working_shortcuts: Mutex<std::collections::HashMap<&'static str, String>>,
    reported_shortcuts: Mutex<std::collections::HashMap<&'static str, String>>,
    speech_reminder: Arc<Mutex<ReminderNotification<lokalbot_platform::NotificationHandle>>>,
}

impl Desktop {
    pub fn has_tray(&self) -> bool {
        self.tray.is_some()
    }

    pub fn shortcuts_ready(&self) -> bool {
        self.shortcuts.lock().is_some()
    }

    pub fn main_window_is_set(&self) -> bool {
        self.main_window.lock().is_some()
    }
}

pub struct DesktopHandle(pub Arc<Desktop>);

impl Global for DesktopHandle {}

pub fn desktop(cx: &App) -> Option<Arc<Desktop>> {
    cx.try_global::<DesktopHandle>().map(|d| d.0.clone())
}

pub fn start(data: &Entity<AppData>, root: &Path, cx: &mut App) {
    let (sender, receiver) = smol::channel::unbounded::<DesktopEvent>();

    let tray = {
        let tx = sender.clone();
        match tray_icon_rgba() {
            Some(icon) => match Tray::new(
                icon,
                "LokalBot",
                tray::standard_items(&{
                    let state = data.read(cx);
                    crate::tray_status::menu_state(
                        state,
                        state.recording_meters.read(cx),
                        &state.dictation_live.read(cx).hud,
                        chrono::Utc::now(),
                        tray_update(cx),
                        0,
                    )
                }),
                if cfg!(windows) {
                    crate::tray_status::glyph_pixels()
                } else {
                    Vec::new()
                },
                Box::new(move |event| {
                    let _ = tx.send_blocking(DesktopEvent::Tray(event));
                }),
            ) {
                Ok(tray) => Some(tray),
                Err(err) => {
                    log::warn!("no tray icon: {err:#}");
                    None
                }
            },
            None => None,
        }
    };

    let ipc = {
        let tx = sender.clone();
        match lokalbot_platform::listen(root, move |command| {
            let _ = tx.send_blocking(DesktopEvent::Ipc(command));
        }) {
            Ok(server) => Some(server),
            Err(err) => {
                log::warn!("commands from other lokalbot processes are unavailable: {err}");
                None
            }
        }
    };

    let desktop = Arc::new(Desktop {
        tray,
        tray_state: Mutex::new(None),
        shortcuts: Arc::new(Mutex::new(None)),
        shortcut_syncs: Arc::new(Mutex::new(ShortcutSyncs::default())),
        _ipc: ipc,
        sender: sender.clone(),
        dictation_pressed_at: Mutex::new(None),
        dictation_cancel_keys: Arc::new(AtomicBool::new(false)),
        main_window: Mutex::new(None),
        working_shortcuts: Mutex::new(Default::default()),
        reported_shortcuts: Mutex::new(Default::default()),
        speech_reminder: Arc::new(Mutex::new(ReminderNotification::default())),
    });
    cx.set_global(DesktopHandle(desktop.clone()));

    #[cfg(target_os = "linux")]
    {
        let tx = sender.clone();
        lokalbot_platform::session::on_termination(move || {
            let _ = tx.send_blocking(DesktopEvent::Terminate);
        });
    }

    #[cfg(windows)]
    {
        windows_shutdown::register(sender.clone());
    }

    {
        let shortcuts = desktop.shortcuts.clone();
        let tx = sender;
        std::thread::spawn(move || {
            let handler_tx = tx.clone();
            match GlobalShortcuts::new(move |event| {
                let _ = handler_tx.send_blocking(DesktopEvent::Shortcut(event));
            }) {
                Ok(manager) => *shortcuts.lock() = Some(manager),
                Err(err) => log::warn!("global shortcuts are unavailable: {err}"),
            }
        });
    }
    sync_shortcuts_later(cx);

    let data = data.clone();
    cx.spawn(async move |cx| {
        while let Ok(event) = receiver.recv().await {
            cx.update(|cx| handle(&data, event, cx));
        }
    })
    .detach();

    let data_for_tray = AppData::global(cx);
    cx.spawn(async move |cx| {
        loop {
            smol::Timer::after(Duration::from_secs(1)).await;
            cx.update(|cx| refresh_tray(&data_for_tray, false, cx));
        }
    })
    .detach();
}

fn tray_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let png = include_bytes!("../../../packaging/icons/lokalbot-32.png");
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let (width, height) = image.dimensions();
    Some((image.into_raw(), width, height))
}

fn tray_update(cx: &App) -> Option<TrayUpdate> {
    let updates = crate::updates::global(cx)?;
    let updates = updates.read(cx);
    let release = updates.status.release()?;
    Some(TrayUpdate {
        version: release.version.to_string(),
        action: match updates.route(release) {
            crate::updates::Route::Install => TrayUpdateAction::Install,
            crate::updates::Route::Download => TrayUpdateAction::Download,
            crate::updates::Route::PackageManager => TrayUpdateAction::Show,
        },
        busy: updates.status.busy(),
    })
}

fn refresh_tray(data: &Entity<AppData>, opening: bool, cx: &mut App) {
    let Some(desktop) = desktop(cx) else { return };
    let Some(tray) = desktop.tray.as_ref() else {
        return;
    };
    let approvals =
        crate::control::global(cx).map_or(0, |host| host.read(cx).approvals.pending.len());
    let state = {
        let data = data.read(cx);
        crate::tray_status::menu_state(
            data,
            data.recording_meters.read(cx),
            &data.dictation_live.read(cx).hud,
            chrono::Utc::now(),
            tray_update(cx),
            approvals,
        )
    };
    let mut last = desktop.tray_state.lock();
    if !opening && last.as_ref() == Some(&state) {
        return;
    }
    let _ = tray.set_items(tray::standard_items(&state));
    if last
        .as_ref()
        .is_none_or(|last| last.icon_state() != state.icon_state())
    {
        let _ = tray.set_icon_state(state.icon_state());
    }
    *last = Some(state);
}

pub fn sync_shortcuts_later(cx: &mut App) {
    let Some(desktop) = desktop(cx) else { return };
    let data = AppData::global(cx);
    let data = data.read(cx);
    let paused = data.shortcut_recording;
    let dictation = (data.settings.dictation_enabled && !paused)
        .then(|| Shortcut::parse(&data.settings.dictation_shortcut).ok())
        .flatten();
    let quick_recall = (data.settings.quick_recall_enabled && !paused)
        .then(|| Shortcut::parse(&data.settings.quick_recall_shortcut).ok())
        .flatten();
    let selection_actions = (data.settings.selection_actions_enabled && !paused)
        .then(|| Shortcut::parse(&data.settings.selection_actions_shortcut).ok())
        .flatten();
    let shadow = (data.settings.shadow_local_enabled
        && !paused
        && !lokalbot_platform::session::is_wayland())
    .then(|| Shortcut::parse(SHADOW_KEY).ok())
    .flatten();
    let autocomplete_force = (data.settings.cotyping_force_activate_enabled && !paused)
        .then(|| Shortcut::parse(&data.settings.cotyping_force_activate_shortcut).ok())
        .flatten();
    let breaks_a_rule = [
        dictation.as_ref().and_then(|s| s.dictation_problem(None)),
        quick_recall
            .as_ref()
            .and_then(|s| s.quick_recall_problem(dictation.as_ref())),
        selection_actions
            .as_ref()
            .and_then(|s| s.selection_actions_problem(dictation.as_ref(), quick_recall.as_ref())),
        shadow.as_ref().and_then(|s| {
            s.selection_actions_problem(dictation.as_ref(), quick_recall.as_ref())
                .or_else(|| {
                    (Some(*s) == selection_actions)
                        .then_some(lokalbot_platform::ShortcutProblem::UsedBySelectionActions)
                })
        }),
        autocomplete_force
            .as_ref()
            .and_then(|s| s.selection_actions_problem(dictation.as_ref(), quick_recall.as_ref())),
    ];
    let mode = data.settings.dictation_trigger_mode;
    let shortcuts = desktop.shortcuts.clone();
    let active = desktop.dictation_cancel_keys.clone();
    let sender = desktop.sender.clone();
    let syncs = desktop.shortcut_syncs.clone();
    let wanted = WantedShortcuts {
        dictation,
        quick_recall,
        selection_actions,
        shadow,
        autocomplete_force,
        mode,
        paused,
    };
    let Some(sync) = syncs.lock().request(wanted) else {
        return;
    };
    std::thread::spawn(move || {
        for _ in 0..50 {
            if shortcuts.lock().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let mut guard = shortcuts.lock();
        if !syncs.lock().begin(sync) {
            return;
        }
        let Some(manager) = guard.as_mut() else {
            let _ = sender.send_blocking(DesktopEvent::ShortcutsUnavailable);
            return;
        };
        let mut outcomes = Vec::new();
        for ((id, shortcut), problem) in [
            (DICTATION_ID, dictation),
            (QUICK_RECALL_ID, quick_recall),
            (SELECTION_ACTIONS_ID, selection_actions),
            (SHADOW_ID, shadow),
            (AUTOCOMPLETE_FORCE_ID, autocomplete_force),
        ]
        .into_iter()
        .zip(breaks_a_rule)
        {
            let _ = manager.unregister(id);
            let Some(shortcut) = shortcut else { continue };
            let result = match problem {
                Some(problem) => Err(ShortcutError::Invalid(problem)),
                None if shortcut.is_modifier_only() => {
                    manager.register_chord(id, &shortcut, mode, active.clone())
                }
                None => manager.register(id, &shortcut),
            };
            let refusal = result.err().map(|err| {
                log::warn!(
                    "could not register the {id} shortcut {}: {err}",
                    shortcut.label()
                );
                match err {
                    ShortcutError::Invalid(_) => Refusal::Rule,
                    _ => Refusal::Taken,
                }
            });
            outcomes.push(ShortcutOutcome {
                id,
                shortcut,
                refusal,
            });
        }
        let accepted = outcomes.iter().all(|outcome| outcome.refusal.is_none());
        syncs.lock().finish(sync, wanted, accepted);
        if !paused {
            let _ = sender.send_blocking(DesktopEvent::ShortcutsApplied(outcomes));
        }
    });
}

fn shortcuts_applied(data: &Entity<AppData>, outcomes: Vec<ShortcutOutcome>, cx: &mut App) {
    use lokalbot_platform::shortcuts as messages;
    let Some(desktop) = desktop(cx) else { return };
    let mut dictation_inactive = false;
    let mut said = Vec::new();
    let mut answers = Vec::new();
    for outcome in &outcomes {
        let text = outcome.shortcut.label();
        let Some(refusal) = outcome.refusal else {
            desktop
                .working_shortcuts
                .lock()
                .insert(outcome.id, text.clone());
            desktop.reported_shortcuts.lock().remove(outcome.id);
            continue;
        };
        let message = match outcome.id {
            DICTATION_ID => {
                dictation_inactive = true;
                messages::dictation_registration_failed_message(&outcome.shortcut)
            }
            QUICK_RECALL_ID => messages::ask_registration_failed_message(&outcome.shortcut),
            SHADOW_ID => format!("{} · Ctrl+Alt+J", lokalbot_i18n::tr("Shortcut unavailable")),
            _ => messages::selection_actions_registration_failed_message(&outcome.shortcut),
        };
        if desktop
            .reported_shortcuts
            .lock()
            .insert(outcome.id, text.clone())
            != Some(text.clone())
        {
            said.push(message);
        }
        if outcome.id == SHADOW_ID {
            answers.push((SHADOW_ID, RefusalAnswer::TurnOff));
        } else if outcome.id != DICTATION_ID {
            let working = desktop.working_shortcuts.lock().get(outcome.id).cloned();
            answers.push((
                outcome.id,
                refusal_answer(refusal, &text, working.as_deref()),
            ));
        }
    }
    data.update(cx, |data, cx| {
        data.set_dictation_shortcut_inactive(dictation_inactive, cx);
        for message in said {
            data.show_error(message, cx);
        }
        for (id, answer) in answers {
            match answer {
                RefusalAnswer::Leave => {}
                RefusalAnswer::Restore(previous) => data.update_settings(
                    |s| match id {
                        QUICK_RECALL_ID => s.quick_recall_shortcut = previous,
                        AUTOCOMPLETE_FORCE_ID => s.cotyping_force_activate_shortcut = previous,
                        _ => s.selection_actions_shortcut = previous,
                    },
                    cx,
                ),
                RefusalAnswer::TurnOff => data.update_settings(
                    |s| match id {
                        QUICK_RECALL_ID => s.quick_recall_enabled = false,
                        AUTOCOMPLETE_FORCE_ID => s.cotyping_force_activate_enabled = false,
                        SHADOW_ID => s.shadow_local_enabled = false,
                        _ => s.selection_actions_enabled = false,
                    },
                    cx,
                ),
            }
        }
        data.mark_settings_ui_changed();
        cx.notify();
    });
}

pub fn sync_dictation_cancel_keys(cx: &mut App) {
    let Some(desktop) = desktop(cx) else { return };
    let data = AppData::global(cx);
    let data = data.read(cx);
    let wanted = !lokalbot_platform::session::is_wayland()
        && (crate::windows::shadow::active(cx)
            || matches!(
                data.dictation_phase,
                DictationPhase::Starting | DictationPhase::Listening
            ));
    if desktop.dictation_cancel_keys.swap(wanted, Ordering::SeqCst) == wanted {
        return;
    }
    let held = Shortcut::parse(&data.settings.dictation_shortcut)
        .ok()
        .map(|shortcut| shortcut.cancel_key());
    let flag = desktop.dictation_cancel_keys.clone();
    let shortcuts = desktop.shortcuts.clone();
    std::thread::spawn(move || {
        let mut guard = shortcuts.lock();
        let Some(manager) = guard.as_mut() else {
            return;
        };
        if flag.load(Ordering::SeqCst) {
            let plain = Shortcut::parse("Esc").ok();
            for (id, key) in [
                (DICTATION_CANCEL_ID, plain),
                (
                    DICTATION_CANCEL_HELD_ID,
                    held.filter(|key| Some(*key) != plain),
                ),
            ] {
                if let Some(key) = key
                    && let Err(err) = manager.register(id, &key)
                {
                    log::debug!("could not take {} to cancel dictation: {err}", key.label());
                }
            }
        } else {
            let _ = manager.unregister(DICTATION_CANCEL_ID);
            let _ = manager.unregister(DICTATION_CANCEL_HELD_ID);
        }
    });
}

pub fn invoke_selection_actions(data: &Entity<AppData>, cx: &mut App) {
    if data.read(cx).settings.selection_actions_enabled {
        crate::bridge::send(Command::Selection(SelectionCommand::Invoke), cx);
    } else {
        data.update(cx, |data, cx| data.open_settings(SettingsCategory::Ask, cx));
    }
}

fn handle(data: &Entity<AppData>, event: DesktopEvent, cx: &mut App) {
    match event {
        DesktopEvent::Tray(TrayEvent::Activated) => show_main_window(cx),
        DesktopEvent::Tray(TrayEvent::MenuOpening) => refresh_tray(data, true, cx),
        DesktopEvent::Tray(TrayEvent::Item(id)) => match id.as_str() {
            item_ids::RECORD => crate::bridge::send(
                Command::StartRecording {
                    follow_current_call: true,
                    title: None,
                    app_name: None,
                },
                cx,
            ),
            item_ids::STOP_RECORDING => crate::bridge::send(Command::StopRecording, cx),
            item_ids::COPY_LAST_DICTATION => {
                crate::bridge::send(Command::Dictation(DictationCommand::CopyRecent(None)), cx)
            }
            item_ids::ASK => crate::windows::quick_recall::open(cx),
            item_ids::OPEN => show_main_window(cx),
            item_ids::SETTINGS => data.update(cx, |data, cx| {
                let category = data.settings_category;
                data.open_settings(category, cx)
            }),
            item_ids::LIVE_TRANSCRIPT => {
                show_main_window(cx);
                data.update(cx, |data, cx| {
                    if let Some(meeting) = data.recording.meeting().cloned() {
                        data.open_meeting(meeting.id, MeetingTab::Summary, None, cx);
                    }
                });
            }
            item_ids::DICTATION_BUTTON => {
                crate::bridge::send(Command::Dictation(DictationCommand::ToggleFromMenu), cx)
            }
            item_ids::AUTOCOMPLETE_ENABLED => data.update(cx, |data, cx| {
                data.update_settings(|s| s.cotyping_enabled = !s.cotyping_enabled, cx)
            }),
            item_ids::APPROVALS => crate::windows::settings_approval::open(cx),
            item_ids::DISMISS_ERROR => data.update(cx, |data, cx| data.dismiss_toast(cx)),
            item_ids::PAUSE_DAY_MEMORY | item_ids::RESUME_DAY_MEMORY => {
                let paused = id == item_ids::PAUSE_DAY_MEMORY;
                data.update(cx, |data, cx| {
                    data.set_day_memory_paused(paused, cx);
                });
                crate::bridge::send(Command::SetDayMemoryPaused(paused), cx);
            }
            item_ids::CAPTURE_SCREEN => crate::bridge::send(Command::CaptureScreenNow, cx),
            item_ids::INSTALL_UPDATE => {
                if let Some(updates) = crate::updates::global(cx) {
                    updates.update(cx, |updates, cx| updates.install(cx));
                }
            }
            item_ids::DOWNLOAD_UPDATE => crate::updates::open_release_page(cx),
            item_ids::SHOW_UPDATE => data.update(cx, |data, cx| {
                data.open_settings(SettingsCategory::General, cx)
            }),
            item_ids::QUIT => crate::quit::request(cx),
            other if other.starts_with(item_ids::JOIN_PREFIX) => {
                let id = other
                    .strip_prefix(item_ids::JOIN_PREFIX)
                    .unwrap_or_default();
                if let Some(url) = calendar_event(data, id, cx).and_then(|e| e.meeting_url) {
                    cx.open_url(&url);
                }
            }
            other if other.starts_with(item_ids::RECORD_EVENT_PREFIX) => {
                let id = other
                    .strip_prefix(item_ids::RECORD_EVENT_PREFIX)
                    .unwrap_or_default();
                if let Some(event) = calendar_event(data, id, cx) {
                    data.update(cx, |data, cx| {
                        data.request(AppEvent::RecordCalendarEvent(Box::new(event)), cx)
                    });
                }
            }
            other if other.starts_with(item_ids::DICTATION_PREFIX) => {
                let id = other
                    .strip_prefix(item_ids::DICTATION_PREFIX)
                    .and_then(|id| uuid::Uuid::parse_str(id).ok());
                crate::bridge::send(Command::Dictation(DictationCommand::CopyRecent(id)), cx)
            }
            other => match other
                .strip_prefix(item_ids::MEETING_PREFIX)
                .and_then(|id| uuid::Uuid::parse_str(id).ok())
            {
                Some(id) => {
                    show_main_window(cx);
                    data.update(cx, |data, cx| {
                        data.open_meeting(id, MeetingTab::Summary, None, cx)
                    });
                }
                None => log::debug!("unknown tray item {other}"),
            },
        },
        DesktopEvent::Shortcut(event) => match event.id.as_str() {
            QUICK_RECALL_ID if event.pressed => crate::windows::quick_recall::open(cx),
            SHADOW_ID => crate::windows::shadow::shortcut(event.pressed, cx),
            SELECTION_ACTIONS_ID if event.pressed => invoke_selection_actions(data, cx),
            AUTOCOMPLETE_FORCE_ID if event.pressed => {
                if let Some(autocomplete) = crate::autocomplete::global(cx) {
                    autocomplete.update(cx, |autocomplete, cx| autocomplete.force_activate(cx));
                }
            }
            DICTATION_CANCEL_ID | DICTATION_CANCEL_HELD_ID if event.pressed => {
                crate::windows::shadow::stop(cx);
                crate::bridge::send(Command::Dictation(DictationCommand::Cancel), cx)
            }
            DICTATION_ID => match event.chord {
                Some(action) => crate::bridge::send(
                    Command::Dictation(match action {
                        ChordAction::Start => DictationCommand::Start,
                        ChordAction::Stop => DictationCommand::Stop,
                        ChordAction::Toggle => DictationCommand::Toggle,
                        ChordAction::Cancel => DictationCommand::Cancel,
                    }),
                    cx,
                ),
                None => dictation_shortcut(data, event.pressed, cx),
            },
            _ => {}
        },
        DesktopEvent::Ipc(command) => match command {
            IpcCommand::Show => show_main_window(cx),
            IpcCommand::QuickRecall => crate::windows::quick_recall::open(cx),
            IpcCommand::SelectionActions => invoke_selection_actions(data, cx),
            IpcCommand::ToggleRecording => data.update(cx, |data, cx| data.toggle_recording(cx)),
            IpcCommand::StartDictation => {
                crate::bridge::send(Command::Dictation(DictationCommand::Start), cx)
            }
            IpcCommand::StopDictation => {
                crate::bridge::send(Command::Dictation(DictationCommand::Stop), cx)
            }
            IpcCommand::ToggleDictation => {
                crate::bridge::send(Command::Dictation(DictationCommand::Toggle), cx)
            }
            IpcCommand::InstallUpdate => {
                if let Some(updates) = crate::updates::global(cx) {
                    updates.update(cx, |updates, cx| updates.install_from_command(cx));
                }
            }
            IpcCommand::OpenMeeting(id) => {
                show_main_window(cx);
                if let Ok(id) = uuid::Uuid::parse_str(&id) {
                    data.update(cx, |data, cx| {
                        data.open_meeting(id, MeetingTab::Summary, None, cx)
                    });
                }
            }
        },
        DesktopEvent::RecordDetected { call_id, title } => {
            crate::bridge::send(Command::AcceptDetectedRecording { call_id, title }, cx)
        }
        DesktopEvent::StopFromReminder(id) => {
            crate::bridge::send(Command::StopRecordingFromReminder(id), cx)
        }
        DesktopEvent::ShowUpdate => data.update(cx, |data, cx| {
            data.open_settings(SettingsCategory::General, cx)
        }),
        DesktopEvent::ShortcutsApplied(outcomes) => shortcuts_applied(data, outcomes, cx),
        DesktopEvent::ShortcutsUnavailable => data.update(cx, |data, cx| {
            let inactive = data.settings.dictation_enabled;
            data.set_dictation_shortcut_inactive(inactive, cx);
            data.mark_settings_ui_changed();
            cx.notify();
        }),
        #[cfg(any(target_os = "linux", windows))]
        DesktopEvent::Terminate => {
            data.read(cx).flush_settings();
            crate::quit::mark_settings_flushed();
            crate::quit::request(cx);
        }
    }
}

fn calendar_event(
    data: &Entity<AppData>,
    external_id: &str,
    cx: &App,
) -> Option<lokalbot_core::calendar::CalendarEvent> {
    data.read(cx)
        .calendar
        .events
        .iter()
        .find(|event| event.external_id == external_id)
        .cloned()
}

fn dictation_shortcut(data: &Entity<AppData>, pressed: bool, cx: &mut App) {
    let Some(desktop) = desktop(cx) else { return };
    let mode = data.read(cx).settings.dictation_trigger_mode;
    let command = match (mode, pressed) {
        (DictationTriggerMode::PushToTalk, true) => Some(DictationCommand::Start),
        (DictationTriggerMode::PushToTalk, false) => Some(DictationCommand::Stop),
        (DictationTriggerMode::Toggle, true) => Some(DictationCommand::Toggle),
        (DictationTriggerMode::Toggle, false) => None,
        (DictationTriggerMode::TapOrHold, true) => {
            *desktop.dictation_pressed_at.lock() = Some(Instant::now());
            Some(DictationCommand::Toggle)
        }
        (DictationTriggerMode::TapOrHold, false) => {
            let held = desktop
                .dictation_pressed_at
                .lock()
                .take()
                .map(|at| at.elapsed());
            held.filter(|held| *held >= TAP_THRESHOLD)
                .map(|_| DictationCommand::Stop)
        }
    };
    if let Some(command) = command {
        crate::bridge::send(Command::Dictation(command), cx);
    }
}

pub fn show_main_window(cx: &mut App) {
    let existing = desktop(cx).and_then(|d| *d.main_window.lock());
    if let Some(handle) = existing
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    crate::open_main_window(AppData::global(cx), cx);
}

fn detected_action(action: &str, call_id: uuid::Uuid, title: &str) -> Option<DesktopEvent> {
    match action {
        "record" | "default" => Some(DesktopEvent::RecordDetected {
            call_id,
            title: title.to_string(),
        }),
        _ => None,
    }
}

pub fn notify_meeting_detected(call_id: uuid::Uuid, title: String, cx: &mut App) {
    let Some(desktop) = desktop(cx) else { return };
    let tx = desktop.sender.clone();
    std::thread::spawn(move || {
        let body = lokalbot_i18n::format("Record {title}?", &[("title", title.to_string())]);
        let callback_title = title.clone();
        let result = lokalbot_platform::notify::notify_with_timeout(
            lokalbot_i18n::tr("Meeting detected"),
            &body,
            &[
                ("record", lokalbot_i18n::tr("Record")),
                ("ignore", lokalbot_i18n::tr("Ignore")),
            ],
            Some(Box::new(move |action| {
                if let Some(event) = detected_action(&action, call_id, &callback_title) {
                    let _ = tx.send_blocking(event);
                }
            })),
            Some(lokalbot_platform::notify::MEETING_PROMPT_LIFETIME),
        );
        if let Err(err) = result {
            log::warn!(
                "{}: {err:#}",
                lokalbot_platform::notify::notifications_unavailable_message(&title)
            );
        }
    });
}

fn reminder_action(action: &str, id: uuid::Uuid) -> Option<DesktopEvent> {
    match action {
        "stop" => Some(DesktopEvent::StopFromReminder(id)),
        "default" => Some(DesktopEvent::Ipc(IpcCommand::Show)),
        _ => None,
    }
}

pub fn notify_recording_reminder(id: uuid::Uuid, cx: &mut App) {
    let Some(desktop) = desktop(cx) else { return };
    let tx = desktop.sender.clone();
    let reminder = desktop.speech_reminder.clone();
    let (generation, previous) = reminder.lock().begin();
    std::thread::spawn(move || {
        if let Some(previous) = previous {
            previous.close();
        }
        match lokalbot_platform::notify::notify_persistent(
            lokalbot_i18n::tr("Recording in progress"),
            lokalbot_i18n::tr("No speech detected"),
            &[("stop", lokalbot_i18n::tr("Stop recording"))],
            Some(Box::new(move |action| {
                if let Some(event) = reminder_action(&action, id) {
                    let _ = tx.send_blocking(event);
                }
            })),
        ) {
            Ok(handle) => {
                let stale = reminder.lock().finish(generation, handle);
                if let Some(stale) = stale {
                    stale.close();
                }
            }
            Err(err) => {
                log::warn!("recording reminder notification failed: {err:#}");
            }
        }
    });
}

pub fn dismiss_recording_reminder(cx: &mut App) {
    let Some(desktop) = desktop(cx) else { return };
    let handle = desktop.speech_reminder.lock().dismiss();
    if let Some(handle) = handle {
        std::thread::spawn(move || handle.close());
    }
}

pub fn notify_recording_saved(saved: lokalbot_engine::RecordingSaved) {
    std::thread::spawn(move || {
        if let Err(err) = lokalbot_platform::notify(
            lokalbot_i18n::tr("Recording saved"),
            &saved.body(),
            &[],
            None,
        ) {
            log::debug!("recording-saved notification failed: {err:#}");
        }
    });
}

pub fn notify_capture_needs_attention(message: String) {
    std::thread::spawn(move || {
        if let Err(err) = lokalbot_platform::notify(
            lokalbot_i18n::tr("Recording needs attention"),
            lokalbot_i18n::tr(&message),
            &[],
            None,
        ) {
            log::debug!("capture warning notification failed: {err:#}");
        }
    });
}

pub fn notify_update_available(version: String, body: SharedString, cx: &mut App) {
    let Some(desktop) = desktop(cx) else { return };
    let tx = desktop.sender.clone();
    std::thread::spawn(move || {
        let title =
            lokalbot_i18n::format("LokalBot {version} is available", &[("version", version)]);
        let result = lokalbot_platform::notify(
            &title,
            &body,
            &[],
            Some(Box::new(move |action| {
                if action == "default" {
                    let _ = tx.send_blocking(DesktopEvent::ShowUpdate);
                }
            })),
        );
        if let Err(err) = result {
            log::debug!("update notification failed: {err:#}");
        }
    });
}

#[cfg(any(windows, test))]
fn windows_ctrl_action(ctrl_type: u32) -> Option<bool> {
    match ctrl_type {
        0 | 1 => Some(false),
        2 | 5 | 6 => Some(true),
        _ => None,
    }
}

#[cfg(any(windows, test))]
const WM_QUERYENDSESSION: u32 = 0x0011;
#[cfg(any(windows, test))]
const WM_ENDSESSION: u32 = 0x0016;

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WindowsSessionAction {
    result: isize,
    terminate: bool,
    flush: bool,
}

#[cfg(any(windows, test))]
fn windows_session_action(msg: u32, wparam: usize) -> Option<WindowsSessionAction> {
    match msg {
        WM_QUERYENDSESSION => Some(WindowsSessionAction {
            result: 1,
            terminate: false,
            flush: false,
        }),
        WM_ENDSESSION => Some(WindowsSessionAction {
            result: 0,
            terminate: wparam != 0,
            flush: wparam != 0,
        }),
        _ => None,
    }
}

#[cfg(any(windows, test))]
fn dispatch_windows_session_message(
    msg: u32,
    wparam: usize,
    on_terminate: impl FnOnce(),
    on_flush: impl FnOnce(),
) -> Option<isize> {
    let action = windows_session_action(msg, wparam)?;
    if action.terminate {
        on_terminate();
    }
    if action.flush {
        on_flush();
    }
    Some(action.result)
}

#[cfg(windows)]
mod windows_shutdown {
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use std::time::Duration;

    use parking_lot::Mutex;

    use super::{DesktopEvent, dispatch_windows_session_message, windows_ctrl_action};

    const WS_OVERLAPPED: u32 = 0x0000_0000;
    const WINDOWS_SHUTDOWN_WAIT: Duration = Duration::from_secs(4);

    type Hwnd = *mut c_void;
    type Hinstance = *mut c_void;
    type WndProc = unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: Point,
        lprivate: u32,
    }

    #[repr(C)]
    struct WndClassW {
        style: u32,
        lpfn_wnd_proc: Option<WndProc>,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: Hinstance,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetConsoleCtrlHandler(
            handler: Option<unsafe extern "system" fn(u32) -> i32>,
            add: i32,
        ) -> i32;
        fn GetModuleHandleW(module_name: *const u16) -> Hinstance;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassW(wnd_class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Hwnd,
            menu: *mut c_void,
            instance: Hinstance,
            param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min_filter: u32, max_filter: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
    }

    static SENDER: OnceLock<Mutex<Option<smol::channel::Sender<DesktopEvent>>>> = OnceLock::new();
    static REGISTERED: OnceLock<()> = OnceLock::new();

    fn notify_terminate() {
        if let Some(slot) = SENDER.get()
            && let Some(tx) = slot.lock().as_ref()
        {
            let _ = tx.try_send(DesktopEvent::Terminate);
        }
    }

    unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> i32 {
        let Some(sync_flush) = windows_ctrl_action(ctrl_type) else {
            return 0;
        };
        notify_terminate();
        if sync_flush {
            crate::quit::flush_on_system_shutdown(WINDOWS_SHUTDOWN_WAIT);
        }
        1
    }

    unsafe extern "system" fn shutdown_wnd_proc(
        hwnd: Hwnd,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        if let Some(result) =
            dispatch_windows_session_message(msg, wparam, notify_terminate, || {
                crate::quit::flush_on_system_shutdown(WINDOWS_SHUTDOWN_WAIT);
            })
        {
            return result;
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    fn run_message_window() {
        let class_name: Vec<u16> = "LokalBotShutdownWindow\0".encode_utf16().collect();
        let window_name: Vec<u16> = "LokalBot\0".encode_utf16().collect();
        let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        let class = WndClassW {
            style: 0,
            lpfn_wnd_proc: Some(shutdown_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: instance,
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        unsafe {
            let _ = RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                window_name.as_ptr(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null_mut(),
            );
            if hwnd.is_null() {
                log::warn!("windows shutdown listener window could not be created");
                return;
            }
            let mut msg: Msg = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    pub(super) fn register(sender: smol::channel::Sender<DesktopEvent>) {
        let slot = SENDER.get_or_init(|| Mutex::new(None));
        *slot.lock() = Some(sender);
        REGISTERED.get_or_init(|| {
            if unsafe { SetConsoleCtrlHandler(Some(console_ctrl_handler), 1) } == 0 {
                log::warn!("could not install Windows console control handler");
            }
            if let Err(err) = std::thread::Builder::new()
                .name("lokalbot-win-shutdown".into())
                .spawn(run_message_window)
            {
                log::warn!("could not start Windows shutdown listener: {err}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wanted(dictation: &str) -> WantedShortcuts {
        WantedShortcuts {
            dictation: Some(Shortcut::parse(dictation).unwrap()),
            quick_recall: None,
            selection_actions: None,
            shadow: None,
            autocomplete_force: None,
            mode: DictationTriggerMode::PushToTalk,
            paused: false,
        }
    }

    fn registered(shortcuts: WantedShortcuts) -> ShortcutSyncs {
        let mut syncs = ShortcutSyncs::default();
        let call = syncs.request(shortcuts).unwrap();
        assert!(syncs.begin(call));
        syncs.finish(call, shortcuts, true);
        syncs
    }

    #[test]
    fn reminder_requires_an_explicit_stop_action() {
        let id = uuid::Uuid::new_v4();
        assert!(matches!(
            reminder_action("default", id),
            Some(DesktopEvent::Ipc(IpcCommand::Show))
        ));
        assert!(
            matches!(reminder_action("stop", id), Some(DesktopEvent::StopFromReminder(target)) if target == id)
        );
        assert!(reminder_action("ignore", id).is_none());
    }

    #[test]
    fn reminder_notification_closes_replaced_dismissed_and_late_handles() {
        let mut tracker = ReminderNotification::default();
        let (first, previous) = tracker.begin();
        assert_eq!(previous, None);
        assert_eq!(tracker.finish(first, 1u32), None);
        assert_eq!(tracker.dismiss(), Some(1));
        assert_eq!(tracker.dismiss(), None);

        let (second, previous) = tracker.begin();
        assert_eq!(previous, None);
        assert_eq!(tracker.dismiss(), None);
        assert_eq!(tracker.finish(second, 2), Some(2));

        let (third, previous) = tracker.begin();
        assert_eq!(previous, None);
        assert_eq!(tracker.finish(third, 3), None);
        let (fourth, previous) = tracker.begin();
        assert_eq!(previous, Some(3));
        assert_eq!(tracker.finish(fourth, 4), None);
        assert_eq!(tracker.dismiss(), Some(4));
    }

    #[test]
    fn record_on_the_notification_keeps_the_call_id() {
        let id = uuid::Uuid::new_v4();
        assert!(
            matches!(detected_action("record", id, "Teams meeting"), Some(DesktopEvent::RecordDetected { call_id, title }) if call_id == id && title == "Teams meeting")
        );
        assert!(
            matches!(detected_action("default", id, "Teams meeting"), Some(DesktopEvent::RecordDetected { call_id, .. }) if call_id == id)
        );
        assert!(detected_action("ignore", id, "Teams meeting").is_none());
    }

    #[test]
    fn a_sync_that_would_change_nothing_does_not_start() {
        let space = wanted("Ctrl+Shift+Space");
        let mut syncs = registered(space);
        assert_eq!(syncs.request(space), None);
        assert_eq!(syncs.request(space), None);
        assert!(syncs.request(wanted("Ctrl+Alt+K")).is_some());
    }

    #[test]
    fn a_refused_shortcut_is_tried_again_by_the_next_sync() {
        let space = wanted("Ctrl+Shift+Space");
        let mut syncs = ShortcutSyncs::default();
        let call = syncs.request(space).unwrap();
        assert!(syncs.begin(call));
        syncs.finish(call, space, false);
        assert!(syncs.request(space).is_some());
    }

    #[test]
    fn going_back_before_a_change_registered_leaves_what_is_registered() {
        let (space, other) = (wanted("Ctrl+Shift+Space"), wanted("Ctrl+Alt+K"));
        let mut syncs = registered(space);
        let waiting = syncs.request(other).unwrap();
        assert_eq!(syncs.request(space), None);
        assert!(
            !syncs.begin(waiting),
            "the older call registered what the settings no longer ask for"
        );
    }

    #[test]
    fn going_back_while_a_change_registers_puts_the_first_back() {
        let (space, other) = (wanted("Ctrl+Shift+Space"), wanted("Ctrl+Alt+K"));
        let mut syncs = registered(space);
        let changing = syncs.request(other).unwrap();
        assert!(syncs.begin(changing));
        let back = syncs.request(space).expect("nothing would put it back");
        syncs.finish(changing, other, true);
        assert!(syncs.begin(back));
        syncs.finish(back, space, true);
        assert_eq!(syncs.request(space), None);
        assert!(syncs.request(other).is_some());
    }

    #[test]
    fn a_taken_shortcut_goes_back_to_what_worked_or_turns_off() {
        assert_eq!(
            refusal_answer(Refusal::Taken, "Ctrl+Alt+K", Some("Ctrl+Shift+Space")),
            RefusalAnswer::Restore("Ctrl+Shift+Space".into())
        );
        assert_eq!(
            refusal_answer(Refusal::Taken, "Ctrl+Alt+K", None),
            RefusalAnswer::TurnOff
        );
        assert_eq!(
            refusal_answer(Refusal::Taken, "Ctrl+Alt+K", Some("Ctrl+Alt+K")),
            RefusalAnswer::TurnOff
        );
    }

    #[test]
    fn breaking_this_platforms_rules_changes_no_settings() {
        assert_eq!(
            refusal_answer(Refusal::Rule, "Ctrl+Shift+W", Some("Ctrl+Alt+K")),
            RefusalAnswer::Leave
        );
    }

    #[test]
    fn windows_ctrl_events_classify_sync_flush_vs_graceful_interrupt() {
        assert_eq!(windows_ctrl_action(0), Some(false));
        assert_eq!(windows_ctrl_action(1), Some(false));
        assert_eq!(windows_ctrl_action(2), Some(true));
        assert_eq!(windows_ctrl_action(5), Some(true));
        assert_eq!(windows_ctrl_action(6), Some(true));
        assert_eq!(windows_ctrl_action(99), None);
    }

    #[test]
    fn windows_session_messages_only_terminate_and_flush_on_confirmed_endsession() {
        assert_eq!(
            windows_session_action(WM_QUERYENDSESSION, 0),
            Some(WindowsSessionAction {
                result: 1,
                terminate: false,
                flush: false,
            })
        );
        assert_eq!(
            windows_session_action(WM_ENDSESSION, 0),
            Some(WindowsSessionAction {
                result: 0,
                terminate: false,
                flush: false,
            })
        );
        assert_eq!(
            windows_session_action(WM_ENDSESSION, 1),
            Some(WindowsSessionAction {
                result: 0,
                terminate: true,
                flush: true,
            })
        );
        assert_eq!(windows_session_action(0x0001, 1), None);

        #[cfg(any(target_os = "linux", windows))]
        let (tx, rx) = smol::channel::unbounded::<DesktopEvent>();
        let steps = std::cell::RefCell::new(Vec::new());

        let query_result = dispatch_windows_session_message(
            WM_QUERYENDSESSION,
            0,
            || {
                steps.borrow_mut().push("terminate");
                #[cfg(any(target_os = "linux", windows))]
                let _ = tx.try_send(DesktopEvent::Terminate);
            },
            || steps.borrow_mut().push("flush"),
        );
        assert_eq!(query_result, Some(1));
        assert!(steps.borrow().is_empty());
        #[cfg(any(target_os = "linux", windows))]
        assert!(rx.try_recv().is_err());

        let canceled_result = dispatch_windows_session_message(
            WM_ENDSESSION,
            0,
            || {
                steps.borrow_mut().push("terminate");
                #[cfg(any(target_os = "linux", windows))]
                let _ = tx.try_send(DesktopEvent::Terminate);
            },
            || steps.borrow_mut().push("flush"),
        );
        assert_eq!(canceled_result, Some(0));
        assert!(steps.borrow().is_empty());
        #[cfg(any(target_os = "linux", windows))]
        assert!(rx.try_recv().is_err());

        let confirmed_result = dispatch_windows_session_message(
            WM_ENDSESSION,
            1,
            || {
                steps.borrow_mut().push("terminate");
                #[cfg(any(target_os = "linux", windows))]
                let _ = tx.try_send(DesktopEvent::Terminate);
            },
            || steps.borrow_mut().push("flush"),
        );
        assert_eq!(confirmed_result, Some(0));
        assert_eq!(*steps.borrow(), vec!["terminate", "flush"]);
        #[cfg(any(target_os = "linux", windows))]
        assert!(matches!(rx.try_recv(), Ok(DesktopEvent::Terminate)));
    }
}
