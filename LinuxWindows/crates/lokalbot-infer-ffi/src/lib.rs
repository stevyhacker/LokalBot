#![allow(clippy::missing_safety_doc)]

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::ptr;

use lokalbot_infer_proto::abi::{LbInferEvent, LbInferRequest};
use lokalbot_infer_proto::{
    ABI_VERSION, GrammarSpec, InferEvent, InferFlags, InferRequest, SamplingParams, ThinkingMode,
};
use parking_lot::Mutex;

pub type LbInferEventCb = Option<unsafe extern "C" fn(*const LbInferEvent, *mut c_void) -> c_int>;

pub struct LbInferClient {
    #[cfg(unix)]
    socket_path: PathBuf,
    #[cfg(unix)]
    bearer_token: String,
    #[cfg(unix)]
    connection: Mutex<Option<lokalbot_infer_ipc::IpcClient<std::os::unix::net::UnixStream>>>,
    #[cfg(not(unix))]
    _lock: Mutex<()>,
}

fn ffi_catch<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(fallback)
}

fn c_str_opt(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    unsafe { CStr::from_ptr(ptr) }
        .to_str()
        .ok()
        .map(ToOwned::to_owned)
}

fn c_bytes_utf8(ptr: *const c_char, len: usize) -> Option<String> {
    if len == 0 {
        return Some(String::new());
    }
    if ptr.is_null() || len > isize::MAX as usize {
        return None;
    }
    let slice = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
    std::str::from_utf8(slice).ok().map(ToOwned::to_owned)
}

