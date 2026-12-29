use std::io::Read as _;
use std::path::{Path, PathBuf};

use lokalbot_core::LibraryPaths;

use crate::download::{self, DownloadSpec};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelKind {
    Text,
    Embedding,
    Projector,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftSpecKind {
    DFlash2,
    Mtp,
}

impl DraftSpecKind {
    pub const fn spec_type(self) -> &'static str {
        match self {
            Self::DFlash2 => "draft-dflash2",
            Self::Mtp => "draft-mtp",
        }
    }

    pub const fn default_n_max(self) -> u32 {
        match self {
            Self::DFlash2 => 15,
            Self::Mtp => 3,
        }
    }

    pub const fn supports_unified_inferd(self) -> bool {
        match self {
            Self::DFlash2 => true,
            Self::Mtp => false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelShard {
    pub file: &'static str,
    pub size_bytes: u64,
    pub sha256: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptionalModelFile {
    pub repo: &'static str,
    pub revision: &'static str,
    pub file: &'static str,
    pub size_bytes: u64,
    pub sha256: &'static str,
}

impl OptionalModelFile {
    pub fn url(&self) -> String {
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repo, self.revision, self.file
        )
    }

    pub fn download_spec(&self, paths: &LibraryPaths) -> DownloadSpec {
        DownloadSpec {
            url: self.url(),
            sha256: self.sha256.to_string(),
            size: self.size_bytes,
            dest: paths.models_dir().join(self.file),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModelEntry {
    pub id: &'static str,
    pub display_name: &'static str,
    pub repo: &'static str,
    pub revision: &'static str,
    pub file: &'static str,
    pub quant: &'static str,
    pub size_bytes: u64,
    pub sha256: &'static str,
    pub additional_shards: &'static [ModelShard],
    pub draft_file: Option<&'static str>,
    pub draft_spec_kind: Option<DraftSpecKind>,
    pub optional_draft_file: Option<OptionalModelFile>,
    pub blurb: &'static str,
    pub kind: ModelKind,
    pub think: bool,
    pub autocomplete: bool,
    pub legacy: bool,
    pub license: Option<&'static str>,
    pub request_overrides: &'static [(&'static str, f64)],
    pub no_reasoning_control: bool,
    pub default_thinking_off: bool,
    pub custom_url: Option<&'static str>,
}

impl ModelEntry {
    pub fn url(&self) -> String {
        if let Some(url) = self.custom_url {
            return url.to_string();
        }
        format!(
            "https://huggingface.co/{}/resolve/{}/{}",
            self.repo, self.revision, self.file
        )
    }

    pub fn size_gb(&self) -> f64 {
        self.size_bytes as f64 / 1e9
    }

    pub fn primary_size_bytes(&self) -> u64 {
        let extra: u64 = self.additional_shards.iter().map(|s| s.size_bytes).sum();
        self.size_bytes.saturating_sub(extra)
    }

    pub fn download_spec(&self, paths: &LibraryPaths) -> DownloadSpec {
        DownloadSpec {
            url: self.url(),
            sha256: self.sha256.to_string(),
            size: self.primary_size_bytes(),
            dest: model_path(paths, self),
        }
    }

    pub fn download_specs(&self, paths: &LibraryPaths) -> Vec<DownloadSpec> {
        let mut specs = Vec::with_capacity(1 + self.additional_shards.len());
        specs.push(self.download_spec(paths));
        for shard in self.additional_shards {
            specs.push(DownloadSpec {
                url: format!(
                    "https://huggingface.co/{}/resolve/{}/{}",
                    self.repo, self.revision, shard.file
                ),
                sha256: shard.sha256.to_string(),
                size: shard.size_bytes,
                dest: paths.models_dir().join(shard.file),
            });
        }
        specs
    }

    pub fn all_managed_specs(&self, paths: &LibraryPaths) -> Vec<DownloadSpec> {
        let mut specs = self.download_specs(paths);
        if let Some(optional) = self.optional_draft_file {
            specs.push(optional.download_spec(paths));
        }
        specs
    }

    pub fn effective_draft_spec_kind(&self) -> Option<DraftSpecKind> {
        self.draft_spec_kind
            .or_else(|| self.draft_file.map(|_| DraftSpecKind::DFlash2))
    }
}

pub const PREVIOUS_COMPACT_FALLBACK_ID: &str = "qwen3.5-0.8b";
pub const COMPACT_FALLBACK_ID: &str = "qwen3.5-2b-lokalbot-v4";
pub const PREVIOUS_DEFAULT_THINK_ID: &str = "qwen3.5-4b";
pub const DEFAULT_THINK_ID: &str = "qwen3.5-4b-lokalbot-v4";
pub const LIVE_QWEN4_MODEL_ID: &str = "qwen4-35b-a3b";
pub const RECOMMENDED_SUMMARIZATION_ID: &str = LIVE_QWEN4_MODEL_ID;
pub const PREVIOUS_QUALITY_AUTOCOMPLETE_ID: &str = "gemma4-e2b-base-q6";
pub const PREVIOUS_V4_QUALITY_AUTOCOMPLETE_ID: &str = "gemma4-e2b-lokalbot-v4";
pub const QUALITY_AUTOCOMPLETE_ID: &str = "gemma4-e2b-lokalbot-v4-q5";
pub const LIGHTWEIGHT_AUTOCOMPLETE_ID: &str = "lfm2.5-1.2b-instruct";
pub const EMBEDDING_ID: &str = "embeddinggemma-2-q8";
pub const EMBEDDING_MODEL_ID: &str = EMBEDDING_ID;
pub const EMBEDDING_DIMENSIONS: usize = 768;

const KEYSTROKE_SCALE_MAX_GB: f64 = 7.0;

#[allow(clippy::too_many_arguments)]
const fn text(
    id: &'static str,
    display_name: &'static str,
    repo: &'static str,
    revision: &'static str,
    file: &'static str,
    quant: &'static str,
    size_bytes: u64,
    sha256: &'static str,
    blurb: &'static str,
    think: bool,
    autocomplete: bool,
) -> ModelEntry {
    ModelEntry {
        id,
        display_name,
        repo,
        revision,
        file,
        quant,
        size_bytes,
        sha256,
        additional_shards: &[],
        draft_file: None,
        draft_spec_kind: None,
        optional_draft_file: None,
        blurb,
        kind: ModelKind::Text,
        think,
        autocomplete,
        legacy: false,
        license: None,
        request_overrides: &[],
        no_reasoning_control: false,
        default_thinking_off: false,
        custom_url: None,
    }
}

static CATALOG: [ModelEntry; 22] = [
    ModelEntry {
        license: Some("Apache 2.0"),
        default_thinking_off: true,
        draft_file: Some("mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf"),
        draft_spec_kind: Some(DraftSpecKind::Mtp),
        optional_draft_file: Some(OptionalModelFile {
            repo: "stevyhacker/Qwen3.5-4B-LokalBot-GGUF",
            revision: "785b4d5d8f97943c28411eb706a49321d5b9dd9a",
            file: "mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf",
            size_bytes: 607_067_488,
            sha256: "8aaa0659add1fbcf8f58cda5c237e03058b04b80270dba8ceb781bd5155dfd63",
        }),
        ..text(
            DEFAULT_THINK_ID,
            "Qwen3.5 4B (LokalBot v4)",
            "stevyhacker/Qwen3.5-4B-LokalBot-GGUF",
            "b7c9e3308abcf996350e35c9dc97d9590bf6a00a",
            "Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf",
            "Q4_K_M",
            2_741_241_952,
            "678f3d49c92ece8cd9425bad9e30cd626d35149b00f5dc2b661cb78ad9346ab0",
            "Default Think model fine-tuned for LokalBot notes, memory, and Ask. 16 GB RAM.",
            true,
            false,
        )
    },
    ModelEntry {
        license: Some("Apache 2.0"),
        default_thinking_off: true,
        ..text(
            COMPACT_FALLBACK_ID,
            "Qwen3.5 2B (LokalBot v4)",
            "stevyhacker/Qwen3.5-2B-LokalBot-GGUF",
            "4efd3b4d7fa1ac2cfea6b5e5bcbfec7d5ae87959",
            "Qwen3.5-2B-LokalBot-v4-Q4_K_M.gguf",
            "Q4_K_M",
            1_285_208_032,
            "034cc622fa591ed3244a32443c0f7800e938c3d3c46b82a49e968d3e188157e2",
            "Lightweight Think model fine-tuned for LokalBot notes, memory, and Ask. 8 GB RAM.",
            true,
            false,
        )
    },
    text(
        "gemma4-12b",
        "Gemma 4 12B",
        "unsloth/gemma-4-12B-it-GGUF",
        "d997c805aafe035a8024f961c6e1afd6b30d79a5",
        "gemma-4-12b-it-Q4_K_M.gguf",
        "Q4_K_M",
        7_121_860_000,
        "43fec98c5102b1c446b4ddd0a9439f1db3a2e1f2e0b8cd143ce1ea619a9403d6",
        "Multimodal-family summary option for screenshot and slide workflows.",
        true,
        false,
    ),
    ModelEntry {
        license: Some("Apache 2.0"),
        request_overrides: &[("min_p", 0.0), ("top_k", 20.0)],
        additional_shards: &[
            ModelShard {
                file: "Qwen4-35B-A3B-Q4_K_M-00002-of-00003.gguf",
                size_bytes: 27_989_660_224,
                sha256: "5adee87dac6970b651dae0221d822f8ffbe99f3dbd49b9f654c750ae091a0634",
            },
            ModelShard {
                file: "Qwen4-35B-A3B-Q4_K_M-00003-of-00003.gguf",
                size_bytes: 4_897_230_240,
                sha256: "70d8ede707bb6c36bdd91c3d728b76378e61a991177cdcc7b65bee70dde5f5e7",
            },
        ],
        ..text(
            LIVE_QWEN4_MODEL_ID,
            "Qwen4 35B-A3B",
            "ggml-org/Qwen4-35B-A3B-GGUF",
            "06c1bf24df22f0045948928730f4ac8169a81f30",
            "Qwen4-35B-A3B-Q4_K_M-00001-of-00003.gguf",
            "Q4_K_M",
            32_897_838_496,
            "3541f3a49fa532033534566924d059f408365636fb0bb7e43743e3a1868e972c",
            "High-performance local option; ~3B active, ~23 GB in VRAM (lazy PLE on disk). Needs a 24-32 GB GPU or 32 GB+ RAM.",
            true,
            false,
        )
    },
    ModelEntry {
        license: Some("Apache 2.0"),
        additional_shards: &[ModelShard {
            file: "dflash-Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf",
            size_bytes: 1_883_980_192,
            sha256: "f60ab6dee1087d830cea161e8b9aa0190fe4e1dd857a78caa892aa2664f461d2",
        }],
        draft_file: Some("dflash-Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf"),
        draft_spec_kind: Some(DraftSpecKind::DFlash2),
        ..text(
            "muse-glimmer-1.5-30b",
            "Muse Glimmer 1.5 30B",
            "meta-models/Muse-Glimmer-1.5-30B-GGUF",
            "916bf4e6737f6e99751310a7d4c569f21da516aa",
            "Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf",
            "INT4-Q4_K",
            17_570_253_632,
            "ded20b3bb3e98b9872a53e6e4c59b4b2e4c77d793c9559ac5c534d415addeb91",
            "30B dense model with DFlash-2 speculative drafter (~19 GB VRAM). Strong real-meeting notes. Needs a 24 GB GPU or 32 GB+ RAM.",
            true,
            false,
        )
    },
    ModelEntry {
        license: Some("Apache 2.0"),
        ..text(
            "inkling-2-mini",
            "Inkling 2 Mini",
            "ggml-org/Inkling-2-Mini-GGUF",
            "e8a2cecf0e78914f07cc27b9be711a9b2c7561d9",
            "Inkling-2-Mini-IQ4_NL.gguf",
            "IQ4_NL",
            17_627_940_768,
            "cbdf3fa9dc50a4124977980f37da4f1fa764b0cfe800d275cd43d26ce2a81af4",
            "Strong local reasoning notes, Serbian included; thinks by default, so slower. Needs a 24 GB GPU.",
            true,
            false,
        )
    },
    ModelEntry {
        license: Some("Apache 2.0"),
        ..text(
            QUALITY_AUTOCOMPLETE_ID,
            "Gemma 4 E2B (LokalBot v4)",
            "stevyhacker/Gemma-4-E2B-LokalBot-GGUF",
            "58300b1a9d5545fe8225e73e6dc72db3cb5090c4",
            "Gemma-4-E2B-LokalBot-v4-i1-Q5_K_M-pleQ4K.gguf",
            "i1-Q5_K_M",
            3_021_725_952,
            "fac8a71506ef985292edb5c1ef190ea07288a6cca2aba0428b07d0f5feefbdf4",
            "Default autocomplete model fine-tuned for LokalBot completions and memory grounding. 16 GB+ RAM.",
            false,
            true,
        )
    },
    ModelEntry {
        license: Some("LFM Open License v1.0"),
        ..text(
            LIGHTWEIGHT_AUTOCOMPLETE_ID,
            "LFM2.5 1.2B Instruct",
            "unsloth/LFM2.5-1.2B-Instruct-GGUF",
            "bf1ebe055f24ddd24f3622d933a63b42606773f3",
            "LFM2.5-1.2B-Instruct-Q4_K_M.gguf",
            "Q4_K_M",
            730_895_584,
            "856aeee6d85ac684b1db8dee48795b44fc06731ecda03aee36ece682413a9b9a",
            "Lightweight, English-first autocomplete alternative. Under 1 GB.",
            false,
            true,
        )
    },
    ModelEntry {
        legacy: true,
        ..text(
            PREVIOUS_DEFAULT_THINK_ID,
            "Qwen3.5 4B",
            "unsloth/Qwen3.5-4B-GGUF",
            "e87f176479d0855a907a41277aca2f8ee7a09523",
            "Qwen3.5-4B-Q4_K_M.gguf",
            "Q4_K_M",
            2_740_937_888,
            "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4",
            "Stock Qwen3.5 4B baseline for local summaries and long context. 16 GB RAM.",
            true,
            false,
        )
    },
    ModelEntry {
        legacy: true,
        ..text(
            "qwen3.6-35b-a3b",
            "Qwen3.6 35B-A3B",
            "unsloth/Qwen3.6-35B-A3B-GGUF",
            "a483e9e6cbd595906af30beda3187c2663a1118c",
            "Qwen3.6-35B-A3B-UD-IQ4_XS.gguf",
            "UD-IQ4_XS",
            17_730_509_792,
            "649d7508507b84638732c4f52c24c8b15843c6dca2f3ff793ae07c14a67ebbb3",
            "Previous 35B MoE option (~3B active), superseded by Qwen4 35B-A3B. 32 GB+ RAM.",
            true,
            false,
        )
    },
    ModelEntry {
        legacy: true,
        ..text(
            "qwen3.6-27b",
            "Qwen3.6 27B",
            "unsloth/Qwen3.6-27B-GGUF",
            "82d411acf4a06cfb8d9b073a5211bf410bfc29bf",
            "Qwen3.6-27B-Q4_K_M.gguf",
            "Q4_K_M",
            16_817_244_384,
            "5ed60d0af4650a854b1755bd392f9aef4872643dc25a254bc68043fa638392a0",
            "Legacy dense summary option. Best on 32 GB+ RAM.",
            true,
            false,
        )
    },
    ModelEntry {
        legacy: true,
        default_thinking_off: true,
        ..text(
            PREVIOUS_COMPACT_FALLBACK_ID,
            "Qwen3.5 0.8B",
            "unsloth/Qwen3.5-0.8B-GGUF",
            "6ab461498e2023f6e3c1baea90a8f0fe38ab64d0",
            "Qwen3.5-0.8B-Q4_K_M.gguf",
            "Q4_K_M",
            532_517_120,
            "bd258782e35f7f458f8aced1adc053e6e92e89bc735ba3be89d38a06121dc517",
            "Previous tiny lightweight fallback for short meetings and 8 GB PCs.",
            true,
            false,
        )
    },
    ModelEntry {
        legacy: true,
        ..text(
            "qwen3.5-2b",
            "Qwen3.5 2B",
            "unsloth/Qwen3.5-2B-GGUF",
            "f6d5376be1edb4d416d56da11e5397a961aca8ae",
            "Qwen3.5-2B-Q4_K_M.gguf",
            "Q4_K_M",
            1_280_835_840,
            "aaf42c8b7c3cab2bf3d69c355048d4a0ee9973d48f16c731c0520ee914699223",
            "Lightweight multilingual option. Any PC.",
            true,
            true,
        )
    },
    ModelEntry {
        legacy: true,
        license: Some("Apache 2.0"),
        ..text(
            PREVIOUS_V4_QUALITY_AUTOCOMPLETE_ID,
            "Gemma 4 E2B (LokalBot v4, Q6)",
            "stevyhacker/Gemma-4-E2B-LokalBot-GGUF",
            "e089648312aee558514a13dbbd4efb19a0b3eb25",
            "Gemma-4-E2B-LokalBot-v4-i1-Q6_K.gguf",
            "i1-Q6_K",
            3_845_323_008,
            "ea8c01dd28abaae0a6664eb9c1324f6bf6cd0ffef99dace496510f7cceb40581",
            "Higher-bit Q6_K variant of Gemma 4 E2B (LokalBot v4). 16 GB+ RAM.",
            false,
            true,
        )
    },
    ModelEntry {
        legacy: true,
        license: Some("Apache 2.0"),
        ..text(
            PREVIOUS_QUALITY_AUTOCOMPLETE_ID,
            "Gemma 4 E2B Base (Autocomplete)",
            "mradermacher/gemma-4-E2B-i1-GGUF",
            "a9bf638e53783fc93778f357cc5c672eab5393b1",
            "gemma-4-E2B.i1-Q6_K.gguf",
            "i1-Q6_K",
            3_845_328_608,
            "20f49b221691c71d955e1d5a840b6e26329db4a5e1626f702fa4226e80a9c629",
            "Stock Gemma 4 E2B Base autocomplete baseline. 16 GB+ RAM.",
            false,
            true,
        )
    },
    ModelEntry {
        legacy: true,
        ..text(
            "gemma4-e4b-q5-xl",
            "Gemma 4 E4B (Q5 XL)",
            "unsloth/gemma-4-E4B-it-GGUF",
            "0720adb23527c2cd5ea01d1db067cd960327fdac",
            "gemma-4-E4B-it-UD-Q5_K_XL.gguf",
            "UD-Q5_K_XL",
            6_656_152_736,
            "5fb55145c335edd0c2e0cdd7505ed1557cd346787449479be65094c6f5b016c6",
            "Higher-capacity autocomplete option (Q5 XL quant). 16 GB+ RAM.",
            false,
            true,
        )
    },
    ModelEntry {
        legacy: true,
        ..text(
            "lfm2.5-8b-a1b",
            "LFM2.5 8B (MoE)",
            "LiquidAI/LFM2.5-8B-A1B-GGUF",
            "dfd5fdcad7a1c0d31473fb4ca443b8befbacddf0",
            "LFM2.5-8B-A1B-Q4_K_M.gguf",
            "Q4_K_M",
            5_155_564_768,
            "4923ec14f06b968b74d663e5949867d2d9c3bf13a20b8be1a9f9af39989b2bb0",
            "Fast meeting summaries; ~1B active. 16 GB RAM.",
            true,
            false,
        )
    },
    ModelEntry {
        legacy: true,
        ..text(
            "gemma4-e4b",
            "Gemma 4 E4B (Legacy)",
            "unsloth/gemma-4-E4B-it-GGUF",
            "0720adb23527c2cd5ea01d1db067cd960327fdac",
            "gemma-4-E4B-it-Q4_K_M.gguf",
            "Q4_K_M",
            4_977_169_568,
            "519b9793ed6ce0ff530f1b7c96e848e08e49e7af4d57bb97f76215963a54146d",
            "Legacy edge-optimized option. 16 GB RAM.",
            true,
            false,
        )
    },
    ModelEntry {
        legacy: true,
        request_overrides: &[
            ("temperature", 0.1),
            ("top_k", 50.0),
            ("repeat_penalty", 1.1),
        ],
        ..text(
            "lfm2.5-2.6b",
            "LFM2.5 2.6B Reasoning",
            "LiquidAI/LFM2.5-2.6B-GGUF",
            "b22e29ebf6249a8c9fcdda36914743e9980595c4",
            "LFM2.5-2.6B-Q4_K_M.gguf",
            "Q4_K_M",
            1_674_454_848,
            "79fdf00351b46cf26f020aead28d01889886be87c55fa0eb907e6f9b00bfee14",
            "Experimental compact reasoning model for summaries and extraction. 16 GB RAM.",
            true,
            false,
        )
    },
    ModelEntry {
        legacy: true,
        ..text(
            "granite-4.1-3b",
            "Granite 4.1 3B (Experimental)",
            "ibm-granite/granite-4.1-3b-GGUF",
            "ab4701481089b58a082ef63cc1cee738887293ff",
            "granite-4.1-3b-Q4_K_M.gguf",
            "Q4_K_M",
            2_099_501_664,
            "662b0626cd58f443baea23559b469df6576a81d349649c59413b36a9fb32eb29",
            "Experimental 3B Think model for summaries, extraction, and JSON. 16 GB RAM.",
            true,
            false,
        )
    },
    ModelEntry {
        legacy: true,
        request_overrides: &[("temperature", 0.05)],
        no_reasoning_control: true,
        ..text(
            "ministral-3-3b-instruct-2512",
            "Ministral 3 3B Instruct (Experimental)",
            "mistralai/Ministral-3-3B-Instruct-2512-GGUF",
            "eb599d408350ea2bb60452cb86be7c7b2fc28227",
            "Ministral-3-3B-Instruct-2512-Q4_K_M.gguf",
            "Q4_K_M",
            2_147_023_008,
            "9ed150d4367e68df0ac8e1540f6ddc65b42d0ee26378329d1ecbca60f93fc5f8",
            "Experimental 3B Think model with native JSON and long context. 16 GB RAM.",
            true,
            false,
        )
    },
    ModelEntry {
        kind: ModelKind::Embedding,
        ..text(
            EMBEDDING_ID,
            "EmbeddingGemma 2",
            "ggml-org/embeddinggemma-2-GGUF",
            "bfcd298762cc34d0357ece5ebdd31791a3a374d8",
            "embeddinggemma-2-Q8_0.gguf",
            "Q8_0",
            309_855_456,
            "2188ac1deca4b77dffefd603c2776a9d76d9d74ec01841392982ebb840b09135",
            "Search by meaning across your meetings.",
            false,
            false,
        )
    },
];

pub const LIVE_MODEL_ID: &str = "qwen3.5-2b";
pub const LIVE_PROJECTOR_ID: &str = "qwen3.5-2b-mmproj";

pub static LIVE_PROJECTOR: ModelEntry = ModelEntry {
    kind: ModelKind::Projector,
    custom_url: Some(
        "https://huggingface.co/unsloth/Qwen3.5-2B-GGUF/resolve/f6d5376be1edb4d416d56da11e5397a961aca8ae/mmproj-F16.gguf",
    ),
    ..text(
        LIVE_PROJECTOR_ID,
        "Qwen3.5 2B vision projector",
        "unsloth/Qwen3.5-2B-GGUF",
        "f6d5376be1edb4d416d56da11e5397a961aca8ae",
        "Qwen3.5-2B-mmproj-F16.gguf",
        "F16",
        668_227_264,
        "7035e9cb8d7c6a9681d07eef9a364783e86ea4cd73faab2eabb4f43a101830c7",
        "Interpret live window frames on this computer.",
        false,
        false,
    )
};

pub const LIVE_QWEN4_PROJECTOR_ID: &str = "qwen4-35b-a3b-mmproj";

pub static LIVE_QWEN4_PROJECTOR: ModelEntry = ModelEntry {
    kind: ModelKind::Projector,
    ..text(
        LIVE_QWEN4_PROJECTOR_ID,
        "Qwen4 35B-A3B vision projector",
        "ggml-org/Qwen4-35B-A3B-GGUF",
        "06c1bf24df22f0045948928730f4ac8169a81f30",
        "mmproj-Qwen4-35B-A3B-Q8_0.gguf",
        "Q8_0",
        614_194_208,
        "a9a7a9f782a7865bf7df063814d0c7914d4c726979c397f9bcad7bd8a79cc491",
        "Interpret live window frames on this computer.",
        false,
        false,
    )
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LivePair {
    Compact,
    Qwen4,
}

impl LivePair {
    pub fn entries(self) -> [&'static ModelEntry; 2] {
        let (id, projector) = match self {
            Self::Compact => (LIVE_MODEL_ID, &LIVE_PROJECTOR),
            Self::Qwen4 => (LIVE_QWEN4_MODEL_ID, &LIVE_QWEN4_PROJECTOR),
        };
        [entry(id).expect("live model in catalog"), projector]
    }

    pub fn select(
        preference: lokalbot_core::settings::ShadowLiveModel,
        large_capable: impl FnOnce() -> bool,
        installed: impl Fn(&ModelEntry) -> bool,
    ) -> Option<Self> {
        use lokalbot_core::settings::ShadowLiveModel;
        match preference {
            ShadowLiveModel::Compact => Some(Self::Compact),
            ShadowLiveModel::Qwen4 => Some(Self::Qwen4),
            ShadowLiveModel::Automatic => {
                if Self::Qwen4.entries().into_iter().all(&installed) && large_capable() {
                    Some(Self::Qwen4)
                } else if Self::Compact.entries().into_iter().all(installed) {
                    Some(Self::Compact)
                } else {
                    None
                }
            }
        }
    }
}

pub const PROJECTOR_ID: &str = "embeddinggemma-2-mmproj-q8";

static PROJECTOR: ModelEntry = ModelEntry {
    kind: ModelKind::Projector,
    ..text(
        PROJECTOR_ID,
        "EmbeddingGemma 2 image and audio projector",
        "ggml-org/embeddinggemma-2-GGUF",
        "bfcd298762cc34d0357ece5ebdd31791a3a374d8",
        "mmproj-embeddinggemma-2-Q8_0.gguf",
        "Q8_0",
        554_821_024,
        "c4a8a52691ecef40618438928bdf9e68379b854e24166f292592353db0aab64f",
        "Search files and saved screens by what they show.",
        false,
        false,
    )
};

pub fn projector_entry() -> &'static ModelEntry {
    &PROJECTOR
}

pub fn catalog() -> &'static [ModelEntry] {
    &CATALOG
}

static CUSTOM: parking_lot::RwLock<Vec<&'static ModelEntry>> = parking_lot::RwLock::new(Vec::new());
static CUSTOM_MADE: parking_lot::Mutex<Vec<&'static ModelEntry>> =
    parking_lot::Mutex::new(Vec::new());

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredEntry {
    id: String,
    display_name: String,
    file_name: String,
    url: String,
    sha256: Option<String>,
    size_bytes: Option<i64>,
    #[serde(rename = "sizeGB", default)]
    size_gb: f64,
    #[serde(default)]
    blurb: String,
}

fn normalized_sha256(candidate: &str) -> Option<String> {
    let digest = candidate.to_lowercase();
    (digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit())).then_some(digest)
}

fn leaked(text: &str) -> &'static str {
    Box::leak(text.to_string().into_boxed_str())
}

fn custom_entry(stored: StoredEntry) -> Option<ModelEntry> {
    let name = stored.file_name.trim();
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\']) {
        return None;
    }
    let (url, fragment) = stored
        .url
        .split_once('#')
        .map_or((stored.url.as_str(), None), |(url, f)| (url, Some(f)));
    let sha256 = stored
        .sha256
        .as_deref()
        .and_then(normalized_sha256)
        .or_else(|| {
            fragment?
                .strip_prefix("sha256=")
                .and_then(normalized_sha256)
        })
        .unwrap_or_default();
    let size_bytes = stored
        .size_bytes
        .filter(|size| *size > 0)
        .map(|size| size as u64)
        .or_else(|| {
            (!sha256.is_empty() && stored.size_gb.is_finite() && stored.size_gb > 0.0)
                .then(|| (stored.size_gb * 1e9).round() as u64)
        })
        .unwrap_or(0);
    Some(ModelEntry {
        id: leaked(&stored.id),
        display_name: leaked(&stored.display_name),
        repo: "",
        revision: "",
        file: leaked(name),
        quant: "",
        size_bytes,
        sha256: leaked(&sha256),
        additional_shards: &[],
        draft_file: None,
        draft_spec_kind: None,
        optional_draft_file: None,
        blurb: leaked(&stored.blurb),
        kind: ModelKind::Text,
        think: true,
        autocomplete: true,
        legacy: false,
        license: None,
        request_overrides: &[],
        no_reasoning_control: false,
        default_thinking_off: false,
        custom_url: Some(leaked(url)),
    })
}

