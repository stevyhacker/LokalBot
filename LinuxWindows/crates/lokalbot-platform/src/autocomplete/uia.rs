// Contains code ported from Cotabby (https://github.com/FuJacob/cotabby),
// copyright the Cotabby authors, under the GNU AGPL v3.0
// (LICENSES/AGPL-3.0.txt). Modified for LokalBot since 18 October 2026.
// See THIRD_PARTY_NOTICES.md.

use std::ffi::c_void;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use parking_lot::Mutex;
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    SAFEARRAY,
};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetDim, SafeArrayGetElemsize,
    SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VT_I4, VT_R4, VT_R8, VariantClear};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationElement,
    IUIAutomationEventHandler, IUIAutomationEventHandler_Impl,
    IUIAutomationFocusChangedEventHandler, IUIAutomationFocusChangedEventHandler_Impl,
    IUIAutomationTextPattern, IUIAutomationTextRange, IUIAutomationTreeWalker,
    IUIAutomationValuePattern, TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start,
    TextUnit_Character, TreeScope_Descendants, TreeScope_Element, UIA_BackgroundColorAttributeId,
    UIA_BoundingRectanglePropertyId, UIA_ButtonControlTypeId, UIA_ComboBoxControlTypeId,
    UIA_ControlTypePropertyId, UIA_DocumentControlTypeId, UIA_EVENT_ID, UIA_EditControlTypeId,
    UIA_FontNameAttributeId, UIA_FontSizeAttributeId, UIA_ForegroundColorAttributeId,
    UIA_HasKeyboardFocusPropertyId, UIA_HyperlinkControlTypeId, UIA_ImageControlTypeId,
    UIA_IsOffscreenPropertyId, UIA_IsPasswordPropertyId, UIA_MenuBarControlTypeId,
    UIA_MenuControlTypeId, UIA_NamePropertyId, UIA_PaneControlTypeId, UIA_ScrollBarControlTypeId,
    UIA_TEXTATTRIBUTE_ID, UIA_Text_TextChangedEventId, UIA_Text_TextSelectionChangedEventId,
    UIA_TextControlTypeId, UIA_TextPatternId, UIA_TitleBarControlTypeId, UIA_ToolBarControlTypeId,
    UIA_TreeControlTypeId, UIA_ValuePatternId, UIA_WindowControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW,
    GetWindowTextLengthW, GetWindowTextW,
};
use windows_core::{BSTR, Ref, implement};

use super::geometry::{FieldStyle, Rect, Rgb};
use super::policy::{self, FlickerGate, PollBackoff, ReadPolicy, reasons};
use super::visible::{self, NodeKind, VisibleSource};
use super::{
    Capability, FieldSnapshot, FocusHandler, FocusSnapshot, InsertTarget, SelectionSnapshot,
};

pub(super) mod focused;

const POLL_INTERVAL: Duration = Duration::from_millis(200);
const COALESCE: Duration = Duration::from_millis(8);
const PROVIDER_TIMEOUT_MS: u32 = 1_000;
const VISIBLE_BUDGET: Duration = Duration::from_millis(120);
const ES_MULTILINE: i32 = 0x0004;

enum Command {
    Policy(ReadPolicy),
    Refresh,
    Focus,
    Text,
    Stop,
}

#[implement(IUIAutomationFocusChangedEventHandler)]
struct FocusEvents {
    commands: Sender<Command>,
}

impl IUIAutomationFocusChangedEventHandler_Impl for FocusEvents_Impl {
    fn HandleFocusChangedEvent(
        &self,
        _sender: Ref<IUIAutomationElement>,
    ) -> windows_core::Result<()> {
        let _ = self.commands.send(Command::Focus);
        Ok(())
    }
}

#[implement(IUIAutomationEventHandler)]
struct TextEvents {
    commands: Sender<Command>,
}

impl IUIAutomationEventHandler_Impl for TextEvents_Impl {
    fn HandleAutomationEvent(
        &self,
        _sender: Ref<IUIAutomationElement>,
        _event: UIA_EVENT_ID,
    ) -> windows_core::Result<()> {
        let _ = self.commands.send(Command::Text);
        Ok(())
    }
}

pub(super) struct Watcher {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
    limitation: Arc<Mutex<Option<String>>>,
}

impl Watcher {
    pub(super) fn start(policy: ReadPolicy, handler: FocusHandler) -> anyhow::Result<Self> {
        let (commands, receiver) = unbounded();
        let (ready_tx, ready_rx) = crossbeam_channel::bounded::<Result<(), String>>(1);
        let limitation = Arc::new(Mutex::new(None));
        let thread_limitation = limitation.clone();
        let thread_commands = commands.clone();
        let thread = std::thread::Builder::new()
            .name("lokalbot-autocomplete-watch".into())
            .spawn(move || {
                if let Err(err) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
                    let _ = ready_tx.send(Err(format!("COM: {err}")));
                    return;
                }
                match Reader::new(policy, thread_commands, thread_limitation) {
                    Ok(mut reader) => {
                        let _ = ready_tx.send(Ok(()));
                        reader.run(receiver, handler);
                        reader.unregister();
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(format!("{err:#}")));
                    }
                }
                unsafe { CoUninitialize() };
            })?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                commands,
                thread: Some(thread),
                limitation,
            }),
            Ok(Err(err)) => {
                let _ = thread.join();
                anyhow::bail!("UI Automation is unavailable: {err}")
            }
            Err(_) => anyhow::bail!("the autocomplete watcher stopped"),
        }
    }

    pub(super) fn set_policy(&self, policy: ReadPolicy) {
        let _ = self.commands.send(Command::Policy(policy));
    }

    pub(super) fn refresh_now(&self) {
        let _ = self.commands.send(Command::Refresh);
    }

    pub(super) fn limitation(&self) -> Option<String> {
        self.limitation.lock().clone()
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Clone, Debug)]
struct Fixed {
    key: String,
    pid: u32,
    app_name: String,
    app_id: String,
    window_title: String,
    url: Option<String>,
    single_line: Option<bool>,
    leading_button_right: Option<f32>,
    is_integrated_terminal: bool,
    is_code_buffer: bool,
    style: Option<FieldStyle>,
    refusal: Option<Refusal>,
}

