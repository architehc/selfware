//! Pure-Rust in-process standard transformer GGUF neural inference engine
//! (`EngineKind::InProcessRust`) supporting **`llama`**, **`qwen2`**,
//! **`qwen3`**, and **`mistral`** architectures (Llama 3/3.1/3.2, Qwen 2.5,
//! Qwen 3, Mistral, DeepSeek-R1-Distill-Llama/Qwen, SmolLM, etc.).
//!
//! Executes directly over a zero-copy memory-mapped GGUF v2/v3 file with
//! zero external ML libraries and zero new Cargo dependencies:
//! - Untransformed token embedding lookup (`token_embd.weight`) with untied
//!   `output.weight` or automatic tied-embedding fallback
//! - Standard pre-norm RMSNorm (`x * inv_rms * w`) for `attn_norm`,
//!   `ffn_norm`, `output_norm`, plus optional Qwen3 per-head `attn_q_norm`
//!   and `attn_k_norm`
//! - Optional Qwen2 Q/K/V projection biases (`attn_q.bias`, `attn_k.bias`,
//!   `attn_v.bias`) and optional `attn_output.bias`
//! - Both standard interleaved RoPE (`llama`, `mistral`: pairs `(2i, 2i+1)`)
//!   and NeoX half-split RoPE (`qwen2`, `qwen3`: pairs `(i, i + half)`),
//!   including partial RoPE (`rope.dimension_count <= key_length`), linear
//!   scaling, and optional Llama 3.1/3.2 `rope_freqs.weight`
//! - Grouped-Query Attention (GQA) with custom `key_length` support (Qwen3),
//!   optional sliding-window attention (Mistral SWA), and O(1)-working-memory
//!   online-softmax FlashAttention-2 backed by [`KvCache`] across `F32`, `F16`,
//!   `Q8_0`, and 4-bit FWHT [`KvPrecision::RotatedQ4_0`]
//! - Standard SwiGLU FFN (`down_proj(silu(gate_proj(x)) * up_proj(x))`)
//! - Unified GPU projection offload ([`GpuComputeExecutor`]: Apple Metal with
//!   fused single-command-buffer SwiGLU & multi-token GEMM, NVIDIA CUDA, AMD
//!   ROCm/HIP) with runtime-dispatched CPU SIMD ([`matvec_parallel`] /
//!   [`matvec_batch_q8_0_with_acts`]) fallback
//! - Multi-turn KV prefix-cache reuse with bit-exact SWA checkpointing

use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::compute_backend::{
    ComputeBackendKind, ComputeDevicePreference, GpuComputeExecutor, GpuMatvecJob,
};
use super::gguf_loader::{
    is_non_finite_logits_halt, non_finite_logits_fault, sample_logits_with_scratch, GgufModelFile,
    GgufTokenizer, IncrementalTokenState, RopeTableCache, SamplingScratch, SplitMix64,
    DEFAULT_ROPE_CACHE_MAX_POS,
};
use super::gguf_preflight::GgmlType;
use super::gpu_metal::{MetalBuffer, MetalComputeBackend, MetalWeightRegion};
use super::hardware_probe::probe_hardware;
use super::k_quants::{
    dequantize_row, matvec_batch_q8_0_with_acts, matvec_parallel, row_byte_size,
    uses_q8_0_activation, Q8_0Activation,
};
use super::kv_cache::{
    measured_available_ram_mb_for_auto_kv, resolve_auto_kv_plan_with_provenance,
    resolve_explicit_kv_context_with_provenance, KvCache, KvCacheStats, KvLayerSpec, KvPrecision,
    KvPrefixCheckpoint,
};
use super::native_gemma3::{NativeGenOptions, NativeGenResult};
use super::native_server::{
    format_chat_prompt_for_arch, NativeCausalModel, NativeChatMessage, NativeStreamResult,
};
use super::quant_kernels::{detect_cpu_isa, CpuIsa};
use super::EngineKind;

// ============================================================================
// Architecture Configuration & RoPE Layout
// ============================================================================

/// Rotary position embedding pairing layout matching `llama.cpp`:
/// - [`Self::Interleaved`] (`GGML_ROPE_TYPE_NORM`): pairs `(2i, 2i + 1)` used
///   by `llama` and `mistral`
/// - [`Self::Neox`] (`GGML_ROPE_TYPE_NEOX`): half-split pairs `(i, i + half)`
///   used by `qwen2` and `qwen3`
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LlamaRopeStyle {
    /// Adjacent even/odd pairs `(2i, 2i + 1)` (`llama`, `mistral`).
    Interleaved,
    /// Half-split pairs `(i, i + rope_dim / 2)` (`qwen2`, `qwen3`).
    Neox,
}

/// Architectural hyperparameters parsed from a `llama`, `qwen2`, `qwen3`, or
/// `mistral` GGUF header.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlamaConfig {
    /// Canonical lowercase GGUF architecture string (`"llama"`, `"qwen2"`,
    /// `"qwen3"`, or `"mistral"`).
    pub architecture: String,
    /// Optional human-readable model name from `general.name`.
    pub model_name: Option<String>,
    /// Transformer block count (`{arch}.block_count`).
    pub n_layers: usize,
    /// Hidden embedding dimension (`{arch}.embedding_length`).
    pub n_embd: usize,
    /// SwiGLU FFN intermediate dimension (`{arch}.feed_forward_length`).
    pub n_ff: usize,
    /// Query attention head count (`{arch}.attention.head_count`).
    pub n_head: usize,
    /// Key/value attention head count (`{arch}.attention.head_count_kv`).
    pub n_head_kv: usize,
    /// Per-head key/query dimension (`{arch}.attention.key_length`, defaulting
    /// to `n_embd / n_head`; explicitly overridden on Qwen3).
    pub head_dim_k: usize,
    /// Per-head value dimension (`{arch}.attention.value_length`, defaulting to
    /// `head_dim_k`).
    pub head_dim_v: usize,
    /// Rotary embedding dimension (`{arch}.rope.dimension_count`, defaulting to
    /// `head_dim_k`).
    pub rope_dim: usize,
    /// RoPE base frequency (`{arch}.rope.freq_base`, default `10000.0`).
    pub rope_freq_base: f32,
    /// Optional linear RoPE scaling divisor (`{arch}.rope.scaling.factor`,
    /// default `1.0`).
    pub rope_scaling_factor: f32,
    /// RoPE pairing convention selected from `architecture`.
    pub rope_style: LlamaRopeStyle,
    /// Optional sliding-window attention span (`{arch}.attention.sliding_window`),
    /// e.g. Mistral SWA (`None` for standard full causal attention).
    pub sliding_window: Option<usize>,
    /// RMSNorm epsilon (`{arch}.attention.layer_norm_rms_epsilon`, default `1e-5`).
    pub rms_eps: f32,
    /// Training context length declared in GGUF (`{arch}.context_length`),
    /// or `None` when omitted or zeroed in GGUF metadata.
    pub context_length_train: Option<usize>,
    /// Effective active context limit enforced by this engine instance.
    pub max_context: usize,
    /// Vocabulary size inferred from `token_embd.weight`.
    pub vocab_size: usize,
    /// True when `output.weight` is absent and logits reuse `token_embd.weight`.
    pub tied_embeddings: bool,
}

impl LlamaConfig {
    /// Returns `true` when `arch` is handled by [`NativeLlamaEngine`].
    #[inline]
    pub fn is_supported_architecture(arch: &str) -> bool {
        matches!(
            arch.trim().to_ascii_lowercase().as_str(),
            "llama" | "qwen2" | "qwen3" | "mistral"
        )
    }

    /// Select the canonical `llama.cpp` RoPE layout for a supported architecture.
    #[inline]
    pub fn rope_style_for_arch(arch: &str) -> LlamaRopeStyle {
        match arch.trim().to_ascii_lowercase().as_str() {
            "qwen2" | "qwen3" => LlamaRopeStyle::Neox,
            _ => LlamaRopeStyle::Interleaved,
        }
    }

