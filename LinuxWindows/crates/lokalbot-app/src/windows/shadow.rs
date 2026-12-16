mod panel;

use std::time::Duration;

use gpui_kit::{AnyWindowHandle, App, Global, WeakEntity};
use lokalbot_engine::shadow::{Display, Input, LiveStage, Options, Turn};
use lokalbot_platform::shadow::{Issue, Mode};

use crate::bridge::EngineHandle;
use crate::state::{AppData, DictationPhase};

#[derive(Default)]
struct Controller {
    generation: u64,
    turn: Option<Turn>,
    panel: Option<AnyWindowHandle>,
    review: Option<WeakEntity<panel::Panel>>,
    live: Option<WeakEntity<panel::Panel>>,
    pointer: Option<AnyWindowHandle>,
    held: bool,
}

impl Global for Controller {}

pub(crate) fn dictation_idle(phase: DictationPhase) -> bool {
    matches!(
        phase,
        DictationPhase::Idle | DictationPhase::Failed | DictationPhase::Notice
    )
}

pub(crate) fn active(cx: &App) -> bool {
    cx.try_global::<Controller>()
        .is_some_and(|state| state.turn.is_some())
}

pub(crate) fn revoke(cx: &mut App) {
    if active(cx) {
        let state = cx.default_global::<Controller>();
        state.turn = None;
        state.held = false;
        state.review = None;
        state.live = None;
        let pointer = state.pointer.take();
        state.generation += 1;
        let handle = state.panel.take();
        cx.defer(move |cx| {
            close(pointer, cx);
            close(handle, cx);
            crate::desktop::sync_dictation_cancel_keys(cx);
        });
    }
}

