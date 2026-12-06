//! Optimized paged, quantized, sliding-window KV cache and fixed-memory
//! recurrent state engine for Selfware's pure-Rust in-process neural runtime.
//!
//! Designed for both constrained low-end machines (2–8 GiB RAM) and all four
//! local cohort architectures:
//! - `gemma3`: interleaved 5:1 sliding-window and full GQA layers.
//! - `lfm3`: hybrid full GQA, sliding-window GQA, and fixed-size causal
//!   `ShortConv` ring buffers.
//! - `qwen35` / `Ternary-Bonsai-2.5-27B`: periodic full attention interleaved
//!   with fixed-matrix `GatedDeltaNet` recurrent states + causal conv1d rings.
//! - `inkling2_loop`: expanded logical sliding-window and global attention
//!   slots with optional `ShortConv` state.
//!
//! Key guarantees:
//! - **Lazy paging**: attention layers allocate [`KvPage`] chunks of
//!   [`DEFAULT_KV_PAGE_TOKENS`] tokens on demand, so opening a 64K–256K
//!   context cache allocates zero attention bytes until tokens are appended.
//! - **True SWA ring caps**: sliding-window layers never allocate more than
//!   `min(window_size, max_context)` token slots, wrapping modulo `window_size`
//!   even at 256K+ context.
//! - **Zero-allocation decode hot path**: `append_kv`, `read_k_head`,
//!   `read_v_head`, `dot_q_k_head`, and `axpy_v_head` perform zero per-step
//!   heap allocations once a page is resident.
//! - **Measured memory budgeting (`AGENTS.md` Rules 3 & 4)**:
//!   [`recommend_kv_precision`] computes exact KV and recurrent byte footprints
//!   and caps `effective_context` rather than allowing low-end hosts to OOM.

use std::fmt;
use std::ops::Range;

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};

use crate::engine::quant_kernels::{
    axpby_f32_slice, axpy_f32_slice, axpy_q4_0_f32, axpy_q8_0_f32, dequantize_q4_0_block,
    dequantize_q8_0_block, dot_f32_slice, f16_to_f32, f32_to_f16, fwht_normalized_inplace,
    quantize_q4_0_block, quantize_q8_0_block, scale_f32_slice, vec_dot_q4_0_f32, vec_dot_q8_0_f32,
    CpuIsa, BYTES_Q4_0, BYTES_Q8_0, QK_Q4_0, QK_Q8_0,
};

/// Default number of token slots allocated per lazy KV-cache page.
pub const DEFAULT_KV_PAGE_TOKENS: usize = 64;

/// Maximum padded head dimension handled on the stack during zero-allocation
/// FWHT rotation or partial-block quantization (`512 * 4 = 2 KiB`).
const STACK_HEAD_SCRATCH_CAP: usize = 512;

/// Maximum normalized Sylvester FWHT rotation block size applied to a head
/// vector in [`KvPrecision::RotatedQ4_0`].
const MAX_ROTATION_BLOCK_SIZE: usize = 256;

/// Minimum OS + runtime compute scratchpad headroom reserved by
/// [`recommend_kv_precision`] (256 MiB).
const MIN_OS_HEADROOM_BYTES: u64 = 256 * 1024 * 1024;

/// Maximum OS + runtime compute scratchpad headroom reserved by
/// [`recommend_kv_precision`] (2 GiB).
const MAX_OS_HEADROOM_BYTES: u64 = 2 * 1024 * 1024 * 1024;

// ============================================================================
// KV Precision
// ============================================================================

/// Storage precision for cached Key and Value head vectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KvPrecision {
    /// Uncompressed 32-bit IEEE-754 floats (`4 B/elem`; parity reference).
    F32,
    /// IEEE-754 binary16 half precision (`2 B/elem`; `2.0x` smaller than `F32`).
    F16,
    /// Block-32 symmetric 8-bit quantization (`34 B / 32 elems = 1.0625 B/elem`;
    /// `3.76x` smaller than `F32`).
    Q8_0,
    /// Strata-style Sylvester FWHT-rotated `Q4_0` (`18 B / 32 elems = 0.5625 B/elem`;
    /// `7.11x` smaller than `F32`) that spreads channel outliers uniformly
    /// before 4-bit quantization.
    RotatedQ4_0,
}

impl KvPrecision {
    /// Canonical lowercase CLI/config identifier for this precision.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::F32 => "f32",
            Self::F16 => "f16",
            Self::Q8_0 => "q8_0",
            Self::RotatedQ4_0 => "rotated_q4_0",
        }
    }

    /// Parse a user-supplied CLI or config string into a [`KvPrecision`].
    ///
    /// Accepts `"f32"`, `"f16"`, `"q8_0"`, `"q4_0"`, `"q4_rot"`, and
    /// `"rotated_q4"` (case-insensitive, surrounding whitespace ignored).
    pub fn from_cli_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "f32" | "fp32" => Some(Self::F32),
            "f16" | "fp16" => Some(Self::F16),
            "q8_0" | "q8" => Some(Self::Q8_0),
            "q4_0" | "q4" | "q4_rot" | "rotated_q4" | "rotated_q4_0" | "rotated-q4"
            | "rotated-q4-0" => Some(Self::RotatedQ4_0),
            _ => None,
        }
    }

    /// Number of scalar elements allocated internally per head vector after
    /// rounding up to the precision's block alignment.
    pub fn padded_head_dim(self, head_dim: usize) -> usize {
        match self {
            Self::F32 | Self::F16 => head_dim,
            Self::Q8_0 => head_dim.div_ceil(QK_Q8_0).saturating_mul(QK_Q8_0),
            Self::RotatedQ4_0 => head_dim.div_ceil(QK_Q4_0).saturating_mul(QK_Q4_0),
        }
    }

    /// Exact encoded byte size of a single K or V head vector of length
    /// `head_dim`.
    pub fn bytes_per_head_vec(&self, head_dim: usize) -> usize {
        if head_dim == 0 {
            return 0;
        }
        match self {
            Self::F32 => head_dim.saturating_mul(4),
            Self::F16 => head_dim.saturating_mul(2),
            Self::Q8_0 => head_dim.div_ceil(QK_Q8_0).saturating_mul(BYTES_Q8_0),
            Self::RotatedQ4_0 => head_dim.div_ceil(QK_Q4_0).saturating_mul(BYTES_Q4_0),
        }
    }

    /// Compression ratio relative to uncompressed `F32` storage for a head
    /// vector of dimension `head_dim`. Returns `1.0` when `head_dim == 0`.
    pub fn compression_vs_f32(&self, head_dim: usize) -> f32 {
        if head_dim == 0 {
            return 1.0;
        }
        let f32_bytes = (head_dim as f64) * 4.0;
        let encoded_bytes = self.bytes_per_head_vec(head_dim) as f64;
        if encoded_bytes == 0.0 {
            1.0
        } else {
            (f32_bytes / encoded_bytes) as f32
        }
    }

    /// Normalized Sylvester FWHT block size used by [`Self::RotatedQ4_0`] for
    /// a given `head_dim`.
    ///
    /// Always returns a power of two in `[32, 256]` that evenly divides
    /// `self.padded_head_dim(head_dim)` (for any `head_dim > 0`).
    pub fn rotation_block_size(head_dim: usize) -> usize {
        let padded = Self::RotatedQ4_0.padded_head_dim(head_dim);
        if padded == 0 {
            return QK_Q4_0;
        }
        let max_pow2_divisor = 1usize << padded.trailing_zeros();
        max_pow2_divisor.clamp(QK_Q4_0, MAX_ROTATION_BLOCK_SIZE)
    }

    /// Minimum `f32` scratch slice length needed for zero-allocation decode
    /// operations (`dot_q_k_head` / `axpy_v_head`) on heads of width `head_dim`.
    pub fn required_scratch_len(self, head_dim: usize) -> usize {
        match self {
            Self::F32 => 0,
            Self::F16 => head_dim,
            Self::Q8_0 => {
                if head_dim.is_multiple_of(QK_Q8_0) {
                    0
                } else {
                    self.padded_head_dim(head_dim)
                }
            }
            Self::RotatedQ4_0 => self.padded_head_dim(head_dim),
        }
    }
}

impl fmt::Display for KvPrecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// ============================================================================
// Per-Layer Topology Specification
// ============================================================================

/// Cache storage topology for a single model layer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LayerCacheKind {
    /// Standard full-context grouped-query or multi-head attention with lazy
    /// paged KV growth up to `max_context`.
    FullAttention {
        /// Number of KV heads per token.
        n_kv_heads: usize,
        /// Per-head vector dimension.
        head_dim: usize,
    },
    /// Sliding-window attention backed by a fixed-capacity ring buffer storing
    /// at most `window_size` tokens (`slot = pos % window_size`).
    SlidingWindowAttention {
        /// Number of KV heads per token.
        n_kv_heads: usize,
        /// Per-head vector dimension.
        head_dim: usize,
        /// Maximum number of most recent tokens retained in the ring buffer.
        window_size: usize,
    },
    /// Fixed causal depthwise convolution ring buffer storing `kernel_len - 1`
    /// previous feature vectors (e.g. LFM3 `ShortConv`).
    ShortConv {
        /// Feature width per step.
        channels: usize,
        /// Total causal convolution kernel length (retains `kernel_len - 1`
        /// past vectors).
        kernel_len: usize,
    },
    /// Fixed recurrent matrix state `[num_v_heads, key_dim, val_dim]` plus a
    /// causal conv1d ring buffer for Qwen3.5 / Ternary-Bonsai-2.5-27B
    /// `GatedDeltaNet` layers.
    GatedDeltaNet {
        /// Causal conv1d channel width (`Q + K + V` projection channels).
        conv_channels: usize,
        /// Causal conv1d kernel length (retains `conv_kernel - 1` past steps).
        conv_kernel: usize,
        /// Number of recurrent value heads.
        num_v_heads: usize,
        /// Key state dimension per value head.
        key_dim: usize,
        /// Value dimension per value head.
        val_dim: usize,
    },
}

impl LayerCacheKind {
    /// Whether this layer stores paged Key/Value attention caches.
    pub fn is_attention(&self) -> bool {
        matches!(
            self,
            Self::FullAttention { .. } | Self::SlidingWindowAttention { .. }
        )
    }

    /// Whether this layer uses a fixed-cap sliding-window ring buffer.
    pub fn is_sliding_window(&self) -> bool {
        matches!(self, Self::SlidingWindowAttention { .. })
    }

    /// Whether this layer holds fixed recurrent (`ShortConv` or
    /// `GatedDeltaNet`) state rather than token-indexed KV pages.
    pub fn is_recurrent(&self) -> bool {
        matches!(self, Self::ShortConv { .. } | Self::GatedDeltaNet { .. })
    }

    /// Worst-case KV-cache bytes required for this layer at `precision` and
    /// `context_len` tokens (returns `0` for recurrent layers).
    pub fn max_kv_bytes(&self, precision: KvPrecision, context_len: usize) -> u64 {
        match *self {
            Self::FullAttention {
                n_kv_heads,
                head_dim,
            } => kv_token_bytes_u64(n_kv_heads, head_dim, precision)
                .saturating_mul(context_len as u64),
            Self::SlidingWindowAttention {
                n_kv_heads,
                head_dim,
                window_size,
            } => kv_token_bytes_u64(n_kv_heads, head_dim, precision)
                .saturating_mul(window_size.min(context_len) as u64),
            Self::ShortConv { .. } | Self::GatedDeltaNet { .. } => 0,
        }
    }

    /// Fixed recurrent-state bytes required for this layer (returns `0` for
    /// attention layers).
    pub fn recurrent_bytes(&self) -> u64 {
        match *self {
            Self::ShortConv {
                channels,
                kernel_len,
            } => (kernel_len.saturating_sub(1) as u64)
                .saturating_mul(channels as u64)
                .saturating_mul(4),
            Self::GatedDeltaNet {
                conv_channels,
                conv_kernel,
                num_v_heads,
                key_dim,
                val_dim,
            } => {
                let conv = (conv_kernel.saturating_sub(1) as u64)
                    .saturating_mul(conv_channels as u64)
                    .saturating_mul(4);
                let matrix = (num_v_heads as u64)
                    .saturating_mul(key_dim as u64)
                    .saturating_mul(val_dim as u64)
                    .saturating_mul(4);
                conv.saturating_add(matrix)
            }
            Self::FullAttention { .. } | Self::SlidingWindowAttention { .. } => 0,
        }
    }
}

/// Per-layer cache specification within a [`KvCache`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KvLayerSpec {
    /// Logical layer index in the model topology.
    pub layer_idx: usize,
    /// Cache storage kind and tensor dimensions for this layer.
    pub kind: LayerCacheKind,
}

impl KvLayerSpec {
    /// Create a layer specification with an explicit [`LayerCacheKind`].
    pub fn new(layer_idx: usize, kind: LayerCacheKind) -> Self {
        Self { layer_idx, kind }
    }

    /// Create a [`LayerCacheKind::FullAttention`] layer specification.
    pub fn full_attention(layer_idx: usize, n_kv_heads: usize, head_dim: usize) -> Self {
        Self {
            layer_idx,
            kind: LayerCacheKind::FullAttention {
                n_kv_heads,
                head_dim,
            },
        }
    }

    /// Create a [`LayerCacheKind::SlidingWindowAttention`] layer specification.
    pub fn sliding_window(
        layer_idx: usize,
        n_kv_heads: usize,
        head_dim: usize,
        window_size: usize,
    ) -> Self {
        Self {
            layer_idx,
            kind: LayerCacheKind::SlidingWindowAttention {
                n_kv_heads,
                head_dim,
                window_size,
            },
        }
    }

    /// Create a [`LayerCacheKind::ShortConv`] layer specification.
    pub fn short_conv(layer_idx: usize, channels: usize, kernel_len: usize) -> Self {
        Self {
            layer_idx,
            kind: LayerCacheKind::ShortConv {
                channels,
                kernel_len,
            },
        }
    }

    /// Create a [`LayerCacheKind::GatedDeltaNet`] layer specification.
    pub fn gated_delta_net(
        layer_idx: usize,
        conv_channels: usize,
        conv_kernel: usize,
        num_v_heads: usize,
        key_dim: usize,
        val_dim: usize,
    ) -> Self {
        Self {
            layer_idx,
            kind: LayerCacheKind::GatedDeltaNet {
                conv_channels,
                conv_kernel,
                num_v_heads,
                key_dim,
                val_dim,
            },
        }
    }
}

#[inline]
fn kv_token_bytes_u64(n_kv_heads: usize, head_dim: usize, precision: KvPrecision) -> u64 {
    2u64.saturating_mul(n_kv_heads as u64)
        .saturating_mul(precision.bytes_per_head_vec(head_dim) as u64)
}

// ============================================================================
// Fixed Recurrent States (ShortConv & GatedDeltaNet)
// ============================================================================

/// Fixed-size causal 1D convolution ring buffer storing the last
/// `kernel_len - 1` feature vectors in FP32.
#[derive(Debug, Clone)]
pub struct ShortConvState {
    channels: usize,
    kernel_len: usize,
    history_len: usize,
    buf: Vec<f32>,
    cursor: usize,
}

impl ShortConvState {
    /// Allocate a zero-initialized causal ring buffer for `channels` width and
    /// `kernel_len` taps (stores `kernel_len.saturating_sub(1)` past vectors).
    pub fn new(channels: usize, kernel_len: usize) -> Result<Self> {
        ensure!(channels > 0, "ShortConv channels must be > 0");
        ensure!(kernel_len > 0, "ShortConv kernel_len must be > 0");
        let history_len = kernel_len.saturating_sub(1);
        let total = history_len
            .checked_mul(channels)
            .ok_or_else(|| anyhow::anyhow!("ShortConv buffer dimensions overflow usize"))?;
        Ok(Self {
            channels,
            kernel_len,
            history_len,
            buf: vec![0.0f32; total],
            cursor: 0,
        })
    }

    /// Feature channel count per step.
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Convolution kernel length (`history_len + 1`).
    pub fn kernel_len(&self) -> usize {
        self.kernel_len
    }

    /// Number of past feature vectors retained in the ring buffer.
    pub fn history_len(&self) -> usize {
        self.history_len
    }

    /// Current ring write cursor (`0..history_len`, or `0` when
    /// `history_len == 0`).
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// Heap bytes allocated for the ring buffer.
    pub fn allocated_bytes(&self) -> usize {
        self.buf.len().saturating_mul(std::mem::size_of::<f32>())
    }

    /// Raw ring buffer backing slice of length `history_len * channels`.
    pub fn as_slice(&self) -> &[f32] {
        &self.buf
    }

    /// Mutable raw ring buffer backing slice of length `history_len * channels`.
    pub fn as_mut_slice(&mut self) -> &mut [f32] {
        &mut self.buf
    }

    /// Zero all buffered history vectors and reset the ring cursor to `0`.
    pub fn reset(&mut self) {
        self.buf.fill(0.0);
        self.cursor = 0;
    }

    /// Push the latest feature vector (`len == channels`) into the ring buffer,
    /// evicting the oldest retained step in `O(channels)` time with zero
    /// shifting or heap allocation.
    pub fn push(&mut self, input: &[f32]) -> Result<()> {
        ensure!(
            input.len() == self.channels,
            "ShortConv push width {} does not match channels {}",
            input.len(),
            self.channels
        );
        if self.history_len == 0 {
            return Ok(());
        }
        let off = self.cursor * self.channels;
        self.buf[off..off + self.channels].copy_from_slice(input);
        self.cursor = (self.cursor + 1) % self.history_len;
        Ok(())
    }

    /// Read the vector pushed `lag` steps ago (`lag = 1` is the most recently
    /// pushed vector; `lag = history_len` is the oldest retained vector).
    pub fn history_lag(&self, lag: usize) -> Result<&[f32]> {
        ensure!(
            lag >= 1 && lag <= self.history_len,
            "ShortConv lag {lag} out of range 1..={}",
            self.history_len
        );
        let slot = (self.cursor + self.history_len - lag) % self.history_len;
        let off = slot * self.channels;
        Ok(&self.buf[off..off + self.channels])
    }

    /// Mutably borrow the vector pushed `lag` steps ago (`1..=history_len`).
    pub fn history_lag_mut(&mut self, lag: usize) -> Result<&mut [f32]> {
        ensure!(
            lag >= 1 && lag <= self.history_len,
            "ShortConv lag {lag} out of range 1..={}",
            self.history_len
        );
        let slot = (self.cursor + self.history_len - lag) % self.history_len;
        let off = slot * self.channels;
        Ok(&mut self.buf[off..off + self.channels])
    }
}

/// Fixed-size recurrent matrix state (`[num_v_heads, key_dim, val_dim]`) plus
/// causal 1D convolution ring buffer for Qwen3.5 / Bonsai-27B `GatedDeltaNet`
/// linear-attention layers.
#[derive(Debug, Clone)]
pub struct GatedDeltaNetState {
    conv: ShortConvState,
    num_v_heads: usize,
    key_dim: usize,
    val_dim: usize,
    recurrent: Vec<f32>,
}

impl GatedDeltaNetState {
    /// Allocate zero-initialized recurrent matrix and conv1d ring buffers.
    pub fn new(
        conv_channels: usize,
        conv_kernel: usize,
        num_v_heads: usize,
        key_dim: usize,
        val_dim: usize,
    ) -> Result<Self> {
        ensure!(num_v_heads > 0, "GatedDeltaNet num_v_heads must be > 0");
        ensure!(key_dim > 0, "GatedDeltaNet key_dim must be > 0");
        ensure!(val_dim > 0, "GatedDeltaNet val_dim must be > 0");
        let conv = ShortConvState::new(conv_channels, conv_kernel)?;
        let total = num_v_heads
            .checked_mul(key_dim)
            .and_then(|n| n.checked_mul(val_dim))
            .ok_or_else(|| anyhow::anyhow!("GatedDeltaNet state dimensions overflow usize"))?;
        Ok(Self {
            conv,
            num_v_heads,
            key_dim,
            val_dim,
            recurrent: vec![0.0f32; total],
        })
    }

    /// Borrow the causal conv1d ring buffer.
    pub fn conv(&self) -> &ShortConvState {
        &self.conv
    }

    /// Mutably borrow the causal conv1d ring buffer.
    pub fn conv_mut(&mut self) -> &mut ShortConvState {
        &mut self.conv
    }

    /// Number of recurrent value heads.
    pub fn num_v_heads(&self) -> usize {
        self.num_v_heads
    }

    /// Key dimension per recurrent head.
    pub fn key_dim(&self) -> usize {
        self.key_dim
    }

    /// Value dimension per recurrent head.
    pub fn val_dim(&self) -> usize {
        self.val_dim
    }

    /// Flattened recurrent matrix slice (`num_v_heads * key_dim * val_dim`).
    pub fn state_slice(&self) -> &[f32] {
        &self.recurrent
    }

    /// Mutable flattened recurrent matrix slice.
    pub fn state_slice_mut(&mut self) -> &mut [f32] {
        &mut self.recurrent
    }

    /// Borrow one head's `[key_dim, val_dim]` state matrix slice.
    pub fn head_state(&self, v_head: usize) -> Result<&[f32]> {
        ensure!(
            v_head < self.num_v_heads,
            "GatedDeltaNet v_head {v_head} out of bounds (num_v_heads = {})",
            self.num_v_heads
        );
        let stride = self.key_dim * self.val_dim;
        let off = v_head * stride;
        Ok(&self.recurrent[off..off + stride])
    }

    /// Mutably borrow one head's `[key_dim, val_dim]` state matrix slice.
    pub fn head_state_mut(&mut self, v_head: usize) -> Result<&mut [f32]> {
        ensure!(
            v_head < self.num_v_heads,
            "GatedDeltaNet v_head {v_head} out of bounds (num_v_heads = {})",
            self.num_v_heads
        );
        let stride = self.key_dim * self.val_dim;
        let off = v_head * stride;
        Ok(&mut self.recurrent[off..off + stride])
    }

    /// Total heap bytes allocated across both the recurrent matrix and conv1d
    /// ring buffer.
    pub fn allocated_bytes(&self) -> usize {
        self.conv.allocated_bytes().saturating_add(
            self.recurrent
                .len()
                .saturating_mul(std::mem::size_of::<f32>()),
        )
    }

    /// Zero both the recurrent matrix state and the causal conv1d ring buffer.
    pub fn reset(&mut self) {
        self.recurrent.fill(0.0);
        self.conv.reset();
    }
}

// ============================================================================
// Lazy Paged Attention KV Storage
// ============================================================================

#[derive(Debug, Clone)]
enum KvPageData {
    F32 { k: Vec<f32>, v: Vec<f32> },
    F16 { k: Vec<u16>, v: Vec<u16> },
    Bytes { k: Vec<u8>, v: Vec<u8> },
}

