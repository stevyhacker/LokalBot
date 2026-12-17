const GPU_VRAM_HEADROOM_MIB: u64 = 1_280;
const QWEN4_CPU_EXPERTS_MAX_MIB: u64 = 8_192;
const MIN_MOE_CACHE_MIB: u64 = 1_024;
const MOE_CACHE_GRANULARITY_MIB: u64 = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MoeProfile {
    pub full_offload_mib: u64,
    pub base_resident_mib: u64,
}

pub fn moe_profile(model_id: &str) -> Option<MoeProfile> {
    match model_id {
        "qwen4-35b-a3b" => Some(MoeProfile {
            full_offload_mib: 21_600,
            base_resident_mib: 4_096,
        }),
        "qwen3.6-35b-a3b" | "inkling-2-mini" => Some(MoeProfile {
            full_offload_mib: 19_500,
            base_resident_mib: 3_584,
        }),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoePlacement {
    Default,
    CpuExperts,
    CachedExperts(u64),
}

impl MoePlacement {
    pub fn for_discrete_gpu(model_id: &str, total_vram_mib: Option<u64>) -> Self {
        let Some(total) = total_vram_mib.filter(|&mib| mib > 0) else {
            return Self::Default;
        };
        if model_id == "qwen4-35b-a3b" && total <= QWEN4_CPU_EXPERTS_MAX_MIB {
            return Self::CpuExperts;
        }
        Self::for_budget(model_id, total.saturating_sub(GPU_VRAM_HEADROOM_MIB))
    }

    pub fn for_budget(model_id: &str, usable_mib: u64) -> Self {
        let Some(profile) = moe_profile(model_id) else {
            return Self::Default;
        };
        if usable_mib >= profile.full_offload_mib {
            return Self::Default;
        }
        let available = usable_mib.saturating_sub(profile.base_resident_mib);
        let aligned = available / MOE_CACHE_GRANULARITY_MIB * MOE_CACHE_GRANULARITY_MIB;
        Self::CachedExperts(aligned.max(MIN_MOE_CACHE_MIB))
    }

    pub fn cache_mib(self) -> Option<u64> {
        match self {
            Self::CachedExperts(mib) => Some(mib),
            Self::Default | Self::CpuExperts => None,
        }
    }

    pub fn llama_args(self) -> Vec<String> {
        match self {
            Self::Default => Vec::new(),
            Self::CpuExperts => vec!["--cpu-moe".into()],
            Self::CachedExperts(mib) => vec![
                "--cpu-moe".into(),
                "--moe-cache-mib".into(),
                mib.to_string(),
            ],
        }
    }
}
