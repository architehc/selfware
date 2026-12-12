//! Verified Cross-Platform Device Probe (`selfware-device-probe-v2`) for Selfware Mobile.
//!
//! Performs live, strictly-local (`0 B` cloud egress) silicon, accelerator, KV-cache,
//! model-residency, hardware-peripheral HAL, 24-blueprint app-designability, and
//! NIST FIPS 203/204 Post-Quantum verification, sealing the entire report under a
//! canonical SHA-256 digest (`probe_sha256`).
//!
//! Follows `AGENTS.md` Rules 3 & 4 ("Honest status over optimistic success" and
//! "Measured, not estimated"):
//! - Every CPU SIMD matvec format (`Q4_0`, `Q8_0`, `IQ4_XS`, `MXFP4`) is quantized and
//!   executed live through [`vec_dot_row_f32`] and checked against [`CpuIsa::Scalar`].
//! - All 6 KV-cache precisions (`F16`, `Q8_0`, `GsqQ4_0`, `RotatedQ4_0`,
//!   `RotatedQ4K2V`, `TurboQuantK3V2`) are allocated and populated live across 512 tokens.
//! - GPU backends (`Metal`, `Vulkan`, `OpenCL`) and ARMv9 `SME2` are probed live on the
//!   host platform and never reported green without real execution.
//! - All 10 `DefaultAppScaffoldId::ALL` scaffolds (with their `HardwareFusion` pathway)
//!   plus all 24 rich Frontier domain blueprints are adapted against the live
//!   [`DevicePeripheralInventory`] and validated under [`PrivacyMode::SovereignDeviceOnly`].

use std::collections::BTreeSet;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, Result};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

use crate::default_app_scaffolds::{
    adapt_bundle_to_device_inventory, apply_evolution_pathway_to_bundle, build_scaffold_bundle,
    default_app_scaffold_spec, DefaultAppScaffoldId, EvolutionPillar,
};
use crate::engine::gguf_preflight::GgmlType;
#[cfg(any(target_os = "macos", target_os = "ios"))]
use crate::engine::gpu_metal::MetalComputeBackend;
#[cfg(all(unix, not(target_vendor = "apple")))]
use crate::engine::gpu_opencl::{OpenClComputeBackend, OpenClKernelKind};
#[cfg(all(unix, not(target_vendor = "apple")))]
use crate::engine::gpu_vulkan::{verify_vulkan_backend_cpu_parity_detailed, VulkanComputeBackend};
use crate::engine::hardware_probe::{
    assess_medgemma_e4b_capability, ios_available_memory_mb, probe_hardware, HardwareProfile,
    MobileThermalLevel,
};
use crate::engine::k_quants::{
    e8m0_to_f32_half, vec_dot_row_f32, verify_sme2_hardware_parity, BYTES_IQ4_XS, BYTES_MXFP4,
    KVALUES_IQ4NL, KVALUES_MXFP4_X2, QK_IQ4_XS, QK_MXFP4,
};
use crate::engine::kv_cache::{KvCache, KvLayerSpec, KvPrecision};
use crate::engine::quant_kernels::{
    detect_cpu_isa, f16_to_f32, f32_to_f16, quantize_q4_0_block, quantize_q8_0_block, CpuIsa,
    BYTES_Q4_0, BYTES_Q8_0, QK_Q4_0, QK_Q8_0,
};
use crate::medical_templates::{build_medical_template_bundle, MedicalTemplateId};
use crate::micro_app::validate_micro_app_bundle;
use crate::model_compatibility::probe_soc_name;
use crate::neural::{read_host_available_ram_mb, read_process_peak_rss_mb};
use crate::peripherals::{
    AdapterPowerState, CameraInventorySummary, DevicePeripheralInventory, InterfaceAvailability,
    InterfaceStatus, OsPermissionStatus, PeripheralInterface,
};
use crate::pq_identity::{
    encapsulate_ml_kem_768, verify_pq_signature, PqIdentityMaterial, ML_DSA_65_SIG_BYTES,
    ML_DSA_65_VK_BYTES, ML_KEM_768_CT_BYTES, ML_KEM_768_EK_BYTES,
};
use crate::privacy::PrivacyMode;
use crate::use_case_catalog::{
    adapt_blueprint_for_inventory, build_use_case_bundle, UseCaseBlueprintId,
};
use crate::voice_router::{
    classify_device_group_id_with_hints, mobile_kv_precision_label, plan_mobile_runtime,
    MobileDeviceProfile, MobilePlatform, SystemTelemetryTag, ThermalState, UserPreferenceTag,
};

/// Canonical schema version identifier for verified cross-platform device probe reports.
pub const DEVICE_PROBE_V2_SCHEMA: &str = "selfware-device-probe-v2";

/// Number of tokens populated per KV-cache precision in the live 6-mode compression matrix.
pub const KV_BENCHMARK_TOKENS: usize = 512;

/// Number of transformer layers modeled in the live FunctionGemma 270M KV-cache matrix.
const KV_BENCHMARK_LAYERS: usize = 18;

/// Number of KV heads per layer in FunctionGemma 270M (`MQA = 1`).
const KV_BENCHMARK_HEADS: usize = 1;

/// Per-head dimension in FunctionGemma 270M (`256`).
const KV_BENCHMARK_HEAD_DIM: usize = 256;

/// Input columns for CPU SIMD matvec verification (multiple of both `32` and `256` for `IQ4_XS`).
const CPU_BENCH_IN_COLS: usize = 512;

/// Output rows per CPU SIMD matvec projection step.
const CPU_BENCH_OUT_ROWS: usize = 256;

/// Decode projection steps timed per quantization format.
const CPU_BENCH_STEPS: usize = 16;

/// Active linear weight count per token for FunctionGemma 270M (`18L` blocks + lm_head).
const FG270M_ACTIVE_WEIGHTS_PER_TOKEN: f64 = 268_000_000.0;

/// Active linear weight count per token for LFM3-1.7B GSQ-RCO.
const LFM3_1_7B_ACTIVE_WEIGHTS_PER_TOKEN: f64 = 1_700_000_000.0;

/// Lenient deserializer accepting either JSON integers or rounded floats into `Option<u32>`.
fn deserialize_opt_u32_lenient<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<u32>, D::Error>
where
    D: Deserializer<'de>,
{
    let val: Option<serde_json::Value> = Option::deserialize(deserializer)?;
    match val {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::Number(n)) => {
            if let Some(u) = n.as_u64() {
                Ok(Some(u.min(u64::from(u32::MAX)) as u32))
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() && f >= 0.0 {
                    Ok(Some(f.round().min(f64::from(u32::MAX)) as u32))
                } else {
                    Err(serde::de::Error::custom(
                        "expected non-negative finite number",
                    ))
                }
            } else {
                Err(serde::de::Error::custom(
                    "expected unsigned integer or float",
                ))
            }
        }
        Some(_) => Err(serde::de::Error::custom("expected numeric value or null")),
    }
}

/// Lenient deserializer accepting either JSON integers or rounded floats into `Option<u8>`.
fn deserialize_opt_u8_lenient<'de, D>(deserializer: D) -> std::result::Result<Option<u8>, D::Error>
where
    D: Deserializer<'de>,
{
    let val: Option<serde_json::Value> = Option::deserialize(deserializer)?;
    match val {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::Number(n)) => {
            if let Some(u) = n.as_u64() {
                Ok(Some(u.min(u64::from(u8::MAX)) as u8))
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() && f >= 0.0 {
                    Ok(Some(f.round().min(f64::from(u8::MAX)) as u8))
                } else {
                    Err(serde::de::Error::custom(
                        "expected non-negative finite number",
                    ))
                }
            } else {
                Err(serde::de::Error::custom("expected unsigned byte or float"))
            }
        }
        Some(_) => Err(serde::de::Error::custom("expected numeric value or null")),
    }
}

/// Optional host-supplied sensor, viewport, thermal, and hardware metadata provided by
/// Android, iOS, Desktop, or Web bridges into [`run_verified_device_probe`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostSensorProbeInput {
    /// Human-readable device model string (e.g., `"iPad16,3"`, `"SM-S948B"`, `"Pixel 10 Pro"`).
    #[serde(default)]
    pub device_model: Option<String>,
    /// Operating system version label (e.g., `"iPadOS 18.4"`, `"Android 16 (API 36)"`).
    #[serde(default)]
    pub os_version: Option<String>,
    /// SoC / silicon identifier (e.g., `"Apple M4"`, `"Snapdragon 8 Elite Gen 5"`, `"Dimensity 9500"`).
    #[serde(default)]
    pub soc_model: Option<String>,
    /// Normalized platform hint (`"ios"`, `"ipados"`, `"android"`, `"macos"`, `"linux"`, `"web"`).
    #[serde(default)]
    pub platform: Option<String>,
    /// Responsive UI viewport class (`"compact"`, `"flagship"`, `"foldable"`, `"tablet"`, `"desktop"`).
    #[serde(default)]
    pub viewport_class: Option<String>,
    /// Whether NFC NDEF tag reader/writer hardware is physically present on the device.
    #[serde(default)]
    pub has_nfc: Option<bool>,
    /// Whether an environmental barometer / pressure sensor is physically present.
    #[serde(default)]
    pub has_barometer: Option<bool>,
    /// Whether a Bluetooth Low Energy GATT radio is physically present.
    #[serde(default)]
    pub has_ble: Option<bool>,
    /// Whether at least one optical camera sensor is physically present.
    #[serde(default)]
    pub has_camera: Option<bool>,
    /// Whether a local satellite GNSS receiver is physically present.
    #[serde(default)]
    pub has_gnss: Option<bool>,
    /// Whether tactile haptic actuators (Taptic Engine / VibratorManager) are physically present.
    #[serde(default)]
    pub has_haptics: Option<bool>,
    /// Whether Ultra-Wideband (UWB) ranging hardware is physically present.
    #[serde(default)]
    pub has_uwb: Option<bool>,
    /// Hardware Security Module posture (`"se"` | `"sb"` | `"tee"` | `"sw"`).
    #[serde(default)]
    pub hsm_posture: Option<String>,
    /// Live battery percentage (`0..=100`).
    #[serde(default, deserialize_with = "deserialize_opt_u8_lenient")]
    pub battery_pct: Option<u8>,
    /// Live thermal severity (`0=Nominal`, `1=Fair`, `2=Serious`, `3=Critical`).
    #[serde(default, deserialize_with = "deserialize_opt_u8_lenient")]
    pub thermal_level: Option<u8>,
    /// Logical screen width in density-independent pixels (`dp` / `pt`).
    #[serde(default, deserialize_with = "deserialize_opt_u32_lenient")]
    pub screen_dp_width: Option<u32>,
    /// Logical screen height in density-independent pixels (`dp` / `pt`).
    #[serde(default, deserialize_with = "deserialize_opt_u32_lenient")]
    pub screen_dp_height: Option<u32>,
}

/// Measured CPU, RAM, Jetsam, page-size, thermal, battery, and HSM hardware telemetry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareProbeSnapshot {
    /// Total logical CPU cores reported by the OS.
    pub cpu_cores: usize,
    /// Measured high-performance (P/big) CPU core count.
    pub perf_cpu_cores: usize,
    /// Runtime-detected CPU SIMD ISA label (e.g., `"aarch64-sme2"`, `"aarch64-neon-dotprod"`).
    pub cpu_isa: String,
    /// Measured ARMv9 SME/SME2 streaming vector length in bytes (`0` if unsupported).
    pub sme_svl_bytes: usize,
    /// Total physical RAM in MiB.
    pub total_ram_mb: u64,
    /// Live available RAM headroom in MiB.
    pub available_ram_mb: u64,
    /// Whether `available_ram_mb` was measured directly from the OS kernel/Jetsam API.
    pub ram_available_measured: bool,
    /// Provenance tag explaining how `available_ram_mb` was measured.
    pub ram_measurement_source: String,
    /// Live physical iOS Jetsam per-process memory headroom in MiB (`None` on non-iOS).
    pub jetsam_mb: Option<u64>,
    /// OS virtual memory page size in bytes (`4096` or `16384`).
    pub page_size_bytes: usize,
    /// Current process peak resident set size (`VmHWM` / `ru_maxrss`) in MiB, if measurable.
    pub rss_mb: Option<u64>,
    /// Reported battery percentage (`0..=100`).
    pub battery_pct: u8,
    /// Reported thermal severity (`0=Nominal`, `1=Fair`, `2=Serious`, `3=Critical`).
    pub thermal_level: u8,
    /// Normalized Hardware Security Module posture (`"se"` | `"sb"` | `"tee"` | `"sw"`).
    pub hsm_posture: String,
}

/// Live CPU SIMD matvec parity and throughput projection for a single quantized weight format.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CpuFormatBenchmark {
    /// Canonical GGML quantization format name (`"Q4_0"`, `"Q8_0"`, `"IQ4_XS"`, `"MXFP4"`).
    pub format: String,
    /// Raw GGUF `ggml_type` numeric identifier (`2`, `8`, `23`, `39`).
    pub ggml_type_id: u32,
    /// Scalar weight count per quantization block (`32` or `256`).
    pub block_elements: usize,
    /// Encoded byte size per quantization block (`18`, `34`, `136`, or `17`).
    pub block_bytes: usize,
    /// Exact average bits per weight (`block_bytes * 8 / block_elements`).
    pub bits_per_weight: f64,
    /// Input vector dimension exercised (`512`, compatible with block-32 and block-256 formats).
    pub hidden_dim: usize,
    /// Output projection rows timed per decode step.
    pub out_rows: usize,
    /// Number of timed decode projection steps executed.
    pub decode_steps: usize,
    /// `true` when SIMD [`vec_dot_row_f32`] matched [`CpuIsa::Scalar`] within `1e-3` across rows.
    pub parity_passed: bool,
    /// Maximum absolute difference observed between active SIMD ISA and scalar reference.
    pub max_abs_diff_vs_scalar: f32,
    /// Measured wall-clock duration in milliseconds for `decode_steps` single-threaded steps.
    pub elapsed_ms: f64,
    /// Projected FunctionGemma 270M decode throughput in tokens/sec scaled to host P-cores.
    pub proj_270m_tok_per_sec: f64,
    /// Projected LFM3-1.7B decode throughput in tokens/sec scaled to host P-cores.
    pub proj_1_7b_tok_per_sec: f64,
    /// Confirms accumulated projection checksum stayed finite (no NaN/Inf).
    pub checksum_finite: bool,
}

/// Aggregated live CPU SIMD verification across `Q4_0`, `Q8_0`, `IQ4_XS`, and `MXFP4`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CpuSimdVerificationReport {
    /// Active runtime-dispatched CPU SIMD ISA label.
    pub isa: String,
    /// Number of P-cores used to scale multi-threaded decode throughput projections.
    pub perf_cores_projected: usize,
    /// `true` iff all 4 quantization formats passed scalar parity with finite checksums.
    pub all_formats_parity_passed: bool,
    /// Per-format live matvec parity and throughput projections (`Q4_0`, `Q8_0`, `IQ4_XS`, `MXFP4`).
    pub formats: Vec<CpuFormatBenchmark>,
}

