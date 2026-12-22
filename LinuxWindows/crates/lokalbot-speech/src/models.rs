use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use lokalbot_core::LibraryPaths;
use serde::{Deserialize, Serialize};

const MARKER: &str = ".lokalbot-installed.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Qwen3Asr,
    NemoTransducer,
    SenseVoice,
    Whisper,
    NemoCtc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelKind {
    Transcription(Family),
    VoiceActivity,
    SpeakerSegmentation,
    SpeakerEmbedding,
    SpeechSynthesis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DownloadInfo {
    pub url: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    pub archive_root: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GgufFile {
    pub file: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QwenAsrTier {
    Accuracy,
    Compact,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LlamaWeights {
    pub repo: &'static str,
    pub revision: &'static str,
    pub model: GgufFile,
    pub projector: GgufFile,
    pub tier: QwenAsrTier,
}

impl LlamaWeights {
    pub const fn total_size(&self) -> u64 {
        self.model.size + self.projector.size
    }

    pub fn url(&self, file: GgufFile) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repo, self.revision, file.file
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelSource {
    Sherpa(DownloadInfo),
    Llama(LlamaWeights),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpeechModel {
    pub id: &'static str,
    pub display_name: &'static str,
    pub kind: ModelKind,
    pub languages: &'static [&'static str],
    pub source: ModelSource,
    pub files: &'static [&'static str],
    pub summary: &'static str,
    pub license: &'static str,
    pub supports_prompt: bool,
    pub legacy: bool,
}

impl SpeechModel {
    pub fn family(&self) -> Option<Family> {
        match self.kind {
            ModelKind::Transcription(family) => Some(family),
            _ => None,
        }
    }

    pub fn is_transcription(&self) -> bool {
        self.family().is_some()
    }

    pub fn supports_language(&self, code: &str) -> bool {
        self.languages.contains(&code)
    }

    pub const fn size_bytes(&self) -> u64 {
        match self.source {
            ModelSource::Sherpa(info) => info.size,
            ModelSource::Llama(weights) => weights.total_size(),
        }
    }

    pub const fn uses_llama_runtime(&self) -> bool {
        matches!(self.source, ModelSource::Llama(_))
    }

    pub const fn llama_weights(&self) -> Option<LlamaWeights> {
        match self.source {
            ModelSource::Llama(weights) => Some(weights),
            ModelSource::Sherpa(_) => None,
        }
    }

    pub const fn max_span_seconds(&self) -> f64 {
        match self.source {
            ModelSource::Llama(weights) => match weights.tier {
                QwenAsrTier::Accuracy => 30.0,
                QwenAsrTier::Compact => 15.0,
            },
            ModelSource::Sherpa(_) => match self.kind {
                ModelKind::Transcription(Family::Qwen3Asr) => 15.0,
                ModelKind::Transcription(
                    Family::NemoTransducer | Family::SenseVoice | Family::NemoCtc,
                ) => 30.0,
                ModelKind::Transcription(Family::Whisper) => 28.0,
                _ => 15.0,
            },
        }
    }
}

const QWEN3_LANGUAGES: &[&str] = &[
    "zh", "en", "yue", "ar", "de", "fr", "es", "pt", "id", "it", "ko", "ru", "th", "vi", "ja",
    "tr", "hi", "ms", "nl", "sv", "da", "fi", "pl", "cs", "fil", "fa", "el", "hu", "mk", "ro",
];
const PARAKEET_V3_LANGUAGES: &[&str] = &[
    "bg", "hr", "cs", "da", "nl", "en", "et", "fi", "fr", "de", "el", "hu", "it", "lv", "lt", "mt",
    "pl", "pt", "ro", "sk", "sl", "es", "sv", "ru", "uk",
];
const SENSE_VOICE_LANGUAGES: &[&str] = &["zh", "en", "ja", "ko", "yue"];
const WHISPER_LANGUAGES: &[&str] = &[
    "en", "de", "es", "fr", "it", "nl", "pt", "pl", "sv", "da", "no", "tr", "ru", "uk", "sr", "zh",
    "yue", "ja", "ko", "ar", "hi", "th", "vi",
];

pub const DEFAULT_TRANSCRIPTION_MODEL: &str = "qwen3-asr-1.7b-lokalbot-v5";
pub const LIGHTWEIGHT_TRANSCRIPTION_MODEL: &str = "qwen3-asr-0.6b-lokalbot-v1";
pub const PREVIOUS_LOKALBOT_ACCURACY_TRANSCRIPTION_MODEL: &str = "qwen3-asr-1.7b-lokalbot-v3";
pub const PREVIOUS_ACCURACY_TRANSCRIPTION_MODEL: &str = "qwen3-asr-1.7b";
pub const PREVIOUS_COMPACT_TRANSCRIPTION_MODEL: &str = "qwen3-asr-0.6b";
pub const VAD_MODEL: &str = "silero-vad";
pub const SEGMENTATION_MODEL: &str = "pyannote-segmentation-3.0";
pub const EMBEDDING_MODEL: &str = "speaker-titanet-small";
pub const KOKORO_MODEL: &str = "kokoro-82m";

static MODELS: [SpeechModel; 14] = [
    SpeechModel {
        id: DEFAULT_TRANSCRIPTION_MODEL,
        display_name: "Qwen3-ASR 1.7B (LokalBot v5)",
        kind: ModelKind::Transcription(Family::Qwen3Asr),
        languages: QWEN3_LANGUAGES,
        source: ModelSource::Llama(LlamaWeights {
            repo: "stevyhacker/Qwen3-ASR-1.7B-LokalBot-GGUF",
            revision: "73b8c5392343f79e59f105742758c9f63ebaf400",
            model: GgufFile {
                file: "Qwen3-ASR-1.7B-LokalBot-v5-Q8_0.gguf",
                size: 2_165_035_232,
                sha256: "d60cf1caa72397bd2b42ef7bd0964d9055937e9a12ce42b6b6a39b7087df0c7f",
            },
            projector: GgufFile {
                file: "mmproj-Qwen3-ASR-1.7B-LokalBot-v5-Q8_0.gguf",
                size: 355_709_376,
                sha256: "208fc3ef813571c87a0ad365931d58af2228f72ce420cd7cb66c0431ac8e0cc6",
            },
            tier: QwenAsrTier::Accuracy,
        }),
        files: &[
            "Qwen3-ASR-1.7B-LokalBot-v5-Q8_0.gguf",
            "mmproj-Qwen3-ASR-1.7B-LokalBot-v5-Q8_0.gguf",
        ],
        summary: "30 languages, 22 Chinese dialects, and South Slavic. Default LokalBot fine-tune on llama.cpp.",
        license: "Apache-2.0",
        supports_prompt: true,
        legacy: false,
    },
    SpeechModel {
        id: LIGHTWEIGHT_TRANSCRIPTION_MODEL,
        display_name: "Qwen3-ASR 0.6B (LokalBot v1)",
        kind: ModelKind::Transcription(Family::Qwen3Asr),
        languages: QWEN3_LANGUAGES,
        source: ModelSource::Llama(LlamaWeights {
            repo: "stevyhacker/Qwen3-ASR-0.6B-LokalBot-GGUF",
            revision: "4f9e435248343b208223ce33fa1a8b0b2f2e6bc6",
            model: GgufFile {
                file: "Qwen3-ASR-0.6B-LokalBot-v1-Q8_0.gguf",
                size: 804_749_344,
                sha256: "c7493d2b337bb351f1c562337e7c9fdfef0195a26d4e91cfae805a6416066c3c",
            },
            projector: GgufFile {
                file: "mmproj-Qwen3-ASR-0.6B-Q8_0.gguf",
                size: 214_392_480,
                sha256: "41a342b5e4c514e968cb756de6cd1b7be39eff43c44c57a2ef5fc6522e36603d",
            },
            tier: QwenAsrTier::Compact,
        }),
        files: &[
            "Qwen3-ASR-0.6B-LokalBot-v1-Q8_0.gguf",
            "mmproj-Qwen3-ASR-0.6B-Q8_0.gguf",
        ],
        summary: "30 languages and 22 Chinese dialects. Compact LokalBot fine-tune on llama.cpp.",
        license: "Apache-2.0",
        supports_prompt: true,
        legacy: false,
    },
    SpeechModel {
        id: "parakeet-v3",
        display_name: "Parakeet TDT 0.6B v3",
        kind: ModelKind::Transcription(Family::NemoTransducer),
        languages: PARAKEET_V3_LANGUAGES,
        source: ModelSource::Sherpa(DownloadInfo {
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8.tar.bz2",
            sha256: "a2bc508667e1016024d4a335627c1f3d866a0b9e70a2279fed299b18e756e3d1",
            size: 488_251_891,
            archive_root: Some("sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8"),
        }),
        files: &[
            "encoder.int8.onnx",
            "decoder.int8.onnx",
            "joiner.int8.onnx",
            "tokens.txt",
        ],
        summary: "Fast, with word timings. 25 European languages, detected automatically.",
        license: "CC-BY-4.0",
        supports_prompt: false,
        legacy: false,
    },
    SpeechModel {
        id: "whisper-large-v3-turbo",
        display_name: "Whisper large-v3 turbo",
        kind: ModelKind::Transcription(Family::Whisper),
        languages: WHISPER_LANGUAGES,
        source: ModelSource::Sherpa(DownloadInfo {
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-whisper-turbo.tar.bz2",
            sha256: WHISPER_TURBO_SHA256,
            size: 563_790_207,
            archive_root: Some("sherpa-onnx-whisper-turbo"),
        }),
        files: &[
            "turbo-encoder.int8.onnx",
            "turbo-decoder.int8.onnx",
            "turbo-tokens.txt",
        ],
        summary: "About 100 languages. Slower on most computers.",
        license: "MIT",
        supports_prompt: false,
        legacy: false,
    },
    SpeechModel {
        id: PREVIOUS_LOKALBOT_ACCURACY_TRANSCRIPTION_MODEL,
        display_name: "Qwen3-ASR 1.7B (LokalBot v3)",
        kind: ModelKind::Transcription(Family::Qwen3Asr),
        languages: QWEN3_LANGUAGES,
        source: ModelSource::Llama(LlamaWeights {
            repo: "stevyhacker/Qwen3-ASR-1.7B-LokalBot-GGUF",
            revision: "33ca434ce773d56914f609cec80e843d085b5645",
            model: GgufFile {
                file: "Qwen3-ASR-1.7B-LokalBot-v3-Q8_0.gguf",
                size: 2_165_035_040,
                sha256: "a3611b68d5065e3984d0cf8a93adaf7cfaf5f4a09b33da8d68914a7ae85aee19",
            },
            projector: GgufFile {
                file: "mmproj-Qwen3-ASR-1.7B-LokalBot-v3-Q8_0.gguf",
                size: 355_709_376,
                sha256: "0eb673620a73c412a0de2bb31a427ac5367f686e14db0922944023e44356c785",
            },
            tier: QwenAsrTier::Accuracy,
        }),
        files: &[
            "Qwen3-ASR-1.7B-LokalBot-v3-Q8_0.gguf",
            "mmproj-Qwen3-ASR-1.7B-LokalBot-v3-Q8_0.gguf",
        ],
        summary: "30 languages and 22 Chinese dialects. Previous LokalBot fine-tune on llama.cpp.",
        license: "Apache-2.0",
        supports_prompt: true,
        legacy: true,
    },
    SpeechModel {
        id: PREVIOUS_ACCURACY_TRANSCRIPTION_MODEL,
        display_name: "Qwen3-ASR 1.7B",
        kind: ModelKind::Transcription(Family::Qwen3Asr),
        languages: QWEN3_LANGUAGES,
        source: ModelSource::Llama(LlamaWeights {
            repo: "ggml-org/Qwen3-ASR-1.7B-GGUF",
            revision: "36a678687ba7d07a74ca70ccb0e36902e005fb80",
            model: GgufFile {
                file: "Qwen3-ASR-1.7B-Q8_0.gguf",
                size: 2_165_034_944,
                sha256: "58e22d0532d4eacaf034cfac17a6fed159f37c41390c710186783be439d1fc57",
            },
            projector: GgufFile {
                file: "mmproj-Qwen3-ASR-1.7B-Q8_0.gguf",
                size: 355_709_344,
                sha256: "46c1d533af3f354ceb37ce855dbceff7da7fa7cf1e6a523df3b13440bd164c0d",
            },
            tier: QwenAsrTier::Accuracy,
        }),
        files: &[
            "Qwen3-ASR-1.7B-Q8_0.gguf",
            "mmproj-Qwen3-ASR-1.7B-Q8_0.gguf",
        ],
        summary: "30 languages and 22 Chinese dialects. Stock Qwen3-ASR 1.7B baseline on llama.cpp.",
        license: "Apache-2.0",
        supports_prompt: true,
        legacy: true,
    },
    SpeechModel {
        id: PREVIOUS_COMPACT_TRANSCRIPTION_MODEL,
        display_name: "Qwen3-ASR 0.6B",
        kind: ModelKind::Transcription(Family::Qwen3Asr),
        languages: QWEN3_LANGUAGES,
        source: ModelSource::Sherpa(DownloadInfo {
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25.tar.bz2",
            sha256: "393f8a14e2f5fb96746aaab342997a40641001fbd5bf9592a080a8329178ee96",
            size: 878_702_423,
            archive_root: Some("sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25"),
        }),
        files: &[
            "conv_frontend.onnx",
            "encoder.int8.onnx",
            "decoder.int8.onnx",
            "tokenizer/vocab.json",
            "tokenizer/merges.txt",
            "tokenizer/tokenizer_config.json",
        ],
        summary: "30 languages and 22 Chinese dialects. Stock compact Qwen3-ASR baseline.",
        license: "Apache-2.0",
        supports_prompt: true,
        legacy: true,
    },
    SpeechModel {
        id: "parakeet-v2",
        display_name: "Parakeet TDT 0.6B v2",
        kind: ModelKind::Transcription(Family::NemoTransducer),
        languages: &["en"],
        source: ModelSource::Sherpa(DownloadInfo {
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8.tar.bz2",
            sha256: "6fc4426b54aa549a0019b8a75b8dea59164e71790a37ac56a045ad57f915f714",
            size: 482_440_461,
            archive_root: Some("sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8"),
        }),
        files: &[
            "encoder.int8.onnx",
            "decoder.int8.onnx",
            "joiner.int8.onnx",
            "tokens.txt",
        ],
        summary: "English only, slightly higher recall.",
        license: "CC-BY-4.0",
        supports_prompt: false,
        legacy: true,
    },
    SpeechModel {
        id: "sense-voice",
        display_name: "SenseVoice (zh/ja/ko/yue/en)",
        kind: ModelKind::Transcription(Family::SenseVoice),
        languages: SENSE_VOICE_LANGUAGES,
        source: ModelSource::Sherpa(DownloadInfo {
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09.tar.bz2",
            sha256: "7305f7905bfcf77fa0b39388a313f3da35c68d971661a65475b56fb2162c8e63",
            size: 165_783_878,
            archive_root: Some("sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09"),
        }),
        files: &["model.int8.onnx", "tokens.txt"],
        summary: "Chinese, Japanese, Korean, Cantonese and English. Very fast.",
        license: "FunASR Model License",
        supports_prompt: false,
        legacy: true,
    },
    SpeechModel {
        id: "gigaam-russian",
        display_name: "GigaAM (Russian)",
        kind: ModelKind::Transcription(Family::NemoCtc),
        languages: &["ru"],
        source: ModelSource::Sherpa(DownloadInfo {
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemo-ctc-giga-am-v3-russian-2025-12-16.tar.bz2",
            sha256: "e1291d704460cab4a01716081170c86c12f6b15338a1534f71cc5956922adb52",
            size: 163_286_197,
            archive_root: Some("sherpa-onnx-nemo-ctc-giga-am-v3-russian-2025-12-16"),
        }),
        files: &["model.int8.onnx", "tokens.txt"],
        summary: "Russian only.",
        license: "MIT",
        supports_prompt: false,
        legacy: true,
    },
    SpeechModel {
        id: VAD_MODEL,
        display_name: "Silero VAD",
        kind: ModelKind::VoiceActivity,
        languages: &[],
        source: ModelSource::Sherpa(DownloadInfo {
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
            sha256: "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
            size: 643_854,
            archive_root: None,
        }),
        files: &["silero_vad.onnx"],
        summary: "Finds speech in recordings.",
        license: "MIT",
        supports_prompt: false,
        legacy: false,
    },
    SpeechModel {
        id: SEGMENTATION_MODEL,
        display_name: "Pyannote segmentation 3.0",
        kind: ModelKind::SpeakerSegmentation,
        languages: &[],
        source: ModelSource::Sherpa(DownloadInfo {
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2",
            sha256: "24615ee884c897d9d2ba09bb4d30da6bb1b15e685065962db5b02e76e4996488",
            size: 6_958_444,
            archive_root: Some("sherpa-onnx-pyannote-segmentation-3-0"),
        }),
        files: &["model.onnx"],
        summary: "Finds where each voice speaks.",
        license: "MIT",
        supports_prompt: false,
        legacy: false,
    },
    SpeechModel {
        id: EMBEDDING_MODEL,
        display_name: "NeMo TitaNet small",
        kind: ModelKind::SpeakerEmbedding,
        languages: &[],
        source: ModelSource::Sherpa(DownloadInfo {
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/nemo_en_titanet_small.onnx",
            sha256: "ad4a1802485d8b34c722d2a9d04249662f2ece5d28a7a039063ca22f515a789e",
            size: 40_257_283,
            archive_root: None,
        }),
        files: &["nemo_en_titanet_small.onnx"],
        summary: "Tells voices apart.",
        license: "Apache-2.0",
        supports_prompt: false,
        legacy: false,
    },
    SpeechModel {
        id: KOKORO_MODEL,
        display_name: "Kokoro 82M",
        kind: ModelKind::SpeechSynthesis,
        languages: &[],
        source: ModelSource::Sherpa(DownloadInfo {
            url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kokoro-multi-lang-v1_0.tar.bz2",
            sha256: "60703707bc05ccd48d60e1eb723f38b07d6e474795a0b6a588d7220400e0f7a4",
            size: 349_886_476,
            archive_root: Some("kokoro-multi-lang-v1_0"),
        }),
        files: &[
            "model.onnx",
            "voices.bin",
            "tokens.txt",
            "lexicon-us-en.txt",
            "lexicon-zh.txt",
            "espeak-ng-data/phontab",
        ],
        summary: "Reads summaries and answers aloud.",
        license: "Apache-2.0",
        supports_prompt: false,
        legacy: false,
    },
];

const WHISPER_TURBO_SHA256: &str =
    "b11acbbcd660b44a8e0df33724feb5aaa709cf65668f2823d59f656312544f22";

pub fn all() -> &'static [SpeechModel] {
    &MODELS
}

pub fn transcription_models() -> &'static [SpeechModel] {
    &MODELS[..10]
}

pub fn visible_transcription_models<'a>(
    keeping: Option<&'a str>,
    installed: &'a [String],
) -> impl Iterator<Item = &'static SpeechModel> + 'a {
    transcription_models().iter().filter(move |m| {
        !m.legacy || keeping == Some(m.id) || installed.iter().any(|id| id == m.id)
    })
}

pub fn vad_model() -> &'static SpeechModel {
    &MODELS[10]
}

