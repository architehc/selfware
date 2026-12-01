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

use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};

use super::gguf_loader::{GgufArray, GgufModelFile, GgufTokenizer, GgufValue};
use super::gguf_preflight::GgmlType;
use super::hardware_probe::probe_hardware;
use super::k_quants::{
    dequantize_row, row_byte_size, uses_q8_0_activation, vec_dot_row_q8_0, Q8_0Activation,
};
use super::kv_cache::{recommend_kv_precision, KvCache, KvCacheStats, KvLayerSpec, KvPrecision};
use super::native_server::{NativeCausalModel, NativeStreamResult};
use super::quant_kernels::{detect_cpu_isa, CpuIsa};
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
    /// Training context window declared in GGUF metadata (`lfm3.context_length`).
    pub context_length_train: usize,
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

        let context_length_train = gguf
            .kv_u32("lfm3.context_length")
            .map(|v| v as usize)
            .unwrap_or(262_144)
            .max(1);
        let max_context = requested_max_context.max(1).min(context_length_train);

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
            info.dims.len() == 2
                && info.dims[0] == expected_in_cols as u64
                && info.dims[1] == expected_out_rows as u64,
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

/// Load `blk.{l}.shortconv.conv.weight` (`dims = [l_cache, n_embd]`) and
/// transpose into contiguous tap-major layout `[l_cache][n_embd]` so the hot
/// decode loop streams contiguous channel slices for LLVM auto-vectorization.
fn load_shortconv_kernel_tap_major(
    gguf: &GgufModelFile,
    name: &str,
    l_cache: usize,
    n_embd: usize,
) -> Result<Vec<f32>> {
    let (info, raw) = gguf.tensor_bytes(name)?;
    ensure!(
        info.dims.len() == 2 && info.dims[0] == l_cache as u64 && info.dims[1] == n_embd as u64,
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
    Ok(tap_major)
}

struct Lfm3ShortConvWeights {
    in_proj: MatrixRef,
    /// Tap-major depthwise conv1d weights `[l_cache][n_embd]`: tap `0` multiplies
    /// the oldest buffered state (`lag = l_cache - 1`) and tap `l_cache - 1`
    /// multiplies the current token's `b * x`.
    conv_taps: Vec<f32>,
    out_proj: MatrixRef,
}

struct Lfm3AttnWeights {
    n_head_kv: usize,
    is_swa: bool,
    attn_q: MatrixRef,
    attn_k: MatrixRef,
    attn_v: MatrixRef,
    attn_q_norm: Vec<f32>,
    attn_k_norm: Vec<f32>,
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
    operator: Lfm3OperatorWeights,
    post_attention_norm: Option<Vec<f32>>,
    ffn_norm: Vec<f32>,
    ffn_gate: MatrixRef,
    ffn_up: MatrixRef,
    ffn_down: MatrixRef,
    post_ffw_norm: Option<Vec<f32>>,
}

// ============================================================================
// Persistent Dynamic-Tiled std::thread Matvec Worker Pool (Zero Allocations)
// ============================================================================

#[derive(Clone, Copy)]
struct MatvecJob {
    w_ptr: usize,
    w_len: usize,
    x_ptr: usize,
    x_len: usize,
    act_q8_ptr: usize,
    out_ptr: usize,
    row_bytes: usize,
    qtype: GgmlType,
    isa: CpuIsa,
    total_rows: usize,
    tile_rows: usize,
}

struct PoolState {
    generation: u64,
    shutdown: bool,
    active_workers: usize,
    job: Option<MatvecJob>,
}

struct PoolShared {
    state: Mutex<PoolState>,
    work_cv: Condvar,
    done_cv: Condvar,
    next_row: AtomicUsize,
    had_error: AtomicBool,
}

struct WorkerFinishGuard<'a> {
    shared: &'a PoolShared,
}

impl Drop for WorkerFinishGuard<'_> {
    fn drop(&mut self) {
        let mut guard = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        guard.active_workers = guard.active_workers.saturating_sub(1);
        if guard.active_workers == 0 {
            self.shared.done_cv.notify_one();
        }
    }
}

