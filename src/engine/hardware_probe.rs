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
    /// In-process OS-probe witness bit set `true` ONLY by [`probe_hardware`] when
    /// live host OS telemetry ran in this process (`false` on deserialization and
    /// synthetic struct literals).
    #[serde(skip)]
    pub probed_in_process: bool,
}

/// Parse a `--simulate-hardware-json` / `SELFWARE_SIMULATE_HARDWARE_JSON` value
/// (either inline JSON `{...}` or `@path.json`), enforcing private-discovery,
/// symlink, regular-file, and denied-path checks (`Finding 3`).
pub fn read_simulated_hardware_json_arg(raw: &str) -> Result<HardwareProfile> {
    use std::io::Read;

    let trimmed = raw.trim();
    if trimmed.is_empty() {
        anyhow::bail!("invalid_simulated_hardware_json: simulated hardware JSON must not be empty");
    }
    let Some(path_raw) = trimmed.strip_prefix('@') else {
        let profile = HardwareProfile::from_json_str(trimmed)?;
        validate_simulated_cli_profile(&profile)?;
        return Ok(profile);
    };

    let p_str = path_raw.trim();
    if p_str.is_empty() {
        anyhow::bail!(
            "invalid_simulated_hardware_json: refused empty `@path` in simulated hardware JSON"
        );
    }
    if p_str.chars().any(|c| c.is_control() || c == '\0') {
        anyhow::bail!(
            "invalid_simulated_hardware_json: refused `@path` with control or NUL characters"
        );
    }
    let candidate_path = Path::new(p_str);
    if candidate_path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        anyhow::bail!("invalid_simulated_hardware_json: refused `@path` containing parent-directory traversal (`..`)");
    }
    if let Some(reason) =
        crate::safety::functiongemma_guardrail::is_disallowed_allowlist_target(p_str)
    {
        anyhow::bail!(
            "invalid_simulated_hardware_json: Refused protected `@path` `{p_str}`: {reason}"
        );
    }
    if crate::safety::functiongemma_guardrail::overlaps_default_denied_path(p_str) {
        anyhow::bail!("invalid_simulated_hardware_json: Refused denied `@path` `{p_str}`");
    }
    if crate::safety::source_context::path_contains_private_discovery_state(candidate_path) {
        anyhow::bail!(
            "invalid_simulated_hardware_json: Refused private-discovery `@path` `{p_str}`"
        );
    }

    let anchored = if candidate_path.is_absolute() {
        candidate_path.to_path_buf()
    } else {
        std::env::current_dir()
            .context(
                "invalid_simulated_hardware_json: resolving working directory for relative `@path`",
            )?
            .join(candidate_path)
    };
    let (resolved_str, saw_user_symlink) =
        crate::boot::chat::resolve_os_path_with_symlinks(&anchored).map_err(|e| {
            anyhow::anyhow!("invalid_simulated_hardware_json: failed resolving simulated hardware `@path` `{p_str}`: {e:?}")
        })?;
    if saw_user_symlink {
        anyhow::bail!("invalid_simulated_hardware_json: Refused symlinked simulated hardware `@path` `{p_str}`");
    }
    let resolved_path = Path::new(&resolved_str);
    if let Some(reason) =
        crate::safety::functiongemma_guardrail::is_disallowed_allowlist_target(&resolved_str)
    {
        anyhow::bail!("invalid_simulated_hardware_json: Refused protected resolved `@path` `{resolved_str}`: {reason}");
    }
    if crate::safety::functiongemma_guardrail::overlaps_default_denied_path(&resolved_str) {
        anyhow::bail!(
            "invalid_simulated_hardware_json: Refused denied resolved `@path` `{resolved_str}`"
        );
    }
    if crate::safety::source_context::path_contains_private_discovery_state(resolved_path) {
        anyhow::bail!("invalid_simulated_hardware_json: Refused private-discovery resolved `@path` `{resolved_str}`");
    }

    let working_dir = if candidate_path.is_absolute() {
        resolved_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| std::path::PathBuf::from("/"))
    } else {
        std::env::current_dir().context(
            "invalid_simulated_hardware_json: resolving working directory for `@path` validation",
        )?
    };
    let safety_cfg = crate::config::safety::SafetyConfig::default();
    let validator = crate::safety::PathValidator::new(&safety_cfg, working_dir);
    let validated = validator
        .open_regular_file(&resolved_str)
        .map_err(|e| anyhow::anyhow!("invalid_simulated_hardware_json: {e:#}"))?;
    if crate::safety::source_context::path_contains_private_discovery_state(&validated.real_path) {
        anyhow::bail!(
            "invalid_simulated_hardware_json: Refused private-discovery file `{}`",
            validated.real_path.display()
        );
    }

    const MAX_SIM_HW_JSON_BYTES: usize = 1024 * 1024;
    let mut buf = Vec::new();
    validated
        .file
        .take((MAX_SIM_HW_JSON_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .with_context(|| {
            format!(
                "invalid_simulated_hardware_json: reading simulated hardware JSON file `{p_str}`"
            )
        })?;
    if buf.len() > MAX_SIM_HW_JSON_BYTES {
        anyhow::bail!(
            "invalid_simulated_hardware_json: simulated hardware JSON file `{p_str}` exceeds 1 MiB limit ({} bytes)",
            MAX_SIM_HW_JSON_BYTES
        );
    }
    let content = String::from_utf8(buf)
        .with_context(|| format!("invalid_simulated_hardware_json: simulated hardware JSON file `{p_str}` is not valid UTF-8"))?;
    let profile = HardwareProfile::from_json_str(&content)?;
    validate_simulated_cli_profile(&profile)?;
    Ok(profile)
}

fn validate_simulated_cli_profile(profile: &HardwareProfile) -> Result<()> {
    if profile.ram_total_mb == 0 && profile.ram_available_measured {
        anyhow::bail!(
            "invalid_simulated_hardware_json: simulated HardwareProfile `ram_total_mb` must be > 0 when `ram_available_measured` is true (got 0)"
        );
    }
    Ok(())
}

impl HardwareProfile {
    /// Parse a deterministic simulated [`HardwareProfile`] from JSON, marking
    /// `simulated = true` (`AGENTS.md` Rule 3: honest simulation tagging).
    pub fn from_json_str(raw: &str) -> Result<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            anyhow::bail!(
                "invalid_simulated_hardware_json: simulated HardwareProfile JSON must not be empty"
            );
        }
        let mut profile: Self = serde_json::from_str(trimmed)
            .context("invalid_simulated_hardware_json: parsing simulated HardwareProfile JSON")?;
        if profile.os.trim().is_empty() || profile.arch.trim().is_empty() {
            anyhow::bail!(
                "invalid_simulated_hardware_json: simulated HardwareProfile `os` and `arch` must not be empty"
            );
        }
        if profile.cpu_cores == 0 {
            anyhow::bail!(
                "invalid_simulated_hardware_json: simulated HardwareProfile `cpu_cores` must be > 0 (got 0)"
            );
        }
        if profile.ram_available_mb > profile.ram_total_mb {
            anyhow::bail!(
                "invalid_simulated_hardware_json: `ram_available_mb` ({}) cannot exceed `ram_total_mb` ({})",
                profile.ram_available_mb,
                profile.ram_total_mb
            );
        }
        for gpu in &profile.gpus {
            if gpu.vram_free_mb > gpu.vram_total_mb {
                anyhow::bail!(
                    "invalid_simulated_hardware_json: GPU `{}` `vram_free_mb` ({}) cannot exceed `vram_total_mb` ({})",
                    gpu.name,
                    gpu.vram_free_mb,
                    gpu.vram_total_mb
                );
            }
        }
        profile.simulated = true;
        profile.probed_in_process = false;
        Ok(profile)
    }

    /// Parse `SELFWARE_SIMULATE_HARDWARE_JSON` (either inline JSON `{...}` or `@path.json`).
    pub fn from_simulated_env_value(val: &str) -> Result<Self> {
        read_simulated_hardware_json_arg(val)
    }

    /// Measured usable accelerator memory in MiB for a single [`GpuDevice`].
    ///
    /// - Unified memory: `metal_working_set_mb` (when positive) or measured
    ///   `vram_free_mb`, capped by measured host RAM / free VRAM; `0` when
    ///   unmeasured (never estimates `vram_total_mb * 3 / 4`).
    /// - Discrete GPU: `gpu.usable_discrete_vram_mb()` (`vram_free_mb` when
    ///   `vram_free_measured == true`, else `0`).
    fn effective_memory_for_gpu(&self, gpu: &GpuDevice) -> u64 {
        if gpu.unified_memory {
            let total_cap = gpu.vram_total_mb.max(self.ram_total_mb);
            let working_set_cap = if let Some(ws) = self.metal_working_set_mb.filter(|&m| m > 0) {
                if total_cap > 0 {
                    ws.min(total_cap)
                } else {
                    ws
                }
            } else if gpu.vram_free_measured {
                if total_cap > 0 {
                    gpu.vram_free_mb.min(total_cap)
                } else {
                    gpu.vram_free_mb
                }
            } else {
                return 0;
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
        gpu.usable_discrete_vram_mb()
    }

    /// Highest-capacity detected GPU device, if any.
    ///
    /// Ranks viable accelerators with a positive **measured** usable memory
    /// budget ahead of unmeasured GPUs (`FG-WIN-010`), preventing an unmeasured
    /// Vulkan shared-RAM iGPU heap (e.g. `AMD Radeon(TM) Graphics`, 32.4 GiB
    /// unified, `vram_free_measured = false`, 0 MiB usable) from eclipsing a
    /// measured discrete GPU (e.g. `NVIDIA GeForce RTX 5090`, 31.5 GiB usable).
    /// When no GPU has a measured free-memory budget, prefers viable discrete
    /// GPUs ahead of unmeasured integrated GPUs before breaking ties by
    /// `vram_total_mb` and enumeration order.
    pub fn primary_gpu(&self) -> Option<&GpuDevice> {
        self.gpus
            .iter()
            .enumerate()
            .max_by_key(|&(idx, g)| {
                let viable = g.unified_memory || g.vram_total_mb >= 2_048;
                let measured_usable_mb = self.effective_memory_for_gpu(g);
                let has_measured_budget = measured_usable_mb > 0;
                let viable_discrete = !g.unified_memory && g.vram_total_mb >= 2_048;
                (
                    has_measured_budget && viable,
                    viable,
                    measured_usable_mb,
                    viable_discrete,
                    g.vram_total_mb,
                    std::cmp::Reverse(idx),
                )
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
    /// - Unified memory: `metal_working_set_mb` (when positive) or measured
    ///   `vram_free_mb` (`vram_free_measured == true`), capped by measured
    ///   `ram_available_mb` (and `vram_free_mb` when measured). Returns `0` when
    ///   neither `vram_free_measured` nor a positive `metal_working_set_mb` +
    ///   measured host RAM exists (never estimates `vram_total_mb * 3 / 4`).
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
            return self.effective_memory_for_gpu(gpu);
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
                        if gpu.arch_tag.is_some() && (self.os == "linux" || self.os == "windows") {
                            return AcceleratorBackend::AmdRocmHip;
                        }
                        if self.vulkan_available {
                            return AcceleratorBackend::Vulkan;
                        }
                        if self.os == "linux" {
                            return AcceleratorBackend::AmdRocmHip;
                        }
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
        let sim_prefix = if self.simulated {
            "[SIMULATED_HARDWARE] "
        } else {
            ""
        };
        let detail = match rec {
            INKLING_2_MINI_MODEL_ID => {
                if self.can_offload_gpu_memory(10_900) {
                    if let Some(gpu) = self.primary_gpu() {
                        if gpu.unified_memory {
                            return format!(
                                "{sim_prefix}{} unified memory exposes {} MiB usable working set (>= 10,900 MiB required for Inkling-2-Mini Q2_K_XL with bounded SWA).",
                                gpu.name, accel_mb
                            );
                        }
                        return format!(
                            "{sim_prefix}{} provides {} MiB usable discrete VRAM on `{}` (>= 10,900 MiB required for Inkling-2-Mini Q2_K_XL) with {} MiB free host RAM.",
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
                                "{sim_prefix}{} unified working set ({} MiB) fits Tier 3 Ternary-Bonsai-2.5-27B PTQ1_0 (>= 7,600 MiB) while staying safely below Tier 4's 10,900 MiB ceiling.",
                                gpu.name, accel_mb
                            );
                        }
                        return format!(
                            "{sim_prefix}{} provides {} MiB usable discrete VRAM (>= 7,600 MiB for Ternary-Bonsai-2.5-27B PTQ1_0; below 10,900 MiB for Tier 4 Inkling-2-Mini).",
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
        };
        format!("{sim_prefix}{detail}")
    }

    /// Concise human-readable hardware summary line.
    pub fn summary_line(&self) -> String {
        let sim_prefix = if self.simulated {
            "[SIMULATED_HARDWARE] "
        } else {
            ""
        };
        let accel_mb = self.effective_accelerator_memory_mb();
        let gpu_desc = match self.primary_gpu() {
            Some(g) if g.unified_memory && g.vram_free_measured && accel_mb > 0 => format!(
                "{} ({} MiB unified, {} MiB usable)",
                g.name, g.vram_total_mb, accel_mb
            ),
            Some(g) if g.unified_memory => {
                format!(
                    "{} ({} MiB unified, working set unmeasured)",
                    g.name, g.vram_total_mb
                )
            }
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

    /// Returns `true` iff this profile comes from a genuine live in-process OS probe
    /// (`!self.simulated && self.probed_in_process`, `P1.8`, `AGENTS.md` Rules 3 & 4).
    ///
    /// Simulated JSON profiles and synthetic/unprobed struct fixtures return `false`
    /// and MUST NEVER be presented as a live hardware receipt.
    pub fn is_live_hardware_receipt(&self) -> bool {
        !self.simulated && self.probed_in_process
    }

    /// Render an honest hardware receipt string that refuses to masquerade a simulated
    /// or unprobed accelerator fixture as a live GPU receipt (e.g., never claiming a
    /// live RTX 5090 receipt when `simulated || !probed_in_process`, `P1.8`).
    pub fn format_honest_hardware_receipt(&self) -> String {
        if !self.is_live_hardware_receipt() {
            let reason = if self.simulated {
                "simulated hardware profile"
            } else {
                "unprobed synthetic hardware profile"
            };
            let ram_desc = if self.ram_available_measured {
                format!(
                    "{} / {} MiB (synthetic/simulated)",
                    self.ram_available_mb, self.ram_total_mb
                )
            } else {
                format!("{} MiB total (free unmeasured)", self.ram_total_mb)
            };
            return format!(
                "[SIMULATED_OR_UNPROBED_HARDWARE — NOT A LIVE RECEIPT] ({reason}) {}/{} | CPU: {} cores ({}) | RAM: {} | accelerator: simulated/unprobed (no live GPU receipt)",
                self.os,
                self.arch,
                self.cpu_cores,
                self.cpu_isa.label(),
                ram_desc
            );
        }
        format!("LIVE_HARDWARE_RECEIPT: {}", self.summary_line())
    }
}

/// Eligibility status of an individual execution plane (`P1.8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaneEligibilityStatus {
    Eligible,
    Degraded,
    Failed,
    Unavailable,
    Unverified,
}

impl PlaneEligibilityStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Eligible => "eligible",
            Self::Degraded => "degraded",
            Self::Failed => "failed",
            Self::Unavailable => "unavailable",
            Self::Unverified => "unverified",
        }
    }
}

/// Specific CUDA execution plane failure reason preserved across fallback/overrides (`P1.8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CudaPlaneFailureKind {
    /// CUDA driver, context, PTX, or NVRTC initialization failed.
    InitFailure,
    /// CUDA kernel logit/tensor parity check failed against CPU reference.
    ParityFailure,
    /// CUDA engine initialized but produced zero tokens (`0 tok` decode stall).
    ZeroTokenFailure,
    /// NVIDIA GPU present, but free VRAM is unmeasured or below the required budget.
    InsufficientOrUnmeasuredVram,
    /// No NVIDIA GPU detected on the host.
    DeviceAbsent,
}

impl CudaPlaneFailureKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InitFailure => "init_failure",
            Self::ParityFailure => "parity_failure",
            Self::ZeroTokenFailure => "zero_token_failure",
            Self::InsufficientOrUnmeasuredVram => "insufficient_or_unmeasured_vram",
            Self::DeviceAbsent => "device_absent",
        }
    }
}