    /// Parse and validate [`LlamaConfig`] from an already-opened [`GgufModelFile`].
    pub fn from_gguf(gguf: &GgufModelFile, requested_max_context: usize) -> Result<Self> {
        let raw_arch = gguf
            .kv_str("general.architecture")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `general.architecture`"))?;
        let arch = raw_arch.trim().to_ascii_lowercase();
        ensure!(
            Self::is_supported_architecture(&arch),
            "NativeLlamaEngine only supports `llama`, `qwen2`, `qwen3`, and `mistral` architectures, got `{raw_arch}`"
        );

        let n_layers = kv_usize(gguf, &format!("{arch}.block_count"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{arch}.block_count`"))?;
        let n_embd = kv_usize(gguf, &format!("{arch}.embedding_length"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{arch}.embedding_length`"))?;
        let n_ff = kv_usize(gguf, &format!("{arch}.feed_forward_length"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{arch}.feed_forward_length`"))?;
        let n_head = kv_usize(gguf, &format!("{arch}.attention.head_count"))
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `{arch}.attention.head_count`"))?;
        let n_head_kv =
            kv_usize(gguf, &format!("{arch}.attention.head_count_kv")).unwrap_or(n_head);

        ensure!(n_layers > 0, "{arch}.block_count must be > 0");
        ensure!(n_embd > 0, "{arch}.embedding_length must be > 0");
        ensure!(n_ff > 0, "{arch}.feed_forward_length must be > 0");
        ensure!(n_head > 0, "{arch}.attention.head_count must be > 0");
        ensure!(
            n_head_kv > 0 && n_head.is_multiple_of(n_head_kv),
            "{arch} head_count ({n_head}) must be a positive multiple of head_count_kv ({n_head_kv})"
        );

        let head_dim_k = match kv_usize(gguf, &format!("{arch}.attention.key_length")) {
            Some(v) => v,
            None => {
                ensure!(
                    n_embd.is_multiple_of(n_head),
                    "{arch}.embedding_length ({n_embd}) must be divisible by head_count ({n_head}) when `{arch}.attention.key_length` is omitted"
                );
                n_embd / n_head
            }
        };
        let head_dim_v =
            kv_usize(gguf, &format!("{arch}.attention.value_length")).unwrap_or(head_dim_k);
        ensure!(
            head_dim_k > 0 && head_dim_k.is_multiple_of(2),
            "{arch} key_length ({head_dim_k}) must be a positive even integer"
        );
        ensure!(
            head_dim_k == head_dim_v,
            "NativeLlamaEngine paged KvCache requires key_length ({head_dim_k}) == value_length ({head_dim_v})"
        );

        let rope_dim =
            kv_usize(gguf, &format!("{arch}.rope.dimension_count")).unwrap_or(head_dim_k);
        ensure!(
            rope_dim > 0 && rope_dim.is_multiple_of(2) && rope_dim <= head_dim_k,
            "{arch}.rope.dimension_count ({rope_dim}) must be positive, even, and <= key_length ({head_dim_k})"
        );

        let rope_freq_base = gguf
            .kv_f32(&format!("{arch}.rope.freq_base"))
            .unwrap_or(10_000.0);
        ensure!(
            rope_freq_base.is_finite() && rope_freq_base > 0.0,
            "{arch}.rope.freq_base must be finite and positive, got {rope_freq_base}"
        );

        let rope_scaling_factor =
            if gguf.kv_str(&format!("{arch}.rope.scaling.type")) == Some("linear") {
                gguf.kv_f32(&format!("{arch}.rope.scaling.factor"))
                    .filter(|&f| f.is_finite() && f > 0.0)
                    .unwrap_or(1.0)
            } else {
                1.0
            };

        let rms_eps = gguf
            .kv_f32(&format!("{arch}.attention.layer_norm_rms_epsilon"))
            .unwrap_or(1e-5);
        ensure!(
            rms_eps.is_finite() && rms_eps > 0.0,
            "{arch}.attention.layer_norm_rms_epsilon must be finite and positive, got {rms_eps}"
        );

        let sliding_window =
            kv_usize(gguf, &format!("{arch}.attention.sliding_window")).filter(|&w| w > 0);

        if requested_max_context == 0 {
            anyhow::bail!("{arch} requested_max_context must be > 0 (got 0)");
        }
        let context_length_train =
            kv_usize(gguf, &format!("{arch}.context_length")).filter(|&v| v > 0);
        let max_context = match context_length_train {
            Some(train) => requested_max_context.min(train),
            None => requested_max_context,
        };

        let embd_info = gguf
            .tensor_info("token_embd.weight")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `token_embd.weight`"))?;
        ensure!(
            embd_info.dims.len() == 2 && embd_info.dims[0] == n_embd as u64,
            "token_embd.weight shape {:?} does not match embedding_length {n_embd}",
            embd_info.dims
        );
        let vocab_size = usize::try_from(embd_info.dims[1]).context("vocab_size overflow")?;
        ensure!(vocab_size > 0, "token_embd.weight vocab_size must be > 0");

        let tied_embeddings = !gguf.has_tensor("output.weight");
        let rope_style = Self::rope_style_for_arch(&arch);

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
            rope_dim,
            rope_freq_base,
            rope_scaling_factor,
            rope_style,
            sliding_window,
            rms_eps,
            context_length_train,
            max_context,
            vocab_size,
            tied_embeddings,
        })
    }
}

fn kv_usize(gguf: &GgufModelFile, key: &str) -> Option<usize> {
    gguf.metadata()
        .get(key)
        .and_then(|v| v.as_u64())
        .and_then(|v| usize::try_from(v).ok())
}

// ============================================================================
// Pre-validated Zero-Copy Matrix Descriptors & Layer Weights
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
            info.dims.len() == 2
                && info.dims[0] == expected_in_cols as u64
                && info.dims[1] == expected_out_rows as u64,
            "tensor `{name}` has dims {:?}, expected [{expected_in_cols}, {expected_out_rows}]",
            info.dims
        );
        // `row_byte_size` validates both quantization format support and block
        // divisibility upfront (fail-closed at load time).
        let row_bytes = row_byte_size(info.qtype, expected_in_cols)
            .with_context(|| format!("validating matrix `{name}` quantization layout"))?;
        let expected_total = row_bytes
            .checked_mul(expected_out_rows)
            .ok_or_else(|| anyhow::anyhow!("tensor `{name}` total byte length overflow"))?;
        ensure!(
            range.len() == expected_total,
            "tensor `{name}` slice length {} != expected {expected_total}",
            range.len()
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

fn load_1d_f32(gguf: &GgufModelFile, name: &str, expected_len: usize) -> Result<Vec<f32>> {
    let (info, raw) = gguf.tensor_bytes(name)?;
    ensure!(
        info.dims.len() == 1 && info.dims[0] == expected_len as u64,
        "1D tensor `{name}` has dims {:?}, expected [{expected_len}]",
        info.dims
    );
    let mut out = vec![0.0f32; expected_len];
    dequantize_row(info.qtype, raw, &mut out)
        .with_context(|| format!("dequantizing 1D tensor `{name}`"))?;
    Ok(out)
}

fn load_optional_1d_f32(
    gguf: &GgufModelFile,
    name: &str,
    expected_len: usize,
) -> Result<Option<Vec<f32>>> {
    if gguf.has_tensor(name) {
        Ok(Some(load_1d_f32(gguf, name, expected_len)?))
    } else {
        Ok(None)
    }
}

struct LlamaLayerWeights {
    attn_norm: Vec<f32>,
    attn_q: MatrixRef,
    attn_k: MatrixRef,
    attn_v: MatrixRef,
    attn_q_bias: Option<Vec<f32>>,
    attn_k_bias: Option<Vec<f32>>,
    attn_v_bias: Option<Vec<f32>>,
    attn_q_norm: Option<Vec<f32>>,
    attn_k_norm: Option<Vec<f32>>,
    attn_output: MatrixRef,
    attn_output_bias: Option<Vec<f32>>,
    ffn_norm: Vec<f32>,
    ffn_gate: MatrixRef,
    ffn_up: MatrixRef,
    ffn_down: MatrixRef,
}

// ============================================================================
// Reusable Forward-Pass & Micro-Batch Prefill Scratch Buffers
// ============================================================================

/// Default CPU micro-batch size for multi-token prompt prefill via
/// [`matvec_batch_q8_0_with_acts`].
const CPU_PREFILL_BATCH_SIZE: usize = 16;

/// Default Apple Metal micro-batch size for multi-token prompt prefill via
/// `MetalBatchEncoder::encode_matvec_multi_token`.
const METAL_PREFILL_BATCH_SIZE: usize = 16;

/// Default minimum matvec operation count (`sum(in_cols * out_rows)`) before
/// dispatching a projection group onto GPU instead of CPU SIMD.
const DEFAULT_GPU_MIN_BATCH_OPS: usize = 1_000_000;

/// Bounded capacity of lossless multi-turn SWA prefix checkpoints retained by
/// [`NativeLlamaEngine`].
const MAX_PREFIX_CHECKPOINTS: usize = 4;

struct ScratchBuffers {
    x: Vec<f32>,
    normed: Vec<f32>,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    attn_ctx: Vec<f32>,
    kv_head_scratch: Vec<f32>,
    proj: Vec<f32>,
    gate: Vec<f32>,
    up: Vec<f32>,
    rope_cos: Vec<f32>,
    rope_sin: Vec<f32>,
    logits: Vec<f32>,
    sampling: SamplingScratch,
}

impl ScratchBuffers {
    fn new(cfg: &LlamaConfig, kv_scratch_len: usize) -> Self {
        let half_rope = cfg.rope_dim / 2;
        let head_scratch = kv_scratch_len
            .saturating_mul(2)
            .max(cfg.head_dim_k)
            .max(cfg.head_dim_v);
        Self {
            x: vec![0.0f32; cfg.n_embd],
            normed: vec![0.0f32; cfg.n_embd],
            q: vec![0.0f32; cfg.n_head * cfg.head_dim_k],
            k: vec![0.0f32; cfg.n_head_kv * cfg.head_dim_k],
            v: vec![0.0f32; cfg.n_head_kv * cfg.head_dim_v],
            attn_ctx: vec![0.0f32; cfg.n_head * cfg.head_dim_v],
            kv_head_scratch: vec![0.0f32; head_scratch],
            proj: vec![0.0f32; cfg.n_embd],
            gate: vec![0.0f32; cfg.n_ff],
            up: vec![0.0f32; cfg.n_ff],
            rope_cos: vec![0.0f32; half_rope],
            rope_sin: vec![0.0f32; half_rope],
            logits: vec![0.0f32; cfg.vocab_size],
            sampling: SamplingScratch::new(),
        }
    }
}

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
    rope_cos: Vec<f32>,
    rope_sin: Vec<f32>,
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
            rope_cos: Vec::new(),
            rope_sin: Vec::new(),
        }
    }

    fn ensure_capacity(&mut self, cfg: &LlamaConfig, batch: usize) {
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
        self.rope_cos.resize(batch * half_rope, 0.0);
        self.rope_sin.resize(batch * half_rope, 0.0);
        self.batch_cap = batch;
    }
}

// ============================================================================
// Unified Multi-GPU Dispatch & Apple Metal Shared Scratch Buffers
// ============================================================================

/// Reusable shared-memory Metal staging buffers for zero-copy single-token
/// fused decode and micro-batched multi-token prompt prefill.
///
/// # Drop Order Soundness
/// Declared **before** `gpu: Option<GpuComputeExecutor>` in [`NativeLlamaEngine`]
/// so every `MTLBuffer` is released prior to `MetalComputeBackend` tearing down
/// `MTLCommandQueue` and `MTLDevice`, and prior to `GgufModelFile` unmapping
/// the weight file.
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
    batch_x_buf: Option<MetalBuffer>,
    batch_q_buf: Option<MetalBuffer>,
    batch_k_buf: Option<MetalBuffer>,
    batch_v_buf: Option<MetalBuffer>,
    batch_gate_buf: Option<MetalBuffer>,
    batch_up_buf: Option<MetalBuffer>,
    batch_ffn_act_buf: Option<MetalBuffer>,
    batch_out_buf: Option<MetalBuffer>,
    batch_cap: usize,
    max_x: usize,
    q_dim: usize,
    k_dim: usize,
    v_dim: usize,
    n_ff: usize,
    n_embd: usize,
}

impl MetalScratchBuffers {
    fn new(backend: &MetalComputeBackend, config: &LlamaConfig) -> Result<Self> {
        let q_dim = config.n_head * config.head_dim_k;
        let k_dim = config.n_head_kv * config.head_dim_k;
        let v_dim = config.n_head_kv * config.head_dim_v;
        let o_in = config.n_head * config.head_dim_v;
        let max_x = config.n_embd.max(o_in);

        Ok(Self {
            x_buf: backend.alloc_shared_f32(max_x)?,
            q_buf: backend.alloc_shared_f32(q_dim)?,
            k_buf: backend.alloc_shared_f32(k_dim)?,
            v_buf: backend.alloc_shared_f32(v_dim)?,
            gate_buf: backend.alloc_shared_f32(config.n_ff)?,
            up_buf: backend.alloc_shared_f32(config.n_ff)?,
            ffn_act_buf: backend.alloc_shared_f32(config.n_ff)?,
            out_buf: backend.alloc_shared_f32(config.n_embd)?,
            logits_buf: backend.alloc_shared_f32(config.vocab_size)?,
            batch_x_buf: None,
            batch_q_buf: None,
            batch_k_buf: None,
            batch_v_buf: None,
            batch_gate_buf: None,
            batch_up_buf: None,
            batch_ffn_act_buf: None,
            batch_out_buf: None,
            batch_cap: 0,
            max_x,
            q_dim,
            k_dim,
            v_dim,
            n_ff: config.n_ff,
            n_embd: config.n_embd,
        })
    }

    fn ensure_batch_cap(
        &mut self,
        backend: &MetalComputeBackend,
        required_batch: usize,
    ) -> Result<()> {
        if required_batch <= self.batch_cap {
            return Ok(());
        }
        let batch_x_buf = backend.alloc_shared_f32(required_batch * self.max_x)?;
        let batch_q_buf = backend.alloc_shared_f32(required_batch * self.q_dim)?;
        let batch_k_buf = backend.alloc_shared_f32(required_batch * self.k_dim)?;
        let batch_v_buf = backend.alloc_shared_f32(required_batch * self.v_dim)?;
        let batch_gate_buf = backend.alloc_shared_f32(required_batch * self.n_ff)?;
        let batch_up_buf = backend.alloc_shared_f32(required_batch * self.n_ff)?;
        let batch_ffn_act_buf = backend.alloc_shared_f32(required_batch * self.n_ff)?;
        let batch_out_buf = backend.alloc_shared_f32(required_batch * self.n_embd)?;

        self.batch_x_buf = Some(batch_x_buf);
        self.batch_q_buf = Some(batch_q_buf);
        self.batch_k_buf = Some(batch_k_buf);
        self.batch_v_buf = Some(batch_v_buf);
        self.batch_gate_buf = Some(batch_gate_buf);
        self.batch_up_buf = Some(batch_up_buf);
        self.batch_ffn_act_buf = Some(batch_ffn_act_buf);
        self.batch_out_buf = Some(batch_out_buf);
        self.batch_cap = required_batch;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn matvec_qkv(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        x: &[f32],
        layer: &LlamaLayerWeights,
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
        layer: &LlamaLayerWeights,
        q_b: &mut [f32],
        k_b: &mut [f32],
        v_b: &mut [f32],
    ) -> Result<()> {
        self.ensure_batch_cap(backend, batch_size)?;
        let x_elems = batch_size * layer.attn_q.in_cols;
        self.batch_x_buf
            .as_mut()
            .expect("ensured batch_x_buf")
            .as_mut_slice::<f32>()?[..x_elems]
            .copy_from_slice(&normed_b[..x_elems]);

        let x_buf = self.batch_x_buf.as_ref().expect("ensured batch_x_buf");
        let q_buf = self.batch_q_buf.as_ref().expect("ensured batch_q_buf");
        let k_buf = self.batch_k_buf.as_ref().expect("ensured batch_k_buf");
        let v_buf = self.batch_v_buf.as_ref().expect("ensured batch_v_buf");

        let mut enc = backend.begin_concurrent_batch()?;
        enc.encode_matvec_multi_token(
            layer.attn_q.qtype,
            weights,
            layer.attn_q.range.start,
            layer.attn_q.out_rows,
            layer.attn_q.in_cols,
            batch_size,
            x_buf,
            0,
            q_buf,
            0,
        )?;
        enc.encode_matvec_multi_token(
            layer.attn_k.qtype,
            weights,
            layer.attn_k.range.start,
            layer.attn_k.out_rows,
            layer.attn_k.in_cols,
            batch_size,
            x_buf,
            0,
            k_buf,
            0,
        )?;
        enc.encode_matvec_multi_token(
            layer.attn_v.qtype,
            weights,
            layer.attn_v.range.start,
            layer.attn_v.out_rows,
            layer.attn_v.in_cols,
            batch_size,
            x_buf,
            0,
            v_buf,
            0,
        )?;
        enc.commit_and_wait()?;

        let q_elems = batch_size * layer.attn_q.out_rows;
        let k_elems = batch_size * layer.attn_k.out_rows;
        let v_elems = batch_size * layer.attn_v.out_rows;
        q_b[..q_elems].copy_from_slice(&q_buf.as_slice::<f32>()?[..q_elems]);
        k_b[..k_elems].copy_from_slice(&k_buf.as_slice::<f32>()?[..k_elems]);
        v_b[..v_elems].copy_from_slice(&v_buf.as_slice::<f32>()?[..v_elems]);
        Ok(())
    }

    fn matvec_attn_output(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        attn_ctx: &[f32],
        attn_output: &MatrixRef,
        proj: &mut [f32],
    ) -> Result<()> {
        let in_cols = attn_ctx.len();
        self.x_buf.as_mut_slice::<f32>()?[..in_cols].copy_from_slice(attn_ctx);
        let mut enc = backend.begin_batch()?;
        enc.encode_matvec_quant(
            attn_output.qtype,
            weights,
            attn_output.range.start,
            attn_output.out_rows,
            attn_output.in_cols,
            &self.x_buf,
            0,
            &self.out_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        proj.copy_from_slice(&self.out_buf.as_slice::<f32>()?[..attn_output.out_rows]);
        Ok(())
    }

    fn matvec_attn_output_batch(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        batch_size: usize,
        attn_ctx_b: &[f32],
        attn_output: &MatrixRef,
        proj_b: &mut [f32],
    ) -> Result<()> {
        self.ensure_batch_cap(backend, batch_size)?;
        let o_elems = batch_size * attn_output.in_cols;
        let out_elems = batch_size * attn_output.out_rows;
        self.batch_x_buf
            .as_mut()
            .expect("ensured batch_x_buf")
            .as_mut_slice::<f32>()?[..o_elems]
            .copy_from_slice(&attn_ctx_b[..o_elems]);

        let x_buf = self.batch_x_buf.as_ref().expect("ensured batch_x_buf");
        let out_buf = self.batch_out_buf.as_ref().expect("ensured batch_out_buf");
        let mut enc = backend.begin_batch()?;
        enc.encode_matvec_multi_token(
            attn_output.qtype,
            weights,
            attn_output.range.start,
            attn_output.out_rows,
            attn_output.in_cols,
            batch_size,
            x_buf,
            0,
            out_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        proj_b[..out_elems].copy_from_slice(&out_buf.as_slice::<f32>()?[..out_elems]);
        Ok(())
    }

    /// Execute the entire single-token SwiGLU FFN (`[ffn_gate, ffn_up]`
    /// concurrently -> `silu_mul` -> `ffn_down`) inside ONE Metal command
    /// buffer with zero intermediate CPU-GPU copies.
    fn fused_swiglu_ffn(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        x: &[f32],
        layer: &LlamaLayerWeights,
        rms_eps: f32,
        proj: &mut [f32],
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
        enc.encode_silu_mul(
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
        proj.copy_from_slice(&self.out_buf.as_slice::<f32>()?[..layer.ffn_down.out_rows]);
        Ok(())
    }

    /// Execute the entire multi-token batched SwiGLU FFN across `batch_size`
    /// prompt tokens inside ONE Metal command buffer.
    fn fused_swiglu_ffn_batch(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        batch_size: usize,
        normed_b: &[f32],
        layer: &LlamaLayerWeights,
        proj_b: &mut [f32],
    ) -> Result<()> {
        self.ensure_batch_cap(backend, batch_size)?;
        let x_elems = batch_size * layer.ffn_gate.in_cols;
        let ffn_elems = batch_size * layer.ffn_gate.out_rows;
        let out_elems = batch_size * layer.ffn_down.out_rows;
        self.batch_x_buf
            .as_mut()
            .expect("ensured batch_x_buf")
            .as_mut_slice::<f32>()?[..x_elems]
            .copy_from_slice(&normed_b[..x_elems]);

        let x_buf = self.batch_x_buf.as_ref().expect("ensured batch_x_buf");
        let gate_buf = self
            .batch_gate_buf
            .as_ref()
            .expect("ensured batch_gate_buf");
        let up_buf = self.batch_up_buf.as_ref().expect("ensured batch_up_buf");
        let act_buf = self
            .batch_ffn_act_buf
            .as_ref()
            .expect("ensured batch_ffn_act_buf");
        let out_buf = self.batch_out_buf.as_ref().expect("ensured batch_out_buf");

        let mut enc = backend.begin_concurrent_batch()?;
        enc.encode_matvec_multi_token(
            layer.ffn_gate.qtype,
            weights,
            layer.ffn_gate.range.start,
            layer.ffn_gate.out_rows,
            layer.ffn_gate.in_cols,
            batch_size,
            x_buf,
            0,
            gate_buf,
            0,
        )?;
        enc.encode_matvec_multi_token(
            layer.ffn_up.qtype,
            weights,
            layer.ffn_up.range.start,
            layer.ffn_up.out_rows,
            layer.ffn_up.in_cols,
            batch_size,
            x_buf,
            0,
            up_buf,
            0,
        )?;
        enc.memory_barrier()?;
        enc.encode_silu_mul(gate_buf, 0, up_buf, 0, act_buf, 0, ffn_elems)?;
        enc.memory_barrier()?;
        enc.encode_matvec_multi_token(
            layer.ffn_down.qtype,
            weights,
            layer.ffn_down.range.start,
            layer.ffn_down.out_rows,
            layer.ffn_down.in_cols,
            batch_size,
            act_buf,
            0,
            out_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        proj_b[..out_elems].copy_from_slice(&out_buf.as_slice::<f32>()?[..out_elems]);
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

#[inline]
fn matrix_resolvable_on_gpu(gpu: &GpuComputeExecutor, mat: &MatrixRef) -> bool {
    u32::try_from(mat.in_cols).is_ok()
        && u32::try_from(mat.out_rows).is_ok()
        && gpu.can_resolve_slice(mat.qtype, mat.range.start, mat.range.len())
}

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
    total_ops >= min_batch_ops && mats.iter().all(|m| matrix_resolvable_on_gpu(gpu, m))
}

fn record_gpu_fallback(
    gpu: &GpuComputeExecutor,
    runtime_fallback: &AtomicBool,
    warned: &mut bool,
    arch: &str,
    op: &str,
    err: &anyhow::Error,
) {
    gpu.latch_runtime_fallback();
    runtime_fallback.store(true, Ordering::Release);
    let backend = gpu.kind();
    if !*warned {
        tracing::warn!(
            backend = %backend,
            arch,
            op,
            error = %err,
            "NativeLlamaEngine GPU matvec dispatch failed; falling back cleanly to CPU SIMD"
        );
        *warned = true;
    } else {
        tracing::debug!(
            backend = %backend,
            arch,
            op,
            error = %err,
            "NativeLlamaEngine GPU matvec fallback to CPU SIMD"
        );
    }
}

#[inline]
fn cpu_matvec_single(
    raw_file: &[u8],
    mat: &MatrixRef,
    x: &[f32],
    out: &mut [f32],
    isa: CpuIsa,
    num_threads: usize,
) -> Result<()> {
    let effective_threads = if num_threads <= 1 || mat.out_rows < 64 || mat.ops() < 262_144 {
        1
    } else {
        num_threads
    };
    matvec_parallel(
        mat.qtype,
        &raw_file[mat.range.clone()],
        mat.out_rows,
        mat.in_cols,
        x,
        out,
        isa,
        effective_threads,
    )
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
    layer: &LlamaLayerWeights,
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

fn gpu_matvec_attn_output_single(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    attn_ctx: &[f32],
    attn_output: &MatrixRef,
    proj: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_attn_output(backend, weights, attn_ctx, attn_output, proj);
    }
    gpu.matvec_quant(
        attn_output.qtype,
        attn_output.range.start,
        attn_output.out_rows,
        attn_output.in_cols,
        attn_ctx,
        proj,
    )
}

#[allow(clippy::too_many_arguments)]
fn gpu_swiglu_ffn_single(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    x: &[f32],
    normed_scratch: &mut [f32],
    gate_scratch: &mut [f32],
    up_scratch: &mut [f32],
    proj: &mut [f32],
    layer: &LlamaLayerWeights,
    rms_eps: f32,
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.fused_swiglu_ffn(backend, weights, x, layer, rms_eps, proj);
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
    for (g, &u) in gate_scratch.iter_mut().zip(up_scratch.iter()) {
        *g = silu(*g) * u;
    }
    gpu.matvec_quant(
        layer.ffn_down.qtype,
        layer.ffn_down.range.start,
        layer.ffn_down.out_rows,
        layer.ffn_down.in_cols,
        gate_scratch,
        proj,
    )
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
    layer: &LlamaLayerWeights,
    q_b: &mut [f32],
    k_b: &mut [f32],
    v_b: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_qkv_batch(backend, weights, batch_size, normed_b, layer, q_b, k_b, v_b);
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

fn gpu_matvec_attn_output_batch(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    batch_size: usize,
    attn_ctx_b: &[f32],
    attn_output: &MatrixRef,
    proj_b: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_attn_output_batch(
            backend,
            weights,
            batch_size,
            attn_ctx_b,
            attn_output,
            proj_b,
        );
    }
    gpu.matvec_quant_multi_token(
        attn_output.qtype,
        attn_output.range.start,
        attn_output.out_rows,
        attn_output.in_cols,
        batch_size,
        &attn_ctx_b[..batch_size * attn_output.in_cols],
        &mut proj_b[..batch_size * attn_output.out_rows],
    )
}

#[allow(clippy::too_many_arguments)]
fn gpu_swiglu_ffn_batch(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    batch_size: usize,
    normed_b: &[f32],
    layer: &LlamaLayerWeights,
    gate_b: &mut [f32],
    up_b: &mut [f32],
    proj_b: &mut [f32],
) -> Result<()> {
    let n_embd = layer.ffn_gate.in_cols;
    let n_ff = layer.ffn_gate.out_rows;
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.fused_swiglu_ffn_batch(backend, weights, batch_size, normed_b, layer, proj_b);
    }
    let x_used = &normed_b[..batch_size * n_embd];
    let ffn_elems = batch_size * n_ff;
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
    for (g, &u) in gate_b[..ffn_elems].iter_mut().zip(up_b[..ffn_elems].iter()) {
        *g = silu(*g) * u;
    }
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

fn resolve_gpu_min_batch_ops() -> usize {
    for var in ["SELFWARE_METAL_MIN_OPS", "SELFWARE_GPU_MIN_OPS"] {
        if let Ok(raw) = std::env::var(var) {
            if let Ok(n) = raw.trim().parse::<usize>() {
                return n;
            }
        }
    }
    DEFAULT_GPU_MIN_BATCH_OPS
}

/// Exact causal (full or SWA) GQA attention for one token at `pos`, backed by
/// [`KvCache::flash_attention_head`] with O(1) working memory and O(1) FWHT
/// for [`KvPrecision::RotatedQ4_0`].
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

    for h in 0..n_head {
        let kv_h = h / gqa_group;
        let q_head = &q[h * head_dim_k..(h + 1) * head_dim_k];
        let out_head = &mut attn_ctx[h * head_dim_v..(h + 1) * head_dim_v];
        kv_cache.flash_attention_head(
            layer_idx,
            valid_range.clone(),
            kv_h,
            q_head,
            attn_scale,
            None,
            out_head,
            kv_head_scratch,
            isa,
        )?;
    }
    Ok(())
}

// ============================================================================
// Pure-Rust Llama / Qwen2 / Qwen3 / Mistral Neural Inference Engine
// ============================================================================

/// Pure-Rust in-process causal LLM engine (`EngineKind::InProcessRust`) for
/// standard transformer GGUF architectures: `llama`, `qwen2`, `qwen3`, and
/// `mistral`.
pub struct NativeLlamaEngine {
    // SAFETY: Rust drops struct fields strictly top-to-bottom:
    // 1. `metal_scratch` drops all owned `MTLBuffer` handles BEFORE `gpu`
    //    releases `MetalComputeBackend`'s `MTLCommandQueue` / `MTLDevice`.
    // 2. `gpu` MUST be declared strictly BEFORE `gguf` so `GpuComputeExecutor`'s
    //    zero-copy weight mapping (`MetalWeightRegion` / `AmdWeightBacking::Uma`)
    //    is released BEFORE `GgufModelFile` unmaps the backing `mmap`.
    metal_scratch: Option<MetalScratchBuffers>,
    gpu: Option<GpuComputeExecutor>,
    gguf: GgufModelFile,
    model_id: String,
    config: LlamaConfig,
    tokenizer: GgufTokenizer,
    stop_token_ids: Vec<u32>,
    cpu_isa: CpuIsa,
    num_threads: usize,
    gpu_min_batch_ops: usize,
    gpu_dispatches_any: bool,
    gpu_runtime_fallback: AtomicBool,
    gpu_fallback_warned: bool,
    token_embd: MatrixRef,
    output_weight: MatrixRef,
    output_norm: Vec<f32>,
    layers: Vec<LlamaLayerWeights>,
    kv_cache: KvCache,
    cached_prompt_tokens: Vec<u32>,
    prefix_checkpoints: Vec<KvPrefixCheckpoint>,
    token_cache: IncrementalTokenState,
    inv_freq: Vec<f64>,
    rope_cache: RopeTableCache,
    scratch: ScratchBuffers,
    prefill_scratch: PrefillBatchScratch,
    last_prefill_batches_executed: usize,
    #[cfg(test)]
    on_prefill_batch_complete: Option<Box<dyn FnMut(usize) + Send>>,
}

impl NativeLlamaEngine {
    /// Load and memory-map a `llama` / `qwen2` / `qwen3` / `mistral` GGUF
    /// model from `path` with a lazily paged `Q8_0` quantized KV cache sized
    /// up to `max_context` tokens.
    pub fn load(path: &Path, max_context: usize) -> Result<Self> {
        Self::load_with_kv(path, max_context, Some(KvPrecision::Q8_0))
    }

    /// Load and memory-map a `llama` / `qwen2` / `qwen3` / `mistral` GGUF
    /// model from `path` with an explicit or hardware-adaptive (`None`) KV
    /// cache precision and safe context budget.
    pub fn load_with_kv(
        path: &Path,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
    ) -> Result<Self> {
        Self::load_with_kv_opts(path, max_context, kv_precision, true)
    }

    pub fn load_with_kv_opts(
        path: &Path,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        context_explicit: bool,
    ) -> Result<Self> {
        let gguf = GgufModelFile::open(path)?;
        let mut engine =
            Self::from_gguf_with_kv_opts(gguf, max_context, kv_precision, context_explicit)?;
        if engine.model_id == engine.config.architecture {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                if !stem.is_empty() {
                    engine.model_id = stem.to_string();
                }
            }
        }
        Ok(engine)
    }

    /// Build a [`NativeLlamaEngine`] from an already-parsed [`GgufModelFile`]
    /// using a lazily paged `Q8_0` quantized KV cache.
    pub fn from_gguf(gguf: GgufModelFile, max_context: usize) -> Result<Self> {
        Self::from_gguf_with_kv(gguf, max_context, Some(KvPrecision::Q8_0))
    }

    /// Build a [`NativeLlamaEngine`] from an already-parsed [`GgufModelFile`]
    /// with an explicit or hardware-adaptive (`None`) [`KvPrecision`].
    ///
    /// When `kv_precision` is `None`, queries [`probe_hardware`] and
    /// [`resolve_auto_kv_plan_with_provenance`] to select `Q8_0` or step down
    /// to 4-bit [`KvPrecision::RotatedQ4_0`] and cap `max_context` on tight RAM
    /// (unless `context_explicit` is `true`).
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
        Self::from_gguf_with_kv_and_device_inner(
            gguf,
            max_context,
            kv_precision,
            ComputeDevicePreference::resolve(None),
            resolve_gpu_min_batch_ops(),
            context_explicit,
        )
    }

    /// Build a [`NativeLlamaEngine`] with explicit compute device preference
    /// and GPU dispatch op-count threshold.
    pub fn from_gguf_with_kv_and_device(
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
            false,
        )
    }

    fn from_gguf_with_kv_and_device_inner(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        device_pref: ComputeDevicePreference,
        gpu_min_batch_ops: usize,
        context_explicit: bool,
    ) -> Result<Self> {
        if max_context == 0 {
            anyhow::bail!("llama requested max_context must be > 0 (got 0)");
        }
        let mut config = LlamaConfig::from_gguf(&gguf, max_context)?;
        if let Some(train) = config.context_length_train {
            if max_context > train {
                if context_explicit {
                    anyhow::bail!(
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
        let tokenizer = gguf.load_tokenizer()?;
        let stop_token_ids = collect_stop_token_ids(&tokenizer);
        let cpu_isa = detect_cpu_isa();

        let token_embd =
            MatrixRef::resolve(&gguf, "token_embd.weight", config.n_embd, config.vocab_size)?;
        let output_weight = if gguf.has_tensor("output.weight") {
            MatrixRef::resolve(&gguf, "output.weight", config.n_embd, config.vocab_size)?
        } else {
            token_embd.clone()
        };
        let output_norm = load_1d_f32(&gguf, "output_norm.weight", config.n_embd)?;

        let q_out = config.n_head * config.head_dim_k;
        let k_out = config.n_head_kv * config.head_dim_k;
        let v_out = config.n_head_kv * config.head_dim_v;
        let o_in = config.n_head * config.head_dim_v;

        let mut layers = Vec::with_capacity(config.n_layers);
        let mut layer_specs = Vec::with_capacity(config.n_layers);

        for l in 0..config.n_layers {
            let attn_norm =
                load_1d_f32(&gguf, &format!("blk.{l}.attn_norm.weight"), config.n_embd)?;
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
            let attn_q_bias = load_optional_1d_f32(&gguf, &format!("blk.{l}.attn_q.bias"), q_out)?;
            let attn_k_bias = load_optional_1d_f32(&gguf, &format!("blk.{l}.attn_k.bias"), k_out)?;
            let attn_v_bias = load_optional_1d_f32(&gguf, &format!("blk.{l}.attn_v.bias"), v_out)?;
            let attn_q_norm = load_optional_1d_f32(
                &gguf,
                &format!("blk.{l}.attn_q_norm.weight"),
                config.head_dim_k,
            )?;
            let attn_k_norm = load_optional_1d_f32(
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
            let attn_output_bias =
                load_optional_1d_f32(&gguf, &format!("blk.{l}.attn_output.bias"), config.n_embd)?;
            let ffn_norm = load_1d_f32(&gguf, &format!("blk.{l}.ffn_norm.weight"), config.n_embd)?;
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

            layers.push(LlamaLayerWeights {
                attn_norm,
                attn_q,
                attn_k,
                attn_v,
                attn_q_bias,
                attn_k_bias,
                attn_v_bias,
                attn_q_norm,
                attn_k_norm,
                attn_output,
                attn_output_bias,
                ffn_norm,
                ffn_gate,
                ffn_up,
                ffn_down,
            });

            if let Some(window) = config.sliding_window {
                layer_specs.push(KvLayerSpec::sliding_window(
                    l,
                    config.n_head_kv,
                    config.head_dim_k,
                    window,
                ));
            } else {
                layer_specs.push(KvLayerSpec::full_attention(
                    l,
                    config.n_head_kv,
                    config.head_dim_k,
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
                    tracing::warn!(
                        arch = %config.architecture,
                        "NativeLlamaEngine explicit KV sizing: {reason}"
                    );
                }
                (explicit, capped_ctx)
            }
            None => {
                let avail_mb = measured_available_ram_mb_for_auto_kv(&hw)?;
                let auto = resolve_auto_kv_plan_with_provenance(
                    avail_mb,
                    weight_bytes,
                    gguf.is_mmap(),
                    &layer_specs,
                    config.max_context,
                    context_explicit,
                )?;
                if auto.mmap_streaming_fallback || auto.effective_context < config.max_context {
                    tracing::warn!(
                        arch = %config.architecture,
                        "NativeLlamaEngine KV auto-sizing: {}",
                        auto.reason
                    );
                }
                (auto.precision, auto.effective_context)
            }
        };
        config.max_context = effective_context;
        let kv_cache = KvCache::new(layer_specs, config.max_context, chosen_precision)?;

        let half_rope = config.rope_dim / 2;
        let rope_dim_f = config.rope_dim as f64;
        let base = f64::from(config.rope_freq_base);
        let scale = 1.0 / f64::from(config.rope_scaling_factor);

        let rope_factors = if gguf.has_tensor("rope_freqs.weight") {
            let factors = load_1d_f32(&gguf, "rope_freqs.weight", half_rope)?;
            for (idx, &f) in factors.iter().enumerate() {
                ensure!(
                    f.is_finite() && f > 0.0,
                    "rope_freqs.weight[{idx}] must be finite and positive, got {f}"
                );
            }
            Some(factors)
        } else {
            None
        };

        let inv_freq: Vec<f64> = (0..half_rope)
            .map(|i| {
                let raw = scale * base.powf(-(2.0 * i as f64) / rope_dim_f);
                match &rope_factors {
                    Some(factors) => raw / f64::from(factors[i]),
                    None => raw,
                }
            })
            .collect();

        let rope_cache = RopeTableCache::new(
            half_rope,
            config.max_context.min(DEFAULT_ROPE_CACHE_MAX_POS),
        );

        let num_threads = resolve_native_thread_count(&config);
        let scratch = ScratchBuffers::new(&config, kv_cache.required_scratch_len());
        let prefill_scratch = PrefillBatchScratch::new();
        let model_id = config
            .model_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&config.architecture)
            .to_string();

        // Initialize unified GPU executor last so earlier validation failures
        // avoid device/shader setup and drop order (`metal_scratch` -> `gpu` -> `gguf`)
        // is guaranteed.
        //
        // SAFETY: `metal_scratch` and `gpu` are stored strictly BEFORE `gguf`
        // in `NativeLlamaEngine`, so all owned `MTLBuffer`s and zero-copy UMA
        // weight mappings over `gguf.raw_bytes()` drop before `gguf` unmaps the
        // backing `mmap`. Any early `?` error below drops `gpu` while `gguf` is
        // still live.
        let gpu = unsafe {
            GpuComputeExecutor::try_open_for_weights_with_props(
                device_pref,
                gguf.raw_bytes(),
                gguf.weight_memory_properties(),
            )?
        };

        let gpu_dispatches_any = gpu.as_ref().is_some_and(|exec| {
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

        let metal_scratch = if gpu_dispatches_any {
            if let Some((backend, _)) = gpu.as_ref().and_then(GpuComputeExecutor::as_metal) {
                match MetalScratchBuffers::new(backend, &config) {
                    Ok(ms) => Some(ms),
                    Err(err) => {
                        if device_pref == ComputeDevicePreference::Metal {
                            return Err(err).context(
                                "failed to allocate Metal shared scratch buffers for NativeLlamaEngine",
                            );
                        }
                        tracing::warn!(
                            error = %err,
                            arch = %config.architecture,
                            "Metal scratch buffer allocation failed; using per-call staging"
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

        if let Some(exec) = &gpu {
            tracing::info!(
                arch = %config.architecture,
                backend = %exec.kind(),
                gpu = %exec.device_name(),
                zero_copy = exec.is_zero_copy(),
                min_batch_ops = gpu_min_batch_ops,
                dispatches_any = gpu_dispatches_any,
                "initialized GPU compute executor for NativeLlamaEngine"
            );
        }

        Ok(Self {
            metal_scratch,
            gpu,
            gguf,
            model_id,
            config,
            tokenizer,
            stop_token_ids,
            cpu_isa,
            num_threads,
            gpu_min_batch_ops,
            gpu_dispatches_any,
            gpu_runtime_fallback: AtomicBool::new(false),
            gpu_fallback_warned: false,
            token_embd,
            output_weight,
            output_norm,
            layers,
            kv_cache,
            cached_prompt_tokens: Vec::new(),
            prefix_checkpoints: Vec::new(),
            token_cache: IncrementalTokenState::default(),
            inv_freq,
            rope_cache,
            scratch,
            prefill_scratch,
            last_prefill_batches_executed: 0,
            #[cfg(test)]
            on_prefill_batch_complete: None,
        })
    }

    pub fn config(&self) -> &LlamaConfig {
        &self.config
    }

    pub fn tokenizer(&self) -> &GgufTokenizer {
        &self.tokenizer
    }

    pub fn cpu_isa(&self) -> CpuIsa {
        self.cpu_isa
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
        if self.gpu_dispatches_any {
            if let Some(gpu) = &self.gpu {
                if !gpu.has_runtime_fallback() {
                    return gpu.kind();
                }
            }
        }
        ComputeBackendKind::CpuSimd
    }

    /// Model display/catalog identifier parsed from `general.name` (or file stem).
    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    /// Canonical lowercase GGUF architecture (`"llama"`, `"qwen2"`, `"qwen3"`, `"mistral"`).
    pub fn architecture(&self) -> &str {
        &self.config.architecture
    }

    /// Active maximum context window in tokens for this engine instance.
    pub fn max_context(&self) -> usize {
        self.config.max_context
    }

    /// Measured runtime telemetry for the paged, quantized KV cache.
    pub fn kv_stats(&self) -> KvCacheStats {
        self.kv_cache.stats()
    }

    /// Total heap bytes currently allocated for KV-cache storage across all layers.
    pub fn kv_cache_bytes(&self) -> usize {
        self.kv_stats().allocated_bytes
    }

    /// Whether this engine supports multi-turn KV prefix reuse across requests.
    pub fn supports_prefix_cache(&self) -> bool {
        true
    }

    /// Number of tokens currently retained in the live KV prefix cache
    /// (always matching `kv_stats().seq_len` when synchronized).
    pub fn cached_prefix_len(&self) -> usize {
        if self.cached_prompt_tokens.len() == self.kv_cache.seq_len() {
            self.cached_prompt_tokens.len()
        } else {
            0
        }
    }

    /// Clear all KV-cache state, invalidate prefix checkpoints, and reclaim
    /// allocated CPU KV pages back to 0 bytes.
    pub fn reset_kv(&mut self) {
        self.kv_cache.clear();
        self.kv_cache.shrink_to_fit();
        self.cached_prompt_tokens.clear();
        self.prefix_checkpoints.clear();
        self.token_cache.clear();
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

    /// Recognized end-of-generation stop token IDs (`eos_id`, `<|eot_id|>`,
    /// `<|im_end|>`, `</s>`, etc.).
    pub fn stop_token_ids(&self) -> &[u32] {
        &self.stop_token_ids
    }

    #[inline]
    fn is_stop_token(&self, token_id: u32, extra_stops: &[u32]) -> bool {
        self.tokenizer.is_eog(token_id)
            || self.stop_token_ids.contains(&token_id)
            || extra_stops.contains(&token_id)
    }

    fn store_prefix_checkpoint(&mut self, ckpt: KvPrefixCheckpoint) {
        let seq_len = ckpt.seq_len();
        self.prefix_checkpoints.retain(|c| c.seq_len() != seq_len);
        if self.prefix_checkpoints.len() >= MAX_PREFIX_CHECKPOINTS {
            self.prefix_checkpoints.remove(0);
        }
        self.prefix_checkpoints.push(ckpt);
    }

    fn find_best_checkpoint(
        &self,
        prompt_ids: &[u32],
        max_reuse: usize,
    ) -> Option<KvPrefixCheckpoint> {
        self.prefix_checkpoints
            .iter()
            .filter(|ckpt| {
                let c_len = ckpt.seq_len();
                c_len > 0
                    && c_len <= max_reuse
                    && ckpt.token_hash() == KvPrefixCheckpoint::hash_token_ids(&prompt_ids[..c_len])
            })
            .max_by_key(|ckpt| ckpt.seq_len())
            .cloned()
    }

    /// Run one autoregressive forward step for `token_id` at sequence position
    /// `pos` and return the final vocabulary logits slice.
    pub fn forward_logits(&mut self, token_id: u32, pos: usize) -> Result<&[f32]> {
        self.cached_prompt_tokens.clear();
        self.prefix_checkpoints.clear();
        self.token_cache.clear();
        if pos == 0 {
            self.kv_cache.clear();
        }
        self.forward_step(token_id, pos, true)?;
        Ok(&self.scratch.logits)
    }

    fn compute_final_logits(&mut self) -> Result<()> {
        let raw_file = self.gguf.raw_bytes();
        let rms_eps = self.config.rms_eps;
        let isa = self.cpu_isa;
        let num_threads = self.num_threads;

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
                            &self.config.architecture,
                            "output_weight",
                            &err,
                        );
                        self.gpu_dispatches_any = false;
                    }
                }
            }
        }
        if !done_on_gpu {
            rms_norm_into(
                &self.scratch.x,
                &self.output_norm,
                rms_eps,
                &mut self.scratch.normed,
            );
            if !self.scratch.normed.iter().all(|v| v.is_finite()) {
                self.scratch.logits.fill(f32::NAN);
                return Ok(());
            }
            cpu_matvec_single(
                raw_file,
                &self.output_weight,
                &self.scratch.normed,
                &mut self.scratch.logits,
                isa,
                num_threads,
            )?;
        }
        Ok(())
    }

    fn forward_step(&mut self, token_id: u32, pos: usize, compute_logits: bool) -> Result<()> {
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

        let raw_file = self.gguf.raw_bytes();
        let n_head = self.config.n_head;
        let n_head_kv = self.config.n_head_kv;
        let head_dim_k = self.config.head_dim_k;
        let head_dim_v = self.config.head_dim_v;
        let rms_eps = self.config.rms_eps;
        let rope_style = self.config.rope_style;
        let attn_scale = 1.0f32 / (head_dim_k as f32).sqrt();
        let isa = self.cpu_isa;
        let num_threads = self.num_threads;

        // 1. Token embedding lookup (standard unscaled lookup).
        let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
        let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
        dequantize_row(self.token_embd.qtype, emb_row, &mut self.scratch.x)?;

        // Precompute/cache RoPE cos/sin once per position across all layers.
        if !self.rope_cache.ensure_pos_standard(pos, &self.inv_freq) {
            let pos_f = pos as f64;
            for (i, &inv_f) in self.inv_freq.iter().enumerate() {
                let (s, c) = (pos_f * inv_f).sin_cos();
                self.scratch.rope_sin[i] = s as f32;
                self.scratch.rope_cos[i] = c as f32;
            }
        }

        // 2. Transformer blocks 0..n_layers.
        for l in 0..self.config.n_layers {
            let layer = &self.layers[l];

            // 2a. Pre-attention RMSNorm + Q/K/V projections (GPU with clean CPU fallback).
            let qkv_on_gpu = self.gpu_dispatches_any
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
                                &self.config.architecture,
                                "attn_qkv",
                                &err,
                            );
                            self.gpu_dispatches_any = false;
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
                cpu_matvec_single(
                    raw_file,
                    &layer.attn_q,
                    &self.scratch.normed,
                    &mut self.scratch.q,
                    isa,
                    num_threads,
                )?;
                cpu_matvec_single(
                    raw_file,
                    &layer.attn_k,
                    &self.scratch.normed,
                    &mut self.scratch.k,
                    isa,
                    num_threads,
                )?;
                cpu_matvec_single(
                    raw_file,
                    &layer.attn_v,
                    &self.scratch.normed,
                    &mut self.scratch.v,
                    isa,
                    num_threads,
                )?;
            }

            // Optional QKV projection biases (Qwen2).
            if let Some(ref b) = layer.attn_q_bias {
                add_bias_inplace(&mut self.scratch.q, b);
            }
            if let Some(ref b) = layer.attn_k_bias {
                add_bias_inplace(&mut self.scratch.k, b);
            }
            if let Some(ref b) = layer.attn_v_bias {
                add_bias_inplace(&mut self.scratch.v, b);
            }

            // 2b. Optional per-head Q/K RMSNorm (Qwen3) + Interleaved/NeoX RoPE.
            let (rope_cos, rope_sin) = self
                .rope_cache
                .get(pos)
                .unwrap_or((&self.scratch.rope_cos[..], &self.scratch.rope_sin[..]));
            for h in 0..n_head {
                let qh = &mut self.scratch.q[h * head_dim_k..(h + 1) * head_dim_k];
                if let Some(ref q_norm) = layer.attn_q_norm {
                    rms_norm_inplace(qh, q_norm, rms_eps);
                }
                apply_rope_inplace(qh, rope_cos, rope_sin, rope_style);
            }
            for kh in 0..n_head_kv {
                let k_slice = &mut self.scratch.k[kh * head_dim_k..(kh + 1) * head_dim_k];
                if let Some(ref k_norm) = layer.attn_k_norm {
                    rms_norm_inplace(k_slice, k_norm, rms_eps);
                }
                apply_rope_inplace(k_slice, rope_cos, rope_sin, rope_style);
            }

            // 2c. Append (K, V) into paged quantized KV cache and run causal
            // FlashAttention-2 (Full or SWA).
            compute_causal_attention_token(
                &mut self.kv_cache,
                l,
                pos,
                n_head,
                n_head_kv,
                head_dim_k,
                head_dim_v,
                attn_scale,
                isa,
                &self.scratch.q,
                &self.scratch.k,
                &self.scratch.v,
                &mut self.scratch.kv_head_scratch,
                &mut self.scratch.attn_ctx,
            )?;

            // 2d. Output projection + residual add.
            let attn_out_on_gpu = self.gpu_dispatches_any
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
                        &layer.attn_output,
                        &mut self.scratch.proj,
                    ) {
                        Ok(()) => attn_out_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                gpu,
                                &self.gpu_runtime_fallback,
                                &mut self.gpu_fallback_warned,
                                &self.config.architecture,
                                "attn_output",
                                &err,
                            );
                            self.gpu_dispatches_any = false;
                        }
                    }
                }
            }
            if !attn_out_done {
                cpu_matvec_single(
                    raw_file,
                    &layer.attn_output,
                    &self.scratch.attn_ctx,
                    &mut self.scratch.proj,
                    isa,
                    num_threads,
                )?;
            }
            if let Some(ref b) = layer.attn_output_bias {
                add_bias_inplace(&mut self.scratch.proj, b);
            }
            for (dst, &delta) in self.scratch.x.iter_mut().zip(self.scratch.proj.iter()) {
                *dst += delta;
            }

            // 2e. Pre-FFN RMSNorm + SwiGLU FFN + residual add.
            let ffn_on_gpu = self.gpu_dispatches_any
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
                    match gpu_swiglu_ffn_single(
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
                                &self.config.architecture,
                                "swiglu_ffn",
                                &err,
                            );
                            self.gpu_dispatches_any = false;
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
                cpu_matvec_single(
                    raw_file,
                    &layer.ffn_gate,
                    &self.scratch.normed,
                    &mut self.scratch.gate,
                    isa,
                    num_threads,
                )?;
                cpu_matvec_single(
                    raw_file,
                    &layer.ffn_up,
                    &self.scratch.normed,
                    &mut self.scratch.up,
                    isa,
                    num_threads,
                )?;
                for (g, &u) in self.scratch.gate.iter_mut().zip(self.scratch.up.iter()) {
                    *g = silu(*g) * u;
                }
                cpu_matvec_single(
                    raw_file,
                    &layer.ffn_down,
                    &self.scratch.gate,
                    &mut self.scratch.proj,
                    isa,
                    num_threads,
                )?;
            }
            for (dst, &delta) in self.scratch.x.iter_mut().zip(self.scratch.proj.iter()) {
                *dst += delta;
            }
        }

        // 3. Final RMSNorm + output projection (skipped on non-final prefill tokens).
        if compute_logits {
            self.compute_final_logits()?;
        }

        Ok(())
    }

    /// Micro-batched multi-token prompt prefill (`B >= 2`) over consecutive
    /// positions `start_pos..start_pos + token_ids.len()`.
    ///
    /// Batches Q/K/V, output projection, and SwiGLU FFN across all `B` tokens
    /// simultaneously while executing QK-norm + RoPE + KV append + causal
    /// FlashAttention-2 strictly in causal order so outputs match step-by-step
    /// execution (including across SWA ring wrap boundaries).
    fn forward_prefill_batch(
        &mut self,
        token_ids: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
    ) -> Result<()> {
        let batch_size = token_ids.len();
        if batch_size == 0 {
            return Ok(());
        }
        if batch_size == 1 {
            return self.forward_step(token_ids[0], start_pos, compute_last_logits);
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
        let rope_style = self.config.rope_style;
        let attn_scale = 1.0f32 / (head_dim_k as f32).sqrt();
        let isa = self.cpu_isa;
        let num_threads = self.num_threads;

        // 1. Token embedding lookup for all B tokens.
        for (t, &tok) in token_ids.iter().enumerate() {
            let tok_idx = tok as usize;
            let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
            let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
            let dst = &mut self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
            dequantize_row(self.token_embd.qtype, emb_row, dst)?;
        }

        // Precompute/cache RoPE cos/sin for all B positions once.
        for t in 0..batch_size {
            let pos = start_pos + t;
            if !self.rope_cache.ensure_pos_standard(pos, &self.inv_freq) {
                let pos_f = pos as f64;
                let base = t * half_rope;
                for (i, &inv_f) in self.inv_freq.iter().enumerate() {
                    let (s, c) = (pos_f * inv_f).sin_cos();
                    self.prefill_scratch.rope_sin[base + i] = s as f32;
                    self.prefill_scratch.rope_cos[base + i] = c as f32;
                }
            }
        }

        // 2. Transformer blocks 0..n_layers.
        for l in 0..self.config.n_layers {
            let layer = &self.layers[l];

            // 2a. Pre-attention RMSNorm + batched Q/K/V projections.
            for t in 0..batch_size {
                let x_t = &self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
                let norm_t = &mut self.prefill_scratch.normed[t * n_embd..(t + 1) * n_embd];
                rms_norm_into(x_t, &layer.attn_norm, rms_eps, norm_t);
            }

            let qkv_on_gpu = self.gpu_dispatches_any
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
                                &self.config.architecture,
                                "attn_qkv_batch",
                                &err,
                            );
                            self.gpu_dispatches_any = false;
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
            }

            // 2b & 2c. Strictly causal per-token biases + Q/K norm + RoPE + KV append + FlashAttention-2.
            for t in 0..batch_size {
                let pos = start_pos + t;
                let rope_base = t * half_rope;
                let (rope_cos, rope_sin) = self.rope_cache.get(pos).unwrap_or((
                    &self.prefill_scratch.rope_cos[rope_base..rope_base + half_rope],
                    &self.prefill_scratch.rope_sin[rope_base..rope_base + half_rope],
                ));

                let q_t = &mut self.prefill_scratch.q[t * q_dim..(t + 1) * q_dim];
                let k_t = &mut self.prefill_scratch.k[t * k_dim..(t + 1) * k_dim];
                let v_t = &mut self.prefill_scratch.v[t * v_dim..(t + 1) * v_dim];

                if let Some(ref b) = layer.attn_q_bias {
                    add_bias_inplace(q_t, b);
                }
                if let Some(ref b) = layer.attn_k_bias {
                    add_bias_inplace(k_t, b);
                }
                if let Some(ref b) = layer.attn_v_bias {
                    add_bias_inplace(v_t, b);
                }

                for h in 0..n_head {
                    let qh = &mut q_t[h * head_dim_k..(h + 1) * head_dim_k];
                    if let Some(ref q_norm) = layer.attn_q_norm {
                        rms_norm_inplace(qh, q_norm, rms_eps);
                    }
                    apply_rope_inplace(qh, rope_cos, rope_sin, rope_style);
                }
                for kh in 0..n_head_kv {
                    let k_slice = &mut k_t[kh * head_dim_k..(kh + 1) * head_dim_k];
                    if let Some(ref k_norm) = layer.attn_k_norm {
                        rms_norm_inplace(k_slice, k_norm, rms_eps);
                    }
                    apply_rope_inplace(k_slice, rope_cos, rope_sin, rope_style);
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
                    isa,
                    q_t,
                    k_t,
                    v_t,
                    &mut self.scratch.kv_head_scratch,
                    ctx_t,
                )?;
            }

            // 2d. Batched output projection + residual add.
            let attn_out_on_gpu = self.gpu_dispatches_any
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
                        &layer.attn_output,
                        &mut self.prefill_scratch.proj,
                    ) {
                        Ok(()) => attn_out_done = true,
                        Err(err) => {
                            record_gpu_fallback(
                                gpu,
                                &self.gpu_runtime_fallback,
                                &mut self.gpu_fallback_warned,
                                &self.config.architecture,
                                "attn_output_batch",
                                &err,
                            );
                            self.gpu_dispatches_any = false;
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
            }
            for t in 0..batch_size {
                let proj_t = &mut self.prefill_scratch.proj[t * n_embd..(t + 1) * n_embd];
                if let Some(ref b) = layer.attn_output_bias {
                    add_bias_inplace(proj_t, b);
                }
                let x_t = &mut self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
                for (dst, &delta) in x_t.iter_mut().zip(proj_t.iter()) {
                    *dst += delta;
                }
            }

            // 2e. Pre-FFN RMSNorm + batched SwiGLU FFN + residual add.
            for t in 0..batch_size {
                let x_t = &self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
                let norm_t = &mut self.prefill_scratch.normed[t * n_embd..(t + 1) * n_embd];
                rms_norm_into(x_t, &layer.ffn_norm, rms_eps, norm_t);
            }

            let ffn_on_gpu = self.gpu_dispatches_any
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
                    match gpu_swiglu_ffn_batch(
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
                                &self.config.architecture,
                                "swiglu_ffn_batch",
                                &err,
                            );
                            self.gpu_dispatches_any = false;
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
                let ffn_elems = batch_size * n_ff;
                for (g, &u) in self.prefill_scratch.gate[..ffn_elems]
                    .iter_mut()
                    .zip(self.prefill_scratch.up[..ffn_elems].iter())
                {
                    *g = silu(*g) * u;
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
            }
            for t in 0..batch_size {
                let proj_t = &self.prefill_scratch.proj[t * n_embd..(t + 1) * n_embd];
                let x_t = &mut self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
                for (dst, &delta) in x_t.iter_mut().zip(proj_t.iter()) {
                    *dst += delta;
                }
            }
        }

        // 3. Final RMSNorm + logits for ONLY the last token in the batch.
        if compute_last_logits {
            let last_start = (batch_size - 1) * n_embd;
            self.scratch
                .x
                .copy_from_slice(&self.prefill_scratch.xs[last_start..last_start + n_embd]);
            self.compute_final_logits()?;
        }

        Ok(())
    }

    fn prefill_tokens_cancellable(
        &mut self,
        token_ids: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
        cancel: Option<&std::sync::atomic::AtomicBool>,
    ) -> Result<()> {
        if token_ids.is_empty() {
            return Ok(());
        }
        let max_batch = if self.gpu_dispatches_any
            && self
                .gpu
                .as_ref()
                .is_some_and(|exec| exec.as_metal().is_some())
        {
            METAL_PREFILL_BATCH_SIZE
        } else {
            CPU_PREFILL_BATCH_SIZE
        };

        let mut offset = 0usize;
        while offset < token_ids.len() {
            if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire)) {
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
                self.forward_step(chunk[0], chunk_pos, compute_last_logits && is_last_chunk)?;
            } else {
                self.forward_prefill_batch(chunk, chunk_pos, compute_last_logits && is_last_chunk)?;
            }
            self.last_prefill_batches_executed += 1;
            #[cfg(test)]
            if let Some(ref mut hook) = self.on_prefill_batch_complete {
                hook(self.last_prefill_batches_executed);
            }
            offset += chunk_len;
        }
        if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed)) {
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
    pub fn generate_streaming<F>(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        on_token: F,
    ) -> Result<NativeGenResult>
    where
        F: FnMut(&str) -> bool,
    {
        self.generate_streaming_inner(prompt, opts, on_token, false)
            .map(|(res, _, _)| res)
    }

    /// Encode `prompt` and generate up to `opts.max_tokens` while reusing any
    /// matching leading token prefix already resident in the KV cache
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
        self.generate_streaming_inner(prompt, opts, on_token, true)
            .map(|(res, _, reused)| (res, reused))
    }

    fn generate_streaming_inner<F>(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        on_token: F,
        reuse_prefix: bool,
    ) -> Result<(NativeGenResult, &'static str, usize)>
    where
        F: FnMut(&str) -> bool,
    {
        self.generate_streaming_inner_cancellable(prompt, opts, on_token, reuse_prefix, None, None)
    }

    #[allow(clippy::type_complexity)]
    fn generate_streaming_inner_cancellable<F>(
        &mut self,
        prompt: &str,
        opts: &NativeGenOptions,
        mut on_token: F,
        reuse_prefix: bool,
        mut logit_mask: Option<&mut dyn FnMut(&mut [f32], Option<u32>)>,
        cancel: Option<&std::sync::atomic::AtomicBool>,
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
        let reuse_len = if reuse_prefix
            && self.cached_prompt_tokens.len() == self.kv_cache.seq_len()
        {
            let lcp = self
                .cached_prompt_tokens
                .iter()
                .zip(prompt_ids.iter())
                .take_while(|(a, b)| a == b)
                .count();
            // Always forward at least the final prompt token to compute fresh logits.
            let max_reuse = lcp.min(prompt_tokens.saturating_sub(1));
            if max_reuse > 0 && self.kv_cache.can_truncate_prefix_losslessly(max_reuse) {
                self.kv_cache.truncate(max_reuse);
                self.cached_prompt_tokens.truncate(max_reuse);
                self.prefix_checkpoints.retain(|c| c.seq_len() <= max_reuse);
                max_reuse
            } else if max_reuse > 0 {
                if let Some(ckpt) = self.find_best_checkpoint(&prompt_ids, max_reuse) {
                    match self.kv_cache.restore_prefix_checkpoint(&ckpt) {
                        Ok(()) => {
                            let restored = ckpt.seq_len();
                            self.cached_prompt_tokens.truncate(restored);
                            self.prefix_checkpoints.retain(|c| c.seq_len() <= restored);
                            restored
                        }
                        Err(err) => {
                            tracing::warn!(
                                error = %err,
                                arch = %self.config.architecture,
                                "NativeLlamaEngine KV prefix checkpoint restore failed; falling back to cold prefill"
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

        let prefill_tokens_run = prompt_tokens - reuse_len;
        let prefill_start = Instant::now();
        self.last_prefill_batches_executed = 0;
        if let Err(err) =
            self.prefill_tokens_cancellable(&prompt_ids[reuse_len..], reuse_len, true, cancel)
        {
            self.reset_kv();
            return Err(err);
        }
        self.cached_prompt_tokens
            .extend_from_slice(&prompt_ids[reuse_len..]);
        if let Some(state) = new_token_cache {
            self.token_cache = state;
        }
        debug_assert_eq!(self.cached_prompt_tokens.len(), prompt_tokens);
        debug_assert_eq!(self.cached_prompt_tokens.len(), self.kv_cache.seq_len());

        // Capture a compact SWA-ring checkpoint right after prompt prefill so
        // subsequent turns branching from this prompt restore SWA rings
        // bit-exact even after autoregressive decode wraps past `sliding_window`.
        if reuse_prefix && self.kv_cache.min_swa_window().is_some() {
            let hash = KvPrefixCheckpoint::hash_token_ids(&self.cached_prompt_tokens);
            let ckpt = self.kv_cache.capture_prefix_checkpoint_with_hash(hash);
            self.store_prefix_checkpoint(ckpt);
        }

        let prefill_ms = prefill_start.elapsed().as_secs_f64() * 1000.0;
        let prompt_tps = if prefill_ms > 0.0 {
            (prefill_tokens_run as f64) / (prefill_ms / 1000.0)
        } else {
            0.0
        };

        let mut generated_ids: Vec<u32> = Vec::with_capacity(opts.max_tokens);
        if opts.max_tokens == 0 {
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

        if let Some(mask) = logit_mask.as_deref_mut() {
            mask(&mut self.scratch.logits, None);
        }
        let mut next_tok = sample_logits_with_scratch(
            &self.scratch.logits,
            opts.temperature,
            opts.top_k,
            opts.top_p,
            &mut rng,
            &mut self.scratch.sampling,
        );
        if is_non_finite_logits_halt(next_tok) {
            let vocab_size = self.scratch.logits.len();
            self.reset_kv();
            return Err(non_finite_logits_fault(0, vocab_size));
        }
        let mut pos = prompt_tokens;
        let mut decoded_bytes: Vec<u8> = Vec::with_capacity(opts.max_tokens * 4);
        let mut emitted_bytes = 0usize;
        let mut callback_stopped = false;
        let mut hit_stop_token = false;

        let decode_start = Instant::now();
        let mut decode_steps = 0usize;

        while generated_ids.len() < opts.max_tokens {
            if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire)) {
                callback_stopped = true;
                break;
            }
            if self.is_stop_token(next_tok, &opts.stop_token_ids) {
                hit_stop_token = true;
                break;
            }
            generated_ids.push(next_tok);
            self.tokenizer.decode_token_bytes(
                next_tok,
                opts.include_special_tokens,
                &mut decoded_bytes,
            );
            if !emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, false, &mut on_token) {
                callback_stopped = true;
                break;
            }
            if cancel.is_some_and(|c| c.load(std::sync::atomic::Ordering::Acquire)) {
                callback_stopped = true;
                break;
            }
            if generated_ids.len() >= opts.max_tokens || pos >= self.config.max_context {
                break;
            }
            if let Err(err) = self.forward_step(next_tok, pos, true) {
                self.reset_kv();
                return Err(err);
            }
            self.cached_prompt_tokens.push(next_tok);
            decode_steps += 1;
            pos += 1;
            if let Some(mask) = logit_mask.as_deref_mut() {
                mask(&mut self.scratch.logits, Some(next_tok));
            }
            next_tok = sample_logits_with_scratch(
                &self.scratch.logits,
                opts.temperature,
                opts.top_k,
                opts.top_p,
                &mut rng,
                &mut self.scratch.sampling,
            );
            if is_non_finite_logits_halt(next_tok) {
                let vocab_size = self.scratch.logits.len();
                self.reset_kv();
                return Err(non_finite_logits_fault(decode_steps, vocab_size));
            }
        }
        debug_assert_eq!(self.cached_prompt_tokens.len(), self.kv_cache.seq_len());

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

impl NativeCausalModel for NativeLlamaEngine {
    fn model_id(&self) -> &str {
        self.model_id()
    }

    fn model_sha256(&self) -> Option<String> {
        Some(self.gguf.sha256_hex())
    }

    fn architecture(&self) -> &str {
        self.architecture()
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

    fn tokenizer(&self) -> Option<&GgufTokenizer> {
        Some(self.tokenizer())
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

    fn format_chat_prompt(&self, messages: &[NativeChatMessage], tools: Option<&Value>) -> String {
        format_chat_prompt_for_arch(self.architecture(), messages, tools)
    }

    #[allow(clippy::too_many_arguments)]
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
            self.generate_streaming_inner(prompt, &opts, on_piece, false)?;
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

    #[allow(clippy::too_many_arguments)]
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
            self.generate_streaming_inner(prompt, &opts, on_piece, true)?;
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

    fn reset_kv(&mut self) {
        self.reset_kv();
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
        grammar_mask: Option<&mut super::native_server::FunctionGemmaCallGrammarMask>,
        on_piece: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(NativeStreamResult, usize)> {
        if grammar_mask.is_some() {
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
        let outcome = self.generate_streaming_inner_cancellable(
            prompt,
            &opts,
            &mut wrapped_on_piece,
            reuse_prefix,
            None,
            Some(cancel),
        );
        let (res, finish_reason, reused) = outcome?;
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

// ============================================================================
// Pure-Rust Math Primitives, Stop Tokens & Deterministic Sampling
// ============================================================================

fn collect_stop_token_ids(tokenizer: &GgufTokenizer) -> Vec<u32> {
    let mut ids: Vec<u32> = Vec::with_capacity(tokenizer.eog_ids().len() + 6);
    ids.push(tokenizer.eos_id);
    for &id in tokenizer.eog_ids() {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    for (idx, tok) in tokenizer.tokens.iter().enumerate() {
        if matches!(
            tok.as_str(),
            "<|eot_id|>" | "<|im_end|>" | "<|end_of_text|>" | "<|endoftext|>" | "</s>" | "<eos>"
        ) {
            let id = idx as u32;
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
    }
    ids
}

fn resolve_native_thread_count(cfg: &LlamaConfig) -> usize {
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
        super::k_quants::detect_mobile_pcore_threads(
            super::quant_kernels::current_mobile_thermal_level(),
        )
    }
    #[cfg(not(any(target_os = "android", target_os = "ios", target_os = "macos")))]
    {
        super::k_quants::detect_physical_pcore_threads().clamp(1, 12)
    }
}

#[inline]
fn add_bias_inplace(dst: &mut [f32], bias: &[f32]) {
    for (d, &b) in dst.iter_mut().zip(bias.iter()) {
        *d += b;
    }
}

/// Standard RMSNorm (`out[i] = x[i] / sqrt(mean(x^2) + eps) * weight[i]`).
#[inline]
fn rms_norm_into(x: &[f32], weight: &[f32], eps: f32, out: &mut [f32]) {
    let mut sum_sq = 0.0f64;
    for &v in x {
        let vf = f64::from(v);
        sum_sq += vf * vf;
    }
    let inv_rms = (1.0 / (sum_sq / (x.len() as f64) + f64::from(eps)).sqrt()) as f32;
    for ((dst, &val), &w) in out.iter_mut().zip(x.iter()).zip(weight.iter()) {
        *dst = val * inv_rms * w;
    }
}

/// In-place standard RMSNorm (`x[i] = x[i] / sqrt(mean(x^2) + eps) * weight[i]`).
#[inline]
fn rms_norm_inplace(x: &mut [f32], weight: &[f32], eps: f32) {
    let mut sum_sq = 0.0f64;
    for &v in x.iter() {
        let vf = f64::from(v);
        sum_sq += vf * vf;
    }
    let inv_rms = (1.0 / (sum_sq / (x.len() as f64) + f64::from(eps)).sqrt()) as f32;
    for (val, &w) in x.iter_mut().zip(weight.iter()) {
        *val = *val * inv_rms * w;
    }
}

/// Apply either interleaved (`llama`/`mistral`: pairs `(2i, 2i+1)`) or NeoX
/// half-split (`qwen2`/`qwen3`: pairs `(i, i + half)`) RoPE in-place to a
/// single attention head vector.
///
/// Elements beyond `2 * cos.len()` remain untouched for partial RoPE.
#[inline]
fn apply_rope_inplace(head: &mut [f32], cos: &[f32], sin: &[f32], style: LlamaRopeStyle) {
    let half = cos.len();
    match style {
        LlamaRopeStyle::Interleaved => {
            for i in 0..half {
                let x0 = head[2 * i];
                let x1 = head[2 * i + 1];
                let c = cos[i];
                let s = sin[i];
                head[2 * i] = x0 * c - x1 * s;
                head[2 * i + 1] = x0 * s + x1 * c;
            }
        }
        LlamaRopeStyle::Neox => {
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
    }
}

/// Exact SiLU activation (`x / (1 + exp(-x))`) for SwiGLU FFN.
#[inline]
fn silu(x: f32) -> f32 {
    x / (1.0 + (-x).exp())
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

#[cfg(test)]
#[allow(dead_code)]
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

// ============================================================================
// Comprehensive Synthetic Micro-GGUF Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::super::gguf_loader::{TOKEN_TYPE_CONTROL, TOKEN_TYPE_NORMAL};
    use super::super::gguf_preflight::GGUF_MAGIC;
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

    fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
        assert_eq!(a.len(), b.len());
        let mut dot = 0.0f64;
        let mut na = 0.0f64;
        let mut nb = 0.0f64;
        for (&x, &y) in a.iter().zip(b.iter()) {
            dot += f64::from(x) * f64::from(y);
            na += f64::from(x) * f64::from(x);
            nb += f64::from(y) * f64::from(y);
        }
        if na == 0.0 || nb == 0.0 {
            0.0
        } else {
            dot / (na.sqrt() * nb.sqrt())
        }
    }

    struct MicroSpec<'a> {
        arch: &'a str,
        name: &'a str,
        n_layers: usize,
        n_embd: usize,
        n_ff: usize,
        n_head: usize,
        n_head_kv: usize,
        key_length: Option<usize>,
        rope_dim: Option<usize>,
        rope_freq_base: f32,
        sliding_window: Option<usize>,
        untied_output: bool,
        qkv_biases: bool,
        qk_norm: bool,
        use_q8_0_weights: bool,
        extra_stop_token: &'a str,
    }

    fn build_micro_gguf_bytes(spec: &MicroSpec<'_>) -> Vec<u8> {
        build_micro_gguf_bytes_with_ctx(spec, Some(64))
    }

    fn build_micro_gguf_bytes_with_ctx(
        spec: &MicroSpec<'_>,
        context_length: Option<u32>,
    ) -> Vec<u8> {
        const ALIGN: usize = 32;
        let head_dim = spec.key_length.unwrap_or(spec.n_embd / spec.n_head);
        let vocab_size = 32usize;

        let mut tokens = vec![
            "<pad>".to_string(),
            spec.extra_stop_token.to_string(),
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
        let arch = spec.arch;
        push_kv_str(&mut kv_buf, "general.architecture", arch);
        kv_count += 1;
        push_kv_str(&mut kv_buf, "general.name", spec.name);
        kv_count += 1;
        push_kv_u32(
            &mut kv_buf,
            &format!("{arch}.block_count"),
            spec.n_layers as u32,
        );
        kv_count += 1;
        if let Some(ctx) = context_length {
            push_kv_u32(&mut kv_buf, &format!("{arch}.context_length"), ctx);
            kv_count += 1;
        }
        push_kv_u32(
            &mut kv_buf,
            &format!("{arch}.embedding_length"),
            spec.n_embd as u32,
        );
        kv_count += 1;
        push_kv_u32(
            &mut kv_buf,
            &format!("{arch}.feed_forward_length"),
            spec.n_ff as u32,
        );
        kv_count += 1;
        push_kv_u32(
            &mut kv_buf,
            &format!("{arch}.attention.head_count"),
            spec.n_head as u32,
        );
        kv_count += 1;
        push_kv_u32(
            &mut kv_buf,
            &format!("{arch}.attention.head_count_kv"),
            spec.n_head_kv as u32,
        );
        kv_count += 1;
        if let Some(kl) = spec.key_length {
            push_kv_u32(
                &mut kv_buf,
                &format!("{arch}.attention.key_length"),
                kl as u32,
            );
            kv_count += 1;
        }
        if let Some(rd) = spec.rope_dim {
            push_kv_u32(
                &mut kv_buf,
                &format!("{arch}.rope.dimension_count"),
                rd as u32,
            );
            kv_count += 1;
        }
        push_kv_f32(
            &mut kv_buf,
            &format!("{arch}.rope.freq_base"),
            spec.rope_freq_base,
        );
        kv_count += 1;
        push_kv_f32(
            &mut kv_buf,
            &format!("{arch}.attention.layer_norm_rms_epsilon"),
            1e-5,
        );
        kv_count += 1;
        if let Some(sw) = spec.sliding_window {
            push_kv_u32(
                &mut kv_buf,
                &format!("{arch}.attention.sliding_window"),
                sw as u32,
            );
            kv_count += 1;
        }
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

        let make_mat = |rows: usize, cols: usize, seed: usize, scale: f32| -> (GgmlType, Vec<u8>) {
            // Scale by 1 / sqrt(cols) (Xavier variance) so synthetic models have
            // realistic logit/softmax dynamics rather than exploding activations.
            let xavier = scale / (cols as f32).sqrt();
            if spec.use_q8_0_weights && cols.is_multiple_of(32) {
                (GgmlType::Q8_0, encode_q8_0_matrix(rows, cols, seed, xavier))
            } else {
                (
                    GgmlType::F32,
                    encode_f32(&det_weights(rows * cols, seed, xavier)),
                )
            }
        };

        let mut tensors: Vec<(String, Vec<u64>, GgmlType, Vec<u8>)> = Vec::new();
        // Embeddings are looked up by row (not summed over `n_embd`), so keep
        // realistic unit-order embedding magnitude while projection weights use
        // Xavier / residual-branch scaling `scale / sqrt(in_cols)`.
        let (emb_qt, emb_bytes) = if spec.use_q8_0_weights && spec.n_embd.is_multiple_of(32) {
            (
                GgmlType::Q8_0,
                encode_q8_0_matrix(vocab_size, spec.n_embd, 1, 0.25),
            )
        } else {
            (
                GgmlType::F32,
                encode_f32(&det_weights(vocab_size * spec.n_embd, 1, 0.25)),
            )
        };
        tensors.push((
            "token_embd.weight".to_string(),
            vec![spec.n_embd as u64, vocab_size as u64],
            emb_qt,
            emb_bytes,
        ));
        if spec.untied_output {
            let (out_qt, out_bytes) = make_mat(vocab_size, spec.n_embd, 777, 1.0);
            tensors.push((
                "output.weight".to_string(),
                vec![spec.n_embd as u64, vocab_size as u64],
                out_qt,
                out_bytes,
            ));
        }
        tensors.push((
            "output_norm.weight".to_string(),
            vec![spec.n_embd as u64],
            GgmlType::F32,
            encode_f32(&vec![1.0f32; spec.n_embd]),
        ));

        let q_dim = spec.n_head * head_dim;
        let kv_dim = spec.n_head_kv * head_dim;

        for l in 0..spec.n_layers {
            let s = (l + 1) * 23;
            tensors.push((
                format!("blk.{l}.attn_norm.weight"),
                vec![spec.n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; spec.n_embd]),
            ));
            let (qt, qb) = make_mat(q_dim, spec.n_embd, s + 1, 1.0);
            tensors.push((
                format!("blk.{l}.attn_q.weight"),
                vec![spec.n_embd as u64, q_dim as u64],
                qt,
                qb,
            ));
            let (kt, kb) = make_mat(kv_dim, spec.n_embd, s + 2, 1.0);
            tensors.push((
                format!("blk.{l}.attn_k.weight"),
                vec![spec.n_embd as u64, kv_dim as u64],
                kt,
                kb,
            ));
            let (vt, vb) = make_mat(kv_dim, spec.n_embd, s + 3, 1.0);
            tensors.push((
                format!("blk.{l}.attn_v.weight"),
                vec![spec.n_embd as u64, kv_dim as u64],
                vt,
                vb,
            ));
            if spec.qkv_biases {
                tensors.push((
                    format!("blk.{l}.attn_q.bias"),
                    vec![q_dim as u64],
                    GgmlType::F32,
                    encode_f32(&det_weights(q_dim, s + 101, 0.12)),
                ));
                tensors.push((
                    format!("blk.{l}.attn_k.bias"),
                    vec![kv_dim as u64],
                    GgmlType::F32,
                    encode_f32(&det_weights(kv_dim, s + 102, 0.12)),
                ));
                tensors.push((
                    format!("blk.{l}.attn_v.bias"),
                    vec![kv_dim as u64],
                    GgmlType::F32,
                    encode_f32(&det_weights(kv_dim, s + 103, 0.12)),
                ));
            }
            if spec.qk_norm {
                let qn: Vec<f32> = (0..head_dim)
                    .map(|i| 0.8 + 0.4 * ((i % 7) as f32 / 6.0))
                    .collect();
                let kn: Vec<f32> = (0..head_dim)
                    .map(|i| 0.85 + 0.3 * ((i % 5) as f32 / 4.0))
                    .collect();
                tensors.push((
                    format!("blk.{l}.attn_q_norm.weight"),
                    vec![head_dim as u64],
                    GgmlType::F32,
                    encode_f32(&qn),
                ));
                tensors.push((
                    format!("blk.{l}.attn_k_norm.weight"),
                    vec![head_dim as u64],
                    GgmlType::F32,
                    encode_f32(&kn),
                ));
            }
            let (ot, ob) = make_mat(spec.n_embd, q_dim, s + 4, 0.5);
            tensors.push((
                format!("blk.{l}.attn_output.weight"),
                vec![q_dim as u64, spec.n_embd as u64],
                ot,
                ob,
            ));
            tensors.push((
                format!("blk.{l}.ffn_norm.weight"),
                vec![spec.n_embd as u64],
                GgmlType::F32,
                encode_f32(&vec![1.0f32; spec.n_embd]),
            ));
            let (gt, gb) = make_mat(spec.n_ff, spec.n_embd, s + 5, 1.0);
            tensors.push((
                format!("blk.{l}.ffn_gate.weight"),
                vec![spec.n_embd as u64, spec.n_ff as u64],
                gt,
                gb,
            ));
            let (ut, ub) = make_mat(spec.n_ff, spec.n_embd, s + 6, 1.0);
            tensors.push((
                format!("blk.{l}.ffn_up.weight"),
                vec![spec.n_embd as u64, spec.n_ff as u64],
                ut,
                ub,
            ));
            let (dt, db) = make_mat(spec.n_embd, spec.n_ff, s + 7, 0.5);
            tensors.push((
                format!("blk.{l}.ffn_down.weight"),
                vec![spec.n_ff as u64, spec.n_embd as u64],
                dt,
                db,
            ));
        }

        let mut offsets = Vec::with_capacity(tensors.len());
        let mut cursor = 0usize;
        for (_, _, _, bytes) in &tensors {
            let aligned = cursor.div_ceil(ALIGN) * ALIGN;
            offsets.push(aligned);
            cursor = aligned + bytes.len();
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
        for ((_, _, _, bytes), &off) in tensors.iter().zip(offsets.iter()) {
            let target = data_start + off;
            if out.len() < target {
                out.resize(target, 0);
            }
            out.extend_from_slice(bytes);
        }
        out
    }

    fn llama_spec() -> MicroSpec<'static> {
        MicroSpec {
            arch: "llama",
            name: "micro-llama3-test",
            n_layers: 2,
            n_embd: 64,
            n_ff: 128,
            n_head: 2,
            n_head_kv: 1,
            key_length: None,
            rope_dim: None,
            rope_freq_base: 500_000.0,
            sliding_window: None,
            untied_output: true,
            qkv_biases: false,
            qk_norm: false,
            use_q8_0_weights: true,
            extra_stop_token: "<|eot_id|>",
        }
    }

    fn qwen2_spec(qkv_biases: bool) -> MicroSpec<'static> {
        MicroSpec {
            arch: "qwen2",
            name: "micro-qwen2-test",
            n_layers: 2,
            n_embd: 64,
            n_ff: 128,
            n_head: 2,
            n_head_kv: 1,
            key_length: None,
            rope_dim: None,
            rope_freq_base: 1_000_000.0,
            sliding_window: None,
            untied_output: false,
            qkv_biases,
            qk_norm: false,
            use_q8_0_weights: true,
            extra_stop_token: "<|im_end|>",
        }
    }

    fn qwen3_spec(qk_norm: bool) -> MicroSpec<'static> {
        // Explicit key_length=64 with n_head=2 and n_embd=64 so
        // n_head * key_length = 128 != n_embd (matching Qwen3-0.6B geometry
        // with a realistic 64-dim FWHT head).
        MicroSpec {
            arch: "qwen3",
            name: "micro-qwen3-test",
            n_layers: 2,
            n_embd: 64,
            n_ff: 128,
            n_head: 2,
            n_head_kv: 1,
            key_length: Some(64),
            rope_dim: None,
            rope_freq_base: 1_000_000.0,
            sliding_window: None,
            untied_output: false,
            qkv_biases: false,
            qk_norm,
            use_q8_0_weights: true,
            extra_stop_token: "<|im_end|>",
        }
    }

    fn mistral_spec(sliding_window: Option<usize>) -> MicroSpec<'static> {
        MicroSpec {
            arch: "mistral",
            name: "micro-mistral-swa-test",
            n_layers: 2,
            n_embd: 64,
            n_ff: 128,
            n_head: 2,
            n_head_kv: 1,
            key_length: None,
            rope_dim: None,
            rope_freq_base: 10_000.0,
            sliding_window,
            untied_output: true,
            qkv_biases: false,
            qk_norm: false,
            use_q8_0_weights: true,
            extra_stop_token: "</s>",
        }
    }

    #[test]
    fn rope_interleaved_and_neox_rotate_expected_pairs_including_partial_rope() {
        let cos = [0.0f32, 1.0f32];
        let sin = [1.0f32, 0.0f32];

        // Interleaved (Llama/Mistral): pair 0 = (0,1) rotated by 90 deg, pair 1 = (2,3) identity,
        // trailing partial-RoPE dims [4, 5] untouched.
        let mut h_inter = [1.0f32, 2.0, 3.0, 4.0, 9.0, 10.0];
        apply_rope_inplace(&mut h_inter, &cos, &sin, LlamaRopeStyle::Interleaved);
        assert!((h_inter[0] - (-2.0)).abs() < 1e-6);
        assert!((h_inter[1] - 1.0).abs() < 1e-6);
        assert!((h_inter[2] - 3.0).abs() < 1e-6);
        assert!((h_inter[3] - 4.0).abs() < 1e-6);
        assert_eq!(h_inter[4], 9.0);
        assert_eq!(h_inter[5], 10.0);

        // NeoX (Qwen2/Qwen3): pair 0 = (0,2) rotated by 90 deg, pair 1 = (1,3) identity,
        // trailing partial-RoPE dims [4, 5] untouched.
        let mut h_neox = [1.0f32, 2.0, 3.0, 4.0, 9.0, 10.0];
        apply_rope_inplace(&mut h_neox, &cos, &sin, LlamaRopeStyle::Neox);
        assert!((h_neox[0] - (-3.0)).abs() < 1e-6);
        assert!((h_neox[2] - 1.0).abs() < 1e-6);
        assert!((h_neox[1] - 2.0).abs() < 1e-6);
        assert!((h_neox[3] - 4.0).abs() < 1e-6);
        assert_eq!(h_neox[4], 9.0);
        assert_eq!(h_neox[5], 10.0);
    }

    #[test]
    fn llama_micro_gguf_interleaved_rope_gqa_swiglu_untied_output() {
        let bytes = build_micro_gguf_bytes(&llama_spec());
        let gguf = GgufModelFile::from_bytes(bytes).unwrap();
        let mut engine = NativeLlamaEngine::from_gguf_with_kv_and_device(
            gguf,
            32,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_GPU_MIN_BATCH_OPS,
        )
        .unwrap();

        assert_eq!(engine.architecture(), "llama");
        assert_eq!(engine.model_id(), "micro-llama3-test");
        assert_eq!(engine.config().rope_style, LlamaRopeStyle::Interleaved);
        assert!(!engine.config().tied_embeddings);
        assert_eq!(engine.config().sliding_window, None);
        assert_eq!(engine.config().head_dim_k, 32);
        assert!(engine.stop_token_ids().contains(&1)); // <|eot_id|>

        // Verify batched prefill matches token-by-token step logits.
        let tokens = [2u32, 4, 5, 6, 7];
        for (pos, &tok) in tokens.iter().enumerate() {
            engine
                .forward_step(tok, pos, pos + 1 == tokens.len())
                .unwrap();
        }
        let step_logits = engine.scratch.logits.clone();
        assert!(step_logits.iter().all(|v| v.is_finite()));

        engine.reset_kv();
        engine.forward_prefill_batch(&tokens, 0, true).unwrap();
        let batch_logits = engine.scratch.logits.clone();
        let max_diff = step_logits
            .iter()
            .zip(batch_logits.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff < 1e-4,
            "llama batched prefill diverged from step-by-step: max_diff={max_diff}"
        );

        let opts = NativeGenOptions {
            max_tokens: 6,
            temperature: 0.0,
            ..Default::default()
        };
        let gen = engine.generate("abc", &opts).unwrap();
        assert_eq!(gen.engine_kind, EngineKind::InProcessRust);
        assert!(gen.prompt_tokens >= 3);
        assert!(!gen.token_ids.is_empty());
    }

    #[test]
    fn qwen2_micro_gguf_neox_rope_qkv_biases_and_tied_embeddings() {
        let bytes_biased = build_micro_gguf_bytes(&qwen2_spec(true));
        let bytes_nobias = build_micro_gguf_bytes(&qwen2_spec(false));

        let mut eng_biased = NativeLlamaEngine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(bytes_biased).unwrap(),
            32,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_GPU_MIN_BATCH_OPS,
        )
        .unwrap();
        let mut eng_nobias = NativeLlamaEngine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(bytes_nobias).unwrap(),
            32,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_GPU_MIN_BATCH_OPS,
        )
        .unwrap();

        assert_eq!(eng_biased.architecture(), "qwen2");
        assert_eq!(eng_biased.config().rope_style, LlamaRopeStyle::Neox);
        assert!(eng_biased.config().tied_embeddings);
        assert!(eng_biased.layers[0].attn_q_bias.is_some());
        assert!(eng_biased.layers[0].attn_k_bias.is_some());
        assert!(eng_biased.layers[0].attn_v_bias.is_some());

        let seq = [2u32, 4, 8, 9];
        for (pos, &tok) in seq.iter().enumerate() {
            eng_biased
                .forward_step(tok, pos, pos + 1 == seq.len())
                .unwrap();
            eng_nobias
                .forward_step(tok, pos, pos + 1 == seq.len())
                .unwrap();
        }
        let logits_biased = eng_biased.scratch.logits.clone();
        let logits_nobias = eng_nobias.scratch.logits.clone();

        let bias_effect = logits_biased
            .iter()
            .zip(logits_nobias.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            bias_effect > 1e-3,
            "Qwen2 QKV biases must measurably affect logits (got max_diff={bias_effect})"
        );

        // Batched prefill must also apply QKV biases identically to step-by-step.
        eng_biased.reset_kv();
        eng_biased.forward_prefill_batch(&seq, 0, true).unwrap();
        let max_diff = logits_biased
            .iter()
            .zip(eng_biased.scratch.logits.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff < 1e-4,
            "Qwen2 batched prefill must match step-by-step with QKV biases: max_diff={max_diff}"
        );
    }

    #[test]
    fn qwen3_micro_gguf_neox_rope_qk_norm_and_custom_key_length() {
        let bytes_norm = build_micro_gguf_bytes(&qwen3_spec(true));
        let bytes_plain = build_micro_gguf_bytes(&qwen3_spec(false));

        let mut eng_norm = NativeLlamaEngine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(bytes_norm).unwrap(),
            32,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_GPU_MIN_BATCH_OPS,
        )
        .unwrap();
        let mut eng_plain = NativeLlamaEngine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(bytes_plain).unwrap(),
            32,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_GPU_MIN_BATCH_OPS,
        )
        .unwrap();

        assert_eq!(eng_norm.architecture(), "qwen3");
        assert_eq!(eng_norm.config().rope_style, LlamaRopeStyle::Neox);
        assert_eq!(eng_norm.config().n_embd, 64);
        assert_eq!(eng_norm.config().n_head, 2);
        assert_eq!(eng_norm.config().n_head_kv, 1);
        assert_eq!(eng_norm.config().head_dim_k, 64); // 2 * 64 = 128 != n_embd (64)
        assert!(eng_norm.layers[0].attn_q_norm.is_some());
        assert!(eng_norm.layers[0].attn_k_norm.is_some());

        let seq = [2u32, 4, 5, 6, 10, 11];
        for (pos, &tok) in seq.iter().enumerate() {
            eng_norm
                .forward_step(tok, pos, pos + 1 == seq.len())
                .unwrap();
            eng_plain
                .forward_step(tok, pos, pos + 1 == seq.len())
                .unwrap();
        }
        let logits_norm = eng_norm.scratch.logits.clone();
        let logits_plain = eng_plain.scratch.logits.clone();

        let norm_effect = logits_norm
            .iter()
            .zip(logits_plain.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            norm_effect > 1e-3,
            "Qwen3 attn_q_norm / attn_k_norm must measurably affect logits (got {norm_effect})"
        );

        // Batched prefill parity with custom key_length (128 > n_embd=64) + QK norm.
        eng_norm.reset_kv();
        eng_norm.forward_prefill_batch(&seq, 0, true).unwrap();
        let max_diff = logits_norm
            .iter()
            .zip(eng_norm.scratch.logits.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff < 1e-4,
            "Qwen3 batched prefill diverged from step-by-step: max_diff={max_diff}"
        );
    }

    #[test]
    fn mistral_micro_gguf_interleaved_rope_swa_wrap_around() {
        let bytes = build_micro_gguf_bytes(&mistral_spec(Some(4)));
        let mut engine = NativeLlamaEngine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(bytes).unwrap(),
            32,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_GPU_MIN_BATCH_OPS,
        )
        .unwrap();

        assert_eq!(engine.architecture(), "mistral");
        assert_eq!(engine.config().rope_style, LlamaRopeStyle::Interleaved);
        assert_eq!(engine.config().sliding_window, Some(4));
        assert!(engine.stop_token_ids().contains(&1)); // </s>

        // Run 10 tokens (wraps SWA ring of size 4 multiple times).
        let seq = [2u32, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let mut bytes_at_window = 0usize;
        for (pos, &tok) in seq.iter().enumerate() {
            engine.forward_step(tok, pos, pos + 1 == seq.len()).unwrap();
            if pos == 3 {
                bytes_at_window = engine.kv_cache_bytes();
            }
        }
        let step_logits = engine.scratch.logits.clone();
        let stats = engine.kv_stats();
        assert_eq!(stats.seq_len, seq.len());
        assert_eq!(
            stats.allocated_bytes, bytes_at_window,
            "Mistral SWA ring allocation must remain bounded after wrapping past window=4"
        );
        assert!(
            stats.swa_saved_bytes > 0,
            "Mistral SWA must report non-zero swa_saved_bytes after wrap-around"
        );

        // Batched prefill across the SWA wrap boundary must match step-by-step.
        engine.reset_kv();
        engine.forward_prefill_batch(&seq[..8], 0, false).unwrap();
        engine.forward_prefill_batch(&seq[8..], 8, true).unwrap();
        let max_diff = step_logits
            .iter()
            .zip(engine.scratch.logits.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            max_diff < 1e-4,
            "Mistral SWA batched prefill diverged across wrap boundary: max_diff={max_diff}"
        );
    }

    #[test]
    fn rotated_q4_0_flash_attention_matches_f32_reference() {
        for (label, spec) in [
            ("llama", llama_spec()),
            ("qwen2", qwen2_spec(true)),
            ("qwen3", qwen3_spec(true)),
            ("mistral_swa", mistral_spec(Some(4))),
        ] {
            let bytes = build_micro_gguf_bytes(&spec);
            let seq = [2u32, 4, 5, 6, 7, 8, 9, 10];

            let mut eng_f32 = NativeLlamaEngine::from_gguf_with_kv_and_device(
                GgufModelFile::from_bytes(bytes.clone()).unwrap(),
                32,
                Some(KvPrecision::F32),
                ComputeDevicePreference::Cpu,
                DEFAULT_GPU_MIN_BATCH_OPS,
            )
            .unwrap();
            let mut eng_f16 = NativeLlamaEngine::from_gguf_with_kv_and_device(
                GgufModelFile::from_bytes(bytes.clone()).unwrap(),
                32,
                Some(KvPrecision::F16),
                ComputeDevicePreference::Cpu,
                DEFAULT_GPU_MIN_BATCH_OPS,
            )
            .unwrap();
            let mut eng_q8 = NativeLlamaEngine::from_gguf_with_kv_and_device(
                GgufModelFile::from_bytes(bytes.clone()).unwrap(),
                32,
                Some(KvPrecision::Q8_0),
                ComputeDevicePreference::Cpu,
                DEFAULT_GPU_MIN_BATCH_OPS,
            )
            .unwrap();
            let mut eng_q4 = NativeLlamaEngine::from_gguf_with_kv_and_device(
                GgufModelFile::from_bytes(bytes).unwrap(),
                32,
                Some(KvPrecision::RotatedQ4_0),
                ComputeDevicePreference::Cpu,
                DEFAULT_GPU_MIN_BATCH_OPS,
            )
            .unwrap();

            for eng in [&mut eng_f32, &mut eng_f16, &mut eng_q8, &mut eng_q4] {
                for (pos, &tok) in seq.iter().enumerate() {
                    eng.forward_step(tok, pos, pos + 1 == seq.len()).unwrap();
                }
            }

            let cos_f16 = cosine_similarity(&eng_f32.scratch.logits, &eng_f16.scratch.logits);
            let cos_q8 = cosine_similarity(&eng_f32.scratch.logits, &eng_q8.scratch.logits);
            let cos_q4 = cosine_similarity(&eng_f32.scratch.logits, &eng_q4.scratch.logits);
            assert!(
                cos_f16 > 0.999,
                "{label}: F16 KV cosine similarity too low: {cos_f16}"
            );
            assert!(
                cos_q8 > 0.999,
                "{label}: Q8_0 KV cosine similarity too low: {cos_q8}"
            );
            assert!(
                cos_q4 > 0.99,
                "{label}: RotatedQ4_0 4-bit KV FlashAttention-2 cosine similarity must exceed 0.99, got {cos_q4}"
            );
            assert!(
                eng_q4.kv_cache_bytes() < eng_f32.kv_cache_bytes(),
                "{label}: RotatedQ4_0 ({}) must allocate fewer KV bytes than F32 ({})",
                eng_q4.kv_cache_bytes(),
                eng_f32.kv_cache_bytes()
            );
        }
    }

    #[test]
    fn prefix_cache_reuse_matches_cold_prefill_bit_for_bit_full_and_swa() {
        let opts = NativeGenOptions {
            max_tokens: 5,
            temperature: 0.0,
            ..Default::default()
        };

        for (label, spec, precision) in [
            ("llama_full_q8", llama_spec(), KvPrecision::Q8_0),
            ("llama_full_q4_rot", llama_spec(), KvPrecision::RotatedQ4_0),
            (
                "mistral_swa_f32_checkpoint",
                mistral_spec(Some(4)),
                KvPrecision::F32,
            ),
            (
                "mistral_swa_q4_rot_checkpoint",
                mistral_spec(Some(4)),
                KvPrecision::RotatedQ4_0,
            ),
        ] {
            let bytes = build_micro_gguf_bytes(&spec);
            let mut warm = NativeLlamaEngine::from_gguf_with_kv_and_device(
                GgufModelFile::from_bytes(bytes.clone()).unwrap(),
                64,
                Some(precision),
                ComputeDevicePreference::Cpu,
                DEFAULT_GPU_MIN_BATCH_OPS,
            )
            .unwrap();
            let mut cold = NativeLlamaEngine::from_gguf_with_kv_and_device(
                GgufModelFile::from_bytes(bytes).unwrap(),
                64,
                Some(precision),
                ComputeDevicePreference::Cpu,
                DEFAULT_GPU_MIN_BATCH_OPS,
            )
            .unwrap();

            // Shared prompt longer than Mistral's SWA window=4 so Turn 1 decode wraps SWA rings.
            let turn1_prompt = "abcdefgh";
            let turn2_prompt = "abcdefghijkl";

            let (r1, reused1) = warm
                .generate_streaming_with_prefix_reuse(turn1_prompt, &opts, |_| true)
                .unwrap();
            assert_eq!(reused1, 0, "{label}: Turn 1 must start cold");
            assert!(warm.cached_prefix_len() >= r1.prompt_tokens);

            // Turn 2 branches from Turn 1's prompt prefix (after Turn 1 decode advanced seq_len).
            let (r2_warm, reused2) = warm
                .generate_streaming_with_prefix_reuse(turn2_prompt, &opts, |_| true)
                .unwrap();
            assert_eq!(
                reused2, r1.prompt_tokens,
                "{label}: Turn 2 must reuse the entire Turn 1 prompt prefix ({} tokens)",
                r1.prompt_tokens
            );

            // Compare bit-for-bit against a cold engine running Turn 2 from scratch.
            let r2_cold = cold.generate(turn2_prompt, &opts).unwrap();
            assert_eq!(
                r2_warm.token_ids, r2_cold.token_ids,
                "{label}: warm prefix-reuse tokens must match cold prefill bit-for-bit"
            );
            assert_eq!(
                r2_warm.text, r2_cold.text,
                "{label}: warm prefix-reuse text must match cold prefill bit-for-bit"
            );
            let warm_bits: Vec<u32> = warm.scratch.logits.iter().map(|v| v.to_bits()).collect();
            let cold_bits: Vec<u32> = cold.scratch.logits.iter().map(|v| v.to_bits()).collect();
            assert_eq!(
                warm_bits, cold_bits,
                "{label}: warm prefix-reuse final logits must match cold prefill bit-for-bit"
            );
        }
    }

    #[test]
    fn metal_gpu_vs_cpu_simd_parity() {
        let mut llama_f32 = llama_spec();
        llama_f32.use_q8_0_weights = false;
        let mut qwen3_f32 = qwen3_spec(true);
        qwen3_f32.use_q8_0_weights = false;

        // Test BOTH exact F32-weight parity (`< 1e-4`, `cos > 0.99999`) AND
        // quantized Q8_0-weight parity (`< 5e-2`, `cos > 0.999`, since CPU uses
        // `Q8_0Activation` integer dot products while Metal uses exact `F32`
        // activations — matching `native_gemma3.rs`).
        let cases = [
            ("llama_f32", llama_f32, 1e-4f32, 0.99999f64),
            ("qwen3_f32", qwen3_f32, 1e-4f32, 0.99999f64),
            ("llama_q8", llama_spec(), 5e-2f32, 0.999f64),
            ("qwen2_q8", qwen2_spec(true), 5e-2f32, 0.999f64),
            ("qwen3_q8", qwen3_spec(true), 5e-2f32, 0.999f64),
            ("mistral_q8", mistral_spec(Some(4)), 5e-2f32, 0.999f64),
        ];
        let seq = [2u32, 4, 5, 6, 7, 8];

        for (label, spec, max_tol, min_cos) in cases {
            let bytes = build_micro_gguf_bytes(&spec);
            let mut cpu = NativeLlamaEngine::from_gguf_with_kv_and_device(
                GgufModelFile::from_bytes(bytes.clone()).unwrap(),
                32,
                Some(KvPrecision::F32),
                ComputeDevicePreference::Cpu,
                0,
            )
            .unwrap();
            assert_eq!(cpu.compute_backend(), ComputeBackendKind::CpuSimd);

            #[cfg(any(target_os = "macos", target_os = "ios"))]
            {
                match NativeLlamaEngine::from_gguf_with_kv_and_device(
                    GgufModelFile::from_bytes(bytes).unwrap(),
                    32,
                    Some(KvPrecision::F32),
                    ComputeDevicePreference::Metal,
                    0,
                ) {
                    Ok(mut metal) => {
                        assert_eq!(
                            metal.compute_backend(),
                            ComputeBackendKind::AppleMetal,
                            "{label}: Metal engine with min_ops=0 must report AppleMetal"
                        );
                        // 1. Single-token decode parity
                        for (pos, &tok) in seq.iter().enumerate() {
                            cpu.forward_step(tok, pos, pos + 1 == seq.len()).unwrap();
                            metal.forward_step(tok, pos, pos + 1 == seq.len()).unwrap();
                        }
                        let max_diff_step = cpu
                            .scratch
                            .logits
                            .iter()
                            .zip(metal.scratch.logits.iter())
                            .map(|(a, b)| (a - b).abs())
                            .fold(0.0f32, f32::max);
                        let cos_step =
                            cosine_similarity(&cpu.scratch.logits, &metal.scratch.logits);
                        assert!(
                            max_diff_step < max_tol && cos_step > min_cos,
                            "{label}: Metal vs CPU single-step mismatch: max_diff={max_diff_step} (tol {max_tol}), cos={cos_step} (min {min_cos})"
                        );

                        // 2. Multi-token batched prefill parity
                        cpu.reset_kv();
                        metal.reset_kv();
                        cpu.forward_prefill_batch(&seq, 0, true).unwrap();
                        metal.forward_prefill_batch(&seq, 0, true).unwrap();
                        let max_diff_batch = cpu
                            .scratch
                            .logits
                            .iter()
                            .zip(metal.scratch.logits.iter())
                            .map(|(a, b)| (a - b).abs())
                            .fold(0.0f32, f32::max);
                        let cos_batch =
                            cosine_similarity(&cpu.scratch.logits, &metal.scratch.logits);
                        assert!(
                            max_diff_batch < max_tol && cos_batch > min_cos,
                            "{label}: Metal vs CPU batched prefill mismatch: max_diff={max_diff_batch} (tol {max_tol}), cos={cos_batch} (min {min_cos})"
                        );

                        // 3. Greedy generation parity
                        let opts = NativeGenOptions {
                            max_tokens: 4,
                            temperature: 0.0,
                            ..Default::default()
                        };
                        let cpu_gen = cpu.generate("abcd", &opts).unwrap();
                        let metal_gen = metal.generate("abcd", &opts).unwrap();
                        assert_eq!(
                            cpu_gen.token_ids, metal_gen.token_ids,
                            "{label}: Metal vs CPU greedy generation token_ids diverged"
                        );
                    }
                    Err(err) => {
                        // Headless macOS VMs without a Metal device may fail device open;
                        // verify CPU path still works cleanly.
                        eprintln!(
                            "Skipping Metal GPU parity for `{label}` (Metal unavailable: {err})"
                        );
                        cpu.forward_prefill_batch(&seq, 0, true).unwrap();
                        assert!(cpu.scratch.logits.iter().all(|v| v.is_finite()));
                    }
                }
            }

            #[cfg(not(any(target_os = "macos", target_os = "ios")))]
            {
                let _ = (max_tol, min_cos);
                cpu.forward_prefill_batch(&seq, 0, true).unwrap();
                assert!(
                    cpu.scratch.logits.iter().all(|v| v.is_finite()),
                    "{label}: CPU logits must be finite"
                );
            }
        }
    }

    #[test]
    fn native_causal_model_trait_dispatch_and_reset_kv_reclamation() {
        for (expected_arch, spec) in [
            ("llama", llama_spec()),
            ("qwen2", qwen2_spec(true)),
            ("qwen3", qwen3_spec(true)),
            ("mistral", mistral_spec(Some(4))),
        ] {
            let bytes = build_micro_gguf_bytes(&spec);
            let engine = NativeLlamaEngine::from_gguf_with_kv_and_device(
                GgufModelFile::from_bytes(bytes).unwrap(),
                32,
                Some(KvPrecision::Q8_0),
                ComputeDevicePreference::Cpu,
                DEFAULT_GPU_MIN_BATCH_OPS,
            )
            .unwrap();
            let mut model: Box<dyn NativeCausalModel> = Box::new(engine);

            assert_eq!(model.architecture(), expected_arch);
            assert_eq!(model.model_id(), spec.name);
            assert_eq!(model.max_context(), 32);
            assert_eq!(model.compute_backend(), ComputeBackendKind::CpuSimd);
            assert!(model.supports_prefix_cache());
            assert_eq!(model.cached_prefix_len(), 0);
            assert_eq!(model.kv_stats().allocated_bytes, 0);

            let mut streamed = String::new();
            let (res1, reused1) = model
                .generate_streaming_with_prefix_reuse("abcdef", 4, 0.0, 40, 0.95, 42, &mut |p| {
                    streamed.push_str(p);
                    true
                })
                .unwrap();
            assert_eq!(reused1, 0);
            assert_eq!(streamed, res1.text);
            assert!(model.kv_stats().allocated_bytes > 0);
            assert!(model.cached_prefix_len() >= res1.prompt_tokens);

            let (res2, reused2) = model
                .generate_streaming_with_prefix_reuse(
                    "abcdefghi",
                    3,
                    0.0,
                    40,
                    0.95,
                    42,
                    &mut |_| true,
                )
                .unwrap();
            assert!(reused2 > 0, "{expected_arch}: expected prefix reuse hit");
            assert!(res2.prompt_tokens > res1.prompt_tokens);

            // Reset must reclaim all KV memory and clear cached prefix state.
            model.reset_kv();
            assert_eq!(model.cached_prefix_len(), 0);
            assert_eq!(model.kv_stats().seq_len, 0);
            assert_eq!(model.kv_stats().allocated_bytes, 0);
        }
    }

    #[test]
    fn auto_kv_plan_unsupported_arch_and_custom_stop_token_handling() {
        // 1. Hardware-adaptive auto KV plan (`kv_precision = None`)
        let bytes = build_micro_gguf_bytes(&llama_spec());
        let mut auto_eng = NativeLlamaEngine::from_gguf_with_kv(
            GgufModelFile::from_bytes(bytes.clone()).unwrap(),
            64,
            None,
        )
        .unwrap();
        assert!(auto_eng.max_context() > 0 && auto_eng.max_context() <= 64);

        // 2. Custom stop token stops generation cleanly with `finish_reason == "stop"`
        let first_tok = {
            let greedy = auto_eng
                .generate(
                    "abc",
                    &NativeGenOptions {
                        max_tokens: 2,
                        temperature: 0.0,
                        ..Default::default()
                    },
                )
                .unwrap();
            greedy.token_ids[0]
        };
        let (stopped_res, finish_reason, _) = auto_eng
            .generate_streaming_inner(
                "abc",
                &NativeGenOptions {
                    max_tokens: 4,
                    temperature: 0.0,
                    stop_token_ids: vec![first_tok],
                    ..Default::default()
                },
                |_| true,
                false,
            )
            .unwrap();
        assert_eq!(finish_reason, "stop");
        assert!(stopped_res.token_ids.is_empty());

        // 3. Unsupported architecture fails closed at load time
        let mut bad_spec = llama_spec();
        bad_spec.arch = "gemma3";
        let bad_bytes = build_micro_gguf_bytes(&bad_spec);
        let err = NativeLlamaEngine::from_gguf(GgufModelFile::from_bytes(bad_bytes).unwrap(), 32)
            .err()
            .expect("unsupported architecture must fail closed");
        assert!(
            err.to_string().contains("gemma3"),
            "error should report rejected arch: {err}"
        );

        // 4. Boot model architecture registry recognizes all four standard GGUF families
        for arch in [
            "llama", "LLAMA", "qwen2", "Qwen2", "qwen3", "mistral", "MISTRAL",
        ] {
            assert!(
                crate::boot::model::is_natively_supported_architecture(arch),
                "expected `{arch}` to be recognized as natively supported"
            );
        }
        assert!(!crate::boot::model::is_natively_supported_architecture(
            "mistral_unknown"
        ));
    }

    #[test]
    fn llama_rope_cache_bits_and_stochastic_sampling_parity() {
        let mut spec = qwen3_spec(true);
        spec.use_q8_0_weights = false;
        let bytes = build_micro_gguf_bytes(&spec);
        let mut warm = NativeLlamaEngine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(bytes.clone()).unwrap(),
            64,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_GPU_MIN_BATCH_OPS,
        )
        .unwrap();
        let mut cold = NativeLlamaEngine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(bytes).unwrap(),
            64,
            Some(KvPrecision::F32),
            ComputeDevicePreference::Cpu,
            DEFAULT_GPU_MIN_BATCH_OPS,
        )
        .unwrap();

        let opts = NativeGenOptions {
            max_tokens: 5,
            temperature: 0.75,
            top_k: 8,
            top_p: 0.92,
            seed: 77,
            ..NativeGenOptions::default()
        };
        let _ = warm
            .generate_streaming_with_prefix_reuse("abcd", &opts, |_| true)
            .unwrap();
        let cap = warm.scratch.sampling.candidates.capacity();
        assert!(cap >= warm.config().vocab_size);
        let (warm_r, reused) = warm
            .generate_streaming_with_prefix_reuse("abcdef", &opts, |_| true)
            .unwrap();
        assert!(reused >= 4);
        assert_eq!(warm.scratch.sampling.candidates.capacity(), cap);
        let cold_r = cold.generate("abcdef", &opts).unwrap();
        assert_eq!(warm_r.token_ids, cold_r.token_ids);

        // Verify cached RoPE cos/sin u32 bits vs direct sin_cos().
        for pos in 0..8usize {
            if let Some((cos, sin)) = warm.rope_cache.get(pos) {
                let pos_f = pos as f64;
                for (i, &inv_f) in warm.inv_freq.iter().enumerate() {
                    let (s, c) = (pos_f * inv_f).sin_cos();
                    assert_eq!(cos[i].to_bits(), (c as f32).to_bits());
                    assert_eq!(sin[i].to_bits(), (s as f32).to_bits());
                }
            }
        }
        // Exercise sample_logits wrapper parity against sample_logits_with_scratch.
        let mut r1 = SplitMix64::new(42);
        let mut r2 = SplitMix64::new(42);
        let mut scr = SamplingScratch::new();
        assert_eq!(
            sample_logits(&warm.scratch.logits, &opts, &mut r1),
            sample_logits_with_scratch(
                &warm.scratch.logits,
                opts.temperature,
                opts.top_k,
                opts.top_p,
                &mut r2,
                &mut scr
            )
        );
    }

    #[test]
    fn llama_constructors_reject_zero_requested_max_context() {
        let bytes = build_micro_gguf_bytes(&llama_spec());
        let gguf = GgufModelFile::from_bytes(bytes.clone()).unwrap();
        assert!(
            LlamaConfig::from_gguf(&gguf, 0).is_err(),
            "LlamaConfig::from_gguf must reject requested_max_context == 0"
        );
        for kv in [Some(KvPrecision::Q8_0), None] {
            let g = GgufModelFile::from_bytes(bytes.clone()).unwrap();
            assert!(
                NativeLlamaEngine::from_gguf_with_kv(g, 0, kv).is_err(),
                "NativeLlamaEngine::from_gguf_with_kv must reject max_context == 0 (kv={kv:?})"
            );
        }
    }

    #[test]
    fn llama_missing_or_zero_context_length_stays_unmeasured() {
        let spec = llama_spec();
        for ctx in [None, Some(0)] {
            let bytes = build_micro_gguf_bytes_with_ctx(&spec, ctx);
            let gguf = GgufModelFile::from_bytes(bytes).unwrap();
            let cfg = LlamaConfig::from_gguf(&gguf, 32).expect("parse LlamaConfig");
            assert_eq!(cfg.context_length_train, None);
            assert_eq!(cfg.max_context, 32);

            let engine =
                NativeLlamaEngine::from_gguf_with_kv_opts(gguf, 32, Some(KvPrecision::Q8_0), true)
                    .expect("explicit ctx allowed when GGUF context_length unmeasured");
            assert_eq!(engine.config().context_length_train, None);
            assert_eq!(engine.max_context(), 32);
            assert_eq!(NativeCausalModel::measured_max_context(&engine), None);
        }

        let measured_gguf =
            GgufModelFile::from_bytes(build_micro_gguf_bytes_with_ctx(&spec, Some(64))).unwrap();
        let measured_engine =
            NativeLlamaEngine::from_gguf_with_kv(measured_gguf, 32, Some(KvPrecision::Q8_0))
                .expect("load measured micro llama");
        assert_eq!(measured_engine.config().context_length_train, Some(64));
        assert_eq!(
            NativeCausalModel::measured_max_context(&measured_engine),
            Some(32)
        );
    }

    #[test]
    fn llama_supports_native_prefill_cancellation_and_resets_kv_on_mid_prefill_cancel() {
        let spec = llama_spec();
        let gguf =
            GgufModelFile::from_bytes(build_micro_gguf_bytes_with_ctx(&spec, Some(128))).unwrap();
        let mut engine = NativeLlamaEngine::from_gguf_with_kv(gguf, 128, Some(KvPrecision::Q8_0))
            .expect("load micro llama");

        assert!(NativeCausalModel::supports_native_prefill_cancellation(
            &engine
        ));

        let mut noop = |_s: &str| true;
        let _ = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "hello world",
            1,
            0.0,
            1,
            1.0,
            42,
            &mut noop,
        )
        .expect("seed prefix cache");
        assert!(engine.cached_prefix_len() > 0);

        let cancel = std::sync::atomic::AtomicBool::new(true);
        let long_prompt = "hello world ".repeat(4);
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
        .expect_err("cancelled prefill must abort");
        assert!(
            matches!(
                err.downcast_ref::<super::super::native_server::NativeInferenceError>(),
                Some(super::super::native_server::NativeInferenceError::Cancelled(msg))
                    if msg == "request cancelled during prompt prefill"
            ),
            "unexpected error: {err:?}"
        );
        assert_eq!(
            engine.cached_prefix_len(),
            0,
            "prefill cancellation must reset KV cache cleanly"
        );
    }

    #[test]
    fn llama_cancels_after_first_prefill_batch_and_leaves_kv_consistent() {
        let spec = llama_spec();
        let gguf =
            GgufModelFile::from_bytes(build_micro_gguf_bytes_with_ctx(&spec, Some(128))).unwrap();
        let mut engine = NativeLlamaEngine::from_gguf_with_kv_and_device(
            gguf,
            128,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Cpu,
            DEFAULT_GPU_MIN_BATCH_OPS,
        )
        .expect("load CPU micro llama");

        let mut noop = |_s: &str| true;
        let _ = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "hello world",
            1,
            0.0,
            1,
            1.0,
            42,
            &mut noop,
        )
        .expect("seed prefix cache");
        assert!(engine.cached_prefix_len() > 0);

        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancel_for_hook = std::sync::Arc::clone(&cancel);
        let observed_batches = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed_for_hook = std::sync::Arc::clone(&observed_batches);
        engine.on_prefill_batch_complete = Some(Box::new(move |batch_idx| {
            observed_for_hook.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if batch_idx == 1 {
                cancel_for_hook.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }));

        let long_prompt = format!("hello world{}", "abcdefghij".repeat(4));
        let uncached = engine
            .tokenizer()
            .encode(&long_prompt)
            .len()
            .saturating_sub(engine.cached_prefix_len());
        assert!(
            uncached > 2 * CPU_PREFILL_BATCH_SIZE,
            "expected > 2 prefill batches, got {uncached} uncached tokens"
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
                err.downcast_ref::<super::super::native_server::NativeInferenceError>(),
                Some(super::super::native_server::NativeInferenceError::Cancelled(msg))
                    if msg == "request cancelled during prompt prefill"
            ),
            "unexpected error: {err:?}"
        );
        assert!(cancel.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(
            observed_batches.load(std::sync::atomic::Ordering::SeqCst),
            1
        );
        assert_eq!(engine.last_prefill_batches_executed, 1);
        assert_eq!(engine.cached_prefix_len(), 0);
        assert_eq!(engine.kv_stats().seq_len, 0);

        engine.on_prefill_batch_complete = None;
        let (recovered, _) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "hello world",
            2,
            0.0,
            1,
            1.0,
            42,
            &mut noop,
        )
        .expect("subsequent generation after mid-prefill cancellation must succeed");
        assert!(!recovered.token_ids.is_empty());

        // Single-batch (<= 16 tokens) / final-batch cancellation must also abort and reset KV.
        let single_cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let single_cancel_hook = std::sync::Arc::clone(&single_cancel);
        engine.on_prefill_batch_complete = Some(Box::new(move |_batch_idx| {
            single_cancel_hook.store(true, std::sync::atomic::Ordering::SeqCst);
        }));
        let single_err = NativeCausalModel::generate_streaming_cancellable(
            &mut engine,
            "hello world abc",
            4,
            0.0,
            1,
            1.0,
            42,
            true,
            &single_cancel,
            None,
            &mut noop,
        )
        .expect_err("single/final-batch prefill cancellation must return Err(Cancelled)");
        assert!(matches!(
            single_err.downcast_ref::<super::super::native_server::NativeInferenceError>(),
            Some(super::super::native_server::NativeInferenceError::Cancelled(_))
        ));
        assert_eq!(engine.cached_prefix_len(), 0);
        assert_eq!(engine.kv_stats().seq_len, 0);
        engine.on_prefill_batch_complete = None;
    }

    #[test]
    fn non_finite_logits_step0_and_midstream_return_typed_fault_in_llama() {
        let spec = llama_spec();
        let gguf =
            GgufModelFile::from_bytes(build_micro_gguf_bytes_with_ctx(&spec, Some(128))).unwrap();
        let mut engine = NativeLlamaEngine::from_gguf_with_kv_and_device(
            gguf,
            128,
            Some(KvPrecision::Q8_0),
            ComputeDevicePreference::Cpu,
            DEFAULT_GPU_MIN_BATCH_OPS,
        )
        .expect("load CPU micro llama");

        let opts = NativeGenOptions {
            max_tokens: 4,
            temperature: 0.0,
            top_k: 1,
            top_p: 1.0,
            seed: 42,
            include_special_tokens: true,
            stop_token_ids: Vec::new(),
        };
        let mut inject_step1_nan = |logits: &mut [f32], prev: Option<u32>| {
            if prev.is_some() {
                logits.fill(f32::NAN);
            }
        };
        let mid_err = engine
            .generate_streaming_inner_cancellable(
                "hello",
                &opts,
                |_s| true,
                true,
                Some(&mut inject_step1_nan),
                None,
            )
            .expect_err("mid-stream non-finite logits must error in Llama");
        assert!(mid_err.to_string().contains("decode step 1"), "{mid_err}");
        assert!(mid_err
            .downcast_ref::<super::super::gguf_loader::NonFiniteLogitsError>()
            .is_some());
        assert_eq!(engine.cached_prefix_len(), 0);

        engine.output_norm.fill(f32::NAN);
        let mut noop = |_s: &str| true;
        let step0_err = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "hello",
            4,
            0.0,
            1,
            1.0,
            42,
            &mut noop,
        )
        .expect_err("step-0 non-finite logits must error in Llama");
        assert!(
            step0_err.to_string().contains("decode step 0"),
            "{step0_err}"
        );
        assert!(step0_err
            .downcast_ref::<super::super::gguf_loader::NonFiniteLogitsError>()
            .is_some());
        assert_eq!(engine.cached_prefix_len(), 0);
    }
}
