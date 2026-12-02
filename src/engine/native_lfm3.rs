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

use super::compute_backend::{
    ComputeBackendKind, ComputeDevicePreference, GpuComputeExecutor, GpuMatvecJob,
};
use super::gguf_loader::{GgufArray, GgufModelFile, GgufTokenizer, GgufValue};
use super::gguf_preflight::GgmlType;
use super::gpu_metal::{MetalBuffer, MetalComputeBackend, MetalWeightRegion};
use super::hardware_probe::probe_hardware;
use super::k_quants::{
    dequantize_row, matvec_batch_q8_0, row_byte_size, uses_q8_0_activation, vec_dot_row_q8_0,
    Q8_0Activation,
};
use super::kv_cache::{
    resolve_auto_kv_plan, KvCache, KvCacheStats, KvLayerSpec, KvPrecision, KvPrefixCheckpoint,
};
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

/// Lazily-sized scratch buffers for micro-batched multi-token prompt prefill
/// (`B = 1..=8` on CPU via [`matvec_batch_q8_0`], `B = 1..=16` on Apple Metal
/// via [`MetalComputeBackend::matvec_quant_multi_token`] /
/// `MetalBatchEncoder::encode_matvec_multi_token`).
///
/// Starts empty (`cap == 0`) so single-token decode sessions incur zero extra
/// RAM overhead, and grows monotonically up to the active prefill chunk size.
#[derive(Default)]
struct PrefillScratch {
    cap: usize,
    xs: Vec<f32>,
    normed: Vec<f32>,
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

/// Micro-batch chunk width for multi-token CPU prompt prefill (`k_quants::matvec_batch_q8_0`).
const CPU_PREFILL_BATCH_SIZE: usize = 8;

/// Micro-batch chunk width for multi-token Apple Metal prompt prefill
/// (`encode_matvec_multi_token`).
const METAL_PREFILL_BATCH_SIZE: usize = 16;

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
        GpuComputeExecutor::Metal { weights, backend } => {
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
        GpuComputeExecutor::Cuda { .. } | GpuComputeExecutor::AmdMlir { .. } => {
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

/// Execute `out_batch[t] = mat @ x_batch[t]` for `t in 0..batch_size` on CPU
/// via [`matvec_batch_q8_0`] (reading quantized weights once per micro-batch).
fn cpu_matvec_batch(
    raw_file: &[u8],
    mat: &MatrixRef,
    batch_size: usize,
    x_batch: &[f32],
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
    let xs: Vec<&[f32]> = x_batch.chunks_exact(mat.in_cols).collect();
    let mut outs: Vec<&mut [f32]> = out_batch.chunks_exact_mut(mat.out_rows).collect();
    matvec_batch_q8_0(
        mat.qtype,
        w,
        mat.out_rows,
        mat.in_cols,
        &xs,
        &mut outs,
        isa,
        num_threads,
    )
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
    for (g, &u) in ffn_gate.iter_mut().zip(ffn_up.iter()) {
        *g = silu(*g) * u;
    }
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
    if let Some((backend, weights)) = gpu.as_metal() {
        return backend.matvec_quant_multi_token(
            mat.qtype,
            weights,
            mat.range.start,
            mat.out_rows,
            mat.in_cols,
            batch_size,
            x_batch,
            out_batch,
        );
    }
    for t in 0..batch_size {
        let x_t = &x_batch[t * mat.in_cols..(t + 1) * mat.in_cols];
        let out_t = &mut out_batch[t * mat.out_rows..(t + 1) * mat.out_rows];
        gpu.matvec_quant(
            mat.qtype,
            mat.range.start,
            mat.out_rows,
            mat.in_cols,
            x_t,
            out_t,
        )?;
    }
    Ok(())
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
    gpu_matvec_multi_token_generic(gpu, &layer.ffn_gate, batch_size, normed, ffn_gate)?;
    gpu_matvec_multi_token_generic(gpu, &layer.ffn_up, batch_size, normed, ffn_up)?;
    for (g, &u) in ffn_gate.iter_mut().zip(ffn_up.iter()) {
        *g = silu(*g) * u;
    }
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
// Pure-Rust LFM3 Neural Inference Engine
// ============================================================================

/// Pure-Rust in-process LFM3 hybrid neural inference engine
/// (`EngineKind::InProcessRust`).
pub struct NativeLfm3Engine {
    // SAFETY: Rust drops struct fields in declaration order (top to bottom):
    // 1. `metal_scratch` drops first so every staging `MetalBuffer` releases
    //    before `gpu`'s `MetalComputeBackend` tears down `MTLDevice`.
    // 2. `gpu` drops strictly BEFORE `gguf` so zero-copy UMA weight regions
    //    (Metal `newBufferWithBytesNoCopy` / AMD `hipHostRegister`) release
    //    before `GgufModelFile` unmaps the backing `mmap`.
    metal_scratch: Option<MetalScratchBuffers>,
    gpu: Option<GpuComputeExecutor>,
    gguf: GgufModelFile,
    gpu_min_batch_ops: usize,
    gpu_dispatches_any: bool,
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
    prefill_scratch: PrefillScratch,
    pool: MatvecPool,
    /// Exact token IDs currently mirrored in `kv_cache` (`len == kv_cache.seq_len()`).
    cached_prompt_tokens: Vec<u32>,
    /// Bounded ring (last `MAX_PREFIX_CHECKPOINTS`) of lossless turn-boundary
    /// checkpoints restoring `ShortConv` + SWA + `FullAttention` states exactly.
    prefix_checkpoints: Vec<KvPrefixCheckpoint>,
    /// Sequence length at which `self.scratch.logits` was most recently computed,
    /// enabling zero-prefill exact-prompt replay when unchanged.
    logits_seq_len: Option<usize>,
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
    /// [`resolve_auto_kv_plan`] to pick [`KvPrecision::Q8_0`] when plenty of
    /// RAM is available, step down to [`KvPrecision::RotatedQ4_0`] on tight
    /// low-end hosts, and cap `max_context` rather than allowing an OOM.
    pub fn from_gguf_with_kv(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        model_id: String,
    ) -> Result<Self> {
        Self::from_gguf_with_kv_and_device(
            gguf,
            max_context,
            kv_precision,
            model_id,
            ComputeDevicePreference::resolve(None),
            resolve_metal_min_batch_ops(),
        )
    }

    fn from_gguf_with_kv_and_device(
        gguf: GgufModelFile,
        max_context: usize,
        kv_precision: Option<KvPrecision>,
        model_id: String,
        device_pref: ComputeDevicePreference,
        metal_min_batch_ops: usize,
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
                let auto = resolve_auto_kv_plan(
                    avail_mb,
                    weight_bytes,
                    gguf.is_mmap(),
                    &layer_specs,
                    config.max_context,
                )?;
                if auto.mmap_streaming_fallback {
                    tracing::warn!("LFM3 native KV auto-sizing: {}", auto.reason);
                }
                (auto.precision, auto.effective_context)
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

        // Initialize unified multi-GPU executor last so any earlier validation
        // failure avoids GPU/shader setup and `gpu` drops strictly before `gguf`.
        // SAFETY: `metal_scratch` is declared BEFORE `gpu`, and `gpu` is declared
        // STRICTLY BEFORE `gguf` in `NativeLfm3Engine`, guaranteeing zero-copy
        // UMA weight regions release before `GgufModelFile` unmaps the backing
        // `mmap`. Any early error below drops `gpu` while `gguf` is still live.
        let gpu = unsafe {
            GpuComputeExecutor::try_open_for_weights(device_pref, gguf.raw_bytes(), gguf.is_mmap())
        }
        .with_context(|| {
            format!(
                "failed to initialize requested compute backend `{device_pref}` for NativeLfm3Engine"
            )
        })?;

        let gpu_dispatches_any = gpu.as_ref().is_some_and(|exec| {
            compute_gpu_dispatches_any(exec, metal_min_batch_ops, &layers, &output_weight)
        });

        let metal_scratch = if gpu_dispatches_any {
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
                "initialized GPU compute executor for NativeLfm3Engine"
            );
        }

        Ok(Self {
            metal_scratch,
            gpu,
            gguf,
            gpu_min_batch_ops: metal_min_batch_ops,
            gpu_dispatches_any,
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
            prefill_scratch: PrefillScratch::default(),
            pool,
            cached_prompt_tokens: Vec::new(),
            prefix_checkpoints: Vec::new(),
            logits_seq_len: None,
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

    /// Active pure-Rust compute execution backend: reports the active GPU
    /// backend ONLY when at least one loaded projection passes the GPU
    /// dispatch gate (`gpu_dispatches_any`), otherwise honestly reports
    /// [`ComputeBackendKind::CpuSimd`] (`AGENTS.md` Rule 3).
    pub fn compute_backend(&self) -> ComputeBackendKind {
        self.gpu
            .as_ref()
            .filter(|_| self.gpu_dispatches_any)
            .map_or(ComputeBackendKind::CpuSimd, GpuComputeExecutor::kind)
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

    /// Number of prompt/conversation tokens currently retained in the live
    /// KV + `ShortConv` prefix cache.
    pub fn cached_prefix_len(&self) -> usize {
        self.cached_prompt_tokens.len()
    }

    /// Clear all attention KV pages (releasing unused pages back to the
    /// allocator), zero all `ShortConv` recurrent ring buffers, and clear all
    /// retained multi-turn prefix checkpoints.
    pub fn reset_kv(&mut self) {
        self.kv_cache.clear();
        self.kv_cache.shrink_to_fit();
        self.cached_prompt_tokens.clear();
        self.prefix_checkpoints.clear();
        self.logits_seq_len = None;
    }

    /// Run one autoregressive forward step for `token_id` at sequence position
    /// `pos` and return the final vocabulary logits slice.
    pub fn forward_logits(&mut self, token_id: u32, pos: usize) -> Result<&[f32]> {
        // Direct low-level stepping bypasses prefix-cache token tracking.
        self.cached_prompt_tokens.clear();
        self.prefix_checkpoints.clear();
        self.logits_seq_len = None;
        self.forward_step(token_id, pos, true)?;
        Ok(&self.scratch.logits)
    }

    #[inline]
    fn uses_metal_gpu(&self) -> bool {
        self.gpu_dispatches_any
            && self
                .gpu
                .as_ref()
                .is_some_and(|exec| exec.as_metal().is_some())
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
        let gpu = if self.gpu_dispatches_any {
            self.gpu.as_ref()
        } else {
            None
        };
        let min_batch_ops = self.gpu_min_batch_ops;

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
                    }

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
            for (dst, &delta) in self.scratch.x.iter_mut().zip(self.scratch.proj.iter()) {
                *dst += delta;
            }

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
            }
            if let Some(post_ffw) = &layer.post_ffw_norm {
                rms_norm_inplace(&mut self.scratch.proj, post_ffw, rms_eps);
            }
            for (dst, &delta) in self.scratch.x.iter_mut().zip(self.scratch.proj.iter()) {
                *dst += delta;
            }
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
        let gpu = if self.gpu_dispatches_any {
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
    /// `B = 1..=8` (CPU via [`matvec_batch_q8_0`]) or `B = 1..=16` (Metal via
    /// `encode_matvec_multi_token`), keeping causal ShortConv recurrence and
    /// causal GQA attention strictly exact in token order.
    fn prefill_tokens(
        &mut self,
        tokens: &[u32],
        start_pos: usize,
        compute_last_logits: bool,
    ) -> Result<()> {
        if tokens.is_empty() {
            return Ok(());
        }
        let chunk_size = if self.uses_metal_gpu() {
            METAL_PREFILL_BATCH_SIZE
        } else {
            CPU_PREFILL_BATCH_SIZE
        };
        let mut offset = 0usize;
        while offset < tokens.len() {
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
            offset += batch;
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
        let num_threads = self.pool.num_threads;
        let gpu = if self.gpu_dispatches_any {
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

        // Precompute NeoX RoPE cos/sin for all B token positions.
        for t in 0..batch_size {
            let pos_f = (start_pos + t) as f64;
            let off = t * half_rope;
            for (i, &inv_f) in self.inv_freq_swa.iter().enumerate() {
                let (s, c) = (pos_f * inv_f).sin_cos();
                self.prefill_scratch.rope_sin_swa[off + i] = s as f32;
                self.prefill_scratch.rope_cos_swa[off + i] = c as f32;
            }
            for (i, &inv_f) in self.inv_freq_full.iter().enumerate() {
                let (s, c) = (pos_f * inv_f).sin_cos();
                self.prefill_scratch.rope_sin_full[off + i] = s as f32;
                self.prefill_scratch.rope_cos_full[off + i] = c as f32;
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

                        for ((dst, &b_val), &x_val) in self
                            .scratch
                            .sc_bx
                            .iter_mut()
                            .zip(b_slice.iter())
                            .zip(x_slice.iter())
                        {
                            *dst = b_val * x_val;
                        }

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

                        // Output gating `y = c * conv_out` packed contiguously for batched `out_proj`.
                        let gated_t =
                            &mut self.prefill_scratch.sc_gated[t * n_embd..(t + 1) * n_embd];
                        for ((dst, &y_val), &c_val) in gated_t
                            .iter_mut()
                            .zip(self.scratch.sc_y.iter())
                            .zip(c_slice.iter())
                        {
                            *dst = y_val * c_val;
                        }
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
                        cpu_matvec_batch(
                            raw_file,
                            &attn.attn_q,
                            batch_size,
                            &self.prefill_scratch.normed[..bn_embd],
                            &mut self.prefill_scratch.q[..bq_dim],
                            isa,
                            num_threads,
                        )?;
                        cpu_matvec_batch(
                            raw_file,
                            &attn.attn_k,
                            batch_size,
                            &self.prefill_scratch.normed[..bn_embd],
                            &mut self.prefill_scratch.k[..bk_len],
                            isa,
                            num_threads,
                        )?;
                        cpu_matvec_batch(
                            raw_file,
                            &attn.attn_v,
                            batch_size,
                            &self.prefill_scratch.normed[..bn_embd],
                            &mut self.prefill_scratch.v[..bv_len],
                            isa,
                            num_threads,
                        )?;
                        cpu_matvec_batch(
                            raw_file,
                            &attn.attn_gate,
                            batch_size,
                            &self.prefill_scratch.normed[..bn_embd],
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
                            (
                                &self.prefill_scratch.rope_cos_swa[r_off..r_off + half_rope],
                                &self.prefill_scratch.rope_sin_swa[r_off..r_off + half_rope],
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
                                &self.prefill_scratch.rope_cos_full[r_off..r_off + half_rope],
                                &self.prefill_scratch.rope_sin_full[r_off..r_off + half_rope],
                            )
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
                        let kv_len = valid_range.len();
                        let kv_layer = self.kv_cache.attention_layer(l)?;
                        let q_t_ref = &self.prefill_scratch.q[t * q_dim..(t + 1) * q_dim];
                        let gate_t = &self.prefill_scratch.attn_gate[t * n_head..(t + 1) * n_head];
                        let ctx_t = &mut self.prefill_scratch.attn_ctx[t * q_dim..(t + 1) * q_dim];

                        for h in 0..n_head {
                            let kv_h = h / gqa_group;
                            let q_head = &q_t_ref[h * head_dim_k..(h + 1) * head_dim_k];
                            let scores = &mut self.scratch.attn_scores[..kv_len];

                            let mut max_score = f32::NEG_INFINITY;
                            for (idx, kv_pos) in valid_range.clone().enumerate() {
                                let dot = kv_layer.dot_q_k_head(
                                    kv_pos,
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

                            let out_head = &mut ctx_t[h * head_dim_v..(h + 1) * head_dim_v];
                            out_head.fill(0.0);
                            for (idx, kv_pos) in valid_range.clone().enumerate() {
                                kv_layer.axpy_v_head(
                                    kv_pos,
                                    kv_h,
                                    scores[idx],
                                    out_head,
                                    &mut self.scratch.kv_head_scratch,
                                )?;
                            }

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
                for (dst, &delta) in x_t.iter_mut().zip(proj_t.iter()) {
                    *dst += delta;
                }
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
                cpu_matvec_batch(
                    raw_file,
                    &layer.ffn_gate,
                    batch_size,
                    &self.prefill_scratch.normed[..bn_embd],
                    &mut self.prefill_scratch.ffn_gate[..bn_ff],
                    isa,
                    num_threads,
                )?;
                cpu_matvec_batch(
                    raw_file,
                    &layer.ffn_up,
                    batch_size,
                    &self.prefill_scratch.normed[..bn_embd],
                    &mut self.prefill_scratch.ffn_up[..bn_ff],
                    isa,
                    num_threads,
                )?;
                for (g, &u) in self.prefill_scratch.ffn_gate[..bn_ff]
                    .iter_mut()
                    .zip(self.prefill_scratch.ffn_up[..bn_ff].iter())
                {
                    *g = silu(*g) * u;
                }
                cpu_matvec_batch(
                    raw_file,
                    &layer.ffn_down,
                    batch_size,
                    &self.prefill_scratch.ffn_gate[..bn_ff],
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
                for (dst, &delta) in x_t.iter_mut().zip(proj_t.iter()) {
                    *dst += delta;
                }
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

    /// Capture a compact lossless [`KvPrefixCheckpoint`] at the current
    /// `self.kv_cache.seq_len()` into the bounded ring (`MAX_PREFIX_CHECKPOINTS`).
    fn record_prefix_checkpoint(&mut self) {
        let seq_len = self.kv_cache.seq_len();
        if seq_len == 0 || self.cached_prompt_tokens.len() != seq_len {
            return;
        }
        let token_hash = KvPrefixCheckpoint::hash_token_ids(&self.cached_prompt_tokens);
        let ckpt = self
            .kv_cache
            .capture_prefix_checkpoint_with_hash(token_hash);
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
    fn find_system_prefix_boundary(&self, prompt: &str, prompt_ids: &[u32]) -> Option<usize> {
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
    /// via exact-length continuation, lossless truncation, or [`KvPrefixCheckpoint`]
    /// restoration (exact `ShortConv` + SWA + `FullAttention` rollback).
    fn prepare_prefix_reuse(&mut self, prompt_ids: &[u32]) -> usize {
        if self.cached_prompt_tokens.len() != self.kv_cache.seq_len() {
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

        // Case 1: Exact-length continuation (`common_len == kv_cache.seq_len()`):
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
        if self.kv_cache.can_truncate_prefix_losslessly(max_reuse) {
            self.kv_cache.truncate(max_reuse);
            self.cached_prompt_tokens.truncate(max_reuse);
            self.prefix_checkpoints.retain(|c| c.seq_len() <= max_reuse);
            self.logits_seq_len = None;
            return max_reuse;
        }

        // Case 3: Restore the deepest matching `KvPrefixCheckpoint` (exact ShortConv + SWA restore).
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
            match self.kv_cache.restore_prefix_checkpoint(&ckpt) {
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
                        "LFM3 KvPrefixCheckpoint restore failed; falling back to cold prefill"
                    );
                }
            }
        }

        self.reset_kv();
        0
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
    ) -> Result<(NativeStreamResult, usize)> {
        let prompt_ids = self.tokenizer.encode(prompt);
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
        if reuse_len < prompt_tokens {
            let sys_boundary = self
                .find_system_prefix_boundary(prompt, &prompt_ids)
                .filter(|&b| b > reuse_len && b < prompt_tokens);

            if let Some(sys_len) = sys_boundary {
                if let Err(err) =
                    self.prefill_tokens(&prompt_ids[reuse_len..sys_len], reuse_len, false)
                {
                    self.reset_kv();
                    return Err(err);
                }
                self.cached_prompt_tokens
                    .extend_from_slice(&prompt_ids[reuse_len..sys_len]);
                self.logits_seq_len = None;
                debug_assert_eq!(self.cached_prompt_tokens.len(), self.kv_cache.seq_len());
                self.record_prefix_checkpoint();

                if let Err(err) = self.prefill_tokens(&prompt_ids[sys_len..], sys_len, true) {
                    self.reset_kv();
                    return Err(err);
                }
                self.cached_prompt_tokens
                    .extend_from_slice(&prompt_ids[sys_len..]);
                self.logits_seq_len = Some(self.kv_cache.seq_len());
                debug_assert_eq!(self.cached_prompt_tokens.len(), self.kv_cache.seq_len());
                self.record_prefix_checkpoint();
            } else {
                if let Err(err) = self.prefill_tokens(&prompt_ids[reuse_len..], reuse_len, true) {
                    self.reset_kv();
                    return Err(err);
                }
                self.cached_prompt_tokens
                    .extend_from_slice(&prompt_ids[reuse_len..]);
                self.logits_seq_len = Some(self.kv_cache.seq_len());
                debug_assert_eq!(self.cached_prompt_tokens.len(), self.kv_cache.seq_len());
                self.record_prefix_checkpoint();
            }
        }
        let prefill_ms = prefill_start.elapsed().as_secs_f64() * 1000.0;
        let prefilled_tokens = prompt_tokens.saturating_sub(reuse_len);
        let prompt_tps = if prefilled_tokens > 0 && prefill_ms > 0.0 {
            (prefilled_tokens as f64) / (prefill_ms / 1000.0)
        } else {
            0.0
        };

        let mut generated_ids: Vec<u32> = Vec::with_capacity(max_tokens);
        if max_tokens == 0 {
            let kv_stats = self.kv_cache.stats();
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
            if let Err(err) = self.forward_step(next_tok, pos, true) {
                self.reset_kv();
                return Err(err);
            }
            // Enforce strict invariant: only push tokens actually forwarded through `self.kv_cache`.
            self.cached_prompt_tokens.push(next_tok);
            self.logits_seq_len = Some(self.kv_cache.seq_len());
            debug_assert_eq!(self.cached_prompt_tokens.len(), self.kv_cache.seq_len());
            decode_steps += 1;
            pos += 1;
            next_tok = sample_logits(&self.scratch.logits, temperature, top_k, top_p, &mut rng);
        }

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
        let kv_stats = self.kv_cache.stats();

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

    fn kv_stats(&self) -> KvCacheStats {
        self.kv_cache.stats()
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
        )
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
            #[cfg(target_os = "macos")]
            assert!(
                metal_engine
                    .gpu
                    .as_ref()
                    .expect("gpu executor")
                    .is_zero_copy(),
                "mmap GGUF should register zero-copy UMA weight region on macOS"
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
}