/// Dynamically claim disjoint row tiles via `next_row` and run fast quantized
/// dot products (`vec_dot_row_q8_0`) so heterogeneous P+E CPU cores stay load-
/// balanced with zero per-call heap allocations.
///
/// # Safety
/// Caller guarantees `w`, `x`, `act_q8`, and `out` remain live for the entire
/// duration of the job (`done_cv` barrier), and `next_row` hands out strictly
/// disjoint row intervals `[start, end)` so output sub-slices never alias.
unsafe fn execute_matvec_dynamic(job: MatvecJob, next_row: &AtomicUsize) -> bool {
    let w = std::slice::from_raw_parts(job.w_ptr as *const u8, job.w_len);
    let x = std::slice::from_raw_parts(job.x_ptr as *const f32, job.x_len);
    let act_q8 = &*(job.act_q8_ptr as *const Q8_0Activation);

    loop {
        let start = next_row.fetch_add(job.tile_rows, Ordering::Relaxed);
        if start >= job.total_rows {
            return true;
        }
        let end = (start + job.tile_rows).min(job.total_rows);
        let out_chunk =
            std::slice::from_raw_parts_mut((job.out_ptr as *mut f32).add(start), end - start);

        for (local_i, slot) in out_chunk.iter_mut().enumerate() {
            let row = start + local_i;
            let row_off = row * job.row_bytes;
            let row_slice = &w[row_off..row_off + job.row_bytes];
            match vec_dot_row_q8_0(job.qtype, row_slice, x, act_q8, job.isa) {
                Ok(val) => *slot = val,
                Err(_) => return false,
            }
        }
    }
}

struct MatvecPool {
    num_threads: usize,
    shared: Arc<PoolShared>,
    workers: Vec<JoinHandle<()>>,
}