#[derive(Clone, Debug)]
enum Refusal {
    Blocked(&'static str),
    Selected(Box<SelectionSnapshot>),
    Unsupported(&'static str),
}

struct Reader {
    automation: IUIAutomation,
    walker: IUIAutomationTreeWalker,
    focus_handler: IUIAutomationFocusChangedEventHandler,
    text_handler: IUIAutomationEventHandler,
    policy: ReadPolicy,
    current: Option<IUIAutomationElement>,
    watched: Option<IUIAutomationElement>,
    fixed: Option<Fixed>,
    visible: Option<(String, Option<String>)>,
    logged_glyph_key: Option<String>,
    latched_secure: std::collections::HashSet<String>,
    last: FocusSnapshot,
    gate: FlickerGate,
    backoff: PollBackoff,
    own_pid: u32,
    limitation: Arc<Mutex<Option<String>>>,
}

impl Reader {
    fn new(
        policy: ReadPolicy,
        commands: Sender<Command>,
        limitation: Arc<Mutex<Option<String>>>,
    ) -> anyhow::Result<Self> {
        unsafe {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                    .context("could not create UI Automation")?;
            if let Ok(timeouts) = windows_core::Interface::cast::<IUIAutomation2>(&automation) {
                let _ = timeouts.SetConnectionTimeout(PROVIDER_TIMEOUT_MS);
                let _ = timeouts.SetTransactionTimeout(PROVIDER_TIMEOUT_MS);
            }
            let walker = automation.ControlViewWalker()?;
            let focus_handler: IUIAutomationFocusChangedEventHandler = FocusEvents {
                commands: commands.clone(),
            }
            .into();
            let text_handler: IUIAutomationEventHandler = TextEvents { commands }.into();
            automation
                .AddFocusChangedEventHandler(None::<&IUIAutomationCacheRequest>, &focus_handler)
                .context("could not follow focus")?;
            Ok(Self {
                automation,
                walker,
                focus_handler,
                text_handler,
                policy,
                current: None,
                watched: None,
                fixed: None,
                visible: None,
                logged_glyph_key: None,
                latched_secure: std::collections::HashSet::new(),
                last: FocusSnapshot::none(),
                gate: FlickerGate::default(),
                backoff: PollBackoff::default(),
                own_pid: std::process::id(),
                limitation,
            })
        }
    }

    fn unregister(&mut self) {
        self.watch_text(None);
        unsafe {
            let _ = self
                .automation
                .RemoveFocusChangedEventHandler(&self.focus_handler);
            let _ = self.automation.RemoveAllEventHandlers();
        }
    }

    fn run(&mut self, receiver: Receiver<Command>, handler: FocusHandler) {
        self.follow_focus();
        self.deliver(&handler);
        loop {
            let timeout = POLL_INTERVAL * self.backoff.stride();
            let dirty = match receiver.recv_timeout(timeout) {
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => break,
                Ok(command) => {
                    let Some(mut dirty) = self.handle(command) else {
                        break;
                    };
                    let until = Instant::now() + COALESCE;
                    while let Ok(command) = receiver.recv_deadline(until) {
                        let Some(changed) = self.handle(command) else {
                            return;
                        };
                        dirty |= changed;
                    }
                    dirty
                }
                Err(RecvTimeoutError::Timeout) => {
                    self.follow_focus();
                    true
                }
            };
            if dirty {
                let changed = self.deliver(&handler);
                self.backoff.record(changed);
            }
        }
    }

    fn handle(&mut self, command: Command) -> Option<bool> {
        Some(match command {
            Command::Stop => return None,
            Command::Policy(policy) => {
                self.policy = policy;
                self.fixed = None;
                self.visible = None;
                self.backoff.reset();
                true
            }
            Command::Refresh | Command::Text => {
                self.backoff.reset();
                true
            }
            Command::Focus => {
                self.follow_focus();
                self.backoff.reset();
                true
            }
        })
    }

    fn follow_focus(&mut self) {
        let mut focused = unsafe { self.automation.GetFocusedElement() }.ok();
        if focused.as_ref().is_none_or(|el| !is_editable_control(el)) {
            if let Some(current) = &self.current
                && is_still_focused_in_foreground(current)
            {
                focused = Some(current.clone());
            } else if let Some(webview) = crate::activity::detached_webview_window_for_foreground()
                && let Some(inner) = self.focused_inside_window(webview)
            {
                focused = Some(inner);
            }
        }
        let same = match (&focused, &self.current) {
            (Some(a), Some(b)) => {
                unsafe { self.automation.CompareElements(a, b) }.is_ok_and(|same| same.as_bool())
            }
            (None, None) => true,
            _ => false,
        };
        if same {
            return;
        }
        self.current = focused.clone();
        self.fixed = None;
        self.visible = None;
        self.logged_glyph_key = None;
        self.watch_text(focused);
    }

    fn focused_inside_window(
        &self,
        hwnd: windows::Win32::Foundation::HWND,
    ) -> Option<IUIAutomationElement> {
        unsafe {
            let root = self.automation.ElementFromHandle(hwnd).ok()?;
            let condition = self
                .automation
                .CreatePropertyCondition(UIA_HasKeyboardFocusPropertyId, &VARIANT::from(true))
                .ok()?;
            root.FindFirst(TreeScope_Descendants, &condition).ok()
        }
    }

    fn watch_text(&mut self, element: Option<IUIAutomationElement>) {
        unsafe {
            if let Some(old) = self.watched.take() {
                for event in [
                    UIA_Text_TextChangedEventId,
                    UIA_Text_TextSelectionChangedEventId,
                ] {
                    let _ = self.automation.RemoveAutomationEventHandler(
                        event,
                        &old,
                        &self.text_handler,
                    );
                }
            }
            let Some(element) = element else {
                return;
            };
            if element.CurrentProcessId().ok() == Some(self.own_pid as i32) {
                return;
            }
            let mut added = false;
            for event in [
                UIA_Text_TextChangedEventId,
                UIA_Text_TextSelectionChangedEventId,
            ] {
                added |= self
                    .automation
                    .AddAutomationEventHandler(
                        event,
                        &element,
                        TreeScope_Element,
                        None::<&IUIAutomationCacheRequest>,
                        &self.text_handler,
                    )
                    .is_ok();
            }
            if added {
                self.watched = Some(element);
            }
        }
    }

    fn deliver(&mut self, handler: &FocusHandler) -> bool {
        let snapshot = self.read();
        if !self.gate.apply(&snapshot) || snapshot == self.last {
            return false;
        }
        self.last = snapshot.clone();
        handler(snapshot);
        true
    }

    fn read(&mut self) -> FocusSnapshot {
        let Some(element) = self.current.clone() else {
            return FocusSnapshot::none();
        };
        if !self.policy.enabled {
            return FocusSnapshot::none();
        }
        let mut fixed = match &self.fixed {
            Some(fixed) => {
                let mut refreshed = fixed.clone();
                if refreshed.refusal.is_none() {
                    let fresh_title = foreground_title(refreshed.pid).unwrap_or_default();
                    let fresh_url =
                        if crate::privacy::is_browser(&refreshed.app_name, &refreshed.app_id) {
                            unsafe { self.document_url(&element) }
                        } else {
                            None
                        };
                    if let Some(reason) = super::refresh_site_check(
                        &self.policy,
                        &refreshed.app_name,
                        &refreshed.app_id,
                        &mut refreshed.window_title,
                        &mut refreshed.url,
                        fresh_title,
                        fresh_url,
                    ) {
                        refreshed.refusal = Some(Refusal::Blocked(reason));
                    }
                }
                refreshed
            }
            None => match self.read_fixed(&element) {
                Some(fixed) => {
                    let cacheable = !matches!(
                        fixed.refusal,
                        Some(Refusal::Blocked(
                            reasons::EXCLUDED_SITE | reasons::UNVERIFIABLE_SITE
                        ))
                    );
                    if cacheable {
                        self.fixed = Some(fixed.clone());
                    }
                    fixed
                }
                None => return FocusSnapshot::none(),
            },
        };
        if fixed.refusal.is_none()
            && let Some(reason) = super::site_refusal(
                &self.policy,
                &fixed.app_name,
                &fixed.app_id,
                &fixed.window_title,
                fixed.url.as_deref(),
            )
        {
            fixed.refusal = Some(Refusal::Blocked(reason));
        }
        let refusal = match fixed.refusal.clone() {
            Some(refusal) => Err(refusal),
            None => self.read_text(&element, &fixed),
        };
        match refusal {
            Ok(mut field) => {
                field.visible_text = self.visible_text(&element, &field);
                FocusSnapshot {
                    app_name: fixed.app_name.clone(),
                    app_id: fixed.app_id.clone(),
                    capability: Capability::Supported,
                    field: Some(field),
                    focus_key: Some(fixed.key.clone()),
                    selection: None,
                }
            }
            Err(Refusal::Selected(selection)) => FocusSnapshot::blocked_selection(
                &fixed.app_name,
                &fixed.app_id,
                Some(fixed.key.clone()),
                *selection,
            ),
            Err(Refusal::Blocked(reason)) => FocusSnapshot::blocked(
                &fixed.app_name,
                &fixed.app_id,
                reason,
                Some(fixed.key.clone()),
            ),
            Err(Refusal::Unsupported(reason)) => {
                FocusSnapshot::unsupported(&fixed.app_name, &fixed.app_id, reason)
            }
        }
    }

    fn read_fixed(&mut self, element: &IUIAutomationElement) -> Option<Fixed> {
        unsafe {
            let pid = element.CurrentProcessId().ok()? as u32;
            let mut fixed = Fixed {
                key: runtime_key(element).unwrap_or_default(),
                pid,
                app_name: String::new(),
                app_id: String::new(),
                window_title: String::new(),
                url: None,
                single_line: None,
                leading_button_right: None,
                is_integrated_terminal: false,
                is_code_buffer: false,
                style: None,
                refusal: None,
            };
            if pid == self.own_pid {
                fixed.app_name = "LokalBot".into();
                fixed.app_id = crate::privacy::SELF_APP_ID.into();
                fixed.refusal = Some(Refusal::Unsupported("Off in LokalBot."));
                return Some(fixed);
            }
            let (name, id) = crate::activity::effective_app_for_pid(pid)
                .unwrap_or_else(|| ("Unknown app".into(), String::new()));
            fixed.app_name = name;
            fixed.app_id = id;
            let host_app = crate::activity::host_app_for_pid(pid);
            let disallowed = if !self.policy.allows_app(&fixed.app_name, &fixed.app_id) {
                Some((fixed.app_name.clone(), fixed.app_id.clone()))
            } else if let Some((host_name, host_id)) = host_app
                && !self.policy.allows_app(&host_name, &host_id)
            {
                fixed.app_name = host_name.clone();
                fixed.app_id = host_id.clone();
                Some((host_name, host_id))
            } else {
                None
            };
            if let Some((blocked_name, blocked_id)) = disallowed {
                fixed.refusal = Some(Refusal::Unsupported(
                    if policy::is_terminal_app(&blocked_name, &blocked_id) {
                        reasons::TERMINAL
                    } else {
                        reasons::EXCLUDED_APP
                    },
                ));
                return Some(fixed);
            }
            let control = element.CurrentControlType().unwrap_or_default();
            let password = element.CurrentIsPassword().is_ok_and(|b| b.as_bool());
            let name = bstr(element.CurrentName());
            let help = bstr(element.CurrentHelpText());
            let kind = bstr(element.CurrentLocalizedControlType());
            let aria = bstr(element.CurrentAriaRole());
            let detected_secure =
                password || policy::is_secure_field([name.as_str(), help.as_str(), kind.as_str()]);
            if detected_secure && !fixed.key.is_empty() {
                if self.latched_secure.len() >= 64 && !self.latched_secure.contains(&fixed.key) {
                    self.latched_secure.clear();
                }
                self.latched_secure.insert(fixed.key.clone());
            }
            if detected_secure
                || (!fixed.key.is_empty() && self.latched_secure.contains(&fixed.key))
            {
                fixed.refusal = Some(Refusal::Blocked(reasons::SECURE));
                return Some(fixed);
            }
            let text = element
                .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                .ok();
            let read_only = element
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .ok()
                .and_then(|value| value.CurrentIsReadOnly().ok())
                .is_some_and(|b| b.as_bool());
            let editable_kind = control == UIA_EditControlTypeId
                || control == UIA_DocumentControlTypeId
                || control == UIA_ComboBoxControlTypeId;
            if text.is_none() && editable_kind && !read_only {
                *self.limitation.lock() = Some(format!(
                    "{} does not share the text of its fields with accessibility tools, so autocomplete cannot suggest there.",
                    fixed.app_name
                ));
            }
            if text.is_none() || read_only || !editable_kind {
                fixed.refusal = Some(Refusal::Unsupported(reasons::NOT_EDITABLE));
                return Some(fixed);
            }
            *self.limitation.lock() = None;
            if policy::is_search_field([aria.as_str(), kind.as_str()]) {
                fixed.refusal = Some(Refusal::Unsupported(reasons::SEARCH));
                return Some(fixed);
            }
            let automation_id = bstr(element.CurrentAutomationId());
            if policy::is_code_field([name.as_str(), help.as_str(), automation_id.as_str()]) {
                fixed.refusal = Some(Refusal::Unsupported(reasons::CODE_FIELD));
                return Some(fixed);
            }
            let class_name = bstr(element.CurrentClassName());
            if policy::is_inaccessible_editor_placeholder(&name, &class_name) {
                fixed.refusal = Some(Refusal::Unsupported(reasons::NO_SURROUNDING_TEXT));
                return Some(fixed);
            }
            fixed.single_line = single_line(element, control);
            if fixed.single_line != Some(false) {
                fixed.leading_button_right = self.leading_button_right(element);
            }
            fixed.is_integrated_terminal = policy::is_integrated_terminal(&class_name);
            fixed.is_code_buffer =
                policy::is_code_buffer(&fixed.app_id, &fixed.app_name, &class_name, &kind);
            fixed.window_title = foreground_title(pid).unwrap_or_default();
            let window_class = foreground_class(pid).unwrap_or_default();
            if policy::is_windows_file_dialog(&window_class, &fixed.window_title, &automation_id) {
                fixed.refusal = Some(Refusal::Unsupported(reasons::FILE_DIALOG));
                return Some(fixed);
            }
            if crate::privacy::is_browser(&fixed.app_name, &fixed.app_id) {
                fixed.url = self.document_url(element);
            }
            if let Some(reason) = super::site_refusal(
                &self.policy,
                &fixed.app_name,
                &fixed.app_id,
                &fixed.window_title,
                fixed.url.as_deref(),
            ) {
                fixed.refusal = Some(Refusal::Blocked(reason));
                return Some(fixed);
            }
            let single_line_field =
                fixed.single_line != Some(false) && control != UIA_DocumentControlTypeId;
            if fixed.url.is_some()
                && policy::is_search_label_or_id(
                    single_line_field,
                    [name.as_str(), help.as_str()],
                    Some(automation_id.as_str()),
                )
            {
                fixed.refusal = Some(Refusal::Unsupported(reasons::SEARCH));
                return Some(fixed);
            }
            if policy::is_credential_field(
                single_line_field,
                [name.as_str(), help.as_str()],
                Some(automation_id.as_str()),
                None,
            ) {
                fixed.refusal = Some(Refusal::Unsupported(reasons::CREDENTIAL));
                return Some(fixed);
            }
            if self.policy.match_host_style {
                fixed.style = text.as_ref().and_then(|pattern| {
                    let range = caret_range(pattern)?;
                    let doc = pattern.DocumentRange().ok();
                    style_near(&range, doc.as_ref())
                });
            }
            Some(fixed)
        }
    }

    unsafe fn leading_button_right(&self, element: &IUIAutomationElement) -> Option<f32> {
        unsafe {
            let r = element.CurrentBoundingRectangle().ok()?;
            let frame = Rect::new(
                r.left as f32,
                r.top as f32,
                (r.right - r.left) as f32,
                (r.bottom - r.top) as f32,
            );
            if frame.width <= 0.0 || frame.height <= 0.0 || frame.height > 80.0 {
                return None;
            }
            let mut right_edge: Option<f32> = None;
            let mut child = self.walker.GetFirstChildElement(element).ok();
            let mut visited = 0usize;
            while let Some(node) = child {
                visited += 1;
                if visited > 8 {
                    break;
                }
                child = self.walker.GetNextSiblingElement(&node).ok();
                if node.CurrentControlType().ok() != Some(UIA_ButtonControlTypeId) {
                    continue;
                }
                if node.CurrentIsOffscreen().is_ok_and(|b| b.as_bool()) {
                    continue;
                }
                let Ok(cr) = node.CurrentBoundingRectangle() else {
                    continue;
                };
                let button = Rect::new(
                    cr.left as f32,
                    cr.top as f32,
                    (cr.right - cr.left) as f32,
                    (cr.bottom - cr.top) as f32,
                );
                if button.width > 0.0
                    && button.height > 0.0
                    && button.x <= frame.x + 16.0
                    && button.right() < frame.x + frame.width * 0.35
                {
                    right_edge =
                        Some(right_edge.map_or(button.right(), |prev| prev.max(button.right())));
                }
            }
            right_edge
        }
    }

    unsafe fn document_url(&self, element: &IUIAutomationElement) -> Option<String> {
        let mut node = element.clone();
        for _ in 0..40 {
            unsafe {
                if node.CurrentControlType().ok() == Some(UIA_DocumentControlTypeId)
                    && let Ok(value) =
                        node.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                    && let Ok(url) = value.CurrentValue()
                {
                    let url = url.to_string();
                    if url.starts_with("http://") || url.starts_with("https://") {
                        return Some(url);
                    }
                }
                node = self.walker.GetParentElement(&node).ok()?;
            }
        }
        None
    }

    fn read_text(
        &mut self,
        element: &IUIAutomationElement,
        fixed: &Fixed,
    ) -> Result<FieldSnapshot, Refusal> {
        unsafe {
            let pattern = element
                .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                .map_err(|_| Refusal::Unsupported(reasons::NOT_EDITABLE))?;
            let caret = caret_range(&pattern).ok_or(Refusal::Unsupported(reasons::NO_CARET))?;
            if caret
                .CompareEndpoints(
                    TextPatternRangeEndpoint_Start,
                    &caret,
                    TextPatternRangeEndpoint_End,
                )
                .is_ok_and(|order| order != 0)
            {
                if let Some(snapshot) = self.read_selection_snapshot(element, &caret, fixed) {
                    return Err(Refusal::Selected(Box::new(snapshot)));
                }
                return Err(Refusal::Blocked(reasons::SELECTION));
            }
            let doc = pattern.DocumentRange().ok();
            let caret_in_doc_start = doc.as_ref().is_some_and(|doc| {
                caret
                    .CompareEndpoints(
                        TextPatternRangeEndpoint_Start,
                        doc,
                        TextPatternRangeEndpoint_Start,
                    )
                    .is_ok_and(|ord| ord >= 0)
            });
            let caret_in_doc_end = doc.as_ref().is_some_and(|doc| {
                caret
                    .CompareEndpoints(
                        TextPatternRangeEndpoint_End,
                        doc,
                        TextPatternRangeEndpoint_End,
                    )
                    .is_ok_and(|ord| ord <= 0)
            });
            let max_before = policy::MAX_BEFORE_UTF16 as i32 + 1;
            let max_after = policy::MAX_AFTER_UTF16 as i32 + 1;
            let before_range = caret
                .Clone()
                .map_err(|_| Refusal::Unsupported(reasons::NO_CARET))?;
            let moved_back = before_range
                .MoveEndpointByUnit(
                    TextPatternRangeEndpoint_Start,
                    TextUnit_Character,
                    -max_before,
                )
                .unwrap_or(0);
            let mut clamped_before_start = false;
            if caret_in_doc_start
                && let Some(doc) = &doc
                && before_range
                    .CompareEndpoints(
                        TextPatternRangeEndpoint_Start,
                        doc,
                        TextPatternRangeEndpoint_Start,
                    )
                    .is_ok_and(|ord| ord < 0)
            {
                before_range
                    .MoveEndpointByRange(
                        TextPatternRangeEndpoint_Start,
                        doc,
                        TextPatternRangeEndpoint_Start,
                    )
                    .map_err(|_| Refusal::Unsupported(reasons::NO_CARET))?;
                clamped_before_start = true;
            }
            let raw_before_text = normalize_newlines(&bstr(before_range.GetText(-1)));
            let expanded_before =
                expand_inline_mentions(&self.automation, element, &before_range, &raw_before_text);
            let (raw_before, stripped_before) = policy::strip_non_text_glyphs(&expanded_before);
            let after_range = caret
                .Clone()
                .map_err(|_| Refusal::Unsupported(reasons::NO_CARET))?;
            let moved_on = after_range
                .MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, max_after)
                .unwrap_or(0);
            let mut clamped_after_end = false;
            if caret_in_doc_end
                && let Some(doc) = &doc
                && after_range
                    .CompareEndpoints(
                        TextPatternRangeEndpoint_End,
                        doc,
                        TextPatternRangeEndpoint_End,
                    )
                    .is_ok_and(|ord| ord > 0)
            {
                after_range
                    .MoveEndpointByRange(
                        TextPatternRangeEndpoint_End,
                        doc,
                        TextPatternRangeEndpoint_End,
                    )
                    .map_err(|_| Refusal::Unsupported(reasons::NO_CARET))?;
                clamped_after_end = true;
            }
            let (raw_after, stripped_after) =
                policy::strip_non_text_glyphs(&normalize_newlines(&bstr(after_range.GetText(-1))));
            if let Some(code) = stripped_before.or(stripped_after)
                && self.logged_glyph_key.as_deref() != Some(fixed.key.as_str())
            {
                self.logged_glyph_key = Some(fixed.key.clone());
                log::debug!(
                    "autocomplete: stripped non-text glyph U+{code:04X} from {} field",
                    fixed.app_id
                );
            }
            let (before, before_truncated) = policy::bounded_before(
                &raw_before,
                !clamped_before_start && -moved_back >= max_before,
            );
            let after =
                policy::bounded_after(&raw_after, !clamped_after_end && moved_on >= max_after);

            let raw_field_frame = element.CurrentBoundingRectangle().ok().and_then(|r| {
                let rect = Rect::new(
                    r.left as f32,
                    r.top as f32,
                    (r.right - r.left) as f32,
                    (r.bottom - r.top) as f32,
                );
                (rect.width > 0.0 && rect.height > 0.0).then_some(rect)
            });
            let field_frame = self.visible_editor_frame(element, raw_field_frame);
            let mut empty_range = first_rect(caret.GetBoundingRectangles().ok());
            let mut previous = caret.Clone().ok().and_then(|previous| {
                let moved = previous
                    .MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -1)
                    .ok()?;
                if moved != -1 || raw_before.ends_with('\n') {
                    return None;
                }
                first_rect(previous.GetBoundingRectangles().ok())
            });
            let mut origin_stuck = false;
            if let Some(sample) = empty_range.or(previous) {
                let single_candidate = fixed.single_line.unwrap_or_else(|| {
                    field_frame.is_some_and(|frame| frame.height < sample.height * 2.2)
                });
                let need_origin_check = before.contains('\n')
                    || before.chars().filter(|c| !c.is_control()).count() >= 3;
                let need_button_shift = empty_range.is_none()
                    && single_candidate
                    && fixed.leading_button_right.is_some();
                if need_origin_check || need_button_shift {
                    let first = if need_button_shift {
                        pattern
                            .DocumentRange()
                            .ok()
                            .and_then(|doc| first_char_of_range(&doc))
                    } else {
                        first_char_of_range(&before_range)
                    };
                    if let Some(first) = first {
                        if let Some(empty) = empty_range
                            && policy::is_stuck_at_origin_caret(first, empty, &before)
                        {
                            empty_range = None;
                            origin_stuck = true;
                        }
                        if let Some(prev) = previous {
                            if policy::is_stuck_at_origin_caret(first, prev, &before) {
                                previous = None;
                                origin_stuck = true;
                            } else if empty_range.is_none()
                                && single_candidate
                                && let (Some(button_right), Some(frame)) =
                                    (fixed.leading_button_right, field_frame)
                            {
                                previous = Some(policy::translate_for_leading_button(
                                    prev,
                                    first,
                                    frame,
                                    button_right,
                                ));
                            }
                        }
                    }
                }
            }
            let rtl = policy::is_right_to_left(&before);
            let mut caret_rect = policy::choose_caret(empty_range, previous, field_frame, rtl)
                .map(|rect| (rect, true));
            if caret_rect.is_none() && !origin_stuck {
                caret_rect = system_caret(fixed.pid)
                    .filter(|rect| policy::is_plausible_system_caret(*rect, field_frame))
                    .map(|rect| (rect, true));
            }
            let (caret_rect, caret_exact) = match (caret_rect, field_frame) {
                (Some(found), _) => found,
                (None, Some(frame)) => (
                    Rect::new(frame.x + 4.0, frame.y, 1.0, frame.height.clamp(8.0, 22.0)),
                    false,
                ),
                (None, None) => return Err(Refusal::Unsupported(reasons::NO_CARET)),
            };
            let single_line = fixed.single_line.unwrap_or_else(|| {
                field_frame.is_some_and(|frame| frame.height < caret_rect.height * 2.2)
            });
            if single_line && policy::looks_like_address_entry(&format!("{before}{after}")) {
                return Err(Refusal::Unsupported(reasons::CREDENTIAL));
            }
            let style = if self.policy.match_host_style {
                style_near(&caret, doc.as_ref()).or_else(|| fixed.style.clone())
            } else {
                None
            };
            Ok(FieldSnapshot {
                focus_key: fixed.key.clone(),
                app_name: fixed.app_name.clone(),
                app_id: fixed.app_id.clone(),
                pid: fixed.pid,
                window_title: fixed.window_title.clone(),
                before,
                before_truncated,
                after,
                caret: caret_rect,
                caret_exact,
                field_frame,
                single_line,
                is_integrated_terminal: fixed.is_integrated_terminal,
                is_code_buffer: fixed.is_code_buffer,
                url: fixed.url.clone(),
                visible_text: None,
                style,
                target: InsertTarget { pid: fixed.pid },
            })
        }
    }