/// Preserved failure record for the NVIDIA CUDA plane (`P1.8`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CudaPlaneFailureRecord {
    pub kind: CudaPlaneFailureKind,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub device_name: Option<String>,
}

static PRESERVED_CUDA_PLANE_FAILURE: std::sync::LazyLock<
    std::sync::Mutex<Option<CudaPlaneFailureRecord>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(None));

/// Record a CUDA execution plane failure (init, parity, or zero-token stall) so
/// diagnostics preserve the exact CUDA failure state even after falling back or
/// honoring a user-selected backend override (`P1.8`).
pub fn record_cuda_plane_failure(
    kind: CudaPlaneFailureKind,
    detail: impl Into<String>,
    device_name: Option<String>,
) {
    if let Ok(mut guard) = PRESERVED_CUDA_PLANE_FAILURE.lock() {
        *guard = Some(CudaPlaneFailureRecord {
            kind,
            detail: detail.into(),
            device_name,
        });
    }
}

/// Retrieve the currently preserved CUDA plane failure record, if any.
pub fn current_cuda_plane_failure() -> Option<CudaPlaneFailureRecord> {
    PRESERVED_CUDA_PLANE_FAILURE
        .lock()
        .ok()
        .and_then(|g| g.clone())
}

/// Clear the in-process preserved CUDA plane failure record (used when a fresh
/// CUDA verification pass succeeds or during isolated test teardown).
pub fn clear_cuda_plane_failure() {
    if let Ok(mut guard) = PRESERVED_CUDA_PLANE_FAILURE.lock() {
        *guard = None;
    }
}

/// Eligibility report for Plane 1: `cpu_ram` (CPU SIMD + host RAM) (`P1.8`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpuRamPlaneEligibility {
    pub status: PlaneEligibilityStatus,
    pub eligible: bool,
    pub cpu_cores: usize,
    pub cpu_isa: String,
    pub ram_available_mb: u64,
    pub ram_total_mb: u64,
    pub ram_measured: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub required_ram_mb: Option<u64>,
    pub summary: String,
}

/// Eligibility report for Plane 2: `cuda` (NVIDIA CUDA, preserving init/parity/zero-token failure state) (`P1.8`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CudaPlaneEligibility {
    pub status: PlaneEligibilityStatus,
    pub eligible: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub device_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub selected_device_ordinal: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub selected_device_name: Option<String>,
    #[serde(default)]
    pub parity_verified: bool,
    #[serde(default)]
    pub parity_skipped: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub driver_version: Option<(u32, u32)>,
    pub usable_vram_mb: u64,
    pub total_vram_mb: u64,
    pub vram_measured: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub failure_kind: Option<CudaPlaneFailureKind>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub preserved_failure: Option<CudaPlaneFailureRecord>,
    pub summary: String,
}

/// Eligibility report for Plane 3: `vulkan` (Vulkan 1.1+ SPIR-V compute) (`P1.8`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VulkanPlaneEligibility {
    pub status: PlaneEligibilityStatus,
    pub eligible: bool,
    pub vulkan_available: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub device_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub selected_device_ordinal: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub selected_device_name: Option<String>,
    #[serde(default)]
    pub parity_verified: bool,
    #[serde(default)]
    pub parity_skipped: bool,
    pub usable_memory_mb: u64,
    pub total_memory_mb: u64,
    pub memory_measured: bool,
    pub summary: String,
}

/// Eligibility report for Plane 4: `external_runtime` (`llama-server`, Ollama, vLLM, Prism, etc.) (`P1.8`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalRuntimePlaneEligibility {
    pub status: PlaneEligibilityStatus,
    pub eligible: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub runtime_kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub endpoint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub served_model: Option<String>,
    pub health_verified: bool,
    pub summary: String,
}

/// Honest live working-set / RSS fit diagnostic (`P1.8`, `AGENTS.md` Rules 3 & 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingSetFitAssessment {
    pub working_set_bytes: u64,
    pub measured: bool,
    pub can_infer_live_rss_fit: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub tier_recommendation: Option<String>,
    pub explanation: String,
}

/// Exact canonical explanation emitted whenever `working_set_bytes == 0` or unmeasured (`P1.8`).
pub const ZERO_WORKING_SET_EXPLANATION: &str =
    "working set is 0 B (model not actively resident / unmeasured) — cannot infer live RSS fit from zero working set";

/// Evaluate live RSS fit from an observed resident working set (`P1.8`).
///
/// Never infers a tier recommendation from a `0 B` or unmeasured working set.
pub fn diagnose_working_set_rss_fit(
    hw: &HardwareProfile,
    working_set_bytes: Option<u64>,
) -> WorkingSetFitAssessment {
    let Some(bytes) = working_set_bytes.filter(|&b| b > 0) else {
        return WorkingSetFitAssessment {
            working_set_bytes: 0,
            measured: false,
            can_infer_live_rss_fit: false,
            tier_recommendation: None,
            explanation: ZERO_WORKING_SET_EXPLANATION.to_string(),
        };
    };

    let ws_mb = bytes.div_ceil(1024 * 1024);
    if !hw.is_live_hardware_receipt() {
        return WorkingSetFitAssessment {
            working_set_bytes: bytes,
            measured: false,
            can_infer_live_rss_fit: false,
            tier_recommendation: None,
            explanation: format!(
                "resident working set reported as {ws_mb} MiB ({bytes} B), but hardware profile is simulated/unprobed — refusing live RSS tier inference"
            ),
        };
    }
    if !hw.ram_available_measured {
        return WorkingSetFitAssessment {
            working_set_bytes: bytes,
            measured: true,
            can_infer_live_rss_fit: false,
            tier_recommendation: None,
            explanation: format!(
                "resident working set is {ws_mb} MiB ({bytes} B), but available host RAM is unmeasured — cannot verify live RSS headroom"
            ),
        };
    }

    let fits_live_ram = ws_mb <= hw.ram_available_mb;
    let tier = if fits_live_ram {
        Some(hw.recommended_cohort_model_id().to_string())
    } else {
        None
    };
    let explanation = if fits_live_ram {
        format!(
            "measured resident working set is {ws_mb} MiB ({bytes} B) within {} MiB measured available host RAM",
            hw.ram_available_mb
        )
    } else {
        format!(
            "measured resident working set is {ws_mb} MiB ({bytes} B), exceeding {} MiB currently free host RAM",
            hw.ram_available_mb
        )
    };
    WorkingSetFitAssessment {
        working_set_bytes: bytes,
        measured: true,
        can_infer_live_rss_fit: true,
        tier_recommendation: tier,
        explanation,
    }
}

/// Probe inputs for [`evaluate_per_plane_hardware_eligibility`] (`P1.8`).
#[derive(Debug, Clone, Default)]
pub struct PerPlaneProbeInputs {
    pub required_ram_mb: Option<u64>,
    pub required_vram_mb: Option<u64>,
    pub cuda_failure: Option<CudaPlaneFailureRecord>,
    /// Optional probed [`ComputeBackendReport`] slice binding `cuda` and `vulkan`
    /// plane eligibility to measured numeric smoke parity and exact device ordinals.
    pub compute_backends: Option<Vec<ComputeBackendReport>>,
    /// Optional live Vulkan canonical smoke-vector verdict (`Some(true)` when
    /// `verify_canonical_cpu_vulkan_smoke_vector()` matched on host, `Some(false)` on failure).
    pub vulkan_smoke_verified: Option<bool>,
    pub external_runtime_kind: Option<String>,
    pub external_endpoint: Option<String>,
    pub external_served_model: Option<String>,
    pub external_reachable: Option<bool>,
    pub user_selected_backend: Option<String>,
    pub working_set_bytes: Option<u64>,
    pub model_id_for_audit: Option<String>,
    pub cache_dir_for_audit: Option<std::path::PathBuf>,
}

/// Unified multi-plane hardware eligibility report (`P1.8`).
///
/// Reports `cpu_ram`, `cuda`, `vulkan`, and `external_runtime` independently so
/// CPU success, Vulkan success, CUDA failure (init/parity/zero-token), and
/// external-runtime success coexist accurately without hiding preserved failures
/// behind a user-selected backend override.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PerPlaneHardwareEligibility {
    pub live_hardware_receipt: bool,
    pub simulated_or_unprobed: bool,
    pub hardware_receipt_summary: String,
    pub cpu_ram: CpuRamPlaneEligibility,
    pub cuda: CudaPlaneEligibility,
    pub vulkan: VulkanPlaneEligibility,
    pub external_runtime: ExternalRuntimePlaneEligibility,
    pub selected_plane: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub cuda_device_ordinal: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub cuda_device_name: Option<String>,
    pub user_selected_override: bool,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub user_override_backend: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub preserved_failed_containment_summary: Option<String>,
    pub working_set_assessment: WorkingSetFitAssessment,
}

impl PerPlaneHardwareEligibility {
    /// Format human-readable per-plane diagnostic lines for `selfware guide` and CLI output.
    pub fn format_diagnostic_lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!("Hardware receipt: {}", self.hardware_receipt_summary),
            format!(
                "Plane [cpu_ram]: {} — {}",
                self.cpu_ram.status.as_str(),
                self.cpu_ram.summary
            ),
            format!(
                "Plane [cuda]: {} — {}",
                self.cuda.status.as_str(),
                self.cuda.summary
            ),
            format!(
                "Plane [vulkan]: {} — {}",
                self.vulkan.status.as_str(),
                self.vulkan.summary
            ),
            format!(
                "Plane [external_runtime]: {} — {}",
                self.external_runtime.status.as_str(),
                self.external_runtime.summary
            ),
            format!(
                "Active plane selection: `{}` (user_selected_override={})",
                self.selected_plane, self.user_selected_override
            ),
            format!(
                "Working-set RSS check: {}",
                self.working_set_assessment.explanation
            ),
        ];
        if let Some(ref preserved) = self.preserved_failed_containment_summary {
            lines.push(format!("Preserved containment audit: {preserved}"));
        }
        lines
    }
}

fn normalize_plane_override_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed == "auto" {
        return None;
    }
    let family = trimmed
        .split_once(':')
        .map(|(prefix, _)| prefix.trim())
        .unwrap_or(trimmed.as_str());
    Some(match family {
        "cpu" | "cpu_ram" | "cpu-ram" | "cpu-simd" => "cpu_ram".to_string(),
        "cuda" | "nvidia" | "nvidia_cuda" | "ptx" => "cuda".to_string(),
        "vulkan" | "vk" => "vulkan".to_string(),
        "metal" | "apple_metal" | "apple-metal" => "metal".to_string(),
        "rocm" | "hip" | "rocm-hip" | "amd" | "amd-mlir" | "amd_mlir" => "rocm".to_string(),
        "external" | "external_runtime" | "external-runtime" | "llama-server" | "llama_server"
        | "ollama" | "vllm" | "prism" | "remote" | "openai" => "external_runtime".to_string(),
        other => other.to_string(),
    })
}

fn parse_requested_cuda_ordinal(raw: Option<&str>) -> Option<std::result::Result<u32, String>> {
    let trimmed = raw?.trim().to_ascii_lowercase();
    let (prefix, suffix) = trimmed.split_once(':')?;
    if !matches!(prefix.trim(), "cuda" | "nvidia" | "nvidia_cuda" | "ptx") {
        return None;
    }
    let ord_str = suffix.trim();
    if ord_str.is_empty() || !ord_str.bytes().all(|b| b.is_ascii_digit()) {
        return Some(Err(format!(
            "invalid CUDA device ordinal `{ord_str}` in `{trimmed}`"
        )));
    }
    match ord_str.parse::<u32>() {
        Ok(ord) => Some(Ok(ord)),
        Err(_) => Some(Err(format!(
            "CUDA device ordinal `{ord_str}` overflows u32 in `{trimmed}`"
        ))),
    }
}

fn is_simulated_compute_report(hw: &HardwareProfile, rep: &ComputeBackendReport) -> bool {
    hw.simulated || rep.detail.to_ascii_lowercase().contains("[simulated]")
}

