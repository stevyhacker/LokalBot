use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::error::AiError;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DownloadSpec {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub dest: PathBuf,
}

const MINIMUM_RANGED_BYTES: u64 = 256 * 1024 * 1024;
const PART_BYTES: u64 = 64 * 1024 * 1024;
const MAX_CONCURRENT_PARTS: usize = 6;
const CHUNK: usize = 256 * 1024;
const MAX_REDIRECTS: usize = 10;
const MAX_RESTARTS: u32 = 3;

pub const UNPINNED_HUGGING_FACE_MESSAGE: &str = "For safety, Hugging Face models must use an immutable revision and an advertised SHA-256 digest. Remove this model, then add it again from Browse Hugging Face.";

#[derive(Clone, Debug)]
pub(crate) struct Options {
    pub minimum_ranged_bytes: u64,
    pub part_bytes: u64,
    pub max_concurrent_parts: usize,
    pub allow_loopback_http: bool,
    pub source: Option<lokalbot_core::settings::ModelDownloadSource>,
    pub retry: RetryPolicy,
}

#[derive(Clone, Debug)]
pub(crate) struct RetryPolicy {
    pub idle_timeout: Duration,
    pub tries_without_progress: u32,
    pub first_delay: Duration,
    pub longest_delay: Duration,
    pub longest_server_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            idle_timeout: Duration::from_secs(20),
            tries_without_progress: 8,
            first_delay: Duration::from_millis(500),
            longest_delay: Duration::from_secs(16),
            longest_server_delay: Duration::from_secs(60),
        }
    }
}

impl RetryPolicy {
    fn delay(&self, fruitless: u32, retry_after: Option<Duration>) -> Duration {
        use std::hash::{BuildHasher as _, Hasher as _};
        let noise = std::hash::RandomState::new().build_hasher().finish() % 401;
        let doubling = 2u32.saturating_pow(fruitless.saturating_sub(1).min(16));
        let backoff = self
            .first_delay
            .saturating_mul(doubling)
            .min(self.longest_delay)
            .mul_f64(0.8 + noise as f64 / 1000.0);
        backoff.max(
            retry_after
                .unwrap_or_default()
                .min(self.longest_server_delay),
        )
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            minimum_ranged_bytes: MINIMUM_RANGED_BYTES,
            part_bytes: PART_BYTES,
            max_concurrent_parts: MAX_CONCURRENT_PARTS,
            allow_loopback_http: false,
            source: None,
            retry: RetryPolicy::default(),
        }
    }
}

pub fn download(
    spec: &DownloadSpec,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    download_with(spec, cancel, progress, &Options::default())
}

pub fn download_all(
    specs: &[DownloadSpec],
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let Some(first) = specs.first() else {
        return Ok(());
    };
    if specs.len() == 1 {
        return download(first, cancel, progress);
    }
    if let Some(dir) = first.dest.parent() {
        fs::create_dir_all(dir)?;
        if let Some(available) = free_space(dir) {
            let needed: u64 = specs
                .iter()
                .filter(|spec| !installed(&spec.dest, spec.size, &spec.sha256))
                .map(|spec| {
                    let part = with_suffix(&spec.dest, ".part");
                    let stashed = stashed_bytes(&part, spec.size);
                    spec.size.saturating_sub(stashed)
                })
                .sum();
            if available < needed {
                bail!(
                    "Not enough free disk space: {} needed, {} available.",
                    gigabytes(needed),
                    gigabytes(available)
                );
            }
        }
    }
    let total: u64 = specs.iter().map(|spec| spec.size).sum();
    let mut completed = 0u64;
    for spec in specs {
        let base = completed;
        download(spec, cancel, &mut |done, _| {
            progress(base.saturating_add(done).min(total), total);
        })?;
        completed = completed.saturating_add(spec.size);
    }
    progress(total, total);
    Ok(())
}

pub fn download_allowing_loopback_http(
    spec: &DownloadSpec,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let options = Options {
        allow_loopback_http: true,
        ..Options::default()
    };
    download_with(spec, cancel, progress, &options)
}

pub(crate) fn download_with(
    spec: &DownloadSpec,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    options: &Options,
) -> Result<()> {
    if let Some(refusal) = source_refusal(&spec.url, &spec.sha256, options.allow_loopback_http) {
        bail!(refusal);
    }
    if installed(&spec.dest, spec.size, &spec.sha256) {
        progress(spec.size, spec.size);
        return Ok(());
    }
    crate::download_source::try_candidates(
        &spec.url,
        &spec.sha256,
        spec.size,
        options
            .source
            .unwrap_or_else(crate::download_source::current),
        cancel,
        &mut crate::download_source::model_scope_listing,
        &mut |url| {
            let attempt = DownloadSpec {
                url: url.to_string(),
                ..spec.clone()
            };
            download_from(&attempt, cancel, progress, options)
        },
    )
}

fn download_from(
    spec: &DownloadSpec,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
    options: &Options,
) -> Result<()> {
    let dir = spec
        .dest
        .parent()
        .ok_or_else(|| anyhow!("download destination has no folder"))?;
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let part = with_suffix(&spec.dest, ".part");
    let manifest = with_suffix(&spec.dest, ".part.json");

    let stashed = stashed_bytes(&part, spec.size);
    if let Some(available) = free_space(dir) {
        let needed = spec.size.saturating_sub(stashed);
        if available < needed {
            bail!(
                "Not enough free disk space: {} needed, {} available.",
                gigabytes(needed),
                gigabytes(available)
            );
        }
    }

    let agent = download_agent(options);
    let probe = probe(&agent, &spec.url, options.allow_loopback_http)?;
    if let Some(total) = probe.total_bytes
        && total != spec.size
    {
        bail!(
            "Download failed: the server reported {total} bytes for a {}-byte file.",
            spec.size
        );
    }
    let ranged = probe.supports_ranges
        && probe.total_bytes.is_some()
        && spec.size >= options.minimum_ranged_bytes;
    if ranged {
        download_ranged(
            &agent,
            spec,
            &part,
            &manifest,
            probe.validator.as_deref(),
            options,
            cancel,
            progress,
        )?;
    } else {
        let _ = fs::remove_file(&manifest);
        download_single(
            &agent,
            spec,
            &part,
            probe.supports_ranges,
            options.allow_loopback_http,
            cancel,
            progress,
        )?;
    }

    let actual = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if actual != spec.size {
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(&manifest);
        bail!(
            "Download failed: assembled {actual} bytes for a {}-byte file.",
            spec.size
        );
    }
    if is_gguf_name(&spec.dest) && !crate::catalog::looks_like_gguf(&part) {
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(&manifest);
        bail!("The downloaded file is not a GGUF model.");
    }
    let digest = sha256_file(&part, Some(cancel))?;
    if !digest.eq_ignore_ascii_case(&spec.sha256) {
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(&manifest);
        bail!(
            "The downloaded file {} failed its SHA-256 integrity check.",
            file_name(&spec.dest)
        );
    }
    promote_download(&part, &spec.dest, &digest, cancel)?;
    let _ = fs::remove_file(&manifest);
    progress(spec.size, spec.size);
    Ok(())
}

fn promote_download(part: &Path, dest: &Path, digest: &str, cancel: &AtomicBool) -> Result<()> {
    crate::error::check_cancelled(cancel)?;
    let sidecar = sidecar_path(dest);
    let previous_sidecar = fs::read(&sidecar).ok();
    let _ = fs::remove_file(&sidecar);
    if let Err(err) = rename_retrying(part, dest, cancel) {
        if let Some(bytes) = previous_sidecar {
            let _ = lokalbot_core::library::write_atomic(&sidecar, &bytes);
        }
        return Err(err).with_context(|| format!("installing {}", dest.display()));
    }
    write_sidecar(dest, digest)
}

fn rename_retrying(from: &Path, to: &Path, cancel: &AtomicBool) -> Result<()> {
    let started = std::time::Instant::now();
    let mut delay = Duration::from_millis(50);
    loop {
        crate::error::check_cancelled(cancel)?;
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(err)
                if is_transient_rename_error(&err)
                    && started.elapsed() < Duration::from_secs(10) =>
            {
                std::thread::sleep(delay);
                delay = delay.saturating_mul(2).min(Duration::from_millis(500));
            }
            Err(err) => return Err(err.into()),
        }
    }
}

fn is_transient_rename_error(err: &io::Error) -> bool {
    #[cfg(windows)]
    {
        matches!(err.raw_os_error(), Some(5 | 32))
    }
    #[cfg(not(windows))]
    {
        let _ = err;
        false
    }
}

pub(crate) fn stashed_bytes(part: &Path, size: u64) -> u64 {
    let Ok(metadata) = fs::metadata(part) else {
        return 0;
    };
    #[cfg(unix)]
    let on_disk = {
        use std::os::unix::fs::MetadataExt as _;
        metadata.blocks().saturating_mul(512)
    };
    #[cfg(not(unix))]
    let on_disk = metadata.len();
    on_disk.min(metadata.len()).min(size)
}