fn emit_c_event(event: &InferEvent, cb: LbInferEventCb, user_data: *mut c_void) -> bool {
    let Some(callback) = cb else {
        return true;
    };
    let text_bytes = if let Some(err) = &event.error {
        err.as_bytes()
    } else {
        event.text.as_bytes()
    };
    let text_ptr = if text_bytes.is_empty() {
        ptr::null()
    } else {
        text_bytes.as_ptr() as *const c_char
    };
    let c_event = LbInferEvent {
        event_kind: LbInferEvent::kind_code(event.kind),
        text_utf8: text_ptr,
        text_len: text_bytes.len(),
        first_word_confidence: event.stats.first_word_confidence,
        prompt_tokens: event.stats.prompt_tokens,
        cached_tokens: event.stats.cached_tokens,
        generated_tokens: event.stats.generated_tokens,
        draft_accepted: event.stats.draft_accepted,
        draft_proposed: event.stats.draft_proposed,
        ttft_ms: event.stats.ttft_ms,
        decode_tps: event.stats.decode_tps,
    };
    unsafe { callback(&c_event, user_data) == 0 }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_infer_client_connect(
    socket_path: *const c_char,
    bearer_token: *const c_char,
) -> *mut LbInferClient {
    ffi_catch(ptr::null_mut(), || {
        let Some(path_str) = c_str_opt(socket_path) else {
            return ptr::null_mut();
        };
        let Some(token) = c_str_opt(bearer_token) else {
            return ptr::null_mut();
        };
        let path = PathBuf::from(path_str);
        #[cfg(unix)]
        {
            let Ok(conn) = lokalbot_infer_ipc::IpcClient::connect_unix(&path, &token) else {
                return ptr::null_mut();
            };
            Box::into_raw(Box::new(LbInferClient {
                socket_path: path,
                bearer_token: token,
                connection: Mutex::new(Some(conn)),
            }))
        }
        #[cfg(not(unix))]
        {
            let _ = (path, token);
            ptr::null_mut()
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_infer_client_free(client: *mut LbInferClient) {
    ffi_catch((), || {
        if !client.is_null() {
            unsafe { drop(Box::from_raw(client)) };
        }
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_infer_submit(
    client: *mut LbInferClient,
    req: *const LbInferRequest,
    cb: LbInferEventCb,
    user_data: *mut c_void,
) -> u64 {
    ffi_catch(0, || {
        if client.is_null() || req.is_null() {
            return 0;
        }
        let client_ref = unsafe { &*client };
        let raw = unsafe { &*req };
        if raw.abi_version != ABI_VERSION {
            return 0;
        }
        let Some(model_path) = c_str_opt(raw.model_path) else {
            return 0;
        };
        let Some(prompt) = c_bytes_utf8(raw.prompt_utf8, raw.prompt_len) else {
            return 0;
        };
        let request_id = lokalbot_infer_ipc::next_unique_request_id();
        let model_id = PathBuf::from(&model_path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| model_path.clone());
        let infer_req = InferRequest {
            request_id,
            role: raw.role.into(),
            priority: raw.priority.into(),
            model_id,
            model_path,
            projector_path: c_str_opt(raw.projector_path),
            prompt,
            messages: Vec::new(),
            conversation_id: None,
            shared_prefix_key: c_str_opt(raw.shared_prefix_key),
            shared_prefix_bytes: raw.shared_prefix_bytes,
            grammar: GrammarSpec {
                kind: raw.grammar_kind.into(),
                payload: c_str_opt(raw.grammar_payload),
            },
            max_answer_tokens: raw.max_answer_tokens.max(1) as u32,
            thinking_mode: ThinkingMode::from_c_budget(raw.max_thinking_tokens),
            sampling: SamplingParams {
                temperature: raw.temperature,
                top_p: raw.top_p,
                top_k: raw.top_k,
                min_p: raw.min_p,
                repeat_penalty: 1.0,
                ..Default::default()
            },
            flags: InferFlags(raw.flags),
            ..Default::default()
        };
        #[cfg(unix)]
        {
            let checked_out = client_ref.connection.lock().take();
            let mut conn = match checked_out {
                Some(existing) => existing,
                None => {
                    let Ok(fresh) = lokalbot_infer_ipc::IpcClient::connect_unix(
                        &client_ref.socket_path,
                        &client_ref.bearer_token,
                    ) else {
                        return 0;
                    };
                    fresh
                }
            };
            let result = conn.submit_stream(infer_req, |event| emit_c_event(event, cb, user_data));
            if result.is_err() {
                drop(conn);
                return 0;
            }
            let surplus = {
                let mut slot = client_ref.connection.lock();
                if slot.is_none() {
                    *slot = Some(conn);
                    None
                } else {
                    Some(conn)
                }
            };
            drop(surplus);
            request_id
        }
        #[cfg(not(unix))]
        {
            let _ = (client_ref, infer_req, cb, user_data, emit_c_event);
            0
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_infer_abort(client: *mut LbInferClient, request_id: u64) {
    ffi_catch((), || {
        if client.is_null() {
            return;
        }
        let client_ref = unsafe { &*client };
        #[cfg(unix)]
        {
            if let Ok(mut aux) = lokalbot_infer_ipc::IpcClient::connect_unix(
                &client_ref.socket_path,
                &client_ref.bearer_token,
            ) {
                let _ = aux.abort(request_id);
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (client_ref, request_id);
        }
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_infer_residency_snapshot(
    client: *mut LbInferClient,
    json_out: *mut *mut c_char,
) -> c_int {
    ffi_catch(-5, || {
        if client.is_null() || json_out.is_null() {
            return -1;
        }
        let client_ref = unsafe { &*client };
        #[cfg(unix)]
        {
            let Ok(mut aux) = lokalbot_infer_ipc::IpcClient::connect_unix(
                &client_ref.socket_path,
                &client_ref.bearer_token,
            ) else {
                return -2;
            };
            let Ok(snapshot) = aux.residency() else {
                return -2;
            };
            let Ok(json) = serde_json::to_string(&snapshot) else {
                return -3;
            };
            let Ok(c_str) = CString::new(json) else {
                return -4;
            };
            unsafe { *json_out = c_str.into_raw() };
            0
        }
        #[cfg(not(unix))]
        {
            let _ = (client_ref, CString::new(""));
            -1
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lb_infer_string_free(s: *mut c_char) {
    ffi_catch((), || {
        if !s.is_null() {
            unsafe { drop(CString::from_raw(s)) };
        }
    });
}

#[cfg(test)]
mod common_tests {
    use super::*;

    #[test]
    fn c_bytes_utf8_validates_null_and_isize_max_bounds() {
        assert_eq!(c_bytes_utf8(ptr::null(), 0).as_deref(), Some(""));
        assert!(c_bytes_utf8(ptr::null(), 1).is_none());
        let sample = b"hello";
        assert_eq!(
            c_bytes_utf8(sample.as_ptr() as *const c_char, sample.len()).as_deref(),
            Some("hello")
        );
        assert!(
            c_bytes_utf8(sample.as_ptr() as *const c_char, (isize::MAX as usize) + 1).is_none()
        );
        assert!(c_bytes_utf8(sample.as_ptr() as *const c_char, usize::MAX).is_none());
    }

    #[test]
    fn ffi_catch_returns_fallback_when_body_panics() {
        let value = ffi_catch(42u64, || panic!("simulated panic across FFI"));
        assert_eq!(value, 42);
        let ok = ffi_catch(42u64, || 7);
        assert_eq!(ok, 7);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::Arc;

    use super::*;
    use lokalbot_infer_core::MemoryPlatform;
    use lokalbot_infer_ggml::{GgmlBackend, HardwareProfile, InMemoryGgmlExecutor};
    use lokalbot_infer_proto::abi::{LbInferGrammarKind, LbInferPriority, LbInferRole};
    use lokalbot_inferd::{DaemonConfig, RunningDaemon, UnifiedEngine};

    struct Collected {
        client: *mut LbInferClient,
        chunks: Vec<String>,
        done_seen: bool,
        residency_checked_in_cb: bool,
    }

    unsafe extern "C" fn test_cb(event: *const LbInferEvent, user_data: *mut c_void) -> c_int {
        let ev = unsafe { &*event };
        let state = unsafe { &mut *(user_data as *mut Collected) };
        if !state.residency_checked_in_cb && !state.client.is_null() {
            let mut json_ptr: *mut c_char = ptr::null_mut();
            let rc = unsafe { lb_infer_residency_snapshot(state.client, &mut json_ptr) };
            assert_eq!(rc, 0);
            assert!(!json_ptr.is_null());
            unsafe { lb_infer_string_free(json_ptr) };
            state.residency_checked_in_cb = true;
        }
        if !ev.text_utf8.is_null() && ev.text_len > 0 {
            let bytes =
                unsafe { std::slice::from_raw_parts(ev.text_utf8 as *const u8, ev.text_len) };
            state
                .chunks
                .push(String::from_utf8_lossy(bytes).into_owned());
        }
        if ev.event_kind == 3 {
            state.done_seen = true;
        }
        0
    }

    #[test]
    fn c_abi_client_connects_submits_streams_and_reads_residency() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("ffi.sock");
        let marker = dir.path().join("ffi.pid.json");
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
                marker_path: marker,
                http_port: None,
                owner_pid: std::process::id(),
                authentication_token: None,
            },
            shutdown,
            engine,
        )
        .unwrap();

        let c_sock = CString::new(sock.to_string_lossy().as_bytes()).unwrap();
        let c_tok = CString::new(daemon.token().as_bytes()).unwrap();
        let client = unsafe { lb_infer_client_connect(c_sock.as_ptr(), c_tok.as_ptr()) };
        assert!(!client.is_null());

        let c_model = CString::new("/models/qwen4-35b-a3b.gguf").unwrap();
        let prompt = "Summarize the Q3 roadmap";
        let req = LbInferRequest {
            abi_version: ABI_VERSION,
            role: LbInferRole::Think,
            priority: LbInferPriority::Interactive,
            model_path: c_model.as_ptr(),
            projector_path: ptr::null(),
            prompt_utf8: prompt.as_ptr() as *const c_char,
            prompt_len: prompt.len(),
            shared_prefix_key: ptr::null(),
            shared_prefix_bytes: 0,
            grammar_kind: LbInferGrammarKind::None,
            grammar_payload: ptr::null(),
            max_answer_tokens: 16,
            max_thinking_tokens: 0,
            temperature: 0.0,
            top_p: 0.95,
            top_k: 40,
            min_p: 0.05,
            flags: 0,
        };
        let mut collected = Collected {
            client,
            chunks: Vec::new(),
            done_seen: false,
            residency_checked_in_cb: false,
        };
        let id = unsafe {
            lb_infer_submit(
                client,
                &req,
                Some(test_cb),
                &mut collected as *mut Collected as *mut c_void,
            )
        };
        assert_ne!(id, 0);
        assert!(collected.done_seen);
        assert!(collected.residency_checked_in_cb);
        assert!(!collected.chunks.is_empty());

        let client2 = unsafe { lb_infer_client_connect(c_sock.as_ptr(), c_tok.as_ptr()) };
        assert!(!client2.is_null());
        let mut collected2 = Collected {
            client: client2,
            chunks: Vec::new(),
            done_seen: false,
            residency_checked_in_cb: false,
        };
        let id2 = unsafe {
            lb_infer_submit(
                client2,
                &req,
                Some(test_cb),
                &mut collected2 as *mut Collected as *mut c_void,
            )
        };
        assert_ne!(id2, 0);
        assert_ne!(id2, id);
        unsafe { lb_infer_client_free(client2) };

        let mut json_ptr: *mut c_char = ptr::null_mut();
        let rc = unsafe { lb_infer_residency_snapshot(client, &mut json_ptr) };
        assert_eq!(rc, 0);
        assert!(!json_ptr.is_null());
        let json = unsafe { CStr::from_ptr(json_ptr) }
            .to_str()
            .unwrap()
            .to_string();
        assert!(json.contains("total_budget_bytes"));
        unsafe { lb_infer_string_free(json_ptr) };
        unsafe { lb_infer_abort(client, id) };
        unsafe { lb_infer_client_free(client) };
        daemon.stop();
    }

    struct ReentrantState {
        client: *mut LbInferClient,
        nested_req: LbInferRequest,
        nested_id: u64,
        outer_done: bool,
    }

    unsafe extern "C" fn nested_cb(_event: *const LbInferEvent, _user_data: *mut c_void) -> c_int {
        0
    }

    unsafe extern "C" fn reentrant_cb(event: *const LbInferEvent, user_data: *mut c_void) -> c_int {
        let ev = unsafe { &*event };
        let state = unsafe { &mut *(user_data as *mut ReentrantState) };
        if state.nested_id == 0 {
            state.nested_id = unsafe {
                lb_infer_submit(
                    state.client,
                    &state.nested_req,
                    Some(nested_cb),
                    ptr::null_mut(),
                )
            };
        }
        if ev.event_kind == 3 {
            state.outer_done = true;
        }
        0
    }

    #[test]
    fn callback_runs_outside_connection_lock_and_rejects_oversized_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("reentrant.sock");
        let marker = dir.path().join("reentrant.pid.json");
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
                marker_path: marker,
                http_port: None,
                owner_pid: std::process::id(),
                authentication_token: None,
            },
            shutdown,
            engine,
        )
        .unwrap();

        let c_sock = CString::new(sock.to_string_lossy().as_bytes()).unwrap();
        let c_tok = CString::new(daemon.token().as_bytes()).unwrap();
        let client = unsafe { lb_infer_client_connect(c_sock.as_ptr(), c_tok.as_ptr()) };
        assert!(!client.is_null());

        let c_model = CString::new("/models/qwen4-35b-a3b.gguf").unwrap();
        let prompt = "Outer request";
        let nested_prompt = "Inner request";
        let base_req = |text: &str| LbInferRequest {
            abi_version: ABI_VERSION,
            role: LbInferRole::Think,
            priority: LbInferPriority::Interactive,
            model_path: c_model.as_ptr(),
            projector_path: ptr::null(),
            prompt_utf8: text.as_ptr() as *const c_char,
            prompt_len: text.len(),
            shared_prefix_key: ptr::null(),
            shared_prefix_bytes: 0,
            grammar_kind: LbInferGrammarKind::None,
            grammar_payload: ptr::null(),
            max_answer_tokens: 8,
            max_thinking_tokens: 0,
            temperature: 0.0,
            top_p: 0.95,
            top_k: 40,
            min_p: 0.05,
            flags: 0,
        };

        let mut bad_req = base_req(prompt);
        bad_req.prompt_len = (isize::MAX as usize) + 1;
        assert_eq!(
            unsafe { lb_infer_submit(client, &bad_req, Some(nested_cb), ptr::null_mut()) },
            0
        );

        let outer_req = base_req(prompt);
        let mut state = ReentrantState {
            client,
            nested_req: base_req(nested_prompt),
            nested_id: 0,
            outer_done: false,
        };
        let outer_id = unsafe {
            lb_infer_submit(
                client,
                &outer_req,
                Some(reentrant_cb),
                &mut state as *mut ReentrantState as *mut c_void,
            )
        };
        assert_ne!(outer_id, 0);
        assert_ne!(state.nested_id, 0);
        assert_ne!(state.nested_id, outer_id);
        assert!(state.outer_done);

        unsafe { lb_infer_client_free(client) };
        daemon.stop();
    }
}
