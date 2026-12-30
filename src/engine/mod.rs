//! Multi-backend local inference engine subsystem for Selfware (ARM64, x86_64,
//! Apple Silicon Metal, NVIDIA CUDA, AMD ROCm/HIP, and Vulkan).
//!
//! Architecture:
//! - [`compute_backend`]: Strata-inspired unified pure-Rust compute backend
//!   trait, hardware-agnostic `KernelIrOp`, and honest accelerator probing.
//! - [`gpu_metal`]: Zero-dependency pure-Rust Apple Metal GPU compute backend
//!   with zero-copy UMA weight mapping and runtime-compiled MSL shaders across
//!   all 22 GGML formats.
//! - [`gpu_cuda`]: Zero-build-SDK pure-Rust NVIDIA CUDA driver loader, PTX 7.8
//!   code generator (`dp4a` + warp shuffles), and NVRTC runtime JIT.
//! - [`gpu_amd_mlir`]: Zero-build-SDK pure-Rust AMD MLIR (`gpu`/`amdgpu`/`rocdl`)
//!   and AMDGCN LLVM IR emitter plus dynamic ROCm HIP / HIPRTC runtime.
//! - [`gguf_preflight`]: Zero-dependency constant-memory GGUF v3 header parser
//!   and formula-measured RAM/VRAM budget calculator (`AGENTS.md` Rule 4).
//! - [`gguf_loader`]: Zero-copy memory-mapped GGUF v2/v3 tensor loader and
//!   embedded SentencePiece tokenizer (special-token splitting + BPE/score
//!   merging + `<0xXX>` byte fallback).
//! - [`k_quants`]: Bit-exact pure-Rust K-quant (`Q2_K`–`Q6_K`), IQ-quant
//!   (`IQ4_NL`, `IQ4_XS`, `IQ3_S`), split-SOA `Q8_0` quantized-activation
//!   integer SIMD dot products (`sdot`/AVX2), fast `PTQ1_0` SIMD kernels, and
//!   zero-dependency parallel `std::thread::scope` matvec.
//! - [`iq_lowbit`]: Bit-exact pure-Rust 1–3 bit lattice quantization kernels
//!   (`IQ2_XXS`, `IQ2_XS`, `IQ2_S`, `IQ3_XXS`, `IQ1_S`, `IQ1_M`) with
//!   compile-time codebooks and NEON/AVX2 fused dot products for Tier 4
//!   `Inkling-2-Mini` MoE weights.
//! - [`kv_cache`]: Lazy paged, quantized (`F32`/`F16`/`Q8_0`/`RotatedQ4_0`)
//!   KV cache with true fixed-cap SWA ring buffers, `ShortConv` and
//!   `GatedDeltaNet` recurrent state slots, and low-RAM adaptive sizing.
//! - [`native_gemma3`]: Pure-Rust in-process Gemma 3 neural inference engine
//!   ([`NativeGemma3Engine`], [`EngineKind::InProcessRust`]) with NeoX RoPE,
//!   5:1 sliding-window + global GQA attention, GEGLU FFN, and tied logits.
//! - [`native_gemma4`]: Pure-Rust in-process Gemma 4 E4B / MedGemma 2 neural
//!   inference engine ([`NativeGemma4Engine`]) with Per-Layer Embeddings (PLE),
//!   heterogeneous local/global head dims (`256`/`512`), `p-RoPE` (`p=0.25`),
//!   `attention_k_eq_v`, `num_kv_shared_layers`, multimodal validation, and
//!   ephemeral session zeroization.
//! - [`native_lfm3`]: Pure-Rust in-process Tier 2 LFM3-1.7B neural inference
//!   engine ([`NativeLfm3Engine`]) combining causal `ShortConv`, SWA, gated
//!   GQA, partial RoPE, and paged quantized KV cache (`<1.0 GiB` RSS at 256K).
//! - [`native_llama`]: Pure-Rust in-process standard transformer GGUF engine
//!   ([`NativeLlamaEngine`]) supporting `llama`, `qwen2`, `qwen3`, and
//!   `mistral` (interleaved & NeoX RoPE, Qwen2 QKV biases, Qwen3 QK-norm &
//!   custom `key_length`, Mistral SWA, SwiGLU FFN, GPU offload, and 4-bit
//!   `RotatedQ4_0` KV FlashAttention-2).
//! - [`native_bonsai`]: Pure-Rust in-process Tier 3 Ternary-Bonsai-2.5-27B
//!   neural inference engine ([`NativeBonsaiEngine`]) with 48 Gated DeltaNet
//!   layers, 16 gated full-attention layers, `PTQ1_0` SIMD kernels, and Prism
//!   Hadamard transforms (`5.56 GiB` peak RSS, `<8 GiB`).
//! - [`native_inkling2`]: Pure-Rust in-process Tier 4 Inkling-2-Mini
//!   (`inkling2_loop`) neural inference engine ([`NativeInkling2Engine`]) with
//!   24->48 looped layers, Attention Residuals, 4-stream `ShortConv`, zero-copy
//!   128E/8A sparse MoE (`iq_lowbit`), and bounded SWA KV cache.
//! - [`native_server`]: Zero-external-binary in-process OpenAI HTTP server
//!   (`GET /health`, `GET /v1/models`, `POST /v1/chat/completions` with SSE
//!   streaming and tool-call extraction) backed by [`NativeCausalModel`].
//! - [`quant_kernels`]: Pure-Rust Strata-inspired runtime-dispatched SIMD CPU
//!   quantization kernels (`PTQ1_0`, `Q2_0`, `Q4_0`, `Q6_K`, `Q8_0`),
//!   normalized Sylvester Walsh-Hadamard transforms (`prism.hadamard`), and
//!   FWHT-rotated `Q4_0` KV-cache compression.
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