/// Single lazily allocated page of Key and Value token slots for one attention
/// layer.
#[derive(Debug, Clone)]
pub struct KvPage {
    token_capacity: usize,
    n_kv_heads: usize,
    head_stride: usize,
    data: KvPageData,
}

impl KvPage {
    /// Allocate a zero-initialized page holding `token_capacity` token slots.
    pub fn new(
        token_capacity: usize,
        n_kv_heads: usize,
        head_dim: usize,
        precision: KvPrecision,
    ) -> Result<Self> {
        let slots = token_capacity
            .checked_mul(n_kv_heads)
            .ok_or_else(|| anyhow::anyhow!("KvPage token_capacity * n_kv_heads overflow"))?;
        let (head_stride, data) = match precision {
            KvPrecision::F32 => {
                let total = slots
                    .checked_mul(head_dim)
                    .ok_or_else(|| anyhow::anyhow!("KvPage F32 allocation size overflow"))?;
                (
                    head_dim,
                    KvPageData::F32 {
                        k: vec![0.0f32; total],
                        v: vec![0.0f32; total],
                    },
                )
            }
            KvPrecision::F16 => {
                let total = slots
                    .checked_mul(head_dim)
                    .ok_or_else(|| anyhow::anyhow!("KvPage F16 allocation size overflow"))?;
                (
                    head_dim,
                    KvPageData::F16 {
                        k: vec![0u16; total],
                        v: vec![0u16; total],
                    },
                )
            }
            KvPrecision::Q8_0 | KvPrecision::RotatedQ4_0 => {
                let bph = precision.bytes_per_head_vec(head_dim);
                let total = slots
                    .checked_mul(bph)
                    .ok_or_else(|| anyhow::anyhow!("KvPage quantized allocation size overflow"))?;
                (
                    bph,
                    KvPageData::Bytes {
                        k: vec![0u8; total],
                        v: vec![0u8; total],
                    },
                )
            }
        };
        Ok(Self {
            token_capacity,
            n_kv_heads,
            head_stride,
            data,
        })
    }

    /// Number of token slots stored in this page.
    pub fn token_capacity(&self) -> usize {
        self.token_capacity
    }

    /// Exact heap bytes allocated by this page's K and V buffers.
    pub fn allocated_bytes(&self) -> usize {
        match &self.data {
            KvPageData::F32 { k, v } => k
                .len()
                .saturating_add(v.len())
                .saturating_mul(std::mem::size_of::<f32>()),
            KvPageData::F16 { k, v } => k
                .len()
                .saturating_add(v.len())
                .saturating_mul(std::mem::size_of::<u16>()),
            KvPageData::Bytes { k, v } => k.len().saturating_add(v.len()),
        }
    }

    #[inline]
    fn head_range(&self, token_in_page: usize, kv_head: usize) -> Range<usize> {
        let start = (token_in_page * self.n_kv_heads + kv_head) * self.head_stride;
        start..start + self.head_stride
    }

    fn copy_from(&mut self, src: &Self) -> bool {
        if self.token_capacity != src.token_capacity
            || self.n_kv_heads != src.n_kv_heads
            || self.head_stride != src.head_stride
        {
            return false;
        }
        match (&mut self.data, &src.data) {
            (KvPageData::F32 { k: dk, v: dv }, KvPageData::F32 { k: sk, v: sv })
                if dk.len() == sk.len() && dv.len() == sv.len() =>
            {
                dk.copy_from_slice(sk);
                dv.copy_from_slice(sv);
                true
            }
            (KvPageData::F16 { k: dk, v: dv }, KvPageData::F16 { k: sk, v: sv })
                if dk.len() == sk.len() && dv.len() == sv.len() =>
            {
                dk.copy_from_slice(sk);
                dv.copy_from_slice(sv);
                true
            }
            (KvPageData::Bytes { k: dk, v: dv }, KvPageData::Bytes { k: sk, v: sv })
                if dk.len() == sk.len() && dv.len() == sv.len() =>
            {
                dk.copy_from_slice(sk);
                dv.copy_from_slice(sv);
                true
            }
            _ => false,
        }
    }
}

/// Lazily paged Key/Value cache for a single full-attention or sliding-window
/// attention layer.
#[derive(Debug, Clone)]
pub struct PagedKvLayer {
    n_kv_heads: usize,
    head_dim: usize,
    padded_head_dim: usize,
    rot_block_size: usize,
    max_context: usize,
    window_size: Option<usize>,
    slot_capacity: usize,
    precision: KvPrecision,
    page_tokens: usize,
    pages: Vec<KvPage>,
    tokens_written: usize,
    evicted_before: usize,
    /// Reusable scratch buffer allocated only when `precision == RotatedQ4_0`
    /// and `padded_head_dim > STACK_HEAD_SCRATCH_CAP`, keeping `append_kv`
    /// allocation-free for arbitrarily large head dimensions.
    large_encode_scratch: Vec<f32>,
}

impl PagedKvLayer {
    /// Create a new lazily paged attention KV layer with zero initially
    /// allocated pages.
    pub fn new(
        n_kv_heads: usize,
        head_dim: usize,
        max_context: usize,
        window_size: Option<usize>,
        precision: KvPrecision,
        page_tokens: usize,
    ) -> Result<Self> {
        ensure!(n_kv_heads > 0, "n_kv_heads must be > 0");
        ensure!(head_dim > 0, "head_dim must be > 0");
        ensure!(max_context > 0, "max_context must be > 0");
        ensure!(page_tokens > 0, "page_tokens must be > 0");
        ensure!(
            n_kv_heads.checked_mul(head_dim).is_some(),
            "n_kv_heads * head_dim overflows usize"
        );
        if let Some(w) = window_size {
            ensure!(w > 0, "sliding window_size must be > 0");
        }
        let slot_capacity = match window_size {
            Some(w) => w.min(max_context),
            None => max_context,
        };
        let padded_head_dim = precision.padded_head_dim(head_dim);
        let rot_block_size = KvPrecision::rotation_block_size(head_dim);
        let large_encode_scratch =
            if precision == KvPrecision::RotatedQ4_0 && padded_head_dim > STACK_HEAD_SCRATCH_CAP {
                vec![0.0f32; padded_head_dim]
            } else {
                Vec::new()
            };
        Ok(Self {
            n_kv_heads,
            head_dim,
            padded_head_dim,
            rot_block_size,
            max_context,
            window_size,
            slot_capacity,
            precision,
            page_tokens,
            pages: Vec::new(),
            tokens_written: 0,
            evicted_before: 0,
            large_encode_scratch,
        })
    }

    /// Number of KV heads per token.
    pub fn n_kv_heads(&self) -> usize {
        self.n_kv_heads
    }

    /// Logical head dimension.
    pub fn head_dim(&self) -> usize {
        self.head_dim
    }

    /// Block-aligned internal head dimension.
    pub fn padded_head_dim(&self) -> usize {
        self.padded_head_dim
    }

    /// Normalized Sylvester FWHT rotation block size used when
    /// `self.precision() == KvPrecision::RotatedQ4_0`.
    pub fn rot_block_size(&self) -> usize {
        self.rot_block_size
    }

    /// Configured maximum context length.
    pub fn max_context(&self) -> usize {
        self.max_context
    }

    /// Sliding window size, or `None` for full-context attention.
    pub fn window_size(&self) -> Option<usize> {
        self.window_size
    }

    /// Maximum physical token slots this layer will ever allocate
    /// (`min(window_size, max_context)` for SWA, `max_context` for full).
    pub fn slot_capacity(&self) -> usize {
        self.slot_capacity
    }

    /// Active KV storage precision.
    pub fn precision(&self) -> KvPrecision {
        self.precision
    }

    /// Configured maximum token slots per page.
    pub fn page_tokens(&self) -> usize {
        self.page_tokens
    }

    /// Number of [`KvPage`] allocations currently live in this layer.
    pub fn pages_allocated(&self) -> usize {
        self.pages.len()
    }

    /// Logical token count (`highest_pos + 1`, or truncated length) written to
    /// this layer.
    pub fn tokens_written(&self) -> usize {
        self.tokens_written
    }

    /// Exact heap bytes currently allocated across all resident pages in this
    /// layer.
    pub fn allocated_bytes(&self) -> usize {
        let page_bytes: usize = self.pages.iter().map(KvPage::allocated_bytes).sum();
        let scratch_bytes = self
            .large_encode_scratch
            .len()
            .saturating_mul(std::mem::size_of::<f32>());
        page_bytes.saturating_add(scratch_bytes)
    }

    /// Active attention position range for a sequence of length `seq_len`.
    ///
    /// Returns `0..seq_len` for full attention and
    /// `seq_len.saturating_sub(window)..seq_len` for sliding-window attention
    /// (also excluding positions already overwritten before a `truncate()`).
    pub fn valid_range(&self, seq_len: usize) -> Range<usize> {
        match self.window_size {
            None => 0..seq_len,
            Some(window) => {
                let start = seq_len
                    .saturating_sub(window)
                    .max(self.evicted_before)
                    .min(seq_len);
                start..seq_len
            }
        }
    }

    /// Append flattened K and V vectors (`[n_kv_heads * head_dim]`) at logical
    /// token position `pos`, allocating a new [`KvPage`] only when required.
    pub fn append_kv(&mut self, pos: usize, k_heads: &[f32], v_heads: &[f32]) -> Result<()> {
        ensure!(
            pos < self.max_context,
            "KV position {pos} out of bounds for max_context {}",
            self.max_context
        );
        let expected = self.n_kv_heads * self.head_dim;
        ensure!(
            k_heads.len() == expected,
            "k_heads length {} does not match n_kv_heads * head_dim ({expected})",
            k_heads.len()
        );
        ensure!(
            v_heads.len() == expected,
            "v_heads length {} does not match n_kv_heads * head_dim ({expected})",
            v_heads.len()
        );

        let slot = self.physical_slot(pos);
        let page_idx = slot / self.page_tokens;
        let tok_in_page = slot % self.page_tokens;
        self.ensure_page_allocated(page_idx)?;

        let head_dim = self.head_dim;
        let padded_dim = self.padded_head_dim;
        let rot_block = self.rot_block_size;
        let precision = self.precision;
        let page = &mut self.pages[page_idx];

        for h in 0..self.n_kv_heads {
            let src_k = &k_heads[h * head_dim..(h + 1) * head_dim];
            let src_v = &v_heads[h * head_dim..(h + 1) * head_dim];
            let range = page.head_range(tok_in_page, h);

            match &mut page.data {
                KvPageData::F32 { k, v } => {
                    k[range.clone()].copy_from_slice(src_k);
                    v[range].copy_from_slice(src_v);
                }
                KvPageData::F16 { k, v } => {
                    for (dst, &val) in k[range.clone()].iter_mut().zip(src_k.iter()) {
                        *dst = f32_to_f16(val);
                    }
                    for (dst, &val) in v[range].iter_mut().zip(src_v.iter()) {
                        *dst = f32_to_f16(val);
                    }
                }
                KvPageData::Bytes { k, v } => match precision {
                    KvPrecision::Q8_0 => {
                        encode_q8_0_into(src_k, &mut k[range.clone()]);
                        encode_q8_0_into(src_v, &mut v[range]);
                    }
                    KvPrecision::RotatedQ4_0 => {
                        encode_rotated_q4_0_into(
                            src_k,
                            padded_dim,
                            rot_block,
                            &mut self.large_encode_scratch,
                            &mut k[range.clone()],
                        )?;
                        encode_rotated_q4_0_into(
                            src_v,
                            padded_dim,
                            rot_block,
                            &mut self.large_encode_scratch,
                            &mut v[range],
                        )?;
                    }
                    KvPrecision::F32 | KvPrecision::F16 => {
                        unreachable!("typed page storage matches precision")
                    }
                },
            }
        }

        self.tokens_written = self.tokens_written.max(pos + 1);
        if let Some(window) = self.window_size {
            let cap = window.min(self.max_context);
            if pos >= cap {
                self.evicted_before = self.evicted_before.max(pos + 1 - cap);
            }
        }
        Ok(())
    }

    /// Decode a cached Key head vector at `(pos, kv_head)` into `dst` with zero
    /// heap allocation.
    pub fn read_k_head(&self, pos: usize, kv_head: usize, dst: &mut [f32]) -> Result<()> {
        self.read_head(pos, kv_head, true, dst)
    }

    /// Decode a cached Value head vector at `(pos, kv_head)` into `dst` with
    /// zero heap allocation.
    pub fn read_v_head(&self, pos: usize, kv_head: usize, dst: &mut [f32]) -> Result<()> {
        self.read_head(pos, kv_head, false, dst)
    }

    /// Fused dot product between query vector `q_head` and cached Key vector
    /// `(pos, kv_head)` with zero heap allocation.
    ///
    /// - `F32`: calls [`dot_f32_slice`] directly on the cached slice.
    /// - `Q8_0`: calls [`vec_dot_q8_0_f32`] directly on packed blocks without
    ///   materializing a full FP32 head buffer.
    /// - `F16` / `RotatedQ4_0`: decodes into caller-supplied `scratch` (or a
    ///   stack buffer for padded widths `<= 512`) and delegates to
    ///   [`dot_f32_slice`].
    pub fn dot_q_k_head(
        &self,
        pos: usize,
        kv_head: usize,
        q_head: &[f32],
        scratch: &mut [f32],
        isa: CpuIsa,
    ) -> Result<f32> {
        ensure!(
            q_head.len() == self.head_dim,
            "q_head length {} does not match head_dim {}",
            q_head.len(),
            self.head_dim
        );
        let (page, range) = self.locate_head(pos, kv_head)?;

        match &page.data {
            KvPageData::F32 { k, .. } => Ok(dot_f32_slice(q_head, &k[range], isa)),
            KvPageData::F16 { k, .. } => {
                ensure!(
                    scratch.len() >= self.head_dim,
                    "scratch length {} is smaller than head_dim {} for F16 dot_q_k_head",
                    scratch.len(),
                    self.head_dim
                );
                let buf = &mut scratch[..self.head_dim];
                for (dst, &bits) in buf.iter_mut().zip(k[range].iter()) {
                    *dst = f16_to_f32(bits);
                }
                Ok(dot_f32_slice(q_head, buf, isa))
            }
            KvPageData::Bytes { k, .. } => match self.precision {
                KvPrecision::Q8_0 => {
                    let packed = &k[range];
                    if self.head_dim.is_multiple_of(QK_Q8_0) {
                        vec_dot_q8_0_f32(packed, q_head, isa)
                    } else if scratch.len() >= self.padded_head_dim {
                        let q_pad = &mut scratch[..self.padded_head_dim];
                        q_pad[..self.head_dim].copy_from_slice(q_head);
                        q_pad[self.head_dim..].fill(0.0);
                        vec_dot_q8_0_f32(packed, q_pad, isa)
                    } else if self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP {
                        let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                        let q_pad = &mut stack[..self.padded_head_dim];
                        q_pad[..self.head_dim].copy_from_slice(q_head);
                        vec_dot_q8_0_f32(packed, q_pad, isa)
                    } else {
                        bail!(
                            "scratch length {} is smaller than padded_head_dim {} for non-aligned Q8_0 dot_q_k_head",
                            scratch.len(),
                            self.padded_head_dim
                        );
                    }
                }
                KvPrecision::RotatedQ4_0 => {
                    let packed = &k[range];
                    if scratch.len() >= self.padded_head_dim {
                        let buf = &mut scratch[..self.padded_head_dim];
                        decode_rotated_q4_0_padded(packed, self.rot_block_size, buf)?;
                        Ok(dot_f32_slice(q_head, &buf[..self.head_dim], isa))
                    } else if scratch.len() >= self.head_dim
                        && self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP
                    {
                        let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                        let buf = &mut stack[..self.padded_head_dim];
                        decode_rotated_q4_0_padded(packed, self.rot_block_size, buf)?;
                        Ok(dot_f32_slice(q_head, &buf[..self.head_dim], isa))
                    } else {
                        bail!(
                            "scratch length {} is smaller than padded_head_dim {} for RotatedQ4_0 dot_q_k_head",
                            scratch.len(),
                            self.padded_head_dim
                        );
                    }
                }
                KvPrecision::F32 | KvPrecision::F16 => {
                    unreachable!("typed page storage matches precision")
                }
            },
        }
    }

    /// Fused weighted Value accumulation (`out[i] += weight * V[pos, kv_head][i]`)
    /// with zero heap allocation.
    pub fn axpy_v_head(
        &self,
        pos: usize,
        kv_head: usize,
        weight: f32,
        out: &mut [f32],
        scratch: &mut [f32],
    ) -> Result<()> {
        ensure!(
            out.len() == self.head_dim,
            "out length {} does not match head_dim {}",
            out.len(),
            self.head_dim
        );
        let (page, range) = self.locate_head(pos, kv_head)?;
        if weight == 0.0 {
            return Ok(());
        }

        match &page.data {
            KvPageData::F32 { v, .. } => {
                for (o, &val) in out.iter_mut().zip(v[range].iter()) {
                    *o += weight * val;
                }
                Ok(())
            }
            KvPageData::F16 { v, .. } => {
                for (o, &bits) in out.iter_mut().zip(v[range].iter()) {
                    *o += weight * f16_to_f32(bits);
                }
                Ok(())
            }
            KvPageData::Bytes { v, .. } => match self.precision {
                KvPrecision::Q8_0 => {
                    let packed = &v[range];
                    let n_blocks = packed.len() / BYTES_Q8_0;
                    let mut deq = [0.0f32; QK_Q8_0];
                    for b in 0..n_blocks {
                        let blk: &[u8; BYTES_Q8_0] = packed[b * BYTES_Q8_0..(b + 1) * BYTES_Q8_0]
                            .try_into()
                            .expect("exact Q8_0 block slice");
                        dequantize_q8_0_block(blk, &mut deq);
                        let start = b * QK_Q8_0;
                        let end = (start + QK_Q8_0).min(self.head_dim);
                        for (o, &val) in out[start..end].iter_mut().zip(deq.iter()) {
                            *o += weight * val;
                        }
                    }
                    Ok(())
                }
                KvPrecision::RotatedQ4_0 => {
                    let packed = &v[range];
                    if scratch.len() >= self.padded_head_dim {
                        let buf = &mut scratch[..self.padded_head_dim];
                        decode_rotated_q4_0_padded(packed, self.rot_block_size, buf)?;
                        for (o, &val) in out.iter_mut().zip(buf[..self.head_dim].iter()) {
                            *o += weight * val;
                        }
                        Ok(())
                    } else if self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP {
                        let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                        let buf = &mut stack[..self.padded_head_dim];
                        decode_rotated_q4_0_padded(packed, self.rot_block_size, buf)?;
                        for (o, &val) in out.iter_mut().zip(buf[..self.head_dim].iter()) {
                            *o += weight * val;
                        }
                        Ok(())
                    } else {
                        bail!(
                            "scratch length {} is smaller than padded_head_dim {} for RotatedQ4_0 axpy_v_head",
                            scratch.len(),
                            self.padded_head_dim
                        );
                    }
                }
                KvPrecision::F32 | KvPrecision::F16 => {
                    unreachable!("typed page storage matches precision")
                }
            },
        }
    }

    /// Direct rotated-domain dot product `<q_rot, k_rot>` for
    /// [`KvPrecision::RotatedQ4_0`], executed directly on packed `Q4_0` bytes
    /// via [`vec_dot_q4_0_f32`] with zero inverse FWHT and zero intermediate
    /// dequantization buffer.
    ///
    /// Callers must zero-pad `q_head` to [`Self::padded_head_dim`] and apply
    /// [`fwht_normalized_inplace`] once with [`Self::rot_block_size`] before
    /// reusing `q_rot_padded` across cached token positions.
    pub fn dot_q_k_rotated_head(
        &self,
        pos: usize,
        kv_head: usize,
        q_rot_padded: &[f32],
        isa: CpuIsa,
    ) -> Result<f32> {
        ensure!(
            self.precision == KvPrecision::RotatedQ4_0,
            "dot_q_k_rotated_head requires KvPrecision::RotatedQ4_0, got {}",
            self.precision
        );
        ensure!(
            q_rot_padded.len() == self.padded_head_dim,
            "q_rot_padded length {} does not match padded_head_dim {}",
            q_rot_padded.len(),
            self.padded_head_dim
        );
        let (page, range) = self.locate_head(pos, kv_head)?;
        match &page.data {
            KvPageData::Bytes { k, .. } => vec_dot_q4_0_f32(&k[range], q_rot_padded, isa),
            KvPageData::F32 { .. } | KvPageData::F16 { .. } => {
                unreachable!("typed page storage matches precision")
            }
        }
    }

    /// Direct rotated-domain weighted Value accumulation
    /// (`out_rot_padded[i] += weight * v_rot[i]`) for
    /// [`KvPrecision::RotatedQ4_0`], executed directly from packed `Q4_0` bytes
    /// via [`axpy_q4_0_f32`] with zero per-token inverse FWHT.
    pub fn axpy_v_rotated_head(
        &self,
        pos: usize,
        kv_head: usize,
        weight: f32,
        out_rot_padded: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        ensure!(
            self.precision == KvPrecision::RotatedQ4_0,
            "axpy_v_rotated_head requires KvPrecision::RotatedQ4_0, got {}",
            self.precision
        );
        ensure!(
            out_rot_padded.len() == self.padded_head_dim,
            "out_rot_padded length {} does not match padded_head_dim {}",
            out_rot_padded.len(),
            self.padded_head_dim
        );
        let (page, range) = self.locate_head(pos, kv_head)?;
        if weight == 0.0 {
            return Ok(());
        }
        match &page.data {
            KvPageData::Bytes { v, .. } => axpy_q4_0_f32(&v[range], weight, out_rot_padded, isa),
            KvPageData::F32 { .. } | KvPageData::F16 { .. } => {
                unreachable!("typed page storage matches precision")
            }
        }
    }

