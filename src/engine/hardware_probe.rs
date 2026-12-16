//! Unified cross-platform hardware capability probe for ARM64, x86_64,
//! Apple Silicon Metal, NVIDIA CUDA, AMD ROCm/HIP, and Vulkan.
//!
//! Consolidates CPU ISA detection, container-aware `sysinfo` memory measurement
//! (including Linux cgroup v1/v2 limits), `nvml-wrapper` NVIDIA probing, Linux
//! KFD + DRM sysfs AMD ROCm topology inspection, Apple Metal `iogpu.wired_limit_mb`
//! working-set calculation, hardware Vulkan ICD discovery, sanitized Windows
//! CIM fallback, and deterministic `SELFWARE_SIMULATE_HARDWARE_JSON` profiles
//! into a single structured [`HardwareProfile`].

use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::compute_backend::{
    probe_all_compute_backends, select_best_backend, ComputeBackendKind, ComputeBackendReport,
    ComputeDevicePreference,
};
use super::kv_cache::KvPrecision;
use super::quant_kernels::{detect_cpu_isa, CpuIsa};
use crate::boot::model::{
    find_boot_model_spec, required_ram_mb_for_spec, resolve_boot_model_context,
    BONSAI_27B_MODEL_ID, INKLING_2_MINI_MODEL_ID,
};

/// Cross-platform mobile thermal pressure classification mapping Apple
/// `NSProcessInfoThermalState` and Android `PowerManager.THERMAL_STATUS_*`
/// into four uniform tiers for context-window and P-core throttling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MobileThermalLevel {
    #[default]
    Nominal,
    Fair,
    Serious,
    Critical,
}
/// Hardware accelerator backend targeted by local inference engines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AcceleratorBackend {
    AppleMetal,
    NvidiaCuda,
    AmdRocmHip,
    Vulkan,
    CpuSimd,
    CpuArm64Neon,
    CpuX86Avx512,
    CpuX86Avx2,
    CpuPortable,
}

impl AcceleratorBackend {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AppleMetal => "metal",
            Self::NvidiaCuda => "cuda",
            Self::AmdRocmHip => "rocm-hip",
            Self::Vulkan => "vulkan",
            Self::CpuSimd => "cpu-simd",
            Self::CpuArm64Neon => "cpu-arm64-neon",
            Self::CpuX86Avx512 => "cpu-x86-avx512",
            Self::CpuX86Avx2 => "cpu-x86-avx2",
            Self::CpuPortable => "cpu-portable",
        }
    }

    pub fn is_gpu(self) -> bool {
        matches!(
            self,
            Self::AppleMetal | Self::NvidiaCuda | Self::AmdRocmHip | Self::Vulkan
        )
    }
}

/// GPU vendor classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GpuVendor {
    Apple,
    Nvidia,
    Amd,
    Intel,
    Other,
}

/// Detected GPU / unified-memory accelerator descriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuDevice {
    pub vendor: GpuVendor,
    pub name: String,
    pub vram_total_mb: u64,
    pub vram_free_mb: u64,
    /// True when `vram_free_mb` was measured from the driver/sysfs rather than
    /// unknown (`AGENTS.md` Rule 4: never claim 100% of total FB heap is free
    /// when free VRAM could not be measured). Defaults to `false` when omitted
    /// in simulated JSON profiles so unmeasured fields cannot masquerade as
    /// live occupancy measurements.
    #[serde(default)]
    pub vram_free_measured: bool,
    pub unified_memory: bool,
    /// Optional target ISA tag (e.g. `"sm_89"`, `"gfx1201"`, `"apple-m2-max"`).
    #[serde(default)]
    pub arch_tag: Option<String>,
}

impl GpuDevice {
    /// Usable VRAM in MiB for discrete GPUs (`vram_free_mb` when measured, else `0`
    /// — `AGENTS.md` Rule 4: never estimate free discrete VRAM when driver/sysfs
    /// occupancy was not measured).
    pub fn usable_discrete_vram_mb(&self) -> u64 {
        if self.unified_memory || !self.vram_free_measured {
            return 0;
        }
        self.vram_free_mb.min(self.vram_total_mb)
    }
}

/// Complete measured (or explicitly simulated) hardware profile of the machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub os: String,
    pub arch: String,
    pub cpu_brand: String,
    pub cpu_cores: usize,
    pub cpu_isa: CpuIsa,
    pub ram_total_mb: u64,
    pub ram_available_mb: u64,
    /// True when `ram_available_mb` comes from a live available/used measurement;
    /// false when the OS reported neither `available_memory` nor `used_memory`
    /// (or when omitted in simulated JSON).
    #[serde(default)]
    pub ram_available_measured: bool,
    #[serde(default)]
    pub gpus: Vec<GpuDevice>,
    /// Optional detected NVIDIA CUDA driver version `(major, minor)` (e.g. `(12, 4)`, `(11, 8)`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cuda_driver_version: Option<(u32, u32)>,
    #[serde(default)]
    pub vulkan_available: bool,
    #[serde(default)]
    pub metal_tensor_disable_quirk: bool,
    /// Optional explicit Apple Metal working-set override (`sysctl iogpu.wired_limit_mb`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metal_working_set_mb: Option<u64>,
    /// Optional simulated free disk space in MiB for hermetic `--hardware-matrix-check`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk_available_mb: Option<u64>,
    /// True when loaded via `SELFWARE_SIMULATE_HARDWARE_JSON` or [`Self::from_json_str`].
    #[serde(default)]
    pub simulated: bool,
}

impl HardwareProfile {
    /// Parse a deterministic simulated [`HardwareProfile`] from JSON, marking
    /// `simulated = true` (`AGENTS.md` Rule 3: honest simulation tagging).
    pub fn from_json_str(raw: &str) -> Result<Self> {
        let mut profile: Self =
            serde_json::from_str(raw).context("parsing simulated HardwareProfile JSON")?;
        profile.simulated = true;
        Ok(profile)
    }

    /// Parse `SELFWARE_SIMULATE_HARDWARE_JSON` (either inline JSON `{...}` or `@path.json`).
    pub fn from_simulated_env_value(val: &str) -> Result<Self> {
        let trimmed = val.trim();
        if let Some(path_str) = trimmed.strip_prefix('@') {
            let content = std::fs::read_to_string(path_str.trim())
                .with_context(|| format!("reading simulated hardware JSON file `{path_str}`"))?;
            Self::from_json_str(&content)
        } else {
            Self::from_json_str(trimmed)
        }
    }

    /// Highest-capacity detected GPU device, if any.
    ///
    /// Among discrete GPUs with measured free VRAM (`vram_free_measured == true`),
    /// prefers `(usable_discrete_vram_mb(), vram_total_mb)` while preserving
    /// `vram_total_mb` fallback for unified-memory or unmeasured GPUs and keeping
    /// viable (`>= 2,048 MiB` or unified) accelerators ahead of tiny display carveouts.
    pub fn primary_gpu(&self) -> Option<&GpuDevice> {
        self.gpus
            .iter()
            .enumerate()
            .max_by_key(|&(idx, g)| {
                let viable = g.unified_memory || g.vram_total_mb >= 2_048;
                let primary_mb = if !g.unified_memory && g.vram_free_measured {
                    g.usable_discrete_vram_mb()
                } else {
                    g.vram_total_mb
                };
                (viable, primary_mb, g.vram_total_mb, std::cmp::Reverse(idx))
            })
            .map(|(_, g)| g)
    }

    /// Enumerate detected NVIDIA GPUs paired with their zero-based CUDA ordinal
    /// (`0..nvidia_count`) in enumeration order.
    pub fn nvidia_gpus_indexed(&self) -> Vec<(usize, &GpuDevice)> {
        self.gpus
            .iter()
            .filter(|g| g.vendor == GpuVendor::Nvidia)
            .enumerate()
            .collect()
    }

    /// Return the zero-based CUDA ordinal (`0..nvidia_count`) of the NVIDIA GPU
    /// with the highest measured usable discrete VRAM that alone satisfies
    /// `gpu.usable_discrete_vram_mb() >= required_ram_mb.max(3_072)`.
    pub fn best_single_nvidia_gpu_for(&self, required_ram_mb: u64) -> Option<usize> {
        let threshold = required_ram_mb.max(3_072);
        self.nvidia_gpus_indexed()
            .into_iter()
            .filter(|(_, g)| g.usable_discrete_vram_mb() >= threshold)
            .max_by_key(|&(ord, g)| {
                (
                    g.usable_discrete_vram_mb(),
                    g.vram_total_mb,
                    std::cmp::Reverse(ord),
                )
            })
            .map(|(ord, _)| ord)
    }

    /// Single-card usable discrete VRAM (in MiB) on the primary discrete GPU.
    /// Used by single-device pure-Rust native engines (`GpuComputeExecutor::open_cuda` /
    /// `open_amd`) that upload all layers onto one GPU rather than splitting across cards.
    pub fn single_device_discrete_vram_mb(&self) -> u64 {
        self.primary_gpu()
            .filter(|g| !g.unified_memory && g.vram_total_mb > 0)
            .map(|g| g.usable_discrete_vram_mb())
            .unwrap_or(0)
    }

    /// Pooled usable discrete VRAM (in MiB) across discrete GPUs matching the
    /// primary GPU's vendor (supports multi-GPU splits such as `2x24GB CUDA`
    /// while ignoring tiny iGPUs from another vendor).
    pub fn usable_discrete_vram_mb(&self) -> u64 {
        let Some(primary) = self.primary_gpu().filter(|g| !g.unified_memory) else {
            return 0;
        };
        if primary.vram_total_mb == 0 {
            return 0;
        }
        let multi: Vec<&GpuDevice> = self
            .gpus
            .iter()
            .filter(|g| !g.unified_memory && g.vendor == primary.vendor && g.vram_total_mb >= 2_048)
            .collect();
        if multi.is_empty() {
            primary.usable_discrete_vram_mb()
        } else {
            multi.into_iter().fold(0u64, |acc, g| {
                acc.saturating_add(g.usable_discrete_vram_mb())
            })
        }
    }

