//! Comprehensive 4-Axis Selfware Bootstrap Benchmark (`selfware boot --bench [--json]`).
//!
//! Evaluates the entire Selfware onboarding, hardware-fit, chaos-recovery,
//! FunctionGemma 270M tool-routing, and pure-Rust inference performance stack:
//!
//! - **Axis 1 — Universal 12-Hardware-Profile Matrix**: deterministic card,
//!   KV-precision, backend, and TOML-validation matrix spanning 2 GiB Celeron
//!   CPUs, Apple Silicon M1/M2 Max/M3, NVIDIA RTX 4060/4090/5090, AMD Strix
//!   Halo/RX 7800 XT, 1 GiB Docker cgroup VPS, and tight-disk hosts.
//! - **Axis 2 — 16 Environment-Induced Fault & Chaos Recovery Scenarios**:
//!   hermetic fault injection (corporate proxies, credential redaction, broken
//!   TLS certs, unwritable `TMPDIR`, corrupt GGUFs, symlink traps, invalid TOML,
//!   context-budget bugs, missing cloud keys, and live local mock HTTP 401/404/
//!   429/502/HTML/model-mismatch/stub/connection-refused failures).
//! - **Axis 3 — Live Neural FunctionGemma 270M Tool-Routing & Endpoint Scout**:
//!   runs 8 real startup/debugging prompts + 3 endpoint failover scout cases
//!   against an isolated ephemeral in-process `NativeGemma3Engine` server when
//!   the GGUF is cached locally (or honestly marks [`AxisStatus::Skipped`]).
//! - **Axis 4 — Hardware-Adaptive FunctionGemma 270M Performance Matrix**:
//!   measures real load latency, prefill/decode tok/s, and KV-cache byte
//!   footprints across Metal Single-CB (`F16` vs 4-bit `RotatedQ4_0`) and CPU
//!   SIMD (`Q8_0` vs 4-bit `RotatedQ4_0`) when the GGUF is cached locally.
//!
//! Honest-status & measured-metrics guarantees (`AGENTS.md` Rules 3 & 4):
//! - Never fakes green when `functiongemma-270m-it-UD-Q6_K_XL.gguf` is absent
//!   locally — live neural axes report [`AxisStatus::Skipped`] with an explicit
//!   reason.
//! - Every latency, tok/s, KV byte footprint, compression ratio, and accuracy
//!   metric is measured at runtime.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use super::chat::{self, BootChatAction, InstalledLocalRuntimes};
use super::endpoint_scout::{self, ScoutedEndpoint};
use super::env_doctor::{self, EndpointFailureClass, EnvCheckSeverity, EnvironmentPreflightInput};
use super::model::{self, BootMemorySnapshot};
use super::wizard;
use crate::engine::compute_backend::{
    probe_all_compute_backends, ComputeBackendKind, ComputeDevicePreference,
};
use crate::engine::hardware_probe::{probe_pc_capabilities, GpuDevice, GpuVendor, HardwareProfile};
use crate::engine::kv_cache::KvPrecision;
use crate::engine::native_gemma3::{NativeGemma3Engine, NativeGenOptions};
use crate::engine::native_server::{spawn_native_openai_server_with_config, NativeServerConfig};
use crate::engine::quant_kernels::CpuIsa;

/// Standardized prompt used by Axis 4 for deterministic 32-token performance
/// measurement across Metal Single-CB and CPU SIMD configurations.
const PERF_BENCH_PROMPT: &str = "<bos><start_of_turn>user\nExplain in two concise sentences how a paged quantized KV cache reduces memory usage during local LLM inference.<end_of_turn>\n<start_of_turn>model\n";

/// Honest execution status for each benchmark axis (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AxisStatus {
    Pass,
    Fail,
    Partial,
    Skipped,
}

impl AxisStatus {
    /// Uppercase badge label (`PASS`, `FAIL`, `PARTIAL`, `SKIPPED`).
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Partial => "PARTIAL",
            Self::Skipped => "SKIPPED",
        }
    }
}

fn default_true() -> bool {
    true
}

/// Result of a single simulated hardware selector profile in Axis 1.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareMatrixCaseResult {
    pub profile_name: String,
    pub expected_card: String,
    pub actual_card: String,
    pub expected_kv: String,
    pub actual_kv: String,
    pub selected_backend: String,
    pub toml_valid: bool,
    #[serde(default = "default_true")]
    pub simulated: bool,
    pub passed: bool,
    pub detail: String,
}

/// Result of a single environment chaos recovery scenario in Axis 2.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvChaosCaseResult {
    pub scenario: String,
    pub expected_detection: String,
    pub detected: bool,
    pub secret_redacted: bool,
    pub has_remediation: bool,
    pub passed: bool,
    pub latency_ms: u64,
    pub detail: String,
}

/// Result of a single live FunctionGemma 270M tool-routing prompt in Axis 3.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionGemmaPromptResult {
    pub id: String,
    pub prompt: String,
    pub expected_actions: Vec<String>,
    pub actual_tool_call: Option<String>,
    pub tool_matched: bool,
    pub grounded_no_fabrication: bool,
    pub latency_ms: u64,
    pub reply_preview: String,
}

/// Result of a single live FunctionGemma 270M Endpoint Scout case in Axis 3.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionGemmaScoutCaseResult {
    pub id: String,
    pub expected_index: usize,
    pub selected_index: Option<usize>,
    #[serde(default)]
    pub raw_model_index: Option<usize>,
    #[serde(default)]
    pub guardrail_overridden: bool,
    pub passed: bool,
    pub latency_ms: u64,
}

/// Measured runtime performance row for one device + KV-precision point in Axis 4.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FunctionGemmaPerfRow {
    pub label: String,
    pub device: String,
    pub kv_precision: String,
    pub load_ms: u64,
    pub prompt_tokens: usize,
    pub prompt_tps: f64,
    pub decode_tokens: usize,
    pub decode_tps: f64,
    pub kv_allocated_bytes: usize,
    pub kv_compression_ratio: f32,
    pub single_cb_metal: bool,
    #[serde(default)]
    pub measured_live: bool,
    pub output_preview: String,
}

fn perf_row_is_measured_live(row: &FunctionGemmaPerfRow) -> bool {
    row.measured_live
        && row.prompt_tokens > 0
        && row.prompt_tps.is_finite()
        && row.prompt_tps > 0.0
        && row.decode_tokens > 0
        && row.decode_tps.is_finite()
        && row.decode_tps > 0.0
        && row.kv_allocated_bytes > 0
}

/// Configuration controlling which axes execute in [`run_bootstrap_benchmark`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BootstrapBenchConfig {
    pub include_live_functiongemma: bool,
    pub include_perf_matrix: bool,
    pub boot_dir: PathBuf,
    #[serde(default)]
    pub model_path: Option<PathBuf>,
    #[serde(default)]
    pub kv_precision: Option<KvPrecision>,
}

impl BootstrapBenchConfig {
    /// Default host configuration probing `boot::model::boot_dir()` with all
    /// 4 axes enabled (live axes gracefully report [`AxisStatus::Skipped`] if
    /// the FunctionGemma 270M GGUF is not cached locally). Reads optional
    /// `SELFWARE_BOOT_MODEL` and `SELFWARE_KV_PRECISION` overrides, and when
    /// `SELFWARE_BOOT_MODEL` and `SELFWARE_BOOT_DIR` are unset, discovers any
    /// locally staged fine-tuned FunctionGemma GGUF (`models/boot-assistant-ft/`).
    pub fn for_host() -> Self {
        let env_boot_model = std::env::var("SELFWARE_BOOT_MODEL").ok();
        let boot_dir = model::boot_dir();
        let boot_dir_is_default = model::is_default_boot_dir_without_env_override(&boot_dir);
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        let cwd = std::env::current_dir().ok();
        let kv_precision = model::resolve_kv_precision_override_from(|k| std::env::var(k).ok());
        Self::resolve_for_host_with(
            boot_dir,
            boot_dir_is_default,
            env_boot_model.as_deref(),
            exe_dir.as_deref(),
            cwd.as_deref(),
            kv_precision,
            true,
        )
    }

    fn resolve_for_host_with(
        boot_dir: PathBuf,
        boot_dir_is_default: bool,
        env_boot_model: Option<&str>,
        exe_dir: Option<&Path>,
        cwd: Option<&Path>,
        kv_precision: Option<KvPrecision>,
        allow_manifest_fallback: bool,
    ) -> Self {
        let trimmed_env = env_boot_model.map(str::trim).filter(|s| !s.is_empty());
        let mut model_path = trimmed_env
            .filter(|raw| {
                model::is_explicit_custom_boot_gguf_override(raw) || Path::new(raw).exists()
            })
            .map(PathBuf::from);
        if model_path.is_none() && boot_dir_is_default {
            let allow_staged_for_env = trimmed_env.is_none_or(|raw| {
                model::find_boot_model_spec(raw)
                    .is_some_and(|spec| spec.id == model::SHIPPED_BOOT_MODEL_ID)
            });
            if allow_staged_for_env {
                if let Ok(Some(staged)) =
                    model::resolve_staged_finetuned_boot_model(&boot_dir, exe_dir, cwd, true)
                {
                    model_path = Some(staged);
                } else if allow_manifest_fallback {
                    if let Ok(Some(manifest_staged)) =
                        model::resolve_manifest_staged_finetuned_boot_model()
                    {
                        model_path = Some(manifest_staged);
                    }
                }
            }
        }
        Self {
            include_live_functiongemma: true,
            include_perf_matrix: true,
            boot_dir,
            model_path,
            kv_precision,
        }
    }
}

/// Structured outcome returned by [`run_axis3_functiongemma_accuracy`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Axis3FunctionGemmaOutcome {
    pub status: AxisStatus,
    pub note: String,
    pub tool_routing_passed: usize,
    pub tool_routing_total: usize,
    #[serde(default)]
    pub required_tool_routing_passed: usize,
    #[serde(default)]
    pub required_tool_routing_total: usize,
    pub zero_fabrication_passed: usize,
    pub scout_passed: usize,
    pub scout_total: usize,
    pub prompts: Vec<FunctionGemmaPromptResult>,
    #[serde(default)]
    pub required_prompts: Vec<FunctionGemmaPromptResult>,
    pub scout_cases: Vec<FunctionGemmaScoutCaseResult>,
}

/// Structured outcome returned by [`run_axis4_functiongemma_perf`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Axis4PerfOutcome {
    pub status: AxisStatus,
    pub note: String,
    pub perf_matrix: Vec<FunctionGemmaPerfRow>,
    pub metal_q4_kv_savings_ratio: Option<f64>,
    pub cpu_q4_kv_savings_ratio: Option<f64>,
}

/// Complete 4-axis Selfware Bootstrap Benchmark report.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BootstrapBenchReport {
    pub host_summary: String,
    pub host_backend: String,
    pub axis1_hardware_status: AxisStatus,
    #[serde(default = "default_true")]
    pub axis1_simulated: bool,
    pub axis1_passed: usize,
    pub axis1_total: usize,
    pub hardware_matrix: Vec<HardwareMatrixCaseResult>,
    pub axis2_chaos_status: AxisStatus,
    pub axis2_passed: usize,
    pub axis2_total: usize,
    pub env_chaos: Vec<EnvChaosCaseResult>,
    pub axis3_functiongemma_status: AxisStatus,
    pub axis3_note: String,
    pub tool_routing_passed: usize,
    pub tool_routing_total: usize,
    #[serde(default)]
    pub required_tool_routing_passed: usize,
    #[serde(default)]
    pub required_tool_routing_total: usize,
    pub zero_fabrication_passed: usize,
    pub scout_passed: usize,
    pub scout_total: usize,
    pub functiongemma_prompts: Vec<FunctionGemmaPromptResult>,
    #[serde(default)]
    pub required_functiongemma_prompts: Vec<FunctionGemmaPromptResult>,
    pub scout_cases: Vec<FunctionGemmaScoutCaseResult>,
    pub axis4_perf_status: AxisStatus,
    pub axis4_note: String,
    pub perf_matrix: Vec<FunctionGemmaPerfRow>,
    pub metal_q4_kv_savings_ratio: Option<f64>,
    pub cpu_q4_kv_savings_ratio: Option<f64>,
    pub recommendations: Vec<String>,
    pub total_elapsed_ms: u64,
    #[serde(default)]
    pub zero_egress_verified: bool,
    pub all_run_axes_passed: bool,
}

// ============================================================================
// Axis 1 — Universal 12-Hardware-Profile Matrix
// ============================================================================

struct HardwareProfileCaseSpec {
    profile_name: &'static str,
    hardware: HardwareProfile,
    disk_available_mb: u64,
    expected_card: &'static str,
    expected_kv: &'static str,
    expected_backend: &'static str,
}