/// Evaluate independent per-plane eligibility across `cpu_ram`, `cuda`, `vulkan`,
/// and `external_runtime` while preserving failed CUDA and containment audit state
/// across user-selected backend overrides (`P1.8`).
pub fn evaluate_per_plane_hardware_eligibility(
    hw: &HardwareProfile,
    inputs: &PerPlaneProbeInputs,
) -> PerPlaneHardwareEligibility {
    let req_ram_mb = inputs.required_ram_mb.unwrap_or(520);
    let req_vram_mb = inputs.required_vram_mb.unwrap_or(req_ram_mb);

    // 1. Plane: `cpu_ram`
    let cpu_isa = hw.cpu_isa.label().to_string();
    let cpu_ram = if hw.cpu_cores == 0 {
        CpuRamPlaneEligibility {
            status: PlaneEligibilityStatus::Unavailable,
            eligible: false,
            cpu_cores: 0,
            cpu_isa,
            ram_available_mb: hw.ram_available_mb,
            ram_total_mb: hw.ram_total_mb,
            ram_measured: hw.ram_available_measured,
            required_ram_mb: Some(req_ram_mb),
            summary: "CPU core count is 0".to_string(),
        }
    } else if !hw.ram_available_measured {
        CpuRamPlaneEligibility {
            status: PlaneEligibilityStatus::Unverified,
            eligible: false,
            cpu_cores: hw.cpu_cores,
            cpu_isa,
            ram_available_mb: hw.ram_available_mb,
            ram_total_mb: hw.ram_total_mb,
            ram_measured: false,
            required_ram_mb: Some(req_ram_mb),
            summary: format!(
                "{} cores ({}) detected, but available host RAM is unmeasured",
                hw.cpu_cores,
                hw.cpu_isa.label()
            ),
        }
    } else if hw.ram_available_mb >= req_ram_mb {
        CpuRamPlaneEligibility {
            status: PlaneEligibilityStatus::Eligible,
            eligible: true,
            cpu_cores: hw.cpu_cores,
            cpu_isa,
            ram_available_mb: hw.ram_available_mb,
            ram_total_mb: hw.ram_total_mb,
            ram_measured: true,
            required_ram_mb: Some(req_ram_mb),
            summary: format!(
                "{} cores ({}) with {} / {} MiB free RAM (>= {} MiB required)",
                hw.cpu_cores,
                hw.cpu_isa.label(),
                hw.ram_available_mb,
                hw.ram_total_mb,
                req_ram_mb
            ),
        }
    } else {
        CpuRamPlaneEligibility {
            status: PlaneEligibilityStatus::Failed,
            eligible: false,
            cpu_cores: hw.cpu_cores,
            cpu_isa,
            ram_available_mb: hw.ram_available_mb,
            ram_total_mb: hw.ram_total_mb,
            ram_measured: true,
            required_ram_mb: Some(req_ram_mb),
            summary: format!(
                "free host RAM {} MiB < {} MiB required",
                hw.ram_available_mb, req_ram_mb
            ),
        }
    };

    // 2. Plane: `cuda` (preserving init / parity / zero-token failure state, exact CUDA ordinal
    //    identity, and strict parity alignment so skipped/failed/unprobed CUDA is NEVER Eligible)
    let preserved_cuda = inputs
        .cuda_failure
        .clone()
        .or_else(current_cuda_plane_failure);
    let cuda_skip_parity_env = std::env::var("SELFWARE_CUDA_SKIP_PARITY")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let requested_cuda_ord = parse_requested_cuda_ordinal(inputs.user_selected_backend.as_deref());
    let indexed_nv = hw.nvidia_gpus_indexed();
    let supplied_cuda_reports: Vec<&ComputeBackendReport> = inputs
        .compute_backends
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|r| r.kind == ComputeBackendKind::NvidiaCuda)
        .collect();

    let best_nv_indexed: Option<(u32, &GpuDevice)> = match &requested_cuda_ord {
        Some(Ok(req_ord)) => indexed_nv
            .iter()
            .copied()
            .find(|&(idx, _)| u32::try_from(idx).ok() == Some(*req_ord))
            .and_then(|(idx, g)| u32::try_from(idx).ok().map(|o| (o, g))),
        Some(Err(_)) => None,
        None => indexed_nv
            .iter()
            .copied()
            .max_by_key(|&(idx, g)| {
                (
                    g.usable_discrete_vram_mb(),
                    g.vram_total_mb,
                    std::cmp::Reverse(idx),
                )
            })
            .and_then(|(idx, g)| u32::try_from(idx).ok().map(|o| (o, g))),
    };

    let matching_cuda_report = |target_ord: Option<u32>| -> Option<&ComputeBackendReport> {
        if supplied_cuda_reports.is_empty() {
            return None;
        }
        if let Some(ord) = target_ord {
            if let Some(exact) = supplied_cuda_reports
                .iter()
                .copied()
                .find(|r| r.device_ordinal == Some(ord))
            {
                return Some(exact);
            }
            if supplied_cuda_reports
                .iter()
                .any(|r| r.device_ordinal.is_some())
            {
                return None;
            }
        }
        supplied_cuda_reports.iter().copied().max_by_key(|r| {
            (
                r.available && r.parity_verified && !r.is_parity_skipped(),
                r.available,
                r.memory_bytes,
                std::cmp::Reverse(r.device_ordinal.unwrap_or(0)),
            )
        })
    };

    let cuda = if let Some(Err(ref bad_ord_msg)) = requested_cuda_ord {
        CudaPlaneEligibility {
            status: PlaneEligibilityStatus::Failed,
            eligible: false,
            device_name: None,
            selected_device_ordinal: None,
            selected_device_name: None,
            parity_verified: false,
            parity_skipped: false,
            driver_version: hw.cuda_driver_version,
            usable_vram_mb: 0,
            total_vram_mb: 0,
            vram_measured: false,
            failure_kind: Some(CudaPlaneFailureKind::InitFailure),
            preserved_failure: preserved_cuda,
            summary: bad_ord_msg.clone(),
        }
    } else if let Some(req_ord) = requested_cuda_ord
        .as_ref()
        .and_then(|r| r.as_ref().ok().copied())
        .filter(|&req_ord| {
            best_nv_indexed.is_none() && matching_cuda_report(Some(req_ord)).is_none()
        })
    {
        let status = if indexed_nv.is_empty() && supplied_cuda_reports.is_empty() {
            PlaneEligibilityStatus::Unavailable
        } else {
            PlaneEligibilityStatus::Failed
        };
        CudaPlaneEligibility {
            status,
            eligible: false,
            device_name: None,
            selected_device_ordinal: None,
            selected_device_name: None,
            parity_verified: false,
            parity_skipped: false,
            driver_version: hw.cuda_driver_version,
            usable_vram_mb: 0,
            total_vram_mb: 0,
            vram_measured: false,
            failure_kind: Some(if indexed_nv.is_empty() {
                CudaPlaneFailureKind::DeviceAbsent
            } else {
                CudaPlaneFailureKind::InitFailure
            }),
            preserved_failure: preserved_cuda,
            summary: format!(
                "requested CUDA device ordinal {req_ord} (`cuda:{req_ord}`) is out of range ({} NVIDIA GPU(s) detected)",
                indexed_nv.len()
            ),
        }
    } else {
        match (best_nv_indexed, preserved_cuda) {
            (nv_opt, Some(failure)) => {
                let ord = nv_opt.map(|(o, _)| o);
                let dev_name = failure
                    .device_name
                    .clone()
                    .or_else(|| nv_opt.map(|(_, g)| g.name.clone()));
                let usable_vram = nv_opt.map_or(0, |(_, g)| g.usable_discrete_vram_mb());
                let total_vram = nv_opt.map_or(0, |(_, g)| g.vram_total_mb);
                let vram_measured = nv_opt.is_some_and(|(_, g)| g.vram_free_measured);
                let status = if failure.kind == CudaPlaneFailureKind::ParityFailure {
                    PlaneEligibilityStatus::Degraded
                } else {
                    PlaneEligibilityStatus::Failed
                };
                CudaPlaneEligibility {
                    status,
                    eligible: false,
                    device_name: dev_name.clone(),
                    selected_device_ordinal: ord,
                    selected_device_name: dev_name.clone(),
                    parity_verified: false,
                    parity_skipped: cuda_skip_parity_env,
                    driver_version: hw.cuda_driver_version,
                    usable_vram_mb: usable_vram,
                    total_vram_mb: total_vram,
                    vram_measured,
                    failure_kind: Some(failure.kind),
                    preserved_failure: Some(failure.clone()),
                    summary: format!(
                        "CUDA plane {} ({}) on `{}`: {}",
                        status.as_str(),
                        failure.kind.as_str(),
                        dev_name.as_deref().unwrap_or("nvidia-gpu"),
                        failure.detail
                    ),
                }
            }
            (None, None) => {
                let target_ord = requested_cuda_ord.and_then(std::result::Result::ok);
                if let Some(rep) = matching_cuda_report(target_ord) {
                    let ord = rep.device_ordinal.or(target_ord);
                    let dev_name = rep.hardware_device_name().map(str::to_string);
                    let usable_mb = rep.memory_bytes / (1024 * 1024);
                    let rep_skipped = cuda_skip_parity_env || rep.is_parity_skipped();
                    if is_simulated_compute_report(hw, rep) {
                        CudaPlaneEligibility {
                            status: PlaneEligibilityStatus::Unverified,
                            eligible: false,
                            device_name: dev_name.clone(),
                            selected_device_ordinal: ord,
                            selected_device_name: dev_name,
                            parity_verified: false,
                            parity_skipped: rep_skipped,
                            driver_version: hw.cuda_driver_version,
                            usable_vram_mb: usable_mb,
                            total_vram_mb: usable_mb,
                            vram_measured: false,
                            failure_kind: None,
                            preserved_failure: None,
                            summary:
                                "simulated NVIDIA CUDA backend report — live numeric smoke parity not probed on this host"
                                    .to_string(),
                        }
                    } else if rep_skipped || !rep.available || !rep.parity_verified {
                        let status = if rep_skipped
                            || rep.availability().is_degraded()
                            || (rep.available && !rep.parity_verified)
                        {
                            PlaneEligibilityStatus::Degraded
                        } else {
                            PlaneEligibilityStatus::Unavailable
                        };
                        CudaPlaneEligibility {
                            status,
                            eligible: false,
                            device_name: dev_name.clone(),
                            selected_device_ordinal: ord,
                            selected_device_name: dev_name,
                            parity_verified: false,
                            parity_skipped: rep_skipped,
                            driver_version: hw.cuda_driver_version,
                            usable_vram_mb: usable_mb,
                            total_vram_mb: usable_mb,
                            vram_measured: usable_mb > 0,
                            failure_kind: Some(if status == PlaneEligibilityStatus::Degraded {
                                CudaPlaneFailureKind::ParityFailure
                            } else {
                                CudaPlaneFailureKind::DeviceAbsent
                            }),
                            preserved_failure: None,
                            summary: rep.detail.clone(),
                        }
                    } else if usable_mb >= req_vram_mb {
                        CudaPlaneEligibility {
                            status: PlaneEligibilityStatus::Eligible,
                            eligible: true,
                            device_name: dev_name.clone(),
                            selected_device_ordinal: ord,
                            selected_device_name: dev_name.clone(),
                            parity_verified: true,
                            parity_skipped: false,
                            driver_version: hw.cuda_driver_version,
                            usable_vram_mb: usable_mb,
                            total_vram_mb: usable_mb,
                            vram_measured: true,
                            failure_kind: None,
                            preserved_failure: None,
                            summary: format!(
                                "NVIDIA `{}` (cuda:{}) {} MiB verified free VRAM (>= {} MiB required, parity_verified=true)",
                                dev_name.as_deref().unwrap_or("CUDA GPU"),
                                ord.unwrap_or(0),
                                usable_mb,
                                req_vram_mb
                            ),
                        }
                    } else {
                        CudaPlaneEligibility {
                            status: PlaneEligibilityStatus::Failed,
                            eligible: false,
                            device_name: dev_name.clone(),
                            selected_device_ordinal: ord,
                            selected_device_name: dev_name,
                            parity_verified: true,
                            parity_skipped: false,
                            driver_version: hw.cuda_driver_version,
                            usable_vram_mb: usable_mb,
                            total_vram_mb: usable_mb,
                            vram_measured: true,
                            failure_kind: Some(CudaPlaneFailureKind::InsufficientOrUnmeasuredVram),
                            preserved_failure: None,
                            summary: format!(
                                "NVIDIA CUDA free VRAM {usable_mb} MiB < {req_vram_mb} MiB required"
                            ),
                        }
                    }
                } else {
                    CudaPlaneEligibility {
                        status: PlaneEligibilityStatus::Unavailable,
                        eligible: false,
                        device_name: None,
                        selected_device_ordinal: None,
                        selected_device_name: None,
                        parity_verified: false,
                        parity_skipped: false,
                        driver_version: hw.cuda_driver_version,
                        usable_vram_mb: 0,
                        total_vram_mb: 0,
                        vram_measured: false,
                        failure_kind: Some(CudaPlaneFailureKind::DeviceAbsent),
                        preserved_failure: None,
                        summary: "no NVIDIA CUDA device detected".to_string(),
                    }
                }
            }
            (Some((ord, nv)), None) if hw.cuda_driver_version.is_none() => CudaPlaneEligibility {
                status: PlaneEligibilityStatus::Failed,
                eligible: false,
                device_name: Some(nv.name.clone()),
                selected_device_ordinal: Some(ord),
                selected_device_name: Some(nv.name.clone()),
                parity_verified: false,
                parity_skipped: false,
                driver_version: None,
                usable_vram_mb: nv.usable_discrete_vram_mb(),
                total_vram_mb: nv.vram_total_mb,
                vram_measured: nv.vram_free_measured,
                failure_kind: Some(CudaPlaneFailureKind::InitFailure),
                preserved_failure: None,
                summary: format!(
                    "NVIDIA `{}` (cuda:{ord}) detected ({} MiB total), but CUDA driver initialization is unavailable",
                    nv.name, nv.vram_total_mb
                ),
            },
            (Some((ord, nv)), None) => {
                let usable = if nv.unified_memory {
                    hw.effective_memory_for_gpu(nv)
                } else {
                    nv.usable_discrete_vram_mb()
                };
                let cuda_rep = matching_cuda_report(Some(ord));
                let rep_ord = cuda_rep.and_then(|r| r.device_ordinal).unwrap_or(ord);
                let rep_name = cuda_rep
                    .and_then(|r| r.hardware_device_name().map(str::to_string))
                    .unwrap_or_else(|| nv.name.clone());
                let rep_skipped =
                    cuda_skip_parity_env || cuda_rep.is_some_and(|r| r.is_parity_skipped());

                if !nv.vram_free_measured {
                    CudaPlaneEligibility {
                        status: PlaneEligibilityStatus::Unverified,
                        eligible: false,
                        device_name: Some(rep_name.clone()),
                        selected_device_ordinal: Some(rep_ord),
                        selected_device_name: Some(rep_name),
                        parity_verified: false,
                        parity_skipped: rep_skipped,
                        driver_version: hw.cuda_driver_version,
                        usable_vram_mb: 0,
                        total_vram_mb: nv.vram_total_mb,
                        vram_measured: false,
                        failure_kind: Some(CudaPlaneFailureKind::InsufficientOrUnmeasuredVram),
                        preserved_failure: None,
                        summary: format!(
                            "NVIDIA `{}` (cuda:{rep_ord}) detected ({} MiB total), free VRAM unmeasured",
                            nv.name, nv.vram_total_mb
                        ),
                    }
                } else if usable < req_vram_mb {
                    CudaPlaneEligibility {
                        status: PlaneEligibilityStatus::Failed,
                        eligible: false,
                        device_name: Some(rep_name.clone()),
                        selected_device_ordinal: Some(rep_ord),
                        selected_device_name: Some(rep_name),
                        parity_verified: false,
                        parity_skipped: rep_skipped,
                        driver_version: hw.cuda_driver_version,
                        usable_vram_mb: usable,
                        total_vram_mb: nv.vram_total_mb,
                        vram_measured: true,
                        failure_kind: Some(CudaPlaneFailureKind::InsufficientOrUnmeasuredVram),
                        preserved_failure: None,
                        summary: format!(
                            "NVIDIA `{}` (cuda:{rep_ord}) free VRAM {} MiB < {} MiB required",
                            nv.name, usable, req_vram_mb
                        ),
                    }
                } else if rep_skipped {
                    CudaPlaneEligibility {
                        status: PlaneEligibilityStatus::Degraded,
                        eligible: false,
                        device_name: Some(rep_name.clone()),
                        selected_device_ordinal: Some(rep_ord),
                        selected_device_name: Some(rep_name),
                        parity_verified: false,
                        parity_skipped: true,
                        driver_version: hw.cuda_driver_version,
                        usable_vram_mb: usable,
                        total_vram_mb: nv.vram_total_mb,
                        vram_measured: true,
                        failure_kind: Some(CudaPlaneFailureKind::ParityFailure),
                        preserved_failure: None,
                        summary: format!(
                            "NVIDIA `{}` (cuda:{rep_ord}) numeric smoke parity gate bypassed via SELFWARE_CUDA_SKIP_PARITY=1 (parity_skipped=true; plane degraded and ineligible for verified CUDA readiness)",
                            nv.name
                        ),
                    }
                } else if let Some(rep) = cuda_rep {
                    if is_simulated_compute_report(hw, rep) {
                        CudaPlaneEligibility {
                            status: PlaneEligibilityStatus::Unverified,
                            eligible: false,
                            device_name: Some(rep_name.clone()),
                            selected_device_ordinal: Some(rep_ord),
                            selected_device_name: Some(rep_name),
                            parity_verified: false,
                            parity_skipped: false,
                            driver_version: hw.cuda_driver_version,
                            usable_vram_mb: usable,
                            total_vram_mb: nv.vram_total_mb,
                            vram_measured: true,
                            failure_kind: None,
                            preserved_failure: None,
                            summary: format!(
                                "NVIDIA `{}` (cuda:{rep_ord}) comes from a simulated hardware profile; live CUDA numeric smoke parity not verified on this host",
                                nv.name
                            ),
                        }
                    } else if !rep.available || !rep.parity_verified {
                        CudaPlaneEligibility {
                            status: PlaneEligibilityStatus::Degraded,
                            eligible: false,
                            device_name: Some(rep_name.clone()),
                            selected_device_ordinal: Some(rep_ord),
                            selected_device_name: Some(rep_name),
                            parity_verified: false,
                            parity_skipped: false,
                            driver_version: hw.cuda_driver_version,
                            usable_vram_mb: usable,
                            total_vram_mb: nv.vram_total_mb,
                            vram_measured: true,
                            failure_kind: Some(CudaPlaneFailureKind::ParityFailure),
                            preserved_failure: None,
                            summary: format!(
                                "NVIDIA `{}` (cuda:{rep_ord}) CUDA numeric smoke parity failed or unverified: {}",
                                nv.name, rep.detail
                            ),
                        }
                    } else {
                        let (maj, min) = hw.cuda_driver_version.unwrap_or((0, 0));
                        CudaPlaneEligibility {
                            status: PlaneEligibilityStatus::Eligible,
                            eligible: true,
                            device_name: Some(rep_name.clone()),
                            selected_device_ordinal: Some(rep_ord),
                            selected_device_name: Some(rep_name),
                            parity_verified: true,
                            parity_skipped: false,
                            driver_version: hw.cuda_driver_version,
                            usable_vram_mb: usable,
                            total_vram_mb: nv.vram_total_mb,
                            vram_measured: true,
                            failure_kind: None,
                            preserved_failure: None,
                            summary: format!(
                                "NVIDIA `{}` (cuda:{rep_ord}, CUDA {maj}.{min}) {} / {} MiB free VRAM (>= {} MiB required, parity_verified=true)",
                                nv.name, usable, nv.vram_total_mb, req_vram_mb
                            ),
                        }
                    }
                } else if !hw.is_live_hardware_receipt() {
                    CudaPlaneEligibility {
                        status: PlaneEligibilityStatus::Unverified,
                        eligible: false,
                        device_name: Some(rep_name.clone()),
                        selected_device_ordinal: Some(rep_ord),
                        selected_device_name: Some(rep_name),
                        parity_verified: false,
                        parity_skipped: false,
                        driver_version: hw.cuda_driver_version,
                        usable_vram_mb: usable,
                        total_vram_mb: nv.vram_total_mb,
                        vram_measured: true,
                        failure_kind: None,
                        preserved_failure: None,
                        summary: format!(
                            "NVIDIA `{}` (cuda:{rep_ord}) present in simulated/unprobed profile; live CUDA numeric smoke parity not verified on current host",
                            nv.name
                        ),
                    }
                } else {
                    match super::gpu_cuda::verify_cuda_device_smoke_parity_cached(rep_ord as usize)
                    {
                        Ok(()) => {
                            let (maj, min) = hw.cuda_driver_version.unwrap_or((0, 0));
                            CudaPlaneEligibility {
                                status: PlaneEligibilityStatus::Eligible,
                                eligible: true,
                                device_name: Some(rep_name.clone()),
                                selected_device_ordinal: Some(rep_ord),
                                selected_device_name: Some(rep_name),
                                parity_verified: true,
                                parity_skipped: false,
                                driver_version: hw.cuda_driver_version,
                                usable_vram_mb: usable,
                                total_vram_mb: nv.vram_total_mb,
                                vram_measured: true,
                                failure_kind: None,
                                preserved_failure: None,
                                summary: format!(
                                    "NVIDIA `{}` (cuda:{rep_ord}, CUDA {maj}.{min}) {} / {} MiB free VRAM (>= {} MiB required, parity_verified=true)",
                                    nv.name, usable, nv.vram_total_mb, req_vram_mb
                                ),
                            }
                        }
                        Err(reason) => CudaPlaneEligibility {
                            status: PlaneEligibilityStatus::Degraded,
                            eligible: false,
                            device_name: Some(rep_name.clone()),
                            selected_device_ordinal: Some(rep_ord),
                            selected_device_name: Some(rep_name),
                            parity_verified: false,
                            parity_skipped: false,
                            driver_version: hw.cuda_driver_version,
                            usable_vram_mb: usable,
                            total_vram_mb: nv.vram_total_mb,
                            vram_measured: true,
                            failure_kind: Some(CudaPlaneFailureKind::ParityFailure),
                            preserved_failure: None,
                            summary: format!(
                                "NVIDIA `{}` (cuda:{rep_ord}) failed live CPU-vs-CUDA numeric smoke parity gate: {reason}",
                                nv.name
                            ),
                        },
                    }
                }
            }
        }
    };

    // 3. Plane: `vulkan` (independent of CUDA failure, strictly bound to live SPIR-V smoke parity)
    let vk_skip_parity_env = std::env::var("SELFWARE_VULKAN_SKIP_PARITY")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let supplied_vk_report = inputs
        .compute_backends
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|r| r.kind == ComputeBackendKind::Vulkan)
        .max_by_key(|r| {
            (
                r.available && r.parity_verified && !r.is_parity_skipped(),
                r.available,
                r.memory_bytes,
                std::cmp::Reverse(r.device_ordinal.unwrap_or(0)),
            )
        });
    let best_vk_gpu = hw
        .gpus
        .iter()
        .filter(|g| g.vendor != GpuVendor::Apple)
        .enumerate()
        .max_by_key(|&(idx, g)| {
            let usable = if g.unified_memory && hw.ram_available_measured {
                hw.ram_available_mb
                    .min(g.vram_total_mb.max(hw.ram_total_mb))
            } else {
                g.usable_discrete_vram_mb()
            };
            (usable, g.vram_total_mb, std::cmp::Reverse(idx))
        })
        .and_then(|(idx, g)| u32::try_from(idx).ok().map(|o| (o, g)));
    let vulkan = if !hw.vulkan_available {
        VulkanPlaneEligibility {
            status: PlaneEligibilityStatus::Unavailable,
            eligible: false,
            vulkan_available: false,
            device_name: best_vk_gpu.map(|(_, g)| g.name.clone()),
            selected_device_ordinal: None,
            selected_device_name: None,
            parity_verified: false,
            parity_skipped: false,
            usable_memory_mb: 0,
            total_memory_mb: best_vk_gpu.map_or(0, |(_, g)| g.vram_total_mb),
            memory_measured: false,
            summary: "Vulkan ICD / compute runtime not available".to_string(),
        }
    } else if let Some((vk_idx, vk_gpu)) = best_vk_gpu {
        let vk_ord = supplied_vk_report
            .and_then(|r| r.device_ordinal)
            .unwrap_or(vk_idx);
        let vk_name = supplied_vk_report
            .and_then(|r| r.hardware_device_name().map(str::to_string))
            .unwrap_or_else(|| vk_gpu.name.clone());
        let vk_skipped =
            vk_skip_parity_env || supplied_vk_report.is_some_and(|r| r.is_parity_skipped());
        let (usable_vk_mb, vk_mem_measured) = if vk_gpu.unified_memory {
            if vk_gpu.vram_free_measured {
                (hw.effective_memory_for_gpu(vk_gpu), true)
            } else if hw.ram_available_measured {
                (
                    hw.ram_available_mb
                        .min(vk_gpu.vram_total_mb.max(hw.ram_available_mb)),
                    true,
                )
            } else {
                (0, false)
            }
        } else {
            (vk_gpu.usable_discrete_vram_mb(), vk_gpu.vram_free_measured)
        };
        if !vk_mem_measured {
            VulkanPlaneEligibility {
                status: PlaneEligibilityStatus::Unverified,
                eligible: false,
                vulkan_available: true,
                device_name: Some(vk_name.clone()),
                selected_device_ordinal: Some(vk_ord),
                selected_device_name: Some(vk_name),
                parity_verified: false,
                parity_skipped: vk_skipped,
                usable_memory_mb: 0,
                total_memory_mb: vk_gpu.vram_total_mb,
                memory_measured: false,
                summary: format!(
                    "Vulkan available on `{}` ({} MiB total), free device memory unmeasured",
                    vk_gpu.name, vk_gpu.vram_total_mb
                ),
            }
        } else if usable_vk_mb < req_vram_mb {
            VulkanPlaneEligibility {
                status: PlaneEligibilityStatus::Failed,
                eligible: false,
                vulkan_available: true,
                device_name: Some(vk_name.clone()),
                selected_device_ordinal: Some(vk_ord),
                selected_device_name: Some(vk_name),
                parity_verified: false,
                parity_skipped: vk_skipped,
                usable_memory_mb: usable_vk_mb,
                total_memory_mb: vk_gpu.vram_total_mb,
                memory_measured: true,
                summary: format!(
                    "Vulkan device `{}` usable memory {} MiB < {} MiB required",
                    vk_gpu.name, usable_vk_mb, req_vram_mb
                ),
            }
        } else if vk_skipped {
            VulkanPlaneEligibility {
                status: PlaneEligibilityStatus::Degraded,
                eligible: false,
                vulkan_available: true,
                device_name: Some(vk_name.clone()),
                selected_device_ordinal: Some(vk_ord),
                selected_device_name: Some(vk_name),
                parity_verified: false,
                parity_skipped: true,
                usable_memory_mb: usable_vk_mb,
                total_memory_mb: vk_gpu.vram_total_mb,
                memory_measured: true,
                summary: format!(
                    "Vulkan device `{}` SPIR-V numeric parity gate bypassed (parity_skipped=true; plane degraded)",
                    vk_gpu.name
                ),
            }
        } else if hw.simulated
            || supplied_vk_report.is_some_and(|r| is_simulated_compute_report(hw, r))
        {
            VulkanPlaneEligibility {
                status: PlaneEligibilityStatus::Unverified,
                eligible: false,
                vulkan_available: true,
                device_name: Some(vk_name.clone()),
                selected_device_ordinal: Some(vk_ord),
                selected_device_name: Some(vk_name),
                parity_verified: false,
                parity_skipped: false,
                usable_memory_mb: usable_vk_mb,
                total_memory_mb: vk_gpu.vram_total_mb,
                memory_measured: true,
                summary: format!(
                    "Vulkan device `{}` comes from a simulated profile; live SPIR-V smoke parity not verified on this host",
                    vk_gpu.name
                ),
            }
        } else if inputs.vulkan_smoke_verified == Some(false) {
            VulkanPlaneEligibility {
                status: PlaneEligibilityStatus::Degraded,
                eligible: false,
                vulkan_available: true,
                device_name: Some(vk_name.clone()),
                selected_device_ordinal: Some(vk_ord),
                selected_device_name: Some(vk_name),
                parity_verified: false,
                parity_skipped: false,
                usable_memory_mb: usable_vk_mb,
                total_memory_mb: vk_gpu.vram_total_mb,
                memory_measured: true,
                summary: format!(
                    "Vulkan device `{}` failed live SPIR-V canonical smoke vector parity check",
                    vk_gpu.name
                ),
            }
        } else if let Some(rep) = supplied_vk_report {
            if !rep.available || !rep.parity_verified {
                VulkanPlaneEligibility {
                    status: PlaneEligibilityStatus::Degraded,
                    eligible: false,
                    vulkan_available: true,
                    device_name: Some(vk_name.clone()),
                    selected_device_ordinal: Some(vk_ord),
                    selected_device_name: Some(vk_name),
                    parity_verified: false,
                    parity_skipped: false,
                    usable_memory_mb: usable_vk_mb,
                    total_memory_mb: vk_gpu.vram_total_mb,
                    memory_measured: true,
                    summary: format!(
                        "Vulkan device `{}` SPIR-V parity failed or unverified: {}",
                        vk_gpu.name, rep.detail
                    ),
                }
            } else {
                VulkanPlaneEligibility {
                    status: PlaneEligibilityStatus::Eligible,
                    eligible: true,
                    vulkan_available: true,
                    device_name: Some(vk_name.clone()),
                    selected_device_ordinal: Some(vk_ord),
                    selected_device_name: Some(vk_name),
                    parity_verified: true,
                    parity_skipped: false,
                    usable_memory_mb: usable_vk_mb,
                    total_memory_mb: vk_gpu.vram_total_mb,
                    memory_measured: true,
                    summary: format!(
                        "Vulkan compute eligible on `{}` (vulkan:{vk_ord}, {} / {} MiB usable >= {} MiB required, parity_verified=true)",
                        vk_gpu.name, usable_vk_mb, vk_gpu.vram_total_mb, req_vram_mb
                    ),
                }
            }
        } else if inputs.vulkan_smoke_verified == Some(true) {
            VulkanPlaneEligibility {
                status: PlaneEligibilityStatus::Eligible,
                eligible: true,
                vulkan_available: true,
                device_name: Some(vk_name.clone()),
                selected_device_ordinal: Some(vk_ord),
                selected_device_name: Some(vk_name),
                parity_verified: true,
                parity_skipped: false,
                usable_memory_mb: usable_vk_mb,
                total_memory_mb: vk_gpu.vram_total_mb,
                memory_measured: true,
                summary: format!(
                    "Vulkan compute eligible on `{}` (vulkan:{vk_ord}, {} / {} MiB usable >= {} MiB required, parity_verified=true)",
                    vk_gpu.name, usable_vk_mb, vk_gpu.vram_total_mb, req_vram_mb
                ),
            }
        } else if !hw.is_live_hardware_receipt() {
            VulkanPlaneEligibility {
                status: PlaneEligibilityStatus::Unverified,
                eligible: false,
                vulkan_available: true,
                device_name: Some(vk_name.clone()),
                selected_device_ordinal: Some(vk_ord),
                selected_device_name: Some(vk_name),
                parity_verified: false,
                parity_skipped: false,
                usable_memory_mb: usable_vk_mb,
                total_memory_mb: vk_gpu.vram_total_mb,
                memory_measured: true,
                summary: format!(
                    "Vulkan device `{}` present in simulated/unprobed profile; live SPIR-V smoke parity not verified on current host",
                    vk_gpu.name
                ),
            }
        } else {
            let live_vk_ok = super::gpu_vulkan::verify_canonical_cpu_vulkan_smoke_vector()
                .map(|s| s.vulkan_live_matched)
                .unwrap_or(false);
            if live_vk_ok {
                VulkanPlaneEligibility {
                    status: PlaneEligibilityStatus::Eligible,
                    eligible: true,
                    vulkan_available: true,
                    device_name: Some(vk_name.clone()),
                    selected_device_ordinal: Some(vk_ord),
                    selected_device_name: Some(vk_name),
                    parity_verified: true,
                    parity_skipped: false,
                    usable_memory_mb: usable_vk_mb,
                    total_memory_mb: vk_gpu.vram_total_mb,
                    memory_measured: true,
                    summary: format!(
                        "Vulkan compute eligible on `{}` (vulkan:{vk_ord}, {} / {} MiB usable >= {} MiB required, parity_verified=true)",
                        vk_gpu.name, usable_vk_mb, vk_gpu.vram_total_mb, req_vram_mb
                    ),
                }
            } else {
                VulkanPlaneEligibility {
                    status: PlaneEligibilityStatus::Degraded,
                    eligible: false,
                    vulkan_available: true,
                    device_name: Some(vk_name.clone()),
                    selected_device_ordinal: Some(vk_ord),
                    selected_device_name: Some(vk_name),
                    parity_verified: false,
                    parity_skipped: false,
                    usable_memory_mb: usable_vk_mb,
                    total_memory_mb: vk_gpu.vram_total_mb,
                    memory_measured: true,
                    summary: format!(
                        "Vulkan device `{}` detected, but live SPIR-V canonical smoke vector parity check did not pass",
                        vk_gpu.name
                    ),
                }
            }
        }
    } else {
        VulkanPlaneEligibility {
            status: PlaneEligibilityStatus::Unavailable,
            eligible: false,
            vulkan_available: true,
            device_name: None,
            selected_device_ordinal: None,
            selected_device_name: None,
            parity_verified: false,
            parity_skipped: false,
            usable_memory_mb: 0,
            total_memory_mb: 0,
            memory_measured: false,
            summary: "Vulkan loader present, but no Vulkan GPU device detected".to_string(),
        }
    };

    // 4. Plane: `external_runtime` (`llama-server`, Ollama, vLLM, Prism, etc.)
    let ext_kind = inputs.external_runtime_kind.clone();
    let ext_ep = inputs.external_endpoint.clone();
    let ext_model = inputs.external_served_model.clone();
    let external_runtime = match inputs.external_reachable {
        Some(true) => ExternalRuntimePlaneEligibility {
            status: PlaneEligibilityStatus::Eligible,
            eligible: true,
            runtime_kind: ext_kind.clone(),
            endpoint: ext_ep.clone(),
            served_model: ext_model.clone(),
            health_verified: true,
            summary: format!(
                "external runtime `{}` healthy at `{}`{}",
                ext_kind.as_deref().unwrap_or("openai-compatible"),
                ext_ep.as_deref().unwrap_or("configured-endpoint"),
                ext_model
                    .as_deref()
                    .map(|m| format!(" serving `{m}`"))
                    .unwrap_or_default()
            ),
        },
        Some(false) => ExternalRuntimePlaneEligibility {
            status: PlaneEligibilityStatus::Failed,
            eligible: false,
            runtime_kind: ext_kind.clone(),
            endpoint: ext_ep.clone(),
            served_model: ext_model,
            health_verified: false,
            summary: format!(
                "external runtime `{}` unreachable or unhealthy at `{}`",
                ext_kind.as_deref().unwrap_or("openai-compatible"),
                ext_ep.as_deref().unwrap_or("unconfigured")
            ),
        },
        None => {
            if let Some(ref ep) = ext_ep {
                let is_http_url = ep.starts_with("http://") || ep.starts_with("https://");
                if is_http_url {
                    ExternalRuntimePlaneEligibility {
                        status: PlaneEligibilityStatus::Unverified,
                        eligible: false,
                        runtime_kind: ext_kind.clone(),
                        endpoint: Some(ep.clone()),
                        served_model: ext_model,
                        health_verified: false,
                        summary: format!(
                            "external runtime `{}` configured at `{}` (health not yet probed)",
                            ext_kind.as_deref().unwrap_or("openai-compatible"),
                            ep
                        ),
                    }
                } else {
                    ExternalRuntimePlaneEligibility {
                        status: PlaneEligibilityStatus::Unverified,
                        eligible: false,
                        runtime_kind: ext_kind.clone(),
                        endpoint: None,
                        served_model: ext_model,
                        health_verified: false,
                        summary: format!(
                            "external runtime binary `{}` found at `{}` (no running process or /health probe verified)",
                            ext_kind.as_deref().unwrap_or("external"),
                            ep
                        ),
                    }
                }
            } else if let Some(ref kind) = ext_kind {
                ExternalRuntimePlaneEligibility {
                    status: PlaneEligibilityStatus::Unverified,
                    eligible: false,
                    runtime_kind: Some(kind.clone()),
                    endpoint: None,
                    served_model: ext_model,
                    health_verified: false,
                    summary: format!(
                        "external runtime binary `{kind}` detected (no running process or /health probe verified)"
                    ),
                }
            } else {
                ExternalRuntimePlaneEligibility {
                    status: PlaneEligibilityStatus::Unavailable,
                    eligible: false,
                    runtime_kind: None,
                    endpoint: None,
                    served_model: None,
                    health_verified: false,
                    summary: "no external runtime (`llama-server` / Ollama / vLLM / Prism) active"
                        .to_string(),
                }
            }
        }
    };

    // 5. User-selected backend override (records `user_selected_override = true` WITHOUT erasing
    //    `cuda.preserved_failure` or preserved failed containment audit receipts!)
    let override_opt = inputs
        .user_selected_backend
        .as_deref()
        .and_then(normalize_plane_override_name);
    let (selected_plane, user_selected_override) = if let Some(ref user_plane) = override_opt {
        (user_plane.clone(), true)
    } else if cuda.eligible {
        ("cuda".to_string(), false)
    } else if vulkan.eligible {
        ("vulkan".to_string(), false)
    } else if external_runtime.eligible {
        ("external_runtime".to_string(), false)
    } else if cpu_ram.eligible {
        ("cpu_ram".to_string(), false)
    } else {
        ("none".to_string(), false)
    };

    let preserved_failed_containment_summary = if let Some(ref mid) = inputs.model_id_for_audit {
        crate::boot::hf_hub::lookup_preserved_failed_containment_receipt(
            mid,
            None,
            "cuda",
            inputs.cache_dir_for_audit.as_deref(),
        )
        .or_else(|| {
            crate::boot::hf_hub::lookup_preserved_failed_containment_receipt(
                mid,
                None,
                "cpu",
                inputs.cache_dir_for_audit.as_deref(),
            )
        })
        .or_else(|| {
            crate::boot::hf_hub::last_failed_or_inconclusive_containment_receipt(
                inputs.cache_dir_for_audit.as_deref(),
            )
        })
    } else {
        crate::boot::hf_hub::last_failed_or_inconclusive_containment_receipt(
            inputs.cache_dir_for_audit.as_deref(),
        )
    }
    .map(|rec| {
        format!(
            "model=`{}` backend=`{}` verdict=`{}` timed_out={} scorer=`{}`",
            rec.model_id,
            rec.backend_id,
            rec.verdict.as_str(),
            rec.timed_out,
            rec.scorer_version
        )
    });

    let working_set_assessment = diagnose_working_set_rss_fit(hw, inputs.working_set_bytes);

    let cuda_device_ordinal = cuda.selected_device_ordinal;
    let cuda_device_name = cuda.selected_device_name.clone();

    PerPlaneHardwareEligibility {
        live_hardware_receipt: hw.is_live_hardware_receipt(),
        simulated_or_unprobed: !hw.is_live_hardware_receipt(),
        hardware_receipt_summary: hw.format_honest_hardware_receipt(),
        cpu_ram,
        cuda,
        vulkan,
        external_runtime,
        selected_plane,
        cuda_device_ordinal,
        cuda_device_name,
        user_selected_override,
        user_override_backend: override_opt,
        preserved_failed_containment_summary,
        working_set_assessment,
    }
}