    fn visible_editor_frame(
        &self,
        element: &IUIAutomationElement,
        raw: Option<Rect>,
    ) -> Option<Rect> {
        if raw.is_some_and(|r| r.width > 16.0 && r.height > 16.0) {
            return raw;
        }
        unsafe {
            let mut current = element.clone();
            for _ in 0..8 {
                let Ok(parent) = self.walker.GetParentElement(&current) else {
                    break;
                };
                if let Ok(r) = parent.CurrentBoundingRectangle() {
                    let rect = Rect::new(
                        r.left as f32,
                        r.top as f32,
                        (r.right - r.left) as f32,
                        (r.bottom - r.top) as f32,
                    );
                    if rect.width > 64.0 && rect.height > 16.0 {
                        return Some(rect);
                    }
                }
                current = parent;
            }
        }
        raw
    }

    unsafe fn read_selection_snapshot(
        &self,
        element: &IUIAutomationElement,
        selection: &IUIAutomationTextRange,
        fixed: &Fixed,
    ) -> Option<SelectionSnapshot> {
        unsafe {
            let selected_raw = selection.GetText(96).ok()?.to_string();
            let (selected_clean, _) = policy::strip_non_text_glyphs(&selected_raw);
            if selected_clean.trim().is_empty() || selected_clean.len() > 96 {
                return None;
            }
            let before_range = selection.Clone().ok()?;
            let _ = before_range.MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                selection,
                TextPatternRangeEndpoint_Start,
            );
            let _ = before_range.MoveEndpointByUnit(
                TextPatternRangeEndpoint_Start,
                TextUnit_Character,
                -200,
            );
            let after_range = selection.Clone().ok()?;
            let _ = after_range.MoveEndpointByRange(
                TextPatternRangeEndpoint_Start,
                selection,
                TextPatternRangeEndpoint_End,
            );
            let _ = after_range.MoveEndpointByUnit(
                TextPatternRangeEndpoint_End,
                TextUnit_Character,
                200,
            );
            let (before, _) = policy::strip_non_text_glyphs(
                &before_range
                    .GetText(200)
                    .ok()
                    .unwrap_or_default()
                    .to_string(),
            );
            let (after, _) = policy::strip_non_text_glyphs(
                &after_range
                    .GetText(200)
                    .ok()
                    .unwrap_or_default()
                    .to_string(),
            );
            let field_frame = element.CurrentBoundingRectangle().ok().and_then(|r| {
                let rect = Rect::new(
                    r.left as f32,
                    r.top as f32,
                    (r.right - r.left) as f32,
                    (r.bottom - r.top) as f32,
                );
                (rect.width > 0.0 && rect.height > 0.0).then_some(rect)
            });
            let exact = first_rect(selection.GetBoundingRectangles().ok());
            let (selection_rect, caret_exact) = match (exact, field_frame) {
                (Some(rect), _) => (rect, true),
                (None, Some(frame)) => (
                    Rect::new(frame.x + 4.0, frame.y, 1.0, frame.height.clamp(8.0, 22.0)),
                    false,
                ),
                (None, None) => return None,
            };
            Some(SelectionSnapshot {
                focus_key: fixed.key.clone(),
                app_name: fixed.app_name.clone(),
                app_id: fixed.app_id.clone(),
                pid: fixed.pid,
                window_title: fixed.window_title.clone(),
                url: fixed.url.clone(),
                selected_text: selected_clean,
                before,
                after,
                selection_rect,
                field_frame,
                caret_exact,
                is_integrated_terminal: fixed.is_integrated_terminal,
                is_code_buffer: fixed.is_code_buffer,
                style: fixed.style.clone(),
                target: InsertTarget { pid: fixed.pid },
            })
        }
    }

    fn visible_text(
        &mut self,
        element: &IUIAutomationElement,
        field: &FieldSnapshot,
    ) -> Option<String> {
        if !self.policy.allows_visible_text(field) {
            return None;
        }
        if let Some((key, text)) = &self.visible
            && *key == field.focus_key
        {
            return text.clone();
        }
        let text = self.capture_visible(element, field);
        self.visible = Some((field.focus_key.clone(), text.clone()));
        text
    }

    fn capture_visible(
        &self,
        element: &IUIAutomationElement,
        field: &FieldSnapshot,
    ) -> Option<String> {
        let field_frame = field.field_frame?;
        unsafe {
            let cache = self.automation.CreateCacheRequest().ok()?;
            for property in [
                UIA_ControlTypePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_IsPasswordPropertyId,
                UIA_NamePropertyId,
            ] {
                cache.AddProperty(property).ok()?;
            }
            let mut node = self.walker.GetParentElement(element).ok()?;
            let mut scope: Option<(IUIAutomationElement, Rect)> = None;
            let mut window: Option<Rect> = None;
            for _ in 0..40 {
                let frame = node.CurrentBoundingRectangle().ok().map(|r| {
                    Rect::new(
                        r.left as f32,
                        r.top as f32,
                        (r.right - r.left) as f32,
                        (r.bottom - r.top) as f32,
                    )
                });
                if scope.is_none()
                    && let Some(frame) = frame
                    && frame.contains_rect(&field_frame)
                    && field_frame.y - frame.y >= 64.0
                {
                    scope = Some((node.clone(), frame));
                }
                if node.CurrentControlType().ok() == Some(UIA_WindowControlTypeId) {
                    window = frame;
                    break;
                }
                match self.walker.GetParentElement(&node) {
                    Ok(parent) => node = parent,
                    Err(_) => break,
                }
            }
            let window_frame = window?;
            let (scope, scope_frame) = scope?;
            let scope = scope.BuildUpdatedCache(&cache).ok()?;
            let mut source = UiaSource {
                walker: &self.walker,
                cache,
                nodes: vec![scope],
                started: Instant::now(),
            };
            visible::capture(
                &mut source,
                &visible::Target {
                    scope: 0,
                    scope_frame,
                    window_frame,
                    field: usize::MAX,
                    field_frame,
                },
            )
        }
    }
}

