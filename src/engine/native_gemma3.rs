//! Pure-Rust in-process Gemma 3 neural inference engine
//! (`EngineKind::InProcessRust`).
//!
//! Implements the exact `llama.cpp` `llm_build_gemma3` forward pass directly
//! over a zero-copy memory-mapped GGUF v2/v3 file with zero external ML
//! libraries and zero new Cargo dependencies:
//! - Embedding lookup scaled by `sqrt(n_embd)`
//! - RMSNorm (`attn_norm`, `attn_q_norm`, `attn_k_norm`, `post_attention_norm`,
//!   `ffn_norm`, `post_ffw_norm`, `output_norm`) with GGUF's baked-in `+1.0` weights
//! - NeoX half-split RoPE (`GGML_ROPE_TYPE_NEOX`) with dual theta bases
//!   (`1_000_000.0` global layers, `10_000.0` local SWA layers)
//! - 5:1 local sliding-window attention + periodic global full causal attention
//!   with Grouped-Query Attention (GQA) backed by lazily paged, quantized
//!   [`KvCache`] (`F32`, `F16`, `Q8_0`, `RotatedQ4_0`)
//! - GEGLU FFN (`gelu_tanh(gate) * up`) and tied output projection
//! - Persistent `std::thread` matvec worker pool + pre-quantized
//!   [`Q8_0Activation`] runtime-dispatched SIMD integer dot-product kernels
//!   (ARM64 NEON `sdot`, x86_64 AVX2 `_mm256_maddubs_epi16`, and exact scalar
//!   fallback) across `Q8_0`, `Q6_K`, `Q5_K`, `Q4_K`, `Q4_0`, `Q3_K`, `Q2_K`,
//!   `Q2_0`, `IQ4_XS`, `IQ4_NL`, `IQ3_S`, `PTQ1_0`, `F32`, `F16`, and `BF16`.

use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::compute_backend::{
    metal_single_cb_state_budget_bytes, AmdWeightBacking, ComputeBackendKind,
    ComputeDevicePreference, GpuComputeExecutor, GpuMatvecJob,
};
#[cfg(test)]
use super::gguf_loader::sample_logits_with_scratch;
use super::gguf_loader::{
    is_non_finite_logits_halt, GgufModelFile, GgufTokenizer, IncrementalTokenState, RopeTableCache,
    SamplingScratch, SplitMix64, DEFAULT_ROPE_CACHE_MAX_POS,
};
use super::gguf_preflight::GgmlType;
use super::gpu_metal::{MetalBatchEncoder, MetalBuffer, MetalComputeBackend, MetalWeightRegion};
use super::gpu_opencl::{
    OpenClBuffer, OpenClComputeBackend, OpenClKernelKind, OpenClProbeStatus, OpenClWeightRegion,
};
use super::gpu_vulkan::{
    VulkanBuffer, VulkanComputeBackend, VulkanKernelKind, VulkanSingleCbOp, VulkanSingleCbPool,
    VulkanWeightRegion,
};
use super::hardware_probe::probe_hardware;
use super::k_quants::{
    dequantize_row, hint_batch_pool_park, matvec_batch_q8_0_with_acts,
    matvec_indexed_rows_q8_0_argmax, matvec_rows_q8_0, matvec_rows_q8_0_argmax,
    uses_q8_0_activation, Q8_0Activation,
};
use super::kv_cache::{
    measured_available_ram_mb_for_auto_kv, resolve_compressed_auto_kv_plan_with_provenance,
    resolve_explicit_kv_context_with_provenance, KvCache, KvCacheStats, KvLayerSpec, KvPrecision,
    KvPrefixCheckpoint, DEFAULT_FALLBACK_KV_PRECISION, DEFAULT_KV_PAGE_TOKENS,
};
use super::lora::{Gemma3LoraAdapter, Gemma3LoraGeometry, LoraAdapterSummary, LoraLinearPair};
use super::native_server::{
    format_chat_prompt_for_arch, tokenizer_has_functiongemma_special_tokens,
    FunctionGemmaCallGrammarMask, FunctionGemmaGrammarVocab, NativeCausalModel, NativeChatMessage,
    NativeStreamResult,
};
#[allow(unused_imports)]
use super::quant_kernels::{
    current_android_tid, current_mobile_thermal_level, detect_cpu_isa, geglu_tanh_mul_inplace,
    rms_norm_inplace, rms_norm_into, vec_add_inplace, CpuIsa, MobilePcorePinGuard,
    MobilePerfHintSession,
};
use super::EngineKind;

type GemmaLogitMaskFn<'a> = &'a mut dyn FnMut(&mut [f32], Option<u32>);

/// Architectural hyperparameters parsed from a Gemma 3 GGUF header.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Gemma3Config {
    pub architecture: String,
    pub model_name: Option<String>,
    pub n_layers: usize,
    pub n_embd: usize,
    pub n_ff: usize,
    pub n_head: usize,
    pub n_head_kv: usize,
    pub head_dim_k: usize,
    pub head_dim_v: usize,
    pub sliding_window: usize,
    pub sliding_window_pattern: usize,
    pub rope_dim: usize,
    pub rope_freq_base_global: f32,
    pub rope_freq_base_local: f32,
    pub rope_scaling_factor: f32,
    pub rms_eps: f32,
    pub query_pre_attn_scalar: f32,
    pub attn_logit_softcapping: f32,
    pub final_logit_softcapping: f32,
    pub context_length_train: Option<usize>,
    pub max_context: usize,
    pub vocab_size: usize,
}

impl Gemma3Config {
    /// Whether layer `layer_idx` (`0..n_layers`) uses global full causal
    /// attention (`true`) or local sliding-window attention (`false`).
    #[inline]
    pub fn is_global_layer(&self, layer_idx: usize) -> bool {
        (layer_idx + 1).is_multiple_of(self.sliding_window_pattern)
    }

    fn from_gguf(gguf: &GgufModelFile, requested_max_context: usize) -> Result<Self> {
        let arch = gguf
            .kv_str("general.architecture")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `general.architecture`"))?
            .to_string();
        ensure!(
            arch.eq_ignore_ascii_case("gemma3"),
            "NativeGemma3Engine only supports `gemma3` architecture, got `{arch}`"
        );

        let n_layers = gguf
            .kv_u32("gemma3.block_count")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `gemma3.block_count`"))?
            as usize;
        let n_embd = gguf
            .kv_u32("gemma3.embedding_length")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `gemma3.embedding_length`"))?
            as usize;
        let n_ff = gguf
            .kv_u32("gemma3.feed_forward_length")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `gemma3.feed_forward_length`"))?
            as usize;
        let n_head = gguf
            .kv_u32("gemma3.attention.head_count")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `gemma3.attention.head_count`"))?
            as usize;
        let n_head_kv = gguf
            .kv_u32("gemma3.attention.head_count_kv")
            .unwrap_or(n_head as u32) as usize;

        ensure!(n_layers > 0, "gemma3.block_count must be > 0");
        ensure!(n_embd > 0, "gemma3.embedding_length must be > 0");
        ensure!(n_ff > 0, "gemma3.feed_forward_length must be > 0");
        ensure!(n_head > 0, "gemma3.attention.head_count must be > 0");
        ensure!(
            n_head_kv > 0 && n_head.is_multiple_of(n_head_kv),
            "gemma3 head_count ({n_head}) must be a positive multiple of head_count_kv ({n_head_kv})"
        );

        let head_dim_k = gguf
            .kv_u32("gemma3.attention.key_length")
            .map(|v| v as usize)
            .unwrap_or(n_embd / n_head);
        let head_dim_v = gguf
            .kv_u32("gemma3.attention.value_length")
            .map(|v| v as usize)
            .unwrap_or(head_dim_k);
        ensure!(
            head_dim_k > 0 && head_dim_k.is_multiple_of(2),
            "gemma3 key_length ({head_dim_k}) must be a positive even integer"
        );
        ensure!(head_dim_v > 0, "gemma3 value_length must be > 0");

        let rope_dim = gguf
            .kv_u32("gemma3.rope.dimension_count")
            .map(|v| v as usize)
            .unwrap_or(head_dim_k);
        ensure!(
            rope_dim > 0 && rope_dim.is_multiple_of(2) && rope_dim <= head_dim_k,
            "gemma3 rope_dim ({rope_dim}) must be positive, even, and <= head_dim_k ({head_dim_k})"
        );

        let sliding_window = gguf
            .kv_u32("gemma3.attention.sliding_window")
            .map(|v| v as usize)
            .unwrap_or(512);
        ensure!(sliding_window > 0, "gemma3 sliding_window must be > 0");

        let sliding_window_pattern = gguf
            .kv_u32("gemma3.attention.sliding_window_pattern")
            .map(|v| v as usize)
            .unwrap_or(6);
        ensure!(
            sliding_window_pattern > 0,
            "gemma3 sliding_window_pattern must be > 0"
        );

        let rope_freq_base_global = gguf.kv_f32("gemma3.rope.freq_base").unwrap_or(1_000_000.0);
        let rope_freq_base_local = gguf.kv_f32("gemma3.rope.freq_base_swa").unwrap_or(10_000.0);
        let rope_scaling_factor = if gguf.kv_str("gemma3.rope.scaling.type") == Some("linear") {
            gguf.kv_f32("gemma3.rope.scaling.factor")
                .filter(|&f| f.is_finite() && f > 0.0)
                .unwrap_or(1.0)
        } else {
            1.0
        };

        let rms_eps = gguf
            .kv_f32("gemma3.attention.layer_norm_rms_epsilon")
            .unwrap_or(1e-6);
        let query_pre_attn_scalar = gguf
            .kv_f32("gemma3.attention.query_pre_attn_scalar")
            .filter(|&v| v.is_finite() && v > 0.0)
            .unwrap_or(head_dim_k as f32);
        let attn_logit_softcapping = gguf
            .kv_f32("gemma3.attn_logit_softcapping")
            .filter(|&v| v.is_finite() && v > 0.0)
            .unwrap_or(0.0);
        let final_logit_softcapping = gguf
            .kv_f32("gemma3.final_logit_softcapping")
            .filter(|&v| v.is_finite() && v > 0.0)
            .unwrap_or(0.0);

        if requested_max_context == 0 {
            bail!("gemma3 requested_max_context must be > 0 (got 0)");
        }
        let context_length_train = gguf
            .kv_u32("gemma3.context_length")
            .map(|v| v as usize)
            .filter(|&v| v > 0);
        let max_context = match context_length_train {
            Some(train) => requested_max_context.min(train),
            None => requested_max_context,
        };

        let embd_info = gguf
            .tensor_info("token_embd.weight")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `token_embd.weight`"))?;
        ensure!(
            embd_info.dims.len() >= 2
                && embd_info.dims[0] == n_embd as u64
                && embd_info.dims[2..].iter().all(|&d| d == 1),
            "token_embd.weight shape {:?} does not match embedding_length {n_embd}",
            embd_info.dims
        );
        let vocab_size = usize::try_from(embd_info.dims[1]).context("vocab_size overflow")?;
        ensure!(vocab_size > 0, "token_embd.weight vocab_size must be > 0");

        Ok(Self {
            architecture: arch,
            model_name: gguf.kv_str("general.name").map(str::to_string),
            n_layers,
            n_embd,
            n_ff,
            n_head,
            n_head_kv,
            head_dim_k,
            head_dim_v,
            sliding_window,
            sliding_window_pattern,
            rope_dim,
            rope_freq_base_global,
            rope_freq_base_local,
            rope_scaling_factor,
            rms_eps,
            query_pre_attn_scalar,
            attn_logit_softcapping,
            final_logit_softcapping,
            context_length_train,
            max_context,
            vocab_size,
        })
    }
}

/// Generation options for [`NativeGemma3Engine::generate`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeGenOptions {
    /// Maximum number of new tokens to generate.
    pub max_tokens: usize,
    /// Sampling temperature (`<= 0.0` selects deterministic greedy argmax).
    pub temperature: f32,
    /// Top-K truncation (`0` disables top-k filtering).
    pub top_k: usize,
    /// Nucleus Top-P cumulative probability cutoff (`1.0` disables top-p filtering).
    pub top_p: f32,
    /// Deterministic PRNG seed used when `temperature > 0.0`.
    pub seed: u64,
    /// Whether control tokens (`token_type == 3`) are included in decoded text.
    pub include_special_tokens: bool,
    /// Optional additional stop token IDs beyond `eos_id` / `<eos>` / `<end_of_turn>`.
    pub stop_token_ids: Vec<u32>,
}

impl Default for NativeGenOptions {
    fn default() -> Self {
        Self {
            max_tokens: 64,
            temperature: 0.0,
            top_k: 40,
            top_p: 0.95,
            seed: 42,
            include_special_tokens: false,
            stop_token_ids: Vec::new(),
        }
    }
}

/// Honest structured output and measured performance telemetry returned by
/// [`NativeGemma3Engine::generate`] and [`NativeGemma3Engine::generate_streaming`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NativeGenResult {
    pub text: String,
    pub token_ids: Vec<u32>,
    pub prompt_tokens: usize,
    pub prefill_ms: f64,
    pub decode_ms: f64,
    pub prompt_tps: f64,
    pub decode_tps: f64,
    pub engine_kind: EngineKind,
    pub cpu_isa: CpuIsa,
    pub kv_stats: KvCacheStats,
}

// ============================================================================
// Pre-validated zero-copy matrix descriptors & layer weights
// ============================================================================

#[derive(Debug, Clone)]
struct MatrixRef {
    range: Range<usize>,
    qtype: GgmlType,
    in_cols: usize,
    out_rows: usize,
    row_bytes: usize,
}

impl MatrixRef {
    fn resolve(
        gguf: &GgufModelFile,
        name: &str,
        expected_in_cols: usize,
        expected_out_rows: usize,
    ) -> Result<Self> {
        let (info, range) = gguf.tensor_range(name)?;
        ensure!(
            info.dims.len() >= 2
                && info.dims[0] == expected_in_cols as u64
                && info.dims[1] == expected_out_rows as u64
                && info.dims[2..].iter().all(|&d| d == 1),
            "tensor `{name}` has dims {:?}, expected [{expected_in_cols}, {expected_out_rows}]",
            info.dims
        );
        let (block_elems, _) = info.qtype.block_geometry().ok_or_else(|| {
            anyhow::anyhow!(
                "tensor `{name}` has unsupported quant type {:?}",
                info.qtype
            )
        })?;
        ensure!(
            (expected_in_cols as u64).is_multiple_of(block_elems),
            "tensor `{name}` row width {expected_in_cols} is not divisible by {} block size {block_elems}",
            info.qtype.name()
        );
        let row_bytes = usize::try_from(
            info.qtype
                .tensor_bytes(expected_in_cols as u64)
                .ok_or_else(|| anyhow::anyhow!("tensor `{name}` row_bytes computation failed"))?,
        )
        .context("row_bytes overflow")?;
        let expected_total = row_bytes
            .checked_mul(expected_out_rows)
            .ok_or_else(|| anyhow::anyhow!("tensor `{name}` total byte length overflow"))?;
        ensure!(
            range.len() == expected_total,
            "tensor `{name}` slice length {} != expected {expected_total}",
            range.len()
        );
        // Verify the kernel supports this quantization format upfront (fail closed at load time).
        ensure!(
            matches!(
                info.qtype,
                GgmlType::F32
                    | GgmlType::F16
                    | GgmlType::Bf16
                    | GgmlType::Q8_0
                    | GgmlType::Q4_0
                    | GgmlType::Q2_0
                    | GgmlType::Ptq1_0
                    | GgmlType::Q2K
                    | GgmlType::Q3K
                    | GgmlType::Q4K
                    | GgmlType::Q5K
                    | GgmlType::Q6K
                    | GgmlType::Iq4Nl
                    | GgmlType::Iq4Xs
                    | GgmlType::Iq3S
                    | GgmlType::Mxfp4
                    | GgmlType::Nvfp4
            ),
            "tensor `{name}` uses quantization type {} which is not supported by pure-Rust kernels",
            info.qtype.name()
        );
        Ok(Self {
            range,
            qtype: info.qtype,
            in_cols: expected_in_cols,
            out_rows: expected_out_rows,
            row_bytes,
        })
    }

    #[inline]
    fn ops(&self) -> usize {
        self.in_cols.saturating_mul(self.out_rows)
    }
}

/// Zero-copy descriptor for a dense 1D norm tensor (`F32`, `F16`, or `BF16`)
/// read directly from a registered [`MetalWeightRegion`] without duplicating
/// weights.
#[derive(Debug, Clone, Copy)]
struct DenseTensorRef {
    byte_offset: usize,
    byte_len: usize,
    qtype: GgmlType,
}

impl DenseTensorRef {
    #[inline]
    fn is_metal_dense_eligible(&self) -> bool {
        matches!(self.qtype, GgmlType::F32 | GgmlType::F16 | GgmlType::Bf16)
    }
}

fn load_norm_vector_with_ref(
    gguf: &GgufModelFile,
    name: &str,
    expected_len: usize,
) -> Result<(Vec<f32>, DenseTensorRef)> {
    let (info, range) = gguf.tensor_range(name)?;
    ensure!(
        !info.dims.is_empty()
            && info.dims[0] == expected_len as u64
            && info.dims[1..].iter().all(|&d| d == 1),
        "norm tensor `{name}` has dims {:?}, expected [{expected_len}]",
        info.dims
    );
    let raw = &gguf.raw_bytes()[range.clone()];
    let mut out = vec![0.0f32; expected_len];
    dequantize_row(info.qtype, raw, &mut out)
        .with_context(|| format!("dequantizing norm vector `{name}`"))?;
    let tensor_ref = DenseTensorRef {
        byte_offset: range.start,
        byte_len: range.len(),
        qtype: info.qtype,
    };
    Ok((out, tensor_ref))
}

struct Gemma3LayerWeights {
    attn_norm: Vec<f32>,
    attn_norm_ref: DenseTensorRef,
    attn_q: MatrixRef,
    attn_k: MatrixRef,
    attn_v: MatrixRef,
    attn_q_norm: Vec<f32>,
    attn_q_norm_ref: DenseTensorRef,
    attn_k_norm: Vec<f32>,
    attn_k_norm_ref: DenseTensorRef,
    attn_output: MatrixRef,
    post_attention_norm: Vec<f32>,
    post_attention_norm_ref: DenseTensorRef,
    ffn_norm: Vec<f32>,
    ffn_norm_ref: DenseTensorRef,
    ffn_gate: MatrixRef,
    ffn_up: MatrixRef,
    ffn_down: MatrixRef,
    post_ffw_norm: Vec<f32>,
    post_ffw_norm_ref: DenseTensorRef,
}

// ============================================================================
// Persistent Dynamic-Tiled zero-dependency std::thread Matvec Worker Pool
// ============================================================================

const POOL_FAST_SPIN_ITERS: u32 = 1_024;
#[cfg(target_os = "android")]
const POOL_SPIN_BUDGET_MICROS: u64 = 50;
#[cfg(not(target_os = "android"))]
const POOL_SPIN_BUDGET_MICROS: u64 = 60;
const MAIN_WAIT_FAST_SPIN_ITERS: u32 = 2_048;
const MAIN_WAIT_SPIN_BUDGET_MICROS: u64 = 60;
const CONTENDED_SPIN_ITERS: u32 = 256;
const CONTENDED_BACKOFF_DISPATCHES: u32 = 4;
const MAX_MULTI_MATRICES: usize = 3;
const MAX_POOL_THREADS: usize = 32;

#[repr(align(64))]
struct ArgmaxSlot {
    best_id: UnsafeCell<u32>,
    best_val: UnsafeCell<f32>,
}

impl ArgmaxSlot {
    fn new() -> Self {
        Self {
            best_id: UnsafeCell::new(0),
            best_val: UnsafeCell::new(f32::NEG_INFINITY),
        }
    }
}

#[derive(Clone, Copy)]
enum MatvecJobKind {
    Dense,
    ArgmaxContiguous,
    ArgmaxIndexed {
        ids_ptr: usize,
        ids_len: usize,
        total_vocab_rows: usize,
    },
}

#[repr(align(64))]
struct CachePadded<T>(T);

#[derive(Clone, Copy)]
struct MatvecTarget {
    w_ptr: usize,
    w_len: usize,
    out_ptr: usize,
    row_bytes: usize,
    qtype: GgmlType,
    rows: usize,
    row_offset: usize,
}

impl MatvecTarget {
    const EMPTY: Self = Self {
        w_ptr: 0,
        w_len: 0,
        out_ptr: 0,
        row_bytes: 0,
        qtype: GgmlType::F32,
        rows: 0,
        row_offset: 0,
    };
}

#[derive(Clone, Copy)]
struct MatvecJob {
    kind: MatvecJobKind,
    targets: [MatvecTarget; MAX_MULTI_MATRICES],
    num_targets: usize,
    x_ptr: usize,
    x_len: usize,
    act_q8_ptr: usize,
    isa: CpuIsa,
    total_rows: usize,
    tile_rows: usize,
}

struct PoolShared {
    pcore_gen: CachePadded<AtomicU64>,
    ecore_gen: CachePadded<AtomicU64>,
    active_workers: CachePadded<AtomicUsize>,
    next_row: CachePadded<AtomicUsize>,
    pcore_sleeping: AtomicUsize,
    ecore_sleeping: AtomicUsize,
    contended_countdown: AtomicU32,
    main_waiting: AtomicBool,
    shutdown: AtomicBool,
    had_error: AtomicBool,
    dispatch_busy: AtomicBool,
    worker_tids: Box<[AtomicI32]>,
    argmax_slots: Box<[ArgmaxSlot]>,
    job: UnsafeCell<Option<MatvecJob>>,
    pcore_park_mu: Mutex<()>,
    pcore_park_cv: Condvar,
    ecore_park_mu: Mutex<()>,
    ecore_park_cv: Condvar,
    done_mu: Mutex<()>,
    done_cv: Condvar,
}

// SAFETY: `job` is written ONLY while holding `dispatch_busy` and
// `active_workers == 0`, published via `pcore_gen`/`ecore_gen` `SeqCst`
// increments, read ONLY after `Acquire` load of the worker's tier generation,
// and cleared ONLY after `active_workers.load(Acquire) == 0` synchronizes-with
// every dispatched worker's `active_workers.fetch_sub(1, SeqCst)` in
// `WorkerFinishGuard`.
unsafe impl Sync for PoolShared {}

struct WorkerFinishGuard<'a> {
    shared: &'a PoolShared,
}

impl Drop for WorkerFinishGuard<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.shared.had_error.store(true, Ordering::Relaxed);
        }
        let prev = self.shared.active_workers.0.fetch_sub(1, Ordering::SeqCst);
        if prev == 1 && self.shared.main_waiting.load(Ordering::SeqCst) {
            let _guard = self
                .shared
                .done_mu
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            self.shared.done_cv.notify_one();
        }
    }
}

struct MainWaitGuard<'a> {
    shared: &'a PoolShared,
}

impl Drop for MainWaitGuard<'_> {
    fn drop(&mut self) {
        let contended = self.shared.contended_countdown.load(Ordering::Relaxed) > 0;
        let fast_limit = if contended {
            CONTENDED_SPIN_ITERS
        } else {
            MAIN_WAIT_FAST_SPIN_ITERS
        };
        let mut spins = 0u32;
        let mut spin_start: Option<std::time::Instant> = None;
        let budget = std::time::Duration::from_micros(MAIN_WAIT_SPIN_BUDGET_MICROS);
        while self.shared.active_workers.0.load(Ordering::Acquire) > 0 {
            if spins < fast_limit {
                core::hint::spin_loop();
                spins += 1;
            } else {
                let should_park = if contended {
                    true
                } else {
                    let start = *spin_start.get_or_insert_with(std::time::Instant::now);
                    spins & 0x7f == 0 && start.elapsed() >= budget
                };
                if should_park {
                    self.shared
                        .contended_countdown
                        .store(CONTENDED_BACKOFF_DISPATCHES, Ordering::Relaxed);
                    let mut guard = self
                        .shared
                        .done_mu
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner());
                    self.shared.main_waiting.store(true, Ordering::SeqCst);
                    while self.shared.active_workers.0.load(Ordering::SeqCst) > 0 {
                        guard = self
                            .shared
                            .done_cv
                            .wait(guard)
                            .unwrap_or_else(|poison| poison.into_inner());
                    }
                    self.shared.main_waiting.store(false, Ordering::Relaxed);
                    break;
                }
                core::hint::spin_loop();
                spins = spins.wrapping_add(1);
            }
        }
        // SAFETY: `active_workers == 0` with `Acquire`/`SeqCst` synchronizes-with
        // every worker's `SeqCst` decrement, so no worker can still read `job`.
        unsafe {
            *self.shared.job.get() = None;
        }
        self.shared.dispatch_busy.store(false, Ordering::Release);
    }
}

/// Dynamically claim disjoint 4-row-aligned virtual row tiles via `next_row`
/// across 1..=3 matrices sharing `(x, act_q8)` and run 4-row shared-activation
/// quantized dot products (`matvec_rows_q8_0`) so heterogeneous big.LITTLE
/// mobile cores stay load-balanced.
///
/// # Safety
/// Caller holds `MainWaitGuard` ensuring all referenced slices remain live
/// until every worker completes, and `next_row` hands out strictly disjoint
/// virtual row intervals `[v_start, v_end)` so output sub-slices never alias.
unsafe fn execute_matvec_dynamic(
    job: MatvecJob,
    next_row: &AtomicUsize,
    slot_idx: usize,
    argmax_slots: &[ArgmaxSlot],
) -> bool {
    let x = std::slice::from_raw_parts(job.x_ptr as *const f32, job.x_len);
    let act_q8 = &*(job.act_q8_ptr as *const Q8_0Activation);

    match job.kind {
        MatvecJobKind::ArgmaxContiguous => {
            let t = &job.targets[0];
            let w = std::slice::from_raw_parts(t.w_ptr as *const u8, t.w_len);
            let mut local_best_id = u32::MAX;
            let mut local_best_val = f32::NEG_INFINITY;
            loop {
                let start = next_row.fetch_add(job.tile_rows, Ordering::Relaxed);
                if start >= job.total_rows {
                    break;
                }
                let end = (start + job.tile_rows).min(job.total_rows);
                let w_chunk = &w[start * t.row_bytes..end * t.row_bytes];
                let Ok(tile_best) = matvec_rows_q8_0_argmax(
                    t.qtype,
                    w_chunk,
                    t.row_bytes,
                    end - start,
                    start,
                    x,
                    act_q8,
                    job.isa,
                ) else {
                    return false;
                };
                if let Some((idx, val)) = tile_best {
                    let idx_u32 = idx as u32;
                    if local_best_id == u32::MAX
                        || val > local_best_val
                        || (val == local_best_val && idx_u32 < local_best_id)
                    {
                        local_best_val = val;
                        local_best_id = idx_u32;
                    }
                }
            }
            if let Some(slot) = argmax_slots.get(slot_idx) {
                *slot.best_id.get() = local_best_id;
                *slot.best_val.get() = local_best_val;
            }
            return true;
        }
        MatvecJobKind::ArgmaxIndexed {
            ids_ptr,
            ids_len,
            total_vocab_rows,
        } => {
            let t = &job.targets[0];
            let w = std::slice::from_raw_parts(t.w_ptr as *const u8, t.w_len);
            let ids = std::slice::from_raw_parts(ids_ptr as *const u32, ids_len);
            let mut local_best_id = u32::MAX;
            let mut local_best_val = f32::NEG_INFINITY;
            loop {
                let start = next_row.fetch_add(job.tile_rows, Ordering::Relaxed);
                if start >= ids_len {
                    break;
                }
                let end = (start + job.tile_rows).min(ids_len);
                let Ok(tile_best) = matvec_indexed_rows_q8_0_argmax(
                    t.qtype,
                    w,
                    t.row_bytes,
                    total_vocab_rows,
                    &ids[start..end],
                    x,
                    act_q8,
                    job.isa,
                ) else {
                    return false;
                };
                if let Some((id, val)) = tile_best {
                    if local_best_id == u32::MAX
                        || val > local_best_val
                        || (val == local_best_val && id < local_best_id)
                    {
                        local_best_val = val;
                        local_best_id = id;
                    }
                }
            }
            if let Some(slot) = argmax_slots.get(slot_idx) {
                *slot.best_id.get() = local_best_id;
                *slot.best_val.get() = local_best_val;
            }
            return true;
        }
        MatvecJobKind::Dense => {}
    }

    if job.num_targets == 1 {
        let t = &job.targets[0];
        let w = std::slice::from_raw_parts(t.w_ptr as *const u8, t.w_len);
        loop {
            let start = next_row.fetch_add(job.tile_rows, Ordering::Relaxed);
            if start >= job.total_rows {
                return true;
            }
            let end = (start + job.tile_rows).min(job.total_rows);
            let out_chunk =
                std::slice::from_raw_parts_mut((t.out_ptr as *mut f32).add(start), end - start);
            let w_chunk = &w[start * t.row_bytes..end * t.row_bytes];
            if matvec_rows_q8_0(t.qtype, w_chunk, t.row_bytes, x, act_q8, out_chunk, job.isa)
                .is_err()
            {
                return false;
            }
        }
    }

    loop {
        let v_start = next_row.fetch_add(job.tile_rows, Ordering::Relaxed);
        if v_start >= job.total_rows {
            return true;
        }
        let v_end = (v_start + job.tile_rows).min(job.total_rows);
        let mut cur = v_start;
        while cur < v_end {
            let mut t_idx = 0usize;
            while t_idx + 1 < job.num_targets && cur >= job.targets[t_idx + 1].row_offset {
                t_idx += 1;
            }
            let t = &job.targets[t_idx];
            let seg_end = v_end.min(t.row_offset + t.rows);
            let local_start = cur - t.row_offset;
            let local_end = seg_end - t.row_offset;
            let w = std::slice::from_raw_parts(t.w_ptr as *const u8, t.w_len);
            let out_chunk = std::slice::from_raw_parts_mut(
                (t.out_ptr as *mut f32).add(local_start),
                local_end - local_start,
            );
            let w_chunk = &w[local_start * t.row_bytes..local_end * t.row_bytes];
            if matvec_rows_q8_0(t.qtype, w_chunk, t.row_bytes, x, act_q8, out_chunk, job.isa)
                .is_err()
            {
                return false;
            }
            cur = seg_end;
        }
    }
}

/// Two-tier heterogeneous work-stealing matvec thread pool.
///
/// - **Tier 0 (`1..pcore_threads`)**: Performance/Prime cores pinned via
///   `pin_current_thread_to_mobile_pcores()`, woken on every multi-threaded
///   projection with minimal spin-wait latency.
/// - **Tier 1 (`pcore_threads..num_threads`)**: Efficiency/remaining physical
///   cores pinned via `pin_current_thread_to_mobile_ecores()`, kept asleep at
///   `0` futex overhead on small per-layer matvecs and woken dynamically with
///   fine-grained work-stealing tiles on memory-bandwidth-bound bursts
///   (`lm_head`, large projections on `<= 2` P-core mid-range phones, and
///   batched prefill).
struct MatvecPool {
    pcore_threads: usize,
    num_threads: usize,
    shared: Arc<PoolShared>,
    workers: Vec<JoinHandle<()>>,
}

impl MatvecPool {
    #[cfg(test)]
    fn new(pcore_threads: usize, total_threads: usize) -> Self {
        Self::try_new(pcore_threads, total_threads).expect("test Gemma 3 MatvecPool")
    }

    fn try_new(pcore_threads: usize, total_threads: usize) -> Result<Self> {
        let num_threads = total_threads.max(pcore_threads).clamp(1, MAX_POOL_THREADS);
        let pcore_threads = pcore_threads.clamp(1, num_threads);
        let worker_tids: Box<[AtomicI32]> = (0..num_threads)
            .map(|_| AtomicI32::new(0))
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let argmax_slots: Box<[ArgmaxSlot]> = (0..num_threads)
            .map(|_| ArgmaxSlot::new())
            .collect::<Vec<_>>()
            .into_boxed_slice();
        let shared = Arc::new(PoolShared {
            pcore_gen: CachePadded(AtomicU64::new(0)),
            ecore_gen: CachePadded(AtomicU64::new(0)),
            active_workers: CachePadded(AtomicUsize::new(0)),
            next_row: CachePadded(AtomicUsize::new(0)),
            pcore_sleeping: AtomicUsize::new(0),
            ecore_sleeping: AtomicUsize::new(0),
            contended_countdown: AtomicU32::new(0),
            main_waiting: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            had_error: AtomicBool::new(false),
            dispatch_busy: AtomicBool::new(false),
            worker_tids,
            argmax_slots,
            job: UnsafeCell::new(None),
            pcore_park_mu: Mutex::new(()),
            pcore_park_cv: Condvar::new(),
            ecore_park_mu: Mutex::new(()),
            ecore_park_cv: Condvar::new(),
            done_mu: Mutex::new(()),
            done_cv: Condvar::new(),
        });

        let mut workers: Vec<JoinHandle<()>> = Vec::with_capacity(num_threads.saturating_sub(1));
        for worker_idx in 1..num_threads {
            let s = Arc::clone(&shared);
            let is_ecore = worker_idx >= pcore_threads;
            let handle = match thread::Builder::new()
                .name(if is_ecore {
                    format!("selfware-gemma3-e{worker_idx}")
                } else {
                    format!("selfware-gemma3-w{worker_idx}")
                })
                .spawn(move || {
                    if is_ecore {
                        super::quant_kernels::pin_current_thread_to_mobile_ecores();
                    } else {
                        super::quant_kernels::pin_current_thread_to_mobile_pcores();
                    }
                    let tid = current_android_tid();
                    if tid > 0 {
                        s.worker_tids[worker_idx].store(tid, Ordering::Relaxed);
                    }
                    let tier_gen = if is_ecore {
                        &s.ecore_gen.0
                    } else {
                        &s.pcore_gen.0
                    };
                    let tier_sleeping = if is_ecore {
                        &s.ecore_sleeping
                    } else {
                        &s.pcore_sleeping
                    };
                    let tier_mu = if is_ecore {
                        &s.ecore_park_mu
                    } else {
                        &s.pcore_park_mu
                    };
                    let tier_cv = if is_ecore {
                        &s.ecore_park_cv
                    } else {
                        &s.pcore_park_cv
                    };
                    let mut seen_gen = 0u64;
                    loop {
                        let contended = s.contended_countdown.load(Ordering::Relaxed) > 0;
                        let fast_limit = if is_ecore || contended {
                            CONTENDED_SPIN_ITERS
                        } else {
                            POOL_FAST_SPIN_ITERS
                        };
                        let mut spins = 0u32;
                        let mut spin_start: Option<std::time::Instant> = None;
                        let budget = std::time::Duration::from_micros(POOL_SPIN_BUDGET_MICROS);
                        loop {
                            let g = tier_gen.load(Ordering::Acquire);
                            if g != seen_gen {
                                seen_gen = g;
                                break;
                            }
                            if s.shutdown.load(Ordering::Acquire) {
                                return;
                            }
                            spins = spins.wrapping_add(1);
                            if spins >= fast_limit {
                                let should_park = if is_ecore
                                    || contended
                                    || s.contended_countdown.load(Ordering::Relaxed) > 0
                                {
                                    true
                                } else {
                                    let start =
                                        *spin_start.get_or_insert_with(std::time::Instant::now);
                                    spins & 0x7f == 0 && start.elapsed() >= budget
                                };
                                if should_park {
                                    let mut guard =
                                        tier_mu.lock().unwrap_or_else(|poison| poison.into_inner());
                                    tier_sleeping.fetch_add(1, Ordering::SeqCst);
                                    loop {
                                        let g2 = tier_gen.load(Ordering::SeqCst);
                                        if g2 != seen_gen {
                                            seen_gen = g2;
                                            tier_sleeping.fetch_sub(1, Ordering::Relaxed);
                                            break;
                                        }
                                        if s.shutdown.load(Ordering::SeqCst) {
                                            tier_sleeping.fetch_sub(1, Ordering::Relaxed);
                                            return;
                                        }
                                        guard = tier_cv
                                            .wait(guard)
                                            .unwrap_or_else(|poison| poison.into_inner());
                                    }
                                    break;
                                }
                            }
                            core::hint::spin_loop();
                        }

                        // SAFETY: `seen_gen` synchronizes-with main thread's `job` publication.
                        let job = unsafe { *s.job.get() };
                        let _finish = WorkerFinishGuard { shared: &s };
                        if let Some(j) = job {
                            // Catch unwinds so a worker never exits permanently and deadlocks future jobs.
                            let ok =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                                    execute_matvec_dynamic(
                                        j,
                                        &s.next_row.0,
                                        worker_idx,
                                        &s.argmax_slots,
                                    )
                                }))
                                .unwrap_or(false);
                            if !ok {
                                s.had_error.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                }) {
                Ok(h) => h,
                Err(err) => {
                    shared.shutdown.store(true, Ordering::SeqCst);
                    {
                        let _g = shared
                            .pcore_park_mu
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner());
                        shared.pcore_park_cv.notify_all();
                    }
                    {
                        let _g = shared
                            .ecore_park_mu
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner());
                        shared.ecore_park_cv.notify_all();
                    }
                    for h in workers {
                        let _ = h.join();
                    }
                    anyhow::bail!(
                        "failed to spawn Gemma 3 matvec worker thread {worker_idx}/{num_threads}: {err}"
                    );
                }
            };
            workers.push(handle);
        }

        Ok(Self {
            pcore_threads,
            num_threads,
            shared,
            workers,
        })
    }

    /// Decide whether a matvec of `total_ops` MACs should wake Tier-1 E-core /
    /// remaining physical cores in addition to Tier-0 P-cores.
    ///
    /// - On `<= 2` P-core mid-range phones (e.g. Moto G71 / Galaxy M32 / Tab A9+
    ///   with 2P+6E), unleashes all 8 cores for `>= 1M` ops (QKV, FFN, `lm_head`).
    /// - On `>= 3` P-core flagships (e.g. Pixel 7–10, Galaxy S23/S24 10-core),
    ///   keeps tiny per-layer matvecs strictly zero-futex on P-cores and unleashes
    ///   ALL physical cores on giant memory-bandwidth-bound projections (`>= 12M`
    ///   ops, e.g. `lm_head` `167.8M` ops).
    #[inline]
    fn should_use_all_cores(&self, total_ops: usize) -> bool {
        if self.num_threads <= self.pcore_threads {
            return false;
        }
        if self.pcore_threads <= 2 {
            total_ops >= 1_048_576
        } else {
            total_ops >= 12_000_000
        }
    }

    #[inline]
    fn wake_workers(&self, use_all: bool) {
        if self.pcore_threads > 1 {
            self.shared.pcore_gen.0.fetch_add(1, Ordering::SeqCst);
            if self.shared.pcore_sleeping.load(Ordering::SeqCst) > 0 {
                let _guard = self
                    .shared
                    .pcore_park_mu
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                self.shared.pcore_park_cv.notify_all();
            }
        }
        if use_all && self.num_threads > self.pcore_threads {
            self.shared.ecore_gen.0.fetch_add(1, Ordering::SeqCst);
            if self.shared.ecore_sleeping.load(Ordering::SeqCst) > 0 {
                let _guard = self
                    .shared
                    .ecore_park_mu
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                self.shared.ecore_park_cv.notify_all();
            }
        }
    }

    fn matvec(
        &self,
        raw_file: &[u8],
        mat: &MatrixRef,
        x: &[f32],
        act_q8: &mut Q8_0Activation,
        out: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        if uses_q8_0_activation(mat.qtype) {
            act_q8.quantize_into(x)?;
        }
        self.matvec_prequant(raw_file, mat, x, act_q8, out, isa)
    }

    fn matvec_multi_with_act(
        &self,
        raw_file: &[u8],
        items: &mut [(&MatrixRef, &mut [f32])],
        x: &[f32],
        act_q8: &Q8_0Activation,
        isa: CpuIsa,
    ) -> Result<()> {
        ensure!(
            !items.is_empty() && items.len() <= MAX_MULTI_MATRICES,
            "matvec_multi_with_act expects 1..={MAX_MULTI_MATRICES} matrices, got {}",
            items.len()
        );
        let mut total_rows = 0usize;
        let mut total_ops = 0usize;
        for (mat, out) in items.iter() {
            ensure!(
                x.len() == mat.in_cols && out.len() == mat.out_rows,
                "matvec dimension mismatch: mat=[{}, {}], x={}, out={}",
                mat.in_cols,
                mat.out_rows,
                x.len(),
                out.len()
            );
            total_rows = total_rows.saturating_add(mat.out_rows);
            total_ops = total_ops.saturating_add(mat.out_rows.saturating_mul(mat.in_cols));
        }

        let use_all = self.should_use_all_cores(total_ops);
        let active_threads = if use_all {
            self.num_threads
        } else {
            self.pcore_threads
        };

        // Small projections run inline without thread wake overhead.
        if active_threads <= 1
            || total_rows < 64
            || total_ops < 262_144
            || self
                .shared
                .dispatch_busy
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
        {
            for (mat, out) in items.iter_mut() {
                let w = &raw_file[mat.range.clone()];
                matvec_rows_q8_0(mat.qtype, w, mat.row_bytes, x, act_q8, out, isa)?;
            }
            return Ok(());
        }

        let mut targets = [MatvecTarget::EMPTY; MAX_MULTI_MATRICES];
        let mut row_offset = 0usize;
        let mut num_targets = 0usize;
        for (mat, out) in items.iter_mut() {
            if mat.out_rows == 0 {
                continue;
            }
            let w = &raw_file[mat.range.clone()];
            targets[num_targets] = MatvecTarget {
                w_ptr: w.as_ptr() as usize,
                w_len: w.len(),
                out_ptr: out.as_mut_ptr() as usize,
                row_bytes: mat.row_bytes,
                qtype: mat.qtype,
                rows: mat.out_rows,
                row_offset,
            };
            row_offset += mat.out_rows;
            num_targets += 1;
        }
        if num_targets == 0 {
            self.shared.dispatch_busy.store(false, Ordering::Release);
            return Ok(());
        }

        let n_workers = active_threads - 1;
        let tile_rows = if use_all {
            ((total_rows / (active_threads * 12)).clamp(16, 128) + 3) & !3
        } else {
            ((total_rows / (active_threads * 4)).clamp(16, 256) + 3) & !3
        };
        let job = MatvecJob {
            kind: MatvecJobKind::Dense,
            targets,
            num_targets,
            x_ptr: x.as_ptr() as usize,
            x_len: x.len(),
            act_q8_ptr: (act_q8 as *const Q8_0Activation) as usize,
            isa,
            total_rows,
            tile_rows,
        };

        // SAFETY: We hold `dispatch_busy` and `active_workers == 0`.
        unsafe {
            *self.shared.job.get() = Some(job);
        }
        let prev_contended = self.shared.contended_countdown.load(Ordering::Relaxed);
        if prev_contended > 0 {
            self.shared
                .contended_countdown
                .store(prev_contended - 1, Ordering::Relaxed);
        }
        self.shared.had_error.store(false, Ordering::Relaxed);
        self.shared.next_row.0.store(0, Ordering::Relaxed);
        self.shared
            .active_workers
            .0
            .store(n_workers, Ordering::Relaxed);

        self.wake_workers(use_all);

        // Calling thread participates in dynamic work-stealing alongside workers.
        // SAFETY: `MainWaitGuard` guarantees every slice remains live until all workers finish.
        let main_ok = {
            let _wait_guard = MainWaitGuard {
                shared: &self.shared,
            };
            unsafe {
                execute_matvec_dynamic(job, &self.shared.next_row.0, 0, &self.shared.argmax_slots)
            }
        };

        if !main_ok || self.shared.had_error.load(Ordering::Relaxed) {
            bail!("matvec kernel error on {:?} matrix", items[0].0.qtype);
        }
        Ok(())
    }

    fn collect_adpf_tids(&self) -> Vec<i32> {
        let mut tids = Vec::with_capacity(self.pcore_threads);
        let main_tid = current_android_tid();
        if main_tid > 0 {
            tids.push(main_tid);
        }
        // Register main + Tier-0 P-core workers with ADPF uclamp boosting so EAS
        // maximizes Prime/Big clocks while Tier-1 E-core workers stay pinned on E-cores.
        for slot in self
            .shared
            .worker_tids
            .iter()
            .skip(1)
            .take(self.pcore_threads.saturating_sub(1))
        {
            let t = slot.load(Ordering::Relaxed);
            if t > 0 && !tids.contains(&t) {
                tids.push(t);
            }
        }
        tids
    }

    /// Parallel fused `lm_head` matvec + exact greedy argmax without writing
    /// a `vocab_size * 4 B` `logits` slice. If `shortlist_ids` is `Some(ids)`
    /// (non-empty sorted unique token IDs), evaluates only those rows.
    /// Returns `Ok(None)` when no finite (`logit.is_finite()`) candidate exists (`A-P2-2`).
    #[allow(clippy::too_many_arguments)]
    fn matvec_argmax(
        &self,
        raw_file: &[u8],
        mat: &MatrixRef,
        x: &[f32],
        act_q8: &mut Q8_0Activation,
        isa: CpuIsa,
        shortlist_ids: Option<&[u32]>,
    ) -> Result<Option<u32>> {
        ensure!(
            x.len() == mat.in_cols,
            "matvec_argmax dimension mismatch: mat_cols={}, x={}",
            mat.in_cols,
            x.len()
        );
        if mat.out_rows == 0 {
            return Ok(None);
        }
        let work_rows = shortlist_ids.map_or(mat.out_rows, <[u32]>::len);
        if work_rows == 0 || !x.iter().all(|v| v.is_finite()) {
            return Ok(None);
        }
        if uses_q8_0_activation(mat.qtype) {
            act_q8.quantize_into(x)?;
        }
        let w = &raw_file[mat.range.clone()];

        let work_ops = work_rows.saturating_mul(mat.in_cols);
        let use_all = self.should_use_all_cores(work_ops);
        let active_threads = if use_all {
            self.num_threads
        } else {
            self.pcore_threads
        };

        if active_threads <= 1
            || work_rows < 64
            || work_ops < 262_144
            || self
                .shared
                .dispatch_busy
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
        {
            return if let Some(ids) = shortlist_ids {
                Ok(matvec_indexed_rows_q8_0_argmax(
                    mat.qtype,
                    w,
                    mat.row_bytes,
                    mat.out_rows,
                    ids,
                    x,
                    act_q8,
                    isa,
                )?
                .map(|(best_id, _)| best_id))
            } else {
                Ok(matvec_rows_q8_0_argmax(
                    mat.qtype,
                    w,
                    mat.row_bytes,
                    mat.out_rows,
                    0,
                    x,
                    act_q8,
                    isa,
                )?
                .map(|(best_idx, _)| best_idx as u32))
            };
        }

        let mut targets = [MatvecTarget::EMPTY; MAX_MULTI_MATRICES];
        targets[0] = MatvecTarget {
            w_ptr: w.as_ptr() as usize,
            w_len: w.len(),
            out_ptr: 0,
            row_bytes: mat.row_bytes,
            qtype: mat.qtype,
            rows: mat.out_rows,
            row_offset: 0,
        };
        let n_workers = active_threads - 1;
        let tile_rows = if use_all {
            ((work_rows / (active_threads * 16)).clamp(16, 128) + 7) & !7
        } else {
            ((work_rows / (active_threads * 8)).clamp(32, 1024) + 7) & !7
        };
        let kind = match shortlist_ids {
            Some(ids) => MatvecJobKind::ArgmaxIndexed {
                ids_ptr: ids.as_ptr() as usize,
                ids_len: ids.len(),
                total_vocab_rows: mat.out_rows,
            },
            None => MatvecJobKind::ArgmaxContiguous,
        };
        let job = MatvecJob {
            kind,
            targets,
            num_targets: 1,
            x_ptr: x.as_ptr() as usize,
            x_len: x.len(),
            act_q8_ptr: (act_q8 as *const Q8_0Activation) as usize,
            isa,
            total_rows: work_rows,
            tile_rows,
        };

        // SAFETY: We hold `dispatch_busy` and `active_workers == 0`.
        unsafe {
            for slot in self.shared.argmax_slots.iter().take(active_threads) {
                *slot.best_id.get() = u32::MAX;
                *slot.best_val.get() = f32::NEG_INFINITY;
            }
            *self.shared.job.get() = Some(job);
        }
        let prev_contended = self.shared.contended_countdown.load(Ordering::Relaxed);
        if prev_contended > 0 {
            self.shared
                .contended_countdown
                .store(prev_contended - 1, Ordering::Relaxed);
        }
        self.shared.had_error.store(false, Ordering::Relaxed);
        self.shared.next_row.0.store(0, Ordering::Relaxed);
        self.shared
            .active_workers
            .0
            .store(n_workers, Ordering::Relaxed);

        self.wake_workers(use_all);

        let main_ok = {
            let _wait_guard = MainWaitGuard {
                shared: &self.shared,
            };
            unsafe {
                execute_matvec_dynamic(job, &self.shared.next_row.0, 0, &self.shared.argmax_slots)
            }
        };

        if !main_ok || self.shared.had_error.load(Ordering::Relaxed) {
            bail!("matvec_argmax kernel error on {:?} matrix", mat.qtype);
        }

        let mut best_id: Option<u32> = None;
        let mut best_val = f32::NEG_INFINITY;
        // SAFETY: `MainWaitGuard` dropped above after `active_workers == 0` (`Acquire`/`SeqCst`),
        // so all workers have finished writing their disjoint `argmax_slots`.
        unsafe {
            for slot in self.shared.argmax_slots.iter().take(active_threads) {
                let v = *slot.best_val.get();
                let id = *slot.best_id.get();
                if id != u32::MAX
                    && v.is_finite()
                    && (best_id.is_none() || v > best_val || (v == best_val && Some(id) < best_id))
                {
                    best_val = v;
                    best_id = Some(id);
                }
            }
        }
        Ok(best_id)
    }

    fn matvec_prequant(
        &self,
        raw_file: &[u8],
        mat: &MatrixRef,
        x: &[f32],
        act_q8: &Q8_0Activation,
        out: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        let mut items = [(mat, out)];
        self.matvec_multi_with_act(raw_file, &mut items, x, act_q8, isa)
    }

    #[allow(clippy::too_many_arguments)]
    fn matvec_pair_with_act(
        &self,
        raw_file: &[u8],
        mat0: &MatrixRef,
        out0: &mut [f32],
        mat1: &MatrixRef,
        out1: &mut [f32],
        x: &[f32],
        act_q8: &Q8_0Activation,
        isa: CpuIsa,
    ) -> Result<()> {
        let mut items = [(mat0, out0), (mat1, out1)];
        self.matvec_multi_with_act(raw_file, &mut items, x, act_q8, isa)
    }

    #[allow(clippy::too_many_arguments)]
    fn matvec_triple_with_act(
        &self,
        raw_file: &[u8],
        mat0: &MatrixRef,
        out0: &mut [f32],
        mat1: &MatrixRef,
        out1: &mut [f32],
        mat2: &MatrixRef,
        out2: &mut [f32],
        x: &[f32],
        act_q8: &Q8_0Activation,
        isa: CpuIsa,
    ) -> Result<()> {
        let mut items = [(mat0, out0), (mat1, out1), (mat2, out2)];
        self.matvec_multi_with_act(raw_file, &mut items, x, act_q8, isa)
    }
}

impl Drop for MatvecPool {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        {
            let _guard = self
                .shared
                .pcore_park_mu
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            self.shared.pcore_park_cv.notify_all();
        }
        {
            let _guard = self
                .shared
                .ecore_park_mu
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            self.shared.ecore_park_cv.notify_all();
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

// ============================================================================
// Reusable forward-pass scratch buffers
// ============================================================================

struct ScratchBuffers {
    x: Vec<f32>,
    normed: Vec<f32>,
    act_q8: Q8_0Activation,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    attn_ctx: Vec<f32>,
    kv_head_scratch: Vec<f32>,
    proj: Vec<f32>,
    gate: Vec<f32>,
    up: Vec<f32>,
    rope_cos_local: Vec<f32>,
    rope_sin_local: Vec<f32>,
    rope_cos_global: Vec<f32>,
    rope_sin_global: Vec<f32>,
    logits: Vec<f32>,
    sampling: SamplingScratch,
    lora_tmp: Vec<f32>,
}

impl ScratchBuffers {
    fn new(cfg: &Gemma3Config, kv_scratch_len: usize) -> Self {
        let half_rope = cfg.rope_dim / 2;
        let head_scratch = kv_scratch_len
            .saturating_mul(2)
            .max(cfg.head_dim_k)
            .max(cfg.head_dim_v);
        Self {
            x: vec![0.0f32; cfg.n_embd],
            normed: vec![0.0f32; cfg.n_embd],
            act_q8: Q8_0Activation::new(),
            q: vec![0.0f32; cfg.n_head * cfg.head_dim_k],
            k: vec![0.0f32; cfg.n_head_kv * cfg.head_dim_k],
            v: vec![0.0f32; cfg.n_head_kv * cfg.head_dim_v],
            attn_ctx: vec![0.0f32; cfg.n_head * cfg.head_dim_v],
            kv_head_scratch: vec![0.0f32; head_scratch],
            proj: vec![0.0f32; cfg.n_embd],
            gate: vec![0.0f32; cfg.n_ff],
            up: vec![0.0f32; cfg.n_ff],
            rope_cos_local: vec![0.0f32; half_rope],
            rope_sin_local: vec![0.0f32; half_rope],
            rope_cos_global: vec![0.0f32; half_rope],
            rope_sin_global: vec![0.0f32; half_rope],
            logits: vec![0.0f32; cfg.vocab_size],
            sampling: SamplingScratch::new(),
            lora_tmp: Vec::new(),
        }
    }
}

// ============================================================================
// Lazy Reusable Multi-Token Prefill Scratch Buffers
// ============================================================================

/// Default CPU micro-batch size for multi-token prompt prefill via
/// [`matvec_batch_q8_0_with_acts`].
const CPU_PREFILL_BATCH_SIZE: usize = 16;

/// Default Apple Metal micro-batch size for multi-token prompt prefill via
/// [`MetalComputeBackend::matvec_quant_multi_token`] /
/// `MetalBatchEncoder::encode_matvec_multi_token`.
const METAL_PREFILL_BATCH_SIZE: usize = 16;

/// Default Vulkan 1.1+ micro-batch size for multi-token prompt prefill,
/// amortizing Vulkan queue submission & fence overhead across 64 tokens per submit.
const VULKAN_PREFILL_BATCH_SIZE: usize = 64;

struct PrefillBatchScratch {
    batch_cap: usize,
    xs: Vec<f32>,
    normed: Vec<f32>,
    acts_q8: Vec<Q8_0Activation>,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    attn_ctx: Vec<f32>,
    proj: Vec<f32>,
    gate: Vec<f32>,
    up: Vec<f32>,
    rope_cos_local: Vec<f32>,
    rope_sin_local: Vec<f32>,
    rope_cos_global: Vec<f32>,
    rope_sin_global: Vec<f32>,
}

impl PrefillBatchScratch {
    fn new() -> Self {
        Self {
            batch_cap: 0,
            xs: Vec::new(),
            normed: Vec::new(),
            acts_q8: Vec::new(),
            q: Vec::new(),
            k: Vec::new(),
            v: Vec::new(),
            attn_ctx: Vec::new(),
            proj: Vec::new(),
            gate: Vec::new(),
            up: Vec::new(),
            rope_cos_local: Vec::new(),
            rope_sin_local: Vec::new(),
            rope_cos_global: Vec::new(),
            rope_sin_global: Vec::new(),
        }
    }

    fn ensure_capacity(&mut self, cfg: &Gemma3Config, batch: usize) {
        if batch <= self.batch_cap {
            return;
        }
        let half_rope = cfg.rope_dim / 2;
        self.xs.resize(batch * cfg.n_embd, 0.0);
        self.normed.resize(batch * cfg.n_embd, 0.0);
        if self.acts_q8.len() < batch {
            self.acts_q8.resize_with(batch, Q8_0Activation::new);
        }
        self.q.resize(batch * cfg.n_head * cfg.head_dim_k, 0.0);
        self.k.resize(batch * cfg.n_head_kv * cfg.head_dim_k, 0.0);
        self.v.resize(batch * cfg.n_head_kv * cfg.head_dim_v, 0.0);
        self.attn_ctx
            .resize(batch * cfg.n_head * cfg.head_dim_v, 0.0);
        self.proj.resize(batch * cfg.n_embd, 0.0);
        self.gate.resize(batch * cfg.n_ff, 0.0);
        self.up.resize(batch * cfg.n_ff, 0.0);
        self.rope_cos_local.resize(batch * half_rope, 0.0);
        self.rope_sin_local.resize(batch * half_rope, 0.0);
        self.rope_cos_global.resize(batch * half_rope, 0.0);
        self.rope_sin_global.resize(batch * half_rope, 0.0);
        self.batch_cap = batch;
    }
}

// ============================================================================
// Unified Multi-GPU Dispatch & Apple Metal Shared Scratch Buffers
// ============================================================================

/// Default minimum matvec operation count (`sum(in_cols * out_rows)`) before
/// dispatching a single or fused batch onto GPU instead of CPU SIMD.
///
/// Empirically tuned on Apple M2 Max (`FunctionGemma 270M Q6_K_XL` and larger
/// Gemma 3 models): keeps tiny per-layer projections (`<2M` ops, e.g. 270M
/// Q/K/V and `attn_output`) on low-latency CPU SIMD while offloading the fused
/// GEGLU FFN (`3.93M` ops) and 170 MiB `output_weight` LM head (`167.8M` ops)
/// — plus all projections on 1B–27B Gemma 3 — onto GPU compute.
const DEFAULT_METAL_MIN_BATCH_OPS: usize = 2_000_000;

/// Minimum matvec op count before dispatching a per-op synchronous Vulkan
/// projection (without single-command-buffer decode) instead of CPU SIMD.
///
/// On 270M models (`Q8L-EMBQ4`), per-layer GEGLU FFN (`3.93M` ops) crossing
/// the 2M Metal threshold caused 37 blocking `vkQueueSubmit + vkWaitForFences`
/// stalls per token on PowerVR / Mali / Adreno 740 (`115–217 s` E2E vs
/// `13–20 s` on CPU SIMD). Raising the non-single-CB Vulkan floor to `16M` ops
/// eliminates per-layer FFN fence ping-pong while preserving desktop/large-model
/// Vulkan offload.
const DEFAULT_VULKAN_MIN_BATCH_OPS: usize = 16_000_000;

/// Reusable shared-memory activation staging buffers for Apple Metal GPU
/// execution (single-token decode and multi-token batched prompt prefill).
///
/// # Drop Order Soundness
/// Declared **before** `gpu: Option<GpuComputeExecutor>` in
/// [`NativeGemma3Engine`] so every `MTLBuffer` is released before
/// `MetalComputeBackend` tears down `MTLCommandQueue` and `MTLDevice`.
struct MetalScratchBuffers {
    x_buf: MetalBuffer,
    q_buf: MetalBuffer,
    k_buf: MetalBuffer,
    v_buf: MetalBuffer,
    gate_buf: MetalBuffer,
    up_buf: MetalBuffer,
    ffn_act_buf: MetalBuffer,
    out_buf: MetalBuffer,
    logits_buf: MetalBuffer,
    batch_cap: usize,
    max_x: usize,
    q_len: usize,
    k_len: usize,
    v_len: usize,
    n_ff: usize,
    n_embd: usize,
}

impl MetalScratchBuffers {
    fn new(backend: &MetalComputeBackend, config: &Gemma3Config) -> Result<Self> {
        let q_len = config.n_head * config.head_dim_k;
        let k_len = config.n_head_kv * config.head_dim_k;
        let v_len = config.n_head_kv * config.head_dim_v;
        let o_in = config.n_head * config.head_dim_v;
        let max_x = config.n_embd.max(o_in);
        let x_buf = backend.alloc_shared_f32(max_x)?;
        let q_buf = backend.alloc_shared_f32(q_len)?;
        let k_buf = backend.alloc_shared_f32(k_len)?;
        let v_buf = backend.alloc_shared_f32(v_len)?;
        let gate_buf = backend.alloc_shared_f32(config.n_ff)?;
        let up_buf = backend.alloc_shared_f32(config.n_ff)?;
        let ffn_act_buf = backend.alloc_shared_f32(config.n_ff)?;
        let out_buf = backend.alloc_shared_f32(config.n_embd)?;
        let logits_buf = backend.alloc_shared_f32(config.vocab_size)?;
        Ok(Self {
            x_buf,
            q_buf,
            k_buf,
            v_buf,
            gate_buf,
            up_buf,
            ffn_act_buf,
            out_buf,
            logits_buf,
            batch_cap: 1,
            max_x,
            q_len,
            k_len,
            v_len,
            n_ff: config.n_ff,
            n_embd: config.n_embd,
        })
    }

    /// Atomically grow shared staging buffers to hold up to `required_batch`
    /// tokens concurrently for multi-token prefill GEMM.
    fn ensure_batch_cap(
        &mut self,
        backend: &MetalComputeBackend,
        required_batch: usize,
    ) -> Result<()> {
        if required_batch <= self.batch_cap {
            return Ok(());
        }
        let x_buf = backend.alloc_shared_f32(required_batch * self.max_x)?;
        let q_buf = backend.alloc_shared_f32(required_batch * self.q_len)?;
        let k_buf = backend.alloc_shared_f32(required_batch * self.k_len)?;
        let v_buf = backend.alloc_shared_f32(required_batch * self.v_len)?;
        let gate_buf = backend.alloc_shared_f32(required_batch * self.n_ff)?;
        let up_buf = backend.alloc_shared_f32(required_batch * self.n_ff)?;
        let ffn_act_buf = backend.alloc_shared_f32(required_batch * self.n_ff)?;
        let out_buf = backend.alloc_shared_f32(required_batch * self.n_embd)?;
        self.x_buf = x_buf;
        self.q_buf = q_buf;
        self.k_buf = k_buf;
        self.v_buf = v_buf;
        self.gate_buf = gate_buf;
        self.up_buf = up_buf;
        self.ffn_act_buf = ffn_act_buf;
        self.out_buf = out_buf;
        self.batch_cap = required_batch;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn matvec_qkv(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        x: &[f32],
        layer: &Gemma3LayerWeights,
        rms_eps: f32,
        q_out: &mut [f32],
        k_out: &mut [f32],
        v_out: &mut [f32],
    ) -> Result<()> {
        let n_embd = x.len();
        rms_norm_into(
            x,
            &layer.attn_norm,
            rms_eps,
            &mut self.x_buf.as_mut_slice::<f32>()?[..n_embd],
        );
        let mut enc = backend.begin_concurrent_batch()?;
        enc.encode_matvec_quant(
            layer.attn_q.qtype,
            weights,
            layer.attn_q.range.start,
            layer.attn_q.out_rows,
            layer.attn_q.in_cols,
            &self.x_buf,
            0,
            &self.q_buf,
            0,
        )?;
        enc.encode_matvec_quant(
            layer.attn_k.qtype,
            weights,
            layer.attn_k.range.start,
            layer.attn_k.out_rows,
            layer.attn_k.in_cols,
            &self.x_buf,
            0,
            &self.k_buf,
            0,
        )?;
        enc.encode_matvec_quant(
            layer.attn_v.qtype,
            weights,
            layer.attn_v.range.start,
            layer.attn_v.out_rows,
            layer.attn_v.in_cols,
            &self.x_buf,
            0,
            &self.v_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        q_out.copy_from_slice(&self.q_buf.as_slice::<f32>()?[..q_out.len()]);
        k_out.copy_from_slice(&self.k_buf.as_slice::<f32>()?[..k_out.len()]);
        v_out.copy_from_slice(&self.v_buf.as_slice::<f32>()?[..v_out.len()]);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn matvec_qkv_batch(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        batch_size: usize,
        normed_b: &[f32],
        layer: &Gemma3LayerWeights,
        q_b: &mut [f32],
        k_b: &mut [f32],
        v_b: &mut [f32],
    ) -> Result<()> {
        self.ensure_batch_cap(backend, batch_size)?;
        let x_elems = batch_size * layer.attn_q.in_cols;
        self.x_buf.as_mut_slice::<f32>()?[..x_elems].copy_from_slice(&normed_b[..x_elems]);
        let mut enc = backend.begin_concurrent_batch()?;
        enc.encode_matvec_multi_token(
            layer.attn_q.qtype,
            weights,
            layer.attn_q.range.start,
            layer.attn_q.out_rows,
            layer.attn_q.in_cols,
            batch_size,
            &self.x_buf,
            0,
            &self.q_buf,
            0,
        )?;
        enc.encode_matvec_multi_token(
            layer.attn_k.qtype,
            weights,
            layer.attn_k.range.start,
            layer.attn_k.out_rows,
            layer.attn_k.in_cols,
            batch_size,
            &self.x_buf,
            0,
            &self.k_buf,
            0,
        )?;
        enc.encode_matvec_multi_token(
            layer.attn_v.qtype,
            weights,
            layer.attn_v.range.start,
            layer.attn_v.out_rows,
            layer.attn_v.in_cols,
            batch_size,
            &self.x_buf,
            0,
            &self.v_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        let q_elems = batch_size * layer.attn_q.out_rows;
        let k_elems = batch_size * layer.attn_k.out_rows;
        let v_elems = batch_size * layer.attn_v.out_rows;
        q_b[..q_elems].copy_from_slice(&self.q_buf.as_slice::<f32>()?[..q_elems]);
        k_b[..k_elems].copy_from_slice(&self.k_buf.as_slice::<f32>()?[..k_elems]);
        v_b[..v_elems].copy_from_slice(&self.v_buf.as_slice::<f32>()?[..v_elems]);
        Ok(())
    }

    fn matvec_attn_output(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        attn_ctx: &[f32],
        layer: &Gemma3LayerWeights,
        rms_eps: f32,
        out_normed: &mut [f32],
    ) -> Result<()> {
        let o_in = attn_ctx.len();
        self.x_buf.as_mut_slice::<f32>()?[..o_in].copy_from_slice(attn_ctx);
        let mut enc = backend.begin_batch()?;
        enc.encode_matvec_quant(
            layer.attn_output.qtype,
            weights,
            layer.attn_output.range.start,
            layer.attn_output.out_rows,
            layer.attn_output.in_cols,
            &self.x_buf,
            0,
            &self.out_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        rms_norm_into(
            &self.out_buf.as_slice::<f32>()?[..layer.attn_output.out_rows],
            &layer.post_attention_norm,
            rms_eps,
            out_normed,
        );
        Ok(())
    }

    fn matvec_attn_output_batch(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        batch_size: usize,
        attn_ctx_b: &[f32],
        layer: &Gemma3LayerWeights,
        proj_b: &mut [f32],
    ) -> Result<()> {
        self.ensure_batch_cap(backend, batch_size)?;
        let o_elems = batch_size * layer.attn_output.in_cols;
        let out_elems = batch_size * layer.attn_output.out_rows;
        self.x_buf.as_mut_slice::<f32>()?[..o_elems].copy_from_slice(&attn_ctx_b[..o_elems]);
        let mut enc = backend.begin_batch()?;
        enc.encode_matvec_multi_token(
            layer.attn_output.qtype,
            weights,
            layer.attn_output.range.start,
            layer.attn_output.out_rows,
            layer.attn_output.in_cols,
            batch_size,
            &self.x_buf,
            0,
            &self.out_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        proj_b[..out_elems].copy_from_slice(&self.out_buf.as_slice::<f32>()?[..out_elems]);
        Ok(())
    }

    /// Execute the entire single-token GEGLU FFN (`[ffn_gate, ffn_up]`
    /// concurrently -> `geglu_mul` -> `ffn_down`) inside ONE Metal command
    /// buffer with zero intermediate CPU-GPU copies.
    fn fused_geglu_ffn(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        x: &[f32],
        layer: &Gemma3LayerWeights,
        rms_eps: f32,
        out_normed: &mut [f32],
    ) -> Result<()> {
        let n_embd = x.len();
        let n_ff = layer.ffn_gate.out_rows;
        rms_norm_into(
            x,
            &layer.ffn_norm,
            rms_eps,
            &mut self.x_buf.as_mut_slice::<f32>()?[..n_embd],
        );
        let mut enc = backend.begin_concurrent_batch()?;
        enc.encode_matvec_quant(
            layer.ffn_gate.qtype,
            weights,
            layer.ffn_gate.range.start,
            layer.ffn_gate.out_rows,
            layer.ffn_gate.in_cols,
            &self.x_buf,
            0,
            &self.gate_buf,
            0,
        )?;
        enc.encode_matvec_quant(
            layer.ffn_up.qtype,
            weights,
            layer.ffn_up.range.start,
            layer.ffn_up.out_rows,
            layer.ffn_up.in_cols,
            &self.x_buf,
            0,
            &self.up_buf,
            0,
        )?;
        enc.memory_barrier()?;
        enc.encode_geglu_mul(
            &self.gate_buf,
            0,
            &self.up_buf,
            0,
            &self.ffn_act_buf,
            0,
            n_ff,
        )?;
        enc.memory_barrier()?;
        enc.encode_matvec_quant(
            layer.ffn_down.qtype,
            weights,
            layer.ffn_down.range.start,
            layer.ffn_down.out_rows,
            layer.ffn_down.in_cols,
            &self.ffn_act_buf,
            0,
            &self.out_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        rms_norm_into(
            &self.out_buf.as_slice::<f32>()?[..layer.ffn_down.out_rows],
            &layer.post_ffw_norm,
            rms_eps,
            out_normed,
        );
        Ok(())
    }

    /// Execute the entire multi-token batched GEGLU FFN across `batch_size`
    /// prompt tokens inside ONE Metal command buffer.
    fn fused_geglu_ffn_batch(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        batch_size: usize,
        normed_b: &[f32],
        layer: &Gemma3LayerWeights,
        proj_b: &mut [f32],
    ) -> Result<()> {
        self.ensure_batch_cap(backend, batch_size)?;
        let x_elems = batch_size * layer.ffn_gate.in_cols;
        let ffn_elems = batch_size * layer.ffn_gate.out_rows;
        let out_elems = batch_size * layer.ffn_down.out_rows;
        self.x_buf.as_mut_slice::<f32>()?[..x_elems].copy_from_slice(&normed_b[..x_elems]);
        let mut enc = backend.begin_concurrent_batch()?;
        enc.encode_matvec_multi_token(
            layer.ffn_gate.qtype,
            weights,
            layer.ffn_gate.range.start,
            layer.ffn_gate.out_rows,
            layer.ffn_gate.in_cols,
            batch_size,
            &self.x_buf,
            0,
            &self.gate_buf,
            0,
        )?;
        enc.encode_matvec_multi_token(
            layer.ffn_up.qtype,
            weights,
            layer.ffn_up.range.start,
            layer.ffn_up.out_rows,
            layer.ffn_up.in_cols,
            batch_size,
            &self.x_buf,
            0,
            &self.up_buf,
            0,
        )?;
        enc.memory_barrier()?;
        enc.encode_geglu_mul(
            &self.gate_buf,
            0,
            &self.up_buf,
            0,
            &self.ffn_act_buf,
            0,
            ffn_elems,
        )?;
        enc.memory_barrier()?;
        enc.encode_matvec_multi_token(
            layer.ffn_down.qtype,
            weights,
            layer.ffn_down.range.start,
            layer.ffn_down.out_rows,
            layer.ffn_down.in_cols,
            batch_size,
            &self.ffn_act_buf,
            0,
            &self.out_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        proj_b[..out_elems].copy_from_slice(&self.out_buf.as_slice::<f32>()?[..out_elems]);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn matvec_logits(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        x: &[f32],
        output_norm: &[f32],
        rms_eps: f32,
        output_weight: &MatrixRef,
        logits: &mut [f32],
    ) -> Result<()> {
        let n_embd = x.len();
        rms_norm_into(
            x,
            output_norm,
            rms_eps,
            &mut self.x_buf.as_mut_slice::<f32>()?[..n_embd],
        );
        let mut enc = backend.begin_batch()?;
        enc.encode_matvec_quant(
            output_weight.qtype,
            weights,
            output_weight.range.start,
            output_weight.out_rows,
            output_weight.in_cols,
            &self.x_buf,
            0,
            &self.logits_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        logits.copy_from_slice(&self.logits_buf.as_slice::<f32>()?[..output_weight.out_rows]);
        Ok(())
    }
}

/// Pure chunk-boundary check matching `MetalWeightRegion`'s page-aligned chunk
/// geometry (`[k * chunk_cap .. min((k + 1) * chunk_cap, total_len))`).
#[inline]
fn matrix_slice_fits_single_chunk(
    start: usize,
    end: usize,
    total_len: usize,
    chunk_count: usize,
    chunk_cap: usize,
) -> bool {
    if start >= end || end > total_len {
        return false;
    }
    if chunk_count <= 1 {
        return true;
    }
    if chunk_cap == 0 {
        return false;
    }
    (start / chunk_cap) == ((end - 1) / chunk_cap)
}

/// Minimum weight byte-offset alignment required by CUDA/AMD sub-buffer
/// quantized matvec kernels (`matvec_quant_at_offset` /
/// `matvec_quant_uma_at_offset`).
#[inline]
fn gpu_qtype_offset_alignment(qtype: GgmlType) -> usize {
    match qtype {
        GgmlType::F32 => 4,
        GgmlType::F16 | GgmlType::Bf16 | GgmlType::Q8_0 | GgmlType::Q4_0 | GgmlType::Ptq1_0 => 2,
        _ => 1,
    }
}

/// Check at load / dispatch time whether `mat` is supported by `gpu`, fits
/// inside the registered weight backing, satisfies backend pointer/offset
/// alignment, and (on Metal) lies within a single `maxBufferLength` chunk so
/// chunk-straddling or misaligned tensors stay on CPU rather than erroring
/// mid-token.
fn matrix_resolvable_on_gpu(gpu: &GpuComputeExecutor, mat: &MatrixRef) -> bool {
    if !gpu.supports_qtype(mat.qtype)
        || mat.range.is_empty()
        || mat.range.end > gpu.weight_bytes()
        || u32::try_from(mat.in_cols).is_err()
        || u32::try_from(mat.out_rows).is_err()
    {
        return false;
    }
    match gpu {
        GpuComputeExecutor::Metal {
            weights, backend, ..
        } => {
            let page_size = weights.page_size().max(1);
            let max_buf = (backend.device_info().max_buffer_length as usize).max(page_size);
            let chunk_cap = (max_buf / page_size) * page_size;
            matrix_slice_fits_single_chunk(
                mat.range.start,
                mat.range.end,
                weights.byte_len(),
                weights.chunk_count(),
                chunk_cap,
            )
        }
        GpuComputeExecutor::Cuda {
            weights, backend, ..
        } => {
            let align = backend.required_weight_alignment(mat.qtype);
            mat.range.end <= weights.byte_len()
                && mat.range.start.is_multiple_of(align)
                && u64::try_from(mat.range.start)
                    .ok()
                    .and_then(|off| weights.device_ptr().checked_add(off))
                    .is_some_and(|ptr| ptr.is_multiple_of(align as u64))
        }
        GpuComputeExecutor::AmdMlir { weights, .. } => {
            let align = gpu_qtype_offset_alignment(mat.qtype);
            let base_addr = match weights {
                AmdWeightBacking::Uma(uma) => uma.device_ptr() as usize,
                AmdWeightBacking::Device(buf) => buf.device_ptr() as usize,
            };
            mat.range.end <= weights.byte_len()
                && base_addr
                    .checked_add(mat.range.start)
                    .is_some_and(|addr| addr.is_multiple_of(align))
        }
        GpuComputeExecutor::Vulkan { weights, .. } => {
            weights.can_resolve_slice(mat.qtype, mat.range.start, mat.range.len())
        }
        GpuComputeExecutor::OpenCl { .. } => {
            gpu.can_resolve_slice(mat.qtype, mat.range.start, mat.range.len())
        }
    }
}

/// Gate determining whether a projection group (`QKV`, `O`, `FFN`, or `LM head`)
/// executes on `gpu` for `batch_size` tokens.
#[inline]
fn can_dispatch_gpu_group(
    gpu: &GpuComputeExecutor,
    min_batch_ops: usize,
    batch_size: usize,
    mats: &[&MatrixRef],
) -> bool {
    if gpu.has_runtime_fallback() {
        return false;
    }
    let total_ops = mats
        .iter()
        .fold(0usize, |acc, m| acc.saturating_add(m.ops()))
        .saturating_mul(batch_size);
    total_ops >= min_batch_ops
        && mats
            .iter()
            .all(|m| gpu.supports_qtype(m.qtype) && matrix_resolvable_on_gpu(gpu, m))
}

fn record_gpu_fallback(
    gpu: &GpuComputeExecutor,
    runtime_fallback: &AtomicBool,
    warned: &mut bool,
    op: &str,
    err: &anyhow::Error,
) {
    gpu.latch_runtime_fallback();
    runtime_fallback.store(true, Ordering::Release);
    let backend = gpu.kind();
    if !*warned {
        tracing::warn!(
            backend = %backend,
            op,
            error = %err,
            "Gemma 3 GPU matvec dispatch failed; falling back cleanly to CPU SIMD"
        );
        *warned = true;
    } else {
        tracing::debug!(
            backend = %backend,
            op,
            error = %err,
            "Gemma 3 GPU matvec fallback to CPU SIMD"
        );
    }
}

fn quantize_batch_q8_into(
    acts_q8: &mut Vec<Q8_0Activation>,
    batch_size: usize,
    in_cols: usize,
    x_flat: &[f32],
) -> Result<()> {
    let x_used = &x_flat[..batch_size * in_cols];
    if acts_q8.len() < batch_size {
        acts_q8.resize_with(batch_size, Q8_0Activation::new);
    }
    for (act, x_tok) in acts_q8[..batch_size]
        .iter_mut()
        .zip(x_used.chunks_exact(in_cols))
    {
        act.quantize_into(x_tok)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn cpu_matvec_batch_with_acts(
    raw_file: &[u8],
    mat: &MatrixRef,
    batch_size: usize,
    x_flat: &[f32],
    acts_q8: &[Q8_0Activation],
    out_flat: &mut [f32],
    isa: CpuIsa,
    num_threads: usize,
) -> Result<()> {
    let w = &raw_file[mat.range.clone()];
    let x_used = &x_flat[..batch_size * mat.in_cols];
    let out_used = &mut out_flat[..batch_size * mat.out_rows];
    if batch_size <= CPU_PREFILL_BATCH_SIZE {
        let mut xs: [&[f32]; CPU_PREFILL_BATCH_SIZE] = [&[]; CPU_PREFILL_BATCH_SIZE];
        let mut outs: [&mut [f32]; CPU_PREFILL_BATCH_SIZE] = Default::default();
        for (dst, chunk) in xs[..batch_size]
            .iter_mut()
            .zip(x_used.chunks_exact(mat.in_cols))
        {
            *dst = chunk;
        }
        for (dst, chunk) in outs[..batch_size]
            .iter_mut()
            .zip(out_used.chunks_exact_mut(mat.out_rows))
        {
            *dst = chunk;
        }
        return matvec_batch_q8_0_with_acts(
            mat.qtype,
            w,
            mat.out_rows,
            mat.in_cols,
            &xs[..batch_size],
            acts_q8,
            &mut outs[..batch_size],
            isa,
            num_threads,
        );
    }
    let xs: Vec<&[f32]> = x_used.chunks_exact(mat.in_cols).collect();
    let mut outs: Vec<&mut [f32]> = out_used.chunks_exact_mut(mat.out_rows).collect();
    matvec_batch_q8_0_with_acts(
        mat.qtype,
        w,
        mat.out_rows,
        mat.in_cols,
        &xs,
        acts_q8,
        &mut outs,
        isa,
        num_threads,
    )
}

#[allow(clippy::too_many_arguments)]
fn cpu_matvec_batch(
    raw_file: &[u8],
    mat: &MatrixRef,
    batch_size: usize,
    x_flat: &[f32],
    acts_q8: &mut Vec<Q8_0Activation>,
    out_flat: &mut [f32],
    isa: CpuIsa,
    num_threads: usize,
) -> Result<()> {
    if uses_q8_0_activation(mat.qtype) {
        quantize_batch_q8_into(acts_q8, batch_size, mat.in_cols, x_flat)?;
        cpu_matvec_batch_with_acts(
            raw_file,
            mat,
            batch_size,
            x_flat,
            &acts_q8[..batch_size],
            out_flat,
            isa,
            num_threads,
        )
    } else {
        cpu_matvec_batch_with_acts(
            raw_file,
            mat,
            batch_size,
            x_flat,
            &[],
            out_flat,
            isa,
            num_threads,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_qkv_single(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    x: &[f32],
    normed_scratch: &mut [f32],
    layer: &Gemma3LayerWeights,
    rms_eps: f32,
    q_out: &mut [f32],
    k_out: &mut [f32],
    v_out: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_qkv(backend, weights, x, layer, rms_eps, q_out, k_out, v_out);
    }
    rms_norm_into(x, &layer.attn_norm, rms_eps, normed_scratch);
    let mut jobs = [
        GpuMatvecJob {
            qtype: layer.attn_q.qtype,
            byte_offset: layer.attn_q.range.start,
            out_rows: layer.attn_q.out_rows,
            in_cols: layer.attn_q.in_cols,
            x: normed_scratch,
            out: q_out,
        },
        GpuMatvecJob {
            qtype: layer.attn_k.qtype,
            byte_offset: layer.attn_k.range.start,
            out_rows: layer.attn_k.out_rows,
            in_cols: layer.attn_k.in_cols,
            x: normed_scratch,
            out: k_out,
        },
        GpuMatvecJob {
            qtype: layer.attn_v.qtype,
            byte_offset: layer.attn_v.range.start,
            out_rows: layer.attn_v.out_rows,
            in_cols: layer.attn_v.in_cols,
            x: normed_scratch,
            out: v_out,
        },
    ];
    gpu.matvec_quant_batch(&mut jobs)
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_attn_output_single(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    attn_ctx: &[f32],
    proj_scratch: &mut [f32],
    layer: &Gemma3LayerWeights,
    rms_eps: f32,
    out_normed: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_attn_output(backend, weights, attn_ctx, layer, rms_eps, out_normed);
    }
    gpu.matvec_quant(
        layer.attn_output.qtype,
        layer.attn_output.range.start,
        layer.attn_output.out_rows,
        layer.attn_output.in_cols,
        attn_ctx,
        proj_scratch,
    )?;
    rms_norm_into(
        proj_scratch,
        &layer.post_attention_norm,
        rms_eps,
        out_normed,
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn gpu_geglu_ffn_single(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    x: &[f32],
    normed_scratch: &mut [f32],
    gate_scratch: &mut [f32],
    up_scratch: &mut [f32],
    proj_scratch: &mut [f32],
    layer: &Gemma3LayerWeights,
    rms_eps: f32,
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.fused_geglu_ffn(backend, weights, x, layer, rms_eps, normed_scratch);
    }
    rms_norm_into(x, &layer.ffn_norm, rms_eps, normed_scratch);
    let mut jobs = [
        GpuMatvecJob {
            qtype: layer.ffn_gate.qtype,
            byte_offset: layer.ffn_gate.range.start,
            out_rows: layer.ffn_gate.out_rows,
            in_cols: layer.ffn_gate.in_cols,
            x: normed_scratch,
            out: gate_scratch,
        },
        GpuMatvecJob {
            qtype: layer.ffn_up.qtype,
            byte_offset: layer.ffn_up.range.start,
            out_rows: layer.ffn_up.out_rows,
            in_cols: layer.ffn_up.in_cols,
            x: normed_scratch,
            out: up_scratch,
        },
    ];
    gpu.matvec_quant_batch(&mut jobs)?;
    geglu_tanh_mul_inplace(gate_scratch, up_scratch);
    gpu.matvec_quant(
        layer.ffn_down.qtype,
        layer.ffn_down.range.start,
        layer.ffn_down.out_rows,
        layer.ffn_down.in_cols,
        gate_scratch,
        proj_scratch,
    )?;
    rms_norm_into(proj_scratch, &layer.post_ffw_norm, rms_eps, normed_scratch);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_logits_single(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    x: &[f32],
    normed_scratch: &mut [f32],
    output_norm: &[f32],
    rms_eps: f32,
    output_weight: &MatrixRef,
    logits: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_logits(
            backend,
            weights,
            x,
            output_norm,
            rms_eps,
            output_weight,
            logits,
        );
    }
    rms_norm_into(x, output_norm, rms_eps, normed_scratch);
    gpu.matvec_quant(
        output_weight.qtype,
        output_weight.range.start,
        output_weight.out_rows,
        output_weight.in_cols,
        normed_scratch,
        logits,
    )
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_qkv_batch(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    batch_size: usize,
    normed_b: &[f32],
    layer: &Gemma3LayerWeights,
    q_b: &mut [f32],
    k_b: &mut [f32],
    v_b: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_qkv_batch(backend, weights, batch_size, normed_b, layer, q_b, k_b, v_b);
    }
    let n_embd = layer.attn_q.in_cols;
    let q_dim = layer.attn_q.out_rows;
    let k_dim = layer.attn_k.out_rows;
    let v_dim = layer.attn_v.out_rows;
    if let Some((vk, vk_weights)) = gpu.as_vulkan() {
        let mut jobs = [
            super::gpu_vulkan::VulkanMultiTokenJob {
                qtype: layer.attn_q.qtype,
                byte_offset: layer.attn_q.range.start,
                out_rows: q_dim,
                in_cols: n_embd,
                out_batch: &mut q_b[..batch_size * q_dim],
            },
            super::gpu_vulkan::VulkanMultiTokenJob {
                qtype: layer.attn_k.qtype,
                byte_offset: layer.attn_k.range.start,
                out_rows: k_dim,
                in_cols: n_embd,
                out_batch: &mut k_b[..batch_size * k_dim],
            },
            super::gpu_vulkan::VulkanMultiTokenJob {
                qtype: layer.attn_v.qtype,
                byte_offset: layer.attn_v.range.start,
                out_rows: v_dim,
                in_cols: n_embd,
                out_batch: &mut v_b[..batch_size * v_dim],
            },
        ];
        return vk.matvec_quant_multi_token_batch(
            vk_weights,
            batch_size,
            &normed_b[..batch_size * n_embd],
            &mut jobs,
        );
    }
    let x_used = &normed_b[..batch_size * layer.attn_q.in_cols];
    gpu.matvec_quant_multi_token(
        layer.attn_q.qtype,
        layer.attn_q.range.start,
        layer.attn_q.out_rows,
        layer.attn_q.in_cols,
        batch_size,
        x_used,
        &mut q_b[..batch_size * layer.attn_q.out_rows],
    )?;
    gpu.matvec_quant_multi_token(
        layer.attn_k.qtype,
        layer.attn_k.range.start,
        layer.attn_k.out_rows,
        layer.attn_k.in_cols,
        batch_size,
        x_used,
        &mut k_b[..batch_size * layer.attn_k.out_rows],
    )?;
    gpu.matvec_quant_multi_token(
        layer.attn_v.qtype,
        layer.attn_v.range.start,
        layer.attn_v.out_rows,
        layer.attn_v.in_cols,
        batch_size,
        x_used,
        &mut v_b[..batch_size * layer.attn_v.out_rows],
    )?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_attn_output_batch(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    batch_size: usize,
    attn_ctx_b: &[f32],
    layer: &Gemma3LayerWeights,
    proj_b: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms
            .matvec_attn_output_batch(backend, weights, batch_size, attn_ctx_b, layer, proj_b);
    }
    gpu.matvec_quant_multi_token(
        layer.attn_output.qtype,
        layer.attn_output.range.start,
        layer.attn_output.out_rows,
        layer.attn_output.in_cols,
        batch_size,
        &attn_ctx_b[..batch_size * layer.attn_output.in_cols],
        &mut proj_b[..batch_size * layer.attn_output.out_rows],
    )
}

#[allow(clippy::too_many_arguments)]
fn gpu_geglu_ffn_batch(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    batch_size: usize,
    normed_b: &[f32],
    layer: &Gemma3LayerWeights,
    gate_b: &mut [f32],
    up_b: &mut [f32],
    proj_b: &mut [f32],
) -> Result<()> {
    let n_embd = layer.ffn_gate.in_cols;
    let n_ff = layer.ffn_gate.out_rows;
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.fused_geglu_ffn_batch(backend, weights, batch_size, normed_b, layer, proj_b);
    }
    let x_used = &normed_b[..batch_size * n_embd];
    let ffn_elems = batch_size * n_ff;
    if let Some((vk, vk_weights)) = gpu.as_vulkan() {
        let mut jobs = [
            super::gpu_vulkan::VulkanMultiTokenJob {
                qtype: layer.ffn_gate.qtype,
                byte_offset: layer.ffn_gate.range.start,
                out_rows: n_ff,
                in_cols: n_embd,
                out_batch: &mut gate_b[..ffn_elems],
            },
            super::gpu_vulkan::VulkanMultiTokenJob {
                qtype: layer.ffn_up.qtype,
                byte_offset: layer.ffn_up.range.start,
                out_rows: n_ff,
                in_cols: n_embd,
                out_batch: &mut up_b[..ffn_elems],
            },
        ];
        vk.matvec_quant_multi_token_batch(vk_weights, batch_size, x_used, &mut jobs)?;
        geglu_tanh_mul_inplace(&mut gate_b[..ffn_elems], &up_b[..ffn_elems]);
        return vk.matvec_quant_multi_token(
            layer.ffn_down.qtype,
            vk_weights,
            layer.ffn_down.range.start,
            n_embd,
            n_ff,
            batch_size,
            &gate_b[..ffn_elems],
            &mut proj_b[..batch_size * n_embd],
        );
    }
    gpu.matvec_quant_multi_token(
        layer.ffn_gate.qtype,
        layer.ffn_gate.range.start,
        n_ff,
        n_embd,
        batch_size,
        x_used,
        &mut gate_b[..ffn_elems],
    )?;
    gpu.matvec_quant_multi_token(
        layer.ffn_up.qtype,
        layer.ffn_up.range.start,
        n_ff,
        n_embd,
        batch_size,
        x_used,
        &mut up_b[..ffn_elems],
    )?;
    geglu_tanh_mul_inplace(&mut gate_b[..ffn_elems], &up_b[..ffn_elems]);
    gpu.matvec_quant_multi_token(
        layer.ffn_down.qtype,
        layer.ffn_down.range.start,
        n_embd,
        n_ff,
        batch_size,
        &gate_b[..ffn_elems],
        &mut proj_b[..batch_size * n_embd],
    )
}

/// Exact causal (full or SWA) GQA attention for one token at `pos`, backed by
/// [`crate::engine::kv_cache::PagedKvLayer::flash_attention_head`] with O(1)
/// working memory and shared identically between single-token `forward_step`
/// and batched prefill.
#[allow(clippy::too_many_arguments)]
fn compute_causal_attention_token(
    kv_cache: &mut KvCache,
    layer_idx: usize,
    pos: usize,
    n_head: usize,
    n_head_kv: usize,
    head_dim_k: usize,
    head_dim_v: usize,
    attn_scale: f32,
    attn_cap: f32,
    isa: CpuIsa,
    q: &[f32],
    k: &[f32],
    v: &[f32],
    kv_head_scratch: &mut [f32],
    attn_ctx: &mut [f32],
) -> Result<()> {
    let gqa_group = n_head / n_head_kv;
    kv_cache.append_kv(layer_idx, pos, k, v)?;

    let valid_range = kv_cache.valid_range(layer_idx, pos + 1);
    let kv_layer = kv_cache.attention_layer(layer_idx)?;
    let attn_logit_softcap = (attn_cap > 0.0).then_some(attn_cap);

    if head_dim_k == head_dim_v {
        kv_layer.flash_attention_heads(
            valid_range,
            n_head,
            &q[..n_head * head_dim_k],
            attn_scale,
            attn_logit_softcap,
            &mut attn_ctx[..n_head * head_dim_v],
            isa,
            1,
        )?;
    } else {
        for h in 0..n_head {
            let kv_h = h / gqa_group;
            let q_head = &q[h * head_dim_k..(h + 1) * head_dim_k];
            let out_head = &mut attn_ctx[h * head_dim_v..(h + 1) * head_dim_v];
            kv_layer.flash_attention_head(
                valid_range.clone(),
                kv_h,
                q_head,
                attn_scale,
                attn_logit_softcap,
                out_head,
                kv_head_scratch,
                isa,
            )?;
        }
    }
    Ok(())
}

fn resolve_metal_min_batch_ops() -> usize {
    for var in ["SELFWARE_METAL_MIN_OPS", "SELFWARE_GPU_MIN_OPS"] {
        if let Ok(raw) = std::env::var(var) {
            if let Ok(n) = raw.trim().parse::<usize>() {
                return n;
            }
        }
    }
    DEFAULT_METAL_MIN_BATCH_OPS
}

// ============================================================================
// Single-Command-Buffer Apple Metal GPU Decode & Prefill State (F16 & RotatedQ4_0)
// ============================================================================

/// Returns `true` when `SELFWARE_GEMMA3_METAL_SINGLE_CB` is not explicitly
/// disabled (`"0"`, `"false"`, `"off"`, `"no"`). Defaults to `true`.
fn gemma3_metal_single_cb_enabled() -> bool {
    match std::env::var("SELFWARE_GEMMA3_METAL_SINGLE_CB") {
        Ok(raw) => !matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        ),
        Err(_) => true,
    }
}

#[inline]
fn metal_range_within_single_chunk(
    metal: &MetalComputeBackend,
    region: &MetalWeightRegion,
    byte_offset: usize,
    byte_len: usize,
) -> bool {
    let Some(end) = byte_offset.checked_add(byte_len) else {
        return false;
    };
    let page_size = region.page_size().max(1);
    let max_buf = (metal.device_info().max_buffer_length as usize).max(page_size);
    let chunk_cap = (max_buf / page_size)
        .saturating_mul(page_size)
        .max(page_size);
    matrix_slice_fits_single_chunk(
        byte_offset,
        end,
        region.byte_len(),
        region.chunk_count(),
        chunk_cap,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gemma3MetalKvPrecision {
    F16,
    GsqQ4_0,
    RotatedQ4_0,
    RotatedQ4K2V,
    TurboQuantK3V2,
    RotatedQ2_0,
}

impl Gemma3MetalKvPrecision {
    #[inline]
    fn from_kv_precision(precision: KvPrecision) -> Self {
        match precision {
            KvPrecision::GsqQ4_0 => Self::GsqQ4_0,
            KvPrecision::RotatedQ4_0 => Self::RotatedQ4_0,
            KvPrecision::RotatedQ4K2V => Self::RotatedQ4K2V,
            KvPrecision::TurboQuantK3V2 => Self::TurboQuantK3V2,
            KvPrecision::RotatedQ2_0 => Self::RotatedQ2_0,
            KvPrecision::F32 | KvPrecision::F16 | KvPrecision::Q8_0 => Self::F16,
        }
    }

    #[inline]
    fn as_kv_precision(self) -> KvPrecision {
        match self {
            Self::F16 => KvPrecision::F16,
            Self::GsqQ4_0 => KvPrecision::GsqQ4_0,
            Self::RotatedQ4_0 => KvPrecision::RotatedQ4_0,
            Self::RotatedQ4K2V => KvPrecision::RotatedQ4K2V,
            Self::TurboQuantK3V2 => KvPrecision::TurboQuantK3V2,
            Self::RotatedQ2_0 => KvPrecision::RotatedQ2_0,
        }
    }

    #[inline]
    fn is_compressed(self) -> bool {
        !matches!(self, Self::F16)
    }

    #[inline]
    fn kv_head_bytes(self, head_dim: usize) -> (usize, usize) {
        self.as_kv_precision().kv_head_byte_sizes(head_dim)
    }
}

struct Gemma3MetalLayerKv {
    is_global: bool,
    kv_capacity: usize,
    k_buf_bytes: usize,
    v_buf_bytes: usize,
    k_cache: Option<MetalBuffer>,
    v_cache: Option<MetalBuffer>,
}

struct Gemma3MetalPrefillScratch {
    capacity_tokens: usize,
    x: MetalBuffer,
    norm: MetalBuffer,
    q: MetalBuffer,
    k: MetalBuffer,
    v: MetalBuffer,
    attn_out: MetalBuffer,
    proj: MetalBuffer,
    ffn_gate: MetalBuffer,
    ffn_up: MetalBuffer,
    ffn_hidden: MetalBuffer,
    lora_tmp: Option<MetalBuffer>,
    lora_delta: Option<MetalBuffer>,
    lora_rank_cap: usize,
    lora_delta_dim_cap: usize,
}

impl Gemma3MetalPrefillScratch {
    fn allocate(
        metal: &MetalComputeBackend,
        cfg: &Gemma3Config,
        capacity_tokens: usize,
    ) -> Result<Self> {
        let q_len = cfg.n_head * cfg.head_dim_k;
        let kv_len = cfg.n_head_kv * cfg.head_dim_k;
        Ok(Self {
            capacity_tokens,
            x: metal.alloc_shared_f32(capacity_tokens * cfg.n_embd)?,
            norm: metal.alloc_shared_f32(capacity_tokens * cfg.n_embd)?,
            q: metal.alloc_shared_f32(capacity_tokens * q_len)?,
            k: metal.alloc_shared_f32(capacity_tokens * kv_len)?,
            v: metal.alloc_shared_f32(capacity_tokens * kv_len)?,
            attn_out: metal.alloc_shared_f32(capacity_tokens * q_len)?,
            proj: metal.alloc_shared_f32(capacity_tokens * cfg.n_embd)?,
            ffn_gate: metal.alloc_shared_f32(capacity_tokens * cfg.n_ff)?,
            ffn_up: metal.alloc_shared_f32(capacity_tokens * cfg.n_ff)?,
            ffn_hidden: metal.alloc_shared_f32(capacity_tokens * cfg.n_ff)?,
            lora_tmp: None,
            lora_delta: None,
            lora_rank_cap: 0,
            lora_delta_dim_cap: 0,
        })
    }

    fn ensure_lora_scratch(
        &mut self,
        metal: &MetalComputeBackend,
        rank: usize,
        max_out_dim: usize,
    ) -> Result<()> {
        if self.lora_tmp.is_none() || self.lora_rank_cap < rank {
            self.lora_tmp = Some(metal.alloc_shared_f32(self.capacity_tokens * rank)?);
            self.lora_rank_cap = rank;
        }
        if self.lora_delta.is_none() || self.lora_delta_dim_cap < max_out_dim {
            self.lora_delta = Some(metal.alloc_shared_f32(self.capacity_tokens * max_out_dim)?);
            self.lora_delta_dim_cap = max_out_dim;
        }
        Ok(())
    }

    #[cfg(test)]
    fn allocated_bytes(&self) -> usize {
        self.x.byte_len()
            + self.norm.byte_len()
            + self.q.byte_len()
            + self.k.byte_len()
            + self.v.byte_len()
            + self.attn_out.byte_len()
            + self.proj.byte_len()
            + self.ffn_gate.byte_len()
            + self.ffn_up.byte_len()
            + self.ffn_hidden.byte_len()
    }
}

#[derive(Clone)]
struct Gemma3MetalSwaCheckpoint {
    seq_len: usize,
    token_hash: u64,
    had_swa_eviction: bool,
    /// Snapshotted raw bytes `(layer_idx, k_bytes, v_bytes)` ONLY for local SWA
    /// layers (global layers are strictly append-only and never duplicated).
    swa_layers: Vec<(usize, Vec<u8>, Vec<u8>)>,
}

#[derive(Clone)]
struct Gemma3VulkanSwaCheckpoint {
    seq_len: usize,
    token_hash: u64,
    had_swa_eviction: bool,
    /// Snapshotted raw interleaved `[K_f16 | V_f16]` bytes ONLY for local SWA layers.
    swa_layers: Vec<(usize, Vec<u8>)>,
}

#[derive(Clone)]
enum Gemma3PrefixCheckpoint {
    Cpu(KvPrefixCheckpoint),
    Metal(Gemma3MetalSwaCheckpoint),
    Vulkan(Gemma3VulkanSwaCheckpoint),
}

impl Gemma3PrefixCheckpoint {
    #[inline]
    fn seq_len(&self) -> usize {
        match self {
            Self::Cpu(c) => c.seq_len(),
            Self::Metal(c) => c.seq_len,
            Self::Vulkan(c) => c.seq_len,
        }
    }

    #[inline]
    fn token_hash(&self) -> u64 {
        match self {
            Self::Cpu(c) => c.token_hash(),
            Self::Metal(c) => c.token_hash,
            Self::Vulkan(c) => c.token_hash,
        }
    }
}

/// Persistent single-command-buffer Apple Metal GPU decode & batched prefill
/// state for Gemma 3 / FunctionGemma with lazy per-layer SWA-capped `F16` or
/// 4-bit `RotatedQ4_0` GPU KV buffers.
///
/// **CRITICAL DROP ORDER**: `metal_decode: Option<Gemma3MetalDecodeState>`
/// MUST be declared strictly BEFORE `gpu: Option<GpuComputeExecutor>` AND
/// strictly BEFORE `gguf: GgufModelFile` on [`NativeGemma3Engine`] so every
/// owned `MTLBuffer` releases prior to `MTLCommandQueue`/`MTLDevice` teardown
/// and prior to `mmap` unmap.
struct Gemma3MetalDecodeState {
    kv_precision: Gemma3MetalKvPrecision,
    layers: Vec<Gemma3MetalLayerKv>,
    x: MetalBuffer,
    norm: MetalBuffer,
    q: MetalBuffer,
    k: MetalBuffer,
    v: MetalBuffer,
    attn_out: MetalBuffer,
    proj: MetalBuffer,
    ffn_gate: MetalBuffer,
    ffn_up: MetalBuffer,
    ffn_hidden: MetalBuffer,
    logits: MetalBuffer,
    inv_freq_local: MetalBuffer,
    inv_freq_global: MetalBuffer,
    lora_tmp: Option<MetalBuffer>,
    lora_delta: Option<MetalBuffer>,
    lora_rank_cap: usize,
    lora_delta_dim_cap: usize,
    prefill: Option<Gemma3MetalPrefillScratch>,
    gpu_seq_len: usize,
    had_swa_eviction: bool,
    n_head_kv: usize,
    head_dim: usize,
}

impl Gemma3MetalDecodeState {
    #[allow(clippy::too_many_arguments)]
    fn try_new(
        metal: &MetalComputeBackend,
        weight_region: &MetalWeightRegion,
        config: &Gemma3Config,
        chosen_precision: KvPrecision,
        output_weight: &MatrixRef,
        output_norm_ref: DenseTensorRef,
        layers: &[Gemma3LayerWeights],
    ) -> Result<Option<Self>> {
        // 1. Validate architectural kernel bounds.
        if config.head_dim_k == 0
            || config.head_dim_k > 512
            || !config.head_dim_k.is_multiple_of(2)
            || config.head_dim_k != config.head_dim_v
        {
            tracing::debug!(
                head_dim_k = config.head_dim_k,
                head_dim_v = config.head_dim_v,
                "Gemma3 Metal single-CB disabled: head_dim outside GPU kernel bounds"
            );
            return Ok(None);
        }
        if config.rope_dim == 0
            || config.rope_dim > config.head_dim_k
            || !config.rope_dim.is_multiple_of(2)
        {
            tracing::debug!(
                rope_dim = config.rope_dim,
                head_dim = config.head_dim_k,
                "Gemma3 Metal single-CB disabled: invalid rope_dim"
            );
            return Ok(None);
        }
        if !config.query_pre_attn_scalar.is_finite()
            || config.query_pre_attn_scalar <= 0.0
            || !config.rms_eps.is_finite()
            || config.rms_eps <= 0.0
            || !config.rope_freq_base_global.is_finite()
            || config.rope_freq_base_global <= 0.0
            || !config.rope_freq_base_local.is_finite()
            || config.rope_freq_base_local <= 0.0
            || !config.rope_scaling_factor.is_finite()
            || config.rope_scaling_factor <= 0.0
            || !config.attn_logit_softcapping.is_finite()
            || !config.final_logit_softcapping.is_finite()
        {
            tracing::debug!(
                "Gemma3 Metal single-CB disabled: non-finite or non-positive Gemma3 scalar parameter"
            );
            return Ok(None);
        }

        // 2. Verify EVERY matrix & dense norm tensor resolves cleanly inside a
        //    single MetalWeightRegion chunk and uses a supported GPU format.
        let check_mat = |mat: &MatrixRef| -> bool {
            MetalComputeBackend::supports_qtype(mat.qtype)
                && !mat.range.is_empty()
                && u32::try_from(mat.in_cols).is_ok()
                && u32::try_from(mat.out_rows).is_ok()
                && metal_range_within_single_chunk(
                    metal,
                    weight_region,
                    mat.range.start,
                    mat.range.len(),
                )
        };
        let check_dense = |dref: DenseTensorRef| -> bool {
            dref.is_metal_dense_eligible()
                && metal_range_within_single_chunk(
                    metal,
                    weight_region,
                    dref.byte_offset,
                    dref.byte_len,
                )
        };

        if !check_mat(output_weight) || !check_dense(output_norm_ref) {
            tracing::debug!(
                "Gemma3 Metal single-CB disabled: output_weight or output_norm not single-chunk GPU eligible"
            );
            return Ok(None);
        }
        for (l, layer) in layers.iter().enumerate() {
            let ok = check_dense(layer.attn_norm_ref)
                && check_dense(layer.attn_q_norm_ref)
                && check_dense(layer.attn_k_norm_ref)
                && check_dense(layer.post_attention_norm_ref)
                && check_dense(layer.ffn_norm_ref)
                && check_dense(layer.post_ffw_norm_ref)
                && check_mat(&layer.attn_q)
                && check_mat(&layer.attn_k)
                && check_mat(&layer.attn_v)
                && check_mat(&layer.attn_output)
                && check_mat(&layer.ffn_gate)
                && check_mat(&layer.ffn_up)
                && check_mat(&layer.ffn_down);
            if !ok {
                tracing::debug!(
                    layer = l,
                    "Gemma3 Metal single-CB disabled: layer tensor not single-chunk GPU eligible"
                );
                return Ok(None);
            }
        }

        // 3. Measured per-layer GPU KV capacity & working-set check (AGENTS.md Rule 4).
        let kv_precision = Gemma3MetalKvPrecision::from_kv_precision(chosen_precision);
        let (k_head_bytes, v_head_bytes) = kv_precision.kv_head_bytes(config.head_dim_k);
        let info = metal.device_info();
        let mut gpu_layers = Vec::with_capacity(config.n_layers);
        let mut total_kv_bytes = 0u64;

        for l in 0..config.n_layers {
            let is_global = config.is_global_layer(l);
            let kv_capacity = if is_global {
                config.max_context
            } else {
                config.sliding_window.min(config.max_context)
            };
            let k_buf_bytes = kv_capacity
                .checked_mul(config.n_head_kv)
                .and_then(|n| n.checked_mul(k_head_bytes))
                .ok_or_else(|| anyhow::anyhow!("Gemma3 GPU K buffer byte size overflow"))?;
            let v_buf_bytes = kv_capacity
                .checked_mul(config.n_head_kv)
                .and_then(|n| n.checked_mul(v_head_bytes))
                .ok_or_else(|| anyhow::anyhow!("Gemma3 GPU V buffer byte size overflow"))?;
            let max_buf_bytes = k_buf_bytes.max(v_buf_bytes);
            if info.max_buffer_length > 0 && (max_buf_bytes as u64) > info.max_buffer_length {
                tracing::debug!(
                    layer = l,
                    k_buf_bytes,
                    v_buf_bytes,
                    max_buffer_length = info.max_buffer_length,
                    "Gemma3 Metal single-CB disabled: per-layer GPU KV buffer exceeds maxBufferLength"
                );
                return Ok(None);
            }
            total_kv_bytes = total_kv_bytes
                .saturating_add(k_buf_bytes as u64)
                .saturating_add(v_buf_bytes as u64);
            gpu_layers.push(Gemma3MetalLayerKv {
                is_global,
                kv_capacity,
                k_buf_bytes,
                v_buf_bytes,
                k_cache: None,
                v_cache: None,
            });
        }

        let Some(max_state_budget) = metal_single_cb_state_budget_bytes(
            info.recommended_max_working_set_bytes,
            weight_region.byte_len() as u64,
        ) else {
            tracing::debug!(
                recommended_max_working_set_bytes = info.recommended_max_working_set_bytes,
                weight_bytes = weight_region.byte_len(),
                max_context = config.max_context,
                kv_precision = %kv_precision.as_kv_precision(),
                "Gemma3 Metal single-CB disabled: working-set size unmeasured or exhausted by weights"
            );
            return Ok(None);
        };
        if total_kv_bytes > max_state_budget {
            tracing::debug!(
                total_kv_bytes,
                max_state_budget,
                max_context = config.max_context,
                kv_precision = %kv_precision.as_kv_precision(),
                "Gemma3 Metal single-CB disabled: GPU KV footprint exceeds working-set budget"
            );
            return Ok(None);
        }

        let q_len = config.n_head * config.head_dim_k;
        let kv_len = config.n_head_kv * config.head_dim_k;

        tracing::info!(
            gpu = %info.name,
            zero_copy = weight_region.is_zero_copy(),
            n_layers = config.n_layers,
            kv_precision = %kv_precision.as_kv_precision(),
            max_kv_mib = total_kv_bytes as f64 / (1024.0 * 1024.0),
            "NativeGemma3Engine activated single-command-buffer Metal GPU decode"
        );

        let half_rope = config.rope_dim / 2;
        let rope_dim_f = config.rope_dim as f64;
        let base_g = f64::from(config.rope_freq_base_global);
        let base_l = f64::from(config.rope_freq_base_local);
        let scale_g = 1.0 / f64::from(config.rope_scaling_factor);
        let inv_f_local_vec: Vec<f32> = (0..half_rope)
            .map(|i| base_l.powf(-(2.0 * i as f64) / rope_dim_f) as f32)
            .collect();
        let inv_f_global_vec: Vec<f32> = (0..half_rope)
            .map(|i| (scale_g * base_g.powf(-(2.0 * i as f64) / rope_dim_f)) as f32)
            .collect();
        let inv_freq_local = metal.upload_f32(&inv_f_local_vec)?;
        let inv_freq_global = metal.upload_f32(&inv_f_global_vec)?;

        Ok(Some(Self {
            kv_precision,
            layers: gpu_layers,
            x: metal.alloc_shared_f32(config.n_embd)?,
            norm: metal.alloc_shared_f32(config.n_embd)?,
            q: metal.alloc_shared_f32(q_len)?,
            k: metal.alloc_shared_f32(kv_len)?,
            v: metal.alloc_shared_f32(kv_len)?,
            attn_out: metal.alloc_shared_f32(q_len)?,
            proj: metal.alloc_shared_f32(config.n_embd)?,
            ffn_gate: metal.alloc_shared_f32(config.n_ff)?,
            ffn_up: metal.alloc_shared_f32(config.n_ff)?,
            ffn_hidden: metal.alloc_shared_f32(config.n_ff)?,
            logits: metal.alloc_shared_f32(config.vocab_size)?,
            inv_freq_local,
            inv_freq_global,
            lora_tmp: None,
            lora_delta: None,
            lora_rank_cap: 0,
            lora_delta_dim_cap: 0,
            prefill: None,
            gpu_seq_len: 0,
            had_swa_eviction: false,
            n_head_kv: config.n_head_kv,
            head_dim: config.head_dim_k,
        }))
    }

    fn ensure_kv_allocated(&mut self, metal: &MetalComputeBackend) -> Result<()> {
        for layer in &mut self.layers {
            if layer.k_cache.is_none() {
                layer.k_cache = Some(match self.kv_precision {
                    Gemma3MetalKvPrecision::F16 => metal
                        .alloc_shared_f16(layer.kv_capacity * self.n_head_kv * self.head_dim)?,
                    Gemma3MetalKvPrecision::GsqQ4_0
                    | Gemma3MetalKvPrecision::RotatedQ4_0
                    | Gemma3MetalKvPrecision::RotatedQ4K2V
                    | Gemma3MetalKvPrecision::TurboQuantK3V2
                    | Gemma3MetalKvPrecision::RotatedQ2_0 => {
                        metal.alloc_shared_bytes(layer.k_buf_bytes)?
                    }
                });
            }
            if layer.v_cache.is_none() {
                layer.v_cache = Some(match self.kv_precision {
                    Gemma3MetalKvPrecision::F16 => metal
                        .alloc_shared_f16(layer.kv_capacity * self.n_head_kv * self.head_dim)?,
                    Gemma3MetalKvPrecision::GsqQ4_0
                    | Gemma3MetalKvPrecision::RotatedQ4_0
                    | Gemma3MetalKvPrecision::RotatedQ4K2V
                    | Gemma3MetalKvPrecision::TurboQuantK3V2
                    | Gemma3MetalKvPrecision::RotatedQ2_0 => {
                        metal.alloc_shared_bytes(layer.v_buf_bytes)?
                    }
                });
            }
        }
        Ok(())
    }

    fn ensure_prefill_scratch(
        &mut self,
        metal: &MetalComputeBackend,
        cfg: &Gemma3Config,
        min_tokens: usize,
    ) -> Result<()> {
        let need_alloc = match &self.prefill {
            Some(pf) => pf.capacity_tokens < min_tokens,
            None => true,
        };
        if need_alloc {
            let cap = min_tokens.max(METAL_PREFILL_BATCH_SIZE);
            self.prefill = Some(Gemma3MetalPrefillScratch::allocate(metal, cfg, cap)?);
        }
        Ok(())
    }

    fn ensure_lora_scratch(
        &mut self,
        metal: &MetalComputeBackend,
        rank: usize,
        max_out_dim: usize,
    ) -> Result<()> {
        if self.lora_tmp.is_none() || self.lora_rank_cap < rank {
            self.lora_tmp = Some(metal.alloc_shared_f32(rank)?);
            self.lora_rank_cap = rank;
        }
        if self.lora_delta.is_none() || self.lora_delta_dim_cap < max_out_dim {
            self.lora_delta = Some(metal.alloc_shared_f32(max_out_dim)?);
            self.lora_delta_dim_cap = max_out_dim;
        }
        Ok(())
    }

    /// Release all lazy GPU KV buffers back to Metal UMA (reclaiming to 0 bytes)
    /// and reset sequence tracking.
    fn reset_state(&mut self) {
        for layer in &mut self.layers {
            layer.k_cache = None;
            layer.v_cache = None;
        }
        self.gpu_seq_len = 0;
        self.had_swa_eviction = false;
    }

    /// Reset logical sequence counters without releasing warm GPU KV buffers.
    fn clear_seq(&mut self) {
        self.gpu_seq_len = 0;
        self.had_swa_eviction = false;
    }

    fn record_written_pos(&mut self, max_pos: usize) {
        self.gpu_seq_len = self.gpu_seq_len.max(max_pos + 1);
        for layer in &self.layers {
            if !layer.is_global && max_pos >= layer.kv_capacity {
                self.had_swa_eviction = true;
                break;
            }
        }
    }

    fn can_truncate_prefix_losslessly(&self, target_seq_len: usize) -> bool {
        if target_seq_len > self.gpu_seq_len {
            return false;
        }
        if target_seq_len > 0
            && self
                .layers
                .iter()
                .any(|l| l.k_cache.is_none() || l.v_cache.is_none())
        {
            return false;
        }
        if target_seq_len == self.gpu_seq_len {
            return true;
        }
        if self.had_swa_eviction {
            return false;
        }
        for layer in &self.layers {
            if !layer.is_global && self.gpu_seq_len > layer.kv_capacity {
                return false;
            }
        }
        true
    }

    fn truncate(&mut self, new_seq_len: usize) {
        if new_seq_len == 0 {
            self.reset_state();
            return;
        }
        self.gpu_seq_len = self.gpu_seq_len.min(new_seq_len);
    }

    fn capture_swa_checkpoint(&self, token_hash: u64) -> Result<Gemma3MetalSwaCheckpoint> {
        let mut swa_layers = Vec::new();
        for (idx, layer) in self.layers.iter().enumerate() {
            if !layer.is_global {
                if let (Some(k_buf), Some(v_buf)) = (&layer.k_cache, &layer.v_cache) {
                    swa_layers.push((
                        idx,
                        k_buf.as_slice::<u8>()?.to_vec(),
                        v_buf.as_slice::<u8>()?.to_vec(),
                    ));
                } else if self.gpu_seq_len > 0 {
                    bail!("cannot capture Gemma3 Metal SWA checkpoint: layer {idx} KV unallocated");
                }
            }
        }
        Ok(Gemma3MetalSwaCheckpoint {
            seq_len: self.gpu_seq_len,
            token_hash,
            had_swa_eviction: self.had_swa_eviction,
            swa_layers,
        })
    }

    fn restore_swa_checkpoint(&mut self, ckpt: &Gemma3MetalSwaCheckpoint) -> Result<()> {
        ensure!(
            ckpt.seq_len <= self.gpu_seq_len,
            "cannot restore Gemma3 Metal SWA checkpoint at seq_len={} past current gpu_seq_len={}",
            ckpt.seq_len,
            self.gpu_seq_len
        );
        if ckpt.seq_len > 0 {
            for (idx, layer) in self.layers.iter().enumerate() {
                ensure!(
                    layer.k_cache.is_some() && layer.v_cache.is_some(),
                    "cannot restore Gemma3 Metal SWA checkpoint: layer {idx} KV buffer was cleared"
                );
            }
        }
        let expected_swa_count = self.layers.iter().filter(|l| !l.is_global).count();
        ensure!(
            ckpt.swa_layers.len() == expected_swa_count,
            "Gemma3 Metal SWA checkpoint layer count {} != expected {expected_swa_count}",
            ckpt.swa_layers.len()
        );
        for (idx, k_snap, v_snap) in &ckpt.swa_layers {
            let layer = self.layers.get(*idx).ok_or_else(|| {
                anyhow::anyhow!("Gemma3 Metal SWA checkpoint layer {idx} out of bounds")
            })?;
            ensure!(
                !layer.is_global,
                "Gemma3 Metal SWA checkpoint references global layer {idx}"
            );
            let k_buf = layer
                .k_cache
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("layer {idx} k_cache unallocated"))?;
            let v_buf = layer
                .v_cache
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("layer {idx} v_cache unallocated"))?;
            ensure!(
                k_buf.byte_len() == k_snap.len() && v_buf.byte_len() == v_snap.len(),
                "Gemma3 Metal SWA checkpoint byte length mismatch at layer {idx}"
            );
        }
        for (idx, k_snap, v_snap) in &ckpt.swa_layers {
            let layer = &mut self.layers[*idx];
            layer
                .k_cache
                .as_mut()
                .expect("validated allocated")
                .as_mut_slice::<u8>()?
                .copy_from_slice(k_snap);
            layer
                .v_cache
                .as_mut()
                .expect("validated allocated")
                .as_mut_slice::<u8>()?
                .copy_from_slice(v_snap);
        }
        self.gpu_seq_len = ckpt.seq_len;
        self.had_swa_eviction = ckpt.had_swa_eviction;
        Ok(())
    }

    fn kv_stats(&self, config: &Gemma3Config) -> KvCacheStats {
        let precision = self.kv_precision.as_kv_precision();
        let (k_head_bytes, v_head_bytes) = self.kv_precision.kv_head_bytes(config.head_dim_k);
        let pair_head_bytes = k_head_bytes.saturating_add(v_head_bytes);
        let mut allocated_bytes = 0usize;
        let mut logical_f32_bytes = 0usize;
        let mut swa_saved_bytes = 0usize;
        let mut pages_allocated = 0usize;

        for layer in &self.layers {
            let layer_alloc = layer
                .k_cache
                .as_ref()
                .map_or(0, MetalBuffer::byte_len)
                .saturating_add(layer.v_cache.as_ref().map_or(0, MetalBuffer::byte_len));
            allocated_bytes = allocated_bytes.saturating_add(layer_alloc);

            if layer_alloc > 0 && self.gpu_seq_len > 0 {
                let stored_slots = self.gpu_seq_len.min(layer.kv_capacity);
                pages_allocated =
                    pages_allocated.saturating_add(stored_slots.div_ceil(DEFAULT_KV_PAGE_TOKENS));
            }

            let layer_logical_f32 = self
                .gpu_seq_len
                .saturating_mul(2)
                .saturating_mul(config.n_head_kv)
                .saturating_mul(config.head_dim_k)
                .saturating_mul(std::mem::size_of::<f32>());
            logical_f32_bytes = logical_f32_bytes.saturating_add(layer_logical_f32);

            if !layer.is_global {
                let evicted = self.gpu_seq_len.saturating_sub(layer.kv_capacity);
                let saved = evicted
                    .saturating_mul(config.n_head_kv)
                    .saturating_mul(pair_head_bytes);
                swa_saved_bytes = swa_saved_bytes.saturating_add(saved);
            }
        }

        let compression_ratio = if allocated_bytes == 0 {
            1.0
        } else {
            (logical_f32_bytes as f64) / (allocated_bytes as f64)
        };

        KvCacheStats {
            precision,
            seq_len: self.gpu_seq_len,
            max_context: config.max_context,
            allocated_bytes,
            logical_f32_bytes,
            swa_saved_bytes,
            compression_ratio,
            pages_allocated,
            recurrent_state_bytes: 0,
        }
    }
}

// ============================================================================
// Single-Command-Buffer Vulkan 1.1+ GPU-Resident Decode State (Interleaved F16 KV)
// ============================================================================

/// Returns `true` when `SELFWARE_GEMMA3_VULKAN_SINGLE_CB` is not explicitly
/// disabled (`"0"`, `"false"`, `"off"`, `"no"`). Defaults to `true`.
fn gemma3_vulkan_single_cb_enabled() -> bool {
    match std::env::var("SELFWARE_GEMMA3_VULKAN_SINGLE_CB") {
        Ok(raw) => !matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "0" | "false" | "off" | "no"
        ),
        Err(_) => true,
    }
}

struct Gemma3VulkanLayerState {
    is_global: bool,
    kv_capacity: usize,
    kv_buf_bytes: usize,
    kv_cache: VulkanBuffer,
    attn_norm_off: u32,
    q_norm_off: u32,
    k_norm_off: u32,
    post_attn_norm_off: u32,
    ffn_norm_off: u32,
    post_ffw_norm_off: u32,
    q_kind: VulkanKernelKind,
    q_woff: u32,
    q_gx: u32,
    ds_q: u64,
    k_kind: VulkanKernelKind,
    k_woff: u32,
    k_gx: u32,
    ds_k: u64,
    v_kind: VulkanKernelKind,
    v_woff: u32,
    v_gx: u32,
    ds_v: u64,
    o_kind: VulkanKernelKind,
    o_woff: u32,
    o_gx: u32,
    ds_o: u64,
    gate_kind: VulkanKernelKind,
    gate_woff: u32,
    gate_gx: u32,
    ds_gate: u64,
    up_kind: VulkanKernelKind,
    up_woff: u32,
    up_gx: u32,
    ds_up: u64,
    down_kind: VulkanKernelKind,
    down_woff: u32,
    down_gx: u32,
    ds_down: u64,
    ds_k_norm_rope_kv: u64,
    ds_flash_attn: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gemma3VulkanKvPrecision {
    F16,
    GsqQ4_0,
    RotatedQ4_0,
    TurboQuantK4V2,
    RotatedQ2_0,
}

impl Gemma3VulkanKvPrecision {
    #[inline]
    fn from_kv_precision(precision: KvPrecision, head_dim: usize) -> Self {
        if !head_dim.is_multiple_of(32) {
            return Self::F16;
        }
        match precision {
            KvPrecision::GsqQ4_0 => Self::GsqQ4_0,
            KvPrecision::RotatedQ4_0 => Self::RotatedQ4_0,
            KvPrecision::RotatedQ4K2V | KvPrecision::TurboQuantK3V2 => Self::TurboQuantK4V2,
            KvPrecision::RotatedQ2_0 => Self::RotatedQ2_0,
            KvPrecision::F32 | KvPrecision::F16 | KvPrecision::Q8_0 => Self::F16,
        }
    }

    #[inline]
    fn as_kv_precision(self) -> KvPrecision {
        match self {
            Self::F16 => KvPrecision::F16,
            Self::GsqQ4_0 => KvPrecision::GsqQ4_0,
            Self::RotatedQ4_0 => KvPrecision::RotatedQ4_0,
            Self::TurboQuantK4V2 => KvPrecision::RotatedQ4K2V,
            Self::RotatedQ2_0 => KvPrecision::RotatedQ2_0,
        }
    }

    #[inline]
    fn shader_mode(self) -> u32 {
        match self {
            Self::F16 => 0,
            Self::GsqQ4_0 => 1,
            Self::RotatedQ4_0 => 2,
            Self::TurboQuantK4V2 => 3,
            Self::RotatedQ2_0 => 4,
        }
    }

    /// Number of 32-bit `u32` words per `(slot, kv_head)` storing both K and V.
    #[inline]
    fn kv_head_words(self, head_dim: usize) -> usize {
        match self {
            Self::F16 => head_dim,
            Self::GsqQ4_0 => (head_dim / 32) * 12,
            Self::RotatedQ4_0 => (head_dim / 32) * 10,
            Self::TurboQuantK4V2 => (head_dim / 32) * 8,
            Self::RotatedQ2_0 => (head_dim / 32) * 6,
        }
    }

    #[inline]
    fn kv_pair_head_bytes(self, head_dim: usize) -> usize {
        self.kv_head_words(head_dim).saturating_mul(4)
    }
}

/// Persistent single-command-buffer Vulkan 1.1+ GPU-resident decode state for
/// Gemma 3 / FunctionGemma with interleaved `F16` or compressed 4-bit GSQ /
/// TurboQuant (`GsqQ4_0`, `RotatedQ4_0`, `TurboQuantK4V2`, `RotatedQ2_0`) KV
/// ring buffers, pre-baked descriptor sets, word-unpacked 4-row `Q8_0`/`Q4_0`
/// decode kernels, and 4-byte GPU argmax readback (1 `vkQueueSubmit + vkWaitForFences`
/// per token).
///
/// **CRITICAL DROP ORDER**: `vulkan_decode: Option<Gemma3VulkanDecodeState>`
/// MUST be declared strictly BEFORE `gpu: Option<GpuComputeExecutor>` so every
/// `VulkanBuffer` and `VulkanSingleCbPool` drops before `vkDestroyDevice`.
// Owned GPU handles (`desc_pool`, `norms_f32`, activation scratch buffers) are
// kept alive here solely for RAII drop ordering while pre-baked descriptor sets
// reference their raw Vulkan handles.
#[allow(dead_code)]
struct Gemma3VulkanDecodeState {
    kv_precision: Gemma3VulkanKvPrecision,
    desc_pool: VulkanSingleCbPool,
    layers: Vec<Gemma3VulkanLayerState>,
    norms_f32: VulkanBuffer,
    x: VulkanBuffer,
    norm: VulkanBuffer,
    q: VulkanBuffer,
    k: VulkanBuffer,
    v: VulkanBuffer,
    attn_out: VulkanBuffer,
    proj: VulkanBuffer,
    ffn_gate: VulkanBuffer,
    ffn_up: VulkanBuffer,
    ffn_hidden: VulkanBuffer,
    logits: VulkanBuffer,
    argmax_pvals: VulkanBuffer,
    argmax_pids: VulkanBuffer,
    argmax_out_id: VulkanBuffer,
    output_norm_off: u32,
    lm_kind: VulkanKernelKind,
    lm_woff: u32,
    lm_gx: u32,
    ds_lm_head: u64,
    ds_rms_x_to_norm: u64,
    ds_rms_proj_to_norm: u64,
    ds_add_x_norm: u64,
    ds_geglu: u64,
    ds_q_norm_rope: u64,
    ds_softcap: u64,
    ds_argmax_p1: u64,
    ds_argmax_p2: u64,
    argmax_num_partials: u32,
    neg_ln_step_local_bits: u32,
    neg_ln_step_global_bits: u32,
    ops_scratch: Vec<VulkanSingleCbOp>,
    gpu_seq_len: usize,
    had_swa_eviction: bool,
}

impl Gemma3VulkanDecodeState {
    #[allow(clippy::too_many_arguments)]
    fn try_new(
        vk: &VulkanComputeBackend,
        weight_region: &VulkanWeightRegion,
        config: &Gemma3Config,
        chosen_precision: KvPrecision,
        output_weight: &MatrixRef,
        output_norm: &[f32],
        layers: &[Gemma3LayerWeights],
    ) -> Result<Option<Self>> {
        // 1. Validate kernel architectural invariants.
        if layers.is_empty()
            || config.head_dim_k == 0
            || config.head_dim_k > 256
            || !config.head_dim_k.is_multiple_of(2)
            || config.head_dim_k != config.head_dim_v
            || config.rope_dim != config.head_dim_k
            || config.n_head_kv == 0
            || config.n_head_kv > 255
            || config.n_head < config.n_head_kv
            || !config.n_head.is_multiple_of(config.n_head_kv)
            || (config.rope_scaling_factor - 1.0).abs() > 1e-6
            || config.attn_logit_softcapping != 0.0
            || !config.query_pre_attn_scalar.is_finite()
            || config.query_pre_attn_scalar <= 0.0
            || !config.rms_eps.is_finite()
            || config.rms_eps <= 0.0
            || !config.rope_freq_base_global.is_finite()
            || config.rope_freq_base_global <= 0.0
            || !config.rope_freq_base_local.is_finite()
            || config.rope_freq_base_local <= 0.0
            || !config.final_logit_softcapping.is_finite()
        {
            tracing::debug!(
                head_dim_k = config.head_dim_k,
                rope_dim = config.rope_dim,
                rope_scale = config.rope_scaling_factor,
                attn_cap = config.attn_logit_softcapping,
                "Gemma3 Vulkan Single-CB disabled: model geometry outside SPIR-V kernel bounds"
            );
            return Ok(None);
        }

        // 2. Verify every matrix resolves inside a single Vulkan chunk and is unguarded on this GPU.
        let check_mat = |mat: &MatrixRef| -> bool {
            vk.supports_qtype_for_device(mat.qtype)
                && weight_region.can_resolve_slice(mat.qtype, mat.range.start, mat.range.len())
                && u32::try_from(mat.in_cols).is_ok()
                && u32::try_from(mat.out_rows).is_ok()
        };
        if !check_mat(output_weight) {
            tracing::debug!(
                qtype = output_weight.qtype.name(),
                "Gemma3 Vulkan Single-CB disabled: output_weight unsupported or guarded on Vulkan GPU"
            );
            return Ok(None);
        }
        for (l, layer) in layers.iter().enumerate() {
            let ok = check_mat(&layer.attn_q)
                && check_mat(&layer.attn_k)
                && check_mat(&layer.attn_v)
                && check_mat(&layer.attn_output)
                && check_mat(&layer.ffn_gate)
                && check_mat(&layer.ffn_up)
                && check_mat(&layer.ffn_down);
            if !ok {
                tracing::debug!(
                    layer = l,
                    "Gemma3 Vulkan Single-CB disabled: layer matrix unsupported or guarded on Vulkan GPU"
                );
                return Ok(None);
            }
        }

        // 3. Validate per-layer KV ring buffer limits against Vulkan maxStorageBufferRange.
        let kv_precision =
            Gemma3VulkanKvPrecision::from_kv_precision(chosen_precision, config.head_dim_k);
        let kv_words_per_head = kv_precision.kv_head_words(config.head_dim_k);
        let max_range = vk.device_info().max_storage_buffer_range as usize;
        let mut total_kv_bytes = 0usize;
        for l in 0..config.n_layers {
            let is_global = config.is_global_layer(l);
            let kv_cap = if is_global {
                config.max_context
            } else {
                config.sliding_window.min(config.max_context)
            };
            if kv_cap == 0 || kv_cap > 0x007F_FFFF {
                return Ok(None);
            }
            let Some(kv_words) = kv_cap
                .checked_mul(config.n_head_kv)
                .and_then(|n| n.checked_mul(kv_words_per_head))
            else {
                return Ok(None);
            };
            let Some(kv_bytes) = kv_words.checked_mul(4) else {
                return Ok(None);
            };
            if max_range > 0 && kv_bytes > max_range {
                tracing::debug!(
                    layer = l,
                    kv_bytes,
                    max_range,
                    "Gemma3 Vulkan Single-CB disabled: layer KV buffer exceeds maxStorageBufferRange"
                );
                return Ok(None);
            }
            total_kv_bytes = total_kv_bytes.saturating_add(kv_bytes);
        }
        let logits_bytes = config.vocab_size.saturating_mul(4);
        if max_range > 0 && logits_bytes > max_range {
            return Ok(None);
        }

        // 4. Pack all F32 RMSNorm vectors (6 per layer + output_norm) into one compact GPU buffer.
        let mut packed_norms = Vec::with_capacity(
            config.n_layers * (4 * config.n_embd + 2 * config.head_dim_k) + config.n_embd,
        );
        let mut norm_offs = Vec::with_capacity(config.n_layers);
        for layer in layers {
            let attn_off = packed_norms.len() as u32;
            packed_norms.extend_from_slice(&layer.attn_norm);
            let q_off = packed_norms.len() as u32;
            packed_norms.extend_from_slice(&layer.attn_q_norm);
            let k_off = packed_norms.len() as u32;
            packed_norms.extend_from_slice(&layer.attn_k_norm);
            let post_attn_off = packed_norms.len() as u32;
            packed_norms.extend_from_slice(&layer.post_attention_norm);
            let ffn_off = packed_norms.len() as u32;
            packed_norms.extend_from_slice(&layer.ffn_norm);
            let post_ffw_off = packed_norms.len() as u32;
            packed_norms.extend_from_slice(&layer.post_ffw_norm);
            norm_offs.push((attn_off, q_off, k_off, post_attn_off, ffn_off, post_ffw_off));
        }
        let output_norm_off = packed_norms.len() as u32;
        packed_norms.extend_from_slice(output_norm);
        let mut norms_f32 = vk.alloc_buffer_f32(packed_norms.len())?;
        norms_f32.write_f32(&packed_norms)?;

        // 5. Allocate persistent single-token activation + GPU argmax buffers.
        let q_len = config.n_head * config.head_dim_k;
        let kv_len = config.n_head_kv * config.head_dim_k;
        let argmax_num_partials = (config.vocab_size as u32).div_ceil(1024).max(1);

        let x = vk.alloc_buffer_f32(config.n_embd)?;
        let norm = vk.alloc_buffer_f32(config.n_embd)?;
        let q = vk.alloc_buffer_f32(q_len)?;
        let k = vk.alloc_buffer_f32(kv_len)?;
        let v = vk.alloc_buffer_f32(kv_len)?;
        let attn_out = vk.alloc_buffer_f32(q_len)?;
        let proj = vk.alloc_buffer_f32(config.n_embd)?;
        let ffn_gate = vk.alloc_buffer_f32(config.n_ff)?;
        let ffn_up = vk.alloc_buffer_f32(config.n_ff)?;
        let ffn_hidden = vk.alloc_buffer_f32(config.n_ff)?;
        let logits = vk.alloc_buffer_f32(config.vocab_size)?;
        let argmax_pvals = vk.alloc_buffer_f32(argmax_num_partials as usize)?;
        let argmax_pids = vk.alloc_buffer_u32(argmax_num_partials as usize)?;
        let argmax_out_id = vk.alloc_buffer_u32(1)?;

        // 6. Create dedicated descriptor pool and pre-bake every descriptor set once.
        let max_sets = (64 + config.n_layers * 4).min(512);
        let mut desc_pool = vk.create_single_cb_pool(max_sets)?;
        let mut ds_cache: std::collections::HashMap<(u64, u64, u64, u64), u64> =
            std::collections::HashMap::new();
        let iq3s_h = vk.iq3s_grid_buffer_handle();

        let mut get_or_bake = |b0: u64, b1: u64, b2: u64, b3: u64| -> Result<u64> {
            if let Some(&ds) = ds_cache.get(&(b0, b1, b2, b3)) {
                return Ok(ds);
            }
            // SAFETY: `(b0, b1, b2, b3)` are live `VkBuffer` handles allocated from the same
            // `VkDevice` (`vk`) and retained for the full lifetime of `VulkanGemma3Workspace`
            // and `weight_region`, outliving every command-buffer submission using `ds`.
            let ds = unsafe { desc_pool.bake_desc_set(b0, b1, b2, b3)? };
            ds_cache.insert((b0, b1, b2, b3), ds);
            Ok(ds)
        };

        let resolve_mat = |mat: &MatrixRef| -> Result<(u64, VulkanKernelKind, u32, u32)> {
            let (chunk_idx, byte_off) =
                weight_region.resolve_byte_slice(mat.range.start, mat.range.len())?;
            let chunk_h = weight_region
                .chunk_buffer_handle(chunk_idx)
                .ok_or_else(|| anyhow::anyhow!("missing Vulkan weight chunk {chunk_idx}"))?;
            let w_off = if matches!(mat.qtype, GgmlType::F32) {
                byte_off / 4
            } else {
                byte_off
            };
            if let Some(r4) = VulkanKernelKind::matvec_r4_for_ggml(mat.qtype) {
                if w_off.is_multiple_of(2) && mat.in_cols.is_multiple_of(32) {
                    return Ok((chunk_h, r4, w_off, (mat.out_rows as u32).div_ceil(4)));
                }
            }
            let kind = VulkanKernelKind::matvec_for_ggml(mat.qtype).ok_or_else(|| {
                anyhow::anyhow!("unsupported Vulkan matvec qtype {}", mat.qtype.name())
            })?;
            Ok((chunk_h, kind, w_off, mat.out_rows as u32))
        };

        let ds_rms_x_to_norm = get_or_bake(
            x.raw_handle(),
            norms_f32.raw_handle(),
            norm.raw_handle(),
            iq3s_h,
        )?;
        let ds_rms_proj_to_norm = get_or_bake(
            proj.raw_handle(),
            norms_f32.raw_handle(),
            norm.raw_handle(),
            iq3s_h,
        )?;
        let ds_add_x_norm = get_or_bake(x.raw_handle(), norm.raw_handle(), x.raw_handle(), iq3s_h)?;
        let ds_geglu = get_or_bake(
            ffn_gate.raw_handle(),
            ffn_up.raw_handle(),
            ffn_hidden.raw_handle(),
            iq3s_h,
        )?;
        let ds_softcap = get_or_bake(
            logits.raw_handle(),
            norm.raw_handle(),
            norm.raw_handle(),
            iq3s_h,
        )?;
        let ds_argmax_p1 = get_or_bake(
            logits.raw_handle(),
            argmax_pvals.raw_handle(),
            argmax_pids.raw_handle(),
            iq3s_h,
        )?;
        let ds_argmax_p2 = get_or_bake(
            argmax_pvals.raw_handle(),
            argmax_pids.raw_handle(),
            argmax_out_id.raw_handle(),
            iq3s_h,
        )?;

        let (lm_chunk_h, lm_kind, lm_woff, lm_gx) = resolve_mat(output_weight)?;
        let ds_lm_head = get_or_bake(lm_chunk_h, norm.raw_handle(), logits.raw_handle(), iq3s_h)?;

        let mut vk_layers = Vec::with_capacity(config.n_layers);
        for (l, layer) in layers.iter().enumerate() {
            let is_global = config.is_global_layer(l);
            let kv_capacity = if is_global {
                config.max_context
            } else {
                config.sliding_window.min(config.max_context)
            };
            let kv_words = kv_capacity * config.n_head_kv * kv_words_per_head;
            let kv_cache = vk.alloc_buffer_u32(kv_words)?;
            let kv_buf_bytes = kv_cache.byte_len();

            let (q_ch, q_kind, q_woff, q_gx) = resolve_mat(&layer.attn_q)?;
            let (k_ch, k_kind, k_woff, k_gx) = resolve_mat(&layer.attn_k)?;
            let (v_ch, v_kind, v_woff, v_gx) = resolve_mat(&layer.attn_v)?;
            let (o_ch, o_kind, o_woff, o_gx) = resolve_mat(&layer.attn_output)?;
            let (g_ch, gate_kind, gate_woff, gate_gx) = resolve_mat(&layer.ffn_gate)?;
            let (u_ch, up_kind, up_woff, up_gx) = resolve_mat(&layer.ffn_up)?;
            let (d_ch, down_kind, down_woff, down_gx) = resolve_mat(&layer.ffn_down)?;

            let ds_q = get_or_bake(q_ch, norm.raw_handle(), q.raw_handle(), iq3s_h)?;
            let ds_k = get_or_bake(k_ch, norm.raw_handle(), k.raw_handle(), iq3s_h)?;
            let ds_v = get_or_bake(v_ch, norm.raw_handle(), v.raw_handle(), iq3s_h)?;
            let ds_o = get_or_bake(o_ch, attn_out.raw_handle(), proj.raw_handle(), iq3s_h)?;
            let ds_gate = get_or_bake(g_ch, norm.raw_handle(), ffn_gate.raw_handle(), iq3s_h)?;
            let ds_up = get_or_bake(u_ch, norm.raw_handle(), ffn_up.raw_handle(), iq3s_h)?;
            let ds_down = get_or_bake(d_ch, ffn_hidden.raw_handle(), proj.raw_handle(), iq3s_h)?;

            let ds_k_norm_rope_kv = get_or_bake(
                k.raw_handle(),
                norms_f32.raw_handle(),
                v.raw_handle(),
                kv_cache.raw_handle(),
            )?;
            let ds_flash_attn = get_or_bake(
                q.raw_handle(),
                kv_cache.raw_handle(),
                attn_out.raw_handle(),
                iq3s_h,
            )?;

            let (
                attn_norm_off,
                q_norm_off,
                k_norm_off,
                post_attn_norm_off,
                ffn_norm_off,
                post_ffw_norm_off,
            ) = norm_offs[l];
            vk_layers.push(Gemma3VulkanLayerState {
                is_global,
                kv_capacity,
                kv_buf_bytes,
                kv_cache,
                attn_norm_off,
                q_norm_off,
                k_norm_off,
                post_attn_norm_off,
                ffn_norm_off,
                post_ffw_norm_off,
                q_kind,
                q_woff,
                q_gx,
                ds_q,
                k_kind,
                k_woff,
                k_gx,
                ds_k,
                v_kind,
                v_woff,
                v_gx,
                ds_v,
                o_kind,
                o_woff,
                o_gx,
                ds_o,
                gate_kind,
                gate_woff,
                gate_gx,
                ds_gate,
                up_kind,
                up_woff,
                up_gx,
                ds_up,
                down_kind,
                down_woff,
                down_gx,
                ds_down,
                ds_k_norm_rope_kv,
                ds_flash_attn,
            });
        }

        let ds_q_norm_rope = get_or_bake(
            q.raw_handle(),
            norms_f32.raw_handle(),
            v.raw_handle(),
            vk_layers[0].kv_cache.raw_handle(),
        )?;

        let head_dim_f = config.head_dim_k as f64;
        let neg_ln_step_local =
            (-2.0 * f64::from(config.rope_freq_base_local).ln() / head_dim_f) as f32;
        let neg_ln_step_global =
            (-2.0 * f64::from(config.rope_freq_base_global).ln() / head_dim_f) as f32;

        tracing::info!(
            gpu = %vk.device_info().name,
            n_layers = config.n_layers,
            kv_precision = ?kv_precision,
            baked_desc_sets = ds_cache.len(),
            kv_mib = total_kv_bytes as f64 / (1024.0 * 1024.0),
            "NativeGemma3Engine initialized Vulkan Single-CB GPU-resident decode candidate"
        );

        Ok(Some(Self {
            kv_precision,
            desc_pool,
            layers: vk_layers,
            norms_f32,
            x,
            norm,
            q,
            k,
            v,
            attn_out,
            proj,
            ffn_gate,
            ffn_up,
            ffn_hidden,
            logits,
            argmax_pvals,
            argmax_pids,
            argmax_out_id,
            output_norm_off,
            lm_kind,
            lm_woff,
            lm_gx,
            ds_lm_head,
            ds_rms_x_to_norm,
            ds_rms_proj_to_norm,
            ds_add_x_norm,
            ds_geglu,
            ds_q_norm_rope,
            ds_softcap,
            ds_argmax_p1,
            ds_argmax_p2,
            argmax_num_partials,
            neg_ln_step_local_bits: neg_ln_step_local.to_bits(),
            neg_ln_step_global_bits: neg_ln_step_global.to_bits(),
            ops_scratch: Vec::with_capacity(config.n_layers * 32 + 16),
            gpu_seq_len: 0,
            had_swa_eviction: false,
        }))
    }

    fn clear_seq(&mut self) {
        self.gpu_seq_len = 0;
        self.had_swa_eviction = false;
    }

    fn record_written_pos(&mut self, max_pos: usize) {
        self.gpu_seq_len = self.gpu_seq_len.max(max_pos + 1);
        for layer in &self.layers {
            if !layer.is_global && max_pos >= layer.kv_capacity {
                self.had_swa_eviction = true;
                break;
            }
        }
    }

    fn can_truncate_prefix_losslessly(&self, target_seq_len: usize) -> bool {
        if target_seq_len > self.gpu_seq_len {
            return false;
        }
        if target_seq_len == self.gpu_seq_len {
            return true;
        }
        if self.had_swa_eviction {
            return false;
        }
        for layer in &self.layers {
            if !layer.is_global && self.gpu_seq_len > layer.kv_capacity {
                return false;
            }
        }
        true
    }

    fn truncate(&mut self, new_seq_len: usize) {
        if new_seq_len == 0 {
            self.clear_seq();
            return;
        }
        self.gpu_seq_len = self.gpu_seq_len.min(new_seq_len);
    }

    fn capture_swa_checkpoint(&self, token_hash: u64) -> Result<Gemma3VulkanSwaCheckpoint> {
        let mut swa_layers = Vec::new();
        for (idx, layer) in self.layers.iter().enumerate() {
            if !layer.is_global {
                let mut buf = vec![0u8; layer.kv_buf_bytes];
                layer.kv_cache.read_bytes(&mut buf)?;
                swa_layers.push((idx, buf));
            }
        }
        Ok(Gemma3VulkanSwaCheckpoint {
            seq_len: self.gpu_seq_len,
            token_hash,
            had_swa_eviction: self.had_swa_eviction,
            swa_layers,
        })
    }

    fn restore_swa_checkpoint(&mut self, ckpt: &Gemma3VulkanSwaCheckpoint) -> Result<()> {
        ensure!(
            ckpt.seq_len <= self.gpu_seq_len,
            "cannot restore Gemma3 Vulkan SWA checkpoint at seq_len={} past gpu_seq_len={}",
            ckpt.seq_len,
            self.gpu_seq_len
        );
        let expected_swa = self.layers.iter().filter(|l| !l.is_global).count();
        ensure!(
            ckpt.swa_layers.len() == expected_swa,
            "Gemma3 Vulkan SWA checkpoint layer count {} != expected {expected_swa}",
            ckpt.swa_layers.len()
        );
        for (idx, snap) in &ckpt.swa_layers {
            let layer = self.layers.get(*idx).ok_or_else(|| {
                anyhow::anyhow!("Gemma3 Vulkan SWA checkpoint layer {idx} out of bounds")
            })?;
            ensure!(!layer.is_global && layer.kv_buf_bytes == snap.len());
        }
        for (idx, snap) in &ckpt.swa_layers {
            self.layers[*idx].kv_cache.write_bytes(snap)?;
        }
        self.gpu_seq_len = ckpt.seq_len;
        self.had_swa_eviction = ckpt.had_swa_eviction;
        Ok(())
    }

    fn kv_stats(&self, config: &Gemma3Config) -> KvCacheStats {
        let mut allocated_bytes = 0usize;
        let mut logical_f32_bytes = 0usize;
        let mut swa_saved_bytes = 0usize;
        let mut pages_allocated = 0usize;
        let pair_head_bytes = self.kv_precision.kv_pair_head_bytes(config.head_dim_k);

        for layer in &self.layers {
            allocated_bytes = allocated_bytes.saturating_add(layer.kv_buf_bytes);
            if self.gpu_seq_len > 0 {
                let stored_slots = self.gpu_seq_len.min(layer.kv_capacity);
                pages_allocated =
                    pages_allocated.saturating_add(stored_slots.div_ceil(DEFAULT_KV_PAGE_TOKENS));
            }
            let layer_logical_f32 = self
                .gpu_seq_len
                .saturating_mul(2)
                .saturating_mul(config.n_head_kv)
                .saturating_mul(config.head_dim_k)
                .saturating_mul(std::mem::size_of::<f32>());
            logical_f32_bytes = logical_f32_bytes.saturating_add(layer_logical_f32);
            if !layer.is_global {
                let evicted = self.gpu_seq_len.saturating_sub(layer.kv_capacity);
                swa_saved_bytes = swa_saved_bytes.saturating_add(
                    evicted
                        .saturating_mul(config.n_head_kv)
                        .saturating_mul(pair_head_bytes),
                );
            }
        }

        let compression_ratio = if allocated_bytes == 0 {
            1.0
        } else {
            (logical_f32_bytes as f64) / (allocated_bytes as f64)
        };

        KvCacheStats {
            precision: self.kv_precision.as_kv_precision(),
            seq_len: self.gpu_seq_len,
            max_context: config.max_context,
            allocated_bytes,
            logical_f32_bytes,
            swa_saved_bytes,
            compression_ratio,
            pages_allocated,
            recurrent_state_bytes: 0,
        }
    }
}

/// Returns `true` unless `SELFWARE_OPENCL_SINGLE_QUEUE=0` disables the GPU-resident
/// OpenCL Single-Queue decode path.
fn gemma3_opencl_single_queue_enabled() -> bool {
    !matches!(
        std::env::var("SELFWARE_OPENCL_SINGLE_QUEUE")
            .ok()
            .as_deref()
            .map(str::trim),
        Some("0" | "false" | "FALSE" | "off" | "OFF")
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gemma3OpenClKvPrecision {
    F16,
    GsqQ4_0,
    RotatedQ4_0,
    TurboQuantK4V2,
    RotatedQ2_0,
    TurboQuantK3V2,
}

impl Gemma3OpenClKvPrecision {
    #[inline]
    fn from_kv_precision(precision: KvPrecision, head_dim: usize) -> Self {
        if !head_dim.is_multiple_of(32) {
            return Self::F16;
        }
        match precision {
            KvPrecision::GsqQ4_0 => Self::GsqQ4_0,
            KvPrecision::RotatedQ4_0 => Self::RotatedQ4_0,
            KvPrecision::RotatedQ4K2V => Self::TurboQuantK4V2,
            KvPrecision::RotatedQ2_0 => Self::RotatedQ2_0,
            KvPrecision::TurboQuantK3V2 => Self::TurboQuantK3V2,
            KvPrecision::F32 | KvPrecision::F16 | KvPrecision::Q8_0 => Self::F16,
        }
    }

    #[inline]
    fn as_kv_precision(self) -> KvPrecision {
        match self {
            Self::F16 => KvPrecision::F16,
            Self::GsqQ4_0 => KvPrecision::GsqQ4_0,
            Self::RotatedQ4_0 => KvPrecision::RotatedQ4_0,
            Self::TurboQuantK4V2 => KvPrecision::RotatedQ4K2V,
            Self::RotatedQ2_0 => KvPrecision::RotatedQ2_0,
            Self::TurboQuantK3V2 => KvPrecision::TurboQuantK3V2,
        }
    }

    #[inline]
    fn shader_mode(self) -> u32 {
        match self {
            Self::F16 => 0,
            Self::GsqQ4_0 => 1,
            Self::RotatedQ4_0 => 2,
            Self::TurboQuantK4V2 => 3,
            Self::RotatedQ2_0 => 4,
            Self::TurboQuantK3V2 => 5,
        }
    }

    #[inline]
    fn kv_head_words(self, head_dim: usize) -> usize {
        match self {
            Self::F16 => head_dim,
            Self::GsqQ4_0 => (head_dim / 32) * 12,
            Self::RotatedQ4_0 => (head_dim / 32) * 10,
            Self::TurboQuantK4V2 | Self::TurboQuantK3V2 => (head_dim / 32) * 8,
            Self::RotatedQ2_0 => (head_dim / 32) * 6,
        }
    }

    #[inline]
    fn kv_pair_head_bytes(self, head_dim: usize) -> usize {
        self.kv_head_words(head_dim).saturating_mul(4)
    }
}

struct Gemma3OpenClLayerState {
    is_global: bool,
    kv_cap: usize,
    kv_ring: OpenClBuffer,
    attn_norm_off: u32,
    q_norm_off: u32,
    k_norm_off: u32,
    post_attn_norm_off: Option<u32>,
    ffn_norm_off: u32,
    post_ffw_norm_off: Option<u32>,
    wq_qtype: GgmlType,
    wq_off: u32,
    wk_qtype: GgmlType,
    wk_off: u32,
    wv_qtype: GgmlType,
    wv_off: u32,
    wo_qtype: GgmlType,
    wo_off: u32,
    wgate_qtype: GgmlType,
    wgate_off: u32,
    wup_qtype: GgmlType,
    wup_off: u32,
    wdown_qtype: GgmlType,
    wdown_off: u32,
}

/// Persistent asynchronous single-command-queue OpenCL GPU-resident decode state for
/// Gemma 3 / FunctionGemma with Adreno `image2d_t` texture-cached weights and all 6
/// GSQ / TurboQuant KV modes (`0..=5`, including `TurboQuantK3V2` 3-bit K + 1-bit QJL).
///
/// **CRITICAL DROP ORDER**: `opencl_decode: Option<Gemma3OpenClDecodeState>` MUST be
/// declared strictly BEFORE `gpu: Option<GpuComputeExecutor>`.
struct Gemma3OpenClDecodeState {
    kv_precision: Gemma3OpenClKvPrecision,
    layers: Vec<Gemma3OpenClLayerState>,
    norms_f32: OpenClBuffer,
    x: OpenClBuffer,
    norm: OpenClBuffer,
    q: OpenClBuffer,
    k: OpenClBuffer,
    v: OpenClBuffer,
    attn_out: OpenClBuffer,
    proj: OpenClBuffer,
    ffn_gate: OpenClBuffer,
    ffn_up: OpenClBuffer,
    ffn_hidden: OpenClBuffer,
    logits: OpenClBuffer,
    argmax_pvals: OpenClBuffer,
    argmax_pids: OpenClBuffer,
    argmax_out_id: OpenClBuffer,
    output_norm_off: u32,
    lm_qtype: GgmlType,
    lm_off: u32,
    gpu_seq_len: usize,
    had_swa_eviction: bool,
}

impl Gemma3OpenClDecodeState {
    #[allow(clippy::too_many_arguments)]
    fn try_new(
        cl: &OpenClComputeBackend,
        weight_region: &OpenClWeightRegion,
        config: &Gemma3Config,
        chosen_precision: KvPrecision,
        output_weight: &MatrixRef,
        output_norm: &[f32],
        layers: &[Gemma3LayerWeights],
    ) -> Result<Option<Self>> {
        if layers.is_empty()
            || config.head_dim_k == 0
            || config.head_dim_k > 256
            || !config.head_dim_k.is_multiple_of(2)
            || config.head_dim_k != config.head_dim_v
            || config.rope_dim != config.head_dim_k
            || config.n_head_kv == 0
            || config.n_head_kv > 255
            || config.n_head < config.n_head_kv
            || !config.n_head.is_multiple_of(config.n_head_kv)
            || (config.rope_scaling_factor - 1.0).abs() > 1e-6
            || config.attn_logit_softcapping != 0.0
            || !config.query_pre_attn_scalar.is_finite()
            || config.query_pre_attn_scalar <= 0.0
            || !config.rms_eps.is_finite()
            || config.rms_eps <= 0.0
        {
            return Ok(None);
        }

        let check_mat = |m: &MatrixRef| -> Option<(GgmlType, u32)> {
            OpenClKernelKind::matvec_for_ggml(m.qtype)?;
            if m.range.end > weight_region.size_bytes() || m.range.start > u32::MAX as usize {
                return None;
            }
            Some((m.qtype, m.range.start as u32))
        };
        let Some((lm_qtype, lm_off)) = check_mat(output_weight) else {
            return Ok(None);
        };
        for l in layers {
            if check_mat(&l.attn_q).is_none()
                || check_mat(&l.attn_k).is_none()
                || check_mat(&l.attn_v).is_none()
                || check_mat(&l.attn_output).is_none()
                || check_mat(&l.ffn_gate).is_none()
                || check_mat(&l.ffn_up).is_none()
                || check_mat(&l.ffn_down).is_none()
                || l.attn_q_norm.is_empty()
                || l.attn_k_norm.is_empty()
            {
                return Ok(None);
            }
        }

        let kv_precision =
            Gemma3OpenClKvPrecision::from_kv_precision(chosen_precision, config.head_dim_k);
        let pair_head_bytes = kv_precision.kv_pair_head_bytes(config.head_dim_k);

        let mut norms_flat: Vec<f32> = Vec::new();
        let mut push_norm = |src: &[f32]| -> u32 {
            let off = norms_flat.len() as u32;
            norms_flat.extend_from_slice(src);
            off
        };
        let output_norm_off = push_norm(output_norm);

        let mut cl_layers = Vec::with_capacity(layers.len());
        for (l_idx, l) in layers.iter().enumerate() {
            let is_global = config.is_global_layer(l_idx);
            let kv_cap = if is_global || config.sliding_window == 0 {
                config.max_context
            } else {
                config.sliding_window.min(config.max_context)
            }
            .max(1);
            let kv_bytes = kv_cap
                .saturating_mul(config.n_head_kv)
                .saturating_mul(pair_head_bytes)
                .max(16);
            let kv_ring = cl.create_buffer(kv_bytes)?;
            let attn_norm_off = push_norm(&l.attn_norm);
            let q_norm_off = push_norm(&l.attn_q_norm);
            let k_norm_off = push_norm(&l.attn_k_norm);
            let post_attn_norm_off = if l.post_attention_norm.is_empty() {
                None
            } else {
                Some(push_norm(&l.post_attention_norm))
            };
            let ffn_norm_off = push_norm(&l.ffn_norm);
            let post_ffw_norm_off = if l.post_ffw_norm.is_empty() {
                None
            } else {
                Some(push_norm(&l.post_ffw_norm))
            };

            let (wq_qtype, wq_off) = check_mat(&l.attn_q).unwrap();
            let (wk_qtype, wk_off) = check_mat(&l.attn_k).unwrap();
            let (wv_qtype, wv_off) = check_mat(&l.attn_v).unwrap();
            let (wo_qtype, wo_off) = check_mat(&l.attn_output).unwrap();
            let (wgate_qtype, wgate_off) = check_mat(&l.ffn_gate).unwrap();
            let (wup_qtype, wup_off) = check_mat(&l.ffn_up).unwrap();
            let (wdown_qtype, wdown_off) = check_mat(&l.ffn_down).unwrap();

            cl_layers.push(Gemma3OpenClLayerState {
                is_global,
                kv_cap,
                kv_ring,
                attn_norm_off,
                q_norm_off,
                k_norm_off,
                post_attn_norm_off,
                ffn_norm_off,
                post_ffw_norm_off,
                wq_qtype,
                wq_off,
                wk_qtype,
                wk_off,
                wv_qtype,
                wv_off,
                wo_qtype,
                wo_off,
                wgate_qtype,
                wgate_off,
                wup_qtype,
                wup_off,
                wdown_qtype,
                wdown_off,
            });
        }

        let norms_f32 = cl.create_buffer(norms_flat.len() * 4)?;
        cl.write_f32(&norms_f32, &norms_flat, true)?;

        let q_dim = config.n_head * config.head_dim_k;
        let k_dim = config.n_head_kv * config.head_dim_k;
        let n_parts = config.vocab_size.div_ceil(1024).max(1);

        Ok(Some(Self {
            kv_precision,
            layers: cl_layers,
            norms_f32,
            x: cl.create_buffer(config.n_embd * 4)?,
            norm: cl.create_buffer(config.n_embd * 4)?,
            q: cl.create_buffer(q_dim * 4)?,
            k: cl.create_buffer(k_dim * 4)?,
            v: cl.create_buffer(k_dim * 4)?,
            attn_out: cl.create_buffer(q_dim * 4)?,
            proj: cl.create_buffer(config.n_embd * 4)?,
            ffn_gate: cl.create_buffer(config.n_ff * 4)?,
            ffn_up: cl.create_buffer(config.n_ff * 4)?,
            ffn_hidden: cl.create_buffer(config.n_ff * 4)?,
            logits: cl.create_buffer(config.vocab_size * 4)?,
            argmax_pvals: cl.create_buffer(n_parts * 4)?,
            argmax_pids: cl.create_buffer(n_parts * 4)?,
            argmax_out_id: cl.create_buffer(16)?,
            output_norm_off,
            lm_qtype,
            lm_off,
            gpu_seq_len: 0,
            had_swa_eviction: false,
        }))
    }

    fn clear_seq(&mut self) {
        self.gpu_seq_len = 0;
        self.had_swa_eviction = false;
    }

    fn can_truncate_prefix_losslessly(&self, target_seq_len: usize) -> bool {
        if target_seq_len > self.gpu_seq_len {
            return false;
        }
        if target_seq_len == self.gpu_seq_len {
            return true;
        }
        !self.had_swa_eviction
    }

    fn truncate(&mut self, new_seq_len: usize) {
        if new_seq_len < self.gpu_seq_len {
            self.gpu_seq_len = new_seq_len;
            if new_seq_len == 0 {
                self.had_swa_eviction = false;
            }
        }
    }

    fn kv_stats(&self, config: &Gemma3Config) -> KvCacheStats {
        let mut allocated_bytes = 0usize;
        let mut swa_saved_bytes = 0usize;
        let pair_head_bytes = self.kv_precision.kv_pair_head_bytes(config.head_dim_k);
        let logical_f32_bytes = self
            .layers
            .len()
            .saturating_mul(self.gpu_seq_len)
            .saturating_mul(config.n_head_kv)
            .saturating_mul(config.head_dim_k)
            .saturating_mul(2 * 4);
        for l in &self.layers {
            allocated_bytes = allocated_bytes.saturating_add(l.kv_ring.size_bytes());
            if !l.is_global && self.gpu_seq_len > l.kv_cap {
                let evicted = self.gpu_seq_len - l.kv_cap;
                swa_saved_bytes = swa_saved_bytes.saturating_add(
                    evicted
                        .saturating_mul(config.n_head_kv)
                        .saturating_mul(pair_head_bytes),
                );
            }
        }
        let compression_ratio = if allocated_bytes == 0 {
            1.0
        } else {
            (logical_f32_bytes as f64) / (allocated_bytes as f64)
        };
        KvCacheStats {
            precision: self.kv_precision.as_kv_precision(),
            seq_len: self.gpu_seq_len,
            max_context: config.max_context,
            allocated_bytes,
            logical_f32_bytes,
            swa_saved_bytes,
            compression_ratio,
            pages_allocated: self.layers.len(),
            recurrent_state_bytes: 0,
        }
    }
}

// ============================================================================
// Pure-Rust Gemma 3 Neural Inference Engine
// ============================================================================

/// One registered LoRA adapter paired with its optional copied Metal UMA
/// weight slab for single-CB GPU hot-swap on top of a shared 4-bit base.
struct LoadedGemma3Lora {
    // Dropped before `NativeGemma3Engine::gpu` because `lora_adapters` is
    // declared before `gpu`.
    metal_region: Option<MetalWeightRegion>,
    adapter: Gemma3LoraAdapter,
}

#[allow(clippy::too_many_arguments)]
fn encode_metal_lora_delta(
    batch: &mut MetalBatchEncoder<'_>,
    lora_region: &MetalWeightRegion,
    pair: &LoraLinearPair,
    x_buf: &MetalBuffer,
    out_buf: &MetalBuffer,
    tmp_buf: &MetalBuffer,
    delta_buf: &MetalBuffer,
) -> Result<()> {
    batch.encode_matvec_quant(
        GgmlType::F32,
        lora_region,
        pair.a_byte_offset,
        pair.rank,
        pair.in_dim,
        x_buf,
        0,
        tmp_buf,
        0,
    )?;
    batch.memory_barrier()?;
    batch.encode_matvec_quant(
        GgmlType::F32,
        lora_region,
        pair.b_byte_offset,
        pair.out_dim,
        pair.rank,
        tmp_buf,
        0,
        delta_buf,
        0,
    )?;
    batch.memory_barrier()?;
    batch.encode_scale_and_add_residual(out_buf, 0, delta_buf, 0, pair.out_dim, pair.scale)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn encode_metal_lora_delta_batch(
    batch: &mut MetalBatchEncoder<'_>,
    lora_region: &MetalWeightRegion,
    pair: &LoraLinearPair,
    batch_size: usize,
    x_buf: &MetalBuffer,
    out_buf: &MetalBuffer,
    tmp_buf: &MetalBuffer,
    delta_buf: &MetalBuffer,
) -> Result<()> {
    batch.encode_matvec_multi_token(
        GgmlType::F32,
        lora_region,
        pair.a_byte_offset,
        pair.rank,
        pair.in_dim,
        batch_size,
        x_buf,
        0,
        tmp_buf,
        0,
    )?;
    batch.memory_barrier()?;
    batch.encode_matvec_multi_token(
        GgmlType::F32,
        lora_region,
        pair.b_byte_offset,
        pair.out_dim,
        pair.rank,
        batch_size,
        tmp_buf,
        0,
        delta_buf,
        0,
    )?;
    batch.memory_barrier()?;
    batch.encode_scale_and_add_residual(
        out_buf,
        0,
        delta_buf,
        0,
        batch_size * pair.out_dim,
        pair.scale,
    )?;
    Ok(())
}

/// Pure-Rust in-process Gemma 3 neural inference engine (`EngineKind::InProcessRust`).
pub struct NativeGemma3Engine {
    // SAFETY: Rust drops struct fields strictly top-to-bottom:
    // 1. `metal_decode`, `metal_scratch`, `vulkan_decode`, `opencl_decode`, and
    //    `lora_adapters` drop all owned GPU buffers BEFORE `gpu` releases the GPU context/device.
    // 2. `gpu` MUST be declared BEFORE `gguf` so `GpuComputeExecutor`'s
    //    zero-copy weight mapping (`MetalWeightRegion` / `AmdWeightBacking::Uma`)
    //    is released BEFORE `GgufModelFile` unmaps the backing `mmap`.
    metal_decode: Option<Gemma3MetalDecodeState>,
    metal_scratch: Option<MetalScratchBuffers>,
    vulkan_decode: Option<Gemma3VulkanDecodeState>,
    opencl_decode: Option<Gemma3OpenClDecodeState>,
    lora_adapters: HashMap<String, LoadedGemma3Lora>,
    gpu: Option<GpuComputeExecutor>,
    gguf: GgufModelFile,
    active_lora_id: Option<String>,
    model_id: String,
    config: Gemma3Config,
    tokenizer: GgufTokenizer,
    cpu_isa: CpuIsa,
    gpu_min_batch_ops: usize,
    gpu_dispatches_any: bool,
    gpu_runtime_fallback: AtomicBool,
    gpu_fallback_warned: bool,
    token_embd: MatrixRef,
    output_weight: MatrixRef,
    output_norm: Vec<f32>,
    output_norm_ref: DenseTensorRef,
    layers: Vec<Gemma3LayerWeights>,
    kv_cache: KvCache,
    cached_prompt_tokens: Vec<u32>,
    cached_prefix_checkpoints: Vec<Gemma3PrefixCheckpoint>,
    pinned_prefix_checkpoint: Option<Gemma3PrefixCheckpoint>,
    token_cache: IncrementalTokenState,
    inv_freq_global: Vec<f64>,
    inv_freq_local: Vec<f64>,
    rope_cache_local: RopeTableCache,
    rope_cache_global: RopeTableCache,
    scratch: ScratchBuffers,
    prefill_scratch: PrefillBatchScratch,
    pool: MatvecPool,
    greedy_argmax_only: bool,
    last_greedy_argmax: Option<FusedGreedyOutcome>,
    router_vocab_shortlist_base: Option<Vec<u32>>,
    active_turn_shortlist: Vec<u32>,
    auto_device_selection: bool,
    last_prefill_batches_executed: usize,
    fg_grammar_vocab: std::sync::OnceLock<Option<Arc<FunctionGemmaGrammarVocab>>>,
    #[cfg(test)]
    on_prefill_batch_complete: Option<Box<dyn FnMut(usize) + Send>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FusedGreedyOutcome {
    Finite(u32),
    AllNonFinite,
}

impl FusedGreedyOutcome {
    #[inline]
    fn from_candidate(best_id: Option<u32>, vocab_size: usize) -> Self {
        match best_id {
            Some(id)
                if id != super::gguf_loader::NON_FINITE_LOGITS_HALT_ID
                    && (id as usize) < vocab_size =>
            {
                Self::Finite(id)
            }
            _ => Self::AllNonFinite,
        }
    }
}

impl NativeGemma3Engine {
    /// Load and memory-map a Gemma 3 GGUF model from `path` with a lazily paged
    /// `GsqQ4_0` (`gsq_q4_0`, <=4-bit GSQ-RCO) quantized KV cache sized up to
    /// `max_context` tokens.
    pub fn load(path: &Path, max_context: usize) -> Result<Self> {
        Self::load_with_kv(path, max_context, Some(DEFAULT_FALLBACK_KV_PRECISION))
    }

    /// Load and memory-map a Gemma 3 GGUF model from `path` with an explicit or
    /// hardware-adaptive (`None`) KV-cache precision and caller-specified
    /// `max_context`. Fails closed if `max_context` exceeds safe host RAM.
    pub fn load_with_kv(
        path: &Path,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
    ) -> Result<Self> {
        Self::load_with_kv_opts(path, max_context, kv_precision, true)
    }

    /// Load and memory-map a Gemma 3 GGUF model from `path` with explicit
    /// context-window provenance (`context_explicit`).
    pub fn load_with_kv_opts(
        path: &Path,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        context_explicit: bool,
    ) -> Result<Self> {
        let is_onnx = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("onnx"));
        let resolved_path = if is_onnx {
            crate::engine::onnx_loader::ensure_gemma3_gguf_cache_from_onnx(path)?
        } else {
            path.to_path_buf()
        };
        let gguf = GgufModelFile::open(&resolved_path)?;
        let mut engine =
            Self::from_gguf_with_kv_opts(gguf, max_context, kv_precision, context_explicit)?;
        if engine.model_id == "gemma3" {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if !stem.is_empty() {
                    engine.model_id = stem.to_string();
                }
            }
        }
        Ok(engine)
    }

    /// Build a [`NativeGemma3Engine`] from an already-parsed [`GgufModelFile`]
    /// using a lazily paged `GsqQ4_0` (`gsq_q4_0`, <=4-bit GSQ-RCO) quantized KV cache.
    pub fn from_gguf(gguf: GgufModelFile, max_context: usize) -> Result<Self> {
        Self::from_gguf_with_kv(gguf, max_context, Some(DEFAULT_FALLBACK_KV_PRECISION))
    }

    /// Build a [`NativeGemma3Engine`] from an already-parsed [`GgufModelFile`]
    /// with an explicit or hardware-adaptive (`None`) [`KvPrecision`].
    ///
    /// When `kv_precision` is `None`, queries [`probe_hardware`] and
    /// [`resolve_compressed_auto_kv_plan_with_provenance`] starting from
    /// [`DEFAULT_FALLBACK_KV_PRECISION`] (`KvPrecision::GsqQ4_0`, `gsq_q4_0`) on
    /// comfortable fits, stepping down along the sub-byte compressed ladder
    /// (`RotatedQ4_0` -> `RotatedQ4K2V` -> `TurboQuantK3V2` -> `RotatedQ2_0`) on
    /// tight RAM, and capping `max_context` rather than allowing an OOM (unless
    /// `context_explicit` is `true`).
    pub fn from_gguf_with_kv(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_opts(gguf, max_context, kv_precision, true)
    }

    pub fn from_gguf_with_kv_opts(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        context_explicit: bool,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_and_device_with_provenance(
            gguf,
            max_context,
            kv_precision,
            ComputeDevicePreference::resolve(None),
            resolve_metal_min_batch_ops(),
            gemma3_metal_single_cb_enabled(),
            context_explicit,
        )
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn from_gguf_with_kv_and_device(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        device_pref: ComputeDevicePreference,
        gpu_min_batch_ops: usize,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_and_device_inner(
            gguf,
            max_context,
            kv_precision,
            device_pref,
            gpu_min_batch_ops,
            gemma3_metal_single_cb_enabled(),
        )
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn from_gguf_with_kv_and_device_inner(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        device_pref: ComputeDevicePreference,
        gpu_min_batch_ops: usize,
        enable_metal_single_cb: bool,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_and_device_with_provenance(
            gguf,
            max_context,
            kv_precision,
            device_pref,
            gpu_min_batch_ops,
            enable_metal_single_cb,
            false,
        )
    }

    fn from_gguf_with_kv_and_device_with_provenance(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        device_pref: ComputeDevicePreference,
        gpu_min_batch_ops: usize,
        enable_metal_single_cb: bool,
        context_explicit: bool,
    ) -> Result<Self> {
        if max_context == 0 {
            bail!("gemma3 requested max_context must be > 0 (got 0)");
        }
        let mut config = Gemma3Config::from_gguf(&gguf, max_context)?;
        if let Some(train) = config.context_length_train {
            if max_context > train {
                if context_explicit {
                    bail!(
                        "Explicitly configured context_length ({max_context}) exceeds model GGUF training context ({train}) — pass `--ctx-size <= {train}` or remove the explicit override",
                    );
                }
                tracing::warn!(
                    requested_context = max_context,
                    effective_context = train,
                    "Clamping unpinned context window to model GGUF training context"
                );
            }
        }
        ensure!(
            config.head_dim_k == config.head_dim_v,
            "NativeGemma3Engine paged KvCache requires head_dim_k ({}) == head_dim_v ({})",
            config.head_dim_k,
            config.head_dim_v
        );
        let tokenizer = gguf.load_tokenizer()?;
        let cpu_isa = detect_cpu_isa();

        let token_embd =
            MatrixRef::resolve(&gguf, "token_embd.weight", config.n_embd, config.vocab_size)?;
        let output_weight = if gguf.has_tensor("output.weight") {
            MatrixRef::resolve(&gguf, "output.weight", config.n_embd, config.vocab_size)?
        } else {
            token_embd.clone()
        };
        let (output_norm, output_norm_ref) =
            load_norm_vector_with_ref(&gguf, "output_norm.weight", config.n_embd)?;

        let q_out = config.n_head * config.head_dim_k;
        let k_out = config.n_head_kv * config.head_dim_k;
        let v_out = config.n_head_kv * config.head_dim_v;
        let o_in = config.n_head * config.head_dim_v;

        let mut layers = Vec::with_capacity(config.n_layers);
        let mut layer_specs = Vec::with_capacity(config.n_layers);

        for l in 0..config.n_layers {
            let (attn_norm, attn_norm_ref) = load_norm_vector_with_ref(
                &gguf,
                &format!("blk.{l}.attn_norm.weight"),
                config.n_embd,
            )?;
            let attn_q = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.attn_q.weight"),
                config.n_embd,
                q_out,
            )?;
            let attn_k = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.attn_k.weight"),
                config.n_embd,
                k_out,
            )?;
            let attn_v = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.attn_v.weight"),
                config.n_embd,
                v_out,
            )?;
            let (attn_q_norm, attn_q_norm_ref) = load_norm_vector_with_ref(
                &gguf,
                &format!("blk.{l}.attn_q_norm.weight"),
                config.head_dim_k,
            )?;
            let (attn_k_norm, attn_k_norm_ref) = load_norm_vector_with_ref(
                &gguf,
                &format!("blk.{l}.attn_k_norm.weight"),
                config.head_dim_k,
            )?;
            let attn_output = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.attn_output.weight"),
                o_in,
                config.n_embd,
            )?;
            let (post_attention_norm, post_attention_norm_ref) = load_norm_vector_with_ref(
                &gguf,
                &format!("blk.{l}.post_attention_norm.weight"),
                config.n_embd,
            )?;
            let (ffn_norm, ffn_norm_ref) = load_norm_vector_with_ref(
                &gguf,
                &format!("blk.{l}.ffn_norm.weight"),
                config.n_embd,
            )?;
            let ffn_gate = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.ffn_gate.weight"),
                config.n_embd,
                config.n_ff,
            )?;
            let ffn_up = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.ffn_up.weight"),
                config.n_embd,
                config.n_ff,
            )?;
            let ffn_down = MatrixRef::resolve(
                &gguf,
                &format!("blk.{l}.ffn_down.weight"),
                config.n_ff,
                config.n_embd,
            )?;
            let (post_ffw_norm, post_ffw_norm_ref) = load_norm_vector_with_ref(
                &gguf,
                &format!("blk.{l}.post_ffw_norm.weight"),
                config.n_embd,
            )?;

            layers.push(Gemma3LayerWeights {
                attn_norm,
                attn_norm_ref,
                attn_q,
                attn_k,
                attn_v,
                attn_q_norm,
                attn_q_norm_ref,
                attn_k_norm,
                attn_k_norm_ref,
                attn_output,
                post_attention_norm,
                post_attention_norm_ref,
                ffn_norm,
                ffn_norm_ref,
                ffn_gate,
                ffn_up,
                ffn_down,
                post_ffw_norm,
                post_ffw_norm_ref,
            });

            if config.is_global_layer(l) {
                layer_specs.push(KvLayerSpec::full_attention(
                    l,
                    config.n_head_kv,
                    config.head_dim_k,
                ));
            } else {
                layer_specs.push(KvLayerSpec::sliding_window(
                    l,
                    config.n_head_kv,
                    config.head_dim_k,
                    config.sliding_window,
                ));
            }
        }

        let hw = probe_hardware();
        let weight_bytes = gguf.file_len() as u64;
        let (chosen_precision, effective_context) = match kv_precision {
            Some(explicit) => {
                let (capped_ctx, warn_reason) = resolve_explicit_kv_context_with_provenance(
                    &hw,
                    explicit,
                    weight_bytes,
                    gguf.is_mmap(),
                    &layer_specs,
                    config.max_context,
                    context_explicit,
                )?;
                if let Some(reason) = warn_reason {
                    tracing::warn!("Gemma3 native explicit KV sizing: {reason}");
                }
                (explicit, capped_ctx)
            }
            None => {
                let avail_mb = measured_available_ram_mb_for_auto_kv(&hw)?;
                let auto = resolve_compressed_auto_kv_plan_with_provenance(
                    avail_mb,
                    weight_bytes,
                    gguf.is_mmap(),
                    &layer_specs,
                    config.max_context,
                    DEFAULT_FALLBACK_KV_PRECISION,
                    context_explicit,
                )?;
                if auto.mmap_streaming_fallback || auto.effective_context < config.max_context {
                    tracing::warn!("Gemma3 native KV auto-sizing: {}", auto.reason);
                }
                (auto.precision, auto.effective_context)
            }
        };
        config.max_context = effective_context;
        let kv_cache = KvCache::new(layer_specs, config.max_context, chosen_precision)?;

        let half_rope = config.rope_dim / 2;
        let rope_dim_f = config.rope_dim as f64;
        let base_g = f64::from(config.rope_freq_base_global);
        let base_l = f64::from(config.rope_freq_base_local);
        let scale_g = 1.0 / f64::from(config.rope_scaling_factor);

        let inv_freq_global: Vec<f64> = (0..half_rope)
            .map(|i| scale_g * base_g.powf(-(2.0 * i as f64) / rope_dim_f))
            .collect();
        let inv_freq_local: Vec<f64> = (0..half_rope)
            .map(|i| base_l.powf(-(2.0 * i as f64) / rope_dim_f))
            .collect();

        let rope_cap = config.max_context.min(DEFAULT_ROPE_CACHE_MAX_POS);
        let rope_cache_local = RopeTableCache::new(half_rope, rope_cap);
        let rope_cache_global = RopeTableCache::new(half_rope, rope_cap);

        let pcore_threads = resolve_native_thread_count(&config);
        let all_core_threads = resolve_native_all_core_thread_count(&config);
        let scratch = ScratchBuffers::new(&config, kv_cache.required_scratch_len());
        let prefill_scratch = PrefillBatchScratch::new();
        let pool = MatvecPool::try_new(pcore_threads, all_core_threads)?;
        let model_id = config
            .model_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("gemma3")
            .to_string();

        // Initialize unified GPU executor last so earlier validation failures
        // avoid device/shader setup and drop order (`metal_decode` ->
        // `metal_scratch` -> `gpu` -> `gguf`) is guaranteed.
        //
        // Explicit Metal / CUDA / AmdMlir propagate errors fail-closed (`?`);
        // Auto tries Metal -> CUDA -> AMD -> CPU; Cpu returns Ok(None).
        //
        // SAFETY: `metal_decode`, `metal_scratch`, and `gpu` are stored strictly
        // BEFORE `gguf` in `NativeGemma3Engine`, so all owned `MTLBuffer`s and
        // zero-copy UMA mappings over `gguf.raw_bytes()` drop before `gguf`
        // unmaps the backing `mmap`. Any early `?` error below drops `gpu`
        // while `gguf` is still live.
        let mut gpu = unsafe {
            GpuComputeExecutor::try_open_for_weights_with_vulkan_single_cb_props(
                device_pref,
                gguf.raw_bytes(),
                gguf.weight_memory_properties(),
            )?
        };
        let gpu_min_batch_ops = if gpu.as_ref().is_some_and(|exec| exec.as_metal().is_none())
            && gpu_min_batch_ops == DEFAULT_METAL_MIN_BATCH_OPS
        {
            DEFAULT_VULKAN_MIN_BATCH_OPS
        } else {
            gpu_min_batch_ops
        };

        // Pre-compute whether at least ONE loaded projection actually passes
        // the GPU dispatch gate (qtype + op threshold + single-chunk slice).
        let mut gpu_dispatches_any = gpu.as_ref().is_some_and(|exec| {
            let any_layer = layers.iter().any(|layer| {
                can_dispatch_gpu_group(
                    exec,
                    gpu_min_batch_ops,
                    1,
                    &[&layer.attn_q, &layer.attn_k, &layer.attn_v],
                ) || can_dispatch_gpu_group(exec, gpu_min_batch_ops, 1, &[&layer.attn_output])
                    || can_dispatch_gpu_group(
                        exec,
                        gpu_min_batch_ops,
                        1,
                        &[&layer.ffn_gate, &layer.ffn_up, &layer.ffn_down],
                    )
            });
            any_layer || can_dispatch_gpu_group(exec, gpu_min_batch_ops, 1, &[&output_weight])
        });

        let metal_decode = if enable_metal_single_cb && gpu_dispatches_any {
            if let Some((backend, weight_region)) =
                gpu.as_ref().and_then(GpuComputeExecutor::as_metal)
            {
                match Gemma3MetalDecodeState::try_new(
                    backend,
                    weight_region,
                    &config,
                    chosen_precision,
                    &output_weight,
                    output_norm_ref,
                    &layers,
                ) {
                    Ok(state) => state,
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            "NativeGemma3Engine single-CB Metal decode init failed; falling back to per-op GPU/CPU path"
                        );
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        let vulkan_decode = if gemma3_vulkan_single_cb_enabled() {
            if let Some((vk_backend, vk_weights)) =
                gpu.as_ref().and_then(GpuComputeExecutor::as_vulkan)
            {
                match Gemma3VulkanDecodeState::try_new(
                    vk_backend,
                    vk_weights,
                    &config,
                    chosen_precision,
                    &output_weight,
                    &output_norm,
                    &layers,
                ) {
                    Ok(state) => state,
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            "NativeGemma3Engine Vulkan Single-CB init failed; falling back to CPU SIMD"
                        );
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        // In Auto mode, never retain a Vulkan executor when Single-CB decode is unavailable
        // (e.g. Adreno 840 driver quirk or oversized head_dim) so zero VkDeviceMemory is wasted.
        if device_pref == ComputeDevicePreference::Auto
            && gpu.as_ref().is_some_and(|exec| exec.as_vulkan().is_some())
            && vulkan_decode.is_none()
        {
            gpu = None;
            gpu_dispatches_any = false;
        }
        let opencl_decode = if gemma3_opencl_single_queue_enabled() {
            if let Some((cl_backend, cl_weights)) =
                gpu.as_ref().and_then(GpuComputeExecutor::as_opencl)
            {
                match Gemma3OpenClDecodeState::try_new(
                    cl_backend,
                    cl_weights,
                    &config,
                    chosen_precision,
                    &output_weight,
                    &output_norm,
                    &layers,
                ) {
                    Ok(state) => state,
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            "NativeGemma3Engine OpenCL Single-Queue init failed; falling back to CPU SIMD"
                        );
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        if device_pref == ComputeDevicePreference::Auto
            && gpu.as_ref().is_some_and(|exec| exec.as_opencl().is_some())
            && opencl_decode.is_none()
        {
            gpu = None;
            gpu_dispatches_any = false;
        }
        if vulkan_decode.is_some() || opencl_decode.is_some() {
            gpu_dispatches_any = true;
        }

        let metal_scratch = if gpu_dispatches_any && metal_decode.is_none() {
            if let Some((backend, _)) = gpu.as_ref().and_then(GpuComputeExecutor::as_metal) {
                match MetalScratchBuffers::new(backend, &config) {
                    Ok(ms) => Some(ms),
                    Err(err) => {
                        if device_pref == ComputeDevicePreference::Metal {
                            return Err(err).context(
                                "failed to allocate Metal shared scratch buffers for Gemma 3",
                            );
                        }
                        tracing::warn!(
                            error = %err,
                            "Metal scratch buffer allocation failed for Gemma 3; using per-call staging"
                        );
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        let mut engine = Self {
            metal_decode,
            metal_scratch,
            vulkan_decode,
            opencl_decode,
            lora_adapters: HashMap::new(),
            gpu,
            gguf,
            active_lora_id: None,
            model_id,
            config,
            tokenizer,
            cpu_isa,
            gpu_min_batch_ops,
            gpu_dispatches_any,
            gpu_runtime_fallback: AtomicBool::new(false),
            gpu_fallback_warned: false,
            token_embd,
            output_weight,
            output_norm,
            output_norm_ref,
            layers,
            kv_cache,
            cached_prompt_tokens: Vec::new(),
            cached_prefix_checkpoints: Vec::new(),
            pinned_prefix_checkpoint: None,
            token_cache: IncrementalTokenState::default(),
            inv_freq_global,
            inv_freq_local,
            rope_cache_local,
            rope_cache_global,
            scratch,
            prefill_scratch,
            pool,
            greedy_argmax_only: false,
            last_greedy_argmax: None,
            router_vocab_shortlist_base: None,
            active_turn_shortlist: Vec::new(),
            auto_device_selection: device_pref == ComputeDevicePreference::Auto,
            last_prefill_batches_executed: 0,
            fg_grammar_vocab: std::sync::OnceLock::new(),
            #[cfg(test)]
            on_prefill_batch_complete: None,
        };

        let mut best_auto_ms: Option<f64> = None;
        if engine.vulkan_decode.is_some() {
            best_auto_ms = engine.verify_and_gate_vulkan_single_cb(device_pref)?;
        }
        if engine.opencl_decode.is_some() {
            engine.verify_and_gate_opencl_single_queue(device_pref, best_auto_ms)?;
        } else if device_pref == ComputeDevicePreference::Auto
            && engine.metal_decode.is_none()
            && gemma3_opencl_single_queue_enabled()
            && !matches!(
                engine.gpu.as_ref().map(GpuComputeExecutor::kind),
                Some(ComputeBackendKind::NvidiaCuda | ComputeBackendKind::AmdMlirHip)
            )
        {
            // Live 3-way hardware race (CPU SIMD vs Vulkan Single-CB vs OpenCL Single-Queue):
            // On Android phones exposing OpenCL (Adreno image2d_t, PowerVR, Mali), verify
            // OpenCL parity & race 3 decode steps against the current winner (CPU or Vulkan).
            engine.try_race_opencl_single_queue_in_auto(chosen_precision, best_auto_ms);
        }

        if let Some(exec) = &engine.gpu {
            tracing::info!(
                backend = %exec.kind(),
                gpu = %exec.device_name(),
                zero_copy = exec.is_zero_copy(),
                min_batch_ops = engine.gpu_min_batch_ops,
                dispatches_any = engine.gpu_dispatches_any,
                metal_single_cb = engine.metal_decode.is_some(),
                vulkan_single_cb = engine.vulkan_decode.is_some(),
                opencl_single_queue = engine.opencl_decode.is_some(),
                "initialized GPU compute executor for NativeGemma3Engine"
            );
        }

        Ok(engine)
    }

    pub fn config(&self) -> &Gemma3Config {
        &self.config
    }

    pub fn tokenizer(&self) -> &GgufTokenizer {
        &self.tokenizer
    }

    pub fn cpu_isa(&self) -> CpuIsa {
        self.cpu_isa
    }

    /// Number of CPU worker threads (including Thread 0) active in the decode pool.
    pub fn num_cpu_threads(&self) -> usize {
        self.pool.num_threads
    }

    /// Configure an optional base vocabulary shortlist of token IDs for greedy
    /// (`temperature <= 0.0`) CPU `lm_head` decoding. On every greedy turn, the
    /// active shortlist is dynamically unioned with the current prompt's unique
    /// token IDs so user-supplied identifiers/numbers remain copyable.
    pub fn set_router_vocab_shortlist(&mut self, mut base_ids: Vec<u32>) {
        let vocab_limit = self.config.vocab_size as u32;
        base_ids.retain(|&id| id < vocab_limit);
        base_ids.sort_unstable();
        base_ids.dedup();
        self.router_vocab_shortlist_base = if base_ids.is_empty() {
            None
        } else {
            Some(base_ids)
        };
        // In Auto mode, once a router installs a compact vocab shortlist, re-race any active
        // Vulkan/OpenCL GPU backend apples-to-apples against CPU SIMD WITH the shortlist active
        // (GPU body + 2.5 KiB norm readback + CPU shortlist vs CPU SIMD body + CPU shortlist)
        // so high-IPC mobile CPUs (e.g. Snapdragon 8 Elite Gen 5) are never held back by
        // unshortlisted GPU LM-head race bias.
        if self.auto_device_selection
            && self.router_vocab_shortlist_base.is_some()
            && (self.vulkan_decode.is_some() || self.opencl_decode.is_some())
            && self.config.max_context >= 4
        {
            self.recheck_auto_gpu_for_shortlist();
        }
    }

    /// Apples-to-apples 3-step shortlisted decode speed gate when `set_router_vocab_shortlist`
    /// activates on an `Auto`-selected Vulkan or OpenCL engine.
    fn recheck_auto_gpu_for_shortlist(&mut self) {
        let Some(base) = self.router_vocab_shortlist_base.as_ref() else {
            return;
        };
        let bos_id = self
            .tokenizer
            .bos_id
            .min(self.config.vocab_size.saturating_sub(1) as u32);
        let probe_toks = [
            bos_id,
            (bos_id + 1) % (self.config.vocab_size as u32),
            (bos_id + 2) % (self.config.vocab_size as u32),
            (bos_id + 3) % (self.config.vocab_size as u32),
        ];
        self.active_turn_shortlist.clear();
        self.active_turn_shortlist.extend_from_slice(base);
        self.reset_kv();

        let is_opencl = self.opencl_decode.is_some();
        let gpu_name = self
            .gpu
            .as_ref()
            .map(|g| g.device_name().to_string())
            .unwrap_or_else(|| "gpu".to_string());

        // Time 3 GPU shortlisted steps (body + 2.5 KiB norm readback + CPU shortlist argmax).
        self.greedy_argmax_only = true;
        let warm_ok = if is_opencl {
            self.forward_step_opencl_single_queue(probe_toks[0], 0, false, false)
                .is_ok()
        } else {
            self.forward_step_vulkan_single_cb(probe_toks[0], 0, false, false)
                .is_ok()
        };
        let gpu_t0 = Instant::now();
        let mut gpu_ok = warm_ok;
        if gpu_ok {
            for s in 0..3usize {
                let step_res = if is_opencl {
                    self.forward_step_opencl_single_queue(probe_toks[s + 1], s + 1, true, false)
                } else {
                    self.forward_step_vulkan_single_cb(probe_toks[s + 1], s + 1, true, false)
                };
                if step_res.is_err() {
                    gpu_ok = false;
                    break;
                }
            }
        }
        let gpu_ms = gpu_t0.elapsed().as_secs_f64() * 1000.0;

        // Time 3 CPU SIMD shortlisted steps (P-core pinned).
        let saved_vk = self.vulkan_decode.take();
        let saved_cl = self.opencl_decode.take();
        let saved_disp = self.gpu_dispatches_any;
        self.gpu_dispatches_any = false;
        self.kv_cache.clear();
        let _pin = MobilePcorePinGuard::enter();
        let _ = self.forward_step(probe_toks[0], 0, false);
        let cpu_t0 = Instant::now();
        let mut cpu_ok = true;
        for s in 0..3usize {
            if self.forward_step(probe_toks[s + 1], s + 1, true).is_err() {
                cpu_ok = false;
                break;
            }
        }
        let cpu_ms = cpu_t0.elapsed().as_secs_f64() * 1000.0;
        self.greedy_argmax_only = false;
        self.last_greedy_argmax = None;
        self.active_turn_shortlist.clear();
        self.kv_cache.clear();
        self.vulkan_decode = saved_vk;
        self.opencl_decode = saved_cl;
        self.gpu_dispatches_any = saved_disp;

        if !gpu_ok || (cpu_ok && cpu_ms <= gpu_ms) {
            tracing::info!(
                gpu = %gpu_name,
                gpu_shortlist_3tok_ms = format_args!("{gpu_ms:.2}"),
                cpu_shortlist_3tok_ms = format_args!("{cpu_ms:.2}"),
                "Gemma3 shortlist speed gate: CPU SIMD beat GPU on shortlisted routing; releasing GPU buffers"
            );
            // CRITICAL DROP ORDER: drop decode buffers BEFORE device (`self.gpu`)!
            self.vulkan_decode = None;
            self.opencl_decode = None;
            self.gpu = None;
            self.gpu_dispatches_any = false;
        } else {
            tracing::info!(
                gpu = %gpu_name,
                gpu_shortlist_3tok_ms = format_args!("{gpu_ms:.2}"),
                cpu_shortlist_3tok_ms = format_args!("{cpu_ms:.2}"),
                speedup = format_args!("{:.2}x", cpu_ms / gpu_ms.max(0.01)),
                "Gemma3 shortlist speed gate: GPU + 2.5 KiB norm shortlist beat CPU SIMD and stays ACTIVE"
            );
        }
        self.reset_kv();
    }

    /// Disable any active vocabulary shortlist (always evaluate full `vocab_size`).
    pub fn clear_router_vocab_shortlist(&mut self) {
        self.router_vocab_shortlist_base = None;
        self.active_turn_shortlist.clear();
    }

    /// Active pure-Rust compute execution backend.
    ///
    /// Returns the live GPU backend kind **only** when a GPU executor is active
    /// and at least one loaded projection passes the GPU dispatch gate;
    /// otherwise honestly reports [`ComputeBackendKind::CpuSimd`]
    /// (`AGENTS.md` Rule 3).
    pub fn compute_backend(&self) -> ComputeBackendKind {
        if self.gpu_runtime_fallback.load(Ordering::Acquire) {
            return ComputeBackendKind::CpuSimd;
        }
        // When a LoRA adapter is active, only Apple Metal single-CB executes
        // GPU LoRA deltas; all other paths fall back honestly to exact CPU LoRA.
        if self.active_lora_id.is_some() {
            if self.uses_metal_single_cb() {
                return ComputeBackendKind::AppleMetal;
            }
            return ComputeBackendKind::CpuSimd;
        }
        if self.metal_decode.is_some()
            || self.vulkan_decode.is_some()
            || self.opencl_decode.is_some()
            || self.gpu_dispatches_any
        {
            if let Some(gpu) = &self.gpu {
                if !gpu.has_runtime_fallback() {
                    return gpu.kind();
                }
            }
        }
        ComputeBackendKind::CpuSimd
    }

    /// Returns `true` when the single-command-buffer full-GPU Metal decode and
    /// batched prefill pipeline is active.
    pub fn uses_metal_single_cb(&self) -> bool {
        if self.gpu_runtime_fallback.load(Ordering::Acquire)
            || self.metal_decode.is_none()
            || !self.gpu.as_ref().is_some_and(|g| !g.has_runtime_fallback())
        {
            return false;
        }
        if let Some(active_id) = self.active_lora_id.as_deref() {
            return self
                .lora_adapters
                .get(active_id)
                .is_some_and(|loaded| loaded.metal_region.is_some());
        }
        true
    }

    /// Returns `true` when the single-command-buffer full-GPU Vulkan 1.1+ decode
    /// pipeline is active (1 `vkQueueSubmit` per token, GPU-resident KV cache).
    pub fn uses_vulkan_single_cb(&self) -> bool {
        self.active_lora_id.is_none()
            && !self.gpu_runtime_fallback.load(Ordering::Acquire)
            && self.vulkan_decode.is_some()
            && self.gpu.as_ref().is_some_and(|g| !g.has_runtime_fallback())
    }

    /// Returns `true` when the asynchronous single-command-queue OpenCL 1.2+ decode
    /// pipeline (with Adreno `image2d_t` texture cache & GSQ/TurboQuant KV) is active.
    pub fn uses_opencl_single_queue(&self) -> bool {
        self.active_lora_id.is_none()
            && !self.gpu_runtime_fallback.load(Ordering::Acquire)
            && self.opencl_decode.is_some()
            && self.gpu.as_ref().is_some_and(|g| !g.has_runtime_fallback())
    }

    /// Gemma 3 tensor geometry used for fail-closed LoRA adapter validation.
    pub fn lora_geometry(&self) -> Gemma3LoraGeometry {
        Gemma3LoraGeometry {
            n_layers: self.config.n_layers,
            n_embd: self.config.n_embd,
            q_dim: self.config.n_head * self.config.head_dim_k,
            kv_dim: self.config.n_head_kv * self.config.head_dim_k,
            o_in_dim: self.config.n_head * self.config.head_dim_v,
            n_ff: self.config.n_ff,
        }
    }

    /// Load, validate fail-closed, and register a hot-swappable MLX LoRA adapter
    /// directory (`adapter_config.json` + `adapters.safetensors`) on top of the
    /// shared read-only base weights.
    pub fn register_lora_adapter_dir(
        &mut self,
        adapter_id: &str,
        dir: &Path,
    ) -> Result<LoraAdapterSummary> {
        let adapter = Gemma3LoraAdapter::load_mlx_dir(adapter_id, dir, self.lora_geometry())?;
        ensure!(
            !self.lora_adapters.contains_key(&adapter.adapter_id),
            "LoRA adapter `{}` is already registered",
            adapter.adapter_id
        );
        let metal_region = if self.metal_decode.is_some() {
            if let Some((metal, _)) = self.gpu.as_ref().and_then(GpuComputeExecutor::as_metal) {
                Some(
                    metal
                        .register_weight_bytes_copied(&adapter.packed_f32_bytes)
                        .with_context(|| {
                            format!(
                                "failed uploading LoRA adapter `{}` weights to Apple Metal",
                                adapter.adapter_id
                            )
                        })?,
                )
            } else {
                None
            }
        } else {
            None
        };
        if self.scratch.lora_tmp.len() < adapter.rank {
            self.scratch.lora_tmp.resize(adapter.rank, 0.0);
        }
        let summary = adapter.summary();
        tracing::info!(
            adapter_id = %summary.adapter_id,
            sha256 = %summary.sha256,
            rank = summary.rank,
            scale = summary.scale,
            tensors = summary.tensor_count,
            weight_mib = summary.weight_bytes as f64 / (1024.0 * 1024.0),
            metal_uploaded = metal_region.is_some(),
            "registered hot-swappable LoRA adapter on NativeGemma3Engine"
        );
        self.lora_adapters.insert(
            adapter.adapter_id.clone(),
            LoadedGemma3Lora {
                metal_region,
                adapter,
            },
        );
        Ok(summary)
    }

    /// Activate a previously registered LoRA adapter (`Some(id)`) or restore
    /// pure base weights (`None`), resetting the KV/prefix cache whenever the
    /// active adapter changes so cached hidden states never leak across adapters.
    pub fn set_active_lora_adapter(
        &mut self,
        adapter_id: Option<&str>,
    ) -> Result<Option<LoraAdapterSummary>> {
        if let Some(id) = adapter_id {
            ensure!(
                self.lora_adapters.contains_key(id),
                "unknown LoRA adapter `{id}` (registered: {:?})",
                self.loaded_lora_adapters()
                    .into_iter()
                    .map(|a| a.adapter_id)
                    .collect::<Vec<_>>()
            );
        }
        let changed = self.active_lora_id.as_deref() != adapter_id;
        if changed {
            self.reset_kv();
            self.active_lora_id = adapter_id.map(str::to_string);
        }
        Ok(self
            .active_lora_id
            .as_deref()
            .and_then(|id| self.lora_adapters.get(id))
            .map(|loaded| loaded.adapter.summary()))
    }

    /// Currently active hot-swapped LoRA adapter summary (`None` = base weights).
    pub fn active_lora_adapter(&self) -> Option<LoraAdapterSummary> {
        self.active_lora_id
            .as_deref()
            .and_then(|id| self.lora_adapters.get(id))
            .map(|loaded| loaded.adapter.summary())
    }

    /// Deterministically sorted summaries of all registered LoRA adapters.
    pub fn loaded_lora_adapters(&self) -> Vec<LoraAdapterSummary> {
        let mut list: Vec<LoraAdapterSummary> = self
            .lora_adapters
            .values()
            .map(|loaded| loaded.adapter.summary())
            .collect();
        list.sort_by(|a, b| a.adapter_id.cmp(&b.adapter_id));
        list
    }

    /// Model display/catalog identifier parsed from `general.name` (or file stem).
    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    /// Active maximum context window in tokens for this engine instance.
    pub fn max_context(&self) -> usize {
        self.config.max_context
    }

    /// Measured runtime telemetry for the paged, quantized KV cache (or live
    /// GPU `F16` / GSQ / TurboQuant KV buffers when Metal/Vulkan/OpenCL is active).
    pub fn kv_stats(&self) -> KvCacheStats {
        if self.uses_metal_single_cb() {
            if let Some(md) = &self.metal_decode {
                return md.kv_stats(&self.config);
            }
        } else if self.uses_vulkan_single_cb() {
            if let Some(vk) = &self.vulkan_decode {
                return vk.kv_stats(&self.config);
            }
        } else if self.uses_opencl_single_queue() {
            if let Some(cl) = &self.opencl_decode {
                return cl.kv_stats(&self.config);
            }
        }
        self.kv_cache.stats()
    }

    /// Total heap/UMA bytes currently allocated for KV-cache storage across all layers.
    pub fn kv_cache_bytes(&self) -> usize {
        self.kv_stats().allocated_bytes
    }

    /// Whether this engine supports multi-turn KV prefix reuse across requests.
    pub fn supports_prefix_cache(&self) -> bool {
        true
    }

    #[inline]
    fn live_seq_len(&self) -> usize {
        if self.uses_metal_single_cb() {
            if let Some(md) = &self.metal_decode {
                return md.gpu_seq_len;
            }
        } else if self.uses_vulkan_single_cb() {
            if let Some(vk) = &self.vulkan_decode {
                return vk.gpu_seq_len;
            }
        } else if self.uses_opencl_single_queue() {
            if let Some(cl) = &self.opencl_decode {
                return cl.gpu_seq_len;
            }
        }
        self.kv_cache.seq_len()
    }

    /// Number of tokens currently retained in the live KV prefix cache
    /// (always matching `kv_stats().seq_len` when synchronized).
    pub fn cached_prefix_len(&self) -> usize {
        if self.cached_prompt_tokens.len() == self.live_seq_len() {
            self.cached_prompt_tokens.len()
        } else {
            0
        }
    }

    /// Clear all KV-cache state, invalidate any prefix checkpoint, and reclaim
    /// allocated CPU pages and Metal GPU UMA KV buffers back to 0 bytes.
    pub fn reset_kv(&mut self) {
        self.kv_cache.clear();
        self.kv_cache.shrink_to_fit();
        if let Some(md) = &mut self.metal_decode {
            md.reset_state();
        }
        if let Some(vk) = &mut self.vulkan_decode {
            vk.clear_seq();
        }
        if let Some(cl) = &mut self.opencl_decode {
            cl.clear_seq();
        }
        self.cached_prompt_tokens.clear();
        self.cached_prefix_checkpoints.clear();
        self.pinned_prefix_checkpoint = None;
        self.token_cache.clear();
    }

    /// Pin a reusable KV-cache checkpoint at a shared static prefix boundary
    /// (for example, a `<developer>` + tool-declarations header shared across
    /// distinct user voice turns).
    ///
    /// On sliding-window Gemma 3 models (`sliding_window < prompt_len`),
    /// autoregressive decode wraps the SWA ring past the shared prefix boundary;
    /// keeping a pinned SWA checkpoint at `prefix_prompt` lets every subsequent
    /// distinct turn restore the shared prefix in sub-millisecond time instead
    /// of cold-prefilling the entire tool schema from token 0.
    ///
    /// Returns the number of pinned prefix tokens (`0` if `prefix_prompt` is
    /// empty or exceeds `max_context - 1`).
    pub fn pin_prefix_checkpoint(&mut self, prefix_prompt: &str) -> Result<usize> {
        let (prefix_ids, state, _) = self.tokenizer.encode_incremental(prefix_prompt, None);
        if prefix_ids.is_empty() || prefix_ids.len() >= self.config.max_context {
            return Ok(0);
        }
        let hash = KvPrefixCheckpoint::hash_token_ids(&prefix_ids);
        if self
            .pinned_prefix_checkpoint
            .as_ref()
            .is_some_and(|ckpt| ckpt.seq_len() == prefix_ids.len() && ckpt.token_hash() == hash)
            && self.cached_prompt_tokens.len() == self.live_seq_len()
            && self.cached_prompt_tokens.len() >= prefix_ids.len()
            && self.cached_prompt_tokens[..prefix_ids.len()] == prefix_ids[..]
        {
            return Ok(prefix_ids.len());
        }
        self.reset_kv();
        if let Err(err) = self.prefill_tokens_with_logits_copy(&prefix_ids, 0, false, false, None) {
            self.reset_kv();
            return Err(err);
        }
        self.cached_prompt_tokens = prefix_ids.clone();
        self.token_cache = state;
        debug_assert_eq!(self.cached_prompt_tokens.len(), self.live_seq_len());
        if self.kv_cache.min_swa_window().is_some() {
            self.pinned_prefix_checkpoint = self.capture_prefix_checkpoint(hash);
        }
        Ok(prefix_ids.len())
    }

    /// Clear all KV caches before starting a fresh sequence (alias for [`Self::reset_kv`]).
    pub fn reset_kv_cache(&mut self) {
        self.reset_kv();
    }

    /// Advise the OS kernel (`MADV_DONTNEED` on Unix) to release clean pages of
    /// the underlying file-backed `mmap` weight slab so mobile hot-swaps
    /// immediately return resident memory to iOS Jetsam / Android LMKD.
    ///
    /// Safe no-op returning `false` when weights are in-memory (`!is_mmap()`)
    /// or on Windows.
    pub fn advise_release_weight_pages(&self) -> bool {
        if !self.gguf.is_mmap() {
            return false;
        }
        let raw = self.gguf.raw_bytes();
        super::k_quants::advise_weight_region_dontneed(raw.as_ptr(), raw.len())
    }

    fn can_truncate_prefix_losslessly(&self, target_seq_len: usize) -> bool {
        if self.uses_metal_single_cb() {
            if let Some(md) = &self.metal_decode {
                return md.can_truncate_prefix_losslessly(target_seq_len);
            }
        } else if self.uses_vulkan_single_cb() {
            if let Some(vk) = &self.vulkan_decode {
                return vk.can_truncate_prefix_losslessly(target_seq_len);
            }
        } else if self.uses_opencl_single_queue() {
            if let Some(cl) = &self.opencl_decode {
                return cl.can_truncate_prefix_losslessly(target_seq_len);
            }
        }
        self.kv_cache.can_truncate_prefix_losslessly(target_seq_len)
    }

    fn truncate_prefix(&mut self, new_seq_len: usize) {
        if self.uses_metal_single_cb() {
            if let Some(md) = &mut self.metal_decode {
                md.truncate(new_seq_len);
                return;
            }
        } else if self.uses_vulkan_single_cb() {
            if let Some(vk) = &mut self.vulkan_decode {
                vk.truncate(new_seq_len);
                return;
            }
        } else if self.uses_opencl_single_queue() {
            if let Some(cl) = &mut self.opencl_decode {
                cl.truncate(new_seq_len);
                return;
            }
        }
        self.kv_cache.truncate(new_seq_len);
    }

    fn capture_prefix_checkpoint(&self, token_hash: u64) -> Option<Gemma3PrefixCheckpoint> {
        if self.uses_metal_single_cb() {
            return self.metal_decode.as_ref().and_then(|md| {
                md.capture_swa_checkpoint(token_hash)
                    .ok()
                    .map(Gemma3PrefixCheckpoint::Metal)
            });
        }
        if self.uses_vulkan_single_cb() {
            return self.vulkan_decode.as_ref().and_then(|vk| {
                vk.capture_swa_checkpoint(token_hash)
                    .ok()
                    .map(Gemma3PrefixCheckpoint::Vulkan)
            });
        }
        if self.uses_opencl_single_queue() {
            // OpenCL SWA ring is recomputed cleanly on prefix miss when wrapped; lossless truncation handles non-wrapped prefix hits.
            return None;
        }
        Some(Gemma3PrefixCheckpoint::Cpu(
            self.kv_cache
                .capture_prefix_checkpoint_with_hash(token_hash),
        ))
    }

    fn restore_prefix_checkpoint(&mut self, ckpt: &Gemma3PrefixCheckpoint) -> Result<()> {
        if self.uses_metal_single_cb() {
            if let (Some(md), Gemma3PrefixCheckpoint::Metal(mckpt)) = (&mut self.metal_decode, ckpt)
            {
                return md.restore_swa_checkpoint(mckpt);
            }
            bail!("Gemma 3 Metal prefix checkpoint backend mismatch");
        }
        if self.uses_vulkan_single_cb() {
            if let (Some(vk), Gemma3PrefixCheckpoint::Vulkan(vckpt)) =
                (&mut self.vulkan_decode, ckpt)
            {
                return vk.restore_swa_checkpoint(vckpt);
            }
            bail!("Gemma 3 Vulkan prefix checkpoint backend mismatch");
        }
        if self.uses_opencl_single_queue() {
            bail!("Gemma 3 OpenCL prefix checkpoint backend mismatch");
        }
        if let Gemma3PrefixCheckpoint::Cpu(cckpt) = ckpt {
            return self.kv_cache.restore_prefix_checkpoint(cckpt);
        }
        bail!("Gemma 3 CPU prefix checkpoint backend mismatch")
    }

    fn record_prefix_checkpoint(&mut self, ckpt: Gemma3PrefixCheckpoint) {
        const MAX_GEMMA3_PREFIX_CHECKPOINTS: usize = 4;
        let seq_len = ckpt.seq_len();
        if let Some(existing) = self
            .cached_prefix_checkpoints
            .iter_mut()
            .find(|c| c.seq_len() == seq_len)
        {
            *existing = ckpt;
            return;
        }
        if self.cached_prefix_checkpoints.len() >= MAX_GEMMA3_PREFIX_CHECKPOINTS {
            if self.cached_prefix_checkpoints.len() > 1 {
                // Keep index 0 (earliest shared developer/system+tools boundary)
                // and evict the oldest intermediate turn boundary.
                self.cached_prefix_checkpoints.remove(1);
            } else {
                self.cached_prefix_checkpoints.remove(0);
            }
        }
        self.cached_prefix_checkpoints.push(ckpt);
    }

    fn find_gemma3_system_prefix_boundary(
        &self,
        prompt: &str,
        prompt_ids: &[u32],
    ) -> Option<usize> {
        let dev_tag = "<start_of_turn>developer\n";
        let end_tag = "<end_of_turn>";
        let dev_start = prompt.find(dev_tag)?;
        let search_from = dev_start + dev_tag.len();
        let rel_end = prompt[search_from..].find(end_tag)?;
        let after_end = search_from + rel_end + end_tag.len();
        let boundary_byte = if prompt[after_end..].starts_with('\n') {
            after_end + 1
        } else {
            after_end
        };
        if boundary_byte >= prompt.len() {
            return None;
        }
        let sys_ids = self.tokenizer.encode(&prompt[..boundary_byte]);
        if !sys_ids.is_empty()
            && sys_ids.len() < prompt_ids.len()
            && prompt_ids.starts_with(&sys_ids)
        {
            Some(sys_ids.len())
        } else {
            None
        }
    }

    /// Run one autoregressive forward step for `token_id` at sequence position
    /// `pos` and return the final vocabulary logits slice.
    pub fn forward_logits(&mut self, token_id: u32, pos: usize) -> Result<&[f32]> {
        self.cached_prompt_tokens.clear();
        self.cached_prefix_checkpoints.clear();
        self.pinned_prefix_checkpoint = None;
        self.token_cache.clear();
        if pos == 0 {
            self.kv_cache.clear();
            if let Some(md) = &mut self.metal_decode {
                md.clear_seq();
            }
            if let Some(vk) = &mut self.vulkan_decode {
                vk.clear_seq();
            }
            if let Some(cl) = &mut self.opencl_decode {
                cl.clear_seq();
            }
        }
        self.forward_step(token_id, pos, true)?;
        Ok(&self.scratch.logits)
    }

    fn compute_final_logits(&mut self) -> Result<()> {
        let raw_file = self.gguf.raw_bytes();
        let rms_eps = self.config.rms_eps;
        let isa = self.cpu_isa;

        let logits_on_gpu = self.gpu_dispatches_any
            && self.gpu.as_ref().is_some_and(|exec| {
                can_dispatch_gpu_group(exec, self.gpu_min_batch_ops, 1, &[&self.output_weight])
            });

        let mut done_on_gpu = false;
        if logits_on_gpu {
            if let Some(gpu) = self.gpu.as_ref() {
                match gpu_matvec_logits_single(
                    gpu,
                    self.metal_scratch.as_mut(),
                    &self.scratch.x,
                    &mut self.scratch.normed,
                    &self.output_norm,
                    rms_eps,
                    &self.output_weight,
                    &mut self.scratch.logits,
                ) {
                    Ok(()) => done_on_gpu = true,
                    Err(err) => {
                        record_gpu_fallback(
                            gpu,
                            &self.gpu_runtime_fallback,
                            &mut self.gpu_fallback_warned,
                            "output_weight",
                            &err,
                        );
                        self.gpu_dispatches_any = false;
                        if self.metal_decode.take().is_some() {
                            self.cached_prompt_tokens.clear();
                            self.cached_prefix_checkpoints.clear();
                            self.kv_cache.clear();
                        }
                    }
                }
            }
        }
        self.last_greedy_argmax = None;
        if !done_on_gpu {
            rms_norm_into(
                &self.scratch.x,
                &self.output_norm,
                rms_eps,
                &mut self.scratch.normed,
            );
            // Note: `cap * tanh(x / cap)` is strictly monotonically increasing on `(-inf, +inf)`,
            // so greedy argmax before softcapping is exact even when `final_logit_softcapping > 0`.
            if self.greedy_argmax_only {
                let shortlist = if self.active_turn_shortlist.is_empty() {
                    None
                } else {
                    Some(self.active_turn_shortlist.as_slice())
                };
                let best_id = self.pool.matvec_argmax(
                    raw_file,
                    &self.output_weight,
                    &self.scratch.normed,
                    &mut self.scratch.act_q8,
                    isa,
                    shortlist,
                )?;
                self.last_greedy_argmax = Some(FusedGreedyOutcome::from_candidate(
                    best_id,
                    self.config.vocab_size,
                ));
                return Ok(());
            }
            if !self.scratch.normed.iter().all(|v| v.is_finite()) {
                self.scratch.logits.fill(f32::NAN);
                return Ok(());
            }
            self.pool.matvec(
                raw_file,
                &self.output_weight,
                &self.scratch.normed,
                &mut self.scratch.act_q8,
                &mut self.scratch.logits,
                isa,
            )?;
        }
        if self.config.final_logit_softcapping > 0.0 {
            let cap = self.config.final_logit_softcapping;
            for l in &mut self.scratch.logits {
                if l.is_finite() {
                    *l = cap * (*l / cap).tanh();
                }
            }
        }
        Ok(())
    }

    fn forward_step(&mut self, token_id: u32, pos: usize, compute_logits: bool) -> Result<()> {
        self.forward_step_with_logits_copy(token_id, pos, compute_logits, true)
    }

    fn forward_step_with_logits_copy(
        &mut self,
        token_id: u32,
        pos: usize,
        compute_logits: bool,
        copy_metal_logits: bool,
    ) -> Result<()> {
        let tok_idx = token_id as usize;
        ensure!(
            tok_idx < self.config.vocab_size,
            "token_id {token_id} out of range for vocab_size {}",
            self.config.vocab_size
        );
        ensure!(
            pos < self.config.max_context,
            "sequence position {pos} reached max_context {}",
            self.config.max_context
        );

        if self.uses_metal_single_cb()
            && self
                .gpu
                .as_ref()
                .and_then(GpuComputeExecutor::as_metal)
                .is_some()
        {
            match self.forward_step_metal_single_cb(
                token_id,
                pos,
                compute_logits,
                copy_metal_logits,
            ) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    if let Some(gpu) = &self.gpu {
                        record_gpu_fallback(
                            gpu,
                            &self.gpu_runtime_fallback,
                            &mut self.gpu_fallback_warned,
                            "metal_single_cb_decode",
                            &err,
                        );
                    } else {
                        self.gpu_runtime_fallback.store(true, Ordering::Release);
                        super::compute_backend::notify_runtime_cpu_fallback_observer();
                    }
                    self.gpu_dispatches_any = false;
                    self.metal_decode = None;
                    if pos > 0 {
                        return Err(err);
                    }
                }
            }
        }

        if self.uses_vulkan_single_cb()
            && self
                .gpu
                .as_ref()
                .and_then(GpuComputeExecutor::as_vulkan)
                .is_some()
        {
            match self.forward_step_vulkan_single_cb(
                token_id,
                pos,
                compute_logits,
                copy_metal_logits,
            ) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    if let Some(gpu) = &self.gpu {
                        record_gpu_fallback(
                            gpu,
                            &self.gpu_runtime_fallback,
                            &mut self.gpu_fallback_warned,
                            "vulkan_single_cb_decode",
                            &err,
                        );
                    } else {
                        self.gpu_runtime_fallback.store(true, Ordering::Release);
                        super::compute_backend::notify_runtime_cpu_fallback_observer();
                    }
                    self.gpu_dispatches_any = false;
                    self.vulkan_decode = None;
                    if pos > 0 {
                        return Err(err);
                    }
                }
            }
        }

        if self.uses_opencl_single_queue()
            && self
                .gpu
                .as_ref()
                .and_then(GpuComputeExecutor::as_opencl)
                .is_some()
        {
            match self.forward_step_opencl_single_queue(
                token_id,
                pos,
                compute_logits,
                copy_metal_logits,
            ) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    if let Some(gpu) = &self.gpu {
                        record_gpu_fallback(
                            gpu,
                            &self.gpu_runtime_fallback,
                            &mut self.gpu_fallback_warned,
                            "opencl_single_queue_decode",
                            &err,
                        );
                    } else {
                        self.gpu_runtime_fallback.store(true, Ordering::Release);
                        super::compute_backend::notify_runtime_cpu_fallback_observer();
                    }
                    self.gpu_dispatches_any = false;
                    self.opencl_decode = None;
                    if pos > 0 {
                        return Err(err);
                    }
                }
            }
        }

        let raw_file = self.gguf.raw_bytes();
        let n_embd = self.config.n_embd;
        let n_head = self.config.n_head;
        let n_head_kv = self.config.n_head_kv;
        let head_dim_k = self.config.head_dim_k;
        let head_dim_v = self.config.head_dim_v;
        let rms_eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / self.config.query_pre_attn_scalar.sqrt();
        let attn_cap = self.config.attn_logit_softcapping;
        let isa = self.cpu_isa;

        // 1. Token embedding lookup + Gemma 3 sqrt(n_embd) scaling.
        let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
        let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
        dequantize_row(self.token_embd.qtype, emb_row, &mut self.scratch.x)?;
        let emb_scale = (n_embd as f32).sqrt();
        for v in &mut self.scratch.x {
            *v *= emb_scale;
        }

        // Precompute/cache RoPE cos/sin once per position for both local SWA and global layers.
        if !self
            .rope_cache_local
            .ensure_pos_standard(pos, &self.inv_freq_local)
        {
            let pos_f = pos as f64;
            for (i, &inv_f) in self.inv_freq_local.iter().enumerate() {
                let (s, c) = (pos_f * inv_f).sin_cos();
                self.scratch.rope_sin_local[i] = s as f32;
                self.scratch.rope_cos_local[i] = c as f32;
            }
        }
        if !self
            .rope_cache_global
            .ensure_pos_standard(pos, &self.inv_freq_global)
        {
            let pos_f = pos as f64;
            for (i, &inv_f) in self.inv_freq_global.iter().enumerate() {
                let (s, c) = (pos_f * inv_f).sin_cos();
                self.scratch.rope_sin_global[i] = s as f32;
                self.scratch.rope_cos_global[i] = c as f32;
            }
        }

        // 2. Transformer blocks 0..n_layers.
        let active_lora = self
            .active_lora_id
            .as_deref()
            .and_then(|id| self.lora_adapters.get(id))
            .map(|loaded| &loaded.adapter);
        if let Some(lora) = active_lora {
            if self.scratch.lora_tmp.len() < lora.rank {
                self.scratch.lora_tmp.resize(lora.rank, 0.0);
            }
        }
        let lora_active = active_lora.is_some();
        for l in 0..self.config.n_layers {
            let layer = &self.layers[l];
            let layer_lora = active_lora.map(|lora| &lora.layers[l]);
            let is_global = self.config.is_global_layer(l);

            // 2a. Pre-attention RMSNorm + Q/K/V projections (GPU with clean CPU fallback).
            let qkv_on_gpu = !lora_active
                && self.gpu_dispatches_any
                && self.gpu.as_ref().is_some_and(|exec| {
                    can_dispatch_gpu_group(
                        exec,
                        self.gpu_min_batch_ops,
                        1,
                        &[&layer.attn_q, &layer.attn_k, &layer.attn_v],
                    )
                });
            let mut qkv_done = false;
            if qkv_on_gpu {
                if let Some(gpu) = self.gpu.as_ref() {
                    match gpu_matvec_qkv_single(
                        gpu,
                        self.metal_scratch.as_mut(),
                        &self.scratch.x,
                        &mut self.scratch.normed,
                        layer,
                        rms_eps,
                        &mut self.scratch.q,
                        &mut self.scratch.k,
                        &mut self.scratch.v,
                    ) {
                        Ok(()) => qkv_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                gpu,
                                &self.gpu_runtime_fallback,
                                &mut self.gpu_fallback_warned,
                                "attn_qkv",
                                &err,
                            );
                            self.gpu_dispatches_any = false;
                            self.metal_decode = None;
                        }
                    }
                }
            }
            if !qkv_done {
                rms_norm_into(
                    &self.scratch.x,
                    &layer.attn_norm,
                    rms_eps,
                    &mut self.scratch.normed,
                );
                if uses_q8_0_activation(layer.attn_q.qtype)
                    || uses_q8_0_activation(layer.attn_k.qtype)
                    || uses_q8_0_activation(layer.attn_v.qtype)
                {
                    self.scratch.act_q8.quantize_into(&self.scratch.normed)?;
                }
                self.pool.matvec_triple_with_act(
                    raw_file,
                    &layer.attn_q,
                    &mut self.scratch.q,
                    &layer.attn_k,
                    &mut self.scratch.k,
                    &layer.attn_v,
                    &mut self.scratch.v,
                    &self.scratch.normed,
                    &self.scratch.act_q8,
                    isa,
                )?;
                if let Some(ll) = layer_lora {
                    if let Some(p) = &ll.attn_q {
                        p.add_matvec(
                            &self.scratch.normed,
                            &mut self.scratch.q,
                            &mut self.scratch.lora_tmp,
                        );
                    }
                    if let Some(p) = &ll.attn_k {
                        p.add_matvec(
                            &self.scratch.normed,
                            &mut self.scratch.k,
                            &mut self.scratch.lora_tmp,
                        );
                    }
                    if let Some(p) = &ll.attn_v {
                        p.add_matvec(
                            &self.scratch.normed,
                            &mut self.scratch.v,
                            &mut self.scratch.lora_tmp,
                        );
                    }
                }
            }

            // 2b. Per-head Q/K RMSNorm + NeoX half-split RoPE.
            let (rope_cos, rope_sin) = if is_global {
                self.rope_cache_global.get(pos).unwrap_or((
                    &self.scratch.rope_cos_global[..],
                    &self.scratch.rope_sin_global[..],
                ))
            } else {
                self.rope_cache_local.get(pos).unwrap_or((
                    &self.scratch.rope_cos_local[..],
                    &self.scratch.rope_sin_local[..],
                ))
            };

            for h in 0..n_head {
                let qh = &mut self.scratch.q[h * head_dim_k..(h + 1) * head_dim_k];
                rms_norm_inplace(qh, &layer.attn_q_norm, rms_eps);
                apply_rope_neox_inplace(qh, rope_cos, rope_sin);
            }
            for kh in 0..n_head_kv {
                let k_slice = &mut self.scratch.k[kh * head_dim_k..(kh + 1) * head_dim_k];
                rms_norm_inplace(k_slice, &layer.attn_k_norm, rms_eps);
                apply_rope_neox_inplace(k_slice, rope_cos, rope_sin);
            }

            // 2c. Append (K, V) into paged quantized KV cache and compute causal
            // (full or SWA) GQA attention with zero per-token heap allocations.
            compute_causal_attention_token(
                &mut self.kv_cache,
                l,
                pos,
                n_head,
                n_head_kv,
                head_dim_k,
                head_dim_v,
                attn_scale,
                attn_cap,
                isa,
                &self.scratch.q,
                &self.scratch.k,
                &self.scratch.v,
                &mut self.scratch.kv_head_scratch,
                &mut self.scratch.attn_ctx,
            )?;

            // 2d. Output projection + post-attention RMSNorm + residual add.
            let attn_out_on_gpu = !lora_active
                && self.gpu_dispatches_any
                && self.gpu.as_ref().is_some_and(|exec| {
                    can_dispatch_gpu_group(exec, self.gpu_min_batch_ops, 1, &[&layer.attn_output])
                });
            let mut attn_out_done = false;
            if attn_out_on_gpu {
                if let Some(gpu) = self.gpu.as_ref() {
                    match gpu_matvec_attn_output_single(
                        gpu,
                        self.metal_scratch.as_mut(),
                        &self.scratch.attn_ctx,
                        &mut self.scratch.proj,
                        layer,
                        rms_eps,
                        &mut self.scratch.normed,
                    ) {
                        Ok(()) => attn_out_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                gpu,
                                &self.gpu_runtime_fallback,
                                &mut self.gpu_fallback_warned,
                                "attn_output",
                                &err,
                            );
                            self.gpu_dispatches_any = false;
                            self.metal_decode = None;
                        }
                    }
                }
            }
            if !attn_out_done {
                self.pool.matvec(
                    raw_file,
                    &layer.attn_output,
                    &self.scratch.attn_ctx,
                    &mut self.scratch.act_q8,
                    &mut self.scratch.proj,
                    isa,
                )?;
                if let Some(p) = layer_lora.and_then(|ll| ll.attn_o.as_ref()) {
                    p.add_matvec(
                        &self.scratch.attn_ctx,
                        &mut self.scratch.proj,
                        &mut self.scratch.lora_tmp,
                    );
                }
                rms_norm_into(
                    &self.scratch.proj,
                    &layer.post_attention_norm,
                    rms_eps,
                    &mut self.scratch.normed,
                );
            }
            vec_add_inplace(&mut self.scratch.x, &self.scratch.normed);

            // 2e. Pre-FFN RMSNorm + GEGLU FFN + post-FFN RMSNorm + residual add.
            let ffn_on_gpu = !lora_active
                && self.gpu_dispatches_any
                && self.gpu.as_ref().is_some_and(|exec| {
                    can_dispatch_gpu_group(
                        exec,
                        self.gpu_min_batch_ops,
                        1,
                        &[&layer.ffn_gate, &layer.ffn_up, &layer.ffn_down],
                    )
                });
            let mut ffn_done = false;
            if ffn_on_gpu {
                if let Some(gpu) = self.gpu.as_ref() {
                    match gpu_geglu_ffn_single(
                        gpu,
                        self.metal_scratch.as_mut(),
                        &self.scratch.x,
                        &mut self.scratch.normed,
                        &mut self.scratch.gate,
                        &mut self.scratch.up,
                        &mut self.scratch.proj,
                        layer,
                        rms_eps,
                    ) {
                        Ok(()) => ffn_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                gpu,
                                &self.gpu_runtime_fallback,
                                &mut self.gpu_fallback_warned,
                                "geglu_ffn",
                                &err,
                            );
                            self.gpu_dispatches_any = false;
                            self.metal_decode = None;
                        }
                    }
                }
            }
            if !ffn_done {
                rms_norm_into(
                    &self.scratch.x,
                    &layer.ffn_norm,
                    rms_eps,
                    &mut self.scratch.normed,
                );
                if uses_q8_0_activation(layer.ffn_gate.qtype)
                    || uses_q8_0_activation(layer.ffn_up.qtype)
                {
                    self.scratch.act_q8.quantize_into(&self.scratch.normed)?;
                }
                self.pool.matvec_pair_with_act(
                    raw_file,
                    &layer.ffn_gate,
                    &mut self.scratch.gate,
                    &layer.ffn_up,
                    &mut self.scratch.up,
                    &self.scratch.normed,
                    &self.scratch.act_q8,
                    isa,
                )?;
                if let Some(ll) = layer_lora {
                    if let Some(p) = &ll.ffn_gate {
                        p.add_matvec(
                            &self.scratch.normed,
                            &mut self.scratch.gate,
                            &mut self.scratch.lora_tmp,
                        );
                    }
                    if let Some(p) = &ll.ffn_up {
                        p.add_matvec(
                            &self.scratch.normed,
                            &mut self.scratch.up,
                            &mut self.scratch.lora_tmp,
                        );
                    }
                }
                geglu_tanh_mul_inplace(&mut self.scratch.gate, &self.scratch.up);
                self.pool.matvec(
                    raw_file,
                    &layer.ffn_down,
                    &self.scratch.gate,
                    &mut self.scratch.act_q8,
                    &mut self.scratch.proj,
                    isa,
                )?;
                if let Some(p) = layer_lora.and_then(|ll| ll.ffn_down.as_ref()) {
                    p.add_matvec(
                        &self.scratch.gate,
                        &mut self.scratch.proj,
                        &mut self.scratch.lora_tmp,
                    );
                }
                rms_norm_into(
                    &self.scratch.proj,
                    &layer.post_ffw_norm,
                    rms_eps,
                    &mut self.scratch.normed,
                );
            }
            vec_add_inplace(&mut self.scratch.x, &self.scratch.normed);
        }

        // 3. Final RMSNorm + tied vocabulary projection (skipped on non-final prefill tokens).
        if compute_logits {
            self.compute_final_logits()?;
        }

        Ok(())
    }

    /// Full-layer single-command-buffer Apple Metal GPU decode step for Gemma 3:
    /// looks up `token_embd[token_id] * sqrt(n_embd)` into UMA `md.x`, encodes
    /// ALL transformer layers (`attn_norm`, concurrent `Q/K/V`, fused QK-norm +
    /// dual-theta NeoX RoPE + SWA/Global `F16`/`RotatedQ4_0` GPU KV write, GPU
    /// FlashAttention-2 decode, `attn_output` + `post_attention_norm` + residual,
    /// `ffn_norm` + concurrent `gate/up` + `geglu_mul` + `ffn_down` +
    /// `post_ffw_norm` + residual) and optional `output_norm` + LM head +
    /// `final_logit_softcapping` inside ONE `MetalBatchEncoder`, synchronizing
    /// ONCE via `commit_and_wait()`.
    fn forward_step_metal_single_cb(
        &mut self,
        token_id: u32,
        pos: usize,
        compute_logits: bool,
        copy_logits_to_scratch: bool,
    ) -> Result<()> {
        let (metal, weight_region) = self
            .gpu
            .as_ref()
            .and_then(GpuComputeExecutor::as_metal)
            .ok_or_else(|| anyhow::anyhow!("Metal executor unavailable for Gemma3 single-CB"))?;
        let md = self
            .metal_decode
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Gemma3MetalDecodeState not initialized"))?;

        md.ensure_kv_allocated(metal)?;
        let active_lora_metal: Option<(&Gemma3LoraAdapter, &MetalWeightRegion)> =
            if let Some(active_id) = self.active_lora_id.as_deref() {
                let loaded = self.lora_adapters.get(active_id).ok_or_else(|| {
                    anyhow::anyhow!("active LoRA adapter `{active_id}` missing from registry")
                })?;
                let lora_region = loaded.metal_region.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("active LoRA adapter `{active_id}` has no Metal weight slab")
                })?;
                let max_out_dim = (self.config.n_head * self.config.head_dim_k)
                    .max(self.config.n_head_kv * self.config.head_dim_k)
                    .max(self.config.n_embd)
                    .max(self.config.n_ff);
                md.ensure_lora_scratch(metal, loaded.adapter.rank, max_out_dim)?;
                Some((&loaded.adapter, lora_region))
            } else {
                None
            };

        let n_embd = self.config.n_embd;
        let n_ff = self.config.n_ff;
        let n_head = self.config.n_head;
        let n_head_kv = self.config.n_head_kv;
        let head_dim_k = self.config.head_dim_k;
        let rope_dim = self.config.rope_dim;
        let rms_eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / self.config.query_pre_attn_scalar.sqrt();
        let attn_cap = self.config.attn_logit_softcapping;
        let kv_prec = md.kv_precision.as_kv_precision();
        let is_compressed = md.kv_precision.is_compressed();

        // 1. Dequantize token embedding directly into shared UMA `md.x` + Gemma 3 sqrt(n_embd) scale.
        let tok_idx = token_id as usize;
        let raw_file = self.gguf.raw_bytes();
        let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
        let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
        {
            let x_host = &mut md.x.as_mut_slice::<f32>()?[..n_embd];
            dequantize_row(self.token_embd.qtype, emb_row, x_host)?;
            let emb_scale = (n_embd as f32).sqrt();
            for v in x_host.iter_mut() {
                *v *= emb_scale;
            }
        }

        // 2. Encode ALL transformer blocks + optional LM head in ONE concurrent Metal command buffer.
        let mut batch = metal.begin_concurrent_batch()?;
        let end_pos = pos + 1;
        for (layer_idx, (layer, gpu_layer)) in self.layers.iter().zip(md.layers.iter()).enumerate()
        {
            let k_cache = gpu_layer.k_cache.as_ref().expect("GPU k_cache allocated");
            let v_cache = gpu_layer.v_cache.as_ref().expect("GPU v_cache allocated");
            let layer_lora_metal = active_lora_metal.map(|(ad, reg)| (&ad.layers[layer_idx], reg));

            // 2a. Pre-attention RMSNorm (GGUF Gemma 3 weights already have +1.0 baked in).
            batch.encode_rmsnorm_region(
                &md.x,
                0,
                weight_region,
                layer.attn_norm_ref.byte_offset,
                layer.attn_norm_ref.qtype,
                &md.norm,
                0,
                n_embd,
                rms_eps,
            )?;
            batch.memory_barrier()?;

            // 2b. Concurrent Q/K/V projections.
            batch.encode_matvec_quant(
                layer.attn_q.qtype,
                weight_region,
                layer.attn_q.range.start,
                layer.attn_q.out_rows,
                layer.attn_q.in_cols,
                &md.norm,
                0,
                &md.q,
                0,
            )?;
            batch.encode_matvec_quant(
                layer.attn_k.qtype,
                weight_region,
                layer.attn_k.range.start,
                layer.attn_k.out_rows,
                layer.attn_k.in_cols,
                &md.norm,
                0,
                &md.k,
                0,
            )?;
            batch.encode_matvec_quant(
                layer.attn_v.qtype,
                weight_region,
                layer.attn_v.range.start,
                layer.attn_v.out_rows,
                layer.attn_v.in_cols,
                &md.norm,
                0,
                &md.v,
                0,
            )?;
            batch.memory_barrier()?;
            if let Some((ll, lora_region)) = layer_lora_metal {
                let l_tmp = md.lora_tmp.as_ref().expect("Metal lora_tmp allocated");
                let l_delta = md.lora_delta.as_ref().expect("Metal lora_delta allocated");
                if let Some(p) = &ll.attn_q {
                    encode_metal_lora_delta(
                        &mut batch,
                        lora_region,
                        p,
                        &md.norm,
                        &md.q,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
                if let Some(p) = &ll.attn_k {
                    encode_metal_lora_delta(
                        &mut batch,
                        lora_region,
                        p,
                        &md.norm,
                        &md.k,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
                if let Some(p) = &ll.attn_v {
                    encode_metal_lora_delta(
                        &mut batch,
                        lora_region,
                        p,
                        &md.norm,
                        &md.v,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
            }

            // 2c. Per-head Q/K RMSNorm + dual-theta NeoX RoPE + SWA/Global GPU KV write.
            let (rope_theta, rope_scaling_factor) = if gpu_layer.is_global {
                (
                    self.config.rope_freq_base_global,
                    self.config.rope_scaling_factor,
                )
            } else {
                (self.config.rope_freq_base_local, 1.0f32)
            };
            if kv_prec == KvPrecision::TurboQuantK3V2 {
                let inv_freq_buf = if gpu_layer.is_global {
                    &md.inv_freq_global
                } else {
                    &md.inv_freq_local
                };
                batch.encode_lfm3_qkv_prep_and_kv_write_turboquant_k3v2(
                    &md.q,
                    0,
                    &md.k,
                    0,
                    &md.v,
                    0,
                    weight_region,
                    layer.attn_q_norm_ref.byte_offset,
                    layer.attn_q_norm_ref.qtype,
                    layer.attn_k_norm_ref.byte_offset,
                    layer.attn_k_norm_ref.qtype,
                    inv_freq_buf,
                    0,
                    k_cache,
                    0,
                    v_cache,
                    0,
                    n_head,
                    n_head_kv,
                    head_dim_k,
                    rope_dim,
                    pos,
                    gpu_layer.kv_capacity,
                    rms_eps,
                )?;
            } else {
                batch.encode_gemma3_qkv_prep_and_kv_write_precision(
                    kv_prec,
                    &md.q,
                    0,
                    &md.k,
                    0,
                    &md.v,
                    0,
                    weight_region,
                    layer.attn_q_norm_ref.byte_offset,
                    layer.attn_q_norm_ref.qtype,
                    layer.attn_k_norm_ref.byte_offset,
                    layer.attn_k_norm_ref.qtype,
                    k_cache,
                    0,
                    v_cache,
                    0,
                    n_head,
                    n_head_kv,
                    head_dim_k,
                    rope_dim,
                    rope_theta,
                    rope_scaling_factor,
                    pos,
                    gpu_layer.kv_capacity,
                    rms_eps,
                    false,
                )?;
            }
            batch.memory_barrier()?;

            // 2d. GPU FlashAttention-2 decode (F16 or GSQ / TurboQuant+QJL compressed KV).
            let start_pos = if gpu_layer.is_global {
                0
            } else {
                end_pos.saturating_sub(gpu_layer.kv_capacity)
            };
            if kv_prec == KvPrecision::TurboQuantK3V2 {
                batch.encode_flash_attn_decode_turboquant_k3v2(
                    &md.q,
                    0,
                    k_cache,
                    0,
                    v_cache,
                    0,
                    &md.attn_out,
                    0,
                    n_head,
                    n_head_kv,
                    head_dim_k,
                    start_pos,
                    end_pos,
                    gpu_layer.kv_capacity,
                    attn_scale,
                    attn_cap,
                    false,
                )?;
            } else if is_compressed {
                batch.encode_flash_attn_decode_compressed(
                    kv_prec,
                    &md.q,
                    0,
                    k_cache,
                    0,
                    v_cache,
                    0,
                    &md.attn_out,
                    0,
                    n_head,
                    n_head_kv,
                    head_dim_k,
                    start_pos,
                    end_pos,
                    gpu_layer.kv_capacity,
                    attn_scale,
                    attn_cap,
                    false,
                )?;
            } else {
                batch.encode_flash_attn_decode_f16(
                    &md.q,
                    0,
                    k_cache,
                    0,
                    v_cache,
                    0,
                    &md.attn_out,
                    0,
                    n_head,
                    n_head_kv,
                    head_dim_k,
                    start_pos,
                    end_pos,
                    gpu_layer.kv_capacity,
                    attn_scale,
                    attn_cap,
                    false,
                )?;
            }
            batch.memory_barrier()?;

            // 2e. Output projection -> post_attention_norm -> residual add.
            batch.encode_matvec_quant(
                layer.attn_output.qtype,
                weight_region,
                layer.attn_output.range.start,
                layer.attn_output.out_rows,
                layer.attn_output.in_cols,
                &md.attn_out,
                0,
                &md.proj,
                0,
            )?;
            batch.memory_barrier()?;
            if let Some((ll, lora_region)) = layer_lora_metal {
                if let Some(p) = &ll.attn_o {
                    let l_tmp = md.lora_tmp.as_ref().expect("Metal lora_tmp allocated");
                    let l_delta = md.lora_delta.as_ref().expect("Metal lora_delta allocated");
                    encode_metal_lora_delta(
                        &mut batch,
                        lora_region,
                        p,
                        &md.attn_out,
                        &md.proj,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
            }
            batch.encode_rmsnorm_region(
                &md.proj,
                0,
                weight_region,
                layer.post_attention_norm_ref.byte_offset,
                layer.post_attention_norm_ref.qtype,
                &md.norm,
                0,
                n_embd,
                rms_eps,
            )?;
            batch.memory_barrier()?;
            batch.encode_vec_add(&md.x, 0, &md.norm, 0, n_embd)?;
            batch.memory_barrier()?;

            // 2f. Pre-FFN RMSNorm -> concurrent gate & up -> GEGLU -> down -> post_ffw_norm -> residual.
            batch.encode_rmsnorm_region(
                &md.x,
                0,
                weight_region,
                layer.ffn_norm_ref.byte_offset,
                layer.ffn_norm_ref.qtype,
                &md.norm,
                0,
                n_embd,
                rms_eps,
            )?;
            batch.memory_barrier()?;
            batch.encode_matvec_quant(
                layer.ffn_gate.qtype,
                weight_region,
                layer.ffn_gate.range.start,
                layer.ffn_gate.out_rows,
                layer.ffn_gate.in_cols,
                &md.norm,
                0,
                &md.ffn_gate,
                0,
            )?;
            batch.encode_matvec_quant(
                layer.ffn_up.qtype,
                weight_region,
                layer.ffn_up.range.start,
                layer.ffn_up.out_rows,
                layer.ffn_up.in_cols,
                &md.norm,
                0,
                &md.ffn_up,
                0,
            )?;
            batch.memory_barrier()?;
            if let Some((ll, lora_region)) = layer_lora_metal {
                let l_tmp = md.lora_tmp.as_ref().expect("Metal lora_tmp allocated");
                let l_delta = md.lora_delta.as_ref().expect("Metal lora_delta allocated");
                if let Some(p) = &ll.ffn_gate {
                    encode_metal_lora_delta(
                        &mut batch,
                        lora_region,
                        p,
                        &md.norm,
                        &md.ffn_gate,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
                if let Some(p) = &ll.ffn_up {
                    encode_metal_lora_delta(
                        &mut batch,
                        lora_region,
                        p,
                        &md.norm,
                        &md.ffn_up,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
            }
            batch.encode_geglu_mul(&md.ffn_gate, 0, &md.ffn_up, 0, &md.ffn_hidden, 0, n_ff)?;
            batch.memory_barrier()?;
            batch.encode_matvec_quant(
                layer.ffn_down.qtype,
                weight_region,
                layer.ffn_down.range.start,
                layer.ffn_down.out_rows,
                layer.ffn_down.in_cols,
                &md.ffn_hidden,
                0,
                &md.proj,
                0,
            )?;
            batch.memory_barrier()?;
            if let Some((ll, lora_region)) = layer_lora_metal {
                if let Some(p) = &ll.ffn_down {
                    let l_tmp = md.lora_tmp.as_ref().expect("Metal lora_tmp allocated");
                    let l_delta = md.lora_delta.as_ref().expect("Metal lora_delta allocated");
                    encode_metal_lora_delta(
                        &mut batch,
                        lora_region,
                        p,
                        &md.ffn_hidden,
                        &md.proj,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
            }
            batch.encode_rmsnorm_region(
                &md.proj,
                0,
                weight_region,
                layer.post_ffw_norm_ref.byte_offset,
                layer.post_ffw_norm_ref.qtype,
                &md.norm,
                0,
                n_embd,
                rms_eps,
            )?;
            batch.memory_barrier()?;
            batch.encode_vec_add(&md.x, 0, &md.norm, 0, n_embd)?;
            batch.memory_barrier()?;
        }

        // 3. Final RMSNorm + output_weight (or tied token_embd) + optional final logit softcapping.
        if compute_logits {
            batch.encode_rmsnorm_region(
                &md.x,
                0,
                weight_region,
                self.output_norm_ref.byte_offset,
                self.output_norm_ref.qtype,
                &md.norm,
                0,
                n_embd,
                rms_eps,
            )?;
            batch.memory_barrier()?;
            batch.encode_matvec_quant(
                self.output_weight.qtype,
                weight_region,
                self.output_weight.range.start,
                self.output_weight.out_rows,
                self.output_weight.in_cols,
                &md.norm,
                0,
                &md.logits,
                0,
            )?;
            if self.config.final_logit_softcapping > 0.0 {
                batch.memory_barrier()?;
                batch.encode_logit_softcap(
                    &md.logits,
                    0,
                    self.config.vocab_size,
                    self.config.final_logit_softcapping,
                )?;
            }
        }

        // 4. ONE GPU synchronization for the entire forward pass.
        batch.commit_and_wait()?;
        md.record_written_pos(pos);

        if compute_logits && copy_logits_to_scratch {
            let gpu_logits = &md.logits.as_slice::<f32>()?[..self.config.vocab_size];
            self.scratch.logits.copy_from_slice(gpu_logits);
        }

        Ok(())
    }

    /// Execute one complete autoregressive Gemma 3 forward step inside **ONE**
    /// Vulkan 1.1+ `VkCommandBuffer` with pre-baked descriptor sets, GPU-resident
    /// interleaved `F16` KV ring buffers, word-unpacked 4-row `Q8_0`/`Q4_0` decode
    /// matvecs, and 4-byte GPU argmax readback on greedy decode turns.
    fn forward_step_vulkan_single_cb(
        &mut self,
        token_id: u32,
        pos: usize,
        compute_logits: bool,
        copy_logits_to_scratch: bool,
    ) -> Result<()> {
        let (vk_backend, _) = self
            .gpu
            .as_ref()
            .and_then(GpuComputeExecutor::as_vulkan)
            .ok_or_else(|| anyhow::anyhow!("Vulkan executor unavailable for Gemma3 Single-CB"))?;
        let vk = self
            .vulkan_decode
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Gemma3VulkanDecodeState not initialized"))?;

        let n_embd = self.config.n_embd;
        let n_ff = self.config.n_ff;
        let n_head = self.config.n_head;
        let n_head_kv = self.config.n_head_kv;
        let head_dim = self.config.head_dim_k;
        let q_out = (n_head * head_dim) as u32;
        let k_out = (n_head_kv * head_dim) as u32;
        let v_out = k_out;
        let eps_bits = self.config.rms_eps.to_bits();
        let attn_scale_bits = (1.0f32 / self.config.query_pre_attn_scalar.sqrt()).to_bits();
        let gsize = (n_head / n_head_kv) as u32;
        let n_kv_g = (n_head_kv as u32) | (gsize << 16);
        let n_embd_u = n_embd as u32;
        let n_ff_u = n_ff as u32;
        let head_dim_u = head_dim as u32;
        let vocab_u = self.config.vocab_size as u32;
        let add_gx = n_embd_u.div_ceil(64);
        let geglu_gx = n_ff_u.div_ceil(64);
        let softcap_gx = vocab_u.div_ceil(64);
        let end_pos = (pos + 1) as u32;
        let pos_u = pos as u32;

        // 1. Dequantize token embedding on CPU + sqrt(n_embd) scaling and upload 2.5 KiB to UMA `vk.x`.
        let tok_idx = token_id as usize;
        let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
        let emb_row = &self.gguf.raw_bytes()[emb_start..emb_start + self.token_embd.row_bytes];
        dequantize_row(self.token_embd.qtype, emb_row, &mut self.scratch.x)?;
        let emb_scale = (n_embd as f32).sqrt();
        for val in &mut self.scratch.x {
            *val *= emb_scale;
        }
        vk.x.write_f32(&self.scratch.x)?;

        let use_cpu_shortlist = compute_logits
            && self.greedy_argmax_only
            && !copy_logits_to_scratch
            && !self.active_turn_shortlist.is_empty();
        let use_gpu_argmax = compute_logits
            && self.greedy_argmax_only
            && !copy_logits_to_scratch
            && !use_cpu_shortlist;

        // 2. Encode ALL transformer blocks + optional LM head + argmax into ONE command buffer.
        vk.ops_scratch.clear();
        let n_layers = vk.layers.len();
        let ds_rms_x = vk.ds_rms_x_to_norm;
        let ds_rms_proj = vk.ds_rms_proj_to_norm;
        let ds_add = vk.ds_add_x_norm;
        let ds_geglu = vk.ds_geglu;
        let ds_q_rope = vk.ds_q_norm_rope;
        let neg_ln_local = vk.neg_ln_step_local_bits;
        let neg_ln_global = vk.neg_ln_step_global_bits;
        let kv_shader_mode = vk.kv_precision.shader_mode();
        let (qk_rope_kind, flash_attn_kind, dim_pc0) = if kv_shader_mode == 0 {
            (
                VulkanKernelKind::Gemma3QkNormRopeKvWriteF16,
                VulkanKernelKind::Gemma3FlashAttnDecodeF16,
                head_dim_u,
            )
        } else {
            (
                VulkanKernelKind::Gemma3QkNormRopeKvWriteCompressed,
                VulkanKernelKind::Gemma3FlashAttnDecodeCompressed,
                head_dim_u | (kv_shader_mode << 16),
            )
        };

        for (layer_idx, layer) in vk.layers.iter().enumerate() {
            // 2a. Pre-attention RMSNorm
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: VulkanKernelKind::RmsNormF32,
                desc_set: ds_rms_x,
                pc: [n_embd_u, eps_bits, 1, 0, layer.attn_norm_off, 0],
                groups_x: 1,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Barrier);

            // 2b. Concurrent Q / K / V matvecs
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: layer.q_kind,
                desc_set: layer.ds_q,
                pc: [q_out, n_embd_u, layer.q_woff, 1, 0, 0],
                groups_x: layer.q_gx,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: layer.k_kind,
                desc_set: layer.ds_k,
                pc: [k_out, n_embd_u, layer.k_woff, 1, 0, 0],
                groups_x: layer.k_gx,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: layer.v_kind,
                desc_set: layer.ds_v,
                pc: [v_out, n_embd_u, layer.v_woff, 1, 0, 0],
                groups_x: layer.v_gx,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Barrier);

            // 2c. Concurrent Q norm+RoPE & K norm+RoPE+interleaved F16 KV ring write
            let neg_ln_bits = if layer.is_global {
                neg_ln_global
            } else {
                neg_ln_local
            };
            let kv_slot = (pos % layer.kv_capacity) as u32;
            let packed_kv = ((n_head_kv as u32) << 24) | (1u32 << 23) | kv_slot;
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: qk_rope_kind,
                desc_set: ds_q_rope,
                pc: [dim_pc0, eps_bits, layer.q_norm_off, pos_u, neg_ln_bits, 0],
                groups_x: n_head as u32,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: qk_rope_kind,
                desc_set: layer.ds_k_norm_rope_kv,
                pc: [
                    dim_pc0,
                    eps_bits,
                    layer.k_norm_off,
                    pos_u,
                    neg_ln_bits,
                    packed_kv,
                ],
                groups_x: n_head_kv as u32,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Barrier);

            // 2d. GPU-resident FlashAttention-2 decode (F16 or GSQ/TurboQuant compressed KV ring)
            let start_pos = if layer.is_global {
                0u32
            } else {
                (pos + 1).saturating_sub(layer.kv_capacity) as u32
            };
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: flash_attn_kind,
                desc_set: layer.ds_flash_attn,
                pc: [
                    dim_pc0,
                    n_kv_g,
                    start_pos,
                    end_pos,
                    layer.kv_capacity as u32,
                    attn_scale_bits,
                ],
                groups_x: n_head as u32,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Barrier);

            // 2e. Output projection -> post_attention_norm -> residual add
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: layer.o_kind,
                desc_set: layer.ds_o,
                pc: [n_embd_u, q_out, layer.o_woff, 1, 0, 0],
                groups_x: layer.o_gx,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Barrier);
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: VulkanKernelKind::RmsNormF32,
                desc_set: ds_rms_proj,
                pc: [n_embd_u, eps_bits, 1, 0, layer.post_attn_norm_off, 0],
                groups_x: 1,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Barrier);
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: VulkanKernelKind::AddF32,
                desc_set: ds_add,
                pc: [n_embd_u, 0, 0, 0, 0, 0],
                groups_x: add_gx,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Barrier);

            // 2f. Pre-FFN norm -> concurrent gate & up -> GEGLU -> down -> post_ffw_norm -> residual add
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: VulkanKernelKind::RmsNormF32,
                desc_set: ds_rms_x,
                pc: [n_embd_u, eps_bits, 1, 0, layer.ffn_norm_off, 0],
                groups_x: 1,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Barrier);
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: layer.gate_kind,
                desc_set: layer.ds_gate,
                pc: [n_ff_u, n_embd_u, layer.gate_woff, 1, 0, 0],
                groups_x: layer.gate_gx,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: layer.up_kind,
                desc_set: layer.ds_up,
                pc: [n_ff_u, n_embd_u, layer.up_woff, 1, 0, 0],
                groups_x: layer.up_gx,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Barrier);
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: VulkanKernelKind::GegluMulF32,
                desc_set: ds_geglu,
                pc: [n_ff_u, 0, 0, 0, 0, 0],
                groups_x: geglu_gx,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Barrier);
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: layer.down_kind,
                desc_set: layer.ds_down,
                pc: [n_embd_u, n_ff_u, layer.down_woff, 1, 0, 0],
                groups_x: layer.down_gx,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Barrier);
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: VulkanKernelKind::RmsNormF32,
                desc_set: ds_rms_proj,
                pc: [n_embd_u, eps_bits, 1, 0, layer.post_ffw_norm_off, 0],
                groups_x: 1,
                groups_y: 1,
                groups_z: 1,
            });
            vk.ops_scratch.push(VulkanSingleCbOp::Barrier);
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: VulkanKernelKind::AddF32,
                desc_set: ds_add,
                pc: [n_embd_u, 0, 0, 0, 0, 0],
                groups_x: add_gx,
                groups_y: 1,
                groups_z: 1,
            });
            if layer_idx + 1 < n_layers || compute_logits {
                vk.ops_scratch.push(VulkanSingleCbOp::Barrier);
            }
        }

        // 3. Final RMSNorm + either 2.5 KiB norm readback (shortlist) or tied GPU LM head.
        if compute_logits {
            vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                kind: VulkanKernelKind::RmsNormF32,
                desc_set: ds_rms_x,
                pc: [n_embd_u, eps_bits, 1, 0, vk.output_norm_off, 0],
                groups_x: 1,
                groups_y: 1,
                groups_z: 1,
            });
            if !use_cpu_shortlist {
                vk.ops_scratch.push(VulkanSingleCbOp::Barrier);
                vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                    kind: vk.lm_kind,
                    desc_set: vk.ds_lm_head,
                    pc: [vocab_u, n_embd_u, vk.lm_woff, 1, 0, 0],
                    groups_x: vk.lm_gx,
                    groups_y: 1,
                    groups_z: 1,
                });
                if use_gpu_argmax {
                    vk.ops_scratch.push(VulkanSingleCbOp::Barrier);
                    vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                        kind: VulkanKernelKind::ArgmaxF32Part1,
                        desc_set: vk.ds_argmax_p1,
                        pc: [vocab_u, 0, 0, 0, 0, 0],
                        groups_x: vk.argmax_num_partials,
                        groups_y: 1,
                        groups_z: 1,
                    });
                    vk.ops_scratch.push(VulkanSingleCbOp::Barrier);
                    vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                        kind: VulkanKernelKind::ArgmaxF32Part2,
                        desc_set: vk.ds_argmax_p2,
                        pc: [vk.argmax_num_partials, 0, 0, 0, 0, 0],
                        groups_x: 1,
                        groups_y: 1,
                        groups_z: 1,
                    });
                } else if self.config.final_logit_softcapping > 0.0 {
                    vk.ops_scratch.push(VulkanSingleCbOp::Barrier);
                    vk.ops_scratch.push(VulkanSingleCbOp::Dispatch {
                        kind: VulkanKernelKind::LogitSoftcapF32,
                        desc_set: vk.ds_softcap,
                        pc: [
                            vocab_u,
                            self.config.final_logit_softcapping.to_bits(),
                            0,
                            0,
                            0,
                            0,
                        ],
                        groups_x: softcap_gx,
                        groups_y: 1,
                        groups_z: 1,
                    });
                }
            }
        }

        // 4. ONE vkQueueSubmit + vkWaitForFences for the entire token!
        // SAFETY: Every pre-baked `VkDescriptorSet` and `VkBuffer` handle recorded in
        // `vk.ops_scratch` originates from `vk_backend`'s `VkDevice` (`self.vulkan_workspace`
        // + `self.gguf` weight region), satisfies buffer bounds, and remains live until
        // `execute_single_cb` waits on its fence and returns.
        unsafe {
            vk_backend.execute_single_cb(&vk.ops_scratch)?;
        }
        vk.record_written_pos(pos);

        self.last_greedy_argmax = None;
        if use_cpu_shortlist {
            vk.norm.read_f32(&mut self.scratch.normed)?;
            let best_id = self.pool.matvec_argmax(
                self.gguf.raw_bytes(),
                &self.output_weight,
                &self.scratch.normed,
                &mut self.scratch.act_q8,
                self.cpu_isa,
                Some(self.active_turn_shortlist.as_slice()),
            )?;
            self.last_greedy_argmax = Some(FusedGreedyOutcome::from_candidate(
                best_id,
                self.config.vocab_size,
            ));
        } else if use_gpu_argmax {
            let mut out_id = [0u32; 1];
            vk.argmax_out_id.read_u32(&mut out_id)?;
            self.last_greedy_argmax = Some(FusedGreedyOutcome::from_candidate(
                Some(out_id[0]),
                self.config.vocab_size,
            ));
        } else if compute_logits {
            vk.logits.read_f32(&mut self.scratch.logits)?;
        }

        Ok(())
    }

    /// Live end-to-end Vulkan Single-CB parity (`cosine >= 0.995` + exact argmax
    /// match vs CPU SIMD) and (in `Auto` mode) 3-step decode speed gate.
    ///
    /// Guarantees (`AGENTS.md` Rules 3–4):
    /// - Never emits silent garbage tokens on any mobile Vulkan driver.
    /// - In `Auto` mode, retains Vulkan ONLY when Vulkan Single-CB measurably beats
    ///   optimized CPU SIMD on this exact physical device; otherwise releases
    ///   `vulkan_decode` and `gpu` (`0 B` extra `VkDeviceMemory`) cleanly.
    fn verify_and_gate_vulkan_single_cb(
        &mut self,
        device_pref: ComputeDevicePreference,
    ) -> Result<Option<f64>> {
        let bos_id = self
            .tokenizer
            .bos_id
            .min(self.config.vocab_size.saturating_sub(1) as u32);
        let probe_toks = [
            bos_id,
            (bos_id + 1) % (self.config.vocab_size as u32),
            (bos_id + 2) % (self.config.vocab_size as u32),
            (bos_id + 3) % (self.config.vocab_size as u32),
        ];
        let gpu_name = self
            .gpu
            .as_ref()
            .map(|g| g.device_name().to_string())
            .unwrap_or_else(|| "vulkan".to_string());

        // Step 1: CPU reference logits & argmax at pos=0 (temporarily suspend GPU).
        let saved_vk = self.vulkan_decode.take();
        let saved_disp = self.gpu_dispatches_any;
        self.gpu_dispatches_any = false;
        self.greedy_argmax_only = false;
        let cpu_res = self.forward_step(probe_toks[0], 0, true);
        if let Err(err) = cpu_res {
            self.vulkan_decode = saved_vk;
            self.gpu_dispatches_any = saved_disp;
            self.reset_kv();
            return Err(err);
        }
        let cpu_logits = self.scratch.logits.clone();
        let cpu_argmax = crate::engine::gguf_loader::greedy_argmax_f32(&cpu_logits);
        self.kv_cache.clear();
        self.vulkan_decode = saved_vk;
        self.gpu_dispatches_any = saved_disp;

        // Step 2: Vulkan Single-CB full logits at pos=0 AND 4-byte GPU argmax at pos=0.
        let vk_full_res = self.forward_step_vulkan_single_cb(probe_toks[0], 0, true, true);
        let mut parity_err: Option<String> = None;
        let mut cosine = 0.0f64;
        match vk_full_res {
            Err(err) => parity_err = Some(format!("Vulkan Single-CB execution failed: {err}")),
            Ok(()) => {
                let vk_logits = &self.scratch.logits;
                let all_finite = vk_logits.iter().all(|v| v.is_finite());
                if !all_finite {
                    parity_err = Some("Vulkan Single-CB emitted NaN/Inf logits".to_string());
                } else {
                    let mut dot = 0.0f64;
                    let mut n_cpu = 0.0f64;
                    let mut n_vk = 0.0f64;
                    for (&a, &b) in cpu_logits.iter().zip(vk_logits.iter()) {
                        let af = f64::from(a);
                        let bf = f64::from(b);
                        dot += af * bf;
                        n_cpu += af * af;
                        n_vk += bf * bf;
                    }
                    let denom = (n_cpu * n_vk).sqrt();
                    cosine = if denom > 0.0 { dot / denom } else { 1.0 };
                    let vk_logits_argmax = crate::engine::gguf_loader::greedy_argmax_f32(vk_logits);

                    // Also verify GPU ArgmaxF32Part1 + ArgmaxF32Part2 4-byte readback at pos=0!
                    if let Some(vk) = &mut self.vulkan_decode {
                        vk.clear_seq();
                    }
                    self.greedy_argmax_only = true;
                    let argmax_res =
                        self.forward_step_vulkan_single_cb(probe_toks[0], 0, true, false);
                    self.greedy_argmax_only = false;
                    let gpu_argmax = self.last_greedy_argmax.take();

                    let min_cosine = match self.vulkan_decode.as_ref().map(|v| v.kv_precision) {
                        Some(Gemma3VulkanKvPrecision::RotatedQ2_0) => 0.980,
                        Some(Gemma3VulkanKvPrecision::TurboQuantK4V2) => 0.988,
                        Some(
                            Gemma3VulkanKvPrecision::GsqQ4_0 | Gemma3VulkanKvPrecision::RotatedQ4_0,
                        ) => 0.992,
                        _ => 0.995,
                    };
                    if let Err(err) = argmax_res {
                        parity_err = Some(format!("Vulkan GPU argmax failed: {err}"));
                    } else if cosine < min_cosine
                        || vk_logits_argmax != cpu_argmax
                        || cpu_argmax == super::gguf_loader::NON_FINITE_LOGITS_HALT_ID
                        || gpu_argmax != Some(FusedGreedyOutcome::Finite(cpu_argmax))
                    {
                        parity_err = Some(format!(
                            "Vulkan Single-CB parity mismatch on {gpu_name}: cosine={cosine:.6} (min={min_cosine:.3}), cpu_argmax={cpu_argmax}, vk_logits_argmax={vk_logits_argmax}, gpu_argmax={gpu_argmax:?}"
                        ));
                    }
                }
            }
        }

        if let Some(reason) = parity_err {
            self.reset_kv();
            if matches!(
                device_pref,
                ComputeDevicePreference::Vulkan | ComputeDevicePreference::VulkanOrdinal(_)
            ) {
                bail!("{reason}");
            }
            tracing::warn!(
                gpu = %gpu_name,
                reason = %reason,
                "Gemma3 Vulkan Single-CB failed live parity gate in Auto mode; releasing Vulkan and using CPU SIMD"
            );
            self.vulkan_decode = None;
            self.gpu = None;
            self.gpu_dispatches_any = false;
            return Ok(None);
        }

        // Step 3: Measured 3-token decode speed race vs optimized CPU SIMD in Auto mode.
        let mut best_ms_out: Option<f64> = None;
        let skip_bench = std::env::var("SELFWARE_VULKAN_SKIP_BENCH")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if device_pref == ComputeDevicePreference::Auto
            && !skip_bench
            && self.config.max_context >= 4
        {
            let steps = 3usize;
            // Vulkan Single-CB 3-step greedy decode (pos=1..=3; pos=0 already warm from Step 2!).
            self.greedy_argmax_only = true;
            let vk_t0 = Instant::now();
            let mut vk_bench_ok = true;
            for s in 0..steps {
                if self
                    .forward_step_vulkan_single_cb(probe_toks[s + 1], s + 1, true, false)
                    .is_err()
                {
                    vk_bench_ok = false;
                    break;
                }
            }
            let vk_ms = vk_t0.elapsed().as_secs_f64() * 1000.0;
            self.greedy_argmax_only = false;
            self.last_greedy_argmax = None;

            // CPU SIMD 3-step greedy decode (with P-core pin + fused parallel argmax).
            let saved_vk = self.vulkan_decode.take();
            let saved_disp = self.gpu_dispatches_any;
            self.gpu_dispatches_any = false;
            self.kv_cache.clear();
            let _pin = MobilePcorePinGuard::enter();
            let _ = self.forward_step(probe_toks[0], 0, false);
            self.greedy_argmax_only = self.config.vocab_size >= 8_192;
            let cpu_t0 = Instant::now();
            let mut cpu_bench_ok = true;
            for s in 0..steps {
                if self.forward_step(probe_toks[s + 1], s + 1, true).is_err() {
                    cpu_bench_ok = false;
                    break;
                }
            }
            let cpu_ms = cpu_t0.elapsed().as_secs_f64() * 1000.0;
            self.greedy_argmax_only = false;
            self.last_greedy_argmax = None;
            self.kv_cache.clear();
            self.vulkan_decode = saved_vk;
            self.gpu_dispatches_any = saved_disp;

            if !vk_bench_ok || (cpu_bench_ok && cpu_ms <= vk_ms) {
                tracing::info!(
                    gpu = %gpu_name,
                    cosine = format_args!("{cosine:.6}"),
                    vk_3tok_ms = format_args!("{vk_ms:.2}"),
                    cpu_3tok_ms = format_args!("{cpu_ms:.2}"),
                    "Gemma3 Auto speed gate: CPU SIMD beat Vulkan Single-CB; releasing Vulkan GPU buffers"
                );
                self.vulkan_decode = None;
                self.gpu = None;
                self.gpu_dispatches_any = false;
                if cpu_bench_ok {
                    best_ms_out = Some(cpu_ms);
                }
            } else {
                tracing::info!(
                    gpu = %gpu_name,
                    cosine = format_args!("{cosine:.6}"),
                    vk_3tok_ms = format_args!("{vk_ms:.2}"),
                    cpu_3tok_ms = format_args!("{cpu_ms:.2}"),
                    speedup = format_args!("{:.2}x", cpu_ms / vk_ms.max(0.01)),
                    "Gemma3 Auto speed gate: Vulkan Single-CB beat CPU SIMD and is ACTIVE"
                );
                best_ms_out = Some(vk_ms);
            }
        } else {
            tracing::info!(
                gpu = %gpu_name,
                cosine = format_args!("{cosine:.6}"),
                "Gemma3 Vulkan Single-CB passed live full-network parity gate and is ACTIVE"
            );
        }

        self.reset_kv();
        Ok(best_ms_out)
    }

    /// Execute one autoregressive Gemma 3 decode step asynchronously on the OpenCL
    /// in-order command queue (zero mid-token `clFinish` syncs, Adreno `image2d_t`
    /// texture cache + all 6 GSQ/TurboQuant KV modes `0..=5`, 4-byte GPU argmax readback).
    fn forward_step_opencl_single_queue(
        &mut self,
        token_id: u32,
        pos: usize,
        compute_logits: bool,
        copy_full_logits: bool,
    ) -> Result<()> {
        let tok_idx = token_id as usize;
        ensure!(
            tok_idx < self.config.vocab_size,
            "token id {token_id} out of range (vocab={})",
            self.config.vocab_size
        );
        ensure!(
            pos < self.config.max_context,
            "position {pos} exceeds max_context {}",
            self.config.max_context
        );

        let raw_file = self.gguf.raw_bytes();
        let n_embd = self.config.n_embd;
        let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
        let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
        dequantize_row(self.token_embd.qtype, emb_row, &mut self.scratch.x)?;
        let emb_scale = (n_embd as f32).sqrt();
        for v in &mut self.scratch.x {
            *v *= emb_scale;
        }

        let (cl, weights) = self
            .gpu
            .as_ref()
            .and_then(GpuComputeExecutor::as_opencl)
            .ok_or_else(|| anyhow::anyhow!("OpenCL Single-Queue missing OpenCL executor"))?;
        let state = self
            .opencl_decode
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("OpenCL Single-Queue state not initialized"))?;

        // Upload embedding vector async onto the in-order queue (`2.5 KiB`).
        cl.write_f32(&state.x, &self.scratch.x, false)?;

        let n_embd_u32 = n_embd as u32;
        let n_ff_u32 = self.config.n_ff as u32;
        let head_dim_u32 = self.config.head_dim_k as u32;
        let n_head_u32 = self.config.n_head as u32;
        let n_head_kv_u32 = self.config.n_head_kv as u32;
        let q_dim_u32 = n_head_u32 * head_dim_u32;
        let k_dim_u32 = n_head_kv_u32 * head_dim_u32;
        let eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / self.config.query_pre_attn_scalar.sqrt();
        let kv_mode = state.kv_precision.shader_mode();

        for layer in &state.layers {
            let rope_theta = if layer.is_global {
                self.config.rope_freq_base_global
            } else {
                self.config.rope_freq_base_local
            };
            let end_pos = pos + 1;
            let start_pos = if !layer.is_global && end_pos > layer.kv_cap {
                state.had_swa_eviction = true;
                end_pos - layer.kv_cap
            } else {
                0
            };

            cl.enqueue_rmsnorm(
                &state.x,
                &state.norms_f32,
                &state.norm,
                n_embd_u32,
                layer.attn_norm_off,
                eps,
            )?;
            cl.enqueue_matvec(
                layer.wq_qtype,
                weights,
                layer.wq_off,
                &state.norm,
                0,
                &state.q,
                0,
                q_dim_u32,
                n_embd_u32,
            )?;
            cl.enqueue_matvec(
                layer.wk_qtype,
                weights,
                layer.wk_off,
                &state.norm,
                0,
                &state.k,
                0,
                k_dim_u32,
                n_embd_u32,
            )?;
            cl.enqueue_matvec(
                layer.wv_qtype,
                weights,
                layer.wv_off,
                &state.norm,
                0,
                &state.v,
                0,
                k_dim_u32,
                n_embd_u32,
            )?;

            cl.enqueue_qk_norm_rope_kv_write(
                &state.q,
                &state.norms_f32,
                &state.v,
                &layer.kv_ring,
                head_dim_u32,
                n_head_u32,
                false,
                pos as u32,
                layer.kv_cap as u32,
                kv_mode,
                layer.q_norm_off,
                rope_theta,
                eps,
            )?;
            cl.enqueue_qk_norm_rope_kv_write(
                &state.k,
                &state.norms_f32,
                &state.v,
                &layer.kv_ring,
                head_dim_u32,
                n_head_kv_u32,
                true,
                pos as u32,
                layer.kv_cap as u32,
                kv_mode,
                layer.k_norm_off,
                rope_theta,
                eps,
            )?;
            cl.enqueue_flash_attn_decode(
                &state.q,
                &layer.kv_ring,
                &state.attn_out,
                head_dim_u32,
                n_head_u32,
                n_head_kv_u32,
                start_pos as u32,
                end_pos as u32,
                layer.kv_cap as u32,
                kv_mode,
                attn_scale,
            )?;
            cl.enqueue_matvec(
                layer.wo_qtype,
                weights,
                layer.wo_off,
                &state.attn_out,
                0,
                &state.proj,
                0,
                n_embd_u32,
                q_dim_u32,
            )?;
            if let Some(post_off) = layer.post_attn_norm_off {
                cl.enqueue_rmsnorm(
                    &state.proj,
                    &state.norms_f32,
                    &state.norm,
                    n_embd_u32,
                    post_off,
                    eps,
                )?;
                cl.enqueue_binary(
                    OpenClKernelKind::AddF32,
                    &state.x,
                    &state.norm,
                    &state.x,
                    n_embd_u32,
                )?;
            } else {
                cl.enqueue_binary(
                    OpenClKernelKind::AddF32,
                    &state.x,
                    &state.proj,
                    &state.x,
                    n_embd_u32,
                )?;
            }

            cl.enqueue_rmsnorm(
                &state.x,
                &state.norms_f32,
                &state.norm,
                n_embd_u32,
                layer.ffn_norm_off,
                eps,
            )?;
            cl.enqueue_matvec(
                layer.wgate_qtype,
                weights,
                layer.wgate_off,
                &state.norm,
                0,
                &state.ffn_gate,
                0,
                n_ff_u32,
                n_embd_u32,
            )?;
            cl.enqueue_matvec(
                layer.wup_qtype,
                weights,
                layer.wup_off,
                &state.norm,
                0,
                &state.ffn_up,
                0,
                n_ff_u32,
                n_embd_u32,
            )?;
            cl.enqueue_binary(
                OpenClKernelKind::GegluMulF32,
                &state.ffn_gate,
                &state.ffn_up,
                &state.ffn_hidden,
                n_ff_u32,
            )?;
            cl.enqueue_matvec(
                layer.wdown_qtype,
                weights,
                layer.wdown_off,
                &state.ffn_hidden,
                0,
                &state.proj,
                0,
                n_embd_u32,
                n_ff_u32,
            )?;
            if let Some(post_ffw) = layer.post_ffw_norm_off {
                cl.enqueue_rmsnorm(
                    &state.proj,
                    &state.norms_f32,
                    &state.norm,
                    n_embd_u32,
                    post_ffw,
                    eps,
                )?;
                cl.enqueue_binary(
                    OpenClKernelKind::AddF32,
                    &state.x,
                    &state.norm,
                    &state.x,
                    n_embd_u32,
                )?;
            } else {
                cl.enqueue_binary(
                    OpenClKernelKind::AddF32,
                    &state.x,
                    &state.proj,
                    &state.x,
                    n_embd_u32,
                )?;
            }
        }

        let use_cpu_shortlist = compute_logits
            && self.greedy_argmax_only
            && !copy_full_logits
            && !self.active_turn_shortlist.is_empty();
        let want_gpu_argmax =
            compute_logits && self.greedy_argmax_only && !copy_full_logits && !use_cpu_shortlist;
        if compute_logits {
            let vocab_u32 = self.config.vocab_size as u32;
            cl.enqueue_rmsnorm(
                &state.x,
                &state.norms_f32,
                &state.norm,
                n_embd_u32,
                state.output_norm_off,
                eps,
            )?;
            if !use_cpu_shortlist {
                cl.enqueue_matvec(
                    state.lm_qtype,
                    weights,
                    state.lm_off,
                    &state.norm,
                    0,
                    &state.logits,
                    0,
                    vocab_u32,
                    n_embd_u32,
                )?;
                if self.config.final_logit_softcapping > 0.0 && !want_gpu_argmax {
                    cl.enqueue_logit_softcap(
                        &state.logits,
                        vocab_u32,
                        self.config.final_logit_softcapping,
                    )?;
                }
                if want_gpu_argmax {
                    cl.enqueue_argmax(
                        &state.logits,
                        &state.argmax_pvals,
                        &state.argmax_pids,
                        &state.argmax_out_id,
                        vocab_u32,
                    )?;
                }
            }
        }

        state.gpu_seq_len = pos + 1;
        if use_cpu_shortlist {
            cl.read_f32_sync(&state.norm, &mut self.scratch.normed)?;
            let best_id = self.pool.matvec_argmax(
                self.gguf.raw_bytes(),
                &self.output_weight,
                &self.scratch.normed,
                &mut self.scratch.act_q8,
                self.cpu_isa,
                Some(self.active_turn_shortlist.as_slice()),
            )?;
            self.last_greedy_argmax = Some(FusedGreedyOutcome::from_candidate(
                best_id,
                self.config.vocab_size,
            ));
        } else if want_gpu_argmax {
            let tok = cl.read_u32_sync(&state.argmax_out_id)?;
            self.last_greedy_argmax = Some(FusedGreedyOutcome::from_candidate(
                Some(tok),
                self.config.vocab_size,
            ));
        } else if compute_logits {
            cl.read_f32_sync(&state.logits, &mut self.scratch.logits)?;
            self.last_greedy_argmax = None;
        } else {
            self.last_greedy_argmax = None;
        }
        Ok(())
    }

    /// Verify OpenCL Single-Queue full-network cosine/argmax parity vs CPU SIMD and
    /// (in `Auto` mode) race 3 greedy decode steps against `baseline_ms` (CPU SIMD or Vulkan).
    fn verify_and_gate_opencl_single_queue(
        &mut self,
        device_pref: ComputeDevicePreference,
        baseline_ms: Option<f64>,
    ) -> Result<()> {
        let bos_id = self
            .tokenizer
            .bos_id
            .min(self.config.vocab_size.saturating_sub(1) as u32);
        let probe_toks = [
            bos_id,
            (bos_id + 1) % (self.config.vocab_size as u32),
            (bos_id + 2) % (self.config.vocab_size as u32),
            (bos_id + 3) % (self.config.vocab_size as u32),
        ];
        let gpu_name = self
            .gpu
            .as_ref()
            .map(|g| g.device_name().to_string())
            .unwrap_or_else(|| "opencl".to_string());

        let saved_cl = self.opencl_decode.take();
        let saved_disp = self.gpu_dispatches_any;
        self.gpu_dispatches_any = false;
        self.greedy_argmax_only = false;
        let cpu_res = self.forward_step(probe_toks[0], 0, true);
        if let Err(err) = cpu_res {
            self.opencl_decode = saved_cl;
            self.gpu_dispatches_any = saved_disp;
            self.reset_kv();
            return Err(err);
        }
        let cpu_logits = self.scratch.logits.clone();
        let cpu_argmax = crate::engine::gguf_loader::greedy_argmax_f32(&cpu_logits);
        self.kv_cache.clear();
        self.opencl_decode = saved_cl;
        self.gpu_dispatches_any = saved_disp;

        let cl_res = self.forward_step_opencl_single_queue(probe_toks[0], 0, true, true);
        let mut parity_err: Option<String> = None;
        let mut cosine = 0.0f64;
        match cl_res {
            Err(err) => parity_err = Some(format!("OpenCL Single-Queue execution failed: {err}")),
            Ok(()) => {
                let cl_logits = &self.scratch.logits;
                if !cl_logits.iter().all(|v| v.is_finite()) {
                    parity_err = Some("OpenCL Single-Queue emitted NaN/Inf logits".to_string());
                } else {
                    let (mut dot, mut na, mut nb) = (0.0f64, 0.0f64, 0.0f64);
                    for (&a, &b) in cpu_logits.iter().zip(cl_logits.iter()) {
                        let (af, bf) = (f64::from(a), f64::from(b));
                        dot += af * bf;
                        na += af * af;
                        nb += bf * bf;
                    }
                    let denom = (na * nb).sqrt();
                    cosine = if denom > 0.0 { dot / denom } else { 1.0 };
                    let cl_logits_argmax = crate::engine::gguf_loader::greedy_argmax_f32(cl_logits);
                    if let Some(cl) = &mut self.opencl_decode {
                        cl.clear_seq();
                    }
                    self.greedy_argmax_only = true;
                    let arg_res =
                        self.forward_step_opencl_single_queue(probe_toks[0], 0, true, false);
                    self.greedy_argmax_only = false;
                    let gpu_argmax = self.last_greedy_argmax.take();
                    let min_cosine = match self.opencl_decode.as_ref().map(|c| c.kv_precision) {
                        Some(Gemma3OpenClKvPrecision::RotatedQ2_0) => 0.980,
                        Some(
                            Gemma3OpenClKvPrecision::TurboQuantK4V2
                            | Gemma3OpenClKvPrecision::TurboQuantK3V2,
                        ) => 0.988,
                        Some(
                            Gemma3OpenClKvPrecision::GsqQ4_0 | Gemma3OpenClKvPrecision::RotatedQ4_0,
                        ) => 0.992,
                        _ => 0.995,
                    };
                    if let Err(err) = arg_res {
                        parity_err = Some(format!("OpenCL GPU argmax failed: {err}"));
                    } else if cosine < min_cosine
                        || cl_logits_argmax != cpu_argmax
                        || cpu_argmax == super::gguf_loader::NON_FINITE_LOGITS_HALT_ID
                        || gpu_argmax != Some(FusedGreedyOutcome::Finite(cpu_argmax))
                    {
                        parity_err = Some(format!(
                            "OpenCL Single-Queue parity mismatch on {gpu_name}: cosine={cosine:.6} (min={min_cosine:.3}), cpu_argmax={cpu_argmax}, cl_argmax={cl_logits_argmax}, gpu_argmax={gpu_argmax:?}"
                        ));
                    }
                }
            }
        }

        if let Some(reason) = parity_err {
            self.reset_kv();
            if matches!(
                device_pref,
                ComputeDevicePreference::OpenCl | ComputeDevicePreference::OpenClOrdinal(_)
            ) {
                bail!("{reason}");
            }
            tracing::warn!(gpu = %gpu_name, reason = %reason, "Gemma3 OpenCL Single-Queue failed live parity gate in Auto mode; releasing OpenCL");
            self.opencl_decode = None;
            self.gpu = None;
            self.gpu_dispatches_any = false;
            return Ok(());
        }

        let skip_bench = std::env::var("SELFWARE_OPENCL_SKIP_BENCH")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if device_pref == ComputeDevicePreference::Auto
            && !skip_bench
            && self.config.max_context >= 4
        {
            let steps = 3usize;
            self.greedy_argmax_only = true;
            let cl_t0 = Instant::now();
            let mut cl_ok = true;
            for s in 0..steps {
                if self
                    .forward_step_opencl_single_queue(probe_toks[s + 1], s + 1, true, false)
                    .is_err()
                {
                    cl_ok = false;
                    break;
                }
            }
            let cl_ms = cl_t0.elapsed().as_secs_f64() * 1000.0;
            self.greedy_argmax_only = false;
            self.last_greedy_argmax = None;

            let ref_ms = if let Some(bms) = baseline_ms {
                bms
            } else {
                let saved_cl = self.opencl_decode.take();
                let saved_disp = self.gpu_dispatches_any;
                self.gpu_dispatches_any = false;
                self.kv_cache.clear();
                let _pin = MobilePcorePinGuard::enter();
                let _ = self.forward_step(probe_toks[0], 0, false);
                self.greedy_argmax_only = self.config.vocab_size >= 8_192;
                let cpu_t0 = Instant::now();
                for s in 0..steps {
                    let _ = self.forward_step(probe_toks[s + 1], s + 1, true);
                }
                let cms = cpu_t0.elapsed().as_secs_f64() * 1000.0;
                self.greedy_argmax_only = false;
                self.last_greedy_argmax = None;
                self.kv_cache.clear();
                self.opencl_decode = saved_cl;
                self.gpu_dispatches_any = saved_disp;
                cms
            };

            if !cl_ok || ref_ms <= cl_ms {
                tracing::info!(
                    gpu = %gpu_name,
                    cosine = format_args!("{cosine:.6}"),
                    opencl_3tok_ms = format_args!("{cl_ms:.2}"),
                    baseline_3tok_ms = format_args!("{ref_ms:.2}"),
                    "Gemma3 Auto 3-way race: baseline beat OpenCL Single-Queue; releasing OpenCL"
                );
                self.opencl_decode = None;
                self.gpu = None;
                self.gpu_dispatches_any = false;
            } else {
                tracing::info!(
                    gpu = %gpu_name,
                    cosine = format_args!("{cosine:.6}"),
                    opencl_3tok_ms = format_args!("{cl_ms:.2}"),
                    baseline_3tok_ms = format_args!("{ref_ms:.2}"),
                    speedup = format_args!("{:.2}x", ref_ms / cl_ms.max(0.01)),
                    "Gemma3 Auto 3-way race: OpenCL Single-Queue WON and is ACTIVE"
                );
            }
        }
        self.reset_kv();
        Ok(())
    }

    /// In `Auto` mode on Android/Linux, if an eligible OpenCL GPU (e.g. Adreno `image2d_t`,
    /// PowerVR, Mali) is present alongside CPU/Vulkan, race OpenCL Single-Queue live and
    /// promote it ONLY if it passes full-network parity AND measurably beats the incumbent.
    fn try_race_opencl_single_queue_in_auto(
        &mut self,
        chosen_precision: KvPrecision,
        incumbent_ms: Option<f64>,
    ) {
        let OpenClProbeStatus::Available { devices } = OpenClComputeBackend::probe() else {
            return;
        };
        let allow_sw = std::env::var("SELFWARE_ALLOW_SOFTWARE_OPENCL")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        if !devices
            .iter()
            .any(|d| d.supports_selfware_compute(allow_sw))
        {
            return;
        }
        let Ok(Some(ocl_exec)) = (unsafe {
            GpuComputeExecutor::try_open_for_weights_with_props(
                ComputeDevicePreference::OpenCl,
                self.gguf.raw_bytes(),
                self.gguf.weight_memory_properties(),
            )
        }) else {
            return;
        };
        let Some((cl_backend, cl_weights)) = ocl_exec.as_opencl() else {
            return;
        };
        let Ok(Some(ocl_state)) = Gemma3OpenClDecodeState::try_new(
            cl_backend,
            cl_weights,
            &self.config,
            chosen_precision,
            &self.output_weight,
            &self.output_norm,
            &self.layers,
        ) else {
            return;
        };

        // Temporarily swap in OpenCL while keeping incumbent Vulkan/CPU state intact for rollback.
        // CRITICAL DROP ORDER: declare `prev_gpu` BEFORE `prev_vk` so `prev_vk` (VkBuffers)
        // ALWAYS drops before `prev_gpu` (VkDevice) even on unwind!
        let prev_gpu = self.gpu.take();
        let prev_vk = self.vulkan_decode.take();
        let prev_disp = self.gpu_dispatches_any;
        self.gpu = Some(ocl_exec);
        self.opencl_decode = Some(ocl_state);
        self.gpu_dispatches_any = true;

        let _ =
            self.verify_and_gate_opencl_single_queue(ComputeDevicePreference::Auto, incumbent_ms);
        if self.opencl_decode.is_none() {
            // Incumbent won — restore Vulkan/CPU cleanly (OpenCL already released).
            self.gpu = prev_gpu;
            self.vulkan_decode = prev_vk;
            self.gpu_dispatches_any = prev_disp;
        } else {
            // OpenCL won — explicitly release Vulkan buffers BEFORE VkDevice.
            drop(prev_vk);
            drop(prev_gpu);
        }
    }

    /// Batched multi-token (`B = 2..=16`) single-command-buffer Apple Metal
    /// prompt prefill chunk for Gemma 3, keeping `metal_decode` GPU KV buffers
    /// 100% synchronized across both global and SWA layers (including exact
    /// causal ring ordering whenever a local SWA window wraps mid-chunk).
    fn forward_prefill_chunk_metal_single_cb(
        &mut self,
        token_ids: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
        copy_logits_to_scratch: bool,
    ) -> Result<()> {
        let batch_size = token_ids.len();
        if batch_size == 0 {
            return Ok(());
        }
        if batch_size == 1 {
            return self.forward_step_metal_single_cb(
                token_ids[0],
                start_pos,
                compute_last_logits,
                copy_logits_to_scratch,
            );
        }
        if batch_size > METAL_PREFILL_BATCH_SIZE {
            let mut offset = 0usize;
            while offset < batch_size {
                let chunk_len = (batch_size - offset).min(METAL_PREFILL_BATCH_SIZE);
                let is_last = offset + chunk_len == batch_size;
                self.forward_prefill_chunk_metal_single_cb(
                    &token_ids[offset..offset + chunk_len],
                    start_pos + offset,
                    compute_last_logits && is_last,
                    copy_logits_to_scratch,
                )?;
                offset += chunk_len;
            }
            return Ok(());
        }

        let (metal, weight_region) = self
            .gpu
            .as_ref()
            .and_then(GpuComputeExecutor::as_metal)
            .ok_or_else(|| anyhow::anyhow!("Metal executor unavailable for Gemma3 prefill"))?;
        let md = self
            .metal_decode
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Gemma3MetalDecodeState not initialized"))?;

        md.ensure_kv_allocated(metal)?;
        md.ensure_prefill_scratch(metal, &self.config, batch_size)?;
        let active_lora_metal: Option<(&Gemma3LoraAdapter, &MetalWeightRegion)> =
            if let Some(active_id) = self.active_lora_id.as_deref() {
                let loaded = self.lora_adapters.get(active_id).ok_or_else(|| {
                    anyhow::anyhow!("active LoRA adapter `{active_id}` missing from registry")
                })?;
                let lora_region = loaded.metal_region.as_ref().ok_or_else(|| {
                    anyhow::anyhow!("active LoRA adapter `{active_id}` has no Metal weight slab")
                })?;
                let max_out_dim = (self.config.n_head * self.config.head_dim_k)
                    .max(self.config.n_head_kv * self.config.head_dim_k)
                    .max(self.config.n_embd)
                    .max(self.config.n_ff);
                md.prefill
                    .as_mut()
                    .expect("prefill scratch allocated")
                    .ensure_lora_scratch(metal, loaded.adapter.rank, max_out_dim)?;
                Some((&loaded.adapter, lora_region))
            } else {
                None
            };

        let n_embd = self.config.n_embd;
        let n_ff = self.config.n_ff;
        let n_head = self.config.n_head;
        let n_head_kv = self.config.n_head_kv;
        let head_dim_k = self.config.head_dim_k;
        let q_dim = n_head * head_dim_k;
        let kv_dim = n_head_kv * head_dim_k;
        let rope_dim = self.config.rope_dim;
        let rms_eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / self.config.query_pre_attn_scalar.sqrt();
        let attn_cap = self.config.attn_logit_softcapping;
        let kv_prec = md.kv_precision.as_kv_precision();
        let is_compressed = md.kv_precision.is_compressed();
        let f32_bytes = std::mem::size_of::<f32>();

        // 1. Dequantize all B token embeddings directly into UMA `pf.x` + sqrt(n_embd) scale.
        let raw_file = self.gguf.raw_bytes();
        let emb_scale = (n_embd as f32).sqrt();
        {
            let pf = md.prefill.as_mut().expect("prefill scratch allocated");
            let x_host = pf.x.as_mut_slice::<f32>()?;
            for (t, &tok) in token_ids.iter().enumerate() {
                let tok_idx = tok as usize;
                let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
                let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
                let dst = &mut x_host[t * n_embd..(t + 1) * n_embd];
                dequantize_row(self.token_embd.qtype, emb_row, dst)?;
                for v in dst.iter_mut() {
                    *v *= emb_scale;
                }
            }
        }

        let pf = md.prefill.as_ref().expect("prefill scratch allocated");

        // 2. Encode ALL transformer blocks for the entire B-token chunk in ONE command buffer.
        let mut batch = metal.begin_concurrent_batch()?;
        let n_layers = self.layers.len();
        for (layer_idx, (layer, gpu_layer)) in self.layers.iter().zip(md.layers.iter()).enumerate()
        {
            let k_cache = gpu_layer.k_cache.as_ref().expect("GPU k_cache allocated");
            let v_cache = gpu_layer.v_cache.as_ref().expect("GPU v_cache allocated");
            let layer_lora_metal = active_lora_metal.map(|(ad, reg)| (&ad.layers[layer_idx], reg));

            // 2a. Concurrent pre-attention RMSNorm across all B tokens.
            batch.encode_rmsnorm_region_batch(
                &pf.x,
                0,
                weight_region,
                layer.attn_norm_ref.byte_offset,
                layer.attn_norm_ref.qtype,
                &pf.norm,
                0,
                n_embd,
                batch_size,
                rms_eps,
            )?;
            batch.memory_barrier()?;

            // 2b. Concurrent multi-token Q/K/V GEMM.
            batch.encode_matvec_multi_token(
                layer.attn_q.qtype,
                weight_region,
                layer.attn_q.range.start,
                layer.attn_q.out_rows,
                layer.attn_q.in_cols,
                batch_size,
                &pf.norm,
                0,
                &pf.q,
                0,
            )?;
            batch.encode_matvec_multi_token(
                layer.attn_k.qtype,
                weight_region,
                layer.attn_k.range.start,
                layer.attn_k.out_rows,
                layer.attn_k.in_cols,
                batch_size,
                &pf.norm,
                0,
                &pf.k,
                0,
            )?;
            batch.encode_matvec_multi_token(
                layer.attn_v.qtype,
                weight_region,
                layer.attn_v.range.start,
                layer.attn_v.out_rows,
                layer.attn_v.in_cols,
                batch_size,
                &pf.norm,
                0,
                &pf.v,
                0,
            )?;
            batch.memory_barrier()?;
            if let Some((ll, lora_region)) = layer_lora_metal {
                let l_tmp = pf
                    .lora_tmp
                    .as_ref()
                    .expect("Metal prefill lora_tmp allocated");
                let l_delta = pf
                    .lora_delta
                    .as_ref()
                    .expect("Metal prefill lora_delta allocated");
                if let Some(p) = &ll.attn_q {
                    encode_metal_lora_delta_batch(
                        &mut batch,
                        lora_region,
                        p,
                        batch_size,
                        &pf.norm,
                        &pf.q,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
                if let Some(p) = &ll.attn_k {
                    encode_metal_lora_delta_batch(
                        &mut batch,
                        lora_region,
                        p,
                        batch_size,
                        &pf.norm,
                        &pf.k,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
                if let Some(p) = &ll.attn_v {
                    encode_metal_lora_delta_batch(
                        &mut batch,
                        lora_region,
                        p,
                        batch_size,
                        &pf.norm,
                        &pf.v,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
            }

            // 2c & 2d. QK-norm + RoPE + KV write + causal FlashAttention-2.
            //
            // On global layers (or local SWA layers before the ring wraps), all
            // B tokens write strictly disjoint never-read slots so Stage 1
            // (writes) and Stage 2 (attentions) execute fully concurrently.
            // Once an SWA ring wraps (`start_pos + batch_size > kv_capacity`),
            // step strictly per token (`write -> barrier -> attend -> barrier`)
            // so token `t` never overwrites a ring slot still needed by `t - 1`.
            let (rope_theta, rope_scaling_factor) = if gpu_layer.is_global {
                (
                    self.config.rope_freq_base_global,
                    self.config.rope_scaling_factor,
                )
            } else {
                (self.config.rope_freq_base_local, 1.0f32)
            };
            let can_batch_kv = gpu_layer.is_global
                || (start_pos.saturating_add(batch_size) <= gpu_layer.kv_capacity);

            let inv_freq_buf = if gpu_layer.is_global {
                &md.inv_freq_global
            } else {
                &md.inv_freq_local
            };
            if can_batch_kv {
                for t in 0..batch_size {
                    let pos = start_pos + t;
                    if kv_prec == KvPrecision::TurboQuantK3V2 {
                        batch.encode_lfm3_qkv_prep_and_kv_write_turboquant_k3v2(
                            &pf.q,
                            t * q_dim * f32_bytes,
                            &pf.k,
                            t * kv_dim * f32_bytes,
                            &pf.v,
                            t * kv_dim * f32_bytes,
                            weight_region,
                            layer.attn_q_norm_ref.byte_offset,
                            layer.attn_q_norm_ref.qtype,
                            layer.attn_k_norm_ref.byte_offset,
                            layer.attn_k_norm_ref.qtype,
                            inv_freq_buf,
                            0,
                            k_cache,
                            0,
                            v_cache,
                            0,
                            n_head,
                            n_head_kv,
                            head_dim_k,
                            rope_dim,
                            pos,
                            gpu_layer.kv_capacity,
                            rms_eps,
                        )?;
                    } else {
                        batch.encode_gemma3_qkv_prep_and_kv_write_precision(
                            kv_prec,
                            &pf.q,
                            t * q_dim * f32_bytes,
                            &pf.k,
                            t * kv_dim * f32_bytes,
                            &pf.v,
                            t * kv_dim * f32_bytes,
                            weight_region,
                            layer.attn_q_norm_ref.byte_offset,
                            layer.attn_q_norm_ref.qtype,
                            layer.attn_k_norm_ref.byte_offset,
                            layer.attn_k_norm_ref.qtype,
                            k_cache,
                            0,
                            v_cache,
                            0,
                            n_head,
                            n_head_kv,
                            head_dim_k,
                            rope_dim,
                            rope_theta,
                            rope_scaling_factor,
                            pos,
                            gpu_layer.kv_capacity,
                            rms_eps,
                            false,
                        )?;
                    }
                }
                batch.memory_barrier()?;

                for t in 0..batch_size {
                    let end_pos = start_pos + t + 1;
                    let attn_start = if gpu_layer.is_global {
                        0
                    } else {
                        end_pos.saturating_sub(gpu_layer.kv_capacity)
                    };
                    if kv_prec == KvPrecision::TurboQuantK3V2 {
                        batch.encode_flash_attn_decode_turboquant_k3v2(
                            &pf.q,
                            t * q_dim * f32_bytes,
                            k_cache,
                            0,
                            v_cache,
                            0,
                            &pf.attn_out,
                            t * q_dim * f32_bytes,
                            n_head,
                            n_head_kv,
                            head_dim_k,
                            attn_start,
                            end_pos,
                            gpu_layer.kv_capacity,
                            attn_scale,
                            attn_cap,
                            false,
                        )?;
                    } else if is_compressed {
                        batch.encode_flash_attn_decode_compressed(
                            kv_prec,
                            &pf.q,
                            t * q_dim * f32_bytes,
                            k_cache,
                            0,
                            v_cache,
                            0,
                            &pf.attn_out,
                            t * q_dim * f32_bytes,
                            n_head,
                            n_head_kv,
                            head_dim_k,
                            attn_start,
                            end_pos,
                            gpu_layer.kv_capacity,
                            attn_scale,
                            attn_cap,
                            false,
                        )?;
                    } else {
                        batch.encode_flash_attn_decode_f16(
                            &pf.q,
                            t * q_dim * f32_bytes,
                            k_cache,
                            0,
                            v_cache,
                            0,
                            &pf.attn_out,
                            t * q_dim * f32_bytes,
                            n_head,
                            n_head_kv,
                            head_dim_k,
                            attn_start,
                            end_pos,
                            gpu_layer.kv_capacity,
                            attn_scale,
                            attn_cap,
                            false,
                        )?;
                    }
                }
                batch.memory_barrier()?;
            } else {
                for t in 0..batch_size {
                    let pos = start_pos + t;
                    let end_pos = pos + 1;
                    let attn_start = end_pos.saturating_sub(gpu_layer.kv_capacity);
                    if kv_prec == KvPrecision::TurboQuantK3V2 {
                        batch.encode_lfm3_qkv_prep_and_kv_write_turboquant_k3v2(
                            &pf.q,
                            t * q_dim * f32_bytes,
                            &pf.k,
                            t * kv_dim * f32_bytes,
                            &pf.v,
                            t * kv_dim * f32_bytes,
                            weight_region,
                            layer.attn_q_norm_ref.byte_offset,
                            layer.attn_q_norm_ref.qtype,
                            layer.attn_k_norm_ref.byte_offset,
                            layer.attn_k_norm_ref.qtype,
                            inv_freq_buf,
                            0,
                            k_cache,
                            0,
                            v_cache,
                            0,
                            n_head,
                            n_head_kv,
                            head_dim_k,
                            rope_dim,
                            pos,
                            gpu_layer.kv_capacity,
                            rms_eps,
                        )?;
                    } else {
                        batch.encode_gemma3_qkv_prep_and_kv_write_precision(
                            kv_prec,
                            &pf.q,
                            t * q_dim * f32_bytes,
                            &pf.k,
                            t * kv_dim * f32_bytes,
                            &pf.v,
                            t * kv_dim * f32_bytes,
                            weight_region,
                            layer.attn_q_norm_ref.byte_offset,
                            layer.attn_q_norm_ref.qtype,
                            layer.attn_k_norm_ref.byte_offset,
                            layer.attn_k_norm_ref.qtype,
                            k_cache,
                            0,
                            v_cache,
                            0,
                            n_head,
                            n_head_kv,
                            head_dim_k,
                            rope_dim,
                            rope_theta,
                            rope_scaling_factor,
                            pos,
                            gpu_layer.kv_capacity,
                            rms_eps,
                            false,
                        )?;
                    }
                    batch.memory_barrier()?;
                    if kv_prec == KvPrecision::TurboQuantK3V2 {
                        batch.encode_flash_attn_decode_turboquant_k3v2(
                            &pf.q,
                            t * q_dim * f32_bytes,
                            k_cache,
                            0,
                            v_cache,
                            0,
                            &pf.attn_out,
                            t * q_dim * f32_bytes,
                            n_head,
                            n_head_kv,
                            head_dim_k,
                            attn_start,
                            end_pos,
                            gpu_layer.kv_capacity,
                            attn_scale,
                            attn_cap,
                            false,
                        )?;
                    } else if is_compressed {
                        batch.encode_flash_attn_decode_compressed(
                            kv_prec,
                            &pf.q,
                            t * q_dim * f32_bytes,
                            k_cache,
                            0,
                            v_cache,
                            0,
                            &pf.attn_out,
                            t * q_dim * f32_bytes,
                            n_head,
                            n_head_kv,
                            head_dim_k,
                            attn_start,
                            end_pos,
                            gpu_layer.kv_capacity,
                            attn_scale,
                            attn_cap,
                            false,
                        )?;
                    } else {
                        batch.encode_flash_attn_decode_f16(
                            &pf.q,
                            t * q_dim * f32_bytes,
                            k_cache,
                            0,
                            v_cache,
                            0,
                            &pf.attn_out,
                            t * q_dim * f32_bytes,
                            n_head,
                            n_head_kv,
                            head_dim_k,
                            attn_start,
                            end_pos,
                            gpu_layer.kv_capacity,
                            attn_scale,
                            attn_cap,
                            false,
                        )?;
                    }
                    batch.memory_barrier()?;
                }
            }

            // 2e. Batched attn_output -> concurrent post_attention_norm -> batched residual add.
            batch.encode_matvec_multi_token(
                layer.attn_output.qtype,
                weight_region,
                layer.attn_output.range.start,
                layer.attn_output.out_rows,
                layer.attn_output.in_cols,
                batch_size,
                &pf.attn_out,
                0,
                &pf.proj,
                0,
            )?;
            batch.memory_barrier()?;
            if let Some((ll, lora_region)) = layer_lora_metal {
                if let Some(p) = &ll.attn_o {
                    let l_tmp = pf
                        .lora_tmp
                        .as_ref()
                        .expect("Metal prefill lora_tmp allocated");
                    let l_delta = pf
                        .lora_delta
                        .as_ref()
                        .expect("Metal prefill lora_delta allocated");
                    encode_metal_lora_delta_batch(
                        &mut batch,
                        lora_region,
                        p,
                        batch_size,
                        &pf.attn_out,
                        &pf.proj,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
            }
            batch.encode_rmsnorm_region_batch(
                &pf.proj,
                0,
                weight_region,
                layer.post_attention_norm_ref.byte_offset,
                layer.post_attention_norm_ref.qtype,
                &pf.norm,
                0,
                n_embd,
                batch_size,
                rms_eps,
            )?;
            batch.memory_barrier()?;
            batch.encode_vec_add(&pf.x, 0, &pf.norm, 0, batch_size * n_embd)?;
            batch.memory_barrier()?;

            // 2f. Batched GEGLU FFN -> concurrent post_ffw_norm -> batched residual add.
            batch.encode_rmsnorm_region_batch(
                &pf.x,
                0,
                weight_region,
                layer.ffn_norm_ref.byte_offset,
                layer.ffn_norm_ref.qtype,
                &pf.norm,
                0,
                n_embd,
                batch_size,
                rms_eps,
            )?;
            batch.memory_barrier()?;
            batch.encode_matvec_multi_token(
                layer.ffn_gate.qtype,
                weight_region,
                layer.ffn_gate.range.start,
                layer.ffn_gate.out_rows,
                layer.ffn_gate.in_cols,
                batch_size,
                &pf.norm,
                0,
                &pf.ffn_gate,
                0,
            )?;
            batch.encode_matvec_multi_token(
                layer.ffn_up.qtype,
                weight_region,
                layer.ffn_up.range.start,
                layer.ffn_up.out_rows,
                layer.ffn_up.in_cols,
                batch_size,
                &pf.norm,
                0,
                &pf.ffn_up,
                0,
            )?;
            batch.memory_barrier()?;
            if let Some((ll, lora_region)) = layer_lora_metal {
                let l_tmp = pf
                    .lora_tmp
                    .as_ref()
                    .expect("Metal prefill lora_tmp allocated");
                let l_delta = pf
                    .lora_delta
                    .as_ref()
                    .expect("Metal prefill lora_delta allocated");
                if let Some(p) = &ll.ffn_gate {
                    encode_metal_lora_delta_batch(
                        &mut batch,
                        lora_region,
                        p,
                        batch_size,
                        &pf.norm,
                        &pf.ffn_gate,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
                if let Some(p) = &ll.ffn_up {
                    encode_metal_lora_delta_batch(
                        &mut batch,
                        lora_region,
                        p,
                        batch_size,
                        &pf.norm,
                        &pf.ffn_up,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
            }
            batch.encode_geglu_mul(
                &pf.ffn_gate,
                0,
                &pf.ffn_up,
                0,
                &pf.ffn_hidden,
                0,
                batch_size * n_ff,
            )?;
            batch.memory_barrier()?;
            batch.encode_matvec_multi_token(
                layer.ffn_down.qtype,
                weight_region,
                layer.ffn_down.range.start,
                layer.ffn_down.out_rows,
                layer.ffn_down.in_cols,
                batch_size,
                &pf.ffn_hidden,
                0,
                &pf.proj,
                0,
            )?;
            batch.memory_barrier()?;
            if let Some((ll, lora_region)) = layer_lora_metal {
                if let Some(p) = &ll.ffn_down {
                    let l_tmp = pf
                        .lora_tmp
                        .as_ref()
                        .expect("Metal prefill lora_tmp allocated");
                    let l_delta = pf
                        .lora_delta
                        .as_ref()
                        .expect("Metal prefill lora_delta allocated");
                    encode_metal_lora_delta_batch(
                        &mut batch,
                        lora_region,
                        p,
                        batch_size,
                        &pf.ffn_hidden,
                        &pf.proj,
                        l_tmp,
                        l_delta,
                    )?;
                    batch.memory_barrier()?;
                }
            }
            batch.encode_rmsnorm_region_batch(
                &pf.proj,
                0,
                weight_region,
                layer.post_ffw_norm_ref.byte_offset,
                layer.post_ffw_norm_ref.qtype,
                &pf.norm,
                0,
                n_embd,
                batch_size,
                rms_eps,
            )?;
            batch.memory_barrier()?;
            batch.encode_vec_add(&pf.x, 0, &pf.norm, 0, batch_size * n_embd)?;
            if layer_idx + 1 < n_layers || compute_last_logits {
                batch.memory_barrier()?;
            }
        }

        // 3. Final RMSNorm + vocabulary projection ONLY for the last token in the batch.
        if compute_last_logits {
            let last_x_off = (batch_size - 1) * n_embd * f32_bytes;
            batch.encode_rmsnorm_region(
                &pf.x,
                last_x_off,
                weight_region,
                self.output_norm_ref.byte_offset,
                self.output_norm_ref.qtype,
                &md.norm,
                0,
                n_embd,
                rms_eps,
            )?;
            batch.memory_barrier()?;
            batch.encode_matvec_quant(
                self.output_weight.qtype,
                weight_region,
                self.output_weight.range.start,
                self.output_weight.out_rows,
                self.output_weight.in_cols,
                &md.norm,
                0,
                &md.logits,
                0,
            )?;
            if self.config.final_logit_softcapping > 0.0 {
                batch.memory_barrier()?;
                batch.encode_logit_softcap(
                    &md.logits,
                    0,
                    self.config.vocab_size,
                    self.config.final_logit_softcapping,
                )?;
            }
        }

        // 4. ONE GPU synchronization for the entire B-token prefill chunk.
        batch.commit_and_wait()?;
        md.record_written_pos(start_pos + batch_size - 1);

        if compute_last_logits && copy_logits_to_scratch {
            let gpu_logits = &md.logits.as_slice::<f32>()?[..self.config.vocab_size];
            self.scratch.logits.copy_from_slice(gpu_logits);
        }

        Ok(())
    }

    /// Micro-batched multi-token prompt prefill (`B >= 2`) over consecutive
    /// positions `start_pos .. start_pos + token_ids.len()`.
    ///
    /// Batches Q/K/V, output projection, and GEGLU FFN across all `B` tokens
    /// simultaneously (using [`matvec_batch_q8_0_with_acts`] on CPU and
    /// `encode_matvec_multi_token` / `matvec_quant_multi_token` on Metal),
    /// while running RoPE + KV append + causal SWA/Full attention strictly
    /// per-token in causal order so outputs match token-by-token prefill.
    fn forward_prefill_batch_with_logits_copy(
        &mut self,
        token_ids: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
        copy_metal_logits: bool,
    ) -> Result<()> {
        let batch_size = token_ids.len();
        if batch_size == 0 {
            return Ok(());
        }
        if batch_size == 1 {
            return self.forward_step_with_logits_copy(
                token_ids[0],
                start_pos,
                compute_last_logits,
                copy_metal_logits,
            );
        }

        let end_pos = start_pos
            .checked_add(batch_size)
            .ok_or_else(|| anyhow::anyhow!("prefill sequence position overflow"))?;
        ensure!(
            end_pos <= self.config.max_context,
            "prefill range [{start_pos}..{end_pos}) exceeds max_context {}",
            self.config.max_context
        );
        for &tok in token_ids {
            ensure!(
                (tok as usize) < self.config.vocab_size,
                "token_id {tok} out of range for vocab_size {}",
                self.config.vocab_size
            );
        }

        if self.uses_metal_single_cb()
            && self
                .gpu
                .as_ref()
                .and_then(GpuComputeExecutor::as_metal)
                .is_some()
        {
            match self.forward_prefill_chunk_metal_single_cb(
                token_ids,
                start_pos,
                compute_last_logits,
                copy_metal_logits,
            ) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    if let Some(gpu) = &self.gpu {
                        record_gpu_fallback(
                            gpu,
                            &self.gpu_runtime_fallback,
                            &mut self.gpu_fallback_warned,
                            "metal_single_cb_prefill",
                            &err,
                        );
                    } else {
                        self.gpu_runtime_fallback.store(true, Ordering::Release);
                        super::compute_backend::notify_runtime_cpu_fallback_observer();
                    }
                    self.gpu_dispatches_any = false;
                    self.metal_decode = None;
                    if start_pos > 0 {
                        return Err(err);
                    }
                }
            }
        }

        if self.uses_vulkan_single_cb()
            && self
                .gpu
                .as_ref()
                .and_then(GpuComputeExecutor::as_vulkan)
                .is_some()
        {
            for (idx, &tok) in token_ids.iter().enumerate() {
                let is_last = idx + 1 == batch_size;
                match self.forward_step_vulkan_single_cb(
                    tok,
                    start_pos + idx,
                    compute_last_logits && is_last,
                    copy_metal_logits,
                ) {
                    Ok(()) => {}
                    Err(err) => {
                        if let Some(gpu) = &self.gpu {
                            record_gpu_fallback(
                                gpu,
                                &self.gpu_runtime_fallback,
                                &mut self.gpu_fallback_warned,
                                "vulkan_single_cb_prefill",
                                &err,
                            );
                        } else {
                            self.gpu_runtime_fallback.store(true, Ordering::Release);
                            super::compute_backend::notify_runtime_cpu_fallback_observer();
                        }
                        self.gpu_dispatches_any = false;
                        self.vulkan_decode = None;
                        if start_pos + idx > 0 {
                            return Err(err);
                        }
                        break;
                    }
                }
            }
            if self.vulkan_decode.is_some() {
                return Ok(());
            }
        }

        if self.uses_opencl_single_queue()
            && self
                .gpu
                .as_ref()
                .and_then(GpuComputeExecutor::as_opencl)
                .is_some()
        {
            for (idx, &tok) in token_ids.iter().enumerate() {
                let is_last = idx + 1 == batch_size;
                let want_logits = compute_last_logits && is_last;
                if let Err(err) = self.forward_step_opencl_single_queue(
                    tok,
                    start_pos + idx,
                    want_logits,
                    copy_metal_logits && is_last,
                ) {
                    if let Some(gpu) = &self.gpu {
                        record_gpu_fallback(
                            gpu,
                            &self.gpu_runtime_fallback,
                            &mut self.gpu_fallback_warned,
                            "opencl_single_queue_prefill",
                            &err,
                        );
                    } else {
                        self.gpu_runtime_fallback.store(true, Ordering::Release);
                        super::compute_backend::notify_runtime_cpu_fallback_observer();
                    }
                    self.gpu_dispatches_any = false;
                    self.opencl_decode = None;
                    if start_pos + idx > 0 {
                        return Err(err);
                    }
                    break;
                }
            }
            if self.opencl_decode.is_some() {
                return Ok(());
            }
        }

        self.prefill_scratch
            .ensure_capacity(&self.config, batch_size);

        let raw_file = self.gguf.raw_bytes();
        let n_embd = self.config.n_embd;
        let n_ff = self.config.n_ff;
        let n_head = self.config.n_head;
        let n_head_kv = self.config.n_head_kv;
        let head_dim_k = self.config.head_dim_k;
        let head_dim_v = self.config.head_dim_v;
        let q_dim = n_head * head_dim_k;
        let k_dim = n_head_kv * head_dim_k;
        let v_dim = n_head_kv * head_dim_v;
        let o_in = n_head * head_dim_v;
        let half_rope = self.config.rope_dim / 2;
        let rms_eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / self.config.query_pre_attn_scalar.sqrt();
        let attn_cap = self.config.attn_logit_softcapping;
        let isa = self.cpu_isa;
        let num_threads = self.pool.num_threads;

        // 1. Token embeddings + Gemma 3 sqrt(n_embd) scaling for all B tokens.
        let emb_scale = (n_embd as f32).sqrt();
        for (t, &tok) in token_ids.iter().enumerate() {
            let tok_idx = tok as usize;
            let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
            let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
            let dst = &mut self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
            dequantize_row(self.token_embd.qtype, emb_row, dst)?;
            for v in dst {
                *v *= emb_scale;
            }
        }

        // Precompute/cache RoPE cos/sin for all B positions once.
        for t in 0..batch_size {
            let pos = start_pos + t;
            let pos_f = pos as f64;
            let base = t * half_rope;
            if !self
                .rope_cache_local
                .ensure_pos_standard(pos, &self.inv_freq_local)
            {
                for (i, &inv_f) in self.inv_freq_local.iter().enumerate() {
                    let (s, c) = (pos_f * inv_f).sin_cos();
                    self.prefill_scratch.rope_sin_local[base + i] = s as f32;
                    self.prefill_scratch.rope_cos_local[base + i] = c as f32;
                }
            }
            if !self
                .rope_cache_global
                .ensure_pos_standard(pos, &self.inv_freq_global)
            {
                for (i, &inv_f) in self.inv_freq_global.iter().enumerate() {
                    let (s, c) = (pos_f * inv_f).sin_cos();
                    self.prefill_scratch.rope_sin_global[base + i] = s as f32;
                    self.prefill_scratch.rope_cos_global[base + i] = c as f32;
                }
            }
        }

        // 2. Transformer blocks 0..n_layers.
        let active_lora = self
            .active_lora_id
            .as_deref()
            .and_then(|id| self.lora_adapters.get(id))
            .map(|loaded| &loaded.adapter);
        if let Some(lora) = active_lora {
            if self.scratch.lora_tmp.len() < lora.rank {
                self.scratch.lora_tmp.resize(lora.rank, 0.0);
            }
        }
        let lora_active = active_lora.is_some();
        for l in 0..self.config.n_layers {
            let layer = &self.layers[l];
            let layer_lora = active_lora.map(|lora| &lora.layers[l]);
            let is_global = self.config.is_global_layer(l);

            // 2a. Pre-attention RMSNorm + batched Q/K/V projections.
            for t in 0..batch_size {
                let x_t = &self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
                let norm_t = &mut self.prefill_scratch.normed[t * n_embd..(t + 1) * n_embd];
                rms_norm_into(x_t, &layer.attn_norm, rms_eps, norm_t);
            }

            let qkv_on_gpu = !lora_active
                && self.gpu_dispatches_any
                && self.gpu.as_ref().is_some_and(|exec| {
                    can_dispatch_gpu_group(
                        exec,
                        self.gpu_min_batch_ops,
                        batch_size,
                        &[&layer.attn_q, &layer.attn_k, &layer.attn_v],
                    )
                });
            let mut qkv_done = false;
            if qkv_on_gpu {
                if let Some(gpu) = self.gpu.as_ref() {
                    match gpu_matvec_qkv_batch(
                        gpu,
                        self.metal_scratch.as_mut(),
                        batch_size,
                        &self.prefill_scratch.normed,
                        layer,
                        &mut self.prefill_scratch.q,
                        &mut self.prefill_scratch.k,
                        &mut self.prefill_scratch.v,
                    ) {
                        Ok(()) => qkv_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                gpu,
                                &self.gpu_runtime_fallback,
                                &mut self.gpu_fallback_warned,
                                "attn_qkv_batch",
                                &err,
                            );
                            self.gpu_dispatches_any = false;
                            self.metal_decode = None;
                        }
                    }
                }
            }
            if !qkv_done {
                let any_qkv_q8 = uses_q8_0_activation(layer.attn_q.qtype)
                    || uses_q8_0_activation(layer.attn_k.qtype)
                    || uses_q8_0_activation(layer.attn_v.qtype);
                if any_qkv_q8 {
                    quantize_batch_q8_into(
                        &mut self.prefill_scratch.acts_q8,
                        batch_size,
                        n_embd,
                        &self.prefill_scratch.normed,
                    )?;
                }
                let acts_sub: &[Q8_0Activation] = if any_qkv_q8 {
                    &self.prefill_scratch.acts_q8[..batch_size]
                } else {
                    &[]
                };
                cpu_matvec_batch_with_acts(
                    raw_file,
                    &layer.attn_q,
                    batch_size,
                    &self.prefill_scratch.normed,
                    acts_sub,
                    &mut self.prefill_scratch.q,
                    isa,
                    num_threads,
                )?;
                cpu_matvec_batch_with_acts(
                    raw_file,
                    &layer.attn_k,
                    batch_size,
                    &self.prefill_scratch.normed,
                    acts_sub,
                    &mut self.prefill_scratch.k,
                    isa,
                    num_threads,
                )?;
                cpu_matvec_batch_with_acts(
                    raw_file,
                    &layer.attn_v,
                    batch_size,
                    &self.prefill_scratch.normed,
                    acts_sub,
                    &mut self.prefill_scratch.v,
                    isa,
                    num_threads,
                )?;
                if let Some(ll) = layer_lora {
                    if let Some(p) = &ll.attn_q {
                        p.add_matmul_batch(
                            &self.prefill_scratch.normed,
                            batch_size,
                            &mut self.prefill_scratch.q,
                            &mut self.scratch.lora_tmp,
                        );
                    }
                    if let Some(p) = &ll.attn_k {
                        p.add_matmul_batch(
                            &self.prefill_scratch.normed,
                            batch_size,
                            &mut self.prefill_scratch.k,
                            &mut self.scratch.lora_tmp,
                        );
                    }
                    if let Some(p) = &ll.attn_v {
                        p.add_matmul_batch(
                            &self.prefill_scratch.normed,
                            batch_size,
                            &mut self.prefill_scratch.v,
                            &mut self.scratch.lora_tmp,
                        );
                    }
                }
            }

            // 2b & 2c. Strictly causal per-token Q/K norm + RoPE + KV append + GQA attention.
            for t in 0..batch_size {
                let pos = start_pos + t;
                let rope_base = t * half_rope;
                let (rope_cos, rope_sin) = if is_global {
                    self.rope_cache_global.get(pos).unwrap_or((
                        &self.prefill_scratch.rope_cos_global[rope_base..rope_base + half_rope],
                        &self.prefill_scratch.rope_sin_global[rope_base..rope_base + half_rope],
                    ))
                } else {
                    self.rope_cache_local.get(pos).unwrap_or((
                        &self.prefill_scratch.rope_cos_local[rope_base..rope_base + half_rope],
                        &self.prefill_scratch.rope_sin_local[rope_base..rope_base + half_rope],
                    ))
                };

                let q_t = &mut self.prefill_scratch.q[t * q_dim..(t + 1) * q_dim];
                let k_t = &mut self.prefill_scratch.k[t * k_dim..(t + 1) * k_dim];
                let v_t = &self.prefill_scratch.v[t * v_dim..(t + 1) * v_dim];

                for h in 0..n_head {
                    let qh = &mut q_t[h * head_dim_k..(h + 1) * head_dim_k];
                    rms_norm_inplace(qh, &layer.attn_q_norm, rms_eps);
                    apply_rope_neox_inplace(qh, rope_cos, rope_sin);
                }
                for kh in 0..n_head_kv {
                    let k_slice = &mut k_t[kh * head_dim_k..(kh + 1) * head_dim_k];
                    rms_norm_inplace(k_slice, &layer.attn_k_norm, rms_eps);
                    apply_rope_neox_inplace(k_slice, rope_cos, rope_sin);
                }

                let ctx_t = &mut self.prefill_scratch.attn_ctx[t * o_in..(t + 1) * o_in];
                compute_causal_attention_token(
                    &mut self.kv_cache,
                    l,
                    pos,
                    n_head,
                    n_head_kv,
                    head_dim_k,
                    head_dim_v,
                    attn_scale,
                    attn_cap,
                    isa,
                    q_t,
                    k_t,
                    v_t,
                    &mut self.scratch.kv_head_scratch,
                    ctx_t,
                )?;
            }

            // 2d. Batched output projection + post-attention RMSNorm + residual add.
            let attn_out_on_gpu = !lora_active
                && self.gpu_dispatches_any
                && self.gpu.as_ref().is_some_and(|exec| {
                    can_dispatch_gpu_group(
                        exec,
                        self.gpu_min_batch_ops,
                        batch_size,
                        &[&layer.attn_output],
                    )
                });
            let mut attn_out_done = false;
            if attn_out_on_gpu {
                if let Some(gpu) = self.gpu.as_ref() {
                    match gpu_matvec_attn_output_batch(
                        gpu,
                        self.metal_scratch.as_mut(),
                        batch_size,
                        &self.prefill_scratch.attn_ctx,
                        layer,
                        &mut self.prefill_scratch.proj,
                    ) {
                        Ok(()) => attn_out_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                gpu,
                                &self.gpu_runtime_fallback,
                                &mut self.gpu_fallback_warned,
                                "attn_output_batch",
                                &err,
                            );
                            self.gpu_dispatches_any = false;
                            self.metal_decode = None;
                        }
                    }
                }
            }
            if !attn_out_done {
                cpu_matvec_batch(
                    raw_file,
                    &layer.attn_output,
                    batch_size,
                    &self.prefill_scratch.attn_ctx,
                    &mut self.prefill_scratch.acts_q8,
                    &mut self.prefill_scratch.proj,
                    isa,
                    num_threads,
                )?;
                if let Some(p) = layer_lora.and_then(|ll| ll.attn_o.as_ref()) {
                    p.add_matmul_batch(
                        &self.prefill_scratch.attn_ctx,
                        batch_size,
                        &mut self.prefill_scratch.proj,
                        &mut self.scratch.lora_tmp,
                    );
                }
            }
            for t in 0..batch_size {
                let proj_t = &self.prefill_scratch.proj[t * n_embd..(t + 1) * n_embd];
                let norm_t = &mut self.prefill_scratch.normed[t * n_embd..(t + 1) * n_embd];
                rms_norm_into(proj_t, &layer.post_attention_norm, rms_eps, norm_t);
                let x_t = &mut self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
                vec_add_inplace(x_t, norm_t);
            }

            // 2e. Pre-FFN RMSNorm + batched GEGLU FFN + post-FFN RMSNorm + residual add.
            for t in 0..batch_size {
                let x_t = &self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
                let norm_t = &mut self.prefill_scratch.normed[t * n_embd..(t + 1) * n_embd];
                rms_norm_into(x_t, &layer.ffn_norm, rms_eps, norm_t);
            }

            let ffn_on_gpu = !lora_active
                && self.gpu_dispatches_any
                && self.gpu.as_ref().is_some_and(|exec| {
                    can_dispatch_gpu_group(
                        exec,
                        self.gpu_min_batch_ops,
                        batch_size,
                        &[&layer.ffn_gate, &layer.ffn_up, &layer.ffn_down],
                    )
                });
            let mut ffn_done = false;
            if ffn_on_gpu {
                if let Some(gpu) = self.gpu.as_ref() {
                    match gpu_geglu_ffn_batch(
                        gpu,
                        self.metal_scratch.as_mut(),
                        batch_size,
                        &self.prefill_scratch.normed,
                        layer,
                        &mut self.prefill_scratch.gate,
                        &mut self.prefill_scratch.up,
                        &mut self.prefill_scratch.proj,
                    ) {
                        Ok(()) => ffn_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                gpu,
                                &self.gpu_runtime_fallback,
                                &mut self.gpu_fallback_warned,
                                "geglu_ffn_batch",
                                &err,
                            );
                            self.gpu_dispatches_any = false;
                            self.metal_decode = None;
                        }
                    }
                }
            }
            if !ffn_done {
                let any_ffn_q8 = uses_q8_0_activation(layer.ffn_gate.qtype)
                    || uses_q8_0_activation(layer.ffn_up.qtype);
                if any_ffn_q8 {
                    quantize_batch_q8_into(
                        &mut self.prefill_scratch.acts_q8,
                        batch_size,
                        n_embd,
                        &self.prefill_scratch.normed,
                    )?;
                }
                let acts_sub: &[Q8_0Activation] = if any_ffn_q8 {
                    &self.prefill_scratch.acts_q8[..batch_size]
                } else {
                    &[]
                };
                cpu_matvec_batch_with_acts(
                    raw_file,
                    &layer.ffn_gate,
                    batch_size,
                    &self.prefill_scratch.normed,
                    acts_sub,
                    &mut self.prefill_scratch.gate,
                    isa,
                    num_threads,
                )?;
                cpu_matvec_batch_with_acts(
                    raw_file,
                    &layer.ffn_up,
                    batch_size,
                    &self.prefill_scratch.normed,
                    acts_sub,
                    &mut self.prefill_scratch.up,
                    isa,
                    num_threads,
                )?;
                if let Some(ll) = layer_lora {
                    if let Some(p) = &ll.ffn_gate {
                        p.add_matmul_batch(
                            &self.prefill_scratch.normed,
                            batch_size,
                            &mut self.prefill_scratch.gate,
                            &mut self.scratch.lora_tmp,
                        );
                    }
                    if let Some(p) = &ll.ffn_up {
                        p.add_matmul_batch(
                            &self.prefill_scratch.normed,
                            batch_size,
                            &mut self.prefill_scratch.up,
                            &mut self.scratch.lora_tmp,
                        );
                    }
                }
                for t in 0..batch_size {
                    let off = t * n_ff;
                    geglu_tanh_mul_inplace(
                        &mut self.prefill_scratch.gate[off..off + n_ff],
                        &self.prefill_scratch.up[off..off + n_ff],
                    );
                }
                cpu_matvec_batch(
                    raw_file,
                    &layer.ffn_down,
                    batch_size,
                    &self.prefill_scratch.gate,
                    &mut self.prefill_scratch.acts_q8,
                    &mut self.prefill_scratch.proj,
                    isa,
                    num_threads,
                )?;
                if let Some(p) = layer_lora.and_then(|ll| ll.ffn_down.as_ref()) {
                    p.add_matmul_batch(
                        &self.prefill_scratch.gate,
                        batch_size,
                        &mut self.prefill_scratch.proj,
                        &mut self.scratch.lora_tmp,
                    );
                }
            }
            for t in 0..batch_size {
                let proj_t = &self.prefill_scratch.proj[t * n_embd..(t + 1) * n_embd];
                let norm_t = &mut self.prefill_scratch.normed[t * n_embd..(t + 1) * n_embd];
                rms_norm_into(proj_t, &layer.post_ffw_norm, rms_eps, norm_t);
                let x_t = &mut self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
                vec_add_inplace(x_t, norm_t);
            }
        }

        // 3. Final RMSNorm + vocabulary logits for ONLY the last token in the batch.
        if compute_last_logits {
            let last_start = (batch_size - 1) * n_embd;
            self.scratch
                .x
                .copy_from_slice(&self.prefill_scratch.xs[last_start..last_start + n_embd]);
            self.compute_final_logits()?;
        }

        Ok(())
    }

    /// Prefill `token_ids` starting at `start_pos` in micro-batches (`B <= 16`
    /// on CPU and Apple Metal), computing logits only on the final token
    /// when `compute_last_logits` is `true`.
    #[cfg(test)]
    fn prefill_tokens(
        &mut self,
        token_ids: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
    ) -> Result<()> {
        self.prefill_tokens_with_logits_copy(token_ids, start_pos, compute_last_logits, true, None)
    }

    fn prefill_tokens_with_logits_copy(
        &mut self,
        token_ids: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
        copy_metal_logits: bool,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> Result<()> {
        if token_ids.is_empty() {
            return Ok(());
        }
        let max_batch = if self.metal_decode.is_some()
            || (self.gpu_dispatches_any
                && self
                    .gpu
                    .as_ref()
                    .is_some_and(|exec| exec.as_metal().is_some()))
        {
            METAL_PREFILL_BATCH_SIZE
        } else if self.gpu_dispatches_any
            && self
                .gpu
                .as_ref()
                .is_some_and(|exec| exec.as_vulkan().is_some())
        {
            VULKAN_PREFILL_BATCH_SIZE
        } else {
            CPU_PREFILL_BATCH_SIZE
        };

        let mut offset = 0usize;
        while offset < token_ids.len() {
            if cancel.is_some_and(|c| c()) {
                self.reset_kv();
                return Err(super::native_server::NativeInferenceError::Cancelled(
                    "request cancelled during prompt prefill".to_string(),
                )
                .into());
            }
            let chunk_len = (token_ids.len() - offset).min(max_batch);
            let chunk = &token_ids[offset..offset + chunk_len];
            let chunk_pos = start_pos + offset;
            let is_last_chunk = offset + chunk_len == token_ids.len();
            if chunk_len == 1 {
                self.forward_step_with_logits_copy(
                    chunk[0],
                    chunk_pos,
                    compute_last_logits && is_last_chunk,
                    copy_metal_logits,
                )?;
            } else {
                self.forward_prefill_batch_with_logits_copy(
                    chunk,
                    chunk_pos,
                    compute_last_logits && is_last_chunk,
                    copy_metal_logits,
                )?;
            }
            self.last_prefill_batches_executed += 1;
            #[cfg(test)]
            if let Some(ref mut hook) = self.on_prefill_batch_complete {
                hook(self.last_prefill_batches_executed);
            }
            offset += chunk_len;
        }
        if cancel.is_some_and(|c| c()) {
            self.reset_kv();
            return Err(super::native_server::NativeInferenceError::Cancelled(
                "request cancelled during prompt prefill".to_string(),
            )
            .into());
        }
        Ok(())
    }

    /// Encode `prompt`, run prefill + autoregressive decoding up to
    /// `opts.max_tokens`, and return decoded text + exact measured telemetry.
    pub fn generate(&mut self, prompt: &str, opts: &NativeGenOptions) -> Result<NativeGenResult> {
        self.generate_streaming(prompt, opts, |_| true)
    }

    /// Encode `prompt`, run prefill + autoregressive decoding up to
    /// `opts.max_tokens`, streaming each newly decoded UTF-8 piece to
    /// `on_token`.
    ///
    /// Stops generation cleanly without error if `on_token` returns `false`.
    pub fn generate_streaming<F>(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        on_token: F,
    ) -> Result<NativeGenResult>
    where
        F: FnMut(&str) -> bool,
    {
        self.generate_streaming_inner(prompt, opts, on_token, false, None)
            .map(|(res, _, _)| res)
    }

    /// Encode `prompt` and generate up to `opts.max_tokens` while attempting to
    /// reuse any matching leading token prefix already resident in the KV cache
    /// (including bit-exact SWA ring restoration via [`KvPrefixCheckpoint`]).
    ///
    /// Returns `(result, reused_prompt_tokens)`.
    pub fn generate_streaming_with_prefix_reuse<F>(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        on_token: F,
    ) -> Result<(NativeGenResult, usize)>
    where
        F: FnMut(&str) -> bool,
    {
        self.generate_streaming_inner(prompt, opts, on_token, true, None)
            .map(|(res, _, reused)| (res, reused))
    }

    /// Encode `prompt` and generate up to `opts.max_tokens` with an optional
    /// per-step logit mask callback `(logits, prev_token_id)` and optional
    /// multi-turn KV prefix reuse.
    #[allow(clippy::too_many_arguments)]
    pub fn generate_streaming_with_prefix_reuse_and_logit_mask<F, M>(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        on_token: F,
        reuse_prefix: bool,
        mut logit_mask: M,
    ) -> Result<(NativeGenResult, usize)>
    where
        F: FnMut(&str) -> bool,
        M: FnMut(&mut [f32], Option<u32>),
    {
        self.generate_streaming_inner(prompt, opts, on_token, reuse_prefix, Some(&mut logit_mask))
            .map(|(res, _, reused)| (res, reused))
    }

    /// Encode `prompt` and generate up to `opts.max_tokens` with an optional
    /// per-step logit mask callback `(logits, prev_token_id)`, optional multi-turn
    /// KV prefix reuse, and native per-batch prefill cancellation via `is_cancelled`.
    #[allow(clippy::too_many_arguments)]
    pub fn generate_streaming_with_prefix_reuse_logit_mask_and_cancel<F, M>(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        on_token: F,
        reuse_prefix: bool,
        is_cancelled: &dyn Fn() -> bool,
        mut logit_mask: M,
    ) -> Result<(NativeGenResult, usize)>
    where
        F: FnMut(&str) -> bool,
        M: FnMut(&mut [f32], Option<u32>),
    {
        self.generate_streaming_inner_cancellable(
            prompt,
            opts,
            on_token,
            reuse_prefix,
            Some(&mut logit_mask),
            Some(is_cancelled),
        )
        .map(|(res, _, reused)| (res, reused))
    }

    #[inline]
    fn sample_active_logits_with_mask(
        &mut self,
        opts: &NativeGenOptions,
        rng: &mut SplitMix64,
        logit_mask: &mut Option<GemmaLogitMaskFn<'_>>,
        prev_tok: Option<u32>,
    ) -> Result<u32> {
        if logit_mask.is_none() {
            if let Some(outcome) = self.last_greedy_argmax.take() {
                if opts.temperature <= 0.0 || !opts.temperature.is_finite() {
                    return match outcome {
                        FusedGreedyOutcome::Finite(best_id) => Ok(best_id),
                        FusedGreedyOutcome::AllNonFinite => {
                            tracing::warn!(
                                vocab_size = self.config.vocab_size,
                                temperature = opts.temperature,
                                "Gemma 3 fused greedy argmax received all-non-finite logits; failing closed instead of emitting token 0"
                            );
                            Err(super::gguf_loader::NonFiniteLogitsError {
                                vocab_size: self.config.vocab_size,
                            }
                            .into())
                        }
                    };
                }
            }
        } else {
            self.last_greedy_argmax = None;
        }
        if let Some(md) = &mut self.metal_decode {
            if self
                .gpu
                .as_ref()
                .and_then(GpuComputeExecutor::as_metal)
                .is_some()
            {
                let gpu_logits = &mut md.logits.as_mut_slice::<f32>()?[..self.config.vocab_size];
                if let Some(mask) = logit_mask.as_deref_mut() {
                    mask(gpu_logits, prev_tok);
                }
                let sampled = super::gguf_loader::try_sample_logits_with_scratch(
                    gpu_logits,
                    opts.temperature,
                    opts.top_k,
                    opts.top_p,
                    rng,
                    &mut self.scratch.sampling,
                )
                .map_err(anyhow::Error::from)?;
                if is_non_finite_logits_halt(sampled) {
                    return Err(super::gguf_loader::NonFiniteLogitsError {
                        vocab_size: gpu_logits.len(),
                    }
                    .into());
                }
                return Ok(sampled);
            }
        }
        if let Some(mask) = logit_mask.as_deref_mut() {
            mask(&mut self.scratch.logits, prev_tok);
        }
        let sampled = super::gguf_loader::try_sample_logits_with_scratch(
            &self.scratch.logits,
            opts.temperature,
            opts.top_k,
            opts.top_p,
            rng,
            &mut self.scratch.sampling,
        )
        .map_err(anyhow::Error::from)?;
        if is_non_finite_logits_halt(sampled) {
            return Err(super::gguf_loader::NonFiniteLogitsError {
                vocab_size: self.scratch.logits.len(),
            }
            .into());
        }
        Ok(sampled)
    }

    fn generate_streaming_inner<F>(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        on_token: F,
        reuse_prefix: bool,
        logit_mask: Option<GemmaLogitMaskFn<'_>>,
    ) -> Result<(NativeGenResult, &'static str, usize)>
    where
        F: FnMut(&str) -> bool,
    {
        self.generate_streaming_inner_cancellable(
            prompt,
            opts,
            on_token,
            reuse_prefix,
            logit_mask,
            None,
        )
    }

    fn generate_streaming_inner_cancellable<F>(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        mut on_token: F,
        reuse_prefix: bool,
        mut logit_mask: Option<GemmaLogitMaskFn<'_>>,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> Result<(NativeGenResult, &'static str, usize)>
    where
        F: FnMut(&str) -> bool,
    {
        let (prompt_ids, new_token_cache) = if reuse_prefix {
            let prev = if !self.cached_prompt_tokens.is_empty()
                && !self.token_cache.prompt_text.is_empty()
            {
                Some((&self.token_cache, self.cached_prompt_tokens.as_slice()))
            } else {
                None
            };
            let (ids, state, _) = self.tokenizer.encode_incremental(prompt, prev);
            (ids, Some(state))
        } else {
            (self.tokenizer.encode(prompt), None)
        };
        ensure!(!prompt_ids.is_empty(), "prompt encoded to zero tokens");
        ensure!(
            prompt_ids.len() <= self.config.max_context,
            "prompt length {} exceeds engine max_context {}",
            prompt_ids.len(),
            self.config.max_context
        );

        let prompt_tokens = prompt_ids.len();
        let reuse_len = if reuse_prefix && self.cached_prompt_tokens.len() == self.live_seq_len() {
            let lcp = self
                .cached_prompt_tokens
                .iter()
                .zip(prompt_ids.iter())
                .take_while(|(a, b)| a == b)
                .count();
            // Always forward at least the final prompt token to compute fresh logits.
            let max_reuse = lcp.min(prompt_tokens.saturating_sub(1));
            if max_reuse > 0 && self.can_truncate_prefix_losslessly(max_reuse) {
                self.truncate_prefix(max_reuse);
                self.cached_prompt_tokens.truncate(max_reuse);
                self.cached_prefix_checkpoints
                    .retain(|c| c.seq_len() <= max_reuse);
                if self
                    .pinned_prefix_checkpoint
                    .as_ref()
                    .is_some_and(|c| c.seq_len() > max_reuse)
                {
                    self.pinned_prefix_checkpoint = None;
                }
                max_reuse
            } else if max_reuse > 0 {
                let matching_ckpt = self
                    .cached_prefix_checkpoints
                    .iter()
                    .chain(self.pinned_prefix_checkpoint.iter())
                    .filter(|ckpt| {
                        let c_len = ckpt.seq_len();
                        c_len > 0
                            && c_len <= max_reuse
                            && ckpt.token_hash()
                                == KvPrefixCheckpoint::hash_token_ids(&prompt_ids[..c_len])
                    })
                    .max_by_key(|ckpt| ckpt.seq_len())
                    .cloned();
                if let Some(ckpt) = matching_ckpt {
                    match self.restore_prefix_checkpoint(&ckpt) {
                        Ok(()) => {
                            let restored = ckpt.seq_len();
                            self.cached_prompt_tokens.truncate(restored);
                            self.cached_prefix_checkpoints
                                .retain(|c| c.seq_len() <= restored);
                            restored
                        }
                        Err(err) => {
                            tracing::warn!(
                                error = %err,
                                "Gemma 3 KV prefix checkpoint restore failed; falling back to cold prefill"
                            );
                            self.reset_kv();
                            0
                        }
                    }
                } else {
                    self.reset_kv();
                    0
                }
            } else {
                self.reset_kv();
                0
            }
        } else {
            self.reset_kv();
            0
        };

        let mut rng = SplitMix64::new(opts.seed);

        // Pin main decode Thread 0 to Android P-cores (restoring caller affinity on drop)
        // and open an Android ADPF hint session across all pool TIDs so Tensor/Exynos/Qualcomm
        // EAS keeps decode threads off LITTLE Cortex-A520 cores.
        let _pcore_pin = MobilePcorePinGuard::enter();
        let adpf_tids = self.pool.collect_adpf_tids();
        let adpf_session = MobilePerfHintSession::start(&adpf_tids, 8_000_000);

        // Configure fused greedy argmax:
        // - Vulkan Single-CB: 2-stage GPU ArgmaxF32Part1+Part2 with 4-byte u32 readback.
        // - CPU SIMD: fused parallel MatvecPool::matvec_argmax skipping 1.05 MiB logits store.
        let use_greedy_argmax = logit_mask.is_none()
            && (opts.temperature <= 0.0 || !opts.temperature.is_finite())
            && self.metal_decode.is_none()
            && (self.vulkan_decode.is_some()
                || self.opencl_decode.is_some()
                || (!self.gpu_dispatches_any
                    && (self.config.vocab_size >= 8_192
                        || self.router_vocab_shortlist_base.is_some())));
        self.greedy_argmax_only = use_greedy_argmax;
        self.last_greedy_argmax = None;
        self.active_turn_shortlist.clear();
        if use_greedy_argmax {
            if let Some(base) = self.router_vocab_shortlist_base.as_ref() {
                self.active_turn_shortlist.extend_from_slice(base);
                self.active_turn_shortlist.extend_from_slice(&prompt_ids);
                self.active_turn_shortlist.sort_unstable();
                self.active_turn_shortlist.dedup();
            }
        }

        // Prefill phase: only process tokens beyond `reuse_len` in micro-batches,
        // skipping vocabulary logits until the final prompt token. When SWA is active,
        // pause at any shared developer/system+tools boundary to capture a compact
        // checkpoint so later queries with different user turns still reuse the prefix.
        let prefill_tokens_run = prompt_tokens - reuse_len;
        let prefill_start = Instant::now();
        self.last_prefill_batches_executed = 0;
        let need_logits = opts.max_tokens > 0;
        let has_swa = reuse_prefix && self.kv_cache.min_swa_window().is_some();
        if has_swa && reuse_len < prompt_tokens {
            let mut ckpt_stops: Vec<usize> = Vec::with_capacity(3);
            if let Some(stop) = self
                .find_gemma3_system_prefix_boundary(prompt, &prompt_ids)
                .filter(|&stop| stop > reuse_len && stop < prompt_tokens)
            {
                ckpt_stops.push(stop);
            }
            if prompt_tokens >= 2 && prompt_tokens - 1 > reuse_len {
                ckpt_stops.push(prompt_tokens - 1);
            }
            ckpt_stops.push(prompt_tokens);
            ckpt_stops.sort_unstable();
            ckpt_stops.dedup();

            let mut cursor = reuse_len;
            for stop in ckpt_stops {
                let compute_last = stop == prompt_tokens && need_logits;
                if let Err(err) = self.prefill_tokens_with_logits_copy(
                    &prompt_ids[cursor..stop],
                    cursor,
                    compute_last,
                    false,
                    cancel,
                ) {
                    self.greedy_argmax_only = false;
                    self.last_greedy_argmax = None;
                    self.reset_kv();
                    return Err(err);
                }
                self.cached_prompt_tokens
                    .extend_from_slice(&prompt_ids[cursor..stop]);
                let seg_hash = KvPrefixCheckpoint::hash_token_ids(&self.cached_prompt_tokens);
                if let Some(ckpt) = self.capture_prefix_checkpoint(seg_hash) {
                    self.record_prefix_checkpoint(ckpt);
                }
                cursor = stop;
            }
        } else if reuse_len < prompt_tokens {
            if let Err(err) = self.prefill_tokens_with_logits_copy(
                &prompt_ids[reuse_len..],
                reuse_len,
                need_logits,
                false,
                cancel,
            ) {
                self.greedy_argmax_only = false;
                self.last_greedy_argmax = None;
                self.reset_kv();
                return Err(err);
            }
            self.cached_prompt_tokens
                .extend_from_slice(&prompt_ids[reuse_len..]);
        }
        // Park `BatchMatvecPool` prefill workers immediately so they don't spin on
        // Android P-cores while `MatvecPool` runs single-token decode.
        if prefill_tokens_run >= 2 && self.metal_decode.is_none() {
            hint_batch_pool_park();
        }
        if let Some(state) = new_token_cache {
            self.token_cache = state;
        }
        debug_assert_eq!(self.cached_prompt_tokens.len(), prompt_tokens);
        debug_assert_eq!(self.cached_prompt_tokens.len(), self.live_seq_len());

        let prefill_ms = prefill_start.elapsed().as_secs_f64() * 1000.0;
        let prompt_tps = if prefill_ms > 0.0 {
            (prefill_tokens_run as f64) / (prefill_ms / 1000.0)
        } else {
            0.0
        };

        let mut generated_ids: Vec<u32> = Vec::with_capacity(opts.max_tokens);
        if opts.max_tokens == 0 {
            self.greedy_argmax_only = false;
            self.last_greedy_argmax = None;
            let kv_stats = self.kv_stats();
            return Ok((
                NativeGenResult {
                    text: String::new(),
                    token_ids: generated_ids,
                    prompt_tokens,
                    prefill_ms,
                    decode_ms: 0.0,
                    prompt_tps,
                    decode_tps: 0.0,
                    engine_kind: EngineKind::InProcessRust,
                    cpu_isa: self.cpu_isa,
                    kv_stats,
                },
                "length",
                reuse_len,
            ));
        }

        let is_stop_token = |id: u32, tok: &GgufTokenizer, extra: &[u32]| -> bool {
            (!is_fg_wire_special_token(tok, id) && tok.is_eog(id)) || extra.contains(&id)
        };

        let mut next_tok = match self.sample_active_logits_with_mask(
            opts,
            &mut rng,
            &mut logit_mask,
            None,
        ) {
            Ok(tok) => tok,
            Err(err) => {
                self.greedy_argmax_only = false;
                self.last_greedy_argmax = None;
                self.reset_kv();
                return Err(err.context(
                        "numerical inference fault: non-finite logits (NaN/Inf) encountered at decode step 0",
                    ));
            }
        };
        let mut pos = prompt_tokens;
        let mut decoded_bytes: Vec<u8> = Vec::with_capacity(opts.max_tokens * 4);
        let mut emitted_bytes = 0usize;
        let mut callback_stopped = false;
        let mut hit_stop_token = false;

        let decode_start = Instant::now();
        let mut decode_steps = 0usize;

        while generated_ids.len() < opts.max_tokens {
            if cancel.is_some_and(|c| c()) {
                callback_stopped = true;
                break;
            }
            if is_stop_token(next_tok, &self.tokenizer, &opts.stop_token_ids) {
                hit_stop_token = true;
                break;
            }
            generated_ids.push(next_tok);
            let include_special =
                opts.include_special_tokens || is_fg_wire_special_token(&self.tokenizer, next_tok);
            self.tokenizer
                .decode_token_bytes(next_tok, include_special, &mut decoded_bytes);
            if !emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, false, &mut on_token) {
                callback_stopped = true;
                break;
            }
            if cancel.is_some_and(|c| c()) {
                callback_stopped = true;
                break;
            }
            if generated_ids.len() >= opts.max_tokens || pos >= self.config.max_context {
                break;
            }
            let step_start = Instant::now();
            if let Err(err) = self.forward_step_with_logits_copy(next_tok, pos, true, false) {
                self.greedy_argmax_only = false;
                self.last_greedy_argmax = None;
                self.reset_kv();
                return Err(err);
            }
            adpf_session
                .report_actual_ns(step_start.elapsed().as_nanos().min(i64::MAX as u128) as i64);
            // Only record tokens actually forwarded into the live KV cache,
            // keeping `cached_prompt_tokens.len() == live_seq_len()` exact.
            self.cached_prompt_tokens.push(next_tok);
            decode_steps += 1;
            pos += 1;
            let prev_tok = next_tok;
            next_tok = match self.sample_active_logits_with_mask(
                opts,
                &mut rng,
                &mut logit_mask,
                Some(prev_tok),
            ) {
                Ok(tok) => tok,
                Err(err) => {
                    self.greedy_argmax_only = false;
                    self.last_greedy_argmax = None;
                    self.reset_kv();
                    return Err(err.context(format!(
                        "numerical inference fault: non-finite logits (NaN/Inf) encountered at decode step {decode_steps}"
                    )));
                }
            };
        }
        self.greedy_argmax_only = false;
        self.last_greedy_argmax = None;
        debug_assert_eq!(self.cached_prompt_tokens.len(), self.live_seq_len());

        // Sync final Metal logits once at the end of generation (avoiding per-token
        // 1.05 MB copies inside the decode loop) so `self.scratch.logits` remains accurate.
        if let Some(md) = &self.metal_decode {
            if self
                .gpu
                .as_ref()
                .and_then(GpuComputeExecutor::as_metal)
                .is_some()
            {
                let gpu_logits = &md.logits.as_slice::<f32>()?[..self.config.vocab_size];
                self.scratch.logits.copy_from_slice(gpu_logits);
            }
        }

        if !callback_stopped
            && emitted_bytes < decoded_bytes.len()
            && !emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, true, &mut on_token)
        {
            callback_stopped = true;
        }

        let finish_reason = if callback_stopped {
            "cancelled"
        } else if hit_stop_token {
            "stop"
        } else {
            "length"
        };

        let decode_ms = decode_start.elapsed().as_secs_f64() * 1000.0;
        let decode_tps = if decode_steps > 0 && decode_ms > 0.0 {
            (decode_steps as f64) / (decode_ms / 1000.0)
        } else {
            0.0
        };

        let text = String::from_utf8_lossy(&decoded_bytes).into_owned();
        let kv_stats = self.kv_stats();

        Ok((
            NativeGenResult {
                text,
                token_ids: generated_ids,
                prompt_tokens,
                prefill_ms,
                decode_ms,
                prompt_tps,
                decode_tps,
                engine_kind: EngineKind::InProcessRust,
                cpu_isa: self.cpu_isa,
                kv_stats,
            },
            finish_reason,
            reuse_len,
        ))
    }
}

impl NativeCausalModel for NativeGemma3Engine {
    fn model_id(&self) -> &str {
        self.model_id()
    }

    fn model_sha256(&self) -> Option<String> {
        Some(self.gguf.sha256_hex())
    }

    fn architecture(&self) -> &str {
        "gemma3"
    }

    fn cpu_isa(&self) -> CpuIsa {
        self.cpu_isa()
    }

    fn compute_backend(&self) -> ComputeBackendKind {
        self.compute_backend()
    }

    fn max_context(&self) -> usize {
        self.max_context()
    }

    fn measured_max_context(&self) -> Option<usize> {
        self.config
            .context_length_train
            .map(|_| self.config.max_context)
    }

    fn geometry_fit_by_kv_mode(&self) -> Option<super::native_server::KvModeGeometryFit> {
        let native_ctx = self.config.context_length_train.filter(|&c| c > 0)?;
        Some(
            super::native_server::compute_layer_specs_geometry_fit_by_kv_mode(
                self.kv_cache.layer_specs(),
                self.gguf.file_len() as u64,
                native_ctx,
                &super::hardware_probe::probe_hardware(),
            ),
        )
    }

    fn kv_stats(&self) -> KvCacheStats {
        self.kv_stats()
    }

    fn tokenizer(&self) -> Option<&GgufTokenizer> {
        Some(self.tokenizer())
    }

    fn format_chat_prompt(&self, messages: &[NativeChatMessage], tools: Option<&Value>) -> String {
        format_chat_prompt_for_arch("gemma3", messages, tools)
    }

    fn generate_streaming(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f32,
        top_k: usize,
        top_p: f32,
        seed: u64,
        on_piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<NativeStreamResult> {
        let opts = NativeGenOptions {
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            include_special_tokens: false,
            stop_token_ids: Vec::new(),
        };
        let (res, finish_reason, _) =
            self.generate_streaming_inner(prompt, &opts, on_piece, false, None)?;
        Ok(NativeStreamResult {
            text: res.text,
            token_ids: res.token_ids,
            prompt_tokens: res.prompt_tokens,
            prefill_ms: res.prefill_ms,
            decode_ms: res.decode_ms,
            prompt_tps: res.prompt_tps,
            decode_tps: res.decode_tps,
            finish_reason: finish_reason.to_string(),
            kv_stats: res.kv_stats,
        })
    }

    fn supports_prefix_cache(&self) -> bool {
        self.supports_prefix_cache()
    }

    fn cached_prefix_len(&self) -> usize {
        self.cached_prefix_len()
    }

    fn generate_streaming_with_prefix_reuse(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f32,
        top_k: usize,
        top_p: f32,
        seed: u64,
        on_piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(NativeStreamResult, usize)> {
        let opts = NativeGenOptions {
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            include_special_tokens: false,
            stop_token_ids: Vec::new(),
        };
        let (res, finish_reason, reused) =
            self.generate_streaming_inner(prompt, &opts, on_piece, true, None)?;
        Ok((
            NativeStreamResult {
                text: res.text,
                token_ids: res.token_ids,
                prompt_tokens: res.prompt_tokens,
                prefill_ms: res.prefill_ms,
                decode_ms: res.decode_ms,
                prompt_tps: res.prompt_tps,
                decode_tps: res.decode_tps,
                finish_reason: finish_reason.to_string(),
                kv_stats: res.kv_stats,
            },
            reused,
        ))
    }

    fn functiongemma_grammar_vocab(&self) -> Option<Arc<FunctionGemmaGrammarVocab>> {
        self.fg_grammar_vocab
            .get_or_init(|| {
                let tok = self.tokenizer();
                (tokenizer_has_functiongemma_special_tokens(tok) && !tok.eog_ids().is_empty())
                    .then(|| Arc::new(FunctionGemmaGrammarVocab::from_tokenizer(tok)))
            })
            .clone()
    }

    fn generate_streaming_with_grammar_mask(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f32,
        top_k: usize,
        top_p: f32,
        seed: u64,
        reuse_prefix: bool,
        grammar_mask: &mut FunctionGemmaCallGrammarMask,
        on_piece: &mut dyn FnMut(&str) -> bool,
    ) -> Option<Result<(NativeStreamResult, usize)>> {
        let tok = self.tokenizer();
        if !tokenizer_has_functiongemma_special_tokens(tok) || tok.eog_ids().is_empty() {
            return None;
        }
        let opts = NativeGenOptions {
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            include_special_tokens: false,
            stop_token_ids: Vec::new(),
        };
        let mut mask_fn = |logits: &mut [f32], prev: Option<u32>| {
            grammar_mask.apply_logits(logits, prev);
        };
        Some(
            self.generate_streaming_inner(
                prompt,
                &opts,
                on_piece,
                reuse_prefix,
                Some(&mut mask_fn),
            )
            .map(|(res, finish_reason, reused)| {
                (
                    NativeStreamResult {
                        text: res.text,
                        token_ids: res.token_ids,
                        prompt_tokens: res.prompt_tokens,
                        prefill_ms: res.prefill_ms,
                        decode_ms: res.decode_ms,
                        prompt_tps: res.prompt_tps,
                        decode_tps: res.decode_tps,
                        finish_reason: finish_reason.to_string(),
                        kv_stats: res.kv_stats,
                    },
                    reused,
                )
            }),
        )
    }

    fn reset_kv(&mut self) {
        self.reset_kv();
    }

    fn register_lora_adapter_dir(
        &mut self,
        adapter_id: &str,
        dir: &Path,
    ) -> Result<LoraAdapterSummary> {
        NativeGemma3Engine::register_lora_adapter_dir(self, adapter_id, dir)
    }

    fn loaded_lora_adapters(&self) -> Vec<LoraAdapterSummary> {
        NativeGemma3Engine::loaded_lora_adapters(self)
    }

    fn active_lora_adapter(&self) -> Option<LoraAdapterSummary> {
        NativeGemma3Engine::active_lora_adapter(self)
    }

    fn set_active_lora_adapter(
        &mut self,
        adapter_id: Option<&str>,
    ) -> Result<Option<LoraAdapterSummary>> {
        NativeGemma3Engine::set_active_lora_adapter(self, adapter_id)
    }

    fn supports_native_prefill_cancellation(&self) -> bool {
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn generate_streaming_cancellable(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f32,
        top_k: usize,
        top_p: f32,
        seed: u64,
        reuse_prefix: bool,
        cancel: &std::sync::atomic::AtomicBool,
        grammar_mask: Option<&mut FunctionGemmaCallGrammarMask>,
        on_piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(NativeStreamResult, usize)> {
        self.last_prefill_batches_executed = 0;
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            self.reset_kv();
            return Err(super::native_server::NativeInferenceError::Cancelled(
                "request cancelled during prompt prefill".to_string(),
            )
            .into());
        }
        let opts = NativeGenOptions {
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            include_special_tokens: false,
            stop_token_ids: Vec::new(),
        };
        let mut wrapped_on_piece = |piece: &str| {
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                return false;
            }
            on_piece(piece)
        };
        let cancel_fn = || cancel.load(std::sync::atomic::Ordering::Acquire);
        let outcome = if let Some(mask) = grammar_mask {
            let tok = self.tokenizer();
            if !tokenizer_has_functiongemma_special_tokens(tok) || tok.eog_ids().is_empty() {
                self.reset_kv();
                return Err(
                    super::native_server::NativeInferenceError::GrammarMaskFailed(
                        super::native_server::GrammarMaskError::UnsupportedModel {
                            model_id: self.model_id().to_string(),
                            architecture: self.architecture().to_string(),
                        },
                    )
                    .into(),
                );
            }
            let res = {
                let mut mask_fn = |logits: &mut [f32], prev: Option<u32>| {
                    if logits.iter().any(|v| v.is_finite()) {
                        mask.apply_logits(logits, prev);
                    }
                };
                self.generate_streaming_inner_cancellable(
                    prompt,
                    &opts,
                    &mut wrapped_on_piece,
                    reuse_prefix,
                    Some(&mut mask_fn),
                    Some(&cancel_fn),
                )
            };
            if let Some(mask_err) = mask.mask_error() {
                self.reset_kv();
                return Err(
                    super::native_server::NativeInferenceError::GrammarMaskFailed(mask_err.clone())
                        .into(),
                );
            }
            res
        } else {
            self.generate_streaming_inner_cancellable(
                prompt,
                &opts,
                &mut wrapped_on_piece,
                reuse_prefix,
                None,
                Some(&cancel_fn),
            )
        };
        let (res, finish_reason, reused) = match outcome {
            Ok(tuple) => tuple,
            Err(err) => {
                self.reset_kv();
                return Err(err);
            }
        };
        Ok((
            NativeStreamResult {
                text: res.text,
                token_ids: res.token_ids,
                prompt_tokens: res.prompt_tokens,
                prefill_ms: res.prefill_ms,
                decode_ms: res.decode_ms,
                prompt_tps: res.prompt_tps,
                decode_tps: res.decode_tps,
                finish_reason: finish_reason.to_string(),
                kv_stats: res.kv_stats,
            },
            reused,
        ))
    }
}

#[inline]
fn is_fg_wire_special_token(tok: &GgufTokenizer, id: u32) -> bool {
    tok.tokens.get(id as usize).is_some_and(|s| {
        matches!(
            s.as_str(),
            "<start_function_call>" | "<end_function_call>" | "<escape>"
        )
    })
}

fn emit_utf8_chunks<F>(
    raw_bytes: &[u8],
    emitted: &mut usize,
    flush_incomplete: bool,
    on_token: &mut F,
) -> bool
where
    F: FnMut(&str) -> bool,
{
    while *emitted < raw_bytes.len() {
        let pending = &raw_bytes[*emitted..];
        match std::str::from_utf8(pending) {
            Ok(valid) => {
                *emitted = raw_bytes.len();
                if !valid.is_empty() && !on_token(valid) {
                    return false;
                }
                break;
            }
            Err(err) => {
                let valid_len = err.valid_up_to();
                if valid_len > 0 {
                    let valid = std::str::from_utf8(&pending[..valid_len])
                        .expect("valid UTF-8 prefix from Utf8Error::valid_up_to");
                    *emitted += valid_len;
                    if !on_token(valid) {
                        return false;
                    }
                }
                match err.error_len() {
                    Some(bad_len) => {
                        *emitted += bad_len;
                        if !on_token("\u{FFFD}") {
                            return false;
                        }
                    }
                    None => {
                        if flush_incomplete {
                            *emitted = raw_bytes.len();
                            if !on_token("\u{FFFD}") {
                                return false;
                            }
                        }
                        break;
                    }
                }
            }
        }
    }
    true
}

// ============================================================================
// Pure-Rust Gemma 3 math primitives & deterministic sampling
// ============================================================================

fn resolve_native_thread_count(cfg: &Gemma3Config) -> usize {
    if let Ok(raw) = std::env::var("SELFWARE_NATIVE_THREADS") {
        if let Ok(n) = raw.trim().parse::<usize>() {
            return n.clamp(1, 32);
        }
    }
    // Tiny synthetic models run fastest single-threaded without spawning workers.
    if cfg.vocab_size < 1024 && cfg.n_embd < 128 {
        return 1;
    }
    #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
    {
        super::k_quants::detect_mobile_pcore_threads(current_mobile_thermal_level())
    }
    #[cfg(not(any(target_os = "android", target_os = "ios", target_os = "macos")))]
    {
        super::k_quants::detect_physical_pcore_threads().clamp(1, 12)
    }
}

fn resolve_native_all_core_thread_count(cfg: &Gemma3Config) -> usize {
    if let Ok(raw) = std::env::var("SELFWARE_NATIVE_THREADS") {
        if let Ok(n) = raw.trim().parse::<usize>() {
            return n.clamp(1, 32);
        }
    }
    if cfg.vocab_size < 1024 && cfg.n_embd < 128 {
        return 1;
    }
    #[cfg(any(target_os = "android", target_os = "ios", target_os = "macos"))]
    {
        super::k_quants::detect_mobile_all_core_threads(current_mobile_thermal_level())
    }
    #[cfg(not(any(target_os = "android", target_os = "ios", target_os = "macos")))]
    {
        thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .clamp(1, 16)
    }
}

/// Apply NeoX / half-split RoPE (`GGML_ROPE_TYPE_NEOX`) in-place to a single
/// head vector, rotating pairs `(i, i + half)` for `i in 0..cos.len()`.
#[inline]
fn apply_rope_neox_inplace(head: &mut [f32], cos: &[f32], sin: &[f32]) {
    let half = cos.len();
    let (lo, hi) = head.split_at_mut(half);
    for (((x0, x1), &c), &s) in lo
        .iter_mut()
        .zip(hi[..half].iter_mut())
        .zip(cos.iter())
        .zip(sin.iter())
    {
        let a = *x0;
        let b = *x1;
        *x0 = a * c - b * s;
        *x1 = a * s + b * c;
    }
}

#[cfg(test)]
fn sample_logits(logits: &[f32], opts: &NativeGenOptions, rng: &mut SplitMix64) -> u32 {
    let mut scratch = SamplingScratch::new();
    sample_logits_with_scratch(
        logits,
        opts.temperature,
        opts.top_k,
        opts.top_p,
        rng,
        &mut scratch,
    )
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::gguf_loader::{TOKEN_TYPE_CONTROL, TOKEN_TYPE_NORMAL};
    use super::super::gguf_preflight::GGUF_MAGIC;
    use super::super::gpu_amd_mlir::AmdMlirComputeBackend;
    use super::super::gpu_cuda::CudaComputeBackend;
    use super::super::quant_kernels::quantize_q8_0_block;
    use super::*;

    fn write_gguf_str(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&(s.len() as u64).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }

    fn push_kv_u32(out: &mut Vec<u8>, key: &str, v: u32) {
        write_gguf_str(out, key);
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }

    fn push_kv_f32(out: &mut Vec<u8>, key: &str, v: f32) {
        write_gguf_str(out, key);
        out.extend_from_slice(&6u32.to_le_bytes());
        out.extend_from_slice(&v.to_le_bytes());
    }

    fn push_kv_bool(out: &mut Vec<u8>, key: &str, v: bool) {
        write_gguf_str(out, key);
        out.extend_from_slice(&7u32.to_le_bytes());
        out.push(u8::from(v));
    }

    fn push_kv_str(out: &mut Vec<u8>, key: &str, v: &str) {
        write_gguf_str(out, key);
        out.extend_from_slice(&8u32.to_le_bytes());
        write_gguf_str(out, v);
    }

    fn push_kv_str_arr(out: &mut Vec<u8>, key: &str, vals: &[String]) {
        write_gguf_str(out, key);
        out.extend_from_slice(&9u32.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for s in vals {
            write_gguf_str(out, s);
        }
    }

    fn push_kv_i32_arr(out: &mut Vec<u8>, key: &str, vals: &[i32]) {
        write_gguf_str(out, key);
        out.extend_from_slice(&9u32.to_le_bytes());
        out.extend_from_slice(&5u32.to_le_bytes());
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for &v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }

    fn push_kv_f32_arr(out: &mut Vec<u8>, key: &str, vals: &[f32]) {
        write_gguf_str(out, key);
        out.extend_from_slice(&9u32.to_le_bytes());
        out.extend_from_slice(&6u32.to_le_bytes());
        out.extend_from_slice(&(vals.len() as u64).to_le_bytes());
        for &v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }

    fn det_weights(len: usize, seed: usize, scale: f32) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let x = ((i
                    .wrapping_mul(67)
                    .wrapping_add(seed.wrapping_mul(131))
                    .wrapping_add(17))
                    % 251) as f32;
                ((x / 125.0) - 1.0) * scale
            })
            .collect()
    }

    fn encode_f32(vals: &[f32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(vals.len() * 4);
        for &v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    fn encode_q8_0_matrix(rows: usize, cols: usize, seed: usize, scale: f32) -> Vec<u8> {
        assert_eq!(cols % 32, 0);
        let vals = det_weights(rows * cols, seed, scale);
        let mut out = Vec::with_capacity(rows * (cols / 32) * 34);
        for blk in vals.as_chunks::<32>().0 {
            out.extend_from_slice(&quantize_q8_0_block(blk));
        }
        out
    }

    pub(in crate::engine) fn build_micro_functiongemma_bytes_for_test() -> Vec<u8> {
        build_micro_functiongemma_bytes_with_ctx(Some(512))
    }

    fn build_micro_functiongemma_bytes_with_ctx(context_length: Option<u32>) -> Vec<u8> {
        build_micro_functiongemma_bytes_with_ctx_and_eot(context_length, None)
    }

    fn build_micro_functiongemma_bytes_with_ctx_and_eot(
        context_length: Option<u32>,
        eot_token_id: Option<u32>,
    ) -> Vec<u8> {
        const ALIGN: usize = 32;
        let n_layers = 2usize;
        let n_embd = 64usize;
        let n_ff = 128usize;
        let n_head = 2usize;
        let n_head_kv = 1usize;
        let head_dim = 32usize;

        let mut tokens = vec![
            "<pad>".to_string(),
            "<eos>".to_string(),
            "<bos>".to_string(),
            "<unk>".to_string(),
            "<start_function_call>".to_string(),
            "<end_function_call>".to_string(),
            "<escape>".to_string(),
            "<start_function_declaration>".to_string(),
            "<end_function_declaration>".to_string(),
            "<start_of_turn>".to_string(),
            "<end_of_turn>".to_string(),
        ];
        let mut token_types = vec![TOKEN_TYPE_CONTROL; tokens.len()];
        for extra in ["call:", "ping", "query", "\n", "\t"] {
            tokens.push(extra.to_string());
            token_types.push(TOKEN_TYPE_NORMAL);
        }
        for byte in 32u8..=126u8 {
            tokens.push((byte as char).to_string());
            token_types.push(TOKEN_TYPE_NORMAL);
        }
        while tokens.len() < 128 {
            tokens.push(format!("extra_{}", tokens.len()));
            token_types.push(TOKEN_TYPE_NORMAL);
        }
        let vocab_size = tokens.len();
        let scores = vec![0.0f32; vocab_size];

        let mut kv_buf = Vec::new();
        let mut kv_count = 0u64;
        push_kv_str(&mut kv_buf, "general.architecture", "gemma3");
        kv_count += 1;
        push_kv_str(&mut kv_buf, "general.name", "micro-functiongemma-test");
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.block_count", n_layers as u32);
        kv_count += 1;
        if let Some(ctx) = context_length {
            push_kv_u32(&mut kv_buf, "gemma3.context_length", ctx);
            kv_count += 1;
        }
        push_kv_u32(&mut kv_buf, "gemma3.embedding_length", n_embd as u32);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.feed_forward_length", n_ff as u32);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.attention.head_count", n_head as u32);
        kv_count += 1;
        push_kv_u32(
            &mut kv_buf,
            "gemma3.attention.head_count_kv",
            n_head_kv as u32,
        );
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.attention.key_length", head_dim as u32);
        kv_count += 1;
        push_kv_u32(
            &mut kv_buf,
            "gemma3.attention.value_length",
            head_dim as u32,
        );
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.attention.sliding_window", 8);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.attention.sliding_window_pattern", 2);
        kv_count += 1;
        push_kv_f32(&mut kv_buf, "gemma3.rope.freq_base", 1_000_000.0);
        kv_count += 1;
        push_kv_f32(&mut kv_buf, "gemma3.rope.freq_base_swa", 10_000.0);
        kv_count += 1;
        push_kv_f32(&mut kv_buf, "gemma3.attention.layer_norm_rms_epsilon", 1e-6);
        kv_count += 1;
        push_kv_str(&mut kv_buf, "tokenizer.ggml.model", "llama");
        kv_count += 1;
        push_kv_str_arr(&mut kv_buf, "tokenizer.ggml.tokens", &tokens);
        kv_count += 1;
        push_kv_i32_arr(&mut kv_buf, "tokenizer.ggml.token_type", &token_types);
        kv_count += 1;
        push_kv_f32_arr(&mut kv_buf, "tokenizer.ggml.scores", &scores);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "tokenizer.ggml.bos_token_id", 2);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "tokenizer.ggml.eos_token_id", 1);
        kv_count += 1;
        if let Some(eot_id) = eot_token_id {
            push_kv_u32(&mut kv_buf, "tokenizer.ggml.eot_token_id", eot_id);
            kv_count += 1;
        }
        push_kv_bool(&mut kv_buf, "tokenizer.ggml.add_bos_token", true);
        kv_count += 1;

        let mut tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)> = Vec::new();
        tensors.push((
            "token_embd.weight".to_string(),
            vec![n_embd as u64, vocab_size as u64],
            GgmlType::Q8_0,
            encode_q8_0_matrix(vocab_size, n_embd, 1, 0.25),
        ));
        tensors.push((
            "output_norm.weight".to_string(),
            vec![n_embd as u64],
            GgmlType::F32,
            encode_f32(&vec![1.0f32; n_embd]),
        ));

        for l in 0..n_layers {
            let s = (l + 1) * 19;
            tensors.push((
                format!("blk.{l}.attn_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; n_embd]),
            ));
            tensors.push((
                format!("blk.{l}.attn_q.weight"),
                vec![n_embd as u64, (n_head * head_dim) as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_head * head_dim, n_embd, s + 1, 0.2),
            ));
            tensors.push((
                format!("blk.{l}.attn_k.weight"),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_head_kv * head_dim, n_embd, s + 2, 0.2),
            ));
            tensors.push((
                format!("blk.{l}.attn_v.weight"),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_head_kv * head_dim, n_embd, s + 3, 0.2),
            ));
            tensors.push((
                format!("blk.{l}.attn_q_norm.weight"),
                vec![head_dim as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; head_dim]),
            ));
            tensors.push((
                format!("blk.{l}.attn_k_norm.weight"),
                vec![head_dim as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; head_dim]),
            ));
            tensors.push((
                format!("blk.{l}.attn_output.weight"),
                vec![(n_head * head_dim) as u64, n_embd as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_embd, n_head * head_dim, s + 4, 0.2),
            ));
            tensors.push((
                format!("blk.{l}.post_attention_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![0.95f32; n_embd]),
            ));
            tensors.push((
                format!("blk.{l}.ffn_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; n_embd]),
            ));
            tensors.push((
                format!("blk.{l}.ffn_gate.weight"),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_ff, n_embd, s + 5, 0.15),
            ));
            tensors.push((
                format!("blk.{l}.ffn_up.weight"),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_ff, n_embd, s + 6, 0.15),
            ));
            tensors.push((
                format!("blk.{l}.ffn_down.weight"),
                vec![n_ff as u64, n_embd as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_embd, n_ff, s + 7, 0.15),
            ));
            tensors.push((
                format!("blk.{l}.post_ffw_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![0.95f32; n_embd]),
            ));
        }

        let mut offsets = Vec::with_capacity(tensors.len());
        let mut cursor = 0usize;
        for (_, _, _, data) in &tensors {
            let aligned = cursor.div_ceil(ALIGN) * ALIGN;
            offsets.push(aligned);
            cursor = aligned + data.len();
        }

        let mut out = Vec::new();
        out.extend_from_slice(&GGUF_MAGIC);
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
        out.extend_from_slice(&kv_count.to_le_bytes());
        out.extend_from_slice(&kv_buf);
        for ((name, dims, qtype, _), &off) in tensors.iter().zip(offsets.iter()) {
            write_gguf_str(&mut out, name);
            out.extend_from_slice(&(dims.len() as u32).to_le_bytes());
            for &d in dims {
                out.extend_from_slice(&d.to_le_bytes());
            }
            out.extend_from_slice(&qtype.id().to_le_bytes());
            out.extend_from_slice(&(off as u64).to_le_bytes());
        }
        let data_start = out.len().div_ceil(ALIGN) * ALIGN;
        out.resize(data_start, 0);
        for ((_, _, _, data), &off) in tensors.iter().zip(offsets.iter()) {
            let target = data_start + off;
            if out.len() < target {
                out.resize(target, 0);
            }
            out.extend_from_slice(data);
        }
        out
    }

    fn build_micro_gemma3_bytes() -> Vec<u8> {
        build_micro_gemma3_bytes_with_options(0.0, 0.0, 1.0)
    }

    fn build_micro_gemma3_bytes_with_options(
        attn_logit_softcapping: f32,
        final_logit_softcapping: f32,
        rope_linear_scale: f32,
    ) -> Vec<u8> {
        const ALIGN: usize = 32;
        let n_layers = 2usize;
        let n_embd = 64usize;
        let n_ff = 128usize;
        let n_head = 2usize;
        let n_head_kv = 1usize;
        let head_dim = 32usize;
        let vocab_size = 32usize;

        let mut tokens = vec![
            "<pad>".to_string(),
            "<eos>".to_string(),
            "<bos>".to_string(),
            "<unk>".to_string(),
        ];
        let mut token_types = vec![
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
            TOKEN_TYPE_CONTROL,
        ];
        for idx in 4..vocab_size {
            let ch = (b'a' + ((idx - 4) as u8 % 26)) as char;
            tokens.push(if idx == 4 {
                format!("\u{2581}{ch}")
            } else {
                ch.to_string()
            });
            token_types.push(TOKEN_TYPE_NORMAL);
        }
        let scores = vec![0.0f32; vocab_size];

        let mut kv_buf = Vec::new();
        let mut kv_count = 0u64;
        push_kv_str(&mut kv_buf, "general.architecture", "gemma3");
        kv_count += 1;
        push_kv_str(&mut kv_buf, "general.name", "micro-gemma3-metal-test");
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.block_count", n_layers as u32);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.context_length", 64);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.embedding_length", n_embd as u32);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.feed_forward_length", n_ff as u32);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.attention.head_count", n_head as u32);
        kv_count += 1;
        push_kv_u32(
            &mut kv_buf,
            "gemma3.attention.head_count_kv",
            n_head_kv as u32,
        );
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.attention.key_length", head_dim as u32);
        kv_count += 1;
        push_kv_u32(
            &mut kv_buf,
            "gemma3.attention.value_length",
            head_dim as u32,
        );
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.attention.sliding_window", 8);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "gemma3.attention.sliding_window_pattern", 2);
        kv_count += 1;
        push_kv_f32(&mut kv_buf, "gemma3.rope.freq_base", 1_000_000.0);
        kv_count += 1;
        push_kv_f32(&mut kv_buf, "gemma3.rope.freq_base_swa", 10_000.0);
        kv_count += 1;
        if rope_linear_scale > 1.0 {
            push_kv_str(&mut kv_buf, "gemma3.rope.scaling.type", "linear");
            kv_count += 1;
            push_kv_f32(&mut kv_buf, "gemma3.rope.scaling.factor", rope_linear_scale);
            kv_count += 1;
        }
        if attn_logit_softcapping > 0.0 {
            push_kv_f32(
                &mut kv_buf,
                "gemma3.attn_logit_softcapping",
                attn_logit_softcapping,
            );
            kv_count += 1;
        }
        if final_logit_softcapping > 0.0 {
            push_kv_f32(
                &mut kv_buf,
                "gemma3.final_logit_softcapping",
                final_logit_softcapping,
            );
            kv_count += 1;
        }
        push_kv_f32(&mut kv_buf, "gemma3.attention.layer_norm_rms_epsilon", 1e-6);
        kv_count += 1;
        push_kv_str(&mut kv_buf, "tokenizer.ggml.model", "llama");
        kv_count += 1;
        push_kv_str_arr(&mut kv_buf, "tokenizer.ggml.tokens", &tokens);
        kv_count += 1;
        push_kv_i32_arr(&mut kv_buf, "tokenizer.ggml.token_type", &token_types);
        kv_count += 1;
        push_kv_f32_arr(&mut kv_buf, "tokenizer.ggml.scores", &scores);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "tokenizer.ggml.bos_token_id", 2);
        kv_count += 1;
        push_kv_u32(&mut kv_buf, "tokenizer.ggml.eos_token_id", 1);
        kv_count += 1;
        push_kv_bool(&mut kv_buf, "tokenizer.ggml.add_bos_token", true);
        kv_count += 1;

        let mut tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)> = Vec::new();
        tensors.push((
            "token_embd.weight".to_string(),
            vec![n_embd as u64, vocab_size as u64],
            GgmlType::Q8_0,
            encode_q8_0_matrix(vocab_size, n_embd, 1, 0.25),
        ));
        tensors.push((
            "output_norm.weight".to_string(),
            vec![n_embd as u64],
            GgmlType::F32,
            encode_f32(&vec![1.0f32; n_embd]),
        ));

        for l in 0..n_layers {
            let s = (l + 1) * 19;
            tensors.push((
                format!("blk.{l}.attn_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; n_embd]),
            ));
            tensors.push((
                format!("blk.{l}.attn_q.weight"),
                vec![n_embd as u64, (n_head * head_dim) as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_head * head_dim, n_embd, s + 1, 0.2),
            ));
            tensors.push((
                format!("blk.{l}.attn_k.weight"),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_head_kv * head_dim, n_embd, s + 2, 0.2),
            ));
            tensors.push((
                format!("blk.{l}.attn_v.weight"),
                vec![n_embd as u64, (n_head_kv * head_dim) as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_head_kv * head_dim, n_embd, s + 3, 0.2),
            ));
            tensors.push((
                format!("blk.{l}.attn_q_norm.weight"),
                vec![head_dim as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; head_dim]),
            ));
            tensors.push((
                format!("blk.{l}.attn_k_norm.weight"),
                vec![head_dim as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; head_dim]),
            ));
            tensors.push((
                format!("blk.{l}.attn_output.weight"),
                vec![(n_head * head_dim) as u64, n_embd as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_embd, n_head * head_dim, s + 4, 0.2),
            ));
            tensors.push((
                format!("blk.{l}.post_attention_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![0.95f32; n_embd]),
            ));
            tensors.push((
                format!("blk.{l}.ffn_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; n_embd]),
            ));
            tensors.push((
                format!("blk.{l}.ffn_gate.weight"),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_ff, n_embd, s + 5, 0.15),
            ));
            tensors.push((
                format!("blk.{l}.ffn_up.weight"),
                vec![n_embd as u64, n_ff as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_ff, n_embd, s + 6, 0.15),
            ));
            tensors.push((
                format!("blk.{l}.ffn_down.weight"),
                vec![n_ff as u64, n_embd as u64],
                GgmlType::Q8_0,
                encode_q8_0_matrix(n_embd, n_ff, s + 7, 0.15),
            ));
            tensors.push((
                format!("blk.{l}.post_ffw_norm.weight"),
                vec![n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![0.95f32; n_embd]),
            ));
        }

        let mut offsets = Vec::with_capacity(tensors.len());
        let mut cursor = 0usize;
        for (_, _, _, data) in &tensors {
            let aligned = cursor.div_ceil(ALIGN) * ALIGN;
            offsets.push(aligned);
            cursor = aligned + data.len();
        }

        let mut out = Vec::new();
        out.extend_from_slice(&GGUF_MAGIC);
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
        out.extend_from_slice(&kv_count.to_le_bytes());
        out.extend_from_slice(&kv_buf);
        for ((name, dims, qtype, _), &off) in tensors.iter().zip(offsets.iter()) {
            write_gguf_str(&mut out, name);
            out.extend_from_slice(&(dims.len() as u32).to_le_bytes());
            for &d in dims {
                out.extend_from_slice(&d.to_le_bytes());
            }
            out.extend_from_slice(&qtype.id().to_le_bytes());
            out.extend_from_slice(&(off as u64).to_le_bytes());
        }
        let data_start = out.len().div_ceil(ALIGN) * ALIGN;
        out.resize(data_start, 0);
        for ((_, _, _, data), &off) in tensors.iter().zip(offsets.iter()) {
            let target = data_start + off;
            if out.len() < target {
                out.resize(target, 0);
            }
            out.extend_from_slice(data);
        }
        out
    }

    #[test]
    fn micro_gemma3_device_selection_and_metal_cpu_parity() {
        let raw = build_micro_gemma3_bytes();
        let tmp = tempfile::NamedTempFile::new().expect("temp micro gemma3 gguf");
        std::fs::write(tmp.path(), &raw).expect("write micro gemma3 gguf");

        // 1. Explicit CPU device skips Metal and reports CpuSimd honestly.
        let mut cpu_engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open cpu gguf"),
            32,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init CPU micro-Gemma3");
        assert_eq!(cpu_engine.compute_backend(), ComputeBackendKind::CpuSimd);
        assert_eq!(
            NativeCausalModel::compute_backend(&cpu_engine),
            ComputeBackendKind::CpuSimd
        );

        let opts = NativeGenOptions {
            max_tokens: 6,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };
        let cpu_gen = cpu_engine.generate("abc", &opts).expect("CPU generate");
        let cpu_logits = cpu_engine
            .forward_logits(4, 0)
            .expect("CPU logits")
            .to_vec();

        // 2. Explicit Metal on macOS (or honest error on non-macOS) with threshold=0
        // so Q/K/V batch, attn_output, fused GEGLU FFN, and LM head ALL execute on Metal.
        let metal_res = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open metal gguf"),
            32,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Metal,
            0,
        );

        if MetalComputeBackend::is_available() {
            let mut metal_engine = metal_res.expect("Metal must initialize when available");
            assert_eq!(
                metal_engine.compute_backend(),
                ComputeBackendKind::AppleMetal
            );
            assert_eq!(
                NativeCausalModel::compute_backend(&metal_engine),
                ComputeBackendKind::AppleMetal
            );
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            assert!(
                metal_engine
                    .gpu
                    .as_ref()
                    .expect("gpu executor")
                    .is_zero_copy(),
                "mmap GGUF should register zero-copy UMA weight region on macOS/iOS"
            );

            let metal_gen = metal_engine.generate("abc", &opts).expect("Metal generate");
            assert_eq!(
                metal_gen.token_ids, cpu_gen.token_ids,
                "Metal greedy tokens must match CPU SIMD exactly"
            );
            assert_eq!(metal_gen.text, cpu_gen.text);

            let metal_logits = metal_engine
                .forward_logits(4, 0)
                .expect("Metal logits")
                .to_vec();
            let max_diff = cpu_logits
                .iter()
                .zip(metal_logits.iter())
                .map(|(&a, &b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_diff < 5e-2,
                "Metal vs CPU micro-Gemma3 logit max_abs_diff={max_diff:.6e}"
            );
            // Explicitly drop `metal_engine` to exercise `metal_scratch` -> `gpu` -> `gguf` drop order.
            drop(metal_engine);
        } else {
            assert!(
                metal_res.is_err(),
                "Explicit Metal request must return Err when Metal is unavailable"
            );
        }

        // 3. Explicit CUDA / AMD requests MUST fail closed when unavailable (Slice 2 Bug 1).
        if !CudaComputeBackend::probe().is_available() {
            let cuda_res = NativeGemma3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(tmp.path()).expect("open cuda gguf"),
                32,
                Some(KvPrecision::Q8_0),
                ComputeDevicePreference::Cuda,
                0,
            );
            assert!(
                cuda_res.is_err(),
                "Explicit CUDA request must fail closed when CUDA is unavailable"
            );
            let cuda_ord_res = NativeGemma3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(tmp.path()).expect("open cuda:1 gguf"),
                32,
                Some(KvPrecision::Q8_0),
                ComputeDevicePreference::CudaOrdinal(1),
                0,
            );
            assert!(
                cuda_ord_res.is_err(),
                "Explicit CUDA ordinal request must fail closed when CUDA is unavailable"
            );
        }
        if !AmdMlirComputeBackend::probe().is_gpu_available() {
            let amd_res = NativeGemma3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(tmp.path()).expect("open amd gguf"),
                32,
                Some(KvPrecision::Q8_0),
                ComputeDevicePreference::AmdMlir,
                0,
            );
            assert!(
                amd_res.is_err(),
                "Explicit AMD MLIR request must fail closed when AMD ROCm/HIP is unavailable"
            );
        }

        // 4. Honest `compute_backend()` gating (Slice 2 Suggestion 2):
        // Micro-Gemma3's largest projection group is FFN (3 * 64 * 128 = 24,576 ops),
        // strictly below `DEFAULT_METAL_MIN_BATCH_OPS` (2,000,000), so Auto MUST
        // report `CpuSimd` when below threshold and report the live GPU only when
        // at least one projection passes the dispatch threshold (threshold = 0).
        let auto_below = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open auto below-threshold gguf"),
            32,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Auto,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("Auto below-threshold load");
        assert_eq!(
            auto_below.compute_backend(),
            ComputeBackendKind::CpuSimd,
            "Auto must honestly report CpuSimd when no projection crosses min_batch_ops"
        );

        let auto_eligible = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open auto eligible gguf"),
            32,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Auto,
            0,
        )
        .expect("Auto eligible-threshold load");
        let expected_eligible = if MetalComputeBackend::is_available() {
            ComputeBackendKind::AppleMetal
        } else if CudaComputeBackend::probe().is_available() {
            ComputeBackendKind::NvidiaCuda
        } else if AmdMlirComputeBackend::probe().is_gpu_available() {
            ComputeBackendKind::AmdMlirHip
        } else {
            ComputeBackendKind::CpuSimd
        };
        assert_eq!(auto_eligible.compute_backend(), expected_eligible);
    }

    #[test]
    fn micro_gemma3_batched_prefill_matches_single_token_prefill_cpu_and_metal() {
        let raw = build_micro_gemma3_bytes();
        let tmp = tempfile::NamedTempFile::new().expect("temp micro gemma3 gguf");
        std::fs::write(tmp.path(), &raw).expect("write micro gemma3 gguf");

        let opts = NativeGenOptions {
            max_tokens: 6,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };

        // Prompts spanning > CPU_PREFILL_BATCH_SIZE (16), > sliding_window (8),
        // and > METAL_PREFILL_BATCH_SIZE (16) to exercise multi-chunk batching
        // and in-batch SWA wrap-around.
        let prompts = ["abcdefghijklmnopq", "abcdefghijklmnopqrstu"];

        let mut cpu_engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open cpu gguf"),
            64,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init CPU engine");

        for &prompt in &prompts {
            let prompt_ids = cpu_engine.tokenizer().encode(prompt);
            assert!(
                prompt_ids.len() > CPU_PREFILL_BATCH_SIZE,
                "prompt `{prompt}` should exceed CPU batch size"
            );

            // Reference: strict single-token prefill + greedy decode.
            cpu_engine.reset_kv();
            for (pos, &tok) in prompt_ids.iter().enumerate() {
                cpu_engine
                    .forward_step(tok, pos, pos + 1 == prompt_ids.len())
                    .expect("single-token CPU prefill");
            }
            let single_logits = cpu_engine.scratch.logits.clone();
            let mut single_tokens = Vec::with_capacity(opts.max_tokens);
            let mut rng = SplitMix64::new(opts.seed);
            let mut next = sample_logits(&cpu_engine.scratch.logits, &opts, &mut rng);
            let mut pos = prompt_ids.len();
            while single_tokens.len() < opts.max_tokens && !cpu_engine.tokenizer().is_eog(next) {
                single_tokens.push(next);
                if single_tokens.len() >= opts.max_tokens {
                    break;
                }
                cpu_engine
                    .forward_step(next, pos, true)
                    .expect("single-token CPU decode");
                pos += 1;
                next = sample_logits(&cpu_engine.scratch.logits, &opts, &mut rng);
            }

            // Batched prefill via `prefill_tokens` + `generate`.
            cpu_engine.reset_kv();
            cpu_engine
                .prefill_tokens(&prompt_ids, 0, true)
                .expect("batched CPU prefill");
            let batch_logits = cpu_engine.scratch.logits.clone();
            let max_diff = single_logits
                .iter()
                .zip(batch_logits.iter())
                .map(|(&a, &b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_diff < 1e-4,
                "CPU batched vs single-token prefill logit max_diff={max_diff:.6e} for `{prompt}`"
            );

            let batch_gen = cpu_engine.generate(prompt, &opts).expect("CPU generate");
            assert_eq!(
                batch_gen.token_ids, single_tokens,
                "CPU batched prefill greedy tokens must match single-token prefill 100%"
            );
        }

        // Also verify Metal multi-token prefill parity when Metal is available.
        if MetalComputeBackend::is_available() {
            let mut metal_engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(tmp.path()).expect("open metal gguf"),
                64,
                Some(KvPrecision::Q8_0),
                ComputeDevicePreference::Metal,
                0,
            )
            .expect("init Metal engine");
            assert_eq!(
                metal_engine.compute_backend(),
                ComputeBackendKind::AppleMetal
            );

            for &prompt in &prompts {
                let prompt_ids = metal_engine.tokenizer().encode(prompt);

                metal_engine.reset_kv();
                for (pos, &tok) in prompt_ids.iter().enumerate() {
                    metal_engine
                        .forward_step(tok, pos, pos + 1 == prompt_ids.len())
                        .expect("single-token Metal prefill");
                }
                let single_logits = metal_engine.scratch.logits.clone();
                let mut single_tokens = Vec::with_capacity(opts.max_tokens);
                let mut rng = SplitMix64::new(opts.seed);
                let mut next = sample_logits(&metal_engine.scratch.logits, &opts, &mut rng);
                let mut pos = prompt_ids.len();
                while single_tokens.len() < opts.max_tokens
                    && !metal_engine.tokenizer().is_eog(next)
                {
                    single_tokens.push(next);
                    if single_tokens.len() >= opts.max_tokens {
                        break;
                    }
                    metal_engine
                        .forward_step(next, pos, true)
                        .expect("single-token Metal decode");
                    pos += 1;
                    next = sample_logits(&metal_engine.scratch.logits, &opts, &mut rng);
                }

                metal_engine.reset_kv();
                metal_engine
                    .prefill_tokens(&prompt_ids, 0, true)
                    .expect("batched Metal prefill");
                let batch_logits = metal_engine.scratch.logits.clone();
                let max_diff = single_logits
                    .iter()
                    .zip(batch_logits.iter())
                    .map(|(&a, &b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                assert!(
                    max_diff < 1e-3,
                    "Metal batched vs single-token prefill logit max_diff={max_diff:.6e} for `{prompt}`"
                );

                let batch_gen = metal_engine
                    .generate(prompt, &opts)
                    .expect("Metal generate");
                assert_eq!(
                    batch_gen.token_ids, single_tokens,
                    "Metal batched prefill greedy tokens must match single-token prefill 100%"
                );
            }
        }
    }

    #[test]
    fn micro_gemma3_multi_turn_prefix_reuse_bit_exact_including_swa_wrap() {
        let raw = build_micro_gemma3_bytes();
        let tmp = tempfile::NamedTempFile::new().expect("temp micro gemma3 gguf");
        std::fs::write(tmp.path(), &raw).expect("write micro gemma3 gguf");

        let mut engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open cpu gguf"),
            64,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init CPU engine");

        assert!(NativeCausalModel::supports_prefix_cache(&engine));
        assert_eq!(NativeCausalModel::cached_prefix_len(&engine), 0);

        // Scenario A: Within SWA window (window=8), lossless truncation reuses prefix.
        let mut nop = |_: &str| true;
        let (t1_small, reuse_1) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "abcd",
            2,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Turn 1 within SWA window");
        assert_eq!(reuse_1, 0);
        assert_eq!(t1_small.prompt_tokens, 5);
        assert_eq!(
            NativeCausalModel::cached_prefix_len(&engine),
            engine.kv_stats().seq_len
        );

        let (warm_a, reuse_a) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "abcdef",
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Warm Turn 2 within SWA window");
        assert!(
            reuse_a >= 5,
            "expected Turn 2 within SWA window to reuse >= 5 prefix tokens, got {reuse_a}"
        );

        engine.reset_kv();
        assert_eq!(NativeCausalModel::cached_prefix_len(&engine), 0);
        let (cold_a, cold_reuse_a) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "abcdef",
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Cold Turn 2 within SWA window");
        assert_eq!(cold_reuse_a, 0);
        assert_eq!(
            warm_a.token_ids, cold_a.token_ids,
            "Warm Turn 2 within SWA window must be bit-exact with cold run"
        );
        assert_eq!(warm_a.text, cold_a.text);

        // Scenario B: Across SWA window wrap-around (window=8) via KvPrefixCheckpoint!
        // Turn 1 has 13 prompt tokens (> 8) and generates 5 tokens (4 fed into KV => seq_len=17 > 8).
        engine.reset_kv();
        let turn1_prompt = "abcdefghijkl";
        let (t1_wrap, reuse_wrap_1) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            turn1_prompt,
            5,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Turn 1 across SWA wrap");
        assert_eq!(reuse_wrap_1, 0);
        assert_eq!(t1_wrap.prompt_tokens, 13);
        assert!(
            engine.kv_stats().seq_len > engine.config().sliding_window,
            "Turn 1 must wrap SWA window (seq_len={}, window={})",
            engine.kv_stats().seq_len,
            engine.config().sliding_window
        );
        assert_eq!(
            NativeCausalModel::cached_prefix_len(&engine),
            engine.kv_stats().seq_len
        );
        assert!(
            !engine.kv_cache.can_truncate_prefix_losslessly(13),
            "SWA wrap-around must require KvPrefixCheckpoint restoration to rewind to 13"
        );
        assert!(
            !engine.cached_prefix_checkpoints.is_empty(),
            "SWA model must retain a KvPrefixCheckpoint after Turn 1 prefill"
        );

        // Turn 2 appends follow-up tokens to Turn 1's prompt -> must restore SWA checkpoint!
        let turn2_branch = "abcdefghijklmno";
        let (warm_b, reuse_b) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            turn2_branch,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Warm Turn 2 across SWA wrap");
        assert_eq!(
            reuse_b, 13,
            "Warm Turn 2 must restore all 13 prompt prefix tokens across SWA wrap-around"
        );

        // Cold Turn 2 reference.
        engine.reset_kv();
        assert_eq!(NativeCausalModel::cached_prefix_len(&engine), 0);
        assert!(engine.cached_prefix_checkpoints.is_empty());
        let (cold_b, cold_reuse_b) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            turn2_branch,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Cold Turn 2 across SWA wrap");
        assert_eq!(cold_reuse_b, 0);
        assert_eq!(
            warm_b.token_ids, cold_b.token_ids,
            "Warm Turn 2 across SWA wrap-around must produce 100% bit-exact tokens vs cold run"
        );
        assert_eq!(warm_b.text, cold_b.text);

        // Scenario C: Multi-turn conversation appending Turn 1's response + user follow-up
        // across SWA wrap-around (exact tip continuation or checkpoint fallback).
        engine.reset_kv();
        let (t1_chat, _) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            turn1_prompt,
            4,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Chat Turn 1");
        let turn2_chat = format!("{turn1_prompt}{}xyz", t1_chat.text);
        let (warm_c, reuse_c) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            &turn2_chat,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Warm Chat Turn 2");
        assert!(
            reuse_c >= 13,
            "Chat Turn 2 must reuse >= 13 prefix tokens across SWA wrap, got {reuse_c}"
        );

        engine.reset_kv();
        let (cold_c, _) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            &turn2_chat,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Cold Chat Turn 2");
        assert_eq!(
            warm_c.token_ids, cold_c.token_ids,
            "Warm Chat Turn 2 must produce 100% bit-exact tokens vs cold run"
        );
        assert_eq!(warm_c.text, cold_c.text);

        // Verify `reset_kv()` fully invalidates cached prefix metadata.
        engine.reset_kv();
        assert_eq!(engine.cached_prefix_len(), 0);
        assert!(engine.cached_prompt_tokens.is_empty());
        assert!(engine.cached_prefix_checkpoints.is_empty());
        assert!(engine.pinned_prefix_checkpoint.is_none());

        // Pin a shared static prefix (longer than SWA window) and verify two
        // completely distinct user turns reuse the pinned prefix bit-exact vs cold runs!
        let static_prefix = "abcdefghijkl";
        let pinned_len = engine
            .pin_prefix_checkpoint(static_prefix)
            .expect("pin static prefix");
        assert_eq!(pinned_len, 13);
        assert!(engine.pinned_prefix_checkpoint.is_some());

        let turn_a = "abcdefghijklmno";
        let (warm_a, reuse_a) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            turn_a,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Turn A after pin");
        assert_eq!(
            reuse_a, 13,
            "Turn A must continue directly from pinned prefix"
        );

        // Turn B diverges immediately after `static_prefix` (shorter than Turn A's prompt!)
        // — previously missed `cached_prefix_checkpoint` and cold-prefilled from 0!
        let turn_b = "abcdefghijklpqr";
        let (warm_b2, reuse_b2) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            turn_b,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Turn B distinct branch after SWA wrap");
        assert_eq!(
            reuse_b2, 13,
            "Distinct Turn B must restore pinned SWA prefix checkpoint bit-exact"
        );

        engine.reset_kv();
        let (cold_b2, cold_reuse_b2) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            turn_b,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut nop,
        )
        .expect("Cold Turn B reference");
        assert_eq!(cold_reuse_b2, 0);
        assert_eq!(
            warm_b2.token_ids, cold_b2.token_ids,
            "Pinned SWA prefix restore must produce 100% bit-exact tokens vs cold run"
        );
        assert_eq!(warm_b2.text, cold_b2.text);
        let _ = warm_a;
    }

    #[test]
    fn matrix_slice_single_chunk_check_catches_chunk_straddling() {
        // Single-chunk weight slab: any valid sub-slice fits.
        assert!(matrix_slice_fits_single_chunk(0, 1024, 65536, 1, 65536));
        assert!(matrix_slice_fits_single_chunk(
            32768, 65536, 65536, 1, 65536
        ));
        assert!(!matrix_slice_fits_single_chunk(
            32768, 65537, 65536, 1, 65536
        ));
        assert!(!matrix_slice_fits_single_chunk(1024, 1024, 65536, 1, 65536));

        // Multi-chunk weight slab (chunk_cap = 65536, total = 131072):
        // slices inside chunk 0 or chunk 1 pass; slices straddling 65536 are rejected.
        assert!(matrix_slice_fits_single_chunk(0, 65536, 131072, 2, 65536));
        assert!(matrix_slice_fits_single_chunk(
            65536, 131072, 131072, 2, 65536
        ));
        assert!(!matrix_slice_fits_single_chunk(
            65500, 65600, 131072, 2, 65536
        ));
        assert!(!matrix_slice_fits_single_chunk(0, 131072, 131072, 2, 65536));

        // Verify CUDA/AMD sub-buffer offset alignment table.
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::F32), 4);
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::F16), 2);
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::Bf16), 2);
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::Q8_0), 2);
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::Q4_0), 2);
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::Ptq1_0), 2);
        assert_eq!(gpu_qtype_offset_alignment(GgmlType::Q4K), 1);
    }

    fn cosine_sim(a: &[f32], b: &[f32]) -> f32 {
        let mut dot = 0.0f64;
        let mut na = 0.0f64;
        let mut nb = 0.0f64;
        for (&x, &y) in a.iter().zip(b.iter()) {
            let xf = f64::from(x);
            let yf = f64::from(y);
            dot += xf * yf;
            na += xf * xf;
            nb += yf * yf;
        }
        if na == 0.0 || nb == 0.0 {
            0.0
        } else {
            (dot / (na.sqrt() * nb.sqrt())) as f32
        }
    }

    #[test]
    fn micro_gemma3_single_cb_metal_f16_and_q4_rot_match_cpu() {
        let raw = build_micro_gemma3_bytes();
        let tmp = tempfile::NamedTempFile::new().expect("temp micro gemma3 gguf");
        std::fs::write(tmp.path(), &raw).expect("write micro gemma3 gguf");

        let opts = NativeGenOptions {
            max_tokens: 6,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };

        // 1. CPU references (F32 exact + RotatedQ4_0 FlashAttention-2).
        let mut cpu_f32 = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open cpu f32 gguf"),
            64,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init CPU F32 micro-Gemma3");
        assert!(!cpu_f32.uses_metal_single_cb());
        assert_eq!(cpu_f32.compute_backend(), ComputeBackendKind::CpuSimd);

        let mut cpu_q4 = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open cpu q4 gguf"),
            64,
            Some(KvPrecision::RotatedQ4_0),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init CPU RotatedQ4_0 micro-Gemma3");
        assert!(!cpu_q4.uses_metal_single_cb());

        // Prompt length = 14 (> sliding_window 8, > CPU_PREFILL_BATCH_SIZE 8) so
        // prefill + 6 decode tokens exercise SWA wrap-around and full attention.
        let wrap_prompt = "abcdefghijklm";
        let wrap_ids = cpu_f32.tokenizer().encode(wrap_prompt);
        assert!(wrap_ids.len() > cpu_f32.config().sliding_window);

        let cpu_f32_gen = cpu_f32
            .generate(wrap_prompt, &opts)
            .expect("CPU F32 generate");
        let cpu_f32_final_logits = cpu_f32.scratch.logits.clone();
        assert_eq!(cpu_f32.kv_stats().precision, KvPrecision::F32);
        assert!(cpu_f32.kv_stats().swa_saved_bytes > 0);

        let cpu_q4_gen = cpu_q4
            .generate(wrap_prompt, &opts)
            .expect("CPU Q4 generate");
        let cpu_q4_final_logits = cpu_q4.scratch.logits.clone();
        assert_eq!(cpu_q4.kv_stats().precision, KvPrecision::RotatedQ4_0);
        assert!(cpu_q4.kv_stats().swa_saved_bytes > 0);
        assert!(
            cosine_sim(&cpu_f32_final_logits, &cpu_q4_final_logits) > 0.99,
            "CPU FlashAttention-2 RotatedQ4_0 must track F32 reference closely"
        );

        if !MetalComputeBackend::is_available() {
            return;
        }

        // 2. Verify single-CB toggle: disabled when `enable_metal_single_cb = false`.
        let metal_legacy = NativeGemma3Engine::from_gguf_with_kv_and_device_inner(
            GgufModelFile::open(tmp.path()).expect("open metal legacy gguf"),
            64,
            Some(KvPrecision::F16),
            ComputeDevicePreference::Metal,
            0,
            false,
        )
        .expect("init legacy Metal engine");
        assert!(!metal_legacy.uses_metal_single_cb());
        drop(metal_legacy);

        // 3. Single-CB Metal in F16 GPU KV mode (threshold = 0).
        let mut metal_f16 = NativeGemma3Engine::from_gguf_with_kv_and_device_inner(
            GgufModelFile::open(tmp.path()).expect("open metal f16 gguf"),
            64,
            Some(KvPrecision::F16),
            ComputeDevicePreference::Metal,
            0,
            true,
        )
        .expect("init Metal single-CB F16");
        assert!(
            metal_f16.uses_metal_single_cb(),
            "Metal single-CB must activate on macOS with threshold=0"
        );
        assert_eq!(metal_f16.compute_backend(), ComputeBackendKind::AppleMetal);
        assert_eq!(
            metal_f16.kv_stats().allocated_bytes,
            0,
            "GPU KV buffers must allocate lazily on first use"
        );

        let metal_f16_gen = metal_f16
            .generate(wrap_prompt, &opts)
            .expect("Metal F16 generate");
        let metal_f16_final_logits = metal_f16.scratch.logits.clone();
        let f16_stats = metal_f16.kv_stats();
        assert_eq!(f16_stats.precision, KvPrecision::F16);
        assert_eq!(metal_f16_gen.kv_stats.precision, KvPrecision::F16);
        assert!(f16_stats.allocated_bytes > 0);
        assert!(
            f16_stats.swa_saved_bytes > 0,
            "SWA wrap-around must report positive swa_saved_bytes on Metal F16"
        );
        assert_eq!(
            metal_f16_gen.token_ids, cpu_f32_gen.token_ids,
            "Metal single-CB F16 greedy tokens must match CPU F32 across SWA wrap"
        );
        let f16_max_diff = cpu_f32_final_logits
            .iter()
            .zip(metal_f16_final_logits.iter())
            .map(|(&a, &b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            f16_max_diff < 5e-2,
            "Metal single-CB F16 vs CPU F32 logit max_abs_diff={f16_max_diff:.6e}"
        );

        // 4. Single-CB Metal in 4-bit `RotatedQ4_0` GPU KV mode (threshold = 0).
        let mut metal_q4 = NativeGemma3Engine::from_gguf_with_kv_and_device_inner(
            GgufModelFile::open(tmp.path()).expect("open metal q4 gguf"),
            64,
            Some(KvPrecision::RotatedQ4_0),
            ComputeDevicePreference::Metal,
            0,
            true,
        )
        .expect("init Metal single-CB RotatedQ4_0");
        assert!(
            metal_q4.uses_metal_single_cb(),
            "Metal single-CB 4-bit RotatedQ4_0 must activate on macOS with threshold=0"
        );
        assert_eq!(metal_q4.kv_stats().allocated_bytes, 0);

        let metal_q4_gen = metal_q4
            .generate(wrap_prompt, &opts)
            .expect("Metal RotatedQ4_0 generate");
        let metal_q4_final_logits = metal_q4.scratch.logits.clone();
        let q4_stats = metal_q4.kv_stats();
        assert_eq!(q4_stats.precision, KvPrecision::RotatedQ4_0);
        assert_eq!(metal_q4_gen.kv_stats.precision, KvPrecision::RotatedQ4_0);
        assert!(q4_stats.allocated_bytes > 0);
        assert!(
            q4_stats.allocated_bytes < f16_stats.allocated_bytes,
            "4-bit RotatedQ4_0 GPU KV ({}) must be strictly smaller than F16 GPU KV ({})",
            q4_stats.allocated_bytes,
            f16_stats.allocated_bytes
        );
        assert!(
            q4_stats.swa_saved_bytes > 0,
            "SWA wrap-around must report positive swa_saved_bytes on Metal RotatedQ4_0"
        );

        let q4_vs_cpu_q4_max_diff = cpu_q4_final_logits
            .iter()
            .zip(metal_q4_final_logits.iter())
            .map(|(&a, &b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        let q4_vs_cpu_q4_cos = cosine_sim(&cpu_q4_final_logits, &metal_q4_final_logits);
        let q4_vs_cpu_f32_cos = cosine_sim(&cpu_f32_final_logits, &metal_q4_final_logits);
        assert!(
            q4_vs_cpu_q4_cos > 0.999,
            "Metal single-CB RotatedQ4_0 vs CPU RotatedQ4_0 cosine={q4_vs_cpu_q4_cos:.6}, max_diff={q4_vs_cpu_q4_max_diff:.6e}"
        );
        assert!(
            q4_vs_cpu_q4_max_diff < 5e-2,
            "Metal single-CB RotatedQ4_0 vs CPU RotatedQ4_0 logit max_abs_diff={q4_vs_cpu_q4_max_diff:.6e}"
        );
        assert!(
            q4_vs_cpu_f32_cos > 0.99,
            "Metal single-CB RotatedQ4_0 vs CPU F32 cosine={q4_vs_cpu_f32_cos:.6}"
        );
        assert_eq!(
            metal_q4_gen.token_ids, cpu_q4_gen.token_ids,
            "Metal single-CB RotatedQ4_0 greedy tokens must match CPU RotatedQ4_0 across SWA wrap"
        );

        // 5. Multi-turn prefix reuse (within SWA window + across SWA wrap via GPU SWA checkpoint)
        //    AND idle-eviction UMA reclamation (`reset_kv()` -> 0 bytes) for BOTH F16 and RotatedQ4_0!
        for (label, engine) in [
            ("Metal F16", &mut metal_f16),
            ("Metal RotatedQ4_0", &mut metal_q4),
        ] {
            engine.reset_kv();
            assert_eq!(
                engine.kv_stats().allocated_bytes,
                0,
                "{label}: reset_kv() must reclaim GPU KV UMA buffers to 0 bytes"
            );
            assert_eq!(engine.cached_prefix_len(), 0);

            // 5a. Within SWA window (window = 8): lossless GPU truncation.
            let mut nop = |_: &str| true;
            let (_, r1) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                engine, "abcd", 2, 0.0, 40, 0.95, 42, &mut nop,
            )
            .expect("Turn 1 within SWA");
            assert_eq!(r1, 0);
            assert_eq!(engine.cached_prefix_len(), engine.kv_stats().seq_len);

            let (warm_short, reuse_short) =
                NativeCausalModel::generate_streaming_with_prefix_reuse(
                    engine, "abcdef", 6, 0.0, 40, 0.95, 42, &mut nop,
                )
                .expect("Warm Turn 2 within SWA");
            assert!(
                reuse_short >= 5,
                "{label}: expected >= 5 reused prefix tokens within SWA, got {reuse_short}"
            );

            engine.reset_kv();
            assert_eq!(engine.kv_stats().allocated_bytes, 0);
            let (cold_short, _) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                engine, "abcdef", 6, 0.0, 40, 0.95, 42, &mut nop,
            )
            .expect("Cold Turn 2 within SWA");
            assert_eq!(
                warm_short.token_ids, cold_short.token_ids,
                "{label}: warm Turn 2 within SWA must match cold Turn 2 bit-exact"
            );

            // 5b. Across SWA wrap-around (13 prompt tokens + 5 decode tokens -> seq_len=17 > 8):
            //     restores GPU SWA checkpoint bit-exact!
            engine.reset_kv();
            let turn1_prompt = "abcdefghijkl";
            let (t1_wrap, _) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                engine,
                turn1_prompt,
                5,
                0.0,
                40,
                0.95,
                42,
                &mut nop,
            )
            .expect("Turn 1 SWA wrap");
            assert_eq!(t1_wrap.prompt_tokens, 13);
            assert!(engine.kv_stats().seq_len > engine.config().sliding_window);
            assert!(!engine.can_truncate_prefix_losslessly(13));

            let turn2_branch = "abcdefghijklmno";
            let (warm_wrap, reuse_wrap) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                engine,
                turn2_branch,
                6,
                0.0,
                40,
                0.95,
                42,
                &mut nop,
            )
            .expect("Warm Turn 2 across SWA wrap");
            assert_eq!(
                reuse_wrap, 13,
                "{label}: Warm Turn 2 must restore 13 prompt prefix tokens across SWA wrap"
            );

            engine.reset_kv();
            assert_eq!(engine.kv_stats().allocated_bytes, 0);
            let (cold_wrap, _) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                engine,
                turn2_branch,
                6,
                0.0,
                40,
                0.95,
                42,
                &mut nop,
            )
            .expect("Cold Turn 2 across SWA wrap");
            assert_eq!(
                warm_wrap.token_ids, cold_wrap.token_ids,
                "{label}: Warm Turn 2 across SWA wrap must match cold Turn 2 bit-exact"
            );
            assert_eq!(warm_wrap.text, cold_wrap.text);

            engine.reset_kv();
            assert_eq!(engine.kv_stats().allocated_bytes, 0);
        }

        // 6. Verify attn_logit_softcapping + final_logit_softcapping + linear RoPE scaling parity.
        let cap_raw = build_micro_gemma3_bytes_with_options(50.0, 30.0, 2.0);
        let cap_tmp = tempfile::NamedTempFile::new().expect("temp softcap gemma3 gguf");
        std::fs::write(cap_tmp.path(), &cap_raw).expect("write softcap gemma3 gguf");

        let mut cap_cpu = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(cap_tmp.path()).expect("open cap cpu"),
            64,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init cap CPU");
        let mut cap_metal_f16 = NativeGemma3Engine::from_gguf_with_kv_and_device_inner(
            GgufModelFile::open(cap_tmp.path()).expect("open cap metal f16"),
            64,
            Some(KvPrecision::F16),
            ComputeDevicePreference::Metal,
            0,
            true,
        )
        .expect("init cap Metal F16");
        let mut cap_metal_q4 = NativeGemma3Engine::from_gguf_with_kv_and_device_inner(
            GgufModelFile::open(cap_tmp.path()).expect("open cap metal q4"),
            64,
            Some(KvPrecision::RotatedQ4_0),
            ComputeDevicePreference::Metal,
            0,
            true,
        )
        .expect("init cap Metal Q4");
        assert!(cap_metal_f16.uses_metal_single_cb());
        assert!(cap_metal_q4.uses_metal_single_cb());

        let cap_cpu_gen = cap_cpu.generate(wrap_prompt, &opts).expect("cap CPU gen");
        let cap_f16_gen = cap_metal_f16
            .generate(wrap_prompt, &opts)
            .expect("cap Metal F16 gen");
        let _cap_q4_gen = cap_metal_q4
            .generate(wrap_prompt, &opts)
            .expect("cap Metal Q4 gen");
        assert_eq!(cap_f16_gen.token_ids, cap_cpu_gen.token_ids);
        let cap_f16_diff = cap_cpu
            .scratch
            .logits
            .iter()
            .zip(cap_metal_f16.scratch.logits.iter())
            .map(|(&a, &b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            cap_f16_diff < 5e-2,
            "Softcap + linear RoPE Metal F16 vs CPU max_diff={cap_f16_diff:.6e}"
        );
        assert!(
            cosine_sim(&cap_cpu.scratch.logits, &cap_metal_q4.scratch.logits) > 0.99,
            "Softcap + linear RoPE Metal RotatedQ4_0 must match CPU F32 closely"
        );

        // Explicitly drop all Metal engines to exercise `metal_decode` -> `gpu` -> `gguf` drop order.
        drop(cap_metal_q4);
        drop(cap_metal_f16);
        drop(metal_q4);
        drop(metal_f16);
    }

    #[test]
    fn micro_gemma3_metal_single_cb_24tok_prefill_f16_and_q4_rot_parity() {
        if !MetalComputeBackend::is_available() {
            return;
        }

        let raw = build_micro_gemma3_bytes();
        let tmp = tempfile::NamedTempFile::new().expect("temp micro gemma3 gguf");
        std::fs::write(tmp.path(), &raw).expect("write micro gemma3 gguf");

        let opts = NativeGenOptions {
            max_tokens: 6,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };

        // 24 tokens = chunk 16 + chunk 8 (crossing METAL_PREFILL_BATCH_SIZE=16
        // AND wrapping sliding_window=8 three full times), plus a 19-token prompt
        // (16 + 3) exercising tail chunks < 4.
        let prompt_24 = "abcdefghijklmnopqrstuvw";
        let prompt_19 = "abcdefghijklmnopqr";

        for (label, metal_kv, cpu_kv) in [
            ("F16", KvPrecision::F16, KvPrecision::F16),
            (
                "RotatedQ4_0",
                KvPrecision::RotatedQ4_0,
                KvPrecision::RotatedQ4_0,
            ),
        ] {
            let mut cpu_eng = NativeGemma3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(tmp.path()).expect("open cpu gguf"),
                64,
                Some(cpu_kv),
                ComputeDevicePreference::Cpu,
                DEFAULT_METAL_MIN_BATCH_OPS,
            )
            .expect("init CPU reference engine");

            let mut metal_eng = NativeGemma3Engine::from_gguf_with_kv_and_device_inner(
                GgufModelFile::open(tmp.path()).expect("open metal gguf"),
                64,
                Some(metal_kv),
                ComputeDevicePreference::Metal,
                0,
                true,
            )
            .expect("init Metal single-CB engine");
            assert!(
                metal_eng.uses_metal_single_cb(),
                "{label}: Metal single-CB must be active"
            );
            assert!(
                metal_eng
                    .metal_decode
                    .as_ref()
                    .expect("metal_decode present")
                    .prefill
                    .is_none(),
                "{label}: prefill scratch must allocate lazily on first multi-token prefill"
            );

            for &(prompt, expected_len) in &[(prompt_24, 24usize), (prompt_19, 19usize)] {
                let prompt_ids = metal_eng.tokenizer().encode(prompt);
                assert_eq!(
                    prompt_ids.len(),
                    expected_len,
                    "prompt `{prompt}` must encode to exactly {expected_len} tokens"
                );

                // 1. CPU reference prefill + greedy decode.
                cpu_eng.reset_kv();
                cpu_eng
                    .prefill_tokens(&prompt_ids, 0, true)
                    .expect("CPU prefill");
                let cpu_logits = cpu_eng.scratch.logits.clone();
                let cpu_argmax = sample_logits(&cpu_logits, &opts, &mut SplitMix64::new(opts.seed));
                let cpu_gen = cpu_eng.generate(prompt, &opts).expect("CPU generate");

                // 2. Single-token Metal single-CB prefill (`forward_step` loop) + greedy decode.
                metal_eng.reset_kv();
                for (pos, &tok) in prompt_ids.iter().enumerate() {
                    metal_eng
                        .forward_step(tok, pos, pos + 1 == prompt_ids.len())
                        .expect("single-token Metal prefill");
                }
                let single_logits = metal_eng.scratch.logits.clone();
                let single_argmax =
                    sample_logits(&single_logits, &opts, &mut SplitMix64::new(opts.seed));
                let mut single_tokens = Vec::with_capacity(opts.max_tokens);
                let mut rng = SplitMix64::new(opts.seed);
                let mut next = sample_logits(&metal_eng.scratch.logits, &opts, &mut rng);
                let mut pos = prompt_ids.len();
                while single_tokens.len() < opts.max_tokens && !metal_eng.tokenizer().is_eog(next) {
                    single_tokens.push(next);
                    if single_tokens.len() >= opts.max_tokens {
                        break;
                    }
                    metal_eng
                        .forward_step(next, pos, true)
                        .expect("single-token Metal decode");
                    pos += 1;
                    next = sample_logits(&metal_eng.scratch.logits, &opts, &mut rng);
                }

                // 3. Multi-token tiled Metal single-CB prefill (`16 + 8` / `16 + 3`) + greedy decode.
                metal_eng.reset_kv();
                metal_eng
                    .prefill_tokens(&prompt_ids, 0, true)
                    .expect("multi-token Metal prefill");
                let batch_logits = metal_eng.scratch.logits.clone();
                let batch_argmax =
                    sample_logits(&batch_logits, &opts, &mut SplitMix64::new(opts.seed));

                let pf = metal_eng
                    .metal_decode
                    .as_ref()
                    .and_then(|md| md.prefill.as_ref())
                    .expect("prefill scratch lazily allocated");
                assert_eq!(pf.capacity_tokens, METAL_PREFILL_BATCH_SIZE);
                assert!(
                    pf.allocated_bytes() < 2 * 1024 * 1024,
                    "{label}: prefill scratch UMA footprint {} bytes must stay < 2 MiB",
                    pf.allocated_bytes()
                );

                // Compare multi-token Metal vs single-token Metal (< 5e-3, identical argmax + sequence).
                let diff_vs_single = single_logits
                    .iter()
                    .zip(batch_logits.iter())
                    .map(|(&a, &b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                assert!(
                    diff_vs_single < 5e-3,
                    "{label} ({expected_len} tok): multi-token vs single-token Metal max_logit_diff={diff_vs_single:.6e} >= 5e-3"
                );
                assert_eq!(
                    batch_argmax, single_argmax,
                    "{label} ({expected_len} tok): multi-token Metal argmax must match single-token Metal"
                );

                // Compare multi-token Metal vs CPU (`Q8_0Activation` on CPU vs `F32` activations
                // on Metal => `< 5e-2` max logit diff, `> 0.999` cosine similarity, identical argmax + sequence).
                let diff_vs_cpu = cpu_logits
                    .iter()
                    .zip(batch_logits.iter())
                    .map(|(&a, &b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                let cos_vs_cpu = cosine_sim(&cpu_logits, &batch_logits);
                assert!(
                    diff_vs_cpu < 5e-2,
                    "{label} ({expected_len} tok): multi-token Metal vs CPU max_logit_diff={diff_vs_cpu:.6e} >= 5e-2"
                );
                assert!(
                    cos_vs_cpu > 0.999,
                    "{label} ({expected_len} tok): multi-token Metal vs CPU cosine={cos_vs_cpu:.6} <= 0.999"
                );
                assert_eq!(
                    batch_argmax, cpu_argmax,
                    "{label} ({expected_len} tok): multi-token Metal argmax must match CPU"
                );

                let batch_gen = metal_eng.generate(prompt, &opts).expect("Metal generate");
                assert_eq!(
                    batch_gen.token_ids, single_tokens,
                    "{label} ({expected_len} tok): multi-token Metal greedy tokens must match single-token Metal"
                );
                assert_eq!(
                    batch_gen.token_ids, cpu_gen.token_ids,
                    "{label} ({expected_len} tok): multi-token Metal greedy tokens must match CPU"
                );
            }

            // 4. Verify prefix-cache save/restore after 24-token multi-chunk prefill across SWA wrap!
            metal_eng.reset_kv();
            let mut nop = |_: &str| true;
            let (t1, r1) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                &mut metal_eng,
                prompt_24,
                4,
                0.0,
                40,
                0.95,
                42,
                &mut nop,
            )
            .expect("Turn 1 24-tok multi-chunk prefill");
            assert_eq!(r1, 0);
            assert_eq!(t1.prompt_tokens, 24);

            let extended = "abcdefghijklmnopqrstuvwxyz";
            let (warm_t2, reuse_t2) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                &mut metal_eng,
                extended,
                6,
                0.0,
                40,
                0.95,
                42,
                &mut nop,
            )
            .expect("Warm Turn 2 after 24-tok SWA checkpoint restore");
            assert_eq!(
                reuse_t2, 24,
                "{label}: Turn 2 must restore all 24 prompt tokens from GPU SWA checkpoint"
            );

            metal_eng.reset_kv();
            let (cold_t2, cold_r2) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                &mut metal_eng,
                extended,
                6,
                0.0,
                40,
                0.95,
                42,
                &mut nop,
            )
            .expect("Cold Turn 2 reference");
            assert_eq!(cold_r2, 0);
            assert_eq!(
                warm_t2.token_ids, cold_t2.token_ids,
                "{label}: Warm Turn 2 after 24-tok SWA checkpoint restore must be bit-exact vs cold run"
            );
            assert_eq!(warm_t2.text, cold_t2.text);

            drop(metal_eng);
        }
    }

    #[test]
    fn gemma3_rope_cache_bits_and_stochastic_prefix_reuse_parity() {
        let raw = build_micro_gemma3_bytes();
        let mut engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(raw.clone()).expect("open micro gemma3"),
            64,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init CPU engine");
        let mut cold = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(raw).expect("open cold gemma3"),
            64,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init cold engine");

        // 1. Verify RopeTableCache bit-exactness across local + global bases after forward steps.
        let _ = engine
            .generate(
                "abcdefgh",
                &NativeGenOptions {
                    max_tokens: 4,
                    temperature: 0.7,
                    top_k: 4,
                    top_p: 0.9,
                    seed: 1337,
                    ..NativeGenOptions::default()
                },
            )
            .expect("stochastic generate");
        for pos in 0..8usize {
            let pos_f = pos as f64;
            if let Some((cos_l, sin_l)) = engine.rope_cache_local.get(pos) {
                for (i, &inv_f) in engine.inv_freq_local.iter().enumerate() {
                    let (s, c) = (pos_f * inv_f).sin_cos();
                    assert_eq!(cos_l[i].to_bits(), (c as f32).to_bits());
                    assert_eq!(sin_l[i].to_bits(), (s as f32).to_bits());
                }
            }
            if let Some((cos_g, sin_g)) = engine.rope_cache_global.get(pos) {
                for (i, &inv_f) in engine.inv_freq_global.iter().enumerate() {
                    let (s, c) = (pos_f * inv_f).sin_cos();
                    assert_eq!(cos_g[i].to_bits(), (c as f32).to_bits());
                    assert_eq!(sin_g[i].to_bits(), (s as f32).to_bits());
                }
            }
        }

        // 2. Verify SamplingScratch capacity stability + stochastic multi-turn parity vs cold.
        engine.reset_kv();
        let p1 = "<bos>abcd";
        let p2 = "<bos>abcdef";
        let opts = NativeGenOptions {
            max_tokens: 5,
            temperature: 0.8,
            top_k: 6,
            top_p: 0.9,
            seed: 99,
            ..NativeGenOptions::default()
        };
        let mut nop = |_: &str| true;
        let _ = engine
            .generate_streaming_with_prefix_reuse(p1, &opts, &mut nop)
            .expect("warm turn 1");
        let cap_after_t1 = engine.scratch.sampling.candidates.capacity();
        assert!(cap_after_t1 >= engine.config().vocab_size);
        let (warm_t2, reused) = engine
            .generate_streaming_with_prefix_reuse(p2, &opts, &mut nop)
            .expect("warm turn 2");
        assert!(reused > 0);
        assert_eq!(
            engine.scratch.sampling.candidates.capacity(),
            cap_after_t1,
            "SamplingScratch must never reallocate across decode turns"
        );
        let cold_t2 = cold.generate(p2, &opts).expect("cold turn 2");
        assert_eq!(warm_t2.token_ids, cold_t2.token_ids);
        assert_eq!(warm_t2.text, cold_t2.text);
    }

    #[test]
    fn gemma3_matvec_pool_multi_matrix_and_spin_park_stress() {
        use super::super::k_quants::row_byte_size;
        use super::super::quant_kernels::f32_to_f16;

        let isa = detect_cpu_isa();
        let in_cols = 640usize;
        let mut rng = SplitMix64::new(0x6E33_A300_7777);
        let x: Vec<f32> = (0..in_cols).map(|_| rng.next_f32() * 2.0 - 1.0).collect();
        let act_q8 = Q8_0Activation::quantize(&x).unwrap();

        let row_bytes = row_byte_size(GgmlType::Q8_0, in_cols).unwrap();
        let mut raw = Vec::new();
        let mut make_q8_mat = |rows: usize| -> MatrixRef {
            let start = raw.len();
            let total = rows * row_bytes;
            raw.resize(start + total, 0);
            for byte in &mut raw[start..start + total] {
                *byte = (rng.next_u64() & 0xff) as u8;
            }
            for b in 0..(rows * (in_cols / 32)) {
                let s = f32_to_f16((rng.next_f32() - 0.5) * 0.25).to_le_bytes();
                raw[start + b * 34] = s[0];
                raw[start + b * 34 + 1] = s[1];
            }
            MatrixRef {
                range: start..start + total,
                qtype: GgmlType::Q8_0,
                in_cols,
                out_rows: rows,
                row_bytes,
            }
        };

        // FunctionGemma-like Q/K/V shapes (1024 / 256 / 256) + large >1M-op argmax shape
        let m_q = make_q8_mat(1024);
        let m_k = make_q8_mat(256);
        let m_v = make_q8_mat(256);
        let m_big = make_q8_mat(2048);

        let mut ref_q = vec![0.0f32; 1024];
        let mut ref_k = vec![0.0f32; 256];
        let mut ref_v = vec![0.0f32; 256];
        let pool1 = MatvecPool::new(1, 1);
        pool1
            .matvec_prequant(&raw, &m_q, &x, &act_q8, &mut ref_q, isa)
            .unwrap();
        pool1
            .matvec_prequant(&raw, &m_k, &x, &act_q8, &mut ref_k, isa)
            .unwrap();
        pool1
            .matvec_prequant(&raw, &m_v, &x, &act_q8, &mut ref_v, isa)
            .unwrap();

        let pool4 = MatvecPool::new(2, 6);
        let mut q = vec![0.0f32; 1024];
        let mut k = vec![0.0f32; 256];
        let mut v = vec![0.0f32; 256];
        for iter in 0..80 {
            if iter == 40 {
                std::thread::sleep(std::time::Duration::from_millis(8));
            }
            pool4
                .matvec_triple_with_act(
                    &raw, &m_q, &mut q, &m_k, &mut k, &m_v, &mut v, &x, &act_q8, isa,
                )
                .unwrap();
            assert_eq!(q, ref_q);
            assert_eq!(k, ref_k);
            assert_eq!(v, ref_v);
        }
        pool4
            .matvec_pair_with_act(&raw, &m_q, &mut q, &m_k, &mut k, &x, &act_q8, isa)
            .unwrap();
        assert_eq!(q, ref_q);
        assert_eq!(k, ref_k);

        // Also test 2-tier heterogeneous all-core `matvec_argmax` (> 1M ops with 2 P-cores -> wakes all 6!).
        let mut ref_big = vec![0.0f32; 2048];
        pool1
            .matvec_prequant(&raw, &m_big, &x, &act_q8, &mut ref_big, isa)
            .unwrap();
        let expected_argmax = crate::engine::gguf_loader::greedy_argmax_f32(&ref_big);
        let mut act_mut = Q8_0Activation::quantize(&x).unwrap();
        let got_argmax = pool4
            .matvec_argmax(&raw, &m_big, &x, &mut act_mut, isa, None)
            .unwrap()
            .expect("finite matvec_argmax must return Some");
        assert_eq!(got_argmax, expected_argmax);
    }

    #[test]
    fn vulkan_compressed_kv_precision_geometry_and_ratios() {
        let hd = 256usize;
        let f16_bytes = Gemma3VulkanKvPrecision::F16.kv_pair_head_bytes(hd);
        let gsq_bytes = Gemma3VulkanKvPrecision::GsqQ4_0.kv_pair_head_bytes(hd);
        let q4_bytes = Gemma3VulkanKvPrecision::RotatedQ4_0.kv_pair_head_bytes(hd);
        let tq_bytes = Gemma3VulkanKvPrecision::TurboQuantK4V2.kv_pair_head_bytes(hd);
        let q2_bytes = Gemma3VulkanKvPrecision::RotatedQ2_0.kv_pair_head_bytes(hd);
        assert_eq!(f16_bytes, 1024);
        assert_eq!(gsq_bytes, 384); // 2.67x vs F16
        assert_eq!(q4_bytes, 320); // 3.20x vs F16
        assert_eq!(tq_bytes, 256); // 4.00x vs F16
        assert_eq!(q2_bytes, 192); // 5.33x vs F16
        assert_eq!(
            Gemma3VulkanKvPrecision::from_kv_precision(KvPrecision::GsqQ4_0, hd).shader_mode(),
            1
        );
        assert_eq!(
            Gemma3VulkanKvPrecision::from_kv_precision(KvPrecision::RotatedQ4_0, hd).shader_mode(),
            2
        );
        assert_eq!(
            Gemma3VulkanKvPrecision::from_kv_precision(KvPrecision::TurboQuantK3V2, hd)
                .shader_mode(),
            3
        );
        assert_eq!(
            Gemma3VulkanKvPrecision::from_kv_precision(KvPrecision::RotatedQ2_0, hd).shader_mode(),
            4
        );
        // Non-multiple-of-32 head_dim gracefully falls back to F16.
        assert_eq!(
            Gemma3VulkanKvPrecision::from_kv_precision(KvPrecision::RotatedQ4_0, 48),
            Gemma3VulkanKvPrecision::F16
        );
    }

    #[test]
    fn opencl_compressed_kv_geometry_and_live_single_queue_parity_if_present() {
        let hd = 256usize;
        assert_eq!(Gemma3OpenClKvPrecision::F16.kv_pair_head_bytes(hd), 1024);
        assert_eq!(Gemma3OpenClKvPrecision::GsqQ4_0.kv_pair_head_bytes(hd), 384);
        assert_eq!(
            Gemma3OpenClKvPrecision::RotatedQ4_0.kv_pair_head_bytes(hd),
            320
        );
        assert_eq!(
            Gemma3OpenClKvPrecision::TurboQuantK4V2.kv_pair_head_bytes(hd),
            256
        );
        assert_eq!(
            Gemma3OpenClKvPrecision::TurboQuantK3V2.kv_pair_head_bytes(hd),
            256
        );
        assert_eq!(
            Gemma3OpenClKvPrecision::RotatedQ2_0.kv_pair_head_bytes(hd),
            192
        );
        assert_eq!(Gemma3OpenClKvPrecision::TurboQuantK3V2.shader_mode(), 5);

        // If the host exposes OpenCL (e.g. macOS Apple Silicon or Android Adreno/Mali/PowerVR),
        // verify full-network micro-Gemma3 OpenCL Single-Queue end-to-end parity across F16,
        // GsqQ4_0, RotatedQ4_0, and TurboQuantK3V2!
        if let OpenClProbeStatus::Available { .. } = OpenClComputeBackend::probe() {
            let bytes = build_micro_gemma3_bytes();
            for prec in [
                KvPrecision::F16,
                KvPrecision::GsqQ4_0,
                KvPrecision::RotatedQ4_0,
                KvPrecision::TurboQuantK3V2,
            ] {
                let gguf_cpu = GgufModelFile::from_bytes(bytes.clone()).unwrap();
                let mut cpu = NativeGemma3Engine::from_gguf_with_kv_and_device_with_provenance(
                    gguf_cpu,
                    32,
                    Some(KvPrecision::F16),
                    ComputeDevicePreference::Cpu,
                    0,
                    false,
                    true,
                )
                .unwrap();
                let gguf_cl = GgufModelFile::from_bytes(bytes.clone()).unwrap();
                let Ok(mut cl) = NativeGemma3Engine::from_gguf_with_kv_and_device_with_provenance(
                    gguf_cl,
                    32,
                    Some(prec),
                    ComputeDevicePreference::OpenCl,
                    0,
                    false,
                    true,
                ) else {
                    continue;
                };
                assert!(cl.uses_opencl_single_queue());
                assert_eq!(cl.compute_backend(), ComputeBackendKind::OpenCl);
                let mut c_logits = Vec::new();
                let mut g_logits = Vec::new();
                for (pos, tok) in [1u32, 5, 9, 12].into_iter().enumerate() {
                    c_logits = cpu.forward_logits(tok, pos).unwrap().to_vec();
                    g_logits = cl.forward_logits(tok, pos).unwrap().to_vec();
                }
                let (mut dot, mut na, mut nb) = (0.0f64, 0.0f64, 0.0f64);
                for (&a, &b) in c_logits.iter().zip(g_logits.iter()) {
                    dot += f64::from(a) * f64::from(b);
                    na += f64::from(a) * f64::from(a);
                    nb += f64::from(b) * f64::from(b);
                }
                let cos = dot / (na * nb).sqrt().max(1e-12);
                assert!(
                    cos >= 0.96,
                    "micro-Gemma3 OpenCL Single-Queue ({prec:?}) 4-step cosine {cos:.5} < 0.96"
                );
            }
        }
    }

    #[test]
    fn gemma3_constructors_reject_zero_requested_max_context() {
        let bytes = build_micro_gemma3_bytes();
        let gguf = GgufModelFile::from_bytes(bytes.clone()).unwrap();
        assert!(
            Gemma3Config::from_gguf(&gguf, 0).is_err(),
            "Gemma3Config::from_gguf must reject requested_max_context == 0"
        );
        for kv in [Some(KvPrecision::Q8_0), None] {
            let g = GgufModelFile::from_bytes(bytes.clone()).unwrap();
            assert!(
                NativeGemma3Engine::from_gguf_with_kv(g, 0, kv).is_err(),
                "NativeGemma3Engine::from_gguf_with_kv must reject max_context == 0 (kv={kv:?})"
            );
        }
    }

    #[test]
    fn gemma3_grammar_masked_streaming_retains_and_reuses_swa_kv_prefix_cache() {
        let raw = build_micro_functiongemma_bytes_for_test();
        let mut engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(raw.clone()).expect("open micro functiongemma"),
            512,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init warm engine");
        let mut cold = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(raw).expect("open cold functiongemma"),
            512,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init cold engine");

        let vocab = engine
            .functiongemma_grammar_vocab()
            .expect("FunctionGemma grammar vocab must resolve");
        let tools = serde_json::json!([{
            "type": "function",
            "function": {
                "name": "ping",
                "description": "Ping endpoint",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": {"type": "string"}
                    },
                    "required": ["query"]
                }
            }
        }]);

        let shared_prefix = "<bos><start_of_turn>developer\n<start_function_declaration>declaration:ping{description:<escape>Ping<escape>,parameters:{properties:{query:{type:<escape>STRING<escape>}},required:[<escape>query<escape>],type:<escape>OBJECT<escape>}}<end_function_declaration><end_of_turn>\n";
        let turn1 = format!(
            "{shared_prefix}<start_of_turn>user\nalpha<end_of_turn>\n<start_of_turn>model\n"
        );

        let mut mask1 = FunctionGemmaCallGrammarMask::from_tools_json(
            Arc::clone(&vocab),
            Some(&tools),
            crate::engine::native_server::NativeToolChoice::Required,
        );
        let mut streamed1 = String::new();
        let (res1, reused1) = NativeCausalModel::generate_streaming_with_grammar_mask(
            &mut engine,
            &turn1,
            24,
            0.0,
            1,
            1.0,
            7,
            true,
            &mut mask1,
            &mut |piece| {
                streamed1.push_str(piece);
                true
            },
        )
        .expect("grammar mask supported")
        .expect("turn 1 succeeded");
        assert_eq!(reused1, 0);
        assert!(engine.cached_prefix_len() > shared_prefix.len() / 8);
        assert!(
            res1.text.contains("<start_function_call>") || res1.text.contains("call:ping"),
            "expected FunctionGemma wire token emission in `{}`",
            res1.text
        );
        assert_eq!(streamed1, res1.text);

        // Turn 2 continues the multi-turn conversation after Turn 1 wrapped past SWA window (8),
        // exercising SWA-checkpointed KV prefix restoration + grammar-masked streaming.
        let turn2 = format!(
            "{turn1}{}<end_of_turn>\n<start_of_turn>user\nbeta<end_of_turn>\n<start_of_turn>model\n",
            res1.text
        );
        let mut mask2 = FunctionGemmaCallGrammarMask::from_tools_json(
            Arc::clone(&vocab),
            Some(&tools),
            crate::engine::native_server::NativeToolChoice::Required,
        );
        let mut streamed2 = String::new();
        let (warm2, reused2) = NativeCausalModel::generate_streaming_with_grammar_mask(
            &mut engine,
            &turn2,
            24,
            0.0,
            1,
            1.0,
            7,
            true,
            &mut mask2,
            &mut |piece| {
                streamed2.push_str(piece);
                true
            },
        )
        .expect("grammar mask supported")
        .expect("turn 2 succeeded");
        assert!(
            reused2 > 8,
            "expected SWA-checkpointed prefix reuse > 8, got {reused2}"
        );
        assert_eq!(streamed2, warm2.text);

        // Compare against cold turn 2 with identical grammar mask state.
        let mut mask2_cold = FunctionGemmaCallGrammarMask::from_tools_json(
            vocab,
            Some(&tools),
            crate::engine::native_server::NativeToolChoice::Required,
        );
        let (cold2, reused_cold) = NativeCausalModel::generate_streaming_with_grammar_mask(
            &mut cold,
            &turn2,
            24,
            0.0,
            1,
            1.0,
            7,
            false,
            &mut mask2_cold,
            &mut |_| true,
        )
        .expect("grammar mask supported")
        .expect("cold turn 2 succeeded");
        assert_eq!(reused_cold, 0);
        assert_eq!(warm2.token_ids, cold2.token_ids);
        assert_eq!(warm2.text, cold2.text);
    }

    #[test]
    fn gemma3_missing_or_zero_context_length_stays_unmeasured() {
        for ctx in [None, Some(0)] {
            let bytes = build_micro_functiongemma_bytes_with_ctx(ctx);
            let gguf = GgufModelFile::from_bytes(bytes).expect("open micro gemma3");
            let cfg = Gemma3Config::from_gguf(&gguf, 64).expect("parse Gemma3Config");
            assert_eq!(cfg.context_length_train, None);
            assert_eq!(cfg.max_context, 64);

            let engine =
                NativeGemma3Engine::from_gguf_with_kv_opts(gguf, 64, Some(KvPrecision::Q8_0), true)
                    .expect("explicit ctx allowed when GGUF context_length unmeasured");
            assert_eq!(engine.config().context_length_train, None);
            assert_eq!(engine.max_context(), 64);
            assert_eq!(NativeCausalModel::measured_max_context(&engine), None);
        }

        let measured_gguf =
            GgufModelFile::from_bytes(build_micro_functiongemma_bytes_with_ctx(Some(512)))
                .expect("open measured micro gemma3");
        let measured_engine =
            NativeGemma3Engine::from_gguf_with_kv(measured_gguf, 64, Some(KvPrecision::Q8_0))
                .expect("load measured micro gemma3");
        assert_eq!(measured_engine.config().context_length_train, Some(512));
        assert_eq!(
            NativeCausalModel::measured_max_context(&measured_engine),
            Some(64)
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn tier5_gap9_metal_swa_multi_checkpoint_eviction_and_grammar_streaming() {
        let raw = build_micro_functiongemma_bytes_with_ctx(Some(2048));
        let mut metal_eng = NativeGemma3Engine::from_gguf_with_kv_and_device_inner(
            GgufModelFile::from_bytes(raw.clone()).expect("open metal micro functiongemma"),
            1024,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Metal,
            0,
            true,
        )
        .expect("init Metal FunctionGemma engine");
        assert!(metal_eng.uses_metal_single_cb());

        let mut cold_metal = NativeGemma3Engine::from_gguf_with_kv_and_device_inner(
            GgufModelFile::from_bytes(raw).expect("open cold metal micro functiongemma"),
            1024,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Metal,
            0,
            true,
        )
        .expect("init cold Metal FunctionGemma engine");

        let vocab = metal_eng
            .functiongemma_grammar_vocab()
            .expect("FunctionGemma grammar vocab");
        let tools = serde_json::json!([{
            "type": "function",
            "function": {
                "name": "ping",
                "description": "Ping endpoint",
                "parameters": {
                    "type": "object",
                    "properties": { "query": {"type": "string"} },
                    "required": ["query"]
                }
            }
        }]);

        let shared_prefix = "<bos><start_of_turn>developer\n<start_function_declaration>declaration:ping{description:<escape>Ping<escape>,parameters:{properties:{query:{type:<escape>STRING<escape>}},required:[<escape>query<escape>],type:<escape>OBJECT<escape>}}<end_function_declaration><end_of_turn>\n";
        let turn1 = format!(
            "{shared_prefix}<start_of_turn>user\nalpha<end_of_turn>\n<start_of_turn>model\n"
        );
        let mut mask1 = FunctionGemmaCallGrammarMask::from_tools_json(
            Arc::clone(&vocab),
            Some(&tools),
            crate::engine::native_server::NativeToolChoice::Required,
        );
        let mut streamed1 = String::new();
        let (res1, reused1) = NativeCausalModel::generate_streaming_with_grammar_mask(
            &mut metal_eng,
            &turn1,
            24,
            0.0,
            1,
            1.0,
            7,
            true,
            &mut mask1,
            &mut |piece| {
                streamed1.push_str(piece);
                true
            },
        )
        .expect("grammar mask supported")
        .expect("Metal turn 1 succeeded");
        assert_eq!(reused1, 0);
        assert_eq!(streamed1, res1.text);
        assert!(
            metal_eng.cached_prefix_checkpoints.len() >= 2,
            "expected system boundary + post-prefill checkpoint"
        );
        let idx0_len = metal_eng.cached_prefix_checkpoints[0].seq_len();

        // Advance through 5 more sequential turns (6 total turns > MAX_GEMMA3_PREFIX_CHECKPOINTS = 4)
        // to trigger eviction of intermediate checkpoints while retaining index 0.
        let mut convo = format!("{turn1}{}<end_of_turn>\n", res1.text);
        let mut last_reused = 0usize;
        for step in ["beta", "gamma", "delta", "epsilon", "zeta"] {
            convo.push_str(&format!(
                "<start_of_turn>user\n{step}<end_of_turn>\n<start_of_turn>model\n"
            ));
            let mut mask = FunctionGemmaCallGrammarMask::from_tools_json(
                Arc::clone(&vocab),
                Some(&tools),
                crate::engine::native_server::NativeToolChoice::Required,
            );
            let mut streamed = String::new();
            let (res, reused) = NativeCausalModel::generate_streaming_with_grammar_mask(
                &mut metal_eng,
                &convo,
                16,
                0.0,
                1,
                1.0,
                7,
                true,
                &mut mask,
                &mut |piece| {
                    streamed.push_str(piece);
                    true
                },
            )
            .expect("grammar mask supported")
            .expect("Metal sequential turn succeeded");
            assert_eq!(streamed, res.text);
            last_reused = reused;
            convo.push_str(&format!("{}<end_of_turn>\n", res.text));
        }
        assert!(
            last_reused > 8,
            "expected positive SWA reuse: {last_reused}"
        );
        assert_eq!(
            metal_eng.cached_prefix_checkpoints.len(),
            4,
            "checkpoint ring must cap at MAX_GEMMA3_PREFIX_CHECKPOINTS (4)"
        );
        assert_eq!(
            metal_eng.cached_prefix_checkpoints[0].seq_len(),
            idx0_len,
            "index-0 shared system+tools checkpoint must be retained across eviction"
        );

        // Now branch back to a fresh user turn sharing only the index-0 developer/system prefix
        // and verify bit-exact parity against cold Metal execution.
        let branched = format!(
            "{shared_prefix}<start_of_turn>user\nfresh_branch<end_of_turn>\n<start_of_turn>model\n"
        );
        let mut branch_mask = FunctionGemmaCallGrammarMask::from_tools_json(
            Arc::clone(&vocab),
            Some(&tools),
            crate::engine::native_server::NativeToolChoice::Required,
        );
        let (warm_branch, branch_reused) = NativeCausalModel::generate_streaming_with_grammar_mask(
            &mut metal_eng,
            &branched,
            16,
            0.0,
            1,
            1.0,
            7,
            true,
            &mut branch_mask,
            &mut |_| true,
        )
        .expect("grammar mask supported")
        .expect("Metal branched turn succeeded");
        assert_eq!(
            branch_reused, idx0_len,
            "branched turn must restore exact index-0 checkpoint len {idx0_len}"
        );

        let mut cold_mask = FunctionGemmaCallGrammarMask::from_tools_json(
            vocab,
            Some(&tools),
            crate::engine::native_server::NativeToolChoice::Required,
        );
        let (cold_branch, cold_reused) = NativeCausalModel::generate_streaming_with_grammar_mask(
            &mut cold_metal,
            &branched,
            16,
            0.0,
            1,
            1.0,
            7,
            false,
            &mut cold_mask,
            &mut |_| true,
        )
        .expect("grammar mask supported")
        .expect("Cold Metal branched turn succeeded");
        assert_eq!(cold_reused, 0);
        assert_eq!(warm_branch.token_ids, cold_branch.token_ids);
        assert_eq!(warm_branch.text, cold_branch.text);
    }

    #[test]
    fn gemma3_cancels_after_first_prefill_batch_and_leaves_kv_consistent() {
        let raw = build_micro_gemma3_bytes();
        let gguf = GgufModelFile::from_bytes(raw).expect("parse micro gemma3 gguf");
        let mut engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            gguf,
            128,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init CPU micro-Gemma3");

        assert!(NativeCausalModel::supports_native_prefill_cancellation(
            &engine
        ));

        let mut noop = |_s: &str| true;
        let _ = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "abcde",
            1,
            0.0,
            1,
            1.0,
            42,
            &mut noop,
        )
        .expect("seed prefix cache");
        assert!(engine.cached_prefix_len() > 0);

        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_for_hook = Arc::clone(&cancel);
        let observed_batches = Arc::new(AtomicUsize::new(0));
        let observed_for_hook = Arc::clone(&observed_batches);
        engine.on_prefill_batch_complete = Some(Box::new(move |batch_idx| {
            observed_for_hook.fetch_add(1, Ordering::SeqCst);
            if batch_idx == 1 {
                cancel_for_hook.store(true, Ordering::SeqCst);
            }
        }));

        let long_prompt = format!("abcde{}", "fghijklmnopq".repeat(3));
        let uncached_tokens = engine
            .tokenizer()
            .encode(&long_prompt)
            .len()
            .saturating_sub(engine.cached_prefix_len());
        assert!(
            uncached_tokens > 2 * CPU_PREFILL_BATCH_SIZE,
            "expected > 2 prefill batches, got {uncached_tokens} uncached tokens"
        );

        let err = NativeCausalModel::generate_streaming_cancellable(
            &mut engine,
            &long_prompt,
            4,
            0.0,
            1,
            1.0,
            42,
            true,
            &cancel,
            None,
            &mut noop,
        )
        .expect_err("mid-prefill cancellation after batch 1 must abort");
        assert!(
            matches!(
                err.downcast_ref::<crate::engine::native_server::NativeInferenceError>(),
                Some(crate::engine::native_server::NativeInferenceError::Cancelled(msg))
                    if msg == "request cancelled during prompt prefill"
            ),
            "unexpected error: {err:?}"
        );
        assert!(cancel.load(Ordering::SeqCst));
        assert_eq!(observed_batches.load(Ordering::SeqCst), 1);
        assert_eq!(engine.last_prefill_batches_executed, 1);
        assert_eq!(engine.cached_prefix_len(), 0);
        assert_eq!(engine.kv_stats().seq_len, 0);

        engine.on_prefill_batch_complete = None;
        let opts = NativeGenOptions {
            max_tokens: 3,
            temperature: 0.0,
            ..NativeGenOptions::default()
        };
        let recovered = engine
            .generate("abcdefgh", &opts)
            .expect("subsequent generation after mid-prefill cancellation must succeed");
        assert!(!recovered.token_ids.is_empty());

        // Single-batch (<= 16 tokens) / final-batch cancellation right after the last prefill batch
        // MUST also return Err(Cancelled), emit zero decode pieces, and reset KV/prefix state.
        let single_cancel = Arc::new(AtomicBool::new(false));
        let single_cancel_hook = Arc::clone(&single_cancel);
        let single_batches = Arc::new(AtomicUsize::new(0));
        let single_batches_hook = Arc::clone(&single_batches);
        engine.on_prefill_batch_complete = Some(Box::new(move |_batch_idx| {
            single_batches_hook.fetch_add(1, Ordering::SeqCst);
            single_cancel_hook.store(true, Ordering::SeqCst);
        }));
        let short_prompt = "abcdefghijkl";
        assert!(
            engine.tokenizer().encode(short_prompt).len() <= CPU_PREFILL_BATCH_SIZE,
            "expected single-batch prompt"
        );
        let mut emitted_pieces = 0usize;
        let mut count_piece = |_s: &str| {
            emitted_pieces += 1;
            true
        };
        let single_err = NativeCausalModel::generate_streaming_cancellable(
            &mut engine,
            short_prompt,
            4,
            0.0,
            1,
            1.0,
            42,
            true,
            &single_cancel,
            None,
            &mut count_piece,
        )
        .expect_err("single/final-batch prefill cancellation must return Err(Cancelled)");
        assert!(
            matches!(
                single_err.downcast_ref::<crate::engine::native_server::NativeInferenceError>(),
                Some(crate::engine::native_server::NativeInferenceError::Cancelled(msg))
                    if msg == "request cancelled during prompt prefill"
            ),
            "unexpected single-batch cancel error: {single_err:?}"
        );
        assert_eq!(single_batches.load(Ordering::SeqCst), 1);
        assert_eq!(
            emitted_pieces, 0,
            "must not enter decode after final-batch prefill cancel"
        );
        assert_eq!(engine.cached_prefix_len(), 0);
        assert_eq!(engine.kv_stats().seq_len, 0);
        engine.on_prefill_batch_complete = None;
    }

    #[test]
    fn gemma3_shortlist_greedy_temp_zero_enforces_functiongemma_grammar_mask() {
        let raw = build_micro_functiongemma_bytes_for_test();
        let mut engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(raw).expect("open micro functiongemma"),
            512,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init micro functiongemma");
        let vocab_len = engine.tokenizer().vocab_size() as u32;
        engine.set_router_vocab_shortlist((0..vocab_len).collect());

        let vocab = engine
            .functiongemma_grammar_vocab()
            .expect("FunctionGemma grammar vocab must resolve");
        let prompt =
            "<bos><start_of_turn>user\nselect chip<end_of_turn>\n<start_of_turn>model\n<start_function_call>call:ping{query:<escape>";

        for expected_chip in ["ping", "query"] {
            let mut mask = FunctionGemmaCallGrammarMask::new_fast_chip(
                Arc::clone(&vocab),
                vec![expected_chip.to_string()],
                2,
            );
            let cancel = AtomicBool::new(false);
            let mut streamed = String::new();
            let (res, _) = NativeCausalModel::generate_streaming_cancellable(
                &mut engine,
                prompt,
                2,
                0.0,
                1,
                1.0,
                7,
                false,
                &cancel,
                Some(&mut mask),
                &mut |piece| {
                    streamed.push_str(piece);
                    true
                },
            )
            .expect("shortlisted temp=0 grammar-masked generation must succeed");
            assert!(
                mask.stats().total_steps > 0,
                "logit_mask must not be bypassed by greedy_argmax_only at temperature=0.0"
            );
            assert!(mask.mask_error().is_none());
            assert_eq!(mask.selected_fast_chip(), Some(expected_chip));
            assert_eq!(res.text, expected_chip);
            assert_eq!(streamed, expected_chip);
        }

        // Verify `GrammarMaskFailed` resets retained KV cache on direct `NativeCausalModel` calls.
        let mut noop = |_s: &str| true;
        let _ = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            prompt,
            1,
            0.0,
            1,
            1.0,
            7,
            &mut noop,
        )
        .expect("seed gemma3 KV prefix");
        assert!(engine.cached_prefix_len() > 0);
        let mut broken_mask =
            FunctionGemmaCallGrammarMask::new_fast_chip(Arc::clone(&vocab), Vec::new(), 2);
        let _ = broken_mask.advance_bytes(b"\xff");
        let cancel = AtomicBool::new(false);
        let mask_err = NativeCausalModel::generate_streaming_cancellable(
            &mut engine,
            prompt,
            2,
            0.0,
            1,
            1.0,
            7,
            true,
            &cancel,
            Some(&mut broken_mask),
            &mut noop,
        )
        .expect_err("faulted grammar mask must fail closed");
        assert!(matches!(
            mask_err.downcast_ref::<super::super::native_server::NativeInferenceError>(),
            Some(super::super::native_server::NativeInferenceError::GrammarMaskFailed(_))
        ));
        assert_eq!(engine.cached_prefix_len(), 0);
        assert_eq!(engine.kv_stats().seq_len, 0);
    }

    #[test]
    fn a_p2_2_gemma3_fused_greedy_argmax_halts_on_all_nan_and_all_neg_inf_logits() {
        let isa = detect_cpu_isa();
        let cols = 512usize;
        let rows = 2048usize; // >1M ops -> exercises multi-threaded worker reduction as well as 1-thread
        let f32_row_bytes = super::super::k_quants::row_byte_size(GgmlType::F32, cols).unwrap();
        let m_f32 = MatrixRef {
            range: 0..(rows * f32_row_bytes),
            in_cols: cols,
            out_rows: rows,
            qtype: GgmlType::F32,
            row_bytes: f32_row_bytes,
        };
        let pool1 = MatvecPool::new(1, 1);
        let pool4 = MatvecPool::new(2, 4);
        let shortlist: Vec<u32> = (0..128u32).collect();

        let mut unit_x = vec![0.0f32; cols];
        unit_x[0] = 1.0;
        let mut act = Q8_0Activation::new();

        for bad_logit in [f32::NAN, f32::NEG_INFINITY] {
            let mut raw = vec![0u8; rows * f32_row_bytes];
            for r in 0..rows {
                let off = r * f32_row_bytes;
                raw[off..off + 4].copy_from_slice(&bad_logit.to_le_bytes());
            }
            for pool in [&pool1, &pool4] {
                assert_eq!(
                    pool.matvec_argmax(&raw, &m_f32, &unit_x, &mut act, isa, None)
                        .unwrap(),
                    None,
                    "contiguous matvec_argmax must return None on all-{bad_logit} logits"
                );
                assert_eq!(
                    pool.matvec_argmax(
                        &raw,
                        &m_f32,
                        &unit_x,
                        &mut act,
                        isa,
                        Some(shortlist.as_slice()),
                    )
                    .unwrap(),
                    None,
                    "shortlisted matvec_argmax must return None on all-{bad_logit} logits"
                );
            }
        }

        // End-to-end NativeGemma3Engine fused greedy path (enabled via shortlist at temp=0.0):
        // corrupting output_norm with NaN produces all-NaN normed activations -> fused greedy
        // argmax observes zero finite logits -> generation halts immediately with typed
        // `NonFiniteLogitsError` and emits ZERO tokens (never streaming token 0 up to max_tokens).
        let raw_model = build_micro_functiongemma_bytes_for_test();
        let mut engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(raw_model).expect("open micro gemma3"),
            256,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init micro gemma3");
        let vocab_len = engine.tokenizer().vocab_size() as u32;
        engine.set_router_vocab_shortlist((0..vocab_len).collect());
        engine.output_norm.fill(f32::NAN);

        let opts = NativeGenOptions {
            max_tokens: 16,
            temperature: 0.0,
            top_k: 1,
            top_p: 1.0,
            seed: 42,
            include_special_tokens: true,
            stop_token_ids: Vec::new(),
        };
        let mut streamed_pieces = Vec::new();
        let halt_err = engine
            .generate_streaming("hello", &opts, |piece| {
                streamed_pieces.push(piece.to_string());
                true
            })
            .expect_err(
                "all-NaN fused greedy logits must fail closed instead of streaming token 0",
            );
        let non_finite = halt_err
            .downcast_ref::<super::super::gguf_loader::NonFiniteLogitsError>()
            .expect("must return typed NonFiniteLogitsError");
        assert_eq!(non_finite.vocab_size, engine.config.vocab_size);
        assert!(
            streamed_pieces.is_empty(),
            "must emit zero tokens on all-non-finite logits, got: {streamed_pieces:?}"
        );
        assert_eq!(engine.cached_prefix_len(), 0);
        assert_eq!(engine.kv_stats().seq_len, 0);

        // Also verify `sample_active_logits_with_mask` directly when `scratch.logits` is all-NEG_INFINITY
        // and when `last_greedy_argmax` is `Some(FusedGreedyOutcome::AllNonFinite)`.
        let mut rng = SplitMix64::new(7);
        let mut no_mask: Option<GemmaLogitMaskFn<'_>> = None;
        engine.last_greedy_argmax = Some(FusedGreedyOutcome::AllNonFinite);
        let fused_err = engine
            .sample_active_logits_with_mask(&opts, &mut rng, &mut no_mask, None)
            .expect_err("FusedGreedyOutcome::AllNonFinite must error");
        assert!(fused_err
            .downcast_ref::<super::super::gguf_loader::NonFiniteLogitsError>()
            .is_some());

        engine.scratch.logits.fill(f32::NEG_INFINITY);
        let dense_neg_inf_err = engine
            .sample_active_logits_with_mask(&opts, &mut rng, &mut no_mask, None)
            .expect_err("all-NEG_INFINITY scratch logits must error");
        assert!(dense_neg_inf_err
            .downcast_ref::<super::super::gguf_loader::NonFiniteLogitsError>()
            .is_some());

        // Mid-stream non-finite logits with an active logit_mask on step 1 must also fail closed
        // with NonFiniteLogitsError + "decode step 1" (never returning Ok(NON_FINITE_LOGITS_HALT_ID)).
        let fresh_raw = build_micro_functiongemma_bytes_for_test();
        let mut healthy = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(fresh_raw).expect("open fresh micro gemma3"),
            256,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init fresh micro gemma3");
        let mut inject_step1_nan = |logits: &mut [f32], prev: Option<u32>| {
            if prev.is_some() {
                logits.fill(f32::NAN);
            }
        };
        let mid_err = healthy
            .generate_streaming_inner_cancellable(
                "hello",
                &opts,
                |_p| true,
                true,
                Some(&mut inject_step1_nan),
                None,
            )
            .expect_err("mid-stream masked non-finite logits must error in Gemma 3");
        assert!(mid_err.to_string().contains("decode step 1"), "{mid_err}");
        assert!(mid_err
            .downcast_ref::<super::super::gguf_loader::NonFiniteLogitsError>()
            .is_some());
        assert_eq!(healthy.cached_prefix_len(), 0);
    }

    #[test]
    fn gemma3_auto_and_default_loaders_resolve_comfortable_fit_to_gsq_q4_0() {
        let raw_model = build_micro_functiongemma_bytes_for_test();

        // 1. Auto (`None`) KV resolution on a comfortable host must select `GsqQ4_0` (never `Q8_0`).
        let auto_engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(raw_model.clone()).expect("open micro gemma3"),
            256,
            None,
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init micro gemma3 with Auto KV");
        assert_eq!(
            auto_engine.kv_stats().precision,
            KvPrecision::GsqQ4_0,
            "Gemma3 Auto KV on a comfortable fit must resolve to GsqQ4_0 (gsq_q4_0), not Q8_0"
        );

        // 2. Default `from_gguf` helper must also default to `GsqQ4_0`.
        let default_engine = NativeGemma3Engine::from_gguf(
            GgufModelFile::from_bytes(raw_model.clone()).expect("open micro gemma3"),
            256,
        )
        .expect("init micro gemma3 with default KV");
        assert_eq!(
            default_engine.kv_stats().precision,
            KvPrecision::GsqQ4_0,
            "NativeGemma3Engine::from_gguf must default to GsqQ4_0"
        );

        // 3. Explicit `Some(KvPrecision::Q8_0)` override must still be respected when requested.
        let explicit_q8 = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(raw_model.clone()).expect("open micro gemma3"),
            256,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init micro gemma3 with explicit Q8_0 KV");
        assert_eq!(explicit_q8.kv_stats().precision, KvPrecision::Q8_0);

        // 4. Explicit `load(path, 32768)` and `from_gguf(gguf, 32768)` MUST fail closed (Err)
        //    instead of silently shrinking `max_context` when training ctx or RAM budget misses.
        let from_err = NativeGemma3Engine::from_gguf(
            GgufModelFile::from_bytes(raw_model.clone()).expect("open micro gemma3"),
            32_768,
        )
        .err()
        .expect("from_gguf must reject oversized context instead of silently shrinking");
        let from_msg = format!("{from_err:#}");
        assert!(
            from_msg.contains("exceeds model GGUF training context")
                || from_msg.contains("exceeds safe host RAM budget"),
            "unexpected error for oversized from_gguf context: {from_msg}"
        );

        let tmp = tempfile::NamedTempFile::new().expect("create temp gguf");
        std::fs::write(tmp.path(), &raw_model).expect("write temp gguf");
        let load_err = NativeGemma3Engine::load(tmp.path(), 32_768)
            .err()
            .expect("load(path, 32768) must fail closed instead of silently shrinking");
        let load_msg = format!("{load_err:#}");
        assert!(
            load_msg.contains("exceeds model GGUF training context")
                || load_msg.contains("exceeds safe host RAM budget"),
            "unexpected error for oversized load context: {load_msg}"
        );

        // 5. Tight-RAM explicit 32768 context under `context_explicit = true` (used by `load`)
        //    must fail closed with a RAM budget error rather than shrinking and returning Ok.
        let tight_hw = crate::engine::hardware_probe::HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"CPU","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":1024,"ram_available_mb":16,"ram_available_measured":true,"gpus":[]}"#,
        )
        .expect("parse tight HardwareProfile");
        let specs = vec![KvLayerSpec::full_attention(0, 1, 256); 6];
        let ram_err = resolve_explicit_kv_context_with_provenance(
            &tight_hw,
            KvPrecision::GsqQ4_0,
            200 * 1024 * 1024,
            true,
            &specs,
            32_768,
            true,
        )
        .expect_err("explicit 32768 ctx on tight RAM must fail closed");
        assert!(
            format!("{ram_err:#}").contains("exceeds safe host RAM budget")
                || format!("{ram_err:#}").contains("insufficient RAM"),
            "unexpected tight-RAM error: {ram_err:#}"
        );
    }

    #[test]
    fn functiongemma_parallel_back_to_back_tool_calls_do_not_stop_at_first_end_function_call() {
        // Even if a converted GGUF erroneously placed `<end_function_call>` (id 5) as `eot_token_id`,
        // `NativeGemma3Engine` and `FunctionGemmaGrammarVocab` MUST NOT halt at `<end_function_call>`
        // — generation must continue across back-to-back tool calls until `<end_of_turn>`!
        let raw_model = build_micro_functiongemma_bytes_with_ctx_and_eot(Some(512), Some(5));
        let mut engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(raw_model).expect("open micro functiongemma"),
            256,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init micro functiongemma");

        let find_id = |tok_str: &str| -> u32 {
            engine
                .tokenizer()
                .tokens
                .iter()
                .position(|s| s == tok_str)
                .unwrap_or_else(|| panic!("missing token `{tok_str}` in micro FunctionGemma"))
                as u32
        };

        let start_call = find_id("<start_function_call>");
        let end_call = find_id("<end_function_call>");
        let esc = find_id("<escape>");
        let eot = find_id("<end_of_turn>");
        let call_pfx = find_id("call:");
        let ping = find_id("ping");
        let query = find_id("query");
        let lbrace = find_id("{");
        let rbrace = find_id("}");
        let colon = find_id(":");
        let tok_a = find_id("a");
        let tok_b = find_id("b");
        assert!(
            engine.tokenizer().is_eog(end_call),
            "synthetic GGUF override placed <end_function_call> in tokenizer.eog_ids()"
        );

        let scripted = [
            // Call 1
            start_call, call_pfx, ping, lbrace, query, colon, esc, tok_a, esc, rbrace, end_call,
            // Call 2 immediately back-to-back in the same turn
            start_call, call_pfx, ping, lbrace, query, colon, esc, tok_b, esc, rbrace, end_call,
            // Turn terminator
            eot,
        ];

        let vocab = engine
            .functiongemma_grammar_vocab()
            .expect("FunctionGemma grammar vocab");
        assert!(
            !vocab.eog_ids().contains(&end_call),
            "<end_function_call> must never be classified as EOG in FunctionGemmaGrammarVocab"
        );
        let tools = serde_json::json!([{
            "type": "function",
            "function": {
                "name": "ping",
                "description": "Ping endpoint",
                "parameters": {
                    "type": "object",
                    "properties": {"query": {"type": "string"}},
                    "required": ["query"]
                }
            }
        }]);
        let mut grammar_mask = FunctionGemmaCallGrammarMask::from_tools_json(
            vocab,
            Some(&tools),
            super::super::native_server::NativeToolChoice::Auto,
        );

        let mut step_idx = 0usize;
        let mut mask_and_script = |logits: &mut [f32], prev: Option<u32>| {
            grammar_mask.apply_logits(logits, prev);
            let target = scripted[step_idx.min(scripted.len() - 1)] as usize;
            assert!(
                logits[target].is_finite(),
                "grammar mask prematurely blocked token id {target} at step {step_idx}"
            );
            for (i, slot) in logits.iter_mut().enumerate() {
                if i == target {
                    *slot = 100.0;
                } else if slot.is_finite() {
                    *slot = -50.0;
                }
            }
            step_idx += 1;
        };

        let opts = NativeGenOptions {
            max_tokens: 48,
            temperature: 0.0,
            top_k: 1,
            top_p: 1.0,
            seed: 42,
            include_special_tokens: false,
            stop_token_ids: Vec::new(),
        };
        let mut streamed = String::new();
        let (res, finish_reason, _) = engine
            .generate_streaming_inner_cancellable(
                "<bos><start_of_turn>user\nping twice<end_of_turn>\n<start_of_turn>model\n",
                &opts,
                |piece| {
                    streamed.push_str(piece);
                    true
                },
                false,
                Some(&mut mask_and_script),
                None,
            )
            .expect("generate two back-to-back FunctionGemma calls");

        assert_eq!(finish_reason, "stop");
        assert_eq!(grammar_mask.call_count(), 2);
        let expected = concat!(
            "<start_function_call>call:ping{query:<escape>a<escape>}<end_function_call>",
            "<start_function_call>call:ping{query:<escape>b<escape>}<end_function_call>",
        );
        assert_eq!(res.text, expected);
        assert_eq!(streamed, expected);
    }

    #[test]
    fn gemma3_lora_hot_swap_changes_logits_resets_kv_and_matches_cpu_metal_parity() {
        let td = tempfile::tempdir().unwrap();
        let gguf_path = td.path().join("micro_fg.gguf");
        std::fs::write(&gguf_path, build_micro_functiongemma_bytes_for_test()).unwrap();

        let mut cpu_engine = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(&gguf_path).unwrap(),
            128,
            Some(KvPrecision::GsqQ4_0),
            ComputeDevicePreference::Cpu,
            1,
        )
        .expect("load CPU micro gemma3");

        let geom = cpu_engine.lora_geometry();
        let dir_a = td.path().join("cap_a");
        let dir_b = td.path().join("cap_b");
        super::super::lora::tests::write_synthetic_gemma3_mlx_lora_dir(&dir_a, geom, 4, 2.0, 101);
        super::super::lora::tests::write_synthetic_gemma3_mlx_lora_dir(&dir_b, geom, 4, 2.0, 202);

        let sum_a = cpu_engine
            .register_lora_adapter_dir("cap_a", &dir_a)
            .expect("register cap_a");
        let sum_b = cpu_engine
            .register_lora_adapter_dir("cap_b", &dir_b)
            .expect("register cap_b");
        assert_eq!(sum_a.tensor_count, geom.n_layers * 14);
        assert_ne!(sum_a.sha256, sum_b.sha256);
        assert!(
            cpu_engine
                .register_lora_adapter_dir("cap_a", &dir_a)
                .is_err(),
            "duplicate adapter registration must fail closed"
        );
        assert!(
            cpu_engine
                .set_active_lora_adapter(Some("nonexistent"))
                .is_err(),
            "unknown adapter activation must fail closed"
        );

        let prompt_ids: [u32; 5] = [2, 9, 11, 12, 10];
        let decode_tok = 13u32;

        // 1. Base logits (None).
        cpu_engine.reset_kv();
        cpu_engine.prefill_tokens(&prompt_ids, 0, false).unwrap();
        cpu_engine
            .forward_step_with_logits_copy(decode_tok, prompt_ids.len(), true, true)
            .unwrap();
        let base_logits = cpu_engine.scratch.logits.clone();
        assert_eq!(cpu_engine.live_seq_len(), prompt_ids.len() + 1);

        // 2. Activate cap_a: KV must reset immediately, logits must diverge from base.
        let active_a = cpu_engine
            .set_active_lora_adapter(Some("cap_a"))
            .unwrap()
            .expect("active cap_a");
        assert_eq!(active_a.adapter_id, "cap_a");
        assert_eq!(
            cpu_engine.live_seq_len(),
            0,
            "switching LoRA adapter MUST clear KV state"
        );
        cpu_engine.prefill_tokens(&prompt_ids, 0, false).unwrap();
        cpu_engine
            .forward_step_with_logits_copy(decode_tok, prompt_ids.len(), true, true)
            .unwrap();
        let cap_a_cpu_logits = cpu_engine.scratch.logits.clone();
        let diff_base_a = base_logits
            .iter()
            .zip(cap_a_cpu_logits.iter())
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        assert!(
            diff_base_a > 1e-3,
            "cap_a LoRA must measurably change logits (max diff {diff_base_a})"
        );

        // 3. Activate cap_b: logits must differ from both base and cap_a.
        cpu_engine.set_active_lora_adapter(Some("cap_b")).unwrap();
        assert_eq!(cpu_engine.live_seq_len(), 0);
        cpu_engine.prefill_tokens(&prompt_ids, 0, false).unwrap();
        cpu_engine
            .forward_step_with_logits_copy(decode_tok, prompt_ids.len(), true, true)
            .unwrap();
        let cap_b_cpu_logits = cpu_engine.scratch.logits.clone();
        let diff_a_b = cap_a_cpu_logits
            .iter()
            .zip(cap_b_cpu_logits.iter())
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        assert!(
            diff_a_b > 1e-3,
            "cap_b LoRA must differ from cap_a (max diff {diff_a_b})"
        );

        // 4. Restore base (None): must reproduce exact base logits bit-for-bit.
        cpu_engine.set_active_lora_adapter(None).unwrap();
        assert_eq!(cpu_engine.live_seq_len(), 0);
        cpu_engine.prefill_tokens(&prompt_ids, 0, false).unwrap();
        cpu_engine
            .forward_step_with_logits_copy(decode_tok, prompt_ids.len(), true, true)
            .unwrap();
        let restored_base_logits = cpu_engine.scratch.logits.clone();
        let restore_diff = base_logits
            .iter()
            .zip(restored_base_logits.iter())
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        assert!(
            restore_diff <= 1e-6,
            "restoring None must reproduce base logits exactly (diff={restore_diff})"
        );

        // 5. Verify CPU batched prefill == CPU single-step prefill under active LoRA.
        cpu_engine.set_active_lora_adapter(Some("cap_a")).unwrap();
        for (i, &tok) in prompt_ids.iter().enumerate() {
            cpu_engine
                .forward_step_with_logits_copy(tok, i, false, true)
                .unwrap();
        }
        cpu_engine
            .forward_step_with_logits_copy(decode_tok, prompt_ids.len(), true, true)
            .unwrap();
        let cap_a_stepwise = cpu_engine.scratch.logits.clone();
        let batch_vs_step = cap_a_cpu_logits
            .iter()
            .zip(cap_a_stepwise.iter())
            .map(|(x, y)| (x - y).abs())
            .fold(0.0f32, f32::max);
        assert!(
            batch_vs_step < 1e-4,
            "CPU batched prefill vs stepwise LoRA diff too large: {batch_vs_step}"
        );

        // 6. On Apple Silicon Metal hosts, verify single-CB Metal LoRA parity vs CPU LoRA.
        if let Ok(mut metal_engine) = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(&gguf_path).unwrap(),
            128,
            Some(KvPrecision::GsqQ4_0),
            ComputeDevicePreference::Metal,
            1,
        ) {
            if metal_engine.uses_metal_single_cb() {
                metal_engine
                    .register_lora_adapter_dir("cap_a", &dir_a)
                    .expect("register cap_a on Metal");
                metal_engine
                    .register_lora_adapter_dir("cap_b", &dir_b)
                    .expect("register cap_b on Metal");
                metal_engine
                    .set_active_lora_adapter(Some("cap_a"))
                    .expect("activate cap_a on Metal");
                assert!(
                    metal_engine.uses_metal_single_cb(),
                    "Metal single-CB must stay active with registered Metal LoRA slab"
                );
                assert_eq!(
                    metal_engine.compute_backend(),
                    ComputeBackendKind::AppleMetal
                );
                metal_engine.prefill_tokens(&prompt_ids, 0, false).unwrap();
                metal_engine
                    .forward_step_with_logits_copy(decode_tok, prompt_ids.len(), true, true)
                    .unwrap();
                let cap_a_metal_logits = metal_engine.scratch.logits.clone();
                let cpu_metal_diff = cap_a_cpu_logits
                    .iter()
                    .zip(cap_a_metal_logits.iter())
                    .map(|(x, y)| (x - y).abs())
                    .fold(0.0f32, f32::max);
                assert!(
                    cpu_metal_diff < 5e-2,
                    "Apple Metal single-CB LoRA must match CPU LoRA (max diff={cpu_metal_diff:.6})"
                );
            }
        }
    }

    #[test]
    fn gemma3_runtime_lora_matches_explicitly_fused_weights_on_cpu_and_metal() {
        const ALIGN: usize = 32;
        let n_layers = 2usize;
        let n_embd = 64usize;
        let n_ff = 128usize;
        let n_head = 2usize;
        let n_head_kv = 1usize;
        let head_dim = 32usize;
        let q_dim = n_head * head_dim;
        let kv_dim = n_head_kv * head_dim;
        let vocab_size = 32usize;

        let geom = Gemma3LoraGeometry {
            n_layers,
            n_embd,
            q_dim,
            kv_dim,
            o_in_dim: q_dim,
            n_ff,
        };
        let td = tempfile::tempdir().unwrap();
        let lora_dir = td.path().join("fused_ref_lora");
        super::super::lora::tests::write_synthetic_gemma3_mlx_lora_dir(
            &lora_dir, geom, 4, 2.0, 777,
        );
        let adapter = Gemma3LoraAdapter::load_mlx_dir("fused_ref", &lora_dir, geom)
            .expect("load synthetic MLX adapter");

        let build_f32_gguf = |fuse_with: Option<&Gemma3LoraAdapter>| -> Vec<u8> {
            let mut tokens = vec![
                "<pad>".to_string(),
                "<eos>".to_string(),
                "<bos>".to_string(),
                "<unk>".to_string(),
            ];
            let mut token_types = vec![TOKEN_TYPE_CONTROL; 4];
            for idx in 4..vocab_size {
                tokens.push(((b'a' + ((idx - 4) as u8 % 26)) as char).to_string());
                token_types.push(TOKEN_TYPE_NORMAL);
            }
            let scores = vec![0.0f32; vocab_size];

            let mut kv_buf = Vec::new();
            let mut kv_count = 0u64;
            push_kv_str(&mut kv_buf, "general.architecture", "gemma3");
            kv_count += 1;
            push_kv_str(&mut kv_buf, "general.name", "micro-gemma3-lora-fuse-eq");
            kv_count += 1;
            push_kv_u32(&mut kv_buf, "gemma3.block_count", n_layers as u32);
            kv_count += 1;
            push_kv_u32(&mut kv_buf, "gemma3.context_length", 128);
            kv_count += 1;
            push_kv_u32(&mut kv_buf, "gemma3.embedding_length", n_embd as u32);
            kv_count += 1;
            push_kv_u32(&mut kv_buf, "gemma3.feed_forward_length", n_ff as u32);
            kv_count += 1;
            push_kv_u32(&mut kv_buf, "gemma3.attention.head_count", n_head as u32);
            kv_count += 1;
            push_kv_u32(
                &mut kv_buf,
                "gemma3.attention.head_count_kv",
                n_head_kv as u32,
            );
            kv_count += 1;
            push_kv_u32(&mut kv_buf, "gemma3.attention.key_length", head_dim as u32);
            kv_count += 1;
            push_kv_u32(
                &mut kv_buf,
                "gemma3.attention.value_length",
                head_dim as u32,
            );
            kv_count += 1;
            push_kv_u32(&mut kv_buf, "gemma3.attention.sliding_window", 8);
            kv_count += 1;
            push_kv_u32(&mut kv_buf, "gemma3.attention.sliding_window_pattern", 2);
            kv_count += 1;
            push_kv_f32(&mut kv_buf, "gemma3.rope.freq_base", 1_000_000.0);
            kv_count += 1;
            push_kv_f32(&mut kv_buf, "gemma3.rope.freq_base_swa", 10_000.0);
            kv_count += 1;
            push_kv_f32(&mut kv_buf, "gemma3.attention.layer_norm_rms_epsilon", 1e-6);
            kv_count += 1;
            push_kv_str(&mut kv_buf, "tokenizer.ggml.model", "llama");
            kv_count += 1;
            push_kv_str_arr(&mut kv_buf, "tokenizer.ggml.tokens", &tokens);
            kv_count += 1;
            push_kv_i32_arr(&mut kv_buf, "tokenizer.ggml.token_type", &token_types);
            kv_count += 1;
            push_kv_f32_arr(&mut kv_buf, "tokenizer.ggml.scores", &scores);
            kv_count += 1;
            push_kv_u32(&mut kv_buf, "tokenizer.ggml.bos_token_id", 2);
            kv_count += 1;
            push_kv_u32(&mut kv_buf, "tokenizer.ggml.eos_token_id", 1);
            kv_count += 1;
            push_kv_bool(&mut kv_buf, "tokenizer.ggml.add_bos_token", true);
            kv_count += 1;

            let maybe_fuse = |base: Vec<f32>, pair: Option<&LoraLinearPair>| -> Vec<f32> {
                let mut w = base;
                if let Some(p) = pair {
                    assert_eq!(w.len(), p.out_dim * p.in_dim);
                    for o in 0..p.out_dim {
                        for i in 0..p.in_dim {
                            let mut delta = 0.0f32;
                            for r in 0..p.rank {
                                delta += p.b_t[o * p.rank + r] * p.a_t[r * p.in_dim + i];
                            }
                            w[o * p.in_dim + i] += p.scale * delta;
                        }
                    }
                }
                w
            };

            let mut tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)> = Vec::new();
            tensors.push((
                "token_embd.weight".to_string(),
                vec![n_embd as u64, vocab_size as u64],
                GgmlType::F32,
                encode_f32(&det_weights(vocab_size * n_embd, 1, 0.25)),
            ));
            tensors.push((
                "output_norm.weight".to_string(),
                vec![n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; n_embd]),
            ));

            for l in 0..n_layers {
                let s = (l + 1) * 19;
                let ll = fuse_with.map(|ad| &ad.layers[l]);
                tensors.push((
                    format!("blk.{l}.attn_norm.weight"),
                    vec![n_embd as u64],
                    GgmlType::F32,
                    encode_f32(&vec![1.0f32; n_embd]),
                ));
                tensors.push((
                    format!("blk.{l}.attn_q.weight"),
                    vec![n_embd as u64, q_dim as u64],
                    GgmlType::F32,
                    encode_f32(&maybe_fuse(
                        det_weights(q_dim * n_embd, s + 1, 0.2),
                        ll.and_then(|x| x.attn_q.as_ref()),
                    )),
                ));
                tensors.push((
                    format!("blk.{l}.attn_k.weight"),
                    vec![n_embd as u64, kv_dim as u64],
                    GgmlType::F32,
                    encode_f32(&maybe_fuse(
                        det_weights(kv_dim * n_embd, s + 2, 0.2),
                        ll.and_then(|x| x.attn_k.as_ref()),
                    )),
                ));
                tensors.push((
                    format!("blk.{l}.attn_v.weight"),
                    vec![n_embd as u64, kv_dim as u64],
                    GgmlType::F32,
                    encode_f32(&maybe_fuse(
                        det_weights(kv_dim * n_embd, s + 3, 0.2),
                        ll.and_then(|x| x.attn_v.as_ref()),
                    )),
                ));
                tensors.push((
                    format!("blk.{l}.attn_q_norm.weight"),
                    vec![head_dim as u64],
                    GgmlType::F32,
                    encode_f32(&vec![1.0f32; head_dim]),
                ));
                tensors.push((
                    format!("blk.{l}.attn_k_norm.weight"),
                    vec![head_dim as u64],
                    GgmlType::F32,
                    encode_f32(&vec![1.0f32; head_dim]),
                ));
                tensors.push((
                    format!("blk.{l}.attn_output.weight"),
                    vec![q_dim as u64, n_embd as u64],
                    GgmlType::F32,
                    encode_f32(&maybe_fuse(
                        det_weights(n_embd * q_dim, s + 4, 0.2),
                        ll.and_then(|x| x.attn_o.as_ref()),
                    )),
                ));
                tensors.push((
                    format!("blk.{l}.post_attention_norm.weight"),
                    vec![n_embd as u64],
                    GgmlType::F32,
                    encode_f32(&vec![0.95f32; n_embd]),
                ));
                tensors.push((
                    format!("blk.{l}.ffn_norm.weight"),
                    vec![n_embd as u64],
                    GgmlType::F32,
                    encode_f32(&vec![1.0f32; n_embd]),
                ));
                tensors.push((
                    format!("blk.{l}.ffn_gate.weight"),
                    vec![n_embd as u64, n_ff as u64],
                    GgmlType::F32,
                    encode_f32(&maybe_fuse(
                        det_weights(n_ff * n_embd, s + 5, 0.15),
                        ll.and_then(|x| x.ffn_gate.as_ref()),
                    )),
                ));
                tensors.push((
                    format!("blk.{l}.ffn_up.weight"),
                    vec![n_embd as u64, n_ff as u64],
                    GgmlType::F32,
                    encode_f32(&maybe_fuse(
                        det_weights(n_ff * n_embd, s + 6, 0.15),
                        ll.and_then(|x| x.ffn_up.as_ref()),
                    )),
                ));
                tensors.push((
                    format!("blk.{l}.ffn_down.weight"),
                    vec![n_ff as u64, n_embd as u64],
                    GgmlType::F32,
                    encode_f32(&maybe_fuse(
                        det_weights(n_embd * n_ff, s + 7, 0.15),
                        ll.and_then(|x| x.ffn_down.as_ref()),
                    )),
                ));
                tensors.push((
                    format!("blk.{l}.post_ffw_norm.weight"),
                    vec![n_embd as u64],
                    GgmlType::F32,
                    encode_f32(&vec![0.95f32; n_embd]),
                ));
            }

            let mut offsets = Vec::with_capacity(tensors.len());
            let mut cursor = 0usize;
            for (_, _, _, data) in &tensors {
                let aligned = cursor.div_ceil(ALIGN) * ALIGN;
                offsets.push(aligned);
                cursor = aligned + data.len();
            }
            let mut out = Vec::new();
            out.extend_from_slice(&GGUF_MAGIC);
            out.extend_from_slice(&3u32.to_le_bytes());
            out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
            out.extend_from_slice(&kv_count.to_le_bytes());
            out.extend_from_slice(&kv_buf);
            for ((name, dims, qtype, _), &off) in tensors.iter().zip(offsets.iter()) {
                write_gguf_str(&mut out, name);
                out.extend_from_slice(&(dims.len() as u32).to_le_bytes());
                for &d in dims {
                    out.extend_from_slice(&d.to_le_bytes());
                }
                out.extend_from_slice(&qtype.id().to_le_bytes());
                out.extend_from_slice(&(off as u64).to_le_bytes());
            }
            let data_start = out.len().div_ceil(ALIGN) * ALIGN;
            out.resize(data_start, 0);
            for ((_, _, _, data), &off) in tensors.iter().zip(offsets.iter()) {
                let target = data_start + off;
                if out.len() < target {
                    out.resize(target, 0);
                }
                out.extend_from_slice(data);
            }
            out
        };

        let base_path = td.path().join("base_f32.gguf");
        let fused_path = td.path().join("fused_f32.gguf");
        std::fs::write(&base_path, build_f32_gguf(None)).unwrap();
        std::fs::write(&fused_path, build_f32_gguf(Some(&adapter))).unwrap();

        let prompt_ids: [u32; 19] = [
            2, 5, 7, 11, 13, 17, 19, 23, 29, 6, 8, 12, 14, 18, 20, 24, 9, 10, 15,
        ];
        let decode_tok = 16u32;

        // 1. Reference fused F32 model on CPU (exact F32 KV).
        let mut fused_cpu = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(&fused_path).unwrap(),
            128,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            1,
        )
        .expect("load fused F32 CPU");
        fused_cpu.prefill_tokens(&prompt_ids, 0, false).unwrap();
        fused_cpu
            .forward_step_with_logits_copy(decode_tok, prompt_ids.len(), true, true)
            .unwrap();
        let fused_logits = fused_cpu.scratch.logits.clone();

        // 2. Runtime LoRA on CPU (batched prefill > 16 tokens + single-step decode).
        let mut lora_cpu = NativeGemma3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(&base_path).unwrap(),
            128,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            1,
        )
        .expect("load base F32 CPU");
        lora_cpu
            .register_lora_adapter_dir("fused_ref", &lora_dir)
            .unwrap();
        lora_cpu.set_active_lora_adapter(Some("fused_ref")).unwrap();
        lora_cpu.prefill_tokens(&prompt_ids, 0, false).unwrap();
        lora_cpu
            .forward_step_with_logits_copy(decode_tok, prompt_ids.len(), true, true)
            .unwrap();
        let lora_cpu_batch_logits = lora_cpu.scratch.logits.clone();
        let diff_cpu_batch = fused_logits
            .iter()
            .zip(lora_cpu_batch_logits.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            diff_cpu_batch < 1e-4,
            "CPU batched runtime LoRA MUST equal explicitly fused weights (max diff={diff_cpu_batch:.8})"
        );

        // 3. Runtime LoRA on CPU (strictly stepwise decode for every prompt token).
        lora_cpu.reset_kv();
        for (pos, &tok) in prompt_ids.iter().enumerate() {
            lora_cpu
                .forward_step_with_logits_copy(tok, pos, false, true)
                .unwrap();
        }
        lora_cpu
            .forward_step_with_logits_copy(decode_tok, prompt_ids.len(), true, true)
            .unwrap();
        let diff_cpu_step = fused_logits
            .iter()
            .zip(lora_cpu.scratch.logits.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            diff_cpu_step < 1e-4,
            "CPU stepwise runtime LoRA MUST equal explicitly fused weights (max diff={diff_cpu_step:.8})"
        );

        // 4. Apple Metal single-CB batched prefill + decode vs fused Metal single-CB.
        if let (Ok(mut fused_metal), Ok(mut lora_metal)) = (
            NativeGemma3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(&fused_path).unwrap(),
                128,
                Some(KvPrecision::GsqQ4_0),
                ComputeDevicePreference::Metal,
                1,
            ),
            NativeGemma3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(&base_path).unwrap(),
                128,
                Some(KvPrecision::GsqQ4_0),
                ComputeDevicePreference::Metal,
                1,
            ),
        ) {
            if fused_metal.uses_metal_single_cb() && lora_metal.uses_metal_single_cb() {
                lora_metal
                    .register_lora_adapter_dir("fused_ref", &lora_dir)
                    .unwrap();
                lora_metal
                    .set_active_lora_adapter(Some("fused_ref"))
                    .unwrap();
                fused_metal.prefill_tokens(&prompt_ids, 0, false).unwrap();
                fused_metal
                    .forward_step_with_logits_copy(decode_tok, prompt_ids.len(), true, true)
                    .unwrap();
                lora_metal.prefill_tokens(&prompt_ids, 0, false).unwrap();
                lora_metal
                    .forward_step_with_logits_copy(decode_tok, prompt_ids.len(), true, true)
                    .unwrap();
                let diff_metal = fused_metal
                    .scratch
                    .logits
                    .iter()
                    .zip(lora_metal.scratch.logits.iter())
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0f32, f32::max);
                assert!(
                    diff_metal < 2e-2,
                    "Apple Metal single-CB runtime LoRA MUST equal fused Metal weights (max diff={diff_metal:.8})"
                );
            }
        }
    }
}
