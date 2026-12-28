//! Lean mobile-native hardware capability probe (zero `sysinfo` / `crate::boot` deps).
//!
//! Supplies [`MobileThermalLevel`], [`HardwareProfile`], [`ios_available_memory_mb`],
//! [`probe_hardware`], [`mobile_recommended_context_and_kv`], and MedGemma 2 4B
//! (E4B) capability gating ([`MedGemmaE4bResidencyTier`],
//! [`MedGemmaE4bCapability`], [`assess_medgemma_e4b_capability_with_thermal_provenance`],
//! [`probe_medgemma_e4b_capability`], [`medgemma_e4b_fits_budget`]) required by
//! the pure-Rust `native_gemma3`, `native_gemma4`, `native_lfm3`, `quant_kernels`,
//! and `k_quants` modules.

use serde::{Deserialize, Serialize};

use super::kv_cache::KvPrecision;
use crate::privacy::find_pinned_model;

/// Cross-platform mobile thermal pressure classification mapping Apple
/// `NSProcessInfoThermalState` and Android `PowerManager.THERMAL_STATUS_*`
/// into four uniform tiers for context-window and P-core throttling.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MobileThermalLevel {
    /// Normal operating temperature.
    #[default]
    Nominal,
    /// Slightly elevated temperature; full burst remains safe.
    Fair,
    /// Elevated thermal pressure; halve context cap and throttle P-core workers.
    Serious,
    /// Critical thermal pressure; restrict to minimal context and 1 worker thread.
    Critical,
}

/// GPU hardware vendor discovered by [`probe_hardware`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GpuVendor {
    /// Apple Silicon / iOS unified Metal GPU.
    Apple,
    /// NVIDIA GPU.
    Nvidia,
    /// AMD GPU.
    Amd,
    /// Intel GPU.
    Intel,
    /// Qualcomm Adreno mobile GPU.
    Qualcomm,
    /// ARM Mali / Immortalis mobile GPU.
    Arm,
    /// Unrecognized vendor.
    #[default]
    Unknown,
}

/// Measured GPU device descriptor discovered by [`probe_hardware`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuDevice {
    /// Hardware vendor.
    #[serde(default)]
    pub vendor: GpuVendor,
    /// Device marketing or driver string.
    #[serde(default)]
    pub name: String,
    /// Total addressable GPU memory in MiB (`0` if unmeasured).
    #[serde(default)]
    pub vram_total_mb: u64,
    /// Measured free GPU memory in MiB (`0` when `vram_free_measured == false`).
    #[serde(default)]
    pub vram_free_mb: u64,
    /// True ONLY when free GPU memory was read from `iogpu.wired_limit_mb` + free RAM, Jetsam, or driver telemetry.
    #[serde(default)]
    pub vram_free_measured: bool,
    /// True for unified-memory architectures (Apple Silicon, mobile SoCs).
    #[serde(default)]
    pub unified_memory: bool,
    /// Optional architecture slug.
    #[serde(default)]
    pub arch_tag: Option<String>,
    /// True when verified Apple Metal compute device + pipelines are available.
    #[serde(default)]
    pub supports_metal: bool,
    /// True when verified hardware Vulkan compute device is available.
    #[serde(default)]
    pub supports_vulkan: bool,
}

/// Lean hardware memory, GPU & CPU profile queried by the pure-Rust GGUF engines.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProfile {
    /// Total physical RAM in MiB (`0` when unmeasured).
    #[serde(default)]
    pub ram_total_mb: u64,
    /// Available RAM headroom in MiB (`0` when `ram_available_measured == false`;
    /// measured from iOS Jetsam, Android/Linux `/proc/meminfo`, macOS Mach `HOST_VM_INFO64`,
    /// or Windows `GlobalMemoryStatusEx`).
    #[serde(default)]
    pub ram_available_mb: u64,
    /// Whether `ram_available_mb` was measured directly from the OS (`true` on
    /// iOS Jetsam, Android/Linux `/proc/meminfo`, macOS Mach VM, and Windows).
    #[serde(default)]
    pub ram_available_measured: bool,
    /// Logical CPU core count.
    #[serde(default)]
    pub cpu_cores: usize,
    /// Active mobile thermal level.
    #[serde(default)]
    pub thermal_level: MobileThermalLevel,
    /// Measured Performance-core count (big/P-cores on Android/iOS/macOS).
    #[serde(default)]
    pub perf_cpu_cores: usize,
    /// Detected CPU SIMD ISA label (e.g. `aarch64-sme2`, `aarch64-neon-i8mm`, `aarch64-neon-dotprod`).
    #[serde(default)]
    pub cpu_isa: String,
    /// Measured ARM64 SME/SME2 streaming vector length in bytes (`0` if unsupported).
    #[serde(default)]
    pub sme_svl_bytes: usize,
    /// OS virtual memory page size in bytes (e.g. `16384` on Apple Silicon / Android 15+, `4096` otherwise).
    #[serde(default)]
    pub page_size_bytes: usize,
    /// Measured GPU compute backend (`"apple-metal"`, `"vulkan-gpu"`, or `"cpu-simd"`).
    #[serde(default)]
    pub gpu_backend: String,
    /// Real GPU device name reported by Metal/Vulkan driver, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_name: Option<String>,
    /// Whether the detected GPU shares unified memory with the CPU.
    #[serde(default)]
    pub gpu_unified_memory: bool,
    /// Provenance tag identifying how `ram_available_mb` was obtained (`AGENTS.md` Rule 3 & 4).
    #[serde(default)]
    pub ram_measurement_source: String,
    /// Whether `thermal_level` was read from an actual OS thermal sensor bridge.
    #[serde(default)]
    pub thermal_measured: bool,
    /// Whether OS low-power / battery-saver mode was read from an OS power bridge.
    #[serde(default)]
    pub low_power_measured: bool,
    /// Discovered hardware GPUs (Metal / Vulkan compute devices).
    #[serde(default)]
    pub gpus: Vec<GpuDevice>,
    /// Measured Apple Metal wired limit or iOS Jetsam cap in MiB (`None` when unread).
    #[serde(default)]
    pub metal_working_set_mb: Option<u64>,
}