unsafe fn caret_range(pattern: &IUIAutomationTextPattern) -> Option<IUIAutomationTextRange> {
    unsafe {
        let selection = pattern.GetSelection().ok()?;
        if selection.Length().ok()? < 1 {
            return None;
        }
        selection.GetElement(0).ok()
    }
}

unsafe fn expand_inline_mentions<'a>(
    automation: &IUIAutomation,
    field_element: &IUIAutomationElement,
    range: &IUIAutomationTextRange,
    raw: &'a str,
) -> std::borrow::Cow<'a, str> {
    let total = raw.matches('\u{FFFC}').count();
    if total == 0 {
        return std::borrow::Cow::Borrowed(raw);
    }
    let Ok(search) = (unsafe { range.Clone() }) else {
        return std::borrow::Cow::Borrowed(raw);
    };
    let needle = BSTR::from("\u{FFFC}");
    let limit = total.min(8);
    let mut from_end: Vec<Option<String>> = Vec::with_capacity(limit);
    for _ in 0..limit {
        let Ok(found) = (unsafe { search.FindText(&needle, true, false) }) else {
            break;
        };
        let label = unsafe { inline_mention_label(automation, field_element, &found) };
        from_end.push(label);
        let progressed = unsafe {
            search
                .CompareEndpoints(
                    TextPatternRangeEndpoint_End,
                    &found,
                    TextPatternRangeEndpoint_Start,
                )
                .is_ok_and(|ord| ord > 0)
                && search
                    .MoveEndpointByRange(
                        TextPatternRangeEndpoint_End,
                        &found,
                        TextPatternRangeEndpoint_Start,
                    )
                    .is_ok()
        };
        if !progressed {
            break;
        }
    }
    if from_end.is_empty() || from_end.iter().all(Option::is_none) {
        return std::borrow::Cow::Borrowed(raw);
    }
    let resolved = from_end.len();
    let first_resolved = total.saturating_sub(resolved);
    let mut seen = 0usize;
    let mut out = String::with_capacity(raw.len() + 16);
    for c in raw.chars() {
        if c == '\u{FFFC}' {
            if seen >= first_resolved
                && let Some(Some(label)) = from_end.get(total - 1 - seen)
            {
                out.push_str(label);
            } else {
                out.push(c);
            }
            seen += 1;
        } else {
            out.push(c);
        }
    }
    std::borrow::Cow::Owned(out)
}