pub fn set_custom(records: &[serde_json::Value]) {
    let mut made = CUSTOM_MADE.lock();
    let mut custom = Vec::new();
    for record in records {
        let Some(stored) = serde_json::from_value::<StoredEntry>(record.clone()).ok() else {
            continue;
        };
        if CATALOG.iter().any(|e| e.id == stored.id) {
            continue;
        }
        let Some(entry) = custom_entry(stored) else {
            continue;
        };
        let known = made.iter().find(|m| ***m == entry).copied();
        let entry = known.unwrap_or_else(|| {
            let entry: &'static ModelEntry = Box::leak(Box::new(entry));
            made.push(entry);
            entry
        });
        custom.push(entry);
    }
    *CUSTOM.write() = custom;
}

pub fn custom_entries() -> Vec<&'static ModelEntry> {
    CUSTOM.read().clone()
}

pub fn all_entries() -> impl Iterator<Item = &'static ModelEntry> {
    CATALOG.iter().chain(custom_entries())
}

pub fn entry(id: &str) -> Option<&'static ModelEntry> {
    if id == LIVE_QWEN4_PROJECTOR_ID {
        return Some(&LIVE_QWEN4_PROJECTOR);
    }
    if id == LIVE_PROJECTOR_ID {
        return Some(&LIVE_PROJECTOR);
    }
    if id == PROJECTOR_ID {
        return Some(&PROJECTOR);
    }
    CATALOG
        .iter()
        .find(|e| e.id == id)
        .or_else(|| CUSTOM.read().iter().find(|e| e.id == id).copied())
}