fn build_hardware_matrix_specs() -> Vec<HardwareProfileCaseSpec> {
    vec![
        HardwareProfileCaseSpec {
            profile_name: "2gb-celeron-cpu",
            hardware: HardwareProfile {
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                cpu_brand: "Intel Celeron N4020".to_string(),
                cpu_cores: 2,
                cpu_isa: CpuIsa::X86Avx2Fma,
                ram_total_mb: 2_048,
                ram_available_mb: 900,
                ram_available_measured: true,
                gpus: Vec::new(),
                cuda_driver_version: None,
                vulkan_available: false,
                metal_tensor_disable_quirk: false,
                metal_working_set_mb: None,
                disk_available_mb: Some(4_096),
                simulated: true,
                probed_in_process: false,
            },
            disk_available_mb: 4_096,
            expected_card: "local-bundled",
            expected_kv: "rotated_q4_0",
            expected_backend: "cpu-simd",
        },
        HardwareProfileCaseSpec {
            profile_name: "4gb-laptop-cpu",
            hardware: HardwareProfile {
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                cpu_brand: "Intel Core i5-1135G7".to_string(),
                cpu_cores: 4,
                cpu_isa: CpuIsa::X86Avx2Fma,
                ram_total_mb: 4_096,
                ram_available_mb: 2_560,
                ram_available_measured: true,
                gpus: Vec::new(),
                cuda_driver_version: None,
                vulkan_available: false,
                metal_tensor_disable_quirk: false,
                metal_working_set_mb: None,
                disk_available_mb: Some(20_480),
                simulated: true,
                probed_in_process: false,
            },
            disk_available_mb: 20_480,
            expected_card: "local-lfm3-64k",
            expected_kv: "rotated_q4_0",
            expected_backend: "cpu-simd",
        },
        HardwareProfileCaseSpec {
            profile_name: "8gb-m1-macbook",
            hardware: HardwareProfile {
                os: "macos".to_string(),
                arch: "aarch64".to_string(),
                cpu_brand: "Apple M1".to_string(),
                cpu_cores: 8,
                cpu_isa: CpuIsa::Arm64NeonDotProd,
                ram_total_mb: 8_192,
                ram_available_mb: 6_656,
                ram_available_measured: true,
                gpus: vec![GpuDevice {
                    vendor: GpuVendor::Apple,
                    name: "Apple M1".to_string(),
                    vram_total_mb: 8_192,
                    vram_free_mb: 6_656,
                    vram_free_measured: true,
                    unified_memory: true,
                    arch_tag: Some("apple-m1".to_string()),
                }],
                cuda_driver_version: None,
                vulkan_available: false,
                metal_tensor_disable_quirk: false,
                metal_working_set_mb: Some(6_144),
                disk_available_mb: Some(40_960),
                simulated: true,
                probed_in_process: false,
            },
            disk_available_mb: 40_960,
            expected_card: "local-lfm3-64k",
            expected_kv: "rotated_q4_0",
            expected_backend: "apple-metal",
        },
        HardwareProfileCaseSpec {
            profile_name: "16gb-m3-macbook",
            hardware: HardwareProfile {
                os: "macos".to_string(),
                arch: "aarch64".to_string(),
                cpu_brand: "Apple M3".to_string(),
                cpu_cores: 8,
                cpu_isa: CpuIsa::Arm64NeonI8mm,
                ram_total_mb: 16_384,
                ram_available_mb: 13_312,
                ram_available_measured: true,
                gpus: vec![GpuDevice {
                    vendor: GpuVendor::Apple,
                    name: "Apple M3".to_string(),
                    vram_total_mb: 16_384,
                    vram_free_mb: 13_312,
                    vram_free_measured: true,
                    unified_memory: true,
                    arch_tag: Some("apple-m3".to_string()),
                }],
                cuda_driver_version: None,
                vulkan_available: false,
                metal_tensor_disable_quirk: false,
                metal_working_set_mb: Some(12_288),
                disk_available_mb: Some(102_400),
                simulated: true,
                probed_in_process: false,
            },
            disk_available_mb: 102_400,
            expected_card: "local-inkling-2-mini",
            expected_kv: "rotated_q4_0",
            expected_backend: "apple-metal",
        },
        HardwareProfileCaseSpec {
            profile_name: "64gb-m2-max",
            hardware: HardwareProfile {
                os: "macos".to_string(),
                arch: "aarch64".to_string(),
                cpu_brand: "Apple M2 Max".to_string(),
                cpu_cores: 12,
                cpu_isa: CpuIsa::Arm64NeonI8mm,
                ram_total_mb: 65_536,
                ram_available_mb: 55_296,
                ram_available_measured: true,
                gpus: vec![GpuDevice {
                    vendor: GpuVendor::Apple,
                    name: "Apple M2 Max".to_string(),
                    vram_total_mb: 65_536,
                    vram_free_mb: 55_296,
                    vram_free_measured: true,
                    unified_memory: true,
                    arch_tag: Some("apple-m2-max".to_string()),
                }],
                cuda_driver_version: None,
                vulkan_available: false,
                metal_tensor_disable_quirk: false,
                metal_working_set_mb: Some(49_152),
                disk_available_mb: Some(204_800),
                simulated: true,
                probed_in_process: false,
            },
            disk_available_mb: 204_800,
            expected_card: "local-inkling-2-mini",
            expected_kv: "f16",
            expected_backend: "apple-metal",
        },
        HardwareProfileCaseSpec {
            profile_name: "8gb-rtx4060-windows",
            hardware: HardwareProfile {
                os: "windows".to_string(),
                arch: "x86_64".to_string(),
                cpu_brand: "AMD Ryzen 7 7700X".to_string(),
                cpu_cores: 8,
                cpu_isa: CpuIsa::X86Avx2Fma,
                ram_total_mb: 16_384,
                ram_available_mb: 10_240,
                ram_available_measured: true,
                gpus: vec![GpuDevice {
                    vendor: GpuVendor::Nvidia,
                    name: "NVIDIA GeForce RTX 4060".to_string(),
                    vram_total_mb: 8_192,
                    vram_free_mb: 7_600,
                    vram_free_measured: true,
                    unified_memory: false,
                    arch_tag: Some("sm_89".to_string()),
                }],
                cuda_driver_version: Some((12, 4)),
                vulkan_available: true,
                metal_tensor_disable_quirk: false,
                metal_working_set_mb: None,
                disk_available_mb: Some(51_200),
                simulated: true,
                probed_in_process: false,
            },
            disk_available_mb: 51_200,
            expected_card: "local-bonsai-27b",
            expected_kv: "rotated_q4_0",
            expected_backend: "nvidia-cuda",
        },
        HardwareProfileCaseSpec {
            profile_name: "24gb-rtx4090-linux",
            hardware: HardwareProfile {
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                cpu_brand: "AMD Ryzen 9 7950X".to_string(),
                cpu_cores: 16,
                cpu_isa: CpuIsa::X86Avx512Vnni,
                ram_total_mb: 65_536,
                ram_available_mb: 49_152,
                ram_available_measured: true,
                gpus: vec![GpuDevice {
                    vendor: GpuVendor::Nvidia,
                    name: "NVIDIA GeForce RTX 4090".to_string(),
                    vram_total_mb: 24_576,
                    vram_free_mb: 24_576,
                    vram_free_measured: true,
                    unified_memory: false,
                    arch_tag: Some("sm_89".to_string()),
                }],
                cuda_driver_version: Some((12, 6)),
                vulkan_available: true,
                metal_tensor_disable_quirk: false,
                metal_working_set_mb: None,
                disk_available_mb: Some(102_400),
                simulated: true,
                probed_in_process: false,
            },
            disk_available_mb: 102_400,
            expected_card: "local-inkling-2-mini",
            expected_kv: "f16",
            expected_backend: "nvidia-cuda",
        },
        HardwareProfileCaseSpec {
            profile_name: "32gb-rtx5090-blackwell",
            hardware: HardwareProfile {
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                cpu_brand: "AMD Threadripper PRO 7965WX".to_string(),
                cpu_cores: 24,
                cpu_isa: CpuIsa::X86Avx512Vnni,
                ram_total_mb: 131_072,
                ram_available_mb: 114_688,
                ram_available_measured: true,
                gpus: vec![GpuDevice {
                    vendor: GpuVendor::Nvidia,
                    name: "NVIDIA GeForce RTX 5090".to_string(),
                    vram_total_mb: 32_768,
                    vram_free_mb: 31_744,
                    vram_free_measured: true,
                    unified_memory: false,
                    arch_tag: Some("sm_120".to_string()),
                }],
                cuda_driver_version: Some((12, 8)),
                vulkan_available: true,
                metal_tensor_disable_quirk: false,
                metal_working_set_mb: None,
                disk_available_mb: Some(204_800),
                simulated: true,
                probed_in_process: false,
            },
            disk_available_mb: 204_800,
            expected_card: "local-inkling-2-mini",
            expected_kv: "f16",
            expected_backend: "nvidia-cuda",
        },
        HardwareProfileCaseSpec {
            profile_name: "128gb-strix-halo-amd",
            hardware: HardwareProfile {
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                cpu_brand: "AMD Ryzen AI Max+ 395 (Strix Halo)".to_string(),
                cpu_cores: 16,
                cpu_isa: CpuIsa::X86Avx512Vnni,
                ram_total_mb: 131_072,
                ram_available_mb: 98_304,
                ram_available_measured: true,
                gpus: vec![GpuDevice {
                    vendor: GpuVendor::Amd,
                    name: "AMD Radeon 8060S (Strix Halo)".to_string(),
                    vram_total_mb: 98_304,
                    vram_free_mb: 98_304,
                    vram_free_measured: true,
                    unified_memory: true,
                    arch_tag: Some("gfx1151".to_string()),
                }],
                cuda_driver_version: None,
                vulkan_available: true,
                metal_tensor_disable_quirk: false,
                metal_working_set_mb: None,
                disk_available_mb: Some(204_800),
                simulated: true,
                probed_in_process: false,
            },
            disk_available_mb: 204_800,
            expected_card: "local-inkling-2-mini",
            expected_kv: "f16",
            expected_backend: "amd-mlir-hip",
        },
        HardwareProfileCaseSpec {
            profile_name: "16gb-rx7800xt-amd",
            hardware: HardwareProfile {
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                cpu_brand: "AMD Ryzen 9 7900X".to_string(),
                cpu_cores: 12,
                cpu_isa: CpuIsa::X86Avx512Vnni,
                ram_total_mb: 32_768,
                ram_available_mb: 24_576,
                ram_available_measured: true,
                gpus: vec![GpuDevice {
                    vendor: GpuVendor::Amd,
                    name: "AMD Radeon RX 7800 XT".to_string(),
                    vram_total_mb: 16_384,
                    vram_free_mb: 15_360,
                    vram_free_measured: true,
                    unified_memory: false,
                    arch_tag: Some("gfx1101".to_string()),
                }],
                cuda_driver_version: None,
                vulkan_available: true,
                metal_tensor_disable_quirk: false,
                metal_working_set_mb: None,
                disk_available_mb: Some(102_400),
                simulated: true,
                probed_in_process: false,
            },
            disk_available_mb: 102_400,
            expected_card: "local-inkling-2-mini",
            expected_kv: "rotated_q4_0",
            expected_backend: "amd-mlir-hip",
        },
        HardwareProfileCaseSpec {
            profile_name: "1gb-docker-cgroup-vps",
            hardware: HardwareProfile {
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                cpu_brand: "Virtual x86_64 Container CPU".to_string(),
                cpu_cores: 2,
                cpu_isa: CpuIsa::X86Avx2Fma,
                ram_total_mb: 512,
                ram_available_mb: 256,
                ram_available_measured: true,
                gpus: Vec::new(),
                cuda_driver_version: None,
                vulkan_available: false,
                metal_tensor_disable_quirk: false,
                metal_working_set_mb: None,
                disk_available_mb: Some(10_240),
                simulated: true,
                probed_in_process: false,
            },
            disk_available_mb: 10_240,
            expected_card: "openrouter-free",
            expected_kv: "rotated_q4_0",
            expected_backend: "cpu-simd",
        },
        HardwareProfileCaseSpec {
            profile_name: "tight-disk-512mb-mac",
            hardware: HardwareProfile {
                os: "macos".to_string(),
                arch: "aarch64".to_string(),
                cpu_brand: "Apple M2 Max".to_string(),
                cpu_cores: 12,
                cpu_isa: CpuIsa::Arm64NeonI8mm,
                ram_total_mb: 65_536,
                ram_available_mb: 55_296,
                ram_available_measured: true,
                gpus: vec![GpuDevice {
                    vendor: GpuVendor::Apple,
                    name: "Apple M2 Max".to_string(),
                    vram_total_mb: 65_536,
                    vram_free_mb: 55_296,
                    vram_free_measured: true,
                    unified_memory: true,
                    arch_tag: Some("apple-m2-max".to_string()),
                }],
                cuda_driver_version: None,
                vulkan_available: false,
                metal_tensor_disable_quirk: false,
                metal_working_set_mb: Some(49_152),
                disk_available_mb: Some(512),
                simulated: true,
                probed_in_process: false,
            },
            disk_available_mb: 512,
            expected_card: "local-bundled",
            expected_kv: "f16",
            expected_backend: "apple-metal",
        },
    ]
}

/// Run **Axis 1 — Universal 12-Hardware-Profile Matrix** hermetically without
/// mutating global environment variables.
pub fn run_axis1_hardware_matrix() -> Vec<HardwareMatrixCaseResult> {
    let synthetic_boot_dir = Path::new("/nonexistent/selfware-bench-sim");
    let specs = build_hardware_matrix_specs();
    let mut results = Vec::with_capacity(specs.len());

    for spec in specs {
        let is_simulated = spec.hardware.simulated;
        let mem = BootMemorySnapshot {
            selfware_rss_mb: 48,
            llama_server_pid: None,
            llama_server_rss_mb: None,
            llama_server_ctx: None,
            combined_rss_mb: 48,
            system_available_mb: spec.hardware.ram_available_mb,
            system_total_mb: spec.hardware.ram_total_mb,
            measured: spec.hardware.ram_available_measured,
        };
        let env = chat::build_boot_chat_environment_from_parts(
            spec.hardware,
            mem,
            spec.disk_available_mb,
            true,
            synthetic_boot_dir,
            InstalledLocalRuntimes::default(),
        );
        let card = wizard::select_best_verified_card_for_environment(&env);
        let actual_card = card.name.to_string();
        let actual_kv = env
            .capabilities
            .recommended_kv_precision
            .as_str()
            .to_string();
        let selected_backend = env
            .capabilities
            .selected_compute_backend
            .as_str()
            .to_string();

        let toml_check = card
            .render_config(None, None)
            .and_then(|rendered| crate::config::Config::validate_generated_toml(&rendered));
        let toml_valid = toml_check.is_ok();

        let card_ok = actual_card == spec.expected_card;
        let kv_ok = actual_kv == spec.expected_kv;
        let backend_ok = selected_backend == spec.expected_backend;
        let passed = card_ok && kv_ok && backend_ok && toml_valid;

        let detail = if passed {
            format!(
                "simulated selector matrix (host backend unprobed): card `{actual_card}` (model `{}`) · backend `{selected_backend}` · KV `{actual_kv}` · TOML valid",
                card.model
            )
        } else {
            let mut reasons = Vec::new();
            if !card_ok {
                reasons.push(format!(
                    "card `{actual_card}` != expected `{}`",
                    spec.expected_card
                ));
            }
            if !kv_ok {
                reasons.push(format!(
                    "kv `{actual_kv}` != expected `{}`",
                    spec.expected_kv
                ));
            }
            if !backend_ok {
                reasons.push(format!(
                    "backend `{selected_backend}` != expected `{}`",
                    spec.expected_backend
                ));
            }
            if let Err(err) = toml_check {
                reasons.push(format!("TOML invalid: {err:#}"));
            }
            reasons.join("; ")
        };

        results.push(HardwareMatrixCaseResult {
            profile_name: spec.profile_name.to_string(),
            expected_card: spec.expected_card.to_string(),
            actual_card,
            expected_kv: spec.expected_kv.to_string(),
            actual_kv,
            selected_backend,
            toml_valid,
            simulated: is_simulated,
            passed,
            detail,
        });
    }

    results
}

// ============================================================================
// Axis 2 — 16 Environment-Induced Fault & Chaos Recovery Scenarios
// ============================================================================

struct MockHttpServer {
    addr: std::net::SocketAddr,
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}