impl MatvecPool {
    fn new(num_threads: usize) -> Self {
        let num_threads = num_threads.max(1);
        let shared = Arc::new(PoolShared {
            state: Mutex::new(PoolState {
                generation: 0,
                shutdown: false,
                active_workers: 0,
                job: None,
            }),
            work_cv: Condvar::new(),
            done_cv: Condvar::new(),
            next_row: AtomicUsize::new(0),
            had_error: AtomicBool::new(false),
        });

        let mut workers = Vec::with_capacity(num_threads.saturating_sub(1));
        for worker_idx in 1..num_threads {
            let s = Arc::clone(&shared);
            let handle = thread::Builder::new()
                .name(format!("selfware-lfm3-w{worker_idx}"))
                .spawn(move || {
                    let mut seen_gen = 0u64;
                    loop {
                        let job = {
                            let mut guard =
                                s.state.lock().unwrap_or_else(|poison| poison.into_inner());
                            while guard.generation == seen_gen && !guard.shutdown {
                                guard = s
                                    .work_cv
                                    .wait(guard)
                                    .unwrap_or_else(|poison| poison.into_inner());
                            }
                            if guard.shutdown {
                                return;
                            }
                            seen_gen = guard.generation;
                            guard.job
                        };

                        let _finish = WorkerFinishGuard { shared: &s };
                        if let Some(j) = job {
                            // SAFETY: Caller waits on `done_cv` until all `WorkerFinishGuard`s drop.
                            let ok = unsafe { execute_matvec_dynamic(j, &s.next_row) };
                            if !ok {
                                s.had_error.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                })
                .expect("failed to spawn LFM3 matvec worker thread");
            workers.push(handle);
        }

        Self {
            num_threads,
            shared,
            workers,
        }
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
        ensure!(
            x.len() == mat.in_cols && out.len() == mat.out_rows,
            "matvec dimension mismatch: mat=[{}, {}], x={}, out={}",
            mat.in_cols,
            mat.out_rows,
            x.len(),
            out.len()
        );
        let w = &raw_file[mat.range.clone()];

        // Small projections (e.g. `attn_gate` [2048 -> 16]) execute inline with
        // zero worker wake/barrier overhead.
        let work_ops = mat.out_rows.saturating_mul(mat.in_cols);
        if self.num_threads <= 1 || mat.out_rows < 64 || work_ops < 262_144 {
            for (row, slot) in out.iter_mut().enumerate() {
                let row_off = row * mat.row_bytes;
                *slot = vec_dot_row_q8_0(
                    mat.qtype,
                    &w[row_off..row_off + mat.row_bytes],
                    x,
                    act_q8,
                    isa,
                )?;
            }
            return Ok(());
        }

        let n_workers = self.workers.len();
        let tile_rows = (mat.out_rows / (self.num_threads * 4)).clamp(16, 256);
        self.shared.had_error.store(false, Ordering::Relaxed);
        self.shared.next_row.store(0, Ordering::Relaxed);

        let job = MatvecJob {
            w_ptr: w.as_ptr() as usize,
            w_len: w.len(),
            x_ptr: x.as_ptr() as usize,
            x_len: x.len(),
            act_q8_ptr: (act_q8 as *const Q8_0Activation) as usize,
            out_ptr: out.as_mut_ptr() as usize,
            row_bytes: mat.row_bytes,
            qtype: mat.qtype,
            isa,
            total_rows: mat.out_rows,
            tile_rows,
        };

        {
            let mut guard = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            guard.job = Some(job);
            guard.active_workers = n_workers;
            guard.generation = guard.generation.wrapping_add(1);
            self.shared.work_cv.notify_all();
        }

        // Calling thread participates in dynamic work-stealing alongside workers.
        // SAFETY: `w`, `x`, `act_q8`, and `out` remain live until all workers finish below.
        let main_ok = unsafe { execute_matvec_dynamic(job, &self.shared.next_row) };

        {
            let mut guard = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            while guard.active_workers > 0 {
                guard = self
                    .shared
                    .done_cv
                    .wait(guard)
                    .unwrap_or_else(|poison| poison.into_inner());
            }
            guard.job = None;
        }

        if !main_ok || self.shared.had_error.load(Ordering::Relaxed) {
            bail!("matvec kernel error on {:?} matrix", mat.qtype);
        }
        Ok(())
    }
}

impl Drop for MatvecPool {
    fn drop(&mut self) {
        {
            let mut guard = self
                .shared
                .state
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            guard.shutdown = true;
            self.shared.work_cv.notify_all();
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
    attn_scores: Vec<f32>,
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
}

impl ScratchBuffers {
    fn new(cfg: &Lfm3Config, kv_scratch_len: usize) -> Result<Self> {
        let max_head_kv = cfg.head_count_kv.iter().copied().max().unwrap_or(1).max(1);
        let q_dim = cfg.n_head * cfg.head_dim_k;
        let k_dim = max_head_kv * cfg.head_dim_k;
        let v_dim = max_head_kv * cfg.head_dim_v;
        let half_rope = cfg.rope_dim / 2;
        let head_scratch = kv_scratch_len.max(cfg.head_dim_k).max(cfg.head_dim_v);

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
            attn_scores: vec![0.0f32; cfg.max_context],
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
        })
    }
}

// ============================================================================
// Pure-Rust LFM3 Neural Inference Engine
// ============================================================================

/// Pure-Rust in-process LFM3 hybrid neural inference engine
/// (`EngineKind::InProcessRust`).
pub struct NativeLfm3Engine {
    gguf: GgufModelFile,
    model_id: String,
    config: Lfm3Config,
    tokenizer: GgufTokenizer,
    cpu_isa: CpuIsa,
    token_embd: MatrixRef,
    output_weight: MatrixRef,
    output_norm: Vec<f32>,
    layers: Vec<Lfm3LayerWeights>,
    kv_cache: KvCache,
    inv_freq_swa: Vec<f64>,
    inv_freq_full: Vec<f64>,
    scratch: ScratchBuffers,
    pool: MatvecPool,
}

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
        Self::from_gguf_with_kv(gguf, max_context, kv_precision, model_id)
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
    /// [`recommend_kv_precision`] to pick [`KvPrecision::Q8_0`] when plenty of
    /// RAM is available, step down to [`KvPrecision::RotatedQ4_0`] on tight
    /// low-end hosts, and cap `max_context` rather than allowing an OOM.
    pub fn from_gguf_with_kv(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        model_id: String,
    ) -> Result<Self> {
        let mut config = Lfm3Config::from_gguf(&gguf, max_context)?;
        let tokenizer = gguf.load_tokenizer()?;
        let cpu_isa = detect_cpu_isa();

        let token_embd =
            MatrixRef::resolve(&gguf, "token_embd.weight", config.n_embd, config.vocab_size)?;
        let output_weight = if gguf.has_tensor("output.weight") {
            MatrixRef::resolve(&gguf, "output.weight", config.n_embd, config.vocab_size)?
        } else {
            token_embd.clone()
        };
        let output_norm = load_1d_f32(&gguf, "output_norm.weight", config.n_embd)?;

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
            let attn_norm =
                load_1d_f32(&gguf, &format!("blk.{l}.attn_norm.weight"), config.n_embd)?;
            let ffn_norm = load_1d_f32(&gguf, &format!("blk.{l}.ffn_norm.weight"), config.n_embd)?;

            let post_attn_name = format!("blk.{l}.post_attention_norm.weight");
            let post_ffw_name = format!("blk.{l}.post_ffw_norm.weight");
            let has_post_attn = gguf.has_tensor(&post_attn_name);
            let has_post_ffw = gguf.has_tensor(&post_ffw_name);
            ensure!(
                has_post_attn == has_post_ffw,
                "LFM3 layer {l} requires both post_attention_norm and post_ffw_norm or neither"
            );
            let post_attention_norm = if has_post_attn {
                Some(load_1d_f32(&gguf, &post_attn_name, config.n_embd)?)
            } else {
                None
            };
            let post_ffw_norm = if has_post_ffw {
                Some(load_1d_f32(&gguf, &post_ffw_name, config.n_embd)?)
            } else {
                None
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
                let conv_taps = load_shortconv_kernel_tap_major(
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
                let attn_q_norm = load_1d_f32(
                    &gguf,
                    &format!("blk.{l}.attn_q_norm.weight"),
                    config.head_dim_k,
                )?;
                let attn_k_norm = load_1d_f32(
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
                    attn_k_norm,
                    attn_gate,
                    attn_output,
                    custom_inv_freq,
                }))
            };

            layers.push(Lfm3LayerWeights {
                attn_norm,
                operator,
                post_attention_norm,
                ffn_norm,
                ffn_gate,
                ffn_up,
                ffn_down,
                post_ffw_norm,
            });
        }

        let (chosen_precision, effective_context) = match kv_precision {
            Some(explicit) => (explicit, config.max_context),
            None => {
                let hw = probe_hardware();
                let avail_mb = if hw.ram_available_measured && hw.ram_available_mb > 0 {
                    hw.ram_available_mb
                } else if hw.ram_total_mb > 0 {
                    hw.ram_total_mb / 2
                } else {
                    4096
                };
                let weight_bytes = gguf.file_len() as u64;
                let plan = recommend_kv_precision(
                    avail_mb,
                    weight_bytes,
                    &layer_specs,
                    config.max_context,
                );
                ensure!(
                    plan.fits_in_ram && plan.effective_context > 0,
                    "insufficient RAM to safely initialize LFM3 KV cache: {}",
                    plan.reason
                );
                let precision = match plan.recommended_precision {
                    // Default to Q8_0 when plenty of RAM is available; step down to
                    // RotatedQ4_0 when host RAM is constrained.
                    KvPrecision::F16 | KvPrecision::Q8_0 | KvPrecision::F32 => KvPrecision::Q8_0,
                    KvPrecision::RotatedQ4_0 => KvPrecision::RotatedQ4_0,
                };
                (precision, plan.effective_context)
            }
        };
        config.max_context = effective_context;
        let kv_cache = KvCache::new(layer_specs, config.max_context, chosen_precision)?;

        let num_threads = resolve_native_thread_count(&config);
        let scratch = ScratchBuffers::new(&config, kv_cache.required_scratch_len())?;
        let pool = MatvecPool::new(num_threads);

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

        Ok(Self {
            gguf,
            model_id: resolved_model_id,
            config,
            tokenizer,
            cpu_isa,
            token_embd,
            output_weight,
            output_norm,
            layers,
            kv_cache,
            inv_freq_swa,
            inv_freq_full,
            scratch,
            pool,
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

    /// Runtime-detected CPU SIMD tier.
    pub fn cpu_isa(&self) -> CpuIsa {
        self.cpu_isa
    }

    /// Engine execution kind ([`EngineKind::InProcessRust`]).
    pub fn engine_kind(&self) -> EngineKind {
        EngineKind::InProcessRust
    }

    /// Model display/catalog identifier.
    pub fn model_id(&self) -> &str {
        &self.model_id
    }

    /// Measured runtime telemetry for the hybrid paged KV cache and `ShortConv`
    /// recurrent states.
    pub fn kv_stats(&self) -> KvCacheStats {
        self.kv_cache.stats()
    }

    /// Total heap bytes currently allocated across all KV pages and `ShortConv`
    /// ring buffers.
    pub fn kv_cache_bytes(&self) -> usize {
        self.kv_cache.stats().allocated_bytes
    }

    /// Clear all attention KV pages (releasing unused pages back to the
    /// allocator) and zero all `ShortConv` recurrent ring buffers.
    pub fn reset_kv(&mut self) {
        self.kv_cache.clear();
        self.kv_cache.shrink_to_fit();
    }

    /// Run one autoregressive forward step for `token_id` at sequence position
    /// `pos` and return the final vocabulary logits slice.
    pub fn forward_logits(&mut self, token_id: u32, pos: usize) -> Result<&[f32]> {
        self.forward_step(token_id, pos, true)?;
        Ok(&self.scratch.logits)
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
        let n_embd = self.config.n_embd;
        let n_head = self.config.n_head;
        let head_dim_k = self.config.head_dim_k;
        let head_dim_v = self.config.head_dim_v;
        let l_cache = self.config.shortconv_l_cache;
        let d_conv = l_cache - 1;
        let rms_eps = self.config.rms_eps;
        let attn_scale = 1.0f32 / (head_dim_k as f32).sqrt();
        let isa = self.cpu_isa;

        // 1. Token embedding lookup (LFM3 does NOT scale embeddings by sqrt(n_embd)).
        let emb_start = self.token_embd.range.start + tok_idx * self.token_embd.row_bytes;
        let emb_row = &raw_file[emb_start..emb_start + self.token_embd.row_bytes];
        dequantize_row(self.token_embd.qtype, emb_row, &mut self.scratch.x)?;

        // Precompute NeoX RoPE cos/sin once per token for both SWA and full layers.
        let pos_f = pos as f64;
        for (i, &inv_f) in self.inv_freq_swa.iter().enumerate() {
            let (s, c) = (pos_f * inv_f).sin_cos();
            self.scratch.rope_sin_swa[i] = s as f32;
            self.scratch.rope_cos_swa[i] = c as f32;
        }
        for (i, &inv_f) in self.inv_freq_full.iter().enumerate() {
            let (s, c) = (pos_f * inv_f).sin_cos();
            self.scratch.rope_sin_full[i] = s as f32;
            self.scratch.rope_cos_full[i] = c as f32;
        }

        // 2. Hybrid LFM3 blocks 0..n_layers (ShortConv / SWA Attn / Full Attn).
        for l in 0..self.config.n_layers {
            let layer = &self.layers[l];

            // 2a. Pre-operator RMSNorm (`attn_norm`).
            rms_norm_into(
                &self.scratch.x,
                &layer.attn_norm,
                rms_eps,
                &mut self.scratch.normed,
            );

            // 2b. Operator branch: ShortConv vs Gated GQA Attention.
            match &layer.operator {
                Lfm3OperatorWeights::ShortConv(sc) => {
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

                    // Split `bcx` into [B | C | x], matching `ref_lfm_base.cpp`:
                    //   b = bcx[0..n_embd], c = bcx[n_embd..2*n_embd], x = bcx[2*n_embd..3*n_embd]
                    let (b_slice, cx_slice) = self.scratch.sc_bcx.split_at(n_embd);
                    let (c_slice, x_slice) = cx_slice.split_at(n_embd);

                    for ((dst, &b_val), &x_val) in self
                        .scratch
                        .sc_bx
                        .iter_mut()
                        .zip(b_slice.iter())
                        .zip(x_slice.iter())
                    {
                        *dst = b_val * x_val;
                    }

                    // Causal depthwise conv1d over `[lag=d_conv, ..., lag=1, current]`.
                    let sc_state = self.kv_cache.shortconv_state_mut(l)?;
                    let w_cur = &sc.conv_taps[d_conv * n_embd..(d_conv + 1) * n_embd];
                    for ((dst, &bx_val), &w_val) in self
                        .scratch
                        .sc_y
                        .iter_mut()
                        .zip(self.scratch.sc_bx.iter())
                        .zip(w_cur.iter())
                    {
                        *dst = bx_val * w_val;
                    }
                    for j in 0..d_conv {
                        let lag = d_conv - j;
                        let hist = sc_state.history_lag(lag)?;
                        let w_tap = &sc.conv_taps[j * n_embd..(j + 1) * n_embd];
                        for ((dst, &h_val), &w_val) in self
                            .scratch
                            .sc_y
                            .iter_mut()
                            .zip(hist.iter())
                            .zip(w_tap.iter())
                        {
                            *dst += h_val * w_val;
                        }
                    }
                    sc_state.push(&self.scratch.sc_bx)?;

                    // Output gating `y = c * conv_out` followed by `out_proj`.
                    for (dst, &c_val) in self.scratch.sc_y.iter_mut().zip(c_slice.iter()) {
                        *dst *= c_val;
                    }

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
                Lfm3OperatorWeights::Attention(attn) => {
                    let n_head_kv = attn.n_head_kv;
                    let gqa_group = n_head / n_head_kv;
                    let k_len = n_head_kv * head_dim_k;
                    let v_len = n_head_kv * head_dim_v;

                    // Quantize `normed` once and reuse across Q, K, V, and gate.
                    if uses_q8_0_activation(attn.attn_q.qtype)
                        || uses_q8_0_activation(attn.attn_k.qtype)
                        || uses_q8_0_activation(attn.attn_v.qtype)
                        || uses_q8_0_activation(attn.attn_gate.qtype)
                    {
                        self.scratch.act_q8.quantize_into(&self.scratch.normed)?;
                    }

                    self.pool.matvec_with_act(
                        raw_file,
                        &attn.attn_q,
                        &self.scratch.normed,
                        &self.scratch.act_q8,
                        &mut self.scratch.q,
                        isa,
                    )?;
                    self.pool.matvec_with_act(
                        raw_file,
                        &attn.attn_k,
                        &self.scratch.normed,
                        &self.scratch.act_q8,
                        &mut self.scratch.k[..k_len],
                        isa,
                    )?;
                    self.pool.matvec_with_act(
                        raw_file,
                        &attn.attn_v,
                        &self.scratch.normed,
                        &self.scratch.act_q8,
                        &mut self.scratch.v[..v_len],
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

                    // Per-head Q/K RMSNorm + NeoX half-split RoPE.
                    let (rope_cos, rope_sin): (&[f32], &[f32]) = if attn.is_swa {
                        (
                            &self.scratch.rope_cos_swa[..],
                            &self.scratch.rope_sin_swa[..],
                        )
                    } else if let Some(custom_inv) = &attn.custom_inv_freq {
                        for (i, &inv_f) in custom_inv.iter().enumerate() {
                            let (s, c) = (pos_f * inv_f).sin_cos();
                            self.scratch.rope_sin_custom[i] = s as f32;
                            self.scratch.rope_cos_custom[i] = c as f32;
                        }
                        (
                            &self.scratch.rope_cos_custom[..],
                            &self.scratch.rope_sin_custom[..],
                        )
                    } else {
                        (
                            &self.scratch.rope_cos_full[..],
                            &self.scratch.rope_sin_full[..],
                        )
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
                    let kv_len = valid_range.len();
                    let kv_layer = self.kv_cache.attention_layer(l)?;

                    for h in 0..n_head {
                        let kv_h = h / gqa_group;
                        let q_head = &self.scratch.q[h * head_dim_k..(h + 1) * head_dim_k];
                        let scores = &mut self.scratch.attn_scores[..kv_len];

                        let mut max_score = f32::NEG_INFINITY;
                        for (idx, t) in valid_range.clone().enumerate() {
                            let dot = kv_layer.dot_q_k_head(
                                t,
                                kv_h,
                                q_head,
                                &mut self.scratch.kv_head_scratch,
                                isa,
                            )?;
                            let s = dot * attn_scale;
                            scores[idx] = s;
                            if s > max_score {
                                max_score = s;
                            }
                        }

                        let mut exp_sum = 0.0f32;
                        for s in scores.iter_mut() {
                            let e = (*s - max_score).exp();
                            *s = e;
                            exp_sum += e;
                        }
                        let inv_sum = 1.0 / exp_sum;
                        for s in scores.iter_mut() {
                            *s *= inv_sum;
                        }

                        let out_head =
                            &mut self.scratch.attn_ctx[h * head_dim_v..(h + 1) * head_dim_v];
                        out_head.fill(0.0);
                        for (idx, t) in valid_range.clone().enumerate() {
                            kv_layer.axpy_v_head(
                                t,
                                kv_h,
                                scores[idx],
                                out_head,
                                &mut self.scratch.kv_head_scratch,
                            )?;
                        }

                        // Per-head sigmoid attention gate (`ref_lfm3.cpp` lines 124-131).
                        let g = sigmoid(self.scratch.attn_gate[h]);
                        for val in out_head.iter_mut() {
                            *val *= g;
                        }
                    }

                    // Attention output projection `wo @ attn_ctx`.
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

            // 2c. Optional post-operator RMSNorm (sandwich norm) + residual add.
            if let Some(post_norm) = &layer.post_attention_norm {
                rms_norm_inplace(&mut self.scratch.proj, post_norm, rms_eps);
            }
            for (dst, &delta) in self.scratch.x.iter_mut().zip(self.scratch.proj.iter()) {
                *dst += delta;
            }

            // 2d. Pre-FFN RMSNorm + SwiGLU dense FFN + optional post-FFN RMSNorm + residual add.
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
            self.pool.matvec_with_act(
                raw_file,
                &layer.ffn_gate,
                &self.scratch.normed,
                &self.scratch.act_q8,
                &mut self.scratch.ffn_gate,
                isa,
            )?;
            self.pool.matvec_with_act(
                raw_file,
                &layer.ffn_up,
                &self.scratch.normed,
                &self.scratch.act_q8,
                &mut self.scratch.ffn_up,
                isa,
            )?;
            for (g, &u) in self
                .scratch
                .ffn_gate
                .iter_mut()
                .zip(self.scratch.ffn_up.iter())
            {
                *g = silu(*g) * u;
            }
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
            if let Some(post_ffw) = &layer.post_ffw_norm {
                rms_norm_inplace(&mut self.scratch.proj, post_ffw, rms_eps);
            }
            for (dst, &delta) in self.scratch.x.iter_mut().zip(self.scratch.proj.iter()) {
                *dst += delta;
            }
        }

        // 3. Final RMSNorm + tied vocabulary projection (skipped on non-final prefill tokens).
        if compute_logits {
            rms_norm_into(
                &self.scratch.x,
                &self.output_norm,
                rms_eps,
                &mut self.scratch.normed,
            );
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
}

impl NativeCausalModel for NativeLfm3Engine {
    fn model_id(&self) -> &str {
        &self.model_id
    }

    fn architecture(&self) -> &str {
        &self.config.architecture
    }

    fn cpu_isa(&self) -> CpuIsa {
        self.cpu_isa
    }

    fn max_context(&self) -> usize {
        self.config.max_context
    }

    fn kv_stats(&self) -> KvCacheStats {
        self.kv_cache.stats()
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
        self.reset_kv();
        let prompt_ids = self.tokenizer.encode(prompt);
        ensure!(!prompt_ids.is_empty(), "prompt encoded to zero tokens");
        ensure!(
            prompt_ids.len() <= self.config.max_context,
            "prompt length {} exceeds engine max_context {}",
            prompt_ids.len(),
            self.config.max_context
        );

        let prompt_tokens = prompt_ids.len();
        let mut rng = SplitMix64::new(seed);

        // Prefill phase: skip vocabulary projection until the final prompt token.
        let prefill_start = Instant::now();
        for (pos, &tok) in prompt_ids.iter().enumerate() {
            let is_last = pos + 1 == prompt_tokens;
            self.forward_step(tok, pos, is_last)?;
        }
        let prefill_ms = prefill_start.elapsed().as_secs_f64() * 1000.0;
        let prompt_tps = if prefill_ms > 0.0 {
            (prompt_tokens as f64) / (prefill_ms / 1000.0)
        } else {
            0.0
        };

        let mut generated_ids: Vec<u32> = Vec::with_capacity(max_tokens);
        if max_tokens == 0 {
            let kv_stats = self.kv_cache.stats();
            return Ok(NativeStreamResult {
                text: String::new(),
                token_ids: generated_ids,
                prompt_tokens,
                prefill_ms,
                decode_ms: 0.0,
                prompt_tps,
                decode_tps: 0.0,
                finish_reason: "length".to_string(),
                kv_stats,
            });
        }

        let mut next_tok = sample_logits(&self.scratch.logits, temperature, top_k, top_p, &mut rng);
        let mut pos = prompt_tokens;
        let mut decoded_bytes: Vec<u8> = Vec::with_capacity(max_tokens * 4);
        let mut emitted_bytes = 0usize;
        let mut finish_reason = "length";

        let decode_start = Instant::now();
        let mut decode_steps = 0usize;

        while generated_ids.len() < max_tokens {
            if self.tokenizer.is_eog(next_tok) {
                finish_reason = "stop";
                break;
            }
            generated_ids.push(next_tok);
            self.tokenizer
                .decode_token_bytes(next_tok, false, &mut decoded_bytes);
            if !emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, false, on_piece) {
                finish_reason = "cancelled";
                break;
            }
            if generated_ids.len() >= max_tokens || pos >= self.config.max_context {
                finish_reason = "length";
                break;
            }
            self.forward_step(next_tok, pos, true)?;
            decode_steps += 1;
            pos += 1;
            next_tok = sample_logits(&self.scratch.logits, temperature, top_k, top_p, &mut rng);
        }

        if finish_reason != "cancelled" && emitted_bytes < decoded_bytes.len() {
            let _ = emit_utf8_chunks(&decoded_bytes, &mut emitted_bytes, true, on_piece);
        }

        let decode_ms = decode_start.elapsed().as_secs_f64() * 1000.0;
        let decode_tps = if decode_steps > 0 && decode_ms > 0.0 {
            (decode_steps as f64) / (decode_ms / 1000.0)
        } else {
            0.0
        };

        let text = String::from_utf8_lossy(&decoded_bytes).into_owned();
        let kv_stats = self.kv_cache.stats();

        Ok(NativeStreamResult {
            text,
            token_ids: generated_ids,
            prompt_tokens,
            prefill_ms,
            decode_ms,
            prompt_tps,
            decode_tps,
            finish_reason: finish_reason.to_string(),
            kv_stats,
        })
    }

    fn reset_kv(&mut self) {
        NativeLfm3Engine::reset_kv(self);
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
    thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .clamp(1, 12)
}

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

#[inline]
fn silu(x: f32) -> f32 {
    x / (1.0 + (-x).exp())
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

/// Deterministic 64-bit SplitMix64 PRNG (zero external dependencies, bit-identical
/// across platforms).
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_add(0x9e37_79b9_7f4a_7c15),
        }
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    #[inline]
    fn next_f32(&mut self) -> f32 {
        ((self.next_u64() >> 40) as f32) * (1.0 / ((1u64 << 24) as f32))
    }
}

fn sample_logits(
    logits: &[f32],
    temperature: f32,
    top_k: usize,
    top_p: f32,
    rng: &mut SplitMix64,
) -> u32 {
    if temperature <= 0.0 || !temperature.is_finite() {
        let mut best_id = 0usize;
        let mut best_val = f32::NEG_INFINITY;
        for (idx, &val) in logits.iter().enumerate() {
            if val > best_val {
                best_val = val;
                best_id = idx;
            }
        }
        return best_id as u32;
    }

    let inv_temp = 1.0 / temperature;
    let mut candidates: Vec<(usize, f32)> = logits
        .iter()
        .enumerate()
        .filter_map(|(i, &v)| {
            if v.is_finite() {
                Some((i, v * inv_temp))
            } else {
                None
            }
        })
        .collect();
    if candidates.is_empty() {
        return 0;
    }

    let k = if top_k > 0 && top_k < candidates.len() {
        top_k
    } else {
        candidates.len()
    };
    if k < candidates.len() {
        candidates.select_nth_unstable_by(k - 1, |a, b| b.1.total_cmp(&a.1));
        candidates.truncate(k);
    }
    candidates.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));

    let max_l = candidates[0].1;
    let mut prob_sum = 0.0f32;
    for (_, score) in &mut candidates {
        let p = (*score - max_l).exp();
        *score = p;
        prob_sum += p;
    }
    if prob_sum <= 0.0 || !prob_sum.is_finite() {
        return candidates[0].0 as u32;
    }

    let inv_sum = 1.0 / prob_sum;
    for (_, p) in &mut candidates {
        *p *= inv_sum;
    }

    let clamped_p = top_p.clamp(1e-6, 1.0);
    if clamped_p < 1.0 {
        let mut cum = 0.0f32;
        let mut keep = 1usize;
        for (idx, &(_, p)) in candidates.iter().enumerate() {
            cum += p;
            keep = idx + 1;
            if cum >= clamped_p {
                break;
            }
        }
        candidates.truncate(keep);
        let renorm: f32 = candidates.iter().map(|&(_, p)| p).sum();
        if renorm > 0.0 {
            let inv_r = 1.0 / renorm;
            for (_, p) in &mut candidates {
                *p *= inv_r;
            }
        }
    }

    let u = rng.next_f32();
    let mut cdf = 0.0f32;
    for &(id, p) in &candidates {
        cdf += p;
        if u < cdf {
            return id as u32;
        }
    }
    candidates[candidates.len() - 1].0 as u32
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
        let vocab_size = tokens.len();

        let kvs = vec![
            ("general.architecture", TestKvVal::Str("lfm3".to_string())),
            (
                "general.name",
                TestKvVal::Str("micro-lfm3-test".to_string()),
            ),
            ("lfm3.block_count", TestKvVal::U32(3)),
            ("lfm3.context_length", TestKvVal::U32(128)),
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
}
