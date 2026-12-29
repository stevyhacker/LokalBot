use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Result;
use parking_lot::Mutex;
use serde_json::Value;

use lokalbot_core::settings::ReasoningLevel;

use super::PlanError;
use crate::anthropic::ModelTraits;
use crate::error::AiError;
use crate::json as model_json;
use crate::think::{ChatRequest, Completion, ReasoningSupport, TaskReasoning, Usage};

pub const SYSTEM_PROMPT_FILE: &str = "system-prompt.txt";
const FALLBACK_SYSTEM_PROMPT: &str = "You are a helpful assistant.";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(900);
const STATUS_TIMEOUT: Duration = Duration::from_secs(20);
pub const SETUP_URL: &str = "https://code.claude.com/docs/en/setup";

fn executable_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["claude.exe", "claude.cmd"]
    } else {
        &["claude"]
    }
}

pub fn candidate_paths(home: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![
        home.join(".local/bin"),
        home.join(".claude/local"),
        home.join(".npm-global/bin"),
        home.join(".bun/bin"),
        home.join(".volta/bin"),
    ];
    if cfg!(windows) {
        if let Some(app_data) = std::env::var_os("APPDATA") {
            dirs.push(PathBuf::from(app_data).join("npm"));
        }
        dirs.push(home.join("AppData/Roaming/npm"));
    } else {
        dirs.push(PathBuf::from("/usr/local/bin"));
        dirs.push(PathBuf::from("/opt/homebrew/bin"));
    }
    dirs.into_iter()
        .flat_map(|dir| executable_names().iter().map(move |name| dir.join(name)))
        .collect()
}

pub fn locate_in(
    path: Option<&std::ffi::OsStr>,
    home: Option<&Path>,
    is_file: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let on_path = path
        .map(|p| std::env::split_paths(p).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| executable_names().iter().map(move |name| dir.join(name)));
    let known = home.map(candidate_paths).unwrap_or_default();
    on_path.chain(known).find(|candidate| is_file(candidate))
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    path.is_file()
}

#[cfg(unix)]
fn locate_with_login_shell() -> Option<PathBuf> {
    let shell = std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|s| s.is_absolute() && is_executable(s))
        .unwrap_or_else(|| PathBuf::from("/bin/sh"));
    let mut command = Command::new(shell);
    command.args(["-lc", "command -v claude"]);
    let output = crate::process::run_capture(command, Duration::from_secs(5)).ok()?;
    let path = PathBuf::from(output.stdout.lines().last()?.trim());
    (path.is_absolute() && is_executable(&path)).then_some(path)
}

