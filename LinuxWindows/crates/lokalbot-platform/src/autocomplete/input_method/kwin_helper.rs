use std::collections::HashSet;
use std::os::fd::{AsRawFd as _, RawFd};
use std::os::unix::fs::{FileTypeExt as _, PermissionsExt as _};
use std::os::unix::net::{UnixListener, UnixStream};

use anyhow::{Context as _, bail};
use wayland_client::backend::WaylandError;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_region, wl_registry, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, delegate_noop, event_created_child,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    wp_fractional_scale_v1::{self, WpFractionalScaleV1},
};
use wayland_protocols::wp::input_method::zv1::client::{
    zwp_input_method_context_v1::{self, ZwpInputMethodContextV1},
    zwp_input_method_v1::{self, ZwpInputMethodV1},
    zwp_input_panel_surface_v1::ZwpInputPanelSurfaceV1,
    zwp_input_panel_v1::ZwpInputPanelV1,
};
use wayland_protocols::wp::viewporter::client::{
    wp_viewport::WpViewport, wp_viewporter::WpViewporter,
};

use super::super::AcceptKeys;
use super::kwin_wire::{self, Event, FieldAction, Inbox, Outbox, Request, Surrounding, VERSION};
use super::overlay_pill::OverlayPill;
use super::wlroots::{Keymap, Modifiers, clipped};

const KEY_RELEASED: u32 = 0;
const KEY_PRESSED: u32 = 1;
const KEY_REPEATED: u32 = 2;

pub(crate) fn run() -> i32 {
    if std::env::var_os("WAYLAND_SOCKET").is_none() {
        eprintln!(
            "lokalbot: --kwin-input-method is started by KDE Plasma. To use it, choose LokalBot in System Settings, Keyboard, Virtual Keyboard."
        );
        return 2;
    }
    match serve() {
        Ok(()) => 0,
        Err(err) => {
            log::warn!("kwin input method: {err:#}");
            1
        }
    }
}

fn serve() -> anyhow::Result<()> {
    let conn = Connection::connect_to_env().context("KWin gave no connection")?;
    let (globals, mut queue) = registry_queue_init::<Helper>(&conn)?;
    let qh = queue.handle();
    let input_method: ZwpInputMethodV1 = globals
        .bind(&qh, 1..=1, ())
        .context("KWin offered no input method protocol")?;
    let overlay = OverlayPill::bind_panel(&globals, &qh);
    if overlay.is_none() {
        log::warn!("kwin input method: KWin offered no input panel; suggestions cannot be drawn");
    }
    let path = kwin_wire::socket_path()?;
    let listener = listen(&path)?;
    log::info!("kwin input method: ready");
    let mut helper = Helper {
        qh,
        _input_method: input_method,
        overlay,
        context: None,
        serial: 0,
        field: Field::default(),
        keyboard: None,
        wants_grab: false,
        keymap: None,
        modifiers: Modifiers::default(),
        taken: HashSet::new(),
        last_key: (0, 0),
        accept: AcceptKeys::default(),
        shown: false,
        app: None,
    };
    let result = (|| -> anyhow::Result<()> {
        loop {
            helper.accept(&listener);
            queue
                .dispatch_pending(&mut helper)
                .context("the input method connection failed")?;
            helper.read_app();
            helper.deliver_pending();
            match conn.flush() {
                Ok(()) | Err(WaylandError::Io(_)) => {}
                Err(err) => bail!("lost the connection to KWin: {err}"),
            }
            helper.flush_app();
            let Some(guard) = queue.prepare_read() else {
                continue;
            };
            let app_fd = helper.app.as_ref().map(|app| app.stream.as_raw_fd());
            let app_writes = helper
                .app
                .as_ref()
                .is_some_and(|app| !app.outbox.is_empty());
            let mut fds = vec![
                pollfd(guard.connection_fd().as_raw_fd(), libc::POLLIN),
                pollfd(listener.as_raw_fd(), libc::POLLIN),
            ];
            if let Some(fd) = app_fd {
                let mut events = libc::POLLIN;
                if app_writes {
                    events |= libc::POLLOUT;
                }
                fds.push(pollfd(fd, events));
            }
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, -1) };
            if ready < 0
                && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
            {
                bail!("could not wait for KWin");
            }
            if fds[0].revents != 0 {
                match guard.read() {
                    Ok(_) => {}
                    Err(WaylandError::Io(err)) if err.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(err) => bail!("lost the connection to KWin: {err}"),
                }
            } else {
                drop(guard);
            }
        }
    })();
    helper.drop_app();
    let _ = std::fs::remove_file(&path);
    result
}

