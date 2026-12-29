use std::ffi::c_void;

use anyhow::{Context as _, bail};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HGDIOBJ,
    ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK, WTSFreeMemory,
    WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use windows::core::PWSTR;

use super::{CapturedImage, FocusedWindow, WindowCapture, WindowRect};

pub(super) struct GdiCapture;

impl GdiCapture {
    pub(super) fn new() -> Self {
        Self
    }
}

struct DpiScope(DPI_AWARENESS_CONTEXT);

impl DpiScope {
    fn enter() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}

impl Drop for DpiScope {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

fn hwnd(id: u64) -> HWND {
    HWND(id as usize as *mut c_void)
}

fn window_pid(window: HWND) -> Option<u32> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

fn window_title(window: HWND) -> String {
    unsafe {
        let length = GetWindowTextLengthW(window);
        if length <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; length as usize + 1];
        let copied = GetWindowTextW(window, &mut buffer);
        String::from_utf16_lossy(&buffer[..copied.max(0) as usize])
    }
}

fn visible_rect(window: HWND) -> Option<WindowRect> {
    unsafe {
        if IsIconic(window).as_bool() || !IsWindowVisible(window).as_bool() {
            return None;
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return None;
        }
        let mut rect = RECT::default();
        if DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rect as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
        .is_err()
        {
            GetWindowRect(window, &mut rect).ok()?;
        }
        let rect = WindowRect {
            x: rect.left,
            y: rect.top,
            width: (rect.right - rect.left).max(0) as u32,
            height: (rect.bottom - rect.top).max(0) as u32,
        };
        (!rect.is_empty()).then_some(rect)
    }
}

fn virtual_screen() -> WindowRect {
    unsafe {
        WindowRect {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            width: GetSystemMetrics(SM_CXVIRTUALSCREEN).max(0) as u32,
            height: GetSystemMetrics(SM_CYVIRTUALSCREEN).max(0) as u32,
        }
    }
}

pub(crate) fn capture_window_only(
    window: &FocusedWindow,
) -> anyhow::Result<(CapturedImage, WindowRect)> {
    let _dpi = DpiScope::enter();
    let handle = hwnd(window.id);
    let mut rect = RECT::default();
    unsafe {
        anyhow::ensure!(GetForegroundWindow() == handle && window_pid(handle) == window.pid);
        GetWindowRect(handle, &mut rect)?;
    }
    let width = rect.right.saturating_sub(rect.left);
    let height = rect.bottom.saturating_sub(rect.top);
    anyhow::ensure!(width > 0 && height > 0 && i64::from(width) * i64::from(height) <= 33_554_432);
    let image = copy_pixels(
        WindowRect {
            x: 0,
            y: 0,
            width: width as u32,
            height: height as u32,
        },
        Some(handle),
    )?;
    anyhow::ensure!(!image.is_uniform());
    Ok((
        image,
        WindowRect {
            x: rect.left,
            y: rect.top,
            width: width as u32,
            height: height as u32,
        },
    ))
}

fn copy_pixels(area: WindowRect, target: Option<HWND>) -> anyhow::Result<CapturedImage> {
    let (width, height) = (area.width as i32, area.height as i32);
    unsafe {
        let screen = GetDC(None);
        if screen.is_invalid() {
            bail!("no screen device context");
        }
        let memory = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let previous = SelectObject(memory, HGDIOBJ(bitmap.0));
        let copied = if let Some(window) = target {
            use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
            PrintWindow(window, memory, PRINT_WINDOW_FLAGS(2)).ok()
        } else {
            BitBlt(
                memory,
                0,
                0,
                width,
                height,
                Some(screen),
                area.x,
                area.y,
                SRCCOPY | CAPTUREBLT,
            )
        };
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; area.width as usize * area.height as usize * 4];
        let lines = if copied.is_ok() {
            GetDIBits(
                memory,
                bitmap,
                0,
                area.height,
                Some(pixels.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            )
        } else {
            0
        };
        SelectObject(memory, previous);
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        copied.context("copying the window from the screen failed")?;
        if lines != height {
            bail!("reading the copied pixels failed");
        }
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        Ok(CapturedImage {
            width: area.width,
            height: area.height,
            rgba: pixels,
            rect: Some(area),
        })
    }
}

impl WindowCapture for GdiCapture {
    fn limitation(&self) -> Option<String> {
        None
    }

    fn focused(&mut self) -> anyhow::Result<Option<FocusedWindow>> {
        let _dpi = DpiScope::enter();
        let window = unsafe { GetForegroundWindow() };
        if window.0.is_null() {
            return Ok(None);
        }
        let Some(rect) = visible_rect(window) else {
            return Ok(None);
        };
        let pid = window_pid(window).map(|raw| crate::activity::unwrap_hosted_pid(window, raw));
        Ok(Some(FocusedWindow {
            id: window.0 as usize as u64,
            pid,
            title: window_title(window),
            rect: Some(rect),
        }))
    }

    fn capture(&mut self, window: &FocusedWindow) -> anyhow::Result<CapturedImage> {
        let _dpi = DpiScope::enter();
        let handle = hwnd(window.id);
        if unsafe { GetForegroundWindow() } != handle {
            bail!("another window came to the front");
        }
        let rect = visible_rect(handle).context("the window is no longer visible")?;
        let area = rect
            .intersection(&virtual_screen())
            .context("the window is outside the screen")?;
        let image = copy_pixels(area, None)?;
        if image.is_uniform() {
            bail!("the window's pixels could not be read");
        }
        Ok(image)
    }

    fn name(&self) -> &'static str {
        "gdi"
    }
}

pub(super) fn session_locked() -> bool {
    let mut buffer = PWSTR::null();
    let mut bytes = 0u32;
    unsafe {
        if WTSQuerySessionInformationW(
            Some(WTS_CURRENT_SERVER_HANDLE),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut bytes,
        )
        .is_err()
            || buffer.is_null()
        {
            return false;
        }
        let locked = (bytes as usize >= size_of::<WTSINFOEXW>()).then(|| {
            let info = &*(buffer.0 as *const WTSINFOEXW);
            info.Level == 1
                && info.Data.WTSInfoExLevel1.SessionFlags as u32 == WTS_SESSIONSTATE_LOCK
        });
        WTSFreeMemory(buffer.0.cast());
        locked.unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn works_without_a_desktop() {
        let mut capture = GdiCapture::new();
        let focused = capture.focused().unwrap();
        eprintln!("focused window: {focused:?}");
        let _ = session_locked();
        assert!(capture.capture(&FocusedWindow::default()).is_err());
    }
}
