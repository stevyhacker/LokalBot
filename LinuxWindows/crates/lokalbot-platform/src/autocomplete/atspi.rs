// Contains code ported from Cotabby (https://github.com/FuJacob/cotabby),
// copyright the Cotabby authors, under the GNU AGPL v3.0
// (LICENSES/AGPL-3.0.txt). Modified for LokalBot since 18 October 2026.
// See THIRD_PARTY_NOTICES.md.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::Context as _;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, unbounded};
use parking_lot::Mutex;
use unicode_segmentation::UnicodeSegmentation as _;
use zbus::blocking::Connection;
use zbus::zvariant::{DynamicDeserialize, DynamicType, OwnedObjectPath, OwnedValue, Structure};

use super::geometry::{FieldStyle, Rect, Rgb};
use super::policy::{self, FlickerGate, PollBackoff, ReadPolicy, reasons};
use super::visible::{self, NodeKind, VisibleSource};
use super::{
    Capability, Edit, FieldSnapshot, FocusHandler, FocusSnapshot, InsertTarget, SelectionSnapshot,
};

pub(super) mod focused;

const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT_PATH: &str = "/org/a11y/atspi/accessible/root";
const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const TEXT: &str = "org.a11y.atspi.Text";
const EDITABLE_TEXT: &str = "org.a11y.atspi.EditableText";
const COMPONENT: &str = "org.a11y.atspi.Component";
const DOCUMENT: &str = "org.a11y.atspi.Document";
const COLLECTION: &str = "org.a11y.atspi.Collection";
const APPLICATION: &str = "org.a11y.atspi.Application";

const CALL_TIMEOUT: Duration = Duration::from_millis(250);
const POLL_INTERVAL: Duration = Duration::from_millis(200);
const COALESCE: Duration = Duration::from_millis(8);
const VISIBLE_BUDGET: Duration = Duration::from_millis(120);

const COORD_SCREEN: u32 = 0;
const COORD_WINDOW: u32 = 1;

mod role {
    pub const COMBO_BOX: u32 = 11;
    pub const DIALOG: u32 = 16;
    pub const FILE_CHOOSER: u32 = 19;
    pub const FRAME: u32 = 23;
    pub const LABEL: u32 = 29;
    pub const MENU: u32 = 33;
    pub const MENU_BAR: u32 = 34;
    pub const PASSWORD_TEXT: u32 = 40;
    pub const POPUP_MENU: u32 = 41;
    pub const SCROLL_PANE: u32 = 49;
    pub const TERMINAL: u32 = 60;
    pub const TEXT: u32 = 61;
    pub const TOOL_BAR: u32 = 63;
    pub const TREE: u32 = 65;
    pub const TREE_TABLE: u32 = 66;
    pub const VIEWPORT: u32 = 68;
    pub const WINDOW: u32 = 69;
    pub const PARAGRAPH: u32 = 73;
    pub const ENTRY: u32 = 79;
    pub const CAPTION: u32 = 81;
    pub const DOCUMENT_FRAME: u32 = 82;
    pub const HEADING: u32 = 83;
    pub const LINK: u32 = 88;
    pub const DOCUMENT_TEXT: u32 = 94;
    pub const DOCUMENT_WEB: u32 = 95;
    pub const STATIC: u32 = 116;
}

mod state {
    pub const EDITABLE: u32 = 7;
    pub const FOCUSED: u32 = 12;
    pub const MULTI_LINE: u32 = 17;
    pub const SHOWING: u32 = 25;
    pub const SINGLE_LINE: u32 = 26;
    pub const VISIBLE: u32 = 30;
    pub const READ_ONLY: u32 = 43;

    pub fn has(states: u64, bit: u32) -> bool {
        states & (1u64 << bit) != 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Obj {
    bus: String,
    path: String,
}

impl Obj {
    fn new(bus: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            bus: bus.into(),
            path: path.into(),
        }
    }

    fn from_pair((bus, path): (String, OwnedObjectPath)) -> Option<Self> {
        let path = path.as_str().to_string();
        (!bus.is_empty() && path != "/org/a11y/atspi/null").then_some(Self { bus, path })
    }

    fn key(&self) -> String {
        format!("{}{}", self.bus, self.path)
    }
}

#[derive(Clone)]
struct Bus {
    conn: Connection,
}

impl Bus {
    fn connect() -> anyhow::Result<Self> {
        let session = Connection::session().context("no D-Bus session bus")?;
        let reply = session
            .call_method(
                Some("org.a11y.Bus"),
                "/org/a11y/bus",
                Some("org.a11y.Bus"),
                "GetAddress",
                &(),
            )
            .context("the accessibility bus (at-spi2-core) is not running")?;
        let address: String = reply.body().deserialize()?;
        let conn = zbus::blocking::connection::Builder::address(address.as_str())?
            .method_timeout(CALL_TIMEOUT)
            .build()
            .context("could not connect to the accessibility bus")?;
        Ok(Self { conn })
    }

    fn call<R>(
        &self,
        obj: &Obj,
        iface: &str,
        method: &str,
        body: &(impl serde::Serialize + DynamicType),
    ) -> anyhow::Result<R>
    where
        R: for<'d> DynamicDeserialize<'d>,
    {
        let reply = self.conn.call_method(
            Some(obj.bus.as_str()),
            obj.path.as_str(),
            Some(iface),
            method,
            body,
        )?;
        Ok(reply.body().deserialize::<R>()?)
    }

    fn property(&self, obj: &Obj, iface: &str, name: &str) -> anyhow::Result<OwnedValue> {
        self.call(
            obj,
            "org.freedesktop.DBus.Properties",
            "Get",
            &(iface, name),
        )
    }

    fn string_property(&self, obj: &Obj, iface: &str, name: &str) -> Option<String> {
        String::try_from(self.property(obj, iface, name).ok()?).ok()
    }

    fn int_property(&self, obj: &Obj, iface: &str, name: &str) -> Option<i32> {
        i32::try_from(self.property(obj, iface, name).ok()?).ok()
    }

    fn role(&self, obj: &Obj) -> Option<u32> {
        self.call(obj, ACCESSIBLE, "GetRole", &()).ok()
    }

