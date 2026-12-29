use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use lokalbot_core::{LibraryPaths, access, demo};
#[cfg(unix)]
use serde_json::Value;

fn seeded() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    demo::seed(&LibraryPaths::new(&root), chrono::Utc::now()).unwrap();
    (dir, root)
}

fn cli(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lokalbot-cli"))
        .args(args)
        .env("LOKALBOT_STORAGE_ROOT", root)
        .env_remove(access::CAPABILITY_ENV)
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn snapshot(root: &Path) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
    let mut out = Vec::new();
    let mut stack = vec![root.join("meetings")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let metadata = entry.metadata().unwrap();
            if metadata.is_dir() {
                stack.push(path);
            } else {
                out.push((path, metadata.len(), metadata.modified().unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn commands_honor_the_access_gate() {
    let (_dir, root) = seeded();
    let output = cli(&root, &["list", "--table"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("External agent access is off"));
    for (command, code) in [
        (&["list"][..], "access_disabled"),
        (&["search-files", "invoice"][..], "files_access_disabled"),
        (
            &["search-notes", "release"][..],
            "agent_notes_access_disabled",
        ),
        (
            &["personal-context", "--task", "Plan a trip"][..],
            "personal_context_disabled",
        ),
    ] {
        let output = cli(&root, command);
        assert_eq!(output.status.code(), Some(1), "{command:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.starts_with(&format!("Error: [{code}] ")),
            "{command:?}: {stderr}"
        );
    }
    let brief = cli(&root, &["brief"]);
    assert!(brief.status.success());
    assert!(stdout(&brief).contains("- Meetings: off."));
}

#[test]
fn list_get_search_actions_and_people() {
    let (_dir, root) = seeded();
    access::set_meetings_access(&LibraryPaths::new(&root), true).unwrap();
    let before = snapshot(&root);

    let table = stdout(&cli(&root, &["list", "--table"]));
    assert!(table.starts_with("ID        Date"), "{table}");
    assert!(table.contains("Holiday shoot planning"));
    assert_eq!(table.lines().count(), 2 + 17);

    let json: serde_json::Value =
        serde_json::from_str(&stdout(&cli(&root, &["get", "latest", "--format", "json"]))).unwrap();
    assert_eq!(json["uuid"], "55555555-5555-4555-8555-555555555555");
    assert_eq!(json["id"], "55555555");
    assert!(json["summary"].as_str().unwrap().contains("## TL;DR"));
    assert!(
        json["transcript"]
            .as_str()
            .unwrap()
            .contains("**[00:00:12] Maya Chen:**")
    );
    assert!(
        json["folder"]
            .as_str()
            .unwrap()
            .ends_with("holiday-shoot-planning")
    );

    let markdown = stdout(&cli(
        &root,
        &["get", "5555", "--include", "metadata,transcript"],
    ));
    assert!(markdown.starts_with("# Holiday shoot planning\n**Date:** "));
    assert!(markdown.contains("## Transcript") && !markdown.contains("## Summary"));

    let hits: serde_json::Value =
        serde_json::from_str(&stdout(&cli(&root, &["search", "softbox"]))).unwrap();
    let hits = hits.as_array().unwrap();
    assert!(!hits.is_empty());
    assert!(
        hits.iter()
            .all(|h| h["meeting_id"].as_str().unwrap().len() == 8)
    );
    assert!(
        hits.iter()
            .any(|h| h["match_kind"] == "transcript" && h["timestamp"].is_string())
    );

    let quoted: serde_json::Value =
        serde_json::from_str(&stdout(&cli(&root, &["search", "\"photo studio\""]))).unwrap();
    assert!(quoted.as_array().unwrap().iter().all(|h| {
        h["snippet"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("photo studio")
    }));

    let actions: serde_json::Value = serde_json::from_str(&stdout(&cli(
        &root,
        &["actions", "--owner", "me", "--days", "30"],
    )))
    .unwrap();
    let first = &actions.as_array().unwrap()[0];
    assert_eq!(first["overdue"], true);
    assert_eq!(first["owner"], "Me");

    let people = stdout(&cli(&root, &["people", "--table"]));
    assert!(people.contains("Maya Chen") && people.contains("John Park"));
    let maya: serde_json::Value =
        serde_json::from_str(&stdout(&cli(&root, &["people", "Maya"]))).unwrap();
    assert_eq!(maya["name"], "Maya Chen");
    assert!(maya["meetings"].as_array().unwrap().len() >= 5);

    let bad = cli(&root, &["get", "latest", "--include", "audio"]);
    assert_eq!(bad.status.code(), Some(64));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("Unknown --include value(s): audio."));
    let path = stdout(&cli(&root, &["path"]));
    assert_eq!(path.trim(), root.display().to_string());

    assert_eq!(
        before,
        snapshot(&root),
        "the CLI must never write into meetings/"
    );
}

#[test]
fn brief_names_cli_commands_where_get_briefing_names_tools() {
    let (_dir, root) = seeded();
    let paths = LibraryPaths::new(&root);
    access::set_meetings_access(&paths, true).unwrap();
    access::set_screen_access(&paths, Some(access::ScreenScope::RecentWeek)).unwrap();
    lokalbot_core::agent_notes::access::set_enabled(&paths, true).unwrap();
    save_notes(&paths);
    let brief = stdout(&cli(&root, &["brief"]));
    let tools = lokalbot_cli::mcp::Provider {
        session: lokalbot_cli::session::Session::open(paths).unwrap(),
        now: None,
    }
    .briefing();

    assert!(
        brief.contains(
            ". Commands: search, get, list, actions, people, and ask while the app runs.\n"
        ),
        "{brief}"
    );
    assert!(
        brief
            .contains("- Screen memory: on, the last 7 days. No lokalbot-cli command searches it.")
    );
    assert!(brief.contains("For more, run lokalbot-cli: search and get for what was said, list --include summary for several meetings' summaries at once,"));
    for tool in [
        "search_meetings",
        "get_meeting",
        "list_meetings",
        "get_action_items",
        "get_person",
        "ask_library",
        "search_screen",
        "get_timeline",
        "get_personal_context",
        "search_agent_notes",
    ] {
        assert!(!brief.contains(tool), "{tool} in {brief}");
    }
    assert!(brief.contains(
        "- Agent notes: on, 2 notes saved by the user's coding agents, searched by words. Command: search-notes."
    ));
    assert!(tools.contains("searched by words. Tool: search_agent_notes."));
    assert!(tools.contains(". Tools: search_meetings, get_meeting, list_meetings,"));
    assert!(tools.contains(
        "list_meetings with include \"summary\" for several meetings' summaries at once"
    ));

    let brief_lines: Vec<&str> = brief.trim_end().lines().collect();
    let tool_lines: Vec<&str> = tools.lines().collect();
    assert_eq!(brief_lines.len(), tool_lines.len());
    let differing: Vec<&str> = brief_lines
        .iter()
        .zip(&tool_lines)
        .filter(|(a, b)| a != b)
        .map(|(a, _)| *a)
        .collect();
    assert_eq!(differing.len(), 4, "{differing:#?}");
    assert!(differing[0].starts_with("- Meetings: on."));
    assert!(differing[1].starts_with("- Screen memory: on,"));
    assert!(differing[2].starts_with("- Agent notes: on,"));
    assert!(differing[3].starts_with("For more"));
}

fn save_notes(paths: &LibraryPaths) {
    use lokalbot_core::agent_notes::{AgentNote, NoteScan, store};
    use lokalbot_core::coding_agents::CodingAgentKind::{ClaudeCode, Codex};
    let release = AgentNote {
        id: "c0ffee000001".into(),
        agent: ClaudeCode,
        title: "Release runbook".into(),
        summary: Some("Per-release lessons".into()),
        category: Some("project".into()),
        working_directory: Some("/Users/me/GitHub/app".into()),
        path: "/Users/me/.claude/projects/-Users-me-GitHub-app/memory/release.md".into(),
        modified_at: chrono::DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
        text: "Tag the release by SHA, never by branch name.".into(),
    };
    let build = AgentNote {
        id: "c0ffee000002".into(),
        agent: Codex,
        title: "Build recipe".into(),
        summary: None,
        category: None,
        working_directory: None,
        path: "/Users/me/.codex/memories/MEMORY.md".into(),
        modified_at: chrono::DateTime::from_timestamp(1_800_000_100, 0).unwrap(),
        text: "Run xcodebuild with a derived data path outside Documents.".into(),
    };
    let scan = NoteScan {
        notes: vec![release, build],
        ..Default::default()
    };
    store::apply(paths.root(), &scan, &[ClaudeCode, Codex]).unwrap();
}

#[test]
fn search_notes_needs_its_own_grant_then_saved_notes() {
    let (_dir, root) = seeded();
    let paths = LibraryPaths::new(&root);
    access::set_meetings_access(&paths, true).unwrap();
    access::set_screen_access(&paths, Some(access::ScreenScope::RetainedHistory)).unwrap();
    lokalbot_core::files::access::set_enabled(&paths, true).unwrap();
    let stderr = |output: &Output| String::from_utf8_lossy(&output.stderr).into_owned();

    let refused = cli(&root, &["search-notes", "release"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(
        stderr(&refused)
            .starts_with("Error: [agent_notes_access_disabled] Agent-notes access is off."),
        "{}",
        stderr(&refused)
    );
    assert!(stdout(&cli(&root, &["brief"])).contains("- Agent notes: off."));

    lokalbot_core::agent_notes::access::set_enabled(&paths, true).unwrap();
    let empty = cli(&root, &["search-notes", "release"]);
    assert_eq!(empty.status.code(), Some(1));
    assert!(
        stderr(&empty).starts_with("Error: [agent_notes_unavailable] "),
        "{}",
        stderr(&empty)
    );
    assert!(
        !lokalbot_core::agent_notes::database_path(&root).exists(),
        "searching never creates the saved copy"
    );
    assert!(
        stdout(&cli(&root, &["brief"]))
            .contains("- Agent notes: on, but Read coding agent notes is off")
    );

    save_notes(&paths);
    let saved = std::fs::read(lokalbot_core::agent_notes::database_path(&root)).unwrap();
    let found = cli(&root, &["search-notes", "release"]);
    assert!(found.status.success(), "{}", stderr(&found));
    let report: serde_json::Value = serde_json::from_str(&stdout(&found)).unwrap();
    assert_eq!(report["matched_by"], "words");
    assert_eq!(report["query"], "release");
    assert!(
        report["note"]
            .as_str()
            .unwrap()
            .contains("not a verified fact")
    );
    let results = report["results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["id"], "c0ffee000001");
    assert_eq!(results[0]["agent"], "claude-code");
    assert_eq!(results[0]["title"], "Release runbook");
    assert_eq!(results[0]["type"], "project");
    assert_eq!(results[0]["project"], "/Users/me/GitHub/app");
    assert_eq!(
        results[0]["text"],
        "Tag the release by SHA, never by branch name."
    );
    assert!(
        results[0]["excerpt"]
            .as_str()
            .unwrap()
            .contains("«release»")
    );

    let table = stdout(&cli(
        &root,
        &[
            "search-notes",
            "xcodebuild",
            "--agent",
            "codex",
            "--limit",
            "5",
            "--table",
        ],
    ));
    assert!(
        table.starts_with("codex\t2027-01-15\tBuild recipe\n"),
        "{table}"
    );
    assert!(table.contains("/Users/me/.codex/memories/MEMORY.md"));
    let other_agent = cli(
        &root,
        &["search-notes", "xcodebuild", "--agent", "claude-code"],
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&stdout(&other_agent)).unwrap()["results"],
        serde_json::json!([])
    );

    for arguments in [
        &["search-notes", "release", "--agent", "cursor"][..],
        &["search-notes", "release", "--limit", "31"][..],
        &["search-notes", " "][..],
    ] {
        let invalid = cli(&root, arguments);
        assert_eq!(invalid.status.code(), Some(64), "{arguments:?}");
    }
    assert_eq!(
        std::fs::read(lokalbot_core::agent_notes::database_path(&root)).unwrap(),
        saved,
        "a search never changes the saved notes"
    );
}

#[test]
fn mcp_search_agent_notes_is_refused_without_its_grant() {
    let (_dir, root) = seeded();
    let paths = LibraryPaths::new(&root);
    access::set_meetings_access(&paths, true).unwrap();
    lokalbot_core::files::access::set_enabled(&paths, true).unwrap();
    save_notes(&paths);
    let tools = lokalbot_cli::mcp::Provider {
        session: lokalbot_cli::session::Session::open(paths.clone()).unwrap(),
        now: None,
    };
    let listed = lokalbot_cli::mcp::tools();
    assert_eq!(listed.last().unwrap()["name"], "search_agent_notes");
    assert_eq!(
        listed.last().unwrap()["inputSchema"]["properties"]["agent"]["enum"],
        serde_json::json!(["claude-code", "codex"])
    );

    let search = |arguments: serde_json::Value| tools.call("search_agent_notes", &arguments);
    let refused = search(serde_json::json!({"query": "release"}));
    assert!(refused.is_error);
    assert!(
        refused.text.starts_with("[agent_notes_access_disabled] "),
        "{}",
        refused.text
    );
    assert!(tools.briefing().contains("- Agent notes: off."));

    lokalbot_core::agent_notes::access::set_enabled(&paths, true).unwrap();
    let found = search(serde_json::json!({"query": "release"}));
    assert!(!found.is_error, "{}", found.text);
    assert!(found.text.contains("Release runbook"));
    assert!(found.text.contains("\"matched_by\" : \"words\""));
    assert!(
        tools
            .briefing()
            .contains("- Agent notes: on, 2 notes saved by the user's coding agents")
    );
    for (arguments, message) in [
        (
            serde_json::json!({"query": "release", "agent": 3}),
            "[invalid_arguments] \"agent\" must be one of claude-code, codex.",
        ),
        (
            serde_json::json!({"query": "release", "agent": "cursor"}),
            "[invalid_arguments] \"agent\" must be one of claude-code, codex.",
        ),
        (
            serde_json::json!({"query": "release", "limit": "many"}),
            "[invalid_arguments] \"limit\" must be an integer between 1 and 30.",
        ),
        (
            serde_json::json!({"limit": 3}),
            "[invalid_arguments] search_agent_notes requires a \"query\" string.",
        ),
    ] {
        let invalid = search(arguments);
        assert!(invalid.is_error);
        assert_eq!(invalid.text, message);
    }

    assert!(lokalbot_core::agent_notes::store::delete_all(&root));
    let unavailable = search(serde_json::json!({"query": "release"}));
    assert!(
        unavailable.text.starts_with("[agent_notes_unavailable] "),
        "{}",
        unavailable.text
    );
}

#[test]
fn list_flags_say_which_files_a_meeting_has() {
    let (_dir, root) = seeded();
    let paths = LibraryPaths::new(&root);
    access::set_meetings_access(&paths, true).unwrap();
    let session = lokalbot_cli::session::Session::open(paths).unwrap();
    let mut meetings = session.meetings().unwrap();
    meetings.truncate(lokalbot_cli::session::DEFAULT_SUMMARY_LIST_COUNT);
    let has = |index: usize, name: &str| session.folder(&meetings[index]).join(name).is_file();
    let complete: Vec<usize> = (0..meetings.len())
        .filter(|&i| has(i, "summary.md") && has(i, "transcript.md"))
        .collect();
    assert!(complete.len() >= 2, "the demo library has full meetings");
    std::fs::remove_file(session.folder(&meetings[complete[0]]).join("summary.md")).unwrap();
    std::fs::remove_file(session.folder(&meetings[complete[1]]).join("transcript.md")).unwrap();

    for include_summary in [false, true] {
        let rows: serde_json::Value = serde_json::from_str(&lokalbot_cli::session::list_json(
            &session,
            &meetings,
            include_summary,
        ))
        .unwrap();
        for (index, row) in rows.as_array().unwrap().iter().enumerate() {
            assert_eq!(row["has_summary"], has(index, "summary.md"), "{row}");
            assert_eq!(row["has_transcript"], has(index, "transcript.md"), "{row}");
        }
        assert_eq!(rows[complete[0]]["has_summary"], false);
        assert_eq!(rows[complete[1]]["has_transcript"], false);
    }
}

#[test]
fn list_includes_summaries_within_one_budget() {
    let (_dir, root) = seeded();
    access::set_meetings_access(&LibraryPaths::new(&root), true).unwrap();

    let rows: serde_json::Value =
        serde_json::from_str(&stdout(&cli(&root, &["list", "--include", "summary"]))).unwrap();
    let rows = rows.as_array().unwrap();
    assert_eq!(
        rows.len(),
        lokalbot_cli::session::DEFAULT_SUMMARY_LIST_COUNT,
        "summaries default to ten meetings"
    );
    let mut total = 0;
    for row in rows {
        assert_eq!(
            row["summary"].is_string(),
            row["has_summary"] == true,
            "{row}"
        );
        total += row["summary"].as_str().map_or(0, |s| s.chars().count());
    }
    assert!(total > 0 && total <= lokalbot_cli::session::LIST_SUMMARY_BUDGET);
    let first = &rows[0];
    assert_eq!(first["id"], "55555555");
    assert!(first["summary"].as_str().unwrap().contains("## TL;DR"));
    assert!(first.get("summary_truncated").is_none());
    let one: serde_json::Value = serde_json::from_str(&stdout(&cli(
        &root,
        &[
            "get",
            "55555555",
            "--include",
            "summary",
            "--format",
            "json",
        ],
    )))
    .unwrap();
    assert_eq!(one["summary"].as_str().unwrap().trim(), first["summary"]);

    let plain: serde_json::Value =
        serde_json::from_str(&stdout(&cli(&root, &["list", "--limit", "3"]))).unwrap();
    assert!(
        plain
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r.get("summary").is_none())
    );
    let all: serde_json::Value = serde_json::from_str(&stdout(&cli(
        &root,
        &["list", "--include", "metadata,summary", "--limit", "50"],
    )))
    .unwrap();
    assert_eq!(all.as_array().unwrap().len(), 17);

    let table = stdout(&cli(
        &root,
        &["list", "--limit", "2", "--include", "summary", "--table"],
    ));
    assert!(table.starts_with("ID        Date"), "{table}");
    assert!(
        table.contains("\n\n── 55555555 · Holiday shoot planning\n"),
        "{table}"
    );

    let transcripts = cli(&root, &["list", "--include", "summary,transcript"]);
    assert_eq!(transcripts.status.code(), Some(64));
    assert!(String::from_utf8_lossy(&transcripts.stderr).contains(
        "list doesn't include transcripts. Read one meeting's with `get <id> --include transcript`."
    ));
    let unknown = cli(&root, &["list", "--include", "audio"]);
    assert!(
        String::from_utf8_lossy(&unknown.stderr)
            .contains("Unknown --include value(s): audio. list takes summary.")
    );
    let over = cli(&root, &["list", "--include", "summary", "--limit", "51"]);
    assert_eq!(over.status.code(), Some(64));
    assert!(
        String::from_utf8_lossy(&over.stderr)
            .contains("--limit must be between 1 and 50 with --include summary.")
    );
    assert!(cli(&root, &["list", "--limit", "51"]).status.success());
}

#[test]
fn mcp_get_meeting_refuses_include_values_it_does_not_know() {
    let (_dir, root) = seeded();
    let paths = LibraryPaths::new(&root);
    access::set_meetings_access(&paths, true).unwrap();
    let tools = lokalbot_cli::mcp::Provider {
        session: lokalbot_cli::session::Session::open(paths).unwrap(),
        now: None,
    };
    let get = |include: &str| {
        tools.call(
            "get_meeting",
            &serde_json::json!({"id": "latest", "include": include}),
        )
    };
    let refused = get("summary, Transcripts,notes");
    assert!(refused.is_error);
    assert_eq!(
        refused.text,
        "[invalid_arguments] Unknown include value(s): notes, transcripts. get_meeting takes \"metadata\", \"summary\" and \"transcript\"."
    );
    let known = get("Summary, transcript");
    assert!(!known.is_error, "{}", known.text);
    assert!(!known.text.is_empty());
}

fn crowded_day(burst: u32) -> (tempfile::TempDir, lokalbot_cli::mcp::Provider, f64) {
    use chrono::TimeZone as _;
    let (dir, root) = seeded();
    let paths = LibraryPaths::new(&root);
    access::set_screen_access(&paths, Some(access::ScreenScope::RetainedHistory)).unwrap();
    let noon = chrono::Local
        .with_ymd_and_hms(2026, 5, 27, 12, 0, 0)
        .unwrap()
        .timestamp() as f64;
    let database = root.join("lokalbotv3.sqlite");
    let _ = std::fs::remove_file(&database);
    let connection = rusqlite::Connection::open(&database).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE activity_blocks (id INTEGER PRIMARY KEY, app TEXT, title TEXT, start REAL, end REAL);
             CREATE TABLE screenshots (id INTEGER PRIMARY KEY, ts REAL, path TEXT, app TEXT, window_title TEXT,
                 capture_trigger TEXT, source_url TEXT, document_name TEXT, meeting_id TEXT, privacy_redactions INTEGER);",
        )
        .unwrap();
    for block in 0..60 {
        let start = noon + 0.5 + f64::from(block) * 120.0;
        connection
            .execute(
                "INSERT INTO activity_blocks (app, title, start, end) VALUES ('Safari', ?1, ?2, ?3)",
                rusqlite::params![format!("Izvještaj {block}"), start, start + 120.0],
            )
            .unwrap();
    }
    let mut shots: Vec<f64> = (0..300)
        .map(|shot| noon + f64::from(shot) * 24.25)
        .collect();
    shots.extend((0..burst).map(|shot| noon + 7_300.0 + f64::from(shot) * 0.6 / f64::from(burst)));
    for at in shots {
        connection
            .execute(
                "INSERT INTO screenshots (ts, path, app, window_title, capture_trigger, source_url, document_name, meeting_id, privacy_redactions)
                 VALUES (?1, 'secret.enc', 'Safari', 'Izvještaj', 'interval', 'https://example.com/a/b', '', '', 0)",
                [at],
            )
            .unwrap();
    }
    let tools = lokalbot_cli::mcp::Provider {
        session: lokalbot_cli::session::Session::open(paths).unwrap(),
        now: None,
    };
    (dir, tools, noon)
}

#[test]
fn timeline_pages_return_every_item_once_within_the_budget() {
    let (_dir, tools, _) = crowded_day(12);
    for (limit, max_characters) in [(500, 10_000), (7, 200_000), (5, 5_000)] {
        let mut after: Option<String> = None;
        let (mut shots, mut seconds, mut pages) = (Vec::new(), 0.0, 0);
        loop {
            let mut arguments = serde_json::json!({
                "day": "2026-05-27", "limit": limit, "max_characters": max_characters
            });
            if let Some(after) = &after {
                arguments["after"] = after.as_str().into();
            }
            let result = tools.call("get_timeline", &arguments);
            assert!(!result.is_error, "{}", result.text);
            assert!(result.text.chars().count() <= max_characters);
            let page: serde_json::Value = serde_json::from_str(&result.text).unwrap();
            shots.extend(
                page["screenshots"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|shot| shot["snapshot_id"].as_i64().unwrap()),
            );
            seconds += page["activity"]
                .as_array()
                .unwrap()
                .iter()
                .map(|block| block["duration_seconds"].as_f64().unwrap())
                .sum::<f64>();
            pages += 1;
            let next = page["next_after"].as_str().map(str::to_string);
            assert!(next.is_none() || next > after, "a page must move forward");
            assert!(pages < 500);
            after = next;
            if after.is_none() {
                break;
            }
        }
        assert!(pages > 1);
        assert_eq!(shots, (1..=312).collect::<Vec<i64>>());
        assert!((seconds - 7_200.0).abs() < 0.01, "{seconds}");
    }
}

#[test]
fn a_second_with_more_captures_than_the_limit_loses_none() {
    let (_dir, tools, noon) = crowded_day(600);
    let start = lokalbot_cli::session::epoch(noon + 7_300.0);
    let page = tools.call(
        "get_timeline",
        &serde_json::json!({
            "day": "2026-05-27", "limit": 500, "after": lokalbot_cli::session::iso8601(start)
        }),
    );
    let page: serde_json::Value = serde_json::from_str(&page.text).unwrap();
    assert_eq!(page["screenshots"].as_array().unwrap().len(), 600);
    assert_eq!(
        page["next_after"],
        lokalbot_cli::session::iso8601(start + chrono::Duration::seconds(1))
    );
}

#[test]
fn a_timeline_that_fits_comes_whole_and_the_default_page_is_bounded() {
    let (_dir, tools, noon) = crowded_day(12);
    let call = |arguments: serde_json::Value| tools.call("get_timeline", &arguments);

    let bounded = call(serde_json::json!({"day": "2026-05-27"}));
    assert!(bounded.text.chars().count() <= 40_000);
    assert!(bounded.text.contains("\"next_after\""));

    let late = lokalbot_cli::session::iso8601(lokalbot_cli::session::epoch(noon + 7_000.0));
    let whole = call(serde_json::json!({"day": "2026-05-27", "after": late}));
    assert!(!whole.text.contains("next_after"), "{}", whole.text);
    assert!(!whole.text.contains("truncated"));

    let refused = call(serde_json::json!({"max_characters": 0}));
    assert!(refused.text.starts_with("[invalid_arguments]"));
}

#[test]
fn mcp_round_trip() {
    let (_dir, root) = seeded();
    access::set_meetings_access(&LibraryPaths::new(&root), true).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_lokalbot-cli"))
        .arg("mcp")
        .env("LOKALBOT_STORAGE_ROOT", &root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let requests = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2099-01-01"}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"search_meetings","arguments":{"query":"captioned","limit":3}}}"#,
        r#"{"jsonrpc":"2.0","id":"x","method":"tools/call","params":{"name":"get_timeline","arguments":{}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"list_meetings","arguments":{"limit":0}}}"#,
        "",
        r#"{"jsonrpc":"2.0","id":6,"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"list_meetings","arguments":{"include":"summary","limit":2}}}"#,
        r#"{"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"list_meetings","arguments":{"include":"transcript"}}}"#,
        r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"list_meetings","arguments":{"until":"1999-12-31"}}}"#,
        r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"list_meetings","arguments":{"until":"2999-12-31","limit":1}}}"#,
        r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"list_meetings","arguments":{"until":"last week"}}}"#,
    ];
    {
        let stdin = child.stdin.as_mut().unwrap();
        for request in requests {
            writeln!(stdin, "{request}").unwrap();
        }
    }
    let output = child.wait_with_output().unwrap();
    let lines: Vec<serde_json::Value> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(
        lines.len(),
        11,
        "notifications and blank lines get no reply"
    );
    assert_eq!(lines[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(lines[0]["result"]["serverInfo"]["name"], "lokalbot");
    let tools = lines[1]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 16);
    assert_eq!(tools[0]["name"], "get_briefing");
    assert_eq!(tools[13]["name"], "get_personal_context");
    assert_eq!(tools[14]["name"], "search_files");
    assert_eq!(tools[15]["name"], "search_agent_notes");
    assert_eq!(lines[2]["result"]["isError"], false);
    let hits: serde_json::Value =
        serde_json::from_str(lines[2]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(!hits.as_array().unwrap().is_empty());
    assert_eq!(lines[3]["id"], "x");
    assert_eq!(lines[3]["result"]["isError"], true);
    assert!(
        lines[3]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("[screen_access_disabled] ")
    );
    assert_eq!(
        lines[4]["result"]["content"][0]["text"],
        "[invalid_arguments] \"limit\" must be an integer between 1 and 1000."
    );
    assert_eq!(lines[5]["result"], serde_json::json!({}));
    let listed: serde_json::Value =
        serde_json::from_str(lines[6]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let listed = listed.as_array().unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed[0]["summary"].as_str().unwrap().contains("## TL;DR"));
    assert_eq!(
        lines[7]["result"]["content"][0]["text"],
        "[invalid_arguments] list_meetings doesn't include transcripts. Read one meeting's with get_meeting."
    );
    let text = |line: &serde_json::Value| line["result"]["content"][0]["text"].clone();
    let before_any: serde_json::Value =
        serde_json::from_str(text(&lines[8]).as_str().unwrap()).unwrap();
    assert_eq!(before_any, serde_json::json!([]));
    let before_then: serde_json::Value =
        serde_json::from_str(text(&lines[9]).as_str().unwrap()).unwrap();
    assert_eq!(before_then.as_array().unwrap().len(), 1);
    assert_eq!(
        text(&lines[10]),
        "[invalid_arguments] \"until\" must be a real local calendar day formatted YYYY-MM-DD, got \"last week\"."
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("lokalbot-cli mcp: serving on stdio"));
}

fn settings_source() -> String {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../lokalbot-app/src/pages/settings");
    let mut source = String::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        source.push_str(&std::fs::read_to_string(entry.path()).unwrap());
    }
    source
}

#[test]
fn the_briefing_shows_a_timeline_of_reviews_under_both_grants() {
    use lokalbot_core::dream::{DreamReport, day_key, rollup};

    let (_dir, root) = seeded();
    let today = chrono::Local::now().date_naive();
    let store = lokalbot_core::dream::DreamStore::new(&root);
    let yesterday = today - chrono::Duration::days(1);
    let mut report = DreamReport::new(
        day_key(yesterday),
        chrono::Utc::now(),
        "Yesterday went well. It really did. Third sentence.".into(),
    );
    report.evidence_provenance = Some(lokalbot_core::evidence::Provenance {
        revision: store.evidence_revision().unwrap(),
        ..Default::default()
    });
    store.save_report(&report).unwrap();
    let older = today - chrono::Duration::days(21);
    let week = rollup::week_containing(older);
    report.day = week.first_day.clone();
    store.save_report(&report).unwrap();
    let reviews = rollup::reviews(&root);
    let inside = rollup::reviews_in(&week.first_day, &week.last_day, &reviews);
    rollup::write(
        &rollup::Rollup {
            kind: week.kind,
            key: week.key.clone(),
            first_day: week.first_day.clone(),
            last_day: week.last_day.clone(),
            line: "Shipped the beta.".into(),
            stamp: rollup::stamp(&inside),
            generated_at: chrono::Utc::now(),
        },
        &root,
    )
    .unwrap();

    let paths = LibraryPaths::new(&root);
    access::set_meetings_access(&paths, true).unwrap();
    assert!(!stdout(&cli(&root, &["brief"])).contains("## Recent days"));
    access::set_screen_access(&paths, Some(access::ScreenScope::RetainedHistory)).unwrap();
    let brief = stdout(&cli(&root, &["brief"]));
    assert!(
        brief.contains("## Recent days, then weeks and months"),
        "{brief}"
    );
    assert!(
        brief.contains("Yesterday went well. It really did."),
        "{brief}"
    );
    assert!(!brief.contains("Third sentence"), "{brief}");
    assert!(
        brief.contains(&format!("{}: Shipped the beta.", week.label)),
        "{brief}"
    );

    report.generated_at = chrono::Utc::now() + chrono::Duration::hours(1);
    store.save_report(&report).unwrap();
    assert!(!stdout(&cli(&root, &["brief"])).contains("Shipped the beta"));
}

#[test]
fn agent_text_names_only_settings_this_app_has() {
    let (_dir, root) = seeded();
    let mut texts = vec![
        stdout(&cli(&root, &["brief"])),
        String::from_utf8_lossy(&cli(&root, &["personal-context", "--task", "Plan a trip"]).stderr)
            .into_owned(),
        stdout(&cli(&root, &["--help"])),
        stdout(&cli(&root, &["personal-context", "--help"])),
        String::from_utf8_lossy(&cli(&root, &["search-notes", "release"]).stderr).into_owned(),
        stdout(&cli(&root, &["search-notes", "--help"])),
        lokalbot_cli::notes::DISABLED_MESSAGE.to_string(),
        lokalbot_cli::notes::UNAVAILABLE_MESSAGE.to_string(),
        lokalbot_cli::mcp::INSTRUCTIONS.to_string(),
        lokalbot_cli::personal::UNAVAILABLE_MESSAGE.to_string(),
        access::MEETINGS_DISABLED_MESSAGE.to_string(),
        access::SCREEN_DISABLED_MESSAGE.to_string(),
        access::SETTINGS_CONTROL_DISABLED_MESSAGE.to_string(),
    ];
    texts.extend(
        lokalbot_cli::mcp::tools()
            .iter()
            .map(|tool| tool["description"].as_str().unwrap().to_string()),
    );
    let control = LibraryPaths::new(&root).control_dir();
    std::fs::create_dir_all(&control).unwrap();
    std::fs::write(control.join(access::PERSONAL_MARKER), b"").unwrap();
    texts.push(stdout(&cli(&root, &["brief"])));

    let settings = settings_source();
    for text in &texts {
        for (at, marker) in text.match_indices("Settings → ") {
            let rest = &text[at + marker.len()..];
            let end = rest
                .find(" → ")
                .unwrap_or_else(|| rest.find(['.', '\n']).unwrap_or(rest.len()));
            let page = &rest[..end];
            assert!(
                settings.contains(&format!("=> \"{page}\"")),
                "no Settings page {page:?}, named in {text}"
            );
            let toggle = rest[end..]
                .strip_prefix(" → \"")
                .and_then(|label| label.split_once('"'))
                .map(|(label, _)| label);
            if let Some(toggle) = toggle {
                assert!(
                    settings.contains(&format!("tr(\"{toggle}\")")),
                    "no setting {toggle:?}, named in {text}"
                );
            }
        }
    }
}

#[test]
fn version_exits_without_touching_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    for flag in ["--version", "-V"] {
        let output = cli(&root, &[flag]);
        assert_eq!(output.status.code(), Some(0));
        assert_eq!(
            stdout(&output),
            format!("lokalbot-cli {}\n", env!("CARGO_PKG_VERSION"))
        );
    }
    assert!(!root.exists());
}

