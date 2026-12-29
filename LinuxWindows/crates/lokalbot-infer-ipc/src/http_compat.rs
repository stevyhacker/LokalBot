use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Result, anyhow};
use lokalbot_infer_proto::{
    ChatMessage, GrammarKind, GrammarSpec, InferEventKind, InferFlags, InferRequest, InferStats,
    Priority, Role, SamplingParams, ThinkingMode, TokenProbStep,
};
use serde_json::{Value, json};

use crate::auth::constant_time_eq;
use crate::transport::{IpcHandler, next_unique_request_id};

const MAX_HTTP_BODY_BYTES: usize = 8 * 1024 * 1024;
const MAX_HTTP_REQUEST_LINE_BYTES: usize = 16 * 1024;
const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;
const MAX_HTTP_HEADER_COUNT: usize = 128;

enum HttpReadError {
    Malformed(&'static str),
    UriTooLong,
    HeadersTooLarge,
    BodyTooLarge,
}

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
                            let _ = thread::Builder::new()
                                .name("lokalbot-inferd-http-req".into())
                                .spawn(move || handle_http_connection(stream, &token, h));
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
) {
    let (method, path, auth_header, body) = match read_http_request(&mut stream) {
        Ok(parsed) => parsed,
        Err(HttpReadError::UriTooLong) => {
            let _ =
                write_json_response(&mut stream, 414, &json!({"error": "request line too long"}));
            return;
        }
        Err(HttpReadError::HeadersTooLarge) => {
            let _ = write_json_response(
                &mut stream,
                431,
                &json!({"error": "request header fields too large"}),
            );
            return;
        }
        Err(HttpReadError::BodyTooLarge) => {
            let _ = write_json_response(&mut stream, 413, &json!({"error": "payload too large"}));
            return;
        }
        Err(HttpReadError::Malformed(msg)) => {
            let _ = write_json_response(&mut stream, 400, &json!({"error": msg}));
            return;
        }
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
        ("GET", "/props") => {
            let n_ctx = handler.context_tokens(None).unwrap_or(4_096);
            let _ = write_json_response(
                &mut stream,
                200,
                &json!({
                    "n_ctx": n_ctx,
                    "default_generation_settings": {
                        "n_ctx": n_ctx
                    }
                }),
            );
        }
        ("POST", "/v1/autocomplete/warm") => match handler.warm_autocomplete() {
            Ok(warmed) => {
                let _ = write_json_response(&mut stream, 200, &json!({"warmed": warmed}));
            }
            Err(_) => {
                let _ = write_json_response(&mut stream, 500, &json!({"warmed": false}));
            }
        },
        ("POST", "/tokenize") => {
            let Ok(payload) = serde_json::from_slice::<Value>(&body) else {
                let _ = write_json_response(&mut stream, 400, &json!({"error": "invalid JSON"}));
                return;
            };
            let Some(content) = payload.get("content").and_then(Value::as_str) else {
                let _ = write_json_response(&mut stream, 400, &json!({"error": "missing content"}));
                return;
            };
            let add_special = payload
                .get("add_special")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let model = payload.get("model").and_then(Value::as_str);
            match handler.tokenize(model, content, add_special) {
                Ok(tokens) => {
                    let _ = write_json_response(&mut stream, 200, &json!({"tokens": tokens}));
                }
                Err(err) => {
                    let _ =
                        write_json_response(&mut stream, 500, &json!({"error": err.to_string()}));
                }
            }
        }
        ("GET", "/v1/models") => {
            let models: Vec<Value> = handler
                .loaded_models()
                .into_iter()
                .map(|id| {
                    let mut entry = json!({"id": id, "object": "model"});
                    if let Some(n_ctx) = handler.context_tokens(Some(&id))
                        && let Some(obj) = entry.as_object_mut()
                    {
                        obj.insert("n_ctx".into(), json!(n_ctx));
                        obj.insert("max_model_len".into(), json!(n_ctx));
                    }
                    entry
                })
                .collect();
            let _ =
                write_json_response(&mut stream, 200, &json!({"object": "list", "data": models}));
        }
        ("POST", "/v1/chat/completions") => {
            let Ok(payload) = serde_json::from_slice::<Value>(&body) else {
                let _ = write_json_response(&mut stream, 400, &json!({"error": "invalid JSON"}));
                return;
            };
            let request_id = next_unique_request_id();
            let wants_stream = payload.get("stream").and_then(Value::as_bool) == Some(true);
            let stops = extract_stop_sequences(&payload);
            let request = match chat_payload_to_request(request_id, &payload) {
                Ok(req) => req,
                Err(msg) => {
                    let _ = write_json_response(&mut stream, 400, &json!({"error": msg}));
                    return;
                }
            };
            let model_name = request.model_id.clone();

            if wants_stream {
                handle_streaming_chat(
                    &mut stream,
                    handler.as_ref(),
                    request,
                    request_id,
                    &model_name,
                    &stops,
                );
                return;
            }

            let mut answer = String::new();
            let mut thinking = String::new();
            let mut final_stats = InferStats::default();
            let mut failure: Option<String> = None;
            let mut hit_stop = false;

            let submit_result = handler.submit(request, &mut |event| match event.kind {
                InferEventKind::ThinkingDelta => {
                    if !hit_stop {
                        thinking.push_str(&event.text);
                    }
                }
                InferEventKind::AnswerDelta => {
                    if hit_stop {
                        return;
                    }
                    answer.push_str(&event.text);
                    if let Some(cut) = find_stop_index(&answer, &stops) {
                        answer.truncate(cut);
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
            });
            if !hit_stop && let Err(err) = submit_result {
                failure = Some(err.to_string());
            }
            if let Some(error) = failure {
                let status = error_http_status(&error);
                let _ = write_json_response(&mut stream, status, &json!({"error": error}));
                return;
            }
            let finish_reason = if hit_stop {
                "stop"
            } else if final_stats.hit_length_limit {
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
            let mut usage = json!({
                "prompt_tokens": final_stats.prompt_tokens,
                "completion_tokens": final_stats.generated_tokens,
                "total_tokens": final_stats.prompt_tokens.saturating_add(final_stats.generated_tokens),
                "prompt_tokens_details": {
                    "cached_tokens": final_stats.cached_tokens
                }
            });
            if final_stats.thinking_tokens > 0
                && let Some(obj) = usage.as_object_mut()
            {
                obj.insert(
                    "completion_tokens_details".into(),
                    json!({"reasoning_tokens": final_stats.thinking_tokens}),
                );
            }
            let mut timings = json!({
                "prompt_n": final_stats.prompt_tokens,
                "cache_n": final_stats.cached_tokens,
                "prompt_ms": final_stats.prompt_ms,
                "predicted_n": final_stats.generated_tokens
            });
            if final_stats.decode_tps > 0.0
                && final_stats.generated_tokens > 0
                && let Some(obj) = timings.as_object_mut()
            {
                let predicted_ms =
                    f64::from(final_stats.generated_tokens) * 1_000.0 / final_stats.decode_tps;
                obj.insert("predicted_ms".into(), json!(predicted_ms));
                obj.insert("predicted_per_second".into(), json!(final_stats.decode_tps));
            }
            if final_stats.draft_proposed > 0
                && let Some(obj) = timings.as_object_mut()
            {
                obj.insert("draft_n".into(), json!(final_stats.draft_proposed));
                obj.insert("draft_n_accepted".into(), json!(final_stats.draft_accepted));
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
                "usage": usage,
                "timings": timings
            });
            let _ = write_json_response(&mut stream, 200, &response);
        }
        ("POST", "/completion") => {
            let Ok(payload) = serde_json::from_slice::<Value>(&body) else {
                let _ = write_json_response(&mut stream, 400, &json!({"error": "invalid JSON"}));
                return;
            };
            let request_id = next_unique_request_id();
            let wants_stream = payload.get("stream").and_then(Value::as_bool) == Some(true);
            let stops = extract_stop_sequences(&payload);
            let request = llama_completion_payload_to_request(request_id, &payload);
            if wants_stream {
                handle_streaming_llama_completion(
                    &mut stream,
                    handler.as_ref(),
                    request,
                    request_id,
                    &stops,
                );
                return;
            }
            let mut content = String::new();
            let mut probs: Vec<Value> = Vec::new();
            let mut final_stats = InferStats::default();
            let mut failure: Option<String> = None;
            let mut hit_stop = false;

            let submit_result = handler.submit(request, &mut |event| match event.kind {
                InferEventKind::AnswerDelta => {
                    if hit_stop {
                        return;
                    }
                    content.push_str(&event.text);
                    if let Some(tp) = &event.token_prob {
                        probs.push(token_prob_to_json(tp));
                    }
                    if let Some(cut) = find_stop_index(&content, &stops) {
                        content.truncate(cut);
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
                let status = error_http_status(&error);
                let _ = write_json_response(&mut stream, status, &json!({"error": error}));
                return;
            }
            let stop_type = if hit_stop {
                "word"
            } else if final_stats.hit_length_limit {
                "limit"
            } else {
                "eos"
            };
            let mut response = json!({
                "content": content,
                "stop": true,
                "stop_type": stop_type,
                "stopped_eos": stop_type == "eos",
                "stopped_limit": stop_type == "limit",
                "stopped_word": stop_type == "word",
                "tokens_cached": final_stats.cached_tokens,
                "tokens_evaluated": final_stats.prompt_tokens,
                "tokens_predicted": final_stats.answer_tokens,
                "timings": {
                    "prompt_n": final_stats.prompt_tokens,
                    "cache_n": final_stats.cached_tokens,
                    "prompt_ms": final_stats.prompt_ms,
                    "predicted_n": final_stats.answer_tokens
                }
            });
            if !probs.is_empty()
                && let Some(obj) = response.as_object_mut()
            {
                obj.insert("completion_probabilities".into(), Value::Array(probs));
            }
            let _ = write_json_response(&mut stream, 200, &response);
        }
        ("POST", "/v1/completions") => {
            let Ok(payload) = serde_json::from_slice::<Value>(&body) else {
                let _ = write_json_response(&mut stream, 400, &json!({"error": "invalid JSON"}));
                return;
            };
            let request_id = next_unique_request_id();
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
                let status = error_http_status(&error);
                let _ = write_json_response(&mut stream, status, &json!({"error": error}));
                return;
            }
            let finish_reason = if hit_stop {
                "stop"
            } else if final_stats.hit_length_limit
                || (max_answer_tokens > 0 && final_stats.generated_tokens >= max_answer_tokens)
            {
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

fn error_http_status(error: &str) -> u16 {
    if error.contains("exceeds context window") {
        400
    } else {
        500
    }
}

fn extract_message_content(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.clone()),
        Value::Array(parts) => {
            let mut combined = String::new();
            for part in parts {
                if let Some(text) = part.as_str() {
                    combined.push_str(text);
                } else if part.get("type").and_then(Value::as_str) == Some("text")
                    && let Some(text) = part.get("text").and_then(Value::as_str)
                {
                    combined.push_str(text);
                }
            }
            Some(combined)
        }
        _ => None,
    }
}

fn parse_sampling_params(payload: &Value) -> SamplingParams {
    let defaults = SamplingParams::default();
    let repeat_last_n = payload
        .get("repeat_last_n")
        .and_then(Value::as_i64)
        .map_or(defaults.repeat_last_n, |v| {
            v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        });
    let seed = payload.get("seed").and_then(|v| {
        if let Some(u) = v.as_u64() {
            Some(u)
        } else {
            v.as_i64().and_then(|i| (i >= 0).then_some(i as u64))
        }
    });
    SamplingParams {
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
        repeat_last_n,
        seed,
    }
}

fn parse_optional_u32_limit(
    payload: &Value,
    key: &str,
) -> std::result::Result<Option<u32>, String> {
    match payload.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .map(|n| Some(n.min(u64::from(u32::MAX)) as u32))
            .ok_or_else(|| format!("{key} must be a non-negative integer")),
    }
}

fn chat_payload_to_request(
    request_id: u64,
    payload: &Value,
) -> std::result::Result<InferRequest, String> {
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
                    let content = extract_message_content(m.get("content"))?;
                    Some(ChatMessage {
                        role: role.to_string(),
                        content,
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
    let reasoning_effort = payload
        .get("chat_template_kwargs")
        .and_then(|k| k.get("reasoning_effort"))
        .or_else(|| payload.get("reasoning_effort"))
        .and_then(Value::as_str)
        .map(String::from);
    let disable_thinking = payload
        .get("chat_template_kwargs")
        .and_then(|k| k.get("enable_thinking"))
        .and_then(Value::as_bool)
        == Some(false)
        || matches!(reasoning_effort.as_deref(), Some("none" | "off"));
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
    let max_completion = parse_optional_u32_limit(payload, "max_completion_tokens")?;
    let max_tokens = parse_optional_u32_limit(payload, "max_tokens")?;
    let requested_max_tokens = max_completion.or(max_tokens);
    let max_answer_tokens = requested_max_tokens.unwrap_or(1024);
    let sampling = parse_sampling_params(payload);
    let priority = parse_priority(payload);
    let shared_prefix_key = payload
        .get("x_lokalbot_prefix_key")
        .and_then(Value::as_str)
        .map(String::from);
    let mut flags = InferFlags::STREAM_THINKING;
    let shared_prefix_bytes = if let Some(bytes) = payload.get("x_lokalbot_user_prefix_bytes") {
        flags |= InferFlags::USER_PREFIX_BYTES;
        bytes
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0)
    } else {
        payload
            .get("x_lokalbot_prefix_bytes")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(u64::from(u32::MAX)) as u32
    };
    if payload
        .get("x_lokalbot_speculative")
        .and_then(Value::as_bool)
        == Some(true)
    {
        flags |= InferFlags::ENABLE_SPECULATIVE;
    }
    Ok(InferRequest {
        request_id,
        role: Role::Think,
        priority,
        model_id: model_id.clone(),
        model_path: model_id,
        projector_path: None,
        reasoning_effort,
        prompt,
        messages,
        conversation_id: None,
        shared_prefix_key,
        shared_prefix_bytes,
        grammar,
        max_answer_tokens,
        max_total_tokens: requested_max_tokens,
        thinking_mode,
        sampling,
        flags: InferFlags(flags),
        skip_kv_reuse: payload.get("cache_prompt").and_then(Value::as_bool) == Some(false),
        ..Default::default()
    })
}

fn parse_llama_prompt(payload: &Value) -> (String, Vec<i32>) {
    match payload.get("prompt") {
        Some(Value::String(s)) => (s.clone(), Vec::new()),
        Some(Value::Array(items)) => {
            let mut text = String::new();
            let mut suffix_tokens = Vec::new();
            for item in items {
                match item {
                    Value::String(s) if suffix_tokens.is_empty() => text.push_str(s),
                    Value::Number(n) => {
                        if let Some(id) = n.as_i64()
                            && let Ok(tok) = i32::try_from(id)
                        {
                            suffix_tokens.push(tok);
                        }
                    }
                    _ => {}
                }
            }
            (text, suffix_tokens)
        }
        _ => (String::new(), Vec::new()),
    }
}

fn parse_gbnf_prefix_grammar(grammar: &str) -> Option<String> {
    let trimmed = grammar.trim();
    let rest = trimmed.strip_prefix("root")?.trim_start();
    let rest = rest.strip_prefix("::=")?;
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.chars();
    let mut closed = false;
    while let Some(c) = chars.next() {
        if c == '"' {
            closed = true;
            break;
        }
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'u' => {
                let hex: String = (0..4).filter_map(|_| chars.next()).collect();
                if hex.len() != 4 {
                    return None;
                }
                let code = u32::from_str_radix(&hex, 16).ok()?;
                out.push(char::from_u32(code)?);
            }
            'U' => {
                let hex: String = (0..8).filter_map(|_| chars.next()).collect();
                if hex.len() != 8 {
                    return None;
                }
                let code = u32::from_str_radix(&hex, 16).ok()?;
                out.push(char::from_u32(code)?);
            }
            'x' => {
                let hex: String = (0..2).filter_map(|_| chars.next()).collect();
                if hex.len() != 2 {
                    return None;
                }
                let code = u8::from_str_radix(&hex, 16).ok()?;
                out.push(char::from(code));
            }
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            other => out.push(other),
        }
    }
    if !closed {
        return None;
    }
    let tail = chars.as_str().trim();
    if tail == r"[^\x00]*" || tail == ".*" {
        Some(out)
    } else {
        None
    }
}

fn llama_completion_payload_to_request(request_id: u64, payload: &Value) -> InferRequest {
    let model_id = payload
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_string();
    let (prompt, prompt_suffix_tokens) = parse_llama_prompt(payload);
    let raw_predict = payload
        .get("n_predict")
        .or_else(|| payload.get("max_tokens"))
        .and_then(Value::as_i64)
        .unwrap_or(128);
    let prefill_only = raw_predict == 0;
    let max_answer_tokens = if raw_predict < 0 {
        1_024
    } else {
        (raw_predict as u64).min(u64::from(u32::MAX)) as u32
    };
    let n_probs = payload
        .get("n_probs")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .min(256) as u16;
    let skip_kv_reuse = payload.get("cache_prompt").and_then(Value::as_bool) == Some(false);
    let grammar = if let Some(schema) = payload.get("json_schema") {
        GrammarSpec {
            kind: GrammarKind::JsonSchema,
            payload: Some(schema.to_string()),
        }
    } else if let Some(raw_grammar) = payload
        .get("grammar")
        .and_then(Value::as_str)
        .filter(|g| !g.trim().is_empty())
    {
        if let Some(prefix) = parse_gbnf_prefix_grammar(raw_grammar) {
            GrammarSpec {
                kind: GrammarKind::TokenHealPrefix,
                payload: Some(prefix),
            }
        } else {
            GrammarSpec {
                kind: GrammarKind::Lark,
                payload: Some(raw_grammar.to_string()),
            }
        }
    } else {
        GrammarSpec::default()
    };
    let sampling = parse_sampling_params(payload);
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
        draft_model_path: None,
        reasoning_effort: None,
        prompt,
        prompt_suffix_tokens,
        messages: Vec::new(),
        conversation_id: None,
        shared_prefix_key,
        shared_prefix_bytes,
        grammar,
        max_answer_tokens,
        max_total_tokens: None,
        thinking_mode: ThinkingMode::HardOff,
        sampling,
        flags: InferFlags::default(),
        n_probs,
        prefill_only,
        skip_kv_reuse,
    }
}

fn token_prob_to_json(step: &TokenProbStep) -> Value {
    let top: Vec<Value> = step
        .top_logprobs
        .iter()
        .map(|cand| {
            json!({
                "id": cand.id,
                "token": String::from_utf8_lossy(&cand.bytes),
                "bytes": cand.bytes,
                "logprob": cand.logprob,
                "prob": f64::from(cand.logprob).exp()
            })
        })
        .collect();
    json!({
        "id": step.id,
        "token": String::from_utf8_lossy(&step.bytes),
        "bytes": step.bytes,
        "logprob": step.logprob,
        "prob": f64::from(step.logprob).exp(),
        "top_logprobs": top,
        "top_probs": top
    })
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
    let sampling = parse_sampling_params(payload);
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
        reasoning_effort: None,
        prompt,
        messages: Vec::new(),
        conversation_id: None,
        shared_prefix_key,
        shared_prefix_bytes,
        grammar: payload
            .get("grammar")
            .and_then(Value::as_str)
            .and_then(parse_gbnf_prefix_grammar)
            .map(|prefix| GrammarSpec {
                kind: GrammarKind::TokenHealPrefix,
                payload: Some(prefix),
            })
            .unwrap_or_default(),
        max_answer_tokens,
        thinking_mode: ThinkingMode::HardOff,
        sampling,
        flags: InferFlags::default(),
        prefill_only: max_answer_tokens == 0,
        skip_kv_reuse: payload.get("cache_prompt").and_then(Value::as_bool) == Some(false),
        ..Default::default()
    }
}

fn read_bounded_line<R: std::io::BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, HttpReadError> {
    let mut buf = Vec::new();
    let mut limited = reader.take((max_bytes + 1) as u64);
    let n = limited
        .read_until(b'\n', &mut buf)
        .map_err(|_| HttpReadError::Malformed("failed to read HTTP header"))?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes || (!buf.ends_with(b"\n") && buf.len() == max_bytes) {
        return Err(HttpReadError::HeadersTooLarge);
    }
    let line =
        String::from_utf8(buf).map_err(|_| HttpReadError::Malformed("non-UTF8 HTTP header"))?;
    Ok(Some(line))
}

fn read_http_request(
    stream: &mut TcpStream,
) -> Result<(String, String, Option<String>, Vec<u8>), HttpReadError> {
    let cloned = stream
        .try_clone()
        .map_err(|_| HttpReadError::Malformed("stream clone failed"))?;
    let mut reader = BufReader::new(cloned);
    let Some(request_line) =
        read_bounded_line(&mut reader, MAX_HTTP_REQUEST_LINE_BYTES).map_err(|err| match err {
            HttpReadError::HeadersTooLarge => HttpReadError::UriTooLong,
            other => other,
        })?
    else {
        return Err(HttpReadError::Malformed("empty request"));
    };
    let mut parts = request_line.split_whitespace();
    let method = parts
        .next()
        .ok_or(HttpReadError::Malformed("missing method"))?
        .to_string();
    let raw_path = parts
        .next()
        .ok_or(HttpReadError::Malformed("missing path"))?;
    let path = raw_path.split('?').next().unwrap_or(raw_path).to_string();

    let mut content_length: usize = 0;
    let mut auth_header: Option<String> = None;
    let mut total_header_bytes: usize = 0;
    let mut header_count: usize = 0;
    loop {
        let remaining = MAX_HTTP_HEADER_BYTES.saturating_sub(total_header_bytes);
        if remaining == 0 {
            return Err(HttpReadError::HeadersTooLarge);
        }
        let Some(line) = read_bounded_line(&mut reader, remaining)? else {
            break;
        };
        total_header_bytes = total_header_bytes.saturating_add(line.len());
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_HTTP_HEADER_COUNT {
            return Err(HttpReadError::HeadersTooLarge);
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value
                    .trim()
                    .parse()
                    .map_err(|_| HttpReadError::Malformed("invalid content-length"))?;
            } else if name.eq_ignore_ascii_case("authorization") {
                auth_header = Some(value.trim().to_string());
            }
        }
    }
    if content_length > MAX_HTTP_BODY_BYTES {
        return Err(HttpReadError::BodyTooLarge);
    }
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader
            .read_exact(&mut body)
            .map_err(|_| HttpReadError::Malformed("incomplete HTTP body"))?;
    }
    Ok((method, path, auth_header, body))
}

fn ensure_sse_headers(stream: &mut TcpStream, headers_sent: &mut bool) -> Result<()> {
    if !*headers_sent {
        let header = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
        stream.write_all(header.as_bytes())?;
        stream.flush()?;
        *headers_sent = true;
    }
    Ok(())
}

fn handle_streaming_chat<H: IpcHandler>(
    stream: &mut TcpStream,
    handler: &H,
    request: InferRequest,
    request_id: u64,
    model_name: &str,
    stops: &[String],
) {
    let chunk_id = format!("chatcmpl-{request_id}");
    let mut final_stats = InferStats::default();
    let mut saw_error: Option<String> = None;
    let mut write_failed = false;
    let mut headers_sent = false;
    let mut hit_stop = false;
    let mut accumulated = String::new();
    let mut emitted_bytes = 0usize;
    let max_stop_len = stops.iter().map(String::len).max().unwrap_or(0);

    let submit_result = handler.submit(request, &mut |event| {
        if write_failed {
            return;
        }
        match event.kind {
            InferEventKind::ThinkingDelta => {
                if hit_stop {
                    return;
                }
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
                    if ensure_sse_headers(stream, &mut headers_sent).is_err()
                        || write_sse_json(stream, &payload).is_err()
                    {
                        write_failed = true;
                        let _ = handler.abort(request_id);
                    }
                }
            }
            InferEventKind::AnswerDelta => {
                if hit_stop || event.text.is_empty() {
                    return;
                }
                if stops.is_empty() {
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
                    if ensure_sse_headers(stream, &mut headers_sent).is_err()
                        || write_sse_json(stream, &payload).is_err()
                    {
                        write_failed = true;
                        let _ = handler.abort(request_id);
                    }
                    return;
                }
                accumulated.push_str(&event.text);
                if let Some(cut) = find_stop_index(&accumulated, stops) {
                    if cut > emitted_bytes {
                        let tail = &accumulated[emitted_bytes..cut];
                        let payload = json!({
                            "id": chunk_id,
                            "object": "chat.completion.chunk",
                            "model": model_name,
                            "choices": [{
                                "index": 0,
                                "delta": {"content": tail},
                                "finish_reason": Value::Null
                            }]
                        });
                        if ensure_sse_headers(stream, &mut headers_sent).is_err()
                            || write_sse_json(stream, &payload).is_err()
                        {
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
                        "object": "chat.completion.chunk",
                        "model": model_name,
                        "choices": [{
                            "index": 0,
                            "delta": {"content": chunk},
                            "finish_reason": Value::Null
                        }]
                    });
                    if ensure_sse_headers(stream, &mut headers_sent).is_err()
                        || write_sse_json(stream, &payload).is_err()
                    {
                        write_failed = true;
                        let _ = handler.abort(request_id);
                    }
                    emitted_bytes = safe_end;
                }
            }
            InferEventKind::Stats | InferEventKind::Done => final_stats = event.stats,
            InferEventKind::Error => {
                if !hit_stop {
                    saw_error = event.error.or(Some("inference failed".into()));
                }
            }
        }
    });

    if write_failed {
        return;
    }
    if !stops.is_empty() && !hit_stop && emitted_bytes < accumulated.len() {
        let tail = &accumulated[emitted_bytes..];
        let payload = json!({
            "id": chunk_id,
            "object": "chat.completion.chunk",
            "model": model_name,
            "choices": [{
                "index": 0,
                "delta": {"content": tail},
                "finish_reason": Value::Null
            }]
        });
        if ensure_sse_headers(stream, &mut headers_sent).is_err()
            || write_sse_json(stream, &payload).is_err()
        {
            return;
        }
    }
    if !hit_stop
        && let Some(error) = saw_error.or_else(|| submit_result.err().map(|err| err.to_string()))
    {
        if !headers_sent {
            let status = error_http_status(&error);
            let _ = write_json_response(stream, status, &json!({"error": error}));
            return;
        }
        let _ = write_sse_json(stream, &json!({"error": {"message": error}}));
        let _ = stream.write_all(b"data: [DONE]\n\n");
        let _ = stream.flush();
        return;
    }
    if ensure_sse_headers(stream, &mut headers_sent).is_err() {
        return;
    }
    let finish_reason = if hit_stop {
        "stop"
    } else if final_stats.hit_length_limit {
        "length"
    } else {
        "stop"
    };
    let mut usage = json!({
        "prompt_tokens": final_stats.prompt_tokens,
        "completion_tokens": final_stats.generated_tokens,
        "total_tokens": final_stats.prompt_tokens.saturating_add(final_stats.generated_tokens),
        "prompt_tokens_details": {
            "cached_tokens": final_stats.cached_tokens
        }
    });
    if final_stats.thinking_tokens > 0
        && let Some(obj) = usage.as_object_mut()
    {
        obj.insert(
            "completion_tokens_details".into(),
            json!({"reasoning_tokens": final_stats.thinking_tokens}),
        );
    }
    let mut timings = json!({
        "prompt_n": final_stats.prompt_tokens,
        "cache_n": final_stats.cached_tokens,
        "prompt_ms": final_stats.prompt_ms,
        "predicted_n": final_stats.generated_tokens
    });
    if final_stats.decode_tps > 0.0
        && final_stats.generated_tokens > 0
        && let Some(obj) = timings.as_object_mut()
    {
        let predicted_ms =
            f64::from(final_stats.generated_tokens) * 1_000.0 / final_stats.decode_tps;
        obj.insert("predicted_ms".into(), json!(predicted_ms));
        obj.insert("predicted_per_second".into(), json!(final_stats.decode_tps));
    }
    if final_stats.draft_proposed > 0
        && let Some(obj) = timings.as_object_mut()
    {
        obj.insert("draft_n".into(), json!(final_stats.draft_proposed));
        obj.insert("draft_n_accepted".into(), json!(final_stats.draft_accepted));
    }
    let terminal = json!({
        "id": chunk_id,
        "object": "chat.completion.chunk",
        "model": model_name,
        "choices": [{
            "index": 0,
            "delta": {},
            "finish_reason": finish_reason
        }],
        "usage": usage,
        "timings": timings
    });
    let _ = write_sse_json(stream, &terminal);
    let _ = stream.write_all(b"data: [DONE]\n\n");
    let _ = stream.flush();
}

