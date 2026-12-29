use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalScope {
    Once,
    Session,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ApprovalMode {
    #[default]
    AskBeforeChanges,
    ApproveReads,
    ApproveReadsAndEdits,
    FullAccess,
}

impl ApprovalMode {
    pub const ALL: [ApprovalMode; 4] = [
        ApprovalMode::AskBeforeChanges,
        ApprovalMode::ApproveReads,
        ApprovalMode::ApproveReadsAndEdits,
        ApprovalMode::FullAccess,
    ];

    pub fn raw_value(self) -> u8 {
        self as u8
    }

    pub fn from_raw(value: u8) -> Option<Self> {
        Self::ALL.get(value as usize).copied()
    }

    pub fn confirmation_title(self) -> &'static str {
        match self {
            ApprovalMode::AskBeforeChanges => "Use Ask before changes?",
            ApprovalMode::ApproveReads => "Auto-approve every read?",
            ApprovalMode::ApproveReadsAndEdits => "Auto-approve every read and edit?",
            ApprovalMode::FullAccess => "Give this agent full access?",
        }
    }

    pub fn confirmation_message(self) -> &'static str {
        match self {
            ApprovalMode::AskBeforeChanges => {
                "Outside reads, file changes, and shell commands will ask first."
            }
            ApprovalMode::ApproveReads => {
                "The agent can read files outside the working folder without showing each request. Reads targeting LokalBot’s private data, file changes, and shell commands still ask. This choice is remembered for future sessions."
            }
            ApprovalMode::ApproveReadsAndEdits => {
                "The agent can read files and edit files inside the working folder without showing each request. File changes outside the working folder, reads or edits targeting LokalBot’s private data and runtime, and shell commands still ask. This choice is remembered for future sessions."
            }
            ApprovalMode::FullAccess => {
                "The agent can read and change ordinary files, run shell commands, and use any other agent tool without asking. File-tool reads and edits targeting LokalBot’s private data and runtime still ask, while shell commands can access any file this account can reach. Resets to Ask before changes on the next launch."
            }
        }
    }

    pub fn confirmation_action(self) -> &'static str {
        match self {
            ApprovalMode::AskBeforeChanges => "Keep asking",
            ApprovalMode::ApproveReads => "Auto-approve reads",
            ApprovalMode::ApproveReadsAndEdits => "Auto-approve reads & edits",
            ApprovalMode::FullAccess => "Give full access",
        }
    }
}

#[derive(Serialize, Deserialize)]
struct StoredMode {
    mode: u8,
}

pub fn load_mode(file: &Path) -> ApprovalMode {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<StoredMode>(&bytes).ok())
        .and_then(|stored| ApprovalMode::from_raw(stored.mode))
        .unwrap_or_default()
}

pub fn save_mode(file: &Path, mode: ApprovalMode) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let bytes = serde_json::to_vec(&StoredMode {
        mode: mode.raw_value(),
    })
    .map_err(std::io::Error::other)?;
    lokalbot_core::library::write_atomic(file, &bytes)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Ask,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApprovalPolicy {
    pub mode: ApprovalMode,
    pub protected_write_roots: Vec<PathBuf>,
    session_allowed_tools: BTreeSet<String>,
    #[cfg(any(test, debug_assertions))]
    automation_approves_workspace_file_changes: bool,
    pub model_runs_on_this_computer: bool,
}

impl ApprovalPolicy {
    pub fn new(mode: ApprovalMode, protected_write_roots: Vec<PathBuf>) -> Self {
        Self {
            mode,
            protected_write_roots,
            ..Self::default()
        }
    }

    pub fn verdict(
        &self,
        tool: &str,
        path: Option<&str>,
        command: Option<&str>,
        request_workspace: Option<&str>,
        selected_workspace: &Path,
    ) -> Verdict {
        let tool = tool.to_lowercase();
        if tool == "read" || is_file_change(&tool) {
            if is_protected(path, &self.protected_write_roots) {
                return Verdict::Ask;
            }
            if path.and_then(|p| canonical_path(Path::new(p))).is_none() {
                return Verdict::Ask;
            }
        }
        if request_matches_selected_workspace(request_workspace, selected_workspace) {
            if crate::transcript::is_shell_tool(&tool)
                && self.model_runs_on_this_computer
                && is_library_lookup(command)
            {
                return Verdict::Allow;
            }
            match self.mode {
                ApprovalMode::AskBeforeChanges => {}
                ApprovalMode::ApproveReads => {
                    if tool == "read"
                        && !is_sensitive_workspace_path(path, Some(selected_workspace))
                    {
                        return Verdict::Allow;
                    }
                }
                ApprovalMode::ApproveReadsAndEdits => {
                    if tool == "read"
                        && !is_sensitive_workspace_path(path, Some(selected_workspace))
                    {
                        return Verdict::Allow;
                    }
                    if is_file_change(&tool)
                        && is_inside_workspace(path, selected_workspace)
                        && !is_sensitive_workspace_path(path, Some(selected_workspace))
                    {
                        return Verdict::Allow;
                    }
                }
                ApprovalMode::FullAccess => return Verdict::Allow,
            }
        }
        if !Self::can_persist_approval(
            &tool,
            path,
            request_workspace,
            selected_workspace,
            &self.protected_write_roots,
        ) {
            return Verdict::Ask;
        }
        #[cfg(any(test, debug_assertions))]
        if self.automation_approves_workspace_file_changes {
            return Verdict::Allow;
        }
        if self.session_allowed_tools.contains(&tool) {
            return Verdict::Allow;
        }
        Verdict::Ask
    }

