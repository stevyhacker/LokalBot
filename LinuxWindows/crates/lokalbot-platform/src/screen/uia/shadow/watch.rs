use std::cell::{Cell, OnceCell, RefCell};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering},
    mpsc,
};

use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetCursorPos, GetMessageW, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT,
    MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_MOUSEMOVE,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_USER,
};

use crate::shadow::{Issue, Result};
use crate::win32_loop;

const MOVE_TOLERANCE_SQ: i64 = 24 * 24;
const WM_WAKE: u32 = WM_APP + 0x4C42;

thread_local! {
    static INTERRUPTED: OnceCell<Arc<AtomicBool>> = const { OnceCell::new() };
    static STOP_FLAG: OnceCell<Arc<AtomicBool>> = const { OnceCell::new() };
    static HELD_AT_ARM: RefCell<[bool; 256]> = const { RefCell::new([false; 256]) };
    static POINTER_ORIGIN: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

pub(crate) struct Watch {
    interrupted: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: u32,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        win32_loop::wake(self.thread);
    }
}

struct Hook(HHOOK);

impl Drop for Hook {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
    }
}

fn mark_interrupted() {
    let _ = INTERRUPTED.try_with(|state| {
        if let Some(flag) = state.get() {
            flag.store(true, Ordering::Release);
        }
    });
}

unsafe extern "system" fn observe(code: i32, event: WPARAM, data: LPARAM) -> LRESULT {
    let stopping = STOP_FLAG
        .try_with(|state| state.get().is_some_and(|flag| flag.load(Ordering::Acquire)))
        .unwrap_or(false);
    if stopping {
        win32_loop::wake(unsafe { GetCurrentThreadId() });
        return unsafe { CallNextHookEx(None, code, event, data) };
    }
    if code == HC_ACTION as i32 {
        let message = event.0 as u32;
        if matches!(message, WM_KEYUP | WM_SYSKEYUP) && data.0 != 0 {
            let vk = unsafe { (*(data.0 as *const KBDLLHOOKSTRUCT)).vkCode } as usize;
            if vk < 256 {
                let _ = HELD_AT_ARM.try_with(|held| {
                    held.borrow_mut()[vk] = false;
                });
            }
        } else if matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN) {
            let repeat_of_initial = data.0 != 0 && {
                let vk = unsafe { (*(data.0 as *const KBDLLHOOKSTRUCT)).vkCode } as usize;
                vk < 256
                    && HELD_AT_ARM
                        .try_with(|held| held.borrow()[vk])
                        .unwrap_or(false)
                    && unsafe { GetAsyncKeyState(vk as i32) } < 0
            };
            if !repeat_of_initial {
                mark_interrupted();
            }
        } else if message == WM_MOUSEMOVE {
            if data.0 != 0 {
                let pt = unsafe { (*(data.0 as *const MSLLHOOKSTRUCT)).pt };
                let exceeded = POINTER_ORIGIN
                    .try_with(|origin| match origin.get() {
                        Some((ox, oy)) => {
                            let dx = i64::from(pt.x) - i64::from(ox);
                            let dy = i64::from(pt.y) - i64::from(oy);
                            dx * dx + dy * dy > MOVE_TOLERANCE_SQ
                        }
                        None => {
                            origin.set(Some((pt.x, pt.y)));
                            false
                        }
                    })
                    .unwrap_or(true);
                if exceeded {
                    mark_interrupted();
                }
            }
        } else if (0x0201..=0x020e).contains(&message) {
            mark_interrupted();
        }
    }
    unsafe { CallNextHookEx(None, code, event, data) }
}

fn run_until_stopped(stop: &AtomicBool) {
    let mut msg = MSG::default();
    while !stop.load(Ordering::SeqCst) {
        let result = unsafe { GetMessageW(&mut msg, None, 0, 0) };
        if result.0 == 0 || result.0 == -1 {
            break;
        }
        if msg.message == WM_WAKE && msg.hwnd.0.is_null() {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

impl Watch {
    pub(crate) fn arm() -> Result<Self> {
        Self::arm_with_timeout(std::time::Duration::from_millis(500), || {})
    }

    fn arm_with_timeout(
        timeout: std::time::Duration,
        before_hooks: impl FnOnce() + Send + 'static,
    ) -> Result<Self> {
        let (send, receive) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_id = Arc::new(AtomicU32::new(0));
        let worker_stop = stop.clone();
        let worker_thread_id = thread_id.clone();
        std::thread::Builder::new()
            .name("lokalbot-shadow-input".into())
            .spawn(move || -> windows::core::Result<()> {
                before_hooks();
                if worker_stop.load(Ordering::SeqCst) {
                    return Ok(());
                }
                let flag = Arc::new(AtomicBool::new(false));
                INTERRUPTED.with(|state| {
                    let _ = state.set(flag.clone());
                });
                STOP_FLAG.with(|state| {
                    let _ = state.set(worker_stop.clone());
                });
                let mut initial_held = [false; 256];
                for (vk, slot) in initial_held.iter_mut().enumerate().skip(1) {
                    *slot = unsafe { GetAsyncKeyState(vk as i32) } < 0;
                }
                HELD_AT_ARM.with(|held| {
                    *held.borrow_mut() = initial_held;
                });
                let mut cursor = POINT::default();
                let origin = unsafe { GetCursorPos(&mut cursor) }
                    .ok()
                    .map(|()| (cursor.x, cursor.y));
                POINTER_ORIGIN.with(|cell| cell.set(origin));
                let module = unsafe { GetModuleHandleW(None)? };
                let install = |kind| unsafe {
                    SetWindowsHookExW(kind, Some(observe), Some(module.into()), 0).map(Hook)
                };
                let _keyboard = install(WH_KEYBOARD_LL)?;
                let _mouse = install(WH_MOUSE_LL)?;
                let mut msg = MSG::default();
                unsafe {
                    let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
                }
                let current_thread = unsafe { GetCurrentThreadId() };
                worker_thread_id.store(current_thread, Ordering::SeqCst);
                if worker_stop.load(Ordering::SeqCst) {
                    flag.store(true, Ordering::Release);
                    return Ok(());
                }
                if send
                    .send(Watch {
                        interrupted: flag.clone(),
                        stop: worker_stop.clone(),
                        thread: current_thread,
                    })
                    .is_err()
                {
                    worker_stop.store(true, Ordering::SeqCst);
                    flag.store(true, Ordering::Release);
                    return Ok(());
                }
                run_until_stopped(&worker_stop);
                flag.store(true, Ordering::Release);
                Ok(())
            })
            .map_err(|_| Issue::Unavailable)?;
        match receive.recv_timeout(timeout) {
            Ok(watch) => Ok(watch),
            Err(_) => {
                stop.store(true, Ordering::SeqCst);
                let id = thread_id.load(Ordering::SeqCst);
                if id != 0 {
                    win32_loop::wake(id);
                }
                Err(Issue::Unavailable)
            }
        }
    }

    pub(crate) fn unchanged(&self) -> bool {
        !self.interrupted.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arm_timeout_signals_stop_and_releases_hooks_cleanly() {
        let entered = Arc::new(AtomicBool::new(false));
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let entered_worker = entered.clone();
        let result = Watch::arm_with_timeout(std::time::Duration::from_millis(50), move || {
            entered_worker.store(true, Ordering::SeqCst);
            let _ = release_rx.recv_timeout(std::time::Duration::from_secs(2));
        });
        assert!(matches!(result, Err(Issue::Unavailable)));
        let _ = release_tx.send(());
        assert!(entered.load(Ordering::SeqCst));
    }
}
