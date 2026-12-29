use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::endpoint::{LlmEndpoint, ReasoningDialect};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchPlan {
    pub executable: PathBuf,
    pub arguments: Vec<String>,
    pub environment: BTreeMap<String, String>,
    pub working_directory: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum SessionChoice {
    #[default]
    Fresh,
    ContinueRecent,
    Saved(PathBuf),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceKind {
    AgentWorkspace,
    ChosenFolder,
}

impl WorkspaceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AgentWorkspace => "agent-workspace",
            Self::ChosenFolder => "chosen-folder",
        }
    }
}

pub struct PlanInputs<'a> {
    pub bun: &'a Path,
    pub pi_cli: &'a Path,
    pub extension_dir: &'a Path,
    pub skill_dir: Option<&'a Path>,
    pub system_prompt: Option<&'a Path>,
    pub session_dir: &'a Path,
    pub pi_config_dir: &'a Path,
    pub workspace: &'a Path,
    pub workspace_kind: Option<WorkspaceKind>,
    pub library_root: &'a Path,
    pub endpoint: &'a LlmEndpoint,
    pub reasoning_level_file: Option<&'a Path>,
    pub reasoning_default_off: bool,
    pub reasoning_effort_template: bool,
    pub helpers_dir: Option<&'a Path>,
    pub private_roots: &'a [PathBuf],
    pub agent_capability: Option<&'a str>,
    pub session: &'a SessionChoice,
    pub tools: Option<&'a [&'a str]>,
    pub base_environment: BTreeMap<String, String>,
}

pub const ENV_BASE_URL: &str = "LOKALBOT_LLM_BASE_URL";
pub const ENV_MODEL: &str = "LOKALBOT_LLM_MODEL";
pub const ENV_CONTEXT: &str = "LOKALBOT_LLM_CTX";
pub const ENV_DIALECT: &str = "LOKALBOT_LLM_REASONING_DIALECT";
pub const ENV_API: &str = "LOKALBOT_LLM_API";
pub const ENV_SERVED_BY: &str = "LOKALBOT_LLM_SERVED_BY";
pub const ENV_OPENROUTER_DATA_COLLECTION: &str = "LOKALBOT_LLM_OPENROUTER_DATA_COLLECTION";
pub const ENV_REQUEST_OVERRIDES: &str = "LOKALBOT_LLM_REQUEST_OVERRIDES";
pub const ENV_REASONING_FILE: &str = "LOKALBOT_LLM_REASONING_FILE";
pub const ENV_REASONING_DEFAULT_OFF: &str = "LOKALBOT_LLM_REASONING_DEFAULT_OFF";
pub const ENV_REASONING_EFFORT_TEMPLATE: &str = "LOKALBOT_LLM_REASONING_EFFORT_TEMPLATE";
pub const ENV_PRIVATE_ROOTS: &str = "LOKALBOT_AGENT_PRIVATE_ROOTS";
pub const ENV_API_KEY: &str = "LOKALBOT_LLM_API_KEY";
pub const ENV_WORKSPACE_KIND: &str = "LOKALBOT_AGENT_WORKSPACE_KIND";

const INHERITED_UNIX_KEYS: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TMPDIR",
    "LANG",
    "TERM",
    "COLORTERM",
    "TZ",
    "NO_COLOR",
    "FORCE_COLOR",
    "LOKALBOT_STORAGE_ROOT",
];

const INHERITED_WINDOWS_KEYS: &[&str] = &[
    "SYSTEMROOT",
    "COMSPEC",
    "USERPROFILE",
    "LOCALAPPDATA",
    "APPDATA",
    "TEMP",
    "TMP",
    "PATHEXT",
    "WINDIR",
    "PSMODULEPATH",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMDATA",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "HOMEDRIVE",
    "HOMEPATH",
];

const INHERITED_PREFIXES: &[&str] = &["LC_", "XDG_", "LOKALBOT_TEST_"];

