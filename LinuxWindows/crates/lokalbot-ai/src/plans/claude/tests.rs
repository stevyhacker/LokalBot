use serde_json::json;

use super::*;

#[test]
fn arguments_carry_the_mac_isolation_flags() {
    let request = ChatRequest::new("sys", "Summarize.")
        .reasoning(TaskReasoning::Off)
        .json_schema(json!({"type": "object", "required": ["b", "a"], "properties": {"b": {"type": "string"}, "a": {"type": "array", "maxItems": 3}}}));
    let args = arguments("sonnet", ReasoningLevel::Automatic, &request, false);
    let expected: Vec<String> = [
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
        "--system-prompt-file",
        "system-prompt.txt",
        "--model",
        "sonnet",
        "--effort",
        "low",
    ]
    .map(String::from)
    .to_vec();
    assert_eq!(args, expected);
    assert!(
        !args.iter().any(|a| a == "--bare"),
        "--bare ignores the plan sign-in"
    );
    let plain = arguments(
        "sonnet",
        ReasoningLevel::Automatic,
        &ChatRequest::new("sys", "Summarize."),
        false,
    );
    assert_eq!(
        plain[..3],
        ["-p", "--output-format", "json"].map(String::from)
    );
    assert!(!plain.contains(&"--verbose".to_string()));

    let streaming = arguments(
        "",
        ReasoningLevel::Automatic,
        &ChatRequest::new("s", "u"),
        true,
    );
    assert_eq!(
        streaming[..5],
        [
            "-p",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages"
        ]
        .map(String::from)
    );
    assert!(!streaming.contains(&"--model".to_string()));
    assert!(!streaming.contains(&"--effort".to_string()));
    let chosen = arguments(
        "claude-haiku-4-5",
        ReasoningLevel::High,
        &ChatRequest::new("s", "u"),
        false,
    );
    assert!(!chosen.contains(&"--effort".to_string()));
    let uniform = arguments(
        "opus",
        ReasoningLevel::Max,
        &ChatRequest::new("s", "u"),
        false,
    );
    assert_eq!(
        uniform[uniform.iter().position(|a| a == "--effort").unwrap() + 1],
        "max"
    );
    let off = arguments(
        "opus",
        ReasoningLevel::Max,
        &ChatRequest::new("s", "u").reasoning(TaskReasoning::Off),
        false,
    );
    assert_eq!(
        off[off.iter().position(|a| a == "--effort").unwrap() + 1],
        "low"
    );
}

#[test]
fn content_goes_over_stdin_without_blank_blocks() {
    let mut request = ChatRequest::new("s", "Question?");
    request.context = vec!["Transcript".into(), " ".into()];
    assert_eq!(input(&request), "Transcript\n\nQuestion?");
}

#[test]
fn a_schema_travels_on_stdin_never_in_the_arguments() {
    let schema = json!({
        "type": "object",
        "required": ["owner", "items"],
        "properties": {
            "owner": {"enum": ["Send Priya the Q3 contract by Friday"]},
            "items": {"type": "array", "maxItems": 3},
        },
    });
    let mut request = ChatRequest::new("s", "Question?").json_schema(schema.clone());
    request.context = vec!["Transcript".into()];
    for streaming in [false, true] {
        let args = arguments("sonnet", ReasoningLevel::Automatic, &request, streaming);
        assert!(!args.contains(&"--json-schema".to_string()));
        assert!(
            !args
                .iter()
                .any(|a| a.contains("Priya") || a.contains("maxItems"))
        );
        let input_format = args.iter().position(|a| a == "--input-format").unwrap();
        assert_eq!(args[input_format + 1], "stream-json");
        let output_format = args.iter().position(|a| a == "--output-format").unwrap();
        assert_eq!(args[output_format + 1], "stream-json");
        assert!(args.contains(&"--verbose".to_string()));
    }

    let stdin = input(&request);
    let lines: Vec<Value> = stdin
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        lines,
        [
            json!({
                "type": "control_request",
                "request_id": "lokalbot-schema",
                "request": {"subtype": "initialize", "jsonSchema": schema},
            }),
            json!({
                "type": "user",
                "message": {
                    "role": "user",
                    "content": [{"type": "text", "text": "Transcript\n\nQuestion?"}],
                },
            }),
        ]
    );
    assert!(stdin.ends_with('\n'));
}

