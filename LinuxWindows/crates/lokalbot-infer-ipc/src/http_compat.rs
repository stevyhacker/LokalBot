use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Result, anyhow};
use lokalbot_infer_proto::{
    ChatMessage, GrammarKind, GrammarSpec, InferEventKind, InferFlags, InferRequest, InferStats,
    Priority, Role, SamplingParams, ThinkingMode,
};
use serde_json::{Value, json};

use crate::auth::constant_time_eq;
use crate::transport::IpcHandler;

const MAX_HTTP_BODY_BYTES: usize = 8 * 1024 * 1024;

pub struct LoopbackHttpHandle {
    addr: SocketAddr,
    shutdown: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl LoopbackHttpHandle {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn stop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.addr);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for LoopbackHttpHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

pub struct LoopbackHttpServer;

impl LoopbackHttpServer {
    pub fn bind<H: IpcHandler>(
        ip: IpAddr,
        port: u16,
        bearer_token: String,
        shutdown: Arc<AtomicBool>,
        handler: Arc<H>,
    ) -> Result<LoopbackHttpHandle> {
        if !ip.is_loopback() {
            return Err(anyhow!(
                "refusing to bind local inference HTTP server on non-loopback address {ip}"
            ));
        }
        let listener = TcpListener::bind(SocketAddr::new(ip, port))?;
        let addr = listener.local_addr()?;
        let next_request_id = Arc::new(AtomicU64::new(10_000));
        let stop_flag = Arc::clone(&shutdown);
        let join = thread::Builder::new()
            .name("lokalbot-inferd-http".into())
            .spawn(move || {
                while !stop_flag.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            if stop_flag.load(Ordering::Acquire) {
                                break;
                            }
                            let _ = stream.set_nodelay(true);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
                            let token = bearer_token.clone();
                            let h = Arc::clone(&handler);
                            let seq = Arc::clone(&next_request_id);
                            let _ = thread::Builder::new()
                                .name("lokalbot-inferd-http-req".into())
                                .spawn(move || handle_http_connection(stream, &token, h, seq));
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            })?;
        Ok(LoopbackHttpHandle {
            addr,
            shutdown,
            join: Some(join),
        })
    }