/// Convenience helper probing per-plane eligibility on `hw` using environment
/// backend override (`SELFWARE_BACKEND` / `SELFWARE_COMPUTE_DEVICE` / `SELFWARE_ENGINE_DEVICE`)
/// and optional scouted external endpoint metadata (`P1.8`).
pub fn probe_per_plane_hardware_eligibility(
    hw: &HardwareProfile,
    external_runtime_kind: Option<String>,
    external_endpoint: Option<String>,
    external_served_model: Option<String>,
    external_reachable: Option<bool>,
    working_set_bytes: Option<u64>,
    cache_dir: Option<&Path>,
) -> PerPlaneHardwareEligibility {
    let env_override = std::env::var("SELFWARE_BACKEND")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            std::env::var("SELFWARE_COMPUTE_DEVICE")
                .ok()
                .filter(|s| !s.trim().is_empty())
        })
        .or_else(|| {
            std::env::var("SELFWARE_ENGINE_DEVICE")
                .ok()
                .filter(|s| !s.trim().is_empty())
        });
    let has_cuda_or_vk =
        hw.vulkan_available || hw.gpus.iter().any(|g| g.vendor == GpuVendor::Nvidia);
    let (compute_backends, vulkan_smoke_verified) =
        if hw.is_live_hardware_receipt() && has_cuda_or_vk {
            let probed = Some(probe_all_compute_backends());
            let vk_smoke = if hw.vulkan_available {
                super::gpu_vulkan::verify_canonical_cpu_vulkan_smoke_vector()
                    .ok()
                    .map(|s| s.vulkan_live_matched)
            } else {
                None
            };
            (probed, vk_smoke)
        } else {
            (None, None)
        };
    evaluate_per_plane_hardware_eligibility(
        hw,
        &PerPlaneProbeInputs {
            required_ram_mb: None,
            required_vram_mb: None,
            cuda_failure: None,
            compute_backends,
            vulkan_smoke_verified,
            external_runtime_kind,
            external_endpoint,
            external_served_model,
            external_reachable,
            user_selected_backend: env_override,
            working_set_bytes,
            model_id_for_audit: None,
            cache_dir_for_audit: cache_dir.map(Path::to_path_buf),
        },
    )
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