pub fn locate(refresh: bool) -> Option<PathBuf> {
    static CACHED: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();
    let cache = CACHED.get_or_init(|| Mutex::new(None));
    if !refresh
        && let Some(found) = cache.lock().clone()
        && is_executable(&found)
    {
        return Some(found);
    }
    let path = std::env::var_os("PATH");
    let found = locate_in(path.as_deref(), home_dir().as_deref(), &is_executable);
    #[cfg(unix)]
    let found = found.or_else(locate_with_login_shell);
    *cache.lock() = found.clone();
    found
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
                        ext.eq_ignore_ascii_case("js") || ext.eq_ignore_ascii_case("exe")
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
        super::cli::strip_provider_secrets(&mut command);
        command.env_remove("CLAUDECODE");
        let mut path = vec![self.folder.clone()];
        if let Some(existing) = std::env::var_os("PATH") {
            path.extend(std::env::split_paths(&existing));
        }
        if cfg!(unix) {
            path.extend(["/usr/local/bin", "/usr/bin", "/bin"].map(PathBuf::from));
        }
        let mut seen = std::collections::HashSet::new();
        path.retain(|dir| !dir.as_os_str().is_empty() && seen.insert(dir.clone()));
        if let Ok(joined) = std::env::join_paths(path) {
            command.env("PATH", joined);
        }
        command
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AuthStatus {
    pub logged_in: bool,
    pub auth_method: Option<String>,
    pub email: Option<String>,
    pub subscription_type: Option<String>,
}

impl AuthStatus {
    pub fn parse(text: &str) -> Option<Self> {
        let json: Value = serde_json::from_str(text.trim()).ok()?;
        let text = |key: &str| json.get(key).and_then(Value::as_str).map(str::to_string);
        Some(Self {
            logged_in: json.get("loggedIn")?.as_bool()?,
            auth_method: text("authMethod"),
            email: text("email"),
            subscription_type: text("subscriptionType"),
        })
    }

    pub fn uses_subscription(&self) -> bool {
        self.auth_method.as_deref() == Some("claude.ai")
    }

    pub fn plan_name(&self) -> Option<String> {
        let kind = self
            .subscription_type
            .as_deref()
            .filter(|k| !k.is_empty())?;
        let mut chars = kind.chars();
        let first = chars.next()?;
        Some(first.to_uppercase().chain(chars).collect())
    }
}

fn run_short(executable: &Path, arguments: &[&str]) -> Result<crate::process::Captured> {
    let launch = Launch::for_executable(executable);
    let command = launch.command(&arguments.iter().map(|a| a.to_string()).collect::<Vec<_>>());
    crate::process::run_capture(command, STATUS_TIMEOUT)
        .map_err(|err| PlanError::ClaudeFailed(format!("Claude Code couldn't start: {err}")).into())
}

pub fn auth_status(executable: &Path) -> Result<AuthStatus> {
    let output = run_short(executable, &["auth", "status"])?;
    AuthStatus::parse(&output.stdout).ok_or_else(|| {
        PlanError::ClaudeFailed(
            "Claude Code didn't report its sign-in status. Update Claude Code and try again."
                .into(),
        )
        .into()
    })
}

pub fn version(executable: &Path) -> Option<String> {
    let output = run_short(executable, &["--version"]).ok()?;
    let text = output.stdout.trim();
    (!text.is_empty()).then(|| text.chars().take(80).collect())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelEntry {
    pub slug: String,
    pub resolved_model: String,
    pub display_name: String,
    pub model_label: String,
    pub overflow: bool,
    pub effort_levels: Vec<ReasoningLevel>,
    pub supports_thinking_off: Option<bool>,
}

const INITIALIZE_MODELS_ARGUMENTS: [&str; 16] = [
    "-p",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--verbose",
    "--no-session-persistence",
    "--safe-mode",
    "--tools",
    "",
    "--strict-mcp-config",
    "--mcp-config",
    r#"{"mcpServers":{}}"#,
    "--disable-slash-commands",
    "--setting-sources",
    "",
];

const INITIALIZE_MODELS_INPUT: &str = "{\"type\":\"control_request\",\"request_id\":\"lokalbot-models\",\"request\":{\"subtype\":\"initialize\"}}\n";

#[derive(Default)]
struct ModelCache {
    models: Vec<ModelEntry>,
    observed: HashMap<String, String>,
    attempted: bool,
}

fn model_cache() -> &'static Mutex<ModelCache> {
    static CACHE: OnceLock<Mutex<ModelCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(ModelCache::default()))
}

pub fn fallback_models() -> Vec<ModelEntry> {
    [
        ("", "Claude Code default", ""),
        ("fable", "Fable", "Fable"),
        ("opus", "Opus", "Opus"),
        ("sonnet", "Sonnet", "Sonnet"),
        ("haiku", "Haiku", "Haiku"),
    ]
    .into_iter()
    .map(|(slug, display_name, model_label)| ModelEntry {
        slug: slug.into(),
        resolved_model: String::new(),
        display_name: display_name.into(),
        model_label: model_label.into(),
        overflow: false,
        effort_levels: Vec::new(),
        supports_thinking_off: None,
    })
    .collect()
}

fn split_context_suffix(value: &str) -> (&str, bool) {
    let bytes = value.as_bytes();
    if bytes.len() >= 4 && bytes[bytes.len() - 4..].eq_ignore_ascii_case(b"[1m]") {
        (&value[..value.len() - 4], true)
    } else {
        (value, false)
    }
}

fn is_ascii_word(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_alphabetic())
}