#[test]
fn a_structured_reply_is_read_from_the_last_result_line() {
    let output = Output {
        status: Some(0),
        stdout: [
            r#"{"type":"system","subtype":"init"}"#,
            r#"{"type":"control_response","response":{"subtype":"success","request_id":"lokalbot-schema"}}"#,
            r#"{"type":"result","subtype":"success","is_error":false,"result":"done","structured_output":{"ok":true}}"#,
        ]
        .join("\n"),
        ..Default::default()
    };
    assert_eq!(reply(&output, true, true).unwrap().text, r#"{"ok":true}"#);
}

#[test]
fn discovery_checks_path_then_known_install_folders() {
    let home = Path::new(if cfg!(windows) {
        "C:/Users/me"
    } else {
        "/home/me"
    });
    let local = home.join(".local/bin").join(executable_names()[0]);
    let exists = |path: &Path| path == local;
    assert_eq!(locate_in(None, Some(home), &exists), Some(local.clone()));
    let bin = if cfg!(windows) {
        "C:/tools"
    } else {
        "/opt/tools"
    };
    let on_path = Path::new(bin).join(executable_names()[0]);
    let path_var =
        std::env::join_paths([PathBuf::from("relative/dir"), PathBuf::from(bin)]).unwrap();
    let both = |path: &Path| path == local || path == on_path;
    assert_eq!(locate_in(Some(&path_var), Some(home), &both), Some(on_path));
    assert_eq!(locate_in(Some(&path_var), Some(home), &|_| false), None);
    if cfg!(windows) {
        assert_eq!(executable_names(), &["claude.exe", "claude.cmd"]);
    }
}

#[test]
fn npm_shims_resolve_to_their_script() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir
        .path()
        .join("node_modules/@anthropic-ai/claude-code/cli.js");
    std::fs::create_dir_all(script.parent().unwrap()).unwrap();
    std::fs::write(&script, "").unwrap();
    let shim = dir.path().join("claude.cmd");
    std::fs::write(
        &shim,
        "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\
         IF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n)\r\n\
         endLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\cli.js\" %*\r\n",
    )
    .unwrap();
    let launch = Launch::for_executable(&shim);
    assert_eq!(launch.program, PathBuf::from("node"));
    assert_eq!(launch.prefix, vec![script.clone().into_os_string()]);
    assert_eq!(launch.folder, dir.path());
    std::fs::write(dir.path().join("node.exe"), "").unwrap();
    let bundled = Launch::for_executable(&shim);
    assert_eq!(bundled.program, dir.path().join("node.exe"));
    assert_eq!(bundled.prefix, vec![script.clone().into_os_string()]);
    let native_target = dir
        .path()
        .join("node_modules/@anthropic-ai/claude-code/bin/claude.exe");
    std::fs::create_dir_all(native_target.parent().unwrap()).unwrap();
    std::fs::write(&native_target, "").unwrap();
    let native_shim = dir.path().join("claude-native.cmd");
    std::fs::write(
        &native_shim,
        "@ECHO off\r\n\"%dp0%\\node_modules\\@anthropic-ai\\claude-code\\bin\\claude.exe\"   %*\r\n",
    )
    .unwrap();
    let launch = Launch::for_executable(&native_shim);
    assert_eq!(launch.program, native_target);
    assert!(launch.prefix.is_empty());
    let native = dir.path().join("claude");
    assert_eq!(Launch::for_executable(&native).program, native);
}

