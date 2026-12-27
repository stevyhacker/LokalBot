use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::{Result, anyhow};
use clap::Parser;
use lokalbot_infer_core::{MemoryPlatform, ModelLoadSpec, RuntimeMode};
use lokalbot_infer_ggml::{
    ComputeKind, GgmlBackend, HardwareProfile, InMemoryGgmlExecutor, LibLlamaExecutor,
    LibLlamaLibrary, PINNED_LLAMA_BUILD, build_launch_plan_with_draft,
};
use lokalbot_infer_proto::Role;
use lokalbot_inferd::{DaemonConfig, RunningDaemon, UnifiedEngine};

const FALLBACK_RAM_MIB: u64 = 16_384;

#[cfg(unix)]
static TERMINATING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn request_termination(_: libc::c_int) {
    TERMINATING.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[derive(Parser, Debug)]
#[command(name = "lokalbot-inferd")]
struct Args {
    #[arg(long)]
    socket: PathBuf,
    #[arg(long)]
    marker: PathBuf,
    #[arg(long)]
    http_port: Option<u16>,
    #[arg(long, default_value_t = 0)]
    owner_pid: u32,
    #[arg(long)]
    libllama: Option<PathBuf>,
    #[arg(long)]
    llama_build: Option<String>,
    #[arg(long)]
    model: Option<PathBuf>,
    #[arg(long)]
    draft_model: Option<PathBuf>,
    #[arg(long, default_value = "default")]
    model_id: String,
    #[arg(long, default_value = "think")]
    role: String,
    #[arg(long, default_value_t = 4_096)]
    context_tokens: u32,
    #[arg(long)]
    ram_mib: Option<u64>,
    #[arg(long)]
    vram_mib: Option<u64>,
    #[arg(long)]
    token_file: Option<PathBuf>,
    #[arg(long, default_value_t = false)]
    in_memory_backend: bool,
}

fn load_token_from_file(path: &Path) -> Result<String> {
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)?;
        let metadata = file.metadata()?;
        if !metadata.is_file() {
            return Err(anyhow!(
                "token file {} is not a regular file",
                path.display()
            ));
        }
        if (metadata.permissions().mode() & 0o077) != 0 {
            return Err(anyhow!(
                "token file {} must not be accessible to group or other users",
                path.display()
            ));
        }
        file
    };
    #[cfg(not(unix))]
    let mut file = {
        let metadata = std::fs::symlink_metadata(path)?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(anyhow!(
                "token file {} is not a regular file",
                path.display()
            ));
        }
        std::fs::File::open(path)?
    };
    let mut raw = String::new();
    file.read_to_string(&mut raw)?;
    let token = raw.trim_end_matches(['\r', '\n']).to_string();
    if token.is_empty() || token.trim() != token || token.bytes().any(|b| b.is_ascii_control()) {
        return Err(anyhow!(
            "token file {} must contain a non-empty token without surrounding whitespace or control characters",
            path.display()
        ));
    }
    Ok(token)
}

fn detect_system_ram_mib() -> u64 {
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
            return (mem_bytes / 1_048_576).max(1);
        }
        FALLBACK_RAM_MIB
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(contents) = std::fs::read_to_string("/proc/meminfo") {
            for line in contents.lines() {
                if let Some(rest) = line.strip_prefix("MemTotal:")
                    && let Some(kib_str) = rest.split_whitespace().next()
                    && let Ok(kib) = kib_str.parse::<u64>()
                    && kib > 0
                {
                    return (kib / 1_024).max(1);
                }
            }
        }
        FALLBACK_RAM_MIB
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&raw mut status) } != 0 && status.ullTotalPhys > 0 {
            return (status.ullTotalPhys / 1_048_576).max(1);
        }
        FALLBACK_RAM_MIB
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        FALLBACK_RAM_MIB
    }
}

fn current_ppid() -> Option<u32> {
    #[cfg(unix)]
    {
        let pid = unsafe { libc::getppid() };
        u32::try_from(pid).ok()
    }
    #[cfg(not(unix))]
    {
        None
    }
}

fn is_owner_alive(owner_pid: u32, initial_ppid: Option<u32>) -> bool {
    if owner_pid == 0 {
        return true;
    }
    #[cfg(unix)]
    {
        if initial_ppid == Some(owner_pid) && current_ppid() != Some(owner_pid) {
            return false;
        }
        let Ok(pid) = libc::pid_t::try_from(owner_pid) else {
            return false;
        };
        let rc = unsafe { libc::kill(pid, 0) };
        if rc == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{
            CloseHandle, ERROR_ACCESS_DENIED, GetLastError, STILL_ACTIVE,
        };
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };

        let _ = initial_ppid;
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, owner_pid) };
        if handle.is_null() {
            return unsafe { GetLastError() } == ERROR_ACCESS_DENIED;
        }
        let mut exit_code: u32 = 0;
        let ok = unsafe { GetExitCodeProcess(handle, &raw mut exit_code) } != 0;
        unsafe { CloseHandle(handle) };
        ok && exit_code == STILL_ACTIVE as u32
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = initial_ppid;
        true
    }
}

