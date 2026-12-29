//! Live Device Model-Compatibility Checker for `selfware-mobile`.
//!
//! Probes live device metrics (system RAM or physical iOS Jetsam `os_proc_available_memory()`,
//! free filesystem storage via `statvfs`, SoC/accelerator capabilities, and thermal state)
//! and evaluates all 10 pinned catalog artifacts across the `4 GB` small-model tier,
//! `27 B` / `Inkling-2-Mini` cohort models, and `unsloth/medgemma-2-E4B-it-GGUF` variants
//! (`UD-Q4_K_XL`, `UD-Q3_K_XL`, `UD-Q2_K_XL`, `UD-IQ2_M`, and `mmproj-F16.gguf`).

#[cfg(unix)]
use std::ffi::CString;
use std::fs::{self, OpenOptions};
use std::io::BufReader;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::engine::gguf_preflight::{inspect_gguf_reader, GgufPreflight, KvCacheDtype};
use crate::engine::{
    assess_medgemma_e4b_capability_with_thermal_provenance, detect_cpu_isa, host_has_arm64_sme2,
    ios_available_memory_mb, MedGemmaE4bCapability, MedGemmaE4bResidencyTier, MobileThermalLevel,
    VulkanComputeBackend, VulkanProbeStatus,
};
use crate::health_diagnostics::MedGemmaCapabilityGate;
use crate::neural::{is_runtime_ios_simulator, read_host_available_ram_mb, EnergyThermalSnapshot};
use crate::privacy::{
    pinned_model_filename, verify_model_file, PinnedModelArtifact, INKLING_2_MINI_PINNED_MODEL_ID,
    MEDGEMMA_E4B_IQ2_M_MODEL_ID, MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID, MEDGEMMA_E4B_Q2_K_XL_MODEL_ID,
    MEDGEMMA_E4B_Q3_K_XL_MODEL_ID, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID, PINNED_MOBILE_MODELS,
};
use crate::voice_router::{MobileDeviceProfile, MobilePlatform, ThermalState};

/// Default context window length (tokens) when `context_len == 0` is supplied.
pub const DEFAULT_COMPAT_CONTEXT_LEN: usize = 4_096;

/// Available RAM margin (MiB) below which a runnable model is classified as `tight`.
pub const RAM_TIGHT_MARGIN_MB: u64 = 384;

/// Minimum free disk reserve (MiB) kept above an uncached GGUF artifact's size.
pub const STORAGE_SAFETY_RESERVE_MB: u64 = 512;

/// Additional free disk margin (MiB) below which an uncached model is downgraded to `tight`.
pub const STORAGE_TIGHT_MARGIN_MB: u64 = 512;

/// Resident memory delta (MiB) added by `mmproj-F16.gguf` (`945 MiB` weights + `160 MiB` scratch).
pub const MMPROJ_F16_RAM_DELTA_MB: u64 = 1_105;

/// Co-resident working-set RAM (MiB) required to run `UD-Q4_K_XL` + `mmproj-F16.gguf` + reserve.
pub const MMPROJ_CORESIDENT_TOTAL_RAM_MB: u64 = 4_956;

/// Compatibility classification for a pinned mobile model on the probed device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelCompatibilityStatus {
    /// Device has comfortable RAM/Jetsam, free storage, and thermal headroom.
    Compatible,
    /// Model is runnable with tight headroom, `SingleResidentSwap` eviction,
    /// low post-download storage margin, or `Serious` thermal throttling.
    Tight,
    /// Device fails closed (insufficient RAM/Jetsam, `ios_simulator`, `Critical` thermal,
    /// insufficient storage, corrupt artifact, or `mmproj-F16.gguf` disallowed).
    Incompatible,
}

fn serialize_residency_pascal<S>(
    tier: &MedGemmaE4bResidencyTier,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    serializer.serialize_str(MedGemmaCapabilityGate::residency_label(*tier))
}

fn deserialize_residency_pascal_or_snake<'de, D>(
    deserializer: D,
) -> Result<MedGemmaE4bResidencyTier, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = String::deserialize(deserializer)?;
    match raw.as_str() {
        "UnsupportedInsufficientRam" | "unsupported_insufficient_ram" => {
            Ok(MedGemmaE4bResidencyTier::UnsupportedInsufficientRam)
        }
        "UnsupportedThermalCritical" | "unsupported_thermal_critical" => {
            Ok(MedGemmaE4bResidencyTier::UnsupportedThermalCritical)
        }
        "SingleResidentSwap" | "single_resident_swap" => {
            Ok(MedGemmaE4bResidencyTier::SingleResidentSwap)
        }
        "FullResident" | "full_resident" => Ok(MedGemmaE4bResidencyTier::FullResident),
        other => Err(serde::de::Error::custom(format!(
            "unknown MedGemmaE4bResidencyTier '{other}'"
        ))),
    }
}

/// Live or overridden hardware metrics reported by the compatibility checker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCompatibilityMetrics {
    /// Effective normalized platform (`android`, `android_emulator`, `ios`, `ios_simulator`, `macos`, `linux`).
    pub platform: String,
    /// Total physical RAM reported by device/host in MiB.
    pub total_ram_mb: u64,
    /// Effective available RAM headroom in MiB (`None` on `ios_simulator` or unknown physical iOS Jetsam).
    pub available_ram_mb: Option<u64>,
    /// Physical iOS Jetsam per-process available memory ceiling in MiB (`os_proc_available_memory()`).
    pub jetsam_ceiling_mb: Option<u64>,
    /// Whether `available_ram_mb` / `jetsam_ceiling_mb` came from a verified OS memory measurement.
    #[serde(default)]
    pub ram_available_measured: bool,
    /// Live or overridden free storage on the target filesystem in MiB (always a non-negative integer).
    pub free_storage_mb: u64,
    /// Probed SoC / machine / board identifier when available.
    pub soc: Option<String>,
    /// Detected hardware/SIMD accelerators (e.g., `["aarch64-neon-dotprod", "apple_metal"]`).
    pub accelerators: Vec<String>,
    /// Normalized thermal state (`nominal`, `fair`, `serious`, `critical`).
    pub thermal_state: ThermalState,
    /// Whether `thermal_state` came from a verified OS thermal sensor measurement.
    #[serde(default)]
    pub thermal_measured: bool,
    /// MedGemma 2 E4B residency tier serialized in PascalCase (`SingleResidentSwap`, `FullResident`, etc.).
    #[serde(
        serialize_with = "serialize_residency_pascal",
        deserialize_with = "deserialize_residency_pascal_or_snake"
    )]
    pub medgemma_residency_tier: MedGemmaE4bResidencyTier,
}

/// Per-model compatibility evaluation entry matching `PROJECT.md § Interface Contracts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCompatibilityEntry {
    /// Canonical model identifier.
    pub model_id: String,
    /// Exact pinned GGUF filename.
    pub filename: String,
    /// Model cohort tier (`4gb_router`, `4gb_builder`, `4gb_builder_slq`, `27b_ternary`, `moe_benchmark`, `medgemma_e4b`, `medgemma_e4b_mmproj`).
    pub tier: String,
    /// Exact pinned GGUF byte size.
    pub size_bytes: u64,
    /// Estimated resident working-set RAM in MiB at `context_len`.
    pub estimated_ram_mb: u64,
    /// Disk storage required for download + reserve in MiB.
    pub storage_required_mb: u64,
    /// Honest compatibility classification (`compatible`, `tight`, or `incompatible`).
    pub status: ModelCompatibilityStatus,
    /// Non-empty human-readable hardware, Jetsam, storage, thermal, and residency reasons.
    pub reasons: Vec<String>,
    /// Whether the exact pinned filename exists as a regular file in `models_dir`.
    pub cached_on_disk: bool,
    /// Whether on-disk artifact passed exact byte-size + streaming SHA-256 verification.
    pub sha256_verified: bool,
    /// Enforced mobile role policy (`P1`: router-only, bounded-edit, parity-gated SLQ, or no agent onboarding).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_policy: Option<crate::neural::MobileModelRolePolicy>,
}

/// Complete compatibility report returned by [`evaluate_model_compatibility`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCompatibilityReport {
    /// Probed or overridden device metrics.
    pub device_metrics: DeviceCompatibilityMetrics,
    /// Evaluated compatibility records for all 10 pinned `4 GB`, `27 B`, `Inkling-2-Mini`, and `MedGemma 2 E4B` artifacts.
    pub models: Vec<ModelCompatibilityEntry>,
}

/// Optional JSON override payload accepted by `sw_mobile_evaluate_model_compatibility_json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatibilityProbeOverride {
    /// Explicit platform override (`android`, `android_emulator`, `ios`, `ios_simulator`, `macos`, `linux`).
    #[serde(default)]
    pub platform: Option<String>,
    /// Optional device model label for diagnostic clarity.
    #[serde(default)]
    pub device_model: Option<String>,
    /// Override total physical RAM in MiB.
    #[serde(default)]
    pub total_ram_mb: Option<u64>,
    /// Override available RAM headroom in MiB.
    #[serde(default)]
    pub available_ram_mb: Option<u64>,
    /// Override physical iOS Jetsam ceiling in MiB.
    #[serde(default, alias = "jetsam_available_ram_mb")]
    pub jetsam_ceiling_mb: Option<u64>,
    /// Explicit measurement provenance for caller-supplied `available_ram_mb`.
    #[serde(default, alias = "ram_measured")]
    pub ram_available_measured: Option<bool>,
    /// Explicit measurement provenance for caller-supplied `jetsam_ceiling_mb` / `jetsam_available_ram_mb`.
    #[serde(default, alias = "jetsam_measured")]
    pub jetsam_available_measured: Option<bool>,
    /// Override free filesystem storage in MiB.
    #[serde(default)]
    pub free_storage_mb: Option<u64>,
    /// Override SoC identifier string.
    #[serde(default, alias = "soc_or_platform")]
    pub soc: Option<String>,
    /// Override detected accelerator tags.
    #[serde(default)]
    pub accelerators: Option<Vec<String>>,
    /// Override thermal state (`nominal`, `fair`/`light`, `moderate`/`serious`/`severe`, `critical`).
    #[serde(default, alias = "thermal_status")]
    pub thermal_state: Option<String>,
    /// Explicit measurement provenance for caller-supplied `thermal_state`.
    #[serde(default)]
    pub thermal_measured: Option<bool>,
    /// Explicit simulator override flag.
    #[serde(default)]
    pub is_simulator: Option<bool>,
    /// Optional toggle to skip slow multi-GB SHA-256 hashing when scanning cached files (`default = true`).
    /// Never sets `sha256_verified = true` without running `verify_model_file`.
    #[serde(default)]
    pub verify_sha256: Option<bool>,
    /// When `Some(true)`, marks this override as a live local-device telemetry probe (e.g.
    /// Android `buildCompatibilityProbeOverrideJson(context, modelsDir)`) rather than a
    /// synthetic cross-device "what-if" profile comparison, so active local memory-pressure
    /// or Critical-thermal latches continue clamping `available_ram_mb` / `jetsam_ceiling_mb`.
    #[serde(default)]
    pub bind_local_posture: Option<bool>,
}

