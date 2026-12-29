use lokalbot_core::ActivitySample;

#[cfg(target_os = "linux")]
mod desktop_entries;
#[cfg(target_os = "linux")]
mod idle;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod wayland;
#[cfg(windows)]
mod win32;
#[cfg(target_os = "linux")]
mod x11;

#[cfg(target_os = "linux")]
pub(crate) use linux::{AppResolver, FrontWindow, FrontWindows, WindowLister};
#[cfg(windows)]
pub use win32::friendly_name as executable_display_name;
#[cfg(windows)]
pub(crate) use win32::{
    detached_webview_window_for_foreground, effective_app_for_pid, foreground_pid,
    host_app_for_pid, process_creation_time, process_image, unwrap_hosted_pid, window_owns_pid,
    window_thread_for_pid,
};

pub trait ActivitySource: Send {
    fn sample(&mut self) -> anyhow::Result<Option<ActivitySample>>;
    fn idle_seconds(&mut self) -> Option<f64>;
    fn backend_name(&self) -> &'static str;
    fn limitation(&self) -> Option<String>;
}

pub fn activity_source() -> Box<dyn ActivitySource> {
    #[cfg(windows)]
    {
        Box::new(win32::WindowsSource::new())
    }
    #[cfg(target_os = "linux")]
    {
        linux::source()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Box::new(Unavailable::new(
            "Activity tracking is not available on this system.".into(),
        ))
    }
}

pub(crate) fn focused_app_hint() -> Option<String> {
    #[cfg(windows)]
    {
        win32::foreground_app_id()
    }
    #[cfg(target_os = "linux")]
    {
        linux::focused_app_hint()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        None
    }
}

pub struct Unavailable {
    reason: String,
}

impl Unavailable {
    pub fn new(reason: String) -> Self {
        Self { reason }
    }
}

impl ActivitySource for Unavailable {
    fn sample(&mut self) -> anyhow::Result<Option<ActivitySample>> {
        Ok(None)
    }

    fn idle_seconds(&mut self) -> Option<f64> {
        None
    }

    fn backend_name(&self) -> &'static str {
        "unavailable"
    }

    fn limitation(&self) -> Option<String> {
        Some(self.reason.clone())
    }
}

pub(crate) fn own_window_sample(idle_seconds: f64) -> ActivitySample {
    ActivitySample {
        at: chrono::Utc::now(),
        app: "LokalBot".into(),
        app_id: crate::privacy::SELF_APP_ID.into(),
        title: String::new(),
        url: None,
        idle_seconds,
    }
}

pub(crate) fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

#[cfg(any(windows, test))]
fn version_subslice(
    block: &[u8],
    pointer: *const std::ffi::c_void,
    byte_len: usize,
) -> Option<&[u8]> {
    if pointer.is_null() || byte_len == 0 {
        return None;
    }
    let range = block.as_ptr_range();
    let start = range.start as usize;
    let end = range.end as usize;
    let addr = pointer as usize;
    if addr < start || addr > end {
        return None;
    }
    let offset = addr - start;
    let stop = offset.checked_add(byte_len)?;
    block.get(offset..stop)
}

#[cfg(any(windows, test))]
fn decode_version_translations(bytes: &[u8]) -> Vec<(u16, u16)> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| {
            (
                u16::from_ne_bytes([chunk[0], chunk[1]]),
                u16::from_ne_bytes([chunk[2], chunk[3]]),
            )
        })
        .collect()
}

#[cfg(any(windows, test))]
fn decode_version_utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_ne_bytes(*chunk))
        .collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use std::ffi::c_void;

    use super::*;

    #[test]
    fn version_helpers_handle_unaligned_offsets_and_reject_out_of_bounds() {
        let mut block = vec![0xAAu8];
        block.extend_from_slice(&0x0409u16.to_ne_bytes());
        block.extend_from_slice(&0x04B0u16.to_ne_bytes());
        let text_offset = block.len();
        for unit in "Notepad\0".encode_utf16() {
            block.extend_from_slice(&unit.to_ne_bytes());
        }

        let odd_trans_ptr = unsafe { block.as_ptr().add(1) }.cast::<c_void>();
        let trans_bytes = version_subslice(&block, odd_trans_ptr, 4).unwrap();
        assert_eq!(
            decode_version_translations(trans_bytes),
            vec![(0x0409, 0x04B0)]
        );

        let odd_text_ptr = unsafe { block.as_ptr().add(text_offset) }.cast::<c_void>();
        let text_bytes = version_subslice(&block, odd_text_ptr, 16).unwrap();
        assert_eq!(
            decode_version_utf16(text_bytes).trim_end_matches('\0'),
            "Notepad"
        );

        assert!(version_subslice(&block, std::ptr::null(), 4).is_none());
        assert!(version_subslice(&block, odd_trans_ptr, 0).is_none());
        assert!(version_subslice(&block, odd_trans_ptr, block.len()).is_none());
        assert!(version_subslice(&block, odd_trans_ptr, usize::MAX).is_none());
        let outside = [0u8; 4];
        assert!(version_subslice(&block, outside.as_ptr().cast(), 2).is_none());
    }
}