#[test]
fn auth_status_reports_the_plan_without_credentials() {
    let status = AuthStatus::parse(
        r#"{"loggedIn":true,"authMethod":"claude.ai","email":"me@example.com","subscriptionType":"max"}"#,
    )
    .unwrap();
    assert!(status.uses_subscription());
    assert_eq!(status.plan_name().as_deref(), Some("Max"));
    let key = AuthStatus::parse(r#"{"loggedIn":true,"authMethod":"api_key"}"#).unwrap();
    assert!(!key.uses_subscription());
    assert!(AuthStatus::parse("not json").is_none());
}

#[test]
fn results_map_to_text_structured_output_and_plan_errors() {
    let ok = parse_result(
        &json!({"type": "result", "result": "Hi", "usage": {"input_tokens": 2, "cache_read_input_tokens": 10, "output_tokens": 1}}),
        false,
    )
    .unwrap();
    assert_eq!(ok.text, "Hi");
    assert_eq!(ok.usage.unwrap().prompt_tokens, Some(12));
    let structured = parse_result(
        &json!({"result": "", "structured_output": {"b": 1, "a": 2}}),
        true,
    )
    .unwrap();
    assert_eq!(structured.text, r#"{"a":2,"b":1}"#);
    let err = |message: &str, status: Option<u64>| {
        parse_result(
            &json!({"is_error": true, "result": message, "api_error_status": status}),
            false,
        )
        .unwrap_err()
    };
    assert!(matches!(
        err("Not logged in · Please run /login", None).downcast_ref::<PlanError>(),
        Some(PlanError::ClaudeSignInRequired)
    ));
    assert!(matches!(
        err("Claude AI usage limit reached|1760000000", Some(429)).downcast_ref::<PlanError>(),
        Some(PlanError::ClaudeUsageLimitReached(_))
    ));
    assert!(
        err("Overloaded", Some(529))
            .downcast_ref::<AiError>()
            .unwrap()
            .is_retryable()
    );
    assert!(parse_result(&json!({"result": "x", "stop_reason": "refusal"}), false).is_err());
    let cut = parse_result(
        &json!({"result": "par", "stop_reason": "max_tokens"}),
        false,
    )
    .unwrap();
    assert!(cut.truncated);
    assert!(matches!(
        reply(
            &Output {
                stderr_tail: "Error: not logged in".into(),
                ..Output::default()
            },
            false,
            false
        )
        .unwrap_err()
        .downcast_ref::<PlanError>(),
        Some(PlanError::ClaudeSignInRequired)
    ));
}

#[test]
fn stream_lines_carry_deltas_and_the_result() {
    let delta = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hel"}}}"#;
    assert_eq!(parse_stream_line(delta), (Some("Hel".into()), None));
    let thinking = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"hm"}}}"#;
    assert_eq!(parse_stream_line(thinking), (None, None));
    assert!(
        parse_stream_line(r#"{"type":"result","result":"Hello"}"#)
            .1
            .is_some()
    );
    assert_eq!(parse_stream_line("garbage"), (None, None));
}

#[cfg(unix)]
fn fake_claude(dir: &Path, stdout: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt as _;
    let record = dir.join("record");
    std::fs::create_dir_all(&record).unwrap();
    let answer = dir.join("answer.txt");
    std::fs::write(&answer, stdout).unwrap();
    let script = dir.join("claude");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$@\" > '{rec}/args'\n\
             cat > '{rec}/stdin'\n\
             pwd > '{rec}/cwd'\n\
             ls -A > '{rec}/listing'\n\
             cat system-prompt.txt > '{rec}/system'\n\
             stat -c '%a' system-prompt.txt > '{rec}/mode' 2>/dev/null || stat -f '%Lp' system-prompt.txt > '{rec}/mode'\n\
             printf '%s' \"${{CLAUDECODE-unset}}\" > '{rec}/claudecode'\n\
             cat '{answer}'\n",
            rec = record.display(),
            answer = answer.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script
}