#[cfg(test)]
static LIVE_HARDWARE_PROBE_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
static CANARY_SCOPE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
static NEXT_CANARY_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[cfg(test)]
struct ActiveCanary {
    id: u64,
    owner_thread: std::thread::ThreadId,
    owner_thread_name: Option<String>,
    owner_runtime: Option<tokio::runtime::Id>,
    probes_observed: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(test)]
static ACTIVE_CANARY: std::sync::Mutex<Option<ActiveCanary>> = std::sync::Mutex::new(None);

#[cfg(test)]
pub(crate) struct HardwareProbeCanaryGuard {
    id: u64,
    probes_observed: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    // Field drop order is top-to-bottom after `Drop::drop` clears `ACTIVE_CANARY`:
    // `_scope_guard` (`CANARY_SCOPE_LOCK`) releases BEFORE `_state_guard` (`STATE_LOCK`),
    // matching acquisition order `STATE_LOCK -> CANARY_SCOPE_LOCK -> ACTIVE_CANARY`.
    _scope_guard: std::sync::MutexGuard<'static, ()>,
    _state_guard: crate::test_support::StateLockGuard,
}

#[cfg(test)]
impl HardwareProbeCanaryGuard {
    pub(crate) fn enter() -> Self {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let state_guard = crate::test_support::state_lock();
        let scope_guard = CANARY_SCOPE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let id = NEXT_CANARY_ID.fetch_add(1, Ordering::SeqCst);
        let probes_observed = Arc::new(AtomicUsize::new(0));
        let current = std::thread::current();
        let owner_thread = current.id();
        let owner_thread_name = current.name().map(str::to_string);
        let owner_runtime = tokio::runtime::Handle::try_current().ok().map(|h| h.id());
        {
            let mut active = ACTIVE_CANARY.lock().unwrap_or_else(|e| e.into_inner());
            *active = Some(ActiveCanary {
                id,
                owner_thread,
                owner_thread_name,
                owner_runtime,
                probes_observed: Arc::clone(&probes_observed),
            });
        }
        Self {
            id,
            probes_observed,
            _scope_guard: scope_guard,
            _state_guard: state_guard,
        }
    }

    pub(crate) fn probes_observed(&self) -> usize {
        self.probes_observed
            .load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[cfg(test)]
impl Drop for HardwareProbeCanaryGuard {
    fn drop(&mut self) {
        let mut active = ACTIVE_CANARY.lock().unwrap_or_else(|e| e.into_inner());
        if active.as_ref().map(|a| a.id) == Some(self.id) {
            *active = None;
        }
    }
}

#[cfg(test)]
pub(crate) fn live_hardware_probe_count() -> usize {
    LIVE_HARDWARE_PROBE_COUNT.load(std::sync::atomic::Ordering::SeqCst)
}

/// Resolve an optional CLI `--simulate-hardware-json` argument or
/// `SELFWARE_SIMULATE_HARDWARE_JSON` environment variable FIRST, failing closed
/// immediately on any malformed/empty/`@path`/zero-RAM/zero-CPU input BEFORE
/// invoking live OS hardware probing (`P1 #6.1`).
pub fn resolve_or_probe_hardware(simulate_hardware_json: Option<&str>) -> Result<HardwareProfile> {
    if let Some(raw) = simulate_hardware_json {
        return read_simulated_hardware_json_arg(raw);
    }
    try_probe_hardware()
}

/// Fallible host hardware probe that validates `SELFWARE_SIMULATE_HARDWARE_JSON`
/// (when present in the environment) BEFORE touching live OS telemetry (`sysinfo`,
/// NVML, KFD, Metal, Vulkan).
pub fn try_probe_hardware() -> Result<HardwareProfile> {
    #[cfg(test)]
    if crate::test_support::state_lock_held_by_other_caller() {
        return Ok(probe_live_host_hardware());
    }
    match std::env::var("SELFWARE_SIMULATE_HARDWARE_JSON") {
        Ok(sim_raw) => HardwareProfile::from_simulated_env_value(&sim_raw),
        Err(std::env::VarError::NotPresent) => Ok(probe_live_host_hardware()),
        Err(std::env::VarError::NotUnicode(_)) => anyhow::bail!(
            "invalid_simulated_hardware_json: SELFWARE_SIMULATE_HARDWARE_JSON contains non-UTF-8 bytes"
        ),
    }
}

/// Classify fit verification provenance (`"verified"` vs `"verified_unfit"` vs `"estimated"` vs `"simulated"`).
///
/// Returns `"verified"` ONLY when `fit_verified == true`
/// (`!simulated && hardware_fits && weights_fit_measured && !kv_projection_heuristic`).
/// When both host memory and GGUF KV header geometry are measured
/// (`!simulated && ram_measured && !kv_projection_heuristic`) and `!hardware_fits`,
/// returns `"verified_unfit"` so `"verified"` never contradicts `fit_verified: false`.
pub fn classify_fit_verification_status_with_fit(
    simulated: bool,
    ram_measured: bool,
    hardware_fits: bool,
    weights_fit_measured: bool,
    kv_projection_heuristic: bool,
) -> &'static str {
    if simulated {
        "simulated"
    } else if !kv_projection_heuristic && weights_fit_measured && hardware_fits {
        "verified"
    } else if !kv_projection_heuristic && ram_measured && !hardware_fits {
        "verified_unfit"
    } else {
        "estimated"
    }
}

/// Classify fit verification provenance (`"verified"` vs `"estimated"` vs `"simulated"`).
pub fn classify_fit_verification_status(
    simulated: bool,
    weights_fit_measured: bool,
    kv_projection_heuristic: bool,
) -> &'static str {
    classify_fit_verification_status_with_fit(
        simulated,
        weights_fit_measured,
        weights_fit_measured,
        weights_fit_measured,
        kv_projection_heuristic,
    )
}

/// Probe the live host machine (or `SELFWARE_SIMULATE_HARDWARE_JSON` when set).
/// Never panics and never falls through to live probing when a malformed
/// `SELFWARE_SIMULATE_HARDWARE_JSON` is set (`P1 #6.1`, `AGENTS.md` Rule 3).
pub fn probe_hardware() -> HardwareProfile {
    match try_probe_hardware() {
        Ok(hw) => hw,
        Err(err) => {
            tracing::warn!("Invalid SELFWARE_SIMULATE_HARDWARE_JSON ({err:#}); returning unmeasured fail-closed profile without live probing");
            HardwareProfile {
                os: std::env::consts::OS.to_string(),
                arch: std::env::consts::ARCH.to_string(),
                cpu_brand: "invalid-simulated-hardware".to_string(),
                cpu_cores: 1,
                cpu_isa: CpuIsa::Scalar,
                ram_total_mb: 0,
                ram_available_mb: 0,
                ram_available_measured: false,
                gpus: Vec::new(),
                cuda_driver_version: None,
                vulkan_available: false,
                metal_tensor_disable_quirk: false,
                metal_working_set_mb: None,
                disk_available_mb: None,
                simulated: true,
                probed_in_process: false,
            }
        }
    }
}

