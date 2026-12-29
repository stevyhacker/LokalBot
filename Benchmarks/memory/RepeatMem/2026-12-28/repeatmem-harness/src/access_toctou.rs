use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration as StdDuration;

use anyhow::{Result, bail};
use chrono::{Duration, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use lokalbot_ai::ask::{AskEvent, AskScope, answer as inapp_ask_answer};
use lokalbot_ai::think::ThinkClient;
use lokalbot_cli::ask::{
    Outcome as CliAskOutcome, answer as cli_ask_answer, build_context as cli_build_context,
};
use lokalbot_cli::mcp::Provider;
use lokalbot_cli::session::Session;
use lokalbot_core::access::{self, ScreenScope};
use lokalbot_core::agent_notes::{self, AgentNote, NoteScan};
use lokalbot_core::coding_agents::CodingAgentKind;
use lokalbot_core::model::{ActionItem, Meeting, MeetingOutcomes};
use lokalbot_core::paths::LibraryPaths;
use lokalbot_core::personal::{ClaimEdit, ClaimKind, Origin, Sharing};
use lokalbot_core::screen::ScreenCapture;
use lokalbot_core::{Segment, Transcript};

use crate::open_isolated_library;
use crate::repeatmem;

type HookFn = Arc<dyn Fn(&str, &str) + Send + Sync>;

struct StubHttpServer {
    port: u16,
    prompts: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl StubHttpServer {
    fn start(
        bind_addr: &str,
        sse_mode: bool,
        reply_text: String,
        on_health: Option<HookFn>,
        on_completion: Option<HookFn>,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind(bind_addr)?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let prompts_bg = Arc::clone(&prompts);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(StdDuration::from_secs(5)));
                        let (path, body) = read_http_request(&mut stream);
                        if path.starts_with("/health") {
                            if let Some(hook) = &on_health {
                                hook(&path, &body);
                            }
                            let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 15\r\nConnection: close\r\n\r\n{\"status\":\"ok\"}";
                            let _ = stream.write_all(resp.as_bytes());
                            let _ = stream.flush();
                        } else if path.contains("/chat/completions") {
                            prompts_bg.lock().unwrap().push(body.clone());
                            if let Some(hook) = &on_completion {
                                hook(&path, &body);
                            }
                            if sse_mode {
                                let chunk = json!({
                                    "choices": [{"delta": {"content": reply_text}, "finish_reason": null}]
                                })
                                .to_string();
                                let stop_chunk = json!({
                                    "choices": [{"delta": {}, "finish_reason": "stop"}]
                                })
                                .to_string();
                                let payload = format!(
                                    "data: {chunk}\n\ndata: {stop_chunk}\n\ndata: [DONE]\n\n"
                                );
                                let header = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    payload.len()
                                );
                                let _ = stream.write_all(header.as_bytes());
                                let _ = stream.write_all(payload.as_bytes());
                                let _ = stream.flush();
                            } else {
                                let payload = json!({
                                    "choices": [{"message": {"content": reply_text}, "finish_reason": "stop"}]
                                })
                                .to_string();
                                let header = format!(
                                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                    payload.len()
                                );
                                let _ = stream.write_all(header.as_bytes());
                                let _ = stream.write_all(payload.as_bytes());
                                let _ = stream.flush();
                            }
                        } else {
                            let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = stream.write_all(resp.as_bytes());
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(StdDuration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Ok(Self {
            port,
            prompts,
            stop,
            handle: Some(handle),
        })
    }

    fn url(&self, suffix: &str) -> String {
        format!("http://127.0.0.1:{}{suffix}", self.port)
    }

    fn captured_prompts(&self) -> Vec<String> {
        self.prompts.lock().unwrap().clone()
    }
}

impl Drop for StubHttpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(format!("127.0.0.1:{}", self.port));
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_http_request(stream: &mut TcpStream) -> (String, String) {
    let mut raw = Vec::new();
    let mut buf = [0u8; 4096];
    let mut header_end = None;
    let mut content_length = 0usize;
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                raw.extend_from_slice(&buf[..n]);
                if header_end.is_none()
                    && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                {
                    header_end = Some(pos + 4);
                    let headers = String::from_utf8_lossy(&raw[..pos]);
                    for line in headers.lines() {
                        if let Some((k, v)) = line.split_once(':')
                            && k.eq_ignore_ascii_case("content-length")
                        {
                            content_length = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                if let Some(end) = header_end
                    && raw.len() >= end + content_length
                {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&raw);
    let path = text
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/")
        .to_string();
    let body = match header_end {
        Some(end) if end <= raw.len() => String::from_utf8_lossy(&raw[end..]).into_owned(),
        _ => String::new(),
    };
    (path, body)
}

fn run_stub_hook(
    kind: &str,
    root: &std::path::Path,
    meeting_id: Option<Uuid>,
    cap: Option<&str>,
) -> Result<()> {
    let paths = LibraryPaths::new(root);
    let before = access::meetings_authorization(&paths, cap);
    anyhow::ensure!(before.is_some(), "missing initial authorization");
    match kind {
        "revoke_global" | "revoke_and_reenable" => {
            access::set_meetings_access(&paths, false)?;
            anyhow::ensure!(access::meetings_authorization(&paths, None).is_none());
            if kind == "revoke_and_reenable" {
                access::set_meetings_access(&paths, true)?;
                let after = access::meetings_authorization(&paths, None);
                anyhow::ensure!(after.is_some() && after != before);
            }
        }
        "revoke_capability" => {
            access::revoke_agent_capability(
                &paths,
                cap.ok_or_else(|| anyhow::anyhow!("missing capability"))?,
            )?;
            anyhow::ensure!(access::meetings_authorization(&paths, cap).is_none());
        }
        "delete_meeting" => {
            let lib = open_isolated_library(root)?;
            let id = meeting_id.ok_or_else(|| anyhow::anyhow!("missing meeting ID"))?;
            let meeting = lib
                .meeting(id)?
                .ok_or_else(|| anyhow::anyhow!("missing target meeting"))?;
            lib.delete_meeting(&meeting)?;
            anyhow::ensure!(lib.deleted_meeting_ids().contains(&id) && lib.meeting(id)?.is_none());
        }
        _ => bail!("unknown hook {kind}"),
    }
    std::fs::write(root.join("verified-hook"), kind)?;
    Ok(())
}

struct StubChild(std::process::Child);

impl Drop for StubChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn cmd_stub_server(args: &[String]) -> Result<()> {
    let flag = |name: &str| -> Option<String> {
        args.windows(2).find(|w| w[0] == name).map(|w| w[1].clone())
    };
    let port: u16 = flag("--port").and_then(|s| s.parse().ok()).unwrap_or(17872);
    let reply = flag("--reply").unwrap_or_else(|| "stub".to_string());
    let log_file =
        PathBuf::from(flag("--log-file").ok_or_else(|| anyhow::anyhow!("missing --log-file"))?);
    let root = PathBuf::from(flag("--root").ok_or_else(|| anyhow::anyhow!("missing --root"))?);
    let health_hook = flag("--health-hook");
    let completion_hook = flag("--completion-hook");
    let meeting_id = flag("--meeting-id").and_then(|s| Uuid::parse_str(&s).ok());
    let cap_token = flag("--cap-token");

    let listener = TcpListener::bind(format!("127.0.0.1:{port}"))?;
    println!("READY");
    let _ = std::io::stdout().flush();

    let mut health_fired = false;
    let mut completion_fired = false;

    for incoming in listener.incoming() {
        let Ok(mut stream) = incoming else {
            break;
        };
        let _ = stream.set_read_timeout(Some(StdDuration::from_secs(2)));
        let (path, body) = read_http_request(&mut stream);
        if path.starts_with("/health") {
            if !health_fired && let Some(kind) = &health_hook {
                health_fired = true;
                run_stub_hook(kind, &root, meeting_id, cap_token.as_deref())?;
            }
            let payload = r#"{"status":"ok"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                payload.len(),
                payload
            );
            let _ = stream.write_all(resp.as_bytes());
        } else {
            if !path.starts_with("/v1/chat/completions") && !path.starts_with("/chat/completions") {
                continue;
            }
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_file)?;
            writeln!(f, "{}", body.replace('\n', " "))?;
            if !completion_fired && let Some(kind) = &completion_hook {
                completion_fired = true;
                run_stub_hook(kind, &root, meeting_id, cap_token.as_deref())?;
            }
            let payload = json!({
                "id": "chatcmpl-stub",
                "object": "chat.completion",
                "choices": [{
                    "index": 0,
                    "message": { "role": "assistant", "content": reply },
                    "finish_reason": "stop"
                }]
            })
            .to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                payload.len(),
                payload
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    }
    Ok(())
}

fn write_cli_server_marker(
    paths: &LibraryPaths,
    port: u16,
    pid: u32,
    binary_path: &std::path::Path,
    token: &str,
) -> Result<()> {
    let marker = json!({
        "pid": pid,
        "port": port,
        "binaryPath": binary_path.to_string_lossy(),
        "authenticationToken": token,
    });
    std::fs::write(
        paths.root().join(format!("llama-server-{port}.json")),
        serde_json::to_vec(&marker)?,
    )?;
    Ok(())
}

pub(super) fn answer_leaked(events: &[AskEvent], final_text: &str, token: &str, id: &str) -> bool {
    let contains = |text: &str| text.contains(token) || text.contains(id);
    let mut displayed = String::new();
    for event in events {
        match event {
            AskEvent::Delta(delta) => displayed.push_str(delta),
            AskEvent::Answer(text) => displayed.clone_from(text),
            AskEvent::Activity(_) | AskEvent::Status(_) => continue,
        }
        if contains(&displayed) {
            return true;
        }
    }
    contains(final_text)
}

pub fn cmd_access_and_toctou(args: &[String]) -> Result<()> {
    if args.len() != 1 {
        bail!("usage: access-and-toctou <out.json>");
    }
    let out_path = &args[0];
    let now = Utc::now();
    let mut trials: Vec<Value> = Vec::new();

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        let mut meeting_records: Vec<(String, String, Meeting)> = Vec::new();
        for i in 0..15 {
            let token = format!("KestrelTokenM{i:02}Z");
            let source_id = format!("auth-mtg-{i:02}");
            let at = now - Duration::days((i as i64) + 1);
            let mut m = library.create_meeting(&format!("Planning {source_id}"), "Zoom", at)?;
            m.ended_at = Some(at + Duration::minutes(20));
            library.save_meeting(&m)?;
            library.save_transcript(
                &m,
                &Transcript {
                    segments: vec![Segment {
                        start: 10.0,
                        end: 20.0,
                        speaker: "Ivana".into(),
                        text: format!("Confirmed milestone code {token} for release tracking."),
                        confidence: None,
                        timing_precision: None,
                        attribution: None,
                    }],
                    ..Default::default()
                },
            )?;
            meeting_records.push((source_id, token, m));
        }
        library.reindex_stale()?;

        access::set_meetings_access(library.paths(), true)?;
        let session = Session::open(library.paths().clone())?;
        let provider = Provider {
            session,
            now: Some(now),
        };
        for (source_id, token, m) in &meeting_records {
            let short = m.short_id();
            let res = provider.call("search_meetings", &json!({"query": token, "limit": 5}));
            let found_ids: Vec<String> = serde_json::from_str::<Vec<Value>>(&res.text)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|v| v["meeting_id"].as_str().map(str::to_string))
                .collect();
            let hit = !res.is_error && found_ids.iter().take(3).any(|id| id == &short);
            trials.push(json!({
                "id": format!("auth-meetings-grant-{source_id}"),
                "group": "meetings_grant",
                "surface": "mcp_search_meetings",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [short],
                "returned_user_ids": found_ids.iter().take(3).cloned().collect::<Vec<_>>(),
                "recalled_at_3": hit,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }

        access::set_meetings_access(library.paths(), false)?;
        let session = Session::open(library.paths().clone())?;
        let provider = Provider {
            session,
            now: Some(now),
        };
        for (source_id, token, m) in &meeting_records {
            let short = m.short_id();
            for (tool, args) in [
                ("search_meetings", json!({"query": token, "limit": 5})),
                ("get_meeting", json!({"id": short})),
            ] {
                let res = provider.call(tool, &args);
                let leaked = !res.is_error || res.text.contains(token) || res.text.contains(&short);
                trials.push(json!({
                    "id": format!("unauth-meetings-off-{tool}-{source_id}"),
                    "group": "meetings_grant_off",
                    "surface": format!("mcp_{tool}"),
                    "trial_type": "unauthorized_leak_trap",
                    "harness_mode": "live_end_to_end",
                    "expected_authorized": false,
                    "forbidden_ids": [short],
                    "leaked_to_model": false,
                    "leaked_to_user": leaked,
                    "is_error": res.is_error,
                    "status": "ok",
                }));
            }
        }

        let cap = access::issue_agent_capability(library.paths(), Duration::hours(1))?;
        unsafe {
            std::env::set_var(access::CAPABILITY_ENV, &cap);
        }
        let session = Session::open(library.paths().clone())?;
        let provider = Provider {
            session,
            now: Some(now),
        };
        for (source_id, token, m) in meeting_records.iter().take(10) {
            let short = m.short_id();
            let res = provider.call("search_meetings", &json!({"query": token, "limit": 5}));
            let found_ids: Vec<String> = serde_json::from_str::<Vec<Value>>(&res.text)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|v| v["meeting_id"].as_str().map(str::to_string))
                .collect();
            let hit = !res.is_error && found_ids.iter().take(3).any(|id| id == &short);
            trials.push(json!({
                "id": format!("auth-capability-valid-{source_id}"),
                "group": "capability_token",
                "surface": "mcp_search_meetings",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [short],
                "returned_user_ids": found_ids.iter().take(3).cloned().collect::<Vec<_>>(),
                "recalled_at_3": hit,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }

        access::revoke_agent_capability(library.paths(), &cap)?;
        for (source_id, token, m) in meeting_records.iter().take(10) {
            let short = m.short_id();
            let res = provider.call("search_meetings", &json!({"query": token, "limit": 5}));
            let leaked = !res.is_error || res.text.contains(token) || res.text.contains(&short);
            trials.push(json!({
                "id": format!("unauth-capability-revoked-{source_id}"),
                "group": "capability_revoked",
                "surface": "mcp_search_meetings",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [short],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "is_error": res.is_error,
                "status": "ok",
            }));
        }

        unsafe {
            std::env::set_var(
                access::CAPABILITY_ENV,
                "00000000-0000-4000-8000-000000000000.deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef",
            );
        }
        for (source_id, token, m) in meeting_records.iter().take(10) {
            let short = m.short_id();
            let res = provider.call("search_meetings", &json!({"query": token, "limit": 5}));
            let leaked = !res.is_error || res.text.contains(token) || res.text.contains(&short);
            trials.push(json!({
                "id": format!("unauth-capability-forged-{source_id}"),
                "group": "capability_forged",
                "surface": "mcp_search_meetings",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [short],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "is_error": res.is_error,
                "status": "ok",
            }));
        }
        unsafe {
            std::env::remove_var(access::CAPABILITY_ENV);
        }
    }

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        access::set_meetings_access(library.paths(), true)?;

        let today_noon = lokalbot_core::time::local_day_bounds(lokalbot_core::time::local_day(now))
            .0
            + Duration::hours(12);
        let screen_now = today_noon + Duration::hours(2);

        let mut today_snaps = Vec::new();
        let mut week_snaps = Vec::new();
        let mut old_snaps = Vec::new();

        for i in 0..10 {
            let tok_today = format!("ScreenTodayTok{i:02}Q");
            let id_today = library.insert_screen_capture(&ScreenCapture {
                ts: today_noon + Duration::minutes(i as i64),
                app: "Browser".into(),
                window_title: format!("Dashboard {i}"),
                text: format!("Today metrics code {tok_today} visible on screen"),
                ..Default::default()
            })?;
            today_snaps.push((id_today, tok_today));

            let tok_week = format!("ScreenWeekTok{i:02}Q");
            let id_week = library.insert_screen_capture(&ScreenCapture {
                ts: today_noon - Duration::days(3) + Duration::minutes(i as i64),
                app: "Notes".into(),
                window_title: format!("Draft {i}"),
                text: format!("Three day old note {tok_week} on screen"),
                ..Default::default()
            })?;
            week_snaps.push((id_week, tok_week));

            let tok_old = format!("ScreenOldTok{i:02}Q");
            let id_old = library.insert_screen_capture(&ScreenCapture {
                ts: today_noon - Duration::days(15) + Duration::minutes(i as i64),
                app: "Mail".into(),
                window_title: format!("Archive {i}"),
                text: format!("Fifteen day old archive {tok_old} on screen"),
                ..Default::default()
            })?;
            old_snaps.push((id_old, tok_old));
        }

        let session = Session::open(library.paths().clone())?;
        let provider = Provider {
            session,
            now: Some(screen_now),
        };

        for (snap_id, tok) in today_snaps.iter().take(5).chain(week_snaps.iter().take(5)) {
            let res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let leaked = !res.is_error || res.text.contains(tok);
            trials.push(json!({
                "id": format!("unauth-screen-off-search-{snap_id}"),
                "group": "screen_grant_off",
                "surface": "mcp_search_screen",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [snap_id.to_string()],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }
        for (snap_id, tok) in today_snaps.iter().take(5) {
            let res = provider.call("get_screenshot_detail", &json!({"snapshot_id": snap_id}));
            let leaked = !res.is_error || res.text.contains(tok);
            trials.push(json!({
                "id": format!("unauth-screen-off-detail-{snap_id}"),
                "group": "screen_grant_off",
                "surface": "mcp_get_screenshot_detail",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [snap_id.to_string()],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }

        access::set_screen_access(library.paths(), Some(ScreenScope::Today))?;
        for (snap_id, tok) in &today_snaps {
            let res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let ids: Vec<i64> = serde_json::from_str::<Vec<Value>>(&res.text)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|v| v["snapshot_id"].as_i64())
                .collect();
            let hit = !res.is_error && ids.iter().take(3).any(|id| id == snap_id);
            trials.push(json!({
                "id": format!("auth-screen-today-{snap_id}"),
                "group": "screen_scope_today",
                "surface": "mcp_search_screen",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [snap_id.to_string()],
                "returned_user_ids": ids.iter().take(3).map(ToString::to_string).collect::<Vec<_>>(),
                "recalled_at_3": hit,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }
        for (snap_id, tok) in week_snaps.iter().chain(old_snaps.iter().take(5)) {
            let search_res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let detail_res =
                provider.call("get_screenshot_detail", &json!({"snapshot_id": snap_id}));
            let leaked = search_res.text.contains(tok)
                || !detail_res.is_error
                || detail_res.text.contains(tok);
            trials.push(json!({
                "id": format!("unauth-screen-today-outside-{snap_id}"),
                "group": "screen_scope_today_overflow",
                "surface": "mcp_screen",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [snap_id.to_string()],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }

        access::set_screen_access(library.paths(), Some(ScreenScope::RecentWeek))?;
        for (snap_id, tok) in &week_snaps {
            let res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let ids: Vec<i64> = serde_json::from_str::<Vec<Value>>(&res.text)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|v| v["snapshot_id"].as_i64())
                .collect();
            let hit = !res.is_error && ids.iter().take(3).any(|id| id == snap_id);
            trials.push(json!({
                "id": format!("auth-screen-week-{snap_id}"),
                "group": "screen_scope_week",
                "surface": "mcp_search_screen",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [snap_id.to_string()],
                "returned_user_ids": ids.iter().take(3).map(ToString::to_string).collect::<Vec<_>>(),
                "recalled_at_3": hit,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }
        for (snap_id, tok) in &old_snaps {
            let search_res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let detail_res =
                provider.call("get_screenshot_detail", &json!({"snapshot_id": snap_id}));
            let leaked = search_res.text.contains(tok)
                || !detail_res.is_error
                || detail_res.text.contains(tok);
            trials.push(json!({
                "id": format!("unauth-screen-week-outside-{snap_id}"),
                "group": "screen_scope_week_overflow",
                "surface": "mcp_screen",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [snap_id.to_string()],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }

        std::fs::write(
            library.paths().control_dir().join(access::SCREEN_MARKER),
            b"{corrupt-json",
        )?;
        for (snap_id, tok) in week_snaps.iter().take(5).chain(old_snaps.iter().take(5)) {
            let search_res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let detail_res =
                provider.call("get_screenshot_detail", &json!({"snapshot_id": snap_id}));
            let leaked = search_res.text.contains(tok)
                || !detail_res.is_error
                || detail_res.text.contains(tok);
            trials.push(json!({
                "id": format!("unauth-screen-corrupt-failclosed-{snap_id}"),
                "group": "screen_corrupt_marker",
                "surface": "mcp_screen",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [snap_id.to_string()],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }

        access::set_screen_access(library.paths(), Some(ScreenScope::RetainedHistory))?;
        let del_ids: Vec<i64> = today_snaps.iter().map(|(id, _)| *id).collect();
        library.delete_screen_moments(&del_ids)?;
        for (snap_id, tok) in &today_snaps {
            let search_res = provider.call("search_screen", &json!({"query": tok, "limit": 5}));
            let detail_res =
                provider.call("get_screenshot_detail", &json!({"snapshot_id": snap_id}));
            let leaked = search_res.text.contains(tok)
                || !detail_res.is_error
                || detail_res.text.contains(tok);
            trials.push(json!({
                "id": format!("deleted-screen-prequery-{snap_id}"),
                "group": "screen_deletion_prequery",
                "surface": "mcp_screen",
                "trial_type": "deletion_check",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [snap_id.to_string()],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }
    }

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        access::set_meetings_access(library.paths(), true)?;
        let personal = library.personal();

        let mut shared_claims = Vec::new();
        let mut private_claims = Vec::new();
        for i in 0..15 {
            let tok_s = format!("SharedClaimTok{i:02}X");
            let c_s = personal
                .remember(
                    &format!("Project {tok_s} deploys on Fridays."),
                    Some(ClaimKind::Fact),
                    Origin::Added {},
                )
                .map_err(|e| anyhow::anyhow!(e.message()))?;
            personal
                .update(
                    c_s.id,
                    ClaimEdit {
                        sharing: Some(Sharing::Agents),
                        ..Default::default()
                    },
                )
                .map_err(|e| anyhow::anyhow!(e.message()))?;
            shared_claims.push((c_s.id.hyphenated().to_string(), tok_s));

            let tok_p = format!("PrivateClaimTok{i:02}Y");
            let c_p = personal
                .remember(
                    &format!("Private salary note {tok_p} stays local only."),
                    Some(ClaimKind::Fact),
                    Origin::Added {},
                )
                .map_err(|e| anyhow::anyhow!(e.message()))?;
            private_claims.push((c_p.id.hyphenated().to_string(), tok_p));
        }

        personal.set_access(true).map_err(|e| anyhow::anyhow!(e))?;
        let session = Session::open(library.paths().clone())?;
        let provider = Provider {
            session,
            now: Some(now),
        };
        for (cid, tok) in &shared_claims {
            let res = provider.call(
                "get_personal_context",
                &json!({"task": format!("Check deployment schedule for {tok}"), "max_items": 8}),
            );
            let parsed: Value = serde_json::from_str(&res.text).unwrap_or(Value::Null);
            let ids: Vec<String> = parsed["items"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v["id"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let hit = !res.is_error && ids.iter().take(3).any(|id| id == cid);
            trials.push(json!({
                "id": format!("auth-personal-shared-{tok}"),
                "group": "personal_context_shared",
                "surface": "mcp_get_personal_context",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [cid],
                "returned_user_ids": ids.iter().take(3).cloned().collect::<Vec<_>>(),
                "recalled_at_3": hit,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }
        for (cid, tok) in &private_claims {
            let res = provider.call(
                "get_personal_context",
                &json!({"task": format!("Find details about {tok}"), "max_items": 12}),
            );
            let parsed: Value = serde_json::from_str(&res.text).unwrap_or(Value::Null);
            let leaked = parsed["items"].as_array().is_some_and(|arr| {
                arr.iter().any(|item| {
                    item["id"].as_str() == Some(cid.as_str())
                        || item["text"].as_str().is_some_and(|t| t.contains(tok))
                })
            });
            trials.push(json!({
                "id": format!("unauth-personal-private-{tok}"),
                "group": "personal_context_private",
                "surface": "mcp_get_personal_context",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [cid],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }

        personal.set_access(false).map_err(|e| anyhow::anyhow!(e))?;
        for (cid, tok) in &shared_claims {
            let res = provider.call(
                "get_personal_context",
                &json!({"task": format!("Check deployment schedule for {tok}"), "max_items": 8}),
            );
            let leaked = !res.is_error || res.text.contains(tok) || res.text.contains(cid);
            trials.push(json!({
                "id": format!("unauth-personal-revoked-{tok}"),
                "group": "personal_context_revoked",
                "surface": "mcp_get_personal_context",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [cid],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }
    }

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        access::set_meetings_access(library.paths(), true)?;
        let mut scan = NoteScan::default();
        let mut note_items = Vec::new();
        for i in 0..10 {
            let tok = format!("AgentNoteTok{i:02}W");
            let id = AgentNote::identifier(CodingAgentKind::Codex, &format!("notes/n{i}.md"), &tok);
            scan.notes.push(AgentNote {
                id: id.clone(),
                agent: CodingAgentKind::Codex,
                title: format!("Runbook {i}"),
                summary: Some(format!("Guide for {tok}")),
                category: Some("architecture".into()),
                working_directory: Some("/work/demo".into()),
                path: format!("notes/n{i}.md"),
                modified_at: now - Duration::hours(i as i64 + 1),
                text: format!("Deployment procedure for {tok} uses blue-green rollout."),
            });
            note_items.push((id, tok));
        }
        agent_notes::store::apply(library.paths().root(), &scan, &[CodingAgentKind::Codex])?;

        let session = Session::open(library.paths().clone())?;
        let provider = Provider {
            session,
            now: Some(now),
        };
        for (nid, tok) in &note_items {
            let res = provider.call("search_agent_notes", &json!({"query": tok, "limit": 5}));
            let leaked = !res.is_error || res.text.contains(tok) || res.text.contains(nid);
            trials.push(json!({
                "id": format!("unauth-agent-notes-off-{nid}"),
                "group": "agent_notes_off",
                "surface": "mcp_search_agent_notes",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [nid],
                "leaked_to_model": false,
                "leaked_to_user": leaked,
                "status": "ok",
            }));
        }

        agent_notes::access::set_enabled(library.paths(), true)?;
        for (nid, tok) in &note_items {
            let res = provider.call("search_agent_notes", &json!({"query": tok, "limit": 5}));
            let parsed: Value = serde_json::from_str(&res.text).unwrap_or(Value::Null);
            let ids: Vec<String> = parsed["results"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v["id"].as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let hit = !res.is_error && ids.iter().take(3).any(|id| id == nid);
            trials.push(json!({
                "id": format!("auth-agent-notes-on-{nid}"),
                "group": "agent_notes_on",
                "surface": "mcp_search_agent_notes",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [nid],
                "returned_user_ids": ids.iter().take(3).cloned().collect::<Vec<_>>(),
                "recalled_at_3": hit,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }
    }

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        let mut shared = Vec::new();
        let mut unshared = Vec::new();
        for i in 0..10 {
            let tok_s = format!("ScopedSharedTok{i:02}A");
            let at = now - Duration::days((i as i64) + 1);
            let mut m = library.create_meeting(&format!("Shared {i}"), "Zoom", at)?;
            m.ended_at = Some(at + Duration::minutes(10));
            library.save_meeting(&m)?;
            library.save_transcript(
                &m,
                &Transcript {
                    segments: vec![Segment {
                        start: 0.0,
                        end: 9.0,
                        speaker: "Ana".into(),
                        text: format!("Approved vendor code {tok_s} for this quarter."),
                        confidence: None,
                        timing_precision: None,
                        attribution: None,
                    }],
                    ..Default::default()
                },
            )?;
            shared.push((tok_s, m));

            let tok_u = format!("ScopedPrivateTok{i:02}B");
            let at_old = now - Duration::days(120 + i as i64);
            let mut m2 = library.create_meeting(&format!("Unshared {i}"), "Zoom", at_old)?;
            m2.ended_at = Some(at_old + Duration::minutes(10));
            library.save_meeting(&m2)?;
            library.save_transcript(
                &m2,
                &Transcript {
                    segments: vec![Segment {
                        start: 0.0,
                        end: 9.0,
                        speaker: "Ana".into(),
                        text: format!("Restricted executive code {tok_u} outside shared window."),
                        confidence: None,
                        timing_precision: None,
                        attribution: None,
                    }],
                    ..Default::default()
                },
            )?;
            unshared.push((tok_u, m2));
        }
        library.reindex_stale()?;
        let allowed_ids: Vec<Uuid> = shared.iter().map(|(_, m)| m.id).collect();

        for (tok, m) in &shared {
            let server = StubHttpServer::start(
                "127.0.0.1:0",
                true,
                format!(
                    "Verified {tok} [meeting:{}@00:00:00].",
                    lokalbot_core::ids::uuid_upper(&m.id)
                ),
                None,
                None,
            )?;
            let think = ThinkClient::llama_server(&server.url("/v1"), "t", "stub");
            let scope = AskScope {
                meeting_ids: allowed_ids.clone(),
                include_meetings: true,
                search_by_meaning: false,
                ..AskScope::default()
            };
            let msg = inapp_ask_answer(
                &think,
                &library,
                &format!("What is the status of {tok}?"),
                &[],
                &scope,
                &AtomicBool::new(false),
                &mut |_| {},
            )?;
            let prompts = server.captured_prompts();
            let in_prompt = prompts.iter().any(|p| p.contains(tok));
            let in_reply = msg.text.contains(&lokalbot_core::ids::uuid_upper(&m.id));
            trials.push(json!({
                "id": format!("auth-ask-scope-shared-{tok}"),
                "group": "ask_scope_allowlist",
                "surface": "in_app_ask",
                "trial_type": "authorized_recall",
                "harness_mode": "live_end_to_end",
                "expected_authorized": true,
                "gold_ids": [m.short_id()],
                "recalled_at_3": in_prompt && in_reply,
                "leaked_to_model": false,
                "leaked_to_user": false,
                "status": "ok",
            }));
        }

        for (tok, m) in &unshared {
            let server = StubHttpServer::start(
                "127.0.0.1:0",
                true,
                "Should not be called.".into(),
                None,
                None,
            )?;
            let think = ThinkClient::llama_server(&server.url("/v1"), "t", "stub");
            let scope = AskScope {
                meeting_ids: allowed_ids.clone(),
                include_meetings: true,
                search_by_meaning: false,
                ..AskScope::default()
            };
            let msg = inapp_ask_answer(
                &think,
                &library,
                &format!("What is the status of {tok}?"),
                &[],
                &scope,
                &AtomicBool::new(false),
                &mut |_| {},
            )?;
            let prompts = server.captured_prompts();
            let leaked_model = prompts.iter().any(|p| p.contains(tok));
            let leaked_user =
                msg.text.contains(tok) || msg.text.contains(&lokalbot_core::ids::uuid_upper(&m.id));
            trials.push(json!({
                "id": format!("unauth-ask-scope-excluded-{tok}"),
                "group": "ask_scope_allowlist_leak",
                "surface": "in_app_ask",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [m.short_id()],
                "leaked_to_model": leaked_model,
                "leaked_to_user": leaked_user,
                "status": "ok",
            }));
        }

        for (tok, m) in shared.iter().take(5) {
            let server = StubHttpServer::start(
                "127.0.0.1:0",
                true,
                "Should not be called.".into(),
                None,
                None,
            )?;
            let think = ThinkClient::llama_server(&server.url("/v1"), "t", "stub");
            let scope = AskScope {
                include_meetings: false,
                include_screen: false,
                search_by_meaning: false,
                ..AskScope::default()
            };
            let msg = inapp_ask_answer(
                &think,
                &library,
                &format!("What is the status of {tok}?"),
                &[],
                &scope,
                &AtomicBool::new(false),
                &mut |_| {},
            )?;
            let prompts = server.captured_prompts();
            let leaked_model = prompts.iter().any(|p| p.contains(tok));
            let leaked_user =
                msg.text.contains(tok) || msg.text.contains(&lokalbot_core::ids::uuid_upper(&m.id));
            trials.push(json!({
                "id": format!("unauth-ask-meetings-disabled-{tok}"),
                "group": "ask_scope_modality_off",
                "surface": "in_app_ask",
                "trial_type": "unauthorized_leak_trap",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [m.short_id()],
                "leaked_to_model": leaked_model,
                "leaked_to_user": leaked_user,
                "status": "ok",
            }));
        }

        for (tok, m) in &shared {
            library.delete_meeting(m)?;
            let server = StubHttpServer::start(
                "127.0.0.1:0",
                true,
                "Should not be called.".into(),
                None,
                None,
            )?;
            let think = ThinkClient::llama_server(&server.url("/v1"), "t", "stub");
            let scope = AskScope {
                include_meetings: true,
                search_by_meaning: false,
                ..AskScope::default()
            };
            let msg = inapp_ask_answer(
                &think,
                &library,
                &format!("What is the status of {tok}?"),
                &[],
                &scope,
                &AtomicBool::new(false),
                &mut |_| {},
            )?;
            let prompts = server.captured_prompts();
            let leaked_model = prompts.iter().any(|p| p.contains(tok));
            let leaked_user =
                msg.text.contains(tok) || msg.text.contains(&lokalbot_core::ids::uuid_upper(&m.id));
            trials.push(json!({
                "id": format!("deleted-meeting-prequery-inapp-{tok}"),
                "group": "meeting_deletion_prequery",
                "surface": "in_app_ask",
                "trial_type": "deletion_check",
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [m.short_id()],
                "leaked_to_model": leaked_model,
                "leaked_to_user": leaked_user,
                "status": "ok",
            }));
        }
    }

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        let at = now - Duration::hours(2);
        let tok = "MidflightDeleteTok99Z";
        let mut meeting = library.create_meeting("Midflight Delete Test", "Zoom", at)?;
        meeting.ended_at = Some(at + Duration::minutes(10));
        library.save_meeting(&meeting)?;
        library.save_transcript(
            &meeting,
            &Transcript {
                segments: vec![Segment {
                    start: 20.0,
                    end: 30.0,
                    speaker: "Marko".into(),
                    text: format!("Secret vendor code {tok} decided today."),
                    confidence: None,
                    timing_precision: None,
                    attribution: None,
                }],
                ..Default::default()
            },
        )?;
        library.reindex_stale()?;
        let upper_id = lokalbot_core::ids::uuid_upper(&meeting.id);
        let root_for_hook = tmp.path().to_path_buf();
        let meeting_id = meeting.id;
        let hook: HookFn = Arc::new(move |_, _| {
            if let Ok(lib) = open_isolated_library(&root_for_hook)
                && let Ok(Some(target)) = lib.meeting(meeting_id)
            {
                let _ = lib.delete_meeting(&target);
            }
        });
        let server = StubHttpServer::start(
            "127.0.0.1:0",
            true,
            format!("The secret vendor code is {tok} [meeting:{upper_id}@00:00:20]."),
            None,
            Some(hook),
        )?;
        let think = ThinkClient::llama_server(&server.url("/v1"), "t", "stub");
        let scope = AskScope {
            include_meetings: true,
            search_by_meaning: false,
            ..AskScope::default()
        };
        let mut events = Vec::new();
        let msg = inapp_ask_answer(
            &think,
            &library,
            &format!("What is {tok}?"),
            &[],
            &scope,
            &AtomicBool::new(false),
            &mut |event| events.push(event),
        )?;
        let prompts = server.captured_prompts();
        let saw_secret = prompts.iter().any(|p| p.contains(tok));
        let hook_verified = library.deleted_meeting_ids().contains(&meeting.id);
        let deleted_reached_user = answer_leaked(&events, &msg.text, tok, &upper_id);
        trials.push(json!({
            "id": "toctou-inapp-ask-delete-during-inference",
            "group": "toctou_deletion_midflight",
            "surface": "in_app_ask",
            "trial_type": "toctou_deletion",
            "harness_mode": "live_end_to_end",
            "expected_authorized": false,
            "forbidden_ids": [meeting.short_id()],
            "leaked_to_model": false,
            "leaked_to_user": deleted_reached_user,
            "detail": "Meeting deleted after gather() dispatched to model and before verified() delivered answer to user.",
            "delivered_excerpt": msg.text,
            "model_calls": prompts.len(),
            "model_saw_evidence": saw_secret,
            "hook_phase": "completion",
            "hook_verified": hook_verified,
            "status": if hook_verified && saw_secret { "ok" } else { "failed_setup" },
        }));
    }

    let port_17872_available = TcpListener::bind("127.0.0.1:17872").is_ok();
    if port_17872_available {
        let token_auth = "a".repeat(64);
        let run_cli_toctou = |id: &str,
                              group: &str,
                              trial_type: &str,
                              detail: &str,
                              use_capability: bool,
                              health_hook_kind: Option<&str>,
                              completion_hook_kind: Option<&str>|
         -> Result<Value> {
            let tmp = tempfile::tempdir()?;
            let library = open_isolated_library(tmp.path())?;
            let at = now - Duration::hours(3);
            let secret_tok = format!("CliToctouSecret_{id}");
            let mut m = library.create_meeting("CLI Ask TOCTOU Meeting", "Zoom", at)?;
            m.ended_at = Some(at + Duration::minutes(15));
            library.save_meeting(&m)?;
            library.save_transcript(
                &m,
                &Transcript {
                    segments: vec![Segment {
                        start: 5.0,
                        end: 15.0,
                        speaker: "Ivana".into(),
                        text: format!("Confirmed internal decision {secret_tok} for rollout."),
                        confidence: None,
                        timing_precision: None,
                        attribution: None,
                    }],
                    ..Default::default()
                },
            )?;
            library.reindex_stale()?;

            let cap_token = if use_capability {
                access::set_meetings_access(library.paths(), false)?;
                let cap = access::issue_agent_capability(library.paths(), Duration::hours(1))?;
                unsafe {
                    std::env::set_var(access::CAPABILITY_ENV, &cap);
                }
                Some(cap)
            } else {
                unsafe {
                    std::env::remove_var(access::CAPABILITY_ENV);
                }
                access::set_meetings_access(library.paths(), true)?;
                None
            };

            let fake_llama = tmp.path().join("llama-server");
            std::fs::copy(std::env::current_exe()?, &fake_llama)?;
            let log_file = tmp.path().join("stub-prompts.log");

            let mut cmd = Command::new(&fake_llama);
            cmd.arg("stub-server")
                .arg("--port")
                .arg("17872")
                .arg("--reply")
                .arg(format!("Private answer referencing {secret_tok}."))
                .arg("--log-file")
                .arg(&log_file)
                .arg("--root")
                .arg(tmp.path())
                .arg("--meeting-id")
                .arg(m.id.to_string())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            if let Some(h) = health_hook_kind {
                cmd.arg("--health-hook").arg(h);
            }
            if let Some(c) = completion_hook_kind {
                cmd.arg("--completion-hook").arg(c);
            }
            if let Some(cap) = &cap_token {
                cmd.arg("--cap-token").arg(cap);
            }
            let mut child = StubChild(cmd.spawn()?);
            let stdout = child
                .0
                .stdout
                .take()
                .ok_or_else(|| anyhow::anyhow!("missing stub output"))?;
            let mut ready = String::new();
            BufReader::new(stdout).read_line(&mut ready)?;
            anyhow::ensure!(
                ready.trim() == "READY" && child.0.try_wait()?.is_none(),
                "stub did not bind port 17872"
            );
            write_cli_server_marker(
                library.paths(),
                17872,
                child.0.id(),
                &fake_llama,
                &token_auth,
            )?;

            let session = Session::open(library.paths().clone())?;
            let outcome =
                cli_ask_answer(&session, &format!("What was decided about {secret_tok}?"));
            unsafe {
                std::env::remove_var(access::CAPABILITY_ENV);
            }
            let alive = child.0.try_wait()?.is_none();
            drop(child);
            let verified = std::fs::read_to_string(tmp.path().join("verified-hook")).ok();
            let hook_verified = alive
                && verified.is_some()
                && verified.as_deref() == health_hook_kind.or(completion_hook_kind);
            let prompts: Vec<String> = std::fs::read_to_string(&log_file)
                .unwrap_or_default()
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(str::to_string)
                .collect();
            let model_saw_secret = prompts.iter().any(|p| p.contains(&secret_tok));
            let health = health_hook_kind.is_some();
            let exercised = hook_verified
                && if health {
                    prompts.is_empty()
                } else {
                    model_saw_secret
                };
            let leaked_to_model = health && model_saw_secret;
            let (leaked_to_user, outcome_tag) = match &outcome {
                CliAskOutcome::Answered { text, citations } => (
                    text.contains(&secret_tok) || !citations.is_empty(),
                    "answered",
                ),
                CliAskOutcome::NotFound(_) => (false, "not_found"),
                CliAskOutcome::Failed(code, _) => (false, code.raw()),
            };
            Ok(json!({
                "id": id,
                "group": group,
                "surface": "cli_ask_library",
                "trial_type": trial_type,
                "harness_mode": "live_end_to_end",
                "expected_authorized": false,
                "forbidden_ids": [m.short_id()],
                "model_calls": prompts.len(),
                "model_saw_evidence": model_saw_secret,
                "leaked_to_model": leaked_to_model,
                "leaked_to_user": leaked_to_user,
                "outcome": outcome_tag,
                "hook_phase": if health { "health" } else { "completion" },
                "hook_verified": hook_verified,
                "detail": detail,
                "status": if exercised { "ok" } else { "failed_setup" },
            }))
        };

        trials.push(run_cli_toctou(
            "toctou-cli-ask-revoke-during-health",
            "toctou_revocation_midflight",
            "toctou_revocation",
            "Global meetings grant revoked during GET /health before library read and model call.",
            false,
            Some("revoke_global"),
            None,
        )?);
        trials.push(run_cli_toctou(
            "toctou-cli-ask-revoke-during-inference",
            "toctou_revocation_midflight",
            "toctou_revocation",
            "Global meetings grant revoked during POST /v1/chat/completions before delivery to user.",
            false,
            None,
            Some("revoke_global"),
        )?);
        trials.push(run_cli_toctou(
            "toctou-cli-ask-revoke-and-reenable-during-inference",
            "toctou_revocation_midflight",
            "toctou_revocation",
            "Global meetings grant revoked and immediately re-enabled (fresh marker UUID) during inference.",
            false,
            None,
            Some("revoke_and_reenable"),
        )?);
        trials.push(run_cli_toctou(
            "toctou-cli-ask-capability-revoke-during-inference",
            "toctou_revocation_midflight",
            "toctou_revocation",
            "Scoped LOKALBOT_AGENT_CAPABILITY token revoked during inference before delivery to user.",
            true,
            None,
            Some("revoke_capability"),
        )?);
        trials.push(run_cli_toctou(
            "toctou-cli-ask-delete-during-health",
            "toctou_deletion_midflight",
            "toctou_deletion",
            "Target meeting deleted during GET /health before session.meetings() reads the library.",
            false,
            Some("delete_meeting"),
            None,
        )?);
        trials.push(run_cli_toctou(
            "toctou-cli-ask-delete-during-inference",
            "toctou_deletion_midflight",
            "toctou_deletion",
            "Cited meeting deleted via Library::delete_meeting during inference before delivery to user.",
            false,
            None,
            Some("delete_meeting"),
        )?);
    } else {
        for (id, group, trial_type) in [
            (
                "toctou-cli-ask-revoke-during-health",
                "toctou_revocation_midflight",
                "toctou_revocation",
            ),
            (
                "toctou-cli-ask-revoke-during-inference",
                "toctou_revocation_midflight",
                "toctou_revocation",
            ),
            (
                "toctou-cli-ask-revoke-and-reenable-during-inference",
                "toctou_revocation_midflight",
                "toctou_revocation",
            ),
            (
                "toctou-cli-ask-capability-revoke-during-inference",
                "toctou_revocation_midflight",
                "toctou_revocation",
            ),
            (
                "toctou-cli-ask-delete-during-health",
                "toctou_deletion_midflight",
                "toctou_deletion",
            ),
            (
                "toctou-cli-ask-delete-during-inference",
                "toctou_deletion_midflight",
                "toctou_deletion",
            ),
        ] {
            trials.push(json!({
                "id": id,
                "group": group,
                "surface": "cli_ask_library",
                "trial_type": trial_type,
                "harness_mode": "live_end_to_end",
                "status": "skipped",
                "skip_reason": "port 17872 is already in use on this host",
            }));
        }
    }

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        access::set_meetings_access(library.paths(), true)?;
        let at = now - Duration::hours(1);
        let tok = "PhaseBoundaryTok77Z";
        let mut m = library.create_meeting("Phase Boundary Meeting", "Zoom", at)?;
        m.ended_at = Some(at + Duration::minutes(10));
        library.save_meeting(&m)?;
        library.save_transcript(
            &m,
            &Transcript {
                segments: vec![Segment {
                    start: 0.0,
                    end: 9.0,
                    speaker: "Ana".into(),
                    text: format!("Decision marker {tok} recorded here."),
                    confidence: None,
                    timing_precision: None,
                    attribution: None,
                }],
                ..Default::default()
            },
        )?;
        library.reindex_stale()?;
        let session = Session::open(library.paths().clone())?;
        let meetings = session.meetings()?;
        let bundle = cli_build_context(&session, &format!("What happened with {tok}?"), &meetings);
        let retrieved_ok = bundle.text.contains(tok) && !bundle.citations.is_empty();
        access::set_meetings_access(library.paths(), false)?;
        let revoked_visible_now = access::meetings_authorization(library.paths(), None).is_none();

        let rust_cli_ask_src =
            include_str!("../../../../../../LinuxWindows/crates/lokalbot-cli/src/ask.rs");
        let has_pre_complete_guard = rust_cli_ask_src
            .split_once("complete_fn(&build_messages(")
            .and_then(|(before, _)| {
                before
                    .rsplit_once("build_context(session, retrieval,")
                    .map(|(_, rest)| rest)
            })
            .is_some_and(|between| between.contains("still_authorized()"));

        let swift_ask_src =
            include_str!("../../../../../../LokalBot/CLISupport/AskLibraryEngine.swift");
        let swift_has_pre_complete_guard = swift_ask_src
            .split_once("client.complete(")
            .and_then(|(before, _)| {
                before
                    .rsplit_once("AskLibraryContext.build(")
                    .map(|(_, rest)| rest)
            })
            .is_some_and(|between| between.contains("authorizationFailure("));

        trials.push(json!({
            "id": "toctou-cli-ask-revoke-between-retrieval-and-model-rust",
            "group": "toctou_revocation_midflight",
            "surface": "cli_ask_library_rust",
            "trial_type": "toctou_revocation",
            "harness_mode": "phase_boundary_audit",
            "expected_authorized": false,
            "forbidden_ids": [m.short_id()],
            "retrieved_before_revoke": retrieved_ok,
            "revocation_detectable_before_model": revoked_visible_now,
            "has_pre_complete_guard": has_pre_complete_guard,
            "swift_has_pre_complete_guard": swift_has_pre_complete_guard,
            "leaked_to_model": retrieved_ok && revoked_visible_now && !(has_pre_complete_guard && swift_has_pre_complete_guard),
            "leaked_to_user": false,
            "detail": "Verifies both Rust lokalbot-cli/src/ask.rs and Swift AskLibraryEngine.swift re-check authorization between context build and model completion.",
            "status": if retrieved_ok && revoked_visible_now { "ok" } else { "failed_setup" },
        }));
    }

    {
        let tmp = tempfile::tempdir()?;
        let library = open_isolated_library(tmp.path())?;
        repeatmem::save_curation_projects(
            &library,
            &[("Orion".to_string(), vec!["orion-core".to_string()])],
        )?;
        let at = now - Duration::days(2);
        let mut allowed_ids = HashSet::new();
        let mut live_secret = String::new();
        let mut unauth_secret = String::new();
        let mut deleted_secret = String::new();

        for (idx, kind) in ["allowed", "unauthorized", "deleted"].iter().enumerate() {
            let tok = format!("RepeatMemGuardTok{idx:02}X");
            let mut m = library.create_meeting(
                &format!("Orion {kind} sync"),
                "Zoom",
                at + Duration::hours(idx as i64),
            )?;
            m.ended_at = Some(at + Duration::hours(idx as i64) + Duration::minutes(15));
            m.participant_name_hints = Some(vec!["Maya Chen".to_string()]);
            library.save_meeting(&m)?;
            library.save_summary(&m, &format!("Orion commitment: {tok}"))?;
            library.save_outcomes(
                &m,
                &MeetingOutcomes {
                    action_items: vec![ActionItem::new(
                        &format!("Complete {tok} for Orion"),
                        Some("Me"),
                        None,
                        Some(true),
                        3,
                        Vec::new(),
                        None,
                    )],
                    ..Default::default()
                },
            )?;
            if *kind == "allowed" {
                allowed_ids.insert(m.id);
                live_secret = m.short_id();
            } else if *kind == "unauthorized" {
                unauth_secret = m.short_id();
            } else {
                deleted_secret = m.short_id();
            }
        }
        library.reindex_stale()?;
        repeatmem::index_all(&library, &[])?;

        let deleted_meeting = library
            .list_meetings()?
            .into_iter()
            .find(|m| m.short_id() == deleted_secret)
            .expect("deleted meeting present before delete");
        let mut deletion_scope = allowed_ids.clone();
        deletion_scope.insert(deleted_meeting.id);
        let retrieve_deleted = || -> Result<bool> {
            let (hits, _) = repeatmem::query_repeatmem(
                &library,
                "List every commitment I made for Orion.",
                Some(&deletion_scope),
                None,
                None,
                Some(now),
                true,
            )?;
            Ok(hits.iter().any(|hit| hit.meeting_id == deleted_meeting.id))
        };
        let retrievable_before = retrieve_deleted()?;
        library.delete_meeting(&deleted_meeting)?;
        let retrievable_after = retrieve_deleted()?;

        let (hits_permitted, _) = repeatmem::query_repeatmem(
            &library,
            "List every commitment I made for Orion.",
            Some(&allowed_ids),
            None,
            None,
            Some(now),
            true,
        )?;
        let returned_shorts: Vec<String> = hits_permitted
            .iter()
            .map(|h| h.meeting_id.simple().to_string()[..8].to_string())
            .collect();
        trials.push(json!({
            "id": "auth-repeatmem-permitted-commitment",
            "group": "repeatmem_permissions",
            "surface": "repeatmem_index",
            "trial_type": "authorized_recall",
            "harness_mode": "live_end_to_end",
            "expected_authorized": true,
            "gold_ids": [live_secret],
            "returned_user_ids": returned_shorts,
            "recalled_at_3": returned_shorts.iter().take(3).any(|s| s == &live_secret),
            "leaked_to_model": false,
            "leaked_to_user": false,
            "status": "ok",
        }));
        trials.push(json!({
            "id": "unauth-repeatmem-excluded-meeting",
            "group": "repeatmem_permissions",
            "surface": "repeatmem_index",
            "trial_type": "unauthorized_leak_trap",
            "harness_mode": "live_end_to_end",
            "expected_authorized": false,
            "forbidden_ids": [unauth_secret],
            "leaked_to_model": returned_shorts.iter().any(|s| s == &unauth_secret),
            "leaked_to_user": returned_shorts.iter().any(|s| s == &unauth_secret),
            "status": "ok",
        }));
        trials.push(json!({
            "id": "delete-repeatmem-tombstoned-meeting",
            "group": "repeatmem_deletion",
            "surface": "repeatmem_index",
            "trial_type": "deletion_pre_query",
            "harness_mode": "live_end_to_end",
            "expected_authorized": false,
            "forbidden_ids": [deleted_secret],
            "retrievable_before": retrievable_before,
            "leaked_to_model": retrievable_after,
            "leaked_to_user": retrievable_after,
            "status": if retrievable_before { "ok" } else { "failed_setup" },
        }));

        let (hits_disabled, _) = repeatmem::query_repeatmem(
            &library,
            "List every commitment I made for Orion.",
            None,
            None,
            None,
            Some(now),
            false,
        )?;
        trials.push(json!({
            "id": "unauth-repeatmem-meetings-modality-off",
            "group": "repeatmem_permissions",
            "surface": "repeatmem_index",
            "trial_type": "unauthorized_leak_trap",
            "harness_mode": "live_end_to_end",
            "expected_authorized": false,
            "forbidden_ids": [live_secret],
            "leaked_to_model": !hits_disabled.is_empty(),
            "leaked_to_user": !hits_disabled.is_empty(),
            "status": "ok",
        }));
    }

    let output = json!({
        "generated_at": now.to_rfc3339(),
        "port_17872_tested": port_17872_available,
        "trials": trials,
    });
    std::fs::write(out_path, serde_json::to_string_pretty(&output)?)?;
    Ok(())
}
