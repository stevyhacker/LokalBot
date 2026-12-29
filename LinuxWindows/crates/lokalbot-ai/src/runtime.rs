use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};

use lokalbot_core::{LibraryPaths, Settings};
use lokalbot_infer_core::moe::{MoePlacement, moe_profile};

use crate::catalog::{self, ModelEntry};
use crate::download::{self, DownloadSpec};
use crate::error::{AiError, check_cancelled};
use crate::process;

mod cuda;
pub mod inferd;

pub const LLAMA_BUILD: &str = "b13604";
pub const MAIN_MAX_CONCURRENT_REQUESTS: usize = 2;
const KV_CACHE_TYPE: &str = "q8_0";

fn parse_vram_mib(device_name: &str) -> Option<(u64, u64)> {
    for group in device_name.rsplit('(') {
        let Some(content) = group.split(')').next() else {
            continue;
        };
        let Some((total_part, free_part)) = content.split_once(',') else {
            continue;
        };
        let Some(total) = total_part
            .trim()
            .strip_suffix("MiB")
            .and_then(|s| s.trim().parse().ok())
        else {
            continue;
        };
        let Some(free) = free_part
            .trim()
            .strip_suffix("free")
            .and_then(|s| s.trim().strip_suffix("MiB"))
            .and_then(|s| s.trim().parse().ok())
        else {
            continue;
        };
        return Some((total, free));
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LlamaBackend {
    Cpu,
    Vulkan,
    Cuda,
}

impl LlamaBackend {
    fn preference(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "cpu" => Some(Self::Cpu),
            "vulkan" => Some(Self::Vulkan),
            "cuda" => Some(Self::Cuda),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            LlamaBackend::Cpu => "CPU",
            LlamaBackend::Vulkan => "Vulkan",
            LlamaBackend::Cuda => "CUDA",
        }
    }

    pub fn is_gpu(self) -> bool {
        self != Self::Cpu
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeAsset {
    pub backend: LlamaBackend,
    pub tag: &'static str,
    pub name: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

impl RuntimeAsset {
    pub fn url(&self) -> String {
        format!(
            "https://github.com/ggml-org/llama.cpp/releases/download/{LLAMA_BUILD}/{}",
            self.name
        )
    }

    fn folder(&self) -> String {
        format!("{LLAMA_BUILD}-{}", self.tag)
    }
}

fn build_in_name(name: &str) -> Option<&str> {
    let name = name.strip_prefix("cudart-").unwrap_or(name);
    let name = name.strip_prefix("llama-").unwrap_or(name);
    let (build, _) = name.split_once('-')?;
    let number = build.strip_prefix('b')?;
    (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())).then_some(build)
}

#[cfg(windows)]
const ASSETS: &[RuntimeAsset] = &[
    cuda::SERVERS[0],
    cuda::SERVERS[1],
    RuntimeAsset {
        backend: LlamaBackend::Vulkan,
        tag: "win-vulkan-x64",
        name: "llama-b13604-bin-win-vulkan-x64.zip",
        size: 31_132_407,
        sha256: "9abf9b95fa803fb9f8a716b9460283511e4ac590310b72685f8b80932af94e27",
    },
    RuntimeAsset {
        backend: LlamaBackend::Cpu,
        tag: "win-cpu-x64",
        name: "llama-b13604-bin-win-cpu-x64.zip",
        size: 27_749_871,
        sha256: "93bcd6979ef190fe4b42358e9bb2fdd2f46a9472ca67c5bf060ec00e883bd51c",
    },
];

#[cfg(not(windows))]
const ASSETS: &[RuntimeAsset] = &[
    cuda::SERVERS[0],
    cuda::SERVERS[1],
    RuntimeAsset {
        backend: LlamaBackend::Vulkan,
        tag: "ubuntu-vulkan-x64",
        name: "llama-b13604-bin-ubuntu-vulkan-x64.tar.gz",
        size: 29_464_858,
        sha256: "ca16e37f13ef9aa99fc2bfc5cddf6ff9fc69f0168c45d0fbb97624de1733b205",
    },
    RuntimeAsset {
        backend: LlamaBackend::Cpu,
        tag: "ubuntu-x64",
        name: "llama-b13604-bin-ubuntu-x64.tar.gz",
        size: 24_796_188,
        sha256: "67a0d80fd05b0deaaf26825eeae23508dc96aef8083047dd6e8029b0a859fd49",
    },
];

pub fn assets() -> &'static [RuntimeAsset] {
    ASSETS
}

pub fn asset(backend: LlamaBackend) -> Option<&'static RuntimeAsset> {
    ASSETS.iter().find(|a| a.backend == backend)
}

pub fn download_bytes(preference: &str) -> u64 {
    match LlamaBackend::preference(preference) {
        Some(backend) => backend_download_bytes(backend),
        None => ASSETS
            .iter()
            .filter(|a| a.backend != LlamaBackend::Cuda)
            .map(|a| a.size)
            .max()
            .unwrap_or(0),
    }
}

fn backend_download_bytes(backend: LlamaBackend) -> u64 {
    if backend == LlamaBackend::Cuda {
        return cuda::likely().download_bytes();
    }
    asset(backend).map_or(0, |a| a.size)
}

const SERVER_BINARY: &str = if cfg!(windows) {
    "llama-server.exe"
} else {
    "llama-server"
};

pub const VC_RUNTIME_DIR: &str = "vc-runtime";
const VC_RUNTIME_DLLS: [&str; 3] = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"];
const VC_REDIST_URL: &str = "https://aka.ms/vc14/vc_redist.x64.exe";
const STATUS_DLL_NOT_FOUND: i32 = 0xC000_0135_u32 as i32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Main,
    Embedder,
    Autocomplete,
    MediaEmbedder,
    QwenAsr,
}

impl Role {
    pub const ALL: [Role; 5] = [
        Role::Main,
        Role::Embedder,
        Role::Autocomplete,
        Role::MediaEmbedder,
        Role::QwenAsr,
    ];

    pub fn release_port(self) -> u16 {
        match self {
            Role::Main => 17_872,
            Role::Embedder => 17_873,
            Role::Autocomplete => 17_874,
            Role::MediaEmbedder => 17_875,
            Role::QwenAsr => 17_877,
        }
    }

    pub fn port(self) -> u16 {
        self.release_port().saturating_add(port_offset())
    }

    pub fn context_tokens(self) -> u32 {
        match self {
            Role::Main => 32_768,
            Role::Embedder | Role::MediaEmbedder => 2_048,
            Role::Autocomplete => 4_096,
            Role::QwenAsr => crate::qwen_asr::GPU_CONTEXT_TOKENS,
        }
    }

    pub fn context_tokens_for(self, backend: LlamaBackend) -> u32 {
        if self == Role::QwenAsr && !backend.is_gpu() {
            crate::qwen_asr::CPU_CONTEXT_TOKENS
        } else {
            self.context_tokens()
        }
    }

    pub fn idle_timeout(self) -> Duration {
        match self {
            Role::Main | Role::Embedder => Duration::from_secs(600),
            Role::Autocomplete => Duration::from_secs(900),
            Role::MediaEmbedder | Role::QwenAsr => Duration::from_secs(120),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Role::Main => "main",
            Role::Embedder => "embedder",
            Role::Autocomplete => "autocomplete",
            Role::MediaEmbedder => "media-embedder",
            Role::QwenAsr => "qwen-asr",
        }
    }

    fn downloads_runtime(self) -> bool {
        self != Role::Autocomplete
    }

    fn projector_args(self, projector: &Path) -> Vec<String> {
        match self {
            Role::MediaEmbedder => vec![
                "--mmproj".into(),
                projector.to_string_lossy().into_owned(),
                "--image-min-tokens".into(),
                "1".into(),
                "--image-max-tokens".into(),
                "1120".into(),
            ],
            Role::Main => vec![
                "--mmproj".into(),
                projector.to_string_lossy().into_owned(),
                "--image-max-tokens".into(),
                "384".into(),
            ],
            Role::QwenAsr => vec!["--mmproj".into(), projector.to_string_lossy().into_owned()],
            _ => Vec::new(),
        }
    }

    fn env_vars(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Role::QwenAsr => &[("LLAMA_MEDIA_MARKER", crate::qwen_asr::MEDIA_MARKER)],
            _ => &[],
        }
    }

    fn extra_args(self, flags: &[String], backend: LlamaBackend) -> Vec<String> {
        let has = |flag: &str| flags.iter().any(|f| f == flag);
        let mut args: Vec<String> = Vec::new();
        match self {
            Role::Main => {
                if has("--kv-unified") {
                    args.extend([
                        "--parallel".into(),
                        MAIN_MAX_CONCURRENT_REQUESTS.to_string(),
                        "--kv-unified".into(),
                    ]);
                }
                if has("--ubatch-size") {
                    args.extend(["--ubatch-size".into(), "2048".into()]);
                }
                if has("--cache-ram") {
                    args.extend(["--cache-ram".into(), "2048".into()]);
                }
                if has("--cache-type-k") && has("--cache-type-v") && has("--flash-attn") {
                    args.extend([
                        "--cache-type-k".into(),
                        KV_CACHE_TYPE.into(),
                        "--cache-type-v".into(),
                        KV_CACHE_TYPE.into(),
                        "--flash-attn".into(),
                        "on".into(),
                    ]);
                }
                if has("--reasoning") {
                    args.extend(["--reasoning".into(), "auto".into()]);
                }
            }
            Role::Embedder | Role::MediaEmbedder => {
                args.extend(
                    [
                        "--embeddings",
                        "-b",
                        "2048",
                        "-ub",
                        "2048",
                        "--parallel",
                        "1",
                    ]
                    .map(String::from),
                );
            }
            Role::Autocomplete => {
                args.extend(["--parallel".into(), "1".into()]);
                if has("--cache-ram") {
                    args.extend(["--cache-ram".into(), "512".into()]);
                }
                if has("--swa-full") {
                    args.push("--swa-full".into());
                }
                if backend == LlamaBackend::Vulkan && has("--flash-attn") {
                    args.extend(["--flash-attn".into(), "off".into()]);
                }
            }
            Role::QwenAsr => {
                args.extend([
                    "--parallel".into(),
                    crate::qwen_asr::max_concurrent(backend).to_string(),
                ]);
                if has("--ubatch-size") {
                    args.extend(["--ubatch-size".into(), "2048".into()]);
                }
                if has("--cache-ram") {
                    args.extend(["--cache-ram".into(), "0".into()]);
                }
            }
        }
        args
    }

    #[cfg(test)]
    fn model_spec_args(self, flags: &[String], model_id: &str) -> Vec<String> {
        self.model_spec_args_with_draft(flags, model_id, None)
    }

    fn model_spec_args_with_draft(
        self,
        flags: &[String],
        model_id: &str,
        draft_model_path: Option<&Path>,
    ) -> Vec<String> {
        if self != Role::Main {
            return Vec::new();
        }
        let has = |flag: &str| flags.iter().any(|f| f == flag);
        if let Some(draft_path) = draft_model_path {
            if has("--model-draft") && has("--spec-type") {
                let kind = catalog::draft_spec_kind(model_id, Some(draft_path))
                    .unwrap_or(catalog::DraftSpecKind::DFlash2);
                let mut args = vec![
                    "--model-draft".into(),
                    draft_path.to_string_lossy().into_owned(),
                    "--spec-type".into(),
                    kind.spec_type().into(),
                ];
                if has("--spec-draft-n-max") {
                    args.extend([
                        "--spec-draft-n-max".into(),
                        kind.default_n_max().to_string(),
                    ]);
                }
                if has("-ngld") {
                    args.extend(["-ngld".into(), "999".into()]);
                }
                return args;
            }
            return Vec::new();
        }
        if moe_profile(model_id).is_none() {
            return Vec::new();
        }
        if has("--spec-type") {
            return vec!["--spec-type".into(), "ngram-mod".into()];
        }
        Vec::new()
    }

    fn moe_cache_args(
        self,
        flags: &[String],
        backend: LlamaBackend,
        model_id: &str,
        total_vram_mib: Option<u64>,
    ) -> Vec<String> {
        if self != Role::Main || !backend.is_gpu() {
            return Vec::new();
        }
        let has = |flag: &str| flags.iter().any(|f| f == flag);
        match MoePlacement::for_discrete_gpu(model_id, total_vram_mib) {
            Some(MoePlacement::CpuOnly) => vec!["-ngl".into(), "0".into()],
            Some(MoePlacement::CpuMoe { cache_mib }) if has("--cpu-moe") => {
                let mut args = vec!["--cpu-moe".into()];
                if let Some(mib) = cache_mib
                    && has("--moe-cache-mib")
                {
                    args.extend(["--moe-cache-mib".into(), mib.to_string()]);
                }
                args
            }
            _ => Vec::new(),
        }
    }
}

