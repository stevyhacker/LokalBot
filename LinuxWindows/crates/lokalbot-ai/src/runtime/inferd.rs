use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use lokalbot_core::LibraryPaths;
use lokalbot_infer_core::{LEGACY_ENV_VAR, RuntimeMode};
use lokalbot_infer_ipc::{DaemonMarker, next_unique_request_id, read_marker};
#[cfg(unix)]
use lokalbot_infer_proto::InferEventKind;
use lokalbot_infer_proto::{ABI_VERSION, InferEvent, InferRequest, InferStats, ResidencySnapshot};
use parking_lot::Mutex;

use crate::process;

pub const UNIFIED_ENV_VAR: &str = "LOKALBOT_INFER_UNIFIED";
pub const INFERD_BIN_ENV_VAR: &str = "LOKALBOT_INFERD_PATH";

fn is_truthy(value: Option<&str>) -> bool {
    matches!(
        value.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
}

pub fn is_legacy_forced_from_value(legacy: Option<&str>) -> bool {
    RuntimeMode::from_value(legacy).is_legacy()
}

pub fn is_legacy_forced() -> bool {
    let legacy = std::env::var(LEGACY_ENV_VAR).ok();
    is_legacy_forced_from_value(legacy.as_deref())
}

pub fn is_env_unified_forced_from_values(legacy: Option<&str>, unified: Option<&str>) -> bool {
    !is_legacy_forced_from_value(legacy) && is_truthy(unified)
}

pub fn is_env_unified_forced() -> bool {
    let legacy = std::env::var(LEGACY_ENV_VAR).ok();
    let unified = std::env::var(UNIFIED_ENV_VAR).ok();
    is_env_unified_forced_from_values(legacy.as_deref(), unified.as_deref())
}

pub fn unified_enabled_from_values_with_setting(
    legacy: Option<&str>,
    unified: Option<&str>,
    setting_enabled: bool,
) -> bool {
    if is_legacy_forced_from_value(legacy) {
        return false;
    }
    is_truthy(unified) || setting_enabled
}

pub fn unified_enabled_from_values(legacy: Option<&str>, unified: Option<&str>) -> bool {
    unified_enabled_from_values_with_setting(legacy, unified, true)
}

pub fn unified_enabled_with_setting(setting_enabled: bool) -> bool {
    let legacy = std::env::var(LEGACY_ENV_VAR).ok();
    let unified = std::env::var(UNIFIED_ENV_VAR).ok();
    unified_enabled_from_values_with_setting(legacy.as_deref(), unified.as_deref(), setting_enabled)
}

pub fn unified_enabled() -> bool {
    unified_enabled_with_setting(true)
}

pub fn default_marker_path(paths: &LibraryPaths) -> PathBuf {
    paths.root().join("lokalbot-inferd.pid.json")
}

pub fn default_socket_path(paths: &LibraryPaths) -> PathBuf {
    paths.root().join("lokalbot-inferd.sock")
}

fn inferd_exe_name() -> &'static str {
    if cfg!(windows) {
        "lokalbot-inferd.exe"
    } else {
        "lokalbot-inferd"
    }
}