    fn role_name(&self, obj: &Obj) -> Option<String> {
        self.call(obj, ACCESSIBLE, "GetRoleName", &()).ok()
    }

    fn states(&self, obj: &Obj) -> Option<u64> {
        let words: Vec<u32> = self.call(obj, ACCESSIBLE, "GetState", &()).ok()?;
        Some(
            words
                .iter()
                .take(2)
                .enumerate()
                .fold(0u64, |acc, (i, w)| acc | (u64::from(*w) << (32 * i))),
        )
    }

    fn name(&self, obj: &Obj) -> String {
        self.string_property(obj, ACCESSIBLE, "Name")
            .unwrap_or_default()
    }

    fn description(&self, obj: &Obj) -> String {
        self.string_property(obj, ACCESSIBLE, "Description")
            .unwrap_or_default()
    }

    fn parent(&self, obj: &Obj) -> Option<Obj> {
        let value = self.property(obj, ACCESSIBLE, "Parent").ok()?;
        let structure = Structure::try_from(value).ok()?;
        let fields = structure.fields();
        let bus: String = fields.first()?.try_clone().ok()?.try_into().ok()?;
        let path: OwnedObjectPath = fields.get(1)?.try_clone().ok()?.try_into().ok()?;
        Obj::from_pair((bus, path))
    }

    fn children(&self, obj: &Obj) -> Vec<Obj> {
        self.call::<Vec<(String, OwnedObjectPath)>>(obj, ACCESSIBLE, "GetChildren", &())
            .map(|children| children.into_iter().filter_map(Obj::from_pair).collect())
            .unwrap_or_default()
    }

    fn interfaces(&self, obj: &Obj) -> Vec<String> {
        self.call(obj, ACCESSIBLE, "GetInterfaces", &())
            .unwrap_or_default()
    }

    fn attributes(&self, obj: &Obj) -> HashMap<String, String> {
        self.call(obj, ACCESSIBLE, "GetAttributes", &())
            .unwrap_or_default()
    }

    fn application(&self, obj: &Obj) -> Option<Obj> {
        self.call::<(String, OwnedObjectPath)>(obj, ACCESSIBLE, "GetApplication", &())
            .ok()
            .and_then(Obj::from_pair)
    }

    fn pid(&self, bus_name: &str) -> Option<u32> {
        let reply = self
            .conn
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetConnectionUnixProcessID",
                &(bus_name,),
            )
            .ok()?;
        reply.body().deserialize::<u32>().ok()
    }

    fn extents(&self, obj: &Obj, coords: u32) -> Option<Rect> {
        let (x, y, w, h): (i32, i32, i32, i32) =
            self.call(obj, COMPONENT, "GetExtents", &(coords,)).ok()?;
        rect(x, y, w, h)
    }

    fn character_extents(&self, obj: &Obj, offset: i32, coords: u32) -> Option<Rect> {
        let (x, y, w, h): (i32, i32, i32, i32) = self
            .call(obj, TEXT, "GetCharacterExtents", &(offset, coords))
            .ok()?;
        rect(x, y, w, h)
    }

    fn toolkit(&self, app: &Obj) -> Option<(String, u32)> {
        let name = self.string_property(app, APPLICATION, "ToolkitName")?;
        let version = self.string_property(app, APPLICATION, "Version")?;
        let major = version.split('.').next()?.trim().parse().ok()?;
        Some((name, major))
    }

    fn text(&self, obj: &Obj, start: i32, end: i32) -> Option<String> {
        self.call(obj, TEXT, "GetText", &(start, end)).ok()
    }

    fn caret_offset(&self, obj: &Obj) -> Option<i32> {
        self.int_property(obj, TEXT, "CaretOffset")
    }

    fn character_count(&self, obj: &Obj) -> Option<i32> {
        self.int_property(obj, TEXT, "CharacterCount")
    }

    fn selection(&self, obj: &Obj) -> Option<(i32, i32)> {
        let count: i32 = self.call(obj, TEXT, "GetNSelections", &()).ok()?;
        if count <= 0 {
            return None;
        }
        self.call(obj, TEXT, "GetSelection", &(0i32,)).ok()
    }

    fn text_attributes(&self, obj: &Obj, offset: i32) -> HashMap<String, String> {
        self.call::<(HashMap<String, String>, i32, i32)>(
            obj,
            TEXT,
            "GetAttributeRun",
            &(offset, true),
        )
        .map(|(attributes, _, _)| attributes)
        .unwrap_or_default()
    }
}

