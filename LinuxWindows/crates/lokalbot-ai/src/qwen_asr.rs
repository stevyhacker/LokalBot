use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use anyhow::{Result, anyhow};
use base64::Engine as _;
use serde_json::{Value, json};

use crate::error::{AiError, check_cancelled};
use crate::http;
use crate::runtime::{LlamaBackend, RuntimeManager};

pub const MEDIA_MARKER: &str = "<__media__>";
pub const MAX_CONCURRENT_GPU: usize = 3;
pub const MAX_CONCURRENT_CPU: usize = 1;
pub const GPU_CONTEXT_TOKENS: u32 = 6_144;
pub const CPU_CONTEXT_TOKENS: u32 = 2_048;
pub const PER_SLOT_CONTEXT_TOKENS: usize = 2_048;
pub const MAX_WINDOW_AUDIO_TOKENS: usize = 512;
pub const PROMPT_TEMPLATE_OVERHEAD_TOKENS: usize = 64;
pub const MAX_WINDOW_OUTPUT_TOKENS: usize = 768;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(600);

pub fn max_concurrent(backend: LlamaBackend) -> usize {
    if backend.is_gpu() {
        MAX_CONCURRENT_GPU
    } else {
        MAX_CONCURRENT_CPU
    }
}

pub fn normalized_context(context: Option<&str>) -> Option<String> {
    let joined = context?.split_whitespace().collect::<Vec<_>>().join(" ");
    (!joined.is_empty()).then_some(joined)
}

pub fn bounded_context(context: Option<&str>, max_tokens: usize) -> Option<String> {
    let normalized = normalized_context(context)?;
    let limit = PER_SLOT_CONTEXT_TOKENS
        .saturating_sub(MAX_WINDOW_AUDIO_TOKENS)
        .saturating_sub(max_tokens)
        .saturating_sub(PROMPT_TEMPLATE_OVERHEAD_TOKENS);
    if limit == 0 {
        return None;
    }
    if normalized.len() <= limit {
        return Some(normalized);
    }
    let mut end = 0;
    for (index, ch) in normalized.char_indices() {
        let next = index + ch.len_utf8();
        if next > limit {
            break;
        }
        end = next;
    }
    let mut prefix = &normalized[..end];
    if let Some(boundary) = prefix.rfind(|c: char| c == ',' || c == '\n' || c.is_whitespace())
        && boundary >= limit / 2
    {
        prefix = &prefix[..boundary];
    }
    let trimmed = prefix.trim_matches(|c: char| c.is_whitespace() || c == ',' || c == ';');
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

pub fn prompt(language: Option<&str>, context: Option<&str>, max_tokens: usize) -> String {
    let vocabulary = bounded_context(context, max_tokens).unwrap_or_default();
    let prefix = language
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.eq_ignore_ascii_case("auto"))
        .map(|l| format!("language {l}"))
        .unwrap_or_default();
    format!(
        "<|im_start|>system\n{vocabulary}<|im_end|>\n<|im_start|>user\n{MEDIA_MARKER}<|im_end|>\n<|im_start|>assistant\n{prefix}<asr_text>"
    )
}

pub fn max_tokens(sample_count: usize, sample_rate: u32) -> usize {
    if sample_rate == 0 {
        return 128;
    }
    let seconds = sample_count as f64 / f64::from(sample_rate);
    ((seconds * 18.0) as usize).clamp(128, MAX_WINDOW_OUTPUT_TOKENS)
}

pub fn float_wav(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let bytes = (samples.len() * 4) as u32;
    let mut data = Vec::with_capacity(44 + samples.len() * 4);
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&(36 + bytes).to_le_bytes());
    data.extend_from_slice(b"WAVEfmt ");
    data.extend_from_slice(&16u32.to_le_bytes());
    data.extend_from_slice(&3u16.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&sample_rate.to_le_bytes());
    data.extend_from_slice(&(sample_rate * 4).to_le_bytes());
    data.extend_from_slice(&4u16.to_le_bytes());
    data.extend_from_slice(&32u16.to_le_bytes());
    data.extend_from_slice(b"data");
    data.extend_from_slice(&bytes.to_le_bytes());
    for sample in samples {
        data.extend_from_slice(&sample.to_le_bytes());
    }
    data
}

