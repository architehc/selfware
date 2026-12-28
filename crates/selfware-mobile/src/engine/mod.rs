//! Pure-Rust On-Device GGUF Inference Engine Subsystem for `selfware-mobile`.
//!
//! Compiles the unmodified pure-Rust inference kernels directly from the
//! repository root (`src/engine/`):
//! - GGUF v2/v3 preflight & zero-copy mmap loader (`gguf_preflight`, `gguf_loader`)
//! - Quantization & SIMD kernels (`quant_kernels`, `k_quants`, `iq_lowbit`)
//! - Paged 4-bit `RotatedQ4_0` KV cache & `ShortConv` state (`kv_cache`)
//! - Apple Metal Single-CB GPU backend + `MetalLifecycleGuard` (`gpu_metal`)
//! - Unified GPU/CPU compute executor (`compute_backend`)
//! - FunctionGemma 270M IT engine (`native_gemma3`)
//! - Gemma 4 E4B / MedGemma 2 engine (`native_gemma4`)
//! - LFM3-1.7B GSQ-RCO `IQ4_XS_RCO` engine (`native_lfm3`)
//! - Ternary-Bonsai-2.5-27B `PTQ1_0` engine (`native_bonsai`)
//! - Inkling-2-Mini GSQ-RCO `Q2_K_XL` looped MoE engine (`native_inkling2`, `moe_residency`)
//!
//! Paired with lean mobile-native companion modules (`hardware_probe`,
//! `native_server`, and mobile no-op `gpu_cuda` / `gpu_amd_mlir` shims) with
//! zero desktop server, `axum`, `tokio`, `sysinfo`, `libloading`, or
//! `parking_lot` dependencies.

use serde::{Deserialize, Serialize};

#[allow(missing_docs, dead_code, unused_imports, rustdoc::all, clippy::all)]
#[path = "../../../../src/engine/gguf_preflight.rs"]
pub mod gguf_preflight;

#[allow(missing_docs, dead_code, unused_imports, rustdoc::all, clippy::all)]
#[path = "../../../../src/engine/iq_lowbit.rs"]
pub mod iq_lowbit;

#[allow(missing_docs, dead_code, unused_imports, rustdoc::all, clippy::all)]
#[path = "../../../../src/engine/k_quants.rs"]
pub mod k_quants;

#[allow(missing_docs, dead_code, unused_imports, rustdoc::all, clippy::all)]
#[path = "../../../../src/engine/kv_cache.rs"]
pub mod kv_cache;

#[allow(missing_docs, dead_code, unused_imports, rustdoc::all, clippy::all)]
#[path = "../../../../src/engine/gpu_opencl.rs"]
pub mod gpu_opencl;

#[allow(missing_docs, dead_code, unused_imports, rustdoc::all, clippy::all)]
#[path = "../../../../src/engine/gpu_vulkan.rs"]
pub mod gpu_vulkan;

#[allow(missing_docs, dead_code, unused_imports, rustdoc::all, clippy::all)]
#[path = "../../../../src/engine/moe_residency.rs"]
pub mod moe_residency;

#[allow(missing_docs, dead_code, unused_imports, rustdoc::all, clippy::all)]
#[path = "../../../../src/engine/native_bonsai.rs"]
pub mod native_bonsai;

#[allow(missing_docs, dead_code, unused_imports, rustdoc::all, clippy::all)]
#[path = "../../../../src/engine/native_inkling2.rs"]
pub mod native_inkling2;

#[allow(missing_docs, dead_code, unused_imports, rustdoc::all, clippy::all)]
#[path = "../../../../src/engine/onnx_loader.rs"]
pub mod onnx_loader;

#[allow(missing_docs, dead_code, unused_imports, rustdoc::all, clippy::all)]
#[path = "../../../../src/engine/quant_repack.rs"]
pub mod quant_repack;

// Includes `gguf_loader`, `quant_kernels`, `gpu_metal`, `compute_backend`,
// `native_gemma3`, `native_gemma4`, and `native_lfm3` directly from unmodified
// root `src/engine/`.
include!(concat!(env!("OUT_DIR"), "/engine_mods.rs"));

pub mod gpu_amd_mlir;
pub mod gpu_cuda;
pub mod hardware_probe;
pub mod native_server;

/// Grammar mask module shim matching root `src/engine/functiongemma_grammar.rs`.
pub mod functiongemma_grammar {
    pub use super::native_server::FunctionGemmaCallGrammarMask;
}

#[cfg(test)]
pub(crate) mod test_tempfile;