fn default_hardware(
    ram_mib: u64,
    vram_mib: Option<u64>,
    libllama: Option<&std::path::Path>,
) -> (HardwareProfile, MemoryPlatform) {
    if cfg!(target_os = "macos") {
        (
            HardwareProfile::metal("Apple Silicon", ram_mib),
            MemoryPlatform::MacOsUnified,
        )
    } else if let Some(dir) = libllama.and_then(std::path::Path::parent)
        && (dir.join("ggml-cuda.dll").is_file() || dir.join("libggml-cuda.so").is_file())
    {
        (
            HardwareProfile {
                compute: ComputeKind::Cuda,
                device_name: "CUDA GPU".into(),
                total_vram_mib: vram_mib,
                free_vram_mib: vram_mib,
                system_ram_mib: ram_mib,
                is_weak_igpu: false,
            },
            MemoryPlatform::DiscreteGpu,
        )
    } else if let Some(dir) = libllama.and_then(std::path::Path::parent)
        && (dir.join("ggml-vulkan.dll").is_file() || dir.join("libggml-vulkan.so").is_file())
    {
        (
            HardwareProfile {
                compute: ComputeKind::Vulkan,
                device_name: "Vulkan GPU".into(),
                total_vram_mib: vram_mib,
                free_vram_mib: vram_mib,
                system_ram_mib: ram_mib,
                is_weak_igpu: false,
            },
            MemoryPlatform::DiscreteGpu,
        )
    } else {
        (
            HardwareProfile {
                compute: ComputeKind::Cpu,
                device_name: "CPU".into(),
                total_vram_mib: None,
                free_vram_mib: None,
                system_ram_mib: ram_mib,
                is_weak_igpu: false,
            },
            MemoryPlatform::CpuOnly,
        )
    }
}

fn parse_role(raw: &str) -> Role {
    match raw.trim().to_ascii_lowercase().as_str() {
        "autocomplete" | "cotyping" => Role::Autocomplete,
        "embedder" | "embeddings" => Role::Embedder,
        "media-embedder" | "media_embedder" => Role::MediaEmbedder,
        "asr" => Role::Asr,
        "vision" => Role::Vision,
        _ => Role::Think,
    }
}