pub fn request_body(
    samples: &[f32],
    sample_rate: u32,
    language: Option<&str>,
    context: Option<&str>,
    max_tokens: usize,
) -> Value {
    let wav = float_wav(samples, sample_rate);
    let encoded = base64::engine::general_purpose::STANDARD.encode(wav);
    json!({
        "prompt": {
            "prompt_string": prompt(language, context, max_tokens),
            "multimodal_data": [encoded],
        },
        "n_predict": max_tokens,
        "temperature": 0,
        "top_k": 1,
        "samplers": ["top_k"],
        "repeat_penalty": 1.0,
        "cache_prompt": false,
        "stream": false,
    })
}

pub fn transcript_from_completion(body: &[u8]) -> Result<String> {
    let value: Value = serde_json::from_slice(body)
        .map_err(|_| AiError::BadResponse("the Qwen3-ASR server returned invalid JSON".into()))?;
    let content = value
        .get("content")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            AiError::BadResponse("the Qwen3-ASR server response had no content".into())
        })?;
    let text = match content.rsplit_once("<asr_text>") {
        Some((_, after)) => after,
        None => content,
    };
    Ok(text.trim().to_string())
}

pub struct QwenAsrClient {
    runtime: RuntimeManager,
    model_id: String,
    model_path: PathBuf,
    projector_path: PathBuf,
}

impl QwenAsrClient {
    pub fn new(
        runtime: RuntimeManager,
        model_id: String,
        model_path: PathBuf,
        projector_path: PathBuf,
    ) -> Self {
        Self {
            runtime,
            model_id,
            model_path,
            projector_path,
        }
    }

    pub fn prepare(&self) -> Result<LlamaBackend> {
        let lease =
            self.runtime
                .qwen_asr_server(&self.model_id, &self.model_path, &self.projector_path)?;
        Ok(lease.backend())
    }