#[test]
fn reads_the_macos_fixture() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../LokalBotTests/Fixtures/upgrade/0.10.9/library");
    if !fixture.is_dir() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    copy_dir(&fixture, &root);
    access::set_meetings_access(&LibraryPaths::new(&root), true).unwrap();
    let list: serde_json::Value = serde_json::from_str(&stdout(&cli(&root, &["list"]))).unwrap();
    assert!(list.as_array().unwrap().len() >= 10);
    let hits: serde_json::Value =
        serde_json::from_str(&stdout(&cli(&root, &["search", "Redis"]))).unwrap();
    assert!(!hits.as_array().unwrap().is_empty());
    let get = stdout(&cli(&root, &["get", "44444444", "--include", "summary"]));
    assert!(get.contains("## Summary"));
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[cfg(unix)]
struct FakeApp {
    requests: std::sync::mpsc::Receiver<Value>,
    _dir: tempfile::TempDir,
    root: PathBuf,
}

#[cfg(unix)]
fn fake_app(replies: Vec<Value>) -> FakeApp {
    use std::io::{BufRead as _, BufReader, Write as _};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let paths = LibraryPaths::new(&root);
    std::fs::create_dir_all(&root).unwrap();
    access::set_settings_control(&paths, true).unwrap();
    let endpoint = lokalbot_core::control::socket::endpoint(&root).unwrap();
    let _ = std::fs::remove_file(&endpoint);
    let listener = std::os::unix::net::UnixListener::bind(&endpoint).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for reply in replies {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let _ = tx.send(serde_json::from_str::<Value>(&line).unwrap());
            let mut writer = &stream;
            writer.write_all(format!("{reply}\n").as_bytes()).unwrap();
        }
        let _ = std::fs::remove_file(&endpoint);
    });
    FakeApp {
        requests: rx,
        _dir: dir,
        root,
    }
}

