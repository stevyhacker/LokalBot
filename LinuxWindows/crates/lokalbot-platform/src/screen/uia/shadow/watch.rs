use std::cell::{Cell, OnceCell, RefCell};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetCursorPos, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, MSLLHOOKSTRUCT,
    SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP,
    WM_MOUSEMOVE, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::shadow::{Issue, Result};
use crate::win32_loop;

const MOVE_TOLERANCE_SQ: i64 = 24 * 24;

thread_local! {
    static INTERRUPTED: OnceCell<Arc<AtomicBool>> = const { OnceCell::new() };
    static HELD_AT_ARM: RefCell<[bool; 256]> = const { RefCell::new([false; 256]) };
    static POINTER_ORIGIN: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

pub(crate) struct Watch {
    interrupted: Arc<AtomicBool>,
    thread: u32,
}

impl Drop for Watch {
    fn drop(&mut self) {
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

impl Watch {
    pub(crate) fn arm() -> Result<Self> {
        let (send, receive) = mpsc::channel();
        std::thread::Builder::new()
            .name("lokalbot-shadow-input".into())
            .spawn(move || -> windows::core::Result<()> {
                let flag = Arc::new(AtomicBool::new(false));
                INTERRUPTED.with(|state| {
                    let _ = state.set(flag.clone());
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
                win32_loop::run(
                    |thread| {
                        let _ = send.send(Watch {
                            interrupted: flag.clone(),
                            thread,
                        });
                    },
                    || false,
                );
                flag.store(true, Ordering::Release);
                Ok(())
            })
            .map_err(|_| Issue::Unavailable)?;
        receive
            .recv_timeout(std::time::Duration::from_millis(500))
            .map_err(|_| Issue::Unavailable)
    }

    pub(crate) fn unchanged(&self) -> bool {
        !self.interrupted.load(Ordering::Acquire)
    }
}