pub fn allows_redirect(url: &str, allow_loopback_http: bool) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(uri) = trimmed.parse::<ureq::http::Uri>() else {
        return false;
    };
    let Some(scheme) = uri.scheme_str() else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    if authority.as_str().contains('@') {
        return false;
    }
    let raw_host = authority.host();
    let unbracketed = raw_host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(raw_host);
    let without_zone = unbracketed.split('%').next().unwrap_or(unbracketed);
    let host = without_zone.strip_suffix('.').unwrap_or(without_zone);
    if host.is_empty() || host.ends_with('.') {
        return false;
    }
    let is_https = scheme.eq_ignore_ascii_case("https");
    let is_http = scheme.eq_ignore_ascii_case("http");
    if allow_loopback_http
        && (is_https || is_http)
        && lokalbot_core::access::is_loopback_url(trimmed)
    {
        return true;
    }
    if !is_https {
        return false;
    }
    if lokalbot_core::access::is_loopback_url(trimmed)
        || lokalbot_core::access::is_private_network_url(trimmed)
    {
        return false;
    }
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") {
        return false;
    }
    if host.contains(':') {
        let Ok(v6) = host.parse::<Ipv6Addr>() else {
            return false;
        };
        return !is_disallowed_ipv6(v6);
    }
    if let Some(v4) = parse_ipv4_literal(host) {
        return !is_disallowed_ipv4(v4);
    }
    true
}

fn is_disallowed_ipv6(v6: Ipv6Addr) -> bool {
    let segments = v6.segments();
    let zero_prefix_96 = segments[..6] == [0; 6];
    let nat64_prefix = segments[..6] == [0x0064, 0xff9b, 0, 0, 0, 0];
    zero_prefix_96
        || nat64_prefix
        || v6.is_loopback()
        || v6.is_unspecified()
        || v6.is_multicast()
        || (segments[0] & 0xfe00) == 0xfc00
        || (segments[0] & 0xffc0) == 0xfe80
        || (segments[0] & 0xffc0) == 0xfec0
        || v6.to_ipv4_mapped().is_some()
}

fn is_disallowed_ipv4(v4: Ipv4Addr) -> bool {
    let [a, b, c, _] = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || a == 0
        || a >= 224
        || (a == 100 && (64..=127).contains(&b))
        || (a == 192 && b == 0 && (c == 0 || c == 2))
        || (a == 198 && (b == 18 || b == 19))
}

fn parse_ipv4_literal(host: &str) -> Option<Ipv4Addr> {
    if let Ok(v4) = host.parse::<Ipv4Addr>() {
        return Some(v4);
    }
    let parts: Vec<&str> = host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut values = Vec::with_capacity(parts.len());
    for part in &parts {
        values.push(parse_c_ipv4_part(part)?);
    }
    let ip: u32 = match values.as_slice() {
        [a] => u32::try_from(*a).ok()?,
        [a, b] if *a <= 0xff && *b <= 0x00ff_ffff => ((*a as u32) << 24) | (*b as u32),
        [a, b, c] if *a <= 0xff && *b <= 0xff && *c <= 0xffff => {
            ((*a as u32) << 24) | ((*b as u32) << 16) | (*c as u32)
        }
        [a, b, c, d] if *a <= 0xff && *b <= 0xff && *c <= 0xff && *d <= 0xff => {
            ((*a as u32) << 24) | ((*b as u32) << 16) | ((*c as u32) << 8) | (*d as u32)
        }
        _ => return None,
    };
    Some(Ipv4Addr::from(ip))
}

fn parse_c_ipv4_part(part: &str) -> Option<u64> {
    if part.is_empty() {
        return None;
    }
    if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        return u64::from_str_radix(hex, 16).ok();
    }
    if part.len() > 1 && part.starts_with('0') {
        if !part.bytes().all(|b| matches!(b, b'0'..=b'7')) {
            return None;
        }
        return u64::from_str_radix(part, 8).ok();
    }
    if !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse::<u64>().ok()
}

pub fn resolve_redirect_url(current: &str, location: &str) -> Result<String> {
    let location = location.trim();
    if location.is_empty() {
        bail!("Download redirect had an empty Location header.");
    }
    let base = url::Url::parse(current)
        .map_err(|_| anyhow!("Download redirect had an invalid base URL."))?;
    let next = base
        .join(location)
        .map_err(|_| anyhow!("Download redirect had an invalid Location header."))?;
    Ok(next.into())
}

pub fn send_following_safe_redirects<F>(
    initial_url: &str,
    allow_loopback_http: bool,
    max_redirects: usize,
    mut send: F,
) -> Result<ureq::http::Response<ureq::Body>>
where
    F: FnMut(&str) -> std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error>,
{
    let mut current = initial_url.to_string();
    for hop in 0..=max_redirects {
        let response = send(&current).map_err(transport_error)?;
        let status = response.status().as_u16();
        if !matches!(status, 301 | 302 | 303 | 307 | 308) {
            return Ok(response);
        }
        let Some(location) = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
        else {
            return Ok(response);
        };
        if max_redirects == 0 {
            return Ok(response);
        }
        if hop == max_redirects {
            bail!("Download failed: too many redirects.");
        }
        let next = resolve_redirect_url(&current, location)?;
        if !allows_redirect(&next, allow_loopback_http) {
            bail!("Download refused redirect to disallowed host.");
        }
        current = next;
    }
    bail!("Download failed: too many redirects.");
}

pub fn source_refusal(url: &str, sha256: &str, allow_loopback_http: bool) -> Option<String> {
    let lower = url.trim().to_ascii_lowercase();
    let https = lower.starts_with("https://");
    if !https && !(allow_loopback_http && lokalbot_core::access::is_loopback_url(url)) {
        return Some("Model downloads must use an https:// URL.".into());
    }
    if !allows_redirect(url, allow_loopback_http) {
        return Some("Model downloads cannot target a loopback or private-network host.".into());
    }
    if sha256.len() != 64 || !sha256.chars().all(|c| c.is_ascii_hexdigit()) {
        return Some("The download has no valid SHA-256 digest to check it against.".into());
    }
    if lower.starts_with("https://huggingface.co/") && !is_pinned_hugging_face(&lower) {
        return Some(UNPINNED_HUGGING_FACE_MESSAGE.into());
    }
    None
}

fn is_pinned_hugging_face(url: &str) -> bool {
    let mut parts = url.split('/');
    parts.by_ref().find(|p| *p == "resolve");
    parts
        .next()
        .is_some_and(|rev| rev.len() == 40 && rev.chars().all(|c| c.is_ascii_hexdigit()))
}

pub(crate) fn installed(dest: &Path, size: u64, sha256: &str) -> bool {
    fs::metadata(dest).is_ok_and(|m| m.len() == size)
        && read_sidecar(dest).is_some_and(|digest| digest.eq_ignore_ascii_case(sha256))
}