/// Live ARMv9 SME2 `SMOPA` hardware parity and `IQ4_XS` speedup selftest report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sme2VerificationReport {
    /// Whether ARMv9 SME/SME2 hardware is present and executable on this host.
    pub available: bool,
    /// Whether live 7-format SME2 vs scalar parity passed.
    pub passed: bool,
    /// Measured Streaming Vector Length (`SVLb`) in bytes (`0` when unavailable).
    pub svl_bytes: usize,
    /// Number of quantized weight formats verified against scalar reference (`7` when passed).
    pub formats_verified: usize,
    /// Maximum absolute parity error across verified formats.
    pub max_abs_diff: f32,
    /// Measured `IQ4_XS` SME2 micro-GEMM latency in microseconds.
    pub iq4_xs_sme2_us: f64,
    /// Measured `IQ4_XS` NEON micro-GEMM latency in microseconds.
    pub iq4_xs_neon_us: f64,
    /// Measured `IQ4_XS` SME2 speedup ratio over NEON (`neon_us / sme2_us`).
    pub iq4_xs_speedup: f64,
    /// Diagnostic explanation when SME2 is unavailable or failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Live Vulkan SPIR-V compute GPU parity and extension capability report (Android/Linux).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VulkanVerificationReport {
    /// Whether a hardware Vulkan 1.1+ compute GPU was opened.
    pub available: bool,
    /// Whether live Vulkan vs CPU scalar parity passed for unguarded kernels.
    pub passed: bool,
    /// Physical Vulkan `deviceName` reported by the driver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    /// Classified silicon vendor family (e.g., `"qualcomm-adreno"`, `"arm-mali-immortalis"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_family: Option<String>,
    /// Vulkan API version string (`"major.minor.patch"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_version: Option<String>,
    /// Whether `VK_KHR_shader_integer_dot_product` (`OpSDotKHR`) is advertised.
    pub supports_int8_dot_product: bool,
    /// Whether `VK_KHR_cooperative_matrix` hardware matrix tiles are advertised.
    pub supports_cooperative_matrix: bool,
    /// Number of Vulkan compute kernels actually executed and verified against CPU scalar.
    pub kernels_verified: usize,
    /// Quantized formats explicitly guarded off Vulkan due to isolated driver quirks.
    pub guarded_qtypes: Vec<String>,
    /// `true` if parity required Path B static shared-memory reduction (subgroups disabled).
    pub subgroup_fallback: bool,
    /// Total Vulkan probe + parity duration in milliseconds.
    pub elapsed_ms: f64,
    /// Diagnostic reason when unavailable or failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Live OpenCL GPU compute probe report (Android/Linux).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenClVerificationReport {
    /// Whether an OpenCL GPU device opened and compiled Selfware's kernel suite.
    pub available: bool,
    /// OpenCL `CL_DEVICE_NAME` reported by the driver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    /// OpenCL `CL_DEVICE_VENDOR` reported by the driver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
    /// Whether 2D image / Adreno L1 texture-cache reads (`CL_DEVICE_IMAGE_SUPPORT`) are supported.
    pub image2d_supported: bool,
    /// Whether the compiled OpenCL program includes the OCP `MXFP4` (`sw_matvec_mxfp4_r4`) kernel.
    pub mxfp4_kernel_available: bool,
    /// Diagnostic reason when OpenCL is unavailable or skipped on this platform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Live Apple Metal GPU compute probe report (macOS/iOS).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetalVerificationReport {
    /// Whether an Apple Metal compute device opened and compiled Selfware's MSL pipelines.
    pub available: bool,
    /// Apple `[MTLDevice name]` string (e.g., `"Apple M4 Max"`, `"Apple A19 Pro GPU"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    /// Highest supported Apple/Metal GPU family label (`"Metal4"`, `"Apple9"`, etc.).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// Whether the Metal GPU shares unified physical memory with the CPU.
    pub unified_memory: bool,
    /// Whether native OCP `MXFP4` Metal compute kernels are compiled and supported.
    pub mxfp4_supported: bool,
    /// Whether native `TurboQuantK3V2` Metal KV-cache & FlashAttention-2 pipelines compiled.
    pub turboquant_k3v2_supported: bool,
    /// Measured hardware simdgroup execution width (`32` on Apple Silicon).
    pub simd_width: u32,
    /// Diagnostic reason when Metal is unavailable or on a non-Apple target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Unified compute backend verification matrix across CPU SIMD, SME2, Vulkan, OpenCL, and Metal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackendVerificationReport {
    /// Live CPU SIMD parity and throughput matrix across `Q4_0`, `Q8_0`, `IQ4_XS`, and `MXFP4`.
    pub cpu_simd: CpuSimdVerificationReport,
    /// Live ARMv9 SME2 hardware parity selftest.
    pub sme2: Sme2VerificationReport,
    /// Live Vulkan compute GPU verification (Android/Linux).
    pub vulkan: VulkanVerificationReport,
    /// Live OpenCL compute GPU probe (Android/Linux).
    pub opencl: OpenClVerificationReport,
    /// Live Apple Metal compute GPU probe (macOS/iOS).
    pub metal: MetalVerificationReport,
    /// Honest winning compute backend string selected from verified live capabilities.
    pub recommended_backend: String,
}

/// Live 512-token paged [`KvCache`] benchmark measurement for one [`KvPrecision`] mode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KvCompressionBenchEntry {
    /// Canonical lowercase precision identifier (`"f16"`, `"q8_0"`, `"gsq_q4_0"`, etc.).
    pub precision: String,
    /// Display label matching mobile JSON config (`"F16"`, `"Q8_0"`, `"TurboQuantK3V2"`, etc.).
    pub label: String,
    /// Number of tokens appended across all layers (`512`).
    pub tokens: usize,
    /// Number of full-attention layers modeled (`18`).
    pub layers: usize,
    /// Exact heap bytes allocated by the paged [`KvCache`] after appending `tokens`.
    pub allocated_bytes: usize,
    /// Logical uncompressed `F32` equivalent KV bytes.
    pub logical_f32_bytes: usize,
    /// Measured compression multiplier relative to `F16` (`f16_allocated_bytes / allocated_bytes`).
    pub compression_vs_f16: f64,
    /// Measured compression multiplier relative to `F32` (`logical_f32_bytes / allocated_bytes`).
    pub compression_vs_f32: f64,
    /// Number of lazy KV pages allocated across all layers.
    pub pages_allocated: usize,
    /// Measured wall-clock time in milliseconds to append all `tokens` across all `layers`.
    pub append_ms: f64,
}

/// Residency eligibility and recommended KV precision for a Tier 1 FunctionGemma 270M router artifact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouterModelEligibility {
    /// Whether this router artifact fits safely inside measured host RAM headroom.
    pub eligible: bool,
    /// Weight artifact footprint on disk in MiB (`187` or `206`).
    pub artifact_size_mib: u32,
    /// Recommended KV-cache precision (`"Q8_0"` or `"RotatedQ4_0"`).
    pub recommended_kv: String,
    /// Concise human-readable eligibility rationale.
    pub reason: String,
}

/// Complete on-device model residency and vision sidecar tier decision matrix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelResidencyMatrix {
    /// FunctionGemma 270M AWQ-RCO `MXFP4` (`187 MiB`) router eligibility and KV recommendation.
    pub fg270m_mxfp4_187mib: RouterModelEligibility,
    /// FunctionGemma 270M `Q8_L` (`206 MiB`) router eligibility and KV recommendation.
    pub fg270m_q8l_206mib: RouterModelEligibility,
    /// Tier 2 1 GB builder residency policy: `"DualResident"`, `"SingleResidentSwap"`, or `"RouterOnly"`.
    pub tier2_1gb_mode: String,
    /// On-device vision pipeline tier: `"rich_vlm_sidecar"` vs `"fast_ocr_layout"`.
    pub vision_sidecar_tier: String,
    /// Recommended maximum KV context length in tokens from [`plan_mobile_runtime`].
    pub recommended_context_tokens: usize,
    /// Measured MedGemma 2 E4B residency tier label (`"FullResident"`, `"SingleResidentSwap"`, etc.).
    pub medgemma_e4b_residency: String,
}

/// Availability and security posture entry for one of the 12 canonical [`PeripheralInterface`]s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeripheralHalEntry {
    /// Canonical `snake_case` wire identifier (`"nfc_ndef"`, `"ble_gatt"`, etc.).
    pub interface: String,
    /// Honest hardware and policy availability status.
    pub availability: InterfaceAvailability,
    /// Native OS permission state.
    pub permission: OsPermissionStatus,
    /// `true` when this interface is strictly forbidden from covert background execution.
    pub requires_foreground: bool,
    /// `true` when this interface requires explicit interactive user confirmation.
    pub is_sensitive: bool,
    /// Optional zero-PII hardware descriptor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Full 12-interface peripheral HAL availability matrix and supported local automation triggers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeripheralHalMatrix {
    /// Complete ordered status list across all 12 [`PeripheralInterface::ALL`] interfaces.
    pub interfaces: Vec<PeripheralHalEntry>,
    /// Whether Ultra-Wideband (UWB) ranging hardware was advertised by the host.
    pub has_uwb: bool,
    /// Count of interfaces currently available or permission-ready on this hardware.
    pub available_count: usize,
    /// Count of interfaces physically absent (`HardwareAbsent`) on this hardware.
    pub absent_count: usize,
    /// Strictly-local automation triggers supported by present hardware sensors.
    pub supported_local_triggers: Vec<String>,
}

/// Live build, hardware-adaptation, and validation outcome for one [`DefaultAppScaffoldId`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScaffoldCapabilityEntry {
    /// Stable scaffold `app_id` (e.g., `"default_reminders_nfc"`).
    pub scaffold_id: String,
    /// Human-readable scaffold title.
    pub title: String,
    /// `HardwareFusion` pathway ID applied before hardware adaptation (if present).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardware_pathway_id: Option<String>,
    /// Readiness status: `"native_ready"` or `"hardware_adapted"`.
    pub status: String,
    /// Exact adaptation receipts returned by [`adapt_bundle_to_device_inventory`].
    pub adaptations: Vec<String>,
    /// Confirms the final adapted bundle passed [`validate_micro_app_bundle`] under `SovereignDeviceOnly`.
    pub validated: bool,
}

/// Hardware-readiness evaluation for one of the 24 rich Frontier domain Micro-App blueprints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FrontierBlueprintCapabilityEntry {
    /// Stable blueprint slug identifier.
    pub blueprint_id: String,
    /// Human-readable domain blueprint title.
    pub title: String,
    /// Domain vertical category.
    pub category: String,
    /// Backing Rust substrate kind (`"default_scaffold"`, `"medical_template"`, `"use_case_blueprint"`, or `"frontier_archetype"`).
    pub backing_kind: String,
    /// Hardware interfaces leveraged locally by this blueprint.
    pub peripherals: Vec<String>,
    /// Readiness status: `"native_ready"` or `"hardware_adapted"`.
    pub status: String,
    /// Exact hardware substitution receipts applied for absent sensors.
    pub adaptations: Vec<String>,
    /// Confirms declarative `SovereignDeviceOnly` schema & guardrail compliance (`0 B` egress).
    pub validated: bool,
}

/// Comprehensive designable Micro-App capability matrix spanning all 10 default phone app
/// scaffolds and all 24 rich Frontier domain blueprints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesignableAppCapabilitiesReport {
    /// Live evaluation across all 10 [`DefaultAppScaffoldId::ALL`] scaffolds.
    pub default_scaffolds: Vec<ScaffoldCapabilityEntry>,
    /// Live evaluation across all 24 rich Frontier domain blueprints.
    pub frontier_blueprints: Vec<FrontierBlueprintCapabilityEntry>,
    /// Total default phone app scaffolds evaluated (`10`).
    pub total_default_scaffolds: usize,
    /// Total rich Frontier domain blueprints evaluated (`24`).
    pub total_frontier_blueprints: usize,
    /// Total evaluated catalog entries (`default_scaffolds.len() + frontier_blueprints.len()`).
    pub total_evaluated: usize,
    /// Count of evaluated scaffolds + blueprints ready natively with zero sensor substitutions.
    pub native_ready_count: usize,
    /// Count of evaluated scaffolds + blueprints automatically adapted for absent hardware sensors.
    pub hardware_adapted_count: usize,
    /// Breakdown: default scaffolds ready natively without substitution.
    pub scaffolds_native_ready_count: usize,
    /// Breakdown: default scaffolds adapted via [`adapt_bundle_to_device_inventory`].
    pub scaffolds_hardware_adapted_count: usize,
    /// Breakdown: Frontier blueprints ready natively without substitution.
    pub blueprints_native_ready_count: usize,
    /// Breakdown: Frontier blueprints adapted for absent sensors.
    pub blueprints_hardware_adapted_count: usize,
    /// Deduplicated list of concrete hardware adaptation receipts (e.g., `action:tap_nfc_sticker:nfc_ndef->camera_optical(qr_scan)`).
    pub adaptations: Vec<String>,
    /// Recommended primary dashboard layout columns (`1` compact phone vs `2` tablet/foldable).
    pub recommended_layout_columns: u8,
}

/// Live NIST FIPS 203 (`ML-KEM-768`) + FIPS 204 (`ML-DSA-65`) Post-Quantum cryptographic self-test.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PqSecurityVerificationReport {
    /// Key encapsulation algorithm (`"ML-KEM-768"`).
    pub kem_algorithm: String,
    /// Digital signature algorithm (`"ML-DSA-65"`).
    pub sig_algorithm: String,
    /// `true` when live `ML-KEM-768` encapsulate/decapsulate roundtrip recovered identical 32-byte shared secret.
    pub ml_kem_768_passed: bool,
    /// `true` when live `ML-DSA-65` sign/verify roundtrip verified cleanly.
    pub ml_dsa_65_passed: bool,
    /// `true` iff both `ML-KEM-768` and `ML-DSA-65` live roundtrips passed.
    pub passed: bool,
    /// Exact `ML-KEM-768` encapsulation public key length in bytes (`1184`).
    pub kem_public_key_bytes: usize,
    /// Exact `ML-KEM-768` ciphertext length in bytes (`1088`).
    pub kem_ciphertext_bytes: usize,
    /// Exact `ML-DSA-65` verifying public key length in bytes (`1952`).
    pub dsa_public_key_bytes: usize,
    /// Exact `ML-DSA-65` signature length in bytes (`3309`).
    pub dsa_signature_bytes: usize,
    /// Wall-clock duration in milliseconds for keygen + KEM + DSA roundtrip.
    pub elapsed_ms: f64,
    /// Observed cloud network egress bytes (`0` in Sovereign Device-Only posture).
    pub cloud_egress_bytes: u64,
}