    pub fn bind_localhost<H: IpcHandler>(
        port: u16,
        bearer_token: String,
        shutdown: Arc<AtomicBool>,
        handler: Arc<H>,
    ) -> Result<LoopbackHttpHandle> {
        Self::bind(
            IpAddr::V4(Ipv4Addr::LOCALHOST),
            port,
            bearer_token,
            shutdown,
            handler,
        )
    }
}

fn handle_http_connection<H: IpcHandler>(
    mut stream: TcpStream,
    expected_token: &str,
    handler: Arc<H>,
    next_request_id: Arc<AtomicU64>,
) {
    let Ok((method, path, auth_header, body)) = read_http_request(&mut stream) else {
        let _ = write_json_response(
            &mut stream,
            400,
            &json!({"error": "malformed HTTP request"}),
        );
        return;
    };
    let supplied = auth_header
        .as_deref()
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    if !constant_time_eq(supplied.as_bytes(), expected_token.as_bytes()) {
        let _ = write_json_response(&mut stream, 401, &json!({"error": "unauthorized"}));
        return;
    }

    match (method.as_str(), path.as_str()) {
        ("GET", "/health") => {
            let _ = write_json_response(
                &mut stream,
                200,
                &json!({"status": "ok", "backend": handler.backend_id()}),
            );
        }
        ("GET", "/v1/models") => {
            let models: Vec<Value> = handler
                .loaded_models()
                .into_iter()
                .map(|id| json!({"id": id, "object": "model"}))
                .collect();
            let _ =
                write_json_response(&mut stream, 200, &json!({"object": "list", "data": models}));
        }
        ("POST", "/v1/chat/completions") => {
            let Ok(payload) = serde_json::from_slice::<Value>(&body) else {
                let _ = write_json_response(&mut stream, 400, &json!({"error": "invalid JSON"}));
                return;
            };
            let request_id = next_request_id.fetch_add(1, Ordering::Relaxed);
            let wants_stream = payload.get("stream").and_then(Value::as_bool) == Some(true);
            let request = chat_payload_to_request(request_id, &payload);
            let model_name = request.model_id.clone();
            let max_answer_tokens = request.max_answer_tokens;

            if wants_stream {
                handle_streaming_chat(
                    &mut stream,
                    handler.as_ref(),
                    request,
                    request_id,
                    &model_name,
                    max_answer_tokens,
                );
                return;
            }

            let mut answer = String::new();
            let mut thinking = String::new();
            let mut final_stats = InferStats::default();
            let mut failure: Option<String> = None;

            let submit_result = handler.submit(request, &mut |event| match event.kind {
                InferEventKind::ThinkingDelta => thinking.push_str(&event.text),
                InferEventKind::AnswerDelta => answer.push_str(&event.text),
                InferEventKind::Stats | InferEventKind::Done => final_stats = event.stats,
                InferEventKind::Error => {
                    failure = event.error.or(Some("inference failed".into()));
                }
            });
            if let Err(err) = submit_result {
                failure = Some(err.to_string());
            }
            if let Some(error) = failure {
                let _ = write_json_response(&mut stream, 500, &json!({"error": error}));
                return;
            }
            let finish_reason =
                if max_answer_tokens > 0 && final_stats.generated_tokens >= max_answer_tokens {
                    "length"
                } else {
                    "stop"
                };
            let mut message = json!({
                "role": "assistant",
                "content": answer,
            });
            if !thinking.is_empty()
                && let Some(obj) = message.as_object_mut()
            {
                obj.insert("reasoning_content".into(), Value::String(thinking));
            }
            let response = json!({
                "id": format!("chatcmpl-{request_id}"),
                "object": "chat.completion",
                "model": model_name,
                "choices": [{
                    "index": 0,
                    "message": message,
                    "finish_reason": finish_reason
                }],
                "usage": {
                    "prompt_tokens": final_stats.prompt_tokens,
                    "completion_tokens": final_stats.generated_tokens,
                    "total_tokens": final_stats.prompt_tokens.saturating_add(final_stats.generated_tokens)
                }
            });
            let _ = write_json_response(&mut stream, 200, &response);
        }
        ("POST", "/v1/completions") => {
            let Ok(payload) = serde_json::from_slice::<Value>(&body) else {
                let _ = write_json_response(&mut stream, 400, &json!({"error": "invalid JSON"}));
                return;
            };
            let request_id = next_request_id.fetch_add(1, Ordering::Relaxed);
            let wants_stream = payload.get("stream").and_then(Value::as_bool) == Some(true);
            let stops = extract_stop_sequences(&payload);
            let request = completion_payload_to_request(request_id, &payload);
            let model_name = request.model_id.clone();
            let max_answer_tokens = request.max_answer_tokens;

            if wants_stream {
                handle_streaming_completion(
                    &mut stream,
                    handler.as_ref(),
                    request,
                    request_id,
                    &model_name,
                    max_answer_tokens,
                    &stops,
                );
                return;
            }

            let mut text = String::new();
            let mut final_stats = InferStats::default();
            let mut failure: Option<String> = None;
            let mut hit_stop = false;

            let submit_result = handler.submit(request, &mut |event| match event.kind {
                InferEventKind::AnswerDelta => {
                    if hit_stop {
                        return;
                    }
                    text.push_str(&event.text);
                    if let Some(cut) = find_stop_index(&text, &stops) {
                        text.truncate(cut);
                        hit_stop = true;
                        let _ = handler.abort(request_id);
                    }
                }
                InferEventKind::Stats | InferEventKind::Done => final_stats = event.stats,
                InferEventKind::Error => {
                    if !hit_stop {
                        failure = event.error.or(Some("inference failed".into()));
                    }
                }
                InferEventKind::ThinkingDelta => {}
            });
            if !hit_stop && let Err(err) = submit_result {
                failure = Some(err.to_string());
            }
            if let Some(error) = failure {
                let _ = write_json_response(&mut stream, 500, &json!({"error": error}));
                return;
            }
            let finish_reason = if hit_stop {
                "stop"
            } else if max_answer_tokens > 0 && final_stats.generated_tokens >= max_answer_tokens {
                "length"
            } else {
                "stop"
            };
            let response = json!({
                "id": format!("cmpl-{request_id}"),
                "object": "text_completion",
                "model": model_name,
                "choices": [{
                    "index": 0,
                    "text": text,
                    "finish_reason": finish_reason
                }],
                "usage": {
                    "prompt_tokens": final_stats.prompt_tokens,
                    "completion_tokens": final_stats.generated_tokens,
                    "total_tokens": final_stats.prompt_tokens.saturating_add(final_stats.generated_tokens)
                }
            });
            let _ = write_json_response(&mut stream, 200, &response);
        }
        ("POST", "/v1/embeddings") => {
            let Ok(payload) = serde_json::from_slice::<Value>(&body) else {
                let _ = write_json_response(&mut stream, 400, &json!({"error": "invalid JSON"}));
                return;
            };
            let model = payload
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or("embeddinggemma-2-q8");
            let inputs: Vec<String> = match payload.get("input") {
                Some(Value::String(text)) => vec![text.clone()],
                Some(Value::Array(items)) => items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect(),
                _ => Vec::new(),
            };
            match handler.embed(model, &inputs) {
                Ok(vectors) => {
                    let data: Vec<Value> = vectors
                        .into_iter()
                        .enumerate()
                        .map(|(index, embedding)| {
                            json!({
                                "object": "embedding",
                                "index": index,
                                "embedding": embedding
                            })
                        })
                        .collect();
                    let _ = write_json_response(
                        &mut stream,
                        200,
                        &json!({"object": "list", "model": model, "data": data}),
                    );
                }
                Err(err) => {
                    let _ =
                        write_json_response(&mut stream, 500, &json!({"error": err.to_string()}));
                }
            }
        }
        _ => {
            let _ = write_json_response(&mut stream, 404, &json!({"error": "not found"}));
        }
    }
}

fn chat_payload_to_request(request_id: u64, payload: &Value) -> InferRequest {
    let model_id = payload
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_string();
    let messages: Vec<ChatMessage> = payload
        .get("messages")
        .and_then(Value::as_array)
        .map(|msgs| {
            msgs.iter()
                .filter_map(|m| {
                    let role = m.get("role").and_then(Value::as_str).unwrap_or("user");
                    let content = m.get("content").and_then(Value::as_str)?;
                    Some(ChatMessage {
                        role: role.to_string(),
                        content: content.to_string(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let prompt = messages
        .iter()
        .map(|m| format!("{}: {}", m.role, m.content))
        .collect::<Vec<_>>()
        .join("\n");
    let grammar = payload
        .get("response_format")
        .and_then(|rf| {
            if rf.get("type").and_then(Value::as_str) == Some("json_schema") {
                let schema = rf.get("json_schema")?.get("schema")?;
                Some(GrammarSpec {
                    kind: GrammarKind::JsonSchema,
                    payload: Some(schema.to_string()),
                })
            } else if rf.get("type").and_then(Value::as_str) == Some("json_object") {
                Some(GrammarSpec {
                    kind: GrammarKind::JsonSchema,
                    payload: Some(r#"{"type":"object"}"#.to_string()),
                })
            } else {
                None
            }
        })
        .unwrap_or_default();
    let disable_thinking = payload
        .get("chat_template_kwargs")
        .and_then(|k| k.get("enable_thinking"))
        .and_then(Value::as_bool)
        == Some(false)
        || matches!(
            payload
                .get("chat_template_kwargs")
                .and_then(|k| k.get("reasoning_effort"))
                .or_else(|| payload.get("reasoning_effort"))
                .and_then(Value::as_str),
            Some("none" | "off")
        );
    let thinking_mode = if disable_thinking {
        ThinkingMode::HardOff
    } else if let Some(budget) = payload
        .get("thinking_budget_tokens")
        .and_then(Value::as_i64)
    {
        ThinkingMode::from_c_budget(budget.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
    } else {
        ThinkingMode::ModelDefault
    };
    let max_answer_tokens = payload
        .get("max_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(1024)
        .min(u64::from(u32::MAX)) as u32;
    let defaults = SamplingParams::default();
    let sampling = SamplingParams {
        temperature: payload
            .get("temperature")
            .and_then(Value::as_f64)
            .map_or(defaults.temperature, |v| v as f32),
        top_p: payload
            .get("top_p")
            .and_then(Value::as_f64)
            .map_or(defaults.top_p, |v| v as f32),
        top_k: payload
            .get("top_k")
            .and_then(Value::as_i64)
            .map_or(defaults.top_k, |v| v as i32),
        min_p: payload
            .get("min_p")
            .and_then(Value::as_f64)
            .map_or(defaults.min_p, |v| v as f32),
        repeat_penalty: payload
            .get("repeat_penalty")
            .and_then(Value::as_f64)
            .map_or(defaults.repeat_penalty, |v| v as f32),
    };
    let priority = parse_priority(payload);
    let shared_prefix_key = payload
        .get("x_lokalbot_prefix_key")
        .and_then(Value::as_str)
        .map(String::from);
    let shared_prefix_bytes = payload
        .get("x_lokalbot_prefix_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(u64::from(u32::MAX)) as u32;
    let mut flags = InferFlags::STREAM_THINKING;
    if payload
        .get("x_lokalbot_speculative")
        .and_then(Value::as_bool)
        == Some(true)
    {
        flags |= InferFlags::ENABLE_SPECULATIVE;
    }
    InferRequest {
        request_id,
        role: Role::Think,
        priority,
        model_id: model_id.clone(),
        model_path: model_id,
        projector_path: None,
        prompt,
        messages,
        conversation_id: None,
        shared_prefix_key,
        shared_prefix_bytes,
        grammar,
        max_answer_tokens,
        thinking_mode,
        sampling,
        flags: InferFlags(flags),
    }
}

fn parse_priority(payload: &Value) -> Priority {
    match payload
        .get("x_lokalbot_priority")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("autocomplete") => Priority::Autocomplete,
        Some("processing") => Priority::Processing,
        Some("background") => Priority::Background,
        _ => Priority::Interactive,
    }
}

fn extract_stop_sequences(payload: &Value) -> Vec<String> {
    match payload.get("stop") {
        Some(Value::String(single)) if !single.is_empty() => vec![single.clone()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect(),
        _ => Vec::new(),
    }
}

fn find_stop_index(text: &str, stops: &[String]) -> Option<usize> {
    stops.iter().filter_map(|stop| text.find(stop)).min()
}

fn completion_payload_to_request(request_id: u64, payload: &Value) -> InferRequest {
    let model_id = payload
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_string();
    let prompt = payload
        .get("prompt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let max_answer_tokens = payload
        .get("max_tokens")
        .and_then(Value::as_u64)
        .unwrap_or(128)
        .min(u64::from(u32::MAX)) as u32;
    let defaults = SamplingParams::default();
    let sampling = SamplingParams {
        temperature: payload
            .get("temperature")
            .and_then(Value::as_f64)
            .map_or(defaults.temperature, |v| v as f32),
        top_p: payload
            .get("top_p")
            .and_then(Value::as_f64)
            .map_or(defaults.top_p, |v| v as f32),
        top_k: payload
            .get("top_k")
            .and_then(Value::as_i64)
            .map_or(defaults.top_k, |v| v as i32),
        min_p: payload
            .get("min_p")
            .and_then(Value::as_f64)
            .map_or(defaults.min_p, |v| v as f32),
        repeat_penalty: payload
            .get("repeat_penalty")
            .and_then(Value::as_f64)
            .map_or(defaults.repeat_penalty, |v| v as f32),
    };
    let shared_prefix_key = payload
        .get("x_lokalbot_prefix_key")
        .and_then(Value::as_str)
        .map(String::from);
    let shared_prefix_bytes = payload
        .get("x_lokalbot_prefix_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(u64::from(u32::MAX)) as u32;
    InferRequest {
        request_id,
        role: Role::Autocomplete,
        priority: Priority::Autocomplete,
        model_id: model_id.clone(),
        model_path: model_id,
        projector_path: None,
        prompt,
        messages: Vec::new(),
        conversation_id: None,
        shared_prefix_key,
        shared_prefix_bytes,
        grammar: GrammarSpec::default(),
        max_answer_tokens,
        thinking_mode: ThinkingMode::HardOff,
        sampling,
        flags: InferFlags::default(),
    }
}

fn read_http_request(stream: &mut TcpStream) -> Result<(String, String, Option<String>, Vec<u8>)> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Err(anyhow!("empty request"));
    }
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or_else(|| anyhow!("missing method"))?
        .to_string();
    let raw_path = parts.next().ok_or_else(|| anyhow!("missing path"))?;
    let path = raw_path.split('?').next().unwrap_or(raw_path).to_string();

    let mut content_length: usize = 0;
    let mut auth_header: Option<String> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.trim().parse().unwrap_or(0);
            } else if name.eq_ignore_ascii_case("authorization") {
                auth_header = Some(value.trim().to_string());
            }
        }
    }
    if content_length > MAX_HTTP_BODY_BYTES {
        return Err(anyhow!("body too large"));
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader.read_exact(&mut body)?;
    }
    Ok((method, path, auth_header, body))
}

fn handle_streaming_chat<H: IpcHandler>(
    stream: &mut TcpStream,
    handler: &H,
    request: InferRequest,
    request_id: u64,
    model_name: &str,
    max_answer_tokens: u32,
) {
    let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
    if stream.write_all(header.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }
    let chunk_id = format!("chatcmpl-{request_id}");
    let mut final_stats = InferStats::default();
    let mut saw_error: Option<String> = None;
    let mut write_failed = false;

    let submit_result = handler.submit(request, &mut |event| {
        if write_failed {
            return;
        }
        match event.kind {
            InferEventKind::ThinkingDelta => {
                if !event.text.is_empty() {
                    let payload = json!({
                        "id": chunk_id,
                        "object": "chat.completion.chunk",
                        "model": model_name,
                        "choices": [{
                            "index": 0,
                            "delta": {"reasoning_content": event.text},
                            "finish_reason": Value::Null
                        }]
                    });
                    if write_sse_json(stream, &payload).is_err() {
                        write_failed = true;
                        let _ = handler.abort(request_id);
                    }
                }
            }
            InferEventKind::AnswerDelta => {
                if !event.text.is_empty() {
                    let payload = json!({
                        "id": chunk_id,
                        "object": "chat.completion.chunk",
                        "model": model_name,
                        "choices": [{
                            "index": 0,
                            "delta": {"content": event.text},
                            "finish_reason": Value::Null
                        }]
                    });
                    if write_sse_json(stream, &payload).is_err() {
                        write_failed = true;
                        let _ = handler.abort(request_id);
                    }
                }
            }
            InferEventKind::Stats | InferEventKind::Done => final_stats = event.stats,
            InferEventKind::Error => {
                saw_error = event.error.or(Some("inference failed".into()));
            }
        }
    });

    if write_failed {
        return;
    }
    if let Some(error) = saw_error.or_else(|| submit_result.err().map(|err| err.to_string())) {
        let _ = write_sse_json(stream, &json!({"error": {"message": error}}));
        let _ = stream.write_all(b"data: [DONE]\n\n");
        let _ = stream.flush();
        return;
    }
    let finish_reason =
        if max_answer_tokens > 0 && final_stats.generated_tokens >= max_answer_tokens {
            "length"
        } else {
            "stop"
        };
    let terminal = json!({
        "id": chunk_id,
        "object": "chat.completion.chunk",
        "model": model_name,
        "choices": [{
            "index": 0,
            "delta": {},
            "finish_reason": finish_reason
        }],
        "usage": {
            "prompt_tokens": final_stats.prompt_tokens,
            "completion_tokens": final_stats.generated_tokens,
            "total_tokens": final_stats.prompt_tokens.saturating_add(final_stats.generated_tokens)
        }
    });
    let _ = write_sse_json(stream, &terminal);
    let _ = stream.write_all(b"data: [DONE]\n\n");
    let _ = stream.flush();
}

fn handle_streaming_completion<H: IpcHandler>(
    stream: &mut TcpStream,
    handler: &H,
    request: InferRequest,
    request_id: u64,
    model_name: &str,
    max_answer_tokens: u32,
    stops: &[String],
) {
    let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
    if stream.write_all(header.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }
    let chunk_id = format!("cmpl-{request_id}");
    let mut final_stats = InferStats::default();
    let mut saw_error: Option<String> = None;
    let mut write_failed = false;
    let mut hit_stop = false;
    let mut accumulated = String::new();
    let mut emitted_bytes = 0usize;
    let max_stop_len = stops.iter().map(String::len).max().unwrap_or(0);

    let submit_result = handler.submit(request, &mut |event| {
        if write_failed || hit_stop {
            return;
        }
        match event.kind {
            InferEventKind::AnswerDelta => {
                if event.text.is_empty() {
                    return;
                }
                accumulated.push_str(&event.text);
                if let Some(cut) = find_stop_index(&accumulated, stops) {
                    if cut > emitted_bytes {
                        let tail = &accumulated[emitted_bytes..cut];
                        let payload = json!({
                            "id": chunk_id,
                            "object": "text_completion",
                            "model": model_name,
                            "choices": [{
                                "index": 0,
                                "text": tail,
                                "finish_reason": Value::Null
                            }]
                        });
                        if write_sse_json(stream, &payload).is_err() {
                            write_failed = true;
                        }
                        emitted_bytes = cut;
                    }
                    hit_stop = true;
                    let _ = handler.abort(request_id);
                    return;
                }
                let mut safe_end = accumulated
                    .len()
                    .saturating_sub(max_stop_len.saturating_sub(1));
                while safe_end > emitted_bytes && !accumulated.is_char_boundary(safe_end) {
                    safe_end -= 1;
                }
                if safe_end > emitted_bytes {
                    let chunk = &accumulated[emitted_bytes..safe_end];
                    let payload = json!({
                        "id": chunk_id,
                        "object": "text_completion",
                        "model": model_name,
                        "choices": [{
                            "index": 0,
                            "text": chunk,
                            "finish_reason": Value::Null
                        }]
                    });
                    if write_sse_json(stream, &payload).is_err() {
                        write_failed = true;
                        let _ = handler.abort(request_id);
                    }
                    emitted_bytes = safe_end;
                }
            }
            InferEventKind::Stats | InferEventKind::Done => final_stats = event.stats,
            InferEventKind::Error => {
                saw_error = event.error.or(Some("inference failed".into()));
            }
            InferEventKind::ThinkingDelta => {}
        }
    });

    if write_failed {
        return;
    }
    if !hit_stop && emitted_bytes < accumulated.len() {
        let tail = &accumulated[emitted_bytes..];
        let payload = json!({
            "id": chunk_id,
            "object": "text_completion",
            "model": model_name,
            "choices": [{
                "index": 0,
                "text": tail,
                "finish_reason": Value::Null
            }]
        });
        if write_sse_json(stream, &payload).is_err() {
            return;
        }
    }
    if !hit_stop
        && let Some(error) = saw_error.or_else(|| submit_result.err().map(|err| err.to_string()))
    {
        let _ = write_sse_json(stream, &json!({"error": {"message": error}}));
        let _ = stream.write_all(b"data: [DONE]\n\n");
        let _ = stream.flush();
        return;
    }
    let finish_reason = if hit_stop {
        "stop"
    } else if max_answer_tokens > 0 && final_stats.generated_tokens >= max_answer_tokens {
        "length"
    } else {
        "stop"
    };
    let terminal = json!({
        "id": chunk_id,
        "object": "text_completion",
        "model": model_name,
        "choices": [{
            "index": 0,
            "text": "",
            "finish_reason": finish_reason
        }],
        "usage": {
            "prompt_tokens": final_stats.prompt_tokens,
            "completion_tokens": final_stats.generated_tokens,
            "total_tokens": final_stats.prompt_tokens.saturating_add(final_stats.generated_tokens)
        }
    });
    let _ = write_sse_json(stream, &terminal);
    let _ = stream.write_all(b"data: [DONE]\n\n");
    let _ = stream.flush();
}

fn write_sse_json(stream: &mut TcpStream, body: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(body)?;
    let mut frame = Vec::with_capacity(bytes.len() + 8);
    frame.extend_from_slice(b"data: ");
    frame.extend_from_slice(&bytes);
    frame.extend_from_slice(b"\n\n");
    stream.write_all(&frame)?;
    stream.flush()?;
    Ok(())
}

fn write_json_response(stream: &mut TcpStream, status: u16, body: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(body)?;
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        _ => "Internal Server Error",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(&bytes)?;
    stream.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lokalbot_infer_proto::{InferEvent, ResidencySnapshot};

    struct StubHandler;

    impl IpcHandler for StubHandler {
        fn backend_id(&self) -> String {
            "stub-backend".into()
        }

        fn loaded_models(&self) -> Vec<String> {
            vec!["qwen4-35b-a3b".into()]
        }

        fn submit(&self, request: InferRequest, emit: &mut dyn FnMut(InferEvent)) -> Result<()> {
            emit(InferEvent {
                request_id: request.request_id,
                kind: InferEventKind::ThinkingDelta,
                text: "plan".into(),
                stats: InferStats::default(),
                error: None,
            });
            emit(InferEvent {
                request_id: request.request_id,
                kind: InferEventKind::AnswerDelta,
                text: format!("ok:{}", request.model_id),
                stats: InferStats::default(),
                error: None,
            });
            emit(InferEvent {
                request_id: request.request_id,
                kind: InferEventKind::Done,
                text: String::new(),
                stats: InferStats {
                    prompt_tokens: 12,
                    generated_tokens: 3,
                    ..Default::default()
                },
                error: None,
            });
            Ok(())
        }

        fn embed(&self, _model: &str, inputs: &[String]) -> Result<Vec<Vec<f32>>> {
            Ok(inputs.iter().map(|s| vec![s.len() as f32, 1.0]).collect())
        }

        fn abort(&self, _request_id: u64) -> bool {
            true
        }

        fn residency(&self) -> ResidencySnapshot {
            ResidencySnapshot {
                total_budget_bytes: 1024,
                used_bytes: 128,
                borrowed_media_bytes: 0,
                active_slots: 1,
                residents: Vec::new(),
            }
        }

        fn request_shutdown(&self) {}
    }

    #[test]
    fn refuses_non_loopback_bind_address() {
        let shutdown = Arc::new(AtomicBool::new(false));
        let err = LoopbackHttpServer::bind(
            IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            0,
            "secret".into(),
            shutdown,
            Arc::new(StubHandler),
        )
        .err()
        .unwrap();
        assert!(err.to_string().contains("non-loopback"));
    }

    #[test]
    fn loopback_http_enforces_auth_and_serves_v1_endpoints() {
        let shutdown = Arc::new(AtomicBool::new(false));
        let token = crate::auth::generate_bearer_token();
        let mut handle = LoopbackHttpServer::bind_localhost(
            0,
            token.clone(),
            Arc::clone(&shutdown),
            Arc::new(StubHandler),
        )
        .unwrap();
        let addr = handle.addr();

        let send = |raw: &str| -> String {
            let mut stream = TcpStream::connect(addr).unwrap();
            stream.write_all(raw.as_bytes()).unwrap();
            let mut resp = String::new();
            stream.read_to_string(&mut resp).unwrap();
            resp
        };

        let unauth = send("GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        assert!(unauth.starts_with("HTTP/1.1 401"));

        let health = send(&format!(
            "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n"
        ));
        assert!(health.starts_with("HTTP/1.1 200"));
        assert!(health.contains("stub-backend"));

        let chat_body = r#"{"model":"qwen4-35b-a3b","messages":[{"role":"user","content":"hi"}]}"#;
        let chat = send(&format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{chat_body}",
            chat_body.len()
        ));
        assert!(chat.starts_with("HTTP/1.1 200"));
        assert!(chat.contains("ok:qwen4-35b-a3b"));
        assert!(chat.contains("reasoning_content"));

        let stream_body = r#"{"model":"qwen4-35b-a3b","stream":true,"messages":[{"role":"user","content":"hi"}]}"#;
        let sse = send(&format!(
            "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{stream_body}",
            stream_body.len()
        ));
        assert!(sse.starts_with("HTTP/1.1 200 OK"));
        assert!(sse.contains("Content-Type: text/event-stream"));
        assert!(sse.contains(r#""reasoning_content":"plan""#));
        assert!(sse.contains(r#""content":"ok:qwen4-35b-a3b""#));
        assert!(sse.contains(r#""finish_reason":"stop""#));
        assert!(sse.contains("data: [DONE]"));

        let emb_body = r#"{"model":"embeddinggemma-2-q8","input":["hello","world!"]}"#;
        let emb = send(&format!(
            "POST /v1/embeddings HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{emb_body}",
            emb_body.len()
        ));
        assert!(emb.starts_with("HTTP/1.1 200"));
        assert!(emb.contains("[5.0,1.0]") && emb.contains("[6.0,1.0]"));

        let cmpl_body = r#"{"model":"qwen3.5-0.8b","prompt":"hello ","stop":["-0.8b"]}"#;
        let cmpl = send(&format!(
            "POST /v1/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{cmpl_body}",
            cmpl_body.len()
        ));
        assert!(cmpl.starts_with("HTTP/1.1 200"));
        assert!(cmpl.contains(r#""text":"ok:qwen3.5""#));

        let cmpl_sse_body =
            r#"{"model":"qwen3.5-0.8b","prompt":"hello ","stream":true,"stop":["-0.8b"]}"#;
        let cmpl_sse = send(&format!(
            "POST /v1/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{cmpl_sse_body}",
            cmpl_sse_body.len()
        ));
        assert!(cmpl_sse.starts_with("HTTP/1.1 200 OK"));
        assert!(cmpl_sse.contains("Content-Type: text/event-stream"));
        assert!(cmpl_sse.contains(r#""text":"ok:qwen3.5""#));
        assert!(cmpl_sse.contains("data: [DONE]"));

        handle.stop();
    }
}