impl HardwareProfile {
    /// Deserialize a [`HardwareProfile`] from JSON (used by shared `kv_cache` tests).
    pub fn from_json_str(raw: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(raw)
    }
}

/// Minimum measured post-load OS/Jetsam RAM headroom (MiB) required before
/// already-resident non-mmap GGUF weights may be credited back during KV-cache
/// fit verification (`AGENTS.md` Rules 3 & 4).
///
/// Below `384 MiB` remaining headroom after weights are already in RAM, resident
/// weights are NEVER credited so genuinely OOM / low-RAM devices fail closed.
pub const RESIDENT_POST_LOAD_MIN_HEADROOM_MB: u64 = 384;

thread_local! {
    static RESIDENT_WEIGHTS_CREDIT_MB: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Compute effective pre-weight available RAM (MiB) when `resident_weight_mb` of
/// immutable non-mmap GGUF weights are ALREADY resident in process RAM and therefore
/// already deducted from `measured_post_load_avail_mb` (`os_proc_available_memory()`
/// on iOS / `MemAvailable` on Android/Linux).
///
/// Returns `measured_post_load_avail_mb` unchanged (fail-closed, zero credit) when
/// `resident_weight_mb == 0` or `measured_post_load_avail_mb < RESIDENT_POST_LOAD_MIN_HEADROOM_MB`.
/// Otherwise credits `resident_weight_mb` back (clamped to `ram_total_mb` when non-zero)
/// so downstream KV-cache fit verification does not double-subtract already-resident weights.
pub const fn apply_resident_weights_credit_mb(
    measured_post_load_avail_mb: u64,
    ram_total_mb: u64,
    resident_weight_mb: u64,
) -> u64 {
    if resident_weight_mb == 0 || measured_post_load_avail_mb < RESIDENT_POST_LOAD_MIN_HEADROOM_MB {
        return measured_post_load_avail_mb;
    }
    let credited = measured_post_load_avail_mb.saturating_add(resident_weight_mb);
    if ram_total_mb > 0 && credited > ram_total_mb {
        ram_total_mb
    } else {
        credited
    }
}

/// Scoped RAII guard crediting already-resident non-mmap GGUF weights on the current
/// thread while native engine constructors call [`probe_hardware`] for KV-cache fit checks.
pub struct ResidentWeightsCreditGuard {
    prev_mb: u64,
}

impl ResidentWeightsCreditGuard {
    /// Activate resident-weight credit for `weight_bytes` when `!is_mmap`.
    pub fn enter(weight_bytes: u64, is_mmap: bool) -> Self {
        let credit_mb = if is_mmap || weight_bytes == 0 {
            0
        } else {
            weight_bytes.div_ceil(1024 * 1024)
        };
        let prev_mb = RESIDENT_WEIGHTS_CREDIT_MB.with(|cell| {
            let prev = cell.get();
            cell.set(credit_mb);
            prev
        });
        Self { prev_mb }
    }
}

impl Drop for ResidentWeightsCreditGuard {
    fn drop(&mut self) {
        RESIDENT_WEIGHTS_CREDIT_MB.with(|cell| cell.set(self.prev_mb));
    }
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

/// Probe host RAM, CPU P-cores/ISA/SME2, page size, and GPU capabilities without
/// `sysinfo` or desktop dependencies (`AGENTS.md` Rules 3 & 4: measured, not estimated).
pub fn probe_hardware() -> HardwareProfile {
    let cpu_cores = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .max(1);
    let perf_cpu_cores =
        super::quant_kernels::detect_mobile_pcore_threads(MobileThermalLevel::Nominal)
            .clamp(1, cpu_cores);
    let cpu_isa = super::quant_kernels::detect_cpu_isa().label().to_string();
    let sme_svl_bytes = super::quant_kernels::arm64_sme_svl_bytes();
    let page_size_bytes = detect_page_size_bytes();
    let (gpu_backend, gpu_name, gpu_unified_memory) = detect_gpu_capability();
    let ram_total_mb = detect_total_ram_mb().unwrap_or(0);

    let (ram_available_mb, ram_available_measured, ram_measurement_source) =
        if let Some(ios_avail) = ios_available_memory_mb() {
            (
                if ram_total_mb > 0 {
                    ios_avail.min(ram_total_mb)
                } else {
                    ios_avail
                },
                true,
                "ios_jetsam_os_proc_available_memory".to_string(),
            )
        } else if let Some((avail_mb, source)) = detect_available_ram_mb() {
            (
                if ram_total_mb > 0 {
                    avail_mb.min(ram_total_mb)
                } else {
                    avail_mb
                },
                true,
                source.to_string(),
            )
        } else {
            (0, false, "unmeasured".to_string())
        };

    let resident_credit_mb = RESIDENT_WEIGHTS_CREDIT_MB.with(std::cell::Cell::get);
    let ram_available_mb = if ram_available_measured {
        apply_resident_weights_credit_mb(ram_available_mb, ram_total_mb, resident_credit_mb)
    } else {
        ram_available_mb
    };

    let mut gpus = Vec::new();
    let mut metal_working_set_mb = None;
    if super::gpu_metal::MetalComputeBackend::is_available() {
        let apple_brand = gpu_name.as_deref().unwrap_or(std::env::consts::ARCH);
        probe_apple_silicon(
            &mut gpus,
            &mut metal_working_set_mb,
            apple_brand,
            ram_total_mb,
            ram_available_mb,
            ram_available_measured,
        );
    }

    if let super::gpu_vulkan::VulkanProbeStatus::Available(devs) =
        super::gpu_vulkan::VulkanComputeBackend::probe()
    {
        for vk_dev in devs {
            if !vk_dev.supports_selfware_compute(false) {
                continue;
            }
            let vk_vram_mb = vk_dev.device_local_memory_bytes / (1024 * 1024);
            let vendor = match vk_dev.vendor_id {
                0x10DE => GpuVendor::Nvidia,
                0x1002 => GpuVendor::Amd,
                0x8086 => GpuVendor::Intel,
                0x106B => GpuVendor::Apple,
                0x5143 => GpuVendor::Qualcomm,
                0x13B5 => GpuVendor::Arm,
                _ => GpuVendor::Unknown,
            };
            if let Some(existing) = gpus.iter_mut().find(|g| g.vendor == vendor) {
                existing.supports_vulkan = true;
                if existing.vram_total_mb == 0 && vk_vram_mb > 0 {
                    existing.vram_total_mb = vk_vram_mb;
                }
            } else {
                gpus.push(GpuDevice {
                    vendor,
                    name: vk_dev.name,
                    vram_total_mb: vk_vram_mb,
                    vram_free_mb: 0,
                    vram_free_measured: false,
                    unified_memory: vk_dev.device_type == 1 && vk_dev.unified_memory,
                    arch_tag: None,
                    supports_metal: false,
                    supports_vulkan: true,
                });
            }
        }
    }

    HardwareProfile {
        ram_total_mb,
        ram_available_mb,
        ram_available_measured,
        cpu_cores,
        thermal_level: MobileThermalLevel::Nominal,
        perf_cpu_cores,
        cpu_isa,
        sme_svl_bytes,
        page_size_bytes,
        gpu_backend,
        gpu_name,
        gpu_unified_memory,
        ram_measurement_source,
        thermal_measured: false,
        low_power_measured: false,
        gpus,
        metal_working_set_mb,
    }
}

fn detect_page_size_bytes() -> usize {
    #[cfg(unix)]
    {
        // SAFETY: `sysconf(_SC_PAGESIZE)` is a thread-safe POSIX query.
        let ps = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if ps > 0 {
            ps as usize
        } else {
            4096
        }
    }
    #[cfg(not(unix))]
    {
        4096
    }
}

fn detect_gpu_capability() -> (String, Option<String>, bool) {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        if let Ok(metal) = super::gpu_metal::MetalComputeBackend::try_new() {
            let info = metal.device_info();
            return (
                "apple-metal".to_string(),
                Some(info.name.clone()),
                info.has_unified_memory,
            );
        }
    }
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "ios"))))]
    {
        if let super::gpu_vulkan::VulkanProbeStatus::Available(devs) =
            super::gpu_vulkan::VulkanComputeBackend::probe()
        {
            if let Some(dev) = devs.iter().find(|d| d.supports_selfware_compute(false)) {
                return (
                    "vulkan-gpu".to_string(),
                    Some(dev.name.clone()),
                    dev.unified_memory,
                );
            }
        }
    }
    ("cpu-simd".to_string(), None, false)
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn query_macos_iogpu_wired_limit_mb() -> Option<u64> {
    let sysctl_override = (|| -> Option<u64> {
        let mut raw = [0u8; 8];
        let mut size = raw.len();
        // SAFETY: NUL-terminated static sysctl name and valid 8-byte output buffer + length pointer.
        let rc = unsafe {
            libc::sysctlbyname(
                c"iogpu.wired_limit_mb".as_ptr(),
                raw.as_mut_ptr().cast::<libc::c_void>(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 {
            return None;
        }
        let val = match size {
            4 => u64::from(u32::from_ne_bytes([raw[0], raw[1], raw[2], raw[3]])),
            8 => u64::from_ne_bytes(raw),
            _ => return None,
        };
        (val > 0).then_some(val)
    })();
    let metal_ws = super::gpu_metal::MetalComputeBackend::probe_recommended_working_set_mb();
    match (sysctl_override, metal_ws) {
        (Some(s), Some(m)) => Some(s.min(m)),
        (Some(s), None) | (None, Some(s)) => Some(s),
        (None, None) => None,
    }
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn query_macos_iogpu_wired_limit_mb() -> Option<u64> {
    None
}

#[allow(clippy::too_many_arguments)]
fn probe_apple_silicon_with_limits(
    os: &str,
    arch: &str,
    gpus: &mut Vec<GpuDevice>,
    metal_working_set_mb: &mut Option<u64>,
    cpu_brand: &str,
    ram_total_mb: u64,
    ram_available_mb: u64,
    ram_available_measured: bool,
    macos_wired_limit_mb: Option<u64>,
    ios_jetsam_limit_mb: Option<u64>,
) {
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
            supports_metal: true,
            supports_vulkan: false,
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
            supports_metal: true,
            supports_vulkan: false,
        });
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
    let macos_wired = if std::env::consts::OS == "macos" && std::env::consts::ARCH == "aarch64" {
        query_macos_iogpu_wired_limit_mb()
    } else {
        None
    };
    let ios_jetsam = if std::env::consts::OS == "ios" && std::env::consts::ARCH == "aarch64" {
        ios_available_memory_mb()
    } else {
        None
    };
    probe_apple_silicon_with_limits(
        std::env::consts::OS,
        std::env::consts::ARCH,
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

/// Maximum physical device RAM (MiB) at or below which MedGemma 2 4B (E4B)
/// fails closed (`<= 6 GiB` total RAM cannot host ~8B total / 4.5B effective weights).
pub const MEDGEMMA_E4B_REJECT_TOTAL_RAM_CEILING_MB: u64 = 6_144;

/// Minimum total device RAM (MiB) required to host MedGemma 2 4B (E4B) in
/// `SingleResidentSwap` mode (`8 GB` device class, e.g. `7.48 GiB = 7_660 MiB`).
pub const MEDGEMMA_E4B_MIN_TOTAL_RAM_MB: u64 = 7_168;

/// Minimum live available RAM headroom (MiB) required to load MedGemma 2 4B (E4B)
/// (`3.5 GiB = 3_584 MiB`).
pub const MEDGEMMA_E4B_MIN_AVAILABLE_RAM_MB: u64 = 3_584;

/// Minimum total device RAM (MiB) required for `FullResident` MedGemma 2 4B (E4B)
/// execution (`12 GB+` device class, above `10 GiB`).
pub const MEDGEMMA_E4B_FULL_MIN_TOTAL_RAM_MB: u64 = 10_240;

/// Minimum live available RAM headroom (MiB) required for `FullResident`
/// MedGemma 2 4B (E4B) residency with multimodal encoders (`5.5 GiB = 5_632 MiB`).
pub const MEDGEMMA_E4B_FULL_MIN_AVAILABLE_RAM_MB: u64 = 5_632;

/// Safety reserve (bytes) kept free for iOS Jetsam / Android LMKD and UI host
/// surfaces when checking [`medgemma_e4b_fits_budget`] (`384 MiB`).
pub const MEDGEMMA_E4B_SAFETY_RESERVE_BYTES: u64 = 384 * 1024 * 1024;

/// Residency & capability tier for MedGemma 2 4B (E4B) on a mobile device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MedGemmaE4bResidencyTier {
    /// Device has `<= 6 GB` total RAM or `< 3.5 GiB` available RAM headroom; fails closed.
    UnsupportedInsufficientRam,
    /// Device is at critical thermal pressure; fails closed to protect stability.
    UnsupportedThermalCritical,
    /// `8 GB` class device (or `12 GB+` under transient RAM pressure): runs
    /// MedGemma 2 E4B in single-resident swap mode (evicting other resident models).
    SingleResidentSwap,
    /// `12 GB+` device with `>= 5.5 GiB` free headroom: full resident execution.
    FullResident,
}

/// Measured capability assessment for hosting MedGemma 2 4B (E4B) locally.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MedGemmaE4bCapability {
    /// `true` only when the device meets RAM, headroom, and thermal thresholds.
    pub supported: bool,
    /// Selected residency tier (or fail-closed rejection reason tier).
    pub tier: MedGemmaE4bResidencyTier,
    /// Total physical RAM in MiB.
    pub total_ram_mb: u64,
    /// Available RAM headroom in MiB.
    pub available_ram_mb: u64,
    /// Whether `available_ram_mb` came from direct OS measurement (`true` on iOS Jetsam / `/proc/meminfo`).
    pub ram_available_measured: bool,
    /// Recommended maximum context window (`0` when unsupported).
    pub recommended_context: usize,
    /// Recommended KV-cache quantization precision (`RotatedQ4_0` on mobile).
    pub kv_precision: KvPrecision,
    /// Whether optional vision/audio multimodal encoders fit comfortably in RAM.
    pub allow_multimodal_encoders: bool,
    /// Whether sibling resident engines must be evicted via `advise_release_weight_pages()` first.
    pub requires_single_resident_swap: bool,
    /// Human-readable explanation of the capability decision.
    pub reason: String,
}

/// Test-only shorthand assuming OS thermal measurement is authoritative; all
/// production callers MUST invoke [`assess_medgemma_e4b_capability_with_thermal_provenance`]
/// with explicit `thermal_measured` provenance (`AGENTS.md` Rules 3–5).
#[cfg(test)]
pub(crate) fn assess_medgemma_e4b_capability(
    total_ram_mb: u64,
    available_ram_mb: u64,
    ram_available_measured: bool,
    thermal: MobileThermalLevel,
) -> MedGemmaE4bCapability {
    assess_medgemma_e4b_capability_with_thermal_provenance(
        total_ram_mb,
        available_ram_mb,
        ram_available_measured,
        thermal,
        true,
    )
}

/// Assess MedGemma 2 4B (E4B) capability from explicit device RAM, available
/// headroom, RAM measurement provenance, thermal pressure, and OS thermal
/// measurement provenance (`AGENTS.md` Rules 3 & 4).
pub fn assess_medgemma_e4b_capability_with_thermal_provenance(
    total_ram_mb: u64,
    available_ram_mb: u64,
    ram_available_measured: bool,
    thermal: MobileThermalLevel,
    thermal_measured: bool,
) -> MedGemmaE4bCapability {
    if thermal_measured && thermal == MobileThermalLevel::Critical {
        return MedGemmaE4bCapability {
            supported: false,
            tier: MedGemmaE4bResidencyTier::UnsupportedThermalCritical,
            total_ram_mb,
            available_ram_mb,
            ram_available_measured,
            recommended_context: 0,
            kv_precision: KvPrecision::RotatedQ4_0,
            allow_multimodal_encoders: false,
            requires_single_resident_swap: false,
            reason: format!(
                "MedGemma 2 E4B paused: device thermal state is Critical (total={} MiB, avail={} MiB)",
                total_ram_mb, available_ram_mb
            ),
        };
    }

    if !ram_available_measured {
        return MedGemmaE4bCapability {
            supported: false,
            tier: MedGemmaE4bResidencyTier::UnsupportedInsufficientRam,
            total_ram_mb,
            available_ram_mb,
            ram_available_measured: false,
            recommended_context: 0,
            kv_precision: KvPrecision::RotatedQ4_0,
            allow_multimodal_encoders: false,
            requires_single_resident_swap: false,
            reason: format!(
                "MedGemma 2 E4B unsupported: available RAM headroom is unmeasured (total={total_ram_mb} MiB, reported_avail={available_ram_mb} MiB); direct OS RAM measurement is required"
            ),
        };
    }

    if !thermal_measured {
        return MedGemmaE4bCapability {
            supported: false,
            tier: MedGemmaE4bResidencyTier::UnsupportedThermalCritical,
            total_ram_mb,
            available_ram_mb,
            ram_available_measured,
            recommended_context: 0,
            kv_precision: KvPrecision::RotatedQ4_0,
            allow_multimodal_encoders: false,
            requires_single_resident_swap: false,
            reason: format!(
                "MedGemma 2 E4B unsupported: OS thermal posture is unmeasured (total={total_ram_mb} MiB, reported_avail={available_ram_mb} MiB); direct OS thermal measurement is required"
            ),
        };
    }

    if total_ram_mb <= MEDGEMMA_E4B_REJECT_TOTAL_RAM_CEILING_MB
        || total_ram_mb < MEDGEMMA_E4B_MIN_TOTAL_RAM_MB
        || available_ram_mb < MEDGEMMA_E4B_MIN_AVAILABLE_RAM_MB
    {
        return MedGemmaE4bCapability {
            supported: false,
            tier: MedGemmaE4bResidencyTier::UnsupportedInsufficientRam,
            total_ram_mb,
            available_ram_mb,
            ram_available_measured,
            recommended_context: 0,
            kv_precision: KvPrecision::RotatedQ4_0,
            allow_multimodal_encoders: false,
            requires_single_resident_swap: false,
            reason: format!(
                "MedGemma 2 E4B requires >{MEDGEMMA_E4B_REJECT_TOTAL_RAM_CEILING_MB} MiB total RAM (min {MEDGEMMA_E4B_MIN_TOTAL_RAM_MB} MiB) and >={MEDGEMMA_E4B_MIN_AVAILABLE_RAM_MB} MiB available headroom; got total={total_ram_mb} MiB, avail={available_ram_mb} MiB"
            ),
        };
    }

    if total_ram_mb > MEDGEMMA_E4B_FULL_MIN_TOTAL_RAM_MB
        && available_ram_mb >= MEDGEMMA_E4B_FULL_MIN_AVAILABLE_RAM_MB
    {
        let base_ctx = if total_ram_mb >= 15_360 {
            32_768
        } else {
            16_384
        };
        let recommended_context = if thermal == MobileThermalLevel::Serious {
            (base_ctx / 2).max(8_192)
        } else {
            base_ctx
        };
        let kv_precision = if thermal == MobileThermalLevel::Serious {
            KvPrecision::TurboQuantK3V2
        } else {
            KvPrecision::RotatedQ4_0
        };
        return MedGemmaE4bCapability {
            supported: true,
            tier: MedGemmaE4bResidencyTier::FullResident,
            total_ram_mb,
            available_ram_mb,
            ram_available_measured,
            recommended_context,
            kv_precision,
            allow_multimodal_encoders: thermal != MobileThermalLevel::Serious,
            requires_single_resident_swap: false,
            reason: format!(
                "MedGemma 2 E4B FullResident ready (total={total_ram_mb} MiB, avail={available_ram_mb} MiB, ctx={recommended_context}, kv={kv_precision})"
            ),
        };
    }

    let base_ctx = if available_ram_mb >= 4_096 {
        8_192
    } else {
        4_096
    };
    let recommended_context = if thermal == MobileThermalLevel::Serious {
        4_096
    } else {
        base_ctx
    };
    MedGemmaE4bCapability {
        supported: true,
        tier: MedGemmaE4bResidencyTier::SingleResidentSwap,
        total_ram_mb,
        available_ram_mb,
        ram_available_measured,
        recommended_context,
        // Use TurboQuant+QJL (`TurboQuantK3V2`, 5.57x vs F16, 36% smaller than RotatedQ4_0)
        // in SingleResidentSwap mode to keep 8 GB phones safely below LMKD/Jetsam ceilings.
        kv_precision: KvPrecision::TurboQuantK3V2,
        allow_multimodal_encoders: false,
        requires_single_resident_swap: true,
        reason: format!(
            "MedGemma 2 E4B SingleResidentSwap ready (total={total_ram_mb} MiB, avail={available_ram_mb} MiB, ctx={recommended_context}, kv=turboquant_k3v2; evicts sibling resident engines)"
        ),
    }
}

/// Probe MedGemma 2 4B (E4B) capability from a live [`HardwareProfile`], respecting
/// both `ram_available_measured` and `thermal_measured` provenance (`AGENTS.md` Rule 3).
pub fn probe_medgemma_e4b_capability(profile: &HardwareProfile) -> MedGemmaE4bCapability {
    assess_medgemma_e4b_capability_with_thermal_provenance(
        profile.ram_total_mb,
        profile.ram_available_mb,
        profile.ram_available_measured,
        profile.thermal_level,
        profile.thermal_measured,
    )
}

/// Check whether a measured GGUF preflight budget `budget_total_bytes` fits
/// comfortably inside `profile.ram_available_mb` after reserving
/// [`MEDGEMMA_E4B_SAFETY_RESERVE_BYTES`] and satisfying [`probe_medgemma_e4b_capability`].
pub fn medgemma_e4b_fits_budget(budget_total_bytes: u64, profile: &HardwareProfile) -> bool {
    let cap = probe_medgemma_e4b_capability(profile);
    if !cap.supported {
        return false;
    }
    let Some(avail_bytes) = profile.ram_available_mb.checked_mul(1024 * 1024) else {
        return false;
    };
    let Some(required_bytes) = budget_total_bytes.checked_add(MEDGEMMA_E4B_SAFETY_RESERVE_BYTES)
    else {
        return false;
    };
    required_bytes <= avail_bytes
}

/// Recommend a safe mobile `(context_length, KvPrecision)` pair given measured
/// available memory in MiB, target `model_id`, and live [`MobileThermalLevel`].
pub fn mobile_recommended_context_and_kv(
    available_ram_mb: u64,
    model_id: &str,
    thermal: MobileThermalLevel,
) -> (usize, KvPrecision) {
    let spec_weight_mb = find_pinned_model(model_id)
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

    let is_router_270m = model_id.to_ascii_lowercase().contains("270m");
    let kv = if is_router_270m {
        // FunctionGemma-270M single-KV-head MQA stays on 8-bit Q8_0 (~5-11 MiB total)
        // to avoid 4-bit MQA quantization drift.
        KvPrecision::Q8_0
    } else if available_ram_mb <= 4_096
        || matches!(
            thermal,
            MobileThermalLevel::Serious | MobileThermalLevel::Critical
        )
        || (spec_weight_mb > 0 && available_ram_mb < spec_weight_mb.saturating_add(2_048))
    {
        // Tight mobile headroom / thermal throttling: TurboQuant+QJL (`5.57x` vs F16,
        // `36%` smaller than `RotatedQ4_0`) with unbiased QJL keys.
        KvPrecision::TurboQuantK3V2
    } else if available_ram_mb <= 16_384 {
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

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn detect_total_ram_mb() -> Option<u64> {
    let mut mem_bytes: u64 = 0;
    let mut size = std::mem::size_of::<u64>();
    let mut mib = [libc::CTL_HW, libc::HW_MEMSIZE];
    // SAFETY: `mib` has 2 valid `c_int` entries and `mem_bytes` matches `size`.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            2,
            (&mut mem_bytes as *mut u64).cast::<libc::c_void>(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 && mem_bytes > 0 {
        Some(mem_bytes / (1024 * 1024))
    } else {
        None
    }
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios"))))]
fn detect_total_ram_mb() -> Option<u64> {
    // SAFETY: `sysconf` is thread-safe for `_SC_PHYS_PAGES` and `_SC_PAGESIZE`.
    let pages = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) };
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if pages > 0 && page_size > 0 {
        let bytes = (pages as u64).saturating_mul(page_size as u64);
        Some(bytes / (1024 * 1024))
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct WinMemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[cfg(target_os = "windows")]
fn query_windows_memory_mb() -> Option<(u64, u64)> {
    extern "system" {
        fn GlobalMemoryStatusEx(lp_buffer: *mut WinMemoryStatusEx) -> i32;
    }
    let mut stat = WinMemoryStatusEx {
        dw_length: std::mem::size_of::<WinMemoryStatusEx>() as u32,
        dw_memory_load: 0,
        ull_total_phys: 0,
        ull_avail_phys: 0,
        ull_total_page_file: 0,
        ull_avail_page_file: 0,
        ull_total_virtual: 0,
        ull_avail_virtual: 0,
        ull_avail_extended_virtual: 0,
    };
    // SAFETY: `stat.dw_length` is initialized to the exact struct size expected by kernel32.
    let ok = unsafe { GlobalMemoryStatusEx(&mut stat) };
    if ok != 0 && stat.ull_total_phys > 0 {
        Some((
            stat.ull_total_phys / (1024 * 1024),
            stat.ull_avail_phys / (1024 * 1024),
        ))
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn detect_total_ram_mb() -> Option<u64> {
    query_windows_memory_mb().map(|(total, _)| total)
}

#[cfg(not(any(unix, target_os = "windows")))]
fn detect_total_ram_mb() -> Option<u64> {
    None
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn detect_available_ram_mb() -> Option<(u64, &'static str)> {
    let content = std::fs::read_to_string("/proc/meminfo").ok()?;
    for line in content.lines() {
        if let Some(rest) = line.strip_prefix("MemAvailable:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some((kb / 1024, "linux_android_proc_meminfo"));
        }
    }
    None
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn detect_available_ram_mb() -> Option<(u64, &'static str)> {
    extern "C" {
        static mach_task_self_: libc::mach_port_t;
        fn mach_host_self() -> libc::mach_port_t;
        fn mach_port_deallocate(
            task: libc::mach_port_t,
            name: libc::mach_port_t,
        ) -> libc::kern_return_t;
    }
    // SAFETY: Queries Mach `HOST_VM_INFO64` via libSystem and releases the `mach_host_self()` port right.
    unsafe {
        let host = mach_host_self();
        let mut stats: libc::vm_statistics64 = std::mem::zeroed();
        let mut count = libc::HOST_VM_INFO64_COUNT;
        let kr = libc::host_statistics64(
            host,
            libc::HOST_VM_INFO64,
            (&mut stats as *mut libc::vm_statistics64).cast::<libc::integer_t>(),
            &mut count,
        );
        let _ = mach_port_deallocate(mach_task_self_, host);
        if kr != libc::KERN_SUCCESS {
            return None;
        }
        let page_bytes = (detect_page_size_bytes() as u64).max(4096);
        let reclaimable_pages = u64::from(stats.free_count)
            .saturating_add(u64::from(stats.inactive_count))
            .saturating_add(u64::from(stats.purgeable_count));
        let avail_mb = reclaimable_pages.saturating_mul(page_bytes) / (1024 * 1024);
        if avail_mb > 0 {
            let src = if cfg!(target_os = "ios") {
                "ios_mach_vm_statistics64"
            } else {
                "macos_mach_vm_statistics64"
            };
            Some((avail_mb, src))
        } else {
            None
        }
    }
}

#[cfg(target_os = "windows")]
fn detect_available_ram_mb() -> Option<(u64, &'static str)> {
    query_windows_memory_mb().map(|(_, avail)| (avail, "windows_global_memory_status_ex"))
}

#[cfg(not(any(
    target_os = "linux",
    target_os = "android",
    target_os = "macos",
    target_os = "ios",
    target_os = "windows"
)))]
fn detect_available_ram_mb() -> Option<(u64, &'static str)> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(total_mb: u64, avail_mb: u64, thermal: MobileThermalLevel) -> HardwareProfile {
        HardwareProfile {
            ram_total_mb: total_mb,
            ram_available_mb: avail_mb,
            ram_available_measured: true,
            cpu_cores: 8,
            thermal_level: thermal,
            perf_cpu_cores: 4,
            cpu_isa: "aarch64-neon-dotprod".to_string(),
            sme_svl_bytes: 0,
            page_size_bytes: 16_384,
            gpu_backend: "cpu-simd".to_string(),
            gpu_name: None,
            gpu_unified_memory: false,
            ram_measurement_source: "test_fixture".to_string(),
            thermal_measured: true,
            low_power_measured: false,
            gpus: Vec::new(),
            metal_working_set_mb: None,
        }
    }

    #[test]
    fn medgemma_e4b_fails_closed_on_low_ram_and_critical_thermal() {
        for (total, avail) in [
            (2_540, 1_500), // 2.48 GB Android emulator
            (4_096, 2_800), // 4 GB device
            (6_144, 4_200), // 6 GB device
            (8_192, 3_400), // 8 GB device under heavy memory pressure (< 3.5 GiB)
        ] {
            let cap =
                assess_medgemma_e4b_capability(total, avail, true, MobileThermalLevel::Nominal);
            assert!(
                !cap.supported,
                "expected fail-closed for ({total}, {avail})"
            );
            assert_eq!(
                cap.tier,
                MedGemmaE4bResidencyTier::UnsupportedInsufficientRam
            );
            assert_eq!(cap.recommended_context, 0);
            assert!(!medgemma_e4b_fits_budget(
                2_000_000_000,
                &profile(total, avail, MobileThermalLevel::Nominal),
            ));
        }

        let critical =
            assess_medgemma_e4b_capability(16_384, 10_000, true, MobileThermalLevel::Critical);
        assert!(!critical.supported);
        assert_eq!(
            critical.tier,
            MedGemmaE4bResidencyTier::UnsupportedThermalCritical
        );
        assert_eq!(critical.recommended_context, 0);

        // Unmeasured available RAM (`ram_available_measured == false`) MUST fail closed even
        // when nominal/estimated RAM numbers look like 8 GB, 12 GB, or 16 GB flagships.
        for (total, avail, thermal) in [
            (8_192, 5_000, MobileThermalLevel::Nominal),
            (12_288, 8_000, MobileThermalLevel::Fair),
            (16_384, 12_000, MobileThermalLevel::Serious),
        ] {
            let unmeasured = assess_medgemma_e4b_capability(total, avail, false, thermal);
            assert!(
                !unmeasured.supported,
                "unmeasured RAM must never report medgemma_e4b supported: ({total}, {avail})"
            );
            assert!(!unmeasured.ram_available_measured);
            assert_eq!(
                unmeasured.tier,
                MedGemmaE4bResidencyTier::UnsupportedInsufficientRam
            );
            assert_eq!(unmeasured.recommended_context, 0);
            assert!(!unmeasured.allow_multimodal_encoders);

            let mut unmeasured_profile = profile(total, avail, thermal);
            unmeasured_profile.ram_available_measured = false;
            assert!(!probe_medgemma_e4b_capability(&unmeasured_profile).supported);
            assert!(!medgemma_e4b_fits_budget(
                1_500 * 1024 * 1024,
                &unmeasured_profile
            ));
        }
    }

    #[test]
    fn medgemma_e4b_tiers_8gb_swap_and_12gb_16gb_full_resident() {
        // 8 GB phone (7.48 GiB physical, 4.2 GiB available) -> SingleResidentSwap + TurboQuantK3V2
        let cap_8g =
            probe_medgemma_e4b_capability(&profile(7_660, 4_300, MobileThermalLevel::Nominal));
        assert!(cap_8g.supported);
        assert_eq!(cap_8g.tier, MedGemmaE4bResidencyTier::SingleResidentSwap);
        assert!(cap_8g.requires_single_resident_swap);
        assert!(!cap_8g.allow_multimodal_encoders);
        assert_eq!(cap_8g.recommended_context, 8_192);
        assert_eq!(cap_8g.kv_precision, KvPrecision::TurboQuantK3V2);

        // 12 GB phone with >= 5.5 GiB headroom -> FullResident
        let cap_12g =
            probe_medgemma_e4b_capability(&profile(11_724, 6_400, MobileThermalLevel::Nominal));
        assert!(cap_12g.supported);
        assert_eq!(cap_12g.tier, MedGemmaE4bResidencyTier::FullResident);
        assert!(!cap_12g.requires_single_resident_swap);
        assert!(cap_12g.allow_multimodal_encoders);
        assert_eq!(cap_12g.recommended_context, 16_384);

        // 16 GB phone -> FullResident 32K, halved to 16K under Serious thermal
        let cap_16g =
            probe_medgemma_e4b_capability(&profile(16_384, 9_000, MobileThermalLevel::Nominal));
        assert_eq!(cap_16g.recommended_context, 32_768);
        let cap_16g_serious =
            probe_medgemma_e4b_capability(&profile(16_384, 9_000, MobileThermalLevel::Serious));
        assert!(cap_16g_serious.supported);
        assert_eq!(cap_16g_serious.recommended_context, 16_384);
        assert!(!cap_16g_serious.allow_multimodal_encoders);

        // 12 GB phone under transient memory pressure steps down to SingleResidentSwap
        let cap_12g_pressure =
            probe_medgemma_e4b_capability(&profile(12_288, 3_800, MobileThermalLevel::Nominal));
        assert!(cap_12g_pressure.supported);
        assert_eq!(
            cap_12g_pressure.tier,
            MedGemmaE4bResidencyTier::SingleResidentSwap
        );
        assert!(cap_12g_pressure.requires_single_resident_swap);
        assert_eq!(cap_12g_pressure.recommended_context, 4_096);

        // Budget check enforces safety reserve
        let p = profile(8_192, 4_096, MobileThermalLevel::Nominal);
        assert!(medgemma_e4b_fits_budget(3_500 * 1024 * 1024, &p));
        assert!(!medgemma_e4b_fits_budget(3_900 * 1024 * 1024, &p));
    }

    #[test]
    fn medgemma_e4b_fits_budget_overflow_fails_closed() {
        let max_ram = profile(u64::MAX, u64::MAX, MobileThermalLevel::Nominal);
        assert!(!medgemma_e4b_fits_budget(u64::MAX, &max_ram));
        assert!(!medgemma_e4b_fits_budget(1_024, &max_ram));

        let real_ram = profile(16_384, 12_000, MobileThermalLevel::Nominal);
        assert!(!medgemma_e4b_fits_budget(u64::MAX, &real_ram));
        assert!(!medgemma_e4b_fits_budget(
            u64::MAX - MEDGEMMA_E4B_SAFETY_RESERVE_BYTES + 1,
            &real_ram
        ));
    }

    #[test]
    fn live_probe_hardware_measures_real_os_ram_pcores_and_turboquant_tiers() {
        let hw = probe_hardware();
        assert!(hw.ram_total_mb >= 512, "expected real total RAM >= 512 MiB");
        assert!(
            hw.ram_available_mb > 0 && hw.ram_available_mb <= hw.ram_total_mb,
            "available RAM ({}) must be in (0, {}]",
            hw.ram_available_mb,
            hw.ram_total_mb
        );
        #[cfg(any(target_os = "macos", target_os = "linux", target_os = "android"))]
        {
            assert!(
                hw.ram_available_measured,
                "expected direct OS available RAM measurement (source={})",
                hw.ram_measurement_source
            );
            assert_ne!(hw.ram_measurement_source, "fallback_55pct_estimate");
        }
        assert!(hw.perf_cpu_cores >= 1 && hw.perf_cpu_cores <= hw.cpu_cores);
        assert!(hw.page_size_bytes >= 4096 && hw.page_size_bytes.is_power_of_two());
        assert!(!hw.cpu_isa.is_empty());

        // Constrained 4 GB / thermal-throttled mobile picks TurboQuantK3V2 for LFM3 builder,
        // while FunctionGemma 270M single-head MQA stays on Q8_0.
        let (ctx_4g, kv_4g) = mobile_recommended_context_and_kv(
            2_400,
            "lfm3-1.7b-gsq-1gb",
            MobileThermalLevel::Nominal,
        );
        assert_eq!(ctx_4g, 8_192);
        assert_eq!(kv_4g, KvPrecision::TurboQuantK3V2);

        let (ctx_8g_serious, kv_8g_serious) = mobile_recommended_context_and_kv(
            6_000,
            "lfm3-1.7b-gsq-1gb",
            MobileThermalLevel::Serious,
        );
        assert_eq!(ctx_8g_serious, 8_192);
        assert_eq!(kv_8g_serious, KvPrecision::TurboQuantK3V2);

        let (_, kv_12g) = mobile_recommended_context_and_kv(
            6_400,
            "lfm3-1.7b-gsq-1gb",
            MobileThermalLevel::Nominal,
        );
        assert_eq!(kv_12g, KvPrecision::RotatedQ4_0);

        let (_, kv_router) = mobile_recommended_context_and_kv(
            2_000,
            "functiongemma-270m-it-ud-q6k-xl",
            MobileThermalLevel::Nominal,
        );
        assert_eq!(kv_router, KvPrecision::Q8_0);
    }

    #[test]
    fn mobile_apple_silicon_and_ios_missing_wired_or_jetsam_keep_vram_free_unmeasured() {
        let mut gpus = Vec::new();
        let mut working_set = Some(123);
        probe_apple_silicon_with_limits(
            "macos",
            "aarch64",
            &mut gpus,
            &mut working_set,
            "Apple M2",
            16_384,
            10_000,
            true,
            None,
            None,
        );
        assert_eq!(working_set, None);
        assert_eq!(gpus.len(), 1);
        assert_eq!(gpus[0].vram_free_mb, 0);
        assert!(!gpus[0].vram_free_measured);

        gpus.clear();
        probe_apple_silicon_with_limits(
            "macos",
            "aarch64",
            &mut gpus,
            &mut working_set,
            "Apple M2",
            16_384,
            10_000,
            false,
            Some(12_288),
            None,
        );
        assert_eq!(working_set, Some(12_288));
        assert_eq!(gpus[0].vram_free_mb, 0);
        assert!(!gpus[0].vram_free_measured);

        gpus.clear();
        probe_apple_silicon_with_limits(
            "ios",
            "aarch64",
            &mut gpus,
            &mut working_set,
            "Apple A17 Pro",
            8_192,
            4_000,
            true,
            None,
            None,
        );
        assert_eq!(working_set, None);
        assert_eq!(gpus[0].vram_free_mb, 0);
        assert!(!gpus[0].vram_free_measured);

        gpus.clear();
        probe_apple_silicon_with_limits(
            "ios",
            "aarch64",
            &mut gpus,
            &mut working_set,
            "Apple A17 Pro",
            8_192,
            5_000,
            true,
            None,
            Some(3_400),
        );
        assert_eq!(working_set, Some(3_400));
        assert_eq!(gpus[0].vram_free_mb, 3_400);
        assert!(gpus[0].vram_free_measured);
    }

    #[test]
    fn medgemma_e4b_with_thermal_provenance_rejects_unmeasured_thermal() {
        for (total, avail) in [(8_192, 5_000), (12_288, 8_000), (16_384, 12_000)] {
            let unmeasured = assess_medgemma_e4b_capability_with_thermal_provenance(
                total,
                avail,
                true,
                MobileThermalLevel::Nominal,
                false,
            );
            assert!(
                !unmeasured.supported,
                "unmeasured thermal must fail closed for ({total}, {avail}): {unmeasured:?}"
            );
            assert_eq!(unmeasured.recommended_context, 0);
            assert!(!unmeasured.allow_multimodal_encoders);
            assert!(unmeasured.reason.contains("thermal posture is unmeasured"));

            let measured = assess_medgemma_e4b_capability_with_thermal_provenance(
                total,
                avail,
                true,
                MobileThermalLevel::Nominal,
                true,
            );
            assert!(measured.supported);
            assert!(measured.recommended_context > 0);
        }
    }

    #[test]
    fn resident_weights_credit_avoids_double_charge_and_fails_closed_below_floor() {
        // iOS 26/27 iPhone 18 Pro (12 GB, 1,114 MiB remaining after 955 MiB weights loaded):
        // credits 955 MiB back -> 2,069 MiB so KV fit does not double-subtract weights.
        assert_eq!(apply_resident_weights_credit_mb(1_114, 12_288, 955), 2_069);

        // Exact safety boundary (384 MiB remaining): credit still applies cleanly.
        assert_eq!(
            apply_resident_weights_credit_mb(RESIDENT_POST_LOAD_MIN_HEADROOM_MB, 8_192, 955),
            RESIDENT_POST_LOAD_MIN_HEADROOM_MB + 955
        );

        // Dangerously low remaining headroom (< 384 MiB): MUST fail closed with ZERO credit.
        assert_eq!(apply_resident_weights_credit_mb(383, 8_192, 955), 383);
        assert_eq!(apply_resident_weights_credit_mb(256, 4_096, 955), 256);
        assert_eq!(apply_resident_weights_credit_mb(0, 4_096, 955), 0);

        // Clamped to total RAM when non-zero.
        assert_eq!(apply_resident_weights_credit_mb(3_500, 4_096, 955), 4_096);

        // Zero credit is a no-op; RAII guard sets & restores cleanly.
        assert_eq!(apply_resident_weights_credit_mb(1_114, 12_288, 0), 1_114);
        assert_eq!(RESIDENT_WEIGHTS_CREDIT_MB.with(std::cell::Cell::get), 0);
        {
            let _g1 = ResidentWeightsCreditGuard::enter(954 * 1024 * 1024, false);
            assert_eq!(RESIDENT_WEIGHTS_CREDIT_MB.with(std::cell::Cell::get), 954);
            {
                // Mmap weights receive zero credit (not pre-allocated as dirty heap).
                let _g2 = ResidentWeightsCreditGuard::enter(954 * 1024 * 1024, true);
                assert_eq!(RESIDENT_WEIGHTS_CREDIT_MB.with(std::cell::Cell::get), 0);
            }
            assert_eq!(RESIDENT_WEIGHTS_CREDIT_MB.with(std::cell::Cell::get), 954);
        }
        assert_eq!(RESIDENT_WEIGHTS_CREDIT_MB.with(std::cell::Cell::get), 0);
    }
}
