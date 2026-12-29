use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use lokalbot_core::LibraryPaths;
use serde::{Deserialize, Serialize};

const MARKER: &str = ".lokalbot-installed.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Qwen3Asr,
    PeelListen,
    NemoTransducer,
    SenseVoice,
    Whisper,
    NemoCtc,
    TinyAsr,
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
pub struct PinnedFile {
    pub path: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HuggingFaceFiles {
    pub repo: &'static str,
    pub revision: &'static str,
    pub files: &'static [PinnedFile],
}

impl HuggingFaceFiles {
    pub const fn total_size(&self) -> u64 {
        let mut total = 0;
        let mut i = 0;
        while i < self.files.len() {
            total += self.files[i].size;
            i += 1;
        }
        total
    }

    pub fn url(&self, file: PinnedFile) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repo, self.revision, file.path
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelSource {
    Sherpa(DownloadInfo),
    HuggingFace(HuggingFaceFiles),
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
            ModelSource::HuggingFace(hf) => hf.total_size(),
            ModelSource::Llama(weights) => weights.total_size(),
        }
    }

    pub const fn uses_llama_runtime(&self) -> bool {
        matches!(self.source, ModelSource::Llama(_))
    }

    pub const fn llama_weights(&self) -> Option<LlamaWeights> {
        match self.source {
            ModelSource::Llama(weights) => Some(weights),
            ModelSource::Sherpa(_) | ModelSource::HuggingFace(_) => None,
        }
    }

    pub const fn provides_word_timings(&self) -> bool {
        matches!(self.kind, ModelKind::Transcription(Family::TinyAsr))
    }