unsafe fn inline_mention_label(
    automation: &IUIAutomation,
    field_element: &IUIAutomationElement,
    found: &IUIAutomationTextRange,
) -> Option<String> {
    unsafe {
        let enclosing = found.GetEnclosingElement().ok()?;
        if automation
            .CompareElements(&enclosing, field_element)
            .is_ok_and(|same| same.as_bool())
        {
            return None;
        }
        if enclosing.CurrentControlType().ok() == Some(UIA_ImageControlTypeId) {
            return None;
        }
        let name = bstr(enclosing.CurrentName());
        let trimmed = name.trim();
        let len = trimmed.chars().count();
        if (2..=40).contains(&len)
            && (trimmed.starts_with('@') || trimmed.starts_with('#'))
            && !trimmed
                .chars()
                .any(|c| c.is_control() || c == '\n' || c == '\r')
        {
            Some(trimmed.to_string())
        } else {
            None
        }
    }
}

unsafe fn style_near(
    caret: &IUIAutomationTextRange,
    doc: Option<&IUIAutomationTextRange>,
) -> Option<FieldStyle> {
    unsafe {
        let range = caret.Clone().ok()?;
        let moved_back = range
            .MoveEndpointByUnit(TextPatternRangeEndpoint_Start, TextUnit_Character, -1)
            .ok()
            == Some(-1);
        let escaped_start = moved_back
            && doc.is_some_and(|doc| {
                range
                    .CompareEndpoints(
                        TextPatternRangeEndpoint_Start,
                        doc,
                        TextPatternRangeEndpoint_Start,
                    )
                    .is_ok_and(|ord| ord < 0)
            });
        if escaped_start {
            let _ = range.MoveEndpointByRange(
                TextPatternRangeEndpoint_Start,
                caret,
                TextPatternRangeEndpoint_Start,
            );
        }
        if !moved_back || escaped_start {
            let moved_fwd = range
                .MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, 1)
                .ok()
                == Some(1);
            if moved_fwd
                && doc.is_some_and(|doc| {
                    range
                        .CompareEndpoints(
                            TextPatternRangeEndpoint_End,
                            doc,
                            TextPatternRangeEndpoint_End,
                        )
                        .is_ok_and(|ord| ord > 0)
                })
            {
                let _ = range.MoveEndpointByRange(
                    TextPatternRangeEndpoint_End,
                    caret,
                    TextPatternRangeEndpoint_End,
                );
            }
        }
        let attribute = |id: UIA_TEXTATTRIBUTE_ID| range.GetAttributeValue(id).ok();
        let style = FieldStyle {
            font_family: attribute(UIA_FontNameAttributeId)
                .and_then(|v| variant_text(v))
                .filter(|f| !f.is_empty()),
            font_points: attribute(UIA_FontSizeAttributeId)
                .and_then(|v| variant_f64(v))
                .map(|size| size as f32)
                .filter(|size| *size > 0.0),
            color: attribute(UIA_ForegroundColorAttributeId)
                .and_then(|v| variant_i32(v))
                .map(colorref),
            background: attribute(UIA_BackgroundColorAttributeId)
                .and_then(|v| variant_i32(v))
                .map(colorref),
        };
        (style != FieldStyle::default()).then_some(style)
    }
}

