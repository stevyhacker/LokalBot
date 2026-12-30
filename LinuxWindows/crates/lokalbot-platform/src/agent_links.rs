use std::path::Path;
#[cfg(target_os = "linux")]
use std::process::{Child, Command, Stdio};
#[cfg(target_os = "linux")]
use std::time::{Duration, Instant};

use anyhow::{Context as _, bail};

pub fn handles_scheme(scheme: &str) -> bool {
    platform::handles_scheme(scheme)
}

const ALLOWED_AGENT_SCHEMES: &[&str] = &["claude", "claude-cli", "codex"];

fn validate_agent_link(url: &str) -> anyhow::Result<()> {
    let parsed = url::Url::parse(url).context("not a link")?;
    if !ALLOWED_AGENT_SCHEMES.contains(&parsed.scheme()) {
        bail!("LokalBot only opens agent links");
    }
    Ok(())
}

fn validate_terminal_program(program: &Path) -> anyhow::Result<()> {
    let path = program.to_string_lossy();
    if path.is_empty() || path.contains(['"', '\r', '\n', '\0']) {
        bail!("the program's path cannot be launched safely");
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(any(windows, test))]
fn powershell_encoded_launch(program: &Path) -> String {
    let path_b64 = encode_base64(program.to_string_lossy().as_bytes());
    let script = format!(
        "& ([System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String('{path_b64}')))"
    );
    let utf16: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    encode_base64(&utf16)
}

pub fn open_agent_link(url: &str) -> anyhow::Result<()> {
    validate_agent_link(url)?;
    platform::open_link(url)
}

pub fn open_in_terminal(program: &Path, folder: &Path) -> anyhow::Result<()> {
    validate_terminal_program(program)?;
    platform::open_in_terminal(program, folder)
}

#[cfg(target_os = "linux")]
fn launched(mut child: Child, patience: Duration) -> anyhow::Result<()> {
    let start = Instant::now();
    while start.elapsed() < patience {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => bail!("it exited with {status}"),
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(err) => return Err(err.into()),
        }
    }
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(target_os = "linux")]
const LINUX_TERMINALS: &[(&str, &[&str])] = &[
    ("xdg-terminal-exec", &[]),
    ("x-terminal-emulator", &["-e"]),
    ("gnome-terminal", &["--"]),
    ("kgx", &["--"]),
    ("konsole", &["-e"]),
    ("xfce4-terminal", &["-x"]),
    ("mate-terminal", &["-x"]),
    ("lxterminal", &["-e"]),
    ("tilix", &["-e"]),
    ("alacritty", &["-e"]),
    ("kitty", &[]),
    ("foot", &[]),
    ("ghostty", &["-e"]),
    ("wezterm", &["start", "--"]),
    ("xterm", &["-e"]),
];

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use crate::process::{find_program, output_with_timeout};

    pub(super) fn handles_scheme(scheme: &str) -> bool {
        let mime = format!("x-scheme-handler/{scheme}");
        if let Some(xdg) = find_program("xdg-mime") {
            let mut command = Command::new(xdg);
            command.args(["query", "default", &mime]);
            if let Ok(output) = output_with_timeout(command, Duration::from_secs(3)) {
                return handler_named(&String::from_utf8_lossy(&output.stdout));
            }
        }
        if let Some(gio) = find_program("gio") {
            let mut command = Command::new(gio);
            command.args(["mime", &mime]);
            if let Ok(output) = output_with_timeout(command, Duration::from_secs(3)) {
                return output.status.success()
                    && String::from_utf8_lossy(&output.stdout).contains(".desktop");
            }
        }
        false
    }

    pub(super) fn handler_named(output: &str) -> bool {
        output.trim().ends_with(".desktop")
    }

    pub(super) fn open_link(url: &str) -> anyhow::Result<()> {
        let opener = find_program("xdg-open")
            .or_else(|| find_program("gio"))
            .context("neither xdg-open nor gio is installed")?;
        let mut command = Command::new(&opener);
        if opener.ends_with("gio") {
            command.arg("open");
        }
        let child = command
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("could not start the opener")?;
        super::launched(child, Duration::from_secs(2))
    }

    pub(super) fn open_in_terminal(program: &Path, folder: &Path) -> anyhow::Result<()> {
        let mut last_failure = None;
        let chosen = std::env::var("TERMINAL").ok();
        let chosen = chosen
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty() && !t.contains(char::is_whitespace));
        let candidates = chosen
            .map(|t| (t, &["-e"][..]))
            .into_iter()
            .chain(LINUX_TERMINALS.iter().copied());
        for (terminal, flags) in candidates {
            let Some(path) = find_program(terminal) else {
                continue;
            };
            let started = Command::new(path)
                .args(flags)
                .arg(program)
                .current_dir(folder)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            match started
                .map_err(anyhow::Error::from)
                .and_then(|child| super::launched(child, Duration::from_millis(800)))
            {
                Ok(()) => return Ok(()),
                Err(err) => {
                    log::warn!("terminal {terminal} did not start: {err:#}");
                    last_failure = Some(terminal);
                }
            }
        }
        match last_failure {
            Some(terminal) => bail!("{terminal} did not start"),
            None => bail!("no terminal app was found"),
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::os::windows::process::CommandExt as _;
    use std::process::{Command, Stdio};

    use windows::Win32::System::Registry::{
        HKEY, HKEY_CLASSES_ROOT, KEY_READ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };
    use windows::core::{HSTRING, w};

    use super::*;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

    pub(super) fn handles_scheme(scheme: &str) -> bool {
        let mut key = HKEY::default();
        let opened = unsafe {
            RegOpenKeyExW(
                HKEY_CLASSES_ROOT,
                &HSTRING::from(scheme),
                None,
                KEY_READ,
                &mut key,
            )
        };
        if opened.is_err() {
            return false;
        }
        let found = unsafe { RegQueryValueExW(key, w!("URL Protocol"), None, None, None, None) };
        let _ = unsafe { RegCloseKey(key) };
        found.is_ok()
    }

    pub(super) fn open_link(url: &str) -> anyhow::Result<()> {
        open::that_detached(url).context("could not open the link")
    }

    pub(super) fn open_in_terminal(program: &Path, folder: &Path) -> anyhow::Result<()> {
        let encoded = powershell_encoded_launch(program);
        let terminal = Command::new("wt.exe")
            .args([
                "new-tab",
                "-d",
                ".",
                "--",
                "powershell.exe",
                "-NoProfile",
                "-NoExit",
                "-EncodedCommand",
                &encoded,
            ])
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
        if terminal.is_ok() {
            return Ok(());
        }
        Command::new("powershell.exe")
            .args(["-NoProfile", "-NoExit", "-EncodedCommand", &encoded])
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
            .context("could not start a console window")?;
        Ok(())
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod platform {
    use super::*;

    pub(super) fn handles_scheme(_: &str) -> bool {
        false
    }

    pub(super) fn open_link(url: &str) -> anyhow::Result<()> {
        open::that_detached(url).context("could not open the link")
    }

    pub(super) fn open_in_terminal(_: &Path, _: &Path) -> anyhow::Result<()> {
        bail!("not supported on this platform")
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn a_handler_is_a_desktop_file() {
        assert!(platform::handler_named("claude-code-url-handler.desktop\n"));
        assert!(!platform::handler_named("\n"));
        assert!(!platform::handler_named("No default"));
    }

    #[test]
    fn dangerous_schemes_are_refused() {
        assert!(open_agent_link("file:///etc/passwd").is_err());
        assert!(open_agent_link("javascript:alert(1)").is_err());
        assert!(open_agent_link("not a link").is_err());
    }

    #[test]
    fn a_launcher_that_fails_is_reported() {
        let failing = Command::new("sh").args(["-c", "exit 3"]).spawn().unwrap();
        assert!(launched(failing, Duration::from_secs(5)).is_err());
        let working = Command::new("sh").args(["-c", "exit 0"]).spawn().unwrap();
        assert!(launched(working, Duration::from_secs(5)).is_ok());
        let slow = Command::new("sh").args(["-c", "sleep 2"]).spawn().unwrap();
        assert!(launched(slow, Duration::from_millis(100)).is_ok());
    }

    #[test]
    fn terminals_take_the_program_after_their_flags() {
        for (name, flags) in LINUX_TERMINALS {
            assert!(!name.is_empty());
            assert!(flags.iter().all(|f| f.starts_with('-') || *f == "start"));
        }
    }
}

#[cfg(test)]
mod link_validation_tests {
    use super::*;

    #[test]
    fn only_known_agent_schemes_are_permitted() {
        assert!(validate_agent_link("claude://code/new?q=hi").is_ok());
        assert!(validate_agent_link("claude-cli://open?q=hi").is_ok());
        assert!(validate_agent_link("codex://new?prompt=hi").is_ok());
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,hi",
            "vbscript:msgbox(1)",
            "ms-msdt:/id",
            "search-ms:query=secret",
            "https://example.com",
            "not a link",
        ] {
            assert!(validate_agent_link(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn terminal_program_rejects_quotes_and_control_characters() {
        assert!(validate_terminal_program(Path::new("C:\\Users\\O'Connor\\claude.cmd")).is_ok());
        assert!(validate_terminal_program(Path::new("C:\\a&b\\claude.exe")).is_ok());
        assert!(validate_terminal_program(Path::new("")).is_err());
        assert!(validate_terminal_program(Path::new("C:\\bad\"path\\claude.exe")).is_err());
        assert!(validate_terminal_program(Path::new("C:\\bad\npath\\claude.exe")).is_err());
        assert!(validate_terminal_program(Path::new("C:\\bad\rpath\\claude.exe")).is_err());
    }

    #[test]
    fn powershell_encoded_launch_is_pure_base64_and_round_trips_metacharacters() {
        let path = Path::new("C:\\Users\\O'Connor;a&b$x%TEMP%\\claude.cmd");
        let encoded = powershell_encoded_launch(path);
        assert!(!encoded.is_empty());
        assert!(
            encoded
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        );
        let expected_path_b64 = encode_base64(path.to_string_lossy().as_bytes());
        let expected_script = format!(
            "& ([System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String('{expected_path_b64}')))"
        );
        let expected_utf16: Vec<u8> = expected_script
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert_eq!(encoded, encode_base64(&expected_utf16));
    }
}