fn capitalize_ascii(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

pub fn format_model_id(id: &str) -> Option<String> {
    let trimmed = id.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (base, has_1m) = split_context_suffix(trimmed);
    let lowered = base.to_ascii_lowercase();
    let parts: Vec<&str> = lowered.split('-').collect();
    if parts.len() < 3 || parts[0] != "claude" {
        return None;
    }
    let suffix = if has_1m { " (1M)" } else { "" };
    if is_ascii_word(parts[1])
        && parts[2].len() <= 2
        && let Ok(major) = parts[2].parse::<u32>()
    {
        let minor = parts
            .get(3)
            .filter(|p| p.len() <= 2)
            .and_then(|p| p.parse::<u32>().ok());
        let family = capitalize_ascii(parts[1]);
        let version = match minor {
            Some(minor) => format!("{major}.{minor}"),
            None => major.to_string(),
        };
        return Some(format!("{family} {version}{suffix}"));
    }
    if parts[1].len() <= 2
        && let Ok(major) = parts[1].parse::<u32>()
    {
        if parts.len() >= 4
            && parts[2].len() <= 2
            && let Ok(minor) = parts[2].parse::<u32>()
            && is_ascii_word(parts[3])
        {
            let family = capitalize_ascii(parts[3]);
            return Some(format!("{family} {major}.{minor}{suffix}"));
        }
        if is_ascii_word(parts[2]) {
            let family = capitalize_ascii(parts[2]);
            return Some(format!("{family} {major}{suffix}"));
        }
    }
    None
}

fn description_lead(description: &str) -> Option<String> {
    let (lead, _) = description.split_once(" · ")?;
    let trimmed = lead.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn parse_effort_levels(raw: Option<&Value>) -> Vec<ReasoningLevel> {
    let Some(items) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut levels = Vec::new();
    for item in items {
        let Some(token) = item.as_str() else {
            continue;
        };
        let level = match token.trim().to_ascii_lowercase().as_str() {
            "low" => Some(ReasoningLevel::Low),
            "medium" => Some(ReasoningLevel::Medium),
            "high" => Some(ReasoningLevel::High),
            "xhigh" => Some(ReasoningLevel::Xhigh),
            "max" => Some(ReasoningLevel::Max),
            _ => None,
        };
        if let Some(level) = level
            && !levels.contains(&level)
        {
            levels.push(level);
        }
    }
    levels
}

pub fn parse_models_output(text: &str) -> Vec<ModelEntry> {
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(json) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if json.get("type").and_then(Value::as_str) != Some("control_response") {
            continue;
        }
        let Some(envelope) = json.get("response") else {
            continue;
        };
        if envelope.get("subtype").and_then(Value::as_str) != Some("success") {
            continue;
        }
        let Some(list) = envelope
            .get("response")
            .and_then(|r| r.get("models"))
            .and_then(Value::as_array)
        else {
            continue;
        };
        let parsed = parse_model_list(list);
        if !parsed.is_empty() {
            return parsed;
        }
    }
    Vec::new()
}

fn parse_model_list(list: &[Value]) -> Vec<ModelEntry> {
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for item in list {
        let raw_value = item
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if raw_value.is_empty() {
            continue;
        }
        let slug = if raw_value.eq_ignore_ascii_case("default") {
            String::new()
        } else {
            raw_value.to_string()
        };
        if !seen.insert(slug.to_ascii_lowercase()) {
            continue;
        }
        let mut resolved_model = item
            .get("resolvedModel")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if resolved_model.is_empty() && !slug.is_empty() {
            resolved_model = slug.clone();
        }
        let raw_display_name = item
            .get("displayName")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let (model_label, display_name) = if slug.is_empty() {
            let resolved_label = format_model_id(&resolved_model)
                .or_else(|| description_lead(description))
                .unwrap_or_default();
            let display = if resolved_label.is_empty() {
                "Claude Code default".to_string()
            } else {
                format!("Claude Code default ({resolved_label})")
            };
            (resolved_label, display)
        } else {
            let resolved_label = if !raw_display_name.is_empty()
                && raw_display_name.chars().any(|c| c.is_ascii_digit())
            {
                raw_display_name.to_string()
            } else if let Some(formatted) =
                format_model_id(&resolved_model).or_else(|| format_model_id(&slug))
            {
                formatted
            } else if !raw_display_name.is_empty() {
                raw_display_name.to_string()
            } else {
                slug.clone()
            };
            (resolved_label.clone(), resolved_label)
        };
        let overflow = item
            .get("overflow")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let effort_levels = parse_effort_levels(item.get("supportedEffortLevels"));
        let supports_thinking_off = item.get("supportsThinkingOff").and_then(Value::as_bool);
        entries.push(ModelEntry {
            slug,
            resolved_model,
            display_name,
            model_label,
            overflow,
            effort_levels,
            supports_thinking_off,
        });
    }
    entries
}

pub fn picker_choices(
    models: &[ModelEntry],
    selection: &str,
    default_title: &str,
) -> Vec<(String, String)> {
    let fallback;
    let source = if models.is_empty() {
        fallback = fallback_models();
        fallback.as_slice()
    } else {
        models
    };
    let mut list: Vec<(String, String)> = source
        .iter()
        .map(|entry| {
            if entry.slug.is_empty() {
                let label = if entry.model_label.is_empty() {
                    default_title.to_string()
                } else {
                    format!("{default_title} ({})", entry.model_label)
                };
                (String::new(), label)
            } else {
                (entry.slug.clone(), entry.display_name.clone())
            }
        })
        .collect();
    if !list.iter().any(|(slug, _)| slug.is_empty()) {
        list.insert(0, (String::new(), default_title.to_string()));
    }
    let trimmed = selection.trim();
    if !trimmed.is_empty() && !list.iter().any(|(slug, _)| slug == trimmed) {
        let label = format_model_id(trimmed).unwrap_or_else(|| trimmed.to_string());
        list.push((trimmed.to_string(), label));
    }
    list
}

fn label_for_resolved_id(resolved: &str, models: &[ModelEntry]) -> String {
    if let Some(entry) = models.iter().find(|e| {
        (!e.resolved_model.is_empty() && e.resolved_model.eq_ignore_ascii_case(resolved))
            || (!e.slug.is_empty() && e.slug.eq_ignore_ascii_case(resolved))
    }) && !entry.model_label.is_empty()
    {
        return entry.model_label.clone();
    }
    format_model_id(resolved).unwrap_or_else(|| resolved.to_string())
}

pub fn display_name_in(
    model: &str,
    models: &[ModelEntry],
    observed: &HashMap<String, String>,
) -> Option<String> {
    let trimmed = model.trim();
    let (base, has_1m) = split_context_suffix(trimmed);
    let suffix = if has_1m { " (1M)" } else { "" };
    let key = base.to_ascii_lowercase();
    if base.is_empty() {
        if let Some(resolved) = observed.get("")
            && !resolved.is_empty()
        {
            let label = label_for_resolved_id(resolved, models);
            return Some(format!("{label} (default)"));
        }
        if let Some(entry) = models.iter().find(|e| e.slug.is_empty())
            && !entry.model_label.is_empty()
        {
            return Some(format!("{} (default)", entry.model_label));
        }
        return None;
    }
    if let Some(resolved) = observed.get(&key)
        && !resolved.is_empty()
    {
        let label = label_for_resolved_id(resolved, models);
        return Some(format!("{label}{suffix}"));
    }
    if let Some(entry) = models
        .iter()
        .find(|e| e.slug.eq_ignore_ascii_case(base) || e.resolved_model.eq_ignore_ascii_case(base))
        && !entry.model_label.is_empty()
    {
        return Some(format!("{}{suffix}", entry.model_label));
    }
    Some(format_model_id(trimmed).unwrap_or_else(|| trimmed.to_string()))
}

pub fn display_name_for(model: &str) -> Option<String> {
    let cache = model_cache().lock();
    display_name_in(model, &cache.models, &cache.observed)
}

pub fn cached_models() -> Vec<ModelEntry> {
    model_cache().lock().models.clone()
}

pub fn record_resolved_model(requested: &str, resolved: &str) {
    let key = requested.trim().to_ascii_lowercase();
    let clean = resolved.trim();
    if clean.is_empty() {
        return;
    }
    model_cache().lock().observed.insert(key, clean.to_string());
}

fn initialize_arguments() -> Vec<String> {
    INITIALIZE_MODELS_ARGUMENTS
        .iter()
        .map(|arg| (*arg).to_string())
        .collect()
}

pub(crate) fn probe_models(executable: &Path) -> Option<Vec<ModelEntry>> {
    let directory = tempfile::Builder::new()
        .prefix("LokalBot-claude-models-")
        .tempdir()
        .ok()?;
    let args = initialize_arguments();
    let mut command = Launch::for_executable(executable).command(&args);
    command
        .current_dir(directory.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = run_child(
        command,
        INITIALIZE_MODELS_INPUT,
        None,
        STATUS_TIMEOUT,
        &mut |_| {},
    )
    .ok()?;
    drop(directory);
    if output.status != Some(0) {
        return None;
    }
    let parsed = parse_models_output(&output.stdout);
    (!parsed.is_empty()).then_some(parsed)
}

pub fn models_live(executable: &Path) -> Option<Vec<ModelEntry>> {
    let parsed = probe_models(executable)?;
    let mut cache = model_cache().lock();
    cache.models = parsed.clone();
    cache.observed.clear();
    cache.attempted = true;
    Some(parsed)
}

pub fn models(executable: &Path) -> Vec<ModelEntry> {
    models_live(executable).unwrap_or_else(fallback_models)
}

pub fn refresh_models(force: bool) -> Vec<ModelEntry> {
    {
        let cache = model_cache().lock();
        if !force && cache.attempted {
            return cache.models.clone();
        }
    }
    let Some(executable) = locate(force) else {
        model_cache().lock().attempted = true;
        return Vec::new();
    };
    if let Some(discovered) = models_live(&executable) {
        return discovered;
    }
    model_cache().lock().attempted = true;
    cached_models()
}

fn cached_entry(model: &str) -> Option<ModelEntry> {
    let trimmed = model.trim();
    let (base, _) = split_context_suffix(trimmed);
    model_cache()
        .lock()
        .models
        .iter()
        .find(|entry| {
            entry.slug.eq_ignore_ascii_case(base)
                || (!base.is_empty() && entry.resolved_model.eq_ignore_ascii_case(base))
        })
        .cloned()
}

pub(crate) fn traits_for(model: &str, entry: Option<&ModelEntry>) -> (ReasoningSupport, bool) {
    use ReasoningLevel::*;
    if let Some(entry) = entry {
        let resolved_traits = ModelTraits::new(&entry.resolved_model.replace("[1m]", ""));
        if !entry.effort_levels.is_empty() {
            let thinks_by_default = entry
                .supports_thinking_off
                .map(|off| !off)
                .unwrap_or(resolved_traits.thinks_by_default);
            return (
                ReasoningSupport::new(&entry.effort_levels, resolved_traits.default_effort),
                thinks_by_default,
            );
        }
        if entry.supports_thinking_off == Some(true) {
            return (ReasoningSupport::unavailable(), false);
        }
        if !entry.resolved_model.is_empty() {
            return (
                resolved_traits.reasoning_support(),
                resolved_traits.thinks_by_default,
            );
        }
    }
    let name = model.trim().to_lowercase();
    let alias = [
        "default", "opus", "sonnet", "haiku", "fable", "best", "opusplan",
    ]
    .contains(&name.as_str());
    if name.is_empty() || alias || (name.ends_with("[1m]") && !name.starts_with("claude-")) {
        return (
            ReasoningSupport::new(&[Low, Medium, High, Xhigh, Max], None),
            true,
        );
    }
    let traits = ModelTraits::new(&name.replace("[1m]", ""));
    (traits.reasoning_support(), traits.thinks_by_default)
}

pub(crate) fn traits(model: &str) -> (ReasoningSupport, bool) {
    let entry = cached_entry(model);
    traits_for(model, entry.as_ref())
}

pub(crate) fn effort(
    model: &str,
    level: ReasoningLevel,
    reasoning: TaskReasoning,
) -> Option<ReasoningLevel> {
    let (support, thinks_by_default) = traits(model);
    if let Some(level) = support.request_level(level, reasoning) {
        return Some(level);
    }
    if reasoning == TaskReasoning::Off && thinks_by_default {
        return support.clamp(ReasoningLevel::Off);
    }
    None
}

pub(crate) fn reasoning_allowance(
    model: &str,
    level: ReasoningLevel,
    request: &ChatRequest,
) -> u32 {
    let (_, thinks_by_default) = traits(model);
    if !thinks_by_default {
        return 0;
    }
    if request.reasoning == TaskReasoning::Off {
        if let Some(chosen) = effort(model, level, TaskReasoning::Off)
            && chosen != ReasoningLevel::Off
        {
            return chosen.budget_tokens().unwrap_or(0);
        }
        return 0;
    }
    if let Some(chosen) = effort(model, level, request.reasoning) {
        return chosen.budget_tokens().unwrap_or(0);
    }
    request
        .max_tokens
        .map(|a| a.max(1))
        .unwrap_or(crate::think::DEFAULT_THINKING_BUDGET)
        .min(crate::think::DEFAULT_THINKING_BUDGET)
}

pub fn arguments(
    model: &str,
    level: ReasoningLevel,
    request: &ChatRequest,
    streaming: bool,
) -> Vec<String> {
    let structured = request.json_schema.is_some();
    let mut arguments: Vec<String> = vec!["-p".into()];
    if structured {
        arguments.extend(["--input-format".into(), "stream-json".into()]);
    }
    arguments.extend([
        "--output-format".into(),
        if streaming || structured {
            "stream-json"
        } else {
            "json"
        }
        .into(),
    ]);
    if streaming || structured {
        arguments.push("--verbose".into());
    }
    if streaming {
        arguments.push("--include-partial-messages".into());
    }
    arguments.extend(
        [
            "--no-session-persistence",
            "--safe-mode",
            "--tools",
            "",
            "--strict-mcp-config",
            "--mcp-config",
            r#"{"mcpServers":{}}"#,
            "--disable-slash-commands",
            "--setting-sources",
            "",
            "--system-prompt-file",
            SYSTEM_PROMPT_FILE,
        ]
        .map(String::from),
    );
    let model = model.trim();
    if !model.is_empty() {
        arguments.extend(["--model".into(), model.to_string()]);
    }
    if let Some(effort) = effort(model, level, request.reasoning) {
        arguments.extend([
            "--effort".into(),
            crate::think::effort_value(effort).to_string(),
        ]);
    }
    arguments
}

pub fn input(request: &ChatRequest) -> String {
    let text = request
        .context
        .iter()
        .chain(std::iter::once(&request.user))
        .filter(|text| !text.trim().is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n\n");
    let Some(schema) = &request.json_schema else {
        return text;
    };
    let initialize = serde_json::json!({
        "type": "control_request",
        "request_id": "lokalbot-schema",
        "request": {
            "subtype": "initialize",
            "jsonSchema": model_json::sort_keys(schema.clone()),
        },
    });
    let message = serde_json::json!({
        "type": "user",
        "message": {"role": "user", "content": [{"type": "text", "text": text}]},
    });
    format!("{initialize}\n{message}\n")
}

pub(crate) fn parse_result(json: &Value, wants_structured: bool) -> Result<Completion> {
    let message = json
        .get("result")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let is_error = json.get("is_error").and_then(Value::as_bool) == Some(true)
        || json
            .get("subtype")
            .and_then(Value::as_str)
            .is_some_and(|s| s.starts_with("error"));
    if is_error {
        return Err(failure(
            &message,
            json.get("api_error_status").and_then(Value::as_u64),
        ));
    }
    let stop_reason = json.get("stop_reason").and_then(Value::as_str);
    if stop_reason == Some("refusal") {
        return Err(
            AiError::BadResponse("model refusal: Claude declined this request".into()).into(),
        );
    }
    let mut text = message;
    if wants_structured
        && let Some(structured) = json
            .get("structured_output")
            .filter(|v| v.is_object() || v.is_array())
    {
        text = model_json::sort_keys(structured.clone()).to_string();
    }
    let truncated = matches!(
        stop_reason,
        Some("max_tokens" | "model_context_window_exceeded")
    );
    if !truncated && text.is_empty() {
        return Err(AiError::BadResponse("Claude returned no text".into()).into());
    }
    let usage = json.get("usage").map(|usage| {
        let read = |key: &str| usage.get(key).and_then(Value::as_u64);
        Usage {
            prompt_tokens: read("input_tokens").map(|uncached| {
                uncached
                    + read("cache_creation_input_tokens").unwrap_or(0)
                    + read("cache_read_input_tokens").unwrap_or(0)
            }),
            completion_tokens: read("output_tokens"),
        }
    });
    Ok(Completion {
        text: if truncated {
            model_json::visible_text_of_truncated(&text)
        } else {
            model_json::strip_reasoning(&text)
        },
        truncated,
        cancelled: false,
        usage,
        attempts: 1,
    })
}

pub(crate) fn failure(message: &str, api_status: Option<u64>) -> anyhow::Error {
    let lowered = message.to_lowercase();
    if lowered.contains("not logged in")
        || lowered.contains("/login")
        || lowered.contains("invalid api key")
        || lowered.contains("oauth token")
        || api_status == Some(401)
    {
        return PlanError::ClaudeSignInRequired.into();
    }
    if api_status == Some(429)
        || lowered.contains("usage limit")
        || lowered.contains("limit reached")
    {
        return PlanError::ClaudeUsageLimitReached(message.chars().take(300).collect()).into();
    }
    if let Some(status) = api_status.filter(|s| (400..=599).contains(s)) {
        let detail = if message.is_empty() {
            "the request failed".to_string()
        } else {
            message.chars().take(600).collect()
        };
        return AiError::HttpStatus {
            code: status as u16,
            detail,
            retry_after: None,
        }
        .into();
    }
    let detail = if message.is_empty() {
        "the request failed".to_string()
    } else {
        message.chars().take(600).collect()
    };
    AiError::BadResponse(format!("Claude Code: {detail}")).into()
}

pub(crate) fn parse_stream_line(line: &str) -> (Option<String>, Option<Value>) {
    let Ok(json) = serde_json::from_str::<Value>(line.trim()) else {
        return (None, None);
    };
    match json.get("type").and_then(Value::as_str) {
        Some("stream_event") => {
            let delta = json
                .get("event")
                .filter(|e| e.get("type").and_then(Value::as_str) == Some("content_block_delta"))
                .and_then(|e| e.get("delta"))
                .filter(|d| d.get("type").and_then(Value::as_str) == Some("text_delta"))
                .and_then(|d| d.get("text"))
                .and_then(Value::as_str)
                .map(str::to_string);
            (delta, None)
        }
        Some("result") => (None, Some(json)),
        _ => (None, None),
    }
}

#[derive(Debug, Default)]
pub struct Output {
    pub status: Option<i32>,
    pub stdout: String,
    pub stderr_tail: String,
    pub cancelled: bool,
}

pub trait Runner: Send + Sync {
    fn run(
        &self,
        arguments: &[String],
        input: &str,
        files: &[(&str, &str)],
        cancel: Option<&AtomicBool>,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<Output>;
}

#[derive(Default)]
pub struct LiveRunner {
    pub executable: Option<PathBuf>,
}

impl Runner for LiveRunner {
    fn run(
        &self,
        arguments: &[String],
        input: &str,
        files: &[(&str, &str)],
        cancel: Option<&AtomicBool>,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<Output> {
        let Some(executable) = self.executable.clone().or_else(|| locate(false)) else {
            return Err(PlanError::ClaudeNotInstalled.into());
        };
        let directory = tempfile::Builder::new()
            .prefix("LokalBot-claude-")
            .tempdir()
            .map_err(|_| {
                PlanError::ClaudeFailed("LokalBot couldn't prepare the Claude Code request.".into())
            })?;
        for (name, contents) in files {
            write_private(&directory.path().join(name), contents).map_err(|_| {
                PlanError::ClaudeFailed("LokalBot couldn't prepare the Claude Code request.".into())
            })?;
        }
        let mut command = Launch::for_executable(&executable).command(arguments);
        command
            .current_dir(directory.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let output = run_child(command, input, cancel, REQUEST_TIMEOUT, on_line);
        drop(directory);
        output
    }
}

fn write_private(path: &Path, contents: &str) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)?.write_all(contents.as_bytes())
}

fn run_child(
    #[cfg_attr(not(unix), allow(unused_mut))] mut command: Command,
    input: &str,
    cancel: Option<&AtomicBool>,
    timeout: Duration,
    on_line: &mut dyn FnMut(&str),
) -> Result<Output> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    let mut child = crate::process::spawn_tied(command).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            anyhow::Error::from(PlanError::ClaudeNotInstalled)
        } else {
            PlanError::ClaudeFailed(format!("Claude Code couldn't start: {err}")).into()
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
    let deadline = Instant::now() + timeout;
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
            let seconds = timeout.as_secs();
            let limit = if seconds < 60 {
                format!("{seconds} seconds")
            } else {
                format!("{} minutes", seconds / 60)
            };
            Err(
                PlanError::ClaudeFailed(format!("Claude Code didn't finish within {limit}."))
                    .into(),
            )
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

#[derive(Clone)]
pub(crate) struct Engine {
    pub model: String,
    pub level: ReasoningLevel,
    pub runner: Arc<dyn Runner>,
}

impl Engine {
    pub fn respond(
        &self,
        request: &ChatRequest,
        cancel: Option<&AtomicBool>,
        on_delta: Option<&mut dyn FnMut(&str)>,
    ) -> Result<Completion> {
        let streaming = on_delta.is_some();
        let arguments = arguments(&self.model, self.level, request, streaming);
        let system = if request.system.trim().is_empty() {
            FALLBACK_SYSTEM_PROMPT
        } else {
            request.system.as_str()
        };
        let mut on_delta = on_delta;
        let mut streamed = String::new();
        let output = self.runner.run(
            &arguments,
            &input(request),
            &[(SYSTEM_PROMPT_FILE, system)],
            cancel,
            &mut |line| {
                if let Some(on_delta) = on_delta.as_mut()
                    && let (Some(delta), _) = parse_stream_line(line)
                {
                    streamed.push_str(&delta);
                    on_delta(&delta);
                }
            },
        )?;
        if output.cancelled {
            return Ok(Completion {
                text: model_json::strip_reasoning(&streamed),
                truncated: false,
                cancelled: true,
                usage: None,
                attempts: 1,
            });
        }
        let structured = request.json_schema.is_some();
        let streaming_output = streaming || structured;
        if let Some(resolved) = resolved_model_from_output(&output, streaming_output) {
            record_resolved_model(&self.model, &resolved);
        }
        reply(&output, streaming_output, structured)
    }
}

pub(crate) fn resolved_model_from_output(output: &Output, streaming: bool) -> Option<String> {
    let mut result: Option<Value> = None;
    if streaming {
        for line in output.stdout.lines() {
            let Ok(json) = serde_json::from_str::<Value>(line.trim()) else {
                continue;
            };
            if json.get("type").and_then(Value::as_str) == Some("system")
                && json.get("subtype").and_then(Value::as_str) == Some("init")
                && let Some(model) = json
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                return Some(model.to_string());
            }
            if json.get("type").and_then(Value::as_str) == Some("result") {
                result = Some(json);
            }
        }
    } else {
        result = serde_json::from_str::<Value>(output.stdout.trim()).ok();
    }
    let model_usage = result.as_ref()?.get("modelUsage")?.as_object()?;
    if model_usage.len() == 1 {
        model_usage
            .keys()
            .next()
            .map(|k| k.trim().to_string())
            .filter(|s| !s.is_empty())
    } else {
        None
    }
}

pub(crate) fn reply(
    output: &Output,
    streaming: bool,
    wants_structured: bool,
) -> Result<Completion> {
    let result = if streaming {
        output
            .stdout
            .lines()
            .rev()
            .find_map(|line| parse_stream_line(line).1)
    } else {
        serde_json::from_str::<Value>(output.stdout.trim()).ok()
    };
    let Some(result) = result else {
        let stderr = output.stderr_tail.trim().to_lowercase();
        log::warn!(
            "claude plan run failed status={:?} stderrBytes={}",
            output.status,
            stderr.len()
        );
        if stderr.contains("not logged in") || stderr.contains("/login") {
            return Err(PlanError::ClaudeSignInRequired.into());
        }
        return Err(PlanError::ClaudeFailed(format!(
            "Claude Code exited without a result (status {}). Update Claude Code and try again.",
            output
                .status
                .map(|s| s.to_string())
                .unwrap_or_else(|| "unknown".into())
        ))
        .into());
    };
    parse_result(&result, wants_structured)
}

#[cfg(test)]
mod tests;
