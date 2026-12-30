use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
#[cfg(any(windows, test))]
use std::time::Instant;

use gpui_kit::{App, AppContext as _, Global};
use parking_lot::Mutex;

use crate::bridge::EngineHandle;
use crate::state::AppHandle;

const FORCED_QUIT_WAIT: Duration = Duration::from_secs(10);
#[cfg(any(windows, test))]
const SETTINGS_FLUSH_WAIT: Duration = Duration::from_millis(500);

static SHUTDOWN_ENGINE: OnceLock<Mutex<Option<Arc<lokalbot_engine::Engine>>>> = OnceLock::new();
static SETTINGS_FLUSHED: AtomicBool = AtomicBool::new(false);
static SHUTDOWN_FLUSHED: AtomicBool = AtomicBool::new(false);

fn shutdown_engine_slot() -> &'static Mutex<Option<Arc<lokalbot_engine::Engine>>> {
    SHUTDOWN_ENGINE.get_or_init(|| Mutex::new(None))
}

pub fn mark_settings_flushed() {
    SETTINGS_FLUSHED.store(true, Ordering::SeqCst);
}

#[cfg(any(windows, test))]
fn flush_with_engine(
    wait_for_settings: &AtomicBool,
    flushed_once: &AtomicBool,
    timeout: Duration,
    flush_engine: impl FnOnce(Duration) -> bool,
) -> bool {
    let settings_deadline = Instant::now() + timeout.min(SETTINGS_FLUSH_WAIT);
    while !wait_for_settings.load(Ordering::SeqCst) && Instant::now() < settings_deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    if flushed_once.swap(true, Ordering::SeqCst) {
        return true;
    }
    flush_engine(timeout)
}

#[cfg(windows)]
pub fn flush_on_system_shutdown(timeout: Duration) -> bool {
    flush_with_engine(&SETTINGS_FLUSHED, &SHUTDOWN_FLUSHED, timeout, |wait| {
        let engine = shutdown_engine_slot().lock().clone();
        match engine {
            Some(engine) => engine.prepare_for_quit_within(wait),
            None => true,
        }
    })
}

#[derive(Default)]
struct Preparing(bool);

impl Global for Preparing {}

pub fn request(cx: &mut App) {
    prepare(cx, |cx| cx.quit());
}

fn prepare(cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
    let Some(engine) = cx.try_global::<EngineHandle>().map(|e| e.0.clone()) else {
        then(cx);
        return;
    };
    if cx.try_global::<Preparing>().is_some_and(|p| p.0) {
        return;
    }
    cx.set_global(Preparing(true));
    cx.spawn(async move |cx| {
        let saved = cx
            .background_spawn(async move { engine.prepare_for_quit() })
            .await;
        cx.update(|cx| {
            cx.set_global(Preparing(false));
            if saved {
                then(cx);
            } else {
                log::warn!("not quitting: a recording could not be saved");
                crate::desktop::show_main_window(cx);
            }
        });
    })
    .detach();
}

pub fn finish_recording_on_exit(cx: &mut App) {
    if let Some(engine) = cx.try_global::<EngineHandle>() {
        *shutdown_engine_slot().lock() = Some(engine.0.clone());
    }
    SETTINGS_FLUSHED.store(false, Ordering::SeqCst);
    SHUTDOWN_FLUSHED.store(false, Ordering::SeqCst);
    cx.on_app_quit(|cx| {
        if let Some(data) = cx.try_global::<AppHandle>() {
            data.0.read(cx).flush_settings();
        }
        mark_settings_flushed();
        if !SHUTDOWN_FLUSHED.swap(true, Ordering::SeqCst)
            && let Some(engine) = cx.try_global::<EngineHandle>()
            && !engine.0.prepare_for_quit_within(FORCED_QUIT_WAIT)
        {
            log::error!("quitting with a recording that could not be saved");
        }
        *shutdown_engine_slot().lock() = None;
        async {}
    })
    .detach();
}

#[cfg(test)]
mod tests {
    #[test]
    fn closing_the_last_window_does_not_quit_by_itself() {
        let main = include_str!("main.rs");
        assert!(main.contains("cx.set_quit_mode(gpui_kit::QuitMode::Explicit);"));
    }

    #[test]
    fn nothing_quits_without_saving_a_recording() {
        fn sources(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    sources(&path, found);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    found.push(path);
                }
            }
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&src, &mut files);
        assert!(files.len() > 20);
        let call = ["cx", ".quit()"].concat();
        for file in files {
            let name = file
                .strip_prefix(&src)
                .unwrap()
                .to_string_lossy()
                .to_string();
            let count = std::fs::read_to_string(&file)
                .unwrap()
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"))
                .filter(|line| line.contains(&call))
                .count();
            let allowed = match name.replace('\\', "/").as_str() {
                "quit.rs" => 1,
                "updates.rs" => 2,
                _ => 0,
            };
            assert_eq!(count, allowed, "{name} calls {call}");
        }
    }

    #[test]
    fn system_shutdown_flush_waits_for_settings_and_runs_once() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::time::Duration;

        let settings_done = Arc::new(AtomicBool::new(false));
        let flushed_once = AtomicBool::new(false);
        let calls = AtomicUsize::new(0);
        let flipper = settings_done.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            flipper.store(true, Ordering::SeqCst);
        });

        assert!(super::flush_with_engine(
            &settings_done,
            &flushed_once,
            Duration::from_secs(1),
            |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                true
            }
        ));
        thread.join().unwrap();
        assert!(settings_done.load(Ordering::SeqCst));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        assert!(super::flush_with_engine(
            &settings_done,
            &flushed_once,
            Duration::from_secs(1),
            |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                false
            }
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