    pub fn transcribe(
        &self,
        samples: &[f32],
        sample_rate: u32,
        language: Option<&str>,
        context: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<String> {
        check_cancelled(cancel)?;
        let lease =
            self.runtime
                .qwen_asr_server(&self.model_id, &self.model_path, &self.projector_path)?;
        let result = post_completion(
            &lease.root_url(),
            Some(lease.token()),
            samples,
            sample_rate,
            language,
            context,
            cancel,
        );
        if matches!(
            result
                .as_ref()
                .err()
                .and_then(|err| err.downcast_ref::<AiError>()),
            Some(AiError::ServerUnreachable(_))
        ) {
            lease.mark_unreachable();
        }
        result
    }
}

pub fn post_completion(
    root_url: &str,
    token: Option<&str>,
    samples: &[f32],
    sample_rate: u32,
    language: Option<&str>,
    context: Option<&str>,
    cancel: &AtomicBool,
) -> Result<String> {
    check_cancelled(cancel)?;
    let root = root_url.trim_end_matches('/');
    let tokens = max_tokens(samples.len(), sample_rate);
    let body = request_body(samples, sample_rate, language, context, tokens);
    let agent = http::agent(root, REQUEST_TIMEOUT);
    let reply = http::post_json(&agent, &format!("{root}/completion"), token, &body)?;
    check_cancelled(cancel)?;
    if !reply.ok() {
        return Err(anyhow!(reply.status_error()));
    }
    transcript_from_completion(&reply.body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::testing::{Reply, StubServer};

    #[test]
    fn prompt_matches_mac_layout() {
        assert_eq!(
            prompt(
                Some("sr"),
                Some("Mila Novak, Orion"),
                MAX_WINDOW_OUTPUT_TOKENS
            ),
            "<|im_start|>system\nMila Novak, Orion<|im_end|>\n<|im_start|>user\n<__media__><|im_end|>\n<|im_start|>assistant\nlanguage sr<asr_text>"
        );
        assert_eq!(
            prompt(None, None, MAX_WINDOW_OUTPUT_TOKENS),
            "<|im_start|>system\n<|im_end|>\n<|im_start|>user\n<__media__><|im_end|>\n<|im_start|>assistant\n<asr_text>"
        );
        assert_eq!(
            prompt(Some("auto"), Some("   "), MAX_WINDOW_OUTPUT_TOKENS),
            "<|im_start|>system\n<|im_end|>\n<|im_start|>user\n<__media__><|im_end|>\n<|im_start|>assistant\n<asr_text>"
        );
    }

    #[test]
    fn oversized_vocabulary_is_bounded_to_per_slot_context() {
        let terms = (1..=120)
            .map(|n| format!("Đorđe Petrović {n}, Čačak {n}"))
            .collect::<Vec<_>>()
            .join(", ");
        assert!(terms.len() > PER_SLOT_CONTEXT_TOKENS);

        let max_limit = PER_SLOT_CONTEXT_TOKENS
            - MAX_WINDOW_AUDIO_TOKENS
            - MAX_WINDOW_OUTPUT_TOKENS
            - PROMPT_TEMPLATE_OVERHEAD_TOKENS;
        let bounded_max = bounded_context(Some(&terms), MAX_WINDOW_OUTPUT_TOKENS).unwrap();
        assert!(bounded_max.len() <= max_limit);
        assert!(bounded_max.starts_with("Đorđe Petrović 1"));
        assert!(!bounded_max.contains("Đorđe Petrović 120"));

        let short_limit = PER_SLOT_CONTEXT_TOKENS
            - MAX_WINDOW_AUDIO_TOKENS
            - 256
            - PROMPT_TEMPLATE_OVERHEAD_TOKENS;
        let bounded_short = bounded_context(Some(&terms), 256).unwrap();
        assert!(bounded_short.len() <= short_limit);
        assert!(bounded_short.len() > bounded_max.len());
    }

    #[test]
    fn transcript_drops_auto_detected_language_prefix() {
        assert_eq!(
            transcript_from_completion(br#"{"content":" Dobar dan. "}"#).unwrap(),
            "Dobar dan."
        );
        assert_eq!(
            transcript_from_completion(br#"{"content":"language Serbian<asr_text>Dobar dan."}"#)
                .unwrap(),
            "Dobar dan."
        );
        assert!(transcript_from_completion(b"{}").is_err());
    }

    #[test]
    fn completion_request_sends_greedy_float_wav_with_bearer() {
        let server = StubServer::start(|_| {
            Reply::Json(200, json!({"content": "language English<asr_text>Hello."}))
        });
        let cancel = AtomicBool::new(false);
        let text = post_completion(
            &server.url(""),
            Some("secret"),
            &[0.0, 0.5, -0.5],
            16_000,
            Some("en"),
            Some("LokalBot"),
            &cancel,
        )
        .unwrap();
        assert_eq!(text, "Hello.");
        let requests = server.requests();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].path, "/completion");
        let body = requests[0].json();
        assert_eq!(body["n_predict"], 128);
        assert_eq!(body["temperature"], 0);
        assert_eq!(body["top_k"], 1);
        assert_eq!(body["cache_prompt"], false);
        assert_eq!(
            body["prompt"]["prompt_string"],
            prompt(Some("en"), Some("LokalBot"), 128)
        );
        let encoded = body["prompt"]["multimodal_data"][0].as_str().unwrap();
        let wav = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        assert_eq!(wav.len(), 44 + 3 * 4);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 3);
    }

    #[test]
    fn max_tokens_scales_with_duration() {
        assert_eq!(max_tokens(16_000, 16_000), 128);
        assert_eq!(max_tokens(16_000 * 15, 16_000), 270);
        assert_eq!(max_tokens(16_000 * 60, 16_000), 768);
    }
}