#[cfg(unix)]
fn processing(state: &str) -> Value {
    serde_json::json!({"protocol": 1, "result": {
        "id": "fb709013",
        "title": "Pricing review",
        "state": state,
    }})
}

#[cfg(unix)]
#[test]
fn reprocess_asks_the_app_to_summarize_again() {
    let app = fake_app(vec![processing("queued")]);
    let output = cli(&app.root, &["reprocess", "fb709013"]);
    assert!(output.status.success(), "{output:?}");
    let reply: Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(reply["state"], "queued");
    let sent = app.requests.recv().unwrap();
    assert_eq!(sent["method"], "meetings.reprocess");
    assert_eq!(sent["params"]["id"], "fb709013");
    assert_eq!(sent["params"]["transcribe"], false);
    assert_eq!(sent["params"]["summarize"], true);

    let app = fake_app(vec![processing("queued")]);
    let output = cli(
        &app.root,
        &["reprocess", "latest", "--transcribe", "--no-summary"],
    );
    assert!(output.status.success(), "{output:?}");
    let sent = app.requests.recv().unwrap();
    assert_eq!(sent["params"]["transcribe"], true);
    assert_eq!(sent["params"]["summarize"], false);
}

#[cfg(unix)]
#[test]
fn reprocess_wait_follows_the_work_until_it_settles() {
    for (states, code) in [
        (vec!["summarizing", "idle"], 0),
        (vec!["failed"], 1),
        (vec!["waitingForModels"], 3),
    ] {
        let mut replies = vec![processing("queued")];
        replies.extend(states.iter().map(|state| processing(state)));
        let app = fake_app(replies);
        let output = cli(&app.root, &["reprocess", "fb709013", "--wait", "60"]);
        assert_eq!(output.status.code(), Some(code), "{states:?}: {output:?}");
        let reply: Value = serde_json::from_str(&stdout(&output)).unwrap();
        assert_eq!(reply["state"], *states.last().unwrap());
        assert_eq!(app.requests.recv().unwrap()["method"], "meetings.reprocess");
        for _ in &states {
            let poll = app.requests.recv().unwrap();
            assert_eq!(poll["method"], "meetings.processing");
            assert_eq!(poll["params"]["id"], "fb709013");
        }
    }
}