pub fn find_inferd_binary(paths: &LibraryPaths) -> Option<PathBuf> {
    if let Some(raw) = std::env::var_os(INFERD_BIN_ENV_VAR) {
        let candidate = PathBuf::from(raw);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let name = inferd_exe_name();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(name);
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    let bundled = paths.runtimes_dir().join("lokalbot-inferd").join(name);
    bundled.is_file().then_some(bundled)
}

pub fn find_libllama_in_dir(dir: &Path) -> Option<PathBuf> {
    let candidates: &[&str] = if cfg!(target_os = "macos") {
        &["libllama.dylib"]
    } else if cfg!(windows) {
        &["llama.dll"]
    } else {
        &["libllama.so", "libllama.so.0"]
    };
    for name in candidates {
        let path = dir.join(name);
        if path.exists() {
            return Some(path);
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnifiedProcessLaunchPlan {
    pub binary: PathBuf,
    pub args: Vec<String>,
    pub lib_dir: PathBuf,
}

pub fn cli_role_name(role: super::Role) -> Option<&'static str> {
    match role {
        super::Role::Main => Some("think"),
        super::Role::Autocomplete => Some("autocomplete"),
        super::Role::Embedder => Some("embedder"),
        super::Role::MediaEmbedder | super::Role::QwenAsr => None,
    }
}

pub(super) fn detect_system_ram_mib() -> Option<u64> {
    #[cfg(target_os = "macos")]
    {
        let mut mem_bytes: u64 = 0;
        let mut size = std::mem::size_of::<u64>();
        let name = c"hw.memsize";
        let rc = unsafe {
            libc::sysctlbyname(
                name.as_ptr(),
                (&raw mut mem_bytes).cast(),
                &raw mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc == 0 && mem_bytes > 0 {
            return Some((mem_bytes / 1_048_576).max(1));
        }
        None
    }
    #[cfg(target_os = "linux")]
    {
        let contents = std::fs::read_to_string("/proc/meminfo").ok()?;
        for line in contents.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:")
                && let Some(kib_str) = rest.split_whitespace().next()
                && let Ok(kib) = kib_str.parse::<u64>()
                && kib > 0
            {
                return Some((kib / 1_024).max(1));
            }
        }
        None
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&raw mut status) } != 0 && status.ullTotalPhys > 0 {
            return Some((status.ullTotalPhys / 1_048_576).max(1));
        }
        None
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        None
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_role_launch_plan(
    role: super::Role,
    paths: &LibraryPaths,
    llama_server_binary: &Path,
    model_id: &str,
    model_path: &Path,
    port: u16,
    context_tokens: u32,
    token_file: &Path,
    inferd_binary: &Path,
    total_vram_mib: Option<u64>,
) -> Option<UnifiedProcessLaunchPlan> {
    build_role_launch_plan_with_draft(
        role,
        paths,
        llama_server_binary,
        model_id,
        model_path,
        None,
        port,
        context_tokens,
        token_file,
        inferd_binary,
        total_vram_mib,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_role_launch_plan_with_draft(
    role: super::Role,
    paths: &LibraryPaths,
    llama_server_binary: &Path,
    model_id: &str,
    model_path: &Path,
    draft_model_path: Option<&Path>,
    port: u16,
    context_tokens: u32,
    token_file: &Path,
    inferd_binary: &Path,
    total_vram_mib: Option<u64>,
) -> Option<UnifiedProcessLaunchPlan> {
    let role_arg = cli_role_name(role)?;
    if role == super::Role::Main
        && let Some(kind) = crate::catalog::draft_spec_kind(model_id, draft_model_path)
        && !kind.supports_unified_inferd()
    {
        return None;
    }
    let lib_dir = llama_server_binary.parent()?.to_path_buf();
    let libllama = find_libllama_in_dir(&lib_dir)?;
    let socket_path = paths.root().join(format!("lokalbot-inferd-{port}.sock"));
    let marker_path = paths
        .root()
        .join(format!("lokalbot-inferd-{port}.pid.json"));
    let mut args = vec![
        "--socket".into(),
        socket_path.to_string_lossy().into_owned(),
        "--marker".into(),
        marker_path.to_string_lossy().into_owned(),
        "--http-port".into(),
        port.to_string(),
        "--owner-pid".into(),
        std::process::id().to_string(),
        "--libllama".into(),
        libllama.to_string_lossy().into_owned(),
        "--llama-build".into(),
        super::LLAMA_BUILD.into(),
        "--model".into(),
        model_path.to_string_lossy().into_owned(),
        "--model-id".into(),
        model_id.to_string(),
        "--role".into(),
        role_arg.to_string(),
        "--context-tokens".into(),
        context_tokens.max(512).to_string(),
        "--token-file".into(),
        token_file.to_string_lossy().into_owned(),
    ];
    if role == super::Role::Main
        && let Some(draft_path) = draft_model_path
    {
        args.push("--draft-model".into());
        args.push(draft_path.to_string_lossy().into_owned());
    }
    if let Some(ram_mib) = detect_system_ram_mib() {
        args.push("--ram-mib".into());
        args.push(ram_mib.to_string());
    }
    if let Some(vram_mib) = total_vram_mib.filter(|&v| v > 0) {
        args.push("--vram-mib".into());
        args.push(vram_mib.to_string());
    }
    Some(UnifiedProcessLaunchPlan {
        binary: inferd_binary.to_path_buf(),
        args,
        lib_dir,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn build_main_launch_plan(
    paths: &LibraryPaths,
    llama_server_binary: &Path,
    model_id: &str,
    model_path: &Path,
    port: u16,
    context_tokens: u32,
    token_file: &Path,
    inferd_binary: &Path,
) -> Option<UnifiedProcessLaunchPlan> {
    build_role_launch_plan(
        super::Role::Main,
        paths,
        llama_server_binary,
        model_id,
        model_path,
        port,
        context_tokens,
        token_file,
        inferd_binary,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn role_server_launch_plan_with_setting(
    role: super::Role,
    paths: &LibraryPaths,
    llama_server_binary: &Path,
    model_id: &str,
    model_path: &Path,
    port: u16,
    context_tokens: u32,
    token_file: &Path,
    total_vram_mib: Option<u64>,
    setting_enabled: bool,
) -> Option<UnifiedProcessLaunchPlan> {
    if !unified_enabled_with_setting(setting_enabled) {
        return None;
    }
    let inferd_binary = find_inferd_binary(paths)?;
    build_role_launch_plan(
        role,
        paths,
        llama_server_binary,
        model_id,
        model_path,
        port,
        context_tokens,
        token_file,
        &inferd_binary,
        total_vram_mib,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn role_server_launch_plan(
    role: super::Role,
    paths: &LibraryPaths,
    llama_server_binary: &Path,
    model_id: &str,
    model_path: &Path,
    port: u16,
    context_tokens: u32,
    token_file: &Path,
    total_vram_mib: Option<u64>,
) -> Option<UnifiedProcessLaunchPlan> {
    role_server_launch_plan_with_setting(
        role,
        paths,
        llama_server_binary,
        model_id,
        model_path,
        port,
        context_tokens,
        token_file,
        total_vram_mib,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn main_server_launch_plan(
    paths: &LibraryPaths,
    llama_server_binary: &Path,
    model_id: &str,
    model_path: &Path,
    port: u16,
    context_tokens: u32,
    token_file: &Path,
) -> Option<UnifiedProcessLaunchPlan> {
    role_server_launch_plan(
        super::Role::Main,
        paths,
        llama_server_binary,
        model_id,
        model_path,
        port,
        context_tokens,
        token_file,
        None,
    )
}

#[derive(Clone, Debug)]
pub struct UnifiedDaemonLaunchSpec {
    pub inferd_bin: PathBuf,
    pub libllama_path: Option<PathBuf>,
    pub model_path: Option<PathBuf>,
    pub draft_model_path: Option<PathBuf>,
    pub model_id: String,
    pub context_tokens: u32,
    pub http_port: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnifiedEndpoint {
    pub marker: DaemonMarker,
}

impl UnifiedEndpoint {
    pub fn http_base_url(&self) -> Option<String> {
        self.marker
            .http_port
            .map(|port| format!("http://127.0.0.1:{port}/v1"))
    }

    pub fn bearer_token(&self) -> &str {
        &self.marker.authentication_token
    }

    pub fn connect_ipc(&self) -> Result<UnifiedRuntimeClient> {
        UnifiedRuntimeClient::connect_marker(self.marker.clone())
    }
}

pub fn live_endpoint(paths: &LibraryPaths) -> Option<UnifiedEndpoint> {
    let marker = read_marker(&default_marker_path(paths))?;
    if marker.abi_version != ABI_VERSION {
        return None;
    }
    if !process::pid_alive(marker.pid) {
        return None;
    }
    Some(UnifiedEndpoint { marker })
}

pub fn ensure_daemon_running(
    paths: &LibraryPaths,
    spec: &UnifiedDaemonLaunchSpec,
    timeout: Duration,
) -> Result<UnifiedEndpoint> {
    if let Some(existing) = live_endpoint(paths) {
        return Ok(existing);
    }
    let marker_path = default_marker_path(paths);
    let socket_path = default_socket_path(paths);
    let mut cmd = Command::new(&spec.inferd_bin);
    cmd.arg("--socket")
        .arg(&socket_path)
        .arg("--marker")
        .arg(&marker_path)
        .arg("--owner-pid")
        .arg(std::process::id().to_string())
        .arg("--model-id")
        .arg(&spec.model_id)
        .arg("--context-tokens")
        .arg(spec.context_tokens.max(512).to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(port) = spec.http_port {
        cmd.arg("--http-port").arg(port.to_string());
    }
    if let Some(lib) = &spec.libllama_path {
        cmd.arg("--libllama")
            .arg(lib)
            .arg("--llama-build")
            .arg(super::LLAMA_BUILD);
        if let Some(dir) = lib.parent() {
            let key = if cfg!(target_os = "macos") {
                "DYLD_LIBRARY_PATH"
            } else if cfg!(windows) {
                "PATH"
            } else {
                "LD_LIBRARY_PATH"
            };
            let existing = std::env::var_os(key);
            let joined = match existing {
                Some(prev) => {
                    let mut paths_list = vec![dir.to_path_buf()];
                    paths_list.extend(std::env::split_paths(&prev));
                    std::env::join_paths(paths_list).unwrap_or(prev)
                }
                None => dir.as_os_str().to_os_string(),
            };
            cmd.env(key, joined);
        }
    }
    if let Some(model) = &spec.model_path {
        cmd.arg("--model").arg(model);
    }
    if let Some(draft) = &spec.draft_model_path {
        cmd.arg("--draft-model").arg(draft);
    }

    let mut child = cmd.spawn()?;
    let child_pid = child.id();
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if let Some(marker) = read_marker(&marker_path)
            && marker.pid == child_pid
            && marker.abi_version == ABI_VERSION
        {
            return Ok(UnifiedEndpoint { marker });
        }
        if let Some(status) = child.try_wait()? {
            return Err(anyhow!(
                "lokalbot-inferd exited before publishing marker (status: {status})"
            ));
        }
        thread::sleep(Duration::from_millis(25));
    }
    let _ = child.kill();
    let _ = child.wait();
    Err(anyhow!(
        "timed out waiting for lokalbot-inferd marker at {}",
        marker_path.display()
    ))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnifiedCompletion {
    pub answer: String,
    pub thinking: String,
    pub stats: InferStats,
}

pub struct UnifiedRuntimeClient {
    marker: DaemonMarker,
    #[cfg(unix)]
    connection: Mutex<lokalbot_infer_ipc::IpcClient<std::os::unix::net::UnixStream>>,
    #[cfg(not(unix))]
    _lock: Mutex<()>,
}

impl UnifiedRuntimeClient {
    pub fn connect_marker(marker: DaemonMarker) -> Result<Self> {
        if marker.abi_version != ABI_VERSION {
            return Err(anyhow!(
                "lokalbot-inferd ABI mismatch: expected {}, got {}",
                ABI_VERSION,
                marker.abi_version
            ));
        }
        #[cfg(unix)]
        {
            let conn = lokalbot_infer_ipc::IpcClient::connect_unix(
                &marker.socket_path,
                &marker.authentication_token,
            )?;
            Ok(Self {
                marker,
                connection: Mutex::new(conn),
            })
        }
        #[cfg(not(unix))]
        {
            Ok(Self {
                marker,
                _lock: Mutex::new(()),
            })
        }
    }

    pub fn connect_from_marker(marker_path: &Path) -> Result<Self> {
        let marker = read_marker(marker_path).ok_or_else(|| {
            anyhow!(
                "lokalbot-inferd marker missing or unreadable: {}",
                marker_path.display()
            )
        })?;
        Self::connect_marker(marker)
    }

    pub fn connect_default(paths: &LibraryPaths) -> Result<Self> {
        Self::connect_from_marker(&default_marker_path(paths))
    }

    pub fn marker(&self) -> &DaemonMarker {
        &self.marker
    }

    pub fn backend_id(&self) -> &str {
        &self.marker.backend_id
    }

    pub fn next_request_id(&self) -> u64 {
        next_unique_request_id()
    }

    pub fn submit_stream<F>(
        &self,
        mut request: InferRequest,
        mut on_event: F,
    ) -> Result<UnifiedCompletion>
    where
        F: FnMut(&InferEvent) -> bool,
    {
        if request.request_id == 0 {
            request.request_id = self.next_request_id();
        }
        let req_id = request.request_id;
        #[cfg(unix)]
        {
            let _ = req_id;
            let mut conn = self.connection.lock();
            let mut out = UnifiedCompletion::default();
            let mut stream_err: Option<String> = None;
            conn.submit_stream(request, |event| {
                let keep_going = on_event(event);
                match event.kind {
                    InferEventKind::ThinkingDelta => {
                        if keep_going {
                            out.thinking.push_str(&event.text);
                        }
                    }
                    InferEventKind::AnswerDelta => {
                        if keep_going {
                            out.answer.push_str(&event.text);
                        }
                    }
                    InferEventKind::Stats | InferEventKind::Done => out.stats = event.stats,
                    InferEventKind::Error => {
                        stream_err = Some(
                            event
                                .error
                                .clone()
                                .unwrap_or_else(|| "lokalbot-inferd inference error".into()),
                        );
                    }
                }
                keep_going
            })?;
            if let Some(err) = stream_err {
                return Err(anyhow!("{err}"));
            }
            Ok(out)
        }
        #[cfg(not(unix))]
        {
            let _ = (&self._lock, req_id, request, &mut on_event);
            Err(anyhow!(
                "lokalbot-inferd binary IPC transport is not yet wired on this platform"
            ))
        }
    }

    pub fn complete(&self, request: InferRequest) -> Result<UnifiedCompletion> {
        self.submit_stream(request, |_| true)
    }

    pub fn abort(&self, request_id: u64) -> Result<()> {
        #[cfg(unix)]
        {
            let mut aux = lokalbot_infer_ipc::IpcClient::connect_unix(
                &self.marker.socket_path,
                &self.marker.authentication_token,
            )?;
            aux.abort(request_id)
        }
        #[cfg(not(unix))]
        {
            let _ = request_id;
            Ok(())
        }
    }

    pub fn residency(&self) -> Result<ResidencySnapshot> {
        #[cfg(unix)]
        {
            let mut aux = lokalbot_infer_ipc::IpcClient::connect_unix(
                &self.marker.socket_path,
                &self.marker.authentication_token,
            )?;
            aux.residency()
        }
        #[cfg(not(unix))]
        {
            Err(anyhow!(
                "lokalbot-inferd binary IPC transport is not yet wired on this platform"
            ))
        }
    }

    pub fn shutdown(&self) -> Result<()> {
        #[cfg(unix)]
        {
            self.connection.lock().shutdown()
        }
        #[cfg(not(unix))]
        {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_flag_always_overrides_unified_default() {
        assert!(unified_enabled_from_values(None, None));
        assert!(unified_enabled_from_values(None, Some("0")));
        assert!(unified_enabled_from_values(None, Some("false")));
        assert!(unified_enabled_from_values(None, Some("1")));
        assert!(unified_enabled_from_values(None, Some("true")));
        assert!(unified_enabled_from_values(Some("0"), Some("on")));
        assert!(!unified_enabled_from_values(Some("1"), Some("1")));
        assert!(!unified_enabled_from_values(Some("true"), Some("true")));
        assert!(!unified_enabled_from_values(Some("yes"), Some("on")));
        assert!(!unified_enabled_from_values_with_setting(None, None, false));
        assert!(unified_enabled_from_values_with_setting(None, None, true));
        assert!(unified_enabled_from_values_with_setting(
            None,
            Some("1"),
            false
        ));
        assert!(!unified_enabled_from_values_with_setting(
            Some("1"),
            None,
            true
        ));
        assert!(!unified_enabled_from_values_with_setting(
            Some("true"),
            Some("1"),
            true
        ));
        assert!(is_legacy_forced_from_value(Some("1")));
        assert!(!is_legacy_forced_from_value(Some("0")));
        assert!(is_env_unified_forced_from_values(None, Some("1")));
        assert!(!is_env_unified_forced_from_values(Some("1"), Some("1")));
        assert!(!is_env_unified_forced_from_values(None, None));
    }

    #[test]
    fn finds_libllama_for_current_platform() {
        let dir = tempfile::tempdir().unwrap();
        assert!(find_libllama_in_dir(dir.path()).is_none());
        let expected_name = if cfg!(target_os = "macos") {
            "libllama.dylib"
        } else if cfg!(windows) {
            "llama.dll"
        } else {
            "libllama.so"
        };
        let lib = dir.path().join(expected_name);
        std::fs::write(&lib, b"").unwrap();
        assert_eq!(find_libllama_in_dir(dir.path()), Some(lib));
    }

    #[test]
    fn builds_main_launch_plan_matching_daemon_cli() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        let runtime_dir = dir.path().join("llama");
        std::fs::create_dir_all(&runtime_dir).unwrap();
        let llama_bin = runtime_dir.join("llama-server");
        let lib_name = if cfg!(target_os = "macos") {
            "libllama.dylib"
        } else if cfg!(windows) {
            "llama.dll"
        } else {
            "libllama.so"
        };
        let lib_path = runtime_dir.join(lib_name);
        let inferd_bin = dir.path().join("lokalbot-inferd");
        let model_path = dir.path().join("qwen4.gguf");
        for file in [&llama_bin, &lib_path, &inferd_bin, &model_path] {
            std::fs::write(file, b"").unwrap();
        }
        let token_file = dir.path().join("llama-server-17872.token");
        let plan = build_main_launch_plan(
            &paths,
            &llama_bin,
            "qwen4-35b-a3b",
            &model_path,
            17_872,
            32_768,
            &token_file,
            &inferd_bin,
        )
        .unwrap();
        assert_eq!(plan.binary, inferd_bin);
        assert_eq!(plan.lib_dir, runtime_dir);
        assert!(plan.args.contains(&"--http-port".to_string()));
        assert!(plan.args.contains(&"17872".to_string()));
        assert!(plan.args.contains(&"--model-id".to_string()));
        assert!(plan.args.contains(&"qwen4-35b-a3b".to_string()));
        assert!(plan.args.contains(&"--role".to_string()));
        assert!(plan.args.contains(&"think".to_string()));
        assert!(plan.args.contains(&"--token-file".to_string()));
        assert!(
            plan.args
                .contains(&token_file.to_string_lossy().into_owned())
        );
        assert!(!plan.args.contains(&"--token".to_string()));
        assert!(plan.args.contains(&"--ram-mib".to_string()));
        assert!(
            plan.args
                .windows(2)
                .any(|w| w[0] == "--llama-build" && w[1] == super::super::LLAMA_BUILD)
        );
        assert_eq!(
            super::super::LLAMA_BUILD,
            lokalbot_infer_ggml::PINNED_LLAMA_BUILD
        );

        let auto_plan = build_role_launch_plan(
            super::super::Role::Autocomplete,
            &paths,
            &llama_bin,
            "qwen3.5-0.8b",
            &model_path,
            17_874,
            4_096,
            &token_file,
            &inferd_bin,
            Some(8_192),
        )
        .unwrap();
        assert!(auto_plan.args.contains(&"autocomplete".to_string()));
        assert!(auto_plan.args.contains(&"--vram-mib".to_string()));
        assert!(auto_plan.args.contains(&"8192".to_string()));

        let emb_plan = build_role_launch_plan(
            super::super::Role::Embedder,
            &paths,
            &llama_bin,
            "embeddinggemma-2-q8",
            &model_path,
            17_873,
            2_048,
            &token_file,
            &inferd_bin,
            None,
        )
        .unwrap();
        assert!(emb_plan.args.contains(&"embedder".to_string()));

        assert!(
            build_role_launch_plan(
                super::super::Role::MediaEmbedder,
                &paths,
                &llama_bin,
                "qwen3-vl",
                &model_path,
                17_875,
                2_048,
                &token_file,
                &inferd_bin,
                None,
            )
            .is_none()
        );

        let draft_path = dir.path().join("dflash-glimmer.gguf");
        let dflash_plan = build_role_launch_plan_with_draft(
            super::super::Role::Main,
            &paths,
            &llama_bin,
            "muse-glimmer-1.5-30b",
            &model_path,
            Some(&draft_path),
            17_872,
            32_768,
            &token_file,
            &inferd_bin,
            Some(24_576),
        )
        .unwrap();
        assert!(
            dflash_plan
                .args
                .windows(2)
                .any(|w| { w[0] == "--draft-model" && w[1] == draft_path.to_string_lossy() })
        );

        let mtp_draft = dir.path().join("mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf");
        assert!(
            build_role_launch_plan_with_draft(
                super::super::Role::Main,
                &paths,
                &llama_bin,
                "qwen3.5-4b-lokalbot-v4",
                &model_path,
                Some(&mtp_draft),
                17_872,
                32_768,
                &token_file,
                &inferd_bin,
                Some(24_576),
            )
            .is_none()
        );
        let qwen35_no_draft = build_role_launch_plan_with_draft(
            super::super::Role::Main,
            &paths,
            &llama_bin,
            "qwen3.5-4b-lokalbot-v4",
            &model_path,
            None,
            17_872,
            32_768,
            &token_file,
            &inferd_bin,
            Some(24_576),
        )
        .unwrap();
        assert!(!qwen35_no_draft.args.contains(&"--draft-model".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn client_connects_via_marker_streams_json_and_reuses_prefix_anchors() {
        use std::sync::Arc;

        use lokalbot_infer_core::MemoryPlatform;
        use lokalbot_infer_ggml::{GgmlBackend, HardwareProfile, InMemoryGgmlExecutor};
        use lokalbot_infer_proto::{
            ChatMessage, GrammarKind, GrammarSpec, InferFlags, Priority, Role, SamplingParams,
            ThinkingMode,
        };
        use lokalbot_inferd::{DaemonConfig, RunningDaemon, UnifiedEngine};

        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        let sock = default_socket_path(&paths);
        let marker = default_marker_path(&paths);
        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4 Pro", 24_576),
            InMemoryGgmlExecutor::default(),
        );
        let engine = Arc::new(
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap(),
        );
        let shutdown = engine.shutdown_flag();
        let mut daemon = RunningDaemon::start(
            DaemonConfig {
                socket_path: sock,
                marker_path: marker.clone(),
                http_port: Some(0),
                owner_pid: std::process::id(),
                authentication_token: None,
            },
            shutdown,
            engine,
        )
        .unwrap();

        let endpoint = live_endpoint(&paths).unwrap();
        let base_url = endpoint.http_base_url().unwrap();
        let client = endpoint.connect_ipc().unwrap();
        assert_eq!(client.backend_id(), "lokalbot-infer-ggml");

        let req = InferRequest {
            request_id: 0,
            role: Role::Think,
            priority: Priority::Processing,
            model_id: "qwen4-35b-a3b".into(),
            model_path: "/models/qwen4.gguf".into(),
            projector_path: None,
            prompt: String::new(),
            messages: vec![ChatMessage {
                role: "user".into(),
                content: "Extract JSON summary for sprint review".into(),
            }],
            conversation_id: None,
            shared_prefix_key: Some("sprint-review".into()),
            shared_prefix_bytes: 32,
            grammar: GrammarSpec {
                kind: GrammarKind::JsonSchema,
                payload: Some(r#"{"type":"object"}"#.into()),
            },
            max_answer_tokens: 32,
            thinking_mode: ThinkingMode::HardOff,
            sampling: SamplingParams::default(),
            flags: InferFlags::default(),
            ..Default::default()
        };

        let first = client.complete(req.clone()).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&first.answer).unwrap();
        assert_eq!(parsed, serde_json::json!({"ok": true}));
        assert_eq!(first.stats.cached_tokens, 0);

        let second = client.complete(req).unwrap();
        assert!(second.stats.cached_tokens > 0);

        let agent = crate::http::agent(&base_url, Duration::from_secs(10));
        let sse_body = serde_json::json!({
            "model": "qwen4-35b-a3b",
            "stream": true,
            "messages": [{"role": "user", "content": "Return JSON"}],
            "chat_template_kwargs": {"enable_thinking": false},
            "response_format": {
                "type": "json_schema",
                "json_schema": {"name": "response", "strict": true, "schema": {"type": "object"}}
            }
        });
        let mut sse = crate::http::post_stream(
            &agent,
            &format!("{base_url}/chat/completions"),
            Some(endpoint.bearer_token()),
            &sse_body,
        )
        .unwrap();
        assert!(sse.error.is_none());
        let mut streamed = String::new();
        let mut saw_done = false;
        while let Some(line) = sse.next_line(&base_url).unwrap() {
            let Some(data) = line.strip_prefix("data:") else {
                continue;
            };
            let trimmed = data.trim();
            if trimmed == "[DONE]" {
                saw_done = true;
                break;
            }
            let ev: serde_json::Value = serde_json::from_str(trimmed).unwrap();
            if let Some(delta) = ev["choices"][0]["delta"]["content"].as_str() {
                streamed.push_str(delta);
            }
        }
        assert!(saw_done);
        let streamed_parsed: serde_json::Value = serde_json::from_str(&streamed).unwrap();
        assert_eq!(streamed_parsed, serde_json::json!({"ok": true}));

        let residency = client.residency().unwrap();
        assert!(residency.total_budget_bytes > 0);

        let root_url = base_url.trim_end_matches("/v1");
        let completer =
            crate::autocomplete::client::Completer::new(root_url, endpoint.bearer_token());
        let auto_req = crate::autocomplete::prompt::Request {
            prompt: "I wanted to follow up on the.".into(),
            prefix: "I wanted to follow up on the.".into(),
            after: String::new(),
            multi_line: false,
            max_tokens: 4,
            max_words: 4,
            sampling: crate::autocomplete::prompt::Sampling::default(),
            force_word_continuation: false,
            word_prefix: String::new(),
            word_prefix_is_valid_word: false,
            conditioning_preface: None,
            current_word_only: false,
            use_smart_quotes: false,
            is_raw_prompt: false,
            logit_boosts: Vec::new(),
        };
        completer.prefill(&auto_req).unwrap();
        let completion = completer.complete(&auto_req, &|| false).unwrap();
        assert!(completion.timings.prompt_tokens.unwrap_or(0) > 0);

        daemon.stop();
    }
}
