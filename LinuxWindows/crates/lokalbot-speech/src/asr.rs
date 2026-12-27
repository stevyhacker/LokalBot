use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use lokalbot_core::LibraryPaths;
use parking_lot::Mutex;
use sherpa_onnx::{
    OfflineNemoEncDecCtcModelConfig, OfflineQwen3ASRModelConfig, OfflineRecognizer,
    OfflineRecognizerConfig, OfflineSenseVoiceModelConfig, OfflineTransducerModelConfig,
    OfflineWhisperModelConfig,
};

use crate::models::{Family, SpeechModel, model_file};
use crate::tinyasr_engine::TinyAsrEngine;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Decoded {
    pub text: String,
    pub tokens: Vec<String>,
    pub timestamps: Vec<f32>,
    pub words: Vec<lokalbot_core::remote_transcription::TimedWord>,
}

pub fn qwen_language_name(code: &str) -> Option<&'static str> {
    Some(match code {
        "zh" => "Chinese",
        "en" => "English",
        "yue" => "Cantonese",
        "ar" => "Arabic",
        "de" => "German",
        "fr" => "French",
        "es" => "Spanish",
        "pt" => "Portuguese",
        "id" => "Indonesian",
        "it" => "Italian",
        "ko" => "Korean",
        "ru" => "Russian",
        "th" => "Thai",
        "vi" => "Vietnamese",
        "ja" => "Japanese",
        "tr" => "Turkish",
        "hi" => "Hindi",
        "ms" => "Malay",
        "nl" => "Dutch",
        "sv" => "Swedish",
        "da" => "Danish",
        "fi" => "Finnish",
        "pl" => "Polish",
        "cs" => "Czech",
        "fil" => "Filipino",
        "fa" => "Persian",
        "el" => "Greek",
        "hu" => "Hungarian",
        "mk" => "Macedonian",
        "ro" => "Romanian",
        "sr" => "Serbian",
        _ => return None,
    })
}

fn qwen_max_new_tokens(samples: usize) -> i32 {
    let seconds = samples as f64 / 16_000.0;
    ((seconds * 18.0) as i32).clamp(128, 768)
}

fn path(file: impl AsRef<Path>) -> Option<String> {
    Some(file.as_ref().to_string_lossy().into_owned())
}

fn c_safe(value: &str) -> String {
    value.replace('\0', "")
}

enum AsrBackend {
    Sherpa {
        family: Family,
        base: Box<OfflineRecognizerConfig>,
        current: Mutex<(Option<String>, Arc<OfflineRecognizer>)>,
    },
    TinyAsr(Box<TinyAsrEngine>),
}

pub struct Asr {
    model: &'static SpeechModel,
    backend: AsrBackend,
}

impl Asr {
    pub fn load(paths: &LibraryPaths, model: &'static SpeechModel, threads: usize) -> Result<Self> {
        if model.uses_llama_runtime() {
            bail!("{} runs on llama.cpp", model.display_name);
        }
        let family = model
            .family()
            .ok_or_else(|| anyhow!("{} is not a transcription model", model.display_name))?;
        if family == Family::TinyAsr {
            let engine = TinyAsrEngine::load(paths, threads)?;
            return Ok(Self {
                model,
                backend: AsrBackend::TinyAsr(Box::new(engine)),
            });
        }
        let file = |name: &str| path(model_file(paths, model, name));
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.num_threads = threads.clamp(1, 64) as i32;
        config.model_config.provider = Some("cpu".into());
        match family {
            Family::Qwen3Asr => {
                config.model_config.qwen3_asr = OfflineQwen3ASRModelConfig {
                    conv_frontend: file("conv_frontend.onnx"),
                    encoder: file("encoder.int8.onnx"),
                    decoder: file("decoder.int8.onnx"),
                    tokenizer: path(model_file(paths, model, "tokenizer")),
                    max_total_len: 1024,
                    max_new_tokens: 512,
                    ..Default::default()
                };
                config.model_config.tokens = Some(String::new());
            }
            Family::NemoTransducer => {
                config.model_config.transducer = OfflineTransducerModelConfig {
                    encoder: file("encoder.int8.onnx"),
                    decoder: file("decoder.int8.onnx"),
                    joiner: file("joiner.int8.onnx"),
                };
                config.model_config.tokens = file("tokens.txt");
                config.model_config.model_type = Some("nemo_transducer".into());
                config.decoding_method = Some("greedy_search".into());
            }
            Family::SenseVoice => {
                config.model_config.sense_voice = OfflineSenseVoiceModelConfig {
                    model: file("model.int8.onnx"),
                    language: Some("auto".into()),
                    use_itn: true,
                };
                config.model_config.tokens = file("tokens.txt");
            }
            Family::Whisper => {
                config.model_config.whisper = OfflineWhisperModelConfig {
                    encoder: file("turbo-encoder.int8.onnx"),
                    decoder: file("turbo-decoder.int8.onnx"),
                    language: Some(String::new()),
                    task: Some("transcribe".into()),
                    tail_paddings: -1,
                    ..Default::default()
                };
                config.model_config.tokens = file("turbo-tokens.txt");
            }
            Family::NemoCtc => {
                config.model_config.nemo_ctc = OfflineNemoEncDecCtcModelConfig {
                    model: file("model.int8.onnx"),
                };
                config.model_config.tokens = file("tokens.txt");
                config.model_config.model_type = Some("nemo_ctc".into());
            }
            Family::TinyAsr => unreachable!(),
        }
        let recognizer = create(&config, model)?;
        Ok(Self {
            model,
            backend: AsrBackend::Sherpa {
                family,
                base: Box::new(config),
                current: Mutex::new((None, Arc::new(recognizer))),
            },
        })
    }