/// Probe free filesystem storage in MiB for `path` (walking `.ancestors()` to an existing directory).
///
/// Uses `libc::statvfs` (`f_bavail * f_frsize / 1 MiB`) on Unix targets and returns `None` on
/// non-Unix targets or if `statvfs` fails.
pub fn probe_free_storage_mb(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;

        let target = path
            .ancestors()
            .find(|candidate| !candidate.as_os_str().is_empty() && candidate.exists())?;
        let c_path = CString::new(target.as_os_str().as_bytes()).ok()?;
        // SAFETY: `libc::statvfs` initializes `stat` when returning `0` on a valid NUL-terminated path.
        let mut stat: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut stat) };
        if rc != 0 {
            return None;
        }
        let block_size = if stat.f_frsize > 0 {
            stat.f_frsize as u128
        } else {
            stat.f_bsize as u128
        };
        let avail_bytes = (stat.f_bavail as u128).saturating_mul(block_size);
        let avail_mb = avail_bytes / (1024 * 1024);
        u64::try_from(avail_mb).ok()
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// Probe the host SoC / machine identifier without spawning external commands.
pub fn probe_soc_name() -> Option<String> {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        fn sysctl_string(name: &str) -> Option<String> {
            let c_name = CString::new(name).ok()?;
            let mut size: usize = 0;
            // SAFETY: First `sysctlbyname` call queries required buffer length in `size`.
            let rc = unsafe {
                libc::sysctlbyname(
                    c_name.as_ptr(),
                    std::ptr::null_mut(),
                    &mut size,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if rc != 0 || size == 0 {
                return None;
            }
            let mut buf = vec![0u8; size];
            // SAFETY: `buf` is allocated with `size` bytes returned by `sysctlbyname`.
            let rc2 = unsafe {
                libc::sysctlbyname(
                    c_name.as_ptr(),
                    buf.as_mut_ptr().cast::<libc::c_void>(),
                    &mut size,
                    std::ptr::null_mut(),
                    0,
                )
            };
            if rc2 != 0 {
                return None;
            }
            let valid_len = size.min(buf.len());
            let raw = std::str::from_utf8(&buf[..valid_len]).ok()?;
            let trimmed = raw.trim_end_matches('\0').trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }

        #[cfg(target_os = "macos")]
        {
            sysctl_string("machdep.cpu.brand_string").or_else(|| sysctl_string("hw.model"))
        }
        #[cfg(target_os = "ios")]
        {
            sysctl_string("hw.machine").or_else(|| sysctl_string("hw.model"))
        }
    }
    #[cfg(any(target_os = "android", target_os = "linux"))]
    {
        for dt_path in [
            "/proc/device-tree/model",
            "/proc/device-tree/soc/compatible",
        ] {
            if let Ok(bytes) = fs::read(dt_path) {
                let first = bytes.split(|&b| b == 0).next().unwrap_or(&bytes);
                if let Ok(s) = std::str::from_utf8(first) {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        return Some(trimmed.to_string());
                    }
                }
            }
        }
        if let Ok(cpuinfo) = fs::read_to_string("/proc/cpuinfo") {
            for line in cpuinfo.lines() {
                if let Some(rest) = line.strip_prefix("Hardware") {
                    if let Some((_, val)) = rest.split_once(':') {
                        let trimmed = val.trim();
                        if !trimmed.is_empty() {
                            return Some(trimmed.to_string());
                        }
                    }
                }
            }
        }
        None
    }
    #[cfg(not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "android",
        target_os = "linux"
    )))]
    {
        None
    }
}

/// Probe active CPU SIMD and GPU compute accelerators for the normalized platform.
pub fn probe_accelerators(platform: &str, profile: &MobileDeviceProfile) -> Vec<String> {
    let mut accels = Vec::new();
    let isa = detect_cpu_isa().label().to_string();
    accels.push(isa);
    if host_has_arm64_sme2() && !accels.iter().any(|a| a == "arm64_sme2") {
        accels.push("arm64_sme2".to_string());
    }
    if (platform == "ios" || platform == "macos") && profile.has_metal {
        accels.push("apple_metal".to_string());
    }
    if platform.starts_with("android") {
        let vulkan_ready = profile.has_vulkan
            || matches!(
                VulkanComputeBackend::probe(),
                VulkanProbeStatus::Available(devs)
                    if devs.iter().any(|d| d.supports_selfware_compute(false))
            );
        if vulkan_ready {
            accels.push("vulkan_compute".to_string());
        }
    }
    accels
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CatalogModelCohort {
    Small4GbOrLarge {
        tier: &'static str,
        base_ram_mb: u64,
        kv_per_4k_mb: u64,
        max_ctx: usize,
    },
    MedGemmaDecoder {
        base_ram_mb: u64,
        kv_per_4k_mb: u64,
    },
    MedGemmaMmproj,
}

fn cohort_for_model(model_id: &str) -> CatalogModelCohort {
    match model_id {
        "functiongemma-270m-it" => CatalogModelCohort::Small4GbOrLarge {
            tier: "4gb_router",
            base_ram_mb: 755,
            kv_per_4k_mb: 6,
            max_ctx: 32_768,
        },
        "lfm3-1.7b-gsq-1gb" => CatalogModelCohort::Small4GbOrLarge {
            tier: "4gb_builder",
            base_ram_mb: 1_510,
            kv_per_4k_mb: 16,
            max_ctx: 32_768,
        },
        "lfm3-1.7b-gsq-slq" => CatalogModelCohort::Small4GbOrLarge {
            tier: "4gb_builder_slq",
            base_ram_mb: 2_070,
            kv_per_4k_mb: 16,
            max_ctx: 32_768,
        },
        "ternary-bonsai-2.5-27b-ptq1" => CatalogModelCohort::Small4GbOrLarge {
            tier: "27b_ternary",
            base_ram_mb: 6_584,
            kv_per_4k_mb: 48,
            max_ctx: 32_768,
        },
        INKLING_2_MINI_PINNED_MODEL_ID => CatalogModelCohort::Small4GbOrLarge {
            tier: "moe_benchmark",
            base_ram_mb: 10_000,
            kv_per_4k_mb: 64,
            max_ctx: 32_768,
        },
        MEDGEMMA_E4B_Q4_K_XL_MODEL_ID => CatalogModelCohort::MedGemmaDecoder {
            base_ram_mb: 3_467,
            kv_per_4k_mb: 38,
        },
        MEDGEMMA_E4B_Q3_K_XL_MODEL_ID => CatalogModelCohort::MedGemmaDecoder {
            base_ram_mb: 2_925,
            kv_per_4k_mb: 38,
        },
        MEDGEMMA_E4B_Q2_K_XL_MODEL_ID => CatalogModelCohort::MedGemmaDecoder {
            base_ram_mb: 2_464,
            kv_per_4k_mb: 38,
        },
        MEDGEMMA_E4B_IQ2_M_MODEL_ID => CatalogModelCohort::MedGemmaDecoder {
            base_ram_mb: 2_320,
            kv_per_4k_mb: 38,
        },
        MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID => CatalogModelCohort::MedGemmaMmproj,
        _ => CatalogModelCohort::Small4GbOrLarge {
            tier: "custom",
            base_ram_mb: 1_510,
            kv_per_4k_mb: 16,
            max_ctx: 32_768,
        },
    }
}

fn parse_thermal_str(raw: &str) -> Result<ThermalState, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "nominal" | "none" | "normal" => Ok(ThermalState::Nominal),
        "fair" | "light" => Ok(ThermalState::Fair),
        "moderate" | "serious" | "severe" => Ok(ThermalState::Serious),
        "critical" | "emergency" | "shutdown" => Ok(ThermalState::Critical),
        other => Err(format!("invalid thermal_state '{other}'")),
    }
}