    pub fn allow_for_session(
        &mut self,
        tool: &str,
        path: Option<&str>,
        request_workspace: Option<&str>,
        selected_workspace: &Path,
    ) {
        if Self::can_persist_approval(
            tool,
            path,
            request_workspace,
            selected_workspace,
            &self.protected_write_roots,
        ) {
            self.session_allowed_tools.insert(tool.to_lowercase());
        }
    }

    #[cfg(any(test, debug_assertions))]
    pub fn approve_workspace_file_changes_for_automation(&mut self) {
        self.automation_approves_workspace_file_changes = true;
    }

    pub fn reset_session(&mut self) {
        self.session_allowed_tools.clear();
        #[cfg(any(test, debug_assertions))]
        {
            self.automation_approves_workspace_file_changes = false;
        }
    }

    pub fn can_persist_approval(
        tool: &str,
        path: Option<&str>,
        request_workspace: Option<&str>,
        selected_workspace: &Path,
        protected_write_roots: &[PathBuf],
    ) -> bool {
        if !is_file_change(&tool.to_lowercase())
            || is_protected(path, protected_write_roots)
            || is_sensitive_workspace_path(path, Some(selected_workspace))
        {
            return false;
        }
        let (Some(path), Some(request_workspace)) = (path, request_workspace) else {
            return false;
        };
        let (Some(requested_root), Some(selected_root), Some(file)) = (
            canonical_path(Path::new(request_workspace)),
            canonical_path(selected_workspace),
            canonical_path(Path::new(path)),
        ) else {
            return false;
        };
        same_path(&requested_root, &selected_root) && is_within(&file, &selected_root)
    }
}

pub fn is_sensitive_workspace_path(path: Option<&str>, workspace: Option<&Path>) -> bool {
    let Some(raw) = path.filter(|p| !p.is_empty()) else {
        return false;
    };
    let raw_path = Path::new(raw);
    let requested = match workspace {
        Some(base) if !raw_path.is_absolute() => base.join(raw_path),
        _ => raw_path.to_path_buf(),
    };
    let canonical = canonical_path(&requested);
    [Some(requested.as_path()), canonical.as_deref()]
        .into_iter()
        .flatten()
        .any(path_looks_sensitive)
}

fn normalize_sensitive_component(part: &std::ffi::OsStr) -> String {
    let lower = part.to_string_lossy().to_lowercase();
    let without_stream = lower.split(':').next().unwrap_or(&lower);
    without_stream.trim_end_matches(['.', ' ']).to_string()
}

fn path_looks_sensitive(path: &Path) -> bool {
    let sensitive_dirs = [".ssh", ".aws", ".gnupg"];
    let sensitive_dir_suffixes = [".keychain", ".keychain-db", ".keystore"];
    let sensitive_names = [
        ".env",
        ".keychain-db",
        ".credentials.json",
        ".git-credentials",
        ".netrc",
        ".npmrc",
        ".pypirc",
        "id_rsa",
        "id_ed25519",
        "id_ecdsa",
        "id_dsa",
        "credentials",
        "credentials.json",
        "secrets.json",
        "secrets.yaml",
        "secrets.yml",
        "token.json",
        "auth.json",
        "kubeconfig",
    ];
    let sensitive_prefixes = [
        ".env.",
        "credentials.",
        ".credentials.",
        "secrets.",
        ".secrets.",
        "id_rsa_",
        "id_ed25519_",
        "id_ecdsa_",
        "id_dsa_",
    ];
    let sensitive_suffixes = [
        ".pem",
        ".key",
        ".p12",
        ".pfx",
        ".keychain",
        ".keychain-db",
        ".kdbx",
        ".jks",
        ".keystore",
    ];
    let mut parts = Vec::new();
    for component in path.components() {
        let Component::Normal(raw) = component else {
            continue;
        };
        let normalized = normalize_sensitive_component(raw);
        if normalized.is_empty() {
            continue;
        }
        if sensitive_dirs.contains(&normalized.as_str())
            || normalized.starts_with("credentials.")
            || normalized.starts_with(".credentials.")
            || normalized.starts_with("secrets.")
            || normalized.starts_with(".secrets.")
            || sensitive_dir_suffixes
                .iter()
                .any(|suffix| normalized.ends_with(suffix))
        {
            return true;
        }
        parts.push(normalized);
    }
    for pair in parts.windows(2) {
        if (pair[0] == ".kube" && pair[1] == "config")
            || (pair[0] == ".docker" && pair[1] == "config.json")
        {
            return true;
        }
    }
    let Some(base) = parts.last() else {
        return false;
    };
    sensitive_names.contains(&base.as_str())
        || sensitive_prefixes
            .iter()
            .any(|prefix| base.starts_with(prefix))
        || sensitive_suffixes
            .iter()
            .any(|suffix| base.ends_with(suffix))
}

const LOOKUP_OPTIONS: [(&str, &[&str]); 4] = [
    ("brief", &[]),
    (
        "list",
        &[
            "--since",
            "--until",
            "--query",
            "--limit",
            "--include",
            "--table",
        ],
    ),
    ("get", &["--include", "--format"]),
    ("search", &["--limit", "--table"]),
];

pub fn is_library_lookup(command: Option<&str>) -> bool {
    let Some(words) = plain_command_words(command) else {
        return false;
    };
    if words.len() < 2 || words[0] != "lokalbot-cli" {
        return false;
    }
    let Some((_, options)) = LOOKUP_OPTIONS.iter().find(|(name, _)| *name == words[1]) else {
        return false;
    };
    words[2..].iter().all(|word| {
        !word.starts_with('-') || {
            let name = word.split('=').next().unwrap_or_default();
            options.contains(&name)
        }
    })
}