#[test]
fn reprocess_checks_its_flags_before_asking_the_app() {
    let dir = tempfile::tempdir().unwrap();
    let no_summary = cli(dir.path(), &["reprocess", "fb709013", "--no-summary"]);
    assert_eq!(no_summary.status.code(), Some(2), "{no_summary:?}");
    let wait = cli(dir.path(), &["reprocess", "fb709013", "--wait", "0"]);
    assert!(!wait.status.success(), "{wait:?}");
    assert!(
        String::from_utf8_lossy(&wait.stderr).contains("--wait must be positive"),
        "{wait:?}"
    );
}

#[cfg(unix)]
fn waiting_request(state: &str) -> Value {
    serde_json::json!({
        "id": "ID-1",
        "state": state,
        "caller": "test",
        "changes": [],
    })
}

#[cfg(unix)]
fn needs_approval() -> Value {
    serde_json::json!({"protocol": 1, "error": {
        "code": "needs_approval",
        "message": "It needs the person's approval.",
        "details": waiting_request("pending"),
    }})
}

#[cfg(unix)]
#[test]
fn requests_that_need_the_person_exit_by_their_state() {
    let app = fake_app(vec![needs_approval()]);
    let output = cli(&app.root, &["config", "set", "trackingEnabled=true"]);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let reply: Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(reply["error"], "needs_approval");
    assert_eq!(reply["details"]["id"], "ID-1");
    let sent = app.requests.recv().unwrap();
    assert_eq!(sent["method"], "settings.set");
    assert_eq!(sent["params"]["changes"]["trackingEnabled"], true);

    for (state, code) in [("approved", 0), ("denied", 4), ("expired", 5)] {
        let app = fake_app(vec![
            needs_approval(),
            serde_json::json!({"protocol": 1, "result": waiting_request("pending")}),
            serde_json::json!({"protocol": 1, "result": waiting_request(state)}),
        ]);
        let output = cli(
            &app.root,
            &["config", "set", "trackingEnabled=true", "--wait", "30"],
        );
        assert_eq!(output.status.code(), Some(code), "{state}: {output:?}");
        let reply: Value = serde_json::from_str(&stdout(&output)).unwrap();
        assert_eq!(reply["state"], state);
    }
}