pub fn diarization_models() -> &'static [SpeechModel] {
    &MODELS[11..13]
}

pub fn kokoro_model() -> &'static SpeechModel {
    &MODELS[13]
}

pub fn find(id: &str) -> Option<&'static SpeechModel> {
    MODELS.iter().find(|m| m.id == id)
}

pub fn is_remote(id: &str) -> bool {
    id == lokalbot_core::remote_transcription::MODEL_ID
}

pub fn requires_llama_runtime(id: &str) -> bool {
    find(id).is_some_and(SpeechModel::uses_llama_runtime)
}

pub fn accepts_vocabulary(id: &str) -> bool {
    is_remote(id) || find(id).is_some_and(|model| model.supports_prompt)
}

pub fn supporting_ids(diarize: bool) -> Vec<String> {
    let mut ids = vec![VAD_MODEL.to_string()];
    if diarize {
        ids.extend(diarization_models().iter().map(|m| m.id.to_string()));
    }
    ids
}

pub fn model_dir(paths: &LibraryPaths, model: &SpeechModel) -> PathBuf {
    paths.models_dir().join("speech").join(model.id)
}

pub fn model_file(paths: &LibraryPaths, model: &SpeechModel, file: &str) -> PathBuf {
    let mut path = model_dir(paths, model);
    for part in file.split('/') {
        path.push(part);
    }
    path
}