    /// Effective accelerator memory budget in MiB:
    /// - Unified memory on Apple Silicon: `iogpu.wired_limit_mb` (if positive) or
    ///   `ram_total_mb * 3 / 4`, capped by `ram_available_mb` (and `vram_free_mb` when measured).
    /// - Unified memory on Linux/Windows APUs (e.g. Strix Halo): usable unified pool
    ///   capped by `ram_available_mb`.
    /// - Discrete GPU with `vram_total_mb > 0` and an active GPU backend:
    ///   usable/free discrete VRAM (`usable_discrete_vram_mb()`).
    /// - CPU-only or `0`-FB / `< 2 GiB` non-GPU-accelerated nodes: `ram_available_mb`.
    pub fn effective_accelerator_memory_mb(&self) -> u64 {
        let Some(gpu) = self.primary_gpu() else {
            return if self.ram_available_measured {
                self.ram_available_mb
            } else {
                0
            };
        };

        if gpu.unified_memory {
            let working_set_cap = if gpu.vendor == GpuVendor::Apple {
                self.metal_working_set_mb
                    .filter(|&m| m > 0)
                    .map(|m| m.min(gpu.vram_total_mb.max(self.ram_total_mb)))
                    .unwrap_or_else(|| gpu.vram_total_mb.saturating_mul(3) / 4)
            } else {
                gpu.vram_total_mb.max(self.ram_total_mb)
            };
            let avail_cap = if gpu.vram_free_measured && self.ram_available_measured {
                self.ram_available_mb.min(gpu.vram_free_mb)
            } else if gpu.vram_free_measured {
                gpu.vram_free_mb
            } else if self.ram_available_measured {
                self.ram_available_mb
            } else {
                0
            };
            return working_set_cap.min(avail_cap);
        }

        if gpu.vram_total_mb == 0 || !self.preferred_backend().is_gpu() {
            return if self.ram_available_measured {
                self.ram_available_mb
            } else {
                0
            };
        }

        self.usable_discrete_vram_mb()
    }

    /// Select the host CPU [`AcceleratorBackend`] matching this machine's SIMD ISA.
    pub fn cpu_backend(&self) -> AcceleratorBackend {
        match self.cpu_isa {
            CpuIsa::X86Avx512Vnni => AcceleratorBackend::CpuX86Avx512,
            CpuIsa::X86Avx2Fma => AcceleratorBackend::CpuX86Avx2,
            CpuIsa::Arm64Neon
            | CpuIsa::Arm64NeonDotProd
            | CpuIsa::Arm64NeonI8mm
            | CpuIsa::Arm64Sme2 => AcceleratorBackend::CpuArm64Neon,
            CpuIsa::Scalar => AcceleratorBackend::CpuPortable,
        }
    }

    /// Select the preferred [`AcceleratorBackend`] for this hardware profile.
    /// Avoids selecting `AmdRocmHip` (or tiny iGPU Vulkan) when `vram_total_mb < 2_048`
    /// (e.g. 512 MiB Ryzen desktop iGPU carveouts `gfx1036` or 0-FB KFD nodes).
    pub fn preferred_backend(&self) -> AcceleratorBackend {
        if self.os == "ios" && self.arch == "aarch64" {
            return AcceleratorBackend::AppleMetal;
        }
        if let Some(gpu) = self.primary_gpu() {
            match gpu.vendor {
                GpuVendor::Apple
                    if (self.os == "macos" || self.os == "ios") && self.arch == "aarch64" =>
                {
                    return AcceleratorBackend::AppleMetal;
                }
                GpuVendor::Nvidia if gpu.vram_total_mb > 0 || gpu.unified_memory => {
                    return AcceleratorBackend::NvidiaCuda;
                }
                GpuVendor::Amd => {
                    let viable_vram = gpu.vram_total_mb >= 2_048
                        || (gpu.unified_memory && self.ram_total_mb >= 4_096);
                    if viable_vram {
                        if gpu.arch_tag.is_some() && self.os == "linux" {
                            return AcceleratorBackend::AmdRocmHip;
                        }
                        if self.vulkan_available {
                            return AcceleratorBackend::Vulkan;
                        }
                        return AcceleratorBackend::AmdRocmHip;
                    }
                }
                GpuVendor::Intel | GpuVendor::Other
                    if self.vulkan_available
                        && (gpu.vram_total_mb >= 2_048 || gpu.unified_memory) =>
                {
                    return AcceleratorBackend::Vulkan;
                }
                _ => {}
            }
        }
        self.cpu_backend()
    }

    /// True when this machine has an active GPU backend whose **measured** usable
    /// memory covers `required_ram_mb` (and `>= 3,072 MiB` on discrete GPUs so
    /// tiny <=2 GiB display/laptop dGPUs keep layers on host RAM with `gpu_layers = 0`).
    pub fn can_offload_gpu_memory(&self, required_ram_mb: u64) -> bool {
        if !self.preferred_backend().is_gpu() || !self.ram_available_measured {
            return false;
        }
        let Some(gpu) = self.primary_gpu() else {
            return false;
        };
        if gpu.unified_memory {
            gpu.vram_free_measured
                && self.effective_accelerator_memory_mb() >= required_ram_mb
                && self.ram_available_mb >= required_ram_mb
        } else {
            self.usable_discrete_vram_mb() >= required_ram_mb.max(3_072)
        }
    }

    /// Evaluate whether this machine's usable accelerator/host memory can run
    /// cohort `model_id` at `ctx_size` comfortably without OOM or unusable prefill:
    /// - Tier 4 (`inkling-2-mini-gsq-rco-q2k-xl`, req `10,900..11,600 MiB`):
    ///   - Discrete GPU (`gpu_layers = 99`): `can_offload_gpu_memory(req)` and `ram_available_mb >= 2,048`
    ///   - Unified GPU (Apple Metal / Unified APU): `can_offload_gpu_memory(req)`
    ///   - CPU execution (`gpu_layers = 0`): `cpu_cores >= 8` and `ram_available_mb >= req.max(16_384)`
    /// - Tier 3 (`ternary-bonsai-2.5-27b-ptq1`, req `7,450..7,700 MiB`):
    ///   - Discrete GPU (`gpu_layers = 99`): `can_offload_gpu_memory(req)` and `ram_available_mb >= 1,536`
    ///   - Unified GPU: `can_offload_gpu_memory(req)`
    ///   - CPU execution (`gpu_layers = 0`): `cpu_cores >= 8` and `ram_available_mb >= req.max(12_288)`
    /// - Tier 1 & Tier 2 (`boot-assistant`, `lfm3-1.7b-gsq-1gb`, `lfm3-1.7b-gsq-slq`):
    ///   - Fits if discrete VRAM (`can_offload_gpu_memory(req)` + `>= 520 MiB` host RAM),
    ///     unified working set, or `ram_available_mb` (`gpu_layers = 0`) meets `req`.
    pub fn can_fit_cohort_model(&self, model_id: &str, ctx_size: usize) -> bool {
        if !self.ram_available_measured {
            return false;
        }
        let Some(spec) = find_boot_model_spec(model_id) else {
            return false;
        };
        let req_mb = required_ram_mb_for_spec(spec, ctx_size);
        let has_unified_gpu = self.primary_gpu().is_some_and(|g| g.unified_memory);
        let gpu_offload_fits = self.can_offload_gpu_memory(req_mb);

        if spec.id == INKLING_2_MINI_MODEL_ID {
            if gpu_offload_fits {
                return has_unified_gpu || self.ram_available_mb >= 2_048;
            }
            return !has_unified_gpu
                && self.cpu_cores >= 8
                && self.ram_available_mb >= req_mb.max(16_384);
        }

        if spec.id == BONSAI_27B_MODEL_ID {
            if gpu_offload_fits {
                return has_unified_gpu || self.ram_available_mb >= 1_536;
            }
            return !has_unified_gpu
                && self.cpu_cores >= 8
                && self.ram_available_mb >= req_mb.max(12_288);
        }

        // Tier 1 (FunctionGemma 270M) & Tier 2 (LFM3 1.7B): run cleanly on GPU, unified, or CPU.
        if gpu_offload_fits {
            return has_unified_gpu || self.ram_available_mb >= 520;
        }
        if has_unified_gpu {
            return false;
        }
        self.ram_available_mb >= req_mb
    }