pub fn custom_removal_blocker(
    id: &str,
    settings: &lokalbot_core::Settings,
    downloaded: bool,
) -> Option<String> {
    let mut roles = Vec::new();
    if settings.built_in_model_id == id {
        roles.push("Think");
    }
    if settings.cotyping_built_in_model_id == id {
        roles.push("Autocomplete");
    }
    if settings.dictation_composition_built_in_model_id == id {
        roles.push("Dictation composition");
    }
    if !roles.is_empty() {
        return Some(format!(
            "Assigned to {}. Choose another model there first.",
            roles.join(", ")
        ));
    }
    downloaded.then(|| "Remove its download in Model storage first.".to_string())
}

pub fn adopt_default_autocomplete(settings: &mut lokalbot_core::Settings) -> bool {
    if settings.autocomplete_default_adopted {
        return false;
    }
    settings.autocomplete_default_adopted = true;
    let unused_default = settings.cotyping_built_in_model_id == LIGHTWEIGHT_AUTOCOMPLETE_ID
        && !settings.cotyping_enabled
        && settings.built_in_model_id != COMPACT_FALLBACK_ID
        && settings.built_in_model_id != PREVIOUS_COMPACT_FALLBACK_ID;
    if unused_default {
        settings.cotyping_built_in_model_id = QUALITY_AUTOCOMPLETE_ID.to_string();
    }
    true
}

