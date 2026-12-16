use lokalbot_infer_core::moe::MoePlacement;
pub use lokalbot_infer_core::moe::{MoeProfile, moe_profile};
use lokalbot_infer_core::{MACOS_WIRED_CAP_PERCENT, ModelArchClass};
use lokalbot_infer_proto::{KvQuant, Role, SpecMode};
use serde::{Deserialize, Serialize};

use crate::hardware::{ComputeKind, HardwareProfile};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GgmlLaunchPlan {
    pub kv_quant: KvQuant,
    pub flash_attn: Option<&'static str>,
    pub spec_mode: SpecMode,
    pub cpu_moe: bool,
    pub moe_cache_mib: Option<u64>,
    pub split_decode_to_cpu: bool,
    pub cli_args: Vec<String>,
}

fn moe_placement(model_id: &str, hardware: &HardwareProfile) -> MoePlacement {
    match hardware.compute {
        ComputeKind::Metal => MoePlacement::for_budget(
            model_id,
            hardware
                .system_ram_mib
                .saturating_mul(MACOS_WIRED_CAP_PERCENT)
                / 100,
        ),
        ComputeKind::Cuda | ComputeKind::Vulkan => {
            MoePlacement::for_discrete_gpu(model_id, hardware.total_vram_mib)
        }
        ComputeKind::Cpu => MoePlacement::Default,
    }
}

pub fn recommended_moe_cache_mib(model_id: &str, hardware: &HardwareProfile) -> Option<u64> {
    moe_placement(model_id, hardware).cache_mib()
}

pub fn build_launch_plan(
    role: Role,
    model_id: &str,
    hardware: &HardwareProfile,
    has_weight_drafter: bool,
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
            let spec_mode =
                ModelArchClass::from_model_id(model_id).default_spec_mode(has_weight_drafter);
            if let Some(spec_flag) = spec_mode.llama_spec_type() {
                cli_args.extend(["--spec-type".into(), spec_flag.into()]);
            }
            let placement = moe_placement(model_id, hardware);
            cli_args.extend(placement.llama_args());
            GgmlLaunchPlan {
                kv_quant,
                flash_attn: Some("on"),
                spec_mode,
                cpu_moe: placement != MoePlacement::Default,
                moe_cache_mib: placement.cache_mib(),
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
    fn qwen4_experts_stay_on_cpu_on_small_gpus() {
        for compute in [ComputeKind::Cuda, ComputeKind::Vulkan] {
            let mut gpu = HardwareProfile::from_list_devices_line(
                compute,
                "GPU (8176 MiB, 7900 MiB free)",
                32_768,
            );
            let plan = build_launch_plan(Role::Think, "qwen4-35b-a3b", &gpu, false);
            assert!(plan.cpu_moe);
            assert_eq!(plan.moe_cache_mib, None);
            assert!(plan.cli_args.iter().any(|arg| arg == "--cpu-moe"));
            assert!(!plan.cli_args.iter().any(|arg| arg == "--moe-cache-mib"));
            assert_eq!(plan.spec_mode, SpecMode::NgramMod);
            gpu.total_vram_mib = Some(16_384);
            let plan = build_launch_plan(Role::Think, "qwen4-35b-a3b", &gpu, false);
            assert_eq!(plan.moe_cache_mib, Some(10_752));
            gpu.total_vram_mib = None;
            let plan = build_launch_plan(Role::Think, "qwen4-35b-a3b", &gpu, false);
            assert!(!plan.cpu_moe);
        }
        let mac = HardwareProfile::metal("Apple Silicon", 8_192);
        let plan = build_launch_plan(Role::Think, "qwen4-35b-a3b", &mac, false);
        assert_eq!(plan.moe_cache_mib, Some(1_536));
    }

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
        assert!(!qwen4_l4.cpu_moe);
        assert_eq!(qwen4_l4.moe_cache_mib, None);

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
}