#[cfg(unix)]
#[test]
fn runs_claude_in_a_private_empty_folder_with_content_on_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let executable = fake_claude(
        dir.path(),
        r#"{"type":"result","subtype":"success","is_error":false,"result":"{\"ok\":true}","structured_output":{"ok":true}}"#,
    );
    let engine = Engine {
        model: "sonnet".into(),
        level: ReasoningLevel::Automatic,
        runner: Arc::new(LiveRunner {
            executable: Some(executable),
        }),
    };
    let mut request = ChatRequest::new("System prompt here.", "Write notes.")
        .reasoning(TaskReasoning::Off)
        .json_schema(json!({"type": "object"}));
    request.context = vec!["Secret transcript".into()];
    let command = Launch::for_executable(dir.path().join("claude").as_path()).command(&[]);
    assert!(
        command
            .get_envs()
            .any(|(key, value)| key == "CLAUDECODE" && value.is_none()),
        "Launch::command must explicitly strip CLAUDECODE from child env"
    );
    let completion = engine.respond(&request, None, None).unwrap();
    assert_eq!(completion.text, r#"{"ok":true}"#);
    let record = dir.path().join("record");
    let read = |name: &str| std::fs::read_to_string(record.join(name)).unwrap();
    let args: Vec<String> = read("args").lines().map(str::to_string).collect();
    assert_eq!(
        args,
        arguments("sonnet", ReasoningLevel::Automatic, &request, false)
    );
    assert!(!read("args").contains("Secret transcript"));
    assert!(!read("args").contains("System prompt here."));
    assert!(!read("args").contains("--json-schema"));
    assert_eq!(read("stdin"), input(&request));
    assert!(read("stdin").contains("Secret transcript\\n\\nWrite notes."));
    assert_eq!(read("system"), "System prompt here.");
    assert_eq!(read("mode").trim(), "600");
    assert_eq!(read("listing").trim(), "system-prompt.txt");
    assert_eq!(read("claudecode"), "unset");
    assert!(!Path::new(read("cwd").trim()).exists());
}

#[cfg(unix)]
#[test]
fn streams_deltas_and_reports_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    let lines = [
        r#"{"type":"system","subtype":"init"}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hel"}}}"#,
        r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"lo"}}}"#,
        r#"{"type":"result","subtype":"success","is_error":false,"result":"Hello"}"#,
    ]
    .join("\n");
    let executable = fake_claude(dir.path(), &lines);
    let engine = Engine {
        model: String::new(),
        level: ReasoningLevel::Automatic,
        runner: Arc::new(LiveRunner {
            executable: Some(executable.clone()),
        }),
    };
    let mut deltas = Vec::new();
    let completion = engine
        .respond(
            &ChatRequest::new("", "Hi"),
            None,
            Some(&mut |d: &str| deltas.push(d.to_string())),
        )
        .unwrap();
    assert_eq!(completion.text, "Hello");
    assert_eq!(deltas, vec!["Hel", "lo"]);
    let system = std::fs::read_to_string(dir.path().join("record/system")).unwrap();
    assert_eq!(system, "You are a helpful assistant.");

    use std::os::unix::fs::PermissionsExt as _;
    let slow = dir.path().join("slow-claude");
    std::fs::write(&slow, "#!/bin/sh\ncat > /dev/null\nsleep 30\n").unwrap();
    std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
    let engine = Engine {
        runner: Arc::new(LiveRunner {
            executable: Some(slow),
        }),
        ..engine
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        flag.store(true, Ordering::Relaxed);
    });
    let started = Instant::now();
    let completion = engine
        .respond(
            &ChatRequest::new("s", "u"),
            Some(&cancel),
            Some(&mut |_: &str| {}),
        )
        .unwrap();
    assert!(completion.cancelled);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn a_missing_claude_is_reported_as_not_installed() {
    let runner = LiveRunner {
        executable: Some(PathBuf::from("/nonexistent/claude")),
    };
    let err = runner.run(&[], "", &[], None, &mut |_| {}).unwrap_err();
    assert!(matches!(
        err.downcast_ref::<PlanError>(),
        Some(PlanError::ClaudeNotInstalled)
    ));
}

