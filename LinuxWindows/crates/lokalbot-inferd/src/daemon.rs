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
}