    /// Recommend the highest local model tier from Selfware's 4-tier cohort that
    /// fits comfortably on **usable/free** memory (`AGENTS.md` Rule 4):
    /// - Tier 4 (`inkling-2-mini-gsq-rco-q2k-xl` @ 32k): `>= 10,900 MiB` free discrete VRAM
    ///   (`+ >= 2,048 MiB` free host RAM), `>= 10,900 MiB` usable unified Metal/APU working set,
    ///   or CPU-only with `>= 8` cores and `>= 16,384 MiB` free RAM.
    /// - Tier 3 (`ternary-bonsai-2.5-27b-ptq1` @ 32k): `>= 7,600 MiB` free discrete VRAM
    ///   (`+ >= 1,536 MiB` free host RAM), `>= 7,600 MiB` usable unified Metal/APU working set,
    ///   or CPU-only with `>= 8` cores and `>= 12,288 MiB` free RAM.
    /// - Tier 2 (`lfm3-1.7b-gsq-1gb` @ 64k): `>= 1,580 MiB` usable accelerator or host RAM.
    /// - Tier 1 (`boot-assistant` / `functiongemma-270m-it`): `>= 520 MiB` usable RAM.
    /// - Remote (`openrouter-free`): `< 520 MiB` free RAM.
    pub fn recommended_cohort_model_id(&self) -> &'static str {
        if self.can_fit_cohort_model(INKLING_2_MINI_MODEL_ID, 32_768) {
            INKLING_2_MINI_MODEL_ID
        } else if self.can_fit_cohort_model(BONSAI_27B_MODEL_ID, 32_768) {
            BONSAI_27B_MODEL_ID
        } else if self.can_fit_cohort_model("lfm3-1.7b-gsq-1gb", 65_536) {
            "lfm3-1.7b-gsq-1gb"
        } else if self.can_fit_cohort_model("boot-assistant", 8_192) {
            "boot-assistant"
        } else {
            "openrouter-free"
        }
    }

    /// Explain *why* `recommended_cohort_model_id()` was selected for this machine.
    pub fn recommendation_rationale(&self) -> String {
        let rec = self.recommended_cohort_model_id();
        let accel_mb = self.effective_accelerator_memory_mb();
        let backend = self.preferred_backend();
        match rec {
            INKLING_2_MINI_MODEL_ID => {
                if self.can_offload_gpu_memory(10_900) {
                    if let Some(gpu) = self.primary_gpu() {
                        if gpu.unified_memory {
                            return format!(
                                "{} unified memory exposes {} MiB usable working set (>= 10,900 MiB required for Inkling-2-Mini Q2_K_XL with bounded SWA).",
                                gpu.name, accel_mb
                            );
                        }
                        return format!(
                            "{} provides {} MiB usable discrete VRAM on `{}` (>= 10,900 MiB required for Inkling-2-Mini Q2_K_XL) with {} MiB free host RAM.",
                            gpu.name,
                            self.usable_discrete_vram_mb(),
                            backend.as_str(),
                            self.ram_available_mb
                        );
                    }
                }
                if let Some(gpu) = self.primary_gpu().filter(|g| !g.unified_memory) {
                    format!(
                        "{}-core CPU (`{}`) with {} MiB free RAM (>= 16,384 MiB CPU threshold) runs Inkling-2-Mini on host RAM (`gpu_layers=0`; {} usable discrete VRAM is {} MiB < 10,900 MiB).",
                        self.cpu_cores,
                        self.cpu_isa.label(),
                        self.ram_available_mb,
                        gpu.name,
                        self.usable_discrete_vram_mb()
                    )
                } else {
                    format!(
                        "{}-core CPU (`{}`) with {} MiB free RAM (>= 16,384 MiB CPU threshold) can run Inkling-2-Mini's sparse 128E/8A MoE (~2.5B active params/token).",
                        self.cpu_cores,
                        self.cpu_isa.label(),
                        self.ram_available_mb
                    )
                }
            }
            BONSAI_27B_MODEL_ID => {
                if self.can_offload_gpu_memory(7_600) {
                    if let Some(gpu) = self.primary_gpu() {
                        if gpu.unified_memory {
                            return format!(
                                "{} unified working set ({} MiB) fits Tier 3 Ternary-Bonsai-2.5-27B PTQ1_0 (>= 7,600 MiB) while staying safely below Tier 4's 10,900 MiB ceiling.",
                                gpu.name, accel_mb
                            );
                        }
                        return format!(
                            "{} provides {} MiB usable discrete VRAM (>= 7,600 MiB for Ternary-Bonsai-2.5-27B PTQ1_0; below 10,900 MiB for Tier 4 Inkling-2-Mini).",
                            gpu.name,
                            self.usable_discrete_vram_mb()
                        );
                    }
                }
                if let Some(gpu) = self.primary_gpu().filter(|g| !g.unified_memory) {
                    format!(
                        "{}-core CPU (`{}`) with {} MiB free RAM (>= 12,288 MiB CPU threshold) fits Tier 3 Ternary-Bonsai-2.5-27B PTQ1_0 on host RAM (`gpu_layers=0`; {} usable discrete VRAM is {} MiB < 7,600 MiB).",
                        self.cpu_cores,
                        self.cpu_isa.label(),
                        self.ram_available_mb,
                        gpu.name,
                        self.usable_discrete_vram_mb()
                    )
                } else {
                    format!(
                        "{}-core CPU (`{}`) with {} MiB free RAM (>= 12,288 MiB CPU threshold) fits Tier 3 Ternary-Bonsai-2.5-27B PTQ1_0.",
                        self.cpu_cores,
                        self.cpu_isa.label(),
                        self.ram_available_mb
                    )
                }
            }
            "lfm3-1.7b-gsq-1gb" => {
                if !self.can_offload_gpu_memory(1_580) {
                    if self.ram_available_mb >= 7_600 && self.cpu_cores < 8 {
                        format!(
                            "CPU-only host has {} MiB free RAM but only {} cores (< 8 cores needed for viable 27B CPU prefill); recommending fast Tier 2 LFM3-1.7B-GSQ (< 2 GiB RSS, 64k–256k ctx).",
                            self.ram_available_mb, self.cpu_cores
                        )
                    } else if self.ram_available_mb >= 7_600 && self.ram_available_mb < 12_288 {
                        format!(
                            "CPU-only {}-core host has {} MiB free RAM (< 12,288 MiB needed for comfortable 27B CPU execution + OS headroom); recommending fast Tier 2 LFM3-1.7B-GSQ (or `lfm3-1.7b-gsq-slq`).",
                            self.cpu_cores, self.ram_available_mb
                        )
                    } else {
                        format!(
                            "CPU host (`{}`, {} MiB free RAM) fits Tier 2 LFM3-1.7B-GSQ (>= 1,580 MiB required at 64k ctx).",
                            self.cpu_isa.label(),
                            self.ram_available_mb
                        )
                    }
                } else {
                    format!(
                        "Usable accelerator memory ({} MiB on `{}`) is below Tier 3's 7,600 MiB requirement; Tier 2 LFM3-1.7B-GSQ (and `lfm3-1.7b-gsq-slq` when >= 2,150 MiB) runs fast on GPU.",
                        accel_mb,
                        backend.as_str()
                    )
                }
            }
            "boot-assistant" => format!(
                "Tight available memory ({} MiB free, between 520 and 1,579 MiB): Tier 1 FunctionGemma 270M IT (~476 MiB RSS) fits safely.",
                self.ram_available_mb
            ),
            _ => format!(
                "Available memory ({} MiB{}) is below Tier 1's 520 MiB minimum; connect a zero-local-RAM remote/LAN endpoint (`openrouter-free` or `selfware-design`).",
                self.ram_available_mb,
                if self.ram_available_measured {
                    ""
                } else {
                    ", free RAM unmeasured"
                }
            ),
        }
    }

    /// Concise human-readable hardware summary line.
    pub fn summary_line(&self) -> String {
        let sim_prefix = if self.simulated {
            "[SIMULATED_HARDWARE] "
        } else {
            ""
        };
        let gpu_desc = match self.primary_gpu() {
            Some(g) if g.unified_memory => format!(
                "{} ({} MiB unified, {} MiB usable)",
                g.name,
                g.vram_total_mb,
                self.effective_accelerator_memory_mb()
            ),
            Some(g) if g.vram_free_measured => format!(
                "{} ({} / {} MiB free VRAM)",
                g.name, g.vram_free_mb, g.vram_total_mb
            ),
            Some(g) => format!("{} ({} MiB VRAM, free unmeasured)", g.name, g.vram_total_mb),
            None => "none (CPU only)".to_string(),
        };
        let ram_desc = if self.ram_available_measured {
            format!("{} / {} MiB free", self.ram_available_mb, self.ram_total_mb)
        } else {
            format!("{} MiB total (free unmeasured)", self.ram_total_mb)
        };
        format!(
            "{sim_prefix}{}/{} | CPU: {} ({} cores, {}) | RAM: {} | GPU: {} | backend: {}",
            self.os,
            self.arch,
            self.cpu_brand,
            self.cpu_cores,
            self.cpu_isa.label(),
            ram_desc,
            gpu_desc,
            self.preferred_backend().as_str()
        )
    }
}

/// Pure helper computing `(ram_total_mb, ram_available_mb, ram_available_measured)`
/// from `sysinfo` byte readings and optional Linux cgroup limits (`AGENTS.md` Rule 4).
///
/// - Never reports `ram_available_mb = ram_total_mb` when `host_avail_bytes == 0`:
///   falls back to `host_total_bytes - host_used_bytes` when `host_used_bytes > 0`,
///   or `(total_mb, 0, false)` when free RAM is genuinely unknown.
/// - Clamps `total` and `available` to Linux container `cgroup` limits when non-zero.
pub fn clamp_memory_to_cgroup(
    host_total_bytes: u64,
    host_avail_bytes: u64,
    host_used_bytes: u64,
    cgroup_total_bytes: u64,
    cgroup_free_bytes: u64,
    cgroup_rss_bytes: u64,
) -> (u64, u64, bool) {
    let mut total = host_total_bytes;
    let (mut avail, mut measured) = if host_avail_bytes > 0 {
        (host_avail_bytes.min(total), true)
    } else if host_used_bytes > 0 && total > 0 {
        (total.saturating_sub(host_used_bytes), true)
    } else {
        (0, false)
    };

    if cgroup_total_bytes > 0 && (total == 0 || cgroup_total_bytes < total) {
        total = cgroup_total_bytes;
        avail = avail.min(total);
        let cg_avail = if cgroup_free_bytes > 0 {
            Some(cgroup_free_bytes.min(total))
        } else if cgroup_rss_bytes > 0 {
            Some(total.saturating_sub(cgroup_rss_bytes))
        } else {
            None
        };
        if let Some(cg_avail) = cg_avail {
            if measured {
                avail = avail.min(cg_avail);
            } else {
                avail = cg_avail;
                measured = true;
            }
        }
    } else if cgroup_free_bytes > 0 && measured {
        avail = avail.min(cgroup_free_bytes).min(total);
    }

    (total / (1024 * 1024), avail / (1024 * 1024), measured)
}

/// Probe the live host machine (or `SELFWARE_SIMULATE_HARDWARE_JSON` when set).
/// Never panics and never spawns unsanitized subprocesses (`AGENTS.md` Rule 5).
pub fn probe_hardware() -> HardwareProfile {
    if let Ok(sim_raw) = std::env::var("SELFWARE_SIMULATE_HARDWARE_JSON") {
        let trimmed = sim_raw.trim();
        if !trimmed.is_empty() {
            if let Ok(sim) = HardwareProfile::from_simulated_env_value(trimmed) {
                return sim;
            }
        }
    }

    use sysinfo::{CpuRefreshKind, MemoryRefreshKind, RefreshKind, System};

    let mut sys = System::new_with_specifics(
        RefreshKind::nothing()
            .with_memory(MemoryRefreshKind::everything())
            .with_cpu(CpuRefreshKind::nothing()),
    );
    sys.refresh_memory();
    sys.refresh_cpu_list(CpuRefreshKind::nothing());

    let (cg_total, cg_free, cg_rss) = sys
        .cgroup_limits()
        .map(|cg| (cg.total_memory, cg.free_memory, cg.rss))
        .unwrap_or((0, 0, 0));

    let (ram_total_mb, mut ram_available_mb, mut ram_available_measured) = clamp_memory_to_cgroup(
        sys.total_memory(),
        sys.available_memory(),
        sys.used_memory(),
        cg_total,
        cg_free,
        cg_rss,
    );
    if let Some(jetsam_avail_mb) = ios_available_memory_mb() {
        ram_available_mb = if ram_available_measured {
            ram_available_mb.min(jetsam_avail_mb)
        } else {
            jetsam_avail_mb
        };
        ram_available_measured = true;
    }

    let cpu_cores = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(1);
    let cpu_brand = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{}-cpu", std::env::consts::ARCH));
    let cpu_isa = detect_cpu_isa();

    let mut gpus = Vec::new();
    let mut cuda_driver_version = None;
    let mut metal_working_set_mb = None;
    probe_nvidia_nvml(&mut gpus, &mut cuda_driver_version);
    probe_amd_kfd(&mut gpus);
    probe_linux_drm_sysfs_fallback(&mut gpus);
    probe_apple_silicon(
        &mut gpus,
        &mut metal_working_set_mb,
        &cpu_brand,
        ram_total_mb,
        ram_available_mb,
        ram_available_measured,
    );
    probe_windows_cim_fallback(&mut gpus);

    let vulkan_available = detect_vulkan_icd();
    let metal_tensor_disable_quirk = detect_m5_metal_tensor_quirk(&cpu_brand);

    HardwareProfile {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        cpu_brand,
        cpu_cores,
        cpu_isa,
        ram_total_mb,
        ram_available_mb,
        ram_available_measured,
        gpus,
        cuda_driver_version,
        vulkan_available,
        metal_tensor_disable_quirk,
        metal_working_set_mb,
        disk_available_mb: None,
        simulated: false,
    }
}

/// Map a recommended local cohort model id (from
/// [`HardwareProfile::recommended_cohort_model_id`]) to the exact verified
/// recipe card name in [`crate::boot::cards::CARDS`].
pub fn recommended_card_name_for_model_id(model_id: &str) -> &'static str {
    match model_id.trim() {
        INKLING_2_MINI_MODEL_ID => "local-inkling-2-mini",
        BONSAI_27B_MODEL_ID => "local-bonsai-27b",
        "lfm3-1.7b-gsq-slq" => "local-lfm3-slq",
        "lfm3-1.7b-gsq-1gb" | "lfm3-1.7b-gsq-64k" => "local-lfm3-64k",
        "lfm3-1.7b-gsq-128k" => "local-lfm3-128k",
        "lfm3-1.7b-gsq-256k" => "local-lfm3-256k",
        "boot-assistant" => "local-bundled",
        "openrouter-free" => "openrouter-free",
        _ => "local-bundled",
    }
}

