const GPU_VRAM_HEADROOM_MIB: u64 = 1_280;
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
            full_offload_mib: 22_000,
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
    FullGpu,
    CpuMoe { cache_mib: Option<u64> },
    CpuOnly,
}

impl MoePlacement {
    pub fn for_discrete_gpu(model_id: &str, total_vram_mib: Option<u64>) -> Option<Self> {
        let profile = moe_profile(model_id)?;
        let Some(total) = total_vram_mib.filter(|&mib| mib > 0) else {
            return Some(Self::CpuMoe { cache_mib: None });
        };
        let placement = Self::for_budget(profile, total.saturating_sub(GPU_VRAM_HEADROOM_MIB));
        if model_id == "qwen4-35b-a3b" && total <= 8_192 && placement != Self::CpuOnly {
            return Some(Self::CpuMoe { cache_mib: None });
        }
        Some(placement)
    }

    pub fn for_budget(profile: MoeProfile, usable_mib: u64) -> Self {
        if usable_mib >= profile.full_offload_mib {
            Self::FullGpu
        } else if usable_mib >= profile.base_resident_mib + MIN_MOE_CACHE_MIB {
            let raw = usable_mib - profile.base_resident_mib;
            let aligned = raw / MOE_CACHE_GRANULARITY_MIB * MOE_CACHE_GRANULARITY_MIB;
            Self::CpuMoe {
                cache_mib: Some(aligned),
            }
        } else if usable_mib >= profile.base_resident_mib {
            Self::CpuMoe { cache_mib: None }
        } else {
            Self::CpuOnly
        }
    }
}