#[test]
fn format_model_id_handles_canonical_dated_1m_and_legacy_ids() {
    assert_eq!(
        format_model_id("claude-opus-5-5").as_deref(),
        Some("Opus 5.5")
    );
    assert_eq!(
        format_model_id("claude-sonnet-5").as_deref(),
        Some("Sonnet 5")
    );
    assert_eq!(
        format_model_id("claude-haiku-4-5-20251001").as_deref(),
        Some("Haiku 4.5")
    );
    assert_eq!(
        format_model_id("claude-opus-4-7").as_deref(),
        Some("Opus 4.7")
    );
    assert_eq!(
        format_model_id("claude-opus-5-5[1m]").as_deref(),
        Some("Opus 5.5 (1M)")
    );
    assert_eq!(
        format_model_id("claude-3-5-sonnet-20241022").as_deref(),
        Some("Sonnet 3.5")
    );
    assert_eq!(
        format_model_id("claude-3-opus-20240229").as_deref(),
        Some("Opus 3")
    );
    assert_eq!(format_model_id("opus"), None);
    assert_eq!(format_model_id(""), None);
    assert_eq!(format_model_id("模型"), None);
    assert_eq!(format_model_id("日本語[1m]"), None);
    assert_eq!(
        display_name_in("模型", &[], &HashMap::new()).as_deref(),
        Some("模型")
    );
}

fn sample_initialize_output() -> String {
    json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": "lokalbot-models",
            "response": {
                "models": [
                    {
                        "value": "default",
                        "resolvedModel": "claude-opus-5-5",
                        "displayName": "Default (recommended)",
                        "description": "Opus 5.5 · For complex work",
                        "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
                        "supportsThinkingOff": false
                    },
                    {
                        "value": "opus",
                        "resolvedModel": "claude-opus-5-5",
                        "displayName": "Opus 5.5",
                        "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
                        "supportsThinkingOff": false
                    },
                    {
                        "value": "sonnet",
                        "resolvedModel": "claude-sonnet-5-5",
                        "displayName": "Sonnet 5.5",
                        "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
                        "supportsThinkingOff": false
                    },
                    {
                        "value": "fable",
                        "resolvedModel": "claude-fable-5-2",
                        "displayName": "Fable 5.2",
                        "supportedEffortLevels": ["low", "medium", "high", "xhigh", "max"],
                        "supportsThinkingOff": false
                    },
                    {
                        "value": "claude-haiku-4-5-20251001",
                        "resolvedModel": "claude-haiku-4-5-20251001",
                        "displayName": "Haiku 4.5",
                        "overflow": true,
                        "supportsThinkingOff": true
                    },
                    {
                        "value": "claude-opus-4-6",
                        "resolvedModel": "claude-opus-4-6",
                        "displayName": "Opus 4.6",
                        "overflow": true,
                        "supportedEffortLevels": ["low", "medium", "high", "max"],
                        "supportsThinkingOff": true
                    }
                ]
            }
        }
    })
    .to_string()
}

