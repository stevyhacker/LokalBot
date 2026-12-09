use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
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
        let token = config
            .authentication_token
            .unwrap_or_else(generate_bearer_token);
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
            socket_path: config.socket_path,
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

    #[test]
    fn daemon_serves_unix_ipc_prefix_anchors_and_loopback_http_together() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("lokalbot-inferd.sock");
        let marker = dir.path().join("lokalbot-inferd.pid.json");

        let backend = GgmlBackend::new(
            HardwareProfile::metal("Apple M4 Pro", 24_576),
            InMemoryGgmlExecutor::default(),
        );
        let engine = Arc::new(UnifiedEngine::new(
            backend,
            MemoryPlatform::MacOsUnified,
            24 * 1_073_741_824,
        ));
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
        let engine = UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 2 * 1_073_741_824);
        let _ = engine
            .preload_model(&ModelLoadSpec {
                model_id: "moe-a".into(),
                model_path: PathBuf::from("/nonexistent/moe-a.gguf"),
                projector_path: None,
                role: Role::Think,
                context_tokens: 4_096,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::NgramMod,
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
                role: Role::Embedder,
                context_tokens: 2_048,
                kv_quant: KvQuant::Fp16,
                spec_mode: SpecMode::Disabled,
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
                role: Role::Think,
                context_tokens: 4_096,
                kv_quant: KvQuant::Q8_0,
                spec_mode: SpecMode::Disabled,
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
        let engine = Arc::new(UnifiedEngine::new(
            backend,
            MemoryPlatform::MacOsUnified,
            24 * 1_073_741_824,
        ));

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
                UnifiedEngine::new(backend, MemoryPlatform::MacOsUnified, 24 * 1_073_741_824);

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
        }
    }
}
