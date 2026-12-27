// Contains code ported from Cotabby (https://github.com/FuJacob/cotabby),
// copyright the Cotabby authors, under the GNU AGPL v3.0
// (LICENSES/AGPL-3.0.txt). Modified for LokalBot since 18 October 2026.
// See THIRD_PARTY_NOTICES.md.

pub mod clipboard;
pub mod focused;
pub mod geometry;
pub mod policy;
pub mod session;
pub mod spell;
pub mod visible;

#[cfg(target_os = "linux")]
mod atspi;
#[cfg(target_os = "linux")]
mod input_method;
#[cfg(windows)]
mod uia;
#[cfg(windows)]
mod win32;
#[cfg(target_os = "linux")]
mod x11;

use std::sync::Arc;

pub use geometry::{FieldStyle, Rect, Rgb};
pub use policy::ReadPolicy;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Capability {
    Supported,
    Blocked(&'static str),
    Unsupported(&'static str),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FieldSnapshot {
    pub focus_key: String,
    pub app_name: String,
    pub app_id: String,
    pub pid: u32,
    pub window_title: String,
    pub before: String,
    pub before_truncated: bool,
    pub after: String,
    pub caret: Rect,
    pub caret_exact: bool,
    pub field_frame: Option<Rect>,
    pub single_line: bool,
    pub is_integrated_terminal: bool,
    pub is_code_buffer: bool,
    pub url: Option<String>,
    pub visible_text: Option<String>,
    pub style: Option<FieldStyle>,
    pub target: InsertTarget,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InsertTarget {
    #[cfg(target_os = "linux")]
    pub(crate) editable: Option<(String, String)>,
    pub(crate) pid: u32,
    #[cfg(target_os = "linux")]
    pub(crate) input_method: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SelectionSnapshot {
    pub focus_key: String,
    pub app_name: String,
    pub app_id: String,
    pub pid: u32,
    pub window_title: String,
    pub url: Option<String>,
    pub selected_text: String,
    pub before: String,
    pub after: String,
    pub selection_rect: Rect,
    pub field_frame: Option<Rect>,
    pub caret_exact: bool,
    pub is_integrated_terminal: bool,
    pub is_code_buffer: bool,
    pub style: Option<FieldStyle>,
    pub target: InsertTarget,
}

#[cfg(any(target_os = "linux", windows, test))]
pub(crate) fn refresh_site_check(
    policy: &ReadPolicy,
    app_name: &str,
    app_id: &str,
    cached_window_title: &mut String,
    cached_url: &mut Option<String>,
    fresh_window_title: String,
    fresh_url: Option<String>,
) -> Option<&'static str> {
    *cached_window_title = fresh_window_title;
    *cached_url = fresh_url;
    site_refusal(
        policy,
        app_name,
        app_id,
        cached_window_title,
        cached_url.as_deref(),
    )
}

#[cfg(any(target_os = "linux", windows, test))]
pub(crate) fn site_refusal(
    policy: &ReadPolicy,
    app_name: &str,
    app_id: &str,
    window_title: &str,
    url: Option<&str>,
) -> Option<&'static str> {
    if crate::privacy::is_private_window(window_title) {
        return Some(policy::reasons::EXCLUDED_SITE);
    }
    let host = url.and_then(policy::host_from_url);
    if policy::is_host_disabled(host.as_deref(), &policy.excluded_domains)
        || crate::privacy::is_excluded_url(url, &policy.capture_excluded_domains)
    {
        return Some(policy::reasons::EXCLUDED_SITE);
    }
    let has_site_rules = policy.excluded_domains.iter().any(|d| !d.trim().is_empty())
        || policy
            .capture_excluded_domains
            .iter()
            .any(|d| !d.trim().is_empty());
    if has_site_rules && crate::privacy::is_browser(app_name, app_id) && host.is_none() {
        return Some(policy::reasons::UNVERIFIABLE_SITE);
    }
    None
}

#[derive(Clone, Debug, PartialEq)]
pub struct FocusSnapshot {
    pub app_name: String,
    pub app_id: String,
    pub capability: Capability,
    pub field: Option<FieldSnapshot>,
    pub focus_key: Option<String>,
    pub selection: Option<SelectionSnapshot>,
}

impl FocusSnapshot {
    pub fn none() -> Self {
        Self {
            app_name: String::new(),
            app_id: String::new(),
            capability: Capability::Unsupported(policy::reasons::NO_FIELD),
            field: None,
            focus_key: None,
            selection: None,
        }
    }

    fn blocked(app_name: &str, app_id: &str, reason: &'static str, key: Option<String>) -> Self {
        Self {
            app_name: app_name.into(),
            app_id: app_id.into(),
            capability: Capability::Blocked(reason),
            field: None,
            focus_key: key,
            selection: None,
        }
    }

    fn blocked_selection(
        app_name: &str,
        app_id: &str,
        key: Option<String>,
        selection: SelectionSnapshot,
    ) -> Self {
        Self {
            app_name: app_name.into(),
            app_id: app_id.into(),
            capability: Capability::Blocked(policy::reasons::SELECTION),
            field: None,
            focus_key: key,
            selection: Some(selection),
        }
    }

    fn unsupported(app_name: &str, app_id: &str, reason: &'static str) -> Self {
        Self {
            app_name: app_name.into(),
            app_id: app_id.into(),
            capability: Capability::Unsupported(reason),
            field: None,
            focus_key: None,
            selection: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Support {
    Available,
    Unavailable(String),
}

pub fn support() -> Support {
    #[cfg(target_os = "linux")]
    {
        if crate::session::is_wayland() {
            return input_method::support();
        }
        if !crate::session::has_x11_display() {
            return Support::Unavailable(
                "No desktop session was found, so autocomplete cannot see other apps.".into(),
            );
        }
        Support::Available
    }
    #[cfg(windows)]
    {
        Support::Available
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Support::Unavailable("Autocomplete is not available on this system.".into())
    }
}

pub fn ibus_component() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        Some(input_method::ibus_component())
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

pub fn run_kwin_input_method() -> i32 {
    #[cfg(target_os = "linux")]
    {
        input_method::run_kwin_helper()
    }
    #[cfg(not(target_os = "linux"))]
    {
        2
    }
}

pub fn kwin_input_method_entry() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        Some(input_method::kwin_desktop_entry())
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputSourceSteps {
    pub text: String,
    pub command: Option<String>,
}

pub fn input_source_steps() -> Option<InputSourceSteps> {
    #[cfg(target_os = "linux")]
    {
        if crate::session::is_wayland() {
            return input_method::input_source_steps();
        }
    }
    None
}

type FocusHandler = Arc<dyn Fn(FocusSnapshot) + Send + Sync>;
type KeyHandler = Arc<dyn Fn(InterceptedKey) + Send + Sync>;

pub struct FieldWatcher {
    #[cfg(target_os = "linux")]
    inner: LinuxWatcher,
    #[cfg(windows)]
    inner: uia::Watcher,
}

#[cfg(target_os = "linux")]
enum LinuxWatcher {
    Accessibility(atspi::Watcher),
    InputMethod(input_method::Watcher),
}

impl FieldWatcher {
    pub fn start(
        policy: ReadPolicy,
        handler: impl Fn(FocusSnapshot) + Send + Sync + 'static,
    ) -> anyhow::Result<Self> {
        let handler: FocusHandler = Arc::new(handler);
        #[cfg(target_os = "linux")]
        {
            if let Support::Unavailable(reason) = support() {
                anyhow::bail!(reason);
            }
            Ok(Self {
                inner: if crate::session::is_wayland() {
                    LinuxWatcher::InputMethod(input_method::Watcher::start(policy, handler)?)
                } else {
                    LinuxWatcher::Accessibility(atspi::Watcher::start(policy, handler)?)
                },
            })
        }
        #[cfg(windows)]
        {
            Ok(Self {
                inner: uia::Watcher::start(policy, handler)?,
            })
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = (policy, handler);
            anyhow::bail!("Autocomplete is not available on this system.")
        }
    }

    pub fn set_policy(&self, policy: ReadPolicy) {
        #[cfg(target_os = "linux")]
        match &self.inner {
            LinuxWatcher::Accessibility(watcher) => watcher.set_policy(policy),
            LinuxWatcher::InputMethod(watcher) => watcher.handle().set_policy(policy),
        }
        #[cfg(windows)]
        self.inner.set_policy(policy);
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = policy;
    }

    pub fn refresh_now(&self) {
        #[cfg(target_os = "linux")]
        match &self.inner {
            LinuxWatcher::Accessibility(watcher) => watcher.refresh_now(),
            LinuxWatcher::InputMethod(watcher) => watcher.handle().refresh_now(),
        }
        #[cfg(windows)]
        self.inner.refresh_now();
    }

    pub fn limitation(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        {
            match &self.inner {
                LinuxWatcher::Accessibility(watcher) => watcher.limitation(),
                LinuxWatcher::InputMethod(watcher) => watcher.handle().limitation(),
            }
        }
        #[cfg(windows)]
        {
            self.inner.limitation()
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            None
        }
    }

    pub fn inline_ghost(&self) -> Option<InlineGhost> {
        #[cfg(target_os = "linux")]
        {
            match &self.inner {
                LinuxWatcher::Accessibility(_) => None,
                LinuxWatcher::InputMethod(watcher) => Some(InlineGhost {
                    inner: watcher.handle(),
                }),
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }
}

#[derive(Clone)]
pub struct InlineGhost {
    #[cfg(target_os = "linux")]
    inner: input_method::Handle,
}

impl InlineGhost {
    pub fn show(&self, field: &FieldSnapshot, text: &str) {
        self.show_styled(field, text, 0, false);
    }

    pub fn show_styled(
        &self,
        field: &FieldSnapshot,
        text: &str,
        emphasis_chars: usize,
        dark: bool,
    ) {
        #[cfg(target_os = "linux")]
        self.inner.show(
            field,
            text,
            input_method::GhostStyle {
                emphasis_chars,
                dark,
            },
        );
        #[cfg(not(target_os = "linux"))]
        let _ = (field, text, emphasis_chars, dark);
    }

    pub fn accept(
        &self,
        field: &FieldSnapshot,
        before: &str,
        after: &str,
        edit: &Edit,
        next: &str,
    ) {
        self.accept_styled(field, before, after, edit, next, 0, false);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn accept_styled(
        &self,
        field: &FieldSnapshot,
        before: &str,
        after: &str,
        edit: &Edit,
        next: &str,
        next_emphasis_chars: usize,
        dark: bool,
    ) {
        #[cfg(target_os = "linux")]
        self.inner.accept(
            field,
            before,
            after,
            edit,
            next,
            input_method::GhostStyle {
                emphasis_chars: next_emphasis_chars,
                dark,
            },
        );
        #[cfg(not(target_os = "linux"))]
        let _ = (field, before, after, edit, next, next_emphasis_chars, dark);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterceptedKey {
    Tab,
    Escape,
    RightArrow,
    Backtick,
    Digit(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcceptKeys {
    pub accept: InterceptedKey,
    pub full: Option<InterceptedKey>,
    pub picker_count: u8,
}

impl Default for AcceptKeys {
    fn default() -> Self {
        Self {
            accept: InterceptedKey::Tab,
            full: None,
            picker_count: 0,
        }
    }
}

impl AcceptKeys {
    pub fn from_settings(settings: &lokalbot_core::Settings) -> Self {
        use lokalbot_core::settings::{CotypingAcceptKey, CotypingFullAcceptKey};
        let accept = match settings.cotyping_accept_key {
            CotypingAcceptKey::Tab => InterceptedKey::Tab,
            CotypingAcceptKey::RightArrow => InterceptedKey::RightArrow,
        };
        let full = match settings.cotyping_full_accept_key {
            CotypingFullAcceptKey::Backtick => Some(InterceptedKey::Backtick),
            CotypingFullAcceptKey::RightArrow => Some(InterceptedKey::RightArrow),
            CotypingFullAcceptKey::DoubleTap | CotypingFullAcceptKey::Off => None,
        };
        Self {
            accept,
            full: full.filter(|key| *key != accept),
            picker_count: 0,
        }
    }

    pub fn with_picker_count(mut self, count: usize) -> Self {
        self.picker_count = count.min(5) as u8;
        self
    }

    pub fn taken(&self) -> Vec<InterceptedKey> {
        let mut keys = vec![self.accept, InterceptedKey::Escape];
        keys.extend(self.full);
        for digit in 1..=self.picker_count.min(5) {
            keys.push(InterceptedKey::Digit(digit));
        }
        keys
    }

    pub fn takes(&self, key: InterceptedKey) -> bool {
        if key == self.accept || key == InterceptedKey::Escape || self.full == Some(key) {
            return true;
        }
        matches!(key, InterceptedKey::Digit(d) if d >= 1 && d <= self.picker_count.min(5))
    }

    pub fn is_full(&self, key: InterceptedKey) -> Option<bool> {
        if key == self.accept {
            Some(false)
        } else if self.full == Some(key) {
            Some(true)
        } else {
            None
        }
    }

    pub fn picker_index(&self, key: InterceptedKey) -> Option<usize> {
        match key {
            InterceptedKey::Digit(d) if d >= 1 && d <= self.picker_count.min(5) => {
                Some(usize::from(d - 1))
            }
            _ => None,
        }
    }
}

pub struct KeyInterceptor {
    #[cfg(target_os = "linux")]
    inner: LinuxKeys,
    #[cfg(windows)]
    inner: win32::Hook,
}

#[cfg(target_os = "linux")]
enum LinuxKeys {
    X11(x11::Grabber),
    InputMethod(input_method::Handle),
}

impl KeyInterceptor {
    pub fn start(handler: impl Fn(InterceptedKey) + Send + Sync + 'static) -> anyhow::Result<Self> {
        let handler: KeyHandler = Arc::new(handler);
        #[cfg(target_os = "linux")]
        {
            if let Support::Unavailable(reason) = support() {
                anyhow::bail!(reason);
            }
            Ok(Self {
                inner: if crate::session::is_wayland() {
                    LinuxKeys::InputMethod(input_method::attach_keys(handler)?)
                } else {
                    LinuxKeys::X11(x11::Grabber::start(handler)?)
                },
            })
        }
        #[cfg(windows)]
        {
            Ok(Self {
                inner: win32::Hook::start(handler)?,
            })
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = handler;
            anyhow::bail!("Autocomplete is not available on this system.")
        }
    }

    pub fn set_keys(&self, keys: AcceptKeys) {
        #[cfg(target_os = "linux")]
        match &self.inner {
            LinuxKeys::X11(grabber) => grabber.set_keys(keys),
            LinuxKeys::InputMethod(handle) => handle.set_keys(keys),
        }
        #[cfg(windows)]
        self.inner.set_keys(keys);
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = keys;
    }

    pub fn set_active(&self, active: bool) {
        #[cfg(target_os = "linux")]
        match &self.inner {
            LinuxKeys::X11(grabber) => grabber.set_active(active),
            LinuxKeys::InputMethod(handle) => handle.set_active(active),
        }
        #[cfg(windows)]
        self.inner.set_active(active);
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = active;
    }

    pub fn pass_through(&self, key: InterceptedKey) {
        #[cfg(target_os = "linux")]
        match &self.inner {
            LinuxKeys::X11(grabber) => grabber.pass_through(key),
            LinuxKeys::InputMethod(handle) => handle.pass_through(key),
        }
        #[cfg(windows)]
        self.inner.pass_through(key);
        #[cfg(not(any(windows, target_os = "linux")))]
        let _ = key;
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edit {
    pub text: String,
    pub backward: usize,
    pub forward: usize,
}

pub fn insert(field: &FieldSnapshot, edit: &Edit) -> anyhow::Result<()> {
    let text = edit.text.replace('\r', "");
    if text.is_empty() && edit.backward == 0 && edit.forward == 0 {
        return Ok(());
    }
    anyhow::ensure!(
        edit.backward <= 64 && edit.forward <= 64,
        "an accept never deletes more than 64 characters"
    );
    let edit = Edit {
        text,
        backward: edit.backward,
        forward: edit.forward,
    };
    #[cfg(target_os = "linux")]
    {
        if field.target.input_method {
            input_method::insert(field, &edit)
        } else {
            atspi::insert(field, &edit)
        }
    }
    #[cfg(windows)]
    {
        win32::insert(field, &edit)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (field, edit);
        anyhow::bail!("Typing into other apps is not available on this system.")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeWindow {
    X11(u32),
    Win32(isize),
}

pub fn prepare_overlay(window: NativeWindow, exclude_from_capture: bool) -> anyhow::Result<()> {
    match window {
        #[cfg(target_os = "linux")]
        NativeWindow::X11(id) => {
            let _ = exclude_from_capture;
            x11::prepare_overlay(id)
        }
        #[cfg(windows)]
        NativeWindow::Win32(hwnd) => win32::prepare_overlay(hwnd, exclude_from_capture),
        _ => {
            let _ = exclude_from_capture;
            Ok(())
        }
    }
}

pub fn place_overlay(window: NativeWindow, frame: Option<Rect>) -> anyhow::Result<()> {
    match window {
        #[cfg(target_os = "linux")]
        NativeWindow::X11(id) => x11::place_overlay(id, frame),
        #[cfg(windows)]
        NativeWindow::Win32(hwnd) => win32::place_overlay(hwnd, frame),
        _ => {
            let _ = frame;
            Ok(())
        }
    }
}

pub fn scale_at(rect: &Rect) -> Option<f32> {
    #[cfg(windows)]
    {
        win32::scale_at(rect)
    }
    #[cfg(not(windows))]
    {
        let _ = rect;
        None
    }
}

pub fn screen_containing(rect: &Rect) -> Option<Rect> {
    #[cfg(target_os = "linux")]
    {
        x11::screen_containing(rect)
    }
    #[cfg(windows)]
    {
        win32::screen_containing(rect)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = rect;
        None
    }
}

pub fn sample_luminance(rect: &Rect, field: Option<Rect>) -> Option<f32> {
    #[cfg(target_os = "linux")]
    {
        x11::sample_luminance(rect, field)
    }
    #[cfg(windows)]
    {
        win32::sample_luminance(rect, field)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = (rect, field);
        None
    }
}

#[cfg(any(windows, test))]
fn safearray_1d_count(
    dims: u32,
    elem_size: u32,
    expected_elem_size: usize,
    lower: i32,
    upper: i32,
) -> Option<usize> {
    if dims != 1 || expected_elem_size == 0 || elem_size as usize != expected_elem_size {
        return None;
    }
    if upper < lower {
        return Some(0);
    }
    let span = i64::from(upper) - i64::from(lower) + 1;
    let count = usize::try_from(span).ok()?;
    let byte_len = count.checked_mul(expected_elem_size)?;
    if byte_len > isize::MAX as usize {
        return None;
    }
    Some(count)
}

#[cfg(any(windows, test))]
unsafe fn copy_unaligned_elements<T: Copy>(data: *const u8, count: usize) -> Vec<T> {
    if data.is_null() || count == 0 {
        return Vec::new();
    }
    let elem_size = std::mem::size_of::<T>();
    let mut values = Vec::with_capacity(count);
    for i in 0..count {
        let value = unsafe { data.add(i * elem_size).cast::<T>().read_unaligned() };
        values.push(value);
    }
    values
}

#[cfg(any(windows, test))]
struct HookDispatchState {
    handler: KeyHandler,
    active: Arc<std::sync::atomic::AtomicBool>,
    thread_id: u32,
    installed: bool,
    keys: AcceptKeys,
    taken: [bool; 9],
}

#[cfg(any(windows, test))]
struct HookDispatchOutcome {
    take: bool,
    wake_thread: Option<u32>,
}

#[cfg(any(windows, test))]
fn key_slot(key: InterceptedKey) -> usize {
    match key {
        InterceptedKey::Tab => 0,
        InterceptedKey::Escape => 1,
        InterceptedKey::RightArrow => 2,
        InterceptedKey::Backtick => 3,
        InterceptedKey::Digit(d) => 3 + usize::from(d.clamp(1, 5)),
    }
}

#[cfg(any(windows, test))]
fn dispatch_keyboard_hook_event<T>(
    cell: &std::cell::RefCell<Option<T>>,
    extract: impl Fn(&mut T) -> &mut HookDispatchState,
    key: InterceptedKey,
    pressed: bool,
    released: bool,
    modifiers_down: impl FnOnce() -> bool,
) -> HookDispatchOutcome {
    use std::sync::atomic::Ordering;

    enum FirstPass {
        Done(HookDispatchOutcome),
        CheckModifiers,
    }

    let first = {
        let Ok(mut guard) = cell.try_borrow_mut() else {
            return HookDispatchOutcome {
                take: false,
                wake_thread: None,
            };
        };
        let Some(outer) = guard.as_mut() else {
            return HookDispatchOutcome {
                take: false,
                wake_thread: None,
            };
        };
        let state = extract(outer);
        if !state.installed {
            FirstPass::Done(HookDispatchOutcome {
                take: false,
                wake_thread: None,
            })
        } else {
            let active = state.active.load(Ordering::SeqCst);
            let slot = key_slot(key);
            if state.taken[slot] {
                if released {
                    state.taken[slot] = false;
                    let wake = (!active && state.taken == [false; 9]).then_some(state.thread_id);
                    FirstPass::Done(HookDispatchOutcome {
                        take: true,
                        wake_thread: wake,
                    })
                } else if pressed && (!active || !state.keys.takes(key)) {
                    FirstPass::Done(HookDispatchOutcome {
                        take: true,
                        wake_thread: None,
                    })
                } else if active && pressed && state.keys.takes(key) {
                    FirstPass::CheckModifiers
                } else {
                    FirstPass::Done(HookDispatchOutcome {
                        take: false,
                        wake_thread: None,
                    })
                }
            } else if active && pressed && state.keys.takes(key) {
                FirstPass::CheckModifiers
            } else {
                FirstPass::Done(HookDispatchOutcome {
                    take: false,
                    wake_thread: None,
                })
            }
        }
    };

    match first {
        FirstPass::Done(outcome) => outcome,
        FirstPass::CheckModifiers => {
            if modifiers_down() {
                return HookDispatchOutcome {
                    take: false,
                    wake_thread: None,
                };
            }
            let handler = {
                let Ok(mut guard) = cell.try_borrow_mut() else {
                    return HookDispatchOutcome {
                        take: false,
                        wake_thread: None,
                    };
                };
                let Some(outer) = guard.as_mut() else {
                    return HookDispatchOutcome {
                        take: false,
                        wake_thread: None,
                    };
                };
                let state = extract(outer);
                if !state.installed
                    || !state.active.load(Ordering::SeqCst)
                    || !state.keys.takes(key)
                {
                    return HookDispatchOutcome {
                        take: false,
                        wake_thread: None,
                    };
                }
                state.taken[key_slot(key)] = true;
                Arc::clone(&state.handler)
            };
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                handler(key);
            }));
            HookDispatchOutcome {
                take: true,
                wake_thread: None,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    #[test]
    fn the_primary_key_wins_and_settings_map_to_keys() {
        use lokalbot_core::Settings;
        use lokalbot_core::settings::{CotypingAcceptKey, CotypingFullAcceptKey};
        let defaults = AcceptKeys::from_settings(&Settings::default());
        assert_eq!(defaults, AcceptKeys::default());
        assert_eq!(defaults.is_full(InterceptedKey::Tab), Some(false));
        assert_eq!(defaults.is_full(InterceptedKey::Backtick), None);
        assert_eq!(defaults.is_full(InterceptedKey::RightArrow), None);
        assert!(defaults.takes(InterceptedKey::Escape));
        assert!(!defaults.takes(InterceptedKey::RightArrow));
        let backtick = AcceptKeys::from_settings(&Settings {
            cotyping_full_accept_key: CotypingFullAcceptKey::Backtick,
            ..Settings::default()
        });
        assert_eq!(backtick.is_full(InterceptedKey::Backtick), Some(true));
        let same = AcceptKeys::from_settings(&Settings {
            cotyping_accept_key: CotypingAcceptKey::RightArrow,
            cotyping_full_accept_key: CotypingFullAcceptKey::RightArrow,
            ..Settings::default()
        });
        assert_eq!(same.is_full(InterceptedKey::RightArrow), Some(false));
        assert_eq!(same.full, None);
        let off = AcceptKeys::from_settings(&Settings {
            cotyping_full_accept_key: CotypingFullAcceptKey::Off,
            ..Settings::default()
        });
        assert_eq!(off.taken(), [InterceptedKey::Tab, InterceptedKey::Escape]);
    }

    #[test]
    fn safearray_helpers_check_dims_elemsize_bounds_and_unaligned_reads() {
        assert_eq!(safearray_1d_count(0, 8, 8, 0, 3), None);
        assert_eq!(safearray_1d_count(2, 8, 8, 0, 3), None);
        assert_eq!(safearray_1d_count(1, 4, 8, 0, 3), None);
        assert_eq!(safearray_1d_count(1, 8, 0, 0, 3), None);
        assert_eq!(safearray_1d_count(1, 8, 8, 5, 2), Some(0));
        assert_eq!(safearray_1d_count(1, 8, 8, 0, 3), Some(4));
        assert_eq!(safearray_1d_count(1, 4, 4, -2, 2), Some(5));
        assert_eq!(
            safearray_1d_count(1, 4, 4, i32::MIN, 0),
            Some((i64::from(i32::MAX) + 2) as usize)
        );

        let mut buf = vec![0x55u8];
        for v in [1.5f64, 2.25, 3.75, 4.5] {
            buf.extend_from_slice(&v.to_ne_bytes());
        }
        let unaligned_ptr = unsafe { buf.as_ptr().add(1) };
        assert_ne!(unaligned_ptr as usize % align_of::<f64>(), 0);
        let vals: Vec<f64> = unsafe { copy_unaligned_elements(unaligned_ptr, 4) };
        assert_eq!(vals, vec![1.5, 2.25, 3.75, 4.5]);
        let empty: Vec<f64> = unsafe { copy_unaligned_elements(std::ptr::null(), 4) };
        assert!(empty.is_empty());
    }

    #[test]
    fn keyboard_hook_dispatch_survives_reentry_active_borrow_and_handler_panic() {
        thread_local! {
            static CELL: RefCell<Option<HookDispatchState>> = const { RefCell::new(None) };
        }

        let active = Arc::new(AtomicBool::new(true));
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_in_handler = Arc::clone(&calls);
        let handler: KeyHandler = Arc::new(move |key| {
            let n = calls_in_handler.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                let nested = CELL.with(|cell| {
                    dispatch_keyboard_hook_event(
                        cell,
                        |s| s,
                        InterceptedKey::Escape,
                        true,
                        false,
                        || false,
                    )
                });
                assert!(nested.take);
            } else {
                assert_eq!(key, InterceptedKey::Escape);
            }
        });
        CELL.with(|cell| {
            *cell.borrow_mut() = Some(HookDispatchState {
                handler,
                active: Arc::clone(&active),
                thread_id: 77,
                installed: true,
                keys: AcceptKeys::default(),
                taken: [false; 9],
            });
        });

        let outcome = CELL.with(|cell| {
            dispatch_keyboard_hook_event(cell, |s| s, InterceptedKey::Tab, true, false, || false)
        });
        assert!(outcome.take);
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        CELL.with(|cell| {
            let _held = cell.borrow_mut();
            let during_borrow = dispatch_keyboard_hook_event(
                cell,
                |s| s,
                InterceptedKey::Tab,
                true,
                false,
                || false,
            );
            assert!(!during_borrow.take);
            assert_eq!(during_borrow.wake_thread, None);
        });

        active.store(false, Ordering::SeqCst);
        let rel_tab = CELL.with(|cell| {
            dispatch_keyboard_hook_event(cell, |s| s, InterceptedKey::Tab, false, true, || false)
        });
        assert!(rel_tab.take);
        assert_eq!(rel_tab.wake_thread, None);
        let rel_esc = CELL.with(|cell| {
            dispatch_keyboard_hook_event(cell, |s| s, InterceptedKey::Escape, false, true, || false)
        });
        assert!(rel_esc.take);
        assert_eq!(rel_esc.wake_thread, Some(77));

        active.store(true, Ordering::SeqCst);
        CELL.with(|cell| {
            cell.borrow_mut().as_mut().unwrap().handler = Arc::new(|_| panic!("boom"));
        });
        let panicked = CELL.with(|cell| {
            dispatch_keyboard_hook_event(cell, |s| s, InterceptedKey::Tab, true, false, || false)
        });
        assert!(panicked.take);

        CELL.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }

    #[test]
    fn site_refusal_blocks_private_windows_excluded_domains_and_unverifiable_browsers() {
        let policy = ReadPolicy {
            enabled: true,
            excluded_domains: vec!["bank.example.com".into()],
            capture_excluded_domains: vec!["vault.example.org".into()],
            ..ReadPolicy::default()
        };
        assert_eq!(
            site_refusal(
                &policy,
                "Google Chrome",
                "google-chrome",
                "Inbox - Incognito",
                Some("https://mail.example.com"),
            ),
            Some(policy::reasons::EXCLUDED_SITE)
        );
        assert_eq!(
            site_refusal(
                &policy,
                "Google Chrome",
                "google-chrome",
                "Banking",
                Some("https://app.bank.example.com/transfer"),
            ),
            Some(policy::reasons::EXCLUDED_SITE)
        );
        assert_eq!(
            site_refusal(
                &policy,
                "Google Chrome",
                "google-chrome",
                "Vault",
                Some("https://vault.example.org/items"),
            ),
            Some(policy::reasons::EXCLUDED_SITE)
        );
        assert_eq!(
            site_refusal(&policy, "Google Chrome", "google-chrome", "Tab", None),
            Some(policy::reasons::UNVERIFIABLE_SITE)
        );
        assert_eq!(
            site_refusal(
                &policy,
                "Google Chrome",
                "google-chrome",
                "Docs",
                Some("https://docs.example.com/a"),
            ),
            None
        );
        assert_eq!(
            site_refusal(&policy, "Notes", "notes", "Scratchpad", None),
            None
        );
    }

    #[test]
    fn refresh_site_check_replaces_stale_cached_browser_url_and_title() {
        let policy = ReadPolicy {
            enabled: true,
            excluded_domains: vec!["bank.example.com".into()],
            ..ReadPolicy::default()
        };
        let mut cached_title = "Docs".to_string();
        let mut cached_url = Some("https://docs.example.com/page".to_string());
        assert_eq!(
            refresh_site_check(
                &policy,
                "Google Chrome",
                "google-chrome",
                &mut cached_title,
                &mut cached_url,
                "Online Banking".to_string(),
                Some("https://app.bank.example.com/transfer".to_string()),
            ),
            Some(policy::reasons::EXCLUDED_SITE)
        );
        assert_eq!(cached_title, "Online Banking");
        assert_eq!(
            cached_url.as_deref(),
            Some("https://app.bank.example.com/transfer")
        );

        let mut cached_title = "Docs".to_string();
        let mut cached_url = Some("https://docs.example.com/page".to_string());
        assert_eq!(
            refresh_site_check(
                &policy,
                "Google Chrome",
                "google-chrome",
                &mut cached_title,
                &mut cached_url,
                "New Tab - Incognito".to_string(),
                Some("https://docs.example.com/page".to_string()),
            ),
            Some(policy::reasons::EXCLUDED_SITE)
        );

        let mut cached_title = "Docs".to_string();
        let mut cached_url = Some("https://docs.example.com/page".to_string());
        assert_eq!(
            refresh_site_check(
                &policy,
                "Google Chrome",
                "google-chrome",
                &mut cached_title,
                &mut cached_url,
                "Unknown Tab".to_string(),
                None,
            ),
            Some(policy::reasons::UNVERIFIABLE_SITE)
        );
        assert_eq!(cached_url, None);
    }
}
