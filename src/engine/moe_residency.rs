//! Pure-Rust Strata-inspired 3-tier MoE expert residency planner
//! (`Hot GPU VRAM` -> `Warm Pinned Host RAM` -> `Cold NVMe mmap`).
//!
//! Sparse MoE models such as `Inkling-2-Mini` (`24` physical layers x `128`
//! experts = `3,072` expert units, `8` active per token) exhibit strong
//! temporal locality across tokens. Keeping hot experts in VRAM, warm experts
//! in host RAM, and cold experts paged from NVMe lets a 9.12 GiB MoE model run
//! smoothly even when VRAM is tighter than the full weight footprint.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Unique `(layer_idx, expert_idx)` identifier for a routed MoE expert.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ExpertKey {
    pub layer: u16,
    pub expert: u16,
}

/// Memory tier currently holding an expert's quantized weight matrices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResidencyTier {
    /// Resident in GPU VRAM (zero-copy GPU execution).
    GpuVram,
    /// Resident in pinned host RAM (PCIe transfer or CPU miss execution).
    HostRam,
    /// Cold on NVMe/mmap storage (loaded on demand).
    NvmeMmap,
}

/// Single planned promotion/eviction move between tiers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResidencyMove {
    pub promote: ExpertKey,
    pub evict: Option<ExpertKey>,
    pub from: ResidencyTier,
    pub to: ResidencyTier,
    pub bytes: u64,
}

/// Snapshot telemetry for the 3-tier MoE expert cache.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResidencyTelemetry {
    pub total_experts: usize,
    pub vram_experts: usize,
    pub ram_experts: usize,
    pub nvme_experts: usize,
    pub vram_used_bytes: u64,
    pub vram_budget_bytes: u64,
    pub ram_used_bytes: u64,
    pub ram_budget_bytes: u64,
    pub vram_hits: u64,
    pub ram_hits: u64,
    pub nvme_misses: u64,
    pub gpu_hit_rate: f64,
}

#[derive(Debug, Clone)]
struct ExpertSlot {
    tier: ResidencyTier,
    bytes: u64,
    ema_heat: f64,
    last_step: u64,
}

/// Adaptive 3-tier MoE residency planner using exponential moving average (EMA)
/// activation heat with promotion hysteresis to avoid VRAM thrashing.
#[derive(Debug, Clone)]
pub struct MoeResidencyPlanner {
    slots: BTreeMap<ExpertKey, ExpertSlot>,
    vram_budget_bytes: u64,
    ram_budget_bytes: u64,
    vram_used_bytes: u64,
    ram_used_bytes: u64,
    ema_alpha: f64,
    promote_hysteresis: f64,
    step: u64,
    vram_hits: u64,
    ram_hits: u64,
    nvme_misses: u64,
}

impl MoeResidencyPlanner {
    /// Construct a planner for `num_layers` x `experts_per_layer` with uniform
    /// `expert_bytes` and explicit VRAM / RAM caps. Initial placement fills
    /// VRAM first, then host RAM, leaving any remainder on NVMe mmap.
    pub fn new(
        num_layers: u16,
        experts_per_layer: u16,
        expert_bytes: u64,
        vram_budget_bytes: u64,
        ram_budget_bytes: u64,
    ) -> Self {
        let mut slots = BTreeMap::new();
        let mut vram_used_bytes = 0u64;
        let mut ram_used_bytes = 0u64;

        for layer in 0..num_layers {
            for expert in 0..experts_per_layer {
                let tier = if vram_used_bytes.saturating_add(expert_bytes) <= vram_budget_bytes {
                    vram_used_bytes = vram_used_bytes.saturating_add(expert_bytes);
                    ResidencyTier::GpuVram
                } else if ram_used_bytes.saturating_add(expert_bytes) <= ram_budget_bytes {
                    ram_used_bytes = ram_used_bytes.saturating_add(expert_bytes);
                    ResidencyTier::HostRam
                } else {
                    ResidencyTier::NvmeMmap
                };
                slots.insert(
                    ExpertKey { layer, expert },
                    ExpertSlot {
                        tier,
                        bytes: expert_bytes,
                        ema_heat: 0.0,
                        last_step: 0,
                    },
                );
            }
        }

        Self {
            slots,
            vram_budget_bytes,
            ram_budget_bytes,
            vram_used_bytes,
            ram_used_bytes,
            ema_alpha: 0.25,
            promote_hysteresis: 1.20,
            step: 0,
            vram_hits: 0,
            ram_hits: 0,
            nvme_misses: 0,
        }
    }