pub mod compute_backend;
pub mod gguf_loader;
pub mod gguf_preflight;
pub mod gpu_amd_mlir;
pub mod gpu_cuda;
pub mod gpu_metal;
pub mod gpu_opencl;
pub mod gpu_vulkan;
pub mod hardware_probe;
pub mod iq_lowbit;
pub mod k_quants;
pub mod kv_cache;
pub mod lora;
pub mod moe_residency;
pub mod native_bonsai;
pub mod native_gemma3;
pub mod native_gemma4;
pub mod native_inkling2;
pub mod native_lfm3;
pub mod native_llama;
pub mod native_server;
pub mod onnx_loader;
pub mod parity_matrix;
pub mod quant_kernels;
pub mod quant_repack;
pub mod runtime_catalog;
pub mod strata_client;

use serde::{Deserialize, Serialize};

pub use compute_backend::{
    device_kernel_capabilities_for_report, probe_all_compute_backends, probe_cpu_simd_backend,
    probe_device_kernel_capabilities, select_best_backend,
    select_best_backend_with_opt_in_fallback, AmdWeightBacking, BackendAvailability,
    ComputeBackendKind, ComputeBackendReport, ComputeDevicePreference, DeviceKernelCapabilities,
    GpuComputeExecutor, GpuMatvecJob, KernelIrOp,
};
pub use gguf_loader::{
    align_up, parse_byte_token, GgufArray, GgufModelFile, GgufTensorInfo, GgufTokenizer, GgufValue,
    DEFAULT_GGUF_ALIGNMENT, TOKEN_TYPE_BYTE, TOKEN_TYPE_CONTROL, TOKEN_TYPE_NORMAL,
    TOKEN_TYPE_UNKNOWN, TOKEN_TYPE_UNUSED, TOKEN_TYPE_USER_DEFINED,
};
pub use gguf_preflight::{
    encode_synthetic_gguf_v3, inspect_gguf_file, inspect_gguf_reader, GgmlType, GgufPreflight,
    KvCacheDtype, MeasuredMemoryBudget, PrismHadamardSpec, QuantHistogramEntry, SyntheticGgufSpec,
};
pub use gpu_amd_mlir::{
    AmdCompilePath, AmdDeviceInfo, AmdGpuArch, AmdKernelCompiler, AmdMlirComputeBackend,
    AmdMlirProbeStatus, StrixHaloUmaPlan,
};
pub use gpu_cuda::{CudaComputeBackend, CudaDeviceInfo, CudaKernelCompileMode, CudaProbeStatus};
pub use gpu_metal::{
    MetalBatchEncoder, MetalBuffer, MetalComputeBackend, MetalDeviceInfo, MetalMatvecJob, MetalPod,
    MetalWeightRegion,
};
#[cfg(unix)]
pub use gpu_vulkan::{verify_vulkan_backend_cpu_parity, verify_vulkan_backend_cpu_parity_detailed};
pub use gpu_vulkan::{
    VulkanBuffer, VulkanComputeBackend, VulkanDeviceInfo, VulkanDispatchBoundsError,
    VulkanKernelKind, VulkanMatvecJob, VulkanMultiTokenJob, VulkanParityReport, VulkanProbeStatus,
    VulkanSingleCbOp, VulkanSingleCbPool, VulkanVendorFamily, VulkanWeightRegion,
};
pub use hardware_probe::{
    clamp_memory_to_cgroup, has_hardware_vulkan_icd_files, is_m5_metal_quirk_target,
    parse_amd_kfd_node, probe_hardware, read_simulated_hardware_json_arg, AcceleratorBackend,
    GpuDevice, GpuVendor, HardwareProfile,
};
pub use iq_lowbit::{
    dequantize_iq1_m_block, dequantize_iq1_s_block, dequantize_iq2_s_block,
    dequantize_iq2_xs_block, dequantize_iq2_xxs_block, dequantize_iq3_xxs_block,
    dequantize_iq_lowbit_row, iq_lowbit_row_byte_size, is_iq_lowbit, vec_dot_iq1_m_f32,
    vec_dot_iq1_s_f32, vec_dot_iq2_s_f32, vec_dot_iq2_xs_f32, vec_dot_iq2_xxs_f32,
    vec_dot_iq3_xxs_f32, vec_dot_iq_lowbit_row_f32,
};
pub use k_quants::{
    dequantize_iq3_s_block, dequantize_iq4_nl_block, dequantize_iq4_xs_block,
    dequantize_q2_k_block, dequantize_q3_k_block, dequantize_q4_k_block, dequantize_q5_k_block,
    dequantize_row, matvec_batch_q8_0, matvec_parallel, row_byte_size, uses_q8_0_activation,
    vec_dot_iq3_s_f32, vec_dot_iq4_nl_f32, vec_dot_iq4_nl_q8_0, vec_dot_iq4_xs_f32,
    vec_dot_iq4_xs_q8_0, vec_dot_ptq1_0_f32_fast, vec_dot_q2_k_f32, vec_dot_q3_k_f32,
    vec_dot_q4_0_q8_0, vec_dot_q4_k_f32, vec_dot_q4_k_q8_0, vec_dot_q5_k_f32, vec_dot_q5_k_q8_0,
    vec_dot_q6_k_q8_0, vec_dot_q8_0_q8_0, vec_dot_row_q8_0, Q8_0Activation,
};
pub use k_quants::{verify_sme2_hardware_parity, Sme2HardwareSelftest};
pub use kv_cache::{
    checkpoint_bytes, measure_kv_bytes, measure_recurrent_state_bytes, recommend_kv_precision,
    resolve_auto_kv_plan, resolve_compressed_auto_kv_plan_with_provenance,
    resolve_explicit_kv_context_with_provenance, AutoKvSelection, GatedDeltaNetState, KvCache,
    KvCacheBudgetPlan, KvCacheStats, KvLayerSpec, KvPage, KvPrecision, KvPrefixCheckpoint,
    LayerCacheKind, PagedKvLayer, ShortConvState, BYTES_GSQ_Q4, BYTES_GSQ_Q4_SALIENT,
    DEFAULT_KV_PAGE_TOKENS, QK_GSQ_Q4,
};
pub use lora::{
    discover_lora_adapters_in_dir, parse_lora_adapter_cli_spec, validate_lora_adapter_id,
    Gemma3LayerLora, Gemma3LoraAdapter, Gemma3LoraGeometry, LoraAdapterSummary, LoraLinearPair,
};
pub use moe_residency::{
    ExpertKey, MoeResidencyPlanner, ResidencyMove, ResidencyTelemetry, ResidencyTier,
};
pub use native_bonsai::{BonsaiConfig, NativeBonsaiEngine};
pub use native_gemma3::{Gemma3Config, NativeGemma3Engine, NativeGenOptions, NativeGenResult};
pub use native_gemma4::{
    Gemma4AudioInput, Gemma4Config, Gemma4Error, Gemma4GenerationOutput, Gemma4ImageInput,
    Gemma4MultimodalInput, NativeGemma4Engine, GEMMA4_AUDIO_MAX_DURATION_MS,
    GEMMA4_AUDIO_SAMPLE_RATE_HZ, GEMMA4_VALID_IMAGE_SOFT_TOKENS,
};
pub use native_inkling2::{
    format_inkling2_chat_prompt, format_inkling2_chat_prompt_with_effort, Inkling2Config,
    NativeInkling2Engine,
};
pub use native_lfm3::{Lfm3Config, NativeLfm3Engine};
pub use native_llama::{LlamaConfig, LlamaRopeStyle, NativeLlamaEngine};
pub use native_server::{
    format_chat_prompt_for_arch, separate_reasoning_and_content, spawn_native_openai_server,
    spawn_native_openai_server_with_config, EngineInferenceError, GrammarMaskError,
    NativeCancellationToken, NativeCausalModel, NativeChatMessage, NativeInferenceError,
    NativeServerConfig, NativeServerHandle, NativeServerShutdownOutcome, NativeStreamResult,
    PrefixCacheShape, PrefixCacheTelemetry, DEFAULT_PREFIX_CACHE_IDLE_SECS, NATIVE_ENGINE_LABEL,
    NATIVE_QUEUE_CAPACITY,
};
pub use onnx_loader::{
    convert_gemma3_onnx_to_gguf_bytes, convert_gemma3_onnx_to_gguf_bytes_with_embd_quant,
    ensure_gemma3_gguf_cache_from_onnx, ensure_gemma3_gguf_cache_from_onnx_with_embd_quant,
    parse_gemma3_config_json, parse_hf_tokenizer_json, parse_onnx_graph,
    repack_onnx_q4_block32_to_gguf_q4_0, OnnxEmbeddingQuant, OnnxGemma3Config, OnnxMatMulNBitsNode,
    OnnxTensorInfo, OnnxTokenizerTables, ParsedOnnxGraph,
};
pub use parity_matrix::{
    bind_prompt_utf8, bind_prompt_utf8_bytes, build_backend_parity_matrix_from_probes,
    build_host_backend_parity_matrix, detect_degenerate_repetition_collapse, is_valid_sha256_hex,
    sha256_file_hex, sha256_hex, validate_generation_output, BackendParityLane,
    BackendParityMatrixReport, BackendParityReceipt, BackendParityReceiptInput,
    GenerationOutputSample, GenerationOutputToolCall, GenerationValidityError,
    HardwareVerificationStatus, ParityDecodingParams, PrefixCacheState, PromptEncodingError,
    DEFAULT_PARITY_SMOKE_PROMPT, DEFAULT_PARITY_TOOL_SCHEMA_JSON, DEFAULT_TOKENIZER_TEMPLATE_SPEC,
    KNOWN_CUDA_DECODE_CORRUPTION_MARKER,
};
pub use quant_kernels::{
    apply_prism_hadamard_activation, arm64_sme_svl_bytes, bf16_to_f32, dequantize_kv_rotated_q4_0,
    dequantize_ptq1_0_block, dequantize_q2_0_block, dequantize_q4_0_block, dequantize_q6_k_block,
    dequantize_q8_0_block, dequantize_row_f32, detect_cpu_isa, dot_f32_slice, f16_to_f32,
    f32_to_bf16, f32_to_f16, fwht_normalized_inplace, host_has_arm64_sme2, pack_ptq1_0_block,
    pack_q2_0_block, permute_gdn_v_tiled_to_grouped, quantize_kv_rotated_q4_0, quantize_q4_0_block,
    quantize_q8_0_block, resolve_cpu_isa, vec_dot_ptq1_0_f32, vec_dot_q2_0_f32, vec_dot_q4_0_f32,
    vec_dot_q6_k_f32, vec_dot_q8_0_f32, vec_dot_row_f32, CpuIsa, BYTES_Q6_K, QK_Q6_K,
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
    #[serde(default)]
    pub backend_measured: bool,
    #[serde(default)]
    pub live_backend: Option<AcceleratorBackend>,
    pub endpoint: Option<String>,
    pub model_id: Option<String>,
    pub detail: String,
}

#[cfg(test)]
#[path = "../../tests/unit/engine/engine_test.rs"]
mod tests;