/// Derive an honest recommended KV-cache storage precision from measured usable
/// RAM/VRAM, GPU offload status, and context length for `recommended_model_id`
/// (`AGENTS.md` Rules 3–4):
/// - [`KvPrecision::RotatedQ4_0`]:
///   - CPU-only / `cpu-simd` execution (`!gpu_offload`), where 4-bit rotated KV
///     is both faster (+1.9% to +10.4% across Apple NEON and x86 AVX-512F) and
///     ~1.89x smaller than `Q8_0`;
///   - Unmeasured memory (`budget_mb == 0`), `<= 16 GiB` (`<= 16_384 MiB`)
///     accelerator budgets, tight headroom above model weights (`< 2_048 MiB`),
///     long contexts (`>= 131_072` tokens), or mid-tier `16–24 GiB` GPUs at
///     `>= 32_768`-token contexts.
/// - [`KvPrecision::F16`]: when a GPU or unified-memory accelerator exposes ample
///   usable memory (`>= 24_576 MiB` total budget and `>= 8_192 MiB` headroom above
///   weights) at standard contexts (`<= 65_536` tokens).
/// - [`KvPrecision::Q8_0`]: balanced fallback for mid-tier `16–24 GiB` GPUs with
///   ample headroom (`>= 2_048 MiB`) at shorter contexts (`< 32_768` tokens).
pub fn recommend_pc_kv_precision(
    hw: &HardwareProfile,
    recommended_model_id: &str,
    context_length: usize,
) -> KvPrecision {
    if context_length >= 131_072 {
        return KvPrecision::RotatedQ4_0;
    }
    let spec = find_boot_model_spec(recommended_model_id);
    let weight_mb = spec
        .map(|s| s.size_bytes.div_ceil(1024 * 1024))
        .unwrap_or(0);
    let req_mb = spec
        .map(|s| required_ram_mb_for_spec(s, context_length))
        .unwrap_or(0);

    let gpu_offload = hw.can_offload_gpu_memory(req_mb);
    if !gpu_offload {
        return KvPrecision::RotatedQ4_0;
    }

    let budget_mb = hw.effective_accelerator_memory_mb();
    if budget_mb == 0 || budget_mb <= 16_384 {
        return KvPrecision::RotatedQ4_0;
    }

    let headroom_mb = budget_mb.saturating_sub(weight_mb);
    if headroom_mb < 2_048 {
        return KvPrecision::RotatedQ4_0;
    }

    if budget_mb >= 24_576 && headroom_mb >= 8_192 && context_length <= 65_536 {
        return KvPrecision::F16;
    }

    if context_length >= 32_768 {
        return KvPrecision::RotatedQ4_0;
    }

    KvPrecision::Q8_0
}

/// Query live iOS Jetsam per-process available memory headroom in MiB via
/// Apple's `<os/proc.h>` `os_proc_available_memory()` (iOS 13+).
///
/// Returns `None` on non-iOS targets or if the runtime reports `0` bytes.
pub fn ios_available_memory_mb() -> Option<u64> {
    #[cfg(target_os = "ios")]
    {
        extern "C" {
            fn os_proc_available_memory() -> usize;
        }
        // SAFETY: `os_proc_available_memory()` is a thread-safe libSystem C query
        // available on iOS 13+ returning remaining bytes before Jetsam termination.
        let bytes = unsafe { os_proc_available_memory() };
        if bytes == 0 {
            None
        } else {
            Some((bytes as u64) / (1024 * 1024))
        }
    }
    #[cfg(not(target_os = "ios"))]
    {
        None
    }
}

/// Recommend a safe mobile `(context_length, KvPrecision)` pair given measured
/// available memory (e.g. iOS Jetsam headroom or Android available RAM in MiB),
/// target `model_id`, and live [`MobileThermalLevel`]:
/// - Always prefers 4-bit [`KvPrecision::RotatedQ4_0`] on mobile memory budgets
///   (`<= 16_384 MiB`) and whenever thermally throttled (`Serious` / `Critical`).
/// - Caps context safely by available RAM tier:
///   - `<= 2_048 MiB` -> `4_096`
///   - `<= 4_096 MiB` -> `8_192`
///   - `<= 8_192 MiB` -> `16_384`
///   - `> 8_192 MiB` -> `32_768`
/// - Steps context down one tier (`base / 2`, minimum `2_048`) under
///   [`MobileThermalLevel::Serious`] or [`MobileThermalLevel::Critical`] thermal
///   pressure.
pub fn mobile_recommended_context_and_kv(
    available_ram_mb: u64,
    model_id: &str,
    thermal: MobileThermalLevel,
) -> (usize, KvPrecision) {
    let spec_weight_mb = find_boot_model_spec(model_id)
        .map(|s| s.size_bytes.div_ceil(1024 * 1024))
        .unwrap_or(0);

    let mut base_ctx = if available_ram_mb <= 2_048 {
        4_096
    } else if available_ram_mb <= 4_096 {
        8_192
    } else if available_ram_mb <= 8_192 {
        16_384
    } else {
        32_768
    };

    if spec_weight_mb > 0 && spec_weight_mb >= available_ram_mb {
        base_ctx = base_ctx.min(4_096);
    }

    let ctx = match thermal {
        MobileThermalLevel::Nominal | MobileThermalLevel::Fair => base_ctx,
        MobileThermalLevel::Serious | MobileThermalLevel::Critical => (base_ctx / 2).max(2_048),
    };

    let kv = if available_ram_mb <= 16_384
        || matches!(
            thermal,
            MobileThermalLevel::Serious | MobileThermalLevel::Critical
        ) {
        KvPrecision::RotatedQ4_0
    } else {
        let headroom_mb = available_ram_mb.saturating_sub(spec_weight_mb);
        if available_ram_mb >= 24_576 && headroom_mb >= 8_192 {
            KvPrecision::F16
        } else if headroom_mb >= 2_048 {
            KvPrecision::Q8_0
        } else {
            KvPrecision::RotatedQ4_0
        }
    };

    (ctx, kv)
}

/// Synthesize deterministic pure-Rust [`ComputeBackendReport`] entries for an
/// explicitly simulated [`HardwareProfile`] (`hw.simulated == true`), tagged
/// honestly with `[SIMULATED]` (`AGENTS.md` Rule 3).
pub fn synthetic_compute_backends_for_profile(hw: &HardwareProfile) -> Vec<ComputeBackendReport> {
    let preferred = hw.preferred_backend();
    let primary_gpu = hw.primary_gpu();
    let metal_avail = preferred == AcceleratorBackend::AppleMetal;
    let cuda_avail = preferred == AcceleratorBackend::NvidiaCuda;
    let amd_avail = preferred == AcceleratorBackend::AmdRocmHip;
    let gpu_mem_bytes = hw
        .effective_accelerator_memory_mb()
        .saturating_mul(1024 * 1024);

    let simd_width = match hw.cpu_isa {
        CpuIsa::X86Avx512Vnni => 16,
        CpuIsa::X86Avx2Fma => 8,
        CpuIsa::Arm64Neon
        | CpuIsa::Arm64NeonDotProd
        | CpuIsa::Arm64NeonI8mm
        | CpuIsa::Arm64Sme2 => 4,
        CpuIsa::Scalar => 1,
    };

    vec![
        ComputeBackendReport {
            kind: ComputeBackendKind::AppleMetal,
            available: metal_avail,
            device_name: if metal_avail {
                primary_gpu
                    .map(|g| g.name.clone())
                    .unwrap_or_else(|| "Apple Silicon Metal".to_string())
            } else {
                "unavailable".to_string()
            },
            compiler_pipeline: "runtime-msl-jit".to_string(),
            unified_memory: metal_avail,
            memory_bytes: if metal_avail { gpu_mem_bytes } else { 0 },
            simd_width: if metal_avail { 32 } else { 0 },
            detail: if metal_avail {
                "[SIMULATED] Apple Metal pure-Rust UMA backend".to_string()
            } else {
                "[SIMULATED] Apple Metal unavailable on simulated host".to_string()
            },
        },
        ComputeBackendReport {
            kind: ComputeBackendKind::NvidiaCuda,
            available: cuda_avail,
            device_name: if cuda_avail {
                primary_gpu
                    .map(|g| g.name.clone())
                    .unwrap_or_else(|| "NVIDIA CUDA GPU".to_string())
            } else {
                "unavailable".to_string()
            },
            compiler_pipeline: "ptx-7.8-emitter+nvrtc".to_string(),
            unified_memory: false,
            memory_bytes: if cuda_avail { gpu_mem_bytes } else { 0 },
            simd_width: 32,
            detail: if cuda_avail {
                "[SIMULATED] NVIDIA CUDA pure-Rust driver backend".to_string()
            } else {
                "[SIMULATED] NVIDIA CUDA unavailable on simulated host".to_string()
            },
        },
        ComputeBackendReport {
            kind: ComputeBackendKind::AmdMlirHip,
            available: amd_avail,
            device_name: if amd_avail {
                primary_gpu
                    .map(|g| g.name.clone())
                    .unwrap_or_else(|| "AMD ROCm GPU".to_string())
            } else {
                "unavailable".to_string()
            },
            compiler_pipeline: "mlir-amdgcn+hiprtc".to_string(),
            unified_memory: amd_avail && primary_gpu.is_some_and(|g| g.unified_memory),
            memory_bytes: if amd_avail { gpu_mem_bytes } else { 0 },
            simd_width: 32,
            detail: if amd_avail {
                "[SIMULATED] AMD MLIR/HIP pure-Rust backend".to_string()
            } else {
                "[SIMULATED] AMD ROCm/HIP unavailable on simulated host".to_string()
            },
        },
        ComputeBackendReport {
            kind: ComputeBackendKind::CpuSimd,
            available: true,
            device_name: hw.cpu_brand.clone(),
            compiler_pipeline: hw.cpu_isa.label().to_string(),
            unified_memory: true,
            memory_bytes: if hw.ram_available_measured {
                hw.ram_available_mb.saturating_mul(1024 * 1024)
            } else {
                0
            },
            simd_width,
            detail: format!(
                "[SIMULATED] CPU SIMD ({}, {} cores)",
                hw.cpu_isa.label(),
                hw.cpu_cores
            ),
        },
    ]
}

/// Complete PC capability auto-discovery report combining measured host hardware,
/// available pure-Rust compute backends, recommended KV-cache precision, and the
/// exact verified local cohort recipe card (`AGENTS.md` Rules 3–4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PcCapabilityReport {
    pub hardware: HardwareProfile,
    pub compute_backends: Vec<ComputeBackendReport>,
    pub selected_compute_backend: ComputeBackendKind,
    pub recommended_kv_precision: KvPrecision,
    pub recommended_model_id: String,
    pub recommended_card_name: String,
    pub rationale: String,
}

