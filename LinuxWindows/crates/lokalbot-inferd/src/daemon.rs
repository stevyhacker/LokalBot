use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, anyhow};
use lokalbot_infer_ipc::{
    DaemonMarker, IpcHandler, IpcServerHandle, LoopbackHttpHandle, LoopbackHttpServer,
    UnixIpcServer, generate_bearer_token, remove_marker_if_pid, write_marker,
};
use lokalbot_infer_proto::ABI_VERSION;

#[derive(Clone, Debug)]
pub struct DaemonConfig {
    pub socket_path: PathBuf,
    pub marker_path: PathBuf,
    pub http_port: Option<u16>,
    pub owner_pid: u32,
    pub authentication_token: Option<String>,
}

pub struct RunningDaemon {
    marker_path: PathBuf,
    pid: u32,
    token: String,
    shutdown: Arc<AtomicBool>,
    ipc: Option<IpcServerHandle>,
    http: Option<LoopbackHttpHandle>,
}

impl RunningDaemon {
    pub fn start<H: IpcHandler>(
        config: DaemonConfig,
        shutdown: Arc<AtomicBool>,
        handler: Arc<H>,
    ) -> Result<Self> {
        let token = match config.authentication_token {
            Some(tok)
                if tok.is_empty()
                    || tok.trim() != tok
                    || tok.bytes().any(|b| b.is_ascii_control()) =>
            {
                return Err(anyhow!(
                    "authentication token must be non-empty without surrounding whitespace or control characters"
                ));
            }
            Some(tok) => tok,
            None => generate_bearer_token(),
        };
        let ipc = if cfg!(unix) {
            Some(UnixIpcServer::bind(
                config.socket_path.clone(),
                token.clone(),
                Arc::clone(&shutdown),
                Arc::clone(&handler),
            )?)
        } else {
            None
        };
        let http = match config.http_port {
            Some(port) => Some(LoopbackHttpServer::bind_localhost(
                port,
                token.clone(),
                Arc::clone(&shutdown),
                Arc::clone(&handler),
            )?),
            None => None,
        };
        let pid = std::process::id();
        let marker = DaemonMarker {
            pid,
            owner_pid: config.owner_pid,
            abi_version: ABI_VERSION,
            backend_id: handler.backend_id(),
            socket_path: ipc
                .as_ref()
                .map_or(config.socket_path, |handle| handle.socket_path().to_owned()),
            http_port: http.as_ref().map(|h| h.addr().port()),
            authentication_token: token.clone(),
        };
        write_marker(&config.marker_path, &marker)?;
        Ok(Self {
            marker_path: config.marker_path,
            pid,
            token,
            shutdown,
            ipc,
            http,
        })
    }

    pub fn token(&self) -> &str {
        &self.token
    }

    pub fn marker_path(&self) -> &Path {
        &self.marker_path
    }

    pub fn http_port(&self) -> Option<u16> {
        self.http.as_ref().map(|h| h.addr().port())
    }

    pub fn is_shutdown(&self) -> bool {
        self.shutdown.load(Ordering::Acquire)
    }

    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        if let Some(mut http) = self.http.take() {
            http.stop();
        }
        if let Some(mut ipc) = self.ipc.take() {
            ipc.stop();
        }
        remove_marker_if_pid(&self.marker_path, self.pid);
    }
}

impl Drop for RunningDaemon {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::TcpStream;

    use super::*;
    use crate::engine::UnifiedEngine;
    use lokalbot_infer_core::MemoryPlatform;
    use lokalbot_infer_ggml::{GgmlBackend, HardwareProfile, InMemoryGgmlExecutor};
    use lokalbot_infer_ipc::read_marker;

