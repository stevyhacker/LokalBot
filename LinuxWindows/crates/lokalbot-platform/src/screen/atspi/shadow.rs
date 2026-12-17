mod x11;
mod zoom;

use super::{
    ACCESSIBLE, APPLICATION, AtspiReader, COORD_SCREEN, CallError, Connection, Node, TEXT,
    has_state, is_secure, role, state,
};
use crate::shadow::{Commit, Control, Effect, Issue, Outcome, Result, Selection};
use crate::{FrontApp, privacy, screen::WindowRect};
use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

pub(crate) use x11::Watch;

pub(crate) fn verify_client(front: &FrontApp) -> Result<()> {
    let (x, window) = x11::verified_window(front)?;
    if !x11::has_input_focus(&x, window) {
        return Err(Issue::Changed);
    }
    Ok(())
}

const ROOT_PANE: u32 = 46;
const TOOL_BAR: u32 = 63;
const MENU_BAR: u32 = 34;
const ENABLED: u32 = 8;
const CHECKED: u32 = 4;
const INDETERMINATE: u32 = 32;
const ACTION: &str = "org.a11y.atspi.Action";
const EDIT: &str = "org.a11y.atspi.EditableText";
const MAX_FIELD: i32 = 16_384;

impl From<CallError> for Issue {
    fn from(_: CallError) -> Self {
        Self::Unavailable
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum App {
    Writer,
    Mousepad,
    Gedit,
    Evince,
}

impl App {
    fn identify(front: &FrontApp) -> Result<Self> {
        let pid = front.pid.ok_or(Issue::Unavailable)?;
        let path =
            std::fs::read_link(format!("/proc/{pid}/exe")).map_err(|_| Issue::Unavailable)?;
        match path.to_str() {
            Some(
                "/usr/lib/libreoffice/program/soffice.bin"
                | "/usr/lib64/libreoffice/program/soffice.bin",
            ) if front.title.ends_with("LibreOffice Writer") => Ok(Self::Writer),
            Some("/usr/bin/mousepad") => Ok(Self::Mousepad),
            Some("/usr/bin/gedit") => Ok(Self::Gedit),
            Some("/usr/bin/evince") => Ok(Self::Evince),
            _ => Err(Issue::Unsupported),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InsertLength {
    Utf8Bytes,
    Utf16Units,
    Characters,
}

impl InsertLength {
    fn from_toolkit(name: Option<&str>) -> Self {
        let lower = name.unwrap_or("").to_ascii_lowercase();
        if lower.contains("gtk") {
            Self::Utf8Bytes
        } else if lower.contains("qt") {
            Self::Utf16Units
        } else {
            Self::Characters
        }
    }

    fn count(self, text: &str) -> i32 {
        match self {
            Self::Utf8Bytes => text.len() as i32,
            Self::Utf16Units => text.encode_utf16().count() as i32,
            Self::Characters => text.chars().count() as i32,
        }
    }
}

#[derive(PartialEq)]
struct Field {
    node: Node,
    text: String,
    caret: i32,
    selection: Option<(i32, i32)>,
}

impl Field {
    fn read(bus: &Connection, node: &Node, require_focus: bool) -> Result<Self> {
        let states = node.states(bus)?;
        if (require_focus && !has_state(&states, state::FOCUSED))
            || ![state::EDITABLE, state::SHOWING, ENABLED]
                .into_iter()
                .all(|s| has_state(&states, s))
            || is_secure(role::TEXT, &[Some(&node.name(bus)?)])
        {
            return Err(Issue::Private);
        }
        let count: i32 = node.property(bus, TEXT, "CharacterCount")?;
        if !(0..=MAX_FIELD).contains(&count) {
            return Err(Issue::Unsupported);
        }
        let caret: i32 = node.property(bus, TEXT, "CaretOffset")?;
        let selection = match node.call::<_, i32>(bus, TEXT, "GetNSelections", &())? {
            0 => None,
            1 => Some(node.call::<_, (i32, i32)>(bus, TEXT, "GetSelection", &0i32)?),
            _ => return Err(Issue::Ambiguous),
        };
        if !(0..=count).contains(&caret)
            || selection.is_some_and(|(start, end)| start < 0 || end <= start || end > count)
        {
            return Err(Issue::Unsupported);
        }
        let text: String = node.call(bus, TEXT, "GetText", &(0i32, count))?;
        if text.chars().count() != count as usize || privacy::redact(&text).1 != 0 {
            return Err(Issue::Private);
        }
        Ok(Self {
            node: node.clone(),
            text,
            caret,
            selection,
        })
    }

    fn select(self, bus: &Connection, selection: Selection, commit: Commit<'_>) -> Result<Outcome> {
        let end = self.selection.map_or(self.caret, |(_, end)| end);
        let range = selection.resolve(&self.text, end as usize, false)?;
        let offsets = (range.start as i32, range.end as i32);
        let expected = (!range.is_empty()).then_some(offsets);
        if Field::read(bus, &self.node, true)? != self {
            return Err(Issue::Changed);
        }
        if self.selection == expected && (expected.is_some() || self.caret == offsets.0) {
            commit.check()?;
            return Ok(Outcome::Selected);
        }
        commit.authorize()?;
        let _: std::result::Result<bool, _> = if selection == Selection::Clear {
            self.node.call(bus, TEXT, "RemoveSelection", &(0i32,))
        } else if range.is_empty() {
            self.node.call(bus, TEXT, "SetCaretOffset", &(offsets.0,))
        } else if self.selection.is_some() {
            self.node
                .call(bus, TEXT, "SetSelection", &(0i32, offsets.0, offsets.1))
        } else {
            self.node.call(bus, TEXT, "AddSelection", &offsets)
        };
        verify(|| {
            Field::read(bus, &self.node, true).is_ok_and(|field| {
                field.text == self.text
                    && field.selection == expected
                    && (expected.is_some()
                        || selection == Selection::Clear
                        || field.caret == offsets.0)
            })
        })?;
        Ok(Outcome::Selected)
    }

    fn insert(
        self,
        bus: &Connection,
        text: &str,
        length: InsertLength,
        commit: Commit<'_>,
    ) -> Result<Outcome> {
        if self.selection.is_some()
            || text.chars().count() + self.text.chars().count() > MAX_FIELD as usize
        {
            return Err(Issue::Unsupported);
        }
        let offset = self
            .text
            .char_indices()
            .nth(self.caret as usize)
            .map_or(self.text.len(), |(index, _)| index);
        let mut expected = self.text.clone();
        expected.insert_str(offset, text);
        if Field::read(bus, &self.node, true)? != self {
            return Err(Issue::Changed);
        }
        commit.authorize()?;
        let _: std::result::Result<bool, _> = self.node.call(
            bus,
            EDIT,
            "InsertText",
            &(self.caret, text, length.count(text)),
        );
        verify(|| Field::read(bus, &self.node, true).is_ok_and(|field| field.text == expected))?;
        Ok(Outcome::Inserted)
    }
}

#[derive(PartialEq)]
struct Toggle {
    node: Node,
    control: Control,
    checked: bool,
    action: i32,
}

impl Toggle {
    fn read(bus: &Connection, node: &Node, control: Control) -> Result<Self> {
        let states = node.states(bus)?;
        if !has_state(&states, state::SHOWING)
            || !has_state(&states, ENABLED)
            || has_state(&states, INDETERMINATE)
            || has_state(&states, state::DEFUNCT)
            || node.name(bus)? != control.name()
        {
            return Err(Issue::Unsupported);
        }
        let n_actions = node.property::<i32>(bus, ACTION, "NActions")?;
        if n_actions < 1 {
            return Err(Issue::Unsupported);
        }
        let mut action = None;
        for index in 0..n_actions.min(16) {
            if let Ok(name) = node.call::<_, String>(bus, ACTION, "GetName", &index)
                && matches!(name.as_str(), "press" | "click")
            {
                action = Some(index);
                break;
            }
        }
        let action = action.ok_or(Issue::Unsupported)?;
        Ok(Self {
            node: node.clone(),
            control,
            checked: has_state(&states, CHECKED),
            action,
        })
    }
}

#[derive(Default, PartialEq)]
struct Scene {
    field: Option<Field>,
    toolbar: Option<Node>,
    writer_pane: Option<(Node, Node)>,
    toggles: Vec<Toggle>,
    zoom: Option<(Node, f64)>,
}

impl Scene {
    fn scan(bus: &Connection, window: &Node, app: App, require_focus: bool) -> Result<Self> {
        let deadline = Instant::now() + Duration::from_millis(1200);
        let mut pending = VecDeque::from([(window.clone(), false, None)]);
        let mut seen = HashSet::new();
        let mut scene = Self::default();
        while let Some((node, in_document, parent)) = pending.pop_front() {
            if Instant::now() >= deadline
                || seen.len() >= super::MAX_NODES
                || node.bus != window.bus
            {
                return Err(Issue::Unavailable);
            }
            if !seen.insert(node.clone()) {
                continue;
            }
            let role = node.call::<_, u32>(bus, ACCESSIBLE, "GetRole", &())?;
            if matches!(
                role,
                MENU_BAR
                    | role::MENU
                    | role::MENU_ITEM
                    | role::LABEL
                    | role::PUSH_BUTTON
                    | role::TOGGLE_BUTTON
            ) {
                continue;
            }
            let states = node.states(bus)?;
            if !has_state(&states, state::SHOWING) || has_state(&states, state::DEFUNCT) {
                continue;
            }
            if matches!(
                role,
                role::PASSWORD_TEXT | role::DOCUMENT_WEB | role::DIALOG | role::TERMINAL
            ) {
                return Err(Issue::Private);
            }
            if role == ROOT_PANE && app == App::Writer {
                let pair = (node.clone(), parent.ok_or(Issue::Unavailable)?);
                if scene.writer_pane.replace(pair).is_some() {
                    return Err(Issue::Ambiguous);
                }
            }
            if role == TOOL_BAR && app == App::Writer {
                if node.name(bus)? == "Formatting" {
                    if scene.toolbar.replace(node.clone()).is_some() {
                        return Err(Issue::Ambiguous);
                    }
                    for child in children(bus, &node, false)? {
                        if child.call::<_, u32>(bus, ACCESSIBLE, "GetRole", &())?
                            == role::TOGGLE_BUTTON
                            && let Some(
                                control @ (Control::Bold | Control::Italic | Control::Underline),
                            ) = Control::named(&child.name(bus)?)
                            && has_state(&child.states(bus)?, state::SHOWING)
                        {
                            scene.toggles.push(Toggle::read(bus, &child, control)?);
                        }
                    }
                }
                continue;
            }
            if app == App::Evince {
                if node.name(bus)? == "Set zoom level" {
                    let children = children(bus, &node, false)?;
                    let [entry] = children.as_slice() else {
                        return Err(Issue::Ambiguous);
                    };
                    if scene
                        .zoom
                        .replace((entry.clone(), zoom::level(bus, entry)?))
                        .is_some()
                    {
                        return Err(Issue::Ambiguous);
                    }
                    continue;
                }
                if matches!(role, role::DOCUMENT_FRAME | role::SCROLL_PANE) {
                    continue;
                }
            }
            let focused = has_state(&states, state::FOCUSED);
            if focused || (!require_focus && has_state(&states, state::EDITABLE)) {
                let editor = matches!(app, App::Mousepad | App::Gedit)
                    && role == role::TEXT
                    && has_state(&states, state::MULTI_LINE);
                let paragraph = app == App::Writer && role == role::PARAGRAPH && in_document;
                if paragraph
                    && !focused
                    && !require_focus
                    && node.property::<i32>(bus, TEXT, "CaretOffset")? == -1
                    && node.call::<_, i32>(bus, TEXT, "GetNSelections", &())? == 0
                {
                    continue;
                }
                if editor || paragraph {
                    if scene
                        .field
                        .replace(Field::read(bus, &node, require_focus)?)
                        .is_some()
                    {
                        return Err(Issue::Ambiguous);
                    }
                } else if focused
                    && ((app != App::Evince && role != ROOT_PANE)
                        || has_state(&states, state::EDITABLE))
                {
                    return Err(Issue::Unsupported);
                }
            }
            if matches!(
                role,
                role::PARAGRAPH | role::TEXT | role::ENTRY | role::TABLE_CELL
            ) {
                continue;
            }
            let document = in_document || role == role::DOCUMENT_TEXT;
            let manages = has_state(&states, state::MANAGES_DESCENDANTS);
            pending.extend(
                children(bus, &node, manages)?
                    .into_iter()
                    .map(|child| (child, document, Some(node.clone()))),
            );
        }
        if (app == App::Evince && scene.zoom.is_none())
            || (app != App::Evince && scene.field.is_none())
        {
            return Err(Issue::Unsupported);
        }
        Ok(scene)
    }
}

fn children(bus: &Connection, node: &Node, manages: bool) -> Result<Vec<Node>> {
    let children = node.children(bus, manages)?;
    if children.len() >= super::MAX_CHILDREN || children.iter().any(|child| child.bus != node.bus) {
        return Err(Issue::Ambiguous);
    }
    Ok(children)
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

pub(crate) struct Target {
    bus: Connection,
    window: Node,
    app: App,
    insert_length: InsertLength,
    scene: Scene,
    zoom: Option<zoom::Endpoint>,
}

fn active_window(bus: &Connection, window: &Node, front: &FrontApp) -> Result<()> {
    if window.name(bus)? != front.title
        || !has_state(&window.states(bus)?, state::ACTIVE)
        || window.call::<_, u32>(bus, ACCESSIBLE, "GetRole", &())? != role::FRAME
    {
        return Err(Issue::Changed);
    }
    Ok(())
}

impl Target {
    pub(crate) fn bind(front: &FrontApp, excluded: &[String]) -> Result<Self> {
        if crate::session::is_wayland() {
            return Err(Issue::Unsupported);
        }
        let app = App::identify(front)?;
        let alias = match app {
            App::Writer => "LibreOffice Writer soffice",
            App::Mousepad => "Mousepad",
            App::Gedit => "gedit",
            App::Evince => "Evince Document Viewer",
        };
        if privacy::is_excluded_app(alias, &front.app_id, excluded) {
            return Err(Issue::Private);
        }
        let (x, xid) = x11::verified_window(front)?;
        let pid = front.pid.ok_or(Issue::Unavailable)?;
        let mut reader = AtspiReader::new();
        let bus = reader.bus().map_err(|_| Issue::Unavailable)?;
        let apps = reader.apps(&bus, pid)?;
        let found =
            AtspiReader::find_window(&bus, &apps, &front.title)?.map_err(|_| Issue::Unavailable)?;
        if found.window.bus != found.app.bus
            || found.window.name(&bus)? != front.title
            || found
                .window
                .call::<_, u32>(&bus, ACCESSIBLE, "GetRole", &())?
                != role::FRAME
        {
            return Err(Issue::Changed);
        }
        let toolkit_name: Option<String> =
            found.app.property(&bus, APPLICATION, "ToolkitName").ok();
        let insert_length = InsertLength::from_toolkit(toolkit_name.as_deref());
        let window = found.window;
        if !found.active && !x11::has_input_focus(&x, xid) {
            return Err(Issue::Changed);
        }
        let zoom = (app == App::Evince)
            .then(|| zoom::Endpoint::bind(&x, xid, pid))
            .transpose()?;
        let scene = Scene::scan(&bus, &window, app, found.active)?;
        Ok(Self {
            bus,
            window,
            app,
            insert_length,
            scene,
            zoom,
        })
    }

    pub(crate) fn supports(&self, control: Control) -> bool {
        match control {
            Control::ZoomIn | Control::ZoomOut => self.scene.zoom.is_some(),
            _ => self.toggle(control).is_ok(),
        }
    }

    pub(crate) fn can_insert(&self) -> bool {
        self.scene
            .field
            .as_ref()
            .is_some_and(|field| field.selection.is_none())
    }

    pub(crate) fn validate(&self, front: &FrontApp) -> Result<()> {
        let bus = &self.bus;
        active_window(bus, &self.window, front)?;
        if App::identify(front)? != self.app
            || Scene::scan(bus, &self.window, self.app, true)? != self.scene
        {
            return Err(Issue::Changed);
        }
        active_window(bus, &self.window, front)
    }

    pub(crate) fn perform(self, effect: Effect, commit: Commit<'_>) -> Result<Outcome> {
        self.validate(commit.front)?;
        let bus = &self.bus;
        let (control, desired) = match effect {
            Effect::Select(selection) => {
                if self.app == App::Writer
                    && !matches!(selection, Selection::Phrase(_) | Selection::Clear)
                {
                    return Err(Issue::Unsupported);
                }
                return self
                    .scene
                    .field
                    .ok_or(Issue::Unsupported)?
                    .select(bus, selection, commit);
            }
            Effect::Insert(text) => {
                return self.scene.field.ok_or(Issue::Unsupported)?.insert(
                    bus,
                    &text,
                    self.insert_length,
                    commit,
                );
            }
            Effect::Show(control) => {
                let node = match control {
                    Control::ZoomIn | Control::ZoomOut => {
                        &self.scene.zoom.as_ref().ok_or(Issue::Unsupported)?.0
                    }
                    _ => &self.toggle(control)?.node,
                };
                let rect = self.guide_rect(node)?;
                commit.check()?;
                return Ok(Outcome::Located(control, rect));
            }
            Effect::Change(control, desired) => (control, desired),
        };
        if let Some(endpoint) = &self.zoom {
            let (node, before) = self.scene.zoom.as_ref().ok_or(Issue::Unsupported)?;
            return endpoint.perform(control, bus, node, *before, commit);
        }
        let toggle = self.toggle(control)?;
        if Toggle::read(bus, &toggle.node, control)? != *toggle {
            return Err(Issue::Changed);
        }
        if desired == Some(toggle.checked) {
            commit.check()?;
            return Ok(Outcome::AlreadySet(control, toggle.checked));
        }
        commit.authorize()?;
        let _: std::result::Result<bool, _> =
            toggle.node.call(bus, ACTION, "DoAction", &toggle.action);
        verify(|| {
            Toggle::read(bus, &toggle.node, control).is_ok_and(|t| t.checked != toggle.checked)
        })?;
        Ok(Outcome::Toggled(control, !toggle.checked))
    }

    fn guide_rect(&self, node: &Node) -> Result<WindowRect> {
        let bus = &self.bus;
        let bounds = |n: &Node| n.extents(bus, COORD_SCREEN)?.ok_or(Issue::Unavailable);
        let mut rect = bounds(node)?;
        if let Some((pane, host)) = &self.scene.writer_pane {
            let pane = bounds(pane)?;
            let host = bounds(host)?;
            if pane.width == host.width
                && pane.height == host.height
                && pane.intersection(&rect) == Some(rect)
            {
                rect.x += host.x - pane.x;
                rect.y += host.y - pane.y;
            }
        }
        let window = bounds(&self.window)?;
        if window.intersection(&rect) != Some(rect) {
            return Err(Issue::Changed);
        }
        Ok(rect)
    }

    fn toggle(&self, control: Control) -> Result<&Toggle> {
        let mut found = self.scene.toggles.iter().filter(|t| t.control == control);
        let first = found.next().ok_or(Issue::Unsupported)?;
        if found.next().is_some() {
            return Err(Issue::Ambiguous);
        }
        Ok(first)
    }
}
