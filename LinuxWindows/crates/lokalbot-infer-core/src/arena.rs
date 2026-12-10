use lokalbot_infer_proto::{ResidencySnapshot, ResidentEntry, Role};
use serde::{Deserialize, Serialize};

pub const MACOS_WIRED_CAP_PERCENT: u64 = 70;
pub const DISCRETE_VRAM_CAP_PERCENT: u64 = 85;
pub const CPU_RAM_CAP_PERCENT: u64 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryPlatform {
    MacOsUnified,
    DiscreteGpu,
    CpuOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MemoryTier {
    GpuVram,
    HostRam,
    DirectSsd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TierPlacement {
    pub gpu_bytes: u64,
    pub host_ram_bytes: u64,
    pub direct_ssd_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElasticAllocation {
    pub id: String,
    pub role: Role,
    pub model_id: String,
    pub base_bytes: u64,
    pub elastic_cache_bytes: u64,
    pub min_elastic_cache_bytes: u64,
    pub pinned: bool,
    pub last_used_seq: u64,
}

impl ElasticAllocation {
    pub fn total_bytes(&self) -> u64 {
        self.base_bytes.saturating_add(self.elastic_cache_bytes)
    }

    pub fn shrinkable_bytes(&self) -> u64 {
        self.elastic_cache_bytes
            .saturating_sub(self.min_elastic_cache_bytes)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArenaAction {
    ShrinkElasticCache {
        id: String,
        new_cache_bytes: u64,
        reclaimed_bytes: u64,
    },
    Evict {
        id: String,
        reclaimed_bytes: u64,
    },
}

pub struct ElasticMemoryArena {
    platform: MemoryPlatform,
    budget_bytes: u64,
    allocations: Vec<ElasticAllocation>,
    borrowed_media_bytes: u64,
    seq: u64,
}

impl ElasticMemoryArena {
    pub fn for_platform(platform: MemoryPlatform, total_memory_bytes: u64) -> Self {
        let cap_pct = match platform {
            MemoryPlatform::MacOsUnified => MACOS_WIRED_CAP_PERCENT,
            MemoryPlatform::DiscreteGpu => DISCRETE_VRAM_CAP_PERCENT,
            MemoryPlatform::CpuOnly => CPU_RAM_CAP_PERCENT,
        };
        let budget_bytes = total_memory_bytes.saturating_mul(cap_pct) / 100;
        Self {
            platform,
            budget_bytes,
            allocations: Vec::new(),
            borrowed_media_bytes: 0,
            seq: 0,
        }
    }

    pub fn platform(&self) -> MemoryPlatform {
        self.platform
    }

    pub fn budget_bytes(&self) -> u64 {
        self.budget_bytes
    }

    pub fn used_bytes(&self) -> u64 {
        self.allocations
            .iter()
            .fold(0u64, |acc, item| acc.saturating_add(item.total_bytes()))
            .saturating_add(self.borrowed_media_bytes)
    }

    pub fn register(&mut self, mut allocation: ElasticAllocation) {
        self.seq = self.seq.saturating_add(1);
        allocation.last_used_seq = self.seq;
        if let Some(existing) = self.allocations.iter_mut().find(|a| a.id == allocation.id) {
            *existing = allocation;
        } else {
            self.allocations.push(allocation);
        }
    }

    pub fn touch(&mut self, id: &str) {
        self.seq = self.seq.saturating_add(1);
        if let Some(existing) = self.allocations.iter_mut().find(|a| a.id == id) {
            existing.last_used_seq = self.seq;
        }
    }

    pub fn set_pinned(&mut self, id: &str, pinned: bool) {
        if let Some(existing) = self.allocations.iter_mut().find(|a| a.id == id) {
            existing.pinned = pinned;
        }
    }

    pub fn set_elastic_cache_bytes(&mut self, id: &str, new_cache_bytes: u64) {
        if let Some(existing) = self.allocations.iter_mut().find(|a| a.id == id) {
            existing.elastic_cache_bytes = new_cache_bytes;
        }
    }

    pub fn unregister(&mut self, id: &str) {
        self.allocations.retain(|a| a.id != id);
    }

    pub fn apply_action(&mut self, action: &ArenaAction) {
        match action {
            ArenaAction::ShrinkElasticCache {
                id,
                new_cache_bytes,
                ..
            } => {
                if let Some(existing) = self.allocations.iter_mut().find(|a| a.id == *id) {
                    existing.elastic_cache_bytes = *new_cache_bytes;
                }
            }
            ArenaAction::Evict { id, .. } => {
                self.unregister(id);
            }
        }
    }

    pub fn borrow_media_scratch(&mut self, bytes: u64) -> bool {
        if self.used_bytes().saturating_add(bytes) > self.budget_bytes {
            return false;
        }
        self.borrowed_media_bytes = self.borrowed_media_bytes.saturating_add(bytes);
        true
    }

    pub fn release_media_scratch(&mut self, bytes: u64) {
        self.borrowed_media_bytes = self.borrowed_media_bytes.saturating_sub(bytes);
    }

    pub fn plan_fit(&self, incoming_id: &str, incoming_bytes: u64) -> Vec<ArenaAction> {
        let mut kept: Vec<ElasticAllocation> = self
            .allocations
            .iter()
            .filter(|a| a.id != incoming_id)
            .cloned()
            .collect();
        let current = kept
            .iter()
            .fold(0u64, |acc, a| acc.saturating_add(a.total_bytes()))
            .saturating_add(self.borrowed_media_bytes);
        let mut total = current.saturating_add(incoming_bytes);
        if total <= self.budget_bytes {
            return Vec::new();
        }
        let mut actions = Vec::new();
        kept.sort_by_key(|a| a.last_used_seq);

        for item in &mut kept {
            if total <= self.budget_bytes {
                break;
            }
            let shrinkable = item.shrinkable_bytes();
            if shrinkable == 0 {
                continue;
            }
            let needed = total.saturating_sub(self.budget_bytes);
            let reclaim = shrinkable.min(needed);
            item.elastic_cache_bytes = item.elastic_cache_bytes.saturating_sub(reclaim);
            total = total.saturating_sub(reclaim);
            actions.push(ArenaAction::ShrinkElasticCache {
                id: item.id.clone(),
                new_cache_bytes: item.elastic_cache_bytes,
                reclaimed_bytes: reclaim,
            });
        }

        for item in &kept {
            if total <= self.budget_bytes {
                break;
            }
            if item.pinned {
                continue;
            }
            let reclaim = item.total_bytes();
            total = total.saturating_sub(reclaim);
            actions.push(ArenaAction::Evict {
                id: item.id.clone(),
                reclaimed_bytes: reclaim,
            });
        }
        actions
    }

    pub fn plan_three_tier_moe(
        model_total_bytes: u64,
        base_resident_bytes: u64,
        gpu_budget_bytes: u64,
        host_ram_budget_bytes: u64,
    ) -> TierPlacement {
        let gpu_bytes = model_total_bytes
            .min(gpu_budget_bytes)
            .max(base_resident_bytes.min(gpu_budget_bytes));
        let remaining_after_gpu = model_total_bytes.saturating_sub(gpu_bytes);
        let host_ram_bytes = remaining_after_gpu.min(host_ram_budget_bytes);
        let direct_ssd_bytes = remaining_after_gpu.saturating_sub(host_ram_bytes);
        TierPlacement {
            gpu_bytes,
            host_ram_bytes,
            direct_ssd_bytes,
        }
    }

    pub fn snapshot(&self, active_slots: u16) -> ResidencySnapshot {
        ResidencySnapshot {
            total_budget_bytes: self.budget_bytes,
            used_bytes: self.used_bytes(),
            borrowed_media_bytes: self.borrowed_media_bytes,
            active_slots,
            residents: self
                .allocations
                .iter()
                .map(|a| ResidentEntry {
                    id: a.id.clone(),
                    role: a.role,
                    model_id: a.model_id.clone(),
                    base_bytes: a.base_bytes,
                    elastic_cache_bytes: a.elastic_cache_bytes,
                    pinned: a.pinned,
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1_073_741_824;

    #[test]
    fn macos_wired_cap_shrinks_moe_cache_before_evicting_model() {
        let mut arena = ElasticMemoryArena::for_platform(MemoryPlatform::MacOsUnified, 24 * GIB);
        assert_eq!(arena.budget_bytes(), 24 * GIB * 70 / 100);

        arena.register(ElasticAllocation {
            id: "main".into(),
            role: Role::Think,
            model_id: "qwen4-35b-a3b".into(),
            base_bytes: 4 * GIB,
            elastic_cache_bytes: 12 * GIB,
            min_elastic_cache_bytes: 4 * GIB,
            pinned: true,
            last_used_seq: 0,
        });

        let actions = arena.plan_fit("autocomplete", 3 * GIB);
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            ArenaAction::ShrinkElasticCache {
                id,
                new_cache_bytes,
                reclaimed_bytes,
            } => {
                assert_eq!(id, "main");
                assert!(*reclaimed_bytes >= 2 * GIB);
                assert!(*new_cache_bytes >= 4 * GIB);
            }
            other => panic!("expected elastic shrink, got {other:?}"),
        }
    }

    #[test]
    fn evicts_unpinned_model_only_after_exhausting_elastic_shrink() {
        let mut arena = ElasticMemoryArena::for_platform(MemoryPlatform::DiscreteGpu, 16 * GIB);
        arena.register(ElasticAllocation {
            id: "embedder".into(),
            role: Role::Embedder,
            model_id: "embeddinggemma-2-q8".into(),
            base_bytes: 2 * GIB,
            elastic_cache_bytes: 0,
            min_elastic_cache_bytes: 0,
            pinned: false,
            last_used_seq: 0,
        });
        arena.register(ElasticAllocation {
            id: "main".into(),
            role: Role::Think,
            model_id: "qwen4-35b-a3b".into(),
            base_bytes: 4 * GIB,
            elastic_cache_bytes: 6 * GIB,
            min_elastic_cache_bytes: 4 * GIB,
            pinned: true,
            last_used_seq: 0,
        });

        let actions = arena.plan_fit("autocomplete", 5 * GIB);
        assert!(
            matches!(actions.first(), Some(ArenaAction::ShrinkElasticCache { id, .. }) if id == "main")
        );
        assert!(matches!(actions.last(), Some(ArenaAction::Evict { id, .. }) if id == "embedder"));
    }

    #[test]
    fn media_scratch_borrows_and_releases_without_idle_footprint() {
        let mut arena = ElasticMemoryArena::for_platform(MemoryPlatform::DiscreteGpu, 8 * GIB);
        assert_eq!(arena.used_bytes(), 0);
        assert!(arena.borrow_media_scratch(GIB));
        assert_eq!(arena.used_bytes(), GIB);
        arena.release_media_scratch(GIB);
        assert_eq!(arena.used_bytes(), 0);
    }

    #[test]
    fn three_tier_moe_spills_from_gpu_to_ram_to_direct_ssd() {
        let placement =
            ElasticMemoryArena::plan_three_tier_moe(30 * GIB, 4 * GIB, 10 * GIB, 12 * GIB);
        assert_eq!(placement.gpu_bytes, 10 * GIB);
        assert_eq!(placement.host_ram_bytes, 12 * GIB);
        assert_eq!(placement.direct_ssd_bytes, 8 * GIB);
    }
}