fn download_agent(options: &Options) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .https_only(!options.allow_loopback_http)
        .http_status_as_error(false)
        .max_redirects(0)
        .max_idle_connections(0)
        .user_agent(concat!("LokalBot/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .build();
    ureq::Agent::new_with_config(config)
}

struct Probe {
    total_bytes: Option<u64>,
    supports_ranges: bool,
    validator: Option<String>,
}

fn probe(agent: &ureq::Agent, url: &str, allow_loopback_http: bool) -> Result<Probe> {
    let response = send_following_safe_redirects(url, allow_loopback_http, MAX_REDIRECTS, |u| {
        agent.head(u).call()
    })?;
    let status = response.status().as_u16();
    if status == 405 || status == 501 {
        return Ok(Probe {
            total_bytes: None,
            supports_ranges: false,
            validator: None,
        });
    }
    if !(200..300).contains(&status) {
        bail!("Download failed (HTTP {status}).");
    }
    let header = |name: &str| {
        response
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    let total_bytes = header("content-length")
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|n| *n > 0)
        .or_else(|| header("x-linked-size").and_then(|v| v.parse().ok()));
    let supports_ranges =
        header("accept-ranges").is_some_and(|v| v.to_ascii_lowercase().contains("bytes"));
    let validator = header("x-linked-etag")
        .or_else(|| header("etag"))
        .or_else(|| header("x-repo-commit"))
        .or_else(|| header("last-modified"));
    Ok(Probe {
        total_bytes,
        supports_ranges,
        validator,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ByteRange {
    pub index: usize,
    pub start: u64,
    pub end: u64,
}

impl ByteRange {
    fn len(&self) -> u64 {
        self.end - self.start + 1
    }
}

pub(crate) fn ranges(total: u64, part: u64) -> Vec<ByteRange> {
    let mut out = Vec::new();
    if total == 0 || part == 0 {
        return out;
    }
    let mut start = 0;
    while start < total {
        let end = (start + part - 1).min(total - 1);
        out.push(ByteRange {
            index: out.len(),
            start,
            end,
        });
        start = end + 1;
    }
    out
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct ResumeState {
    url: String,
    total_bytes: u64,
    part_size: u64,
    validator: Option<String>,
    completed_parts: Vec<usize>,
}

enum PartEvent {
    Done(usize),
    Failed(anyhow::Error),
}

#[allow(clippy::too_many_arguments)]
fn download_ranged(
    agent: &ureq::Agent,
    spec: &DownloadSpec,
    part: &Path,
    manifest: &Path,
    validator: Option<&str>,
    options: &Options,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let total = spec.size;
    let byte_ranges = ranges(total, options.part_bytes);
    let mut completed: BTreeSet<usize> = fs::read(manifest)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ResumeState>(&bytes).ok())
        .filter(|state| {
            state.url == spec.url
                && state.total_bytes == total
                && state.part_size == options.part_bytes
                && validator.is_some()
                && state.validator.as_deref() == validator
                && part.is_file()
        })
        .map(|state| {
            state
                .completed_parts
                .into_iter()
                .filter(|i| *i < byte_ranges.len())
                .collect()
        })
        .unwrap_or_default();
    if completed.is_empty() {
        let _ = fs::remove_file(part);
        let _ = fs::remove_file(manifest);
    }
    {
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(part)?;
        file.set_len(total)?;
    }
    let remaining: Vec<ByteRange> = byte_ranges
        .iter()
        .copied()
        .filter(|r| !completed.contains(&r.index))
        .collect();
    let done = AtomicU64::new(
        byte_ranges
            .iter()
            .filter(|r| completed.contains(&r.index))
            .map(ByteRange::len)
            .sum(),
    );
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let mut first_error: Option<anyhow::Error> = None;
    let save = |completed: &BTreeSet<usize>| {
        let state = ResumeState {
            url: spec.url.clone(),
            total_bytes: total,
            part_size: options.part_bytes,
            validator: validator.map(str::to_string),
            completed_parts: completed.iter().copied().collect(),
        };
        if let Ok(bytes) = serde_json::to_vec(&state) {
            let _ = lokalbot_core::library::write_atomic(manifest, &bytes);
        }
    };

    std::thread::scope(|scope| {
        let (tx, rx) = mpsc::channel::<PartEvent>();
        let workers = options.max_concurrent_parts.max(1).min(remaining.len());
        for _ in 0..workers {
            let tx = tx.clone();
            let (remaining, next, stop, done) = (&remaining, &next, &stop, &done);
            scope.spawn(move || {
                let check_stopped = || {
                    crate::error::check_cancelled(stop)?;
                    crate::error::check_cancelled(cancel)
                };
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(range) = remaining.get(i).copied() else {
                        return;
                    };
                    if let Err(err) = fetch_part_retrying(
                        agent,
                        &spec.url,
                        range,
                        total,
                        part,
                        done,
                        options,
                        &check_stopped,
                    ) {
                        if !stop.swap(true, Ordering::Relaxed) {
                            let _ = tx.send(PartEvent::Failed(err));
                        }
                        return;
                    }
                    let _ = tx.send(PartEvent::Done(range.index));
                }
            });
        }
        drop(tx);
        let mut reported = done.load(Ordering::Relaxed);
        progress(reported, total);
        loop {
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(PartEvent::Done(index)) => {
                    completed.insert(index);
                    save(&completed);
                }
                Ok(PartEvent::Failed(err)) => first_error = Some(err),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            reported = reported.max(done.load(Ordering::Relaxed).min(total));
            progress(reported, total);
        }
    });

    if let Some(err) = first_error {
        if crate::error::is_cancelled(&err) {
            return Err(AiError::Cancelled.into());
        }
        return Err(err);
    }
    crate::error::check_cancelled(cancel)?;
    if completed.len() != byte_ranges.len() {
        bail!(
            "Download failed: assembled {} bytes for a {total}-byte file.",
            done.load(Ordering::Relaxed)
        );
    }
    let _ = fs::remove_file(manifest);
    Ok(())
}

fn is_network_error(err: &anyhow::Error) -> bool {
    match err.downcast_ref::<io::Error>() {
        Some(io) => io.kind() != io::ErrorKind::InvalidData,
        None => matches!(
            err.downcast_ref::<AiError>(),
            Some(AiError::ServerUnreachable(_))
        ),
    }
}

fn file_version(response: &ureq::http::Response<ureq::Body>) -> Option<String> {
    let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok());
    header("etag")
        .filter(|tag| !tag.is_empty() && !tag.starts_with("W/"))
        .or_else(|| header("last-modified"))
        .map(str::to_string)
}

#[derive(Default)]
struct Kept {
    bytes: u64,
    version: Option<String>,
}

enum FetchError {
    Transient(anyhow::Error, Option<Duration>),
    VersionChanged,
    Fatal(anyhow::Error),
}

impl From<anyhow::Error> for FetchError {
    fn from(err: anyhow::Error) -> Self {
        Self::Fatal(err)
    }
}

#[allow(clippy::too_many_arguments)]
fn fetch_part_retrying(
    agent: &ureq::Agent,
    url: &str,
    range: ByteRange,
    total: u64,
    part: &Path,
    done: &AtomicU64,
    options: &Options,
    check_stopped: &dyn Fn() -> Result<()>,
) -> Result<()> {
    let mut kept = Kept::default();
    let mut fruitless = 0;
    let mut restarts = 0;
    loop {
        check_stopped()?;
        let before = kept.bytes;
        let (err, asked) = match fetch_part(
            agent,
            url,
            range,
            &mut kept,
            total,
            part,
            done,
            options,
            check_stopped,
        ) {
            Ok(()) => return Ok(()),
            Err(FetchError::Fatal(err)) => return Err(err),
            Err(FetchError::VersionChanged) => {
                done.fetch_sub(kept.bytes, Ordering::Relaxed);
                kept = Kept::default();
                restarts += 1;
                if restarts >= MAX_RESTARTS {
                    bail!("Download failed: invalid server response.");
                }
                continue;
            }
            Err(FetchError::Transient(err, asked)) => (err, asked),
        };
        if kept.version.is_none() {
            done.fetch_sub(kept.bytes, Ordering::Relaxed);
            kept.bytes = 0;
        }
        if kept.bytes == range.len() {
            return Ok(());
        }
        fruitless = if kept.bytes > before {
            0
        } else {
            fruitless + 1
        };
        if fruitless >= options.retry.tries_without_progress {
            return Err(err);
        }
        let until = std::time::Instant::now() + options.retry.delay(fruitless, asked);
        while std::time::Instant::now() < until {
            check_stopped()?;
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn fetch_part(
    agent: &ureq::Agent,
    url: &str,
    range: ByteRange,
    kept: &mut Kept,
    total: u64,
    part: &Path,
    done: &AtomicU64,
    options: &Options,
    check_stopped: &dyn Fn() -> Result<()>,
) -> std::result::Result<(), FetchError> {
    let start = range.start + kept.bytes;
    let mut response =
        send_following_safe_redirects(url, options.allow_loopback_http, MAX_REDIRECTS, |u| {
            agent
                .get(u)
                .header("Range", format!("bytes={}-{}", start, range.end))
                .config()
                .timeout_per_read(Some(options.retry.idle_timeout))
                .build()
                .call()
        })
        .map_err(|err| {
            if is_network_error(&err) {
                FetchError::Transient(err, None)
            } else {
                FetchError::Fatal(err)
            }
        })?;
    let status = response.status().as_u16();
    if status != 206 {
        let err = anyhow!("Download failed: server did not honor byte ranges (HTTP {status}).");
        if matches!(status, 408 | 429 | 502 | 503 | 504) {
            let asked = response.headers().get("retry-after");
            let asked = asked.and_then(|v| crate::http::retry_after(v.to_str().ok()?));
            return Err(FetchError::Transient(err, asked));
        }
        return Err(err.into());
    }
    let expected = format!("bytes {}-{}/{}", start, range.end, total);
    let content_range = response
        .headers()
        .get("content-range")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if !content_range.eq_ignore_ascii_case(&expected) {
        return Err(anyhow!("Download failed: invalid server response.").into());
    }
    let version = file_version(&response);
    if kept.bytes > 0 && version != kept.version {
        return Err(FetchError::VersionChanged);
    }
    kept.version = version;
    let mut file = OpenOptions::new()
        .write(true)
        .open(part)
        .map_err(anyhow::Error::from)?;
    file.seek(SeekFrom::Start(start))
        .map_err(anyhow::Error::from)?;
    let mut reader = response.body_mut().as_reader();
    let mut buffer = vec![0u8; CHUNK];
    loop {
        check_stopped()?;
        let n = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(FetchError::Transient(err.into(), None)),
        };
        let received = kept.bytes + n as u64;
        if received > range.len() {
            return Err(anyhow!(
                "Download failed: received {received} bytes for a {}-byte chunk.",
                range.len()
            )
            .into());
        }
        file.write_all(&buffer[..n]).map_err(anyhow::Error::from)?;
        kept.bytes = received;
        done.fetch_add(n as u64, Ordering::Relaxed);
    }
    if kept.bytes != range.len() {
        let err = anyhow!(
            "Download failed: received {} bytes for a {}-byte chunk.",
            kept.bytes,
            range.len()
        );
        return Err(FetchError::Transient(err, None));
    }
    Ok(())
}

fn download_single(
    agent: &ureq::Agent,
    spec: &DownloadSpec,
    part: &Path,
    supports_ranges: bool,
    allow_loopback_http: bool,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let existing = fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    let mut offset = if supports_ranges && existing > 0 && existing < spec.size {
        existing
    } else {
        0
    };
    let mut response =
        send_following_safe_redirects(&spec.url, allow_loopback_http, MAX_REDIRECTS, |u| {
            let mut request = agent.get(u);
            if offset > 0 {
                request = request.header("Range", format!("bytes={offset}-"));
            }
            request
                .config()
                .timeout_recv_body(Some(Duration::from_secs(60 * 60)))
                .build()
                .call()
        })?;
    let status = response.status().as_u16();
    match status {
        206 if offset > 0 => {
            let content_range = response
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default();
            if !content_range
                .to_ascii_lowercase()
                .starts_with(&format!("bytes {offset}-"))
            {
                bail!("Download failed: invalid server response.");
            }
        }
        200..=299 => offset = 0,
        _ => bail!("Download failed (HTTP {status})."),
    }
    let mut file = if offset > 0 {
        OpenOptions::new().append(true).open(part)?
    } else {
        File::create(part)?
    };
    let mut written = offset;
    progress(written, spec.size);
    let mut reader = response.body_mut().as_reader();
    let mut buffer = vec![0u8; CHUNK];
    loop {
        crate::error::check_cancelled(cancel)?;
        let n = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(anyhow::Error::new(err).context("Download failed")),
        };
        if written + n as u64 > spec.size {
            bail!(
                "Download failed: the server sent more than the expected {} bytes.",
                spec.size
            );
        }
        file.write_all(&buffer[..n])?;
        written += n as u64;
        progress(written, spec.size);
    }
    file.sync_all()?;
    Ok(())
}

fn transport_error(err: ureq::Error) -> anyhow::Error {
    match err {
        ureq::Error::RequireHttpsOnly(_) => anyhow!("Model downloads must use an https:// URL."),
        ureq::Error::Io(io) => anyhow::Error::new(io).context("Download failed"),
        other => AiError::ServerUnreachable(format!("the download server ({other})")).into(),
    }
}

pub fn sha256_file(path: &Path, cancel: Option<&AtomicBool>) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        if let Some(cancel) = cancel {
            crate::error::check_cancelled(cancel)?;
        }
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn sidecar_path(path: &Path) -> PathBuf {
    with_suffix(path, ".sha256")
}

pub fn read_sidecar(path: &Path) -> Option<String> {
    let text = fs::read_to_string(sidecar_path(path)).ok()?;
    let digest = text.trim().to_ascii_lowercase();
    (digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit())).then_some(digest)
}

pub fn write_sidecar(path: &Path, digest: &str) -> Result<()> {
    lokalbot_core::library::write_atomic(
        &sidecar_path(path),
        digest.to_ascii_lowercase().as_bytes(),
    )
    .with_context(|| format!("recording the digest of {}", path.display()))
}

pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path
        .file_name()
        .map(|n| n.to_os_string())
        .unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn is_gguf_name(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gguf"))
}

pub(crate) fn gigabytes(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

pub fn free_space(dir: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        let c_path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
        let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), stat.as_mut_ptr()) };
        if rc != 0 {
            return None;
        }
        let stat = unsafe { stat.assume_init() };
        #[allow(clippy::useless_conversion)]
        let (available, block) = (u64::from(stat.f_bavail), u64::from(stat.f_frsize));
        Some(available.saturating_mul(block))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt as _;
        let wide: Vec<u16> = dir
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut available = 0u64;
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut available,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        (ok != 0).then_some(available)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = dir;
        None
    }
}

