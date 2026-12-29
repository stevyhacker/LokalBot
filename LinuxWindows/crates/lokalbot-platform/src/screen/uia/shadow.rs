mod editor;
mod watch;

pub(crate) use watch::Watch;

use super::{
    AgileReference, ComScope, HWND, IUIAutomation, IUIAutomationElement, UiaReader, VARIANT,
    window_rect,
};
use crate::shadow::{Commit, Control, Effect, Issue, Outcome, Result, Selection};
use crate::{FrontApp, activity, privacy};
use editor::Editor;
use std::time::{Duration, Instant};
use windows::Win32::UI::Accessibility::{
    IUIAutomationRangeValuePattern, IUIAutomationTextPattern, IUIAutomationTogglePattern,
    TextPatternRangeEndpoint_End, TextPatternRangeEndpoint_Start, ToggleState_Off, ToggleState_On,
    TreeScope_Descendants, UIA_ButtonControlTypeId, UIA_CheckBoxControlTypeId,
    UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_GroupControlTypeId, UIA_NamePropertyId,
    UIA_RangeValuePatternId, UIA_SliderControlTypeId, UIA_StatusBarControlTypeId,
    UIA_TextPatternId, UIA_TogglePatternId, UIA_ToolBarControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::BSTR;

impl From<windows::core::Error> for Issue {
    fn from(_: windows::core::Error) -> Self {
        Self::Unavailable
    }
}

#[derive(Clone, Copy, PartialEq)]
enum App {
    Notepad,
    Word,
    Writer,
}

fn identify(pid: u32, excluded: &[String]) -> Result<(App, u64)> {
    let image = activity::process_image(pid).ok_or(Issue::Unavailable)?;
    let name = image
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(Issue::Unsupported)?;
    if privacy::is_excluded_app(name, name, excluded) {
        return Err(Issue::Private);
    }
    let path = image.to_string_lossy().to_ascii_lowercase();
    let drive = std::env::var("SystemDrive").map_err(|_| Issue::Unavailable)?;
    if drive.len() != 2 || !drive.ends_with(':') {
        return Err(Issue::Unsupported);
    }
    let Some(path) = path.strip_prefix(&drive.to_ascii_lowercase()) else {
        return Err(Issue::Unsupported);
    };
    let app = match path {
        r"\windows\system32\notepad.exe"
        | r"\windows\notepad.exe"
        | r"\windows\syswow64\notepad.exe" => App::Notepad,
        p if p.starts_with(r"\program files\windowsapps\microsoft.windowsnotepad_")
            && p.ends_with(r"\notepad\notepad.exe") =>
        {
            App::Notepad
        }
        p if (p.starts_with(r"\program files\microsoft office\")
            || p.starts_with(r"\program files (x86)\microsoft office\"))
            && p.ends_with(r"\winword.exe") =>
        {
            App::Word
        }
        r"\program files\libreoffice\program\soffice.bin"
        | r"\program files (x86)\libreoffice\program\soffice.bin" => App::Writer,
        _ => return Err(Issue::Unsupported),
    };
    Ok((
        app,
        activity::process_creation_time(pid).ok_or(Issue::Unavailable)?,
    ))
}

#[derive(PartialEq)]
enum Document {
    Text(Editor),
    Rich {
        text: String,
        prefix: String,
        selection: String,
    },
}

fn document(root: HWND, field: &IUIAutomationElement, app: App) -> Result<Document> {
    unsafe {
        let kind = field.CurrentControlType()?;
        if field.CurrentIsPassword()?.as_bool()
            || !field.CurrentHasKeyboardFocus()?.as_bool()
            || super::super::privacy::names_a_secret(&field.CurrentName()?.to_string())
        {
            return Err(Issue::Private);
        }
        if app == App::Notepad
            && (kind == UIA_EditControlTypeId || kind == UIA_DocumentControlTypeId)
        {
            return Editor::read(root, field).map(Document::Text);
        }
        if kind != UIA_DocumentControlTypeId {
            return Err(Issue::Unsupported);
        }
        let pattern: IUIAutomationTextPattern = field.GetCurrentPatternAs(UIA_TextPatternId)?;
        let ranges = pattern.GetSelection()?;
        if ranges.Length()? != 1 {
            return Err(Issue::Ambiguous);
        }
        let range = ranges.GetElement(0)?;
        let all = pattern.DocumentRange()?;
        let text = all.GetText(16385)?.to_string();
        if text.encode_utf16().count() > 16_384 || privacy::redact(&text).1 != 0 {
            return Err(Issue::Private);
        }
        all.MoveEndpointByRange(
            TextPatternRangeEndpoint_End,
            &range,
            TextPatternRangeEndpoint_Start,
        )?;
        Ok(Document::Rich {
            text,
            prefix: all.GetText(16385)?.to_string(),
            selection: range.GetText(16385)?.to_string(),
        })
    }
}

impl Document {
    fn select(
        &self,
        root: HWND,
        field: &IUIAutomationElement,
        app: App,
        motion: Selection,
        commit: Commit<'_>,
    ) -> Result<Outcome> {
        let Self::Rich {
            text,
            prefix,
            selection,
        } = self
        else {
            let Self::Text(editor) = self else {
                return Err(Issue::Unsupported);
            };
            return editor.select(root, field, motion, commit);
        };
        let end = prefix.encode_utf16().count() + selection.encode_utf16().count();
        let desired = motion.resolve(text, end, true)?;
        let units = text.encode_utf16().collect::<Vec<_>>();
        let before = String::from_utf16(&units[..desired.start]).map_err(|_| Issue::Unsupported)?;
        let phrase = String::from_utf16(&units[desired]).map_err(|_| Issue::Unsupported)?;
        unsafe {
            let pattern: IUIAutomationTextPattern = field.GetCurrentPatternAs(UIA_TextPatternId)?;
            let all = pattern.DocumentRange()?;
            let target = match motion {
                Selection::Phrase(_) => all
                    .FindText(&BSTR::from(phrase.as_str()), false, false)
                    .map_err(|_| Issue::Unsupported)?,
                Selection::Clear => {
                    let ranges = pattern.GetSelection()?;
                    if ranges.Length()? != 1 {
                        return Err(Issue::Ambiguous);
                    }
                    let range = ranges.GetElement(0)?;
                    range.MoveEndpointByRange(
                        TextPatternRangeEndpoint_Start,
                        &range,
                        TextPatternRangeEndpoint_End,
                    )?;
                    range
                }
                Selection::All | Selection::Start | Selection::End => {
                    return Err(Issue::Unsupported);
                }
            };
            all.MoveEndpointByRange(
                TextPatternRangeEndpoint_End,
                &target,
                TextPatternRangeEndpoint_Start,
            )?;
            if all.GetText(16385)?.to_string() != before
                || target.GetText(16385)?.to_string() != phrase
                || document(root, field, app)? != *self
            {
                return Err(Issue::Changed);
            }
            let expected = Self::Rich {
                text: text.clone(),
                prefix: before,
                selection: phrase,
            };
            commit.authorize()?;
            let _ = target.Select();
            verify(|| document(root, field, app).is_ok_and(|actual| actual == expected))?;
        }
        Ok(Outcome::Selected)
    }
}

fn check(element: &IUIAutomationElement, pid: u32) -> Result<()> {
    unsafe {
        if element.CurrentProcessId()? as u32 != pid
            || element.CurrentIsOffscreen()?.as_bool()
            || !element.CurrentIsEnabled()?.as_bool()
            || element.CurrentIsPassword()?.as_bool()
        {
            return Err(Issue::Unavailable);
        }
    }
    Ok(())
}

fn context(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    field: &IUIAutomationElement,
    control: Option<Control>,
) -> Result<()> {
    unsafe {
        let walker = automation.ControlViewWalker()?;
        let mut node = field.clone();
        let mut trusted = control.is_none();
        for _ in 0..24 {
            node = walker.GetParentElement(&node)?;
            if automation.CompareElements(&node, root)?.as_bool() {
                return if trusted {
                    Ok(())
                } else {
                    Err(Issue::Unsupported)
                };
            }
            if control.is_some() {
                let role = node.CurrentControlType()?;
                let label = node.CurrentName()?.to_string();
                if role == UIA_DocumentControlTypeId || role == UIA_EditControlTypeId {
                    return Err(Issue::Private);
                }
                check(&node, field.CurrentProcessId()? as u32)?;
                trusted |= match control {
                    Some(Control::ZoomIn | Control::ZoomOut) => role == UIA_StatusBarControlTypeId,
                    _ => {
                        role == UIA_ToolBarControlTypeId
                            || (role == UIA_GroupControlTypeId
                                && matches!(label.as_str(), "Font" | "Formatting" | "Home"))
                    }
                };
            }
        }
    }
    Err(Issue::Changed)
}

#[derive(Clone, Copy, PartialEq)]
enum Value {
    Toggle(bool),
    Zoom(f64),
}

fn value(element: &IUIAutomationElement, control: Control) -> Result<Value> {
    unsafe {
        let kind = element.CurrentControlType()?;
        if matches!(control, Control::ZoomIn | Control::ZoomOut) {
            if kind != UIA_SliderControlTypeId {
                return Err(Issue::Unsupported);
            }
            let range: IUIAutomationRangeValuePattern =
                element.GetCurrentPatternAs(UIA_RangeValuePatternId)?;
            if range.CurrentIsReadOnly()?.as_bool() {
                return Err(Issue::Unsupported);
            }
            return Ok(Value::Zoom(range.CurrentValue()?));
        }
        if kind != UIA_ButtonControlTypeId && kind != UIA_CheckBoxControlTypeId {
            return Err(Issue::Unsupported);
        }
        let toggle: IUIAutomationTogglePattern =
            element.GetCurrentPatternAs(UIA_TogglePatternId)?;
        let state = toggle.CurrentToggleState()?;
        if state != ToggleState_On && state != ToggleState_Off {
            return Err(Issue::Ambiguous);
        }
        Ok(Value::Toggle(state == ToggleState_On))
    }
}

fn find(
    automation: &IUIAutomation,
    root: &IUIAutomationElement,
    pid: u32,
    control: Control,
) -> Result<Option<IUIAutomationElement>> {
    let name = match control {
        Control::ZoomIn | Control::ZoomOut => "Zoom",
        _ => control.name(),
    };
    unsafe {
        let condition = automation
            .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(BSTR::from(name)))?;
        let elements = root.FindAll(TreeScope_Descendants, &condition)?;
        let mut found = None;
        let count = elements.Length()?;
        if count > 12 {
            return Err(Issue::Ambiguous);
        }
        for index in 0..count {
            let node = elements.GetElement(index)?;
            if check(&node, pid).is_err()
                || context(automation, root, &node, Some(control)).is_err()
                || value(&node, control).is_err()
            {
                continue;
            }
            if found.replace(node).is_some() {
                return Err(Issue::Ambiguous);
            }
        }
        Ok(found)
    }
}

type Handle = AgileReference<IUIAutomationElement>;

struct Bound {
    control: Control,
    element: Handle,
    value: Value,
}

pub(crate) struct Target {
    reader: UiaReader,
    app: App,
    started: u64,
    root: Handle,
    field: Handle,
    document: Document,
    controls: Vec<Bound>,
}

fn verify(mut expected: impl FnMut() -> bool) -> Result<()> {
    let deadline = Instant::now() + Duration::from_millis(350);
    loop {
        if expected() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(Issue::Unverified);
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}

struct LiveDocument {
    pid: u32,
    hwnd: HWND,
    automation: IUIAutomation,
    root: IUIAutomationElement,
    field: IUIAutomationElement,
}

impl Target {
    pub(crate) fn bind(front: &FrontApp, excluded: &[String]) -> Result<Self> {
        let _com = ComScope::enter();
        let pid = front.pid.ok_or(Issue::Unavailable)?;
        let (app, started) = identify(pid, excluded)?;
        if app == App::Writer && !front.title.ends_with("LibreOffice Writer") {
            return Err(Issue::Unsupported);
        }
        let mut reader = UiaReader::new();
        let automation = reader.automation()?;
        let hwnd = HWND(front.window.ok_or(Issue::Unavailable)? as usize as *mut _);
        unsafe {
            if GetForegroundWindow() != hwnd {
                return Err(Issue::Changed);
            }
            let root = automation.ElementFromHandle(hwnd)?;
            let field = automation.GetFocusedElement()?;
            check(&root, pid)?;
            check(&field, pid)?;
            context(&automation, &root, &field, None)?;
            let document = document(hwnd, &field, app)?;
            let mut controls = Vec::new();
            for control in [
                Control::Bold,
                Control::Italic,
                Control::Underline,
                Control::ZoomIn,
            ] {
                if app == App::Notepad && control != Control::ZoomIn {
                    continue;
                }
                if let Some(element) = find(&automation, &root, pid, control)? {
                    controls.push(Bound {
                        control,
                        element: Handle::new(&element)?,
                        value: value(&element, control)?,
                    });
                }
            }
            Ok(Self {
                reader,
                app,
                started,
                root: Handle::new(&root)?,
                field: Handle::new(&field)?,
                document,
                controls,
            })
        }
    }

    fn bound(&self, control: Control) -> Option<&Bound> {
        let lookup = match control {
            Control::ZoomOut => Control::ZoomIn,
            other => other,
        };
        self.controls.iter().find(|bound| bound.control == lookup)
    }

    pub(crate) fn supports(&self, control: Control) -> bool {
        self.bound(control).is_some()
    }

    pub(crate) fn can_insert(&self) -> bool {
        matches!(&self.document, Document::Text(editor) if editor.can_insert())
    }

    fn inspect(&mut self, front: &FrontApp) -> Result<LiveDocument> {
        let pid = front.pid.ok_or(Issue::Unavailable)?;
        if identify(pid, &[])? != (self.app, self.started) {
            return Err(Issue::Changed);
        }
        let automation = self.reader.automation()?;
        let hwnd = HWND(front.window.ok_or(Issue::Changed)? as usize as *mut _);
        unsafe {
            let root = automation.ElementFromHandle(hwnd)?;
            let field = automation.GetFocusedElement()?;
            if GetForegroundWindow() != hwnd
                || !automation
                    .CompareElements(&root, &self.root.resolve()?)?
                    .as_bool()
                || !automation
                    .CompareElements(&field, &self.field.resolve()?)?
                    .as_bool()
            {
                return Err(Issue::Changed);
            }
            check(&root, pid)?;
            check(&field, pid)?;
            context(&automation, &root, &field, None)?;
            if document(hwnd, &field, self.app)? != self.document {
                return Err(Issue::Changed);
            }
            Ok(LiveDocument {
                pid,
                hwnd,
                automation,
                root,
                field,
            })
        }
    }

    pub(crate) fn validate(&mut self, front: &FrontApp) -> Result<()> {
        let _com = ComScope::enter();
        self.inspect(front).map(drop)
    }

    pub(crate) fn perform(mut self, effect: Effect, commit: Commit<'_>) -> Result<Outcome> {
        let _com = ComScope::enter();
        let LiveDocument {
            pid,
            hwnd,
            automation,
            root,
            field,
        } = self.inspect(commit.front)?;
        unsafe {
            let (control, desired) = match effect {
                Effect::Select(selection) => {
                    return self
                        .document
                        .select(hwnd, &field, self.app, selection, commit);
                }
                Effect::Insert(text) => {
                    let Document::Text(editor) = self.document else {
                        return Err(Issue::Unsupported);
                    };
                    return editor.insert(hwnd, &field, &text, commit);
                }
                Effect::Show(control) => (control, None),
                Effect::Change(control, desired) => (control, desired),
            };
            let bound = self.bound(control).ok_or(Issue::Unsupported)?;
            let element = find(&automation, &root, pid, control)?.ok_or(Issue::Changed)?;
            if !automation
                .CompareElements(&element, &bound.element.resolve()?)?
                .as_bool()
                || value(&element, control)? != bound.value
                || document(hwnd, &field, self.app)? != self.document
            {
                return Err(Issue::Changed);
            }
            if matches!(effect, Effect::Show(_)) {
                let rect =
                    window_rect(element.CurrentBoundingRectangle()?).ok_or(Issue::Unavailable)?;
                commit.check()?;
                return Ok(Outcome::Located(control, rect));
            }
            match bound.value {
                Value::Toggle(checked) => {
                    if desired == Some(checked) {
                        commit.check()?;
                        return Ok(Outcome::AlreadySet(control, checked));
                    }
                    let pattern: IUIAutomationTogglePattern =
                        element.GetCurrentPatternAs(UIA_TogglePatternId)?;
                    commit.authorize()?;
                    let _ = pattern.Toggle();
                    verify(|| value(&element, control) == Ok(Value::Toggle(!checked)))?;
                    Ok(Outcome::Toggled(control, !checked))
                }
                Value::Zoom(before) => {
                    let range: IUIAutomationRangeValuePattern =
                        element.GetCurrentPatternAs(UIA_RangeValuePatternId)?;
                    let delta = if control == Control::ZoomIn {
                        10.0
                    } else {
                        -10.0
                    };
                    let next = before + delta;
                    if !next.is_finite()
                        || next < range.CurrentMinimum()?
                        || next > range.CurrentMaximum()?
                    {
                        return Err(Issue::Unsupported);
                    }
                    commit.authorize()?;
                    let _ = range.SetValue(next);
                    verify(|| value(&element, control) == Ok(Value::Zoom(next)))?;
                    Ok(Outcome::Zoomed(control))
                }
            }
        }
    }
}
