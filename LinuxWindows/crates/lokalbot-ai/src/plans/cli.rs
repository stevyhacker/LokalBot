use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use parking_lot::Mutex;

use super::PlanError;
use crate::json as model_json;

pub(crate) fn executable_names(base: &str) -> Vec<String> {
    if cfg!(windows) {
        vec![format!("{base}.exe"), format!("{base}.cmd")]
    } else {
        vec![base.to_string()]
    }
}

pub(crate) fn home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

pub(crate) const PROVIDER_SECRET_ENV_KEYS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "OPENAI_API_KEY",
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_CLOUD_API_KEY",
    "OPENROUTER_API_KEY",
    "DEEPSEEK_API_KEY",
    "GROQ_API_KEY",
    "XAI_API_KEY",
    "VERCEL_AI_GATEWAY_API_KEY",
];

pub(crate) fn strip_provider_secrets(command: &mut Command) {
    for key in PROVIDER_SECRET_ENV_KEYS {
        command.env_remove(key);
    }
}

pub(crate) fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
        let uid = unsafe { libc::geteuid() };
        let safe_entry = |entry: &Path| {
            entry.metadata().is_ok_and(|meta| {
                let owner_ok = meta.uid() == 0 || meta.uid() == uid;
                let not_world_writable = meta.permissions().mode() & 0o002 == 0;
                owner_ok && not_world_writable
            })
        };
        let Some(meta) = path.metadata().ok() else {
            return false;
        };
        if !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
        let Some(parent) = path.parent() else {
            return false;
        };
        let Ok(resolved) = path.canonicalize() else {
            return false;
        };
        let Some(resolved_parent) = resolved.parent() else {
            return false;
        };
        safe_entry(parent) && safe_entry(&resolved) && safe_entry(resolved_parent)
    }
    #[cfg(not(unix))]
    path.is_file()
}

pub(crate) fn locate_in(
    base: &str,
    path: Option<&OsStr>,
    extra_dirs: Vec<PathBuf>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let names = executable_names(base);
    let on_path = path
        .map(|p| std::env::split_paths(p).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| names.iter().cloned().map(move |name| dir.join(name)));
    let known = extra_dirs
        .into_iter()
        .flat_map(|dir| names.iter().cloned().map(move |name| dir.join(name)));
    on_path.chain(known).find(|candidate| is_file(candidate))
}

#[cfg(unix)]
pub(crate) fn locate_with_login_shell(command_name: &str) -> Option<PathBuf> {
    let shell = std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|s| s.is_absolute() && is_executable(s))
        .unwrap_or_else(|| PathBuf::from("/bin/sh"));
    let mut command = Command::new(shell);
    strip_provider_secrets(&mut command);
    command.args(["-lc", &format!("command -v {command_name}")]);
    let output = crate::process::run_capture(command, Duration::from_secs(5)).ok()?;
    let path = PathBuf::from(output.stdout.lines().last()?.trim());
    (path.is_absolute() && is_executable(&path)).then_some(path)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: PathBuf,
    pub prefix: Vec<OsString>,
    pub folder: PathBuf,
}

impl Launch {
    pub fn for_executable(executable: &Path) -> Self {
        let folder = executable
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let is_shim = executable
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"));
        if is_shim && let Some(launch) = Self::from_shim(executable, &folder) {
            return launch;
        }
        Self {
            program: executable.to_path_buf(),
            prefix: Vec::new(),
            folder,
        }
    }

    fn from_shim(shim: &Path, folder: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(shim).ok()?;
        let target = text
            .split('"')
            .filter_map(|part| {
                part.strip_prefix("%dp0%\\")
                    .or_else(|| part.strip_prefix("%~dp0\\"))
            })
            .map(|relative| folder.join(relative.replace('\\', "/")))
            .find(|path| {
                let is_node = path
                    .file_stem()
                    .is_some_and(|stem| stem.eq_ignore_ascii_case("node"));
                !is_node
                    && path.extension().is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("js")
                            || ext.eq_ignore_ascii_case("mjs")
                            || ext.eq_ignore_ascii_case("cjs")
                            || ext.eq_ignore_ascii_case("exe")
                    })
                    && path.is_file()
            })?;
        if target
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Some(Self {
                program: target,
                prefix: Vec::new(),
                folder: folder.to_path_buf(),
            });
        }
        let local_node = folder.join("node.exe");
        let node = if local_node.is_file() {
            local_node
        } else {
            PathBuf::from("node")
        };
        Some(Self {
            program: node,
            prefix: vec![target.into_os_string()],
            folder: folder.to_path_buf(),
        })
    }

    pub fn command(&self, arguments: &[String]) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.prefix).args(arguments);
        strip_provider_secrets(&mut command);
        let mut path = vec![self.folder.clone()];
        if let Some(existing) = std::env::var_os("PATH") {
            path.extend(std::env::split_paths(&existing));
        }
        if cfg!(unix) {
            path.extend(
                ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from),
            );
        }
        let mut seen = std::collections::HashSet::new();
        path.retain(|dir| !dir.as_os_str().is_empty() && seen.insert(dir.clone()));
        if let Ok(joined) = std::env::join_paths(path) {
            command.env("PATH", joined);
        }
        command
    }
}