impl PcCapabilityReport {
    /// Assemble a [`PcCapabilityReport`] deterministically from an explicit
    /// [`HardwareProfile`] and probed [`ComputeBackendReport`] slice.
    pub fn from_hardware_and_backends(
        hardware: HardwareProfile,
        compute_backends: Vec<ComputeBackendReport>,
    ) -> Self {
        let selected_compute_backend =
            select_best_backend(ComputeDevicePreference::Auto, &compute_backends)
                .unwrap_or(ComputeBackendKind::CpuSimd);
        let recommended_model_id = hardware.recommended_cohort_model_id().to_string();
        let ctx = resolve_boot_model_context(Some(&recommended_model_id), None);
        let recommended_kv_precision =
            recommend_pc_kv_precision(&hardware, &recommended_model_id, ctx);
        let recommended_card_name =
            recommended_card_name_for_model_id(&recommended_model_id).to_string();
        let rationale = hardware.recommendation_rationale();

        Self {
            hardware,
            compute_backends,
            selected_compute_backend,
            recommended_kv_precision,
            recommended_model_id,
            recommended_card_name,
            rationale,
        }
    }

    /// Build a [`PcCapabilityReport`] from an explicit [`HardwareProfile`], using
    /// deterministic simulated compute backends when `hardware.simulated` is true
    /// and live pure-Rust backend probing otherwise.
    pub fn from_hardware_profile(hardware: HardwareProfile) -> Self {
        let compute_backends = if hardware.simulated {
            synthetic_compute_backends_for_profile(&hardware)
        } else {
            probe_all_compute_backends()
        };
        Self::from_hardware_and_backends(hardware, compute_backends)
    }

    /// Concise single-line summary of measured PC capabilities and recommendation.
    pub fn summary_line(&self) -> String {
        format!(
            "{} | pure-Rust compute: {} | KV: {} | card: {} ({})",
            self.hardware.summary_line(),
            self.selected_compute_backend.as_str(),
            self.recommended_kv_precision.as_str(),
            self.recommended_card_name,
            self.recommended_model_id,
        )
    }
}

/// Auto-discover host PC hardware, pure-Rust compute backends, recommended KV
/// cache precision, and verified local cohort recipe card.
pub fn probe_pc_capabilities() -> PcCapabilityReport {
    let hardware = probe_hardware();
    PcCapabilityReport::from_hardware_profile(hardware)
}

/// Classify a GPU marketing name into a [`GpuVendor`].
pub fn classify_gpu_vendor(name: &str) -> GpuVendor {
    let lower = name.to_ascii_lowercase();
    if lower.contains("nvidia")
        || lower.contains("geforce")
        || lower.contains("rtx")
        || lower.contains("tesla")
        || lower.contains("quadro")
        || lower.contains("hopper")
        || lower.contains("blackwell")
    {
        GpuVendor::Nvidia
    } else if lower.contains("amd")
        || lower.contains("radeon")
        || lower.contains("instinct")
        || lower.contains("strix")
        || lower.contains("gfx")
    {
        GpuVendor::Amd
    } else if lower.contains("apple") {
        GpuVendor::Apple
    } else if lower.contains("intel") || lower.contains("arc") {
        GpuVendor::Intel
    } else {
        GpuVendor::Other
    }
}

/// Decode NVML's integer `nvmlCudaDriverVersion_v2` encoding (`12040` -> `(12, 4)`,
/// `11080` -> `(11, 8)`, `13050` -> `(13, 5)`). Returns `None` for non-positive values.
pub fn decode_nvml_cuda_driver_version(raw: i32) -> Option<(u32, u32)> {
    (raw > 0).then_some(((raw / 1000) as u32, ((raw % 1000) / 10) as u32))
}

fn init_nvml_with_fallbacks() -> Option<nvml_wrapper::Nvml> {
    if let Ok(nvml) = nvml_wrapper::Nvml::init() {
        return Some(nvml);
    }
    if cfg!(target_os = "linux") {
        for p in [
            "/usr/lib/wsl/lib/libnvidia-ml.so.1",
            "/run/opengl-driver/lib/libnvidia-ml.so.1",
        ] {
            if let Ok(nvml) = nvml_wrapper::Nvml::builder()
                .lib_path(std::ffi::OsStr::new(p))
                .init()
            {
                return Some(nvml);
            }
        }
    }
    None
}

fn probe_nvidia_nvml(gpus: &mut Vec<GpuDevice>, cuda_driver_version: &mut Option<(u32, u32)>) {
    // Honor `CUDA_VISIBLE_DEVICES` (`""` / `"-1"` / `"none"` -> 0 visible CUDA GPUs;
    // comma-separated indices `"1,0"` or `"GPU-..."` UUID prefixes filter & order).
    let visible_env = std::env::var("CUDA_VISIBLE_DEVICES").ok();
    if let Some(ref raw) = visible_env {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed == "-1"
            || trimmed.eq_ignore_ascii_case("none")
            || trimmed.eq_ignore_ascii_case("void")
        {
            return;
        }
    }

    let nvidia_before = gpus
        .iter()
        .filter(|g| g.vendor == GpuVendor::Nvidia)
        .count();
    if let Some(nvml) = init_nvml_with_fallbacks() {
        if let Some(ver) = nvml
            .sys_cuda_driver_version()
            .ok()
            .and_then(decode_nvml_cuda_driver_version)
        {
            *cuda_driver_version = Some(ver);
        }
        if let Ok(count) = nvml.device_count() {
            let mut discovered: Vec<(u32, Option<String>, GpuDevice)> = Vec::new();
            for idx in 0..count {
                let Ok(dev) = nvml.device_by_index(idx) else {
                    continue;
                };
                let uuid = dev.uuid().ok();
                let name = dev.name().unwrap_or_else(|_| format!("NVIDIA GPU #{idx}"));
                let (vram_total_mb, vram_free_mb, vram_free_measured) = match dev.memory_info() {
                    Ok(m) => (m.total / (1024 * 1024), m.free / (1024 * 1024), true),
                    Err(_) => (0, 0, false),
                };
                let arch_tag = dev
                    .cuda_compute_capability()
                    .ok()
                    .map(|cc| format!("sm_{}{}", cc.major, cc.minor));
                discovered.push((
                    idx,
                    uuid,
                    GpuDevice {
                        vendor: GpuVendor::Nvidia,
                        name,
                        vram_total_mb,
                        vram_free_mb,
                        vram_free_measured,
                        unified_memory: false,
                        arch_tag,
                    },
                ));
            }
            if let Some(ref raw) = visible_env {
                for tok in raw.split(',').map(str::trim).filter(|t| !t.is_empty()) {
                    if let Ok(want_idx) = tok.parse::<u32>() {
                        if let Some((_, _, dev)) =
                            discovered.iter().find(|(i, _, _)| *i == want_idx)
                        {
                            gpus.push(dev.clone());
                        }
                    } else if let Some((_, _, dev)) = discovered.iter().find(|(_, u, _)| {
                        u.as_deref().is_some_and(|uuid| {
                            uuid.starts_with(tok) || uuid.eq_ignore_ascii_case(tok)
                        })
                    }) {
                        gpus.push(dev.clone());
                    } else {
                        // Unrecognized token (e.g. MIG slice): stop enumerating per CUDA runtime semantics.
                        break;
                    }
                }
            } else {
                gpus.extend(discovered.into_iter().map(|(_, _, d)| d));
            }
        }
    }

    let nvidia_after = gpus
        .iter()
        .filter(|g| g.vendor == GpuVendor::Nvidia)
        .count();
    if nvidia_after == nvidia_before && visible_env.is_none() {
        if let super::gpu_cuda::CudaProbeStatus::Available(devs) =
            super::gpu_cuda::CudaComputeBackend::probe()
        {
            for d in devs {
                let arch_tag = Some(d.sm_arch());
                let free_mb = d.usable_vram_bytes() / (1024 * 1024);
                gpus.push(GpuDevice {
                    vendor: GpuVendor::Nvidia,
                    name: d.name,
                    vram_total_mb: d.total_mem_bytes / (1024 * 1024),
                    vram_free_mb: free_mb,
                    vram_free_measured: d.free_mem_measured,
                    unified_memory: false,
                    arch_tag,
                });
            }
        }
    }
}