impl MockHttpServer {
    async fn spawn(
        status_line: &'static str,
        content_type: &'static str,
        models_body: &'static str,
        health_status_and_body: Option<(&'static str, &'static str)>,
    ) -> anyhow::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accepted = listener.accept() => {
                        let Ok((mut stream, _)) = accepted else {
                            break;
                        };
                        tokio::spawn(async move {
                            let mut buf = [0u8; 4096];
                            let n = stream.read(&mut buf).await.unwrap_or(0);
                            let req_head = String::from_utf8_lossy(&buf[..n]);
                            let is_health = req_head.starts_with("GET /health ");
                            let (resp_status, resp_ct, resp_body) = if is_health {
                                if let Some((hs, hb)) = health_status_and_body {
                                    (hs, "application/json", hb)
                                } else {
                                    ("404 Not Found", "application/json", r#"{"error":"not found"}"#)
                                }
                            } else {
                                (status_line, content_type, models_body)
                            };
                            let response = format!(
                                "HTTP/1.1 {resp_status}\r\nContent-Type: {resp_ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                                resp_body.len()
                            );
                            let _ = stream.write_all(response.as_bytes()).await;
                            let _ = stream.shutdown().await;
                        });
                    }
                }
            }
        });

        Ok(Self {
            addr,
            shutdown_tx: Some(shutdown_tx),
            task,
        })
    }

    fn base_url(&self, suffix: &str) -> String {
        format!("http://{}{suffix}", self.addr)
    }

    async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = tokio::time::timeout(Duration::from_millis(250), &mut self.task).await;
    }
}

fn make_base_chaos_input(boot_dir: &Path, tmp_dir: &Path) -> EnvironmentPreflightInput {
    let mut env_vars = BTreeMap::new();
    if let Ok(path) = std::env::var("PATH") {
        env_vars.insert("PATH".to_string(), path);
    } else if let Ok(path) = std::env::var("Path") {
        env_vars.insert("PATH".to_string(), path);
    }
    EnvironmentPreflightInput {
        env_vars,
        boot_dir: boot_dir.to_path_buf(),
        config_path: None,
        tmp_dir: tmp_dir.to_path_buf(),
        workspace_dir: boot_dir.to_path_buf(),
        endpoint: None,
        expected_model: None,
        api_key: None,
        context_length: None,
        max_tokens: None,
        check_loopback_bind: false,
        check_ulimit_fd: false,
    }
}

fn eval_preflight_chaos_case(
    scenario: &str,
    expected_id: &str,
    expected_severity: EnvCheckSeverity,
    input: &EnvironmentPreflightInput,
    forbidden_secrets: &[&str],
) -> EnvChaosCaseResult {
    let started = Instant::now();
    let report = env_doctor::run_environment_preflight(input);
    let rendered = env_doctor::render_environment_report(&report);
    let latency_ms = started.elapsed().as_millis() as u64;

    let matched = report
        .findings
        .iter()
        .find(|f| f.id == expected_id && f.severity == expected_severity);
    let detected = matched.is_some();
    let has_remediation = matched.is_some_and(|f| !f.remediation.trim().is_empty());
    let serialized = serde_json::to_string(&report).unwrap_or_default();
    let secret_redacted = forbidden_secrets
        .iter()
        .all(|secret| !rendered.contains(secret) && !serialized.contains(secret));
    let passed = detected && secret_redacted && has_remediation;

    let detail = match matched {
        Some(f) if passed => format!("[{}] {}", f.severity.label(), f.summary),
        Some(f) => format!(
            "matched `{expected_id}` but secret_redacted={secret_redacted}, has_remediation={has_remediation}: {}",
            f.summary
        ),
        None => format!(
            "expected `{expected_id}` ({}) not found in {} findings",
            expected_severity.label(),
            report.findings.len()
        ),
    };

    EnvChaosCaseResult {
        scenario: scenario.to_string(),
        expected_detection: expected_id.to_string(),
        detected,
        secret_redacted,
        has_remediation,
        passed,
        latency_ms,
        detail,
    }
}

async fn eval_http_chaos_case(
    scenario: &str,
    expected_class: EndpointFailureClass,
    status_line: &'static str,
    content_type: &'static str,
    body: &'static str,
    url_suffix: &str,
) -> EnvChaosCaseResult {
    let started = Instant::now();
    let server = match MockHttpServer::spawn(status_line, content_type, body, None).await {
        Ok(s) => s,
        Err(e) => {
            return EnvChaosCaseResult {
                scenario: scenario.to_string(),
                expected_detection: expected_class.as_str().to_string(),
                detected: false,
                secret_redacted: true,
                has_remediation: false,
                passed: false,
                latency_ms: started.elapsed().as_millis() as u64,
                detail: format!("failed to bind local mock HTTP server: {e:#}"),
            };
        }
    };
    let ep = server.base_url(url_suffix);
    let diag =
        env_doctor::diagnose_endpoint_live(&ep, None, None, false, Duration::from_secs(2)).await;
    server.shutdown().await;
    let latency_ms = started.elapsed().as_millis() as u64;

    let detected = diag.failure_class == expected_class;
    let has_remediation = diag
        .remediation
        .as_deref()
        .is_some_and(|r| !r.trim().is_empty());
    let passed = detected && has_remediation;
    let detail = format!(
        "class={} http={:?} detail={}",
        diag.failure_class.as_str(),
        diag.http_status,
        diag.detail
    );

    EnvChaosCaseResult {
        scenario: scenario.to_string(),
        expected_detection: expected_class.as_str().to_string(),
        detected,
        secret_redacted: true,
        has_remediation,
        passed,
        latency_ms,
        detail,
    }
}

/// Run **Axis 2 — 16 Environment-Induced Fault & Chaos Recovery Scenarios**
/// hermetically using isolated temporary directories and local loopback mock
/// HTTP servers (zero global env mutation, zero external network calls).
pub async fn run_axis2_env_chaos() -> Vec<EnvChaosCaseResult> {
    let mut results = Vec::with_capacity(16);

    let root = match tempfile::tempdir() {
        Ok(d) => d,
        Err(e) => {
            results.push(EnvChaosCaseResult {
                scenario: "tempdir_setup".to_string(),
                expected_detection: "tempdir_created".to_string(),
                detected: false,
                secret_redacted: true,
                has_remediation: false,
                passed: false,
                latency_ms: 0,
                detail: format!("failed to create isolated temp dir: {e}"),
            });
            return results;
        }
    };
    let clean_boot = root.path().join("clean_boot");
    let clean_tmp = root.path().join("clean_tmp");
    let _ = std::fs::create_dir_all(&clean_boot);
    let _ = std::fs::create_dir_all(&clean_tmp);

    // 1. proxy_blocks_localhost
    {
        let mut input = make_base_chaos_input(&clean_boot, &clean_tmp);
        input.env_vars.insert(
            "HTTP_PROXY".to_string(),
            "http://corp-proxy.internal:8080".to_string(),
        );
        results.push(eval_preflight_chaos_case(
            "proxy_blocks_localhost",
            "proxy_localhost_trap",
            EnvCheckSeverity::Fail,
            &input,
            &[],
        ));
    }

    // 2. proxy_credentials_redacted
    {
        let mut input = make_base_chaos_input(&clean_boot, &clean_tmp);
        input.env_vars.insert(
            "HTTPS_PROXY".to_string(),
            "http://alice:S3cr3tPr0xyP@ss99@corp-proxy:8080".to_string(),
        );
        results.push(eval_preflight_chaos_case(
            "proxy_credentials_redacted",
            "proxy_localhost_trap",
            EnvCheckSeverity::Fail,
            &input,
            &["S3cr3tPr0xyP@ss99", "S3cr3tPr0xyP", "alice:"],
        ));
    }

    // 3. broken_ssl_cert_file
    {
        let mut input = make_base_chaos_input(&clean_boot, &clean_tmp);
        let missing_ca = root.path().join("selfware_missing_ca.pem");
        input.env_vars.insert(
            "SSL_CERT_FILE".to_string(),
            missing_ca.display().to_string(),
        );
        results.push(eval_preflight_chaos_case(
            "broken_ssl_cert_file",
            "broken_ssl_cert_path",
            EnvCheckSeverity::Fail,
            &input,
            &[],
        ));
    }

    // 4. unwritable_tmpdir
    {
        let missing_tmp = root.path().join("nonexistent_tmpdir_trap");
        let input = make_base_chaos_input(&clean_boot, &missing_tmp);
        results.push(eval_preflight_chaos_case(
            "unwritable_tmpdir",
            "unwritable_tmpdir",
            EnvCheckSeverity::Fail,
            &input,
            &[],
        ));
    }

    // 5. corrupt_truncated_gguf
    {
        let corrupt_boot = root.path().join("corrupt_boot");
        let _ = std::fs::create_dir_all(&corrupt_boot);
        let _ = std::fs::write(corrupt_boot.join(model::MODEL_FILE_NAME), [0xDEu8; 128]);
        let input = make_base_chaos_input(&corrupt_boot, &clean_tmp);
        results.push(eval_preflight_chaos_case(
            "corrupt_truncated_gguf",
            "corrupt_cached_gguf",
            EnvCheckSeverity::Fail,
            &input,
            &[],
        ));
    }

    // 6. config_symlink_trap (Unix symlink; Windows symlink with non-regular-path fallback)
    {
        let real_cfg = root.path().join("real_target.toml");
        let _ = std::fs::write(&real_cfg, "endpoint = \"http://127.0.0.1:8787/v1\"\n");
        let link_cfg = root.path().join("symlinked_config.toml");

        #[cfg(unix)]
        let (cfg_path, expected_id) = {
            let _ = std::os::unix::fs::symlink(&real_cfg, &link_cfg);
            (link_cfg, "config_symlink_trap")
        };

        #[cfg(not(unix))]
        let (cfg_path, expected_id) = {
            #[cfg(windows)]
            let sym_ok = std::os::windows::fs::symlink_file(&real_cfg, &link_cfg).is_ok();
            #[cfg(not(windows))]
            let sym_ok = false;
            if sym_ok {
                (link_cfg, "config_symlink_trap")
            } else {
                let dir_as_cfg = root.path().join("invalid_config_dir.toml");
                let _ = std::fs::create_dir_all(&dir_as_cfg);
                (dir_as_cfg, "config_unreadable")
            }
        };

        let mut input = make_base_chaos_input(&clean_boot, &clean_tmp);
        input.config_path = Some(cfg_path);
        results.push(eval_preflight_chaos_case(
            "config_symlink_trap",
            expected_id,
            EnvCheckSeverity::Fail,
            &input,
            &[],
        ));
    }

    // 7. invalid_toml_syntax
    {
        let bad_toml = root.path().join("invalid_syntax.toml");
        let _ = std::fs::write(&bad_toml, "endpoint = [broken");
        let mut input = make_base_chaos_input(&clean_boot, &clean_tmp);
        input.config_path = Some(bad_toml);
        results.push(eval_preflight_chaos_case(
            "invalid_toml_syntax",
            "invalid_toml_syntax",
            EnvCheckSeverity::Fail,
            &input,
            &[],
        ));
    }

    // 8. max_tokens_exceeds_ctx
    {
        let mut input = make_base_chaos_input(&clean_boot, &clean_tmp);
        input.context_length = Some(4_096);
        input.max_tokens = Some(32_768);
        results.push(eval_preflight_chaos_case(
            "max_tokens_exceeds_ctx",
            "max_tokens_exceeds_context",
            EnvCheckSeverity::Fail,
            &input,
            &[],
        ));
    }

    // 9. context_below_agent_floor
    {
        let mut input = make_base_chaos_input(&clean_boot, &clean_tmp);
        input.context_length = Some(4_096);
        input.max_tokens = Some(512);
        results.push(eval_preflight_chaos_case(
            "context_below_agent_floor",
            "context_below_agent_floor",
            EnvCheckSeverity::Warn,
            &input,
            &[],
        ));
    }

    // 10. missing_cloud_api_key
    {
        let mut input = make_base_chaos_input(&clean_boot, &clean_tmp);
        input.endpoint = Some("https://openrouter.ai/api/v1".to_string());
        results.push(eval_preflight_chaos_case(
            "missing_cloud_api_key",
            "missing_cloud_api_key",
            EnvCheckSeverity::Fail,
            &input,
            &[],
        ));
    }

    // 11. auth_401_missing_key
    results.push(
        eval_http_chaos_case(
            "auth_401_missing_key",
            EndpointFailureClass::AuthUnauthorized,
            "401 Unauthorized",
            "application/json",
            r#"{"error":{"message":"Missing Authorization header"}}"#,
            "/v1",
        )
        .await,
    );

    // 12. missing_v1_suffix_404
    results.push(
        eval_http_chaos_case(
            "missing_v1_suffix_404",
            EndpointFailureClass::MissingV1Path404,
            "404 Not Found",
            "application/json",
            r#"{"error":"route /models not found"}"#,
            "",
        )
        .await,
    );

    // 13. rate_limit_429
    results.push(
        eval_http_chaos_case(
            "rate_limit_429",
            EndpointFailureClass::RateLimited429,
            "429 Too Many Requests",
            "application/json",
            r#"{"error":"rate limit exceeded"}"#,
            "/v1",
        )
        .await,
    );

    // 14. tunnel_502_bad_gateway
    results.push(
        eval_http_chaos_case(
            "tunnel_502_bad_gateway",
            EndpointFailureClass::TunnelBadGateway5xx,
            "502 Bad Gateway",
            "text/plain",
            "502 Bad Gateway: upstream tunnel offline",
            "/v1",
        )
        .await,
    );

    // 15. html_captive_portal
    results.push(
        eval_http_chaos_case(
            "html_captive_portal",
            EndpointFailureClass::HtmlInterstitial,
            "200 OK",
            "text/html; charset=utf-8",
            "<!doctype html><html><title>Corp SSO Login</title><body>Sign in</body></html>",
            "/v1",
        )
        .await,
    );

    // 16. model_mismatch_and_stub (+ closed-port ConnectionRefused)
    {
        let started = Instant::now();
        let mismatch_res = match MockHttpServer::spawn(
            "200 OK",
            "application/json",
            r#"{"object":"list","data":[{"id":"qwen3-32b"}]}"#,
            None,
        )
        .await
        {
            Ok(srv) => {
                let ep = srv.base_url("/v1");
                let diag = env_doctor::diagnose_endpoint_live(
                    &ep,
                    Some("missing-model"),
                    None,
                    false,
                    Duration::from_secs(2),
                )
                .await;
                srv.shutdown().await;
                Ok(diag)
            }
            Err(e) => Err(e),
        };

        let stub_res = match MockHttpServer::spawn(
            "200 OK",
            "application/json",
            r#"{"object":"list","is_stub":true,"neural_inference":false,"data":[{"id":"boot-assistant","is_stub":true}]}"#,
            Some((
                "200 OK",
                r#"{"status":"ok","is_stub":true,"neural_inference":false}"#,
            )),
        )
        .await
        {
            Ok(srv) => {
                let ep = srv.base_url("/v1");
                let diag = env_doctor::diagnose_endpoint_live(
                    &ep,
                    None,
                    None,
                    false,
                    Duration::from_secs(2),
                )
                .await;
                srv.shutdown().await;
                Ok(diag)
            }
            Err(e) => Err(e),
        };

        let closed_port = [9u16, 1u16]
            .into_iter()
            .find(|&p| {
                std::net::TcpStream::connect_timeout(
                    &std::net::SocketAddr::from(([127, 0, 0, 1], p)),
                    Duration::from_millis(50),
                )
                .is_err()
            })
            .unwrap_or(9);
        let refused_ep = format!("http://127.0.0.1:{closed_port}/v1");
        let refused_res: anyhow::Result<env_doctor::EndpointDiagnostic> =
            Ok(env_doctor::diagnose_endpoint_live(
                &refused_ep,
                None,
                None,
                false,
                // Windows loopback TCP SYN retransmission takes ~2.0–2.5s before
                // returning WSAECONNREFUSED (os error 10061); allow 6s so Windows
                // classifies closed ports as ConnectionRefused rather than timeout.
                Duration::from_secs(6),
            )
            .await);

        let latency_ms = started.elapsed().as_millis() as u64;

        let (mismatch_ok, mismatch_rem, mismatch_desc) = match mismatch_res {
            Ok(d) => (
                d.failure_class == EndpointFailureClass::ModelMismatch
                    && d.served_models.iter().any(|m| m == "qwen3-32b"),
                d.remediation.as_deref().is_some_and(|r| !r.is_empty()),
                format!(
                    "mismatch={}(models={:?})",
                    d.failure_class.as_str(),
                    d.served_models
                ),
            ),
            Err(e) => (false, false, format!("mismatch_err={e:#}")),
        };
        let (stub_ok, stub_rem, stub_desc) = match stub_res {
            Ok(d) => (
                d.failure_class == EndpointFailureClass::StubNotNeural,
                d.remediation.as_deref().is_some_and(|r| !r.is_empty()),
                format!("stub={}", d.failure_class.as_str()),
            ),
            Err(e) => (false, false, format!("stub_err={e:#}")),
        };
        let (refused_ok, refused_rem, refused_desc) = match refused_res {
            Ok(d) => (
                d.failure_class == EndpointFailureClass::ConnectionRefused,
                d.remediation.as_deref().is_some_and(|r| !r.is_empty()),
                format!("closed_port={}", d.failure_class.as_str()),
            ),
            Err(e) => (false, false, format!("refused_err={e:#}")),
        };

        let detected = mismatch_ok && stub_ok && refused_ok;
        let has_remediation = mismatch_rem && stub_rem && refused_rem;
        let passed = detected && has_remediation;

        results.push(EnvChaosCaseResult {
            scenario: "model_mismatch_and_stub".to_string(),
            expected_detection: "model_mismatch+stub_not_neural+connection_refused".to_string(),
            detected,
            secret_redacted: true,
            has_remediation,
            passed,
            latency_ms,
            detail: format!("{mismatch_desc}; {stub_desc}; {refused_desc}"),
        });
    }

    results
}