pub fn port_offset() -> u16 {
    std::env::var("LOKALBOT_PORT_OFFSET")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct InstallRecord {
    build: String,
    asset: String,
    sha256: String,
    backend: LlamaBackend,
    server: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    flags: Vec<String>,
    #[serde(default)]
    probe: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cuda_libraries: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    cuda_unverified: bool,
}

const PROBE_VERSION: u32 = 6;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct BackendChoice {
    build: String,
    backend: LlamaBackend,
    #[serde(default)]
    device: Option<String>,
}

const CONDITIONAL_FLAGS: [&str; 17] = [
    "--reasoning",
    "--cache-ram",
    "--no-ui",
    "--no-webui",
    "--jinja",
    "--swa-full",
    "--kv-unified",
    "--ubatch-size",
    "--flash-attn",
    "--cache-type-k",
    "--cache-type-v",
    "--spec-type",
    "--model-draft",
    "--spec-draft-n-max",
    "-ngld",
    "--cpu-moe",
    "--moe-cache-mib",
];

const CUDA_UNAVAILABLE: &str = "CUDA could not initialize with the matching runtime libraries. Check available GPU memory and the NVIDIA driver; newer PTX or driver features may require a driver update. Choose Vulkan or CPU if unsupported.";

struct Installer {
    paths: LibraryPaths,
    preference: Mutex<String>,
    unified_enabled: AtomicBool,
    active: Mutex<Option<LlamaBackend>>,
    devices: Mutex<HashMap<PathBuf, std::result::Result<GpuDevice, String>>>,
    devices_stale: AtomicBool,
    lock: Mutex<()>,
    #[cfg(test)]
    vulkan_loader_override: Mutex<Option<bool>>,
}

impl Installer {
    fn vulkan_loader_available(&self) -> bool {
        #[cfg(test)]
        if let Some(present) = *self.vulkan_loader_override.lock() {
            return present;
        }
        vulkan_loader_present()
    }
    fn root(&self) -> PathBuf {
        self.paths.runtimes_dir().join("llama-cpp")
    }

    fn folder(&self, asset: &RuntimeAsset) -> PathBuf {
        self.root().join(asset.folder())
    }

    fn record(&self, backend: LlamaBackend) -> Option<(InstallRecord, PathBuf)> {
        ASSETS
            .iter()
            .filter(|asset| asset.backend == backend)
            .find_map(|asset| self.installed(asset))
    }

    fn installed(&self, asset: &RuntimeAsset) -> Option<(InstallRecord, PathBuf)> {
        self.read_install(asset, true)
    }

    fn read_install(&self, asset: &RuntimeAsset, probe: bool) -> Option<(InstallRecord, PathBuf)> {
        let backend = asset.backend;
        let folder = self.folder(asset);
        let mut record: InstallRecord =
            serde_json::from_slice(&std::fs::read(folder.join("install.json")).ok()?).ok()?;
        if probe && record.probe < PROBE_VERSION {
            let binary = folder.join(&record.server);
            if binary.is_file() {
                let (version, flags) = probe_capabilities(&binary);
                record.version = version;
                record.flags = flags;
                record.probe = PROBE_VERSION;
                if let Ok(bytes) = serde_json::to_vec_pretty(&record) {
                    let _ =
                        lokalbot_core::library::write_atomic(&folder.join("install.json"), &bytes);
                }
            }
        }
        let binary = folder.join(&record.server);
        let libraries_ready = backend != LlamaBackend::Cuda
            || match (
                record.cuda_libraries.as_deref(),
                cuda::build_for(asset.name),
            ) {
                (Some("system"), Some(_)) => true,
                (Some(digest), Some(build)) if digest == build.libraries.sha256 => {
                    binary.parent().is_some_and(|dir| build.complete(dir))
                }
                _ => false,
            };
        (record.sha256 == asset.sha256
            && record.build == LLAMA_BUILD
            && record.backend == backend
            && binary.is_file()
            && libraries_ready)
            .then_some((record, binary))
    }

    fn saved_choice(&self) -> Option<BackendChoice> {
        self.remembered_choice()
            .filter(|choice| choice.build == LLAMA_BUILD)
    }

    fn remembered_choice(&self) -> Option<BackendChoice> {
        serde_json::from_slice(&std::fs::read(self.root().join("backend.json")).ok()?).ok()
    }

    fn other_builds(&self) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(self.root()) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_dir()
                    && path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .and_then(build_in_name)
                        .is_some_and(|build| build != LLAMA_BUILD)
            })
            .collect()
    }

    fn other_build_installed(&self) -> bool {
        self.other_builds()
            .iter()
            .any(|folder| folder.join("install.json").is_file())
    }

    fn save_choice(&self, backend: LlamaBackend, device: Option<String>) {
        let choice = BackendChoice {
            build: LLAMA_BUILD.into(),
            backend,
            device,
        };
        if let Ok(bytes) = serde_json::to_vec_pretty(&choice) {
            let _ = lokalbot_core::library::write_atomic(&self.root().join("backend.json"), &bytes);
        }
    }

    fn preference(&self) -> String {
        self.preference.lock().trim().to_ascii_lowercase()
    }

    fn unified_setting_enabled(&self) -> bool {
        self.unified_enabled.load(Ordering::Acquire)
    }

    fn cuda_ready(&self) -> bool {
        self.record(LlamaBackend::Cuda)
            .is_some_and(|(record, _)| !record.cuda_unverified)
    }

    fn automatic(&self) -> bool {
        match LlamaBackend::preference(&self.preference()) {
            None => true,
            Some(LlamaBackend::Cuda) => !self.cuda_ready(),
            Some(_) => false,
        }
    }

    fn accepts_backend(&self, backend: LlamaBackend) -> bool {
        match LlamaBackend::preference(&self.preference()) {
            Some(selected) if selected == backend => true,
            _ if backend != LlamaBackend::Cuda && self.automatic() => {
                self.active.lock().is_none_or(|active| active == backend)
            }
            _ => false,
        }
    }

    fn install(
        &self,
        backend: LlamaBackend,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(InstallRecord, PathBuf)> {
        check_cancelled(cancel)?;
        if let Some(installed) = self.record(backend) {
            return Ok(installed);
        }
        let asset = if backend == LlamaBackend::Cuda {
            &cuda::select()?.server
        } else {
            asset(backend).ok_or_else(|| {
                anyhow!(
                    "llama.cpp has no {} build for this platform",
                    backend.label()
                )
            })?
        };
        self.download_and_unpack(asset, cancel, progress)
    }

    fn download_and_unpack(
        &self,
        asset: &RuntimeAsset,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(InstallRecord, PathBuf)> {
        let backend = asset.backend;
        let cuda_build = cuda::build_for(asset.name);
        let downloads = self.root().join(".downloads");
        let archive = downloads.join(asset.name);
        let spec = DownloadSpec {
            url: asset.url(),
            sha256: asset.sha256.into(),
            size: asset.size,
            dest: archive.clone(),
        };
        let total = cuda_build.map_or(asset.size, cuda::Build::download_bytes);
        download::download(&spec, cancel, &mut |done, _| progress(done, total))
            .with_context(|| format!("downloading the llama.cpp {} runtime", backend.label()))?;

        let folder = self.folder(asset);
        let staging = self
            .root()
            .join(format!(".staging-{}", uuid::Uuid::new_v4().simple()));
        let result = (|| -> Result<(InstallRecord, PathBuf)> {
            download::extract_archive(&archive, &staging)?;
            check_cancelled(cancel)?;
            let server = find_file(&staging, SERVER_BINARY, 4)
                .ok_or_else(|| anyhow!("the llama.cpp archive has no {SERVER_BINARY}"))?;
            let relative = server
                .strip_prefix(&staging)?
                .to_string_lossy()
                .replace('\\', "/");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let mut perms = std::fs::metadata(&server)?.permissions();
                perms.set_mode(perms.mode() | 0o755);
                std::fs::set_permissions(&server, perms)?;
            }
            check_loads(&server)?;
            let (cuda_libraries, cuda_unverified) = if let Some(build) = cuda_build {
                let (libraries, checked) = self.prepare_cuda(&server, build, cancel, progress)?;
                if let Err(error) = &checked {
                    log::warn!("llama.cpp CUDA: keeping the downloaded runtime; {error:#}");
                }
                (Some(libraries), checked.is_err())
            } else {
                (None, false)
            };
            check_cancelled(cancel)?;
            let (version, flags) = probe_capabilities(&server);
            let record = InstallRecord {
                build: LLAMA_BUILD.into(),
                asset: asset.name.into(),
                sha256: asset.sha256.into(),
                backend,
                server: relative.clone(),
                version,
                flags,
                probe: PROBE_VERSION,
                cuda_libraries,
                cuda_unverified,
            };
            std::fs::write(
                staging.join("install.json"),
                serde_json::to_vec_pretty(&record)?,
            )?;
            if folder.exists() {
                remove_dir_retrying(&folder, cancel)
                    .with_context(|| format!("replacing {}", folder.display()))?;
            }
            rename_retrying(&staging, &folder, cancel)
                .with_context(|| format!("installing {}", folder.display()))?;
            let actual = asset.size
                + cuda_build
                    .filter(|build| {
                        record.cuda_libraries.as_deref() == Some(build.libraries.sha256)
                    })
                    .map_or(0, |build| build.libraries.size);
            progress(actual, actual);
            let installed_binary = folder.join(relative);
            let mut devices = self.devices.lock();
            if let Some(device) = devices.remove(&server) {
                devices.insert(installed_binary.clone(), device);
            }
            Ok((record, installed_binary))
        })();
        if result.is_err() {
            self.devices
                .lock()
                .retain(|binary, _| !binary.starts_with(&staging));
            let _ = std::fs::remove_dir_all(&staging);
        }
        let _ = std::fs::remove_file(&archive);
        let _ = std::fs::remove_file(download::sidecar_path(&archive));
        result
    }

    fn prepare_cuda(
        &self,
        server: &Path,
        build: &cuda::Build,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(String, Result<()>)> {
        check_cancelled(cancel)?;
        if self.device(server, LlamaBackend::Cuda).is_ok() {
            log::info!("llama.cpp CUDA: reusing system runtime libraries");
            return Ok(("system".into(), Ok(())));
        }
        check_cancelled(cancel)?;
        let companion = &build.libraries;
        let archive = self.root().join(".downloads").join(companion.name);
        let spec = DownloadSpec {
            url: companion.url(),
            sha256: companion.sha256.into(),
            size: companion.size,
            dest: archive.clone(),
        };
        download::download(&spec, cancel, &mut |done, _| {
            progress(build.server.size + done, build.download_bytes());
        })?;
        let _archive = CompletedArchive(archive.clone());
        check_cancelled(cancel)?;
        let extracted = tempfile::tempdir_in(self.root())?;
        download::extract_archive(&archive, extracted.path())?;
        build.place_libraries(
            extracted.path(),
            server.parent().context("runtime has no directory")?,
        )?;
        check_cancelled(cancel)?;
        self.devices.lock().remove(server);
        let checked = self
            .device(server, LlamaBackend::Cuda)
            .map(|_| ())
            .context(CUDA_UNAVAILABLE);
        Ok((companion.sha256.into(), checked))
    }

    fn device(&self, binary: &Path, backend: LlamaBackend) -> Result<GpuDevice> {
        let mut devices = self.devices.lock();
        if self.devices_stale.swap(false, Ordering::AcqRel) {
            devices.clear();
        }
        devices
            .entry(binary.to_path_buf())
            .or_insert_with(|| probe_gpu(binary, backend).map_err(|err| format!("{err:#}")))
            .clone()
            .map_err(anyhow::Error::msg)
    }

    fn probe_vulkan_device(&self, binary: &Path) -> GpuProbe {
        {
            let mut devices = self.devices.lock();
            if self.devices_stale.swap(false, Ordering::AcqRel) {
                devices.clear();
            }
            if let Some(cached) = devices.get(binary) {
                return match cached {
                    Ok(device) => GpuProbe::Found(device.clone()),
                    Err(reason) => GpuProbe::Unavailable(reason.clone()),
                };
            }
        }
        let outcome = probe_gpu_status(binary, LlamaBackend::Vulkan);
        match &outcome {
            GpuProbe::Found(device) => {
                self.devices
                    .lock()
                    .insert(binary.to_path_buf(), Ok(device.clone()));
            }
            GpuProbe::Unavailable(reason) => {
                self.devices
                    .lock()
                    .insert(binary.to_path_buf(), Err(reason.clone()));
            }
            GpuProbe::Transient(_) => {}
        }
        outcome
    }

    fn has_unvalidated_automatic_vulkan(&self) -> bool {
        self.automatic()
            && self.vulkan_loader_available()
            && self.saved_choice().is_none()
            && *self.active.lock() != Some(LlamaBackend::Vulkan)
            && self.record(LlamaBackend::Vulkan).is_some()
    }

    fn needs_vulkan_recovery(&self) -> bool {
        LlamaBackend::preference(&self.preference()).is_none()
            && self.vulkan_loader_available()
            && self.saved_choice().is_none()
            && self.record(LlamaBackend::Vulkan).is_none()
            && self.record(LlamaBackend::Cpu).is_some()
    }

    fn remove_unused_cpu_build(&self, cancel: &AtomicBool) {
        let Some(cpu_asset) = asset(LlamaBackend::Cpu) else {
            return;
        };
        let folder = self.folder(cpu_asset);
        if !folder.exists() {
            return;
        }
        let in_use = Role::ALL
            .iter()
            .filter_map(|role| read_marker(&self.paths, role.port()))
            .filter(|marker| process::pid_alive(marker.pid))
            .any(|marker| Path::new(&marker.binary_path).starts_with(&folder));
        if in_use {
            log::info!("llama.cpp: {} is still running", folder.display());
            return;
        }
        match remove_dir_retrying(&folder, cancel) {
            Ok(()) => log::info!("llama.cpp: removed {}", folder.display()),
            Err(error) => log::warn!(
                "llama.cpp: could not remove {}: {error:#}",
                folder.display()
            ),
        }
    }

    fn launch_failed(&self, binary: &Path) {
        let mut devices = self.devices.lock();
        if devices.get(binary).is_some_and(Result::is_ok) {
            devices.remove(binary);
        }
    }

    fn repair_cuda(
        &self,
        mut record: InstallRecord,
        binary: &Path,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<()> {
        check_cancelled(cancel)?;
        let build = cuda::build_for(&record.asset)
            .with_context(|| format!("{} is not a CUDA runtime", record.asset))?;
        let before = record.clone();
        let checked = match self.device(binary, LlamaBackend::Cuda) {
            Ok(_) => Ok(()),
            Err(error) if record.cuda_libraries.as_deref() != Some("system") => {
                Err(error.context(CUDA_UNAVAILABLE))
            }
            Err(_) => {
                cuda::driver_version()?;
                let prepared = self.prepare_cuda(binary, build, cancel, progress);
                if binary.parent().is_some_and(|dir| build.complete(dir)) {
                    record.cuda_libraries = Some(build.libraries.sha256.into());
                }
                prepared.and_then(|(_, checked)| checked)
            }
        };
        if checked.is_ok() {
            record.cuda_unverified = false;
        }
        if record != before {
            let path = self.folder(&build.server).join("install.json");
            lokalbot_core::library::write_atomic(&path, &serde_json::to_vec_pretty(&record)?)?;
        }
        checked
    }

    fn resolve(
        &self,
        allow_download: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(LlamaBackend, InstallRecord, PathBuf)> {
        let _guard = self.lock.lock();
        if self.preference() == "cuda" && (allow_download || self.cuda_ready()) {
            let (record, binary) =
                self.installed_or_fetched(LlamaBackend::Cuda, allow_download, cancel, progress)?;
            *self.active.lock() = Some(LlamaBackend::Cuda);
            return Ok((LlamaBackend::Cuda, record, binary));
        }
        self.resolve_without_cuda(allow_download, cancel, progress)
    }

    fn installed_or_fetched(
        &self,
        backend: LlamaBackend,
        allow_download: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(InstallRecord, PathBuf)> {
        if allow_download {
            self.install(backend, cancel, progress)
        } else {
            self.record(backend).ok_or_else(|| {
                AiError::Unavailable("The local model runtime isn't installed yet. Download it under Settings → Models.".into()).into()
            })
        }
    }

    fn install_for_built_in_models(
        &self,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<()> {
        let _guard = self.lock.lock();
        if self.automatic()
            && self
                .remembered_choice()
                .is_some_and(|choice| choice.backend == LlamaBackend::Cpu)
        {
            self.install(LlamaBackend::Cpu, cancel, progress)?;
            self.save_choice(LlamaBackend::Cpu, None);
            *self.active.lock() = Some(LlamaBackend::Cpu);
            return Ok(());
        }
        self.resolve_without_cuda(true, cancel, progress)
            .map(|_| ())
    }

    fn resolve_without_cuda(
        &self,
        allow_download: bool,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<(LlamaBackend, InstallRecord, PathBuf)> {
        let preference = self.preference();
        let active = *self.active.lock();
        if let Some(active) = active
            && active != LlamaBackend::Cuda
            && self.accepts_backend(active)
        {
            let (record, binary) =
                self.installed_or_fetched(active, allow_download, cancel, progress)?;
            return Ok((active, record, binary));
        }
        if let Some(explicit) = match preference.as_str() {
            "cpu" => Some(LlamaBackend::Cpu),
            "vulkan" => Some(LlamaBackend::Vulkan),
            _ => None,
        } {
            let (record, binary) =
                self.installed_or_fetched(explicit, allow_download, cancel, progress)?;
            *self.active.lock() = Some(explicit);
            return Ok((explicit, record, binary));
        }
        if let Some(choice) = self.saved_choice()
            && choice.backend != LlamaBackend::Cuda
            && let Some((record, binary)) = self.record(choice.backend)
        {
            *self.active.lock() = Some(choice.backend);
            return Ok((choice.backend, record, binary));
        }
        if !self.vulkan_loader_available() {
            let (record, binary) =
                self.installed_or_fetched(LlamaBackend::Cpu, allow_download, cancel, progress)?;
            *self.active.lock() = Some(LlamaBackend::Cpu);
            return Ok((LlamaBackend::Cpu, record, binary));
        }
        let vulkan = if allow_download {
            match self.install(LlamaBackend::Vulkan, cancel, progress) {
                Ok(installed) => Some(installed),
                Err(error) if crate::error::is_cancelled(&error) => return Err(error),
                Err(error) if is_missing_vulkan_library(&error) => {
                    log::warn!(
                        "llama.cpp Vulkan runtime could not load its Vulkan library ({error:#}); using the CPU build"
                    );
                    let (record, binary) = self.install(LlamaBackend::Cpu, cancel, progress)?;
                    self.save_choice(LlamaBackend::Cpu, None);
                    *self.active.lock() = Some(LlamaBackend::Cpu);
                    return Ok((LlamaBackend::Cpu, record, binary));
                }
                Err(error) => {
                    log::warn!("llama.cpp Vulkan runtime install failed: {error:#}");
                    return Err(error);
                }
            }
        } else {
            self.record(LlamaBackend::Vulkan)
        };
        check_cancelled(cancel)?;
        let Some((record, binary)) = vulkan else {
            let (record, binary) =
                self.installed_or_fetched(LlamaBackend::Cpu, false, cancel, progress)?;
            return Ok((LlamaBackend::Cpu, record, binary));
        };
        match self.probe_vulkan_device(&binary) {
            GpuProbe::Found(device) => {
                log::info!("llama.cpp: using Vulkan on {}", device.name);
                self.save_choice(LlamaBackend::Vulkan, Some(device.name));
                *self.active.lock() = Some(LlamaBackend::Vulkan);
                self.remove_unused_cpu_build(cancel);
                Ok((LlamaBackend::Vulkan, record, binary))
            }
            GpuProbe::Unavailable(reason) => {
                log::warn!("llama.cpp Vulkan device detection failed: {reason}");
                log::info!("llama.cpp: no Vulkan GPU found; using the CPU build");
                self.save_choice(LlamaBackend::Cpu, None);
                if let Some(asset) = asset(LlamaBackend::Vulkan) {
                    let _ = remove_dir_retrying(&self.folder(asset), cancel);
                }
                let (record, binary) =
                    self.installed_or_fetched(LlamaBackend::Cpu, allow_download, cancel, progress)?;
                *self.active.lock() = Some(LlamaBackend::Cpu);
                Ok((LlamaBackend::Cpu, record, binary))
            }
            GpuProbe::Transient(reason) => {
                log::warn!("llama.cpp Vulkan device check failed: {reason}");
                Err(anyhow!(reason))
            }
        }
    }

    fn fall_back_to_cpu(&self) {
        *self.active.lock() = Some(LlamaBackend::Cpu);
        self.save_choice(LlamaBackend::Cpu, None);
    }
}

struct CompletedArchive(PathBuf);

impl Drop for CompletedArchive {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
        let _ = std::fs::remove_file(download::sidecar_path(&self.0));
    }
}

fn find_file(dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut folders = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            folders.push(path);
        } else if path.file_name().is_some_and(|n| n == name) {
            return Some(path);
        }
    }
    if depth == 0 {
        return None;
    }
    folders.sort();
    folders
        .into_iter()
        .find_map(|folder| find_file(&folder, name, depth - 1))
}

fn server_command(binary: &Path) -> Command {
    let mut command = Command::new(binary);
    if let Some(dir) = binary.parent() {
        #[cfg(windows)]
        if let Some(bundled) = bundled_vc_runtime() {
            deploy_vc_runtime(&bundled, dir);
        }
        command.current_dir(dir);
        let extra = if cuda::is_runtime_dir(dir) {
            cuda::library_dirs()
        } else {
            Vec::new()
        };
        configure_library_path(&mut command, dir, extra);
    }
    command
}

fn configure_library_path(command: &mut Command, server_dir: &Path, extra: Vec<PathBuf>) {
    #[cfg(windows)]
    let key = "PATH";
    #[cfg(not(windows))]
    let key = "LD_LIBRARY_PATH";
    let mut paths = vec![server_dir.to_path_buf()];
    paths.extend(extra);
    if let Some(existing) = std::env::var_os(key) {
        paths.extend(std::env::split_paths(&existing).filter(|p| !p.as_os_str().is_empty()));
    }
    if let Ok(value) = std::env::join_paths(paths) {
        command.env(key, value);
    }
}

#[cfg(windows)]
fn bundled_vc_runtime() -> Option<PathBuf> {
    let dir = std::env::current_exe().ok()?.parent()?.join(VC_RUNTIME_DIR);
    dir.is_dir().then_some(dir)
}

#[cfg(any(windows, test))]
fn deploy_vc_runtime(bundled: &Path, server_dir: &Path) {
    for name in VC_RUNTIME_DLLS {
        let Ok(bytes) = std::fs::read(bundled.join(name)) else {
            continue;
        };
        let target = server_dir.join(name);
        if std::fs::read(&target).is_ok_and(|current| current == bytes) {
            continue;
        }
        let staged = server_dir.join(format!("{name}.new"));
        let placed =
            std::fs::write(&staged, &bytes).and_then(|()| std::fs::rename(&staged, &target));
        if let Err(err) = placed {
            let _ = std::fs::remove_file(&staged);
            log::info!("llama.cpp: kept the current {name} beside llama-server: {err}");
        }
    }
}

fn system32() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("System32")
}

fn vc_runtime_found(server_dir: &Path) -> bool {
    cfg!(not(windows))
        || VC_RUNTIME_DLLS
            .iter()
            .all(|name| server_dir.join(name).is_file() || system32().join(name).is_file())
}

fn missing_library(code: Option<i32>, output: &str, vc_runtime_found: bool) -> Option<String> {
    if code == Some(STATUS_DLL_NOT_FOUND) {
        return Some(if vc_runtime_found {
            "Windows could not find a DLL that llama-server needs (error 0xC0000135). Delete the llama.cpp runtime under Settings → Models and download it again.".into()
        } else {
            format!(
                "llama-server needs the Microsoft Visual C++ Redistributable (x64), which isn't installed. Install it from {VC_REDIST_URL}, then try again."
            )
        });
    }
    let library = output
        .lines()
        .find_map(|line| {
            let (_, rest) = line.split_once("error while loading shared libraries: ")?;
            Some(rest.split_once(':').map_or(rest, |(name, _)| name).trim())
        })
        .filter(|name| !name.is_empty())?;
    let packages = match library {
        "libgomp.so.1" => " (libgomp1 on Debian, Ubuntu and openSUSE; libgomp on Fedora and Arch)",
        "libvulkan.so.1" => {
            " (libvulkan1 on Debian and Ubuntu, vulkan-loader on Fedora, vulkan-icd-loader on Arch)"
        }
        _ => "",
    };
    Some(format!(
        "llama-server needs {library}, which isn't installed. Install the package that provides it{packages}, then try again."
    ))
}

fn missing_library_for(binary: &Path, code: Option<i32>, output: &str) -> Option<String> {
    missing_library(code, output, binary.parent().is_some_and(vc_runtime_found))
}

fn is_missing_vulkan_library(error: &anyhow::Error) -> bool {
    format!("{error:#}").contains("libvulkan.so.1")
}

fn transient_exec_busy(error: &std::io::Error) -> bool {
    #[cfg(unix)]
    {
        error.raw_os_error() == Some(libc::ETXTBSY)
    }
    #[cfg(windows)]
    {
        matches!(error.raw_os_error(), Some(5 | 32))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = error;
        false
    }
}

fn transient_fs_busy(error: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        matches!(error.raw_os_error(), Some(5 | 32 | 145))
    }
    #[cfg(not(windows))]
    {
        let _ = error;
        false
    }
}

fn retry_io<T>(
    is_transient: impl Fn(&std::io::Error) -> bool,
    cancel: Option<&AtomicBool>,
    max_wait: Duration,
    initial_delay: Duration,
    max_delay: Duration,
    mut op: impl FnMut() -> std::io::Result<T>,
) -> Result<T> {
    let started = Instant::now();
    let mut delay = initial_delay;
    loop {
        if let Some(cancel) = cancel {
            check_cancelled(cancel)?;
        }
        match op() {
            Ok(value) => return Ok(value),
            Err(error) if is_transient(&error) && started.elapsed() < max_wait => {
                std::thread::sleep(delay);
                delay = delay.saturating_mul(2).min(max_delay);
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn rename_retrying(from: &Path, to: &Path, cancel: &AtomicBool) -> Result<()> {
    retry_io(
        transient_fs_busy,
        Some(cancel),
        Duration::from_secs(10),
        Duration::from_millis(50),
        Duration::from_millis(500),
        || std::fs::rename(from, to),
    )
}

fn remove_dir_retrying(path: &Path, cancel: &AtomicBool) -> Result<()> {
    retry_io(
        transient_fs_busy,
        Some(cancel),
        Duration::from_secs(10),
        Duration::from_millis(50),
        Duration::from_millis(500),
        || match std::fs::remove_dir_all(path) {
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        },
    )
}

fn run_server_capture(
    binary: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<process::Captured> {
    retry_io(
        transient_exec_busy,
        None,
        Duration::from_secs(5),
        Duration::from_millis(25),
        Duration::from_millis(250),
        || {
            let mut command = server_command(binary);
            command.args(args);
            process::run_capture(command, timeout)
        },
    )
}

fn check_loads(binary: &Path) -> Result<()> {
    let out = run_server_capture(binary, &["--version"], Duration::from_secs(20))?;
    let output = format!("{}\n{}", out.stdout, out.stderr);
    match missing_library_for(binary, out.status.and_then(|s| s.code()), &output) {
        Some(message) => Err(AiError::ServerStart(message).into()),
        None => Ok(()),
    }
}

fn probe_capabilities(binary: &Path) -> (String, Vec<String>) {
    let version = run_server_capture(binary, &["--version"], Duration::from_secs(20))
        .map(|out| {
            format!("{}\n{}", out.stdout, out.stderr)
                .lines()
                .find(|l| l.contains("version"))
                .unwrap_or_default()
                .trim()
                .to_string()
        })
        .unwrap_or_default();
    let help = run_server_capture(binary, &["--help"], Duration::from_secs(20))
        .map(|out| format!("{}\n{}", out.stdout, out.stderr))
        .unwrap_or_default();
    (version, supported_flags(&help))
}

fn supported_flags(help: &str) -> Vec<String> {
    CONDITIONAL_FLAGS
        .iter()
        .filter(|flag| {
            help.match_indices(*flag).any(|(at, _)| {
                let before = help[..at].chars().next_back();
                let after = help[at + flag.len()..].chars().next();
                before.is_none_or(|c| c.is_whitespace() || c == ',')
                    && after.is_none_or(|c| c.is_whitespace() || c == ',' || c == '=')
            })
        })
        .map(|f| f.to_string())
        .collect()
}

fn vulkan_loader_present() -> bool {
    #[cfg(windows)]
    {
        system32().join("vulkan-1.dll").is_file()
    }
    #[cfg(not(windows))]
    {
        [
            "/usr/lib/x86_64-linux-gnu/libvulkan.so.1",
            "/lib/x86_64-linux-gnu/libvulkan.so.1",
            "/usr/lib64/libvulkan.so.1",
            "/usr/lib/libvulkan.so.1",
            "/usr/local/lib/libvulkan.so.1",
        ]
        .iter()
        .any(|p| Path::new(p).exists())
    }
}

#[derive(Clone, Debug, PartialEq)]
struct GpuDevice {
    id: String,
    name: String,
}

impl GpuDevice {
    fn total_vram_mib(&self) -> Option<u64> {
        parse_vram_mib(&self.name).map(|(total, _)| total)
    }
}

enum GpuProbe {
    Found(GpuDevice),
    Unavailable(String),
    Transient(String),
}

fn probe_gpu_status(binary: &Path, backend: LlamaBackend) -> GpuProbe {
    let out = match run_server_capture(binary, &["--list-devices"], Duration::from_secs(30)) {
        Ok(out) => out,
        Err(error) => {
            return GpuProbe::Transient(format!(
                "{} device detection could not start: {error:#}",
                backend.label()
            ));
        }
    };
    let Some(status) = out.status else {
        return GpuProbe::Transient(format!(
            "{} device detection timed out: {}",
            backend.label(),
            out.stderr.chars().take(1000).collect::<String>()
        ));
    };
    let output = format!("{}\n{}", out.stdout, out.stderr);
    if !status.success() {
        if let Some(message) = missing_library_for(binary, status.code(), &output) {
            return if backend == LlamaBackend::Vulkan && message.contains("libvulkan.so.1") {
                GpuProbe::Unavailable(message)
            } else {
                GpuProbe::Transient(message)
            };
        }
        return GpuProbe::Transient(format!(
            "{} device detection failed: {}",
            backend.label(),
            out.stderr.chars().take(1000).collect::<String>()
        ));
    }
    match parse_gpu_devices(&output, backend).into_iter().next() {
        Some(device) => GpuProbe::Found(device),
        None => GpuProbe::Unavailable(format!(
            "llama.cpp reported no usable {} GPU. Choose another backend or check the GPU driver. {}",
            backend.label(),
            out.stderr.chars().take(1000).collect::<String>()
        )),
    }
}

fn probe_gpu(binary: &Path, backend: LlamaBackend) -> Result<GpuDevice> {
    match probe_gpu_status(binary, backend) {
        GpuProbe::Found(device) => Ok(device),
        GpuProbe::Unavailable(reason) | GpuProbe::Transient(reason) => Err(anyhow!(reason)),
    }
}

fn parse_gpu_devices(output: &str, backend: LlamaBackend) -> Vec<GpuDevice> {
    output
        .lines()
        .map(str::trim)
        .filter_map(|line| {
            let (name, rest) = line.split_once(':')?;
            let suffix = name.strip_prefix(backend.label())?;
            let is_device = backend.is_gpu()
                && !suffix.is_empty()
                && suffix.chars().all(|c| c.is_ascii_digit());
            let lower = rest.to_ascii_lowercase();
            let software = ["llvmpipe", "lavapipe", "swiftshader", "software rasterizer"]
                .iter()
                .any(|s| lower.contains(s));
            (is_device && !software).then(|| GpuDevice {
                id: name.into(),
                name: rest.trim().into(),
            })
        })
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ServerMarker {
    pub pid: u32,
    pub port: u16,
    pub binary_path: String,
    pub model_path: String,
    pub context_tokens: u32,
    #[serde(default)]
    pub extra_args: Vec<String>,
    pub authentication_token: String,
    #[serde(rename = "ownerPID")]
    pub owner_pid: Option<u32>,
    #[serde(default)]
    pub gpu_offloaded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_vram_mib: Option<u64>,
}

impl ServerMarker {
    fn matches_cuda_launch(
        &self,
        role: Role,
        flags: &[String],
        model_id: &str,
        base_args: &[String],
    ) -> bool {
        if !self.gpu_offloaded
            || (role == Role::Main
                && moe_profile(model_id).is_some()
                && self.total_vram_mib.is_none())
        {
            return false;
        }
        let Some(device) = self
            .extra_args
            .windows(2)
            .find(|pair| pair[0] == "--device" && valid_cuda_device_id(&pair[1]))
        else {
            return false;
        };
        let mut expected = base_args.to_vec();
        expected.extend(role.moe_cache_args(
            flags,
            LlamaBackend::Cuda,
            model_id,
            self.total_vram_mib,
        ));
        expected.extend(cuda_launch_args(&device[1]));
        self.extra_args == expected
    }
}

pub fn marker_path(paths: &LibraryPaths, port: u16) -> PathBuf {
    paths.root().join(format!("llama-server-{port}.json"))
}

fn launch_token_file_path(paths: &LibraryPaths, port: u16) -> PathBuf {
    paths.root().join(format!(
        "llama-server-{port}-{}-{}.token",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ))
}

fn token_file_owner(file_name: &str, port: u16) -> Option<u32> {
    file_name
        .strip_prefix(&format!("llama-server-{port}-"))?
        .strip_suffix(".token")?
        .split_once('-')?
        .0
        .parse()
        .ok()
}

fn remove_stale_token_files(paths: &LibraryPaths, port: u16) {
    let Ok(entries) = std::fs::read_dir(paths.root()) else {
        return;
    };
    let me = std::process::id();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(owner) = name.to_str().and_then(|name| token_file_owner(name, port)) else {
            continue;
        };
        if owner != me && !process::pid_alive(owner) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

struct TokenFileGuard(PathBuf);

impl Drop for TokenFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn llama_server_args(
    model_path: &Path,
    port: u16,
    context: u32,
    flags: &[String],
    token_file: &Path,
    extra_args: &[String],
) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "-m".into(),
        model_path.to_string_lossy().into_owned(),
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        port.to_string(),
        "-c".into(),
        context.to_string(),
    ];
    if !extra_args.iter().any(|arg| arg == "-ngl") {
        args.extend(["-ngl".into(), "99".into()]);
    }
    if flags.iter().any(|f| f == "--jinja") || flags.is_empty() {
        args.push("--jinja".into());
    }
    if flags.iter().any(|f| f == "--no-ui") {
        args.push("--no-ui".into());
    } else if flags.iter().any(|f| f == "--no-webui") {
        args.push("--no-webui".into());
    }
    args.extend([
        "--api-key-file".into(),
        token_file.to_string_lossy().into_owned(),
    ]);
    args.extend(extra_args.iter().cloned());
    args
}

pub fn read_marker(paths: &LibraryPaths, port: u16) -> Option<ServerMarker> {
    serde_json::from_slice(&std::fs::read(marker_path(paths, port)).ok()?).ok()
}

fn write_marker(paths: &LibraryPaths, marker: &ServerMarker) {
    let path = marker_path(paths, marker.port);
    let bytes = match serde_json::to_vec_pretty(marker) {
        Ok(bytes) => bytes,
        Err(err) => {
            log::warn!(
                "llama-server: could not encode helper marker for port {}: {err}",
                marker.port
            );
            return;
        }
    };
    if let Err(err) = lokalbot_core::access::write_secret_atomic(&path, &bytes) {
        log::warn!(
            "llama-server: could not record helper marker for port {}: {err}",
            marker.port
        );
    }
}

fn remove_marker_if(paths: &LibraryPaths, port: u16, pid: u32) {
    if read_marker(paths, port).is_some_and(|m| m.pid == pid) {
        let _ = std::fs::remove_file(marker_path(paths, port));
    }
}

fn new_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

#[derive(Default)]
struct OutputTail {
    lines: Vec<String>,
    ready: bool,
    finished: bool,
    gpu_offloaded: bool,
}

const TAIL_LINES: usize = 12;
const TAIL_LINE_CHARS: usize = 300;
const CRASH_MARKERS: [&str; 8] = [
    "ggml_assert",
    "ggml_vulkan",
    "out of memory",
    "insufficient memory",
    "failed to allocate",
    "terminating",
    "abort",
    "segmentation fault",
];

impl OutputTail {
    fn keep(&mut self, raw: &str) {
        if !self.ready && confirms_gpu_offload(raw) {
            self.gpu_offloaded = true;
        }
        let mut line = raw.trim();
        if let Some((stamp, rest)) = line.split_once(' ')
            && !stamp.is_empty()
            && stamp.chars().all(|c| c.is_ascii_digit() || c == '.')
            && rest.len() > 2
            && rest.as_bytes()[0].is_ascii_uppercase()
            && rest.as_bytes()[1] == b' '
        {
            line = rest[2..].trim();
        }
        if line.is_empty() {
            return;
        }
        if self.ready {
            let lower = line.to_lowercase();
            if !CRASH_MARKERS.iter().any(|m| lower.contains(m)) || lower.contains("last read") {
                return;
            }
        }
        self.lines
            .push(line.chars().take(TAIL_LINE_CHARS).collect());
        if self.lines.len() > TAIL_LINES {
            let excess = self.lines.len() - TAIL_LINES;
            self.lines.drain(..excess);
        }
    }

    fn reason(&self) -> Option<String> {
        self.lines
            .iter()
            .find(|l| {
                let lower = l.to_lowercase();
                ["error", "failed", "ggml_assert"]
                    .iter()
                    .any(|k| lower.contains(k))
            })
            .or_else(|| self.lines.last())
            .cloned()
    }
}

fn confirms_gpu_offload(line: &str) -> bool {
    line.split_once("offloaded ")
        .and_then(|(_, rest)| rest.split_once('/'))
        .is_some_and(|(count, rest)| {
            count.trim().parse::<u32>().is_ok_and(|n| n > 0) && rest.contains(" layers to GPU")
        })
}

struct Running {
    pid: u32,
    child: Option<Child>,
    borrowed: bool,
    model_path: PathBuf,
    projector_path: Option<PathBuf>,
    model_id: String,
    binary: PathBuf,
    token: String,
    tail: Arc<Mutex<OutputTail>>,
    backend: LlamaBackend,
    unified: bool,
    tool_calling: bool,
}

enum Phase {
    Stopped,
    Starting,
    Stopping,
    Running(Box<Running>),
}

struct StoppingGuard<'a>(&'a ServerInner);

impl Drop for StoppingGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock();
        if matches!(state.phase, Phase::Stopping) {
            state.phase = Phase::Stopped;
        }
        drop(state);
        self.0.changed.notify_all();
    }
}

struct ServerState {
    phase: Phase,
    leases: usize,
    held_open: usize,
    idle_since: Option<Instant>,
    desired: Option<(String, PathBuf, Option<PathBuf>)>,
}

#[derive(Debug, thiserror::Error)]
#[error("lokalbot-inferd failed to start")]
struct UnifiedStartupFailure;

#[derive(Debug, thiserror::Error)]
#[error("llama-server failed to start with optional draft {}", .0.display())]
struct OptionalDraftStartupFailure(PathBuf);

struct UnifiedFailure {
    backend: LlamaBackend,
    model_path: PathBuf,
    retry_at: Instant,
}

impl UnifiedFailure {
    const COOLDOWN: Duration = Duration::from_secs(3_600);

    fn new(backend: LlamaBackend, model_path: &Path) -> Self {
        Self {
            backend,
            model_path: model_path.to_owned(),
            retry_at: Instant::now() + Self::COOLDOWN,
        }
    }

    fn matches(&self, backend: LlamaBackend, model_path: &Path) -> bool {
        self.backend == backend && self.model_path == model_path
    }
}

struct ServerInner {
    role: Role,
    port: u16,
    token: String,
    installer: Arc<Installer>,
    state: Mutex<ServerState>,
    failed_unified: Mutex<Option<UnifiedFailure>>,
    disabled_optional_drafts: Mutex<std::collections::HashSet<PathBuf>>,
    #[cfg(test)]
    draft_override: Mutex<Option<(PathBuf, bool)>>,
    changed: Condvar,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerStatus {
    pub role: Role,
    pub port: u16,
    pub running: bool,
    pub model_id: Option<String>,
    pub leases: usize,
    pub pid: Option<u32>,
    pub backend: Option<LlamaBackend>,
    pub unified: bool,
    pub unified_fallback: bool,
}

#[derive(Clone)]
pub struct LlamaServer {
    inner: Arc<ServerInner>,
}

pub struct Lease {
    server: Arc<ServerInner>,
    port: u16,
    token: String,
    model_id: String,
    model_path: PathBuf,
    backend: LlamaBackend,
    pub(crate) unified: bool,
    held_open: bool,
}

impl Lease {
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    pub fn root_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    pub fn model_path(&self) -> &Path {
        &self.model_path
    }

    pub fn backend(&self) -> LlamaBackend {
        self.backend
    }

    pub fn mark_unreachable(&self) {
        let mut state = self.server.state.lock();
        let dead = match &mut state.phase {
            Phase::Running(running) => {
                let exited = match running.child.as_mut() {
                    Some(child) => !matches!(child.try_wait(), Ok(None)),
                    None => !process::pid_alive(running.pid),
                };
                exited || !health(self.port, &running.token)
            }
            _ => false,
        };
        if !dead {
            return;
        }
        log::warn!(
            "llama-server {} stopped answering; it will be restarted",
            self.server.role.label()
        );
        let phase = std::mem::replace(&mut state.phase, Phase::Stopped);
        if let Phase::Running(running) = &phase {
            self.server.note_unexpected_stop(running);
        }
        drop(state);
        if let Phase::Running(running) = phase {
            self.server.stop_running(*running);
        }
        self.server.changed.notify_all();
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut state = self.server.state.lock();
        state.leases = state.leases.saturating_sub(1);
        if self.held_open {
            state.held_open = state.held_open.saturating_sub(1);
        }
        if state.leases == 0 {
            state.idle_since = Some(Instant::now());
        }
        drop(state);
        self.server.changed.notify_all();
    }
}

fn health(port: u16, token: &str) -> bool {
    let agent = crate::http::agent("http://127.0.0.1", Duration::from_secs(2));
    crate::http::get(
        &agent,
        &format!("http://127.0.0.1:{port}/health"),
        Some(token),
    )
    .is_ok_and(|r| r.status == 200)
}

impl LlamaServer {
    pub fn role(&self) -> Role {
        self.inner.role
    }

    pub fn port(&self) -> u16 {
        self.inner.port
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.inner.port)
    }

    pub fn set_model(&self, entry: &ModelEntry) {
        let path = catalog::model_path(&self.inner.installer.paths, entry);
        self.inner.state.lock().desired = Some((entry.id.to_string(), path, None));
    }

    pub fn lease(&self) -> Result<Lease> {
        let desired = {
            let state = self.inner.state.lock();
            match &state.phase {
                Phase::Running(running) => Some((
                    running.model_id.clone(),
                    running.model_path.clone(),
                    running.projector_path.clone(),
                )),
                _ => state.desired.clone(),
            }
        };
        let (id, path, projector) = desired.ok_or(AiError::NoModel)?;
        self.inner
            .lease_path(&id, &path, projector.as_deref(), false, false)
    }

    pub fn lease_model(&self, entry: &ModelEntry) -> Result<Lease> {
        self.lease_entry(entry, false, false)
    }

    pub fn lease_model_for_task(&self, entry: &ModelEntry) -> Result<Lease> {
        self.lease_entry(entry, true, true)
    }

    pub fn lease_model_for_agent(&self, entry: &ModelEntry) -> Result<Lease> {
        self.lease_entry(entry, false, true)
    }

    pub fn lease_files(
        &self,
        model_id: &str,
        model_path: &Path,
        projector_path: Option<&Path>,
    ) -> Result<Lease> {
        self.inner.state.lock().desired = Some((
            model_id.to_string(),
            model_path.to_path_buf(),
            projector_path.map(Path::to_path_buf),
        ));
        self.inner
            .lease_path(model_id, model_path, projector_path, false, false)
    }

    fn lease_entry(
        &self,
        entry: &ModelEntry,
        held_open: bool,
        require_tool_calling: bool,
    ) -> Result<Lease> {
        let paths = &self.inner.installer.paths;
        if !catalog::verify_downloaded(paths, entry)? {
            return Err(AiError::ModelMissing(entry.display_name.into()).into());
        }
        let path = catalog::model_path(paths, entry);
        self.inner.state.lock().desired = Some((entry.id.to_string(), path.clone(), None));
        self.inner
            .lease_path(entry.id, &path, None, held_open, require_tool_calling)
    }

    pub fn stop(&self) {
        let phase = std::mem::replace(&mut self.inner.state.lock().phase, Phase::Stopped);
        if let Phase::Running(running) = phase {
            self.inner.stop_running(*running);
        }
        self.inner.changed.notify_all();
    }

    pub fn stop_if_loaded(&self, model_id: &str) {
        let phase = {
            let mut state = self.inner.state.lock();
            let projector_match =
                model_id == catalog::PROJECTOR_ID && self.inner.role == Role::MediaEmbedder;
            if state
                .desired
                .as_ref()
                .is_some_and(|(id, _, _)| id == model_id)
                || projector_match
            {
                state.desired = None;
            }
            let running_matches = matches!(
                &state.phase,
                Phase::Running(running) if running.model_id == model_id || projector_match
            );
            if !running_matches {
                self.inner.disabled_optional_drafts.lock().clear();
                return;
            }
            self.inner.disabled_optional_drafts.lock().clear();
            std::mem::replace(&mut state.phase, Phase::Stopped)
        };
        if let Phase::Running(running) = phase {
            self.inner.stop_running(*running);
        }
        self.inner.changed.notify_all();
    }

    pub fn stop_if_idle(&self) -> bool {
        let running = {
            let mut state = self.inner.state.lock();
            if state.leases > 0 || !matches!(state.phase, Phase::Running(_)) {
                return false;
            }
            state.idle_since = None;
            match std::mem::replace(&mut state.phase, Phase::Stopping) {
                Phase::Running(running) => running,
                _ => unreachable!(),
            }
        };
        let _guard = StoppingGuard(&self.inner);
        self.inner.stop_running(*running);
        true
    }

    pub fn status(&self) -> ServerStatus {
        let state = self.inner.state.lock();
        let running = match &state.phase {
            Phase::Running(r) => Some(r),
            _ => None,
        };
        ServerStatus {
            role: self.inner.role,
            port: self.inner.port,
            running: running.is_some(),
            model_id: running.map(|r| r.model_id.clone()),
            leases: state.leases,
            pid: running.map(|r| r.pid),
            backend: running.map(|r| r.backend),
            unified: running.is_some_and(|r| r.unified),
            unified_fallback: running
                .is_some_and(|r| !r.unified && self.inner.using_fallback(r.backend, &r.model_path)),
        }
    }
}

impl ServerInner {
    fn using_fallback(&self, backend: LlamaBackend, model_path: &Path) -> bool {
        self.failed_unified
            .lock()
            .as_ref()
            .is_some_and(|failure| failure.matches(backend, model_path))
    }

    fn prefer_unified_on_launch(
        &self,
        backend: LlamaBackend,
        model_path: &Path,
        now: Instant,
    ) -> bool {
        let mut failed = self.failed_unified.lock();
        if failed
            .as_ref()
            .is_some_and(|failure| failure.matches(backend, model_path) && now < failure.retry_at)
        {
            return false;
        }
        *failed = None;
        true
    }

    fn note_unexpected_stop(&self, running: &Running) {
        *self.failed_unified.lock() = running
            .unified
            .then(|| UnifiedFailure::new(running.backend, &running.model_path));
    }

    fn runtime_matches(&self, running: &Running, require_tool_calling: bool) -> bool {
        if require_tool_calling {
            return !running.unified;
        }
        let prefer_unified =
            self.expects_unified_for_backend(running.backend, running.projector_path.as_deref());
        running.unified == prefer_unified
            || (!running.unified && self.using_fallback(running.backend, &running.model_path))
    }

    fn expects_unified_for_backend(
        &self,
        backend: LlamaBackend,
        projector_path: Option<&Path>,
    ) -> bool {
        if projector_path.is_some()
            || inferd::cli_role_name(self.role).is_none()
            || !inferd::unified_enabled_with_setting(self.installer.unified_setting_enabled())
            || inferd::find_inferd_binary(&self.installer.paths).is_none()
        {
            return false;
        }
        self.installer
            .record(backend)
            .and_then(|(_, binary)| binary.parent().map(Path::to_path_buf))
            .is_some_and(|dir| inferd::find_libllama_in_dir(&dir).is_some())
    }

    fn lease_path(
        self: &Arc<Self>,
        model_id: &str,
        model_path: &Path,
        projector_path: Option<&Path>,
        held_open: bool,
        require_tool_calling: bool,
    ) -> Result<Lease> {
        self.lease_with_runtime(
            model_id,
            model_path,
            projector_path,
            held_open,
            self.role.downloads_runtime(),
            require_tool_calling,
        )
    }

    fn lease_with_runtime(
        self: &Arc<Self>,
        model_id: &str,
        model_path: &Path,
        projector_path: Option<&Path>,
        held_open: bool,
        allow_download: bool,
        require_tool_calling: bool,
    ) -> Result<Lease> {
        enum Next {
            Lease,
            Forget,
            Wait,
            Held(String),
            Start,
        }
        let mut state = self.state.lock();
        loop {
            let busy = state.leases > 0;
            let task_open = state.held_open > 0;
            let next = match &mut state.phase {
                Phase::Running(running)
                    if running.model_path == model_path
                        && running.projector_path.as_deref() == projector_path
                        && !(require_tool_calling && running.unified)
                        && (task_open
                            || (self.installer.accepts_backend(running.backend)
                                && self.runtime_matches(running, require_tool_calling))) =>
                {
                    let alive = match running.child.as_mut() {
                        Some(child) => matches!(child.try_wait(), Ok(None)),
                        None => process::pid_alive(running.pid),
                    };
                    if alive { Next::Lease } else { Next::Forget }
                }
                Phase::Starting | Phase::Stopping => Next::Wait,
                Phase::Running(running) if task_open => Next::Held(running.model_id.clone()),
                Phase::Running(_) if busy => Next::Wait,
                _ => Next::Start,
            };
            match next {
                Next::Lease => {
                    state.leases += 1;
                    state.held_open += usize::from(held_open);
                    state.idle_since = None;
                    let Phase::Running(running) = &mut state.phase else {
                        unreachable!()
                    };
                    if require_tool_calling {
                        running.tool_calling = true;
                    }
                    return Ok(Lease {
                        server: self.clone(),
                        port: self.port,
                        token: running.token.clone(),
                        model_id: running.model_id.clone(),
                        model_path: running.model_path.clone(),
                        backend: running.backend,
                        unified: running.unified,
                        held_open,
                    });
                }
                Next::Held(model_id) => {
                    let held = catalog::entry(&model_id)
                        .map_or(model_id.as_str(), |entry| entry.display_name)
                        .to_string();
                    return Err(AiError::ModelHeld { held }.into());
                }
                Next::Forget => {
                    log::warn!("llama-server {} exited; restarting", self.role.label());
                    if let Phase::Running(running) =
                        std::mem::replace(&mut state.phase, Phase::Stopped)
                    {
                        self.note_unexpected_stop(&running);
                        remove_marker_if(&self.installer.paths, self.port, running.pid);
                    }
                }
                Next::Wait => {
                    self.changed.wait_for(&mut state, Duration::from_secs(1));
                }
                Next::Start => {
                    let previous = std::mem::replace(&mut state.phase, Phase::Starting);
                    drop(state);
                    if let Phase::Running(running) = previous {
                        self.stop_running(*running);
                    }
                    let started = self.start(
                        model_id,
                        model_path,
                        projector_path,
                        allow_download,
                        require_tool_calling,
                    );
                    state = self.state.lock();
                    let result = match started {
                        Ok(running) => {
                            state.leases += 1;
                            state.held_open += usize::from(held_open);
                            state.idle_since = None;
                            let lease = Lease {
                                server: self.clone(),
                                port: self.port,
                                token: running.token.clone(),
                                model_id: running.model_id.clone(),
                                model_path: running.model_path.clone(),
                                backend: running.backend,
                                unified: running.unified,
                                held_open,
                            };
                            state.phase = Phase::Running(Box::new(running));
                            Ok(lease)
                        }
                        Err(err) => {
                            state.phase = Phase::Stopped;
                            Err(err)
                        }
                    };
                    drop(state);
                    self.changed.notify_all();
                    return result;
                }
            }
        }
    }

    fn start(
        &self,
        model_id: &str,
        model_path: &Path,
        projector_path: Option<&Path>,
        allow_download: bool,
        require_tool_calling: bool,
    ) -> Result<Running> {
        let installer = &self.installer;
        let never = AtomicBool::new(false);
        let allow_download = allow_download && installer.preference() != "cuda";
        let (backend, record, binary) =
            installer.resolve(allow_download, &never, &mut |_, _| {})?;
        match self.launch(
            model_id,
            model_path,
            projector_path,
            backend,
            &record,
            &binary,
            require_tool_calling,
        ) {
            Ok(running) => Ok(running),
            Err(err)
                if backend == LlamaBackend::Vulkan
                    && installer.automatic()
                    && should_fall_back_to_cpu_after_launch(&err) =>
            {
                log::warn!(
                    "llama-server {} failed on Vulkan ({err:#}); trying the CPU build",
                    self.role.label()
                );
                let (cpu_record, cpu_binary) = {
                    let _guard = installer.lock.lock();
                    installer.installed_or_fetched(
                        LlamaBackend::Cpu,
                        allow_download,
                        &never,
                        &mut |_, _| {},
                    )?
                };
                let running = self.launch(
                    model_id,
                    model_path,
                    projector_path,
                    LlamaBackend::Cpu,
                    &cpu_record,
                    &cpu_binary,
                    require_tool_calling,
                )?;
                installer.fall_back_to_cpu();
                Ok(running)
            }
            Err(err) => {
                if backend == LlamaBackend::Cuda {
                    installer.launch_failed(&binary);
                }
                Err(err)
            }
        }
    }

    fn resolve_draft(&self, model_path: &Path, model_id: &str) -> Option<(PathBuf, bool)> {
        if self.role != Role::Main {
            return None;
        }
        #[cfg(test)]
        let resolved = self.draft_override.lock().clone().or_else(|| {
            let path = catalog::draft_model_path(model_path, model_id)?;
            let optional = catalog::is_optional_draft(model_path, model_id, &path);
            Some((path, optional))
        });
        #[cfg(not(test))]
        let resolved = catalog::draft_model_path(model_path, model_id).map(|path| {
            let optional = catalog::is_optional_draft(model_path, model_id, &path);
            (path, optional)
        });
        let (path, optional) = resolved?;
        if optional && self.disabled_optional_drafts.lock().contains(&path) {
            return None;
        }
        Some((path, optional))
    }

    #[allow(clippy::too_many_arguments)]
    fn launch(
        &self,
        model_id: &str,
        model_path: &Path,
        projector_path: Option<&Path>,
        backend: LlamaBackend,
        record: &InstallRecord,
        binary: &Path,
        require_tool_calling: bool,
    ) -> Result<Running> {
        let attempt = |prefer_unified| {
            self.launch_once(
                model_id,
                model_path,
                projector_path,
                backend,
                record,
                binary,
                prefer_unified,
                require_tool_calling,
            )
        };
        let prefer_unified = !require_tool_calling
            && self.prefer_unified_on_launch(backend, model_path, Instant::now());
        let mut result = attempt(prefer_unified);
        if let Err(error) = &result
            && error.is::<UnifiedStartupFailure>()
        {
            log::warn!(
                "lokalbot-inferd {} startup failed, retrying with local llama-server",
                self.role.label()
            );
            *self.failed_unified.lock() = Some(UnifiedFailure::new(backend, model_path));
            result = attempt(false);
        }
        if let Err(error) = &result
            && let Some(failed_draft) = error.downcast_ref::<OptionalDraftStartupFailure>()
        {
            log::warn!(
                "llama-server {} startup failed with optional draft {}, retrying without draft",
                self.role.label(),
                failed_draft.0.display()
            );
            self.disabled_optional_drafts
                .lock()
                .insert(failed_draft.0.clone());
            let retry_unified = !require_tool_calling
                && self.prefer_unified_on_launch(backend, model_path, Instant::now());
            result = attempt(retry_unified);
            if let Err(retry_error) = &result
                && retry_error.is::<UnifiedStartupFailure>()
            {
                log::warn!(
                    "lokalbot-inferd {} startup failed, retrying with local llama-server",
                    self.role.label()
                );
                *self.failed_unified.lock() = Some(UnifiedFailure::new(backend, model_path));
                result = attempt(false);
            }
        }
        if !require_tool_calling && result.is_err() {
            self.failed_unified.lock().take();
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn launch_once(
        &self,
        model_id: &str,
        model_path: &Path,
        projector_path: Option<&Path>,
        backend: LlamaBackend,
        record: &InstallRecord,
        binary: &Path,
        prefer_unified: bool,
        require_tool_calling: bool,
    ) -> Result<Running> {
        let paths = &self.installer.paths;
        let resolved_draft = self.resolve_draft(model_path, model_id);
        let draft_path = resolved_draft.as_ref().map(|(path, _)| path.clone());
        let optional_draft = resolved_draft.and_then(|(path, optional)| optional.then_some(path));
        let mut extra_args = self.role.extra_args(&record.flags, backend);
        extra_args.extend(self.role.model_spec_args_with_draft(
            &record.flags,
            model_id,
            draft_path.as_deref(),
        ));
        let extra_draft_attached = extra_args.iter().any(|arg| arg == "--model-draft");
        let attached_optional_draft = optional_draft.filter(|_| extra_draft_attached);
        let default_projector = (self.role == Role::MediaEmbedder)
            .then(|| catalog::model_path(paths, catalog::projector_entry()));
        if let Some(projector) = projector_path.or(default_projector.as_deref()) {
            extra_args.extend(self.role.projector_args(projector));
        } else if self.role == Role::QwenAsr {
            return Err(AiError::ModelMissing(format!("{model_id} audio encoder")).into());
        }
        let context = self.role.context_tokens_for(backend);
        let draft_supported_by_inferd = catalog::draft_spec_kind(model_id, draft_path.as_deref())
            .is_none_or(catalog::DraftSpecKind::supports_unified_inferd);
        let inferd_binary = if prefer_unified
            && projector_path.is_none()
            && draft_supported_by_inferd
            && inferd::cli_role_name(self.role).is_some()
            && inferd::unified_enabled_with_setting(self.installer.unified_setting_enabled())
            && binary
                .parent()
                .is_some_and(|dir| inferd::find_libllama_in_dir(dir).is_some())
        {
            inferd::find_inferd_binary(paths)
        } else {
            None
        };
        let expected_unified = inferd_binary.is_some();
        let expected_binary = inferd_binary.as_deref().unwrap_or(binary);
        let mut detected_vram_mib: Option<u64> = None;
        if backend == LlamaBackend::Cuda {
            if let Some(marker) = read_marker(paths, self.port)
                && marker.matches_cuda_launch(self.role, &record.flags, model_id, &extra_args)
                && let Some(running) = self.reclaim(
                    model_id,
                    model_path,
                    projector_path,
                    expected_binary,
                    context,
                    &marker.extra_args,
                    backend,
                    expected_unified,
                    require_tool_calling,
                )?
            {
                return Ok(running);
            }
            let device = self.installer.device(binary, backend).context(
                "CUDA found no usable GPU. Press Check again under Settings → Models → llama.cpp, or choose Automatic, Vulkan or CPU.",
            )?;
            detected_vram_mib = device.total_vram_mib();
            extra_args.extend(self.role.moe_cache_args(
                &record.flags,
                backend,
                model_id,
                detected_vram_mib,
            ));
            extra_args.extend(cuda_launch_args(&device.id));
        } else if backend == LlamaBackend::Vulkan {
            detected_vram_mib = self
                .installer
                .device(binary, backend)
                .ok()
                .and_then(|device| device.total_vram_mib());
            extra_args.extend(self.role.moe_cache_args(
                &record.flags,
                backend,
                model_id,
                detected_vram_mib,
            ));
        }
        if let Some(running) = self.reclaim(
            model_id,
            model_path,
            projector_path,
            expected_binary,
            context,
            &extra_args,
            backend,
            expected_unified,
            require_tool_calling,
        )? {
            return Ok(running);
        }
        if std::net::TcpListener::bind(("127.0.0.1", self.port)).is_err() {
            return Err(AiError::ServerStart(format!(
                "port {} is already in use. Close the other LokalBot instance or local server and try again",
                self.port
            ))
            .into());
        }
        let token = self.token.clone();
        remove_stale_token_files(paths, self.port);
        let token_file = launch_token_file_path(paths, self.port);
        lokalbot_core::access::write_secret_atomic(&token_file, format!("{token}\n").as_bytes())
            .map_err(|err| {
                AiError::ServerStart(format!(
                    "could not write authentication token file {}: {err}",
                    token_file.display()
                ))
            })?;
        let _token_file_guard = TokenFileGuard(token_file.clone());
        let unified_plan = inferd_binary.as_deref().and_then(|inferd_bin| {
            inferd::build_role_launch_plan_with_draft(
                self.role,
                paths,
                binary,
                model_id,
                model_path,
                draft_path.as_deref(),
                self.port,
                context,
                &token_file,
                inferd_bin,
                detected_vram_mib,
            )
        });
        let launched_unified = unified_plan.is_some();
        let (launched_binary, mut command) = if let Some(plan) = unified_plan {
            let mut cmd = Command::new(&plan.binary);
            cmd.current_dir(&plan.lib_dir);
            let extra = if cuda::is_runtime_dir(&plan.lib_dir) {
                cuda::library_dirs()
            } else {
                Vec::new()
            };
            configure_library_path(&mut cmd, &plan.lib_dir, extra);
            cmd.args(&plan.args);
            (plan.binary, cmd)
        } else {
            let args = llama_server_args(
                model_path,
                self.port,
                context,
                &record.flags,
                &token_file,
                &extra_args,
            );
            let mut cmd = server_command(binary);
            cmd.args(&args);
            (binary.to_path_buf(), cmd)
        };
        for (key, value) in self.role.env_vars() {
            command.env(key, value);
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let start_error = |message| {
            let error = anyhow::Error::from(AiError::ServerStart(message));
            if launched_unified {
                error.context(UnifiedStartupFailure)
            } else if let Some(draft) = &attached_optional_draft {
                error.context(OptionalDraftStartupFailure(draft.clone()))
            } else {
                error
            }
        };
        let mut child = process::spawn_tied(command).map_err(|err| {
            start_error(format!(
                "could not run {}: {err}",
                launched_binary.display()
            ))
        })?;
        let pid = child.id();
        let tail = Arc::new(Mutex::new(OutputTail::default()));
        if let Some(stderr) = child.stderr.take() {
            let tail = tail.clone();
            let name = format!("llama-server-{}-stderr", self.role.label());
            let _ = std::thread::Builder::new().name(name).spawn(move || {
                use std::io::BufRead as _;
                let mut reader = std::io::BufReader::new(stderr);
                let mut line = Vec::new();
                loop {
                    line.clear();
                    match reader.read_until(b'\n', &mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => tail.lock().keep(&String::from_utf8_lossy(&line)),
                    }
                }
                tail.lock().finished = true;
            });
        }
        write_marker(
            paths,
            &ServerMarker {
                pid,
                port: self.port,
                binary_path: launched_binary.to_string_lossy().into_owned(),
                model_path: model_path.to_string_lossy().into_owned(),
                context_tokens: context,
                extra_args: extra_args.clone(),
                authentication_token: token.clone(),
                owner_pid: Some(std::process::id()),
                gpu_offloaded: false,
                total_vram_mib: detected_vram_mib,
            },
        );
        log::info!(
            "{} {} starting pid={pid} port={} model={} backend={}",
            if launched_binary == binary {
                "llama-server"
            } else {
                "lokalbot-inferd"
            },
            self.role.label(),
            self.port,
            model_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            backend.label()
        );

        let failure = |summary: &str, code: Option<i32>, tail: &Mutex<OutputTail>| {
            for _ in 0..10 {
                if tail.lock().finished {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let tail = tail.lock();
            if !tail.lines.is_empty() {
                log::warn!(
                    "llama-server startup output port={}: {}",
                    self.port,
                    tail.lines.join(" | ")
                );
            }
            let message = match missing_library_for(binary, code, &tail.lines.join("\n")) {
                Some(missing) => missing,
                None => match tail.reason() {
                    Some(reason) => format!("{summary}: {reason}"),
                    None => summary.to_string(),
                },
            };
            start_error(message)
        };
        let attempts = if backend == LlamaBackend::Cuda {
            1200
        } else {
            240
        };
        for _ in 0..attempts {
            std::thread::sleep(Duration::from_millis(500));
            match child.try_wait() {
                Ok(None) => {}
                exited => {
                    remove_marker_if(paths, self.port, pid);
                    let code = exited.ok().flatten().and_then(|status| status.code());
                    return Err(failure("llama-server exited during startup", code, &tail));
                }
            }
            if health(self.port, &token) {
                if backend == LlamaBackend::Cuda {
                    for _ in 0..20 {
                        if tail.lock().gpu_offloaded {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(25));
                    }
                    if !tail.lock().gpu_offloaded {
                        process::stop_child(&mut child, Duration::from_secs(2));
                        remove_marker_if(paths, self.port, pid);
                        return Err(failure(
                            "CUDA server did not confirm any model layers on the GPU",
                            None,
                            &tail,
                        ));
                    }
                    if let Some(mut marker) = read_marker(paths, self.port)
                        && marker.pid == pid
                    {
                        marker.gpu_offloaded = true;
                        write_marker(paths, &marker);
                    }
                }
                let mut output = tail.lock();
                output.ready = true;
                output.lines.clear();
                drop(output);
                return Ok(Running {
                    pid,
                    child: Some(child),
                    borrowed: false,
                    model_path: model_path.to_path_buf(),
                    projector_path: projector_path.map(Path::to_path_buf),
                    model_id: model_id.to_string(),
                    binary: launched_binary,
                    token,
                    tail,
                    backend,
                    unified: launched_unified,
                    tool_calling: require_tool_calling,
                });
            }
        }
        process::stop_child(&mut child, Duration::from_secs(2));
        remove_marker_if(paths, self.port, pid);
        Err(failure(
            "server did not become healthy in time",
            None,
            &tail,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn reclaim(
        &self,
        model_id: &str,
        model_path: &Path,
        projector_path: Option<&Path>,
        binary: &Path,
        context: u32,
        extra_args: &[String],
        backend: LlamaBackend,
        unified: bool,
        tool_calling: bool,
    ) -> Result<Option<Running>> {
        let paths = &self.installer.paths;
        let Some(mut marker) = read_marker(paths, self.port) else {
            return Ok(None);
        };
        let me = std::process::id();
        let helper_alive = process::pid_alive(marker.pid)
            && process::exe_path(marker.pid)
                .is_some_and(|exe| same_file(&exe, Path::new(&marker.binary_path)));
        if !helper_alive {
            let _ = std::fs::remove_file(marker_path(paths, self.port));
            return Ok(None);
        }
        let owner_alive = marker
            .owner_pid
            .is_some_and(|owner| owner != me && process::pid_alive(owner));
        let matches = same_file(Path::new(&marker.binary_path), binary)
            && (backend != LlamaBackend::Cuda || marker.gpu_offloaded)
            && Path::new(&marker.model_path) == model_path
            && marker.context_tokens == context
            && marker.extra_args == extra_args
            && health(self.port, &marker.authentication_token);
        if matches {
            if !owner_alive {
                marker.owner_pid = Some(me);
                write_marker(paths, &marker);
            }
            log::info!(
                "llama-server {} reusing pid={} ({})",
                self.role.label(),
                marker.pid,
                if owner_alive {
                    "owned by another LokalBot"
                } else {
                    "left by an earlier run"
                }
            );
            let tail = Arc::new(Mutex::new(OutputTail {
                ready: true,
                ..Default::default()
            }));
            return Ok(Some(Running {
                pid: marker.pid,
                child: None,
                borrowed: owner_alive,
                model_path: model_path.to_path_buf(),
                projector_path: projector_path.map(Path::to_path_buf),
                model_id: model_id.to_string(),
                binary: binary.to_path_buf(),
                token: marker.authentication_token,
                tail,
                backend,
                unified,
                tool_calling,
            }));
        }
        if owner_alive {
            return Err(AiError::ServerStart(format!(
                "another LokalBot instance is using port {} with a different model",
                self.port
            ))
            .into());
        }
        if marker.pid != me {
            log::info!(
                "llama-server {}: stopping an orphaned helper pid={}",
                self.role.label(),
                marker.pid
            );
            process::terminate(marker.pid, Duration::from_secs(2));
        }
        let _ = std::fs::remove_file(marker_path(paths, self.port));
        Ok(None)
    }

    fn stop_running(&self, mut running: Running) {
        let paths = &self.installer.paths;
        if running.borrowed {
            return;
        }
        match running.child.as_mut() {
            Some(child) => process::stop_child(child, Duration::from_secs(2)),
            None => {
                if running.pid != std::process::id()
                    && process::exe_path(running.pid)
                        .is_some_and(|exe| same_file(&exe, &running.binary))
                {
                    process::terminate(running.pid, Duration::from_secs(2));
                }
            }
        }
        let crash = running.tail.lock().lines.clone();
        if !crash.is_empty() {
            log::warn!(
                "llama-server {} output before stop: {}",
                self.role.label(),
                crash.join(" | ")
            );
        }
        remove_marker_if(paths, self.port, running.pid);
        log::info!(
            "llama-server {} stopped pid={}",
            self.role.label(),
            running.pid
        );
    }

    fn reap_if_idle(&self) {
        let running = {
            let mut state = self.state.lock();
            let should_stop = state.leases == 0
                && match &state.phase {
                    Phase::Running(running) => {
                        let timed_out = state
                            .idle_since
                            .is_some_and(|since| since.elapsed() >= self.role.idle_timeout());
                        let mode_changed = !self.runtime_matches(running, running.tool_calling)
                            || !self.installer.accepts_backend(running.backend);
                        timed_out || mode_changed
                    }
                    _ => false,
                };
            if !should_stop {
                return;
            }
            state.idle_since = None;
            match std::mem::replace(&mut state.phase, Phase::Stopping) {
                Phase::Running(running) => running,
                _ => return,
            }
        };
        let _guard = StoppingGuard(self);
        log::info!("llama-server {} idle; unloading", self.role.label());
        self.stop_running(*running);
    }
}

fn should_fall_back_to_cpu_after_launch(err: &anyhow::Error) -> bool {
    if matches!(
        err.downcast_ref::<AiError>(),
        Some(AiError::ModelMissing(_))
    ) {
        return false;
    }
    let text = format!("{err:#}");
    !(text.contains("port ") && text.contains("already in use")
        || text.contains("another LokalBot instance is using port")
        || text.contains("Microsoft Visual C++ Redistributable")
        || text.contains("libgomp.so.1"))
}

fn valid_cuda_device_id(id: &str) -> bool {
    id.strip_prefix("CUDA")
        .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|c| c.is_ascii_digit()))
}

fn cuda_launch_args(device: &str) -> Vec<String> {
    [
        "--device",
        device,
        "--log-verbosity",
        "4",
        "--log-colors",
        "off",
        "--no-log-jsonl",
    ]
    .map(String::from)
    .into()
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn live_hardware_suitable(ram_mib: Option<u64>, vram_mib: Option<u64>) -> bool {
    ram_mib.is_some_and(|ram| ram >= 48 * 1024 - 1024)
        && vram_mib.is_some_and(|vram| vram >= 24_000)
}

fn next_slow_count(previous: u8, frames: usize, elapsed: Option<Duration>) -> u8 {
    let Some(elapsed) = elapsed else {
        return 2;
    };
    let budget = Duration::from_secs(if frames == 2 { 2 } else { 1 });
    if elapsed >= budget {
        previous.saturating_add(1).min(2)
    } else {
        0
    }
}

struct Shared {
    slow_live_replies: Mutex<u8>,
    installer: Arc<Installer>,
    servers: [LlamaServer; 5],
    reaper: std::sync::Once,
}

impl Drop for Shared {
    fn drop(&mut self) {
        for server in &self.servers {
            server.stop();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeStorage {
    pub name: String,
    pub path: PathBuf,
    pub bytes: u64,
}

fn directory_bytes(path: &Path) -> u64 {
    std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| match entry.file_type() {
            Ok(kind) if kind.is_dir() => directory_bytes(&entry.path()),
            Ok(kind) if kind.is_file() => entry.metadata().map_or(0, |m| m.len()),
            _ => 0,
        })
        .sum()
}

#[derive(Clone)]
pub struct RuntimeManager {
    shared: Arc<Shared>,
}

impl RuntimeManager {
    pub fn new(paths: LibraryPaths, settings: &Settings) -> Self {
        let installer = Arc::new(Installer {
            paths,
            preference: Mutex::new(settings.llama_backend.clone()),
            unified_enabled: AtomicBool::new(settings.unified_inference_enabled),
            active: Mutex::new(None),
            devices: Mutex::new(HashMap::new()),
            devices_stale: AtomicBool::new(false),
            lock: Mutex::new(()),
            #[cfg(test)]
            vulkan_loader_override: Mutex::new(None),
        });
        let server = |role: Role| LlamaServer {
            inner: Arc::new(ServerInner {
                role,
                port: role.port(),
                token: new_token(),
                installer: installer.clone(),
                state: Mutex::new(ServerState {
                    phase: Phase::Stopped,
                    leases: 0,
                    held_open: 0,
                    idle_since: None,
                    desired: None,
                }),
                failed_unified: Mutex::new(None),
                disabled_optional_drafts: Mutex::new(std::collections::HashSet::new()),
                #[cfg(test)]
                draft_override: Mutex::new(None),
                changed: Condvar::new(),
            }),
        };
        let servers = [
            server(Role::Main),
            server(Role::Embedder),
            server(Role::Autocomplete),
            server(Role::MediaEmbedder),
            server(Role::QwenAsr),
        ];
        Self {
            shared: Arc::new(Shared {
                slow_live_replies: Mutex::new(0),
                installer,
                servers,
                reaper: std::sync::Once::new(),
            }),
        }
    }

    pub fn paths(&self) -> &LibraryPaths {
        &self.shared.installer.paths
    }

    pub fn server(&self, role: Role) -> &LlamaServer {
        let index = Role::ALL.iter().position(|r| *r == role).unwrap_or(0);
        &self.shared.servers[index]
    }

    pub fn set_backend_preference(&self, preference: &str) {
        let installer = &self.shared.installer;
        let mut current = installer.preference.lock();
        if current.trim() != preference.trim() {
            *self.shared.slow_live_replies.lock() = 0;
            *current = preference.to_string();
            *installer.active.lock() = None;
            match installer.devices.try_lock() {
                Some(mut devices) => devices.clear(),
                None => installer.devices_stale.store(true, Ordering::Release),
            }
        }
    }

    pub fn set_unified_inference_enabled(&self, enabled: bool) {
        let previous = self
            .shared
            .installer
            .unified_enabled
            .swap(enabled, Ordering::AcqRel);
        if inferd::unified_enabled_with_setting(previous)
            != inferd::unified_enabled_with_setting(enabled)
        {
            for role in [Role::Main, Role::Embedder, Role::Autocomplete] {
                self.server(role).inner.failed_unified.lock().take();
                self.server(role).stop_if_idle();
            }
        }
    }

    pub fn ensure_runtime(
        &self,
        settings: &Settings,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<()> {
        self.set_backend_preference(&settings.llama_backend);
        let installer = &self.shared.installer;
        check_cancelled(cancel)?;
        if installer.preference() == "cuda" {
            installer.devices.lock().clear();
        }
        let (backend, record, binary) = installer.resolve(true, cancel, progress)?;
        if backend == LlamaBackend::Cuda {
            let _guard = installer.lock.lock();
            installer.repair_cuda(record, &binary, cancel, progress)?;
        }
        Ok(())
    }

    pub fn update_pending(&self) -> bool {
        (self.usable_backend().is_none() && self.shared.installer.other_build_installed())
            || self.shared.installer.has_unvalidated_automatic_vulkan()
            || self.shared.installer.needs_vulkan_recovery()
    }

    pub fn has_other_builds(&self) -> bool {
        !self.shared.installer.other_builds().is_empty()
    }

    pub fn install_for_built_in_models(
        &self,
        settings: &Settings,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<()> {
        self.set_backend_preference(&settings.llama_backend);
        check_cancelled(cancel)?;
        self.shared
            .installer
            .install_for_built_in_models(cancel, progress)
    }

    pub fn remove_other_builds(&self) -> bool {
        if self.usable_backend().is_none()
            || self.shared.installer.has_unvalidated_automatic_vulkan()
        {
            return false;
        }
        let installer = &self.shared.installer;
        let _guard = installer.lock.lock();
        let helpers: Vec<PathBuf> = Role::ALL
            .iter()
            .filter_map(|role| read_marker(&installer.paths, role.port()))
            .filter(|marker| process::pid_alive(marker.pid))
            .map(|marker| PathBuf::from(marker.binary_path))
            .collect();
        let mut removed_cuda = false;
        for folder in installer.other_builds() {
            if helpers.iter().any(|binary| binary.starts_with(&folder)) {
                log::info!("llama.cpp: {} is still running", folder.display());
                continue;
            }
            let cuda = folder
                .file_name()
                .is_some_and(|name| name.to_string_lossy().contains("-cuda-"));
            match std::fs::remove_dir_all(&folder) {
                Ok(()) => {
                    log::info!("llama.cpp: removed {}", folder.display());
                    removed_cuda |= cuda;
                }
                Err(error) => {
                    log::warn!("llama.cpp: could not remove {}: {error}", folder.display());
                }
            }
        }
        if let Ok(entries) = std::fs::read_dir(installer.root().join(".downloads")) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if build_in_name(&name.to_string_lossy()).is_some_and(|build| build != LLAMA_BUILD)
                {
                    let _ = std::fs::remove_file(entry.path());
                }
            }
        }
        removed_cuda
            && LlamaBackend::preference(&installer.preference()) == Some(LlamaBackend::Cuda)
            && !installer.cuda_ready()
    }

    pub fn installed_backend(&self) -> Option<String> {
        let installer = &self.shared.installer;
        match LlamaBackend::preference(&installer.preference()) {
            Some(LlamaBackend::Cuda) => installer.cuda_ready().then(|| "CUDA".into()),
            Some(backend) => installer.record(backend).map(|_| backend.label().into()),
            None => self.automatic_backend(),
        }
    }

    pub fn runtime_needs_check(&self) -> bool {
        let installer = &self.shared.installer;
        LlamaBackend::preference(&installer.preference()) == Some(LlamaBackend::Cuda)
            && installer
                .record(LlamaBackend::Cuda)
                .is_some_and(|(record, _)| record.cuda_unverified)
    }

    pub fn usable_backend(&self) -> Option<String> {
        if self.shared.installer.automatic() {
            self.automatic_backend()
        } else {
            self.installed_backend()
        }
    }

    fn automatic_backend(&self) -> Option<String> {
        let installer = &self.shared.installer;
        let skip_unvalidated_vulkan = installer.has_unvalidated_automatic_vulkan();
        let candidates = [
            *installer.active.lock(),
            installer.saved_choice().map(|c| c.backend),
        ];
        candidates
            .into_iter()
            .flatten()
            .chain([LlamaBackend::Vulkan, LlamaBackend::Cpu])
            .filter(|backend| {
                *backend != LlamaBackend::Cuda
                    && !(skip_unvalidated_vulkan && *backend == LlamaBackend::Vulkan)
            })
            .find(|backend| installer.record(*backend).is_some())
            .map(|backend| backend.label().to_string())
    }

    pub fn active_backend(&self) -> Option<LlamaBackend> {
        self.server(Role::Main)
            .status()
            .backend
            .or(*self.shared.installer.active.lock())
    }

    pub fn main_supports_parallel_unified_kv(&self) -> bool {
        let Some(backend) = self.active_backend() else {
            return false;
        };
        backend.is_gpu()
            && self
                .shared
                .installer
                .record(backend)
                .is_some_and(|(record, _)| record.flags.iter().any(|f| f == "--kv-unified"))
    }

    pub fn installed_version(&self) -> Option<String> {
        let installer = &self.shared.installer;
        let backend = self.installed_backend()?;
        installer
            .record(LlamaBackend::preference(&backend)?)
            .map(|(r, _)| r.version)
    }

    pub fn storage(&self) -> Vec<RuntimeStorage> {
        let installer = &self.shared.installer;
        let mut stored = Vec::new();
        for asset in ASSETS {
            let path = installer.folder(asset);
            if path.is_dir() {
                stored.push(RuntimeStorage {
                    name: cuda::build_for(asset.name).map_or_else(
                        || asset.backend.label().into(),
                        |build| format!("CUDA {}", build.version),
                    ),
                    bytes: directory_bytes(&path),
                    path,
                });
            }
        }
        let path = installer.root().join(".downloads");
        let bytes = directory_bytes(&path);
        if bytes > 0 {
            stored.push(RuntimeStorage {
                name: "Downloads".into(),
                path,
                bytes,
            });
        }
        stored
    }

    pub fn uninstall(&self) -> Result<()> {
        self.shutdown();
        let installer = &self.shared.installer;
        let _guard = installer.lock.lock();
        *installer.active.lock() = None;
        installer.devices.lock().clear();
        let root = installer.root();
        match std::fs::remove_dir_all(&root) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                Err(err).with_context(|| format!("removing {}", root.display()))
            }
            _ => Ok(()),
        }
    }

    pub fn shutdown(&self) {
        for server in &self.shared.servers {
            server.stop();
        }
    }

    pub fn stop_model(&self, model_id: &str) {
        for server in &self.shared.servers {
            server.stop_if_loaded(model_id);
        }
    }

    pub fn statuses(&self) -> Vec<ServerStatus> {
        self.shared
            .servers
            .iter()
            .map(LlamaServer::status)
            .collect()
    }

    fn start_reaper(&self) {
        let weak: Weak<Shared> = Arc::downgrade(&self.shared);
        self.shared.reaper.call_once(|| {
            let spawned = std::thread::Builder::new()
                .name("lokalbot-llama-idle".into())
                .spawn(move || {
                    loop {
                        std::thread::sleep(Duration::from_secs(5));
                        let Some(shared) = weak.upgrade() else { return };
                        for server in &shared.servers {
                            server.inner.reap_if_idle();
                        }
                    }
                });
            if let Err(err) = spawned {
                log::warn!("could not start the idle-unload thread: {err}");
            }
        });
    }

    pub fn main_server(&self, model: &ModelEntry) -> Result<Lease> {
        self.lease(Role::Main, model)
    }

    pub fn main_server_for_task(&self, model: &ModelEntry) -> Result<Lease> {
        self.start_reaper();
        self.server(Role::Main).lease_model_for_task(model)
    }

    pub fn main_server_for_agent(&self, model: &ModelEntry) -> Result<Lease> {
        self.start_reaper();
        self.server(Role::Main).lease_model_for_agent(model)
    }

    pub fn embedder_server(&self) -> Result<Lease> {
        self.lease(Role::Embedder, catalog::embedding_entry())
    }

    pub fn media_embedder_server(&self) -> Result<Lease> {
        let projector = catalog::projector_entry();
        if !catalog::verify_downloaded(self.paths(), projector)? {
            return Err(AiError::ModelMissing(projector.display_name.into()).into());
        }
        self.lease(Role::MediaEmbedder, catalog::embedding_entry())
    }

    pub fn autocomplete_server(&self, model: &ModelEntry) -> Result<Lease> {
        self.lease(Role::Autocomplete, model)
    }

    pub fn installed_asr_server(
        &self,
        model_id: &str,
        model_path: &Path,
        projector_path: &Path,
    ) -> Result<Lease> {
        if !catalog::looks_like_gguf(model_path) || !catalog::looks_like_gguf(projector_path) {
            return Err(AiError::ModelMissing(model_id.into()).into());
        }
        self.start_reaper();
        self.server(Role::QwenAsr).inner.lease_with_runtime(
            model_id,
            model_path,
            Some(projector_path),
            false,
            false,
            false,
        )
    }

    pub fn large_live_model_ready(&self) -> bool {
        self.large_live_model_ready_for(inferd::detect_system_ram_mib())
    }

    fn large_live_model_ready_for(&self, ram_mib: Option<u64>) -> bool {
        let installer = &self.shared.installer;
        let preferred = LlamaBackend::preference(&installer.preference());
        let saved = installer.saved_choice();
        let Some(backend) = preferred
            .or(*installer.active.lock())
            .or_else(|| saved.as_ref().map(|item| item.backend))
            .filter(|backend| backend.is_gpu())
        else {
            return false;
        };
        let Some((record, binary)) = ASSETS
            .iter()
            .filter(|asset| asset.backend == backend)
            .find_map(|asset| installer.read_install(asset, false))
        else {
            return false;
        };
        if record.cuda_unverified || installer.devices_stale.load(Ordering::Acquire) {
            return false;
        }
        let vram = installer
            .devices
            .try_lock()
            .and_then(|devices| match devices.get(&binary) {
                Some(device) => device.as_ref().ok()?.total_vram_mib(),
                None => saved
                    .filter(|item| item.backend == backend)
                    .and_then(|item| {
                        parse_vram_mib(item.device.as_deref()?).map(|(total, _)| total)
                    }),
            });
        live_hardware_suitable(ram_mib, vram) && *self.shared.slow_live_replies.lock() < 2
    }

    pub(crate) fn observe_live_reply(&self, frames: usize, elapsed: Option<Duration>) {
        let mut slow = self.shared.slow_live_replies.lock();
        *slow = next_slow_count(*slow, frames, elapsed);
    }

    pub(crate) fn installed_vision_server(&self, pair: catalog::LivePair) -> Result<Lease> {
        let [model, projector] = pair.entries();
        for entry in [model, projector] {
            if !catalog::verify_downloaded(self.paths(), entry)? {
                return Err(AiError::ModelMissing(entry.display_name.into()).into());
            }
        }
        self.start_reaper();
        self.server(Role::Main).inner.lease_with_runtime(
            model.id,
            &catalog::model_path(self.paths(), model),
            Some(&catalog::model_path(self.paths(), projector)),
            false,
            false,
            false,
        )
    }

    pub fn installed_main_server(&self, model: &ModelEntry) -> Result<Lease> {
        if !catalog::verify_downloaded(self.paths(), model)? {
            return Err(AiError::ModelMissing(model.display_name.into()).into());
        }
        self.start_reaper();
        self.server(Role::Main).inner.lease_with_runtime(
            model.id,
            &catalog::model_path(self.paths(), model),
            None,
            false,
            false,
            false,
        )
    }

    pub fn qwen_asr_server(
        &self,
        model_id: &str,
        model_path: &Path,
        projector_path: &Path,
    ) -> Result<Lease> {
        if !catalog::looks_like_gguf(model_path) || !catalog::looks_like_gguf(projector_path) {
            return Err(AiError::ModelMissing(model_id.into()).into());
        }
        self.start_reaper();
        self.server(Role::QwenAsr)
            .lease_files(model_id, model_path, Some(projector_path))
    }

    pub fn lease(&self, role: Role, model: &ModelEntry) -> Result<Lease> {
        self.start_reaper();
        self.server(role).lease_model(model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shadow_automatic_needs_known_capacity_and_an_installed_accelerator() {
        let plenty = Some(64 * 1024);
        assert!(!live_hardware_suitable(None, plenty));
        assert!(!live_hardware_suitable(plenty, None));
        assert!(!live_hardware_suitable(Some(32 * 1024), plenty));
        assert!(!live_hardware_suitable(plenty, Some(16 * 1024)));
        assert!(live_hardware_suitable(Some(48 * 1024), Some(24 * 1024)));
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let installer = &manager.shared.installer;
        assert!(!manager.large_live_model_ready_for(plenty));
        fixture_record(installer, LlamaBackend::Vulkan, None);
        installer.save_choice(
            LlamaBackend::Vulkan,
            Some("GPU (24576 MiB, 23000 MiB free)".into()),
        );
        assert!(manager.large_live_model_ready_for(plenty));
        manager.observe_live_reply(1, Some(Duration::from_secs(1)));
        manager.observe_live_reply(2, Some(Duration::from_millis(1999)));
        manager.observe_live_reply(2, Some(Duration::from_secs(2)));
        assert!(manager.large_live_model_ready_for(plenty));
        manager.observe_live_reply(0, Some(Duration::from_secs(1)));
        assert!(!manager.large_live_model_ready_for(plenty));
        manager.observe_live_reply(0, Some(Duration::from_millis(800)));
        assert!(manager.large_live_model_ready_for(plenty));
        manager.observe_live_reply(1, None);
        assert!(!manager.large_live_model_ready_for(plenty));
        manager.set_backend_preference("cpu");
        assert!(!manager.large_live_model_ready_for(plenty));
    }

    #[test]
    fn ports_and_arguments_follow_the_roles() {
        assert_eq!(Role::Main.release_port(), 17_872);
        assert_eq!(Role::Embedder.release_port(), 17_873);
        assert_eq!(Role::Autocomplete.release_port(), 17_874);
        assert_eq!(Role::MediaEmbedder.release_port(), 17_875);
        assert_eq!(Role::QwenAsr.release_port(), 17_877);
        assert_eq!(Role::MediaEmbedder.context_tokens(), 2_048);
        assert_eq!(Role::QwenAsr.context_tokens(), 6_144);
        assert_eq!(
            Role::QwenAsr.context_tokens_for(LlamaBackend::Vulkan),
            6_144
        );
        assert_eq!(Role::QwenAsr.context_tokens_for(LlamaBackend::Cuda), 6_144);
        assert_eq!(Role::QwenAsr.context_tokens_for(LlamaBackend::Cpu), 2_048);
        assert_eq!(
            Role::QwenAsr.projector_args(Path::new("/m/p.gguf")),
            ["--mmproj", "/m/p.gguf"]
        );
        assert_eq!(
            Role::QwenAsr.env_vars(),
            [("LLAMA_MEDIA_MARKER", crate::qwen_asr::MEDIA_MARKER)]
        );
        assert_eq!(
            Role::MediaEmbedder.projector_args(Path::new("/m/p.gguf")),
            [
                "--mmproj",
                "/m/p.gguf",
                "--image-min-tokens",
                "1",
                "--image-max-tokens",
                "1120"
            ]
        );
        assert!(
            Role::Embedder
                .projector_args(Path::new("/m/p.gguf"))
                .is_empty()
        );
        assert_eq!(
            Role::Main.projector_args(Path::new("/m/live.gguf")),
            ["--mmproj", "/m/live.gguf", "--image-max-tokens", "384"]
        );
        let all: Vec<String> = CONDITIONAL_FLAGS.iter().map(|f| f.to_string()).collect();
        assert_eq!(
            Role::QwenAsr.extra_args(&all, LlamaBackend::Vulkan),
            [
                "--parallel",
                "3",
                "--ubatch-size",
                "2048",
                "--cache-ram",
                "0"
            ]
        );
        assert_eq!(
            Role::QwenAsr.extra_args(&all, LlamaBackend::Cpu),
            [
                "--parallel",
                "1",
                "--ubatch-size",
                "2048",
                "--cache-ram",
                "0"
            ]
        );
        assert_eq!(
            Role::Main.extra_args(&all, LlamaBackend::Vulkan),
            [
                "--parallel",
                "2",
                "--kv-unified",
                "--ubatch-size",
                "2048",
                "--cache-ram",
                "2048",
                "--cache-type-k",
                "q8_0",
                "--cache-type-v",
                "q8_0",
                "--flash-attn",
                "on",
                "--reasoning",
                "auto"
            ]
        );
        assert_eq!(
            Role::Main.model_spec_args(&all, "qwen4-35b-a3b"),
            ["--spec-type", "ngram-mod"]
        );
        assert_eq!(
            Role::Main.model_spec_args_with_draft(
                &all,
                "muse-glimmer-1.5-30b",
                Some(Path::new("/m/dflash-glimmer.gguf"))
            ),
            [
                "--model-draft",
                "/m/dflash-glimmer.gguf",
                "--spec-type",
                "draft-dflash2",
                "--spec-draft-n-max",
                "15",
                "-ngld",
                "999"
            ]
        );
        assert_eq!(
            Role::Main.model_spec_args_with_draft(
                &all,
                "qwen3.5-4b-lokalbot-v4",
                Some(Path::new("/m/mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf"))
            ),
            [
                "--model-draft",
                "/m/mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf",
                "--spec-type",
                "draft-mtp",
                "--spec-draft-n-max",
                "3",
                "-ngld",
                "999"
            ]
        );
        assert_eq!(
            Role::Main.model_spec_args_with_draft(
                &all,
                "custom-model",
                Some(Path::new("/m/mtp-custom.gguf"))
            ),
            [
                "--model-draft",
                "/m/mtp-custom.gguf",
                "--spec-type",
                "draft-mtp",
                "--spec-draft-n-max",
                "3",
                "-ngld",
                "999"
            ]
        );
        assert!(
            Role::Main
                .model_spec_args(&all, "qwen3.5-4b-lokalbot-v4")
                .is_empty()
        );
        assert!(
            Role::Main
                .model_spec_args(&all, "qwen3.5-2b-lokalbot-v4")
                .is_empty()
        );
        assert!(
            Role::Autocomplete
                .model_spec_args(&all, "qwen4-35b-a3b")
                .is_empty()
        );
        assert!(
            Role::Main
                .moe_cache_args(&all, LlamaBackend::Cuda, "qwen4-35b-a3b", Some(24_576))
                .is_empty()
        );
        assert_eq!(
            Role::Main.moe_cache_args(&all, LlamaBackend::Cuda, "qwen4-35b-a3b", Some(16_384)),
            ["--cpu-moe", "--moe-cache-mib", "10752"]
        );
        assert_eq!(
            Role::Main.moe_cache_args(&all, LlamaBackend::Vulkan, "qwen4-35b-a3b", Some(8_176)),
            ["--cpu-moe"]
        );
        assert!(
            Role::Main
                .moe_cache_args(&all, LlamaBackend::Cpu, "qwen4-35b-a3b", Some(8_176))
                .is_empty()
        );
        assert_eq!(
            parse_vram_mib("NVIDIA RTX 4090 (24000 MiB, 23000 MiB free)"),
            Some((24_000, 23_000))
        );
        assert_eq!(
            parse_vram_mib("AMD Radeon RX 6600 XT (RADV NAVI23) (8176 MiB, 7900 MiB free)"),
            Some((8_176, 7_900))
        );
        assert_eq!(parse_vram_mib("NVIDIA RTX 4090"), None);
        assert_eq!(
            Role::Main.extra_args(&[], LlamaBackend::Vulkan),
            Vec::<String>::new()
        );
        assert_eq!(
            Role::Embedder.extra_args(&[], LlamaBackend::Vulkan),
            [
                "--embeddings",
                "-b",
                "2048",
                "-ub",
                "2048",
                "--parallel",
                "1"
            ]
        );
        assert_eq!(
            Role::Autocomplete.extra_args(&all, LlamaBackend::Vulkan),
            [
                "--parallel",
                "1",
                "--cache-ram",
                "512",
                "--swa-full",
                "--flash-attn",
                "off"
            ]
        );
        assert_eq!(
            Role::Autocomplete.extra_args(&all, LlamaBackend::Cuda),
            ["--parallel", "1", "--cache-ram", "512", "--swa-full"]
        );
        assert_eq!(
            Role::Autocomplete.extra_args(&all, LlamaBackend::Cpu),
            ["--parallel", "1", "--cache-ram", "512", "--swa-full"]
        );
    }

    #[test]
    fn qwen4_experts_stay_on_cpu_on_small_gpus() {
        let both = ["--cpu-moe".into(), "--moe-cache-mib".into()];
        for backend in [LlamaBackend::Cuda, LlamaBackend::Vulkan] {
            let args = |flags: &[String], vram| {
                Role::Main.moe_cache_args(flags, backend, "qwen4-35b-a3b", vram)
            };
            assert_eq!(args(&both, Some(4_096)), ["-ngl", "0"]);
            for vram in [6_144, 8_176, 8_192] {
                assert_eq!(args(&both, Some(vram)), ["--cpu-moe"]);
                assert_eq!(args(&both[..1], Some(vram)), ["--cpu-moe"]);
                assert!(args(&both[1..], Some(vram)).is_empty());
            }
            assert_eq!(args(&both, None), ["--cpu-moe"]);
            assert_eq!(args(&both, Some(0)), ["--cpu-moe"]);
            assert_eq!(
                args(&both, Some(8_193)),
                ["--cpu-moe", "--moe-cache-mib", "2560"]
            );
            assert_eq!(args(&both[..1], Some(16_384)), ["--cpu-moe"]);
            for model in ["inkling-2-mini", "qwen3.6-35b-a3b"] {
                assert_eq!(
                    Role::Main.moe_cache_args(&both, backend, model, Some(8_176)),
                    ["--cpu-moe", "--moe-cache-mib", "3072"]
                );
            }
            assert!(
                Role::Main
                    .moe_cache_args(&both, backend, "qwen3.5-2b", Some(8_176))
                    .is_empty()
            );
            assert!(
                Role::QwenAsr
                    .moe_cache_args(&both, backend, "qwen4-35b-a3b", Some(8_176))
                    .is_empty()
            );
        }
    }

    #[test]
    fn only_autocomplete_never_downloads_the_runtime() {
        assert!(Role::Main.downloads_runtime());
        assert!(Role::Embedder.downloads_runtime());
        assert!(!Role::Autocomplete.downloads_runtime());
    }

    #[test]
    fn pinned_assets_exist_for_this_platform() {
        assert_eq!(assets().len(), 4);
        for asset in assets() {
            assert_eq!(asset.sha256.len(), 64);
            assert!(
                asset
                    .url()
                    .starts_with("https://github.com/ggml-org/llama.cpp/releases/download/b13604/")
            );
            assert!(asset.name.contains(asset.tag));
        }
    }

    #[test]
    fn help_flags_match_whole_options_only() {
        let help = "-rea,   --reasoning [on|off|auto]  use reasoning\n  --reasoning-budget N\n --cache-ram, -cram N\n --jinja\n -ub, --ubatch-size N\n -fa, --flash-attn [on|off|auto]\n -kvu, --kv-unified, --no-kv-unified\n -ctk, --cache-type-k TYPE\n -ctv, --cache-type-v TYPE\n --spec-type none,ngram-mod\n -cmoe, --cpu-moe\n --moe-cache-mib N\n";
        assert_eq!(
            supported_flags(help),
            [
                "--reasoning",
                "--cache-ram",
                "--jinja",
                "--kv-unified",
                "--ubatch-size",
                "--flash-attn",
                "--cache-type-k",
                "--cache-type-v",
                "--spec-type",
                "--cpu-moe",
                "--moe-cache-mib"
            ]
        );
        assert_eq!(
            supported_flags("--reasoning-budget N\n--no-webui-x\n--kv-unified-per-slot N"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn software_vulkan_devices_are_not_gpus() {
        let output = "Available devices:\n  Vulkan0: llvmpipe (LLVM 17.0.6, 256 bits) (64000 MiB, 64000 MiB free)\n  Vulkan1: AMD Radeon RX 6600 XT (RADV NAVI23) (8176 MiB, 7900 MiB free)\n";
        assert_eq!(
            parse_gpu_devices(output, LlamaBackend::Vulkan),
            [GpuDevice {
                id: "Vulkan1".into(),
                name: "AMD Radeon RX 6600 XT (RADV NAVI23) (8176 MiB, 7900 MiB free)".into()
            }]
        );
        assert!(parse_gpu_devices("Available devices:\n", LlamaBackend::Vulkan).is_empty());
    }

    #[test]
    fn cuda_device_detection_does_not_accept_cpu_or_vulkan_success() {
        let output = "ggml_cuda_init: found 1 CUDA devices\nAvailable devices:\n  CPU0: CPU\n  Vulkan0: NVIDIA RTX 4090\n  CUDA0: NVIDIA RTX 4090 (24000 MiB, 23000 MiB free)\n  CUDA: malformed\n  CUDAx: malformed\n";
        assert_eq!(
            parse_gpu_devices(output, LlamaBackend::Cuda),
            vec![GpuDevice {
                id: "CUDA0".into(),
                name: "NVIDIA RTX 4090 (24000 MiB, 23000 MiB free)".into(),
            }]
        );
        assert!(
            parse_gpu_devices(
                "Available devices:\n  Vulkan0: NVIDIA RTX 4090\n",
                LlamaBackend::Cuda
            )
            .is_empty()
        );
    }

    #[test]
    fn cuda_download_size_includes_libraries_without_inflating_auto() {
        assert_eq!(
            download_bytes("cuda"),
            cuda::BUILDS[0].server.size + cuda::BUILDS[0].libraries.size
        );
        assert_eq!(
            download_bytes("auto"),
            asset(LlamaBackend::Vulkan).unwrap().size
        );
        assert_eq!(
            download_bytes("cpu"),
            asset(LlamaBackend::Cpu).unwrap().size
        );
        assert_eq!(
            serde_json::to_string(&LlamaBackend::Cuda).unwrap(),
            "\"cuda\""
        );
        assert!(LlamaBackend::Cuda.is_gpu());
        assert!(!LlamaBackend::Cpu.is_gpu());
    }

    fn fixture_record(
        installer: &Installer,
        backend: LlamaBackend,
        libraries: Option<&str>,
    ) -> PathBuf {
        let asset = asset(backend).unwrap();
        let folder = installer.folder(asset);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(SERVER_BINARY), b"fixture, never executed").unwrap();
        let record = InstallRecord {
            build: LLAMA_BUILD.into(),
            asset: asset.name.into(),
            sha256: asset.sha256.into(),
            backend,
            server: SERVER_BINARY.into(),
            version: "fixture version".into(),
            flags: vec![],
            probe: PROBE_VERSION,
            cuda_libraries: libraries.map(String::from),
            cuda_unverified: false,
        };
        std::fs::write(
            folder.join("install.json"),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        folder
    }

    fn set_cuda_unverified(folder: &Path, unverified: bool) {
        let path = folder.join("install.json");
        let mut record: InstallRecord =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        record.cuda_unverified = unverified;
        std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
    }

    #[test]
    fn cuda_selection_keeps_the_automatic_backend_until_setup_succeeds() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let installer = &manager.shared.installer;
        fixture_record(installer, LlamaBackend::Cpu, None);
        installer.save_choice(LlamaBackend::Cpu, None);
        let never = AtomicBool::new(false);
        let background = || {
            installer
                .resolve(false, &never, &mut |_, _| panic!("background download"))
                .unwrap()
                .0
        };
        manager.set_backend_preference("cuda");
        assert_eq!(background(), LlamaBackend::Cpu);
        assert!(
            installer.accepts_backend(LlamaBackend::Cpu),
            "running servers stay"
        );
        assert_eq!(manager.usable_backend().as_deref(), Some("CPU"));
        assert_eq!(
            manager.installed_backend(),
            None,
            "Settings still offers CUDA setup"
        );

        let folder = fixture_record(installer, LlamaBackend::Cuda, Some("system"));
        set_cuda_unverified(&folder, true);
        assert_eq!(background(), LlamaBackend::Cpu);
        assert!(installer.accepts_backend(LlamaBackend::Cpu));
        assert_eq!(manager.usable_backend().as_deref(), Some("CPU"));
        assert_eq!(manager.installed_backend(), None);

        set_cuda_unverified(&folder, false);
        assert!(!installer.accepts_backend(LlamaBackend::Cpu));
        assert!(installer.accepts_backend(LlamaBackend::Cuda));
        assert_eq!(background(), LlamaBackend::Cuda);
        assert_eq!(manager.usable_backend().as_deref(), Some("CUDA"));
        assert_eq!(manager.installed_backend().as_deref(), Some("CUDA"));
    }

    #[test]
    fn choosing_cuda_requires_its_own_complete_installation() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let installer = &manager.shared.installer;
        fixture_record(installer, LlamaBackend::Cpu, None);
        installer.save_choice(LlamaBackend::Cpu, None);
        assert_eq!(manager.installed_backend().as_deref(), Some("CPU"));
        manager.set_backend_preference("cuda");
        assert_eq!(manager.installed_backend(), None);
        fixture_record(installer, LlamaBackend::Cuda, None);
        assert_eq!(manager.installed_backend(), None);
        fixture_record(
            installer,
            LlamaBackend::Cuda,
            Some(cuda::BUILDS[0].libraries.sha256),
        );
        assert_eq!(
            manager.installed_backend(),
            None,
            "missing companion files must not count as installed"
        );
        fixture_record(installer, LlamaBackend::Cuda, Some("system"));
        assert_eq!(manager.installed_backend().as_deref(), Some("CUDA"));
        manager.set_backend_preference("auto");
        assert_eq!(
            manager.installed_backend().as_deref(),
            Some("CPU"),
            "Auto does not promote unvalidated CUDA"
        );
    }

    #[test]
    fn cuda_is_a_gpu_for_ask_and_notes() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings::default();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &settings);
        let think = crate::ThinkClient::new(&manager, &settings).unwrap();
        assert!(think.runs_on_cpu());
        *manager.shared.installer.active.lock() = Some(LlamaBackend::Cuda);
        assert!(!think.runs_on_cpu());
        *manager.shared.installer.active.lock() = Some(LlamaBackend::Cpu);
        assert!(think.runs_on_cpu());
    }

    #[test]
    fn changing_backend_invalidates_resolution_and_requires_next_lease_to_switch() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        *manager.shared.installer.active.lock() = Some(LlamaBackend::Cpu);
        manager.set_backend_preference("cuda");
        assert_eq!(*manager.shared.installer.active.lock(), None);
        assert!(manager.shared.installer.accepts_backend(LlamaBackend::Cpu));
        assert!(manager.shared.installer.accepts_backend(LlamaBackend::Cuda));
        fixture_record(
            &manager.shared.installer,
            LlamaBackend::Cuda,
            Some("system"),
        );
        assert!(!manager.shared.installer.accepts_backend(LlamaBackend::Cpu));
        manager.set_backend_preference("vulkan");
        assert!(!manager.shared.installer.accepts_backend(LlamaBackend::Cpu));
        assert!(!manager.shared.installer.accepts_backend(LlamaBackend::Cuda));
        manager.set_backend_preference("auto");
        assert!(!manager.shared.installer.accepts_backend(LlamaBackend::Cuda));
        assert!(
            manager
                .shared
                .installer
                .accepts_backend(LlamaBackend::Vulkan)
        );
    }

    #[test]
    fn offload_confirmation_survives_startup_log_truncation() {
        let mut tail = OutputTail::default();
        tail.keep("load_tensors: offloaded 0/33 layers to GPU");
        assert!(!tail.gpu_offloaded);
        tail.keep("0.02.021.855 I load_tensors: offloaded 25/25 layers to GPU");
        for _ in 0..100 {
            tail.keep("other startup line");
        }
        assert!(tail.gpu_offloaded);
        assert!(!confirms_gpu_offload("offloaded nope/33 layers to GPU"));
        assert!(!confirms_gpu_offload("offloaded 33/33 layers to CPU"));
    }

    #[cfg(unix)]
    fn probe_script(exit: u8) -> String {
        format!(
            "#!/bin/sh\nprintf 'Available devices:\\n  CUDA0: Test NVIDIA GPU (8192 MiB, 8000 MiB free)\\n'\nexit {exit}\n"
        )
    }

    #[cfg(unix)]
    fn wait_until_runnable(path: &Path) {
        for _ in 0..500 {
            let run = std::process::Command::new(path)
                .arg("--version")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            if !run.as_ref().is_err_and(transient_exec_busy) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[cfg(unix)]
    fn fake_gpu_server(dir: &Path, exit: u8) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let binary = dir.join("probe-server");
        std::fs::write(&binary, probe_script(exit)).unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        wait_until_runnable(&binary);
        binary
    }

    #[cfg(unix)]
    fn seed_archive(dir: &Path, asset: &RuntimeAsset, files: &[(&str, &[u8])]) {
        std::fs::create_dir_all(dir).unwrap();
        let path = dir.join(asset.name);
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            std::fs::File::create(&path).unwrap(),
            flate2::Compression::fast(),
        ));
        for (name, contents) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(contents.len() as u64);
            header.set_mode(0o755);
            builder
                .append_data(&mut header, format!("upstream/{name}"), *contents)
                .unwrap();
        }
        let file = builder.into_inner().unwrap().finish().unwrap();
        file.set_len(asset.size).unwrap();
        download::write_sidecar(&path, asset.sha256).unwrap();
    }

    fn older_install(root: &Path, tag: &str) -> PathBuf {
        let folder = root.join(format!("b11669-{tag}"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("install.json"), b"{}").unwrap();
        folder
    }

    fn manager_with(dir: &Path, backend: &str) -> RuntimeManager {
        let settings = Settings {
            llama_backend: backend.into(),
            ..Settings::default()
        };
        RuntimeManager::new(LibraryPaths::new(dir), &settings)
    }

    #[test]
    fn folder_and_archive_names_give_their_build() {
        for (name, build) in [
            ("b13604-ubuntu-x64", Some("b13604")),
            ("b11669-win-cuda-13.4-x64", Some("b11669")),
            ("llama-b11669-bin-ubuntu-x64.tar.gz", Some("b11669")),
            ("llama-b11669-bin-ubuntu-x64.tar.gz.part", Some("b11669")),
            (
                "cudart-llama-b11669-bin-ubuntu-cuda-13.4-x64.tar.gz",
                Some("b11669"),
            ),
            ("cudart-llama-bin-win-cuda-13.4-x64.zip", None),
            (".downloads", None),
            (".staging-0123", None),
            ("backend.json", None),
            ("b-ubuntu-x64", None),
        ] {
            assert_eq!(build_in_name(name), build, "{name}");
        }
    }

    #[test]
    fn only_an_older_install_makes_an_update_pending() {
        let dir = tempfile::tempdir().unwrap();
        for backend in ["auto", "cpu", "vulkan", "cuda"] {
            let manager = manager_with(dir.path(), backend);
            assert!(!manager.update_pending(), "nothing installed: {backend}");
        }

        let manager = manager_with(dir.path(), "auto");
        let root = manager.shared.installer.root();
        for name in [".staging-1", ".downloads", "b11669-ubuntu-x64"] {
            std::fs::create_dir_all(root.join(name)).unwrap();
        }
        assert!(!manager.update_pending());
        assert!(manager.has_other_builds());

        older_install(&root, "ubuntu-x64");
        for backend in ["auto", "cpu", "vulkan", "cuda"] {
            let manager = manager_with(dir.path(), backend);
            assert!(manager.update_pending(), "older install: {backend}");
        }

        manager.uninstall().unwrap();
        assert!(!manager.update_pending());
    }

    #[test]
    fn a_failed_update_keeps_the_older_install() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager_with(dir.path(), "auto");
        let older = older_install(&manager.shared.installer.root(), "ubuntu-x64");
        let error = manager
            .install_for_built_in_models(
                &Settings::default(),
                &AtomicBool::new(true),
                &mut |_, _| {},
            )
            .unwrap_err();
        assert!(format!("{error:#}").contains("ancel"), "{error:#}");
        assert!(!manager.remove_other_builds());
        assert!(older.join("install.json").is_file());
        assert!(manager.update_pending());
    }

    #[test]
    #[cfg(unix)]
    fn an_update_replaces_the_older_runtime_and_leaves_cuda_to_setup() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            llama_backend: "cuda".into(),
            ..Settings::default()
        };
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &settings);
        let installer = &manager.shared.installer;
        let root = installer.root();
        let older = older_install(&root, "ubuntu-cuda-13.4-x64");
        std::fs::write(
            root.join("backend.json"),
            br#"{"build":"b11669","backend":"cpu"}"#,
        )
        .unwrap();
        let downloads = root.join(".downloads");
        let cpu = asset(LlamaBackend::Cpu).unwrap();
        let server = probe_script(0);
        seed_archive(&downloads, cpu, &[(SERVER_BINARY, server.as_bytes())]);
        let interrupted =
            downloads.join("cudart-llama-b11669-bin-ubuntu-cuda-13.4-x64.tar.gz.part");
        std::fs::write(&interrupted, b"partial").unwrap();
        let resumable = downloads.join(format!("{}.part", cuda::BUILDS[0].libraries.name));
        std::fs::write(&resumable, b"partial").unwrap();
        assert!(manager.update_pending());

        manager
            .install_for_built_in_models(&settings, &AtomicBool::new(false), &mut |_, _| {})
            .unwrap();

        assert_eq!(manager.usable_backend().as_deref(), Some("CPU"));
        assert!(!manager.update_pending());
        assert_eq!(manager.installed_backend(), None, "CUDA still needs setup");
        assert!(installer.record(LlamaBackend::Cuda).is_none());
        assert_eq!(installer.saved_choice().unwrap().backend, LlamaBackend::Cpu);

        assert!(
            manager.remove_other_builds(),
            "a selected CUDA setup was taken away"
        );
        assert!(!older.exists());
        assert!(!interrupted.exists());
        assert!(resumable.exists());
        assert!(installer.folder(cpu).join("install.json").is_file());
        assert!(!manager.has_other_builds());
    }

    #[test]
    #[cfg(unix)]
    fn removing_other_builds_skips_a_folder_a_helper_runs_from() {
        let dir = tempfile::tempdir().unwrap();
        let manager = manager_with(dir.path(), "cpu");
        let installer = &manager.shared.installer;
        let root = installer.root();
        let cpu = asset(LlamaBackend::Cpu).unwrap();
        let server = probe_script(0);
        seed_archive(
            &root.join(".downloads"),
            cpu,
            &[(SERVER_BINARY, server.as_bytes())],
        );
        installer
            .install(LlamaBackend::Cpu, &AtomicBool::new(false), &mut |_, _| {})
            .unwrap();
        let busy = older_install(&root, "ubuntu-x64");
        let idle = older_install(&root, "ubuntu-vulkan-x64");
        let marker = marker_path(&installer.paths, Role::Main.port());
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(
            &marker,
            serde_json::to_vec(&ServerMarker {
                pid: std::process::id(),
                port: Role::Main.port(),
                binary_path: busy.join("llama-server").to_string_lossy().into(),
                model_path: "m.gguf".into(),
                context_tokens: 2048,
                extra_args: Vec::new(),
                authentication_token: "t".into(),
                owner_pid: Some(std::process::id()),
                gpu_offloaded: false,
                total_vram_mib: None,
            })
            .unwrap(),
        )
        .unwrap();
        assert!(read_marker(&installer.paths, Role::Main.port()).is_some());

        assert!(!manager.remove_other_builds());
        assert!(busy.exists());
        assert!(!idle.exists());
    }

    #[test]
    #[cfg(unix)]
    fn fresh_cuda_files_survive_a_failed_final_probe() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            llama_backend: "cuda".into(),
            ..Settings::default()
        };
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &settings);
        let installer = &manager.shared.installer;
        let downloads = installer.root().join(".downloads");
        let build = &cuda::BUILDS[1];
        let busy = probe_script(1);
        seed_archive(
            &downloads,
            &build.server,
            &[
                (SERVER_BINARY, busy.as_bytes()),
                ("libggml-cuda.so", b"fixture"),
            ],
        );
        let libraries: Vec<(&str, &[u8])> = build
            .library_names
            .iter()
            .map(|name| (*name, b"fixture library".as_slice()))
            .collect();
        seed_archive(&downloads, &build.libraries, &libraries);

        let (record, binary) = installer
            .download_and_unpack(&build.server, &AtomicBool::new(false), &mut |_, _| {})
            .unwrap();
        assert!(record.cuda_unverified);
        assert_eq!(
            record.cuda_libraries.as_deref(),
            Some(build.libraries.sha256)
        );
        assert!(binary.parent().is_some_and(|dir| build.complete(dir)));
        assert_eq!(
            std::fs::read_dir(&downloads).unwrap().count(),
            0,
            "completed archives are removed"
        );
        assert!(!installer.cuda_ready());
        assert_eq!(manager.installed_backend(), None);

        let retry = |manager: &RuntimeManager| {
            manager.ensure_runtime(&settings, &AtomicBool::new(false), &mut |_, _| {
                panic!("downloaded again")
            })
        };
        let error = retry(&manager).unwrap_err();
        assert!(
            format!("{error:#}").contains("CUDA could not initialize"),
            "{error:#}"
        );
        assert!(!installer.cuda_ready());
        std::fs::write(&binary, probe_script(0)).unwrap();
        wait_until_runnable(&binary);
        retry(&manager).unwrap();
        assert!(installer.cuda_ready());
        assert_eq!(manager.installed_backend().as_deref(), Some("CUDA"));
        assert_eq!(manager.usable_backend().as_deref(), Some("CUDA"));
    }

    #[test]
    #[cfg(unix)]
    fn working_system_cuda_skips_the_companion_download() {
        let dir = tempfile::tempdir().unwrap();
        let binary = fake_gpu_server(dir.path(), 0);
        let manager = RuntimeManager::new(
            LibraryPaths::new(dir.path().join("library")),
            &Settings::default(),
        );
        let mut progress_called = false;
        let (libraries, checked) = manager
            .shared
            .installer
            .prepare_cuda(
                &binary,
                &cuda::BUILDS[0],
                &AtomicBool::new(false),
                &mut |_, _| progress_called = true,
            )
            .unwrap();
        assert_eq!(libraries, "system");
        assert!(checked.is_ok());
        assert!(!progress_called);
        assert!(
            !manager.shared.installer.root().exists(),
            "system reuse must not create downloads"
        );
    }

    #[test]
    #[cfg(unix)]
    fn unsuccessful_gpu_probe_is_rejected_even_if_it_prints_a_device() {
        let dir = tempfile::tempdir().unwrap();
        let binary = fake_gpu_server(dir.path(), 1);
        assert!(probe_gpu(&binary, LlamaBackend::Cuda).is_err());
    }

    const MISSING_GOMP: &str = "llama-server needs libgomp.so.1, which isn't installed. Install the package that provides it (libgomp1 on Debian, Ubuntu and openSUSE; libgomp on Fedora and Arch), then try again.";

    #[cfg(unix)]
    const MISSING_GOMP_SERVER: &str = "#!/bin/sh\necho \"$0: error while loading shared libraries: libgomp.so.1: cannot open shared object file: No such file or directory\" >&2\nexit 127\n";

    #[test]
    fn missing_system_libraries_say_what_to_install() {
        assert_eq!(STATUS_DLL_NOT_FOUND, -1_073_741_515);
        let redist = missing_library(Some(STATUS_DLL_NOT_FOUND), "", false).unwrap();
        assert_eq!(
            redist,
            "llama-server needs the Microsoft Visual C++ Redistributable (x64), which isn't installed. Install it from https://aka.ms/vc14/vc_redist.x64.exe, then try again."
        );
        let other = missing_library(Some(STATUS_DLL_NOT_FOUND), "", true).unwrap();
        assert!(
            other.contains("0xC0000135") && other.contains("download it again"),
            "{other}"
        );

        let loader = "/root/.local/share/LokalBot/runtimes/llama-cpp/b11669-ubuntu-x64/llama-b11669/llama-server: error while loading shared libraries: libgomp.so.1: cannot open shared object file: No such file or directory";
        assert_eq!(
            missing_library(Some(127), loader, true).as_deref(),
            Some(MISSING_GOMP)
        );
        assert_eq!(
            missing_library(
                Some(127),
                "x: error while loading shared libraries: libfoo.so.3: cannot open shared object file",
                true
            )
            .as_deref(),
            Some(
                "llama-server needs libfoo.so.3, which isn't installed. Install the package that provides it, then try again."
            )
        );
        assert!(
            missing_library(
                None,
                "a: error while loading shared libraries: libvulkan.so.1: x",
                true
            )
            .unwrap()
            .contains("vulkan-icd-loader on Arch")
        );

        assert_eq!(
            missing_library(Some(1), "error: failed to load model 'x.gguf'", false),
            None
        );
        assert_eq!(missing_library(None, "", false), None);
    }

    #[test]
    fn bundled_vc_runtime_is_placed_and_refreshed_beside_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let bundled = dir.path().join(VC_RUNTIME_DIR);
        let server = dir.path().join("runtime");
        std::fs::create_dir_all(&bundled).unwrap();
        std::fs::create_dir_all(&server).unwrap();
        for name in VC_RUNTIME_DLLS {
            std::fs::write(bundled.join(name), format!("{name} 14.44")).unwrap();
        }
        let read = |name: &str| std::fs::read_to_string(server.join(name)).unwrap();

        deploy_vc_runtime(&bundled, &server);
        for name in VC_RUNTIME_DLLS {
            assert_eq!(read(name), format!("{name} 14.44"));
        }
        std::fs::write(bundled.join("msvcp140.dll"), "msvcp140.dll 14.51").unwrap();
        deploy_vc_runtime(&bundled, &server);
        assert_eq!(read("msvcp140.dll"), "msvcp140.dll 14.51");
        assert_eq!(read("vcruntime140.dll"), "vcruntime140.dll 14.44");
        let mut names: Vec<String> = std::fs::read_dir(&server)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, VC_RUNTIME_DLLS);
    }

    #[test]
    #[cfg(unix)]
    fn setup_names_a_missing_system_library_and_installs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let installer = &manager.shared.installer;
        let asset = asset(LlamaBackend::Cpu).unwrap();
        seed_archive(
            &installer.root().join(".downloads"),
            asset,
            &[(SERVER_BINARY, MISSING_GOMP_SERVER.as_bytes())],
        );
        let error = installer
            .download_and_unpack(asset, &AtomicBool::new(false), &mut |_, _| {})
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("Local LLM server failed to start: {MISSING_GOMP}")
        );
        assert!(installer.record(LlamaBackend::Cpu).is_none());
        assert!(!installer.folder(asset).exists());
    }

    #[test]
    #[cfg(unix)]
    fn startup_failure_names_a_missing_system_library() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let server = ServerInner {
            role: Role::Main,
            port,
            token: new_token(),
            installer: manager.shared.installer.clone(),
            state: Mutex::new(ServerState {
                phase: Phase::Stopped,
                leases: 0,
                held_open: 0,
                idle_since: None,
                desired: None,
            }),
            failed_unified: Mutex::new(None),
            disabled_optional_drafts: Mutex::new(std::collections::HashSet::new()),
            #[cfg(test)]
            draft_override: Mutex::new(None),
            changed: Condvar::new(),
        };
        let binary = dir.path().join(SERVER_BINARY);
        std::fs::write(&binary, MISSING_GOMP_SERVER).unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        wait_until_runnable(&binary);
        let record = InstallRecord {
            build: LLAMA_BUILD.into(),
            asset: "test".into(),
            sha256: String::new(),
            backend: LlamaBackend::Cpu,
            server: SERVER_BINARY.into(),
            version: String::new(),
            flags: Vec::new(),
            probe: PROBE_VERSION,
            cuda_libraries: None,
            cuda_unverified: false,
        };
        let Err(error) = server.launch(
            "test",
            Path::new("test.gguf"),
            None,
            LlamaBackend::Cpu,
            &record,
            &binary,
            false,
        ) else {
            panic!("a server without libgomp started");
        };
        assert_eq!(
            error.to_string(),
            format!("Local LLM server failed to start: {MISSING_GOMP}")
        );
    }

    fn running_server(manager: &RuntimeManager, model: &ModelEntry) -> Arc<ServerInner> {
        let path = catalog::model_path(manager.paths(), model);
        Arc::new(ServerInner {
            role: Role::Main,
            port: 9,
            token: new_token(),
            installer: manager.shared.installer.clone(),
            state: Mutex::new(ServerState {
                phase: Phase::Running(Box::new(Running {
                    pid: std::process::id(),
                    child: None,
                    borrowed: true,
                    model_path: path,
                    projector_path: None,
                    model_id: model.id.to_string(),
                    binary: PathBuf::new(),
                    token: "t".into(),
                    tail: Default::default(),
                    backend: LlamaBackend::Cpu,
                    unified: false,
                    tool_calling: false,
                })),
                leases: 0,
                held_open: 0,
                idle_since: None,
                desired: None,
            }),
            failed_unified: Mutex::new(None),
            disabled_optional_drafts: Mutex::new(std::collections::HashSet::new()),
            #[cfg(test)]
            draft_override: Mutex::new(None),
            changed: Condvar::new(),
        })
    }

    #[test]
    fn another_model_is_refused_at_once_while_an_open_task_holds_one() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let loaded = catalog::entry("qwen3.5-4b").unwrap();
        let other = catalog::entry("qwen3.5-0.8b").unwrap();
        let server = running_server(&manager, loaded);
        let loaded_path = catalog::model_path(manager.paths(), loaded);
        let other_path = catalog::model_path(manager.paths(), other);

        let task = server
            .lease_path(loaded.id, &loaded_path, None, true, false)
            .unwrap();
        let asked = Instant::now();
        let Err(refused) = server.lease_path(other.id, &other_path, None, false, false) else {
            panic!("the model changed under an open task");
        };
        assert!(
            asked.elapsed() < Duration::from_millis(500),
            "it waited for the task"
        );
        assert_eq!(
            refused.to_string(),
            format!(
                "An open Agent Mode task is keeping {} loaded, so the built-in model can't be changed. Close that task, then try again.",
                loaded.display_name
            )
        );
        drop(
            server
                .lease_path(loaded.id, &loaded_path, None, false, false)
                .unwrap(),
        );
        assert_eq!(server.state.lock().held_open, 1);
        drop(task);
        let state = server.state.lock();
        assert_eq!((state.leases, state.held_open), (0, 0));
    }

    #[test]
    fn cancelled_cuda_setup_does_not_probe_or_download() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let error = manager
            .shared
            .installer
            .prepare_cuda(
                Path::new("nonexistent"),
                &cuda::BUILDS[0],
                &AtomicBool::new(true),
                &mut |_, _| panic!("download after cancellation"),
            )
            .unwrap_err();
        assert!(crate::error::is_cancelled(&error));
        assert!(!manager.shared.installer.root().exists());
    }

    #[test]
    fn intact_cuda_install_is_reused_without_probing_or_downloading() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let installer = &manager.shared.installer;
        let folder = fixture_record(installer, LlamaBackend::Cuda, Some("system"));
        let before = std::fs::read(folder.join("install.json")).unwrap();
        for _ in 0..2 {
            installer
                .install(LlamaBackend::Cuda, &AtomicBool::new(false), &mut |_, _| {
                    panic!("unexpected download")
                })
                .unwrap();
        }
        assert_eq!(std::fs::read(folder.join("install.json")).unwrap(), before);
        assert!(!installer.root().join(".downloads").exists());
    }

    #[test]
    fn shadow_requires_an_installed_runtime_for_speech_and_drafts() {
        for backend in ["cpu", "cuda", "vulkan", "auto"] {
            let dir = tempfile::tempdir().unwrap();
            let settings = Settings {
                llama_backend: backend.into(),
                ..Settings::default()
            };
            let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &settings);
            for role in [Role::Main, Role::QwenAsr] {
                let result = manager.server(role).inner.lease_with_runtime(
                    "test",
                    Path::new("missing.gguf"),
                    None,
                    false,
                    false,
                    false,
                );
                assert!(result.is_err());
                assert!(!manager.shared.installer.root().exists());
            }
        }
    }

    #[test]
    fn all_cuda_roles_require_explicit_setup_without_hidden_downloads() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            llama_backend: "cuda".into(),
            ..Settings::default()
        };
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &settings);
        for role in Role::ALL {
            let error = manager
                .server(role)
                .inner
                .start(
                    "test",
                    Path::new("missing.gguf"),
                    None,
                    role.downloads_runtime(),
                    false,
                )
                .err()
                .unwrap();
            assert!(
                error.to_string().contains("Download it under Settings"),
                "{error:#}"
            );
        }
        assert!(!manager.shared.installer.root().exists());
    }

    #[test]
    #[cfg(unix)]
    fn gpu_probe_success_and_failure_are_cached_until_explicit_retry() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(
            LibraryPaths::new(dir.path().join("library")),
            &Settings::default(),
        );
        let binary = fake_gpu_server(dir.path(), 0);
        let first = manager
            .shared
            .installer
            .device(&binary, LlamaBackend::Cuda)
            .unwrap();
        fake_gpu_server(dir.path(), 1);
        assert_eq!(
            manager
                .shared
                .installer
                .device(&binary, LlamaBackend::Cuda)
                .unwrap(),
            first
        );
        manager.shared.installer.launch_failed(&binary);
        assert!(
            manager
                .shared
                .installer
                .device(&binary, LlamaBackend::Cuda)
                .is_err()
        );
        fake_gpu_server(dir.path(), 0);
        manager.shared.installer.launch_failed(&binary);
        assert!(
            manager
                .shared
                .installer
                .device(&binary, LlamaBackend::Cuda)
                .is_err(),
            "failed probes remain cached"
        );
        manager.shared.installer.devices.lock().clear();
        assert!(
            manager
                .shared
                .installer
                .device(&binary, LlamaBackend::Cuda)
                .is_ok()
        );
    }

    #[test]
    fn cuda_reclaim_checks_expert_placement_against_reported_capacity() {
        let flags = ["--cpu-moe".into(), "--moe-cache-mib".into()];
        let model = "qwen4-35b-a3b";
        let mut marker: ServerMarker = serde_json::from_value(serde_json::json!({
            "pid": 123, "port": 17872, "binaryPath": "llama-server", "modelPath": "test.gguf",
            "authenticationToken": "fixture", "contextTokens": 4096, "gpuOffloaded": true,
            "extraArgs": ["--cpu-moe", "--moe-cache-mib", "2560"]
        }))
        .unwrap();
        marker.extra_args.extend(cuda_launch_args("CUDA0"));
        let matches = |m: &ServerMarker| m.matches_cuda_launch(Role::Main, &flags, model, &[]);
        assert!(!matches(&marker));
        marker.total_vram_mib = Some(8_192);
        assert!(!matches(&marker));
        marker.extra_args.drain(1..3);
        assert!(matches(&marker));
        marker.total_vram_mib = Some(16_384);
        assert!(!matches(&marker));
        marker
            .extra_args
            .splice(1..1, ["--moe-cache-mib".into(), "10752".into()]);
        assert!(matches(&marker));
        marker.extra_args[2] = "invalid".into();
        assert!(!matches(&marker));
    }

    #[test]
    fn healthy_cuda_helper_is_reclaimed_before_a_failed_probe() {
        use std::io::{Read as _, Write as _};
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let inner = manager.server(Role::Autocomplete).inner.clone();
        let server = ServerInner {
            role: Role::Autocomplete,
            port,
            token: new_token(),
            installer: inner.installer.clone(),
            state: Mutex::new(ServerState {
                phase: Phase::Stopped,
                leases: 0,
                held_open: 0,
                idle_since: None,
                desired: None,
            }),
            failed_unified: Mutex::new(None),
            disabled_optional_drafts: Mutex::new(std::collections::HashSet::new()),
            #[cfg(test)]
            draft_override: Mutex::new(None),
            changed: Condvar::new(),
        };
        let binary = std::env::current_exe().unwrap();
        let folder = fixture_record(&inner.installer, LlamaBackend::Cuda, Some("system"));
        let record: InstallRecord =
            serde_json::from_slice(&std::fs::read(folder.join("install.json")).unwrap()).unwrap();
        let mut args = Role::Autocomplete.extra_args(&record.flags, record.backend);
        args.extend(cuda_launch_args("CUDA0"));
        write_marker(
            manager.paths(),
            &ServerMarker {
                pid: std::process::id(),
                port,
                binary_path: binary.to_string_lossy().into(),
                model_path: "test.gguf".into(),
                context_tokens: 4096,
                extra_args: args,
                authentication_token: "test-token".into(),
                owner_pid: Some(1),
                gpu_offloaded: true,
                total_vram_mib: None,
            },
        );
        let stop = Arc::new(AtomicBool::new(false));
        let stop_listener = stop.clone();
        let thread = std::thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + Duration::from_secs(30);
            while !stop_listener.load(Ordering::Relaxed) && Instant::now() < deadline {
                if let Ok((mut stream, _)) = listener.accept() {
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 1024];
                    while buf.len() < 4096 && !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                    }
                    stream
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                        )
                        .unwrap();
                    let _ = stream.flush();
                    let _ = stream.shutdown(std::net::Shutdown::Write);
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        inner
            .installer
            .devices
            .lock()
            .insert(binary.clone(), Err("GPU is busy".into()));
        let result = server.launch(
            "test",
            Path::new("test.gguf"),
            None,
            LlamaBackend::Cuda,
            &record,
            &binary,
            false,
        );
        stop.store(true, Ordering::Relaxed);
        thread.join().unwrap();
        let running = result.unwrap();
        assert_eq!(running.pid, std::process::id());
        assert!(running.child.is_none());
        assert!(inner.installer.devices.lock()[&binary].is_err());
    }

    #[test]
    fn reclaim_removes_mismatched_self_pid_marker_without_terminating_self() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        let manager = RuntimeManager::new(paths.clone(), &Settings::default());
        let inner = &manager.server(Role::Autocomplete).inner;
        let binary = std::env::current_exe().unwrap();
        write_marker(
            &paths,
            &ServerMarker {
                pid: std::process::id(),
                port: inner.port,
                binary_path: binary.to_string_lossy().into(),
                model_path: "other.gguf".into(),
                context_tokens: 4096,
                extra_args: vec![],
                authentication_token: "test-token".into(),
                owner_pid: None,
                gpu_offloaded: false,
                total_vram_mib: None,
            },
        );
        let reclaimed = inner
            .reclaim(
                "test",
                Path::new("test.gguf"),
                None,
                &binary,
                4096,
                &[],
                LlamaBackend::Cpu,
                false,
                false,
            )
            .unwrap();
        assert!(reclaimed.is_none());
        assert!(read_marker(&paths, inner.port).is_none());
    }

    #[test]
    fn completed_archive_is_cleaned_after_final_failure() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("cuda.tar.gz");
        std::fs::write(&archive, b"archive").unwrap();
        let sidecar = download::sidecar_path(&archive);
        std::fs::write(&sidecar, b"digest").unwrap();
        let fail = || -> Result<()> {
            let _cleanup = CompletedArchive(archive.clone());
            Err(anyhow!("final probe failed"))
        };
        assert!(fail().is_err());
        assert!(!archive.exists() && !sidecar.exists());
    }

    #[test]
    fn storage_includes_unselected_and_incomplete_cuda_files() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        fixture_record(&manager.shared.installer, LlamaBackend::Cuda, None);
        assert_eq!(manager.installed_backend(), None);
        let stored = manager.storage();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].name, "CUDA 13.5");
        assert!(stored[0].bytes > 0);
        manager.uninstall().unwrap();
        assert!(manager.storage().is_empty());
    }

    #[test]
    fn output_tail_keeps_startup_lines_then_only_crashes() {
        let mut tail = OutputTail::default();
        tail.keep("0.00.077.284 E gguf_init_from_reader: failed to read magic\n");
        tail.keep("main: exiting");
        assert_eq!(
            tail.reason().as_deref(),
            Some("gguf_init_from_reader: failed to read magic")
        );
        tail.ready = true;
        tail.keep("request: {\"prompt\": \"private words\"}");
        tail.keep("ggml_assert failed");
        assert!(!tail.lines.iter().any(|l| l.contains("private")));
        assert_eq!(
            tail.lines.last().map(String::as_str),
            Some("ggml_assert failed")
        );
        for i in 0..20 {
            tail.keep(&format!("abort {i}"));
        }
        assert_eq!(tail.lines.len(), TAIL_LINES);
    }

    #[test]
    fn tokens_are_64_hex() {
        let token = new_token();
        assert_eq!(token.len(), 64);
        assert!(
            token
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_ne!(token, new_token());
    }

    #[test]
    fn llama_server_args_uses_api_key_file_and_never_puts_secret_on_argv() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        let token = new_token();
        let token_file = launch_token_file_path(&paths, 17_872);
        let guard = {
            lokalbot_core::access::write_secret_atomic(
                &token_file,
                format!("{token}\n").as_bytes(),
            )
            .unwrap();
            TokenFileGuard(token_file.clone())
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&token_file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let args = llama_server_args(
            Path::new("/models/qwen.gguf"),
            17_872,
            32_768,
            &["--jinja".into(), "--no-webui".into()],
            &token_file,
            &["--parallel".into(), "2".into()],
        );
        assert!(!args.contains(&"--api-key".to_string()));
        assert!(!args.contains(&token));
        let flag_idx = args.iter().position(|a| a == "--api-key-file").unwrap();
        assert_eq!(args[flag_idx + 1], token_file.to_string_lossy());
        drop(guard);
        assert!(!token_file.exists());
    }

    #[test]
    fn token_files_are_named_per_launch_and_only_dead_owners_are_swept() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        let first = launch_token_file_path(&paths, 17_872);
        let second = launch_token_file_path(&paths, 17_872);
        assert_ne!(first, second);
        let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(
            token_file_owner(&name(&first), 17_872),
            Some(std::process::id())
        );
        assert_eq!(token_file_owner(&name(&first), 1_787), None);
        assert_eq!(token_file_owner("llama-server-17872.json", 17_872), None);

        let dead = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--list")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let dead_pid = dead.id();
        let mut dead = dead;
        dead.wait().unwrap();
        let stale = dir
            .path()
            .join(format!("llama-server-17872-{dead_pid}-0123abcd.token"));
        let live_other = dir
            .path()
            .join(format!("llama-server-17873-{dead_pid}-0123abcd.token"));
        for file in [&first, &second, &stale, &live_other] {
            std::fs::write(file, b"t\n").unwrap();
        }
        remove_stale_token_files(&paths, 17_872);
        assert!(first.exists() && second.exists());
        assert!(live_other.exists());
        assert_eq!(stale.exists(), process::pid_alive(dead_pid));
    }

    #[cfg(unix)]
    #[test]
    fn restarts_in_one_process_keep_the_token_and_use_a_fresh_token_file() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let log = dir.path().join("launches.log");
        let binary = dir.path().join(SERVER_BINARY);
        let script = format!(
            "#!/bin/sh\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = --api-key-file ]; then\n    printf '%s %s\\n' \"$2\" \"$(cat \"$2\")\" >> '{}'\n  fi\n  shift\ndone\nexit 3\n",
            log.display()
        );
        std::fs::write(&binary, script).unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        wait_until_runnable(&binary);
        let record = InstallRecord {
            build: LLAMA_BUILD.into(),
            asset: "test".into(),
            sha256: String::new(),
            backend: LlamaBackend::Cpu,
            server: SERVER_BINARY.into(),
            version: String::new(),
            flags: Vec::new(),
            probe: PROBE_VERSION,
            cuda_libraries: None,
            cuda_unverified: false,
        };
        let server_on = |port: u16| ServerInner {
            role: Role::Main,
            port,
            token: new_token(),
            installer: manager.shared.installer.clone(),
            state: Mutex::new(ServerState {
                phase: Phase::Stopped,
                leases: 0,
                held_open: 0,
                idle_since: None,
                desired: None,
            }),
            failed_unified: Mutex::new(None),
            disabled_optional_drafts: Mutex::new(std::collections::HashSet::new()),
            #[cfg(test)]
            draft_override: Mutex::new(None),
            changed: Condvar::new(),
        };
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let this_process = server_on(port);
        let other_process = server_on(port);
        for server in [&this_process, &this_process, &other_process] {
            assert!(
                server
                    .launch(
                        "test",
                        Path::new("test.gguf"),
                        None,
                        LlamaBackend::Cpu,
                        &record,
                        &binary,
                        false,
                    )
                    .is_err()
            );
        }

        let launches: Vec<(String, String)> = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(|line| {
                let (file, token) = line.split_once(' ').unwrap();
                (file.to_string(), token.to_string())
            })
            .collect();
        assert_eq!(launches.len(), 3);
        assert_eq!(launches[0].1, this_process.token);
        assert_eq!(launches[1].1, this_process.token);
        assert_eq!(launches[2].1, other_process.token);
        assert_ne!(this_process.token, other_process.token);
        assert_ne!(launches[0].0, launches[1].0);
        assert_ne!(launches[1].0, launches[2].0);
        for (file, _) in &launches {
            assert!(Path::new(file).starts_with(dir.path()));
            assert!(!Path::new(file).exists());
        }
    }

    #[test]
    fn markers_round_trip_and_stale_ones_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        let manager = RuntimeManager::new(paths.clone(), &Settings::default());
        let inner = &manager.server(Role::Main).inner;
        let marker = ServerMarker {
            pid: 4_000_000_000,
            port: inner.port,
            binary_path: "/nonexistent/llama-server".into(),
            model_path: "/nonexistent/m.gguf".into(),
            context_tokens: 32_768,
            extra_args: vec![],
            authentication_token: new_token(),
            owner_pid: Some(1),
            gpu_offloaded: false,
            total_vram_mib: None,
        };
        write_marker(&paths, &marker);
        assert_eq!(read_marker(&paths, inner.port), Some(marker.clone()));
        let json = std::fs::read_to_string(marker_path(&paths, inner.port)).unwrap();
        assert!(json.contains("\"ownerPID\"") && json.contains("\"authenticationToken\""));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(marker_path(&paths, inner.port))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let reclaimed = inner
            .reclaim(
                "m",
                Path::new("/nonexistent/m.gguf"),
                None,
                Path::new("/nonexistent/llama-server"),
                32_768,
                &[],
                LlamaBackend::Cpu,
                false,
                false,
            )
            .unwrap();
        assert!(reclaimed.is_none());
        assert!(read_marker(&paths, inner.port).is_none());
    }

    #[test]
    fn leasing_a_missing_model_fails_without_downloading() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let err = manager
            .main_server(catalog::entry("qwen3.5-0.8b").unwrap())
            .err()
            .unwrap();
        assert!(
            matches!(
                err.downcast_ref::<AiError>(),
                Some(AiError::ModelMissing(_))
            ),
            "{err}"
        );
        let qwen_err = manager
            .qwen_asr_server(
                "qwen3-asr-1.7b-lokalbot-v5",
                &dir.path().join("missing-decoder.gguf"),
                &dir.path().join("missing-projector.gguf"),
            )
            .err()
            .unwrap();
        assert!(
            matches!(
                qwen_err.downcast_ref::<AiError>(),
                Some(AiError::ModelMissing(_))
            ),
            "{qwen_err}"
        );
        assert!(!dir.path().join("runtimes").exists());
        assert_eq!(manager.installed_backend(), None);
        assert!(manager.statuses().iter().all(|s| !s.running));
    }

    #[test]
    fn main_supports_parallel_unified_kv_requires_gpu_and_probed_flag() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        assert!(!manager.main_supports_parallel_unified_kv());

        let vulkan_folder = fixture_record(&manager.shared.installer, LlamaBackend::Vulkan, None);
        *manager.shared.installer.active.lock() = Some(LlamaBackend::Vulkan);
        assert!(!manager.main_supports_parallel_unified_kv());

        let mut record: InstallRecord =
            serde_json::from_slice(&std::fs::read(vulkan_folder.join("install.json")).unwrap())
                .unwrap();
        record.flags.push("--kv-unified".into());
        std::fs::write(
            vulkan_folder.join("install.json"),
            serde_json::to_vec(&record).unwrap(),
        )
        .unwrap();
        assert!(manager.main_supports_parallel_unified_kv());

        let cpu_folder = fixture_record(&manager.shared.installer, LlamaBackend::Cpu, None);
        let mut cpu_record: InstallRecord =
            serde_json::from_slice(&std::fs::read(cpu_folder.join("install.json")).unwrap())
                .unwrap();
        cpu_record.flags.push("--kv-unified".into());
        std::fs::write(
            cpu_folder.join("install.json"),
            serde_json::to_vec(&cpu_record).unwrap(),
        )
        .unwrap();
        *manager.shared.installer.active.lock() = Some(LlamaBackend::Cpu);
        assert!(!manager.main_supports_parallel_unified_kv());
    }

    #[test]
    #[cfg(unix)]
    fn failed_vulkan_install_does_not_silently_downgrade_to_cpu() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            llama_backend: "auto".into(),
            ..Settings::default()
        };
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &settings);
        let installer = &manager.shared.installer;
        *installer.vulkan_loader_override.lock() = Some(true);
        let root = installer.root();
        let older = older_install(&root, "ubuntu-vulkan-x64");
        std::fs::write(
            root.join("backend.json"),
            br#"{"build":"b12110","backend":"vulkan","device":"AMD Radeon RX 6600 XT (8176 MiB, 7378 MiB free)"}"#,
        )
        .unwrap();

        let downloads = root.join(".downloads");
        let vulkan = asset(LlamaBackend::Vulkan).unwrap();
        seed_archive(&downloads, vulkan, &[("unrelated-file", b"broken")]);
        let cpu = asset(LlamaBackend::Cpu).unwrap();
        let cpu_server = "#!/bin/sh\necho 'version: test'\n";
        seed_archive(&downloads, cpu, &[(SERVER_BINARY, cpu_server.as_bytes())]);

        let err = manager
            .install_for_built_in_models(&settings, &AtomicBool::new(false), &mut |_, _| {})
            .unwrap_err();
        assert!(format!("{err:#}").contains(SERVER_BINARY), "{err:#}");
        assert!(installer.record(LlamaBackend::Cpu).is_none());
        assert!(manager.update_pending());
        assert!(!manager.remove_other_builds());
        assert!(older.exists());
        assert_eq!(
            installer.remembered_choice().unwrap().backend,
            LlamaBackend::Vulkan
        );
    }

    #[test]
    #[cfg(unix)]
    fn automatic_recovers_unconfirmed_cpu_install_when_vulkan_is_available() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            llama_backend: "auto".into(),
            ..Settings::default()
        };
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &settings);
        let installer = &manager.shared.installer;
        *installer.vulkan_loader_override.lock() = Some(true);
        let cpu_folder = fixture_record(installer, LlamaBackend::Cpu, None);
        std::fs::write(
            installer.root().join("backend.json"),
            br#"{"build":"b12110","backend":"vulkan","device":"AMD Radeon RX 6600 XT (8176 MiB, 7378 MiB free)"}"#,
        )
        .unwrap();

        assert!(manager.update_pending());

        let never = AtomicBool::new(false);
        let (borrowed, _, _) = installer
            .resolve(false, &never, &mut |_, _| panic!("background download"))
            .unwrap();
        assert_eq!(borrowed, LlamaBackend::Cpu);
        assert_eq!(*installer.active.lock(), None);

        let vulkan = asset(LlamaBackend::Vulkan).unwrap();
        let vk_server = "#!/bin/sh\nif [ \"$1\" = \"--list-devices\" ]; then\n  printf 'Available devices:\\n  Vulkan0: AMD Radeon RX 6600 XT (8176 MiB, 7378 MiB free)\\n'\nelse\n  echo 'version: test'\nfi\n";
        seed_archive(
            &installer.root().join(".downloads"),
            vulkan,
            &[(SERVER_BINARY, vk_server.as_bytes())],
        );

        manager
            .install_for_built_in_models(&settings, &never, &mut |_, _| {})
            .unwrap();

        assert_eq!(manager.usable_backend().as_deref(), Some("Vulkan"));
        assert_eq!(manager.installed_backend().as_deref(), Some("Vulkan"));
        assert!(!manager.update_pending());
        assert!(!installer.accepts_backend(LlamaBackend::Cpu));
        assert!(installer.accepts_backend(LlamaBackend::Vulkan));
        assert_eq!(
            installer.saved_choice().unwrap().backend,
            LlamaBackend::Vulkan
        );
        assert!(!cpu_folder.exists());

        let confirmed_dir = tempfile::tempdir().unwrap();
        let confirmed = RuntimeManager::new(LibraryPaths::new(confirmed_dir.path()), &settings);
        *confirmed.shared.installer.vulkan_loader_override.lock() = Some(true);
        fixture_record(&confirmed.shared.installer, LlamaBackend::Cpu, None);
        confirmed
            .shared
            .installer
            .save_choice(LlamaBackend::Cpu, None);
        assert!(!confirmed.update_pending());
    }

    #[test]
    #[cfg(unix)]
    fn vulkan_without_usable_gpu_falls_back_to_cpu_and_saves_choice() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            llama_backend: "auto".into(),
            ..Settings::default()
        };
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &settings);
        let installer = &manager.shared.installer;
        *installer.vulkan_loader_override.lock() = Some(true);

        let downloads = installer.root().join(".downloads");
        let vulkan = asset(LlamaBackend::Vulkan).unwrap();
        let llvmpipe_server = "#!/bin/sh\nif [ \"$1\" = \"--list-devices\" ]; then\n  printf 'Available devices:\\n  Vulkan0: llvmpipe (LLVM 17.0.6, 256 bits) (64000 MiB, 64000 MiB free)\\n'\nelse\n  echo 'version: test'\nfi\n";
        seed_archive(
            &downloads,
            vulkan,
            &[(SERVER_BINARY, llvmpipe_server.as_bytes())],
        );
        let cpu = asset(LlamaBackend::Cpu).unwrap();
        let cpu_server = "#!/bin/sh\necho 'version: test'\n";
        seed_archive(&downloads, cpu, &[(SERVER_BINARY, cpu_server.as_bytes())]);

        manager
            .install_for_built_in_models(&settings, &AtomicBool::new(false), &mut |_, _| {})
            .unwrap();

        assert_eq!(manager.usable_backend().as_deref(), Some("CPU"));
        assert!(installer.record(LlamaBackend::Vulkan).is_none());
        assert!(!installer.folder(vulkan).exists());
        assert_eq!(installer.saved_choice().unwrap().backend, LlamaBackend::Cpu);
        assert!(!manager.update_pending());
    }

    #[test]
    #[cfg(unix)]
    fn missing_vulkan_library_falls_back_to_cpu_while_missing_gomp_errors() {
        let vulkan = asset(LlamaBackend::Vulkan).unwrap();
        let cpu = asset(LlamaBackend::Cpu).unwrap();
        let cpu_server = "#!/bin/sh\necho 'version: test'\n";

        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            llama_backend: "auto".into(),
            ..Settings::default()
        };
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &settings);
        let installer = &manager.shared.installer;
        *installer.vulkan_loader_override.lock() = Some(true);
        let downloads = installer.root().join(".downloads");
        let missing_vk = "#!/bin/sh\necho \"$0: error while loading shared libraries: libvulkan.so.1: cannot open shared object file: No such file or directory\" >&2\nexit 127\n";
        seed_archive(
            &downloads,
            vulkan,
            &[(SERVER_BINARY, missing_vk.as_bytes())],
        );
        seed_archive(&downloads, cpu, &[(SERVER_BINARY, cpu_server.as_bytes())]);

        manager
            .install_for_built_in_models(&settings, &AtomicBool::new(false), &mut |_, _| {})
            .unwrap();
        assert_eq!(manager.usable_backend().as_deref(), Some("CPU"));
        assert_eq!(installer.saved_choice().unwrap().backend, LlamaBackend::Cpu);

        let gomp_dir = tempfile::tempdir().unwrap();
        let gomp_manager = RuntimeManager::new(LibraryPaths::new(gomp_dir.path()), &settings);
        let gomp_installer = &gomp_manager.shared.installer;
        *gomp_installer.vulkan_loader_override.lock() = Some(true);
        let gomp_downloads = gomp_installer.root().join(".downloads");
        seed_archive(
            &gomp_downloads,
            vulkan,
            &[(SERVER_BINARY, MISSING_GOMP_SERVER.as_bytes())],
        );
        seed_archive(
            &gomp_downloads,
            cpu,
            &[(SERVER_BINARY, cpu_server.as_bytes())],
        );

        let err = gomp_manager
            .install_for_built_in_models(&settings, &AtomicBool::new(false), &mut |_, _| {})
            .unwrap_err();
        assert!(format!("{err:#}").contains("libgomp.so.1"), "{err:#}");
        assert!(gomp_installer.record(LlamaBackend::Cpu).is_none());
    }

    #[test]
    fn transient_io_retry_recovers_and_honors_cancellation() {
        let mut attempts = 0u32;
        let value = retry_io(
            |err| err.kind() == std::io::ErrorKind::PermissionDenied,
            Some(&AtomicBool::new(false)),
            Duration::from_secs(2),
            Duration::from_millis(1),
            Duration::from_millis(5),
            || {
                attempts += 1;
                if attempts < 3 {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::PermissionDenied,
                        "locked",
                    ))
                } else {
                    Ok(42)
                }
            },
        )
        .unwrap();
        assert_eq!(value, 42);
        assert_eq!(attempts, 3);

        let mut non_transient = 0u32;
        let err = retry_io(
            |err| err.kind() == std::io::ErrorKind::PermissionDenied,
            Some(&AtomicBool::new(false)),
            Duration::from_secs(2),
            Duration::from_millis(1),
            Duration::from_millis(5),
            || -> std::io::Result<()> {
                non_transient += 1;
                Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"))
            },
        )
        .unwrap_err();
        assert_eq!(non_transient, 1);
        assert!(err.to_string().contains("missing"));

        let cancel = AtomicBool::new(true);
        let cancelled = retry_io(
            |_| true,
            Some(&cancel),
            Duration::from_secs(2),
            Duration::from_millis(1),
            Duration::from_millis(5),
            || -> std::io::Result<()> { panic!("ran after cancel") },
        )
        .unwrap_err();
        assert!(crate::error::is_cancelled(&cancelled));
    }

    #[test]
    fn vulkan_launch_fallback_skips_non_vulkan_errors() {
        assert!(!should_fall_back_to_cpu_after_launch(
            &AiError::ModelMissing("Qwen".into()).into()
        ));
        assert!(!should_fall_back_to_cpu_after_launch(
            &AiError::ServerStart(
                "port 17872 is already in use. Close the other LokalBot instance or local server and try again".into()
            )
            .into()
        ));
        assert!(!should_fall_back_to_cpu_after_launch(
            &AiError::ServerStart(
                "another LokalBot instance is using port 17872 with a different model".into()
            )
            .into()
        ));
        assert!(!should_fall_back_to_cpu_after_launch(
            &AiError::ServerStart(MISSING_GOMP.into()).into()
        ));
        assert!(should_fall_back_to_cpu_after_launch(
            &AiError::ServerStart("llama-server exited during startup: ggml_vulkan error".into())
                .into()
        ));
    }

    #[test]
    fn unconfirmed_cpu_build_marks_update_pending_only_on_auto_with_vulkan_loader() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            llama_backend: "auto".into(),
            ..Settings::default()
        };
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &settings);
        let installer = &manager.shared.installer;
        fixture_record(installer, LlamaBackend::Cpu, None);

        *installer.vulkan_loader_override.lock() = Some(false);
        assert!(!manager.update_pending());

        *installer.vulkan_loader_override.lock() = Some(true);
        assert!(manager.update_pending());

        let (borrowed, _, _) = installer
            .resolve(false, &AtomicBool::new(false), &mut |_, _| {
                panic!("background download")
            })
            .unwrap();
        assert_eq!(borrowed, LlamaBackend::Cpu);
        assert_eq!(*installer.active.lock(), None);

        manager.set_backend_preference("cpu");
        assert!(!manager.update_pending());

        manager.set_backend_preference("cuda");
        assert!(!manager.update_pending());

        manager.set_backend_preference("auto");
        assert!(manager.update_pending());

        installer.save_choice(LlamaBackend::Cpu, None);
        assert!(!manager.update_pending());
    }

    #[test]
    #[cfg(unix)]
    fn crashed_vulkan_device_probe_keeps_update_pending_and_preserves_older_build() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            llama_backend: "auto".into(),
            ..Settings::default()
        };
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &settings);
        let installer = &manager.shared.installer;
        *installer.vulkan_loader_override.lock() = Some(true);
        let root = installer.root();
        let older = older_install(&root, "ubuntu-vulkan-x64");
        std::fs::write(
            root.join("backend.json"),
            br#"{"build":"b12110","backend":"vulkan","device":"AMD Radeon RX 6600 XT (8176 MiB, 7378 MiB free)"}"#,
        )
        .unwrap();

        let downloads = root.join(".downloads");
        let vulkan = asset(LlamaBackend::Vulkan).unwrap();
        let crashing_probe = "#!/bin/sh\nif [ \"$1\" = \"--list-devices\" ]; then\n  echo 'vulkan crash' >&2\n  exit 1\nfi\necho 'version: test'\n";
        seed_archive(
            &downloads,
            vulkan,
            &[(SERVER_BINARY, crashing_probe.as_bytes())],
        );
        let cpu = asset(LlamaBackend::Cpu).unwrap();
        let cpu_server = "#!/bin/sh\necho 'version: test'\n";
        seed_archive(&downloads, cpu, &[(SERVER_BINARY, cpu_server.as_bytes())]);

        let err = manager
            .install_for_built_in_models(&settings, &AtomicBool::new(false), &mut |_, _| {})
            .unwrap_err();
        assert!(
            format!("{err:#}").contains("Vulkan device detection failed"),
            "{err:#}"
        );
        assert!(installer.record(LlamaBackend::Vulkan).is_some());
        assert!(installer.record(LlamaBackend::Cpu).is_none());
        assert_eq!(manager.usable_backend(), None);
        assert!(manager.update_pending());
        assert!(!manager.remove_other_builds());
        assert!(older.exists());
        assert_eq!(
            installer.remembered_choice().unwrap().backend,
            LlamaBackend::Vulkan
        );

        let (_, binary) = installer.record(LlamaBackend::Vulkan).unwrap();
        let working_probe = "#!/bin/sh\nif [ \"$1\" = \"--list-devices\" ]; then\n  printf 'Available devices:\\n  Vulkan0: AMD Radeon RX 6600 XT (8176 MiB, 7378 MiB free)\\n'\nelse\n  echo 'version: test'\nfi\n";
        std::fs::write(&binary, working_probe.as_bytes()).unwrap();
        wait_until_runnable(&binary);

        manager
            .install_for_built_in_models(&settings, &AtomicBool::new(false), &mut |_, _| {})
            .unwrap();
        assert_eq!(manager.usable_backend().as_deref(), Some("Vulkan"));
        assert!(!manager.update_pending());
        assert!(!manager.remove_other_builds());
        assert!(!older.exists());
    }

    #[test]
    #[cfg(unix)]
    fn missing_vulkan_library_does_not_persist_cpu_when_cpu_install_fails() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings {
            llama_backend: "auto".into(),
            ..Settings::default()
        };
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &settings);
        let installer = &manager.shared.installer;
        *installer.vulkan_loader_override.lock() = Some(true);
        let root = installer.root();
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("backend.json"),
            br#"{"build":"b12110","backend":"vulkan","device":"AMD Radeon RX 6600 XT (8176 MiB, 7378 MiB free)"}"#,
        )
        .unwrap();

        let downloads = root.join(".downloads");
        let vulkan = asset(LlamaBackend::Vulkan).unwrap();
        let missing_vk = "#!/bin/sh\necho \"$0: error while loading shared libraries: libvulkan.so.1: cannot open shared object file: No such file or directory\" >&2\nexit 127\n";
        seed_archive(
            &downloads,
            vulkan,
            &[(SERVER_BINARY, missing_vk.as_bytes())],
        );
        let cpu = asset(LlamaBackend::Cpu).unwrap();
        seed_archive(&downloads, cpu, &[("unrelated-file", b"broken")]);

        let err = manager
            .install_for_built_in_models(&settings, &AtomicBool::new(false), &mut |_, _| {})
            .unwrap_err();
        assert!(format!("{err:#}").contains(SERVER_BINARY), "{err:#}");
        assert_eq!(installer.saved_choice(), None);
        assert_eq!(
            installer.remembered_choice().unwrap().backend,
            LlamaBackend::Vulkan
        );
    }

    #[test]
    fn failed_unified_launch_is_local_to_the_model_and_backend_and_resets_on_switch() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let server = &manager.server(Role::Autocomplete).inner;
        let folder = fixture_record(&manager.shared.installer, LlamaBackend::Cpu, None);
        let lib = if cfg!(windows) {
            "llama.dll"
        } else if cfg!(target_os = "macos") {
            "libllama.dylib"
        } else {
            "libllama.so"
        };
        std::fs::write(folder.join(lib), b"").unwrap();
        let dir = manager.paths().runtimes_dir().join("lokalbot-inferd");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("lokalbot-inferd{}", std::env::consts::EXE_SUFFIX)),
            b"invalid",
        )
        .unwrap();
        let model = Path::new("autocomplete.gguf");
        let backend = LlamaBackend::Cpu;
        let (record, binary) = manager.shared.installer.record(backend).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let test_server = ServerInner {
            role: Role::Autocomplete,
            port,
            token: new_token(),
            installer: manager.shared.installer.clone(),
            state: Mutex::new(ServerState {
                phase: Phase::Stopped,
                leases: 0,
                held_open: 0,
                idle_since: None,
                desired: None,
            }),
            failed_unified: Mutex::new(None),
            disabled_optional_drafts: Mutex::new(std::collections::HashSet::new()),
            #[cfg(test)]
            draft_override: Mutex::new(None),
            changed: Condvar::new(),
        };
        assert!(test_server.expects_unified_for_backend(backend, None));
        let Err(error) =
            test_server.launch("lfm2.5", model, None, backend, &record, &binary, false)
        else {
            panic!("the fallback fixture must fail to execute")
        };
        assert!(error.to_string().contains(SERVER_BINARY), "{error:#}");
        assert!(!test_server.using_fallback(backend, model));

        let mut running = Running {
            pid: std::process::id(),
            child: None,
            borrowed: true,
            model_path: model.to_owned(),
            projector_path: None,
            model_id: "lfm2.5".into(),
            binary,
            token: "t".into(),
            tail: Default::default(),
            backend,
            unified: true,
            tool_calling: false,
        };
        server.note_unexpected_stop(&running);
        running.unified = false;
        assert!(server.runtime_matches(&running, false));
        assert!(server.using_fallback(backend, model));
        assert!(!server.using_fallback(LlamaBackend::Vulkan, model));
        assert!(!server.using_fallback(backend, Path::new("other.gguf")));
        assert!(!test_server.using_fallback(backend, model));
        server.note_unexpected_stop(&running);
        assert!(!server.using_fallback(backend, model));
        assert!(!server.runtime_matches(&running, false));

        running.unified = true;
        server.note_unexpected_stop(&running);
        assert!(server.prefer_unified_on_launch(backend, Path::new("other.gguf"), Instant::now()));
        assert!(!server.using_fallback(backend, model));
        server.note_unexpected_stop(&running);
        assert!(server.prefer_unified_on_launch(LlamaBackend::Vulkan, model, Instant::now()));
        assert!(!server.using_fallback(backend, model));
        server.note_unexpected_stop(&running);
        let retry = Instant::now() + UnifiedFailure::COOLDOWN;
        assert!(server.prefer_unified_on_launch(backend, model, retry));
        assert!(!server.using_fallback(backend, model));

        server.note_unexpected_stop(&running);
        running.unified = false;
        server.stop_running(running);
        assert!(server.using_fallback(backend, model));
        assert!(!server.prefer_unified_on_launch(backend, model, Instant::now()));
        manager.set_unified_inference_enabled(false);
        assert!(!server.using_fallback(backend, model));
    }

    #[test]
    fn toggling_unified_inference_stops_idle_unified_roles_only() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        assert!(manager.shared.installer.unified_setting_enabled());

        let seed_running = |role: Role, leases: usize, unified: bool| {
            let mut state = manager.server(role).inner.state.lock();
            state.leases = leases;
            state.phase = Phase::Running(Box::new(Running {
                pid: std::process::id(),
                child: None,
                borrowed: true,
                model_path: dir.path().join("model.gguf"),
                projector_path: None,
                model_id: "qwen3.5-4b".into(),
                binary: PathBuf::new(),
                token: "t".into(),
                tail: Default::default(),
                backend: LlamaBackend::Cpu,
                unified,
                tool_calling: false,
            }));
        };

        seed_running(Role::Main, 0, true);
        seed_running(Role::Embedder, 1, true);
        seed_running(Role::Autocomplete, 0, true);
        seed_running(Role::QwenAsr, 0, false);

        manager.set_unified_inference_enabled(false);
        assert!(!manager.shared.installer.unified_setting_enabled());
        assert!(!manager.server(Role::Main).status().running);
        assert!(!manager.server(Role::Autocomplete).status().running);
        assert!(
            manager.server(Role::Embedder).status().running,
            "busy server finishes its active lease"
        );
        assert!(
            manager.server(Role::QwenAsr).status().running,
            "speech server stays on llama-server"
        );
    }

    #[test]
    fn stop_if_idle_preserves_starting_phase() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        manager.server(Role::Main).inner.state.lock().phase = Phase::Starting;

        assert!(!manager.server(Role::Main).stop_if_idle());
        assert!(matches!(
            manager.server(Role::Main).inner.state.lock().phase,
            Phase::Starting
        ));
    }

    #[test]
    fn agent_held_model_reuses_same_model_after_unified_toggle_and_still_refuses_other_model() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        manager.set_unified_inference_enabled(false);
        let cpu_folder = fixture_record(&manager.shared.installer, LlamaBackend::Cpu, None);
        let lib_name = if cfg!(target_os = "macos") {
            "libllama.dylib"
        } else if cfg!(windows) {
            "llama.dll"
        } else {
            "libllama.so"
        };
        std::fs::write(cpu_folder.join(lib_name), b"").unwrap();
        let inferd_dir = manager.paths().runtimes_dir().join("lokalbot-inferd");
        std::fs::create_dir_all(&inferd_dir).unwrap();
        let inferd_name = if cfg!(windows) {
            "lokalbot-inferd.exe"
        } else {
            "lokalbot-inferd"
        };
        std::fs::write(inferd_dir.join(inferd_name), b"").unwrap();

        let loaded = catalog::entry("qwen3.5-4b").unwrap();
        let other = catalog::entry("qwen3.5-0.8b").unwrap();
        let server = running_server(&manager, loaded);
        let loaded_path = catalog::model_path(manager.paths(), loaded);
        let other_path = catalog::model_path(manager.paths(), other);

        let task = server
            .lease_path(loaded.id, &loaded_path, None, true, false)
            .unwrap();
        manager.set_unified_inference_enabled(true);
        assert!(server.expects_unified_for_backend(LlamaBackend::Cpu, None));

        let shared = server
            .lease_path(loaded.id, &loaded_path, None, false, false)
            .expect("same-model request should reuse Agent-held server");
        drop(shared);

        let Err(refused) = server.lease_path(other.id, &other_path, None, false, false) else {
            panic!("different model must still be refused while Agent holds Main");
        };
        assert!(refused.to_string().contains(loaded.display_name));

        drop(task);
        server.reap_if_idle();
        assert!(matches!(server.state.lock().phase, Phase::Stopped));
    }

    #[test]
    fn moe_cache_guards_small_gpus_and_uses_aligned_full_offload_threshold() {
        let moe_cache_mib = |model, total| match MoePlacement::for_discrete_gpu(model, Some(total))
        {
            Some(MoePlacement::CpuMoe { cache_mib }) => cache_mib,
            _ => None,
        };
        assert_eq!(moe_cache_mib("qwen4-35b-a3b", 4_096), None);
        assert_eq!(moe_cache_mib("qwen4-35b-a3b", 6_144), None);
        assert_eq!(moe_cache_mib("qwen4-35b-a3b", 6_399), None);
        assert_eq!(moe_cache_mib("qwen4-35b-a3b", 6_400), None);
        assert_eq!(moe_cache_mib("qwen4-35b-a3b", 23_279), Some(17_408));
        assert_eq!(moe_cache_mib("qwen4-35b-a3b", 23_280), None);
        assert_eq!(moe_cache_mib("qwen3.6-35b-a3b", 4_096), None);
        assert_eq!(moe_cache_mib("qwen3.6-35b-a3b", 5_887), None);
        assert_eq!(moe_cache_mib("qwen3.6-35b-a3b", 5_888), Some(1_024));
    }

    #[test]
    fn tool_calling_lease_bypasses_unified_inferd_without_triggering_cooldown() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let cpu_folder = fixture_record(&manager.shared.installer, LlamaBackend::Cpu, None);
        let lib_name = if cfg!(target_os = "macos") {
            "libllama.dylib"
        } else if cfg!(windows) {
            "llama.dll"
        } else {
            "libllama.so"
        };
        std::fs::write(cpu_folder.join(lib_name), b"").unwrap();
        let inferd_dir = manager.paths().runtimes_dir().join("lokalbot-inferd");
        std::fs::create_dir_all(&inferd_dir).unwrap();
        let inferd_name = if cfg!(windows) {
            "lokalbot-inferd.exe"
        } else {
            "lokalbot-inferd"
        };
        std::fs::write(inferd_dir.join(inferd_name), b"invalid").unwrap();

        let model = catalog::entry("qwen3.5-4b").unwrap();
        let model_path = catalog::model_path(manager.paths(), model);
        let (record, binary) = manager.shared.installer.record(LlamaBackend::Cpu).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let server = Arc::new(ServerInner {
            role: Role::Main,
            port,
            token: new_token(),
            installer: manager.shared.installer.clone(),
            state: Mutex::new(ServerState {
                phase: Phase::Running(Box::new(Running {
                    pid: std::process::id(),
                    child: None,
                    borrowed: true,
                    model_path: model_path.clone(),
                    projector_path: None,
                    model_id: model.id.to_string(),
                    binary: PathBuf::new(),
                    token: "t".into(),
                    tail: Default::default(),
                    backend: LlamaBackend::Cpu,
                    unified: true,
                    tool_calling: false,
                })),
                leases: 0,
                held_open: 0,
                idle_since: None,
                desired: None,
            }),
            failed_unified: Mutex::new(None),
            disabled_optional_drafts: Mutex::new(std::collections::HashSet::new()),
            #[cfg(test)]
            draft_override: Mutex::new(None),
            changed: Condvar::new(),
        });
        assert!(server.expects_unified_for_backend(LlamaBackend::Cpu, None));

        {
            let state = server.state.lock();
            let Phase::Running(running) = &state.phase else {
                unreachable!()
            };
            assert!(server.runtime_matches(running, false));
            assert!(!server.runtime_matches(running, true));
        }

        let Err(error) = server.launch(
            model.id,
            &model_path,
            None,
            LlamaBackend::Cpu,
            &record,
            &binary,
            true,
        ) else {
            panic!("fixture llama-server must fail to start")
        };
        assert!(error.to_string().contains(SERVER_BINARY), "{error:#}");
        assert!(
            !server.using_fallback(LlamaBackend::Cpu, &model_path),
            "tool-calling llama-server launch must not set the 1-hour unified cooldown"
        );
        assert!(server.prefer_unified_on_launch(LlamaBackend::Cpu, &model_path, Instant::now()));

        {
            let mut state = server.state.lock();
            if let Phase::Running(running) = &mut state.phase {
                running.unified = false;
                running.tool_calling = true;
            }
        }
        let lease = server
            .lease_path(model.id, &model_path, None, false, true)
            .expect("tool-calling lease should reuse running llama-server even when unified is on");
        assert!(!lease.unified);
        assert!(!lease.held_open);
        assert_eq!(server.state.lock().held_open, 0);
        drop(lease);

        server.reap_if_idle();
        assert!(
            matches!(server.state.lock().phase, Phase::Running(_)),
            "warm tool-calling llama-server stays alive across Agent turns until idle timeout"
        );
    }

    #[test]
    fn disabled_optional_draft_is_omitted_from_subsequent_resolution() {
        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        let server = manager.server(Role::Main);
        let model_path = dir.path().join("model.gguf");
        let draft_path = dir.path().join("mtp-optional.gguf");

        *server.inner.draft_override.lock() = Some((draft_path.clone(), true));
        assert_eq!(
            server.inner.resolve_draft(&model_path, "qwen3.5-4b"),
            Some((draft_path.clone(), true))
        );
        server
            .inner
            .disabled_optional_drafts
            .lock()
            .insert(draft_path.clone());
        assert_eq!(server.inner.resolve_draft(&model_path, "qwen3.5-4b"), None);

        *server.inner.draft_override.lock() = Some((draft_path.clone(), false));
        assert_eq!(
            server.inner.resolve_draft(&model_path, "qwen3.5-4b"),
            Some((draft_path, false))
        );
    }

    #[cfg(unix)]
    #[test]
    fn optional_draft_startup_failure_retries_without_draft_and_remembers() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let manager = RuntimeManager::new(LibraryPaths::new(dir.path()), &Settings::default());
        manager.set_unified_inference_enabled(false);
        let log = dir.path().join("starts.log");
        let binary = dir.path().join(SERVER_BINARY);
        let script = format!(
            "#!/usr/bin/env python3\nimport http.server, os, signal, sys\nsignal.signal(signal.SIGTERM, lambda *_: os._exit(0))\nargs = sys.argv[1:]\nif '--port' not in args:\n    sys.exit(0)\nhas_draft = '--model-draft' in args\nwith open({:?}, 'a', encoding='utf-8') as out:\n    out.write(('with-draft' if has_draft else 'without-draft') + '\\n')\nif has_draft:\n    sys.stderr.write('failed to load optional draft\\n')\n    sys.exit(1)\nport = int(args[args.index('--port') + 1])\nkey_file = args[args.index('--api-key-file') + 1]\nwith open(key_file, 'r', encoding='utf-8') as fh:\n    token = fh.read().strip()\nclass Handler(http.server.BaseHTTPRequestHandler):\n    def log_message(self, *a):\n        pass\n    def do_GET(self):\n        if self.headers.get('Authorization') != f'Bearer {{token}}':\n            self.send_response(401)\n            self.end_headers()\n            return\n        body = b'{{\"status\":\"ok\"}}'\n        self.send_response(200)\n        self.send_header('Content-Type', 'application/json')\n        self.send_header('Content-Length', str(len(body)))\n        self.end_headers()\n        self.wfile.write(body)\nclass Server(http.server.ThreadingHTTPServer):\n    allow_reuse_address = True\nServer(('127.0.0.1', port), Handler).serve_forever()\n",
            log.display().to_string()
        );
        std::fs::write(&binary, script).unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o755)).unwrap();
        wait_until_runnable(&binary);

        let record = InstallRecord {
            build: LLAMA_BUILD.into(),
            asset: "test".into(),
            sha256: String::new(),
            backend: LlamaBackend::Cpu,
            server: SERVER_BINARY.into(),
            version: String::new(),
            flags: vec![
                "--model-draft".into(),
                "--spec-type".into(),
                "--spec-draft-n-max".into(),
                "-ngld".into(),
            ],
            probe: PROBE_VERSION,
            cuda_libraries: None,
            cuda_unverified: false,
        };
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let model_path = dir.path().join("model.gguf");
        let draft_path = dir.path().join("mtp-fake.gguf");
        std::fs::write(&model_path, b"GGUFxxxx").unwrap();
        std::fs::write(&draft_path, b"GGUFdrft").unwrap();

        let server = ServerInner {
            role: Role::Main,
            port,
            token: new_token(),
            installer: manager.shared.installer.clone(),
            state: Mutex::new(ServerState {
                phase: Phase::Stopped,
                leases: 0,
                held_open: 0,
                idle_since: None,
                desired: None,
            }),
            failed_unified: Mutex::new(None),
            disabled_optional_drafts: Mutex::new(std::collections::HashSet::new()),
            draft_override: Mutex::new(Some((draft_path.clone(), true))),
            changed: Condvar::new(),
        };

        let running = server
            .launch(
                "qwen3.5-4b",
                &model_path,
                None,
                LlamaBackend::Cpu,
                &record,
                &binary,
                false,
            )
            .expect("optional draft failure must fall back to base llama-server");
        assert!(server.disabled_optional_drafts.lock().contains(&draft_path));
        assert_eq!(server.resolve_draft(&model_path, "qwen3.5-4b"), None);
        server.stop_running(running);

        let starts: Vec<String> = std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(String::from)
            .collect();
        assert_eq!(starts, vec!["with-draft", "without-draft"]);
    }
}
