use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ComputeKind {
    Metal,
    Cuda,
    Vulkan,
    Cpu,
}

impl ComputeKind {
    pub fn is_gpu(self) -> bool {
        self != Self::Cpu
    }
}

pub(crate) fn performance_core_count() -> Option<usize> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let mut count = 0i32;
        let mut size = std::mem::size_of_val(&count);
        let result = unsafe {
            libc::sysctlbyname(
                c"hw.perflevel0.physicalcpu".as_ptr(),
                (&raw mut count).cast(),
                &raw mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if result == 0 && size == std::mem::size_of_val(&count) && count > 0 {
            return Some(count as usize);
        }
    }
    None
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub compute: ComputeKind,
    pub device_name: String,
    pub total_vram_mib: Option<u64>,
    pub free_vram_mib: Option<u64>,
    pub system_ram_mib: u64,
    pub is_weak_igpu: bool,
}

impl HardwareProfile {
    pub fn metal(device_name: impl Into<String>, system_ram_mib: u64) -> Self {
        Self {
            compute: ComputeKind::Metal,
            device_name: device_name.into(),
            total_vram_mib: Some(system_ram_mib),
            free_vram_mib: None,
            system_ram_mib,
            is_weak_igpu: false,
        }
    }

    pub fn from_list_devices_line(
        compute: ComputeKind,
        device_name: impl Into<String>,
        system_ram_mib: u64,
    ) -> Self {
        let name = device_name.into();
        let vram = parse_device_vram_mib(&name);
        let is_weak_igpu = compute == ComputeKind::Vulkan && is_weak_igpu_name(&name);
        Self {
            compute,
            device_name: name,
            total_vram_mib: vram.map(|(total, _)| total),
            free_vram_mib: vram.map(|(_, free)| free),
            system_ram_mib,
            is_weak_igpu,
        }
    }

    pub fn prefers_split_prefill_gpu_decode_cpu(&self) -> bool {
        self.compute == ComputeKind::Vulkan && self.is_weak_igpu
    }
}

pub fn parse_device_vram_mib(device_name: &str) -> Option<(u64, u64)> {
    for group in device_name.rsplit('(') {
        let Some(content) = group.split(')').next() else {
            continue;
        };
        let Some((total_part, free_part)) = content.split_once(',') else {
            continue;
        };
        let Some(total) = total_part
            .trim()
            .strip_suffix("MiB")
            .and_then(|s| s.trim().parse().ok())
        else {
            continue;
        };
        let Some(free) = free_part
            .trim()
            .strip_suffix("free")
            .and_then(|s| s.trim().strip_suffix("MiB"))
            .and_then(|s| s.trim().parse().ok())
        else {
            continue;
        };
        return Some((total, free));
    }
    None
}

pub fn is_weak_igpu_name(device_name: &str) -> bool {
    let lower = device_name.to_ascii_lowercase();
    [
        "intel(r) arc(tm) 140v",
        "intel(r) arc(tm) 130v",
        "iris(r) xe",
        "iris xe",
        "uhd graphics",
        "amd radeon(tm) graphics",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_vram_and_weak_integrated_gpus() {
        let arc = HardwareProfile::from_list_devices_line(
            ComputeKind::Vulkan,
            "Intel(R) Arc(TM) 140V GPU (16384 MiB, 14000 MiB free)",
            32_768,
        );
        assert_eq!(arc.total_vram_mib, Some(16_384));
        assert_eq!(arc.free_vram_mib, Some(14_000));
        assert!(arc.prefers_split_prefill_gpu_decode_cpu());

        let dgpu = HardwareProfile::from_list_devices_line(
            ComputeKind::Cuda,
            "NVIDIA L4 (23034 MiB, 22481 MiB free)",
            32_768,
        );
        assert_eq!(dgpu.total_vram_mib, Some(23_034));
        assert!(!dgpu.prefers_split_prefill_gpu_decode_cpu());
    }
}