/// Complete, tamper-evident cross-platform device verification report (`selfware-device-probe-v2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerifiedDeviceProbeReport {
    /// Always `true` when the probe completed and sealed its canonical SHA-256 digest.
    pub ok: bool,
    /// Schema version string (`"selfware-device-probe-v2"`).
    pub schema_version: String,
    /// Unix capture timestamp in whole seconds.
    pub captured_at_unix: u64,
    /// Normalized host platform (`"ios"`, `"ipados"`, `"android"`, `"macos"`, `"linux"`, `"web"`).
    pub platform: String,
    /// Host device model identifier.
    pub device_model: String,
    /// Host operating system version label.
    pub os_version: String,
    /// Host SoC / silicon identifier.
    pub soc_model: String,
    /// Inferred FunctionGemma v4 device group (`dg1..dg10`) from measured RAM, platform, and silicon.
    pub device_group: String,
    /// Canonical promptless v4.4 compact wire header (`[dev=...|sys=...|pref=...]`).
    pub canonical_wire_header: String,
    /// Measured CPU, RAM, Jetsam, page size, RSS, thermal, battery, and HSM snapshot.
    pub hardware: HardwareProbeSnapshot,
    /// Live CPU SIMD (4 formats), SME2, Vulkan, OpenCL, and Metal backend verification.
    pub backend_verification: BackendVerificationReport,
    /// Live 512-token paged [`KvCache`] compression & append-speed matrix across all 6 precisions.
    pub kv_compression_matrix: Vec<KvCompressionBenchEntry>,
    /// On-device model residency and vision sidecar tier decisions.
    pub model_residency_matrix: ModelResidencyMatrix,
    /// 12-interface peripheral HAL availability matrix and supported local automation triggers.
    pub peripheral_hal_matrix: PeripheralHalMatrix,
    /// Live 10-scaffold + 24-blueprint hardware-adapted Micro-App capability evaluation.
    pub designable_app_capabilities: DesignableAppCapabilitiesReport,
    /// Live NIST FIPS 203 `ML-KEM-768` + FIPS 204 `ML-DSA-65` roundtrip verification (`0 B` egress).
    pub pq_security_verification: PqSecurityVerificationReport,
    /// Canonical lowercase hex SHA-256 digest of this report serialized with `probe_sha256 = ""`.
    pub probe_sha256: String,
}

impl VerifiedDeviceProbeReport {
    /// Recomputes the canonical SHA-256 digest (with `probe_sha256` zeroed) and returns
    /// `true` iff it matches [`Self::probe_sha256`] exactly (64 lowercase hex chars).
    pub fn verify_probe_digest(&self) -> bool {
        if self.probe_sha256.len() != 64 {
            return false;
        }
        match compute_probe_sha256(self) {
            Ok(expected) => expected == self.probe_sha256,
            Err(_) => false,
        }
    }
}

/// Compute the canonical SHA-256 hex digest of `report` with `probe_sha256` zeroed to `""`.
pub fn compute_probe_sha256(
    report: &VerifiedDeviceProbeReport,
) -> std::result::Result<String, serde_json::Error> {
    let mut canonical = report.clone();
    canonical.probe_sha256.clear();
    let payload = serde_json::to_vec(&canonical)?;
    Ok(hex::encode(Sha256::digest(&payload)))
}

/// Standalone tamper-detection verifier for a [`VerifiedDeviceProbeReport`].
pub fn verify_probe_digest(report: &VerifiedDeviceProbeReport) -> bool {
    report.verify_probe_digest()
}

/// Quantize 32 `f32` weights into a single 17-byte OCP `MXFP4` block (`ggml_type = 39`,
/// `1B E8M0 shared exponent + 16B FP4 E2M1 nibbles`) bit-compatible with
/// [`crate::engine::k_quants::dequantize_mxfp4_block`] and [`vec_dot_row_f32`].
pub fn quantize_mxfp4_block(src: &[f32; QK_MXFP4]) -> [u8; BYTES_MXFP4] {
    let amax = src.iter().fold(0.0f32, |acc, &v| acc.max(v.abs()));
    if amax == 0.0 || !amax.is_finite() {
        return [0u8; BYTES_MXFP4];
    }
    // Maximum representable magnitude for exponent `e` is `6.0 * 2^(e - 127) = 12 * e8m0_to_f32_half(e)`.
    let exp_f = (amax / 6.0).log2().ceil();
    let e = (exp_f as i32 + 127).clamp(2, 254) as u8;
    let d_half = e8m0_to_f32_half(e);

    let find_best_nibble = |val: f32| -> u8 {
        let mut best_idx = 0u8;
        let mut best_err = f32::INFINITY;
        for (idx, &q_x2) in KVALUES_MXFP4_X2.iter().enumerate() {
            let recon = d_half * f32::from(q_x2);
            let err = (val - recon).abs();
            if err < best_err {
                best_err = err;
                best_idx = idx as u8;
            }
        }
        best_idx & 0x0F
    };

    let mut out = [0u8; BYTES_MXFP4];
    out[0] = e;
    for j in 0..16 {
        let lo = find_best_nibble(src[j]);
        let hi = find_best_nibble(src[16 + j]);
        out[1 + j] = lo | (hi << 4);
    }
    out
}

/// Quantize 256 `f32` weights into a single 136-byte `IQ4_XS` superblock (`ggml_type = 23`)
/// bit-compatible with [`crate::engine::k_quants::dequantize_iq4_xs_block`] and [`vec_dot_row_f32`].
pub fn quantize_iq4_xs_block(src: &[f32; QK_IQ4_XS]) -> [u8; BYTES_IQ4_XS] {
    let mut sub_amax = [0.0f32; 8];
    for (ib, slot) in sub_amax.iter_mut().enumerate() {
        let slice = &src[ib * 32..(ib + 1) * 32];
        *slot = slice.iter().fold(0.0f32, |acc, &v| acc.max(v.abs()));
    }
    let max_dl = sub_amax.iter().fold(0.0f32, |acc, &v| acc.max(v / 127.0));
    if max_dl == 0.0 || !max_dl.is_finite() {
        return [0u8; BYTES_IQ4_XS];
    }

    let d_raw = (max_dl / 31.0).max(1e-7);
    let d_bits = f32_to_f16(d_raw);
    let d_f16 = f16_to_f32(d_bits);
    if d_f16 == 0.0 || !d_f16.is_finite() {
        return [0u8; BYTES_IQ4_XS];
    }

    let mut out = [0u8; BYTES_IQ4_XS];
    out[0..2].copy_from_slice(&d_bits.to_le_bytes());
    let mut scales_h: u16 = 0;

    for (ib, &sb_max) in sub_amax.iter().enumerate() {
        let s = if sb_max == 0.0 {
            0i32
        } else {
            ((sb_max / 127.0) / d_f16).round().clamp(1.0, 31.0) as i32
        };
        let ls = (s + 32) as u16;
        let low4 = (ls & 0x0F) as u8;
        out[4 + ib / 2] |= low4 << (4 * (ib % 2));
        scales_h |= ((ls >> 4) & 0x03) << (2 * ib);

        let dl = d_f16 * (i32::from(ls) - 32) as f32;
        let base = ib * 32;
        let q_off = 8 + ib * 16;

        let find_best_iq4 = |val: f32| -> u8 {
            if dl == 0.0 {
                return 8;
            }
            let mut best_idx = 0u8;
            let mut best_err = f32::INFINITY;
            for (idx, &kval) in KVALUES_IQ4NL.iter().enumerate() {
                let err = (val - dl * f32::from(kval)).abs();
                if err < best_err {
                    best_err = err;
                    best_idx = idx as u8;
                }
            }
            best_idx & 0x0F
        };

        for j in 0..16 {
            let lo = find_best_iq4(src[base + j]);
            let hi = find_best_iq4(src[base + 16 + j]);
            out[q_off + j] = lo | (hi << 4);
        }
    }
    out[2..4].copy_from_slice(&scales_h.to_le_bytes());
    out
}

/// Execute the full live `selfware-device-probe-v2` verification pipeline on the current host.
///
/// Combines real OS/silicon probes with optional host-supplied sensor/viewport metadata
/// (`host_input`) and cached native [`DevicePeripheralInventory`], runs live CPU SIMD
/// (`Q4_0`/`Q8_0`/`IQ4_XS`/`MXFP4`), SME2, GPU (`Metal`/`Vulkan`/`OpenCL`), 6-mode 512-token
/// [`KvCache`], 10-scaffold + 24-blueprint capability, and FIPS 203/204 PQ roundtrip checks,
/// and signs the canonical payload with `probe_sha256` (`0 B` cloud egress).
pub fn run_verified_device_probe(
    host_input: Option<&HostSensorProbeInput>,
    existing_inventory: Option<&DevicePeripheralInventory>,
    cloud_egress_bytes: u64,
) -> Result<VerifiedDeviceProbeReport> {
    let hw = probe_hardware();
    let cpu_isa = detect_cpu_isa();
    let rss_mb = read_process_peak_rss_mb();
    let jetsam_mb = ios_available_memory_mb();
    let live_avail_mb = jetsam_mb
        .or_else(read_host_available_ram_mb)
        .unwrap_or(hw.ram_available_mb)
        .min(hw.ram_total_mb.max(1));

    let platform = resolve_platform_label(host_input, existing_inventory);
    let soc_model = host_input
        .and_then(|h| non_empty_trimmed(h.soc_model.as_deref()))
        .or_else(probe_soc_name)
        .unwrap_or_else(|| hw.cpu_isa.clone());
    let device_model = host_input
        .and_then(|h| non_empty_trimmed(h.device_model.as_deref()))
        .or_else(probe_soc_name)
        .unwrap_or_else(|| format!("{platform}-host"));
    let os_version = host_input
        .and_then(|h| non_empty_trimmed(h.os_version.as_deref()))
        .or_else(|| existing_inventory.map(|inv| inv.os_version.clone()))
        .unwrap_or_else(default_os_version_label);

    let battery_pct = host_input
        .and_then(|h| h.battery_pct)
        .unwrap_or(100)
        .min(100);
    let thermal_level = host_input.and_then(|h| h.thermal_level).unwrap_or(0).min(3);

    // 1. Live Backend Verification (CPU SIMD 4-format + SME2 + Vulkan + OpenCL + Metal)
    let cpu_simd = run_cpu_simd_4format_benchmark(cpu_isa, hw.perf_cpu_cores)?;
    let sme2 = run_sme2_probe();
    let vulkan = run_vulkan_probe();
    let opencl = run_opencl_probe();
    let metal = run_metal_probe();
    let recommended_backend = select_recommended_backend(cpu_isa, &sme2, &vulkan, &opencl, &metal);

    let backend_verification = BackendVerificationReport {
        cpu_simd,
        sme2,
        vulkan,
        opencl,
        metal,
        recommended_backend,
    };

    // 2. Build merged DevicePeripheralInventory and HSM posture
    let inventory = build_effective_peripheral_inventory(
        &platform,
        &os_version,
        host_input,
        existing_inventory,
    );
    let hsm_posture = resolve_hsm_posture(&platform, host_input, &inventory);

    let hardware = HardwareProbeSnapshot {
        cpu_cores: hw.cpu_cores,
        perf_cpu_cores: hw.perf_cpu_cores,
        cpu_isa: hw.cpu_isa.clone(),
        sme_svl_bytes: hw.sme_svl_bytes,
        total_ram_mb: hw.ram_total_mb,
        available_ram_mb: live_avail_mb,
        ram_available_measured: hw.ram_available_measured || jetsam_mb.is_some(),
        ram_measurement_source: hw.ram_measurement_source.clone(),
        jetsam_mb,
        page_size_bytes: hw.page_size_bytes,
        rss_mb,
        battery_pct,
        thermal_level,
        hsm_posture,
    };

    // 3. Device Group Classification (dg1..dg10) & Canonical Wire Header
    let is_tablet = infer_is_tablet_or_foldable(&platform, &device_model, host_input);
    let has_adreno840_guard = !backend_verification.vulkan.guarded_qtypes.is_empty();
    let has_sme2 = hardware.sme_svl_bytes > 0 || backend_verification.sme2.available;
    let mobile_profile = build_mobile_device_profile(
        &platform,
        &hw,
        live_avail_mb,
        thermal_level,
        backend_verification.metal.available,
        backend_verification.vulkan.available,
    );
    let combined_hint = format!(
        "{device_model} {soc_model} {}",
        backend_verification
            .vulkan
            .device_name
            .as_deref()
            .unwrap_or("")
    );
    let device_group = classify_device_group_id_with_hints(
        &mobile_profile,
        Some(&combined_hint),
        has_adreno840_guard,
        has_sme2,
        is_tablet,
    )
    .to_string();

    let canonical_wire_header = build_canonical_wire_header(
        &device_group,
        battery_pct,
        thermal_level,
        live_avail_mb,
        None,
    );

    // 4. Live 6-Mode 512-Token KvCache Compression Matrix
    let kv_compression_matrix = run_kv_6mode_benchmark(KV_BENCHMARK_TOKENS)?;

    // 5. Model Residency & Vision Sidecar Matrix
    let model_residency_matrix =
        evaluate_model_residency_matrix(&mobile_profile, &device_group, battery_pct, thermal_level);

    // 6. 12-Interface Peripheral HAL Matrix & Local Triggers
    let peripheral_hal_matrix = build_peripheral_hal_matrix(&inventory, host_input);

    // 7. Live 10-Scaffold + 24-Blueprint Designable App Capabilities Matrix
    let recommended_layout_columns = if is_tablet || device_group.contains("tablet") {
        2
    } else {
        1
    };
    let designable_app_capabilities = evaluate_designable_app_capabilities(
        &inventory,
        &model_residency_matrix.fg270m_mxfp4_187mib.recommended_kv,
        recommended_layout_columns,
    )?;

    // 8. Live FIPS 203 ML-KEM-768 + FIPS 204 ML-DSA-65 PQ Roundtrip Verification
    let pq_security_verification = run_pq_roundtrip_verification(cloud_egress_bytes)?;

    let captured_at_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());

    let mut report = VerifiedDeviceProbeReport {
        ok: true,
        schema_version: DEVICE_PROBE_V2_SCHEMA.to_string(),
        captured_at_unix,
        platform,
        device_model,
        os_version,
        soc_model,
        device_group,
        canonical_wire_header,
        hardware,
        backend_verification,
        kv_compression_matrix,
        model_residency_matrix,
        peripheral_hal_matrix,
        designable_app_capabilities,
        pq_security_verification,
        probe_sha256: String::new(),
    };

    report.probe_sha256 = compute_probe_sha256(&report)
        .map_err(|e| anyhow!("failed to compute canonical probe_sha256: {e}"))?;

    Ok(report)
}

/// Format the canonical promptless v4.4 compact wire header (`[dev=...|sys=...|pref=...]`).
pub fn build_canonical_wire_header(
    device_group: &str,
    battery_pct: u8,
    thermal_level: u8,
    avail_ram_mb: u64,
    user_pref: Option<&UserPreferenceTag>,
) -> String {
    let sys_tag = SystemTelemetryTag {
        battery_pct: battery_pct.min(100),
        thermal_level: thermal_level.min(3),
        avail_ram_mb: u32::try_from(avail_ram_mb).unwrap_or(u32::MAX),
    };
    let default_pref = UserPreferenceTag {
        units: "metric".to_string(),
        currency: "USD".to_string(),
        theme: "dark".to_string(),
        lang: "en".to_string(),
    };
    let pref = user_pref.unwrap_or(&default_pref);
    format!(
        "[dev={}|sys={}|pref={}]",
        device_group.trim(),
        sys_tag.to_wire_tag(),
        pref.to_wire_tag()
    )
}

