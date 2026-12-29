use std::path::Path;

use lokalbot_infer_core::{MACOS_WIRED_CAP_PERCENT, ModelArchClass};
use lokalbot_infer_proto::{KvQuant, Role, SpecMode};
use serde::{Deserialize, Serialize};

use crate::hardware::{ComputeKind, HardwareProfile};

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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GgmlLaunchPlan {
    pub kv_quant: KvQuant,
    pub flash_attn: Option<&'static str>,
    pub spec_mode: SpecMode,
    pub cpu_moe: bool,
    pub cpu_only: bool,
    pub moe_cache_mib: Option<u64>,
    pub split_decode_to_cpu: bool,
    pub cli_args: Vec<String>,
}

pub fn recommended_moe_placement(
    model_id: &str,
    hardware: &HardwareProfile,
) -> Option<MoePlacement> {
    if !hardware.compute.is_gpu() {
        return None;
    }
    let profile = moe_profile(model_id)?;
    let usable_mib = match hardware.compute {
        ComputeKind::Metal => {
            hardware
                .system_ram_mib
                .saturating_mul(MACOS_WIRED_CAP_PERCENT)
                / 100
        }
        ComputeKind::Cuda | ComputeKind::Vulkan => match hardware.total_vram_mib {
            Some(vram) if vram > 0 => vram.saturating_sub(GPU_VRAM_HEADROOM_MIB),
            _ => return Some(MoePlacement::CpuMoe { cache_mib: None }),
        },
        ComputeKind::Cpu => return None,
    };
    if usable_mib >= profile.full_offload_mib {
        Some(MoePlacement::FullGpu)
    } else if usable_mib >= profile.base_resident_mib.saturating_add(MIN_MOE_CACHE_MIB) {
        let raw = usable_mib.saturating_sub(profile.base_resident_mib);
        let aligned = (raw / MOE_CACHE_GRANULARITY_MIB) * MOE_CACHE_GRANULARITY_MIB;
        Some(MoePlacement::CpuMoe {
            cache_mib: Some(aligned.max(MIN_MOE_CACHE_MIB)),
        })
    } else if usable_mib >= profile.base_resident_mib {
        Some(MoePlacement::CpuMoe { cache_mib: None })
    } else {
        Some(MoePlacement::CpuOnly)
    }
}

pub fn recommended_moe_cache_mib(model_id: &str, hardware: &HardwareProfile) -> Option<u64> {
    match recommended_moe_placement(model_id, hardware) {
        Some(MoePlacement::CpuMoe { cache_mib }) => cache_mib,
        _ => None,
    }
}

pub fn build_launch_plan(
    role: Role,
    model_id: &str,
    hardware: &HardwareProfile,
    has_weight_drafter: bool,
) -> GgmlLaunchPlan {
    build_launch_plan_with_draft(role, model_id, hardware, has_weight_drafter, None)
}