pub fn llama_paths(paths: &LibraryPaths, model: &SpeechModel) -> Option<(PathBuf, PathBuf)> {
    let weights = model.llama_weights()?;
    Some((
        model_file(paths, model, weights.model.file),
        model_file(paths, model, weights.projector.file),
    ))
}

pub fn is_archive(model: &SpeechModel) -> bool {
    matches!(
        model.source,
        ModelSource::Sherpa(DownloadInfo {
            archive_root: Some(_),
            ..
        })
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelDownload {
    pub url: String,
    pub sha256: String,
    pub size: u64,
    pub dest: PathBuf,
    pub archive: bool,
}

pub fn downloads(paths: &LibraryPaths, model: &SpeechModel) -> Vec<ModelDownload> {
    match model.source {
        ModelSource::Sherpa(info) => vec![ModelDownload {
            url: info.url.to_string(),
            sha256: info.sha256.to_string(),
            size: info.size,
            dest: sherpa_download_dest(paths, model, info),
            archive: info.archive_root.is_some(),
        }],
        ModelSource::Llama(weights) => [weights.model, weights.projector]
            .into_iter()
            .map(|file| ModelDownload {
                url: weights.url(file),
                sha256: file.sha256.to_string(),
                size: file.size,
                dest: model_file(paths, model, file.file),
                archive: false,
            })
            .collect(),
    }
}

fn sherpa_download_dest(paths: &LibraryPaths, model: &SpeechModel, info: DownloadInfo) -> PathBuf {
    let name = info.url.rsplit('/').next().unwrap_or(model.id);
    if info.archive_root.is_some() {
        paths
            .models_dir()
            .join("speech")
            .join(".downloads")
            .join(name)
    } else {
        model_file(paths, model, model.files.first().copied().unwrap_or(name))
    }
}

#[derive(Serialize, Deserialize)]
struct Marker {
    id: String,
    sha256: String,
}

fn marker_sha256(model: &SpeechModel) -> String {
    match model.source {
        ModelSource::Sherpa(info) => info.sha256.to_string(),
        ModelSource::Llama(weights) => {
            format!("{}:{}", weights.model.sha256, weights.projector.sha256)
        }
    }
}

fn earlier_archives(model: &SpeechModel) -> &'static [&'static str] {
    match model.id {
        "parakeet-v3" => &[
            "1495e91b59d7fc53ddca91f3431758ec99f8fa253fdb0e1e851be0f72b14b0f9",
            "5793d0fd397c5778d2cf2126994d58e9d56b1be7c04d13c7a15bb1b4eafb16bf",
        ],
        "parakeet-v2" => &["157c157bc51155e03e37d2466522a3a737dd9c72bb25f36eb18912964161e1ad"],
        _ => &[],
    }
}

pub fn is_installed(paths: &LibraryPaths, model: &SpeechModel) -> bool {
    let dir = model_dir(paths, model);
    let expected = marker_sha256(model);
    let marker = std::fs::read(dir.join(MARKER))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Marker>(&bytes).ok());
    marker.is_some_and(|m| {
        m.id == model.id
            && (m.sha256 == expected || earlier_archives(model).contains(&m.sha256.as_str()))
    }) && files_present(paths, model)
}