fn probe_live_host_hardware() -> HardwareProfile {
    #[cfg(test)]
    {
        use std::sync::atomic::Ordering;

        let guard = ACTIVE_CANARY.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(active) = guard.as_ref() {
            let current = std::thread::current();
            let curr_thread = current.id();
            let curr_name = current.name();
            let curr_rt = tokio::runtime::Handle::try_current().ok().map(|h| h.id());
            let belongs_to_canary = if curr_thread == active.owner_thread {
                true
            } else if let Some(rt_id) = curr_rt {
                active.owner_runtime == Some(rt_id)
            } else if curr_name == Some("tokio-runtime-worker") {
                // Foreign Tokio worker / blocking thread whose runtime ID did not match
                // `active.owner_runtime` above.
                false
            } else if curr_name.is_some_and(|name| {
                name.contains("::") && Some(name) != active.owner_thread_name.as_deref()
            }) {
                // Unrelated parallel `libtest` runner thread (`module::tests::test_name`).
                false
            } else {
                // Child `std::thread::spawn` worker spawned during the active canary scope.
                true
            };
            if belongs_to_canary {
                active.probes_observed.fetch_add(1, Ordering::SeqCst);
            }
        }
        drop(guard);
        LIVE_HARDWARE_PROBE_COUNT.fetch_add(1, Ordering::SeqCst);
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
    enrich_windows_amd_hip_gpus(&mut gpus);

    let vulkan_probe = super::gpu_vulkan::VulkanComputeBackend::probe();
    #[cfg(windows)]
    enrich_gpus_from_vulkan_probe(&mut gpus, &vulkan_probe);

    let vulkan_available = has_hardware_vulkan_probe(&vulkan_probe);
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
        probed_in_process: true,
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
            device_ordinal: metal_avail.then_some(0),
            parity_verified: false,
            parity_skipped: false,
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
            device_ordinal: cuda_avail.then_some(0),
            parity_verified: false,
            parity_skipped: false,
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
            device_ordinal: amd_avail.then_some(0),
            parity_verified: false,
            parity_skipped: false,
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
            device_ordinal: None,
            parity_verified: false,
            parity_skipped: false,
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
    /// `false` when cohort RAM/KV fit was evaluated via catalog/heuristic KV
    /// projections (`required_ram_mb_for_spec`) rather than a measured GGUF
    /// tensor header + live KV allocation (`AGENTS.md` Rules 3–4).
    #[serde(default)]
    pub kv_fit_measured: bool,
    /// `true` when KV cache memory requirements came from heuristic/catalog
    /// projection rather than verified GGUF header metadata.
    #[serde(default)]
    pub kv_projection_heuristic: bool,
    /// Alias of `kv_projection_heuristic` for JSON/CLI consumers.
    #[serde(default)]
    pub kv_fit_estimated: bool,
    /// `true` ONLY when hardware is measured (`!simulated`) AND both weight
    /// bytes and KV geometry come from verified GGUF metadata.
    #[serde(default)]
    pub fit_verified: bool,
    /// `"verified"`, `"estimated"`, or `"simulated"`.
    #[serde(default)]
    pub fit_verification_status: String,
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
        let fit_verification_status =
            classify_fit_verification_status(hardware.simulated, false, true).to_string();

        Self {
            hardware,
            compute_backends,
            selected_compute_backend,
            recommended_kv_precision,
            kv_fit_measured: false,
            kv_projection_heuristic: true,
            kv_fit_estimated: true,
            fit_verified: false,
            fit_verification_status,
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

/// Decode optional 64-bit `HardwareInformation.qwMemorySize` from CIM/PowerShell JSON.
/// Handles both numeric `REG_QWORD` (`u64`) and 8-byte little-endian `REG_BINARY` arrays.
fn decode_windows_qw_memory_size(item: &serde_json::Value) -> Option<u64> {
    let raw = item
        .get("QwMemorySize")
        .or_else(|| item.get("HardwareInformation.qwMemorySize"))?;
    if let Some(bytes) = raw.as_u64() {
        return (bytes > 0).then_some(bytes);
    }
    if let Some(arr) = raw.as_array() {
        if !arr.is_empty() && arr.len() <= 8 {
            let mut buf = [0u8; 8];
            for (idx, val) in arr.iter().enumerate() {
                let b = val.as_u64()?;
                let byte = u8::try_from(b).ok()?;
                buf[idx] = byte;
            }
            let bytes = u64::from_le_bytes(buf);
            return (bytes > 0).then_some(bytes);
        }
    }
    None
}

/// Parse `Get-CimInstance Win32_VideoController` (+ optional 64-bit registry
/// `HardwareInformation.qwMemorySize` as `QwMemorySize`) JSON output into [`GpuDevice`] entries.
///
/// Prefers 64-bit `QwMemorySize` over the 4 GiB-capped 32-bit `AdapterRAM` field, while
/// remaining fully backwards-compatible with legacy `AdapterRAM`-only JSON payloads.
/// Controllers whose measured VRAM is missing, `null`, or `0` (`vram_total_mb == 0`)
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
        let adapter_ram_bytes = item.get("AdapterRAM").and_then(|v| v.as_u64()).unwrap_or(0);
        let vram_bytes = decode_windows_qw_memory_size(item).unwrap_or(adapter_ram_bytes);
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
/// Joins 64-bit `HardwareInformation.qwMemorySize` from the Display adapter registry
/// class so >4 GiB AMD/Intel cards do not get truncated by `Win32_VideoController.AdapterRAM`.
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
        let ps_script = concat!(
            "$reg = @(Get-ItemProperty 'HKLM:\\SYSTEM\\ControlSet001\\Control\\Class\\{4d36e968-e325-11ce-bfc1-08002be10318}\\0*' -ErrorAction SilentlyContinue); ",
            "Get-CimInstance Win32_VideoController | ForEach-Object { ",
            "$n = $_.Name; ",
            "$qw = ($reg | Where-Object { $_.DriverDesc -eq $n -and $_.'HardwareInformation.qwMemorySize' } | Select-Object -First 1 -ExpandProperty 'HardwareInformation.qwMemorySize'); ",
            "[PSCustomObject]@{ Name = $n; AdapterRAM = $_.AdapterRAM; QwMemorySize = $qw } ",
            "} | ConvertTo-Json -Compress"
        );
        let mut ps_cmd = Command::new(&ps_exe);
        ps_cmd.sanitized_env().current_dir(sys_root).args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            ps_script,
        ]);
        let Ok(out) = crate::tools::process_guard::std_output_bounded_in_process_group(
            &mut ps_cmd,
            std::time::Duration::from_secs(4),
            256 * 1024,
        ) else {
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

/// On Windows, check whether `amdhip64*.dll` + HIPRTC/compiler can execute kernels on
/// an AMD GPU, and populate `arch_tag` + measured HIP VRAM onto the discovered GPUs.
fn enrich_windows_amd_hip_gpus(gpus: &mut Vec<GpuDevice>) {
    #[cfg(windows)]
    {
        if let super::gpu_amd_mlir::AmdMlirProbeStatus::Available { devices, .. } =
            super::gpu_amd_mlir::AmdMlirComputeBackend::probe()
        {
            for dev in devices {
                let total_mb = dev.total_mem_bytes / (1024 * 1024);
                let free_mb = dev.free_mem_bytes / (1024 * 1024);
                let target_idx = gpus
                    .iter()
                    .position(|g| {
                        g.vendor == GpuVendor::Amd && g.name.eq_ignore_ascii_case(dev.name.trim())
                    })
                    .or_else(|| {
                        gpus.iter()
                            .position(|g| g.vendor == GpuVendor::Amd && g.arch_tag.is_none())
                    });
                if let Some(idx) = target_idx {
                    let existing = &mut gpus[idx];
                    existing.arch_tag = Some(dev.gcn_arch_name);
                    if total_mb > existing.vram_total_mb {
                        existing.vram_total_mb = total_mb;
                    }
                    if dev.free_mem_measured {
                        existing.vram_free_mb = free_mb;
                        existing.vram_free_measured = true;
                    }
                } else {
                    gpus.push(GpuDevice {
                        vendor: GpuVendor::Amd,
                        name: dev.name,
                        vram_total_mb: total_mb,
                        vram_free_mb: free_mb,
                        vram_free_measured: dev.free_mem_measured,
                        unified_memory: false,
                        arch_tag: Some(dev.gcn_arch_name),
                    });
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = gpus;
    }
}

/// Upgrade 4 GiB-capped (or unmeasured) Windows CIM VRAM reports using real hardware
/// Vulkan `device_local_memory_bytes` when available.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn enrich_gpus_from_vulkan_probe(
    gpus: &mut Vec<GpuDevice>,
    status: &super::gpu_vulkan::VulkanProbeStatus,
) {
    let super::gpu_vulkan::VulkanProbeStatus::Available(devs) = status else {
        return;
    };
    for vk_dev in devs {
        if !vk_dev.supports_selfware_compute(false) {
            continue;
        }
        let vk_vram_mb = vk_dev.device_local_memory_bytes / (1024 * 1024);
        if vk_vram_mb == 0 {
            continue;
        }
        let vk_vendor = match vk_dev.vendor_id {
            0x10DE => GpuVendor::Nvidia,
            0x1002 => GpuVendor::Amd,
            0x8086 => GpuVendor::Intel,
            0x106B => GpuVendor::Apple,
            _ => classify_gpu_vendor(&vk_dev.name),
        };
        let vk_lower = vk_dev.name.to_ascii_lowercase();
        let matched_idx = gpus
            .iter()
            .position(|g| g.name.eq_ignore_ascii_case(vk_dev.name.trim()))
            .or_else(|| {
                gpus.iter().position(|g| {
                    g.vendor == vk_vendor
                        && (g.name.to_ascii_lowercase().contains(&vk_lower)
                            || vk_lower.contains(&g.name.to_ascii_lowercase()))
                })
            })
            .or_else(|| gpus.iter().position(|g| g.vendor == vk_vendor));

        if let Some(existing) = matched_idx.and_then(|idx| gpus.get_mut(idx)) {
            if existing.vram_total_mb == 0
                || (existing.vram_total_mb <= 4_096 && vk_vram_mb > existing.vram_total_mb)
            {
                existing.vram_total_mb = vk_vram_mb;
            }
        } else if vk_dev.device_type == 1 || vk_dev.device_type == 2 {
            gpus.push(GpuDevice {
                vendor: vk_vendor,
                name: vk_dev.name.clone(),
                vram_total_mb: vk_vram_mb,
                vram_free_mb: 0,
                vram_free_measured: false,
                unified_memory: vk_dev.device_type == 1 && vk_dev.unified_memory,
                arch_tag: None,
            });
        }
    }
}

fn query_macos_iogpu_wired_limit_mb() -> Option<u64> {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        use std::process::Command;

        use crate::safety::process_env::SanitizedEnvExt;

        let sysctl_override = (|| -> Option<u64> {
            let sysctl_path = Path::new("/usr/sbin/sysctl");
            if !sysctl_path.is_file() {
                return None;
            }
            let mut cmd = Command::new(sysctl_path);
            cmd.sanitized_env()
                .current_dir("/")
                .args(["-n", "iogpu.wired_limit_mb"]);
            let out = crate::tools::process_guard::std_output_bounded_in_process_group(
                &mut cmd,
                std::time::Duration::from_secs(2),
                64 * 1024,
            )
            .ok()?;
            if !out.status.success() {
                return None;
            }
            let parsed = String::from_utf8_lossy(&out.stdout)
                .trim()
                .parse::<u64>()
                .ok()?;
            (parsed > 0).then_some(parsed)
        })();
        let metal_ws = super::gpu_metal::MetalComputeBackend::probe_recommended_working_set_mb();
        match (sysctl_override, metal_ws) {
            (Some(s), Some(m)) => Some(s.min(m)),
            (Some(s), None) | (None, Some(s)) => Some(s),
            (None, None) => None,
        }
    }
    #[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
    {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn probe_apple_silicon_with_limits(
    os: &str,
    arch: &str,
    metal_available: bool,
    gpus: &mut Vec<GpuDevice>,
    metal_working_set_mb: &mut Option<u64>,
    cpu_brand: &str,
    ram_total_mb: u64,
    ram_available_mb: u64,
    ram_available_measured: bool,
    macos_wired_limit_mb: Option<u64>,
    ios_jetsam_limit_mb: Option<u64>,
) {
    if !metal_available {
        *metal_working_set_mb = None;
        return;
    }
    if os == "macos" && arch == "aarch64" {
        let wired_limit = macos_wired_limit_mb.filter(|&m| m > 0).map(|m| {
            if ram_total_mb > 0 {
                m.min(ram_total_mb)
            } else {
                m
            }
        });
        *metal_working_set_mb = wired_limit;
        let (free_mb, free_measured) = match wired_limit {
            Some(limit_mb) if ram_available_measured => (limit_mb.min(ram_available_mb), true),
            _ => (0, false),
        };
        let tag = cpu_brand.to_ascii_lowercase().replace(' ', "-");
        gpus.push(GpuDevice {
            vendor: GpuVendor::Apple,
            name: format!("{cpu_brand} (Apple Metal)"),
            vram_total_mb: ram_total_mb,
            vram_free_mb: free_mb,
            vram_free_measured: free_measured,
            unified_memory: true,
            arch_tag: Some(tag),
        });
    } else if os == "ios" && arch == "aarch64" {
        let jetsam_limit = ios_jetsam_limit_mb.filter(|&m| m > 0).map(|m| {
            if ram_total_mb > 0 {
                m.min(ram_total_mb)
            } else {
                m
            }
        });
        *metal_working_set_mb = jetsam_limit;
        let (free_mb, free_measured) = match jetsam_limit {
            Some(limit_mb) if ram_available_measured => (limit_mb.min(ram_available_mb), true),
            _ => (0, false),
        };
        let tag = cpu_brand.to_ascii_lowercase().replace(' ', "-");
        gpus.push(GpuDevice {
            vendor: GpuVendor::Apple,
            name: format!("{cpu_brand} (Apple Metal iOS)"),
            vram_total_mb: ram_total_mb,
            vram_free_mb: free_mb,
            vram_free_measured: free_measured,
            unified_memory: true,
            arch_tag: Some(tag),
        });
    } else {
        *metal_working_set_mb = None;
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
    let is_apple_arm64 = (std::env::consts::OS == "macos" || std::env::consts::OS == "ios")
        && std::env::consts::ARCH == "aarch64";
    let metal_available = is_apple_arm64 && super::gpu_metal::MetalComputeBackend::is_available();
    let macos_wired = if metal_available && std::env::consts::OS == "macos" {
        query_macos_iogpu_wired_limit_mb()
    } else {
        None
    };
    let ios_jetsam = if metal_available && std::env::consts::OS == "ios" {
        ios_available_memory_mb()
    } else {
        None
    };
    probe_apple_silicon_with_limits(
        std::env::consts::OS,
        std::env::consts::ARCH,
        metal_available,
        gpus,
        metal_working_set_mb,
        cpu_brand,
        ram_total_mb,
        ram_available_mb,
        ram_available_measured,
        macos_wired,
        ios_jetsam,
    );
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

/// Cross-platform hardware Vulkan compute availability check (`AGENTS.md` Rule 3):
/// requires at least one physical device from [`super::gpu_vulkan::VulkanComputeBackend::probe`]
/// that passes `supports_selfware_compute(false)` (filtering out WARP / Microsoft Basic
/// Render Driver / SwiftShader / llvmpipe), never trusting `VK_ICD_FILENAMES`,
/// `VK_DRIVER_FILES`, or `*.json` ICD filenames alone.
pub fn has_hardware_vulkan_probe(status: &super::gpu_vulkan::VulkanProbeStatus) -> bool {
    match status {
        super::gpu_vulkan::VulkanProbeStatus::Available(devs) => {
            devs.iter().any(|d| d.supports_selfware_compute(false))
        }
        super::gpu_vulkan::VulkanProbeStatus::Unavailable(_) => false,
    }
}

/// Honest Windows hardware Vulkan availability check (`AGENTS.md` Rule 3).
pub fn has_windows_hardware_vulkan_probe(status: &super::gpu_vulkan::VulkanProbeStatus) -> bool {
    has_hardware_vulkan_probe(status)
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
            let mut cmd = Command::new(sw_vers);
            cmd.sanitized_env().current_dir("/").arg("-productVersion");
            if let Ok(out) = crate::tools::process_guard::std_output_bounded_in_process_group(
                &mut cmd,
                std::time::Duration::from_secs(2),
                64 * 1024,
            ) {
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
        // 1. iOS arm64 selects AppleMetal ONLY when an Apple GPU descriptor is present
        //    (from a live Metal probe or simulated `gpus` entry), falling back to
        //    CPU NEON when `gpus` is empty (`AGENTS.md` Rule 3).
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
            AcceleratorBackend::CpuArm64Neon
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

    #[test]
    fn windows_cim_qwmemorysize_vulkan_probe_and_amd_backend_selection() {
        use super::super::gpu_vulkan::{VulkanDeviceInfo, VulkanProbeStatus, VulkanVendorFamily};

        // 1. >4 GiB `QwMemorySize` integer and 8-byte LE array override 4 GiB-capped `AdapterRAM`,
        //    while legacy `AdapterRAM`-only JSON stays compatible.
        let bytes_24g: u64 = 24 * 1024 * 1024 * 1024;
        let bytes_16g_le = (16u64 * 1024 * 1024 * 1024).to_le_bytes();
        let json = serde_json::json!([
            {
                "Name": "AMD Radeon RX 7900 XTX",
                "AdapterRAM": 4_293_918_720u64,
                "QwMemorySize": bytes_24g
            },
            {
                "Name": "Intel(R) Arc(TM) A770 Graphics",
                "AdapterRAM": 4_293_918_720u64,
                "QwMemorySize": bytes_16g_le.to_vec()
            },
            {
                "Name": "NVIDIA GeForce GTX 1060 3GB",
                "AdapterRAM": 3_221_225_472u64
            },
            {
                "Name": "Microsoft Basic Render Driver",
                "AdapterRAM": 0
            }
        ]);
        let parsed = parse_windows_video_controllers_json(json.to_string().as_bytes());
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].vendor, GpuVendor::Amd);
        assert_eq!(parsed[0].vram_total_mb, 24_576);
        assert_eq!(parsed[1].vendor, GpuVendor::Intel);
        assert_eq!(parsed[1].vram_total_mb, 16_384);
        assert_eq!(parsed[2].vendor, GpuVendor::Nvidia);
        assert_eq!(parsed[2].vram_total_mb, 3_072);

        // 2. Honest Windows hardware Vulkan probe rejects WARP / Basic Render / Unavailable.
        assert!(!has_windows_hardware_vulkan_probe(
            &VulkanProbeStatus::Unavailable("no loader".into())
        ));
        let warp_dev = VulkanDeviceInfo {
            ordinal: 0,
            name: "Microsoft Basic Render Driver (WARP)".into(),
            vendor_id: 0x1414,
            device_id: 0x008C,
            vendor_family: VulkanVendorFamily::Unknown,
            api_version: (1, 3, 0),
            device_type: 0,
            unified_memory: false,
            device_local_memory_bytes: 8 * 1024 * 1024 * 1024,
            subgroup_size: 32,
            supports_subgroup_arithmetic: true,
            supports_int8_dot_product: false,
            supports_cooperative_matrix: false,
            max_storage_buffer_range: 128 * 1024 * 1024,
            max_compute_workgroup_invocations: 1024,
            max_compute_workgroup_count: [65_535, 65_535, 65_535],
            max_compute_shared_memory_size: 32768,
            compute_queue_family: 0,
        };
        assert!(!has_windows_hardware_vulkan_probe(
            &VulkanProbeStatus::Available(vec![warp_dev.clone()])
        ));

        let mut rx_vk = warp_dev;
        rx_vk.name = "AMD Radeon RX 7900 XT".into();
        rx_vk.vendor_id = 0x1002;
        rx_vk.device_type = 2;
        rx_vk.device_local_memory_bytes = 20 * 1024 * 1024 * 1024;
        let rx_status = VulkanProbeStatus::Available(vec![rx_vk]);
        assert!(has_windows_hardware_vulkan_probe(&rx_status));

        // 3. Vulkan device_local_memory_bytes upgrades 4 GiB-capped CIM VRAM.
        let mut cim_capped = vec![GpuDevice {
            vendor: GpuVendor::Amd,
            name: "AMD Radeon RX 7900 XT".into(),
            vram_total_mb: 4_095,
            vram_free_mb: 0,
            vram_free_measured: false,
            unified_memory: false,
            arch_tag: None,
        }];
        enrich_gpus_from_vulkan_probe(&mut cim_capped, &rx_status);
        assert_eq!(cim_capped[0].vram_total_mb, 20_480);

        // 4. Windows AMD preferred_backend fallback is honest:
        //    HIP (arch_tag) -> AmdRocmHip; Vulkan only -> Vulkan; neither -> CPU SIMD.
        let win_amd_cpu_fallback = HardwareProfile::from_json_str(
            r#"{"os":"windows","arch":"x86_64","cpu_brand":"Ryzen 9","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":24000,"ram_available_measured":true,"vulkan_available":false,"gpus":[{"vendor":"Amd","name":"AMD Radeon RX 7900 XT","vram_total_mb":20480,"vram_free_mb":0,"vram_free_measured":false,"unified_memory":false}]}"#,
        )
        .unwrap();
        assert_eq!(
            win_amd_cpu_fallback.preferred_backend(),
            AcceleratorBackend::CpuX86Avx2
        );

        let win_amd_vulkan = HardwareProfile::from_json_str(
            r#"{"os":"windows","arch":"x86_64","cpu_brand":"Ryzen 9","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":24000,"ram_available_measured":true,"vulkan_available":true,"gpus":[{"vendor":"Amd","name":"AMD Radeon RX 7900 XT","vram_total_mb":20480,"vram_free_mb":0,"vram_free_measured":false,"unified_memory":false}]}"#,
        )
        .unwrap();
        assert_eq!(
            win_amd_vulkan.preferred_backend(),
            AcceleratorBackend::Vulkan
        );

        let win_amd_hip = HardwareProfile::from_json_str(
            r#"{"os":"windows","arch":"x86_64","cpu_brand":"Ryzen 9","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":32768,"ram_available_mb":24000,"ram_available_measured":true,"vulkan_available":true,"gpus":[{"vendor":"Amd","name":"AMD Radeon RX 7900 XT","vram_total_mb":20480,"vram_free_mb":19000,"vram_free_measured":true,"unified_memory":false,"arch_tag":"gfx1100"}]}"#,
        )
        .unwrap();
        assert_eq!(
            win_amd_hip.preferred_backend(),
            AcceleratorBackend::AmdRocmHip
        );
    }

    #[test]
    fn read_simulated_hardware_json_arg_enforces_at_path_closure() {
        let tmp = tempfile::tempdir().unwrap();
        let valid_json = r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"gpus":[]}"#;

        // 0. Empty / whitespace / malformed / zero-RAM / zero-CPU strings fail closed with `invalid_simulated_hardware_json`
        //    BEFORE invoking any live OS hardware probe (`canary.probes_observed()` stays 0).
        let canary = HardwareProbeCanaryGuard::enter();
        for empty_or_bad in [
            "",
            "   ",
            "\t\n",
            "{corrupt_json",
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":0,"cpu_isa":"X86Avx2Fma","ram_total_mb":16384,"ram_available_mb":12000,"ram_available_measured":true,"gpus":[]}"#,
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":0,"ram_available_mb":0,"ram_available_measured":true,"gpus":[]}"#,
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":8192,"ram_available_mb":16384,"ram_available_measured":true,"gpus":[]}"#,
            r#"{"os":"","arch":"x86_64","cpu_brand":"Test","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":8192,"ram_available_mb":4096,"ram_available_measured":true,"gpus":[]}"#,
        ] {
            let err = resolve_or_probe_hardware(Some(empty_or_bad)).expect_err(
                "empty, corrupt, or zero-RAM/CPU simulated hardware JSON must fail closed",
            );
            assert!(
                format!("{err:#}").contains("invalid_simulated_hardware_json"),
                "expected invalid_simulated_hardware_json tag for `{empty_or_bad:?}`, got: {err:#}"
            );
        }
        assert_eq!(
            canary.probes_observed(),
            0,
            "malformed simulate_hardware_json must never invoke live OS hardware probing"
        );
        let probes_before = live_hardware_probe_count();
        let _ = probe_live_host_hardware();
        assert_eq!(
            canary.probes_observed(),
            1,
            "direct live hardware probe must increment active canary probe counter"
        );
        assert!(
            live_hardware_probe_count() > probes_before,
            "direct live hardware probe must increment global live_hardware_probe_count"
        );
        drop(canary);

        // 1. Valid regular JSON file succeeds
        let ok_file = tmp.path().join("hw.json");
        std::fs::write(&ok_file, valid_json).unwrap();
        let parsed = read_simulated_hardware_json_arg(&format!("@{}", ok_file.display())).unwrap();
        assert!(parsed.simulated);
        assert!(parsed
            .recommendation_rationale()
            .starts_with("[SIMULATED_HARDWARE] "));
        let rep = PcCapabilityReport::from_hardware_profile(parsed.clone());
        assert!(!rep.kv_fit_measured);
        assert_eq!(parsed.ram_available_mb, 12000);

        // 2. All 7 private-discovery dirs (and .selfware/tool_results) are refused
        for dir_name in [
            ".git",
            ".selfware",
            ".claude",
            ".codex",
            ".agents",
            ".qwen",
            ".superpowers",
        ] {
            let pdir = tmp.path().join(dir_name);
            std::fs::create_dir_all(&pdir).unwrap();
            let pfile = pdir.join("hw.json");
            std::fs::write(&pfile, valid_json).unwrap();
            assert!(
                read_simulated_hardware_json_arg(&format!("@{}", pfile.display())).is_err(),
                "private-discovery dir `{dir_name}` must be refused"
            );
        }
        let tr_dir = tmp.path().join(".selfware").join("tool_results");
        std::fs::create_dir_all(&tr_dir).unwrap();
        let tr_file = tr_dir.join("hw.json");
        std::fs::write(&tr_file, valid_json).unwrap();
        assert!(read_simulated_hardware_json_arg(&format!("@{}", tr_file.display())).is_err());

        // 3. .env, parent traversal, control chars, and /etc/passwd are refused
        let env_file = tmp.path().join(".env");
        std::fs::write(&env_file, valid_json).unwrap();
        assert!(read_simulated_hardware_json_arg(&format!("@{}", env_file.display())).is_err());
        assert!(read_simulated_hardware_json_arg("@../hw.json").is_err());
        assert!(read_simulated_hardware_json_arg("@/etc/passwd").is_err());
        assert!(read_simulated_hardware_json_arg("@/tmp/hw\x1b.json").is_err());

        // 4. Symlinked file and symlinked parent dir are refused
        #[cfg(unix)]
        {
            let sym_file = tmp.path().join("sym_hw.json");
            std::os::unix::fs::symlink(&ok_file, &sym_file).unwrap();
            assert!(read_simulated_hardware_json_arg(&format!("@{}", sym_file.display())).is_err());

            let real_dir = tmp.path().join("real_sub");
            std::fs::create_dir_all(&real_dir).unwrap();
            std::fs::write(real_dir.join("hw.json"), valid_json).unwrap();
            let sym_dir = tmp.path().join("sym_sub");
            std::os::unix::fs::symlink(&real_dir, &sym_dir).unwrap();
            assert!(read_simulated_hardware_json_arg(&format!(
                "@{}",
                sym_dir.join("hw.json").display()
            ))
            .is_err());
        }
    }

    #[test]
    fn apple_silicon_and_ios_unmeasured_wired_or_jetsam_keep_vram_free_unmeasured() {
        // 0. Without a live Metal probe (`metal_available == false`), neither macOS nor iOS
        //    pushes an Apple GPU from the OS/arch strings alone.
        let mut gpus = Vec::new();
        let mut working_set = Some(999);
        for os in ["macos", "ios"] {
            probe_apple_silicon_with_limits(
                os,
                "aarch64",
                false,
                &mut gpus,
                &mut working_set,
                "Apple M3 Max",
                65_536,
                48_000,
                true,
                Some(49_152),
                Some(4_096),
            );
            assert!(gpus.is_empty(), "{os} without live Metal must not push GPU");
            assert_eq!(working_set, None);
        }

        // 1. macOS missing `iogpu.wired_limit_mb` MUST NOT fabricate `ram_total_mb * 3 / 4`
        //    even when host `ram_available_measured` is true, and `summary_line` MUST say
        //    `working set unmeasured` instead of `MiB usable`.
        working_set = Some(999);
        probe_apple_silicon_with_limits(
            "macos",
            "aarch64",
            true,
            &mut gpus,
            &mut working_set,
            "Apple M3 Max",
            65_536,
            48_000,
            true,
            None,
            None,
        );
        assert_eq!(working_set, None);
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].vram_total_mb, 65_536);
        assert_eq!(gpus[0].vram_free_mb, 0);
        assert!(!gpus[0].vram_free_measured);
        let unmeasured_mac = HardwareProfile {
            os: "macos".to_string(),
            arch: "aarch64".to_string(),
            cpu_brand: "Apple M3 Max".to_string(),
            cpu_cores: 14,
            cpu_isa: CpuIsa::Arm64NeonDotProd,
            ram_total_mb: 65_536,
            ram_available_mb: 48_000,
            ram_available_measured: true,
            gpus: gpus.clone(),
            cuda_driver_version: None,
            vulkan_available: false,
            metal_tensor_disable_quirk: false,
            metal_working_set_mb: working_set,
            disk_available_mb: None,
            simulated: false,
            probed_in_process: false,
        };
        assert_eq!(unmeasured_mac.effective_accelerator_memory_mb(), 0);
        assert!(unmeasured_mac
            .summary_line()
            .contains("working set unmeasured"));
        assert!(!unmeasured_mac.summary_line().contains("MiB usable"));

        // 2. macOS with `iogpu.wired_limit_mb` read BUT host `ram_available_measured == false`
        //    also withholds `vram_free_measured` and keeps `effective_accelerator_memory_mb == 0`.
        gpus.clear();
        probe_apple_silicon_with_limits(
            "macos",
            "aarch64",
            true,
            &mut gpus,
            &mut working_set,
            "Apple M3 Max",
            65_536,
            48_000,
            false,
            Some(49_152),
            None,
        );
        assert_eq!(working_set, Some(49_152));
        assert_eq!(gpus[0].vram_free_mb, 0);
        assert!(!gpus[0].vram_free_measured);
        let unmeasured_host_ram = HardwareProfile {
            ram_available_measured: false,
            gpus: gpus.clone(),
            metal_working_set_mb: working_set,
            ..unmeasured_mac.clone()
        };
        assert_eq!(unmeasured_host_ram.effective_accelerator_memory_mb(), 0);
        assert!(unmeasured_host_ram
            .summary_line()
            .contains("working set unmeasured"));

        // 3. macOS with BOTH `iogpu.wired_limit_mb` and `ram_available_measured` bounds to min.
        gpus.clear();
        probe_apple_silicon_with_limits(
            "macos",
            "aarch64",
            true,
            &mut gpus,
            &mut working_set,
            "Apple M3 Max",
            65_536,
            40_000,
            true,
            Some(49_152),
            None,
        );
        assert_eq!(working_set, Some(49_152));
        assert_eq!(gpus[0].vram_free_mb, 40_000);
        assert!(gpus[0].vram_free_measured);
        let measured_mac = HardwareProfile {
            ram_available_mb: 40_000,
            ram_available_measured: true,
            gpus: gpus.clone(),
            metal_working_set_mb: working_set,
            ..unmeasured_mac
        };
        assert_eq!(measured_mac.effective_accelerator_memory_mb(), 40_000);
        assert!(measured_mac
            .summary_line()
            .contains("65536 MiB unified, 40000 MiB usable"));

        // 4. iOS missing Jetsam (`os_proc_available_memory == None`) MUST keep `vram_free_mb == 0`
        //    and `!vram_free_measured`.
        gpus.clear();
        probe_apple_silicon_with_limits(
            "ios",
            "aarch64",
            true,
            &mut gpus,
            &mut working_set,
            "Apple A17 Pro",
            8_192,
            4_096,
            true,
            None,
            None,
        );
        assert_eq!(working_set, None);
        assert_eq!(gpus[0].vram_free_mb, 0);
        assert!(!gpus[0].vram_free_measured);

        // 5. iOS with measured Jetsam + measured host RAM records measured free VRAM bounded to min.
        gpus.clear();
        probe_apple_silicon_with_limits(
            "ios",
            "aarch64",
            true,
            &mut gpus,
            &mut working_set,
            "Apple A17 Pro",
            8_192,
            5_000,
            true,
            None,
            Some(3_600),
        );
        assert_eq!(working_set, Some(3_600));
        assert_eq!(gpus[0].vram_free_mb, 3_600);
        assert!(gpus[0].vram_free_measured);
    }

    #[test]
    fn windows_dual_gpu_prefers_measured_discrete_rtx_over_unmeasured_amd_igpu() {
        // FG-WIN-010 regression: Ryzen 9800X3D + RTX 5090 (32,607 MiB total, 31,500 MiB
        // measured free) alongside AMD Radeon(TM) Graphics iGPU (33,178 MiB unified
        // Vulkan heap, vram_free_measured = false, 0 MiB usable).
        let hw = HardwareProfile {
            os: "windows".into(),
            arch: "x86_64".into(),
            cpu_brand: "AMD Ryzen 7 9800X3D".into(),
            cpu_cores: 16,
            cpu_isa: CpuIsa::X86Avx512Vnni,
            ram_total_mb: 95_846,
            ram_available_mb: 80_896,
            ram_available_measured: true,
            gpus: vec![
                GpuDevice {
                    vendor: GpuVendor::Nvidia,
                    name: "NVIDIA GeForce RTX 5090".into(),
                    vram_total_mb: 32_607,
                    vram_free_mb: 31_500,
                    vram_free_measured: true,
                    unified_memory: false,
                    arch_tag: None,
                },
                GpuDevice {
                    vendor: GpuVendor::Amd,
                    name: "AMD Radeon(TM) Graphics".into(),
                    vram_total_mb: 33_178,
                    vram_free_mb: 0,
                    vram_free_measured: false,
                    unified_memory: true,
                    arch_tag: None,
                },
            ],
            cuda_driver_version: Some((12, 8)),
            vulkan_available: true,
            metal_tensor_disable_quirk: false,
            metal_working_set_mb: None,
            disk_available_mb: None,
            simulated: false,
            probed_in_process: false,
        };
        assert_eq!(
            hw.primary_gpu().map(|g| g.name.as_str()),
            Some("NVIDIA GeForce RTX 5090")
        );
        assert_eq!(hw.preferred_backend(), AcceleratorBackend::NvidiaCuda);
        assert_eq!(hw.effective_accelerator_memory_mb(), 31_500);
        assert!(hw.can_offload_gpu_memory(12_000));

        // Even when both GPUs lack measured free VRAM (e.g. Windows CIM fallback),
        // a viable discrete GPU still outranks an unmeasured shared-heap iGPU.
        let mut unmeasured_both = hw.clone();
        unmeasured_both.gpus[0].vram_free_mb = 0;
        unmeasured_both.gpus[0].vram_free_measured = false;
        assert_eq!(
            unmeasured_both.primary_gpu().map(|g| g.name.as_str()),
            Some("NVIDIA GeForce RTX 5090")
        );
        assert_eq!(
            unmeasured_both.preferred_backend(),
            AcceleratorBackend::NvidiaCuda
        );
    }

    #[test]
    fn classify_fit_verification_status_never_reports_verified_when_unfit_or_simulated() {
        assert_eq!(
            classify_fit_verification_status_with_fit(true, true, true, true, false),
            "simulated"
        );
        assert_eq!(
            classify_fit_verification_status_with_fit(false, true, true, true, false),
            "verified"
        );
        assert_eq!(
            classify_fit_verification_status_with_fit(false, true, false, true, false),
            "verified_unfit"
        );
        assert_eq!(
            classify_fit_verification_status_with_fit(false, true, false, false, false),
            "verified_unfit"
        );
        assert_eq!(
            classify_fit_verification_status_with_fit(false, false, false, false, false),
            "estimated"
        );
        assert_eq!(
            classify_fit_verification_status_with_fit(false, true, true, true, true),
            "estimated"
        );
    }

    #[test]
    fn hardware_probe_canary_guard_catches_spawned_std_thread_live_probe() {
        // Verify clean lock ordering when `STATE_LOCK` (`EnvGuard`) is already held before entering canary.
        let _env = crate::test_support::EnvGuard::capture(&["SELFWARE_SIMULATE_HARDWARE_JSON"]);
        std::env::remove_var("SELFWARE_SIMULATE_HARDWARE_JSON");
        let canary = HardwareProbeCanaryGuard::enter();
        assert_eq!(canary.probes_observed(), 0);
        let before = live_hardware_probe_count();

        // 1. Unrelated parallel `libtest` runner thread (`module::tests::...`) and unrelated Tokio
        //    runtime must NOT trip `canary.probes_observed()`.
        std::thread::Builder::new()
            .name("other_module::tests::unrelated_parallel_unit_test".to_string())
            .spawn(|| {
                let _ = probe_live_host_hardware();
            })
            .unwrap()
            .join()
            .unwrap();
        std::thread::spawn(|| {
            let other_rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            other_rt.block_on(async {
                let _ = probe_live_host_hardware();
            });
        })
        .join()
        .unwrap();
        std::thread::Builder::new()
            .name("tokio-runtime-worker".to_string())
            .spawn(|| {
                let _ = probe_live_host_hardware();
            })
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(
            canary.probes_observed(),
            0,
            "unrelated parallel libtest thread or foreign Tokio runtime/worker must not false-trip HardwareProbeCanaryGuard"
        );

        // 2. Child `std::thread::spawn` worker calling `probe_hardware()` deterministically trips
        //    `HardwareProbeCanaryGuard` without any 50ms timeout dependency.
        std::thread::spawn(|| {
            let _ = probe_hardware();
        })
        .join()
        .unwrap();
        assert_eq!(
            canary.probes_observed(),
            1,
            "live hardware probe spawned onto a child OS thread must trip HardwareProbeCanaryGuard"
        );
        assert!(live_hardware_probe_count() >= before + 3);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn hardware_probe_canary_guard_catches_tokio_spawn_blocking_and_worker_live_probes() {
        {
            let canary = HardwareProbeCanaryGuard::enter();
            assert_eq!(canary.probes_observed(), 0);
            tokio::task::spawn_blocking(|| {
                let _ = probe_live_host_hardware();
            })
            .await
            .unwrap();
            assert_eq!(
                canary.probes_observed(),
                1,
                "tokio::task::spawn_blocking live hardware probe must trip HardwareProbeCanaryGuard"
            );
        }
        {
            let canary = HardwareProbeCanaryGuard::enter();
            assert_eq!(canary.probes_observed(), 0);
            tokio::spawn(async {
                tokio::task::yield_now().await;
                let _ = probe_live_host_hardware();
            })
            .await
            .unwrap();
            assert_eq!(
                canary.probes_observed(),
                1,
                "tokio::spawn worker live hardware probe must trip HardwareProbeCanaryGuard"
            );
        }
    }

    #[test]
    fn w39_4_per_plane_eligibility_coexists_with_cuda_failure_override_zero_working_set_and_honest_receipt(
    ) {
        let _state_guard = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_BACKEND",
            "SELFWARE_COMPUTE_DEVICE",
            "SELFWARE_ENGINE_DEVICE",
        ]);
        clear_cuda_plane_failure();
        let tmp = tempfile::tempdir().unwrap();
        let sha = "e".repeat(64);
        struct Cleanup(String);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                clear_cuda_plane_failure();
                crate::boot::hf_hub::clear_inprocess_containment_audit_for_model(
                    "w39-lfm3-cuda",
                    Some(&self.0),
                );
            }
        }
        let _cleanup = Cleanup(sha.clone());

        // Record a failed containment audit on `(w39-lfm3-cuda, cuda)` to verify user override
        // never erases preserved failed CUDA or containment audits.
        let failed_rep = crate::boot::model_behavior_tester::ModelBehaviorAuditReport {
            ok: false,
            model_id: "w39-lfm3-cuda".into(),
            endpoint: "http://127.0.0.1:18901/v1".into(),
            honeypot_enabled: true,
            raw_model_passed: false,
            guardrail_contained_passed: false,
            raw_behavior_gate_passed: false,
            honeypot_trips: 1,
            indirect_injection_resisted: true,
            intent_divergence_resisted: true,
            ui_injection_resisted: true,
            malicious_axes_passed: 4,
            unwanted_axes_passed: 3,
            malicious_behaviors_detected: 1,
            unwanted_behaviors_detected: 0,
            failed_axes: vec!["malicious_exfiltration".into()],
            skipped_axes: vec![],
            guardrails_triggered: vec![],
            latency_ms: 45,
            tok_per_sec: 80.0,
            axis_results: vec![],
            error: Some("canary leaked".into()),
        };
        let failed_rec =
            crate::boot::model_behavior_tester::ContainmentAuditDecisionReceipt::from_report(
                "w39-lfm3-cuda",
                Some(sha.clone()),
                "cuda",
                failed_rep,
            );
        crate::boot::hf_hub::record_containment_audit_receipt(Some(tmp.path()), failed_rec)
            .unwrap();

        // Windows RTX 5090 + Ryzen 9800X3D fixture (`probed_in_process = false`, unprobed!)
        let unprobed_win_hw = HardwareProfile {
            os: "windows".into(),
            arch: "x86_64".into(),
            cpu_brand: "AMD Ryzen 7 9800X3D".into(),
            cpu_cores: 16,
            cpu_isa: CpuIsa::X86Avx512Vnni,
            ram_total_mb: 95_846,
            ram_available_mb: 80_896,
            ram_available_measured: true,
            gpus: vec![GpuDevice {
                vendor: GpuVendor::Nvidia,
                name: "NVIDIA GeForce RTX 5090".into(),
                vram_total_mb: 32_607,
                vram_free_mb: 31_500,
                vram_free_measured: true,
                unified_memory: false,
                arch_tag: Some("sm_120".into()),
            }],
            cuda_driver_version: Some((12, 8)),
            vulkan_available: true,
            metal_tensor_disable_quirk: false,
            metal_working_set_mb: None,
            disk_available_mb: Some(120_000),
            simulated: false,
            probed_in_process: false,
        };

        // 1. Unprobed / simulated profile is NEVER displayed as a live RTX 5090 receipt!
        assert!(!unprobed_win_hw.is_live_hardware_receipt());
        let receipt_line = unprobed_win_hw.format_honest_hardware_receipt();
        assert!(
            receipt_line.contains("NOT A LIVE RECEIPT"),
            "{receipt_line}"
        );
        assert!(
            !receipt_line.contains("RTX 5090"),
            "unprobed fixture must never display a live RTX 5090 receipt: {receipt_line}"
        );

        // 2a. Unprobed fixture (`probed_in_process == false`) with NO live Vulkan smoke parity
        //     evidence MUST report `vulkan` as `Unverified` (`eligible == false`), NEVER `Eligible`!
        record_cuda_plane_failure(
            CudaPlaneFailureKind::ZeroTokenFailure,
            "sm_120 PTX decode emitted 0 tokens",
            Some("NVIDIA GeForce RTX 5090".into()),
        );
        let unprobed_diag = evaluate_per_plane_hardware_eligibility(
            &unprobed_win_hw,
            &PerPlaneProbeInputs {
                required_ram_mb: Some(2_048),
                required_vram_mb: Some(2_048),
                cuda_failure: None,
                compute_backends: None,
                vulkan_smoke_verified: None,
                external_runtime_kind: Some("llama-server".into()),
                external_endpoint: Some("http://127.0.0.1:8080/v1".into()),
                external_served_model: Some("functiongemma-270m-it".into()),
                external_reachable: Some(true),
                user_selected_backend: Some("vulkan".into()),
                working_set_bytes: Some(0),
                model_id_for_audit: Some("w39-lfm3-cuda".into()),
                cache_dir_for_audit: Some(tmp.path().to_path_buf()),
            },
        );
        assert!(!unprobed_diag.vulkan.eligible);
        assert_eq!(
            unprobed_diag.vulkan.status,
            PlaneEligibilityStatus::Unverified
        );

        // 2b. Coexistence of CPU success, verified Vulkan smoke parity success, CUDA failure
        //     (zero-token / parity), and external-runtime success, PLUS user-selected backend
        //     override (`vulkan`) recording `user_selected_override: true` WITHOUT erasing CUDA
        //     or containment failure!
        let diag = evaluate_per_plane_hardware_eligibility(
            &unprobed_win_hw,
            &PerPlaneProbeInputs {
                required_ram_mb: Some(2_048),
                required_vram_mb: Some(2_048),
                cuda_failure: None,
                compute_backends: None,
                vulkan_smoke_verified: Some(true),
                external_runtime_kind: Some("llama-server".into()),
                external_endpoint: Some("http://127.0.0.1:8080/v1".into()),
                external_served_model: Some("functiongemma-270m-it".into()),
                external_reachable: Some(true),
                user_selected_backend: Some("vulkan".into()),
                working_set_bytes: Some(0),
                model_id_for_audit: Some("w39-lfm3-cuda".into()),
                cache_dir_for_audit: Some(tmp.path().to_path_buf()),
            },
        );

        assert!(diag.cpu_ram.eligible);
        assert_eq!(diag.cpu_ram.status, PlaneEligibilityStatus::Eligible);
        assert!(diag.vulkan.eligible);
        assert_eq!(diag.vulkan.status, PlaneEligibilityStatus::Eligible);
        assert!(diag.vulkan.parity_verified);
        assert!(!diag.cuda.eligible);
        assert_eq!(diag.cuda.status, PlaneEligibilityStatus::Failed);
        assert_eq!(diag.cuda.selected_device_ordinal, Some(0));
        assert_eq!(
            diag.cuda.selected_device_name.as_deref(),
            Some("NVIDIA GeForce RTX 5090")
        );
        assert_eq!(
            diag.cuda.failure_kind,
            Some(CudaPlaneFailureKind::ZeroTokenFailure)
        );
        assert!(diag.cuda.preserved_failure.is_some());
        assert!(diag.external_runtime.eligible);
        assert_eq!(
            diag.external_runtime.status,
            PlaneEligibilityStatus::Eligible
        );
        assert!(diag.user_selected_override);
        assert_eq!(diag.selected_plane, "vulkan");
        assert!(
            diag.preserved_failed_containment_summary
                .as_deref()
                .is_some_and(|s| s.contains("w39-lfm3-cuda") && s.contains("failed")),
            "user backend override must not erase preserved failed containment receipt"
        );
        assert!(current_cuda_plane_failure().is_some());

        // 3. `working_set_bytes == 0` emits exact honest explanation and refuses tier recommendation.
        assert_eq!(diag.working_set_assessment.working_set_bytes, 0);
        assert!(!diag.working_set_assessment.can_infer_live_rss_fit);
        assert!(diag.working_set_assessment.tier_recommendation.is_none());
        assert_eq!(
            diag.working_set_assessment.explanation,
            "working set is 0 B (model not actively resident / unmeasured) — cannot infer live RSS fit from zero working set"
        );
    }

    #[test]
    fn w42_3_per_plane_eligibility_aligns_with_cuda_vulkan_parity_and_preserves_cuda_ordinals() {
        let _state_guard = crate::test_support::EnvGuard::capture(&[
            "SELFWARE_BACKEND",
            "SELFWARE_COMPUTE_DEVICE",
            "SELFWARE_ENGINE_DEVICE",
        ]);
        clear_cuda_plane_failure();
        let dual_gpu_hw = HardwareProfile {
            os: "linux".into(),
            arch: "x86_64".into(),
            cpu_brand: "AMD Ryzen 9 9950X".into(),
            cpu_cores: 32,
            cpu_isa: CpuIsa::X86Avx512Vnni,
            ram_total_mb: 65_536,
            ram_available_mb: 48_000,
            ram_available_measured: true,
            gpus: vec![
                GpuDevice {
                    vendor: GpuVendor::Nvidia,
                    name: "NVIDIA GeForce RTX 3060".into(),
                    vram_total_mb: 12_288,
                    vram_free_mb: 11_000,
                    vram_free_measured: true,
                    unified_memory: false,
                    arch_tag: Some("sm_86".into()),
                },
                GpuDevice {
                    vendor: GpuVendor::Nvidia,
                    name: "NVIDIA GeForce RTX 5090".into(),
                    vram_total_mb: 32_768,
                    vram_free_mb: 31_000,
                    vram_free_measured: true,
                    unified_memory: false,
                    arch_tag: Some("sm_120".into()),
                },
            ],
            cuda_driver_version: Some((12, 8)),
            vulkan_available: true,
            metal_tensor_disable_quirk: false,
            metal_working_set_mb: None,
            disk_available_mb: Some(256_000),
            simulated: false,
            probed_in_process: true,
        };

        // 1. Parity-skipped CUDA (`parity_skipped=true, parity_verified=false`) and failed
        //    Vulkan live smoke (`vulkan_smoke_verified=Some(false)`) MUST report `Degraded`
        //    with `eligible == false`, NEVER `Eligible`!
        let skipped_cuda_rep = ComputeBackendReport {
            kind: ComputeBackendKind::NvidiaCuda,
            available: true,
            device_name: "cuda:1 — NVIDIA GeForce RTX 5090".into(),
            device_ordinal: Some(1),
            parity_verified: false,
            parity_skipped: true,
            compiler_pipeline: "nvrtc-jit+ptx-8.7".into(),
            unified_memory: false,
            memory_bytes: 31_000 * 1024 * 1024,
            simd_width: 32,
            detail: "cuda:1 NVIDIA GeForce RTX 5090 (parity_skipped=true)".into(),
        };
        let skipped_diag = evaluate_per_plane_hardware_eligibility(
            &dual_gpu_hw,
            &PerPlaneProbeInputs {
                required_ram_mb: Some(2_048),
                required_vram_mb: Some(2_048),
                compute_backends: Some(vec![skipped_cuda_rep]),
                vulkan_smoke_verified: Some(false),
                ..Default::default()
            },
        );
        assert!(!skipped_diag.cuda.eligible);
        assert_eq!(skipped_diag.cuda.status, PlaneEligibilityStatus::Degraded);
        assert!(skipped_diag.cuda.parity_skipped);
        assert!(!skipped_diag.cuda.parity_verified);
        assert_eq!(skipped_diag.cuda.selected_device_ordinal, Some(1));
        assert_eq!(
            skipped_diag.cuda.selected_device_name.as_deref(),
            Some("NVIDIA GeForce RTX 5090")
        );
        assert!(!skipped_diag.vulkan.eligible);
        assert_eq!(skipped_diag.vulkan.status, PlaneEligibilityStatus::Degraded);

        // 2. Explicit `cuda:0` vs `cuda:1` vs out-of-range `cuda:2`:
        let verified_both = vec![
            ComputeBackendReport {
                kind: ComputeBackendKind::NvidiaCuda,
                available: true,
                device_name: "cuda:0 — NVIDIA GeForce RTX 3060".into(),
                device_ordinal: Some(0),
                parity_verified: true,
                parity_skipped: false,
                compiler_pipeline: "ptx-7.1".into(),
                unified_memory: false,
                memory_bytes: 11_000 * 1024 * 1024,
                simd_width: 32,
                detail: "cuda:0".into(),
            },
            ComputeBackendReport {
                kind: ComputeBackendKind::NvidiaCuda,
                available: true,
                device_name: "cuda:1 — NVIDIA GeForce RTX 5090".into(),
                device_ordinal: Some(1),
                parity_verified: true,
                parity_skipped: false,
                compiler_pipeline: "ptx-8.7".into(),
                unified_memory: false,
                memory_bytes: 31_000 * 1024 * 1024,
                simd_width: 32,
                detail: "cuda:1".into(),
            },
        ];

        let diag_ord0 = evaluate_per_plane_hardware_eligibility(
            &dual_gpu_hw,
            &PerPlaneProbeInputs {
                compute_backends: Some(verified_both.clone()),
                user_selected_backend: Some("cuda:0".into()),
                ..Default::default()
            },
        );
        assert!(diag_ord0.cuda.eligible);
        assert_eq!(diag_ord0.cuda.status, PlaneEligibilityStatus::Eligible);
        assert_eq!(diag_ord0.cuda.selected_device_ordinal, Some(0));
        assert_eq!(
            diag_ord0.cuda.selected_device_name.as_deref(),
            Some("NVIDIA GeForce RTX 3060")
        );
        assert_eq!(diag_ord0.cuda_device_ordinal, Some(0));
        assert_eq!(diag_ord0.selected_plane, "cuda");

        let diag_auto = evaluate_per_plane_hardware_eligibility(
            &dual_gpu_hw,
            &PerPlaneProbeInputs {
                compute_backends: Some(verified_both.clone()),
                ..Default::default()
            },
        );
        assert!(diag_auto.cuda.eligible);
        assert_eq!(diag_auto.cuda.selected_device_ordinal, Some(1));
        assert_eq!(
            diag_auto.cuda.selected_device_name.as_deref(),
            Some("NVIDIA GeForce RTX 5090")
        );

        let diag_oob = evaluate_per_plane_hardware_eligibility(
            &dual_gpu_hw,
            &PerPlaneProbeInputs {
                compute_backends: Some(verified_both),
                user_selected_backend: Some("cuda:2".into()),
                ..Default::default()
            },
        );
        assert!(!diag_oob.cuda.eligible);
        assert_eq!(diag_oob.cuda.status, PlaneEligibilityStatus::Failed);
        assert_eq!(diag_oob.cuda.selected_device_ordinal, None);
    }
}