    /// Record a token's routed expert activations, update EMA heat scores, and
    /// return up to `max_swaps` recommended VRAM/RAM promotion moves.
    pub fn record_activations(
        &mut self,
        active: &[ExpertKey],
        max_swaps: usize,
    ) -> Vec<ResidencyMove> {
        self.step = self.step.saturating_add(1);
        let decay = 1.0 - self.ema_alpha;
        for slot in self.slots.values_mut() {
            slot.ema_heat *= decay;
        }

        for &key in active {
            if let Some(slot) = self.slots.get_mut(&key) {
                slot.ema_heat += self.ema_alpha;
                slot.last_step = self.step;
                match slot.tier {
                    ResidencyTier::GpuVram => self.vram_hits = self.vram_hits.saturating_add(1),
                    ResidencyTier::HostRam => self.ram_hits = self.ram_hits.saturating_add(1),
                    ResidencyTier::NvmeMmap => {
                        self.nvme_misses = self.nvme_misses.saturating_add(1)
                    }
                }
            }
        }

        let mut moves = Vec::new();
        for _ in 0..max_swaps {
            // Find hottest expert NOT yet in VRAM.
            let Some((&promote_key, promote_heat, promote_tier, promote_bytes)) = self
                .slots
                .iter()
                .filter(|(_, s)| s.tier != ResidencyTier::GpuVram && s.ema_heat > 0.0)
                .max_by(|a, b| a.1.ema_heat.total_cmp(&b.1.ema_heat))
                .map(|(k, s)| (k, s.ema_heat, s.tier, s.bytes))
            else {
                break;
            };

            // Direct promotion if VRAM still has free headroom.
            if self.vram_used_bytes.saturating_add(promote_bytes) <= self.vram_budget_bytes {
                self.set_tier(promote_key, ResidencyTier::GpuVram);
                moves.push(ResidencyMove {
                    promote: promote_key,
                    evict: None,
                    from: promote_tier,
                    to: ResidencyTier::GpuVram,
                    bytes: promote_bytes,
                });
                continue;
            }

            // Otherwise compare against the coldest resident VRAM expert with hysteresis.
            let Some((&evict_key, evict_heat, evict_bytes)) = self
                .slots
                .iter()
                .filter(|(_, s)| s.tier == ResidencyTier::GpuVram)
                .min_by(|a, b| {
                    a.1.ema_heat
                        .total_cmp(&b.1.ema_heat)
                        .then_with(|| a.1.last_step.cmp(&b.1.last_step))
                })
                .map(|(k, s)| (k, s.ema_heat, s.bytes))
            else {
                break;
            };

            let threshold = evict_heat * self.promote_hysteresis + 1e-6;
            if promote_heat <= threshold {
                break;
            }

            // Demote victim to HostRam if RAM budget allows, else NvmeMmap.
            let victim_target = if self.ram_used_bytes.saturating_add(evict_bytes)
                <= self.ram_budget_bytes
                || promote_tier == ResidencyTier::HostRam
            {
                ResidencyTier::HostRam
            } else {
                ResidencyTier::NvmeMmap
            };
            self.set_tier(evict_key, victim_target);
            if self.vram_used_bytes.saturating_add(promote_bytes) <= self.vram_budget_bytes {
                self.set_tier(promote_key, ResidencyTier::GpuVram);
                moves.push(ResidencyMove {
                    promote: promote_key,
                    evict: Some(evict_key),
                    from: promote_tier,
                    to: ResidencyTier::GpuVram,
                    bytes: promote_bytes,
                });
            } else {
                // Roll back if sizes were mismatched.
                self.set_tier(evict_key, ResidencyTier::GpuVram);
                break;
            }
        }

        moves
    }

    fn set_tier(&mut self, key: ExpertKey, new_tier: ResidencyTier) {
        if let Some(slot) = self.slots.get_mut(&key) {
            if slot.tier == new_tier {
                return;
            }
            match slot.tier {
                ResidencyTier::GpuVram => {
                    self.vram_used_bytes = self.vram_used_bytes.saturating_sub(slot.bytes)
                }
                ResidencyTier::HostRam => {
                    self.ram_used_bytes = self.ram_used_bytes.saturating_sub(slot.bytes)
                }
                ResidencyTier::NvmeMmap => {}
            }
            match new_tier {
                ResidencyTier::GpuVram => {
                    self.vram_used_bytes = self.vram_used_bytes.saturating_add(slot.bytes)
                }
                ResidencyTier::HostRam => {
                    self.ram_used_bytes = self.ram_used_bytes.saturating_add(slot.bytes)
                }
                ResidencyTier::NvmeMmap => {}
            }
            slot.tier = new_tier;
        }
    }

    /// Look up the current residency tier of an expert.
    pub fn tier_of(&self, key: ExpertKey) -> Option<ResidencyTier> {
        self.slots.get(&key).map(|s| s.tier)
    }

    /// Snapshot current residency usage and hit-rate metrics.
    pub fn telemetry(&self) -> ResidencyTelemetry {
        let mut vram_experts = 0usize;
        let mut ram_experts = 0usize;
        let mut nvme_experts = 0usize;
        for slot in self.slots.values() {
            match slot.tier {
                ResidencyTier::GpuVram => vram_experts += 1,
                ResidencyTier::HostRam => ram_experts += 1,
                ResidencyTier::NvmeMmap => nvme_experts += 1,
            }
        }
        let total_lookups = self
            .vram_hits
            .saturating_add(self.ram_hits)
            .saturating_add(self.nvme_misses);
        let gpu_hit_rate = if total_lookups == 0 {
            0.0
        } else {
            self.vram_hits as f64 / total_lookups as f64
        };
        ResidencyTelemetry {
            total_experts: self.slots.len(),
            vram_experts,
            ram_experts,
            nvme_experts,
            vram_used_bytes: self.vram_used_bytes,
            vram_budget_bytes: self.vram_budget_bytes,
            ram_used_bytes: self.ram_used_bytes,
            ram_budget_bytes: self.ram_budget_bytes,
            vram_hits: self.vram_hits,
            ram_hits: self.ram_hits,
            nvme_misses: self.nvme_misses,
            gpu_hit_rate,
        }
    }
}