fn pollfd(fd: RawFd, events: libc::c_short) -> libc::pollfd {
    libc::pollfd {
        fd,
        events,
        revents: 0,
    }
}

fn listen(path: &std::path::Path) -> anyhow::Result<UnixListener> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_socket() => {
            let _ = std::fs::remove_file(path);
        }
        Ok(_) => bail!("{} is in the way", path.display()),
        Err(_) => {}
    }
    let listener = UnixListener::bind(path)
        .with_context(|| format!("could not listen at {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    listener.set_nonblocking(true)?;
    Ok(listener)
}

pub(super) fn content_v3(purpose: u32, hint: u32) -> (u32, u32) {
    let purpose = match purpose {
        0..=8 => purpose,
        9..=12 => purpose + 1,
        _ => u32::MAX,
    };
    (purpose, hint)
}

#[derive(Default)]
struct Pending {
    left: bool,
    field: bool,
    content: Option<(u32, u32)>,
    surrounding: Option<Surrounding>,
}

#[derive(Default)]
struct Field {
    generation: u64,
    content: Option<(u32, u32)>,
    pending: Pending,
}

impl Field {
    fn activate(&mut self) {
        self.content = None;
        self.reset();
    }

    fn reset(&mut self) {
        self.generation += 1;
        self.pending.field = true;
        self.pending.content = self.content;
        self.pending.surrounding = None;
    }

    fn deactivate(&mut self) {
        self.content = None;
        self.pending = Pending {
            left: true,
            ..Pending::default()
        };
    }

    fn set_content(&mut self, content: (u32, u32)) {
        let previous = self.content.replace(content);
        let allowed = field_allowed(self.content);
        self.pending.content = self.content;
        if previous.is_some() && field_allowed(previous) != allowed {
            self.reset();
        } else if !allowed {
            self.pending.surrounding = None;
        }
    }

    fn allows(&self, generation: u64) -> bool {
        self.generation == generation && field_allowed(self.content)
    }
}

struct App {
    stream: UnixStream,
    inbox: Inbox,
    outbox: Outbox,
    ready: bool,
    reading: bool,
}

impl App {
    fn connect(stream: UnixStream, occupied: bool) -> Option<Self> {
        if occupied {
            return None;
        }
        kwin_wire::authenticate(&stream).ok()?;
        stream.set_nonblocking(true).ok()?;
        Some(Self {
            stream,
            inbox: Inbox::default(),
            outbox: Outbox::default(),
            ready: false,
            reading: false,
        })
    }

    fn accepts(&mut self, request: &Request) -> bool {
        if let Request::Hello { version } = request {
            if self.ready || *version != VERSION {
                return false;
            }
            self.ready = true;
        }
        self.ready
    }
}

fn field_allowed(content: Option<(u32, u32)>) -> bool {
    content.is_some_and(|(purpose, hint)| super::Content { purpose, hint }.refusal().is_none())
}

struct Helper {
    qh: QueueHandle<Helper>,
    _input_method: ZwpInputMethodV1,
    overlay: Option<OverlayPill>,
    context: Option<ZwpInputMethodContextV1>,
    serial: u32,
    field: Field,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    wants_grab: bool,
    keymap: Option<Keymap>,
    modifiers: Modifiers,
    taken: HashSet<u32>,
    last_key: (u32, u32),
    accept: AcceptKeys,
    shown: bool,
    app: Option<App>,
}

impl Helper {
    fn send(&mut self, event: &Event) {
        if let Some(app) = &mut self.app
            && (app.ready || matches!(event, Event::Hello { .. }))
        {
            app.outbox.push(event);
        }
    }

    fn accept(&mut self, listener: &UnixListener) {
        loop {
            match listener.accept() {
                Ok((stream, _)) => {
                    let Some(app) = App::connect(stream, self.app.is_some()) else {
                        continue;
                    };
                    self.app = Some(app);
                    self.send(&Event::Hello { version: VERSION });
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    }

    fn drop_app(&mut self) {
        let Some(mut app) = self.app.take() else {
            return;
        };
        app.inbox.clear();
        app.outbox.clear();
        log::info!("kwin input method: LokalBot disconnected");
        self.set_grab(false);
        self.hide_ghost();
        self.accept = AcceptKeys::default();
        self.field.pending.surrounding = None;
    }

    fn read_app(&mut self) {
        let Some(app) = &mut self.app else {
            return;
        };
        if !matches!(app.inbox.fill(&mut app.stream), Ok(true)) {
            self.drop_app();
            return;
        }
        loop {
            let Some(app) = &mut self.app else {
                return;
            };
            match app.inbox.next::<Request>() {
                None => return,
                Some(Ok(request)) => self.request(request),
                Some(Err(err)) => {
                    log::warn!("kwin input method: unreadable request: {err}");
                    self.drop_app();
                    return;
                }
            }
        }
    }

    fn flush_app(&mut self) {
        let Some(app) = &mut self.app else {
            return;
        };
        if app.outbox.flush(&mut app.stream).is_err() {
            self.drop_app();
        }
    }

    fn request(&mut self, request: Request) {
        if !self.app.as_mut().is_some_and(|app| app.accepts(&request)) {
            self.drop_app();
            return;
        }
        match request {
            Request::Hello { .. } => {
                log::info!("kwin input method: LokalBot connected");
                if self.context.is_some() {
                    self.field.pending.field = true;
                    self.field.pending.content = self.field.content;
                }
            }
            Request::Reading { on } => {
                if let Some(app) = &mut self.app {
                    app.reading = on;
                }
                if !on {
                    self.field.pending.surrounding = None;
                    self.set_grab(false);
                    self.hide_ghost();
                }
            }
            Request::Keys {
                accept,
                full,
                picker_count,
            } => self.accept = kwin_wire::accept_keys(accept, full, picker_count),
            Request::Field { generation, action } => {
                if self.app.as_ref().is_some_and(|app| app.reading) && self.field.allows(generation)
                {
                    self.apply(action);
                }
            }
        }
    }

    fn apply(&mut self, action: FieldAction) {
        match action {
            FieldAction::Grab { on } => self.set_grab(on),
            FieldAction::Ghost {
                text,
                emphasis_chars,
                dark,
            } => self.show(&text, emphasis_chars, dark),
            FieldAction::Nudge => self.nudge(),
            FieldAction::Commit {
                delete_before,
                delete_after,
                text,
                next,
                next_emphasis_chars,
                dark,
            } => {
                let Some(context) = &self.context else {
                    return;
                };
                if delete_before > 0 || delete_after > 0 {
                    let index = -i32::try_from(delete_before).unwrap_or(i32::MAX);
                    context.delete_surrounding_text(index, delete_before + delete_after);
                }
                if !text.is_empty() {
                    context.commit_string(self.serial, clipped(&text).to_string());
                }
                self.show(&next, next_emphasis_chars, dark);
            }
            FieldAction::PassThrough { key } => {
                let scancode = self
                    .keymap
                    .as_ref()
                    .and_then(|keymap| keymap.scancode(key.into()));
                if let (Some(context), Some(scancode)) = (&self.context, scancode) {
                    let (serial, time) = self.last_key;
                    context.key(serial, time, scancode, KEY_PRESSED);
                    context.key(serial, time, scancode, KEY_RELEASED);
                }
            }
        }
    }

    fn show(&mut self, text: &str, emphasis_chars: usize, dark: bool) {
        if self.context.is_none() || text.trim().is_empty() {
            self.hide_ghost();
            return;
        }
        if let Some(overlay) = &mut self.overlay {
            overlay.show(clipped(text), emphasis_chars, dark, &self.qh);
            self.shown = true;
        } else {
            self.shown = false;
        }
    }

    fn hide_ghost(&mut self) {
        self.shown = false;
        if let Some(overlay) = &mut self.overlay {
            overlay.hide();
        }
    }

    fn nudge(&mut self) {
        let Some(context) = &self.context else {
            return;
        };
        context.preedit_cursor(0);
        context.preedit_string(self.serial, String::new(), String::new());
    }

    fn set_grab(&mut self, on: bool) {
        self.wants_grab = on && self.overlay.is_some();
        if !self.wants_grab {
            self.end_grab();
        } else if self.keyboard.is_none()
            && let Some(context) = &self.context
        {
            self.keyboard = Some(context.grab_keyboard(&self.qh, ()));
        }
    }

    fn end_grab(&mut self) {
        self.taken.clear();
        if let Some(keyboard) = self.keyboard.take() {
            keyboard.release();
        }
    }

    fn deliver_pending(&mut self) {
        let pending = std::mem::take(&mut self.field.pending);
        let Some(app) = self.app.as_ref().filter(|app| app.ready) else {
            return;
        };
        let surrounding = pending
            .surrounding
            .filter(|_| app.reading && field_allowed(self.field.content));
        if pending.left {
            self.send(&Event::NoField);
        }
        if pending.field {
            self.send(&Event::Field {
                generation: self.field.generation,
            });
        }
        if pending.content.is_some() || surrounding.is_some() {
            self.send(&Event::State {
                content: pending.content,
                surrounding,
            });
        }
    }

    fn on_key(&mut self, serial: u32, time: u32, scancode: u32, state: u32) {
        self.last_key = (serial, time);
        let Some(context) = self.context.clone() else {
            return;
        };
        match state {
            KEY_PRESSED => {
                let bound = self
                    .keymap
                    .as_ref()
                    .and_then(|keymap| keymap.key(scancode))
                    .filter(|key| self.accept.takes(*key));
                if field_allowed(self.field.content)
                    && self.wants_grab
                    && self.app.is_some()
                    && self.modifiers.plain()
                    && let Some(key) = bound
                {
                    self.taken.insert(scancode);
                    self.send(&Event::Key { key: key.into() });
                    return;
                }
                let is_modifier = self
                    .keymap
                    .as_ref()
                    .is_some_and(|keymap| keymap.modifiers.contains(&scancode));
                if !is_modifier && self.shown {
                    self.hide_ghost();
                    self.send(&Event::Passed);
                }
                context.key(serial, time, scancode, KEY_PRESSED);
            }
            KEY_RELEASED => {
                if !self.taken.remove(&scancode) {
                    context.key(serial, time, scancode, KEY_RELEASED);
                }
            }
            KEY_REPEATED if !self.taken.contains(&scancode) => {
                context.key(serial, time, scancode, KEY_REPEATED);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Helper {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpInputMethodV1, ()> for Helper {
    fn event(
        state: &mut Self,
        _: &ZwpInputMethodV1,
        event: zwp_input_method_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        log::debug!(
            "kwin input method: {}",
            match &event {
                zwp_input_method_v1::Event::Activate { .. } => "activate",
                zwp_input_method_v1::Event::Deactivate { .. } => "deactivate",
                _ => "other",
            }
        );
        match event {
            zwp_input_method_v1::Event::Activate { id } => {
                state.set_grab(false);
                state.field.activate();
                if let Some(old) = state.context.replace(id) {
                    old.destroy();
                }
                state.hide_ghost();
            }
            zwp_input_method_v1::Event::Deactivate { context } => {
                if state.context.as_ref() != Some(&context) {
                    context.destroy();
                    return;
                }
                state.set_grab(false);
                state.context = None;
                context.destroy();
                state.field.deactivate();
                state.hide_ghost();
            }
            _ => {}
        }
    }

    event_created_child!(Helper, ZwpInputMethodV1, [
        zwp_input_method_v1::EVT_ACTIVATE_OPCODE => (ZwpInputMethodContextV1, ()),
    ]);
}

impl Dispatch<ZwpInputMethodContextV1, ()> for Helper {
    fn event(
        state: &mut Self,
        context: &ZwpInputMethodContextV1,
        event: zwp_input_method_context_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if state.context.as_ref() != Some(context) {
            return;
        }
        use zwp_input_method_context_v1::Event as E;
        log::debug!(
            "kwin input method: {}",
            match &event {
                E::SurroundingText { .. } => "surrounding text",
                E::Reset => "reset",
                E::ContentType { .. } => "content type",
                E::CommitState { .. } => "commit state",
                E::InvokeAction { .. } => "invoke action",
                E::PreferredLanguage { .. } => "preferred language",
                _ => "other",
            }
        );
        match event {
            E::SurroundingText {
                text,
                cursor,
                anchor,
            } => {
                if state
                    .app
                    .as_ref()
                    .is_some_and(|app| app.ready && app.reading)
                    && (state.field.content.is_none() || field_allowed(state.field.content))
                {
                    state.field.pending.surrounding = Some(Surrounding {
                        text,
                        cursor,
                        anchor,
                    });
                }
            }
            E::Reset => {
                state.set_grab(false);
                state.field.reset();
                state.hide_ghost();
            }
            E::ContentType { hint, purpose } => {
                state.field.set_content(content_v3(purpose, hint));
                if !field_allowed(state.field.content) {
                    state.set_grab(false);
                    state.hide_ghost();
                }
            }
            E::CommitState { serial } => state.serial = serial,
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Helper {
    fn event(
        state: &mut Self,
        keyboard: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if state.keyboard.as_ref() != Some(keyboard) {
            return;
        }
        match event {
            wl_keyboard::Event::Keymap { format, fd, size } => {
                if format == WEnum::Value(wl_keyboard::KeymapFormat::XkbV1) {
                    match Keymap::read(&fd, size as usize) {
                        Ok(keymap) => state.keymap = Some(keymap),
                        Err(err) => {
                            log::warn!("kwin input method: {err:#}");
                            state.keymap = None;
                        }
                    }
                }
            }
            wl_keyboard::Event::Key {
                serial,
                time,
                key,
                state: pressed,
            } => {
                let pressed = match pressed {
                    WEnum::Value(value) => value.into(),
                    WEnum::Unknown(raw) => raw,
                };
                state.on_key(serial, time, key, pressed);
            }
            wl_keyboard::Event::Modifiers {
                serial,
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            } => {
                state.modifiers = Modifiers {
                    depressed: mods_depressed,
                    latched: mods_latched,
                    locked: mods_locked,
                    group,
                };
                if let Some(context) = &state.context {
                    context.modifiers(serial, mods_depressed, mods_latched, mods_locked, group);
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(Helper: ignore wl_compositor::WlCompositor);
delegate_noop!(Helper: ignore wl_region::WlRegion);
delegate_noop!(Helper: ignore wl_shm::WlShm);
delegate_noop!(Helper: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Helper: ignore ZwpInputPanelV1);
delegate_noop!(Helper: ignore ZwpInputPanelSurfaceV1);
delegate_noop!(Helper: ignore WpViewporter);
delegate_noop!(Helper: ignore WpViewport);
delegate_noop!(Helper: ignore WpFractionalScaleManagerV1);

impl Dispatch<wl_surface::WlSurface, ()> for Helper {
    fn event(
        state: &mut Self,
        _: &wl_surface::WlSurface,
        event: wl_surface::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_surface::Event::PreferredBufferScale { factor } = event
            && let Some(overlay) = &mut state.overlay
        {
            overlay.on_preferred_buffer_scale(factor, qh);
        }
    }
}

impl Dispatch<WpFractionalScaleV1, ()> for Helper {
    fn event(
        state: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event
            && let Some(overlay) = &mut state.overlay
        {
            overlay.on_fractional_scale(scale, qh);
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, ()> for Helper {
    fn event(
        state: &mut Self,
        buffer: &wl_buffer::WlBuffer,
        event: wl_buffer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, wl_buffer::Event::Release)
            && let Some(overlay) = &mut state.overlay
        {
            overlay.on_buffer_release(buffer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_purposes_from_text_input_v1_land_on_v3s_numbers() {
        assert_eq!(content_v3(8, 0xc0), (8, 0xc0));
        assert_eq!(content_v3(0, 0x200), (0, 0x200));
        assert_eq!(content_v3(9, 0), (10, 0), "date");
        assert_eq!(content_v3(12, 0), (13, 0), "terminal");
        assert_eq!(content_v3(40, 0).0, u32::MAX, "unknown is not prose");
    }

    #[test]
    fn a_stale_socket_is_replaced_and_anything_else_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(kwin_wire::SOCKET_NAME);
        let first = listen(&path).unwrap();
        drop(first);
        assert!(path.exists());
        let _second = listen(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let other = dir.path().join("plain-file");
        std::fs::write(&other, "keep me").unwrap();
        assert!(listen(&other).is_err());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep me");
    }

    #[test]
    fn an_active_connection_cannot_be_replaced_and_requires_a_matching_hello() {
        let (a, _b) = UnixStream::pair().unwrap();
        let mut app = App::connect(a, false).unwrap();
        assert!(!app.accepts(&Request::Reading { on: true }));
        assert!(!app.accepts(&Request::Hello {
            version: VERSION + 1
        }));
        assert!(app.accepts(&Request::Hello { version: VERSION }));
        assert!(app.accepts(&Request::Reading { on: true }));
        assert!(!app.accepts(&Request::Hello { version: VERSION }));
        let (c, _d) = UnixStream::pair().unwrap();
        assert!(App::connect(c, true).is_none());
    }

    #[test]
    fn queued_edits_expire_even_when_the_next_field_is_also_prose() {
        let mut field = Field::default();
        field.activate();
        field.set_content(content_v3(0, 0));
        let first = field.generation;
        assert!(field.allows(first));

        field.activate();
        assert!(!field.allows(field.generation));
        field.set_content(content_v3(0, 0));
        assert!(!field.allows(first));
        assert!(field.allows(field.generation));

        let second = field.generation;
        field.deactivate();
        assert!(!field.allows(second));
        field.activate();
        field.set_content(content_v3(0, 0));
        assert!(field.pending.left && field.pending.field);
        assert!(!field.allows(second));
    }

    #[test]
    fn resetting_the_same_context_reannounces_its_type_but_discards_text_and_edits() {
        for content in [None, Some(content_v3(0, 0)), Some(content_v3(8, 0))] {
            let mut field = Field::default();
            field.activate();
            if let Some(content) = content {
                field.set_content(content);
            }
            let old = field.generation;
            field.pending = Pending {
                surrounding: Some(Surrounding {
                    text: "earlier".into(),
                    cursor: 7,
                    anchor: 7,
                }),
                ..Pending::default()
            };
            field.reset();
            assert!(field.pending.field);
            assert_eq!(field.pending.content, content);
            assert!(field.pending.surrounding.is_none());
            assert!(!field.allows(old));
            assert_eq!(field.allows(field.generation), field_allowed(content));
        }
    }

    #[test]
    fn a_content_change_before_reset_keeps_the_new_restriction() {
        let mut field = Field::default();
        field.activate();
        field.set_content(content_v3(0, 0));
        let prose = field.generation;
        field.set_content(content_v3(8, 0));
        assert_ne!(field.generation, prose);
        field.reset();
        assert_eq!(field.pending.content, Some(content_v3(8, 0)));
        assert!(!field.allows(field.generation));
        let restricted = field.generation;
        field.set_content(content_v3(0, 0));
        assert!(!field.allows(restricted));
        assert!(!field.allows(prose));
        assert!(field.allows(field.generation));
    }

    #[test]
    fn only_known_prose_fields_allow_text_and_editing() {
        assert!(field_allowed(Some(content_v3(0, 0))));
        assert!(field_allowed(Some(content_v3(7, 0x200))));
        assert!(!field_allowed(None));
        for field in [(8, 0), (9, 0), (0, 0x40), (0, 0x80), (13, 0)] {
            assert!(!field_allowed(Some(field)));
        }
    }
}
