use std::cell::OnceCell;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_J};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, SetWindowsHookExW, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
};

use crate::shadow::{Issue, Result};
use crate::win32_loop;

thread_local! {
    static INTERRUPTED: OnceCell<Arc<AtomicBool>> = const { OnceCell::new() };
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

unsafe extern "system" fn observe(code: i32, event: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let message = event.0 as u32;
        let pressed = matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN);
        let held = pressed
            && data.0 != 0
            && unsafe {
                (*(data.0 as *const KBDLLHOOKSTRUCT)).vkCode == u32::from(VK_J.0)
                    && GetAsyncKeyState(i32::from(VK_J.0)) < 0
            };
        if (pressed && !held) || (0x0200..=0x020e).contains(&message) {
            let _ = INTERRUPTED.try_with(|state| {
                if let Some(flag) = state.get() {
                    flag.store(true, Ordering::Release);
                }
            });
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