/// Inspect Linux ROCm KFD sysfs topology (`/sys/class/kfd/kfd/topology/nodes`)
/// without spawning external binaries.
fn probe_amd_kfd(gpus: &mut Vec<GpuDevice>) {
    #[cfg(target_os = "linux")]
    {
        let nodes_dir = Path::new("/sys/class/kfd/kfd/topology/nodes");
        let Ok(entries) = std::fs::read_dir(nodes_dir) else {
            return;
        };
        for entry in entries.flatten() {
            let props_path = entry.path().join("properties");
            let Ok(props) = std::fs::read_to_string(&props_path) else {
                continue;
            };
            if let Some(dev) = parse_amd_kfd_node(&props, &entry.path()) {
                gpus.push(dev);
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = gpus;
    }
}

/// Parse a Linux KFD `properties` file (plus `mem_banks/*/properties` and
/// optional DRM `mem_info_vram_used`) into a [`GpuDevice`]. Exposed `pub` for
/// deterministic cross-platform tests.
pub fn parse_amd_kfd_node(props: &str, node_dir: &Path) -> Option<GpuDevice> {
    let mut gfx_target: Option<u64> = None;
    let mut simd_count: u64 = 0;
    let mut drm_render_minor: Option<u64> = None;
    let mut marketing_name: Option<String> = None;

    for line in props.lines() {
        let mut parts = line.split_whitespace();
        let Some(key) = parts.next() else { continue };
        let Some(val) = parts.next() else { continue };
        match key {
            "gfx_target_version" => gfx_target = val.parse::<u64>().ok(),
            "simd_count" => simd_count = val.parse::<u64>().unwrap_or(0),
            "drm_render_minor" => drm_render_minor = val.parse::<u64>().ok().filter(|&m| m > 0),
            _ => {}
        }
    }
    if simd_count == 0 {
        return None;
    }
    let arch_tag = gfx_target.filter(|&v| v > 0).map(|v| {
        let major = v / 10000;
        let minor = (v / 100) % 100;
        let stepping = v % 100;
        format!("gfx{major}{minor}{stepping:x}")
    });

    if let Ok(name_raw) = std::fs::read_to_string(node_dir.join("name")) {
        let trimmed = name_raw.trim();
        if !trimmed.is_empty() {
            marketing_name = Some(trimmed.to_string());
        }
    }

    let mut vram_bytes = 0u64;
    if let Ok(banks) = std::fs::read_dir(node_dir.join("mem_banks")) {
        for bank in banks.flatten() {
            if let Ok(bprops) = std::fs::read_to_string(bank.path().join("properties")) {
                let mut is_local = false;
                let mut size = 0u64;
                for line in bprops.lines() {
                    let mut parts = line.split_whitespace();
                    let Some(k) = parts.next() else { continue };
                    let Some(v) = parts.next() else { continue };
                    if k == "heap_type" && (v == "1" || v == "2") {
                        is_local = true;
                    } else if k == "size_in_bytes" {
                        size = v.parse::<u64>().unwrap_or(0);
                    }
                }
                if is_local {
                    vram_bytes = vram_bytes.saturating_add(size);
                }
            }
        }
    }

    let used_bytes = read_amd_vram_used_bytes(node_dir, drm_render_minor, vram_bytes);
    let vram_mb = vram_bytes / (1024 * 1024);
    let (vram_free_mb, vram_free_measured) = match used_bytes {
        Some(used) if vram_bytes > 0 => (vram_bytes.saturating_sub(used) / (1024 * 1024), true),
        _ => (0, false),
    };

    let name = marketing_name
        .or_else(|| arch_tag.as_ref().map(|t| format!("AMD Radeon ({t})")))
        .unwrap_or_else(|| "AMD ROCm GPU".to_string());

    Some(GpuDevice {
        vendor: GpuVendor::Amd,
        name,
        vram_total_mb: vram_mb,
        vram_free_mb,
        vram_free_measured,
        unified_memory: false,
        arch_tag,
    })
}

fn read_u64_file_trimmed(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
}

fn read_amd_vram_used_bytes(
    node_dir: &Path,
    drm_render_minor: Option<u64>,
    vram_total_bytes: u64,
) -> Option<u64> {
    // 1. Direct `mem_info_vram_used` inside `node_dir` (hermetic unit-test fixture path).
    if let Some(used) = read_u64_file_trimmed(&node_dir.join("mem_info_vram_used")) {
        return Some(used);
    }
    // 2. Match via KFD `drm_render_minor` -> `/sys/class/drm/renderD<minor>/device/mem_info_vram_used`.
    if let Some(minor) = drm_render_minor {
        let render_used = Path::new("/sys/class/drm")
            .join(format!("renderD{minor}"))
            .join("device")
            .join("mem_info_vram_used");
        if let Some(used) = read_u64_file_trimmed(&render_used) {
            return Some(used);
        }
    }
    // 3. Fallback scan of `/sys/class/drm/card*/device` matching `mem_info_vram_total`.
    if vram_total_bytes > 0 {
        if let Ok(entries) = std::fs::read_dir("/sys/class/drm") {
            for entry in entries.flatten() {
                let fname = entry.file_name();
                let fname = fname.to_string_lossy();
                if !fname.starts_with("card") || fname.contains('-') {
                    continue;
                }
                let dev_dir = entry.path().join("device");
                if read_u64_file_trimmed(&dev_dir.join("mem_info_vram_total"))
                    == Some(vram_total_bytes)
                {
                    if let Some(used) = read_u64_file_trimmed(&dev_dir.join("mem_info_vram_used")) {
                        return Some(used);
                    }
                }
            }
        }
    }
    None
}

/// Pure-sysfs Linux `/sys/class/drm/card*/device` fallback when NVML and KFD
/// found no GPUs (e.g. AMD Vulkan systems without `/dev/kfd` or Intel Arc).
fn probe_linux_drm_sysfs_fallback(gpus: &mut Vec<GpuDevice>) {
    #[cfg(target_os = "linux")]
    {
        if !gpus.is_empty() {
            return;
        }
        let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
            return;
        };
        for entry in entries.flatten() {
            let fname = entry.file_name();
            let fname = fname.to_string_lossy();
            if !fname.starts_with("card") || fname.contains('-') {
                continue;
            }
            let dev_dir = entry.path().join("device");
            let Some(total_bytes) = read_u64_file_trimmed(&dev_dir.join("mem_info_vram_total"))
            else {
                continue;
            };
            if total_bytes == 0 {
                continue;
            }
            let vendor_hex = std::fs::read_to_string(dev_dir.join("vendor"))
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase();
            let vendor = match vendor_hex.as_str() {
                "0x1002" => GpuVendor::Amd,
                "0x8086" => GpuVendor::Intel,
                "0x10de" => GpuVendor::Nvidia,
                _ => GpuVendor::Other,
            };
            let used_bytes = read_u64_file_trimmed(&dev_dir.join("mem_info_vram_used"));
            let vram_total_mb = total_bytes / (1024 * 1024);
            let (vram_free_mb, vram_free_measured) = match used_bytes {
                Some(used) => (total_bytes.saturating_sub(used) / (1024 * 1024), true),
                None => (0, false),
            };
            let name = std::fs::read_to_string(dev_dir.join("product_name"))
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("{vendor:?} DRM GPU ({fname})"));
            gpus.push(GpuDevice {
                vendor,
                name,
                vram_total_mb,
                vram_free_mb,
                vram_free_measured,
                unified_memory: false,
                arch_tag: None,
            });
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = gpus;
    }
}

/// Parse `Get-CimInstance Win32_VideoController | Select-Object Name,AdapterRAM | ConvertTo-Json`
/// JSON output into [`GpuDevice`] entries.
///
/// Controllers whose `AdapterRAM` is missing, `null`, or `0` (`vram_total_mb == 0`)
/// are retained as unmeasured (`vram_total_mb: 0`, `vram_free_mb: 0`,
/// `vram_free_measured: false`, `unified_memory: false`) so an unmeasured discrete
/// GPU never disappears into an empty list (`AGENTS.md` Rule 3 & Rule 4).
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn parse_windows_video_controllers_json(raw_json: &[u8]) -> Vec<GpuDevice> {
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(raw_json) else {
        return Vec::new();
    };
    let items: Vec<&serde_json::Value> = match &val {
        serde_json::Value::Array(arr) => arr.iter().collect(),
        obj @ serde_json::Value::Object(_) => vec![obj],
        _ => Vec::new(),
    };
    let mut gpus = Vec::new();
    for item in items {
        let Some(name) = item.get("Name").and_then(|v| v.as_str()).map(str::trim) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if name.is_empty()
            || lower.contains("basic render")
            || lower.contains("microsoft remote display")
        {
            continue;
        }
        let vram_bytes = item.get("AdapterRAM").and_then(|v| v.as_u64()).unwrap_or(0);
        let vram_total_mb = vram_bytes / (1024 * 1024);
        gpus.push(GpuDevice {
            vendor: classify_gpu_vendor(name),
            name: name.to_string(),
            vram_total_mb,
            vram_free_mb: 0,
            vram_free_measured: false,
            unified_memory: false,
            arch_tag: None,
        });
    }
    gpus
}

/// Sanitized Windows CIM fallback for AMD/Intel GPUs when NVML found nothing.
/// Uses absolute `%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe`,
/// `sanitized_env()`, and a safe system working directory (`AGENTS.md` Rule 5).
fn probe_windows_cim_fallback(gpus: &mut Vec<GpuDevice>) {
    #[cfg(windows)]
    {
        use std::process::Command;

        use crate::safety::process_env::SanitizedEnvExt;

        if !gpus.is_empty() {
            return;
        }
        let Some(root) = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR"))
        else {
            return;
        };
        let sys_root = Path::new(&root);
        let ps_exe = sys_root
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if !ps_exe.is_file() {
            return;
        }
        let Ok(out) = Command::new(&ps_exe)
            .sanitized_env()
            .current_dir(sys_root)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Get-CimInstance Win32_VideoController | Select-Object Name,AdapterRAM | ConvertTo-Json -Compress",
            ])
            .output()
        else {
            return;
        };
        if !out.status.success() {
            return;
        }
        gpus.extend(parse_windows_video_controllers_json(&out.stdout));
    }
    #[cfg(not(windows))]
    {
        let _ = gpus;
    }
}

fn query_macos_iogpu_wired_limit_mb() -> Option<u64> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        use std::process::Command;

        use crate::safety::process_env::SanitizedEnvExt;

        let sysctl_path = Path::new("/usr/sbin/sysctl");
        if !sysctl_path.is_file() {
            return None;
        }
        let out = Command::new(sysctl_path)
            .sanitized_env()
            .current_dir("/")
            .args(["-n", "iogpu.wired_limit_mb"])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let parsed = String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse::<u64>()
            .ok()?;
        (parsed > 0).then_some(parsed)
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        None
    }
}

fn probe_apple_silicon(
    gpus: &mut Vec<GpuDevice>,
    metal_working_set_mb: &mut Option<u64>,
    cpu_brand: &str,
    ram_total_mb: u64,
    ram_available_mb: u64,
    ram_available_measured: bool,
) {
    if std::env::consts::OS == "macos" && std::env::consts::ARCH == "aarch64" {
        let wired_limit = query_macos_iogpu_wired_limit_mb().map(|m| m.min(ram_total_mb));
        *metal_working_set_mb = wired_limit;
        let working_set = wired_limit.unwrap_or_else(|| ram_total_mb.saturating_mul(3) / 4);
        let free_mb = if ram_available_measured {
            working_set.min(ram_available_mb)
        } else {
            0
        };
        let tag = cpu_brand.to_ascii_lowercase().replace(' ', "-");
        gpus.push(GpuDevice {
            vendor: GpuVendor::Apple,
            name: format!("{cpu_brand} (Apple Metal)"),
            vram_total_mb: ram_total_mb,
            vram_free_mb: free_mb,
            vram_free_measured: ram_available_measured,
            unified_memory: true,
            arch_tag: Some(tag),
        });
    } else if std::env::consts::OS == "ios" && std::env::consts::ARCH == "aarch64" {
        let jetsam_limit = ios_available_memory_mb().map(|m| {
            if ram_total_mb > 0 {
                m.min(ram_total_mb)
            } else {
                m
            }
        });
        *metal_working_set_mb = jetsam_limit;
        let working_set = jetsam_limit.unwrap_or_else(|| ram_total_mb.saturating_mul(3) / 4);
        let free_mb = if ram_available_measured {
            working_set.min(ram_available_mb)
        } else {
            0
        };
        let tag = cpu_brand.to_ascii_lowercase().replace(' ', "-");
        gpus.push(GpuDevice {
            vendor: GpuVendor::Apple,
            name: format!("{cpu_brand} (Apple Metal iOS)"),
            vram_total_mb: ram_total_mb,
            vram_free_mb: free_mb,
            vram_free_measured: ram_available_measured,
            unified_memory: true,
            arch_tag: Some(tag),
        });
    }
}

/// True when `name` is a hardware Vulkan ICD file rather than Mesa's CPU
/// software rasterizer (`lvp_icd*.json` / `llvmpipe` / `lavapipe`).
fn is_hardware_vulkan_icd_filename(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    if lower.contains("lvp_icd") || lower.contains("llvmpipe") || lower.contains("lavapipe") {
        return false;
    }
    lower.ends_with(".json") || lower.ends_with(".dll") || lower.ends_with(".so")
}

