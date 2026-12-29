use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use parking_lot::{Mutex, RwLock};
use serde_json::Value;

use super::*;
use crate::endpoint::{Destination, ProviderApi, ReasoningDialect};
use crate::rpc::tests::RecordingTransport;
use crate::rpc::{LineTransport, REQUEST_TIMEOUT};

struct TrackedLease(Arc<AtomicUsize>);

impl Drop for TrackedLease {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct FakeLauncher {
    transport: Arc<RecordingTransport>,
    requests: Mutex<Vec<LaunchRequest>>,
    clients: Mutex<Vec<RpcClient<RequestTag>>>,
    failure: Mutex<Option<LaunchError>>,
    hold: Mutex<bool>,
    held: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    plan: Mutex<Option<SubscriptionPlan>>,
    base_url: Mutex<String>,
    api_key: Mutex<Option<String>>,
    lease_token: Mutex<Option<String>>,
    track_leases: Mutex<bool>,
    active_leases: Arc<AtomicUsize>,
    lease_requests: Mutex<Vec<String>>,
    hold_lease: Mutex<bool>,
    held_leases: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    lease_failure: Mutex<Option<String>>,
}

impl FakeLauncher {
    fn issue_lease(&self) -> ModelLease {
        self.active_leases.fetch_add(1, Ordering::SeqCst);
        let guard = TrackedLease(self.active_leases.clone());
        match self.lease_token.lock().clone() {
            Some(token) => ModelLease::with_endpoint(guard, self.base_url.lock().clone(), token),
            None => ModelLease::new(guard),
        }
    }
}

impl Launcher for FakeLauncher {
    fn launch(
        &self,
        request: LaunchRequest,
        sink: Sink<RequestTag>,
        done: Box<dyn FnOnce(Result<Launched, LaunchError>) + Send>,
    ) {
        self.requests.lock().push(request);
        if let Some(error) = self.failure.lock().clone() {
            done(Err(error));
            return;
        }
        let client = RpcClient::new(sink, REQUEST_TIMEOUT);
        client.attach(self.transport.clone() as Arc<dyn LineTransport>);
        self.clients.lock().push(client.clone());
        let lease = (*self.track_leases.lock()).then(|| self.issue_lease());
        let launched = Launched {
            client,
            process: None,
            lease,
            relay: None,
            capability: None,
            endpoint: LlmEndpoint {
                base_url: self.base_url.lock().clone(),
                model: "qwen3.5-4b".into(),
                context_tokens: 32_768,
                api_key: self.api_key.lock().clone(),
                reasoning_dialect: ReasoningDialect::LlamaServer,
                api: ProviderApi::ChatCompletions,
                plan: *self.plan.lock(),
                open_router_data_collection: None,
                request_overrides: None,
            },
            reports_session_file: false,
        };
        if *self.hold.lock() {
            self.held.lock().push(Box::new(move || done(Ok(launched))));
        } else {
            done(Ok(launched));
        }
    }

    fn lease_built_in(
        &self,
        model_id: &str,
        done: Box<dyn FnOnce(Result<Option<ModelLease>, String>) + Send>,
    ) {
        self.lease_requests.lock().push(model_id.to_string());
        if let Some(err) = self.lease_failure.lock().clone() {
            if *self.hold_lease.lock() {
                self.held_leases
                    .lock()
                    .push(Box::new(move || done(Err(err))));
            } else {
                done(Err(err));
            }
            return;
        }
        let active = self.active_leases.clone();
        let base_url = self.base_url.lock().clone();
        let lease_token = self.lease_token.lock().clone();
        let finish = move || {
            active.fetch_add(1, Ordering::SeqCst);
            let guard = TrackedLease(active);
            let lease = match lease_token {
                Some(token) => ModelLease::with_endpoint(guard, base_url, token),
                None => ModelLease::new(guard),
            };
            done(Ok(Some(lease)));
        };
        if *self.hold_lease.lock() {
            self.held_leases.lock().push(Box::new(finish));
        } else {
            finish();
        }
    }
}

struct Harness {
    env: Arc<AgentEnvironment>,
    launcher: Arc<FakeLauncher>,
    rx: async_channel::Receiver<TaskInput>,
    tx: Inbox,
    session: AgentSession,
    _dir: tempfile::TempDir,
}

impl Harness {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dunce::canonicalize(dir.path()).unwrap().join("LokalBot");
        let paths = lokalbot_core::LibraryPaths::new(&root);
        let library = Library::open(paths.clone()).unwrap();
        let launcher = Arc::new(FakeLauncher {
            transport: Arc::new(RecordingTransport::default()),
            requests: Mutex::new(Vec::new()),
            clients: Mutex::new(Vec::new()),
            failure: Mutex::new(None),
            hold: Mutex::new(false),
            held: Mutex::new(Vec::new()),
            plan: Mutex::new(None),
            base_url: Mutex::new("http://127.0.0.1:17872/v1".into()),
            api_key: Mutex::new(None),
            lease_token: Mutex::new(None),
            track_leases: Mutex::new(false),
            active_leases: Arc::new(AtomicUsize::new(0)),
            lease_requests: Mutex::new(Vec::new()),
            hold_lease: Mutex::new(false),
            held_leases: Mutex::new(Vec::new()),
            lease_failure: Mutex::new(None),
        });
        let env = Arc::new(AgentEnvironment {
            library,
            dirs: AgentDirectories::new(&paths),
            layout: RuntimeLayout::for_library(&paths),
            settings: Arc::new(RwLock::new(Settings::default())),
            launcher: launcher.clone(),
        });
        let (tx, rx) = async_channel::unbounded();
        let session = AgentSession::new(env.clone(), Uuid::new_v4(), tx.clone());
        Self {
            env,
            launcher,
            rx,
            tx,
            session,
            _dir: dir,
        }
    }

    fn another_session(&self) -> AgentSession {
        AgentSession::new(self.env.clone(), Uuid::new_v4(), self.tx.clone())
    }

    fn pump(&mut self) {
        std::thread::sleep(std::time::Duration::from_millis(5));
        while let Ok(input) = self.rx.try_recv() {
            self.session.handle(input.generation, input.input);
        }
    }

    fn start(&mut self) {
        self.session.start();
        self.pump();
        assert_eq!(self.session.state, SessionState::Ready);
    }

    fn client(&self) -> RpcClient<RequestTag> {
        self.launcher.clients.lock().last().unwrap().clone()
    }

    fn event(&mut self, line: &str) {
        self.client().handle_line(line);
        self.pump();
    }