pub fn embedding_entry() -> &'static ModelEntry {
    entry(EMBEDDING_ID).expect("the embedder is in the catalog")
}

pub fn think_entries() -> impl Iterator<Item = &'static ModelEntry> {
    all_entries()
        .filter(|e| e.kind == ModelKind::Text && (e.custom_url.is_some() || (e.think && !e.legacy)))
}

pub fn visible_think_entries<'a>(
    keeping: Option<&'a str>,
    installed: &'a [String],
) -> impl Iterator<Item = &'static ModelEntry> + 'a {
    all_entries().filter(move |e| {
        e.kind == ModelKind::Text
            && (keeping == Some(e.id)
                || e.custom_url.is_some()
                || (e.think && (!e.legacy || installed.iter().any(|id| id == e.id))))
    })
}

pub fn autocomplete_entries(keeping: Option<&str>) -> impl Iterator<Item = &'static ModelEntry> {
    let keeping = keeping.map(str::to_string);
    all_entries().filter(move |e| {
        e.kind == ModelKind::Text
            && (keeping.as_deref() == Some(e.id)
                || e.custom_url.is_some()
                || (e.autocomplete && !e.legacy && e.size_gb() < KEYSTROKE_SCALE_MAX_GB))
    })
}

pub fn visible_autocomplete_entries<'a>(
    keeping: Option<&'a str>,
    installed: &'a [String],
) -> impl Iterator<Item = &'static ModelEntry> + 'a {
    all_entries().filter(move |e| {
        e.kind == ModelKind::Text
            && (keeping == Some(e.id)
                || e.custom_url.is_some()
                || (e.autocomplete
                    && e.size_gb() < KEYSTROKE_SCALE_MAX_GB
                    && (!e.legacy || installed.iter().any(|id| id == e.id))))
    })
}

pub fn download_spec(paths: &LibraryPaths, entry: &ModelEntry) -> DownloadSpec {
    entry.download_spec(paths)
}

pub fn download_specs(paths: &LibraryPaths, entry: &ModelEntry) -> Vec<DownloadSpec> {
    entry.download_specs(paths)
}

pub fn download_model(
    paths: &LibraryPaths,
    entry: &ModelEntry,
    cancel: &std::sync::atomic::AtomicBool,
    progress: &mut dyn FnMut(u64, u64),
) -> anyhow::Result<()> {
    let specs = entry.download_specs(paths);
    download::download_all(&specs, cancel, progress)
}

pub fn model_path(paths: &LibraryPaths, entry: &ModelEntry) -> PathBuf {
    paths.models_dir().join(entry.file)
}

pub fn draft_model_path(model_path: &Path, model_id: &str) -> Option<PathBuf> {
    let matched = entry(model_id).or_else(|| {
        let name = model_path.file_name()?.to_str()?;
        CATALOG.iter().find(|e| e.file == name)
    })?;
    let draft_file = matched.draft_file?;
    let candidate = model_path.parent()?.join(draft_file);
    if !candidate.is_file() {
        return None;
    }
    if let Some(optional) = matched.optional_draft_file
        && optional.file == draft_file
        && !verify_optional_draft(&candidate, optional.size_bytes, optional.sha256)
    {
        log::warn!(
            "ignoring invalid optional draft {} for {}",
            optional.file,
            matched.id
        );
        return None;
    }
    Some(candidate)
}

pub fn is_optional_draft(model_path: &Path, model_id: &str, draft_path: &Path) -> bool {
    let Some(name) = draft_path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let matched = entry(model_id).or_else(|| {
        let file = model_path.file_name()?.to_str()?;
        CATALOG.iter().find(|e| e.file == file)
    });
    matched
        .and_then(|e| e.optional_draft_file)
        .is_some_and(|opt| opt.file == name)
}

pub fn verify_optional_draft(path: &Path, size_bytes: u64, expected_sha256: &str) -> bool {
    if size_bytes == 0 || !has_size_and_magic(path, size_bytes) {
        return false;
    }
    let sidecar = download::sidecar_path(path);
    if let Some(digest) = download::read_sidecar(path) {
        if !digest.eq_ignore_ascii_case(expected_sha256) {
            return false;
        }
        if let (Ok(draft_mtime), Ok(sidecar_mtime)) = (
            std::fs::metadata(path).and_then(|m| m.modified()),
            std::fs::metadata(&sidecar).and_then(|m| m.modified()),
        ) && draft_mtime < sidecar_mtime
        {
            return true;
        }
    }
    let Ok(digest) = download::sha256_file(path, None) else {
        return false;
    };
    if !digest.eq_ignore_ascii_case(expected_sha256) {
        let _ = std::fs::remove_file(&sidecar);
        return false;
    }
    let _ = download::write_sidecar(path, &digest);
    true
}

pub fn draft_spec_kind(model_id: &str, draft_model_path: Option<&Path>) -> Option<DraftSpecKind> {
    let draft_path = draft_model_path?;
    if let Some(found) = entry(model_id)
        && let Some(kind) = found.effective_draft_spec_kind()
    {
        return Some(kind);
    }
    if let Some(name) = draft_path.file_name().and_then(|n| n.to_str()) {
        if let Some(matched) = CATALOG.iter().find(|e| e.draft_file == Some(name)) {
            return matched.effective_draft_spec_kind();
        }
        if name.to_ascii_lowercase().starts_with("mtp-") {
            return Some(DraftSpecKind::Mtp);
        }
    }
    Some(DraftSpecKind::DFlash2)
}

pub fn is_downloaded(paths: &LibraryPaths, entry: &ModelEntry) -> bool {
    entry.download_specs(paths).iter().all(|spec| {
        if !has_size_and_magic(&spec.dest, spec.size) {
            return false;
        }
        match download::read_sidecar(&spec.dest) {
            Some(digest) => digest.eq_ignore_ascii_case(&spec.sha256),
            None => true,
        }
    })
}

pub fn verify_downloaded(paths: &LibraryPaths, entry: &ModelEntry) -> anyhow::Result<bool> {
    for spec in entry.download_specs(paths) {
        if !has_size_and_magic(&spec.dest, spec.size) {
            return Ok(false);
        }
        if let Some(digest) = download::read_sidecar(&spec.dest) {
            if !digest.eq_ignore_ascii_case(&spec.sha256) {
                return Ok(false);
            }
            continue;
        }
        let digest = download::sha256_file(&spec.dest, None)?;
        if !digest.eq_ignore_ascii_case(&spec.sha256) {
            return Ok(false);
        }
        download::write_sidecar(&spec.dest, &digest)?;
    }
    Ok(true)
}

pub fn has_any_local_files(paths: &LibraryPaths, entry: &ModelEntry) -> bool {
    entry
        .all_managed_specs(paths)
        .iter()
        .any(|spec| spec.dest.exists() || download::with_suffix(&spec.dest, ".part").exists())
}

pub fn delete_model(paths: &LibraryPaths, entry: &ModelEntry) -> std::io::Result<()> {
    for spec in entry.all_managed_specs(paths) {
        for file in [
            spec.dest.clone(),
            download::sidecar_path(&spec.dest),
            download::with_suffix(&spec.dest, ".part"),
            download::with_suffix(&spec.dest, ".part.json"),
        ] {
            match std::fs::remove_file(&file) {
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err),
                _ => {}
            }
        }
    }
    Ok(())
}

fn has_size_and_magic(path: &Path, size: u64) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    meta.len() == size && looks_like_gguf(path)
}

pub fn looks_like_gguf(path: &Path) -> bool {
    let mut magic = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_ok()
        && &magic == b"GGUF"
}