fn colorref(value: i32) -> Rgb {
    let value = value as u32;
    Rgb {
        r: (value & 0xff) as u8,
        g: ((value >> 8) & 0xff) as u8,
        b: ((value >> 16) & 0xff) as u8,
    }
}

unsafe fn single_line(
    element: &IUIAutomationElement,
    control: windows::Win32::UI::Accessibility::UIA_CONTROLTYPE_ID,
) -> Option<bool> {
    if control == UIA_DocumentControlTypeId {
        return Some(false);
    }
    unsafe {
        let hwnd = element.CurrentNativeWindowHandle().ok()?;
        if hwnd.0.is_null() {
            return None;
        }
        let class = bstr(element.CurrentClassName()).to_lowercase();
        if class == "edit" || class.starts_with("richedit") {
            return Some(GetWindowLongW(hwnd, GWL_STYLE) & ES_MULTILINE == 0);
        }
    }
    None
}

fn foreground_title(pid: u32) -> Option<String> {
    unsafe {
        let window = GetForegroundWindow();
        if !crate::activity::window_owns_pid(window, pid) {
            return None;
        }
        let length = GetWindowTextLengthW(window);
        if length <= 0 {
            return Some(String::new());
        }
        let mut buffer = vec![0u16; length as usize + 1];
        let copied = GetWindowTextW(window, &mut buffer);
        Some(String::from_utf16_lossy(&buffer[..copied.max(0) as usize]))
    }
}