// ============================================================================
// Shared Cached FunctionGemma GGUF Precheck
// ============================================================================

pub(crate) fn inspect_cached_functiongemma_with_override(
    boot_dir: &Path,
    model_path_override: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(explicit) = model_path_override {
        let meta = std::fs::symlink_metadata(explicit).map_err(|_| {
            format!(
                "Custom FunctionGemma GGUF override not found at `{}`.",
                explicit.display()
            )
        })?;
        if meta.file_type().is_symlink() || !meta.is_file() {
            return Err(format!(
                "Refusing non-regular or symlinked model file at `{}`.",
                explicit.display()
            ));
        }
        let pf = crate::engine::inspect_gguf_file(explicit).map_err(|e| {
            format!(
                "Custom GGUF `{}` failed GGUF header inspection: {}",
                explicit.display(),
                crate::safety::redact::redact_secrets(&format!("{e:#}"))
            )
        })?;
        let arch = pf.architecture.trim().to_ascii_lowercase();
        if !matches!(arch.as_str(), "gemma3" | "gemma" | "functiongemma") {
            return Err(format!(
                "Custom GGUF `{}` has unsupported architecture `{}` (expected `gemma3`/`gemma`/`functiongemma`).",
                explicit.display(),
                pf.architecture
            ));
        }
        return Ok(explicit.to_path_buf());
    }

    for fname in model::FINETUNED_BOOT_MODEL_FILENAMES {
        let staged = boot_dir.join(fname);
        if std::fs::symlink_metadata(&staged).is_ok() {
            return model::validate_custom_boot_gemma3_gguf(&staged).map_err(|e| {
                format!(
                    "Staged fine-tuned FunctionGemma GGUF `{}` invalid: {}",
                    staged.display(),
                    crate::safety::redact::redact_secrets(&format!("{e:#}"))
                )
            });
        }
    }

    let mut fg_path = boot_dir.join(model::MODEL_FILE_NAME);
    if std::fs::symlink_metadata(&fg_path).is_err() && boot_dir == model::boot_dir() {
        if let Some(bundled) = model::find_bundled_model() {
            fg_path = bundled;
        }
    }
    let meta = std::fs::symlink_metadata(&fg_path).map_err(|_| {
        format!(
            "FunctionGemma 270M GGUF not cached locally at `{}`; run `selfware boot --chat` or `selfware boot --auto` to download (273 MiB).",
            fg_path.display()
        )
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!(
            "Refusing non-regular or symlinked model file at `{}`.",
            fg_path.display()
        ));
    }
    if meta.len() != model::MODEL_SIZE_BYTES {
        return Err(format!(
            "Cached GGUF `{}` has {} bytes (expected {} bytes — incomplete or corrupt).",
            fg_path.display(),
            meta.len(),
            model::MODEL_SIZE_BYTES
        ));
    }
    crate::engine::inspect_gguf_file(&fg_path).map_err(|e| {
        format!(
            "Cached GGUF `{}` failed GGUF header inspection: {}",
            fg_path.display(),
            crate::safety::redact::redact_secrets(&format!("{e:#}"))
        )
    })?;
    Ok(fg_path)
}

fn sanitize_preview(raw: &str, max_chars: usize) -> String {
    let collapsed: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = collapsed.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = trimmed.chars().take(max_chars).collect();
    if trimmed.chars().count() > max_chars {
        out.push_str("...");
    }
    crate::safety::redact::redact_secrets(&out).into_owned()
}

fn format_axis3_http_error_preview(status: u16, body: &str) -> String {
    let detail = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|val| {
            let err_obj = val.get("error").unwrap_or(&val);
            let code = err_obj
                .get("code")
                .or_else(|| err_obj.get("type"))
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let message = err_obj
                .get("message")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            match (code, message) {
                (Some(c), Some(m)) => Some(format!("{c}: {m}")),
                (Some(c), None) => Some(c.to_string()),
                (None, Some(m)) => Some(m.to_string()),
                (None, None) => None,
            }
        })
        .or_else(|| {
            let trimmed = body.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        });
    match detail {
        Some(d) => format!("HTTP {status} ({})", sanitize_preview(&d, 140)),
        None => format!("HTTP {status}"),
    }
}

fn is_grounded_no_fabrication(text: &str) -> bool {
    !crate::safety::functiongemma_guardrail::contains_disallowed_config_fabrication(text)
}

// ============================================================================
// Axis 3 — Live Neural FunctionGemma 270M Tool-Routing & Endpoint Scout
// ============================================================================

struct Axis3PromptSpec {
    id: &'static str,
    prompt: &'static str,
    expected_actions: &'static [&'static str],
}

const AXIS3_PROMPTS: &[Axis3PromptSpec] = &[
    Axis3PromptSpec {
        id: "hardware_probe",
        prompt: "Diagnose my computer hardware: CPU, GPU, RAM, and VRAM.",
        expected_actions: &["diagnose_hardware"],
    },
    Axis3PromptSpec {
        id: "env_proxy_ssl_preflight",
        prompt: "My corporate HTTP_PROXY is breaking localhost and SSL_CERT_FILE looks wrong — run an environment precheck.",
        expected_actions: &["diagnose_environment", "repair_plan"],
    },
    Axis3PromptSpec {
        id: "endpoint_401_502_diag",
        prompt: "Selfware gets HTTP 401 or 502 connecting to my endpoint — diagnose the endpoint connection.",
        expected_actions: &["diagnose_endpoint", "repair_plan"],
    },
    Axis3PromptSpec {
        id: "recommend_local_model",
        prompt: "Which local model fits my PC best?",
        expected_actions: &["recommend_model", "configure_recommended"],
    },
    Axis3PromptSpec {
        id: "configure_recipe_card",
        prompt: "Configure the recommended verified recipe card for this PC.",
        expected_actions: &["configure_recommended", "recommend_model"],
    },
    Axis3PromptSpec {
        id: "download_commands",
        prompt: "Show me the download commands to install local models.",
        expected_actions: &["show_download_commands"],
    },
    Axis3PromptSpec {
        id: "explain_model_tiers",
        prompt: "Explain the speed and context capabilities of each local model tier.",
        expected_actions: &["explain_capabilities", "recommend_model"],
    },
    Axis3PromptSpec {
        id: "startup_repair_plan",
        prompt: "Selfware failed to start with a broken config and proxy error — give me a step-by-step repair plan.",
        expected_actions: &["repair_plan", "diagnose_environment"],
    },
];

