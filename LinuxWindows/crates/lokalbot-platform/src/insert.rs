use std::sync::LazyLock;
use std::time::Duration;

use anyhow::Context as _;
use parking_lot::Mutex;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertMethod {
    Paste,
    Type,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertOutcome {
    Inserted,
    CopiedToClipboard,
}

const RESTORE_AFTER: Duration = Duration::from_millis(300);
const MODIFIER_WAIT: Duration = Duration::from_millis(600);

static CLIPBOARD: LazyLock<Mutex<Option<arboard::Clipboard>>> = LazyLock::new(|| Mutex::new(None));

fn with_clipboard<T>(
    action: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
) -> anyhow::Result<T> {
    let mut guard = CLIPBOARD.lock();
    let clipboard = match guard.as_mut() {
        Some(clipboard) => clipboard,
        None => guard.insert(arboard::Clipboard::new().context("the clipboard is unavailable")?),
    };
    Ok(action(clipboard)?)
}

enum Saved {
    Text(String),
    Image(arboard::ImageData<'static>),
    Nothing,
}

fn save_clipboard() -> Saved {
    if let Ok(text) = with_clipboard(|c| c.get_text()) {
        return Saved::Text(text);
    }
    match with_clipboard(|c| c.get_image()) {
        Ok(image) => Saved::Image(image),
        Err(_) => Saved::Nothing,
    }
}

pub(crate) struct ClipboardSnapshot(Saved);

impl ClipboardSnapshot {
    pub(crate) fn text(&self) -> Option<String> {
        match &self.0 {
            Saved::Text(text) => Some(text.clone()),
            _ => None,
        }
    }
}

pub(crate) fn snapshot_clipboard() -> ClipboardSnapshot {
    ClipboardSnapshot(save_clipboard())
}

pub(crate) fn restore_clipboard(saved: ClipboardSnapshot) {
    let restored = match saved.0 {
        Saved::Text(text) => set_generated_text(text),
        Saved::Image(image) => with_clipboard(|c| c.set_image(image)),
        Saved::Nothing => with_clipboard(|c| c.clear()),
    };
    if let Err(err) = restored {
        log::debug!("clipboard restore failed: {err:#}");
    }
}

#[cfg(target_os = "linux")]
fn set_generated_text(text: String) -> anyhow::Result<()> {
    use arboard::SetExtLinux;
    with_clipboard(|c| c.set().exclude_from_history().text(text))
}

#[cfg(windows)]
fn set_generated_text(text: String) -> anyhow::Result<()> {
    use arboard::SetExtWindows;
    with_clipboard(|c| {
        c.set()
            .exclude_from_history()
            .exclude_from_cloud()
            .exclude_from_monitoring()
            .text(text)
    })
}

#[cfg(not(any(windows, target_os = "linux")))]
fn set_generated_text(text: String) -> anyhow::Result<()> {
    with_clipboard(|c| c.set_text(text))
}

pub(crate) fn clipboard_text() -> Option<String> {
    with_clipboard(|c| c.get_text()).ok()
}

pub(crate) fn send_copy(app_name: &str, app_id: &str) -> anyhow::Result<bool> {
    if crate::autocomplete::policy::is_terminal_app(app_name, app_id)
        || paste_combo(crate::activity::focused_app_hint().as_deref()) == PasteCombo::ShiftInsert
    {
        return Ok(false);
    }
    keys::send_copy()
}

pub fn copy_to_clipboard(text: &str) -> anyhow::Result<()> {
    with_clipboard(|c| c.set_text(text))
}

pub fn insert_text(text: &str, method: InsertMethod) -> anyhow::Result<InsertOutcome> {
    if text.is_empty() {
        return Ok(InsertOutcome::Inserted);
    }
    match method {
        InsertMethod::Paste => paste(text),
        InsertMethod::Type => match keys::type_text(text) {
            Ok(true) => Ok(InsertOutcome::Inserted),
            Ok(false) => fallback(text),
            Err(err) => {
                log::warn!("typing failed, copying instead: {err:#}");
                fallback(text)
            }
        },
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn type_keystrokes(text: &str) -> anyhow::Result<bool> {
    keys::type_text(text)
}

fn fallback(text: &str) -> anyhow::Result<InsertOutcome> {
    copy_to_clipboard(text)?;
    Ok(InsertOutcome::CopiedToClipboard)
}

fn paste(text: &str) -> anyhow::Result<InsertOutcome> {
    let combo = paste_combo(crate::activity::focused_app_hint().as_deref());
    match paste_prepared(text, combo, save_clipboard(), &|| true)? {
        PasteOutcome::Pasted => Ok(InsertOutcome::Inserted),
        PasteOutcome::LeftOnClipboard => Ok(InsertOutcome::CopiedToClipboard),
        PasteOutcome::Skipped => anyhow::bail!("paste cancelled"),
    }
}

fn paste_prepared(
    text: &str,
    combo: PasteCombo,
    saved: Saved,
    can_publish: &dyn Fn() -> bool,
) -> anyhow::Result<PasteOutcome> {
    if !can_publish() {
        return Ok(PasteOutcome::Skipped);
    }
    set_generated_text(text.to_string())?;
    #[cfg(target_os = "linux")]
    let saved_primary = (combo == PasteCombo::ShiftInsert).then(|| primary::replace(text));
    let denied = std::cell::Cell::new(false);
    let authorized = || {
        if denied.get() || !can_publish() {
            denied.set(true);
            return false;
        }
        true
    };
    let sent = match keys::send_paste(combo, &authorized) {
        Ok(sent) => sent,
        Err(err) => {
            log::warn!("paste keystroke failed: {err:#}");
            false
        }
    };
    if !sent && authorized() {
        if let Err(err) = copy_to_clipboard(text) {
            log::debug!("copying the text again failed: {err:#}");
        }
        return Ok(PasteOutcome::LeftOnClipboard);
    }
    if sent {
        std::thread::sleep(RESTORE_AFTER);
    }
    let revoked = !sent || !authorized();
    if (revoked || !matches!(saved, Saved::Nothing)) && clipboard_text().as_deref() == Some(text) {
        restore_clipboard(ClipboardSnapshot(saved));
    }
    #[cfg(target_os = "linux")]
    if let Some(previous) = saved_primary
        && (previous.is_some() || revoked)
    {
        primary::restore(text, previous.unwrap_or_default());
    }
    Ok(if sent {
        PasteOutcome::Pasted
    } else {
        PasteOutcome::Skipped
    })
}

static PASTE_QUEUE: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteOutcome {
    Pasted,
    LeftOnClipboard,
    Skipped,
}

pub fn paste_checked(
    text: &str,
    still_valid: impl FnOnce() -> bool,
) -> anyhow::Result<PasteOutcome> {
    paste_authorized(text, still_valid, &|| true)
}

pub fn paste_authorized(
    text: &str,
    still_valid: impl FnOnce() -> bool,
    can_publish: &dyn Fn() -> bool,
) -> anyhow::Result<PasteOutcome> {
    let _turn = PASTE_QUEUE.lock();
    if !still_valid() {
        return Ok(PasteOutcome::Skipped);
    }
    let combo = paste_combo(crate::activity::focused_app_hint().as_deref());
    let saved = save_clipboard();
    paste_prepared(text, combo, saved, can_publish)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PasteCombo {
    CtrlV,
    ShiftInsert,
}

pub(crate) const TERMINALS: &[&str] = &[
    "gnome-terminal",
    "gnome-terminal-server",
    "org.gnome.terminal",
    "ptyxis",
    "org.gnome.ptyxis",
    "kgx",
    "org.gnome.console",
    "konsole",
    "org.kde.konsole",
    "xterm",
    "uxterm",
    "urxvt",
    "rxvt",
    "alacritty",
    "org.alacritty",
    "kitty",
    "rio",
    "com.raphaelamorim.rio",
    "foot",
    "footclient",
    "wezterm",
    "wezterm-gui",
    "org.wezfurlong.wezterm",
    "tilix",
    "com.gexperts.tilix",
    "terminator",
    "xfce4-terminal",
    "lxterminal",
    "mate-terminal",
    "qterminal",
    "terminology",
    "st",
    "st-256color",
    "sakura",
    "guake",
    "yakuake",
    "tilda",
    "ghostty",
    "com.mitchellh.ghostty",
    "blackbox",
    "com.raggesilver.blackbox",
    "windowsterminal.exe",
    "openconsole.exe",
    "conhost.exe",
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "mintty.exe",
    "putty.exe",
    "alacritty.exe",
    "rio.exe",
    "wezterm-gui.exe",
    "tabby.exe",
    "conemu.exe",
    "conemu64.exe",
];

pub(crate) fn paste_combo(app: Option<&str>) -> PasteCombo {
    match app {
        Some(app) if TERMINALS.contains(&app.to_lowercase().as_str()) => PasteCombo::ShiftInsert,
        _ => PasteCombo::CtrlV,
    }
}

pub fn insertion_limitation() -> Option<String> {
    keys::limitation()
}

#[cfg(target_os = "linux")]
pub(crate) fn primary_text() -> Option<String> {
    use arboard::{GetExtLinux, LinuxClipboardKind};
    with_clipboard(|c| c.get().clipboard(LinuxClipboardKind::Primary).text()).ok()
}

#[cfg(target_os = "linux")]
mod primary {
    use arboard::{GetExtLinux, LinuxClipboardKind, SetExtLinux};

    use super::with_clipboard;

    pub(super) fn replace(text: &str) -> Option<String> {
        let previous =
            with_clipboard(|c| c.get().clipboard(LinuxClipboardKind::Primary).text()).ok();
        if let Err(err) =
            with_clipboard(|c| c.set().clipboard(LinuxClipboardKind::Primary).text(text))
        {
            log::debug!("primary selection unavailable: {err:#}");
        }
        previous
    }

    pub(super) fn restore(text: &str, previous: String) {
        let current =
            with_clipboard(|c| c.get().clipboard(LinuxClipboardKind::Primary).text()).ok();
        if current.as_deref() == Some(text) {
            let _ = with_clipboard(|c| {
                c.set()
                    .clipboard(LinuxClipboardKind::Primary)
                    .text(previous)
            });
        }
    }
}

#[cfg(windows)]
mod keys {
    use std::time::{Duration, Instant};

    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput, VIRTUAL_KEY, VK_C,
        VK_CONTROL, VK_INSERT, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL,
        VK_RETURN, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_TAB, VK_V,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    use super::{MODIFIER_WAIT, PasteCombo};

    const TYPE_PACE: Duration = Duration::from_millis(15);
    const MASK_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

    fn key(vk: VIRTUAL_KEY, up: bool) -> INPUT {
        let mut flags = if up {
            KEYEVENTF_KEYUP
        } else {
            KEYBD_EVENT_FLAGS(0)
        };
        if vk == VK_INSERT {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn unicode(unit: u16, up: bool) -> INPUT {
        let mut flags = KEYEVENTF_UNICODE;
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    fn release_dangling(sent_inputs: &[INPUT]) {
        let mut held_vk: Vec<VIRTUAL_KEY> = Vec::new();
        for input in sent_inputs {
            if input.r#type != INPUT_KEYBOARD {
                continue;
            }
            let ki = unsafe { input.Anonymous.ki };
            if ki.dwFlags.contains(KEYEVENTF_UNICODE) || ki.wVk.0 == 0 {
                continue;
            }
            if ki.dwFlags.contains(KEYEVENTF_KEYUP) {
                if let Some(pos) = held_vk.iter().rposition(|&vk| vk == ki.wVk) {
                    held_vk.remove(pos);
                }
            } else {
                held_vk.push(ki.wVk);
            }
        }
        if !held_vk.is_empty() {
            let ups: Vec<INPUT> = held_vk.into_iter().rev().map(|vk| key(vk, true)).collect();
            let _ = unsafe { SendInput(&ups, size_of::<INPUT>() as i32) };
        }
    }

    fn send(inputs: &[INPUT]) -> anyhow::Result<()> {
        let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
        if sent as usize != inputs.len() {
            release_dangling(&inputs[..(sent as usize).min(inputs.len())]);
            anyhow::bail!(
                "Windows accepted {sent} of {} key events: {}",
                inputs.len(),
                std::io::Error::last_os_error()
            );
        }
        Ok(())
    }

    fn is_down(vk: VIRTUAL_KEY) -> bool {
        (unsafe { GetAsyncKeyState(i32::from(vk.0)) } as u16 & 0x8000) != 0
    }

    const MODIFIERS: [VIRTUAL_KEY; 11] = [
        VK_SHIFT,
        VK_LSHIFT,
        VK_RSHIFT,
        VK_CONTROL,
        VK_LCONTROL,
        VK_RCONTROL,
        VK_MENU,
        VK_LMENU,
        VK_RMENU,
        VK_LWIN,
        VK_RWIN,
    ];

    fn release_modifiers() -> anyhow::Result<()> {
        let deadline = Instant::now() + MODIFIER_WAIT;
        while MODIFIERS.iter().any(|&vk| is_down(vk)) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let held: Vec<VIRTUAL_KEY> = MODIFIERS.into_iter().filter(|&vk| is_down(vk)).collect();
        if held.is_empty() {
            return Ok(());
        }
        let mut inputs = vec![key(MASK_KEY, false), key(MASK_KEY, true)];
        inputs.extend(held.into_iter().map(|vk| key(vk, true)));
        send(&inputs)
    }

    pub(super) fn send_paste(
        combo: PasteCombo,
        authorized: &dyn Fn() -> bool,
    ) -> anyhow::Result<bool> {
        release_modifiers()?;
        if !authorized() {
            return Ok(false);
        }
        let (modifier, letter) = match combo {
            PasteCombo::CtrlV => (VK_CONTROL, VK_V),
            PasteCombo::ShiftInsert => (VK_SHIFT, VK_INSERT),
        };
        send(&[
            key(modifier, false),
            key(letter, false),
            key(letter, true),
            key(modifier, true),
        ])?;
        Ok(true)
    }

    pub(super) fn send_copy() -> anyhow::Result<bool> {
        release_modifiers()?;
        send(&[
            key(VK_CONTROL, false),
            key(VK_C, false),
            key(VK_C, true),
            key(VK_CONTROL, true),
        ])?;
        Ok(true)
    }

    pub(super) fn type_text(text: &str) -> anyhow::Result<bool> {
        release_modifiers()?;
        let initial_fg = unsafe { GetForegroundWindow() };
        let mut first = true;
        for c in text.chars() {
            if c == '\r' {
                continue;
            }
            if !initial_fg.0.is_null() && unsafe { GetForegroundWindow() } != initial_fg {
                anyhow::bail!("The focused window changed while typing.");
            }
            if !first {
                std::thread::sleep(TYPE_PACE);
                if !initial_fg.0.is_null() && unsafe { GetForegroundWindow() } != initial_fg {
                    anyhow::bail!("The focused window changed while typing.");
                }
            }
            first = false;
            match c {
                '\n' => send(&[key(VK_RETURN, false), key(VK_RETURN, true)])?,
                '\t' => send(&[key(VK_TAB, false), key(VK_TAB, true)])?,
                c => {
                    let mut buffer = [0u16; 2];
                    let units = c.encode_utf16(&mut buffer);
                    let mut events = Vec::with_capacity(units.len() * 2);
                    for &unit in units.iter() {
                        events.push(unicode(unit, false));
                        events.push(unicode(unit, true));
                    }
                    send(&events)?;
                }
            }
        }
        Ok(true)
    }

    pub(super) fn limitation() -> Option<String> {
        None
    }
}

#[cfg(target_os = "linux")]
mod keys {
    use std::process::Command;
    use std::time::{Duration, Instant};

    use anyhow::Context as _;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, KeyButMask};
    use x11rb::protocol::xtest::ConnectionExt as _;
    use x11rb::wrapper::ConnectionExt as _;

    use super::{MODIFIER_WAIT, PasteCombo};
    use crate::process::{find_program, output_with_timeout};

    const XK_SHIFT_L: u32 = 0xffe1;
    const XK_CONTROL_L: u32 = 0xffe3;
    const XK_INSERT: u32 = 0xff63;
    const XK_V: u32 = 0x0076;
    const XK_C: u32 = 0x0063;
    const COPY_MODIFIER_WAIT: Duration = Duration::from_millis(400);

    pub(super) fn send_paste(
        combo: PasteCombo,
        authorized: &dyn Fn() -> bool,
    ) -> anyhow::Result<bool> {
        if crate::session::is_wayland() {
            return Ok(wayland_paste(combo, authorized));
        }
        let (modifier, key) = match combo {
            PasteCombo::CtrlV => (XK_CONTROL_L, XK_V),
            PasteCombo::ShiftInsert => (XK_SHIFT_L, XK_INSERT),
        };
        x11_combo(modifier, key, authorized)
    }

    pub(super) fn send_copy() -> anyhow::Result<bool> {
        if crate::session::is_wayland() {
            std::thread::sleep(COPY_MODIFIER_WAIT);
            return Ok(wayland_copy());
        }
        let (conn, screen) = x11rb::connect(None).context("no X11 display")?;
        let root = conn
            .setup()
            .roots
            .get(screen)
            .context("no X11 screen")?
            .root;
        let deadline = Instant::now() + COPY_MODIFIER_WAIT;
        loop {
            let pointer = conn.query_pointer(root)?.reply()?;
            let held =
                KeyButMask::SHIFT | KeyButMask::CONTROL | KeyButMask::MOD1 | KeyButMask::MOD4;
            if (pointer.mask & held).bits() == 0 {
                break;
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        x11_combo(XK_CONTROL_L, XK_C, &|| true)
    }

    pub(super) fn type_text(text: &str) -> anyhow::Result<bool> {
        if crate::session::is_wayland() {
            return Ok(wayland_type(text));
        }
        wait_for_x11_modifiers();
        use enigo::{Keyboard as _, Settings};
        let mut enigo = enigo::Enigo::new(&Settings::default()).context("no X11 keyboard")?;
        enigo.text(text).context("typing failed")?;
        Ok(true)
    }

    fn x11_combo(modifier: u32, key: u32, authorized: &dyn Fn() -> bool) -> anyhow::Result<bool> {
        let (conn, screen) = x11rb::connect(None).context("no X11 display")?;
        let root = conn
            .setup()
            .roots
            .get(screen)
            .context("no X11 screen")?
            .root;
        wait_for_modifiers(&conn, root);
        let modifier =
            keycode(&conn, modifier)?.context("no Control/Shift key on this keyboard")?;
        let key = keycode(&conn, key)?.context("the paste key is not on this keyboard")?;
        if !authorized() {
            return Ok(false);
        }
        const PRESS: u8 = x11rb::protocol::xproto::KEY_PRESS_EVENT;
        const RELEASE: u8 = x11rb::protocol::xproto::KEY_RELEASE_EVENT;
        for (kind, code) in [
            (PRESS, modifier),
            (PRESS, key),
            (RELEASE, key),
            (RELEASE, modifier),
        ] {
            conn.xtest_fake_input(kind, code, x11rb::CURRENT_TIME, root, 0, 0, 0)?;
        }
        conn.sync()?;
        Ok(true)
    }

    fn keycode(conn: &impl Connection, keysym: u32) -> anyhow::Result<Option<u8>> {
        let setup = conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let mapping = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
        let per = usize::from(mapping.keysyms_per_keycode).max(1);
        Ok(mapping
            .keysyms
            .chunks(per)
            .position(|syms| syms.contains(&keysym))
            .and_then(|index| u8::try_from(usize::from(min) + index).ok()))
    }

    fn wait_for_modifiers(conn: &impl Connection, root: u32) {
        let held = KeyButMask::SHIFT | KeyButMask::CONTROL | KeyButMask::MOD1 | KeyButMask::MOD4;
        let deadline = Instant::now() + MODIFIER_WAIT;
        while Instant::now() < deadline {
            let Ok(Ok(pointer)) = conn.query_pointer(root).map(|cookie| cookie.reply()) else {
                return;
            };
            if (pointer.mask & held).bits() == 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn wait_for_x11_modifiers() {
        if let Ok((conn, screen)) = x11rb::connect(None)
            && let Some(root) = conn.setup().roots.get(screen).map(|s| s.root)
        {
            wait_for_modifiers(&conn, root);
        }
    }

    fn run(program: &std::path::Path, args: &[&str], timeout: Duration) -> bool {
        let mut command = Command::new(program);
        command.args(args);
        match output_with_timeout(command, timeout) {
            Ok(output) if output.status.success() => true,
            Ok(output) => {
                log::debug!(
                    "{} failed: {}",
                    program.display(),
                    String::from_utf8_lossy(&output.stderr).trim()
                );
                false
            }
            Err(err) => {
                log::debug!("{} failed: {err}", program.display());
                false
            }
        }
    }

    const WTYPE_SETTLE_MS: &str = "50";

    fn wayland_paste(combo: PasteCombo, authorized: &dyn Fn() -> bool) -> bool {
        let timeout = Duration::from_secs(3);
        if let Some(wtype) = find_program("wtype") {
            let args: &[&str] = match combo {
                PasteCombo::CtrlV => &["-s", WTYPE_SETTLE_MS, "-M", "ctrl", "v", "-m", "ctrl"],
                PasteCombo::ShiftInsert => &[
                    "-s",
                    WTYPE_SETTLE_MS,
                    "-M",
                    "shift",
                    "-k",
                    "Insert",
                    "-m",
                    "shift",
                ],
            };
            if authorized() && run(&wtype, args, timeout) {
                return true;
            }
        }
        if let Some(ydotool) = find_program("ydotool") {
            let (codes, names): (&[&str], &[&str]) = match combo {
                PasteCombo::CtrlV => (&["key", "29:1", "47:1", "47:0", "29:0"], &["key", "ctrl+v"]),
                PasteCombo::ShiftInsert => (
                    &["key", "42:1", "110:1", "110:0", "42:0"],
                    &["key", "shift+Insert"],
                ),
            };
            if (authorized() && run(&ydotool, codes, timeout))
                || (authorized() && run(&ydotool, names, timeout))
            {
                return true;
            }
        }
        false
    }

    fn wayland_copy() -> bool {
        let timeout = Duration::from_secs(3);
        if let Some(wtype) = find_program("wtype")
            && run(
                &wtype,
                &["-s", WTYPE_SETTLE_MS, "-M", "ctrl", "c", "-m", "ctrl"],
                timeout,
            )
        {
            return true;
        }
        if let Some(ydotool) = find_program("ydotool") {
            return run(&ydotool, &["key", "29:1", "46:1", "46:0", "29:0"], timeout)
                || run(&ydotool, &["key", "ctrl+c"], timeout);
        }
        false
    }

    fn wayland_type(text: &str) -> bool {
        let timeout =
            Duration::from_secs(5) + Duration::from_millis(20) * text.chars().count() as u32;
        if let Some(wtype) = find_program("wtype")
            && run(&wtype, &["-s", WTYPE_SETTLE_MS, "--", text], timeout)
        {
            return true;
        }
        if let Some(ydotool) = find_program("ydotool")
            && (run(&ydotool, &["type", "--", text], timeout)
                || (!text.starts_with('-') && run(&ydotool, &["type", text], timeout)))
        {
            return true;
        }
        false
    }

    pub(super) fn limitation() -> Option<String> {
        if !crate::session::is_wayland() {
            return None;
        }
        if find_program("wtype").is_some() || find_program("ydotool").is_some() {
            return None;
        }
        Some("On Wayland, LokalBot needs “wtype” (Sway, Hyprland) or “ydotool” to type into other apps. Until one is installed, dictated text is copied to the clipboard.".into())
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod keys {
    use super::PasteCombo;

    pub(super) fn send_paste(_: PasteCombo, _: &dyn Fn() -> bool) -> anyhow::Result<bool> {
        Ok(false)
    }

    pub(super) fn send_copy() -> anyhow::Result<bool> {
        Ok(false)
    }

    pub(super) fn type_text(_: &str) -> anyhow::Result<bool> {
        Ok(false)
    }

    pub(super) fn limitation() -> Option<String> {
        Some("Typing into other apps is not available on this system.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_paste_with_shift_insert() {
        assert_eq!(
            paste_combo(Some("gnome-terminal-server")),
            PasteCombo::ShiftInsert
        );
        assert_eq!(
            paste_combo(Some("WindowsTerminal.exe")),
            PasteCombo::ShiftInsert
        );
        assert_eq!(
            paste_combo(Some("org.wezfurlong.wezterm")),
            PasteCombo::ShiftInsert
        );
        assert_eq!(paste_combo(Some("firefox")), PasteCombo::CtrlV);
        assert_eq!(paste_combo(None), PasteCombo::CtrlV);
    }

    #[test]
    fn terminals_never_get_the_copy_keystroke() {
        assert!(!send_copy("Terminal", "gnome-terminal-server").unwrap());
        assert!(!send_copy("Windows Terminal", "windowsterminal.exe").unwrap());
        assert!(!send_copy("kitty", "kitty").unwrap());
    }

    #[test]
    fn a_failed_check_pastes_nothing() {
        assert_eq!(
            paste_checked("text", || false).unwrap(),
            PasteOutcome::Skipped
        );
    }

    #[test]
    fn revoking_after_the_snapshot_skips_publication() {
        let result = paste_prepared("private", PasteCombo::CtrlV, Saved::Nothing, &|| false);
        assert_eq!(result.unwrap(), PasteOutcome::Skipped);
    }

    #[test]
    fn empty_text_is_a_no_op() {
        assert_eq!(
            insert_text("", InsertMethod::Paste).unwrap(),
            InsertOutcome::Inserted
        );
    }
}