fn placement(window_origin: Option<(f32, f32)>) -> (u32, impl Fn(Rect) -> Rect + Copy) {
    let coords = if window_origin.is_some() {
        COORD_WINDOW
    } else {
        COORD_SCREEN
    };
    let place = move |r: Rect| match window_origin {
        Some((dx, dy)) => Rect::new(r.x + dx, r.y + dy, r.width, r.height),
        None => r,
    };
    (coords, place)
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> Option<Rect> {
    if w < 0 || h <= 0 || (x == 0 && y == 0 && w == 0 && h == 0) || x == i32::MIN || y == i32::MIN {
        return None;
    }
    Some(Rect::new(x as f32, y as f32, w as f32, h as f32))
}

const EVENTS: [&str; 5] = [
    "object:state-changed:focused",
    "object:text-caret-moved",
    "object:text-changed",
    "focus:",
    "window:activate",
];

fn register_events(bus: &Bus, register: bool) {
    let registry = Obj::new(REGISTRY, "/org/a11y/atspi/registry");
    let method = if register {
        "RegisterEvent"
    } else {
        "DeregisterEvent"
    };
    for event in EVENTS {
        if let Err(err) = bus.call::<()>(&registry, "org.a11y.atspi.Registry", method, &(event,)) {
            log::debug!("autocomplete: {method} {event}: {err:#}");
        }
    }
}

enum Command {
    Policy(ReadPolicy),
    Refresh,
    Event(AtspiEvent),
    Stop,
}

#[derive(Debug)]
enum AtspiEvent {
    Focus(Obj, bool),
    Edit(Obj),
    Window,
}

fn parse_event(message: &zbus::Message) -> Option<AtspiEvent> {
    let header = message.header();
    let member = header.member()?.as_str().to_string();
    let sender = header.sender()?.as_str().to_string();
    let path = header.path()?.as_str().to_string();
    let obj = Obj::new(sender, path);
    let body = message.body();
    let fields: Option<(String, i32)> = body.deserialize::<Structure>().ok().and_then(|s| {
        let fields = s.fields();
        let detail = fields.first()?.downcast_ref::<String>().ok()?;
        let detail1 = fields.get(1)?.downcast_ref::<i32>().ok()?;
        Some((detail, detail1))
    });
    match member.as_str() {
        "StateChanged" => {
            let (detail, value) = fields?;
            (detail == "focused").then_some(AtspiEvent::Focus(obj, value != 0))
        }
        "TextCaretMoved" | "TextChanged" => Some(AtspiEvent::Edit(obj)),
        "Focus" => Some(AtspiEvent::Focus(obj, true)),
        "Activate" => Some(AtspiEvent::Window),
        _ => None,
    }
}

pub(super) struct Watcher {
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
    listener: Option<Connection>,
    stopped: Arc<AtomicBool>,
    limitation: Arc<Mutex<Option<String>>>,
}

impl Watcher {
    pub(super) fn start(policy: ReadPolicy, handler: FocusHandler) -> anyhow::Result<Self> {
        let bus = Bus::connect()?;
        register_events(&bus, true);
        let (commands, receiver) = unbounded();
        let stopped = Arc::new(AtomicBool::new(false));
        let listener = Bus::connect()?.conn;
        for interface in [
            "org.a11y.atspi.Event.Object",
            "org.a11y.atspi.Event.Focus",
            "org.a11y.atspi.Event.Window",
        ] {
            let rule = zbus::MatchRule::builder()
                .msg_type(zbus::message::Type::Signal)
                .interface(interface)?
                .build();
            let iterator =
                zbus::blocking::MessageIterator::for_match_rule(rule, &listener, Some(512))?;
            let tx = commands.clone();
            let stop = stopped.clone();
            std::thread::Builder::new()
                .name("lokalbot-atspi-events".into())
                .spawn(move || {
                    for message in iterator {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        let Ok(message) = message else {
                            break;
                        };
                        if let Some(event) = parse_event(&message)
                            && tx.send(Command::Event(event)).is_err()
                        {
                            break;
                        }
                    }
                })?;
        }
        let limitation = Arc::new(Mutex::new(None));
        let thread_limitation = limitation.clone();
        let thread = std::thread::Builder::new()
            .name("lokalbot-autocomplete-watch".into())
            .spawn(move || {
                let mut reader = Reader::new(bus, policy, thread_limitation);
                reader.run(receiver, handler);
                register_events(&reader.bus, false);
            })?;
        Ok(Self {
            commands,
            thread: Some(thread),
            listener: Some(listener),
            stopped,
            limitation,
        })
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
        self.stopped.store(true, Ordering::Relaxed);
        let _ = self.commands.send(Command::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if let Some(listener) = self.listener.take() {
            let _ = listener.close();
        }
    }
}

#[derive(Clone, Debug)]
struct Fixed {
    pid: u32,
    app_name: String,
    app_id: String,
    window_title: String,
    url: Option<String>,
    editable: bool,
    single_line: bool,
    is_integrated_terminal: bool,
    is_code_buffer: bool,
    window_relative: Option<(f32, f32)>,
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
    bus: Bus,
    policy: ReadPolicy,
    x11: super::x11::Display,
    apps: crate::activity::AppResolver,
    pids: HashMap<String, u32>,
    names: HashMap<u32, (String, String)>,
    current: Option<Obj>,
    fixed: Option<(Obj, Fixed)>,
    visible: Option<(Obj, Option<String>)>,
    latched_secure: std::collections::HashSet<String>,
    last: FocusSnapshot,
    gate: FlickerGate,
    backoff: PollBackoff,
    last_active_window: Option<u32>,
    own_pid: u32,
    limitation: Arc<Mutex<Option<String>>>,
}

impl Reader {
    fn new(bus: Bus, policy: ReadPolicy, limitation: Arc<Mutex<Option<String>>>) -> Self {
        Self {
            bus,
            policy,
            x11: super::x11::Display::new(),
            apps: crate::activity::AppResolver::new(),
            pids: HashMap::new(),
            names: HashMap::new(),
            current: None,
            fixed: None,
            visible: None,
            latched_secure: std::collections::HashSet::new(),
            last: FocusSnapshot::none(),
            gate: FlickerGate::default(),
            backoff: PollBackoff::default(),
            last_active_window: None,
            own_pid: std::process::id(),
            limitation,
        }
    }

    fn run(&mut self, receiver: Receiver<Command>, handler: FocusHandler) {
        self.discover_focus();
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
                    let active = self.x11.active_window();
                    let id = active.as_ref().map(|w| w.id);
                    if id != self.last_active_window {
                        self.last_active_window = id;
                        self.discover_focus();
                    }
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
        let dirty = match command {
            Command::Stop => return None,
            Command::Policy(policy) => {
                self.policy = policy;
                self.fixed = None;
                self.visible = None;
                self.backoff.reset();
                true
            }
            Command::Refresh => {
                self.backoff.reset();
                true
            }
            Command::Event(AtspiEvent::Focus(obj, true)) => {
                self.set_current(Some(obj));
                self.backoff.reset();
                true
            }
            Command::Event(AtspiEvent::Focus(obj, false)) => {
                let lost = self.current.as_ref() == Some(&obj);
                if lost {
                    self.set_current(None);
                }
                lost
            }
            Command::Event(AtspiEvent::Edit(obj)) => {
                if self.current.as_ref() == Some(&obj) {
                    self.backoff.reset();
                    true
                } else if self.current.is_none()
                    && self
                        .bus
                        .states(&obj)
                        .is_some_and(|s| state::has(s, state::FOCUSED))
                {
                    self.set_current(Some(obj));
                    true
                } else {
                    false
                }
            }
            Command::Event(AtspiEvent::Window) => {
                self.discover_focus();
                self.backoff.reset();
                true
            }
        };
        Some(dirty)
    }

    fn set_current(&mut self, obj: Option<Obj>) {
        if self.current != obj {
            self.current = obj;
            self.fixed = None;
            self.visible = None;
        }
    }

    fn discover_focus(&mut self) {
        let Some(pid) = self.x11.active_window().and_then(|w| w.pid) else {
            return;
        };
        if pid == self.own_pid {
            return;
        }
        if let Some(current) = self.current.clone()
            && self.pid_of(&current.bus) == Some(pid)
            && self
                .bus
                .states(&current)
                .is_some_and(|s| state::has(s, state::FOCUSED))
        {
            return;
        }
        let root = Obj::new(REGISTRY, ROOT_PATH);
        let mut published = false;
        for app in self.bus.children(&root) {
            if self.pid_of(&app.bus) != Some(pid) {
                continue;
            }
            published = true;
            if let Some(found) = self.find_focused(&app) {
                self.set_current(Some(found));
                break;
            }
        }
        let mut limitation = self.limitation.lock();
        if published {
            *limitation = None;
        } else if pid != self.own_pid {
            let (name, _) = self.apps.resolve(pid, None, None);
            *limitation = Some(format!(
                "{name} does not share its text with accessibility tools, so autocomplete cannot suggest there. Chromium and Electron apps share it once system accessibility is on (or when started with --force-renderer-accessibility), after you reopen them. Qt apps need QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1."
            ));
        }
    }

    fn find_focused(&self, app: &Obj) -> Option<Obj> {
        let focused: Vec<i32> = vec![1 << state::FOCUSED, 0];
        let rule = (
            focused,
            1i32,
            HashMap::<String, String>::new(),
            1i32,
            Vec::<i32>::new(),
            1i32,
            Vec::<String>::new(),
            1i32,
            false,
        );
        if let Ok(found) = self.bus.call::<Vec<(String, OwnedObjectPath)>>(
            app,
            COLLECTION,
            "GetMatches",
            &(rule, 0u32, 1i32, true),
        ) && let Some(obj) = found.into_iter().find_map(Obj::from_pair)
        {
            return Some(obj);
        }
        let started = Instant::now();
        let mut queue = std::collections::VecDeque::from([app.clone()]);
        let mut seen = 0;
        while let Some(obj) = queue.pop_front() {
            if seen > 400 || started.elapsed() > Duration::from_millis(150) {
                break;
            }
            seen += 1;
            let states = self.bus.states(&obj).unwrap_or(0);
            if state::has(states, state::FOCUSED) && obj != *app {
                return Some(obj);
            }
            if obj != *app && !state::has(states, state::SHOWING) {
                continue;
            }
            queue.extend(self.bus.children(&obj).into_iter().take(64));
        }
        None
    }

    fn pid_of(&mut self, bus_name: &str) -> Option<u32> {
        if let Some(pid) = self.pids.get(bus_name) {
            return Some(*pid);
        }
        let pid = self.bus.pid(bus_name)?;
        self.pids.insert(bus_name.to_string(), pid);
        Some(pid)
    }

    fn deliver(&mut self, handler: &FocusHandler) -> bool {
        let snapshot = self.read();
        if !self.gate.apply(&snapshot) {
            return false;
        }
        if snapshot == self.last {
            return false;
        }
        self.last = snapshot.clone();
        handler(snapshot);
        true
    }

    fn read(&mut self) -> FocusSnapshot {
        let Some(obj) = self.current.clone() else {
            return FocusSnapshot::none();
        };
        if !self.policy.enabled {
            return FocusSnapshot::none();
        }
        let mut fixed = match &self.fixed {
            Some((fixed_obj, fixed)) if *fixed_obj == obj => {
                let mut refreshed = fixed.clone();
                if refreshed.refusal.is_none() {
                    let (fresh_title, fresh_url, _, is_file_chooser) =
                        self.resolve_window_and_url(&obj);
                    if is_file_chooser {
                        refreshed.refusal = Some(Refusal::Unsupported(reasons::FILE_DIALOG));
                    } else if let Some(reason) = super::refresh_site_check(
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
            _ => match self.read_fixed(&obj) {
                Some(fixed) => {
                    let cacheable = !matches!(
                        fixed.refusal,
                        Some(Refusal::Blocked(
                            reasons::EXCLUDED_SITE | reasons::UNVERIFIABLE_SITE
                        ))
                    );
                    if cacheable {
                        self.fixed = Some((obj.clone(), fixed.clone()));
                    }
                    fixed
                }
                None => {
                    self.set_current(None);
                    return FocusSnapshot::none();
                }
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
        let key = obj.key();
        match fixed.refusal.clone() {
            Some(Refusal::Selected(selection)) => {
                return FocusSnapshot::blocked_selection(
                    &fixed.app_name,
                    &fixed.app_id,
                    Some(key),
                    *selection,
                );
            }
            Some(Refusal::Blocked(reason)) => {
                return FocusSnapshot::blocked(&fixed.app_name, &fixed.app_id, reason, Some(key));
            }
            Some(Refusal::Unsupported(reason)) => {
                return FocusSnapshot::unsupported(&fixed.app_name, &fixed.app_id, reason);
            }
            None => {}
        }
        match self.read_text(&obj, &fixed) {
            Ok(field) => {
                let mut field = field;
                field.visible_text = self.visible_text(&obj, &field);
                FocusSnapshot {
                    app_name: fixed.app_name.clone(),
                    app_id: fixed.app_id.clone(),
                    capability: Capability::Supported,
                    field: Some(field),
                    focus_key: Some(key),
                    selection: None,
                }
            }
            Err(refusal) => match refusal {
                Refusal::Selected(selection) => FocusSnapshot::blocked_selection(
                    &fixed.app_name,
                    &fixed.app_id,
                    Some(key),
                    *selection,
                ),
                Refusal::Blocked(reason) => {
                    FocusSnapshot::blocked(&fixed.app_name, &fixed.app_id, reason, Some(key))
                }
                Refusal::Unsupported(reason) => {
                    FocusSnapshot::unsupported(&fixed.app_name, &fixed.app_id, reason)
                }
            },
        }
    }

    fn read_fixed(&mut self, obj: &Obj) -> Option<Fixed> {
        let pid = self.pid_of(&obj.bus)?;
        let mut fixed = Fixed {
            pid,
            app_name: String::new(),
            app_id: String::new(),
            window_title: String::new(),
            url: None,
            editable: false,
            single_line: false,
            is_integrated_terminal: false,
            is_code_buffer: false,
            window_relative: None,
            style: None,
            refusal: None,
        };
        if pid == self.own_pid {
            fixed.app_name = "LokalBot".into();
            fixed.app_id = crate::privacy::SELF_APP_ID.into();
            fixed.refusal = Some(Refusal::Unsupported("Off in LokalBot."));
            return Some(fixed);
        }
        let (app_name, app_id) = self.app_identity(pid, obj);
        fixed.app_name = app_name;
        fixed.app_id = app_id;
        if !self.policy.allows_app(&fixed.app_name, &fixed.app_id) {
            fixed.refusal = Some(Refusal::Unsupported(
                if policy::is_terminal_app(&fixed.app_name, &fixed.app_id) {
                    reasons::TERMINAL
                } else {
                    reasons::EXCLUDED_APP
                },
            ));
            return Some(fixed);
        }
        let role = self.bus.role(obj)?;
        let key = obj.key();
        let states = self.bus.states(obj).unwrap_or(0);
        let role_name = self.bus.role_name(obj).unwrap_or_default();
        let name = self.bus.name(obj);
        let description = self.bus.description(obj);
        let attributes = self.bus.attributes(obj);
        let detected_secure = role == role::PASSWORD_TEXT
            || policy::is_secure_field([
                role_name.as_str(),
                name.as_str(),
                description.as_str(),
                attributes
                    .get("placeholder-text")
                    .map_or("", String::as_str),
            ]);
        if detected_secure {
            if self.latched_secure.len() >= 64 && !self.latched_secure.contains(&key) {
                self.latched_secure.clear();
            }
            self.latched_secure.insert(key.clone());
        }
        if detected_secure || self.latched_secure.contains(&key) {
            fixed.refusal = Some(Refusal::Blocked(reasons::SECURE));
            return Some(fixed);
        }
        if role == role::TERMINAL {
            fixed.refusal = Some(Refusal::Unsupported(reasons::TERMINAL));
            return Some(fixed);
        }
        let interfaces = self.bus.interfaces(obj);
        let has_text = interfaces.iter().any(|i| i == TEXT);
        fixed.editable = interfaces.iter().any(|i| i == EDITABLE_TEXT);
        let editable_state =
            state::has(states, state::EDITABLE) && !state::has(states, state::READ_ONLY);
        if !has_text || !editable_state {
            fixed.refusal = Some(Refusal::Unsupported(reasons::NOT_EDITABLE));
            return Some(fixed);
        }
        let aria = attributes.get("xml-roles").map_or("", String::as_str);
        let input_type = attributes.get("text-input-type").map_or("", String::as_str);
        if policy::is_search_field([aria, input_type, role_name.as_str()]) {
            fixed.refusal = Some(Refusal::Unsupported(reasons::SEARCH));
            return Some(fixed);
        }
        if policy::is_code_field([
            name.as_str(),
            description.as_str(),
            attributes
                .get("placeholder-text")
                .map_or("", String::as_str),
            attributes.get("id").map_or("", String::as_str),
        ]) {
            fixed.refusal = Some(Refusal::Unsupported(reasons::CODE_FIELD));
            return Some(fixed);
        }
        fixed.single_line = state::has(states, state::SINGLE_LINE)
            || (matches!(role, role::ENTRY | role::COMBO_BOX)
                && !state::has(states, state::MULTI_LINE));
        let dom_class = attributes.get("class").map_or("", String::as_str);
        fixed.is_integrated_terminal = policy::is_integrated_terminal(dom_class);
        fixed.is_code_buffer =
            policy::is_code_buffer(&fixed.app_id, &fixed.app_name, dom_class, &description);
        let (window_title, url, frame, is_file_chooser) = self.resolve_window_and_url(obj);
        if is_file_chooser {
            fixed.refusal = Some(Refusal::Unsupported(reasons::FILE_DIALOG));
            return Some(fixed);
        }
        fixed.window_title = window_title;
        fixed.url = url;
        fixed.window_relative = frame.and_then(|_| self.window_origin(obj, pid));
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
        let placeholder = attributes
            .get("placeholder-text")
            .map_or("", String::as_str);
        let dom_id = attributes.get("id").map(String::as_str);
        if fixed.url.is_some()
            && policy::is_search_label_or_id(
                fixed.single_line,
                [name.as_str(), description.as_str(), placeholder],
                dom_id,
            )
        {
            fixed.refusal = Some(Refusal::Unsupported(reasons::SEARCH));
            return Some(fixed);
        }
        if policy::is_credential_field(
            fixed.single_line,
            [name.as_str(), description.as_str(), placeholder],
            dom_id,
            None,
        ) {
            fixed.refusal = Some(Refusal::Unsupported(reasons::CREDENTIAL));
            return Some(fixed);
        }
        if self.policy.match_host_style {
            fixed.style = self.style(obj);
        }
        Some(fixed)
    }

    fn app_identity(&mut self, pid: u32, obj: &Obj) -> (String, String) {
        if let Some(found) = self.names.get(&pid) {
            return found.clone();
        }
        let window = self.x11.active_window().filter(|w| w.pid == Some(pid));
        let (class, instance) = window.map_or((None, None), |w| (w.class, w.instance));
        let (mut name, id) = self.apps.resolve(pid, class, instance);
        if name == "Unknown app"
            && let Some(app) = self.bus.application(obj)
        {
            let toolkit_name = self.bus.name(&app);
            if !toolkit_name.is_empty() {
                name = toolkit_name;
            }
        }
        self.names.insert(pid, (name.clone(), id.clone()));
        (name, id)
    }

    fn resolve_window_and_url(&self, obj: &Obj) -> (String, Option<String>, Option<Obj>, bool) {
        let mut cursor = self.bus.parent(obj);
        let mut depth = 0;
        let mut url: Option<String> = None;
        let mut window_title = String::new();
        let mut frame: Option<Obj> = None;
        while let Some(node) = cursor {
            depth += 1;
            if depth > 48 {
                break;
            }
            let node_role = self.bus.role(&node).unwrap_or(0);
            if node_role == role::FILE_CHOOSER {
                return (window_title, url, None, true);
            }
            if url.is_none() && matches!(node_role, role::DOCUMENT_WEB | role::DOCUMENT_FRAME) {
                url = self.document_url(&node);
            }
            if matches!(node_role, role::FRAME | role::WINDOW | role::DIALOG) {
                window_title = self.bus.name(&node);
                frame = Some(node);
                break;
            }
            cursor = self.bus.parent(&node);
        }
        (window_title, url, frame, false)
    }

    fn document_url(&self, document: &Obj) -> Option<String> {
        for key in ["DocURL", "URI", "URL"] {
            if let Ok(value) =
                self.bus
                    .call::<String>(document, DOCUMENT, "GetAttributeValue", &(key,))
                && !value.is_empty()
            {
                return Some(value);
            }
        }
        let attributes: HashMap<String, String> = self
            .bus
            .call(document, DOCUMENT, "GetAttributes", &())
            .unwrap_or_default();
        ["DocURL", "URI", "URL", "url"]
            .iter()
            .find_map(|key| attributes.get(*key).filter(|v| !v.is_empty()).cloned())
    }

    fn window_origin(&mut self, obj: &Obj, pid: u32) -> Option<(f32, f32)> {
        let app = self.bus.application(obj)?;
        let (toolkit, major) = self.bus.toolkit(&app)?;
        if !toolkit.eq_ignore_ascii_case("gtk") || major < 4 {
            return None;
        }
        let content = self
            .x11
            .active_window()
            .filter(|w| w.pid == Some(pid))?
            .frame?;
        Some((content.x, content.y))
    }

    fn style(&self, obj: &Obj) -> Option<FieldStyle> {
        let caret = self.bus.caret_offset(obj).unwrap_or(0).max(1) - 1;
        let attributes = self.bus.text_attributes(obj, caret);
        let style = FieldStyle {
            font_family: attributes
                .get("family-name")
                .filter(|f| !f.is_empty())
                .cloned(),
            font_points: attributes
                .get("size")
                .and_then(|s| s.trim().trim_end_matches("pt").parse::<f32>().ok())
                .filter(|s| *s > 0.0),
            color: attributes.get("fg-color").and_then(|c| Rgb::parse(c)),
            background: attributes.get("bg-color").and_then(|c| Rgb::parse(c)),
        };
        (style != FieldStyle::default()).then_some(style)
    }

    fn read_text(&self, obj: &Obj, fixed: &Fixed) -> Result<FieldSnapshot, Refusal> {
        let caret = self
            .bus
            .caret_offset(obj)
            .filter(|c| *c >= 0)
            .ok_or(Refusal::Unsupported(reasons::NO_CARET))?;
        let count = self.bus.character_count(obj).unwrap_or(caret).max(caret);
        if let Some((start, end)) = self.bus.selection(obj)
            && start != end
        {
            let lo = start.min(end).max(0);
            let hi = start.max(end).min(count);
            if hi > lo
                && hi - lo <= 96
                && let Some(selected) = self.bus.text(obj, lo, hi)
            {
                let selected_clean = selected.replace('\u{fffc}', "");
                if !selected_clean.trim().is_empty() {
                    let before_start = (lo - 200).max(0);
                    let after_end = (hi + 200).min(count);
                    let before = self
                        .bus
                        .text(obj, before_start, lo)
                        .unwrap_or_default()
                        .replace('\u{fffc}', "");
                    let after = self
                        .bus
                        .text(obj, hi, after_end)
                        .unwrap_or_default()
                        .replace('\u{fffc}', "");
                    let (coords, offset) = placement(fixed.window_relative);
                    let field_frame = self.bus.extents(obj, coords).map(offset);
                    let char_rect = self.bus.character_extents(obj, lo, coords).map(offset);
                    if let Some((selection_rect, caret_exact)) = match (char_rect, field_frame) {
                        (Some(r), _) => Some((r, true)),
                        (None, Some(frame)) => Some((
                            Rect::new(frame.x + 4.0, frame.y, 1.0, frame.height.clamp(8.0, 22.0)),
                            false,
                        )),
                        (None, None) => None,
                    } {
                        return Err(Refusal::Selected(Box::new(SelectionSnapshot {
                            focus_key: obj.key(),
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
                            target: InsertTarget {
                                editable: fixed
                                    .editable
                                    .then(|| (obj.bus.clone(), obj.path.clone())),
                                pid: fixed.pid,
                                input_method: false,
                            },
                        })));
                    }
                }
            }
            return Err(Refusal::Blocked(reasons::SELECTION));
        }
        let max_before = policy::MAX_BEFORE_UTF16 as i32;
        let max_after = policy::MAX_AFTER_UTF16 as i32;
        let start = (caret - max_before).max(0);
        let raw_before = self
            .bus
            .text(obj, start, caret)
            .ok_or(Refusal::Unsupported(reasons::NOT_EDITABLE))?;
        let end = (caret + max_after).min(count);
        let raw_after = if end > caret {
            self.bus.text(obj, caret, end).unwrap_or_default()
        } else {
            String::new()
        };
        let raw_before = raw_before.replace('\u{fffc}', "");
        let raw_after = raw_after.replace('\u{fffc}', "");
        let (before, before_truncated) = policy::bounded_before(&raw_before, start > 0);
        let after = policy::bounded_after(&raw_after, end < count);
        if fixed.single_line && policy::looks_like_address_entry(&format!("{before}{after}")) {
            return Err(Refusal::Unsupported(reasons::CREDENTIAL));
        }

        let (coords, offset) = placement(fixed.window_relative);
        let field_frame = self.bus.extents(obj, coords).map(offset);
        let empty_range = (caret < count)
            .then(|| self.bus.character_extents(obj, caret, coords))
            .flatten()
            .map(offset)
            .map(|r| Rect::new(r.x, r.y, 0.0, r.height));
        let previous = (caret > 0 && !raw_before.ends_with('\n'))
            .then(|| self.bus.character_extents(obj, caret - 1, coords))
            .flatten()
            .map(offset);
        let rtl = policy::is_right_to_left(&before);
        let (caret_rect, caret_exact) =
            match policy::choose_caret(empty_range, previous, field_frame, rtl) {
                Some(rect) => (rect, true),
                None => match field_frame {
                    Some(frame) => (
                        Rect::new(frame.x + 4.0, frame.y, 1.0, frame.height.clamp(8.0, 22.0)),
                        false,
                    ),
                    None => return Err(Refusal::Unsupported(reasons::NO_CARET)),
                },
            };
        Ok(FieldSnapshot {
            focus_key: obj.key(),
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
            single_line: fixed.single_line,
            is_integrated_terminal: fixed.is_integrated_terminal,
            is_code_buffer: fixed.is_code_buffer,
            url: fixed.url.clone(),
            visible_text: None,
            style: fixed.style.clone(),
            target: InsertTarget {
                editable: fixed.editable.then(|| (obj.bus.clone(), obj.path.clone())),
                pid: fixed.pid,
                input_method: false,
            },
        })
    }

    fn visible_text(&mut self, obj: &Obj, field: &FieldSnapshot) -> Option<String> {
        if !self.policy.allows_visible_text(field) {
            return None;
        }
        if let Some((cached, text)) = &self.visible
            && cached == obj
        {
            return text.clone();
        }
        let text = self.capture_visible(obj, field);
        self.visible = Some((obj.clone(), text.clone()));
        text
    }

    fn capture_visible(&self, obj: &Obj, field: &FieldSnapshot) -> Option<String> {
        let field_frame = field.field_frame?;
        let offset = self
            .fixed
            .as_ref()
            .and_then(|(_, fixed)| fixed.window_relative);
        let (coords, place) = placement(offset);
        let mut cursor = self.bus.parent(obj);
        let mut scope: Option<(Obj, Rect)> = None;
        let mut window: Option<(Obj, Rect)> = None;
        for _ in 0..32 {
            let Some(node) = cursor else { break };
            let frame = self.bus.extents(&node, coords).map(place);
            let node_role = self.bus.role(&node).unwrap_or(0);
            if scope.is_none()
                && let Some(frame) = frame
                && frame.contains_rect(&field_frame)
                && field_frame.y - frame.y >= 64.0
            {
                scope = Some((node.clone(), frame));
            }
            if matches!(node_role, role::FRAME | role::WINDOW | role::DIALOG) {
                window = frame.map(|frame| (node.clone(), frame));
                break;
            }
            cursor = self.bus.parent(&node);
        }
        let (_, window_frame) = window?;
        let (scope, scope_frame) = scope?;
        let mut source = AtspiSource {
            bus: &self.bus,
            offset,
            started: Instant::now(),
        };
        visible::capture(
            &mut source,
            &visible::Target {
                scope,
                scope_frame,
                window_frame,
                field: obj.clone(),
                field_frame,
            },
        )
    }
}

struct AtspiSource<'a> {
    bus: &'a Bus,
    offset: Option<(f32, f32)>,
    started: Instant,
}

impl VisibleSource for AtspiSource<'_> {
    type Id = Obj;

    fn node(&mut self, id: &Obj) -> Option<visible::Node> {
        let role = self.bus.role(id)?;
        let states = self.bus.states(id).unwrap_or(0);
        let editable = state::has(states, state::EDITABLE);
        let kind = match role {
            _ if editable => NodeKind::Excluded,
            role::PASSWORD_TEXT | role::TEXT | role::ENTRY | role::COMBO_BOX => NodeKind::Excluded,
            role::TOOL_BAR
            | role::MENU_BAR
            | role::MENU
            | role::POPUP_MENU
            | role::TREE
            | role::TREE_TABLE => NodeKind::Excluded,
            role::LABEL | role::STATIC | role::PARAGRAPH | role::HEADING | role::CAPTION => {
                NodeKind::StaticText
            }
            role::LINK => NodeKind::Link,
            role::SCROLL_PANE
            | role::VIEWPORT
            | role::DOCUMENT_WEB
            | role::DOCUMENT_FRAME
            | role::DOCUMENT_TEXT
            | role::FRAME
            | role::WINDOW
            | role::DIALOG => NodeKind::ClippingContainer,
            _ => NodeKind::Container,
        };
        let (coords, place) = placement(self.offset);
        let frame = self.bus.extents(id, coords).map(place);
        Some(visible::Node {
            kind,
            frame,
            hidden: !state::has(states, state::SHOWING) && !state::has(states, state::VISIBLE),
        })
    }

    fn children(&mut self, id: &Obj) -> Vec<Obj> {
        self.bus.children(id)
    }

    fn text(&mut self, id: &Obj) -> Option<String> {
        let name = self.bus.name(id);
        if !name.trim().is_empty() {
            return Some(name);
        }
        let count = self.bus.character_count(id)?;
        self.bus.text(id, 0, count.min(8_001))
    }

    fn within_budget(&self) -> bool {
        self.started.elapsed() < VISIBLE_BUDGET
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Counting {
    Gtk,
    Qt,
    Characters,
}

impl Counting {
    fn of(toolkit: Option<(String, u32)>) -> Self {
        match toolkit {
            Some((name, 3 | 4)) if name.eq_ignore_ascii_case("gtk") => Counting::Gtk,
            Some((name, 5 | 6)) if name.eq_ignore_ascii_case("qt") => Counting::Qt,
            _ => Counting::Characters,
        }
    }

    fn offsets(self, text: &str) -> usize {
        match self {
            Counting::Qt => text.encode_utf16().count(),
            Counting::Gtk | Counting::Characters => text.chars().count(),
        }
    }

    fn insert_length(self, text: &str) -> usize {
        match self {
            Counting::Gtk => text.len(),
            Counting::Qt | Counting::Characters => self.offsets(text),
        }
    }

    fn offsets_in_graphemes(self, text: &str, graphemes: usize, from_start: bool) -> usize {
        let offsets = |cluster: &str| self.offsets(cluster);
        if from_start {
            text.graphemes(true).take(graphemes).map(offsets).sum()
        } else {
            text.graphemes(true)
                .rev()
                .take(graphemes)
                .map(offsets)
                .sum()
        }
    }
}

pub(super) fn insert(field: &FieldSnapshot, edit: &Edit) -> anyhow::Result<()> {
    if let Some((bus_name, path)) = &field.target.editable {
        match insert_editable(&Obj::new(bus_name.clone(), path.clone()), edit) {
            Ok(()) => return Ok(()),
            Err(err) => log::debug!("autocomplete: EditableText failed, typing instead: {err:#}"),
        }
    }
    let mut display = super::x11::Display::new();
    let front = display.active_window().and_then(|w| w.pid);
    anyhow::ensure!(
        front.is_none_or(|pid| pid == field.target.pid),
        "the field's app is no longer in front"
    );
    super::x11::wait_for_grabbed_key_release(Duration::from_millis(400));
    super::x11::tap_keys(super::x11::XK_BACKSPACE, edit.backward)?;
    super::x11::tap_keys(super::x11::XK_DELETE, edit.forward)?;
    if !edit.text.is_empty() {
        let text = edit.text.replace('\t', " ");
        anyhow::ensure!(
            crate::insert::type_keystrokes(&text)?,
            "this session cannot type into other apps"
        );
    }
    Ok(())
}

fn insert_editable(obj: &Obj, edit: &Edit) -> anyhow::Result<()> {
    let bus = Bus::connect()?;
    let states = bus.states(obj).context("the field is gone")?;
    anyhow::ensure!(
        state::has(states, state::FOCUSED),
        "the field no longer has focus"
    );
    let counting = Counting::of(bus.application(obj).and_then(|app| bus.toolkit(&app)));
    let mut caret = bus.caret_offset(obj).context("no caret")?;
    if edit.backward > 0 {
        let start = (caret - 256).max(0);
        let before = bus
            .text(obj, start, caret)
            .context("no text before the caret")?;
        let count = counting.offsets_in_graphemes(&before, edit.backward, false) as i32;
        let deleted: bool = bus.call(obj, EDITABLE_TEXT, "DeleteText", &(caret - count, caret))?;
        anyhow::ensure!(deleted, "the field refused the deletion");
        caret -= count;
    }
    if edit.forward > 0 {
        let end = bus.character_count(obj).unwrap_or(caret);
        let after = bus
            .text(obj, caret, (caret + 256).min(end))
            .unwrap_or_default();
        let count = counting.offsets_in_graphemes(&after, edit.forward, true) as i32;
        let deleted: bool = bus.call(obj, EDITABLE_TEXT, "DeleteText", &(caret, caret + count))?;
        anyhow::ensure!(deleted, "the field refused the deletion");
    }
    if edit.text.is_empty() {
        return Ok(());
    }
    let inserted: bool = bus.call(
        obj,
        EDITABLE_TEXT,
        "InsertText",
        &(
            caret,
            edit.text.as_str(),
            counting.insert_length(&edit.text) as i32,
        ),
    )?;
    anyhow::ensure!(inserted, "the field refused the text");
    let wanted = caret + counting.offsets(&edit.text) as i32;
    let now = bus.caret_offset(obj);
    if now == Some(caret) || (counting == Counting::Qt && now != Some(wanted)) {
        let _: Result<bool, _> = bus.call(obj, TEXT, "SetCaretOffset", &(wanted,));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_rects_are_none() {
        assert_eq!(rect(0, 0, 0, 0), None);
        assert_eq!(rect(-1, -1, -1, -1), None);
        assert_eq!(rect(10, 20, 0, 18), Some(Rect::new(10.0, 20.0, 0.0, 18.0)));
    }

    #[test]
    fn grapheme_counts_become_character_counts() {
        let characters = Counting::Characters;
        assert_eq!(characters.offsets_in_graphemes("abc", 2, false), 2);
        assert_eq!(
            characters.offsets_in_graphemes("caf\u{65}\u{301}", 1, false),
            2
        );
        assert_eq!(
            characters.offsets_in_graphemes("\u{1F44D}\u{1F3FD} ok", 1, true),
            2
        );
    }

    #[test]
    fn each_toolkit_is_counted_the_way_it_counts() {
        let toolkit = |name: &str, major| Counting::of(Some((name.to_string(), major)));
        assert_eq!(toolkit("gtk", 3), Counting::Gtk);
        assert_eq!(toolkit("GTK", 4), Counting::Gtk);
        assert_eq!(toolkit("Qt", 5), Counting::Qt);
        assert_eq!(toolkit("Qt", 6), Counting::Qt);
        assert_eq!(toolkit("gtk", 2), Counting::Characters);
        assert_eq!(toolkit("Chromium", 1), Counting::Characters);
        assert_eq!(Counting::of(None), Counting::Characters);

        for (text, characters, bytes, units) in
            [("će doći sutra", 13, 15, 13), ("ok 👍🏽 done", 10, 16, 12)]
        {
            assert_eq!(Counting::Gtk.insert_length(text), bytes);
            assert_eq!(Counting::Gtk.offsets(text), characters);
            assert_eq!(Counting::Qt.insert_length(text), units);
            assert_eq!(Counting::Qt.offsets(text), units);
            assert_eq!(Counting::Characters.insert_length(text), characters);
            assert_eq!(Counting::Characters.offsets(text), characters);
        }
        assert_eq!(Counting::Qt.offsets_in_graphemes("x👍", 1, false), 2);
        assert_eq!(Counting::Gtk.offsets_in_graphemes("x👍", 1, false), 1);
    }

    #[test]
    fn objects_from_pairs() {
        let null = (
            "org.a11y.atspi.Registry".to_string(),
            OwnedObjectPath::try_from("/org/a11y/atspi/null").unwrap(),
        );
        assert!(Obj::from_pair(null).is_none());
        let real = (
            ":1.5".to_string(),
            OwnedObjectPath::try_from("/org/a11y/atspi/accessible/7").unwrap(),
        );
        assert_eq!(
            Obj::from_pair(real).unwrap().key(),
            ":1.5/org/a11y/atspi/accessible/7"
        );
    }
}