#[cfg(unix)]
#[test]
fn api_keys_come_from_standard_input_and_never_print() {
    use std::io::Write as _;
    let app = fake_app(vec![needs_approval()]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_lokalbot-cli"))
        .args(["secret", "set", "openai-compatible"])
        .env("LOKALBOT_STORAGE_ROOT", &app.root)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"sk-a-very-secret-key\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let sent = app.requests.recv().unwrap();
    assert_eq!(sent["method"], "secret.set");
    assert_eq!(sent["params"]["value"], "sk-a-very-secret-key");
    assert!(!stdout(&output).contains("sk-a-very-secret-key"));
    assert!(!String::from_utf8_lossy(&output.stderr).contains("sk-a-very-secret-key"));

    let app = fake_app(vec![]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_lokalbot-cli"))
        .args(["secret", "set", "openai-compatible"])
        .env("LOKALBOT_STORAGE_ROOT", &app.root)
        .stdin(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"line one\nline two\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(64), "{output:?}");
}

#[cfg(unix)]
#[test]
fn errors_from_the_app_print_their_code() {
    let app = fake_app(vec![serde_json::json!({"protocol": 1, "error": {
        "code": "app_outdated",
        "message": "Restart LokalBot.",
    }})]);
    let output = cli(&app.root, &["status", "--no-launch"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Error: [app_outdated] Restart LokalBot.")
    );

    let (_dir, root) = seeded();
    let output = cli(&root, &["status", "--no-launch"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("[settings_access_disabled]"),
        "{output:?}"
    );
}

#[cfg(unix)]
#[test]
fn setup_start_can_ask_to_search_files() {
    use lokalbot_core::control::setup::{self, Grant, SetupRequest};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let paths = LibraryPaths::new(&root);
    let control = paths.control_dir();
    std::fs::create_dir_all(&root).unwrap();
    let lock = std::fs::File::create(paths.instance_lock()).unwrap();
    lock.lock().unwrap();
    let output = cli(&root, &["setup", "start", "--files"]);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let request: SetupRequest = setup::read(&setup::request_path(&control)).unwrap();
    assert_eq!(request.grants, [Grant::Settings, Grant::Files]);
    assert!(!lokalbot_core::files::access::is_enabled(&paths));
    assert!(!access::settings_control_enabled(&paths));

    access::set_settings_control(&paths, true).unwrap();
    lokalbot_core::files::access::set_enabled(&paths, true).unwrap();
    std::fs::remove_file(setup::request_path(&control)).unwrap();
    let output = cli(&root, &["setup", "start", "--files"]);
    assert!(output.status.success(), "{output:?}");
    let reply: Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(reply["alreadyAllowed"], true);
    assert!(!setup::request_path(&control).exists());
}

#[cfg(unix)]
#[test]
fn setup_start_waits_for_the_answer_in_the_control_folder() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let paths = LibraryPaths::new(&root);
    let control = paths.control_dir();
    std::fs::create_dir_all(&root).unwrap();
    let lock = std::fs::File::create(paths.instance_lock()).unwrap();
    lock.lock().unwrap();
    let output = cli(&root, &["setup", "start", "--screen-memory"]);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let reply: Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(reply["state"], "pending");
    let request: lokalbot_core::control::setup::SetupRequest =
        lokalbot_core::control::setup::read(&lokalbot_core::control::setup::request_path(&control))
            .unwrap();
    assert!(request.is_live(chrono::Utc::now()));
    assert_eq!(
        request.grants,
        [
            lokalbot_core::control::setup::Grant::Settings,
            lokalbot_core::control::setup::Grant::ScreenMemory
        ]
    );
    assert!(!access::settings_control_enabled(&paths));
    assert!(access::screen_access_scope(&paths).is_none());
}