pub const DEFAULT_TRANSCRIBE_ID: &str = "qwen3-asr-1.7b-lokalbot-v5";
pub const LIGHTWEIGHT_TRANSCRIBE_ID: &str = "qwen3-asr-0.6b-lokalbot-v1";
pub const PREVIOUS_LOKALBOT_ACCURACY_TRANSCRIBE_ID: &str = "qwen3-asr-1.7b-lokalbot-v3";
pub const PREVIOUS_ACCURACY_TRANSCRIBE_ID: &str = "qwen3-asr-1.7b";
pub const PREVIOUS_COMPACT_TRANSCRIBE_ID: &str = "qwen3-asr-0.6b";
const DEFAULT_TRANSCRIBE_BYTES: u64 = 2_520_744_608;
const LIGHTWEIGHT_TRANSCRIBE_BYTES: u64 = 1_019_141_824;

#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub transcribe: &'static str,
    pub think: &'static str,
    pub autocomplete: &'static str,
}

pub const PRESETS: [Preset; 2] = [
    Preset {
        id: "balanced",
        name: "Balanced local",
        description: "Balanced local models for everyday work.",
        transcribe: DEFAULT_TRANSCRIBE_ID,
        think: DEFAULT_THINK_ID,
        autocomplete: QUALITY_AUTOCOMPLETE_ID,
    },
    Preset {
        id: "lightweight",
        name: "Lightweight local",
        description: "Smaller downloads and a lighter memory footprint.",
        transcribe: LIGHTWEIGHT_TRANSCRIBE_ID,
        think: COMPACT_FALLBACK_ID,
        autocomplete: LIGHTWEIGHT_AUTOCOMPLETE_ID,
    },
];

impl Preset {
    pub fn missing_bytes(&self, paths: &LibraryPaths) -> u64 {
        let mut ids = vec![self.think, self.autocomplete];
        ids.dedup();
        ids.iter()
            .filter_map(|id| entry(id))
            .filter(|e| !is_downloaded(paths, e))
            .map(|e| e.size_bytes)
            .sum()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DefaultModelUpgradeRole {
    Transcribe,
    Think,
    Autocomplete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultModelUpgradeItem {
    pub role: DefaultModelUpgradeRole,
    pub token: String,
    pub target_id: &'static str,
    pub target_name: &'static str,
    pub download_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultModelUpgradeOffer {
    pub items: Vec<DefaultModelUpgradeItem>,
}

impl DefaultModelUpgradeOffer {
    pub fn total_download_bytes(&self) -> u64 {
        self.items.iter().map(|item| item.download_bytes).sum()
    }

    pub fn transcribe_target(&self) -> Option<&'static str> {
        self.items
            .iter()
            .find(|item| item.role == DefaultModelUpgradeRole::Transcribe)
            .map(|item| item.target_id)
    }

    pub fn think_target(&self) -> Option<&'static str> {
        self.items
            .iter()
            .find(|item| item.role == DefaultModelUpgradeRole::Think)
            .map(|item| item.target_id)
    }

    pub fn autocomplete_target(&self) -> Option<&'static str> {
        self.items
            .iter()
            .find(|item| item.role == DefaultModelUpgradeRole::Autocomplete)
            .map(|item| item.target_id)
    }

    pub fn dismissed_tokens(stored: &str) -> std::collections::BTreeSet<String> {
        stored
            .split(',')
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .map(str::to_string)
            .collect()
    }

    pub fn merged_dismissal_key(existing: &str, offer: &Self) -> String {
        let mut tokens = Self::dismissed_tokens(existing);
        for item in &offer.items {
            tokens.insert(item.token.clone());
        }
        tokens.into_iter().collect::<Vec<_>>().join(",")
    }

    pub fn current(settings: &lokalbot_core::Settings, installed: &[String]) -> Option<Self> {
        use lokalbot_core::settings::{CotypingBackend, SummarizerBackend};

        let dismissed = Self::dismissed_tokens(&settings.dismissed_default_model_upgrade_key);
        let mut items = Vec::new();

        let transcribe_upgrade = match settings.transcription_model.as_str() {
            PREVIOUS_LOKALBOT_ACCURACY_TRANSCRIBE_ID | PREVIOUS_ACCURACY_TRANSCRIBE_ID => Some((
                DEFAULT_TRANSCRIBE_ID,
                "Qwen3-ASR 1.7B (LokalBot v5)",
                DEFAULT_TRANSCRIBE_BYTES,
            )),
            PREVIOUS_COMPACT_TRANSCRIBE_ID => Some((
                LIGHTWEIGHT_TRANSCRIBE_ID,
                "Qwen3-ASR 0.6B (LokalBot v1)",
                LIGHTWEIGHT_TRANSCRIBE_BYTES,
            )),
            _ => None,
        };
        if let Some((target_id, target_name, size_bytes)) = transcribe_upgrade {
            let token = format!("transcribe:{target_id}");
            if !dismissed.contains(&token) {
                let download_bytes = if installed.iter().any(|id| id == target_id) {
                    0
                } else {
                    size_bytes
                };
                items.push(DefaultModelUpgradeItem {
                    role: DefaultModelUpgradeRole::Transcribe,
                    token,
                    target_id,
                    target_name,
                    download_bytes,
                });
            }
        }

        let think_upgrade_id = if settings.summarizer_backend == SummarizerBackend::BuiltIn {
            match settings.built_in_model_id.as_str() {
                PREVIOUS_DEFAULT_THINK_ID => Some(DEFAULT_THINK_ID),
                PREVIOUS_COMPACT_FALLBACK_ID => Some(COMPACT_FALLBACK_ID),
                _ => None,
            }
        } else {
            None
        };
        if let Some(next_id) = think_upgrade_id
            && let Some(next_think) = entry(next_id)
        {
            let token = format!("think:{}", next_think.id);
            if !dismissed.contains(&token) {
                let download_bytes = if installed.iter().any(|id| id == next_think.id) {
                    0
                } else {
                    next_think.size_bytes
                };
                items.push(DefaultModelUpgradeItem {
                    role: DefaultModelUpgradeRole::Think,
                    token,
                    target_id: next_think.id,
                    target_name: next_think.display_name,
                    download_bytes,
                });
            }
        }

        let has_legacy_autocomplete = installed.iter().any(|id| {
            id == PREVIOUS_QUALITY_AUTOCOMPLETE_ID || id == PREVIOUS_V4_QUALITY_AUTOCOMPLETE_ID
        });
        if settings.cotyping_backend == CotypingBackend::OnDevice
            && (settings.cotyping_built_in_model_id == PREVIOUS_QUALITY_AUTOCOMPLETE_ID
                || settings.cotyping_built_in_model_id == PREVIOUS_V4_QUALITY_AUTOCOMPLETE_ID)
            && (settings.cotyping_enabled || has_legacy_autocomplete)
            && let Some(next_autocomplete) = entry(QUALITY_AUTOCOMPLETE_ID)
        {
            let token = format!("autocomplete:{}", next_autocomplete.id);
            if !dismissed.contains(&token) {
                let download_bytes = if installed.iter().any(|id| id == next_autocomplete.id) {
                    0
                } else {
                    next_autocomplete.size_bytes
                };
                items.push(DefaultModelUpgradeItem {
                    role: DefaultModelUpgradeRole::Autocomplete,
                    token,
                    target_id: next_autocomplete.id,
                    target_name: next_autocomplete.display_name,
                    download_bytes,
                });
            }
        }

        (!items.is_empty()).then_some(Self { items })
    }
}

#[cfg(test)]
mod custom_tests {
    use super::*;

    const DIGEST: &str = "aabbccddeeff00112233445566778899aabbccddeeff00112233445566778899";

    fn record(json: &str) -> Option<ModelEntry> {
        custom_entry(serde_json::from_str(json).unwrap())
    }

    #[test]
    fn a_mac_record_reads() {
        let entry = record(&format!(
            r#"{{"blurb":"Downloaded from o/r.","disablesThinking":false,"displayName":"hf-1-m.gguf","fileName":"hf-1-m.gguf","id":"hf:o/r/m.gguf","sha256":"{DIGEST}","sizeBytes":123,"sizeGB":1.5e-7,"url":"https://huggingface.co/o/r/resolve/0123456789abcdef0123456789abcdef01234567/m.gguf#sha256={DIGEST}"}}"#
        ))
        .unwrap();
        assert_eq!(entry.id, "hf:o/r/m.gguf");
        assert_eq!(entry.file, "hf-1-m.gguf");
        assert_eq!(entry.sha256, DIGEST);
        assert_eq!(entry.size_bytes, 123);
        assert_eq!(
            entry.url(),
            "https://huggingface.co/o/r/resolve/0123456789abcdef0123456789abcdef01234567/m.gguf"
        );
        assert_eq!(
            download::source_refusal(&entry.url(), entry.sha256, false),
            None
        );
    }

    #[test]
    fn older_records_recover_their_pins() {
        let entry = record(&format!(
            r#"{{"displayName":"m","fileName":"m.gguf","id":"hf:o/r/m","sizeGB":2.5,"url":"https://huggingface.co/o/r/resolve/main/m.gguf#sha256={DIGEST}","blurb":"","disablesThinking":false}}"#
        ))
        .unwrap();
        assert_eq!(entry.sha256, DIGEST);
        assert_eq!(entry.size_bytes, 2_500_000_000);
        assert_eq!(
            download::source_refusal(&entry.url(), entry.sha256, false).as_deref(),
            Some(download::UNPINNED_HUGGING_FACE_MESSAGE)
        );
    }

    #[test]
    fn a_stored_file_name_cant_leave_the_models_folder() {
        for name in ["../../evil.gguf", "a/b.gguf", "a\\\\b.gguf", "..", " "] {
            assert_eq!(
                record(&format!(
                    r#"{{"displayName":"m","fileName":"{name}","id":"x","url":"https://x.example/m"}}"#
                )),
                None,
                "{name}"
            );
        }
    }

