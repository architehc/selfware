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
//! - LFM3-1.7B GSQ-RCO `IQ4_XS_RCO` engine (`native_lfm3`)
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
#[path = "../../../../src/engine/gpu_vulkan.rs"]
pub mod gpu_vulkan;

// Includes `gguf_loader`, `quant_kernels`, `gpu_metal`, `compute_backend`,
// `native_gemma3`, and `native_lfm3` directly from unmodified root `src/engine/`.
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
pub use gpu_vulkan::{
    VulkanComputeBackend, VulkanDeviceInfo, VulkanKernelKind, VulkanProbeStatus, VulkanVendorFamily,
};
pub use hardware_probe::{
    ios_available_memory_mb, mobile_recommended_context_and_kv, probe_hardware, HardwareProfile,
    MobileThermalLevel,
};
pub use kv_cache::{KvCacheStats, KvPrecision};
pub use native_gemma3::{Gemma3Config, NativeGemma3Engine, NativeGenOptions, NativeGenResult};
pub use native_lfm3::{Lfm3Config, NativeLfm3Engine};
pub use native_server::{
    format_chat_prompt_for_arch, GrammarMaskError, NativeCausalModel, NativeChatMessage,
    NativeInferenceError, NativeStreamResult,
};
pub use quant_kernels::{detect_cpu_isa, f16_to_f32, CpuIsa};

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