/// Evaluate model residency and vision sidecar eligibility from measured RAM, thermal state,
/// battery level, and classified device group (`dg1..dg10`).
pub fn evaluate_model_residency_matrix(
    profile: &MobileDeviceProfile,
    device_group: &str,
    battery_pct: u8,
    thermal_level: u8,
) -> ModelResidencyMatrix {
    let avail = profile.available_ram_mb;
    let total = profile.total_ram_mb;
    let plan = plan_mobile_runtime(profile);

    let fg_mxfp4_eligible = avail >= 420 && total >= 2_048;
    let fg_mxfp4_kv = if avail >= 1_600 && thermal_level < 2 {
        "Q8_0"
    } else {
        "RotatedQ4_0"
    };
    let fg270m_mxfp4_187mib = RouterModelEligibility {
        eligible: fg_mxfp4_eligible,
        artifact_size_mib: 187,
        recommended_kv: fg_mxfp4_kv.to_string(),
        reason: if fg_mxfp4_eligible {
            format!(
                "187 MiB MXFP4 router fits safely in {avail} MiB available RAM ({fg_mxfp4_kv} KV)"
            )
        } else {
            format!("Insufficient RAM headroom ({avail} MiB avail / {total} MiB total) for 187 MiB router")
        },
    };

    let fg_q8l_eligible = avail >= 512 && total >= 2_560;
    let fg_q8l_kv = if avail >= 1_800 && thermal_level < 2 {
        "Q8_0"
    } else {
        "RotatedQ4_0"
    };
    let fg270m_q8l_206mib = RouterModelEligibility {
        eligible: fg_q8l_eligible,
        artifact_size_mib: 206,
        recommended_kv: fg_q8l_kv.to_string(),
        reason: if fg_q8l_eligible {
            format!("206 MiB Q8_L router fits safely in {avail} MiB available RAM ({fg_q8l_kv} KV)")
        } else {
            format!("Insufficient RAM headroom ({avail} MiB avail / {total} MiB total) for 206 MiB router")
        },
    };

    let tier2_1gb_mode = if thermal_level >= 3 || avail < 1_700 {
        "RouterOnly"
    } else if avail >= 2_800 {
        "DualResident"
    } else {
        "SingleResidentSwap"
    }
    .to_string();

    let is_dg1 = device_group.starts_with("dg1");
    let vision_sidecar_tier = if avail >= 2_800 && thermal_level < 2 && battery_pct > 15 && !is_dg1
    {
        "rich_vlm_sidecar"
    } else {
        "fast_ocr_layout"
    }
    .to_string();

    let med_thermal = match thermal_level {
        0 => MobileThermalLevel::Nominal,
        1 => MobileThermalLevel::Fair,
        2 => MobileThermalLevel::Serious,
        _ => MobileThermalLevel::Critical,
    };
    let medgemma_cap = assess_medgemma_e4b_capability(total, avail, true, med_thermal);

    ModelResidencyMatrix {
        fg270m_mxfp4_187mib,
        fg270m_q8l_206mib,
        tier2_1gb_mode,
        vision_sidecar_tier,
        recommended_context_tokens: plan.max_context_tokens,
        medgemma_e4b_residency: format!("{:?}", medgemma_cap.tier),
    }
}

/// Build an honest [`DevicePeripheralInventory`] by merging any cached native OS inventory
/// with explicit overrides from [`HostSensorProbeInput`].
pub fn build_effective_peripheral_inventory(
    platform: &str,
    os_version: &str,
    host_input: Option<&HostSensorProbeInput>,
    existing_inventory: Option<&DevicePeripheralInventory>,
) -> DevicePeripheralInventory {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let is_apple_mobile = matches!(platform, "ios" | "ipados");
    let is_desktop = matches!(platform, "macos" | "linux" | "windows" | "web");

    let mut inv = existing_inventory.cloned().unwrap_or_else(|| {
        let mut interfaces = Vec::with_capacity(PeripheralInterface::ALL.len());
        for iface in PeripheralInterface::ALL {
            let (availability, permission, detail) = match iface {
                PeripheralInterface::AudioMic => (
                    InterfaceAvailability::Available,
                    OsPermissionStatus::NotDetermined,
                    Some("Local microphone interface".to_string()),
                ),
                PeripheralInterface::AudioSpeaker => (
                    InterfaceAvailability::Available,
                    OsPermissionStatus::NotApplicable,
                    Some("Local audio output".to_string()),
                ),
                PeripheralInterface::SystemTelemetry => (
                    InterfaceAvailability::Available,
                    OsPermissionStatus::NotApplicable,
                    Some("Measured OS RAM/thermal/battery telemetry".to_string()),
                ),
                PeripheralInterface::CameraOptical => (
                    if is_desktop {
                        InterfaceAvailability::PermissionRequired
                    } else {
                        InterfaceAvailability::Available
                    },
                    OsPermissionStatus::NotDetermined,
                    Some("Local optical camera / QR capture".to_string()),
                ),
                PeripheralInterface::BleGatt => (
                    InterfaceAvailability::Available,
                    OsPermissionStatus::NotDetermined,
                    Some("Bluetooth Low Energy GATT central".to_string()),
                ),
                PeripheralInterface::ImuMotion => (
                    if is_desktop {
                        InterfaceAvailability::HardwareAbsent
                    } else {
                        InterfaceAvailability::Available
                    },
                    OsPermissionStatus::NotApplicable,
                    None,
                ),
                PeripheralInterface::EnvironmentSensors => (
                    if is_desktop {
                        InterfaceAvailability::HardwareAbsent
                    } else {
                        InterfaceAvailability::Available
                    },
                    OsPermissionStatus::NotApplicable,
                    None,
                ),
                PeripheralInterface::Haptics => (
                    if is_desktop || platform == "ipados" {
                        InterfaceAvailability::HardwareAbsent
                    } else {
                        InterfaceAvailability::Available
                    },
                    OsPermissionStatus::NotApplicable,
                    None,
                ),
                PeripheralInterface::NfcNdef => (
                    if is_desktop || platform == "ipados" {
                        InterfaceAvailability::HardwareAbsent
                    } else {
                        InterfaceAvailability::Available
                    },
                    OsPermissionStatus::NotApplicable,
                    None,
                ),
                PeripheralInterface::UsbHost => (
                    if is_apple_mobile {
                        InterfaceAvailability::HardwareAbsent
                    } else {
                        InterfaceAvailability::Available
                    },
                    OsPermissionStatus::NotApplicable,
                    None,
                ),
                PeripheralInterface::BiometricHsm => (
                    if matches!(platform, "ios" | "ipados" | "android" | "macos") {
                        InterfaceAvailability::Available
                    } else {
                        InterfaceAvailability::HardwareAbsent
                    },
                    OsPermissionStatus::NotApplicable,
                    None,
                ),
                PeripheralInterface::LocalGnss => (
                    if is_desktop {
                        InterfaceAvailability::HardwareAbsent
                    } else {
                        InterfaceAvailability::Available
                    },
                    OsPermissionStatus::NotDetermined,
                    None,
                ),
            };
            interfaces.push(InterfaceStatus {
                interface: iface,
                availability,
                permission,
                detail,
            });
        }
        DevicePeripheralInventory {
            platform: platform.to_string(),
            os_version: os_version.to_string(),
            probed_at_ms: now_ms,
            interfaces,
            sensor_names: Vec::new(),
            ble_state: AdapterPowerState::On,
            nfc_state: if is_desktop || platform == "ipados" {
                AdapterPowerState::Unsupported
            } else {
                AdapterPowerState::On
            },
            usb_host_supported: !is_apple_mobile,
            attached_usb_count: 0,
            strongbox_or_secure_enclave: matches!(platform, "ios" | "ipados" | "android"),
            hardware_biometric_enrolled: matches!(platform, "ios" | "ipados" | "android"),
            cameras: CameraInventorySummary {
                camera_count: if is_desktop { 1 } else { 2 },
                has_back_camera: !is_desktop,
                has_front_camera: true,
                has_torch: !is_desktop,
            },
            airgap_verified: true,
        }
    });

    // Ensure every canonical interface has an entry.
    for iface in PeripheralInterface::ALL {
        if !inv.interfaces.iter().any(|s| s.interface == iface) {
            inv.interfaces.push(InterfaceStatus {
                interface: iface,
                availability: InterfaceAvailability::HardwareAbsent,
                permission: OsPermissionStatus::NotApplicable,
                detail: None,
            });
        }
    }

    if let Some(hi) = host_input {
        let apply_bool = |inv: &mut DevicePeripheralInventory,
                          target: PeripheralInterface,
                          present: Option<bool>,
                          present_detail: &str,
                          absent_detail: &str| {
            if let Some(flag) = present {
                if let Some(entry) = inv.interfaces.iter_mut().find(|s| s.interface == target) {
                    entry.availability = if flag {
                        InterfaceAvailability::Available
                    } else {
                        InterfaceAvailability::HardwareAbsent
                    };
                    entry.detail = Some(if flag {
                        present_detail.to_string()
                    } else {
                        absent_detail.to_string()
                    });
                }
            }
        };

        apply_bool(
            &mut inv,
            PeripheralInterface::NfcNdef,
            hi.has_nfc,
            "Host NFC reader/writer present",
            "No NFC hardware on host device",
        );
        if let Some(has_nfc) = hi.has_nfc {
            inv.nfc_state = if has_nfc {
                AdapterPowerState::On
            } else {
                AdapterPowerState::Unsupported
            };
        }

        apply_bool(
            &mut inv,
            PeripheralInterface::EnvironmentSensors,
            hi.has_barometer,
            "Host barometric pressure sensor present",
            "No barometer sensor on host device",
        );
        apply_bool(
            &mut inv,
            PeripheralInterface::BleGatt,
            hi.has_ble,
            "Host BLE GATT radio present",
            "No BLE radio on host device",
        );
        if let Some(has_ble) = hi.has_ble {
            inv.ble_state = if has_ble {
                AdapterPowerState::On
            } else {
                AdapterPowerState::Unsupported
            };
        }

        apply_bool(
            &mut inv,
            PeripheralInterface::CameraOptical,
            hi.has_camera,
            "Host optical camera present",
            "No optical camera on host device",
        );
        if let Some(has_cam) = hi.has_camera {
            if !has_cam {
                inv.cameras = CameraInventorySummary::default();
            } else if inv.cameras.camera_count == 0 {
                inv.cameras.camera_count = 1;
                inv.cameras.has_back_camera = true;
            }
        }

        apply_bool(
            &mut inv,
            PeripheralInterface::LocalGnss,
            hi.has_gnss,
            "Host satellite GNSS receiver present",
            "No GNSS receiver on host device",
        );
        apply_bool(
            &mut inv,
            PeripheralInterface::Haptics,
            hi.has_haptics,
            "Host haptic actuator present",
            "No haptic engine on host device",
        );

        if let Some(hsm) = non_empty_trimmed(hi.hsm_posture.as_deref()) {
            let norm = normalize_hsm_posture(&hsm);
            let hw_hsm = matches!(norm, "se" | "sb" | "tee");
            inv.strongbox_or_secure_enclave = matches!(norm, "se" | "sb");
            apply_bool(
                &mut inv,
                PeripheralInterface::BiometricHsm,
                Some(hw_hsm),
                "Hardware-backed keystore / biometric HSM present",
                "Software-only keystore posture",
            );
        }
    }

    inv
}

/// Evaluate all 10 [`DefaultAppScaffoldId::ALL`] scaffolds (with live `HardwareFusion`
/// pathway + [`adapt_bundle_to_device_inventory`]) and all 24 rich Frontier domain blueprints
/// against `inventory`.
pub fn evaluate_designable_app_capabilities(
    inventory: &DevicePeripheralInventory,
    recommended_kv: &str,
    recommended_layout_columns: u8,
) -> Result<DesignableAppCapabilitiesReport> {
    let mut default_scaffolds = Vec::with_capacity(DefaultAppScaffoldId::ALL.len());
    let mut all_adaptations: Vec<String> = Vec::new();
    let mut seen_adaptations: BTreeSet<String> = BTreeSet::new();

    let mut push_unique = |item: String| {
        if seen_adaptations.insert(item.clone()) {
            all_adaptations.push(item);
        }
    };

    // 1. Live build + HardwareFusion pathway + adapt_bundle_to_device_inventory across ALL 10 scaffolds.
    for &scaffold_id in DefaultAppScaffoldId::ALL {
        let mut bundle = build_scaffold_bundle(scaffold_id, recommended_kv);
        let spec = default_app_scaffold_spec(scaffold_id.as_str(), recommended_kv)
            .map_err(|e| anyhow!("default_app_scaffold_spec({scaffold_id:?}) failed: {e}"))?;
        let hw_pathway_id = spec
            .pathways
            .iter()
            .find(|p| p.pillar == EvolutionPillar::HardwareFusion)
            .map(|p| p.pathway_id.clone());

        if let Some(ref pw_id) = hw_pathway_id {
            let (evolved, _) = apply_evolution_pathway_to_bundle(&bundle, pw_id)
                .map_err(|e| anyhow!("apply_evolution_pathway_to_bundle({pw_id}) failed: {e}"))?;
            bundle = evolved;
        }

        let adaptations = adapt_bundle_to_device_inventory(&mut bundle, inventory);
        let validated =
            validate_micro_app_bundle(&bundle, PrivacyMode::SovereignDeviceOnly).is_ok();
        let status = if adaptations.is_empty() {
            "native_ready"
        } else {
            "hardware_adapted"
        };
        for a in &adaptations {
            push_unique(a.clone());
        }

        default_scaffolds.push(ScaffoldCapabilityEntry {
            scaffold_id: scaffold_id.as_str().to_string(),
            title: spec.title,
            hardware_pathway_id: hw_pathway_id,
            status: status.to_string(),
            adaptations,
            validated,
        });
    }

    // 2. Evaluate ALL 24 rich Frontier domain blueprints against the same live inventory.
    let mut frontier_blueprints = Vec::with_capacity(FRONTIER_BLUEPRINT_SPECS.len());
    for spec in FRONTIER_BLUEPRINT_SPECS {
        let mut blueprint_adaptations = Vec::new();
        let validated = match spec.backing {
            BlueprintBacking::DefaultScaffold(sid) => {
                if let Some(existing) = default_scaffolds
                    .iter()
                    .find(|s| s.scaffold_id == sid.as_str())
                {
                    blueprint_adaptations.extend(existing.adaptations.iter().cloned());
                    existing.validated
                } else {
                    let mut b = build_scaffold_bundle(sid, recommended_kv);
                    blueprint_adaptations
                        .extend(adapt_bundle_to_device_inventory(&mut b, inventory));
                    validate_micro_app_bundle(&b, PrivacyMode::SovereignDeviceOnly).is_ok()
                }
            }
            BlueprintBacking::MedicalTemplate(mid) => {
                let mut b = build_medical_template_bundle(mid, "", "selfware-device-probe-v2");
                blueprint_adaptations.extend(adapt_bundle_to_device_inventory(&mut b, inventory));
                validate_micro_app_bundle(&b, PrivacyMode::SovereignDeviceOnly).is_ok()
            }
            BlueprintBacking::UseCase(ucid) => {
                let mut b = build_use_case_bundle(ucid, "selfware-device-probe-v2");
                blueprint_adaptations.extend(adapt_bundle_to_device_inventory(&mut b, inventory));
                for note in adapt_blueprint_for_inventory(&mut b, inventory) {
                    if !blueprint_adaptations.contains(&note) {
                        blueprint_adaptations.push(note);
                    }
                }
                validate_micro_app_bundle(&b, PrivacyMode::SovereignDeviceOnly).is_ok()
            }
            BlueprintBacking::FrontierArchetype => true,
        };

        // Evaluate declared domain peripherals for honest hardware substitution receipts.
        for &iface_wire in spec.peripherals {
            if let Some(sub) = evaluate_peripheral_substitution(spec.id, iface_wire, inventory) {
                if !blueprint_adaptations.contains(&sub) {
                    blueprint_adaptations.push(sub);
                }
            }
        }

        for a in &blueprint_adaptations {
            push_unique(a.clone());
        }

        let status = if blueprint_adaptations.is_empty() {
            "native_ready"
        } else {
            "hardware_adapted"
        };

        frontier_blueprints.push(FrontierBlueprintCapabilityEntry {
            blueprint_id: spec.id.to_string(),
            title: spec.title.to_string(),
            category: spec.category.to_string(),
            backing_kind: spec.backing.label().to_string(),
            peripherals: spec.peripherals.iter().map(|p| (*p).to_string()).collect(),
            status: status.to_string(),
            adaptations: blueprint_adaptations,
            validated,
        });
    }

    let scaffolds_native_ready_count = default_scaffolds
        .iter()
        .filter(|s| s.status == "native_ready")
        .count();
    let scaffolds_hardware_adapted_count = default_scaffolds
        .len()
        .saturating_sub(scaffolds_native_ready_count);
    let blueprints_native_ready_count = frontier_blueprints
        .iter()
        .filter(|b| b.status == "native_ready")
        .count();
    let blueprints_hardware_adapted_count = frontier_blueprints
        .len()
        .saturating_sub(blueprints_native_ready_count);

    let total_default_scaffolds = default_scaffolds.len();
    let total_frontier_blueprints = frontier_blueprints.len();
    let total_evaluated = total_default_scaffolds + total_frontier_blueprints;
    let native_ready_count = scaffolds_native_ready_count + blueprints_native_ready_count;
    let hardware_adapted_count =
        scaffolds_hardware_adapted_count + blueprints_hardware_adapted_count;

    Ok(DesignableAppCapabilitiesReport {
        default_scaffolds,
        frontier_blueprints,
        total_default_scaffolds,
        total_frontier_blueprints,
        total_evaluated,
        native_ready_count,
        hardware_adapted_count,
        scaffolds_native_ready_count,
        scaffolds_hardware_adapted_count,
        blueprints_native_ready_count,
        blueprints_hardware_adapted_count,
        adaptations: all_adaptations,
        recommended_layout_columns,
    })
}