#[test]
fn parse_models_output_extracts_versions_overflow_and_effort_levels() {
    let entries = parse_models_output(&sample_initialize_output());
    assert_eq!(entries.len(), 6);
    assert_eq!(entries[0].slug, "");
    assert_eq!(entries[0].resolved_model, "claude-opus-5-5");
    assert_eq!(entries[0].display_name, "Claude Code default (Opus 5.5)");
    assert_eq!(entries[0].model_label, "Opus 5.5");
    assert_eq!(entries[1].slug, "opus");
    assert_eq!(entries[1].display_name, "Opus 5.5");
    assert_eq!(entries[4].slug, "claude-haiku-4-5-20251001");
    assert_eq!(entries[4].display_name, "Haiku 4.5");
    assert!(entries[4].overflow);
    assert_eq!(entries[4].supports_thinking_off, Some(true));
    assert!(entries[4].effort_levels.is_empty());
    assert_eq!(
        entries[5].effort_levels,
        vec![
            ReasoningLevel::Low,
            ReasoningLevel::Medium,
            ReasoningLevel::High,
            ReasoningLevel::Max,
        ]
    );
    assert!(parse_models_output("not json").is_empty());

    let (haiku_support, haiku_thinks) = traits_for("claude-haiku-4-5-20251001", Some(&entries[4]));
    assert!(haiku_support.levels.is_empty());
    assert!(!haiku_thinks);
    let (opus46_support, opus46_thinks) = traits_for("claude-opus-4-6", Some(&entries[5]));
    assert_eq!(opus46_support.levels, entries[5].effort_levels);
    assert!(!opus46_thinks);
}

#[test]
fn picker_choices_and_display_name_show_versions_and_fallback_cleanly() {
    let entries = parse_models_output(&sample_initialize_output());
    let empty_observed = HashMap::new();

    let choices = picker_choices(&entries, "claude-opus-4-7", "Claude Code default");
    assert_eq!(
        choices[0],
        (String::new(), "Claude Code default (Opus 5.5)".into())
    );
    assert_eq!(choices[1], ("opus".into(), "Opus 5.5".into()));
    assert_eq!(choices[2], ("sonnet".into(), "Sonnet 5.5".into()));
    assert_eq!(choices[3], ("fable".into(), "Fable 5.2".into()));
    assert_eq!(
        choices.last(),
        Some(&("claude-opus-4-7".into(), "Opus 4.7".into()))
    );

    assert_eq!(
        display_name_in("", &entries, &empty_observed).as_deref(),
        Some("Opus 5.5 (default)")
    );
    assert_eq!(
        display_name_in("opus", &entries, &empty_observed).as_deref(),
        Some("Opus 5.5")
    );
    assert_eq!(
        display_name_in("opus[1m]", &entries, &empty_observed).as_deref(),
        Some("Opus 5.5 (1M)")
    );
    assert_eq!(
        display_name_in("claude-opus-4-7", &[], &empty_observed).as_deref(),
        Some("Opus 4.7")
    );
    assert_eq!(display_name_in("", &[], &empty_observed), None);
    assert_eq!(
        display_name_in("sonnet", &[], &empty_observed).as_deref(),
        Some("sonnet")
    );

    let mut observed = HashMap::new();
    observed.insert(String::new(), "claude-sonnet-5-5".into());
    observed.insert("opus".into(), "claude-opus-5-5".into());
    assert_eq!(
        display_name_in("", &[], &observed).as_deref(),
        Some("Sonnet 5.5 (default)")
    );
    assert_eq!(
        display_name_in("opus", &[], &observed).as_deref(),
        Some("Opus 5.5")
    );
    assert_eq!(
        display_name_in("", &entries, &observed).as_deref(),
        Some("Sonnet 5.5 (default)")
    );
    observed.insert("sonnet".into(), "claude-sonnet-5-6".into());
    assert_eq!(
        display_name_in("sonnet", &entries, &observed).as_deref(),
        Some("Sonnet 5.6")
    );
    assert_eq!(
        display_name_in("sonnet[1m]", &entries, &observed).as_deref(),
        Some("Sonnet 5.6 (1M)")
    );
}