fn handle_streaming_llama_completion<H: IpcHandler>(
    stream: &mut TcpStream,
    handler: &H,
    request: InferRequest,
    request_id: u64,
    stops: &[String],
) {
    let mut final_stats = InferStats::default();
    let mut saw_error: Option<String> = None;
    let mut write_failed = false;
    let mut headers_sent = false;
    let mut hit_stop = false;
    let mut accumulated = String::new();
    let mut emitted_bytes = 0usize;
    let max_stop_len = stops.iter().map(String::len).max().unwrap_or(0);

    let submit_result = handler.submit(request, &mut |event| {
        if write_failed {
            return;
        }
        match event.kind {
            InferEventKind::AnswerDelta => {
                if hit_stop {
                    return;
                }
                if stops.is_empty() {
                    let mut payload = json!({
                        "content": event.text,
                        "stop": false
                    });
                    if let Some(tp) = &event.token_prob
                        && let Some(obj) = payload.as_object_mut()
                    {
                        obj.insert(
                            "completion_probabilities".into(),
                            Value::Array(vec![token_prob_to_json(tp)]),
                        );
                    }
                    if ensure_sse_headers(stream, &mut headers_sent).is_err()
                        || write_sse_json(stream, &payload).is_err()
                    {
                        write_failed = true;
                        let _ = handler.abort(request_id);
                    }
                    return;
                }
                accumulated.push_str(&event.text);
                if let Some(cut) = find_stop_index(&accumulated, stops) {
                    if cut > emitted_bytes {
                        let tail = &accumulated[emitted_bytes..cut];
                        let payload = json!({
                            "content": tail,
                            "stop": false
                        });
                        if ensure_sse_headers(stream, &mut headers_sent).is_err()
                            || write_sse_json(stream, &payload).is_err()
                        {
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
                if safe_end > emitted_bytes || event.token_prob.is_some() {
                    let chunk = if safe_end > emitted_bytes {
                        let s = &accumulated[emitted_bytes..safe_end];
                        emitted_bytes = safe_end;
                        s
                    } else {
                        ""
                    };
                    let mut payload = json!({
                        "content": chunk,
                        "stop": false
                    });
                    if let Some(tp) = &event.token_prob
                        && let Some(obj) = payload.as_object_mut()
                    {
                        obj.insert(
                            "completion_probabilities".into(),
                            Value::Array(vec![token_prob_to_json(tp)]),
                        );
                    }
                    if ensure_sse_headers(stream, &mut headers_sent).is_err()
                        || write_sse_json(stream, &payload).is_err()
                    {
                        write_failed = true;
                        let _ = handler.abort(request_id);
                    }
                }
            }
            InferEventKind::Stats | InferEventKind::Done => final_stats = event.stats,
            InferEventKind::Error => {
                if !hit_stop {
                    saw_error = event.error.or(Some("inference failed".into()));
                }
            }
            InferEventKind::ThinkingDelta => {}
        }
    });

    if write_failed {
        return;
    }
    if !stops.is_empty() && !hit_stop && emitted_bytes < accumulated.len() {
        let tail = &accumulated[emitted_bytes..];
        let payload = json!({
            "content": tail,
            "stop": false
        });
        if ensure_sse_headers(stream, &mut headers_sent).is_err()
            || write_sse_json(stream, &payload).is_err()
        {
            return;
        }
    }
    if !hit_stop
        && let Some(error) = saw_error.or_else(|| submit_result.err().map(|err| err.to_string()))
    {
        if !headers_sent {
            let status = error_http_status(&error);
            let _ = write_json_response(stream, status, &json!({"error": error}));
            return;
        }
        let _ = write_sse_json(stream, &json!({"error": error}));
        return;
    }
    if ensure_sse_headers(stream, &mut headers_sent).is_err() {
        return;
    }
    let stop_type = if hit_stop {
        "word"
    } else if final_stats.hit_length_limit {
        "limit"
    } else {
        "eos"
    };
    let terminal = json!({
        "content": "",
        "stop": true,
        "stop_type": stop_type,
        "stopped_eos": stop_type == "eos",
        "stopped_limit": stop_type == "limit",
        "stopped_word": stop_type == "word",
        "tokens_cached": final_stats.cached_tokens,
        "tokens_evaluated": final_stats.prompt_tokens,
        "tokens_predicted": final_stats.answer_tokens,
        "timings": {
            "prompt_n": final_stats.prompt_tokens,
            "cache_n": final_stats.cached_tokens,
            "prompt_ms": final_stats.prompt_ms,
            "predicted_n": final_stats.answer_tokens
        }
    });
    let _ = write_sse_json(stream, &terminal);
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
    let chunk_id = format!("cmpl-{request_id}");
    let mut final_stats = InferStats::default();
    let mut saw_error: Option<String> = None;
    let mut write_failed = false;
    let mut headers_sent = false;
    let mut hit_stop = false;
    let mut accumulated = String::new();
    let mut emitted_bytes = 0usize;
    let max_stop_len = stops.iter().map(String::len).max().unwrap_or(0);

    let submit_result = handler.submit(request, &mut |event| {
        if write_failed {
            return;
        }
        match event.kind {
            InferEventKind::AnswerDelta => {
                if hit_stop || event.text.is_empty() {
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
                        if ensure_sse_headers(stream, &mut headers_sent).is_err()
                            || write_sse_json(stream, &payload).is_err()
                        {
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
                    if ensure_sse_headers(stream, &mut headers_sent).is_err()
                        || write_sse_json(stream, &payload).is_err()
                    {
                        write_failed = true;
                        let _ = handler.abort(request_id);
                    }
                    emitted_bytes = safe_end;
                }
            }
            InferEventKind::Stats | InferEventKind::Done => final_stats = event.stats,
            InferEventKind::Error => {
                if !hit_stop {
                    saw_error = event.error.or(Some("inference failed".into()));
                }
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
        if ensure_sse_headers(stream, &mut headers_sent).is_err()
            || write_sse_json(stream, &payload).is_err()
        {
            return;
        }
    }
    if !hit_stop
        && let Some(error) = saw_error.or_else(|| submit_result.err().map(|err| err.to_string()))
    {
        if !headers_sent {
            let status = error_http_status(&error);
            let _ = write_json_response(stream, status, &json!({"error": error}));
            return;
        }
        let _ = write_sse_json(stream, &json!({"error": {"message": error}}));
        let _ = stream.write_all(b"data: [DONE]\n\n");
        let _ = stream.flush();
        return;
    }
    if ensure_sse_headers(stream, &mut headers_sent).is_err() {
        return;
    }
    let finish_reason = if hit_stop {
        "stop"
    } else if final_stats.hit_length_limit
        || (max_answer_tokens > 0 && final_stats.generated_tokens >= max_answer_tokens)
    {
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
        413 => "Payload Too Large",
        414 => "URI Too Long",
        431 => "Request Header Fields Too Large",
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

        fn context_tokens(&self, _model: Option<&str>) -> Option<u32> {
            Some(32_768)
        }

        fn tokenize(
            &self,
            _model: Option<&str>,
            content: &str,
            _add_special: bool,
        ) -> Result<Vec<i32>> {
            Ok(content
                .split_whitespace()
                .enumerate()
                .map(|(idx, _)| (idx as i32) + 1)
                .collect())
        }

        fn submit(&self, request: InferRequest, emit: &mut dyn FnMut(InferEvent)) -> Result<()> {
            if request.prefill_only {
                emit(InferEvent {
                    request_id: request.request_id,
                    kind: InferEventKind::Done,
                    text: String::new(),
                    stats: InferStats {
                        prompt_tokens: 7,
                        cached_tokens: 0,
                        prompt_ms: 1.5,
                        ..Default::default()
                    },
                    error: None,
                    token_prob: None,
                });
                return Ok(());
            }
            emit(InferEvent {
                request_id: request.request_id,
                kind: InferEventKind::ThinkingDelta,
                text: "plan".into(),
                stats: InferStats::default(),
                error: None,
                token_prob: None,
            });
            let token_prob = (request.n_probs > 0).then(|| TokenProbStep {
                id: 5,
                bytes: b" world".to_vec(),
                logprob: -0.1,
                top_logprobs: vec![lokalbot_infer_proto::TokenCandidateProb {
                    id: 5,
                    bytes: b" world".to_vec(),
                    logprob: -0.1,
                }],
            });
            emit(InferEvent {
                request_id: request.request_id,
                kind: InferEventKind::AnswerDelta,
                text: format!("ok:{}", request.model_id),
                stats: InferStats::default(),
                error: None,
                token_prob,
            });
            emit(InferEvent {
                request_id: request.request_id,
                kind: InferEventKind::Done,
                text: String::new(),
                stats: InferStats {
                    prompt_tokens: 12,
                    cached_tokens: 5,
                    generated_tokens: 4,
                    thinking_tokens: 1,
                    answer_tokens: 3,
                    prompt_ms: 2.0,
                    decode_tps: 100.0,
                    ..Default::default()
                },
                error: None,
                token_prob: None,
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
        assert!(chat.contains(r#""cached_tokens":5"#));
        assert!(chat.contains(r#""predicted_ms":40.0"#));
        assert!(chat.contains(r#""predicted_per_second":100.0"#));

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
        assert!(sse.contains(r#""cached_tokens":5"#));
        assert!(sse.contains(r#""predicted_ms":40.0"#));
        assert!(sse.contains(r#""predicted_per_second":100.0"#));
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

        let props = send(&format!(
            "GET /props HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\r\n"
        ));
        assert!(props.starts_with("HTTP/1.1 200"));
        assert!(props.contains(r#""n_ctx":32768"#));

        let tok_body = r#"{"content":"one two three","add_special":false}"#;
        let tok = send(&format!(
            "POST /tokenize HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{tok_body}",
            tok_body.len()
        ));
        assert!(tok.starts_with("HTTP/1.1 200"));
        assert!(tok.contains(r#""tokens":[1,2,3]"#));

        let prefill_body = r#"{"prompt":"hello","n_predict":0,"cache_prompt":true,"stream":false}"#;
        let prefill = send(&format!(
            "POST /completion HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{prefill_body}",
            prefill_body.len()
        ));
        assert!(prefill.starts_with("HTTP/1.1 200"));
        assert!(prefill.contains(r#""stop":true"#));
        assert!(prefill.contains(r#""prompt_n":7"#));

        let llama_cmpl_body = r#"{"prompt":["hello",42],"n_predict":8,"n_probs":20,"stream":true,"grammar":"root ::= \"\\u0020\\u0066\\u006F\" [^\\x00]*"}"#;
        let llama_cmpl = send(&format!(
            "POST /completion HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\n\r\n{llama_cmpl_body}",
            llama_cmpl_body.len()
        ));
        assert!(llama_cmpl.starts_with("HTTP/1.1 200 OK"));
        assert!(llama_cmpl.contains("completion_probabilities"));
        assert!(llama_cmpl.contains(r#""top_logprobs""#));
        assert!(llama_cmpl.contains(r#""stop":true"#));

        let long_uri = format!(
            "GET /{} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            "a".repeat(20_000)
        );
        let uri_resp = send(&long_uri);
        assert!(uri_resp.starts_with("HTTP/1.1 414"));

        let big_hdr = format!(
            "GET /health HTTP/1.1\r\nX-Pad: {}\r\n\r\n",
            "b".repeat(70_000)
        );
        let hdr_resp = send(&big_hdr);
        assert!(hdr_resp.starts_with("HTTP/1.1 431"));

        handle.stop();
    }

    #[test]
    fn openai_completions_preserve_autocomplete_prefill_and_cache_controls() {
        let warm = completion_payload_to_request(1, &json!({"prompt":"abc", "max_tokens":0}));
        assert!(warm.prefill_only && !warm.skip_kv_reuse);
        let fresh =
            completion_payload_to_request(2, &json!({"prompt":"abc", "cache_prompt":false}));
        assert!(!fresh.prefill_only && fresh.skip_kv_reuse);
        let healed = completion_payload_to_request(
            3,
            &json!({
                "prompt": "abc", "grammar": r#"root ::= "\u0020\u0161\U0001F600" [^\x00]*"#
            }),
        );
        assert_eq!(healed.grammar.kind, GrammarKind::TokenHealPrefix);
        assert_eq!(healed.grammar.payload.as_deref(), Some(" š😀"));
    }

    #[test]
    fn parses_gbnf_token_healing_prefix_grammar_including_utf8_and_emoji() {
        let prefix = parse_gbnf_prefix_grammar(r#"root ::= "\u0020\u0161\U0001F600" [^\x00]*"#);
        assert_eq!(prefix.as_deref(), Some(" š😀"));
        assert_eq!(parse_gbnf_prefix_grammar("start: \"yes\" | \"no\""), None);
    }

    #[test]
    fn chat_payload_parses_max_completion_tokens_array_content_and_sampling_fields() {
        let chat = chat_payload_to_request(
            1,
            &json!({
                "model": "qwen4-35b-a3b",
                "max_tokens": 512,
                "max_completion_tokens": 256,
                "repeat_penalty": 1.15,
                "repeat_last_n": 96,
                "seed": 42,
                "messages": [
                    {
                        "role": "user",
                        "content": [
                            {"type": "text", "text": "Hello "},
                            {"type": "image_url", "image_url": {"url": "data:image/png;base64,AA=="}},
                            {"type": "text", "text": "world"}
                        ]
                    }
                ]
            }),
        )
        .unwrap();
        assert_eq!(chat.max_answer_tokens, 256);
        assert_eq!(chat.max_total_tokens, Some(256));
        assert_eq!(chat.messages.len(), 1);
        assert_eq!(chat.messages[0].content, "Hello world");
        assert!((chat.sampling.repeat_penalty - 1.15).abs() < 1e-6);
        assert_eq!(chat.sampling.repeat_last_n, 96);
        assert_eq!(chat.sampling.seed, Some(42));

        let null_completion_fallback = chat_payload_to_request(
            2,
            &json!({
                "model": "qwen4-35b-a3b",
                "max_completion_tokens": null,
                "max_tokens": 32,
                "seed": -1,
                "messages": [{"role": "user", "content": "hi"}]
            }),
        )
        .unwrap();
        assert_eq!(null_completion_fallback.max_answer_tokens, 32);
        assert_eq!(null_completion_fallback.max_total_tokens, Some(32));
        assert_eq!(null_completion_fallback.sampling.repeat_last_n, 64);
        assert_eq!(null_completion_fallback.sampling.seed, None);

        let zero_limit = chat_payload_to_request(
            3,
            &json!({
                "model": "qwen4-35b-a3b",
                "max_completion_tokens": 0,
                "messages": [{"role": "user", "content": "hi"}]
            }),
        )
        .unwrap();
        assert_eq!(zero_limit.max_answer_tokens, 0);
        assert_eq!(zero_limit.max_total_tokens, Some(0));

        assert!(
            chat_payload_to_request(
                4,
                &json!({"model": "m", "max_completion_tokens": -5, "messages": []})
            )
            .is_err()
        );
        assert!(
            chat_payload_to_request(
                5,
                &json!({"model": "m", "max_tokens": "bad", "messages": []})
            )
            .is_err()
        );
        assert!(
            chat_payload_to_request(
                6,
                &json!({"model": "m", "max_completion_tokens": 1.5, "messages": []})
            )
            .is_err()
        );

        let default_chat = chat_payload_to_request(
            7,
            &json!({
                "model": "qwen4-35b-a3b",
                "messages": [{"role": "user", "content": "hi"}]
            }),
        )
        .unwrap();
        assert_eq!(default_chat.max_answer_tokens, 1024);
        assert_eq!(default_chat.max_total_tokens, None);

        let llama = llama_completion_payload_to_request(
            4,
            &json!({"prompt": "abc", "repeat_penalty": 1.2, "repeat_last_n": 32, "seed": 7}),
        );
        assert!((llama.sampling.repeat_penalty - 1.2).abs() < 1e-6);
        assert_eq!(llama.sampling.repeat_last_n, 32);
        assert_eq!(llama.sampling.seed, Some(7));

        let cmpl = completion_payload_to_request(
            5,
            &json!({"prompt": "abc", "repeat_penalty": 1.1, "repeat_last_n": 16, "seed": 99}),
        );
        assert!((cmpl.sampling.repeat_penalty - 1.1).abs() < 1e-6);
        assert_eq!(cmpl.sampling.repeat_last_n, 16);
        assert_eq!(cmpl.sampling.seed, Some(99));

        let legacy_sampling: SamplingParams = serde_json::from_str(
            r#"{"temperature":0.5,"top_p":0.9,"top_k":20,"min_p":0.05,"repeat_penalty":1.1}"#,
        )
        .unwrap();
        assert_eq!(legacy_sampling.repeat_last_n, 64);
        assert_eq!(legacy_sampling.seed, None);
    }

    #[test]
    fn chat_completions_enforce_stops_and_return_400_for_overlong_prompts() {
        struct StopAndErrorHandler;

        impl IpcHandler for StopAndErrorHandler {
            fn backend_id(&self) -> String {
                "stop-handler".into()
            }
            fn loaded_models(&self) -> Vec<String> {
                vec!["m".into()]
            }
            fn submit(
                &self,
                request: InferRequest,
                emit: &mut dyn FnMut(InferEvent),
            ) -> Result<()> {
                if request.prompt.contains("TOO_LONG") {
                    return Err(anyhow!(
                        "prompt exceeds context window (5000 >= 4096 tokens)"
                    ));
                }
                if request.prompt.contains("CTX_EXHAUST") {
                    emit(InferEvent {
                        request_id: request.request_id,
                        kind: InferEventKind::AnswerDelta,
                        text: "one".into(),
                        stats: InferStats::default(),
                        error: None,
                        token_prob: None,
                    });
                    emit(InferEvent {
                        request_id: request.request_id,
                        kind: InferEventKind::Done,
                        text: String::new(),
                        stats: InferStats {
                            prompt_tokens: 15,
                            generated_tokens: 1,
                            answer_tokens: 1,
                            hit_length_limit: true,
                            ..Default::default()
                        },
                        error: None,
                        token_prob: None,
                    });
                    return Ok(());
                }
                for chunk in ["hello ", "ST", "OP ignored"] {
                    emit(InferEvent {
                        request_id: request.request_id,
                        kind: InferEventKind::AnswerDelta,
                        text: chunk.into(),
                        stats: InferStats::default(),
                        error: None,
                        token_prob: None,
                    });
                }
                emit(InferEvent {
                    request_id: request.request_id,
                    kind: InferEventKind::Stats,
                    text: String::new(),
                    stats: InferStats {
                        prompt_tokens: 11,
                        cached_tokens: 3,
                        generated_tokens: 4,
                        answer_tokens: 4,
                        ..Default::default()
                    },
                    error: None,
                    token_prob: None,
                });
                Err(anyhow!("request {} aborted", request.request_id))
            }
            fn embed(&self, _model: &str, _inputs: &[String]) -> Result<Vec<Vec<f32>>> {
                Ok(Vec::new())
            }
            fn abort(&self, _request_id: u64) -> bool {
                true
            }
            fn residency(&self) -> ResidencySnapshot {
                ResidencySnapshot {
                    total_budget_bytes: 1024,
                    used_bytes: 0,
                    borrowed_media_bytes: 0,
                    active_slots: 0,
                    residents: Vec::new(),
                }
            }
            fn request_shutdown(&self) {}
        }

        let shutdown = Arc::new(AtomicBool::new(false));
        let token = crate::auth::generate_bearer_token();
        let mut handle = LoopbackHttpServer::bind_localhost(
            0,
            token.clone(),
            Arc::clone(&shutdown),
            Arc::new(StopAndErrorHandler),
        )
        .unwrap();
        let addr = handle.addr();

        let send = |path: &str, body: &str| -> String {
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

        let non_stream = send(
            "/v1/chat/completions",
            r#"{"model":"m","stop":["STOP"],"messages":[{"role":"user","content":"go"}]}"#,
        );
        assert!(non_stream.starts_with("HTTP/1.1 200"));
        let body: Value =
            serde_json::from_str(non_stream.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["choices"][0]["message"]["content"], "hello ");
        assert_eq!(body["choices"][0]["finish_reason"], "stop");
        assert_eq!(body["usage"]["prompt_tokens"], 11);
        assert_eq!(body["usage"]["completion_tokens"], 4);
        assert_eq!(body["usage"]["total_tokens"], 15);
        assert_eq!(body["usage"]["prompt_tokens_details"]["cached_tokens"], 3);

        let stream_resp = send(
            "/v1/chat/completions",
            r#"{"model":"m","stream":true,"stop":["STOP"],"messages":[{"role":"user","content":"go"}]}"#,
        );
        assert!(stream_resp.starts_with("HTTP/1.1 200 OK"));
        let mut combined = String::new();
        let mut last_usage: Option<Value> = None;
        for line in stream_resp.lines() {
            if let Some(data) = line.strip_prefix("data: ")
                && data != "[DONE]"
                && let Ok(val) = serde_json::from_str::<Value>(data)
            {
                if let Some(delta) = val["choices"][0]["delta"]["content"].as_str() {
                    combined.push_str(delta);
                }
                if val.get("usage").is_some_and(Value::is_object) {
                    last_usage = Some(val["usage"].clone());
                }
            }
        }
        assert_eq!(combined, "hello ");
        let usage = last_usage.expect("streaming stop must still emit usage");
        assert_eq!(usage["prompt_tokens"], 11);
        assert_eq!(usage["completion_tokens"], 4);
        assert_eq!(usage["total_tokens"], 15);

        let cmpl_len = send(
            "/v1/completions",
            r#"{"model":"m","prompt":"CTX_EXHAUST","max_tokens":8}"#,
        );
        assert!(cmpl_len.starts_with("HTTP/1.1 200"));
        let cmpl_len_body: Value =
            serde_json::from_str(cmpl_len.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(cmpl_len_body["choices"][0]["finish_reason"], "length");

        let cmpl_len_stream = send(
            "/v1/completions",
            r#"{"model":"m","prompt":"CTX_EXHAUST","max_tokens":8,"stream":true}"#,
        );
        assert!(cmpl_len_stream.starts_with("HTTP/1.1 200 OK"));
        assert!(cmpl_len_stream.contains(r#""finish_reason":"length""#));

        let llama_len = send(
            "/completion",
            r#"{"model":"m","prompt":"CTX_EXHAUST","n_predict":8,"stream":false}"#,
        );
        assert!(llama_len.starts_with("HTTP/1.1 200"));
        let llama_len_body: Value =
            serde_json::from_str(llama_len.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(llama_len_body["stop_type"], "limit");
        assert_eq!(llama_len_body["stopped_limit"], true);

        let llama_len_stream = send(
            "/completion",
            r#"{"model":"m","prompt":"CTX_EXHAUST","n_predict":8,"stream":true}"#,
        );
        assert!(llama_len_stream.starts_with("HTTP/1.1 200 OK"));
        assert!(llama_len_stream.contains(r#""stop_type":"limit""#));
        assert!(llama_len_stream.contains(r#""stopped_limit":true"#));

        let bad_limit = send(
            "/v1/chat/completions",
            r#"{"model":"m","max_completion_tokens":-1,"messages":[{"role":"user","content":"go"}]}"#,
        );
        assert!(bad_limit.starts_with("HTTP/1.1 400"));

        let err_non_stream = send(
            "/v1/chat/completions",
            r#"{"model":"m","messages":[{"role":"user","content":"TOO_LONG"}]}"#,
        );
        assert!(err_non_stream.starts_with("HTTP/1.1 400"));

        let err_stream = send(
            "/v1/chat/completions",
            r#"{"model":"m","stream":true,"messages":[{"role":"user","content":"TOO_LONG"}]}"#,
        );
        assert!(err_stream.starts_with("HTTP/1.1 400"));

        handle.stop();
    }
}