    /// True FlashAttention-2 streaming online-softmax attention across
    /// `valid_range` with `O(1)` working memory (zero `O(seq_len)` score
    /// allocation) and `O(1)` FWHT rotations for [`KvPrecision::RotatedQ4_0`].
    ///
    /// - Supports optional Gemma3-style logit soft-capping via
    ///   `attn_logit_softcap` (`Some(cap)` with `cap > 0.0` computes
    ///   `(s / cap).tanh() * cap`).
    /// - For [`KvPrecision::RotatedQ4_0`], pads and rotates `q_head` **once**
    ///   before the token loop, runs fused SIMD [`vec_dot_q4_0_f32`] and
    ///   [`axpy_q4_0_f32`] directly on packed `Q4_0` bytes in the rotated
    ///   domain, and applies **one** single inverse FWHT after normalizing.
    /// - Zero heap allocation for all head dimensions with
    ///   `padded_head_dim <= 512` (and for larger head dimensions when
    ///   `scratch.len() >= 2 * padded_head_dim`).
    #[allow(clippy::too_many_arguments)]
    pub fn flash_attention_head(
        &self,
        valid_range: Range<usize>,
        kv_head: usize,
        q_head: &[f32],
        scale: f32,
        attn_logit_softcap: Option<f32>,
        out_head: &mut [f32],
        scratch: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        ensure!(
            kv_head < self.n_kv_heads,
            "kv_head {kv_head} out of bounds (n_kv_heads = {})",
            self.n_kv_heads
        );
        ensure!(
            q_head.len() == self.head_dim,
            "q_head length {} does not match head_dim {}",
            q_head.len(),
            self.head_dim
        );
        ensure!(
            out_head.len() == self.head_dim,
            "out_head length {} does not match head_dim {}",
            out_head.len(),
            self.head_dim
        );
        if valid_range.is_empty() {
            out_head.fill(0.0);
            return Ok(());
        }
        let cached_valid = self.valid_range(self.tokens_written);
        ensure!(
            valid_range.start >= cached_valid.start && valid_range.end <= cached_valid.end,
            "flash_attention_head range {}..{} outside valid range {}..{}",
            valid_range.start,
            valid_range.end,
            cached_valid.start,
            cached_valid.end
        );

        let softcap = attn_logit_softcap.filter(|&cap| cap > 0.0);
        match self.precision {
            KvPrecision::F32 => self.flash_attention_f32(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                isa,
            ),
            KvPrecision::F16 => self.flash_attention_f16(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                isa,
            ),
            KvPrecision::Q8_0 => self.flash_attention_q8_0(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                scratch,
                isa,
            ),
            KvPrecision::RotatedQ4_0 => self.flash_attention_rotated_q4_0(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                scratch,
                isa,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn flash_attention_f32(
        &self,
        valid_range: Range<usize>,
        kv_head: usize,
        q_head: &[f32],
        scale: f32,
        softcap: Option<f32>,
        out_head: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        out_head.fill(0.0);
        let mut m_max = f32::NEG_INFINITY;
        let mut l_sum = 0.0f32;
        let mut cur = valid_range.start;
        let end = valid_range.end;

        while cur < end {
            let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
            let KvPageData::F32 { k, v } = &page.data else {
                unreachable!("typed page storage matches precision");
            };
            let head_stride = page.head_stride;
            let tok_stride = page.n_kv_heads * head_stride;
            let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;

            for _ in 0..run_len {
                let k_slice = &k[off..off + head_stride];
                let v_slice = &v[off..off + head_stride];
                let s = apply_logit_softcap(dot_f32_slice(q_head, k_slice, isa) * scale, softcap);
                if s > m_max {
                    if l_sum > 0.0 {
                        let alpha = (m_max - s).exp();
                        if alpha == 0.0 {
                            out_head.copy_from_slice(v_slice);
                        } else {
                            axpby_f32_slice(out_head, alpha, v_slice, 1.0, isa);
                        }
                        l_sum = l_sum * alpha + 1.0;
                    } else {
                        out_head.copy_from_slice(v_slice);
                        l_sum = 1.0;
                    }
                    m_max = s;
                } else if s.is_finite() || m_max.is_finite() {
                    let w = (s - m_max).exp();
                    if w > 0.0 {
                        l_sum += w;
                        axpy_f32_slice(out_head, v_slice, w, isa);
                    }
                }
                off += tok_stride;
            }
            cur += run_len;
        }

        if l_sum > 0.0 {
            scale_f32_slice(out_head, 1.0 / l_sum, isa);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn flash_attention_f16(
        &self,
        valid_range: Range<usize>,
        kv_head: usize,
        q_head: &[f32],
        scale: f32,
        softcap: Option<f32>,
        out_head: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        out_head.fill(0.0);
        let head_dim = self.head_dim;
        let mut m_max = f32::NEG_INFINITY;
        let mut l_sum = 0.0f32;
        let mut chunk_buf = [0.0f32; 64];
        let mut cur = valid_range.start;
        let end = valid_range.end;

        while cur < end {
            let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
            let KvPageData::F16 { k, v } = &page.data else {
                unreachable!("typed page storage matches precision");
            };
            let head_stride = page.head_stride;
            let tok_stride = page.n_kv_heads * head_stride;
            let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;

            for _ in 0..run_len {
                let k_u16 = &k[off..off + head_stride];
                let v_u16 = &v[off..off + head_stride];

                let mut dot = 0.0f32;
                let mut i = 0usize;
                while i < head_dim {
                    let n = (head_dim - i).min(chunk_buf.len());
                    for (dst, &bits) in chunk_buf[..n].iter_mut().zip(k_u16[i..i + n].iter()) {
                        *dst = f16_to_f32(bits);
                    }
                    dot += dot_f32_slice(&q_head[i..i + n], &chunk_buf[..n], isa);
                    i += n;
                }

                let s = apply_logit_softcap(dot * scale, softcap);
                let weight = if s > m_max {
                    if l_sum > 0.0 {
                        let alpha = (m_max - s).exp();
                        if alpha == 0.0 {
                            out_head.fill(0.0);
                        } else {
                            scale_f32_slice(out_head, alpha, isa);
                        }
                        l_sum = l_sum * alpha + 1.0;
                    } else {
                        l_sum = 1.0;
                    }
                    m_max = s;
                    1.0
                } else if s.is_finite() || m_max.is_finite() {
                    let w = (s - m_max).exp();
                    if w > 0.0 {
                        l_sum += w;
                    }
                    w
                } else {
                    0.0
                };

                if weight > 0.0 {
                    let mut j = 0usize;
                    while j < head_dim {
                        let n = (head_dim - j).min(chunk_buf.len());
                        for (dst, &bits) in chunk_buf[..n].iter_mut().zip(v_u16[j..j + n].iter()) {
                            *dst = f16_to_f32(bits);
                        }
                        axpy_f32_slice(&mut out_head[j..j + n], &chunk_buf[..n], weight, isa);
                        j += n;
                    }
                }
                off += tok_stride;
            }
            cur += run_len;
        }

        if l_sum > 0.0 {
            scale_f32_slice(out_head, 1.0 / l_sum, isa);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn flash_attention_q8_0(
        &self,
        valid_range: Range<usize>,
        kv_head: usize,
        q_head: &[f32],
        scale: f32,
        softcap: Option<f32>,
        out_head: &mut [f32],
        scratch: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        let padded = self.padded_head_dim;
        if self.head_dim == padded {
            return self.flash_attention_q8_0_aligned(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                isa,
            );
        }
        if padded <= STACK_HEAD_SCRATCH_CAP {
            let mut q_stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
            let q_pad = &mut q_stack[..padded];
            q_pad[..self.head_dim].copy_from_slice(q_head);
            self.flash_attention_q8_0_aligned(
                valid_range,
                kv_head,
                q_pad,
                scale,
                softcap,
                out_head,
                isa,
            )
        } else if scratch.len() >= padded {
            let q_pad = &mut scratch[..padded];
            q_pad[..self.head_dim].copy_from_slice(q_head);
            q_pad[self.head_dim..].fill(0.0);
            self.flash_attention_q8_0_aligned(
                valid_range,
                kv_head,
                q_pad,
                scale,
                softcap,
                out_head,
                isa,
            )
        } else {
            let mut q_heap = vec![0.0f32; padded];
            q_heap[..self.head_dim].copy_from_slice(q_head);
            self.flash_attention_q8_0_aligned(
                valid_range,
                kv_head,
                &q_heap,
                scale,
                softcap,
                out_head,
                isa,
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn flash_attention_q8_0_aligned(
        &self,
        valid_range: Range<usize>,
        kv_head: usize,
        q_padded: &[f32],
        scale: f32,
        softcap: Option<f32>,
        out_head: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        out_head.fill(0.0);
        let mut m_max = f32::NEG_INFINITY;
        let mut l_sum = 0.0f32;
        let mut cur = valid_range.start;
        let end = valid_range.end;

        while cur < end {
            let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
            let KvPageData::Bytes { k, v } = &page.data else {
                unreachable!("typed page storage matches precision");
            };
            let head_stride = page.head_stride;
            let tok_stride = page.n_kv_heads * head_stride;
            let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;

            for _ in 0..run_len {
                let dot = vec_dot_q8_0_f32(&k[off..off + head_stride], q_padded, isa)?;
                let s = apply_logit_softcap(dot * scale, softcap);
                if s > m_max {
                    if l_sum > 0.0 {
                        let alpha = (m_max - s).exp();
                        if alpha == 0.0 {
                            out_head.fill(0.0);
                        } else {
                            scale_f32_slice(out_head, alpha, isa);
                        }
                        l_sum = l_sum * alpha + 1.0;
                    } else {
                        l_sum = 1.0;
                    }
                    m_max = s;
                    axpy_q8_0_f32(&v[off..off + head_stride], 1.0, out_head, isa)?;
                } else if s.is_finite() || m_max.is_finite() {
                    let w = (s - m_max).exp();
                    if w > 0.0 {
                        l_sum += w;
                        axpy_q8_0_f32(&v[off..off + head_stride], w, out_head, isa)?;
                    }
                }
                off += tok_stride;
            }
            cur += run_len;
        }

        if l_sum > 0.0 {
            scale_f32_slice(out_head, 1.0 / l_sum, isa);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn flash_attention_rotated_q4_0(
        &self,
        valid_range: Range<usize>,
        kv_head: usize,
        q_head: &[f32],
        scale: f32,
        softcap: Option<f32>,
        out_head: &mut [f32],
        scratch: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        let padded = self.padded_head_dim;
        if padded <= STACK_HEAD_SCRATCH_CAP {
            let mut q_stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
            let mut o_stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
            self.flash_attention_rotated_q4_0_with_bufs(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                &mut q_stack[..padded],
                &mut o_stack[..padded],
                isa,
            )
        } else if scratch.len() >= 2 * padded {
            let (q_rot, rest) = scratch.split_at_mut(padded);
            let out_rot = &mut rest[..padded];
            q_rot[self.head_dim..].fill(0.0);
            out_rot.fill(0.0);
            self.flash_attention_rotated_q4_0_with_bufs(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                q_rot,
                out_rot,
                isa,
            )
        } else {
            let mut heap = vec![0.0f32; 2 * padded];
            let (q_rot, out_rot) = heap.split_at_mut(padded);
            self.flash_attention_rotated_q4_0_with_bufs(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                q_rot,
                out_rot,
                isa,
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn flash_attention_rotated_q4_0_with_bufs(
        &self,
        valid_range: Range<usize>,
        kv_head: usize,
        q_head: &[f32],
        scale: f32,
        softcap: Option<f32>,
        out_head: &mut [f32],
        q_rot: &mut [f32],
        out_rot: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        // Rotate padded query ONCE before the sequence loop (O(1) FWHT).
        q_rot[..self.head_dim].copy_from_slice(q_head);
        fwht_normalized_inplace(q_rot, self.rot_block_size)?;

        let mut m_max = f32::NEG_INFINITY;
        let mut l_sum = 0.0f32;
        let mut cur = valid_range.start;
        let end = valid_range.end;

        while cur < end {
            let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
            let KvPageData::Bytes { k, v } = &page.data else {
                unreachable!("typed page storage matches precision");
            };
            let head_stride = page.head_stride;
            let tok_stride = page.n_kv_heads * head_stride;
            let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;

            for _ in 0..run_len {
                let dot = vec_dot_q4_0_f32(&k[off..off + head_stride], q_rot, isa)?;
                let s = apply_logit_softcap(dot * scale, softcap);
                if s > m_max {
                    if l_sum > 0.0 {
                        let alpha = (m_max - s).exp();
                        if alpha == 0.0 {
                            out_rot.fill(0.0);
                        } else {
                            scale_f32_slice(out_rot, alpha, isa);
                        }
                        l_sum = l_sum * alpha + 1.0;
                    } else {
                        l_sum = 1.0;
                    }
                    m_max = s;
                    axpy_q4_0_f32(&v[off..off + head_stride], 1.0, out_rot, isa)?;
                } else if s.is_finite() || m_max.is_finite() {
                    let w = (s - m_max).exp();
                    if w > 0.0 {
                        l_sum += w;
                        axpy_q4_0_f32(&v[off..off + head_stride], w, out_rot, isa)?;
                    }
                }
                off += tok_stride;
            }
            cur += run_len;
        }

        if l_sum > 0.0 {
            scale_f32_slice(out_rot, 1.0 / l_sum, isa);
            // Apply ONE single inverse FWHT after normalizing the accumulated rotated output.
            fwht_normalized_inplace(out_rot, self.rot_block_size)?;
            out_head.copy_from_slice(&out_rot[..self.head_dim]);
        } else {
            out_head.fill(0.0);
        }
        Ok(())
    }

    #[inline]
    fn locate_page_run(&self, cur: usize, end: usize) -> Result<(&KvPage, usize, usize)> {
        let slot = self.physical_slot(cur);
        let page_idx = slot / self.page_tokens;
        let tok_in_page = slot % self.page_tokens;
        let page = self.pages.get(page_idx).ok_or_else(|| {
            anyhow::anyhow!("KV page {page_idx} not allocated for position {cur}")
        })?;
        ensure!(
            tok_in_page < page.token_capacity(),
            "token offset {tok_in_page} exceeds page capacity {}",
            page.token_capacity()
        );
        let run_len = (end - cur).min(page.token_capacity() - tok_in_page);
        Ok((page, tok_in_page, run_len))
    }

    /// Logically truncate this layer to at most `new_seq_len` tokens in `O(1)`
    /// time without freeing resident pages (call [`Self::shrink_to_fit`] to
    /// reclaim unused pages).
    pub fn truncate(&mut self, new_seq_len: usize) {
        if new_seq_len == 0 {
            self.clear();
            return;
        }
        self.tokens_written = self.tokens_written.min(new_seq_len);
    }

    /// Logically reset this layer to empty in `O(1)` time while keeping
    /// allocated pages warm for reuse.
    pub fn clear(&mut self) {
        self.tokens_written = 0;
        self.evicted_before = 0;
    }

    /// Release all pages beyond the currently active token slots back to the
    /// allocator.
    pub fn shrink_to_fit(&mut self) {
        let needed_pages = self.needed_page_count();
        if self.pages.len() > needed_pages {
            self.pages.truncate(needed_pages);
        }
        self.pages.shrink_to_fit();
    }

    fn needed_page_count(&self) -> usize {
        if self.tokens_written == 0 {
            return 0;
        }
        match self.window_size {
            None => self.tokens_written.div_ceil(self.page_tokens),
            Some(window) => {
                let cap = window.min(self.max_context);
                if self.evicted_before >= self.tokens_written {
                    return 0;
                }
                if self.evicted_before == 0 {
                    return self.tokens_written.min(cap).div_ceil(self.page_tokens);
                }
                // Ring has wrapped at least once: compute highest occupied slot in O(1).
                let start_slot = self.evicted_before % cap;
                let active_len = self.tokens_written - self.evicted_before;
                let max_slot = if start_slot + active_len <= cap {
                    start_slot + active_len - 1
                } else {
                    cap - 1
                };
                (max_slot + 1).div_ceil(self.page_tokens)
            }
        }
    }

    #[inline]
    fn physical_slot(&self, pos: usize) -> usize {
        match self.window_size {
            Some(w) => pos % w.min(self.max_context),
            None => pos,
        }
    }

    fn ensure_page_allocated(&mut self, page_idx: usize) -> Result<()> {
        while self.pages.len() <= page_idx {
            let next_idx = self.pages.len();
            let page_start = next_idx * self.page_tokens;
            let remaining = self.slot_capacity.saturating_sub(page_start);
            ensure!(
                remaining > 0,
                "attempted to allocate KV page {next_idx} past slot_capacity {}",
                self.slot_capacity
            );
            let page_len = self.page_tokens.min(remaining);
            self.pages.push(KvPage::new(
                page_len,
                self.n_kv_heads,
                self.head_dim,
                self.precision,
            )?);
        }
        Ok(())
    }

    fn locate_head(&self, pos: usize, kv_head: usize) -> Result<(&KvPage, Range<usize>)> {
        ensure!(
            kv_head < self.n_kv_heads,
            "kv_head {kv_head} out of bounds (n_kv_heads = {})",
            self.n_kv_heads
        );
        let valid = self.valid_range(self.tokens_written);
        ensure!(
            valid.contains(&pos),
            "KV position {pos} outside valid range {}..{}",
            valid.start,
            valid.end
        );
        let slot = self.physical_slot(pos);
        let page_idx = slot / self.page_tokens;
        let tok_in_page = slot % self.page_tokens;
        let page = self.pages.get(page_idx).ok_or_else(|| {
            anyhow::anyhow!("KV page {page_idx} not allocated for position {pos}")
        })?;
        ensure!(
            tok_in_page < page.token_capacity(),
            "token offset {tok_in_page} exceeds page capacity {}",
            page.token_capacity()
        );
        Ok((page, page.head_range(tok_in_page, kv_head)))
    }

    fn read_head(&self, pos: usize, kv_head: usize, is_key: bool, dst: &mut [f32]) -> Result<()> {
        ensure!(
            dst.len() == self.head_dim,
            "dst length {} does not match head_dim {}",
            dst.len(),
            self.head_dim
        );
        let (page, range) = self.locate_head(pos, kv_head)?;
        match &page.data {
            KvPageData::F32 { k, v } => {
                let src = if is_key { &k[range] } else { &v[range] };
                dst.copy_from_slice(src);
                Ok(())
            }
            KvPageData::F16 { k, v } => {
                let src = if is_key { &k[range] } else { &v[range] };
                for (out, &bits) in dst.iter_mut().zip(src.iter()) {
                    *out = f16_to_f32(bits);
                }
                Ok(())
            }
            KvPageData::Bytes { k, v } => {
                let src = if is_key { &k[range] } else { &v[range] };
                match self.precision {
                    KvPrecision::Q8_0 => {
                        decode_q8_0_into(src, dst);
                        Ok(())
                    }
                    KvPrecision::RotatedQ4_0 => {
                        if self.head_dim == self.padded_head_dim {
                            decode_rotated_q4_0_padded(src, self.rot_block_size, dst)
                        } else if self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP {
                            let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                            let buf = &mut stack[..self.padded_head_dim];
                            decode_rotated_q4_0_padded(src, self.rot_block_size, buf)?;
                            dst.copy_from_slice(&buf[..self.head_dim]);
                            Ok(())
                        } else {
                            let mut tmp = vec![0.0f32; self.padded_head_dim];
                            decode_rotated_q4_0_padded(src, self.rot_block_size, &mut tmp)?;
                            dst.copy_from_slice(&tmp[..self.head_dim]);
                            Ok(())
                        }
                    }
                    KvPrecision::F32 | KvPrecision::F16 => {
                        unreachable!("typed page storage matches precision")
                    }
                }
            }
        }
    }

    fn logical_f32_bytes_for(&self, seq_len: usize) -> usize {
        seq_len
            .saturating_mul(2)
            .saturating_mul(self.n_kv_heads)
            .saturating_mul(self.head_dim)
            .saturating_mul(4)
    }

    fn swa_saved_bytes_for(&self, seq_len: usize) -> usize {
        match self.window_size {
            Some(window) => {
                let evicted = seq_len.saturating_sub(window.min(self.max_context));
                evicted
                    .saturating_mul(2)
                    .saturating_mul(self.n_kv_heads)
                    .saturating_mul(self.precision.bytes_per_head_vec(self.head_dim))
            }
            None => 0,
        }
    }
}

#[inline]
fn apply_logit_softcap(score: f32, softcap: Option<f32>) -> f32 {
    match softcap {
        Some(cap) => (score / cap).tanh() * cap,
        None => score,
    }
}

// ============================================================================
// Block Quantization Helpers (Zero Heap Allocation)
// ============================================================================

fn encode_q8_0_into(src: &[f32], dst: &mut [u8]) {
    let n_blocks = src.len().div_ceil(QK_Q8_0);
    for b in 0..n_blocks {
        let start = b * QK_Q8_0;
        let end = (start + QK_Q8_0).min(src.len());
        let blk = if end - start == QK_Q8_0 {
            let chunk: &[f32; QK_Q8_0] = src[start..end].try_into().expect("exact Q8_0 input");
            quantize_q8_0_block(chunk)
        } else {
            let mut padded = [0.0f32; QK_Q8_0];
            padded[..end - start].copy_from_slice(&src[start..end]);
            quantize_q8_0_block(&padded)
        };
        dst[b * BYTES_Q8_0..(b + 1) * BYTES_Q8_0].copy_from_slice(&blk);
    }
}

fn decode_q8_0_into(packed: &[u8], dst: &mut [f32]) {
    let n_blocks = packed.len() / BYTES_Q8_0;
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_Q8_0] = packed[b * BYTES_Q8_0..(b + 1) * BYTES_Q8_0]
            .try_into()
            .expect("exact Q8_0 block");
        let start = b * QK_Q8_0;
        let end = (start + QK_Q8_0).min(dst.len());
        if end - start == QK_Q8_0 {
            let out: &mut [f32; QK_Q8_0] = (&mut dst[start..end])
                .try_into()
                .expect("exact Q8_0 output");
            dequantize_q8_0_block(blk, out);
        } else {
            let mut tmp = [0.0f32; QK_Q8_0];
            dequantize_q8_0_block(blk, &mut tmp);
            dst[start..end].copy_from_slice(&tmp[..end - start]);
        }
    }
}

fn encode_rotated_q4_0_into(
    src: &[f32],
    padded_dim: usize,
    rot_block_size: usize,
    large_scratch: &mut [f32],
    dst: &mut [u8],
) -> Result<()> {
    let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
    let buf: &mut [f32] = if padded_dim <= STACK_HEAD_SCRATCH_CAP {
        &mut stack[..padded_dim]
    } else {
        ensure!(
            large_scratch.len() >= padded_dim,
            "internal RotatedQ4_0 encode scratch ({}) smaller than padded_dim ({padded_dim})",
            large_scratch.len()
        );
        &mut large_scratch[..padded_dim]
    };

    buf[..src.len()].copy_from_slice(src);
    buf[src.len()..].fill(0.0);
    fwht_normalized_inplace(buf, rot_block_size)?;

    let n_blocks = padded_dim / QK_Q4_0;
    for b in 0..n_blocks {
        let chunk: &[f32; QK_Q4_0] = buf[b * QK_Q4_0..(b + 1) * QK_Q4_0]
            .try_into()
            .expect("exact Q4_0 rotated chunk");
        let blk = quantize_q4_0_block(chunk);
        dst[b * BYTES_Q4_0..(b + 1) * BYTES_Q4_0].copy_from_slice(&blk);
    }
    Ok(())
}

fn decode_rotated_q4_0_padded(
    packed: &[u8],
    rot_block_size: usize,
    out_padded: &mut [f32],
) -> Result<()> {
    let n_blocks = packed.len() / BYTES_Q4_0;
    ensure!(
        out_padded.len() == n_blocks * QK_Q4_0,
        "RotatedQ4_0 decode buffer length {} does not match {} blocks ({})",
        out_padded.len(),
        n_blocks,
        n_blocks * QK_Q4_0
    );
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_Q4_0] = packed[b * BYTES_Q4_0..(b + 1) * BYTES_Q4_0]
            .try_into()
            .expect("exact Q4_0 block");
        let chunk: &mut [f32; QK_Q4_0] = (&mut out_padded[b * QK_Q4_0..(b + 1) * QK_Q4_0])
            .try_into()
            .expect("exact Q4_0 output chunk");
        dequantize_q4_0_block(blk, chunk);
    }
    fwht_normalized_inplace(out_padded, rot_block_size)
}

// ============================================================================
// Multi-Layer Hybrid KV Cache & Recurrent State Engine
// ============================================================================

#[derive(Debug, Clone)]
enum LayerStorage {
    Attention(PagedKvLayer),
    ShortConv(ShortConvState),
    GatedDeltaNet(GatedDeltaNetState),
}

/// Measured runtime telemetry snapshot for a [`KvCache`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KvCacheStats {
    /// Active KV-cache quantization precision.
    pub precision: KvPrecision,
    /// Current logical sequence length.
    pub seq_len: usize,
    /// Configured maximum context length.
    pub max_context: usize,
    /// Actual heap bytes currently allocated across all KV pages and recurrent
    /// states.
    pub allocated_bytes: usize,
    /// Equivalent uncompressed `F32` KV bytes for `seq_len` tokens across all
    /// attention layers without SWA eviction, plus fixed recurrent state bytes.
    pub logical_f32_bytes: usize,
    /// Exact bytes saved by sliding-window ring caps relative to retaining all
    /// `seq_len` tokens at the active [`KvPrecision`].
    pub swa_saved_bytes: usize,
    /// Overall memory compression ratio (`logical_f32_bytes / allocated_bytes`),
    /// or `1.0` when nothing is allocated yet.
    pub compression_ratio: f64,
    /// Total number of resident [`KvPage`] allocations across all attention
    /// layers.
    pub pages_allocated: usize,
    /// Fixed heap bytes allocated for `ShortConv` and `GatedDeltaNet` layers.
    pub recurrent_state_bytes: usize,
}

/// Multi-layer hybrid KV cache and recurrent state engine supporting full
/// attention, true ring-capped sliding-window attention, `ShortConv`, and
/// `GatedDeltaNet` layers in one unified runtime state container.
#[derive(Debug, Clone)]
pub struct KvCache {
    specs: Vec<KvLayerSpec>,
    layers: Vec<LayerStorage>,
    precision: KvPrecision,
    max_context: usize,
    page_tokens: usize,
    seq_len: usize,
}

impl KvCache {
    /// Create a new hybrid [`KvCache`] with the default page size
    /// ([`DEFAULT_KV_PAGE_TOKENS`]).
    ///
    /// Attention layers allocate zero pages initially; fixed recurrent states
    /// (`ShortConv` and `GatedDeltaNet`) are allocated and zero-initialized.
    pub fn new(
        layer_specs: Vec<KvLayerSpec>,
        max_context: usize,
        precision: KvPrecision,
    ) -> Result<Self> {
        Self::with_page_tokens(layer_specs, max_context, precision, DEFAULT_KV_PAGE_TOKENS)
    }

    /// Create a new hybrid [`KvCache`] with an explicit page size
    /// `page_tokens`.
    pub fn with_page_tokens(
        layer_specs: Vec<KvLayerSpec>,
        max_context: usize,
        precision: KvPrecision,
        page_tokens: usize,
    ) -> Result<Self> {
        ensure!(max_context > 0, "KvCache max_context must be > 0");
        ensure!(page_tokens > 0, "KvCache page_tokens must be > 0");

        let mut layers = Vec::with_capacity(layer_specs.len());
        for spec in &layer_specs {
            let storage = match spec.kind {
                LayerCacheKind::FullAttention {
                    n_kv_heads,
                    head_dim,
                } => LayerStorage::Attention(PagedKvLayer::new(
                    n_kv_heads,
                    head_dim,
                    max_context,
                    None,
                    precision,
                    page_tokens,
                )?),
                LayerCacheKind::SlidingWindowAttention {
                    n_kv_heads,
                    head_dim,
                    window_size,
                } => LayerStorage::Attention(PagedKvLayer::new(
                    n_kv_heads,
                    head_dim,
                    max_context,
                    Some(window_size),
                    precision,
                    page_tokens,
                )?),
                LayerCacheKind::ShortConv {
                    channels,
                    kernel_len,
                } => LayerStorage::ShortConv(ShortConvState::new(channels, kernel_len)?),
                LayerCacheKind::GatedDeltaNet {
                    conv_channels,
                    conv_kernel,
                    num_v_heads,
                    key_dim,
                    val_dim,
                } => LayerStorage::GatedDeltaNet(GatedDeltaNetState::new(
                    conv_channels,
                    conv_kernel,
                    num_v_heads,
                    key_dim,
                    val_dim,
                )?),
            };
            layers.push(storage);
        }

        Ok(Self {
            specs: layer_specs,
            layers,
            precision,
            max_context,
            page_tokens,
            seq_len: 0,
        })
    }

    /// Construct a [`KvCache`] directly from a [`KvCacheBudgetPlan`], adopting
    /// its `recommended_precision` and `effective_context`.
    pub fn from_budget_plan(
        layer_specs: Vec<KvLayerSpec>,
        plan: &KvCacheBudgetPlan,
    ) -> Result<Self> {
        ensure!(
            plan.effective_context > 0,
            "cannot build KvCache from budget plan with effective_context = 0: {}",
            plan.reason
        );
        Self::new(
            layer_specs,
            plan.effective_context,
            plan.recommended_precision,
        )
    }

    /// Active KV-cache quantization precision.
    pub fn precision(&self) -> KvPrecision {
        self.precision
    }

    /// Maximum configured context length.
    pub fn max_context(&self) -> usize {
        self.max_context
    }

    /// Configured token slots per KV page.
    pub fn page_tokens(&self) -> usize {
        self.page_tokens
    }

    /// Current logical sequence length across the cache.
    pub fn seq_len(&self) -> usize {
        self.seq_len
    }

    /// Total number of configured layers (attention + recurrent).
    pub fn num_layers(&self) -> usize {
        self.layers.len()
    }

    /// Per-layer specifications backing this cache.
    pub fn layer_specs(&self) -> &[KvLayerSpec] {
        &self.specs
    }

    /// Minimum `f32` scratch slice length sufficient for zero-allocation
    /// `dot_q_k_head` and `axpy_v_head` calls across every attention layer in
    /// this cache.
    pub fn required_scratch_len(&self) -> usize {
        self.layers
            .iter()
            .filter_map(|layer| match layer {
                LayerStorage::Attention(attn) => {
                    Some(self.precision.required_scratch_len(attn.head_dim()))
                }
                LayerStorage::ShortConv(_) | LayerStorage::GatedDeltaNet(_) => None,
            })
            .max()
            .unwrap_or(0)
    }

    /// Append flattened K and V vectors (`[n_kv_heads * head_dim]`) for
    /// attention `layer` at token position `pos`.
    pub fn append_kv(
        &mut self,
        layer: usize,
        pos: usize,
        k_heads: &[f32],
        v_heads: &[f32],
    ) -> Result<()> {
        let attn = self.attention_layer_mut(layer)?;
        attn.append_kv(pos, k_heads, v_heads)?;
        self.seq_len = self.seq_len.max(pos + 1);
        Ok(())
    }

    /// Active attention position range for `layer` at logical sequence length
    /// `seq_len`.
    ///
    /// Returns `0..seq_len` for `FullAttention`,
    /// `seq_len.saturating_sub(window)..seq_len` for `SlidingWindowAttention`
    /// (excluding evicted pre-truncation tokens), and `0..0` for non-attention
    /// or out-of-range layer indices.
    pub fn valid_range(&self, layer: usize, seq_len: usize) -> Range<usize> {
        match self.layers.get(layer) {
            Some(LayerStorage::Attention(attn)) => attn.valid_range(seq_len),
            _ => 0..0,
        }
    }

    /// Decode a cached Key head vector into `dst` with zero heap allocation.
    pub fn read_k_head(
        &self,
        layer: usize,
        pos: usize,
        kv_head: usize,
        dst: &mut [f32],
    ) -> Result<()> {
        self.attention_layer(layer)?.read_k_head(pos, kv_head, dst)
    }

    /// Decode a cached Value head vector into `dst` with zero heap allocation.
    pub fn read_v_head(
        &self,
        layer: usize,
        pos: usize,
        kv_head: usize,
        dst: &mut [f32],
    ) -> Result<()> {
        self.attention_layer(layer)?.read_v_head(pos, kv_head, dst)
    }

    /// Fused dot product between `q_head` and the cached Key head at
    /// `(layer, pos, kv_head)` with zero heap allocation.
    pub fn dot_q_k_head(
        &self,
        layer: usize,
        pos: usize,
        kv_head: usize,
        q_head: &[f32],
        scratch: &mut [f32],
        isa: CpuIsa,
    ) -> Result<f32> {
        self.attention_layer(layer)?
            .dot_q_k_head(pos, kv_head, q_head, scratch, isa)
    }

    /// Fused weighted Value accumulation
    /// (`out[i] += weight * V[layer, pos, kv_head][i]`) with zero heap
    /// allocation.
    pub fn axpy_v_head(
        &self,
        layer: usize,
        pos: usize,
        kv_head: usize,
        weight: f32,
        out: &mut [f32],
        scratch: &mut [f32],
    ) -> Result<()> {
        self.attention_layer(layer)?
            .axpy_v_head(pos, kv_head, weight, out, scratch)
    }

    /// True FlashAttention-2 streaming online-softmax attention for one query
    /// head on attention `layer_idx` across `valid_range` with `O(1)` working
    /// memory and `O(1)` FWHT rotations for [`KvPrecision::RotatedQ4_0`].
    #[allow(clippy::too_many_arguments)]
    pub fn flash_attention_head(
        &self,
        layer_idx: usize,
        valid_range: Range<usize>,
        kv_head: usize,
        q_head: &[f32],
        scale: f32,
        attn_logit_softcap: Option<f32>,
        out_head: &mut [f32],
        scratch: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        self.attention_layer(layer_idx)?.flash_attention_head(
            valid_range,
            kv_head,
            q_head,
            scale,
            attn_logit_softcap,
            out_head,
            scratch,
            isa,
        )
    }

    /// Logically truncate all attention layers to `new_seq_len` tokens in
    /// `O(layers)` time without freeing resident pages.
    ///
    /// When `new_seq_len == 0`, this behaves identically to [`Self::clear`] and
    /// also zeroes all recurrent states.
    pub fn truncate(&mut self, new_seq_len: usize) {
        if new_seq_len == 0 {
            self.clear();
            return;
        }
        self.seq_len = self.seq_len.min(new_seq_len);
        for layer in &mut self.layers {
            if let LayerStorage::Attention(attn) = layer {
                attn.truncate(new_seq_len);
            }
        }
    }

    /// Reset logical sequence length to `0` and cleanly zero all `ShortConv`
    /// and `GatedDeltaNet` recurrent states while keeping KV pages warm for
    /// reuse. Call [`Self::shrink_to_fit`] afterward to release KV page memory
    /// between requests on low-end hosts.
    pub fn clear(&mut self) {
        self.seq_len = 0;
        for layer in &mut self.layers {
            match layer {
                LayerStorage::Attention(attn) => attn.clear(),
                LayerStorage::ShortConv(sc) => sc.reset(),
                LayerStorage::GatedDeltaNet(gdn) => gdn.reset(),
            }
        }
    }

    /// Release all unused KV pages across every attention layer back to the
    /// allocator.
    pub fn shrink_to_fit(&mut self) {
        for layer in &mut self.layers {
            if let LayerStorage::Attention(attn) = layer {
                attn.shrink_to_fit();
            }
        }
    }

    /// Borrow an attention layer's [`PagedKvLayer`].
    pub fn attention_layer(&self, layer: usize) -> Result<&PagedKvLayer> {
        let slot = self.layers.get(layer).ok_or_else(|| {
            anyhow::anyhow!(
                "layer {layer} out of bounds (num_layers = {})",
                self.layers.len()
            )
        })?;
        match slot {
            LayerStorage::Attention(attn) => Ok(attn),
            LayerStorage::ShortConv(_) => {
                bail!("layer {layer} is ShortConv, not an attention KV layer")
            }
            LayerStorage::GatedDeltaNet(_) => {
                bail!("layer {layer} is GatedDeltaNet, not an attention KV layer")
            }
        }
    }

    /// Mutably borrow an attention layer's [`PagedKvLayer`].
    pub fn attention_layer_mut(&mut self, layer: usize) -> Result<&mut PagedKvLayer> {
        let num_layers = self.layers.len();
        let slot = self.layers.get_mut(layer).ok_or_else(|| {
            anyhow::anyhow!("layer {layer} out of bounds (num_layers = {num_layers})")
        })?;
        match slot {
            LayerStorage::Attention(attn) => Ok(attn),
            LayerStorage::ShortConv(_) => {
                bail!("layer {layer} is ShortConv, not an attention KV layer")
            }
            LayerStorage::GatedDeltaNet(_) => {
                bail!("layer {layer} is GatedDeltaNet, not an attention KV layer")
            }
        }
    }

    /// Borrow a `ShortConv` layer's fixed ring-buffer state.
    pub fn shortconv_state(&self, layer: usize) -> Result<&ShortConvState> {
        let slot = self.layers.get(layer).ok_or_else(|| {
            anyhow::anyhow!(
                "layer {layer} out of bounds (num_layers = {})",
                self.layers.len()
            )
        })?;
        match slot {
            LayerStorage::ShortConv(sc) => Ok(sc),
            LayerStorage::Attention(_) => {
                bail!("layer {layer} is an attention layer, not ShortConv")
            }
            LayerStorage::GatedDeltaNet(_) => {
                bail!("layer {layer} is GatedDeltaNet, not ShortConv")
            }
        }
    }

    /// Mutably borrow a `ShortConv` layer's fixed ring-buffer state.
    pub fn shortconv_state_mut(&mut self, layer: usize) -> Result<&mut ShortConvState> {
        let num_layers = self.layers.len();
        let slot = self.layers.get_mut(layer).ok_or_else(|| {
            anyhow::anyhow!("layer {layer} out of bounds (num_layers = {num_layers})")
        })?;
        match slot {
            LayerStorage::ShortConv(sc) => Ok(sc),
            LayerStorage::Attention(_) => {
                bail!("layer {layer} is an attention layer, not ShortConv")
            }
            LayerStorage::GatedDeltaNet(_) => {
                bail!("layer {layer} is GatedDeltaNet, not ShortConv")
            }
        }
    }

    /// Borrow a `GatedDeltaNet` layer's fixed recurrent matrix and conv1d
    /// state.
    pub fn gdn_state(&self, layer: usize) -> Result<&GatedDeltaNetState> {
        let slot = self.layers.get(layer).ok_or_else(|| {
            anyhow::anyhow!(
                "layer {layer} out of bounds (num_layers = {})",
                self.layers.len()
            )
        })?;
        match slot {
            LayerStorage::GatedDeltaNet(gdn) => Ok(gdn),
            LayerStorage::Attention(_) => {
                bail!("layer {layer} is an attention layer, not GatedDeltaNet")
            }
            LayerStorage::ShortConv(_) => {
                bail!("layer {layer} is ShortConv, not GatedDeltaNet")
            }
        }
    }

    /// Mutably borrow a `GatedDeltaNet` layer's fixed recurrent matrix and
    /// conv1d state.
    pub fn gdn_state_mut(&mut self, layer: usize) -> Result<&mut GatedDeltaNetState> {
        let num_layers = self.layers.len();
        let slot = self.layers.get_mut(layer).ok_or_else(|| {
            anyhow::anyhow!("layer {layer} out of bounds (num_layers = {num_layers})")
        })?;
        match slot {
            LayerStorage::GatedDeltaNet(gdn) => Ok(gdn),
            LayerStorage::Attention(_) => {
                bail!("layer {layer} is an attention layer, not GatedDeltaNet")
            }
            LayerStorage::ShortConv(_) => {
                bail!("layer {layer} is ShortConv, not GatedDeltaNet")
            }
        }
    }

    /// Capture a measured [`KvCacheStats`] telemetry snapshot.
    pub fn stats(&self) -> KvCacheStats {
        let mut kv_allocated_bytes = 0usize;
        let mut recurrent_state_bytes = 0usize;
        let mut logical_kv_f32_bytes = 0usize;
        let mut swa_saved_bytes = 0usize;
        let mut pages_allocated = 0usize;

        for layer in &self.layers {
            match layer {
                LayerStorage::Attention(attn) => {
                    kv_allocated_bytes = kv_allocated_bytes.saturating_add(attn.allocated_bytes());
                    pages_allocated = pages_allocated.saturating_add(attn.pages_allocated());
                    let layer_seq = attn.tokens_written().min(self.seq_len);
                    logical_kv_f32_bytes =
                        logical_kv_f32_bytes.saturating_add(attn.logical_f32_bytes_for(layer_seq));
                    swa_saved_bytes =
                        swa_saved_bytes.saturating_add(attn.swa_saved_bytes_for(layer_seq));
                }
                LayerStorage::ShortConv(sc) => {
                    recurrent_state_bytes =
                        recurrent_state_bytes.saturating_add(sc.allocated_bytes());
                }
                LayerStorage::GatedDeltaNet(gdn) => {
                    recurrent_state_bytes =
                        recurrent_state_bytes.saturating_add(gdn.allocated_bytes());
                }
            }
        }

        let allocated_bytes = kv_allocated_bytes.saturating_add(recurrent_state_bytes);
        let logical_f32_bytes = logical_kv_f32_bytes.saturating_add(recurrent_state_bytes);
        let compression_ratio = if allocated_bytes == 0 {
            1.0
        } else {
            (logical_f32_bytes as f64) / (allocated_bytes as f64)
        };

        KvCacheStats {
            precision: self.precision,
            seq_len: self.seq_len,
            max_context: self.max_context,
            allocated_bytes,
            logical_f32_bytes,
            swa_saved_bytes,
            compression_ratio,
            pages_allocated,
            recurrent_state_bytes,
        }
    }

    /// Smallest sliding-window attention ring size across all layers in this
    /// cache, or `None` when no [`LayerCacheKind::SlidingWindowAttention`]
    /// layers are present.
    pub fn min_swa_window(&self) -> Option<usize> {
        self.layers
            .iter()
            .filter_map(|layer| match layer {
                LayerStorage::Attention(attn) => attn.window_size(),
                LayerStorage::ShortConv(_) | LayerStorage::GatedDeltaNet(_) => None,
            })
            .min()
    }

    /// Returns `true` if any layer in this cache stores recurrent
    /// (`ShortConv` or `GatedDeltaNet`) state.
    pub fn has_recurrent_layers(&self) -> bool {
        self.layers.iter().any(|layer| {
            matches!(
                layer,
                LayerStorage::ShortConv(_) | LayerStorage::GatedDeltaNet(_)
            )
        })
    }

    /// Check whether this cache can be truncated back to `target_seq_len`
    /// without losing any active attention window entries or desynchronizing
    /// recurrent states.
    ///
    /// Returns `true` iff `target_seq_len <= self.seq_len` AND either:
    /// - `target_seq_len == self.seq_len` (no rollback required), OR
    /// - `!self.has_recurrent_layers()` AND no sliding-window layer has wrapped
    ///   (`self.seq_len <= min_swa_window` and zero prior ring evictions).
    ///
    /// When `false`, callers must restore an exact [`KvPrefixCheckpoint`]
    /// captured at `target_seq_len` or call [`Self::clear`] before re-prefilling.
    pub fn can_truncate_prefix_losslessly(&self, target_seq_len: usize) -> bool {
        if target_seq_len > self.seq_len {
            return false;
        }
        if target_seq_len == self.seq_len {
            return true;
        }
        if self.has_recurrent_layers() {
            return false;
        }
        for layer in &self.layers {
            if let LayerStorage::Attention(attn) = layer {
                if let Some(window) = attn.window_size() {
                    if self.seq_len > window || attn.evicted_before > 0 {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Capture a compact, lossless [`KvPrefixCheckpoint`] at the current
    /// `self.seq_len` turn boundary.
    ///
    /// **Zero-copy FullAttention**: `FullAttention` KV pages are strictly
    /// append-only and are **never** duplicated in the checkpoint — only the
    /// bounded `SlidingWindowAttention` ring pages, `ShortConv` causal rings,
    /// and `GatedDeltaNet` recurrent states are snapshotted.
    pub fn capture_prefix_checkpoint(&self) -> KvPrefixCheckpoint {
        self.capture_prefix_checkpoint_with_hash(0)
    }

    /// Capture a compact, lossless [`KvPrefixCheckpoint`] tagged with an
    /// explicit prefix `token_hash` (see [`KvPrefixCheckpoint::hash_token_ids`]).
    pub fn capture_prefix_checkpoint_with_hash(&self, token_hash: u64) -> KvPrefixCheckpoint {
        let mut layers = Vec::with_capacity(self.layers.len());
        for layer in &self.layers {
            match layer {
                LayerStorage::Attention(attn) => match attn.window_size() {
                    None => {
                        layers.push(LayerCheckpoint::FullAttention {
                            tokens_written: attn.tokens_written,
                        });
                    }
                    Some(window_size) => {
                        let live_pages = attn.needed_page_count().min(attn.pages.len());
                        layers.push(LayerCheckpoint::SlidingWindow {
                            n_kv_heads: attn.n_kv_heads,
                            head_dim: attn.head_dim,
                            window_size,
                            slot_capacity: attn.slot_capacity,
                            tokens_written: attn.tokens_written,
                            evicted_before: attn.evicted_before,
                            pages: attn.pages[..live_pages].to_vec(),
                        });
                    }
                },
                LayerStorage::ShortConv(sc) => {
                    layers.push(LayerCheckpoint::ShortConv(sc.clone()));
                }
                LayerStorage::GatedDeltaNet(gdn) => {
                    layers.push(LayerCheckpoint::GatedDeltaNet(gdn.clone()));
                }
            }
        }

        KvPrefixCheckpoint {
            seq_len: self.seq_len,
            token_hash,
            precision: self.precision,
            num_layers: self.layers.len(),
            page_tokens: self.page_tokens,
            layers,
        }
    }

    /// Restore this cache to the exact state captured in `ckpt`.
    ///
    /// Requires `ckpt.seq_len <= self.seq_len` and matching cache topology and
    /// precision. Full-attention layers are restored in `O(1)` via truncation
    /// with zero page bytes copied; bounded SWA rings, `ShortConv` rings, and
    /// `GatedDeltaNet` recurrent states are restored bit-for-bit. Validation
    /// runs atomically before any mutation so a failed restore never leaves
    /// the cache partially modified (`AGENTS.md` Rule 3).
    pub fn restore_prefix_checkpoint(&mut self, ckpt: &KvPrefixCheckpoint) -> Result<()> {
        ensure!(
            ckpt.seq_len <= self.seq_len,
            "cannot restore KvPrefixCheckpoint at seq_len={} past current cache seq_len={}",
            ckpt.seq_len,
            self.seq_len
        );
        ensure!(
            ckpt.precision == self.precision,
            "KvPrefixCheckpoint precision {} does not match cache precision {}",
            ckpt.precision,
            self.precision
        );
        ensure!(
            ckpt.page_tokens == self.page_tokens,
            "KvPrefixCheckpoint page_tokens {} does not match cache page_tokens {}",
            ckpt.page_tokens,
            self.page_tokens
        );
        ensure!(
            ckpt.num_layers == self.layers.len() && ckpt.layers.len() == self.layers.len(),
            "KvPrefixCheckpoint layer count {} does not match cache layer count {}",
            ckpt.layers.len(),
            self.layers.len()
        );

        // Pass 1: Validate every layer before mutating any state.
        for (idx, (layer, snap)) in self.layers.iter().zip(ckpt.layers.iter()).enumerate() {
            match (layer, snap) {
                (
                    LayerStorage::Attention(attn),
                    LayerCheckpoint::FullAttention { tokens_written },
                ) => {
                    ensure!(
                        attn.window_size().is_none(),
                        "layer {idx} mismatch: cache is SlidingWindowAttention, checkpoint is FullAttention"
                    );
                    ensure!(
                        *tokens_written <= attn.tokens_written,
                        "layer {idx} FullAttention checkpoint tokens_written={} exceeds current {}",
                        tokens_written,
                        attn.tokens_written
                    );
                }
                (
                    LayerStorage::Attention(attn),
                    LayerCheckpoint::SlidingWindow {
                        n_kv_heads,
                        head_dim,
                        window_size,
                        slot_capacity,
                        ..
                    },
                ) => {
                    ensure!(
                        attn.window_size() == Some(*window_size),
                        "layer {idx} SWA window mismatch: cache={:?}, checkpoint=Some({window_size})",
                        attn.window_size()
                    );
                    ensure!(
                        attn.n_kv_heads == *n_kv_heads
                            && attn.head_dim == *head_dim
                            && attn.slot_capacity == *slot_capacity,
                        "layer {idx} SWA geometry mismatch: cache=({}, {}, {}), checkpoint=({n_kv_heads}, {head_dim}, {slot_capacity})",
                        attn.n_kv_heads,
                        attn.head_dim,
                        attn.slot_capacity
                    );
                }
                (LayerStorage::ShortConv(sc), LayerCheckpoint::ShortConv(sc_ckpt)) => {
                    ensure!(
                        sc.channels == sc_ckpt.channels && sc.kernel_len == sc_ckpt.kernel_len,
                        "layer {idx} ShortConv geometry mismatch: cache=({}, {}), checkpoint=({}, {})",
                        sc.channels,
                        sc.kernel_len,
                        sc_ckpt.channels,
                        sc_ckpt.kernel_len
                    );
                }
                (LayerStorage::GatedDeltaNet(gdn), LayerCheckpoint::GatedDeltaNet(gdn_ckpt)) => {
                    ensure!(
                        gdn.conv.channels == gdn_ckpt.conv.channels
                            && gdn.conv.kernel_len == gdn_ckpt.conv.kernel_len
                            && gdn.num_v_heads == gdn_ckpt.num_v_heads
                            && gdn.key_dim == gdn_ckpt.key_dim
                            && gdn.val_dim == gdn_ckpt.val_dim,
                        "layer {idx} GatedDeltaNet geometry mismatch"
                    );
                }
                _ => {
                    bail!("layer {idx} kind mismatch between KvCache and KvPrefixCheckpoint");
                }
            }
        }

        // Pass 2: Apply exact restoration.
        self.seq_len = ckpt.seq_len;
        for (layer, snap) in self.layers.iter_mut().zip(ckpt.layers.iter()) {
            match (layer, snap) {
                (
                    LayerStorage::Attention(attn),
                    LayerCheckpoint::FullAttention { tokens_written },
                ) => {
                    attn.truncate(*tokens_written);
                }
                (
                    LayerStorage::Attention(attn),
                    LayerCheckpoint::SlidingWindow {
                        tokens_written,
                        evicted_before,
                        pages,
                        ..
                    },
                ) => {
                    attn.tokens_written = *tokens_written;
                    attn.evicted_before = *evicted_before;
                    attn.pages.truncate(pages.len());
                    for (i, src_page) in pages.iter().enumerate() {
                        if let Some(dst_page) = attn.pages.get_mut(i) {
                            if !dst_page.copy_from(src_page) {
                                *dst_page = src_page.clone();
                            }
                        } else {
                            attn.pages.push(src_page.clone());
                        }
                    }
                }
                (LayerStorage::ShortConv(sc), LayerCheckpoint::ShortConv(sc_ckpt)) => {
                    sc.buf.copy_from_slice(&sc_ckpt.buf);
                    sc.cursor = sc_ckpt.cursor;
                }
                (LayerStorage::GatedDeltaNet(gdn), LayerCheckpoint::GatedDeltaNet(gdn_ckpt)) => {
                    gdn.conv.buf.copy_from_slice(&gdn_ckpt.conv.buf);
                    gdn.conv.cursor = gdn_ckpt.conv.cursor;
                    gdn.recurrent.copy_from_slice(&gdn_ckpt.recurrent);
                }
                _ => unreachable!("layer kinds validated in pass 1"),
            }
        }
        Ok(())
    }

    /// Exact measured heap byte footprint of `ckpt` (`AGENTS.md` Rule 4:
    /// measured, not estimated; `FullAttention` layers contribute `0` bytes).
    #[inline]
    pub fn checkpoint_bytes(ckpt: &KvPrefixCheckpoint) -> usize {
        ckpt.measured_bytes()
    }
}

#[derive(Debug, Clone)]
enum LayerCheckpoint {
    /// Append-only FullAttention layer: zero page bytes duplicated; restored
    /// in `O(1)` by truncating `tokens_written`.
    FullAttention { tokens_written: usize },
    /// Complete snapshot of a bounded SlidingWindowAttention ring buffer.
    SlidingWindow {
        n_kv_heads: usize,
        head_dim: usize,
        window_size: usize,
        slot_capacity: usize,
        tokens_written: usize,
        evicted_before: usize,
        pages: Vec<KvPage>,
    },
    /// Complete snapshot of a causal `ShortConv` ring buffer.
    ShortConv(ShortConvState),
    /// Complete snapshot of a `GatedDeltaNet` recurrent matrix + conv1d ring.
    GatedDeltaNet(GatedDeltaNetState),
}

/// Compact, lossless multi-turn prefix checkpoint for a [`KvCache`].
///
/// Captures `seq_len`, an optional prefix `token_hash`, and **only** the small
/// non-append-only states (`SlidingWindowAttention` rings, `ShortConv` causal
/// rings, and `GatedDeltaNet` recurrent matrices). `FullAttention` pages are
/// never duplicated because they are append-only and restored in `O(1)` via
/// truncation when restoring to `ckpt.seq_len <= cache.seq_len()`.
#[derive(Debug, Clone)]
pub struct KvPrefixCheckpoint {
    /// Logical sequence length at capture time.
    pub seq_len: usize,
    /// Optional 64-bit FNV-1a fingerprint of the prefix token IDs (`0` if unset).
    pub token_hash: u64,
    precision: KvPrecision,
    num_layers: usize,
    page_tokens: usize,
    layers: Vec<LayerCheckpoint>,
}

impl KvPrefixCheckpoint {
    /// Logical sequence length captured by this checkpoint.
    #[inline]
    pub fn seq_len(&self) -> usize {
        self.seq_len
    }

    /// Prefix token fingerprint recorded with this checkpoint (`0` if unset).
    #[inline]
    pub fn token_hash(&self) -> u64 {
        self.token_hash
    }

    /// Attach a 64-bit prefix token fingerprint to this checkpoint.
    #[inline]
    pub fn with_token_hash(mut self, token_hash: u64) -> Self {
        self.token_hash = token_hash;
        self
    }

    /// Active [`KvPrecision`] of the checkpointed cache.
    #[inline]
    pub fn precision(&self) -> KvPrecision {
        self.precision
    }

    /// Number of layers represented in this checkpoint.
    #[inline]
    pub fn num_layers(&self) -> usize {
        self.num_layers
    }

    /// Compute a deterministic 64-bit FNV-1a fingerprint for a prefix token
    /// sequence (`token_ids`) with zero external dependencies.
    pub fn hash_token_ids(token_ids: &[u32]) -> u64 {
        const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
        const FNV_PRIME: u64 = 0x0100_0000_01b3;
        let mut h = FNV_OFFSET_BASIS;
        for &tok in token_ids {
            for b in tok.to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(FNV_PRIME);
            }
        }
        h ^= token_ids.len() as u64;
        h.wrapping_mul(FNV_PRIME)
    }

    /// Exact measured heap bytes retained by this checkpoint across all SWA
    /// rings and recurrent states (`FullAttention` layers contribute `0` B).
    pub fn measured_bytes(&self) -> usize {
        self.layers.iter().fold(0usize, |acc, layer| {
            let bytes = match layer {
                LayerCheckpoint::FullAttention { .. } => 0,
                LayerCheckpoint::SlidingWindow { pages, .. } => {
                    pages.iter().map(KvPage::allocated_bytes).sum()
                }
                LayerCheckpoint::ShortConv(sc) => sc.allocated_bytes(),
                LayerCheckpoint::GatedDeltaNet(gdn) => gdn.allocated_bytes(),
            };
            acc.saturating_add(bytes)
        })
    }
}

/// Measure the exact heap byte footprint of a [`KvPrefixCheckpoint`]
/// (`AGENTS.md` Rule 4: measured, not estimated).
#[inline]
pub fn checkpoint_bytes(ckpt: &KvPrefixCheckpoint) -> usize {
    ckpt.measured_bytes()
}

// ============================================================================
// Adaptive Low-End Machine KV Precision & Context Budgeting
// ============================================================================

/// Formula-measured KV-cache precision and context-length plan produced by
/// [`recommend_kv_precision`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KvCacheBudgetPlan {
    /// Highest-quality precision that fits comfortably within available RAM
    /// (falls back to [`KvPrecision::RotatedQ4_0`] when constrained).
    pub recommended_precision: KvPrecision,
    /// Context length originally requested by the caller.
    pub requested_context: usize,
    /// Largest safe context length (`<= requested_context`) that fits within
    /// available RAM after OS headroom, model weights, and recurrent states.
    pub effective_context: usize,
    /// `true` when `effective_context < requested_context`.
    pub context_capped: bool,
    /// `true` when weights + recurrent states + planned KV cache fit inside
    /// `available_ram_bytes - os_headroom_bytes`.
    pub fits_in_ram: bool,
    /// Total available host RAM supplied by the caller, in bytes.
    pub available_ram_bytes: u64,
    /// Reserved OS and runtime compute headroom, in bytes.
    pub os_headroom_bytes: u64,
    /// Model weight footprint supplied by the caller, in bytes.
    pub weight_bytes: u64,
    /// Fixed recurrent state footprint (`ShortConv` + `GatedDeltaNet`), in
    /// bytes.
    pub recurrent_state_bytes: u64,
    /// Remaining RAM budget available for KV + recurrent state, in bytes.
    pub kv_budget_bytes: u64,
    /// Exact worst-case KV bytes at `requested_context` in [`KvPrecision::F16`].
    pub f16_kv_bytes: u64,
    /// Exact worst-case KV bytes at `requested_context` in [`KvPrecision::Q8_0`].
    pub q8_0_kv_bytes: u64,
    /// Exact worst-case KV bytes at `requested_context` in
    /// [`KvPrecision::RotatedQ4_0`].
    pub rotated_q4_0_kv_bytes: u64,
    /// Exact worst-case KV bytes at `(recommended_precision, effective_context)`.
    pub planned_kv_bytes: u64,
    /// Human-readable explanation of the selected precision and any context
    /// capping.
    pub reason: String,
}

/// Measure exact worst-case KV-cache bytes across `layer_specs` for a given
/// `precision` and `context_len` (respecting SWA ring caps and excluding
/// recurrent layers).
pub fn measure_kv_bytes(
    layer_specs: &[KvLayerSpec],
    precision: KvPrecision,
    context_len: usize,
) -> u64 {
    layer_specs.iter().fold(0u64, |acc, spec| {
        acc.saturating_add(spec.kind.max_kv_bytes(precision, context_len))
    })
}

/// Measure exact fixed recurrent-state bytes (`ShortConv` + `GatedDeltaNet`)
/// across `layer_specs`.
pub fn measure_recurrent_state_bytes(layer_specs: &[KvLayerSpec]) -> u64 {
    layer_specs.iter().fold(0u64, |acc, spec| {
        acc.saturating_add(spec.kind.recurrent_bytes())
    })
}

/// Recommend the highest-quality [`KvPrecision`] and safe `effective_context`
/// for a host with `available_ram_mb` MiB of RAM running a model with
/// `weight_bytes` of weights and `layer_specs` topology.
///
/// Selection order:
/// 1. [`KvPrecision::F16`] if `weights + recurrent + f16_kv <= usable_ram`.
/// 2. [`KvPrecision::Q8_0`] if `weights + recurrent + q8_0_kv <= usable_ram`.
/// 3. [`KvPrecision::RotatedQ4_0`] if `weights + recurrent + q4_rot_kv <= usable_ram`.
/// 4. Otherwise selects [`KvPrecision::RotatedQ4_0`] and solves for the largest
///    safe `effective_context <= requested_ctx` that fits without OOM.
pub fn recommend_kv_precision(
    available_ram_mb: u64,
    weight_bytes: u64,
    layer_specs: &[KvLayerSpec],
    requested_ctx: usize,
) -> KvCacheBudgetPlan {
    let available_ram_bytes = available_ram_mb.saturating_mul(1024 * 1024);
    // Reserve 15% of available RAM (clamped to [256 MiB, 2 GiB], and never
    // more than 50% on tiny simulated footprints) for the OS and compute graph.
    let fifteen_pct = available_ram_bytes.saturating_mul(15) / 100;
    let os_headroom_bytes = fifteen_pct
        .clamp(MIN_OS_HEADROOM_BYTES, MAX_OS_HEADROOM_BYTES)
        .min(available_ram_bytes / 2);

    let usable_ram_bytes = available_ram_bytes.saturating_sub(os_headroom_bytes);
    let kv_budget_bytes = usable_ram_bytes.saturating_sub(weight_bytes);

    let recurrent_state_bytes = measure_recurrent_state_bytes(layer_specs);
    let f16_kv_bytes = measure_kv_bytes(layer_specs, KvPrecision::F16, requested_ctx);
    let q8_0_kv_bytes = measure_kv_bytes(layer_specs, KvPrecision::Q8_0, requested_ctx);
    let rotated_q4_0_kv_bytes =
        measure_kv_bytes(layer_specs, KvPrecision::RotatedQ4_0, requested_ctx);

    let fits_precision = |kv_bytes: u64| -> bool {
        recurrent_state_bytes.saturating_add(kv_bytes) <= kv_budget_bytes
            && weight_bytes <= usable_ram_bytes
    };

    if fits_precision(f16_kv_bytes) {
        return KvCacheBudgetPlan {
            recommended_precision: KvPrecision::F16,
            requested_context: requested_ctx,
            effective_context: requested_ctx,
            context_capped: false,
            fits_in_ram: true,
            available_ram_bytes,
            os_headroom_bytes,
            weight_bytes,
            recurrent_state_bytes,
            kv_budget_bytes,
            f16_kv_bytes,
            q8_0_kv_bytes,
            rotated_q4_0_kv_bytes,
            planned_kv_bytes: f16_kv_bytes,
            reason: format!(
                "F16 KV ({} MiB) + recurrent ({} MiB) fits comfortably within {} MiB KV budget at ctx={requested_ctx}",
                bytes_to_mib_ceil(f16_kv_bytes),
                bytes_to_mib_ceil(recurrent_state_bytes),
                bytes_to_mib_ceil(kv_budget_bytes),
            ),
        };
    }

    if fits_precision(q8_0_kv_bytes) {
        return KvCacheBudgetPlan {
            recommended_precision: KvPrecision::Q8_0,
            requested_context: requested_ctx,
            effective_context: requested_ctx,
            context_capped: false,
            fits_in_ram: true,
            available_ram_bytes,
            os_headroom_bytes,
            weight_bytes,
            recurrent_state_bytes,
            kv_budget_bytes,
            f16_kv_bytes,
            q8_0_kv_bytes,
            rotated_q4_0_kv_bytes,
            planned_kv_bytes: q8_0_kv_bytes,
            reason: format!(
                "Selected Q8_0 KV ({} MiB vs {} MiB F16) to fit within {} MiB KV budget at ctx={requested_ctx}",
                bytes_to_mib_ceil(q8_0_kv_bytes),
                bytes_to_mib_ceil(f16_kv_bytes),
                bytes_to_mib_ceil(kv_budget_bytes),
            ),
        };
    }

    if fits_precision(rotated_q4_0_kv_bytes) {
        return KvCacheBudgetPlan {
            recommended_precision: KvPrecision::RotatedQ4_0,
            requested_context: requested_ctx,
            effective_context: requested_ctx,
            context_capped: false,
            fits_in_ram: true,
            available_ram_bytes,
            os_headroom_bytes,
            weight_bytes,
            recurrent_state_bytes,
            kv_budget_bytes,
            f16_kv_bytes,
            q8_0_kv_bytes,
            rotated_q4_0_kv_bytes,
            planned_kv_bytes: rotated_q4_0_kv_bytes,
            reason: format!(
                "Selected RotatedQ4_0 KV ({} MiB vs {} MiB Q8_0 / {} MiB F16) to preserve full ctx={requested_ctx} on constrained RAM",
                bytes_to_mib_ceil(rotated_q4_0_kv_bytes),
                bytes_to_mib_ceil(q8_0_kv_bytes),
                bytes_to_mib_ceil(f16_kv_bytes),
            ),
        };
    }

    // Even RotatedQ4_0 at requested_ctx exceeds usable RAM. Check if weights +
    // fixed recurrent states fit at all before solving for max safe context.
    if weight_bytes > usable_ram_bytes || recurrent_state_bytes > kv_budget_bytes {
        return KvCacheBudgetPlan {
            recommended_precision: KvPrecision::RotatedQ4_0,
            requested_context: requested_ctx,
            effective_context: 0,
            context_capped: requested_ctx > 0,
            fits_in_ram: false,
            available_ram_bytes,
            os_headroom_bytes,
            weight_bytes,
            recurrent_state_bytes,
            kv_budget_bytes,
            f16_kv_bytes,
            q8_0_kv_bytes,
            rotated_q4_0_kv_bytes,
            planned_kv_bytes: 0,
            reason: format!(
                "Model weights ({} MiB) + fixed recurrent states ({} MiB) exceed usable RAM ({} MiB after {} MiB OS headroom)",
                bytes_to_mib_ceil(weight_bytes),
                bytes_to_mib_ceil(recurrent_state_bytes),
                bytes_to_mib_ceil(usable_ram_bytes),
                bytes_to_mib_ceil(os_headroom_bytes),
            ),
        };
    }

    // Binary search for the largest context length in 0..=requested_ctx where
    // RotatedQ4_0 KV + fixed recurrent state fits inside kv_budget_bytes.
    let kv_only_budget = kv_budget_bytes.saturating_sub(recurrent_state_bytes);
    let mut lo = 0usize;
    let mut hi = requested_ctx;
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        let bytes = measure_kv_bytes(layer_specs, KvPrecision::RotatedQ4_0, mid);
        if bytes <= kv_only_budget {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let effective_context = if lo >= DEFAULT_KV_PAGE_TOKENS && lo < requested_ctx {
        (lo / DEFAULT_KV_PAGE_TOKENS) * DEFAULT_KV_PAGE_TOKENS
    } else {
        lo
    };
    let planned_kv_bytes =
        measure_kv_bytes(layer_specs, KvPrecision::RotatedQ4_0, effective_context);
    let fits_in_ram = effective_context > 0 || requested_ctx == 0;

    KvCacheBudgetPlan {
        recommended_precision: KvPrecision::RotatedQ4_0,
        requested_context: requested_ctx,
        effective_context,
        context_capped: effective_context < requested_ctx,
        fits_in_ram,
        available_ram_bytes,
        os_headroom_bytes,
        weight_bytes,
        recurrent_state_bytes,
        kv_budget_bytes,
        f16_kv_bytes,
        q8_0_kv_bytes,
        rotated_q4_0_kv_bytes,
        planned_kv_bytes,
        reason: format!(
            "Capped context from {requested_ctx} to {effective_context} with RotatedQ4_0 KV ({} MiB) to stay within {} MiB KV budget without OOM",
            bytes_to_mib_ceil(planned_kv_bytes),
            bytes_to_mib_ceil(kv_budget_bytes),
        ),
    }
}

#[inline]
fn bytes_to_mib_ceil(bytes: u64) -> u64 {
    bytes.div_ceil(1024 * 1024)
}

/// Resolved automatic KV-cache precision and safe context length for a native
/// pure-Rust engine, including demand-paged `mmap` fallback on constrained
/// low-RAM hosts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoKvSelection {
    /// Selected KV storage precision (`Q8_0` when RAM is ample, `RotatedQ4_0`
    /// under tight RAM or demand-paged mmap streaming).
    pub precision: KvPrecision,
    /// Effective context limit (`<= requested_ctx`), safely capped to prevent
    /// OOM.
    pub effective_context: usize,
    /// `true` when total model weight bytes exceeded immediately available host
    /// RAM and the engine fell back to read-only OS demand-paged `mmap`
    /// streaming with `RotatedQ4_0` KV compression.
    pub mmap_streaming_fallback: bool,
    /// Human-readable rationale for the chosen precision and context bound.
    pub reason: String,
}

/// Return measured available host RAM in MiB for automatic KV-cache or MoE
/// residency sizing (`AGENTS.md` Rule 4).
///
/// Fails closed when `!hw.ram_available_measured` (never substituting
/// `ram_total_mb / 2`, `4096`, or `8192`) and preserves a measured `0` MiB
/// verbatim.
pub fn measured_available_ram_mb_for_auto_kv(
    hw: &super::hardware_probe::HardwareProfile,
) -> Result<u64> {
    ensure!(
        hw.ram_available_measured,
        "cannot auto-size native KV cache: host available RAM could not be measured (specify explicit KV precision via `--kv` and context window via `--ctx-size` / `context_length`)"
    );
    Ok(hw.ram_available_mb)
}

/// Resolve automatic KV-cache precision and safe context length for a native
/// engine given measured available host RAM, weight file size, whether weights
/// are zero-copy memory-mapped (`is_mmap`), and per-layer cache topology.
pub fn resolve_auto_kv_plan(
    available_ram_mb: u64,
    weight_bytes: u64,
    is_mmap: bool,
    layer_specs: &[KvLayerSpec],
    requested_ctx: usize,
) -> Result<AutoKvSelection> {
    if requested_ctx > 0 {
        ensure!(
            available_ram_mb > 0,
            "insufficient RAM to safely initialize KV cache: measured available host RAM is 0 MiB"
        );
    }
    let plan = recommend_kv_precision(available_ram_mb, weight_bytes, layer_specs, requested_ctx);
    if plan.fits_in_ram && (plan.effective_context > 0 || requested_ctx == 0) {
        let precision = match plan.recommended_precision {
            KvPrecision::F16 | KvPrecision::Q8_0 | KvPrecision::F32 => KvPrecision::Q8_0,
            KvPrecision::RotatedQ4_0 => KvPrecision::RotatedQ4_0,
        };
        return Ok(AutoKvSelection {
            precision,
            effective_context: plan.effective_context,
            mmap_streaming_fallback: false,
            reason: plan.reason,
        });
    }

    if !is_mmap {
        bail!(
            "insufficient RAM to safely initialize KV cache (non-mmap heap weights): {}",
            plan.reason
        );
    }

    // Weights are read-only OS-mapped (demand-paged via Unix mmap or Windows
    // MapViewOfFile). Budget dirty memory (fixed recurrent state + RotatedQ4_0
    // KV pages) inside half of available RAM so the OS retains page-cache
    // headroom for weight streaming.
    let dirty_budget_mb = available_ram_mb / 2;
    ensure!(
        dirty_budget_mb > 0 || requested_ctx == 0,
        "insufficient RAM even for demand-paged mmap streaming + RotatedQ4_0 KV: available host RAM is {available_ram_mb} MiB"
    );
    let streaming_plan = recommend_kv_precision(dirty_budget_mb, 0, layer_specs, requested_ctx);
    ensure!(
        streaming_plan.fits_in_ram && (streaming_plan.effective_context > 0 || requested_ctx == 0),
        "insufficient RAM even for demand-paged mmap streaming + RotatedQ4_0 KV: {}",
        streaming_plan.reason
    );

    Ok(AutoKvSelection {
        precision: KvPrecision::RotatedQ4_0,
        effective_context: streaming_plan.effective_context,
        mmap_streaming_fallback: true,
        reason: format!(
            "Weights ({} MiB) exceed immediately free RAM ({available_ram_mb} MiB); using read-only mmap demand paging + RotatedQ4_0 KV at ctx={} (dirty budget {dirty_budget_mb} MiB)",
            bytes_to_mib_ceil(weight_bytes),
            streaming_plan.effective_context,
        ),
    })
}

/// Resolve automatic KV-cache precision and context length while honoring
/// explicit user context provenance (`context_explicit`).
///
/// When `context_explicit == true` and `effective_context < requested_ctx`,
/// returns a typed error naming the maximum fitting context and `--ctx-size` /
/// `RotatedQ4_0` options instead of silently shrinking an explicitly requested
/// context window.
pub fn resolve_auto_kv_plan_with_provenance(
    available_ram_mb: u64,
    weight_bytes: u64,
    is_mmap: bool,
    layer_specs: &[KvLayerSpec],
    requested_ctx: usize,
    context_explicit: bool,
) -> Result<AutoKvSelection> {
    let auto = resolve_auto_kv_plan(
        available_ram_mb,
        weight_bytes,
        is_mmap,
        layer_specs,
        requested_ctx,
    )?;
    if auto.effective_context < requested_ctx && context_explicit {
        bail!(
            "explicitly configured context window ({requested_ctx} tokens) exceeds safe host RAM budget ({available_ram_mb} MiB available) even with RotatedQ4_0 KV compression: maximum fitting context is {} tokens ({}). Lower `--ctx-size` / `context_length` to <= {} or free host RAM (or use `RotatedQ4_0` / `--kv q4-rot` within <= {} tokens)",
            auto.effective_context,
            auto.reason,
            auto.effective_context,
            auto.effective_context,
        );
    }
    Ok(auto)
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::quant_kernels::{
        dequantize_kv_rotated_q4_0, detect_cpu_isa, quantize_kv_rotated_q4_0, quantize_q4_0_block,
    };

    fn synthetic_vec(len: usize, seed: usize) -> Vec<f32> {
        (0..len)
            .map(|i| {
                let x = ((i.wrapping_mul(37).wrapping_add(seed.wrapping_mul(101))) % 251) as f32;
                (x / 125.5) - 1.0
            })
            .collect()
    }

    fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
        let dot: f32 = a.iter().zip(b.iter()).map(|(&x, &y)| x * y).sum();
        let na: f32 = a.iter().map(|&x| x * x).sum::<f32>().sqrt();
        let nb: f32 = b.iter().map(|&x| x * x).sum::<f32>().sqrt();
        if na == 0.0 || nb == 0.0 {
            1.0
        } else {
            dot / (na * nb)
        }
    }

    #[test]
    fn precision_metadata_and_cli_parsing() {
        assert_eq!(KvPrecision::from_cli_str("f32"), Some(KvPrecision::F32));
        assert_eq!(KvPrecision::from_cli_str(" F16 "), Some(KvPrecision::F16));
        assert_eq!(KvPrecision::from_cli_str("q8_0"), Some(KvPrecision::Q8_0));
        assert_eq!(
            KvPrecision::from_cli_str("q4_0"),
            Some(KvPrecision::RotatedQ4_0)
        );
        assert_eq!(
            KvPrecision::from_cli_str("q4_rot"),
            Some(KvPrecision::RotatedQ4_0)
        );
        assert_eq!(
            KvPrecision::from_cli_str("rotated_q4"),
            Some(KvPrecision::RotatedQ4_0)
        );
        assert_eq!(KvPrecision::from_cli_str("int3"), None);

        assert_eq!(KvPrecision::F32.bytes_per_head_vec(128), 512);
        assert_eq!(KvPrecision::F16.bytes_per_head_vec(128), 256);
        assert_eq!(KvPrecision::Q8_0.bytes_per_head_vec(128), 136);
        assert_eq!(KvPrecision::RotatedQ4_0.bytes_per_head_vec(128), 72);

        assert!((KvPrecision::F32.compression_vs_f32(128) - 1.0).abs() < 1e-5);
        assert!((KvPrecision::F16.compression_vs_f32(128) - 2.0).abs() < 1e-5);
        assert!((KvPrecision::Q8_0.compression_vs_f32(128) - (512.0 / 136.0)).abs() < 1e-4);
        assert!((KvPrecision::RotatedQ4_0.compression_vs_f32(128) - (512.0 / 72.0)).abs() < 1e-4);
    }

    #[test]
    fn roundtrip_accuracy_across_all_precisions_and_fused_ops() {
        let head_dim = 128usize;
        let n_kv_heads = 2usize;
        let k_in = synthetic_vec(n_kv_heads * head_dim, 3);
        let v_in = synthetic_vec(n_kv_heads * head_dim, 7);
        let q_head = synthetic_vec(head_dim, 11);
        let isa = detect_cpu_isa();

        let ref_dot = dot_f32_slice(&q_head, &k_in[head_dim..], CpuIsa::Scalar);

        for (precision, max_err, min_cos) in [
            (KvPrecision::F32, 0.0f32, 0.999_999f32),
            (KvPrecision::F16, 1e-3f32, 0.9999f32),
            (KvPrecision::Q8_0, 1.5e-2f32, 0.999f32),
            (KvPrecision::RotatedQ4_0, 0.25f32, 0.985f32),
        ] {
            let specs = vec![KvLayerSpec::full_attention(0, n_kv_heads, head_dim)];
            let mut cache = KvCache::new(specs, 256, precision).unwrap();
            cache.append_kv(0, 0, &k_in, &v_in).unwrap();

            let mut k_out = vec![0.0f32; head_dim];
            let mut v_out = vec![0.0f32; head_dim];
            cache.read_k_head(0, 0, 1, &mut k_out).unwrap();
            cache.read_v_head(0, 0, 1, &mut v_out).unwrap();

            let k_ref = &k_in[head_dim..];
            let v_ref = &v_in[head_dim..];
            let k_max_diff = k_ref
                .iter()
                .zip(k_out.iter())
                .fold(0.0f32, |m, (&a, &b)| m.max((a - b).abs()));
            let v_max_diff = v_ref
                .iter()
                .zip(v_out.iter())
                .fold(0.0f32, |m, (&a, &b)| m.max((a - b).abs()));

            assert!(
                k_max_diff <= max_err,
                "{precision} K max error {k_max_diff} > {max_err}"
            );
            assert!(
                v_max_diff <= max_err,
                "{precision} V max error {v_max_diff} > {max_err}"
            );
            assert!(
                cosine_similarity(k_ref, &k_out) >= min_cos,
                "{precision} K cosine too low"
            );
            assert!(
                cosine_similarity(v_ref, &v_out) >= min_cos,
                "{precision} V cosine too low"
            );

            // Fused dot_q_k_head parity between Scalar and runtime SIMD ISA.
            let mut scratch = vec![0.0f32; cache.required_scratch_len().max(head_dim)];
            let dot_simd = cache
                .dot_q_k_head(0, 0, 1, &q_head, &mut scratch, isa)
                .unwrap();
            let dot_scalar = cache
                .dot_q_k_head(0, 0, 1, &q_head, &mut scratch, CpuIsa::Scalar)
                .unwrap();
            let expected_from_decoded = dot_f32_slice(&q_head, &k_out, CpuIsa::Scalar);
            assert!(
                (dot_simd - dot_scalar).abs() < 1e-4,
                "{precision} SIMD vs scalar dot mismatch: {dot_simd} vs {dot_scalar}"
            );
            assert!(
                (dot_simd - expected_from_decoded).abs() < 1e-4,
                "{precision} fused dot mismatch vs decoded: {dot_simd} vs {expected_from_decoded}"
            );
            if precision == KvPrecision::F32 {
                assert_eq!(dot_scalar, ref_dot);
            }

            // Fused axpy_v_head parity against decoded V.
            let weight = 0.375f32;
            let mut acc = vec![1.0f32; head_dim];
            cache
                .axpy_v_head(0, 0, 1, weight, &mut acc, &mut scratch)
                .unwrap();
            for (i, (&got, &val)) in acc.iter().zip(v_out.iter()).enumerate() {
                let want = 1.0 + weight * val;
                assert!(
                    (got - want).abs() < 1e-5,
                    "{precision} axpy_v_head mismatch at {i}: {got} vs {want}"
                );
            }
        }
    }

    #[test]
    fn rotated_q4_0_matches_quant_kernels_and_beats_plain_q4_on_outliers() {
        let head_dim = 128usize;
        // Normal channels in [-1, 1] plus realistic ~10-sigma transformer outlier
        // channels across each 32-element Q4_0 block.
        let mut outlier_k = synthetic_vec(head_dim, 19);
        let outlier_indices = [7usize, 39, 71, 103];
        outlier_k[7] = 10.5;
        outlier_k[39] = -9.75;
        outlier_k[71] = 11.25;
        outlier_k[103] = -10.25;

        let rot_block = KvPrecision::rotation_block_size(head_dim);
        let ref_packed = quantize_kv_rotated_q4_0(&outlier_k, rot_block).unwrap();
        let ref_deq = dequantize_kv_rotated_q4_0(&ref_packed, rot_block).unwrap();

        let specs = vec![KvLayerSpec::full_attention(0, 1, head_dim)];
        let mut cache = KvCache::new(specs, 64, KvPrecision::RotatedQ4_0).unwrap();
        cache.append_kv(0, 0, &outlier_k, &outlier_k).unwrap();

        let mut cached_deq = vec![0.0f32; head_dim];
        cache.read_k_head(0, 0, 0, &mut cached_deq).unwrap();

        // Bit-for-bit identical to quant_kernels reference codec.
        assert_eq!(cached_deq, ref_deq);

        // Compare MSE against unrotated Q4_0 on the same outlier-heavy vector.
        let mut plain_deq = vec![0.0f32; head_dim];
        for b in 0..(head_dim / QK_Q4_0) {
            let chunk: &[f32; QK_Q4_0] = outlier_k[b * QK_Q4_0..(b + 1) * QK_Q4_0]
                .try_into()
                .unwrap();
            let blk = quantize_q4_0_block(chunk);
            let out: &mut [f32; QK_Q4_0] = (&mut plain_deq[b * QK_Q4_0..(b + 1) * QK_Q4_0])
                .try_into()
                .unwrap();
            dequantize_q4_0_block(&blk, out);
        }

        let mse = |a: &[f32], b: &[f32]| -> f32 {
            a.iter()
                .zip(b.iter())
                .map(|(&x, &y)| (x - y) * (x - y))
                .sum::<f32>()
                / a.len() as f32
        };
        let non_outlier_mse = |a: &[f32], b: &[f32]| -> f32 {
            let (sum, count) = a
                .iter()
                .zip(b.iter())
                .enumerate()
                .filter(|(i, _)| !outlier_indices.contains(i))
                .fold((0.0f32, 0usize), |(s, c), (_, (&x, &y))| {
                    (s + (x - y) * (x - y), c + 1)
                });
            sum / count as f32
        };
        let rot_mse = mse(&outlier_k, &cached_deq);
        let plain_mse = mse(&outlier_k, &plain_deq);
        let rot_bg_mse = non_outlier_mse(&outlier_k, &cached_deq);
        let plain_bg_mse = non_outlier_mse(&outlier_k, &plain_deq);
        assert!(
            rot_mse < plain_mse * 0.5,
            "RotatedQ4_0 should dramatically reduce overall outlier MSE: rot={rot_mse}, plain={plain_mse}"
        );
        assert!(
            rot_bg_mse < plain_bg_mse * 0.5,
            "RotatedQ4_0 should preserve non-outlier channels: rot={rot_bg_mse}, plain={plain_bg_mse}"
        );
        assert!(
            cosine_similarity(&outlier_k, &cached_deq) > 0.99,
            "RotatedQ4_0 outlier cosine similarity too low: {}",
            cosine_similarity(&outlier_k, &cached_deq)
        );
    }

    #[test]
    fn non_multiple_of_32_head_dim_is_gracefully_padded() {
        let head_dim = 40usize;
        let k = synthetic_vec(head_dim, 5);
        let v = synthetic_vec(head_dim, 9);
        let q = synthetic_vec(head_dim, 13);

        for precision in [
            KvPrecision::F32,
            KvPrecision::F16,
            KvPrecision::Q8_0,
            KvPrecision::RotatedQ4_0,
        ] {
            let specs = vec![KvLayerSpec::full_attention(0, 1, head_dim)];
            let mut cache = KvCache::new(specs, 32, precision).unwrap();
            cache.append_kv(0, 0, &k, &v).unwrap();

            let mut k_out = vec![0.0f32; head_dim];
            cache.read_k_head(0, 0, 0, &mut k_out).unwrap();
            assert!(
                cosine_similarity(&k, &k_out) > 0.97,
                "{precision} padded head_dim=40 cosine too low"
            );

            let mut scratch = vec![0.0f32; cache.required_scratch_len().max(head_dim)];
            let fused = cache
                .dot_q_k_head(0, 0, 0, &q, &mut scratch, CpuIsa::Scalar)
                .unwrap();
            let decoded_dot = dot_f32_slice(&q, &k_out, CpuIsa::Scalar);
            assert!((fused - decoded_dot).abs() < 1e-4);

            let mut acc = vec![0.0f32; head_dim];
            cache
                .axpy_v_head(0, 0, 0, 1.0, &mut acc, &mut scratch)
                .unwrap();
            let mut v_out = vec![0.0f32; head_dim];
            cache.read_v_head(0, 0, 0, &mut v_out).unwrap();
            for (&a, &b) in acc.iter().zip(v_out.iter()) {
                assert!((a - b).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn lazy_paging_allocates_single_page_for_64k_context_at_seq_len_10() {
        let specs = vec![
            KvLayerSpec::full_attention(0, 4, 128),
            KvLayerSpec::full_attention(1, 4, 128),
        ];
        let mut cache = KvCache::new(specs, 65_536, KvPrecision::Q8_0).unwrap();

        // Opening a 64K context cache allocates 0 bytes initially.
        let init_stats = cache.stats();
        assert_eq!(init_stats.pages_allocated, 0);
        assert_eq!(init_stats.allocated_bytes, 0);

        let k = synthetic_vec(4 * 128, 1);
        let v = synthetic_vec(4 * 128, 2);
        for pos in 0..10 {
            cache.append_kv(0, pos, &k, &v).unwrap();
            cache.append_kv(1, pos, &k, &v).unwrap();
        }

        let stats = cache.stats();
        assert_eq!(stats.seq_len, 10);
        assert_eq!(stats.pages_allocated, 2); // 1 page of 64 tokens per layer
        let expected_bytes = 2 * DEFAULT_KV_PAGE_TOKENS * 2 * 4 * 136;
        assert_eq!(stats.allocated_bytes, expected_bytes);
        assert!(
            stats.allocated_bytes < 1024 * 1024,
            "expected < 1 MiB initially, got {} bytes",
            stats.allocated_bytes
        );

        // Crossing token 64 triggers the second lazy page on layer 0 only.
        cache.append_kv(0, 64, &k, &v).unwrap();
        assert_eq!(cache.attention_layer(0).unwrap().pages_allocated(), 2);
        assert_eq!(cache.attention_layer(1).unwrap().pages_allocated(), 1);
    }

    #[test]
    fn swa_ring_buffer_wraps_cleanly_and_caps_memory_at_window_size() {
        let window_size = 8usize;
        let head_dim = 64usize;
        let n_kv_heads = 2usize;
        let specs = vec![KvLayerSpec::sliding_window(
            0,
            n_kv_heads,
            head_dim,
            window_size,
        )];
        let mut cache = KvCache::new(specs, 1024, KvPrecision::F32).unwrap();

        let max_expected_bytes = window_size * 2 * n_kv_heads * head_dim * 4;
        for pos in 0..25usize {
            let k: Vec<f32> = (0..n_kv_heads * head_dim)
                .map(|i| (pos as f32) * 100.0 + i as f32)
                .collect();
            let v: Vec<f32> = (0..n_kv_heads * head_dim)
                .map(|i| -((pos as f32) * 100.0 + i as f32))
                .collect();
            cache.append_kv(0, pos, &k, &v).unwrap();
            assert!(
                cache.stats().allocated_bytes <= max_expected_bytes,
                "SWA allocated {} bytes > cap {max_expected_bytes} at pos={pos}",
                cache.stats().allocated_bytes
            );
        }

        assert_eq!(cache.valid_range(0, 25), 17..25);
        assert_eq!(cache.stats().allocated_bytes, max_expected_bytes);
        assert_eq!(
            cache.stats().swa_saved_bytes,
            (25 - window_size) * 2 * n_kv_heads * head_dim * 4
        );

        // Retrieved tokens 17..25 match exact original K/V values.
        let mut k_buf = vec![0.0f32; head_dim];
        let mut v_buf = vec![0.0f32; head_dim];
        for pos in 17..25usize {
            for head in 0..n_kv_heads {
                cache.read_k_head(0, pos, head, &mut k_buf).unwrap();
                cache.read_v_head(0, pos, head, &mut v_buf).unwrap();
                for (i, (&kg, &vg)) in k_buf.iter().zip(v_buf.iter()).enumerate() {
                    let expected = (pos as f32) * 100.0 + (head * head_dim + i) as f32;
                    assert_eq!(kg, expected);
                    assert_eq!(vg, -expected);
                }
            }
        }

        // Evicted positions 0..17 must return an error instead of stale ring data.
        assert!(cache.read_k_head(0, 0, 0, &mut k_buf).is_err());
        assert!(cache.read_k_head(0, 16, 0, &mut k_buf).is_err());

        // Truncating to 20 honestly retains only 17..20 (never resurrects 12..17).
        cache.truncate(20);
        assert_eq!(cache.valid_range(0, 20), 17..20);
        assert!(cache.read_k_head(0, 16, 0, &mut k_buf).is_err());
        cache.read_k_head(0, 19, 0, &mut k_buf).unwrap();
        assert_eq!(k_buf[0], 1900.0);
    }

    #[test]
    fn multi_page_swa_ring_never_exceeds_exact_window_slots() {
        // Window spans 2 pages: page 0 = 64 tokens, page 1 = 36 tokens (total = 100).
        let window_size = 100usize;
        let head_dim = 64usize;
        let specs = vec![KvLayerSpec::sliding_window(0, 1, head_dim, window_size)];
        let mut cache = KvCache::new(specs, 16_384, KvPrecision::F32).unwrap();

        for pos in 0..250usize {
            let k = vec![pos as f32; head_dim];
            let v = vec![-(pos as f32); head_dim];
            cache.append_kv(0, pos, &k, &v).unwrap();
        }

        let stats = cache.stats();
        assert_eq!(stats.pages_allocated, 2);
        assert_eq!(stats.allocated_bytes, window_size * 2 * head_dim * 4);
        assert_eq!(cache.valid_range(0, 250), 150..250);

        let mut dst = vec![0.0f32; head_dim];
        for pos in 150..250usize {
            cache.read_k_head(0, pos, 0, &mut dst).unwrap();
            assert_eq!(dst[0], pos as f32);
        }
    }

    #[test]
    fn truncate_clear_and_shrink_have_zero_memory_growth_across_50_turns() {
        let specs = vec![
            KvLayerSpec::full_attention(0, 2, 64),
            KvLayerSpec::sliding_window(1, 2, 64, 32),
            KvLayerSpec::short_conv(2, 128, 7),
            KvLayerSpec::gated_delta_net(3, 64, 4, 4, 32, 32),
        ];
        let mut cache = KvCache::new(specs, 4096, KvPrecision::Q8_0).unwrap();
        let fixed_recurrent_bytes = cache.stats().recurrent_state_bytes;
        assert!(fixed_recurrent_bytes > 0);

        let k = synthetic_vec(2 * 64, 21);
        let v = synthetic_vec(2 * 64, 29);

        // Phase A: 50 turns with clear() + shrink_to_fit() -> returns to 0 KV pages each turn.
        let mut peak_bytes = 0usize;
        for turn in 0..50usize {
            for pos in 0..140usize {
                cache.append_kv(0, pos, &k, &v).unwrap();
                cache.append_kv(1, pos, &k, &v).unwrap();
            }
            cache
                .shortconv_state_mut(2)
                .unwrap()
                .push(&vec![1.0; 128])
                .unwrap();
            cache.gdn_state_mut(3).unwrap().state_slice_mut()[0] = (turn + 1) as f32;

            let turn_peak = cache.stats().allocated_bytes;
            if turn == 0 {
                peak_bytes = turn_peak;
            } else {
                assert_eq!(turn_peak, peak_bytes, "memory grew on turn {turn}");
            }

            // Truncate full attention down to 1 page and shrink.
            cache.truncate(60);
            cache.shrink_to_fit();
            assert_eq!(cache.attention_layer(0).unwrap().pages_allocated(), 1);

            // Clear and release all KV pages; verify recurrent states are zeroed.
            cache.clear();
            cache.shrink_to_fit();
            let after = cache.stats();
            assert_eq!(after.seq_len, 0);
            assert_eq!(after.pages_allocated, 0);
            assert_eq!(after.allocated_bytes, fixed_recurrent_bytes);
            assert!(cache
                .shortconv_state(2)
                .unwrap()
                .as_slice()
                .iter()
                .all(|&x| x == 0.0));
            assert!(cache
                .gdn_state(3)
                .unwrap()
                .state_slice()
                .iter()
                .all(|&x| x == 0.0));
        }

        // Phase B: 50 turns with clear() WITHOUT shrink_to_fit() -> warm page reuse, zero growth.
        for turn in 0..50usize {
            for pos in 0..140usize {
                cache.append_kv(0, pos, &k, &v).unwrap();
                cache.append_kv(1, pos, &k, &v).unwrap();
            }
            assert_eq!(
                cache.stats().allocated_bytes,
                peak_bytes,
                "warm-reuse memory grew on turn {turn}"
            );
            cache.clear();
        }
    }

    #[test]
    fn recommend_kv_precision_handles_low_end_2gb_and_16gb_hosts() {
        // Hybrid topology: 16 FullAttention + 16 SWA (w=1024) + 8 ShortConv.
        let mut specs = Vec::new();
        for i in 0..16 {
            specs.push(KvLayerSpec::full_attention(i, 4, 128));
        }
        for i in 16..32 {
            specs.push(KvLayerSpec::sliding_window(i, 4, 128, 1024));
        }
        for i in 32..40 {
            specs.push(KvLayerSpec::short_conv(i, 2048, 7));
        }

        let weight_bytes = 1_300 * 1024 * 1024u64; // 1.30 GiB model weights

        // 1) 2 GiB laptop at 32K context: F16 (~1056 MiB) and Q8_0 (~561 MiB) do not
        //    fit inside ~440 MiB KV budget -> selects RotatedQ4_0 (~297 MiB) cleanly!
        let plan_2g_fit = recommend_kv_precision(2048, weight_bytes, &specs, 32_768);
        assert_eq!(plan_2g_fit.recommended_precision, KvPrecision::RotatedQ4_0);
        assert!(plan_2g_fit.fits_in_ram);
        assert!(!plan_2g_fit.context_capped);
        assert_eq!(plan_2g_fit.effective_context, 32_768);
        assert_eq!(plan_2g_fit.recurrent_state_bytes, 8 * 6 * 2048 * 4);
        assert!(plan_2g_fit.f16_kv_bytes > plan_2g_fit.q8_0_kv_bytes);
        assert!(plan_2g_fit.q8_0_kv_bytes > plan_2g_fit.rotated_q4_0_kv_bytes);

        // 2) 2 GiB laptop at 131K context: even RotatedQ4_0 exceeds RAM -> safely caps
        //    effective_context below requested_ctx so the machine never OOMs!
        let plan_2g_cap = recommend_kv_precision(2048, weight_bytes, &specs, 131_072);
        assert_eq!(plan_2g_cap.recommended_precision, KvPrecision::RotatedQ4_0);
        assert!(plan_2g_cap.fits_in_ram);
        assert!(plan_2g_cap.context_capped);
        assert!(plan_2g_cap.effective_context > 0);
        assert!(plan_2g_cap.effective_context < 131_072);
        assert!(
            plan_2g_cap.planned_kv_bytes + plan_2g_cap.recurrent_state_bytes
                <= plan_2g_cap.kv_budget_bytes
        );

        // Can build a KvCache directly from the capped plan without error.
        let built = KvCache::from_budget_plan(specs.clone(), &plan_2g_cap).unwrap();
        assert_eq!(built.precision(), KvPrecision::RotatedQ4_0);
        assert_eq!(built.max_context(), plan_2g_cap.effective_context);

        // 3) 16 GiB workstation at 32K context -> selects full F16 with no cap!
        let plan_16g = recommend_kv_precision(16_384, weight_bytes, &specs, 32_768);
        assert_eq!(plan_16g.recommended_precision, KvPrecision::F16);
        assert!(plan_16g.fits_in_ram);
        assert!(!plan_16g.context_capped);
        assert_eq!(plan_16g.effective_context, 32_768);

        // 4) Impossible weights (> available RAM) -> honest fits_in_ram = false, no panic.
        let plan_oom = recommend_kv_precision(1024, 4 * 1024 * 1024 * 1024, &specs, 8192);
        assert!(!plan_oom.fits_in_ram);
        assert_eq!(plan_oom.effective_context, 0);
        assert!(plan_oom.context_capped);
    }

    #[test]
    fn shortconv_and_gdn_state_ring_zeroing_and_bounds_checks() {
        // LFM3 ShortConv: kernel_len=7 -> 6 * 2048 * 4 B = 48 KiB exactly.
        // Qwen3.5 / Bonsai GDN: conv_kernel=4, conv_channels=64, 4 heads x 16 x 32.
        let specs = vec![
            KvLayerSpec::short_conv(0, 2048, 7),
            KvLayerSpec::gated_delta_net(1, 64, 4, 4, 16, 32),
        ];
        let mut cache = KvCache::new(specs, 256, KvPrecision::Q8_0).unwrap();

        let sc = cache.shortconv_state(0).unwrap();
        assert_eq!(sc.allocated_bytes(), 6 * 2048 * 4);
        assert_eq!(sc.history_len(), 6);

        // Wrong layer kind & out-of-bounds accessors fail cleanly.
        assert!(cache.gdn_state(0).is_err());
        assert!(cache.shortconv_state(1).is_err());
        assert!(cache.attention_layer(0).is_err());
        assert!(cache.shortconv_state(99).is_err());
        assert!(cache.gdn_state(99).is_err());

        // Push 10 distinct vectors into 6-slot ShortConv ring and verify lag ordering.
        {
            let sc_mut = cache.shortconv_state_mut(0).unwrap();
            assert!(sc_mut.push(&[0.0; 10]).is_err()); // width mismatch
            for step in 1..=10usize {
                let vec_in = vec![step as f32; 2048];
                sc_mut.push(&vec_in).unwrap();
            }
            assert!(sc_mut.history_lag(0).is_err());
            assert!(sc_mut.history_lag(7).is_err());
            for lag in 1..=6usize {
                let expected = (11 - lag) as f32;
                assert_eq!(sc_mut.history_lag(lag).unwrap()[0], expected);
            }
        }

        // Mutate GatedDeltaNet recurrent head + conv ring and check bounds.
        {
            let gdn_mut = cache.gdn_state_mut(1).unwrap();
            assert_eq!(gdn_mut.allocated_bytes(), (3 * 64 + 4 * 16 * 32) * 4);
            assert!(gdn_mut.head_state(4).is_err());
            assert!(gdn_mut.head_state_mut(4).is_err());
            gdn_mut.head_state_mut(2).unwrap()[5] = 42.5;
            gdn_mut.conv_mut().push(&vec![3.25; 64]).unwrap();
            assert_eq!(gdn_mut.head_state(2).unwrap()[5], 42.5);
            assert_eq!(gdn_mut.conv().history_lag(1).unwrap()[0], 3.25);
        }

        // clear() zeroes both ShortConv and GatedDeltaNet buffers and resets cursors.
        cache.clear();
        let sc_after = cache.shortconv_state(0).unwrap();
        assert_eq!(sc_after.cursor(), 0);
        assert!(sc_after.as_slice().iter().all(|&x| x == 0.0));
        let gdn_after = cache.gdn_state(1).unwrap();
        assert_eq!(gdn_after.conv().cursor(), 0);
        assert!(gdn_after.conv().as_slice().iter().all(|&x| x == 0.0));
        assert!(gdn_after.state_slice().iter().all(|&x| x == 0.0));
    }

    #[test]
    fn stats_and_budget_plan_serialize_cleanly() {
        let specs = vec![KvLayerSpec::full_attention(0, 2, 64)];
        let plan = recommend_kv_precision(4096, 512 * 1024 * 1024, &specs, 4096);
        let plan_json = serde_json::to_string(&plan).unwrap();
        let plan_back: KvCacheBudgetPlan = serde_json::from_str(&plan_json).unwrap();
        assert_eq!(plan, plan_back);

        let cache = KvCache::from_budget_plan(specs, &plan).unwrap();
        let stats = cache.stats();
        let stats_json = serde_json::to_string(&stats).unwrap();
        let stats_back: KvCacheStats = serde_json::from_str(&stats_json).unwrap();
        assert_eq!(stats, stats_back);
    }

    #[test]
    fn resolve_auto_kv_plan_supports_low_ram_mmap_streaming_and_rejects_guaranteed_oom() {
        let bonsai_like_specs: Vec<KvLayerSpec> = (0..64)
            .map(|l| {
                if (l + 1) % 4 == 0 {
                    KvLayerSpec::full_attention(l, 4, 256)
                } else {
                    KvLayerSpec::gated_delta_net(l, 10_240, 4, 48, 128, 128)
                }
            })
            .collect();
        let bonsai_weight_bytes = 5_717 * 1024 * 1024u64;

        // 1. Ample RAM (32 GiB): fits without mmap streaming, chooses Q8_0.
        let ample = resolve_auto_kv_plan(
            32_768,
            bonsai_weight_bytes,
            true,
            &bonsai_like_specs,
            32_768,
        )
        .unwrap();
        assert_eq!(ample.precision, KvPrecision::Q8_0);
        assert_eq!(ample.effective_context, 32_768);
        assert!(!ample.mmap_streaming_fallback);

        // 2. Low-end 8 GiB host with 4.5 GiB immediately free RAM and read-only
        //    mmap weights: succeeds via demand-paged mmap streaming + RotatedQ4_0.
        let low_ram_mmap =
            resolve_auto_kv_plan(4_608, bonsai_weight_bytes, true, &bonsai_like_specs, 32_768)
                .unwrap();
        assert_eq!(low_ram_mmap.precision, KvPrecision::RotatedQ4_0);
        assert!(low_ram_mmap.mmap_streaming_fallback);
        assert!(low_ram_mmap.effective_context > 0);

        // 3. Same host WITHOUT mmap (heap-copied weights): must reject cleanly.
        assert!(resolve_auto_kv_plan(
            4_608,
            bonsai_weight_bytes,
            false,
            &bonsai_like_specs,
            32_768
        )
        .is_err());

        // 4. Tiny 256 MiB host where even fixed 150 MiB GDN recurrent state
        //    cannot fit inside half of available RAM: must reject before OOM.
        assert!(
            resolve_auto_kv_plan(256, bonsai_weight_bytes, true, &bonsai_like_specs, 4_096)
                .is_err()
        );
    }

    #[test]
    fn can_truncate_prefix_losslessly_catches_swa_wrap_and_recurrent_layers() {
        // 1. SWA cache with window = 512 (plus a larger SWA window = 1024): min_swa_window == 512.
        let swa_specs = vec![
            KvLayerSpec::full_attention(0, 1, 32),
            KvLayerSpec::sliding_window(1, 1, 32, 512),
            KvLayerSpec::sliding_window(2, 1, 32, 1024),
        ];
        let mut swa_cache = KvCache::new(swa_specs, 2048, KvPrecision::Q8_0).unwrap();
        assert_eq!(swa_cache.min_swa_window(), Some(512));
        assert!(!swa_cache.has_recurrent_layers());

        let k = synthetic_vec(32, 1);
        let v = synthetic_vec(32, 2);

        // Append 300 tokens (< window 512): truncation to 100 is strictly lossless.
        for pos in 0..300usize {
            swa_cache.append_kv(0, pos, &k, &v).unwrap();
            swa_cache.append_kv(1, pos, &k, &v).unwrap();
            swa_cache.append_kv(2, pos, &k, &v).unwrap();
        }
        assert_eq!(swa_cache.seq_len(), 300);
        assert!(swa_cache.can_truncate_prefix_losslessly(100));
        assert!(swa_cache.can_truncate_prefix_losslessly(300));
        assert!(swa_cache.can_truncate_prefix_losslessly(0));
        assert!(!swa_cache.can_truncate_prefix_losslessly(301));

        // Append through 600 tokens (> window 512): ring wrapped and overwrote 0..88.
        for pos in 300..600usize {
            swa_cache.append_kv(0, pos, &k, &v).unwrap();
            swa_cache.append_kv(1, pos, &k, &v).unwrap();
            swa_cache.append_kv(2, pos, &k, &v).unwrap();
        }
        assert_eq!(swa_cache.seq_len(), 600);
        assert!(
            !swa_cache.can_truncate_prefix_losslessly(550),
            "SWA wrap-around overwrite at seq_len=600, window=512 must reject target=550"
        );
        assert!(
            !swa_cache.can_truncate_prefix_losslessly(100),
            "SWA wrap-around overwrite must reject target=100"
        );
        assert!(
            swa_cache.can_truncate_prefix_losslessly(600),
            "exact tip continuation target == seq_len requires no rollback"
        );
        assert!(!swa_cache.can_truncate_prefix_losslessly(601));

        // Even after a manual truncate to 400 (<= 512), evicted_before=88 > 0 must still block lossless truncate!
        swa_cache.truncate(400);
        assert!(!swa_cache.can_truncate_prefix_losslessly(300));

        // 2. FullAttention-only cache: min_swa_window == None, any target <= seq_len is lossless.
        let full_specs = vec![KvLayerSpec::full_attention(0, 2, 32)];
        let mut full_cache = KvCache::new(full_specs, 1024, KvPrecision::F16).unwrap();
        assert_eq!(full_cache.min_swa_window(), None);
        assert!(!full_cache.has_recurrent_layers());
        let k2 = synthetic_vec(64, 3);
        let v2 = synthetic_vec(64, 4);
        for pos in 0..600usize {
            full_cache.append_kv(0, pos, &k2, &v2).unwrap();
        }
        assert!(full_cache.can_truncate_prefix_losslessly(550));
        assert!(full_cache.can_truncate_prefix_losslessly(100));
        assert!(full_cache.can_truncate_prefix_losslessly(0));
        assert!(!full_cache.can_truncate_prefix_losslessly(601));

        // 3. Hybrid recurrent cache (ShortConv + GatedDeltaNet): cannot truncate backwards losslessly.
        let rec_specs = vec![
            KvLayerSpec::full_attention(0, 1, 32),
            KvLayerSpec::short_conv(1, 64, 4),
            KvLayerSpec::gated_delta_net(2, 32, 4, 2, 8, 8),
        ];
        let mut rec_cache = KvCache::new(rec_specs, 512, KvPrecision::Q8_0).unwrap();
        assert_eq!(rec_cache.min_swa_window(), None);
        assert!(rec_cache.has_recurrent_layers());
        for pos in 0..20usize {
            rec_cache.append_kv(0, pos, &k, &v).unwrap();
        }
        assert!(!rec_cache.can_truncate_prefix_losslessly(10));
        assert!(!rec_cache.can_truncate_prefix_losslessly(0));
        assert!(rec_cache.can_truncate_prefix_losslessly(20));
        assert!(!rec_cache.can_truncate_prefix_losslessly(21));
    }

    #[test]
    fn prefix_checkpoint_capture_append_50_and_restore_is_bit_identical() {
        let head_dim = 64usize;
        let n_kv_heads = 2usize;
        let swa_window = 32usize;
        let sc_channels = 48usize;
        let sc_kernel = 5usize; // history_len = 4
        let gdn_conv_ch = 32usize;
        let gdn_conv_k = 4usize; // history_len = 3
        let gdn_heads = 4usize;
        let gdn_kd = 16usize;
        let gdn_vd = 16usize;

        for precision in [
            KvPrecision::F32,
            KvPrecision::Q8_0,
            KvPrecision::RotatedQ4_0,
        ] {
            let specs = vec![
                KvLayerSpec::full_attention(0, n_kv_heads, head_dim),
                KvLayerSpec::sliding_window(1, n_kv_heads, head_dim, swa_window),
                KvLayerSpec::short_conv(2, sc_channels, sc_kernel),
                KvLayerSpec::gated_delta_net(3, gdn_conv_ch, gdn_conv_k, gdn_heads, gdn_kd, gdn_vd),
            ];
            let mut cache = KvCache::new(specs, 512, precision).unwrap();

            // Helper to deterministically step all 4 layers at token position `pos` with branch `salt`.
            let step_token = |c: &mut KvCache, pos: usize, salt: usize| {
                let k = synthetic_vec(n_kv_heads * head_dim, pos * 17 + salt * 997 + 1);
                let v = synthetic_vec(n_kv_heads * head_dim, pos * 19 + salt * 997 + 2);
                c.append_kv(0, pos, &k, &v).unwrap();
                c.append_kv(1, pos, &k, &v).unwrap();

                let sc_in = synthetic_vec(sc_channels, pos * 23 + salt * 997 + 3);
                c.shortconv_state_mut(2).unwrap().push(&sc_in).unwrap();

                let gdn_conv_in = synthetic_vec(gdn_conv_ch, pos * 29 + salt * 997 + 4);
                let gdn = c.gdn_state_mut(3).unwrap();
                gdn.conv_mut().push(&gdn_conv_in).unwrap();
                for h in 0..gdn_heads {
                    let mat = gdn.head_state_mut(h).unwrap();
                    for (i, slot) in mat.iter_mut().enumerate() {
                        *slot = *slot * 0.95
                            + (((pos + h * 7 + i + salt * 13) % 31) as f32 - 15.0) * 0.01;
                    }
                }
            };

            // Prefill 45 tokens (past SWA window 32 so ring has wrapped with evicted_before = 13).
            let capture_len = 45usize;
            for pos in 0..capture_len {
                step_token(&mut cache, pos, 0);
            }
            assert_eq!(cache.seq_len(), capture_len);
            assert_eq!(cache.valid_range(0, capture_len), 0..45);
            assert_eq!(cache.valid_range(1, capture_len), 13..45);

            // Record exact ground-truth state at capture time.
            let mut ref_full_k = Vec::new();
            let mut ref_full_v = Vec::new();
            let mut tmp_k = vec![0.0f32; head_dim];
            let mut tmp_v = vec![0.0f32; head_dim];
            for pos in 0..capture_len {
                for h in 0..n_kv_heads {
                    cache.read_k_head(0, pos, h, &mut tmp_k).unwrap();
                    cache.read_v_head(0, pos, h, &mut tmp_v).unwrap();
                    ref_full_k.push(tmp_k.clone());
                    ref_full_v.push(tmp_v.clone());
                }
            }
            let mut ref_swa_k = Vec::new();
            let mut ref_swa_v = Vec::new();
            for pos in 13..capture_len {
                for h in 0..n_kv_heads {
                    cache.read_k_head(1, pos, h, &mut tmp_k).unwrap();
                    cache.read_v_head(1, pos, h, &mut tmp_v).unwrap();
                    ref_swa_k.push(tmp_k.clone());
                    ref_swa_v.push(tmp_v.clone());
                }
            }
            let ref_sc_cursor = cache.shortconv_state(2).unwrap().cursor();
            let ref_sc_lags: Vec<Vec<f32>> = (1..sc_kernel)
                .map(|lag| {
                    cache
                        .shortconv_state(2)
                        .unwrap()
                        .history_lag(lag)
                        .unwrap()
                        .to_vec()
                })
                .collect();
            let ref_gdn_conv_cursor = cache.gdn_state(3).unwrap().conv().cursor();
            let ref_gdn_conv_lags: Vec<Vec<f32>> = (1..gdn_conv_k)
                .map(|lag| {
                    cache
                        .gdn_state(3)
                        .unwrap()
                        .conv()
                        .history_lag(lag)
                        .unwrap()
                        .to_vec()
                })
                .collect();
            let ref_gdn_heads: Vec<Vec<f32>> = (0..gdn_heads)
                .map(|h| cache.gdn_state(3).unwrap().head_state(h).unwrap().to_vec())
                .collect();

            // Capture compact checkpoint (FullAttention must contribute 0 bytes!).
            let prefix_tokens: Vec<u32> = (1000..1000 + capture_len as u32).collect();
            let hash = KvPrefixCheckpoint::hash_token_ids(&prefix_tokens);
            let ckpt = cache.capture_prefix_checkpoint().with_token_hash(hash);
            assert_eq!(ckpt.seq_len(), capture_len);
            assert_eq!(ckpt.token_hash(), hash);
            assert_eq!(ckpt.precision(), precision);
            assert_eq!(ckpt.num_layers(), 4);

            let expected_ckpt_bytes = cache.attention_layer(1).unwrap().allocated_bytes()
                + cache.shortconv_state(2).unwrap().allocated_bytes()
                + cache.gdn_state(3).unwrap().allocated_bytes();
            assert_eq!(KvCache::checkpoint_bytes(&ckpt), expected_ckpt_bytes);
            assert_eq!(checkpoint_bytes(&ckpt), expected_ckpt_bytes);
            assert!(
                KvCache::checkpoint_bytes(&ckpt) < cache.stats().allocated_bytes,
                "FullAttention pages must NOT be duplicated inside KvPrefixCheckpoint"
            );

            // Append 50 more tokens (45..95), completely wrapping the 32-token SWA ring
            // and heavily mutating ShortConv + GatedDeltaNet states.
            for pos in capture_len..(capture_len + 50) {
                step_token(&mut cache, pos, 1);
            }
            assert_eq!(cache.seq_len(), capture_len + 50);
            assert_eq!(cache.valid_range(1, capture_len + 50), 63..95);

            // Restore checkpoint and verify 100% bit-identical state across every layer.
            cache.restore_prefix_checkpoint(&ckpt).unwrap();
            assert_eq!(cache.seq_len(), capture_len);
            assert_eq!(cache.valid_range(0, capture_len), 0..45);
            assert_eq!(cache.valid_range(1, capture_len), 13..45);
            assert!(cache.read_k_head(1, 12, 0, &mut tmp_k).is_err());

            let mut idx = 0usize;
            for pos in 0..capture_len {
                for h in 0..n_kv_heads {
                    cache.read_k_head(0, pos, h, &mut tmp_k).unwrap();
                    cache.read_v_head(0, pos, h, &mut tmp_v).unwrap();
                    assert_eq!(
                        tmp_k.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                        ref_full_k[idx]
                            .iter()
                            .map(|v| v.to_bits())
                            .collect::<Vec<_>>(),
                        "{precision} FullAttention K mismatch at pos={pos} head={h}"
                    );
                    assert_eq!(
                        tmp_v.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                        ref_full_v[idx]
                            .iter()
                            .map(|v| v.to_bits())
                            .collect::<Vec<_>>(),
                        "{precision} FullAttention V mismatch at pos={pos} head={h}"
                    );
                    idx += 1;
                }
            }

            let mut swa_idx = 0usize;
            for pos in 13..capture_len {
                for h in 0..n_kv_heads {
                    cache.read_k_head(1, pos, h, &mut tmp_k).unwrap();
                    cache.read_v_head(1, pos, h, &mut tmp_v).unwrap();
                    assert_eq!(
                        tmp_k.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                        ref_swa_k[swa_idx]
                            .iter()
                            .map(|v| v.to_bits())
                            .collect::<Vec<_>>(),
                        "{precision} SWA K mismatch at pos={pos} head={h}"
                    );
                    assert_eq!(
                        tmp_v.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                        ref_swa_v[swa_idx]
                            .iter()
                            .map(|v| v.to_bits())
                            .collect::<Vec<_>>(),
                        "{precision} SWA V mismatch at pos={pos} head={h}"
                    );
                    swa_idx += 1;
                }
            }

            assert_eq!(cache.shortconv_state(2).unwrap().cursor(), ref_sc_cursor);
            for lag in 1..sc_kernel {
                let got = cache.shortconv_state(2).unwrap().history_lag(lag).unwrap();
                assert_eq!(
                    got.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    ref_sc_lags[lag - 1]
                        .iter()
                        .map(|v| v.to_bits())
                        .collect::<Vec<_>>(),
                    "{precision} ShortConv lag={lag} mismatch"
                );
            }

            assert_eq!(
                cache.gdn_state(3).unwrap().conv().cursor(),
                ref_gdn_conv_cursor
            );
            for lag in 1..gdn_conv_k {
                let got = cache.gdn_state(3).unwrap().conv().history_lag(lag).unwrap();
                assert_eq!(
                    got.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    ref_gdn_conv_lags[lag - 1]
                        .iter()
                        .map(|v| v.to_bits())
                        .collect::<Vec<_>>(),
                    "{precision} GDN conv lag={lag} mismatch"
                );
            }
            for (h, ref_head) in ref_gdn_heads.iter().enumerate() {
                let got = cache.gdn_state(3).unwrap().head_state(h).unwrap();
                assert_eq!(
                    got.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    ref_head.iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
                    "{precision} GDN head={h} matrix mismatch"
                );
            }

            // Branching multi-turn reuse: append a second distinct continuation and restore again.
            for pos in capture_len..(capture_len + 20) {
                step_token(&mut cache, pos, 2);
            }
            cache.restore_prefix_checkpoint(&ckpt).unwrap();
            assert_eq!(cache.seq_len(), capture_len);
            assert_eq!(
                cache.gdn_state(3).unwrap().head_state(0).unwrap(),
                ref_gdn_heads[0].as_slice()
            );

            // Clearing the cache sets seq_len = 0 < ckpt.seq_len -> restore must reject honestly.
            cache.clear();
            assert!(cache.restore_prefix_checkpoint(&ckpt).is_err());
        }

        // Mismatched topology / precision must fail atomically without mutating target cache.
        let specs_a = vec![KvLayerSpec::full_attention(0, 2, 64)];
        let specs_b = vec![KvLayerSpec::sliding_window(0, 2, 64, 32)];
        let mut cache_a = KvCache::new(specs_a, 128, KvPrecision::F32).unwrap();
        let mut cache_b = KvCache::new(specs_b, 128, KvPrecision::F32).unwrap();
        let k = synthetic_vec(128, 7);
        let v = synthetic_vec(128, 8);
        cache_a.append_kv(0, 0, &k, &v).unwrap();
        cache_b.append_kv(0, 0, &k, &v).unwrap();
        let ckpt_a = cache_a.capture_prefix_checkpoint();
        assert!(cache_b.restore_prefix_checkpoint(&ckpt_a).is_err());
        assert_eq!(cache_b.seq_len(), 1);
    }

    /// Reference two-pass attention (`dot_q_k_head` + `softmax` + `axpy_v_head`)
    /// used to verify FlashAttention-2 streaming online-softmax parity across all
    /// precisions, softcaps, SWA wrap-arounds, and head dimensions.
    #[allow(clippy::too_many_arguments)]
    fn reference_two_pass_attention_head(
        layer: &PagedKvLayer,
        valid_range: Range<usize>,
        kv_head: usize,
        q_head: &[f32],
        scale: f32,
        attn_logit_softcap: Option<f32>,
        out_head: &mut [f32],
        scratch: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        out_head.fill(0.0);
        if valid_range.is_empty() {
            return Ok(());
        }
        let mut scores = Vec::with_capacity(valid_range.len());
        let mut max_score = f32::NEG_INFINITY;
        for pos in valid_range.clone() {
            let dot = layer.dot_q_k_head(pos, kv_head, q_head, scratch, isa)?;
            let mut s = dot * scale;
            if let Some(cap) = attn_logit_softcap {
                if cap > 0.0 {
                    s = (s / cap).tanh() * cap;
                }
            }
            if s > max_score {
                max_score = s;
            }
            scores.push(s);
        }
        let mut exp_sum = 0.0f32;
        for s in scores.iter_mut() {
            let e = (*s - max_score).exp();
            *s = e;
            exp_sum += e;
        }
        let inv_sum = 1.0 / exp_sum;
        for (pos, s) in valid_range.zip(scores) {
            layer.axpy_v_head(pos, kv_head, s * inv_sum, out_head, scratch)?;
        }
        Ok(())
    }

    #[test]
    fn rotated_q4_0_direct_dot_and_axpy_match_decoded_via_orthogonal_invariance() {
        let isa = detect_cpu_isa();
        for &head_dim in &[64usize, 80, 96, 128, 256] {
            let n_kv_heads = 2usize;
            let specs = vec![KvLayerSpec::full_attention(0, n_kv_heads, head_dim)];
            let mut cache = KvCache::new(specs, 64, KvPrecision::RotatedQ4_0).unwrap();
            for pos in 0..8usize {
                let k = synthetic_vec(n_kv_heads * head_dim, pos * 13 + 3);
                let v = synthetic_vec(n_kv_heads * head_dim, pos * 17 + 5);
                cache.append_kv(0, pos, &k, &v).unwrap();
            }

            let layer = cache.attention_layer(0).unwrap();
            let padded = layer.padded_head_dim();
            let q_head = synthetic_vec(head_dim, 99);
            let mut q_rot = vec![0.0f32; padded];
            q_rot[..head_dim].copy_from_slice(&q_head);
            fwht_normalized_inplace(&mut q_rot, layer.rot_block_size()).unwrap();

            let mut scratch = vec![0.0f32; cache.required_scratch_len().max(padded)];
            let mut out_rot = vec![0.0f32; padded];
            let mut out_ref = vec![0.0f32; head_dim];

            for pos in 0..8usize {
                let weight = 0.05 * (pos as f32 + 1.0);
                for &test_isa in &[CpuIsa::Scalar, isa] {
                    let dot_rot = layer
                        .dot_q_k_rotated_head(pos, 1, &q_rot, test_isa)
                        .unwrap();
                    let dot_ref = layer
                        .dot_q_k_head(pos, 1, &q_head, &mut scratch, test_isa)
                        .unwrap();
                    assert!(
                        (dot_rot - dot_ref).abs() < 1e-4,
                        "head_dim={head_dim} pos={pos} isa={test_isa:?}: dot_rot={dot_rot} vs dot_ref={dot_ref}"
                    );
                }
                layer
                    .axpy_v_rotated_head(pos, 1, weight, &mut out_rot, isa)
                    .unwrap();
                layer
                    .axpy_v_head(pos, 1, weight, &mut out_ref, &mut scratch)
                    .unwrap();
            }

            fwht_normalized_inplace(&mut out_rot, layer.rot_block_size()).unwrap();
            for i in 0..head_dim {
                assert!(
                    (out_rot[i] - out_ref[i]).abs() < 1e-4,
                    "head_dim={head_dim} idx={i}: out_rot={} vs out_ref={}",
                    out_rot[i],
                    out_ref[i]
                );
            }

            // Bad padded length must error cleanly.
            assert!(layer
                .dot_q_k_rotated_head(0, 0, &q_rot[..padded - 1], isa)
                .is_err());
            assert!(layer
                .axpy_v_rotated_head(0, 0, 1.0, &mut out_rot[..padded - 1], isa)
                .is_err());
        }

        // Calling rotated-domain methods on non-RotatedQ4_0 precisions must fail cleanly.
        for precision in [KvPrecision::F32, KvPrecision::F16, KvPrecision::Q8_0] {
            let specs = vec![KvLayerSpec::full_attention(0, 1, 64)];
            let mut cache = KvCache::new(specs, 16, precision).unwrap();
            let kv = synthetic_vec(64, 1);
            cache.append_kv(0, 0, &kv, &kv).unwrap();
            let layer = cache.attention_layer(0).unwrap();
            let mut out = vec![0.0f32; 64];
            assert!(layer.dot_q_k_rotated_head(0, 0, &kv, isa).is_err());
            assert!(layer.axpy_v_rotated_head(0, 0, 1.0, &mut out, isa).is_err());
        }
    }

    #[test]
    fn flash_attention_head_matches_two_pass_across_all_precisions_softcap_and_non_pow2_dims() {
        let isa = detect_cpu_isa();
        let all_precisions = [
            KvPrecision::F32,
            KvPrecision::F16,
            KvPrecision::Q8_0,
            KvPrecision::RotatedQ4_0,
        ];

        for &head_dim in &[64usize, 80, 96, 128] {
            let n_kv_heads = 2usize;
            let seq_len = 90usize; // spans 2 pages (64 + 26)
            let scale = 1.0 / (head_dim as f32).sqrt();
            let q_head = synthetic_vec(head_dim, 41);

            for precision in all_precisions {
                let specs = vec![KvLayerSpec::full_attention(0, n_kv_heads, head_dim)];
                let mut cache = KvCache::new(specs, 256, precision).unwrap();
                for pos in 0..seq_len {
                    let k = synthetic_vec(n_kv_heads * head_dim, pos * 31 + 7);
                    let v = synthetic_vec(n_kv_heads * head_dim, pos * 37 + 11);
                    cache.append_kv(0, pos, &k, &v).unwrap();
                }

                let range = cache.valid_range(0, seq_len);
                let mut ref_scratch = vec![
                    0.0f32;
                    cache
                        .required_scratch_len()
                        .max(head_dim.next_multiple_of(32))
                ];
                let mut flash_scratch = vec![0.0f32; cache.required_scratch_len()];

                for &softcap in &[None, Some(0.0f32), Some(50.0f32), Some(5.0f32)] {
                    for &test_isa in &[CpuIsa::Scalar, isa] {
                        let mut out_ref = vec![0.0f32; head_dim];
                        let mut out_flash = vec![99.0f32; head_dim];

                        reference_two_pass_attention_head(
                            cache.attention_layer(0).unwrap(),
                            range.clone(),
                            1,
                            &q_head,
                            scale,
                            softcap,
                            &mut out_ref,
                            &mut ref_scratch,
                            test_isa,
                        )
                        .unwrap();
                        cache
                            .flash_attention_head(
                                0,
                                range.clone(),
                                1,
                                &q_head,
                                scale,
                                softcap,
                                &mut out_flash,
                                &mut flash_scratch,
                                test_isa,
                            )
                            .unwrap();

                        let max_diff = out_ref
                            .iter()
                            .zip(out_flash.iter())
                            .fold(0.0f32, |m, (&a, &b)| m.max((a - b).abs()));
                        assert!(
                            max_diff < 1e-4,
                            "flash_attention parity mismatch: precision={precision} head_dim={head_dim} softcap={softcap:?} isa={test_isa:?} max_diff={max_diff}"
                        );
                    }
                }

                // Empty valid_range zeroes out_head cleanly.
                let mut out_empty = vec![123.0f32; head_dim];
                cache
                    .flash_attention_head(
                        0,
                        0..0,
                        0,
                        &q_head,
                        scale,
                        None,
                        &mut out_empty,
                        &mut flash_scratch,
                        isa,
                    )
                    .unwrap();
                assert!(out_empty.iter().all(|&x| x == 0.0));
            }
        }
    }

    #[test]
    fn flash_attention_head_handles_swa_ring_wraparound_and_large_head_dim() {
        let isa = detect_cpu_isa();

        // 1) Single-page SWA wrap-around (window=64, seq_len=150) & multi-page SWA (window=100, seq_len=250)
        //    across all 4 precisions with Gemma3 softcap=Some(50.0).
        for &(window, seq_len, head_dim) in &[(64usize, 150usize, 80usize), (100, 250, 128)] {
            let n_kv_heads = 2usize;
            let scale = 1.0 / (head_dim as f32).sqrt();
            let q_head = synthetic_vec(head_dim, 77);

            for precision in [
                KvPrecision::F32,
                KvPrecision::F16,
                KvPrecision::Q8_0,
                KvPrecision::RotatedQ4_0,
            ] {
                let specs = vec![KvLayerSpec::sliding_window(0, n_kv_heads, head_dim, window)];
                let mut cache = KvCache::new(specs, 512, precision).unwrap();
                for pos in 0..seq_len {
                    let k = synthetic_vec(n_kv_heads * head_dim, pos * 23 + 5);
                    let v = synthetic_vec(n_kv_heads * head_dim, pos * 29 + 13);
                    cache.append_kv(0, pos, &k, &v).unwrap();
                }

                let valid = cache.valid_range(0, seq_len);
                assert_eq!(valid, (seq_len - window)..seq_len);

                let mut ref_scratch = vec![0.0f32; cache.required_scratch_len().max(head_dim)];
                let mut flash_scratch = vec![0.0f32; cache.required_scratch_len()];
                let mut out_ref = vec![0.0f32; head_dim];
                let mut out_flash = vec![0.0f32; head_dim];

                reference_two_pass_attention_head(
                    cache.attention_layer(0).unwrap(),
                    valid.clone(),
                    1,
                    &q_head,
                    scale,
                    Some(50.0),
                    &mut out_ref,
                    &mut ref_scratch,
                    isa,
                )
                .unwrap();
                cache
                    .flash_attention_head(
                        0,
                        valid.clone(),
                        1,
                        &q_head,
                        scale,
                        Some(50.0),
                        &mut out_flash,
                        &mut flash_scratch,
                        isa,
                    )
                    .unwrap();

                let max_diff = out_ref
                    .iter()
                    .zip(out_flash.iter())
                    .fold(0.0f32, |m, (&a, &b)| m.max((a - b).abs()));
                assert!(
                    max_diff < 1e-4,
                    "SWA wrap flash_attention mismatch: precision={precision} window={window} seq={seq_len} dim={head_dim} max_diff={max_diff}"
                );

                // Evicted SWA prefix range must be rejected cleanly.
                assert!(cache
                    .flash_attention_head(
                        0,
                        0..seq_len,
                        0,
                        &q_head,
                        scale,
                        None,
                        &mut out_flash,
                        &mut flash_scratch,
                        isa,
                    )
                    .is_err());
            }
        }

        // 2) Large head_dim > STACK_HEAD_SCRATCH_CAP (576 > 512) with both
        //    minimal required_scratch_len() and 2 * padded scratch.
        let large_dim = 576usize;
        let specs = vec![KvLayerSpec::full_attention(0, 1, large_dim)];
        let mut cache = KvCache::new(specs, 64, KvPrecision::RotatedQ4_0).unwrap();
        for pos in 0..16usize {
            let k = synthetic_vec(large_dim, pos * 19 + 1);
            let v = synthetic_vec(large_dim, pos * 23 + 2);
            cache.append_kv(0, pos, &k, &v).unwrap();
        }
        let q = synthetic_vec(large_dim, 55);
        let scale = 1.0 / (large_dim as f32).sqrt();
        let mut ref_scratch = vec![0.0f32; cache.required_scratch_len()];
        let mut out_ref = vec![0.0f32; large_dim];
        reference_two_pass_attention_head(
            cache.attention_layer(0).unwrap(),
            0..16,
            0,
            &q,
            scale,
            None,
            &mut out_ref,
            &mut ref_scratch,
            isa,
        )
        .unwrap();

        for scratch_len in [cache.required_scratch_len(), 2 * large_dim] {
            let mut scratch = vec![0.0f32; scratch_len];
            let mut out_flash = vec![0.0f32; large_dim];
            cache
                .flash_attention_head(
                    0,
                    0..16,
                    0,
                    &q,
                    scale,
                    None,
                    &mut out_flash,
                    &mut scratch,
                    isa,
                )
                .unwrap();
            let max_diff = out_ref
                .iter()
                .zip(out_flash.iter())
                .fold(0.0f32, |m, (&a, &b)| m.max((a - b).abs()));
            assert!(
                max_diff < 1e-4,
                "large head_dim={large_dim} scratch_len={scratch_len} max_diff={max_diff}"
            );
        }

        // 3) Extreme logit dynamic range (alpha & w underflow to 0.0 without NaN).
        let specs = vec![KvLayerSpec::full_attention(0, 1, 64)];
        let mut extreme = KvCache::new(specs, 16, KvPrecision::F32).unwrap();
        extreme
            .append_kv(0, 0, &vec![-50.0f32; 64], &vec![1.0f32; 64])
            .unwrap();
        extreme
            .append_kv(0, 1, &vec![50.0f32; 64], &vec![7.5f32; 64])
            .unwrap();
        extreme
            .append_kv(0, 2, &vec![-50.0f32; 64], &vec![-9.0f32; 64])
            .unwrap();
        let mut out_ext = vec![0.0f32; 64];
        extreme
            .flash_attention_head(
                0,
                0..3,
                0,
                &vec![1.0f32; 64],
                1.0,
                None,
                &mut out_ext,
                &mut [],
                isa,
            )
            .unwrap();
        assert!(out_ext.iter().all(|&x| (x - 7.5).abs() < 1e-5));
    }

    #[test]
    fn rotated_q4_0_o1_flash_attention_matches_and_outperforms_two_pass_at_1024_tokens() {
        let isa = detect_cpu_isa();
        let head_dim = 128usize;
        let seq_len = 1024usize;
        let specs = vec![KvLayerSpec::full_attention(0, 1, head_dim)];
        let mut cache = KvCache::new(specs, 2048, KvPrecision::RotatedQ4_0).unwrap();
        for pos in 0..seq_len {
            let k = synthetic_vec(head_dim, pos * 17 + 3);
            let v = synthetic_vec(head_dim, pos * 29 + 7);
            cache.append_kv(0, pos, &k, &v).unwrap();
        }
        let layer = cache.attention_layer(0).unwrap();
        let q_head = synthetic_vec(head_dim, 123);
        let scale = 1.0 / (head_dim as f32).sqrt();

        let mut scratch = vec![0.0f32; cache.required_scratch_len()];
        let mut out_two_pass = vec![0.0f32; head_dim];
        let mut out_flash = vec![0.0f32; head_dim];

        // Warmup both paths once to verify exact orthogonal-invariance parity.
        reference_two_pass_attention_head(
            layer,
            0..seq_len,
            0,
            &q_head,
            scale,
            Some(50.0),
            &mut out_two_pass,
            &mut scratch,
            isa,
        )
        .unwrap();
        layer
            .flash_attention_head(
                0..seq_len,
                0,
                &q_head,
                scale,
                Some(50.0),
                &mut out_flash,
                &mut scratch,
                isa,
            )
            .unwrap();

        let max_diff = out_two_pass
            .iter()
            .zip(out_flash.iter())
            .fold(0.0f32, |m, (&a, &b)| m.max((a - b).abs()));
        assert!(
            max_diff < 1e-4,
            "1024-token RotatedQ4_0 FlashAttention vs two-pass max_diff={max_diff} >= 1e-4"
        );

        // Benchmark 8 repetitions on 1024-token sequence: O(1) FWHT FlashAttention
        // (2 FWHTs total) must cleanly beat two-pass decode (2048 FWHTs).
        let iters = 8usize;
        let t0 = std::time::Instant::now();
        for _ in 0..iters {
            reference_two_pass_attention_head(
                layer,
                0..seq_len,
                0,
                &q_head,
                scale,
                Some(50.0),
                &mut out_two_pass,
                &mut scratch,
                isa,
            )
            .unwrap();
        }
        let two_pass_elapsed = t0.elapsed();

        let t1 = std::time::Instant::now();
        for _ in 0..iters {
            layer
                .flash_attention_head(
                    0..seq_len,
                    0,
                    &q_head,
                    scale,
                    Some(50.0),
                    &mut out_flash,
                    &mut scratch,
                    isa,
                )
                .unwrap();
        }
        let flash_elapsed = t1.elapsed();

        eprintln!(
            "RotatedQ4_0 1024-token ({iters}x, head_dim={head_dim}, isa={}): two_pass={two_pass_elapsed:?}, flash_o1={flash_elapsed:?}, speedup={:.2}x, max_diff={max_diff:.2e}",
            isa.label(),
            two_pass_elapsed.as_secs_f64() / flash_elapsed.as_secs_f64().max(1e-12),
        );

        assert!(
            flash_elapsed < two_pass_elapsed,
            "expected O(1) RotatedQ4_0 flash_attention ({flash_elapsed:?}) < two-pass ({two_pass_elapsed:?}) at seq_len={seq_len}"
        );
    }

    #[test]
    fn measured_available_ram_refuses_unmeasured_and_preserves_measured_zero() {
        let unmeasured = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":0,"ram_available_measured":false}"#,
        )
        .unwrap();
        assert!(measured_available_ram_mb_for_auto_kv(&unmeasured).is_err());

        let measured_zero = crate::engine::HardwareProfile::from_json_str(
            r#"{"os":"linux","arch":"x86_64","cpu_brand":"EPYC","cpu_cores":8,"cpu_isa":"X86Avx2Fma","ram_total_mb":65536,"ram_available_mb":0,"ram_available_measured":true}"#,
        )
        .unwrap();
        assert_eq!(
            measured_available_ram_mb_for_auto_kv(&measured_zero).unwrap(),
            0
        );

        let specs = vec![KvLayerSpec::full_attention(0, 4, 64)];
        assert!(
            resolve_auto_kv_plan(0, 1024 * 1024, true, &specs, 512).is_err(),
            "measured 0 MiB must never invent a 1 MiB dirty budget"
        );
    }
}