fn to_mobile_thermal_level(state: ThermalState) -> MobileThermalLevel {
    match state {
        ThermalState::Nominal => MobileThermalLevel::Nominal,
        ThermalState::Fair => MobileThermalLevel::Fair,
        ThermalState::Serious => MobileThermalLevel::Serious,
        ThermalState::Critical => MobileThermalLevel::Critical,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NormalizedPlatform {
    Ios,
    IosSimulator,
    Android,
    AndroidEmulator,
    MacOs,
    Linux,
}

pub(crate) fn parse_normalized_platform(raw: &str) -> Result<NormalizedPlatform, String> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return Err("platform override must not be empty".to_string());
    }
    let tokens: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();

    let is_sim = tokens.iter().any(|&t| t == "simulator" || t == "sim");
    let is_emu = tokens.iter().any(|&t| t == "emulator" || t == "emu");
    let is_apple_mobile = tokens.iter().any(|&t| {
        t == "ios"
            || t == "ipados"
            || t == "ipad"
            || t == "iphone"
            || (t.starts_with("ios") && t[3..].chars().all(|c| c.is_ascii_digit()))
            || (t.starts_with("ipados") && t[6..].chars().all(|c| c.is_ascii_digit()))
            || (t.starts_with("ipad") && t[4..].chars().all(|c| c.is_ascii_digit()))
            || (t.starts_with("iphone") && t[6..].chars().all(|c| c.is_ascii_digit()))
    });
    let is_android = tokens.iter().any(|&t| {
        t == "android" || (t.starts_with("android") && t[7..].chars().all(|c| c.is_ascii_digit()))
    });
    let is_macos = tokens.iter().any(|&t| t == "macos" || t == "darwin")
        || tokens.windows(2).any(|w| w == ["mac", "os"]);
    let is_linux = tokens.contains(&"linux");

    let family_count =
        u8::from(is_apple_mobile) + u8::from(is_android) + u8::from(is_macos) + u8::from(is_linux);
    if family_count > 1 {
        return Err(format!("unsupported platform override '{lower}'"));
    }

    if is_apple_mobile {
        if is_emu {
            return Err(format!("unsupported platform override '{lower}'"));
        }
        return Ok(if is_sim {
            NormalizedPlatform::IosSimulator
        } else {
            NormalizedPlatform::Ios
        });
    }
    if is_android {
        if is_sim {
            return Err(format!("unsupported platform override '{lower}'"));
        }
        return Ok(if is_emu {
            NormalizedPlatform::AndroidEmulator
        } else {
            NormalizedPlatform::Android
        });
    }
    if is_macos {
        return Ok(NormalizedPlatform::MacOs);
    }
    if is_linux {
        return Ok(NormalizedPlatform::Linux);
    }
    Err(format!("unsupported platform override '{lower}'"))
}

fn resolve_platform_str(
    device_profile: &MobileDeviceProfile,
    energy_snapshot: Option<&EnergyThermalSnapshot>,
    probe_override: &CompatibilityProbeOverride,
) -> Result<String, String> {
    let runtime_sim = is_runtime_ios_simulator();
    let override_sim = probe_override.is_simulator == Some(true);
    let snapshot_sim = energy_snapshot.and_then(|s| s.is_simulator) == Some(true);

    if let Some(raw_plat) = probe_override.platform.as_deref() {
        return match parse_normalized_platform(raw_plat)? {
            NormalizedPlatform::IosSimulator => Ok("ios_simulator".to_string()),
            NormalizedPlatform::Ios => {
                let explicit_phys_override = probe_override.jetsam_ceiling_mb.is_some()
                    || probe_override.available_ram_mb.is_some();
                if runtime_sim || override_sim || (!explicit_phys_override && snapshot_sim) {
                    Ok("ios_simulator".to_string())
                } else {
                    Ok("ios".to_string())
                }
            }
            NormalizedPlatform::AndroidEmulator => Ok("android_emulator".to_string()),
            NormalizedPlatform::Android => {
                if override_sim {
                    Ok("android_emulator".to_string())
                } else {
                    Ok("android".to_string())
                }
            }
            NormalizedPlatform::MacOs => Ok("macos".to_string()),
            NormalizedPlatform::Linux => Ok("linux".to_string()),
        };
    }

    if runtime_sim || override_sim {
        return Ok("ios_simulator".to_string());
    }
    if snapshot_sim {
        return Ok(match device_profile.platform {
            MobilePlatform::Android => "android_emulator".to_string(),
            MobilePlatform::Ios | MobilePlatform::MacOsSimulator | MobilePlatform::LinuxHost => {
                "ios_simulator".to_string()
            }
        });
    }

    Ok(match device_profile.platform {
        MobilePlatform::Ios => "ios".to_string(),
        MobilePlatform::Android => "android".to_string(),
        MobilePlatform::MacOsSimulator => "macos".to_string(),
        MobilePlatform::LinuxHost => "linux".to_string(),
    })
}

/// Expected GGUF `general.architecture` identifiers for each pinned catalog model.
///
/// Any on-disk GGUF artifact whose parsed `general.architecture` is empty or outside the
/// supported architecture set for `model_id` fails closed (`ModelCompatibilityStatus::Incompatible`).
pub fn expected_gguf_architectures_for_model(model_id: &str) -> &'static [&'static str] {
    match model_id {
        "functiongemma-270m-it" => &["gemma3"],
        "lfm3-1.7b-gsq-1gb" | "lfm3-1.7b-gsq-slq" => &["lfm3", "lfm2"],
        "ternary-bonsai-2.5-27b-ptq1" => &["qwen35", "qwen3", "qwen2"],
        INKLING_2_MINI_PINNED_MODEL_ID => &["inkling2_loop", "inkling2"],
        MEDGEMMA_E4B_Q4_K_XL_MODEL_ID
        | MEDGEMMA_E4B_Q3_K_XL_MODEL_ID
        | MEDGEMMA_E4B_Q2_K_XL_MODEL_ID
        | MEDGEMMA_E4B_IQ2_M_MODEL_ID => &["gemma4"],
        MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID => &["clip", "gemma4"],
        _ => &["gemma3", "gemma4", "lfm3", "qwen35", "inkling2_loop"],
    }
}

/// Returns `true` iff `architecture` matches a supported GGUF `general.architecture` for `model_id`.
pub fn is_supported_gguf_architecture_for_model(model_id: &str, architecture: &str) -> bool {
    let norm = architecture.trim().to_ascii_lowercase();
    if norm.is_empty() || norm == "unknown" {
        return false;
    }
    expected_gguf_architectures_for_model(model_id)
        .iter()
        .any(|&expected| expected == norm)
}

#[derive(Debug)]
struct OnDiskVerification {
    cached_on_disk: bool,
    sha256_verified: bool,
    integrity_failed: bool,
    reasons: Vec<String>,
    preflight: Option<GgufPreflight>,
}

fn verify_cached_model_on_disk(
    spec: &PinnedModelArtifact,
    models_dir: Option<&Path>,
    verify_sha256: bool,
) -> OnDiskVerification {
    let Some(dir) = models_dir else {
        return OnDiskVerification {
            cached_on_disk: false,
            sha256_verified: false,
            integrity_failed: false,
            reasons: Vec::new(),
            preflight: None,
        };
    };

    let filename = pinned_model_filename(spec);
    let candidate = dir.join(filename);
    let sym_meta = match fs::symlink_metadata(&candidate) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return OnDiskVerification {
                cached_on_disk: false,
                sha256_verified: false,
                integrity_failed: false,
                reasons: Vec::new(),
                preflight: None,
            };
        }
        Err(e) => {
            return OnDiskVerification {
                cached_on_disk: false,
                sha256_verified: false,
                integrity_failed: true,
                reasons: vec![format!("failed to inspect artifact path {filename}: {e}")],
                preflight: None,
            };
        }
    };

    // Always gate symlinks and non-regular files BEFORE opening or calling GGUF preflight.
    if !sym_meta.file_type().is_file() {
        return OnDiskVerification {
            cached_on_disk: false,
            sha256_verified: false,
            integrity_failed: true,
            reasons: vec![format!(
                "refusing symlinked or non-regular model artifact '{filename}'"
            )],
            preflight: None,
        };
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW);
    }

    let file = match opts.open(&candidate) {
        Ok(f) => f,
        Err(e) => {
            return OnDiskVerification {
                cached_on_disk: false,
                sha256_verified: false,
                integrity_failed: true,
                reasons: vec![format!("refused opening artifact '{filename}': {e}")],
                preflight: None,
            };
        }
    };

    let meta = match file.metadata() {
        Ok(m) => m,
        Err(e) => {
            return OnDiskVerification {
                cached_on_disk: false,
                sha256_verified: false,
                integrity_failed: true,
                reasons: vec![format!("failed reading metadata for '{filename}': {e}")],
                preflight: None,
            };
        }
    };

    if !meta.file_type().is_file() {
        return OnDiskVerification {
            cached_on_disk: false,
            sha256_verified: false,
            integrity_failed: true,
            reasons: vec![format!("refusing non-regular model artifact '{filename}'")],
            preflight: None,
        };
    }

    let mut reasons = Vec::new();
    let mut integrity_failed = false;

    if meta.len() != spec.size_bytes {
        integrity_failed = true;
        reasons.push(format!(
            "on-disk size mismatch for '{filename}': got {} B, expected {} B",
            meta.len(),
            spec.size_bytes
        ));
    }

    let mut reader = BufReader::new(file);
    let preflight = match inspect_gguf_reader(&mut reader) {
        Ok(pf) => {
            if !is_supported_gguf_architecture_for_model(spec.model_id, &pf.architecture) {
                integrity_failed = true;
                let expected = expected_gguf_architectures_for_model(spec.model_id).join(", ");
                reasons.push(format!(
                    "unsupported or mismatched GGUF architecture '{}' for '{}' (expected one of: {expected})",
                    pf.architecture, spec.model_id
                ));
                None
            } else {
                Some(pf)
            }
        }
        Err(err) => {
            integrity_failed = true;
            reasons.push(format!(
                "GGUF header preflight failed for '{filename}': {err}"
            ));
            None
        }
    };

    let sha256_verified = if verify_sha256 && !integrity_failed {
        match verify_model_file(spec.model_id, &candidate) {
            Ok(_) => true,
            Err(err) => {
                integrity_failed = true;
                reasons.push(format!(
                    "SHA-256 verification failed for '{filename}': {err}"
                ));
                false
            }
        }
    } else {
        false
    };

    OnDiskVerification {
        cached_on_disk: true,
        sha256_verified,
        integrity_failed,
        reasons,
        preflight,
    }
}