pub use compute_backend::{ComputeBackendKind, ComputeDevicePreference, GpuComputeExecutor};
pub use gguf_loader::{GgufModelFile, GgufTokenizer};
pub use gguf_preflight::{inspect_gguf_file, GgmlType, GgufPreflight};
pub use gpu_metal::{
    is_gpu_backgrounded, pause_gpu_for_background, resume_gpu_from_background, MetalComputeBackend,
    MetalLifecycleGuard,
};
pub use gpu_opencl::{
    OpenClBuffer, OpenClComputeBackend, OpenClDeviceInfo, OpenClKernelKind, OpenClProbeStatus,
    OpenClVendorFamily, OpenClWeightRegion,
};
#[cfg(unix)]
pub use gpu_vulkan::{verify_vulkan_backend_cpu_parity, verify_vulkan_backend_cpu_parity_detailed};
pub use gpu_vulkan::{
    VulkanBuffer, VulkanComputeBackend, VulkanDeviceInfo, VulkanKernelKind, VulkanMatvecJob,
    VulkanMultiTokenJob, VulkanParityReport, VulkanProbeStatus, VulkanSingleCbOp,
    VulkanSingleCbPool, VulkanVendorFamily, VulkanWeightRegion,
};
pub use hardware_probe::{
    apply_resident_weights_credit_mb, assess_medgemma_e4b_capability_with_thermal_provenance,
    ios_available_memory_mb, medgemma_e4b_fits_budget, mobile_recommended_context_and_kv,
    probe_hardware, probe_medgemma_e4b_capability, GpuDevice, GpuVendor, HardwareProfile,
    MedGemmaE4bCapability, MedGemmaE4bResidencyTier, MobileThermalLevel,
    ResidentWeightsCreditGuard, MEDGEMMA_E4B_FULL_MIN_AVAILABLE_RAM_MB,
    MEDGEMMA_E4B_FULL_MIN_TOTAL_RAM_MB, MEDGEMMA_E4B_MIN_AVAILABLE_RAM_MB,
    MEDGEMMA_E4B_MIN_TOTAL_RAM_MB, MEDGEMMA_E4B_REJECT_TOTAL_RAM_CEILING_MB,
    MEDGEMMA_E4B_SAFETY_RESERVE_BYTES, RESIDENT_POST_LOAD_MIN_HEADROOM_MB,
};
pub use k_quants::{verify_sme2_hardware_parity, Sme2HardwareSelftest};
pub use kv_cache::{KvCacheStats, KvPrecision};
pub use moe_residency::{ExpertKey, MoeResidencyPlanner, ResidencyTelemetry};
pub use native_bonsai::{BonsaiConfig, NativeBonsaiEngine};
pub use native_gemma3::{Gemma3Config, NativeGemma3Engine, NativeGenOptions, NativeGenResult};
pub use native_gemma4::{
    Gemma4AudioInput, Gemma4Config, Gemma4Error, Gemma4GenerationOutput, Gemma4ImageInput,
    Gemma4MultimodalInput, NativeGemma4Engine, GEMMA4_AUDIO_MAX_DURATION_MS,
    GEMMA4_AUDIO_SAMPLE_RATE_HZ, GEMMA4_VALID_IMAGE_SOFT_TOKENS,
};
pub use native_inkling2::{Inkling2Config, NativeInkling2Engine};
pub use native_lfm3::{Lfm3Config, NativeLfm3Engine};
pub use native_server::{
    format_chat_prompt_for_arch, format_gemma4_chat_prompt, format_gemma4_chat_prompt_with_tools,
    generate_functiongemma_constrained_cancellable, reconcile_gemma3_prefix_cache,
    sample_functiongemma_logits_checked, FunctionGemmaCallGrammarMask, FunctionGemmaDecodeState,
    FunctionGemmaGrammarVocab, FunctionGemmaMaskGateDecision, FunctionGemmaPrefixCacheKey,
    FunctionGemmaRequestController, FunctionGemmaRequestEvent, FunctionGemmaRequestPhase,
    FunctionGemmaRequestSnapshot, FunctionGemmaSampleOutcome, FunctionGemmaStopReason,
    GrammarMaskError, NativeCausalModel, NativeChatMessage, NativeInferenceError,
    NativeStreamResult, NativeToolChoice, PrefixCacheDecision,
};
pub use onnx_loader::{
    convert_gemma3_onnx_to_gguf_bytes, convert_gemma3_onnx_to_gguf_bytes_with_embd_quant,
    ensure_gemma3_gguf_cache_from_onnx, ensure_gemma3_gguf_cache_from_onnx_with_embd_quant,
    parse_gemma3_config_json, parse_hf_tokenizer_json, parse_onnx_graph,
    repack_onnx_q4_block32_to_gguf_q4_0, OnnxEmbeddingQuant, OnnxGemma3Config, OnnxMatMulNBitsNode,
    OnnxTensorInfo, OnnxTokenizerTables, ParsedOnnxGraph,
};
pub use quant_kernels::{
    arm64_sme_svl_bytes, detect_cpu_isa, f16_to_f32, host_has_arm64_sme2, CpuIsa,
};

/// Honest classification of the active local inference engine (`AGENTS.md` Rule 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EngineKind {
    /// Native in-process pure-Rust neural execution.
    InProcessRust,
    /// No local neural weights are loaded (standby).
    StandbyNoServer,
    /// Deterministic rule-based offline fallback (ZERO neural inference).
    StubHarness,
}

impl EngineKind {
    /// Return canonical kebab-case engine kind label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InProcessRust => "in-process-rust",
            Self::StandbyNoServer => "standby-no-server",
            Self::StubHarness => "stub-harness-non-neural",
        }
    }

    /// Returns `true` only when real neural weights are actively executing.
    pub const fn is_neural(self) -> bool {
        matches!(self, Self::InProcessRust)
    }
}