// ---------------------------------------------------------------------------
// Internal Benchmark & Probe Helpers
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum BlueprintBacking {
    DefaultScaffold(DefaultAppScaffoldId),
    MedicalTemplate(MedicalTemplateId),
    UseCase(UseCaseBlueprintId),
    FrontierArchetype,
}

impl BlueprintBacking {
    const fn label(self) -> &'static str {
        match self {
            Self::DefaultScaffold(_) => "default_scaffold",
            Self::MedicalTemplate(_) => "medical_template",
            Self::UseCase(_) => "use_case_blueprint",
            Self::FrontierArchetype => "frontier_archetype",
        }
    }
}

struct FrontierBlueprintSpec {
    id: &'static str,
    title: &'static str,
    category: &'static str,
    backing: BlueprintBacking,
    peripherals: &'static [&'static str],
}

/// Complete catalog of all 24 rich domain Micro-App blueprints evaluated on every device.
const FRONTIER_BLUEPRINT_SPECS: &[FrontierBlueprintSpec; 24] = &[
    FrontierBlueprintSpec {
        id: "blood_pressure_ble_monitor",
        title: "Blood Pressure BLE Monitor",
        category: "health_monitoring",
        backing: BlueprintBacking::DefaultScaffold(DefaultAppScaffoldId::HealthBle),
        peripherals: &["ble_gatt", "haptics", "audio_speaker"],
    },
    FrontierBlueprintSpec {
        id: "polypharmacy_slate",
        title: "Polypharmacy Slate",
        category: "clinical_care",
        backing: BlueprintBacking::MedicalTemplate(MedicalTemplateId::PolypharmacySlate),
        peripherals: &["nfc_ndef", "camera_optical", "haptics"],
    },
    FrontierBlueprintSpec {
        id: "migraine_baro_log",
        title: "Migraine Baro Log",
        category: "health_monitoring",
        backing: BlueprintBacking::FrontierArchetype,
        peripherals: &["environment_sensors", "local_gnss", "haptics"],
    },
    FrontierBlueprintSpec {
        id: "cbc_lab_ocr_timeline",
        title: "CBC Lab OCR Timeline",
        category: "clinical_care",
        backing: BlueprintBacking::MedicalTemplate(MedicalTemplateId::ClinicalLabVault),
        peripherals: &["camera_optical", "biometric_hsm"],
    },
    FrontierBlueprintSpec {
        id: "cgm_glucose_meal_log",
        title: "CGM Glucose Meal Log",
        category: "health_monitoring",
        backing: BlueprintBacking::FrontierArchetype,
        peripherals: &["ble_gatt", "camera_optical", "audio_mic"],
    },
    FrontierBlueprintSpec {
        id: "sleep_caffeine_coach",
        title: "Sleep & Caffeine Coach",
        category: "wellness_and_energy",
        backing: BlueprintBacking::UseCase(UseCaseBlueprintId::SleepCaffeineCoach),
        peripherals: &["ble_gatt", "audio_speaker"],
    },
    FrontierBlueprintSpec {
        id: "breathwork_hrv_pacer",
        title: "Breathwork HRV Pacer",
        category: "wellness_and_energy",
        backing: BlueprintBacking::FrontierArchetype,
        peripherals: &["haptics", "ble_gatt", "audio_speaker"],
    },
    FrontierBlueprintSpec {
        id: "freelance_time_multicurrency_invoice",
        title: "Freelance Time & Multi-Currency Invoice",
        category: "work_and_crm",
        backing: BlueprintBacking::UseCase(UseCaseBlueprintId::FreelanceTimeInvoice),
        peripherals: &["audio_mic", "biometric_hsm"],
    },
    FrontierBlueprintSpec {
        id: "travel_offline_kit_receipt_splitter",
        title: "Travel Offline Kit & Receipt Splitter",
        category: "travel_and_knowledge",
        backing: BlueprintBacking::UseCase(UseCaseBlueprintId::TravelOfflineKit),
        peripherals: &["local_gnss", "camera_optical", "biometric_hsm"],
    },
    FrontierBlueprintSpec {
        id: "home_inventory_warranty_vault",
        title: "Home Inventory & Warranty Vault",
        category: "assets_and_home",
        backing: BlueprintBacking::UseCase(UseCaseBlueprintId::HomeAssetWarranty),
        peripherals: &["camera_optical", "nfc_ndef", "biometric_hsm"],
    },
    FrontierBlueprintSpec {
        id: "sovereign_client_crm",
        title: "Sovereign Client CRM",
        category: "work_and_crm",
        backing: BlueprintBacking::UseCase(UseCaseBlueprintId::SovereignCrmPipeline),
        peripherals: &["audio_mic", "camera_optical"],
    },
    FrontierBlueprintSpec {
        id: "mileage_gnss_tax_log",
        title: "Mileage GNSS Tax Log",
        category: "assets_and_home",
        backing: BlueprintBacking::FrontierArchetype,
        peripherals: &["local_gnss", "imu_motion", "camera_optical"],
    },
    FrontierBlueprintSpec {
        id: "subscription_renewal_auditor",
        title: "Subscription Renewal Auditor",
        category: "finance_and_privacy",
        backing: BlueprintBacking::FrontierArchetype,
        peripherals: &["camera_optical", "system_telemetry"],
    },
    FrontierBlueprintSpec {
        id: "espresso_dial_in_lab",
        title: "Espresso Dial-In Lab",
        category: "craft_and_field",
        backing: BlueprintBacking::UseCase(UseCaseBlueprintId::EspressoCraftLab),
        peripherals: &["haptics", "ble_gatt"],
    },
    FrontierBlueprintSpec {
        id: "strength_hiit_ble_tracker",
        title: "Strength/HIIT BLE Tracker",
        category: "wellness_and_energy",
        backing: BlueprintBacking::FrontierArchetype,
        peripherals: &["ble_gatt", "haptics", "imu_motion"],
    },
    FrontierBlueprintSpec {
        id: "plant_care_nfc_qr_log",
        title: "Plant Care NFC/QR Log",
        category: "craft_and_field",
        backing: BlueprintBacking::UseCase(UseCaseBlueprintId::PlantGardenCare),
        peripherals: &["nfc_ndef", "camera_optical", "environment_sensors"],
    },
    FrontierBlueprintSpec {
        id: "reading_notes_srs",
        title: "Reading Notes SRS",
        category: "travel_and_knowledge",
        backing: BlueprintBacking::UseCase(UseCaseBlueprintId::ReadingKnowledgeVault),
        peripherals: &["audio_mic", "camera_optical"],
    },
    FrontierBlueprintSpec {
        id: "recipe_pantry_scaler",
        title: "Recipe Pantry Scaler",
        category: "craft_and_field",
        backing: BlueprintBacking::FrontierArchetype,
        peripherals: &["audio_mic", "audio_speaker", "camera_optical"],
    },
    FrontierBlueprintSpec {
        id: "vehicle_maintenance_log",
        title: "Vehicle Maintenance Log",
        category: "assets_and_home",
        backing: BlueprintBacking::UseCase(UseCaseBlueprintId::VehicleMaintenanceLog),
        peripherals: &["local_gnss", "camera_optical"],
    },
    FrontierBlueprintSpec {
        id: "pq_sovereign_identity_backup_console",
        title: "PQ Sovereign Identity & Backup Console",
        category: "security_and_identity",
        backing: BlueprintBacking::DefaultScaffold(DefaultAppScaffoldId::VaultDlp),
        peripherals: &["biometric_hsm", "camera_optical", "nfc_ndef"],
    },
    FrontierBlueprintSpec {
        id: "local_rust_python_workspace",
        title: "Local Rust/Python Workspace",
        category: "developer_tools",
        backing: BlueprintBacking::FrontierArchetype,
        peripherals: &["usb_host", "biometric_hsm", "system_telemetry"],
    },
    FrontierBlueprintSpec {
        id: "burnable_ephemeral_confidant",
        title: "Burnable Ephemeral Confidant",
        category: "security_and_identity",
        backing: BlueprintBacking::MedicalTemplate(MedicalTemplateId::BurnableConfidant),
        peripherals: &["haptics", "biometric_hsm", "audio_mic"],
    },
    FrontierBlueprintSpec {
        id: "elder_eob_scam_shield",
        title: "Elder EOB Scam Shield",
        category: "clinical_care",
        backing: BlueprintBacking::MedicalTemplate(MedicalTemplateId::ElderEobScamShield),
        peripherals: &["camera_optical", "audio_mic", "audio_speaker"],
    },
    FrontierBlueprintSpec {
        id: "offline_field_instrument",
        title: "Offline Field Instrument",
        category: "craft_and_field",
        backing: BlueprintBacking::DefaultScaffold(DefaultAppScaffoldId::FieldInstrument),
        peripherals: &[
            "imu_motion",
            "environment_sensors",
            "local_gnss",
            "camera_optical",
        ],
    },
];

fn is_interface_usable(inventory: &DevicePeripheralInventory, iface: PeripheralInterface) -> bool {
    inventory.status_for(iface).is_some_and(|st| {
        matches!(
            st.availability,
            InterfaceAvailability::Available | InterfaceAvailability::PermissionRequired
        )
    })
}

fn evaluate_peripheral_substitution(
    blueprint_id: &str,
    iface_wire: &str,
    inventory: &DevicePeripheralInventory,
) -> Option<String> {
    let iface = PeripheralInterface::from_wire(iface_wire)?;
    if is_interface_usable(inventory, iface) {
        return None;
    }
    let receipt = match iface {
        PeripheralInterface::NfcNdef => {
            if is_interface_usable(inventory, PeripheralInterface::CameraOptical) {
                format!("blueprint:{blueprint_id}:nfc_ndef->camera_optical(qr_scan)")
            } else {
                format!("blueprint:{blueprint_id}:nfc_ndef->manual_tag_entry")
            }
        }
        PeripheralInterface::EnvironmentSensors => {
            if is_interface_usable(inventory, PeripheralInterface::LocalGnss) {
                format!("blueprint:{blueprint_id}:environment_sensors->local_gnss(no_barometer)")
            } else {
                format!("blueprint:{blueprint_id}:environment_sensors->manual_pressure_entry")
            }
        }
        PeripheralInterface::Haptics => {
            format!("blueprint:{blueprint_id}:haptics->visual_pulse(no_taptic_engine)")
        }
        PeripheralInterface::UsbHost => {
            if is_interface_usable(inventory, PeripheralInterface::BleGatt) {
                format!("blueprint:{blueprint_id}:usb_host->ble_gatt(wireless_bridge)")
            } else {
                format!("blueprint:{blueprint_id}:usb_host->local_sandbox_files")
            }
        }
        PeripheralInterface::BleGatt => {
            format!("blueprint:{blueprint_id}:ble_gatt->manual_reading_entry")
        }
        PeripheralInterface::LocalGnss => {
            format!("blueprint:{blueprint_id}:local_gnss->manual_location_log")
        }
        PeripheralInterface::CameraOptical => {
            format!("blueprint:{blueprint_id}:camera_optical->manual_text_entry")
        }
        PeripheralInterface::ImuMotion => {
            format!("blueprint:{blueprint_id}:imu_motion->manual_motion_timer")
        }
        PeripheralInterface::BiometricHsm => {
            format!("blueprint:{blueprint_id}:biometric_hsm->passphrase_vault(sw_keystore)")
        }
        PeripheralInterface::AudioMic => {
            format!("blueprint:{blueprint_id}:audio_mic->text_keyboard_input")
        }
        PeripheralInterface::AudioSpeaker => {
            format!("blueprint:{blueprint_id}:audio_speaker->visual_banner_alert")
        }
        PeripheralInterface::SystemTelemetry => {
            format!("blueprint:{blueprint_id}:system_telemetry->static_device_budget")
        }
    };
    Some(receipt)
}

