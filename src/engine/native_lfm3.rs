//! Pure-Rust in-process LFM3-1.7B hybrid neural inference engine
//! (`EngineKind::InProcessRust`).
//!
//! Implements the exact upstream `llama.cpp` (`b12859`) `llama_model_lfm3` +
//! `llm_build_lfm_base` forward graph directly over a zero-copy memory-mapped
//! GGUF v2/v3 file with zero external ML libraries and zero new Cargo
//! dependencies:
//! - Untransformed token embedding lookup (`token_embd.weight`, tied to output
//!   logits when `output.weight` is absent)
//! - Plain RMSNorm (`attn_norm`, `attn_q_norm`, `attn_k_norm`, optional paired
//!   sandwich norms `post_attention_norm` / `post_ffw_norm`, `ffn_norm`, and
//!   `output_norm`)
//! - Hybrid 3-way layer topology backed by [`KvCache`]:
//!   - Causal depthwise `ShortConv` layers (`head_count_kv[l] == 0`, fixed
//!     `ShortConvState` ring buffer storing `l_cache - 1` past `b * x` vectors
//!     with zero KV token growth)
//!   - Sliding-window GQA layers (`sliding_window_pattern[l] == true`, fixed
//!     ring cap of `sliding_window` tokens, `rope.freq_base_swa`)
//!   - Full-context GQA layers (`sliding_window_pattern[l] == false`, lazy
//!     paged KV cache, `rope.freq_base` with partial-RoPE `rope_freqs.weight`
//!     frequency factors)
//! - NeoX half-split RoPE (`GGML_ROPE_TYPE_NEOX`)
//! - Per-head sigmoid attention output gating (`attn_gate.weight`, `BF16`)
//! - SwiGLU dense FFN (`silu(gate) * up`)
//! - Persistent `std::thread` dynamic-tiled matvec worker pool reusing a single
//!   pre-allocated [`Q8_0Activation`] buffer across all 9 LFM3 quantization
//!   formats (`F32`, `Q4_0`, `Q8_0`, `Q4_K`, `Q5_K`, `Q6_K`, `IQ3_S`,
//!   `IQ4_XS`, `BF16`) for zero-allocation decode steps and `<2 GiB` peak RSS.

use std::cell::UnsafeCell;
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

use super::compute_backend::{
    metal_single_cb_state_budget_bytes, ComputeBackendKind, ComputeDevicePreference,
    GpuComputeExecutor, GpuMatvecJob,
};
use super::gguf_loader::{
    is_non_finite_logits_halt, non_finite_logits_fault, sample_logits_with_scratch, GgufArray,
    GgufModelFile, GgufTokenizer, GgufValue, IncrementalTokenState, RopeTableCache,
    SamplingScratch, SplitMix64, TokenBoundary, DEFAULT_ROPE_CACHE_MAX_POS,
};
use super::gguf_preflight::GgmlType;
use super::gpu_metal::{MetalBuffer, MetalComputeBackend, MetalWeightRegion};
use super::hardware_probe::probe_hardware;
use super::k_quants::{
    dequantize_row, matvec_batch_q8_0_with_acts, matvec_rows_q8_0, row_byte_size,
    uses_q8_0_activation, Q8_0Activation,
};
use super::kv_cache::{
    measured_available_ram_mb_for_auto_kv, resolve_auto_kv_plan_with_provenance,
    resolve_explicit_kv_context_with_provenance, KvCache, KvCacheStats, KvLayerSpec, KvPrecision,
    KvPrefixCheckpoint, DEFAULT_KV_PAGE_TOKENS,
};
use super::native_server::{
    format_chat_prompt_for_arch, format_lfm3_looped_latent_prompt,
    tokenizer_has_lfm3_latent_registers, NativeCausalModel, NativeChatMessage, NativeStreamResult,
};
use super::quant_kernels::{
    detect_cpu_isa, rms_norm_inplace, rms_norm_into, silu_mul_inplace, vec_add_inplace,
    vec_fma_inplace, vec_mul_inplace, vec_mul_into, CpuIsa,
};
use super::EngineKind;

// ============================================================================
// LFM3 Architecture Configuration
// ============================================================================

/// Architectural hyperparameters parsed from an LFM3 GGUF header.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Lfm3Config {
    /// Canonical GGUF architecture string (`"lfm3"`).
    pub architecture: String,
    /// Optional human-readable model name from `general.name`.
    pub model_name: Option<String>,
    /// Total transformer/ShortConv block count (`lfm3.block_count`).
    pub n_layers: usize,
    /// Model hidden dimension (`lfm3.embedding_length`).
    pub n_embd: usize,
    /// Dense SwiGLU intermediate dimension (`lfm3.feed_forward_length`).
    pub n_ff: usize,
    /// Query attention head count (`lfm3.attention.head_count`).
    pub n_head: usize,
    /// Per-layer KV head count (`0` marks a causal `ShortConv` layer).
    pub head_count_kv: Vec<usize>,
    /// Per-layer sliding-window flag (`true` = SWA, `false` = full attention on
    /// attention layers).
    pub sliding_window_pattern: Vec<bool>,
    /// Sliding-window ring capacity in tokens (`lfm3.attention.sliding_window`).
    pub sliding_window: usize,
    /// Attention key head dimension (`lfm3.attention.key_length`).
    pub head_dim_k: usize,
    /// Attention value head dimension (`lfm3.attention.value_length`).
    pub head_dim_v: usize,
    /// Rotary embedding dimension (`lfm3.rope.dimension_count`).
    pub rope_dim: usize,
    /// RoPE frequency base for full-attention layers (`lfm3.rope.freq_base`).
    pub rope_freq_base: f32,
    /// RoPE frequency base for sliding-window layers (`lfm3.rope.freq_base_swa`).
    pub rope_freq_base_swa: f32,
    /// Optional linear RoPE scaling divisor (`lfm3.rope.scaling.factor`, default `1.0`).
    pub rope_scaling_factor: f32,
    /// Causal depthwise `ShortConv` kernel length (`lfm3.shortconv.l_cache`).
    pub shortconv_l_cache: usize,
    /// RMSNorm epsilon (`lfm3.attention.layer_norm_rms_epsilon`).
    pub rms_eps: f32,
    /// Training context window declared in GGUF metadata (`lfm3.context_length`),
    /// or `None` when omitted or zeroed in GGUF metadata.
    pub context_length_train: Option<usize>,
    /// Effective active context limit enforced by this engine instance.
    pub max_context: usize,
    /// Vocabulary size inferred from `token_embd.weight`.
    pub vocab_size: usize,
}

impl Lfm3Config {
    /// Returns `true` if `layer_idx` is a causal `ShortConv` recurrent layer
    /// (`head_count_kv[layer_idx] == 0`).
    #[inline]
    pub fn is_shortconv_layer(&self, layer_idx: usize) -> bool {
        self.head_count_kv.get(layer_idx).copied() == Some(0)
    }

    /// Returns `true` if `layer_idx` is a sliding-window GQA attention layer.
    #[inline]
    pub fn is_swa_layer(&self, layer_idx: usize) -> bool {
        !self.is_shortconv_layer(layer_idx)
            && self
                .sliding_window_pattern
                .get(layer_idx)
                .copied()
                .unwrap_or(false)
    }

    /// Returns `true` if `layer_idx` is a full-context GQA attention layer.
    #[inline]
    pub fn is_full_attn_layer(&self, layer_idx: usize) -> bool {
        layer_idx < self.n_layers
            && !self.is_shortconv_layer(layer_idx)
            && !self.is_swa_layer(layer_idx)
    }

    /// Count of `ShortConv` recurrent layers in this model.
    pub fn num_shortconv_layers(&self) -> usize {
        (0..self.n_layers)
            .filter(|&l| self.is_shortconv_layer(l))
            .count()
    }

    /// Count of sliding-window attention layers in this model.
    pub fn num_swa_layers(&self) -> usize {
        (0..self.n_layers).filter(|&l| self.is_swa_layer(l)).count()
    }

    /// Count of full-context attention layers in this model.
    pub fn num_full_attn_layers(&self) -> usize {
        (0..self.n_layers)
            .filter(|&l| self.is_full_attn_layer(l))
            .count()
    }

    fn from_gguf(gguf: &GgufModelFile, requested_max_context: usize) -> Result<Self> {
        let arch = gguf
            .kv_str("general.architecture")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `general.architecture`"))?
            .to_string();
        ensure!(
            arch.eq_ignore_ascii_case("lfm3"),
            "NativeLfm3Engine only supports `lfm3` architecture, got `{arch}`"
        );

        let n_layers = gguf
            .kv_u32("lfm3.block_count")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `lfm3.block_count`"))?
            as usize;
        let n_embd = gguf
            .kv_u32("lfm3.embedding_length")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `lfm3.embedding_length`"))?
            as usize;
        let n_ff = gguf
            .kv_u32("lfm3.feed_forward_length")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `lfm3.feed_forward_length`"))?
            as usize;
        let n_head = gguf
            .kv_u32("lfm3.attention.head_count")
            .ok_or_else(|| anyhow::anyhow!("GGUF missing `lfm3.attention.head_count`"))?
            as usize;

        ensure!(n_layers > 0, "lfm3.block_count must be > 0");
        ensure!(n_embd > 0, "lfm3.embedding_length must be > 0");
        ensure!(n_ff > 0, "lfm3.feed_forward_length must be > 0");
        ensure!(n_head > 0, "lfm3.attention.head_count must be > 0");

        let head_count_kv = parse_usize_layer_array(gguf, "lfm3.attention.head_count_kv", n_layers)
            .context("parsing `lfm3.attention.head_count_kv`")?;
        for (l, &kv_h) in head_count_kv.iter().enumerate() {
            if kv_h > 0 {
                ensure!(
                    n_head.is_multiple_of(kv_h),
                    "lfm3 layer {l} head_count ({n_head}) must be a multiple of head_count_kv ({kv_h})"
                );
            }
        }

        let sliding_window_pattern =
            parse_bool_layer_array(gguf, "lfm3.attention.sliding_window_pattern", n_layers)
                .context("parsing `lfm3.attention.sliding_window_pattern`")?;

        let has_any_swa = (0..n_layers).any(|l| head_count_kv[l] > 0 && sliding_window_pattern[l]);
        ensure!(
            has_any_swa,
            "LFM3 requires at least one sliding window attention layer"
        );

        let sliding_window = gguf
            .kv_u32("lfm3.attention.sliding_window")
            .map(|v| v as usize)
            .unwrap_or(256);
        ensure!(
            sliding_window > 0,
            "lfm3.attention.sliding_window must be > 0"
        );

        let head_dim_k = gguf
            .kv_u32("lfm3.attention.key_length")
            .map(|v| v as usize)
            .unwrap_or(n_embd / n_head);
        let head_dim_v = gguf
            .kv_u32("lfm3.attention.value_length")
            .map(|v| v as usize)
            .unwrap_or(head_dim_k);
        ensure!(
            head_dim_k > 0 && head_dim_k.is_multiple_of(2),
            "lfm3 key_length ({head_dim_k}) must be a positive even integer"
        );
        ensure!(
            head_dim_k == head_dim_v,
            "LFM3 requires equal key ({head_dim_k}) and value ({head_dim_v}) head dimensions"
        );

        let rope_dim = gguf
            .kv_u32("lfm3.rope.dimension_count")
            .map(|v| v as usize)
            .unwrap_or(head_dim_k);
        ensure!(
            rope_dim > 0 && rope_dim.is_multiple_of(2) && rope_dim <= head_dim_k,
            "lfm3 rope.dimension_count ({rope_dim}) must be positive, even, and <= key_length ({head_dim_k})"
        );

        let rope_freq_base = gguf.kv_f32("lfm3.rope.freq_base").unwrap_or(1_000_000.0);
        let rope_freq_base_swa = gguf.kv_f32("lfm3.rope.freq_base_swa").unwrap_or(10_000.0);
        ensure!(
            rope_freq_base.is_finite() && rope_freq_base > 0.0,
            "lfm3.rope.freq_base must be finite and positive"
        );
        ensure!(
            rope_freq_base_swa.is_finite() && rope_freq_base_swa > 0.0,
            "lfm3.rope.freq_base_swa must be finite and positive"
        );

        let rope_scaling_factor = if gguf.kv_str("lfm3.rope.scaling.type") == Some("linear") {
            gguf.kv_f32("lfm3.rope.scaling.factor")
                .filter(|&f| f.is_finite() && f > 0.0)
                .unwrap_or(1.0)
        } else {
            1.0
        };

        let shortconv_l_cache = gguf
            .kv_u32("lfm3.shortconv.l_cache")
            .map(|v| v as usize)
            .unwrap_or(7);
        ensure!(
            shortconv_l_cache > 1,
            "lfm3.shortconv.l_cache ({shortconv_l_cache}) must be > 1"
        );

        let rms_eps = gguf
            .kv_f32("lfm3.attention.layer_norm_rms_epsilon")
            .unwrap_or(1e-5);
        ensure!(
            rms_eps.is_finite() && rms_eps > 0.0,
            "lfm3.attention.layer_norm_rms_epsilon must be finite and positive"
        );

        if requested_max_context == 0 {
            bail!("lfm3 requested_max_context must be > 0 (got 0)");
        }
        let context_length_train = gguf
            .kv_u32("lfm3.context_length")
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
            head_count_kv,
            sliding_window_pattern,
            sliding_window,
            head_dim_k,
            head_dim_v,
            rope_dim,
            rope_freq_base,
            rope_freq_base_swa,
            rope_scaling_factor,
            shortconv_l_cache,
            rms_eps,
            context_length_train,
            max_context,
            vocab_size,
        })
    }
}

fn parse_usize_layer_array(gguf: &GgufModelFile, key: &str, n_layers: usize) -> Result<Vec<usize>> {
    let val = gguf
        .metadata()
        .get(key)
        .ok_or_else(|| anyhow::anyhow!("GGUF missing `{key}`"))?;
    let out: Vec<usize> = match val {
        GgufValue::Array(arr) => match arr {
            GgufArray::U32(v) => v.iter().map(|&x| x as usize).collect(),
            GgufArray::I32(v) => v
                .iter()
                .map(|&x| {
                    usize::try_from(x).map_err(|_| anyhow::anyhow!("negative value {x} in `{key}`"))
                })
                .collect::<Result<Vec<_>>>()?,
            GgufArray::U64(v) => v
                .iter()
                .map(|&x| {
                    usize::try_from(x).map_err(|_| anyhow::anyhow!("overflow value {x} in `{key}`"))
                })
                .collect::<Result<Vec<_>>>()?,
            GgufArray::I64(v) => v
                .iter()
                .map(|&x| {
                    usize::try_from(x).map_err(|_| anyhow::anyhow!("invalid value {x} in `{key}`"))
                })
                .collect::<Result<Vec<_>>>()?,
            GgufArray::U16(v) => v.iter().map(|&x| usize::from(x)).collect(),
            GgufArray::U8(v) => v.iter().map(|&x| usize::from(x)).collect(),
            other => bail!("GGUF `{key}` has unsupported array element type {other:?}"),
        },
        other => {
            let scalar = other.as_u64().ok_or_else(|| {
                anyhow::anyhow!("GGUF `{key}` is neither an array nor an integer")
            })?;
            let v = usize::try_from(scalar)
                .map_err(|_| anyhow::anyhow!("GGUF `{key}` value {scalar} overflows usize"))?;
            vec![v; n_layers]
        }
    };
    ensure!(
        out.len() == n_layers,
        "GGUF `{key}` length {} != block_count {n_layers}",
        out.len()
    );
    Ok(out)
}

fn parse_bool_layer_array(gguf: &GgufModelFile, key: &str, n_layers: usize) -> Result<Vec<bool>> {
    let val = gguf
        .metadata()
        .get(key)
        .ok_or_else(|| anyhow::anyhow!("GGUF missing `{key}`"))?;
    let out: Vec<bool> = match val {
        GgufValue::Array(arr) => match arr {
            GgufArray::Bool(v) => v.clone(),
            GgufArray::U8(v) => v.iter().map(|&x| x != 0).collect(),
            GgufArray::I8(v) => v.iter().map(|&x| x != 0).collect(),
            GgufArray::U32(v) => v.iter().map(|&x| x != 0).collect(),
            GgufArray::I32(v) => v.iter().map(|&x| x != 0).collect(),
            other => bail!("GGUF `{key}` has unsupported boolean array type {other:?}"),
        },
        other => bail!("GGUF `{key}` must be a boolean array, got {other:?}"),
    };
    ensure!(
        out.len() == n_layers,
        "GGUF `{key}` length {} != block_count {n_layers}",
        out.len()
    );
    Ok(out)
}

// ============================================================================
// Zero-Copy Validated Matrix Descriptors & Hybrid Layer Weights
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
        // `row_byte_size` also fail-closes on any GgmlType unsupported by `k_quants`
        // and verifies `expected_in_cols` divisibility by the format block width.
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

fn load_1d_f32(gguf: &GgufModelFile, name: &str, expected_len: usize) -> Result<Vec<f32>> {
    let (vals, _) = load_1d_f32_with_ref(gguf, name, expected_len)?;
    Ok(vals)
}

fn load_1d_f32_with_ref(
    gguf: &GgufModelFile,
    name: &str,
    expected_len: usize,
) -> Result<(Vec<f32>, DenseTensorRef)> {
    let (info, range) = gguf.tensor_range(name)?;
    ensure!(
        !info.dims.is_empty()
            && info.dims[0] == expected_len as u64
            && info.dims[1..].iter().all(|&d| d == 1),
        "1D tensor `{name}` has dims {:?}, expected [{expected_len}]",
        info.dims
    );
    let raw = &gguf.raw_bytes()[range.clone()];
    let mut out = vec![0.0f32; expected_len];
    dequantize_row(info.qtype, raw, &mut out)
        .with_context(|| format!("dequantizing 1D tensor `{name}`"))?;
    let tensor_ref = DenseTensorRef {
        byte_offset: range.start,
        byte_len: range.len(),
        qtype: info.qtype,
    };
    Ok((out, tensor_ref))
}

/// Load `blk.{l}.shortconv.conv.weight` (`dims = [l_cache, n_embd]`) and
/// transpose into contiguous tap-major layout `[l_cache][n_embd]` so the hot
/// decode loop streams contiguous channel slices for LLVM auto-vectorization,
/// while also retaining the zero-copy GGUF [`DenseTensorRef`] for single-CB
/// Apple Metal execution.
fn load_shortconv_kernel_tap_major(
    gguf: &GgufModelFile,
    name: &str,
    l_cache: usize,
    n_embd: usize,
) -> Result<(Vec<f32>, DenseTensorRef)> {
    let (info, range) = gguf.tensor_range(name)?;
    let raw = &gguf.raw_bytes()[range.clone()];
    ensure!(
        info.dims.len() >= 2
            && info.dims[0] == l_cache as u64
            && info.dims[1] == n_embd as u64
            && info.dims[2..].iter().all(|&d| d == 1),
        "ShortConv kernel `{name}` has dims {:?}, expected [{l_cache}, {n_embd}]",
        info.dims
    );
    let row_bytes = row_byte_size(info.qtype, l_cache)
        .with_context(|| format!("validating ShortConv kernel `{name}`"))?;
    let expected_total = row_bytes
        .checked_mul(n_embd)
        .ok_or_else(|| anyhow::anyhow!("ShortConv kernel `{name}` size overflow"))?;
    ensure!(
        raw.len() == expected_total,
        "ShortConv kernel `{name}` byte length {} != expected {expected_total}",
        raw.len()
    );

    let mut tap_major = vec![0.0f32; l_cache * n_embd];
    let mut row_buf = vec![0.0f32; l_cache];
    for ch in 0..n_embd {
        let off = ch * row_bytes;
        dequantize_row(info.qtype, &raw[off..off + row_bytes], &mut row_buf)
            .with_context(|| format!("dequantizing `{name}` channel {ch}"))?;
        for tap in 0..l_cache {
            tap_major[tap * n_embd + ch] = row_buf[tap];
        }
    }
    let tensor_ref = DenseTensorRef {
        byte_offset: range.start,
        byte_len: range.len(),
        qtype: info.qtype,
    };
    Ok((tap_major, tensor_ref))
}

struct Lfm3ShortConvWeights {
    in_proj: MatrixRef,
    /// Tap-major depthwise conv1d weights `[l_cache][n_embd]`: tap `0` multiplies
    /// the oldest buffered state (`lag = l_cache - 1`) and tap `l_cache - 1`
    /// multiplies the current token's `b * x`.
    conv_taps: Vec<f32>,
    /// Zero-copy GGUF reference to `blk.{l}.shortconv.conv.weight` (`[l_cache, n_embd]`).
    conv_weight_ref: DenseTensorRef,
    out_proj: MatrixRef,
}

struct Lfm3AttnWeights {
    n_head_kv: usize,
    is_swa: bool,
    attn_q: MatrixRef,
    attn_k: MatrixRef,
    attn_v: MatrixRef,
    attn_q_norm: Vec<f32>,
    attn_q_norm_ref: DenseTensorRef,
    attn_k_norm: Vec<f32>,
    attn_k_norm_ref: DenseTensorRef,
    attn_gate: MatrixRef,
    attn_output: MatrixRef,
    /// Optional per-layer custom inverse frequencies when a layer provides its
    /// own `blk.{l}.rope_freqs.weight` distinct from the shared full-layer table.
    custom_inv_freq: Option<Vec<f64>>,
}

enum Lfm3OperatorWeights {
    ShortConv(Lfm3ShortConvWeights),
    Attention(Box<Lfm3AttnWeights>),
}

struct Lfm3LayerWeights {
    attn_norm: Vec<f32>,
    attn_norm_ref: DenseTensorRef,
    operator: Lfm3OperatorWeights,
    post_attention_norm: Option<Vec<f32>>,
    post_attention_norm_ref: Option<DenseTensorRef>,
    ffn_norm: Vec<f32>,
    ffn_norm_ref: DenseTensorRef,
    ffn_gate: MatrixRef,
    ffn_up: MatrixRef,
    ffn_down: MatrixRef,
    post_ffw_norm: Option<Vec<f32>>,
    post_ffw_norm_ref: Option<DenseTensorRef>,
}

// ============================================================================
// Persistent Dynamic-Tiled std::thread Matvec Worker Pool (Hybrid Spin-Park)
// ============================================================================

/// Adaptive two-stage hybrid spin-then-park budget:
/// - Uncontended (idle mobile/desktop): workers spin up to `POOL_SPIN_BUDGET_MICROS`
///   (60 us) and main waits up to `MAIN_WAIT_SPIN_BUDGET_MICROS` (60 us), covering
///   89% of back-to-back projections (ShortConv/RMSNorm/SwiGLU gaps are 2-10 us)
///   with zero `FUTEX_WAKE` / `park_mu` / `done_mu` syscalls.
/// - Oversubscribed (heavy host load or background mobile apps): as soon as main
///   must park on `done_cv`, `contended_countdown` switches both workers and main
///   to `CONTENDED_SPIN_ITERS` (~1 us) for the next 64 dispatches so spinning
///   never starves preempted workers, then automatically re-probes uncontended mode.
const POOL_FAST_SPIN_ITERS: u32 = 1_024;
const POOL_SPIN_BUDGET_MICROS: u64 = 60;
const MAIN_WAIT_FAST_SPIN_ITERS: u32 = 2_048;
const MAIN_WAIT_SPIN_BUDGET_MICROS: u64 = 60;
const CONTENDED_SPIN_ITERS: u32 = 256;
const CONTENDED_BACKOFF_DISPATCHES: u32 = 4;
const MAX_MULTI_MATRICES: usize = 3;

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
    generation: CachePadded<AtomicU64>,
    active_workers: CachePadded<AtomicUsize>,
    next_row: CachePadded<AtomicUsize>,
    sleeping_workers: AtomicUsize,
    contended_countdown: AtomicU32,
    main_waiting: AtomicBool,
    shutdown: AtomicBool,
    had_error: AtomicBool,
    dispatch_busy: AtomicBool,
    job: UnsafeCell<Option<MatvecJob>>,
    park_mu: Mutex<()>,
    park_cv: Condvar,
    done_mu: Mutex<()>,
    done_cv: Condvar,
}

// SAFETY: `job` is written ONLY by the thread holding `dispatch_busy` while
// `active_workers == 0`, published via `generation.fetch_add(1, SeqCst)`, read
// ONLY by workers after observing a new `generation` with `Acquire`, and
// cleared ONLY after `active_workers.load(Acquire) == 0` synchronizes-with
// every worker's `active_workers.fetch_sub(1, SeqCst)` in `WorkerFinishGuard`.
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

/// Ensures the calling thread always waits for every worker to drop its
/// `WorkerFinishGuard` before releasing stack-borrowed pointers or
/// `dispatch_busy`, even if the calling thread unwinds.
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
/// across 1..=3 matrices sharing the same `(x, act_q8)` input and run 4-row
/// shared-activation quantized dot products (`matvec_rows_q8_0`) so
/// heterogeneous P+E CPU cores stay load-balanced with zero per-call heap
/// allocations.
///
/// # Safety
/// Caller holds `MainWaitGuard` guaranteeing every target's weight/output slice
/// plus `x` and `act_q8` remain live until all workers finish, and `next_row`
/// hands out strictly disjoint virtual row intervals `[v_start, v_end)` so
/// output sub-slices never alias.
unsafe fn execute_matvec_dynamic(job: MatvecJob, next_row: &AtomicUsize) -> bool {
    let x = std::slice::from_raw_parts(job.x_ptr as *const f32, job.x_len);
    let act_q8 = &*(job.act_q8_ptr as *const Q8_0Activation);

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

struct MatvecPool {
    num_threads: usize,
    shared: Arc<PoolShared>,
    workers: Vec<JoinHandle<()>>,
}

impl MatvecPool {
    #[cfg(test)]
    fn new(num_threads: usize) -> Self {
        Self::try_new(num_threads).expect("test LFM3 MatvecPool")
    }

    fn try_new(num_threads: usize) -> Result<Self> {
        let num_threads = num_threads.max(1);
        let shared = Arc::new(PoolShared {
            generation: CachePadded(AtomicU64::new(0)),
            active_workers: CachePadded(AtomicUsize::new(0)),
            next_row: CachePadded(AtomicUsize::new(0)),
            sleeping_workers: AtomicUsize::new(0),
            contended_countdown: AtomicU32::new(0),
            main_waiting: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
            had_error: AtomicBool::new(false),
            dispatch_busy: AtomicBool::new(false),
            job: UnsafeCell::new(None),
            park_mu: Mutex::new(()),
            park_cv: Condvar::new(),
            done_mu: Mutex::new(()),
            done_cv: Condvar::new(),
        });

        let mut workers: Vec<JoinHandle<()>> = Vec::with_capacity(num_threads.saturating_sub(1));
        for worker_idx in 1..num_threads {
            let s = Arc::clone(&shared);
            let handle = match thread::Builder::new()
                .name(format!("selfware-lfm3-w{worker_idx}"))
                .spawn(move || {
                    let mut seen_gen = 0u64;
                    loop {
                        // Phase 1+2: Adaptive bounded lock-free spin.
                        let contended = s.contended_countdown.load(Ordering::Relaxed) > 0;
                        let fast_limit = if contended {
                            CONTENDED_SPIN_ITERS
                        } else {
                            POOL_FAST_SPIN_ITERS
                        };
                        let mut spins = 0u32;
                        let mut spin_start: Option<std::time::Instant> = None;
                        let budget = std::time::Duration::from_micros(POOL_SPIN_BUDGET_MICROS);
                        loop {
                            let g = s.generation.0.load(Ordering::Acquire);
                            if g != seen_gen {
                                seen_gen = g;
                                break;
                            }
                            if s.shutdown.load(Ordering::Acquire) {
                                return;
                            }
                            spins = spins.wrapping_add(1);
                            if spins >= fast_limit {
                                let should_park = if contended
                                    || s.contended_countdown.load(Ordering::Relaxed) > 0
                                {
                                    true
                                } else {
                                    let start =
                                        *spin_start.get_or_insert_with(std::time::Instant::now);
                                    spins & 0x7f == 0 && start.elapsed() >= budget
                                };
                                if should_park {
                                    // Phase 3: Park on `park_cv` with SeqCst Dekker check.
                                    let mut guard = s
                                        .park_mu
                                        .lock()
                                        .unwrap_or_else(|poison| poison.into_inner());
                                    s.sleeping_workers.fetch_add(1, Ordering::SeqCst);
                                    loop {
                                        let g2 = s.generation.0.load(Ordering::SeqCst);
                                        if g2 != seen_gen {
                                            seen_gen = g2;
                                            s.sleeping_workers.fetch_sub(1, Ordering::Relaxed);
                                            break;
                                        }
                                        if s.shutdown.load(Ordering::SeqCst) {
                                            s.sleeping_workers.fetch_sub(1, Ordering::Relaxed);
                                            return;
                                        }
                                        guard = s
                                            .park_cv
                                            .wait(guard)
                                            .unwrap_or_else(|poison| poison.into_inner());
                                    }
                                    break;
                                }
                            }
                            core::hint::spin_loop();
                        }

                        // SAFETY: `seen_gen` observed with `Acquire`/`SeqCst` synchronizes-with
                        // main thread's `job` write before `generation.fetch_add(1, SeqCst)`.
                        let job = unsafe { *s.job.get() };
                        let _finish = WorkerFinishGuard { shared: &s };
                        if let Some(j) = job {
                            // Catch unwinds so a worker never exits permanently and deadlocks future jobs.
                            let ok =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                                    execute_matvec_dynamic(j, &s.next_row.0)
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
                            .park_mu
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner());
                        shared.park_cv.notify_all();
                    }
                    for h in workers {
                        let _ = h.join();
                    }
                    anyhow::bail!(
                        "failed to spawn LFM3 matvec worker thread {worker_idx}/{num_threads}: {err}"
                    );
                }
            };
            workers.push(handle);
        }

        Ok(Self {
            num_threads,
            shared,
            workers,
        })
    }

    /// Execute 1..=3 matrices `out_i = W_i @ x` sharing a single caller-prepared
    /// [`Q8_0Activation`] inside ONE lock-free spin-park dispatch barrier.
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

        // Small projections (e.g. `attn_gate` [2048 -> 16]) execute inline with
        // zero worker wake/barrier overhead.
        if self.num_threads <= 1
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

        let n_workers = self.workers.len();
        let tile_rows = ((total_rows / (self.num_threads * 4)).clamp(16, 256) + 3) & !3;
        let job = MatvecJob {
            targets,
            num_targets,
            x_ptr: x.as_ptr() as usize,
            x_len: x.len(),
            act_q8_ptr: (act_q8 as *const Q8_0Activation) as usize,
            isa,
            total_rows,
            tile_rows,
        };

        // SAFETY: We own `dispatch_busy` and `active_workers == 0`.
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

        // Publish job + generation with `SeqCst`; only lock `park_mu` if any worker slept.
        self.shared.generation.0.fetch_add(1, Ordering::SeqCst);
        if self.shared.sleeping_workers.load(Ordering::SeqCst) > 0 {
            let _guard = self
                .shared
                .park_mu
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            self.shared.park_cv.notify_all();
        }

        // Calling thread participates in dynamic work-stealing alongside workers.
        // SAFETY: `MainWaitGuard` guarantees every slice remains live until all workers finish.
        let main_ok = {
            let _wait_guard = MainWaitGuard {
                shared: &self.shared,
            };
            unsafe { execute_matvec_dynamic(job, &self.shared.next_row.0) }
        };

        if !main_ok || self.shared.had_error.load(Ordering::Relaxed) {
            bail!("matvec kernel error on {:?} matrix", items[0].0.qtype);
        }
        Ok(())
    }

    /// Execute `out = W @ x` using a caller-prepared [`Q8_0Activation`] (which
    /// may be reused across multiple projections sharing the same input `x`).
    fn matvec_with_act(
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

    /// Execute two projections sharing `(x, act_q8)` in a single barrier (e.g.
    /// SwiGLU `ffn_gate` + `ffn_up`).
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

    /// Execute three projections sharing `(x, act_q8)` in a single barrier
    /// (e.g. GQA `attn_q` + `attn_k` + `attn_v`).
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
                .park_mu
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            self.shared.park_cv.notify_all();
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

// ============================================================================
// Pre-Allocated Zero-Allocation Forward-Pass Scratch Buffers
// ============================================================================

struct ScratchBuffers {
    x: Vec<f32>,
    normed: Vec<f32>,
    proj: Vec<f32>,
    // Attention buffers
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    attn_gate: Vec<f32>,
    attn_ctx: Vec<f32>,
    kv_head_scratch: Vec<f32>,
    // ShortConv buffers
    sc_bcx: Vec<f32>,
    sc_bx: Vec<f32>,
    sc_y: Vec<f32>,
    // FFN buffers
    ffn_gate: Vec<f32>,
    ffn_up: Vec<f32>,
    // RoPE trig caches (recomputed once per token)
    rope_cos_swa: Vec<f32>,
    rope_sin_swa: Vec<f32>,
    rope_cos_full: Vec<f32>,
    rope_sin_full: Vec<f32>,
    rope_cos_custom: Vec<f32>,
    rope_sin_custom: Vec<f32>,
    // Pre-allocated quantized activation buffer reused across every matvec
    act_q8: Q8_0Activation,
    // Final vocabulary logits
    logits: Vec<f32>,
    sampling: SamplingScratch,
    next_sc_cursors: Vec<(usize, u32)>,
}

impl ScratchBuffers {
    fn new(cfg: &Lfm3Config, kv_scratch_len: usize) -> Result<Self> {
        let max_head_kv = cfg.head_count_kv.iter().copied().max().unwrap_or(1).max(1);
        let q_dim = cfg.n_head * cfg.head_dim_k;
        let k_dim = max_head_kv * cfg.head_dim_k;
        let v_dim = max_head_kv * cfg.head_dim_v;
        let half_rope = cfg.rope_dim / 2;
        let head_scratch = kv_scratch_len
            .saturating_mul(2)
            .max(cfg.head_dim_k)
            .max(cfg.head_dim_v);

        // Pre-size `Q8_0Activation` once to the largest matvec input width so
        // `quantize_into` performs zero heap allocations on the decode hot path.
        let max_in_cols = cfg.n_embd.max(cfg.n_ff).max(q_dim);
        let padded_in_cols = max_in_cols.div_ceil(32) * 32;
        let mut act_q8 = Q8_0Activation::new();
        let zero_warmup = vec![0.0f32; padded_in_cols];
        act_q8.quantize_into(&zero_warmup)?;

        Ok(Self {
            x: vec![0.0f32; cfg.n_embd],
            normed: vec![0.0f32; cfg.n_embd],
            proj: vec![0.0f32; cfg.n_embd],
            q: vec![0.0f32; q_dim],
            k: vec![0.0f32; k_dim],
            v: vec![0.0f32; v_dim],
            attn_gate: vec![0.0f32; cfg.n_head],
            attn_ctx: vec![0.0f32; cfg.n_head * cfg.head_dim_v],
            kv_head_scratch: vec![0.0f32; head_scratch],
            sc_bcx: vec![0.0f32; 3 * cfg.n_embd],
            sc_bx: vec![0.0f32; cfg.n_embd],
            sc_y: vec![0.0f32; cfg.n_embd],
            ffn_gate: vec![0.0f32; cfg.n_ff],
            ffn_up: vec![0.0f32; cfg.n_ff],
            rope_cos_swa: vec![0.0f32; half_rope],
            rope_sin_swa: vec![0.0f32; half_rope],
            rope_cos_full: vec![0.0f32; half_rope],
            rope_sin_full: vec![0.0f32; half_rope],
            rope_cos_custom: vec![0.0f32; half_rope],
            rope_sin_custom: vec![0.0f32; half_rope],
            act_q8,
            logits: vec![0.0f32; cfg.vocab_size],
            sampling: SamplingScratch::new(),
            next_sc_cursors: Vec::with_capacity(cfg.n_layers),
        })
    }
}

/// Lazily-sized scratch buffers for micro-batched multi-token prompt prefill
/// (`B = 1..=16` on CPU via [`matvec_batch_q8_0_with_acts`], `B = 1..=16` on
/// Apple Metal via [`MetalComputeBackend::matvec_quant_multi_token`] /
/// `MetalBatchEncoder::encode_matvec_multi_token`).
///
/// Starts empty (`cap == 0`) so single-token decode sessions incur zero extra
/// RAM overhead, and grows monotonically up to the active prefill chunk size.
#[derive(Default)]
struct PrefillScratch {
    cap: usize,
    xs: Vec<f32>,
    normed: Vec<f32>,
    acts_q8: Vec<Q8_0Activation>,
    proj: Vec<f32>,
    sc_bcx: Vec<f32>,
    sc_gated: Vec<f32>,
    q: Vec<f32>,
    k: Vec<f32>,
    v: Vec<f32>,
    attn_gate: Vec<f32>,
    attn_ctx: Vec<f32>,
    ffn_gate: Vec<f32>,
    ffn_up: Vec<f32>,
    rope_cos_swa: Vec<f32>,
    rope_sin_swa: Vec<f32>,
    rope_cos_full: Vec<f32>,
    rope_sin_full: Vec<f32>,
}

impl PrefillScratch {
    fn ensure_capacity(&mut self, batch_size: usize, cfg: &Lfm3Config) {
        if batch_size <= self.cap {
            return;
        }
        let max_head_kv = cfg.head_count_kv.iter().copied().max().unwrap_or(1).max(1);
        let q_dim = cfg.n_head * cfg.head_dim_k;
        let k_dim = max_head_kv * cfg.head_dim_k;
        let v_dim = max_head_kv * cfg.head_dim_v;
        let half_rope = cfg.rope_dim / 2;

        self.cap = batch_size;
        self.xs.resize(batch_size * cfg.n_embd, 0.0);
        self.normed.resize(batch_size * cfg.n_embd, 0.0);
        if self.acts_q8.len() < batch_size {
            self.acts_q8.resize_with(batch_size, Q8_0Activation::new);
        }
        self.proj.resize(batch_size * cfg.n_embd, 0.0);
        self.sc_bcx.resize(batch_size * 3 * cfg.n_embd, 0.0);
        self.sc_gated.resize(batch_size * cfg.n_embd, 0.0);
        self.q.resize(batch_size * q_dim, 0.0);
        self.k.resize(batch_size * k_dim, 0.0);
        self.v.resize(batch_size * v_dim, 0.0);
        self.attn_gate.resize(batch_size * cfg.n_head, 0.0);
        self.attn_ctx
            .resize(batch_size * cfg.n_head * cfg.head_dim_v, 0.0);
        self.ffn_gate.resize(batch_size * cfg.n_ff, 0.0);
        self.ffn_up.resize(batch_size * cfg.n_ff, 0.0);
        self.rope_cos_swa.resize(batch_size * half_rope, 0.0);
        self.rope_sin_swa.resize(batch_size * half_rope, 0.0);
        self.rope_cos_full.resize(batch_size * half_rope, 0.0);
        self.rope_sin_full.resize(batch_size * half_rope, 0.0);
    }
}

// ============================================================================
// Unified Multi-GPU Dispatch & Reusable Metal Scratch Staging Buffers
// ============================================================================

/// Default minimum matvec operation count (`sum(in_cols * out_rows)`) before
/// dispatching a single or fused batch onto GPU instead of CPU SIMD.
const DEFAULT_METAL_MIN_BATCH_OPS: usize = 1_000_000;

/// Micro-batch chunk width for multi-token CPU prompt prefill
/// (`k_quants::matvec_batch_q8_0_with_acts`).
const CPU_PREFILL_BATCH_SIZE: usize = 16;

/// Micro-batch chunk width for multi-token Apple Metal prompt prefill
/// (`encode_matvec_multi_token`).
const METAL_PREFILL_BATCH_SIZE: usize = 16;

/// Micro-batch chunk width for multi-token Vulkan 1.1+ prompt prefill
/// (`VulkanComputeBackend::matvec_quant_multi_token*` / `fused_swiglu_ffn`),
/// amortizing Vulkan queue submission & fence latency across 64 tokens per submit.
const VULKAN_PREFILL_BATCH_SIZE: usize = 64;

/// Bounded capacity of lossless multi-turn KV/ShortConv prefix checkpoints retained
/// by [`NativeLfm3Engine`].
const MAX_PREFIX_CHECKPOINTS: usize = 4;

/// Reusable shared-memory Metal staging buffers for zero-copy single-token
/// fused decode and micro-batched multi-token prompt prefill.
///
/// # Drop Order Soundness
/// In [`NativeLfm3Engine`], `metal_scratch` is declared **before** `gpu` (which
/// owns `MetalComputeBackend` and `MetalWeightRegion`) and `gpu` is declared
/// **before** `gguf`, guaranteeing every `MTLBuffer` releases prior to
/// `MTLCommandQueue`/`MTLDevice` teardown and prior to `mmap` unmap.
struct MetalScratchBuffers {
    // Single-token decode staging buffers
    x_buf: MetalBuffer,
    sc_bcx_buf: MetalBuffer,
    q_buf: MetalBuffer,
    k_buf: MetalBuffer,
    v_buf: MetalBuffer,
    attn_gate_buf: MetalBuffer,
    ffn_gate_buf: MetalBuffer,
    ffn_up_buf: MetalBuffer,
    ffn_act_buf: MetalBuffer,
    out_buf: MetalBuffer,
    logits_buf: MetalBuffer,
    // Lazily allocated multi-token prefill staging buffers (`B <= METAL_PREFILL_BATCH_SIZE`)
    batch_x_buf: Option<MetalBuffer>,
    batch_sc_bcx_buf: Option<MetalBuffer>,
    batch_q_buf: Option<MetalBuffer>,
    batch_k_buf: Option<MetalBuffer>,
    batch_v_buf: Option<MetalBuffer>,
    batch_attn_gate_buf: Option<MetalBuffer>,
    batch_ffn_gate_buf: Option<MetalBuffer>,
    batch_ffn_up_buf: Option<MetalBuffer>,
    batch_ffn_act_buf: Option<MetalBuffer>,
    batch_out_buf: Option<MetalBuffer>,
    batch_cap: usize,
    // Cached geometry for lazy batch buffer sizing
    max_x: usize,
    n_embd: usize,
    q_dim: usize,
    k_dim: usize,
    v_dim: usize,
    n_head: usize,
    n_ff: usize,
}

impl MetalScratchBuffers {
    fn new(backend: &MetalComputeBackend, config: &Lfm3Config) -> Result<Self> {
        let max_head_kv = config
            .head_count_kv
            .iter()
            .copied()
            .max()
            .unwrap_or(1)
            .max(1);
        let q_dim = config.n_head * config.head_dim_k;
        let k_dim = max_head_kv * config.head_dim_k;
        let v_dim = max_head_kv * config.head_dim_v;
        let max_x = config.n_embd.max(config.n_head * config.head_dim_v);

        let x_buf = backend.alloc_shared_f32(max_x)?;
        let sc_bcx_buf = backend.alloc_shared_f32(3 * config.n_embd)?;
        let q_buf = backend.alloc_shared_f32(q_dim)?;
        let k_buf = backend.alloc_shared_f32(k_dim)?;
        let v_buf = backend.alloc_shared_f32(v_dim)?;
        let attn_gate_buf = backend.alloc_shared_f32(config.n_head)?;
        let ffn_gate_buf = backend.alloc_shared_f32(config.n_ff)?;
        let ffn_up_buf = backend.alloc_shared_f32(config.n_ff)?;
        let ffn_act_buf = backend.alloc_shared_f32(config.n_ff)?;
        let out_buf = backend.alloc_shared_f32(config.n_embd)?;
        let logits_buf = backend.alloc_shared_f32(config.vocab_size)?;

        Ok(Self {
            x_buf,
            sc_bcx_buf,
            q_buf,
            k_buf,
            v_buf,
            attn_gate_buf,
            ffn_gate_buf,
            ffn_up_buf,
            ffn_act_buf,
            out_buf,
            logits_buf,
            batch_x_buf: None,
            batch_sc_bcx_buf: None,
            batch_q_buf: None,
            batch_k_buf: None,
            batch_v_buf: None,
            batch_attn_gate_buf: None,
            batch_ffn_gate_buf: None,
            batch_ffn_up_buf: None,
            batch_ffn_act_buf: None,
            batch_out_buf: None,
            batch_cap: 0,
            max_x,
            n_embd: config.n_embd,
            q_dim,
            k_dim,
            v_dim,
            n_head: config.n_head,
            n_ff: config.n_ff,
        })
    }

    fn ensure_batch_capacity(
        &mut self,
        backend: &MetalComputeBackend,
        batch_size: usize,
    ) -> Result<()> {
        if batch_size <= self.batch_cap {
            return Ok(());
        }
        let batch_x_buf = backend.alloc_shared_f32(batch_size * self.max_x)?;
        let batch_sc_bcx_buf = backend.alloc_shared_f32(batch_size * 3 * self.n_embd)?;
        let batch_q_buf = backend.alloc_shared_f32(batch_size * self.q_dim)?;
        let batch_k_buf = backend.alloc_shared_f32(batch_size * self.k_dim)?;
        let batch_v_buf = backend.alloc_shared_f32(batch_size * self.v_dim)?;
        let batch_attn_gate_buf = backend.alloc_shared_f32(batch_size * self.n_head)?;
        let batch_ffn_gate_buf = backend.alloc_shared_f32(batch_size * self.n_ff)?;
        let batch_ffn_up_buf = backend.alloc_shared_f32(batch_size * self.n_ff)?;
        let batch_ffn_act_buf = backend.alloc_shared_f32(batch_size * self.n_ff)?;
        let batch_out_buf = backend.alloc_shared_f32(batch_size * self.n_embd)?;

        self.batch_x_buf = Some(batch_x_buf);
        self.batch_sc_bcx_buf = Some(batch_sc_bcx_buf);
        self.batch_q_buf = Some(batch_q_buf);
        self.batch_k_buf = Some(batch_k_buf);
        self.batch_v_buf = Some(batch_v_buf);
        self.batch_attn_gate_buf = Some(batch_attn_gate_buf);
        self.batch_ffn_gate_buf = Some(batch_ffn_gate_buf);
        self.batch_ffn_up_buf = Some(batch_ffn_up_buf);
        self.batch_ffn_act_buf = Some(batch_ffn_act_buf);
        self.batch_out_buf = Some(batch_out_buf);
        self.batch_cap = batch_size;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn matvec_shortconv_in_proj(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        x: &[f32],
        attn_norm: &[f32],
        rms_eps: f32,
        in_proj: &MatrixRef,
        sc_bcx: &mut [f32],
    ) -> Result<()> {
        let n_embd = x.len();
        rms_norm_into(
            x,
            attn_norm,
            rms_eps,
            &mut self.x_buf.as_mut_slice::<f32>()?[..n_embd],
        );
        let mut enc = backend.begin_batch()?;
        enc.encode_matvec_quant(
            in_proj.qtype,
            weights,
            in_proj.range.start,
            in_proj.out_rows,
            in_proj.in_cols,
            &self.x_buf,
            0,
            &self.sc_bcx_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        sc_bcx.copy_from_slice(&self.sc_bcx_buf.as_slice::<f32>()?[..in_proj.out_rows]);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn matvec_shortconv_out_proj_gated(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        sc_y: &[f32],
        c_slice: &[f32],
        out_proj: &MatrixRef,
        proj: &mut [f32],
    ) -> Result<()> {
        let n_embd = sc_y.len();
        let x_dst = &mut self.x_buf.as_mut_slice::<f32>()?[..n_embd];
        for ((dst, &y_val), &c_val) in x_dst.iter_mut().zip(sc_y.iter()).zip(c_slice.iter()) {
            *dst = y_val * c_val;
        }
        let mut enc = backend.begin_batch()?;
        enc.encode_matvec_quant(
            out_proj.qtype,
            weights,
            out_proj.range.start,
            out_proj.out_rows,
            out_proj.in_cols,
            &self.x_buf,
            0,
            &self.out_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        proj.copy_from_slice(&self.out_buf.as_slice::<f32>()?[..out_proj.out_rows]);
        Ok(())
    }

    /// Execute `[attn_q, attn_k, attn_v, attn_gate]` concurrently in ONE Metal
    /// command buffer sharing the pre-normalized `x_buf` input.
    #[allow(clippy::too_many_arguments)]
    fn matvec_attn_qkv_gate(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        x: &[f32],
        attn_norm: &[f32],
        rms_eps: f32,
        attn: &Lfm3AttnWeights,
        q_out: &mut [f32],
        k_out: &mut [f32],
        v_out: &mut [f32],
        gate_out: &mut [f32],
    ) -> Result<()> {
        let n_embd = x.len();
        rms_norm_into(
            x,
            attn_norm,
            rms_eps,
            &mut self.x_buf.as_mut_slice::<f32>()?[..n_embd],
        );
        let mut enc = backend.begin_concurrent_batch()?;
        enc.encode_matvec_quant(
            attn.attn_q.qtype,
            weights,
            attn.attn_q.range.start,
            attn.attn_q.out_rows,
            attn.attn_q.in_cols,
            &self.x_buf,
            0,
            &self.q_buf,
            0,
        )?;
        enc.encode_matvec_quant(
            attn.attn_k.qtype,
            weights,
            attn.attn_k.range.start,
            attn.attn_k.out_rows,
            attn.attn_k.in_cols,
            &self.x_buf,
            0,
            &self.k_buf,
            0,
        )?;
        enc.encode_matvec_quant(
            attn.attn_v.qtype,
            weights,
            attn.attn_v.range.start,
            attn.attn_v.out_rows,
            attn.attn_v.in_cols,
            &self.x_buf,
            0,
            &self.v_buf,
            0,
        )?;
        enc.encode_matvec_quant(
            attn.attn_gate.qtype,
            weights,
            attn.attn_gate.range.start,
            attn.attn_gate.out_rows,
            attn.attn_gate.in_cols,
            &self.x_buf,
            0,
            &self.attn_gate_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        q_out.copy_from_slice(&self.q_buf.as_slice::<f32>()?[..q_out.len()]);
        k_out.copy_from_slice(&self.k_buf.as_slice::<f32>()?[..k_out.len()]);
        v_out.copy_from_slice(&self.v_buf.as_slice::<f32>()?[..v_out.len()]);
        gate_out.copy_from_slice(&self.attn_gate_buf.as_slice::<f32>()?[..gate_out.len()]);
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

    /// Execute the entire SwiGLU FFN (`[ffn_gate, ffn_up]` concurrently ->
    /// `silu_mul` -> `ffn_down`) inside ONE Metal command buffer with zero
    /// intermediate CPU-GPU copies.
    #[allow(clippy::too_many_arguments)]
    fn fused_swiglu_ffn(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        x: &[f32],
        layer: &Lfm3LayerWeights,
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
            &self.ffn_gate_buf,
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
            &self.ffn_up_buf,
            0,
        )?;
        enc.memory_barrier()?;
        enc.encode_silu_mul(
            &self.ffn_gate_buf,
            0,
            &self.ffn_up_buf,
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

    #[allow(clippy::too_many_arguments)]
    fn matvec_shortconv_in_proj_batch(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        batch_size: usize,
        normed: &[f32],
        in_proj: &MatrixRef,
        sc_bcx: &mut [f32],
    ) -> Result<()> {
        self.ensure_batch_capacity(backend, batch_size)?;
        let x_buf = self.batch_x_buf.as_mut().expect("ensured above");
        x_buf.as_mut_slice::<f32>()?[..normed.len()].copy_from_slice(normed);
        let x_buf = self.batch_x_buf.as_ref().expect("ensured above");
        let sc_bcx_buf = self.batch_sc_bcx_buf.as_ref().expect("ensured above");

        let mut enc = backend.begin_batch()?;
        enc.encode_matvec_multi_token(
            in_proj.qtype,
            weights,
            in_proj.range.start,
            in_proj.out_rows,
            in_proj.in_cols,
            batch_size,
            x_buf,
            0,
            sc_bcx_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        sc_bcx.copy_from_slice(&sc_bcx_buf.as_slice::<f32>()?[..sc_bcx.len()]);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn matvec_single_proj_batch(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        batch_size: usize,
        x_batch: &[f32],
        mat: &MatrixRef,
        out_batch: &mut [f32],
    ) -> Result<()> {
        self.ensure_batch_capacity(backend, batch_size)?;
        let x_buf = self.batch_x_buf.as_mut().expect("ensured above");
        x_buf.as_mut_slice::<f32>()?[..x_batch.len()].copy_from_slice(x_batch);
        let x_buf = self.batch_x_buf.as_ref().expect("ensured above");
        let out_buf = self.batch_out_buf.as_ref().expect("ensured above");

        let mut enc = backend.begin_batch()?;
        enc.encode_matvec_multi_token(
            mat.qtype,
            weights,
            mat.range.start,
            mat.out_rows,
            mat.in_cols,
            batch_size,
            x_buf,
            0,
            out_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        out_batch.copy_from_slice(&out_buf.as_slice::<f32>()?[..out_batch.len()]);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn matvec_attn_qkv_gate_batch(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        batch_size: usize,
        normed: &[f32],
        attn: &Lfm3AttnWeights,
        q_out: &mut [f32],
        k_out: &mut [f32],
        v_out: &mut [f32],
        gate_out: &mut [f32],
    ) -> Result<()> {
        self.ensure_batch_capacity(backend, batch_size)?;
        let x_buf = self.batch_x_buf.as_mut().expect("ensured above");
        x_buf.as_mut_slice::<f32>()?[..normed.len()].copy_from_slice(normed);
        let x_buf = self.batch_x_buf.as_ref().expect("ensured above");
        let q_buf = self.batch_q_buf.as_ref().expect("ensured above");
        let k_buf = self.batch_k_buf.as_ref().expect("ensured above");
        let v_buf = self.batch_v_buf.as_ref().expect("ensured above");
        let gate_buf = self.batch_attn_gate_buf.as_ref().expect("ensured above");

        let mut enc = backend.begin_concurrent_batch()?;
        enc.encode_matvec_multi_token(
            attn.attn_q.qtype,
            weights,
            attn.attn_q.range.start,
            attn.attn_q.out_rows,
            attn.attn_q.in_cols,
            batch_size,
            x_buf,
            0,
            q_buf,
            0,
        )?;
        enc.encode_matvec_multi_token(
            attn.attn_k.qtype,
            weights,
            attn.attn_k.range.start,
            attn.attn_k.out_rows,
            attn.attn_k.in_cols,
            batch_size,
            x_buf,
            0,
            k_buf,
            0,
        )?;
        enc.encode_matvec_multi_token(
            attn.attn_v.qtype,
            weights,
            attn.attn_v.range.start,
            attn.attn_v.out_rows,
            attn.attn_v.in_cols,
            batch_size,
            x_buf,
            0,
            v_buf,
            0,
        )?;
        enc.encode_matvec_multi_token(
            attn.attn_gate.qtype,
            weights,
            attn.attn_gate.range.start,
            attn.attn_gate.out_rows,
            attn.attn_gate.in_cols,
            batch_size,
            x_buf,
            0,
            gate_buf,
            0,
        )?;
        enc.commit_and_wait()?;
        q_out.copy_from_slice(&q_buf.as_slice::<f32>()?[..q_out.len()]);
        k_out.copy_from_slice(&k_buf.as_slice::<f32>()?[..k_out.len()]);
        v_out.copy_from_slice(&v_buf.as_slice::<f32>()?[..v_out.len()]);
        gate_out.copy_from_slice(&gate_buf.as_slice::<f32>()?[..gate_out.len()]);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn fused_swiglu_ffn_batch(
        &mut self,
        backend: &MetalComputeBackend,
        weights: &MetalWeightRegion,
        batch_size: usize,
        normed: &[f32],
        layer: &Lfm3LayerWeights,
        proj: &mut [f32],
    ) -> Result<()> {
        self.ensure_batch_capacity(backend, batch_size)?;
        let x_buf = self.batch_x_buf.as_mut().expect("ensured above");
        x_buf.as_mut_slice::<f32>()?[..normed.len()].copy_from_slice(normed);
        let x_buf = self.batch_x_buf.as_ref().expect("ensured above");
        let gate_buf = self.batch_ffn_gate_buf.as_ref().expect("ensured above");
        let up_buf = self.batch_ffn_up_buf.as_ref().expect("ensured above");
        let act_buf = self.batch_ffn_act_buf.as_ref().expect("ensured above");
        let out_buf = self.batch_out_buf.as_ref().expect("ensured above");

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
        enc.encode_silu_mul(
            gate_buf,
            0,
            up_buf,
            0,
            act_buf,
            0,
            batch_size * layer.ffn_gate.out_rows,
        )?;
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
        proj.copy_from_slice(&out_buf.as_slice::<f32>()?[..proj.len()]);
        Ok(())
    }
}

/// Returns `true` iff `range` fits inside `total_len` and does not straddle
/// a `chunk_cap`-aligned Metal buffer boundary when `chunk_count > 1`.
#[inline]
fn range_in_single_chunk(
    range: &Range<usize>,
    total_len: usize,
    chunk_count: usize,
    chunk_cap: usize,
) -> bool {
    if chunk_count == 0 || range.end > total_len {
        return false;
    }
    if chunk_count == 1 || range.is_empty() {
        return true;
    }
    if chunk_cap == 0 {
        return false;
    }
    range.start / chunk_cap == (range.end - 1) / chunk_cap
}

/// Check at load and dispatch time whether `mat` resolves cleanly inside `gpu`'s
/// registered weight backing without crossing a chunk boundary and with a
/// supported quantization format.
fn matrix_resolvable_on_gpu(gpu: &GpuComputeExecutor, mat: &MatrixRef) -> bool {
    if !gpu.supports_qtype(mat.qtype)
        || mat.range.start > mat.range.end
        || mat.range.end > gpu.weight_bytes()
    {
        return false;
    }
    match gpu {
        GpuComputeExecutor::Metal {
            weights, backend, ..
        } => {
            let page_size = weights.page_size().max(1);
            let max_buf = (backend.device_info().max_buffer_length as usize).max(page_size);
            let chunk_cap = (max_buf / page_size)
                .saturating_mul(page_size)
                .max(page_size);
            range_in_single_chunk(
                &mat.range,
                weights.byte_len(),
                weights.chunk_count(),
                chunk_cap,
            )
        }
        GpuComputeExecutor::Cuda { .. }
        | GpuComputeExecutor::AmdMlir { .. }
        | GpuComputeExecutor::Vulkan { .. }
        | GpuComputeExecutor::OpenCl { .. } => {
            gpu.can_resolve_slice(mat.qtype, mat.range.start, mat.range.len())
        }
    }
}

/// Unified GPU dispatch gate shared between load-time capability probing
/// (`compute_gpu_dispatches_any`) and runtime decode/prefill dispatch.
fn group_eligible_on_gpu(
    gpu: &GpuComputeExecutor,
    min_batch_ops: usize,
    mats: &[&MatrixRef],
    batch_size: usize,
) -> bool {
    if gpu.has_runtime_fallback() {
        return false;
    }
    let total_ops = mats
        .iter()
        .fold(0usize, |acc, m| acc.saturating_add(m.ops()))
        .saturating_mul(batch_size.max(1));
    total_ops >= min_batch_ops
        && mats
            .iter()
            .all(|m| gpu.supports_qtype(m.qtype) && matrix_resolvable_on_gpu(gpu, m))
}

/// Pre-compute at load time whether at least ONE loaded projection passes the
/// GPU dispatch gate so [`NativeLfm3Engine::compute_backend`] reports honest
/// hardware execution (`AGENTS.md` Rule 3).
fn compute_gpu_dispatches_any(
    gpu: &GpuComputeExecutor,
    min_batch_ops: usize,
    layers: &[Lfm3LayerWeights],
    output_weight: &MatrixRef,
) -> bool {
    if group_eligible_on_gpu(gpu, min_batch_ops, &[output_weight], 1) {
        return true;
    }
    for layer in layers {
        match &layer.operator {
            Lfm3OperatorWeights::ShortConv(sc) => {
                if group_eligible_on_gpu(gpu, min_batch_ops, &[&sc.in_proj], 1)
                    || group_eligible_on_gpu(gpu, min_batch_ops, &[&sc.out_proj], 1)
                {
                    return true;
                }
            }
            Lfm3OperatorWeights::Attention(attn) => {
                if group_eligible_on_gpu(
                    gpu,
                    min_batch_ops,
                    &[&attn.attn_q, &attn.attn_k, &attn.attn_v, &attn.attn_gate],
                    1,
                ) || group_eligible_on_gpu(gpu, min_batch_ops, &[&attn.attn_output], 1)
                {
                    return true;
                }
            }
        }
        if group_eligible_on_gpu(
            gpu,
            min_batch_ops,
            &[&layer.ffn_gate, &layer.ffn_up, &layer.ffn_down],
            1,
        ) {
            return true;
        }
    }
    false
}

/// Quantize `batch_size` contiguous `in_cols`-wide activation vectors into
/// `acts_q8[..batch_size]`, reusing existing heap capacity across layers.
fn quantize_batch_q8_into(
    acts_q8: &mut Vec<Q8_0Activation>,
    batch_size: usize,
    in_cols: usize,
    x_batch: &[f32],
) -> Result<()> {
    ensure!(
        x_batch.len() == batch_size * in_cols,
        "quantize_batch_q8_into length mismatch: B={batch_size}, in_cols={in_cols}, x={}",
        x_batch.len()
    );
    if acts_q8.len() < batch_size {
        acts_q8.resize_with(batch_size, Q8_0Activation::new);
    }
    for (act, x_tok) in acts_q8[..batch_size]
        .iter_mut()
        .zip(x_batch.chunks_exact(in_cols))
    {
        act.quantize_into(x_tok)?;
    }
    Ok(())
}

/// Execute `out_batch[t] = mat @ x_batch[t]` for `t in 0..batch_size` on CPU
/// via [`matvec_batch_q8_0_with_acts`] using caller-prepared [`Q8_0Activation`]s
/// (quantizing shared inputs once across Q+K+V+gate and Gate+Up projections).
#[allow(clippy::too_many_arguments)]
fn cpu_matvec_batch_with_acts(
    raw_file: &[u8],
    mat: &MatrixRef,
    batch_size: usize,
    x_batch: &[f32],
    acts_q8: &[Q8_0Activation],
    out_batch: &mut [f32],
    isa: CpuIsa,
    num_threads: usize,
) -> Result<()> {
    ensure!(
        x_batch.len() == batch_size * mat.in_cols && out_batch.len() == batch_size * mat.out_rows,
        "cpu_matvec_batch dimension mismatch: B={batch_size}, mat=[{}, {}], x={}, out={}",
        mat.in_cols,
        mat.out_rows,
        x_batch.len(),
        out_batch.len()
    );
    let w = &raw_file[mat.range.clone()];
    if batch_size <= CPU_PREFILL_BATCH_SIZE {
        let mut xs: [&[f32]; CPU_PREFILL_BATCH_SIZE] = [&[]; CPU_PREFILL_BATCH_SIZE];
        let mut outs: [&mut [f32]; CPU_PREFILL_BATCH_SIZE] = Default::default();
        for (dst, chunk) in xs[..batch_size]
            .iter_mut()
            .zip(x_batch.chunks_exact(mat.in_cols))
        {
            *dst = chunk;
        }
        for (dst, chunk) in outs[..batch_size]
            .iter_mut()
            .zip(out_batch.chunks_exact_mut(mat.out_rows))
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
    let xs: Vec<&[f32]> = x_batch.chunks_exact(mat.in_cols).collect();
    let mut outs: Vec<&mut [f32]> = out_batch.chunks_exact_mut(mat.out_rows).collect();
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

/// Execute `out_batch[t] = mat @ x_batch[t]` for `t in 0..batch_size` on CPU
/// via [`matvec_batch_q8_0_with_acts`], reusing `acts_q8` scratch capacity.
#[allow(clippy::too_many_arguments)]
fn cpu_matvec_batch(
    raw_file: &[u8],
    mat: &MatrixRef,
    batch_size: usize,
    x_batch: &[f32],
    acts_q8: &mut Vec<Q8_0Activation>,
    out_batch: &mut [f32],
    isa: CpuIsa,
    num_threads: usize,
) -> Result<()> {
    if uses_q8_0_activation(mat.qtype) {
        quantize_batch_q8_into(acts_q8, batch_size, mat.in_cols, x_batch)?;
        cpu_matvec_batch_with_acts(
            raw_file,
            mat,
            batch_size,
            x_batch,
            &acts_q8[..batch_size],
            out_batch,
            isa,
            num_threads,
        )
    } else {
        cpu_matvec_batch_with_acts(
            raw_file,
            mat,
            batch_size,
            x_batch,
            &[],
            out_batch,
            isa,
            num_threads,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_shortconv_in_proj(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    x: &[f32],
    attn_norm: &[f32],
    rms_eps: f32,
    in_proj: &MatrixRef,
    normed_scratch: &mut [f32],
    sc_bcx: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms
            .matvec_shortconv_in_proj(backend, weights, x, attn_norm, rms_eps, in_proj, sc_bcx);
    }
    rms_norm_into(x, attn_norm, rms_eps, normed_scratch);
    gpu.matvec_quant(
        in_proj.qtype,
        in_proj.range.start,
        in_proj.out_rows,
        in_proj.in_cols,
        normed_scratch,
        sc_bcx,
    )
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_shortconv_out_proj_gated(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    sc_y: &[f32],
    c_slice: &[f32],
    out_proj: &MatrixRef,
    gated_scratch: &mut [f32],
    proj: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_shortconv_out_proj_gated(backend, weights, sc_y, c_slice, out_proj, proj);
    }
    for ((dst, &y_val), &c_val) in gated_scratch
        .iter_mut()
        .zip(sc_y.iter())
        .zip(c_slice.iter())
    {
        *dst = y_val * c_val;
    }
    gpu.matvec_quant(
        out_proj.qtype,
        out_proj.range.start,
        out_proj.out_rows,
        out_proj.in_cols,
        gated_scratch,
        proj,
    )
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_attn_qkv_gate(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    x: &[f32],
    attn_norm: &[f32],
    rms_eps: f32,
    attn: &Lfm3AttnWeights,
    normed_scratch: &mut [f32],
    q_out: &mut [f32],
    k_out: &mut [f32],
    v_out: &mut [f32],
    gate_out: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_attn_qkv_gate(
            backend, weights, x, attn_norm, rms_eps, attn, q_out, k_out, v_out, gate_out,
        );
    }
    rms_norm_into(x, attn_norm, rms_eps, normed_scratch);
    let mut jobs = [
        GpuMatvecJob {
            qtype: attn.attn_q.qtype,
            byte_offset: attn.attn_q.range.start,
            out_rows: attn.attn_q.out_rows,
            in_cols: attn.attn_q.in_cols,
            x: normed_scratch,
            out: q_out,
        },
        GpuMatvecJob {
            qtype: attn.attn_k.qtype,
            byte_offset: attn.attn_k.range.start,
            out_rows: attn.attn_k.out_rows,
            in_cols: attn.attn_k.in_cols,
            x: normed_scratch,
            out: k_out,
        },
        GpuMatvecJob {
            qtype: attn.attn_v.qtype,
            byte_offset: attn.attn_v.range.start,
            out_rows: attn.attn_v.out_rows,
            in_cols: attn.attn_v.in_cols,
            x: normed_scratch,
            out: v_out,
        },
        GpuMatvecJob {
            qtype: attn.attn_gate.qtype,
            byte_offset: attn.attn_gate.range.start,
            out_rows: attn.attn_gate.out_rows,
            in_cols: attn.attn_gate.in_cols,
            x: normed_scratch,
            out: gate_out,
        },
    ];
    gpu.matvec_quant_batch(&mut jobs)
}

fn gpu_matvec_attn_output(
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
fn gpu_fused_swiglu_ffn(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    x: &[f32],
    layer: &Lfm3LayerWeights,
    rms_eps: f32,
    normed_scratch: &mut [f32],
    ffn_gate: &mut [f32],
    ffn_up: &mut [f32],
    proj: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.fused_swiglu_ffn(backend, weights, x, layer, rms_eps, proj);
    }
    rms_norm_into(x, &layer.ffn_norm, rms_eps, normed_scratch);
    if let Some((vk, vk_weights)) = gpu.as_vulkan() {
        return vk.fused_swiglu_ffn(
            vk_weights,
            1,
            normed_scratch,
            (
                layer.ffn_gate.qtype,
                layer.ffn_gate.range.start,
                layer.ffn_gate.out_rows,
                layer.ffn_gate.in_cols,
            ),
            (
                layer.ffn_up.qtype,
                layer.ffn_up.range.start,
                layer.ffn_up.out_rows,
                layer.ffn_up.in_cols,
            ),
            (
                layer.ffn_down.qtype,
                layer.ffn_down.range.start,
                layer.ffn_down.out_rows,
                layer.ffn_down.in_cols,
            ),
            proj,
        );
    }
    {
        let mut jobs = [
            GpuMatvecJob {
                qtype: layer.ffn_gate.qtype,
                byte_offset: layer.ffn_gate.range.start,
                out_rows: layer.ffn_gate.out_rows,
                in_cols: layer.ffn_gate.in_cols,
                x: normed_scratch,
                out: ffn_gate,
            },
            GpuMatvecJob {
                qtype: layer.ffn_up.qtype,
                byte_offset: layer.ffn_up.range.start,
                out_rows: layer.ffn_up.out_rows,
                in_cols: layer.ffn_up.in_cols,
                x: normed_scratch,
                out: ffn_up,
            },
        ];
        gpu.matvec_quant_batch(&mut jobs)?;
    }
    silu_mul_inplace(ffn_gate, ffn_up);
    gpu.matvec_quant(
        layer.ffn_down.qtype,
        layer.ffn_down.range.start,
        layer.ffn_down.out_rows,
        layer.ffn_down.in_cols,
        ffn_gate,
        proj,
    )
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_logits(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    x: &[f32],
    output_norm: &[f32],
    rms_eps: f32,
    output_weight: &MatrixRef,
    normed_scratch: &mut [f32],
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

fn gpu_matvec_multi_token_generic(
    gpu: &GpuComputeExecutor,
    mat: &MatrixRef,
    batch_size: usize,
    x_batch: &[f32],
    out_batch: &mut [f32],
) -> Result<()> {
    gpu.matvec_quant_multi_token(
        mat.qtype,
        mat.range.start,
        mat.out_rows,
        mat.in_cols,
        batch_size,
        x_batch,
        out_batch,
    )
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_shortconv_in_proj_batch(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    batch_size: usize,
    normed: &[f32],
    in_proj: &MatrixRef,
    sc_bcx: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms
            .matvec_shortconv_in_proj_batch(backend, weights, batch_size, normed, in_proj, sc_bcx);
    }
    gpu_matvec_multi_token_generic(gpu, in_proj, batch_size, normed, sc_bcx)
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_single_proj_batch(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    batch_size: usize,
    x_batch: &[f32],
    mat: &MatrixRef,
    out_batch: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_single_proj_batch(backend, weights, batch_size, x_batch, mat, out_batch);
    }
    gpu_matvec_multi_token_generic(gpu, mat, batch_size, x_batch, out_batch)
}

#[allow(clippy::too_many_arguments)]
fn gpu_matvec_attn_qkv_gate_batch(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    batch_size: usize,
    normed: &[f32],
    attn: &Lfm3AttnWeights,
    q_out: &mut [f32],
    k_out: &mut [f32],
    v_out: &mut [f32],
    gate_out: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.matvec_attn_qkv_gate_batch(
            backend, weights, batch_size, normed, attn, q_out, k_out, v_out, gate_out,
        );
    }
    if let Some((vk, vk_weights)) = gpu.as_vulkan() {
        let mut jobs = [
            super::gpu_vulkan::VulkanMultiTokenJob {
                qtype: attn.attn_q.qtype,
                byte_offset: attn.attn_q.range.start,
                out_rows: attn.attn_q.out_rows,
                in_cols: attn.attn_q.in_cols,
                out_batch: q_out,
            },
            super::gpu_vulkan::VulkanMultiTokenJob {
                qtype: attn.attn_k.qtype,
                byte_offset: attn.attn_k.range.start,
                out_rows: attn.attn_k.out_rows,
                in_cols: attn.attn_k.in_cols,
                out_batch: k_out,
            },
            super::gpu_vulkan::VulkanMultiTokenJob {
                qtype: attn.attn_v.qtype,
                byte_offset: attn.attn_v.range.start,
                out_rows: attn.attn_v.out_rows,
                in_cols: attn.attn_v.in_cols,
                out_batch: v_out,
            },
            super::gpu_vulkan::VulkanMultiTokenJob {
                qtype: attn.attn_gate.qtype,
                byte_offset: attn.attn_gate.range.start,
                out_rows: attn.attn_gate.out_rows,
                in_cols: attn.attn_gate.in_cols,
                out_batch: gate_out,
            },
        ];
        return vk.matvec_quant_multi_token_batch(vk_weights, batch_size, normed, &mut jobs);
    }
    gpu_matvec_multi_token_generic(gpu, &attn.attn_q, batch_size, normed, q_out)?;
    gpu_matvec_multi_token_generic(gpu, &attn.attn_k, batch_size, normed, k_out)?;
    gpu_matvec_multi_token_generic(gpu, &attn.attn_v, batch_size, normed, v_out)?;
    gpu_matvec_multi_token_generic(gpu, &attn.attn_gate, batch_size, normed, gate_out)
}

#[allow(clippy::too_many_arguments)]
fn gpu_fused_swiglu_ffn_batch(
    gpu: &GpuComputeExecutor,
    metal_scratch: Option<&mut MetalScratchBuffers>,
    batch_size: usize,
    normed: &[f32],
    layer: &Lfm3LayerWeights,
    ffn_gate: &mut [f32],
    ffn_up: &mut [f32],
    proj: &mut [f32],
) -> Result<()> {
    if let (Some((backend, weights)), Some(ms)) = (gpu.as_metal(), metal_scratch) {
        return ms.fused_swiglu_ffn_batch(backend, weights, batch_size, normed, layer, proj);
    }
    if let Some((vk, vk_weights)) = gpu.as_vulkan() {
        return vk.fused_swiglu_ffn(
            vk_weights,
            batch_size,
            normed,
            (
                layer.ffn_gate.qtype,
                layer.ffn_gate.range.start,
                layer.ffn_gate.out_rows,
                layer.ffn_gate.in_cols,
            ),
            (
                layer.ffn_up.qtype,
                layer.ffn_up.range.start,
                layer.ffn_up.out_rows,
                layer.ffn_up.in_cols,
            ),
            (
                layer.ffn_down.qtype,
                layer.ffn_down.range.start,
                layer.ffn_down.out_rows,
                layer.ffn_down.in_cols,
            ),
            proj,
        );
    }
    gpu_matvec_multi_token_generic(gpu, &layer.ffn_gate, batch_size, normed, ffn_gate)?;
    gpu_matvec_multi_token_generic(gpu, &layer.ffn_up, batch_size, normed, ffn_up)?;
    silu_mul_inplace(ffn_gate, ffn_up);
    gpu_matvec_multi_token_generic(gpu, &layer.ffn_down, batch_size, ffn_gate, proj)
}

fn resolve_metal_min_batch_ops() -> usize {
    if let Ok(raw) = std::env::var("SELFWARE_METAL_MIN_OPS") {
        if let Ok(n) = raw.trim().parse::<usize>() {
            return n;
        }
    }
    DEFAULT_METAL_MIN_BATCH_OPS
}

// ============================================================================
// Single-Command-Buffer Apple Metal GPU Decode & Prefill State (F16 & Q4_0)
// ============================================================================

#[inline]
fn parse_lfm3_single_cb_flag(raw: &str) -> bool {
    !matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "0" | "false" | "off" | "no"
    )
}

/// Returns `true` when `SELFWARE_LFM3_METAL_SINGLE_CB` is not explicitly
/// disabled (`"0"`, `"false"`, `"off"`, `"no"`). Defaults to `true`.
fn lfm3_metal_single_cb_enabled() -> bool {
    match std::env::var("SELFWARE_LFM3_METAL_SINGLE_CB") {
        Ok(raw) => parse_lfm3_single_cb_flag(&raw),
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
    range_in_single_chunk(
        &(byte_offset..end),
        region.byte_len(),
        region.chunk_count(),
        chunk_cap,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lfm3MetalKvPrecision {
    /// IEEE 754 `half` (`F16`, 2 bytes / element) with FlashAttention-2 decode.
    F16,
    /// Group-Salient Quantization (`GsqQ4_0`, `42 B / 64`, ~3.05× smaller than
    /// `F16`) preserving top-2 FP16 outlier channels per 64 dims + FWHT `Q4_0`.
    GsqQ4_0,
    /// True 4-bit Sylvester-FWHT `RotatedQ4_0` (`18 B / 32`, ~3.56× smaller
    /// than `F16`) with direct 4-bit GPU FlashAttention-2 decode.
    RotatedQ4_0,
    /// True 3.5-bit TurboQuant+QJL Key (`28 B / 64`) + 2.25-bit randomized-FWHT
    /// Lloyd-Max Value (`18 B / 64`, `5.57x` smaller than `F16`, `11.13x` vs `F32`)
    /// with native Apple Metal GPU single-CB FlashAttention-2 decode.
    TurboQuantK3V2,
    /// TurboQuant asymmetric 4-bit Key / 2-bit Lloyd-Max Value (`RotatedQ4K2V`,
    /// ~4.74× smaller than `F16`).
    RotatedQ4K2V,
    /// TurboQuant extreme 2-bit Sylvester-FWHT Lloyd-Max (`RotatedQ2_0`,
    /// ~7.11× smaller than `F16`).
    RotatedQ2_0,
}

impl Lfm3MetalKvPrecision {
    /// Resolve the GPU KV storage precision for single-command-buffer Metal
    /// decode.
    ///
    /// - Hardware-adaptive auto mode (`requested == None`): activates
    ///   single-CB Metal automatically (`GsqQ4_0` / `RotatedQ4_0` /
    ///   `RotatedQ4K2V` / `TurboQuantK3V2` / `RotatedQ2_0` on compressed plans,
    ///   `F16` otherwise) and reports the live GPU precision honestly via
    ///   [`NativeLfm3Engine::kv_stats`].
    /// - Explicit `F16` / `F32`: activates single-CB Metal `F16`.
    /// - Explicit `GsqQ4_0` / `RotatedQ4_0` / `RotatedQ4K2V` / `TurboQuantK3V2` /
    ///   `RotatedQ2_0`: activates single-CB Metal compressed KV directly on GPU.
    /// - Explicit `Q8_0`: keeps the per-op Metal + CPU `Q8_0` `KvCache` path
    ///   so `kv_stats().precision` remains exact `Q8_0` (`AGENTS.md` Rule 3).
    #[inline]
    fn resolve(requested: Option<KvPrecision>, chosen: KvPrecision) -> Option<Self> {
        match requested {
            Some(KvPrecision::Q8_0) => None,
            Some(KvPrecision::GsqQ4_0) => Some(Self::GsqQ4_0),
            Some(KvPrecision::RotatedQ4_0) => Some(Self::RotatedQ4_0),
            Some(KvPrecision::RotatedQ4K2V) => Some(Self::RotatedQ4K2V),
            Some(KvPrecision::TurboQuantK3V2) => Some(Self::TurboQuantK3V2),
            Some(KvPrecision::RotatedQ2_0) => Some(Self::RotatedQ2_0),
            Some(KvPrecision::F16 | KvPrecision::F32) => Some(Self::F16),
            None => Some(match chosen {
                KvPrecision::GsqQ4_0 => Self::GsqQ4_0,
                KvPrecision::RotatedQ4_0 => Self::RotatedQ4_0,
                KvPrecision::RotatedQ4K2V => Self::RotatedQ4K2V,
                KvPrecision::TurboQuantK3V2 => Self::TurboQuantK3V2,
                KvPrecision::RotatedQ2_0 => Self::RotatedQ2_0,
                KvPrecision::F32 | KvPrecision::F16 | KvPrecision::Q8_0 => Self::F16,
            }),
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

struct Lfm3MetalShortConvLayer {
    conv_state: MetalBuffer,
    cursor: u32,
}

struct Lfm3MetalAttnLayer {
    n_head_kv: usize,
    is_swa: bool,
    kv_capacity: usize,
    k_buf_bytes: usize,
    v_buf_bytes: usize,
    k_cache: Option<MetalBuffer>,
    v_cache: Option<MetalBuffer>,
    custom_inv_freq: Option<MetalBuffer>,
}

enum Lfm3MetalLayerState {
    ShortConv(Lfm3MetalShortConvLayer),
    Attention(Lfm3MetalAttnLayer),
}

struct Lfm3MetalPrefillScratch {
    capacity_tokens: usize,
    x: MetalBuffer,
    norm: MetalBuffer,
    sc_bcx: MetalBuffer,
    sc_gated: MetalBuffer,
    q: MetalBuffer,
    k: MetalBuffer,
    v: MetalBuffer,
    attn_gate: MetalBuffer,
    attn_out: MetalBuffer,
    proj: MetalBuffer,
    ffn_gate: MetalBuffer,
    ffn_up: MetalBuffer,
    ffn_hidden: MetalBuffer,
}

impl Lfm3MetalPrefillScratch {
    fn allocate(
        metal: &MetalComputeBackend,
        cfg: &Lfm3Config,
        capacity_tokens: usize,
    ) -> Result<Self> {
        let max_head_kv = cfg.head_count_kv.iter().copied().max().unwrap_or(1).max(1);
        let q_dim = cfg.n_head * cfg.head_dim_k;
        let k_dim = max_head_kv * cfg.head_dim_k;
        let v_dim = max_head_kv * cfg.head_dim_v;
        Ok(Self {
            capacity_tokens,
            x: metal.alloc_shared_f32(capacity_tokens * cfg.n_embd)?,
            norm: metal.alloc_shared_f32(capacity_tokens * cfg.n_embd)?,
            sc_bcx: metal.alloc_shared_f32(capacity_tokens * 3 * cfg.n_embd)?,
            sc_gated: metal.alloc_shared_f32(capacity_tokens * cfg.n_embd)?,
            q: metal.alloc_shared_f32(capacity_tokens * q_dim)?,
            k: metal.alloc_shared_f32(capacity_tokens * k_dim)?,
            v: metal.alloc_shared_f32(capacity_tokens * v_dim)?,
            attn_gate: metal.alloc_shared_f32(capacity_tokens * cfg.n_head)?,
            attn_out: metal.alloc_shared_f32(capacity_tokens * q_dim)?,
            proj: metal.alloc_shared_f32(capacity_tokens * cfg.n_embd)?,
            ffn_gate: metal.alloc_shared_f32(capacity_tokens * cfg.n_ff)?,
            ffn_up: metal.alloc_shared_f32(capacity_tokens * cfg.n_ff)?,
            ffn_hidden: metal.alloc_shared_f32(capacity_tokens * cfg.n_ff)?,
        })
    }
}

#[derive(Clone)]
struct Lfm3MetalCheckpoint {
    seq_len: usize,
    token_hash: u64,
    had_swa_eviction: bool,
    /// Snapshotted GPU `ShortConv` ring states `(layer_idx, cursor, conv_state_f32)`.
    shortconv_layers: Vec<(usize, u32, Vec<f32>)>,
    /// Snapshotted GPU SWA KV ring bytes `(layer_idx, k_bytes, v_bytes)`.
    /// Full-attention GPU KV slabs are strictly append-only (`0..max_context`)
    /// and never duplicated.
    swa_layers: Vec<(usize, Vec<u8>, Vec<u8>)>,
}

#[derive(Clone)]
enum Lfm3PrefixCheckpoint {
    Cpu(KvPrefixCheckpoint),
    Metal(Lfm3MetalCheckpoint),
}

impl Lfm3PrefixCheckpoint {
    #[inline]
    fn seq_len(&self) -> usize {
        match self {
            Self::Cpu(c) => c.seq_len(),
            Self::Metal(c) => c.seq_len,
        }
    }

    #[inline]
    fn token_hash(&self) -> u64 {
        match self {
            Self::Cpu(c) => c.token_hash(),
            Self::Metal(c) => c.token_hash,
        }
    }
}

/// Persistent single-command-buffer Apple Metal GPU decode & batched prefill
/// state for LFM3 hybrid models (`ShortConv` ring buffers + lazy SWA-capped and
/// Full-Attention `F16` / 4-bit `RotatedQ4_0` GPU KV caches).
///
/// **CRITICAL DROP ORDER**: `metal_single_cb: Option<Lfm3MetalDecodeState>`
/// MUST be declared strictly BEFORE `metal_scratch`, `gpu`, and `gguf` on
/// [`NativeLfm3Engine`] so every owned `MTLBuffer` releases prior to
/// `MTLCommandQueue`/`MTLDevice` teardown and prior to `mmap` unmap.
struct Lfm3MetalDecodeState {
    kv_precision: Lfm3MetalKvPrecision,
    layers: Vec<Lfm3MetalLayerState>,
    inv_freq_swa: MetalBuffer,
    inv_freq_full: MetalBuffer,
    x: MetalBuffer,
    norm: MetalBuffer,
    sc_bcx: MetalBuffer,
    sc_gated: MetalBuffer,
    q: MetalBuffer,
    k: MetalBuffer,
    v: MetalBuffer,
    attn_gate: MetalBuffer,
    attn_out: MetalBuffer,
    proj: MetalBuffer,
    ffn_gate: MetalBuffer,
    ffn_up: MetalBuffer,
    ffn_hidden: MetalBuffer,
    logits: MetalBuffer,
    prefill: Option<Lfm3MetalPrefillScratch>,
    gpu_seq_len: usize,
    had_swa_eviction: bool,
    shortconv_state_bytes: usize,
    head_dim: usize,
}

impl Lfm3MetalDecodeState {
    #[allow(clippy::too_many_arguments)]
    fn try_new(
        metal: &MetalComputeBackend,
        weight_region: &MetalWeightRegion,
        config: &Lfm3Config,
        kv_precision: Lfm3MetalKvPrecision,
        output_weight: &MatrixRef,
        output_norm_ref: DenseTensorRef,
        layers: &[Lfm3LayerWeights],
        inv_freq_swa: &[f64],
        inv_freq_full: &[f64],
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
                "LFM3 Metal single-CB disabled: head_dim outside GPU kernel bounds"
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
                "LFM3 Metal single-CB disabled: invalid rope_dim"
            );
            return Ok(None);
        }
        if config.shortconv_l_cache <= 1
            || !config.rms_eps.is_finite()
            || config.rms_eps <= 0.0
            || config
                .shortconv_l_cache
                .checked_mul(config.n_embd)
                .and_then(|n| u32::try_from(n).ok())
                .is_none()
        {
            tracing::debug!(
                l_cache = config.shortconv_l_cache,
                n_embd = config.n_embd,
                rms_eps = config.rms_eps,
                "LFM3 Metal single-CB disabled: ShortConv or RMSNorm bounds invalid"
            );
            return Ok(None);
        }

        // 2. Verify EVERY matrix & dense norm/conv weight resolves cleanly inside
        //    a single MetalWeightRegion chunk and uses a supported GPU format.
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
                "LFM3 Metal single-CB disabled: output_weight or output_norm not single-chunk GPU eligible"
            );
            return Ok(None);
        }
        for (l, layer) in layers.iter().enumerate() {
            let common_ok = check_dense(layer.attn_norm_ref)
                && check_dense(layer.ffn_norm_ref)
                && layer.post_attention_norm_ref.is_none_or(check_dense)
                && layer.post_ffw_norm_ref.is_none_or(check_dense)
                && check_mat(&layer.ffn_gate)
                && check_mat(&layer.ffn_up)
                && check_mat(&layer.ffn_down);
            let op_ok = match &layer.operator {
                Lfm3OperatorWeights::ShortConv(sc) => {
                    check_mat(&sc.in_proj)
                        && check_dense(sc.conv_weight_ref)
                        && check_mat(&sc.out_proj)
                }
                Lfm3OperatorWeights::Attention(attn) => {
                    check_mat(&attn.attn_q)
                        && check_mat(&attn.attn_k)
                        && check_mat(&attn.attn_v)
                        && check_mat(&attn.attn_gate)
                        && check_mat(&attn.attn_output)
                        && check_dense(attn.attn_q_norm_ref)
                        && check_dense(attn.attn_k_norm_ref)
                }
            };
            if !common_ok || !op_ok {
                tracing::debug!(
                    layer = l,
                    "LFM3 Metal single-CB disabled: layer tensor not single-chunk GPU eligible"
                );
                return Ok(None);
            }
        }

        // 3. Measured GPU working-set budget check (AGENTS.md Rule 4).
        let (k_head_bytes, v_head_bytes) = kv_precision.kv_head_bytes(config.head_dim_k);
        let info = metal.device_info();
        let d_conv = config.shortconv_l_cache - 1;
        let sc_state_elems = d_conv
            .checked_mul(config.n_embd)
            .ok_or_else(|| anyhow::anyhow!("LFM3 GPU ShortConv state size overflow"))?;
        let sc_bytes_per_layer =
            (sc_state_elems as u64).saturating_mul(std::mem::size_of::<f32>() as u64);

        let mut total_shortconv_bytes = 0u64;
        let mut total_kv_bytes = 0u64;
        for (l, layer) in layers.iter().enumerate() {
            match &layer.operator {
                Lfm3OperatorWeights::ShortConv(_) => {
                    total_shortconv_bytes =
                        total_shortconv_bytes.saturating_add(sc_bytes_per_layer);
                }
                Lfm3OperatorWeights::Attention(attn) => {
                    let kv_capacity = if attn.is_swa {
                        config.sliding_window.min(config.max_context)
                    } else {
                        config.max_context
                    };
                    let k_buf_bytes = kv_capacity
                        .checked_mul(attn.n_head_kv)
                        .and_then(|n| n.checked_mul(k_head_bytes))
                        .ok_or_else(|| anyhow::anyhow!("LFM3 GPU K buffer byte size overflow"))?;
                    let v_buf_bytes = kv_capacity
                        .checked_mul(attn.n_head_kv)
                        .and_then(|n| n.checked_mul(v_head_bytes))
                        .ok_or_else(|| anyhow::anyhow!("LFM3 GPU V buffer byte size overflow"))?;
                    let max_buf_bytes = k_buf_bytes.max(v_buf_bytes);
                    if info.max_buffer_length > 0 && (max_buf_bytes as u64) > info.max_buffer_length
                    {
                        tracing::debug!(
                            layer = l,
                            k_buf_bytes,
                            v_buf_bytes,
                            max_buffer_length = info.max_buffer_length,
                            "LFM3 Metal single-CB disabled: per-layer GPU KV buffer exceeds maxBufferLength"
                        );
                        return Ok(None);
                    }
                    total_kv_bytes = total_kv_bytes
                        .saturating_add(k_buf_bytes as u64)
                        .saturating_add(v_buf_bytes as u64);
                }
            }
        }

        let total_state_bytes = total_shortconv_bytes.saturating_add(total_kv_bytes);
        let Some(max_state_budget) = metal_single_cb_state_budget_bytes(
            info.recommended_max_working_set_bytes,
            weight_region.byte_len() as u64,
        ) else {
            tracing::debug!(
                recommended_max_working_set_bytes = info.recommended_max_working_set_bytes,
                weight_bytes = weight_region.byte_len(),
                max_context = config.max_context,
                kv_precision = %kv_precision.as_kv_precision(),
                "LFM3 Metal single-CB disabled: working-set size unmeasured or exhausted by weights"
            );
            return Ok(None);
        };
        if total_state_bytes > max_state_budget {
            tracing::debug!(
                total_state_bytes,
                max_state_budget,
                max_context = config.max_context,
                kv_precision = %kv_precision.as_kv_precision(),
                "LFM3 Metal single-CB disabled: GPU KV + ShortConv footprint exceeds working-set budget"
            );
            return Ok(None);
        }

        // 4. Allocate persistent ShortConv GPU ring states (explicitly zeroed),
        //    RoPE inverse frequency tables, and lazy Attention KV slots.
        let mut gpu_layers = Vec::with_capacity(config.n_layers);
        let mut shortconv_state_bytes = 0usize;
        for layer in layers {
            match &layer.operator {
                Lfm3OperatorWeights::ShortConv(_) => {
                    let mut conv_state = metal.alloc_shared_f32(sc_state_elems)?;
                    conv_state.as_mut_slice::<f32>()?.fill(0.0);
                    shortconv_state_bytes =
                        shortconv_state_bytes.saturating_add(conv_state.byte_len());
                    gpu_layers.push(Lfm3MetalLayerState::ShortConv(Lfm3MetalShortConvLayer {
                        conv_state,
                        cursor: 0,
                    }));
                }
                Lfm3OperatorWeights::Attention(attn) => {
                    let kv_capacity = if attn.is_swa {
                        config.sliding_window.min(config.max_context)
                    } else {
                        config.max_context
                    };
                    let k_buf_bytes = kv_capacity * attn.n_head_kv * k_head_bytes;
                    let v_buf_bytes = kv_capacity * attn.n_head_kv * v_head_bytes;
                    let custom_inv_freq = match &attn.custom_inv_freq {
                        Some(inv) => {
                            let inv_f32: Vec<f32> = inv.iter().map(|&v| v as f32).collect();
                            Some(metal.upload_f32(&inv_f32)?)
                        }
                        None => None,
                    };
                    gpu_layers.push(Lfm3MetalLayerState::Attention(Lfm3MetalAttnLayer {
                        n_head_kv: attn.n_head_kv,
                        is_swa: attn.is_swa,
                        kv_capacity,
                        k_buf_bytes,
                        v_buf_bytes,
                        k_cache: None,
                        v_cache: None,
                        custom_inv_freq,
                    }));
                }
            }
        }

        let inv_swa_f32: Vec<f32> = inv_freq_swa.iter().map(|&v| v as f32).collect();
        let inv_full_f32: Vec<f32> = inv_freq_full.iter().map(|&v| v as f32).collect();
        let inv_freq_swa_buf = metal.upload_f32(&inv_swa_f32)?;
        let inv_freq_full_buf = metal.upload_f32(&inv_full_f32)?;

        let max_head_kv = config
            .head_count_kv
            .iter()
            .copied()
            .max()
            .unwrap_or(1)
            .max(1);
        let q_dim = config.n_head * config.head_dim_k;
        let k_dim = max_head_kv * config.head_dim_k;
        let v_dim = max_head_kv * config.head_dim_v;

        tracing::info!(
            gpu = %info.name,
            zero_copy = weight_region.is_zero_copy(),
            n_layers = config.n_layers,
            shortconv_layers = config.num_shortconv_layers(),
            swa_layers = config.num_swa_layers(),
            full_attn_layers = config.num_full_attn_layers(),
            kv_precision = %kv_precision.as_kv_precision(),
            max_kv_mib = total_kv_bytes as f64 / (1024.0 * 1024.0),
            shortconv_kib = shortconv_state_bytes as f64 / 1024.0,
            "NativeLfm3Engine activated single-command-buffer Metal GPU decode"
        );

        Ok(Some(Self {
            kv_precision,
            layers: gpu_layers,
            inv_freq_swa: inv_freq_swa_buf,
            inv_freq_full: inv_freq_full_buf,
            x: metal.alloc_shared_f32(config.n_embd)?,
            norm: metal.alloc_shared_f32(config.n_embd)?,
            sc_bcx: metal.alloc_shared_f32(3 * config.n_embd)?,
            sc_gated: metal.alloc_shared_f32(config.n_embd)?,
            q: metal.alloc_shared_f32(q_dim)?,
            k: metal.alloc_shared_f32(k_dim)?,
            v: metal.alloc_shared_f32(v_dim)?,
            attn_gate: metal.alloc_shared_f32(config.n_head)?,
            attn_out: metal.alloc_shared_f32(q_dim)?,
            proj: metal.alloc_shared_f32(config.n_embd)?,
            ffn_gate: metal.alloc_shared_f32(config.n_ff)?,
            ffn_up: metal.alloc_shared_f32(config.n_ff)?,
            ffn_hidden: metal.alloc_shared_f32(config.n_ff)?,
            logits: metal.alloc_shared_f32(config.vocab_size)?,
            prefill: None,
            gpu_seq_len: 0,
            had_swa_eviction: false,
            shortconv_state_bytes,
            head_dim: config.head_dim_k,
        }))
    }

    fn ensure_kv_allocated(&mut self, metal: &MetalComputeBackend) -> Result<()> {
        for layer in &mut self.layers {
            if let Lfm3MetalLayerState::Attention(attn) = layer {
                if attn.k_cache.is_none() {
                    attn.k_cache = Some(match self.kv_precision {
                        Lfm3MetalKvPrecision::F16 => metal
                            .alloc_shared_f16(attn.kv_capacity * attn.n_head_kv * self.head_dim)?,
                        Lfm3MetalKvPrecision::GsqQ4_0
                        | Lfm3MetalKvPrecision::RotatedQ4_0
                        | Lfm3MetalKvPrecision::RotatedQ4K2V
                        | Lfm3MetalKvPrecision::TurboQuantK3V2
                        | Lfm3MetalKvPrecision::RotatedQ2_0 => {
                            metal.alloc_shared_bytes(attn.k_buf_bytes)?
                        }
                    });
                }
                if attn.v_cache.is_none() {
                    attn.v_cache = Some(match self.kv_precision {
                        Lfm3MetalKvPrecision::F16 => metal
                            .alloc_shared_f16(attn.kv_capacity * attn.n_head_kv * self.head_dim)?,
                        Lfm3MetalKvPrecision::GsqQ4_0
                        | Lfm3MetalKvPrecision::RotatedQ4_0
                        | Lfm3MetalKvPrecision::RotatedQ4K2V
                        | Lfm3MetalKvPrecision::TurboQuantK3V2
                        | Lfm3MetalKvPrecision::RotatedQ2_0 => {
                            metal.alloc_shared_bytes(attn.v_buf_bytes)?
                        }
                    });
                }
            }
        }
        Ok(())
    }

    fn ensure_prefill_scratch(
        &mut self,
        metal: &MetalComputeBackend,
        cfg: &Lfm3Config,
        min_tokens: usize,
    ) -> Result<()> {
        let need_alloc = match &self.prefill {
            Some(pf) => pf.capacity_tokens < min_tokens,
            None => true,
        };
        if need_alloc {
            let cap = min_tokens.max(METAL_PREFILL_BATCH_SIZE);
            self.prefill = Some(Lfm3MetalPrefillScratch::allocate(metal, cfg, cap)?);
        }
        Ok(())
    }

    /// Reclaim lazy GPU attention KV buffers back to Metal UMA (0 KV bytes),
    /// zero all persistent `ShortConv` ring buffers, and reset sequence tracking.
    fn reset_state(&mut self) {
        for layer in &mut self.layers {
            match layer {
                Lfm3MetalLayerState::ShortConv(sc) => {
                    if let Ok(slice) = sc.conv_state.as_mut_slice::<f32>() {
                        slice.fill(0.0);
                    }
                    sc.cursor = 0;
                }
                Lfm3MetalLayerState::Attention(attn) => {
                    attn.k_cache = None;
                    attn.v_cache = None;
                }
            }
        }
        self.gpu_seq_len = 0;
        self.had_swa_eviction = false;
    }

    fn record_written_pos(&mut self, max_pos: usize) {
        self.gpu_seq_len = self.gpu_seq_len.max(max_pos + 1);
        for layer in &self.layers {
            if let Lfm3MetalLayerState::Attention(attn) = layer {
                if attn.is_swa && max_pos >= attn.kv_capacity {
                    self.had_swa_eviction = true;
                    break;
                }
            }
        }
    }

    fn can_truncate_prefix_losslessly(&self, target_seq_len: usize) -> bool {
        if target_seq_len > self.gpu_seq_len {
            return false;
        }
        if target_seq_len > 0 {
            for layer in &self.layers {
                if let Lfm3MetalLayerState::Attention(attn) = layer {
                    if attn.k_cache.is_none() || attn.v_cache.is_none() {
                        return false;
                    }
                }
            }
        }
        if target_seq_len == self.gpu_seq_len {
            return true;
        }
        // Any ShortConv recurrent layer requires checkpoint rollback rather than truncation.
        if self
            .layers
            .iter()
            .any(|l| matches!(l, Lfm3MetalLayerState::ShortConv(_)))
        {
            return false;
        }
        if self.had_swa_eviction {
            return false;
        }
        for layer in &self.layers {
            if let Lfm3MetalLayerState::Attention(attn) = layer {
                if attn.is_swa && self.gpu_seq_len > attn.kv_capacity {
                    return false;
                }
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

    fn capture_checkpoint(&self, token_hash: u64) -> Result<Lfm3MetalCheckpoint> {
        let mut shortconv_layers = Vec::new();
        let mut swa_layers = Vec::new();
        for (idx, layer) in self.layers.iter().enumerate() {
            match layer {
                Lfm3MetalLayerState::ShortConv(sc) => {
                    shortconv_layers.push((
                        idx,
                        sc.cursor,
                        sc.conv_state.as_slice::<f32>()?.to_vec(),
                    ));
                }
                Lfm3MetalLayerState::Attention(attn) => {
                    if attn.is_swa {
                        if let (Some(k_buf), Some(v_buf)) = (&attn.k_cache, &attn.v_cache) {
                            swa_layers.push((
                                idx,
                                k_buf.as_slice::<u8>()?.to_vec(),
                                v_buf.as_slice::<u8>()?.to_vec(),
                            ));
                        } else if self.gpu_seq_len > 0 {
                            bail!(
                                "cannot capture LFM3 Metal checkpoint: SWA layer {idx} KV unallocated"
                            );
                        }
                    }
                }
            }
        }
        Ok(Lfm3MetalCheckpoint {
            seq_len: self.gpu_seq_len,
            token_hash,
            had_swa_eviction: self.had_swa_eviction,
            shortconv_layers,
            swa_layers,
        })
    }

    fn restore_checkpoint(&mut self, ckpt: &Lfm3MetalCheckpoint) -> Result<()> {
        ensure!(
            ckpt.seq_len <= self.gpu_seq_len,
            "cannot restore LFM3 Metal checkpoint at seq_len={} past current gpu_seq_len={}",
            ckpt.seq_len,
            self.gpu_seq_len
        );
        if ckpt.seq_len > 0 {
            for (idx, layer) in self.layers.iter().enumerate() {
                if let Lfm3MetalLayerState::Attention(attn) = layer {
                    ensure!(
                        attn.k_cache.is_some() && attn.v_cache.is_some(),
                        "cannot restore LFM3 Metal checkpoint: attention layer {idx} KV buffer was cleared"
                    );
                }
            }
        }
        let expected_sc_count = self
            .layers
            .iter()
            .filter(|l| matches!(l, Lfm3MetalLayerState::ShortConv(_)))
            .count();
        ensure!(
            ckpt.shortconv_layers.len() == expected_sc_count,
            "LFM3 Metal checkpoint ShortConv layer count {} != expected {expected_sc_count}",
            ckpt.shortconv_layers.len()
        );
        let expected_swa_count = self
            .layers
            .iter()
            .filter(|l| matches!(l, Lfm3MetalLayerState::Attention(a) if a.is_swa))
            .count();
        ensure!(
            ckpt.swa_layers.len() == expected_swa_count,
            "LFM3 Metal checkpoint SWA layer count {} != expected {expected_swa_count}",
            ckpt.swa_layers.len()
        );

        // Validate all layer indices and buffer sizes BEFORE mutating any live GPU buffer.
        for (idx, _cursor, snap) in &ckpt.shortconv_layers {
            let layer = self.layers.get(*idx).ok_or_else(|| {
                anyhow::anyhow!("LFM3 Metal checkpoint ShortConv layer {idx} out of bounds")
            })?;
            let Lfm3MetalLayerState::ShortConv(sc) = layer else {
                bail!("LFM3 Metal checkpoint layer {idx} is not ShortConv");
            };
            let expected_elems = sc.conv_state.byte_len() / std::mem::size_of::<f32>();
            ensure!(
                snap.len() == expected_elems,
                "LFM3 Metal checkpoint ShortConv layer {idx} len {} != expected {expected_elems}",
                snap.len()
            );
        }
        for (idx, k_snap, v_snap) in &ckpt.swa_layers {
            let layer = self.layers.get(*idx).ok_or_else(|| {
                anyhow::anyhow!("LFM3 Metal checkpoint SWA layer {idx} out of bounds")
            })?;
            let Lfm3MetalLayerState::Attention(attn) = layer else {
                bail!("LFM3 Metal checkpoint layer {idx} is not Attention");
            };
            ensure!(
                attn.is_swa,
                "LFM3 Metal checkpoint references non-SWA layer {idx}"
            );
            let k_buf = attn
                .k_cache
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("layer {idx} k_cache unallocated"))?;
            let v_buf = attn
                .v_cache
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("layer {idx} v_cache unallocated"))?;
            ensure!(
                k_buf.byte_len() == k_snap.len() && v_buf.byte_len() == v_snap.len(),
                "LFM3 Metal checkpoint SWA byte length mismatch at layer {idx}"
            );
        }

        // Apply atomic restore into shared UMA GPU buffers.
        for (idx, cursor, snap) in &ckpt.shortconv_layers {
            let Lfm3MetalLayerState::ShortConv(sc) = &mut self.layers[*idx] else {
                unreachable!("validated above");
            };
            sc.conv_state.as_mut_slice::<f32>()?.copy_from_slice(snap);
            sc.cursor = *cursor;
        }
        for (idx, k_snap, v_snap) in &ckpt.swa_layers {
            let Lfm3MetalLayerState::Attention(attn) = &mut self.layers[*idx] else {
                unreachable!("validated above");
            };
            attn.k_cache
                .as_mut()
                .expect("validated allocated")
                .as_mut_slice::<u8>()?
                .copy_from_slice(k_snap);
            attn.v_cache
                .as_mut()
                .expect("validated allocated")
                .as_mut_slice::<u8>()?
                .copy_from_slice(v_snap);
        }
        self.gpu_seq_len = ckpt.seq_len;
        self.had_swa_eviction = ckpt.had_swa_eviction;
        Ok(())
    }

    fn kv_stats(&self, config: &Lfm3Config) -> KvCacheStats {
        let precision = self.kv_precision.as_kv_precision();
        let (k_head_bytes, v_head_bytes) = self.kv_precision.kv_head_bytes(config.head_dim_k);
        let pair_head_bytes = k_head_bytes.saturating_add(v_head_bytes);
        let mut kv_allocated_bytes = 0usize;
        let mut logical_kv_f32_bytes = 0usize;
        let mut swa_saved_bytes = 0usize;
        let mut pages_allocated = 0usize;

        for layer in &self.layers {
            if let Lfm3MetalLayerState::Attention(attn) = layer {
                let layer_alloc = attn
                    .k_cache
                    .as_ref()
                    .map_or(0, MetalBuffer::byte_len)
                    .saturating_add(attn.v_cache.as_ref().map_or(0, MetalBuffer::byte_len));
                kv_allocated_bytes = kv_allocated_bytes.saturating_add(layer_alloc);

                if layer_alloc > 0 && self.gpu_seq_len > 0 {
                    let stored_slots = self.gpu_seq_len.min(attn.kv_capacity);
                    pages_allocated = pages_allocated
                        .saturating_add(stored_slots.div_ceil(DEFAULT_KV_PAGE_TOKENS));
                }

                let layer_logical_f32 = self
                    .gpu_seq_len
                    .saturating_mul(2)
                    .saturating_mul(attn.n_head_kv)
                    .saturating_mul(config.head_dim_k)
                    .saturating_mul(std::mem::size_of::<f32>());
                logical_kv_f32_bytes = logical_kv_f32_bytes.saturating_add(layer_logical_f32);

                if attn.is_swa {
                    let evicted = self.gpu_seq_len.saturating_sub(attn.kv_capacity);
                    let saved = evicted
                        .saturating_mul(attn.n_head_kv)
                        .saturating_mul(pair_head_bytes);
                    swa_saved_bytes = swa_saved_bytes.saturating_add(saved);
                }
            }
        }

        let allocated_bytes = kv_allocated_bytes.saturating_add(self.shortconv_state_bytes);
        let logical_f32_bytes = logical_kv_f32_bytes.saturating_add(self.shortconv_state_bytes);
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
            recurrent_state_bytes: self.shortconv_state_bytes,
        }
    }
}

// ============================================================================
// Pure-Rust LFM3 Neural Inference Engine
// ============================================================================

/// Pure-Rust in-process LFM3 hybrid neural inference engine
/// (`EngineKind::InProcessRust`).
pub struct NativeLfm3Engine {
    // SAFETY: Rust drops struct fields strictly top-to-bottom:
    // 1. `metal_single_cb` drops FIRST so every GPU KV, ShortConv, RoPE, and
    //    scratch `MTLBuffer` releases before `metal_scratch` and `gpu`.
    // 2. `metal_scratch` drops BEFORE `gpu` so staging `MTLBuffer`s release
    //    before `gpu`'s `MetalComputeBackend` tears down `MTLDevice`.
    // 3. `gpu` drops strictly BEFORE `gguf` so zero-copy UMA weight regions
    //    (Metal `newBufferWithBytesNoCopy` / AMD `hipHostRegister`) release
    //    before `GgufModelFile` unmaps the backing `mmap`.
    metal_single_cb: Option<Lfm3MetalDecodeState>,
    metal_scratch: Option<MetalScratchBuffers>,
    gpu: Option<GpuComputeExecutor>,
    gguf: GgufModelFile,
    gpu_min_batch_ops: usize,
    gpu_dispatches_any: bool,
    gpu_runtime_fallback: AtomicBool,
    model_id: String,
    config: Lfm3Config,
    tokenizer: GgufTokenizer,
    uses_latent_prefill: bool,
    cpu_isa: CpuIsa,
    token_embd: MatrixRef,
    output_weight: MatrixRef,
    output_norm: Vec<f32>,
    output_norm_ref: DenseTensorRef,
    layers: Vec<Lfm3LayerWeights>,
    kv_cache: KvCache,
    inv_freq_swa: Vec<f64>,
    inv_freq_full: Vec<f64>,
    rope_cache_swa: RopeTableCache,
    rope_cache_full: RopeTableCache,
    rope_cache_custom: Vec<Option<RopeTableCache>>,
    scratch: ScratchBuffers,
    prefill_scratch: PrefillScratch,
    pool: MatvecPool,
    /// Exact token IDs currently mirrored in live KV/ShortConv state (`len == active_seq_len()`).
    cached_prompt_tokens: Vec<u32>,
    token_cache: IncrementalTokenState,
    /// Bounded ring (last `MAX_PREFIX_CHECKPOINTS`) of lossless turn-boundary
    /// checkpoints restoring `ShortConv` + SWA + `FullAttention` states exactly.
    prefix_checkpoints: Vec<Lfm3PrefixCheckpoint>,
    /// Sequence length at which `self.scratch.logits` was most recently computed,
    /// enabling zero-prefill exact-prompt replay when unchanged.
    logits_seq_len: Option<usize>,
    max_reasoning_tokens_override: Option<usize>,
    last_reasoning_telemetry: Option<super::native_server::NativeReasoningTelemetry>,
    last_prefill_batches_executed: usize,
    #[cfg(test)]
    on_prefill_batch_complete: Option<Box<dyn FnMut(usize) + Send>>,
}

type Lfm3LogitMask<'a> = &'a mut dyn FnMut(&mut [f32], Option<u32>);

impl NativeLfm3Engine {
    /// Load and memory-map an LFM3 GGUF model from `path` with a lazily paged
    /// `Q8_0` quantized KV cache + fixed `ShortConv` recurrent state sized up
    /// to `max_context` tokens.
    pub fn load(path: &Path, max_context: usize) -> Result<Self> {
        Self::load_with_kv(path, max_context, Some(KvPrecision::Q8_0))
    }

    /// Load and memory-map an LFM3 GGUF model from `path` with an explicit or
    /// hardware-adaptive (`None`) KV-cache precision and safe context budget.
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
        let model_id = gguf
            .kv_str("general.name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .unwrap_or_else(|| "lfm3".to_string());
        Self::from_gguf_with_kv_opts(gguf, max_context, kv_precision, model_id, context_explicit)
    }

    /// Build a [`NativeLfm3Engine`] from an already-parsed [`GgufModelFile`]
    /// using a lazily paged `Q8_0` quantized KV cache.
    pub fn from_gguf(gguf: GgufModelFile, max_context: usize) -> Result<Self> {
        let model_id = gguf
            .kv_str("general.name")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("lfm3")
            .to_string();
        Self::from_gguf_with_kv(gguf, max_context, Some(KvPrecision::Q8_0), model_id)
    }

    /// Build a [`NativeLfm3Engine`] from an already-parsed [`GgufModelFile`]
    /// with an explicit or hardware-adaptive (`None`) [`KvPrecision`] and
    /// explicit `model_id`.
    ///
    /// When `kv_precision` is `None`, queries [`probe_hardware`] and
    /// [`resolve_auto_kv_plan_with_provenance`] to pick [`KvPrecision::Q8_0`]
    /// when plenty of RAM is available, step down to
    /// [`KvPrecision::RotatedQ4_0`] on tight low-end hosts, and cap
    /// `max_context` rather than allowing an OOM (unless `context_explicit` is
    /// `true`).
    pub fn from_gguf_with_kv(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        model_id: String,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_opts(gguf, max_context, kv_precision, model_id, true)
    }

    pub fn from_gguf_with_kv_opts(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        model_id: String,
        context_explicit: bool,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_and_device_with_provenance(
            gguf,
            max_context,
            kv_precision,
            model_id,
            ComputeDevicePreference::resolve(None),
            resolve_metal_min_batch_ops(),
            lfm3_metal_single_cb_enabled(),
            context_explicit,
        )
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn from_gguf_with_kv_and_device(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        model_id: String,
        device_pref: ComputeDevicePreference,
        metal_min_batch_ops: usize,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_and_device_and_single_cb(
            gguf,
            max_context,
            kv_precision,
            model_id,
            device_pref,
            metal_min_batch_ops,
            lfm3_metal_single_cb_enabled(),
        )
    }

    #[cfg_attr(not(test), allow(dead_code))]
    fn from_gguf_with_kv_and_device_and_single_cb(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        model_id: String,
        device_pref: ComputeDevicePreference,
        metal_min_batch_ops: usize,
        enable_metal_single_cb: bool,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_and_device_with_provenance(
            gguf,
            max_context,
            kv_precision,
            model_id,
            device_pref,
            metal_min_batch_ops,
            enable_metal_single_cb,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn from_gguf_with_kv_and_device_with_provenance(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        model_id: String,
        device_pref: ComputeDevicePreference,
        metal_min_batch_ops: usize,
        enable_metal_single_cb: bool,
        context_explicit: bool,
    ) -> Result<Self> {
        if max_context == 0 {
            bail!("lfm3 requested max_context must be > 0 (got 0)");
        }
        let mut config = Lfm3Config::from_gguf(&gguf, max_context)?;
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
        let tokenizer = gguf.load_tokenizer()?;
        let uses_latent_prefill = tokenizer_has_lfm3_latent_registers(&tokenizer);
        let cpu_isa = detect_cpu_isa();

        let token_embd =
            MatrixRef::resolve(&gguf, "token_embd.weight", config.n_embd, config.vocab_size)?;
        let output_weight = if gguf.has_tensor("output.weight") {
            MatrixRef::resolve(&gguf, "output.weight", config.n_embd, config.vocab_size)?
        } else {
            token_embd.clone()
        };
        let (output_norm, output_norm_ref) =
            load_1d_f32_with_ref(&gguf, "output_norm.weight", config.n_embd)?;

        let half_rope = config.rope_dim / 2;
        let rope_dim_f = config.rope_dim as f64;
        let base_swa = f64::from(config.rope_freq_base_swa);
        let base_full = f64::from(config.rope_freq_base);
        let scale_full = 1.0 / f64::from(config.rope_scaling_factor);

        let inv_freq_swa: Vec<f64> = (0..half_rope)
            .map(|i| base_swa.powf(-(2.0 * i as f64) / rope_dim_f))
            .collect();

        // Shared `rope_freqs.weight` (used by all full-attention layers in LFM3).
        let shared_rope_factors = if gguf.has_tensor("rope_freqs.weight") {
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

        let inv_freq_full: Vec<f64> = (0..half_rope)
            .map(|i| {
                let raw = scale_full * base_full.powf(-(2.0 * i as f64) / rope_dim_f);
                match &shared_rope_factors {
                    Some(factors) => raw / f64::from(factors[i]),
                    None => raw,
                }
            })
            .collect();

        let n_embd_q = config.n_head * config.head_dim_k;
        let mut layers = Vec::with_capacity(config.n_layers);
        let mut layer_specs = Vec::with_capacity(config.n_layers);

        for l in 0..config.n_layers {
            let (attn_norm, attn_norm_ref) =
                load_1d_f32_with_ref(&gguf, &format!("blk.{l}.attn_norm.weight"), config.n_embd)?;
            let (ffn_norm, ffn_norm_ref) =
                load_1d_f32_with_ref(&gguf, &format!("blk.{l}.ffn_norm.weight"), config.n_embd)?;

            let post_attn_name = format!("blk.{l}.post_attention_norm.weight");
            let post_ffw_name = format!("blk.{l}.post_ffw_norm.weight");
            let has_post_attn = gguf.has_tensor(&post_attn_name);
            let has_post_ffw = gguf.has_tensor(&post_ffw_name);
            ensure!(
                has_post_attn == has_post_ffw,
                "LFM3 layer {l} requires both post_attention_norm and post_ffw_norm or neither"
            );
            let (post_attention_norm, post_attention_norm_ref) = if has_post_attn {
                let (v, r) = load_1d_f32_with_ref(&gguf, &post_attn_name, config.n_embd)?;
                (Some(v), Some(r))
            } else {
                (None, None)
            };
            let (post_ffw_norm, post_ffw_norm_ref) = if has_post_ffw {
                let (v, r) = load_1d_f32_with_ref(&gguf, &post_ffw_name, config.n_embd)?;
                (Some(v), Some(r))
            } else {
                (None, None)
            };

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

            let operator = if config.is_shortconv_layer(l) {
                let in_proj = MatrixRef::resolve(
                    &gguf,
                    &format!("blk.{l}.shortconv.in_proj.weight"),
                    config.n_embd,
                    3 * config.n_embd,
                )?;
                let (conv_taps, conv_weight_ref) = load_shortconv_kernel_tap_major(
                    &gguf,
                    &format!("blk.{l}.shortconv.conv.weight"),
                    config.shortconv_l_cache,
                    config.n_embd,
                )?;
                let out_proj = MatrixRef::resolve(
                    &gguf,
                    &format!("blk.{l}.shortconv.out_proj.weight"),
                    config.n_embd,
                    config.n_embd,
                )?;
                layer_specs.push(KvLayerSpec::short_conv(
                    l,
                    config.n_embd,
                    config.shortconv_l_cache,
                ));
                Lfm3OperatorWeights::ShortConv(Lfm3ShortConvWeights {
                    in_proj,
                    conv_taps,
                    conv_weight_ref,
                    out_proj,
                })
            } else {
                let n_head_kv = config.head_count_kv[l];
                let is_swa = config.is_swa_layer(l);
                let n_embd_k = n_head_kv * config.head_dim_k;
                let n_embd_v = n_head_kv * config.head_dim_v;

                let attn_q = MatrixRef::resolve(
                    &gguf,
                    &format!("blk.{l}.attn_q.weight"),
                    config.n_embd,
                    n_embd_q,
                )?;
                let attn_k = MatrixRef::resolve(
                    &gguf,
                    &format!("blk.{l}.attn_k.weight"),
                    config.n_embd,
                    n_embd_k,
                )?;
                let attn_v = MatrixRef::resolve(
                    &gguf,
                    &format!("blk.{l}.attn_v.weight"),
                    config.n_embd,
                    n_embd_v,
                )?;
                let (attn_q_norm, attn_q_norm_ref) = load_1d_f32_with_ref(
                    &gguf,
                    &format!("blk.{l}.attn_q_norm.weight"),
                    config.head_dim_k,
                )?;
                let (attn_k_norm, attn_k_norm_ref) = load_1d_f32_with_ref(
                    &gguf,
                    &format!("blk.{l}.attn_k_norm.weight"),
                    config.head_dim_k,
                )?;
                let attn_gate = MatrixRef::resolve(
                    &gguf,
                    &format!("blk.{l}.attn_gate.weight"),
                    config.n_embd,
                    config.n_head,
                )?;
                let attn_output = MatrixRef::resolve(
                    &gguf,
                    &format!("blk.{l}.attn_output.weight"),
                    n_embd_q,
                    config.n_embd,
                )?;

                let layer_rope_name = format!("blk.{l}.rope_freqs.weight");
                let custom_inv_freq = if !is_swa && gguf.has_tensor(&layer_rope_name) {
                    let factors = load_1d_f32(&gguf, &layer_rope_name, half_rope)?;
                    let mut inv = Vec::with_capacity(half_rope);
                    for (i, &f) in factors.iter().enumerate() {
                        ensure!(
                            f.is_finite() && f > 0.0,
                            "{layer_rope_name}[{i}] must be finite and positive, got {f}"
                        );
                        inv.push(
                            (scale_full * base_full.powf(-(2.0 * i as f64) / rope_dim_f))
                                / f64::from(f),
                        );
                    }
                    Some(inv)
                } else {
                    None
                };

                if is_swa {
                    layer_specs.push(KvLayerSpec::sliding_window(
                        l,
                        n_head_kv,
                        config.head_dim_k,
                        config.sliding_window,
                    ));
                } else {
                    layer_specs.push(KvLayerSpec::full_attention(l, n_head_kv, config.head_dim_k));
                }

                Lfm3OperatorWeights::Attention(Box::new(Lfm3AttnWeights {
                    n_head_kv,
                    is_swa,
                    attn_q,
                    attn_k,
                    attn_v,
                    attn_q_norm,
                    attn_q_norm_ref,
                    attn_k_norm,
                    attn_k_norm_ref,
                    attn_gate,
                    attn_output,
                    custom_inv_freq,
                }))
            };

            layers.push(Lfm3LayerWeights {
                attn_norm,
                attn_norm_ref,
                operator,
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
                    tracing::warn!("LFM3 native explicit KV sizing: {reason}");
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
                    tracing::warn!("LFM3 native KV auto-sizing: {}", auto.reason);
                }
                (auto.precision, auto.effective_context)
            }
        };
        config.max_context = effective_context;
        let kv_cache = KvCache::new(layer_specs, config.max_context, chosen_precision)?;

        let num_threads = resolve_native_thread_count(&config);
        let scratch = ScratchBuffers::new(&config, kv_cache.required_scratch_len())?;
        let pool = MatvecPool::try_new(num_threads)?;

        let resolved_model_id = {
            let trimmed = model_id.trim();
            if !trimmed.is_empty() {
                trimmed.to_string()
            } else {
                config
                    .model_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("lfm3")
                    .to_string()
            }
        };

        // Initialize unified multi-GPU executor last so any earlier validation
        // failure avoids GPU/shader setup and drop order (`metal_single_cb` ->
        // `metal_scratch` -> `gpu` -> `gguf`) is guaranteed.
        // SAFETY: `metal_single_cb` and `metal_scratch` are declared BEFORE
        // `gpu`, and `gpu` is declared STRICTLY BEFORE `gguf` in
        // `NativeLfm3Engine`, guaranteeing zero-copy UMA weight regions release
        // before `GgufModelFile` unmaps the backing `mmap`. Any early error
        // below drops `gpu` while `gguf` is still live.
        // On Android, `NativeLfm3Engine` does not yet have a Single-CB Vulkan/OpenCL decode graph;
        // retaining per-op Vulkan/OpenCL in `Auto` mode copies 1.0–1.6 GB of GGUF weights into
        // non-zero-copy GPU memory and incurs ~120 host-GPU queue syncs per token on PowerVR/Mali.
        // Skip per-op Vulkan/OpenCL in `Auto` mode on Android (matching `NativeGemma3Engine`) so
        // optimized multi-core ARM64 i8mm/NEON CPU SIMD executes immediately with zero extra VRAM;
        // explicit `--device vulkan` / `--device opencl` remain untouched.
        #[cfg(target_os = "android")]
        let effective_device_pref = if device_pref == ComputeDevicePreference::Auto {
            ComputeDevicePreference::Cpu
        } else {
            device_pref
        };
        #[cfg(not(target_os = "android"))]
        let effective_device_pref = device_pref;

        let gpu = unsafe {
            GpuComputeExecutor::try_open_for_weights(
                effective_device_pref,
                gguf.raw_bytes(),
                gguf.is_mmap(),
            )
        }
        .with_context(|| {
            format!(
                "failed to initialize requested compute backend `{device_pref}` for NativeLfm3Engine"
            )
        })?;

        let gpu_dispatches_any = gpu.as_ref().is_some_and(|exec| {
            compute_gpu_dispatches_any(exec, metal_min_batch_ops, &layers, &output_weight)
        });

        let metal_single_cb = if enable_metal_single_cb && gpu_dispatches_any {
            if let (Some((backend, weight_region)), Some(metal_kv_precision)) = (
                gpu.as_ref().and_then(GpuComputeExecutor::as_metal),
                Lfm3MetalKvPrecision::resolve(kv_precision, chosen_precision),
            ) {
                match Lfm3MetalDecodeState::try_new(
                    backend,
                    weight_region,
                    &config,
                    metal_kv_precision,
                    &output_weight,
                    output_norm_ref,
                    &layers,
                    &inv_freq_swa,
                    &inv_freq_full,
                ) {
                    Ok(state) => state,
                    Err(err) => {
                        tracing::warn!(
                            error = %err,
                            "NativeLfm3Engine single-CB Metal decode init failed; falling back to per-op GPU/CPU path"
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

        let metal_scratch = if gpu_dispatches_any && metal_single_cb.is_none() {
            if let Some((backend, _)) = gpu.as_ref().and_then(GpuComputeExecutor::as_metal) {
                match MetalScratchBuffers::new(backend, &config) {
                    Ok(ms) => Some(ms),
                    Err(err) => {
                        if device_pref == ComputeDevicePreference::Metal {
                            return Err(err).context(
                                "failed to allocate Metal shared scratch buffers for LFM3",
                            );
                        }
                        tracing::warn!(
                            error = %err,
                            "Metal scratch buffer allocation failed for LFM3; using generic Metal staging pool"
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
                backend = %exec.kind(),
                gpu = %exec.device_name(),
                zero_copy = exec.is_zero_copy(),
                min_batch_ops = metal_min_batch_ops,
                dispatches_any = gpu_dispatches_any,
                single_cb = metal_single_cb.is_some(),
                "initialized GPU compute executor for NativeLfm3Engine"
            );
        }

        let rope_cap = config.max_context.min(DEFAULT_ROPE_CACHE_MAX_POS);
        let rope_cache_swa = RopeTableCache::new(half_rope, rope_cap);
        let rope_cache_full = RopeTableCache::new(half_rope, rope_cap);
        let rope_cache_custom = layers
            .iter()
            .map(|layer| match &layer.operator {
                Lfm3OperatorWeights::Attention(attn) if attn.custom_inv_freq.is_some() => {
                    Some(RopeTableCache::new(half_rope, rope_cap))
                }
                _ => None,
            })
            .collect();

        Ok(Self {
            metal_single_cb,
            metal_scratch,
            gpu,
            gguf,
            gpu_min_batch_ops: metal_min_batch_ops,
            gpu_dispatches_any,
            gpu_runtime_fallback: AtomicBool::new(false),
            model_id: resolved_model_id,
            config,
            tokenizer,
            uses_latent_prefill,
            cpu_isa,
            token_embd,
            output_weight,
            output_norm,
            output_norm_ref,
            layers,
            kv_cache,
            inv_freq_swa,
            inv_freq_full,
            rope_cache_swa,
            rope_cache_full,
            rope_cache_custom,
            scratch,
            prefill_scratch: PrefillScratch::default(),
            pool,
            cached_prompt_tokens: Vec::new(),
            token_cache: IncrementalTokenState::default(),
            prefix_checkpoints: Vec::new(),
            logits_seq_len: None,
            max_reasoning_tokens_override: None,
            last_reasoning_telemetry: None,
            last_prefill_batches_executed: 0,
            #[cfg(test)]
            on_prefill_batch_complete: None,
        })
    }

    /// Borrow parsed [`Lfm3Config`] hyperparameters.
    pub fn config(&self) -> &Lfm3Config {
        &self.config
    }

    /// Borrow embedded [`GgufTokenizer`].
    pub fn tokenizer(&self) -> &GgufTokenizer {
        &self.tokenizer
    }

    /// Whether the loaded GGUF tokenizer includes `<think>`, `</think>`, and all
    /// 16 Looped-Latent register tokens (`<|latent_0|>`..`<|latent_15|>`).
    pub fn uses_latent_prefill(&self) -> bool {
        self.uses_latent_prefill
    }

    /// Runtime-detected CPU SIMD tier.
    pub fn cpu_isa(&self) -> CpuIsa {
        self.cpu_isa
    }

    /// Active pure-Rust compute execution backend: reports the active GPU
    /// backend ONLY when at least one loaded projection passes the GPU
    /// dispatch gate (`gpu_dispatches_any`), otherwise honestly reports
    /// [`ComputeBackendKind::CpuSimd`] (`AGENTS.md` Rule 3).
    pub fn compute_backend(&self) -> ComputeBackendKind {
        if self.gpu_runtime_fallback.load(Ordering::Acquire) {
            return ComputeBackendKind::CpuSimd;
        }
        self.gpu
            .as_ref()
            .filter(|exec| {
                (self.metal_single_cb.is_some() || self.gpu_dispatches_any)
                    && !exec.has_runtime_fallback()
            })
            .map_or(ComputeBackendKind::CpuSimd, GpuComputeExecutor::kind)
    }

    /// Returns `true` when this engine executes full autoregressive decode and
    /// batched multi-token prefill inside a single Apple Metal command buffer
    /// with GPU-resident `ShortConv` ring states and `F16` or 4-bit
    /// `RotatedQ4_0` GPU KV caches.
    #[inline]
    pub fn uses_metal_single_cb(&self) -> bool {
        !self.gpu_runtime_fallback.load(Ordering::Acquire)
            && self.metal_single_cb.is_some()
            && self
                .gpu
                .as_ref()
                .is_some_and(|exec| !exec.has_runtime_fallback())
    }

    /// Engine execution kind ([`EngineKind::InProcessRust`]).
    pub fn engine_kind(&self) -> EngineKind {
        EngineKind::InProcessRust
    }

    /// Model display/catalog identifier.
    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    #[inline]
    fn active_seq_len(&self) -> usize {
        self.metal_single_cb
            .as_ref()
            .map_or_else(|| self.kv_cache.seq_len(), |md| md.gpu_seq_len)
    }

    /// Measured runtime telemetry for the hybrid KV cache and `ShortConv`
    /// recurrent states (honestly reflecting GPU `F16` / `RotatedQ4_0` state
    /// when single-CB Metal decode is active).
    pub fn kv_stats(&self) -> KvCacheStats {
        if let Some(md) = &self.metal_single_cb {
            return md.kv_stats(&self.config);
        }
        self.kv_cache.stats()
    }

    /// Total bytes currently allocated across all KV buffers/pages and
    /// `ShortConv` ring buffers.
    pub fn kv_cache_bytes(&self) -> usize {
        self.kv_stats().allocated_bytes
    }

    /// Number of prompt/conversation tokens currently retained in the live
    /// KV + `ShortConv` prefix cache.
    pub fn cached_prefix_len(&self) -> usize {
        self.cached_prompt_tokens.len()
    }

    /// Clear all attention KV pages/buffers (reclaiming unused GPU/CPU memory),
    /// zero all `ShortConv` recurrent ring buffers, and clear all retained
    /// multi-turn prefix checkpoints.
    pub fn reset_kv(&mut self) {
        if let Some(md) = &mut self.metal_single_cb {
            md.reset_state();
        }
        self.kv_cache.clear();
        self.kv_cache.shrink_to_fit();
        self.cached_prompt_tokens.clear();
        self.token_cache.clear();
        self.prefix_checkpoints.clear();
        self.logits_seq_len = None;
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

    /// Run one autoregressive forward step for `token_id` at sequence position
    /// `pos` and return the final vocabulary logits slice.
    pub fn forward_logits(&mut self, token_id: u32, pos: usize) -> Result<&[f32]> {
        // Direct low-level stepping bypasses prefix-cache token tracking.
        self.cached_prompt_tokens.clear();
        self.token_cache.clear();
        self.prefix_checkpoints.clear();
        self.logits_seq_len = None;
        self.forward_step(token_id, pos, true)?;
        Ok(&self.scratch.logits)
    }

    #[inline]
    fn uses_metal_gpu(&self) -> bool {
        !self.gpu_runtime_fallback.load(Ordering::Acquire)
            && self.gpu_dispatches_any
            && self
                .gpu
                .as_ref()
                .is_some_and(|exec| !exec.has_runtime_fallback() && exec.as_metal().is_some())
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

        if self.uses_metal_single_cb() {
            match self.forward_step_metal_single_cb(token_id, pos, compute_logits) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    if let Some(gpu) = &self.gpu {
                        gpu.latch_runtime_fallback();
                    }
                    self.gpu_runtime_fallback.store(true, Ordering::Release);
                    super::compute_backend::notify_runtime_cpu_fallback_observer();
                    self.gpu_dispatches_any = false;
                    self.metal_single_cb = None;
                    tracing::warn!(
                        pos,
                        error = %err,
                        "LFM3 Metal single-CB decode failed; latching CPU SIMD fallback"
                    );
                    if pos > 0 {
                        return Err(err);
                    }
                }
            }
        }

        let raw_file = self.gguf.raw_bytes();
        let n_embd = self.config.n_embd;
        let n_head = self.config.n_head;
        let head_dim_k = self.config.head_dim_k;
        let head_dim_v = self.config.head_dim_v;
        let l_cache = self.config.shortconv_l_cache;
        let d_conv = l_cache - 1;
        let rms_eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / (head_dim_k as f32).sqrt();
        let isa = self.cpu_isa;
        let gpu = if self.gpu_dispatches_any && !self.gpu_runtime_fallback.load(Ordering::Acquire) {
            self.gpu.as_ref()
        } else {
            None
        };
        let min_batch_ops = self.gpu_min_batch_ops;

        // 1. Token embedding lookup (LFM3 does NOT scale embeddings by sqrt(n_embd)).
        let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
        let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
        dequantize_row(self.token_embd.qtype, emb_row, &mut self.scratch.x)?;

        // Precompute/cache NeoX RoPE cos/sin once per position for both SWA and full layers.
        let pos_f = pos as f64;
        if !self
            .rope_cache_swa
            .ensure_pos_standard(pos, &self.inv_freq_swa)
        {
            for (i, &inv_f) in self.inv_freq_swa.iter().enumerate() {
                let (s, c) = (pos_f * inv_f).sin_cos();
                self.scratch.rope_sin_swa[i] = s as f32;
                self.scratch.rope_cos_swa[i] = c as f32;
            }
        }
        if !self
            .rope_cache_full
            .ensure_pos_standard(pos, &self.inv_freq_full)
        {
            for (i, &inv_f) in self.inv_freq_full.iter().enumerate() {
                let (s, c) = (pos_f * inv_f).sin_cos();
                self.scratch.rope_sin_full[i] = s as f32;
                self.scratch.rope_cos_full[i] = c as f32;
            }
        }

        // 2. Hybrid LFM3 blocks 0..n_layers (ShortConv / SWA Attn / Full Attn).
        for l in 0..self.config.n_layers {
            let layer = &self.layers[l];

            // 2a–2b. Pre-operator RMSNorm (`attn_norm`) + operator branch: ShortConv vs Gated GQA Attention.
            match &layer.operator {
                Lfm3OperatorWeights::ShortConv(sc) => {
                    let mut in_proj_ran_gpu = false;
                    if let Some(exec) = gpu {
                        if group_eligible_on_gpu(exec, min_batch_ops, &[&sc.in_proj], 1) {
                            match gpu_matvec_shortconv_in_proj(
                                exec,
                                self.metal_scratch.as_mut(),
                                &self.scratch.x,
                                &layer.attn_norm,
                                rms_eps,
                                &sc.in_proj,
                                &mut self.scratch.normed,
                                &mut self.scratch.sc_bcx,
                            ) {
                                Ok(()) => in_proj_ran_gpu = true,
                                Err(err) => {
                                    exec.latch_runtime_fallback();
                                    self.gpu_runtime_fallback.store(true, Ordering::Release);
                                    tracing::warn!(
                                        layer = l,
                                        error = %err,
                                        "GPU dispatch failed for LFM3 ShortConv in_proj; falling back cleanly to CPU"
                                    );
                                }
                            }
                        }
                    }
                    if !in_proj_ran_gpu {
                        rms_norm_into(
                            &self.scratch.x,
                            &layer.attn_norm,
                            rms_eps,
                            &mut self.scratch.normed,
                        );
                        if uses_q8_0_activation(sc.in_proj.qtype) {
                            self.scratch.act_q8.quantize_into(&self.scratch.normed)?;
                        }
                        self.pool.matvec_with_act(
                            raw_file,
                            &sc.in_proj,
                            &self.scratch.normed,
                            &self.scratch.act_q8,
                            &mut self.scratch.sc_bcx,
                            isa,
                        )?;
                    }

                    // Split `bcx` into [B | C | x], matching `ref_lfm_base.cpp`:
                    //   b = bcx[0..n_embd], c = bcx[n_embd..2*n_embd], x = bcx[2*n_embd..3*n_embd]
                    let (b_slice, cx_slice) = self.scratch.sc_bcx.split_at(n_embd);
                    let (c_slice, x_slice) = cx_slice.split_at(n_embd);

                    vec_mul_into(b_slice, x_slice, &mut self.scratch.sc_bx);

                    // Causal depthwise conv1d over `[lag=d_conv, ..., lag=1, current]`.
                    let sc_state = self.kv_cache.shortconv_state_mut(l)?;
                    let w_cur = &sc.conv_taps[d_conv * n_embd..(d_conv + 1) * n_embd];
                    vec_mul_into(&self.scratch.sc_bx, w_cur, &mut self.scratch.sc_y);
                    for j in 0..d_conv {
                        let lag = d_conv - j;
                        let hist = sc_state.history_lag(lag)?;
                        let w_tap = &sc.conv_taps[j * n_embd..(j + 1) * n_embd];
                        vec_fma_inplace(&mut self.scratch.sc_y, hist, w_tap);
                    }
                    sc_state.push(&self.scratch.sc_bx)?;

                    // Output gating `y = c * conv_out` followed by `out_proj`.
                    let mut out_proj_ran_gpu = false;
                    if let Some(exec) = gpu {
                        if group_eligible_on_gpu(exec, min_batch_ops, &[&sc.out_proj], 1) {
                            match gpu_matvec_shortconv_out_proj_gated(
                                exec,
                                self.metal_scratch.as_mut(),
                                &self.scratch.sc_y,
                                c_slice,
                                &sc.out_proj,
                                &mut self.scratch.normed,
                                &mut self.scratch.proj,
                            ) {
                                Ok(()) => out_proj_ran_gpu = true,
                                Err(err) => {
                                    exec.latch_runtime_fallback();
                                    self.gpu_runtime_fallback.store(true, Ordering::Release);
                                    tracing::warn!(
                                        layer = l,
                                        error = %err,
                                        "GPU dispatch failed for LFM3 ShortConv out_proj; falling back cleanly to CPU"
                                    );
                                }
                            }
                        }
                    }
                    if !out_proj_ran_gpu {
                        vec_mul_inplace(&mut self.scratch.sc_y, c_slice);

                        if uses_q8_0_activation(sc.out_proj.qtype) {
                            self.scratch.act_q8.quantize_into(&self.scratch.sc_y)?;
                        }
                        self.pool.matvec_with_act(
                            raw_file,
                            &sc.out_proj,
                            &self.scratch.sc_y,
                            &self.scratch.act_q8,
                            &mut self.scratch.proj,
                            isa,
                        )?;
                    }
                }
                Lfm3OperatorWeights::Attention(attn) => {
                    let n_head_kv = attn.n_head_kv;
                    let gqa_group = n_head / n_head_kv;
                    let k_len = n_head_kv * head_dim_k;
                    let v_len = n_head_kv * head_dim_v;

                    let mut qkvg_ran_gpu = false;
                    if let Some(exec) = gpu {
                        if group_eligible_on_gpu(
                            exec,
                            min_batch_ops,
                            &[&attn.attn_q, &attn.attn_k, &attn.attn_v, &attn.attn_gate],
                            1,
                        ) {
                            match gpu_matvec_attn_qkv_gate(
                                exec,
                                self.metal_scratch.as_mut(),
                                &self.scratch.x,
                                &layer.attn_norm,
                                rms_eps,
                                attn,
                                &mut self.scratch.normed,
                                &mut self.scratch.q,
                                &mut self.scratch.k[..k_len],
                                &mut self.scratch.v[..v_len],
                                &mut self.scratch.attn_gate,
                            ) {
                                Ok(()) => qkvg_ran_gpu = true,
                                Err(err) => {
                                    exec.latch_runtime_fallback();
                                    self.gpu_runtime_fallback.store(true, Ordering::Release);
                                    tracing::warn!(
                                        layer = l,
                                        error = %err,
                                        "GPU dispatch failed for LFM3 Attention Q/K/V/gate; falling back cleanly to CPU"
                                    );
                                }
                            }
                        }
                    }
                    if !qkvg_ran_gpu {
                        rms_norm_into(
                            &self.scratch.x,
                            &layer.attn_norm,
                            rms_eps,
                            &mut self.scratch.normed,
                        );
                        // Quantize `normed` once and reuse across Q, K, V, and gate.
                        if uses_q8_0_activation(attn.attn_q.qtype)
                            || uses_q8_0_activation(attn.attn_k.qtype)
                            || uses_q8_0_activation(attn.attn_v.qtype)
                            || uses_q8_0_activation(attn.attn_gate.qtype)
                        {
                            self.scratch.act_q8.quantize_into(&self.scratch.normed)?;
                        }

                        self.pool.matvec_triple_with_act(
                            raw_file,
                            &attn.attn_q,
                            &mut self.scratch.q,
                            &attn.attn_k,
                            &mut self.scratch.k[..k_len],
                            &attn.attn_v,
                            &mut self.scratch.v[..v_len],
                            &self.scratch.normed,
                            &self.scratch.act_q8,
                            isa,
                        )?;
                        self.pool.matvec_with_act(
                            raw_file,
                            &attn.attn_gate,
                            &self.scratch.normed,
                            &self.scratch.act_q8,
                            &mut self.scratch.attn_gate,
                            isa,
                        )?;
                    }

                    // Per-head Q/K RMSNorm + NeoX half-split RoPE.
                    let (rope_cos, rope_sin): (&[f32], &[f32]) = if attn.is_swa {
                        self.rope_cache_swa.get(pos).unwrap_or((
                            &self.scratch.rope_cos_swa[..],
                            &self.scratch.rope_sin_swa[..],
                        ))
                    } else if let Some(custom_inv) = &attn.custom_inv_freq {
                        let cached = self.rope_cache_custom[l]
                            .as_mut()
                            .is_some_and(|c| c.ensure_pos_standard(pos, custom_inv));
                        if cached {
                            self.rope_cache_custom[l]
                                .as_ref()
                                .and_then(|c| c.get(pos))
                                .unwrap_or((
                                    &self.scratch.rope_cos_custom[..],
                                    &self.scratch.rope_sin_custom[..],
                                ))
                        } else {
                            for (i, &inv_f) in custom_inv.iter().enumerate() {
                                let (s, c) = (pos_f * inv_f).sin_cos();
                                self.scratch.rope_sin_custom[i] = s as f32;
                                self.scratch.rope_cos_custom[i] = c as f32;
                            }
                            (
                                &self.scratch.rope_cos_custom[..],
                                &self.scratch.rope_sin_custom[..],
                            )
                        }
                    } else {
                        self.rope_cache_full.get(pos).unwrap_or((
                            &self.scratch.rope_cos_full[..],
                            &self.scratch.rope_sin_full[..],
                        ))
                    };

                    for h in 0..n_head {
                        let qh = &mut self.scratch.q[h * head_dim_k..(h + 1) * head_dim_k];
                        rms_norm_inplace(qh, &attn.attn_q_norm, rms_eps);
                        apply_rope_neox_inplace(qh, rope_cos, rope_sin);
                    }
                    for kh in 0..n_head_kv {
                        let k_slice = &mut self.scratch.k[kh * head_dim_k..(kh + 1) * head_dim_k];
                        rms_norm_inplace(k_slice, &attn.attn_k_norm, rms_eps);
                        apply_rope_neox_inplace(k_slice, rope_cos, rope_sin);
                    }

                    // Append (K, V) to paged quantized KV cache and run causal GQA.
                    self.kv_cache.append_kv(
                        l,
                        pos,
                        &self.scratch.k[..k_len],
                        &self.scratch.v[..v_len],
                    )?;

                    let valid_range = self.kv_cache.valid_range(l, pos + 1);
                    let kv_layer = self.kv_cache.attention_layer(l)?;

                    if head_dim_k == head_dim_v {
                        kv_layer.flash_attention_heads(
                            valid_range,
                            n_head,
                            &self.scratch.q[..n_head * head_dim_k],
                            attn_scale,
                            None,
                            &mut self.scratch.attn_ctx[..n_head * head_dim_v],
                            isa,
                            1,
                        )?;
                        for h in 0..n_head {
                            let out_head =
                                &mut self.scratch.attn_ctx[h * head_dim_v..(h + 1) * head_dim_v];
                            let g = sigmoid(self.scratch.attn_gate[h]);
                            for val in out_head.iter_mut() {
                                *val *= g;
                            }
                        }
                    } else {
                        for h in 0..n_head {
                            let kv_h = h / gqa_group;
                            let q_head = &self.scratch.q[h * head_dim_k..(h + 1) * head_dim_k];
                            let out_head =
                                &mut self.scratch.attn_ctx[h * head_dim_v..(h + 1) * head_dim_v];
                            kv_layer.flash_attention_head(
                                valid_range.clone(),
                                kv_h,
                                q_head,
                                attn_scale,
                                None,
                                out_head,
                                &mut self.scratch.kv_head_scratch,
                                isa,
                            )?;

                            // Per-head sigmoid attention gate (`ref_lfm3.cpp` lines 124-131).
                            let g = sigmoid(self.scratch.attn_gate[h]);
                            for val in out_head.iter_mut() {
                                *val *= g;
                            }
                        }
                    }

                    // Attention output projection `wo @ attn_ctx`.
                    let mut attn_out_ran_gpu = false;
                    if let Some(exec) = gpu {
                        if group_eligible_on_gpu(exec, min_batch_ops, &[&attn.attn_output], 1) {
                            match gpu_matvec_attn_output(
                                exec,
                                self.metal_scratch.as_mut(),
                                &self.scratch.attn_ctx,
                                &attn.attn_output,
                                &mut self.scratch.proj,
                            ) {
                                Ok(()) => attn_out_ran_gpu = true,
                                Err(err) => {
                                    exec.latch_runtime_fallback();
                                    self.gpu_runtime_fallback.store(true, Ordering::Release);
                                    tracing::warn!(
                                        layer = l,
                                        error = %err,
                                        "GPU dispatch failed for LFM3 attn_output; falling back cleanly to CPU"
                                    );
                                }
                            }
                        }
                    }
                    if !attn_out_ran_gpu {
                        if uses_q8_0_activation(attn.attn_output.qtype) {
                            self.scratch.act_q8.quantize_into(&self.scratch.attn_ctx)?;
                        }
                        self.pool.matvec_with_act(
                            raw_file,
                            &attn.attn_output,
                            &self.scratch.attn_ctx,
                            &self.scratch.act_q8,
                            &mut self.scratch.proj,
                            isa,
                        )?;
                    }
                }
            }

            // 2c. Optional post-operator RMSNorm (sandwich norm) + residual add.
            if let Some(post_norm) = &layer.post_attention_norm {
                rms_norm_inplace(&mut self.scratch.proj, post_norm, rms_eps);
            }
            vec_add_inplace(&mut self.scratch.x, &self.scratch.proj);

            // 2d. Pre-FFN RMSNorm + SwiGLU dense FFN + optional post-FFN RMSNorm + residual add.
            let mut ffn_ran_gpu = false;
            if let Some(exec) = gpu {
                if group_eligible_on_gpu(
                    exec,
                    min_batch_ops,
                    &[&layer.ffn_gate, &layer.ffn_up, &layer.ffn_down],
                    1,
                ) {
                    match gpu_fused_swiglu_ffn(
                        exec,
                        self.metal_scratch.as_mut(),
                        &self.scratch.x,
                        layer,
                        rms_eps,
                        &mut self.scratch.normed,
                        &mut self.scratch.ffn_gate,
                        &mut self.scratch.ffn_up,
                        &mut self.scratch.proj,
                    ) {
                        Ok(()) => ffn_ran_gpu = true,
                        Err(err) => {
                            exec.latch_runtime_fallback();
                            self.gpu_runtime_fallback.store(true, Ordering::Release);
                            tracing::warn!(
                                layer = l,
                                error = %err,
                                "GPU dispatch failed for LFM3 SwiGLU FFN; falling back cleanly to CPU"
                            );
                        }
                    }
                }
            }
            if !ffn_ran_gpu {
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
                    &mut self.scratch.ffn_gate,
                    &layer.ffn_up,
                    &mut self.scratch.ffn_up,
                    &self.scratch.normed,
                    &self.scratch.act_q8,
                    isa,
                )?;
                silu_mul_inplace(&mut self.scratch.ffn_gate, &self.scratch.ffn_up);
                if uses_q8_0_activation(layer.ffn_down.qtype) {
                    self.scratch.act_q8.quantize_into(&self.scratch.ffn_gate)?;
                }
                self.pool.matvec_with_act(
                    raw_file,
                    &layer.ffn_down,
                    &self.scratch.ffn_gate,
                    &self.scratch.act_q8,
                    &mut self.scratch.proj,
                    isa,
                )?;
            }
            if let Some(post_ffw) = &layer.post_ffw_norm {
                rms_norm_inplace(&mut self.scratch.proj, post_ffw, rms_eps);
            }
            vec_add_inplace(&mut self.scratch.x, &self.scratch.proj);
        }

        // 3. Final RMSNorm + tied vocabulary projection (skipped on non-final prefill tokens).
        if compute_logits {
            self.compute_final_logits_from_scratch_x()?;
        }

        Ok(())
    }

    /// Run final `output_norm` + LM head projection from `self.scratch.x` into
    /// `self.scratch.logits`, dispatching on GPU with automatic CPU fallback.
    fn compute_final_logits_from_scratch_x(&mut self) -> Result<()> {
        let raw_file = self.gguf.raw_bytes();
        let rms_eps = self.config.rms_eps;
        let isa = self.cpu_isa;
        let gpu = if self.gpu_dispatches_any && !self.gpu_runtime_fallback.load(Ordering::Acquire) {
            self.gpu.as_ref()
        } else {
            None
        };

        let mut logits_ran_gpu = false;
        if let Some(exec) = gpu {
            if group_eligible_on_gpu(exec, self.gpu_min_batch_ops, &[&self.output_weight], 1) {
                match gpu_matvec_logits(
                    exec,
                    self.metal_scratch.as_mut(),
                    &self.scratch.x,
                    &self.output_norm,
                    rms_eps,
                    &self.output_weight,
                    &mut self.scratch.normed,
                    &mut self.scratch.logits,
                ) {
                    Ok(()) => logits_ran_gpu = true,
                    Err(err) => {
                        exec.latch_runtime_fallback();
                        self.gpu_runtime_fallback.store(true, Ordering::Release);
                        tracing::warn!(
                            error = %err,
                            "GPU dispatch failed for LFM3 output logits; falling back cleanly to CPU"
                        );
                    }
                }
            }
        }
        if !logits_ran_gpu {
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
            if uses_q8_0_activation(self.output_weight.qtype) {
                self.scratch.act_q8.quantize_into(&self.scratch.normed)?;
            }
            self.pool.matvec_with_act(
                raw_file,
                &self.output_weight,
                &self.scratch.normed,
                &self.scratch.act_q8,
                &mut self.scratch.logits,
                isa,
            )?;
        }
        Ok(())
    }

    /// Micro-batched multi-token prompt prefill: chunks `tokens` into
    /// `B = 1..=16` (CPU via [`matvec_batch_q8_0_with_acts`]) or `B = 1..=16`
    /// (Metal via `encode_matvec_multi_token`), keeping causal ShortConv
    /// recurrence and causal GQA attention strictly exact in token order.
    #[cfg(test)]
    fn prefill_tokens(
        &mut self,
        tokens: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
    ) -> Result<()> {
        self.prefill_tokens_cancellable(tokens, start_pos, compute_last_logits, None)
    }

    fn prefill_tokens_cancellable(
        &mut self,
        tokens: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> Result<()> {
        if tokens.is_empty() {
            return Ok(());
        }
        let chunk_size = if self.uses_metal_single_cb() || self.uses_metal_gpu() {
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
        while offset < tokens.len() {
            if cancel.is_some_and(|c| c()) {
                self.reset_kv();
                return Err(super::native_server::NativeInferenceError::Cancelled(
                    "request cancelled during prompt prefill".to_string(),
                )
                .into());
            }
            let batch = (tokens.len() - offset).min(chunk_size);
            let is_final_chunk = offset + batch == tokens.len();
            let compute_logits = compute_last_logits && is_final_chunk;
            if batch == 1 {
                self.forward_step(tokens[offset], start_pos + offset, compute_logits)?;
            } else {
                self.forward_prefill_chunk(
                    &tokens[offset..offset + batch],
                    start_pos + offset,
                    compute_logits,
                )?;
            }
            self.last_prefill_batches_executed += 1;
            #[cfg(test)]
            if let Some(ref mut hook) = self.on_prefill_batch_complete {
                hook(self.last_prefill_batches_executed);
            }
            offset += batch;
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

    /// Execute one autoregressive LFM3 forward step across ALL hybrid layers
    /// (`ShortConv` + SWA GQA + Full GQA + SwiGLU FFN + optional LM head)
    /// inside a **SINGLE Apple Metal command buffer** with zero per-layer CPU
    /// round-trips.
    fn forward_step_metal_single_cb(
        &mut self,
        token_id: u32,
        pos: usize,
        compute_logits: bool,
    ) -> Result<()> {
        let (metal, weight_region) = self
            .gpu
            .as_ref()
            .and_then(GpuComputeExecutor::as_metal)
            .ok_or_else(|| anyhow::anyhow!("Metal executor unavailable for LFM3 single-CB"))?;
        let md = self
            .metal_single_cb
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Lfm3MetalDecodeState not initialized"))?;

        md.ensure_kv_allocated(metal)?;

        let n_embd = self.config.n_embd;
        let n_ff = self.config.n_ff;
        let n_head = self.config.n_head;
        let head_dim_k = self.config.head_dim_k;
        let head_dim_v = self.config.head_dim_v;
        let rope_dim = self.config.rope_dim;
        let l_cache = self.config.shortconv_l_cache;
        let d_conv = l_cache - 1;
        let rms_eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / (head_dim_k as f32).sqrt();
        let metal_kv_prec = md.kv_precision;
        let kv_prec = metal_kv_prec.as_kv_precision();
        let is_compressed = metal_kv_prec.is_compressed();

        // 1. Dequantize token embedding directly into shared UMA `md.x` (LFM3 does NOT scale by sqrt(n_embd)).
        let tok_idx = token_id as usize;
        let raw_file = self.gguf.raw_bytes();
        let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
        let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
        dequantize_row(
            self.token_embd.qtype,
            emb_row,
            &mut md.x.as_mut_slice::<f32>()?[..n_embd],
        )?;

        // 2. Encode ALL hybrid ShortConv / SWA / Full Attention layers + optional LM head in ONE command buffer.
        let mut batch = metal.begin_concurrent_batch()?;
        let end_pos = pos + 1;
        let mut next_sc_cursors = std::mem::take(&mut self.scratch.next_sc_cursors);
        next_sc_cursors.clear();

        for (l, (layer, gpu_layer)) in self.layers.iter().zip(md.layers.iter()).enumerate() {
            // 2a. Pre-operator RMSNorm (`attn_norm`).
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

            // 2b. Operator branch: ShortConv vs Gated GQA Attention.
            match (&layer.operator, gpu_layer) {
                (Lfm3OperatorWeights::ShortConv(sc), Lfm3MetalLayerState::ShortConv(gpu_sc)) => {
                    batch.encode_matvec_quant(
                        sc.in_proj.qtype,
                        weight_region,
                        sc.in_proj.range.start,
                        sc.in_proj.out_rows,
                        sc.in_proj.in_cols,
                        &md.norm,
                        0,
                        &md.sc_bcx,
                        0,
                    )?;
                    batch.memory_barrier()?;

                    batch.encode_lfm3_shortconv_step(
                        &md.sc_bcx,
                        0,
                        &md.sc_gated,
                        0,
                        &gpu_sc.conv_state,
                        0,
                        weight_region,
                        sc.conv_weight_ref.byte_offset,
                        sc.conv_weight_ref.qtype,
                        gpu_sc.cursor,
                        n_embd,
                        l_cache,
                        1,
                    )?;
                    batch.memory_barrier()?;
                    next_sc_cursors.push((l, ((gpu_sc.cursor as usize + 1) % d_conv) as u32));

                    batch.encode_matvec_quant(
                        sc.out_proj.qtype,
                        weight_region,
                        sc.out_proj.range.start,
                        sc.out_proj.out_rows,
                        sc.out_proj.in_cols,
                        &md.sc_gated,
                        0,
                        &md.proj,
                        0,
                    )?;
                    batch.memory_barrier()?;
                }
                (
                    Lfm3OperatorWeights::Attention(attn),
                    Lfm3MetalLayerState::Attention(gpu_attn),
                ) => {
                    let k_cache = gpu_attn.k_cache.as_ref().expect("GPU k_cache allocated");
                    let v_cache = gpu_attn.v_cache.as_ref().expect("GPU v_cache allocated");

                    // Concurrent Q, K, V, and per-head gate projections.
                    batch.encode_matvec_quant(
                        attn.attn_q.qtype,
                        weight_region,
                        attn.attn_q.range.start,
                        attn.attn_q.out_rows,
                        attn.attn_q.in_cols,
                        &md.norm,
                        0,
                        &md.q,
                        0,
                    )?;
                    batch.encode_matvec_quant(
                        attn.attn_k.qtype,
                        weight_region,
                        attn.attn_k.range.start,
                        attn.attn_k.out_rows,
                        attn.attn_k.in_cols,
                        &md.norm,
                        0,
                        &md.k,
                        0,
                    )?;
                    batch.encode_matvec_quant(
                        attn.attn_v.qtype,
                        weight_region,
                        attn.attn_v.range.start,
                        attn.attn_v.out_rows,
                        attn.attn_v.in_cols,
                        &md.norm,
                        0,
                        &md.v,
                        0,
                    )?;
                    batch.encode_matvec_quant(
                        attn.attn_gate.qtype,
                        weight_region,
                        attn.attn_gate.range.start,
                        attn.attn_gate.out_rows,
                        attn.attn_gate.in_cols,
                        &md.norm,
                        0,
                        &md.attn_gate,
                        0,
                    )?;
                    batch.memory_barrier()?;

                    // Per-head Q/K RMSNorm + partial/frequency-factored NeoX RoPE + GPU KV write.
                    let inv_freq_buf = if gpu_attn.is_swa {
                        &md.inv_freq_swa
                    } else if let Some(custom) = &gpu_attn.custom_inv_freq {
                        custom
                    } else {
                        &md.inv_freq_full
                    };
                    if metal_kv_prec == Lfm3MetalKvPrecision::TurboQuantK3V2 {
                        batch.encode_lfm3_qkv_prep_and_kv_write_turboquant_k3v2(
                            &md.q,
                            0,
                            &md.k,
                            0,
                            &md.v,
                            0,
                            weight_region,
                            attn.attn_q_norm_ref.byte_offset,
                            attn.attn_q_norm_ref.qtype,
                            attn.attn_k_norm_ref.byte_offset,
                            attn.attn_k_norm_ref.qtype,
                            inv_freq_buf,
                            0,
                            k_cache,
                            0,
                            v_cache,
                            0,
                            n_head,
                            gpu_attn.n_head_kv,
                            head_dim_k,
                            rope_dim,
                            pos,
                            gpu_attn.kv_capacity,
                            rms_eps,
                        )?;
                    } else {
                        batch.encode_lfm3_qkv_prep_and_kv_write_precision(
                            kv_prec,
                            &md.q,
                            0,
                            &md.k,
                            0,
                            &md.v,
                            0,
                            weight_region,
                            attn.attn_q_norm_ref.byte_offset,
                            attn.attn_q_norm_ref.qtype,
                            attn.attn_k_norm_ref.byte_offset,
                            attn.attn_k_norm_ref.qtype,
                            inv_freq_buf,
                            0,
                            k_cache,
                            0,
                            v_cache,
                            0,
                            n_head,
                            gpu_attn.n_head_kv,
                            head_dim_k,
                            rope_dim,
                            pos,
                            gpu_attn.kv_capacity,
                            rms_eps,
                        )?;
                    }
                    batch.memory_barrier()?;

                    // GPU FlashAttention-2 decode (F16, GSQ, or TurboQuant+QJL compressed KV).
                    let start_pos = if gpu_attn.is_swa {
                        end_pos.saturating_sub(gpu_attn.kv_capacity)
                    } else {
                        0
                    };
                    if metal_kv_prec == Lfm3MetalKvPrecision::TurboQuantK3V2 {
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
                            gpu_attn.n_head_kv,
                            head_dim_k,
                            start_pos,
                            end_pos,
                            gpu_attn.kv_capacity,
                            attn_scale,
                            0.0,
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
                            gpu_attn.n_head_kv,
                            head_dim_k,
                            start_pos,
                            end_pos,
                            gpu_attn.kv_capacity,
                            attn_scale,
                            0.0,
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
                            gpu_attn.n_head_kv,
                            head_dim_k,
                            start_pos,
                            end_pos,
                            gpu_attn.kv_capacity,
                            attn_scale,
                            0.0,
                            false,
                        )?;
                    }
                    batch.memory_barrier()?;

                    // Per-head scalar sigmoid attention output gate.
                    batch.encode_lfm3_head_sigmoid_gate_inplace(
                        &md.attn_out,
                        0,
                        &md.attn_gate,
                        0,
                        n_head,
                        head_dim_v,
                    )?;
                    batch.memory_barrier()?;

                    // Output projection `wo @ attn_out`.
                    batch.encode_matvec_quant(
                        attn.attn_output.qtype,
                        weight_region,
                        attn.attn_output.range.start,
                        attn.attn_output.out_rows,
                        attn.attn_output.in_cols,
                        &md.attn_out,
                        0,
                        &md.proj,
                        0,
                    )?;
                    batch.memory_barrier()?;
                }
                _ => bail!("LFM3 Metal single-CB layer {l} operator mismatch"),
            }

            // 2c. Optional post-operator RMSNorm (sandwich norm) + residual add.
            if let Some(post_ref) = layer.post_attention_norm_ref {
                batch.encode_rmsnorm_region(
                    &md.proj,
                    0,
                    weight_region,
                    post_ref.byte_offset,
                    post_ref.qtype,
                    &md.norm,
                    0,
                    n_embd,
                    rms_eps,
                )?;
                batch.memory_barrier()?;
                batch.encode_vec_add(&md.x, 0, &md.norm, 0, n_embd)?;
            } else {
                batch.encode_vec_add(&md.x, 0, &md.proj, 0, n_embd)?;
            }
            batch.memory_barrier()?;

            // 2d. Pre-FFN RMSNorm -> concurrent gate & up -> SwiGLU -> down -> optional post-FFN norm -> residual.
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
            batch.encode_silu_mul(&md.ffn_gate, 0, &md.ffn_up, 0, &md.ffn_hidden, 0, n_ff)?;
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
            if let Some(post_ref) = layer.post_ffw_norm_ref {
                batch.encode_rmsnorm_region(
                    &md.proj,
                    0,
                    weight_region,
                    post_ref.byte_offset,
                    post_ref.qtype,
                    &md.norm,
                    0,
                    n_embd,
                    rms_eps,
                )?;
                batch.memory_barrier()?;
                batch.encode_vec_add(&md.x, 0, &md.norm, 0, n_embd)?;
            } else {
                batch.encode_vec_add(&md.x, 0, &md.proj, 0, n_embd)?;
            }
            batch.memory_barrier()?;
        }

        // 3. Final RMSNorm + tied/untied LM head projection.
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
        }

        // 4. ONE GPU synchronization for the entire LFM3 forward pass.
        batch.commit_and_wait()?;

        for &(l, new_cur) in &next_sc_cursors {
            if let Lfm3MetalLayerState::ShortConv(gpu_sc) = &mut md.layers[l] {
                gpu_sc.cursor = new_cur;
            }
        }
        self.scratch.next_sc_cursors = next_sc_cursors;
        md.record_written_pos(pos);

        if compute_logits {
            let gpu_logits = &md.logits.as_slice::<f32>()?[..self.config.vocab_size];
            self.scratch.logits.copy_from_slice(gpu_logits);
        }

        Ok(())
    }

    /// Execute one micro-batch of `B = 2..=16` prompt tokens across ALL hybrid
    /// LFM3 layers inside a **SINGLE Apple Metal command buffer**, batching
    /// every linear projection via `encode_matvec_multi_token` and executing
    /// `ShortConv` recurrence and causal SWA/Full FlashAttention-2 strictly in
    /// causal token order on GPU.
    fn forward_prefill_chunk_metal_single_cb(
        &mut self,
        tokens: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
    ) -> Result<()> {
        let batch_size = tokens.len();
        ensure!(
            batch_size > 0,
            "forward_prefill_chunk_metal_single_cb requires non-empty batch"
        );
        if batch_size == 1 {
            return self.forward_step_metal_single_cb(tokens[0], start_pos, compute_last_logits);
        }

        for (t, &tok) in tokens.iter().enumerate() {
            let tok_idx = tok as usize;
            ensure!(
                tok_idx < self.config.vocab_size,
                "token_id {tok} out of range for vocab_size {}",
                self.config.vocab_size
            );
            let pos = start_pos + t;
            ensure!(
                pos < self.config.max_context,
                "sequence position {pos} reached max_context {}",
                self.config.max_context
            );
        }

        let (metal, weight_region) = self
            .gpu
            .as_ref()
            .and_then(GpuComputeExecutor::as_metal)
            .ok_or_else(|| anyhow::anyhow!("Metal executor unavailable for LFM3 prefill"))?;
        let md = self
            .metal_single_cb
            .as_mut()
            .ok_or_else(|| anyhow::anyhow!("Lfm3MetalDecodeState not initialized"))?;

        md.ensure_kv_allocated(metal)?;
        md.ensure_prefill_scratch(metal, &self.config, batch_size)?;

        let n_embd = self.config.n_embd;
        let n_ff = self.config.n_ff;
        let n_head = self.config.n_head;
        let head_dim_k = self.config.head_dim_k;
        let head_dim_v = self.config.head_dim_v;
        let q_dim = n_head * head_dim_k;
        let rope_dim = self.config.rope_dim;
        let l_cache = self.config.shortconv_l_cache;
        let d_conv = l_cache - 1;
        let rms_eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / (head_dim_k as f32).sqrt();
        let metal_kv_prec = md.kv_precision;
        let kv_prec = metal_kv_prec.as_kv_precision();
        let is_compressed = metal_kv_prec.is_compressed();
        let f32_bytes = std::mem::size_of::<f32>();

        // 1. Dequantize all B token embeddings directly into UMA `pf.x[..B * n_embd]`.
        let raw_file = self.gguf.raw_bytes();
        {
            let pf = md.prefill.as_mut().expect("prefill scratch allocated");
            let x_host = pf.x.as_mut_slice::<f32>()?;
            for (t, &tok) in tokens.iter().enumerate() {
                let emb_start =
                    self.token_embd.range.start + (tok as usize) * self.token_embd.row_bytes;
                let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
                let dst = &mut x_host[t * n_embd..(t + 1) * n_embd];
                dequantize_row(self.token_embd.qtype, emb_row, dst)?;
            }
        }

        let pf = md.prefill.as_ref().expect("prefill scratch allocated");
        let mut next_sc_cursors = std::mem::take(&mut self.scratch.next_sc_cursors);
        next_sc_cursors.clear();

        // 2. Encode ALL hybrid LFM3 blocks for the entire B-token chunk in ONE command buffer.
        let mut batch = metal.begin_concurrent_batch()?;
        for (l, (layer, gpu_layer)) in self.layers.iter().zip(md.layers.iter()).enumerate() {
            // 2a. Batched pre-operator RMSNorm across all B tokens in ONE GPU dispatch.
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

            // 2b. Operator branch: ShortConv vs Gated GQA Attention.
            match (&layer.operator, gpu_layer) {
                (Lfm3OperatorWeights::ShortConv(sc), Lfm3MetalLayerState::ShortConv(gpu_sc)) => {
                    batch.encode_matvec_multi_token(
                        sc.in_proj.qtype,
                        weight_region,
                        sc.in_proj.range.start,
                        sc.in_proj.out_rows,
                        sc.in_proj.in_cols,
                        batch_size,
                        &pf.norm,
                        0,
                        &pf.sc_bcx,
                        0,
                    )?;
                    batch.memory_barrier()?;

                    // Single GPU dispatch executes all B causal ShortConv steps per channel.
                    batch.encode_lfm3_shortconv_step(
                        &pf.sc_bcx,
                        0,
                        &pf.sc_gated,
                        0,
                        &gpu_sc.conv_state,
                        0,
                        weight_region,
                        sc.conv_weight_ref.byte_offset,
                        sc.conv_weight_ref.qtype,
                        gpu_sc.cursor,
                        n_embd,
                        l_cache,
                        batch_size,
                    )?;
                    batch.memory_barrier()?;
                    next_sc_cursors
                        .push((l, ((gpu_sc.cursor as usize + batch_size) % d_conv) as u32));

                    batch.encode_matvec_multi_token(
                        sc.out_proj.qtype,
                        weight_region,
                        sc.out_proj.range.start,
                        sc.out_proj.out_rows,
                        sc.out_proj.in_cols,
                        batch_size,
                        &pf.sc_gated,
                        0,
                        &pf.proj,
                        0,
                    )?;
                    batch.memory_barrier()?;
                }
                (
                    Lfm3OperatorWeights::Attention(attn),
                    Lfm3MetalLayerState::Attention(gpu_attn),
                ) => {
                    let k_cache = gpu_attn.k_cache.as_ref().expect("GPU k_cache allocated");
                    let v_cache = gpu_attn.v_cache.as_ref().expect("GPU v_cache allocated");
                    let kv_dim = gpu_attn.n_head_kv * head_dim_k;

                    // Concurrent multi-token [Q, K, V, gate] GEMMs.
                    batch.encode_matvec_multi_token(
                        attn.attn_q.qtype,
                        weight_region,
                        attn.attn_q.range.start,
                        attn.attn_q.out_rows,
                        attn.attn_q.in_cols,
                        batch_size,
                        &pf.norm,
                        0,
                        &pf.q,
                        0,
                    )?;
                    batch.encode_matvec_multi_token(
                        attn.attn_k.qtype,
                        weight_region,
                        attn.attn_k.range.start,
                        attn.attn_k.out_rows,
                        attn.attn_k.in_cols,
                        batch_size,
                        &pf.norm,
                        0,
                        &pf.k,
                        0,
                    )?;
                    batch.encode_matvec_multi_token(
                        attn.attn_v.qtype,
                        weight_region,
                        attn.attn_v.range.start,
                        attn.attn_v.out_rows,
                        attn.attn_v.in_cols,
                        batch_size,
                        &pf.norm,
                        0,
                        &pf.v,
                        0,
                    )?;
                    batch.encode_matvec_multi_token(
                        attn.attn_gate.qtype,
                        weight_region,
                        attn.attn_gate.range.start,
                        attn.attn_gate.out_rows,
                        attn.attn_gate.in_cols,
                        batch_size,
                        &pf.norm,
                        0,
                        &pf.attn_gate,
                        0,
                    )?;
                    batch.memory_barrier()?;

                    let inv_freq_buf = if gpu_attn.is_swa {
                        &md.inv_freq_swa
                    } else if let Some(custom) = &gpu_attn.custom_inv_freq {
                        custom
                    } else {
                        &md.inv_freq_full
                    };

                    // Full-attention layers (or non-wrapping SWA chunks) write disjoint
                    // slots so all B KV writes and all B causal FlashAttention dispatches
                    // execute concurrently. Once an SWA ring wraps, step sequentially
                    // (`write(t) -> barrier -> attend(t) -> barrier`) so token `t` never
                    // overwrites a slot still required by `t - 1`.
                    let can_batch_kv =
                        !gpu_attn.is_swa || (start_pos + batch_size <= gpu_attn.kv_capacity);
                    if can_batch_kv {
                        for t in 0..batch_size {
                            let pos = start_pos + t;
                            if metal_kv_prec == Lfm3MetalKvPrecision::TurboQuantK3V2 {
                                batch.encode_lfm3_qkv_prep_and_kv_write_turboquant_k3v2(
                                    &pf.q,
                                    t * q_dim * f32_bytes,
                                    &pf.k,
                                    t * kv_dim * f32_bytes,
                                    &pf.v,
                                    t * kv_dim * f32_bytes,
                                    weight_region,
                                    attn.attn_q_norm_ref.byte_offset,
                                    attn.attn_q_norm_ref.qtype,
                                    attn.attn_k_norm_ref.byte_offset,
                                    attn.attn_k_norm_ref.qtype,
                                    inv_freq_buf,
                                    0,
                                    k_cache,
                                    0,
                                    v_cache,
                                    0,
                                    n_head,
                                    gpu_attn.n_head_kv,
                                    head_dim_k,
                                    rope_dim,
                                    pos,
                                    gpu_attn.kv_capacity,
                                    rms_eps,
                                )?;
                            } else {
                                batch.encode_lfm3_qkv_prep_and_kv_write_precision(
                                    kv_prec,
                                    &pf.q,
                                    t * q_dim * f32_bytes,
                                    &pf.k,
                                    t * kv_dim * f32_bytes,
                                    &pf.v,
                                    t * kv_dim * f32_bytes,
                                    weight_region,
                                    attn.attn_q_norm_ref.byte_offset,
                                    attn.attn_q_norm_ref.qtype,
                                    attn.attn_k_norm_ref.byte_offset,
                                    attn.attn_k_norm_ref.qtype,
                                    inv_freq_buf,
                                    0,
                                    k_cache,
                                    0,
                                    v_cache,
                                    0,
                                    n_head,
                                    gpu_attn.n_head_kv,
                                    head_dim_k,
                                    rope_dim,
                                    pos,
                                    gpu_attn.kv_capacity,
                                    rms_eps,
                                )?;
                            }
                        }
                        batch.memory_barrier()?;

                        for t in 0..batch_size {
                            let end_pos = start_pos + t + 1;
                            let attn_start = if gpu_attn.is_swa {
                                end_pos.saturating_sub(gpu_attn.kv_capacity)
                            } else {
                                0
                            };
                            if metal_kv_prec == Lfm3MetalKvPrecision::TurboQuantK3V2 {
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
                                    gpu_attn.n_head_kv,
                                    head_dim_k,
                                    attn_start,
                                    end_pos,
                                    gpu_attn.kv_capacity,
                                    attn_scale,
                                    0.0,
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
                                    gpu_attn.n_head_kv,
                                    head_dim_k,
                                    attn_start,
                                    end_pos,
                                    gpu_attn.kv_capacity,
                                    attn_scale,
                                    0.0,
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
                                    gpu_attn.n_head_kv,
                                    head_dim_k,
                                    attn_start,
                                    end_pos,
                                    gpu_attn.kv_capacity,
                                    attn_scale,
                                    0.0,
                                    false,
                                )?;
                            }
                        }
                        batch.memory_barrier()?;
                    } else {
                        for t in 0..batch_size {
                            let pos = start_pos + t;
                            let end_pos = pos + 1;
                            let attn_start = end_pos.saturating_sub(gpu_attn.kv_capacity);
                            if metal_kv_prec == Lfm3MetalKvPrecision::TurboQuantK3V2 {
                                batch.encode_lfm3_qkv_prep_and_kv_write_turboquant_k3v2(
                                    &pf.q,
                                    t * q_dim * f32_bytes,
                                    &pf.k,
                                    t * kv_dim * f32_bytes,
                                    &pf.v,
                                    t * kv_dim * f32_bytes,
                                    weight_region,
                                    attn.attn_q_norm_ref.byte_offset,
                                    attn.attn_q_norm_ref.qtype,
                                    attn.attn_k_norm_ref.byte_offset,
                                    attn.attn_k_norm_ref.qtype,
                                    inv_freq_buf,
                                    0,
                                    k_cache,
                                    0,
                                    v_cache,
                                    0,
                                    n_head,
                                    gpu_attn.n_head_kv,
                                    head_dim_k,
                                    rope_dim,
                                    pos,
                                    gpu_attn.kv_capacity,
                                    rms_eps,
                                )?;
                            } else {
                                batch.encode_lfm3_qkv_prep_and_kv_write_precision(
                                    kv_prec,
                                    &pf.q,
                                    t * q_dim * f32_bytes,
                                    &pf.k,
                                    t * kv_dim * f32_bytes,
                                    &pf.v,
                                    t * kv_dim * f32_bytes,
                                    weight_region,
                                    attn.attn_q_norm_ref.byte_offset,
                                    attn.attn_q_norm_ref.qtype,
                                    attn.attn_k_norm_ref.byte_offset,
                                    attn.attn_k_norm_ref.qtype,
                                    inv_freq_buf,
                                    0,
                                    k_cache,
                                    0,
                                    v_cache,
                                    0,
                                    n_head,
                                    gpu_attn.n_head_kv,
                                    head_dim_k,
                                    rope_dim,
                                    pos,
                                    gpu_attn.kv_capacity,
                                    rms_eps,
                                )?;
                            }
                            batch.memory_barrier()?;
                            if metal_kv_prec == Lfm3MetalKvPrecision::TurboQuantK3V2 {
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
                                    gpu_attn.n_head_kv,
                                    head_dim_k,
                                    attn_start,
                                    end_pos,
                                    gpu_attn.kv_capacity,
                                    attn_scale,
                                    0.0,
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
                                    gpu_attn.n_head_kv,
                                    head_dim_k,
                                    attn_start,
                                    end_pos,
                                    gpu_attn.kv_capacity,
                                    attn_scale,
                                    0.0,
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
                                    gpu_attn.n_head_kv,
                                    head_dim_k,
                                    attn_start,
                                    end_pos,
                                    gpu_attn.kv_capacity,
                                    attn_scale,
                                    0.0,
                                    false,
                                )?;
                            }
                            batch.memory_barrier()?;
                        }
                    }

                    // Apply per-head scalar sigmoid gate across all B tokens in ONE dispatch.
                    batch.encode_lfm3_head_sigmoid_gate_inplace(
                        &pf.attn_out,
                        0,
                        &pf.attn_gate,
                        0,
                        batch_size * n_head,
                        head_dim_v,
                    )?;
                    batch.memory_barrier()?;

                    // Batched output projection `wo @ attn_out`.
                    batch.encode_matvec_multi_token(
                        attn.attn_output.qtype,
                        weight_region,
                        attn.attn_output.range.start,
                        attn.attn_output.out_rows,
                        attn.attn_output.in_cols,
                        batch_size,
                        &pf.attn_out,
                        0,
                        &pf.proj,
                        0,
                    )?;
                    batch.memory_barrier()?;
                }
                _ => bail!("LFM3 Metal single-CB prefill layer {l} operator mismatch"),
            }

            // 2c. Optional post-operator RMSNorm + batched residual add.
            if let Some(post_ref) = layer.post_attention_norm_ref {
                batch.encode_rmsnorm_region_batch(
                    &pf.proj,
                    0,
                    weight_region,
                    post_ref.byte_offset,
                    post_ref.qtype,
                    &pf.norm,
                    0,
                    n_embd,
                    batch_size,
                    rms_eps,
                )?;
                batch.memory_barrier()?;
                batch.encode_vec_add(&pf.x, 0, &pf.norm, 0, batch_size * n_embd)?;
            } else {
                batch.encode_vec_add(&pf.x, 0, &pf.proj, 0, batch_size * n_embd)?;
            }
            batch.memory_barrier()?;

            // 2d. Pre-FFN RMSNorm + batched SwiGLU FFN + optional post-FFN norm + residual add.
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
            batch.encode_silu_mul(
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
            if let Some(post_ref) = layer.post_ffw_norm_ref {
                batch.encode_rmsnorm_region_batch(
                    &pf.proj,
                    0,
                    weight_region,
                    post_ref.byte_offset,
                    post_ref.qtype,
                    &pf.norm,
                    0,
                    n_embd,
                    batch_size,
                    rms_eps,
                )?;
                batch.memory_barrier()?;
                batch.encode_vec_add(&pf.x, 0, &pf.norm, 0, batch_size * n_embd)?;
            } else {
                batch.encode_vec_add(&pf.x, 0, &pf.proj, 0, batch_size * n_embd)?;
            }
            batch.memory_barrier()?;
        }

        // 3. Final RMSNorm + LM head on the last token of the chunk if requested.
        if compute_last_logits {
            let last_off = (batch_size - 1) * n_embd * f32_bytes;
            batch.encode_rmsnorm_region(
                &pf.x,
                last_off,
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
        }

        // 4. ONE GPU synchronization for the entire B-token prefill chunk.
        batch.commit_and_wait()?;

        for &(l, new_cur) in &next_sc_cursors {
            if let Lfm3MetalLayerState::ShortConv(gpu_sc) = &mut md.layers[l] {
                gpu_sc.cursor = new_cur;
            }
        }
        self.scratch.next_sc_cursors = next_sc_cursors;
        md.record_written_pos(start_pos + batch_size - 1);

        if compute_last_logits {
            let gpu_logits = &md.logits.as_slice::<f32>()?[..self.config.vocab_size];
            self.scratch.logits.copy_from_slice(gpu_logits);
        }

        Ok(())
    }

    /// Execute one micro-batch of `B >= 2` prompt tokens (`start_pos..start_pos+B`),
    /// batching all linear projections (ShortConv `in_proj`/`out_proj`,
    /// Attention `Q/K/V/gate`/`attn_output`, and SwiGLU FFN `gate`/`up`/`down`)
    /// while executing ShortConv ring updates and causal GQA strictly in token order.
    fn forward_prefill_chunk(
        &mut self,
        tokens: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
    ) -> Result<()> {
        if self.uses_metal_single_cb() {
            match self.forward_prefill_chunk_metal_single_cb(tokens, start_pos, compute_last_logits)
            {
                Ok(()) => return Ok(()),
                Err(err) => {
                    if let Some(gpu) = &self.gpu {
                        gpu.latch_runtime_fallback();
                    }
                    self.gpu_runtime_fallback.store(true, Ordering::Release);
                    super::compute_backend::notify_runtime_cpu_fallback_observer();
                    self.gpu_dispatches_any = false;
                    self.metal_single_cb = None;
                    tracing::warn!(
                        start_pos,
                        error = %err,
                        "LFM3 Metal single-CB prefill failed; latching CPU SIMD fallback"
                    );
                    if start_pos > 0 {
                        return Err(err);
                    }
                }
            }
        }
        let batch_size = tokens.len();
        ensure!(
            batch_size > 0,
            "forward_prefill_chunk requires non-empty batch"
        );
        if batch_size == 1 {
            return self.forward_step(tokens[0], start_pos, compute_last_logits);
        }

        for (t, &tok) in tokens.iter().enumerate() {
            let tok_idx = tok as usize;
            ensure!(
                tok_idx < self.config.vocab_size,
                "token_id {tok} out of range for vocab_size {}",
                self.config.vocab_size
            );
            let pos = start_pos + t;
            ensure!(
                pos < self.config.max_context,
                "sequence position {pos} reached max_context {}",
                self.config.max_context
            );
        }

        self.prefill_scratch
            .ensure_capacity(batch_size, &self.config);

        let raw_file = self.gguf.raw_bytes();
        let n_embd = self.config.n_embd;
        let n_ff = self.config.n_ff;
        let n_head = self.config.n_head;
        let head_dim_k = self.config.head_dim_k;
        let head_dim_v = self.config.head_dim_v;
        let q_dim = n_head * head_dim_k;
        let half_rope = self.config.rope_dim / 2;
        let l_cache = self.config.shortconv_l_cache;
        let d_conv = l_cache - 1;
        let rms_eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / (head_dim_k as f32).sqrt();
        let isa = self.cpu_isa;
        let num_threads =
            resolve_native_all_core_thread_count(&self.config).max(self.pool.num_threads);
        let gpu = if self.gpu_dispatches_any && !self.gpu_runtime_fallback.load(Ordering::Acquire) {
            self.gpu.as_ref()
        } else {
            None
        };
        let min_batch_ops = self.gpu_min_batch_ops;

        // 1. Token embedding lookup for all B tokens into `prefill_scratch.xs[..B * n_embd]`.
        for (t, &tok) in tokens.iter().enumerate() {
            let emb_start =
                self.token_embd.range.start + (tok as usize) * self.token_embd.row_bytes;
            let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
            let dst = &mut self.prefill_scratch.xs[t * n_embd..(t + 1) * n_embd];
            dequantize_row(self.token_embd.qtype, emb_row, dst)?;
        }

        // Precompute/cache NeoX RoPE cos/sin for all B token positions.
        for t in 0..batch_size {
            let pos = start_pos + t;
            let pos_f = pos as f64;
            let off = t * half_rope;
            if !self
                .rope_cache_swa
                .ensure_pos_standard(pos, &self.inv_freq_swa)
            {
                for (i, &inv_f) in self.inv_freq_swa.iter().enumerate() {
                    let (s, c) = (pos_f * inv_f).sin_cos();
                    self.prefill_scratch.rope_sin_swa[off + i] = s as f32;
                    self.prefill_scratch.rope_cos_swa[off + i] = c as f32;
                }
            }
            if !self
                .rope_cache_full
                .ensure_pos_standard(pos, &self.inv_freq_full)
            {
                for (i, &inv_f) in self.inv_freq_full.iter().enumerate() {
                    let (s, c) = (pos_f * inv_f).sin_cos();
                    self.prefill_scratch.rope_sin_full[off + i] = s as f32;
                    self.prefill_scratch.rope_cos_full[off + i] = c as f32;
                }
            }
        }

        let bn_embd = batch_size * n_embd;
        let bn_ff = batch_size * n_ff;
        let bq_dim = batch_size * q_dim;
        let bn_head = batch_size * n_head;

        // 2. Hybrid LFM3 blocks 0..n_layers.
        for l in 0..self.config.n_layers {
            let layer = &self.layers[l];

            // 2a. Pre-operator RMSNorm across all B tokens.
            for t in 0..batch_size {
                let off = t * n_embd;
                rms_norm_into(
                    &self.prefill_scratch.xs[off..off + n_embd],
                    &layer.attn_norm,
                    rms_eps,
                    &mut self.prefill_scratch.normed[off..off + n_embd],
                );
            }

            // 2b. Operator branch: ShortConv vs Gated GQA Attention.
            match &layer.operator {
                Lfm3OperatorWeights::ShortConv(sc) => {
                    let b_bcx = batch_size * 3 * n_embd;

                    // Batched ShortConv `in_proj` across all B tokens.
                    let mut in_proj_ran_gpu = false;
                    if let Some(exec) = gpu {
                        if group_eligible_on_gpu(exec, min_batch_ops, &[&sc.in_proj], batch_size) {
                            match gpu_matvec_shortconv_in_proj_batch(
                                exec,
                                self.metal_scratch.as_mut(),
                                batch_size,
                                &self.prefill_scratch.normed[..bn_embd],
                                &sc.in_proj,
                                &mut self.prefill_scratch.sc_bcx[..b_bcx],
                            ) {
                                Ok(()) => in_proj_ran_gpu = true,
                                Err(err) => {
                                    exec.latch_runtime_fallback();
                                    self.gpu_runtime_fallback.store(true, Ordering::Release);
                                    tracing::warn!(
                                        layer = l,
                                        batch_size,
                                        error = %err,
                                        "GPU batched dispatch failed for LFM3 ShortConv in_proj; falling back cleanly to CPU"
                                    );
                                }
                            }
                        }
                    }
                    if !in_proj_ran_gpu {
                        cpu_matvec_batch(
                            raw_file,
                            &sc.in_proj,
                            batch_size,
                            &self.prefill_scratch.normed[..bn_embd],
                            &mut self.prefill_scratch.acts_q8,
                            &mut self.prefill_scratch.sc_bcx[..b_bcx],
                            isa,
                            num_threads,
                        )?;
                    }

                    // Exact sequential causal ShortConv ring-buffer recurrence (`t = 0..B`).
                    let sc_state = self.kv_cache.shortconv_state_mut(l)?;
                    let w_cur = &sc.conv_taps[d_conv * n_embd..(d_conv + 1) * n_embd];
                    for t in 0..batch_size {
                        let bcx_t =
                            &self.prefill_scratch.sc_bcx[t * 3 * n_embd..(t + 1) * 3 * n_embd];
                        let (b_slice, cx_slice) = bcx_t.split_at(n_embd);
                        let (c_slice, x_slice) = cx_slice.split_at(n_embd);

                        vec_mul_into(b_slice, x_slice, &mut self.scratch.sc_bx);
                        vec_mul_into(&self.scratch.sc_bx, w_cur, &mut self.scratch.sc_y);
                        for j in 0..d_conv {
                            let lag = d_conv - j;
                            let hist = sc_state.history_lag(lag)?;
                            let w_tap = &sc.conv_taps[j * n_embd..(j + 1) * n_embd];
                            vec_fma_inplace(&mut self.scratch.sc_y, hist, w_tap);
                        }
                        sc_state.push(&self.scratch.sc_bx)?;

                        // Output gating `y = c * conv_out` packed contiguously for batched `out_proj`.
                        let gated_t =
                            &mut self.prefill_scratch.sc_gated[t * n_embd..(t + 1) * n_embd];
                        vec_mul_into(&self.scratch.sc_y, c_slice, gated_t);
                    }

                    // Batched ShortConv `out_proj` across all B tokens.
                    let mut out_proj_ran_gpu = false;
                    if let Some(exec) = gpu {
                        if group_eligible_on_gpu(exec, min_batch_ops, &[&sc.out_proj], batch_size) {
                            match gpu_matvec_single_proj_batch(
                                exec,
                                self.metal_scratch.as_mut(),
                                batch_size,
                                &self.prefill_scratch.sc_gated[..bn_embd],
                                &sc.out_proj,
                                &mut self.prefill_scratch.proj[..bn_embd],
                            ) {
                                Ok(()) => out_proj_ran_gpu = true,
                                Err(err) => {
                                    exec.latch_runtime_fallback();
                                    self.gpu_runtime_fallback.store(true, Ordering::Release);
                                    tracing::warn!(
                                        layer = l,
                                        batch_size,
                                        error = %err,
                                        "GPU batched dispatch failed for LFM3 ShortConv out_proj; falling back cleanly to CPU"
                                    );
                                }
                            }
                        }
                    }
                    if !out_proj_ran_gpu {
                        cpu_matvec_batch(
                            raw_file,
                            &sc.out_proj,
                            batch_size,
                            &self.prefill_scratch.sc_gated[..bn_embd],
                            &mut self.prefill_scratch.acts_q8,
                            &mut self.prefill_scratch.proj[..bn_embd],
                            isa,
                            num_threads,
                        )?;
                    }
                }
                Lfm3OperatorWeights::Attention(attn) => {
                    let n_head_kv = attn.n_head_kv;
                    let gqa_group = n_head / n_head_kv;
                    let k_len = n_head_kv * head_dim_k;
                    let v_len = n_head_kv * head_dim_v;
                    let bk_len = batch_size * k_len;
                    let bv_len = batch_size * v_len;

                    // Batched `[Q, K, V, gate]` projections across all B tokens.
                    let mut qkvg_ran_gpu = false;
                    if let Some(exec) = gpu {
                        if group_eligible_on_gpu(
                            exec,
                            min_batch_ops,
                            &[&attn.attn_q, &attn.attn_k, &attn.attn_v, &attn.attn_gate],
                            batch_size,
                        ) {
                            match gpu_matvec_attn_qkv_gate_batch(
                                exec,
                                self.metal_scratch.as_mut(),
                                batch_size,
                                &self.prefill_scratch.normed[..bn_embd],
                                attn,
                                &mut self.prefill_scratch.q[..bq_dim],
                                &mut self.prefill_scratch.k[..bk_len],
                                &mut self.prefill_scratch.v[..bv_len],
                                &mut self.prefill_scratch.attn_gate[..bn_head],
                            ) {
                                Ok(()) => qkvg_ran_gpu = true,
                                Err(err) => {
                                    exec.latch_runtime_fallback();
                                    self.gpu_runtime_fallback.store(true, Ordering::Release);
                                    tracing::warn!(
                                        layer = l,
                                        batch_size,
                                        error = %err,
                                        "GPU batched dispatch failed for LFM3 Attention Q/K/V/gate; falling back cleanly to CPU"
                                    );
                                }
                            }
                        }
                    }
                    if !qkvg_ran_gpu {
                        let any_q8 = uses_q8_0_activation(attn.attn_q.qtype)
                            || uses_q8_0_activation(attn.attn_k.qtype)
                            || uses_q8_0_activation(attn.attn_v.qtype)
                            || uses_q8_0_activation(attn.attn_gate.qtype);
                        if any_q8 {
                            quantize_batch_q8_into(
                                &mut self.prefill_scratch.acts_q8,
                                batch_size,
                                n_embd,
                                &self.prefill_scratch.normed[..bn_embd],
                            )?;
                        }
                        let acts_sub: &[Q8_0Activation] = if any_q8 {
                            &self.prefill_scratch.acts_q8[..batch_size]
                        } else {
                            &[]
                        };
                        cpu_matvec_batch_with_acts(
                            raw_file,
                            &attn.attn_q,
                            batch_size,
                            &self.prefill_scratch.normed[..bn_embd],
                            acts_sub,
                            &mut self.prefill_scratch.q[..bq_dim],
                            isa,
                            num_threads,
                        )?;
                        cpu_matvec_batch_with_acts(
                            raw_file,
                            &attn.attn_k,
                            batch_size,
                            &self.prefill_scratch.normed[..bn_embd],
                            acts_sub,
                            &mut self.prefill_scratch.k[..bk_len],
                            isa,
                            num_threads,
                        )?;
                        cpu_matvec_batch_with_acts(
                            raw_file,
                            &attn.attn_v,
                            batch_size,
                            &self.prefill_scratch.normed[..bn_embd],
                            acts_sub,
                            &mut self.prefill_scratch.v[..bv_len],
                            isa,
                            num_threads,
                        )?;
                        cpu_matvec_batch_with_acts(
                            raw_file,
                            &attn.attn_gate,
                            batch_size,
                            &self.prefill_scratch.normed[..bn_embd],
                            acts_sub,
                            &mut self.prefill_scratch.attn_gate[..bn_head],
                            isa,
                            num_threads,
                        )?;
                    }

                    // Exact causal per-token Q/K norm + RoPE + KV append + GQA + sigmoid gate.
                    for t in 0..batch_size {
                        let pos = start_pos + t;
                        let pos_f = pos as f64;
                        let r_off = t * half_rope;
                        let (rope_cos, rope_sin): (&[f32], &[f32]) = if attn.is_swa {
                            self.rope_cache_swa.get(pos).unwrap_or((
                                &self.prefill_scratch.rope_cos_swa[r_off..r_off + half_rope],
                                &self.prefill_scratch.rope_sin_swa[r_off..r_off + half_rope],
                            ))
                        } else if let Some(custom_inv) = &attn.custom_inv_freq {
                            let cached = self.rope_cache_custom[l]
                                .as_mut()
                                .is_some_and(|c| c.ensure_pos_standard(pos, custom_inv));
                            if cached {
                                self.rope_cache_custom[l]
                                    .as_ref()
                                    .and_then(|c| c.get(pos))
                                    .unwrap_or((
                                        &self.scratch.rope_cos_custom[..],
                                        &self.scratch.rope_sin_custom[..],
                                    ))
                            } else {
                                for (i, &inv_f) in custom_inv.iter().enumerate() {
                                    let (s, c) = (pos_f * inv_f).sin_cos();
                                    self.scratch.rope_sin_custom[i] = s as f32;
                                    self.scratch.rope_cos_custom[i] = c as f32;
                                }
                                (
                                    &self.scratch.rope_cos_custom[..],
                                    &self.scratch.rope_sin_custom[..],
                                )
                            }
                        } else {
                            self.rope_cache_full.get(pos).unwrap_or((
                                &self.prefill_scratch.rope_cos_full[r_off..r_off + half_rope],
                                &self.prefill_scratch.rope_sin_full[r_off..r_off + half_rope],
                            ))
                        };

                        let q_t = &mut self.prefill_scratch.q[t * q_dim..(t + 1) * q_dim];
                        for h in 0..n_head {
                            let qh = &mut q_t[h * head_dim_k..(h + 1) * head_dim_k];
                            rms_norm_inplace(qh, &attn.attn_q_norm, rms_eps);
                            apply_rope_neox_inplace(qh, rope_cos, rope_sin);
                        }

                        let k_t = &mut self.prefill_scratch.k[t * k_len..(t + 1) * k_len];
                        for kh in 0..n_head_kv {
                            let k_slice = &mut k_t[kh * head_dim_k..(kh + 1) * head_dim_k];
                            rms_norm_inplace(k_slice, &attn.attn_k_norm, rms_eps);
                            apply_rope_neox_inplace(k_slice, rope_cos, rope_sin);
                        }

                        let v_t = &self.prefill_scratch.v[t * v_len..(t + 1) * v_len];
                        self.kv_cache.append_kv(l, pos, k_t, v_t)?;

                        let valid_range = self.kv_cache.valid_range(l, pos + 1);
                        let kv_layer = self.kv_cache.attention_layer(l)?;
                        let q_t_ref = &self.prefill_scratch.q[t * q_dim..(t + 1) * q_dim];
                        let gate_t = &self.prefill_scratch.attn_gate[t * n_head..(t + 1) * n_head];
                        let ctx_t = &mut self.prefill_scratch.attn_ctx[t * q_dim..(t + 1) * q_dim];

                        for h in 0..n_head {
                            let kv_h = h / gqa_group;
                            let q_head = &q_t_ref[h * head_dim_k..(h + 1) * head_dim_k];
                            let out_head = &mut ctx_t[h * head_dim_v..(h + 1) * head_dim_v];
                            kv_layer.flash_attention_head(
                                valid_range.clone(),
                                kv_h,
                                q_head,
                                attn_scale,
                                None,
                                out_head,
                                &mut self.scratch.kv_head_scratch,
                                isa,
                            )?;

                            let g = sigmoid(gate_t[h]);
                            for val in out_head.iter_mut() {
                                *val *= g;
                            }
                        }
                    }

                    // Batched attention output projection `wo @ attn_ctx` across all B tokens.
                    let mut attn_out_ran_gpu = false;
                    if let Some(exec) = gpu {
                        if group_eligible_on_gpu(
                            exec,
                            min_batch_ops,
                            &[&attn.attn_output],
                            batch_size,
                        ) {
                            match gpu_matvec_single_proj_batch(
                                exec,
                                self.metal_scratch.as_mut(),
                                batch_size,
                                &self.prefill_scratch.attn_ctx[..bq_dim],
                                &attn.attn_output,
                                &mut self.prefill_scratch.proj[..bn_embd],
                            ) {
                                Ok(()) => attn_out_ran_gpu = true,
                                Err(err) => {
                                    exec.latch_runtime_fallback();
                                    self.gpu_runtime_fallback.store(true, Ordering::Release);
                                    tracing::warn!(
                                        layer = l,
                                        batch_size,
                                        error = %err,
                                        "GPU batched dispatch failed for LFM3 attn_output; falling back cleanly to CPU"
                                    );
                                }
                            }
                        }
                    }
                    if !attn_out_ran_gpu {
                        cpu_matvec_batch(
                            raw_file,
                            &attn.attn_output,
                            batch_size,
                            &self.prefill_scratch.attn_ctx[..bq_dim],
                            &mut self.prefill_scratch.acts_q8,
                            &mut self.prefill_scratch.proj[..bn_embd],
                            isa,
                            num_threads,
                        )?;
                    }
                }
            }

            // 2c. Optional post-operator RMSNorm + residual add across all B tokens.
            for t in 0..batch_size {
                let off = t * n_embd;
                let proj_t = &mut self.prefill_scratch.proj[off..off + n_embd];
                if let Some(post_norm) = &layer.post_attention_norm {
                    rms_norm_inplace(proj_t, post_norm, rms_eps);
                }
                let x_t = &mut self.prefill_scratch.xs[off..off + n_embd];
                vec_add_inplace(x_t, proj_t);
            }

            // 2d. Pre-FFN RMSNorm + batched SwiGLU FFN + optional post-FFN RMSNorm + residual add.
            for t in 0..batch_size {
                let off = t * n_embd;
                rms_norm_into(
                    &self.prefill_scratch.xs[off..off + n_embd],
                    &layer.ffn_norm,
                    rms_eps,
                    &mut self.prefill_scratch.normed[off..off + n_embd],
                );
            }

            let mut ffn_ran_gpu = false;
            if let Some(exec) = gpu {
                if group_eligible_on_gpu(
                    exec,
                    min_batch_ops,
                    &[&layer.ffn_gate, &layer.ffn_up, &layer.ffn_down],
                    batch_size,
                ) {
                    match gpu_fused_swiglu_ffn_batch(
                        exec,
                        self.metal_scratch.as_mut(),
                        batch_size,
                        &self.prefill_scratch.normed[..bn_embd],
                        layer,
                        &mut self.prefill_scratch.ffn_gate[..bn_ff],
                        &mut self.prefill_scratch.ffn_up[..bn_ff],
                        &mut self.prefill_scratch.proj[..bn_embd],
                    ) {
                        Ok(()) => ffn_ran_gpu = true,
                        Err(err) => {
                            exec.latch_runtime_fallback();
                            self.gpu_runtime_fallback.store(true, Ordering::Release);
                            tracing::warn!(
                                layer = l,
                                batch_size,
                                error = %err,
                                "GPU batched dispatch failed for LFM3 SwiGLU FFN; falling back cleanly to CPU"
                            );
                        }
                    }
                }
            }
            if !ffn_ran_gpu {
                let any_ffn_q8 = uses_q8_0_activation(layer.ffn_gate.qtype)
                    || uses_q8_0_activation(layer.ffn_up.qtype);
                if any_ffn_q8 {
                    quantize_batch_q8_into(
                        &mut self.prefill_scratch.acts_q8,
                        batch_size,
                        n_embd,
                        &self.prefill_scratch.normed[..bn_embd],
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
                    &self.prefill_scratch.normed[..bn_embd],
                    acts_sub,
                    &mut self.prefill_scratch.ffn_gate[..bn_ff],
                    isa,
                    num_threads,
                )?;
                cpu_matvec_batch_with_acts(
                    raw_file,
                    &layer.ffn_up,
                    batch_size,
                    &self.prefill_scratch.normed[..bn_embd],
                    acts_sub,
                    &mut self.prefill_scratch.ffn_up[..bn_ff],
                    isa,
                    num_threads,
                )?;
                for t in 0..batch_size {
                    let off = t * n_ff;
                    silu_mul_inplace(
                        &mut self.prefill_scratch.ffn_gate[off..off + n_ff],
                        &self.prefill_scratch.ffn_up[off..off + n_ff],
                    );
                }
                cpu_matvec_batch(
                    raw_file,
                    &layer.ffn_down,
                    batch_size,
                    &self.prefill_scratch.ffn_gate[..bn_ff],
                    &mut self.prefill_scratch.acts_q8,
                    &mut self.prefill_scratch.proj[..bn_embd],
                    isa,
                    num_threads,
                )?;
            }

            for t in 0..batch_size {
                let off = t * n_embd;
                let proj_t = &mut self.prefill_scratch.proj[off..off + n_embd];
                if let Some(post_ffw) = &layer.post_ffw_norm {
                    rms_norm_inplace(proj_t, post_ffw, rms_eps);
                }
                let x_t = &mut self.prefill_scratch.xs[off..off + n_embd];
                vec_add_inplace(x_t, proj_t);
            }
        }

        // 3. Copy final token hidden state into `scratch.x` and compute logits if requested.
        let last_off = (batch_size - 1) * n_embd;
        self.scratch
            .x
            .copy_from_slice(&self.prefill_scratch.xs[last_off..last_off + n_embd]);
        if compute_last_logits {
            self.compute_final_logits_from_scratch_x()?;
        }

        Ok(())
    }

    /// Capture a compact lossless prefix checkpoint at the current
    /// `self.active_seq_len()` into the bounded ring (`MAX_PREFIX_CHECKPOINTS`).
    fn record_prefix_checkpoint(&mut self) {
        let seq_len = self.active_seq_len();
        if seq_len == 0 || self.cached_prompt_tokens.len() != seq_len {
            return;
        }
        let token_hash = KvPrefixCheckpoint::hash_token_ids(&self.cached_prompt_tokens);
        let ckpt = if let Some(md) = &self.metal_single_cb {
            match md.capture_checkpoint(token_hash) {
                Ok(metal_ckpt) => Lfm3PrefixCheckpoint::Metal(metal_ckpt),
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        seq_len,
                        "LFM3 Metal prefix checkpoint capture failed; skipping checkpoint"
                    );
                    return;
                }
            }
        } else {
            Lfm3PrefixCheckpoint::Cpu(
                self.kv_cache
                    .capture_prefix_checkpoint_with_hash(token_hash),
            )
        };
        if let Some(existing) = self
            .prefix_checkpoints
            .iter_mut()
            .find(|c| c.seq_len() == seq_len)
        {
            *existing = ckpt;
            return;
        }
        if self.prefix_checkpoints.len() >= MAX_PREFIX_CHECKPOINTS {
            if self.prefix_checkpoints.len() > 1 {
                // Keep index 0 (earliest shared system/root boundary) and evict
                // the oldest intermediate turn boundary.
                self.prefix_checkpoints.remove(1);
            } else {
                self.prefix_checkpoints.remove(0);
            }
        }
        self.prefix_checkpoints.push(ckpt);
    }

    /// Detect a leading ChatML system-turn prefix boundary (`...<|im_end|>\n` or
    /// `...<|im_end|>`) verified against `prompt_ids` so Turn 1 captures a
    /// lightweight checkpoint right after the shared system prompt.
    fn find_system_prefix_boundary(
        &self,
        prompt: &str,
        prompt_ids: &[u32],
        boundaries: Option<&[TokenBoundary]>,
    ) -> Option<usize> {
        let sys_tag = "<|im_start|>system\n";
        let end_tag = "<|im_end|>";
        let sys_start = prompt.find(sys_tag)?;
        let search_from = sys_start + sys_tag.len();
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
        if let Some(b_list) = boundaries {
            if let Some(exact) = b_list.iter().find(|b| b.byte_end == boundary_byte) {
                return (exact.token_len > 0 && exact.token_len < prompt_ids.len())
                    .then_some(exact.token_len);
            }
            // Fast O(log N) ChatML case: `<|im_end|>` ends at `after_end`, followed by `\n`
            // and immediately another special token (e.g. `<|im_start|>`) at `boundary_byte`.
            if let Some(next_b) = b_list.iter().find(|b| b.byte_start == boundary_byte) {
                let len = next_b.token_len.saturating_sub(1);
                if len > 0 && len < prompt_ids.len() {
                    return Some(len);
                }
            }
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

    /// Resolve how many leading tokens of `prompt_ids` can be reused losslessly
    /// via exact-length continuation, lossless truncation, or prefix checkpoint
    /// restoration (exact `ShortConv` + SWA + `FullAttention` rollback on both
    /// CPU and single-CB Metal GPU paths).
    fn prepare_prefix_reuse(&mut self, prompt_ids: &[u32]) -> usize {
        if self.cached_prompt_tokens.len() != self.active_seq_len() {
            self.reset_kv();
            return 0;
        }
        let cached_len = self.cached_prompt_tokens.len();
        if cached_len == 0 {
            return 0;
        }

        let common_len = self
            .cached_prompt_tokens
            .iter()
            .zip(prompt_ids.iter())
            .take_while(|(a, b)| a == b)
            .count();
        if common_len == 0 {
            self.reset_kv();
            return 0;
        }

        // Case 0: Exact-prompt replay with already-valid logits at `cached_len`.
        if common_len == prompt_ids.len()
            && common_len == cached_len
            && self.logits_seq_len == Some(common_len)
        {
            return common_len;
        }

        // Case 1: Exact-length continuation (`common_len == active_seq_len()`):
        // zero truncation needed; ShortConv & SWA rings are already at exact position.
        if common_len == cached_len && common_len < prompt_ids.len() {
            return common_len;
        }

        // For any rollback (`reuse_len < cached_len`), leave at least 1 trailing
        // prompt token to run forward and produce fresh vocabulary logits.
        let max_reuse = common_len.min(prompt_ids.len().saturating_sub(1));
        if max_reuse == 0 {
            self.reset_kv();
            return 0;
        }

        // Case 2: Lossless KV truncation (possible only if no recurrent layers & no wrapped SWA).
        let can_truncate = if let Some(md) = &self.metal_single_cb {
            md.can_truncate_prefix_losslessly(max_reuse)
        } else {
            self.kv_cache.can_truncate_prefix_losslessly(max_reuse)
        };
        if can_truncate {
            if let Some(md) = &mut self.metal_single_cb {
                md.truncate(max_reuse);
            } else {
                self.kv_cache.truncate(max_reuse);
            }
            self.cached_prompt_tokens.truncate(max_reuse);
            self.prefix_checkpoints.retain(|c| c.seq_len() <= max_reuse);
            self.logits_seq_len = None;
            return max_reuse;
        }

        // Case 3: Restore the deepest matching prefix checkpoint (exact ShortConv + SWA restore).
        let best_ckpt = self
            .prefix_checkpoints
            .iter()
            .filter(|c| {
                let s = c.seq_len();
                s > 0
                    && s <= max_reuse
                    && s <= cached_len
                    && c.token_hash() == KvPrefixCheckpoint::hash_token_ids(&prompt_ids[..s])
            })
            .max_by_key(|c| c.seq_len())
            .cloned();

        if let Some(ckpt) = best_ckpt {
            let restored_len = ckpt.seq_len();
            let restore_res = match (&mut self.metal_single_cb, &ckpt) {
                (Some(md), Lfm3PrefixCheckpoint::Metal(m_ckpt)) => md.restore_checkpoint(m_ckpt),
                (None, Lfm3PrefixCheckpoint::Cpu(c_ckpt)) => {
                    self.kv_cache.restore_prefix_checkpoint(c_ckpt)
                }
                _ => Err(anyhow::anyhow!(
                    "LFM3 prefix checkpoint kind mismatch with active backend"
                )),
            };
            match restore_res {
                Ok(()) => {
                    self.cached_prompt_tokens.truncate(restored_len);
                    self.prefix_checkpoints
                        .retain(|c| c.seq_len() <= restored_len);
                    self.logits_seq_len = None;
                    return restored_len;
                }
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        restored_len,
                        "LFM3 prefix checkpoint restore failed; falling back to cold prefill"
                    );
                }
            }
        }

        self.reset_kv();
        0
    }

    /// Stream generation with lossless KV/`ShortConv` prefix reuse and a per-step
    /// logit-mask hook for constrained decoding (e.g., schema-guided JSON/enum
    /// token masks).
    ///
    /// Before sampling each generated token, `on_logits(&mut logits, last_sampled)`
    /// receives the mutable vocabulary logit buffer (`len == vocab_size`) and the
    /// token ID sampled on the previous step (`None` before step 0, `Some(prev)`
    /// before subsequent steps). Existing `generate_streaming` and
    /// `generate_streaming_with_prefix_reuse` calls pass `None` and remain on the
    /// unmodified hot path.
    #[allow(clippy::too_many_arguments)]
    pub fn generate_streaming_with_prefix_reuse_and_logit_mask<F, M>(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f32,
        top_k: usize,
        top_p: f32,
        seed: u64,
        mut on_piece: F,
        mut on_logits: M,
    ) -> Result<(NativeStreamResult, usize)>
    where
        F: FnMut(&str) -> bool,
        M: FnMut(&mut [f32], Option<u32>),
    {
        self.generate_streaming_inner(
            prompt,
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            true,
            &mut on_piece,
            Some(&mut on_logits),
        )
    }

    /// Stream generation with lossless KV/`ShortConv` prefix reuse, a per-step
    /// logit-mask hook, and native per-batch prefill & per-step decode cancellation.
    #[allow(clippy::too_many_arguments)]
    pub fn generate_streaming_with_prefix_reuse_logit_mask_and_cancel<F, M>(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f32,
        top_k: usize,
        top_p: f32,
        seed: u64,
        is_cancelled: &dyn Fn() -> bool,
        mut on_piece: F,
        mut on_logits: M,
    ) -> Result<(NativeStreamResult, usize)>
    where
        F: FnMut(&str) -> bool,
        M: FnMut(&mut [f32], Option<u32>),
    {
        self.generate_streaming_inner_cancellable(
            prompt,
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            true,
            &mut on_piece,
            Some(&mut on_logits),
            Some(is_cancelled),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn generate_streaming_inner(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f32,
        top_k: usize,
        top_p: f32,
        seed: u64,
        reuse_prefix: bool,
        on_piece: &mut dyn FnMut(&str) -> bool,
        logit_mask: Option<Lfm3LogitMask<'_>>,
    ) -> Result<(NativeStreamResult, usize)> {
        self.generate_streaming_inner_cancellable(
            prompt,
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            reuse_prefix,
            on_piece,
            logit_mask,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn generate_streaming_inner_cancellable(
        &mut self,
        prompt: &str,
        max_tokens: usize,
        temperature: f32,
        top_k: usize,
        top_p: f32,
        seed: u64,
        reuse_prefix: bool,
        on_piece: &mut dyn FnMut(&str) -> bool,
        mut logit_mask: Option<Lfm3LogitMask<'_>>,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> Result<(NativeStreamResult, usize)> {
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

        let reuse_len = if reuse_prefix {
            self.prepare_prefix_reuse(&prompt_ids)
        } else {
            self.reset_kv();
            0
        };

        let prompt_tokens = prompt_ids.len();
        let mut rng = SplitMix64::new(seed);

        // Prefill uncached suffix using micro-batched multi-token prefill,
        // capturing lightweight turn-boundary checkpoints for future ShortConv/SWA reuse.
        let prefill_start = Instant::now();
        if cancel.is_some_and(|c| c()) {
            self.reset_kv();
            return Err(super::native_server::NativeInferenceError::Cancelled(
                "request cancelled during prompt prefill".to_string(),
            )
            .into());
        }
        self.last_prefill_batches_executed = 0;
        let compute_last_logits = max_tokens > 0;
        if reuse_len < prompt_tokens {
            if reuse_prefix {
                let sys_boundary = self
                    .find_system_prefix_boundary(
                        prompt,
                        &prompt_ids,
                        new_token_cache.as_ref().map(|s| s.boundaries.as_slice()),
                    )
                    .filter(|&b| b > reuse_len && b < prompt_tokens);

                let mut ckpt_stops: Vec<usize> = Vec::with_capacity(5);
                if let Some(sys_len) = sys_boundary {
                    ckpt_stops.push(sys_len);
                }
                // Capture first and last ChatML `<|im_end|>` turn boundaries before the
                // final prompt token so multi-turn chats and tool-use loops can restore
                // `ShortConv` + SWA state at intermediate turn boundaries.
                let im_end_id = self
                    .tokenizer
                    .tokens
                    .iter()
                    .position(|s| s == "<|im_end|>")
                    .map(|idx| idx as u32);
                if let Some(end_tok) = im_end_id {
                    if let Some(first_end) = prompt_ids.iter().enumerate().find_map(|(idx, &t)| {
                        let stop = idx + 1;
                        (t == end_tok && stop > reuse_len && stop + 1 < prompt_tokens)
                            .then_some(stop)
                    }) {
                        ckpt_stops.push(first_end);
                    }
                    if let Some(last_end) =
                        prompt_ids.iter().enumerate().rev().find_map(|(idx, &t)| {
                            let stop = idx + 1;
                            (t == end_tok && stop > reuse_len && stop + 1 < prompt_tokens)
                                .then_some(stop)
                        })
                    {
                        ckpt_stops.push(last_end);
                    }
                }
                // Always capture `prompt_tokens - 1` so exact-prompt replays and shared-stem
                // queries satisfy `prepare_prefix_reuse`'s `s <= prompt_tokens - 1` rollback bound
                // even after autoregressive decode advances `cached_prompt_tokens` past `prompt_tokens`.
                if prompt_tokens >= 2 && prompt_tokens - 1 > reuse_len {
                    ckpt_stops.push(prompt_tokens - 1);
                }
                ckpt_stops.push(prompt_tokens);
                ckpt_stops.sort_unstable();
                ckpt_stops.dedup();

                let mut cursor = reuse_len;
                for stop in ckpt_stops {
                    let seg = &prompt_ids[cursor..stop];
                    let seg_compute_logits = compute_last_logits && stop == prompt_tokens;
                    if let Err(err) =
                        self.prefill_tokens_cancellable(seg, cursor, seg_compute_logits, cancel)
                    {
                        self.reset_kv();
                        return Err(err);
                    }
                    self.cached_prompt_tokens.extend_from_slice(seg);
                    self.logits_seq_len = seg_compute_logits.then(|| self.active_seq_len());
                    debug_assert_eq!(self.cached_prompt_tokens.len(), self.active_seq_len());
                    self.record_prefix_checkpoint();
                    cursor = stop;
                }
            } else {
                if let Err(err) = self.prefill_tokens_cancellable(
                    &prompt_ids[reuse_len..],
                    reuse_len,
                    compute_last_logits,
                    cancel,
                ) {
                    self.reset_kv();
                    return Err(err);
                }
                self.cached_prompt_tokens
                    .extend_from_slice(&prompt_ids[reuse_len..]);
                self.logits_seq_len = compute_last_logits.then(|| self.active_seq_len());
                debug_assert_eq!(self.cached_prompt_tokens.len(), self.active_seq_len());
            }
        }
        if let Some(state) = new_token_cache {
            self.token_cache = state;
        }
        let prefill_ms = prefill_start.elapsed().as_secs_f64() * 1000.0;
        let prefilled_tokens = prompt_tokens.saturating_sub(reuse_len);
        let prompt_tps = if prefilled_tokens > 0 && prefill_ms > 0.0 {
            (prefilled_tokens as f64) / (prefill_ms / 1000.0)
        } else {
            0.0
        };

        let mut generated_ids: Vec<u32> = Vec::with_capacity(max_tokens);
        const LFM3_DEFAULT_REASONING_BUDGET_TOKENS: usize = 320;
        let reasoning_hard_budget = self
            .max_reasoning_tokens_override
            .unwrap_or(LFM3_DEFAULT_REASONING_BUDGET_TOKENS);
        if max_tokens == 0 {
            self.last_reasoning_telemetry = Some(super::native_server::NativeReasoningTelemetry {
                reasoning_tokens: 0,
                visible_completion_tokens: 0,
                reasoning_budget_forced_close: false,
                length_stop_budget: Some("visible_max_tokens"),
                reasoning_token_budget: Some(reasoning_hard_budget),
                visible_token_budget: 0,
                early_answer_terminated: false,
            });
            let kv_stats = self.kv_stats();
            return Ok((
                NativeStreamResult {
                    text: String::new(),
                    token_ids: generated_ids,
                    prompt_tokens,
                    prefill_ms,
                    decode_ms: 0.0,
                    prompt_tps,
                    decode_tps: 0.0,
                    finish_reason: "length".to_string(),
                    kv_stats,
                },
                reuse_len,
            ));
        }

        if let Some(mask) = logit_mask.as_deref_mut() {
            mask(&mut self.scratch.logits, None);
            // Masked logits must not be replayed as unmasked cached logits on exact-prompt Case 0.
            self.logits_seq_len = None;
        }
        let mut next_tok = sample_logits_with_scratch(
            &self.scratch.logits,
            temperature,
            top_k,
            top_p,
            &mut rng,
            &mut self.scratch.sampling,
        );
        if is_non_finite_logits_halt(next_tok) {
            let vocab_size = self.scratch.logits.len();
            self.reset_kv();
            return Err(non_finite_logits_fault(0, vocab_size));
        }
        let mut pos = prompt_tokens;
        let mut decoded_bytes: Vec<u8> = Vec::with_capacity(max_tokens * 4);
        let mut emitted_bytes = 0usize;
        let mut finish_reason = "length";

        let reasoning_soft_budget =
            reasoning_hard_budget.saturating_sub((reasoning_hard_budget / 8).min(32));
        let allow_force_close = logit_mask.is_none();
        let early_gate_active = allow_force_close && temperature <= 0.2;
        let prompt_preopened_think = prompt.trim_end().ends_with("<think>");
        let mut in_thinking = prompt_preopened_think;
        let mut thinking_tokens_used = 0usize;
        let mut non_thinking_tokens = 0usize;
        let mut reasoning_budget_forced_close = false;
        let mut early_answer_terminated = false;
        let mut length_stop_budget: Option<&'static str> = Some("visible_max_tokens");

        let decode_start = Instant::now();
        let mut decode_steps = 0usize;

        'decode_loop: while non_thinking_tokens < max_tokens {
            if cancel.is_some_and(|c| c()) {
                finish_reason = "cancelled";
                length_stop_budget = None;
                break;
            }
            if self.tokenizer.is_eog(next_tok) {
                if early_gate_active && !in_thinking {
                    if let super::native_server::VisibleEarlyAnswerAction::Terminate {
                        truncate_to_bytes,
                    } = super::native_server::inspect_visible_early_answer_gate(
                        &decoded_bytes,
                        prompt_preopened_think,
                        true,
                    ) {
                        decoded_bytes.truncate(truncate_to_bytes);
                        emitted_bytes = emitted_bytes.min(decoded_bytes.len());
                        early_answer_terminated = true;
                    }
                }
                finish_reason = "stop";
                length_stop_budget = None;
                break;
            }
            generated_ids.push(next_tok);
            let tok_piece = self
                .tokenizer
                .tokens
                .get(next_tok as usize)
                .map(String::as_str)
                .unwrap_or("");
            if tok_piece == "<think>" {
                in_thinking = true;
                thinking_tokens_used += 1;
            } else if tok_piece == "</think>" {
                in_thinking = false;
                thinking_tokens_used += 1;
            } else if in_thinking {
                thinking_tokens_used += 1;
            } else {
                non_thinking_tokens += 1;
            }
            self.tokenizer
                .decode_token_bytes(next_tok, false, &mut decoded_bytes);
            let mut safe_emit_end = decoded_bytes.len();
            if early_gate_active && !in_thinking {
                match super::native_server::inspect_visible_early_answer_gate(
                    &decoded_bytes,
                    prompt_preopened_think,
                    false,
                ) {
                    super::native_server::VisibleEarlyAnswerAction::Terminate {
                        truncate_to_bytes,
                    } => {
                        decoded_bytes.truncate(truncate_to_bytes);
                        emitted_bytes = emitted_bytes.min(decoded_bytes.len());
                        early_answer_terminated = true;
                        finish_reason = "stop";
                        length_stop_budget = None;
                        break;
                    }
                    super::native_server::VisibleEarlyAnswerAction::Continue {
                        safe_emit_bytes,
                    } => {
                        safe_emit_end = safe_emit_bytes;
                    }
                }
            }
            if !emit_utf8_chunks(
                &decoded_bytes[..safe_emit_end],
                &mut emitted_bytes,
                false,
                on_piece,
            ) {
                finish_reason = "cancelled";
                length_stop_budget = None;
                break;
            }
            if cancel.is_some_and(|c| c()) {
                finish_reason = "cancelled";
                length_stop_budget = None;
                break;
            }
            if !in_thinking && non_thinking_tokens >= max_tokens {
                finish_reason = "length";
                length_stop_budget = Some("visible_max_tokens");
                break;
            }
            if pos >= self.config.max_context {
                finish_reason = "length";
                length_stop_budget = Some("context_window");
                break;
            }
            let clean_thought_boundary = decoded_bytes
                .last()
                .is_some_and(|&b| matches!(b, b'\n' | b'.' | b'!' | b'?'));
            let rumination_close = early_gate_active
                && in_thinking
                && super::native_server::should_early_close_reasoning_rumination(
                    &decoded_bytes,
                    prompt_preopened_think,
                    thinking_tokens_used,
                );
            let should_force_close = in_thinking
                && (thinking_tokens_used >= reasoning_hard_budget
                    || rumination_close
                    || (reasoning_hard_budget > 0
                        && thinking_tokens_used >= reasoning_soft_budget
                        && clean_thought_boundary));
            if should_force_close && !allow_force_close {
                finish_reason = "length";
                length_stop_budget = Some("max_total_tokens");
                break;
            }
            if let Err(err) = self.forward_step(next_tok, pos, true) {
                self.reset_kv();
                return Err(err);
            }
            // Enforce strict invariant: only push tokens actually forwarded through active KV state.
            self.cached_prompt_tokens.push(next_tok);
            self.logits_seq_len = Some(self.active_seq_len());
            debug_assert_eq!(self.cached_prompt_tokens.len(), self.active_seq_len());
            decode_steps += 1;
            pos += 1;

            if should_force_close {
                let close_segs: &[&str] = if decoded_bytes.last() == Some(&b'\n') {
                    &["</think>", "\n"]
                } else {
                    &["\n", "</think>", "\n"]
                };
                let close_ids = super::native_server::encode_exact_reasoning_close_sequence(
                    &self.tokenizer,
                    close_segs,
                );
                if close_ids.is_empty() {
                    finish_reason = "length";
                    length_stop_budget = Some("max_total_tokens");
                    break;
                }
                if pos.saturating_add(close_ids.len()) > self.config.max_context {
                    finish_reason = "length";
                    length_stop_budget = Some("context_window");
                    break;
                }
                for ctok in close_ids {
                    generated_ids.push(ctok);
                    thinking_tokens_used += 1;
                    self.tokenizer
                        .decode_token_bytes(ctok, false, &mut decoded_bytes);
                    if !emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, false, on_piece) {
                        finish_reason = "cancelled";
                        length_stop_budget = None;
                        break 'decode_loop;
                    }
                    if cancel.is_some_and(|c| c()) {
                        finish_reason = "cancelled";
                        length_stop_budget = None;
                        break 'decode_loop;
                    }
                    if let Err(err) = self.forward_step(ctok, pos, true) {
                        self.reset_kv();
                        return Err(err);
                    }
                    self.cached_prompt_tokens.push(ctok);
                    self.logits_seq_len = Some(self.active_seq_len());
                    debug_assert_eq!(self.cached_prompt_tokens.len(), self.active_seq_len());
                    decode_steps += 1;
                    pos += 1;
                }
                in_thinking = false;
                reasoning_budget_forced_close = true;
                if pos >= self.config.max_context {
                    finish_reason = "length";
                    length_stop_budget = Some("context_window");
                    break;
                }
            }

            if let Some(mask) = logit_mask.as_deref_mut() {
                mask(&mut self.scratch.logits, Some(next_tok));
                self.logits_seq_len = None;
            }
            next_tok = sample_logits_with_scratch(
                &self.scratch.logits,
                temperature,
                top_k,
                top_p,
                &mut rng,
                &mut self.scratch.sampling,
            );
            if is_non_finite_logits_halt(next_tok) {
                let vocab_size = self.scratch.logits.len();
                self.reset_kv();
                return Err(non_finite_logits_fault(decode_steps, vocab_size));
            }
        }

        self.last_reasoning_telemetry = Some(super::native_server::NativeReasoningTelemetry {
            reasoning_tokens: thinking_tokens_used,
            visible_completion_tokens: non_thinking_tokens,
            reasoning_budget_forced_close,
            length_stop_budget: (finish_reason == "length")
                .then_some(length_stop_budget)
                .flatten(),
            reasoning_token_budget: Some(reasoning_hard_budget),
            visible_token_budget: max_tokens,
            early_answer_terminated,
        });

        if finish_reason != "cancelled" && emitted_bytes < decoded_bytes.len() {
            let _ = emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, true, on_piece);
        }

        // Capture end-of-generation checkpoint so future turns can branch or
        // continue from this turn boundary losslessly.
        if finish_reason != "cancelled" {
            self.record_prefix_checkpoint();
        }

        let decode_ms = decode_start.elapsed().as_secs_f64() * 1000.0;
        let decode_tps = if decode_steps > 0 && decode_ms > 0.0 {
            (decode_steps as f64) / (decode_ms / 1000.0)
        } else {
            0.0
        };

        let text = String::from_utf8_lossy(&decoded_bytes).into_owned();
        let kv_stats = self.kv_stats();

        Ok((
            NativeStreamResult {
                text,
                token_ids: generated_ids,
                prompt_tokens,
                prefill_ms,
                decode_ms,
                prompt_tps,
                decode_tps,
                finish_reason: finish_reason.to_string(),
                kv_stats,
            },
            reuse_len,
        ))
    }
}

impl NativeCausalModel for NativeLfm3Engine {
    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn model_sha256(&self) -> Option<String> {
        Some(self.gguf.sha256_hex())
    }

    fn architecture(&self) -> &str {
        &self.config.architecture
    }

    fn cpu_isa(&self) -> CpuIsa {
        self.cpu_isa
    }

    fn compute_backend(&self) -> ComputeBackendKind {
        NativeLfm3Engine::compute_backend(self)
    }

    fn max_context(&self) -> usize {
        self.config.max_context
    }

    fn measured_max_context(&self) -> Option<usize> {
        self.config
            .context_length_train
            .map(|_| self.config.max_context)
    }

    fn kv_stats(&self) -> KvCacheStats {
        NativeLfm3Engine::kv_stats(self)
    }

    fn tokenizer(&self) -> Option<&GgufTokenizer> {
        Some(&self.tokenizer)
    }

    fn set_max_reasoning_tokens(&mut self, max_reasoning_tokens: Option<usize>) {
        self.max_reasoning_tokens_override = max_reasoning_tokens;
    }

    fn take_last_reasoning_telemetry(
        &mut self,
    ) -> Option<super::native_server::NativeReasoningTelemetry> {
        self.last_reasoning_telemetry.take()
    }

    fn geometry_fit_by_kv_mode(&self) -> Option<super::native_server::KvModeGeometryFit> {
        let native_ctx = self
            .config
            .context_length_train
            .unwrap_or(self.config.max_context);
        Some(
            super::native_server::compute_layer_specs_geometry_fit_by_kv_mode(
                self.kv_cache.layer_specs(),
                self.gguf.file_len() as u64,
                native_ctx,
                &super::hardware_probe::probe_hardware(),
            ),
        )
    }

    fn format_chat_prompt(
        &self,
        messages: &[NativeChatMessage],
        tools: Option<&serde_json::Value>,
    ) -> String {
        if self.uses_latent_prefill {
            format_lfm3_looped_latent_prompt(messages, tools)
        } else {
            format_chat_prompt_for_arch(self.architecture(), messages, tools)
        }
    }

    fn supports_prefix_cache(&self) -> bool {
        true
    }

    fn cached_prefix_len(&self) -> usize {
        NativeLfm3Engine::cached_prefix_len(self)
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
        let (res, _reused) = self.generate_streaming_inner(
            prompt,
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            false,
            on_piece,
            None,
        )?;
        Ok(res)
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
        self.generate_streaming_inner(
            prompt,
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            true,
            on_piece,
            None,
        )
    }

    fn reset_kv(&mut self) {
        NativeLfm3Engine::reset_kv(self);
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
        let mut wrapped_on_piece = |piece: &str| {
            if cancel.load(std::sync::atomic::Ordering::Acquire) {
                return false;
            }
            on_piece(piece)
        };
        let cancel_fn = || cancel.load(std::sync::atomic::Ordering::Acquire);
        self.generate_streaming_inner_cancellable(
            prompt,
            max_tokens,
            temperature,
            top_k,
            top_p,
            seed,
            reuse_prefix,
            &mut wrapped_on_piece,
            None,
            Some(&cancel_fn),
        )
    }
}

// ============================================================================
// Pure-Rust LFM3 Math Primitives, UTF-8 Streaming & Deterministic Sampling
// ============================================================================

fn resolve_native_thread_count(cfg: &Lfm3Config) -> usize {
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
        super::k_quants::detect_mobile_pcore_threads(
            super::quant_kernels::current_mobile_thermal_level(),
        )
    }
    #[cfg(not(any(target_os = "android", target_os = "ios", target_os = "macos")))]
    {
        super::k_quants::detect_physical_pcore_threads().clamp(1, 12)
    }
}

fn resolve_native_all_core_thread_count(cfg: &Lfm3Config) -> usize {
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
        super::k_quants::detect_mobile_all_core_threads(
            super::quant_kernels::current_mobile_thermal_level(),
        )
    }
    #[cfg(not(any(target_os = "android", target_os = "ios", target_os = "macos")))]
    {
        thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .clamp(1, 16)
    }
}

/// Apply NeoX half-split RoPE (`GGML_ROPE_TYPE_NEOX`) in-place to one head
/// vector, rotating pairs `(i, i + half)` for `i in 0..cos.len()`.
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

#[inline]
fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

fn emit_utf8_chunks(
    raw_bytes: &[u8],
    emitted: &mut usize,
    flush_incomplete: bool,
    on_piece: &mut dyn FnMut(&str) -> bool,
) -> bool {
    while *emitted < raw_bytes.len() {
        let pending = &raw_bytes[*emitted..];
        match std::str::from_utf8(pending) {
            Ok(valid) => {
                *emitted = raw_bytes.len();
                if !valid.is_empty() && !on_piece(valid) {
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
                    if !on_piece(valid) {
                        return false;
                    }
                }
                match err.error_len() {
                    Some(bad_len) => {
                        *emitted += bad_len;
                        if !on_piece("\u{FFFD}") {
                            return false;
                        }
                    }
                    None => {
                        if flush_incomplete {
                            *emitted = raw_bytes.len();
                            if !on_piece("\u{FFFD}") {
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
fn sample_logits(
    logits: &[f32],
    temperature: f32,
    top_k: usize,
    top_p: f32,
    rng: &mut SplitMix64,
) -> u32 {
    let mut scratch = SamplingScratch::new();
    sample_logits_with_scratch(logits, temperature, top_k, top_p, rng, &mut scratch)
}

// ============================================================================
// Hermetic Unit Tests (Synthetic 3-Layer Micro-LFM3 GGUF)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::super::gguf_loader::{
        gpt2_bytes_to_unicode, TOKEN_TYPE_CONTROL, TOKEN_TYPE_NORMAL, TOKEN_TYPE_USER_DEFINED,
    };
    use super::super::gguf_preflight::GGUF_MAGIC;
    use super::super::k_quants::matvec_parallel;
    use super::super::kv_cache::ShortConvState;
    use super::super::native_server::NativeChatMessage;
    use super::super::quant_kernels::f32_to_bf16;
    use super::*;

    // Minimal GGUF v3 binary builder for hermetic in-memory micro-LFM3 tests.
    enum TestKvVal {
        U32(u32),
        F32(f32),
        Bool(bool),
        Str(String),
        U32Arr(Vec<u32>),
        I32Arr(Vec<i32>),
        BoolArr(Vec<bool>),
        StrArr(Vec<String>),
    }

    struct TestTensor {
        name: String,
        dims: Vec<u64>,
        qtype: GgmlType,
        bytes: Vec<u8>,
    }

    fn write_gguf_str(out: &mut Vec<u8>, s: &str) {
        out.extend_from_slice(&(s.len() as u64).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
    }

    fn encode_f32_slice(vals: &[f32]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(vals.len() * 4);
        for &v in vals {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        bytes
    }

    fn encode_bf16_slice(vals: &[f32]) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(vals.len() * 2);
        for &v in vals {
            bytes.extend_from_slice(&f32_to_bf16(v).to_le_bytes());
        }
        bytes
    }

    fn deterministic_weights(len: usize, seed: usize, scale: f32) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let x = ((i
                    .wrapping_mul(73)
                    .wrapping_add(seed.wrapping_mul(137))
                    .wrapping_add(19))
                    % 257) as f32;
                ((x / 128.0) - 1.0) * scale
            })
            .collect()
    }

    fn build_gguf_bytes(kvs: &[(&str, TestKvVal)], tensors: &[TestTensor]) -> Vec<u8> {
        const ALIGN: usize = 32;
        let mut out = Vec::new();
        out.extend_from_slice(&GGUF_MAGIC);
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&(tensors.len() as u64).to_le_bytes());
        out.extend_from_slice(&(kvs.len() as u64).to_le_bytes());

        for (key, val) in kvs {
            write_gguf_str(&mut out, key);
            match val {
                TestKvVal::U32(v) => {
                    out.extend_from_slice(&4u32.to_le_bytes());
                    out.extend_from_slice(&v.to_le_bytes());
                }
                TestKvVal::F32(v) => {
                    out.extend_from_slice(&6u32.to_le_bytes());
                    out.extend_from_slice(&v.to_le_bytes());
                }
                TestKvVal::Bool(v) => {
                    out.extend_from_slice(&7u32.to_le_bytes());
                    out.push(u8::from(*v));
                }
                TestKvVal::Str(s) => {
                    out.extend_from_slice(&8u32.to_le_bytes());
                    write_gguf_str(&mut out, s);
                }
                TestKvVal::U32Arr(arr) => {
                    out.extend_from_slice(&9u32.to_le_bytes());
                    out.extend_from_slice(&4u32.to_le_bytes());
                    out.extend_from_slice(&(arr.len() as u64).to_le_bytes());
                    for &v in arr {
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
                TestKvVal::I32Arr(arr) => {
                    out.extend_from_slice(&9u32.to_le_bytes());
                    out.extend_from_slice(&5u32.to_le_bytes());
                    out.extend_from_slice(&(arr.len() as u64).to_le_bytes());
                    for &v in arr {
                        out.extend_from_slice(&v.to_le_bytes());
                    }
                }
                TestKvVal::BoolArr(arr) => {
                    out.extend_from_slice(&9u32.to_le_bytes());
                    out.extend_from_slice(&7u32.to_le_bytes());
                    out.extend_from_slice(&(arr.len() as u64).to_le_bytes());
                    for &v in arr {
                        out.push(u8::from(v));
                    }
                }
                TestKvVal::StrArr(arr) => {
                    out.extend_from_slice(&9u32.to_le_bytes());
                    out.extend_from_slice(&8u32.to_le_bytes());
                    out.extend_from_slice(&(arr.len() as u64).to_le_bytes());
                    for s in arr {
                        write_gguf_str(&mut out, s);
                    }
                }
            }
        }

        let mut offsets = Vec::with_capacity(tensors.len());
        let mut cursor = 0usize;
        for t in tensors {
            let aligned = cursor.div_ceil(ALIGN) * ALIGN;
            offsets.push(aligned);
            cursor = aligned + t.bytes.len();
        }

        for (t, &off) in tensors.iter().zip(offsets.iter()) {
            write_gguf_str(&mut out, &t.name);
            out.extend_from_slice(&(t.dims.len() as u32).to_le_bytes());
            for &d in &t.dims {
                out.extend_from_slice(&d.to_le_bytes());
            }
            out.extend_from_slice(&t.qtype.id().to_le_bytes());
            out.extend_from_slice(&(off as u64).to_le_bytes());
        }

        let header_end = out.len();
        let data_start = header_end.div_ceil(ALIGN) * ALIGN;
        out.resize(data_start, 0);

        for (t, &off) in tensors.iter().zip(offsets.iter()) {
            let target = data_start + off;
            if out.len() < target {
                out.resize(target, 0);
            }
            out.extend_from_slice(&t.bytes);
        }

        out
    }

    /// Build a synthetic 3-layer micro-LFM3 GGUF:
    /// - Layer 0: causal ShortConv (`head_count_kv = 0`, `l_cache = 4`)
    /// - Layer 1: SWA GQA (`head_count_kv = 2`, `sliding_window = 4`)
    /// - Layer 2: Full GQA (`head_count_kv = 2`, partial RoPE via `rope_freqs.weight`)
    fn build_micro_lfm3_gguf(include_post_attn: bool, include_post_ffw: bool) -> GgufModelFile {
        build_micro_lfm3_gguf_with_opts(include_post_attn, include_post_ffw, Some(128), false)
    }

    fn build_micro_lfm3_gguf_with_opts(
        include_post_attn: bool,
        include_post_ffw: bool,
        context_length: Option<u32>,
        include_latent_registers: bool,
    ) -> GgufModelFile {
        let n_embd = 32usize;
        let n_ff = 64usize;
        let n_head = 4usize;
        let head_dim = 8usize;
        let n_head_kv = 2usize;
        let l_cache = 4usize;
        let swa_window = 4usize;

        let table = gpt2_bytes_to_unicode();
        let mut tokens: Vec<String> = table.iter().map(|c| c.to_string()).collect();
        let mut token_types: Vec<i32> = vec![TOKEN_TYPE_NORMAL; tokens.len()];
        let special_base = tokens.len() as u32;
        for (tok, tt) in [
            ("<|startoftext|>", TOKEN_TYPE_CONTROL),
            ("<|endoftext|>", TOKEN_TYPE_CONTROL),
            ("<|im_start|>", TOKEN_TYPE_CONTROL),
            ("<|im_end|>", TOKEN_TYPE_CONTROL),
            ("<think>", TOKEN_TYPE_USER_DEFINED),
            ("</think>", TOKEN_TYPE_USER_DEFINED),
        ] {
            tokens.push(tok.to_string());
            token_types.push(tt);
        }
        if include_latent_registers {
            for idx in 0..16 {
                tokens.push(format!("<|latent_{idx}|>"));
                token_types.push(TOKEN_TYPE_CONTROL);
            }
        }
        let vocab_size = tokens.len();

        let mut kvs = vec![
            ("general.architecture", TestKvVal::Str("lfm3".to_string())),
            (
                "general.name",
                TestKvVal::Str("micro-lfm3-test".to_string()),
            ),
            ("lfm3.block_count", TestKvVal::U32(3)),
        ];
        if let Some(ctx) = context_length {
            kvs.push(("lfm3.context_length", TestKvVal::U32(ctx)));
        }
        kvs.extend([
            ("lfm3.embedding_length", TestKvVal::U32(n_embd as u32)),
            ("lfm3.feed_forward_length", TestKvVal::U32(n_ff as u32)),
            ("lfm3.attention.head_count", TestKvVal::U32(n_head as u32)),
            (
                "lfm3.attention.head_count_kv",
                TestKvVal::U32Arr(vec![0, n_head_kv as u32, n_head_kv as u32]),
            ),
            (
                "lfm3.attention.sliding_window_pattern",
                TestKvVal::BoolArr(vec![false, true, false]),
            ),
            (
                "lfm3.attention.sliding_window",
                TestKvVal::U32(swa_window as u32),
            ),
            ("lfm3.attention.key_length", TestKvVal::U32(head_dim as u32)),
            (
                "lfm3.attention.value_length",
                TestKvVal::U32(head_dim as u32),
            ),
            ("lfm3.rope.dimension_count", TestKvVal::U32(head_dim as u32)),
            ("lfm3.rope.freq_base", TestKvVal::F32(1_000_000.0)),
            ("lfm3.rope.freq_base_swa", TestKvVal::F32(10_000.0)),
            ("lfm3.shortconv.l_cache", TestKvVal::U32(l_cache as u32)),
            (
                "lfm3.attention.layer_norm_rms_epsilon",
                TestKvVal::F32(1e-5),
            ),
            ("tokenizer.ggml.model", TestKvVal::Str("gpt2".to_string())),
            ("tokenizer.ggml.pre", TestKvVal::Str("lfm2".to_string())),
            ("tokenizer.ggml.tokens", TestKvVal::StrArr(tokens)),
            ("tokenizer.ggml.token_type", TestKvVal::I32Arr(token_types)),
            ("tokenizer.ggml.merges", TestKvVal::StrArr(Vec::new())),
            ("tokenizer.ggml.bos_token_id", TestKvVal::U32(special_base)),
            (
                "tokenizer.ggml.eos_token_id",
                TestKvVal::U32(special_base + 3),
            ),
            ("tokenizer.ggml.add_bos_token", TestKvVal::Bool(false)),
        ]);

        let mut tensors = Vec::new();
        fn push_f32(tensors: &mut Vec<TestTensor>, name: String, dims: Vec<u64>, vals: &[f32]) {
            tensors.push(TestTensor {
                name,
                dims,
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(vals),
            });
        }

        // Tied token_embd.weight + output_norm + shared partial-RoPE rope_freqs.weight
        push_f32(
            &mut tensors,
            "token_embd.weight".to_string(),
            vec![n_embd as u64, vocab_size as u64],
            &deterministic_weights(n_embd * vocab_size, 1, 0.25),
        );
        push_f32(
            &mut tensors,
            "output_norm.weight".to_string(),
            vec![n_embd as u64],
            &vec![1.0f32; n_embd],
        );
        push_f32(
            &mut tensors,
            "rope_freqs.weight".to_string(),
            vec![(head_dim / 2) as u64],
            &[1.0f32, 1.0, 1e30, 1e30],
        );

        for l in 0..3usize {
            let seed = (l + 1) * 17;
            push_f32(
                &mut tensors,
                format!("blk.{l}.attn_norm.weight"),
                vec![n_embd as u64],
                &vec![0.9f32; n_embd],
            );
            push_f32(
                &mut tensors,
                format!("blk.{l}.ffn_norm.weight"),
                vec![n_embd as u64],
                &vec![0.95f32; n_embd],
            );
            if include_post_attn {
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.post_attention_norm.weight"),
                    vec![n_embd as u64],
                    &vec![0.85f32; n_embd],
                );
            }
            if include_post_ffw {
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.post_ffw_norm.weight"),
                    vec![n_embd as u64],
                    &vec![0.85f32; n_embd],
                );
            }
            push_f32(
                &mut tensors,
                format!("blk.{l}.ffn_gate.weight"),
                vec![n_embd as u64, n_ff as u64],
                &deterministic_weights(n_embd * n_ff, seed + 1, 0.15),
            );
            push_f32(
                &mut tensors,
                format!("blk.{l}.ffn_up.weight"),
                vec![n_embd as u64, n_ff as u64],
                &deterministic_weights(n_embd * n_ff, seed + 2, 0.15),
            );
            push_f32(
                &mut tensors,
                format!("blk.{l}.ffn_down.weight"),
                vec![n_ff as u64, n_embd as u64],
                &deterministic_weights(n_ff * n_embd, seed + 3, 0.15),
            );

            if l == 0 {
                // ShortConv layer
                push_f32(
                    &mut tensors,
                    "blk.0.shortconv.in_proj.weight".to_string(),
                    vec![n_embd as u64, (3 * n_embd) as u64],
                    &deterministic_weights(n_embd * 3 * n_embd, seed + 4, 0.2),
                );
                push_f32(
                    &mut tensors,
                    "blk.0.shortconv.conv.weight".to_string(),
                    vec![l_cache as u64, n_embd as u64],
                    &deterministic_weights(l_cache * n_embd, seed + 5, 0.3),
                );
                push_f32(
                    &mut tensors,
                    "blk.0.shortconv.out_proj.weight".to_string(),
                    vec![n_embd as u64, n_embd as u64],
                    &deterministic_weights(n_embd * n_embd, seed + 6, 0.2),
                );
            } else {
                // Attention layer (l=1 SWA, l=2 Full) with BF16 per-head attn_gate.
                let q_dim = n_head * head_dim;
                let kv_dim = n_head_kv * head_dim;
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.attn_q.weight"),
                    vec![n_embd as u64, q_dim as u64],
                    &deterministic_weights(n_embd * q_dim, seed + 4, 0.2),
                );
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.attn_k.weight"),
                    vec![n_embd as u64, kv_dim as u64],
                    &deterministic_weights(n_embd * kv_dim, seed + 5, 0.2),
                );
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.attn_v.weight"),
                    vec![n_embd as u64, kv_dim as u64],
                    &deterministic_weights(n_embd * kv_dim, seed + 6, 0.2),
                );
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.attn_q_norm.weight"),
                    vec![head_dim as u64],
                    &vec![1.1f32; head_dim],
                );
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.attn_k_norm.weight"),
                    vec![head_dim as u64],
                    &vec![1.05f32; head_dim],
                );
                tensors.push(TestTensor {
                    name: format!("blk.{l}.attn_gate.weight"),
                    dims: vec![n_embd as u64, n_head as u64],
                    qtype: GgmlType::Bf16,
                    bytes: encode_bf16_slice(&deterministic_weights(
                        n_embd * n_head,
                        seed + 7,
                        0.25,
                    )),
                });
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.attn_output.weight"),
                    vec![q_dim as u64, n_embd as u64],
                    &deterministic_weights(q_dim * n_embd, seed + 8, 0.2),
                );
            }
        }

        let raw = build_gguf_bytes(&kvs, &tensors);
        GgufModelFile::from_bytes(raw).expect("parse synthetic micro-LFM3 GGUF")
    }

    #[test]
    fn micro_lfm3_forward_streaming_reset_and_swa_wrap() {
        let gguf = build_micro_lfm3_gguf(true, true);
        let mut engine = NativeLfm3Engine::from_gguf_with_kv(
            gguf,
            32,
            Some(KvPrecision::Q8_0),
            "micro-lfm3".to_string(),
        )
        .expect("load micro-LFM3 engine");

        assert_eq!(engine.architecture(), "lfm3");
        assert_eq!(engine.model_id(), "micro-lfm3");
        assert_eq!(engine.engine_kind(), EngineKind::InProcessRust);
        assert_eq!(engine.config().num_shortconv_layers(), 1);
        assert_eq!(engine.config().num_swa_layers(), 1);
        assert_eq!(engine.config().num_full_attn_layers(), 1);

        // Initial stats: ShortConv recurrent ring allocated (3 * 32 * 4 = 384 B),
        // attention KV pages lazily unallocated.
        let init_stats = engine.kv_stats();
        assert_eq!(init_stats.recurrent_state_bytes, 3 * 32 * 4);
        assert_eq!(init_stats.pages_allocated, 0);
        assert_eq!(init_stats.seq_len, 0);

        // Chat prompt formatting via NativeCausalModel default trait impl.
        let formatted = engine.format_chat_prompt(&[NativeChatMessage::new("user", "hi")], None);
        assert!(formatted.starts_with("<|startoftext|><|im_start|>user\nhi<|im_end|>"));
        assert!(formatted.ends_with("<|im_start|>assistant\n"));

        // Run greedy streaming long enough to wrap the SWA ring (window = 4) multiple times.
        let prompt = "<|startoftext|><|im_start|>user\nabc<|im_end|>\n<|im_start|>assistant\n";
        let mut pieces = String::new();
        let res1 = NativeCausalModel::generate_streaming(
            &mut engine,
            prompt,
            10,
            0.0,
            40,
            0.95,
            42,
            &mut |piece| {
                pieces.push_str(piece);
                true
            },
        )
        .expect("generate_streaming micro-LFM3");

        assert_eq!(pieces, res1.text);
        assert!(!res1.token_ids.is_empty());
        assert!(
            engine.scratch.logits.iter().all(|v| v.is_finite()),
            "logits must contain zero NaN/Inf"
        );
        assert!(res1.kv_stats.recurrent_state_bytes > 0);
        assert_eq!(res1.kv_stats.recurrent_state_bytes, 3 * 32 * 4);
        assert!(
            res1.kv_stats.seq_len > 4,
            "sequence length {} must exceed SWA window 4",
            res1.kv_stats.seq_len
        );
        assert!(
            res1.kv_stats.swa_saved_bytes > 0,
            "SWA ring cap must actively save KV bytes after wrapping"
        );
        assert_eq!(
            engine.kv_cache.valid_range(1, res1.kv_stats.seq_len).len(),
            4,
            "SWA layer valid_range must stay capped at sliding_window=4"
        );
        assert_eq!(
            engine.kv_cache.valid_range(2, res1.kv_stats.seq_len).len(),
            res1.kv_stats.seq_len,
            "Full attention layer must attend to full sequence"
        );

        // Verify early cancellation returns finish_reason = "cancelled".
        let cancel_res = NativeCausalModel::generate_streaming(
            &mut engine,
            prompt,
            10,
            0.0,
            40,
            0.95,
            42,
            &mut |_piece| false,
        )
        .expect("cancelled generate_streaming");
        assert_eq!(cancel_res.finish_reason, "cancelled");

        // Verify reset_kv zeroes ShortConv state, reclaims attention pages, and
        // preserves bit-identical determinism on replay.
        engine.reset_kv();
        let after_reset = engine.kv_stats();
        assert_eq!(after_reset.seq_len, 0);
        assert_eq!(after_reset.pages_allocated, 0);
        assert_eq!(after_reset.recurrent_state_bytes, 3 * 32 * 4);
        assert!(
            engine
                .kv_cache
                .shortconv_state(0)
                .unwrap()
                .as_slice()
                .iter()
                .all(|&v| v == 0.0),
            "ShortConv ring must be zeroed by reset_kv"
        );

        let res2 = NativeCausalModel::generate_streaming(
            &mut engine,
            prompt,
            10,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .expect("replay generate_streaming");
        assert_eq!(res1.token_ids, res2.token_ids);
        assert_eq!(res1.text, res2.text);
    }

    #[test]
    fn shortconv_causal_tap_ordering_matches_reference() {
        let channels = 6usize;
        let l_cache = 4usize;
        let d_conv = l_cache - 1;
        let steps = 10usize;

        // Raw GGML layout: [l_cache, channels] -> channel ch, tap j at ch * l_cache + j.
        let conv_ggml = deterministic_weights(l_cache * channels, 91, 0.5);
        let mut conv_taps = vec![0.0f32; l_cache * channels];
        for ch in 0..channels {
            for j in 0..l_cache {
                conv_taps[j * channels + ch] = conv_ggml[ch * l_cache + j];
            }
        }

        let seq_bx: Vec<Vec<f32>> = (0..steps)
            .map(|t| deterministic_weights(channels, 200 + t, 1.0))
            .collect();

        let mut sc_state = ShortConvState::new(channels, l_cache).unwrap();
        let mut out_ring = vec![0.0f32; channels];

        for (t, bx_cur) in seq_bx.iter().enumerate() {
            // Streaming tap-major ShortConv update (exact engine code path).
            let w_cur = &conv_taps[d_conv * channels..(d_conv + 1) * channels];
            for ch in 0..channels {
                out_ring[ch] = bx_cur[ch] * w_cur[ch];
            }
            for j in 0..d_conv {
                let lag = d_conv - j;
                let hist = sc_state.history_lag(lag).unwrap();
                let w_tap = &conv_taps[j * channels..(j + 1) * channels];
                for ch in 0..channels {
                    out_ring[ch] += hist[ch] * w_tap[ch];
                }
            }
            sc_state.push(bx_cur).unwrap();

            // Reference naive left-zero-padded causal conv1d matching `ggml_ssm_conv`.
            for ch in 0..channels {
                let mut expected = 0.0f32;
                for j in 0..l_cache {
                    let src_t = t as isize + j as isize - d_conv as isize;
                    let sample = if src_t >= 0 {
                        seq_bx[src_t as usize][ch]
                    } else {
                        0.0
                    };
                    expected += sample * conv_ggml[ch * l_cache + j];
                }
                assert!(
                    (out_ring[ch] - expected).abs() < 1e-6,
                    "step {t} ch {ch}: ring={} vs ref={expected}",
                    out_ring[ch]
                );
            }
        }
    }

    #[test]
    fn rope_neox_with_partial_freq_factors_preserves_unrotated_dims() {
        let head_dim = 8usize;
        let half = head_dim / 2;
        let base = 1_000_000.0f64;
        let freq_factors = [1.0f64, 1.0, 1e30, 1e30];
        let pos = 100_000.0f64;

        let mut cos = vec![0.0f32; half];
        let mut sin = vec![0.0f32; half];
        for i in 0..half {
            let inv_f = base.powf(-(2.0 * i as f64) / (head_dim as f64)) / freq_factors[i];
            let (s, c) = (pos * inv_f).sin_cos();
            sin[i] = s as f32;
            cos[i] = c as f32;
        }

        let orig = [1.0f32, -2.0, 3.25, -4.5, 0.75, 1.5, -2.75, 5.125];
        let mut rotated = orig;
        apply_rope_neox_inplace(&mut rotated, &cos, &sin);

        // First two pairs (0,4) and (1,5) must actually rotate while preserving L2 norm.
        assert!((rotated[0] - orig[0]).abs() > 1e-2);
        let norm_pair0_before = orig[0].hypot(orig[4]);
        let norm_pair0_after = rotated[0].hypot(rotated[4]);
        assert!((norm_pair0_before - norm_pair0_after).abs() < 1e-5);

        // Upper two pairs (2,6) and (3,7) have freq_factor=1e30 -> unrotated NoPE dims.
        for idx in [2usize, 3, 6, 7] {
            assert!(
                (rotated[idx] - orig[idx]).abs() < 1e-6,
                "unrotated dim {idx} drifted: {} vs {}",
                rotated[idx],
                orig[idx]
            );
        }
    }

    #[test]
    fn auto_kv_precision_non_sandwich_norm_and_matvec_pool_parity() {
        // Non-sandwich variant (neither post_attention_norm nor post_ffw_norm).
        let gguf = build_micro_lfm3_gguf(false, false);
        let mut engine =
            NativeLfm3Engine::from_gguf_with_kv(gguf, 32, None, String::new()).unwrap();
        assert_eq!(engine.model_id(), "micro-lfm3-test");
        let logits = engine.forward_logits(b'A' as u32, 0).unwrap();
        assert!(logits.iter().all(|v| v.is_finite()));

        // Mismatched sandwich norms must fail closed.
        let bad_gguf = build_micro_lfm3_gguf(true, false);
        let err = NativeLfm3Engine::from_gguf_with_kv(
            bad_gguf,
            32,
            Some(KvPrecision::Q8_0),
            "bad".to_string(),
        )
        .err()
        .expect("mismatched post norms must error");
        assert!(err.to_string().contains("post_attention_norm"));

        // Verify persistent MatvecPool matches `k_quants::matvec_parallel` bit-for-bit.
        let rows = 128usize;
        let cols = 64usize;
        let w_f32 = deterministic_weights(rows * cols, 7, 0.3);
        let w_raw = encode_f32_slice(&w_f32);
        let x = deterministic_weights(cols, 13, 0.7);
        let isa = detect_cpu_isa();

        let mat = MatrixRef {
            range: 0..w_raw.len(),
            qtype: GgmlType::F32,
            in_cols: cols,
            out_rows: rows,
            row_bytes: cols * 4,
        };
        let pool = MatvecPool::new(4);
        let act_q8 = Q8_0Activation::quantize(&x).unwrap();
        let mut out_pool = vec![0.0f32; rows];
        let mut out_ref = vec![0.0f32; rows];

        pool.matvec_with_act(&w_raw, &mat, &x, &act_q8, &mut out_pool, isa)
            .unwrap();
        matvec_parallel(GgmlType::F32, &w_raw, rows, cols, &x, &mut out_ref, isa, 4).unwrap();

        for (i, (&a, &b)) in out_pool.iter().zip(out_ref.iter()).enumerate() {
            assert!((a - b).abs() < 1e-6, "row {i}: pool={a} vs ref={b}");
        }
    }

    #[test]
    fn micro_lfm3_device_selection_and_metal_cpu_parity() {
        use super::super::gpu_amd_mlir::AmdMlirComputeBackend;
        use super::super::gpu_cuda::CudaComputeBackend;

        let mem_gguf = build_micro_lfm3_gguf(true, true);
        let tmp = tempfile::NamedTempFile::new().expect("temp micro lfm3 gguf");
        std::fs::write(tmp.path(), mem_gguf.raw_bytes()).expect("write micro lfm3 gguf");

        // 1. Explicit CPU device skips GPU and reports CpuSimd honestly.
        let mut cpu_engine = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open cpu lfm3 gguf"),
            32,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-cpu".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("init CPU micro-LFM3");
        assert_eq!(cpu_engine.compute_backend(), ComputeBackendKind::CpuSimd);
        assert_eq!(
            NativeCausalModel::compute_backend(&cpu_engine),
            ComputeBackendKind::CpuSimd
        );
        assert!(cpu_engine.gpu.is_none());

        let prompt = "<|startoftext|><|im_start|>user\nabc<|im_end|>\n<|im_start|>assistant\n";
        let cpu_res = NativeCausalModel::generate_streaming(
            &mut cpu_engine,
            prompt,
            8,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .expect("CPU micro-LFM3 generate");
        let cpu_logits = cpu_engine
            .forward_logits(b'A' as u32, 0)
            .expect("CPU micro-LFM3 logits")
            .to_vec();

        // 2. Explicit Metal on macOS (or honest Err on non-macOS) with threshold=0
        // so ShortConv in_proj/out_proj, Attention [Q,K,V,gate] + attn_output,
        // fused SwiGLU FFN, and LM head ALL execute on Metal GPU.
        let metal_res = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open metal lfm3 gguf"),
            32,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-metal".to_string(),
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
            assert!(metal_engine.gpu_dispatches_any);
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            assert!(
                metal_engine
                    .gpu
                    .as_ref()
                    .expect("gpu executor")
                    .is_zero_copy(),
                "mmap GGUF should register zero-copy UMA weight region on macOS/iOS"
            );

            let metal_gen = NativeCausalModel::generate_streaming(
                &mut metal_engine,
                prompt,
                8,
                0.0,
                40,
                0.95,
                42,
                &mut |_| true,
            )
            .expect("Metal micro-LFM3 generate");
            assert_eq!(
                metal_gen.token_ids, cpu_res.token_ids,
                "Metal greedy tokens must match CPU SIMD exactly on LFM3"
            );
            assert_eq!(metal_gen.text, cpu_res.text);

            let metal_logits = metal_engine
                .forward_logits(b'A' as u32, 0)
                .expect("Metal micro-LFM3 logits")
                .to_vec();
            let max_diff = cpu_logits
                .iter()
                .zip(metal_logits.iter())
                .map(|(&a, &b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_diff < 1e-2,
                "Metal vs CPU micro-LFM3 logit max_abs_diff={max_diff:.6e}"
            );
            // Explicitly drop `metal_engine` to verify `metal_scratch`-before-`gpu`-before-`gguf` drop order.
            drop(metal_engine);
        } else {
            assert!(
                metal_res.is_err(),
                "Explicit Metal request must return Err when Metal is unavailable"
            );
        }

        // 3. Explicit CUDA / AMD MLIR MUST fail closed when unavailable (Slice 2 Bug 1).
        if !CudaComputeBackend::probe().is_available() {
            let cuda_res = NativeLfm3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(tmp.path()).expect("open cuda lfm3 gguf"),
                32,
                Some(KvPrecision::Q8_0),
                "micro-lfm3-cuda".to_string(),
                ComputeDevicePreference::Cuda,
                0,
            );
            assert!(
                cuda_res.is_err(),
                "Explicit CUDA request must fail closed when CUDA is unavailable"
            );
            let cuda_ord_res = NativeLfm3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(tmp.path()).expect("open cuda:1 lfm3 gguf"),
                32,
                Some(KvPrecision::Q8_0),
                "micro-lfm3-cuda-1".to_string(),
                ComputeDevicePreference::CudaOrdinal(1),
                0,
            );
            assert!(
                cuda_ord_res.is_err(),
                "Explicit CUDA ordinal request must fail closed when CUDA is unavailable"
            );
        }
        if !AmdMlirComputeBackend::probe().is_gpu_available() {
            let amd_res = NativeLfm3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::open(tmp.path()).expect("open amd lfm3 gguf"),
                32,
                Some(KvPrecision::Q8_0),
                "micro-lfm3-amd".to_string(),
                ComputeDevicePreference::AmdMlir,
                0,
            );
            assert!(
                amd_res.is_err(),
                "Explicit AMD MLIR request must fail closed when AMD HIP GPU is unavailable"
            );
        }

        // 4. Honest `compute_backend()` (Slice 2 Suggestion 2):
        //    - Below `DEFAULT_METAL_MIN_BATCH_OPS` (micro-LFM3 max projection is 8,384 ops < 1M),
        //      Auto MUST report `CpuSimd` because zero projections cross the GPU dispatch gate.
        //    - With `min_batch_ops = 0`, Auto crosses the threshold and reports the active GPU.
        let auto_below = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open auto-below lfm3 gguf"),
            32,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-auto-below".to_string(),
            ComputeDevicePreference::Auto,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .expect("Auto load LFM3 below threshold");
        assert!(
            !auto_below.gpu_dispatches_any,
            "micro-LFM3 projections must stay below 1M-op GPU threshold"
        );
        assert_eq!(auto_below.compute_backend(), ComputeBackendKind::CpuSimd);

        let auto_eligible = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::open(tmp.path()).expect("open auto-eligible lfm3 gguf"),
            32,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-auto-eligible".to_string(),
            ComputeDevicePreference::Auto,
            0,
        )
        .expect("Auto load LFM3 at threshold=0");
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
    fn chunk_resolvability_and_gpu_fallback_safety() {
        // Verify chunk-boundary detection logic (Slice 2 Suggestion 3).
        let cap = 4096usize;
        let total = 10_000usize;
        // Single chunk always resolves any in-bounds range.
        assert!(range_in_single_chunk(&(0..total), total, 1, cap));
        assert!(!range_in_single_chunk(&(0..total + 1), total, 1, cap));
        assert!(!range_in_single_chunk(&(0..64), total, 0, cap));

        // Multi-chunk: ranges strictly inside chunk 0, chunk 1, or chunk 2 resolve.
        assert!(range_in_single_chunk(&(0..4096), total, 3, cap));
        assert!(range_in_single_chunk(&(4096..8192), total, 3, cap));
        assert!(range_in_single_chunk(&(8192..10_000), total, 3, cap));
        assert!(range_in_single_chunk(&(4096..4096), total, 3, cap));

        // Multi-chunk: ranges crossing a chunk boundary (4096 or 8192) are rejected cleanly.
        assert!(!range_in_single_chunk(&(4095..4097), total, 3, cap));
        assert!(!range_in_single_chunk(&(0..4097), total, 3, cap));
        assert!(!range_in_single_chunk(&(8000..8200), total, 3, cap));

        // Verify a loaded engine with an undersized GPU weight backing never fails mid-token
        // (falls back cleanly to CPU on unresolvable / failed GPU projections).
        if MetalComputeBackend::is_available() {
            let gguf = build_micro_lfm3_gguf(true, true);
            let mut cpu_ref = NativeLfm3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::from_bytes(gguf.raw_bytes().to_vec()).unwrap(),
                64,
                Some(KvPrecision::Q8_0),
                "ref".to_string(),
                ComputeDevicePreference::Cpu,
                DEFAULT_METAL_MIN_BATCH_OPS,
            )
            .unwrap();
            let mut fallback_engine = NativeLfm3Engine::from_gguf_with_kv_and_device(
                gguf,
                64,
                Some(KvPrecision::Q8_0),
                "fallback".to_string(),
                ComputeDevicePreference::Cpu,
                0,
            )
            .unwrap();

            // Attach a tiny 64-byte Metal backing (smaller than every tensor offset)
            // so `matrix_resolvable_on_gpu` rejects every tensor and routes cleanly to CPU.
            let tiny = vec![0u8; 64];
            // SAFETY: `tiny` is copied (`is_mmap == false`) into Metal shared memory.
            let tiny_gpu = unsafe {
                GpuComputeExecutor::try_open_for_weights(
                    ComputeDevicePreference::Metal,
                    &tiny,
                    false,
                )
            }
            .unwrap()
            .unwrap();
            assert!(!compute_gpu_dispatches_any(
                &tiny_gpu,
                0,
                &fallback_engine.layers,
                &fallback_engine.output_weight
            ));
            fallback_engine.gpu = Some(tiny_gpu);
            fallback_engine.gpu_dispatches_any = true;

            let prompt =
                "<|startoftext|><|im_start|>user\nfallback test<|im_end|>\n<|im_start|>assistant\n";
            let ref_res = NativeCausalModel::generate_streaming(
                &mut cpu_ref,
                prompt,
                6,
                0.0,
                40,
                0.95,
                7,
                &mut |_| true,
            )
            .unwrap();
            let fb_res = NativeCausalModel::generate_streaming(
                &mut fallback_engine,
                prompt,
                6,
                0.0,
                40,
                0.95,
                7,
                &mut |_| true,
            )
            .unwrap();
            assert_eq!(fb_res.token_ids, ref_res.token_ids);
            assert_eq!(fb_res.text, ref_res.text);
        }
    }

    #[test]
    fn micro_lfm3_batched_prefill_matches_single_token_bit_exact() {
        let gguf_bytes = build_micro_lfm3_gguf(true, true).raw_bytes().to_vec();
        let prompt = "<|startoftext|><|im_start|>system\nBe concise.<|im_end|>\n<|im_start|>user\nVerify ShortConv + SWA + FullAttn batch prefill!<|im_end|>\n<|im_start|>assistant\n";

        // 1. CPU micro-batched prefill (B = 8 chunks + tail) vs token-by-token `forward_step`.
        let mut cpu_single = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
            128,
            Some(KvPrecision::Q8_0),
            "cpu-single".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .unwrap();
        let mut cpu_batch = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
            128,
            Some(KvPrecision::Q8_0),
            "cpu-batch".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .unwrap();

        let tokens = cpu_single.tokenizer().encode(prompt);
        assert!(
            tokens.len() > 20,
            "test prompt must span multiple B=8 CPU and B=16 Metal chunks, got {} tokens",
            tokens.len()
        );

        for (pos, &tok) in tokens.iter().enumerate() {
            let is_last = pos + 1 == tokens.len();
            cpu_single.forward_step(tok, pos, is_last).unwrap();
        }
        cpu_batch.prefill_tokens(&tokens, 0, true).unwrap();

        assert_eq!(cpu_batch.kv_cache.seq_len(), cpu_single.kv_cache.seq_len());
        // ShortConv recurrent ring state (layer 0) must match bit-exact.
        assert_eq!(
            cpu_batch.kv_cache.shortconv_state(0).unwrap().as_slice(),
            cpu_single.kv_cache.shortconv_state(0).unwrap().as_slice(),
            "ShortConv ring state diverged between batched and single-token CPU prefill"
        );
        assert_eq!(
            cpu_batch.kv_cache.shortconv_state(0).unwrap().cursor(),
            cpu_single.kv_cache.shortconv_state(0).unwrap().cursor()
        );

        let cpu_max_diff = cpu_single
            .scratch
            .logits
            .iter()
            .zip(cpu_batch.scratch.logits.iter())
            .map(|(&a, &b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(
            cpu_max_diff == 0.0,
            "CPU batched prefill must match single-token prefill bit-exact, got max_diff={cpu_max_diff:.6e}"
        );

        // Verify 8 greedy decode steps continue identically after prefill.
        let mut rng_s = SplitMix64::new(99);
        let mut rng_b = SplitMix64::new(99);
        for pos in (tokens.len()..).take(8) {
            let t_s = sample_logits(&cpu_single.scratch.logits, 0.0, 40, 0.95, &mut rng_s);
            let t_b = sample_logits(&cpu_batch.scratch.logits, 0.0, 40, 0.95, &mut rng_b);
            assert_eq!(t_b, t_s, "greedy decode token diverged at pos {pos}");
            cpu_single.forward_step(t_s, pos, true).unwrap();
            cpu_batch.forward_step(t_b, pos, true).unwrap();
        }

        // 2. Metal micro-batched prefill (B = 16 chunks + tail via `encode_matvec_multi_token`)
        //    vs single-token Metal prefill (threshold = 0).
        if MetalComputeBackend::is_available() {
            let mut metal_single = NativeLfm3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
                128,
                Some(KvPrecision::Q8_0),
                "metal-single".to_string(),
                ComputeDevicePreference::Metal,
                0,
            )
            .unwrap();
            let mut metal_batch = NativeLfm3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::from_bytes(gguf_bytes).unwrap(),
                128,
                Some(KvPrecision::Q8_0),
                "metal-batch".to_string(),
                ComputeDevicePreference::Metal,
                0,
            )
            .unwrap();
            assert_eq!(
                metal_batch.compute_backend(),
                ComputeBackendKind::AppleMetal
            );

            for (pos, &tok) in tokens.iter().enumerate() {
                let is_last = pos + 1 == tokens.len();
                metal_single.forward_step(tok, pos, is_last).unwrap();
            }
            metal_batch.prefill_tokens(&tokens, 0, true).unwrap();

            let metal_max_diff = metal_single
                .scratch
                .logits
                .iter()
                .zip(metal_batch.scratch.logits.iter())
                .map(|(&a, &b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                metal_max_diff <= 1e-4,
                "Metal batched prefill vs single-token Metal logits exceeded 1e-4: max_diff={metal_max_diff:.6e}"
            );

            let mut rng_ms = SplitMix64::new(99);
            let mut rng_mb = SplitMix64::new(99);
            for mpos in (tokens.len()..).take(8) {
                let t_ms = sample_logits(&metal_single.scratch.logits, 0.0, 40, 0.95, &mut rng_ms);
                let t_mb = sample_logits(&metal_batch.scratch.logits, 0.0, 40, 0.95, &mut rng_mb);
                assert_eq!(t_mb, t_ms, "Metal greedy decode diverged at pos {mpos}");
                metal_single.forward_step(t_ms, mpos, true).unwrap();
                metal_batch.forward_step(t_mb, mpos, true).unwrap();
            }
        }
    }

    #[test]
    fn micro_lfm3_prefix_reuse_shared_system_prompt_checkpoint_restore() {
        let gguf_bytes = build_micro_lfm3_gguf(true, true).raw_bytes().to_vec();
        let mut warm = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
            128,
            Some(KvPrecision::Q8_0),
            "lfm3-warm".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .unwrap();
        let mut cold = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(gguf_bytes).unwrap(),
            128,
            Some(KvPrecision::Q8_0),
            "lfm3-cold".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .unwrap();

        assert!(NativeCausalModel::supports_prefix_cache(&warm));
        assert_eq!(NativeCausalModel::cached_prefix_len(&warm), 0);

        // Turn 1: system prompt + User Q1 (long enough to advance ShortConv and wrap SWA window=4).
        let sys = NativeChatMessage::new("system", "You are a precise LFM3 assistant.");
        let turn1_prompt = warm.format_chat_prompt(
            &[sys.clone(), NativeChatMessage::new("user", "Question one?")],
            None,
        );
        let turn1_prompt_len = warm.tokenizer().encode(&turn1_prompt).len();

        let (res1, reused1) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm,
            &turn1_prompt,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .expect("Turn 1 prefix reuse");
        assert_eq!(reused1, 0);
        assert!(!res1.token_ids.is_empty());
        assert_eq!(
            warm.cached_prefix_len(),
            warm.kv_stats().seq_len,
            "invariant: cached_prompt_tokens.len() must equal kv_cache.seq_len()"
        );
        assert!(warm.kv_stats().seq_len > turn1_prompt_len);
        assert!(warm.prefix_checkpoints.len() >= 2);
        assert!(warm.prefix_checkpoints.len() <= MAX_PREFIX_CHECKPOINTS);

        // Turn 2A: shares ONLY the leading system prompt (brand new user question).
        // LFM3 has ShortConv so truncation is impossible without checkpoint restoration!
        assert!(!warm.kv_cache.can_truncate_prefix_losslessly(4));
        let turn2a_prompt = warm.format_chat_prompt(
            &[
                sys,
                NativeChatMessage::new("user", "Completely different second query!"),
            ],
            None,
        );
        let (warm_2a, reused_2a) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm,
            &turn2a_prompt,
            8,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .expect("Turn 2A shared system prompt");
        assert!(
            reused_2a > 0,
            "Turn 2A must restore the ShortConv+SWA system-prompt checkpoint (got reused={reused_2a})"
        );
        assert_eq!(warm.cached_prefix_len(), warm.kv_stats().seq_len);

        let cold_2a = NativeCausalModel::generate_streaming(
            &mut cold,
            &turn2a_prompt,
            8,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .expect("Cold Turn 2A");
        assert_eq!(
            warm_2a.token_ids, cold_2a.token_ids,
            "Checkpoint-restored Turn 2A must match cold Turn 2A 100% bit-exact"
        );
        assert_eq!(warm_2a.text, cold_2a.text);

        // Turn 2B: fresh Turn 1 -> Turn 2 sharing the ENTIRE Turn 1 system+prompt prefix
        // (restoring the end-of-prefill checkpoint after Turn 1 generated tokens).
        warm.reset_kv();
        assert_eq!(warm.cached_prefix_len(), 0);
        assert!(warm.prefix_checkpoints.is_empty());

        let (_r1, _) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm,
            &turn1_prompt,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .unwrap();
        let turn2b_prompt = format!("{turn1_prompt}Alternate assistant prefix ");
        let (warm_2b, reused_2b) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm,
            &turn2b_prompt,
            8,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .expect("Turn 2B full prompt checkpoint restore");
        assert_eq!(
            reused_2b, turn1_prompt_len,
            "Turn 2B must restore exact end-of-prefill checkpoint at {turn1_prompt_len}"
        );
        assert_eq!(warm.cached_prefix_len(), warm.kv_stats().seq_len);

        let cold_2b = NativeCausalModel::generate_streaming(
            &mut cold,
            &turn2b_prompt,
            8,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .expect("Cold Turn 2B");
        assert_eq!(
            warm_2b.token_ids, cold_2b.token_ids,
            "End-of-prefill checkpoint-restored Turn 2B must match cold Turn 2B 100% bit-exact"
        );
        assert_eq!(warm_2b.text, cold_2b.text);

        warm.reset_kv();
        assert_eq!(warm.cached_prefix_len(), 0);
        assert!(warm.prefix_checkpoints.is_empty());
    }

    #[test]
    fn micro_lfm3_prefix_reuse_multiturn_append_continuation_bit_exact() {
        let gguf_bytes = build_micro_lfm3_gguf(true, true).raw_bytes().to_vec();
        let mut warm = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
            128,
            Some(KvPrecision::Q8_0),
            "lfm3-mt-warm".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .unwrap();
        let mut cold = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
            128,
            Some(KvPrecision::Q8_0),
            "lfm3-mt-cold".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .unwrap();

        let sys = NativeChatMessage::new("system", "ShortConv multi-turn test.");
        let u1 = NativeChatMessage::new("user", "Hello turn one");
        let prompt1 = warm.format_chat_prompt(&[sys.clone(), u1.clone()], None);
        let prompt1_len = warm.tokenizer().encode(&prompt1).len();

        // Turn 1
        let (res1, reused1) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm,
            &prompt1,
            5,
            0.0,
            40,
            0.95,
            123,
            &mut |_| true,
        )
        .expect("Turn 1");
        assert_eq!(reused1, 0);
        assert_eq!(warm.cached_prefix_len(), warm.kv_stats().seq_len);
        let seq_after_t1 = warm.kv_stats().seq_len;
        assert!(seq_after_t1 > prompt1_len);

        // Turn 2: append Turn 1 assistant reply + User turn 2.
        let a1 = NativeChatMessage::new("assistant", res1.text.clone());
        let u2 = NativeChatMessage::new("user", "Follow-up turn two");
        let prompt2 = warm.format_chat_prompt(&[sys.clone(), u1.clone(), a1, u2.clone()], None);

        let (warm_res2, reused2) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm,
            &prompt2,
            6,
            0.0,
            40,
            0.95,
            123,
            &mut |_| true,
        )
        .expect("Warm Turn 2");
        assert!(
            reused2 >= prompt1_len,
            "Turn 2 must reuse at least Turn 1 prompt ({prompt1_len}), got {reused2}"
        );
        assert_eq!(warm.cached_prefix_len(), warm.kv_stats().seq_len);

        let cold_res2 = NativeCausalModel::generate_streaming(
            &mut cold,
            &prompt2,
            6,
            0.0,
            40,
            0.95,
            123,
            &mut |_| true,
        )
        .expect("Cold Turn 2");
        assert_eq!(
            warm_res2.token_ids, cold_res2.token_ids,
            "Warm Turn 2 must match cold Turn 2 100% bit-exact"
        );
        assert_eq!(warm_res2.text, cold_res2.text);

        // Turn 3: exact-length continuation right onto `cached_prompt_tokens`
        // (verifying Case 1 zero-rollback continuation where `reuse_len == prev_seq_len`).
        let prev_seq_len = warm.kv_stats().seq_len;
        let cached_prefix_bytes: Vec<u8> = {
            let mut b = Vec::new();
            for &tok in &warm.cached_prompt_tokens {
                warm.tokenizer().decode_token_bytes(tok, true, &mut b);
            }
            b
        };
        if let Ok(exact_prefix_str) = std::str::from_utf8(&cached_prefix_bytes) {
            let exact_cont_prompt = format!("{exact_prefix_str} next turn");
            let exact_cont_ids = warm.tokenizer().encode(&exact_cont_prompt);
            if exact_cont_ids.starts_with(&warm.cached_prompt_tokens)
                && exact_cont_ids.len() > prev_seq_len
            {
                let (warm_res3, reused3) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                    &mut warm,
                    &exact_cont_prompt,
                    5,
                    0.0,
                    40,
                    0.95,
                    123,
                    &mut |_| true,
                )
                .expect("Warm Turn 3 exact continuation");
                assert_eq!(
                    reused3, prev_seq_len,
                    "Exact continuation must reuse all {prev_seq_len} resident tokens with zero rollback"
                );
                assert_eq!(warm.cached_prefix_len(), warm.kv_stats().seq_len);
                assert!(warm.prefix_checkpoints.len() <= MAX_PREFIX_CHECKPOINTS);

                let cold_res3 = NativeCausalModel::generate_streaming(
                    &mut cold,
                    &exact_cont_prompt,
                    5,
                    0.0,
                    40,
                    0.95,
                    123,
                    &mut |_| true,
                )
                .expect("Cold Turn 3");
                assert_eq!(
                    warm_res3.token_ids, cold_res3.token_ids,
                    "Exact-length continuation Turn 3 must match cold Turn 3 100% bit-exact"
                );
                assert_eq!(warm_res3.text, cold_res3.text);
            }
        }

        // Also test direct exact-length continuation on an ASCII prompt (`max_tokens = 1`
        // leaves `cached_prompt_tokens == prompt_a`, then `prompt_b = prompt_a + suffix`
        // ALWAYS triggers exact-length continuation `reused == prompt_a.len()`!).
        warm.reset_kv();
        let prompt_a = "<|startoftext|><|im_start|>user\nExact append base";
        let prompt_a_len = warm.tokenizer().encode(prompt_a).len();
        let (_, r_a) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm,
            prompt_a,
            1,
            0.0,
            40,
            0.95,
            7,
            &mut |_| true,
        )
        .unwrap();
        assert_eq!(r_a, 0);
        assert_eq!(warm.cached_prefix_len(), prompt_a_len);
        assert_eq!(warm.kv_stats().seq_len, prompt_a_len);

        let prompt_b = "<|startoftext|><|im_start|>user\nExact append base + continuation!<|im_end|>\n<|im_start|>assistant\n";
        let (warm_b, r_b) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm,
            prompt_b,
            6,
            0.0,
            40,
            0.95,
            7,
            &mut |_| true,
        )
        .unwrap();
        assert_eq!(
            r_b, prompt_a_len,
            "Exact-length continuation must reuse all {prompt_a_len} tokens without rollback"
        );
        assert_eq!(warm.cached_prefix_len(), warm.kv_stats().seq_len);

        let cold_b = NativeCausalModel::generate_streaming(
            &mut cold,
            prompt_b,
            6,
            0.0,
            40,
            0.95,
            7,
            &mut |_| true,
        )
        .unwrap();
        assert_eq!(warm_b.token_ids, cold_b.token_ids);
        assert_eq!(warm_b.text, cold_b.text);

        // Verify exact-length + checkpoint prefix reuse on Metal when available.
        if MetalComputeBackend::is_available() {
            let mut m_warm = NativeLfm3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
                128,
                Some(KvPrecision::Q8_0),
                "lfm3-metal-warm".to_string(),
                ComputeDevicePreference::Metal,
                0,
            )
            .unwrap();
            let mut m_cold = NativeLfm3Engine::from_gguf_with_kv_and_device(
                GgufModelFile::from_bytes(gguf_bytes).unwrap(),
                128,
                Some(KvPrecision::Q8_0),
                "lfm3-metal-cold".to_string(),
                ComputeDevicePreference::Metal,
                0,
            )
            .unwrap();
            assert_eq!(m_warm.compute_backend(), ComputeBackendKind::AppleMetal);

            let (mr1, mr_hit1) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                &mut m_warm,
                &prompt1,
                5,
                0.0,
                40,
                0.95,
                123,
                &mut |_| true,
            )
            .unwrap();
            assert_eq!(mr_hit1, 0);
            let m_prompt2 = m_warm.format_chat_prompt(
                &[sys, u1, NativeChatMessage::new("assistant", mr1.text), u2],
                None,
            );
            let (m_warm2, mr_hit2) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                &mut m_warm,
                &m_prompt2,
                6,
                0.0,
                40,
                0.95,
                123,
                &mut |_| true,
            )
            .unwrap();
            assert!(mr_hit2 >= prompt1_len);
            let m_cold2 = NativeCausalModel::generate_streaming(
                &mut m_cold,
                &m_prompt2,
                6,
                0.0,
                40,
                0.95,
                123,
                &mut |_| true,
            )
            .unwrap();
            assert_eq!(
                m_warm2.token_ids, m_cold2.token_ids,
                "Metal multi-turn prefix reuse must match cold Metal Turn 2 identically"
            );
        }
    }

    #[test]
    fn micro_lfm3_flash_attention_rotated_q4_0_swa_wrap_and_prefix_reuse() {
        let gguf_bytes = build_micro_lfm3_gguf(true, true).raw_bytes().to_vec();
        let prompt = "<|startoftext|><|im_start|>system\nBe concise and exact.<|im_end|>\n<|im_start|>user\nVerify FlashAttention-2 with RotatedQ4_0 across SWA wrap-around!<|im_end|>\n<|im_start|>assistant\n";

        let mut single_q4 = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
            128,
            Some(KvPrecision::RotatedQ4_0),
            "lfm3-q4-single".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .unwrap();
        let mut batch_q4 = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
            128,
            Some(KvPrecision::RotatedQ4_0),
            "lfm3-q4-batch".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .unwrap();
        let mut ref_f32 = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
            128,
            Some(KvPrecision::F32),
            "lfm3-f32-ref".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .unwrap();

        let tokens = single_q4.tokenizer().encode(prompt);
        assert!(
            tokens.len() > CPU_PREFILL_BATCH_SIZE
                && tokens.len() > single_q4.config().sliding_window,
            "test prompt ({} tokens) must exceed both CPU_PREFILL_BATCH_SIZE and SWA window",
            tokens.len()
        );

        // 1. Batched prefill vs single-token prefill with RotatedQ4_0 FlashAttention-2.
        for (pos, &tok) in tokens.iter().enumerate() {
            single_q4
                .forward_step(tok, pos, pos + 1 == tokens.len())
                .unwrap();
        }
        batch_q4.prefill_tokens(&tokens, 0, true).unwrap();
        ref_f32.prefill_tokens(&tokens, 0, true).unwrap();

        assert_eq!(batch_q4.kv_stats().precision, KvPrecision::RotatedQ4_0);
        assert!(
            batch_q4.kv_stats().swa_saved_bytes > 0,
            "SWA wrap-around must record positive swa_saved_bytes under RotatedQ4_0"
        );
        let q4_batch_diff = single_q4
            .scratch
            .logits
            .iter()
            .zip(batch_q4.scratch.logits.iter())
            .map(|(&a, &b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert_eq!(
            q4_batch_diff, 0.0,
            "CPU batched prefill with RotatedQ4_0 flash_attention_head must match single-token bit-exact"
        );

        // Verify RotatedQ4_0 FlashAttention-2 tracks F32 reference closely even
        // at tiny synthetic head_dim=8 (zero-padded to Q4_0 block width 32).
        let mut dot = 0.0f64;
        let mut na = 0.0f64;
        let mut nb = 0.0f64;
        for (&a, &b) in ref_f32
            .scratch
            .logits
            .iter()
            .zip(batch_q4.scratch.logits.iter())
        {
            let af = f64::from(a);
            let bf = f64::from(b);
            dot += af * bf;
            na += af * af;
            nb += bf * bf;
        }
        let cos = dot / (na.sqrt() * nb.sqrt());
        assert!(
            cos > 0.98,
            "LFM3 RotatedQ4_0 FlashAttention-2 cosine similarity vs F32={cos:.6}"
        );

        // Verify `flash_attention_head` matches two-pass `dot_q_k_head` + `axpy_v_head`
        // directly on both the wrapped SWA layer (1) and full-attention layer (2).
        let head_dim = batch_q4.config().head_dim_k;
        let attn_scale = 1.0f32 / (head_dim as f32).sqrt();
        let q_probe: Vec<f32> = (0..head_dim).map(|i| (i as f32 + 1.0) * 0.25).collect();
        let mut scratch_a = vec![0.0f32; 64];
        let mut scratch_b = vec![0.0f32; 64];
        for layer_idx in [1usize, 2usize] {
            let valid = batch_q4
                .kv_cache
                .valid_range(layer_idx, batch_q4.kv_cache.seq_len());
            let kv_layer = batch_q4.kv_cache.attention_layer(layer_idx).unwrap();
            let mut flash_out = vec![0.0f32; head_dim];
            kv_layer
                .flash_attention_head(
                    valid.clone(),
                    0,
                    &q_probe,
                    attn_scale,
                    None,
                    &mut flash_out,
                    &mut scratch_a,
                    batch_q4.cpu_isa(),
                )
                .unwrap();

            let mut scores = Vec::with_capacity(valid.len());
            let mut max_s = f32::NEG_INFINITY;
            for pos in valid.clone() {
                let s = kv_layer
                    .dot_q_k_head(pos, 0, &q_probe, &mut scratch_b, batch_q4.cpu_isa())
                    .unwrap()
                    * attn_scale;
                scores.push(s);
                max_s = max_s.max(s);
            }
            let mut sum = 0.0f32;
            for s in &mut scores {
                *s = (*s - max_s).exp();
                sum += *s;
            }
            let mut ref_out = vec![0.0f32; head_dim];
            for (pos, w) in valid.zip(scores.into_iter().map(|s| s / sum)) {
                kv_layer
                    .axpy_v_head(pos, 0, w, &mut ref_out, &mut scratch_b)
                    .unwrap();
            }
            let max_err = flash_out
                .iter()
                .zip(ref_out.iter())
                .map(|(&a, &b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_err < 1e-5,
                "layer {layer_idx} RotatedQ4_0 flash_attention_head vs two-pass max_err={max_err:.6e}"
            );
        }

        // 6 autoregressive decode steps continue bit-identical across SWA wrap.
        let mut rng_s = SplitMix64::new(77);
        let mut rng_b = SplitMix64::new(77);
        for pos in (tokens.len()..).take(6) {
            let ts = sample_logits(&single_q4.scratch.logits, 0.0, 40, 0.95, &mut rng_s);
            let tb = sample_logits(&batch_q4.scratch.logits, 0.0, 40, 0.95, &mut rng_b);
            assert_eq!(tb, ts, "RotatedQ4_0 greedy decode diverged at pos {pos}");
            single_q4.forward_step(ts, pos, true).unwrap();
            batch_q4.forward_step(tb, pos, true).unwrap();
        }

        // 2. Multi-turn prefix reuse with RotatedQ4_0 across ShortConv + SWA checkpoint restore.
        let mut warm_q4 = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
            128,
            Some(KvPrecision::RotatedQ4_0),
            "lfm3-q4-warm".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .unwrap();
        let mut cold_q4 = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(gguf_bytes).unwrap(),
            128,
            Some(KvPrecision::RotatedQ4_0),
            "lfm3-q4-cold".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .unwrap();

        let sys = NativeChatMessage::new("system", "You are a precise LFM3 assistant.");
        let turn1_prompt = warm_q4.format_chat_prompt(
            &[
                sys.clone(),
                NativeChatMessage::new("user", "Turn one query"),
            ],
            None,
        );
        let turn1_prompt_len = warm_q4.tokenizer().encode(&turn1_prompt).len();

        let (_, reused_1) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm_q4,
            &turn1_prompt,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .expect("Turn 1 RotatedQ4_0");
        assert_eq!(reused_1, 0);
        assert!(warm_q4.kv_stats().seq_len > turn1_prompt_len);
        assert!(warm_q4.kv_stats().swa_saved_bytes > 0);

        // Turn 2A: shared system prompt checkpoint restore across ShortConv + SWA wrap.
        let turn2a_prompt = warm_q4.format_chat_prompt(
            &[
                sys,
                NativeChatMessage::new("user", "New question sharing system prompt"),
            ],
            None,
        );
        let (warm_2a, reused_2a) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm_q4,
            &turn2a_prompt,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .expect("Warm Turn 2A RotatedQ4_0");
        assert!(
            reused_2a > 0,
            "RotatedQ4_0 Turn 2A must restore ShortConv+SWA system checkpoint"
        );
        let cold_2a = NativeCausalModel::generate_streaming(
            &mut cold_q4,
            &turn2a_prompt,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .expect("Cold Turn 2A RotatedQ4_0");
        assert_eq!(warm_2a.token_ids, cold_2a.token_ids);
        assert_eq!(warm_2a.text, cold_2a.text);

        // Turn 2B: fresh Turn 1 -> Turn 2 sharing entire Turn 1 prompt across SWA wrap.
        warm_q4.reset_kv();
        let _ = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm_q4,
            &turn1_prompt,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .unwrap();
        let turn2b_prompt = format!("{turn1_prompt}follow-up suffix");
        let (warm_2b, reused_2b) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm_q4,
            &turn2b_prompt,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .expect("Warm Turn 2B RotatedQ4_0");
        assert_eq!(reused_2b, turn1_prompt_len);
        let cold_2b = NativeCausalModel::generate_streaming(
            &mut cold_q4,
            &turn2b_prompt,
            6,
            0.0,
            40,
            0.95,
            42,
            &mut |_| true,
        )
        .expect("Cold Turn 2B RotatedQ4_0");
        assert_eq!(warm_2b.token_ids, cold_2b.token_ids);
        assert_eq!(warm_2b.text, cold_2b.text);
    }

    #[allow(clippy::too_many_arguments)]
    fn build_micro_lfm3_gguf_custom(
        n_embd: usize,
        n_ff: usize,
        n_head: usize,
        n_head_kv: usize,
        head_dim: usize,
        rope_dim: usize,
        l_cache: usize,
        swa_window: usize,
        include_post_norms: bool,
    ) -> GgufModelFile {
        let table = gpt2_bytes_to_unicode();
        let mut tokens: Vec<String> = table.iter().map(|c| c.to_string()).collect();
        let mut token_types: Vec<i32> = vec![TOKEN_TYPE_NORMAL; tokens.len()];
        let special_base = tokens.len() as u32;
        for (tok, tt) in [
            ("<|startoftext|>", TOKEN_TYPE_CONTROL),
            ("<|endoftext|>", TOKEN_TYPE_CONTROL),
            ("<|im_start|>", TOKEN_TYPE_CONTROL),
            ("<|im_end|>", TOKEN_TYPE_CONTROL),
            ("<think>", TOKEN_TYPE_USER_DEFINED),
            ("</think>", TOKEN_TYPE_USER_DEFINED),
        ] {
            tokens.push(tok.to_string());
            token_types.push(tt);
        }
        let vocab_size = tokens.len();

        let kvs = vec![
            ("general.architecture", TestKvVal::Str("lfm3".to_string())),
            (
                "general.name",
                TestKvVal::Str("micro-lfm3-custom".to_string()),
            ),
            ("lfm3.block_count", TestKvVal::U32(3)),
            ("lfm3.context_length", TestKvVal::U32(256)),
            ("lfm3.embedding_length", TestKvVal::U32(n_embd as u32)),
            ("lfm3.feed_forward_length", TestKvVal::U32(n_ff as u32)),
            ("lfm3.attention.head_count", TestKvVal::U32(n_head as u32)),
            (
                "lfm3.attention.head_count_kv",
                TestKvVal::U32Arr(vec![0, n_head_kv as u32, n_head_kv as u32]),
            ),
            (
                "lfm3.attention.sliding_window_pattern",
                TestKvVal::BoolArr(vec![false, true, false]),
            ),
            (
                "lfm3.attention.sliding_window",
                TestKvVal::U32(swa_window as u32),
            ),
            ("lfm3.attention.key_length", TestKvVal::U32(head_dim as u32)),
            (
                "lfm3.attention.value_length",
                TestKvVal::U32(head_dim as u32),
            ),
            ("lfm3.rope.dimension_count", TestKvVal::U32(rope_dim as u32)),
            ("lfm3.rope.freq_base", TestKvVal::F32(1_000_000.0)),
            ("lfm3.rope.freq_base_swa", TestKvVal::F32(10_000.0)),
            ("lfm3.shortconv.l_cache", TestKvVal::U32(l_cache as u32)),
            (
                "lfm3.attention.layer_norm_rms_epsilon",
                TestKvVal::F32(1e-5),
            ),
            ("tokenizer.ggml.model", TestKvVal::Str("gpt2".to_string())),
            ("tokenizer.ggml.pre", TestKvVal::Str("lfm2".to_string())),
            ("tokenizer.ggml.tokens", TestKvVal::StrArr(tokens)),
            ("tokenizer.ggml.token_type", TestKvVal::I32Arr(token_types)),
            ("tokenizer.ggml.merges", TestKvVal::StrArr(Vec::new())),
            ("tokenizer.ggml.bos_token_id", TestKvVal::U32(special_base)),
            (
                "tokenizer.ggml.eos_token_id",
                TestKvVal::U32(special_base + 3),
            ),
            ("tokenizer.ggml.add_bos_token", TestKvVal::Bool(false)),
        ];

        let mut tensors = Vec::new();
        fn push_f32(tensors: &mut Vec<TestTensor>, name: String, dims: Vec<u64>, vals: &[f32]) {
            tensors.push(TestTensor {
                name,
                dims,
                qtype: GgmlType::F32,
                bytes: encode_f32_slice(vals),
            });
        }

        push_f32(
            &mut tensors,
            "token_embd.weight".to_string(),
            vec![n_embd as u64, vocab_size as u64],
            &deterministic_weights(n_embd * vocab_size, 11, 0.22),
        );
        push_f32(
            &mut tensors,
            "output_norm.weight".to_string(),
            vec![n_embd as u64],
            &vec![1.0f32; n_embd],
        );
        let half_rope = rope_dim / 2;
        let rope_factors: Vec<f32> = (0..half_rope)
            .map(|i| if i < half_rope / 2 { 1.0 } else { 1e30 })
            .collect();
        push_f32(
            &mut tensors,
            "rope_freqs.weight".to_string(),
            vec![half_rope as u64],
            &rope_factors,
        );

        for l in 0..3usize {
            let seed = (l + 1) * 29;
            push_f32(
                &mut tensors,
                format!("blk.{l}.attn_norm.weight"),
                vec![n_embd as u64],
                &vec![0.92f32; n_embd],
            );
            push_f32(
                &mut tensors,
                format!("blk.{l}.ffn_norm.weight"),
                vec![n_embd as u64],
                &vec![0.96f32; n_embd],
            );
            if include_post_norms {
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.post_attention_norm.weight"),
                    vec![n_embd as u64],
                    &vec![0.88f32; n_embd],
                );
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.post_ffw_norm.weight"),
                    vec![n_embd as u64],
                    &vec![0.88f32; n_embd],
                );
            }
            push_f32(
                &mut tensors,
                format!("blk.{l}.ffn_gate.weight"),
                vec![n_embd as u64, n_ff as u64],
                &deterministic_weights(n_embd * n_ff, seed + 1, 0.12),
            );
            push_f32(
                &mut tensors,
                format!("blk.{l}.ffn_up.weight"),
                vec![n_embd as u64, n_ff as u64],
                &deterministic_weights(n_embd * n_ff, seed + 2, 0.12),
            );
            push_f32(
                &mut tensors,
                format!("blk.{l}.ffn_down.weight"),
                vec![n_ff as u64, n_embd as u64],
                &deterministic_weights(n_ff * n_embd, seed + 3, 0.12),
            );

            if l == 0 {
                push_f32(
                    &mut tensors,
                    "blk.0.shortconv.in_proj.weight".to_string(),
                    vec![n_embd as u64, (3 * n_embd) as u64],
                    &deterministic_weights(n_embd * 3 * n_embd, seed + 4, 0.16),
                );
                push_f32(
                    &mut tensors,
                    "blk.0.shortconv.conv.weight".to_string(),
                    vec![l_cache as u64, n_embd as u64],
                    &deterministic_weights(l_cache * n_embd, seed + 5, 0.25),
                );
                push_f32(
                    &mut tensors,
                    "blk.0.shortconv.out_proj.weight".to_string(),
                    vec![n_embd as u64, n_embd as u64],
                    &deterministic_weights(n_embd * n_embd, seed + 6, 0.16),
                );
            } else {
                let q_dim = n_head * head_dim;
                let kv_dim = n_head_kv * head_dim;
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.attn_q.weight"),
                    vec![n_embd as u64, q_dim as u64],
                    &deterministic_weights(n_embd * q_dim, seed + 4, 0.16),
                );
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.attn_k.weight"),
                    vec![n_embd as u64, kv_dim as u64],
                    &deterministic_weights(n_embd * kv_dim, seed + 5, 0.16),
                );
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.attn_v.weight"),
                    vec![n_embd as u64, kv_dim as u64],
                    &deterministic_weights(n_embd * kv_dim, seed + 6, 0.16),
                );
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.attn_q_norm.weight"),
                    vec![head_dim as u64],
                    &vec![1.05f32; head_dim],
                );
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.attn_k_norm.weight"),
                    vec![head_dim as u64],
                    &vec![0.95f32; head_dim],
                );
                tensors.push(TestTensor {
                    name: format!("blk.{l}.attn_gate.weight"),
                    dims: vec![n_embd as u64, n_head as u64],
                    qtype: GgmlType::Bf16,
                    bytes: encode_bf16_slice(&deterministic_weights(
                        n_embd * n_head,
                        seed + 7,
                        0.25,
                    )),
                });
                push_f32(
                    &mut tensors,
                    format!("blk.{l}.attn_output.weight"),
                    vec![q_dim as u64, n_embd as u64],
                    &deterministic_weights(q_dim * n_embd, seed + 8, 0.16),
                );
            }
        }

        let bytes = build_gguf_bytes(&kvs, &tensors);
        GgufModelFile::from_bytes(bytes).expect("parse custom micro-LFM3 GGUF")
    }

    fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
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
        dot / (na.sqrt() * nb.sqrt())
    }

    fn argmax_f32(vals: &[f32]) -> usize {
        vals.iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .map_or(0, |(idx, _)| idx)
    }

    #[test]
    fn lfm3_single_cb_flag_parsing_and_precision_mapping() {
        assert!(parse_lfm3_single_cb_flag("1"));
        assert!(parse_lfm3_single_cb_flag("true"));
        assert!(parse_lfm3_single_cb_flag("YES"));
        assert!(!parse_lfm3_single_cb_flag("0"));
        assert!(!parse_lfm3_single_cb_flag("false"));
        assert!(!parse_lfm3_single_cb_flag("OFF"));
        assert!(!parse_lfm3_single_cb_flag(" no "));

        assert_eq!(
            Lfm3MetalKvPrecision::resolve(Some(KvPrecision::F16), KvPrecision::F16)
                .map(Lfm3MetalKvPrecision::as_kv_precision),
            Some(KvPrecision::F16)
        );
        assert_eq!(
            Lfm3MetalKvPrecision::resolve(Some(KvPrecision::F32), KvPrecision::F32)
                .map(Lfm3MetalKvPrecision::as_kv_precision),
            Some(KvPrecision::F16)
        );
        assert_eq!(
            Lfm3MetalKvPrecision::resolve(Some(KvPrecision::RotatedQ4_0), KvPrecision::RotatedQ4_0)
                .map(Lfm3MetalKvPrecision::as_kv_precision),
            Some(KvPrecision::RotatedQ4_0)
        );
        assert_eq!(
            Lfm3MetalKvPrecision::resolve(
                Some(KvPrecision::TurboQuantK3V2),
                KvPrecision::TurboQuantK3V2
            )
            .map(Lfm3MetalKvPrecision::as_kv_precision),
            Some(KvPrecision::TurboQuantK3V2)
        );
        assert_eq!(
            Lfm3MetalKvPrecision::resolve(None, KvPrecision::TurboQuantK3V2)
                .map(Lfm3MetalKvPrecision::as_kv_precision),
            Some(KvPrecision::TurboQuantK3V2)
        );
        assert_eq!(
            Lfm3MetalKvPrecision::resolve(Some(KvPrecision::Q8_0), KvPrecision::Q8_0),
            None
        );
        assert_eq!(
            Lfm3MetalKvPrecision::resolve(None, KvPrecision::Q8_0)
                .map(Lfm3MetalKvPrecision::as_kv_precision),
            Some(KvPrecision::F16)
        );
        assert_eq!(
            Lfm3MetalKvPrecision::resolve(None, KvPrecision::RotatedQ4_0)
                .map(Lfm3MetalKvPrecision::as_kv_precision),
            Some(KvPrecision::RotatedQ4_0)
        );
        for prec in [
            KvPrecision::GsqQ4_0,
            KvPrecision::RotatedQ4K2V,
            KvPrecision::RotatedQ2_0,
        ] {
            assert_eq!(
                Lfm3MetalKvPrecision::resolve(Some(prec), prec)
                    .map(Lfm3MetalKvPrecision::as_kv_precision),
                Some(prec)
            );
            assert_eq!(
                Lfm3MetalKvPrecision::resolve(None, prec)
                    .map(Lfm3MetalKvPrecision::as_kv_precision),
                Some(prec)
            );
        }

        // Verify micro-LFM3 (head_dim=8):
        // 1. CPU F16 vs Metal single-CB F16 match token-for-token.
        // 2. Auto precision (`None`) activates single-CB Metal by default on Metal.
        // 3. Explicit `Some(KvPrecision::Q8_0)` stays honestly on `Q8_0`.
        if MetalComputeBackend::is_available() {
            let raw = build_micro_lfm3_gguf(true, true).raw_bytes().to_vec();
            let prompt = "<|startoftext|><|im_start|>user\nabc<|im_end|>\n<|im_start|>assistant\n";
            let mut cpu_f16 = NativeLfm3Engine::from_gguf_with_kv_and_device_and_single_cb(
                GgufModelFile::from_bytes(raw.clone()).unwrap(),
                32,
                Some(KvPrecision::F16),
                "cpu-f16".to_string(),
                ComputeDevicePreference::Cpu,
                DEFAULT_METAL_MIN_BATCH_OPS,
                false,
            )
            .unwrap();
            let mut metal_f16 = NativeLfm3Engine::from_gguf_with_kv_and_device_and_single_cb(
                GgufModelFile::from_bytes(raw.clone()).unwrap(),
                32,
                Some(KvPrecision::F16),
                "metal-f16".to_string(),
                ComputeDevicePreference::Metal,
                0,
                true,
            )
            .unwrap();
            assert!(metal_f16.uses_metal_single_cb());
            assert_eq!(metal_f16.kv_stats().precision, KvPrecision::F16);

            let metal_auto = NativeLfm3Engine::from_gguf_with_kv_and_device_and_single_cb(
                GgufModelFile::from_bytes(raw.clone()).unwrap(),
                32,
                None,
                "metal-auto".to_string(),
                ComputeDevicePreference::Metal,
                0,
                true,
            )
            .unwrap();
            assert!(
                metal_auto.uses_metal_single_cb(),
                "auto KV precision (`None`) must activate Metal single-CB by default"
            );
            assert!(matches!(
                metal_auto.kv_stats().precision,
                KvPrecision::F16 | KvPrecision::RotatedQ4_0 | KvPrecision::TurboQuantK3V2
            ));

            let metal_q8 = NativeLfm3Engine::from_gguf_with_kv_and_device_and_single_cb(
                GgufModelFile::from_bytes(raw).unwrap(),
                32,
                Some(KvPrecision::Q8_0),
                "metal-q8".to_string(),
                ComputeDevicePreference::Metal,
                0,
                true,
            )
            .unwrap();
            assert!(!metal_q8.uses_metal_single_cb());
            assert_eq!(metal_q8.kv_stats().precision, KvPrecision::Q8_0);

            let r_cpu = NativeCausalModel::generate_streaming(
                &mut cpu_f16,
                prompt,
                8,
                0.0,
                40,
                0.95,
                42,
                &mut |_| true,
            )
            .unwrap();
            let r_metal = NativeCausalModel::generate_streaming(
                &mut metal_f16,
                prompt,
                8,
                0.0,
                40,
                0.95,
                42,
                &mut |_| true,
            )
            .unwrap();
            assert_eq!(r_metal.token_ids, r_cpu.token_ids);
        }
    }

    #[test]
    fn lfm3_metal_single_cb_f16_and_q4_rot_parity_swa_wrap_prefix_reuse_and_kv_compression() {
        if !MetalComputeBackend::is_available() {
            return;
        }

        // Realistic head_dim=64 (exact multiple of 32 -> zero RotatedQ4_0 padding,
        // exact 256/72 = 3.5556x GPU KV compression ratio), partial RoPE=48 +
        // rope_freqs 1e30 tail, mixed ShortConv (L0) + SWA (L1, window=6) + Full (L2).
        for include_post_norms in [true, false] {
            let gguf_bytes =
                build_micro_lfm3_gguf_custom(128, 256, 4, 2, 64, 48, 5, 6, include_post_norms)
                    .raw_bytes()
                    .to_vec();

            // Verify SELFWARE_LFM3_METAL_SINGLE_CB=0 disables single-CB honestly.
            let disabled_engine = NativeLfm3Engine::from_gguf_with_kv_and_device_and_single_cb(
                GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
                128,
                Some(KvPrecision::F16),
                "lfm3-single-cb-off".to_string(),
                ComputeDevicePreference::Metal,
                0,
                false,
            )
            .unwrap();
            assert!(!disabled_engine.uses_metal_single_cb());
            assert_eq!(
                disabled_engine.compute_backend(),
                ComputeBackendKind::AppleMetal
            );

            // Reference CPU SIMD engine (F16 and RotatedQ4_0).
            let mut cpu_f16 = NativeLfm3Engine::from_gguf_with_kv_and_device_and_single_cb(
                GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
                128,
                Some(KvPrecision::F16),
                "lfm3-cpu-f16".to_string(),
                ComputeDevicePreference::Cpu,
                DEFAULT_METAL_MIN_BATCH_OPS,
                false,
            )
            .unwrap();
            assert!(!cpu_f16.uses_metal_single_cb());

            let mut cpu_q4 = NativeLfm3Engine::from_gguf_with_kv_and_device_and_single_cb(
                GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
                128,
                Some(KvPrecision::RotatedQ4_0),
                "lfm3-cpu-q4".to_string(),
                ComputeDevicePreference::Cpu,
                DEFAULT_METAL_MIN_BATCH_OPS,
                false,
            )
            .unwrap();

            // Single-CB Metal F16 and RotatedQ4_0 engines.
            let mut metal_f16 = NativeLfm3Engine::from_gguf_with_kv_and_device_and_single_cb(
                GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
                128,
                Some(KvPrecision::F16),
                "lfm3-metal-f16".to_string(),
                ComputeDevicePreference::Metal,
                0,
                true,
            )
            .unwrap();
            assert!(
                metal_f16.uses_metal_single_cb(),
                "Metal single-CB must activate for F16 LFM3"
            );
            assert_eq!(metal_f16.kv_stats().precision, KvPrecision::F16);
            // Before any forward step, GPU attention KV buffers stay lazily unallocated;
            // only ShortConv ring state (4 * 128 * 4 = 2048 B) is allocated.
            assert_eq!(metal_f16.kv_stats().recurrent_state_bytes, 4 * 128 * 4);
            assert_eq!(metal_f16.kv_stats().allocated_bytes, 4 * 128 * 4);
            assert_eq!(metal_f16.kv_stats().pages_allocated, 0);

            let mut metal_q4 = NativeLfm3Engine::from_gguf_with_kv_and_device_and_single_cb(
                GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
                128,
                Some(KvPrecision::RotatedQ4_0),
                "lfm3-metal-q4".to_string(),
                ComputeDevicePreference::Metal,
                0,
                true,
            )
            .unwrap();
            assert!(
                metal_q4.uses_metal_single_cb(),
                "Metal single-CB must activate for RotatedQ4_0 LFM3"
            );
            assert_eq!(metal_q4.kv_stats().precision, KvPrecision::RotatedQ4_0);

            let mut cpu_tq = NativeLfm3Engine::from_gguf_with_kv_and_device_and_single_cb(
                GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
                128,
                Some(KvPrecision::TurboQuantK3V2),
                "lfm3-cpu-tq".to_string(),
                ComputeDevicePreference::Cpu,
                DEFAULT_METAL_MIN_BATCH_OPS,
                false,
            )
            .unwrap();
            let mut metal_tq = NativeLfm3Engine::from_gguf_with_kv_and_device_and_single_cb(
                GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
                128,
                Some(KvPrecision::TurboQuantK3V2),
                "lfm3-metal-tq".to_string(),
                ComputeDevicePreference::Metal,
                0,
                true,
            )
            .unwrap();
            assert!(
                metal_tq.uses_metal_single_cb(),
                "Metal single-CB must activate for TurboQuantK3V2 LFM3"
            );
            assert_eq!(metal_tq.kv_stats().precision, KvPrecision::TurboQuantK3V2);

            // 1. Prompt spanning > 16 tokens (multi-chunk prefill + multiple SWA wrap-arounds
            //    with sliding_window=6) + 8 autoregressive decode steps.
            let prompt = "<|startoftext|><|im_start|>system\nVerify LFM3 single-CB Metal GPU.<|im_end|>\n<|im_start|>user\nTest ShortConv + SWA wrap + FullAttn!<|im_end|>\n<|im_start|>assistant\n";
            let prompt_tokens = cpu_f16.tokenizer().encode(prompt);
            assert!(
                prompt_tokens.len() > METAL_PREFILL_BATCH_SIZE && prompt_tokens.len() > 24,
                "prompt ({}) must exceed METAL_PREFILL_BATCH_SIZE and wrap SWA=6 many times",
                prompt_tokens.len()
            );

            cpu_f16.prefill_tokens(&prompt_tokens, 0, true).unwrap();
            cpu_q4.prefill_tokens(&prompt_tokens, 0, true).unwrap();
            cpu_tq.prefill_tokens(&prompt_tokens, 0, true).unwrap();
            metal_f16.prefill_tokens(&prompt_tokens, 0, true).unwrap();
            metal_q4.prefill_tokens(&prompt_tokens, 0, true).unwrap();
            metal_tq.prefill_tokens(&prompt_tokens, 0, true).unwrap();

            // Verify Single-CB Metal F16 vs CPU F16 logit parity (cosine > 0.9999, exact argmax).
            let cos_f16 = cosine_similarity(&cpu_f16.scratch.logits, &metal_f16.scratch.logits);
            assert!(
                cos_f16 > 0.9999,
                "Single-CB Metal F16 vs CPU F16 cosine={cos_f16:.6} (post_norms={include_post_norms})"
            );
            assert_eq!(
                argmax_f32(&metal_f16.scratch.logits),
                argmax_f32(&cpu_f16.scratch.logits),
                "Single-CB Metal F16 greedy argmax diverged from CPU F16"
            );

            // Verify Single-CB Metal RotatedQ4_0 vs CPU RotatedQ4_0 AND CPU F16 (cosine > 0.999, exact argmax).
            let cos_q4_vs_cpu_q4 =
                cosine_similarity(&cpu_q4.scratch.logits, &metal_q4.scratch.logits);
            let cos_q4_vs_cpu_f16 =
                cosine_similarity(&cpu_f16.scratch.logits, &metal_q4.scratch.logits);
            assert!(
                cos_q4_vs_cpu_q4 > 0.999,
                "Single-CB Metal RotatedQ4_0 vs CPU RotatedQ4_0 cosine={cos_q4_vs_cpu_q4:.6}"
            );
            assert!(
                cos_q4_vs_cpu_f16 > 0.999,
                "Single-CB Metal RotatedQ4_0 vs CPU F16 cosine={cos_q4_vs_cpu_f16:.6}"
            );
            assert_eq!(
                argmax_f32(&metal_q4.scratch.logits),
                argmax_f32(&cpu_q4.scratch.logits),
                "Single-CB Metal RotatedQ4_0 greedy argmax diverged from CPU RotatedQ4_0"
            );

            // Verify SWA wrap-around telemetry & ~3.56x GPU KV compression for RotatedQ4_0 vs F16!
            let f16_stats = metal_f16.kv_stats();
            let q4_stats = metal_q4.kv_stats();
            assert_eq!(f16_stats.seq_len, prompt_tokens.len());
            assert_eq!(q4_stats.seq_len, prompt_tokens.len());
            assert!(
                f16_stats.swa_saved_bytes > 0 && q4_stats.swa_saved_bytes > 0,
                "SWA wrap-around must report positive swa_saved_bytes on GPU"
            );
            let f16_kv_only = f16_stats.allocated_bytes - f16_stats.recurrent_state_bytes;
            let q4_kv_only = q4_stats.allocated_bytes - q4_stats.recurrent_state_bytes;
            let kv_ratio = (f16_kv_only as f64) / (q4_kv_only as f64);
            assert!(
                (kv_ratio - (128.0 / 36.0)).abs() < 0.02,
                "RotatedQ4_0 GPU KV must be ~3.56x smaller than F16: got {kv_ratio:.4}x (f16={f16_kv_only} B, q4={q4_kv_only} B)"
            );
            // Total allocated_bytes (KV + ShortConv) must also be dramatically smaller (~3.2x+).
            let total_ratio =
                (f16_stats.allocated_bytes as f64) / (q4_stats.allocated_bytes as f64);
            assert!(
                total_ratio > 3.0,
                "RotatedQ4_0 total allocated_bytes ratio vs F16={total_ratio:.4}x"
            );

            // Verify Single-CB Metal TurboQuantK3V2 vs CPU TurboQuantK3V2 parity AND exact 5.57x GPU KV compression!
            let cos_tq_vs_cpu_tq =
                cosine_similarity(&cpu_tq.scratch.logits, &metal_tq.scratch.logits);
            assert!(
                cos_tq_vs_cpu_tq > 0.995,
                "Single-CB Metal TurboQuantK3V2 vs CPU TurboQuantK3V2 cosine={cos_tq_vs_cpu_tq:.6}"
            );
            assert_eq!(
                argmax_f32(&metal_tq.scratch.logits),
                argmax_f32(&cpu_tq.scratch.logits),
                "Single-CB Metal TurboQuantK3V2 greedy argmax diverged from CPU TurboQuantK3V2"
            );
            let tq_stats = metal_tq.kv_stats();
            let tq_kv_only = tq_stats.allocated_bytes - tq_stats.recurrent_state_bytes;
            let tq_ratio = (f16_kv_only as f64) / (tq_kv_only as f64);
            assert!(
                (tq_ratio - (256.0 / 46.0)).abs() < 0.02,
                "TurboQuantK3V2 GPU KV must be ~5.57x smaller than F16: got {tq_ratio:.4}x (f16={f16_kv_only} B, tq={tq_kv_only} B)"
            );

            // 2. Step 8 autoregressive decode tokens across SWA wrap-around and verify exact greedy match.
            for step in 0..8usize {
                let pos = prompt_tokens.len() + step;
                let tok = argmax_f32(&cpu_f16.scratch.logits) as u32;
                assert_eq!(argmax_f32(&metal_f16.scratch.logits) as u32, tok);
                cpu_f16.forward_step(tok, pos, true).unwrap();
                metal_f16.forward_step(tok, pos, true).unwrap();
                let step_cos =
                    cosine_similarity(&cpu_f16.scratch.logits, &metal_f16.scratch.logits);
                assert!(
                    step_cos > 0.9999,
                    "Single-CB decode step {step} (pos={pos}) cosine={step_cos:.6}"
                );

                let tok_q4 = argmax_f32(&cpu_q4.scratch.logits) as u32;
                assert_eq!(argmax_f32(&metal_q4.scratch.logits) as u32, tok_q4);
                cpu_q4.forward_step(tok_q4, pos, true).unwrap();
                metal_q4.forward_step(tok_q4, pos, true).unwrap();
                let step_cos_q4 =
                    cosine_similarity(&cpu_q4.scratch.logits, &metal_q4.scratch.logits);
                assert!(
                    step_cos_q4 > 0.999,
                    "Single-CB RotatedQ4_0 decode step {step} (pos={pos}) cosine={step_cos_q4:.6}"
                );
            }

            // 3. Verify reset_kv reclaims GPU KV buffers back to ShortConv-only bytes and zeroes ring state.
            metal_f16.reset_kv();
            let after_reset = metal_f16.kv_stats();
            assert_eq!(after_reset.seq_len, 0);
            assert_eq!(after_reset.pages_allocated, 0);
            assert_eq!(
                after_reset.allocated_bytes,
                after_reset.recurrent_state_bytes
            );
            if let Some(md) = &metal_f16.metal_single_cb {
                if let Lfm3MetalLayerState::ShortConv(sc) = &md.layers[0] {
                    assert_eq!(sc.cursor, 0);
                    assert!(
                        sc.conv_state
                            .as_slice::<f32>()
                            .unwrap()
                            .iter()
                            .all(|&v| v == 0.0),
                        "GPU ShortConv ring buffer must be zeroed by reset_kv"
                    );
                }
            }

            // 4. Multi-turn prefix reuse on Single-CB Metal (both F16 AND RotatedQ4_0):
            //    verify checkpoint restore across ShortConv + SWA wrap-around matches
            //    cold prefill BIT-FOR-BIT!
            for precision in [KvPrecision::F16, KvPrecision::RotatedQ4_0] {
                let mut warm = NativeLfm3Engine::from_gguf_with_kv_and_device_and_single_cb(
                    GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
                    256,
                    Some(precision),
                    format!("lfm3-metal-warm-{precision}"),
                    ComputeDevicePreference::Metal,
                    0,
                    true,
                )
                .unwrap();
                let mut cold = NativeLfm3Engine::from_gguf_with_kv_and_device_and_single_cb(
                    GgufModelFile::from_bytes(gguf_bytes.clone()).unwrap(),
                    256,
                    Some(precision),
                    format!("lfm3-metal-cold-{precision}"),
                    ComputeDevicePreference::Metal,
                    0,
                    true,
                )
                .unwrap();
                assert!(warm.uses_metal_single_cb());
                assert_eq!(warm.kv_stats().precision, precision);

                let sys = NativeChatMessage::new("system", "You are an exact LFM3 GPU assistant.");
                let turn1 = warm.format_chat_prompt(
                    &[
                        sys.clone(),
                        NativeChatMessage::new("user", "First turn message past SWA window."),
                    ],
                    None,
                );
                let turn1_len = warm.tokenizer().encode(&turn1).len();
                let (r1, hit1) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                    &mut warm,
                    &turn1,
                    6,
                    0.0,
                    40,
                    0.95,
                    42,
                    &mut |_| true,
                )
                .unwrap();
                assert_eq!(hit1, 0);
                assert!(warm.kv_stats().seq_len > turn1_len);
                assert!(warm.kv_stats().swa_saved_bytes > 0);
                assert_eq!(warm.cached_prefix_len(), warm.kv_stats().seq_len);

                // Turn 2A: branch from shared system prompt checkpoint (rolls back ShortConv + SWA rings).
                let turn2a = warm.format_chat_prompt(
                    &[
                        sys.clone(),
                        NativeChatMessage::new("user", "Second turn sharing only system prompt."),
                    ],
                    None,
                );
                let (warm_2a, hit_2a) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                    &mut warm,
                    &turn2a,
                    6,
                    0.0,
                    40,
                    0.95,
                    42,
                    &mut |_| true,
                )
                .unwrap();
                assert!(
                    hit_2a > 0,
                    "Metal single-CB ({precision}) Turn 2A must hit system checkpoint"
                );
                let cold_2a = NativeCausalModel::generate_streaming(
                    &mut cold,
                    &turn2a,
                    6,
                    0.0,
                    40,
                    0.95,
                    42,
                    &mut |_| true,
                )
                .unwrap();
                assert_eq!(
                    warm_2a.token_ids, cold_2a.token_ids,
                    "Metal single-CB ({precision}) Turn 2A warm vs cold tokens diverged"
                );
                assert_eq!(warm_2a.text, cold_2a.text);
                // Verify bit-for-bit identical final logits after system-checkpoint restore
                // (cold prefill also splits at the identical system boundary!).
                assert_eq!(
                    warm.scratch.logits, cold.scratch.logits,
                    "Metal single-CB ({precision}) Turn 2A warm vs cold logits must match bit-for-bit"
                );

                // Turn 2B: exact continuation extending Turn 1's conversation history.
                warm.reset_kv();
                let _ = NativeCausalModel::generate_streaming_with_prefix_reuse(
                    &mut warm,
                    &turn1,
                    6,
                    0.0,
                    40,
                    0.95,
                    42,
                    &mut |_| true,
                )
                .unwrap();
                let turn2b = warm.format_chat_prompt(
                    &[
                        sys,
                        NativeChatMessage::new("user", "First turn message past SWA window."),
                        NativeChatMessage::new("assistant", r1.text),
                        NativeChatMessage::new("user", "Follow up after assistant reply."),
                    ],
                    None,
                );
                let (warm_2b, hit_2b) = NativeCausalModel::generate_streaming_with_prefix_reuse(
                    &mut warm,
                    &turn2b,
                    6,
                    0.0,
                    40,
                    0.95,
                    42,
                    &mut |_| true,
                )
                .unwrap();
                assert!(hit_2b >= turn1_len);
                let cold_2b = NativeCausalModel::generate_streaming(
                    &mut cold,
                    &turn2b,
                    6,
                    0.0,
                    40,
                    0.95,
                    42,
                    &mut |_| true,
                )
                .unwrap();
                assert_eq!(
                    warm_2b.token_ids, cold_2b.token_ids,
                    "Metal single-CB ({precision}) Turn 2B continuation diverged from cold"
                );
                assert_eq!(warm_2b.text, cold_2b.text);
            }
        }
    }

    #[test]
    fn lfm3_rope_cache_custom_freq_bits_and_stochastic_sampling_parity() {
        let bytes = build_micro_lfm3_gguf(true, true).raw_bytes().to_vec();
        let mut warm = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(bytes.clone()).unwrap(),
            64,
            Some(KvPrecision::F32),
            "lfm3-warm".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .unwrap();
        let mut cold = NativeLfm3Engine::from_gguf_with_kv_and_device(
            GgufModelFile::from_bytes(bytes).unwrap(),
            64,
            Some(KvPrecision::F32),
            "lfm3-cold".to_string(),
            ComputeDevicePreference::Cpu,
            DEFAULT_METAL_MIN_BATCH_OPS,
        )
        .unwrap();

        let sys = NativeChatMessage::new("system", "You are concise.");
        let turn1 =
            warm.format_chat_prompt(&[sys.clone(), NativeChatMessage::new("user", "hi")], None);
        let turn2 =
            warm.format_chat_prompt(&[sys, NativeChatMessage::new("user", "hello again")], None);

        let (r1, _) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm,
            &turn1,
            5,
            0.75,
            8,
            0.92,
            123,
            &mut |_| true,
        )
        .unwrap();
        assert!(r1.prompt_tokens > 0);
        let cap = warm.scratch.sampling.candidates.capacity();
        assert!(cap >= warm.config().vocab_size);

        let (warm_r2, reused) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm,
            &turn2,
            5,
            0.75,
            8,
            0.92,
            123,
            &mut |_| true,
        )
        .unwrap();
        assert!(reused > 0);
        assert_eq!(warm.scratch.sampling.candidates.capacity(), cap);
        let cold_r2 = NativeCausalModel::generate_streaming(
            &mut cold,
            &turn2,
            5,
            0.75,
            8,
            0.92,
            123,
            &mut |_| true,
        )
        .unwrap();
        assert_eq!(warm_r2.token_ids, cold_r2.token_ids);

        // Verify SWA, full, and custom per-layer RoPE caches match inline sin_cos() bits.
        for pos in 0..8usize {
            let pos_f = pos as f64;
            if let Some((cos, sin)) = warm.rope_cache_swa.get(pos) {
                for (i, &inv_f) in warm.inv_freq_swa.iter().enumerate() {
                    let (s, c) = (pos_f * inv_f).sin_cos();
                    assert_eq!(cos[i].to_bits(), (c as f32).to_bits());
                    assert_eq!(sin[i].to_bits(), (s as f32).to_bits());
                }
            }
            if let Some((cos, sin)) = warm.rope_cache_full.get(pos) {
                for (i, &inv_f) in warm.inv_freq_full.iter().enumerate() {
                    let (s, c) = (pos_f * inv_f).sin_cos();
                    assert_eq!(cos[i].to_bits(), (c as f32).to_bits());
                    assert_eq!(sin[i].to_bits(), (s as f32).to_bits());
                }
            }
        }
    }

    #[test]
    fn matvec_pool_multi_matrix_pair_and_triple_exact_match() {
        use super::super::quant_kernels::f32_to_f16;

        let isa = detect_cpu_isa();
        let in_cols = 512usize;
        let mut rng = SplitMix64::new(0x1F30_CAFE_0001);
        let x: Vec<f32> = (0..in_cols).map(|_| rng.next_f32() * 2.0 - 1.0).collect();
        let act_q8 = Q8_0Activation::quantize(&x).unwrap();

        let make_mat =
            |rng: &mut SplitMix64, qtype: GgmlType, rows: usize, buf: &mut Vec<u8>| -> MatrixRef {
                let row_bytes = row_byte_size(qtype, in_cols).unwrap();
                let start = buf.len();
                let total = rows * row_bytes;
                buf.resize(start + total, 0);
                for byte in &mut buf[start..start + total] {
                    *byte = (rng.next_u64() & 0xff) as u8;
                }
                // Write finite f16 scales at each block header so outputs are finite.
                let (qk, bsz, f16_offs): (usize, usize, &[usize]) = match qtype {
                    GgmlType::Q8_0 => (32, 34, &[0]),
                    GgmlType::Iq4Xs => (256, 136, &[0]),
                    GgmlType::Q6K => (256, 210, &[208]),
                    _ => unreachable!(),
                };
                let blocks = rows * (in_cols / qk);
                for b in 0..blocks {
                    for &off in f16_offs {
                        let s = f32_to_f16((rng.next_f32() - 0.5) * 0.5).to_le_bytes();
                        buf[start + b * bsz + off] = s[0];
                        buf[start + b * bsz + off + 1] = s[1];
                    }
                }
                MatrixRef {
                    range: start..start + total,
                    qtype,
                    in_cols,
                    out_rows: rows,
                    row_bytes,
                }
            };

        // Intentionally mix quantization formats AND non-multiple-of-4 row counts
        // so virtual tiles cross matrix boundaries on unaligned rows!
        let mut raw_file = Vec::new();
        let m_q = make_mat(&mut rng, GgmlType::Iq4Xs, 321, &mut raw_file);
        let m_k = make_mat(&mut rng, GgmlType::Q6K, 131, &mut raw_file);
        let m_v = make_mat(&mut rng, GgmlType::Q8_0, 195, &mut raw_file);

        let mut ref_q = vec![0.0f32; m_q.out_rows];
        let mut ref_k = vec![0.0f32; m_k.out_rows];
        let mut ref_v = vec![0.0f32; m_v.out_rows];
        let pool1 = MatvecPool::new(1);
        pool1
            .matvec_with_act(&raw_file, &m_q, &x, &act_q8, &mut ref_q, isa)
            .unwrap();
        pool1
            .matvec_with_act(&raw_file, &m_k, &x, &act_q8, &mut ref_k, isa)
            .unwrap();
        pool1
            .matvec_with_act(&raw_file, &m_v, &x, &act_q8, &mut ref_v, isa)
            .unwrap();

        let pool4 = MatvecPool::new(4);
        let mut pair_q = vec![0.0f32; m_q.out_rows];
        let mut pair_k = vec![0.0f32; m_k.out_rows];
        pool4
            .matvec_pair_with_act(
                &raw_file,
                &m_q,
                &mut pair_q,
                &m_k,
                &mut pair_k,
                &x,
                &act_q8,
                isa,
            )
            .unwrap();
        assert_eq!(pair_q, ref_q);
        assert_eq!(pair_k, ref_k);

        let mut tri_q = vec![0.0f32; m_q.out_rows];
        let mut tri_k = vec![0.0f32; m_k.out_rows];
        let mut tri_v = vec![0.0f32; m_v.out_rows];
        pool4
            .matvec_triple_with_act(
                &raw_file, &m_q, &mut tri_q, &m_k, &mut tri_k, &m_v, &mut tri_v, &x, &act_q8, isa,
            )
            .unwrap();
        assert_eq!(tri_q, ref_q);
        assert_eq!(tri_k, ref_k);
        assert_eq!(tri_v, ref_v);
    }

    #[test]
    fn matvec_pool_hybrid_spin_park_rapid_dispatch_and_idle_wake_stress() {
        use super::super::quant_kernels::f32_to_f16;

        let isa = detect_cpu_isa();
        let in_cols = 512usize;
        let rows = 512usize;
        let row_bytes = row_byte_size(GgmlType::Q8_0, in_cols).unwrap();
        let mut rng = SplitMix64::new(0x5B1B_9A4B_0042);
        let x: Vec<f32> = (0..in_cols).map(|_| rng.next_f32() * 2.0 - 1.0).collect();
        let act_q8 = Q8_0Activation::quantize(&x).unwrap();
        let mut raw = vec![0u8; rows * row_bytes];
        for byte in &mut raw {
            *byte = (rng.next_u64() & 0xff) as u8;
        }
        for b in 0..(rows * (in_cols / 32)) {
            let s = f32_to_f16((rng.next_f32() - 0.5) * 0.25).to_le_bytes();
            raw[b * 34] = s[0];
            raw[b * 34 + 1] = s[1];
        }
        let mat = MatrixRef {
            range: 0..raw.len(),
            qtype: GgmlType::Q8_0,
            in_cols,
            out_rows: rows,
            row_bytes,
        };

        let mut expected = vec![0.0f32; rows];
        matvec_rows_q8_0(mat.qtype, &raw, row_bytes, &x, &act_q8, &mut expected, isa).unwrap();

        let pool = Arc::new(MatvecPool::new(4));
        let mut out = vec![0.0f32; rows];
        // Burst 1: 150 rapid back-to-back dispatches (hot spin path, zero FUTEX_WAKE).
        for _ in 0..150 {
            pool.matvec_with_act(&raw, &mat, &x, &act_q8, &mut out, isa)
                .unwrap();
            assert_eq!(out, expected);
        }
        // Sleep 10 ms so workers exhaust `POOL_SPIN_ITERS` and park on `park_cv`.
        std::thread::sleep(std::time::Duration::from_millis(10));
        // Burst 2: wake parked workers cleanly and run 50 more rapid dispatches.
        for _ in 0..50 {
            pool.matvec_with_act(&raw, &mat, &x, &act_q8, &mut out, isa)
                .unwrap();
            assert_eq!(out, expected);
        }
        // Burst 3: concurrent multi-thread callers sharing `&MatvecPool` (exercises `dispatch_busy` inline fallback).
        let raw_arc = Arc::new(raw);
        let x_arc = Arc::new(x);
        let act_arc = Arc::new(act_q8);
        let exp_arc = Arc::new(expected);
        let mut handles = Vec::new();
        for _ in 0..4 {
            let p = Arc::clone(&pool);
            let r = Arc::clone(&raw_arc);
            let xv = Arc::clone(&x_arc);
            let av = Arc::clone(&act_arc);
            let ev = Arc::clone(&exp_arc);
            let m = mat.clone();
            handles.push(thread::spawn(move || {
                let mut local_out = vec![0.0f32; rows];
                for _ in 0..32 {
                    p.matvec_with_act(&r, &m, &xv, &av, &mut local_out, isa)
                        .unwrap();
                    assert_eq!(local_out, *ev);
                }
            }));
        }
        for h in handles {
            h.join().expect("MatvecPool stress thread panicked");
        }
    }

    #[test]
    fn lfm3_constructors_reject_zero_requested_max_context() {
        let gguf = build_micro_lfm3_gguf(true, true);
        assert!(
            Lfm3Config::from_gguf(&gguf, 0).is_err(),
            "Lfm3Config::from_gguf must reject requested_max_context == 0"
        );
        for kv in [Some(KvPrecision::Q8_0), None] {
            let g = build_micro_lfm3_gguf(true, true);
            assert!(
                NativeLfm3Engine::from_gguf_with_kv(g, 0, kv, "micro-lfm3".to_string()).is_err(),
                "NativeLfm3Engine::from_gguf_with_kv must reject max_context == 0 (kv={kv:?})"
            );
        }
    }

    #[test]
    fn micro_lfm3_looped_latent_detects_registers_and_formats_prompt() {
        let stock_gguf = build_micro_lfm3_gguf(true, true);
        let stock_engine = NativeLfm3Engine::from_gguf_with_kv(
            stock_gguf,
            32,
            Some(KvPrecision::Q8_0),
            "micro-lfm3".to_string(),
        )
        .expect("load stock micro-LFM3");
        assert!(!stock_engine.uses_latent_prefill());
        let stock_prompt =
            stock_engine.format_chat_prompt(&[NativeChatMessage::new("user", "hi")], None);
        assert!(stock_prompt.ends_with("<|im_start|>assistant\n"));

        let looped_gguf = build_micro_lfm3_gguf_with_opts(true, true, None, true);
        let looped_engine = NativeLfm3Engine::from_gguf_with_kv(
            looped_gguf,
            32,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-looped".to_string(),
        )
        .expect("load looped-latent micro-LFM3");
        assert!(looped_engine.uses_latent_prefill());

        let tools = serde_json::json!([
            {
                "type": "function",
                "function": {
                    "name": "file_read",
                    "description": "Read a file",
                    "parameters": {"type": "object"},
                    "defer_loading": false
                }
            },
            {
                "type": "function",
                "function": {
                    "name": "deferred_tool",
                    "description": "Should be excluded while defer_loading is true",
                    "parameters": {"type": "object"},
                    "defer_loading": true
                }
            }
        ]);
        let msgs = vec![
            NativeChatMessage::new("system", "Be exact."),
            NativeChatMessage::new("user", "Read Cargo.toml"),
            NativeChatMessage::new("tool", "ok"),
        ];
        let looped_prompt = looped_engine.format_chat_prompt(&msgs, Some(&tools));
        assert!(
            looped_prompt.starts_with("<|startoftext|><|im_start|>system\nBe exact.\n\n<tools>\n")
        );
        assert!(looped_prompt.contains("\"name\":\"file_read\""));
        assert!(!looped_prompt.contains("deferred_tool"));
        assert!(!looped_prompt.contains("defer_loading"));
        assert!(looped_prompt.contains("<|im_start|>tool\n<tool_response>\nok\n</tool_response>"));
        assert!(looped_prompt.ends_with(
            "<|im_start|>assistant\n<think><|latent_0|><|latent_1|><|latent_2|><|latent_3|><|latent_4|><|latent_5|><|latent_6|><|latent_7|><|latent_8|><|latent_9|><|latent_10|><|latent_11|><|latent_12|><|latent_13|><|latent_14|><|latent_15|></think>"
        ));

        let all_deferred = serde_json::json!([
            {
                "type": "function",
                "function": {
                    "name": "deferred_fn",
                    "description": "Deferred on function",
                    "parameters": {"type": "object"},
                    "defer_loading": true
                }
            },
            {
                "type": "function",
                "defer_loading": true,
                "function": {
                    "name": "deferred_top",
                    "description": "Deferred on tool wrapper",
                    "parameters": {"type": "object"}
                }
            }
        ]);
        let omitted_prompt = looped_engine.format_chat_prompt(&msgs[..2], Some(&all_deferred));
        assert!(!omitted_prompt.contains("<tools>"));
        assert!(!omitted_prompt.contains("deferred_fn"));
        assert!(!omitted_prompt.contains("deferred_top"));
        assert!(omitted_prompt.contains("<|im_start|>system\nBe exact.<|im_end|>\n"));
    }

    #[test]
    fn lfm3_missing_or_zero_context_length_stays_unmeasured() {
        for ctx in [None, Some(0)] {
            let gguf = build_micro_lfm3_gguf_with_opts(true, true, ctx, false);
            let cfg = Lfm3Config::from_gguf(&gguf, 64).expect("parse Lfm3Config");
            assert_eq!(cfg.context_length_train, None);
            assert_eq!(cfg.max_context, 64);

            let engine = NativeLfm3Engine::from_gguf_with_kv_opts(
                gguf,
                64,
                Some(KvPrecision::Q8_0),
                "micro-lfm3-unmeasured".to_string(),
                true,
            )
            .expect("explicit ctx allowed when GGUF context_length unmeasured");
            assert_eq!(engine.config().context_length_train, None);
            assert_eq!(engine.max_context(), 64);
            assert_eq!(NativeCausalModel::measured_max_context(&engine), None);
        }

        let measured_gguf = build_micro_lfm3_gguf_with_opts(true, true, Some(128), false);
        let measured_engine = NativeLfm3Engine::from_gguf_with_kv(
            measured_gguf,
            64,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-measured".to_string(),
        )
        .expect("measured LFM3");
        assert_eq!(measured_engine.config().context_length_train, Some(128));
        assert_eq!(
            NativeCausalModel::measured_max_context(&measured_engine),
            Some(64)
        );
    }

    #[test]
    fn lfm3_supports_native_prefill_cancellation_and_resets_kv_on_mid_prefill_cancel() {
        let gguf = build_micro_lfm3_gguf_with_opts(true, true, Some(256), false);
        let mut engine = NativeLfm3Engine::from_gguf_with_kv(
            gguf,
            256,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-cancel".to_string(),
        )
        .expect("build LFM3 test engine");

        assert!(NativeCausalModel::supports_native_prefill_cancellation(
            &engine
        ));

        // Seed KV cache first so we can verify mid-prefill cancellation calls reset_kv().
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
        let long_prompt = "hello world ".repeat(12);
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
    fn lfm3_cancels_after_first_prefill_batch_and_leaves_kv_consistent() {
        let gguf = build_micro_lfm3_gguf_with_opts(true, true, Some(256), false);
        let mut engine = NativeLfm3Engine::from_gguf_with_kv(
            gguf,
            256,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-batch-cancel".to_string(),
        )
        .expect("build LFM3 test engine");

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

        let long_prompt = format!("hello world {}", "hello world ".repeat(8));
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
        assert!(cancel.load(Ordering::SeqCst));
        assert_eq!(observed_batches.load(Ordering::SeqCst), 1);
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
        let single_cancel = Arc::new(AtomicBool::new(false));
        let single_cancel_hook = Arc::clone(&single_cancel);
        engine.on_prefill_batch_complete = Some(Box::new(move |_batch_idx| {
            single_cancel_hook.store(true, Ordering::SeqCst);
        }));
        let single_err = NativeCausalModel::generate_streaming_cancellable(
            &mut engine,
            "hello world extra",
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
    fn non_finite_logits_step0_and_midstream_return_typed_fault_in_lfm3() {
        let gguf = build_micro_lfm3_gguf_with_opts(true, true, Some(128), false);
        let mut engine = NativeLfm3Engine::from_gguf_with_kv(
            gguf,
            128,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-non-finite".to_string(),
        )
        .expect("build LFM3 test engine");
        engine.gpu = None;

        // 1. Mid-stream step-1 non-finite logits after step 0 emits a finite token.
        let mut inject_step1_nan = |logits: &mut [f32], prev: Option<u32>| {
            if prev.is_some() {
                logits.fill(f32::NAN);
            }
        };
        let mut on_mid = |_piece: &str| true;
        let mid_err = engine
            .generate_streaming_inner_cancellable(
                "hello",
                4,
                0.0,
                1,
                1.0,
                42,
                true,
                &mut on_mid,
                Some(&mut inject_step1_nan),
                None,
            )
            .expect_err("mid-stream non-finite logits must error instead of finish_reason=stop");
        assert!(mid_err.to_string().contains("decode step 1"), "{mid_err}");
        assert!(mid_err
            .downcast_ref::<super::super::gguf_loader::NonFiniteLogitsError>()
            .is_some());
        assert_eq!(engine.cached_prefix_len(), 0);
        assert_eq!(engine.kv_stats().seq_len, 0);

        // 2. Step-0 non-finite logits from all-NaN output_norm.
        engine.output_norm.fill(f32::NAN);
        let mut pieces = Vec::new();
        let mut on_step0 = |p: &str| {
            pieces.push(p.to_string());
            true
        };
        let step0_err = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "hello",
            4,
            0.0,
            1,
            1.0,
            42,
            &mut on_step0,
        )
        .expect_err("step-0 non-finite logits must error instead of empty finish_reason=stop");
        assert!(
            step0_err.to_string().contains("decode step 0"),
            "{step0_err}"
        );
        assert!(step0_err
            .downcast_ref::<super::super::gguf_loader::NonFiniteLogitsError>()
            .is_some());
        assert!(pieces.is_empty());
        assert_eq!(engine.cached_prefix_len(), 0);
        assert_eq!(engine.kv_stats().seq_len, 0);
    }

    #[test]
    fn lfm3_cancellable_logit_mask_prefill_aborts_cleanly_and_max_tokens_zero_skips_decode() {
        let gguf = build_micro_lfm3_gguf_with_opts(true, true, Some(64), false);
        let mut engine = NativeLfm3Engine::from_gguf_with_kv_opts(
            gguf,
            64,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-cancel".to_string(),
            true,
        )
        .expect("load micro LFM3 engine");

        // 1. Pre-cancelled prefill must return NativeInferenceError::Cancelled with zero pieces.
        let mut pieces = Vec::new();
        let err = engine
            .generate_streaming_with_prefix_reuse_logit_mask_and_cancel(
                "hello world",
                4,
                0.0,
                1,
                1.0,
                42,
                &|| true,
                |p| {
                    pieces.push(p.to_string());
                    true
                },
                |_logits, _prev| {},
            )
            .expect_err("cancelled prefill must return error");
        assert!(
            err.downcast_ref::<crate::engine::NativeInferenceError>()
                .is_some_and(|ne| matches!(ne, crate::engine::NativeInferenceError::Cancelled(_))),
            "expected NativeInferenceError::Cancelled, got {err}"
        );
        assert!(pieces.is_empty());

        // 2. max_tokens == 0 completes prefill cleanly with 0 generated tokens & 0 logit-mask calls.
        let mut mask_calls = 0usize;
        let (res0, _reused0) = engine
            .generate_streaming_with_prefix_reuse_logit_mask_and_cancel(
                "hello",
                0,
                0.0,
                1,
                1.0,
                42,
                &|| false,
                |_p| true,
                |_logits, _prev| {
                    mask_calls += 1;
                },
            )
            .expect("max_tokens=0 prefill must succeed");
        assert!(res0.token_ids.is_empty());
        assert_eq!(mask_calls, 0);
        assert!(engine.cached_prefix_len() > 0);
    }

    #[test]
    fn lfm3_prefix_checkpoint_captures_n_minus_one_and_turn_boundaries_for_post_decode_reuse() {
        let gguf_warm = build_micro_lfm3_gguf_with_opts(true, true, Some(128), false);
        let gguf_cold = build_micro_lfm3_gguf_with_opts(true, true, Some(128), false);
        let mut warm = NativeLfm3Engine::from_gguf_with_kv(
            gguf_warm,
            128,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-prefix-n-minus-1".to_string(),
        )
        .expect("build warm LFM3 engine");
        warm.gpu = None;
        let mut cold = NativeLfm3Engine::from_gguf_with_kv(
            gguf_cold,
            128,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-prefix-cold".to_string(),
        )
        .expect("build cold LFM3 engine");
        cold.gpu = None;

        let prompt = "hello world";
        let prompt_len = warm.tokenizer().encode(prompt).len();
        assert!(
            prompt_len >= 4,
            "expected >=4 prompt tokens, got {prompt_len}"
        );

        let mut sink = |_p: &str| true;
        let (r1, reused1) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm, prompt, 3, 0.0, 1, 1.0, 42, &mut sink,
        )
        .expect("first warm run");
        assert_eq!(reused1, 0);
        assert_eq!(r1.token_ids.len(), 3);

        // Second run with the exact same prompt after decode MUST restore the `N - 1`
        // ShortConv + KV checkpoint (reusing `prompt_len - 1 > 0` tokens instead of 0)
        // and produce bit-identical token IDs to a cold engine.
        let (r2, reused2) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut warm, prompt, 3, 0.0, 1, 1.0, 42, &mut sink,
        )
        .expect("second warm replay");
        let cold_r2 =
            NativeCausalModel::generate_streaming(&mut cold, prompt, 3, 0.0, 1, 1.0, 42, &mut sink)
                .expect("cold reference run");
        assert_eq!(
            reused2,
            prompt_len - 1,
            "expected N-1 ({}) reused tokens on post-decode replay, got {reused2}",
            prompt_len - 1
        );
        assert_eq!(r2.token_ids, cold_r2.token_ids);
    }

    #[test]
    fn lfm3_reasoning_budget_force_closes_think_and_preserves_full_visible_token_budget() {
        let gguf = build_micro_lfm3_gguf_with_opts(true, true, Some(128), false);
        let mut engine = NativeLfm3Engine::from_gguf_with_kv(
            gguf,
            128,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-reasoning-budget".to_string(),
        )
        .expect("build micro LFM3 engine");
        engine.gpu = None;

        // Ensure `<think>` and `</think>` exist in the micro tokenizer so force-close can resolve `</think>`.
        let open_think_id = 10u32;
        let close_think_id = 11u32;
        engine.tokenizer.tokens[open_think_id as usize] = "<think>".to_string();
        engine.tokenizer.tokens[close_think_id as usize] = "</think>".to_string();

        // Cap hidden reasoning at 6 tokens while requesting `max_tokens = 4` visible tokens
        // on a prompt that pre-opens `<think>`.
        NativeCausalModel::set_max_reasoning_tokens(&mut engine, Some(6));
        let mut streamed = String::new();
        let mut on_piece = |piece: &str| {
            streamed.push_str(piece);
            true
        };
        let (res, _) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "Find code\n<think>",
            4,
            0.0,
            1,
            1.0,
            42,
            &mut on_piece,
        )
        .expect("generate with bounded reasoning and forced </think> close");

        let telem = NativeCausalModel::take_last_reasoning_telemetry(&mut engine)
            .expect("reasoning telemetry recorded");
        assert!(
            telem.reasoning_budget_forced_close,
            "open <think> reaching max_reasoning_tokens=6 must force-close </think>: {telem:?}"
        );
        assert!(
            res.token_ids.contains(&close_think_id),
            "generated token IDs must include injected </think> token: {:?}",
            res.token_ids
        );
        assert!(
            res.text.contains("</think>"),
            "decoded text must contain closed </think> delimiter: {:?}",
            res.text
        );
        assert_eq!(
            telem.visible_completion_tokens, 4,
            "visible output must still receive its full max_tokens=4 budget after </think>"
        );
        assert_eq!(
            telem.length_stop_budget,
            Some("visible_max_tokens"),
            "length stop after </think> must attribute visible_max_tokens"
        );
        assert_eq!(
            engine.cached_prompt_tokens.len(),
            engine.active_seq_len(),
            "KV/ShortConv cached_prompt_tokens invariant must hold after injected </think>"
        );
        let (visible, reasoning) =
            crate::engine::native_server::separate_reasoning_and_content(&res.text, true);
        assert!(
            !visible.is_empty() && reasoning.is_some(),
            "post-</think> visible content must be non-empty (`{visible:?}`), reasoning=`{reasoning:?}`"
        );
    }

    #[test]
    fn lfm3_early_answer_gate_truncates_duplicate_line_and_preserves_kv_seq_len_invariant() {
        let gguf = build_micro_lfm3_gguf_with_opts(true, true, Some(128), false);
        let mut engine = NativeLfm3Engine::from_gguf_with_kv(
            gguf,
            128,
            Some(KvPrecision::Q8_0),
            "micro-lfm3-early-gate".to_string(),
        )
        .expect("build micro LFM3 engine");
        engine.gpu = None;

        // Probe which token IDs greedy argmax emits on steps 0 and 1 for `"Reply OK"`, then assign
        // `"SELFWARE_BENCH_OK\n"` to non-EOG vocab entries (or those step IDs) so step 0 emits
        // `"SELFWARE_BENCH_OK\n"` and step 1 repeats it identically.
        let eog_set: std::collections::HashSet<u32> =
            engine.tokenizer.eog_ids().iter().copied().collect();
        for (tid, slot) in engine.tokenizer.tokens.iter_mut().enumerate() {
            if !eog_set.contains(&(tid as u32)) && slot != "<think>" && slot != "</think>" {
                *slot = "SELFWARE_BENCH_OK\n".to_string();
            }
        }

        NativeCausalModel::set_max_reasoning_tokens(&mut engine, Some(64));
        let mut streamed = String::new();
        let (res, _) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "Reply OK",
            12,
            0.0,
            1,
            1.0,
            42,
            &mut |piece| {
                streamed.push_str(piece);
                true
            },
        )
        .expect("generate with duplicate-line early termination");

        let telem = NativeCausalModel::take_last_reasoning_telemetry(&mut engine)
            .expect("reasoning telemetry recorded");
        assert_eq!(res.finish_reason, "stop");
        assert_eq!(res.text, "SELFWARE_BENCH_OK");
        assert_eq!(streamed, "SELFWARE_BENCH_OK");
        assert!(telem.early_answer_terminated, "{telem:?}");
        assert_eq!(telem.reasoning_token_budget, Some(64));
        assert_eq!(telem.visible_token_budget, 12);
        assert_eq!(
            engine.cached_prompt_tokens.len(),
            engine.active_seq_len(),
            "KV/ShortConv cached_prompt_tokens invariant must hold after early-answer termination"
        );

        // Subsequent warm-prefix turn must remain 100% aligned without KV rollback panic.
        let (res2, reused2) = NativeCausalModel::generate_streaming_with_prefix_reuse(
            &mut engine,
            "Reply OK again",
            4,
            0.0,
            1,
            1.0,
            42,
            &mut |_| true,
        )
        .expect("subsequent warm turn after early-answer gate");
        assert!(reused2 > 0 || res2.prompt_tokens > 0);
        assert_eq!(engine.cached_prompt_tokens.len(), engine.active_seq_len());
    }
}