    pub const fn max_span_seconds(&self) -> f64 {
        match self.source {
            ModelSource::Llama(weights) => match weights.tier {
                QwenAsrTier::Accuracy => 30.0,
                QwenAsrTier::Compact => 15.0,
            },
            ModelSource::Sherpa(_) | ModelSource::HuggingFace(_) => match self.kind {
                ModelKind::Transcription(Family::Qwen3Asr | Family::PeelListen) => 15.0,
                ModelKind::Transcription(
                    Family::NemoTransducer | Family::SenseVoice | Family::NemoCtc | Family::TinyAsr,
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
const TINYASR_LANGUAGES: &[&str] = &[
    "af", "am", "ar", "as", "az", "ba", "bcms", "be", "bg", "bn", "bs", "cnr", "cs", "da", "de",
    "el", "en", "es", "et", "fa", "fi", "fr", "gu", "he", "hi", "hr", "hu", "hy", "id", "is", "it",
    "ja", "ka", "kk", "km", "kn", "ko", "ku", "ky", "lo", "lt", "lv", "mk", "ml", "mn", "mr", "ms",
    "my", "nb", "nl", "nn", "no", "or", "pa", "pl", "pt", "ro", "ru", "si", "sk", "sl", "sq", "sr",
    "sv", "ta", "te", "tg", "th", "tk", "tr", "tt", "uk", "ur", "uz", "vi", "yue", "zh",
];

pub const DEFAULT_TRANSCRIPTION_MODEL: &str = "qwen3-asr-1.7b-lokalbot-v5";
pub const LIGHTWEIGHT_TRANSCRIPTION_MODEL: &str = "qwen3-asr-0.6b-lokalbot-v1";
pub const TINYASR_MODEL: &str = "tinyasr";
pub const PREVIOUS_LOKALBOT_ACCURACY_TRANSCRIPTION_MODEL: &str = "qwen3-asr-1.7b-lokalbot-v3";
pub const PREVIOUS_ACCURACY_TRANSCRIPTION_MODEL: &str = "qwen3-asr-1.7b";
pub const PREVIOUS_COMPACT_TRANSCRIPTION_MODEL: &str = "qwen3-asr-0.6b";
pub const VAD_MODEL: &str = "silero-vad";
pub const SEGMENTATION_MODEL: &str = "pyannote-segmentation-3.0";
pub const EMBEDDING_MODEL: &str = "speaker-titanet-small";
pub const KOKORO_MODEL: &str = "kokoro-82m";

static MODELS: &[SpeechModel] = &[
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
        source: ModelSource::HuggingFace(HuggingFaceFiles {
            repo: "csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8",
            revision: "47ae16ffe8296c615b38407145d645adf5f9e8c0",
            files: &[
                PinnedFile {
                    path: "encoder.int8.onnx",
                    size: 653_312_901,
                    sha256: "269c3819b33395c9a85b68afa6378d76cb52ccb2f38cb9e657285c23e0a1ebe8",
                },
                PinnedFile {
                    path: "decoder.int8.onnx",
                    size: 11_845_274,
                    sha256: "0222a86147299d4dee90edf95b6d13827edb42ad8b7c9cf0b2582f030937c0b5",
                },
                PinnedFile {
                    path: "joiner.int8.onnx",
                    size: 6_355_277,
                    sha256: "cbd02f3696e9944970111fb439d9c3fd365a80374565f13f2b9c7007d253fc98",
                },
                PinnedFile {
                    path: "tokens.txt",
                    size: 93_939,
                    sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
                },
            ],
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
        id: "peel-listen-1",
        display_name: "Peel Listen 1 (English)",
        kind: ModelKind::Transcription(Family::PeelListen),
        languages: &["en"],
        source: ModelSource::HuggingFace(HuggingFaceFiles {
            repo: "BananaPeelLabs/peel-listen-1",
            revision: "53107e98fa259856a11193e615781767f2d0a968",
            files: &[
                PinnedFile {
                    path: "71mb/encoder.int8.onnx",
                    size: 69_150_050,
                    sha256: "1d4aebf88769c32a29b0c57a27b66cb6e857b2816a42543f44715a92bb903299",
                },
                PinnedFile {
                    path: "71mb/decoder.int8.onnx",
                    size: 1_317_934,
                    sha256: "f563130651337cc46c051b1610feca10c546efe0831d4a9e4add25b896543baa",
                },
                PinnedFile {
                    path: "71mb/joiner.int8.onnx",
                    size: 261_395,
                    sha256: "7aa80a0f34fc9892ced0786ca352e479462386dba265788535a198fa718b2cb7",
                },
                PinnedFile {
                    path: "71mb/tokens.txt",
                    size: 5_180,
                    sha256: "a238b7a0fa67aa6be998ca13dd129d69c50639970583e32232dd149e5448210a",
                },
            ],
        }),
        files: &[
            "71mb/encoder.int8.onnx",
            "71mb/decoder.int8.onnx",
            "71mb/joiner.int8.onnx",
            "71mb/tokens.txt",
        ],
        summary: "English only. Compact CPU model with punctuation and capitalization.",
        license: "Apache-2.0",
        supports_prompt: false,
        legacy: false,
    },
    SpeechModel {
        id: "whisper-large-v3-turbo",
        display_name: "Whisper large-v3 turbo",
        kind: ModelKind::Transcription(Family::Whisper),
        languages: WHISPER_LANGUAGES,
        source: ModelSource::HuggingFace(HuggingFaceFiles {
            repo: "csukuangfj/sherpa-onnx-whisper-turbo",
            revision: "2ca6ff69fc878651b770880507669577ac41c2ff",
            files: &[
                PinnedFile {
                    path: "turbo-encoder.int8.onnx",
                    size: 674_716_297,
                    sha256: "b02dcdf54f348741e93fe732b67d933c8dcb6735655f710640143081db38878b",
                },
                PinnedFile {
                    path: "turbo-decoder.int8.onnx",
                    size: 361_080_764,
                    sha256: "20accd02388482eb3a46bd615631adfdc85e1eb2c7db9ea3f02a40ffe6b81547",
                },
                PinnedFile {
                    path: "turbo-tokens.txt",
                    size: 816_730,
                    sha256: "b34b360dbb493e781e479794586d661700670d65564001f23024971d1f2fa126",
                },
            ],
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
        id: TINYASR_MODEL,
        display_name: "TinyASR (ultra-light CPU)",
        kind: ModelKind::Transcription(Family::TinyAsr),
        languages: TINYASR_LANGUAGES,
        source: ModelSource::HuggingFace(HuggingFaceFiles {
            repo: "TelegramMessenger/TinyASR",
            revision: "7a22af6ecb5b28aab96afb92be6b528b079a4d7d",
            files: &[
                PinnedFile {
                    path: "models/silero_vad.onnx.gz",
                    size: 1_936_861,
                    sha256: "4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13",
                },
                PinnedFile {
                    path: "models/tinylid.bin.gz",
                    size: 3_877_996,
                    sha256: "40237963d6012b31ac8a62a3efe887f0a1a1a07ed6dd99bf0b3e48b739029876",
                },
                PinnedFile {
                    path: "models/en-ru-uk.tzf.gz",
                    size: 33_400_935,
                    sha256: "5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53",
                },
            ],
        }),
        files: &[
            "models/silero_vad.onnx.gz",
            "models/tinylid.bin.gz",
            "models/en-ru-uk.tzf.gz",
        ],
        summary: "75 languages in ~35 MB per pack. Fast CPU speech recognition with native word timings and vocabulary hints; single-language mode.",
        license: "GPL-3.0-or-later",
        supports_prompt: true,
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
        source: ModelSource::HuggingFace(HuggingFaceFiles {
            repo: "csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25",
            revision: "68818b2313fe77bd06f6a7c5068ff3ef59d02b8a",
            files: &[
                PinnedFile {
                    path: "conv_frontend.onnx",
                    size: 44_148_281,
                    sha256: "d22dc4423e0940e49884e903d2ea2f7e5567c14fc1aed97e4e26d6b8f208ef9e",
                },
                PinnedFile {
                    path: "encoder.int8.onnx",
                    size: 182_491_662,
                    sha256: "60748d3e6744a57c9c91e1b17424a6c2990567e8adceb0783940c03ed98fa9d9",
                },
                PinnedFile {
                    path: "decoder.int8.onnx",
                    size: 755_914_231,
                    sha256: "4f6885be5959ae26af3089d38ee7972c5fafbeeb1cf8d5e76eab6d8b61ca5771",
                },
                PinnedFile {
                    path: "tokenizer/vocab.json",
                    size: 2_776_833,
                    sha256: "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910",
                },
                PinnedFile {
                    path: "tokenizer/merges.txt",
                    size: 1_671_853,
                    sha256: "8831e4f1a044471340f7c0a83d7bd71306a5b867e95fd870f74d0c5308a904d5",
                },
                PinnedFile {
                    path: "tokenizer/tokenizer_config.json",
                    size: 12_487,
                    sha256: "4942d005604266809309cabc9f4e9cb89ce855d59b14681fdc0e1cc62ea26c4c",
                },
            ],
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
        source: ModelSource::HuggingFace(HuggingFaceFiles {
            repo: "csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8",
            revision: "84b478d541cdbf0c296a7ab5f1e20a6f8f998114",
            files: &[
                PinnedFile {
                    path: "encoder.int8.onnx",
                    size: 652_282_309,
                    sha256: "92a10bd9c23936ea0566c29f963bc57c2a5df4261b6a8921c39abea66557ca8b",
                },
                PinnedFile {
                    path: "decoder.int8.onnx",
                    size: 7_257_753,
                    sha256: "4d097bae3bac5c96018d5293ba39f1b657296102b142affda40378f38b020f41",
                },
                PinnedFile {
                    path: "joiner.int8.onnx",
                    size: 1_739_080,
                    sha256: "77a29f3e5ac7d37074e0af465391b80f314015d5b97f0f90c6c7767f1d56f428",
                },
                PinnedFile {
                    path: "tokens.txt",
                    size: 9_384,
                    sha256: "ec182b70dd42113aff6c5372c75cac58c952443eb22322f57bbd7f53977d497d",
                },
            ],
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
        source: ModelSource::HuggingFace(HuggingFaceFiles {
            repo: "csukuangfj/sherpa-onnx-sense-voice-zh-en-ja-ko-yue-int8-2025-09-09",
            revision: "355f4d4884d8afd08aef04b9007a8556d7b463b2",
            files: &[
                PinnedFile {
                    path: "model.int8.onnx",
                    size: 237_115_547,
                    sha256: "12ca1a2ae7ecf3e0019ef2822307ee0b5cadc9196569e379b4c4026f8205276d",
                },
                PinnedFile {
                    path: "tokens.txt",
                    size: 315_894,
                    sha256: "f449eb28dc567533d7fa59be34e2abca8784f771850c78a47fb731a31429a1dc",
                },
            ],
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
        source: ModelSource::HuggingFace(HuggingFaceFiles {
            repo: "csukuangfj/sherpa-onnx-nemo-ctc-giga-am-v3-russian-2025-12-16",
            revision: "32a4c7cc81809bd132e2d935ab99e9e6ab47fbec",
            files: &[
                PinnedFile {
                    path: "model.int8.onnx",
                    size: 224_721_476,
                    sha256: "f86ebfa0429ced91be6054fc344827e9c6c2572f3c318416cd974b06f66437ec",
                },
                PinnedFile {
                    path: "tokens.txt",
                    size: 196,
                    sha256: "17cc514451bcceac9c280068c71502f8448f99e9fb1456b8d0761651fd0392f2",
                },
            ],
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
        source: ModelSource::HuggingFace(HuggingFaceFiles {
            repo: "csukuangfj/sherpa-onnx-pyannote-segmentation-3-0",
            revision: "9403a6902bb58e3d5ae8c7e77c3422de279db2e0",
            files: &[PinnedFile {
                path: "model.onnx",
                size: 5_992_913,
                sha256: "220ad67ca923bef2fa91f2390c786097bf305bceb5e261d4af67b38e938e1079",
            }],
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
        source: ModelSource::HuggingFace(HuggingFaceFiles {
            repo: "csukuangfj/speaker-embedding-models",
            revision: "7829dca2f727a909e19d85983779c16db91a8f98",
            files: &[PinnedFile {
                path: "nemo_en_titanet_small.onnx",
                size: 40_257_283,
                sha256: "ad4a1802485d8b34c722d2a9d04249662f2ece5d28a7a039063ca22f515a789e",
            }],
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
            sha256: "554078e536e7f426be00f3bda601307dbc26b3baa3607af962abe61fe167c25c",
            size: 349_894_751,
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
    MODELS
}

pub fn transcription_models() -> &'static [SpeechModel] {
    &MODELS[..MODELS.partition_point(SpeechModel::is_transcription)]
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
    &MODELS[transcription_models().len()]
}

pub fn diarization_models() -> &'static [SpeechModel] {
    let start = transcription_models().len() + 1;
    &MODELS[start..start + 2]
}

pub fn kokoro_model() -> &'static SpeechModel {
    MODELS.last().expect("speech catalog includes Kokoro")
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
        ModelSource::HuggingFace(hf) => hf
            .files
            .iter()
            .copied()
            .map(|file| ModelDownload {
                url: hf.url(file),
                sha256: file.sha256.to_string(),
                size: file.size,
                dest: model_file(paths, model, file.path),
                archive: false,
            })
            .collect(),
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
        ModelSource::HuggingFace(hf) => hf
            .files
            .iter()
            .map(|file| file.sha256)
            .collect::<Vec<_>>()
            .join(":"),
        ModelSource::Llama(weights) => {
            format!("{}:{}", weights.model.sha256, weights.projector.sha256)
        }
    }
}

fn earlier_archives(model: &SpeechModel) -> &'static [&'static str] {
    match model.id {
        "parakeet-v3" => &[
            "a2bc508667e1016024d4a335627c1f3d866a0b9e70a2279fed299b18e756e3d1",
            "1495e91b59d7fc53ddca91f3431758ec99f8fa253fdb0e1e851be0f72b14b0f9",
            "5793d0fd397c5778d2cf2126994d58e9d56b1be7c04d13c7a15bb1b4eafb16bf",
        ],
        "parakeet-v2" => &[
            "6fc4426b54aa549a0019b8a75b8dea59164e71790a37ac56a045ad57f915f714",
            "157c157bc51155e03e37d2466522a3a737dd9c72bb25f36eb18912964161e1ad",
        ],
        "whisper-large-v3-turbo" => &[WHISPER_TURBO_SHA256],
        PREVIOUS_COMPACT_TRANSCRIPTION_MODEL => {
            &["393f8a14e2f5fb96746aaab342997a40641001fbd5bf9592a080a8329178ee96"]
        }
        "sense-voice" => &["7305f7905bfcf77fa0b39388a313f3da35c68d971661a65475b56fb2162c8e63"],
        "gigaam-russian" => &["e1291d704460cab4a01716081170c86c12f6b15338a1534f71cc5956922adb52"],
        SEGMENTATION_MODEL => &["24615ee884c897d9d2ba09bb4d30da6bb1b15e685065962db5b02e76e4996488"],
        KOKORO_MODEL => &["60703707bc05ccd48d60e1eb723f38b07d6e474795a0b6a588d7220400e0f7a4"],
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
        let installed = crate::tinyasr_catalog::installed_path(file);
        std::fs::metadata(model_file(paths, model, installed))
            .is_ok_and(|m| m.is_file() && m.len() > 0)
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
    for file in model.files {
        if file.ends_with(".gz") {
            let gz = model_file(paths, model, file);
            if gz.is_file() {
                crate::tinyasr_catalog::gunzip_in_place(&gz)?;
            }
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
            let installed = crate::tinyasr_catalog::installed_path(file);
            !std::fs::metadata(model_file(paths, model, installed))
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
                ModelSource::HuggingFace(hf) => {
                    assert_eq!(hf.revision.len(), 40, "{}", model.id);
                    assert!(
                        hf.revision.chars().all(|c| c.is_ascii_hexdigit()),
                        "{}",
                        model.id
                    );
                    assert!(!hf.files.is_empty(), "{}", model.id);
                    let paths_from_hf: Vec<&str> = hf.files.iter().map(|f| f.path).collect();
                    assert_eq!(paths_from_hf, model.files, "{}", model.id);
                    for file in hf.files {
                        assert!(file.size > 0, "{}:{}", model.id, file.path);
                        assert_eq!(file.sha256.len(), 64, "{}:{}", model.id, file.path);
                        assert!(
                            file.sha256.chars().all(|c| c.is_ascii_hexdigit()),
                            "{}:{}",
                            model.id,
                            file.path
                        );
                    }
                    let list = downloads(&paths, model);
                    assert_eq!(list.len(), hf.files.len(), "{}", model.id);
                    for item in &list {
                        assert!(item.url.starts_with(HUGGING_FACE), "{}", item.url);
                        assert!(!item.archive);
                    }
                    assert_eq!(
                        list.iter().map(|item| item.size).sum::<u64>(),
                        model.size_bytes()
                    );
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
    fn a_model_installed_from_an_earlier_archive_is_still_installed() {
        let root = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(root.path());
        for (id, earlier) in [
            (
                "parakeet-v3",
                "a2bc508667e1016024d4a335627c1f3d866a0b9e70a2279fed299b18e756e3d1",
            ),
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
                "6fc4426b54aa549a0019b8a75b8dea59164e71790a37ac56a045ad57f915f714",
            ),
            (
                "parakeet-v2",
                "157c157bc51155e03e37d2466522a3a737dd9c72bb25f36eb18912964161e1ad",
            ),
            ("whisper-large-v3-turbo", WHISPER_TURBO_SHA256),
            (
                PREVIOUS_COMPACT_TRANSCRIPTION_MODEL,
                "393f8a14e2f5fb96746aaab342997a40641001fbd5bf9592a080a8329178ee96",
            ),
            (
                "sense-voice",
                "7305f7905bfcf77fa0b39388a313f3da35c68d971661a65475b56fb2162c8e63",
            ),
            (
                "gigaam-russian",
                "e1291d704460cab4a01716081170c86c12f6b15338a1534f71cc5956922adb52",
            ),
            (
                SEGMENTATION_MODEL,
                "24615ee884c897d9d2ba09bb4d30da6bb1b15e685065962db5b02e76e4996488",
            ),
            (
                KOKORO_MODEL,
                "60703707bc05ccd48d60e1eb723f38b07d6e474795a0b6a588d7220400e0f7a4",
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
            std::fs::remove_file(model_file(&paths, model, model.files[0])).unwrap();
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
        let model = kokoro_model();
        let kokoro = &downloads(&paths, model)[0];
        assert!(
            kokoro
                .dest
                .ends_with("models/speech/.downloads/kokoro-multi-lang-v1_0.tar.bz2")
        );
        let ModelSource::Sherpa(info) = model.source else {
            panic!("expected sherpa archive");
        };
        let nested = model_dir(&paths, model).join(info.archive_root.unwrap());
        std::fs::create_dir_all(nested.join("test_wavs")).unwrap();
        std::fs::create_dir_all(nested.join("espeak-ng-data")).unwrap();
        for file in model.files.iter().skip(1) {
            let path = nested.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"kokoro").unwrap();
        }
        assert!(
            finish_install(&paths, model).is_err(),
            "model.onnx is missing"
        );
        std::fs::write(model_dir(&paths, model).join("model.onnx"), b"onnx").unwrap();
        finish_install(&paths, model).unwrap();
        assert!(is_installed(&paths, model));
        assert!(!model_dir(&paths, model).join("test_wavs").exists());

        let parakeet = find("parakeet-v3").unwrap();
        let parakeet_files = downloads(&paths, parakeet);
        assert_eq!(parakeet_files.len(), 4);
        assert!(parakeet_files.iter().all(|item| !item.archive));
        for item in &parakeet_files[..3] {
            std::fs::create_dir_all(item.dest.parent().unwrap()).unwrap();
            std::fs::write(&item.dest, b"onnx").unwrap();
        }
        assert!(finish_install(&paths, parakeet).is_err());
        std::fs::write(&parakeet_files[3].dest, b"a 0").unwrap();
        finish_install(&paths, parakeet).unwrap();
        assert!(is_installed(&paths, parakeet));
        uninstall(&paths, parakeet).unwrap();
        assert!(!is_installed(&paths, parakeet));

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
    fn peel_requires_all_four_nested_downloads_and_uninstalls_them_together() {
        let root = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(root.path());
        let model = find("peel-listen-1").unwrap();
        let files = downloads(&paths, model);
        assert_eq!(files.len(), 4);
        assert_eq!(model.max_span_seconds(), 15.0);
        assert!(!model.supports_prompt);
        for file in &files {
            assert!(finish_install(&paths, model).is_err());
            assert!(!is_installed(&paths, model));
            assert!(file.dest.starts_with(model_dir(&paths, model).join("71mb")));
            std::fs::create_dir_all(file.dest.parent().unwrap()).unwrap();
            std::fs::write(&file.dest, b"test").unwrap();
        }
        assert!(!is_installed(&paths, model));
        finish_install(&paths, model).unwrap();
        assert!(is_installed(&paths, model));
        std::fs::remove_file(&files[2].dest).unwrap();
        assert!(!is_installed(&paths, model));
        uninstall(&paths, model).unwrap();
        assert!(!model_dir(&paths, model).exists());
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
                "peel-listen-1",
                "whisper-large-v3-turbo",
                "tinyasr",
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
                "peel-listen-1",
                "whisper-large-v3-turbo",
                "tinyasr",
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