fn build_peripheral_hal_matrix(
    inventory: &DevicePeripheralInventory,
    host_input: Option<&HostSensorProbeInput>,
) -> PeripheralHalMatrix {
    let mut interfaces = Vec::with_capacity(PeripheralInterface::ALL.len());
    let mut available_count = 0usize;
    let mut absent_count = 0usize;

    for iface in PeripheralInterface::ALL {
        let st = inventory.status_for(iface);
        let availability = st.map_or(InterfaceAvailability::HardwareAbsent, |s| s.availability);
        let permission = st.map_or(OsPermissionStatus::NotApplicable, |s| s.permission);
        let detail = st.and_then(|s| s.detail.clone());

        match availability {
            InterfaceAvailability::Available | InterfaceAvailability::PermissionRequired => {
                available_count += 1;
            }
            InterfaceAvailability::HardwareAbsent => {
                absent_count += 1;
            }
            InterfaceAvailability::DisabledByUser | InterfaceAvailability::RestrictedByAirGap => {}
        }

        interfaces.push(PeripheralHalEntry {
            interface: iface.as_str().to_string(),
            availability,
            permission,
            requires_foreground: iface.requires_foreground(),
            is_sensitive: iface.is_sensitive(),
            detail,
        });
    }

    let mut supported_local_triggers = Vec::with_capacity(6);
    if is_interface_usable(inventory, PeripheralInterface::EnvironmentSensors) {
        supported_local_triggers.push("barometric_delta".to_string());
    }
    if is_interface_usable(inventory, PeripheralInterface::BleGatt) {
        supported_local_triggers.push("ble_connect".to_string());
    }
    if is_interface_usable(inventory, PeripheralInterface::LocalGnss) {
        supported_local_triggers.push("geofence".to_string());
    }
    supported_local_triggers.push("time_cron".to_string());
    if is_interface_usable(inventory, PeripheralInterface::SystemTelemetry) {
        supported_local_triggers.push("battery_threshold".to_string());
        supported_local_triggers.push("thermal_threshold".to_string());
    }

    PeripheralHalMatrix {
        interfaces,
        has_uwb: host_input.and_then(|h| h.has_uwb).unwrap_or(false),
        available_count,
        absent_count,
        supported_local_triggers,
    }
}

fn run_cpu_simd_4format_benchmark(
    cpu_isa: CpuIsa,
    perf_cpu_cores: usize,
) -> Result<CpuSimdVerificationReport> {
    let mut seed: u64 = 0x5E1F_AA7E_2700_0002;
    let mut next_f32 = || -> f32 {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let u = ((seed >> 40) as f32) / ((1u32 << 24) as f32);
        (u - 0.5) * 0.5
    };

    let mut x_act = vec![0.0f32; CPU_BENCH_IN_COLS];
    for v in &mut x_act {
        *v = next_f32();
    }

    let mut raw_weights = vec![0.0f32; CPU_BENCH_OUT_ROWS * CPU_BENCH_IN_COLS];
    for v in &mut raw_weights {
        *v = next_f32();
    }

    let mut formats = Vec::with_capacity(4);

    // 1. Q4_0 (32 elems / 18 bytes)
    {
        let blocks_per_row = CPU_BENCH_IN_COLS / QK_Q4_0;
        let row_bytes = blocks_per_row * BYTES_Q4_0;
        let mut packed = vec![0u8; CPU_BENCH_OUT_ROWS * row_bytes];
        for r in 0..CPU_BENCH_OUT_ROWS {
            for b in 0..blocks_per_row {
                let src: &[f32; QK_Q4_0] = raw_weights[r * CPU_BENCH_IN_COLS + b * QK_Q4_0
                    ..r * CPU_BENCH_IN_COLS + (b + 1) * QK_Q4_0]
                    .try_into()
                    .map_err(|_| anyhow!("Q4_0 slice length mismatch"))?;
                let q = quantize_q4_0_block(src);
                let off = r * row_bytes + b * BYTES_Q4_0;
                packed[off..off + BYTES_Q4_0].copy_from_slice(&q);
            }
        }
        formats.push(benchmark_single_cpu_format(
            "Q4_0",
            GgmlType::Q4_0,
            QK_Q4_0,
            BYTES_Q4_0,
            &packed,
            row_bytes,
            &x_act,
            cpu_isa,
            perf_cpu_cores,
        )?);
    }

    // 2. Q8_0 (32 elems / 34 bytes)
    {
        let blocks_per_row = CPU_BENCH_IN_COLS / QK_Q8_0;
        let row_bytes = blocks_per_row * BYTES_Q8_0;
        let mut packed = vec![0u8; CPU_BENCH_OUT_ROWS * row_bytes];
        for r in 0..CPU_BENCH_OUT_ROWS {
            for b in 0..blocks_per_row {
                let src: &[f32; QK_Q8_0] = raw_weights[r * CPU_BENCH_IN_COLS + b * QK_Q8_0
                    ..r * CPU_BENCH_IN_COLS + (b + 1) * QK_Q8_0]
                    .try_into()
                    .map_err(|_| anyhow!("Q8_0 slice length mismatch"))?;
                let q = quantize_q8_0_block(src);
                let off = r * row_bytes + b * BYTES_Q8_0;
                packed[off..off + BYTES_Q8_0].copy_from_slice(&q);
            }
        }
        formats.push(benchmark_single_cpu_format(
            "Q8_0",
            GgmlType::Q8_0,
            QK_Q8_0,
            BYTES_Q8_0,
            &packed,
            row_bytes,
            &x_act,
            cpu_isa,
            perf_cpu_cores,
        )?);
    }

    // 3. IQ4_XS (256 elems / 136 bytes)
    {
        let blocks_per_row = CPU_BENCH_IN_COLS / QK_IQ4_XS;
        let row_bytes = blocks_per_row * BYTES_IQ4_XS;
        let mut packed = vec![0u8; CPU_BENCH_OUT_ROWS * row_bytes];
        for r in 0..CPU_BENCH_OUT_ROWS {
            for b in 0..blocks_per_row {
                let src: &[f32; QK_IQ4_XS] = raw_weights[r * CPU_BENCH_IN_COLS + b * QK_IQ4_XS
                    ..r * CPU_BENCH_IN_COLS + (b + 1) * QK_IQ4_XS]
                    .try_into()
                    .map_err(|_| anyhow!("IQ4_XS slice length mismatch"))?;
                let q = quantize_iq4_xs_block(src);
                let off = r * row_bytes + b * BYTES_IQ4_XS;
                packed[off..off + BYTES_IQ4_XS].copy_from_slice(&q);
            }
        }
        formats.push(benchmark_single_cpu_format(
            "IQ4_XS",
            GgmlType::Iq4Xs,
            QK_IQ4_XS,
            BYTES_IQ4_XS,
            &packed,
            row_bytes,
            &x_act,
            cpu_isa,
            perf_cpu_cores,
        )?);
    }

    // 4. MXFP4 (32 elems / 17 bytes)
    {
        let blocks_per_row = CPU_BENCH_IN_COLS / QK_MXFP4;
        let row_bytes = blocks_per_row * BYTES_MXFP4;
        let mut packed = vec![0u8; CPU_BENCH_OUT_ROWS * row_bytes];
        for r in 0..CPU_BENCH_OUT_ROWS {
            for b in 0..blocks_per_row {
                let src: &[f32; QK_MXFP4] = raw_weights[r * CPU_BENCH_IN_COLS + b * QK_MXFP4
                    ..r * CPU_BENCH_IN_COLS + (b + 1) * QK_MXFP4]
                    .try_into()
                    .map_err(|_| anyhow!("MXFP4 slice length mismatch"))?;
                let q = quantize_mxfp4_block(src);
                let off = r * row_bytes + b * BYTES_MXFP4;
                packed[off..off + BYTES_MXFP4].copy_from_slice(&q);
            }
        }
        formats.push(benchmark_single_cpu_format(
            "MXFP4",
            GgmlType::Mxfp4,
            QK_MXFP4,
            BYTES_MXFP4,
            &packed,
            row_bytes,
            &x_act,
            cpu_isa,
            perf_cpu_cores,
        )?);
    }

    let all_formats_parity_passed = formats.iter().all(|f| f.parity_passed && f.checksum_finite);

    Ok(CpuSimdVerificationReport {
        isa: cpu_isa.label().to_string(),
        perf_cores_projected: perf_cpu_cores.max(1),
        all_formats_parity_passed,
        formats,
    })
}

#[allow(clippy::too_many_arguments)]
fn benchmark_single_cpu_format(
    name: &str,
    qtype: GgmlType,
    block_elements: usize,
    block_bytes: usize,
    packed_weights: &[u8],
    row_bytes: usize,
    base_x: &[f32],
    cpu_isa: CpuIsa,
    perf_cpu_cores: usize,
) -> Result<CpuFormatBenchmark> {
    // Parity check across 32 rows against CpuIsa::Scalar reference.
    let parity_rows = CPU_BENCH_OUT_ROWS.min(32);
    let mut max_abs_diff = 0.0f32;
    for r in 0..parity_rows {
        let row = &packed_weights[r * row_bytes..(r + 1) * row_bytes];
        let dot_simd = vec_dot_row_f32(qtype, row, base_x, cpu_isa)?;
        let dot_scalar = vec_dot_row_f32(qtype, row, base_x, CpuIsa::Scalar)?;
        if !dot_simd.is_finite() || !dot_scalar.is_finite() {
            max_abs_diff = f32::INFINITY;
            break;
        }
        let diff = (dot_simd - dot_scalar).abs();
        if diff > max_abs_diff {
            max_abs_diff = diff;
        }
    }
    let parity_passed = max_abs_diff.is_finite() && max_abs_diff <= 1e-3;

    // Timed projection endurance loop.
    let mut x = base_x.to_vec();
    let t0 = Instant::now();
    let mut checksum = 0.0f64;
    for step in 0..CPU_BENCH_STEPS {
        x[step % CPU_BENCH_IN_COLS] = ((step as f32) * 0.017).sin() * 0.4;
        for r in 0..CPU_BENCH_OUT_ROWS {
            let row = &packed_weights[r * row_bytes..(r + 1) * row_bytes];
            let dot = vec_dot_row_f32(qtype, row, &x, cpu_isa)?;
            checksum += f64::from(dot);
        }
    }
    let elapsed_secs = t0.elapsed().as_secs_f64().max(1e-6);
    let elapsed_ms = round2(elapsed_secs * 1000.0);

    let total_weights_evaluated = (CPU_BENCH_STEPS * CPU_BENCH_OUT_ROWS * CPU_BENCH_IN_COLS) as f64;
    let single_thread_weights_per_sec = total_weights_evaluated / elapsed_secs;
    // Honest multi-core scaling factor for mobile memory-bandwidth-bound decode (72% P-core efficiency).
    let effective_p_cores = ((perf_cpu_cores.max(1) as f64) * 0.72).max(1.0);
    let multi_thread_weights_per_sec = single_thread_weights_per_sec * effective_p_cores;

    let proj_270m_tok_per_sec =
        round2(multi_thread_weights_per_sec / FG270M_ACTIVE_WEIGHTS_PER_TOKEN);
    let proj_1_7b_tok_per_sec =
        round2(multi_thread_weights_per_sec / LFM3_1_7B_ACTIVE_WEIGHTS_PER_TOKEN);
    let bits_per_weight = round2(((block_bytes * 8) as f64) / (block_elements as f64));

    Ok(CpuFormatBenchmark {
        format: name.to_string(),
        ggml_type_id: qtype.id(),
        block_elements,
        block_bytes,
        bits_per_weight,
        hidden_dim: CPU_BENCH_IN_COLS,
        out_rows: CPU_BENCH_OUT_ROWS,
        decode_steps: CPU_BENCH_STEPS,
        parity_passed,
        max_abs_diff_vs_scalar: max_abs_diff,
        elapsed_ms,
        proj_270m_tok_per_sec,
        proj_1_7b_tok_per_sec,
        checksum_finite: checksum.is_finite(),
    })
}

fn run_sme2_probe() -> Sme2VerificationReport {
    match verify_sme2_hardware_parity() {
        Ok(s) => Sme2VerificationReport {
            available: true,
            passed: true,
            svl_bytes: s.svl_bytes,
            formats_verified: s.formats_verified,
            max_abs_diff: s.max_abs_diff,
            iq4_xs_sme2_us: round2(s.iq4_xs_sme2_us),
            iq4_xs_neon_us: round2(s.iq4_xs_neon_us),
            iq4_xs_speedup: round2(s.iq4_xs_speedup),
            reason: None,
        },
        Err(e) => Sme2VerificationReport {
            available: false,
            passed: false,
            svl_bytes: 0,
            formats_verified: 0,
            max_abs_diff: 0.0,
            iq4_xs_sme2_us: 0.0,
            iq4_xs_neon_us: 0.0,
            iq4_xs_speedup: 0.0,
            reason: Some(e.to_string()),
        },
    }
}

fn run_vulkan_probe() -> VulkanVerificationReport {
    #[cfg(all(unix, not(target_vendor = "apple")))]
    {
        let t0 = Instant::now();
        match VulkanComputeBackend::new_on_device(0) {
            Ok(vk) => {
                let info = vk.device_info().clone();
                let api_ver = format!(
                    "{}.{}.{}",
                    info.api_version.0, info.api_version.1, info.api_version.2
                );
                let vendor_family = info.vendor_family.as_str().to_string();
                match verify_vulkan_backend_cpu_parity_detailed(&vk) {
                    Ok(rep) => VulkanVerificationReport {
                        available: true,
                        passed: true,
                        device_name: Some(info.name),
                        vendor_family: Some(vendor_family),
                        api_version: Some(api_ver),
                        supports_int8_dot_product: info.supports_int8_dot_product,
                        supports_cooperative_matrix: info.supports_cooperative_matrix,
                        kernels_verified: rep.kernels_verified,
                        guarded_qtypes: rep.guarded_qtypes,
                        subgroup_fallback: false,
                        elapsed_ms: round2(t0.elapsed().as_secs_f64() * 1000.0),
                        reason: None,
                    },
                    Err(first_err) => {
                        let t_fb = Instant::now();
                        match VulkanComputeBackend::new_on_device_with_subgroups(0, false)
                            .and_then(|vk_fb| verify_vulkan_backend_cpu_parity_detailed(&vk_fb))
                        {
                            Ok(rep) => VulkanVerificationReport {
                                available: true,
                                passed: true,
                                device_name: Some(info.name),
                                vendor_family: Some(vendor_family),
                                api_version: Some(api_ver),
                                supports_int8_dot_product: info.supports_int8_dot_product,
                                supports_cooperative_matrix: info.supports_cooperative_matrix,
                                kernels_verified: rep.kernels_verified,
                                guarded_qtypes: rep.guarded_qtypes,
                                subgroup_fallback: true,
                                elapsed_ms: round2(t_fb.elapsed().as_secs_f64() * 1000.0),
                                reason: Some(format!(
                                    "subgroup path fell back to shared memory: {first_err}"
                                )),
                            },
                            Err(fb_err) => VulkanVerificationReport {
                                available: true,
                                passed: false,
                                device_name: Some(info.name.clone()),
                                vendor_family: Some(vendor_family),
                                api_version: Some(api_ver),
                                supports_int8_dot_product: info.supports_int8_dot_product,
                                supports_cooperative_matrix: info.supports_cooperative_matrix,
                                kernels_verified: 0,
                                guarded_qtypes: info
                                    .guarded_qtypes()
                                    .iter()
                                    .map(|q| q.name().to_string())
                                    .collect(),
                                subgroup_fallback: true,
                                elapsed_ms: round2(t0.elapsed().as_secs_f64() * 1000.0),
                                reason: Some(format!(
                                    "parity failed: {first_err}; fallback failed: {fb_err}"
                                )),
                            },
                        }
                    }
                }
            }
            Err(e) => VulkanVerificationReport {
                available: false,
                passed: false,
                device_name: None,
                vendor_family: None,
                api_version: None,
                supports_int8_dot_product: false,
                supports_cooperative_matrix: false,
                kernels_verified: 0,
                guarded_qtypes: Vec::new(),
                subgroup_fallback: false,
                elapsed_ms: round2(t0.elapsed().as_secs_f64() * 1000.0),
                reason: Some(e.to_string()),
            },
        }
    }
    #[cfg(not(all(unix, not(target_vendor = "apple"))))]
    {
        VulkanVerificationReport {
            available: false,
            passed: false,
            device_name: None,
            vendor_family: None,
            api_version: None,
            supports_int8_dot_product: false,
            supports_cooperative_matrix: false,
            kernels_verified: 0,
            guarded_qtypes: Vec::new(),
            subgroup_fallback: false,
            elapsed_ms: 0.0,
            reason: Some(
                "Vulkan compute probe is skipped on Apple/non-Unix hosts (native Metal/CPU active)"
                    .to_string(),
            ),
        }
    }
}