    pub fn detect_language(&self, samples: &[f32]) -> Result<Option<String>> {
        match &self.backend {
            AsrBackend::TinyAsr(engine) => engine.detect_language(samples),
            AsrBackend::Sherpa { .. } => Ok(None),
        }
    }

    fn sherpa_recognizer(
        &self,
        family: Family,
        base: &OfflineRecognizerConfig,
        current: &Mutex<(Option<String>, Arc<OfflineRecognizer>)>,
        language: Option<&str>,
    ) -> Result<Arc<OfflineRecognizer>> {
        let fixed_language = match family {
            Family::SenseVoice => language
                .filter(|l| self.model.supports_language(l))
                .map(str::to_string),
            Family::Whisper => language.map(str::to_string),
            Family::Qwen3Asr | Family::NemoTransducer | Family::NemoCtc | Family::TinyAsr => None,
        };
        let mut slot = current.lock();
        if slot.0 == fixed_language {
            return Ok(Arc::clone(&slot.1));
        }
        let mut config = base.clone();
        let wanted = fixed_language.clone().unwrap_or_default();
        match family {
            Family::SenseVoice => {
                config.model_config.sense_voice.language = Some(if wanted.is_empty() {
                    "auto".into()
                } else {
                    wanted
                });
            }
            Family::Whisper => config.model_config.whisper.language = Some(wanted),
            _ => {}
        }
        let recognizer = Arc::new(create(&config, self.model)?);
        *slot = (fixed_language, Arc::clone(&recognizer));
        Ok(recognizer)
    }

    pub fn decode(
        &self,
        samples: &[f32],
        language: Option<&str>,
        hotwords: &[String],
    ) -> Result<Decoded> {
        if samples.is_empty() {
            return Ok(Decoded::default());
        }
        match &self.backend {
            AsrBackend::TinyAsr(engine) => engine.decode(samples, language, hotwords),
            AsrBackend::Sherpa {
                family,
                base,
                current,
            } => {
                let decoded =
                    self.decode_sherpa(*family, base, current, samples, language, hotwords)?;
                if *family != Family::NemoTransducer {
                    return Ok(decoded);
                }
                let duration = samples.len() as f32 / 16_000.0;
                let last = decoded.timestamps.last().copied().unwrap_or(0.0);
                if duration <= 2.0 || last + 1.5 >= duration {
                    return Ok(decoded);
                }
                const LEAD: usize = 4_800;
                let mut padded = vec![0.0f32; LEAD];
                padded.extend_from_slice(samples);
                let mut retry =
                    self.decode_sherpa(*family, base, current, &padded, language, hotwords)?;
                if retry.text.trim().chars().count() <= decoded.text.trim().chars().count() {
                    return Ok(decoded);
                }
                let lead = LEAD as f32 / 16_000.0;
                for stamp in &mut retry.timestamps {
                    *stamp = (*stamp - lead).max(0.0);
                }
                log::debug!(
                    "speech: transducer retry recovered {:?} (was {:?})",
                    retry.text,
                    decoded.text
                );
                Ok(retry)
            }
        }
    }

    fn decode_sherpa(
        &self,
        family: Family,
        base: &OfflineRecognizerConfig,
        current: &Mutex<(Option<String>, Arc<OfflineRecognizer>)>,
        samples: &[f32],
        language: Option<&str>,
        hotwords: &[String],
    ) -> Result<Decoded> {
        let recognizer = self.sherpa_recognizer(family, base, current, language)?;
        let stream = recognizer.create_stream();
        if family == Family::Qwen3Asr {
            stream.set_option(
                "max_new_tokens",
                &qwen_max_new_tokens(samples.len()).to_string(),
            );
            if let Some(name) = language.and_then(qwen_language_name) {
                stream.set_option("language", name);
            }
            if !hotwords.is_empty() {
                let list = hotwords
                    .iter()
                    .map(|h| c_safe(h).replace(',', " "))
                    .collect::<Vec<_>>()
                    .join(",");
                stream.set_option("hotwords", &list);
            }
        }
        let minimum = 1_600;
        if samples.len() < minimum {
            let mut padded = samples.to_vec();
            padded.resize(minimum, 0.0);
            stream.accept_waveform(16_000, &padded);
        } else {
            stream.accept_waveform(16_000, samples);
        }
        recognizer.decode(&stream);
        let result = stream
            .get_result()
            .ok_or_else(|| anyhow!("{} returned no result", self.model.display_name))?;
        Ok(Decoded {
            words: Vec::new(),
            text: result.text,
            tokens: result.tokens,
            timestamps: result.timestamps.unwrap_or_default(),
        })
    }
}

fn create(config: &OfflineRecognizerConfig, model: &SpeechModel) -> Result<OfflineRecognizer> {
    match OfflineRecognizer::create(config) {
        Some(recognizer) => Ok(recognizer),
        None => bail!(
            "Could not load {}. Download it again in Settings → Models.",
            model.display_name
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qwen_settings() {
        assert_eq!(qwen_language_name("de"), Some("German"));
        assert_eq!(qwen_language_name("sr"), Some("Serbian"));
        assert_eq!(qwen_language_name("uk"), None);
        assert_eq!(qwen_max_new_tokens(16_000), 128);
        assert_eq!(qwen_max_new_tokens(16_000 * 15), 270);
        assert_eq!(qwen_max_new_tokens(16_000 * 60), 768);
    }
}