fn close(handle: Option<AnyWindowHandle>, cx: &mut App) {
    if let Some(handle) = handle {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

pub(crate) fn stop(cx: &mut App) {
    let state = cx.default_global::<Controller>();
    state.generation += 1;
    state.turn = None;
    state.review = None;
    state.live = None;
    let pointer = state.pointer.take();
    state.held = false;
    let handle = state.panel.take();
    close(pointer, cx);
    close(handle, cx);
    crate::desktop::sync_dictation_cancel_keys(cx);
}

fn submit(generation: u64, event: Input, cx: &mut App) {
    let state = cx.default_global::<Controller>();
    if state.generation != generation {
        return;
    }
    state.panel = None;
    state.review = None;
    if let Some(turn) = &state.turn {
        turn.send(event);
    }
}

fn meetings_allowed(data: &AppData) -> bool {
    data.settings.shadow_local_enabled
        && data.settings.shadow_control_enabled
        && data.settings.shadow_meetings_enabled
        && data.meetings_loaded
        && !data.day_memory_paused
}

pub(crate) fn shortcut(pressed: bool, cx: &mut App) {
    let state = cx.default_global::<Controller>();
    if !pressed {
        if state.held
            && let Some(turn) = &state.turn
        {
            turn.send(Input::Released);
        }
        state.held = false;
        return;
    }
    if state.held {
        return;
    }
    if state.turn.is_some() {
        if let (Some(handle), Some(view)) = (
            state.panel,
            state.review.take().and_then(|view| view.upgrade()),
        ) {
            state.held = true;
            let result = handle.update(cx, |_, window, cx| {
                view.update(cx, |panel, cx| panel.revise(window, cx))
            });
            if matches!(result, Ok(true)) {
                return;
            }
        }
        stop(cx);
        return;
    }
    state.generation += 1;
    let generation = state.generation;
    let previous = state.panel.take();
    close(previous, cx);
    let data = AppData::global(cx);
    let data = data.read(cx);
    let settings = &data.settings;
    if !settings.shadow_local_enabled
        || data.shortcut_recording
        || data.day_memory_paused
        || data.recording.is_active()
        || !dictation_idle(data.dictation_phase)
    {
        return;
    }
    let Some(engine) = cx.try_global::<EngineHandle>() else {
        return;
    };
    let mode = if settings.shadow_control_enabled {
        Mode::Control
    } else {
        Mode::Guide
    };
    let runtime = engine.0.runtime();
    let live_pair = if settings.shadow_live_enabled {
        lokalbot_ai::catalog::LivePair::select(
            settings.shadow_live_model,
            || runtime.large_live_model_ready(),
            |entry| lokalbot_ai::catalog::is_downloaded(runtime.paths(), entry),
        )
    } else {
        None
    };
    let options = Options {
        live: settings.shadow_live_enabled,
        live_pair,
        domains: settings.excluded_domain_list(),
        mode,
        runtime: runtime.clone(),
        excluded: settings.excluded_app_list(),
        speech: settings.transcription_model.clone(),
        microphone: (!settings.microphone_device.trim().is_empty())
            .then(|| settings.microphone_device.clone()),
        allow_meetings: meetings_allowed(data),
        think_model: settings.built_in_model_id.clone(),
    };
    let (tx, rx) = smol::channel::unbounded();
    let Ok(turn) = Turn::start(&engine.0, options, move |display| {
        let _ = tx.try_send(display);
    }) else {
        return;
    };
    let state = cx.default_global::<Controller>();
    state.turn = Some(turn);
    state.held = true;
    crate::desktop::sync_dictation_cancel_keys(cx);
    cx.spawn(async move |cx| {
        while let Ok(display) = rx.recv().await {
            let finished = matches!(display, Display::Finished(_));
            cx.update(|cx| present(generation, mode, display, cx));
            if finished {
                break;
            }
        }
    })
    .detach();
}

fn present(generation: u64, mode: Mode, display: Display, cx: &mut App) {
    let state = cx.default_global::<Controller>();
    if state.generation != generation {
        return;
    }
    if let Display::FindMeeting {
        token,
        title,
        yesterday,
    } = &display
    {
        let data = AppData::global(cx);
        let data = data.read(cx);
        if !meetings_allowed(data) {
            stop(cx);
            return;
        }
        if let Some(turn) = &cx.global::<Controller>().turn {
            turn.resolve_query(&data.meetings, title, *yesterday, Some(*token));
        }
        return;
    }
    if let Display::OpenSource(source) = display {
        stop(cx);
        panel::reveal_source(&source, cx);
        return;
    }
    let previous = state.panel.take();
    let pointer = state.pointer.take();
    let live = state.live.as_ref().and_then(|weak| weak.upgrade());
    if !matches!(display, Display::Live(_)) {
        state.live = None;
    }
    state.review = None;
    let finished = matches!(display, Display::Finished(_));
    if finished {
        state.turn = None;
        state.held = false;
    }
    close(pointer, cx);
    if let Display::Live(ref frame) = display {
        let location = match frame.stage {
            LiveStage::Point(rect) => Some(Display::Mark(rect)),
            LiveStage::Action(outcome @ lokalbot_platform::shadow::Outcome::Located(..)) => {
                Some(Display::Finished(Ok(outcome)))
            }
            _ => None,
        };
        if let Some(location) = location {
            let mark = panel::open(generation, mode, location, cx);
            cx.default_global::<Controller>().pointer = mark;
        }
        if let (Some(view), Some(handle)) = (live, previous) {
            cx.default_global::<Controller>().panel = Some(handle);
            if handle
                .update(cx, |_, _, cx| {
                    view.update(cx, |panel, cx| panel.refresh(display, cx))
                })
                .is_err()
            {
                stop(cx);
            }
            return;
        }
    }
    close(previous, cx);
    if let Display::Drafting { title, yesterday } = &display {
        let data = AppData::global(cx);
        let data = data.read(cx);
        if !meetings_allowed(data) {
            stop(cx);
            return;
        }
        if let Some(turn) = &cx.global::<Controller>().turn {
            turn.resolve(&data.meetings, title, *yesterday);
        }
    }
    if finished {
        crate::desktop::sync_dictation_cancel_keys(cx);
    }
    if matches!(display, Display::Finished(Err(Issue::Cancelled))) {
        return;
    }
    let handle = panel::open(generation, mode, display, cx);
    if handle.is_none() && !finished {
        stop(cx);
        return;
    }
    cx.default_global::<Controller>().panel = handle;
    if finished {
        cx.spawn(async move |cx| {
            smol::Timer::after(Duration::from_millis(2800)).await;
            cx.update(|cx| {
                if cx.default_global::<Controller>().generation == generation {
                    stop(cx);
                }
            });
        })
        .detach();
    }
}
