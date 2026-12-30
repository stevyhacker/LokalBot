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
static SHUTDOWN_FLUSHED: Mutex<bool> = Mutex::new(false);

fn shutdown_engine_slot() -> &'static Mutex<Option<Arc<lokalbot_engine::Engine>>> {
    SHUTDOWN_ENGINE.get_or_init(|| Mutex::new(None))
}

pub fn mark_settings_flushed() {
    SETTINGS_FLUSHED.store(true, Ordering::SeqCst);
}

#[cfg(any(windows, test))]
fn flush_once(flushed: &Mutex<bool>, flush_engine: impl FnOnce() -> bool) -> bool {
    let mut completed = flushed.lock();
    if *completed {
        return true;
    }
    let saved = flush_engine();
    if saved {
        *completed = true;
    }
    saved
}

fn finish_on_app_quit(
    flushed: &Mutex<bool>,
    flush_engine: impl FnOnce() -> bool,
    on_unsaved: impl FnOnce(),
) -> bool {
    let mut completed = flushed.lock();
    let saved = flush_engine();
    if !saved {
        *completed = false;
        on_unsaved();
    }
    saved
}

#[cfg(any(windows, test))]
fn flush_with_engine(
    wait_for_settings: &AtomicBool,
    flushed: &Mutex<bool>,
    timeout: Duration,
    flush_engine: impl FnOnce(Duration) -> bool,
) -> bool {
    let settings_deadline = Instant::now() + timeout.min(SETTINGS_FLUSH_WAIT);
    while !wait_for_settings.load(Ordering::SeqCst) && Instant::now() < settings_deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    flush_once(flushed, || flush_engine(timeout))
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
    *SHUTDOWN_FLUSHED.lock() = false;
    cx.on_app_quit(|cx| {
        if let Some(data) = cx.try_global::<AppHandle>() {
            data.0.read(cx).flush_settings();
        }
        mark_settings_flushed();
        let engine = cx.try_global::<EngineHandle>().map(|e| e.0.clone());
        finish_on_app_quit(
            &SHUTDOWN_FLUSHED,
            || {
                engine
                    .as_ref()
                    .is_none_or(|engine| engine.prepare_for_quit_within(FORCED_QUIT_WAIT))
            },
            || log::error!("quitting with a recording that could not be saved"),
        );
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
        use parking_lot::Mutex;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::time::Duration;

        let settings_done = Arc::new(AtomicBool::new(false));
        let flushed = Mutex::new(false);
        let calls = AtomicUsize::new(0);
        let errors = AtomicUsize::new(0);
        let flipper = settings_done.clone();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            flipper.store(true, Ordering::SeqCst);
        });

        assert!(super::flush_with_engine(
            &settings_done,
            &flushed,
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
            &flushed,
            Duration::from_secs(1),
            |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                false
            }
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        assert!(super::finish_on_app_quit(
            &flushed,
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                true
            },
            || {
                errors.fetch_add(1, Ordering::SeqCst);
            },
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(errors.load(Ordering::SeqCst), 0);

        assert!(!super::finish_on_app_quit(
            &flushed,
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                false
            },
            || {
                errors.fetch_add(1, Ordering::SeqCst);
            },
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert_eq!(errors.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn failed_shutdown_flush_retries_and_app_quit_always_runs_engine_barrier() {
        use parking_lot::Mutex;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::time::Duration;

        let settings_done = AtomicBool::new(true);
        let flushed = Mutex::new(false);
        let calls = AtomicUsize::new(0);
        let errors = AtomicUsize::new(0);

        assert!(!super::flush_with_engine(
            &settings_done,
            &flushed,
            Duration::from_secs(1),
            |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                false
            }
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        assert!(super::flush_with_engine(
            &settings_done,
            &flushed,
            Duration::from_secs(1),
            |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                true
            }
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        assert!(super::flush_with_engine(
            &settings_done,
            &flushed,
            Duration::from_secs(1),
            |_| {
                calls.fetch_add(1, Ordering::SeqCst);
                false
            }
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        assert!(!super::finish_on_app_quit(
            &flushed,
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                false
            },
            || {
                errors.fetch_add(1, Ordering::SeqCst);
            },
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
        assert_eq!(errors.load(Ordering::SeqCst), 1);

        assert!(super::finish_on_app_quit(
            &flushed,
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                true
            },
            || {
                errors.fetch_add(1, Ordering::SeqCst);
            },
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        assert_eq!(errors.load(Ordering::SeqCst), 1);

        assert!(!super::finish_on_app_quit(
            &flushed,
            || {
                calls.fetch_add(1, Ordering::SeqCst);
                false
            },
            || {
                errors.fetch_add(1, Ordering::SeqCst);
            },
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 5);
        assert_eq!(errors.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn concurrent_shutdown_flush_serializes_with_app_quit() {
        use parking_lot::Mutex;
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::time::Duration;

        for (shutdown_result, quit_result) in
            [(true, false), (true, true), (false, false), (false, true)]
        {
            let settings_done = Arc::new(AtomicBool::new(true));
            let flushed = Arc::new(Mutex::new(false));
            let in_flight = Arc::new(AtomicUsize::new(0));
            let max_in_flight = Arc::new(AtomicUsize::new(0));
            let app_quit_calls = Arc::new(AtomicUsize::new(0));
            let unsaved_logs = Arc::new(AtomicUsize::new(0));
            let (started_tx, started_rx) = crossbeam_channel::bounded(1);
            let (release_tx, release_rx) = crossbeam_channel::bounded(1);

            let t_settings = settings_done.clone();
            let t_flushed = flushed.clone();
            let t_in_flight = in_flight.clone();
            let t_max = max_in_flight.clone();
            let shutdown_thread = std::thread::spawn(move || {
                super::flush_with_engine(&t_settings, &t_flushed, Duration::from_secs(1), |_| {
                    let active = t_in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                    t_max.fetch_max(active, Ordering::SeqCst);
                    let _ = started_tx.send(());
                    let _ = release_rx.recv();
                    t_in_flight.fetch_sub(1, Ordering::SeqCst);
                    shutdown_result
                })
            });

            started_rx.recv_timeout(Duration::from_secs(2)).unwrap();

            let q_flushed = flushed.clone();
            let q_in_flight = in_flight.clone();
            let q_max = max_in_flight.clone();
            let q_calls = app_quit_calls.clone();
            let q_logs = unsaved_logs.clone();
            let quit_thread = std::thread::spawn(move || {
                super::finish_on_app_quit(
                    &q_flushed,
                    || {
                        let active = q_in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                        q_max.fetch_max(active, Ordering::SeqCst);
                        q_calls.fetch_add(1, Ordering::SeqCst);
                        q_in_flight.fetch_sub(1, Ordering::SeqCst);
                        quit_result
                    },
                    || {
                        q_logs.fetch_add(1, Ordering::SeqCst);
                    },
                )
            });

            std::thread::sleep(Duration::from_millis(20));
            assert_eq!(app_quit_calls.load(Ordering::SeqCst), 0);

            release_tx.send(()).unwrap();
            assert_eq!(shutdown_thread.join().unwrap(), shutdown_result);
            assert_eq!(quit_thread.join().unwrap(), quit_result);
            assert_eq!(max_in_flight.load(Ordering::SeqCst), 1);
            assert_eq!(app_quit_calls.load(Ordering::SeqCst), 1);
            assert_eq!(
                unsaved_logs.load(Ordering::SeqCst),
                usize::from(!quit_result)
            );
        }
    }
}