pub fn build_launch_plan_with_draft(
    role: Role,
    model_id: &str,
    hardware: &HardwareProfile,
    has_weight_drafter: bool,
    draft_model_path: Option<&Path>,
) -> GgmlLaunchPlan {
    let mut cli_args = Vec::new();
    let split_decode_to_cpu = hardware.prefers_split_prefill_gpu_decode_cpu();

    match role {
        Role::Think => {
            let kv_quant = KvQuant::Q8_0;
            let (k_type, v_type) = kv_quant.llama_cli_types();
            cli_args.extend([
                "--parallel".into(),
                "2".into(),
                "--kv-unified".into(),
                "--ubatch-size".into(),
                "2048".into(),
                "--cache-ram".into(),
                "2048".into(),
                "--cache-type-k".into(),
                k_type.into(),
                "--cache-type-v".into(),
                v_type.into(),
                "--flash-attn".into(),
                "on".into(),
                "--reasoning".into(),
                "auto".into(),
            ]);
            let spec_mode = if let Some(draft_path) = draft_model_path {
                cli_args.extend([
                    "--model-draft".into(),
                    draft_path.to_string_lossy().into_owned(),
                    "--spec-type".into(),
                    "draft-dflash2".into(),
                    "--spec-draft-n-max".into(),
                    "15".into(),
                    "-ngld".into(),
                    "999".into(),
                ]);
                SpecMode::DFlash2
            } else {
                let mode =
                    ModelArchClass::from_model_id(model_id).default_spec_mode(has_weight_drafter);
                if let Some(spec_flag) = mode.llama_spec_type() {
                    cli_args.extend(["--spec-type".into(), spec_flag.into()]);
                }
                mode
            };
            let (cpu_moe, moe_cache_mib, cpu_only) =
                match recommended_moe_placement(model_id, hardware) {
                    Some(MoePlacement::CpuMoe { cache_mib }) => (true, cache_mib, false),
                    Some(MoePlacement::CpuOnly) => (true, None, true),
                    Some(MoePlacement::FullGpu) => (false, None, false),
                    None => (false, None, !hardware.compute.is_gpu()),
                };
            if cpu_only {
                cli_args.extend(["-ngl".into(), "0".into()]);
            } else if cpu_moe {
                cli_args.push("--cpu-moe".into());
                if let Some(mib) = moe_cache_mib {
                    cli_args.extend(["--moe-cache-mib".into(), mib.to_string()]);
                }
            }
            GgmlLaunchPlan {
                kv_quant,
                flash_attn: Some("on"),
                spec_mode,
                cpu_moe,
                cpu_only,
                moe_cache_mib,
                split_decode_to_cpu,
                cli_args,
            }
        }
        Role::Autocomplete => {
            cli_args.extend([
                "--parallel".into(),
                "1".into(),
                "--cache-ram".into(),
                "512".into(),
                "--swa-full".into(),
            ]);
            let flash_attn = if hardware.compute == ComputeKind::Vulkan {
                cli_args.extend(["--flash-attn".into(), "off".into()]);
                Some("off")
            } else {
                None
            };
            GgmlLaunchPlan {
                kv_quant: KvQuant::Fp16,
                flash_attn,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: !hardware.compute.is_gpu(),
                moe_cache_mib: None,
                split_decode_to_cpu,
                cli_args,
            }
        }
        Role::Embedder | Role::MediaEmbedder => {
            cli_args.extend([
                "--embeddings".into(),
                "-b".into(),
                "2048".into(),
                "-ub".into(),
                "2048".into(),
                "--parallel".into(),
                "1".into(),
            ]);
            GgmlLaunchPlan {
                kv_quant: KvQuant::Fp16,
                flash_attn: None,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: !hardware.compute.is_gpu(),
                moe_cache_mib: None,
                split_decode_to_cpu: false,
                cli_args,
            }
        }
        Role::Asr | Role::Vision => {
            cli_args.extend([
                "--parallel".into(),
                "1".into(),
                "--cache-ram".into(),
                "256".into(),
            ]);
            GgmlLaunchPlan {
                kv_quant: KvQuant::Fp16,
                flash_attn: None,
                spec_mode: SpecMode::Disabled,
                cpu_moe: false,
                cpu_only: !hardware.compute.is_gpu(),
                moe_cache_mib: None,
                split_decode_to_cpu: false,
                cli_args,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn think_plan_matches_phase0_empirical_defaults() {
        let l4 = HardwareProfile::from_list_devices_line(
            ComputeKind::Cuda,
            "NVIDIA L4 (23034 MiB, 22481 MiB free)",
            32_768,
        );
        let qwen4_l4 = build_launch_plan(Role::Think, "qwen4-35b-a3b", &l4, false);
        assert_eq!(qwen4_l4.kv_quant, KvQuant::Q8_0);
        assert_eq!(qwen4_l4.flash_attn, Some("on"));
        assert_eq!(qwen4_l4.spec_mode, SpecMode::NgramMod);
        assert!(qwen4_l4.cpu_moe);
        assert_eq!(qwen4_l4.moe_cache_mib, Some(17_408));

        let rtx4090 = HardwareProfile::from_list_devices_line(
            ComputeKind::Cuda,
            "NVIDIA GeForce RTX 4090 (24564 MiB, 23800 MiB free)",
            65_536,
        );
        let qwen4_4090 = build_launch_plan(Role::Think, "qwen4-35b-a3b", &rtx4090, false);
        assert!(!qwen4_4090.cpu_moe);
        assert_eq!(qwen4_4090.moe_cache_mib, None);

        let qwen35_l4 = build_launch_plan(Role::Think, "qwen3.5-4b-lokalbot-v4", &l4, false);
        assert_eq!(qwen35_l4.spec_mode, SpecMode::Disabled);
        assert!(!qwen35_l4.cli_args.iter().any(|a| a == "--spec-type"));

        let mac24 = HardwareProfile::metal("Apple M4 Pro", 24_576);
        let qwen4_mac24 = build_launch_plan(Role::Think, "qwen4-35b-a3b", &mac24, false);
        assert!(qwen4_mac24.cpu_moe);
        assert_eq!(qwen4_mac24.moe_cache_mib, Some(12_800));

        let rx6600 = HardwareProfile::from_list_devices_line(
            ComputeKind::Vulkan,
            "AMD Radeon RX 6600 XT (8176 MiB, 7900 MiB free)",
            32_768,
        );
        let autocomplete = build_launch_plan(
            Role::Autocomplete,
            "gemma4-e2b-lokalbot-v4-q5",
            &rx6600,
            false,
        );
        assert_eq!(autocomplete.flash_attn, Some("off"));
    }

    #[test]
    fn think_plan_with_draft_model_selects_dflash2() {
        let l4 = HardwareProfile::from_list_devices_line(
            ComputeKind::Cuda,
            "NVIDIA L4 (23034 MiB, 22481 MiB free)",
            32_768,
        );
        let plan = build_launch_plan_with_draft(
            Role::Think,
            "muse-glimmer-1.5-30b",
            &l4,
            false,
            Some(Path::new("/models/dflash-glimmer.gguf")),
        );
        assert_eq!(plan.spec_mode, SpecMode::DFlash2);
        assert!(
            plan.cli_args
                .windows(2)
                .any(|w| { w[0] == "--model-draft" && w[1] == "/models/dflash-glimmer.gguf" })
        );
        assert!(
            plan.cli_args
                .windows(2)
                .any(|w| w[0] == "--spec-type" && w[1] == "draft-dflash2")
        );
        assert!(
            plan.cli_args
                .windows(2)
                .any(|w| w[0] == "--spec-draft-n-max" && w[1] == "15")
        );
        assert!(
            plan.cli_args
                .windows(2)
                .any(|w| w[0] == "-ngld" && w[1] == "999")
        );
    }

    #[test]
    fn recommended_moe_cache_returns_none_below_base_plus_min_cache_floor() {
        let gpu_4gb = HardwareProfile::from_list_devices_line(
            ComputeKind::Cuda,
            "NVIDIA GTX 1650 (4096 MiB, 3900 MiB free)",
            16_384,
        );
        assert_eq!(
            recommended_moe_placement("qwen4-35b-a3b", &gpu_4gb),
            Some(MoePlacement::CpuOnly)
        );
        assert_eq!(recommended_moe_cache_mib("qwen4-35b-a3b", &gpu_4gb), None);
        assert_eq!(recommended_moe_cache_mib("inkling-2-mini", &gpu_4gb), None);
        let plan_4gb = build_launch_plan(Role::Think, "qwen4-35b-a3b", &gpu_4gb, false);
        assert!(plan_4gb.cpu_moe);
        assert!(plan_4gb.cpu_only);
        assert_eq!(plan_4gb.moe_cache_mib, None);
        assert!(
            plan_4gb
                .cli_args
                .windows(2)
                .any(|w| w[0] == "-ngl" && w[1] == "0")
        );
        assert!(!plan_4gb.cli_args.iter().any(|a| a == "--moe-cache-mib"));

        let gpu_6gb = HardwareProfile::from_list_devices_line(
            ComputeKind::Cuda,
            "NVIDIA RTX 2060 (6144 MiB, 5900 MiB free)",
            16_384,
        );
        assert_eq!(
            recommended_moe_placement("qwen4-35b-a3b", &gpu_6gb),
            Some(MoePlacement::CpuMoe { cache_mib: None })
        );
        assert_eq!(recommended_moe_cache_mib("qwen4-35b-a3b", &gpu_6gb), None);
        let plan_6gb = build_launch_plan(Role::Think, "qwen4-35b-a3b", &gpu_6gb, false);
        assert!(plan_6gb.cpu_moe);
        assert!(!plan_6gb.cpu_only);
        assert_eq!(plan_6gb.moe_cache_mib, None);
        assert!(plan_6gb.cli_args.iter().any(|a| a == "--cpu-moe"));
        assert!(!plan_6gb.cli_args.iter().any(|a| a == "--moe-cache-mib"));
        assert_eq!(
            recommended_moe_cache_mib("inkling-2-mini", &gpu_6gb),
            Some(1_024)
        );

        let mac_4gb = HardwareProfile::metal("Apple Silicon", 4_096);
        assert_eq!(
            recommended_moe_placement("qwen4-35b-a3b", &mac_4gb),
            Some(MoePlacement::CpuOnly)
        );
        assert_eq!(recommended_moe_cache_mib("qwen4-35b-a3b", &mac_4gb), None);
        let plan_mac_4gb = build_launch_plan(Role::Think, "qwen4-35b-a3b", &mac_4gb, false);
        assert!(plan_mac_4gb.cpu_moe);
        assert!(plan_mac_4gb.cpu_only);
    }

    #[test]
    fn unknown_discrete_vram_uses_cpu_moe_without_blind_full_offload() {
        let unknown_vulkan = HardwareProfile::from_list_devices_line(
            ComputeKind::Vulkan,
            "Intel Arc Graphics",
            32_768,
        );
        assert_eq!(unknown_vulkan.total_vram_mib, None);

        let zero_cuda = HardwareProfile {
            compute: ComputeKind::Cuda,
            device_name: "Unknown CUDA GPU".into(),
            total_vram_mib: Some(0),
            free_vram_mib: None,
            system_ram_mib: 32_768,
            is_weak_igpu: false,
        };

        for hw in [&unknown_vulkan, &zero_cuda] {
            assert_eq!(
                recommended_moe_placement("qwen4-35b-a3b", hw),
                Some(MoePlacement::CpuMoe { cache_mib: None })
            );
            assert_eq!(recommended_moe_cache_mib("qwen4-35b-a3b", hw), None);
            let plan = build_launch_plan(Role::Think, "qwen4-35b-a3b", hw, false);
            assert!(plan.cpu_moe);
            assert!(!plan.cpu_only);
            assert_eq!(plan.moe_cache_mib, None);
            assert!(plan.cli_args.iter().any(|a| a == "--cpu-moe"));
            assert!(!plan.cli_args.iter().any(|a| a == "--moe-cache-mib"));
            assert!(!plan.cli_args.iter().any(|a| a == "-ngl"));
        }
    }
}