fn files_present(paths: &LibraryPaths, model: &SpeechModel) -> bool {
    model.files.iter().all(|file| {
        std::fs::metadata(model_file(paths, model, file)).is_ok_and(|m| m.is_file() && m.len() > 0)
    })
}

pub fn finish_install(paths: &LibraryPaths, model: &SpeechModel) -> Result<()> {
    let dir = model_dir(paths, model);
    std::fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
    if let ModelSource::Sherpa(DownloadInfo {
        archive_root: Some(root),
        ..
    }) = model.source
    {
        let nested = dir.join(root);
        if nested.is_dir() {
            flatten(&nested, &dir)?;
        }
    }
    let samples = dir.join("test_wavs");
    if samples.is_dir() {
        let _ = std::fs::remove_dir_all(&samples);
    }
    let missing: Vec<&str> = model
        .files
        .iter()
        .copied()
        .filter(|file| {
            !std::fs::metadata(model_file(paths, model, file))
                .is_ok_and(|m| m.is_file() && m.len() > 0)
        })
        .collect();
    if !missing.is_empty() {
        bail!(
            "{} is incomplete: missing {}",
            model.display_name,
            missing.join(", ")
        );
    }
    let marker = Marker {
        id: model.id.to_string(),
        sha256: marker_sha256(model),
    };
    std::fs::write(dir.join(MARKER), serde_json::to_vec_pretty(&marker)?)
        .context("could not write the install marker")?;
    Ok(())
}