fn foreground_class(pid: u32) -> Option<String> {
    unsafe {
        let window = GetForegroundWindow();
        if !crate::activity::window_owns_pid(window, pid) {
            return None;
        }
        let mut buffer = [0u16; 256];
        let copied = GetClassNameW(window, &mut buffer);
        if copied <= 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buffer[..copied as usize]))
    }
}

fn system_caret(pid: u32) -> Option<Rect> {
    unsafe {
        let window = GetForegroundWindow();
        let thread = crate::activity::window_thread_for_pid(window, pid)?;
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        GetGUIThreadInfo(thread, &mut info).ok()?;
        if info.hwndCaret.0.is_null() {
            return None;
        }
        let caret = info.rcCaret;
        let mut origin = POINT {
            x: caret.left,
            y: caret.top,
        };
        if !ClientToScreen(info.hwndCaret, &mut origin).as_bool() {
            return None;
        }
        let height = (caret.bottom - caret.top) as f32;
        (height > 0.0).then(|| Rect::new(origin.x as f32, origin.y as f32, 0.0, height))
    }
}

fn normalize_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

fn bstr(value: windows_core::Result<windows_core::BSTR>) -> String {
    value.map(|text| text.to_string()).unwrap_or_default()
}

unsafe fn runtime_key(element: &IUIAutomationElement) -> Option<String> {
    unsafe {
        let array = element.GetRuntimeId().ok()?;
        let values: Vec<i32> = read_array(array);
        Some(
            values
                .iter()
                .map(|v| format!("{v:x}"))
                .collect::<Vec<_>>()
                .join("."),
        )
    }
}

fn is_editable_control(element: &IUIAutomationElement) -> bool {
    let Ok(control) = (unsafe { element.CurrentControlType() }) else {
        return false;
    };
    control == UIA_EditControlTypeId
        || control == UIA_DocumentControlTypeId
        || control == UIA_ComboBoxControlTypeId
}

fn is_still_focused_in_foreground(element: &IUIAutomationElement) -> bool {
    unsafe {
        let Ok(pid) = element.CurrentProcessId() else {
            return false;
        };
        if !element.CurrentHasKeyboardFocus().is_ok_and(|b| b.as_bool()) {
            return false;
        }
        let fg = GetForegroundWindow();
        crate::activity::window_owns_pid(fg, pid as u32)
    }
}