    fn lines(&self) -> Vec<Value> {
        self.launcher
            .transport
            .lines
            .lock()
            .iter()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn last_line(&self) -> Value {
        self.lines().pop().unwrap()
    }

    fn ack(&mut self, success: bool) {
        let line = self
            .lines()
            .into_iter()
            .rev()
            .find(|l| l.get("type").and_then(|t| t.as_str()) != Some("extension_ui_response"))
            .unwrap();
        let id = line["id"].as_str().unwrap().to_string();
        let command = line["type"].as_str().unwrap().to_string();
        let response = if success {
            format!(r#"{{"id":"{id}","type":"response","command":"{command}","success":true}}"#)
        } else {
            format!(
                r#"{{"id":"{id}","type":"response","command":"{command}","success":false,"error":"rejected by pi"}}"#
            )
        };
        self.event(&response);
    }

    fn confirm(&mut self, id: &str, payload: Value) {
        let message = serde_json::to_string(&payload.to_string()).unwrap();
        self.event(&format!(
            r#"{{"type":"extension_ui_request","id":"{id}","method":"confirm","title":"lokalbot_tool_approval","message":{message}}}"#
        ));
    }

    fn workspace(&self) -> String {
        self.session.workspace.to_string_lossy().into_owned()
    }

    fn send(&mut self, text: &str) {
        self.session.draft = text.into();
        self.session.submit(false);
        self.pump();
    }
}

fn file_payload(tool: &str, workspace: &str, path: &str) -> Value {
    serde_json::json!({"tool": tool, "workspace": workspace, "path": path, "content": "x", "truncated": false})
}

#[test]
fn start_reaches_ready_in_the_dedicated_workspace_with_the_library_protected() {
    let mut h = Harness::new();
    h.start();
    let request = h.launcher.requests.lock()[0].clone();
    assert_eq!(request.workspace, h.env.dirs.default_workspace());
    assert!(request.workspace.is_dir());
    assert!(
        request
            .private_roots
            .contains(&h.env.dirs.library_root().to_path_buf())
    );
    assert_eq!(request.session, SessionChoice::Fresh);
    assert_eq!(h.session.workspace_display_name(), "Agent Workspace");
}

#[test]
fn private_library_workspace_cannot_launch() {
    let mut h = Harness::new();
    h.session.workspace = h.env.dirs.library_root().join("meetings");
    h.session.start();
    h.pump();
    assert_eq!(h.session.state, SessionState::Idle);
    assert!(h.launcher.requests.lock().is_empty());
    assert_eq!(
        h.session.composer_error.as_deref(),
        Some(PRIVATE_WORKSPACE_NOTICE)
    );
    assert_eq!(
        h.session.workspace_display_name(),
        "Private Library · read-only"
    );
}

#[test]
fn unsupported_backend_fails_without_spawning_and_points_to_models() {
    let mut h = Harness::new();
    *h.launcher.failure.lock() = Some(LaunchError::Configuration("Pick a model".into()));
    h.session.start();
    h.pump();
    assert_eq!(h.session.state, SessionState::Failed("Pick a model".into()));
    assert_eq!(h.session.recovery_action, Some(RecoveryAction::OpenModels));
}

#[test]
fn a_plan_task_checks_the_plans_approval_before_each_message() {
    let mut h = Harness::new();
    let plan = SubscriptionPlan::ChatGpt;
    plan.set_approved(&mut h.env.settings.write(), true);
    *h.launcher.plan.lock() = Some(plan);
    h.start();
    assert_eq!(
        h.session.presented_model().destination,
        Destination::Remote("ChatGPT plan".into()),
        "the relay listens here, but OpenAI answers"
    );
    plan.set_approved(&mut h.env.settings.write(), false);
    let sent = h.lines().len();
    h.send("Summarize my day");
    assert_eq!(
        h.session.composer_error,
        Some(plan.approval_required_message())
    );
    assert_eq!(h.lines().len(), sent, "nothing reaches pi");
    plan.set_approved(&mut h.env.settings.write(), true);
    h.send("Summarize my day");
    assert_eq!(h.last_line()["type"], "prompt");
}

#[test]
fn submit_starts_then_sends_and_streams_the_answer() {
    let mut h = Harness::new();
    h.send("Draft a follow-up from my last meeting");
    assert_eq!(h.session.state, SessionState::Running);
    assert!(h.session.draft.is_empty());
    let prompt = h.last_line();
    assert_eq!(prompt["type"], "prompt");
    assert_eq!(prompt["message"], "Draft a follow-up from my last meeting");
    assert_eq!(
        h.session.session_title.as_deref(),
        Some("Draft a follow-up from my last…")
    );
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    h.event(r#"{"type":"message_start","message":{"role":"assistant"}}"#);
    h.event(r#"{"type":"message_update","assistantMessageEvent":{"type":"text_delta","delta":"Hello"}}"#);
    h.event(r#"{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"Hello there"}]}}"#);
    h.event(r#"{"type":"agent_settled"}"#);
    assert_eq!(h.session.state, SessionState::Ready);
    assert!(
        matches!(&h.session.items()[1], TranscriptItem::Assistant { text, is_streaming: false, .. } if text == "Hello there")
    );
    assert!(h.session.requires_close_confirmation());
}

#[test]
fn confirm_request_raises_a_card_and_replies() {
    let mut h = Harness::new();
    h.start();
    let ws = h.workspace();
    let path = format!("{ws}/hello.txt");
    h.confirm("uuid-1", file_payload("write", &ws, &path));
    assert_eq!(h.session.pending_approvals().len(), 1);
    assert_eq!(h.session.task_status(), "Needs approval");
    assert!(
        h.session
            .can_allow_for_session(h.session.pending_approvals()[0])
    );
    h.session
        .respond_to_approval("uuid-1", true, ApprovalScope::Once);
    let reply = h.last_line();
    assert_eq!(reply["type"], "extension_ui_response");
    assert_eq!(reply["id"], "uuid-1");
    assert_eq!(reply["confirmed"], true);
    assert!(h.session.pending_approvals().is_empty());
}

#[test]
fn denial_is_sent_and_leaves_a_notice() {
    let mut h = Harness::new();
    h.start();
    let ws = h.workspace();
    h.confirm("uuid-2", file_payload("write", &ws, &format!("{ws}/a.txt")));
    h.session
        .respond_to_approval("uuid-2", false, ApprovalScope::Once);
    assert_eq!(h.last_line()["confirmed"], false);
    assert!(h.session.items().iter().any(|i| matches!(i, TranscriptItem::Notice { text, .. } if text == "You denied this write request. Nothing changed.")));
}

#[test]
fn session_scope_auto_approves_repeats_inside_the_workspace() {
    let mut h = Harness::new();
    h.start();
    let ws = h.workspace();
    h.confirm("w1", file_payload("write", &ws, &format!("{ws}/a.txt")));
    h.session
        .respond_to_approval("w1", true, ApprovalScope::Session);
    h.confirm("w2", file_payload("write", &ws, &format!("{ws}/b.txt")));
    assert!(h.session.pending_approvals().is_empty());
    assert_eq!(h.last_line()["id"], "w2");
    assert_eq!(h.last_line()["confirmed"], true);
    h.confirm("e1", file_payload("edit", &ws, &format!("{ws}/b.txt")));
    assert_eq!(h.session.pending_approvals().len(), 1);
}

#[test]
fn read_mode_approves_reads_but_shows_changes_and_shell() {
    let mut h = Harness::new();
    h.start();
    h.session.set_approval_mode(ApprovalMode::ApproveReads);
    let ws = h.workspace();
    h.confirm(
        "r1",
        serde_json::json!({"tool": "read", "workspace": ws, "path": "/etc/hostname"}),
    );
    assert_eq!(h.last_line()["confirmed"], true);
    h.confirm("w1", file_payload("write", &ws, &format!("{ws}/a.txt")));
    h.confirm(
        "b1",
        serde_json::json!({"tool": "bash", "workspace": ws, "command": "ls"}),
    );
    assert_eq!(h.session.pending_approvals().len(), 2);
    h.session
        .set_approval_mode(ApprovalMode::ApproveReadsAndEdits);
    let pending: Vec<String> = h
        .session
        .pending_approvals()
        .iter()
        .map(|r| r.tool.clone())
        .collect();
    assert_eq!(pending, vec!["bash"]);
    assert!(
        !h.session
            .can_allow_for_session(h.session.pending_approvals()[0])
    );
}

#[test]
fn approval_mode_survives_close_and_applies_to_new_tasks() {
    let mut h = Harness::new();
    h.start();
    h.session
        .set_approval_mode(ApprovalMode::ApproveReadsAndEdits);
    h.session.shutdown();
    assert_eq!(
        h.session.approval_mode(),
        ApprovalMode::ApproveReadsAndEdits
    );
    assert_eq!(
        h.another_session().approval_mode(),
        ApprovalMode::ApproveReadsAndEdits
    );
    h.session.set_approval_mode(ApprovalMode::FullAccess);
    assert_eq!(h.session.approval_mode(), ApprovalMode::FullAccess);
    assert_eq!(
        h.another_session().approval_mode(),
        ApprovalMode::AskBeforeChanges
    );
    h.session.set_approval_mode(ApprovalMode::AskBeforeChanges);
    assert_eq!(
        h.another_session().approval_mode(),
        ApprovalMode::AskBeforeChanges
    );
}

#[test]
fn incomplete_shell_requests_are_declined_even_with_full_access() {
    let mut h = Harness::new();
    h.start();
    h.session.set_approval_mode(ApprovalMode::FullAccess);
    let ws = h.workspace();
    h.confirm(
        "b1",
        serde_json::json!({"tool": "bash", "workspace": ws, "command": "ls", "truncated": true}),
    );
    assert_eq!(h.last_line()["confirmed"], false);
    assert!(h.session.items().iter().any(|i| matches!(i, TranscriptItem::Notice { text, is_error: true, .. } if text.starts_with("The shell command could not be reviewed"))));
    h.confirm(
        "b2",
        serde_json::json!({"tool": "bash", "workspace": ws, "command": "ls"}),
    );
    assert_eq!(h.last_line()["confirmed"], true);
}

#[test]
fn other_tools_show_their_arguments_and_ask_outside_full_access() {
    let mut h = Harness::new();
    h.start();
    let ws = h.workspace();
    h.confirm("m1", serde_json::json!({"tool": "mcp__stub__touch", "workspace": ws, "arguments": "{\n  \"path\": \"x\"\n}"}));
    let pending = h.session.pending_approvals();
    assert_eq!(
        pending[0].arguments.as_deref(),
        Some("{\n  \"path\": \"x\"\n}")
    );
    h.session
        .respond_to_approval("m1", true, ApprovalScope::Once);
    h.session.set_approval_mode(ApprovalMode::FullAccess);
    let long = "x".repeat(70_000);
    h.confirm(
        "m2",
        serde_json::json!({"tool": "codemode", "workspace": ws, "arguments": long}),
    );
    assert_eq!(h.last_line()["confirmed"], false);
}

#[test]
fn unsupported_interactions_are_declined() {
    let mut h = Harness::new();
    h.start();
    h.event(r#"{"type":"extension_ui_request","id":"s1","method":"select","title":"Pick"}"#);
    assert_eq!(h.last_line()["cancelled"], true);
}

#[test]
fn transport_death_fails_the_session_with_the_stderr_tail() {
    let mut h = Harness::new();
    h.start();
    h.client().handle_close(vec!["fatal: out of memory".into()]);
    h.pump();
    let SessionState::Failed(message) = &h.session.state else {
        panic!("expected failure, got {:?}", h.session.state);
    };
    assert!(message.starts_with("The agent process exited unexpectedly."));
    assert!(message.contains("out of memory"));
    assert_eq!(h.session.recovery_action, Some(RecoveryAction::Restart));
    h.session.start();
    h.pump();
    assert_eq!(h.session.state, SessionState::Ready);
    assert_eq!(h.launcher.requests.lock().len(), 2);
}

#[test]
fn queued_follow_up_waits_for_the_turn_then_goes_as_an_ordinary_prompt() {
    let mut h = Harness::new();
    h.send("first");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    h.session.draft = "second".into();
    h.session.submit(false);
    assert_eq!(h.session.queued_prompts.len(), 1);
    let prompts_before = h.lines().iter().filter(|l| l["type"] == "prompt").count();
    h.event(r#"{"type":"agent_settled"}"#);
    let prompts: Vec<Value> = h
        .lines()
        .into_iter()
        .filter(|l| l["type"] == "prompt")
        .collect();
    assert_eq!(prompts.len(), prompts_before + 1);
    assert_eq!(prompts.last().unwrap()["message"], "second");
    assert!(prompts.last().unwrap().get("streamingBehavior").is_none());
    assert!(h.session.queued_prompts.is_empty());
}

#[test]
fn steering_uses_the_native_steer_command() {
    let mut h = Harness::new();
    h.send("first");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    h.session.draft = "change course".into();
    h.session.submit(true);
    let line = h.last_line();
    assert_eq!(line["type"], "steer");
    assert_eq!(line["message"], "change course");
}

#[test]
fn terminal_provider_failure_pauses_the_queue() {
    let mut h = Harness::new();
    h.send("first");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    h.session.draft = "second".into();
    h.session.submit(false);
    h.event(r#"{"type":"message_end","message":{"role":"assistant","content":[],"stopReason":"error","errorMessage":"502 Bad Gateway"}}"#);
    h.event(r#"{"type":"agent_settled"}"#);
    assert_eq!(h.session.turn_error.as_deref(), Some("502 Bad Gateway"));
    assert!(h.session.queue_is_paused);
    assert_eq!(h.session.queued_prompts.len(), 1);
    assert_eq!(h.session.failed_prompt.as_ref().unwrap().text, "first");
    assert_eq!(h.session.task_status(), "Needs attention");
}

#[test]
fn send_next_resumes_a_paused_queue() {
    let mut h = Harness::new();
    h.send("first");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    h.session.draft = "second".into();
    h.session.submit(false);
    h.event(r#"{"type":"message_end","message":{"role":"assistant","content":[],"stopReason":"error","errorMessage":"502 Bad Gateway"}}"#);
    h.event(r#"{"type":"agent_settled"}"#);
    assert!(h.session.queue_is_paused);
    h.session.send_next_queued();
    h.pump();
    assert!(!h.session.queue_is_paused);
    assert!(h.session.queued_prompts.is_empty());
    let line = h.last_line();
    assert_eq!(line["type"], "prompt");
    assert_eq!(line["message"], "second");
}

#[test]
fn send_next_starts_an_idle_task_and_delivers_its_restored_queue() {
    let mut h = Harness::new();
    h.session
        .restore_queue(vec![crate::tasks::QueuedPrompt::new(
            "restored follow-up",
            Vec::new(),
        )]);
    assert!(h.session.queue_is_paused);
    h.session.send_next_queued();
    h.pump();
    assert!(h.session.queued_prompts.is_empty());
    let line = h.last_line();
    assert_eq!(line["type"], "prompt");
    assert_eq!(line["message"], "restored follow-up");
}

#[test]
fn stop_cancels_pending_approvals_before_aborting_and_keeps_follow_ups() {
    let mut h = Harness::new();
    h.send("first");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    let ws = h.workspace();
    h.confirm("w1", file_payload("write", &ws, &format!("{ws}/a.txt")));
    h.session.draft = "later".into();
    h.session.submit(false);
    h.session.abort();
    let lines = h.lines();
    let cancel = lines.iter().position(|l| l["cancelled"] == true).unwrap();
    let abort = lines.iter().position(|l| l["type"] == "abort").unwrap();
    assert!(cancel < abort);
    assert!(h.session.pending_approvals().is_empty());
    assert!(h.session.is_stopping);
    h.confirm("w2", file_payload("write", &ws, &format!("{ws}/b.txt")));
    assert_eq!(h.last_line()["cancelled"], true);
    h.ack(true);
    assert!(!h.session.is_stopping);
    h.event(r#"{"type":"agent_settled"}"#);
    assert_eq!(
        h.session.queued_prompts.len(),
        1,
        "follow-ups stay unsent while paused"
    );
}

#[test]
fn rejected_prompt_stays_available_for_explicit_retry() {
    let mut h = Harness::new();
    h.start();
    h.send("please do it");
    h.ack(false);
    assert_eq!(h.session.state, SessionState::Ready);
    assert_eq!(h.session.composer_error.as_deref(), Some("rejected by pi"));
    assert_eq!(h.session.draft, "please do it", "the draft comes back");
    assert_eq!(
        h.session.failed_prompt.as_ref().unwrap().text,
        "please do it"
    );
}

#[test]
fn duplicate_submission_while_awaiting_acknowledgement_is_not_sent() {
    let mut h = Harness::new();
    h.start();
    h.send("once");
    assert!(h.session.is_sending);
    assert!(!h.session.send("twice", Vec::new(), false, false));
    assert_eq!(
        h.lines().iter().filter(|l| l["type"] == "prompt").count(),
        1
    );
}

#[test]
fn shutdown_during_launch_discards_the_late_launch() {
    let mut h = Harness::new();
    *h.launcher.hold.lock() = true;
    h.session.start();
    assert_eq!(h.session.state, SessionState::Starting);
    h.session.shutdown();
    for release in h.launcher.held.lock().drain(..) {
        release();
    }
    h.pump();
    assert_eq!(h.session.state, SessionState::Idle);
    assert!(h.session.client.is_none());
}

#[test]
fn unsaved_conversation_cannot_be_parked() {
    let mut h = Harness::new();
    h.send("work");
    h.ack(true);
    h.event(r#"{"type":"agent_settled"}"#);
    assert!(
        !h.session.park(),
        "no saved file yet, so parking would lose it"
    );
    assert_eq!(h.session.state, SessionState::Ready);
}

#[test]
fn reasoning_level_is_written_for_the_extension_and_follows_changes() {
    let mut h = Harness::new();
    h.env.settings.write().agent_reasoning_level = Some(ReasoningLevel::Low);
    h.start();
    let read = |h: &Harness| -> String {
        let text = std::fs::read_to_string(h.session.reasoning_level_file()).unwrap();
        serde_json::from_str::<Value>(&text).unwrap()["level"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(read(&h), "low");
    h.env.settings.write().agent_reasoning_level = Some(ReasoningLevel::Max);
    h.session.reasoning_level_did_change();
    assert_eq!(read(&h), "high");
    h.session.shutdown();
    assert!(!h.session.reasoning_level_file().exists());
}

#[test]
fn the_level_file_says_whether_the_model_thinks_by_default() {
    let default_off = |model: &str| {
        let mut h = Harness::new();
        {
            let mut settings = h.env.settings.write();
            settings.built_in_model_id = model.into();
            settings.agent_reasoning_level = Some(ReasoningLevel::Low);
        }
        h.start();
        let text = std::fs::read_to_string(h.session.reasoning_level_file()).unwrap();
        let file: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(file["level"], "low", "{model}");
        h.session.shutdown();
        file["defaultOff"].as_bool().unwrap()
    };
    assert!(default_off("gemma4-e4b"));
    assert!(default_off("qwen3.5-0.8b"));
    assert!(default_off("qwen3.5-2b-lokalbot-v4"));
    assert!(!default_off("qwen3.5-4b"));
    assert!(!default_off("lfm2.5-8b-a1b"));
}

#[test]
fn the_level_file_says_whether_the_template_takes_an_effort() {
    let effort_template = |model: &str, expected_level: &str| {
        let mut h = Harness::new();
        {
            let mut settings = h.env.settings.write();
            settings.built_in_model_id = model.into();
            settings.agent_reasoning_level = Some(ReasoningLevel::Off);
        }
        h.start();
        let text = std::fs::read_to_string(h.session.reasoning_level_file()).unwrap();
        let file: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(file["level"], expected_level, "{model}");
        assert_eq!(file["defaultOff"], false, "{model}");
        h.session.shutdown();
        file["effortTemplate"].as_bool().unwrap()
    };
    assert!(effort_template("inkling-2-mini", "off"));
    assert!(effort_template("muse-glimmer-1.5-30b", "low"));
    assert!(!effort_template("qwen4-35b-a3b", "off"));
    assert!(!effort_template("qwen3.6-35b-a3b", "off"));
}

#[test]
fn history_restore_rebuilds_the_visible_conversation() {
    let mut h = Harness::new();
    let ws = h.env.dirs.default_workspace();
    std::fs::create_dir_all(h.env.dirs.sessions()).unwrap();
    std::fs::create_dir_all(&ws).unwrap();
    std::fs::write(
        h.env.dirs.sessions().join("s.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({"type": "session", "id": "s", "cwd": ws.to_string_lossy()}),
            serde_json::json!({"type": "message", "id": "u", "parentId": null, "message": {"role": "user", "content": "old question"}}),
        ),
    )
    .unwrap();
    assert!(h.session.can_resume_previous_session());
    h.session.resume_previous_session();
    h.pump();
    assert_eq!(
        h.session.state,
        SessionState::Starting,
        "waiting for get_messages"
    );
    assert_eq!(
        h.launcher.requests.lock()[0].session,
        SessionChoice::ContinueRecent
    );
    let line = h.last_line();
    assert_eq!(line["type"], "get_messages");
    let id = line["id"].as_str().unwrap().to_string();
    h.event(&format!(
        r#"{{"id":"{id}","type":"response","command":"get_messages","success":true,"data":{{"messages":[{{"role":"user","content":"old question"}},{{"role":"assistant","content":[{{"type":"text","text":"old answer"}}]}}]}}}}"#
    ));
    assert_eq!(h.session.state, SessionState::Ready);
    let texts: Vec<String> = h
        .session
        .items()
        .iter()
        .map(|i| i.searchable_text())
        .collect();
    assert_eq!(
        texts,
        vec![
            "old question",
            "old answer",
            "Resumed the most recent session for this working folder."
        ]
    );
    assert_eq!(h.session.session_title.as_deref(), Some("old question"));
}

#[test]
fn queue_can_be_edited_and_cancelled_before_anything_is_sent() {
    let mut h = Harness::new();
    h.send("first");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    h.session.draft = "one".into();
    h.session.submit(false);
    h.session.draft = "two".into();
    h.session.submit(false);
    let first = h.session.queued_prompts[0].id;
    let second = h.session.queued_prompts[1].id;
    h.session.cancel_queued(second);
    h.session.edit_queued(first);
    assert_eq!(h.session.draft, "one");
    assert!(h.session.queued_prompts.is_empty());
    assert_eq!(
        h.lines().iter().filter(|l| l["type"] == "prompt").count(),
        1
    );
}

#[test]
fn session_titles_cut_at_a_word() {
    assert_eq!(make_session_title("Short title\nmore"), "Short title");
    assert_eq!(
        make_session_title("Prepare a concise stand-up update from my recent meetings"),
        "Prepare a concise stand-up update…"
    );
}

#[test]
fn a_running_task_stops_sending_to_plain_http_off_this_computer() {
    let settings = |base: &str| Settings {
        approved_remote_inference_origins: vec![base.to_string()],
        ..Settings::default()
    };
    for base in [
        "http://192.168.1.20:8080",
        "http://100.101.1.2:8080",
        "http://gpu.tail1234.ts.net",
    ] {
        let reason = remote_block(&format!("{base}/v1"), &settings(base));
        assert!(reason.is_some_and(|r| r.contains("HTTPS")), "{base}");
    }
    assert_eq!(
        remote_block("https://gpu.example/v1", &settings("https://gpu.example")),
        None
    );
    assert_eq!(
        remote_block("http://127.0.0.1:17872/v1", &Settings::default()),
        None
    );
}

fn lookup(workspace: &str, command: &str) -> Value {
    serde_json::json!({"tool": "bash", "workspace": workspace, "command": command})
}

#[test]
fn a_library_lookup_runs_unasked_with_a_model_on_this_computer() {
    let mut h = Harness::new();
    h.start();
    assert!(h.session.model_runs_on_this_computer());
    assert_eq!(h.session.approval_mode(), ApprovalMode::AskBeforeChanges);
    let ws = h.workspace();
    h.confirm(
        "l1",
        lookup(&ws, "lokalbot-cli search \"design review\" --limit 5"),
    );
    assert!(h.session.pending_approvals().is_empty());
    assert_eq!(h.last_line()["id"], "l1");
    assert_eq!(h.last_line()["confirmed"], true);
    h.confirm("l2", lookup(&ws, "lokalbot-cli list > notes.md"));
    assert_eq!(h.session.pending_approvals().len(), 1);
    h.session.shutdown();
    assert!(!h.session.model_runs_on_this_computer());
}

#[test]
fn a_library_lookup_asks_when_the_model_is_not_on_this_computer() {
    let mut h = Harness::new();
    let plan = SubscriptionPlan::ChatGpt;
    plan.set_approved(&mut h.env.settings.write(), true);
    *h.launcher.plan.lock() = Some(plan);
    h.start();
    assert!(!h.session.model_runs_on_this_computer());
    let ws = h.workspace();
    h.confirm("l1", lookup(&ws, "lokalbot-cli brief"));
    assert_eq!(h.session.pending_approvals().len(), 1);
    assert_eq!(h.session.pending_approvals()[0].id, "l1");
    h.session
        .set_approval_mode(ApprovalMode::ApproveReadsAndEdits);
    assert_eq!(h.session.pending_approvals().len(), 1);
    h.session.set_approval_mode(ApprovalMode::FullAccess);
    assert!(h.session.pending_approvals().is_empty());
    assert_eq!(h.last_line()["confirmed"], true);
    h.session.set_approval_mode(ApprovalMode::AskBeforeChanges);
}

#[test]
fn send_now_steers_a_working_task_and_sends_on_a_ready_one() {
    let mut h = Harness::new();
    h.send("first");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    h.session.draft = "second".into();
    h.session.submit(false);
    h.session.draft = "third".into();
    h.session.submit(false);
    let third = h.session.queued_prompts[1].id;
    h.session.send_queued_now(third);
    let line = h.last_line();
    assert_eq!(line["type"], "steer");
    assert_eq!(line["message"], "third");
    let left: Vec<&str> = h
        .session
        .queued_prompts
        .iter()
        .map(|p| p.text.as_str())
        .collect();
    assert_eq!(left, ["second"]);
    h.ack(true);
    h.event(r#"{"type":"message_end","message":{"role":"assistant","content":[],"stopReason":"error","errorMessage":"502 Bad Gateway"}}"#);
    h.event(r#"{"type":"agent_settled"}"#);
    assert!(h.session.queue_is_paused);
    let second = h.session.queued_prompts[0].id;
    h.session.send_queued_now(second);
    let line = h.last_line();
    assert_eq!(line["type"], "prompt");
    assert_eq!(line["message"], "second");
    assert!(h.session.queued_prompts.is_empty());
}

#[test]
fn send_now_starts_an_idle_task_with_that_message_first() {
    let mut h = Harness::new();
    h.session.restore_queue(vec![
        crate::tasks::QueuedPrompt::new("one", Vec::new()),
        crate::tasks::QueuedPrompt::new("two", Vec::new()),
    ]);
    let two = h.session.queued_prompts[1].id;
    h.session.send_queued_now(two);
    h.pump();
    let line = h.last_line();
    assert_eq!(line["type"], "prompt");
    assert_eq!(line["message"], "two");
    let left: Vec<&str> = h
        .session
        .queued_prompts
        .iter()
        .map(|p| p.text.as_str())
        .collect();
    assert_eq!(left, ["one"]);
}

#[test]
fn stop_marks_the_turn_stopped_until_the_next_message() {
    let mut h = Harness::new();
    h.send("first");
    h.ack(true);
    assert!(!h.session.was_stopped());
    h.event(r#"{"type":"agent_start"}"#);
    h.session.abort();
    assert!(h.session.was_stopped());
    h.ack(true);
    h.event(r#"{"type":"agent_settled"}"#);
    assert!(h.session.was_stopped());
    h.send("again");
    assert!(!h.session.was_stopped());
}

#[test]
fn a_write_remembers_whether_its_file_was_there() {
    let mut h = Harness::new();
    h.start();
    std::fs::write(h.session.workspace.join("old.md"), "x").unwrap();
    h.event(r#"{"type":"agent_start"}"#);
    h.event(r#"{"type":"tool_execution_start","toolCallId":"w1","toolName":"write","args":{"path":"old.md","content":"y"}}"#);
    h.event(r#"{"type":"tool_execution_start","toolCallId":"w2","toolName":"write","args":{"path":"@new.md","content":"y"}}"#);
    h.event(r#"{"type":"tool_execution_start","toolCallId":"r1","toolName":"read","args":{"path":"old.md"}}"#);
    assert_eq!(h.session.write_target_existed("w1"), Some(true));
    assert_eq!(h.session.write_target_existed("w2"), Some(false));
    assert_eq!(h.session.write_target_existed("r1"), None);
}

#[test]
fn an_approval_names_its_file_and_where_it_sits() {
    let mut h = Harness::new();
    h.start();
    let ws = h.workspace();
    std::fs::write(h.session.workspace.join("there.md"), "x").unwrap();
    h.confirm("w1", file_payload("write", &ws, "there.md"));
    let request = h.session.pending_approvals()[0].clone();
    let file = h.session.approval_file(&request).unwrap();
    assert_eq!(file.target.name, "there.md");
    assert_eq!(file.target.place, crate::presentation::Place::WorkingFolder);
    assert!(file.exists);
    assert!(!file.is_protected);
    let private = h
        .env
        .library
        .paths()
        .root()
        .join("meetings")
        .join("meta.json");
    h.confirm("w2", file_payload("write", &ws, &private.to_string_lossy()));
    let request = h.session.pending_approvals()[1].clone();
    let file = h.session.approval_file(&request).unwrap();
    assert!(file.is_protected);
    assert!(!h.session.can_allow_for_session(&request));
    h.confirm("c1", lookup(&ws, "ls -la"));
    let request = h.session.pending_approvals()[2].clone();
    assert_eq!(h.session.approval_file(&request), None);
}

#[test]
fn revoking_remote_approval_mid_turn_stops_running_task_but_leaves_ready_for_send() {
    let mut h = Harness::new();
    *h.launcher.base_url.lock() = "https://reviewed.example/v1".into();
    h.env
        .settings
        .write()
        .approved_remote_inference_origins
        .push("https://reviewed.example".into());
    h.start();

    h.session.remote_approvals_did_change();
    assert_eq!(h.session.state, SessionState::Ready);

    h.send("Summarize my meetings");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    assert_eq!(h.session.state, SessionState::Running);

    h.env
        .settings
        .write()
        .approved_remote_inference_origins
        .clear();
    h.session.remote_approvals_did_change();
    match &h.session.state {
        SessionState::Failed(message) => {
            assert!(message.contains("https://reviewed.example"), "{message}")
        }
        other => panic!("expected failure after revocation, got {other:?}"),
    }
    assert_eq!(h.session.recovery_action, Some(RecoveryAction::OpenModels));
    assert!(!h.session.has_live_runtime());
    assert_eq!(
        h.session.failed_prompt.as_ref().map(|p| p.text.as_str()),
        Some("Summarize my meetings")
    );

    let mut ready_case = Harness::new();
    *ready_case.launcher.base_url.lock() = "https://reviewed.example/v1".into();
    ready_case
        .env
        .settings
        .write()
        .approved_remote_inference_origins
        .push("https://reviewed.example".into());
    ready_case.start();
    ready_case
        .env
        .settings
        .write()
        .approved_remote_inference_origins
        .clear();
    ready_case.session.remote_approvals_did_change();
    assert_eq!(ready_case.session.state, SessionState::Ready);
    assert!(!ready_case.session.send("Go", Vec::new(), false, false));
    assert!(ready_case.session.composer_error.is_some());
}

#[test]
fn built_in_lease_is_released_between_turns_and_reacquired_per_turn() {
    let mut h = Harness::new();
    *h.launcher.track_leases.lock() = true;
    h.start();
    assert_eq!(
        h.launcher.active_leases.load(Ordering::SeqCst),
        0,
        "an idle ready tab must not pin the built-in model"
    );

    h.send("hello");
    assert_eq!(h.launcher.active_leases.load(Ordering::SeqCst), 1);
    assert_eq!(h.last_line()["type"], "prompt");
    assert_eq!(h.launcher.lease_requests.lock().as_slice(), ["qwen3.5-4b"]);
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    assert_eq!(h.launcher.active_leases.load(Ordering::SeqCst), 1);

    h.event(r#"{"type":"agent_settled"}"#);
    assert_eq!(h.session.state, SessionState::Ready);
    assert_eq!(h.launcher.active_leases.load(Ordering::SeqCst), 0);

    h.send("rejected");
    assert_eq!(h.launcher.active_leases.load(Ordering::SeqCst), 1);
    h.ack(false);
    assert_eq!(h.session.state, SessionState::Ready);
    assert_eq!(h.launcher.active_leases.load(Ordering::SeqCst), 0);

    *h.launcher.hold_lease.lock() = true;
    h.event(r#"{"type":"agent_start"}"#);
    assert_eq!(h.session.state, SessionState::Running);
    assert_eq!(h.launcher.held_leases.lock().len(), 1);
    h.session.draft = "steer while acquiring".into();
    h.session.submit(true);
    assert_eq!(
        h.launcher.held_leases.lock().len(),
        1,
        "AgentStart and Steer share one in-flight lease request"
    );
    for finish in h.launcher.held_leases.lock().drain(..) {
        finish();
    }
    h.pump();
    assert_eq!(h.launcher.active_leases.load(Ordering::SeqCst), 1);
    assert_eq!(h.last_line()["type"], "steer");
    h.ack(true);
    h.event(r#"{"type":"agent_settled"}"#);
    assert_eq!(h.launcher.active_leases.load(Ordering::SeqCst), 0);

    h.session.draft = "aborted while waiting".into();
    h.session.submit(false);
    assert!(h.session.is_waiting_to_send());
    assert!(h.session.is_acquiring_lease());
    h.session.abort();
    assert!(!h.session.is_waiting_to_send());
    assert!(!h.session.is_acquiring_lease());
    assert_eq!(h.session.draft, "aborted while waiting");
    assert!(h.session.queued_prompts.is_empty());
    for finish in h.launcher.held_leases.lock().drain(..) {
        finish();
    }
    h.pump();
    assert_eq!(
        h.launcher.active_leases.load(Ordering::SeqCst),
        0,
        "a late lease after abort must be dropped immediately"
    );
}

#[test]
fn explicitly_stopped_lease_prompt_does_not_auto_execute_after_later_turn() {
    let mut h = Harness::new();
    *h.launcher.track_leases.lock() = true;
    h.start();

    *h.launcher.hold_lease.lock() = true;
    h.session.draft = "stopped prompt".into();
    h.session.submit(false);
    assert!(h.session.is_acquiring_lease());
    h.session.abort();
    assert_eq!(h.session.draft, "stopped prompt");
    assert!(h.session.queued_prompts.is_empty());
    for finish in h.launcher.held_leases.lock().drain(..) {
        finish();
    }
    h.pump();

    *h.launcher.hold_lease.lock() = false;
    h.send("replacement prompt");
    assert_eq!(h.last_line()["message"], "replacement prompt");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    h.event(r#"{"type":"agent_settled"}"#);
    assert_eq!(
        h.lines().iter().filter(|l| l["type"] == "prompt").count(),
        1,
        "explicitly stopped prompt must never auto-execute after a later turn"
    );

    *h.launcher.hold_lease.lock() = true;
    h.session.draft = "stopped with newer draft".into();
    h.session.submit(false);
    h.session.draft = "keep this newer draft".into();
    h.session.abort();
    assert_eq!(h.session.draft, "keep this newer draft");
    assert!(h.session.queued_prompts.is_empty());
    for finish in h.launcher.held_leases.lock().drain(..) {
        finish();
    }
    h.pump();

    *h.launcher.hold_lease.lock() = false;
    h.session.submit(false);
    h.pump();
    assert_eq!(h.last_line()["message"], "keep this newer draft");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    h.event(r#"{"type":"agent_settled"}"#);
    assert!(
        !h.lines()
            .iter()
            .any(|l| l["message"] == "stopped with newer draft")
    );
}

#[test]
fn open_router_data_policy_change_updates_sidecar_immediately() {
    let mut h = Harness::new();
    h.env.settings.write().open_router_data_policy =
        lokalbot_core::settings::OpenRouterDataPolicy::AccountPolicy;
    h.start();
    let read_policy = |h: &Harness| -> String {
        let text = std::fs::read_to_string(h.session.reasoning_level_file()).unwrap();
        serde_json::from_str::<Value>(&text).unwrap()["openRouterDataCollection"]
            .as_str()
            .unwrap()
            .to_string()
    };
    assert_eq!(read_policy(&h), "allow");

    h.env.settings.write().open_router_data_policy =
        lokalbot_core::settings::OpenRouterDataPolicy::PrivateOnly;
    h.session.open_router_data_policy_did_change();
    assert_eq!(read_policy(&h), "deny");

    h.env.settings.write().open_router_data_policy =
        lokalbot_core::settings::OpenRouterDataPolicy::AccountPolicy;
    h.session.open_router_data_policy_did_change();
    assert_eq!(read_policy(&h), "allow");
}

#[test]
fn revoked_attachment_during_lease_wait_is_not_dispatched() {
    let mut h = Harness::new();
    *h.launcher.track_leases.lock() = true;
    h.start();
    assert_eq!(h.launcher.active_leases.load(Ordering::SeqCst), 0);

    let file = h.session.workspace.join("secret-note.md");
    std::fs::write(&file, "Private notes").unwrap();
    let attachment = Attachment::file(&file);

    *h.launcher.hold_lease.lock() = true;
    h.session.draft = "Summarize attached note".into();
    h.session.add_attachment(attachment);
    h.session.submit(false);
    assert!(h.session.is_acquiring_lease());
    assert!(h.lines().is_empty());

    std::fs::remove_file(&file).unwrap();
    for finish in h.launcher.held_leases.lock().drain(..) {
        finish();
    }
    h.pump();

    assert!(
        h.lines().is_empty(),
        "a revoked attachment must never be sent to pi after waiting for a lease"
    );
    assert!(h.session.composer_error.is_some());
    assert_eq!(h.session.state, SessionState::Ready);
    assert_eq!(h.launcher.active_leases.load(Ordering::SeqCst), 0);
    assert!(h.session.queue_is_paused);
    assert_eq!(h.session.queued_prompts.len(), 1);
    assert_eq!(h.session.queued_prompts[0].text, "Summarize attached note");
}

#[test]
fn reacquired_lease_with_changed_token_restarts_pi_before_dispatching_prompt() {
    let mut h = Harness::new();
    h.env.settings.write().built_in_model_id = "qwen3.5-4b".into();
    *h.launcher.track_leases.lock() = true;
    *h.launcher.api_key.lock() = Some("token-1".into());
    *h.launcher.lease_token.lock() = Some("token-1".into());
    h.start();
    assert_eq!(h.launcher.requests.lock().len(), 1);
    assert_eq!(h.launcher.active_leases.load(Ordering::SeqCst), 0);

    std::fs::create_dir_all(h.env.dirs.sessions()).unwrap();
    let exact_session = h.env.dirs.sessions().join("exact-task.jsonl");
    std::fs::write(
        &exact_session,
        format!(
            "{}\n{}\n",
            serde_json::json!({"type": "session", "id": "exact", "cwd": h.workspace()}),
            serde_json::json!({"type": "message", "id": "u1", "parentId": null, "message": {"role": "user", "content": "first turn"}}),
        ),
    )
    .unwrap();
    h.session.active_session_file = Some(exact_session.clone());

    h.send("first turn");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    h.event(r#"{"type":"agent_settled"}"#);
    assert_eq!(h.launcher.active_leases.load(Ordering::SeqCst), 0);
    let sent_after_first = h.lines().len();

    *h.launcher.lease_token.lock() = Some("token-2".into());
    *h.launcher.api_key.lock() = Some("token-2".into());
    *h.launcher.hold.lock() = true;
    h.send("second turn");

    assert_eq!(
        h.lines().len(),
        sent_after_first,
        "stale pi must never receive a prompt when the lease token changed"
    );
    assert_eq!(h.launcher.requests.lock().len(), 2);
    assert_eq!(
        h.launcher.requests.lock()[1].session,
        SessionChoice::Saved(exact_session)
    );
    assert_eq!(h.session.state, SessionState::Starting);
    assert_eq!(h.session.queued_prompts.len(), 1);
    assert_eq!(h.session.queued_prompts[0].text, "second turn");

    for finish in h.launcher.held.lock().drain(..) {
        finish();
    }
    h.pump();

    assert_eq!(h.launcher.clients.lock().len(), 2);
    assert_eq!(h.session.state, SessionState::Running);
    assert!(h.session.queued_prompts.is_empty());
    assert_eq!(h.last_line()["type"], "prompt");
    assert_eq!(h.last_line()["message"], "second turn");
}

#[test]
fn token_recovery_fails_cleanly_when_session_file_is_unavailable() {
    let mut h = Harness::new();
    h.env.settings.write().built_in_model_id = "qwen3.5-4b".into();
    *h.launcher.track_leases.lock() = true;
    *h.launcher.api_key.lock() = Some("token-1".into());
    *h.launcher.lease_token.lock() = Some("token-1".into());
    h.start();

    std::fs::create_dir_all(h.env.dirs.sessions()).unwrap();
    std::fs::write(
        h.env.dirs.sessions().join("unrelated-task.jsonl"),
        format!(
            "{}\n{}\n",
            serde_json::json!({"type": "session", "id": "other", "cwd": h.workspace()}),
            serde_json::json!({"type": "message", "id": "u1", "parentId": null, "message": {"role": "user", "content": "other task"}}),
        ),
    )
    .unwrap();
    assert!(h.session.can_resume_previous_session());

    h.send("first turn");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    h.event(r#"{"type":"agent_settled"}"#);
    let sent_after_first = h.lines().len();

    *h.launcher.lease_token.lock() = Some("token-2".into());
    h.send("second turn");

    assert_eq!(
        h.launcher.requests.lock().len(),
        1,
        "must not fall back to ContinueRecent and attach to another task"
    );
    assert_eq!(h.lines().len(), sent_after_first);
    assert!(matches!(h.session.state, SessionState::Failed(_)));
    assert_eq!(h.session.recovery_action, Some(RecoveryAction::Restart));
    assert!(h.session.queue_is_paused);
    assert_eq!(h.session.queued_prompts.len(), 1);
    assert_eq!(h.session.queued_prompts[0].text, "second turn");
}

#[test]
fn token_recovery_refuses_to_forward_local_prompt_after_switching_to_remote_model() {
    let mut h = Harness::new();
    h.env.settings.write().built_in_model_id = "qwen3.5-4b".into();
    *h.launcher.track_leases.lock() = true;
    *h.launcher.api_key.lock() = Some("token-1".into());
    *h.launcher.lease_token.lock() = Some("token-1".into());
    h.start();

    std::fs::create_dir_all(h.env.dirs.sessions()).unwrap();
    let exact_session = h.env.dirs.sessions().join("local-task.jsonl");
    std::fs::write(
        &exact_session,
        format!(
            "{}\n{}\n",
            serde_json::json!({"type": "session", "id": "local", "cwd": h.workspace()}),
            serde_json::json!({"type": "message", "id": "u1", "parentId": null, "message": {"role": "user", "content": "local turn"}}),
        ),
    )
    .unwrap();
    h.session.active_session_file = Some(exact_session);

    h.send("local turn");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    h.event(r#"{"type":"agent_settled"}"#);

    {
        let mut settings = h.env.settings.write();
        settings.summarizer_backend = lokalbot_core::settings::SummarizerBackend::OpenAICompatible;
        settings.openai_base_url = "https://openrouter.ai/api/v1".into();
        settings.openai_model = "z-ai/glm-5.3".into();
        settings
            .approved_remote_inference_origins
            .push("https://openrouter.ai".into());
    }
    *h.launcher.lease_token.lock() = Some("token-2".into());
    h.send("private local prompt");

    assert_eq!(
        h.launcher.requests.lock().len(),
        1,
        "must never silently restart a local task onto a newly chosen remote model"
    );
    assert!(matches!(h.session.state, SessionState::Failed(_)));
    assert_eq!(h.session.recovery_action, Some(RecoveryAction::OpenModels));
    assert!(h.session.queue_is_paused);
    assert_eq!(h.session.queued_prompts.len(), 1);
    assert_eq!(h.session.queued_prompts[0].text, "private local prompt");
}

#[test]
fn agent_start_reacquisition_with_changed_token_fails_instead_of_leaving_stale_pi() {
    let mut h = Harness::new();
    h.env.settings.write().built_in_model_id = "qwen3.5-4b".into();
    *h.launcher.track_leases.lock() = true;
    *h.launcher.api_key.lock() = Some("token-1".into());
    *h.launcher.lease_token.lock() = Some("token-1".into());
    h.start();
    assert_eq!(h.launcher.active_leases.load(Ordering::SeqCst), 0);

    *h.launcher.lease_token.lock() = Some("token-2".into());
    h.event(r#"{"type":"agent_start"}"#);

    assert!(matches!(h.session.state, SessionState::Failed(_)));
    assert_eq!(h.session.recovery_action, Some(RecoveryAction::Restart));
    assert!(!h.session.has_live_runtime());
    assert_eq!(
        h.launcher.active_leases.load(Ordering::SeqCst),
        0,
        "stale-token AgentStart reacquisition must drop the lease and fail cleanly"
    );
}

#[test]
fn pending_prompt_survives_lease_failure_newer_draft_and_shutdown() {
    let mut h = Harness::new();
    *h.launcher.track_leases.lock() = true;
    h.start();

    *h.launcher.hold_lease.lock() = true;
    *h.launcher.lease_failure.lock() = Some("server failed".into());
    h.session.draft = "first pending prompt".into();
    h.session.submit(false);
    assert!(h.session.is_acquiring_lease());
    assert!(h.session.draft.is_empty());

    h.session.draft = "newer composer draft".into();
    for finish in h.launcher.held_leases.lock().drain(..) {
        finish();
    }
    h.pump();

    assert_eq!(h.session.draft, "newer composer draft");
    assert_eq!(h.session.composer_error.as_deref(), Some("server failed"));
    assert!(h.session.queue_is_paused);
    assert_eq!(h.session.queued_prompts.len(), 1);
    assert_eq!(h.session.queued_prompts[0].text, "first pending prompt");

    *h.launcher.lease_failure.lock() = None;
    h.session.draft = "second pending prompt".into();
    h.session.submit(false);
    assert!(h.session.is_acquiring_lease());
    h.session.shutdown();

    assert_eq!(h.session.state, SessionState::Idle);
    assert!(h.session.queue_is_paused);
    let texts: Vec<&str> = h
        .session
        .queued_prompts
        .iter()
        .map(|p| p.text.as_str())
        .collect();
    assert_eq!(texts, ["second pending prompt", "first pending prompt"]);
}

#[test]
fn rejected_steer_after_agent_settled_releases_model_lease() {
    let mut h = Harness::new();
    *h.launcher.track_leases.lock() = true;
    h.start();

    h.send("first turn");
    h.ack(true);
    h.event(r#"{"type":"agent_start"}"#);
    assert_eq!(h.launcher.active_leases.load(Ordering::SeqCst), 1);

    h.session.draft = "late steer".into();
    h.session.submit(true);
    assert!(h.session.is_sending);
    assert_eq!(h.last_line()["type"], "steer");

    h.event(r#"{"type":"agent_settled"}"#);
    assert_eq!(h.session.state, SessionState::Ready);
    assert!(h.session.is_sending);

    h.ack(false);
    assert_eq!(h.session.state, SessionState::Ready);
    assert!(!h.session.is_sending);
    assert_eq!(
        h.launcher.active_leases.load(Ordering::SeqCst),
        0,
        "a steer rejected after AgentSettled must release the model lease"
    );
}