    #[test]
    fn custom_models_join_the_pickers_and_catalog_ids_stay_pinned() {
        let added = serde_json::json!({
            "id": "hf:o/r/custom.gguf", "displayName": "Custom", "fileName": "custom.gguf",
            "url": "https://huggingface.co/o/r/resolve/main/custom.gguf",
            "sizeGB": 9.0, "blurb": "", "disablesThinking": false
        });
        let shadow = serde_json::json!({
            "id": DEFAULT_THINK_ID, "displayName": "Fake", "fileName": "fake.gguf",
            "url": "https://x.example/fake", "sizeGB": 1.0, "blurb": "", "disablesThinking": false
        });
        set_custom(&[added.clone(), shadow]);
        assert_eq!(entry("hf:o/r/custom.gguf").unwrap().display_name, "Custom");
        assert_ne!(entry(DEFAULT_THINK_ID).unwrap().display_name, "Fake");
        assert!(think_entries().any(|e| e.id == "hf:o/r/custom.gguf"));
        assert!(autocomplete_entries(None).any(|e| e.id == "hf:o/r/custom.gguf"));
        let first = entry("hf:o/r/custom.gguf").unwrap() as *const ModelEntry;
        set_custom(&[added]);
        assert_eq!(
            entry("hf:o/r/custom.gguf").unwrap() as *const ModelEntry,
            first
        );
        set_custom(&[]);
        assert_eq!(entry("hf:o/r/custom.gguf"), None);
    }

    #[test]
    fn a_model_in_use_stays_listed() {
        let mut settings = lokalbot_core::Settings::default();
        assert_eq!(custom_removal_blocker("x", &settings, false), None);
        assert!(custom_removal_blocker("x", &settings, true).is_some());
        settings.built_in_model_id = "x".into();
        settings.cotyping_built_in_model_id = "x".into();
        assert_eq!(
            custom_removal_blocker("x", &settings, false).unwrap(),
            "Assigned to Think, Autocomplete. Choose another model there first."
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_are_well_formed() {
        let mut files = std::collections::HashSet::new();
        for e in catalog() {
            assert_eq!(e.revision.len(), 40, "{}", e.id);
            assert!(
                e.revision.chars().all(|c| c.is_ascii_hexdigit()),
                "{}",
                e.id
            );
            assert_eq!(e.sha256.len(), 64, "{}", e.id);
            assert!(e.url().starts_with("https://huggingface.co/"));
            assert!(e.file.ends_with(".gguf"));
            assert!(files.insert(e.file), "duplicate file {}", e.file);
            assert!(e.primary_size_bytes() > 0, "{}", e.id);
            let mut sum = e.primary_size_bytes();
            for shard in e.additional_shards {
                assert_eq!(shard.sha256.len(), 64, "{}/{}", e.id, shard.file);
                assert!(shard.file.ends_with(".gguf"), "{}/{}", e.id, shard.file);
                assert!(shard.size_bytes > 0, "{}/{}", e.id, shard.file);
                assert!(files.insert(shard.file), "duplicate shard {}", shard.file);
                sum += shard.size_bytes;
            }
            assert_eq!(sum, e.size_bytes, "{}", e.id);
            if let Some(optional) = e.optional_draft_file {
                assert_eq!(optional.revision.len(), 40, "{}/{}", e.id, optional.file);
                assert!(
                    optional.revision.chars().all(|c| c.is_ascii_hexdigit()),
                    "{}/{}",
                    e.id,
                    optional.file
                );
                assert_eq!(optional.sha256.len(), 64, "{}/{}", e.id, optional.file);
                assert!(
                    optional.url().starts_with("https://huggingface.co/"),
                    "{}/{}",
                    e.id,
                    optional.file
                );
                assert!(
                    optional.file.ends_with(".gguf"),
                    "{}/{}",
                    e.id,
                    optional.file
                );
                assert!(optional.size_bytes > 0, "{}/{}", e.id, optional.file);
                assert!(
                    files.insert(optional.file),
                    "duplicate optional draft {}",
                    optional.file
                );
            }
        }
        let ids: std::collections::HashSet<_> = catalog().iter().map(|e| e.id).collect();
        assert_eq!(ids.len(), catalog().len());
    }

    #[test]
    fn presets_and_pickers_follow_macos() {
        assert_eq!(entry("qwen3.5-4b").unwrap().size_bytes, 2_740_937_888);
        assert_eq!(entry(DEFAULT_THINK_ID).unwrap().size_bytes, 2_741_241_952);
        assert_eq!(
            entry(QUALITY_AUTOCOMPLETE_ID).unwrap().size_bytes,
            3_021_725_952
        );
        assert_eq!(
            entry(PREVIOUS_V4_QUALITY_AUTOCOMPLETE_ID)
                .unwrap()
                .size_bytes,
            3_845_323_008
        );
        assert_eq!(
            embedding_entry().url(),
            "https://huggingface.co/ggml-org/embeddinggemma-2-GGUF/resolve/bfcd298762cc34d0357ece5ebdd31791a3a374d8/embeddinggemma-2-Q8_0.gguf"
        );
        for preset in PRESETS {
            assert!(entry(preset.think).unwrap().think);
            assert!(entry(preset.autocomplete).unwrap().autocomplete);
        }
        assert!(!think_entries().any(|e| {
            e.id == QUALITY_AUTOCOMPLETE_ID
                || e.id == PREVIOUS_V4_QUALITY_AUTOCOMPLETE_ID
                || e.id == PREVIOUS_QUALITY_AUTOCOMPLETE_ID
                || e.id == EMBEDDING_ID
        }));
        let think: Vec<_> = think_entries().map(|e| e.id).collect();
        assert_eq!(
            think,
            vec![
                "qwen3.5-4b-lokalbot-v4",
                "qwen3.5-2b-lokalbot-v4",
                "gemma4-12b",
                "qwen4-35b-a3b",
                "muse-glimmer-1.5-30b",
                "inkling-2-mini",
            ]
        );
        let autocomplete: Vec<_> = autocomplete_entries(None).map(|e| e.id).collect();
        assert_eq!(
            autocomplete,
            vec!["gemma4-e2b-lokalbot-v4-q5", "lfm2.5-1.2b-instruct"]
        );
        for excluded in [
            DEFAULT_THINK_ID,
            COMPACT_FALLBACK_ID,
            "qwen3.5-0.8b",
            "qwen3.5-4b",
            "qwen3.5-2b",
            "lfm2.5-8b-a1b",
            "gemma4-e4b",
            "gemma4-e4b-q5-xl",
            "gemma4-e2b-lokalbot-v4",
            "gemma4-e2b-base-q6",
            "granite-4.1-3b",
            "lfm2.5-2.6b",
            "ministral-3-3b-instruct-2512",
            "gemma4-12b",
        ] {
            assert!(!autocomplete.contains(&excluded), "{excluded}");
        }
        assert!(autocomplete_entries(Some("gemma4-12b")).any(|e| e.id == "gemma4-12b"));
        let installed = vec![
            "qwen3.6-35b-a3b".to_string(),
            "gemma4-e4b-q5-xl".to_string(),
            "qwen3.5-4b".to_string(),
            "qwen3.5-2b".to_string(),
        ];
        let visible_think: Vec<_> = visible_think_entries(Some("qwen3.6-27b"), &installed)
            .map(|e| e.id)
            .collect();
        assert!(visible_think.contains(&"qwen3.6-35b-a3b"));
        assert!(visible_think.contains(&"qwen3.6-27b"));
        assert!(visible_think.contains(&"qwen3.5-4b"));
        assert!(visible_think.contains(&"qwen3.5-2b"));
        assert!(!visible_think.contains(&"gemma4-e4b-q5-xl"));
        assert!(!visible_think.contains(&"lfm2.5-8b-a1b"));

        let visible_auto: Vec<_> =
            visible_autocomplete_entries(Some("gemma4-e2b-base-q6"), &installed)
                .map(|e| e.id)
                .collect();
        assert!(visible_auto.contains(&"gemma4-e2b-base-q6"));
        assert!(visible_auto.contains(&"gemma4-e4b-q5-xl"));
        assert!(visible_auto.contains(&"qwen3.5-2b"));
        assert!(!visible_auto.contains(&"qwen3.6-35b-a3b"));
        assert!(!visible_auto.contains(&"qwen3.5-4b"));
    }

    #[test]
    fn shadow_automatic_selects_complete_pairs_and_respects_pins() {
        use lokalbot_core::settings::ShadowLiveModel::{Automatic, Compact, Qwen4};
        let ready = LivePair::select(Automatic, || true, |_| true);
        assert_eq!(ready, Some(LivePair::Qwen4));
        for part in LivePair::Qwen4.entries() {
            assert_eq!(entry(part.id).unwrap().sha256, part.sha256);
            assert_eq!(
                LivePair::select(Automatic, || true, |item| item.id != part.id),
                Some(LivePair::Compact)
            );
        }
        assert_eq!(
            LivePair::select(Automatic, || false, |_| true),
            Some(LivePair::Compact)
        );
        assert_eq!(
            LivePair::select(Automatic, || false, |m| m.id != LIVE_PROJECTOR_ID),
            None
        );
        assert_eq!(LivePair::select(Automatic, || true, |_| false), None);
        assert_eq!(
            LivePair::select(Compact, || true, |_| true),
            Some(LivePair::Compact)
        );
        assert_eq!(
            LivePair::select(Qwen4, || false, |_| false),
            Some(LivePair::Qwen4)
        );
    }

    #[test]
    fn qwen4_is_pinned_multi_shard_and_verified_across_all_shards() {
        assert_eq!(RECOMMENDED_SUMMARIZATION_ID, "qwen4-35b-a3b");
        let qwen4 = entry(RECOMMENDED_SUMMARIZATION_ID).unwrap();
        assert_eq!(qwen4.display_name, "Qwen4 35B-A3B");
        assert_eq!(qwen4.size_bytes, 32_897_838_496);
        assert_eq!(qwen4.primary_size_bytes(), 10_948_032);
        assert_eq!(qwen4.additional_shards.len(), 2);
        assert_eq!(qwen4.license, Some("Apache 2.0"));
        assert_eq!(qwen4.request_overrides, &[("min_p", 0.0), ("top_k", 20.0)]);
        assert!(!qwen4.legacy);

        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        assert_eq!(download_specs(&paths, qwen4).len(), 3);

        static SHARDS: [ModelShard; 1] = [ModelShard {
            file: "Split-00002-of-00002.gguf",
            size_bytes: 10,
            sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        }];
        let split = ModelEntry {
            id: "split-test",
            file: "Split-00001-of-00002.gguf",
            size_bytes: 18,
            sha256: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            additional_shards: &SHARDS,
            ..entry(COMPACT_FALLBACK_ID).unwrap().clone()
        };
        let specs = download_specs(&paths, &split);
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].size, 8);
        assert_eq!(specs[1].size, 10);
        std::fs::create_dir_all(specs[0].dest.parent().unwrap()).unwrap();
        std::fs::write(&specs[0].dest, b"GGUFxxxx").unwrap();
        assert!(!is_downloaded(&paths, &split));
        std::fs::write(&specs[1].dest, b"GGUFxxxxxx").unwrap();
        assert!(is_downloaded(&paths, &split));
        download::write_sidecar(&specs[1].dest, &"0".repeat(64)).unwrap();
        assert!(!is_downloaded(&paths, &split));
        assert!(!verify_downloaded(&paths, &split).unwrap());
        delete_model(&paths, &split).unwrap();
        assert!(!specs[0].dest.exists());
        assert!(!specs[1].dest.exists());
    }