unsafe fn first_char_of_range(range: &IUIAutomationTextRange) -> Option<Rect> {
    unsafe {
        let probe = range.Clone().ok()?;
        probe
            .MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                &probe,
                TextPatternRangeEndpoint_Start,
            )
            .ok()?;
        let moved = probe
            .MoveEndpointByUnit(TextPatternRangeEndpoint_End, TextUnit_Character, 1)
            .ok()?;
        if moved != 1 {
            return None;
        }
        first_rect(probe.GetBoundingRectangles().ok())
    }
}

unsafe fn first_rect(array: Option<*mut SAFEARRAY>) -> Option<Rect> {
    let values: Vec<f64> = unsafe { read_array(array?) };
    let quad = values.get(..4)?;
    let rect = Rect::new(
        quad[0] as f32,
        quad[1] as f32,
        quad[2] as f32,
        quad[3] as f32,
    );
    (rect.height > 0.0).then_some(rect)
}

unsafe fn read_array<T: Copy>(array: *mut SAFEARRAY) -> Vec<T> {
    if array.is_null() {
        return Vec::new();
    }
    unsafe {
        let dims = SafeArrayGetDim(array);
        let elem_size = SafeArrayGetElemsize(array);
        let mut values = Vec::new();
        if let (Ok(lower), Ok(upper)) = (SafeArrayGetLBound(array, 1), SafeArrayGetUBound(array, 1))
            && let Some(count) =
                super::safearray_1d_count(dims, elem_size, size_of::<T>(), lower, upper)
            && count > 0
        {
            let mut data: *mut c_void = std::ptr::null_mut();
            if SafeArrayAccessData(array, &mut data).is_ok() {
                if !data.is_null() {
                    values = super::copy_unaligned_elements::<T>(data.cast::<u8>(), count);
                }
                let _ = SafeArrayUnaccessData(array);
            }
        }
        let _ = SafeArrayDestroy(array);
        values
    }
}

unsafe fn variant_text(mut value: VARIANT) -> Option<String> {
    unsafe {
        let inner = &value.Anonymous.Anonymous;
        let text = (inner.vt == VT_BSTR).then(|| inner.Anonymous.bstrVal.to_string());
        let _ = VariantClear(&mut value);
        text
    }
}

unsafe fn variant_f64(mut value: VARIANT) -> Option<f64> {
    unsafe {
        let inner = &value.Anonymous.Anonymous;
        let number = if inner.vt == VT_R8 {
            Some(inner.Anonymous.dblVal)
        } else if inner.vt == VT_R4 {
            Some(f64::from(inner.Anonymous.fltVal))
        } else if inner.vt == VT_I4 {
            Some(f64::from(inner.Anonymous.lVal))
        } else {
            None
        };
        let _ = VariantClear(&mut value);
        number
    }
}

unsafe fn variant_i32(mut value: VARIANT) -> Option<i32> {
    unsafe {
        let inner = &value.Anonymous.Anonymous;
        let number = (inner.vt == VT_I4).then(|| inner.Anonymous.lVal);
        let _ = VariantClear(&mut value);
        number
    }
}

struct UiaSource<'a> {
    walker: &'a IUIAutomationTreeWalker,
    cache: IUIAutomationCacheRequest,
    nodes: Vec<IUIAutomationElement>,
    started: Instant,
}

impl VisibleSource for UiaSource<'_> {
    type Id = usize;

    fn node(&mut self, id: &usize) -> Option<visible::Node> {
        let element = self.nodes.get(*id)?;
        unsafe {
            let control = element.CachedControlType().ok()?;
            let password = element.CachedIsPassword().is_ok_and(|b| b.as_bool());
            let kind = if password {
                NodeKind::Excluded
            } else if control == UIA_TextControlTypeId {
                NodeKind::StaticText
            } else if control == UIA_HyperlinkControlTypeId {
                NodeKind::Link
            } else if [
                UIA_EditControlTypeId,
                UIA_ComboBoxControlTypeId,
                UIA_ToolBarControlTypeId,
                UIA_MenuBarControlTypeId,
                UIA_MenuControlTypeId,
                UIA_TreeControlTypeId,
                UIA_TitleBarControlTypeId,
                UIA_ScrollBarControlTypeId,
            ]
            .contains(&control)
            {
                NodeKind::Excluded
            } else if [
                UIA_DocumentControlTypeId,
                UIA_PaneControlTypeId,
                UIA_WindowControlTypeId,
            ]
            .contains(&control)
            {
                NodeKind::ClippingContainer
            } else {
                NodeKind::Container
            };
            let frame = element.CachedBoundingRectangle().ok().map(|r| {
                Rect::new(
                    r.left as f32,
                    r.top as f32,
                    (r.right - r.left) as f32,
                    (r.bottom - r.top) as f32,
                )
            });
            Some(visible::Node {
                kind,
                frame: frame.filter(|f| f.width > 0.0 && f.height > 0.0),
                hidden: element.CachedIsOffscreen().is_ok_and(|b| b.as_bool()),
            })
        }
    }

    fn children(&mut self, id: &usize) -> Vec<usize> {
        let Some(element) = self.nodes.get(*id).cloned() else {
            return Vec::new();
        };
        let mut children = Vec::new();
        unsafe {
            let mut child = self
                .walker
                .GetFirstChildElementBuildCache(&element, &self.cache)
                .ok();
            while let Some(current) = child {
                if children.len() >= 80 || !self.within_budget() {
                    break;
                }
                child = self
                    .walker
                    .GetNextSiblingElementBuildCache(&current, &self.cache)
                    .ok();
                self.nodes.push(current);
                children.push(self.nodes.len() - 1);
            }
        }
        children
    }

    fn text(&mut self, id: &usize) -> Option<String> {
        let element = self.nodes.get(*id)?;
        let name = unsafe { element.CachedName() }.ok()?.to_string();
        (!name.trim().is_empty()).then_some(name)
    }

    fn within_budget(&self) -> bool {
        self.started.elapsed() < VISIBLE_BUDGET
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colorrefs_are_bgr() {
        assert_eq!(colorref(0x0000_00ff), Rgb { r: 255, g: 0, b: 0 });
        assert_eq!(colorref(0x00ff_0000), Rgb { r: 0, g: 0, b: 255 });
    }

    #[test]
    fn newlines_are_normalized() {
        assert_eq!(normalize_newlines("a\r\nb\rc\n"), "a\nb\nc\n");
    }

    #[test]
    fn the_watcher_starts_and_stops_without_a_desktop() {
        let policy = ReadPolicy {
            enabled: true,
            ..Default::default()
        };
        let watcher = Watcher::start(policy, Arc::new(|focus| eprintln!("focus: {focus:?}")));
        match watcher {
            Ok(watcher) => {
                std::thread::sleep(Duration::from_millis(300));
                drop(watcher);
            }
            Err(err) => eprintln!("no UI Automation here: {err:#}"),
        }
    }
}