fn run_with_engine<B: lokalbot_infer_core::ModelBackend + 'static>(
    args: Args,
    backend: B,
    hardware: HardwareProfile,
    platform: MemoryPlatform,
    ram_mib: u64,
) -> Result<()> {
    let arena_mib = hardware.total_vram_mib.unwrap_or(ram_mib);
    let engine = Arc::new(UnifiedEngine::with_hardware(
        backend,
        platform,
        arena_mib.saturating_mul(1_048_576),
        hardware.clone(),
    )?);
    let preload_role = parse_role(&args.role);
    if let Some(model_path) = &args.model {
        let plan = build_launch_plan_with_draft(
            preload_role,
            &args.model_id,
            &hardware,
            false,
            args.draft_model.as_deref(),
        );
        engine.preload_model(&ModelLoadSpec {
            model_id: args.model_id.clone(),
            model_path: model_path.clone(),
            projector_path: None,
            draft_model_path: args.draft_model.clone(),
            role: preload_role,
            context_tokens: args.context_tokens,
            kv_quant: plan.kv_quant,
            spec_mode: plan.spec_mode,
            cpu_moe: plan.cpu_moe,
            cpu_only: plan.cpu_only,
            moe_cache_bytes: plan.moe_cache_mib.map(|m| m.saturating_mul(1_048_576)),
        })?;
    }
    let authentication_token = args
        .token_file
        .as_deref()
        .map(load_token_from_file)
        .transpose()?;
    let owner_pid = args.owner_pid;
    let initial_ppid = current_ppid();
    let shutdown = engine.shutdown_flag();
    #[cfg(unix)]
    if unsafe {
        libc::signal(
            libc::SIGTERM,
            request_termination as *const () as libc::sighandler_t,
        )
    } == libc::SIG_ERR
    {
        return Err(std::io::Error::last_os_error().into());
    }
    let mut daemon = RunningDaemon::start(
        DaemonConfig {
            socket_path: args.socket,
            marker_path: args.marker,
            http_port: args.http_port,
            owner_pid,
            authentication_token,
        },
        shutdown,
        engine,
    )?;
    log::info!(
        "lokalbot-inferd ready pid={} http_port={:?} ram_mib={}",
        std::process::id(),
        daemon.http_port(),
        ram_mib
    );
    while !daemon.is_shutdown() {
        #[cfg(unix)]
        if TERMINATING.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        if !is_owner_alive(owner_pid, initial_ppid) {
            log::info!("owner pid {owner_pid} exited; stopping lokalbot-inferd");
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    daemon.stop();
    Ok(())
}

fn validate_expected_llama_build(expected: Option<&str>) -> Result<()> {
    if let Some(build) = expected
        && build != PINNED_LLAMA_BUILD
    {
        return Err(anyhow!(
            "incompatible llama.cpp build {build:?} requested by launcher; lokalbot-inferd requires {PINNED_LLAMA_BUILD:?}"
        ));
    }
    Ok(())
}

fn main() -> Result<()> {
    env_logger::init();
    if RuntimeMode::from_env().is_legacy() {
        log::info!("LOKALBOT_INFER_LEGACY is set; exiting unified daemon");
        return Ok(());
    }
    let args = Args::parse();
    validate_expected_llama_build(args.llama_build.as_deref())?;
    let ram_mib = args
        .ram_mib
        .filter(|&v| v > 0)
        .unwrap_or_else(detect_system_ram_mib);
    let vram_mib = args.vram_mib.filter(|&v| v > 0);
    let (hardware, platform) = default_hardware(ram_mib, vram_mib, args.libllama.as_deref());
    if let Some(lib_path) = args.libllama.clone() {
        let library = Arc::new(LibLlamaLibrary::load(&lib_path)?);
        let caps = library.capabilities().clone();
        log::info!(
            "loaded libllama gpu_offload={} max_devices={} symbols={}",
            caps.supports_gpu_offload,
            caps.max_devices,
            caps.core_symbols_resolved
        );
        let backend = GgmlBackend::new(hardware.clone(), LibLlamaExecutor::new(library));
        run_with_engine(args, backend, hardware, platform, ram_mib)
    } else if args.in_memory_backend {
        let backend = GgmlBackend::new(hardware.clone(), InMemoryGgmlExecutor::default());
        run_with_engine(args, backend, hardware, platform, ram_mib)
    } else {
        Err(anyhow!(
            "--libllama is required (pass --in-memory-backend only for synthetic tests)"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_positive_system_ram_and_monitors_owner_pid() {
        let ram = detect_system_ram_mib();
        assert!(ram >= 512, "expected realistic physical RAM MiB, got {ram}");
        assert!(is_owner_alive(0, None));
        assert!(is_owner_alive(std::process::id(), None));
        assert!(!is_owner_alive(999_999, None));
        #[cfg(unix)]
        {
            let real_ppid = current_ppid().unwrap();
            assert!(!is_owner_alive(
                real_ppid.wrapping_add(1).max(2),
                Some(real_ppid.wrapping_add(1).max(2))
            ));
        }
    }

    #[test]
    fn cli_accepts_token_file_and_rejects_argv_token() {
        let parsed = Args::try_parse_from([
            "lokalbot-inferd",
            "--socket",
            "/tmp/inferd.sock",
            "--marker",
            "/tmp/inferd.pid.json",
            "--token-file",
            "/tmp/inferd.token",
        ])
        .unwrap();
        assert_eq!(parsed.token_file, Some(PathBuf::from("/tmp/inferd.token")));
        assert_eq!(parsed.draft_model, None);

        let with_draft = Args::try_parse_from([
            "lokalbot-inferd",
            "--socket",
            "/tmp/inferd.sock",
            "--marker",
            "/tmp/inferd.pid.json",
            "--model",
            "/models/glimmer.gguf",
            "--draft-model",
            "/models/dflash-glimmer.gguf",
        ])
        .unwrap();
        assert_eq!(
            with_draft.draft_model,
            Some(PathBuf::from("/models/dflash-glimmer.gguf"))
        );

        let rejected = Args::try_parse_from([
            "lokalbot-inferd",
            "--socket",
            "/tmp/inferd.sock",
            "--marker",
            "/tmp/inferd.pid.json",
            "--token",
            "secret-on-argv",
        ]);
        assert!(rejected.is_err());

        let with_build = Args::try_parse_from([
            "lokalbot-inferd",
            "--socket",
            "/tmp/inferd.sock",
            "--marker",
            "/tmp/inferd.pid.json",
            "--llama-build",
            PINNED_LLAMA_BUILD,
        ])
        .unwrap();
        assert!(validate_expected_llama_build(with_build.llama_build.as_deref()).is_ok());
        assert!(validate_expected_llama_build(None).is_ok());
        assert!(validate_expected_llama_build(Some("b13368")).is_err());
    }

    #[test]
    fn load_token_from_file_enforces_private_mode_and_validates_contents() {
        let dir = tempfile::tempdir().unwrap();
        let token_path = dir.path().join("token");
        let secret = "a".repeat(64);
        std::fs::write(&token_path, format!("{secret}\r\n")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&token_path, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(load_token_from_file(&token_path).is_err());
            std::fs::set_permissions(&token_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert_eq!(load_token_from_file(&token_path).unwrap(), secret);

        #[cfg(unix)]
        {
            let link_path = dir.path().join("token.link");
            std::os::unix::fs::symlink(&token_path, &link_path).unwrap();
            assert!(load_token_from_file(&link_path).is_err());
        }

        for invalid in ["", "\n", " padded\n", "bad\x00token\n"] {
            std::fs::write(&token_path, invalid).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(&token_path, std::fs::Permissions::from_mode(0o600))
                    .unwrap();
            }
            assert!(load_token_from_file(&token_path).is_err());
        }
    }
}