/// Pure helper checking whether a directory listing of Vulkan ICD filenames
/// contains at least one non-software hardware ICD.
pub fn has_hardware_vulkan_icd_files(file_names: &[&str]) -> bool {
    file_names
        .iter()
        .any(|name| is_hardware_vulkan_icd_filename(name))
}

fn detect_vulkan_icd() -> bool {
    for var in ["VK_ICD_FILENAMES", "VK_DRIVER_FILES"] {
        if let Some(val) = std::env::var_os(var) {
            let s = val.to_string_lossy();
            let sep = if cfg!(windows) { ';' } else { ':' };
            if s.split(sep).any(|entry| {
                Path::new(entry.trim())
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(is_hardware_vulkan_icd_filename)
            }) {
                return true;
            }
        }
    }

    if cfg!(windows) {
        if let Some(root) = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR")) {
            if Path::new(&root)
                .join("System32")
                .join("vulkan-1.dll")
                .is_file()
            {
                return true;
            }
        }
        if Path::new(r"C:\Windows\System32\vulkan-1.dll").is_file() {
            return true;
        }
    }

    for dir in [
        "/usr/share/vulkan/icd.d",
        "/etc/vulkan/icd.d",
        "/usr/local/share/vulkan/icd.d",
        "/opt/homebrew/share/vulkan/icd.d",
    ] {
        if let Ok(entries) = std::fs::read_dir(dir) {
            let names: Vec<String> = entries
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            if has_hardware_vulkan_icd_files(&refs) {
                return true;
            }
        }
    }
    false
}

/// Pure check for Apple M5 Macs running macOS `26.2..=26.4` where PrismML
/// documents that `GGML_METAL_TENSOR_DISABLE=1` is required.
///
/// Enforces an exact `"apple"` + `"m5"` token boundary (never matching `"m50"`
/// or `"Intel Core m5"`) and checks `major == 26 && (2..=4).contains(&minor)`.
pub fn is_m5_metal_quirk_target(
    os: &str,
    arch: &str,
    cpu_brand: &str,
    macos_product_version: Option<&str>,
) -> bool {
    if os != "macos" || arch != "aarch64" {
        return false;
    }
    let lower = cpu_brand.to_ascii_lowercase();
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let is_apple_m5 = tokens.windows(2).any(|w| w[0] == "apple" && w[1] == "m5");
    if !is_apple_m5 {
        return false;
    }

    let Some(ver) = macos_product_version else {
        return false;
    };
    let mut parts = ver.trim().split('.');
    let Some(major) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return false;
    };
    let Some(minor) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return false;
    };
    major == 26 && (2..=4).contains(&minor)
}

fn read_macos_product_version() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        if let Ok(plist) =
            std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist")
        {
            if let Some(idx) = plist.find("<key>ProductVersion</key>") {
                let after = &plist[idx + "<key>ProductVersion</key>".len()..];
                if let Some(s_start) = after.find("<string>") {
                    let val_part = &after[s_start + "<string>".len()..];
                    if let Some(s_end) = val_part.find("</string>") {
                        let ver = val_part[..s_end].trim();
                        if !ver.is_empty() {
                            return Some(ver.to_string());
                        }
                    }
                }
            }
        }
        use std::process::Command;

        use crate::safety::process_env::SanitizedEnvExt;

        let sw_vers = Path::new("/usr/bin/sw_vers");
        if sw_vers.is_file() {
            if let Ok(out) = Command::new(sw_vers)
                .sanitized_env()
                .current_dir("/")
                .arg("-productVersion")
                .output()
            {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if !s.is_empty() {
                        return Some(s);
                    }
                }
            }
        }
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