    #[test]
    fn inkling_is_pinned_and_only_ever_chosen_by_hand() {
        let inkling = entry("inkling-2-mini").unwrap();
        assert_eq!(inkling.display_name, "Inkling 2 Mini");
        assert_eq!(inkling.size_bytes, 17_627_940_768);
        assert_eq!(
            inkling.sha256,
            "cbdf3fa9dc50a4124977980f37da4f1fa764b0cfe800d275cd43d26ce2a81af4"
        );
        assert_eq!(
            inkling.url(),
            "https://huggingface.co/ggml-org/Inkling-2-Mini-GGUF/resolve/e8a2cecf0e78914f07cc27b9be711a9b2c7561d9/Inkling-2-Mini-IQ4_NL.gguf"
        );
        assert_eq!(inkling.license, Some("Apache 2.0"));
        assert!(inkling.think && !inkling.no_reasoning_control);
        assert!(think_entries().any(|e| e.id == inkling.id));
        assert!(!autocomplete_entries(None).any(|e| e.id == inkling.id));

        let settings = lokalbot_core::Settings::default();
        for default in [
            settings.built_in_model_id.as_str(),
            settings.cotyping_built_in_model_id.as_str(),
            settings.dictation_composition_built_in_model_id.as_str(),
            DEFAULT_THINK_ID,
            COMPACT_FALLBACK_ID,
            RECOMMENDED_SUMMARIZATION_ID,
        ] {
            assert_ne!(default, inkling.id);
        }
        for preset in PRESETS {
            assert!(preset.think != inkling.id && preset.autocomplete != inkling.id);
        }
    }

    #[test]
    fn muse_glimmer_is_pinned_with_dflash2_sidecar_and_opt_in_only() {
        let glimmer = entry("muse-glimmer-1.5-30b").unwrap();
        assert_eq!(glimmer.display_name, "Muse Glimmer 1.5 30B");
        assert_eq!(glimmer.size_bytes, 17_570_253_632);
        assert_eq!(glimmer.primary_size_bytes(), 15_686_273_440);
        assert_eq!(glimmer.additional_shards.len(), 1);
        assert_eq!(
            glimmer.draft_file,
            Some("dflash-Muse-Glimmer-1.5-30B-INT4-Q4_K.gguf")
        );
        assert_eq!(glimmer.draft_spec_kind, Some(DraftSpecKind::DFlash2));
        assert_eq!(glimmer.license, Some("Apache 2.0"));
        assert!(glimmer.think && !glimmer.autocomplete && !glimmer.legacy);
        assert!(think_entries().any(|e| e.id == glimmer.id));
        assert!(!autocomplete_entries(None).any(|e| e.id == glimmer.id));

        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        let specs = download_specs(&paths, glimmer);
        assert_eq!(specs.len(), 2);
        let model_file = &specs[0].dest;
        let draft_file = &specs[1].dest;
        std::fs::create_dir_all(model_file.parent().unwrap()).unwrap();
        std::fs::write(model_file, b"GGUF").unwrap();
        assert_eq!(draft_model_path(model_file, glimmer.id), None);
        std::fs::write(draft_file, b"DFLASH").unwrap();
        assert_eq!(
            draft_model_path(model_file, glimmer.id),
            Some(draft_file.clone())
        );
        assert_eq!(
            draft_spec_kind(glimmer.id, Some(draft_file.as_path())),
            Some(DraftSpecKind::DFlash2)
        );
    }

    #[test]
    fn qwen35_4b_lokalbot_v4_wires_optional_mtp_draft_without_requiring_it() {
        let qwen = entry(DEFAULT_THINK_ID).unwrap();
        assert_eq!(qwen.size_bytes, 2_741_241_952);
        assert_eq!(qwen.primary_size_bytes(), 2_741_241_952);
        assert!(qwen.additional_shards.is_empty());
        assert_eq!(
            qwen.draft_file,
            Some("mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf")
        );
        assert_eq!(qwen.draft_spec_kind, Some(DraftSpecKind::Mtp));
        let optional = qwen.optional_draft_file.unwrap();
        assert_eq!(optional.file, "mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf");
        assert_eq!(optional.size_bytes, 607_067_488);
        assert_eq!(
            optional.sha256,
            "8aaa0659add1fbcf8f58cda5c237e03058b04b80270dba8ceb781bd5155dfd63"
        );
        assert_eq!(
            optional.url(),
            "https://huggingface.co/stevyhacker/Qwen3.5-4B-LokalBot-GGUF/resolve/785b4d5d8f97943c28411eb706a49321d5b9dd9a/mtp-Qwen3.5-4B-LokalBot-v4-Q4_K_M.gguf"
        );

        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        assert_eq!(download_specs(&paths, qwen).len(), 1);
        assert_eq!(qwen.all_managed_specs(&paths).len(), 2);

        let synthetic = ModelEntry {
            size_bytes: 8,
            ..qwen.clone()
        };
        let model_file = model_path(&paths, &synthetic);
        let mtp_file = paths.models_dir().join(optional.file);
        std::fs::create_dir_all(paths.models_dir()).unwrap();
        std::fs::write(&model_file, b"GGUFxxxx").unwrap();
        assert!(is_downloaded(&paths, &synthetic));
        assert_eq!(draft_model_path(&model_file, synthetic.id), None);

        std::fs::write(&mtp_file, b"GGUF-MTP").unwrap();
        assert!(is_downloaded(&paths, &synthetic));
        assert_eq!(draft_model_path(&model_file, synthetic.id), None);
        assert_eq!(
            draft_spec_kind(synthetic.id, Some(mtp_file.as_path())),
            Some(DraftSpecKind::Mtp)
        );
        assert!(!DraftSpecKind::Mtp.supports_unified_inferd());
        assert!(DraftSpecKind::DFlash2.supports_unified_inferd());

        let valid_bytes = b"GGUF-MTP-valid";
        std::fs::write(&mtp_file, valid_bytes).unwrap();
        let valid_digest = download::sha256_file(&mtp_file, None).unwrap();
        assert!(!verify_optional_draft(
            &mtp_file,
            valid_bytes.len() as u64 + 1,
            &valid_digest
        ));
        assert!(!verify_optional_draft(
            &mtp_file,
            valid_bytes.len() as u64,
            &"0".repeat(64)
        ));
        assert!(!download::sidecar_path(&mtp_file).exists());
        assert!(verify_optional_draft(
            &mtp_file,
            valid_bytes.len() as u64,
            &valid_digest
        ));
        assert_eq!(
            download::read_sidecar(&mtp_file).as_deref(),
            Some(valid_digest.as_str())
        );

        download::write_sidecar(&mtp_file, &"0".repeat(64)).unwrap();
        assert!(!verify_optional_draft(
            &mtp_file,
            valid_bytes.len() as u64,
            &valid_digest
        ));

        let bad_magic = b"NOPE-MTP-valid";
        std::fs::write(&mtp_file, bad_magic).unwrap();
        let bad_digest = download::sha256_file(&mtp_file, None).unwrap();
        download::write_sidecar(&mtp_file, &bad_digest).unwrap();
        assert!(!verify_optional_draft(
            &mtp_file,
            bad_magic.len() as u64,
            &bad_digest
        ));

        delete_model(&paths, &synthetic).unwrap();
        assert!(!model_file.exists());
        assert!(!mtp_file.exists());
        assert!(!download::sidecar_path(&mtp_file).exists());
    }

    #[test]
    fn autocomplete_defaults_to_gemma_e2b_as_on_macos() {
        let settings = lokalbot_core::Settings::default();
        assert_eq!(settings.built_in_model_id, DEFAULT_THINK_ID);
        assert_eq!(DEFAULT_THINK_ID, "qwen3.5-4b-lokalbot-v4");
        assert_eq!(settings.cotyping_built_in_model_id, QUALITY_AUTOCOMPLETE_ID);
        assert_eq!(QUALITY_AUTOCOMPLETE_ID, "gemma4-e2b-lokalbot-v4-q5");
        assert_eq!(PRESETS[0].think, settings.built_in_model_id);
        assert_eq!(PRESETS[0].autocomplete, settings.cotyping_built_in_model_id);
    }