pub fn plain_command_words(command: Option<&str>) -> Option<Vec<String>> {
    let command = strip_allowed_suffix(command?);
    let allowed = |c: char| c.is_alphanumeric() || " -_.,:=\"'".contains(c);
    if !command.chars().all(allowed) {
        return None;
    }
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote: Option<char> = None;
    for c in command.chars() {
        if let Some(open) = quote {
            if c == open {
                quote = None;
            } else {
                word.get_or_insert_with(String::new).push(c);
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
            word.get_or_insert_with(String::new);
        } else if c == ' ' {
            words.extend(word.take());
        } else {
            word.get_or_insert_with(String::new).push(c);
        }
    }
    if quote.is_some() {
        return None;
    }
    words.extend(word);
    Some(words)
}

fn strip_allowed_suffix(command: &str) -> &str {
    let mut rest = command.trim_end();
    if let Some(before) = strip_line_limit(rest) {
        rest = before;
    }
    if let Some(before) = rest.strip_suffix("2>&1")
        && before.ends_with(char::is_whitespace)
    {
        rest = before.trim_end();
    }
    rest
}

fn strip_line_limit(text: &str) -> Option<&str> {
    let digits = text.trim_end_matches(|c: char| c.is_ascii_digit());
    if digits.len() == text.len() {
        return None;
    }
    let before_count = if let Some(dash) = digits.strip_suffix('-') {
        dash.ends_with(char::is_whitespace).then_some(dash)?
    } else {
        let spaced = digits.trim_end();
        if spaced.len() == digits.len() {
            return None;
        }
        let flag = spaced.strip_suffix("-n")?;
        flag.ends_with(char::is_whitespace).then_some(flag)?
    };
    let program = before_count.trim_end();
    let pipe = program
        .strip_suffix("head")
        .or_else(|| program.strip_suffix("tail"))?
        .trim_end()
        .strip_suffix('|')?;
    Some(pipe.trim_end())
}

fn request_matches_selected_workspace(request_workspace: Option<&str>, selected: &Path) -> bool {
    let Some(request_workspace) = request_workspace else {
        return false;
    };
    match (
        canonical_path(Path::new(request_workspace)),
        canonical_path(selected),
    ) {
        (Some(requested), Some(selected)) => same_path(&requested, &selected),
        _ => false,
    }
}

fn is_file_change(tool: &str) -> bool {
    tool == "write" || tool == "edit"
}

fn is_inside_workspace(path: Option<&str>, selected_workspace: &Path) -> bool {
    let Some(path) = path else {
        return false;
    };
    let (Some(selected_root), Some(file)) = (
        canonical_path(selected_workspace),
        canonical_path(Path::new(path)),
    ) else {
        return false;
    };
    is_within(&file, &selected_root)
}

fn is_protected(path: Option<&str>, roots: &[PathBuf]) -> bool {
    if roots.is_empty() {
        return false;
    }
    let Some(file) = path.and_then(|p| canonical_path(Path::new(p))) else {
        return true;
    };
    roots.iter().any(|root| match canonical_path(root) {
        Some(root) => is_within(&file, &root),
        None => true,
    })
}

pub fn canonical_path(path: &Path) -> Option<PathBuf> {
    if path.as_os_str().is_empty() {
        return None;
    }
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    let mut current = PathBuf::new();
    let mut missing = false;
    for component in absolute.components() {
        match component {
            Component::Prefix(prefix) => current.push(prefix.as_os_str()),
            Component::RootDir => current.push(Component::RootDir),
            Component::CurDir => {}
            Component::ParentDir => {
                if missing {
                    return None;
                }
                current.push(Component::ParentDir);
                current = dunce::canonicalize(&current).ok()?;
            }
            Component::Normal(part) => {
                let candidate = current.join(part);
                if missing {
                    current = candidate;
                    continue;
                }
                match std::fs::symlink_metadata(&candidate) {
                    Ok(_) => current = dunce::canonicalize(&candidate).ok()?,
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        missing = true;
                        current = candidate;
                    }
                    Err(_) => return None,
                }
            }
        }
    }
    if current.as_os_str().is_empty() {
        return None;
    }
    Some(current)
}

pub(crate) fn lexically_normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(component);
                }
            }
            other => out.push(other),
        }
    }
    out
}

pub fn is_within(path: &Path, root: &Path) -> bool {
    let path: Vec<String> = comparable_components(path);
    let root: Vec<String> = comparable_components(root);
    path.len() >= root.len() && path[..root.len()] == root[..]
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    comparable_components(a) == comparable_components(b)
}