#[test]
fn resolved_model_is_extracted_from_init_line_or_single_model_usage() {
    let stream = Output {
        stdout: [
            r#"{"type":"system","subtype":"init","model":"claude-sonnet-5-5"}"#,
            r#"{"type":"result","subtype":"success","result":"ok"}"#,
        ]
        .join("\n"),
        ..Default::default()
    };
    assert_eq!(
        resolved_model_from_output(&stream, true).as_deref(),
        Some("claude-sonnet-5-5")
    );
    let plain = Output {
        stdout:
            r#"{"type":"result","result":"ok","modelUsage":{"claude-opus-5-5":{"inputTokens":5}}}"#
                .into(),
        ..Default::default()
    };
    assert_eq!(
        resolved_model_from_output(&plain, false).as_deref(),
        Some("claude-opus-5-5")
    );
    let multi = Output {
        stdout: r#"{"type":"result","result":"ok","modelUsage":{"claude-opus-5-5":{},"claude-haiku-5-5":{}}}"#
            .into(),
        ..Default::default()
    };
    assert_eq!(resolved_model_from_output(&multi, false), None);
}

#[cfg(unix)]
#[test]
fn probe_models_runs_isolated_initialize_and_parses_response() {
    let dir = tempfile::tempdir().unwrap();
    let response = sample_initialize_output();
    let record = dir.path().join("record");
    std::fs::create_dir_all(&record).unwrap();
    let answer = dir.path().join("models.jsonl");
    std::fs::write(&answer, format!("{response}\n")).unwrap();
    let script = dir.path().join("claude");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$@\" > '{rec}/args'\n\
             cat > '{rec}/stdin'\n\
             ls -A > '{rec}/listing'\n\
             cat '{answer}'\n",
            rec = record.display(),
            answer = answer.display(),
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let entries = probe_models(&script).unwrap();
    assert_eq!(entries.len(), 6);
    assert_eq!(entries[0].display_name, "Claude Code default (Opus 5.5)");
    assert_eq!(entries[1].display_name, "Opus 5.5");
    let args: Vec<String> = std::fs::read_to_string(record.join("args"))
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(args, initialize_arguments());
    assert!(!args.iter().any(|a| a == "--bare"));
    assert_eq!(
        std::fs::read_to_string(record.join("stdin")).unwrap(),
        INITIALIZE_MODELS_INPUT
    );
    assert_eq!(
        std::fs::read_to_string(record.join("listing"))
            .unwrap()
            .trim(),
        ""
    );
}

#[cfg(unix)]
#[test]
fn run_child_enforces_timeout_even_after_stdout_closes_early() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("hang-after-stdout");
    std::fs::write(&script, "#!/bin/sh\nexec >/dev/null\nexec >&-\nsleep 30\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

    let mut command = Launch::for_executable(&script).command(&[]);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let started = Instant::now();
    let err = run_child(command, "", None, Duration::from_millis(300), &mut |_| {}).unwrap_err();
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "elapsed={:?}",
        started.elapsed()
    );
    assert!(matches!(
        err.downcast_ref::<PlanError>(),
        Some(PlanError::ClaudeFailed(_))
    ));
}

#[test]
fn failure_preserves_typed_http_status_for_403_while_keeping_401_and_429_plan_errors() {
    let sign_in = failure("unauthorized", Some(401));
    assert_eq!(
        sign_in.downcast_ref::<PlanError>(),
        Some(&PlanError::ClaudeSignInRequired)
    );

    let limit = failure("rate limited", Some(429));
    assert!(matches!(
        limit.downcast_ref::<PlanError>(),
        Some(PlanError::ClaudeUsageLimitReached(_))
    ));

    let forbidden = failure("API Error: 403 Forbidden", Some(403));
    let ai = forbidden.downcast_ref::<AiError>().unwrap();
    assert!(matches!(
        ai,
        AiError::HttpStatus {
            code: 403,
            retry_after: None,
            ..
        }
    ));
    assert!(!ai.is_retryable());

    let overloaded = failure("API Error: 529 Overloaded", Some(529));
    let overloaded_ai = overloaded.downcast_ref::<AiError>().unwrap();
    assert!(matches!(
        overloaded_ai,
        AiError::HttpStatus { code: 529, .. }
    ));
    assert!(overloaded_ai.is_retryable());

    let untyped = failure("something odd", None);
    assert!(matches!(
        untyped.downcast_ref::<AiError>(),
        Some(AiError::BadResponse(_))
    ));
}