const MAX_EXTRACTED_BYTES: u64 = 16 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 200_000;

pub fn extract_archive(archive: &Path, dest: &Path) -> Result<()> {
    let name = file_name(archive).to_ascii_lowercase();
    fs::create_dir_all(dest).with_context(|| format!("creating {}", dest.display()))?;
    if !safe_metadata(dest)?.is_dir() {
        bail!("Expected an archive destination directory.");
    }
    let file = File::open(archive).with_context(|| format!("opening {}", archive.display()))?;
    if name.ends_with(".zip") {
        extract_zip(file, dest)
    } else if name.ends_with(".tar.gz") || name.ends_with(".tgz") {
        extract_tar(flate2::read::GzDecoder::new(io::BufReader::new(file)), dest)
    } else if name.ends_with(".tar.bz2") || name.ends_with(".tbz2") || name.ends_with(".tbz") {
        extract_tar(bzip2::read::BzDecoder::new(io::BufReader::new(file)), dest)
    } else if name.ends_with(".tar") {
        extract_tar(io::BufReader::new(file), dest)
    } else {
        bail!("Unsupported archive format: {name}")
    }
}

fn safe_relative(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => {
                #[cfg(windows)]
                if part.to_string_lossy().contains(':')
                    || part.to_string_lossy().ends_with(['.', ' '])
                {
                    return None;
                }
                out.push(part);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn link_inside(entry: &Path, target: &Path) -> Option<PathBuf> {
    if target.is_absolute() {
        return None;
    }
    let mut parts: Vec<std::ffi::OsString> = entry
        .parent()
        .map(|p| p.iter().map(|c| c.to_os_string()).collect())
        .unwrap_or_default();
    for component in target.components() {
        match component {
            Component::Normal(part) => parts.push(part.to_os_string()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    let out: PathBuf = parts.iter().collect();
    (!out.as_os_str().is_empty()).then_some(out)
}

#[derive(Default)]
struct Budget {
    bytes: u64,
    entries: usize,
}

impl Budget {
    fn charge(&mut self, bytes: u64) -> Result<()> {
        self.entries += 1;
        self.add_bytes(bytes)
    }

    fn add_bytes(&mut self, bytes: u64) -> Result<()> {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.entries > MAX_ENTRIES || self.bytes > MAX_EXTRACTED_BYTES {
            bail!("The archive expands beyond the allowed size.");
        }
        Ok(())
    }
}

fn safe_metadata(path: &Path) -> Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        if metadata.file_attributes() & 0x400 != 0 {
            bail!("Archive path is a reparse point: {}", path.display());
        }
    }
    if metadata.is_symlink() {
        bail!("Archive path is a symlink: {}", path.display());
    }
    Ok(metadata)
}

fn ensure_directory(dest: &Path, relative: &Path) -> Result<()> {
    let mut path = dest.to_path_buf();
    for part in relative {
        path.push(part);
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
                if !safe_metadata(&path)?.is_dir() {
                    bail!("Expected an archive directory: {}", path.display());
                }
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

fn copy_limited(
    reader: &mut dyn Read,
    target: &Path,
    declared: u64,
    mode: Option<u32>,
) -> Result<()> {
    if fs::symlink_metadata(target).is_ok() {
        if !safe_metadata(target)?.is_file() {
            bail!("Expected a regular file: {}", target.display());
        }
        fs::remove_file(target)?;
    }
    let mut out =
        File::create_new(target).with_context(|| format!("creating {}", target.display()))?;
    let copied = io::copy(&mut reader.take(declared.saturating_add(1)), &mut out)?;
    if copied != declared {
        bail!("An archive entry does not match its declared size.");
    }
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::PermissionsExt as _;
        out.set_permissions(fs::Permissions::from_mode(mode & 0o777))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    Ok(())
}

#[derive(Default)]
struct ArchiveFiles {
    budget: Budget,
    files: BTreeMap<PathBuf, (u64, Option<u32>)>,
    links: BTreeMap<PathBuf, PathBuf>,
}

impl ArchiveFiles {
    fn file(
        &mut self,
        dest: &Path,
        relative: PathBuf,
        reader: &mut dyn Read,
        size: u64,
        mode: Option<u32>,
    ) -> Result<()> {
        self.budget.charge(size)?;
        if self.links.contains_key(&relative) || self.files.contains_key(&relative) {
            bail!("Duplicate archive entry: {}", relative.display());
        }
        ensure_directory(dest, relative.parent().unwrap_or(Path::new("")))?;
        copy_limited(reader, &dest.join(&relative), size, mode)?;
        self.files.insert(relative, (size, mode));
        Ok(())
    }

    fn link(&mut self, relative: PathBuf, inside: Option<PathBuf>) -> Result<()> {
        let Some(inside) = inside else {
            bail!(
                "The archive contains a link that points outside it: {}",
                relative.display()
            );
        };
        self.budget.charge(0)?;
        if self.files.contains_key(&relative) || self.links.insert(relative, inside).is_some() {
            bail!("Duplicate archive link.");
        }
        Ok(())
    }

    fn finish(mut self, dest: &Path) -> Result<()> {
        for (alias, first) in &self.links {
            let mut source = first;
            for _ in 1..40 {
                let Some(next) = self.links.get(source) else {
                    break;
                };
                source = next;
            }
            let Some(&(size, mode)) = self.files.get(source) else {
                bail!(
                    "Expected a link to a file in this archive: {}",
                    alias.display()
                );
            };
            self.budget.add_bytes(size)?;
            ensure_directory(dest, alias.parent().unwrap_or(Path::new("")))?;
            let mut file = File::open(dest.join(source))?;
            copy_limited(&mut file, &dest.join(alias), size, mode)?;
        }
        Ok(())
    }
}

fn extract_tar<R: Read>(reader: R, dest: &Path) -> Result<()> {
    let mut archive = tar::Archive::new(reader);
    let mut files = ArchiveFiles::default();
    for entry in archive.entries()? {
        let mut entry = entry?;
        let raw = entry.path()?.into_owned();
        let Some(relative) = safe_relative(&raw) else {
            bail!("The archive contains an unsafe path: {}", raw.display());
        };
        let kind = entry.header().entry_type();
        if kind.is_dir() {
            files.budget.charge(0)?;
            ensure_directory(dest, &relative)?;
        } else if kind.is_symlink() || kind.is_hard_link() {
            let link = entry
                .link_name()?
                .ok_or_else(|| anyhow!("a link in the archive has no target"))?;
            let inside = if kind.is_hard_link() {
                safe_relative(&link)
            } else {
                link_inside(&relative, &link)
            };
            files.link(relative, inside)?;
        } else if kind.is_file()
            || kind == tar::EntryType::Continuous
            || kind == tar::EntryType::GNUSparse
        {
            let size = entry.size();
            let mode = entry.header().mode().ok();
            files.file(dest, relative, &mut entry, size, mode)?;
        } else {
            bail!("Unsupported archive entry: {}", raw.display());
        }
    }
    files.finish(dest)
}

fn extract_zip(file: File, dest: &Path) -> Result<()> {
    let mut archive =
        zip::ZipArchive::new(io::BufReader::new(file)).context("reading the zip archive")?;
    let mut files = ArchiveFiles::default();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        let Some(relative) = entry.enclosed_name().and_then(|p| safe_relative(&p)) else {
            bail!("The archive contains an unsafe path: {:?}", entry.name());
        };
        if entry.is_symlink() {
            let mut link = String::new();
            entry.take(4097).read_to_string(&mut link)?;
            if link.len() > 4096 || link.is_empty() {
                bail!("Invalid archive link target.");
            }
            let inside = link_inside(&relative, Path::new(&link));
            files.link(relative, inside)?;
        } else if entry.is_dir() {
            files.budget.charge(0)?;
            ensure_directory(dest, &relative)?;
        } else {
            let size = entry.size();
            let mode = entry.unix_mode();
            files.file(dest, relative, &mut entry, size, mode)?;
        }
    }
    files.finish(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::testing::{StubResponse, StubServer};
    use parking_lot::Mutex;

    fn options() -> Options {
        Options {
            minimum_ranged_bytes: 1000,
            part_bytes: 300,
            max_concurrent_parts: 3,
            allow_loopback_http: true,
            source: None,
            retry: RetryPolicy {
                idle_timeout: Duration::from_millis(300),
                tries_without_progress: 4,
                first_delay: Duration::from_millis(5),
                longest_delay: Duration::from_millis(20),
                ..RetryPolicy::default()
            },
        }
    }

    fn payload(len: usize) -> Vec<u8> {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend((0..len - 4).map(|i| (i * 31 % 251) as u8));
        bytes
    }

    fn spec(server: &StubServer, path: &str, bytes: &[u8], dest: PathBuf) -> DownloadSpec {
        DownloadSpec {
            url: server.url(path),
            sha256: hex::encode(Sha256::digest(bytes)),
            size: bytes.len() as u64,
            dest,
        }
    }

    #[test]
    fn refuses_unsafe_sources() {
        let sha = "a".repeat(64);
        assert!(
            source_refusal("http://example.com/x.gguf", &sha, false)
                .unwrap()
                .contains("https://")
        );
        assert!(source_refusal("http://127.0.0.1:9/x.gguf", &sha, false).is_some());
        assert_eq!(
            source_refusal("http://127.0.0.1:9/x.gguf", &sha, true),
            None
        );
        assert_eq!(
            source_refusal(
                "https://huggingface.co/a/b/resolve/main/x.gguf",
                &sha,
                false
            )
            .as_deref(),
            Some(UNPINNED_HUGGING_FACE_MESSAGE)
        );
        let pinned = format!(
            "https://huggingface.co/a/b/resolve/{}/x.gguf",
            "0".repeat(40)
        );
        assert_eq!(source_refusal(&pinned, &sha, false), None);
        assert!(source_refusal(&pinned, "abc", false).is_some());
    }

    #[test]
    #[cfg(unix)]
    fn a_part_file_sized_up_front_is_credited_only_for_what_it_holds() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("model.gguf.part");
        let size = 64 * 1024 * 1024;
        assert_eq!(stashed_bytes(&part, size), 0);
        fs::File::create(&part).unwrap().set_len(size).unwrap();
        assert!(stashed_bytes(&part, size) < 1024 * 1024);

        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let noise: Vec<u8> = (0..256 * 1024)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                (state >> 33) as u8
            })
            .collect();
        let mut file = fs::File::create(&part).unwrap();
        file.write_all(&noise).unwrap();
        file.sync_all().unwrap();
        assert_eq!(stashed_bytes(&part, size), noise.len() as u64);
        assert_eq!(stashed_bytes(&part, 1000), 1000);
    }

    #[test]
    fn ranges_cover_the_file_exactly() {
        let parts = ranges(1000, 300);
        assert_eq!(parts.len(), 4);
        assert_eq!(
            parts[3],
            ByteRange {
                index: 3,
                start: 900,
                end: 999
            }
        );
        assert_eq!(parts.iter().map(ByteRange::len).sum::<u64>(), 1000);
        assert!(ranges(0, 300).is_empty());
    }

    #[test]
    fn parallel_ranged_download_verifies_and_installs() {
        let bytes = payload(2_000);
        let server = StubServer::start(StubResponse::file_route("/model.gguf", bytes.clone()));
        let dir = tempfile::tempdir().unwrap();
        let spec = spec(
            &server,
            "/model.gguf",
            &bytes,
            dir.path().join("models/model.gguf"),
        );
        let mut last = (0, 0);
        download_with(
            &spec,
            &AtomicBool::new(false),
            &mut |d, t| last = (d, t),
            &options(),
        )
        .unwrap();
        assert_eq!(fs::read(&spec.dest).unwrap(), bytes);
        assert_eq!(read_sidecar(&spec.dest).unwrap(), spec.sha256);
        assert_eq!(last, (2_000, 2_000));
        assert!(
            server
                .requests()
                .iter()
                .filter(|r| r.header("range").is_some())
                .count()
                >= 7
        );
        let before = server.requests().len();
        download_with(&spec, &AtomicBool::new(false), &mut |_, _| {}, &options()).unwrap();
        assert_eq!(server.requests().len(), before);
    }

    #[test]
    fn small_files_stream_in_one_request_and_resume() {
        let bytes = payload(500);
        let server = StubServer::start(StubResponse::file_route("/small.gguf", bytes.clone()));
        let dir = tempfile::tempdir().unwrap();
        let spec = spec(
            &server,
            "/small.gguf",
            &bytes,
            dir.path().join("small.gguf"),
        );
        fs::write(with_suffix(&spec.dest, ".part"), &bytes[..120]).unwrap();
        download_with(&spec, &AtomicBool::new(false), &mut |_, _| {}, &options()).unwrap();
        assert_eq!(fs::read(&spec.dest).unwrap(), bytes);
        let gets: Vec<_> = server
            .requests()
            .into_iter()
            .filter(|r| r.method == "GET")
            .collect();
        assert_eq!(gets.len(), 1);
        assert_eq!(gets[0].header("range").as_deref(), Some("bytes=120-"));
    }

    #[test]
    fn requests_do_not_reuse_a_connection_an_http_1_0_server_closes() {
        use std::io::{BufRead as _, BufReader};
        use std::net::TcpListener;

        let bytes = payload(500);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let file = std::sync::Arc::new(bytes.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let file = file.clone();
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut request = String::new();
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 {
                            return;
                        }
                        if line == "\r\n" {
                            break;
                        }
                        request.push_str(&line);
                    }
                    let mut out = stream;
                    let _ = write!(
                        out,
                        "HTTP/1.0 200 OK\r\nContent-Length: {}\r\n\r\n",
                        file.len()
                    );
                    if request.starts_with("GET ") {
                        let _ = out.write_all(&file);
                    }
                    let _ = out.flush();
                    let _ = reader
                        .get_ref()
                        .set_read_timeout(Some(Duration::from_secs(2)));
                    let _ = reader.read(&mut [0u8; 1]);
                });
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let spec = DownloadSpec {
            url: format!("http://127.0.0.1:{port}/update.zip"),
            sha256: hex::encode(Sha256::digest(&bytes)),
            size: bytes.len() as u64,
            dest: dir.path().join("update.zip"),
        };
        download_with(&spec, &AtomicBool::new(false), &mut |_, _| {}, &options()).unwrap();
        assert_eq!(fs::read(&spec.dest).unwrap(), bytes);
    }

    #[test]
    fn digest_mismatch_is_rejected_and_cleaned_up() {
        let bytes = payload(500);
        let server = StubServer::start(StubResponse::file_route("/bad.gguf", bytes.clone()));
        let dir = tempfile::tempdir().unwrap();
        let mut spec = spec(&server, "/bad.gguf", &bytes, dir.path().join("bad.gguf"));
        spec.sha256 = "0".repeat(64);
        let err =
            download_with(&spec, &AtomicBool::new(false), &mut |_, _| {}, &options()).unwrap_err();
        assert!(err.to_string().contains("SHA-256"), "{err}");
        assert!(!spec.dest.exists());
        assert!(!with_suffix(&spec.dest, ".part").exists());
    }

    #[test]
    fn size_mismatch_and_non_gguf_are_rejected() {
        let bytes = b"NOPE-not-a-model".to_vec();
        let server = StubServer::start(StubResponse::file_route("/x.gguf", bytes.clone()));
        let dir = tempfile::tempdir().unwrap();
        let spec1 = spec(&server, "/x.gguf", &bytes, dir.path().join("x.gguf"));
        let err =
            download_with(&spec1, &AtomicBool::new(false), &mut |_, _| {}, &options()).unwrap_err();
        assert!(err.to_string().contains("not a GGUF"), "{err}");
        let mut spec2 = spec1.clone();
        spec2.size += 5;
        let err =
            download_with(&spec2, &AtomicBool::new(false), &mut |_, _| {}, &options()).unwrap_err();
        assert!(err.to_string().contains("bytes"), "{err}");
    }

    #[test]
    fn cancelled_download_keeps_its_resume_state() {
        let bytes = payload(2_000);
        let server = StubServer::start(StubResponse::file_route("/c.gguf", bytes.clone()));
        let dir = tempfile::tempdir().unwrap();
        let spec = spec(&server, "/c.gguf", &bytes, dir.path().join("c.gguf"));
        let cancel = AtomicBool::new(true);
        let err = download_with(&spec, &cancel, &mut |_, _| {}, &options()).unwrap_err();
        assert!(matches!(
            err.downcast_ref::<AiError>(),
            Some(AiError::Cancelled)
        ));
        assert!(!spec.dest.exists());
    }

    #[derive(Clone)]
    struct Answer {
        status: u16,
        tag: &'static str,
        extra: &'static str,
        cut_after: usize,
        silent: bool,
        slow: bool,
        ignores_range: bool,
        bytes: std::sync::Arc<Vec<u8>>,
    }

    impl Answer {
        fn whole(bytes: &[u8]) -> Self {
            Self {
                status: 206,
                tag: "\"v1\"",
                extra: "",
                cut_after: usize::MAX,
                silent: false,
                slow: false,
                ignores_range: false,
                bytes: std::sync::Arc::new(bytes.to_vec()),
            }
        }

        fn status(status: u16, extra: &'static str) -> Self {
            Self {
                status,
                extra,
                ..Self::whole(b"GGUF")
            }
        }

        fn cut(self, cut_after: usize) -> Self {
            Self { cut_after, ..self }
        }
    }

    struct FaultyServer {
        port: u16,
        ranges: std::sync::Arc<Mutex<Vec<(u64, u64)>>>,
    }

    impl FaultyServer {
        fn start(
            total: usize,
            answer: impl Fn(usize, u64) -> Answer + Send + Sync + 'static,
        ) -> Self {
            use std::io::{BufRead as _, BufReader};
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let ranges = std::sync::Arc::new(Mutex::new(Vec::new()));
            let log = ranges.clone();
            let answer = std::sync::Arc::new(answer);
            std::thread::spawn(move || {
                for mut stream in listener.incoming().flatten() {
                    let (log, answer) = (log.clone(), answer.clone());
                    std::thread::spawn(move || {
                        let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
                        let head = lines.next().unwrap_or_else(|| Ok(String::new())).unwrap();
                        let mut range = (0, total as u64 - 1);
                        for line in lines.map_while(|line| line.ok().filter(|l| !l.is_empty())) {
                            if let Some(spec) =
                                line.to_ascii_lowercase().strip_prefix("range: bytes=")
                            {
                                let (a, b) = spec.split_once('-').unwrap();
                                range = (a.parse().unwrap(), b.parse().unwrap_or(range.1));
                            }
                        }
                        if head.starts_with("HEAD") {
                            let _ = write!(
                                stream,
                                "HTTP/1.1 200 OK\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n"
                            );
                            return;
                        }
                        let number = {
                            let mut log = log.lock();
                            log.push(range);
                            log.len() - 1
                        };
                        let answer = answer(number, range.0);
                        let (status, body) = if answer.ignores_range {
                            (200, &answer.bytes[..])
                        } else if answer.status == 206 {
                            (206, &answer.bytes[range.0 as usize..=range.1 as usize])
                        } else {
                            (answer.status, &[][..])
                        };
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nETag: {}\r\nContent-Range: bytes {}-{}/{total}\r\n{}Connection: close\r\n\r\n",
                            body.len(),
                            answer.tag,
                            range.0,
                            range.1,
                            answer.extra
                        );
                        let body = &body[..body.len().min(answer.cut_after)];
                        if answer.slow {
                            for chunk in body.chunks(256) {
                                if stream.write_all(chunk).is_err() {
                                    return;
                                }
                                std::thread::sleep(Duration::from_millis(20));
                            }
                        } else {
                            let _ = stream.write_all(body);
                        }
                        let _ = stream.flush();
                        if answer.silent {
                            std::thread::sleep(Duration::from_secs(5));
                        }
                    });
                }
            });
            Self { port, ranges }
        }

        fn spec(&self, bytes: &[u8], dir: &Path) -> DownloadSpec {
            DownloadSpec {
                url: format!("http://127.0.0.1:{}/m.gguf", self.port),
                sha256: hex::encode(Sha256::digest(bytes)),
                size: bytes.len() as u64,
                dest: dir.join("m.gguf"),
            }
        }

        fn ranges(&self) -> Vec<(u64, u64)> {
            self.ranges.lock().clone()
        }
    }

    fn one_at_a_time() -> Options {
        Options {
            part_bytes: 1000,
            max_concurrent_parts: 1,
            ..options()
        }
    }

    #[test]
    fn dropped_parts_continue_from_the_bytes_they_already_have() {
        let bytes = payload(2_000);
        let served = Answer::whole(&bytes);
        let server = FaultyServer::start(bytes.len(), move |number, _| {
            served
                .clone()
                .cut(if number < 6 { 150 } else { usize::MAX })
        });
        let dir = tempfile::tempdir().unwrap();
        let spec = server.spec(&bytes, dir.path());
        let mut seen = Vec::new();
        download_with(
            &spec,
            &AtomicBool::new(false),
            &mut |done, _| seen.push(done),
            &one_at_a_time(),
        )
        .unwrap();
        assert_eq!(fs::read(&spec.dest).unwrap(), bytes);
        let starts: Vec<u64> = server.ranges().iter().map(|r| r.0).collect();
        assert_eq!(starts, [0, 150, 300, 450, 600, 750, 900, 1000]);
        assert!(seen.is_sorted(), "{seen:?}");
        assert_eq!(seen.last(), Some(&2_000));
    }

    #[test]
    fn a_silent_connection_is_replaced() {
        let bytes = payload(2_000);
        let served = Answer::whole(&bytes);
        let server = FaultyServer::start(bytes.len(), move |number, _| Answer {
            cut_after: if number == 0 { 400 } else { usize::MAX },
            silent: number == 0,
            ..served.clone()
        });
        let dir = tempfile::tempdir().unwrap();
        let spec = server.spec(&bytes, dir.path());
        let started = std::time::Instant::now();
        download_with(
            &spec,
            &AtomicBool::new(false),
            &mut |_, _| {},
            &one_at_a_time(),
        )
        .unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(server.ranges(), [(0, 999), (400, 999), (1000, 1999)]);
    }

    #[test]
    fn a_part_restarts_when_the_file_changed_on_the_server() {
        let bytes = payload(2_000);
        let old = Answer::whole(&vec![b'x'; 2_000]).cut(400);
        let new = Answer {
            tag: "\"v2\"",
            ..Answer::whole(&bytes)
        };
        let server = FaultyServer::start(bytes.len(), move |number, _| {
            if number == 0 {
                old.clone()
            } else {
                new.clone()
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let spec = server.spec(&bytes, dir.path());
        download_with(
            &spec,
            &AtomicBool::new(false),
            &mut |_, _| {},
            &one_at_a_time(),
        )
        .unwrap();
        assert_eq!(fs::read(&spec.dest).unwrap(), bytes);
        assert_eq!(
            server.ranges(),
            [(0, 999), (400, 999), (0, 999), (1000, 1999)]
        );
    }

    #[test]
    fn giving_up_is_bounded_and_the_next_run_starts_clean() {
        let bytes = payload(2_000);
        let served = Answer::whole(&bytes);
        let healed = std::sync::Arc::new(AtomicBool::new(false));
        let working = healed.clone();
        let server = FaultyServer::start(bytes.len(), move |number, _| {
            let working = number == 0 || working.load(Ordering::Relaxed);
            served.clone().cut(match (number, working) {
                (0, _) => 700,
                (_, true) => usize::MAX,
                _ => 0,
            })
        });
        let dir = tempfile::tempdir().unwrap();
        let spec = server.spec(&bytes, dir.path());
        download_with(
            &spec,
            &AtomicBool::new(false),
            &mut |_, _| {},
            &one_at_a_time(),
        )
        .unwrap_err();
        assert_eq!(server.ranges().len(), 5);
        healed.store(true, Ordering::Relaxed);
        let mut first = None;
        download_with(
            &spec,
            &AtomicBool::new(false),
            &mut |done, _| {
                first.get_or_insert(done);
            },
            &one_at_a_time(),
        )
        .unwrap();
        assert_eq!(first, Some(0));
        assert_eq!(server.ranges()[5..], [(0, 999), (1000, 1999)]);
        assert_eq!(fs::read(&spec.dest).unwrap(), bytes);
    }

    #[test]
    fn a_server_without_a_file_version_restarts_the_part_and_still_gives_up() {
        let bytes = payload(2_000);
        let served = Answer {
            tag: "W/\"weak\"",
            ..Answer::whole(&bytes).cut(400)
        };
        let server = FaultyServer::start(bytes.len(), move |_, _| served.clone());
        let dir = tempfile::tempdir().unwrap();
        let spec = server.spec(&bytes, dir.path());
        download_with(
            &spec,
            &AtomicBool::new(false),
            &mut |_, _| {},
            &one_at_a_time(),
        )
        .unwrap_err();
        assert_eq!(server.ranges(), [(0, 999); 4]);
    }

    #[test]
    fn refusals_fail_at_once_and_a_busy_server_is_asked_again() {
        let bytes = payload(2_000);
        let dir = tempfile::tempdir().unwrap();
        for status in [401, 403, 404, 416] {
            let server = FaultyServer::start(bytes.len(), move |_, _| Answer::status(status, ""));
            let spec = server.spec(&bytes, dir.path());
            let err = download_with(
                &spec,
                &AtomicBool::new(false),
                &mut |_, _| {},
                &one_at_a_time(),
            )
            .unwrap_err();
            assert!(err.to_string().contains(&status.to_string()), "{err}");
            assert_eq!(server.ranges().len(), 1);
        }
        let served = Answer::whole(&bytes);
        let server = FaultyServer::start(bytes.len(), move |number, _| match number {
            0 => Answer::status(503, "Retry-After: 0.4\r\n"),
            1 => Answer::status(429, ""),
            _ => served.clone(),
        });
        let spec = server.spec(&bytes, dir.path());
        let started = std::time::Instant::now();
        download_with(
            &spec,
            &AtomicBool::new(false),
            &mut |_, _| {},
            &one_at_a_time(),
        )
        .unwrap();
        assert!(started.elapsed() >= Duration::from_millis(400));
        assert_eq!(server.ranges().len(), 4);
    }

    #[test]
    fn a_fatal_range_error_stops_a_streaming_peer_without_retrying() {
        let bytes = payload(16_384);
        let served = Answer {
            slow: true,
            ..Answer::whole(&bytes)
        };
        let (started, wait) = mpsc::channel();
        let wait = Mutex::new(wait);
        let server = FaultyServer::start(bytes.len(), move |_, start| {
            if start == 0 {
                wait.lock().recv_timeout(Duration::from_secs(3)).unwrap();
                Answer::status(403, "")
            } else {
                served.clone()
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let spec = server.spec(&bytes, dir.path());
        let mut received = 0;
        let err = download_with(
            &spec,
            &AtomicBool::new(false),
            &mut |done, _| {
                if received == 0 && done > 0 {
                    started.send(()).unwrap();
                }
                received = done;
            },
            &Options {
                part_bytes: 8192,
                ..options()
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("HTTP 403"), "{err}");
        assert!((1..8192).contains(&received), "{received} bytes received");
        let mut requested = server.ranges();
        requested.sort_unstable();
        assert_eq!(requested, [(0, 8191), (8192, 16383)]);
        assert!(!with_suffix(&spec.dest, ".part.json").exists());
        assert!(!spec.dest.exists());
    }

    #[test]
    fn cancellation_during_a_version_change_prevents_another_request() {
        let bytes = payload(2_000);
        let cancel = std::sync::Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let served = Answer::whole(&bytes);
        let server = FaultyServer::start(bytes.len(), move |number, _| {
            if number == 0 {
                return served.clone().cut(400);
            }
            stop.store(true, Ordering::Relaxed);
            Answer {
                tag: "\"v2\"",
                ..served.clone()
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let spec = server.spec(&bytes, dir.path());
        let err = download_with(&spec, &cancel, &mut |_, _| {}, &one_at_a_time()).unwrap_err();
        assert!(crate::error::is_cancelled(&err), "{err}");
        assert_eq!(server.ranges(), [(0, 999), (400, 999)]);
        assert!(!spec.dest.exists());
    }

    #[test]
    fn a_resumed_range_never_accepts_the_whole_file() {
        let bytes = payload(2_000);
        let served = Answer::whole(&bytes);
        let server = FaultyServer::start(bytes.len(), move |number, _| Answer {
            cut_after: if number == 0 { 400 } else { usize::MAX },
            ignores_range: number > 0,
            ..served.clone()
        });
        let dir = tempfile::tempdir().unwrap();
        let spec = server.spec(&bytes, dir.path());
        let mut received = 0;
        let err = download_with(
            &spec,
            &AtomicBool::new(false),
            &mut |done, _| received = done,
            &one_at_a_time(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("HTTP 200"), "{err}");
        assert_eq!(received, 400);
        assert_eq!(server.ranges().len(), 2);
        assert_eq!(
            fs::read(with_suffix(&spec.dest, ".part")).unwrap()[400..],
            [0; 1600]
        );
    }

    #[test]
    fn cancelling_during_a_long_wait_returns_promptly() {
        let bytes = payload(2_000);
        let server = FaultyServer::start(bytes.len(), |_, _| {
            Answer::status(503, "Retry-After: 30\r\n")
        });
        let dir = tempfile::tempdir().unwrap();
        let spec = server.spec(&bytes, dir.path());
        let cancel = AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                cancel.store(true, Ordering::Relaxed);
            });
            let started = std::time::Instant::now();
            let err = download_with(&spec, &cancel, &mut |_, _| {}, &options()).unwrap_err();
            assert!(crate::error::is_cancelled(&err), "{err}");
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "{:?}",
                started.elapsed()
            );
        });
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_full_disk_stops_at_once_and_counts_nothing() {
        let bytes = payload(2_000);
        let served = Answer::whole(&bytes);
        let server = FaultyServer::start(bytes.len(), move |_, _| served.clone());
        let options = one_at_a_time();
        let done = AtomicU64::new(0);
        let err = fetch_part_retrying(
            &download_agent(&options),
            &server.spec(&bytes, Path::new("/")).url,
            ranges(2_000, 1_000)[0],
            2_000,
            Path::new("/dev/full"),
            &done,
            &options,
            &|| Ok(()),
        )
        .unwrap_err();
        let io = err.downcast_ref::<io::Error>().unwrap();
        assert_eq!(io.kind(), io::ErrorKind::StorageFull);
        assert_eq!(
            (server.ranges().len(), done.load(Ordering::Relaxed)),
            (1, 0)
        );
    }

    fn tar_gz(entries: &[(&str, &[u8])], links: &[(&str, &str)]) -> Vec<u8> {
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            Vec::new(),
            flate2::Compression::fast(),
        ));
        for (path, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder.append_data(&mut header, path, *data).unwrap();
        }
        for (path, target) in links {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            builder.append_link(&mut header, path, target).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn extracts_tar_gz_with_inside_links() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("rt.tar.gz");
        fs::write(
            &archive,
            tar_gz(
                &[
                    ("build/bin/llama-server", b"bin"),
                    ("build/bin/libllama.so.0", b"lib"),
                ],
                &[("build/bin/libllama.so", "libllama.so.0")],
            ),
        )
        .unwrap();
        let out = dir.path().join("out");
        extract_archive(&archive, &out).unwrap();
        assert_eq!(
            fs::read(out.join("build/bin/llama-server")).unwrap(),
            b"bin"
        );
        assert_eq!(fs::read(out.join("build/bin/libllama.so")).unwrap(), b"lib");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                fs::metadata(out.join("build/bin/llama-server"))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o111,
                0o111
            );
        }
    }

    #[test]
    fn archive_guard_resolves_library_aliases_only_to_extracted_files() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("runtime.tar.gz");
        let out = dir.path().join("out");
        fs::write(
            &archive,
            tar_gz(
                &[("lib.so.1", b"library")],
                &[("lib", "lib.so"), ("lib.so", "lib.so.1")],
            ),
        )
        .unwrap();
        extract_archive(&archive, &out).unwrap();
        assert_eq!(fs::read(out.join("lib")).unwrap(), b"library");
        assert!(fs::symlink_metadata(out.join("lib")).unwrap().is_file());
        fs::write(out.join("existing"), b"existing").unwrap();
        for links in [
            vec![("alias", "existing")],
            vec![("a", "b"), ("b", "a")],
            vec![("alias", "dir"), ("alias/child", "../lib")],
        ] {
            fs::write(&archive, tar_gz(&[], &links)).unwrap();
            assert!(extract_archive(&archive, &out).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn archive_guard_rejects_existing_links_at_each_destination() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        let other = dir.path().join("other");
        fs::create_dir(&other).unwrap();
        fs::create_dir(&out).unwrap();
        let marker = other.join("marker");
        fs::write(&marker, b"unchanged").unwrap();
        std::os::unix::fs::symlink(&other, out.join("linked")).unwrap();
        std::os::unix::fs::symlink(&marker, out.join("marker")).unwrap();
        let tar = dir.path().join("runtime.tar.gz");
        let zip_path = dir.path().join("runtime.zip");
        for path in ["linked/marker", "marker"] {
            fs::write(&tar, tar_gz(&[(path, b"sample")], &[])).unwrap();
            let mut zip = zip::ZipWriter::new(File::create(&zip_path).unwrap());
            zip.start_file(path, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"sample").unwrap();
            zip.finish().unwrap();
            for archive in [&tar, &zip_path] {
                assert!(extract_archive(archive, &out).is_err());
                assert_eq!(fs::read(&marker).unwrap(), b"unchanged");
            }
        }
        assert!(extract_archive(&tar, &out.join("linked")).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn archive_guard_rejects_windows_directory_junctions() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out");
        let other = dir.path().join("other");
        fs::create_dir(&out).unwrap();
        fs::create_dir(&other).unwrap();
        let marker = other.join("marker");
        fs::write(&marker, b"unchanged").unwrap();
        let junction = std::process::Command::new("cmd.exe")
            .current_dir(dir.path())
            .args(["/D", "/C", "mklink", "/J", r"out\linked", "other"])
            .output()
            .unwrap();
        assert!(junction.status.success());
        assert_eq!(fs::read(out.join("linked/marker")).unwrap(), b"unchanged");
        let archive = dir.path().join("runtime.tar.gz");
        fs::write(&archive, tar_gz(&[("linked/marker", b"sample")], &[])).unwrap();
        assert!(extract_archive(&archive, &out).is_err());
        assert!(extract_archive(&archive, &out.join("linked")).is_err());
        assert_eq!(fs::read(marker).unwrap(), b"unchanged");
    }

    #[test]
    fn archive_guard_limits_the_entire_alias_chain() {
        let dir = tempfile::tempdir().unwrap();
        for count in [40, 41] {
            let mut files = ArchiveFiles::default();
            files
                .file(dir.path(), "0".into(), &mut &b"x"[..], 1, None)
                .unwrap();
            for n in 1..=count {
                files
                    .link(n.to_string().into(), Some((n - 1).to_string().into()))
                    .unwrap();
            }
            assert_eq!(files.finish(dir.path()).is_ok(), count == 40);
        }
    }

    #[test]
    fn archive_guard_allows_forward_zip_aliases_and_counts_their_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("runtime.zip");
        let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.add_symlink("bin/alias", "../lib/file", options)
            .unwrap();
        zip.start_file("lib/file", options).unwrap();
        zip.write_all(b"library").unwrap();
        zip.finish().unwrap();
        let out = dir.path().join("out");
        extract_archive(&archive, &out).unwrap();
        assert_eq!(fs::read(out.join("bin/alias")).unwrap(), b"library");
        assert!(
            fs::symlink_metadata(out.join("bin/alias"))
                .unwrap()
                .is_file()
        );
        let mut files = ArchiveFiles::default();
        files
            .file(&out, "file".into(), &mut &b"x"[..], 1, None)
            .unwrap();
        files.link("alias".into(), Some("file".into())).unwrap();
        files.budget.bytes = MAX_EXTRACTED_BYTES;
        assert!(files.finish(&out).is_err());
        assert!(!out.join("alias").exists());
    }

    #[test]
    fn archive_guard_requires_a_regular_zip_link_target() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("runtime.zip");
        let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        zip.add_symlink("alias", "folder", options).unwrap();
        zip.start_file("alias/entry", options).unwrap();
        zip.write_all(b"fixture").unwrap();
        zip.finish().unwrap();
        assert!(extract_archive(&archive, &dir.path().join("out")).is_err());
    }

    #[test]
    fn rejects_traversal_in_tar_links() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("evil.tar.gz");
        fs::write(
            &archive,
            tar_gz(&[("ok.txt", b"x")], &[("link", "../../etc/passwd")]),
        )
        .unwrap();
        let err = extract_archive(&archive, &dir.path().join("out")).unwrap_err();
        assert!(err.to_string().contains("outside"), "{err}");
    }

    #[test]
    fn extracts_zip_and_rejects_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("rt.zip");
        {
            let mut zip = zip::ZipWriter::new(File::create(&archive).unwrap());
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zip.start_file("llama-server.exe", options).unwrap();
            zip.write_all(b"exe").unwrap();
            zip.start_file("ggml/ggml.dll", options).unwrap();
            zip.write_all(b"dll").unwrap();
            zip.finish().unwrap();
        }
        let out = dir.path().join("out");
        extract_archive(&archive, &out).unwrap();
        assert_eq!(fs::read(out.join("llama-server.exe")).unwrap(), b"exe");
        assert_eq!(fs::read(out.join("ggml/ggml.dll")).unwrap(), b"dll");

        let evil = dir.path().join("evil.zip");
        {
            let mut zip = zip::ZipWriter::new(File::create(&evil).unwrap());
            zip.start_file("../escape.txt", zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"x").unwrap();
            zip.finish().unwrap();
        }
        assert!(extract_archive(&evil, &dir.path().join("out2")).is_err());
        assert!(!dir.path().join("escape.txt").exists());
    }

    #[test]
    fn link_resolution_stays_lexical() {
        assert_eq!(
            link_inside(Path::new("a/b/link"), Path::new("../c")),
            Some(PathBuf::from("a/c"))
        );
        assert_eq!(link_inside(Path::new("a/link"), Path::new("../../x")), None);
        assert_eq!(
            link_inside(Path::new("link"), Path::new("/etc/passwd")),
            None
        );
        assert_eq!(safe_relative(Path::new("./a/../b")), None);
        assert_eq!(
            safe_relative(Path::new("./a/b")),
            Some(PathBuf::from("a/b"))
        );
    }

    #[test]
    fn failed_or_cancelled_promotion_preserves_existing_file_and_digest() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.gguf");
        let part = with_suffix(&dest, ".part");
        let old_bytes = payload(64);
        let old_sha = hex::encode(Sha256::digest(&old_bytes));
        fs::write(&dest, &old_bytes).unwrap();
        write_sidecar(&dest, &old_sha).unwrap();
        assert!(installed(&dest, old_bytes.len() as u64, &old_sha));

        let new_bytes = payload(96);
        let new_sha = hex::encode(Sha256::digest(&new_bytes));
        fs::write(&part, &new_bytes).unwrap();

        let err = promote_download(&part, &dest, &new_sha, &AtomicBool::new(true)).unwrap_err();
        assert!(crate::error::is_cancelled(&err), "{err:#}");
        assert!(installed(&dest, old_bytes.len() as u64, &old_sha));
        assert_eq!(fs::read(&dest).unwrap(), old_bytes);

        fs::remove_file(&part).unwrap();
        let err = promote_download(&part, &dest, &new_sha, &AtomicBool::new(false)).unwrap_err();
        assert!(!crate::error::is_cancelled(&err), "{err:#}");
        assert!(installed(&dest, old_bytes.len() as u64, &old_sha));
        assert_eq!(fs::read(&dest).unwrap(), old_bytes);
    }

    #[test]
    fn relative_redirects_resolve_against_the_complete_request_url() {
        let base = "https://example.org/v1/models/model.gguf?expired";
        for (location, expected) in [
            (
                "?signed=123",
                "https://example.org/v1/models/model.gguf?signed=123",
            ),
            (
                "../files/model.gguf",
                "https://example.org/v1/files/model.gguf",
            ),
            ("//cdn.example.org/data", "https://cdn.example.org/data"),
            (
                "?next=https://other.org",
                "https://example.org/v1/models/model.gguf?next=https://other.org",
            ),
        ] {
            assert_eq!(resolve_redirect_url(base, location).unwrap(), expected);
        }
    }

    #[test]
    fn redirect_policy_refuses_loopback_private_plaintext_and_credentials() {
        for disallowed in [
            "http://127.0.0.1/model.gguf",
            "https://127.0.0.1/model.gguf",
            "https://127.0.0.1./model.gguf",
            "https://127.1/model.gguf",
            "https://0x7f000001/model.gguf",
            "https://2130706433/model.gguf",
            "https://0177.0.0.1/model.gguf",
            "https://10.1/model.gguf",
            "https://0x0a000001/model.gguf",
            "https://localhost/model.gguf",
            "https://localhost./model.gguf",
            "https://sub.localhost/model.gguf",
            "https://[::1]/model.gguf",
            "https://[0::1]/model.gguf",
            "https://[::0]/model.gguf",
            "https://[::ffff:127.0.0.1]/model.gguf",
            "https://[0:0:0:0:0:ffff:127.0.0.1]/model.gguf",
            "https://[0::ffff:7f00:1]/model.gguf",
            "https://[::127.0.0.1]/model.gguf",
            "https://0.0.0.0/model.gguf",
            "https://[::]/model.gguf",
            "https://10.0.0.1/model.gguf",
            "https://172.16.0.1/model.gguf",
            "https://192.168.1.5/model.gguf",
            "https://169.254.169.254/latest/meta-data",
            "https://100.64.0.1/model.gguf",
            "https://box.ts.net/model.gguf",
            "https://printer.local/model.gguf",
            "https://router.home.arpa/model.gguf",
            "http://cdn.huggingface.co/model.gguf",
            "https://user:pass@cdn.huggingface.co/model.gguf",
        ] {
            assert!(!allows_redirect(disallowed, false), "{disallowed}");
        }
        assert!(allows_redirect("https://cdn-lfs.hf.co/model.gguf", false));
        assert!(allows_redirect("https://1.1.1.1/model.gguf", false));
        assert!(allows_redirect("http://127.0.0.1:8080/model.gguf", true));
        assert!(!allows_redirect("https://192.168.1.5/model.gguf", true));
    }

    #[test]
    fn downloader_refuses_redirect_to_disallowed_host_without_contacting_target() {
        use std::io::{BufRead as _, BufReader};
        use std::net::TcpListener;
        use std::sync::Arc;

        let target_hits = Arc::new(AtomicUsize::new(0));
        let target_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let target_port = target_listener.local_addr().unwrap().port();
        let target_hits_bg = target_hits.clone();
        std::thread::spawn(move || {
            for stream in target_listener.incoming().flatten() {
                target_hits_bg.fetch_add(1, Ordering::SeqCst);
                let mut out = stream;
                let _ = out.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\nleak");
                let _ = out.flush();
            }
        });

        let redirect_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let redirect_port = redirect_listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in redirect_listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    if line == "\r\n" {
                        break;
                    }
                    line.clear();
                }
                let mut out = stream;
                let _ = write!(
                    out,
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{target_port}/secret\r\nContent-Length: 0\r\n\r\n"
                );
                let _ = out.flush();
            }
        });

        let agent = download_agent(&Options {
            allow_loopback_http: true,
            ..Options::default()
        });
        let err = send_following_safe_redirects(
            &format!("http://127.0.0.1:{redirect_port}/start"),
            false,
            MAX_REDIRECTS,
            |url| agent.get(url).call(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("disallowed"), "{err:#}");
        assert_eq!(target_hits.load(Ordering::SeqCst), 0);

        let lan_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let lan_port = lan_listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for stream in lan_listener.incoming().flatten() {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    if line == "\r\n" {
                        break;
                    }
                    line.clear();
                }
                let mut out = stream;
                let _ = out.write_all(
                    b"HTTP/1.1 302 Found\r\nLocation: https://192.168.1.5/secret\r\nContent-Length: 0\r\n\r\n",
                );
                let _ = out.flush();
            }
        });
        let bytes = payload(64);
        let dir = tempfile::tempdir().unwrap();
        let spec = DownloadSpec {
            url: format!("http://127.0.0.1:{lan_port}/model.gguf"),
            sha256: hex::encode(Sha256::digest(&bytes)),
            size: bytes.len() as u64,
            dest: dir.path().join("model.gguf"),
        };
        let err =
            download_with(&spec, &AtomicBool::new(false), &mut |_, _| {}, &options()).unwrap_err();
        assert!(err.to_string().contains("disallowed"), "{err:#}");
    }
}