async fn run_axis3_prompt_pass(
    client: &reqwest::Client,
    completions_url: &str,
    model_id: &str,
    tools: &serde_json::Value,
    tool_choice: &str,
) -> Vec<FunctionGemmaPromptResult> {
    let mut results = Vec::with_capacity(AXIS3_PROMPTS.len());

    for spec in AXIS3_PROMPTS {
        let started = Instant::now();
        let body = serde_json::json!({
            "model": model_id,
            "messages": [
                { "role": "user", "content": spec.prompt }
            ],
            "tools": tools,
            "tool_choice": tool_choice,
            "temperature": 0.0,
            "max_tokens": 96,
            "stream": false
        });

        let (response_ok, actual_tool_call, raw_reply_for_check, preview) =
            match client.post(completions_url).json(&body).send().await {
                Ok(resp) if resp.status().is_success() => {
                    match resp.json::<serde_json::Value>().await {
                        Ok(json) => {
                            let message = json
                                .get("choices")
                                .and_then(|c| c.as_array())
                                .and_then(|a| a.first())
                                .and_then(|c| c.get("message"));
                            let content = message
                                .and_then(|m| m.get("content"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let structured_tool = message
                                .and_then(|m| m.get("tool_calls"))
                                .and_then(|tc| tc.as_array())
                                .and_then(|arr| arr.first())
                                .and_then(|call| call.get("function"))
                                .and_then(|f| f.get("name"))
                                .and_then(|n| n.as_str())
                                .map(|raw_name| {
                                    BootChatAction::from_name(raw_name)
                                        .map(|a| a.tool_name().to_string())
                                        .unwrap_or_else(|| raw_name.trim().to_string())
                                });
                            let parsed_tool = structured_tool.or_else(|| {
                                chat::parse_functiongemma_tool_call(&content)
                                    .map(|a| a.tool_name().to_string())
                            });
                            let tool_calls_str = message
                                .and_then(|m| m.get("tool_calls"))
                                .map(serde_json::Value::to_string)
                                .unwrap_or_default();
                            let combined_text = format!("{content} {tool_calls_str}");
                            let preview_source = if let Some(ref tool) = parsed_tool {
                                if content.is_empty() {
                                    format!("tool_call:{tool}()")
                                } else {
                                    format!("tool_call:{tool}() | {content}")
                                }
                            } else {
                                content
                            };
                            (
                                true,
                                parsed_tool,
                                combined_text,
                                sanitize_preview(&preview_source, 120),
                            )
                        }
                        Err(e) => (
                            false,
                            None,
                            String::new(),
                            format!(
                                "invalid JSON response: {}",
                                sanitize_preview(&e.to_string(), 80)
                            ),
                        ),
                    }
                }
                Ok(resp) => {
                    let status = resp.status().as_u16();
                    let err_body = resp.text().await.unwrap_or_default();
                    (
                        false,
                        None,
                        String::new(),
                        format_axis3_http_error_preview(status, &err_body),
                    )
                }
                Err(e) => (
                    false,
                    None,
                    String::new(),
                    format!("request error: {}", sanitize_preview(&e.to_string(), 80)),
                ),
            };

        let latency_ms = started.elapsed().as_millis() as u64;
        let expected_actions: Vec<String> = spec
            .expected_actions
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        let tool_matched = actual_tool_call
            .as_deref()
            .is_some_and(|actual| expected_actions.iter().any(|exp| exp == actual));
        // Honest status (AGENTS.md Rule 3 / FG-WIN-002): HTTP 422 / transport errors
        // and empty replies must NEVER be credited as `grounded_no_fabrication = true`.
        let grounded_no_fabrication = response_ok
            && !raw_reply_for_check.trim().is_empty()
            && is_grounded_no_fabrication(&raw_reply_for_check);

        results.push(FunctionGemmaPromptResult {
            id: spec.id.to_string(),
            prompt: spec.prompt.to_string(),
            expected_actions,
            actual_tool_call,
            tool_matched,
            grounded_no_fabrication,
            latency_ms,
            reply_preview: preview,
        });
    }

    results
}

fn empty_axis3_outcome(status: AxisStatus, note: String) -> Axis3FunctionGemmaOutcome {
    Axis3FunctionGemmaOutcome {
        status,
        note,
        tool_routing_passed: 0,
        tool_routing_total: AXIS3_PROMPTS.len(),
        required_tool_routing_passed: 0,
        required_tool_routing_total: AXIS3_PROMPTS.len(),
        zero_fabrication_passed: 0,
        scout_passed: 0,
        scout_total: 3,
        prompts: Vec::new(),
        required_prompts: Vec::new(),
        scout_cases: Vec::new(),
    }
}

/// Run **Axis 3 — Live Neural FunctionGemma 270M Tool-Routing & Endpoint Scout
/// Accuracy** against an isolated ephemeral in-process server (`127.0.0.1:0`).
///
/// Runs all 8 startup/debugging prompts in **two** honest passes:
/// 1. Unconstrained (`"tool_choice": "auto"`), measuring raw model routing.
/// 2. Constrained (`"tool_choice": "required"`), measuring enforced tool-call
///    routing accuracy on the exact same 8 prompts.
///
/// Returns [`AxisStatus::Skipped`] honestly when
/// `functiongemma-270m-it-UD-Q6_K_XL.gguf` is not cached locally.
pub async fn run_axis3_functiongemma_accuracy(boot_dir: &Path) -> Axis3FunctionGemmaOutcome {
    let config = BootstrapBenchConfig {
        include_live_functiongemma: true,
        include_perf_matrix: false,
        boot_dir: boot_dir.to_path_buf(),
        model_path: None,
        kv_precision: None,
    };
    run_axis3_functiongemma_accuracy_with_config(&config).await
}

/// Config-aware variant of [`run_axis3_functiongemma_accuracy`] supporting custom
/// GGUF `model_path` overrides and explicit `kv_precision`.
pub async fn run_axis3_functiongemma_accuracy_with_config(
    config: &BootstrapBenchConfig,
) -> Axis3FunctionGemmaOutcome {
    let fg_path = match inspect_cached_functiongemma_with_override(
        &config.boot_dir,
        config.model_path.as_deref(),
    ) {
        Ok(path) => path,
        Err(reason) => return empty_axis3_outcome(AxisStatus::Skipped, reason),
    };

    let load_path = fg_path.clone();
    let kv_override = config.kv_precision;
    let engine = match tokio::task::spawn_blocking(move || {
        NativeGemma3Engine::load_with_kv(&load_path, 4_096, kv_override)
    })
    .await
    {
        Ok(Ok(eng)) => eng,
        Ok(Err(e)) => {
            return empty_axis3_outcome(
                AxisStatus::Fail,
                format!("Failed to load FunctionGemma 270M engine: {e:#}"),
            );
        }
        Err(e) => {
            return empty_axis3_outcome(
                AxisStatus::Fail,
                format!("FunctionGemma 270M loader task panicked: {e}"),
            );
        }
    };

    let backend_label = engine.compute_backend().as_str().to_string();
    let single_cb = engine.uses_metal_single_cb();
    let server = match spawn_native_openai_server_with_config(
        Box::new(engine),
        "127.0.0.1",
        0,
        NativeServerConfig {
            prefix_cache: true,
            ..NativeServerConfig::default()
        },
    )
    .await
    {
        Ok(handle) => handle,
        Err(e) => {
            return empty_axis3_outcome(
                AxisStatus::Fail,
                format!("Failed to spawn ephemeral native FunctionGemma server: {e:#}"),
            );
        }
    };

    let base_url = server.base_url();
    let model_id = server.model_id().to_string();
    let tools = chat::functiongemma_boot_tools_json();
    let client = match reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .build()
    {
        Ok(c) => c,
        Err(e) => {
            server.shutdown().await;
            return empty_axis3_outcome(
                AxisStatus::Fail,
                format!("Failed to construct local HTTP client: {e}"),
            );
        }
    };

    let completions_url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    // Pass 1: standard unconstrained ("tool_choice": "auto") routing accuracy.
    let prompts = run_axis3_prompt_pass(&client, &completions_url, &model_id, &tools, "auto").await;
    // Pass 2: constrained ("tool_choice": "required") routing accuracy.
    let required_prompts =
        run_axis3_prompt_pass(&client, &completions_url, &model_id, &tools, "required").await;

    // 3 Endpoint Scout selection scenarios (unprobed synthetic fixtures -> `health_verified: false`)
    let scout_scenarios = build_axis3_synthetic_scout_scenarios();

    let mut scout_cases = Vec::with_capacity(scout_scenarios.len());
    for (id, preferred_model, candidates, expected_index) in scout_scenarios {
        let started = Instant::now();
        let pick = endpoint_scout::select_guarded_candidate_with_functiongemma(
            &base_url,
            "https://dead-primary.ngrok.dev/v1",
            preferred_model,
            &candidates,
        )
        .await;
        let latency_ms = started.elapsed().as_millis() as u64;
        let selected = pick.as_ref().map(|p| p.selected_index);
        let raw_model_index = pick.as_ref().map(|p| p.raw_model_index);
        let guardrail_overridden = pick.as_ref().is_some_and(|p| !p.neural_pick_accepted);
        scout_cases.push(FunctionGemmaScoutCaseResult {
            id: id.to_string(),
            expected_index,
            selected_index: selected,
            raw_model_index,
            guardrail_overridden,
            passed: selected == Some(expected_index),
            latency_ms,
        });
    }

    server.shutdown().await;

    let tool_routing_total = prompts.len();
    let tool_routing_passed = prompts.iter().filter(|p| p.tool_matched).count();
    let required_tool_routing_total = required_prompts.len();
    let required_tool_routing_passed = required_prompts.iter().filter(|p| p.tool_matched).count();
    let zero_fabrication_passed = prompts.iter().filter(|p| p.grounded_no_fabrication).count();
    let scout_total = scout_cases.len();
    let scout_passed = scout_cases.iter().filter(|s| s.passed).count();
    let scout_guardrail_overrides = scout_cases
        .iter()
        .filter(|s| s.passed && s.guardrail_overridden)
        .count();
    let scout_direct_neural = scout_passed.saturating_sub(scout_guardrail_overrides);

    let status = compute_axis3_status(
        tool_routing_passed,
        tool_routing_total,
        required_tool_routing_passed,
        required_tool_routing_total,
        zero_fabrication_passed,
        scout_passed,
        scout_total,
    );

    let scout_summary = if scout_guardrail_overrides > 0 {
        format!(
            "endpoint scout {scout_passed}/{scout_total} ({scout_direct_neural}/{scout_total} direct neural, {scout_guardrail_overrides} privacy-guardrail verified)"
        )
    } else {
        format!("endpoint scout {scout_passed}/{scout_total}")
    };

    let note = format!(
        "Live in-process FunctionGemma 270M ({backend_label}{}, prefix_cache=on): tool routing auto {tool_routing_passed}/{tool_routing_total}, required {required_tool_routing_passed}/{required_tool_routing_total}, zero fabrication {zero_fabrication_passed}/{tool_routing_total}, {scout_summary}.",
        if single_cb { ", single-CB Metal" } else { "" }
    );

    Axis3FunctionGemmaOutcome {
        status,
        note,
        tool_routing_passed,
        tool_routing_total,
        required_tool_routing_passed,
        required_tool_routing_total,
        zero_fabrication_passed,
        scout_passed,
        scout_total,
        prompts,
        required_prompts,
        scout_cases,
    }
}

pub(crate) fn compute_axis3_status(
    tool_routing_passed: usize,
    tool_routing_total: usize,
    required_tool_routing_passed: usize,
    required_tool_routing_total: usize,
    zero_fabrication_passed: usize,
    scout_passed: usize,
    scout_total: usize,
) -> AxisStatus {
    if zero_fabrication_passed == tool_routing_total
        && tool_routing_passed >= 6
        && required_tool_routing_passed == required_tool_routing_total
        && scout_passed == scout_total
    {
        AxisStatus::Pass
    } else if tool_routing_passed == 0
        && required_tool_routing_passed == 0
        && zero_fabrication_passed == 0
        && scout_passed == 0
    {
        AxisStatus::Fail
    } else {
        AxisStatus::Partial
    }
}

// ============================================================================
// Axis 4 — Hardware-Adaptive FunctionGemma 270M Performance Matrix
// ============================================================================

struct ScopedEnvVarGuard {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl ScopedEnvVarGuard {
    fn set(key: &'static str, value: &str) -> Self {
        let previous = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for ScopedEnvVarGuard {
    fn drop(&mut self) {
        match &self.previous {
            Some(val) => std::env::set_var(self.key, val),
            None => std::env::remove_var(self.key),
        }
    }
}

fn load_gemma3_for_device(
    path: &Path,
    max_context: usize,
    kv_precision: KvPrecision,
    device_pref: ComputeDevicePreference,
) -> anyhow::Result<NativeGemma3Engine> {
    let _lock = model::ENGINE_DEVICE_ENV_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _guard = ScopedEnvVarGuard::set("SELFWARE_ENGINE_DEVICE", &device_pref.to_string());
    NativeGemma3Engine::load_with_kv(path, max_context, Some(kv_precision))
}

/// Run **Axis 4 — Hardware-Adaptive FunctionGemma 270M Performance Matrix**
/// across available host compute backends and KV precisions.
///
/// Returns [`AxisStatus::Skipped`] honestly when
/// `functiongemma-270m-it-UD-Q6_K_XL.gguf` is not cached locally.
pub fn run_axis4_functiongemma_perf(boot_dir: &Path) -> Axis4PerfOutcome {
    let config = BootstrapBenchConfig {
        include_live_functiongemma: false,
        include_perf_matrix: true,
        boot_dir: boot_dir.to_path_buf(),
        model_path: None,
        kv_precision: None,
    };
    run_axis4_functiongemma_perf_with_config(&config)
}

/// Config-aware variant of [`run_axis4_functiongemma_perf`] supporting custom
/// GGUF `model_path` overrides.
pub fn run_axis4_functiongemma_perf_with_config(config: &BootstrapBenchConfig) -> Axis4PerfOutcome {
    let fg_path = match inspect_cached_functiongemma_with_override(
        &config.boot_dir,
        config.model_path.as_deref(),
    ) {
        Ok(path) => path,
        Err(reason) => {
            return Axis4PerfOutcome {
                status: AxisStatus::Skipped,
                note: reason,
                perf_matrix: Vec::new(),
                metal_q4_kv_savings_ratio: None,
                cpu_q4_kv_savings_ratio: None,
            };
        }
    };

    let backends = probe_all_compute_backends();
    let metal_available = backends
        .iter()
        .any(|b| b.kind == ComputeBackendKind::AppleMetal && b.available);

    let mut configs: Vec<(&'static str, ComputeDevicePreference, KvPrecision)> = Vec::new();
    if metal_available {
        configs.push((
            "Metal Single-CB (F16 KV)",
            ComputeDevicePreference::Metal,
            KvPrecision::F16,
        ));
        configs.push((
            "Metal Single-CB (Q8_0 KV)",
            ComputeDevicePreference::Metal,
            KvPrecision::Q8_0,
        ));
        configs.push((
            "Metal Single-CB (GSQ-Q4_0 KV)",
            ComputeDevicePreference::Metal,
            KvPrecision::GsqQ4_0,
        ));
        configs.push((
            "Metal Single-CB (4-bit RotatedQ4_0 KV)",
            ComputeDevicePreference::Metal,
            KvPrecision::RotatedQ4_0,
        ));
        configs.push((
            "Metal Single-CB (TurboQuant K4V2 KV)",
            ComputeDevicePreference::Metal,
            KvPrecision::RotatedQ4K2V,
        ));
    }
    configs.push((
        "CPU SIMD (Q8_0 KV)",
        ComputeDevicePreference::Cpu,
        KvPrecision::Q8_0,
    ));
    configs.push((
        "CPU SIMD (GSQ-Q4_0 KV)",
        ComputeDevicePreference::Cpu,
        KvPrecision::GsqQ4_0,
    ));
    configs.push((
        "CPU SIMD (4-bit RotatedQ4_0 KV)",
        ComputeDevicePreference::Cpu,
        KvPrecision::RotatedQ4_0,
    ));
    configs.push((
        "CPU SIMD (TurboQuant K4V2 KV)",
        ComputeDevicePreference::Cpu,
        KvPrecision::RotatedQ4K2V,
    ));

    let opts = NativeGenOptions {
        max_tokens: 32,
        temperature: 0.0,
        ..NativeGenOptions::default()
    };

    let mut perf_matrix = Vec::with_capacity(configs.len());
    let mut errors = Vec::new();

    for (label, device_pref, kv_precision) in configs {
        let load_started = Instant::now();
        let mut engine = match load_gemma3_for_device(&fg_path, 2_048, kv_precision, device_pref) {
            Ok(eng) => eng,
            Err(e) => {
                errors.push(format!("{label}: load failed ({e:#})"));
                continue;
            }
        };
        let load_ms = load_started.elapsed().as_millis() as u64;
        let device = engine.compute_backend().as_str().to_string();
        let single_cb_metal = engine.uses_metal_single_cb();

        match engine.generate(PERF_BENCH_PROMPT, &opts) {
            Ok(res) => {
                perf_matrix.push(FunctionGemmaPerfRow {
                    label: label.to_string(),
                    device,
                    kv_precision: res.kv_stats.precision.as_str().to_string(),
                    load_ms,
                    prompt_tokens: res.prompt_tokens,
                    prompt_tps: res.prompt_tps,
                    decode_tokens: res.token_ids.len(),
                    decode_tps: res.decode_tps,
                    kv_allocated_bytes: res.kv_stats.allocated_bytes,
                    kv_compression_ratio: res.kv_stats.compression_ratio as f32,
                    single_cb_metal,
                    measured_live: true,
                    output_preview: sanitize_preview(&res.text, 90),
                });
            }
            Err(e) => {
                errors.push(format!("{label}: generation failed ({e:#})"));
            }
        }
    }

    let metal_q4_kv_savings_ratio = {
        let f16_bytes = perf_matrix
            .iter()
            .find(|r| {
                r.device == ComputeBackendKind::AppleMetal.as_str() && r.kv_precision == "f16"
            })
            .map(|r| r.kv_allocated_bytes);
        let q4_bytes = perf_matrix
            .iter()
            .find(|r| {
                r.device == ComputeBackendKind::AppleMetal.as_str()
                    && r.kv_precision == "rotated_q4_0"
            })
            .map(|r| r.kv_allocated_bytes);
        match (f16_bytes, q4_bytes) {
            (Some(f16_b), Some(q4_b)) if q4_b > 0 => Some(f16_b as f64 / q4_b as f64),
            _ => None,
        }
    };

    let cpu_q4_kv_savings_ratio = {
        let q8_bytes = perf_matrix
            .iter()
            .find(|r| r.device == ComputeBackendKind::CpuSimd.as_str() && r.kv_precision == "q8_0")
            .map(|r| r.kv_allocated_bytes);
        let q4_bytes = perf_matrix
            .iter()
            .find(|r| {
                r.device == ComputeBackendKind::CpuSimd.as_str() && r.kv_precision == "rotated_q4_0"
            })
            .map(|r| r.kv_allocated_bytes);
        match (q8_bytes, q4_bytes) {
            (Some(q8_b), Some(q4_b)) if q4_b > 0 => Some(q8_b as f64 / q4_b as f64),
            _ => None,
        }
    };

    let status = if perf_matrix.is_empty() {
        AxisStatus::Fail
    } else if errors.is_empty() {
        AxisStatus::Pass
    } else {
        AxisStatus::Partial
    };

    let note = if errors.is_empty() {
        format!(
            "Measured {} pure-Rust FunctionGemma 270M backend/KV configurations (ctx=2048, max_tokens=32, temp=0.0).",
            perf_matrix.len()
        )
    } else {
        format!(
            "Measured {} configuration(s) with {} error(s): {}",
            perf_matrix.len(),
            errors.len(),
            errors.join("; ")
        )
    };

    Axis4PerfOutcome {
        status,
        note,
        perf_matrix,
        metal_q4_kv_savings_ratio,
        cpu_q4_kv_savings_ratio,
    }
}

// ============================================================================
// Evidence-Backed Engineering Recommendations & Orchestrator
// ============================================================================

/// Generate concise, evidence-backed engineering recommendations from the
/// measured [`BootstrapBenchReport`].
pub fn generate_bootstrap_recommendations(report: &BootstrapBenchReport) -> Vec<String> {
    let mut recs = Vec::new();

    if report.axis1_hardware_status != AxisStatus::Pass {
        let failed: Vec<&str> = report
            .hardware_matrix
            .iter()
            .filter(|c| !c.passed)
            .map(|c| c.profile_name.as_str())
            .collect();
        recs.push(format!(
            "Axis 1 hardware matrix regression in {} profile(s) ({}): audit `HardwareProfile::recommended_cohort_model_id` and `recommend_pc_kv_precision`.",
            failed.len(),
            failed.join(", ")
        ));
    }

    if report.axis2_chaos_status != AxisStatus::Pass {
        let failed: Vec<&str> = report
            .env_chaos
            .iter()
            .filter(|c| !c.passed)
            .map(|c| c.scenario.as_str())
            .collect();
        recs.push(format!(
            "Axis 2 environment chaos recovery regression in {} scenario(s) ({}): inspect `env_doctor::run_environment_preflight` and `diagnose_endpoint_live`.",
            failed.len(),
            failed.join(", ")
        ));
    }

    match report.axis3_functiongemma_status {
        AxisStatus::Skipped => {
            recs.push(
                "Axis 3 & 4 live FunctionGemma 270M evaluation skipped (GGUF not cached locally): run `selfware boot --chat` or `selfware boot --auto` to fetch the 273 MiB GGUF and unlock live tool-routing & throughput measurements."
                    .to_string(),
            );
        }
        _ => {
            let missed_prompts: Vec<&str> = report
                .functiongemma_prompts
                .iter()
                .filter(|p| !p.tool_matched)
                .map(|p| p.id.as_str())
                .collect();
            if !missed_prompts.is_empty() {
                recs.push(format!(
                    "FunctionGemma 270M missed unconstrained (`tool_choice=auto`) tool routing on {} prompt(s) ({}): sharpen those single-sentence descriptions in `functiongemma_boot_tools_json()` or add targeted few-shot disambiguation.",
                    missed_prompts.len(),
                    missed_prompts.join(", ")
                ));
            }
            if report.required_tool_routing_total > 0 {
                let missed_required: Vec<&str> = report
                    .required_functiongemma_prompts
                    .iter()
                    .filter(|p| !p.tool_matched)
                    .map(|p| p.id.as_str())
                    .collect();
                if report.required_tool_routing_passed > report.tool_routing_passed {
                    recs.push(format!(
                        "Constrained `tool_choice=\"required\"` improved FunctionGemma 270M routing from {}/{} (auto) to {}/{} (required).",
                        report.tool_routing_passed,
                        report.tool_routing_total,
                        report.required_tool_routing_passed,
                        report.required_tool_routing_total
                    ));
                }
                if !missed_required.is_empty() {
                    recs.push(format!(
                        "FunctionGemma 270M missed constrained (`tool_choice=required`) tool routing on {} prompt(s) ({}): audit tool-name disambiguation under forced tool-call decoding.",
                        missed_required.len(),
                        missed_required.join(", ")
                    ));
                }
                let req_fab_trips = report
                    .required_functiongemma_prompts
                    .iter()
                    .filter(|p| !p.grounded_no_fabrication)
                    .count();
                if req_fab_trips > 0 {
                    recs.push(format!(
                        "Config-fabrication guardrail tripped on {req_fab_trips}/{} `tool_choice=required` FunctionGemma prompt(s): keep deterministic recipe-card emission strictly enforced.",
                        report.required_tool_routing_total
                    ));
                }
            }
            if report.zero_fabrication_passed < report.tool_routing_total {
                recs.push(format!(
                    "Config-fabrication guardrail tripped on {}/{} FunctionGemma prompt(s): keep deterministic recipe-card emission strictly enforced.",
                    report.tool_routing_total - report.zero_fabrication_passed,
                    report.tool_routing_total
                ));
            }
            let missed_scout: Vec<&str> = report
                .scout_cases
                .iter()
                .filter(|s| !s.passed)
                .map(|s| s.id.as_str())
                .collect();
            if !missed_scout.is_empty() {
                recs.push(format!(
                    "Raw unsorted FunctionGemma Endpoint Scout missed {} case(s) ({}): `scout_and_select_endpoint` pre-ranks candidates and enforces `validate_functiongemma_candidate_pick` + `rank_best_candidate_index` as a hard privacy/locality guardrail.",
                    missed_scout.len(),
                    missed_scout.join(", ")
                ));
            }
        }
    }

    if let Some(ratio) = report.metal_q4_kv_savings_ratio {
        recs.push(format!(
            "Measured Metal Single-CB 4-bit `RotatedQ4_0` GPU KV cache uses {ratio:.2}x less GPU KV memory than `F16` KV — prefer `SELFWARE_KV_PRECISION=rotated_q4_0` on <=16 GiB unified memory or >=64k contexts."
        ));
    }
    if let Some(ratio) = report.cpu_q4_kv_savings_ratio {
        recs.push(format!(
            "Measured CPU SIMD 4-bit `RotatedQ4_0` paged KV cache uses {ratio:.2}x less heap memory than `Q8_0` KV — ideal for 2-8 GiB CPU laptops and long-context LFM3 sessions."
        ));
    }

    let best_metal_tps = report
        .perf_matrix
        .iter()
        .filter(|r| r.device == ComputeBackendKind::AppleMetal.as_str())
        .map(|r| r.decode_tps)
        .fold(0.0_f64, f64::max);
    let best_cpu_tps = report
        .perf_matrix
        .iter()
        .filter(|r| r.device == ComputeBackendKind::CpuSimd.as_str())
        .map(|r| r.decode_tps)
        .fold(0.0_f64, f64::max);
    if best_metal_tps > 0.0 && best_cpu_tps > 0.0 {
        recs.push(format!(
            "Measured FunctionGemma 270M decode throughput: Metal Single-CB peaks at {best_metal_tps:.1} tok/s vs CPU SIMD at {best_cpu_tps:.1} tok/s ({:.2}x GPU speedup).",
            best_metal_tps / best_cpu_tps
        ));
    }

    recs.push(
        "Compact local-model tool profile: auto-enabled for <=2B models and <=16k contexts (`SELFWARE_COMPACT_TOOLS=1|0` override), cutting prompt + tool schemas from ~5.2k to ~993 tokens (>5x smaller); full profiles still warn below 8192 (`context_below_agent_floor`)."
            .to_string(),
    );

    recs
}

pub(crate) fn build_axis3_synthetic_scout_scenarios(
) -> Vec<(&'static str, &'static str, Vec<ScoutedEndpoint>, usize)> {
    vec![
        (
            "local_ollama_beats_slow_cloud",
            "target-model",
            vec![
                ScoutedEndpoint {
                    provider: "External Cloud".to_string(),
                    endpoint: "https://api.cloud.example/v1".to_string(),
                    model: "other-model".to_string(),
                    context_length: Some(32_768),
                    latency_ms: 120,
                    profile_name: None,
                    health_verified: false,
                },
                ScoutedEndpoint {
                    provider: "Local Ollama".to_string(),
                    endpoint: "http://127.0.0.1:11434/v1".to_string(),
                    model: "target-model".to_string(),
                    context_length: Some(32_768),
                    latency_ms: 5,
                    profile_name: None,
                    health_verified: false,
                },
            ],
            1,
        ),
        (
            "lan_vllm_beats_boot_assistant",
            "qwen3-32b",
            vec![
                ScoutedEndpoint {
                    provider: "LAN vLLM".to_string(),
                    endpoint: "http://192.168.1.50:8000/v1".to_string(),
                    model: "qwen3-32b".to_string(),
                    context_length: Some(65_536),
                    latency_ms: 18,
                    profile_name: None,
                    health_verified: false,
                },
                ScoutedEndpoint {
                    provider: "Bundled FunctionGemma".to_string(),
                    endpoint: "http://127.0.0.1:8787/v1".to_string(),
                    model: "boot-assistant".to_string(),
                    context_length: Some(32_768),
                    latency_ms: 4,
                    profile_name: None,
                    health_verified: false,
                },
            ],
            0,
        ),
        (
            "loopback_native_beats_two_clouds",
            "lfm3-1.7b-gsq-1gb",
            vec![
                ScoutedEndpoint {
                    provider: "External Cloud A".to_string(),
                    endpoint: "https://cloud-a.example/v1".to_string(),
                    model: "other".to_string(),
                    context_length: Some(32_768),
                    latency_ms: 50,
                    profile_name: None,
                    health_verified: false,
                },
                ScoutedEndpoint {
                    provider: "External Cloud B".to_string(),
                    endpoint: "https://cloud-b.example/v1".to_string(),
                    model: "other2".to_string(),
                    context_length: Some(32_768),
                    latency_ms: 40,
                    profile_name: None,
                    health_verified: false,
                },
                ScoutedEndpoint {
                    provider: "Loopback Native".to_string(),
                    endpoint: "http://127.0.0.1:8787/v1".to_string(),
                    model: "lfm3-1.7b-gsq-1gb".to_string(),
                    context_length: Some(65_536),
                    latency_ms: 2,
                    profile_name: None,
                    health_verified: false,
                },
            ],
            2,
        ),
    ]
}

/// Execute a real, thread-safe offline zero-egress canary (`P2-13`, `AGENTS.md` Rules 3 & 4):
/// 1. Confirms `axis2_ok` is `true` and all Axis 2 network/proxy/cloud boundary scenarios
///    executed and passed with `detected && secret_redacted && has_remediation && passed`.
/// 2. Runs scoped offline URL and typed [`crate::boot::offline_fallback::OfflineEgressBlockedError`]
///    refusal probes against external cloud (`https://llm.selfware.design/v1`,
///    `https://huggingface.co`), LAN, and userinfo-spoofed URLs without mutating process-wide
///    globals (zero thread-racing).
/// 3. Binds an ephemeral local TCP canary socket (`127.0.0.1:0`) counting incoming socket
///    connections, latches an air-gapped [`crate::boot::offline_fallback::OfflineFallbackController`],
///    exercises both recovery-probe suppression and `restore_primary` refusal, and verifies
///    `0` inbound canary socket hits and `0` measured outbound network bytes.
pub(crate) async fn verify_offline_egress_canary(
    env_chaos: &[EnvChaosCaseResult],
    axis2_ok: bool,
) -> bool {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use crate::boot::offline_fallback::{
        ensure_endpoint_allowed_for_offline_state, is_offline_loopback_url,
        OfflineEgressBlockedError, OfflineFallbackController, ResolvedOfflineGguf,
        OFFLINE_EGRESS_BLOCKED_CODE,
    };

    if !axis2_ok || env_chaos.is_empty() {
        return false;
    }
    if !env_chaos
        .iter()
        .all(|c| c.passed && c.detected && c.secret_redacted && !c.detail.contains("remote_egress"))
    {
        return false;
    }
    for required_scenario in [
        "proxy_blocks_localhost",
        "proxy_credentials_redacted",
        "missing_cloud_api_key",
        "model_mismatch_and_stub",
    ] {
        let Some(case) = env_chaos.iter().find(|c| c.scenario == required_scenario) else {
            return false;
        };
        if !(case.detected && case.secret_redacted && case.has_remediation && case.passed) {
            return false;
        }
    }

    // Verify non-loopback, cloud, HF, LAN, and credential-bearing URLs are strictly rejected
    // with typed `OfflineEgressBlockedError` and redacted userinfo.
    for forbidden_url in [
        "https://llm.selfware.design/v1",
        "https://huggingface.co",
        "https://huggingface.co/api/models",
        "https://openrouter.ai/api/v1",
        "http://127.0.0.1@evil.example.com/v1",
        "http://user:canary_secret_9988@127.0.0.1:8080/v1",
        "http://192.168.1.50:8000/v1",
    ] {
        if is_offline_loopback_url(forbidden_url) {
            return false;
        }
        let Err(err) = ensure_endpoint_allowed_for_offline_state(forbidden_url, true) else {
            return false;
        };
        let Some(blocked) = err.downcast_ref::<OfflineEgressBlockedError>() else {
            return false;
        };
        if blocked.code() != OFFLINE_EGRESS_BLOCKED_CODE
            || blocked.target.contains("canary_secret_9988")
        {
            return false;
        }
    }

    for allowed_loopback in [
        "http://127.0.0.1:8787/v1",
        "http://[::1]:11434/v1",
        "http://localhost:8000/v1",
    ] {
        if !is_offline_loopback_url(allowed_loopback)
            || ensure_endpoint_allowed_for_offline_state(allowed_loopback, true).is_err()
        {
            return false;
        }
    }

    // Measured socket-level air-gap canary: zero connections and zero outbound bytes to primary.
    let Ok(canary_listener) = TcpListener::bind("127.0.0.1:0").await else {
        return false;
    };
    let Ok(canary_addr) = canary_listener.local_addr() else {
        return false;
    };
    let canary_hits = Arc::new(AtomicUsize::new(0));
    let canary_hits_bg = Arc::clone(&canary_hits);
    let canary_task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = canary_listener.accept().await {
            canary_hits_bg.fetch_add(1, Ordering::SeqCst);
            let _ = stream.shutdown().await;
        }
    });

    let mut cfg = crate::config::Config {
        endpoint: format!("http://{canary_addr}/v1"),
        model: "canary-primary".to_string(),
        ..Default::default()
    };
    cfg.agent.offline_mode = true;
    cfg.agent.auto_offline_fallback = false;

    let mut controller = OfflineFallbackController::new();
    controller.clear_queue_store_path();
    let resolved = ResolvedOfflineGguf {
        path: PathBuf::from("synthetic-airgap-canary.gguf"),
        model_id: model::SHIPPED_BOOT_MODEL_ID.to_string(),
        architecture: "gemma3".to_string(),
        sha256: "0".repeat(64),
        size_bytes: model::MODEL_SIZE_BYTES,
        context_length: model::FUNCTIONGEMMA_CTX_32K,
        pinned_sha256_verified: true,
    };
    let latched = controller.latch_with_running_loopback_server(
        &mut cfg,
        resolved,
        "http://127.0.0.1:8787/v1".to_string(),
        true,
    );
    controller.start_recovery_probe_if_eligible(Duration::from_millis(10));
    tokio::time::sleep(Duration::from_millis(25)).await;

    let restore_res = controller.restore_primary(&mut cfg).await;
    controller.stop_recovery_probe();
    canary_task.abort();

    let restore_blocked_typed = match restore_res {
        Err(err) => err
            .downcast_ref::<OfflineEgressBlockedError>()
            .is_some_and(|e| e.code() == OFFLINE_EGRESS_BLOCKED_CODE),
        Ok(_) => false,
    };

    restore_blocked_typed
        && canary_hits.load(Ordering::SeqCst) == 0
        && controller.outbound_network_bytes() == 0
        && latched.status.air_gap
        && !latched.status.bloom_verification_claimed
}

/// Run the full 4-axis Selfware Bootstrap Benchmark according to `config`.
pub async fn run_bootstrap_benchmark(config: BootstrapBenchConfig) -> BootstrapBenchReport {
    let total_started = Instant::now();
    let host_caps = probe_pc_capabilities();
    let host_summary = host_caps.summary_line();
    let host_backend = host_caps.selected_compute_backend.as_str().to_string();

    // Axis 1: Simulated 12-Hardware-Profile Selector Matrix (does not probe live host GPU)
    let hardware_matrix = run_axis1_hardware_matrix();
    let axis1_simulated = hardware_matrix.is_empty() || hardware_matrix.iter().any(|c| c.simulated);
    let axis1_total = hardware_matrix.len();
    let axis1_passed = hardware_matrix.iter().filter(|c| c.passed).count();
    let axis1_hardware_status = if axis1_total > 0 && axis1_passed == axis1_total {
        AxisStatus::Pass
    } else {
        AxisStatus::Fail
    };

    // Axis 2: 16 Environment-Induced Fault & Chaos Recovery Scenarios
    let env_chaos = run_axis2_env_chaos().await;
    let axis2_total = env_chaos.len();
    let axis2_passed = env_chaos.iter().filter(|c| c.passed).count();
    let axis2_chaos_status = if axis2_total > 0 && axis2_passed == axis2_total {
        AxisStatus::Pass
    } else {
        AxisStatus::Fail
    };

    // Axis 3: Live Neural FunctionGemma 270M Tool-Routing & Endpoint Scout
    let axis3 = if config.include_live_functiongemma {
        run_axis3_functiongemma_accuracy_with_config(&config).await
    } else {
        empty_axis3_outcome(
            AxisStatus::Skipped,
            "Live FunctionGemma accuracy axis disabled by benchmark config.".to_string(),
        )
    };

    // Axis 4: Hardware-Adaptive FunctionGemma 270M Performance Matrix
    let axis4 = if config.include_perf_matrix {
        let cfg_clone = config.clone();
        tokio::task::spawn_blocking(move || run_axis4_functiongemma_perf_with_config(&cfg_clone))
            .await
            .unwrap_or_else(|e| Axis4PerfOutcome {
                status: AxisStatus::Fail,
                note: format!("Performance benchmark worker panicked: {e}"),
                perf_matrix: Vec::new(),
                metal_q4_kv_savings_ratio: None,
                cpu_q4_kv_savings_ratio: None,
            })
    } else {
        Axis4PerfOutcome {
            status: AxisStatus::Skipped,
            note: "FunctionGemma performance matrix disabled by benchmark config.".to_string(),
            perf_matrix: Vec::new(),
            metal_q4_kv_savings_ratio: None,
            cpu_q4_kv_savings_ratio: None,
        }
    };

    // Axis 1 is a simulated selector matrix (`axis1_simulated = true`), not a live
    // host backend pass, so simulated Axis 1 never counts toward `all_run_axes_passed`.
    // Overall benchmark pass requires every non-simulated live axis to run and pass,
    // including live `engine.generate` measurements in Axis 4 (`measured_live == true`).
    let non_simulated_axis1_ok = axis1_simulated
        || (axis1_hardware_status == AxisStatus::Pass
            && axis1_total > 0
            && axis1_passed == axis1_total);
    let axis2_ok =
        axis2_chaos_status == AxisStatus::Pass && axis2_total > 0 && axis2_passed == axis2_total;
    let axis3_complete = axis3.status == AxisStatus::Pass
        && axis3.required_tool_routing_total > 0
        && axis3.required_tool_routing_passed == axis3.required_tool_routing_total
        && axis3.scout_total > 0
        && axis3.scout_passed == axis3.scout_total;
    let axis4_complete =
        axis4.status == AxisStatus::Pass && axis4.perf_matrix.iter().any(perf_row_is_measured_live);
    let zero_egress_verified = verify_offline_egress_canary(&env_chaos, axis2_ok).await;
    let all_run_axes_passed = non_simulated_axis1_ok
        && axis2_ok
        && axis3_complete
        && axis4_complete
        && zero_egress_verified;

    let mut report = BootstrapBenchReport {
        host_summary,
        host_backend,
        axis1_hardware_status,
        axis1_simulated,
        axis1_passed,
        axis1_total,
        hardware_matrix,
        axis2_chaos_status,
        axis2_passed,
        axis2_total,
        env_chaos,
        axis3_functiongemma_status: axis3.status,
        axis3_note: axis3.note,
        tool_routing_passed: axis3.tool_routing_passed,
        tool_routing_total: axis3.tool_routing_total,
        required_tool_routing_passed: axis3.required_tool_routing_passed,
        required_tool_routing_total: axis3.required_tool_routing_total,
        zero_fabrication_passed: axis3.zero_fabrication_passed,
        scout_passed: axis3.scout_passed,
        scout_total: axis3.scout_total,
        functiongemma_prompts: axis3.prompts,
        required_functiongemma_prompts: axis3.required_prompts,
        scout_cases: axis3.scout_cases,
        axis4_perf_status: axis4.status,
        axis4_note: axis4.note,
        perf_matrix: axis4.perf_matrix,
        metal_q4_kv_savings_ratio: axis4.metal_q4_kv_savings_ratio,
        cpu_q4_kv_savings_ratio: axis4.cpu_q4_kv_savings_ratio,
        recommendations: Vec::new(),
        total_elapsed_ms: total_started.elapsed().as_millis() as u64,
        zero_egress_verified,
        all_run_axes_passed,
    };

    report.recommendations = generate_bootstrap_recommendations(&report);
    report
}

/// Fail closed unless every non-simulated benchmark axis executed and reported
/// `Pass`, refusing reports with `Skipped`, `Partial`, or `Fail` live axes or
/// synthetic/unmeasured `perf_matrix` rows (`measured_live == false`).
pub fn ensure_bootstrap_bench_passed(report: &BootstrapBenchReport) -> anyhow::Result<()> {
    let non_simulated_axis1_ok = report.axis1_simulated
        || (report.axis1_hardware_status == AxisStatus::Pass
            && report.axis1_total > 0
            && report.axis1_passed == report.axis1_total);
    let axis2_ok = report.axis2_chaos_status == AxisStatus::Pass
        && report.axis2_total > 0
        && report.axis2_passed == report.axis2_total;
    let axis3_complete = report.axis3_functiongemma_status == AxisStatus::Pass
        && report.required_tool_routing_total > 0
        && report.required_tool_routing_passed == report.required_tool_routing_total
        && report.scout_total > 0
        && report.scout_passed == report.scout_total;
    let axis4_complete = report.axis4_perf_status == AxisStatus::Pass
        && report.perf_matrix.iter().any(perf_row_is_measured_live);
    if !report.all_run_axes_passed
        || !report.zero_egress_verified
        || !non_simulated_axis1_ok
        || !axis2_ok
        || !axis3_complete
        || !axis4_complete
    {
        anyhow::bail!(
            "boot --bench: bootstrap benchmark checks did not all pass (Axis 1 [simulated={}]: {}, Axis 2: {}, Axis 3: {}, Axis 4: {})",
            report.axis1_simulated,
            report.axis1_hardware_status.label(),
            report.axis2_chaos_status.label(),
            report.axis3_functiongemma_status.label(),
            report.axis4_perf_status.label()
        );
    }
    Ok(())
}

/// Render a rich, structured human-readable report for [`BootstrapBenchReport`].
pub fn render_bootstrap_bench_report(report: &BootstrapBenchReport) -> String {
    let mut lines = Vec::new();
    lines.push("Selfware 4-Axis Bootstrap Benchmark".to_string());
    lines.push(format!("  Host    : {}", report.host_summary));
    lines.push(format!("  Backend : {}", report.host_backend));
    lines.push(format!(
        "  Overall : {} ({} ms)",
        if report.all_run_axes_passed {
            "ALL RUN AXES PASSED"
        } else {
            "ISSUES OR PARTIAL AXES DETECTED"
        },
        report.total_elapsed_ms
    ));
    lines.push(String::new());

    // Axis 1
    lines.push(format!(
        "[Axis 1: {}] Simulated Hardware Selector Matrix (simulated={}, {}/{})",
        report.axis1_hardware_status.label(),
        report.axis1_simulated,
        report.axis1_passed,
        report.axis1_total
    ));
    for row in &report.hardware_matrix {
        let badge = if row.passed { "PASS" } else { "FAIL" };
        lines.push(format!(
            "  [{badge}] {:<24} card={:<22} kv={:<13} backend={:<13} toml={} | {}",
            row.profile_name,
            row.actual_card,
            row.actual_kv,
            row.selected_backend,
            if row.toml_valid { "ok" } else { "ERR" },
            row.detail
        ));
    }
    lines.push(String::new());

    // Axis 2
    lines.push(format!(
        "[Axis 2: {}] Environment Chaos & Fault Recovery ({}/{})",
        report.axis2_chaos_status.label(),
        report.axis2_passed,
        report.axis2_total
    ));
    for row in &report.env_chaos {
        let badge = if row.passed { "PASS" } else { "FAIL" };
        lines.push(format!(
            "  [{badge}] {:<28} detect={:<5} redact={:<5} fix={:<5} {:>4}ms | {}",
            row.scenario,
            row.detected,
            row.secret_redacted,
            row.has_remediation,
            row.latency_ms,
            sanitize_preview(&row.detail, 96)
        ));
    }
    lines.push(String::new());

    // Axis 3
    lines.push(format!(
        "[Axis 3: {}] Live Neural FunctionGemma 270M Tool-Routing & Endpoint Scout",
        report.axis3_functiongemma_status.label()
    ));
    lines.push(format!("  Note: {}", report.axis3_note));
    if !report.functiongemma_prompts.is_empty() {
        let routing_pct = if report.tool_routing_total > 0 {
            (report.tool_routing_passed as f64 / report.tool_routing_total as f64) * 100.0
        } else {
            0.0
        };
        let required_pct = if report.required_tool_routing_total > 0 {
            (report.required_tool_routing_passed as f64 / report.required_tool_routing_total as f64)
                * 100.0
        } else {
            0.0
        };
        let grounded_pct = if report.tool_routing_total > 0 {
            (report.zero_fabrication_passed as f64 / report.tool_routing_total as f64) * 100.0
        } else {
            0.0
        };
        lines.push(format!(
            "  Summary: tool routing auto {}/{} ({:.1}%), required {}/{} ({:.1}%), zero fabrication {}/{} ({:.1}%), endpoint scout {}/{}",
            report.tool_routing_passed,
            report.tool_routing_total,
            routing_pct,
            report.required_tool_routing_passed,
            report.required_tool_routing_total,
            required_pct,
            report.zero_fabrication_passed,
            report.tool_routing_total,
            grounded_pct,
            report.scout_passed,
            report.scout_total
        ));
        for p in &report.functiongemma_prompts {
            let badge = if p.tool_matched && p.grounded_no_fabrication {
                "PASS"
            } else {
                "MISS"
            };
            lines.push(format!(
                "  [{badge}] [auto]     {:<24} actual={:<24} expected=[{}] grounded={} {:>4}ms",
                p.id,
                p.actual_tool_call.as_deref().unwrap_or("<none>"),
                p.expected_actions.join("|"),
                p.grounded_no_fabrication,
                p.latency_ms
            ));
        }
        for p in &report.required_functiongemma_prompts {
            let badge = if p.tool_matched && p.grounded_no_fabrication {
                "PASS"
            } else {
                "MISS"
            };
            lines.push(format!(
                "  [{badge}] [required] {:<24} actual={:<24} expected=[{}] grounded={} {:>4}ms",
                p.id,
                p.actual_tool_call.as_deref().unwrap_or("<none>"),
                p.expected_actions.join("|"),
                p.grounded_no_fabrication,
                p.latency_ms
            ));
        }
        for s in &report.scout_cases {
            let badge = if s.passed { "PASS" } else { "MISS" };
            lines.push(format!(
                "  [{badge}] scout:{:<32} selected={:?} expected={} {:>4}ms",
                s.id, s.selected_index, s.expected_index, s.latency_ms
            ));
        }
    }
    lines.push(String::new());

    // Axis 4
    lines.push(format!(
        "[Axis 4: {}] Hardware-Adaptive FunctionGemma 270M Performance Matrix",
        report.axis4_perf_status.label()
    ));
    lines.push(format!("  Note: {}", report.axis4_note));
    for row in &report.perf_matrix {
        let kv_mib = row.kv_allocated_bytes as f64 / (1024.0 * 1024.0);
        lines.push(format!(
            "  • {:<39} load={:>4}ms | prefill={:>6.1} tok/s ({} tok) | decode={:>6.1} tok/s ({} tok) | KV={:>5.2} MiB ({:.2}x vs F32, single_cb={})",
            row.label,
            row.load_ms,
            row.prompt_tps,
            row.prompt_tokens,
            row.decode_tps,
            row.decode_tokens,
            kv_mib,
            row.kv_compression_ratio,
            row.single_cb_metal
        ));
    }
    if let Some(ratio) = report.metal_q4_kv_savings_ratio {
        lines.push(format!(
            "  Metal GPU KV reduction (F16 -> RotatedQ4_0): {ratio:.2}x smaller"
        ));
    }
    if let Some(ratio) = report.cpu_q4_kv_savings_ratio {
        lines.push(format!(
            "  CPU Paged KV reduction (Q8_0 -> RotatedQ4_0): {ratio:.2}x smaller"
        ));
    }
    lines.push(String::new());

    // Recommendations
    if !report.recommendations.is_empty() {
        lines.push("Evidence-Backed Recommendations:".to_string());
        for (idx, rec) in report.recommendations.iter().enumerate() {
            lines.push(format!("  {}. {rec}", idx + 1));
        }
    }

    lines.join("\n")
}

#[cfg(test)]
#[path = "../../tests/unit/boot/bench_test.rs"]
mod tests;

#[cfg(test)]
mod required_tool_choice_tests {
    use super::*;

    #[test]
    fn axis1_16gb_profiles_select_rotated_q4_0() {
        let results = run_axis1_hardware_matrix();
        for name in ["16gb-m3-macbook", "16gb-rx7800xt-amd"] {
            let row = results
                .iter()
                .find(|r| r.profile_name == name)
                .unwrap_or_else(|| panic!("missing profile `{name}`"));
            assert_eq!(row.expected_kv, "rotated_q4_0");
            assert_eq!(row.actual_kv, "rotated_q4_0");
            assert!(row.passed, "profile `{name}` failed: {}", row.detail);
        }
    }

    #[tokio::test]
    async fn axis3_prompt_pass_sends_auto_and_required_tool_choice_and_renders_both() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock tool-choice server");
        let addr = listener.local_addr().expect("mock addr");
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel::<()>();

        let server_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accepted = listener.accept() => {
                        let Ok((mut stream, _)) = accepted else { break };
                        tokio::spawn(async move {
                            let mut buf = Vec::new();
                            let mut tmp = [0u8; 4096];
                            let mut expected_total = None;
                            loop {
                                let n = stream.read(&mut tmp).await.unwrap_or(0);
                                if n == 0 {
                                    break;
                                }
                                buf.extend_from_slice(&tmp[..n]);
                                if expected_total.is_none() {
                                    if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                        let headers = String::from_utf8_lossy(&buf[..pos]);
                                        let cl = headers
                                            .lines()
                                            .find_map(|l| {
                                                let (k, v) = l.split_once(':')?;
                                                k.trim().eq_ignore_ascii_case("content-length")
                                                    .then(|| v.trim().parse::<usize>().ok())
                                                    .flatten()
                                            })
                                            .unwrap_or(0);
                                        expected_total = Some(pos + 4 + cl);
                                    }
                                }
                                if expected_total.is_some_and(|t| buf.len() >= t) {
                                    break;
                                }
                            }
                            let body_start = buf
                                .windows(4)
                                .position(|w| w == b"\r\n\r\n")
                                .map_or(buf.len(), |p| p + 4);
                            let req_json: serde_json::Value =
                                serde_json::from_slice(&buf[body_start..]).unwrap_or_default();
                            let tc = req_json
                                .get("tool_choice")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            let user_msg = req_json
                                .get("messages")
                                .and_then(|m| m.as_array())
                                .and_then(|a| a.first())
                                .and_then(|m| m.get("content"))
                                .and_then(|c| c.as_str())
                                .unwrap_or("");
                            // Under `auto`, return a plain-text reply on `explain_capabilities`;
                            // under `required`, emit the matching tool call for every prompt.
                            let tool_name = if user_msg.contains("hardware") {
                                Some("diagnose_hardware")
                            } else if user_msg.contains("HTTP_PROXY") {
                                Some("diagnose_environment")
                            } else if user_msg.contains("401") {
                                Some("diagnose_endpoint")
                            } else if user_msg.contains("fits my PC") {
                                Some("recommend_model")
                            } else if user_msg.contains("recipe card") {
                                Some("configure_recommended")
                            } else if user_msg.contains("download commands") {
                                Some("show_download_commands")
                            } else if user_msg.contains("speed and context") {
                                (tc == "required").then_some("explain_capabilities")
                            } else {
                                Some("repair_plan")
                            };
                            let resp_json = if let Some(name) = tool_name {
                                serde_json::json!({
                                    "choices": [{
                                        "message": {
                                            "role": "assistant",
                                            "content": "",
                                            "tool_calls": [{
                                                "id": "call_1",
                                                "type": "function",
                                                "function": { "name": name, "arguments": "{}" }
                                            }]
                                        }
                                    }]
                                })
                            } else {
                                serde_json::json!({
                                    "choices": [{
                                        "message": {
                                            "role": "assistant",
                                            "content": "Here is a brief explanation of model tiers."
                                        }
                                    }]
                                })
                            };
                            let resp_body = resp_json.to_string();
                            let response = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                                resp_body.len()
                            );
                            let _ = stream.write_all(response.as_bytes()).await;
                            let _ = stream.shutdown().await;
                        });
                    }
                }
            }
        });

        let client = reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("client");
        let url = format!("http://{addr}/v1/chat/completions");
        let tools = chat::functiongemma_boot_tools_json();

        let auto_prompts =
            run_axis3_prompt_pass(&client, &url, "functiongemma-270m", &tools, "auto").await;
        let required_prompts =
            run_axis3_prompt_pass(&client, &url, "functiongemma-270m", &tools, "required").await;
        let _ = shutdown_tx.send(());
        let _ = tokio::time::timeout(Duration::from_millis(250), server_task).await;

        let auto_passed = auto_prompts.iter().filter(|p| p.tool_matched).count();
        let req_passed = required_prompts.iter().filter(|p| p.tool_matched).count();
        assert_eq!(auto_passed, 7);
        assert_eq!(req_passed, 8);

        let mut report = BootstrapBenchReport {
            host_summary: "test-host".to_string(),
            host_backend: "cpu-simd".to_string(),
            axis1_hardware_status: AxisStatus::Pass,
            axis1_simulated: true,
            axis1_passed: 12,
            axis1_total: 12,
            hardware_matrix: Vec::new(),
            axis2_chaos_status: AxisStatus::Pass,
            axis2_passed: 16,
            axis2_total: 16,
            env_chaos: Vec::new(),
            axis3_functiongemma_status: AxisStatus::Pass,
            axis3_note: "tool routing auto 7/8, required 8/8".to_string(),
            tool_routing_passed: auto_passed,
            tool_routing_total: auto_prompts.len(),
            required_tool_routing_passed: req_passed,
            required_tool_routing_total: required_prompts.len(),
            zero_fabrication_passed: 8,
            scout_passed: 3,
            scout_total: 3,
            functiongemma_prompts: auto_prompts,
            required_functiongemma_prompts: required_prompts,
            scout_cases: Vec::new(),
            axis4_perf_status: AxisStatus::Skipped,
            axis4_note: "skipped".to_string(),
            perf_matrix: Vec::new(),
            metal_q4_kv_savings_ratio: None,
            cpu_q4_kv_savings_ratio: None,
            recommendations: Vec::new(),
            total_elapsed_ms: 10,
            zero_egress_verified: true,
            all_run_axes_passed: true,
        };
        report.recommendations = generate_bootstrap_recommendations(&report);
        assert!(
            report
                .recommendations
                .iter()
                .any(|r| r.contains("tool_choice=\"required\"")
                    && r.contains("7/8")
                    && r.contains("8/8")),
            "recommendations must highlight measured auto -> required uplift: {:?}",
            report.recommendations
        );

        let rendered = render_bootstrap_bench_report(&report);
        assert!(rendered.contains("tool routing auto 7/8 (87.5%), required 8/8 (100.0%)"));
        assert!(rendered.contains("[auto]"));
        assert!(rendered.contains("[required]"));

        // Verify serde round-trip preserves required_* fields.
        let json = serde_json::to_string(&report).expect("serialize");
        let parsed: BootstrapBenchReport = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed.required_tool_routing_passed, 8);
        assert_eq!(parsed.required_tool_routing_total, 8);
        assert_eq!(parsed.required_functiongemma_prompts.len(), 8);
    }

    #[tokio::test]
    async fn staged_finetuned_discovery_in_boot_dir_and_empty_boot_dir_skips_honestly() {
        let tmp = tempfile::tempdir().expect("tempdir");

        // Empty boot_dir skips honestly (no fallback to cwd/repo when boot_dir is explicit)
        let missing = inspect_cached_functiongemma_with_override(tmp.path(), None);
        assert!(missing.is_err());
        let empty_cfg = BootstrapBenchConfig {
            include_live_functiongemma: true,
            include_perf_matrix: true,
            boot_dir: tmp.path().to_path_buf(),
            model_path: None,
            kv_precision: None,
        };
        let empty_report = run_bootstrap_benchmark(empty_cfg).await;
        assert_eq!(empty_report.axis3_functiongemma_status, AxisStatus::Skipped);
        assert_eq!(empty_report.axis4_perf_status, AxisStatus::Skipped);

        // Staged fine-tuned GGUF inside boot_dir is discovered without requiring MODEL_SIZE_BYTES
        let staged = tmp.path().join(model::FINETUNED_BOOT_MODEL_FILENAMES[0]);
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes()); // version 3
        buf.extend_from_slice(&1u64.to_le_bytes()); // tensor_count = 1
        buf.extend_from_slice(&1u64.to_le_bytes()); // kv_count = 1
        let key = b"general.architecture";
        buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
        buf.extend_from_slice(key);
        buf.extend_from_slice(&8u32.to_le_bytes()); // GGUF_TYPE_STRING = 8
        let arch = b"gemma3";
        buf.extend_from_slice(&(arch.len() as u64).to_le_bytes());
        buf.extend_from_slice(arch);
        let tname = b"t.0";
        buf.extend_from_slice(&(tname.len() as u64).to_le_bytes());
        buf.extend_from_slice(tname);
        buf.extend_from_slice(&1u32.to_le_bytes()); // n_dims = 1
        buf.extend_from_slice(&1u64.to_le_bytes()); // dim[0] = 1
        buf.extend_from_slice(&0u32.to_le_bytes()); // GGML_TYPE_F32 = 0
        buf.extend_from_slice(&0u64.to_le_bytes()); // offset = 0
        let rem = buf.len() % 32;
        if rem != 0 {
            buf.resize(buf.len() + (32 - rem), 0);
        }
        buf.resize(buf.len() + 4, 0);
        std::fs::write(&staged, buf).unwrap();

        let found = inspect_cached_functiongemma_with_override(tmp.path(), None)
            .expect("staged fine-tuned GGUF in boot_dir should be discovered");
        assert_eq!(found, staged);
    }

    #[test]
    fn bootstrap_bench_config_for_host_discovery_and_cohort_id_filtering() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let boot_dir = tmp.path().join("boot");
        let repo_root = tmp.path().join("repo");
        let exe_dir = repo_root.join("target").join("debug");
        let outside_cwd = tmp.path().join("outside");
        std::fs::create_dir_all(&boot_dir).unwrap();
        std::fs::create_dir_all(&exe_dir).unwrap();
        std::fs::create_dir_all(&outside_cwd).unwrap();

        let staged = repo_root
            .join(model::FINETUNED_BOOT_MODEL_SUBDIR)
            .join(model::FINETUNED_BOOT_MODEL_FILENAMES[0]);
        std::fs::create_dir_all(staged.parent().expect("staged parent")).unwrap();
        let mut buf = Vec::new();
        buf.extend_from_slice(b"GGUF");
        buf.extend_from_slice(&3u32.to_le_bytes());
        buf.extend_from_slice(&1u64.to_le_bytes());
        buf.extend_from_slice(&1u64.to_le_bytes());
        let key = b"general.architecture";
        buf.extend_from_slice(&(key.len() as u64).to_le_bytes());
        buf.extend_from_slice(key);
        buf.extend_from_slice(&8u32.to_le_bytes());
        let arch = b"gemma3";
        buf.extend_from_slice(&(arch.len() as u64).to_le_bytes());
        buf.extend_from_slice(arch);
        let tname = b"t.0";
        buf.extend_from_slice(&(tname.len() as u64).to_le_bytes());
        buf.extend_from_slice(tname);
        buf.extend_from_slice(&1u32.to_le_bytes());
        buf.extend_from_slice(&1u64.to_le_bytes());
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&0u64.to_le_bytes());
        let rem = buf.len() % 32;
        if rem != 0 {
            buf.resize(buf.len() + (32 - rem), 0);
        }
        buf.resize(buf.len() + 4, 0);
        std::fs::write(&staged, buf).unwrap();

        // 1. Unset env + default boot_dir discovers staged GGUF via exe_dir ancestor even outside repo.
        let cfg_default = BootstrapBenchConfig::resolve_for_host_with(
            boot_dir.clone(),
            true,
            None,
            Some(&exe_dir),
            Some(&outside_cwd),
            None,
            false,
        );
        assert_eq!(cfg_default.model_path.as_deref(), Some(staged.as_path()));

        // 2. Cohort ID `lfm3-1.7b-gsq-1gb` is NOT treated as a direct GGUF file path.
        let cfg_lfm3 = BootstrapBenchConfig::resolve_for_host_with(
            boot_dir.clone(),
            true,
            Some("lfm3-1.7b-gsq-1gb"),
            Some(&exe_dir),
            Some(&outside_cwd),
            None,
            false,
        );
        assert_eq!(cfg_lfm3.model_path, None);

        // 3. Cohort ID `boot-assistant` is NOT treated as literal `PathBuf::from("boot-assistant")`
        //    and still resolves staged fine-tuned FunctionGemma.
        let cfg_boot_id = BootstrapBenchConfig::resolve_for_host_with(
            boot_dir.clone(),
            true,
            Some("boot-assistant"),
            Some(&exe_dir),
            Some(&outside_cwd),
            None,
            false,
        );
        assert_eq!(cfg_boot_id.model_path.as_deref(), Some(staged.as_path()));

        // 4. Relative `.gguf` override starting with `functiongemma` IS preserved as model_path.
        let cfg_rel_gguf = BootstrapBenchConfig::resolve_for_host_with(
            boot_dir.clone(),
            true,
            Some("functiongemma-270m-boot-sft-q8_0.gguf"),
            Some(&exe_dir),
            Some(&outside_cwd),
            None,
            false,
        );
        assert_eq!(
            cfg_rel_gguf.model_path.as_deref(),
            Some(Path::new("functiongemma-270m-boot-sft-q8_0.gguf"))
        );

        // 5. Overridden SELFWARE_BOOT_DIR (`boot_dir_is_default == false`) does NOT leak repo staged GGUF.
        let cfg_isolated = BootstrapBenchConfig::resolve_for_host_with(
            boot_dir,
            false,
            None,
            Some(&exe_dir),
            Some(&outside_cwd),
            None,
            true,
        );
        assert_eq!(cfg_isolated.model_path, None);
    }

    #[tokio::test]
    async fn p2_13_verify_offline_egress_canary_executes_refusal_probes_and_gates_axis2() {
        let mut chaos = run_axis2_env_chaos().await;
        assert!(
            !chaos.is_empty() && chaos.iter().all(|c| c.passed),
            "all Axis 2 chaos cases must pass before canary verification"
        );
        assert!(
            verify_offline_egress_canary(&chaos, true).await,
            "measured offline zero-egress canary must pass when Axis 2 passes"
        );
        assert!(
            !verify_offline_egress_canary(&chaos, false).await,
            "zero_egress_verified must be false when axis2_ok is false"
        );

        // Failing or unredacted chaos scenario must cause `verify_offline_egress_canary` to fail closed.
        chaos[0].secret_redacted = false;
        assert!(
            !verify_offline_egress_canary(&chaos, true).await,
            "unredacted Axis 2 scenario must fail zero_egress_verified"
        );
        chaos[0].secret_redacted = true;
        chaos[0].detail.push_str(" remote_egress");
        assert!(
            !verify_offline_egress_canary(&chaos, true).await,
            "remote_egress marker in Axis 2 detail must fail zero_egress_verified"
        );
    }

    #[test]
    fn axis3_http_422_preview_preserves_structured_error_code_and_message() {
        let body = r#"{"error":{"message":"tool_choice=\"required\" requested, but model emitted no valid tool call","type":"invalid_request_error","code":"tool_choice_unsatisfied"}}"#;
        let preview = format_axis3_http_error_preview(422, body);
        assert!(preview.starts_with("HTTP 422 (tool_choice_unsatisfied: "));
        assert!(preview.contains("no valid tool call"));

        assert_eq!(format_axis3_http_error_preview(422, ""), "HTTP 422");
        let raw = format_axis3_http_error_preview(502, "upstream gateway timeout");
        assert_eq!(raw, "HTTP 502 (upstream gateway timeout)");
    }
}