    #[test]
    fn default_upgrade_offer_targets_only_existing_stock_defaults() {
        let fresh = lokalbot_core::Settings::default();
        assert_eq!(DefaultModelUpgradeOffer::current(&fresh, &[]), None);

        let mut legacy = lokalbot_core::Settings {
            built_in_model_id: PREVIOUS_DEFAULT_THINK_ID.into(),
            cotyping_built_in_model_id: PREVIOUS_QUALITY_AUTOCOMPLETE_ID.into(),
            cotyping_enabled: false,
            ..Default::default()
        };
        let think_only = DefaultModelUpgradeOffer::current(&legacy, &[]).unwrap();
        assert_eq!(think_only.items.len(), 1);
        assert_eq!(think_only.think_target(), Some(DEFAULT_THINK_ID));
        assert_eq!(think_only.autocomplete_target(), None);
        assert_eq!(
            think_only.total_download_bytes(),
            entry(DEFAULT_THINK_ID).unwrap().size_bytes
        );

        let with_downloaded_stock_auto = DefaultModelUpgradeOffer::current(
            &legacy,
            &[PREVIOUS_QUALITY_AUTOCOMPLETE_ID.to_string()],
        )
        .unwrap();
        assert_eq!(with_downloaded_stock_auto.items.len(), 2);
        assert_eq!(
            with_downloaded_stock_auto.autocomplete_target(),
            Some(QUALITY_AUTOCOMPLETE_ID)
        );

        legacy.cotyping_enabled = true;
        let both = DefaultModelUpgradeOffer::current(&legacy, &[]).unwrap();
        assert_eq!(both.items.len(), 2);
        assert_eq!(
            both.total_download_bytes(),
            entry(DEFAULT_THINK_ID).unwrap().size_bytes
                + entry(QUALITY_AUTOCOMPLETE_ID).unwrap().size_bytes
        );

        let already_downloaded = DefaultModelUpgradeOffer::current(
            &legacy,
            &[
                DEFAULT_THINK_ID.to_string(),
                QUALITY_AUTOCOMPLETE_ID.to_string(),
            ],
        )
        .unwrap();
        assert_eq!(already_downloaded.total_download_bytes(), 0);

        legacy.dismissed_default_model_upgrade_key =
            DefaultModelUpgradeOffer::merged_dismissal_key("", &think_only);
        let remaining = DefaultModelUpgradeOffer::current(&legacy, &[]).unwrap();
        assert_eq!(remaining.items.len(), 1);
        assert_eq!(remaining.think_target(), None);
        assert_eq!(
            remaining.autocomplete_target(),
            Some(QUALITY_AUTOCOMPLETE_ID)
        );

        legacy.dismissed_default_model_upgrade_key = DefaultModelUpgradeOffer::merged_dismissal_key(
            &legacy.dismissed_default_model_upgrade_key,
            &remaining,
        );
        assert_eq!(DefaultModelUpgradeOffer::current(&legacy, &[]), None);

        let custom = lokalbot_core::Settings {
            built_in_model_id: RECOMMENDED_SUMMARIZATION_ID.into(),
            cotyping_built_in_model_id: LIGHTWEIGHT_AUTOCOMPLETE_ID.into(),
            cotyping_enabled: true,
            ..Default::default()
        };
        assert_eq!(DefaultModelUpgradeOffer::current(&custom, &[]), None);

        let stock_06b = lokalbot_core::Settings {
            transcription_model: PREVIOUS_COMPACT_TRANSCRIBE_ID.into(),
            ..Default::default()
        };
        let offer_06b = DefaultModelUpgradeOffer::current(&stock_06b, &[]).unwrap();
        assert_eq!(
            offer_06b.transcribe_target(),
            Some(LIGHTWEIGHT_TRANSCRIBE_ID)
        );
        assert_eq!(
            offer_06b.total_download_bytes(),
            LIGHTWEIGHT_TRANSCRIBE_BYTES
        );

        let v3_17b = lokalbot_core::Settings {
            transcription_model: PREVIOUS_LOKALBOT_ACCURACY_TRANSCRIBE_ID.into(),
            ..Default::default()
        };
        let offer_v3 = DefaultModelUpgradeOffer::current(&v3_17b, &[]).unwrap();
        assert_eq!(offer_v3.transcribe_target(), Some(DEFAULT_TRANSCRIBE_ID));
        assert_eq!(offer_v3.total_download_bytes(), DEFAULT_TRANSCRIBE_BYTES);

        let stock_17b = lokalbot_core::Settings {
            transcription_model: PREVIOUS_ACCURACY_TRANSCRIBE_ID.into(),
            ..Default::default()
        };
        let offer_17b = DefaultModelUpgradeOffer::current(&stock_17b, &[]).unwrap();
        assert_eq!(offer_17b.transcribe_target(), Some(DEFAULT_TRANSCRIBE_ID));
        assert_eq!(offer_17b.total_download_bytes(), DEFAULT_TRANSCRIBE_BYTES);
        let already =
            DefaultModelUpgradeOffer::current(&stock_17b, &[DEFAULT_TRANSCRIBE_ID.to_string()])
                .unwrap();
        assert_eq!(already.total_download_bytes(), 0);

        let compact_think = lokalbot_core::Settings {
            built_in_model_id: PREVIOUS_COMPACT_FALLBACK_ID.into(),
            ..Default::default()
        };
        let offer_compact = DefaultModelUpgradeOffer::current(&compact_think, &[]).unwrap();
        assert_eq!(offer_compact.think_target(), Some(COMPACT_FALLBACK_ID));
        assert_eq!(
            offer_compact.total_download_bytes(),
            entry(COMPACT_FALLBACK_ID).unwrap().size_bytes
        );
        let compact_already =
            DefaultModelUpgradeOffer::current(&compact_think, &[COMPACT_FALLBACK_ID.to_string()])
                .unwrap();
        assert_eq!(compact_already.total_download_bytes(), 0);
    }

    #[test]
    fn an_unused_lfm_default_moves_to_gemma_e2b() {
        let older = || lokalbot_core::Settings {
            cotyping_built_in_model_id: LIGHTWEIGHT_AUTOCOMPLETE_ID.into(),
            ..Default::default()
        };

        let mut settings = older();
        assert!(adopt_default_autocomplete(&mut settings));
        assert_eq!(settings.cotyping_built_in_model_id, QUALITY_AUTOCOMPLETE_ID);
        settings.cotyping_built_in_model_id = LIGHTWEIGHT_AUTOCOMPLETE_ID.into();
        assert!(!adopt_default_autocomplete(&mut settings));
        assert_eq!(
            settings.cotyping_built_in_model_id,
            LIGHTWEIGHT_AUTOCOMPLETE_ID
        );

        let mut on = lokalbot_core::Settings {
            cotyping_enabled: true,
            ..older()
        };
        let mut lightweight = lokalbot_core::Settings {
            built_in_model_id: COMPACT_FALLBACK_ID.into(),
            ..older()
        };
        adopt_default_autocomplete(&mut on);
        adopt_default_autocomplete(&mut lightweight);
        assert_eq!(on.cotyping_built_in_model_id, LIGHTWEIGHT_AUTOCOMPLETE_ID);
        assert_eq!(
            lightweight.cotyping_built_in_model_id,
            LIGHTWEIGHT_AUTOCOMPLETE_ID
        );

        let mut other = lokalbot_core::Settings {
            cotyping_built_in_model_id: "qwen3.5-2b".into(),
            ..Default::default()
        };
        adopt_default_autocomplete(&mut other);
        assert_eq!(other.cotyping_built_in_model_id, "qwen3.5-2b");
        let mut fresh = lokalbot_core::Settings::default();
        assert!(adopt_default_autocomplete(&mut fresh));
        assert!(fresh.autocomplete_default_adopted);
        assert_eq!(fresh.cotyping_built_in_model_id, QUALITY_AUTOCOMPLETE_ID);
    }

    #[test]
    fn downloaded_status_checks_size_magic_and_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        let entry = ModelEntry {
            size_bytes: 8,
            ..entry(COMPACT_FALLBACK_ID).unwrap().clone()
        };
        let path = model_path(&paths, &entry);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        assert!(!is_downloaded(&paths, &entry));
        std::fs::write(&path, b"GGUFxxxx").unwrap();
        assert!(is_downloaded(&paths, &entry));
        download::write_sidecar(&path, &"0".repeat(64)).unwrap();
        assert!(!is_downloaded(&paths, &entry));
        assert!(!verify_downloaded(&paths, &entry).unwrap());
        std::fs::write(&path, b"NOPExxxx").unwrap();
        assert!(!is_downloaded(&paths, &entry));
        delete_model(&paths, &entry).unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn delete_model_removes_partial_shards_and_resume_files() {
        let dir = tempfile::tempdir().unwrap();
        let paths = LibraryPaths::new(dir.path());
        let entry = entry(RECOMMENDED_SUMMARIZATION_ID).unwrap();
        let specs = entry.download_specs(&paths);
        assert!(specs.len() >= 3);
        std::fs::create_dir_all(paths.models_dir()).unwrap();

        let first = &specs[0].dest;
        let second_part = download::with_suffix(&specs[1].dest, ".part");
        let second_manifest = download::with_suffix(&specs[1].dest, ".part.json");
        std::fs::write(first, b"GGUFxxxx").unwrap();
        download::write_sidecar(first, &"a".repeat(64)).unwrap();
        std::fs::write(&second_part, b"partial").unwrap();
        std::fs::write(&second_manifest, b"{}").unwrap();

        assert!(!is_downloaded(&paths, entry));
        assert!(has_any_local_files(&paths, entry));

        delete_model(&paths, entry).unwrap();

        assert!(!first.exists());
        assert!(!download::sidecar_path(first).exists());
        assert!(!second_part.exists());
        assert!(!second_manifest.exists());
        assert!(!has_any_local_files(&paths, entry));
    }

    #[test]
    fn optional_draft_rejects_same_size_post_header_corruption_with_stale_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let draft = dir.path().join("mtp-stale.gguf");
        let valid = b"GGUF-original-body";
        std::fs::write(&draft, valid).unwrap();
        let digest = download::sha256_file(&draft, None).unwrap();
        let sidecar = download::sidecar_path(&draft);

        assert!(verify_optional_draft(&draft, valid.len() as u64, &digest));
        assert!(sidecar.is_file());

        let corrupted = b"GGUF-corrupted-bdy";
        assert_eq!(corrupted.len(), valid.len());
        std::fs::write(&draft, corrupted).unwrap();

        assert!(!verify_optional_draft(&draft, valid.len() as u64, &digest));
        assert!(!sidecar.exists());
    }
}