    #[cfg(unix)]
    #[test]
    fn long_unix_paths_use_a_private_socket_and_keep_the_original_lock() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let config = DaemonConfig {
            socket_path: dir.path().join("long-path-".repeat(12)).join("infer.sock"),
            marker_path: dir.path().join("pid.json"),
            http_port: None,
            owner_pid: std::process::id(),
            authentication_token: None,
        };
        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4", 24_576),
            InMemoryGgmlExecutor::default(),
        );
        let engine = Arc::new(
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap(),
        );
        let mut daemon =
            RunningDaemon::start(config.clone(), engine.shutdown_flag(), Arc::clone(&engine))
                .unwrap();
        let socket = read_marker(&config.marker_path).unwrap().socket_path;
        assert_ne!(socket, config.socket_path);
        let parent = socket.parent().unwrap();
        assert_eq!(
            parent.metadata().unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            socket.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(RunningDaemon::start(config, engine.shutdown_flag(), Arc::clone(&engine)).is_err());
        let client = lokalbot_infer_ipc::IpcClient::connect_unix(&socket, daemon.token()).unwrap();
        assert_eq!(client.backend_id(), "lokalbot-infer-ggml");
        drop(client);
        daemon.stop();
        assert!(!parent.exists());
    }

    #[test]
    fn daemon_serves_unix_ipc_prefix_anchors_and_loopback_http_together() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("lokalbot-inferd.sock");
        let marker = dir.path().join("lokalbot-inferd.pid.json");

        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4 Pro", 24_576),
            InMemoryGgmlExecutor::default(),
        );
        let engine = Arc::new(
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap(),
        );
        let shutdown = engine.shutdown_flag();
        let mut daemon = RunningDaemon::start(
            DaemonConfig {
                socket_path: sock.clone(),
                marker_path: marker.clone(),
                http_port: Some(0),
                owner_pid: std::process::id(),
                authentication_token: None,
            },
            shutdown,
            Arc::clone(&engine),
        )
        .unwrap();

        let recorded = read_marker(&marker).unwrap();
        assert_eq!(recorded.pid, std::process::id());
        let http_port = daemon.http_port().unwrap();
        assert_eq!(recorded.http_port, Some(http_port));

        #[cfg(unix)]
        {
            use lokalbot_infer_proto::{
                GrammarKind, GrammarSpec, InferEventKind, InferFlags, InferRequest, Priority, Role,
                SamplingParams, ThinkingMode,
            };

            let mut client =
                lokalbot_infer_ipc::IpcClient::connect_unix(&sock, daemon.token()).unwrap();
            assert_eq!(client.backend_id(), "lokalbot-infer-ggml");

            let req = InferRequest {
                request_id: 1,
                role: Role::Think,
                priority: Priority::Processing,
                model_id: "qwen4-35b-a3b".into(),
                model_path: "/models/qwen4.gguf".into(),
                projector_path: None,
                prompt: "Alice and Bob agreed to ship the migration on Friday".into(),
                messages: Vec::new(),
                conversation_id: None,
                shared_prefix_key: Some("meeting-123".into()),
                shared_prefix_bytes: 52,
                grammar: GrammarSpec {
                    kind: GrammarKind::JsonSchema,
                    payload: Some(r#"{"type":"object"}"#.into()),
                },
                max_answer_tokens: 256,
                thinking_mode: ThinkingMode::HardOff,
                sampling: SamplingParams::default(),
                flags: InferFlags::default(),
                ..Default::default()
            };
            let first = client.submit_collect(req.clone()).unwrap();
            let first_text: String = first
                .iter()
                .filter(|e| e.kind == InferEventKind::AnswerDelta)
                .map(|e| e.text.as_str())
                .collect();
            let parsed: serde_json::Value = serde_json::from_str(&first_text).unwrap();
            assert_eq!(parsed, serde_json::json!({"ok": true}));
            assert_eq!(first.last().unwrap().kind, InferEventKind::Done);
            assert_eq!(first.last().unwrap().stats.cached_tokens, 0);

            let mut second_req = req;
            second_req.request_id = 2;
            let second = client.submit_collect(second_req).unwrap();
            assert!(second.last().unwrap().stats.cached_tokens > 0);

            let spec_req = InferRequest {
                request_id: 3,
                role: Role::Think,
                priority: Priority::Interactive,
                model_id: "qwen4-35b-a3b".into(),
                model_path: "/models/qwen4.gguf".into(),
                projector_path: None,
                prompt: "alpha beta gamma delta epsilon alpha beta gamma".into(),
                messages: Vec::new(),
                conversation_id: None,
                shared_prefix_key: None,
                shared_prefix_bytes: 0,
                grammar: GrammarSpec::default(),
                max_answer_tokens: 16,
                thinking_mode: ThinkingMode::HardOff,
                sampling: SamplingParams::default(),
                flags: InferFlags(InferFlags::ENABLE_SPECULATIVE),
                ..Default::default()
            };
            let spec_events = client.submit_collect(spec_req).unwrap();
            assert_eq!(spec_events.last().unwrap().kind, InferEventKind::Done);
        }

        let chat_body = r#"{"model":"qwen4-35b-a3b","messages":[{"role":"user","content":"Return JSON"}],"chat_template_kwargs":{"enable_thinking":false},"response_format":{"type":"json_schema","json_schema":{"name":"test","schema":{"type":"object"}}}}"#;
        let mut chat_stream = TcpStream::connect(("127.0.0.1", http_port)).unwrap();
        let chat_req = format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{chat_body}",
            daemon.token(),
            chat_body.len()
        );
        chat_stream.write_all(chat_req.as_bytes()).unwrap();
        let mut chat_resp = String::new();
        chat_stream.read_to_string(&mut chat_resp).unwrap();
        assert!(chat_resp.starts_with("HTTP/1.1 200"));
        let json_body = chat_resp.split("\r\n\r\n").nth(1).unwrap();
        let payload: serde_json::Value = serde_json::from_str(json_body).unwrap();
        let content = payload["choices"][0]["message"]["content"]
            .as_str()
            .unwrap();
        let parsed_http: serde_json::Value = serde_json::from_str(content).unwrap();
        assert_eq!(parsed_http, serde_json::json!({"ok": true}));

        let mut stream = TcpStream::connect(("127.0.0.1", http_port)).unwrap();
        let req = format!(
            "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\n\r\n",
            daemon.token()
        );
        stream.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        assert!(resp.starts_with("HTTP/1.1 200"));
        assert!(resp.contains("qwen4-35b-a3b"));

        daemon.stop();
        assert!(!marker.exists());
    }

    #[test]
    fn preload_shrinks_elastic_cache_and_evicts_lru_model_under_pressure() {
        use lokalbot_infer_core::ModelLoadSpec;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{KvQuant, Role, SpecMode};

        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4", 2_048),
            InMemoryGgmlExecutor::default(),
        );
        let engine =
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 2 * 1_073_741_824).unwrap();
        let _ = engine
            .preload_model(&ModelLoadSpec {
                model_id: "moe-a".into(),
                model_path: PathBuf::from("/nonexistent/moe-a.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 4_096,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::NgramMod,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: Some(700 * 1_048_576),
            })
            .unwrap();
        let snap1 = engine.residency();
        assert_eq!(snap1.residents.len(), 1);
        assert_eq!(snap1.residents[0].elastic_cache_bytes, 700 * 1_048_576);

        let _ = engine
            .preload_model(&ModelLoadSpec {
                model_id: "embed-b".into(),
                model_path: PathBuf::from("/nonexistent/embed-b.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Embedder,
                context_tokens: 2_048,
                kv_quant: KvQuant::Fp16,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();
        let snap2 = engine.residency();
        assert_eq!(snap2.residents.len(), 2);
        let moe_after_shrink = snap2.residents.iter().find(|r| r.id == "moe-a").unwrap();
        assert!(moe_after_shrink.elastic_cache_bytes < 700 * 1_048_576);

        let _ = engine
            .preload_model(&ModelLoadSpec {
                model_id: "model-c".into(),
                model_path: PathBuf::from("/nonexistent/model-c.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 4_096,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: Some(400 * 1_048_576),
            })
            .unwrap();
        let loaded = engine.loaded_models();
        assert!(loaded.contains(&"model-c".to_string()));
        assert!(!loaded.contains(&"moe-a".to_string()));
    }

    #[test]
    fn concurrent_slots_batch_decode_together_and_yield_long_prefill() {
        use std::sync::Barrier;
        use std::thread;
        use std::time::Duration;

        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, GrammarSpec, InferEventKind, InferFlags, InferRequest, Priority, Role,
            SamplingParams, ThinkingMode,
        };

        struct SlowMultiSlotExecutor {
            inner: InMemoryGgmlExecutor,
            prefill_delay: Duration,
            decode_delay: Duration,
            max_batch: usize,
            batched_calls: usize,
            prefill_slots_order: Vec<u16>,
        }

        impl GgmlExecutor for SlowMultiSlotExecutor {
            fn open_model(
                &mut self,
                handle: ModelHandle,
                spec: &ModelLoadSpec,
                budget: &MemoryBudget,
            ) -> Result<()> {
                self.inner.open_model(handle, spec, budget)
            }
            fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
                self.inner.close_model(handle)
            }
            fn tokenize(
                &mut self,
                handle: ModelHandle,
                text: &str,
                add_special: bool,
                parse_special: bool,
            ) -> Result<Vec<i32>> {
                self.inner
                    .tokenize(handle, text, add_special, parse_special)
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                self.inner.token_to_piece(handle, token, special)
            }
            fn is_eog(&self, handle: ModelHandle, token: i32) -> bool {
                self.inner.is_eog(handle, token)
            }
            fn apply_chat_template(
                &self,
                handle: ModelHandle,
                messages: &[ChatMessage],
                add_generation_prompt: bool,
            ) -> Result<String> {
                self.inner
                    .apply_chat_template(handle, messages, add_generation_prompt)
            }
            fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                self.inner.vocab_pieces(handle)
            }
            fn clear_slot_kv(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                self.inner.clear_slot_kv(handle, slot, from_pos)
            }
            fn set_abort_flag(
                &mut self,
                handle: ModelHandle,
                flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                self.inner.set_abort_flag(handle, flag)
            }
            fn evaluate_prefill_chunk(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                request_last_logits: bool,
            ) -> Result<()> {
                self.prefill_slots_order.push(slot.0);
                thread::sleep(self.prefill_delay);
                self.inner.evaluate_prefill_chunk(
                    handle,
                    slot,
                    chunk,
                    pos_start,
                    request_last_logits,
                )
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                let pending = match &step.rows {
                    DecodeRows::Exact { pending_token, .. }
                    | DecodeRows::FrontPrefetch { pending_token, .. } => *pending_token,
                };
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: vec![pending],
                    emitted_token: 3,
                    first_word_confidence: Some(0.9),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: Vec::new(),
                        accepted_prefix: 0,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn step_decode_batch(
                &mut self,
                handle: ModelHandle,
                steps: &[DecodeSlotStep],
                grammar_masks: &[Option<TokenBitmaskRef>],
            ) -> Result<Vec<VerifyOutcome>> {
                if steps.len() > 1 {
                    self.batched_calls += 1;
                }
                self.max_batch = self.max_batch.max(steps.len());
                thread::sleep(self.decode_delay);
                let mut out = Vec::with_capacity(steps.len());
                for (i, step) in steps.iter().enumerate() {
                    let mask = grammar_masks.get(i).and_then(Option::as_ref);
                    out.push(self.step_decode(handle, step, mask)?);
                }
                Ok(out)
            }
            fn save_slot_state(&mut self, handle: ModelHandle, slot: SlotId) -> Result<Vec<u8>> {
                self.inner.save_slot_state(handle, slot)
            }
            fn restore_slot_state(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                state: &[u8],
            ) -> Result<()> {
                self.inner.restore_slot_state(handle, slot, state)
            }
            fn compute_embeddings(
                &mut self,
                handle: ModelHandle,
                inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                self.inner.compute_embeddings(handle, inputs)
            }
            fn encode_media(
                &mut self,
                handle: ModelHandle,
                media: &MediaInput,
                scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                self.inner.encode_media(handle, media, scratch_budget)
            }
        }

        let exec = SlowMultiSlotExecutor {
            inner: InMemoryGgmlExecutor::default(),
            prefill_delay: Duration::from_millis(25),
            decode_delay: Duration::from_millis(8),
            max_batch: 0,
            batched_calls: 0,
            prefill_slots_order: Vec::new(),
        };
        let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
        let engine = Arc::new(
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap(),
        );

        let long_prompt = vec!["meeting"; 1_200].join(" ");
        let barrier = Arc::new(Barrier::new(2));

        let e1 = Arc::clone(&engine);
        let b1 = Arc::clone(&barrier);
        let t1 = thread::spawn(move || {
            let req = InferRequest {
                request_id: 101,
                role: Role::Think,
                priority: Priority::Processing,
                model_id: "qwen4-35b-a3b".into(),
                model_path: "/models/qwen4.gguf".into(),
                projector_path: None,
                prompt: long_prompt,
                messages: Vec::new(),
                conversation_id: None,
                shared_prefix_key: None,
                shared_prefix_bytes: 0,
                grammar: GrammarSpec::default(),
                max_answer_tokens: 8,
                thinking_mode: ThinkingMode::HardOff,
                sampling: SamplingParams::default(),
                flags: InferFlags::default(),
                ..Default::default()
            };
            b1.wait();
            let mut done = false;
            e1.submit(req, &mut |ev| {
                if ev.kind == InferEventKind::Done {
                    done = true;
                }
            })
            .unwrap();
            done
        });

        let e2 = Arc::clone(&engine);
        let b2 = Arc::clone(&barrier);
        let t2 = thread::spawn(move || {
            let req = InferRequest {
                request_id: 102,
                role: Role::Think,
                priority: Priority::Interactive,
                model_id: "qwen4-35b-a3b".into(),
                model_path: "/models/qwen4.gguf".into(),
                projector_path: None,
                prompt: "short urgent prompt".into(),
                messages: Vec::new(),
                conversation_id: None,
                shared_prefix_key: None,
                shared_prefix_bytes: 0,
                grammar: GrammarSpec::default(),
                max_answer_tokens: 16,
                thinking_mode: ThinkingMode::HardOff,
                sampling: SamplingParams::default(),
                flags: InferFlags::default(),
                ..Default::default()
            };
            b2.wait();
            thread::sleep(Duration::from_millis(10));
            let mut done = false;
            e2.submit(req, &mut |ev| {
                if ev.kind == InferEventKind::Done {
                    done = true;
                }
            })
            .unwrap();
            done
        });

        assert!(t1.join().unwrap());
        assert!(t2.join().unwrap());

        let (batched_calls, max_batch, order) = engine.with_backend_ref(|b| {
            let ex = b.executor();
            (
                ex.batched_calls,
                ex.max_batch,
                ex.prefill_slots_order.clone(),
            )
        });
        assert!(
            batched_calls >= 1 && max_batch >= 2,
            "expected multi-slot batched decode, got calls={batched_calls} max_batch={max_batch}"
        );
        let first_interactive = order.iter().position(|&s| s == 0).unwrap();
        let last_processing = order.iter().rposition(|&s| s == 1).unwrap();
        assert!(
            first_interactive < last_processing,
            "expected Interactive slot 0 to preempt Processing slot 1 between 2K prefill chunks: {order:?}"
        );
    }

    #[test]
    fn chat_restores_and_advances_only_matching_user_prefixes_on_hybrid_models() {
        let dir = tempfile::tempdir().unwrap();
        let mut executor = InMemoryGgmlExecutor::default();
        executor.reject_partial_truncate = true;
        let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), executor);
        let engine = Arc::new(
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap(),
        );
        let mut daemon = RunningDaemon::start(
            DaemonConfig {
                socket_path: dir.path().join("infer.sock"),
                marker_path: dir.path().join("marker.json"),
                http_port: Some(0),
                owner_pid: std::process::id(),
                authentication_token: None,
            },
            engine.shutdown_flag(),
            Arc::clone(&engine),
        )
        .unwrap();
        let request = |key: &str, rows: &str, suffix: &str, bytes: usize, reuse: bool| {
            let body = serde_json::json!({
                "model": "qwen3.5",
                "messages": [
                    {"role":"system","content":"Use only the supplied evidence"},
                    {"role":"user","content":format!("{rows}\n\n{suffix}")}
                ],
                "max_tokens": 4,
                "x_lokalbot_prefix_key": key,
                "x_lokalbot_user_prefix_bytes": bytes,
                "cache_prompt": reuse
            })
            .to_string();
            let mut stream =
                TcpStream::connect(("127.0.0.1", daemon.http_port().unwrap())).unwrap();
            write!(stream, "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{body}", daemon.token(), body.len()).unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            let json: serde_json::Value =
                serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
            json["usage"]["prompt_tokens_details"]["cached_tokens"]
                .as_u64()
                .unwrap()
        };
        let submit =
            |key: &str, rows: &str, suffix: &str| request(key, rows, suffix, rows.len(), true);
        let rows = "Željka will deliver the release notes on Friday. ".repeat(48);
        let extended = format!("{rows}Observation: {}", "checks passed ".repeat(64));
        assert_eq!(submit("ask", &rows, "Choose the next tool"), 0);
        let reused = submit("ask", &extended, "Continue");
        assert_eq!(reused, 384);
        assert_eq!(submit("ask", &extended, "Give the final answer"), 512);
        assert_eq!(request("ask", &extended, "Bad cut", 1, true), 0);
        assert_eq!(request("ask", &extended, "Too long", usize::MAX, true), 0);
        assert_eq!(
            request("ask", &extended, "Opt out", extended.len(), false),
            0
        );
        assert_eq!(submit("ask", &extended, "Try again"), 512);
        assert_eq!(
            request("ask", &extended, "Shorter boundary", rows.len(), true),
            0
        );
        assert_eq!(submit("ask", &extended, "Grow again"), reused);
        assert_eq!(submit("notes", &extended, "Extract actions"), 0);
        assert_eq!(submit("notes", &format!("Edited {extended}"), "Retry"), 0);
        assert_eq!(engine.with_backend_ref(|backend| backend.anchor_count()), 2);
        daemon.stop();
    }

    #[test]
    fn unkeyed_autocomplete_reuses_slot_kv_and_hybrid_checkpoints() {
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            GrammarSpec, InferEventKind, InferFlags, InferRequest, InferStats, Priority, Role,
            SamplingParams, ThinkingMode,
        };

        for reject_partial in [false, true] {
            let mut exec = InMemoryGgmlExecutor::default();
            exec.reject_partial_truncate = reject_partial;
            let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
            let engine =
                UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824)
                    .unwrap();

            let make_req = |id: u64, prompt: &str| InferRequest {
                request_id: id,
                role: Role::Autocomplete,
                priority: Priority::Autocomplete,
                model_id: "lfm2.5-1.2b".into(),
                model_path: "/models/lfm2.5.gguf".into(),
                projector_path: None,
                prompt: prompt.into(),
                messages: Vec::new(),
                conversation_id: None,
                shared_prefix_key: None,
                shared_prefix_bytes: 0,
                grammar: GrammarSpec::default(),
                max_answer_tokens: 4,
                thinking_mode: ThinkingMode::HardOff,
                sampling: SamplingParams::default(),
                flags: InferFlags::default(),
                ..Default::default()
            };

            let run = |req: InferRequest| -> InferStats {
                let mut stats = InferStats::default();
                engine
                    .submit(req, &mut |ev| {
                        if ev.kind == InferEventKind::Done {
                            stats = ev.stats;
                        }
                    })
                    .unwrap();
                stats
            };

            let base_prompt = "Hi team following up on our Tuesday architecture review we decided";
            let s1 = run(make_req(1, base_prompt));
            assert_eq!(s1.cached_tokens, 0);
            assert_eq!(s1.prompt_tokens, 11);

            let s2 = run(make_req(2, base_prompt));
            assert_eq!(s2.cached_tokens, 10);

            let extended =
                "Hi team following up on our Tuesday architecture review we decided to ship";
            let s3 = run(make_req(3, extended));
            assert!(s3.cached_tokens >= 10);

            let retyped =
                "Hi team following up on our Tuesday architecture review we decided to launch";
            let s4 = run(make_req(4, retyped));
            assert!(s4.cached_tokens >= 10);
            assert_eq!(engine.with_backend_ref(|backend| backend.anchor_count()), 0);
            assert_eq!(
                engine.with_backend_ref(|backend| backend.executor().prefill_chunks_executed),
                usize::from(reject_partial)
            );
            let unrelated = "Unrelated text for a new suggestion";
            let mut warm = make_req(5, unrelated);
            warm.prefill_only = true;
            warm.max_answer_tokens = 0;
            let prefill = run(warm);
            assert_eq!(prefill.cached_tokens, 0);
            assert_eq!(prefill.generated_tokens, 0);
            assert_eq!(
                run(make_req(6, unrelated)).cached_tokens,
                prefill.prompt_tokens - 1
            );

            let long = "context ".repeat(3_800);
            assert_eq!(run(make_req(7, &long)).cached_tokens, 0);
            for id in 8..=10 {
                assert!(run(make_req(id, &format!("{long}edit {id}"))).cached_tokens >= 3_799);
            }
            assert_eq!(run(make_req(11, base_prompt)).cached_tokens, 0);

            let draft = "memo ".repeat(3_800);
            let mut single = make_req(12, &draft);
            single.max_answer_tokens = 1;
            assert_eq!(run(single).cached_tokens, 0);
            assert_eq!(
                run(make_req(13, &format!("{draft}first edit"))).cached_tokens,
                3_800
            );
            assert!(run(make_req(14, &format!("{draft}retyped edit"))).cached_tokens >= 3_799);
            assert_eq!(run(make_req(15, &long)).cached_tokens, 0);
        }
    }

    #[test]
    fn evicted_prefix_anchors_free_backend_state_bytes() {
        use lokalbot_infer_core::{
            DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget, ModelHandle, ModelLoadSpec,
            SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferRequest, Priority, Role, ThinkingMode,
        };

        struct LargeStateExecutor {
            inner: InMemoryGgmlExecutor,
            state_size: usize,
        }

        impl GgmlExecutor for LargeStateExecutor {
            fn open_model(
                &mut self,
                handle: ModelHandle,
                spec: &ModelLoadSpec,
                budget: &MemoryBudget,
            ) -> Result<()> {
                self.inner.open_model(handle, spec, budget)
            }
            fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
                self.inner.close_model(handle)
            }
            fn tokenize(
                &mut self,
                handle: ModelHandle,
                text: &str,
                add_special: bool,
                parse_special: bool,
            ) -> Result<Vec<i32>> {
                self.inner
                    .tokenize(handle, text, add_special, parse_special)
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                self.inner.token_to_piece(handle, token, special)
            }
            fn is_eog(&self, handle: ModelHandle, token: i32) -> bool {
                self.inner.is_eog(handle, token)
            }
            fn apply_chat_template(
                &self,
                handle: ModelHandle,
                messages: &[ChatMessage],
                add_generation_prompt: bool,
            ) -> Result<String> {
                self.inner
                    .apply_chat_template(handle, messages, add_generation_prompt)
            }
            fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                self.inner.vocab_pieces(handle)
            }
            fn clear_slot_kv(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                self.inner.clear_slot_kv(handle, slot, from_pos)
            }
            fn set_abort_flag(
                &mut self,
                handle: ModelHandle,
                flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                self.inner.set_abort_flag(handle, flag)
            }
            fn evaluate_prefill_chunk(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                request_last_logits: bool,
            ) -> Result<()> {
                self.inner.evaluate_prefill_chunk(
                    handle,
                    slot,
                    chunk,
                    pos_start,
                    request_last_logits,
                )
            }
            fn step_decode(
                &mut self,
                handle: ModelHandle,
                step: &DecodeSlotStep,
                grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                self.inner.step_decode(handle, step, grammar_mask)
            }
            fn save_slot_state(&mut self, _handle: ModelHandle, _slot: SlotId) -> Result<Vec<u8>> {
                Ok(vec![7u8; self.state_size])
            }
            fn restore_slot_state(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _state: &[u8],
            ) -> Result<()> {
                Ok(())
            }
            fn compute_embeddings(
                &mut self,
                handle: ModelHandle,
                inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                self.inner.compute_embeddings(handle, inputs)
            }
            fn encode_media(
                &mut self,
                handle: ModelHandle,
                media: &MediaInput,
                scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                self.inner.encode_media(handle, media, scratch_budget)
            }
        }

        let exec = LargeStateExecutor {
            inner: InMemoryGgmlExecutor::default(),
            state_size: 40 * 1_048_576,
        };
        let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 512), exec);
        let engine =
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 512 * 1_048_576).unwrap();

        for i in 0..4u64 {
            let req = InferRequest {
                request_id: i + 1,
                role: Role::Think,
                priority: Priority::Processing,
                model_id: "qwen4-35b-a3b".into(),
                model_path: "/models/qwen4.gguf".into(),
                prompt: format!("meeting {i} transcript notes and action items"),
                shared_prefix_key: Some(format!("meeting-{i}")),
                shared_prefix_bytes: 24,
                max_answer_tokens: 4,
                thinking_mode: ThinkingMode::HardOff,
                ..Default::default()
            };
            engine
                .submit(req, &mut |ev| {
                    let _ = ev.kind == InferEventKind::Done;
                })
                .unwrap();
        }
        let (count, bytes) = engine.with_backend_ref(|b| (b.anchor_count(), b.anchor_bytes()));
        assert_eq!(
            count, 1,
            "expected older 40 MiB anchors evicted under 64 MiB budget"
        );
        assert_eq!(bytes, 40 * 1_048_576);
    }

    #[test]
    fn split_utf8_thinking_budget_and_gemma_markers_work_end_to_end() {
        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, ThinkingDialect, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferFlags, InferRequest, InferStats, Priority, Role,
            ThinkingMode,
        };

        struct ScriptedExecutor {
            vocab: Vec<Vec<u8>>,
            script: Vec<i32>,
            cursor: usize,
            dialect: ThinkingDialect,
        }

        impl GgmlExecutor for ScriptedExecutor {
            fn open_model(
                &mut self,
                _handle: ModelHandle,
                _spec: &ModelLoadSpec,
                _budget: &MemoryBudget,
            ) -> Result<()> {
                Ok(())
            }
            fn close_model(&mut self, _handle: ModelHandle) -> Result<()> {
                Ok(())
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                if text == "<|channel>thought\n" {
                    return Ok(vec![1, 2, 3]);
                }
                if text == "<channel|>" {
                    return Ok(vec![5]);
                }
                Ok(vec![10, 11])
            }
            fn token_to_bytes(
                &mut self,
                _handle: ModelHandle,
                token: i32,
                _special: bool,
            ) -> Result<Vec<u8>> {
                Ok(self.vocab.get(token as usize).cloned().unwrap_or_default())
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                Ok(
                    String::from_utf8_lossy(&self.token_to_bytes(handle, token, special)?)
                        .into_owned(),
                )
            }
            fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
                token == 0
            }
            fn apply_chat_template(
                &self,
                _handle: ModelHandle,
                _messages: &[ChatMessage],
                _add_generation_prompt: bool,
            ) -> Result<String> {
                Ok("<|turn>user\nhi<turn|>\n<|turn>model\n".into())
            }
            fn vocab_pieces(&mut self, _handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                Ok(Arc::new(
                    self.vocab
                        .iter()
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .collect(),
                ))
            }
            fn vocab_token_bytes(&mut self, _handle: ModelHandle) -> Result<Arc<Vec<Vec<u8>>>> {
                Ok(Arc::new(self.vocab.clone()))
            }
            fn thinking_dialect_override(&self, _handle: ModelHandle) -> Option<ThinkingDialect> {
                Some(self.dialect)
            }
            fn clear_slot_kv(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _from_pos: u32,
            ) -> Result<()> {
                Ok(())
            }
            fn set_abort_flag(
                &mut self,
                _handle: ModelHandle,
                _flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                Ok(())
            }
            fn evaluate_prefill_chunk(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _chunk: &[i32],
                _pos_start: u32,
                _request_last_logits: bool,
            ) -> Result<()> {
                Ok(())
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                let pending = match &step.rows {
                    DecodeRows::Exact { pending_token, .. }
                    | DecodeRows::FrontPrefetch { pending_token, .. } => *pending_token,
                };
                let tok = self.script.get(self.cursor).copied().unwrap_or(0);
                self.cursor += 1;
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: vec![pending],
                    emitted_token: tok,
                    first_word_confidence: Some(0.8),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: Vec::new(),
                        accepted_prefix: 0,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn save_slot_state(&mut self, _handle: ModelHandle, _slot: SlotId) -> Result<Vec<u8>> {
                Ok(vec![1])
            }
            fn restore_slot_state(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _state: &[u8],
            ) -> Result<()> {
                Ok(())
            }
            fn compute_embeddings(
                &mut self,
                _handle: ModelHandle,
                _inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                Ok(Vec::new())
            }
            fn encode_media(
                &mut self,
                _handle: ModelHandle,
                _media: &MediaInput,
                _scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                Ok(MediaEmbeddings {
                    token_count: 0,
                    hidden_dim: 0,
                    values: Vec::new(),
                })
            }
        }

        let vocab = vec![
            b"<eos>".to_vec(),
            b"<|channel>".to_vec(),
            b"thought".to_vec(),
            b"\n".to_vec(),
            b"step".to_vec(),
            b"<channel|>".to_vec(),
            vec![0xD0],
            vec![0x97],
            vec![0xF0, 0x9F],
            vec![0x9A, 0x80],
        ];
        for (mode, script) in [
            (
                ThinkingMode::BudgetTokens(3),
                vec![1, 2, 3, 4, 4, 4, 6, 7, 8, 9, 0],
            ),
            (
                ThinkingMode::ModelDefault,
                vec![1, 2, 3, 4, 4, 4, 4, 5, 6, 7, 8, 9, 0],
            ),
        ] {
            let exec = ScriptedExecutor {
                vocab: vocab.clone(),
                script,
                cursor: 0,
                dialect: ThinkingDialect::GemmaChannelThought,
            };
            let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
            let engine =
                UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824)
                    .unwrap();

            let req = InferRequest {
                request_id: 9,
                role: Role::Think,
                priority: Priority::Interactive,
                model_id: "gemma-4-e2b".into(),
                model_path: "/models/gemma4.gguf".into(),
                messages: vec![ChatMessage {
                    role: "user".into(),
                    content: "hi".into(),
                }],
                max_answer_tokens: 4,
                thinking_mode: mode,
                flags: InferFlags(InferFlags::STREAM_THINKING),
                ..Default::default()
            };
            let mut thinking = String::new();
            let mut answer = String::new();
            let mut stats = InferStats::default();
            engine
                .submit(req, &mut |ev| match ev.kind {
                    InferEventKind::ThinkingDelta => thinking.push_str(&ev.text),
                    InferEventKind::AnswerDelta => answer.push_str(&ev.text),
                    InferEventKind::Done => stats = ev.stats,
                    _ => {}
                })
                .unwrap();

            assert!(thinking.contains("step"));
            assert!(!answer.contains("<|channel>"));
            assert!(!answer.contains('\u{FFFD}'));
            assert_eq!(answer, "З🚀");
            assert_eq!(stats.answer_tokens, 4);
            assert!(stats.thinking_tokens >= 3);
        }
    }

    #[test]
    fn health_and_models_respond_while_inference_holds_the_backend() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Arc::new(
            UnifiedEngine::new(
                GgmlBackend::new(
                    HardwareProfile::metal("Apple M4", 8_192),
                    InMemoryGgmlExecutor::default(),
                ),
                MemoryPlatform::CpuOnly,
                8 * 1_073_741_824,
            )
            .unwrap(),
        );
        engine
            .preload_model(&lokalbot_infer_core::ModelLoadSpec {
                model_id: "busy-think".into(),
                model_path: PathBuf::from("/nonexistent/think.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: lokalbot_infer_proto::Role::Think,
                context_tokens: 32_768,
                kv_quant: lokalbot_infer_proto::KvQuant::Fp16,
                spec_mode: lokalbot_infer_proto::SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();
        let daemon = RunningDaemon::start(
            DaemonConfig {
                socket_path: dir.path().join("busy.sock"),
                marker_path: dir.path().join("busy.json"),
                http_port: Some(0),
                owner_pid: std::process::id(),
                authentication_token: None,
            },
            engine.shutdown_flag(),
            Arc::clone(&engine),
        )
        .unwrap();
        use lokalbot_infer_ipc::IpcHandler as _;
        assert!(!engine.warm_autocomplete().unwrap());
        engine.with_backend_ref(|_| {
            for (path, expected) in [
                ("/health", "lokalbot-infer-ggml"),
                ("/v1/models", "busy-think"),
                ("/props", r#""n_ctx":32768"#),
            ] {
                let mut stream =
                    TcpStream::connect(("127.0.0.1", daemon.http_port().unwrap())).unwrap();
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(1)))
                    .unwrap();
                write!(
                    stream,
                    "GET {path} HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {}\r\n\r\n",
                    daemon.token()
                )
                .unwrap();
                let mut reply = String::new();
                stream
                    .read_to_string(&mut reply)
                    .unwrap_or_else(|error| panic!("{path}: {error}"));
                assert!(reply.starts_with("HTTP/1.1 200"));
                assert!(reply.contains(expected));
                if path == "/v1/models" {
                    assert!(reply.contains(r#""max_model_len":32768"#));
                }
            }
        });
    }

    #[test]
    fn http_completion_tokenize_and_props_serve_autocomplete_contract() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("lokalbot-inferd-auto.sock");
        let marker = dir.path().join("lokalbot-inferd-auto.pid.json");
        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4", 24_576),
            InMemoryGgmlExecutor::default(),
        );
        let engine = Arc::new(
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap(),
        );
        engine
            .preload_model(&lokalbot_infer_core::ModelLoadSpec {
                model_id: "lfm2.5-1.2b".into(),
                model_path: PathBuf::from("/nonexistent/lfm2.5.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: lokalbot_infer_proto::Role::Autocomplete,
                context_tokens: 4_096,
                kv_quant: lokalbot_infer_proto::KvQuant::Fp16,
                spec_mode: lokalbot_infer_proto::SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();
        let shutdown = engine.shutdown_flag();
        let mut daemon = RunningDaemon::start(
            DaemonConfig {
                socket_path: sock,
                marker_path: marker,
                http_port: Some(0),
                owner_pid: std::process::id(),
                authentication_token: None,
            },
            shutdown,
            Arc::clone(&engine),
        )
        .unwrap();
        let port = daemon.http_port().unwrap();
        let send = |raw: &str| -> String {
            let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.write_all(raw.as_bytes()).unwrap();
            let mut out = String::new();
            s.read_to_string(&mut out).unwrap();
            out
        };

        let props = send(&format!(
            "GET /props HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\n\r\n",
            daemon.token()
        ));
        assert!(props.starts_with("HTTP/1.1 200"));
        assert!(props.contains(r#""n_ctx":4096"#));

        let tok_body = r#"{"content":"hello local tokenizer","add_special":false}"#;
        let tok = send(&format!(
            "POST /tokenize HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{tok_body}",
            daemon.token(),
            tok_body.len()
        ));
        assert!(tok.starts_with("HTTP/1.1 200"));
        let tok_json: serde_json::Value =
            serde_json::from_str(tok.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(tok_json["tokens"].as_array().unwrap().len(), 3);

        let prefill_body =
            r#"{"prompt":"hello world","n_predict":0,"cache_prompt":true,"stream":false}"#;
        let prefill = send(&format!(
            "POST /completion HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{prefill_body}",
            daemon.token(),
            prefill_body.len()
        ));
        assert!(prefill.starts_with("HTTP/1.1 200"));
        assert!(prefill.contains(r#""stop":true"#));

        use lokalbot_infer_ipc::IpcHandler as _;
        let before = engine.with_backend_ref(|b| {
            assert!(!engine.warm_autocomplete().unwrap());
            b.executor().decode_steps_executed
        });
        let unauthorized = send(
            "POST /v1/autocomplete/warm HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\n\r\n",
        );
        assert!(unauthorized.starts_with("HTTP/1.1 401"));
        let warm = send(&format!(
            "POST /v1/autocomplete/warm HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nContent-Length: 0\r\n\r\n",
            daemon.token()
        ));
        assert!(warm.contains(r#""warmed":true"#), "{warm}");
        assert_eq!(
            engine.with_backend_ref(|b| b.executor().decode_steps_executed),
            before + 1
        );

        let cmpl_body = r#"{"prompt":"hello world","n_predict":4,"n_probs":4,"cache_prompt":true,"stream":true}"#;
        let cmpl = send(&format!(
            "POST /completion HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {}\r\nContent-Length: {}\r\n\r\n{cmpl_body}",
            daemon.token(),
            cmpl_body.len()
        ));
        assert!(cmpl.starts_with("HTTP/1.1 200 OK"));
        assert!(cmpl.contains("completion_probabilities"));
        assert!(cmpl.contains(r#""top_logprobs""#));
        assert!(cmpl.contains(r#""cache_n":1"#), "{cmpl}");
        assert!(cmpl.contains(r#""stop":true"#));

        daemon.stop();
    }

    #[test]
    fn rejects_empty_explicit_bearer_token_before_binding() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("empty-tok.sock");
        let marker = dir.path().join("empty-tok.pid.json");
        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4", 24_576),
            InMemoryGgmlExecutor::default(),
        );
        let engine = Arc::new(
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap(),
        );
        let shutdown = engine.shutdown_flag();
        for invalid in ["   ", " secret ", "tok\r\n"] {
            let err = RunningDaemon::start(
                DaemonConfig {
                    socket_path: sock.clone(),
                    marker_path: marker.clone(),
                    http_port: Some(0),
                    owner_pid: std::process::id(),
                    authentication_token: Some(invalid.into()),
                },
                Arc::clone(&shutdown),
                Arc::clone(&engine),
            );
            assert!(err.is_err());
        }
        assert!(!sock.exists());
        assert!(!marker.exists());
    }

    #[test]
    fn decode_tps_excludes_prefill_duration() {
        use lokalbot_infer_core::{
            DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget, ModelHandle, ModelLoadSpec,
            SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferRequest, Priority, Role, ThinkingMode,
        };

        struct SlowPrefillExecutor {
            inner: InMemoryGgmlExecutor,
        }

        impl GgmlExecutor for SlowPrefillExecutor {
            fn open_model(
                &mut self,
                handle: ModelHandle,
                spec: &ModelLoadSpec,
                budget: &MemoryBudget,
            ) -> Result<()> {
                self.inner.open_model(handle, spec, budget)
            }

            fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
                self.inner.close_model(handle)
            }

            fn tokenize(
                &mut self,
                handle: ModelHandle,
                text: &str,
                add_special: bool,
                parse_special: bool,
            ) -> Result<Vec<i32>> {
                self.inner
                    .tokenize(handle, text, add_special, parse_special)
            }

            fn token_to_bytes(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<Vec<u8>> {
                self.inner.token_to_bytes(handle, token, special)
            }

            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                self.inner.token_to_piece(handle, token, special)
            }

            fn is_eog(&self, handle: ModelHandle, token: i32) -> bool {
                self.inner.is_eog(handle, token)
            }

            fn apply_chat_template(
                &self,
                handle: ModelHandle,
                messages: &[ChatMessage],
                add_generation_prompt: bool,
            ) -> Result<String> {
                self.inner
                    .apply_chat_template(handle, messages, add_generation_prompt)
            }

            fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                self.inner.vocab_pieces(handle)
            }

            fn clear_slot_kv(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                self.inner.clear_slot_kv(handle, slot, from_pos)
            }

            fn set_abort_flag(
                &mut self,
                handle: ModelHandle,
                flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                self.inner.set_abort_flag(handle, flag)
            }

            fn evaluate_prefill_chunk(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                tokens: &[i32],
                start_pos: u32,
                request_last_logits: bool,
            ) -> Result<()> {
                std::thread::sleep(std::time::Duration::from_millis(60));
                self.inner.evaluate_prefill_chunk(
                    handle,
                    slot,
                    tokens,
                    start_pos,
                    request_last_logits,
                )
            }

            fn step_decode(
                &mut self,
                handle: ModelHandle,
                step: &DecodeSlotStep,
                grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                self.inner.step_decode(handle, step, grammar_mask)
            }

            fn save_slot_state(&mut self, handle: ModelHandle, slot: SlotId) -> Result<Vec<u8>> {
                self.inner.save_slot_state(handle, slot)
            }

            fn restore_slot_state(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                bytes: &[u8],
            ) -> Result<()> {
                self.inner.restore_slot_state(handle, slot, bytes)
            }

            fn compute_embeddings(
                &mut self,
                handle: ModelHandle,
                inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                self.inner.compute_embeddings(handle, inputs)
            }

            fn encode_media(
                &mut self,
                handle: ModelHandle,
                media: &MediaInput,
                scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                self.inner.encode_media(handle, media, scratch_budget)
            }
        }

        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4", 24_576),
            SlowPrefillExecutor {
                inner: InMemoryGgmlExecutor::default(),
            },
        );
        let engine =
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap();
        let req = InferRequest {
            request_id: 1,
            role: Role::Think,
            priority: Priority::Interactive,
            model_id: "slow-prefill".into(),
            model_path: "/models/slow-prefill.gguf".into(),
            prompt: "one two three four five".into(),
            max_answer_tokens: 4,
            thinking_mode: ThinkingMode::HardOff,
            ..Default::default()
        };
        let mut done_stats = None;
        engine
            .submit(req, &mut |evt| {
                if evt.kind == InferEventKind::Done {
                    done_stats = Some(evt.stats);
                }
            })
            .unwrap();
        let stats = done_stats.expect("done stats");
        assert!(stats.prompt_ms >= 50.0, "prompt_ms={}", stats.prompt_ms);
        assert!(stats.generated_tokens > 0);
        assert!(stats.decode_tps > 0.0);
        let predicted_ms = f64::from(stats.generated_tokens) * 1_000.0 / stats.decode_tps;
        assert!(
            predicted_ms < stats.prompt_ms,
            "predicted_ms={predicted_ms} should exclude prompt_ms={}",
            stats.prompt_ms
        );
    }

    #[test]
    fn dflash2_speculative_verification_accelerates_strict_json_schema_generation() {
        use lokalbot_infer_core::ModelLoadSpec;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            GrammarKind, GrammarSpec, InferEventKind, InferRequest, KvQuant, Priority, Role,
            SpecMode, ThinkingMode,
        };

        let exec = InMemoryGgmlExecutor::default().with_dflash2_proposals(vec![3, 4, 5, 6, 7]);
        let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
        let engine =
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap();
        engine
            .preload_model(&ModelLoadSpec {
                model_id: "muse-glimmer-1.5-30b".into(),
                model_path: PathBuf::from("/nonexistent/glimmer.gguf"),
                projector_path: None,
                draft_model_path: Some(PathBuf::from("/nonexistent/dflash-glimmer.gguf")),
                role: Role::Think,
                context_tokens: 32_768,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::DFlash2,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();

        let schema = r#"{"type":"object","additionalProperties":false,"required":["ok"],"properties":{"ok":{"type":"boolean"}}}"#;
        let req = InferRequest {
            request_id: 77,
            role: Role::Think,
            priority: Priority::Interactive,
            model_id: "muse-glimmer-1.5-30b".into(),
            model_path: "/nonexistent/glimmer.gguf".into(),
            prompt: "return json".into(),
            grammar: GrammarSpec {
                kind: GrammarKind::JsonSchema,
                payload: Some(schema.into()),
            },
            max_answer_tokens: 16,
            thinking_mode: ThinkingMode::HardOff,
            ..Default::default()
        };
        let mut answer = String::new();
        let mut done_stats = None;
        engine
            .submit(req.clone(), &mut |evt| match evt.kind {
                InferEventKind::AnswerDelta => answer.push_str(&evt.text),
                InferEventKind::Done => done_stats = Some(evt.stats),
                _ => {}
            })
            .unwrap();
        assert_eq!(answer, r#"{"ok":true}"#);
        let stats = done_stats.expect("done stats");
        assert_eq!(stats.draft_proposed, 5);
        assert_eq!(stats.draft_accepted, 5);

        let mut cached_answer = String::new();
        let mut cached_stats = None;
        let mut repeat_req = req;
        repeat_req.request_id = 78;
        engine
            .submit(repeat_req, &mut |evt| match evt.kind {
                InferEventKind::AnswerDelta => cached_answer.push_str(&evt.text),
                InferEventKind::Done => cached_stats = Some(evt.stats),
                _ => {}
            })
            .unwrap();
        assert_eq!(cached_answer, r#"{"ok":true}"#);
        let cached = cached_stats.expect("cached done stats");
        assert!(cached.cached_tokens > 0);
        assert_eq!(cached.draft_proposed, 5);
        assert_eq!(cached.draft_accepted, 5);
        engine.with_backend_ref(|b| {
            assert_eq!(b.executor().draft_proposals_requested, 2);
            assert_eq!(b.executor().masked_spec_steps_executed, 2);
            assert_eq!(b.executor().decode_steps_executed, 2);
        });
    }

    #[test]
    fn preload_arena_accounting_includes_draft_model_bytes() {
        use lokalbot_infer_core::ModelLoadSpec;
        use lokalbot_infer_proto::{KvQuant, Role, SpecMode};

        let dir = tempfile::tempdir().unwrap();
        let main_path = dir.path().join("main.gguf");
        let draft_path = dir.path().join("draft.gguf");
        let second_path = dir.path().join("second.gguf");
        let main_file = std::fs::File::create(&main_path).unwrap();
        main_file.set_len(128 * 1_048_576).unwrap();
        let draft_file = std::fs::File::create(&draft_path).unwrap();
        draft_file.set_len(96 * 1_048_576).unwrap();
        let second_file = std::fs::File::create(&second_path).unwrap();
        second_file.set_len(128 * 1_048_576).unwrap();

        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4", 24_576),
            InMemoryGgmlExecutor::default(),
        );
        let engine =
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 300 * 1_048_576).unwrap();
        engine
            .preload_model(&ModelLoadSpec {
                model_id: "glimmer".into(),
                model_path: main_path,
                projector_path: None,
                draft_model_path: Some(draft_path),
                role: Role::Think,
                context_tokens: 4_096,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::DFlash2,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();
        engine
            .preload_model(&ModelLoadSpec {
                model_id: "second".into(),
                model_path: second_path,
                projector_path: None,
                draft_model_path: None,
                role: Role::Autocomplete,
                context_tokens: 4_096,
                kv_quant: KvQuant::Fp16,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();
        assert_eq!(engine.loaded_models(), vec!["second".to_string()]);
    }

    #[test]
    fn embed_truncates_overlong_inputs_and_handles_empty_tokenizations_cleanly() {
        use lokalbot_infer_core::{
            DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget, ModelHandle, ModelLoadSpec,
            SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{ChatMessage, KvQuant, Role, SpecMode};

        #[derive(Default)]
        struct RecordingEmbedExecutor {
            inner: InMemoryGgmlExecutor,
            received: Vec<Vec<i32>>,
        }

        impl GgmlExecutor for RecordingEmbedExecutor {
            fn open_model(
                &mut self,
                handle: ModelHandle,
                spec: &ModelLoadSpec,
                budget: &MemoryBudget,
            ) -> Result<()> {
                self.inner.open_model(handle, spec, budget)
            }
            fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
                self.inner.close_model(handle)
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                match text {
                    "" => Ok(Vec::new()),
                    "overlong_eos" => {
                        let mut v: Vec<i32> = (10..2_610).collect();
                        v.push(2);
                        Ok(v)
                    }
                    "overlong_plain" => Ok((100..2_700).collect()),
                    _ => Ok(vec![1, 5, 2]),
                }
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                self.inner.token_to_piece(handle, token, special)
            }
            fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
                token == 2
            }
            fn apply_chat_template(
                &self,
                handle: ModelHandle,
                messages: &[ChatMessage],
                add_generation_prompt: bool,
            ) -> Result<String> {
                self.inner
                    .apply_chat_template(handle, messages, add_generation_prompt)
            }
            fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                self.inner.vocab_pieces(handle)
            }
            fn clear_slot_kv(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                self.inner.clear_slot_kv(handle, slot, from_pos)
            }
            fn set_abort_flag(
                &mut self,
                handle: ModelHandle,
                flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                self.inner.set_abort_flag(handle, flag)
            }
            fn evaluate_prefill_chunk(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                request_last_logits: bool,
            ) -> Result<()> {
                self.inner.evaluate_prefill_chunk(
                    handle,
                    slot,
                    chunk,
                    pos_start,
                    request_last_logits,
                )
            }
            fn step_decode(
                &mut self,
                handle: ModelHandle,
                step: &DecodeSlotStep,
                grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                self.inner.step_decode(handle, step, grammar_mask)
            }
            fn save_slot_state(&mut self, handle: ModelHandle, slot: SlotId) -> Result<Vec<u8>> {
                self.inner.save_slot_state(handle, slot)
            }
            fn restore_slot_state(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                state: &[u8],
            ) -> Result<()> {
                self.inner.restore_slot_state(handle, slot, state)
            }
            fn compute_embeddings(
                &mut self,
                _handle: ModelHandle,
                inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                self.received = inputs.iter().map(|s| s.to_vec()).collect();
                Ok(inputs
                    .iter()
                    .map(|slice| {
                        if slice.is_empty() {
                            vec![0.0, 0.0]
                        } else {
                            vec![slice.len() as f32, *slice.last().unwrap() as f32]
                        }
                    })
                    .collect())
            }
            fn encode_media(
                &mut self,
                handle: ModelHandle,
                media: &MediaInput,
                scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                self.inner.encode_media(handle, media, scratch_budget)
            }
        }

        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4", 24_576),
            RecordingEmbedExecutor::default(),
        );
        let engine =
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap();
        engine
            .preload_model(&ModelLoadSpec {
                model_id: "embeddinggemma-2-q8".into(),
                model_path: PathBuf::from("/nonexistent/emb.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Embedder,
                context_tokens: 2_048,
                kv_quant: KvQuant::Fp16,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();

        assert!(engine.embed("embeddinggemma-2-q8", &[]).unwrap().is_empty());

        let vecs = engine
            .embed(
                "embeddinggemma-2-q8",
                &[
                    "".into(),
                    "overlong_eos".into(),
                    "overlong_plain".into(),
                    "short".into(),
                ],
            )
            .unwrap();
        assert_eq!(vecs.len(), 4);
        assert_eq!(vecs[0], vec![0.0, 0.0]);
        assert_eq!(vecs[1], vec![2_048.0, 2.0]);
        assert_eq!(vecs[2], vec![2_048.0, 2_147.0]);
        assert_eq!(vecs[3], vec![3.0, 2.0]);
        engine.with_backend_ref(|b| {
            let rec = &b.executor().received;
            assert!(rec[0].is_empty());
            assert_eq!(rec[1].len(), 2_048);
            assert_eq!(rec[1].last(), Some(&2));
            assert_eq!(rec[2].len(), 2_048);
            assert_eq!(rec[3], vec![1, 5, 2]);
        });
    }

    #[test]
    fn arena_accounting_handles_cpu_moe_base_lazy_ple_and_split_gguf_shards() {
        use lokalbot_infer_core::ModelLoadSpec;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{InferRequest, KvQuant, Priority, Role, SpecMode};

        const MIB: u64 = 1_048_576;
        const GIB: u64 = 1_073_741_824;

        let dir = tempfile::tempdir().unwrap();
        let shard1 = dir.path().join("split-model-00001-of-00003.gguf");
        let shard2 = dir.path().join("split-model-00002-of-00003.gguf");
        let shard3 = dir.path().join("split-model-00003-of-00003.gguf");
        std::fs::File::create(&shard1)
            .unwrap()
            .set_len(10 * MIB)
            .unwrap();
        std::fs::File::create(&shard2)
            .unwrap()
            .set_len(100 * MIB)
            .unwrap();
        std::fs::File::create(&shard3)
            .unwrap()
            .set_len(120 * MIB)
            .unwrap();

        let big_single = dir.path().join("qwen4-big.gguf");
        std::fs::File::create(&big_single)
            .unwrap()
            .set_len(20 * GIB)
            .unwrap();

        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4 Pro", 24_576),
            InMemoryGgmlExecutor::default(),
        );
        let engine = UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * GIB).unwrap();
        let handle = engine
            .ensure_model_loaded(&InferRequest {
                role: Role::Think,
                priority: Priority::Interactive,
                model_id: "qwen4-35b-a3b".into(),
                model_path: big_single.to_string_lossy().into_owned(),
                ..Default::default()
            })
            .unwrap();
        engine.with_backend_ref(|b| {
            let spec = b.loaded_model_spec(handle).unwrap();
            assert!(spec.cpu_moe);
            assert_eq!(spec.moe_cache_bytes, Some(12_800 * MIB));
        });
        let snap = engine.residency();
        assert_eq!(snap.residents[0].base_bytes, 4_096 * MIB);
        assert_eq!(snap.residents[0].elastic_cache_bytes, 12_800 * MIB);

        let backend2 = GgmlBackend::new(
            HardwareProfile::metal("Apple M4 Ultra", 96_000),
            InMemoryGgmlExecutor::default(),
        );
        let engine2 = UnifiedEngine::new(backend2, MemoryPlatform::MacOsUnified, 96 * GIB).unwrap();
        engine2
            .preload_model(&ModelLoadSpec {
                model_id: "qwen4-35b-a3b".into(),
                model_path: shard1.clone(),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 32_768,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::NgramMod,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();
        engine2
            .preload_model(&ModelLoadSpec {
                model_id: "muse-glimmer-1.5-30b".into(),
                model_path: PathBuf::from("/nonexistent/glimmer.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 32_768,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();
        engine2
            .preload_model(&ModelLoadSpec {
                model_id: "custom-split".into(),
                model_path: shard1,
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 4_096,
                kv_quant: KvQuant::Fp16,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();
        let snap2 = engine2.residency();
        let qwen_res = snap2
            .residents
            .iter()
            .find(|r| r.id == "qwen4-35b-a3b")
            .unwrap();
        let glimmer_res = snap2
            .residents
            .iter()
            .find(|r| r.id == "muse-glimmer-1.5-30b")
            .unwrap();
        let split_res = snap2
            .residents
            .iter()
            .find(|r| r.id == "custom-split")
            .unwrap();
        assert_eq!(qwen_res.base_bytes, 18 * GIB);
        assert_eq!(glimmer_res.base_bytes, 19 * GIB);
        assert_eq!(split_res.base_bytes, 230 * MIB);
    }

    #[test]
    fn new_autocomplete_request_immediately_aborts_stale_active_and_queued_prefills() {
        use std::sync::mpsc;
        use std::thread;
        use std::time::{Duration, Instant};

        use lokalbot_infer_core::{
            DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget, ModelHandle, ModelLoadSpec,
            SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{ChatMessage, InferEventKind, InferRequest, Priority, Role};

        struct AbortAwarePrefillExecutor {
            inner: InMemoryGgmlExecutor,
            abort_flag: Option<Arc<AtomicBool>>,
            entered_prefill: Option<mpsc::Sender<()>>,
            saw_abort_in_prefill: bool,
        }

        impl GgmlExecutor for AbortAwarePrefillExecutor {
            fn open_model(
                &mut self,
                handle: ModelHandle,
                spec: &ModelLoadSpec,
                budget: &MemoryBudget,
            ) -> Result<()> {
                self.inner.open_model(handle, spec, budget)
            }
            fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
                self.inner.close_model(handle)
            }
            fn tokenize(
                &mut self,
                handle: ModelHandle,
                text: &str,
                add_special: bool,
                parse_special: bool,
            ) -> Result<Vec<i32>> {
                self.inner
                    .tokenize(handle, text, add_special, parse_special)
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                self.inner.token_to_piece(handle, token, special)
            }
            fn is_eog(&self, handle: ModelHandle, token: i32) -> bool {
                self.inner.is_eog(handle, token)
            }
            fn apply_chat_template(
                &self,
                handle: ModelHandle,
                messages: &[ChatMessage],
                add_generation_prompt: bool,
            ) -> Result<String> {
                self.inner
                    .apply_chat_template(handle, messages, add_generation_prompt)
            }
            fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                self.inner.vocab_pieces(handle)
            }
            fn clear_slot_kv(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                self.inner.clear_slot_kv(handle, slot, from_pos)
            }
            fn set_abort_flag(
                &mut self,
                _handle: ModelHandle,
                flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                self.abort_flag = flag;
                Ok(())
            }
            fn evaluate_prefill_chunk(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                request_last_logits: bool,
            ) -> Result<()> {
                if let Some(tx) = self.entered_prefill.take() {
                    let _ = tx.send(());
                    let deadline = Instant::now() + Duration::from_secs(2);
                    while Instant::now() < deadline {
                        if self
                            .abort_flag
                            .as_ref()
                            .is_some_and(|f| f.load(Ordering::Acquire))
                        {
                            self.saw_abort_in_prefill = true;
                            return Err(anyhow!("prefill aborted via callback"));
                        }
                        thread::sleep(Duration::from_millis(2));
                    }
                }
                self.inner.evaluate_prefill_chunk(
                    handle,
                    slot,
                    chunk,
                    pos_start,
                    request_last_logits,
                )
            }
            fn step_decode(
                &mut self,
                handle: ModelHandle,
                step: &DecodeSlotStep,
                grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                self.inner.step_decode(handle, step, grammar_mask)
            }
            fn save_slot_state(&mut self, handle: ModelHandle, slot: SlotId) -> Result<Vec<u8>> {
                self.inner.save_slot_state(handle, slot)
            }
            fn restore_slot_state(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                state: &[u8],
            ) -> Result<()> {
                self.inner.restore_slot_state(handle, slot, state)
            }
            fn compute_embeddings(
                &mut self,
                handle: ModelHandle,
                inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                self.inner.compute_embeddings(handle, inputs)
            }
            fn encode_media(
                &mut self,
                handle: ModelHandle,
                media: &MediaInput,
                scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                self.inner.encode_media(handle, media, scratch_budget)
            }
        }

        let (entered_tx, entered_rx) = mpsc::channel();
        let exec = AbortAwarePrefillExecutor {
            inner: InMemoryGgmlExecutor::default(),
            abort_flag: None,
            entered_prefill: Some(entered_tx),
            saw_abort_in_prefill: false,
        };
        let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
        let engine = Arc::new(
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap(),
        );

        let e1 = Arc::clone(&engine);
        let t1 = thread::spawn(move || {
            let req = InferRequest {
                request_id: 1,
                role: Role::Autocomplete,
                priority: Priority::Autocomplete,
                model_id: "lfm2.5".into(),
                model_path: "/models/lfm2.5.gguf".into(),
                prompt: "stale ".repeat(32),
                max_answer_tokens: 4,
                prefill_only: true,
                ..Default::default()
            };
            e1.submit(req, &mut |_| {})
        });

        entered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("stale prefill entered");

        let mut fresh_done = false;
        let fresh_req = InferRequest {
            request_id: 2,
            role: Role::Autocomplete,
            priority: Priority::Autocomplete,
            model_id: "lfm2.5".into(),
            model_path: "/models/lfm2.5.gguf".into(),
            prompt: "fresh prompt text".into(),
            max_answer_tokens: 4,
            ..Default::default()
        };
        engine
            .submit(fresh_req, &mut |ev| {
                if ev.kind == InferEventKind::Done {
                    fresh_done = true;
                }
            })
            .unwrap();
        assert!(fresh_done);
        assert!(t1.join().unwrap().is_err());
        assert!(engine.with_backend_ref(|b| b.executor().saw_abort_in_prefill));
    }

    #[test]
    fn decode_steps_pass_repeat_penalty_history_and_seed_to_backend() {
        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferRequest, Priority, Role, SamplingParams, ThinkingMode,
        };

        #[derive(Default)]
        struct CaptureStepExecutor {
            inner: InMemoryGgmlExecutor,
            steps: Vec<DecodeSlotStep>,
        }

        impl GgmlExecutor for CaptureStepExecutor {
            fn open_model(
                &mut self,
                handle: ModelHandle,
                spec: &ModelLoadSpec,
                budget: &MemoryBudget,
            ) -> Result<()> {
                self.inner.open_model(handle, spec, budget)
            }
            fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
                self.inner.close_model(handle)
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                _text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                Ok(vec![10, 20, 30, 40, 50])
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                self.inner.token_to_piece(handle, token, special)
            }
            fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
                token == 2
            }
            fn apply_chat_template(
                &self,
                handle: ModelHandle,
                messages: &[ChatMessage],
                add_generation_prompt: bool,
            ) -> Result<String> {
                self.inner
                    .apply_chat_template(handle, messages, add_generation_prompt)
            }
            fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                self.inner.vocab_pieces(handle)
            }
            fn clear_slot_kv(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                self.inner.clear_slot_kv(handle, slot, from_pos)
            }
            fn set_abort_flag(
                &mut self,
                handle: ModelHandle,
                flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                self.inner.set_abort_flag(handle, flag)
            }
            fn evaluate_prefill_chunk(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                request_last_logits: bool,
            ) -> Result<()> {
                self.inner.evaluate_prefill_chunk(
                    handle,
                    slot,
                    chunk,
                    pos_start,
                    request_last_logits,
                )
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                self.steps.push(step.clone());
                let pending = match &step.rows {
                    DecodeRows::Exact { pending_token, .. }
                    | DecodeRows::FrontPrefetch { pending_token, .. } => *pending_token,
                };
                let emitted = match self.steps.len() {
                    1 => 60,
                    2 => 70,
                    _ => 2,
                };
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: vec![pending],
                    emitted_token: emitted,
                    first_word_confidence: Some(0.9),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: Vec::new(),
                        accepted_prefix: 0,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn save_slot_state(&mut self, handle: ModelHandle, slot: SlotId) -> Result<Vec<u8>> {
                self.inner.save_slot_state(handle, slot)
            }
            fn restore_slot_state(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                state: &[u8],
            ) -> Result<()> {
                self.inner.restore_slot_state(handle, slot, state)
            }
            fn compute_embeddings(
                &mut self,
                handle: ModelHandle,
                inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                self.inner.compute_embeddings(handle, inputs)
            }
            fn encode_media(
                &mut self,
                handle: ModelHandle,
                media: &MediaInput,
                scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                self.inner.encode_media(handle, media, scratch_budget)
            }
        }

        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4", 24_576),
            CaptureStepExecutor::default(),
        );
        let engine =
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap();
        let req = InferRequest {
            request_id: 50,
            role: Role::Think,
            priority: Priority::Interactive,
            model_id: "m".into(),
            model_path: "/models/m.gguf".into(),
            prompt: "a b c d e".into(),
            max_answer_tokens: 4,
            thinking_mode: ThinkingMode::HardOff,
            sampling: SamplingParams {
                temperature: 0.7,
                repeat_penalty: 1.25,
                repeat_last_n: 3,
                seed: Some(777),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut saw_done = false;
        engine
            .submit(req, &mut |ev| {
                if ev.kind == InferEventKind::Done {
                    saw_done = true;
                }
            })
            .unwrap();
        assert!(saw_done);
        engine.with_backend_ref(|b| {
            let steps = &b.executor().steps;
            assert_eq!(steps.len(), 3);
            assert_eq!(steps[0].step_index, 0);
            assert_eq!(steps[0].recent_tokens, vec![30, 40, 50]);
            assert_eq!(steps[0].sampling.seed, Some(777));
            assert_eq!(steps[1].step_index, 1);
            assert_eq!(steps[1].recent_tokens, vec![40, 50, 60]);
            assert_eq!(steps[2].step_index, 2);
            assert_eq!(steps[2].recent_tokens, vec![50, 60, 70]);
        });
    }

    #[test]
    fn second_interactive_borrows_slot1_when_headroom_fits_and_serializes_when_tight() {
        use std::sync::Barrier;
        use std::thread;
        use std::time::Duration;

        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferRequest, KvQuant, Priority, Role, SpecMode,
            ThinkingMode,
        };

        struct SlowDecodeExecutor {
            inner: InMemoryGgmlExecutor,
            max_batch: usize,
            seen_slots: Vec<u16>,
        }

        impl GgmlExecutor for SlowDecodeExecutor {
            fn open_model(
                &mut self,
                handle: ModelHandle,
                spec: &ModelLoadSpec,
                budget: &MemoryBudget,
            ) -> Result<()> {
                self.inner.open_model(handle, spec, budget)
            }
            fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
                self.inner.close_model(handle)
            }
            fn tokenize(
                &mut self,
                handle: ModelHandle,
                text: &str,
                add_special: bool,
                parse_special: bool,
            ) -> Result<Vec<i32>> {
                self.inner
                    .tokenize(handle, text, add_special, parse_special)
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                self.inner.token_to_piece(handle, token, special)
            }
            fn is_eog(&self, handle: ModelHandle, token: i32) -> bool {
                self.inner.is_eog(handle, token)
            }
            fn apply_chat_template(
                &self,
                handle: ModelHandle,
                messages: &[ChatMessage],
                add_generation_prompt: bool,
            ) -> Result<String> {
                self.inner
                    .apply_chat_template(handle, messages, add_generation_prompt)
            }
            fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                self.inner.vocab_pieces(handle)
            }
            fn clear_slot_kv(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                self.inner.clear_slot_kv(handle, slot, from_pos)
            }
            fn set_abort_flag(
                &mut self,
                handle: ModelHandle,
                flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                self.inner.set_abort_flag(handle, flag)
            }
            fn evaluate_prefill_chunk(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                request_last_logits: bool,
            ) -> Result<()> {
                self.seen_slots.push(slot.0);
                thread::sleep(Duration::from_millis(15));
                self.inner.evaluate_prefill_chunk(
                    handle,
                    slot,
                    chunk,
                    pos_start,
                    request_last_logits,
                )
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                let pending = match &step.rows {
                    DecodeRows::Exact { pending_token, .. }
                    | DecodeRows::FrontPrefetch { pending_token, .. } => *pending_token,
                };
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: vec![pending],
                    emitted_token: 3,
                    first_word_confidence: Some(0.9),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: Vec::new(),
                        accepted_prefix: 0,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn step_decode_batch(
                &mut self,
                handle: ModelHandle,
                steps: &[DecodeSlotStep],
                grammar_masks: &[Option<TokenBitmaskRef>],
            ) -> Result<Vec<VerifyOutcome>> {
                self.max_batch = self.max_batch.max(steps.len());
                thread::sleep(Duration::from_millis(15));
                let mut out = Vec::with_capacity(steps.len());
                for (i, step) in steps.iter().enumerate() {
                    let mask = grammar_masks.get(i).and_then(Option::as_ref);
                    out.push(self.step_decode(handle, step, mask)?);
                }
                Ok(out)
            }
            fn save_slot_state(&mut self, handle: ModelHandle, slot: SlotId) -> Result<Vec<u8>> {
                self.inner.save_slot_state(handle, slot)
            }
            fn restore_slot_state(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                state: &[u8],
            ) -> Result<()> {
                self.inner.restore_slot_state(handle, slot, state)
            }
            fn compute_embeddings(
                &mut self,
                handle: ModelHandle,
                inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                self.inner.compute_embeddings(handle, inputs)
            }
            fn encode_media(
                &mut self,
                handle: ModelHandle,
                media: &MediaInput,
                scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                self.inner.encode_media(handle, media, scratch_budget)
            }
        }

        let run_pair = |ctx_tokens: u32, max_answer: u32| -> (usize, Vec<u16>) {
            let exec = SlowDecodeExecutor {
                inner: InMemoryGgmlExecutor::default(),
                max_batch: 0,
                seen_slots: Vec::new(),
            };
            let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
            let engine = Arc::new(
                UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824)
                    .unwrap(),
            );
            engine
                .preload_model(&ModelLoadSpec {
                    model_id: "par2".into(),
                    model_path: PathBuf::from("/nonexistent/par2.gguf"),
                    projector_path: None,
                    draft_model_path: None,
                    role: Role::Think,
                    context_tokens: ctx_tokens,
                    kv_quant: KvQuant::Q8_0,
                    spec_mode: SpecMode::Disabled,
                    cpu_moe: false,
                    cpu_only: false,
                    moe_cache_bytes: None,
                })
                .unwrap();

            let barrier = Arc::new(Barrier::new(2));
            let handles: Vec<_> = (1..=2u64)
                .map(|id| {
                    let e = Arc::clone(&engine);
                    let b = Arc::clone(&barrier);
                    thread::spawn(move || {
                        let req = InferRequest {
                            request_id: id,
                            role: Role::Think,
                            priority: Priority::Interactive,
                            model_id: "par2".into(),
                            model_path: "/nonexistent/par2.gguf".into(),
                            prompt: "one two three four five six seven eight".into(),
                            max_answer_tokens: max_answer,
                            thinking_mode: ThinkingMode::HardOff,
                            ..Default::default()
                        };
                        b.wait();
                        let mut done = false;
                        e.submit(req, &mut |ev| {
                            if ev.kind == InferEventKind::Done {
                                done = true;
                            }
                        })
                        .unwrap();
                        assert!(done);
                    })
                })
                .collect();
            for h in handles {
                h.join().unwrap();
            }
            engine.with_backend_ref(|b| (b.executor().max_batch, b.executor().seen_slots.clone()))
        };

        let (batch_wide, slots_wide) = run_pair(4_096, 8);
        assert!(batch_wide >= 2, "expected parallel 2 interactive batch");
        assert!(slots_wide.contains(&0) && slots_wide.contains(&1));

        let (batch_tight, slots_tight) = run_pair(64, 48);
        assert_eq!(batch_tight, 1, "tight context should serialize slots");
        assert!(slots_tight.iter().all(|&s| s == 0));
    }

    #[test]
    fn unified_kv_evicts_lru_idle_sibling_slots_before_prefill() {
        use lokalbot_infer_core::{
            DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget, ModelHandle, ModelLoadSpec,
            SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferRequest, KvQuant, Priority, Role, SpecMode,
            ThinkingMode,
        };

        #[derive(Default)]
        struct ClearTrackingExecutor {
            inner: InMemoryGgmlExecutor,
            cleared_slots: Vec<(u16, u32)>,
        }

        impl GgmlExecutor for ClearTrackingExecutor {
            fn open_model(
                &mut self,
                handle: ModelHandle,
                spec: &ModelLoadSpec,
                budget: &MemoryBudget,
            ) -> Result<()> {
                self.inner.open_model(handle, spec, budget)
            }
            fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
                self.inner.close_model(handle)
            }
            fn tokenize(
                &mut self,
                handle: ModelHandle,
                text: &str,
                add_special: bool,
                parse_special: bool,
            ) -> Result<Vec<i32>> {
                self.inner
                    .tokenize(handle, text, add_special, parse_special)
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                self.inner.token_to_piece(handle, token, special)
            }
            fn is_eog(&self, handle: ModelHandle, token: i32) -> bool {
                self.inner.is_eog(handle, token)
            }
            fn apply_chat_template(
                &self,
                handle: ModelHandle,
                messages: &[ChatMessage],
                add_generation_prompt: bool,
            ) -> Result<String> {
                self.inner
                    .apply_chat_template(handle, messages, add_generation_prompt)
            }
            fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                self.inner.vocab_pieces(handle)
            }
            fn clear_slot_kv(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                self.cleared_slots.push((slot.0, from_pos));
                self.inner.clear_slot_kv(handle, slot, from_pos)
            }
            fn set_abort_flag(
                &mut self,
                handle: ModelHandle,
                flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                self.inner.set_abort_flag(handle, flag)
            }
            fn evaluate_prefill_chunk(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                request_last_logits: bool,
            ) -> Result<()> {
                self.inner.evaluate_prefill_chunk(
                    handle,
                    slot,
                    chunk,
                    pos_start,
                    request_last_logits,
                )
            }
            fn step_decode(
                &mut self,
                handle: ModelHandle,
                step: &DecodeSlotStep,
                grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                self.inner.step_decode(handle, step, grammar_mask)
            }
            fn save_slot_state(&mut self, handle: ModelHandle, slot: SlotId) -> Result<Vec<u8>> {
                self.inner.save_slot_state(handle, slot)
            }
            fn restore_slot_state(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                state: &[u8],
            ) -> Result<()> {
                self.inner.restore_slot_state(handle, slot, state)
            }
            fn compute_embeddings(
                &mut self,
                handle: ModelHandle,
                inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                self.inner.compute_embeddings(handle, inputs)
            }
            fn encode_media(
                &mut self,
                handle: ModelHandle,
                media: &MediaInput,
                scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                self.inner.encode_media(handle, media, scratch_budget)
            }
        }

        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4", 24_576),
            ClearTrackingExecutor::default(),
        );
        let engine =
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap();
        engine
            .preload_model(&ModelLoadSpec {
                model_id: "tight-kv".into(),
                model_path: PathBuf::from("/nonexistent/tight-kv.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 64,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();

        let run = |id: u64, role: Role, priority: Priority, prompt: String, max_ans: u32| -> u32 {
            let req = InferRequest {
                request_id: id,
                role,
                priority,
                model_id: "tight-kv".into(),
                model_path: "/nonexistent/tight-kv.gguf".into(),
                prompt,
                max_answer_tokens: max_ans,
                thinking_mode: ThinkingMode::HardOff,
                ..Default::default()
            };
            let mut cached = 0;
            engine
                .submit(req, &mut |ev| {
                    if ev.kind == InferEventKind::Done {
                        cached = ev.stats.cached_tokens;
                    }
                })
                .unwrap();
            cached
        };

        let p0 = "alpha ".repeat(28);
        let p2 = "beta ".repeat(18);
        let p1 = "gamma ".repeat(30);
        assert_eq!(run(1, Role::Think, Priority::Interactive, p0.clone(), 2), 0);
        assert_eq!(
            run(2, Role::Autocomplete, Priority::Autocomplete, p2.clone(), 2),
            0
        );
        let clears_before = engine.with_backend_ref(|b| b.executor().cleared_slots.len());
        assert_eq!(run(3, Role::Think, Priority::Processing, p1, 4), 0);

        let new_clears =
            engine.with_backend_ref(|b| b.executor().cleared_slots[clears_before..].to_vec());
        assert!(
            new_clears.contains(&(0, 0)),
            "expected LRU idle slot 0 evicted: {new_clears:?}"
        );
        assert!(
            !new_clears.contains(&(2, 0)),
            "expected newer idle slot 2 preserved: {new_clears:?}"
        );
        assert!(run(4, Role::Autocomplete, Priority::Autocomplete, p2, 2) > 0);
        assert_eq!(run(5, Role::Think, Priority::Interactive, p0, 2), 0);
    }

    #[test]
    fn max_total_tokens_and_context_bounds_enforce_ceilings_cleanly() {
        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, ThinkingDialect, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferFlags, InferRequest, InferStats, KvQuant, Priority,
            Role, SpecMode, ThinkingMode,
        };

        struct BoundsCheckExecutor {
            max_pos_seen: u32,
            max_spec_proposals_seen: usize,
            vocab: Vec<Vec<u8>>,
            script: Vec<i32>,
            cursor: usize,
        }

        impl GgmlExecutor for BoundsCheckExecutor {
            fn open_model(
                &mut self,
                _handle: ModelHandle,
                _spec: &ModelLoadSpec,
                _budget: &MemoryBudget,
            ) -> Result<()> {
                Ok(())
            }
            fn close_model(&mut self, _handle: ModelHandle) -> Result<()> {
                Ok(())
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                if text == "</think>\n" {
                    return Ok(vec![5]);
                }
                let count = text.split_whitespace().count().max(1);
                Ok((0..count).map(|i| 10 + (i as i32)).collect())
            }
            fn token_to_bytes(
                &mut self,
                _handle: ModelHandle,
                token: i32,
                _special: bool,
            ) -> Result<Vec<u8>> {
                Ok(self
                    .vocab
                    .get(token as usize)
                    .cloned()
                    .unwrap_or_else(|| b"x".to_vec()))
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                Ok(
                    String::from_utf8_lossy(&self.token_to_bytes(handle, token, special)?)
                        .into_owned(),
                )
            }
            fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
                token == 0
            }
            fn apply_chat_template(
                &self,
                _handle: ModelHandle,
                messages: &[ChatMessage],
                _add_generation_prompt: bool,
            ) -> Result<String> {
                Ok(messages
                    .iter()
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join(" "))
            }
            fn vocab_pieces(&mut self, _handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                Ok(Arc::new(
                    self.vocab
                        .iter()
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .collect(),
                ))
            }
            fn thinking_dialect_override(&self, _handle: ModelHandle) -> Option<ThinkingDialect> {
                Some(ThinkingDialect::QwenThinkTag)
            }
            fn clear_slot_kv(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _from_pos: u32,
            ) -> Result<()> {
                Ok(())
            }
            fn set_abort_flag(
                &mut self,
                _handle: ModelHandle,
                _flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                Ok(())
            }
            fn evaluate_prefill_chunk(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                _request_last_logits: bool,
            ) -> Result<()> {
                if !chunk.is_empty() {
                    let last = pos_start + (chunk.len() as u32) - 1;
                    self.max_pos_seen = self.max_pos_seen.max(last);
                }
                Ok(())
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                let (pending, proposals) = match &step.rows {
                    DecodeRows::Exact {
                        pending_token,
                        acceptable_proposals,
                    } => (*pending_token, acceptable_proposals.as_slice()),
                    DecodeRows::FrontPrefetch { pending_token, .. } => (*pending_token, &[][..]),
                };
                self.max_spec_proposals_seen = self.max_spec_proposals_seen.max(proposals.len());
                let last_pos = step.position + (proposals.len() as u32);
                self.max_pos_seen = self.max_pos_seen.max(last_pos);
                let tok = self.script.get(self.cursor).copied().unwrap_or(6);
                self.cursor += 1;
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: vec![pending],
                    emitted_token: tok,
                    first_word_confidence: Some(0.9),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: proposals.to_vec(),
                        accepted_prefix: 0,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn save_slot_state(&mut self, _handle: ModelHandle, _slot: SlotId) -> Result<Vec<u8>> {
                Ok(vec![1])
            }
            fn restore_slot_state(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _state: &[u8],
            ) -> Result<()> {
                Ok(())
            }
            fn compute_embeddings(
                &mut self,
                _handle: ModelHandle,
                _inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                Ok(Vec::new())
            }
            fn encode_media(
                &mut self,
                _handle: ModelHandle,
                _media: &MediaInput,
                _scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                Ok(MediaEmbeddings {
                    token_count: 0,
                    hidden_dim: 0,
                    values: Vec::new(),
                })
            }
        }

        let vocab = vec![
            b"<eos>".to_vec(),
            b"<think>".to_vec(),
            b"t".to_vec(),
            b"a".to_vec(),
            b"b".to_vec(),
            b"</think>\n".to_vec(),
            b"z".to_vec(),
        ];
        let exec = BoundsCheckExecutor {
            max_pos_seen: 0,
            max_spec_proposals_seen: 0,
            vocab,
            script: vec![1, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3],
            cursor: 0,
        };
        let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
        let engine = Arc::new(
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap(),
        );
        engine
            .preload_model(&ModelLoadSpec {
                model_id: "bounded".into(),
                model_path: PathBuf::from("/nonexistent/bounded.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 16,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::NgramMod,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();

        let overlong = InferRequest {
            request_id: 1,
            role: Role::Think,
            priority: Priority::Interactive,
            model_id: "bounded".into(),
            model_path: "/nonexistent/bounded.gguf".into(),
            prompt: "w ".repeat(16),
            max_answer_tokens: 4,
            thinking_mode: ThinkingMode::HardOff,
            ..Default::default()
        };
        let err = engine.submit(overlong, &mut |_| {}).unwrap_err();
        assert!(err.to_string().contains("exceeds context window"));

        let budgeted = InferRequest {
            request_id: 2,
            role: Role::Think,
            priority: Priority::Interactive,
            model_id: "bounded".into(),
            model_path: "/nonexistent/bounded.gguf".into(),
            messages: vec![ChatMessage {
                role: "user".into(),
                content: "one two".into(),
            }],
            max_answer_tokens: 6,
            max_total_tokens: Some(6),
            thinking_mode: ThinkingMode::BudgetTokens(2),
            flags: InferFlags(InferFlags::STREAM_THINKING),
            ..Default::default()
        };
        let mut stats_budget = InferStats::default();
        engine
            .submit(budgeted, &mut |ev| {
                if ev.kind == InferEventKind::Done {
                    stats_budget = ev.stats;
                }
            })
            .unwrap();
        assert_eq!(stats_budget.generated_tokens, 6);
        assert!(stats_budget.hit_length_limit);
        assert!(stats_budget.answer_tokens > 0);
        assert!(stats_budget.answer_tokens < 6);

        let near_ctx = InferRequest {
            request_id: 3,
            role: Role::Think,
            priority: Priority::Interactive,
            model_id: "bounded".into(),
            model_path: "/nonexistent/bounded.gguf".into(),
            prompt: "a b c d a b c d a b c d a".into(),
            max_answer_tokens: 100,
            thinking_mode: ThinkingMode::HardOff,
            flags: InferFlags(InferFlags::ENABLE_SPECULATIVE),
            ..Default::default()
        };
        let mut stats_ctx = InferStats::default();
        engine
            .submit(near_ctx, &mut |ev| {
                if ev.kind == InferEventKind::Done {
                    stats_ctx = ev.stats;
                }
            })
            .unwrap();
        assert!(stats_ctx.hit_length_limit);
        assert_eq!(stats_ctx.prompt_tokens + stats_ctx.generated_tokens, 16);
        engine.with_backend_ref(|b| {
            assert!(
                b.executor().max_pos_seen < 16,
                "max_pos_seen={} must stay below n_ctx=16",
                b.executor().max_pos_seen
            );
        });
    }

    #[test]
    fn unkeyed_think_on_hybrid_model_never_creates_auto_snapshots() {
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{InferEventKind, InferRequest, Priority, Role, ThinkingMode};

        let mut exec = InMemoryGgmlExecutor::default();
        exec.reject_partial_truncate = true;
        let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
        let engine =
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap();

        for id in 1..=3u64 {
            let req = InferRequest {
                request_id: id,
                role: Role::Think,
                priority: Priority::Interactive,
                model_id: "qwen3.5-4b".into(),
                model_path: "/models/qwen3.5.gguf".into(),
                prompt: format!("unkeyed think prompt number {id} with enough tokens to trigger"),
                max_answer_tokens: 4,
                thinking_mode: ThinkingMode::HardOff,
                ..Default::default()
            };
            let mut done = false;
            engine
                .submit(req, &mut |ev| {
                    if ev.kind == InferEventKind::Done {
                        done = true;
                    }
                })
                .unwrap();
            assert!(done);
        }
        engine.with_backend_ref(|b| {
            assert_eq!(b.anchor_count(), 0);
            assert_eq!(b.anchor_bytes(), 0);
        });
    }

    #[test]
    fn thinking_budget_close_flushes_incomplete_utf8_into_thinking_not_answer() {
        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, ThinkingDialect, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferFlags, InferRequest, KvQuant, Priority, Role,
            SpecMode, ThinkingMode,
        };

        struct IncompleteUtf8ThinkExecutor {
            vocab: Vec<Vec<u8>>,
            script: Vec<i32>,
            cursor: usize,
        }

        impl GgmlExecutor for IncompleteUtf8ThinkExecutor {
            fn open_model(
                &mut self,
                _handle: ModelHandle,
                _spec: &ModelLoadSpec,
                _budget: &MemoryBudget,
            ) -> Result<()> {
                Ok(())
            }
            fn close_model(&mut self, _handle: ModelHandle) -> Result<()> {
                Ok(())
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                if text == "</think>\n" {
                    return Ok(vec![4]);
                }
                Ok(vec![10, 11, 12, 13])
            }
            fn token_to_bytes(
                &mut self,
                _handle: ModelHandle,
                token: i32,
                _special: bool,
            ) -> Result<Vec<u8>> {
                Ok(self.vocab.get(token as usize).cloned().unwrap_or_default())
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                Ok(
                    String::from_utf8_lossy(&self.token_to_bytes(handle, token, special)?)
                        .into_owned(),
                )
            }
            fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
                token == 0
            }
            fn apply_chat_template(
                &self,
                _handle: ModelHandle,
                _messages: &[ChatMessage],
                _add_generation_prompt: bool,
            ) -> Result<String> {
                Ok("<|im_start|>user\nhi<|im_end|>\n<|im_start|>assistant\n".into())
            }
            fn vocab_pieces(&mut self, _handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                Ok(Arc::new(
                    self.vocab
                        .iter()
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .collect(),
                ))
            }
            fn thinking_dialect_override(&self, _handle: ModelHandle) -> Option<ThinkingDialect> {
                Some(ThinkingDialect::QwenThinkTag)
            }
            fn clear_slot_kv(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _from_pos: u32,
            ) -> Result<()> {
                Ok(())
            }
            fn set_abort_flag(
                &mut self,
                _handle: ModelHandle,
                _flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                Ok(())
            }
            fn evaluate_prefill_chunk(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _chunk: &[i32],
                _pos_start: u32,
                _request_last_logits: bool,
            ) -> Result<()> {
                Ok(())
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                let pending = match &step.rows {
                    DecodeRows::Exact { pending_token, .. }
                    | DecodeRows::FrontPrefetch { pending_token, .. } => *pending_token,
                };
                let tok = self.script.get(self.cursor).copied().unwrap_or(0);
                self.cursor += 1;
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: vec![pending],
                    emitted_token: tok,
                    first_word_confidence: Some(0.9),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: Vec::new(),
                        accepted_prefix: 0,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn save_slot_state(&mut self, _handle: ModelHandle, _slot: SlotId) -> Result<Vec<u8>> {
                Ok(vec![1])
            }
            fn restore_slot_state(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _state: &[u8],
            ) -> Result<()> {
                Ok(())
            }
            fn compute_embeddings(
                &mut self,
                _handle: ModelHandle,
                _inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                Ok(Vec::new())
            }
            fn encode_media(
                &mut self,
                _handle: ModelHandle,
                _media: &MediaInput,
                _scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                Ok(MediaEmbeddings {
                    token_count: 0,
                    hidden_dim: 0,
                    values: Vec::new(),
                })
            }
        }

        let vocab = vec![
            b"<eos>".to_vec(),
            b"<think>".to_vec(),
            b"plan".to_vec(),
            vec![b'x', 0xF0, 0x9F],
            b"</think>\n".to_vec(),
            br#"{"ok":true}"#.to_vec(),
        ];

        for (mode, ctx_tokens, max_ans) in [
            (ThinkingMode::BudgetTokens(2), 64, 8),
            (ThinkingMode::ModelDefault, 15, 8),
        ] {
            let exec = IncompleteUtf8ThinkExecutor {
                vocab: vocab.clone(),
                script: vec![1, 2, 3, 5, 0],
                cursor: 0,
            };
            let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
            let engine =
                UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824)
                    .unwrap();
            engine
                .preload_model(&ModelLoadSpec {
                    model_id: "qwen-utf8".into(),
                    model_path: PathBuf::from("/nonexistent/qwen.gguf"),
                    projector_path: None,
                    draft_model_path: None,
                    role: Role::Think,
                    context_tokens: ctx_tokens,
                    kv_quant: KvQuant::Q8_0,
                    spec_mode: SpecMode::Disabled,
                    cpu_moe: false,
                    cpu_only: false,
                    moe_cache_bytes: None,
                })
                .unwrap();

            let req = InferRequest {
                request_id: 1,
                role: Role::Think,
                priority: Priority::Interactive,
                model_id: "qwen-utf8".into(),
                model_path: "/nonexistent/qwen.gguf".into(),
                messages: vec![ChatMessage {
                    role: "user".into(),
                    content: "hi".into(),
                }],
                max_answer_tokens: max_ans,
                thinking_mode: mode,
                flags: InferFlags(InferFlags::STREAM_THINKING),
                ..Default::default()
            };
            let mut thinking = String::new();
            let mut answer = String::new();
            engine
                .submit(req, &mut |ev| match ev.kind {
                    InferEventKind::ThinkingDelta => thinking.push_str(&ev.text),
                    InferEventKind::AnswerDelta => answer.push_str(&ev.text),
                    _ => {}
                })
                .unwrap();

            assert_eq!(answer, r#"{"ok":true}"#);
            assert!(!answer.contains('\u{FFFD}'));
            assert!(
                thinking.contains('\u{FFFD}'),
                "expected incomplete UTF-8 bytes flushed into thinking, got {thinking:?}"
            );
        }
    }

    #[test]
    fn low_vram_4gib_gpu_uses_cpu_only_and_never_requests_full_gpu_offload() {
        use lokalbot_infer_core::{
            DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget, ModelHandle, ModelLoadSpec,
            SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_proto::{ChatMessage, InferRequest, Priority, Role};

        #[derive(Default)]
        struct CaptureLoadExecutor {
            inner: InMemoryGgmlExecutor,
            loads: Vec<(ModelLoadSpec, MemoryBudget)>,
        }

        impl GgmlExecutor for CaptureLoadExecutor {
            fn open_model(
                &mut self,
                handle: ModelHandle,
                spec: &ModelLoadSpec,
                budget: &MemoryBudget,
            ) -> Result<()> {
                self.loads.push((spec.clone(), *budget));
                self.inner.open_model(handle, spec, budget)
            }
            fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
                self.inner.close_model(handle)
            }
            fn tokenize(
                &mut self,
                handle: ModelHandle,
                text: &str,
                add_special: bool,
                parse_special: bool,
            ) -> Result<Vec<i32>> {
                self.inner
                    .tokenize(handle, text, add_special, parse_special)
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                self.inner.token_to_piece(handle, token, special)
            }
            fn is_eog(&self, handle: ModelHandle, token: i32) -> bool {
                self.inner.is_eog(handle, token)
            }
            fn apply_chat_template(
                &self,
                handle: ModelHandle,
                messages: &[ChatMessage],
                add_generation_prompt: bool,
            ) -> Result<String> {
                self.inner
                    .apply_chat_template(handle, messages, add_generation_prompt)
            }
            fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                self.inner.vocab_pieces(handle)
            }
            fn clear_slot_kv(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                self.inner.clear_slot_kv(handle, slot, from_pos)
            }
            fn set_abort_flag(
                &mut self,
                handle: ModelHandle,
                flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                self.inner.set_abort_flag(handle, flag)
            }
            fn evaluate_prefill_chunk(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                request_last_logits: bool,
            ) -> Result<()> {
                self.inner.evaluate_prefill_chunk(
                    handle,
                    slot,
                    chunk,
                    pos_start,
                    request_last_logits,
                )
            }
            fn step_decode(
                &mut self,
                handle: ModelHandle,
                step: &DecodeSlotStep,
                grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                self.inner.step_decode(handle, step, grammar_mask)
            }
            fn save_slot_state(&mut self, handle: ModelHandle, slot: SlotId) -> Result<Vec<u8>> {
                self.inner.save_slot_state(handle, slot)
            }
            fn restore_slot_state(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                state: &[u8],
            ) -> Result<()> {
                self.inner.restore_slot_state(handle, slot, state)
            }
            fn compute_embeddings(
                &mut self,
                handle: ModelHandle,
                inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                self.inner.compute_embeddings(handle, inputs)
            }
            fn encode_media(
                &mut self,
                handle: ModelHandle,
                media: &MediaInput,
                scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                self.inner.encode_media(handle, media, scratch_budget)
            }
        }

        let hw = HardwareProfile {
            compute: lokalbot_infer_ggml::ComputeKind::Vulkan,
            device_name: "Small 4GB GPU".into(),
            total_vram_mib: Some(4_096),
            free_vram_mib: Some(4_096),
            system_ram_mib: 32_768,
            is_weak_igpu: false,
        };
        let backend = GgmlBackend::new(hw.clone(), CaptureLoadExecutor::default());
        let engine = UnifiedEngine::with_hardware(
            backend,
            MemoryPlatform::DiscreteGpu,
            32 * 1_073_741_824,
            hw,
        )
        .unwrap();
        let req = InferRequest {
            request_id: 1,
            role: Role::Think,
            priority: Priority::Interactive,
            model_id: "qwen4-35b-a3b".into(),
            model_path: "/nonexistent/qwen4.gguf".into(),
            ..Default::default()
        };
        engine.ensure_model_loaded(&req).unwrap();
        engine.with_backend_ref(|b| {
            let (spec, budget) = &b.executor().loads[0];
            assert!(spec.cpu_moe);
            assert!(spec.cpu_only);
            assert_eq!(spec.moe_cache_bytes, None);
            assert_eq!(budget.gpu_bytes, 0);
        });
    }

    #[test]
    fn parse_split_gguf_filename_handles_non_ascii_and_rejects_huge_shard_counts() {
        use crate::engine::parse_split_gguf_filename;

        assert_eq!(parse_split_gguf_filename("é.bin"), None);
        assert_eq!(parse_split_gguf_filename("é.gguf"), None);
        assert_eq!(
            parse_split_gguf_filename("é-00001-of-00002.gguf"),
            Some(("é", 2, "gguf"))
        );
        assert_eq!(
            parse_split_gguf_filename("m-0000000001-of-4294967295.gguf"),
            None
        );
        assert_eq!(parse_split_gguf_filename("m-00001-of-99999.gguf"), None);
        assert_eq!(parse_split_gguf_filename("m-00001-of-00513.gguf"), None);
        assert_eq!(
            parse_split_gguf_filename("m-00001-of-00512.gguf"),
            Some(("m", 512, "gguf"))
        );
        assert_eq!(parse_split_gguf_filename("m-00003-of-00002.gguf"), None);
        assert_eq!(parse_split_gguf_filename("m-00000-of-00002.gguf"), None);
        assert_eq!(parse_split_gguf_filename("m-00001-of-00001.gguf"), None);
    }

    #[test]
    fn unified_kv_defers_slot0_and_underestimated_borrow_when_active_sibling_holds_kv() {
        use std::collections::HashMap;
        use std::sync::mpsc;
        use std::thread;
        use std::time::Duration;

        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferRequest, KvQuant, Priority, Role, SpecMode,
            ThinkingMode,
        };

        struct KvBudgetTrackingExecutor {
            n_ctx: usize,
            slot_kv: HashMap<u16, usize>,
            max_total_kv: usize,
            slot_entered_tx: Option<(u16, mpsc::Sender<()>)>,
            gate_rx: Option<mpsc::Receiver<()>>,
        }

        impl KvBudgetTrackingExecutor {
            fn record_kv(&mut self, slot: SlotId, end_pos: usize) -> Result<()> {
                let entry = self.slot_kv.entry(slot.0).or_insert(0);
                *entry = (*entry).max(end_pos);
                let total: usize = self.slot_kv.values().sum();
                self.max_total_kv = self.max_total_kv.max(total);
                if total > self.n_ctx {
                    return Err(anyhow!(
                        "unified KV overflow: total {total} > n_ctx {}",
                        self.n_ctx
                    ));
                }
                Ok(())
            }
        }

        impl GgmlExecutor for KvBudgetTrackingExecutor {
            fn open_model(
                &mut self,
                _handle: ModelHandle,
                _spec: &ModelLoadSpec,
                _budget: &MemoryBudget,
            ) -> Result<()> {
                Ok(())
            }
            fn close_model(&mut self, _handle: ModelHandle) -> Result<()> {
                Ok(())
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                let count = if text == "BIG3000" {
                    3_000
                } else if text == "BIG2000" {
                    2_000
                } else if text == "BIG2500" {
                    2_500
                } else {
                    text.split_whitespace().count().max(1)
                };
                Ok((0..count).map(|i| 10 + (i as i32)).collect())
            }
            fn token_to_piece(
                &mut self,
                _handle: ModelHandle,
                _token: i32,
                _special: bool,
            ) -> Result<String> {
                Ok("x".into())
            }
            fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
                token == 2
            }
            fn apply_chat_template(
                &self,
                _handle: ModelHandle,
                messages: &[ChatMessage],
                _add_generation_prompt: bool,
            ) -> Result<String> {
                Ok(messages
                    .iter()
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join(" "))
            }
            fn vocab_pieces(&mut self, _handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                Ok(Arc::new(vec!["x".into(); 16]))
            }
            fn clear_slot_kv(
                &mut self,
                _handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                if from_pos == 0 {
                    self.slot_kv.remove(&slot.0);
                } else if let Some(v) = self.slot_kv.get_mut(&slot.0) {
                    *v = (*v).min(from_pos as usize);
                }
                Ok(())
            }
            fn set_abort_flag(
                &mut self,
                _handle: ModelHandle,
                _flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                Ok(())
            }
            fn evaluate_prefill_chunk(
                &mut self,
                _handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                _request_last_logits: bool,
            ) -> Result<()> {
                self.record_kv(slot, pos_start as usize + chunk.len())
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                if let Some((watch_slot, _)) = &self.slot_entered_tx
                    && *watch_slot == step.slot.0
                {
                    let (_, tx) = self.slot_entered_tx.take().unwrap();
                    let _ = tx.send(());
                    if let Some(rx) = self.gate_rx.take() {
                        let _ = rx.recv_timeout(Duration::from_secs(2));
                    }
                }
                let pending = match &step.rows {
                    DecodeRows::Exact { pending_token, .. }
                    | DecodeRows::FrontPrefetch { pending_token, .. } => *pending_token,
                };
                self.record_kv(step.slot, step.position as usize + 1)?;
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: vec![pending],
                    emitted_token: 3,
                    first_word_confidence: Some(0.9),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: Vec::new(),
                        accepted_prefix: 0,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn save_slot_state(&mut self, _handle: ModelHandle, _slot: SlotId) -> Result<Vec<u8>> {
                Ok(vec![1])
            }
            fn restore_slot_state(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _state: &[u8],
            ) -> Result<()> {
                Ok(())
            }
            fn compute_embeddings(
                &mut self,
                _handle: ModelHandle,
                _inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                Ok(Vec::new())
            }
            fn encode_media(
                &mut self,
                _handle: ModelHandle,
                _media: &MediaInput,
                _scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                Ok(MediaEmbeddings {
                    token_count: 0,
                    hidden_dim: 0,
                    values: Vec::new(),
                })
            }
        }

        let run_case =
            |first_prio: Priority, first_prompt: &str, watch_slot: u16, second_prompt: &str| {
                let (entered_tx, entered_rx) = mpsc::channel();
                let (gate_tx, gate_rx) = mpsc::channel();
                let exec = KvBudgetTrackingExecutor {
                    n_ctx: 4_096,
                    slot_kv: HashMap::new(),
                    max_total_kv: 0,
                    slot_entered_tx: Some((watch_slot, entered_tx)),
                    gate_rx: Some(gate_rx),
                };
                let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
                let engine = Arc::new(
                    UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824)
                        .unwrap(),
                );
                engine
                    .preload_model(&ModelLoadSpec {
                        model_id: "kv4k".into(),
                        model_path: PathBuf::from("/nonexistent/kv4k.gguf"),
                        projector_path: None,
                        draft_model_path: None,
                        role: Role::Think,
                        context_tokens: 4_096,
                        kv_quant: KvQuant::Q8_0,
                        spec_mode: SpecMode::Disabled,
                        cpu_moe: false,
                        cpu_only: false,
                        moe_cache_bytes: None,
                    })
                    .unwrap();

                let e1 = Arc::clone(&engine);
                let p1 = first_prompt.to_string();
                let t1 = thread::spawn(move || {
                    let req = InferRequest {
                        request_id: 1,
                        role: Role::Think,
                        priority: first_prio,
                        model_id: "kv4k".into(),
                        model_path: "/nonexistent/kv4k.gguf".into(),
                        prompt: p1,
                        max_answer_tokens: 4,
                        thinking_mode: ThinkingMode::HardOff,
                        ..Default::default()
                    };
                    let mut done = false;
                    e1.submit(req, &mut |ev| {
                        if ev.kind == InferEventKind::Done {
                            done = true;
                        }
                    })
                    .unwrap();
                    assert!(done);
                });

                entered_rx
                    .recv_timeout(Duration::from_secs(2))
                    .expect("first slot entered decode");

                let e2 = Arc::clone(&engine);
                let p2 = second_prompt.to_string();
                let t2 = thread::spawn(move || {
                    let req = InferRequest {
                        request_id: 2,
                        role: Role::Think,
                        priority: Priority::Interactive,
                        model_id: "kv4k".into(),
                        model_path: "/nonexistent/kv4k.gguf".into(),
                        prompt: p2,
                        max_answer_tokens: 4,
                        thinking_mode: ThinkingMode::HardOff,
                        ..Default::default()
                    };
                    let mut done = false;
                    e2.submit(req, &mut |ev| {
                        if ev.kind == InferEventKind::Done {
                            done = true;
                        }
                    })
                    .unwrap();
                    assert!(done);
                });

                thread::sleep(Duration::from_millis(40));
                let _ = gate_tx.send(());
                t1.join().unwrap();
                t2.join().unwrap();

                engine.with_backend_ref(|b| {
                    assert!(
                        b.executor().max_total_kv <= 4_096,
                        "max_total_kv {} exceeded 4096",
                        b.executor().max_total_kv
                    );
                });
            };

        run_case(Priority::Processing, "BIG3000", 1, "BIG2000");
        run_case(Priority::Interactive, "BIG2500", 0, "BIG2000");
    }

    #[test]
    fn speculative_full_acceptance_near_context_limit_never_exceeds_n_ctx() {
        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferFlags, InferRequest, InferStats, KvQuant, Priority,
            Role, SpecMode, ThinkingMode,
        };

        struct FullAcceptSpecExecutor {
            max_pos_seen: u32,
            total_accepted: u32,
        }

        impl GgmlExecutor for FullAcceptSpecExecutor {
            fn open_model(
                &mut self,
                _handle: ModelHandle,
                _spec: &ModelLoadSpec,
                _budget: &MemoryBudget,
            ) -> Result<()> {
                Ok(())
            }
            fn close_model(&mut self, _handle: ModelHandle) -> Result<()> {
                Ok(())
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                Ok(text
                    .split_whitespace()
                    .map(|w| match w {
                        "a" => 10,
                        "b" => 11,
                        "c" => 12,
                        _ => 13,
                    })
                    .collect())
            }
            fn token_to_piece(
                &mut self,
                _handle: ModelHandle,
                _token: i32,
                _special: bool,
            ) -> Result<String> {
                Ok("x".into())
            }
            fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
                token == 0
            }
            fn apply_chat_template(
                &self,
                _handle: ModelHandle,
                messages: &[ChatMessage],
                _add_generation_prompt: bool,
            ) -> Result<String> {
                Ok(messages
                    .iter()
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join(" "))
            }
            fn vocab_pieces(&mut self, _handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                Ok(Arc::new(vec!["x".into(); 16]))
            }
            fn clear_slot_kv(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _from_pos: u32,
            ) -> Result<()> {
                Ok(())
            }
            fn set_abort_flag(
                &mut self,
                _handle: ModelHandle,
                _flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                Ok(())
            }
            fn evaluate_prefill_chunk(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                _request_last_logits: bool,
            ) -> Result<()> {
                if !chunk.is_empty() {
                    self.max_pos_seen = self.max_pos_seen.max(pos_start + (chunk.len() as u32) - 1);
                }
                Ok(())
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                let (pending, proposals) = match &step.rows {
                    DecodeRows::Exact {
                        pending_token,
                        acceptable_proposals,
                    } => (*pending_token, acceptable_proposals.as_slice()),
                    DecodeRows::FrontPrefetch { pending_token, .. } => (*pending_token, &[][..]),
                };
                let mut committed = Vec::with_capacity(1 + proposals.len());
                committed.push(pending);
                committed.extend_from_slice(proposals);
                let last_pos = step.position + (committed.len() as u32) - 1;
                self.max_pos_seen = self.max_pos_seen.max(last_pos);
                self.total_accepted += proposals.len() as u32;
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: committed,
                    emitted_token: 10,
                    first_word_confidence: Some(0.9),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: proposals.to_vec(),
                        accepted_prefix: proposals.len() as u32,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn save_slot_state(&mut self, _handle: ModelHandle, _slot: SlotId) -> Result<Vec<u8>> {
                Ok(vec![1])
            }
            fn restore_slot_state(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _state: &[u8],
            ) -> Result<()> {
                Ok(())
            }
            fn compute_embeddings(
                &mut self,
                _handle: ModelHandle,
                _inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                Ok(Vec::new())
            }
            fn encode_media(
                &mut self,
                _handle: ModelHandle,
                _media: &MediaInput,
                _scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                Ok(MediaEmbeddings {
                    token_count: 0,
                    hidden_dim: 0,
                    values: Vec::new(),
                })
            }
        }

        for (prompt, expect_accepted) in [
            ("a b c a b c a b c a b c a", true),
            ("a b c a b c a b c a b c a b", false),
        ] {
            let exec = FullAcceptSpecExecutor {
                max_pos_seen: 0,
                total_accepted: 0,
            };
            let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
            let engine =
                UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824)
                    .unwrap();
            engine
                .preload_model(&ModelLoadSpec {
                    model_id: "spec16".into(),
                    model_path: PathBuf::from("/nonexistent/spec16.gguf"),
                    projector_path: None,
                    draft_model_path: None,
                    role: Role::Think,
                    context_tokens: 16,
                    kv_quant: KvQuant::Q8_0,
                    spec_mode: SpecMode::NgramMod,
                    cpu_moe: false,
                    cpu_only: false,
                    moe_cache_bytes: None,
                })
                .unwrap();

            let req = InferRequest {
                request_id: 1,
                role: Role::Think,
                priority: Priority::Interactive,
                model_id: "spec16".into(),
                model_path: "/nonexistent/spec16.gguf".into(),
                prompt: prompt.into(),
                max_answer_tokens: 100,
                thinking_mode: ThinkingMode::HardOff,
                flags: InferFlags(InferFlags::ENABLE_SPECULATIVE),
                ..Default::default()
            };
            let mut stats = InferStats::default();
            engine
                .submit(req, &mut |ev| {
                    if ev.kind == InferEventKind::Done {
                        stats = ev.stats;
                    }
                })
                .unwrap();
            assert!(stats.hit_length_limit);
            assert!(
                stats.prompt_tokens + stats.generated_tokens <= 16,
                "prompt {} + generated {} exceeded n_ctx 16",
                stats.prompt_tokens,
                stats.generated_tokens
            );
            engine.with_backend_ref(|b| {
                assert!(
                    b.executor().max_pos_seen < 16,
                    "max_pos_seen={} must stay < 16",
                    b.executor().max_pos_seen
                );
                if expect_accepted {
                    assert!(
                        b.executor().total_accepted >= 1,
                        "expected accepted speculative proposals"
                    );
                }
            });
        }
    }

    #[test]
    fn autocomplete_supersession_targets_only_same_model_prefill_not_other_model_or_decode() {
        use std::sync::mpsc;
        use std::thread;
        use std::time::Duration;

        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{ChatMessage, InferEventKind, InferRequest, Priority, Role};

        struct PhaseGateExecutor {
            inner: InMemoryGgmlExecutor,
            abort_flag: Option<Arc<AtomicBool>>,
            prefill_gate: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
            decode_gate: Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>,
            saw_abort_in_decode: bool,
        }

        impl GgmlExecutor for PhaseGateExecutor {
            fn open_model(
                &mut self,
                handle: ModelHandle,
                spec: &ModelLoadSpec,
                budget: &MemoryBudget,
            ) -> Result<()> {
                self.inner.open_model(handle, spec, budget)
            }
            fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
                self.inner.close_model(handle)
            }
            fn tokenize(
                &mut self,
                handle: ModelHandle,
                text: &str,
                add_special: bool,
                parse_special: bool,
            ) -> Result<Vec<i32>> {
                self.inner
                    .tokenize(handle, text, add_special, parse_special)
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                self.inner.token_to_piece(handle, token, special)
            }
            fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
                token == 2
            }
            fn apply_chat_template(
                &self,
                handle: ModelHandle,
                messages: &[ChatMessage],
                add_generation_prompt: bool,
            ) -> Result<String> {
                self.inner
                    .apply_chat_template(handle, messages, add_generation_prompt)
            }
            fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                self.inner.vocab_pieces(handle)
            }
            fn clear_slot_kv(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                self.inner.clear_slot_kv(handle, slot, from_pos)
            }
            fn set_abort_flag(
                &mut self,
                _handle: ModelHandle,
                flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                self.abort_flag = flag;
                Ok(())
            }
            fn evaluate_prefill_chunk(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                request_last_logits: bool,
            ) -> Result<()> {
                if let Some((tx, rx)) = self.prefill_gate.take() {
                    let _ = tx.send(());
                    let _ = rx.recv_timeout(Duration::from_secs(2));
                    if self
                        .abort_flag
                        .as_ref()
                        .is_some_and(|f| f.load(Ordering::Acquire))
                    {
                        return Err(anyhow!("prefill aborted"));
                    }
                }
                self.inner.evaluate_prefill_chunk(
                    handle,
                    slot,
                    chunk,
                    pos_start,
                    request_last_logits,
                )
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                if let Some((tx, rx)) = self.decode_gate.take() {
                    let _ = tx.send(());
                    let _ = rx.recv_timeout(Duration::from_secs(2));
                    if self
                        .abort_flag
                        .as_ref()
                        .is_some_and(|f| f.load(Ordering::Acquire))
                    {
                        self.saw_abort_in_decode = true;
                        return Err(anyhow!("decode aborted"));
                    }
                }
                let pending = match &step.rows {
                    DecodeRows::Exact { pending_token, .. }
                    | DecodeRows::FrontPrefetch { pending_token, .. } => *pending_token,
                };
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: vec![pending],
                    emitted_token: 3,
                    first_word_confidence: Some(0.9),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: Vec::new(),
                        accepted_prefix: 0,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn save_slot_state(&mut self, handle: ModelHandle, slot: SlotId) -> Result<Vec<u8>> {
                self.inner.save_slot_state(handle, slot)
            }
            fn restore_slot_state(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                state: &[u8],
            ) -> Result<()> {
                self.inner.restore_slot_state(handle, slot, state)
            }
            fn compute_embeddings(
                &mut self,
                handle: ModelHandle,
                inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                self.inner.compute_embeddings(handle, inputs)
            }
            fn encode_media(
                &mut self,
                handle: ModelHandle,
                media: &MediaInput,
                scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                self.inner.encode_media(handle, media, scratch_budget)
            }
        }

        let (p_enter_tx, p_enter_rx) = mpsc::channel();
        let (p_go_tx, p_go_rx) = mpsc::channel();
        let exec_cross = PhaseGateExecutor {
            inner: InMemoryGgmlExecutor::default(),
            abort_flag: None,
            prefill_gate: Some((p_enter_tx, p_go_rx)),
            decode_gate: None,
            saw_abort_in_decode: false,
        };
        let backend_cross =
            GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec_cross);
        let engine_cross = Arc::new(
            UnifiedEngine::new(
                backend_cross,
                MemoryPlatform::MacOsUnified,
                24 * 1_073_741_824,
            )
            .unwrap(),
        );
        let e1 = Arc::clone(&engine_cross);
        let t1 = thread::spawn(move || {
            let req = InferRequest {
                request_id: 1,
                role: Role::Autocomplete,
                priority: Priority::Autocomplete,
                model_id: "model-a".into(),
                model_path: "/nonexistent/model-a.gguf".into(),
                prompt: "alpha ".repeat(32),
                max_answer_tokens: 2,
                prefill_only: true,
                ..Default::default()
            };
            let mut done = false;
            e1.submit(req, &mut |ev| {
                if ev.kind == InferEventKind::Done {
                    done = true;
                }
            })
            .unwrap();
            assert!(done);
        });
        p_enter_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("model-a entered prefill");

        let e2 = Arc::clone(&engine_cross);
        let t2 = thread::spawn(move || {
            let req = InferRequest {
                request_id: 2,
                role: Role::Autocomplete,
                priority: Priority::Autocomplete,
                model_id: "model-b".into(),
                model_path: "/nonexistent/model-b.gguf".into(),
                prompt: "beta prompt".into(),
                max_answer_tokens: 2,
                ..Default::default()
            };
            let mut done = false;
            e2.submit(req, &mut |ev| {
                if ev.kind == InferEventKind::Done {
                    done = true;
                }
            })
            .unwrap();
            assert!(done);
        });
        thread::sleep(Duration::from_millis(30));
        let _ = p_go_tx.send(());
        t1.join().unwrap();
        t2.join().unwrap();

        let (d_enter_tx, d_enter_rx) = mpsc::channel();
        let (d_go_tx, d_go_rx) = mpsc::channel();
        let exec_dec = PhaseGateExecutor {
            inner: InMemoryGgmlExecutor::default(),
            abort_flag: None,
            prefill_gate: None,
            decode_gate: Some((d_enter_tx, d_go_rx)),
            saw_abort_in_decode: false,
        };
        let backend_dec = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec_dec);
        let engine_dec = Arc::new(
            UnifiedEngine::new(
                backend_dec,
                MemoryPlatform::MacOsUnified,
                24 * 1_073_741_824,
            )
            .unwrap(),
        );
        let ed1 = Arc::clone(&engine_dec);
        let td1 = thread::spawn(move || {
            let req = InferRequest {
                request_id: 10,
                role: Role::Autocomplete,
                priority: Priority::Autocomplete,
                model_id: "model-a".into(),
                model_path: "/nonexistent/model-a.gguf".into(),
                prompt: "streaming decode prompt".into(),
                max_answer_tokens: 3,
                ..Default::default()
            };
            let mut done = false;
            ed1.submit(req, &mut |ev| {
                if ev.kind == InferEventKind::Done {
                    done = true;
                }
            })
            .unwrap();
            assert!(done);
        });
        d_enter_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("model-a entered decode");

        let ed2 = Arc::clone(&engine_dec);
        let td2 = thread::spawn(move || {
            let req = InferRequest {
                request_id: 11,
                role: Role::Autocomplete,
                priority: Priority::Autocomplete,
                model_id: "model-a".into(),
                model_path: "/nonexistent/model-a.gguf".into(),
                prompt: "queued stale".into(),
                max_answer_tokens: 2,
                ..Default::default()
            };
            ed2.submit(req, &mut |_| {})
        });
        thread::sleep(Duration::from_millis(25));

        let ed3 = Arc::clone(&engine_dec);
        let td3 = thread::spawn(move || {
            let req = InferRequest {
                request_id: 12,
                role: Role::Autocomplete,
                priority: Priority::Autocomplete,
                model_id: "model-a".into(),
                model_path: "/nonexistent/model-a.gguf".into(),
                prompt: "queued fresh".into(),
                max_answer_tokens: 2,
                ..Default::default()
            };
            let mut done = false;
            ed3.submit(req, &mut |ev| {
                if ev.kind == InferEventKind::Done {
                    done = true;
                }
            })
            .unwrap();
            assert!(done);
        });
        thread::sleep(Duration::from_millis(25));
        let _ = d_go_tx.send(());

        td1.join().unwrap();
        assert!(
            td2.join().unwrap().is_err(),
            "older queued same-model autocomplete should be aborted"
        );
        td3.join().unwrap();
        assert!(!engine_dec.with_backend_ref(|b| b.executor().saw_abort_in_decode));
    }

    #[test]
    fn pinned_interactive_slot_survives_background_eviction_and_snapshots_under_pressure() {
        use lokalbot_infer_core::{
            DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget, ModelHandle, ModelLoadSpec,
            SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferRequest, KvQuant, Priority, Role, SpecMode,
            ThinkingMode,
        };

        #[derive(Default)]
        struct PinnedEvictTracker {
            inner: InMemoryGgmlExecutor,
            cleared: Vec<u16>,
            saved: Vec<u16>,
            restored: Vec<u16>,
            slot_kv: std::collections::HashMap<u16, usize>,
            max_total_kv: usize,
        }

        impl PinnedEvictTracker {
            fn record_kv(&mut self, slot: SlotId, end_pos: usize) -> Result<()> {
                let entry = self.slot_kv.entry(slot.0).or_insert(0);
                *entry = (*entry).max(end_pos);
                let total: usize = self.slot_kv.values().sum();
                self.max_total_kv = self.max_total_kv.max(total);
                if total > 4_096 {
                    return Err(anyhow!("unified KV overflow: total {total} > 4096"));
                }
                Ok(())
            }
        }

        impl GgmlExecutor for PinnedEvictTracker {
            fn open_model(
                &mut self,
                handle: ModelHandle,
                spec: &ModelLoadSpec,
                budget: &MemoryBudget,
            ) -> Result<()> {
                self.inner.open_model(handle, spec, budget)
            }
            fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
                self.inner.close_model(handle)
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                Ok(text
                    .split_whitespace()
                    .map(|w| match w {
                        "alpha" => 10,
                        "beta" => 20,
                        "gamma" => 30,
                        "delta" => 40,
                        _ => 50,
                    })
                    .collect())
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                self.inner.token_to_piece(handle, token, special)
            }
            fn is_eog(&self, handle: ModelHandle, token: i32) -> bool {
                self.inner.is_eog(handle, token)
            }
            fn apply_chat_template(
                &self,
                handle: ModelHandle,
                messages: &[ChatMessage],
                add_generation_prompt: bool,
            ) -> Result<String> {
                self.inner
                    .apply_chat_template(handle, messages, add_generation_prompt)
            }
            fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                self.inner.vocab_pieces(handle)
            }
            fn clear_slot_kv(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                if from_pos == 0 {
                    self.cleared.push(slot.0);
                    self.slot_kv.remove(&slot.0);
                } else if let Some(v) = self.slot_kv.get_mut(&slot.0) {
                    *v = (*v).min(from_pos as usize);
                }
                self.inner.clear_slot_kv(handle, slot, from_pos)
            }
            fn set_abort_flag(
                &mut self,
                handle: ModelHandle,
                flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                self.inner.set_abort_flag(handle, flag)
            }
            fn evaluate_prefill_chunk(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                request_last_logits: bool,
            ) -> Result<()> {
                self.record_kv(slot, pos_start as usize + chunk.len())?;
                self.inner.evaluate_prefill_chunk(
                    handle,
                    slot,
                    chunk,
                    pos_start,
                    request_last_logits,
                )
            }
            fn step_decode(
                &mut self,
                handle: ModelHandle,
                step: &DecodeSlotStep,
                grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                let outcome = self.inner.step_decode(handle, step, grammar_mask)?;
                self.record_kv(
                    step.slot,
                    step.position as usize
                        + step.prompt_prefix.len()
                        + outcome.committed_tokens.len(),
                )?;
                Ok(outcome)
            }
            fn save_slot_state(&mut self, _handle: ModelHandle, slot: SlotId) -> Result<Vec<u8>> {
                self.saved.push(slot.0);
                let len = self.slot_kv.get(&slot.0).copied().unwrap_or(0) as u32;
                Ok(len.to_le_bytes().to_vec())
            }
            fn restore_slot_state(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                state: &[u8],
            ) -> Result<()> {
                let restored_len = if state.len() >= 4 {
                    u32::from_le_bytes([state[0], state[1], state[2], state[3]]) as usize
                } else {
                    0
                };
                let other_live: usize = self
                    .slot_kv
                    .iter()
                    .filter(|&(&s, _)| s != slot.0)
                    .map(|(_, &n)| n)
                    .sum();
                let total = other_live.saturating_add(restored_len);
                if total > 4_096 {
                    return Err(anyhow!(
                        "unified KV overflow on restore: other_live={other_live} + restored={restored_len} > 4096"
                    ));
                }
                self.slot_kv.insert(slot.0, restored_len);
                self.max_total_kv = self.max_total_kv.max(total);
                self.restored.push(slot.0);
                self.inner.restore_slot_state(handle, slot, state)
            }
            fn compute_embeddings(
                &mut self,
                handle: ModelHandle,
                inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                self.inner.compute_embeddings(handle, inputs)
            }
            fn encode_media(
                &mut self,
                handle: ModelHandle,
                media: &MediaInput,
                scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                self.inner.encode_media(handle, media, scratch_budget)
            }
        }

        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4", 24_576),
            PinnedEvictTracker::default(),
        );
        let engine =
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap();
        engine
            .preload_model(&ModelLoadSpec {
                model_id: "pin4k".into(),
                model_path: PathBuf::from("/nonexistent/pin4k.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 4_096,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();

        let pinned_prompt = "alpha ".repeat(2_100);
        let ac_prompt = "beta ".repeat(1_200);
        let bg_medium = "gamma ".repeat(1_200);
        let bg_huge = "delta ".repeat(2_500);

        let run =
            |id: u64, role: Role, priority: Priority, conv: Option<&str>, prompt: String| -> u32 {
                let req = InferRequest {
                    request_id: id,
                    role,
                    priority,
                    model_id: "pin4k".into(),
                    model_path: "/nonexistent/pin4k.gguf".into(),
                    conversation_id: conv.map(String::from),
                    prompt,
                    max_answer_tokens: 2,
                    thinking_mode: ThinkingMode::HardOff,
                    ..Default::default()
                };
                let mut cached = 0;
                engine
                    .submit(req, &mut |ev| {
                        if ev.kind == InferEventKind::Done {
                            cached = ev.stats.cached_tokens;
                        }
                    })
                    .unwrap();
                cached
            };

        assert_eq!(
            run(
                1,
                Role::Think,
                Priority::Interactive,
                Some("chat-pinned"),
                pinned_prompt.clone()
            ),
            0
        );
        assert_eq!(
            run(
                2,
                Role::Autocomplete,
                Priority::Autocomplete,
                None,
                ac_prompt
            ),
            0
        );

        let cleared_before = engine.with_backend_ref(|b| b.executor().cleared.len());
        assert_eq!(
            run(3, Role::Think, Priority::Processing, None, bg_medium),
            0
        );
        let cleared_pass1 =
            engine.with_backend_ref(|b| b.executor().cleared[cleared_before..].to_vec());
        assert!(
            cleared_pass1.contains(&2),
            "expected unpinned slot 2 evicted: {cleared_pass1:?}"
        );
        assert!(
            !cleared_pass1.contains(&0),
            "pinned slot 0 must survive while unpinned slot 2 frees room: {cleared_pass1:?}"
        );

        let saved_before = engine.with_backend_ref(|b| b.executor().saved.len());
        assert_eq!(run(4, Role::Think, Priority::Processing, None, bg_huge), 0);
        let saved_pass2 = engine.with_backend_ref(|b| b.executor().saved[saved_before..].to_vec());
        assert!(
            saved_pass2.contains(&0),
            "expected pinned slot 0 snapshotted before clearing under extreme pressure"
        );

        let follow_up_cached = run(
            5,
            Role::Think,
            Priority::Interactive,
            Some("chat-pinned"),
            format!("{pinned_prompt} followup"),
        );
        assert!(
            follow_up_cached >= 2_099,
            "expected pinned slot restored from snapshot, got cached={follow_up_cached}"
        );
        engine.with_backend_ref(|b| {
            assert!(b.executor().restored.contains(&0));
            assert!(
                b.executor().max_total_kv <= 4_096,
                "max_total_kv {} exceeded 4096",
                b.executor().max_total_kv
            );
        });
    }

    #[test]
    fn partial_utf8_tokens_advance_explicit_thinking_budget_and_flush_on_close() {
        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, ThinkingDialect, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferFlags, InferRequest, InferStats, KvQuant, Priority,
            Role, SpecMode, ThinkingMode,
        };

        struct SplitUtf8BudgetExecutor {
            vocab: Vec<Vec<u8>>,
            script: Vec<i32>,
            cursor: usize,
            injected_close: bool,
        }

        impl GgmlExecutor for SplitUtf8BudgetExecutor {
            fn open_model(
                &mut self,
                _handle: ModelHandle,
                _spec: &ModelLoadSpec,
                _budget: &MemoryBudget,
            ) -> Result<()> {
                Ok(())
            }
            fn close_model(&mut self, _handle: ModelHandle) -> Result<()> {
                Ok(())
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                if text == "</think>\n" {
                    return Ok(vec![4]);
                }
                Ok(vec![10, 11, 12, 13])
            }
            fn token_to_bytes(
                &mut self,
                _handle: ModelHandle,
                token: i32,
                _special: bool,
            ) -> Result<Vec<u8>> {
                Ok(self.vocab.get(token as usize).cloned().unwrap_or_default())
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                Ok(
                    String::from_utf8_lossy(&self.token_to_bytes(handle, token, special)?)
                        .into_owned(),
                )
            }
            fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
                token == 0
            }
            fn apply_chat_template(
                &self,
                _handle: ModelHandle,
                _messages: &[ChatMessage],
                _add_generation_prompt: bool,
            ) -> Result<String> {
                Ok("<|im_start|>user\nhi<|im_end|>\n<|im_start|>assistant\n".into())
            }
            fn vocab_pieces(&mut self, _handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                Ok(Arc::new(
                    self.vocab
                        .iter()
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .collect(),
                ))
            }
            fn thinking_dialect_override(&self, _handle: ModelHandle) -> Option<ThinkingDialect> {
                Some(ThinkingDialect::QwenThinkTag)
            }
            fn clear_slot_kv(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _from_pos: u32,
            ) -> Result<()> {
                Ok(())
            }
            fn set_abort_flag(
                &mut self,
                _handle: ModelHandle,
                _flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                Ok(())
            }
            fn evaluate_prefill_chunk(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                chunk: &[i32],
                _pos_start: u32,
                _request_last_logits: bool,
            ) -> Result<()> {
                if chunk.contains(&2) {
                    self.injected_close = true;
                }
                Ok(())
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                let pending = match &step.rows {
                    DecodeRows::Exact { pending_token, .. }
                    | DecodeRows::FrontPrefetch { pending_token, .. } => *pending_token,
                };
                let tok = if pending == 4 {
                    5
                } else if pending == 5 {
                    0
                } else {
                    let t = self.script.get(self.cursor).copied().unwrap_or(0);
                    self.cursor += 1;
                    t
                };
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: vec![pending],
                    emitted_token: tok,
                    first_word_confidence: Some(0.9),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: Vec::new(),
                        accepted_prefix: 0,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn save_slot_state(&mut self, _handle: ModelHandle, _slot: SlotId) -> Result<Vec<u8>> {
                Ok(vec![1])
            }
            fn restore_slot_state(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _state: &[u8],
            ) -> Result<()> {
                Ok(())
            }
            fn compute_embeddings(
                &mut self,
                _handle: ModelHandle,
                _inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                Ok(Vec::new())
            }
            fn encode_media(
                &mut self,
                _handle: ModelHandle,
                _media: &MediaInput,
                _scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                Ok(MediaEmbeddings {
                    token_count: 0,
                    hidden_dim: 0,
                    values: Vec::new(),
                })
            }
        }

        let vocab = vec![
            b"<eos>".to_vec(),
            b"<think>".to_vec(),
            vec![0xC3],
            vec![0xA9],
            b"</think>\n".to_vec(),
            br#"{"ok":true}"#.to_vec(),
        ];
        let exec = SplitUtf8BudgetExecutor {
            vocab,
            script: vec![1, 2, 3, 0],
            cursor: 0,
            injected_close: false,
        };
        let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
        let engine =
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap();
        engine
            .preload_model(&ModelLoadSpec {
                model_id: "qwen-split".into(),
                model_path: PathBuf::from("/nonexistent/qwen-split.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 64,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();

        let req = InferRequest {
            request_id: 1,
            role: Role::Think,
            priority: Priority::Interactive,
            model_id: "qwen-split".into(),
            model_path: "/nonexistent/qwen-split.gguf".into(),
            messages: vec![ChatMessage {
                role: "user".into(),
                content: "hi".into(),
            }],
            max_answer_tokens: 4,
            thinking_mode: ThinkingMode::BudgetTokens(1),
            flags: InferFlags(InferFlags::STREAM_THINKING),
            ..Default::default()
        };
        let mut thinking = String::new();
        let mut answer = String::new();
        let mut stats = InferStats::default();
        engine
            .submit(req, &mut |ev| match ev.kind {
                InferEventKind::ThinkingDelta => thinking.push_str(&ev.text),
                InferEventKind::AnswerDelta => answer.push_str(&ev.text),
                InferEventKind::Done => stats = ev.stats,
                _ => {}
            })
            .unwrap();
        assert_eq!(stats.thinking_tokens, 1);
        assert!(thinking.contains('\u{FFFD}'));
        assert_eq!(answer, r#"{"ok":true}"#);
        assert!(engine.with_backend_ref(|b| b.executor().injected_close));
    }

    #[test]
    fn http_compat_end_to_end_stop_usage_context_length_and_zero_ceiling() {
        use std::io::{Read, Write};
        use std::net::TcpStream;

        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::LoopbackHttpServer;
        use lokalbot_infer_proto::{ChatMessage, KvQuant, Role, SpecMode};
        use serde_json::Value;

        struct ScriptedHttpExecutor {
            vocab: Vec<Vec<u8>>,
            script: Vec<i32>,
            cursor: usize,
        }

        impl GgmlExecutor for ScriptedHttpExecutor {
            fn open_model(
                &mut self,
                _handle: ModelHandle,
                _spec: &ModelLoadSpec,
                _budget: &MemoryBudget,
            ) -> Result<()> {
                Ok(())
            }
            fn close_model(&mut self, _handle: ModelHandle) -> Result<()> {
                Ok(())
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                self.cursor = 0;
                let count = text.split_whitespace().count().max(1);
                Ok((0..count).map(|i| 10 + (i as i32)).collect())
            }
            fn token_to_bytes(
                &mut self,
                _handle: ModelHandle,
                token: i32,
                _special: bool,
            ) -> Result<Vec<u8>> {
                Ok(self
                    .vocab
                    .get(token as usize)
                    .cloned()
                    .unwrap_or_else(|| b"x".to_vec()))
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                Ok(
                    String::from_utf8_lossy(&self.token_to_bytes(handle, token, special)?)
                        .into_owned(),
                )
            }
            fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
                token == 0
            }
            fn apply_chat_template(
                &self,
                _handle: ModelHandle,
                messages: &[ChatMessage],
                _add_generation_prompt: bool,
            ) -> Result<String> {
                Ok(messages
                    .iter()
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join(" "))
            }
            fn vocab_pieces(&mut self, _handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                Ok(Arc::new(
                    self.vocab
                        .iter()
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .collect(),
                ))
            }
            fn clear_slot_kv(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _from_pos: u32,
            ) -> Result<()> {
                Ok(())
            }
            fn set_abort_flag(
                &mut self,
                _handle: ModelHandle,
                _flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                Ok(())
            }
            fn evaluate_prefill_chunk(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _chunk: &[i32],
                _pos_start: u32,
                _request_last_logits: bool,
            ) -> Result<()> {
                Ok(())
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                let pending = match &step.rows {
                    DecodeRows::Exact { pending_token, .. }
                    | DecodeRows::FrontPrefetch { pending_token, .. } => *pending_token,
                };
                let tok = self.script.get(self.cursor).copied().unwrap_or(1);
                self.cursor += 1;
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: vec![pending],
                    emitted_token: tok,
                    first_word_confidence: Some(0.9),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: Vec::new(),
                        accepted_prefix: 0,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn save_slot_state(&mut self, _handle: ModelHandle, _slot: SlotId) -> Result<Vec<u8>> {
                Ok(vec![1])
            }
            fn restore_slot_state(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _state: &[u8],
            ) -> Result<()> {
                Ok(())
            }
            fn compute_embeddings(
                &mut self,
                _handle: ModelHandle,
                _inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                Ok(Vec::new())
            }
            fn encode_media(
                &mut self,
                _handle: ModelHandle,
                _media: &MediaInput,
                _scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                Ok(MediaEmbeddings {
                    token_count: 0,
                    hidden_dim: 0,
                    values: Vec::new(),
                })
            }
        }

        let vocab = vec![
            b"<eos>".to_vec(),
            b"hello ".to_vec(),
            b"ST".to_vec(),
            b"OP".to_vec(),
            b" trailing".to_vec(),
        ];
        let exec = ScriptedHttpExecutor {
            vocab,
            script: vec![1, 2, 3, 4, 4, 4, 4, 4],
            cursor: 0,
        };
        let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
        let engine = Arc::new(
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap(),
        );
        engine
            .preload_model(&ModelLoadSpec {
                model_id: "http-m".into(),
                model_path: PathBuf::from("/nonexistent/http-m.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 12,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();

        let shutdown = engine.shutdown_flag();
        let token = "test-bearer-token".to_string();
        let mut server =
            LoopbackHttpServer::bind_localhost(0, token.clone(), shutdown, engine).unwrap();
        let addr = server.addr();

        let post = |path: &str, body: &str| -> String {
            let mut stream = TcpStream::connect(addr).unwrap();
            let raw = format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(raw.as_bytes()).unwrap();
            let mut resp = String::new();
            stream.read_to_string(&mut resp).unwrap();
            resp
        };

        let stop_non_stream = post(
            "/v1/chat/completions",
            r#"{"model":"http-m","stop":["STOP"],"max_tokens":8,"messages":[{"role":"user","content":"one two"}]}"#,
        );
        assert!(stop_non_stream.starts_with("HTTP/1.1 200"));
        let stop_body: Value =
            serde_json::from_str(stop_non_stream.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(stop_body["choices"][0]["message"]["content"], "hello ");
        assert_eq!(stop_body["choices"][0]["finish_reason"], "stop");
        assert!(stop_body["usage"]["prompt_tokens"].as_u64().unwrap() > 0);
        assert!(stop_body["usage"]["completion_tokens"].as_u64().unwrap() > 0);

        let stop_stream = post(
            "/v1/chat/completions",
            r#"{"model":"http-m","stream":true,"stop":["STOP"],"max_tokens":8,"messages":[{"role":"user","content":"one two"}]}"#,
        );
        assert!(stop_stream.starts_with("HTTP/1.1 200 OK"));
        let mut stream_usage: Option<Value> = None;
        for line in stop_stream.lines() {
            if let Some(data) = line.strip_prefix("data: ")
                && data != "[DONE]"
                && let Ok(val) = serde_json::from_str::<Value>(data)
                && val.get("usage").is_some_and(Value::is_object)
            {
                stream_usage = Some(val["usage"].clone());
            }
        }
        let u = stream_usage.expect("streaming stop must report usage");
        assert!(u["prompt_tokens"].as_u64().unwrap() > 0);
        assert!(u["completion_tokens"].as_u64().unwrap() > 0);

        let zero_resp = post(
            "/v1/chat/completions",
            r#"{"model":"http-m","max_completion_tokens":0,"messages":[{"role":"user","content":"one two"}]}"#,
        );
        assert!(zero_resp.starts_with("HTTP/1.1 200"));
        let zero_body: Value =
            serde_json::from_str(zero_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(zero_body["choices"][0]["message"]["content"], "");
        assert_eq!(zero_body["choices"][0]["finish_reason"], "length");
        assert_eq!(zero_body["usage"]["completion_tokens"], 0);
        assert_eq!(zero_body["usage"]["prompt_tokens"], 2);

        let null_fallback = post(
            "/v1/chat/completions",
            r#"{"model":"http-m","max_completion_tokens":null,"max_tokens":2,"messages":[{"role":"user","content":"one two"}]}"#,
        );
        assert!(null_fallback.starts_with("HTTP/1.1 200"));
        let null_body: Value =
            serde_json::from_str(null_fallback.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(null_body["usage"]["completion_tokens"], 2);
        assert_eq!(null_body["choices"][0]["finish_reason"], "length");

        let eleven_words = "a b c d e f g h i j k";
        let ctx_cmpl = post(
            "/v1/completions",
            &format!(r#"{{"model":"http-m","prompt":"{eleven_words}","max_tokens":8}}"#),
        );
        assert!(ctx_cmpl.starts_with("HTTP/1.1 200"));
        let ctx_body: Value =
            serde_json::from_str(ctx_cmpl.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(ctx_body["choices"][0]["finish_reason"], "length");

        let ctx_cmpl_stream = post(
            "/v1/completions",
            &format!(
                r#"{{"model":"http-m","prompt":"{eleven_words}","max_tokens":8,"stream":true}}"#
            ),
        );
        assert!(ctx_cmpl_stream.starts_with("HTTP/1.1 200 OK"));
        assert!(ctx_cmpl_stream.contains(r#""finish_reason":"length""#));

        let ctx_llama = post(
            "/completion",
            &format!(
                r#"{{"model":"http-m","prompt":"{eleven_words}","n_predict":8,"stream":false}}"#
            ),
        );
        assert!(ctx_llama.starts_with("HTTP/1.1 200"));
        let ctx_llama_body: Value =
            serde_json::from_str(ctx_llama.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(ctx_llama_body["stop_type"], "limit");
        assert_eq!(ctx_llama_body["stopped_limit"], true);

        server.stop();
    }

    #[test]
    fn unified_kv_admission_counts_active_unshared_checkpoints() {
        use std::collections::HashMap;
        use std::sync::mpsc;
        use std::thread;
        use std::time::Duration;

        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferRequest, KvQuant, Priority, Role, SpecMode,
            ThinkingMode,
        };

        struct UnsharedCheckpointKvExecutor {
            n_ctx: usize,
            slot_kv: HashMap<u16, usize>,
            shared_with: HashMap<u16, u16>,
            max_total_kv: usize,
            saw_unshared_copy: bool,
            decode_enter_tx: Option<mpsc::Sender<()>>,
            decode_gate_rx: Option<mpsc::Receiver<()>>,
        }

        impl UnsharedCheckpointKvExecutor {
            fn physical_total_kv(&self) -> usize {
                self.slot_kv
                    .iter()
                    .filter(|(s, _)| !self.shared_with.contains_key(s))
                    .map(|(_, &n)| n)
                    .sum()
            }

            fn record_kv(&mut self, slot: SlotId, end_pos: usize) -> Result<()> {
                let entry = self.slot_kv.entry(slot.0).or_insert(0);
                *entry = (*entry).max(end_pos);
                let total = self.physical_total_kv();
                self.max_total_kv = self.max_total_kv.max(total);
                if total > self.n_ctx {
                    return Err(anyhow!(
                        "unified KV overflow with unshared checkpoints: {total} > {}",
                        self.n_ctx
                    ));
                }
                Ok(())
            }
        }

        impl GgmlExecutor for UnsharedCheckpointKvExecutor {
            fn open_model(
                &mut self,
                _handle: ModelHandle,
                _spec: &ModelLoadSpec,
                _budget: &MemoryBudget,
            ) -> Result<()> {
                Ok(())
            }
            fn close_model(&mut self, _handle: ModelHandle) -> Result<()> {
                Ok(())
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                Ok(text
                    .split_whitespace()
                    .map(|w| match w {
                        "alpha" => 10,
                        "beta" => 20,
                        "gamma" => 30,
                        _ => 40,
                    })
                    .collect())
            }
            fn token_to_piece(
                &mut self,
                _handle: ModelHandle,
                _token: i32,
                _special: bool,
            ) -> Result<String> {
                Ok("x".into())
            }
            fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
                token == 2
            }
            fn apply_chat_template(
                &self,
                _handle: ModelHandle,
                messages: &[ChatMessage],
                _add_generation_prompt: bool,
            ) -> Result<String> {
                Ok(messages
                    .iter()
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join(" "))
            }
            fn vocab_pieces(&mut self, _handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                Ok(Arc::new(vec!["x".into(); 16]))
            }
            fn supports_partial_kv_rollback(&self, _handle: ModelHandle) -> bool {
                false
            }
            fn copy_slot_kv(
                &mut self,
                _handle: ModelHandle,
                from: SlotId,
                to: SlotId,
            ) -> Result<bool> {
                let len = self.slot_kv.get(&from.0).copied().unwrap_or(0);
                self.slot_kv.insert(to.0, len);
                self.shared_with.insert(to.0, from.0);
                self.saw_unshared_copy = true;
                Ok(true)
            }
            fn clear_slot_kv(
                &mut self,
                _handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                if from_pos == 0 {
                    self.slot_kv.remove(&slot.0);
                    self.shared_with.remove(&slot.0);
                    self.shared_with.retain(|_, src| *src != slot.0);
                } else if let Some(v) = self.slot_kv.get_mut(&slot.0) {
                    *v = (*v).min(from_pos as usize);
                }
                Ok(())
            }
            fn set_abort_flag(
                &mut self,
                _handle: ModelHandle,
                _flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                Ok(())
            }
            fn evaluate_prefill_chunk(
                &mut self,
                _handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                _request_last_logits: bool,
            ) -> Result<()> {
                self.record_kv(slot, pos_start as usize + chunk.len())
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                if step.slot == SlotId(2)
                    && let Some(tx) = self.decode_enter_tx.take()
                {
                    let _ = tx.send(());
                    if let Some(rx) = self.decode_gate_rx.take() {
                        let _ = rx.recv_timeout(Duration::from_secs(2));
                    }
                }
                let pending = match &step.rows {
                    DecodeRows::Exact { pending_token, .. }
                    | DecodeRows::FrontPrefetch { pending_token, .. } => *pending_token,
                };
                self.record_kv(step.slot, step.position as usize + 1)?;
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: vec![pending],
                    emitted_token: 3,
                    first_word_confidence: Some(0.9),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: Vec::new(),
                        accepted_prefix: 0,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn save_slot_state(&mut self, _handle: ModelHandle, _slot: SlotId) -> Result<Vec<u8>> {
                Ok(vec![1])
            }
            fn restore_slot_state(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _state: &[u8],
            ) -> Result<()> {
                Ok(())
            }
            fn compute_embeddings(
                &mut self,
                _handle: ModelHandle,
                _inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                Ok(Vec::new())
            }
            fn encode_media(
                &mut self,
                _handle: ModelHandle,
                _media: &MediaInput,
                _scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                Ok(MediaEmbeddings {
                    token_count: 0,
                    hidden_dim: 0,
                    values: Vec::new(),
                })
            }
        }

        let (enter_tx, enter_rx) = mpsc::channel();
        let (gate_tx, gate_rx) = mpsc::channel();
        let exec = UnsharedCheckpointKvExecutor {
            n_ctx: 64,
            slot_kv: HashMap::new(),
            shared_with: HashMap::new(),
            max_total_kv: 0,
            saw_unshared_copy: false,
            decode_enter_tx: Some(enter_tx),
            decode_gate_rx: Some(gate_rx),
        };
        let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
        let engine = Arc::new(
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap(),
        );
        engine
            .preload_model(&ModelLoadSpec {
                model_id: "hybrid64".into(),
                model_path: PathBuf::from("/nonexistent/hybrid64.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 64,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();

        let seed_ac = InferRequest {
            request_id: 1,
            role: Role::Autocomplete,
            priority: Priority::Autocomplete,
            model_id: "hybrid64".into(),
            model_path: "/nonexistent/hybrid64.gguf".into(),
            prompt: "alpha ".repeat(21),
            max_answer_tokens: 0,
            prefill_only: true,
            thinking_mode: ThinkingMode::HardOff,
            ..Default::default()
        };
        engine.submit(seed_ac, &mut |_| {}).unwrap();
        assert!(engine.with_backend_ref(|b| b.executor().saw_unshared_copy));

        let e1 = Arc::clone(&engine);
        let t1 = thread::spawn(move || {
            let req = InferRequest {
                request_id: 2,
                role: Role::Autocomplete,
                priority: Priority::Autocomplete,
                model_id: "hybrid64".into(),
                model_path: "/nonexistent/hybrid64.gguf".into(),
                prompt: "beta ".repeat(20),
                max_answer_tokens: 16,
                thinking_mode: ThinkingMode::HardOff,
                ..Default::default()
            };
            let mut done = false;
            e1.submit(req, &mut |ev| {
                if ev.kind == InferEventKind::Done {
                    done = true;
                }
            })
            .unwrap();
            assert!(done);
        });

        enter_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("slot 2 entered decode with unshared checkpoint");

        let e2 = Arc::clone(&engine);
        let t2 = thread::spawn(move || {
            let req = InferRequest {
                request_id: 3,
                role: Role::Think,
                priority: Priority::Interactive,
                model_id: "hybrid64".into(),
                model_path: "/nonexistent/hybrid64.gguf".into(),
                prompt: "gamma ".repeat(12),
                max_answer_tokens: 4,
                thinking_mode: ThinkingMode::HardOff,
                ..Default::default()
            };
            let mut done = false;
            e2.submit(req, &mut |ev| {
                if ev.kind == InferEventKind::Done {
                    done = true;
                }
            })
            .unwrap();
            assert!(done);
        });

        thread::sleep(Duration::from_millis(40));
        let _ = gate_tx.send(());
        t1.join().unwrap();
        t2.join().unwrap();

        engine.with_backend_ref(|b| {
            assert!(
                b.executor().max_total_kv <= 64,
                "max_total_kv {} exceeded 64",
                b.executor().max_total_kv
            );
        });
    }

    #[test]
    fn forced_thinking_close_evicts_idle_sibling_kv_before_injecting_close_tokens() {
        use std::collections::HashMap;

        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, ThinkingDialect, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferFlags, InferRequest, KvQuant, Priority, Role,
            SpecMode, ThinkingMode,
        };

        struct CloseEvictExecutor {
            n_ctx: usize,
            vocab: Vec<Vec<u8>>,
            slot_kv: HashMap<u16, usize>,
            cleared_slots: Vec<u16>,
            max_total_kv: usize,
            think_steps: usize,
        }

        impl CloseEvictExecutor {
            fn record_kv(&mut self, slot: SlotId, end_pos: usize) -> Result<()> {
                let entry = self.slot_kv.entry(slot.0).or_insert(0);
                *entry = (*entry).max(end_pos);
                let total: usize = self.slot_kv.values().sum();
                self.max_total_kv = self.max_total_kv.max(total);
                if total > self.n_ctx {
                    return Err(anyhow!(
                        "unified KV overflow during forced close: {total} > {}",
                        self.n_ctx
                    ));
                }
                Ok(())
            }
        }

        impl GgmlExecutor for CloseEvictExecutor {
            fn open_model(
                &mut self,
                _handle: ModelHandle,
                _spec: &ModelLoadSpec,
                _budget: &MemoryBudget,
            ) -> Result<()> {
                Ok(())
            }
            fn close_model(&mut self, _handle: ModelHandle) -> Result<()> {
                Ok(())
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                if text == "</think>\n" {
                    return Ok(vec![4, 5]);
                }
                let count = text.split_whitespace().count().max(1);
                Ok((0..count).map(|i| 10 + (i as i32)).collect())
            }
            fn token_to_bytes(
                &mut self,
                _handle: ModelHandle,
                token: i32,
                _special: bool,
            ) -> Result<Vec<u8>> {
                Ok(self
                    .vocab
                    .get(token as usize)
                    .cloned()
                    .unwrap_or_else(|| b"x".to_vec()))
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                Ok(
                    String::from_utf8_lossy(&self.token_to_bytes(handle, token, special)?)
                        .into_owned(),
                )
            }
            fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
                token == 0
            }
            fn apply_chat_template(
                &self,
                _handle: ModelHandle,
                messages: &[ChatMessage],
                _add_generation_prompt: bool,
            ) -> Result<String> {
                Ok(messages
                    .iter()
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join(" "))
            }
            fn vocab_pieces(&mut self, _handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                Ok(Arc::new(
                    self.vocab
                        .iter()
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .collect(),
                ))
            }
            fn thinking_dialect_override(&self, _handle: ModelHandle) -> Option<ThinkingDialect> {
                Some(ThinkingDialect::QwenThinkTag)
            }
            fn clear_slot_kv(
                &mut self,
                _handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                if from_pos == 0 {
                    self.cleared_slots.push(slot.0);
                    self.slot_kv.remove(&slot.0);
                } else if let Some(v) = self.slot_kv.get_mut(&slot.0) {
                    *v = (*v).min(from_pos as usize);
                }
                Ok(())
            }
            fn set_abort_flag(
                &mut self,
                _handle: ModelHandle,
                _flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                Ok(())
            }
            fn evaluate_prefill_chunk(
                &mut self,
                _handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                _request_last_logits: bool,
            ) -> Result<()> {
                self.record_kv(slot, pos_start as usize + chunk.len())
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                let pending = match &step.rows {
                    DecodeRows::Exact { pending_token, .. }
                    | DecodeRows::FrontPrefetch { pending_token, .. } => *pending_token,
                };
                self.record_kv(
                    step.slot,
                    step.position as usize + step.prompt_prefix.len() + 1,
                )?;
                let emitted = if step.slot == SlotId(2) {
                    0
                } else if pending == 5 {
                    6
                } else if pending == 6 {
                    0
                } else if self.think_steps == 0 {
                    self.think_steps += 1;
                    1
                } else {
                    self.think_steps += 1;
                    2
                };
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: vec![pending],
                    emitted_token: emitted,
                    first_word_confidence: Some(0.9),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: Vec::new(),
                        accepted_prefix: 0,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn save_slot_state(&mut self, _handle: ModelHandle, _slot: SlotId) -> Result<Vec<u8>> {
                Ok(vec![1])
            }
            fn restore_slot_state(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _state: &[u8],
            ) -> Result<()> {
                Ok(())
            }
            fn compute_embeddings(
                &mut self,
                _handle: ModelHandle,
                _inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                Ok(Vec::new())
            }
            fn encode_media(
                &mut self,
                _handle: ModelHandle,
                _media: &MediaInput,
                _scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                Ok(MediaEmbeddings {
                    token_count: 0,
                    hidden_dim: 0,
                    values: Vec::new(),
                })
            }
        }

        let vocab = vec![
            b"<eos>".to_vec(),
            b"<think>".to_vec(),
            b"t".to_vec(),
            b"u".to_vec(),
            b"</think>".to_vec(),
            b"\n".to_vec(),
            br#"{"ok":true}"#.to_vec(),
        ];
        let exec = CloseEvictExecutor {
            n_ctx: 16,
            vocab,
            slot_kv: HashMap::new(),
            cleared_slots: Vec::new(),
            max_total_kv: 0,
            think_steps: 0,
        };
        let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
        let engine =
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap();
        engine
            .preload_model(&ModelLoadSpec {
                model_id: "close16".into(),
                model_path: PathBuf::from("/nonexistent/close16.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 16,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();

        let idle_ac = InferRequest {
            request_id: 1,
            role: Role::Autocomplete,
            priority: Priority::Autocomplete,
            model_id: "close16".into(),
            model_path: "/nonexistent/close16.gguf".into(),
            prompt: "a b c d e f".into(),
            max_answer_tokens: 1,
            thinking_mode: ThinkingMode::HardOff,
            ..Default::default()
        };
        engine.submit(idle_ac, &mut |_| {}).unwrap();

        let cleared_before = engine.with_backend_ref(|b| b.executor().cleared_slots.len());
        let chat = InferRequest {
            request_id: 2,
            role: Role::Think,
            priority: Priority::Interactive,
            model_id: "close16".into(),
            model_path: "/nonexistent/close16.gguf".into(),
            messages: vec![ChatMessage {
                role: "user".into(),
                content: "one two three four".into(),
            }],
            max_answer_tokens: 4,
            thinking_mode: ThinkingMode::ModelDefault,
            flags: InferFlags(InferFlags::STREAM_THINKING),
            ..Default::default()
        };
        let mut answer = String::new();
        engine
            .submit(chat, &mut |ev| {
                if ev.kind == InferEventKind::AnswerDelta {
                    answer.push_str(&ev.text);
                }
            })
            .unwrap();

        assert_eq!(answer, r#"{"ok":true}"#);
        engine.with_backend_ref(|b| {
            let new_clears = &b.executor().cleared_slots[cleared_before..];
            assert!(
                new_clears.contains(&2),
                "expected idle slot 2 evicted before close injection: {new_clears:?}"
            );
            assert!(
                b.executor().max_total_kv <= 16,
                "max_total_kv {} exceeded 16",
                b.executor().max_total_kv
            );
        });
    }

    #[test]
    fn dflash2_model_default_thinking_spec_cap_respects_sibling_effective_ctx() {
        use std::sync::mpsc;
        use std::thread;
        use std::time::Duration;

        use lokalbot_infer_core::{
            AheadVerdict, DecodeRows, DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget,
            ModelHandle, ModelLoadSpec, SlotId, ThinkingDialect, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferFlags, InferRequest, KvQuant, Priority, Role,
            SpecMode, ThinkingMode,
        };

        struct DFlashEffectiveCtxExecutor {
            vocab: Vec<Vec<u8>>,
            slot0_opened_tx: Option<mpsc::Sender<()>>,
            slot0_wait_sibling_rx: Option<mpsc::Receiver<()>>,
            slot1_prefill_active: bool,
            limits_while_sibling_active: Vec<usize>,
            slot0_step: usize,
        }

        impl GgmlExecutor for DFlashEffectiveCtxExecutor {
            fn open_model(
                &mut self,
                _handle: ModelHandle,
                _spec: &ModelLoadSpec,
                _budget: &MemoryBudget,
            ) -> Result<()> {
                Ok(())
            }
            fn close_model(&mut self, _handle: ModelHandle) -> Result<()> {
                Ok(())
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                if text == "</think>\n" {
                    return Ok(vec![3]);
                }
                if text == "SIBLING1024" {
                    self.slot1_prefill_active = true;
                    return Ok((0..1_024).map(|i| 10 + i).collect());
                }
                let count = text.split_whitespace().count().max(1);
                Ok((0..count).map(|i| 10 + (i as i32)).collect())
            }
            fn token_to_bytes(
                &mut self,
                _handle: ModelHandle,
                token: i32,
                _special: bool,
            ) -> Result<Vec<u8>> {
                Ok(self
                    .vocab
                    .get(token as usize)
                    .cloned()
                    .unwrap_or_else(|| b"x".to_vec()))
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                Ok(
                    String::from_utf8_lossy(&self.token_to_bytes(handle, token, special)?)
                        .into_owned(),
                )
            }
            fn is_eog(&self, _handle: ModelHandle, token: i32) -> bool {
                token == 0
            }
            fn apply_chat_template(
                &self,
                _handle: ModelHandle,
                messages: &[ChatMessage],
                _add_generation_prompt: bool,
            ) -> Result<String> {
                Ok(messages
                    .iter()
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join(" "))
            }
            fn vocab_pieces(&mut self, _handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                Ok(Arc::new(
                    self.vocab
                        .iter()
                        .map(|b| String::from_utf8_lossy(b).into_owned())
                        .collect(),
                ))
            }
            fn thinking_dialect_override(&self, _handle: ModelHandle) -> Option<ThinkingDialect> {
                Some(ThinkingDialect::QwenThinkTag)
            }
            fn active_spec_mode(&self, _handle: ModelHandle) -> Option<SpecMode> {
                Some(SpecMode::DFlash2)
            }
            fn draft_block_limit(&self, _handle: ModelHandle) -> Option<usize> {
                Some(8)
            }
            fn propose_draft_tokens(
                &mut self,
                _handle: ModelHandle,
                slot: SlotId,
                _pos0: u32,
                _last_token: i32,
                limit: usize,
            ) -> Result<Vec<i32>> {
                if slot == SlotId(0) && self.slot1_prefill_active {
                    self.limits_while_sibling_active.push(limit);
                }
                Ok(vec![2; limit])
            }
            fn clear_slot_kv(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _from_pos: u32,
            ) -> Result<()> {
                Ok(())
            }
            fn set_abort_flag(
                &mut self,
                _handle: ModelHandle,
                _flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                Ok(())
            }
            fn evaluate_prefill_chunk(
                &mut self,
                _handle: ModelHandle,
                slot: SlotId,
                _chunk: &[i32],
                _pos_start: u32,
                _request_last_logits: bool,
            ) -> Result<()> {
                if slot == SlotId(1) {
                    self.slot1_prefill_active = true;
                }
                Ok(())
            }
            fn step_decode(
                &mut self,
                _handle: ModelHandle,
                step: &DecodeSlotStep,
                _grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                let (pending, proposals) = match &step.rows {
                    DecodeRows::Exact {
                        pending_token,
                        acceptable_proposals,
                    } => (*pending_token, acceptable_proposals.as_slice()),
                    DecodeRows::FrontPrefetch { pending_token, .. } => (*pending_token, &[][..]),
                };
                if step.slot == SlotId(1) {
                    self.slot1_prefill_active = false;
                    return Ok(VerifyOutcome {
                        slot: step.slot,
                        committed_tokens: vec![pending],
                        emitted_token: 0,
                        first_word_confidence: Some(0.9),
                        emitted_logprob: None,
                        top_logprobs: Vec::new(),
                        verdict: AheadVerdict {
                            proposed_tokens: Vec::new(),
                            accepted_prefix: 0,
                            front_lookahead_hits: 0,
                        },
                    });
                }
                self.slot0_step += 1;
                if self.slot0_step == 1
                    && let Some(tx) = self.slot0_opened_tx.take()
                {
                    let _ = tx.send(());
                    if let Some(rx) = self.slot0_wait_sibling_rx.take() {
                        let _ = rx.recv_timeout(Duration::from_secs(2));
                    }
                    return Ok(VerifyOutcome {
                        slot: step.slot,
                        committed_tokens: vec![pending],
                        emitted_token: 1,
                        first_word_confidence: Some(0.9),
                        emitted_logprob: None,
                        top_logprobs: Vec::new(),
                        verdict: AheadVerdict {
                            proposed_tokens: Vec::new(),
                            accepted_prefix: 0,
                            front_lookahead_hits: 0,
                        },
                    });
                }
                if pending == 4 {
                    return Ok(VerifyOutcome {
                        slot: step.slot,
                        committed_tokens: vec![pending],
                        emitted_token: 0,
                        first_word_confidence: Some(0.9),
                        emitted_logprob: None,
                        top_logprobs: Vec::new(),
                        verdict: AheadVerdict {
                            proposed_tokens: proposals.to_vec(),
                            accepted_prefix: 0,
                            front_lookahead_hits: 0,
                        },
                    });
                }
                let mut committed = Vec::with_capacity(1 + proposals.len());
                committed.push(pending);
                committed.extend_from_slice(proposals);
                let emitted = if pending == 3 { 4 } else { 2 };
                Ok(VerifyOutcome {
                    slot: step.slot,
                    committed_tokens: committed,
                    emitted_token: emitted,
                    first_word_confidence: Some(0.9),
                    emitted_logprob: None,
                    top_logprobs: Vec::new(),
                    verdict: AheadVerdict {
                        proposed_tokens: proposals.to_vec(),
                        accepted_prefix: proposals.len() as u32,
                        front_lookahead_hits: 0,
                    },
                })
            }
            fn save_slot_state(&mut self, _handle: ModelHandle, _slot: SlotId) -> Result<Vec<u8>> {
                Ok(vec![1])
            }
            fn restore_slot_state(
                &mut self,
                _handle: ModelHandle,
                _slot: SlotId,
                _state: &[u8],
            ) -> Result<()> {
                Ok(())
            }
            fn compute_embeddings(
                &mut self,
                _handle: ModelHandle,
                _inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                Ok(Vec::new())
            }
            fn encode_media(
                &mut self,
                _handle: ModelHandle,
                _media: &MediaInput,
                _scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                Ok(MediaEmbeddings {
                    token_count: 0,
                    hidden_dim: 0,
                    values: Vec::new(),
                })
            }
        }

        let (opened_tx, opened_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel();
        let vocab = vec![
            b"<eos>".to_vec(),
            b"<think>".to_vec(),
            b"t".to_vec(),
            b"</think>\n".to_vec(),
            b"ok".to_vec(),
        ];
        let exec = DFlashEffectiveCtxExecutor {
            vocab,
            slot0_opened_tx: Some(opened_tx),
            slot0_wait_sibling_rx: Some(go_rx),
            slot1_prefill_active: false,
            limits_while_sibling_active: Vec::new(),
            slot0_step: 0,
        };
        let backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 24_576), exec);
        let engine = Arc::new(
            UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824).unwrap(),
        );
        engine
            .preload_model(&ModelLoadSpec {
                model_id: "dflash1k".into(),
                model_path: PathBuf::from("/nonexistent/dflash1k.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 1_036,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::DFlash2,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();

        let e0 = Arc::clone(&engine);
        let t0 = thread::spawn(move || {
            let req = InferRequest {
                request_id: 1,
                role: Role::Think,
                priority: Priority::Interactive,
                model_id: "dflash1k".into(),
                model_path: "/nonexistent/dflash1k.gguf".into(),
                messages: vec![ChatMessage {
                    role: "user".into(),
                    content: "one two three four".into(),
                }],
                max_answer_tokens: 4,
                thinking_mode: ThinkingMode::ModelDefault,
                flags: InferFlags(InferFlags::STREAM_THINKING | InferFlags::ENABLE_SPECULATIVE),
                ..Default::default()
            };
            let mut answer = String::new();
            e0.submit(req, &mut |ev| {
                if ev.kind == InferEventKind::AnswerDelta {
                    answer.push_str(&ev.text);
                }
            })
            .unwrap();
            assert_eq!(answer, "ok");
        });

        opened_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("slot 0 entered step 1");

        let e1 = Arc::clone(&engine);
        let t1 = thread::spawn(move || {
            let req = InferRequest {
                request_id: 2,
                role: Role::Think,
                priority: Priority::Processing,
                model_id: "dflash1k".into(),
                model_path: "/nonexistent/dflash1k.gguf".into(),
                prompt: "SIBLING1024".into(),
                max_answer_tokens: 2,
                thinking_mode: ThinkingMode::HardOff,
                ..Default::default()
            };
            let mut done = false;
            e1.submit(req, &mut |ev| {
                if ev.kind == InferEventKind::Done {
                    done = true;
                }
            })
            .unwrap();
            assert!(done);
        });

        thread::sleep(Duration::from_millis(30));
        let _ = go_tx.send(());
        t0.join().unwrap();
        t1.join().unwrap();

        engine.with_backend_ref(|b| {
            let limits = &b.executor().limits_while_sibling_active;
            assert!(
                !limits.is_empty(),
                "expected DFlash proposal while sibling prefill was active"
            );
            assert!(
                limits.iter().all(|&lim| lim <= 2),
                "DFlash proposal limits {limits:?} exceeded sibling-bounded effective_ctx cap (<= 2)"
            );
        });
    }

    #[test]
    fn cpu_only_residency_estimate_uses_full_ple_and_split_gguf_total() {
        use std::fs::OpenOptions;

        use lokalbot_infer_core::ModelLoadSpec;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{KvQuant, Role, SpecMode};

        use crate::engine::estimate_main_model_bytes;

        const MIB: u64 = 1_048_576;
        const GIB: u64 = 1_073_741_824;

        let dir = tempfile::tempdir().unwrap();
        let shard1 = dir.path().join("inkling-00001-of-00002.gguf");
        let shard2 = dir.path().join("inkling-00002-of-00002.gguf");
        OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&shard1)
            .unwrap()
            .set_len(110 * MIB)
            .unwrap();
        OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&shard2)
            .unwrap()
            .set_len(120 * MIB)
            .unwrap();

        let qwen_cpu_moe = ModelLoadSpec {
            model_id: "qwen4-35b-a3b".into(),
            model_path: shard1.clone(),
            projector_path: None,
            draft_model_path: None,
            role: Role::Think,
            context_tokens: 32_768,
            kv_quant: KvQuant::Q8_0,
            spec_mode: SpecMode::NgramMod,
            cpu_moe: true,
            cpu_only: false,
            moe_cache_bytes: Some(8 * GIB),
        };
        assert_eq!(estimate_main_model_bytes(&qwen_cpu_moe), 4_096 * MIB);

        let qwen_cpu_only = ModelLoadSpec {
            cpu_only: true,
            moe_cache_bytes: None,
            ..qwen_cpu_moe
        };
        assert_eq!(estimate_main_model_bytes(&qwen_cpu_only), 18 * GIB);

        let inkling_cpu_moe = ModelLoadSpec {
            model_id: "inkling-2-mini".into(),
            model_path: shard1.clone(),
            projector_path: None,
            draft_model_path: None,
            role: Role::Think,
            context_tokens: 32_768,
            kv_quant: KvQuant::Q8_0,
            spec_mode: SpecMode::Disabled,
            cpu_moe: true,
            cpu_only: false,
            moe_cache_bytes: Some(2 * GIB),
        };
        assert_eq!(estimate_main_model_bytes(&inkling_cpu_moe), 3_584 * MIB);

        let inkling_cpu_only = ModelLoadSpec {
            cpu_only: true,
            moe_cache_bytes: None,
            ..inkling_cpu_moe
        };
        assert_eq!(estimate_main_model_bytes(&inkling_cpu_only), 230 * MIB);

        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4 Ultra", 96_000),
            InMemoryGgmlExecutor::default(),
        );
        let engine = UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 96 * GIB).unwrap();
        engine.preload_model(&qwen_cpu_only).unwrap();
        engine.preload_model(&inkling_cpu_only).unwrap();
        let snap = engine.residency();
        let qwen_res = snap
            .residents
            .iter()
            .find(|r| r.id == "qwen4-35b-a3b")
            .unwrap();
        let inkling_res = snap
            .residents
            .iter()
            .find(|r| r.id == "inkling-2-mini")
            .unwrap();
        assert_eq!(qwen_res.base_bytes, 18 * GIB);
        assert_eq!(inkling_res.base_bytes, 230 * MIB);
    }

    #[test]
    fn pinned_snapshot_respects_anchor_byte_budget_and_evicts_cleanly() {
        use lokalbot_infer_core::{
            DecodeSlotStep, MediaEmbeddings, MediaInput, MemoryBudget, ModelHandle, ModelLoadSpec,
            SlotId, TokenBitmaskRef, VerifyOutcome,
        };
        use lokalbot_infer_ggml::GgmlExecutor;
        use lokalbot_infer_ipc::IpcHandler as _;
        use lokalbot_infer_proto::{
            ChatMessage, InferEventKind, InferRequest, KvQuant, Priority, Role, SpecMode,
            ThinkingMode,
        };

        struct SizedSnapshotExecutor {
            inner: InMemoryGgmlExecutor,
            state_size: usize,
            save_calls: usize,
            restore_calls: usize,
        }

        impl GgmlExecutor for SizedSnapshotExecutor {
            fn open_model(
                &mut self,
                handle: ModelHandle,
                spec: &ModelLoadSpec,
                budget: &MemoryBudget,
            ) -> Result<()> {
                self.inner.open_model(handle, spec, budget)
            }
            fn close_model(&mut self, handle: ModelHandle) -> Result<()> {
                self.inner.close_model(handle)
            }
            fn tokenize(
                &mut self,
                _handle: ModelHandle,
                text: &str,
                _add_special: bool,
                _parse_special: bool,
            ) -> Result<Vec<i32>> {
                Ok(text
                    .split_whitespace()
                    .map(|w| match w {
                        "alpha" => 10,
                        "delta" => 40,
                        "explicit" => 60,
                        _ => 50,
                    })
                    .collect())
            }
            fn token_to_piece(
                &mut self,
                handle: ModelHandle,
                token: i32,
                special: bool,
            ) -> Result<String> {
                self.inner.token_to_piece(handle, token, special)
            }
            fn is_eog(&self, handle: ModelHandle, token: i32) -> bool {
                self.inner.is_eog(handle, token)
            }
            fn apply_chat_template(
                &self,
                handle: ModelHandle,
                messages: &[ChatMessage],
                add_generation_prompt: bool,
            ) -> Result<String> {
                self.inner
                    .apply_chat_template(handle, messages, add_generation_prompt)
            }
            fn vocab_pieces(&mut self, handle: ModelHandle) -> Result<Arc<Vec<String>>> {
                self.inner.vocab_pieces(handle)
            }
            fn clear_slot_kv(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                from_pos: u32,
            ) -> Result<()> {
                self.inner.clear_slot_kv(handle, slot, from_pos)
            }
            fn set_abort_flag(
                &mut self,
                handle: ModelHandle,
                flag: Option<Arc<AtomicBool>>,
            ) -> Result<()> {
                self.inner.set_abort_flag(handle, flag)
            }
            fn evaluate_prefill_chunk(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                chunk: &[i32],
                pos_start: u32,
                request_last_logits: bool,
            ) -> Result<()> {
                self.inner.evaluate_prefill_chunk(
                    handle,
                    slot,
                    chunk,
                    pos_start,
                    request_last_logits,
                )
            }
            fn step_decode(
                &mut self,
                handle: ModelHandle,
                step: &DecodeSlotStep,
                grammar_mask: Option<&TokenBitmaskRef>,
            ) -> Result<VerifyOutcome> {
                self.inner.step_decode(handle, step, grammar_mask)
            }
            fn save_slot_state(&mut self, _handle: ModelHandle, _slot: SlotId) -> Result<Vec<u8>> {
                self.save_calls += 1;
                Ok(vec![9u8; self.state_size])
            }
            fn restore_slot_state(
                &mut self,
                handle: ModelHandle,
                slot: SlotId,
                state: &[u8],
            ) -> Result<()> {
                self.restore_calls += 1;
                self.inner.restore_slot_state(handle, slot, state)
            }
            fn compute_embeddings(
                &mut self,
                handle: ModelHandle,
                inputs: &[&[i32]],
            ) -> Result<Vec<Vec<f32>>> {
                self.inner.compute_embeddings(handle, inputs)
            }
            fn encode_media(
                &mut self,
                handle: ModelHandle,
                media: &MediaInput,
                scratch_budget: u64,
            ) -> Result<MediaEmbeddings> {
                self.inner.encode_media(handle, media, scratch_budget)
            }
        }

        const MIB: usize = 1_048_576;
        let pinned_prompt = "alpha ".repeat(2_100);
        let bg_huge = "delta ".repeat(2_500);

        let oversized_exec = SizedSnapshotExecutor {
            inner: InMemoryGgmlExecutor::default(),
            state_size: 70 * MIB,
            save_calls: 0,
            restore_calls: 0,
        };
        let oversized_backend =
            GgmlBackend::new(HardwareProfile::metal("Apple M4", 512), oversized_exec);
        let oversized_engine = UnifiedEngine::new(
            oversized_backend,
            MemoryPlatform::MacOsUnified,
            512 * (MIB as u64),
        )
        .unwrap();
        oversized_engine
            .preload_model(&ModelLoadSpec {
                model_id: "pin-budget".into(),
                model_path: PathBuf::from("/nonexistent/pin-budget.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 4_096,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();

        let submit_cached = |engine: &UnifiedEngine<GgmlBackend<SizedSnapshotExecutor>>,
                             req: InferRequest|
         -> u32 {
            let mut cached = 0;
            engine
                .submit(req, &mut |ev| {
                    if ev.kind == InferEventKind::Done {
                        cached = ev.stats.cached_tokens;
                    }
                })
                .unwrap();
            cached
        };

        assert_eq!(
            submit_cached(
                &oversized_engine,
                InferRequest {
                    request_id: 1,
                    role: Role::Think,
                    priority: Priority::Interactive,
                    model_id: "pin-budget".into(),
                    model_path: "/nonexistent/pin-budget.gguf".into(),
                    conversation_id: Some("chat-pinned".into()),
                    prompt: pinned_prompt.clone(),
                    max_answer_tokens: 2,
                    thinking_mode: ThinkingMode::HardOff,
                    ..Default::default()
                },
            ),
            0
        );
        assert_eq!(
            submit_cached(
                &oversized_engine,
                InferRequest {
                    request_id: 2,
                    role: Role::Think,
                    priority: Priority::Processing,
                    model_id: "pin-budget".into(),
                    model_path: "/nonexistent/pin-budget.gguf".into(),
                    prompt: bg_huge.clone(),
                    max_answer_tokens: 2,
                    thinking_mode: ThinkingMode::HardOff,
                    ..Default::default()
                },
            ),
            0
        );
        oversized_engine.with_backend_ref(|b| {
            assert_eq!(b.executor().save_calls, 1);
            assert_eq!(b.anchor_count(), 0);
            assert_eq!(b.anchor_bytes(), 0);
        });
        assert_eq!(
            submit_cached(
                &oversized_engine,
                InferRequest {
                    request_id: 3,
                    role: Role::Think,
                    priority: Priority::Interactive,
                    model_id: "pin-budget".into(),
                    model_path: "/nonexistent/pin-budget.gguf".into(),
                    conversation_id: Some("chat-pinned".into()),
                    prompt: format!("{pinned_prompt} followup"),
                    max_answer_tokens: 2,
                    thinking_mode: ThinkingMode::HardOff,
                    ..Default::default()
                },
            ),
            0
        );
        oversized_engine.with_backend_ref(|b| {
            assert_eq!(b.executor().restore_calls, 0);
        });

        let lru_exec = SizedSnapshotExecutor {
            inner: InMemoryGgmlExecutor::default(),
            state_size: 40 * MIB,
            save_calls: 0,
            restore_calls: 0,
        };
        let lru_backend = GgmlBackend::new(HardwareProfile::metal("Apple M4", 512), lru_exec);
        let lru_engine = UnifiedEngine::new(
            lru_backend,
            MemoryPlatform::MacOsUnified,
            512 * (MIB as u64),
        )
        .unwrap();
        lru_engine
            .preload_model(&ModelLoadSpec {
                model_id: "pin-lru".into(),
                model_path: PathBuf::from("/nonexistent/pin-lru.gguf"),
                projector_path: None,
                draft_model_path: None,
                role: Role::Think,
                context_tokens: 4_096,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: false,
                moe_cache_bytes: None,
            })
            .unwrap();

        assert_eq!(
            submit_cached(
                &lru_engine,
                InferRequest {
                    request_id: 10,
                    role: Role::Think,
                    priority: Priority::Interactive,
                    model_id: "pin-lru".into(),
                    model_path: "/nonexistent/pin-lru.gguf".into(),
                    conversation_id: Some("chat-pinned".into()),
                    prompt: pinned_prompt.clone(),
                    max_answer_tokens: 2,
                    thinking_mode: ThinkingMode::HardOff,
                    ..Default::default()
                },
            ),
            0
        );
        assert_eq!(
            submit_cached(
                &lru_engine,
                InferRequest {
                    request_id: 11,
                    role: Role::Think,
                    priority: Priority::Processing,
                    model_id: "pin-lru".into(),
                    model_path: "/nonexistent/pin-lru.gguf".into(),
                    prompt: bg_huge,
                    max_answer_tokens: 2,
                    thinking_mode: ThinkingMode::HardOff,
                    ..Default::default()
                },
            ),
            0
        );
        lru_engine.with_backend_ref(|b| {
            assert_eq!(b.anchor_count(), 1);
            assert_eq!(b.anchor_bytes(), 40 * MIB);
        });

        assert_eq!(
            submit_cached(
                &lru_engine,
                InferRequest {
                    request_id: 12,
                    role: Role::Think,
                    priority: Priority::Processing,
                    model_id: "pin-lru".into(),
                    model_path: "/nonexistent/pin-lru.gguf".into(),
                    prompt: "explicit ".repeat(16),
                    shared_prefix_key: Some("explicit-40m".into()),
                    shared_prefix_bytes: 32,
                    max_answer_tokens: 2,
                    thinking_mode: ThinkingMode::HardOff,
                    ..Default::default()
                },
            ),
            0
        );
        lru_engine.with_backend_ref(|b| {
            assert_eq!(b.anchor_count(), 1);
            assert_eq!(b.anchor_bytes(), 40 * MIB);
        });

        assert_eq!(
            submit_cached(
                &lru_engine,
                InferRequest {
                    request_id: 13,
                    role: Role::Think,
                    priority: Priority::Interactive,
                    model_id: "pin-lru".into(),
                    model_path: "/nonexistent/pin-lru.gguf".into(),
                    conversation_id: Some("chat-pinned".into()),
                    prompt: format!("{pinned_prompt} followup"),
                    max_answer_tokens: 2,
                    thinking_mode: ThinkingMode::HardOff,
                    ..Default::default()
                },
            ),
            0
        );
        lru_engine.with_backend_ref(|b| {
            assert_eq!(b.executor().restore_calls, 0);
        });
    }
}