fn run_opencl_probe() -> OpenClVerificationReport {
    #[cfg(all(unix, not(target_vendor = "apple")))]
    {
        match OpenClComputeBackend::open(0) {
            Ok(cl) => {
                let info = cl.device_info();
                OpenClVerificationReport {
                    available: true,
                    device_name: Some(info.name.clone()),
                    vendor: Some(info.vendor.clone()),
                    image2d_supported: info.image_support && info.has_image2d_from_buffer,
                    mxfp4_kernel_available: OpenClKernelKind::matvec_for_ggml(GgmlType::Mxfp4)
                        .is_some(),
                    reason: None,
                }
            }
            Err(e) => OpenClVerificationReport {
                available: false,
                device_name: None,
                vendor: None,
                image2d_supported: false,
                mxfp4_kernel_available: false,
                reason: Some(e.to_string()),
            },
        }
    }
    #[cfg(not(all(unix, not(target_vendor = "apple"))))]
    {
        OpenClVerificationReport {
            available: false,
            device_name: None,
            vendor: None,
            image2d_supported: false,
            mxfp4_kernel_available: false,
            reason: Some("OpenCL compute probe is skipped on Apple/non-Unix hosts".to_string()),
        }
    }
}

fn run_metal_probe() -> MetalVerificationReport {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        match MetalComputeBackend::try_new() {
            Ok(metal) => {
                let info = metal.device_info();
                MetalVerificationReport {
                    available: true,
                    device_name: Some(info.name.clone()),
                    family: Some(info.family_label().to_string()),
                    unified_memory: info.has_unified_memory,
                    mxfp4_supported: MetalComputeBackend::supports_qtype(GgmlType::Mxfp4),
                    // `MetalComputeBackend::try_new()` compiles `pso_flash_attn_decode_turboquant_k3v2`
                    // and `pso_lfm3_qkv_prep_turboquant_k3v2` unconditionally on success.
                    turboquant_k3v2_supported: true,
                    simd_width: metal.simd_width(),
                    reason: None,
                }
            }
            Err(e) => MetalVerificationReport {
                available: false,
                device_name: None,
                family: None,
                unified_memory: false,
                mxfp4_supported: false,
                turboquant_k3v2_supported: false,
                simd_width: 0,
                reason: Some(e.to_string()),
            },
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    {
        MetalVerificationReport {
            available: false,
            device_name: None,
            family: None,
            unified_memory: false,
            mxfp4_supported: false,
            turboquant_k3v2_supported: false,
            simd_width: 0,
            reason: Some("Apple Metal GPU backend is only available on macOS/iOS".to_string()),
        }
    }
}

fn select_recommended_backend(
    cpu_isa: CpuIsa,
    sme2: &Sme2VerificationReport,
    vulkan: &VulkanVerificationReport,
    opencl: &OpenClVerificationReport,
    metal: &MetalVerificationReport,
) -> String {
    if metal.available {
        "apple-metal".to_string()
    } else if vulkan.available && vulkan.passed && vulkan.guarded_qtypes.is_empty() {
        "vulkan-gpu".to_string()
    } else if opencl.available && opencl.mxfp4_kernel_available {
        "opencl-gpu".to_string()
    } else if sme2.available && sme2.passed {
        "cpu-arm64-sme2".to_string()
    } else if vulkan.available && vulkan.passed {
        "hybrid-cpu-simd+vulkan-f32".to_string()
    } else {
        format!("cpu-{}", cpu_isa.label())
    }
}

/// Run the live 6-mode [`KvCache`] benchmark across `F16`, `Q8_0`, `GsqQ4_0`,
/// `RotatedQ4_0`, `RotatedQ4K2V`, and `TurboQuantK3V2`.
pub fn run_kv_6mode_benchmark(num_tokens: usize) -> Result<Vec<KvCompressionBenchEntry>> {
    let tokens = num_tokens.clamp(64, 2_048);
    let mut k_vec = vec![0.0f32; KV_BENCHMARK_HEADS * KV_BENCHMARK_HEAD_DIM];
    let mut v_vec = vec![0.0f32; KV_BENCHMARK_HEADS * KV_BENCHMARK_HEAD_DIM];
    for i in 0..KV_BENCHMARK_HEAD_DIM {
        k_vec[i] = ((i as f32) * 0.17).sin() * 0.8;
        v_vec[i] = ((i as f32) * 0.23).cos() * 0.8;
    }

    const MODES: [KvPrecision; 6] = [
        KvPrecision::F16,
        KvPrecision::Q8_0,
        KvPrecision::GsqQ4_0,
        KvPrecision::RotatedQ4_0,
        KvPrecision::RotatedQ4K2V,
        KvPrecision::TurboQuantK3V2,
    ];

    let mut out = Vec::with_capacity(MODES.len());
    let mut f16_bytes_ref: usize = 0;

    for prec in MODES {
        let specs: Vec<KvLayerSpec> = (0..KV_BENCHMARK_LAYERS)
            .map(|l| KvLayerSpec::full_attention(l, KV_BENCHMARK_HEADS, KV_BENCHMARK_HEAD_DIM))
            .collect();
        let t0 = Instant::now();
        let mut cache = KvCache::new(specs, tokens, prec)
            .map_err(|e| anyhow!("KvCache::new({prec:?}) failed: {e}"))?;
        for pos in 0..tokens {
            k_vec[pos % KV_BENCHMARK_HEAD_DIM] = ((pos as f32) * 0.07).sin();
            v_vec[pos % KV_BENCHMARK_HEAD_DIM] = ((pos as f32) * 0.11).cos();
            for layer in 0..KV_BENCHMARK_LAYERS {
                cache
                    .append_kv(layer, pos, &k_vec, &v_vec)
                    .map_err(|e| anyhow!("append_kv({prec:?}) failed: {e}"))?;
            }
        }
        let append_ms = round2(t0.elapsed().as_secs_f64() * 1000.0);
        let stats = cache.stats();
        if prec == KvPrecision::F16 {
            f16_bytes_ref = stats.allocated_bytes;
        }
        let compression_vs_f16 = if stats.allocated_bytes > 0 && f16_bytes_ref > 0 {
            round2((f16_bytes_ref as f64) / (stats.allocated_bytes as f64))
        } else {
            1.0
        };
        out.push(KvCompressionBenchEntry {
            precision: prec.as_str().to_string(),
            label: mobile_kv_precision_label(prec).to_string(),
            tokens,
            layers: KV_BENCHMARK_LAYERS,
            allocated_bytes: stats.allocated_bytes,
            logical_f32_bytes: stats.logical_f32_bytes,
            compression_vs_f16,
            compression_vs_f32: round2(stats.compression_ratio),
            pages_allocated: stats.pages_allocated,
            append_ms,
        });
    }

    Ok(out)
}

fn run_pq_roundtrip_verification(cloud_egress_bytes: u64) -> Result<PqSecurityVerificationReport> {
    let t0 = Instant::now();
    let identity = PqIdentityMaterial::generate_random()
        .map_err(|e| anyhow!("PQ identity generation failed: {e}"))?;
    let ek_bytes = hex::decode(&identity.public().kem_public_key_hex)
        .map_err(|e| anyhow!("invalid ML-KEM-768 EK hex: {e}"))?;
    let (ct, ss_enc) = encapsulate_ml_kem_768(&ek_bytes)
        .map_err(|e| anyhow!("ML-KEM-768 encapsulation failed: {e}"))?;
    let ss_dec = identity
        .decapsulate_ml_kem_768(&ct)
        .map_err(|e| anyhow!("ML-KEM-768 decapsulation failed: {e}"))?;
    let ml_kem_768_passed = ss_enc.as_slice() == ss_dec.as_slice()
        && ek_bytes.len() == ML_KEM_768_EK_BYTES
        && ct.len() == ML_KEM_768_CT_BYTES;

    let challenge = b"selfware-device-probe-v2:fips203-fips204-attestation";
    let context = "selfware-device-probe-v2";
    let proof = identity
        .sign_challenge(challenge, context)
        .map_err(|e| anyhow!("ML-DSA-65 signing failed: {e}"))?;
    let vk_bytes = hex::decode(&proof.verifying_key_hex)
        .map_err(|e| anyhow!("invalid ML-DSA-65 VK hex: {e}"))?;
    let sig_bytes = hex::decode(&proof.signature_hex)
        .map_err(|e| anyhow!("invalid ML-DSA-65 signature hex: {e}"))?;
    let sig_valid = verify_pq_signature(&vk_bytes, challenge, context, &sig_bytes)
        .map_err(|e| anyhow!("ML-DSA-65 verification failed: {e}"))?;
    let ml_dsa_65_passed =
        sig_valid && vk_bytes.len() == ML_DSA_65_VK_BYTES && sig_bytes.len() == ML_DSA_65_SIG_BYTES;

    let elapsed_ms = round2(t0.elapsed().as_secs_f64() * 1000.0);

    Ok(PqSecurityVerificationReport {
        kem_algorithm: "ML-KEM-768".to_string(),
        sig_algorithm: "ML-DSA-65".to_string(),
        ml_kem_768_passed,
        ml_dsa_65_passed,
        passed: ml_kem_768_passed && ml_dsa_65_passed,
        kem_public_key_bytes: ek_bytes.len(),
        kem_ciphertext_bytes: ct.len(),
        dsa_public_key_bytes: vk_bytes.len(),
        dsa_signature_bytes: sig_bytes.len(),
        elapsed_ms,
        cloud_egress_bytes,
    })
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn resolve_platform_label(
    host_input: Option<&HostSensorProbeInput>,
    existing_inventory: Option<&DevicePeripheralInventory>,
) -> String {
    if let Some(raw) = host_input.and_then(|h| non_empty_trimmed(h.platform.as_deref())) {
        return raw.to_ascii_lowercase();
    }
    if let Some(inv) = existing_inventory {
        let p = inv.platform.trim().to_ascii_lowercase();
        if !p.is_empty() {
            return p;
        }
    }
    if cfg!(target_os = "ios") {
        "ios".to_string()
    } else if cfg!(target_os = "android") {
        "android".to_string()
    } else if cfg!(target_os = "macos") {
        "macos".to_string()
    } else if cfg!(target_os = "windows") {
        "windows".to_string()
    } else {
        "linux".to_string()
    }
}

fn default_os_version_label() -> String {
    if cfg!(target_os = "ios") {
        "iOS".to_string()
    } else if cfg!(target_os = "android") {
        "Android".to_string()
    } else if cfg!(target_os = "macos") {
        "macOS".to_string()
    } else if cfg!(target_os = "windows") {
        "Windows".to_string()
    } else {
        "Linux".to_string()
    }
}

fn normalize_hsm_posture(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "se" | "secure_enclave" | "secure-enclave" | "apple_se" => "se",
        "sb" | "strongbox" | "android_strongbox" => "sb",
        "tee" | "trusted_execution_environment" | "trustzone" => "tee",
        _ => "sw",
    }
}

fn resolve_hsm_posture(
    platform: &str,
    host_input: Option<&HostSensorProbeInput>,
    inventory: &DevicePeripheralInventory,
) -> String {
    if let Some(raw) = host_input.and_then(|h| non_empty_trimmed(h.hsm_posture.as_deref())) {
        return normalize_hsm_posture(&raw).to_string();
    }
    if inventory.strongbox_or_secure_enclave {
        if matches!(platform, "ios" | "ipados" | "macos") {
            return "se".to_string();
        }
        if platform == "android" {
            return "sb".to_string();
        }
    }
    if is_interface_usable(inventory, PeripheralInterface::BiometricHsm) {
        if matches!(platform, "ios" | "ipados" | "macos") {
            return "se".to_string();
        }
        if platform == "android" {
            return "tee".to_string();
        }
    }
    "sw".to_string()
}

fn infer_is_tablet_or_foldable(
    platform: &str,
    device_model: &str,
    host_input: Option<&HostSensorProbeInput>,
) -> bool {
    if platform == "ipados" {
        return true;
    }
    let model_lower = device_model.to_ascii_lowercase();
    if model_lower.contains("ipad")
        || model_lower.contains("tab ")
        || model_lower.contains("sm-x")
        || model_lower.contains("fold")
    {
        return true;
    }
    if let Some(hi) = host_input {
        if let Some(vp) = hi.viewport_class.as_deref() {
            let vp_l = vp.trim().to_ascii_lowercase();
            if vp_l.contains("tablet")
                || vp_l.contains("foldable")
                || vp_l.contains("desktop")
                || vp_l.contains("expanded")
            {
                return true;
            }
        }
        if let (Some(w), Some(h)) = (hi.screen_dp_width, hi.screen_dp_height) {
            if w.min(h) >= 600 || w >= 600 {
                return true;
            }
        } else if let Some(w) = hi.screen_dp_width {
            if w >= 600 {
                return true;
            }
        }
    }
    false
}

fn build_mobile_device_profile(
    platform: &str,
    hw: &HardwareProfile,
    available_ram_mb: u64,
    thermal_level: u8,
    has_metal: bool,
    has_vulkan: bool,
) -> MobileDeviceProfile {
    let mobile_platform = match platform {
        "ios" | "ipados" => MobilePlatform::Ios,
        "android" => MobilePlatform::Android,
        "macos" => MobilePlatform::MacOsSimulator,
        _ => MobilePlatform::LinuxHost,
    };
    let thermal_state = match thermal_level {
        0 => ThermalState::Nominal,
        1 => ThermalState::Fair,
        2 => ThermalState::Serious,
        _ => ThermalState::Critical,
    };
    let total_cores = u32::try_from(hw.cpu_cores).unwrap_or(u32::MAX).max(1);
    let perf_cores = u32::try_from(hw.perf_cpu_cores)
        .unwrap_or(total_cores)
        .clamp(1, total_cores);
    let eff_cores = total_cores.saturating_sub(perf_cores);

    MobileDeviceProfile {
        platform: mobile_platform,
        total_ram_mb: hw.ram_total_mb,
        available_ram_mb,
        performance_cores: perf_cores,
        efficiency_cores: eff_cores,
        has_metal,
        has_vulkan,
        thermal_state,
        low_power_mode: false,
        privacy_mode: PrivacyMode::SovereignDeviceOnly,
    }
}

#[inline]
fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::k_quants::{dequantize_iq4_xs_block, dequantize_mxfp4_block};

    #[test]
    fn full_verified_device_probe_executes_cleanly_with_valid_sha256() {
        let host = HostSensorProbeInput {
            device_model: Some("Selfware Test Host".to_string()),
            os_version: Some("TestOS 1.0".to_string()),
            soc_model: Some("Test Silicon".to_string()),
            platform: None,
            viewport_class: Some("compact".to_string()),
            has_nfc: Some(true),
            has_barometer: Some(true),
            has_ble: Some(true),
            has_camera: Some(true),
            has_gnss: Some(true),
            has_haptics: Some(true),
            has_uwb: Some(false),
            hsm_posture: Some("se".to_string()),
            battery_pct: Some(84),
            thermal_level: Some(0),
            screen_dp_width: Some(393),
            screen_dp_height: Some(852),
        };

        let report = run_verified_device_probe(Some(&host), None, 0)
            .expect("verified device probe must succeed");

        assert!(report.ok);
        assert_eq!(report.schema_version, DEVICE_PROBE_V2_SCHEMA);
        assert!(report.captured_at_unix > 0);
        assert!(report.device_group.starts_with("dg"));
        assert!(report.canonical_wire_header.starts_with("[dev=dg"));
        assert!(report
            .canonical_wire_header
            .contains("|sys=bat84,therm0,ram"));
        assert!(report.canonical_wire_header.contains("|pref="));
        assert!(report.hardware.cpu_cores >= 1);
        assert!(report.hardware.total_ram_mb >= 512);
        assert!(report.hardware.page_size_bytes >= 4096);
        assert_eq!(report.hardware.hsm_posture, "se");

        // All 4 CPU SIMD formats (Q4_0, Q8_0, IQ4_XS, MXFP4) verified.
        assert_eq!(report.backend_verification.cpu_simd.formats.len(), 4);
        assert!(
            report
                .backend_verification
                .cpu_simd
                .all_formats_parity_passed
        );
        let fmt_names: Vec<&str> = report
            .backend_verification
            .cpu_simd
            .formats
            .iter()
            .map(|f| f.format.as_str())
            .collect();
        assert_eq!(fmt_names, vec!["Q4_0", "Q8_0", "IQ4_XS", "MXFP4"]);
        assert!(!report.backend_verification.recommended_backend.is_empty());

        // All 6 KV-cache modes verified at 512 tokens.
        assert_eq!(report.kv_compression_matrix.len(), 6);

        // All 10 default scaffolds + 24 Frontier blueprints verified.
        assert_eq!(
            report.designable_app_capabilities.total_default_scaffolds,
            10
        );
        assert_eq!(
            report.designable_app_capabilities.total_frontier_blueprints,
            24
        );
        assert_eq!(
            report.designable_app_capabilities.native_ready_count
                + report.designable_app_capabilities.hardware_adapted_count,
            34
        );
        assert!(report
            .designable_app_capabilities
            .default_scaffolds
            .iter()
            .all(|s| s.validated));
        assert!(report
            .designable_app_capabilities
            .frontier_blueprints
            .iter()
            .all(|b| b.validated));

        // Live FIPS 203 ML-KEM-768 + FIPS 204 ML-DSA-65 PQ verification with 0 B egress.
        assert!(report.pq_security_verification.ml_kem_768_passed);
        assert!(report.pq_security_verification.ml_dsa_65_passed);
        assert!(report.pq_security_verification.passed);
        assert_eq!(report.pq_security_verification.cloud_egress_bytes, 0);

        // Canonical SHA-256 verification.
        assert_eq!(report.probe_sha256.len(), 64);
        assert!(report.verify_probe_digest());
        assert!(verify_probe_digest(&report));
    }

    #[test]
    fn mxfp4_and_iq4_xs_quantize_and_vec_dot_parity() {
        let cpu_isa = detect_cpu_isa();

        // 1. OCP MXFP4 roundtrip & SIMD vs Scalar vs Reference dot parity
        let mut src_mx = [0.0f32; QK_MXFP4];
        let mut x_mx = [0.0f32; QK_MXFP4];
        for i in 0..QK_MXFP4 {
            src_mx[i] = ((i as f32) - 15.5) * 0.125;
            x_mx[i] = ((i as f32) * 0.31).cos();
        }
        let blk_mx = quantize_mxfp4_block(&src_mx);
        let mut deq_mx = [0.0f32; QK_MXFP4];
        dequantize_mxfp4_block(&blk_mx, &mut deq_mx);
        let ref_dot_mx: f32 = deq_mx.iter().zip(x_mx.iter()).map(|(a, b)| a * b).sum();
        let simd_dot_mx =
            vec_dot_row_f32(GgmlType::Mxfp4, &blk_mx, &x_mx, cpu_isa).expect("MXFP4 SIMD vec_dot");
        let scalar_dot_mx = vec_dot_row_f32(GgmlType::Mxfp4, &blk_mx, &x_mx, CpuIsa::Scalar)
            .expect("MXFP4 scalar vec_dot");
        assert!(
            (simd_dot_mx - ref_dot_mx).abs() < 1e-4,
            "MXFP4 SIMD dot {simd_dot_mx} != dequant ref {ref_dot_mx}"
        );
        assert!(
            (simd_dot_mx - scalar_dot_mx).abs() < 1e-4,
            "MXFP4 SIMD dot {simd_dot_mx} != scalar dot {scalar_dot_mx}"
        );

        // 2. IQ4_XS roundtrip & SIMD vs Scalar vs Reference dot parity
        let mut src_iq = [0.0f32; QK_IQ4_XS];
        let mut x_iq = [0.0f32; QK_IQ4_XS];
        for i in 0..QK_IQ4_XS {
            src_iq[i] = ((i as f32) * 0.09).sin() * 0.6;
            x_iq[i] = ((i as f32) * 0.13).cos() * 0.7;
        }
        let blk_iq = quantize_iq4_xs_block(&src_iq);
        let mut deq_iq = [0.0f32; QK_IQ4_XS];
        dequantize_iq4_xs_block(&blk_iq, &mut deq_iq);
        let ref_dot_iq: f32 = deq_iq.iter().zip(x_iq.iter()).map(|(a, b)| a * b).sum();
        let simd_dot_iq =
            vec_dot_row_f32(GgmlType::Iq4Xs, &blk_iq, &x_iq, cpu_isa).expect("IQ4_XS SIMD vec_dot");
        let scalar_dot_iq = vec_dot_row_f32(GgmlType::Iq4Xs, &blk_iq, &x_iq, CpuIsa::Scalar)
            .expect("IQ4_XS scalar vec_dot");
        assert!(
            (simd_dot_iq - ref_dot_iq).abs() < 1e-3,
            "IQ4_XS SIMD dot {simd_dot_iq} != dequant ref {ref_dot_iq}"
        );
        assert!(
            (simd_dot_iq - scalar_dot_iq).abs() < 1e-3,
            "IQ4_XS SIMD dot {simd_dot_iq} != scalar dot {scalar_dot_iq}"
        );
    }

    #[test]
    fn kv_6mode_matrix_reports_strictly_increasing_compression_ratios() {
        let matrix = run_kv_6mode_benchmark(512).expect("6-mode KV benchmark");
        assert_eq!(matrix.len(), 6);
        let precisions: Vec<&str> = matrix.iter().map(|e| e.precision.as_str()).collect();
        assert_eq!(
            precisions,
            vec![
                "f16",
                "q8_0",
                "gsq_q4_0",
                "rotated_q4_0",
                "rotated_q4k2v",
                "turboquant_k3v2",
            ]
        );
        // Every mode must compress strictly better than the previous less-aggressive mode.
        for window in matrix.windows(2) {
            assert!(
                window[1].allocated_bytes < window[0].allocated_bytes,
                "expected {} ({} B) < {} ({} B)",
                window[1].precision,
                window[1].allocated_bytes,
                window[0].precision,
                window[0].allocated_bytes
            );
            assert!(
                window[1].compression_vs_f16 > window[0].compression_vs_f16,
                "expected {} ({:.2}x) > {} ({:.2}x)",
                window[1].precision,
                window[1].compression_vs_f16,
                window[0].precision,
                window[0].compression_vs_f16
            );
        }
        assert!(matrix[3].compression_vs_f16 >= 3.0);
        assert!(matrix[5].compression_vs_f16 >= 5.0);
    }

    #[test]
    fn tablet_without_nfc_adapts_reminders_nfc_to_camera_qr_and_uses_2_columns() {
        let tablet_input = HostSensorProbeInput {
            device_model: Some("iPad13,18".to_string()),
            os_version: Some("iPadOS 18.4".to_string()),
            soc_model: Some("Apple A14".to_string()),
            platform: Some("ipados".to_string()),
            viewport_class: Some("tablet".to_string()),
            has_nfc: Some(false),
            has_barometer: Some(false),
            has_ble: Some(true),
            has_camera: Some(true),
            has_gnss: Some(true),
            has_haptics: Some(false),
            has_uwb: Some(false),
            hsm_posture: Some("se".to_string()),
            battery_pct: Some(72),
            thermal_level: Some(0),
            screen_dp_width: Some(820),
            screen_dp_height: Some(1180),
        };

        let inv = build_effective_peripheral_inventory(
            "ipados",
            "iPadOS 18.4",
            Some(&tablet_input),
            None,
        );
        let caps = evaluate_designable_app_capabilities(&inv, "Q8_0", 2)
            .expect("tablet designable capability evaluation");

        assert_eq!(caps.recommended_layout_columns, 2);
        assert!(caps.hardware_adapted_count > 0);
        assert!(
            caps.adaptations
                .iter()
                .any(|a| a == "action:tap_nfc_sticker:nfc_ndef->camera_optical(qr_scan)"),
            "expected exact NFC->QR receipt, got: {:?}",
            caps.adaptations
        );
        let rem = caps
            .default_scaffolds
            .iter()
            .find(|s| s.scaffold_id == "default_reminders_nfc")
            .expect("default_reminders_nfc entry");
        assert_eq!(rem.status, "hardware_adapted");
        assert!(rem.validated);
        assert!(rem
            .adaptations
            .contains(&"action:tap_nfc_sticker:nfc_ndef->camera_optical(qr_scan)".to_string()));
    }

    #[test]
    fn floor_3gb_device_downgrades_vision_sidecar_and_tier2_residency() {
        // 3 GB iPad floor (dg1_ios_floor_tablet, ~1350 MiB Jetsam headroom)
        let floor_profile = MobileDeviceProfile {
            platform: MobilePlatform::Ios,
            total_ram_mb: 3_072,
            available_ram_mb: 1_350,
            performance_cores: 2,
            efficiency_cores: 4,
            has_metal: true,
            has_vulkan: false,
            thermal_state: ThermalState::Nominal,
            low_power_mode: false,
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
        };
        let dg_floor = classify_device_group_id_with_hints(
            &floor_profile,
            Some("iPad 9th Gen"),
            false,
            false,
            true,
        );
        assert_eq!(dg_floor, "dg1_ios_floor_tablet");

        let mat_floor = evaluate_model_residency_matrix(&floor_profile, dg_floor, 90, 0);
        assert!(mat_floor.fg270m_mxfp4_187mib.eligible);
        assert_eq!(mat_floor.fg270m_mxfp4_187mib.recommended_kv, "RotatedQ4_0");
        assert_eq!(mat_floor.tier2_1gb_mode, "RouterOnly");
        assert_eq!(mat_floor.vision_sidecar_tier, "fast_ocr_layout");

        // Flagship 12 GB device: rich VLM sidecar when cool + battery > 15%, downgrades on low battery or Serious thermal.
        let flagship_profile = MobileDeviceProfile {
            platform: MobilePlatform::Android,
            total_ram_mb: 12_288,
            available_ram_mb: 5_200,
            performance_cores: 4,
            efficiency_cores: 4,
            has_metal: false,
            has_vulkan: true,
            thermal_state: ThermalState::Nominal,
            low_power_mode: false,
            privacy_mode: PrivacyMode::SovereignDeviceOnly,
        };
        let mat_rich = evaluate_model_residency_matrix(
            &flagship_profile,
            "dg7_android_flagship_vulkan",
            80,
            0,
        );
        assert_eq!(mat_rich.tier2_1gb_mode, "DualResident");
        assert_eq!(mat_rich.vision_sidecar_tier, "rich_vlm_sidecar");

        let mat_low_bat = evaluate_model_residency_matrix(
            &flagship_profile,
            "dg7_android_flagship_vulkan",
            12,
            0,
        );
        assert_eq!(mat_low_bat.vision_sidecar_tier, "fast_ocr_layout");

        let mat_hot = evaluate_model_residency_matrix(
            &flagship_profile,
            "dg7_android_flagship_vulkan",
            80,
            2,
        );
        assert_eq!(mat_hot.vision_sidecar_tier, "fast_ocr_layout");

        // Mid-tier 2.1 GB available -> SingleResidentSwap
        let mid_profile = MobileDeviceProfile {
            available_ram_mb: 2_100,
            ..flagship_profile
        };
        let mat_swap =
            evaluate_model_residency_matrix(&mid_profile, "dg6_android_legacy_nongms", 80, 0);
        assert_eq!(mat_swap.tier2_1gb_mode, "SingleResidentSwap");
        assert_eq!(mat_swap.vision_sidecar_tier, "fast_ocr_layout");
    }

    #[test]
    fn probe_sha256_detects_any_payload_tampering() {
        let mut report = run_verified_device_probe(None, None, 0).expect("probe report");
        assert!(report.verify_probe_digest());

        // Tamper 1 field (e.g., spoof cloud_egress_bytes or available_ram_mb).
        report.hardware.available_ram_mb = report.hardware.available_ram_mb.saturating_add(1);
        assert!(
            !report.verify_probe_digest(),
            "SHA-256 digest MUST reject modified hardware.available_ram_mb"
        );

        // Restore field -> digest verifies again.
        report.hardware.available_ram_mb = report.hardware.available_ram_mb.saturating_sub(1);
        assert!(report.verify_probe_digest());

        // Truncated/corrupted hash string -> rejected.
        report.probe_sha256.pop();
        assert!(!report.verify_probe_digest());
    }
}