#[derive(Debug, Default)]
pub struct Output {
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr_tail: String,
    pub cancelled: bool,
}

pub(crate) fn write_private(root: &Path, relative: &str, contents: &str) -> std::io::Result<()> {
    let path = root.join(relative);
    if let Some(parent) = path.parent()
        && parent != root
    {
        std::fs::create_dir_all(parent)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
        }
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(&path)?.write_all(contents.as_bytes())
}

pub(crate) struct ChildSpec {
    pub program_name: &'static str,
    pub timeout: Duration,
    pub not_installed: fn() -> PlanError,
    pub failed: fn(String) -> PlanError,
}

pub(crate) fn run_child(
    #[cfg_attr(not(unix), allow(unused_mut))] mut command: Command,
    input: &str,
    cancel: Option<&AtomicBool>,
    spec: ChildSpec,
    on_line: &mut dyn FnMut(&str),
) -> Result<Output> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = crate::process::spawn_tied(command).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            anyhow::Error::from((spec.not_installed)())
        } else {
            (spec.failed)(format!("{} couldn't start: {err}", spec.program_name)).into()
        }
    })?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let input = input.to_string();
    std::thread::spawn(move || {
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(input.as_bytes());
        }
    });
    let tail = Arc::new(Mutex::new(Vec::<u8>::new()));
    let tail_writer = tail.clone();
    let (stderr_done_tx, stderr_done_rx) = std::sync::mpsc::sync_channel::<()>(1);
    std::thread::spawn(move || {
        if let Some(mut stderr) = stderr {
            let mut chunk = [0u8; 4096];
            while let Ok(read) = stderr.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                let mut tail = tail_writer.lock();
                tail.extend_from_slice(&chunk[..read]);
                let excess = tail.len().saturating_sub(16_384);
                tail.drain(..excess);
            }
        }
        let _ = stderr_done_tx.send(());
    });
    let (lines, received) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let Some(stdout) = stdout else { return };
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            if lines.send(std::mem::take(&mut line)).is_err() {
                return;
            }
        }
    });
    let deadline = Instant::now() + spec.timeout;
    let mut out = String::new();
    let mut stopped: Option<&'static str> = None;
    loop {
        match received.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => {
                out.push_str(&line);
                on_line(line.trim_end_matches(['\n', '\r']));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            stopped = Some("cancelled");
        } else if Instant::now() >= deadline {
            stopped = Some("timed out");
        }
        if stopped.is_some() {
            stop(&mut child);
            break;
        }
    }
    let mut status = None;
    if stopped.is_none() {
        loop {
            match child.try_wait() {
                Ok(Some(exit)) => {
                    status = exit.code();
                    break;
                }
                Ok(None) => {}
                Err(_) => break,
            }
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                stopped = Some("cancelled");
            } else if Instant::now() >= deadline {
                stopped = Some("timed out");
            }
            if stopped.is_some() {
                stop(&mut child);
                break;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            std::thread::sleep(remaining.min(Duration::from_millis(20)));
        }
    }
    if stopped.is_some() {
        status = child.wait().ok().and_then(|s| s.code());
    } else {
        let wait = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(500));
        let _ = stderr_done_rx.recv_timeout(wait);
    }
    match stopped {
        Some("timed out") => {
            let seconds = spec.timeout.as_secs();
            let limit = if seconds < 60 {
                format!("{seconds} seconds")
            } else if seconds < 120 {
                "1 minute".to_string()
            } else {
                format!("{} minutes", seconds / 60)
            };
            Err((spec.failed)(format!(
                "{} didn't finish within {limit}.",
                spec.program_name
            ))
            .into())
        }
        _ => Ok(Output {
            status,
            stdout: out,
            stderr_tail: String::from_utf8_lossy(&tail.lock()).into_owned(),
            cancelled: stopped.is_some(),
        }),
    }
}

fn stop(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let group = child.id() as libc::pid_t;
        unsafe { libc::kill(-group, libc::SIGTERM) };
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        unsafe { libc::kill(-group, libc::SIGKILL) };
    }
    crate::process::stop_child(child, Duration::ZERO);
}

pub(crate) fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub(crate) fn extract_json_text(text: &str) -> Option<String> {
    let cleaned = model_json::strip_reasoning(text);
    let trimmed = cleaned.trim();
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed)
        && (value.is_object() || value.is_array())
    {
        return Some(model_json::sort_keys(value).to_string());
    }
    if let Some(object) = model_json::extract_json_object(trimmed)
        && let Ok(value) = serde_json::from_str::<serde_json::Value>(object)
        && value.is_object()
    {
        return Some(model_json::sort_keys(value).to_string());
    }
    None
}

pub(crate) fn matched_http_status(lowered: &str, codes: &[u16]) -> Option<u16> {
    codes
        .iter()
        .copied()
        .find(|code| contains_http_status(lowered, *code))
}