fn flatten(nested: &Path, dir: &Path) -> Result<()> {
    for entry in std::fs::read_dir(nested)? {
        let entry = entry?;
        let target = dir.join(entry.file_name());
        if target.is_dir() {
            std::fs::remove_dir_all(&target)?;
        } else if target.exists() {
            std::fs::remove_file(&target)?;
        }
        std::fs::rename(entry.path(), &target).with_context(|| {
            format!(
                "could not move {} into {}",
                entry.path().display(),
                dir.display()
            )
        })?;
    }
    std::fs::remove_dir(nested)?;
    Ok(())
}

pub fn uninstall(paths: &LibraryPaths, model: &SpeechModel) -> Result<()> {
    let dir = model_dir(paths, model);
    if dir.exists() {
        std::fs::remove_dir_all(&dir)
            .with_context(|| format!("could not delete {}", dir.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASES: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download";
    const HUGGING_FACE: &str = "https://huggingface.co/";

    #[test]
    fn catalog_is_consistent() {
        let mut ids = std::collections::HashSet::new();
        let root = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(root.path());
        for model in all() {
            assert!(ids.insert(model.id), "duplicate id {}", model.id);
            assert!(model.size_bytes() > 0, "{}", model.id);
            assert!(!model.files.is_empty(), "{}", model.id);
            match model.source {
                ModelSource::Sherpa(info) => {
                    assert!(info.url.starts_with(RELEASES), "{}", model.id);
                    assert_eq!(info.sha256.len(), 64, "{}", model.id);
                    if let Some(root) = info.archive_root {
                        assert!(
                            info.url.ends_with(&format!("/{root}.tar.bz2")),
                            "{}",
                            model.id
                        );
                    } else {
                        assert!(info.url.ends_with(model.files[0]), "{}", model.id);
                    }
                }
                ModelSource::Llama(weights) => {
                    assert_eq!(weights.revision.len(), 40, "{}", model.id);
                    assert!(
                        weights.revision.chars().all(|c| c.is_ascii_hexdigit()),
                        "{}",
                        model.id
                    );
                    assert_eq!(weights.model.sha256.len(), 64, "{}", model.id);
                    assert_eq!(weights.projector.sha256.len(), 64, "{}", model.id);
                    assert!(weights.model.file.ends_with(".gguf"), "{}", model.id);
                    assert!(weights.projector.file.ends_with(".gguf"), "{}", model.id);
                    assert_eq!(
                        model.files,
                        &[weights.model.file, weights.projector.file],
                        "{}",
                        model.id
                    );
                    let list = downloads(&paths, model);
                    assert_eq!(list.len(), 2, "{}", model.id);
                    for item in &list {
                        assert!(item.url.starts_with(HUGGING_FACE), "{}", item.url);
                        assert!(!item.archive);
                    }
                    assert_eq!(
                        list.iter().map(|item| item.size).sum::<u64>(),
                        model.size_bytes()
                    );
                }
            }
        }
        assert!(
            transcription_models()
                .iter()
                .all(SpeechModel::is_transcription)
        );
        assert_eq!(vad_model().kind, ModelKind::VoiceActivity);
        assert_eq!(kokoro_model().kind, ModelKind::SpeechSynthesis);
        assert_eq!(
            find(DEFAULT_TRANSCRIPTION_MODEL).unwrap().display_name,
            "Qwen3-ASR 1.7B (LokalBot v5)"
        );
        assert_eq!(
            find(PREVIOUS_LOKALBOT_ACCURACY_TRANSCRIPTION_MODEL)
                .unwrap()
                .display_name,
            "Qwen3-ASR 1.7B (LokalBot v3)"
        );
        assert!(requires_llama_runtime(
            PREVIOUS_LOKALBOT_ACCURACY_TRANSCRIPTION_MODEL
        ));
        assert_eq!(
            find(LIGHTWEIGHT_TRANSCRIPTION_MODEL).unwrap().display_name,
            "Qwen3-ASR 0.6B (LokalBot v1)"
        );
        assert!(requires_llama_runtime(DEFAULT_TRANSCRIPTION_MODEL));
        assert!(requires_llama_runtime(LIGHTWEIGHT_TRANSCRIPTION_MODEL));
        assert!(requires_llama_runtime(
            PREVIOUS_ACCURACY_TRANSCRIPTION_MODEL
        ));
        assert!(!requires_llama_runtime(
            PREVIOUS_COMPACT_TRANSCRIPTION_MODEL
        ));
        assert!(!requires_llama_runtime("parakeet-v3"));
        assert_eq!(
            find(DEFAULT_TRANSCRIPTION_MODEL)
                .unwrap()
                .max_span_seconds(),
            30.0
        );
        assert_eq!(
            find(LIGHTWEIGHT_TRANSCRIPTION_MODEL)
                .unwrap()
                .max_span_seconds(),
            15.0
        );
        assert_eq!(supporting_ids(false), vec!["silero-vad"]);
        assert_eq!(supporting_ids(true).len(), 3);
    }

    fn installed_from(paths: &LibraryPaths, model: &SpeechModel, sha256: &str) {
        for file in model.files {
            let path = model_file(paths, model, file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"onnx").unwrap();
        }
        let marker = Marker {
            id: model.id.to_string(),
            sha256: sha256.to_string(),
        };
        std::fs::write(
            model_dir(paths, model).join(MARKER),
            serde_json::to_vec(&marker).unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn a_parakeet_installed_from_the_earlier_archive_is_still_installed() {
        let root = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(root.path());
        for (id, earlier) in [
            (
                "parakeet-v3",
                "1495e91b59d7fc53ddca91f3431758ec99f8fa253fdb0e1e851be0f72b14b0f9",
            ),
            (
                "parakeet-v3",
                "5793d0fd397c5778d2cf2126994d58e9d56b1be7c04d13c7a15bb1b4eafb16bf",
            ),
            (
                "parakeet-v2",
                "157c157bc51155e03e37d2466522a3a737dd9c72bb25f36eb18912964161e1ad",
            ),
        ] {
            let model = find(id).unwrap();
            let current = marker_sha256(model);
            assert_ne!(current, earlier, "new downloads use the new pin");
            installed_from(&paths, model, earlier);
            assert!(
                is_installed(&paths, model),
                "{id} would be downloaded again"
            );
            std::fs::remove_file(model_file(&paths, model, "tokens.txt")).unwrap();
            assert!(!is_installed(&paths, model));
            installed_from(&paths, model, &"0".repeat(64));
            assert!(!is_installed(&paths, model));
            installed_from(&paths, model, &current);
            assert!(is_installed(&paths, model));
        }
        let other = find("sense-voice").unwrap();
        installed_from(
            &paths,
            other,
            "5793d0fd397c5778d2cf2126994d58e9d56b1be7c04d13c7a15bb1b4eafb16bf",
        );
        assert!(!is_installed(&paths, other));
    }

    #[test]
    fn install_flattens_archives_and_writes_a_marker() {
        let root = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(root.path());
        let model = find("sense-voice").unwrap();
        let sense = &downloads(&paths, model)[0];
        assert!(sense.dest.ends_with("models/speech/.downloads/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09.tar.bz2"));
        let ModelSource::Sherpa(info) = model.source else {
            panic!("expected sherpa archive");
        };
        let nested = model_dir(&paths, model).join(info.archive_root.unwrap());
        std::fs::create_dir_all(nested.join("test_wavs")).unwrap();
        std::fs::write(nested.join("model.int8.onnx"), b"onnx").unwrap();
        assert!(
            finish_install(&paths, model).is_err(),
            "tokens.txt is missing"
        );
        std::fs::write(model_dir(&paths, model).join("tokens.txt"), b"a 0").unwrap();
        finish_install(&paths, model).unwrap();
        assert!(is_installed(&paths, model));
        assert!(!model_dir(&paths, model).join("test_wavs").exists());

        let vad = vad_model();
        let dest = downloads(&paths, vad)[0].dest.clone();
        assert_eq!(dest, model_dir(&paths, vad).join("silero_vad.onnx"));
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"vad").unwrap();
        assert!(!is_installed(&paths, vad));
        finish_install(&paths, vad).unwrap();
        assert!(is_installed(&paths, vad));
        uninstall(&paths, vad).unwrap();
        assert!(!is_installed(&paths, vad));

        let qwen = find(DEFAULT_TRANSCRIPTION_MODEL).unwrap();
        let (decoder, projector) = llama_paths(&paths, qwen).unwrap();
        std::fs::create_dir_all(decoder.parent().unwrap()).unwrap();
        std::fs::write(&decoder, b"GGUF").unwrap();
        assert!(finish_install(&paths, qwen).is_err());
        std::fs::write(&projector, b"GGUF").unwrap();
        finish_install(&paths, qwen).unwrap();
        assert!(is_installed(&paths, qwen));
        uninstall(&paths, qwen).unwrap();
        assert!(!is_installed(&paths, qwen));
    }

    #[test]
    fn visible_transcription_models_hides_legacy_until_installed_or_selected() {
        let suggested: Vec<_> = visible_transcription_models(None, &[])
            .map(|m| m.id)
            .collect();
        assert_eq!(
            suggested,
            vec![
                "qwen3-asr-1.7b-lokalbot-v5",
                "qwen3-asr-0.6b-lokalbot-v1",
                "parakeet-v3",
                "whisper-large-v3-turbo",
            ]
        );
        let with_installed: Vec<_> =
            visible_transcription_models(Some("qwen3-asr-1.7b"), &["qwen3-asr-0.6b".to_string()])
                .map(|m| m.id)
                .collect();
        assert_eq!(
            with_installed,
            vec![
                "qwen3-asr-1.7b-lokalbot-v5",
                "qwen3-asr-0.6b-lokalbot-v1",
                "parakeet-v3",
                "whisper-large-v3-turbo",
                "qwen3-asr-1.7b",
                "qwen3-asr-0.6b",
            ]
        );
        let with_v3: Vec<_> = visible_transcription_models(Some("qwen3-asr-1.7b-lokalbot-v3"), &[])
            .map(|m| m.id)
            .collect();
        assert!(with_v3.contains(&"qwen3-asr-1.7b-lokalbot-v3"));
        assert!(find("gigaam-russian").is_some());
    }
}