fn detect_m5_metal_tensor_quirk(cpu_brand: &str) -> bool {
    let ver = read_macos_product_version();
    is_m5_metal_quirk_target(
        std::env::consts::OS,
        std::env::consts::ARCH,
        cpu_brand,
        ver.as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvml_driver_version_and_heterogeneous_multi_nvidia_helpers() {
        assert_eq!(decode_nvml_cuda_driver_version(0), None);
        assert_eq!(decode_nvml_cuda_driver_version(11080), Some((11, 8)));
        assert_eq!(decode_nvml_cuda_driver_version(12040), Some((12, 4)));
        assert_eq!(decode_nvml_cuda_driver_version(12080), Some((12, 8)));
        assert_eq!(decode_nvml_cuda_driver_version(13050), Some((13, 5)));

        let hw = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"cuda_driver_version":[12,8],"gpus":[{"vendor":"Intel","name":"UHD 770","vram_total_mb":512,"vram_free_mb":480,"vram_free_measured":true,"unified_memory":false},{"vendor":"Nvidia","name":"GTX 1060 6GB","vram_total_mb":6144,"vram_free_mb":5500,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_61"},{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":22000,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_89"}]}"#,
        )
        .expect("parse multi-gpu profile");

        assert_eq!(hw.cuda_driver_version, Some((12, 8)));
        assert_eq!(hw.primary_gpu().map(|g| g.name.as_str()), Some("RTX 4090"));
        let indexed = hw.nvidia_gpus_indexed();
        assert_eq!(indexed.len(), 2);
        assert_eq!(indexed[0].0, 0);
        assert_eq!(indexed[0].1.name, "GTX 1060 6GB");
        assert_eq!(indexed[1].0, 1);
        assert_eq!(indexed[1].1.name, "RTX 4090");

        assert_eq!(hw.best_single_nvidia_gpu_for(7_600), Some(1));
        assert_eq!(hw.best_single_nvidia_gpu_for(24_000), None);
    }

    #[test]
    fn pc_capability_report_maps_simulated_profiles_and_kv_precision_deterministically() {
        // 1. Low-RAM 4 GiB CPU host -> CpuSimd, RotatedQ4_0, local-lfm3-64k
        let low_ram = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Intel i3","cpu_cores":4,"cpu_isa":"X86Avx2Fma","ram_total_mb":4096,"ram_available_mb":2800,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        let low_rep = PcCapabilityReport::from_hardware_profile(low_ram);
        assert_eq!(
            low_rep.selected_compute_backend,
            ComputeBackendKind::CpuSimd
        );
        assert_eq!(low_rep.recommended_kv_precision, KvPrecision::RotatedQ4_0);
        assert_eq!(low_rep.recommended_model_id, "lfm3-1.7b-gsq-1gb");
        assert_eq!(low_rep.recommended_card_name, "local-lfm3-64k");

        // 2. 8 GiB laptop (CPU-only) -> CpuSimd, RotatedQ4_0, local-lfm3-64k
        let laptop_8gb = HardwareProfile::from_json_str(
            r#"{"os":"windows","arch":"x86_64","cpu_brand":"Core Ultra 5","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":8192,"ram_available_mb":6000,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        let laptop_rep = PcCapabilityReport::from_hardware_profile(laptop_8gb);
        assert_eq!(
            laptop_rep.selected_compute_backend,
            ComputeBackendKind::CpuSimd
        );
        assert_eq!(
            laptop_rep.recommended_kv_precision,
            KvPrecision::RotatedQ4_0
        );
        assert_eq!(laptop_rep.recommended_card_name, "local-lfm3-64k");

        // 3. 16 GiB Apple Silicon Metal -> AppleMetal, RotatedQ4_0, local-inkling-2-mini
        let mac_16gb = HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3","cpu_cores":8,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":16384,"ram_available_mb":14000,"ram_available_measured":true,"metal_working_set_mb":12288,"gpus":[{"vendor":"Apple","name":"Apple M3 (Apple Metal)","vram_total_mb":16384,"vram_free_mb":12288,"vram_free_measured":true,"unified_memory":true,"arch_tag":"apple-m3"}]}"#,
        )
        .unwrap();
        let mac16_rep = PcCapabilityReport::from_hardware_profile(mac_16gb);
        assert_eq!(
            mac16_rep.selected_compute_backend,
            ComputeBackendKind::AppleMetal
        );
        assert_eq!(mac16_rep.recommended_kv_precision, KvPrecision::RotatedQ4_0);
        assert_eq!(mac16_rep.recommended_model_id, INKLING_2_MINI_MODEL_ID);
        assert_eq!(mac16_rep.recommended_card_name, "local-inkling-2-mini");

        // 4. 64 GiB Apple Silicon Metal -> AppleMetal, F16, local-inkling-2-mini
        //    (but RotatedQ4_0 at >= 128k ctx)
        let mac_64gb = HardwareProfile::from_json_str(
            r#"{"os":"macos","arch":"aarch64","cpu_brand":"Apple M3 Max","cpu_cores":14,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":65536,"ram_available_mb":56000,"ram_available_measured":true,"metal_working_set_mb":49152,"gpus":[{"vendor":"Apple","name":"Apple M3 Max (Apple Metal)","vram_total_mb":65536,"vram_free_mb":49152,"vram_free_measured":true,"unified_memory":true,"arch_tag":"apple-m3-max"}]}"#,
        )
        .unwrap();
        assert_eq!(
            recommend_pc_kv_precision(&mac_64gb, "lfm3-1.7b-gsq-1gb", 131_072),
            KvPrecision::RotatedQ4_0
        );
        assert_eq!(
            recommend_pc_kv_precision(&mac_64gb, "lfm3-1.7b-gsq-1gb", 262_144),
            KvPrecision::RotatedQ4_0
        );
        let mac64_rep = PcCapabilityReport::from_hardware_profile(mac_64gb);
        assert_eq!(
            mac64_rep.selected_compute_backend,
            ComputeBackendKind::AppleMetal
        );
        assert_eq!(mac64_rep.recommended_kv_precision, KvPrecision::F16);
        assert_eq!(mac64_rep.recommended_card_name, "local-inkling-2-mini");

        // 5. Discrete 8 GiB NVIDIA GPU -> NvidiaCuda, RotatedQ4_0, local-bonsai-27b
        let gpu_8gb = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Ryzen 5","cpu_cores":6,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":10000,"ram_available_measured":true,"gpus":[{"vendor":"Nvidia","name":"RTX 4060","vram_total_mb":8192,"vram_free_mb":7800,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_89"}]}"#,
        )
        .unwrap();
        let gpu8_rep = PcCapabilityReport::from_hardware_profile(gpu_8gb);
        assert_eq!(
            gpu8_rep.selected_compute_backend,
            ComputeBackendKind::NvidiaCuda
        );
        assert_eq!(gpu8_rep.recommended_kv_precision, KvPrecision::RotatedQ4_0);
        assert_eq!(gpu8_rep.recommended_model_id, BONSAI_27B_MODEL_ID);
        assert_eq!(gpu8_rep.recommended_card_name, "local-bonsai-27b");

        // 6. Discrete 32 GiB NVIDIA GPU -> NvidiaCuda, F16, local-inkling-2-mini
        let gpu_32gb = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":16,"cpu_isa":"X86Avx512Vnni","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"gpus":[{"vendor":"Nvidia","name":"RTX 5090","vram_total_mb":32768,"vram_free_mb":30000,"vram_free_measured":true,"unified_memory":false,"arch_tag":"sm_120"}]}"#,
        )
        .unwrap();
        let gpu32_rep = PcCapabilityReport::from_hardware_profile(gpu_32gb);
        assert_eq!(
            gpu32_rep.selected_compute_backend,
            ComputeBackendKind::NvidiaCuda
        );
        assert_eq!(gpu32_rep.recommended_kv_precision, KvPrecision::F16);
        assert_eq!(gpu32_rep.recommended_card_name, "local-inkling-2-mini");

        // 7. Ample-RAM CPU-only host (EPYC AVX-512F) -> CpuSimd, RotatedQ4_0
        let epyc_cpu = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"AMD EPYC 9454P","cpu_cores":48,"cpu_isa":"X86Avx512Vnni","ram_total_mb":131072,"ram_available_mb":98304,"ram_available_measured":true,"gpus":[]}"#,
        )
        .unwrap();
        let epyc_rep = PcCapabilityReport::from_hardware_profile(epyc_cpu);
        assert_eq!(
            epyc_rep.selected_compute_backend,
            ComputeBackendKind::CpuSimd
        );
        assert_eq!(epyc_rep.recommended_kv_precision, KvPrecision::RotatedQ4_0);
        assert_eq!(epyc_rep.recommended_card_name, "local-inkling-2-mini");

        // 8. Mid-tier 20 GiB discrete GPU (16-24 GiB with ample headroom):
        //    Q8_0 at short contexts (< 32k), RotatedQ4_0 at >= 32k contexts.
        let gpu_20gb = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Ryzen 9","cpu_cores":12,"cpu_isa":"X86Avx512Vnni","ram_total_mb":65536,"ram_available_mb":48000,"ram_available_measured":true,"gpus":[{"vendor":"Amd","name":"AMD Radeon RX 7900 XT","vram_total_mb":20480,"vram_free_mb":19456,"vram_free_measured":true,"unified_memory":false,"arch_tag":"gfx1100"}]}"#,
        )
        .unwrap();
        assert_eq!(
            recommend_pc_kv_precision(&gpu_20gb, "boot-assistant", 8_192),
            KvPrecision::Q8_0
        );
        assert_eq!(
            recommend_pc_kv_precision(&gpu_20gb, INKLING_2_MINI_MODEL_ID, 32_768),
            KvPrecision::RotatedQ4_0
        );

        // 9. Serialization round-trip preserves every field identically.
        let json = serde_json::to_string(&gpu32_rep).expect("serialize PcCapabilityReport");
        let parsed: PcCapabilityReport =
            serde_json::from_str(&json).expect("deserialize PcCapabilityReport");
        assert_eq!(parsed, gpu32_rep);
        assert!(parsed.summary_line().contains("nvidia-cuda"));
        assert!(parsed.summary_line().contains("local-inkling-2-mini"));

        // 10. Omitted `ram_available_measured` / `vram_free_measured` in simulated JSON
        //     deserialize as `false` and never claim usable free VRAM or cohort fit.
        let omitted_flags = HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":16,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":48000,"gpus":[{"vendor":"Nvidia","name":"RTX 4090","vram_total_mb":24576,"vram_free_mb":22000,"unified_memory":false,"arch_tag":"sm_89"}]}"#,
        )
        .unwrap();
        assert!(!omitted_flags.ram_available_measured);
        assert!(!omitted_flags.gpus[0].vram_free_measured);
        assert_eq!(omitted_flags.usable_discrete_vram_mb(), 0);
        assert_eq!(omitted_flags.effective_accelerator_memory_mb(), 0);
        assert!(!omitted_flags.can_offload_gpu_memory(3_072));
        assert!(!omitted_flags.can_fit_cohort_model(INKLING_2_MINI_MODEL_ID, 32_768));
    }

    #[test]
    fn ios_metal_backend_selection_and_jetsam_planner_tiers() {
        // 1. iOS arm64 selects AppleMetal both with an Apple GPU descriptor and
        //    with a minimal iOS profile whose GPU list has not yet been populated.
        let iphone_8gb = HardwareProfile::from_json_str(
            r#"{"os":"ios","arch":"aarch64","cpu_brand":"Apple A18 Pro","cpu_cores":6,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":8192,"ram_available_mb":5120,"ram_available_measured":true,"metal_working_set_mb":5120,"gpus":[{"vendor":"Apple","name":"Apple A18 Pro (Apple Metal iOS)","vram_total_mb":8192,"vram_free_mb":5120,"vram_free_measured":true,"unified_memory":true,"arch_tag":"apple-a18-pro"}]}"#,
        )
        .expect("parse simulated iPhone 8GB profile");
        assert_eq!(
            iphone_8gb.preferred_backend(),
            AcceleratorBackend::AppleMetal
        );
        let ios_rep = PcCapabilityReport::from_hardware_profile(iphone_8gb);
        assert_eq!(
            ios_rep.selected_compute_backend,
            ComputeBackendKind::AppleMetal
        );
        assert_eq!(ios_rep.recommended_kv_precision, KvPrecision::RotatedQ4_0);
        assert_eq!(ios_rep.recommended_model_id, "lfm3-1.7b-gsq-1gb");

        let iphone_minimal = HardwareProfile::from_json_str(
            r#"{"os":"ios","arch":"aarch64","cpu_brand":"Apple A16 Bionic","cpu_cores":6,"cpu_isa":"Arm64NeonDotProd","ram_total_mb":6144,"ram_available_mb":3200,"ram_available_measured":true,"gpus":[]}"#,
        )
        .expect("parse minimal iOS profile");
        assert_eq!(
            iphone_minimal.preferred_backend(),
            AcceleratorBackend::AppleMetal
        );

        // macOS-only M5 quirk MUST never fire on iOS.
        assert!(!is_m5_metal_quirk_target(
            "ios",
            "aarch64",
            "Apple M5",
            Some("26.2")
        ));

        // On non-iOS hosts, `ios_available_memory_mb()` honestly returns `None`.
        #[cfg(not(target_os = "ios"))]
        assert_eq!(ios_available_memory_mb(), None);

        // 2. Mobile resource planner across 2 GB Jetsam / 4 GB / 6 GB / 8 GB / 12 GB / 16 GB+
        //    and all 4 MobileThermalLevel states.
        // <= 2_048 MiB Jetsam headroom (e.g. 4 GB iPhone)
        assert_eq!(
            mobile_recommended_context_and_kv(1_800, "boot-assistant", MobileThermalLevel::Nominal),
            (4_096, KvPrecision::RotatedQ4_0)
        );
        assert_eq!(
            mobile_recommended_context_and_kv(2_048, "lfm3-1.7b-gsq-1gb", MobileThermalLevel::Fair),
            (4_096, KvPrecision::RotatedQ4_0)
        );
        assert_eq!(
            mobile_recommended_context_and_kv(
                2_048,
                "lfm3-1.7b-gsq-1gb",
                MobileThermalLevel::Serious
            ),
            (2_048, KvPrecision::RotatedQ4_0)
        );
        assert_eq!(
            mobile_recommended_context_and_kv(
                2_048,
                "lfm3-1.7b-gsq-1gb",
                MobileThermalLevel::Critical
            ),
            (2_048, KvPrecision::RotatedQ4_0)
        );

        // 4 GB available tier (<= 4_096 MiB, e.g. 6 GB iPhone / Android headroom)
        assert_eq!(
            mobile_recommended_context_and_kv(
                4_096,
                "lfm3-1.7b-gsq-1gb",
                MobileThermalLevel::Nominal
            ),
            (8_192, KvPrecision::RotatedQ4_0)
        );
        assert_eq!(
            mobile_recommended_context_and_kv(
                4_096,
                "lfm3-1.7b-gsq-1gb",
                MobileThermalLevel::Serious
            ),
            (4_096, KvPrecision::RotatedQ4_0)
        );
        assert_eq!(
            mobile_recommended_context_and_kv(
                4_096,
                "lfm3-1.7b-gsq-1gb",
                MobileThermalLevel::Critical
            ),
            (4_096, KvPrecision::RotatedQ4_0)
        );

        // 6 GB & 8 GB available tiers (4_097..=8_192 MiB)
        assert_eq!(
            mobile_recommended_context_and_kv(
                6_144,
                "lfm3-1.7b-gsq-1gb",
                MobileThermalLevel::Nominal
            ),
            (16_384, KvPrecision::RotatedQ4_0)
        );
        assert_eq!(
            mobile_recommended_context_and_kv(
                6_144,
                "lfm3-1.7b-gsq-1gb",
                MobileThermalLevel::Serious
            ),
            (8_192, KvPrecision::RotatedQ4_0)
        );
        assert_eq!(
            mobile_recommended_context_and_kv(
                8_192,
                "lfm3-1.7b-gsq-slq",
                MobileThermalLevel::Nominal
            ),
            (16_384, KvPrecision::RotatedQ4_0)
        );
        assert_eq!(
            mobile_recommended_context_and_kv(
                8_192,
                "lfm3-1.7b-gsq-slq",
                MobileThermalLevel::Critical
            ),
            (8_192, KvPrecision::RotatedQ4_0)
        );

        // > 8_192 MiB and <= 16_384 MiB mobile flagship / iPad Pro -> 32k + RotatedQ4_0
        assert_eq!(
            mobile_recommended_context_and_kv(
                12_288,
                "lfm3-1.7b-gsq-1gb",
                MobileThermalLevel::Nominal
            ),
            (32_768, KvPrecision::RotatedQ4_0)
        );
        assert_eq!(
            mobile_recommended_context_and_kv(
                16_384,
                "lfm3-1.7b-gsq-1gb",
                MobileThermalLevel::Fair
            ),
            (32_768, KvPrecision::RotatedQ4_0)
        );
        assert_eq!(
            mobile_recommended_context_and_kv(
                16_384,
                "lfm3-1.7b-gsq-1gb",
                MobileThermalLevel::Serious
            ),
            (16_384, KvPrecision::RotatedQ4_0)
        );

        // Above 16 GiB (e.g. 24 GiB tablet) stays RotatedQ4_0 under thermal throttling,
        // and permits F16/Q8_0 when cool.
        assert_eq!(
            mobile_recommended_context_and_kv(
                24_576,
                "lfm3-1.7b-gsq-1gb",
                MobileThermalLevel::Nominal
            ),
            (32_768, KvPrecision::F16)
        );
        assert_eq!(
            mobile_recommended_context_and_kv(
                24_576,
                "lfm3-1.7b-gsq-1gb",
                MobileThermalLevel::Critical
            ),
            (16_384, KvPrecision::RotatedQ4_0)
        );

        // MobileThermalLevel serde round-trip
        for lvl in [
            MobileThermalLevel::Nominal,
            MobileThermalLevel::Fair,
            MobileThermalLevel::Serious,
            MobileThermalLevel::Critical,
        ] {
            let encoded = serde_json::to_string(&lvl).expect("serialize thermal level");
            let decoded: MobileThermalLevel =
                serde_json::from_str(&encoded).expect("deserialize thermal level");
            assert_eq!(decoded, lvl);
        }
    }
}