pub(crate) fn contains_http_status(lowered: &str, code: u16) -> bool {
    const REASONS: [&str; 13] = [
        "unauthorized",
        "unauthenticated",
        "too many requests",
        "rate limit",
        "internal server error",
        "internal error",
        "bad gateway",
        "service unavailable",
        "service temporarily unavailable",
        "temporarily unavailable",
        "gateway timeout",
        "overloaded",
        "server error",
    ];
    let needle = code.to_string();
    if lowered.trim() == needle {
        return true;
    }
    let bytes = lowered.as_bytes();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut offset = 0;
    while let Some(pos) = lowered[offset..].find(&needle) {
        let start = offset + pos;
        let end = start + needle.len();
        offset = end;
        let before = start.checked_sub(1).map(|i| bytes[i]);
        let after = bytes.get(end).copied();
        if before.is_some_and(is_word) || after.is_some_and(is_word) {
            continue;
        }
        if (before == Some(b'(') && after == Some(b')'))
            || (before == Some(b'[') && after == Some(b']'))
        {
            return true;
        }
        let rest = &lowered[end..];
        let line_prefix = lowered[..start].rsplit('\n').next().unwrap_or("");
        if line_prefix.trim().is_empty()
            && (rest.is_empty()
                || rest.starts_with(':')
                || rest.starts_with(" - ")
                || rest.starts_with(" — "))
        {
            return true;
        }
        if rest.starts_with([' ', '\t']) {
            let after_ws = rest.trim_start_matches([' ', '\t', ':', '-']);
            if REASONS.iter().any(|reason| after_ws.starts_with(reason)) {
                return true;
            }
        }
        let prefix = lowered[..start].trim_end_matches([' ', '\t', ':', '=', '(', '[']);
        let token_start = prefix
            .char_indices()
            .rev()
            .find(|(_, c)| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '/' | '.')))
            .map_or(0, |(i, c)| i + c.len_utf8());
        let keyword = &prefix[token_start..];
        let prior = prefix[..token_start].trim_end();
        let preceded_by_exit = prior
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            == Some("exit");
        if !preceded_by_exit
            && (matches!(
                keyword,
                "http"
                    | "status"
                    | "status_code"
                    | "statuscode"
                    | "code"
                    | "error"
                    | "err"
                    | "returned"
                    | "got"
            ) || keyword.starts_with("http/"))
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_status_matcher_recognizes_status_codes_and_ignores_unrelated_numbers() {
        for message in [
            "http 500",
            "http/1.1 502 bad gateway",
            "api error: 529 overloaded",
            "503 service temporarily unavailable",
            "status_code=504",
            "rpc error: code = 503",
            "server returned 500",
            "500: upstream failure",
            "quota exhausted for gemini-4-neon (429)",
            "request failed [503]",
            "401 unauthorized",
            "http status code: 401",
            "500",
            "错误：http 503",
        ] {
            let matched = matched_http_status(message, &[401, 429, 500, 502, 503, 504, 529]);
            assert!(matched.is_some(), "expected match for: {message}");
        }

        for message in [
            "cannot exceed 500 values",
            "error: schema enum cannot exceed 500 values",
            "request_id=40123",
            "token 40123 expired",
            "port 5000 refused",
            "batch of 429 records",
            "line 500: syntax error",
            "exit code 500",
            "exit status 500",
            "enum has 502 items, maximum is 500",
            "错误：503",
        ] {
            let matched = matched_http_status(message, &[401, 429, 500, 502, 503, 504, 529]);
            assert_eq!(matched, None, "unexpected match for: {message}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn run_child_enforces_timeout_after_stdout_closes_early() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("hang-after-stdout");
        std::fs::write(&script, "#!/bin/sh\nexec >/dev/null\nexec >&-\nsleep 30\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let command = Launch::for_executable(&script).command(&[]);
        let started = Instant::now();
        let err = run_child(
            command,
            "",
            None,
            ChildSpec {
                program_name: "Test CLI",
                timeout: Duration::from_millis(300),
                not_installed: || PlanError::AntigravityNotInstalled,
                failed: PlanError::AntigravityFailed,
            },
            &mut |_| {},
        )
        .unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "elapsed={:?}",
            started.elapsed()
        );
        assert!(matches!(
            err.downcast_ref::<PlanError>(),
            Some(PlanError::AntigravityFailed(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn run_child_bounds_stderr_drain_when_grandchild_holds_stderr() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("leak-stderr");
        std::fs::write(&script, "#!/bin/sh\n(sleep 10 >/dev/null) &\necho 'done'\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let command = Launch::for_executable(&script).command(&[]);
        let started = Instant::now();
        let output = run_child(
            command,
            "",
            None,
            ChildSpec {
                program_name: "Test CLI",
                timeout: Duration::from_secs(10),
                not_installed: || PlanError::AntigravityNotInstalled,
                failed: PlanError::AntigravityFailed,
            },
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(output.status, Some(0));
        assert_eq!(output.stdout.trim(), "done");
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "elapsed={:?}",
            started.elapsed()
        );
    }
}
