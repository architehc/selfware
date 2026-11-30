//! Multi-backend local inference engine subsystem for Selfware (ARM64, x86_64,
//! Apple Silicon Metal, NVIDIA CUDA, AMD ROCm/HIP, and Vulkan).
//!
//! Architecture:
//! - [`gguf_preflight`]: Zero-dependency constant-memory GGUF v3 header parser
//!   and formula-measured RAM/VRAM budget calculator (`AGENTS.md` Rule 4).
//! - [`quant_kernels`]: Pure-Rust Strata-inspired runtime-dispatched SIMD CPU
//!   quantization kernels (`PTQ1_0`, `Q2_0`, `Q8_0`, `Q4_0`), normalized
//!   Sylvester Walsh-Hadamard transforms (`prism.hadamard`), and FWHT-rotated
//!   `Q4_0` KV-cache compression.
//! - [`moe_residency`]: Strata-inspired 3-tier MoE expert residency planner
//!   (`GPU VRAM` / `Host RAM` / `NVMe mmap`) with EMA heat scoring.
//! - [`hardware_probe`]: Unified cross-vendor hardware capability detector and
//!   deterministic multi-infrastructure simulation (`SELFWARE_SIMULATE_HARDWARE_JSON`).
//! - [`runtime_catalog`]: SHA-256-verified component pack catalog (`llama.cpp`
//!   `b12859`, `PrismML-Eng/llama.cpp`, MIT `strata-inkling`), cohort execution
//!   planner, live `/health` inspector, and native Rust Strata `--serve` IPC codec.
//! - [`strata_client`]: Pure-Rust async `strata-inkling --serve` IPC client
//!   ([`StrataServeClient`] and [`StrataIpcTransport`]) with sanitized GPU env
//!   and Unix process-group lifecycle guards.

pub mod gguf_preflight;
pub mod hardware_probe;
pub mod moe_residency;
pub mod quant_kernels;
pub mod runtime_catalog;
pub mod strata_client;

use serde::{Deserialize, Serialize};

pub use gguf_preflight::{
    encode_synthetic_gguf_v3, inspect_gguf_file, inspect_gguf_reader, GgmlType, GgufPreflight,
    KvCacheDtype, MeasuredMemoryBudget, PrismHadamardSpec, QuantHistogramEntry, SyntheticGgufSpec,
};
pub use hardware_probe::{
    clamp_memory_to_cgroup, has_hardware_vulkan_icd_files, is_m5_metal_quirk_target,
    parse_amd_kfd_node, probe_hardware, AcceleratorBackend, GpuDevice, GpuVendor, HardwareProfile,
};
pub use moe_residency::{
    ExpertKey, MoeResidencyPlanner, ResidencyMove, ResidencyTelemetry, ResidencyTier,
};
pub use quant_kernels::{
    apply_prism_hadamard_activation, bf16_to_f32, dequantize_kv_rotated_q4_0,
    dequantize_ptq1_0_block, dequantize_q2_0_block, dequantize_q4_0_block, dequantize_q8_0_block,
    detect_cpu_isa, dot_f32_slice, f16_to_f32, f32_to_bf16, f32_to_f16, fwht_normalized_inplace,
    pack_ptq1_0_block, pack_q2_0_block, permute_gdn_v_tiled_to_grouped, quantize_kv_rotated_q4_0,
    quantize_q4_0_block, quantize_q8_0_block, resolve_cpu_isa, vec_dot_ptq1_0_f32,
    vec_dot_q2_0_f32, vec_dot_q8_0_f32, CpuIsa,
};
pub use runtime_catalog::{
    encode_strata_gen_command, ensure_runtime_pack, inspect_llama_binary_build,
    parse_llama_version_build_number, parse_strata_ipc_line, plan_cohort_execution,
    probe_local_engine_port, probe_local_engine_status, select_runtime_pack,
    select_runtime_pack_with_vulkan, EngineExecutionPlan, LivePortHealth, RuntimeFamily,
    RuntimePackSpec, StrataIpcEvent, StrataIpcGenRequest, RUNTIME_PACKS,
};
pub use strata_client::{
    StrataGenOutput, StrataIpcTransport, StrataReadyBanner, StrataServeClient,
    DEFAULT_STRATA_GEN_TIMEOUT, DEFAULT_STRATA_READY_TIMEOUT, DEFAULT_STRATA_SHUTDOWN_GRACE,
};

/// Honest classification of the active local inference engine (`AGENTS.md` Rule 3).
/// Idle standby (`StandbyNoServer`) and the deterministic offline fallback
/// (`StubHarness`) are never labeled as neural inference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineKind {
    /// Native in-process Rust execution (Phase 2).
    InProcessRust,
    /// Managed upstream `llama-server` (`b12859+`).
    ManagedLlamaUpstream,
    /// Managed `PrismML-Eng/llama.cpp` (`PTQ1_0` ID `143` support).
    ManagedLlamaPrism,
    /// Managed MIT `strata-inkling --serve` IPC worker.
    ManagedStrataInkling,
    /// Remote OpenAI-compatible HTTP endpoint.
    RemoteOpenAi,
    /// No local inference server is currently listening (idle / standby).
    StandbyNoServer,
    /// Deterministic rule-based offline fallback (ZERO neural inference).
    StubHarness,
}

impl EngineKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::InProcessRust => "in-process-rust",
            Self::ManagedLlamaUpstream => "managed-llama-upstream",
            Self::ManagedLlamaPrism => "managed-llama-prism",
            Self::ManagedStrataInkling => "managed-strata-inkling",
            Self::RemoteOpenAi => "remote-openai",
            Self::StandbyNoServer => "standby-no-server",
            Self::StubHarness => "stub-harness-non-neural",
        }
    }

    /// True only when real neural weights are actively being served.
    pub fn is_neural(self) -> bool {
        !matches!(self, Self::StubHarness | Self::StandbyNoServer)
    }
}

/// Structured, honest status report for the currently active local engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineStatusReport {
    pub kind: EngineKind,
    pub neural_inference: bool,
    pub backend: AcceleratorBackend,
    pub endpoint: Option<String>,
    pub model_id: Option<String>,
    pub detail: String,
}

#[cfg(test)]
#[path = "../../tests/unit/engine/engine_test.rs"]
mod tests;