fn comparable_components(path: &Path) -> Vec<String> {
    path.components()
        .filter(|c| !matches!(c, Component::CurDir))
        .map(|c| {
            let text = c.as_os_str().to_string_lossy().into_owned();
            if cfg!(windows) {
                text.to_lowercase()
            } else {
                text
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspacePolicy {
    pub private_roots: Vec<PathBuf>,
}

pub const PRIVATE_WORKSPACE_NOTICE: &str = "This task uses an older working folder inside LokalBot’s private data. Its saved history is still available, but it cannot run here. Choose a folder outside LokalBot’s private data to start a new task; attach specific sources or use the scoped library tools.";

impl WorkspacePolicy {
    pub fn contains_private_workspace(&self, workspace: &Path) -> bool {
        let Some(workspace) = canonical_path(workspace) else {
            return true;
        };
        self.private_roots
            .iter()
            .any(|root| canonical_path(root).is_none_or(|root| is_within(&workspace, &root)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _dir: tempfile::TempDir,
        workspace: PathBuf,
        outside: PathBuf,
        protected: PathBuf,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap();
        let workspace = root.join("workspace");
        let outside = root.join("outside");
        let protected = root.join("library");
        for folder in [&workspace, &outside, &protected] {
            std::fs::create_dir_all(folder).unwrap();
        }
        Fixture {
            _dir: dir,
            workspace,
            outside,
            protected,
        }
    }

    fn s(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn gated_tool_asks_by_default() {
        let f = fixture();
        let policy = ApprovalPolicy::default();
        let file = s(&f.workspace.join("a.txt"));
        let ws = s(&f.workspace);
        assert_eq!(
            policy.verdict("write", Some(&file), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
        assert_eq!(
            policy.verdict("bash", None, None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
    }

    #[test]
    fn modes_widen_in_order() {
        let f = fixture();
        let ws = s(&f.workspace);
        let outside_file = s(&f.outside.join("o.txt"));
        let mut policy = ApprovalPolicy::new(ApprovalMode::ApproveReads, vec![f.protected.clone()]);
        assert_eq!(
            policy.verdict("read", Some(&outside_file), None, Some(&ws), &f.workspace),
            Verdict::Allow
        );
        assert_eq!(
            policy.verdict("write", Some(&outside_file), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
        let other = s(&f.outside);
        assert_eq!(
            policy.verdict(
                "read",
                Some(&outside_file),
                None,
                Some(&other),
                &f.workspace
            ),
            Verdict::Ask
        );

        policy.mode = ApprovalMode::ApproveReadsAndEdits;
        let inside_file = s(&f.workspace.join("a.txt"));
        assert_eq!(
            policy.verdict("edit", Some(&inside_file), None, Some(&ws), &f.workspace),
            Verdict::Allow
        );
        assert_eq!(
            policy.verdict("edit", Some(&outside_file), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
        let protected_file = s(&f.protected.join("secret.db"));
        assert_eq!(
            policy.verdict("read", Some(&protected_file), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
        assert_eq!(
            policy.verdict("bash", None, None, Some(&ws), &f.workspace),
            Verdict::Ask
        );

        policy.mode = ApprovalMode::FullAccess;
        assert_eq!(
            policy.verdict("bash", None, None, Some(&ws), &f.workspace),
            Verdict::Allow
        );
        assert_eq!(
            policy.verdict("mcp__x__y", None, None, Some(&ws), &f.workspace),
            Verdict::Allow
        );
    }

    #[test]
    fn protected_writes_never_inherit_broad_or_session_grants() {
        let f = fixture();
        let ws = s(&f.workspace);
        let private_file = s(&f.protected.join("meetings/x/summary.md"));
        let mut policy = ApprovalPolicy::new(ApprovalMode::FullAccess, vec![f.protected.clone()]);
        assert_eq!(
            policy.verdict("write", Some(&private_file), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
        policy.allow_for_session("write", Some(&private_file), Some(&ws), &f.workspace);
        policy.mode = ApprovalMode::AskBeforeChanges;
        assert_eq!(
            policy.verdict("write", Some(&private_file), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
        policy.mode = ApprovalMode::FullAccess;
        assert_eq!(
            policy.verdict("edit", None, None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
    }

    #[test]
    fn session_allowance_is_per_tool_and_reset_keeps_mode() {
        let f = fixture();
        let ws = s(&f.workspace);
        let file = s(&f.workspace.join("a.txt"));
        let mut policy = ApprovalPolicy::new(ApprovalMode::ApproveReads, Vec::new());
        policy.allow_for_session("write", Some(&file), Some(&ws), &f.workspace);
        assert_eq!(
            policy.verdict("write", Some(&file), None, Some(&ws), &f.workspace),
            Verdict::Allow
        );
        assert_eq!(
            policy.verdict("edit", Some(&file), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
        let outside = s(&f.outside.join("o.txt"));
        assert_eq!(
            policy.verdict("write", Some(&outside), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
        policy.reset_session();
        assert_eq!(
            policy.verdict("write", Some(&file), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
        assert_eq!(policy.mode, ApprovalMode::ApproveReads);
    }

    #[test]
    fn automation_allows_only_workspace_file_changes() {
        let f = fixture();
        let ws = s(&f.workspace);
        let mut policy = ApprovalPolicy::default();
        policy.approve_workspace_file_changes_for_automation();
        let inside = s(&f.workspace.join("new/dir/file.txt"));
        assert_eq!(
            policy.verdict("write", Some(&inside), None, Some(&ws), &f.workspace),
            Verdict::Allow
        );
        let outside = s(&f.outside.join("o.txt"));
        assert_eq!(
            policy.verdict("write", Some(&outside), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
        assert_eq!(
            policy.verdict("bash", None, None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
        assert_eq!(
            policy.verdict("write", None, None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlink_escaped_write_never_inherits_approval() {
        let f = fixture();
        std::os::unix::fs::symlink(&f.outside, f.workspace.join("escape")).unwrap();
        let ws = s(&f.workspace);
        let escaped = s(&f.workspace.join("escape/new.txt"));
        let mut policy = ApprovalPolicy::default();
        policy.approve_workspace_file_changes_for_automation();
        assert_eq!(
            policy.verdict("write", Some(&escaped), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
        std::os::unix::fs::symlink(f.outside.join("missing"), f.workspace.join("dangling"))
            .unwrap();
        let dangling = s(&f.workspace.join("dangling/new.txt"));
        assert_eq!(
            policy.verdict("write", Some(&dangling), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
    }

    #[test]
    fn private_library_workspace_is_rejected_including_descendants() {
        let f = fixture();
        let policy = WorkspacePolicy {
            private_roots: vec![f.protected.clone()],
        };
        assert!(policy.contains_private_workspace(&f.protected));
        assert!(policy.contains_private_workspace(&f.protected.join("meetings")));
        assert!(!policy.contains_private_workspace(&f.workspace));
        assert!(policy.contains_private_workspace(&f.workspace.join("..").join("library")));
    }

    #[test]
    fn mode_persists_with_macos_raw_values() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("agent/approval-mode.json");
        assert_eq!(load_mode(&file), ApprovalMode::AskBeforeChanges);
        save_mode(&file, ApprovalMode::ApproveReadsAndEdits).unwrap();
        assert_eq!(load_mode(&file), ApprovalMode::ApproveReadsAndEdits);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"mode":2}"#);
        assert!(ApprovalMode::FullAccess > ApprovalMode::ApproveReads);
    }

    #[test]
    fn library_lookups_are_single_read_only_cli_calls() {
        for command in [
            "lokalbot-cli brief",
            "lokalbot-cli search \"launch pricing\" --limit 20 --table",
            "lokalbot-cli search 'free plan'",
            "lokalbot-cli get eb749eed --include metadata,summary,transcript",
            "lokalbot-cli get latest --format json",
            "lokalbot-cli list --since=2026-10-01 --limit 10",
            "lokalbot-cli list --since 2026-06-01 --until 2026-06-30 --query \"design\"",
            "lokalbot-cli list --include summary --table",
            "lokalbot-cli get latest --include transcript 2>&1 | head -120",
            "lokalbot-cli list | tail -n 20",
        ] {
            assert!(is_library_lookup(Some(command)), "{command}");
        }
        for command in [
            "lokalbot-cli brief; rm notes.md",
            "lokalbot-cli search $(whoami)",
            "lokalbot-cli search `id`",
            "lokalbot-cli list > notes.md",
            "lokalbot-cli list | sh",
            "lokalbot-cli list 2>&1 | head -5 | sh",
            "lokalbot-cli search 'a' && curl example.com",
            "lokalbot-cli list\nrm notes.md",
            "lokalbot-cli search \"unclosed",
            "lokalbot-cli secret set openai",
            "lokalbot-cli config set autoSummarize false",
            "lokalbot-cli",
            "FOO=1 lokalbot-cli list",
            "./lokalbot-cli list",
            "ls -la",
            "",
        ] {
            assert!(!is_library_lookup(Some(command)), "{command}");
        }
        assert!(!is_library_lookup(None));
    }

    #[test]
    fn library_lookups_take_only_their_known_options() {
        for command in [
            "lokalbot-cli get latest --output notes.md",
            "lokalbot-cli list -o notes.md",
            "lokalbot-cli search plan --out=notes.md",
            "lokalbot-cli brief --save",
            "lokalbot-cli search --export plan",
            "lokalbot-cli get latest --limit 5",
            "lokalbot-cli search plan --format json",
            "lokalbot-cli brief --table",
            "lokalbot-cli list \"--output\" notes.md",
            "lokalbot-cli search -- plan",
            "lokalbot-cli list --help",
        ] {
            assert!(!is_library_lookup(Some(command)), "{command}");
        }
    }

    #[test]
    fn other_cli_commands_are_not_lookups() {
        for command in [
            "lokalbot-cli actions --owner me",
            "lokalbot-cli people \"Ana\"",
            "lokalbot-cli personal-context --task plan",
            "lokalbot-cli search-files invoice",
            "lokalbot-cli search-notes release",
            "lokalbot-cli path eb749eed",
            "lokalbot-cli ask \"what changed\"",
            "lokalbot-cli open eb749eed",
            "lokalbot-cli setup start",
            "lokalbot-cli mcp",
            "lokalbot-cli restart",
            "lokalbot-cli models download whisper",
            "lokalbot-cli install-skill",
            "lokalbot-cli reprocess eb749eed --wait 600",
        ] {
            assert!(!is_library_lookup(Some(command)), "{command}");
        }
    }

    #[test]
    fn the_allowed_tail_is_stripped_exactly() {
        let words = |c: &str| plain_command_words(Some(c));
        assert_eq!(
            words("lokalbot-cli search 'design review'  2>&1|tail  -n 5 "),
            Some(vec![
                "lokalbot-cli".to_string(),
                "search".into(),
                "design review".into()
            ])
        );
        for command in [
            "lokalbot-cli list | head -n5",
            "lokalbot-cli list | head - 5",
            "lokalbot-cli list | head",
            "lokalbot-cli list2>&1",
            "lokalbot-cli list | head -5 2>&1",
            "lokalbot-cli list | | head -5",
            "lokalbot-cli list\t| head -5\t2>&1",
        ] {
            assert_eq!(words(command), None, "{command}");
        }
        assert_eq!(words("lokalbot-cli list\t2>&1").map(|w| w.len()), Some(2));
    }

    fn command(policy: &ApprovalPolicy, f: &Fixture, command: &str) -> Verdict {
        lookup_from(policy, f, command, &s(&f.workspace))
    }

    fn lookup_from(policy: &ApprovalPolicy, f: &Fixture, command: &str, from: &str) -> Verdict {
        policy.verdict("bash", None, Some(command), Some(from), &f.workspace)
    }

    fn local_model_policy(mode: ApprovalMode) -> ApprovalPolicy {
        let mut policy = ApprovalPolicy::new(mode, Vec::new());
        policy.model_runs_on_this_computer = true;
        policy
    }

    const LOOKUPS: [&str; 5] = [
        "lokalbot-cli brief",
        "lokalbot-cli list --limit 10",
        "lokalbot-cli get latest --include metadata,summary",
        "lokalbot-cli search \"design review\" --limit 20",
        "lokalbot-cli get eb749eed --include transcript 2>&1 | head -200",
    ];

    #[test]
    fn each_library_lookup_runs_without_asking_at_the_default_level_with_a_local_model() {
        let f = fixture();
        let policy = local_model_policy(ApprovalMode::default());
        assert_eq!(policy.mode, ApprovalMode::AskBeforeChanges);
        for lookup in LOOKUPS {
            assert_eq!(command(&policy, &f, lookup), Verdict::Allow, "{lookup}");
            for mode in ApprovalMode::ALL {
                assert_eq!(
                    command(&local_model_policy(mode), &f, lookup),
                    Verdict::Allow,
                    "{mode:?} {lookup}"
                );
            }
        }
    }

    #[test]
    fn the_same_lookups_ask_when_the_model_is_not_on_this_computer() {
        let f = fixture();
        assert!(
            !ApprovalPolicy::default().model_runs_on_this_computer,
            "not known means not on this computer"
        );
        for lookup in LOOKUPS {
            for mode in [
                ApprovalMode::AskBeforeChanges,
                ApprovalMode::ApproveReads,
                ApprovalMode::ApproveReadsAndEdits,
            ] {
                let policy = ApprovalPolicy::new(mode, Vec::new());
                assert_eq!(
                    command(&policy, &f, lookup),
                    Verdict::Ask,
                    "{mode:?} {lookup}"
                );
            }
            let full = ApprovalPolicy::new(ApprovalMode::FullAccess, Vec::new());
            assert_eq!(command(&full, &f, lookup), Verdict::Allow, "{lookup}");
        }
        let mut policy = local_model_policy(ApprovalMode::AskBeforeChanges);
        assert_eq!(command(&policy, &f, "lokalbot-cli brief"), Verdict::Allow);
        policy.model_runs_on_this_computer = false;
        assert_eq!(command(&policy, &f, "lokalbot-cli brief"), Verdict::Ask);
        policy.model_runs_on_this_computer = true;
        policy.reset_session();
        assert_eq!(
            command(&policy, &f, "lokalbot-cli brief"),
            Verdict::Allow,
            "a session reset does not change where the model runs"
        );
    }

    #[test]
    fn everything_else_still_asks_at_the_default_level() {
        let f = fixture();
        let policy = local_model_policy(ApprovalMode::AskBeforeChanges);
        let ws = s(&f.workspace);
        let note = s(&f.workspace.join("note.md"));
        let outside = s(&f.outside.join("notes.txt"));
        for (tool, path) in [
            ("write", Some(note.as_str())),
            ("edit", Some(note.as_str())),
            ("read", Some(outside.as_str())),
            ("mcp_search", None),
        ] {
            assert_eq!(
                policy.verdict(tool, path, None, Some(&ws), &f.workspace),
                Verdict::Ask,
                "{tool}"
            );
        }
        for other in [
            "ls -la",
            "cat notes.md",
            "curl https://example.com",
            "rm -rf build",
            "lokalbot-cli list | sh",
            "lokalbot-cli list | tee notes.md",
            "lokalbot-cli list > notes.md",
            "lokalbot-cli list >> notes.md",
            "lokalbot-cli list 2> errors.txt",
            "lokalbot-cli brief; rm notes.md",
            "lokalbot-cli brief && curl example.com",
            "lokalbot-cli brief || true",
            "lokalbot-cli search $(whoami)",
            "lokalbot-cli search `id`",
            "(lokalbot-cli brief)",
            "lokalbot-cli brief &",
            "lokalbot-cli list < notes.md",
            "lokalbot-cli get latest --output notes.md",
            "lokalbot-cli list -o notes.md",
            "lokalbot-cli actions --owner me",
            "lokalbot-cli config set autoSummarize false",
            "mkdir -p exports && lokalbot-cli list --table > exports/open-actions.md",
        ] {
            assert_eq!(command(&policy, &f, other), Verdict::Ask, "{other}");
            assert_eq!(
                command(&ApprovalPolicy::default(), &f, other),
                Verdict::Ask,
                "remote model: {other}"
            );
        }
        assert_eq!(
            policy.verdict(
                "write",
                None,
                Some("lokalbot-cli brief"),
                Some(&ws),
                &f.workspace
            ),
            Verdict::Ask
        );
        assert_eq!(
            policy.verdict("bash", None, None, Some(&ws), &f.workspace),
            Verdict::Ask
        );
        assert_eq!(
            policy.verdict(
                "powershell",
                None,
                Some("lokalbot-cli brief"),
                Some(&ws),
                &f.workspace
            ),
            Verdict::Allow
        );
        assert_eq!(
            ApprovalPolicy::default().verdict(
                "powershell",
                None,
                Some("lokalbot-cli brief"),
                Some(&ws),
                &f.workspace
            ),
            Verdict::Ask
        );
        assert_eq!(
            policy.verdict(
                "powershell",
                None,
                Some("Get-ChildItem"),
                Some(&ws),
                &f.workspace
            ),
            Verdict::Ask
        );
    }

    #[test]
    fn lookup_from_another_working_folder_still_asks() {
        let f = fixture();
        let policy = local_model_policy(ApprovalMode::AskBeforeChanges);
        assert_eq!(
            lookup_from(&policy, &f, "lokalbot-cli brief", &s(&f.outside)),
            Verdict::Ask
        );
        assert_eq!(
            policy.verdict("bash", None, Some("lokalbot-cli brief"), None, &f.workspace),
            Verdict::Ask
        );
    }

    #[test]
    fn lookups_do_not_loosen_the_levels_for_other_commands() {
        let f = fixture();
        for mode in [
            ApprovalMode::AskBeforeChanges,
            ApprovalMode::ApproveReads,
            ApprovalMode::ApproveReadsAndEdits,
        ] {
            let mut policy = local_model_policy(mode);
            assert_eq!(
                command(&policy, &f, "lokalbot-cli list > notes.md"),
                Verdict::Ask,
                "{mode:?}"
            );
            policy.reset_session();
            assert_eq!(
                command(&policy, &f, "lokalbot-cli brief"),
                Verdict::Allow,
                "{mode:?}"
            );
        }
        assert_eq!(
            command(
                &local_model_policy(ApprovalMode::FullAccess),
                &f,
                "lokalbot-cli list > notes.md"
            ),
            Verdict::Allow
        );
    }

    #[test]
    fn sensitive_workspace_reads_still_ask_in_read_modes() {
        let f = fixture();
        let ws = s(&f.workspace);
        let key = s(&f.workspace.join("server.pem"));
        let creds = s(&f.workspace.join("credentials.json"));
        let env_file = s(&f.workspace.join(".env"));
        for mode in [
            ApprovalMode::ApproveReads,
            ApprovalMode::ApproveReadsAndEdits,
        ] {
            let policy = ApprovalPolicy::new(mode, vec![f.protected.clone()]);
            assert_eq!(
                policy.verdict("read", Some(&key), None, Some(&ws), &f.workspace),
                Verdict::Ask,
                "{mode:?}"
            );
            assert_eq!(
                policy.verdict("read", Some(&creds), None, Some(&ws), &f.workspace),
                Verdict::Ask,
                "{mode:?}"
            );
            assert_eq!(
                policy.verdict("read", Some(&env_file), None, Some(&ws), &f.workspace),
                Verdict::Ask,
                "{mode:?}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn dangling_symlinks_fail_closed_across_modes_and_protected_roots() {
        let f = fixture();
        let ws = s(&f.workspace);
        let outside_link = f.workspace.join("dangling-outside");
        let protected_link = f.workspace.join("dangling-protected");
        std::os::unix::fs::symlink(f.outside.join("missing"), &outside_link).unwrap();
        std::os::unix::fs::symlink(f.protected.join("missing"), &protected_link).unwrap();

        let targets = [
            s(&outside_link),
            s(&outside_link.join("new.txt")),
            s(&protected_link),
            s(&protected_link.join("new.txt")),
        ];

        for target in targets {
            assert_eq!(canonical_path(Path::new(&target)), None, "{target}");
            for roots in [Vec::new(), vec![f.protected.clone()]] {
                for mode in [
                    ApprovalMode::ApproveReads,
                    ApprovalMode::ApproveReadsAndEdits,
                    ApprovalMode::FullAccess,
                ] {
                    let mut policy = ApprovalPolicy::new(mode, roots.clone());
                    policy.approve_workspace_file_changes_for_automation();
                    for tool in ["read", "write", "edit"] {
                        assert_eq!(
                            policy.verdict(tool, Some(&target), None, Some(&ws), &f.workspace),
                            Verdict::Ask,
                            "{mode:?} {tool} {target} roots={}",
                            roots.len()
                        );
                    }
                    assert!(
                        !ApprovalPolicy::can_persist_approval(
                            "write",
                            Some(&target),
                            Some(&ws),
                            &f.workspace,
                            &roots,
                        ),
                        "{target}"
                    );
                }
            }
        }
    }

    #[test]
    fn sensitive_workspace_writes_and_edits_still_ask() {
        let f = fixture();
        let ws = s(&f.workspace);
        let inside = s(&f.workspace.join("inside.txt"));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut sensitive_paths = vec![
            s(&f.workspace.join(".env")),
            s(&f.workspace.join(".env.local")),
            s(&f.workspace.join("server.pem")),
            s(&f.workspace.join("id_rsa")),
            s(&f.workspace.join("id_ed25519_work")),
            s(&f.workspace.join(".ssh/authorized_keys")),
            s(&f.workspace.join(".kube/config")),
            s(&f.workspace.join(".docker/config.json")),
            s(&f.workspace.join("secrets.yaml")),
            s(&f.workspace.join("credentials.json")),
            s(&f.workspace.join(".credentials.json")),
            s(&f.workspace.join(".git-credentials")),
            s(&f.workspace.join("login.keychain-db")),
        ];
        #[cfg(unix)]
        {
            let plain = f.workspace.join("plain.txt");
            std::fs::write(&plain, "ok").unwrap();
            let linked = f.workspace.join("token.json");
            std::os::unix::fs::symlink(&plain, &linked).unwrap();
            sensitive_paths.push(s(&linked));
        }

        let mut mode_policy = ApprovalPolicy::new(
            ApprovalMode::ApproveReadsAndEdits,
            vec![f.protected.clone()],
        );
        mode_policy.allow_for_session("write", Some(&inside), Some(&ws), &f.workspace);
        mode_policy.allow_for_session("edit", Some(&inside), Some(&ws), &f.workspace);
        mode_policy.approve_workspace_file_changes_for_automation();

        let mut session_only =
            ApprovalPolicy::new(ApprovalMode::AskBeforeChanges, vec![f.protected.clone()]);
        session_only.allow_for_session("write", Some(&inside), Some(&ws), &f.workspace);
        session_only.approve_workspace_file_changes_for_automation();

        for path in &sensitive_paths {
            for tool in ["write", "edit"] {
                assert_eq!(
                    mode_policy.verdict(tool, Some(path), None, Some(&ws), &f.workspace),
                    Verdict::Ask,
                    "ApproveReadsAndEdits {tool} {path}"
                );
                assert_eq!(
                    session_only.verdict(tool, Some(path), None, Some(&ws), &f.workspace),
                    Verdict::Ask,
                    "session/automation {tool} {path}"
                );
                assert!(
                    !ApprovalPolicy::can_persist_approval(
                        tool,
                        Some(path),
                        Some(&ws),
                        &f.workspace,
                        std::slice::from_ref(&f.protected),
                    ),
                    "{tool} {path}"
                );
            }
        }

        for ordinary in [&inside] {
            for tool in ["write", "edit"] {
                assert_eq!(
                    mode_policy.verdict(tool, Some(ordinary), None, Some(&ws), &f.workspace),
                    Verdict::Allow,
                    "{tool} {ordinary}"
                );
            }
        }
    }

    #[test]
    fn sensitive_path_matching_covers_segments_env_keys_and_windows_ntfs_suffixes() {
        for sensitive in [
            "/ws/.env",
            "/ws/.env.local",
            "/ws/.env.production",
            "/ws/login.keychain-db",
            "/ws/.keychain-db",
            "/ws/.credentials.json",
            "/ws/.git-credentials",
            "/ws/.kube/config",
            "/ws/.docker/config.json",
            "/ws/id_rsa_prod",
            "/ws/id_ed25519_work",
            "/ws/id_ecdsa_ci",
            "/ws/id_dsa_old",
            "/ws/secrets.d/token.txt",
            "/ws/.secrets.d/token.txt",
            "/ws/.secrets.json",
            "/ws/credentials.bak/notes.txt",
            "/ws/.credentials.bak/notes.txt",
            "/ws/.credentials.yaml",
            "/ws/app.keychain/data",
            "/ws/app.keychain-db/data",
            "/ws/vault.keystore/entry",
            "/ws/server.pem.",
            "/ws/server.pem. ",
            "/ws/id_rsa ",
            "/ws/id_rsa::$DATA",
            "/ws/server.pem::$DATA",
            "/ws/.env::$DATA",
            "/ws/.env.",
            "/ws/credentials.json:stream",
            "/ws/secrets.d./note.txt",
        ] {
            assert!(path_looks_sensitive(Path::new(sensitive)), "{sensitive}");
        }
        for benign in [
            "/ws/notes.txt",
            "/ws/environment.ts",
            "/ws/my_credentials_doc.md",
            "/ws/.kube/readme.md",
            "/ws/.docker/dockerfile",
            "/ws/src/key_handler.rs",
        ] {
            assert!(!path_looks_sensitive(Path::new(benign)), "{benign}");
        }
    }

    #[test]
    fn missing_path_on_file_tools_fails_closed_even_with_empty_protected_roots() {
        let f = fixture();
        let ws = s(&f.workspace);
        for mode in [
            ApprovalMode::ApproveReads,
            ApprovalMode::ApproveReadsAndEdits,
            ApprovalMode::FullAccess,
        ] {
            let mut policy = ApprovalPolicy::new(mode, Vec::new());
            policy.approve_workspace_file_changes_for_automation();
            for tool in ["read", "write", "edit"] {
                for missing in [None, Some("")] {
                    assert_eq!(
                        policy.verdict(tool, missing, None, Some(&ws), &f.workspace),
                        Verdict::Ask,
                        "{mode:?} {tool} {missing:?}"
                    );
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn sensitive_symlink_parent_traversal_still_asks() {
        let f = fixture();
        let ws = s(&f.workspace);
        let ssh_sub = f.workspace.join(".ssh/sub");
        std::fs::create_dir_all(&ssh_sub).unwrap();
        let link = f.workspace.join("link");
        std::os::unix::fs::symlink(&ssh_sub, &link).unwrap();

        let traversed = format!("{}/link/../authorized_keys", f.workspace.display());
        assert!(is_sensitive_workspace_path(
            Some(&traversed),
            Some(&f.workspace)
        ));
        assert!(is_sensitive_workspace_path(
            Some("link/../authorized_keys"),
            Some(&f.workspace)
        ));

        let approve_reads = ApprovalPolicy::new(ApprovalMode::ApproveReads, Vec::new());
        assert_eq!(
            approve_reads.verdict("read", Some(&traversed), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );

        let inside = s(&f.workspace.join("inside.txt"));
        let mut approve_reads_and_edits =
            ApprovalPolicy::new(ApprovalMode::ApproveReadsAndEdits, Vec::new());
        approve_reads_and_edits.allow_for_session("write", Some(&inside), Some(&ws), &f.workspace);
        approve_reads_and_edits.approve_workspace_file_changes_for_automation();
        for tool in ["read", "write", "edit"] {
            assert_eq!(
                approve_reads_and_edits.verdict(
                    tool,
                    Some(&traversed),
                    None,
                    Some(&ws),
                    &f.workspace
                ),
                Verdict::Ask,
                "{tool} {traversed}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn sensitive_name_linked_to_an_ordinary_file_outside_the_workspace_still_asks() {
        let f = fixture();
        let ws = s(&f.workspace);
        let plain = f.outside.join("plain.txt");
        std::fs::write(&plain, "ok").unwrap();
        let link = f.workspace.join("credentials.json");
        std::os::unix::fs::symlink(&plain, &link).unwrap();
        let plain = s(&plain);
        let link = s(&link);

        let approve_reads =
            ApprovalPolicy::new(ApprovalMode::ApproveReads, vec![f.protected.clone()]);
        assert_eq!(
            approve_reads.verdict("read", Some(&plain), None, Some(&ws), &f.workspace),
            Verdict::Allow
        );
        assert_eq!(
            approve_reads.verdict("read", Some(&link), None, Some(&ws), &f.workspace),
            Verdict::Ask
        );

        let mut approve_reads_and_edits = ApprovalPolicy::new(
            ApprovalMode::ApproveReadsAndEdits,
            vec![f.protected.clone()],
        );
        approve_reads_and_edits.approve_workspace_file_changes_for_automation();
        for tool in ["read", "write", "edit"] {
            assert_eq!(
                approve_reads_and_edits.verdict(tool, Some(&link), None, Some(&ws), &f.workspace),
                Verdict::Ask,
                "{tool}"
            );
            assert!(
                !ApprovalPolicy::can_persist_approval(
                    tool,
                    Some(&link),
                    Some(&ws),
                    &f.workspace,
                    std::slice::from_ref(&f.protected),
                ),
                "{tool}"
            );
        }
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_compare_without_case() {
        assert!(is_within(
            Path::new(r"C:\Users\X\Work\a.txt"),
            Path::new(r"c:\users\x\work")
        ));
        assert!(same_path(Path::new(r"C:\A"), Path::new(r"c:\a")));
    }
}
