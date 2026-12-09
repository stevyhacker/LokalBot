use std::io::{Read, Write};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use thiserror::Error;

use crate::types::{InferEvent, InferRequest, ResidencySnapshot};

pub const MAX_FRAME_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum FrameError {
    #[error("frame length {0} exceeds maximum {MAX_FRAME_BYTES}")]
    TooLarge(usize),
    #[error("frame length must be non-zero")]
    Empty,
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("serialization error: {0}")]
    Codec(#[from] serde_json::Error),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ClientFrame {
    Hello {
        abi_version: u32,
        bearer_token: String,
    },
    Submit(Box<InferRequest>),
    Abort {
        request_id: u64,
    },
    ResidencyQuery,
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ServerFrame {
    Ready {
        abi_version: u32,
        daemon_pid: u32,
        backend_id: String,
    },
    Ack {
        request_id: u64,
    },
    Event(InferEvent),
    Residency(ResidencySnapshot),
    Error {
        code: u32,
        message: String,
    },
}

pub fn encode_frame<T: Serialize, W: Write>(value: &T, mut writer: W) -> Result<(), FrameError> {
    let payload = serde_json::to_vec(value)?;
    if payload.is_empty() {
        return Err(FrameError::Empty);
    }
    if payload.len() > MAX_FRAME_BYTES {
        return Err(FrameError::TooLarge(payload.len()));
    }
    let len = u32::try_from(payload.len()).map_err(|_| FrameError::TooLarge(payload.len()))?;
    writer.write_all(&len.to_le_bytes())?;
    writer.write_all(&payload)?;
    Ok(())
}

pub fn decode_frame<T: DeserializeOwned, R: Read>(mut reader: R) -> Result<T, FrameError> {
    let mut header = [0u8; 4];
    reader.read_exact(&mut header)?;
    let len = u32::from_le_bytes(header) as usize;
    if len == 0 {
        return Err(FrameError::Empty);
    }
    if len > MAX_FRAME_BYTES {
        return Err(FrameError::TooLarge(len));
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    Ok(serde_json::from_slice(&buf)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        ABI_VERSION, GrammarKind, GrammarSpec, InferEventKind, InferFlags, InferStats, Priority,
        Role, SamplingParams, ThinkingMode,
    };

    #[test]
    fn client_and_server_frames_round_trip() {
        let req = InferRequest {
            request_id: 42,
            role: Role::Think,
            priority: Priority::Interactive,
            model_id: "qwen4-35b-a3b".into(),
            model_path: "/models/qwen4.gguf".into(),
            projector_path: None,
            prompt: "Summarize the meeting.".into(),
            messages: Vec::new(),
            conversation_id: Some("chat-1".into()),
            shared_prefix_key: Some("meeting-99".into()),
            shared_prefix_bytes: 128,
            grammar: GrammarSpec {
                kind: GrammarKind::JsonSchema,
                payload: Some(r#"{"type":"object"}"#.into()),
            },
            max_answer_tokens: 1024,
            thinking_mode: ThinkingMode::BudgetTokens(512),
            sampling: SamplingParams::default(),
            flags: InferFlags(InferFlags::STREAM_THINKING),
            ..Default::default()
        };
        let frame = ClientFrame::Submit(Box::new(req));
        let mut wire = Vec::new();
        encode_frame(&frame, &mut wire).unwrap();
        let decoded: ClientFrame = decode_frame(wire.as_slice()).unwrap();
        assert_eq!(decoded, frame);

        let reply = ServerFrame::Event(InferEvent {
            request_id: 42,
            kind: InferEventKind::AnswerDelta,
            text: "{\"ok\":true}".into(),
            stats: InferStats {
                prompt_tokens: 2048,
                cached_tokens: 1536,
                generated_tokens: 4,
                ..Default::default()
            },
            error: None,
            token_prob: None,
        });
        let mut server_wire = Vec::new();
        encode_frame(&reply, &mut server_wire).unwrap();
        let decoded_reply: ServerFrame = decode_frame(server_wire.as_slice()).unwrap();
        assert_eq!(decoded_reply, reply);

        let hello = ClientFrame::Hello {
            abi_version: ABI_VERSION,
            bearer_token: "token".into(),
        };
        let mut hello_wire = Vec::new();
        encode_frame(&hello, &mut hello_wire).unwrap();
        assert_eq!(
            decode_frame::<ClientFrame, _>(hello_wire.as_slice()).unwrap(),
            hello
        );
    }

    #[test]
    fn oversized_and_empty_frames_are_rejected() {
        let zero = 0u32.to_le_bytes();
        assert!(matches!(
            decode_frame::<ClientFrame, _>(zero.as_slice()),
            Err(FrameError::Empty)
        ));
        let huge = ((MAX_FRAME_BYTES as u32) + 1).to_le_bytes();
        assert!(matches!(
            decode_frame::<ClientFrame, _>(huge.as_slice()),
            Err(FrameError::TooLarge(_))
        ));
    }
}