pub fn sanitized_base_environment(base: BTreeMap<String, String>) -> BTreeMap<String, String> {
    sanitized_base_environment_for(base, cfg!(windows))
}

fn sanitized_base_environment_for(
    base: BTreeMap<String, String>,
    windows: bool,
) -> BTreeMap<String, String> {
    base.into_iter()
        .filter(|(key, _)| is_allowed_env_key(key, windows))
        .collect()
}

fn is_allowed_env_key(key: &str, windows: bool) -> bool {
    if windows {
        let upper = key.to_ascii_uppercase();
        INHERITED_UNIX_KEYS.contains(&upper.as_str())
            || INHERITED_WINDOWS_KEYS.contains(&upper.as_str())
            || INHERITED_PREFIXES
                .iter()
                .any(|prefix| upper.starts_with(prefix))
    } else {
        INHERITED_UNIX_KEYS.contains(&key)
            || INHERITED_PREFIXES
                .iter()
                .any(|prefix| key.starts_with(prefix))
    }
}

pub fn plan(inputs: PlanInputs<'_>) -> LaunchPlan {
    let mut arguments = vec![
        "--no-install".to_string(),
        path_string(inputs.pi_cli),
        "--mode".into(),
        "rpc".into(),
        "--provider".into(),
        "lokalbot".into(),
        "--model".into(),
        inputs.endpoint.model.clone(),
        "--no-extensions".into(),
        "-e".into(),
        path_string(inputs.extension_dir),
        "--no-skills".into(),
    ];
    match inputs.session {
        SessionChoice::Saved(file) => {
            arguments.push("--session".into());
            arguments.push(path_string(file));
        }
        SessionChoice::ContinueRecent => arguments.push("--continue".into()),
        SessionChoice::Fresh => {}
    }
    if let Some(skill) = inputs.skill_dir {
        arguments.push("--skill".into());
        arguments.push(path_string(skill));
    }
    if let Some(prompt) = inputs.system_prompt {
        arguments.push("--system-prompt".into());
        arguments.push(path_string(prompt));
    }
    arguments.extend([
        "--no-prompt-templates".into(),
        "--no-context-files".into(),
        "--no-approve".into(),
        "--session-dir".into(),
        path_string(inputs.session_dir),
        "--offline".into(),
    ]);
    if let Some(tools) = inputs.tools {
        arguments.push("--tools".into());
        arguments.push(tools.join(","));
    }

    let endpoint = inputs.endpoint;
    let mut env = sanitized_base_environment(inputs.base_environment);
    set(&mut env, ENV_BASE_URL, Some(endpoint.base_url.clone()));
    set(&mut env, ENV_MODEL, Some(endpoint.model.clone()));
    set(
        &mut env,
        ENV_CONTEXT,
        Some(endpoint.context_tokens.to_string()),
    );
    set(
        &mut env,
        ENV_DIALECT,
        Some(endpoint.reasoning_dialect.as_str().into()),
    );
    set(&mut env, ENV_API, Some(endpoint.api.as_str().into()));
    set(
        &mut env,
        ENV_SERVED_BY,
        endpoint
            .plan
            .map(|plan| format!("{} on the user's {}", plan.provider_name(), plan.title())),
    );
    set(
        &mut env,
        ENV_OPENROUTER_DATA_COLLECTION,
        (endpoint.reasoning_dialect == ReasoningDialect::OpenRouter).then(|| {
            match endpoint.open_router_data_collection.as_deref() {
                Some("allow") => "allow".to_string(),
                _ => "deny".to_string(),
            }
        }),
    );
    set(
        &mut env,
        ENV_REQUEST_OVERRIDES,
        (endpoint.reasoning_dialect == ReasoningDialect::LlamaServer)
            .then(|| endpoint.request_overrides.clone())
            .flatten(),
    );
    set(
        &mut env,
        ENV_REASONING_FILE,
        inputs.reasoning_level_file.map(path_string),
    );
    set(
        &mut env,
        ENV_REASONING_DEFAULT_OFF,
        inputs.reasoning_default_off.then(|| "1".into()),
    );
    set(
        &mut env,
        ENV_REASONING_EFFORT_TEMPLATE,
        inputs.reasoning_effort_template.then(|| "1".into()),
    );
    set(
        &mut env,
        ENV_WORKSPACE_KIND,
        inputs.workspace_kind.map(|kind| kind.as_str().into()),
    );
    let roots: Vec<String> = inputs
        .private_roots
        .iter()
        .map(|p| path_string(p))
        .collect();
    set(
        &mut env,
        ENV_PRIVATE_ROOTS,
        Some(serde_json::to_string(&roots).unwrap_or_else(|_| "null".into())),
    );
    set(&mut env, ENV_API_KEY, endpoint.api_key.clone());
    set(
        &mut env,
        lokalbot_core::access::CAPABILITY_ENV,
        inputs.agent_capability.map(str::to_string),
    );
    set(
        &mut env,
        lokalbot_core::paths::STORAGE_ROOT_ENV,
        Some(path_string(inputs.library_root)),
    );
    set(&mut env, "PI_SKIP_VERSION_CHECK", Some("1".into()));
    set(&mut env, "PI_TELEMETRY", Some("0".into()));
    set(
        &mut env,
        "BUN_RUNTIME_TRANSPILER_CACHE_PATH",
        Some("0".into()),
    );
    set(&mut env, "NODE_DISABLE_COMPILE_CACHE", Some("1".into()));
    set(&mut env, "JITI_FS_CACHE", Some("false".into()));
    set(
        &mut env,
        "PI_CODING_AGENT_DIR",
        Some(path_string(inputs.pi_config_dir)),
    );
    if let Some(helpers) = inputs.helpers_dir {
        let existing = get(&env, "PATH").unwrap_or_default();
        let separator = if cfg!(windows) { ";" } else { ":" };
        let value = if existing.is_empty() {
            path_string(helpers)
        } else {
            format!("{}{separator}{existing}", path_string(helpers))
        };
        set(&mut env, "PATH", Some(value));
    }
    LaunchPlan {
        executable: inputs.bun.to_path_buf(),
        arguments,
        environment: env,
        working_directory: inputs.workspace.to_path_buf(),
    }
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn same_name(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn get(env: &BTreeMap<String, String>, key: &str) -> Option<String> {
    env.iter()
        .find(|(name, _)| same_name(name, key))
        .map(|(_, value)| value.clone())
}

fn set(env: &mut BTreeMap<String, String>, key: &str, value: Option<String>) {
    env.retain(|name, _| !same_name(name, key));
    if let Some(value) = value {
        env.insert(key.to_string(), value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endpoint::{ProviderApi, ReasoningDialect};
    use lokalbot_core::settings::SubscriptionPlan;

    struct Options {
        api_key: Option<String>,
        inherited_key: Option<&'static str>,
        skill: bool,
        helpers: bool,
        capability: Option<&'static str>,
        session: SessionChoice,
        reasoning_file: Option<PathBuf>,
        reasoning_default_off: bool,
        reasoning_effort_template: bool,
        tools: Option<Vec<&'static str>>,
        plan: Option<SubscriptionPlan>,
        inherited_served_by: bool,
        dialect: ReasoningDialect,
        open_router_data_collection: Option<String>,
        request_overrides: Option<String>,
        extra_base_env: Vec<(&'static str, &'static str)>,
    }

    impl Default for Options {
        fn default() -> Self {
            Self {
                api_key: None,
                inherited_key: None,
                skill: true,
                helpers: true,
                capability: None,
                session: SessionChoice::Fresh,
                reasoning_file: None,
                reasoning_default_off: false,
                reasoning_effort_template: false,
                tools: None,
                plan: None,
                inherited_served_by: false,
                dialect: ReasoningDialect::LlamaServer,
                open_router_data_collection: None,
                request_overrides: None,
                extra_base_env: Vec::new(),
            }
        }
    }

    fn make(options: Options) -> LaunchPlan {
        let mut base = BTreeMap::new();
        base.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
        base.insert("HOME".to_string(), "/home/x".to_string());
        for (k, v) in &options.extra_base_env {
            base.insert((*k).to_string(), (*v).to_string());
        }
        if let Some(key) = options.inherited_key {
            base.insert(ENV_API_KEY.to_string(), key.to_string());
        }
        if options.inherited_served_by {
            base.insert(ENV_SERVED_BY.to_string(), "someone else".into());
        }
        base.insert(
            lokalbot_core::access::CAPABILITY_ENV.to_string(),
            "inherited".into(),
        );
        let endpoint = LlmEndpoint {
            base_url: "http://127.0.0.1:17872/v1".into(),
            model: "qwen2.5-7b-instruct".into(),
            context_tokens: 16_384,
            api_key: options.api_key.clone(),
            reasoning_dialect: options.dialect,
            api: if options.plan.is_some() {
                ProviderApi::Responses
            } else {
                ProviderApi::ChatCompletions
            },
            plan: options.plan,
            open_router_data_collection: options.open_router_data_collection.clone(),
            request_overrides: options.request_overrides.clone(),
        };
        let private_roots = vec![PathBuf::from("/store"), PathBuf::from("/rt")];
        let tools = options.tools.clone();
        plan(PlanInputs {
            bun: Path::new("/rt/bun/bun"),
            pi_cli: Path::new(
                "/rt/pi/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js",
            ),
            extension_dir: Path::new("/rt/lokalbot-extension"),
            skill_dir: options.skill.then_some(Path::new("/rt/lokalbot-cli-skill")),
            system_prompt: Some(Path::new("/rt/lokalbot-system-prompt.md")),
            session_dir: Path::new("/store/agent/sessions"),
            pi_config_dir: Path::new("/store/agent/pi-config"),
            workspace: Path::new("/work"),
            workspace_kind: Some(WorkspaceKind::AgentWorkspace),
            library_root: Path::new("/store"),
            endpoint: &endpoint,
            reasoning_level_file: options.reasoning_file.as_deref(),
            reasoning_default_off: options.reasoning_default_off,
            reasoning_effort_template: options.reasoning_effort_template,
            helpers_dir: options.helpers.then_some(Path::new("/opt/lokalbot")),
            private_roots: &private_roots,
            agent_capability: options.capability,
            session: &options.session,
            tools: tools.as_deref(),
            base_environment: base,
        })
    }

    #[test]
    fn sanitized_base_environment_strips_host_secrets_and_proxies() {
        let env = sanitized_base_environment(
            [
                ("PATH", "/usr/bin"),
                ("HOME", "/home/test"),
                ("LC_ALL", "en_US.UTF-8"),
                ("XDG_CONFIG_HOME", "/home/test/.config"),
                ("LOKALBOT_TEST_FLAG", "1"),
                ("OPENAI_API_KEY", "sk-secret"),
                ("ANTHROPIC_API_KEY", "sk-ant-secret"),
                ("AWS_SECRET_ACCESS_KEY", "aws-secret"),
                ("GITHUB_TOKEN", "ghp_secret"),
                ("HTTP_PROXY", "http://proxy.internal:8080"),
            ]
            .into_iter()
            .map(|(k, v)| (k.into(), v.into()))
            .collect(),
        );
        assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin"));
        assert_eq!(env.get("HOME").map(String::as_str), Some("/home/test"));
        assert_eq!(env.get("LC_ALL").map(String::as_str), Some("en_US.UTF-8"));
        assert_eq!(
            env.get("XDG_CONFIG_HOME").map(String::as_str),
            Some("/home/test/.config")
        );
        assert_eq!(env.get("LOKALBOT_TEST_FLAG").map(String::as_str), Some("1"));
        for stripped in [
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "AWS_SECRET_ACCESS_KEY",
            "GITHUB_TOKEN",
            "HTTP_PROXY",
        ] {
            assert!(!env.contains_key(stripped), "{stripped}");
        }
    }

    #[test]
    fn arguments_match_the_contract() {
        assert_eq!(
            make(Options::default()).arguments,
            vec![
                "--no-install",
                "/rt/pi/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js",
                "--mode",
                "rpc",
                "--provider",
                "lokalbot",
                "--model",
                "qwen2.5-7b-instruct",
                "--no-extensions",
                "-e",
                "/rt/lokalbot-extension",
                "--no-skills",
                "--skill",
                "/rt/lokalbot-cli-skill",
                "--system-prompt",
                "/rt/lokalbot-system-prompt.md",
                "--no-prompt-templates",
                "--no-context-files",
                "--no-approve",
                "--session-dir",
                "/store/agent/sessions",
                "--offline",
            ]
        );
    }

    #[test]
    fn environment_carries_endpoint_and_privacy_guards() {
        let env = make(Options::default()).environment;
        assert_eq!(env[ENV_BASE_URL], "http://127.0.0.1:17872/v1");
        assert_eq!(env[ENV_MODEL], "qwen2.5-7b-instruct");
        assert_eq!(env[ENV_CONTEXT], "16384");
        assert!(!env.contains_key(ENV_API_KEY));
        assert_eq!(env["PI_SKIP_VERSION_CHECK"], "1");
        assert_eq!(env["PI_TELEMETRY"], "0");
        assert_eq!(env["BUN_RUNTIME_TRANSPILER_CACHE_PATH"], "0");
        assert_eq!(env["JITI_FS_CACHE"], "false");
        assert_eq!(env[ENV_WORKSPACE_KIND], "agent-workspace");
        assert_eq!(env["PI_CODING_AGENT_DIR"], "/store/agent/pi-config");
        assert_eq!(env[lokalbot_core::paths::STORAGE_ROOT_ENV], "/store");
        let separator = if cfg!(windows) { ";" } else { ":" };
        assert_eq!(
            env["PATH"],
            format!("/opt/lokalbot{separator}/usr/bin:/bin")
        );
        assert_eq!(env["HOME"], "/home/x", "the base environment is preserved");
    }

    #[test]
    fn environment_names_the_reasoning_fields_and_level_file() {
        let file = PathBuf::from("/tmp/lokalbot-agent-reasoning-x.json");
        let with_file = make(Options {
            reasoning_file: Some(file.clone()),
            reasoning_default_off: true,
            reasoning_effort_template: true,
            ..Options::default()
        });
        assert_eq!(
            with_file.environment[ENV_REASONING_FILE],
            file.to_string_lossy()
        );
        assert_eq!(with_file.environment[ENV_REASONING_DEFAULT_OFF], "1");
        assert_eq!(with_file.environment[ENV_REASONING_EFFORT_TEMPLATE], "1");
        let plain = make(Options::default()).environment;
        assert_eq!(plain[ENV_DIALECT], "llama-server");
        assert!(!plain.contains_key(ENV_REASONING_FILE));
        assert!(!plain.contains_key(ENV_REASONING_DEFAULT_OFF));
        assert!(!plain.contains_key(ENV_REASONING_EFFORT_TEMPLATE));
    }

    #[test]
    fn a_plan_relay_selects_the_responses_api_and_names_who_serves_it() {
        let plain = make(Options {
            inherited_served_by: true,
            ..Options::default()
        })
        .environment;
        assert_eq!(plain[ENV_API], "openai-completions");
        assert!(
            !plain.contains_key(ENV_SERVED_BY),
            "a local model is never described as served by a plan"
        );
        let relayed = make(Options {
            plan: Some(SubscriptionPlan::ChatGpt),
            api_key: Some("relay-fixture-key".into()),
            ..Options::default()
        })
        .environment;
        assert_eq!(relayed[ENV_API], "openai-responses");
        assert_eq!(relayed[ENV_SERVED_BY], "OpenAI on the user's ChatGPT plan");
        assert_eq!(relayed[ENV_API_KEY], "relay-fixture-key");
    }

    #[test]
    fn credential_free_endpoint_cannot_inherit_another_key() {
        let env = make(Options {
            inherited_key: Some("unrelated-fixture-key"),
            ..Options::default()
        })
        .environment;
        assert!(!env.contains_key(ENV_API_KEY));
        let env = make(Options {
            api_key: Some("selected-fixture-key".into()),
            inherited_key: Some("unrelated-fixture-key"),
            ..Options::default()
        })
        .environment;
        assert_eq!(env[ENV_API_KEY], "selected-fixture-key");
    }

    #[test]
    fn private_roots_are_passed_separately_from_the_working_folder() {
        let plan = make(Options::default());
        let roots: Vec<String> =
            serde_json::from_str(&plan.environment[ENV_PRIVATE_ROOTS]).unwrap();
        assert_eq!(roots, vec!["/store", "/rt"]);
        assert_eq!(plan.working_directory, Path::new("/work"));
        assert_eq!(plan.executable, Path::new("/rt/bun/bun"));
    }

    #[test]
    fn no_skill_directory_omits_skill_flag_but_keeps_no_skills() {
        let arguments = make(Options {
            skill: false,
            ..Options::default()
        })
        .arguments;
        assert!(arguments.contains(&"--no-skills".to_string()));
        assert!(!arguments.contains(&"--skill".to_string()));
    }

    #[test]
    fn capability_is_passed_only_when_issued() {
        let key = lokalbot_core::access::CAPABILITY_ENV;
        assert!(!make(Options::default()).environment.contains_key(key));
        assert_eq!(
            make(Options {
                capability: Some("id.secret"),
                ..Options::default()
            })
            .environment[key],
            "id.secret"
        );
    }

    #[test]
    fn continue_and_exact_session() {
        assert!(
            !make(Options::default())
                .arguments
                .contains(&"--continue".into())
        );
        assert!(
            make(Options {
                session: SessionChoice::ContinueRecent,
                ..Options::default()
            })
            .arguments
            .contains(&"--continue".into())
        );
        let saved = PathBuf::from("/store/agent/sessions/saved.jsonl");
        let arguments = make(Options {
            session: SessionChoice::Saved(saved.clone()),
            ..Options::default()
        })
        .arguments;
        assert!(!arguments.contains(&"--continue".into()));
        let at = arguments.iter().position(|a| a == "--session").unwrap();
        assert_eq!(arguments[at + 1], saved.to_string_lossy());
    }

    #[test]
    fn tools_override_is_explicit() {
        let arguments = make(Options {
            tools: Some(vec!["read", "powershell", "edit", "write"]),
            ..Options::default()
        })
        .arguments;
        let at = arguments.iter().position(|a| a == "--tools").unwrap();
        assert_eq!(arguments[at + 1], "read,powershell,edit,write");
        assert!(
            !make(Options::default())
                .arguments
                .contains(&"--tools".into())
        );
    }

    #[test]
    fn base_environment_is_sanitized_to_allowlisted_vars() {
        let env = make(Options {
            extra_base_env: vec![
                ("OPENAI_API_KEY", "sk-secret"),
                ("AWS_SECRET_ACCESS_KEY", "aws-secret"),
                ("GITHUB_TOKEN", "ghp-secret"),
                ("LC_ALL", "C.UTF-8"),
                ("XDG_CONFIG_HOME", "/home/x/.config"),
                ("LOKALBOT_TEST_MODE", "1"),
                ("TZ", "UTC"),
            ],
            ..Options::default()
        })
        .environment;
        assert!(!env.contains_key("OPENAI_API_KEY"));
        assert!(!env.contains_key("AWS_SECRET_ACCESS_KEY"));
        assert!(!env.contains_key("GITHUB_TOKEN"));
        assert_eq!(env["LC_ALL"], "C.UTF-8");
        assert_eq!(env["XDG_CONFIG_HOME"], "/home/x/.config");
        assert_eq!(env["LOKALBOT_TEST_MODE"], "1");
        assert_eq!(env["TZ"], "UTC");

        let mut windows_base = BTreeMap::new();
        windows_base.insert("SystemRoot".into(), r"C:\Windows".into());
        windows_base.insert("ComSpec".into(), r"C:\Windows\System32\cmd.exe".into());
        windows_base.insert("USERPROFILE".into(), r"C:\Users\x".into());
        windows_base.insert("LOCALAPPDATA".into(), r"C:\Users\x\AppData\Local".into());
        windows_base.insert("APPDATA".into(), r"C:\Users\x\AppData\Roaming".into());
        windows_base.insert("TEMP".into(), r"C:\Temp".into());
        windows_base.insert("TMP".into(), r"C:\Temp".into());
        windows_base.insert("PATHEXT".into(), ".COM;.EXE;.BAT".into());
        windows_base.insert("WINDIR".into(), r"C:\Windows".into());
        windows_base.insert("PSModulePath".into(), r"C:\Modules".into());
        windows_base.insert("ProgramFiles".into(), r"C:\Program Files".into());
        windows_base.insert("ProgramFiles(x86)".into(), r"C:\Program Files (x86)".into());
        windows_base.insert("ProgramData".into(), r"C:\ProgramData".into());
        windows_base.insert("NUMBER_OF_PROCESSORS".into(), "8".into());
        windows_base.insert("PROCESSOR_ARCHITECTURE".into(), "AMD64".into());
        windows_base.insert("HOMEDRIVE".into(), "C:".into());
        windows_base.insert("HOMEPATH".into(), r"\Users\x".into());
        windows_base.insert("ANTHROPIC_API_KEY".into(), "sk-ant-secret".into());
        let win = sanitized_base_environment_for(windows_base, true);
        assert_eq!(win["SystemRoot"], r"C:\Windows");
        assert_eq!(win["PSModulePath"], r"C:\Modules");
        assert_eq!(win["ProgramFiles(x86)"], r"C:\Program Files (x86)");
        assert!(!win.contains_key("ANTHROPIC_API_KEY"));
    }

    #[test]
    fn openrouter_data_collection_fails_closed_and_request_overrides_only_reach_llama_server() {
        let default_or = make(Options {
            dialect: ReasoningDialect::OpenRouter,
            open_router_data_collection: None,
            request_overrides: Some(r#"{"min_p":0}"#.into()),
            ..Options::default()
        })
        .environment;
        assert_eq!(default_or[ENV_OPENROUTER_DATA_COLLECTION], "deny");
        assert!(!default_or.contains_key(ENV_REQUEST_OVERRIDES));

        let allow_or = make(Options {
            dialect: ReasoningDialect::OpenRouter,
            open_router_data_collection: Some("allow".into()),
            ..Options::default()
        })
        .environment;
        assert_eq!(allow_or[ENV_OPENROUTER_DATA_COLLECTION], "allow");

        let bogus_or = make(Options {
            dialect: ReasoningDialect::OpenRouter,
            open_router_data_collection: Some("anything-else".into()),
            ..Options::default()
        })
        .environment;
        assert_eq!(bogus_or[ENV_OPENROUTER_DATA_COLLECTION], "deny");

        let local = make(Options {
            dialect: ReasoningDialect::LlamaServer,
            open_router_data_collection: Some("allow".into()),
            request_overrides: Some(r#"{"min_p":0,"top_k":20}"#.into()),
            extra_base_env: vec![(ENV_OPENROUTER_DATA_COLLECTION, "allow")],
            ..Options::default()
        })
        .environment;
        assert!(!local.contains_key(ENV_OPENROUTER_DATA_COLLECTION));
        assert_eq!(local[ENV_REQUEST_OVERRIDES], r#"{"min_p":0,"top_k":20}"#);
    }
}
