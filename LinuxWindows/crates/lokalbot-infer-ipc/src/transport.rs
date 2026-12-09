use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;

use anyhow::{Result, anyhow};
use lokalbot_infer_proto::{
    ABI_VERSION, ClientFrame, InferEvent, InferEventKind, InferRequest, ResidencySnapshot,
    ServerFrame, decode_frame, encode_frame,
};

pub trait IpcHandler: Send + Sync + 'static {
    fn backend_id(&self) -> String;
    fn loaded_models(&self) -> Vec<String>;
    fn context_tokens(&self, _model: Option<&str>) -> Option<u32> {
        None
    }
    fn tokenize(
        &self,
        _model: Option<&str>,
        _content: &str,
        _add_special: bool,
    ) -> Result<Vec<i32>> {
        Err(anyhow!("tokenization is not supported by this backend"))
    }
    fn submit(&self, request: InferRequest, emit: &mut dyn FnMut(InferEvent)) -> Result<()>;
    fn embed(&self, model: &str, inputs: &[String]) -> Result<Vec<Vec<f32>>>;
    fn abort(&self, request_id: u64) -> bool;
    fn residency(&self) -> ResidencySnapshot;
    fn request_shutdown(&self);
}

pub struct IpcServerHandle {
    socket_path: PathBuf,
    shutdown: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl IpcServerHandle {
    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        #[cfg(unix)]
        {
            let _ = std::os::unix::net::UnixStream::connect(&self.socket_path);
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

impl Drop for IpcServerHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct UnixIpcServer;

impl UnixIpcServer {
    #[cfg(unix)]
    pub fn bind<H: IpcHandler>(
        socket_path: PathBuf,
        bearer_token: String,
        shutdown: Arc<AtomicBool>,
        handler: Arc<H>,
    ) -> Result<IpcServerHandle> {
        use std::os::unix::fs::PermissionsExt as _;
        use std::os::unix::net::UnixListener;

        if let Some(parent) = socket_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if socket_path.exists() {
            let _ = std::fs::remove_file(&socket_path);
        }
        let listener = UnixListener::bind(&socket_path)?;
        std::fs::set_permissions(&socket_path, std::fs::Permissions::from_mode(0o600))?;

        let path_for_handle = socket_path.clone();
        let stop_flag = Arc::clone(&shutdown);
        let join = std::thread::Builder::new()
            .name("lokalbot-inferd-ipc".into())
            .spawn(move || {
                while !stop_flag.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if stop_flag.load(Ordering::Acquire) {
                                break;
                            }
                            let token = bearer_token.clone();
                            let h = Arc::clone(&handler);
                            let stop = Arc::clone(&stop_flag);
                            let _ = std::thread::Builder::new()
                                .name("lokalbot-inferd-conn".into())
                                .spawn(move || serve_connection(stream, &token, h, stop));
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            })?;

        Ok(IpcServerHandle {
            socket_path: path_for_handle,
            shutdown,
            join: Some(join),
        })
    }

    #[cfg(not(unix))]
    pub fn bind<H: IpcHandler>(
        _socket_path: PathBuf,
        _bearer_token: String,
        _shutdown: Arc<AtomicBool>,
        _handler: Arc<H>,
    ) -> Result<IpcServerHandle> {
        Err(anyhow!(
            "Unix domain sockets are unavailable on this platform"
        ))
    }
}

#[cfg(unix)]
fn serve_connection<S: Read + Write, H: IpcHandler>(
    mut stream: S,
    expected_token: &str,
    handler: Arc<H>,
    shutdown: Arc<AtomicBool>,
) {
    use crate::auth::constant_time_eq;
    let Ok(ClientFrame::Hello {
        abi_version,
        bearer_token,
    }) = decode_frame::<ClientFrame, _>(&mut stream)
    else {
        let _ = encode_frame(
            &ServerFrame::Error {
                code: 400,
                message: "expected hello handshake".into(),
            },
            &mut stream,
        );
        return;
    };
    if abi_version != ABI_VERSION {
        let _ = encode_frame(
            &ServerFrame::Error {
                code: 426,
                message: format!("unsupported ABI version {abi_version}, expected {ABI_VERSION}"),
            },
            &mut stream,
        );
        return;
    }
    if !constant_time_eq(bearer_token.as_bytes(), expected_token.as_bytes()) {
        let _ = encode_frame(
            &ServerFrame::Error {
                code: 401,
                message: "unauthorized".into(),
            },
            &mut stream,
        );
        return;
    }
    if encode_frame(
        &ServerFrame::Ready {
            abi_version: ABI_VERSION,
            daemon_pid: std::process::id(),
            backend_id: handler.backend_id(),
        },
        &mut stream,
    )
    .is_err()
    {
        return;
    }

    while !shutdown.load(Ordering::Acquire) {
        let frame = match decode_frame::<ClientFrame, _>(&mut stream) {
            Ok(frame) => frame,
            Err(_) => break,
        };
        match frame {
            ClientFrame::Hello { .. } => {
                let _ = encode_frame(
                    &ServerFrame::Error {
                        code: 400,
                        message: "already authenticated".into(),
                    },
                    &mut stream,
                );
            }
            ClientFrame::Submit(request) => {
                let req_id = request.request_id;
                let mut write_failed = false;
                let result = handler.submit(*request, &mut |event| {
                    if !write_failed
                        && encode_frame(&ServerFrame::Event(event), &mut stream).is_err()
                    {
                        write_failed = true;
                    }
                });
                if let Err(err) = result {
                    let _ = encode_frame(
                        &ServerFrame::Event(InferEvent {
                            request_id: req_id,
                            kind: InferEventKind::Error,
                            text: String::new(),
                            stats: Default::default(),
                            error: Some(err.to_string()),
                            token_prob: None,
                        }),
                        &mut stream,
                    );
                }
                if write_failed {
                    break;
                }
            }
            ClientFrame::Abort { request_id } => {
                handler.abort(request_id);
                if encode_frame(&ServerFrame::Ack { request_id }, &mut stream).is_err() {
                    break;
                }
            }
            ClientFrame::ResidencyQuery => {
                let snapshot = handler.residency();
                if encode_frame(&ServerFrame::Residency(snapshot), &mut stream).is_err() {
                    break;
                }
            }
            ClientFrame::Shutdown => {
                handler.request_shutdown();
                shutdown.store(true, Ordering::Release);
                let _ = encode_frame(&ServerFrame::Ack { request_id: 0 }, &mut stream);
                break;
            }
        }
    }
}

pub struct IpcClient<S: Read + Write> {
    stream: S,
    daemon_pid: u32,
    backend_id: String,
}

#[cfg(unix)]
impl IpcClient<std::os::unix::net::UnixStream> {
    pub fn connect_unix(socket_path: &Path, bearer_token: &str) -> Result<Self> {
        let stream = std::os::unix::net::UnixStream::connect(socket_path)?;
        Self::handshake(stream, bearer_token)
    }
}

impl<S: Read + Write> IpcClient<S> {
    pub fn handshake(mut stream: S, bearer_token: &str) -> Result<Self> {
        encode_frame(
            &ClientFrame::Hello {
                abi_version: ABI_VERSION,
                bearer_token: bearer_token.to_string(),
            },
            &mut stream,
        )?;
        match decode_frame::<ServerFrame, _>(&mut stream)? {
            ServerFrame::Ready {
                abi_version,
                daemon_pid,
                backend_id,
            } if abi_version == ABI_VERSION => Ok(Self {
                stream,
                daemon_pid,
                backend_id,
            }),
            ServerFrame::Error { code, message } => Err(anyhow!("IPC error {code}: {message}")),
            other => Err(anyhow!("unexpected handshake response: {other:?}")),
        }
    }

    pub fn daemon_pid(&self) -> u32 {
        self.daemon_pid
    }

    pub fn backend_id(&self) -> &str {
        &self.backend_id
    }

    pub fn submit_collect(&mut self, request: InferRequest) -> Result<Vec<InferEvent>> {
        encode_frame(&ClientFrame::Submit(Box::new(request)), &mut self.stream)?;
        let mut events = Vec::new();
        loop {
            match decode_frame::<ServerFrame, _>(&mut self.stream)? {
                ServerFrame::Event(event) => {
                    let terminal =
                        matches!(event.kind, InferEventKind::Done | InferEventKind::Error);
                    events.push(event);
                    if terminal {
                        break;
                    }
                }
                ServerFrame::Error { code, message } => {
                    return Err(anyhow!("IPC error {code}: {message}"));
                }
                other => return Err(anyhow!("unexpected stream frame: {other:?}")),
            }
        }
        Ok(events)
    }

    pub fn abort(&mut self, request_id: u64) -> Result<()> {
        encode_frame(&ClientFrame::Abort { request_id }, &mut self.stream)?;
        match decode_frame::<ServerFrame, _>(&mut self.stream)? {
            ServerFrame::Ack { .. } => Ok(()),
            ServerFrame::Error { code, message } => Err(anyhow!("IPC error {code}: {message}")),
            other => Err(anyhow!("unexpected abort ack: {other:?}")),
        }
    }

    pub fn residency(&mut self) -> Result<ResidencySnapshot> {
        encode_frame(&ClientFrame::ResidencyQuery, &mut self.stream)?;
        match decode_frame::<ServerFrame, _>(&mut self.stream)? {
            ServerFrame::Residency(snapshot) => Ok(snapshot),
            ServerFrame::Error { code, message } => Err(anyhow!("IPC error {code}: {message}")),
            other => Err(anyhow!("unexpected residency frame: {other:?}")),
        }
    }

    pub fn shutdown(&mut self) -> Result<()> {
        encode_frame(&ClientFrame::Shutdown, &mut self.stream)?;
        let _ = decode_frame::<ServerFrame, _>(&mut self.stream);
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;
    use lokalbot_infer_proto::{
        GrammarSpec, InferFlags, InferStats, Priority, Role, SamplingParams, ThinkingMode,
    };

    struct EchoHandler {
        aborted: parking_lot::Mutex<Vec<u64>>,
    }

    impl IpcHandler for EchoHandler {
        fn backend_id(&self) -> String {
            "test-ggml".into()
        }

        fn loaded_models(&self) -> Vec<String> {
            vec!["qwen3.5-4b-lokalbot-v4".into()]
        }

        fn submit(&self, request: InferRequest, emit: &mut dyn FnMut(InferEvent)) -> Result<()> {
            emit(InferEvent {
                request_id: request.request_id,
                kind: InferEventKind::AnswerDelta,
                text: request.prompt,
                stats: InferStats::default(),
                error: None,
                token_prob: None,
            });
            emit(InferEvent {
                request_id: request.request_id,
                kind: InferEventKind::Done,
                text: String::new(),
                stats: InferStats {
                    prompt_tokens: 8,
                    generated_tokens: 2,
                    answer_tokens: 2,
                    ..Default::default()
                },
                error: None,
                token_prob: None,
            });
            Ok(())
        }

        fn embed(&self, _model: &str, inputs: &[String]) -> Result<Vec<Vec<f32>>> {
            Ok(inputs.iter().map(|_| vec![1.0]).collect())
        }

        fn abort(&self, request_id: u64) -> bool {
            self.aborted.lock().push(request_id);
            true
        }

        fn residency(&self) -> ResidencySnapshot {
            ResidencySnapshot {
                total_budget_bytes: 2048,
                used_bytes: 512,
                borrowed_media_bytes: 0,
                active_slots: 1,
                residents: Vec::new(),
            }
        }

        fn request_shutdown(&self) {}
    }

    #[test]
    fn unix_ipc_enforces_0600_socket_auth_streaming_and_shutdown() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("inferd.sock");
        let token = crate::auth::generate_bearer_token();
        let shutdown = Arc::new(AtomicBool::new(false));
        let handler = Arc::new(EchoHandler {
            aborted: parking_lot::Mutex::new(Vec::new()),
        });
        let mut server = UnixIpcServer::bind(
            sock.clone(),
            token.clone(),
            Arc::clone(&shutdown),
            Arc::clone(&handler),
        )
        .unwrap();

        let mode = std::fs::metadata(&sock).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        assert!(IpcClient::connect_unix(&sock, "wrong-token").is_err());

        let mut client = IpcClient::connect_unix(&sock, &token).unwrap();
        assert_eq!(client.backend_id(), "test-ggml");

        let events = client
            .submit_collect(InferRequest {
                request_id: 7,
                role: Role::Think,
                priority: Priority::Interactive,
                model_id: "qwen3.5-4b-lokalbot-v4".into(),
                model_path: "/m.gguf".into(),
                projector_path: None,
                prompt: "hello lokalbot".into(),
                messages: Vec::new(),
                conversation_id: None,
                shared_prefix_key: None,
                shared_prefix_bytes: 0,
                grammar: GrammarSpec::default(),
                max_answer_tokens: 64,
                thinking_mode: ThinkingMode::HardOff,
                sampling: SamplingParams::default(),
                flags: InferFlags::default(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].text, "hello lokalbot");
        assert_eq!(events[1].kind, InferEventKind::Done);

        client.abort(99).unwrap();
        assert_eq!(*handler.aborted.lock(), vec![99]);
        assert_eq!(client.residency().unwrap().total_budget_bytes, 2048);

        client.shutdown().unwrap();
        server.stop();
        assert!(!sock.exists());
    }
}