/// Evaluate live device compatibility across all 10 pinned catalog models (`4 GB`, `27 B`,
/// `Inkling-2-Mini`, and `MedGemma 2 E4B` variants including `mmproj-F16.gguf`).
pub fn evaluate_model_compatibility(
    device_profile: &MobileDeviceProfile,
    energy_snapshot: Option<&EnergyThermalSnapshot>,
    vault_root: &Path,
    probe_override: &CompatibilityProbeOverride,
    models_dir: Option<&Path>,
    context_len: usize,
) -> Result<ModelCompatibilityReport, String> {
    let platform = resolve_platform_str(device_profile, energy_snapshot, probe_override)?;

    let (thermal_state, thermal_measured) = if let Some(raw_therm) =
        probe_override.thermal_state.as_deref()
    {
        let trimmed = raw_therm.trim();
        if trimmed.eq_ignore_ascii_case("unmeasured") || trimmed.eq_ignore_ascii_case("unknown") {
            (device_profile.thermal_state, false)
        } else {
            (
                parse_thermal_str(trimmed)?,
                probe_override.thermal_measured == Some(true),
            )
        }
    } else if let Some(lvl) =
        energy_snapshot.and_then(EnergyThermalSnapshot::measured_thermal_level)
    {
        let parsed = match lvl {
            0 => ThermalState::Nominal,
            1 => ThermalState::Fair,
            2 => ThermalState::Serious,
            _ => ThermalState::Critical,
        };
        (parsed, true)
    } else {
        (
            device_profile.thermal_state,
            device_profile.thermal_measured,
        )
    };

    let total_ram_mb = probe_override
        .total_ram_mb
        .unwrap_or(device_profile.total_ram_mb);

    let (jetsam_ceiling_mb, available_ram_mb, ram_available_measured) =
        if platform == "ios_simulator" {
            (None, None, false)
        } else if platform == "ios" {
            if let Some(ov_jetsam) = probe_override.jetsam_ceiling_mb {
                let measured = probe_override.jetsam_available_measured == Some(true);
                (Some(ov_jetsam), Some(ov_jetsam), measured)
            } else if let Some(ov_avail) = probe_override.available_ram_mb {
                let _ = ov_avail;
                (None, Some(ov_avail), false)
            } else if probe_override.total_ram_mb.is_some() {
                (None, None, false)
            } else if let Some(snap_jetsam) =
                energy_snapshot.and_then(EnergyThermalSnapshot::measured_jetsam_available_ram_mb)
            {
                (Some(snap_jetsam), Some(snap_jetsam), true)
            } else if energy_snapshot.is_some_and(|s| {
                s.jetsam_available_ram_mb.is_some() || s.available_ram_mb.is_some()
            }) {
                (None, None, false)
            } else {
                let live_jetsam = ios_available_memory_mb();
                (live_jetsam, live_jetsam, live_jetsam.is_some())
            }
        } else if let Some(override_avail) = probe_override.available_ram_mb {
            let measured = probe_override.ram_available_measured == Some(true);
            (None, Some(override_avail), measured)
        } else if probe_override.total_ram_mb.is_some() {
            (None, None, false)
        } else if let Some(snap_avail) =
            energy_snapshot.and_then(EnergyThermalSnapshot::measured_available_ram_mb)
        {
            (None, Some(snap_avail), true)
        } else if energy_snapshot
            .is_some_and(|s| s.available_ram_mb.is_some() || s.jetsam_available_ram_mb.is_some())
        {
            (None, None, false)
        } else if let Some(host_avail) = read_host_available_ram_mb() {
            (None, Some(host_avail), true)
        } else {
            (
                None,
                device_profile
                    .ram_measured
                    .then_some(device_profile.available_ram_mb),
                device_profile.ram_measured,
            )
        };

    let free_storage_mb = probe_override
        .free_storage_mb
        .unwrap_or_else(|| probe_free_storage_mb(models_dir.unwrap_or(vault_root)).unwrap_or(0));

    let soc = probe_override
        .soc
        .clone()
        .or_else(|| probe_override.device_model.clone())
        .or_else(probe_soc_name);

    let accelerators = probe_override
        .accelerators
        .clone()
        .unwrap_or_else(|| probe_accelerators(&platform, device_profile));

    let thermal_level = to_mobile_thermal_level(thermal_state);
    let capability: Option<MedGemmaE4bCapability> = match available_ram_mb {
        Some(avail_mb) if platform != "ios_simulator" => {
            Some(assess_medgemma_e4b_capability_with_thermal_provenance(
                total_ram_mb,
                avail_mb,
                ram_available_measured,
                thermal_level,
                thermal_measured,
            ))
        }
        _ => None,
    };

    let medgemma_residency_tier = capability
        .as_ref()
        .map(|c| c.tier)
        .unwrap_or(MedGemmaE4bResidencyTier::UnsupportedInsufficientRam);

    let effective_ctx = if context_len == 0 {
        DEFAULT_COMPAT_CONTEXT_LEN
    } else {
        context_len
    }
    .clamp(512, 131_072);

    let verify_sha256 = probe_override.verify_sha256.unwrap_or(true);
    let mut models = Vec::with_capacity(PINNED_MOBILE_MODELS.len());

    for spec in PINNED_MOBILE_MODELS {
        let filename = pinned_model_filename(spec).to_string();
        let size_mb = spec.size_bytes.div_ceil(1024 * 1024);
        let storage_required_mb = size_mb.saturating_add(STORAGE_SAFETY_RESERVE_MB);

        let disk = verify_cached_model_on_disk(spec, models_dir, verify_sha256);
        let cohort = cohort_for_model(spec.model_id);
        let (tier, static_estimated_ram_mb, model_extra_kv_mb, model_ctx) = match cohort {
            CatalogModelCohort::Small4GbOrLarge {
                tier,
                base_ram_mb,
                kv_per_4k_mb,
                max_ctx,
            } => {
                let model_ctx = effective_ctx.min(max_ctx);
                let extra_blocks = (model_ctx.saturating_sub(4_096) as u64).div_ceil(4_096);
                let extra_kv = extra_blocks.saturating_mul(kv_per_4k_mb);
                (
                    tier,
                    base_ram_mb.saturating_add(extra_kv),
                    extra_kv,
                    model_ctx,
                )
            }
            CatalogModelCohort::MedGemmaDecoder {
                base_ram_mb,
                kv_per_4k_mb,
            } => {
                let extra_blocks = (effective_ctx.saturating_sub(4_096) as u64).div_ceil(4_096);
                let extra_kv = extra_blocks.saturating_mul(kv_per_4k_mb);
                (
                    "medgemma_e4b",
                    base_ram_mb.saturating_add(extra_kv),
                    extra_kv,
                    effective_ctx,
                )
            }
            CatalogModelCohort::MedGemmaMmproj => {
                let extra_blocks = (effective_ctx.saturating_sub(4_096) as u64).div_ceil(4_096);
                let decoder_extra_kv = extra_blocks.saturating_mul(38);
                (
                    "medgemma_e4b_mmproj",
                    MMPROJ_F16_RAM_DELTA_MB,
                    decoder_extra_kv,
                    effective_ctx,
                )
            }
        };

        let kv_dtype = if spec.model_id == "functiongemma-270m-it"
            && thermal_measured
            && matches!(thermal_state, ThermalState::Nominal | ThermalState::Fair)
        {
            KvCacheDtype::Q8_0
        } else {
            KvCacheDtype::Q4_0
        };
        let measured_budget = if disk.cached_on_disk && !disk.integrity_failed {
            disk.preflight
                .as_ref()
                .map(|pf| pf.estimate_memory_budget(model_ctx, kv_dtype, 1, false, 512))
        } else {
            None
        };
        let estimated_ram_mb = match (&cohort, &measured_budget) {
            (CatalogModelCohort::MedGemmaMmproj, _) => static_estimated_ram_mb,
            (_, Some(budget)) => budget.total_mib(),
            (_, None) => static_estimated_ram_mb,
        };
        let mut reasons = disk.reasons;

        let mut status = if disk.integrity_failed {
            ModelCompatibilityStatus::Incompatible
        } else if platform == "ios_simulator" {
            reasons.push(
                "iOS Simulator reports host macOS RAM and omits physical iPhone Jetsam ceilings; Jetsam feasibility fails closed on ios_simulator".to_string(),
            );
            ModelCompatibilityStatus::Incompatible
        } else if available_ram_mb.is_none() || !ram_available_measured {
            if platform == "ios" && available_ram_mb.is_none() {
                reasons.push(
                    "physical iOS Jetsam available RAM (os_proc_available_memory) unavailable"
                        .to_string(),
                );
            } else {
                reasons.push(
                    "available RAM headroom is unmeasured (ram_available_measured = false); refusing unverified fit claim"
                        .to_string(),
                );
            }
            ModelCompatibilityStatus::Incompatible
        } else if !thermal_measured {
            reasons.push(format!(
                "OS thermal posture is unmeasured (thermal_measured = false); refusing unverified fit claim for {} at context {model_ctx}",
                spec.model_id
            ));
            ModelCompatibilityStatus::Incompatible
        } else {
            let avail_mb = available_ram_mb.unwrap_or(0);
            let cap = capability.as_ref().expect("available_ram_mb is Some");

            // Check measured ThermalState::Critical first.
            if thermal_measured && thermal_state == ThermalState::Critical {
                if spec.model_id == "functiongemma-270m-it" {
                    if estimated_ram_mb > avail_mb
                        || (total_ram_mb > 0 && estimated_ram_mb > total_ram_mb)
                    {
                        reasons.push(format!(
                            "insufficient RAM for {}: estimated {estimated_ram_mb} MiB exceeds available {avail_mb} MiB",
                            spec.model_id
                        ));
                        ModelCompatibilityStatus::Incompatible
                    } else {
                        reasons.push(
                            "ThermalState::Critical throttles Tier 1 router to 1 worker thread and 2048 context".to_string(),
                        );
                        ModelCompatibilityStatus::Tight
                    }
                } else {
                    reasons.push("ThermalState::Critical pauses heavy model execution".to_string());
                    ModelCompatibilityStatus::Incompatible
                }
            } else {
                match cohort {
                    CatalogModelCohort::MedGemmaDecoder { .. } => {
                        let effective_fit_mb =
                            if cap.tier == MedGemmaE4bResidencyTier::SingleResidentSwap {
                                measured_budget
                                    .as_ref()
                                    .map(|b| {
                                        b.total_bytes
                                            .saturating_sub(b.ple_weights_bytes)
                                            .div_ceil(1024 * 1024)
                                    })
                                    .unwrap_or(estimated_ram_mb)
                            } else {
                                estimated_ram_mb
                            };
                        if !cap.supported {
                            if platform == "ios" {
                                reasons.push(format!(
                                    "iOS Jetsam ceiling {avail_mb} MiB / total {total_ram_mb} MiB below MedGemma 2 E4B minimum (total >= 7168 MiB, avail >= 3584 MiB): {}",
                                    cap.reason
                                ));
                            } else {
                                reasons.push(cap.reason.clone());
                            }
                            ModelCompatibilityStatus::Incompatible
                        } else if effective_fit_mb > avail_mb {
                            reasons.push(format!(
                                "estimated working-set RAM {effective_fit_mb} MiB exceeds available {avail_mb} MiB at context {effective_ctx}"
                            ));
                            ModelCompatibilityStatus::Incompatible
                        } else if cap.tier == MedGemmaE4bResidencyTier::SingleResidentSwap {
                            reasons.push(
                                "SingleResidentSwap: evicts sibling router/builder engines; multimodal mmproj-F16 disabled".to_string(),
                            );
                            if measured_budget.is_some() && estimated_ram_mb > avail_mb {
                                reasons.push(format!(
                                    "measured GGUF preflight total {estimated_ram_mb} MiB (~{effective_fit_mb} MiB active working set with mmap-paged PLE)"
                                ));
                            }
                            if thermal_state == ThermalState::Serious {
                                reasons.push(
                                    "ThermalState::Serious throttles compute threads and context window".to_string(),
                                );
                            }
                            ModelCompatibilityStatus::Tight
                        } else {
                            let margin = avail_mb.saturating_sub(estimated_ram_mb);
                            if thermal_state == ThermalState::Serious {
                                reasons.push(
                                    "ThermalState::Serious throttles FullResident execution and disables multimodal encoders".to_string(),
                                );
                                ModelCompatibilityStatus::Tight
                            } else if margin < RAM_TIGHT_MARGIN_MB {
                                reasons.push(format!(
                                    "tight RAM headroom: {margin} MiB free above {estimated_ram_mb} MiB working set"
                                ));
                                ModelCompatibilityStatus::Tight
                            } else {
                                reasons.push(format!(
                                    "FullResident ready: {margin} MiB headroom above {estimated_ram_mb} MiB working set"
                                ));
                                ModelCompatibilityStatus::Compatible
                            }
                        }
                    }
                    CatalogModelCohort::MedGemmaMmproj => {
                        let coresident_req =
                            MMPROJ_CORESIDENT_TOTAL_RAM_MB.saturating_add(model_extra_kv_mb);
                        if thermal_state == ThermalState::Serious || !cap.allow_multimodal_encoders
                        {
                            if cap.tier != MedGemmaE4bResidencyTier::FullResident {
                                if platform == "ios" {
                                    reasons.push(format!(
                                        "mmproj-F16.gguf requires FullResident (>10240 MiB total RAM and >=5632 MiB iOS Jetsam ceiling); current tier is {} (avail={avail_mb} MiB)",
                                        MedGemmaCapabilityGate::residency_label(cap.tier)
                                    ));
                                } else {
                                    reasons.push(format!(
                                        "mmproj-F16.gguf requires FullResident (>10240 MiB total RAM and >=5632 MiB available RAM); current tier is {}",
                                        MedGemmaCapabilityGate::residency_label(cap.tier)
                                    ));
                                }
                            } else {
                                reasons.push(
                                    "ThermalState::Serious disables co-resident mmproj-F16.gguf multimodal encoders".to_string(),
                                );
                            }
                            ModelCompatibilityStatus::Incompatible
                        } else if cap.tier != MedGemmaE4bResidencyTier::FullResident {
                            reasons.push(format!(
                                "mmproj-F16.gguf requires FullResident (>10240 MiB total RAM and >=5632 MiB available RAM); current tier is {}",
                                MedGemmaCapabilityGate::residency_label(cap.tier)
                            ));
                            ModelCompatibilityStatus::Incompatible
                        } else if coresident_req > avail_mb {
                            reasons.push(format!(
                                "co-resident MedGemma + mmproj-F16 footprint {coresident_req} MiB exceeds available {avail_mb} MiB"
                            ));
                            ModelCompatibilityStatus::Incompatible
                        } else {
                            let margin = avail_mb.saturating_sub(coresident_req);
                            if margin < RAM_TIGHT_MARGIN_MB {
                                reasons.push(format!(
                                    "tight co-resident headroom with mmproj-F16.gguf: {margin} MiB remaining"
                                ));
                                ModelCompatibilityStatus::Tight
                            } else {
                                reasons.push(format!(
                                    "FullResident 12 GB+ headroom supports co-resident mmproj-F16.gguf ({margin} MiB margin)"
                                ));
                                ModelCompatibilityStatus::Compatible
                            }
                        }
                    }
                    CatalogModelCohort::Small4GbOrLarge { .. } => {
                        if estimated_ram_mb > avail_mb
                            || (total_ram_mb > 0 && estimated_ram_mb > total_ram_mb)
                        {
                            if platform == "ios" {
                                reasons.push(format!(
                                    "iOS Jetsam ceiling {avail_mb} MiB (total {total_ram_mb} MiB) below required {estimated_ram_mb} MiB for {}",
                                    spec.model_id
                                ));
                            } else {
                                reasons.push(format!(
                                    "required {estimated_ram_mb} MiB exceeds available {avail_mb} MiB (total {total_ram_mb} MiB)"
                                ));
                            }
                            ModelCompatibilityStatus::Incompatible
                        } else {
                            let margin = avail_mb.saturating_sub(estimated_ram_mb);
                            if thermal_state == ThermalState::Serious {
                                reasons.push(
                                    "ThermalState::Serious throttles compute threads and context window".to_string(),
                                );
                                ModelCompatibilityStatus::Tight
                            } else if margin < RAM_TIGHT_MARGIN_MB {
                                reasons.push(format!(
                                    "tight RAM headroom: {margin} MiB margin above {estimated_ram_mb} MiB"
                                ));
                                ModelCompatibilityStatus::Tight
                            } else {
                                reasons.push(format!(
                                    "fits comfortably within available RAM ({margin} MiB margin) and storage headroom"
                                ));
                                ModelCompatibilityStatus::Compatible
                            }
                        }
                    }
                }
            }
        };

        // Storage gate applies to uncached artifacts (cached verified files already occupy their disk footprint).
        if !disk.cached_on_disk {
            if free_storage_mb < storage_required_mb {
                reasons.push(format!(
                    "insufficient free storage: {free_storage_mb} MiB free < {storage_required_mb} MiB required"
                ));
                status = ModelCompatibilityStatus::Incompatible;
            } else if free_storage_mb < storage_required_mb.saturating_add(STORAGE_TIGHT_MARGIN_MB)
                && status == ModelCompatibilityStatus::Compatible
            {
                reasons.push(format!(
                    "low post-download free storage margin: {free_storage_mb} MiB free for {storage_required_mb} MiB required"
                ));
                status = ModelCompatibilityStatus::Tight;
            }
        } else if disk.sha256_verified {
            reasons.push(format!(
                "cached artifact '{filename}' passed SHA-256 verification"
            ));
        }

        let role_policy = crate::neural::model_role_policy_for(spec.model_id);
        if !role_policy.production_agent_onboarding_allowed {
            reasons.push(format!("role_policy: {}", role_policy.rationale));
        }

        if reasons.is_empty() {
            reasons.push(format!("evaluated status: {status:?}"));
        }

        models.push(ModelCompatibilityEntry {
            model_id: spec.model_id.to_string(),
            filename,
            tier: tier.to_string(),
            size_bytes: spec.size_bytes,
            estimated_ram_mb,
            storage_required_mb,
            status,
            reasons,
            cached_on_disk: disk.cached_on_disk,
            sha256_verified: disk.sha256_verified,
            role_policy: Some(role_policy),
        });
    }

    Ok(ModelCompatibilityReport {
        device_metrics: DeviceCompatibilityMetrics {
            platform,
            total_ram_mb,
            available_ram_mb,
            jetsam_ceiling_mb,
            ram_available_measured,
            free_storage_mb,
            soc,
            accelerators,
            thermal_state,
            thermal_measured,
            medgemma_residency_tier,
        },
        models,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::privacy::{PrivacyMode, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID};
    use crate::voice_router::probe_host_device_profile;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct ScopedTempDir(PathBuf);

    impl ScopedTempDir {
        fn new(prefix: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir = std::env::temp_dir().join(format!(
                "selfware_m3_compat_{prefix}_{}_{}",
                std::process::id(),
                nanos
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for ScopedTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn status_by_id(report: &ModelCompatibilityReport, model_id: &str) -> ModelCompatibilityStatus {
        report
            .models
            .iter()
            .find(|m| m.model_id == model_id)
            .unwrap_or_else(|| panic!("missing model {model_id}"))
            .status
    }

    fn entry_by_id<'a>(
        report: &'a ModelCompatibilityReport,
        model_id: &str,
    ) -> &'a ModelCompatibilityEntry {
        report
            .models
            .iter()
            .find(|m| m.model_id == model_id)
            .unwrap_or_else(|| panic!("missing model {model_id}"))
    }

    #[test]
    fn m3_t1_sub_8gb_profile_marks_4gb_compatible_and_medgemma_incompatible() {
        let tmp = ScopedTempDir::new("t1");
        let profile = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
        let ov = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(4_096),
            available_ram_mb: Some(2_000),
            ram_available_measured: Some(true),
            free_storage_mb: Some(50_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let report = evaluate_model_compatibility(&profile, None, &tmp.0, &ov, None, 4_096)
            .expect("compatibility evaluation");

        assert_eq!(report.models.len(), 10);
        assert_eq!(
            report.device_metrics.medgemma_residency_tier,
            MedGemmaE4bResidencyTier::UnsupportedInsufficientRam
        );
        let serialized = serde_json::to_value(&report).expect("serialize");
        assert_eq!(
            serialized["device_metrics"]["medgemma_residency_tier"],
            "UnsupportedInsufficientRam"
        );
        assert_eq!(
            status_by_id(&report, "functiongemma-270m-it"),
            ModelCompatibilityStatus::Compatible
        );
        assert_eq!(
            status_by_id(&report, "lfm3-1.7b-gsq-1gb"),
            ModelCompatibilityStatus::Compatible
        );
        assert_eq!(
            status_by_id(&report, "lfm3-1.7b-gsq-slq"),
            ModelCompatibilityStatus::Incompatible
        );
        assert_eq!(
            status_by_id(&report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID),
            ModelCompatibilityStatus::Incompatible
        );
        assert_eq!(
            status_by_id(&report, MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID),
            ModelCompatibilityStatus::Incompatible
        );
    }

    #[test]
    fn m3_t2_and_t3_8gb_seeker_and_3583_vs_3584_boundary() {
        let tmp = ScopedTempDir::new("t2_t3");
        let profile = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);

        let fail_ov = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(7_168),
            available_ram_mb: Some(3_583),
            ram_available_measured: Some(true),
            free_storage_mb: Some(50_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let fail_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &fail_ov, None, 4_096)
                .expect("3583 report");
        assert_eq!(
            fail_report.device_metrics.medgemma_residency_tier,
            MedGemmaE4bResidencyTier::UnsupportedInsufficientRam
        );
        assert_eq!(
            status_by_id(&fail_report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID),
            ModelCompatibilityStatus::Incompatible
        );

        let pass_ov = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(7_168),
            available_ram_mb: Some(3_584),
            ram_available_measured: Some(true),
            free_storage_mb: Some(50_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let pass_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &pass_ov, None, 4_096)
                .expect("3584 report");
        assert_eq!(
            pass_report.device_metrics.medgemma_residency_tier,
            MedGemmaE4bResidencyTier::SingleResidentSwap
        );
        assert_eq!(
            status_by_id(&pass_report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID),
            ModelCompatibilityStatus::Tight
        );
        assert_eq!(
            status_by_id(&pass_report, MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID),
            ModelCompatibilityStatus::Incompatible
        );

        let seeker_ov = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(7_478),
            available_ram_mb: Some(4_135),
            ram_available_measured: Some(true),
            free_storage_mb: Some(50_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let seeker_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &seeker_ov, None, 4_096)
                .expect("seeker report");
        assert_eq!(
            seeker_report.device_metrics.medgemma_residency_tier,
            MedGemmaE4bResidencyTier::SingleResidentSwap
        );
        assert_eq!(
            status_by_id(&seeker_report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID),
            ModelCompatibilityStatus::Tight
        );
        assert_eq!(
            status_by_id(&seeker_report, MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID),
            ModelCompatibilityStatus::Incompatible
        );
    }

    #[test]
    fn m3_t4_and_t5_12gb_full_resident_boundary_and_serious_thermal() {
        let tmp = ScopedTempDir::new("t4_t5");
        let profile = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);

        let full_ov = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(11_647),
            available_ram_mb: Some(6_400),
            ram_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let full_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &full_ov, None, 4_096)
                .expect("12gb report");
        assert_eq!(
            full_report.device_metrics.medgemma_residency_tier,
            MedGemmaE4bResidencyTier::FullResident
        );
        assert_eq!(
            status_by_id(&full_report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID),
            ModelCompatibilityStatus::Compatible
        );
        assert_eq!(
            status_by_id(&full_report, MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID),
            ModelCompatibilityStatus::Compatible
        );

        // Un-provenanced caller thermal_state ("nominal" without thermal_measured=true) MUST NOT be marked measured.
        let unmeasured_therm_ov = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(16_384),
            available_ram_mb: Some(10_000),
            ram_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: None,
            ..Default::default()
        };
        let unmeasured_therm_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &unmeasured_therm_ov, None, 4_096)
                .expect("unprovenanced thermal report");
        assert!(!unmeasured_therm_report.device_metrics.thermal_measured);
        assert_eq!(
            unmeasured_therm_report
                .device_metrics
                .medgemma_residency_tier,
            MedGemmaE4bResidencyTier::UnsupportedThermalCritical
        );
        assert_eq!(
            status_by_id(&unmeasured_therm_report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID),
            ModelCompatibilityStatus::Incompatible
        );
        assert_eq!(
            status_by_id(&unmeasured_therm_report, MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID),
            ModelCompatibilityStatus::Incompatible
        );

        // Un-provenanced caller RAM number (available_ram_mb without ram_available_measured=true) MUST NOT be marked measured.
        let unmeasured_ram_ov = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(16_384),
            available_ram_mb: Some(10_000),
            ram_available_measured: None,
            free_storage_mb: Some(80_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let unmeasured_ram_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &unmeasured_ram_ov, None, 4_096)
                .expect("unprovenanced ram report");
        assert!(!unmeasured_ram_report.device_metrics.ram_available_measured);
        assert_eq!(
            unmeasured_ram_report.device_metrics.medgemma_residency_tier,
            MedGemmaE4bResidencyTier::UnsupportedInsufficientRam
        );
        for m in &unmeasured_ram_report.models {
            assert_eq!(
                m.status,
                ModelCompatibilityStatus::Incompatible,
                "unmeasured caller RAM must not unlock model {}",
                m.model_id
            );
        }

        // Exact lower boundary for FullResident: > 10240 (10241) and >= 5632
        let boundary_pass = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(10_241),
            available_ram_mb: Some(5_632),
            ram_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let b_pass_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &boundary_pass, None, 4_096)
                .expect("boundary pass");
        assert_eq!(
            b_pass_report.device_metrics.medgemma_residency_tier,
            MedGemmaE4bResidencyTier::FullResident
        );
        assert_eq!(
            status_by_id(&b_pass_report, MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID),
            ModelCompatibilityStatus::Compatible
        );

        // 10_240 total or 5_631 avail drops to SingleResidentSwap and rejects mmproj-F16
        let boundary_fail = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(11_226),
            available_ram_mb: Some(5_631),
            ram_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let b_fail_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &boundary_fail, None, 4_096)
                .expect("boundary fail");
        assert_eq!(
            b_fail_report.device_metrics.medgemma_residency_tier,
            MedGemmaE4bResidencyTier::SingleResidentSwap
        );
        assert_eq!(
            status_by_id(&b_fail_report, MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID),
            ModelCompatibilityStatus::Incompatible
        );

        // ThermalState::Serious blocks mmproj-F16 and downgrades FullResident decoders to Tight
        let serious_ov = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(11_647),
            available_ram_mb: Some(6_400),
            ram_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            thermal_state: Some("serious".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let serious_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &serious_ov, None, 4_096)
                .expect("serious report");
        assert_eq!(
            status_by_id(&serious_report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID),
            ModelCompatibilityStatus::Tight
        );
        assert_eq!(
            status_by_id(&serious_report, MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID),
            ModelCompatibilityStatus::Incompatible
        );
    }

    #[test]
    fn m3_t6_and_t7_ios_jetsam_and_ios_simulator_gates() {
        let tmp = ScopedTempDir::new("t6_t7");
        let profile = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);

        // Physical iPhone 17 Pro Jetsam 3310 MiB (< 3584 MiB) rejects MedGemma despite 11.7 GB total RAM
        let ip17_ov = CompatibilityProbeOverride {
            platform: Some("ios".to_string()),
            total_ram_mb: Some(11_721),
            jetsam_ceiling_mb: Some(3_310),
            jetsam_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let ip17_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &ip17_ov, None, 4_096)
                .expect("ip17 report");
        assert_eq!(ip17_report.device_metrics.jetsam_ceiling_mb, Some(3_310));
        assert_eq!(
            ip17_report.device_metrics.medgemma_residency_tier,
            MedGemmaE4bResidencyTier::UnsupportedInsufficientRam
        );
        let q4 = entry_by_id(&ip17_report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID);
        assert_eq!(q4.status, ModelCompatibilityStatus::Incompatible);
        assert!(q4.reasons.iter().any(|r| r.contains("Jetsam")));

        // Negative control (Wave-35 Finding 1, AGENTS.md Rule-2 sign-off (Ivo)):
        // generic `ram_available_measured: true` on `platform: "ios"` without
        // `jetsam_available_measured: true` fails closed (Incompatible).
        let ip13_generic_ram_only = CompatibilityProbeOverride {
            platform: Some("ios".to_string()),
            total_ram_mb: Some(3_665),
            available_ram_mb: Some(2_064),
            ram_available_measured: Some(true),
            free_storage_mb: Some(50_000),
            ..Default::default()
        };
        let ip13_generic_report = evaluate_model_compatibility(
            &profile,
            None,
            &tmp.0,
            &ip13_generic_ram_only,
            None,
            4_096,
        )
        .expect("ip13 generic-only report");
        assert_eq!(ip13_generic_report.device_metrics.jetsam_ceiling_mb, None);
        assert_eq!(
            status_by_id(&ip13_generic_report, "lfm3-1.7b-gsq-1gb"),
            ModelCompatibilityStatus::Incompatible
        );

        // Positive control: Physical iPhone 13 measured Jetsam 2064 MiB (< 2070 MiB) rejects
        // `lfm3-1.7b-gsq-slq` while accepting `lfm3-1.7b-gsq-1gb` (requires measured thermal provenance).
        let ip13_ov = CompatibilityProbeOverride {
            platform: Some("ios".to_string()),
            total_ram_mb: Some(3_665),
            jetsam_ceiling_mb: Some(2_064),
            jetsam_available_measured: Some(true),
            free_storage_mb: Some(50_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let ip13_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &ip13_ov, None, 4_096)
                .expect("ip13 report");
        assert_eq!(
            status_by_id(&ip13_report, "lfm3-1.7b-gsq-slq"),
            ModelCompatibilityStatus::Incompatible
        );
        assert_eq!(
            status_by_id(&ip13_report, "lfm3-1.7b-gsq-1gb"),
            ModelCompatibilityStatus::Compatible
        );

        // ios_simulator fails closed across all 10 models even with 98 GB host RAM
        let sim_ov = CompatibilityProbeOverride {
            platform: Some("ios_simulator".to_string()),
            total_ram_mb: Some(98_304),
            available_ram_mb: Some(60_000),
            jetsam_ceiling_mb: Some(60_000),
            free_storage_mb: Some(200_000),
            ..Default::default()
        };
        let sim_report = evaluate_model_compatibility(&profile, None, &tmp.0, &sim_ov, None, 4_096)
            .expect("sim report");
        assert_eq!(sim_report.device_metrics.platform, "ios_simulator");
        assert_eq!(sim_report.device_metrics.available_ram_mb, None);
        assert_eq!(sim_report.device_metrics.jetsam_ceiling_mb, None);
        for m in &sim_report.models {
            assert_eq!(
                m.status,
                ModelCompatibilityStatus::Incompatible,
                "ios_simulator must mark {} incompatible",
                m.model_id
            );
        }
    }

    #[test]
    fn m3_t8_and_t9_thermal_critical_and_storage_gates() {
        let tmp = ScopedTempDir::new("t8_t9");
        let profile = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);

        let crit_ov = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(16_384),
            available_ram_mb: Some(10_000),
            ram_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            thermal_state: Some("critical".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let crit_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &crit_ov, None, 4_096)
                .expect("critical report");
        assert_eq!(
            crit_report.device_metrics.medgemma_residency_tier,
            MedGemmaE4bResidencyTier::UnsupportedThermalCritical
        );
        assert_eq!(
            status_by_id(&crit_report, "functiongemma-270m-it"),
            ModelCompatibilityStatus::Tight
        );
        for m in &crit_report.models {
            if m.model_id != "functiongemma-270m-it" {
                assert_eq!(m.status, ModelCompatibilityStatus::Incompatible);
            }
        }

        let storage_ov = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(11_647),
            available_ram_mb: Some(6_400),
            ram_available_measured: Some(true),
            free_storage_mb: Some(2_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let storage_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &storage_ov, None, 4_096)
                .expect("storage report");
        assert_eq!(
            status_by_id(&storage_report, "functiongemma-270m-it"),
            ModelCompatibilityStatus::Compatible
        );
        assert_eq!(
            status_by_id(&storage_report, "lfm3-1.7b-gsq-1gb"),
            ModelCompatibilityStatus::Compatible
        );
        assert_eq!(
            status_by_id(&storage_report, "lfm3-1.7b-gsq-slq"),
            ModelCompatibilityStatus::Incompatible
        );
        assert_eq!(
            status_by_id(&storage_report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID),
            ModelCompatibilityStatus::Incompatible
        );
        assert_eq!(
            status_by_id(&storage_report, MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID),
            ModelCompatibilityStatus::Compatible
        );
    }

    #[test]
    fn m3_t10_live_statvfs_tamper_and_symlink_rejection() {
        let tmp = ScopedTempDir::new("t10");
        let free_mb = probe_free_storage_mb(&tmp.0.join("nonexistent_subdir/weights"));
        assert!(free_mb.is_some());

        let profile = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
        let models_dir = tmp.0.join("models");
        fs::create_dir_all(&models_dir).expect("models dir");

        // Tampered regular file for functiongemma must be detected as cached_on_disk=true, sha256_verified=false, incompatible.
        let fg_path = models_dir.join("functiongemma-270m-it-UD-Q6_K_XL.gguf");
        fs::write(&fg_path, b"CORRUPT_GGUF_PAYLOAD").expect("write corrupt");

        // Symlinked file for mmproj-F16.gguf must be rejected (cached_on_disk=false, sha256_verified=false, incompatible).
        #[cfg(unix)]
        {
            let target = models_dir.join("real_mmproj.gguf");
            fs::write(&target, b"GGUF").expect("write target");
            std::os::unix::fs::symlink(&target, models_dir.join("mmproj-F16.gguf"))
                .expect("create symlink");
        }

        let ov = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(11_647),
            available_ram_mb: Some(6_400),
            ram_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            ..Default::default()
        };
        let report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &ov, Some(&models_dir), 4_096)
                .expect("disk report");

        let fg = entry_by_id(&report, "functiongemma-270m-it");
        assert!(fg.cached_on_disk);
        assert!(!fg.sha256_verified);
        assert_eq!(fg.status, ModelCompatibilityStatus::Incompatible);

        #[cfg(unix)]
        {
            let mm = entry_by_id(&report, MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID);
            assert!(!mm.cached_on_disk);
            assert!(!mm.sha256_verified);
            assert_eq!(mm.status, ModelCompatibilityStatus::Incompatible);
        }
    }

    #[test]
    fn m7_cached_ud_q4_k_xl_uses_measured_gguf_preflight_budget_across_ram_tiers() {
        let models_dir = Path::new("/Users/ivo/.cache/selfware-models");
        let gguf = models_dir.join("medgemma-2-E4B-it-UD-Q4_K_XL.gguf");
        if !gguf.is_file() {
            return;
        }
        let tmp = ScopedTempDir::new("m7_preflight");
        let profile = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);

        let sub_8g = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(4_096),
            available_ram_mb: Some(2_000),
            ram_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            verify_sha256: Some(false),
            ..Default::default()
        };
        let sub_report =
            evaluate_model_compatibility(&profile, None, &tmp.0, &sub_8g, Some(models_dir), 4_096)
                .expect("sub 8gb measured report");
        let sub_q4 = entry_by_id(&sub_report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID);
        assert!(sub_q4.cached_on_disk);
        assert!(
            sub_q4.estimated_ram_mb > 4_000,
            "expected measured preflight total_mib() > 4000, got {}",
            sub_q4.estimated_ram_mb
        );
        assert_eq!(sub_q4.status, ModelCompatibilityStatus::Incompatible);

        let seeker_8g = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(7_478),
            available_ram_mb: Some(4_135),
            ram_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            verify_sha256: Some(false),
            ..Default::default()
        };
        let seeker_report = evaluate_model_compatibility(
            &profile,
            None,
            &tmp.0,
            &seeker_8g,
            Some(models_dir),
            4_096,
        )
        .expect("seeker 8gb measured report");
        let seeker_q4 = entry_by_id(&seeker_report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID);
        assert_eq!(seeker_q4.estimated_ram_mb, sub_q4.estimated_ram_mb);
        assert_eq!(seeker_q4.status, ModelCompatibilityStatus::Tight);
        assert_eq!(
            status_by_id(&seeker_report, MEDGEMMA_E4B_MMPROJ_F16_MODEL_ID),
            ModelCompatibilityStatus::Incompatible
        );

        let full_12g = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(11_647),
            available_ram_mb: Some(6_400),
            ram_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            verify_sha256: Some(false),
            ..Default::default()
        };
        let full_report = evaluate_model_compatibility(
            &profile,
            None,
            &tmp.0,
            &full_12g,
            Some(models_dir),
            4_096,
        )
        .expect("12gb+ measured report");
        let full_q4 = entry_by_id(&full_report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID);
        assert_eq!(full_q4.estimated_ram_mb, sub_q4.estimated_ram_mb);
        assert_eq!(full_q4.status, ModelCompatibilityStatus::Compatible);
    }

    #[test]
    fn unmeasured_energy_snapshot_nominal_never_marks_thermal_measured_or_unlocks_32k_or_medgemma()
    {
        use crate::voice_router::plan_mobile_runtime;

        assert_eq!(parse_thermal_str("moderate"), Ok(ThermalState::Serious));
        assert_eq!(parse_thermal_str("light"), Ok(ThermalState::Fair));

        let tmp = ScopedTempDir::new("unmeasured_energy_snap");
        let mut unmeasured_profile = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
        unmeasured_profile.total_ram_mb = 16_384;
        unmeasured_profile.available_ram_mb = 8_192;
        unmeasured_profile.ram_measured = true;
        unmeasured_profile.thermal_state = ThermalState::Nominal;
        unmeasured_profile.thermal_measured = false;

        // Baseline runtime plan for unmeasured thermal profile caps context at 8,192 (never 32k).
        let unmeasured_plan = plan_mobile_runtime(&unmeasured_profile);
        assert!(
            unmeasured_plan.max_context_tokens <= 8_192,
            "unmeasured thermal profile must never unlock 32k context: {unmeasured_plan:?}"
        );

        let ram_only_override = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(16_384),
            available_ram_mb: Some(8_192),
            ram_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            verify_sha256: Some(false),
            ..Default::default()
        };

        for unmeasured_snap in [
            EnergyThermalSnapshot {
                thermal_status: "nominal".into(),
                thermal_measured: None,
                available_ram_mb: Some(8_192),
                ..Default::default()
            },
            EnergyThermalSnapshot {
                thermal_status: "none".into(),
                thermal_measured: None,
                available_ram_mb: Some(8_192),
                ..Default::default()
            },
            EnergyThermalSnapshot {
                thermal_status: "nominal".into(),
                thermal_measured: Some(false),
                available_ram_mb: Some(8_192),
                ..Default::default()
            },
            EnergyThermalSnapshot {
                thermal_status: "nominal".into(),
                thermal_measured: Some(true),
                is_simulator: Some(true),
                available_ram_mb: Some(8_192),
                ..Default::default()
            },
        ] {
            let report = evaluate_model_compatibility(
                &unmeasured_profile,
                Some(&unmeasured_snap),
                &tmp.0,
                &ram_only_override,
                None,
                4_096,
            )
            .expect("unmeasured energy snapshot compatibility report");
            assert!(
                !report.device_metrics.thermal_measured,
                "snapshot without verified physical thermal_measured=true must never mark thermal_measured: {unmeasured_snap:?}"
            );
            assert_eq!(
                status_by_id(&report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID),
                ModelCompatibilityStatus::Incompatible,
                "unmeasured nominal snapshot must never unlock MedGemma 2 E4B: {unmeasured_snap:?}"
            );
            let derived_profile = MobileDeviceProfile {
                thermal_state: report.device_metrics.thermal_state,
                thermal_measured: report.device_metrics.thermal_measured,
                ..unmeasured_profile.clone()
            };
            assert!(
                plan_mobile_runtime(&derived_profile).max_context_tokens <= 8_192,
                "unmeasured nominal snapshot must never unlock 32k context"
            );
        }

        // Physical measured snapshot with thermal_measured=Some(true) and "moderate" maps to Serious (throttled/Tight).
        let measured_moderate = EnergyThermalSnapshot {
            thermal_status: "moderate".into(),
            thermal_measured: Some(true),
            is_simulator: Some(false),
            available_ram_mb: Some(8_192),
            ..Default::default()
        };
        let mod_report = evaluate_model_compatibility(
            &unmeasured_profile,
            Some(&measured_moderate),
            &tmp.0,
            &ram_only_override,
            None,
            4_096,
        )
        .expect("measured moderate snapshot report");
        assert!(mod_report.device_metrics.thermal_measured);
        assert_eq!(
            mod_report.device_metrics.thermal_state,
            ThermalState::Serious
        );
        assert_eq!(
            status_by_id(&mod_report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID),
            ModelCompatibilityStatus::Tight
        );

        // Energy snapshot carrying available_ram_mb without ram_available_measured=true must never
        // fall back to host RAM counters or mark RAM measured even when thermal_measured=true.
        let unmeasured_ram_snap = EnergyThermalSnapshot {
            thermal_status: "nominal".into(),
            thermal_measured: Some(true),
            is_simulator: Some(false),
            available_ram_mb: Some(12_288),
            ram_available_measured: None,
            ..Default::default()
        };
        let no_ram_override = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            free_storage_mb: Some(80_000),
            verify_sha256: Some(false),
            ..Default::default()
        };
        let unmeasured_ram_report = evaluate_model_compatibility(
            &unmeasured_profile,
            Some(&unmeasured_ram_snap),
            &tmp.0,
            &no_ram_override,
            None,
            4_096,
        )
        .expect("unmeasured RAM snapshot report");
        assert!(!unmeasured_ram_report.device_metrics.ram_available_measured);
        assert_eq!(unmeasured_ram_report.device_metrics.available_ram_mb, None);
        assert_eq!(
            status_by_id(&unmeasured_ram_report, MEDGEMMA_E4B_Q4_K_XL_MODEL_ID),
            ModelCompatibilityStatus::Incompatible
        );
    }

    #[test]
    fn wave38_unmeasured_thermal_never_reports_fits_comfortably_at_any_context() {
        let tmp = ScopedTempDir::new("wave38_unmeasured_thermal_compat");
        let mut unmeasured_profile = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
        unmeasured_profile.total_ram_mb = 16_384;
        unmeasured_profile.available_ram_mb = 10_240;
        unmeasured_profile.ram_measured = true;
        unmeasured_profile.thermal_state = ThermalState::Nominal;
        unmeasured_profile.thermal_measured = false;

        let unmeasured_overrides = [
            // 1. Omitted thermal fields (inherits default ThermalState::Nominal with thermal_measured=false)
            CompatibilityProbeOverride {
                platform: Some("android".to_string()),
                total_ram_mb: Some(16_384),
                available_ram_mb: Some(10_240),
                ram_available_measured: Some(true),
                free_storage_mb: Some(80_000),
                verify_sha256: Some(false),
                ..Default::default()
            },
            // 2. Explicit "nominal" with thermal_measured: None
            CompatibilityProbeOverride {
                platform: Some("android".to_string()),
                total_ram_mb: Some(16_384),
                available_ram_mb: Some(10_240),
                ram_available_measured: Some(true),
                free_storage_mb: Some(80_000),
                thermal_state: Some("nominal".to_string()),
                thermal_measured: None,
                verify_sha256: Some(false),
                ..Default::default()
            },
            // 3. Explicit "nominal" with thermal_measured: Some(false)
            CompatibilityProbeOverride {
                platform: Some("android".to_string()),
                total_ram_mb: Some(16_384),
                available_ram_mb: Some(10_240),
                ram_available_measured: Some(true),
                free_storage_mb: Some(80_000),
                thermal_state: Some("nominal".to_string()),
                thermal_measured: Some(false),
                verify_sha256: Some(false),
                ..Default::default()
            },
        ];

        for ov in &unmeasured_overrides {
            for ctx in [4_096usize, 32_768usize] {
                let report =
                    evaluate_model_compatibility(&unmeasured_profile, None, &tmp.0, ov, None, ctx)
                        .expect("unmeasured thermal compatibility report");
                assert!(
                    !report.device_metrics.thermal_measured,
                    "thermal_measured must remain false at ctx={ctx}"
                );
                assert_eq!(report.models.len(), 10);
                for entry in &report.models {
                    assert_eq!(
                        entry.status,
                        ModelCompatibilityStatus::Incompatible,
                        "unmeasured thermal must reject {} at ctx={ctx}, reasons={:?}",
                        entry.model_id,
                        entry.reasons
                    );
                    assert!(
                        !entry
                            .reasons
                            .iter()
                            .any(|r| r.contains("fits comfortably")),
                        "unmeasured thermal must never publish 'fits comfortably' for {} at ctx={ctx}: {:?}",
                        entry.model_id,
                        entry.reasons
                    );
                }
            }
        }

        // Positive control: measured Nominal + measured 16 GB RAM at 32_768 succeeds for fitting models.
        let measured_ov = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(16_384),
            available_ram_mb: Some(10_240),
            ram_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            verify_sha256: Some(false),
            ..Default::default()
        };
        let measured_report = evaluate_model_compatibility(
            &unmeasured_profile,
            None,
            &tmp.0,
            &measured_ov,
            None,
            32_768,
        )
        .expect("measured 32k report");
        assert!(measured_report.device_metrics.thermal_measured);
        assert_eq!(
            status_by_id(&measured_report, "functiongemma-270m-it"),
            ModelCompatibilityStatus::Compatible
        );
        assert_eq!(
            status_by_id(&measured_report, "lfm3-1.7b-gsq-1gb"),
            ModelCompatibilityStatus::Compatible
        );
    }

    fn build_minimal_gguf_v3_with_arch(arch: &str) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes()); // version 3
        buf.extend_from_slice(&0u64.to_le_bytes()); // tensor_count = 0
        buf.extend_from_slice(&1u64.to_le_bytes()); // kv_count = 1
        let key = b"general.architecture";
        buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
        buf.extend_from_slice(key);
        buf.extend_from_slice(&8u32.to_le_bytes()); // GGUF_TYPE_STRING = 8
        let val = arch.as_bytes();
        buf.extend_from_slice(&(val.len() as u64).to_le_bytes());
        buf.extend_from_slice(val);
        buf
    }

    #[test]
    fn p0_3a_unsupported_architecture_and_invalid_gguf_header_rejected_fail_closed() {
        assert!(is_supported_gguf_architecture_for_model(
            "functiongemma-270m-it",
            "gemma3"
        ));
        assert!(is_supported_gguf_architecture_for_model(
            MEDGEMMA_E4B_Q4_K_XL_MODEL_ID,
            "gemma4"
        ));
        assert!(!is_supported_gguf_architecture_for_model(
            MEDGEMMA_E4B_Q4_K_XL_MODEL_ID,
            "llama"
        ));
        assert!(!is_supported_gguf_architecture_for_model(
            "functiongemma-270m-it",
            "alien_arch"
        ));
        assert!(!is_supported_gguf_architecture_for_model(
            "lfm3-1.7b-gsq-1gb",
            "gemma4"
        ));

        let tmp = ScopedTempDir::new("p0_3a_bad_arch_header");
        let models_dir = tmp.0.join("models");
        std::fs::create_dir_all(&models_dir).expect("create models dir");

        // 1. Valid GGUF header but unsupported/mismatched architecture ("llama") cached for MedGemma.
        let medgemma_spec = crate::privacy::find_pinned_model(MEDGEMMA_E4B_Q4_K_XL_MODEL_ID)
            .expect("medgemma pinned spec");
        let medgemma_filename = crate::privacy::pinned_model_filename(medgemma_spec);
        std::fs::write(
            models_dir.join(medgemma_filename),
            build_minimal_gguf_v3_with_arch("llama"),
        )
        .expect("write wrong-arch gguf");

        // 2. Corrupt/invalid non-GGUF header cached for FunctionGemma.
        let router_spec =
            crate::privacy::find_pinned_model("functiongemma-270m-it").expect("router pinned spec");
        let router_filename = crate::privacy::pinned_model_filename(router_spec);
        std::fs::write(
            models_dir.join(router_filename),
            b"NOT_A_GGUF_HEADER_0123456789ABCDEF",
        )
        .expect("write corrupt header");

        let profile = probe_host_device_profile(PrivacyMode::SovereignDeviceOnly);
        let flagship_ov = CompatibilityProbeOverride {
            platform: Some("android".to_string()),
            total_ram_mb: Some(16_384),
            available_ram_mb: Some(10_240),
            ram_available_measured: Some(true),
            free_storage_mb: Some(80_000),
            thermal_state: Some("nominal".to_string()),
            thermal_measured: Some(true),
            verify_sha256: Some(false),
            ..Default::default()
        };
        let report = evaluate_model_compatibility(
            &profile,
            None,
            &tmp.0,
            &flagship_ov,
            Some(&models_dir),
            4_096,
        )
        .expect("compatibility report");

        let medgemma_entry = report
            .models
            .iter()
            .find(|m| m.model_id == MEDGEMMA_E4B_Q4_K_XL_MODEL_ID)
            .expect("medgemma entry");
        assert_eq!(
            medgemma_entry.status,
            ModelCompatibilityStatus::Incompatible
        );
        assert!(medgemma_entry.cached_on_disk);
        assert!(!medgemma_entry.sha256_verified);
        assert!(
            medgemma_entry
                .reasons
                .iter()
                .any(|r| r.contains("unsupported")
                    || r.contains("architecture")
                    || r.contains("llama")),
            "expected architecture mismatch reason, got {:?}",
            medgemma_entry.reasons
        );

        let router_entry = report
            .models
            .iter()
            .find(|m| m.model_id == "functiongemma-270m-it")
            .expect("router entry");
        assert_eq!(router_entry.status, ModelCompatibilityStatus::Incompatible);
        assert!(router_entry.cached_on_disk);
        assert!(!router_entry.sha256_verified);
        assert!(
            router_entry
                .reasons
                .iter()
                .any(|r| r.to_ascii_lowercase().contains("gguf")
                    || r.to_ascii_lowercase().contains("header")),
            "expected invalid GGUF header reason, got {:?}",
            router_entry.reasons
        );
    }
}
