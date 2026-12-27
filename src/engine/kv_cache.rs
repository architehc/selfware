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
use zeroize::Zeroize;

#[cfg(test)]
thread_local! {
    static FAIL_KV_FA_SPAWN_AT_CHUNK: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

use crate::engine::quant_kernels::{
    axpby_f32_slice, axpy_f32_slice, axpy_q4_0_f32, axpy_q8_0_f32, dequantize_q4_0_block,
    dequantize_q8_0_block, dot_f32_slice, f16_to_f32, f32_to_f16, fwht_normalized_inplace,
    quantize_q4_0_block, quantize_q8_0_block, scale_f32_slice, vec_dot_q4_0_f32, vec_dot_q8_0_f32,
    CpuIsa, BYTES_Q2_0, BYTES_Q4_0, BYTES_Q8_0, QK_Q2_0, QK_Q4_0, QK_Q8_0,
};

/// Default number of token slots allocated per lazy KV-cache page.
pub const DEFAULT_KV_PAGE_TOKENS: usize = 64;

/// Optimal 2-bit Gaussian Lloyd-Max quantization centroids for `N(0, 1)`
/// coordinates produced by normalized Sylvester FWHT rotation.
pub const LLOYD_MAX_Q2_CENTROIDS: [f32; 4] =
    [-1.510_417_6, -0.452_780_04, 0.452_780_04, 1.510_417_6];

/// Positive decision boundary `(0.45278004 + 1.5104176) / 2` for optimal
/// 2-bit Gaussian Lloyd-Max quantization (`-0.9815988, 0.0, +0.9815988`).
pub const LLOYD_MAX_Q2_BOUNDARY: f32 = 0.981_598_8;

/// Encoded byte size of a single 64-element TurboQuant+QJL Key block
/// (`2 B` `f16` RMS scale + `16 B` split-plane 2-bit Gaussian Lloyd-Max codes +
/// `2 B` `f16` residual L2 norm `gamma` + `8 B` 1-bit QJL signs of `H_64 D_2 r`).
pub const BYTES_TURBOQUANT_K3_0: usize = BYTES_Q2_0 + 2 + (QK_Q2_0 / 8);

/// Unbiased 1-bit QJL inner-product scale factor `sqrt(pi / 2) / sqrt(64)` for
/// 64-element normalized-FWHT residual sign projections.
pub const TURBOQUANT_QJL_SCALE_64: f32 = 0.156_664_27;

/// Group element count for Group-Salient Quantized KV ([`KvPrecision::GsqQ4_0`]).
pub const QK_GSQ_Q4: usize = 64;

/// Top-2 salient FP16 outlier trailer bytes per 64-element [`KvPrecision::GsqQ4_0`]
/// group (`2 B` local indices `[i0, i1]` + `4 B` little-endian IEEE-754 `f16` values).
pub const BYTES_GSQ_Q4_SALIENT: usize = 6;

/// Total encoded bytes per 64-element [`KvPrecision::GsqQ4_0`] group
/// (`2 * 18 B` FWHT-rotated `Q4_0` bulk + `6 B` exact FP16 salient outlier trailer = `42 B`).
pub const BYTES_GSQ_Q4: usize = 2 * BYTES_Q4_0 + BYTES_GSQ_Q4_SALIENT;

/// Maximum padded head dimension handled on the stack during zero-allocation
/// FWHT rotation or partial-block quantization (`512 * 4 = 2 KiB`).
const STACK_HEAD_SCRATCH_CAP: usize = 512;

/// Maximum normalized Sylvester FWHT rotation block size applied to a head
/// vector in rotated KV precisions ([`KvPrecision::GsqQ4_0`],
/// [`KvPrecision::RotatedQ4_0`], [`KvPrecision::RotatedQ4K2V`],
/// [`KvPrecision::TurboQuantK3V2`], [`KvPrecision::RotatedQ2_0`]).
const MAX_ROTATION_BLOCK_SIZE: usize = 256;

const TURBOQUANT_D1_SEED: u64 = 0x9E37_79B9_7F4A_7C15;
const TURBOQUANT_D2_SEED: u64 = 0xD2B7_4407_B1CE_6E93;

#[inline]
const fn splitmix64_sign_mask(seed: u64, idx: usize) -> u32 {
    let mut z = seed.wrapping_add((idx as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    if (z & 1) != 0 {
        0x8000_0000
    } else {
        0
    }
}

const TURBOQUANT_D1_SIGN_MASKS: [u32; STACK_HEAD_SCRATCH_CAP] = {
    let mut masks = [0u32; STACK_HEAD_SCRATCH_CAP];
    let mut i = 0;
    while i < STACK_HEAD_SCRATCH_CAP {
        masks[i] = splitmix64_sign_mask(TURBOQUANT_D1_SEED, i);
        i += 1;
    }
    masks
};

const TURBOQUANT_D2_SIGN_MASKS: [u32; QK_Q2_0] = {
    let mut masks = [0u32; QK_Q2_0];
    let mut i = 0;
    while i < QK_Q2_0 {
        masks[i] = splitmix64_sign_mask(TURBOQUANT_D2_SEED, i);
        i += 1;
    }
    masks
};

/// Apply deterministic Rademacher sign flips `D_1` (`±1`) in-place via exact
/// IEEE-754 sign-bit XOR (`D_1^2 = I`, zero rounding error).
#[inline]
pub fn apply_turboquant_rademacher_d1_inplace(buf: &mut [f32]) {
    let table_len = buf.len().min(TURBOQUANT_D1_SIGN_MASKS.len());
    for (v, &mask) in buf[..table_len]
        .iter_mut()
        .zip(TURBOQUANT_D1_SIGN_MASKS[..table_len].iter())
    {
        *v = f32::from_bits(v.to_bits() ^ mask);
    }
    for (offset, v) in buf[table_len..].iter_mut().enumerate() {
        let mask = splitmix64_sign_mask(TURBOQUANT_D1_SEED, table_len + offset);
        *v = f32::from_bits(v.to_bits() ^ mask);
    }
}

#[inline]
fn apply_turboquant_rademacher_d2_block_inplace(blk: &mut [f32; QK_Q2_0]) {
    for (v, &mask) in blk.iter_mut().zip(TURBOQUANT_D2_SIGN_MASKS.iter()) {
        *v = f32::from_bits(v.to_bits() ^ mask);
    }
}

#[inline]
fn apply_turboquant_rademacher_d2_tiled_inplace(buf: &mut [f32]) {
    for chunk in buf.as_chunks_mut::<QK_Q2_0>().0 {
        for (v, &mask) in chunk.iter_mut().zip(TURBOQUANT_D2_SIGN_MASKS.iter()) {
            *v = f32::from_bits(v.to_bits() ^ mask);
        }
    }
}

/// Minimum OS + runtime compute scratchpad headroom reserved by
/// [`recommend_kv_precision`] (256 MiB).
const MIN_OS_HEADROOM_BYTES: u64 = 256 * 1024 * 1024;

/// Maximum OS + runtime compute scratchpad headroom reserved by
/// [`recommend_kv_precision`] (2 GiB).
const MAX_OS_HEADROOM_BYTES: u64 = 2 * 1024 * 1024 * 1024;

// ============================================================================
// KV Precision
// ============================================================================

/// Default sub-byte compressed fallback KV-cache precision ([`KvPrecision::GsqQ4_0`]).
///
/// Extracts the top-2 salient outlier channels per 64-element group in exact
/// IEEE-754 `F16` (`6 B` trailer: `2 B` local indices + `4 B` `2×f16` outlier
/// deltas) before applying normalized Sylvester FWHT/RCO rotation and 4-bit
/// `Q4_0` residual packing (`2 × 18 B = 36 B`), totaling `42 B / 64 elems`
/// (`0.65625 B/elem = 5.25 bpw`, `3.05x` smaller than `F16`, `6.10x` smaller
/// than `F32`).
pub const DEFAULT_FALLBACK_KV_PRECISION: KvPrecision = KvPrecision::GsqQ4_0;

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
    /// Group-Salient Quantization (`GSQ`, `42 B / 64 elems = 0.65625 B/elem = 5.25 bpw`;
    /// `3.05x` smaller than `F16`, `6.10x` smaller than `F32`): extracts the top-2
    /// salient outlier channels per 64-element group in exact IEEE-754 `F16` before
    /// applying normalized Sylvester FWHT + 4-bit `Q4_0` quantization to the
    /// outlier-scrubbed residual.
    GsqQ4_0,
    /// Strata-style Sylvester FWHT-rotated `Q4_0` (`18 B / 32 elems = 0.5625 B/elem`;
    /// `3.56x` smaller than `F16`, `7.11x` smaller than `F32`) that spreads
    /// channel outliers uniformly before 4-bit quantization.
    RotatedQ4_0,
    /// Asymmetric TurboQuant/FWHT mixed precision: 4-bit Sylvester FWHT-rotated
    /// `Q4_0` Keys (`18 B / 32 elems = 0.5625 B/elem`) paired with 2-bit
    /// Gaussian Lloyd-Max `Q2_0` Values (`18 B / 64 elems = 0.28125 B/elem`),
    /// averaging `0.421875 B/elem` (`4.74x` smaller than `F16`, `9.48x` smaller
    /// than `F32`) while preserving full 4-bit attention-score fidelity on keys.
    RotatedQ4K2V,
    /// True Google Research TurboQuant (`TurboQuantProd`): deterministic
    /// Rademacher sign-flipped Sylvester FWHT (`H D_1`) with 2-bit Gaussian
    /// Lloyd-Max + **1-bit QJL unbiased residual projection** Keys
    /// (`28 B / 64 elems = 3.50 bpw = 0.4375 B/elem`) paired with 2-bit
    /// randomized-sign Lloyd-Max Values (`18 B / 64 elems = 2.25 bpw =
    /// 0.28125 B/elem`), averaging `2.875 bpw = 0.359375 B/elem` (**`5.57x`
    /// smaller than `F16`**, **`11.13x` smaller than `F32`**, **`22.3x` on
    /// hybrid LFM3**) with zero inner-product bias on attention logits.
    TurboQuantK3V2,
    /// Symmetric 2-bit TurboQuant/FWHT Gaussian Lloyd-Max `Q2_0`
    /// (`18 B / 64 elems = 0.28125 B/elem = 2.25 bpw`; `7.11x` smaller than
    /// `F16`, `14.22x` smaller than `F32`, up to `28.4x` total on hybrid LFM3).
    RotatedQ2_0,
}

impl KvPrecision {
    /// Canonical lowercase CLI/config identifier for this precision.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::F32 => "f32",
            Self::F16 => "f16",
            Self::Q8_0 => "q8_0",
            Self::GsqQ4_0 => "gsq_q4_0",
            Self::RotatedQ4_0 => "rotated_q4_0",
            Self::RotatedQ4K2V => "rotated_q4k2v",
            Self::TurboQuantK3V2 => "turboquant_k3v2",
            Self::RotatedQ2_0 => "rotated_q2_0",
        }
    }

    /// Short marketing/guide badge label for UI and interactive guide tables.
    pub fn short_badge(self) -> &'static str {
        match self {
            Self::F32 => "FP32 (1.0x)",
            Self::F16 => "FP16 (2.0x vs F32)",
            Self::Q8_0 => "Q8_0 (1.88x vs F16)",
            Self::GsqQ4_0 => "GSQ-Q4 (3.05x vs F16, salient FP16 + FWHT 4b)",
            Self::RotatedQ4_0 => "FWHT-Q4 (3.56x vs F16)",
            Self::RotatedQ4K2V => "TurboQuant K4V2 (4.74x vs F16, 4b K + 2b Lloyd V)",
            Self::TurboQuantK3V2 => "TurboQuant+QJL K3V2 (5.57x vs F16, 3.5b QJL K + 2.25b V)",
            Self::RotatedQ2_0 => "TurboQuant Q2 (7.11x vs F16, 2.25 bpw)",
        }
    }

    /// Parse a user-supplied CLI or config string into a [`KvPrecision`].
    ///
    /// Accepts `"f32"`, `"f16"`, `"q8_0"`, `"gsq"` / `"gsq_q4_0"` / `"gsq_rco"` /
    /// `"gsq_rco_q4_0"`, `"q4_0"` / `"q4_rot"` / `"rotated_q4"`, `"tq"` /
    /// `"rotated_q4k2v"` / `"k4v2"`, `"turboquant"` / `"turboquant_k3v2"` /
    /// `"tq32"` / `"q3k2v"` / `"qjl"`, and `"rotated_q2_0"` / `"q2_rot"` /
    /// `"q2_0"` / `"turboquant2"` / `"tq2"` (case-insensitive, surrounding
    /// whitespace ignored).
    pub fn from_cli_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "f32" | "fp32" => Some(Self::F32),
            "f16" | "fp16" => Some(Self::F16),
            "q8_0" | "q8" => Some(Self::Q8_0),
            "gsq" | "gsq_q4_0" | "gsq-q4-0" | "gsq_q4" | "gsq-q4" | "gsq_kv" | "gsq-kv"
            | "gsq_rco" | "gsq-rco" | "gsq_rco_q4_0" | "gsq-rco-q4-0" | "gsq_rco_kv"
            | "gsq-rco-kv" => Some(Self::GsqQ4_0),
            "q4_0" | "q4" | "q4_rot" | "rotated_q4" | "rotated_q4_0" | "rotated-q4"
            | "rotated-q4-0" => Some(Self::RotatedQ4_0),
            "tq" | "rotated_q4k2v" | "rotated-q4k2v" | "q4k2v" | "k4v2" | "k4_v2" | "k4-v2"
            | "turboquant_k4v2" | "turboquant42" => Some(Self::RotatedQ4K2V),
            "turboquant" | "turbo-quant" | "turbo_quant" | "turboquant_k3v2"
            | "turboquant-k3v2" | "turboquant_prod" | "turboquant-prod" | "tq32" | "tq_k3v2"
            | "q3k2v" | "k3v2" | "k3_v2" | "k3-v2" | "qjl" | "qjl_k3v2" => {
                Some(Self::TurboQuantK3V2)
            }
            "rotated_q2_0" | "rotated-q2-0" | "rotated_q2" | "rotated-q2" | "q2_rot" | "q2-rot"
            | "q2_0" | "q2" | "turboquant2" | "turboquant_2" | "tq2" => Some(Self::RotatedQ2_0),
            _ => None,
        }
    }

    /// Average storage footprint in bytes per logical KV element (averaged
    /// across Keys and Values for asymmetric precisions like
    /// [`Self::RotatedQ4K2V`] and [`Self::TurboQuantK3V2`]).
    pub fn bytes_per_element(self) -> f32 {
        match self {
            Self::F32 => 4.0,
            Self::F16 => 2.0,
            Self::Q8_0 => (BYTES_Q8_0 as f32) / (QK_Q8_0 as f32),
            Self::GsqQ4_0 => (BYTES_GSQ_Q4 as f32) / (QK_GSQ_Q4 as f32),
            Self::RotatedQ4_0 => (BYTES_Q4_0 as f32) / (QK_Q4_0 as f32),
            Self::RotatedQ4K2V => {
                0.5 * ((BYTES_Q4_0 as f32) / (QK_Q4_0 as f32)
                    + (BYTES_Q2_0 as f32) / (QK_Q2_0 as f32))
            }
            Self::TurboQuantK3V2 => {
                0.5 * ((BYTES_TURBOQUANT_K3_0 as f32) / (QK_Q2_0 as f32)
                    + (BYTES_Q2_0 as f32) / (QK_Q2_0 as f32))
            }
            Self::RotatedQ2_0 => (BYTES_Q2_0 as f32) / (QK_Q2_0 as f32),
        }
    }

    /// Returns `true` for Sylvester FWHT-rotated compressed precisions
    /// ([`Self::GsqQ4_0`], [`Self::RotatedQ4_0`], [`Self::RotatedQ4K2V`],
    /// [`Self::TurboQuantK3V2`], [`Self::RotatedQ2_0`]).
    pub fn is_rotated(self) -> bool {
        matches!(
            self,
            Self::GsqQ4_0
                | Self::RotatedQ4_0
                | Self::RotatedQ4K2V
                | Self::TurboQuantK3V2
                | Self::RotatedQ2_0
        )
    }

    /// Returns `true` when KV cache uses sub-byte compressed GSQ or TurboQuant
    /// storage (`< 1.0 B/elem`).
    pub fn is_sub_byte_compressed(self) -> bool {
        self.is_rotated()
    }

    /// Number of scalar elements allocated internally per head vector after
    /// rounding up to the precision's block alignment.
    pub fn padded_head_dim(self, head_dim: usize) -> usize {
        match self {
            Self::F32 | Self::F16 => head_dim,
            Self::Q8_0 => head_dim.div_ceil(QK_Q8_0).saturating_mul(QK_Q8_0),
            Self::RotatedQ4_0 => head_dim.div_ceil(QK_Q4_0).saturating_mul(QK_Q4_0),
            Self::GsqQ4_0 | Self::RotatedQ4K2V | Self::TurboQuantK3V2 | Self::RotatedQ2_0 => {
                head_dim.div_ceil(QK_Q2_0).saturating_mul(QK_Q2_0)
            }
        }
    }

    /// Exact encoded byte size of a single Key head vector of length `head_dim`.
    pub fn k_bytes_per_head_vec(&self, head_dim: usize) -> usize {
        if head_dim == 0 {
            return 0;
        }
        match self {
            Self::F32 => head_dim.saturating_mul(4),
            Self::F16 => head_dim.saturating_mul(2),
            Self::Q8_0 => head_dim.div_ceil(QK_Q8_0).saturating_mul(BYTES_Q8_0),
            Self::GsqQ4_0 => head_dim.div_ceil(QK_GSQ_Q4).saturating_mul(BYTES_GSQ_Q4),
            Self::RotatedQ4_0 => head_dim.div_ceil(QK_Q4_0).saturating_mul(BYTES_Q4_0),
            Self::RotatedQ4K2V => {
                (self.padded_head_dim(head_dim) / QK_Q4_0).saturating_mul(BYTES_Q4_0)
            }
            Self::TurboQuantK3V2 => head_dim
                .div_ceil(QK_Q2_0)
                .saturating_mul(BYTES_TURBOQUANT_K3_0),
            Self::RotatedQ2_0 => head_dim.div_ceil(QK_Q2_0).saturating_mul(BYTES_Q2_0),
        }
    }

    /// Exact encoded byte size of a single Value head vector of length `head_dim`.
    pub fn v_bytes_per_head_vec(&self, head_dim: usize) -> usize {
        if head_dim == 0 {
            return 0;
        }
        match self {
            Self::F32 => head_dim.saturating_mul(4),
            Self::F16 => head_dim.saturating_mul(2),
            Self::Q8_0 => head_dim.div_ceil(QK_Q8_0).saturating_mul(BYTES_Q8_0),
            Self::GsqQ4_0 => head_dim.div_ceil(QK_GSQ_Q4).saturating_mul(BYTES_GSQ_Q4),
            Self::RotatedQ4_0 => head_dim.div_ceil(QK_Q4_0).saturating_mul(BYTES_Q4_0),
            Self::RotatedQ4K2V | Self::TurboQuantK3V2 | Self::RotatedQ2_0 => {
                head_dim.div_ceil(QK_Q2_0).saturating_mul(BYTES_Q2_0)
            }
        }
    }

    /// Exact `(k_bytes, v_bytes)` encoded byte sizes of one Key and one Value
    /// head vector of length `head_dim`.
    pub fn kv_head_byte_sizes(&self, head_dim: usize) -> (usize, usize) {
        (
            self.k_bytes_per_head_vec(head_dim),
            self.v_bytes_per_head_vec(head_dim),
        )
    }

    /// Exact combined encoded byte size of one Key + one Value head vector pair
    /// of length `head_dim`.
    pub fn bytes_per_kv_head_pair(&self, head_dim: usize) -> usize {
        self.k_bytes_per_head_vec(head_dim)
            .saturating_add(self.v_bytes_per_head_vec(head_dim))
    }

    /// Exact encoded byte size of a single K or V head vector of length
    /// `head_dim` (for asymmetric [`Self::RotatedQ4K2V`] and
    /// [`Self::TurboQuantK3V2`], returns the exact average
    /// `(k_bytes + v_bytes) / 2`).
    pub fn bytes_per_head_vec(&self, head_dim: usize) -> usize {
        if head_dim == 0 {
            return 0;
        }
        match self {
            Self::RotatedQ4K2V | Self::TurboQuantK3V2 => self.bytes_per_kv_head_pair(head_dim) / 2,
            _ => self.k_bytes_per_head_vec(head_dim),
        }
    }

    /// Compression ratio relative to uncompressed `F32` storage for a K/V head
    /// pair of dimension `head_dim`. Returns `1.0` when `head_dim == 0`.
    pub fn compression_vs_f32(&self, head_dim: usize) -> f32 {
        if head_dim == 0 {
            return 1.0;
        }
        let f32_bytes = (head_dim as f64) * 8.0;
        let encoded_bytes = self.bytes_per_kv_head_pair(head_dim) as f64;
        if encoded_bytes == 0.0 {
            1.0
        } else {
            (f32_bytes / encoded_bytes) as f32
        }
    }

    /// Compression ratio relative to IEEE-754 `F16` storage for a K/V head
    /// pair of dimension `head_dim`. Returns `1.0` when `head_dim == 0`.
    pub fn compression_vs_f16(&self, head_dim: usize) -> f32 {
        if head_dim == 0 {
            return 1.0;
        }
        let f16_bytes = (head_dim as f64) * 4.0;
        let encoded_bytes = self.bytes_per_kv_head_pair(head_dim) as f64;
        if encoded_bytes == 0.0 {
            1.0
        } else {
            (f16_bytes / encoded_bytes) as f32
        }
    }

    /// Normalized Sylvester FWHT block size used by [`Self::RotatedQ4_0`] for
    /// a given `head_dim`.
    ///
    /// Always returns a power of two in `[32, 256]` that evenly divides
    /// `Self::RotatedQ4_0.padded_head_dim(head_dim)` (for any `head_dim > 0`).
    pub fn rotation_block_size(head_dim: usize) -> usize {
        let padded = Self::RotatedQ4_0.padded_head_dim(head_dim);
        if padded == 0 {
            return QK_Q4_0;
        }
        let max_pow2_divisor = 1usize << padded.trailing_zeros();
        max_pow2_divisor.clamp(QK_Q4_0, MAX_ROTATION_BLOCK_SIZE)
    }

    /// Precision-aware normalized Sylvester FWHT block size for `head_dim`.
    ///
    /// Guarantees a power of two in `[32, 256]` (for `RotatedQ4_0`) or
    /// `[64, 256]` (for `GsqQ4_0` / `RotatedQ4K2V` / `TurboQuantK3V2` / `RotatedQ2_0`)
    /// that evenly divides `self.padded_head_dim(head_dim)`.
    pub fn rotation_block_size_for(self, head_dim: usize) -> usize {
        match self {
            Self::GsqQ4_0 | Self::RotatedQ4K2V | Self::TurboQuantK3V2 | Self::RotatedQ2_0 => {
                let padded = self.padded_head_dim(head_dim);
                if padded == 0 {
                    return QK_Q2_0;
                }
                let max_pow2_divisor = 1usize << padded.trailing_zeros();
                max_pow2_divisor.clamp(QK_Q2_0, MAX_ROTATION_BLOCK_SIZE)
            }
            _ => Self::rotation_block_size(head_dim),
        }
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
            Self::GsqQ4_0
            | Self::RotatedQ4_0
            | Self::RotatedQ4K2V
            | Self::TurboQuantK3V2
            | Self::RotatedQ2_0 => self.padded_head_dim(head_dim),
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
    (n_kv_heads as u64).saturating_mul(precision.bytes_per_kv_head_pair(head_dim) as u64)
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

    /// Cryptographically zeroize all buffered history vectors with volatile
    /// writes (`zeroize::Zeroize`) and reset the ring cursor to `0`, while
    /// preserving the ring buffer capacity/length for safe reuse.
    pub fn zeroize_and_clear(&mut self) {
        self.buf.as_mut_slice().zeroize();
        self.cursor.zeroize();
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

    /// Cryptographically zeroize both the recurrent matrix state and the
    /// causal conv1d ring buffer using volatile writes (`zeroize::Zeroize`),
    /// preserving buffer dimensions for safe reuse.
    pub fn zeroize_and_clear(&mut self) {
        self.recurrent.as_mut_slice().zeroize();
        self.conv.zeroize_and_clear();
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
    k_head_stride: usize,
    v_head_stride: usize,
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
        let (k_head_stride, v_head_stride, data) = match precision {
            KvPrecision::F32 => {
                let total = slots
                    .checked_mul(head_dim)
                    .ok_or_else(|| anyhow::anyhow!("KvPage F32 allocation size overflow"))?;
                (
                    head_dim,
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
                    head_dim,
                    KvPageData::F16 {
                        k: vec![0u16; total],
                        v: vec![0u16; total],
                    },
                )
            }
            KvPrecision::Q8_0
            | KvPrecision::GsqQ4_0
            | KvPrecision::RotatedQ4_0
            | KvPrecision::RotatedQ4K2V
            | KvPrecision::TurboQuantK3V2
            | KvPrecision::RotatedQ2_0 => {
                let k_bph = precision.k_bytes_per_head_vec(head_dim);
                let v_bph = precision.v_bytes_per_head_vec(head_dim);
                let k_total = slots.checked_mul(k_bph).ok_or_else(|| {
                    anyhow::anyhow!("KvPage quantized K allocation size overflow")
                })?;
                let v_total = slots.checked_mul(v_bph).ok_or_else(|| {
                    anyhow::anyhow!("KvPage quantized V allocation size overflow")
                })?;
                (
                    k_bph,
                    v_bph,
                    KvPageData::Bytes {
                        k: vec![0u8; k_total],
                        v: vec![0u8; v_total],
                    },
                )
            }
        };
        Ok(Self {
            token_capacity,
            n_kv_heads,
            k_head_stride,
            v_head_stride,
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
    fn k_head_range(&self, token_in_page: usize, kv_head: usize) -> Range<usize> {
        let start = (token_in_page * self.n_kv_heads + kv_head) * self.k_head_stride;
        start..start + self.k_head_stride
    }

    #[inline]
    fn v_head_range(&self, token_in_page: usize, kv_head: usize) -> Range<usize> {
        let start = (token_in_page * self.n_kv_heads + kv_head) * self.v_head_stride;
        start..start + self.v_head_stride
    }

    fn copy_from(&mut self, src: &Self) -> bool {
        if self.token_capacity != src.token_capacity
            || self.n_kv_heads != src.n_kv_heads
            || self.k_head_stride != src.k_head_stride
            || self.v_head_stride != src.v_head_stride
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

    /// Cryptographically zeroize all K/V backing buffers in this page using
    /// volatile writes (`zeroize::Zeroize`), clear and shrink vectors to free
    /// heap storage, and zeroize page geometry metadata.
    pub fn zeroize_and_clear(&mut self) {
        match &mut self.data {
            KvPageData::F32 { k, v } => {
                k.as_mut_slice().zeroize();
                v.as_mut_slice().zeroize();
                k.clear();
                v.clear();
                k.shrink_to_fit();
                v.shrink_to_fit();
            }
            KvPageData::F16 { k, v } => {
                k.as_mut_slice().zeroize();
                v.as_mut_slice().zeroize();
                k.clear();
                v.clear();
                k.shrink_to_fit();
                v.shrink_to_fit();
            }
            KvPageData::Bytes { k, v } => {
                k.as_mut_slice().zeroize();
                v.as_mut_slice().zeroize();
                k.clear();
                v.clear();
                k.shrink_to_fit();
                v.shrink_to_fit();
            }
        }
        self.token_capacity.zeroize();
        self.n_kv_heads.zeroize();
        self.k_head_stride.zeroize();
        self.v_head_stride.zeroize();
    }
}

impl Drop for KvPage {
    fn drop(&mut self) {
        self.zeroize_and_clear();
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
        let rot_block_size = precision.rotation_block_size_for(head_dim);
        let large_encode_scratch =
            if precision.is_rotated() && padded_head_dim > STACK_HEAD_SCRATCH_CAP {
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
            let k_range = page.k_head_range(tok_in_page, h);
            let v_range = page.v_head_range(tok_in_page, h);

            match &mut page.data {
                KvPageData::F32 { k, v } => {
                    k[k_range].copy_from_slice(src_k);
                    v[v_range].copy_from_slice(src_v);
                }
                KvPageData::F16 { k, v } => {
                    for (dst, &val) in k[k_range].iter_mut().zip(src_k.iter()) {
                        *dst = f32_to_f16(val);
                    }
                    for (dst, &val) in v[v_range].iter_mut().zip(src_v.iter()) {
                        *dst = f32_to_f16(val);
                    }
                }
                KvPageData::Bytes { k, v } => match precision {
                    KvPrecision::Q8_0 => {
                        encode_q8_0_into(src_k, &mut k[k_range]);
                        encode_q8_0_into(src_v, &mut v[v_range]);
                    }
                    KvPrecision::GsqQ4_0 => {
                        encode_gsq_q4_0_into(
                            src_k,
                            padded_dim,
                            rot_block,
                            &mut self.large_encode_scratch,
                            &mut k[k_range],
                        )?;
                        encode_gsq_q4_0_into(
                            src_v,
                            padded_dim,
                            rot_block,
                            &mut self.large_encode_scratch,
                            &mut v[v_range],
                        )?;
                    }
                    KvPrecision::RotatedQ4_0 => {
                        encode_rotated_q4_0_into(
                            src_k,
                            padded_dim,
                            rot_block,
                            &mut self.large_encode_scratch,
                            &mut k[k_range],
                        )?;
                        encode_rotated_q4_0_into(
                            src_v,
                            padded_dim,
                            rot_block,
                            &mut self.large_encode_scratch,
                            &mut v[v_range],
                        )?;
                    }
                    KvPrecision::RotatedQ4K2V => {
                        encode_rotated_q4_0_into(
                            src_k,
                            padded_dim,
                            rot_block,
                            &mut self.large_encode_scratch,
                            &mut k[k_range],
                        )?;
                        encode_rotated_q2_0_into(
                            src_v,
                            padded_dim,
                            rot_block,
                            &mut self.large_encode_scratch,
                            &mut v[v_range],
                        )?;
                    }
                    KvPrecision::TurboQuantK3V2 => {
                        encode_turboquant_k3_into(
                            src_k,
                            padded_dim,
                            rot_block,
                            &mut self.large_encode_scratch,
                            &mut k[k_range],
                        )?;
                        encode_turboquant_v2_into(
                            src_v,
                            padded_dim,
                            rot_block,
                            &mut self.large_encode_scratch,
                            &mut v[v_range],
                        )?;
                    }
                    KvPrecision::RotatedQ2_0 => {
                        encode_rotated_q2_0_into(
                            src_k,
                            padded_dim,
                            rot_block,
                            &mut self.large_encode_scratch,
                            &mut k[k_range],
                        )?;
                        encode_rotated_q2_0_into(
                            src_v,
                            padded_dim,
                            rot_block,
                            &mut self.large_encode_scratch,
                            &mut v[v_range],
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
        let (page, range) = self.locate_head(pos, kv_head, true)?;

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
                KvPrecision::GsqQ4_0 => {
                    let packed = &k[range];
                    if scratch.len() >= self.padded_head_dim {
                        let buf = &mut scratch[..self.padded_head_dim];
                        decode_gsq_q4_0_padded(packed, self.rot_block_size, buf)?;
                        Ok(dot_f32_slice(q_head, &buf[..self.head_dim], isa))
                    } else if scratch.len() >= self.head_dim
                        && self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP
                    {
                        let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                        let buf = &mut stack[..self.padded_head_dim];
                        decode_gsq_q4_0_padded(packed, self.rot_block_size, buf)?;
                        Ok(dot_f32_slice(q_head, &buf[..self.head_dim], isa))
                    } else {
                        bail!(
                            "scratch length {} is smaller than padded_head_dim {} for GsqQ4_0 dot_q_k_head",
                            scratch.len(),
                            self.padded_head_dim
                        );
                    }
                }
                KvPrecision::RotatedQ4_0 | KvPrecision::RotatedQ4K2V => {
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
                            "scratch length {} is smaller than padded_head_dim {} for {} dot_q_k_head",
                            scratch.len(),
                            self.padded_head_dim,
                            self.precision
                        );
                    }
                }
                KvPrecision::TurboQuantK3V2 => {
                    let packed = &k[range];
                    if scratch.len() >= self.padded_head_dim {
                        let buf = &mut scratch[..self.padded_head_dim];
                        decode_turboquant_k3_padded(packed, self.rot_block_size, buf)?;
                        Ok(dot_f32_slice(q_head, &buf[..self.head_dim], isa))
                    } else if scratch.len() >= self.head_dim
                        && self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP
                    {
                        let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                        let buf = &mut stack[..self.padded_head_dim];
                        decode_turboquant_k3_padded(packed, self.rot_block_size, buf)?;
                        Ok(dot_f32_slice(q_head, &buf[..self.head_dim], isa))
                    } else {
                        bail!(
                            "scratch length {} is smaller than padded_head_dim {} for TurboQuantK3V2 dot_q_k_head",
                            scratch.len(),
                            self.padded_head_dim
                        );
                    }
                }
                KvPrecision::RotatedQ2_0 => {
                    let packed = &k[range];
                    if scratch.len() >= self.padded_head_dim {
                        let buf = &mut scratch[..self.padded_head_dim];
                        decode_rotated_q2_0_padded(packed, self.rot_block_size, buf)?;
                        Ok(dot_f32_slice(q_head, &buf[..self.head_dim], isa))
                    } else if scratch.len() >= self.head_dim
                        && self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP
                    {
                        let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                        let buf = &mut stack[..self.padded_head_dim];
                        decode_rotated_q2_0_padded(packed, self.rot_block_size, buf)?;
                        Ok(dot_f32_slice(q_head, &buf[..self.head_dim], isa))
                    } else {
                        bail!(
                            "scratch length {} is smaller than padded_head_dim {} for RotatedQ2_0 dot_q_k_head",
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
        let (page, range) = self.locate_head(pos, kv_head, false)?;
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
                KvPrecision::GsqQ4_0 => {
                    let packed = &v[range];
                    if scratch.len() >= self.padded_head_dim {
                        let buf = &mut scratch[..self.padded_head_dim];
                        decode_gsq_q4_0_padded(packed, self.rot_block_size, buf)?;
                        for (o, &val) in out.iter_mut().zip(buf[..self.head_dim].iter()) {
                            *o += weight * val;
                        }
                        Ok(())
                    } else if self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP {
                        let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                        let buf = &mut stack[..self.padded_head_dim];
                        decode_gsq_q4_0_padded(packed, self.rot_block_size, buf)?;
                        for (o, &val) in out.iter_mut().zip(buf[..self.head_dim].iter()) {
                            *o += weight * val;
                        }
                        Ok(())
                    } else {
                        bail!(
                            "scratch length {} is smaller than padded_head_dim {} for GsqQ4_0 axpy_v_head",
                            scratch.len(),
                            self.padded_head_dim
                        );
                    }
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
                KvPrecision::TurboQuantK3V2 => {
                    let packed = &v[range];
                    if scratch.len() >= self.padded_head_dim {
                        let buf = &mut scratch[..self.padded_head_dim];
                        decode_turboquant_v2_padded(packed, self.rot_block_size, buf)?;
                        for (o, &val) in out.iter_mut().zip(buf[..self.head_dim].iter()) {
                            *o += weight * val;
                        }
                        Ok(())
                    } else if self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP {
                        let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                        let buf = &mut stack[..self.padded_head_dim];
                        decode_turboquant_v2_padded(packed, self.rot_block_size, buf)?;
                        for (o, &val) in out.iter_mut().zip(buf[..self.head_dim].iter()) {
                            *o += weight * val;
                        }
                        Ok(())
                    } else {
                        bail!(
                            "scratch length {} is smaller than padded_head_dim {} for TurboQuantK3V2 axpy_v_head",
                            scratch.len(),
                            self.padded_head_dim
                        );
                    }
                }
                KvPrecision::RotatedQ4K2V | KvPrecision::RotatedQ2_0 => {
                    let packed = &v[range];
                    if scratch.len() >= self.padded_head_dim {
                        let buf = &mut scratch[..self.padded_head_dim];
                        decode_rotated_q2_0_padded(packed, self.rot_block_size, buf)?;
                        for (o, &val) in out.iter_mut().zip(buf[..self.head_dim].iter()) {
                            *o += weight * val;
                        }
                        Ok(())
                    } else if self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP {
                        let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                        let buf = &mut stack[..self.padded_head_dim];
                        decode_rotated_q2_0_padded(packed, self.rot_block_size, buf)?;
                        for (o, &val) in out.iter_mut().zip(buf[..self.head_dim].iter()) {
                            *o += weight * val;
                        }
                        Ok(())
                    } else {
                        bail!(
                            "scratch length {} is smaller than padded_head_dim {} for {} axpy_v_head",
                            scratch.len(),
                            self.padded_head_dim,
                            self.precision
                        );
                    }
                }
                KvPrecision::F32 | KvPrecision::F16 => {
                    unreachable!("typed page storage matches precision")
                }
            },
        }
    }

    /// Direct rotated-domain dot product `<q_rot, k_rot>` for rotated KV
    /// precisions ([`KvPrecision::RotatedQ4_0`], [`KvPrecision::RotatedQ4K2V`],
    /// [`KvPrecision::RotatedQ2_0`]), executed directly on packed quantized
    /// bytes with zero inverse FWHT and zero intermediate dequantization buffer.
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
            self.precision.is_rotated(),
            "dot_q_k_rotated_head requires a rotated KvPrecision, got {}",
            self.precision
        );
        ensure!(
            q_rot_padded.len() == self.padded_head_dim,
            "q_rot_padded length {} does not match padded_head_dim {}",
            q_rot_padded.len(),
            self.padded_head_dim
        );
        let (page, range) = self.locate_head(pos, kv_head, true)?;
        match (&page.data, self.precision) {
            (KvPageData::Bytes { k, .. }, KvPrecision::GsqQ4_0) => {
                vec_dot_gsq_q4_0_rotated(&k[range], q_rot_padded, self.rot_block_size, isa)
            }
            (KvPageData::Bytes { k, .. }, KvPrecision::RotatedQ4_0 | KvPrecision::RotatedQ4K2V) => {
                vec_dot_q4_0_f32(&k[range], q_rot_padded, isa)
            }
            (KvPageData::Bytes { k, .. }, KvPrecision::TurboQuantK3V2) => {
                vec_dot_turboquant_k3_from_q1_f32(&k[range], q_rot_padded, isa)
            }
            (KvPageData::Bytes { k, .. }, KvPrecision::RotatedQ2_0) => {
                vec_dot_q2_0_lloyd_f32(&k[range], q_rot_padded, isa)
            }
            _ => unreachable!("typed page storage matches precision"),
        }
    }

    /// Direct rotated-domain weighted Value accumulation
    /// (`out_rot_padded[i] += weight * v_rot[i]`) for rotated KV precisions
    /// ([`KvPrecision::GsqQ4_0`], [`KvPrecision::RotatedQ4_0`],
    /// [`KvPrecision::RotatedQ4K2V`], [`KvPrecision::RotatedQ2_0`]), executed
    /// directly from packed quantized bytes with zero per-token inverse FWHT.
    pub fn axpy_v_rotated_head(
        &self,
        pos: usize,
        kv_head: usize,
        weight: f32,
        out_rot_padded: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        ensure!(
            self.precision.is_rotated(),
            "axpy_v_rotated_head requires a rotated KvPrecision, got {}",
            self.precision
        );
        ensure!(
            out_rot_padded.len() == self.padded_head_dim,
            "out_rot_padded length {} does not match padded_head_dim {}",
            out_rot_padded.len(),
            self.padded_head_dim
        );
        let (page, range) = self.locate_head(pos, kv_head, false)?;
        if weight == 0.0 {
            return Ok(());
        }
        match (&page.data, self.precision) {
            (KvPageData::Bytes { v, .. }, KvPrecision::GsqQ4_0) => {
                axpy_gsq_q4_0_rotated(&v[range], weight, out_rot_padded, self.rot_block_size, isa)
            }
            (KvPageData::Bytes { v, .. }, KvPrecision::RotatedQ4_0) => {
                axpy_q4_0_f32(&v[range], weight, out_rot_padded, isa)
            }
            (
                KvPageData::Bytes { v, .. },
                KvPrecision::RotatedQ4K2V | KvPrecision::TurboQuantK3V2 | KvPrecision::RotatedQ2_0,
            ) => axpy_q2_0_lloyd_f32(&v[range], weight, out_rot_padded, isa),
            _ => unreachable!("typed page storage matches precision"),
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
            KvPrecision::GsqQ4_0 => self.flash_attention_gsq_q4_0(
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
            KvPrecision::RotatedQ4K2V => self.flash_attention_rotated_q4k2v(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                scratch,
                isa,
            ),
            KvPrecision::TurboQuantK3V2 => self.flash_attention_turboquant_k3v2(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                scratch,
                isa,
            ),
            KvPrecision::RotatedQ2_0 => self.flash_attention_rotated_q2_0(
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

    /// Head-parallel GQA FlashAttention-2 across all `n_q_heads` query heads
    /// sharing this layer's `n_kv_heads` cached KV heads.
    ///
    /// Uses zero-dependency `std::thread::scope` fan-out grouped by `kv_head`
    /// so query heads sharing a KV head hit the same L1/L2 cache lines. Falls
    /// back to zero-overhead sequential execution for short contexts
    /// (`valid_range.len() < 128`) or when `num_threads <= 1`.
    #[allow(clippy::too_many_arguments)]
    pub fn flash_attention_heads(
        &self,
        valid_range: Range<usize>,
        n_q_heads: usize,
        q_heads: &[f32],
        scale: f32,
        attn_logit_softcap: Option<f32>,
        out_heads: &mut [f32],
        isa: CpuIsa,
        num_threads: usize,
    ) -> Result<()> {
        ensure!(n_q_heads > 0, "n_q_heads must be > 0");
        ensure!(
            n_q_heads.is_multiple_of(self.n_kv_heads),
            "n_q_heads ({n_q_heads}) must be a multiple of n_kv_heads ({})",
            self.n_kv_heads
        );
        let expected = n_q_heads * self.head_dim;
        ensure!(
            q_heads.len() == expected,
            "q_heads length {} does not match n_q_heads * head_dim ({expected})",
            q_heads.len()
        );
        ensure!(
            out_heads.len() == expected,
            "out_heads length {} does not match n_q_heads * head_dim ({expected})",
            out_heads.len()
        );
        if valid_range.is_empty() {
            out_heads.fill(0.0);
            return Ok(());
        }
        let cached_valid = self.valid_range(self.tokens_written);
        ensure!(
            valid_range.start >= cached_valid.start && valid_range.end <= cached_valid.end,
            "flash_attention_heads range {}..{} outside valid range {}..{}",
            valid_range.start,
            valid_range.end,
            cached_valid.start,
            cached_valid.end
        );

        let head_dim = self.head_dim;
        let gqa_group = n_q_heads / self.n_kv_heads;
        #[cfg(all(target_os = "android", not(test)))]
        let min_parallel_len: usize = if self.n_kv_heads <= 1 {
            usize::MAX
        } else {
            4096
        };
        #[cfg(not(all(target_os = "android", not(test))))]
        let min_parallel_len: usize = 128;

        #[cfg(all(target_os = "android", not(test)))]
        let workers = if gqa_group >= 4 {
            num_threads.max(1).min(self.n_kv_heads)
        } else {
            num_threads.max(1).min(n_q_heads)
        };
        #[cfg(not(all(target_os = "android", not(test))))]
        let workers = num_threads.max(1).min(n_q_heads);

        if workers == 1 || valid_range.len() < min_parallel_len {
            let mut scratch = if self.padded_head_dim > STACK_HEAD_SCRATCH_CAP {
                vec![0.0f32; 2 * self.padded_head_dim]
            } else {
                Vec::new()
            };
            let mut qh = 0usize;
            while qh < n_q_heads {
                #[cfg(target_arch = "aarch64")]
                if qh + 4 <= n_q_heads
                    && (qh / gqa_group) == ((qh + 3) / gqa_group)
                    && self.try_flash_attention_gqa4_neon(
                        valid_range.clone(),
                        qh / gqa_group,
                        &q_heads[qh * head_dim..(qh + 4) * head_dim],
                        scale,
                        attn_logit_softcap,
                        &mut out_heads[qh * head_dim..(qh + 4) * head_dim],
                        isa,
                    )?
                {
                    qh += 4;
                    continue;
                }
                let kv_h = qh / gqa_group;
                let q_slice = &q_heads[qh * head_dim..(qh + 1) * head_dim];
                let o_slice = &mut out_heads[qh * head_dim..(qh + 1) * head_dim];
                self.flash_attention_head(
                    valid_range.clone(),
                    kv_h,
                    q_slice,
                    scale,
                    attn_logit_softcap,
                    o_slice,
                    &mut scratch,
                    isa,
                )?;
                qh += 1;
            }
            return Ok(());
        }

        // Partition query heads contiguously across `workers` threads so each
        // worker tends to keep the same KV-head pages hot in L1/L2 cache.
        let heads_per_worker = n_q_heads.div_ceil(workers);
        let chunk_elems = heads_per_worker * head_dim;
        let mut results: Vec<Result<()>> = Vec::with_capacity(workers);
        let slots: Vec<std::sync::Mutex<Option<&mut [f32]>>> = out_heads
            .chunks_mut(chunk_elems)
            .map(|chunk| std::sync::Mutex::new(Some(chunk)))
            .collect();
        let run_head_chunk = |out_chunk: &mut [f32],
                              q_start_head: usize,
                              q_count: usize,
                              q_chunk: &[f32],
                              vr: Range<usize>|
         -> Result<()> {
            let mut scratch = if self.padded_head_dim > STACK_HEAD_SCRATCH_CAP {
                vec![0.0f32; 2 * self.padded_head_dim]
            } else {
                Vec::new()
            };
            let mut local_h = 0usize;
            while local_h < q_count {
                let global_qh = q_start_head + local_h;
                #[cfg(target_arch = "aarch64")]
                if local_h + 4 <= q_count
                    && (global_qh / gqa_group) == ((global_qh + 3) / gqa_group)
                    && self.try_flash_attention_gqa4_neon(
                        vr.clone(),
                        global_qh / gqa_group,
                        &q_chunk[local_h * head_dim..(local_h + 4) * head_dim],
                        scale,
                        attn_logit_softcap,
                        &mut out_chunk[local_h * head_dim..(local_h + 4) * head_dim],
                        isa,
                    )?
                {
                    local_h += 4;
                    continue;
                }
                let kv_h = global_qh / gqa_group;
                let q_slice = &q_chunk[local_h * head_dim..(local_h + 1) * head_dim];
                let o_slice = &mut out_chunk[local_h * head_dim..(local_h + 1) * head_dim];
                self.flash_attention_head(
                    vr.clone(),
                    kv_h,
                    q_slice,
                    scale,
                    attn_logit_softcap,
                    o_slice,
                    &mut scratch,
                    isa,
                )?;
                local_h += 1;
            }
            Ok(())
        };

        std::thread::scope(|scope| {
            let mut handles = Vec::with_capacity(slots.len());
            let mut fallback_indices = Vec::new();
            for (chunk_idx, slot_ref) in slots.iter().enumerate() {
                let q_start_head = chunk_idx * heads_per_worker;
                let q_count = (n_q_heads - q_start_head).min(heads_per_worker);
                let q_chunk =
                    &q_heads[q_start_head * head_dim..(q_start_head + q_count) * head_dim];
                let vr = valid_range.clone();

                #[cfg(test)]
                let injected_fail = FAIL_KV_FA_SPAWN_AT_CHUNK.with(|c| c.get() == Some(chunk_idx));
                #[cfg(not(test))]
                let injected_fail = false;

                let spawn_res = if injected_fail {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::WouldBlock,
                        "injected selfware-kv-fa spawn failure",
                    ))
                } else {
                    std::thread::Builder::new()
                        .name("selfware-kv-fa".into())
                        .spawn_scoped(scope, move || -> Result<()> {
                            super::quant_kernels::pin_current_thread_to_mobile_pcores();
                            let mut guard = slot_ref.lock().unwrap_or_else(|e| e.into_inner());
                            let Some(out_chunk) = guard.take() else {
                                return Ok(());
                            };
                            run_head_chunk(out_chunk, q_start_head, q_count, q_chunk, vr)
                        })
                };

                match spawn_res {
                    Ok(h) => handles.push(h),
                    Err(_) => fallback_indices.push(chunk_idx),
                }
            }
            for chunk_idx in fallback_indices {
                if let Some(out_chunk) = slots[chunk_idx]
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .take()
                {
                    let q_start_head = chunk_idx * heads_per_worker;
                    let q_count = out_chunk.len() / head_dim;
                    let q_chunk =
                        &q_heads[q_start_head * head_dim..(q_start_head + q_count) * head_dim];
                    results.push(run_head_chunk(
                        out_chunk,
                        q_start_head,
                        q_count,
                        q_chunk,
                        valid_range.clone(),
                    ));
                }
            }
            for handle in handles {
                results.push(handle.join().unwrap_or_else(|_| {
                    Err(anyhow::anyhow!("head-parallel attention worker panicked"))
                }));
            }
        });

        for res in results {
            res?;
        }
        Ok(())
    }

    /// GQA-4 fused single-pass ARM64 NEON `sdot` FlashAttention-2 for 4 query heads
    /// sharing one `kv_head`. Reads each K-cache 4-token tile ONCE from DRAM (4×
    /// less K bandwidth + 4× less nibble unpacking) and skips V-cache DRAM loads
    /// completely for every query head whose tile falls below `PROB_SKIP_LOGIT_DELTA`.
    #[cfg(target_arch = "aarch64")]
    #[allow(clippy::too_many_arguments)]
    fn try_flash_attention_gqa4_neon(
        &self,
        valid_range: Range<usize>,
        kv_head: usize,
        q_4heads: &[f32],
        scale: f32,
        attn_logit_softcap: Option<f32>,
        out_4heads: &mut [f32],
        isa: CpuIsa,
    ) -> Result<bool> {
        let head_dim = self.head_dim;
        if head_dim != self.padded_head_dim
            || head_dim > STACK_HEAD_SCRATCH_CAP
            || !matches!(
                self.precision,
                KvPrecision::Q8_0
                    | KvPrecision::GsqQ4_0
                    | KvPrecision::RotatedQ4_0
                    | KvPrecision::TurboQuantK3V2
            )
            || !matches!(
                isa,
                CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
            )
            || !std::arch::is_aarch64_feature_detected!("neon")
            || !std::arch::is_aarch64_feature_detected!("dotprod")
        {
            return Ok(false);
        }

        let softcap = attn_logit_softcap.filter(|&cap| cap > 0.0);
        let mut out_rot_bufs = [[0.0f32; STACK_HEAD_SCRATCH_CAP]; 4];
        let mut m_max = [f32::NEG_INFINITY; 4];
        let mut l_sum = [0.0f32; 4];
        let mut cur = valid_range.start;
        let end = valid_range.end;

        if self.precision == KvPrecision::TurboQuantK3V2 {
            let mut q1_rot_bufs = [[0.0f32; STACK_HEAD_SCRATCH_CAP]; 4];
            let mut q2_rot_bufs = [[0.0f32; STACK_HEAD_SCRATCH_CAP]; 4];
            let q1_quants: [QueryQ15Block64; 4] = std::array::from_fn(|qh| {
                let src = &q_4heads[qh * head_dim..(qh + 1) * head_dim];
                q1_rot_bufs[qh][..head_dim].copy_from_slice(src);
                apply_turboquant_rademacher_d1_inplace(&mut q1_rot_bufs[qh][..head_dim]);
                let _ = fwht_normalized_inplace_simd(
                    &mut q1_rot_bufs[qh][..head_dim],
                    self.rot_block_size,
                    isa,
                );
                q2_rot_bufs[qh][..head_dim].copy_from_slice(&q1_rot_bufs[qh][..head_dim]);
                apply_turboquant_rademacher_d2_tiled_inplace(&mut q2_rot_bufs[qh][..head_dim]);
                let _ =
                    fwht_normalized_inplace_simd(&mut q2_rot_bufs[qh][..head_dim], QK_Q2_0, isa);
                QueryQ15Block64::from_f32_slice(&q1_rot_bufs[qh][..head_dim])
            });
            let q2_quants: [QueryQ15Block64; 4] = std::array::from_fn(|qh| {
                QueryQ15Block64::from_f32_slice(&q2_rot_bufs[qh][..head_dim])
            });
            let n_blocks = q1_quants[0].n_blocks;

            while cur < end {
                let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                let KvPageData::Bytes { k, v } = &page.data else {
                    unreachable!("typed page storage matches precision");
                };
                let k_head_stride = page.k_head_stride;
                let v_head_stride = page.v_head_stride;
                let k_tok_stride = page.n_kv_heads * k_head_stride;
                let v_tok_stride = page.n_kv_heads * v_head_stride;
                let mut k_off = (tok_in_page * page.n_kv_heads + kv_head) * k_head_stride;
                let mut v_off = (tok_in_page * page.n_kv_heads + kv_head) * v_head_stride;
                let k_base = k.as_ptr();
                let v_base = v.as_ptr();

                let mut t = 0usize;
                while t + 4 <= run_len {
                    let dots = unsafe {
                        if t + 8 <= run_len {
                            let pf = k_off + 4 * k_tok_stride;
                            prefetch_l1(k_base.add(pf));
                            prefetch_l1(k_base.add(pf + k_tok_stride));
                            prefetch_l1(k_base.add(pf + 2 * k_tok_stride));
                            prefetch_l1(k_base.add(pf + 3 * k_tok_stride));
                        }
                        let k_ptrs = [
                            k_base.add(k_off),
                            k_base.add(k_off + k_tok_stride),
                            k_base.add(k_off + 2 * k_tok_stride),
                            k_base.add(k_off + 3 * k_tok_stride),
                        ];
                        dot4x4_turboquant_k3_q15_neon_dotprod(k_ptrs, &q1_quants, &q2_quants)
                    };
                    let v_ptrs = unsafe {
                        [
                            v_base.add(v_off),
                            v_base.add(v_off + v_tok_stride),
                            v_base.add(v_off + 2 * v_tok_stride),
                            v_base.add(v_off + 3 * v_tok_stride),
                        ]
                    };
                    for qh in 0..4 {
                        let s = [
                            apply_logit_softcap(dots[qh][0] * scale, softcap),
                            apply_logit_softcap(dots[qh][1] * scale, softcap),
                            apply_logit_softcap(dots[qh][2] * scale, softcap),
                            apply_logit_softcap(dots[qh][3] * scale, softcap),
                        ];
                        if let Some((alpha, w)) =
                            online_softmax_step4(s, &mut m_max[qh], &mut l_sum[qh])
                        {
                            unsafe {
                                axpy4_q2_0_lloyd_f32_neon(
                                    v_ptrs,
                                    alpha,
                                    w,
                                    &mut out_rot_bufs[qh][..head_dim],
                                    n_blocks,
                                );
                            }
                        }
                    }
                    k_off += 4 * k_tok_stride;
                    v_off += 4 * v_tok_stride;
                    t += 4;
                }
                while t < run_len {
                    let k_ptr = unsafe { k_base.add(k_off) };
                    let v_slice = &v[v_off..v_off + v_head_stride];
                    for qh in 0..4 {
                        let dot = unsafe {
                            dot1_turboquant_k3_q15_neon_dotprod(
                                k_ptr,
                                &q1_quants[qh],
                                &q2_quants[qh],
                            )
                        };
                        let s = apply_logit_softcap(dot * scale, softcap);
                        let out_buf = &mut out_rot_bufs[qh][..head_dim];
                        if s > m_max[qh] {
                            if l_sum[qh] > 0.0 {
                                let alpha = fast_exp_neg_f32(m_max[qh] - s);
                                if alpha == 0.0 {
                                    out_buf.fill(0.0);
                                } else {
                                    scale_f32_slice(out_buf, alpha, isa);
                                }
                                l_sum[qh] = l_sum[qh] * alpha + 1.0;
                            } else {
                                l_sum[qh] = 1.0;
                            }
                            m_max[qh] = s;
                            axpy_q2_0_lloyd_f32(v_slice, 1.0, out_buf, isa)?;
                        } else if s.is_finite() || m_max[qh].is_finite() {
                            let d = s - m_max[qh];
                            if l_sum[qh] < 1.0 || d >= PROB_SKIP_LOGIT_DELTA {
                                let w = fast_exp_neg_f32(d);
                                if w > 0.0 {
                                    l_sum[qh] += w;
                                    axpy_q2_0_lloyd_f32(v_slice, w, out_buf, isa)?;
                                }
                            }
                        }
                    }
                    k_off += k_tok_stride;
                    v_off += v_tok_stride;
                    t += 1;
                }
                cur += run_len;
            }
            for qh in 0..4 {
                let out_buf = &mut out_rot_bufs[qh][..head_dim];
                if l_sum[qh] > 0.0 {
                    scale_f32_slice(out_buf, 1.0 / l_sum[qh], isa);
                    fwht_normalized_inplace_simd(out_buf, self.rot_block_size, isa)?;
                    apply_turboquant_rademacher_d1_inplace(out_buf);
                }
                out_4heads[qh * head_dim..(qh + 1) * head_dim].copy_from_slice(out_buf);
            }
            return Ok(true);
        }

        let mut q_rot_bufs = [[0.0f32; STACK_HEAD_SCRATCH_CAP]; 4];
        let mut out_sal_bufs = [[0.0f32; STACK_HEAD_SCRATCH_CAP]; 4];
        let q_quants: [QueryQ15Block32; 4] = std::array::from_fn(|qh| {
            let src = &q_4heads[qh * head_dim..(qh + 1) * head_dim];
            q_rot_bufs[qh][..head_dim].copy_from_slice(src);
            if matches!(
                self.precision,
                KvPrecision::GsqQ4_0 | KvPrecision::RotatedQ4_0
            ) {
                let _ = fwht_normalized_inplace_simd(
                    &mut q_rot_bufs[qh][..head_dim],
                    self.rot_block_size,
                    isa,
                );
            }
            QueryQ15Block32::from_f32_slice(&q_rot_bufs[qh][..head_dim])
        });
        let n_blocks = q_quants[0].n_blocks;

        match self.precision {
            KvPrecision::Q8_0 => {
                while cur < end {
                    let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                    let KvPageData::Bytes { k, v } = &page.data else {
                        unreachable!("typed page storage matches precision");
                    };
                    let head_stride = page.k_head_stride;
                    let tok_stride = page.n_kv_heads * head_stride;
                    let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;
                    let k_base = k.as_ptr();
                    let v_base = v.as_ptr();

                    let mut t = 0usize;
                    while t + 4 <= run_len {
                        // SAFETY: bounds verified by `locate_page_run` and `t + 4 <= run_len`.
                        let dots = unsafe {
                            if t + 8 <= run_len {
                                let pf = off + 4 * tok_stride;
                                prefetch_l1(k_base.add(pf));
                                prefetch_l1(k_base.add(pf + tok_stride));
                                prefetch_l1(k_base.add(pf + 2 * tok_stride));
                                prefetch_l1(k_base.add(pf + 3 * tok_stride));
                            }
                            let k_ptrs = [
                                k_base.add(off),
                                k_base.add(off + tok_stride),
                                k_base.add(off + 2 * tok_stride),
                                k_base.add(off + 3 * tok_stride),
                            ];
                            dot4x4_q8_0_q15_neon_dotprod(k_ptrs, &q_quants)
                        };
                        let v_ptrs = unsafe {
                            [
                                v_base.add(off),
                                v_base.add(off + tok_stride),
                                v_base.add(off + 2 * tok_stride),
                                v_base.add(off + 3 * tok_stride),
                            ]
                        };
                        for qh in 0..4 {
                            let s = [
                                apply_logit_softcap(dots[qh][0] * scale, softcap),
                                apply_logit_softcap(dots[qh][1] * scale, softcap),
                                apply_logit_softcap(dots[qh][2] * scale, softcap),
                                apply_logit_softcap(dots[qh][3] * scale, softcap),
                            ];
                            if let Some((alpha, w)) =
                                online_softmax_step4(s, &mut m_max[qh], &mut l_sum[qh])
                            {
                                // SAFETY: `out_rot_bufs[qh][..head_dim]` has exact `n_blocks * QK_Q8_0` length.
                                unsafe {
                                    axpy4_q8_0_f32_neon(
                                        v_ptrs,
                                        alpha,
                                        w,
                                        &mut out_rot_bufs[qh][..head_dim],
                                        n_blocks,
                                    );
                                }
                            }
                        }
                        off += 4 * tok_stride;
                        t += 4;
                    }
                    while t < run_len {
                        let k_ptr = unsafe { k_base.add(off) };
                        let v_slice = &v[off..off + head_stride];
                        for qh in 0..4 {
                            let dot = unsafe { dot1_q8_0_q15_neon_dotprod(k_ptr, &q_quants[qh]) };
                            let s = apply_logit_softcap(dot * scale, softcap);
                            let out_buf = &mut out_rot_bufs[qh][..head_dim];
                            if s > m_max[qh] {
                                if l_sum[qh] > 0.0 {
                                    let alpha = fast_exp_neg_f32(m_max[qh] - s);
                                    if alpha == 0.0 {
                                        out_buf.fill(0.0);
                                    } else {
                                        scale_f32_slice(out_buf, alpha, isa);
                                    }
                                    l_sum[qh] = l_sum[qh] * alpha + 1.0;
                                } else {
                                    l_sum[qh] = 1.0;
                                }
                                m_max[qh] = s;
                                axpy_q8_0_f32(v_slice, 1.0, out_buf, isa)?;
                            } else if s.is_finite() || m_max[qh].is_finite() {
                                let d = s - m_max[qh];
                                if l_sum[qh] < 1.0 || d >= PROB_SKIP_LOGIT_DELTA {
                                    let w = fast_exp_neg_f32(d);
                                    if w > 0.0 {
                                        l_sum[qh] += w;
                                        axpy_q8_0_f32(v_slice, w, out_buf, isa)?;
                                    }
                                }
                            }
                        }
                        off += tok_stride;
                        t += 1;
                    }
                    cur += run_len;
                }
                for qh in 0..4 {
                    let dst = &mut out_4heads[qh * head_dim..(qh + 1) * head_dim];
                    dst.copy_from_slice(&out_rot_bufs[qh][..head_dim]);
                    if l_sum[qh] > 0.0 {
                        scale_f32_slice(dst, 1.0 / l_sum[qh], isa);
                    }
                }
                Ok(true)
            }
            KvPrecision::RotatedQ4_0 => {
                while cur < end {
                    let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                    let KvPageData::Bytes { k, v } = &page.data else {
                        unreachable!("typed page storage matches precision");
                    };
                    let k_head_stride = page.k_head_stride;
                    let v_head_stride = page.v_head_stride;
                    let k_tok_stride = page.n_kv_heads * k_head_stride;
                    let v_tok_stride = page.n_kv_heads * v_head_stride;
                    let mut k_off = (tok_in_page * page.n_kv_heads + kv_head) * k_head_stride;
                    let mut v_off = (tok_in_page * page.n_kv_heads + kv_head) * v_head_stride;
                    let k_base = k.as_ptr();
                    let v_base = v.as_ptr();

                    let mut t = 0usize;
                    while t + 4 <= run_len {
                        let dots = unsafe {
                            if t + 8 <= run_len {
                                let pf_k = k_off + 4 * k_tok_stride;
                                prefetch_l1(k_base.add(pf_k));
                                prefetch_l1(k_base.add(pf_k + k_tok_stride));
                                prefetch_l1(k_base.add(pf_k + 2 * k_tok_stride));
                                prefetch_l1(k_base.add(pf_k + 3 * k_tok_stride));
                            }
                            let k_ptrs = [
                                k_base.add(k_off),
                                k_base.add(k_off + k_tok_stride),
                                k_base.add(k_off + 2 * k_tok_stride),
                                k_base.add(k_off + 3 * k_tok_stride),
                            ];
                            dot4x4_q4_0_q15_neon_dotprod(k_ptrs, &q_quants)
                        };
                        let v_ptrs = unsafe {
                            [
                                v_base.add(v_off),
                                v_base.add(v_off + v_tok_stride),
                                v_base.add(v_off + 2 * v_tok_stride),
                                v_base.add(v_off + 3 * v_tok_stride),
                            ]
                        };
                        for qh in 0..4 {
                            let s = [
                                apply_logit_softcap(dots[qh][0] * scale, softcap),
                                apply_logit_softcap(dots[qh][1] * scale, softcap),
                                apply_logit_softcap(dots[qh][2] * scale, softcap),
                                apply_logit_softcap(dots[qh][3] * scale, softcap),
                            ];
                            if let Some((alpha, w)) =
                                online_softmax_step4(s, &mut m_max[qh], &mut l_sum[qh])
                            {
                                unsafe {
                                    axpy4_q4_0_f32_neon(
                                        v_ptrs,
                                        alpha,
                                        w,
                                        &mut out_rot_bufs[qh][..head_dim],
                                        n_blocks,
                                    );
                                }
                            }
                        }
                        k_off += 4 * k_tok_stride;
                        v_off += 4 * v_tok_stride;
                        t += 4;
                    }
                    while t < run_len {
                        let k_ptr = unsafe { k_base.add(k_off) };
                        let v_slice = &v[v_off..v_off + v_head_stride];
                        for qh in 0..4 {
                            let dot = unsafe { dot1_q4_0_q15_neon_dotprod(k_ptr, &q_quants[qh]) };
                            let s = apply_logit_softcap(dot * scale, softcap);
                            let out_buf = &mut out_rot_bufs[qh][..head_dim];
                            if s > m_max[qh] {
                                if l_sum[qh] > 0.0 {
                                    let alpha = fast_exp_neg_f32(m_max[qh] - s);
                                    if alpha == 0.0 {
                                        out_buf.fill(0.0);
                                    } else {
                                        scale_f32_slice(out_buf, alpha, isa);
                                    }
                                    l_sum[qh] = l_sum[qh] * alpha + 1.0;
                                } else {
                                    l_sum[qh] = 1.0;
                                }
                                m_max[qh] = s;
                                axpy_q4_0_f32(v_slice, 1.0, out_buf, isa)?;
                            } else if s.is_finite() || m_max[qh].is_finite() {
                                let d = s - m_max[qh];
                                if l_sum[qh] < 1.0 || d >= PROB_SKIP_LOGIT_DELTA {
                                    let w = fast_exp_neg_f32(d);
                                    if w > 0.0 {
                                        l_sum[qh] += w;
                                        axpy_q4_0_f32(v_slice, w, out_buf, isa)?;
                                    }
                                }
                            }
                        }
                        k_off += k_tok_stride;
                        v_off += v_tok_stride;
                        t += 1;
                    }
                    cur += run_len;
                }
                for qh in 0..4 {
                    let out_buf = &mut out_rot_bufs[qh][..head_dim];
                    if l_sum[qh] > 0.0 {
                        scale_f32_slice(out_buf, 1.0 / l_sum[qh], isa);
                        fwht_normalized_inplace_simd(out_buf, self.rot_block_size, isa)?;
                    }
                    out_4heads[qh * head_dim..(qh + 1) * head_dim].copy_from_slice(out_buf);
                }
                Ok(true)
            }
            KvPrecision::GsqQ4_0 => {
                let n_groups = head_dim / QK_GSQ_Q4;
                let n_q4_blocks = n_groups * 2;
                let bulk_bytes = n_q4_blocks * BYTES_Q4_0;
                while cur < end {
                    let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                    let KvPageData::Bytes { k, v } = &page.data else {
                        unreachable!("typed page storage matches precision");
                    };
                    let head_stride = page.k_head_stride;
                    let tok_stride = page.n_kv_heads * head_stride;
                    let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;
                    let k_base = k.as_ptr();
                    let v_base = v.as_ptr();

                    let mut t = 0usize;
                    while t + 4 <= run_len {
                        let mut dots = unsafe {
                            if t + 8 <= run_len {
                                let pf = off + 4 * tok_stride;
                                prefetch_l1(k_base.add(pf));
                                prefetch_l1(k_base.add(pf + tok_stride));
                                prefetch_l1(k_base.add(pf + 2 * tok_stride));
                                prefetch_l1(k_base.add(pf + 3 * tok_stride));
                            }
                            let k_ptrs = [
                                k_base.add(off),
                                k_base.add(off + tok_stride),
                                k_base.add(off + 2 * tok_stride),
                                k_base.add(off + 3 * tok_stride),
                            ];
                            dot4x4_q4_0_q15_neon_dotprod(k_ptrs, &q_quants)
                        };
                        for lane in 0..4 {
                            let k_sal = &k[off + lane * tok_stride + bulk_bytes
                                ..off + lane * tok_stride + head_stride];
                            let sal4 = gsq_salient_dot4(k_sal, q_4heads, head_dim, n_groups);
                            dots[0][lane] += sal4[0];
                            dots[1][lane] += sal4[1];
                            dots[2][lane] += sal4[2];
                            dots[3][lane] += sal4[3];
                        }
                        let v_ptrs = unsafe {
                            [
                                v_base.add(off),
                                v_base.add(off + tok_stride),
                                v_base.add(off + 2 * tok_stride),
                                v_base.add(off + 3 * tok_stride),
                            ]
                        };
                        for qh in 0..4 {
                            let s = [
                                apply_logit_softcap(dots[qh][0] * scale, softcap),
                                apply_logit_softcap(dots[qh][1] * scale, softcap),
                                apply_logit_softcap(dots[qh][2] * scale, softcap),
                                apply_logit_softcap(dots[qh][3] * scale, softcap),
                            ];
                            if let Some((alpha, w)) =
                                online_softmax_step4(s, &mut m_max[qh], &mut l_sum[qh])
                            {
                                let out_sal = &mut out_sal_bufs[qh][..head_dim];
                                if alpha == 0.0 {
                                    out_sal.fill(0.0);
                                } else if alpha != 1.0 {
                                    scale_f32_slice(out_sal, alpha, isa);
                                }
                                unsafe {
                                    axpy4_q4_0_f32_neon(
                                        v_ptrs,
                                        alpha,
                                        w,
                                        &mut out_rot_bufs[qh][..head_dim],
                                        n_q4_blocks,
                                    );
                                }
                                for (lane, &wt) in w.iter().enumerate() {
                                    if wt > 0.0 {
                                        let v_sal = &v[off + lane * tok_stride + bulk_bytes
                                            ..off + lane * tok_stride + head_stride];
                                        gsq_salient_axpy(v_sal, wt, out_sal, n_groups);
                                    }
                                }
                            }
                        }
                        off += 4 * tok_stride;
                        t += 4;
                    }
                    while t < run_len {
                        let k_ptr = unsafe { k_base.add(off) };
                        let k_sal = &k[off + bulk_bytes..off + head_stride];
                        let v_bulk = &v[off..off + bulk_bytes];
                        let v_sal = &v[off + bulk_bytes..off + head_stride];
                        for qh in 0..4 {
                            let q_unrot = &q_4heads[qh * head_dim..(qh + 1) * head_dim];
                            let dot = unsafe { dot1_q4_0_q15_neon_dotprod(k_ptr, &q_quants[qh]) }
                                + gsq_salient_dot(k_sal, q_unrot, n_groups);
                            let s = apply_logit_softcap(dot * scale, softcap);
                            let out_rot = &mut out_rot_bufs[qh][..head_dim];
                            let out_sal = &mut out_sal_bufs[qh][..head_dim];
                            if s > m_max[qh] {
                                if l_sum[qh] > 0.0 {
                                    let alpha = fast_exp_neg_f32(m_max[qh] - s);
                                    if alpha == 0.0 {
                                        out_rot.fill(0.0);
                                        out_sal.fill(0.0);
                                    } else {
                                        scale_f32_slice(out_rot, alpha, isa);
                                        scale_f32_slice(out_sal, alpha, isa);
                                    }
                                    l_sum[qh] = l_sum[qh] * alpha + 1.0;
                                } else {
                                    l_sum[qh] = 1.0;
                                }
                                m_max[qh] = s;
                                axpy_q4_0_f32(v_bulk, 1.0, out_rot, isa)?;
                                gsq_salient_axpy(v_sal, 1.0, out_sal, n_groups);
                            } else if s.is_finite() || m_max[qh].is_finite() {
                                let d = s - m_max[qh];
                                if l_sum[qh] < 1.0 || d >= PROB_SKIP_LOGIT_DELTA {
                                    let w = fast_exp_neg_f32(d);
                                    if w > 0.0 {
                                        l_sum[qh] += w;
                                        axpy_q4_0_f32(v_bulk, w, out_rot, isa)?;
                                        gsq_salient_axpy(v_sal, w, out_sal, n_groups);
                                    }
                                }
                            }
                        }
                        off += tok_stride;
                        t += 1;
                    }
                    cur += run_len;
                }
                for qh in 0..4 {
                    let out_rot = &mut out_rot_bufs[qh][..head_dim];
                    let out_sal = &mut out_sal_bufs[qh][..head_dim];
                    if l_sum[qh] > 0.0 {
                        let inv_l = 1.0 / l_sum[qh];
                        scale_f32_slice(out_rot, inv_l, isa);
                        fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
                        axpy_f32_slice(out_rot, out_sal, inv_l, isa);
                    }
                    out_4heads[qh * head_dim..(qh + 1) * head_dim].copy_from_slice(out_rot);
                }
                Ok(true)
            }
            _ => Ok(false),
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
            let head_stride = page.k_head_stride;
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
                    let d = s - m_max;
                    if l_sum < 1.0 || d >= PROB_SKIP_LOGIT_DELTA {
                        let w = fast_exp_neg_f32(d);
                        if w > 0.0 {
                            l_sum += w;
                            axpy_f32_slice(out_head, v_slice, w, isa);
                        }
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
            let head_stride = page.k_head_stride;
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
                        *dst = f16_to_f32_fast(bits);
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
                    let d = s - m_max;
                    if l_sum >= 1.0 && d < PROB_SKIP_LOGIT_DELTA {
                        0.0
                    } else {
                        let w = fast_exp_neg_f32(d);
                        if w > 0.0 {
                            l_sum += w;
                        }
                        w
                    }
                } else {
                    0.0
                };

                if weight > 0.0 {
                    let mut j = 0usize;
                    while j < head_dim {
                        let n = (head_dim - j).min(chunk_buf.len());
                        for (dst, &bits) in chunk_buf[..n].iter_mut().zip(v_u16[j..j + n].iter()) {
                            *dst = f16_to_f32_fast(bits);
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

        #[cfg(target_arch = "aarch64")]
        let use_neon_sdot = matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && q_padded.len() <= STACK_HEAD_SCRATCH_CAP
            && out_head.len() == q_padded.len()
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod");

        #[cfg(target_arch = "aarch64")]
        if use_neon_sdot {
            let q_quant = QueryQ15Block32::from_f32_slice(q_padded);
            let n_blocks = q_quant.n_blocks;
            while cur < end {
                let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                let KvPageData::Bytes { k, v } = &page.data else {
                    unreachable!("typed page storage matches precision");
                };
                let head_stride = page.k_head_stride;
                let tok_stride = page.n_kv_heads * head_stride;
                let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;
                let k_base = k.as_ptr();
                let v_base = v.as_ptr();

                let mut t = 0usize;
                while t + 4 <= run_len {
                    // SAFETY: bounds verified by `locate_page_run` and `t + 4 <= run_len`.
                    let dots = unsafe {
                        if t + 8 <= run_len {
                            let pf = off + 4 * tok_stride;
                            prefetch_l1(k_base.add(pf));
                            prefetch_l1(k_base.add(pf + tok_stride));
                            prefetch_l1(k_base.add(pf + 2 * tok_stride));
                            prefetch_l1(k_base.add(pf + 3 * tok_stride));
                        }
                        let k_ptrs = [
                            k_base.add(off),
                            k_base.add(off + tok_stride),
                            k_base.add(off + 2 * tok_stride),
                            k_base.add(off + 3 * tok_stride),
                        ];
                        dot4_q8_0_q15_neon_dotprod(k_ptrs, &q_quant)
                    };
                    let s = [
                        apply_logit_softcap(dots[0] * scale, softcap),
                        apply_logit_softcap(dots[1] * scale, softcap),
                        apply_logit_softcap(dots[2] * scale, softcap),
                        apply_logit_softcap(dots[3] * scale, softcap),
                    ];
                    if let Some((alpha, w)) = online_softmax_step4(s, &mut m_max, &mut l_sum) {
                        // SAFETY: `off + 3 * tok_stride + head_stride <= v.len()` and `out_head.len() == n_blocks * QK_Q8_0`.
                        unsafe {
                            let v_ptrs = [
                                v_base.add(off),
                                v_base.add(off + tok_stride),
                                v_base.add(off + 2 * tok_stride),
                                v_base.add(off + 3 * tok_stride),
                            ];
                            axpy4_q8_0_f32_neon(v_ptrs, alpha, w, out_head, n_blocks);
                        }
                    }
                    off += 4 * tok_stride;
                    t += 4;
                }
                while t < run_len {
                    // SAFETY: `t < run_len` implies `off + head_stride <= k.len()`.
                    let dot = unsafe { dot1_q8_0_q15_neon_dotprod(k_base.add(off), &q_quant) };
                    let s = apply_logit_softcap(dot * scale, softcap);
                    if s > m_max {
                        if l_sum > 0.0 {
                            let alpha = fast_exp_neg_f32(m_max - s);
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
                        let d = s - m_max;
                        if l_sum < 1.0 || d >= PROB_SKIP_LOGIT_DELTA {
                            let w = fast_exp_neg_f32(d);
                            if w > 0.0 {
                                l_sum += w;
                                axpy_q8_0_f32(&v[off..off + head_stride], w, out_head, isa)?;
                            }
                        }
                    }
                    off += tok_stride;
                    t += 1;
                }
                cur += run_len;
            }
            if l_sum > 0.0 {
                scale_f32_slice(out_head, 1.0 / l_sum, isa);
            }
            return Ok(());
        }

        while cur < end {
            let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
            let KvPageData::Bytes { k, v } = &page.data else {
                unreachable!("typed page storage matches precision");
            };
            let head_stride = page.k_head_stride;
            let tok_stride = page.n_kv_heads * head_stride;
            let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;

            for _ in 0..run_len {
                let dot = vec_dot_q8_0_f32(&k[off..off + head_stride], q_padded, isa)?;
                let s = apply_logit_softcap(dot * scale, softcap);
                if s > m_max {
                    if l_sum > 0.0 {
                        let alpha = fast_exp_neg_f32(m_max - s);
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
                    let d = s - m_max;
                    if l_sum < 1.0 || d >= PROB_SKIP_LOGIT_DELTA {
                        let w = fast_exp_neg_f32(d);
                        if w > 0.0 {
                            l_sum += w;
                            axpy_q8_0_f32(&v[off..off + head_stride], w, out_head, isa)?;
                        }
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

    /// `O(1)`-FWHT streaming FlashAttention-2 for Group-Salient Quantization
    /// ([`KvPrecision::GsqQ4_0`]):
    /// - Rotates `q_head` ONCE into `q_rot` before the token loop (`O(1)` FWHT).
    /// - Evaluates bulk `Q4_0` rotated Q·K and V-AXPY via 4-token-unrolled
    ///   ARM64 NEON `sdot` or x86_64 AVX2 / AVX-512VNNI kernels while adding
    ///   the exact FP16 top-2 salient outlier contributions directly in
    ///   unrotated space (`2` FMAs per 64 dims, zero extra FWHTs).
    /// - Normalizes and applies ONE inverse FWHT at the end (`out_head = H * (out_rot / l_sum) + out_salient / l_sum`).
    #[allow(clippy::too_many_arguments)]
    fn flash_attention_gsq_q4_0(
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
            let mut q_pad = [0.0f32; STACK_HEAD_SCRATCH_CAP];
            let mut q_rot = [0.0f32; STACK_HEAD_SCRATCH_CAP];
            let mut o_rot = [0.0f32; STACK_HEAD_SCRATCH_CAP];
            let mut o_sal = [0.0f32; STACK_HEAD_SCRATCH_CAP];
            self.flash_attention_gsq_q4_0_with_bufs(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                &mut q_pad[..padded],
                &mut q_rot[..padded],
                &mut o_rot[..padded],
                &mut o_sal[..padded],
                isa,
            )
        } else {
            let _ = scratch;
            let mut heap = vec![0.0f32; 4 * padded];
            let (q_pad, rest1) = heap.split_at_mut(padded);
            let (q_rot, rest2) = rest1.split_at_mut(padded);
            let (o_rot, o_sal) = rest2.split_at_mut(padded);
            self.flash_attention_gsq_q4_0_with_bufs(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                q_pad,
                q_rot,
                o_rot,
                o_sal,
                isa,
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn flash_attention_gsq_q4_0_with_bufs(
        &self,
        valid_range: Range<usize>,
        kv_head: usize,
        q_head: &[f32],
        scale: f32,
        softcap: Option<f32>,
        out_head: &mut [f32],
        q_pad: &mut [f32],
        q_rot: &mut [f32],
        out_rot: &mut [f32],
        out_sal: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        q_pad[..self.head_dim].copy_from_slice(q_head);
        q_pad[self.head_dim..].fill(0.0);
        q_rot.copy_from_slice(q_pad);
        out_rot.fill(0.0);
        out_sal.fill(0.0);
        fwht_normalized_inplace_simd(q_rot, self.rot_block_size, isa)?;

        let n_groups = self.padded_head_dim / QK_GSQ_Q4;
        let n_q4_blocks = n_groups * 2;
        let bulk_bytes = n_q4_blocks * BYTES_Q4_0;

        let mut m_max = f32::NEG_INFINITY;
        let mut l_sum = 0.0f32;
        let mut cur = valid_range.start;
        let end = valid_range.end;

        #[cfg(target_arch = "aarch64")]
        let use_neon_sdot = matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && q_rot.len() <= STACK_HEAD_SCRATCH_CAP
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod");

        #[cfg(target_arch = "aarch64")]
        if use_neon_sdot {
            let q_quant = QueryQ15Block32::from_f32_slice(q_rot);
            while cur < end {
                let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                let KvPageData::Bytes { k, v } = &page.data else {
                    unreachable!("typed page storage matches precision");
                };
                let head_stride = page.k_head_stride;
                let tok_stride = page.n_kv_heads * head_stride;
                let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;
                let k_base = k.as_ptr();
                let v_base = v.as_ptr();

                let mut t = 0usize;
                while t + 4 <= run_len {
                    // SAFETY: bounds verified by `locate_page_run` and `t + 4 <= run_len`.
                    let mut dots = unsafe {
                        if t + 8 <= run_len {
                            let pf = off + 4 * tok_stride;
                            prefetch_l1(k_base.add(pf));
                            prefetch_l1(k_base.add(pf + tok_stride));
                            prefetch_l1(k_base.add(pf + 2 * tok_stride));
                            prefetch_l1(k_base.add(pf + 3 * tok_stride));
                        }
                        let k_ptrs = [
                            k_base.add(off),
                            k_base.add(off + tok_stride),
                            k_base.add(off + 2 * tok_stride),
                            k_base.add(off + 3 * tok_stride),
                        ];
                        dot4_q4_0_q15_neon_dotprod(k_ptrs, &q_quant)
                    };
                    for lane in 0..4 {
                        let k_tok =
                            &k[off + lane * tok_stride..off + lane * tok_stride + head_stride];
                        dots[lane] += gsq_salient_dot(&k_tok[bulk_bytes..], q_pad, n_groups);
                    }

                    let s = [
                        apply_logit_softcap(dots[0] * scale, softcap),
                        apply_logit_softcap(dots[1] * scale, softcap),
                        apply_logit_softcap(dots[2] * scale, softcap),
                        apply_logit_softcap(dots[3] * scale, softcap),
                    ];
                    if let Some((alpha, w)) = online_softmax_step4(s, &mut m_max, &mut l_sum) {
                        if alpha == 0.0 {
                            out_sal.fill(0.0);
                        } else if alpha != 1.0 {
                            scale_f32_slice(out_sal, alpha, isa);
                        }
                        // SAFETY: `off + 3 * tok_stride + bulk_bytes <= v.len()`.
                        unsafe {
                            if t + 8 <= run_len {
                                let pf = off + 4 * tok_stride;
                                prefetch_l1(v_base.add(pf));
                                prefetch_l1(v_base.add(pf + tok_stride));
                                prefetch_l1(v_base.add(pf + 2 * tok_stride));
                                prefetch_l1(v_base.add(pf + 3 * tok_stride));
                            }
                            let v_ptrs = [
                                v_base.add(off),
                                v_base.add(off + tok_stride),
                                v_base.add(off + 2 * tok_stride),
                                v_base.add(off + 3 * tok_stride),
                            ];
                            axpy4_q4_0_f32_neon(v_ptrs, alpha, w, out_rot, n_q4_blocks);
                        }
                        for (lane, &wt) in w.iter().enumerate() {
                            if wt > 0.0 {
                                let v_tok = &v[off + lane * tok_stride
                                    ..off + lane * tok_stride + head_stride];
                                gsq_salient_axpy(&v_tok[bulk_bytes..], wt, out_sal, n_groups);
                            }
                        }
                    }

                    off += 4 * tok_stride;
                    t += 4;
                }

                while t < run_len {
                    // SAFETY: `t < run_len` implies `off + head_stride <= k.len()`.
                    let bulk_dot = unsafe { dot1_q4_0_q15_neon_dotprod(k_base.add(off), &q_quant) };
                    let dot = bulk_dot
                        + gsq_salient_dot(&k[off + bulk_bytes..off + head_stride], q_pad, n_groups);
                    let s = apply_logit_softcap(dot * scale, softcap);
                    if s > m_max {
                        if l_sum > 0.0 {
                            let alpha = (m_max - s).exp();
                            if alpha == 0.0 {
                                out_rot.fill(0.0);
                                out_sal.fill(0.0);
                            } else {
                                scale_f32_slice(out_rot, alpha, isa);
                                scale_f32_slice(out_sal, alpha, isa);
                            }
                            l_sum = l_sum * alpha + 1.0;
                        } else {
                            l_sum = 1.0;
                        }
                        m_max = s;
                        axpy_q4_0_f32(&v[off..off + bulk_bytes], 1.0, out_rot, isa)?;
                        gsq_salient_axpy(
                            &v[off + bulk_bytes..off + head_stride],
                            1.0,
                            out_sal,
                            n_groups,
                        );
                    } else if s.is_finite() || m_max.is_finite() {
                        let w = (s - m_max).exp();
                        if w > 0.0 {
                            l_sum += w;
                            axpy_q4_0_f32(&v[off..off + bulk_bytes], w, out_rot, isa)?;
                            gsq_salient_axpy(
                                &v[off + bulk_bytes..off + head_stride],
                                w,
                                out_sal,
                                n_groups,
                            );
                        }
                    }
                    off += tok_stride;
                    t += 1;
                }
                cur += run_len;
            }

            if l_sum > 0.0 {
                let inv_l = 1.0 / l_sum;
                scale_f32_slice(out_rot, inv_l, isa);
                fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
                for d in 0..self.head_dim {
                    out_head[d] = out_rot[d] + out_sal[d] * inv_l;
                }
            } else {
                out_head.fill(0.0);
            }
            return Ok(());
        }

        #[cfg(target_arch = "x86_64")]
        let use_x86_avx512 = isa == CpuIsa::X86Avx512Vnni
            && q_rot.len() <= STACK_HEAD_SCRATCH_CAP
            && crate::engine::quant_kernels::host_has_avx512_vnni();
        #[cfg(target_arch = "x86_64")]
        let use_x86_avx2 = !use_x86_avx512
            && matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && q_rot.len() <= STACK_HEAD_SCRATCH_CAP
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma");

        #[cfg(target_arch = "x86_64")]
        if use_x86_avx512 || use_x86_avx2 {
            let q_quant = QueryQ15Block32::from_f32_slice(q_rot);
            while cur < end {
                let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                let KvPageData::Bytes { k, v } = &page.data else {
                    unreachable!("typed page storage matches precision");
                };
                let head_stride = page.k_head_stride;
                let tok_stride = page.n_kv_heads * head_stride;
                let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;
                let k_base = k.as_ptr();
                let v_base = v.as_ptr();

                let mut t = 0usize;
                while t + 4 <= run_len {
                    let mut dots = unsafe {
                        if t + 8 <= run_len {
                            let pf = off + 4 * tok_stride;
                            prefetch_l1(k_base.add(pf));
                            prefetch_l1(k_base.add(pf + tok_stride));
                            prefetch_l1(k_base.add(pf + 2 * tok_stride));
                            prefetch_l1(k_base.add(pf + 3 * tok_stride));
                        }
                        let k_ptrs = [
                            k_base.add(off),
                            k_base.add(off + tok_stride),
                            k_base.add(off + 2 * tok_stride),
                            k_base.add(off + 3 * tok_stride),
                        ];
                        if use_x86_avx512 {
                            dot4_q4_0_q15_avx512(k_ptrs, &q_quant)
                        } else {
                            dot4_q4_0_q15_avx2(k_ptrs, &q_quant)
                        }
                    };
                    for lane in 0..4 {
                        let k_tok =
                            &k[off + lane * tok_stride..off + lane * tok_stride + head_stride];
                        dots[lane] += gsq_salient_dot(&k_tok[bulk_bytes..], q_pad, n_groups);
                    }

                    let s = [
                        apply_logit_softcap(dots[0] * scale, softcap),
                        apply_logit_softcap(dots[1] * scale, softcap),
                        apply_logit_softcap(dots[2] * scale, softcap),
                        apply_logit_softcap(dots[3] * scale, softcap),
                    ];
                    if let Some((alpha, w)) = online_softmax_step4(s, &mut m_max, &mut l_sum) {
                        if alpha == 0.0 {
                            out_sal.fill(0.0);
                        } else if alpha != 1.0 {
                            scale_f32_slice(out_sal, alpha, isa);
                        }
                        unsafe {
                            if t + 8 <= run_len {
                                let pf = off + 4 * tok_stride;
                                prefetch_l1(v_base.add(pf));
                                prefetch_l1(v_base.add(pf + tok_stride));
                                prefetch_l1(v_base.add(pf + 2 * tok_stride));
                                prefetch_l1(v_base.add(pf + 3 * tok_stride));
                            }
                            let v_ptrs = [
                                v_base.add(off),
                                v_base.add(off + tok_stride),
                                v_base.add(off + 2 * tok_stride),
                                v_base.add(off + 3 * tok_stride),
                            ];
                            if use_x86_avx512 {
                                axpy4_q4_0_f32_avx512(v_ptrs, alpha, w, out_rot, n_q4_blocks);
                            } else {
                                axpy4_q4_0_f32_avx2(v_ptrs, alpha, w, out_rot, n_q4_blocks);
                            }
                        }
                        for (lane, &wt) in w.iter().enumerate() {
                            if wt > 0.0 {
                                let v_tok = &v[off + lane * tok_stride
                                    ..off + lane * tok_stride + head_stride];
                                gsq_salient_axpy(&v_tok[bulk_bytes..], wt, out_sal, n_groups);
                            }
                        }
                    }

                    off += 4 * tok_stride;
                    t += 4;
                }

                while t < run_len {
                    let bulk_dot = unsafe {
                        if use_x86_avx512 {
                            dot1_q4_0_q15_avx512(k_base.add(off), &q_quant)
                        } else {
                            dot1_q4_0_q15_avx2(k_base.add(off), &q_quant)
                        }
                    };
                    let dot = bulk_dot
                        + gsq_salient_dot(&k[off + bulk_bytes..off + head_stride], q_pad, n_groups);
                    let s = apply_logit_softcap(dot * scale, softcap);
                    if s > m_max {
                        if l_sum > 0.0 {
                            let alpha = (m_max - s).exp();
                            if alpha == 0.0 {
                                out_rot.fill(0.0);
                                out_sal.fill(0.0);
                            } else {
                                scale_f32_slice(out_rot, alpha, isa);
                                scale_f32_slice(out_sal, alpha, isa);
                            }
                            l_sum = l_sum * alpha + 1.0;
                        } else {
                            l_sum = 1.0;
                        }
                        m_max = s;
                        axpy_q4_0_f32(&v[off..off + bulk_bytes], 1.0, out_rot, isa)?;
                        gsq_salient_axpy(
                            &v[off + bulk_bytes..off + head_stride],
                            1.0,
                            out_sal,
                            n_groups,
                        );
                    } else if s.is_finite() || m_max.is_finite() {
                        let w = (s - m_max).exp();
                        if w > 0.0 {
                            l_sum += w;
                            axpy_q4_0_f32(&v[off..off + bulk_bytes], w, out_rot, isa)?;
                            gsq_salient_axpy(
                                &v[off + bulk_bytes..off + head_stride],
                                w,
                                out_sal,
                                n_groups,
                            );
                        }
                    }
                    off += tok_stride;
                    t += 1;
                }
                cur += run_len;
            }

            if l_sum > 0.0 {
                let inv_l = 1.0 / l_sum;
                scale_f32_slice(out_rot, inv_l, isa);
                fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
                for d in 0..self.head_dim {
                    out_head[d] = out_rot[d] + out_sal[d] * inv_l;
                }
            } else {
                out_head.fill(0.0);
            }
            return Ok(());
        }

        while cur < end {
            let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
            let KvPageData::Bytes { k, v } = &page.data else {
                unreachable!("typed page storage matches precision");
            };
            let head_stride = page.k_head_stride;
            let tok_stride = page.n_kv_heads * head_stride;
            let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;

            let mut t = 0usize;
            while t + 4 <= run_len {
                let mut s = [0.0f32; 4];
                for (lane, s_lane) in s.iter_mut().enumerate() {
                    let k_tok = &k[off + lane * tok_stride..off + lane * tok_stride + head_stride];
                    let bulk_dot = vec_dot_q4_0_f32(&k_tok[..bulk_bytes], q_rot, isa)?;
                    let dot = bulk_dot + gsq_salient_dot(&k_tok[bulk_bytes..], q_pad, n_groups);
                    *s_lane = apply_logit_softcap(dot * scale, softcap);
                }
                if let Some((alpha, w)) = online_softmax_step4(s, &mut m_max, &mut l_sum) {
                    if alpha == 0.0 {
                        out_rot.fill(0.0);
                        out_sal.fill(0.0);
                    } else if alpha != 1.0 {
                        scale_f32_slice(out_rot, alpha, isa);
                        scale_f32_slice(out_sal, alpha, isa);
                    }
                    for (lane, &wt) in w.iter().enumerate() {
                        if wt > 0.0 {
                            let v_tok =
                                &v[off + lane * tok_stride..off + lane * tok_stride + head_stride];
                            axpy_q4_0_f32(&v_tok[..bulk_bytes], wt, out_rot, isa)?;
                            gsq_salient_axpy(&v_tok[bulk_bytes..], wt, out_sal, n_groups);
                        }
                    }
                }
                off += 4 * tok_stride;
                t += 4;
            }

            while t < run_len {
                let bulk_dot = vec_dot_q4_0_f32(&k[off..off + bulk_bytes], q_rot, isa)?;
                let dot = bulk_dot
                    + gsq_salient_dot(&k[off + bulk_bytes..off + head_stride], q_pad, n_groups);
                let s = apply_logit_softcap(dot * scale, softcap);
                if s > m_max {
                    if l_sum > 0.0 {
                        let alpha = (m_max - s).exp();
                        if alpha == 0.0 {
                            out_rot.fill(0.0);
                            out_sal.fill(0.0);
                        } else {
                            scale_f32_slice(out_rot, alpha, isa);
                            scale_f32_slice(out_sal, alpha, isa);
                        }
                        l_sum = l_sum * alpha + 1.0;
                    } else {
                        l_sum = 1.0;
                    }
                    m_max = s;
                    axpy_q4_0_f32(&v[off..off + bulk_bytes], 1.0, out_rot, isa)?;
                    gsq_salient_axpy(
                        &v[off + bulk_bytes..off + head_stride],
                        1.0,
                        out_sal,
                        n_groups,
                    );
                } else if s.is_finite() || m_max.is_finite() {
                    let w = (s - m_max).exp();
                    if w > 0.0 {
                        l_sum += w;
                        axpy_q4_0_f32(&v[off..off + bulk_bytes], w, out_rot, isa)?;
                        gsq_salient_axpy(
                            &v[off + bulk_bytes..off + head_stride],
                            w,
                            out_sal,
                            n_groups,
                        );
                    }
                }
                off += tok_stride;
                t += 1;
            }
            cur += run_len;
        }

        if l_sum > 0.0 {
            let inv_l = 1.0 / l_sum;
            scale_f32_slice(out_rot, inv_l, isa);
            fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
            for d in 0..self.head_dim {
                out_head[d] = out_rot[d] + out_sal[d] * inv_l;
            }
        } else {
            out_head.fill(0.0);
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
        q_rot[self.head_dim..].fill(0.0);
        out_rot.fill(0.0);
        fwht_normalized_inplace_simd(q_rot, self.rot_block_size, isa)?;

        let mut m_max = f32::NEG_INFINITY;
        let mut l_sum = 0.0f32;
        let mut cur = valid_range.start;
        let end = valid_range.end;

        #[cfg(target_arch = "aarch64")]
        let use_neon_sdot = matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && q_rot.len() <= STACK_HEAD_SCRATCH_CAP
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod");

        #[cfg(target_arch = "aarch64")]
        if use_neon_sdot {
            // Quantize rotated query ONCE per head outside the token loop into
            // a tiny stack-allocated split-i8 (Q15) buffer for exact NEON sdot.
            let q_quant = QueryQ15Block32::from_f32_slice(q_rot);
            let n_blocks = q_quant.n_blocks;

            while cur < end {
                let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                let KvPageData::Bytes { k, v } = &page.data else {
                    unreachable!("typed page storage matches precision");
                };
                let k_head_stride = page.k_head_stride;
                let v_head_stride = page.v_head_stride;
                let k_tok_stride = page.n_kv_heads * k_head_stride;
                let v_tok_stride = page.n_kv_heads * v_head_stride;
                let mut k_off = (tok_in_page * page.n_kv_heads + kv_head) * k_head_stride;
                let mut v_off = (tok_in_page * page.n_kv_heads + kv_head) * v_head_stride;
                let k_base = k.as_ptr();
                let v_base = v.as_ptr();

                let mut t = 0usize;
                while t + 4 <= run_len {
                    // SAFETY: `t + 4 <= run_len <= page.token_capacity() - tok_in_page`,
                    // `kv_head < page.n_kv_heads`, and `k_head_stride == n_blocks * BYTES_Q4_0`.
                    let dots = unsafe {
                        if t + 8 <= run_len {
                            let pf_k = k_off + 4 * k_tok_stride;
                            prefetch_l1(k_base.add(pf_k));
                            prefetch_l1(k_base.add(pf_k + k_tok_stride));
                            prefetch_l1(k_base.add(pf_k + 2 * k_tok_stride));
                            prefetch_l1(k_base.add(pf_k + 3 * k_tok_stride));
                        }
                        let k_ptrs = [
                            k_base.add(k_off),
                            k_base.add(k_off + k_tok_stride),
                            k_base.add(k_off + 2 * k_tok_stride),
                            k_base.add(k_off + 3 * k_tok_stride),
                        ];
                        dot4_q4_0_q15_neon_dotprod(k_ptrs, &q_quant)
                    };

                    let s = [
                        apply_logit_softcap(dots[0] * scale, softcap),
                        apply_logit_softcap(dots[1] * scale, softcap),
                        apply_logit_softcap(dots[2] * scale, softcap),
                        apply_logit_softcap(dots[3] * scale, softcap),
                    ];
                    if let Some((alpha, w)) = online_softmax_step4(s, &mut m_max, &mut l_sum) {
                        // SAFETY: `v_off + 3 * v_tok_stride + v_head_stride <= v.len()` and
                        // `out_rot.len() == n_blocks * QK_Q4_0`.
                        unsafe {
                            if t + 8 <= run_len {
                                let pf_v = v_off + 4 * v_tok_stride;
                                prefetch_l1(v_base.add(pf_v));
                                prefetch_l1(v_base.add(pf_v + v_tok_stride));
                                prefetch_l1(v_base.add(pf_v + 2 * v_tok_stride));
                                prefetch_l1(v_base.add(pf_v + 3 * v_tok_stride));
                            }
                            let v_ptrs = [
                                v_base.add(v_off),
                                v_base.add(v_off + v_tok_stride),
                                v_base.add(v_off + 2 * v_tok_stride),
                                v_base.add(v_off + 3 * v_tok_stride),
                            ];
                            axpy4_q4_0_f32_neon(v_ptrs, alpha, w, out_rot, n_blocks);
                        }
                    }

                    k_off += 4 * k_tok_stride;
                    v_off += 4 * v_tok_stride;
                    t += 4;
                }

                while t < run_len {
                    // SAFETY: `t < run_len` implies `k_off + k_head_stride <= k.len()`.
                    let dot = unsafe { dot1_q4_0_q15_neon_dotprod(k_base.add(k_off), &q_quant) };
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
                        axpy_q4_0_f32(&v[v_off..v_off + v_head_stride], 1.0, out_rot, isa)?;
                    } else if s.is_finite() || m_max.is_finite() {
                        let w = (s - m_max).exp();
                        if w > 0.0 {
                            l_sum += w;
                            axpy_q4_0_f32(&v[v_off..v_off + v_head_stride], w, out_rot, isa)?;
                        }
                    }
                    k_off += k_tok_stride;
                    v_off += v_tok_stride;
                    t += 1;
                }
                cur += run_len;
            }

            if l_sum > 0.0 {
                scale_f32_slice(out_rot, 1.0 / l_sum, isa);
                fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
                out_head.copy_from_slice(&out_rot[..self.head_dim]);
            } else {
                out_head.fill(0.0);
            }
            return Ok(());
        }

        #[cfg(target_arch = "x86_64")]
        let use_x86_avx512 = isa == CpuIsa::X86Avx512Vnni
            && q_rot.len() <= STACK_HEAD_SCRATCH_CAP
            && crate::engine::quant_kernels::host_has_avx512_vnni();
        #[cfg(target_arch = "x86_64")]
        let use_x86_avx2 = !use_x86_avx512
            && matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && q_rot.len() <= STACK_HEAD_SCRATCH_CAP
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma");

        #[cfg(target_arch = "x86_64")]
        if use_x86_avx512 || use_x86_avx2 {
            let q_quant = QueryQ15Block32::from_f32_slice(q_rot);
            let n_blocks = q_quant.n_blocks;

            while cur < end {
                let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                let KvPageData::Bytes { k, v } = &page.data else {
                    unreachable!("typed page storage matches precision");
                };
                let k_head_stride = page.k_head_stride;
                let v_head_stride = page.v_head_stride;
                let k_tok_stride = page.n_kv_heads * k_head_stride;
                let v_tok_stride = page.n_kv_heads * v_head_stride;
                let mut k_off = (tok_in_page * page.n_kv_heads + kv_head) * k_head_stride;
                let mut v_off = (tok_in_page * page.n_kv_heads + kv_head) * v_head_stride;
                let k_base = k.as_ptr();
                let v_base = v.as_ptr();

                let mut t = 0usize;
                while t + 4 <= run_len {
                    let dots = unsafe {
                        if t + 8 <= run_len {
                            let pf_k = k_off + 4 * k_tok_stride;
                            prefetch_l1(k_base.add(pf_k));
                            prefetch_l1(k_base.add(pf_k + k_tok_stride));
                            prefetch_l1(k_base.add(pf_k + 2 * k_tok_stride));
                            prefetch_l1(k_base.add(pf_k + 3 * k_tok_stride));
                        }
                        let k_ptrs = [
                            k_base.add(k_off),
                            k_base.add(k_off + k_tok_stride),
                            k_base.add(k_off + 2 * k_tok_stride),
                            k_base.add(k_off + 3 * k_tok_stride),
                        ];
                        if use_x86_avx512 {
                            dot4_q4_0_q15_avx512(k_ptrs, &q_quant)
                        } else {
                            dot4_q4_0_q15_avx2(k_ptrs, &q_quant)
                        }
                    };

                    let s = [
                        apply_logit_softcap(dots[0] * scale, softcap),
                        apply_logit_softcap(dots[1] * scale, softcap),
                        apply_logit_softcap(dots[2] * scale, softcap),
                        apply_logit_softcap(dots[3] * scale, softcap),
                    ];
                    if let Some((alpha, w)) = online_softmax_step4(s, &mut m_max, &mut l_sum) {
                        unsafe {
                            if t + 8 <= run_len {
                                let pf_v = v_off + 4 * v_tok_stride;
                                prefetch_l1(v_base.add(pf_v));
                                prefetch_l1(v_base.add(pf_v + v_tok_stride));
                                prefetch_l1(v_base.add(pf_v + 2 * v_tok_stride));
                                prefetch_l1(v_base.add(pf_v + 3 * v_tok_stride));
                            }
                            let v_ptrs = [
                                v_base.add(v_off),
                                v_base.add(v_off + v_tok_stride),
                                v_base.add(v_off + 2 * v_tok_stride),
                                v_base.add(v_off + 3 * v_tok_stride),
                            ];
                            if use_x86_avx512 {
                                axpy4_q4_0_f32_avx512(v_ptrs, alpha, w, out_rot, n_blocks);
                            } else {
                                axpy4_q4_0_f32_avx2(v_ptrs, alpha, w, out_rot, n_blocks);
                            }
                        }
                    }

                    k_off += 4 * k_tok_stride;
                    v_off += 4 * v_tok_stride;
                    t += 4;
                }

                while t < run_len {
                    let dot = unsafe {
                        if use_x86_avx512 {
                            dot1_q4_0_q15_avx512(k_base.add(k_off), &q_quant)
                        } else {
                            dot1_q4_0_q15_avx2(k_base.add(k_off), &q_quant)
                        }
                    };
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
                        axpy_q4_0_f32(&v[v_off..v_off + v_head_stride], 1.0, out_rot, isa)?;
                    } else if s.is_finite() || m_max.is_finite() {
                        let w = (s - m_max).exp();
                        if w > 0.0 {
                            l_sum += w;
                            axpy_q4_0_f32(&v[v_off..v_off + v_head_stride], w, out_rot, isa)?;
                        }
                    }
                    k_off += k_tok_stride;
                    v_off += v_tok_stride;
                    t += 1;
                }
                cur += run_len;
            }

            if l_sum > 0.0 {
                scale_f32_slice(out_rot, 1.0 / l_sum, isa);
                fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
                out_head.copy_from_slice(&out_rot[..self.head_dim]);
            } else {
                out_head.fill(0.0);
            }
            return Ok(());
        }

        while cur < end {
            let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
            let KvPageData::Bytes { k, v } = &page.data else {
                unreachable!("typed page storage matches precision");
            };
            let head_stride = page.k_head_stride;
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
            fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
            out_head.copy_from_slice(&out_rot[..self.head_dim]);
        } else {
            out_head.fill(0.0);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn flash_attention_rotated_q4k2v(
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
            self.flash_attention_rotated_q4k2v_with_bufs(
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
            self.flash_attention_rotated_q4k2v_with_bufs(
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
            self.flash_attention_rotated_q4k2v_with_bufs(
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
    fn flash_attention_rotated_q4k2v_with_bufs(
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
        q_rot[self.head_dim..].fill(0.0);
        out_rot.fill(0.0);
        fwht_normalized_inplace_simd(q_rot, self.rot_block_size, isa)?;

        let mut m_max = f32::NEG_INFINITY;
        let mut l_sum = 0.0f32;
        let mut cur = valid_range.start;
        let end = valid_range.end;

        #[cfg(target_arch = "aarch64")]
        let use_neon_sdot = matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && q_rot.len() <= STACK_HEAD_SCRATCH_CAP
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod");

        #[cfg(target_arch = "aarch64")]
        if use_neon_sdot {
            let q_quant = QueryQ15Block32::from_f32_slice(q_rot);
            let n_v_blocks = q_rot.len() / QK_Q2_0;

            while cur < end {
                let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                let KvPageData::Bytes { k, v } = &page.data else {
                    unreachable!("typed page storage matches precision");
                };
                let k_head_stride = page.k_head_stride;
                let v_head_stride = page.v_head_stride;
                let k_tok_stride = page.n_kv_heads * k_head_stride;
                let v_tok_stride = page.n_kv_heads * v_head_stride;
                let mut k_off = (tok_in_page * page.n_kv_heads + kv_head) * k_head_stride;
                let mut v_off = (tok_in_page * page.n_kv_heads + kv_head) * v_head_stride;
                let k_base = k.as_ptr();
                let v_base = v.as_ptr();

                let mut t = 0usize;
                while t + 4 <= run_len {
                    // SAFETY: bounds verified by `locate_page_run` and `t + 4 <= run_len`.
                    let dots = unsafe {
                        if t + 8 <= run_len {
                            let pf_k = k_off + 4 * k_tok_stride;
                            prefetch_l1(k_base.add(pf_k));
                            prefetch_l1(k_base.add(pf_k + k_tok_stride));
                            prefetch_l1(k_base.add(pf_k + 2 * k_tok_stride));
                            prefetch_l1(k_base.add(pf_k + 3 * k_tok_stride));
                        }
                        let k_ptrs = [
                            k_base.add(k_off),
                            k_base.add(k_off + k_tok_stride),
                            k_base.add(k_off + 2 * k_tok_stride),
                            k_base.add(k_off + 3 * k_tok_stride),
                        ];
                        dot4_q4_0_q15_neon_dotprod(k_ptrs, &q_quant)
                    };

                    let s = [
                        apply_logit_softcap(dots[0] * scale, softcap),
                        apply_logit_softcap(dots[1] * scale, softcap),
                        apply_logit_softcap(dots[2] * scale, softcap),
                        apply_logit_softcap(dots[3] * scale, softcap),
                    ];
                    if let Some((alpha, w)) = online_softmax_step4(s, &mut m_max, &mut l_sum) {
                        // SAFETY: `v_off + 3 * v_tok_stride + v_head_stride <= v.len()` and
                        // `out_rot.len() == n_v_blocks * QK_Q2_0`.
                        unsafe {
                            if t + 8 <= run_len {
                                let pf_v = v_off + 4 * v_tok_stride;
                                prefetch_l1(v_base.add(pf_v));
                                prefetch_l1(v_base.add(pf_v + v_tok_stride));
                                prefetch_l1(v_base.add(pf_v + 2 * v_tok_stride));
                                prefetch_l1(v_base.add(pf_v + 3 * v_tok_stride));
                            }
                            let v_ptrs = [
                                v_base.add(v_off),
                                v_base.add(v_off + v_tok_stride),
                                v_base.add(v_off + 2 * v_tok_stride),
                                v_base.add(v_off + 3 * v_tok_stride),
                            ];
                            axpy4_q2_0_lloyd_f32_neon(v_ptrs, alpha, w, out_rot, n_v_blocks);
                        }
                    }

                    k_off += 4 * k_tok_stride;
                    v_off += 4 * v_tok_stride;
                    t += 4;
                }

                while t < run_len {
                    // SAFETY: `t < run_len` implies `k_off + k_head_stride <= k.len()`.
                    let dot = unsafe { dot1_q4_0_q15_neon_dotprod(k_base.add(k_off), &q_quant) };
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
                        axpy_q2_0_lloyd_f32(&v[v_off..v_off + v_head_stride], 1.0, out_rot, isa)?;
                    } else if s.is_finite() || m_max.is_finite() {
                        let w = (s - m_max).exp();
                        if w > 0.0 {
                            l_sum += w;
                            axpy_q2_0_lloyd_f32(&v[v_off..v_off + v_head_stride], w, out_rot, isa)?;
                        }
                    }
                    k_off += k_tok_stride;
                    v_off += v_tok_stride;
                    t += 1;
                }
                cur += run_len;
            }

            if l_sum > 0.0 {
                scale_f32_slice(out_rot, 1.0 / l_sum, isa);
                fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
                out_head.copy_from_slice(&out_rot[..self.head_dim]);
            } else {
                out_head.fill(0.0);
            }
            return Ok(());
        }

        #[cfg(target_arch = "x86_64")]
        let use_x86_avx512 = isa == CpuIsa::X86Avx512Vnni
            && q_rot.len() <= STACK_HEAD_SCRATCH_CAP
            && crate::engine::quant_kernels::host_has_avx512_vnni();
        #[cfg(target_arch = "x86_64")]
        let use_x86_avx2 = !use_x86_avx512
            && matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && q_rot.len() <= STACK_HEAD_SCRATCH_CAP
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma");

        #[cfg(target_arch = "x86_64")]
        if use_x86_avx512 || use_x86_avx2 {
            let q_quant = QueryQ15Block32::from_f32_slice(q_rot);
            let n_v_blocks = q_rot.len() / QK_Q2_0;

            while cur < end {
                let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                let KvPageData::Bytes { k, v } = &page.data else {
                    unreachable!("typed page storage matches precision");
                };
                let k_head_stride = page.k_head_stride;
                let v_head_stride = page.v_head_stride;
                let k_tok_stride = page.n_kv_heads * k_head_stride;
                let v_tok_stride = page.n_kv_heads * v_head_stride;
                let mut k_off = (tok_in_page * page.n_kv_heads + kv_head) * k_head_stride;
                let mut v_off = (tok_in_page * page.n_kv_heads + kv_head) * v_head_stride;
                let k_base = k.as_ptr();
                let v_base = v.as_ptr();

                let mut t = 0usize;
                while t + 4 <= run_len {
                    let dots = unsafe {
                        if t + 8 <= run_len {
                            let pf_k = k_off + 4 * k_tok_stride;
                            prefetch_l1(k_base.add(pf_k));
                            prefetch_l1(k_base.add(pf_k + k_tok_stride));
                            prefetch_l1(k_base.add(pf_k + 2 * k_tok_stride));
                            prefetch_l1(k_base.add(pf_k + 3 * k_tok_stride));
                        }
                        let k_ptrs = [
                            k_base.add(k_off),
                            k_base.add(k_off + k_tok_stride),
                            k_base.add(k_off + 2 * k_tok_stride),
                            k_base.add(k_off + 3 * k_tok_stride),
                        ];
                        if use_x86_avx512 {
                            dot4_q4_0_q15_avx512(k_ptrs, &q_quant)
                        } else {
                            dot4_q4_0_q15_avx2(k_ptrs, &q_quant)
                        }
                    };

                    let s = [
                        apply_logit_softcap(dots[0] * scale, softcap),
                        apply_logit_softcap(dots[1] * scale, softcap),
                        apply_logit_softcap(dots[2] * scale, softcap),
                        apply_logit_softcap(dots[3] * scale, softcap),
                    ];
                    if let Some((alpha, w)) = online_softmax_step4(s, &mut m_max, &mut l_sum) {
                        unsafe {
                            if t + 8 <= run_len {
                                let pf_v = v_off + 4 * v_tok_stride;
                                prefetch_l1(v_base.add(pf_v));
                                prefetch_l1(v_base.add(pf_v + v_tok_stride));
                                prefetch_l1(v_base.add(pf_v + 2 * v_tok_stride));
                                prefetch_l1(v_base.add(pf_v + 3 * v_tok_stride));
                            }
                            let v_ptrs = [
                                v_base.add(v_off),
                                v_base.add(v_off + v_tok_stride),
                                v_base.add(v_off + 2 * v_tok_stride),
                                v_base.add(v_off + 3 * v_tok_stride),
                            ];
                            if use_x86_avx512 {
                                axpy4_q2_0_lloyd_f32_avx512(v_ptrs, alpha, w, out_rot, n_v_blocks);
                            } else {
                                axpy4_q2_0_lloyd_f32_avx2(v_ptrs, alpha, w, out_rot, n_v_blocks);
                            }
                        }
                    }

                    k_off += 4 * k_tok_stride;
                    v_off += 4 * v_tok_stride;
                    t += 4;
                }

                while t < run_len {
                    let dot = unsafe {
                        if use_x86_avx512 {
                            dot1_q4_0_q15_avx512(k_base.add(k_off), &q_quant)
                        } else {
                            dot1_q4_0_q15_avx2(k_base.add(k_off), &q_quant)
                        }
                    };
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
                        axpy_q2_0_lloyd_f32(&v[v_off..v_off + v_head_stride], 1.0, out_rot, isa)?;
                    } else if s.is_finite() || m_max.is_finite() {
                        let w = (s - m_max).exp();
                        if w > 0.0 {
                            l_sum += w;
                            axpy_q2_0_lloyd_f32(&v[v_off..v_off + v_head_stride], w, out_rot, isa)?;
                        }
                    }
                    k_off += k_tok_stride;
                    v_off += v_tok_stride;
                    t += 1;
                }
                cur += run_len;
            }

            if l_sum > 0.0 {
                scale_f32_slice(out_rot, 1.0 / l_sum, isa);
                fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
                out_head.copy_from_slice(&out_rot[..self.head_dim]);
            } else {
                out_head.fill(0.0);
            }
            return Ok(());
        }

        while cur < end {
            let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
            let KvPageData::Bytes { k, v } = &page.data else {
                unreachable!("typed page storage matches precision");
            };
            let k_head_stride = page.k_head_stride;
            let v_head_stride = page.v_head_stride;
            let k_tok_stride = page.n_kv_heads * k_head_stride;
            let v_tok_stride = page.n_kv_heads * v_head_stride;
            let mut k_off = (tok_in_page * page.n_kv_heads + kv_head) * k_head_stride;
            let mut v_off = (tok_in_page * page.n_kv_heads + kv_head) * v_head_stride;

            for _ in 0..run_len {
                let dot = vec_dot_q4_0_f32(&k[k_off..k_off + k_head_stride], q_rot, isa)?;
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
                    axpy_q2_0_lloyd_f32(&v[v_off..v_off + v_head_stride], 1.0, out_rot, isa)?;
                } else if s.is_finite() || m_max.is_finite() {
                    let w = (s - m_max).exp();
                    if w > 0.0 {
                        l_sum += w;
                        axpy_q2_0_lloyd_f32(&v[v_off..v_off + v_head_stride], w, out_rot, isa)?;
                    }
                }
                k_off += k_tok_stride;
                v_off += v_tok_stride;
            }
            cur += run_len;
        }

        if l_sum > 0.0 {
            scale_f32_slice(out_rot, 1.0 / l_sum, isa);
            fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
            out_head.copy_from_slice(&out_rot[..self.head_dim]);
        } else {
            out_head.fill(0.0);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn flash_attention_rotated_q2_0(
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
            self.flash_attention_rotated_q2_0_with_bufs(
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
            self.flash_attention_rotated_q2_0_with_bufs(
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
            self.flash_attention_rotated_q2_0_with_bufs(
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

    /// `O(1)`-FWHT streaming FlashAttention-2 directly in rotated 2-bit
    /// Gaussian Lloyd-Max space: 1 forward FWHT on `Q`, online-softmax
    /// attention over packed 2-bit `K/V` blocks (with ARM64 NEON `sdot` Q·K
    /// and `vqtbl1q_u8` LUT V-AXPY), and 1 inverse FWHT on normalized output.
    #[allow(clippy::too_many_arguments)]
    fn flash_attention_rotated_q2_0_with_bufs(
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
        q_rot[self.head_dim..].fill(0.0);
        out_rot.fill(0.0);
        fwht_normalized_inplace_simd(q_rot, self.rot_block_size, isa)?;

        let mut m_max = f32::NEG_INFINITY;
        let mut l_sum = 0.0f32;
        let mut cur = valid_range.start;
        let end = valid_range.end;

        #[cfg(target_arch = "aarch64")]
        let use_neon_sdot = matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && q_rot.len() <= STACK_HEAD_SCRATCH_CAP
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod");

        #[cfg(target_arch = "aarch64")]
        if use_neon_sdot {
            let q_quant = QueryQ15Block64::from_f32_slice(q_rot);
            let n_blocks = q_quant.n_blocks;

            while cur < end {
                let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                let KvPageData::Bytes { k, v } = &page.data else {
                    unreachable!("typed page storage matches precision");
                };
                let head_stride = page.k_head_stride;
                let tok_stride = page.n_kv_heads * head_stride;
                let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;
                let k_base = k.as_ptr();
                let v_base = v.as_ptr();

                let mut t = 0usize;
                while t + 4 <= run_len {
                    // SAFETY: bounds verified by `locate_page_run` and `t + 4 <= run_len`.
                    let dots = unsafe {
                        if t + 8 <= run_len {
                            let pf = off + 4 * tok_stride;
                            prefetch_l1(k_base.add(pf));
                            prefetch_l1(k_base.add(pf + tok_stride));
                            prefetch_l1(k_base.add(pf + 2 * tok_stride));
                            prefetch_l1(k_base.add(pf + 3 * tok_stride));
                        }
                        let k_ptrs = [
                            k_base.add(off),
                            k_base.add(off + tok_stride),
                            k_base.add(off + 2 * tok_stride),
                            k_base.add(off + 3 * tok_stride),
                        ];
                        dot4_q2_0_lloyd_q15_neon_dotprod(k_ptrs, &q_quant)
                    };

                    let s = [
                        apply_logit_softcap(dots[0] * scale, softcap),
                        apply_logit_softcap(dots[1] * scale, softcap),
                        apply_logit_softcap(dots[2] * scale, softcap),
                        apply_logit_softcap(dots[3] * scale, softcap),
                    ];
                    if let Some((alpha, w)) = online_softmax_step4(s, &mut m_max, &mut l_sum) {
                        // SAFETY: `off + 3 * tok_stride + head_stride <= v.len()` and
                        // `out_rot.len() == n_blocks * QK_Q2_0`.
                        unsafe {
                            if t + 8 <= run_len {
                                let pf = off + 4 * tok_stride;
                                prefetch_l1(v_base.add(pf));
                                prefetch_l1(v_base.add(pf + tok_stride));
                                prefetch_l1(v_base.add(pf + 2 * tok_stride));
                                prefetch_l1(v_base.add(pf + 3 * tok_stride));
                            }
                            let v_ptrs = [
                                v_base.add(off),
                                v_base.add(off + tok_stride),
                                v_base.add(off + 2 * tok_stride),
                                v_base.add(off + 3 * tok_stride),
                            ];
                            axpy4_q2_0_lloyd_f32_neon(v_ptrs, alpha, w, out_rot, n_blocks);
                        }
                    }

                    off += 4 * tok_stride;
                    t += 4;
                }

                while t < run_len {
                    // SAFETY: `t < run_len` implies `off + head_stride <= k.len()`.
                    let dot =
                        unsafe { dot1_q2_0_lloyd_q15_neon_dotprod(k_base.add(off), &q_quant) };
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
                        axpy_q2_0_lloyd_f32(&v[off..off + head_stride], 1.0, out_rot, isa)?;
                    } else if s.is_finite() || m_max.is_finite() {
                        let w = (s - m_max).exp();
                        if w > 0.0 {
                            l_sum += w;
                            axpy_q2_0_lloyd_f32(&v[off..off + head_stride], w, out_rot, isa)?;
                        }
                    }
                    off += tok_stride;
                    t += 1;
                }
                cur += run_len;
            }

            if l_sum > 0.0 {
                scale_f32_slice(out_rot, 1.0 / l_sum, isa);
                fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
                out_head.copy_from_slice(&out_rot[..self.head_dim]);
            } else {
                out_head.fill(0.0);
            }
            return Ok(());
        }

        #[cfg(target_arch = "x86_64")]
        let use_x86_avx512 = isa == CpuIsa::X86Avx512Vnni
            && q_rot.len() <= STACK_HEAD_SCRATCH_CAP
            && crate::engine::quant_kernels::host_has_avx512_vnni();
        #[cfg(target_arch = "x86_64")]
        let use_x86_avx2 = !use_x86_avx512
            && matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && q_rot.len() <= STACK_HEAD_SCRATCH_CAP
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma");

        #[cfg(target_arch = "x86_64")]
        if use_x86_avx512 || use_x86_avx2 {
            let q_quant = QueryQ15Block64::from_f32_slice(q_rot);
            let n_blocks = q_quant.n_blocks;

            while cur < end {
                let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                let KvPageData::Bytes { k, v } = &page.data else {
                    unreachable!("typed page storage matches precision");
                };
                let head_stride = page.k_head_stride;
                let tok_stride = page.n_kv_heads * head_stride;
                let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;
                let k_base = k.as_ptr();
                let v_base = v.as_ptr();

                let mut t = 0usize;
                while t + 4 <= run_len {
                    let dots = unsafe {
                        if t + 8 <= run_len {
                            let pf = off + 4 * tok_stride;
                            prefetch_l1(k_base.add(pf));
                            prefetch_l1(k_base.add(pf + tok_stride));
                            prefetch_l1(k_base.add(pf + 2 * tok_stride));
                            prefetch_l1(k_base.add(pf + 3 * tok_stride));
                        }
                        let k_ptrs = [
                            k_base.add(off),
                            k_base.add(off + tok_stride),
                            k_base.add(off + 2 * tok_stride),
                            k_base.add(off + 3 * tok_stride),
                        ];
                        if use_x86_avx512 {
                            dot4_q2_0_lloyd_q15_avx512(k_ptrs, &q_quant)
                        } else {
                            dot4_q2_0_lloyd_q15_avx2(k_ptrs, &q_quant)
                        }
                    };

                    let s = [
                        apply_logit_softcap(dots[0] * scale, softcap),
                        apply_logit_softcap(dots[1] * scale, softcap),
                        apply_logit_softcap(dots[2] * scale, softcap),
                        apply_logit_softcap(dots[3] * scale, softcap),
                    ];
                    if let Some((alpha, w)) = online_softmax_step4(s, &mut m_max, &mut l_sum) {
                        unsafe {
                            if t + 8 <= run_len {
                                let pf = off + 4 * tok_stride;
                                prefetch_l1(v_base.add(pf));
                                prefetch_l1(v_base.add(pf + tok_stride));
                                prefetch_l1(v_base.add(pf + 2 * tok_stride));
                                prefetch_l1(v_base.add(pf + 3 * tok_stride));
                            }
                            let v_ptrs = [
                                v_base.add(off),
                                v_base.add(off + tok_stride),
                                v_base.add(off + 2 * tok_stride),
                                v_base.add(off + 3 * tok_stride),
                            ];
                            if use_x86_avx512 {
                                axpy4_q2_0_lloyd_f32_avx512(v_ptrs, alpha, w, out_rot, n_blocks);
                            } else {
                                axpy4_q2_0_lloyd_f32_avx2(v_ptrs, alpha, w, out_rot, n_blocks);
                            }
                        }
                    }

                    off += 4 * tok_stride;
                    t += 4;
                }

                while t < run_len {
                    let dot = unsafe {
                        if use_x86_avx512 {
                            dot1_q2_0_lloyd_q15_avx512(k_base.add(off), &q_quant)
                        } else {
                            dot1_q2_0_lloyd_q15_avx2(k_base.add(off), &q_quant)
                        }
                    };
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
                        axpy_q2_0_lloyd_f32(&v[off..off + head_stride], 1.0, out_rot, isa)?;
                    } else if s.is_finite() || m_max.is_finite() {
                        let w = (s - m_max).exp();
                        if w > 0.0 {
                            l_sum += w;
                            axpy_q2_0_lloyd_f32(&v[off..off + head_stride], w, out_rot, isa)?;
                        }
                    }
                    off += tok_stride;
                    t += 1;
                }
                cur += run_len;
            }

            if l_sum > 0.0 {
                scale_f32_slice(out_rot, 1.0 / l_sum, isa);
                fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
                out_head.copy_from_slice(&out_rot[..self.head_dim]);
            } else {
                out_head.fill(0.0);
            }
            return Ok(());
        }

        while cur < end {
            let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
            let KvPageData::Bytes { k, v } = &page.data else {
                unreachable!("typed page storage matches precision");
            };
            let head_stride = page.k_head_stride;
            let tok_stride = page.n_kv_heads * head_stride;
            let mut off = (tok_in_page * page.n_kv_heads + kv_head) * head_stride;

            for _ in 0..run_len {
                let dot = vec_dot_q2_0_lloyd_f32(&k[off..off + head_stride], q_rot, isa)?;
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
                    axpy_q2_0_lloyd_f32(&v[off..off + head_stride], 1.0, out_rot, isa)?;
                } else if s.is_finite() || m_max.is_finite() {
                    let w = (s - m_max).exp();
                    if w > 0.0 {
                        l_sum += w;
                        axpy_q2_0_lloyd_f32(&v[off..off + head_stride], w, out_rot, isa)?;
                    }
                }
                off += tok_stride;
            }
            cur += run_len;
        }

        if l_sum > 0.0 {
            scale_f32_slice(out_rot, 1.0 / l_sum, isa);
            fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
            out_head.copy_from_slice(&out_rot[..self.head_dim]);
        } else {
            out_head.fill(0.0);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn flash_attention_turboquant_k3v2(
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
            let mut q1_stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
            let mut q2_stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
            let mut o_stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
            self.flash_attention_turboquant_k3v2_with_bufs(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                &mut q1_stack[..padded],
                &mut q2_stack[..padded],
                &mut o_stack[..padded],
                isa,
            )
        } else if scratch.len() >= 3 * padded {
            let (q1_rot, rest) = scratch.split_at_mut(padded);
            let (q2_rot, rest) = rest.split_at_mut(padded);
            let out_rot = &mut rest[..padded];
            self.flash_attention_turboquant_k3v2_with_bufs(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                q1_rot,
                q2_rot,
                out_rot,
                isa,
            )
        } else {
            let mut heap = vec![0.0f32; 3 * padded];
            let (q1_rot, rest) = heap.split_at_mut(padded);
            let (q2_rot, out_rot) = rest.split_at_mut(padded);
            self.flash_attention_turboquant_k3v2_with_bufs(
                valid_range,
                kv_head,
                q_head,
                scale,
                softcap,
                out_head,
                q1_rot,
                q2_rot,
                out_rot,
                isa,
            )
        }
    }

    /// `O(1)`-FWHT streaming FlashAttention-2 in TurboQuant+QJL space:
    /// computes `q_1 = H D_1 q` and `q_2 = H_64 D_2 q_1` **once** before the
    /// token loop, scores Keys with unbiased 2-bit Gaussian Lloyd-Max + 1-bit
    /// QJL residual projection (4-token-tiled ARM64 NEON `sdot`), accumulates
    /// 2-bit Values in `R_1` space via NEON `vqtbl1q_u8`, and inverts
    /// `R_1^{-1} = D_1 H` once at the end.
    #[allow(clippy::too_many_arguments)]
    fn flash_attention_turboquant_k3v2_with_bufs(
        &self,
        valid_range: Range<usize>,
        kv_head: usize,
        q_head: &[f32],
        scale: f32,
        softcap: Option<f32>,
        out_head: &mut [f32],
        q1_rot: &mut [f32],
        q2_rot: &mut [f32],
        out_rot: &mut [f32],
        isa: CpuIsa,
    ) -> Result<()> {
        // Rotate padded query ONCE before the sequence loop (O(1) FWHT).
        q1_rot[..self.head_dim].copy_from_slice(q_head);
        q1_rot[self.head_dim..].fill(0.0);
        out_rot.fill(0.0);
        apply_turboquant_rademacher_d1_inplace(q1_rot);
        fwht_normalized_inplace_simd(q1_rot, self.rot_block_size, isa)?;

        q2_rot.copy_from_slice(q1_rot);
        apply_turboquant_rademacher_d2_tiled_inplace(q2_rot);
        fwht_normalized_inplace_simd(q2_rot, QK_Q2_0, isa)?;

        let mut m_max = f32::NEG_INFINITY;
        let mut l_sum = 0.0f32;
        let mut cur = valid_range.start;
        let end = valid_range.end;

        #[cfg(target_arch = "aarch64")]
        let use_neon_sdot = matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && q1_rot.len() <= STACK_HEAD_SCRATCH_CAP
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod");

        #[cfg(target_arch = "aarch64")]
        if use_neon_sdot {
            let q1_quant = QueryQ15Block64::from_f32_slice(q1_rot);
            let q2_quant = QueryQ15Block64::from_f32_slice(q2_rot);
            let n_blocks = q1_quant.n_blocks;

            while cur < end {
                let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
                let KvPageData::Bytes { k, v } = &page.data else {
                    unreachable!("typed page storage matches precision");
                };
                let k_head_stride = page.k_head_stride;
                let v_head_stride = page.v_head_stride;
                let k_tok_stride = page.n_kv_heads * k_head_stride;
                let v_tok_stride = page.n_kv_heads * v_head_stride;
                let mut k_off = (tok_in_page * page.n_kv_heads + kv_head) * k_head_stride;
                let mut v_off = (tok_in_page * page.n_kv_heads + kv_head) * v_head_stride;
                let k_base = k.as_ptr();
                let v_base = v.as_ptr();

                let mut t = 0usize;
                while t + 4 <= run_len {
                    // SAFETY: bounds verified by `locate_page_run` and `t + 4 <= run_len`.
                    let dots = unsafe {
                        if t + 8 <= run_len {
                            let pf = k_off + 4 * k_tok_stride;
                            prefetch_l1(k_base.add(pf));
                            prefetch_l1(k_base.add(pf + k_tok_stride));
                            prefetch_l1(k_base.add(pf + 2 * k_tok_stride));
                            prefetch_l1(k_base.add(pf + 3 * k_tok_stride));
                        }
                        let k_ptrs = [
                            k_base.add(k_off),
                            k_base.add(k_off + k_tok_stride),
                            k_base.add(k_off + 2 * k_tok_stride),
                            k_base.add(k_off + 3 * k_tok_stride),
                        ];
                        dot4_turboquant_k3_q15_neon_dotprod(k_ptrs, &q1_quant, &q2_quant)
                    };

                    let s = [
                        apply_logit_softcap(dots[0] * scale, softcap),
                        apply_logit_softcap(dots[1] * scale, softcap),
                        apply_logit_softcap(dots[2] * scale, softcap),
                        apply_logit_softcap(dots[3] * scale, softcap),
                    ];
                    if let Some((alpha, w)) = online_softmax_step4(s, &mut m_max, &mut l_sum) {
                        // SAFETY: `v_off + 3 * v_tok_stride + v_head_stride <= v.len()` and
                        // `out_rot.len() == n_blocks * QK_Q2_0`.
                        unsafe {
                            if t + 8 <= run_len {
                                let pf = v_off + 4 * v_tok_stride;
                                prefetch_l1(v_base.add(pf));
                                prefetch_l1(v_base.add(pf + v_tok_stride));
                                prefetch_l1(v_base.add(pf + 2 * v_tok_stride));
                                prefetch_l1(v_base.add(pf + 3 * v_tok_stride));
                            }
                            let v_ptrs = [
                                v_base.add(v_off),
                                v_base.add(v_off + v_tok_stride),
                                v_base.add(v_off + 2 * v_tok_stride),
                                v_base.add(v_off + 3 * v_tok_stride),
                            ];
                            axpy4_q2_0_lloyd_f32_neon(v_ptrs, alpha, w, out_rot, n_blocks);
                        }
                    }

                    k_off += 4 * k_tok_stride;
                    v_off += 4 * v_tok_stride;
                    t += 4;
                }

                while t < run_len {
                    // SAFETY: `t < run_len` implies `k_off + k_head_stride <= k.len()`.
                    let dot = unsafe {
                        dot1_turboquant_k3_q15_neon_dotprod(k_base.add(k_off), &q1_quant, &q2_quant)
                    };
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
                        axpy_q2_0_lloyd_f32(&v[v_off..v_off + v_head_stride], 1.0, out_rot, isa)?;
                    } else if s.is_finite() || m_max.is_finite() {
                        let w = (s - m_max).exp();
                        if w > 0.0 {
                            l_sum += w;
                            axpy_q2_0_lloyd_f32(&v[v_off..v_off + v_head_stride], w, out_rot, isa)?;
                        }
                    }
                    k_off += k_tok_stride;
                    v_off += v_tok_stride;
                    t += 1;
                }
                cur += run_len;
            }

            if l_sum > 0.0 {
                scale_f32_slice(out_rot, 1.0 / l_sum, isa);
                fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
                apply_turboquant_rademacher_d1_inplace(out_rot);
                out_head.copy_from_slice(&out_rot[..self.head_dim]);
            } else {
                out_head.fill(0.0);
            }
            return Ok(());
        }

        while cur < end {
            let (page, tok_in_page, run_len) = self.locate_page_run(cur, end)?;
            let KvPageData::Bytes { k, v } = &page.data else {
                unreachable!("typed page storage matches precision");
            };
            let k_head_stride = page.k_head_stride;
            let v_head_stride = page.v_head_stride;
            let k_tok_stride = page.n_kv_heads * k_head_stride;
            let v_tok_stride = page.n_kv_heads * v_head_stride;
            let mut k_off = (tok_in_page * page.n_kv_heads + kv_head) * k_head_stride;
            let mut v_off = (tok_in_page * page.n_kv_heads + kv_head) * v_head_stride;

            for _ in 0..run_len {
                let dot = vec_dot_turboquant_k3_f32(
                    &k[k_off..k_off + k_head_stride],
                    q1_rot,
                    q2_rot,
                    isa,
                )?;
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
                    axpy_q2_0_lloyd_f32(&v[v_off..v_off + v_head_stride], 1.0, out_rot, isa)?;
                } else if s.is_finite() || m_max.is_finite() {
                    let w = (s - m_max).exp();
                    if w > 0.0 {
                        l_sum += w;
                        axpy_q2_0_lloyd_f32(&v[v_off..v_off + v_head_stride], w, out_rot, isa)?;
                    }
                }
                k_off += k_tok_stride;
                v_off += v_tok_stride;
            }
            cur += run_len;
        }

        if l_sum > 0.0 {
            scale_f32_slice(out_rot, 1.0 / l_sum, isa);
            fwht_normalized_inplace_simd(out_rot, self.rot_block_size, isa)?;
            apply_turboquant_rademacher_d1_inplace(out_rot);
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

    /// Cryptographically zeroize all resident KV pages, release their backing
    /// heap allocations, zeroize sequence counters, and zeroize
    /// `large_encode_scratch` in-place (preserving `large_encode_scratch.len()`
    /// so rotated KV encoding remains valid if this layer is reused).
    pub fn zeroize_and_clear(&mut self) {
        for page in &mut self.pages {
            page.zeroize_and_clear();
        }
        self.pages.clear();
        self.pages.shrink_to_fit();
        self.tokens_written.zeroize();
        self.evicted_before.zeroize();
        self.large_encode_scratch.as_mut_slice().zeroize();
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

    fn locate_head(
        &self,
        pos: usize,
        kv_head: usize,
        is_key: bool,
    ) -> Result<(&KvPage, Range<usize>)> {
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
        let range = if is_key {
            page.k_head_range(tok_in_page, kv_head)
        } else {
            page.v_head_range(tok_in_page, kv_head)
        };
        Ok((page, range))
    }

    fn read_head(&self, pos: usize, kv_head: usize, is_key: bool, dst: &mut [f32]) -> Result<()> {
        ensure!(
            dst.len() == self.head_dim,
            "dst length {} does not match head_dim {}",
            dst.len(),
            self.head_dim
        );
        let (page, range) = self.locate_head(pos, kv_head, is_key)?;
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
                    KvPrecision::GsqQ4_0 => {
                        if self.head_dim == self.padded_head_dim {
                            decode_gsq_q4_0_padded(src, self.rot_block_size, dst)
                        } else if self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP {
                            let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                            let buf = &mut stack[..self.padded_head_dim];
                            decode_gsq_q4_0_padded(src, self.rot_block_size, buf)?;
                            dst.copy_from_slice(&buf[..self.head_dim]);
                            Ok(())
                        } else {
                            let mut tmp = vec![0.0f32; self.padded_head_dim];
                            decode_gsq_q4_0_padded(src, self.rot_block_size, &mut tmp)?;
                            dst.copy_from_slice(&tmp[..self.head_dim]);
                            Ok(())
                        }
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
                    KvPrecision::RotatedQ4K2V => {
                        if self.head_dim == self.padded_head_dim {
                            if is_key {
                                decode_rotated_q4_0_padded(src, self.rot_block_size, dst)
                            } else {
                                decode_rotated_q2_0_padded(src, self.rot_block_size, dst)
                            }
                        } else if self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP {
                            let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                            let buf = &mut stack[..self.padded_head_dim];
                            if is_key {
                                decode_rotated_q4_0_padded(src, self.rot_block_size, buf)?;
                            } else {
                                decode_rotated_q2_0_padded(src, self.rot_block_size, buf)?;
                            }
                            dst.copy_from_slice(&buf[..self.head_dim]);
                            Ok(())
                        } else {
                            let mut tmp = vec![0.0f32; self.padded_head_dim];
                            if is_key {
                                decode_rotated_q4_0_padded(src, self.rot_block_size, &mut tmp)?;
                            } else {
                                decode_rotated_q2_0_padded(src, self.rot_block_size, &mut tmp)?;
                            }
                            dst.copy_from_slice(&tmp[..self.head_dim]);
                            Ok(())
                        }
                    }
                    KvPrecision::TurboQuantK3V2 => {
                        if self.head_dim == self.padded_head_dim {
                            if is_key {
                                decode_turboquant_k3_padded(src, self.rot_block_size, dst)
                            } else {
                                decode_turboquant_v2_padded(src, self.rot_block_size, dst)
                            }
                        } else if self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP {
                            let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                            let buf = &mut stack[..self.padded_head_dim];
                            if is_key {
                                decode_turboquant_k3_padded(src, self.rot_block_size, buf)?;
                            } else {
                                decode_turboquant_v2_padded(src, self.rot_block_size, buf)?;
                            }
                            dst.copy_from_slice(&buf[..self.head_dim]);
                            Ok(())
                        } else {
                            let mut tmp = vec![0.0f32; self.padded_head_dim];
                            if is_key {
                                decode_turboquant_k3_padded(src, self.rot_block_size, &mut tmp)?;
                            } else {
                                decode_turboquant_v2_padded(src, self.rot_block_size, &mut tmp)?;
                            }
                            dst.copy_from_slice(&tmp[..self.head_dim]);
                            Ok(())
                        }
                    }
                    KvPrecision::RotatedQ2_0 => {
                        if self.head_dim == self.padded_head_dim {
                            decode_rotated_q2_0_padded(src, self.rot_block_size, dst)
                        } else if self.padded_head_dim <= STACK_HEAD_SCRATCH_CAP {
                            let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
                            let buf = &mut stack[..self.padded_head_dim];
                            decode_rotated_q2_0_padded(src, self.rot_block_size, buf)?;
                            dst.copy_from_slice(&buf[..self.head_dim]);
                            Ok(())
                        } else {
                            let mut tmp = vec![0.0f32; self.padded_head_dim];
                            decode_rotated_q2_0_padded(src, self.rot_block_size, &mut tmp)?;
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
                    .saturating_mul(self.n_kv_heads)
                    .saturating_mul(self.precision.bytes_per_kv_head_pair(self.head_dim))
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

/// Probability-mass logit cutoff for exact f32-lossless online-softmax V-cache
/// skipping: `exp(-16.6) = 6.18e-8 < 0.52 * f32::EPSILON`, so whenever
/// `l_sum >= 1.0` any token with `s - m_max < PROB_SKIP_LOGIT_DELTA` contributes
/// strictly zero bits of mantissa precision to the normalized `f32` output while
/// allowing 90–99%+ of long-context V-cache DRAM loads and `expf()` calls to be
/// skipped cleanly.
const PROB_SKIP_LOGIT_DELTA: f32 = -16.6;

/// Fast, branchless `exp(x)` for non-positive softmax deltas `x <= 0.0` using
/// Cody-Waite range reduction (`x = k * ln(2) + r`, `|r| <= ln(2)/2`) and a
/// degree-6 minimax polynomial (`max rel err < 1.2e-7`, < 1 ULP of `f32`).
#[inline(always)]
fn fast_exp_neg_f32(x: f32) -> f32 {
    if x.is_nan() || x <= -87.3365 {
        return 0.0;
    }
    if x >= 0.0 {
        return 1.0;
    }
    const LN2_HI: f32 = 0.693_145_75;
    const LN2_LO: f32 = 1.428_606_8e-6;
    let k_i = (x * std::f32::consts::LOG2_E - 0.5) as i32;
    let k_f = k_i as f32;
    let r = (x - k_f * LN2_HI) - k_f * LN2_LO;
    let poly = 1.0
        + r * (1.0
            + r * (0.5
                + r * (0.166_666_67
                    + r * (0.041_666_668 + r * (0.008_333_334 + r * 0.001_388_889)))));
    let pow2 = f32::from_bits(((k_i + 127) as u32) << 23);
    poly * pow2
}

/// Update online-softmax state `(m_max, l_sum)` for a 4-token tile of logits
/// `s`, returning `Some((alpha, [w0, w1, w2, w3]))` when the output accumulator
/// needs rescaling or non-zero value accumulation, or `None` when the tile can
/// be skipped cleanly without touching `V` memory.
#[inline]
fn online_softmax_step4(s: [f32; 4], m_max: &mut f32, l_sum: &mut f32) -> Option<(f32, [f32; 4])> {
    let mut m_tile = f32::NEG_INFINITY;
    for &si in &s {
        if si > m_tile {
            m_tile = si;
        }
    }
    if !m_tile.is_finite() && !m_max.is_finite() {
        return None;
    }
    // Probability-mass fast skip: when `m_tile <= *m_max` and every lane in this
    // 4-token tile has probability weight `< 6.2e-8` (< 0.52 * f32::EPSILON),
    // skip all 4 `exp()` evaluations and the entire 4-token V-cache DRAM load!
    if m_tile <= *m_max && *l_sum >= 1.0 && (m_tile - *m_max) < PROB_SKIP_LOGIT_DELTA {
        return None;
    }
    let m_new = if m_tile > *m_max { m_tile } else { *m_max };
    let alpha = if *l_sum == 0.0 {
        0.0
    } else if m_new > *m_max {
        fast_exp_neg_f32(*m_max - m_new)
    } else {
        1.0
    };
    let mut w = [0.0f32; 4];
    let mut w_sum = 0.0f32;
    for i in 0..4 {
        if s[i].is_finite() || m_new.is_finite() {
            let d = s[i] - m_new;
            if d >= PROB_SKIP_LOGIT_DELTA {
                let wi = fast_exp_neg_f32(d);
                w[i] = wi;
                w_sum += wi;
            }
        }
    }
    *l_sum = *l_sum * alpha + w_sum;
    *m_max = m_new;
    if alpha == 1.0 && w_sum == 0.0 {
        None
    } else {
        Some((alpha, w))
    }
}

// ============================================================================
// NEON-Accelerated Sylvester FWHT Butterfly
// ============================================================================

/// Apply normalized in-place Sylvester Fast Walsh-Hadamard Transform
/// (`H * x / sqrt(block_size)`) over every contiguous `block_size` chunk,
/// dispatching to ARM64 NEON, x86_64 AVX-512F, or x86_64 AVX2 register-fused
/// butterflies when `isa` supports them and falling back to scalar
/// [`fwht_normalized_inplace`] otherwise.
pub fn fwht_normalized_inplace_simd(
    data: &mut [f32],
    block_size: usize,
    isa: CpuIsa,
) -> Result<()> {
    if block_size < 2 || !block_size.is_power_of_two() {
        bail!("FWHT block_size must be a power of two >= 2, got {block_size}");
    }
    if !data.len().is_multiple_of(block_size) {
        bail!(
            "FWHT vector length {} is not divisible by block_size {block_size}",
            data.len()
        );
    }
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
        ) && block_size >= 16
            && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON detected above and `block_size >= 16` power-of-two dividing `data.len()`.
            unsafe { fwht_normalized_inplace_neon(data, block_size) };
            return Ok(());
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni
            && block_size >= 16
            && std::arch::is_x86_feature_detected!("avx512f")
            && std::arch::is_x86_feature_detected!("avx2")
        {
            // SAFETY: AVX-512F and AVX2 detected above and `block_size >= 16` power-of-two dividing `data.len()`.
            unsafe { fwht_normalized_inplace_avx512(data, block_size) };
            return Ok(());
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && block_size >= 8
            && std::arch::is_x86_feature_detected!("avx2")
        {
            // SAFETY: AVX2 detected above and `block_size >= 8` power-of-two dividing `data.len()`.
            unsafe { fwht_normalized_inplace_avx2(data, block_size) };
            return Ok(());
        }
    }
    let _ = isa;
    fwht_normalized_inplace(data, block_size)
}

#[inline]
fn fwht_normalized_inplace_auto(data: &mut [f32], block_size: usize) -> Result<()> {
    #[cfg(target_arch = "aarch64")]
    {
        if block_size >= 16
            && block_size.is_power_of_two()
            && data.len().is_multiple_of(block_size)
            && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON detected above and `block_size >= 16` power-of-two dividing `data.len()`.
            unsafe { fwht_normalized_inplace_neon(data, block_size) };
            return Ok(());
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if block_size.is_power_of_two() && data.len().is_multiple_of(block_size) {
            if block_size >= 16
                && std::arch::is_x86_feature_detected!("avx512f")
                && std::arch::is_x86_feature_detected!("avx2")
            {
                // SAFETY: AVX-512F and AVX2 detected above and `block_size` divides `data.len()`.
                unsafe { fwht_normalized_inplace_avx512(data, block_size) };
                return Ok(());
            }
            if block_size >= 8 && std::arch::is_x86_feature_detected!("avx2") {
                // SAFETY: AVX2 detected above and `block_size` divides `data.len()`.
                unsafe { fwht_normalized_inplace_avx2(data, block_size) };
                return Ok(());
            }
        }
    }
    fwht_normalized_inplace(data, block_size)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn fwht8_avx2(v: std::arch::x86_64::__m256) -> std::arch::x86_64::__m256 {
    use std::arch::x86_64::*;
    // Stage h = 1: [v0+v1, v0-v1, v2+v3, v2-v3, v4+v5, v4-v5, v6+v7, v6-v7]
    let shuf1 = _mm256_permute_ps(v, 0b10_11_00_01);
    let s1 = _mm256_blend_ps(
        _mm256_add_ps(v, shuf1),
        _mm256_sub_ps(shuf1, v),
        0b1010_1010,
    );
    // Stage h = 2
    let shuf2 = _mm256_permute_ps(s1, 0b01_00_11_10);
    let s2 = _mm256_blend_ps(
        _mm256_add_ps(s1, shuf2),
        _mm256_sub_ps(shuf2, s1),
        0b1100_1100,
    );
    // Stage h = 4 (cross 128-bit lanes)
    let shuf4 = _mm256_permute2f128_ps(s2, s2, 0x01);
    _mm256_blend_ps(
        _mm256_add_ps(s2, shuf4),
        _mm256_sub_ps(shuf4, s2),
        0b1111_0000,
    )
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn fwht64_in_regs_avx2(ptr: *mut f32, vscale: Option<std::arch::x86_64::__m256>) {
    use std::arch::x86_64::*;
    let mut v = [_mm256_setzero_ps(); 8];
    for (i, slot) in v.iter_mut().enumerate() {
        *slot = fwht8_avx2(_mm256_loadu_ps(ptr.add(i * 8)));
    }
    // Stage h = 8 (stride = 1 ymm vector)
    for g in (0..8).step_by(2) {
        let a = v[g];
        let b = v[g + 1];
        v[g] = _mm256_add_ps(a, b);
        v[g + 1] = _mm256_sub_ps(a, b);
    }
    // Stage h = 16 (stride = 2 ymm vectors)
    for g in (0..8).step_by(4) {
        for j in 0..2 {
            let a = v[g + j];
            let b = v[g + j + 2];
            v[g + j] = _mm256_add_ps(a, b);
            v[g + j + 2] = _mm256_sub_ps(a, b);
        }
    }
    // Stage h = 32 (stride = 4 ymm vectors) + optional fused scale
    match vscale {
        Some(sc) => {
            for j in 0..4 {
                let a = v[j];
                let b = v[j + 4];
                _mm256_storeu_ps(ptr.add(j * 8), _mm256_mul_ps(_mm256_add_ps(a, b), sc));
                _mm256_storeu_ps(ptr.add((j + 4) * 8), _mm256_mul_ps(_mm256_sub_ps(a, b), sc));
            }
        }
        None => {
            for j in 0..4 {
                let a = v[j];
                let b = v[j + 4];
                _mm256_storeu_ps(ptr.add(j * 8), _mm256_add_ps(a, b));
                _mm256_storeu_ps(ptr.add((j + 4) * 8), _mm256_sub_ps(a, b));
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn fwht_normalized_inplace_avx2(data: &mut [f32], block_size: usize) {
    use std::arch::x86_64::*;
    let scale = 1.0f32 / (block_size as f32).sqrt();
    let vscale = _mm256_set1_ps(scale);

    for chunk in data.chunks_exact_mut(block_size) {
        let ptr = chunk.as_mut_ptr();
        match block_size {
            64 => {
                fwht64_in_regs_avx2(ptr, Some(vscale));
            }
            128 => {
                fwht64_in_regs_avx2(ptr, None);
                fwht64_in_regs_avx2(ptr.add(64), None);
                let mut j = 0usize;
                while j < 64 {
                    let a = _mm256_loadu_ps(ptr.add(j));
                    let b = _mm256_loadu_ps(ptr.add(j + 64));
                    _mm256_storeu_ps(ptr.add(j), _mm256_mul_ps(_mm256_add_ps(a, b), vscale));
                    _mm256_storeu_ps(ptr.add(j + 64), _mm256_mul_ps(_mm256_sub_ps(a, b), vscale));
                    j += 8;
                }
            }
            256 => {
                fwht64_in_regs_avx2(ptr, None);
                fwht64_in_regs_avx2(ptr.add(64), None);
                fwht64_in_regs_avx2(ptr.add(128), None);
                fwht64_in_regs_avx2(ptr.add(192), None);
                for base in [0usize, 128usize] {
                    let mut j = 0usize;
                    while j < 64 {
                        let a = _mm256_loadu_ps(ptr.add(base + j));
                        let b = _mm256_loadu_ps(ptr.add(base + j + 64));
                        _mm256_storeu_ps(ptr.add(base + j), _mm256_add_ps(a, b));
                        _mm256_storeu_ps(ptr.add(base + j + 64), _mm256_sub_ps(a, b));
                        j += 8;
                    }
                }
                let mut j = 0usize;
                while j < 128 {
                    let a = _mm256_loadu_ps(ptr.add(j));
                    let b = _mm256_loadu_ps(ptr.add(j + 128));
                    _mm256_storeu_ps(ptr.add(j), _mm256_mul_ps(_mm256_add_ps(a, b), vscale));
                    _mm256_storeu_ps(ptr.add(j + 128), _mm256_mul_ps(_mm256_sub_ps(a, b), vscale));
                    j += 8;
                }
            }
            _ => {
                let mut base = 0usize;
                while base < block_size {
                    let r = fwht8_avx2(_mm256_loadu_ps(ptr.add(base)));
                    if block_size == 8 {
                        _mm256_storeu_ps(ptr.add(base), _mm256_mul_ps(r, vscale));
                    } else {
                        _mm256_storeu_ps(ptr.add(base), r);
                    }
                    base += 8;
                }
                let mut h = 8usize;
                while h < block_size {
                    let step = h * 2;
                    let is_last = step == block_size;
                    let mut b = 0usize;
                    while b < block_size {
                        let mut j = 0usize;
                        while j < h {
                            let u = _mm256_loadu_ps(ptr.add(b + j));
                            let w = _mm256_loadu_ps(ptr.add(b + j + h));
                            if is_last {
                                _mm256_storeu_ps(
                                    ptr.add(b + j),
                                    _mm256_mul_ps(_mm256_add_ps(u, w), vscale),
                                );
                                _mm256_storeu_ps(
                                    ptr.add(b + j + h),
                                    _mm256_mul_ps(_mm256_sub_ps(u, w), vscale),
                                );
                            } else {
                                _mm256_storeu_ps(ptr.add(b + j), _mm256_add_ps(u, w));
                                _mm256_storeu_ps(ptr.add(b + j + h), _mm256_sub_ps(u, w));
                            }
                            j += 8;
                        }
                        b += step;
                    }
                    h = step;
                }
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx2")]
unsafe fn fwht_normalized_inplace_avx512(data: &mut [f32], block_size: usize) {
    use std::arch::x86_64::*;
    // Fuse stages h = 1, 2, 4 via AVX2 8-wide butterflies, then run 512-bit zmm
    // stages for h >= 16 (and 256-bit stage for h = 8).
    let scale = 1.0f32 / (block_size as f32).sqrt();
    let zscale = _mm512_set1_ps(scale);

    for chunk in data.chunks_exact_mut(block_size) {
        let ptr = chunk.as_mut_ptr();
        let mut base = 0usize;
        while base < block_size {
            let a = fwht8_avx2(_mm256_loadu_ps(ptr.add(base)));
            let b = fwht8_avx2(_mm256_loadu_ps(ptr.add(base + 8)));
            let sum = _mm256_add_ps(a, b);
            let diff = _mm256_sub_ps(a, b);
            if block_size == 16 {
                let vsc = _mm256_set1_ps(scale);
                _mm256_storeu_ps(ptr.add(base), _mm256_mul_ps(sum, vsc));
                _mm256_storeu_ps(ptr.add(base + 8), _mm256_mul_ps(diff, vsc));
            } else {
                _mm256_storeu_ps(ptr.add(base), sum);
                _mm256_storeu_ps(ptr.add(base + 8), diff);
            }
            base += 16;
        }
        let mut h = 16usize;
        while h < block_size {
            let step = h * 2;
            let is_last = step == block_size;
            let mut b = 0usize;
            while b < block_size {
                let mut j = 0usize;
                while j < h {
                    let u = _mm512_loadu_ps(ptr.add(b + j));
                    let w = _mm512_loadu_ps(ptr.add(b + j + h));
                    if is_last {
                        _mm512_storeu_ps(
                            ptr.add(b + j),
                            _mm512_mul_ps(_mm512_add_ps(u, w), zscale),
                        );
                        _mm512_storeu_ps(
                            ptr.add(b + j + h),
                            _mm512_mul_ps(_mm512_sub_ps(u, w), zscale),
                        );
                    } else {
                        _mm512_storeu_ps(ptr.add(b + j), _mm512_add_ps(u, w));
                        _mm512_storeu_ps(ptr.add(b + j + h), _mm512_sub_ps(u, w));
                    }
                    j += 16;
                }
                b += step;
            }
            h = step;
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn fwht8_pair_neon(
    v0: std::arch::aarch64::float32x4_t,
    v1: std::arch::aarch64::float32x4_t,
) -> (
    std::arch::aarch64::float32x4_t,
    std::arch::aarch64::float32x4_t,
) {
    use std::arch::aarch64::*;
    // Stage h = 1
    let even = vuzp1q_f32(v0, v1);
    let odd = vuzp2q_f32(v0, v1);
    let s = vaddq_f32(even, odd);
    let d = vsubq_f32(even, odd);
    // Stage h = 2
    let t0 = vzip1q_f32(s, d);
    let t1 = vzip2q_f32(s, d);
    let lo0 = vget_low_f32(t0);
    let hi0 = vget_high_f32(t0);
    let lo1 = vget_low_f32(t1);
    let hi1 = vget_high_f32(t1);
    let a0 = vcombine_f32(vadd_f32(lo0, hi0), vsub_f32(lo0, hi0));
    let a1 = vcombine_f32(vadd_f32(lo1, hi1), vsub_f32(lo1, hi1));
    // Stage h = 4
    (vaddq_f32(a0, a1), vsubq_f32(a0, a1))
}

/// Complete 64-element unnormalized Sylvester FWHT in 16 NEON registers
/// (`v0..v15`), eliminating all intermediate memory traffic for stages
/// `h = 1, 2, 4, 8, 16, 32`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn fwht64_in_regs_neon(ptr: *mut f32, vscale: Option<std::arch::aarch64::float32x4_t>) {
    use std::arch::aarch64::*;
    let mut v = [vdupq_n_f32(0.0); 16];
    for i in 0..8 {
        let a = vld1q_f32(ptr.add(i * 8));
        let b = vld1q_f32(ptr.add(i * 8 + 4));
        let (r0, r1) = fwht8_pair_neon(a, b);
        v[i * 2] = r0;
        v[i * 2 + 1] = r1;
    }
    // Stage h = 8 (stride = 2 vectors)
    for g in (0..16).step_by(4) {
        for j in 0..2 {
            let a = v[g + j];
            let b = v[g + j + 2];
            v[g + j] = vaddq_f32(a, b);
            v[g + j + 2] = vsubq_f32(a, b);
        }
    }
    // Stage h = 16 (stride = 4 vectors)
    for g in (0..16).step_by(8) {
        for j in 0..4 {
            let a = v[g + j];
            let b = v[g + j + 4];
            v[g + j] = vaddq_f32(a, b);
            v[g + j + 4] = vsubq_f32(a, b);
        }
    }
    // Stage h = 32 (stride = 8 vectors) + optional fused scale
    match vscale {
        Some(sc) => {
            for j in 0..8 {
                let a = v[j];
                let b = v[j + 8];
                vst1q_f32(ptr.add(j * 4), vmulq_f32(vaddq_f32(a, b), sc));
                vst1q_f32(ptr.add((j + 8) * 4), vmulq_f32(vsubq_f32(a, b), sc));
            }
        }
        None => {
            for j in 0..8 {
                let a = v[j];
                let b = v[j + 8];
                vst1q_f32(ptr.add(j * 4), vaddq_f32(a, b));
                vst1q_f32(ptr.add((j + 8) * 4), vsubq_f32(a, b));
            }
        }
    }
}

/// ARM64 NEON-vectorized normalized Sylvester FWHT over contiguous `block_size`
/// chunks (specialized register-resident paths for `block_size = 64, 128, 256`
/// and vectorized fallback for all other powers of two `>= 16`).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn fwht_normalized_inplace_neon(data: &mut [f32], block_size: usize) {
    use std::arch::aarch64::*;
    let scale = 1.0f32 / (block_size as f32).sqrt();
    let vscale = vdupq_n_f32(scale);

    for chunk in data.chunks_exact_mut(block_size) {
        let ptr = chunk.as_mut_ptr();
        match block_size {
            64 => {
                fwht64_in_regs_neon(ptr, Some(vscale));
            }
            128 => {
                fwht64_in_regs_neon(ptr, None);
                fwht64_in_regs_neon(ptr.add(64), None);
                // Final stage h = 64 with fused normalization scale
                let mut j = 0usize;
                while j < 64 {
                    let a = vld1q_f32(ptr.add(j));
                    let b = vld1q_f32(ptr.add(j + 64));
                    vst1q_f32(ptr.add(j), vmulq_f32(vaddq_f32(a, b), vscale));
                    vst1q_f32(ptr.add(j + 64), vmulq_f32(vsubq_f32(a, b), vscale));
                    j += 4;
                }
            }
            256 => {
                fwht64_in_regs_neon(ptr, None);
                fwht64_in_regs_neon(ptr.add(64), None);
                fwht64_in_regs_neon(ptr.add(128), None);
                fwht64_in_regs_neon(ptr.add(192), None);
                // Stage h = 64
                for base in [0usize, 128usize] {
                    let mut j = 0usize;
                    while j < 64 {
                        let a = vld1q_f32(ptr.add(base + j));
                        let b = vld1q_f32(ptr.add(base + j + 64));
                        vst1q_f32(ptr.add(base + j), vaddq_f32(a, b));
                        vst1q_f32(ptr.add(base + j + 64), vsubq_f32(a, b));
                        j += 4;
                    }
                }
                // Final stage h = 128 with fused normalization scale
                let mut j = 0usize;
                while j < 128 {
                    let a = vld1q_f32(ptr.add(j));
                    let b = vld1q_f32(ptr.add(j + 128));
                    vst1q_f32(ptr.add(j), vmulq_f32(vaddq_f32(a, b), vscale));
                    vst1q_f32(ptr.add(j + 128), vmulq_f32(vsubq_f32(a, b), vscale));
                    j += 4;
                }
            }
            _ => {
                // Fused stages h = 1, 2, 4, 8 on 16-element quads
                let mut base = 0usize;
                while base < block_size {
                    let (a0, a1) =
                        fwht8_pair_neon(vld1q_f32(ptr.add(base)), vld1q_f32(ptr.add(base + 4)));
                    let (a2, a3) = fwht8_pair_neon(
                        vld1q_f32(ptr.add(base + 8)),
                        vld1q_f32(ptr.add(base + 12)),
                    );
                    if block_size == 16 {
                        vst1q_f32(ptr.add(base), vmulq_f32(vaddq_f32(a0, a2), vscale));
                        vst1q_f32(ptr.add(base + 4), vmulq_f32(vaddq_f32(a1, a3), vscale));
                        vst1q_f32(ptr.add(base + 8), vmulq_f32(vsubq_f32(a0, a2), vscale));
                        vst1q_f32(ptr.add(base + 12), vmulq_f32(vsubq_f32(a1, a3), vscale));
                    } else {
                        vst1q_f32(ptr.add(base), vaddq_f32(a0, a2));
                        vst1q_f32(ptr.add(base + 4), vaddq_f32(a1, a3));
                        vst1q_f32(ptr.add(base + 8), vsubq_f32(a0, a2));
                        vst1q_f32(ptr.add(base + 12), vsubq_f32(a1, a3));
                    }
                    base += 16;
                }
                let mut h = 16usize;
                while h < block_size {
                    let step = h * 2;
                    let is_last = step == block_size;
                    let mut b = 0usize;
                    while b < block_size {
                        let mut j = 0usize;
                        if is_last {
                            while j < h {
                                let u = vld1q_f32(ptr.add(b + j));
                                let w = vld1q_f32(ptr.add(b + j + h));
                                vst1q_f32(ptr.add(b + j), vmulq_f32(vaddq_f32(u, w), vscale));
                                vst1q_f32(ptr.add(b + j + h), vmulq_f32(vsubq_f32(u, w), vscale));
                                j += 4;
                            }
                        } else {
                            while j < h {
                                let u = vld1q_f32(ptr.add(b + j));
                                let w = vld1q_f32(ptr.add(b + j + h));
                                vst1q_f32(ptr.add(b + j), vaddq_f32(u, w));
                                vst1q_f32(ptr.add(b + j + h), vsubq_f32(u, w));
                                j += 4;
                            }
                        }
                        b += step;
                    }
                    h = step;
                }
            }
        }
    }
}

// ============================================================================
// RotatedQ2_0 Gaussian Lloyd-Max 2-Bit Codec & NEON Kernels (18 B / 64 elems)
// ============================================================================

/// Quantize 64 FWHT-rotated `f32` coordinates into an 18-byte Gaussian
/// Lloyd-Max `Q2_0` block (`2 B` `f16` block RMS `sigma` + `16 B` split-plane
/// 2-bit codes targeting [`LLOYD_MAX_Q2_CENTROIDS`]).
///
/// Split-plane bit packing (`qs[0..16]`):
/// - `qs[j] & 0x03` -> element `j` (`0..16`)
/// - `(qs[j] >> 2) & 0x03` -> element `j + 16` (`16..32`)
/// - `(qs[j] >> 4) & 0x03` -> element `j + 32` (`32..48`)
/// - `qs[j] >> 6` -> element `j + 48` (`48..64`)
#[inline]
fn f16_to_f32_fast(bits: u16) -> f32 {
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: `fcvt s, h` is mandatory on every AArch64 CPU (ARMv8.0-A NEON).
        unsafe { neon_f16_to_f32(bits) }
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        f16_to_f32(bits)
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn quantize_rotated_q2_0_block_neon(src: &[f32; QK_Q2_0]) -> [u8; BYTES_Q2_0] {
    use std::arch::aarch64::*;
    let p = src.as_ptr();
    let mut sq0 = vdupq_n_f32(0.0);
    let mut sq1 = vdupq_n_f32(0.0);
    let mut sq2 = vdupq_n_f32(0.0);
    let mut sq3 = vdupq_n_f32(0.0);
    for i in (0..QK_Q2_0).step_by(16) {
        let v0 = vld1q_f32(p.add(i));
        let v1 = vld1q_f32(p.add(i + 4));
        let v2 = vld1q_f32(p.add(i + 8));
        let v3 = vld1q_f32(p.add(i + 12));
        sq0 = vfmaq_f32(sq0, v0, v0);
        sq1 = vfmaq_f32(sq1, v1, v1);
        sq2 = vfmaq_f32(sq2, v2, v2);
        sq3 = vfmaq_f32(sq3, v3, v3);
    }
    let sum_sq = vaddvq_f32(vaddq_f32(vaddq_f32(sq0, sq1), vaddq_f32(sq2, sq3)));
    let sigma = (sum_sq / (QK_Q2_0 as f32)).sqrt();
    if sigma == 0.0 || !sigma.is_finite() {
        return [0u8; BYTES_Q2_0];
    }
    let d_f16 = f32_to_f16(sigma);
    let d = neon_f16_to_f32(d_f16);
    if d == 0.0 || !d.is_finite() {
        return [0u8; BYTES_Q2_0];
    }

    let mut block = [0u8; BYTES_Q2_0];
    let d_bytes = d_f16.to_le_bytes();
    block[0] = d_bytes[0];
    block[1] = d_bytes[1];

    let v_t_hi = vdupq_n_f32(d * LLOYD_MAX_Q2_BOUNDARY);
    let v_t_lo = vdupq_n_f32(-(d * LLOYD_MAX_Q2_BOUNDARY));
    let v_zero = vdupq_n_f32(0.0);
    let one_u32 = vdupq_n_u32(1);

    // Compute 2-bit Lloyd-Max codes 4 lanes at a time across all 4 split planes.
    let code4 = |v: float32x4_t| -> uint32x4_t {
        let g0 = vandq_u32(vcgeq_f32(v, v_t_lo), one_u32);
        let g1 = vandq_u32(vcgeq_f32(v, v_zero), one_u32);
        let g2 = vandq_u32(vcgeq_f32(v, v_t_hi), one_u32);
        vaddq_u32(vaddq_u32(g0, g1), g2)
    };

    for j in (0..16).step_by(4) {
        let c0 = code4(vld1q_f32(p.add(j)));
        let c1 = vshlq_n_u32::<2>(code4(vld1q_f32(p.add(j + 16))));
        let c2 = vshlq_n_u32::<4>(code4(vld1q_f32(p.add(j + 32))));
        let c3 = vshlq_n_u32::<6>(code4(vld1q_f32(p.add(j + 48))));
        let packed = vorrq_u32(vorrq_u32(c0, c1), vorrq_u32(c2, c3));
        let mut tmp = [0u32; 4];
        vst1q_u32(tmp.as_mut_ptr(), packed);
        block[2 + j] = tmp[0] as u8;
        block[2 + j + 1] = tmp[1] as u8;
        block[2 + j + 2] = tmp[2] as u8;
        block[2 + j + 3] = tmp[3] as u8;
    }
    block
}

pub fn quantize_rotated_q2_0_block(src: &[f32; QK_Q2_0]) -> [u8; BYTES_Q2_0] {
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: ARMv8.0-A NEON is mandatory on all aarch64 targets.
        unsafe { quantize_rotated_q2_0_block_neon(src) }
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        quantize_rotated_q2_0_block_scalar(src)
    }
}

#[cfg(any(not(target_arch = "aarch64"), test))]
fn quantize_rotated_q2_0_block_scalar(src: &[f32; QK_Q2_0]) -> [u8; BYTES_Q2_0] {
    let mut sum_sq = 0.0f32;
    for &v in src {
        sum_sq += v * v;
    }
    let sigma = (sum_sq / (QK_Q2_0 as f32)).sqrt();
    if sigma == 0.0 || !sigma.is_finite() {
        return [0u8; BYTES_Q2_0];
    }
    let d_f16 = f32_to_f16(sigma);
    let d = f16_to_f32(d_f16);
    if d == 0.0 || !d.is_finite() {
        return [0u8; BYTES_Q2_0];
    }

    let mut block = [0u8; BYTES_Q2_0];
    let d_bytes = d_f16.to_le_bytes();
    block[0] = d_bytes[0];
    block[1] = d_bytes[1];

    let t_hi = d * LLOYD_MAX_Q2_BOUNDARY;
    let t_lo = -t_hi;
    #[inline]
    fn code_for(x: f32, t_lo: f32, t_hi: f32) -> u8 {
        if x < t_lo {
            0
        } else if x < 0.0 {
            1
        } else if x < t_hi {
            2
        } else {
            3
        }
    }

    for j in 0..16 {
        let c0 = code_for(src[j], t_lo, t_hi);
        let c1 = code_for(src[j + 16], t_lo, t_hi);
        let c2 = code_for(src[j + 32], t_lo, t_hi);
        let c3 = code_for(src[j + 48], t_lo, t_hi);
        block[2 + j] = c0 | (c1 << 2) | (c2 << 4) | (c3 << 6);
    }
    block
}

/// Dequantize an 18-byte Gaussian Lloyd-Max `Q2_0` block into 64 `f32`
/// rotated-domain coordinates.
pub fn dequantize_rotated_q2_0_block(block: &[u8; BYTES_Q2_0], out: &mut [f32; QK_Q2_0]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    let lut = [
        d * LLOYD_MAX_Q2_CENTROIDS[0],
        d * LLOYD_MAX_Q2_CENTROIDS[1],
        d * LLOYD_MAX_Q2_CENTROIDS[2],
        d * LLOYD_MAX_Q2_CENTROIDS[3],
    ];
    for j in 0..16 {
        let byte = block[2 + j];
        out[j] = lut[(byte & 0x03) as usize];
        out[j + 16] = lut[((byte >> 2) & 0x03) as usize];
        out[j + 32] = lut[((byte >> 4) & 0x03) as usize];
        out[j + 48] = lut[(byte >> 6) as usize];
    }
}

/// Dot product between a packed rotated Lloyd-Max `Q2_0` buffer
/// (`n_blocks * 18` bytes) and an `f32` vector `x` (`n_blocks * 64` elements)
/// with runtime-dispatched ARM64 NEON `vqtbl1q_u8`, x86_64 AVX-512
/// `vpermd`, and x86_64 AVX2 `vpermps` LUT acceleration.
pub fn vec_dot_q2_0_lloyd_f32(q2_bytes: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        q2_bytes.len().is_multiple_of(BYTES_Q2_0),
        "RotatedQ2_0 buffer length {} is not a multiple of {BYTES_Q2_0}",
        q2_bytes.len()
    );
    let n_blocks = q2_bytes.len() / BYTES_Q2_0;
    ensure!(
        x.len() == n_blocks * QK_Q2_0,
        "activation length {} does not match {} RotatedQ2_0 blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_Q2_0
    );
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON checked above and slice lengths verified for `n_blocks`.
            return Ok(unsafe { vec_dot_q2_0_lloyd_f32_neon(q2_bytes, x, n_blocks) });
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni
            && std::arch::is_x86_feature_detected!("avx512f")
            && std::arch::is_x86_feature_detected!("f16c")
        {
            // SAFETY: AVX-512F and F16C checked above and slice lengths verified for `n_blocks`.
            return Ok(unsafe { vec_dot_q2_0_lloyd_f32_avx512(q2_bytes, x, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2+FMA checked above and slice lengths verified for `n_blocks`.
            return Ok(unsafe { vec_dot_q2_0_lloyd_f32_avx2(q2_bytes, x, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_q2_0_lloyd_f32_scalar(q2_bytes, x, n_blocks))
}

#[inline]
fn vec_dot_q2_0_lloyd_f32_scalar(q2_bytes: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &q2_bytes[b * BYTES_Q2_0..(b + 1) * BYTES_Q2_0];
        let act = &x[b * QK_Q2_0..(b + 1) * QK_Q2_0];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let mut block_sum = 0.0f32;
        for j in 0..16 {
            let byte = blk[2 + j];
            block_sum += LLOYD_MAX_Q2_CENTROIDS[(byte & 0x03) as usize] * act[j]
                + LLOYD_MAX_Q2_CENTROIDS[((byte >> 2) & 0x03) as usize] * act[j + 16]
                + LLOYD_MAX_Q2_CENTROIDS[((byte >> 4) & 0x03) as usize] * act[j + 32]
                + LLOYD_MAX_Q2_CENTROIDS[(byte >> 6) as usize] * act[j + 48];
        }
        total += block_sum * d;
    }
    total
}

/// Fused weighted accumulation (`out[i] += weight * deq_q2_lloyd[i]`) directly
/// from packed Gaussian Lloyd-Max `Q2_0` bytes with ARM64 NEON, x86_64 AVX-512,
/// and x86_64 AVX2 LUT acceleration.
pub fn axpy_q2_0_lloyd_f32(
    q2_bytes: &[u8],
    weight: f32,
    out: &mut [f32],
    isa: CpuIsa,
) -> Result<()> {
    ensure!(
        q2_bytes.len().is_multiple_of(BYTES_Q2_0),
        "RotatedQ2_0 buffer length {} is not a multiple of {BYTES_Q2_0}",
        q2_bytes.len()
    );
    let n_blocks = q2_bytes.len() / BYTES_Q2_0;
    let capacity = n_blocks * QK_Q2_0;
    ensure!(
        out.len() <= capacity,
        "axpy_q2_0_lloyd_f32 output length {} exceeds {} RotatedQ2_0 block capacity ({capacity})",
        out.len(),
        n_blocks
    );
    if out.is_empty() || weight == 0.0 {
        return Ok(());
    }

    let full_blocks = out.len() / QK_Q2_0;
    let tail_offset = full_blocks * QK_Q2_0;
    let tail_len = out.len() - tail_offset;

    if full_blocks > 0 {
        #[allow(unused_mut)]
        let mut used_simd = false;
        #[cfg(target_arch = "aarch64")]
        {
            if matches!(
                isa,
                CpuIsa::Arm64Neon
                    | CpuIsa::Arm64NeonDotProd
                    | CpuIsa::Arm64NeonI8mm
                    | CpuIsa::Arm64Sme2
            ) && std::arch::is_aarch64_feature_detected!("neon")
            {
                // SAFETY: NEON checked above and `full_blocks` bounds verified.
                unsafe { axpy_q2_0_lloyd_f32_neon(q2_bytes, weight, out, full_blocks) };
                used_simd = true;
            }
        }
        #[cfg(target_arch = "x86_64")]
        {
            if isa == CpuIsa::X86Avx512Vnni
                && std::arch::is_x86_feature_detected!("avx512f")
                && std::arch::is_x86_feature_detected!("f16c")
            {
                // SAFETY: AVX-512F and F16C checked above and `full_blocks` bounds verified.
                unsafe { axpy_q2_0_lloyd_f32_avx512(q2_bytes, weight, out, full_blocks) };
                used_simd = true;
            } else if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
                && std::arch::is_x86_feature_detected!("avx2")
            {
                // SAFETY: AVX2 checked above and `full_blocks` bounds verified.
                unsafe { axpy_q2_0_lloyd_f32_avx2(q2_bytes, weight, out, full_blocks) };
                used_simd = true;
            }
        }
        #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
        {
            let _ = isa;
        }
        if !used_simd {
            axpy_q2_0_lloyd_f32_scalar(q2_bytes, weight, out, full_blocks);
        }
    }

    if tail_len > 0 {
        let blk: &[u8; BYTES_Q2_0] = q2_bytes
            [full_blocks * BYTES_Q2_0..(full_blocks + 1) * BYTES_Q2_0]
            .try_into()
            .expect("exact Q2_0 tail block");
        let mut deq = [0.0f32; QK_Q2_0];
        dequantize_rotated_q2_0_block(blk, &mut deq);
        for (o, &val) in out[tail_offset..].iter_mut().zip(deq[..tail_len].iter()) {
            *o += weight * val;
        }
    }
    Ok(())
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn vec_dot_q2_0_lloyd_f32_avx2(q2_bytes: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let [c0, c1, c2, c3] = LLOYD_MAX_Q2_CENTROIDS;
    let lut = _mm256_setr_ps(c0, c1, c2, c3, c0, c1, c2, c3);
    let mask_03 = _mm_set1_epi8(0x03);
    let mut vtotal = _mm256_setzero_ps();
    let mut w_ptr = q2_bytes.as_ptr();
    let mut a_ptr = x.as_ptr();

    for _ in 0..n_blocks {
        let d = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw = _mm_loadu_si128(w_ptr.add(2).cast::<__m128i>());
        let planes = [
            _mm_and_si128(raw, mask_03),
            _mm_and_si128(_mm_srli_epi16(raw, 2), mask_03),
            _mm_and_si128(_mm_srli_epi16(raw, 4), mask_03),
            _mm_and_si128(_mm_srli_epi16(raw, 6), mask_03),
        ];
        let mut acc0 = _mm256_setzero_ps();
        let mut acc1 = _mm256_setzero_ps();
        for (p, &pb) in planes.iter().enumerate() {
            let ap = a_ptr.add(p * 16);
            let idx_lo = _mm256_cvtepu8_epi32(pb);
            let idx_hi = _mm256_cvtepu8_epi32(_mm_srli_si128(pb, 8));
            let f_lo = _mm256_permutevar8x32_ps(lut, idx_lo);
            let f_hi = _mm256_permutevar8x32_ps(lut, idx_hi);
            acc0 = _mm256_fmadd_ps(f_lo, _mm256_loadu_ps(ap), acc0);
            acc1 = _mm256_fmadd_ps(f_hi, _mm256_loadu_ps(ap.add(8)), acc1);
        }
        vtotal = _mm256_fmadd_ps(_mm256_add_ps(acc0, acc1), _mm256_set1_ps(d), vtotal);
        w_ptr = w_ptr.add(BYTES_Q2_0);
        a_ptr = a_ptr.add(QK_Q2_0);
    }

    let lo = _mm256_castps256_ps128(vtotal);
    let hi = _mm256_extractf128_ps(vtotal, 1);
    let s4 = _mm_add_ps(lo, hi);
    let s2 = _mm_add_ps(s4, _mm_movehl_ps(s4, s4));
    let s1 = _mm_add_ss(s2, _mm_shuffle_ps(s2, s2, 1));
    _mm_cvtss_f32(s1)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,f16c")]
unsafe fn vec_dot_q2_0_lloyd_f32_avx512(q2_bytes: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let [c0, c1, c2, c3] = LLOYD_MAX_Q2_CENTROIDS;
    let lut = _mm512_setr_ps(
        c0, c1, c2, c3, c0, c1, c2, c3, c0, c1, c2, c3, c0, c1, c2, c3,
    );
    let mask_03 = _mm_set1_epi8(0x03);
    let mut vtotal = _mm512_setzero_ps();
    let mut w_ptr = q2_bytes.as_ptr();
    let mut a_ptr = x.as_ptr();

    for _ in 0..n_blocks {
        let d = crate::engine::quant_kernels::f16_to_f32_avx512(u16::from_le_bytes([
            *w_ptr,
            *w_ptr.add(1),
        ]));
        let raw = _mm_loadu_si128(w_ptr.add(2).cast::<__m128i>());
        let planes = [
            _mm_and_si128(raw, mask_03),
            _mm_and_si128(_mm_srli_epi16(raw, 2), mask_03),
            _mm_and_si128(_mm_srli_epi16(raw, 4), mask_03),
            _mm_and_si128(_mm_srli_epi16(raw, 6), mask_03),
        ];
        let mut acc = _mm512_setzero_ps();
        for (p, &pb) in planes.iter().enumerate() {
            let idx = _mm512_cvtepu8_epi32(pb);
            let vals = _mm512_permutexvar_ps(idx, lut);
            acc = _mm512_fmadd_ps(vals, _mm512_loadu_ps(a_ptr.add(p * 16)), acc);
        }
        vtotal = _mm512_fmadd_ps(acc, _mm512_set1_ps(d), vtotal);
        w_ptr = w_ptr.add(BYTES_Q2_0);
        a_ptr = a_ptr.add(QK_Q2_0);
    }

    _mm512_reduce_add_ps(vtotal)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn axpy_q2_0_lloyd_f32_avx2(
    q2_bytes: &[u8],
    weight: f32,
    out: &mut [f32],
    full_blocks: usize,
) {
    use std::arch::x86_64::*;
    let [c0, c1, c2, c3] = LLOYD_MAX_Q2_CENTROIDS;
    let base_lut = _mm256_setr_ps(c0, c1, c2, c3, c0, c1, c2, c3);
    let mask_03 = _mm_set1_epi8(0x03);
    let mut w_ptr = q2_bytes.as_ptr();
    let mut o_ptr = out.as_mut_ptr();

    for _ in 0..full_blocks {
        let wd = weight * f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let lut = _mm256_mul_ps(base_lut, _mm256_set1_ps(wd));
        let raw = _mm_loadu_si128(w_ptr.add(2).cast::<__m128i>());
        let planes = [
            _mm_and_si128(raw, mask_03),
            _mm_and_si128(_mm_srli_epi16(raw, 2), mask_03),
            _mm_and_si128(_mm_srli_epi16(raw, 4), mask_03),
            _mm_and_si128(_mm_srli_epi16(raw, 6), mask_03),
        ];
        for (p, &pb) in planes.iter().enumerate() {
            let op = o_ptr.add(p * 16);
            let idx_lo = _mm256_cvtepu8_epi32(pb);
            let idx_hi = _mm256_cvtepu8_epi32(_mm_srli_si128(pb, 8));
            let f_lo = _mm256_permutevar8x32_ps(lut, idx_lo);
            let f_hi = _mm256_permutevar8x32_ps(lut, idx_hi);
            _mm256_storeu_ps(op, _mm256_add_ps(_mm256_loadu_ps(op), f_lo));
            _mm256_storeu_ps(op.add(8), _mm256_add_ps(_mm256_loadu_ps(op.add(8)), f_hi));
        }
        w_ptr = w_ptr.add(BYTES_Q2_0);
        o_ptr = o_ptr.add(QK_Q2_0);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,f16c")]
unsafe fn axpy_q2_0_lloyd_f32_avx512(
    q2_bytes: &[u8],
    weight: f32,
    out: &mut [f32],
    full_blocks: usize,
) {
    use std::arch::x86_64::*;
    let [c0, c1, c2, c3] = LLOYD_MAX_Q2_CENTROIDS;
    let base_lut = _mm512_setr_ps(
        c0, c1, c2, c3, c0, c1, c2, c3, c0, c1, c2, c3, c0, c1, c2, c3,
    );
    let mask_03 = _mm_set1_epi8(0x03);
    let mut w_ptr = q2_bytes.as_ptr();
    let mut o_ptr = out.as_mut_ptr();

    for _ in 0..full_blocks {
        let wd = weight
            * crate::engine::quant_kernels::f16_to_f32_avx512(u16::from_le_bytes([
                *w_ptr,
                *w_ptr.add(1),
            ]));
        let lut = _mm512_mul_ps(base_lut, _mm512_set1_ps(wd));
        let raw = _mm_loadu_si128(w_ptr.add(2).cast::<__m128i>());
        let planes = [
            _mm_and_si128(raw, mask_03),
            _mm_and_si128(_mm_srli_epi16(raw, 2), mask_03),
            _mm_and_si128(_mm_srli_epi16(raw, 4), mask_03),
            _mm_and_si128(_mm_srli_epi16(raw, 6), mask_03),
        ];
        for (p, &pb) in planes.iter().enumerate() {
            let op = o_ptr.add(p * 16);
            let idx = _mm512_cvtepu8_epi32(pb);
            let vals = _mm512_permutexvar_ps(idx, lut);
            _mm512_storeu_ps(op, _mm512_add_ps(_mm512_loadu_ps(op), vals));
        }
        w_ptr = w_ptr.add(BYTES_Q2_0);
        o_ptr = o_ptr.add(QK_Q2_0);
    }
}

#[inline]
fn axpy_q2_0_lloyd_f32_scalar(q2_bytes: &[u8], weight: f32, out: &mut [f32], full_blocks: usize) {
    for b in 0..full_blocks {
        let blk = &q2_bytes[b * BYTES_Q2_0..(b + 1) * BYTES_Q2_0];
        let dst = &mut out[b * QK_Q2_0..(b + 1) * QK_Q2_0];
        let wd = weight * f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let lut = [
            wd * LLOYD_MAX_Q2_CENTROIDS[0],
            wd * LLOYD_MAX_Q2_CENTROIDS[1],
            wd * LLOYD_MAX_Q2_CENTROIDS[2],
            wd * LLOYD_MAX_Q2_CENTROIDS[3],
        ];
        for j in 0..16 {
            let byte = blk[2 + j];
            dst[j] += lut[(byte & 0x03) as usize];
            dst[j + 16] += lut[((byte >> 2) & 0x03) as usize];
            dst[j + 32] += lut[((byte >> 4) & 0x03) as usize];
            dst[j + 48] += lut[(byte >> 6) as usize];
        }
    }
}

// ============================================================================
// TurboQuant + QJL 3.5-Bit Unbiased Key Codec (28 B / 64 elems)
// ============================================================================

/// Quantize 64 `R_1`-rotated (`H D_1 k`) `f32` Key coordinates into a 28-byte
/// Google Research TurboQuant (`TurboQuantProd`) block:
/// - `block[0..2]`: `f16` RMS scale `sigma`
/// - `block[2..18]`: `16 B` split-plane 2-bit Gaussian Lloyd-Max codes
/// - `block[18..20]`: `f16` residual L2 norm `gamma = ||r||_2`
/// - `block[20..28]`: `8 B` packed 1-bit QJL signs of `H_64 D_2 r`
pub fn quantize_turboquant_k3_block(src: &[f32; QK_Q2_0]) -> [u8; BYTES_TURBOQUANT_K3_0] {
    let mut block = [0u8; BYTES_TURBOQUANT_K3_0];
    let q2 = quantize_rotated_q2_0_block(src);
    block[..BYTES_Q2_0].copy_from_slice(&q2);

    let mut mse = [0.0f32; QK_Q2_0];
    dequantize_rotated_q2_0_block(&q2, &mut mse);

    let mut residual = [0.0f32; QK_Q2_0];
    #[cfg(target_arch = "aarch64")]
    let sum_sq = {
        use std::arch::aarch64::*;
        // SAFETY: ARMv8.0-A NEON is mandatory on all aarch64 targets.
        unsafe {
            let sp = src.as_ptr();
            let mp = mse.as_ptr();
            let rp = residual.as_mut_ptr();
            let mut acc0 = vdupq_n_f32(0.0);
            let mut acc1 = vdupq_n_f32(0.0);
            for i in (0..QK_Q2_0).step_by(8) {
                let r0 = vsubq_f32(vld1q_f32(sp.add(i)), vld1q_f32(mp.add(i)));
                let r1 = vsubq_f32(vld1q_f32(sp.add(i + 4)), vld1q_f32(mp.add(i + 4)));
                vst1q_f32(rp.add(i), r0);
                vst1q_f32(rp.add(i + 4), r1);
                acc0 = vfmaq_f32(acc0, r0, r0);
                acc1 = vfmaq_f32(acc1, r1, r1);
            }
            vaddvq_f32(vaddq_f32(acc0, acc1))
        }
    };
    #[cfg(not(target_arch = "aarch64"))]
    let sum_sq = {
        let mut s = 0.0f32;
        for i in 0..QK_Q2_0 {
            let r = src[i] - mse[i];
            residual[i] = r;
            s += r * r;
        }
        s
    };

    let gamma = sum_sq.sqrt();
    let gamma_f16 = f32_to_f16(gamma);
    let gamma_dec = f16_to_f32_fast(gamma_f16);
    if gamma_dec == 0.0 || !gamma_dec.is_finite() {
        return block;
    }

    let g_bytes = gamma_f16.to_le_bytes();
    block[18] = g_bytes[0];
    block[19] = g_bytes[1];

    apply_turboquant_rademacher_d2_block_inplace(&mut residual);
    let _ = fwht_normalized_inplace_auto(&mut residual, QK_Q2_0);

    for byte_idx in 0..8 {
        let mut bits = 0u8;
        let base = byte_idx * 8;
        for bit in 0..8 {
            if residual[base + bit] >= 0.0 {
                bits |= 1u8 << bit;
            }
        }
        block[20 + byte_idx] = bits;
    }
    block
}

/// Dequantize a 28-byte TurboQuant+QJL Key block into 64 `R_1`-rotated `f32`
/// coordinates (`k_mse + (sqrt(pi/2)/8) * gamma * D_2 H_64 z`).
pub fn dequantize_turboquant_k3_block(
    block: &[u8; BYTES_TURBOQUANT_K3_0],
    out: &mut [f32; QK_Q2_0],
) {
    let q2: &[u8; BYTES_Q2_0] = block[..BYTES_Q2_0]
        .try_into()
        .expect("exact Q2_0 prefix in TurboQuantK3 block");
    dequantize_rotated_q2_0_block(q2, out);

    let gamma = f16_to_f32_fast(u16::from_le_bytes([block[18], block[19]]));
    if gamma == 0.0 || !gamma.is_finite() {
        return;
    }

    let mut r_hat = [0.0f32; QK_Q2_0];
    for byte_idx in 0..8 {
        let bits = block[20 + byte_idx];
        let base = byte_idx * 8;
        for bit in 0..8 {
            r_hat[base + bit] = if ((bits >> bit) & 1) != 0 { 1.0 } else { -1.0 };
        }
    }
    let _ = fwht_normalized_inplace_auto(&mut r_hat, QK_Q2_0);
    apply_turboquant_rademacher_d2_block_inplace(&mut r_hat);

    let scale = TURBOQUANT_QJL_SCALE_64 * gamma;
    for i in 0..QK_Q2_0 {
        out[i] += scale * r_hat[i];
    }
}

/// Unbiased TurboQuant+QJL dot product between packed 28-byte Key blocks and
/// pre-rotated query pair `(q1 = H D_1 q, q2 = H_64 D_2 q1)`.
pub fn vec_dot_turboquant_k3_f32(
    k_bytes: &[u8],
    q1: &[f32],
    q2: &[f32],
    isa: CpuIsa,
) -> Result<f32> {
    ensure!(
        k_bytes.len().is_multiple_of(BYTES_TURBOQUANT_K3_0),
        "TurboQuantK3V2 buffer length {} is not a multiple of {BYTES_TURBOQUANT_K3_0}",
        k_bytes.len()
    );
    let n_blocks = k_bytes.len() / BYTES_TURBOQUANT_K3_0;
    ensure!(
        q1.len() == n_blocks * QK_Q2_0 && q2.len() == n_blocks * QK_Q2_0,
        "query lengths ({}, {}) do not match {} TurboQuantK3V2 blocks ({})",
        q1.len(),
        q2.len(),
        n_blocks,
        n_blocks * QK_Q2_0
    );
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON checked above and slice lengths verified for `n_blocks`.
            return Ok(unsafe { vec_dot_turboquant_k3_f32_neon(k_bytes, q1, q2, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_turboquant_k3_f32_scalar(k_bytes, q1, q2, n_blocks))
}

fn vec_dot_turboquant_k3_from_q1_f32(k_bytes: &[u8], q1: &[f32], isa: CpuIsa) -> Result<f32> {
    let padded = q1.len();
    if padded <= STACK_HEAD_SCRATCH_CAP {
        let mut q2_stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
        let q2 = &mut q2_stack[..padded];
        q2.copy_from_slice(q1);
        apply_turboquant_rademacher_d2_tiled_inplace(q2);
        fwht_normalized_inplace_simd(q2, QK_Q2_0, isa)?;
        vec_dot_turboquant_k3_f32(k_bytes, q1, q2, isa)
    } else {
        let mut q2 = q1.to_vec();
        apply_turboquant_rademacher_d2_tiled_inplace(&mut q2);
        fwht_normalized_inplace_simd(&mut q2, QK_Q2_0, isa)?;
        vec_dot_turboquant_k3_f32(k_bytes, q1, &q2, isa)
    }
}

#[inline]
fn vec_dot_turboquant_k3_f32_scalar(
    k_bytes: &[u8],
    q1: &[f32],
    q2: &[f32],
    n_blocks: usize,
) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &k_bytes[b * BYTES_TURBOQUANT_K3_0..(b + 1) * BYTES_TURBOQUANT_K3_0];
        let act1 = &q1[b * QK_Q2_0..(b + 1) * QK_Q2_0];
        let act2 = &q2[b * QK_Q2_0..(b + 1) * QK_Q2_0];

        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let mut mse_sum = 0.0f32;
        for j in 0..16 {
            let byte = blk[2 + j];
            mse_sum += LLOYD_MAX_Q2_CENTROIDS[(byte & 0x03) as usize] * act1[j]
                + LLOYD_MAX_Q2_CENTROIDS[((byte >> 2) & 0x03) as usize] * act1[j + 16]
                + LLOYD_MAX_Q2_CENTROIDS[((byte >> 4) & 0x03) as usize] * act1[j + 32]
                + LLOYD_MAX_Q2_CENTROIDS[(byte >> 6) as usize] * act1[j + 48];
        }
        total += mse_sum * d;

        let gamma = f16_to_f32(u16::from_le_bytes([blk[18], blk[19]]));
        if gamma != 0.0 && gamma.is_finite() {
            let mut qjl_sum = 0.0f32;
            for byte_idx in 0..8 {
                let bits = blk[20 + byte_idx];
                let base = byte_idx * 8;
                for bit in 0..8 {
                    let v = act2[base + bit];
                    if ((bits >> bit) & 1) != 0 {
                        qjl_sum += v;
                    } else {
                        qjl_sum -= v;
                    }
                }
            }
            total += qjl_sum * (TURBOQUANT_QJL_SCALE_64 * gamma);
        }
    }
    total
}

// ============================================================================
// Self-Contained ARM64 NEON `sdot` & `vqtbl1q_u8` LUT Kernels
// ============================================================================

#[cfg(target_arch = "aarch64")]
const DUP4_IDX_0: [u8; 16] = [0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3];
#[cfg(target_arch = "aarch64")]
const DUP4_IDX_1: [u8; 16] = [4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6, 6, 7, 7, 7, 7];
#[cfg(target_arch = "aarch64")]
const DUP4_IDX_2: [u8; 16] = [8, 8, 8, 8, 9, 9, 9, 9, 10, 10, 10, 10, 11, 11, 11, 11];
#[cfg(target_arch = "aarch64")]
const DUP4_IDX_3: [u8; 16] = [
    12, 12, 12, 12, 13, 13, 13, 13, 14, 14, 14, 14, 15, 15, 15, 15,
];
#[cfg(target_arch = "aarch64")]
const F32_LANE_OFF: [u8; 16] = [0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3];

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn neon_f16x4_to_f32x4(bits: [u16; 4]) -> std::arch::aarch64::float32x4_t {
    use std::arch::aarch64::*;
    let h: uint16x4_t = vld1_u16(bits.as_ptr());
    let out: float32x4_t;
    core::arch::asm!(
        "fcvtl {out:v}.4s, {inp:v}.4h",
        inp = in(vreg) h,
        out = lateout(vreg) out,
        options(pure, nomem, nostack, preserves_flags),
    );
    out
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn neon_f16_to_f32(bits: u16) -> f32 {
    let out: f32;
    core::arch::asm!(
        "fmov {out:s}, {inp:w}",
        "fcvt {out:s}, {out:h}",
        inp = in(reg) u32::from(bits),
        out = lateout(vreg) out,
        options(pure, nomem, nostack, preserves_flags),
    );
    out
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_q2_0_lloyd_f32_neon(q2_bytes: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let centroids = vld1q_f32(LLOYD_MAX_Q2_CENTROIDS.as_ptr());
    let lut_u8 = vreinterpretq_u8_f32(centroids);
    let d0 = vld1q_u8(DUP4_IDX_0.as_ptr());
    let d1 = vld1q_u8(DUP4_IDX_1.as_ptr());
    let d2 = vld1q_u8(DUP4_IDX_2.as_ptr());
    let d3 = vld1q_u8(DUP4_IDX_3.as_ptr());
    let lane_off = vld1q_u8(F32_LANE_OFF.as_ptr());
    let mask_03 = vdupq_n_u8(0x03);

    let mut vtotal = vdupq_n_f32(0.0);
    let mut w_ptr = q2_bytes.as_ptr();
    let mut a_ptr = x.as_ptr();

    for _ in 0..n_blocks {
        let d = neon_f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw = vld1q_u8(w_ptr.add(2));
        let planes = [
            vshlq_n_u8::<2>(vandq_u8(raw, mask_03)),
            vshlq_n_u8::<2>(vandq_u8(vshrq_n_u8::<2>(raw), mask_03)),
            vshlq_n_u8::<2>(vandq_u8(vshrq_n_u8::<4>(raw), mask_03)),
            vshlq_n_u8::<2>(vshrq_n_u8::<6>(raw)),
        ];

        let mut acc0 = vdupq_n_f32(0.0);
        let mut acc1 = vdupq_n_f32(0.0);
        let mut acc2 = vdupq_n_f32(0.0);
        let mut acc3 = vdupq_n_f32(0.0);

        for (p, &c_x4) in planes.iter().enumerate() {
            let ap = a_ptr.add(p * 16);
            let f0 =
                vreinterpretq_f32_u8(vqtbl1q_u8(lut_u8, vorrq_u8(vqtbl1q_u8(c_x4, d0), lane_off)));
            let f1 =
                vreinterpretq_f32_u8(vqtbl1q_u8(lut_u8, vorrq_u8(vqtbl1q_u8(c_x4, d1), lane_off)));
            let f2 =
                vreinterpretq_f32_u8(vqtbl1q_u8(lut_u8, vorrq_u8(vqtbl1q_u8(c_x4, d2), lane_off)));
            let f3 =
                vreinterpretq_f32_u8(vqtbl1q_u8(lut_u8, vorrq_u8(vqtbl1q_u8(c_x4, d3), lane_off)));
            acc0 = vfmaq_f32(acc0, f0, vld1q_f32(ap));
            acc1 = vfmaq_f32(acc1, f1, vld1q_f32(ap.add(4)));
            acc2 = vfmaq_f32(acc2, f2, vld1q_f32(ap.add(8)));
            acc3 = vfmaq_f32(acc3, f3, vld1q_f32(ap.add(12)));
        }

        let sum_vec = vaddq_f32(vaddq_f32(acc0, acc1), vaddq_f32(acc2, acc3));
        vtotal = vfmaq_f32(vtotal, sum_vec, vdupq_n_f32(d));
        w_ptr = w_ptr.add(BYTES_Q2_0);
        a_ptr = a_ptr.add(QK_Q2_0);
    }
    vaddvq_f32(vtotal)
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn axpy_q2_0_lloyd_f32_neon(
    q2_bytes: &[u8],
    weight: f32,
    out: &mut [f32],
    full_blocks: usize,
) {
    use std::arch::aarch64::*;
    let centroids = vld1q_f32(LLOYD_MAX_Q2_CENTROIDS.as_ptr());
    let d0 = vld1q_u8(DUP4_IDX_0.as_ptr());
    let d1 = vld1q_u8(DUP4_IDX_1.as_ptr());
    let d2 = vld1q_u8(DUP4_IDX_2.as_ptr());
    let d3 = vld1q_u8(DUP4_IDX_3.as_ptr());
    let lane_off = vld1q_u8(F32_LANE_OFF.as_ptr());
    let mask_03 = vdupq_n_u8(0x03);

    let mut w_ptr = q2_bytes.as_ptr();
    let mut o_ptr = out.as_mut_ptr();

    for _ in 0..full_blocks {
        let wd = weight * neon_f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let lut_u8 = vreinterpretq_u8_f32(vmulq_n_f32(centroids, wd));
        let raw = vld1q_u8(w_ptr.add(2));
        let planes = [
            vshlq_n_u8::<2>(vandq_u8(raw, mask_03)),
            vshlq_n_u8::<2>(vandq_u8(vshrq_n_u8::<2>(raw), mask_03)),
            vshlq_n_u8::<2>(vandq_u8(vshrq_n_u8::<4>(raw), mask_03)),
            vshlq_n_u8::<2>(vshrq_n_u8::<6>(raw)),
        ];

        for (p, &c_x4) in planes.iter().enumerate() {
            let op = o_ptr.add(p * 16);
            let f0 =
                vreinterpretq_f32_u8(vqtbl1q_u8(lut_u8, vorrq_u8(vqtbl1q_u8(c_x4, d0), lane_off)));
            let f1 =
                vreinterpretq_f32_u8(vqtbl1q_u8(lut_u8, vorrq_u8(vqtbl1q_u8(c_x4, d1), lane_off)));
            let f2 =
                vreinterpretq_f32_u8(vqtbl1q_u8(lut_u8, vorrq_u8(vqtbl1q_u8(c_x4, d2), lane_off)));
            let f3 =
                vreinterpretq_f32_u8(vqtbl1q_u8(lut_u8, vorrq_u8(vqtbl1q_u8(c_x4, d3), lane_off)));
            vst1q_f32(op, vaddq_f32(vld1q_f32(op), f0));
            vst1q_f32(op.add(4), vaddq_f32(vld1q_f32(op.add(4)), f1));
            vst1q_f32(op.add(8), vaddq_f32(vld1q_f32(op.add(8)), f2));
            vst1q_f32(op.add(12), vaddq_f32(vld1q_f32(op.add(12)), f3));
        }

        w_ptr = w_ptr.add(BYTES_Q2_0);
        o_ptr = o_ptr.add(QK_Q2_0);
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[inline]
unsafe fn neon_sdot_s32(
    mut acc: std::arch::aarch64::int32x4_t,
    a: std::arch::aarch64::int8x16_t,
    b: std::arch::aarch64::int8x16_t,
) -> std::arch::aarch64::int32x4_t {
    core::arch::asm!(
        "sdot {acc:v}.4s, {a:v}.16b, {b:v}.16b",
        acc = inout(vreg) acc,
        a = in(vreg) a,
        b = in(vreg) b,
        options(pure, nomem, nostack, preserves_flags),
    );
    acc
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn neon_hsum_4x_s32(
    a0: std::arch::aarch64::int32x4_t,
    a1: std::arch::aarch64::int32x4_t,
    a2: std::arch::aarch64::int32x4_t,
    a3: std::arch::aarch64::int32x4_t,
) -> std::arch::aarch64::int32x4_t {
    use std::arch::aarch64::*;
    vpaddq_s32(vpaddq_s32(a0, a1), vpaddq_s32(a2, a3))
}

#[cfg(target_arch = "aarch64")]
#[inline]
unsafe fn prefetch_l1(ptr: *const u8) {
    core::arch::asm!(
        "prfm pldl1keep, [{ptr}]",
        ptr = in(reg) ptr,
        options(nostack, preserves_flags, readonly),
    );
}

/// Stack-allocated split-`i8` (`Q8_0` high byte + residual `i8` low byte =
/// 15-bit precision) rotated query buffer for 32-element `Q4_0` NEON `sdot` /
/// `x86_64` VNNI+AVX2 FlashAttention (`< 5e-6` parity with `f32` dot products).
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64", test))]
#[repr(C, align(32))]
#[allow(dead_code)]
struct QueryQ15Block32 {
    q_hi: [i8; STACK_HEAD_SCRATCH_CAP],
    q_lo: [i8; STACK_HEAD_SCRATCH_CAP],
    scales_lo: [f32; STACK_HEAD_SCRATCH_CAP / QK_Q4_0],
    sum_hi: [i32; STACK_HEAD_SCRATCH_CAP / QK_Q4_0],
    sum_lo: [i32; STACK_HEAD_SCRATCH_CAP / QK_Q4_0],
    n_blocks: usize,
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64", test))]
impl QueryQ15Block32 {
    #[inline]
    fn from_f32_slice(q_rot: &[f32]) -> Self {
        let n_blocks = q_rot.len() / QK_Q4_0;
        let mut q_hi = [0i8; STACK_HEAD_SCRATCH_CAP];
        let mut q_lo = [0i8; STACK_HEAD_SCRATCH_CAP];
        let mut scales_lo = [0.0f32; STACK_HEAD_SCRATCH_CAP / QK_Q4_0];
        let mut sum_hi = [0i32; STACK_HEAD_SCRATCH_CAP / QK_Q4_0];
        let mut sum_lo = [0i32; STACK_HEAD_SCRATCH_CAP / QK_Q4_0];

        for (b, scale_slot) in scales_lo.iter_mut().enumerate().take(n_blocks) {
            let base = b * QK_Q4_0;
            let src = &q_rot[base..base + QK_Q4_0];
            let amax = src.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
            if amax == 0.0 || !amax.is_finite() {
                continue;
            }
            let d_hi = amax / 127.0;
            let inv_d_hi = 1.0 / d_hi;
            let d_lo = d_hi * (1.0 / 256.0);
            let inv_d_lo = 1.0 / d_lo;
            *scale_slot = d_lo;
            let mut s_hi = 0i32;
            let mut s_lo = 0i32;
            for i in 0..QK_Q4_0 {
                let v = src[i];
                let hi = (v * inv_d_hi).round().clamp(-127.0, 127.0) as i8;
                let rem = v - f32::from(hi) * d_hi;
                let lo = (rem * inv_d_lo).round().clamp(-127.0, 127.0) as i8;
                q_hi[base + i] = hi;
                q_lo[base + i] = lo;
                s_hi += i32::from(hi);
                s_lo += i32::from(lo);
            }
            sum_hi[b] = s_hi;
            sum_lo[b] = s_lo;
        }

        Self {
            q_hi,
            q_lo,
            scales_lo,
            sum_hi,
            sum_lo,
            n_blocks,
        }
    }
}

/// 4-token-unrolled ARM64 NEON `sdot` Q·K kernel for packed `Q4_0` keys
/// against a pre-quantized split-`i8` query vector.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn dot4_q4_0_q15_neon_dotprod(k_ptrs: [*const u8; 4], q: &QueryQ15Block32) -> [f32; 4] {
    use std::arch::aarch64::*;
    let mask_0f = vdupq_n_u8(0x0f);
    let eight = vdupq_n_s8(8);
    let zero = vdupq_n_s32(0);
    let mut vtotal = vdupq_n_f32(0.0);

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q4_0;
        let xh0 = vld1q_s8(qh_base.add(q_off));
        let xh1 = vld1q_s8(qh_base.add(q_off + 16));
        let xl0 = vld1q_s8(ql_base.add(q_off));
        let xl1 = vld1q_s8(ql_base.add(q_off + 16));

        let boff = b * BYTES_Q4_0;
        let mut d_k_bits = [0u16; 4];
        let mut ahi = [zero; 4];
        let mut alo = [zero; 4];

        for t in 0..4 {
            let kp = k_ptrs[t].add(boff);
            d_k_bits[t] = u16::from_le_bytes([*kp, *kp.add(1)]);
            let raw = vld1q_u8(kp.add(2));
            let lo = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask_0f)), eight);
            let hi = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight);
            ahi[t] = neon_sdot_s32(neon_sdot_s32(zero, lo, xh0), hi, xh1);
            alo[t] = neon_sdot_s32(neon_sdot_s32(zero, lo, xl0), hi, xl1);
        }

        let sums_hi = neon_hsum_4x_s32(ahi[0], ahi[1], ahi[2], ahi[3]);
        let sums_lo = neon_hsum_4x_s32(alo[0], alo[1], alo[2], alo[3]);
        let sums = vaddq_s32(vshlq_n_s32::<8>(sums_hi), sums_lo);
        let vd_k = neon_f16x4_to_f32x4(d_k_bits);
        let vscale = vmulq_n_f32(vd_k, *q.scales_lo.get_unchecked(b));
        vtotal = vfmaq_f32(vtotal, vcvtq_f32_s32(sums), vscale);
    }

    let mut out = [0.0f32; 4];
    vst1q_f32(out.as_mut_ptr(), vtotal);
    out
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn dot1_q4_0_q15_neon_dotprod(k_ptr: *const u8, q: &QueryQ15Block32) -> f32 {
    use std::arch::aarch64::*;
    let mask_0f = vdupq_n_u8(0x0f);
    let eight = vdupq_n_s8(8);
    let zero = vdupq_n_s32(0);
    let mut total = 0.0f32;

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q4_0;
        let xh0 = vld1q_s8(qh_base.add(q_off));
        let xh1 = vld1q_s8(qh_base.add(q_off + 16));
        let xl0 = vld1q_s8(ql_base.add(q_off));
        let xl1 = vld1q_s8(ql_base.add(q_off + 16));

        let kp = k_ptr.add(b * BYTES_Q4_0);
        let d_k = neon_f16_to_f32(u16::from_le_bytes([*kp, *kp.add(1)]));
        let raw = vld1q_u8(kp.add(2));
        let lo = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask_0f)), eight);
        let hi = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight);

        let sum_hi = vaddvq_s32(neon_sdot_s32(neon_sdot_s32(zero, lo, xh0), hi, xh1));
        let sum_lo = vaddvq_s32(neon_sdot_s32(neon_sdot_s32(zero, lo, xl0), hi, xl1));
        let sum = (sum_hi << 8) + sum_lo;
        total += (sum as f32) * (d_k * *q.scales_lo.get_unchecked(b));
    }
    total
}

/// 4-token-unrolled ARM64 NEON `sdot` Q·K kernel for packed `Q8_0` keys
/// against a pre-quantized split-`i8` (15-bit) query vector.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn dot4_q8_0_q15_neon_dotprod(k_ptrs: [*const u8; 4], q: &QueryQ15Block32) -> [f32; 4] {
    use std::arch::aarch64::*;
    let zero = vdupq_n_s32(0);
    let mut vtotal = vdupq_n_f32(0.0);

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q8_0;
        let xh0 = vld1q_s8(qh_base.add(q_off));
        let xh1 = vld1q_s8(qh_base.add(q_off + 16));
        let xl0 = vld1q_s8(ql_base.add(q_off));
        let xl1 = vld1q_s8(ql_base.add(q_off + 16));

        let boff = b * BYTES_Q8_0;
        let mut d_k_bits = [0u16; 4];
        let mut ahi = [zero; 4];
        let mut alo = [zero; 4];

        for t in 0..4 {
            let kp = k_ptrs[t].add(boff);
            d_k_bits[t] = u16::from_le_bytes([*kp, *kp.add(1)]);
            let k0 = vld1q_s8(kp.add(2) as *const i8);
            let k1 = vld1q_s8(kp.add(18) as *const i8);
            ahi[t] = neon_sdot_s32(neon_sdot_s32(zero, k0, xh0), k1, xh1);
            alo[t] = neon_sdot_s32(neon_sdot_s32(zero, k0, xl0), k1, xl1);
        }

        let sums_hi = neon_hsum_4x_s32(ahi[0], ahi[1], ahi[2], ahi[3]);
        let sums_lo = neon_hsum_4x_s32(alo[0], alo[1], alo[2], alo[3]);
        let sums = vaddq_s32(vshlq_n_s32::<8>(sums_hi), sums_lo);
        let vd_k = neon_f16x4_to_f32x4(d_k_bits);
        let vscale = vmulq_n_f32(vd_k, *q.scales_lo.get_unchecked(b));
        vtotal = vfmaq_f32(vtotal, vcvtq_f32_s32(sums), vscale);
    }

    let mut out = [0.0f32; 4];
    vst1q_f32(out.as_mut_ptr(), vtotal);
    out
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn dot1_q8_0_q15_neon_dotprod(k_ptr: *const u8, q: &QueryQ15Block32) -> f32 {
    use std::arch::aarch64::*;
    let zero = vdupq_n_s32(0);
    let mut total = 0.0f32;

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q8_0;
        let xh0 = vld1q_s8(qh_base.add(q_off));
        let xh1 = vld1q_s8(qh_base.add(q_off + 16));
        let xl0 = vld1q_s8(ql_base.add(q_off));
        let xl1 = vld1q_s8(ql_base.add(q_off + 16));

        let kp = k_ptr.add(b * BYTES_Q8_0);
        let d_k = neon_f16_to_f32(u16::from_le_bytes([*kp, *kp.add(1)]));
        let k0 = vld1q_s8(kp.add(2) as *const i8);
        let k1 = vld1q_s8(kp.add(18) as *const i8);

        let sum_hi = vaddvq_s32(neon_sdot_s32(neon_sdot_s32(zero, k0, xh0), k1, xh1));
        let sum_lo = vaddvq_s32(neon_sdot_s32(neon_sdot_s32(zero, k0, xl0), k1, xl1));
        let sum = (sum_hi << 8) + sum_lo;
        total += (sum as f32) * (d_k * *q.scales_lo.get_unchecked(b));
    }
    total
}

/// Fused GQA-4 × 4-token ARM64 NEON `sdot` Q·K kernel for packed `Q4_0` keys.
/// Loads and unpacks each 4-token `Q4_0` block ONCE into registers and dots
/// against all 4 query heads sharing the same KV head (4× less K DRAM traffic).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn dot4x4_q4_0_q15_neon_dotprod(
    k_ptrs: [*const u8; 4],
    qs: &[QueryQ15Block32; 4],
) -> [[f32; 4]; 4] {
    use std::arch::aarch64::*;
    let mask_0f = vdupq_n_u8(0x0f);
    let eight = vdupq_n_s8(8);
    let zero = vdupq_n_s32(0);
    let mut vtotal = [vdupq_n_f32(0.0); 4];
    let n_blocks = qs[0].n_blocks;

    for b in 0..n_blocks {
        let boff = b * BYTES_Q4_0;
        let mut d_k_bits = [0u16; 4];
        let mut lo = [vdupq_n_s8(0); 4];
        let mut hi = [vdupq_n_s8(0); 4];
        for t in 0..4 {
            let kp = k_ptrs[t].add(boff);
            d_k_bits[t] = u16::from_le_bytes([*kp, *kp.add(1)]);
            let raw = vld1q_u8(kp.add(2));
            lo[t] = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask_0f)), eight);
            hi[t] = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight);
        }
        let vd_k = neon_f16x4_to_f32x4(d_k_bits);
        let q_off = b * QK_Q4_0;

        for (qh, vt) in vtotal.iter_mut().enumerate() {
            let q = qs.get_unchecked(qh);
            let qh_base = q.q_hi.as_ptr();
            let ql_base = q.q_lo.as_ptr();
            let xh0 = vld1q_s8(qh_base.add(q_off));
            let xh1 = vld1q_s8(qh_base.add(q_off + 16));
            let xl0 = vld1q_s8(ql_base.add(q_off));
            let xl1 = vld1q_s8(ql_base.add(q_off + 16));

            let ahi0 = neon_sdot_s32(neon_sdot_s32(zero, lo[0], xh0), hi[0], xh1);
            let ahi1 = neon_sdot_s32(neon_sdot_s32(zero, lo[1], xh0), hi[1], xh1);
            let ahi2 = neon_sdot_s32(neon_sdot_s32(zero, lo[2], xh0), hi[2], xh1);
            let ahi3 = neon_sdot_s32(neon_sdot_s32(zero, lo[3], xh0), hi[3], xh1);

            let alo0 = neon_sdot_s32(neon_sdot_s32(zero, lo[0], xl0), hi[0], xl1);
            let alo1 = neon_sdot_s32(neon_sdot_s32(zero, lo[1], xl0), hi[1], xl1);
            let alo2 = neon_sdot_s32(neon_sdot_s32(zero, lo[2], xl0), hi[2], xl1);
            let alo3 = neon_sdot_s32(neon_sdot_s32(zero, lo[3], xl0), hi[3], xl1);

            let sums_hi = neon_hsum_4x_s32(ahi0, ahi1, ahi2, ahi3);
            let sums_lo = neon_hsum_4x_s32(alo0, alo1, alo2, alo3);
            let sums = vaddq_s32(vshlq_n_s32::<8>(sums_hi), sums_lo);
            let vscale = vmulq_n_f32(vd_k, *q.scales_lo.get_unchecked(b));
            *vt = vfmaq_f32(*vt, vcvtq_f32_s32(sums), vscale);
        }
    }

    let mut out = [[0.0f32; 4]; 4];
    for qh in 0..4 {
        vst1q_f32(out[qh].as_mut_ptr(), vtotal[qh]);
    }
    out
}

/// Fused GQA-4 × 4-token ARM64 NEON `sdot` Q·K kernel for packed `Q8_0` keys.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn dot4x4_q8_0_q15_neon_dotprod(
    k_ptrs: [*const u8; 4],
    qs: &[QueryQ15Block32; 4],
) -> [[f32; 4]; 4] {
    use std::arch::aarch64::*;
    let zero = vdupq_n_s32(0);
    let mut vtotal = [vdupq_n_f32(0.0); 4];
    let n_blocks = qs[0].n_blocks;

    for b in 0..n_blocks {
        let boff = b * BYTES_Q8_0;
        let mut d_k_bits = [0u16; 4];
        let mut k0 = [vdupq_n_s8(0); 4];
        let mut k1 = [vdupq_n_s8(0); 4];
        for t in 0..4 {
            let kp = k_ptrs[t].add(boff);
            d_k_bits[t] = u16::from_le_bytes([*kp, *kp.add(1)]);
            k0[t] = vld1q_s8(kp.add(2) as *const i8);
            k1[t] = vld1q_s8(kp.add(18) as *const i8);
        }
        let vd_k = neon_f16x4_to_f32x4(d_k_bits);
        let q_off = b * QK_Q8_0;

        for (qh, vt) in vtotal.iter_mut().enumerate() {
            let q = qs.get_unchecked(qh);
            let qh_base = q.q_hi.as_ptr();
            let ql_base = q.q_lo.as_ptr();
            let xh0 = vld1q_s8(qh_base.add(q_off));
            let xh1 = vld1q_s8(qh_base.add(q_off + 16));
            let xl0 = vld1q_s8(ql_base.add(q_off));
            let xl1 = vld1q_s8(ql_base.add(q_off + 16));

            let ahi0 = neon_sdot_s32(neon_sdot_s32(zero, k0[0], xh0), k1[0], xh1);
            let ahi1 = neon_sdot_s32(neon_sdot_s32(zero, k0[1], xh0), k1[1], xh1);
            let ahi2 = neon_sdot_s32(neon_sdot_s32(zero, k0[2], xh0), k1[2], xh1);
            let ahi3 = neon_sdot_s32(neon_sdot_s32(zero, k0[3], xh0), k1[3], xh1);

            let alo0 = neon_sdot_s32(neon_sdot_s32(zero, k0[0], xl0), k1[0], xl1);
            let alo1 = neon_sdot_s32(neon_sdot_s32(zero, k0[1], xl0), k1[1], xl1);
            let alo2 = neon_sdot_s32(neon_sdot_s32(zero, k0[2], xl0), k1[2], xl1);
            let alo3 = neon_sdot_s32(neon_sdot_s32(zero, k0[3], xl0), k1[3], xl1);

            let sums_hi = neon_hsum_4x_s32(ahi0, ahi1, ahi2, ahi3);
            let sums_lo = neon_hsum_4x_s32(alo0, alo1, alo2, alo3);
            let sums = vaddq_s32(vshlq_n_s32::<8>(sums_hi), sums_lo);
            let vscale = vmulq_n_f32(vd_k, *q.scales_lo.get_unchecked(b));
            *vt = vfmaq_f32(*vt, vcvtq_f32_s32(sums), vscale);
        }
    }

    let mut out = [[0.0f32; 4]; 4];
    for qh in 0..4 {
        vst1q_f32(out[qh].as_mut_ptr(), vtotal[qh]);
    }
    out
}

/// Fused softmax output rescaling (`out *= alpha`) plus 4-token `Q8_0` Value
/// accumulation in NEON registers.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn axpy4_q8_0_f32_neon(
    v_ptrs: [*const u8; 4],
    alpha: f32,
    weights: [f32; 4],
    out: &mut [f32],
    n_blocks: usize,
) {
    use std::arch::aarch64::*;
    let o_base = out.as_mut_ptr();

    for b in 0..n_blocks {
        let op = o_base.add(b * QK_Q8_0);
        let (mut o0, mut o1, mut o2, mut o3, mut o4, mut o5, mut o6, mut o7) = if alpha == 0.0 {
            let z = vdupq_n_f32(0.0);
            (z, z, z, z, z, z, z, z)
        } else if alpha == 1.0 {
            (
                vld1q_f32(op),
                vld1q_f32(op.add(4)),
                vld1q_f32(op.add(8)),
                vld1q_f32(op.add(12)),
                vld1q_f32(op.add(16)),
                vld1q_f32(op.add(20)),
                vld1q_f32(op.add(24)),
                vld1q_f32(op.add(28)),
            )
        } else {
            let va = vdupq_n_f32(alpha);
            (
                vmulq_f32(vld1q_f32(op), va),
                vmulq_f32(vld1q_f32(op.add(4)), va),
                vmulq_f32(vld1q_f32(op.add(8)), va),
                vmulq_f32(vld1q_f32(op.add(12)), va),
                vmulq_f32(vld1q_f32(op.add(16)), va),
                vmulq_f32(vld1q_f32(op.add(20)), va),
                vmulq_f32(vld1q_f32(op.add(24)), va),
                vmulq_f32(vld1q_f32(op.add(28)), va),
            )
        };

        let boff = b * BYTES_Q8_0;
        for t in 0..4 {
            let wt = weights[t];
            if wt <= 0.0 {
                continue;
            }
            let vp = v_ptrs[t].add(boff);
            let wd = vdupq_n_f32(wt * neon_f16_to_f32(u16::from_le_bytes([*vp, *vp.add(1)])));
            let lo_s8 = vld1q_s8(vp.add(2) as *const i8);
            let hi_s8 = vld1q_s8(vp.add(18) as *const i8);

            let lo_01 = vmovl_s8(vget_low_s8(lo_s8));
            let lo_23 = vmovl_s8(vget_high_s8(lo_s8));
            let hi_01 = vmovl_s8(vget_low_s8(hi_s8));
            let hi_23 = vmovl_s8(vget_high_s8(hi_s8));

            o0 = vfmaq_f32(o0, vcvtq_f32_s32(vmovl_s16(vget_low_s16(lo_01))), wd);
            o1 = vfmaq_f32(o1, vcvtq_f32_s32(vmovl_s16(vget_high_s16(lo_01))), wd);
            o2 = vfmaq_f32(o2, vcvtq_f32_s32(vmovl_s16(vget_low_s16(lo_23))), wd);
            o3 = vfmaq_f32(o3, vcvtq_f32_s32(vmovl_s16(vget_high_s16(lo_23))), wd);
            o4 = vfmaq_f32(o4, vcvtq_f32_s32(vmovl_s16(vget_low_s16(hi_01))), wd);
            o5 = vfmaq_f32(o5, vcvtq_f32_s32(vmovl_s16(vget_high_s16(hi_01))), wd);
            o6 = vfmaq_f32(o6, vcvtq_f32_s32(vmovl_s16(vget_low_s16(hi_23))), wd);
            o7 = vfmaq_f32(o7, vcvtq_f32_s32(vmovl_s16(vget_high_s16(hi_23))), wd);
        }

        vst1q_f32(op, o0);
        vst1q_f32(op.add(4), o1);
        vst1q_f32(op.add(8), o2);
        vst1q_f32(op.add(12), o3);
        vst1q_f32(op.add(16), o4);
        vst1q_f32(op.add(20), o5);
        vst1q_f32(op.add(24), o6);
        vst1q_f32(op.add(28), o7);
    }
}

/// Stack-allocated split-`i8` (15-bit precision) rotated query buffer for
/// 64-element Gaussian Lloyd-Max `Q2_0` NEON `sdot` / `x86_64` VNNI+AVX2
/// FlashAttention.
#[cfg(any(target_arch = "aarch64", target_arch = "x86_64", test))]
#[repr(C, align(32))]
#[allow(dead_code)]
struct QueryQ15Block64 {
    q_hi: [i8; STACK_HEAD_SCRATCH_CAP],
    q_lo: [i8; STACK_HEAD_SCRATCH_CAP],
    scales_lo: [f32; STACK_HEAD_SCRATCH_CAP / QK_Q2_0],
    sum_hi: [i32; STACK_HEAD_SCRATCH_CAP / QK_Q2_0],
    sum_lo: [i32; STACK_HEAD_SCRATCH_CAP / QK_Q2_0],
    n_blocks: usize,
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64", test))]
impl QueryQ15Block64 {
    #[inline]
    fn from_f32_slice(q_rot: &[f32]) -> Self {
        let n_blocks = q_rot.len() / QK_Q2_0;
        let mut q_hi = [0i8; STACK_HEAD_SCRATCH_CAP];
        let mut q_lo = [0i8; STACK_HEAD_SCRATCH_CAP];
        let mut scales_lo = [0.0f32; STACK_HEAD_SCRATCH_CAP / QK_Q2_0];
        let mut sum_hi = [0i32; STACK_HEAD_SCRATCH_CAP / QK_Q2_0];
        let mut sum_lo = [0i32; STACK_HEAD_SCRATCH_CAP / QK_Q2_0];

        for (b, scale_slot) in scales_lo.iter_mut().enumerate().take(n_blocks) {
            let base = b * QK_Q2_0;
            let src = &q_rot[base..base + QK_Q2_0];
            let amax = src.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
            if amax == 0.0 || !amax.is_finite() {
                continue;
            }
            let d_hi = amax / 127.0;
            let inv_d_hi = 1.0 / d_hi;
            let d_lo = d_hi * (1.0 / 256.0);
            let inv_d_lo = 1.0 / d_lo;
            *scale_slot = d_lo;
            let mut s_hi = 0i32;
            let mut s_lo = 0i32;
            for i in 0..QK_Q2_0 {
                let v = src[i];
                let hi = (v * inv_d_hi).round().clamp(-127.0, 127.0) as i8;
                let rem = v - f32::from(hi) * d_hi;
                let lo = (rem * inv_d_lo).round().clamp(-127.0, 127.0) as i8;
                q_hi[base + i] = hi;
                q_lo[base + i] = lo;
                s_hi += i32::from(hi);
                s_lo += i32::from(lo);
            }
            sum_hi[b] = s_hi;
            sum_lo[b] = s_lo;
        }

        Self {
            q_hi,
            q_lo,
            scales_lo,
            sum_hi,
            sum_lo,
            n_blocks,
        }
    }
}

#[cfg(target_arch = "aarch64")]
const LLOYD_HI_SIGN_LUT: [i8; 16] = [-1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
#[cfg(target_arch = "aarch64")]
const LLOYD_LO_SIGN_LUT: [i8; 16] = [0, -1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
#[cfg(target_arch = "aarch64")]
const QJL_DUP_0: [u8; 16] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1];
#[cfg(target_arch = "aarch64")]
const QJL_DUP_1: [u8; 16] = [2, 2, 2, 2, 2, 2, 2, 2, 3, 3, 3, 3, 3, 3, 3, 3];
#[cfg(target_arch = "aarch64")]
const QJL_DUP_2: [u8; 16] = [4, 4, 4, 4, 4, 4, 4, 4, 5, 5, 5, 5, 5, 5, 5, 5];
#[cfg(target_arch = "aarch64")]
const QJL_DUP_3: [u8; 16] = [6, 6, 6, 6, 6, 6, 6, 6, 7, 7, 7, 7, 7, 7, 7, 7];
#[cfg(target_arch = "aarch64")]
const QJL_BIT_MASK: [u8; 16] = [1, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128];

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_turboquant_k3_f32_neon(
    k_bytes: &[u8],
    q1: &[f32],
    q2: &[f32],
    n_blocks: usize,
) -> f32 {
    use std::arch::aarch64::*;
    let centroids = vld1q_f32(LLOYD_MAX_Q2_CENTROIDS.as_ptr());
    let lut_u8 = vreinterpretq_u8_f32(centroids);
    let d0 = vld1q_u8(DUP4_IDX_0.as_ptr());
    let d1 = vld1q_u8(DUP4_IDX_1.as_ptr());
    let d2 = vld1q_u8(DUP4_IDX_2.as_ptr());
    let d3 = vld1q_u8(DUP4_IDX_3.as_ptr());
    let lane_off = vld1q_u8(F32_LANE_OFF.as_ptr());
    let mask_03 = vdupq_n_u8(0x03);

    let qjl_dups = [
        vld1q_u8(QJL_DUP_0.as_ptr()),
        vld1q_u8(QJL_DUP_1.as_ptr()),
        vld1q_u8(QJL_DUP_2.as_ptr()),
        vld1q_u8(QJL_DUP_3.as_ptr()),
    ];
    let bit_mask = vld1q_u8(QJL_BIT_MASK.as_ptr());
    let sign_bit = vdupq_n_u32(0x8000_0000);
    let z_zero = vdup_n_u8(0);

    let mut vtotal = vdupq_n_f32(0.0);
    let mut w_ptr = k_bytes.as_ptr();
    let mut a1_ptr = q1.as_ptr();
    let mut a2_ptr = q2.as_ptr();

    for _ in 0..n_blocks {
        let d = neon_f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw = vld1q_u8(w_ptr.add(2));
        let planes = [
            vshlq_n_u8::<2>(vandq_u8(raw, mask_03)),
            vshlq_n_u8::<2>(vandq_u8(vshrq_n_u8::<2>(raw), mask_03)),
            vshlq_n_u8::<2>(vandq_u8(vshrq_n_u8::<4>(raw), mask_03)),
            vshlq_n_u8::<2>(vshrq_n_u8::<6>(raw)),
        ];

        let mut acc0 = vdupq_n_f32(0.0);
        let mut acc1 = vdupq_n_f32(0.0);
        let mut acc2 = vdupq_n_f32(0.0);
        let mut acc3 = vdupq_n_f32(0.0);

        for (p, &c_x4) in planes.iter().enumerate() {
            let ap = a1_ptr.add(p * 16);
            let f0 =
                vreinterpretq_f32_u8(vqtbl1q_u8(lut_u8, vorrq_u8(vqtbl1q_u8(c_x4, d0), lane_off)));
            let f1 =
                vreinterpretq_f32_u8(vqtbl1q_u8(lut_u8, vorrq_u8(vqtbl1q_u8(c_x4, d1), lane_off)));
            let f2 =
                vreinterpretq_f32_u8(vqtbl1q_u8(lut_u8, vorrq_u8(vqtbl1q_u8(c_x4, d2), lane_off)));
            let f3 =
                vreinterpretq_f32_u8(vqtbl1q_u8(lut_u8, vorrq_u8(vqtbl1q_u8(c_x4, d3), lane_off)));
            acc0 = vfmaq_f32(acc0, f0, vld1q_f32(ap));
            acc1 = vfmaq_f32(acc1, f1, vld1q_f32(ap.add(4)));
            acc2 = vfmaq_f32(acc2, f2, vld1q_f32(ap.add(8)));
            acc3 = vfmaq_f32(acc3, f3, vld1q_f32(ap.add(12)));
        }

        let mse_vec = vaddq_f32(vaddq_f32(acc0, acc1), vaddq_f32(acc2, acc3));
        vtotal = vfmaq_f32(vtotal, mse_vec, vdupq_n_f32(d));

        let gamma = neon_f16_to_f32(u16::from_le_bytes([*w_ptr.add(18), *w_ptr.add(19)]));
        if gamma != 0.0 && gamma.is_finite() {
            let z16 = vcombine_u8(vld1_u8(w_ptr.add(20)), z_zero);
            let mut qacc0 = vdupq_n_f32(0.0);
            let mut qacc1 = vdupq_n_f32(0.0);
            let mut qacc2 = vdupq_n_f32(0.0);
            let mut qacc3 = vdupq_n_f32(0.0);
            for (p, &qdup) in qjl_dups.iter().enumerate() {
                let ap = a2_ptr.add(p * 16);
                // Invert test: 0xFF where bit==0 (negate f32 via sign-bit XOR).
                let neg_mask = vmvnq_u8(vtstq_u8(vqtbl1q_u8(z16, qdup), bit_mask));
                let m0 = vandq_u32(vreinterpretq_u32_u8(vqtbl1q_u8(neg_mask, d0)), sign_bit);
                let m1 = vandq_u32(vreinterpretq_u32_u8(vqtbl1q_u8(neg_mask, d1)), sign_bit);
                let m2 = vandq_u32(vreinterpretq_u32_u8(vqtbl1q_u8(neg_mask, d2)), sign_bit);
                let m3 = vandq_u32(vreinterpretq_u32_u8(vqtbl1q_u8(neg_mask, d3)), sign_bit);
                qacc0 = vaddq_f32(
                    qacc0,
                    vreinterpretq_f32_u32(veorq_u32(vreinterpretq_u32_f32(vld1q_f32(ap)), m0)),
                );
                qacc1 = vaddq_f32(
                    qacc1,
                    vreinterpretq_f32_u32(veorq_u32(
                        vreinterpretq_u32_f32(vld1q_f32(ap.add(4))),
                        m1,
                    )),
                );
                qacc2 = vaddq_f32(
                    qacc2,
                    vreinterpretq_f32_u32(veorq_u32(
                        vreinterpretq_u32_f32(vld1q_f32(ap.add(8))),
                        m2,
                    )),
                );
                qacc3 = vaddq_f32(
                    qacc3,
                    vreinterpretq_f32_u32(veorq_u32(
                        vreinterpretq_u32_f32(vld1q_f32(ap.add(12))),
                        m3,
                    )),
                );
            }
            let qjl_vec = vaddq_f32(vaddq_f32(qacc0, qacc1), vaddq_f32(qacc2, qacc3));
            vtotal = vfmaq_f32(
                vtotal,
                qjl_vec,
                vdupq_n_f32(TURBOQUANT_QJL_SCALE_64 * gamma),
            );
        }

        w_ptr = w_ptr.add(BYTES_TURBOQUANT_K3_0);
        a1_ptr = a1_ptr.add(QK_Q2_0);
        a2_ptr = a2_ptr.add(QK_Q2_0);
    }
    vaddvq_f32(vtotal)
}

/// 4-token-unrolled ARM64 NEON `sdot` Q·K kernel for packed TurboQuant+QJL
/// 28-byte Key blocks (2-bit Gaussian Lloyd-Max MSE + 1-bit unbiased QJL
/// residual projection).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn dot4_turboquant_k3_q15_neon_dotprod(
    k_ptrs: [*const u8; 4],
    q1: &QueryQ15Block64,
    q2: &QueryQ15Block64,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let mask_03 = vdupq_n_u8(0x03);
    let lut_hi = vld1q_s8(LLOYD_HI_SIGN_LUT.as_ptr());
    let lut_lo = vld1q_s8(LLOYD_LO_SIGN_LUT.as_ptr());
    let qjl_dups = [
        vld1q_u8(QJL_DUP_0.as_ptr()),
        vld1q_u8(QJL_DUP_1.as_ptr()),
        vld1q_u8(QJL_DUP_2.as_ptr()),
        vld1q_u8(QJL_DUP_3.as_ptr()),
    ];
    let bit_mask = vld1q_u8(QJL_BIT_MASK.as_ptr());
    let plus1 = vdupq_n_s8(1);
    let minus1 = vdupq_n_s8(-1);
    let z_zero = vdup_n_u8(0);
    let zero = vdupq_n_s32(0);
    let c_hi = vdupq_n_f32(LLOYD_MAX_Q2_CENTROIDS[3]);
    let c_lo = vdupq_n_f32(LLOYD_MAX_Q2_CENTROIDS[2]);
    let mut vtotal = vdupq_n_f32(0.0);

    let q1h_base = q1.q_hi.as_ptr();
    let q1l_base = q1.q_lo.as_ptr();
    let q2h_base = q2.q_hi.as_ptr();
    let q2l_base = q2.q_lo.as_ptr();

    for b in 0..q1.n_blocks {
        let q_off = b * QK_Q2_0;
        let x1h = [
            vld1q_s8(q1h_base.add(q_off)),
            vld1q_s8(q1h_base.add(q_off + 16)),
            vld1q_s8(q1h_base.add(q_off + 32)),
            vld1q_s8(q1h_base.add(q_off + 48)),
        ];
        let x1l = [
            vld1q_s8(q1l_base.add(q_off)),
            vld1q_s8(q1l_base.add(q_off + 16)),
            vld1q_s8(q1l_base.add(q_off + 32)),
            vld1q_s8(q1l_base.add(q_off + 48)),
        ];
        let x2h = [
            vld1q_s8(q2h_base.add(q_off)),
            vld1q_s8(q2h_base.add(q_off + 16)),
            vld1q_s8(q2h_base.add(q_off + 32)),
            vld1q_s8(q2h_base.add(q_off + 48)),
        ];
        let x2l = [
            vld1q_s8(q2l_base.add(q_off)),
            vld1q_s8(q2l_base.add(q_off + 16)),
            vld1q_s8(q2l_base.add(q_off + 32)),
            vld1q_s8(q2l_base.add(q_off + 48)),
        ];

        let boff = b * BYTES_TURBOQUANT_K3_0;
        let mut d_k_bits = [0u16; 4];
        let mut gamma_k_bits = [0u16; 4];
        let mut acc_h_qh = [zero; 4];
        let mut acc_h_ql = [zero; 4];
        let mut acc_l_qh = [zero; 4];
        let mut acc_l_ql = [zero; 4];
        let mut acc_q_qh = [zero; 4];
        let mut acc_q_ql = [zero; 4];

        for t in 0..4 {
            let kp = k_ptrs[t].add(boff);
            d_k_bits[t] = u16::from_le_bytes([*kp, *kp.add(1)]);
            gamma_k_bits[t] = u16::from_le_bytes([*kp.add(18), *kp.add(19)]);

            let raw = vld1q_u8(kp.add(2));
            let planes = [
                vandq_u8(raw, mask_03),
                vandq_u8(vshrq_n_u8::<2>(raw), mask_03),
                vandq_u8(vshrq_n_u8::<4>(raw), mask_03),
                vshrq_n_u8::<6>(raw),
            ];
            let z16 = vcombine_u8(vld1_u8(kp.add(20)), z_zero);

            let mut ah_qh = zero;
            let mut ah_ql = zero;
            let mut al_qh = zero;
            let mut al_ql = zero;
            let mut aq_qh = zero;
            let mut aq_ql = zero;

            for p in 0..4 {
                let wh = vqtbl1q_s8(lut_hi, planes[p]);
                let wl = vqtbl1q_s8(lut_lo, planes[p]);
                ah_qh = neon_sdot_s32(ah_qh, wh, x1h[p]);
                ah_ql = neon_sdot_s32(ah_ql, wh, x1l[p]);
                al_qh = neon_sdot_s32(al_qh, wl, x1h[p]);
                al_ql = neon_sdot_s32(al_ql, wl, x1l[p]);

                let qjl_signs = vbslq_s8(
                    vtstq_u8(vqtbl1q_u8(z16, qjl_dups[p]), bit_mask),
                    plus1,
                    minus1,
                );
                aq_qh = neon_sdot_s32(aq_qh, qjl_signs, x2h[p]);
                aq_ql = neon_sdot_s32(aq_ql, qjl_signs, x2l[p]);
            }

            acc_h_qh[t] = ah_qh;
            acc_h_ql[t] = ah_ql;
            acc_l_qh[t] = al_qh;
            acc_l_ql[t] = al_ql;
            acc_q_qh[t] = aq_qh;
            acc_q_ql[t] = aq_ql;
        }

        let sh_qh = neon_hsum_4x_s32(acc_h_qh[0], acc_h_qh[1], acc_h_qh[2], acc_h_qh[3]);
        let sh_ql = neon_hsum_4x_s32(acc_h_ql[0], acc_h_ql[1], acc_h_ql[2], acc_h_ql[3]);
        let sl_qh = neon_hsum_4x_s32(acc_l_qh[0], acc_l_qh[1], acc_l_qh[2], acc_l_qh[3]);
        let sl_ql = neon_hsum_4x_s32(acc_l_ql[0], acc_l_ql[1], acc_l_ql[2], acc_l_ql[3]);

        let sum_h = vcvtq_f32_s32(vaddq_s32(vshlq_n_s32::<8>(sh_qh), sh_ql));
        let sum_l = vcvtq_f32_s32(vaddq_s32(vshlq_n_s32::<8>(sl_qh), sl_ql));
        let mse_dot = vfmaq_f32(vmulq_f32(sum_h, c_hi), sum_l, c_lo);
        let vd_k = neon_f16x4_to_f32x4(d_k_bits);
        let vmse_scale = vmulq_n_f32(vd_k, *q1.scales_lo.get_unchecked(b));
        vtotal = vfmaq_f32(vtotal, mse_dot, vmse_scale);

        let sq_qh = neon_hsum_4x_s32(acc_q_qh[0], acc_q_qh[1], acc_q_qh[2], acc_q_qh[3]);
        let sq_ql = neon_hsum_4x_s32(acc_q_ql[0], acc_q_ql[1], acc_q_ql[2], acc_q_ql[3]);
        let sum_q = vcvtq_f32_s32(vaddq_s32(vshlq_n_s32::<8>(sq_qh), sq_ql));
        let vgamma_k = neon_f16x4_to_f32x4(gamma_k_bits);
        let vqjl_scale = vmulq_n_f32(
            vgamma_k,
            TURBOQUANT_QJL_SCALE_64 * *q2.scales_lo.get_unchecked(b),
        );
        vtotal = vfmaq_f32(vtotal, sum_q, vqjl_scale);
    }

    let mut out = [0.0f32; 4];
    vst1q_f32(out.as_mut_ptr(), vtotal);
    out
}

/// Fused GQA-4 × 4-token ARM64 NEON `sdot` Q·K kernel for `TurboQuantK3V2` keys.
/// Unpacks each 64-element 2-bit Lloyd plane + 1-bit QJL sign mask ONCE into
/// NEON registers and dots against all 4 query heads sharing the same KV head.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn dot4x4_turboquant_k3_q15_neon_dotprod(
    k_ptrs: [*const u8; 4],
    q1s: &[QueryQ15Block64; 4],
    q2s: &[QueryQ15Block64; 4],
) -> [[f32; 4]; 4] {
    use std::arch::aarch64::*;
    let mask_03 = vdupq_n_u8(0x03);
    let lut_hi = vld1q_s8(LLOYD_HI_SIGN_LUT.as_ptr());
    let lut_lo = vld1q_s8(LLOYD_LO_SIGN_LUT.as_ptr());
    let qjl_dups = [
        vld1q_u8(QJL_DUP_0.as_ptr()),
        vld1q_u8(QJL_DUP_1.as_ptr()),
        vld1q_u8(QJL_DUP_2.as_ptr()),
        vld1q_u8(QJL_DUP_3.as_ptr()),
    ];
    let bit_mask = vld1q_u8(QJL_BIT_MASK.as_ptr());
    let plus1 = vdupq_n_s8(1);
    let minus1 = vdupq_n_s8(-1);
    let z_zero = vdup_n_u8(0);
    let zero = vdupq_n_s32(0);
    let c_hi = vdupq_n_f32(LLOYD_MAX_Q2_CENTROIDS[3]);
    let c_lo = vdupq_n_f32(LLOYD_MAX_Q2_CENTROIDS[2]);
    let mut vtotal = [vdupq_n_f32(0.0); 4];
    let n_blocks = q1s[0].n_blocks;

    for b in 0..n_blocks {
        let boff = b * BYTES_TURBOQUANT_K3_0;
        let mut d_k_bits = [0u16; 4];
        let mut gamma_k_bits = [0u16; 4];
        let mut wh = [[vdupq_n_s8(0); 4]; 4];
        let mut wl = [[vdupq_n_s8(0); 4]; 4];
        let mut qs = [[vdupq_n_s8(0); 4]; 4];
        for t in 0..4 {
            let kp = k_ptrs[t].add(boff);
            d_k_bits[t] = u16::from_le_bytes([*kp, *kp.add(1)]);
            gamma_k_bits[t] = u16::from_le_bytes([*kp.add(18), *kp.add(19)]);
            let raw = vld1q_u8(kp.add(2));
            let planes = [
                vandq_u8(raw, mask_03),
                vandq_u8(vshrq_n_u8::<2>(raw), mask_03),
                vandq_u8(vshrq_n_u8::<4>(raw), mask_03),
                vshrq_n_u8::<6>(raw),
            ];
            let z16 = vcombine_u8(vld1_u8(kp.add(20)), z_zero);
            for p in 0..4 {
                wh[t][p] = vqtbl1q_s8(lut_hi, planes[p]);
                wl[t][p] = vqtbl1q_s8(lut_lo, planes[p]);
                qs[t][p] = vbslq_s8(
                    vtstq_u8(vqtbl1q_u8(z16, qjl_dups[p]), bit_mask),
                    plus1,
                    minus1,
                );
            }
        }
        let vd_k = neon_f16x4_to_f32x4(d_k_bits);
        let vgamma_k = neon_f16x4_to_f32x4(gamma_k_bits);
        let q_off = b * QK_Q2_0;

        for (qh, vt) in vtotal.iter_mut().enumerate() {
            let q1 = q1s.get_unchecked(qh);
            let q2 = q2s.get_unchecked(qh);
            let q1h_base = q1.q_hi.as_ptr();
            let q1l_base = q1.q_lo.as_ptr();
            let q2h_base = q2.q_hi.as_ptr();
            let q2l_base = q2.q_lo.as_ptr();
            let x1h = [
                vld1q_s8(q1h_base.add(q_off)),
                vld1q_s8(q1h_base.add(q_off + 16)),
                vld1q_s8(q1h_base.add(q_off + 32)),
                vld1q_s8(q1h_base.add(q_off + 48)),
            ];
            let x1l = [
                vld1q_s8(q1l_base.add(q_off)),
                vld1q_s8(q1l_base.add(q_off + 16)),
                vld1q_s8(q1l_base.add(q_off + 32)),
                vld1q_s8(q1l_base.add(q_off + 48)),
            ];
            let x2h = [
                vld1q_s8(q2h_base.add(q_off)),
                vld1q_s8(q2h_base.add(q_off + 16)),
                vld1q_s8(q2h_base.add(q_off + 32)),
                vld1q_s8(q2h_base.add(q_off + 48)),
            ];
            let x2l = [
                vld1q_s8(q2l_base.add(q_off)),
                vld1q_s8(q2l_base.add(q_off + 16)),
                vld1q_s8(q2l_base.add(q_off + 32)),
                vld1q_s8(q2l_base.add(q_off + 48)),
            ];

            let mut acc_h_qh = [zero; 4];
            let mut acc_h_ql = [zero; 4];
            let mut acc_l_qh = [zero; 4];
            let mut acc_l_ql = [zero; 4];
            let mut acc_q_qh = [zero; 4];
            let mut acc_q_ql = [zero; 4];
            for t in 0..4 {
                let mut ah_qh = zero;
                let mut ah_ql = zero;
                let mut al_qh = zero;
                let mut al_ql = zero;
                let mut aq_qh = zero;
                let mut aq_ql = zero;
                for p in 0..4 {
                    ah_qh = neon_sdot_s32(ah_qh, wh[t][p], x1h[p]);
                    ah_ql = neon_sdot_s32(ah_ql, wh[t][p], x1l[p]);
                    al_qh = neon_sdot_s32(al_qh, wl[t][p], x1h[p]);
                    al_ql = neon_sdot_s32(al_ql, wl[t][p], x1l[p]);
                    aq_qh = neon_sdot_s32(aq_qh, qs[t][p], x2h[p]);
                    aq_ql = neon_sdot_s32(aq_ql, qs[t][p], x2l[p]);
                }
                acc_h_qh[t] = ah_qh;
                acc_h_ql[t] = ah_ql;
                acc_l_qh[t] = al_qh;
                acc_l_ql[t] = al_ql;
                acc_q_qh[t] = aq_qh;
                acc_q_ql[t] = aq_ql;
            }

            let sh_qh = neon_hsum_4x_s32(acc_h_qh[0], acc_h_qh[1], acc_h_qh[2], acc_h_qh[3]);
            let sh_ql = neon_hsum_4x_s32(acc_h_ql[0], acc_h_ql[1], acc_h_ql[2], acc_h_ql[3]);
            let sl_qh = neon_hsum_4x_s32(acc_l_qh[0], acc_l_qh[1], acc_l_qh[2], acc_l_qh[3]);
            let sl_ql = neon_hsum_4x_s32(acc_l_ql[0], acc_l_ql[1], acc_l_ql[2], acc_l_ql[3]);
            let sum_h = vcvtq_f32_s32(vaddq_s32(vshlq_n_s32::<8>(sh_qh), sh_ql));
            let sum_l = vcvtq_f32_s32(vaddq_s32(vshlq_n_s32::<8>(sl_qh), sl_ql));
            let mse_dot = vfmaq_f32(vmulq_f32(sum_h, c_hi), sum_l, c_lo);
            let vmse_scale = vmulq_n_f32(vd_k, *q1.scales_lo.get_unchecked(b));
            *vt = vfmaq_f32(*vt, mse_dot, vmse_scale);

            let sq_qh = neon_hsum_4x_s32(acc_q_qh[0], acc_q_qh[1], acc_q_qh[2], acc_q_qh[3]);
            let sq_ql = neon_hsum_4x_s32(acc_q_ql[0], acc_q_ql[1], acc_q_ql[2], acc_q_ql[3]);
            let sum_q = vcvtq_f32_s32(vaddq_s32(vshlq_n_s32::<8>(sq_qh), sq_ql));
            let vqjl_scale = vmulq_n_f32(
                vgamma_k,
                TURBOQUANT_QJL_SCALE_64 * *q2.scales_lo.get_unchecked(b),
            );
            *vt = vfmaq_f32(*vt, sum_q, vqjl_scale);
        }
    }

    let mut out = [[0.0f32; 4]; 4];
    for qh in 0..4 {
        vst1q_f32(out[qh].as_mut_ptr(), vtotal[qh]);
    }
    out
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn dot1_turboquant_k3_q15_neon_dotprod(
    k_ptr: *const u8,
    q1: &QueryQ15Block64,
    q2: &QueryQ15Block64,
) -> f32 {
    use std::arch::aarch64::*;
    let mask_03 = vdupq_n_u8(0x03);
    let lut_hi = vld1q_s8(LLOYD_HI_SIGN_LUT.as_ptr());
    let lut_lo = vld1q_s8(LLOYD_LO_SIGN_LUT.as_ptr());
    let qjl_dups = [
        vld1q_u8(QJL_DUP_0.as_ptr()),
        vld1q_u8(QJL_DUP_1.as_ptr()),
        vld1q_u8(QJL_DUP_2.as_ptr()),
        vld1q_u8(QJL_DUP_3.as_ptr()),
    ];
    let bit_mask = vld1q_u8(QJL_BIT_MASK.as_ptr());
    let plus1 = vdupq_n_s8(1);
    let minus1 = vdupq_n_s8(-1);
    let z_zero = vdup_n_u8(0);
    let zero = vdupq_n_s32(0);
    let c_hi = LLOYD_MAX_Q2_CENTROIDS[3];
    let c_lo = LLOYD_MAX_Q2_CENTROIDS[2];
    let mut total = 0.0f32;

    let q1h_base = q1.q_hi.as_ptr();
    let q1l_base = q1.q_lo.as_ptr();
    let q2h_base = q2.q_hi.as_ptr();
    let q2l_base = q2.q_lo.as_ptr();

    for b in 0..q1.n_blocks {
        let q_off = b * QK_Q2_0;
        let kp = k_ptr.add(b * BYTES_TURBOQUANT_K3_0);
        let d_k = neon_f16_to_f32(u16::from_le_bytes([*kp, *kp.add(1)]));
        let gamma_k = neon_f16_to_f32(u16::from_le_bytes([*kp.add(18), *kp.add(19)]));

        let raw = vld1q_u8(kp.add(2));
        let planes = [
            vandq_u8(raw, mask_03),
            vandq_u8(vshrq_n_u8::<2>(raw), mask_03),
            vandq_u8(vshrq_n_u8::<4>(raw), mask_03),
            vshrq_n_u8::<6>(raw),
        ];
        let z16 = vcombine_u8(vld1_u8(kp.add(20)), z_zero);

        let mut ah_qh = zero;
        let mut ah_ql = zero;
        let mut al_qh = zero;
        let mut al_ql = zero;
        let mut aq_qh = zero;
        let mut aq_ql = zero;
        for (p, &cp) in planes.iter().enumerate() {
            let x1h = vld1q_s8(q1h_base.add(q_off + p * 16));
            let x1l = vld1q_s8(q1l_base.add(q_off + p * 16));
            let wh = vqtbl1q_s8(lut_hi, cp);
            let wl = vqtbl1q_s8(lut_lo, cp);
            ah_qh = neon_sdot_s32(ah_qh, wh, x1h);
            ah_ql = neon_sdot_s32(ah_ql, wh, x1l);
            al_qh = neon_sdot_s32(al_qh, wl, x1h);
            al_ql = neon_sdot_s32(al_ql, wl, x1l);

            let x2h = vld1q_s8(q2h_base.add(q_off + p * 16));
            let x2l = vld1q_s8(q2l_base.add(q_off + p * 16));
            let qjl_signs = vbslq_s8(
                vtstq_u8(vqtbl1q_u8(z16, qjl_dups[p]), bit_mask),
                plus1,
                minus1,
            );
            aq_qh = neon_sdot_s32(aq_qh, qjl_signs, x2h);
            aq_ql = neon_sdot_s32(aq_ql, qjl_signs, x2l);
        }
        let sum_h = ((vaddvq_s32(ah_qh) << 8) + vaddvq_s32(ah_ql)) as f32;
        let sum_l = ((vaddvq_s32(al_qh) << 8) + vaddvq_s32(al_ql)) as f32;
        total += (sum_h * c_hi + sum_l * c_lo) * (d_k * *q1.scales_lo.get_unchecked(b));

        if gamma_k != 0.0 && gamma_k.is_finite() {
            let sum_q = ((vaddvq_s32(aq_qh) << 8) + vaddvq_s32(aq_ql)) as f32;
            total += sum_q * (TURBOQUANT_QJL_SCALE_64 * gamma_k * *q2.scales_lo.get_unchecked(b));
        }
    }
    total
}

/// 4-token-unrolled ARM64 NEON `sdot` Q·K kernel for packed Gaussian Lloyd-Max
/// `Q2_0` keys (`C = c_hi * [-1,0,0,+1] + c_lo * [0,-1,+1,0]`, zero centroid
/// approximation error).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn dot4_q2_0_lloyd_q15_neon_dotprod(
    k_ptrs: [*const u8; 4],
    q: &QueryQ15Block64,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let mask_03 = vdupq_n_u8(0x03);
    let lut_hi = vld1q_s8(LLOYD_HI_SIGN_LUT.as_ptr());
    let lut_lo = vld1q_s8(LLOYD_LO_SIGN_LUT.as_ptr());
    let zero = vdupq_n_s32(0);
    let c_hi = vdupq_n_f32(LLOYD_MAX_Q2_CENTROIDS[3]);
    let c_lo = vdupq_n_f32(LLOYD_MAX_Q2_CENTROIDS[2]);
    let mut vtotal = vdupq_n_f32(0.0);

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q2_0;
        let xh = [
            vld1q_s8(qh_base.add(q_off)),
            vld1q_s8(qh_base.add(q_off + 16)),
            vld1q_s8(qh_base.add(q_off + 32)),
            vld1q_s8(qh_base.add(q_off + 48)),
        ];
        let xl = [
            vld1q_s8(ql_base.add(q_off)),
            vld1q_s8(ql_base.add(q_off + 16)),
            vld1q_s8(ql_base.add(q_off + 32)),
            vld1q_s8(ql_base.add(q_off + 48)),
        ];

        let boff = b * BYTES_Q2_0;
        let mut d_k_bits = [0u16; 4];
        let mut acc_h_qh = [zero; 4];
        let mut acc_h_ql = [zero; 4];
        let mut acc_l_qh = [zero; 4];
        let mut acc_l_ql = [zero; 4];

        for t in 0..4 {
            let kp = k_ptrs[t].add(boff);
            d_k_bits[t] = u16::from_le_bytes([*kp, *kp.add(1)]);
            let raw = vld1q_u8(kp.add(2));
            let c0 = vandq_u8(raw, mask_03);
            let c1 = vandq_u8(vshrq_n_u8::<2>(raw), mask_03);
            let c2 = vandq_u8(vshrq_n_u8::<4>(raw), mask_03);
            let c3 = vshrq_n_u8::<6>(raw);
            let planes = [c0, c1, c2, c3];

            let mut ah_qh = zero;
            let mut ah_ql = zero;
            let mut al_qh = zero;
            let mut al_ql = zero;
            for p in 0..4 {
                let wh = vqtbl1q_s8(lut_hi, planes[p]);
                let wl = vqtbl1q_s8(lut_lo, planes[p]);
                ah_qh = neon_sdot_s32(ah_qh, wh, xh[p]);
                ah_ql = neon_sdot_s32(ah_ql, wh, xl[p]);
                al_qh = neon_sdot_s32(al_qh, wl, xh[p]);
                al_ql = neon_sdot_s32(al_ql, wl, xl[p]);
            }
            acc_h_qh[t] = ah_qh;
            acc_h_ql[t] = ah_ql;
            acc_l_qh[t] = al_qh;
            acc_l_ql[t] = al_ql;
        }

        let sh_qh = neon_hsum_4x_s32(acc_h_qh[0], acc_h_qh[1], acc_h_qh[2], acc_h_qh[3]);
        let sh_ql = neon_hsum_4x_s32(acc_h_ql[0], acc_h_ql[1], acc_h_ql[2], acc_h_ql[3]);
        let sl_qh = neon_hsum_4x_s32(acc_l_qh[0], acc_l_qh[1], acc_l_qh[2], acc_l_qh[3]);
        let sl_ql = neon_hsum_4x_s32(acc_l_ql[0], acc_l_ql[1], acc_l_ql[2], acc_l_ql[3]);

        let sum_h = vcvtq_f32_s32(vaddq_s32(vshlq_n_s32::<8>(sh_qh), sh_ql));
        let sum_l = vcvtq_f32_s32(vaddq_s32(vshlq_n_s32::<8>(sl_qh), sl_ql));
        let block_dot = vfmaq_f32(vmulq_f32(sum_h, c_hi), sum_l, c_lo);
        let vd_k = neon_f16x4_to_f32x4(d_k_bits);
        let vscale = vmulq_n_f32(vd_k, *q.scales_lo.get_unchecked(b));
        vtotal = vfmaq_f32(vtotal, block_dot, vscale);
    }

    let mut out = [0.0f32; 4];
    vst1q_f32(out.as_mut_ptr(), vtotal);
    out
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn dot1_q2_0_lloyd_q15_neon_dotprod(k_ptr: *const u8, q: &QueryQ15Block64) -> f32 {
    use std::arch::aarch64::*;
    let mask_03 = vdupq_n_u8(0x03);
    let lut_hi = vld1q_s8(LLOYD_HI_SIGN_LUT.as_ptr());
    let lut_lo = vld1q_s8(LLOYD_LO_SIGN_LUT.as_ptr());
    let zero = vdupq_n_s32(0);
    let c_hi = LLOYD_MAX_Q2_CENTROIDS[3];
    let c_lo = LLOYD_MAX_Q2_CENTROIDS[2];
    let mut total = 0.0f32;

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q2_0;
        let kp = k_ptr.add(b * BYTES_Q2_0);
        let d_k = neon_f16_to_f32(u16::from_le_bytes([*kp, *kp.add(1)]));
        let raw = vld1q_u8(kp.add(2));
        let planes = [
            vandq_u8(raw, mask_03),
            vandq_u8(vshrq_n_u8::<2>(raw), mask_03),
            vandq_u8(vshrq_n_u8::<4>(raw), mask_03),
            vshrq_n_u8::<6>(raw),
        ];

        let mut ah_qh = zero;
        let mut ah_ql = zero;
        let mut al_qh = zero;
        let mut al_ql = zero;
        for (p, &cp) in planes.iter().enumerate() {
            let xh = vld1q_s8(qh_base.add(q_off + p * 16));
            let xl = vld1q_s8(ql_base.add(q_off + p * 16));
            let wh = vqtbl1q_s8(lut_hi, cp);
            let wl = vqtbl1q_s8(lut_lo, cp);
            ah_qh = neon_sdot_s32(ah_qh, wh, xh);
            ah_ql = neon_sdot_s32(ah_ql, wh, xl);
            al_qh = neon_sdot_s32(al_qh, wl, xh);
            al_ql = neon_sdot_s32(al_ql, wl, xl);
        }
        let sum_h = ((vaddvq_s32(ah_qh) << 8) + vaddvq_s32(ah_ql)) as f32;
        let sum_l = ((vaddvq_s32(al_qh) << 8) + vaddvq_s32(al_ql)) as f32;
        total += (sum_h * c_hi + sum_l * c_lo) * (d_k * *q.scales_lo.get_unchecked(b));
    }
    total
}

/// Fused softmax output rescaling (`out *= alpha`) plus 4-token `Q4_0` Value
/// accumulation in NEON registers (1 load + 1 store of `out_rot` per 4 tokens).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn axpy4_q4_0_f32_neon(
    v_ptrs: [*const u8; 4],
    alpha: f32,
    weights: [f32; 4],
    out_rot: &mut [f32],
    n_blocks: usize,
) {
    use std::arch::aarch64::*;
    let mask_0f = vdupq_n_u8(0x0f);
    let eight = vdupq_n_s8(8);
    let o_base = out_rot.as_mut_ptr();

    for b in 0..n_blocks {
        let op = o_base.add(b * QK_Q4_0);
        let (mut o0, mut o1, mut o2, mut o3, mut o4, mut o5, mut o6, mut o7) = if alpha == 0.0 {
            let z = vdupq_n_f32(0.0);
            (z, z, z, z, z, z, z, z)
        } else if alpha == 1.0 {
            (
                vld1q_f32(op),
                vld1q_f32(op.add(4)),
                vld1q_f32(op.add(8)),
                vld1q_f32(op.add(12)),
                vld1q_f32(op.add(16)),
                vld1q_f32(op.add(20)),
                vld1q_f32(op.add(24)),
                vld1q_f32(op.add(28)),
            )
        } else {
            let va = vdupq_n_f32(alpha);
            (
                vmulq_f32(vld1q_f32(op), va),
                vmulq_f32(vld1q_f32(op.add(4)), va),
                vmulq_f32(vld1q_f32(op.add(8)), va),
                vmulq_f32(vld1q_f32(op.add(12)), va),
                vmulq_f32(vld1q_f32(op.add(16)), va),
                vmulq_f32(vld1q_f32(op.add(20)), va),
                vmulq_f32(vld1q_f32(op.add(24)), va),
                vmulq_f32(vld1q_f32(op.add(28)), va),
            )
        };

        let boff = b * BYTES_Q4_0;
        for t in 0..4 {
            let wt = weights[t];
            if wt <= 0.0 {
                continue;
            }
            let vp = v_ptrs[t].add(boff);
            let wd = vdupq_n_f32(wt * neon_f16_to_f32(u16::from_le_bytes([*vp, *vp.add(1)])));
            let raw = vld1q_u8(vp.add(2));
            let lo_s8 = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask_0f)), eight);
            let hi_s8 = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight);

            let lo_01 = vmovl_s8(vget_low_s8(lo_s8));
            let lo_23 = vmovl_s8(vget_high_s8(lo_s8));
            let hi_01 = vmovl_s8(vget_low_s8(hi_s8));
            let hi_23 = vmovl_s8(vget_high_s8(hi_s8));

            o0 = vfmaq_f32(o0, vcvtq_f32_s32(vmovl_s16(vget_low_s16(lo_01))), wd);
            o1 = vfmaq_f32(o1, vcvtq_f32_s32(vmovl_s16(vget_high_s16(lo_01))), wd);
            o2 = vfmaq_f32(o2, vcvtq_f32_s32(vmovl_s16(vget_low_s16(lo_23))), wd);
            o3 = vfmaq_f32(o3, vcvtq_f32_s32(vmovl_s16(vget_high_s16(lo_23))), wd);
            o4 = vfmaq_f32(o4, vcvtq_f32_s32(vmovl_s16(vget_low_s16(hi_01))), wd);
            o5 = vfmaq_f32(o5, vcvtq_f32_s32(vmovl_s16(vget_high_s16(hi_01))), wd);
            o6 = vfmaq_f32(o6, vcvtq_f32_s32(vmovl_s16(vget_low_s16(hi_23))), wd);
            o7 = vfmaq_f32(o7, vcvtq_f32_s32(vmovl_s16(vget_high_s16(hi_23))), wd);
        }

        vst1q_f32(op, o0);
        vst1q_f32(op.add(4), o1);
        vst1q_f32(op.add(8), o2);
        vst1q_f32(op.add(12), o3);
        vst1q_f32(op.add(16), o4);
        vst1q_f32(op.add(20), o5);
        vst1q_f32(op.add(24), o6);
        vst1q_f32(op.add(28), o7);
    }
}

/// Fused softmax output rescaling (`out *= alpha`) plus 4-token Gaussian
/// Lloyd-Max `Q2_0` Value accumulation in NEON registers using `vqtbl1q_u8`
/// 16-byte `f32` LUTs (zero widening ops, zero per-element multiplies).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn axpy4_q2_0_lloyd_f32_neon(
    v_ptrs: [*const u8; 4],
    alpha: f32,
    weights: [f32; 4],
    out_rot: &mut [f32],
    n_blocks: usize,
) {
    use std::arch::aarch64::*;
    let centroids = vld1q_f32(LLOYD_MAX_Q2_CENTROIDS.as_ptr());
    let d0 = vld1q_u8(DUP4_IDX_0.as_ptr());
    let d1 = vld1q_u8(DUP4_IDX_1.as_ptr());
    let d2 = vld1q_u8(DUP4_IDX_2.as_ptr());
    let d3 = vld1q_u8(DUP4_IDX_3.as_ptr());
    let lane_off = vld1q_u8(F32_LANE_OFF.as_ptr());
    let mask_03 = vdupq_n_u8(0x03);
    let o_base = out_rot.as_mut_ptr();

    for b in 0..n_blocks {
        let boff = b * BYTES_Q2_0;
        let mut raws = [vdupq_n_u8(0); 4];
        let mut luts = [vdupq_n_u8(0); 4];
        for t in 0..4 {
            if weights[t] > 0.0 {
                let vp = v_ptrs[t].add(boff);
                let wd = weights[t] * neon_f16_to_f32(u16::from_le_bytes([*vp, *vp.add(1)]));
                luts[t] = vreinterpretq_u8_f32(vmulq_n_f32(centroids, wd));
                raws[t] = vld1q_u8(vp.add(2));
            }
        }

        let b_out = o_base.add(b * QK_Q2_0);
        for p in 0..4 {
            let op = b_out.add(p * 16);
            let (mut o0, mut o1, mut o2, mut o3) = if alpha == 0.0 {
                let z = vdupq_n_f32(0.0);
                (z, z, z, z)
            } else if alpha == 1.0 {
                (
                    vld1q_f32(op),
                    vld1q_f32(op.add(4)),
                    vld1q_f32(op.add(8)),
                    vld1q_f32(op.add(12)),
                )
            } else {
                let va = vdupq_n_f32(alpha);
                (
                    vmulq_f32(vld1q_f32(op), va),
                    vmulq_f32(vld1q_f32(op.add(4)), va),
                    vmulq_f32(vld1q_f32(op.add(8)), va),
                    vmulq_f32(vld1q_f32(op.add(12)), va),
                )
            };

            for t in 0..4 {
                if weights[t] <= 0.0 {
                    continue;
                }
                let raw = raws[t];
                let c_x4 = match p {
                    0 => vshlq_n_u8::<2>(vandq_u8(raw, mask_03)),
                    1 => vshlq_n_u8::<2>(vandq_u8(vshrq_n_u8::<2>(raw), mask_03)),
                    2 => vshlq_n_u8::<2>(vandq_u8(vshrq_n_u8::<4>(raw), mask_03)),
                    _ => vshlq_n_u8::<2>(vshrq_n_u8::<6>(raw)),
                };
                let lut = luts[t];
                o0 = vaddq_f32(
                    o0,
                    vreinterpretq_f32_u8(vqtbl1q_u8(lut, vorrq_u8(vqtbl1q_u8(c_x4, d0), lane_off))),
                );
                o1 = vaddq_f32(
                    o1,
                    vreinterpretq_f32_u8(vqtbl1q_u8(lut, vorrq_u8(vqtbl1q_u8(c_x4, d1), lane_off))),
                );
                o2 = vaddq_f32(
                    o2,
                    vreinterpretq_f32_u8(vqtbl1q_u8(lut, vorrq_u8(vqtbl1q_u8(c_x4, d2), lane_off))),
                );
                o3 = vaddq_f32(
                    o3,
                    vreinterpretq_f32_u8(vqtbl1q_u8(lut, vorrq_u8(vqtbl1q_u8(c_x4, d3), lane_off))),
                );
            }

            vst1q_f32(op, o0);
            vst1q_f32(op.add(4), o1);
            vst1q_f32(op.add(8), o2);
            vst1q_f32(op.add(12), o3);
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[inline]
unsafe fn prefetch_l1(ptr: *const u8) {
    use std::arch::x86_64::{_mm_prefetch, _MM_HINT_T0};
    _mm_prefetch::<_MM_HINT_T0>(ptr as *const i8);
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn kv_avx2_hsum_i32_128(v: std::arch::x86_64::__m128i) -> i32 {
    use std::arch::x86_64::*;
    let shuf = _mm_shuffle_epi32::<0b01_00_11_10>(v);
    let sum64 = _mm_add_epi32(v, shuf);
    let shuf2 = _mm_shuffle_epi32::<0b00_00_00_01>(sum64);
    let sum32 = _mm_add_epi32(sum64, shuf2);
    _mm_cvtsi128_si32(sum32)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn kv_avx2_hsum_i32(v: std::arch::x86_64::__m256i) -> i32 {
    use std::arch::x86_64::*;
    let hi = _mm256_extracti128_si256::<1>(v);
    let lo = _mm256_castsi256_si128(v);
    kv_avx2_hsum_i32_128(_mm_add_epi32(lo, hi))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn kv_avx2_hsum_i32_4x8(
    a: std::arch::x86_64::__m256i,
    b: std::arch::x86_64::__m256i,
    c: std::arch::x86_64::__m256i,
    d: std::arch::x86_64::__m256i,
) -> std::arch::x86_64::__m128i {
    use std::arch::x86_64::*;
    let a4 = _mm_add_epi32(_mm256_castsi256_si128(a), _mm256_extracti128_si256::<1>(a));
    let b4 = _mm_add_epi32(_mm256_castsi256_si128(b), _mm256_extracti128_si256::<1>(b));
    let c4 = _mm_add_epi32(_mm256_castsi256_si128(c), _mm256_extracti128_si256::<1>(c));
    let d4 = _mm_add_epi32(_mm256_castsi256_si128(d), _mm256_extracti128_si256::<1>(d));
    let ab = _mm_add_epi32(_mm_unpacklo_epi32(a4, b4), _mm_unpackhi_epi32(a4, b4));
    let cd = _mm_add_epi32(_mm_unpacklo_epi32(c4, d4), _mm_unpackhi_epi32(c4, d4));
    _mm_add_epi32(_mm_unpacklo_epi64(ab, cd), _mm_unpackhi_epi64(ab, cd))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,f16c")]
#[inline]
unsafe fn kv_avx512_f16x4_to_ps(bits: [u16; 4]) -> std::arch::x86_64::__m128 {
    use std::arch::x86_64::*;
    let packed = u64::from(bits[0])
        | (u64::from(bits[1]) << 16)
        | (u64::from(bits[2]) << 32)
        | (u64::from(bits[3]) << 48);
    _mm_cvtph_ps(_mm_cvtsi64_si128(packed as i64))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn kv_avx2_f16x4_to_ps(bits: [u16; 4]) -> std::arch::x86_64::__m128 {
    use std::arch::x86_64::*;
    _mm_setr_ps(
        f16_to_f32(bits[0]),
        f16_to_f32(bits[1]),
        f16_to_f32(bits[2]),
        f16_to_f32(bits[3]),
    )
}

#[cfg(target_arch = "x86_64")]
#[repr(align(16))]
struct AlignedLut16([u8; 16]);

/// Shifted `wh + 1` in `{0, 1, 2}` for `LLOYD_HI_SIGN_LUT = [-1, 0, 0, +1]`.
#[cfg(target_arch = "x86_64")]
const LLOYD_HI_PLUS1_LUT: AlignedLut16 =
    AlignedLut16([0, 1, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
/// Shifted `wl + 1` in `{0, 1, 2}` for `LLOYD_LO_SIGN_LUT = [0, -1, +1, 0]`.
#[cfg(target_arch = "x86_64")]
const LLOYD_LO_PLUS1_LUT: AlignedLut16 =
    AlignedLut16([1, 0, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);

/// 4-token-unrolled `x86_64` AVX-512VNNI Q·K kernel for packed `Q4_0` keys
/// against a pre-quantized split-`i8` query vector.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
unsafe fn dot4_q4_0_q15_avx512(k_ptrs: [*const u8; 4], q: &QueryQ15Block32) -> [f32; 4] {
    use std::arch::x86_64::*;
    let mask0f = _mm256_set1_epi8(0x0f);
    let zero256 = _mm256_setzero_si256();
    let mut vtotal = _mm_setzero_ps();

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q4_0;
        let xh = _mm256_loadu_si256(qh_base.add(q_off).cast::<__m256i>());
        let xl = _mm256_loadu_si256(ql_base.add(q_off).cast::<__m256i>());

        let boff = b * BYTES_Q4_0;
        let mut d_k_bits = [0u16; 4];
        let mut ahi = [zero256; 4];
        let mut alo = [zero256; 4];

        for t in 0..4 {
            let kp = k_ptrs[t].add(boff);
            d_k_bits[t] = u16::from_le_bytes([*kp, *kp.add(1)]);
            let raw128 = _mm_loadu_si128(kp.add(2).cast::<__m128i>());
            let w_u8 = _mm256_and_si256(
                _mm256_set_m128i(_mm_srli_epi16::<4>(raw128), raw128),
                mask0f,
            );
            ahi[t] = _mm256_dpbusd_epi32(zero256, w_u8, xh);
            alo[t] = _mm256_dpbusd_epi32(zero256, w_u8, xl);
        }

        let bias_hi = _mm_set1_epi32(8 * *q.sum_hi.get_unchecked(b));
        let bias_lo = _mm_set1_epi32(8 * *q.sum_lo.get_unchecked(b));
        let sums_hi = _mm_sub_epi32(
            kv_avx2_hsum_i32_4x8(ahi[0], ahi[1], ahi[2], ahi[3]),
            bias_hi,
        );
        let sums_lo = _mm_sub_epi32(
            kv_avx2_hsum_i32_4x8(alo[0], alo[1], alo[2], alo[3]),
            bias_lo,
        );
        let sums = _mm_add_epi32(_mm_slli_epi32::<8>(sums_hi), sums_lo);
        let vd_k = kv_avx512_f16x4_to_ps(d_k_bits);
        let vscale = _mm_mul_ps(vd_k, _mm_set1_ps(*q.scales_lo.get_unchecked(b)));
        vtotal = _mm_fmadd_ps(_mm_cvtepi32_ps(sums), vscale, vtotal);
    }

    let mut out = [0.0f32; 4];
    _mm_storeu_ps(out.as_mut_ptr(), vtotal);
    out
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
unsafe fn dot1_q4_0_q15_avx512(k_ptr: *const u8, q: &QueryQ15Block32) -> f32 {
    use std::arch::x86_64::*;
    let mask0f = _mm256_set1_epi8(0x0f);
    let zero256 = _mm256_setzero_si256();
    let mut total = 0.0f32;

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q4_0;
        let xh = _mm256_loadu_si256(qh_base.add(q_off).cast::<__m256i>());
        let xl = _mm256_loadu_si256(ql_base.add(q_off).cast::<__m256i>());

        let kp = k_ptr.add(b * BYTES_Q4_0);
        let d_k =
            crate::engine::quant_kernels::f16_to_f32_avx512(u16::from_le_bytes([*kp, *kp.add(1)]));
        let raw128 = _mm_loadu_si128(kp.add(2).cast::<__m128i>());
        let w_u8 = _mm256_and_si256(
            _mm256_set_m128i(_mm_srli_epi16::<4>(raw128), raw128),
            mask0f,
        );
        let sum_hi = kv_avx2_hsum_i32(_mm256_dpbusd_epi32(zero256, w_u8, xh))
            - 8 * *q.sum_hi.get_unchecked(b);
        let sum_lo = kv_avx2_hsum_i32(_mm256_dpbusd_epi32(zero256, w_u8, xl))
            - 8 * *q.sum_lo.get_unchecked(b);
        let sum = (sum_hi << 8) + sum_lo;
        total += (sum as f32) * (d_k * *q.scales_lo.get_unchecked(b));
    }
    total
}

/// 4-token-unrolled `x86_64` AVX2+FMA Q·K kernel for packed `Q4_0` keys
/// against a pre-quantized split-`i8` query vector.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot4_q4_0_q15_avx2(k_ptrs: [*const u8; 4], q: &QueryQ15Block32) -> [f32; 4] {
    use std::arch::x86_64::*;
    let mask0f = _mm256_set1_epi8(0x0f);
    let ones256 = _mm256_set1_epi16(1);
    let mut vtotal = _mm_setzero_ps();

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q4_0;
        let xh = _mm256_loadu_si256(qh_base.add(q_off).cast::<__m256i>());
        let xl = _mm256_loadu_si256(ql_base.add(q_off).cast::<__m256i>());

        let boff = b * BYTES_Q4_0;
        let mut d_k_bits = [0u16; 4];
        let mut ahi = [_mm256_setzero_si256(); 4];
        let mut alo = [_mm256_setzero_si256(); 4];

        for t in 0..4 {
            let kp = k_ptrs[t].add(boff);
            d_k_bits[t] = u16::from_le_bytes([*kp, *kp.add(1)]);
            let raw128 = _mm_loadu_si128(kp.add(2).cast::<__m128i>());
            let w_u8 = _mm256_and_si256(
                _mm256_set_m128i(_mm_srli_epi16::<4>(raw128), raw128),
                mask0f,
            );
            ahi[t] = _mm256_madd_epi16(_mm256_maddubs_epi16(w_u8, xh), ones256);
            alo[t] = _mm256_madd_epi16(_mm256_maddubs_epi16(w_u8, xl), ones256);
        }

        let bias_hi = _mm_set1_epi32(8 * *q.sum_hi.get_unchecked(b));
        let bias_lo = _mm_set1_epi32(8 * *q.sum_lo.get_unchecked(b));
        let sums_hi = _mm_sub_epi32(
            kv_avx2_hsum_i32_4x8(ahi[0], ahi[1], ahi[2], ahi[3]),
            bias_hi,
        );
        let sums_lo = _mm_sub_epi32(
            kv_avx2_hsum_i32_4x8(alo[0], alo[1], alo[2], alo[3]),
            bias_lo,
        );
        let sums = _mm_add_epi32(_mm_slli_epi32::<8>(sums_hi), sums_lo);
        let vd_k = kv_avx2_f16x4_to_ps(d_k_bits);
        let vscale = _mm_mul_ps(vd_k, _mm_set1_ps(*q.scales_lo.get_unchecked(b)));
        vtotal = _mm_fmadd_ps(_mm_cvtepi32_ps(sums), vscale, vtotal);
    }

    let mut out = [0.0f32; 4];
    _mm_storeu_ps(out.as_mut_ptr(), vtotal);
    out
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot1_q4_0_q15_avx2(k_ptr: *const u8, q: &QueryQ15Block32) -> f32 {
    use std::arch::x86_64::*;
    let mask0f = _mm256_set1_epi8(0x0f);
    let ones256 = _mm256_set1_epi16(1);
    let mut total = 0.0f32;

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q4_0;
        let xh = _mm256_loadu_si256(qh_base.add(q_off).cast::<__m256i>());
        let xl = _mm256_loadu_si256(ql_base.add(q_off).cast::<__m256i>());

        let kp = k_ptr.add(b * BYTES_Q4_0);
        let d_k = f16_to_f32(u16::from_le_bytes([*kp, *kp.add(1)]));
        let raw128 = _mm_loadu_si128(kp.add(2).cast::<__m128i>());
        let w_u8 = _mm256_and_si256(
            _mm256_set_m128i(_mm_srli_epi16::<4>(raw128), raw128),
            mask0f,
        );
        let sum_hi = kv_avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(w_u8, xh), ones256))
            - 8 * *q.sum_hi.get_unchecked(b);
        let sum_lo = kv_avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(w_u8, xl), ones256))
            - 8 * *q.sum_lo.get_unchecked(b);
        let sum = (sum_hi << 8) + sum_lo;
        total += (sum as f32) * (d_k * *q.scales_lo.get_unchecked(b));
    }
    total
}

/// 4-token-unrolled `x86_64` AVX-512VNNI Q·K kernel for packed Gaussian
/// Lloyd-Max `Q2_0` keys against a pre-quantized split-`i8` query vector.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
unsafe fn dot4_q2_0_lloyd_q15_avx512(k_ptrs: [*const u8; 4], q: &QueryQ15Block64) -> [f32; 4] {
    use std::arch::x86_64::*;
    let mask_03 = _mm_set1_epi8(0x03);
    let lut_hi256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(LLOYD_HI_PLUS1_LUT.0.as_ptr().cast()));
    let lut_lo256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(LLOYD_LO_PLUS1_LUT.0.as_ptr().cast()));
    let zero256 = _mm256_setzero_si256();
    let c_hi = _mm_set1_ps(LLOYD_MAX_Q2_CENTROIDS[3]);
    let c_lo = _mm_set1_ps(LLOYD_MAX_Q2_CENTROIDS[2]);
    let mut vtotal = _mm_setzero_ps();

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q2_0;
        let xh0 = _mm256_loadu_si256(qh_base.add(q_off).cast::<__m256i>());
        let xh1 = _mm256_loadu_si256(qh_base.add(q_off + 32).cast::<__m256i>());
        let xl0 = _mm256_loadu_si256(ql_base.add(q_off).cast::<__m256i>());
        let xl1 = _mm256_loadu_si256(ql_base.add(q_off + 32).cast::<__m256i>());

        let boff = b * BYTES_Q2_0;
        let mut d_k_bits = [0u16; 4];
        let mut acc_h_qh = [zero256; 4];
        let mut acc_h_ql = [zero256; 4];
        let mut acc_l_qh = [zero256; 4];
        let mut acc_l_ql = [zero256; 4];

        for t in 0..4 {
            let kp = k_ptrs[t].add(boff);
            d_k_bits[t] = u16::from_le_bytes([*kp, *kp.add(1)]);
            let raw = _mm_loadu_si128(kp.add(2).cast::<__m128i>());
            let c0 = _mm_and_si128(raw, mask_03);
            let c1 = _mm_and_si128(_mm_srli_epi16::<2>(raw), mask_03);
            let c2 = _mm_and_si128(_mm_srli_epi16::<4>(raw), mask_03);
            let c3 = _mm_and_si128(_mm_srli_epi16::<6>(raw), mask_03);
            let idx_lo = _mm256_set_m128i(c1, c0);
            let idx_hi = _mm256_set_m128i(c3, c2);

            let wh0 = _mm256_shuffle_epi8(lut_hi256, idx_lo);
            let wh1 = _mm256_shuffle_epi8(lut_hi256, idx_hi);
            let wl0 = _mm256_shuffle_epi8(lut_lo256, idx_lo);
            let wl1 = _mm256_shuffle_epi8(lut_lo256, idx_hi);

            acc_h_qh[t] = _mm256_dpbusd_epi32(_mm256_dpbusd_epi32(zero256, wh0, xh0), wh1, xh1);
            acc_h_ql[t] = _mm256_dpbusd_epi32(_mm256_dpbusd_epi32(zero256, wh0, xl0), wh1, xl1);
            acc_l_qh[t] = _mm256_dpbusd_epi32(_mm256_dpbusd_epi32(zero256, wl0, xh0), wl1, xh1);
            acc_l_ql[t] = _mm256_dpbusd_epi32(_mm256_dpbusd_epi32(zero256, wl0, xl0), wl1, xl1);
        }

        let bias_qh = _mm_set1_epi32(*q.sum_hi.get_unchecked(b));
        let bias_ql = _mm_set1_epi32(*q.sum_lo.get_unchecked(b));
        let sh_qh = _mm_sub_epi32(
            kv_avx2_hsum_i32_4x8(acc_h_qh[0], acc_h_qh[1], acc_h_qh[2], acc_h_qh[3]),
            bias_qh,
        );
        let sh_ql = _mm_sub_epi32(
            kv_avx2_hsum_i32_4x8(acc_h_ql[0], acc_h_ql[1], acc_h_ql[2], acc_h_ql[3]),
            bias_ql,
        );
        let sl_qh = _mm_sub_epi32(
            kv_avx2_hsum_i32_4x8(acc_l_qh[0], acc_l_qh[1], acc_l_qh[2], acc_l_qh[3]),
            bias_qh,
        );
        let sl_ql = _mm_sub_epi32(
            kv_avx2_hsum_i32_4x8(acc_l_ql[0], acc_l_ql[1], acc_l_ql[2], acc_l_ql[3]),
            bias_ql,
        );

        let sum_h = _mm_cvtepi32_ps(_mm_add_epi32(_mm_slli_epi32::<8>(sh_qh), sh_ql));
        let sum_l = _mm_cvtepi32_ps(_mm_add_epi32(_mm_slli_epi32::<8>(sl_qh), sl_ql));
        let block_dot = _mm_fmadd_ps(sum_l, c_lo, _mm_mul_ps(sum_h, c_hi));
        let vd_k = kv_avx512_f16x4_to_ps(d_k_bits);
        let vscale = _mm_mul_ps(vd_k, _mm_set1_ps(*q.scales_lo.get_unchecked(b)));
        vtotal = _mm_fmadd_ps(block_dot, vscale, vtotal);
    }

    let mut out = [0.0f32; 4];
    _mm_storeu_ps(out.as_mut_ptr(), vtotal);
    out
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
unsafe fn dot1_q2_0_lloyd_q15_avx512(k_ptr: *const u8, q: &QueryQ15Block64) -> f32 {
    use std::arch::x86_64::*;
    let mask_03 = _mm_set1_epi8(0x03);
    let lut_hi256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(LLOYD_HI_PLUS1_LUT.0.as_ptr().cast()));
    let lut_lo256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(LLOYD_LO_PLUS1_LUT.0.as_ptr().cast()));
    let zero256 = _mm256_setzero_si256();
    let c_hi = LLOYD_MAX_Q2_CENTROIDS[3];
    let c_lo = LLOYD_MAX_Q2_CENTROIDS[2];
    let mut total = 0.0f32;

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q2_0;
        let xh0 = _mm256_loadu_si256(qh_base.add(q_off).cast::<__m256i>());
        let xh1 = _mm256_loadu_si256(qh_base.add(q_off + 32).cast::<__m256i>());
        let xl0 = _mm256_loadu_si256(ql_base.add(q_off).cast::<__m256i>());
        let xl1 = _mm256_loadu_si256(ql_base.add(q_off + 32).cast::<__m256i>());

        let kp = k_ptr.add(b * BYTES_Q2_0);
        let d_k =
            crate::engine::quant_kernels::f16_to_f32_avx512(u16::from_le_bytes([*kp, *kp.add(1)]));
        let raw = _mm_loadu_si128(kp.add(2).cast::<__m128i>());
        let c0 = _mm_and_si128(raw, mask_03);
        let c1 = _mm_and_si128(_mm_srli_epi16::<2>(raw), mask_03);
        let c2 = _mm_and_si128(_mm_srli_epi16::<4>(raw), mask_03);
        let c3 = _mm_and_si128(_mm_srli_epi16::<6>(raw), mask_03);
        let idx_lo = _mm256_set_m128i(c1, c0);
        let idx_hi = _mm256_set_m128i(c3, c2);

        let wh0 = _mm256_shuffle_epi8(lut_hi256, idx_lo);
        let wh1 = _mm256_shuffle_epi8(lut_hi256, idx_hi);
        let wl0 = _mm256_shuffle_epi8(lut_lo256, idx_lo);
        let wl1 = _mm256_shuffle_epi8(lut_lo256, idx_hi);

        let bias_qh = *q.sum_hi.get_unchecked(b);
        let bias_ql = *q.sum_lo.get_unchecked(b);
        let sh_qh = kv_avx2_hsum_i32(_mm256_dpbusd_epi32(
            _mm256_dpbusd_epi32(zero256, wh0, xh0),
            wh1,
            xh1,
        )) - bias_qh;
        let sh_ql = kv_avx2_hsum_i32(_mm256_dpbusd_epi32(
            _mm256_dpbusd_epi32(zero256, wh0, xl0),
            wh1,
            xl1,
        )) - bias_ql;
        let sl_qh = kv_avx2_hsum_i32(_mm256_dpbusd_epi32(
            _mm256_dpbusd_epi32(zero256, wl0, xh0),
            wl1,
            xh1,
        )) - bias_qh;
        let sl_ql = kv_avx2_hsum_i32(_mm256_dpbusd_epi32(
            _mm256_dpbusd_epi32(zero256, wl0, xl0),
            wl1,
            xl1,
        )) - bias_ql;

        let sum_h = ((sh_qh << 8) + sh_ql) as f32;
        let sum_l = ((sl_qh << 8) + sl_ql) as f32;
        total += (sum_h * c_hi + sum_l * c_lo) * (d_k * *q.scales_lo.get_unchecked(b));
    }
    total
}

/// 4-token-unrolled `x86_64` AVX2+FMA Q·K kernel for packed Gaussian
/// Lloyd-Max `Q2_0` keys against a pre-quantized split-`i8` query vector.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot4_q2_0_lloyd_q15_avx2(k_ptrs: [*const u8; 4], q: &QueryQ15Block64) -> [f32; 4] {
    use std::arch::x86_64::*;
    let mask_03 = _mm_set1_epi8(0x03);
    let ones256 = _mm256_set1_epi16(1);
    let lut_hi256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(LLOYD_HI_PLUS1_LUT.0.as_ptr().cast()));
    let lut_lo256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(LLOYD_LO_PLUS1_LUT.0.as_ptr().cast()));
    let c_hi = _mm_set1_ps(LLOYD_MAX_Q2_CENTROIDS[3]);
    let c_lo = _mm_set1_ps(LLOYD_MAX_Q2_CENTROIDS[2]);
    let mut vtotal = _mm_setzero_ps();

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q2_0;
        let xh0 = _mm256_loadu_si256(qh_base.add(q_off).cast::<__m256i>());
        let xh1 = _mm256_loadu_si256(qh_base.add(q_off + 32).cast::<__m256i>());
        let xl0 = _mm256_loadu_si256(ql_base.add(q_off).cast::<__m256i>());
        let xl1 = _mm256_loadu_si256(ql_base.add(q_off + 32).cast::<__m256i>());

        let boff = b * BYTES_Q2_0;
        let mut d_k_bits = [0u16; 4];
        let mut acc_h_qh = [_mm256_setzero_si256(); 4];
        let mut acc_h_ql = [_mm256_setzero_si256(); 4];
        let mut acc_l_qh = [_mm256_setzero_si256(); 4];
        let mut acc_l_ql = [_mm256_setzero_si256(); 4];

        for t in 0..4 {
            let kp = k_ptrs[t].add(boff);
            d_k_bits[t] = u16::from_le_bytes([*kp, *kp.add(1)]);
            let raw = _mm_loadu_si128(kp.add(2).cast::<__m128i>());
            let c0 = _mm_and_si128(raw, mask_03);
            let c1 = _mm_and_si128(_mm_srli_epi16::<2>(raw), mask_03);
            let c2 = _mm_and_si128(_mm_srli_epi16::<4>(raw), mask_03);
            let c3 = _mm_and_si128(_mm_srli_epi16::<6>(raw), mask_03);
            let idx_lo = _mm256_set_m128i(c1, c0);
            let idx_hi = _mm256_set_m128i(c3, c2);

            let wh0 = _mm256_shuffle_epi8(lut_hi256, idx_lo);
            let wh1 = _mm256_shuffle_epi8(lut_hi256, idx_hi);
            let wl0 = _mm256_shuffle_epi8(lut_lo256, idx_lo);
            let wl1 = _mm256_shuffle_epi8(lut_lo256, idx_hi);

            acc_h_qh[t] = _mm256_add_epi32(
                _mm256_madd_epi16(_mm256_maddubs_epi16(wh0, xh0), ones256),
                _mm256_madd_epi16(_mm256_maddubs_epi16(wh1, xh1), ones256),
            );
            acc_h_ql[t] = _mm256_add_epi32(
                _mm256_madd_epi16(_mm256_maddubs_epi16(wh0, xl0), ones256),
                _mm256_madd_epi16(_mm256_maddubs_epi16(wh1, xl1), ones256),
            );
            acc_l_qh[t] = _mm256_add_epi32(
                _mm256_madd_epi16(_mm256_maddubs_epi16(wl0, xh0), ones256),
                _mm256_madd_epi16(_mm256_maddubs_epi16(wl1, xh1), ones256),
            );
            acc_l_ql[t] = _mm256_add_epi32(
                _mm256_madd_epi16(_mm256_maddubs_epi16(wl0, xl0), ones256),
                _mm256_madd_epi16(_mm256_maddubs_epi16(wl1, xl1), ones256),
            );
        }

        let bias_qh = _mm_set1_epi32(*q.sum_hi.get_unchecked(b));
        let bias_ql = _mm_set1_epi32(*q.sum_lo.get_unchecked(b));
        let sh_qh = _mm_sub_epi32(
            kv_avx2_hsum_i32_4x8(acc_h_qh[0], acc_h_qh[1], acc_h_qh[2], acc_h_qh[3]),
            bias_qh,
        );
        let sh_ql = _mm_sub_epi32(
            kv_avx2_hsum_i32_4x8(acc_h_ql[0], acc_h_ql[1], acc_h_ql[2], acc_h_ql[3]),
            bias_ql,
        );
        let sl_qh = _mm_sub_epi32(
            kv_avx2_hsum_i32_4x8(acc_l_qh[0], acc_l_qh[1], acc_l_qh[2], acc_l_qh[3]),
            bias_qh,
        );
        let sl_ql = _mm_sub_epi32(
            kv_avx2_hsum_i32_4x8(acc_l_ql[0], acc_l_ql[1], acc_l_ql[2], acc_l_ql[3]),
            bias_ql,
        );

        let sum_h = _mm_cvtepi32_ps(_mm_add_epi32(_mm_slli_epi32::<8>(sh_qh), sh_ql));
        let sum_l = _mm_cvtepi32_ps(_mm_add_epi32(_mm_slli_epi32::<8>(sl_qh), sl_ql));
        let block_dot = _mm_fmadd_ps(sum_l, c_lo, _mm_mul_ps(sum_h, c_hi));
        let vd_k = kv_avx2_f16x4_to_ps(d_k_bits);
        let vscale = _mm_mul_ps(vd_k, _mm_set1_ps(*q.scales_lo.get_unchecked(b)));
        vtotal = _mm_fmadd_ps(block_dot, vscale, vtotal);
    }

    let mut out = [0.0f32; 4];
    _mm_storeu_ps(out.as_mut_ptr(), vtotal);
    out
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot1_q2_0_lloyd_q15_avx2(k_ptr: *const u8, q: &QueryQ15Block64) -> f32 {
    use std::arch::x86_64::*;
    let mask_03 = _mm_set1_epi8(0x03);
    let ones256 = _mm256_set1_epi16(1);
    let lut_hi256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(LLOYD_HI_PLUS1_LUT.0.as_ptr().cast()));
    let lut_lo256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(LLOYD_LO_PLUS1_LUT.0.as_ptr().cast()));
    let c_hi = LLOYD_MAX_Q2_CENTROIDS[3];
    let c_lo = LLOYD_MAX_Q2_CENTROIDS[2];
    let mut total = 0.0f32;

    let qh_base = q.q_hi.as_ptr();
    let ql_base = q.q_lo.as_ptr();

    for b in 0..q.n_blocks {
        let q_off = b * QK_Q2_0;
        let xh0 = _mm256_loadu_si256(qh_base.add(q_off).cast::<__m256i>());
        let xh1 = _mm256_loadu_si256(qh_base.add(q_off + 32).cast::<__m256i>());
        let xl0 = _mm256_loadu_si256(ql_base.add(q_off).cast::<__m256i>());
        let xl1 = _mm256_loadu_si256(ql_base.add(q_off + 32).cast::<__m256i>());

        let kp = k_ptr.add(b * BYTES_Q2_0);
        let d_k = f16_to_f32(u16::from_le_bytes([*kp, *kp.add(1)]));
        let raw = _mm_loadu_si128(kp.add(2).cast::<__m128i>());
        let c0 = _mm_and_si128(raw, mask_03);
        let c1 = _mm_and_si128(_mm_srli_epi16::<2>(raw), mask_03);
        let c2 = _mm_and_si128(_mm_srli_epi16::<4>(raw), mask_03);
        let c3 = _mm_and_si128(_mm_srli_epi16::<6>(raw), mask_03);
        let idx_lo = _mm256_set_m128i(c1, c0);
        let idx_hi = _mm256_set_m128i(c3, c2);

        let wh0 = _mm256_shuffle_epi8(lut_hi256, idx_lo);
        let wh1 = _mm256_shuffle_epi8(lut_hi256, idx_hi);
        let wl0 = _mm256_shuffle_epi8(lut_lo256, idx_lo);
        let wl1 = _mm256_shuffle_epi8(lut_lo256, idx_hi);

        let bias_qh = *q.sum_hi.get_unchecked(b);
        let bias_ql = *q.sum_lo.get_unchecked(b);
        let sh_qh = kv_avx2_hsum_i32(_mm256_add_epi32(
            _mm256_madd_epi16(_mm256_maddubs_epi16(wh0, xh0), ones256),
            _mm256_madd_epi16(_mm256_maddubs_epi16(wh1, xh1), ones256),
        )) - bias_qh;
        let sh_ql = kv_avx2_hsum_i32(_mm256_add_epi32(
            _mm256_madd_epi16(_mm256_maddubs_epi16(wh0, xl0), ones256),
            _mm256_madd_epi16(_mm256_maddubs_epi16(wh1, xl1), ones256),
        )) - bias_ql;
        let sl_qh = kv_avx2_hsum_i32(_mm256_add_epi32(
            _mm256_madd_epi16(_mm256_maddubs_epi16(wl0, xh0), ones256),
            _mm256_madd_epi16(_mm256_maddubs_epi16(wl1, xh1), ones256),
        )) - bias_qh;
        let sl_ql = kv_avx2_hsum_i32(_mm256_add_epi32(
            _mm256_madd_epi16(_mm256_maddubs_epi16(wl0, xl0), ones256),
            _mm256_madd_epi16(_mm256_maddubs_epi16(wl1, xl1), ones256),
        )) - bias_ql;

        let sum_h = ((sh_qh << 8) + sh_ql) as f32;
        let sum_l = ((sl_qh << 8) + sl_ql) as f32;
        total += (sum_h * c_hi + sum_l * c_lo) * (d_k * *q.scales_lo.get_unchecked(b));
    }
    total
}

/// Fused softmax output rescaling (`out *= alpha`) plus 4-token `Q4_0` Value
/// accumulation in AVX-512F ZMM registers (1 load + 1 store of `out_rot` per 4 tokens).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,f16c")]
unsafe fn axpy4_q4_0_f32_avx512(
    v_ptrs: [*const u8; 4],
    alpha: f32,
    weights: [f32; 4],
    out_rot: &mut [f32],
    n_blocks: usize,
) {
    use std::arch::x86_64::*;
    let mask_0f = _mm_set1_epi8(0x0f);
    let eight = _mm_set1_epi8(8);
    let o_base = out_rot.as_mut_ptr();

    for b in 0..n_blocks {
        let op = o_base.add(b * QK_Q4_0);
        let (mut o0, mut o1) = if alpha == 0.0 {
            (_mm512_setzero_ps(), _mm512_setzero_ps())
        } else if alpha == 1.0 {
            (_mm512_loadu_ps(op), _mm512_loadu_ps(op.add(16)))
        } else {
            let va = _mm512_set1_ps(alpha);
            (
                _mm512_mul_ps(_mm512_loadu_ps(op), va),
                _mm512_mul_ps(_mm512_loadu_ps(op.add(16)), va),
            )
        };

        let boff = b * BYTES_Q4_0;
        for t in 0..4 {
            let wt = weights[t];
            if wt <= 0.0 {
                continue;
            }
            let vp = v_ptrs[t].add(boff);
            let d = crate::engine::quant_kernels::f16_to_f32_avx512(u16::from_le_bytes([
                *vp,
                *vp.add(1),
            ]));
            let vwd = _mm512_set1_ps(wt * d);
            let raw = _mm_loadu_si128(vp.add(2).cast::<__m128i>());
            let lo_s8 = _mm_sub_epi8(_mm_and_si128(raw, mask_0f), eight);
            let hi_s8 = _mm_sub_epi8(_mm_and_si128(_mm_srli_epi16::<4>(raw), mask_0f), eight);
            let f_lo = _mm512_cvtepi32_ps(_mm512_cvtepi8_epi32(lo_s8));
            let f_hi = _mm512_cvtepi32_ps(_mm512_cvtepi8_epi32(hi_s8));
            o0 = _mm512_fmadd_ps(f_lo, vwd, o0);
            o1 = _mm512_fmadd_ps(f_hi, vwd, o1);
        }

        _mm512_storeu_ps(op, o0);
        _mm512_storeu_ps(op.add(16), o1);
    }
}

/// Fused softmax output rescaling (`out *= alpha`) plus 4-token `Q4_0` Value
/// accumulation in AVX2+FMA YMM registers (1 load + 1 store of `out_rot` per 4 tokens).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn axpy4_q4_0_f32_avx2(
    v_ptrs: [*const u8; 4],
    alpha: f32,
    weights: [f32; 4],
    out_rot: &mut [f32],
    n_blocks: usize,
) {
    use std::arch::x86_64::*;
    let mask_0f = _mm_set1_epi8(0x0f);
    let eight = _mm_set1_epi8(8);
    let o_base = out_rot.as_mut_ptr();

    for b in 0..n_blocks {
        let op = o_base.add(b * QK_Q4_0);
        let (mut o0, mut o1, mut o2, mut o3) = if alpha == 0.0 {
            let z = _mm256_setzero_ps();
            (z, z, z, z)
        } else if alpha == 1.0 {
            (
                _mm256_loadu_ps(op),
                _mm256_loadu_ps(op.add(8)),
                _mm256_loadu_ps(op.add(16)),
                _mm256_loadu_ps(op.add(24)),
            )
        } else {
            let va = _mm256_set1_ps(alpha);
            (
                _mm256_mul_ps(_mm256_loadu_ps(op), va),
                _mm256_mul_ps(_mm256_loadu_ps(op.add(8)), va),
                _mm256_mul_ps(_mm256_loadu_ps(op.add(16)), va),
                _mm256_mul_ps(_mm256_loadu_ps(op.add(24)), va),
            )
        };

        let boff = b * BYTES_Q4_0;
        for t in 0..4 {
            let wt = weights[t];
            if wt <= 0.0 {
                continue;
            }
            let vp = v_ptrs[t].add(boff);
            let vwd = _mm256_set1_ps(wt * f16_to_f32(u16::from_le_bytes([*vp, *vp.add(1)])));
            let raw = _mm_loadu_si128(vp.add(2).cast::<__m128i>());
            let lo_s8 = _mm_sub_epi8(_mm_and_si128(raw, mask_0f), eight);
            let hi_s8 = _mm_sub_epi8(_mm_and_si128(_mm_srli_epi16::<4>(raw), mask_0f), eight);

            let f0 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(lo_s8));
            let f1 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_srli_si128::<8>(lo_s8)));
            let f2 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(hi_s8));
            let f3 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_srli_si128::<8>(hi_s8)));

            o0 = _mm256_fmadd_ps(f0, vwd, o0);
            o1 = _mm256_fmadd_ps(f1, vwd, o1);
            o2 = _mm256_fmadd_ps(f2, vwd, o2);
            o3 = _mm256_fmadd_ps(f3, vwd, o3);
        }

        _mm256_storeu_ps(op, o0);
        _mm256_storeu_ps(op.add(8), o1);
        _mm256_storeu_ps(op.add(16), o2);
        _mm256_storeu_ps(op.add(24), o3);
    }
}

/// Fused softmax output rescaling (`out *= alpha`) plus 4-token Gaussian
/// Lloyd-Max `Q2_0` Value accumulation in AVX-512F ZMM registers.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,f16c")]
unsafe fn axpy4_q2_0_lloyd_f32_avx512(
    v_ptrs: [*const u8; 4],
    alpha: f32,
    weights: [f32; 4],
    out_rot: &mut [f32],
    n_blocks: usize,
) {
    use std::arch::x86_64::*;
    let [c0, c1, c2, c3] = LLOYD_MAX_Q2_CENTROIDS;
    let base_lut = _mm512_setr_ps(
        c0, c1, c2, c3, c0, c1, c2, c3, c0, c1, c2, c3, c0, c1, c2, c3,
    );
    let mask_03 = _mm_set1_epi8(0x03);
    let o_base = out_rot.as_mut_ptr();

    for b in 0..n_blocks {
        let boff = b * BYTES_Q2_0;
        let mut raws = [_mm_setzero_si128(); 4];
        let mut luts = [_mm512_setzero_ps(); 4];
        for t in 0..4 {
            if weights[t] > 0.0 {
                let vp = v_ptrs[t].add(boff);
                let wd = weights[t]
                    * crate::engine::quant_kernels::f16_to_f32_avx512(u16::from_le_bytes([
                        *vp,
                        *vp.add(1),
                    ]));
                luts[t] = _mm512_mul_ps(base_lut, _mm512_set1_ps(wd));
                raws[t] = _mm_loadu_si128(vp.add(2).cast::<__m128i>());
            }
        }

        let b_out = o_base.add(b * QK_Q2_0);
        for p in 0..4 {
            let op = b_out.add(p * 16);
            let mut o0 = if alpha == 0.0 {
                _mm512_setzero_ps()
            } else if alpha == 1.0 {
                _mm512_loadu_ps(op)
            } else {
                _mm512_mul_ps(_mm512_loadu_ps(op), _mm512_set1_ps(alpha))
            };

            for t in 0..4 {
                if weights[t] <= 0.0 {
                    continue;
                }
                let raw = raws[t];
                let pb = match p {
                    0 => _mm_and_si128(raw, mask_03),
                    1 => _mm_and_si128(_mm_srli_epi16::<2>(raw), mask_03),
                    2 => _mm_and_si128(_mm_srli_epi16::<4>(raw), mask_03),
                    _ => _mm_and_si128(_mm_srli_epi16::<6>(raw), mask_03),
                };
                let idx = _mm512_cvtepu8_epi32(pb);
                let vals = _mm512_permutexvar_ps(idx, luts[t]);
                o0 = _mm512_add_ps(o0, vals);
            }

            _mm512_storeu_ps(op, o0);
        }
    }
}

/// Fused softmax output rescaling (`out *= alpha`) plus 4-token Gaussian
/// Lloyd-Max `Q2_0` Value accumulation in AVX2+FMA YMM registers.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn axpy4_q2_0_lloyd_f32_avx2(
    v_ptrs: [*const u8; 4],
    alpha: f32,
    weights: [f32; 4],
    out_rot: &mut [f32],
    n_blocks: usize,
) {
    use std::arch::x86_64::*;
    let [c0, c1, c2, c3] = LLOYD_MAX_Q2_CENTROIDS;
    let base_lut = _mm256_setr_ps(c0, c1, c2, c3, c0, c1, c2, c3);
    let mask_03 = _mm_set1_epi8(0x03);
    let o_base = out_rot.as_mut_ptr();

    for b in 0..n_blocks {
        let boff = b * BYTES_Q2_0;
        let mut raws = [_mm_setzero_si128(); 4];
        let mut luts = [_mm256_setzero_ps(); 4];
        for t in 0..4 {
            if weights[t] > 0.0 {
                let vp = v_ptrs[t].add(boff);
                let wd = weights[t] * f16_to_f32(u16::from_le_bytes([*vp, *vp.add(1)]));
                luts[t] = _mm256_mul_ps(base_lut, _mm256_set1_ps(wd));
                raws[t] = _mm_loadu_si128(vp.add(2).cast::<__m128i>());
            }
        }

        let b_out = o_base.add(b * QK_Q2_0);
        for p in 0..4 {
            let op = b_out.add(p * 16);
            let (mut o0, mut o1) = if alpha == 0.0 {
                (_mm256_setzero_ps(), _mm256_setzero_ps())
            } else if alpha == 1.0 {
                (_mm256_loadu_ps(op), _mm256_loadu_ps(op.add(8)))
            } else {
                let va = _mm256_set1_ps(alpha);
                (
                    _mm256_mul_ps(_mm256_loadu_ps(op), va),
                    _mm256_mul_ps(_mm256_loadu_ps(op.add(8)), va),
                )
            };

            for t in 0..4 {
                if weights[t] <= 0.0 {
                    continue;
                }
                let raw = raws[t];
                let pb = match p {
                    0 => _mm_and_si128(raw, mask_03),
                    1 => _mm_and_si128(_mm_srli_epi16::<2>(raw), mask_03),
                    2 => _mm_and_si128(_mm_srli_epi16::<4>(raw), mask_03),
                    _ => _mm_and_si128(_mm_srli_epi16::<6>(raw), mask_03),
                };
                let idx_lo = _mm256_cvtepu8_epi32(pb);
                let idx_hi = _mm256_cvtepu8_epi32(_mm_srli_si128::<8>(pb));
                let f_lo = _mm256_permutevar8x32_ps(luts[t], idx_lo);
                let f_hi = _mm256_permutevar8x32_ps(luts[t], idx_hi);
                o0 = _mm256_add_ps(o0, f_lo);
                o1 = _mm256_add_ps(o1, f_hi);
            }

            _mm256_storeu_ps(op, o0);
            _mm256_storeu_ps(op.add(8), o1);
        }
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
    fwht_normalized_inplace_auto(buf, rot_block_size)?;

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
    fwht_normalized_inplace_auto(out_padded, rot_block_size)
}

fn encode_rotated_q2_0_into(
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
            "internal RotatedQ2_0 encode scratch ({}) smaller than padded_dim ({padded_dim})",
            large_scratch.len()
        );
        &mut large_scratch[..padded_dim]
    };

    buf[..src.len()].copy_from_slice(src);
    buf[src.len()..].fill(0.0);
    fwht_normalized_inplace_auto(buf, rot_block_size)?;

    let n_blocks = padded_dim / QK_Q2_0;
    for b in 0..n_blocks {
        let chunk: &[f32; QK_Q2_0] = buf[b * QK_Q2_0..(b + 1) * QK_Q2_0]
            .try_into()
            .expect("exact Q2_0 rotated chunk");
        let blk = quantize_rotated_q2_0_block(chunk);
        dst[b * BYTES_Q2_0..(b + 1) * BYTES_Q2_0].copy_from_slice(&blk);
    }
    Ok(())
}

fn decode_rotated_q2_0_padded(
    packed: &[u8],
    rot_block_size: usize,
    out_padded: &mut [f32],
) -> Result<()> {
    let n_blocks = packed.len() / BYTES_Q2_0;
    ensure!(
        out_padded.len() == n_blocks * QK_Q2_0,
        "RotatedQ2_0 decode buffer length {} does not match {} blocks ({})",
        out_padded.len(),
        n_blocks,
        n_blocks * QK_Q2_0
    );
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_Q2_0] = packed[b * BYTES_Q2_0..(b + 1) * BYTES_Q2_0]
            .try_into()
            .expect("exact Q2_0 block");
        let chunk: &mut [f32; QK_Q2_0] = (&mut out_padded[b * QK_Q2_0..(b + 1) * QK_Q2_0])
            .try_into()
            .expect("exact Q2_0 output chunk");
        dequantize_rotated_q2_0_block(blk, chunk);
    }
    fwht_normalized_inplace_auto(out_padded, rot_block_size)
}

fn encode_turboquant_k3_into(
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
            "internal TurboQuantK3V2 encode scratch ({}) smaller than padded_dim ({padded_dim})",
            large_scratch.len()
        );
        &mut large_scratch[..padded_dim]
    };

    buf[..src.len()].copy_from_slice(src);
    buf[src.len()..].fill(0.0);
    apply_turboquant_rademacher_d1_inplace(buf);
    fwht_normalized_inplace_auto(buf, rot_block_size)?;

    let n_blocks = padded_dim / QK_Q2_0;
    for b in 0..n_blocks {
        let chunk: &[f32; QK_Q2_0] = buf[b * QK_Q2_0..(b + 1) * QK_Q2_0]
            .try_into()
            .expect("exact TurboQuantK3 rotated chunk");
        let blk = quantize_turboquant_k3_block(chunk);
        dst[b * BYTES_TURBOQUANT_K3_0..(b + 1) * BYTES_TURBOQUANT_K3_0].copy_from_slice(&blk);
    }
    Ok(())
}

fn encode_turboquant_v2_into(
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
            "internal TurboQuantK3V2 V encode scratch ({}) smaller than padded_dim ({padded_dim})",
            large_scratch.len()
        );
        &mut large_scratch[..padded_dim]
    };

    buf[..src.len()].copy_from_slice(src);
    buf[src.len()..].fill(0.0);
    apply_turboquant_rademacher_d1_inplace(buf);
    fwht_normalized_inplace_auto(buf, rot_block_size)?;

    let n_blocks = padded_dim / QK_Q2_0;
    for b in 0..n_blocks {
        let chunk: &[f32; QK_Q2_0] = buf[b * QK_Q2_0..(b + 1) * QK_Q2_0]
            .try_into()
            .expect("exact TurboQuantV2 rotated chunk");
        let blk = quantize_rotated_q2_0_block(chunk);
        dst[b * BYTES_Q2_0..(b + 1) * BYTES_Q2_0].copy_from_slice(&blk);
    }
    Ok(())
}

fn decode_turboquant_k3_padded(
    packed: &[u8],
    rot_block_size: usize,
    out_padded: &mut [f32],
) -> Result<()> {
    let n_blocks = packed.len() / BYTES_TURBOQUANT_K3_0;
    ensure!(
        out_padded.len() == n_blocks * QK_Q2_0,
        "TurboQuantK3V2 K decode buffer length {} does not match {} blocks ({})",
        out_padded.len(),
        n_blocks,
        n_blocks * QK_Q2_0
    );
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_TURBOQUANT_K3_0] = packed
            [b * BYTES_TURBOQUANT_K3_0..(b + 1) * BYTES_TURBOQUANT_K3_0]
            .try_into()
            .expect("exact TurboQuantK3 block");
        let chunk: &mut [f32; QK_Q2_0] = (&mut out_padded[b * QK_Q2_0..(b + 1) * QK_Q2_0])
            .try_into()
            .expect("exact TurboQuantK3 output chunk");
        dequantize_turboquant_k3_block(blk, chunk);
    }
    fwht_normalized_inplace_auto(out_padded, rot_block_size)?;
    apply_turboquant_rademacher_d1_inplace(out_padded);
    Ok(())
}

fn decode_turboquant_v2_padded(
    packed: &[u8],
    rot_block_size: usize,
    out_padded: &mut [f32],
) -> Result<()> {
    let n_blocks = packed.len() / BYTES_Q2_0;
    ensure!(
        out_padded.len() == n_blocks * QK_Q2_0,
        "TurboQuantK3V2 V decode buffer length {} does not match {} blocks ({})",
        out_padded.len(),
        n_blocks,
        n_blocks * QK_Q2_0
    );
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_Q2_0] = packed[b * BYTES_Q2_0..(b + 1) * BYTES_Q2_0]
            .try_into()
            .expect("exact TurboQuantV2 block");
        let chunk: &mut [f32; QK_Q2_0] = (&mut out_padded[b * QK_Q2_0..(b + 1) * QK_Q2_0])
            .try_into()
            .expect("exact TurboQuantV2 output chunk");
        dequantize_rotated_q2_0_block(blk, chunk);
    }
    fwht_normalized_inplace_auto(out_padded, rot_block_size)?;
    apply_turboquant_rademacher_d1_inplace(out_padded);
    Ok(())
}

/// Deterministic top-2 salient channel finder within a 64-element group
/// (tie-breaking to the smallest index in `0..64` so CPU and GPU MSL/CUDA/HIP
/// shaders produce bit-identical salient outlier selections).
#[inline]
pub fn find_gsq_top2_salient_64(group: &[f32; QK_GSQ_Q4]) -> (u8, u8, u16, u16) {
    let mut idx0 = 0usize;
    let mut max0 = -1.0f32;
    let mut idx1 = 1usize;
    let mut max1 = -1.0f32;
    for (i, &raw) in group.iter().enumerate() {
        let av = if raw.is_finite() { raw.abs() } else { 0.0 };
        if av > max0 {
            max1 = max0;
            idx1 = idx0;
            max0 = av;
            idx0 = i;
        } else if av > max1 {
            max1 = av;
            idx1 = i;
        }
    }
    if idx1 == idx0 {
        idx1 = usize::from(idx0 == 0);
    }
    let s0 = if group[idx0].is_finite() {
        f32_to_f16(group[idx0])
    } else {
        0u16
    };
    let s1 = if group[idx1].is_finite() {
        f32_to_f16(group[idx1])
    } else {
        0u16
    };
    (idx0 as u8, idx1 as u8, s0, s1)
}

/// Encode a head vector into [`KvPrecision::GsqQ4_0`] split-plane storage:
/// - `[0 .. n_groups * 36]`: contiguous FWHT-rotated `Q4_0` residual blocks
/// - `[n_groups * 36 .. n_groups * 42]`: 6-byte salient FP16 outlier trailers
///   (`[i0, i1, s0_lo, s0_hi, s1_lo, s1_hi]`) per 64-element group.
pub fn encode_gsq_q4_0_into(
    src: &[f32],
    padded_dim: usize,
    rot_block_size: usize,
    large_scratch: &mut [f32],
    dst: &mut [u8],
) -> Result<()> {
    let n_groups = padded_dim / QK_GSQ_Q4;
    let n_q4_blocks = n_groups * 2;
    let bulk_bytes = n_q4_blocks * BYTES_Q4_0;
    ensure!(
        dst.len() == n_groups * BYTES_GSQ_Q4,
        "GsqQ4_0 encode destination length {} does not match {} groups ({})",
        dst.len(),
        n_groups,
        n_groups * BYTES_GSQ_Q4
    );

    let mut stack = [0.0f32; STACK_HEAD_SCRATCH_CAP];
    let buf: &mut [f32] = if padded_dim <= STACK_HEAD_SCRATCH_CAP {
        &mut stack[..padded_dim]
    } else {
        ensure!(
            large_scratch.len() >= padded_dim,
            "internal GsqQ4_0 encode scratch ({}) smaller than padded_dim ({padded_dim})",
            large_scratch.len()
        );
        &mut large_scratch[..padded_dim]
    };

    buf[..src.len()].copy_from_slice(src);
    buf[src.len()..].fill(0.0);

    for g in 0..n_groups {
        let base = g * QK_GSQ_Q4;
        let grp: &[f32; QK_GSQ_Q4] = buf[base..base + QK_GSQ_Q4]
            .try_into()
            .expect("exact 64-elem GSQ group");
        let (i0, i1, s0_bits, s1_bits) = find_gsq_top2_salient_64(grp);
        buf[base + usize::from(i0)] -= f16_to_f32_fast(s0_bits);
        buf[base + usize::from(i1)] -= f16_to_f32_fast(s1_bits);

        let tr = &mut dst
            [bulk_bytes + g * BYTES_GSQ_Q4_SALIENT..bulk_bytes + (g + 1) * BYTES_GSQ_Q4_SALIENT];
        let b0 = s0_bits.to_le_bytes();
        let b1 = s1_bits.to_le_bytes();
        tr[0] = i0;
        tr[1] = i1;
        tr[2] = b0[0];
        tr[3] = b0[1];
        tr[4] = b1[0];
        tr[5] = b1[1];
    }

    fwht_normalized_inplace_auto(buf, rot_block_size)?;

    for b in 0..n_q4_blocks {
        let chunk: &[f32; QK_Q4_0] = buf[b * QK_Q4_0..(b + 1) * QK_Q4_0]
            .try_into()
            .expect("exact Q4_0 rotated chunk");
        let blk = quantize_q4_0_block(chunk);
        dst[b * BYTES_Q4_0..(b + 1) * BYTES_Q4_0].copy_from_slice(&blk);
    }
    Ok(())
}

/// Decode a packed [`KvPrecision::GsqQ4_0`] head vector into `out_padded`.
pub fn decode_gsq_q4_0_padded(
    packed: &[u8],
    rot_block_size: usize,
    out_padded: &mut [f32],
) -> Result<()> {
    ensure!(
        packed.len().is_multiple_of(BYTES_GSQ_Q4),
        "GsqQ4_0 buffer length {} is not a multiple of {BYTES_GSQ_Q4}",
        packed.len()
    );
    let n_groups = packed.len() / BYTES_GSQ_Q4;
    ensure!(
        out_padded.len() == n_groups * QK_GSQ_Q4,
        "GsqQ4_0 decode buffer length {} does not match {} groups ({})",
        out_padded.len(),
        n_groups,
        n_groups * QK_GSQ_Q4
    );
    let bulk_bytes = n_groups * 2 * BYTES_Q4_0;
    decode_rotated_q4_0_padded(&packed[..bulk_bytes], rot_block_size, out_padded)?;
    let trailer = &packed[bulk_bytes..];
    for g in 0..n_groups {
        let tr = &trailer[g * BYTES_GSQ_Q4_SALIENT..(g + 1) * BYTES_GSQ_Q4_SALIENT];
        let base = g * QK_GSQ_Q4;
        let idx0 = base + usize::from(tr[0] & 63);
        let idx1 = base + usize::from(tr[1] & 63);
        let s0 = f16_to_f32_fast(u16::from_le_bytes([tr[2], tr[3]]));
        let s1 = f16_to_f32_fast(u16::from_le_bytes([tr[4], tr[5]]));
        out_padded[idx0] += s0;
        out_padded[idx1] += s1;
    }
    Ok(())
}

#[inline]
fn gsq_salient_dot(trailer: &[u8], q_pad: &[f32], n_groups: usize) -> f32 {
    let mut sum = 0.0f32;
    for g in 0..n_groups {
        let tr = &trailer[g * BYTES_GSQ_Q4_SALIENT..(g + 1) * BYTES_GSQ_Q4_SALIENT];
        let base = g * QK_GSQ_Q4;
        let idx0 = base + usize::from(tr[0] & 63);
        let idx1 = base + usize::from(tr[1] & 63);
        let s0 = f16_to_f32_fast(u16::from_le_bytes([tr[2], tr[3]]));
        let s1 = f16_to_f32_fast(u16::from_le_bytes([tr[4], tr[5]]));
        sum += q_pad[idx0] * s0 + q_pad[idx1] * s1;
    }
    sum
}

/// Fused GQA-4 salient trailer dot product: unpacks each group's top-2 indices
/// and FP16 outlier values ONCE and accumulates across all 4 query heads.
#[cfg(target_arch = "aarch64")]
#[inline]
fn gsq_salient_dot4(
    trailer: &[u8],
    q_4heads: &[f32],
    head_dim: usize,
    n_groups: usize,
) -> [f32; 4] {
    let q0 = &q_4heads[0..head_dim];
    let q1 = &q_4heads[head_dim..2 * head_dim];
    let q2 = &q_4heads[2 * head_dim..3 * head_dim];
    let q3 = &q_4heads[3 * head_dim..4 * head_dim];
    let mut s = [0.0f32; 4];
    for g in 0..n_groups {
        let tr = &trailer[g * BYTES_GSQ_Q4_SALIENT..(g + 1) * BYTES_GSQ_Q4_SALIENT];
        let base = g * QK_GSQ_Q4;
        let idx0 = base + usize::from(tr[0] & 63);
        let idx1 = base + usize::from(tr[1] & 63);
        let v0 = f16_to_f32_fast(u16::from_le_bytes([tr[2], tr[3]]));
        let v1 = f16_to_f32_fast(u16::from_le_bytes([tr[4], tr[5]]));
        s[0] += q0[idx0] * v0 + q0[idx1] * v1;
        s[1] += q1[idx0] * v0 + q1[idx1] * v1;
        s[2] += q2[idx0] * v0 + q2[idx1] * v1;
        s[3] += q3[idx0] * v0 + q3[idx1] * v1;
    }
    s
}

#[inline]
fn gsq_salient_axpy(trailer: &[u8], weight: f32, out_sal: &mut [f32], n_groups: usize) {
    for g in 0..n_groups {
        let tr = &trailer[g * BYTES_GSQ_Q4_SALIENT..(g + 1) * BYTES_GSQ_Q4_SALIENT];
        let base = g * QK_GSQ_Q4;
        let idx0 = base + usize::from(tr[0] & 63);
        let idx1 = base + usize::from(tr[1] & 63);
        let s0 = f16_to_f32_fast(u16::from_le_bytes([tr[2], tr[3]]));
        let s1 = f16_to_f32_fast(u16::from_le_bytes([tr[4], tr[5]]));
        out_sal[idx0] += weight * s0;
        out_sal[idx1] += weight * s1;
    }
}

#[inline]
fn fwht_eval_single_coord(rot_vec: &[f32], rot_block_size: usize, coord_idx: usize) -> f32 {
    let blk_base = (coord_idx / rot_block_size) * rot_block_size;
    let local_r = coord_idx % rot_block_size;
    let blk = &rot_vec[blk_base..blk_base + rot_block_size];
    let mut acc = 0.0f32;
    for (c, &val) in blk.iter().enumerate() {
        if ((local_r & c).count_ones() & 1) == 0 {
            acc += val;
        } else {
            acc -= val;
        }
    }
    acc / (rot_block_size as f32).sqrt()
}

#[inline]
fn fwht_scatter_single_coord(
    out_rot: &mut [f32],
    rot_block_size: usize,
    coord_idx: usize,
    scaled_val: f32,
) {
    if scaled_val == 0.0 {
        return;
    }
    let blk_base = (coord_idx / rot_block_size) * rot_block_size;
    let local_r = coord_idx % rot_block_size;
    let delta = scaled_val / (rot_block_size as f32).sqrt();
    let blk = &mut out_rot[blk_base..blk_base + rot_block_size];
    for (c, dst) in blk.iter_mut().enumerate() {
        if ((local_r & c).count_ones() & 1) == 0 {
            *dst += delta;
        } else {
            *dst -= delta;
        }
    }
}

fn vec_dot_gsq_q4_0_rotated(
    packed: &[u8],
    q_rot_padded: &[f32],
    rot_block_size: usize,
    isa: CpuIsa,
) -> Result<f32> {
    let n_groups = q_rot_padded.len() / QK_GSQ_Q4;
    let bulk_bytes = n_groups * 2 * BYTES_Q4_0;
    let mut dot = vec_dot_q4_0_f32(&packed[..bulk_bytes], q_rot_padded, isa)?;
    let trailer = &packed[bulk_bytes..];
    for g in 0..n_groups {
        let tr = &trailer[g * BYTES_GSQ_Q4_SALIENT..(g + 1) * BYTES_GSQ_Q4_SALIENT];
        let base = g * QK_GSQ_Q4;
        let idx0 = base + usize::from(tr[0] & 63);
        let idx1 = base + usize::from(tr[1] & 63);
        let s0 = f16_to_f32_fast(u16::from_le_bytes([tr[2], tr[3]]));
        let s1 = f16_to_f32_fast(u16::from_le_bytes([tr[4], tr[5]]));
        if s0 != 0.0 {
            dot += fwht_eval_single_coord(q_rot_padded, rot_block_size, idx0) * s0;
        }
        if s1 != 0.0 {
            dot += fwht_eval_single_coord(q_rot_padded, rot_block_size, idx1) * s1;
        }
    }
    Ok(dot)
}

fn axpy_gsq_q4_0_rotated(
    packed: &[u8],
    weight: f32,
    out_rot_padded: &mut [f32],
    rot_block_size: usize,
    isa: CpuIsa,
) -> Result<()> {
    let n_groups = out_rot_padded.len() / QK_GSQ_Q4;
    let bulk_bytes = n_groups * 2 * BYTES_Q4_0;
    axpy_q4_0_f32(&packed[..bulk_bytes], weight, out_rot_padded, isa)?;
    let trailer = &packed[bulk_bytes..];
    for g in 0..n_groups {
        let tr = &trailer[g * BYTES_GSQ_Q4_SALIENT..(g + 1) * BYTES_GSQ_Q4_SALIENT];
        let base = g * QK_GSQ_Q4;
        let idx0 = base + usize::from(tr[0] & 63);
        let idx1 = base + usize::from(tr[1] & 63);
        let s0 = f16_to_f32_fast(u16::from_le_bytes([tr[2], tr[3]]));
        let s1 = f16_to_f32_fast(u16::from_le_bytes([tr[4], tr[5]]));
        fwht_scatter_single_coord(out_rot_padded, rot_block_size, idx0, weight * s0);
        fwht_scatter_single_coord(out_rot_padded, rot_block_size, idx1, weight * s1);
    }
    Ok(())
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
    /// memory and `O(1)` FWHT rotations for rotated precisions
    /// ([`KvPrecision::RotatedQ4_0`], [`KvPrecision::RotatedQ4K2V`],
    /// [`KvPrecision::RotatedQ2_0`]).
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

    /// Head-parallel GQA FlashAttention-2 across all `n_q_heads` query heads
    /// on attention `layer_idx` across `valid_range`.
    #[allow(clippy::too_many_arguments)]
    pub fn flash_attention_heads(
        &self,
        layer_idx: usize,
        valid_range: Range<usize>,
        n_q_heads: usize,
        q_heads: &[f32],
        scale: f32,
        attn_logit_softcap: Option<f32>,
        out_heads: &mut [f32],
        isa: CpuIsa,
        num_threads: usize,
    ) -> Result<()> {
        self.attention_layer(layer_idx)?.flash_attention_heads(
            valid_range,
            n_q_heads,
            q_heads,
            scale,
            attn_logit_softcap,
            out_heads,
            isa,
            num_threads,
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

    /// Cryptographically zeroize all KV pages, scratch buffers, and recurrent
    /// states across every layer, freeing KV page heap allocations and
    /// resetting `seq_len` to `0` while keeping the cache valid for reuse.
    pub fn zeroize_and_clear(&mut self) {
        self.seq_len.zeroize();
        for layer in &mut self.layers {
            match layer {
                LayerStorage::Attention(attn) => attn.zeroize_and_clear(),
                LayerStorage::ShortConv(sc) => sc.zeroize_and_clear(),
                LayerStorage::GatedDeltaNet(gdn) => gdn.zeroize_and_clear(),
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

    /// Cryptographically zeroize all SWA ring pages and recurrent state
    /// snapshots retained in this checkpoint and reset its counters to zero.
    pub fn zeroize_and_clear(&mut self) {
        self.seq_len.zeroize();
        self.token_hash.zeroize();
        for layer in &mut self.layers {
            match layer {
                LayerCheckpoint::FullAttention { tokens_written } => {
                    tokens_written.zeroize();
                }
                LayerCheckpoint::SlidingWindow {
                    tokens_written,
                    evicted_before,
                    pages,
                    ..
                } => {
                    for page in pages.iter_mut() {
                        page.zeroize_and_clear();
                    }
                    pages.clear();
                    pages.shrink_to_fit();
                    tokens_written.zeroize();
                    evicted_before.zeroize();
                }
                LayerCheckpoint::ShortConv(sc) => sc.zeroize_and_clear(),
                LayerCheckpoint::GatedDeltaNet(gdn) => gdn.zeroize_and_clear(),
            }
        }
        self.layers.clear();
        self.layers.shrink_to_fit();
    }
}

impl Drop for KvPrefixCheckpoint {
    fn drop(&mut self) {
        self.zeroize_and_clear();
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
    /// Exact worst-case KV bytes at `requested_context` in
    /// [`KvPrecision::RotatedQ4K2V`].
    #[serde(default)]
    pub rotated_q4k2v_kv_bytes: u64,
    /// Exact worst-case KV bytes at `requested_context` in
    /// [`KvPrecision::TurboQuantK3V2`].
    #[serde(default)]
    pub turboquant_k3v2_kv_bytes: u64,
    /// Exact worst-case KV bytes at `requested_context` in
    /// [`KvPrecision::RotatedQ2_0`].
    #[serde(default)]
    pub rotated_q2_0_kv_bytes: u64,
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
/// 4. [`KvPrecision::RotatedQ4K2V`] if `weights + recurrent + q4k2v_kv <= usable_ram`
///    (preserves full `requested_ctx` with 4-bit key fidelity and 2-bit values).
/// 5. [`KvPrecision::TurboQuantK3V2`] if `weights + recurrent + tq_k3v2_kv <= usable_ram`
///    (unbiased 2-bit Lloyd-Max + 1-bit QJL keys and 2-bit values, 5.57x smaller than F16).
/// 6. [`KvPrecision::RotatedQ2_0`] if `weights + recurrent + q2_rot_kv <= usable_ram`
///    (preserves ultra-long `requested_ctx` on tight 4 GB mobile budgets).
/// 7. Otherwise solves for the largest safe `effective_context <= requested_ctx`
///    that fits without OOM (preferring `RotatedQ4_0` when at least one page
///    fits, stepping down to `RotatedQ4K2V` / `TurboQuantK3V2` / `RotatedQ2_0`
///    on extreme budgets).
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
    let rotated_q4k2v_kv_bytes =
        measure_kv_bytes(layer_specs, KvPrecision::RotatedQ4K2V, requested_ctx);
    let turboquant_k3v2_kv_bytes =
        measure_kv_bytes(layer_specs, KvPrecision::TurboQuantK3V2, requested_ctx);
    let rotated_q2_0_kv_bytes =
        measure_kv_bytes(layer_specs, KvPrecision::RotatedQ2_0, requested_ctx);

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
            rotated_q4k2v_kv_bytes,
            turboquant_k3v2_kv_bytes,
            rotated_q2_0_kv_bytes,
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
            rotated_q4k2v_kv_bytes,
            turboquant_k3v2_kv_bytes,
            rotated_q2_0_kv_bytes,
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
            rotated_q4k2v_kv_bytes,
            turboquant_k3v2_kv_bytes,
            rotated_q2_0_kv_bytes,
            planned_kv_bytes: rotated_q4_0_kv_bytes,
            reason: format!(
                "Selected RotatedQ4_0 KV ({} MiB vs {} MiB Q8_0 / {} MiB F16) to preserve full ctx={requested_ctx} on constrained RAM",
                bytes_to_mib_ceil(rotated_q4_0_kv_bytes),
                bytes_to_mib_ceil(q8_0_kv_bytes),
                bytes_to_mib_ceil(f16_kv_bytes),
            ),
        };
    }

    if fits_precision(rotated_q4k2v_kv_bytes) {
        return KvCacheBudgetPlan {
            recommended_precision: KvPrecision::RotatedQ4K2V,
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
            rotated_q4k2v_kv_bytes,
            turboquant_k3v2_kv_bytes,
            rotated_q2_0_kv_bytes,
            planned_kv_bytes: rotated_q4k2v_kv_bytes,
            reason: format!(
                "Selected RotatedQ4K2V KV ({} MiB vs {} MiB RotatedQ4_0 / {} MiB F16) to preserve full ctx={requested_ctx} with 4-bit key fidelity",
                bytes_to_mib_ceil(rotated_q4k2v_kv_bytes),
                bytes_to_mib_ceil(rotated_q4_0_kv_bytes),
                bytes_to_mib_ceil(f16_kv_bytes),
            ),
        };
    }

    if fits_precision(turboquant_k3v2_kv_bytes) {
        return KvCacheBudgetPlan {
            recommended_precision: KvPrecision::TurboQuantK3V2,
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
            rotated_q4k2v_kv_bytes,
            turboquant_k3v2_kv_bytes,
            rotated_q2_0_kv_bytes,
            planned_kv_bytes: turboquant_k3v2_kv_bytes,
            reason: format!(
                "Selected TurboQuantK3V2+QJL KV ({} MiB vs {} MiB RotatedQ4_0 / {} MiB F16) to preserve full ctx={requested_ctx} with unbiased QJL keys",
                bytes_to_mib_ceil(turboquant_k3v2_kv_bytes),
                bytes_to_mib_ceil(rotated_q4_0_kv_bytes),
                bytes_to_mib_ceil(f16_kv_bytes),
            ),
        };
    }

    if fits_precision(rotated_q2_0_kv_bytes) {
        return KvCacheBudgetPlan {
            recommended_precision: KvPrecision::RotatedQ2_0,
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
            rotated_q4k2v_kv_bytes,
            turboquant_k3v2_kv_bytes,
            rotated_q2_0_kv_bytes,
            planned_kv_bytes: rotated_q2_0_kv_bytes,
            reason: format!(
                "Selected RotatedQ2_0 TurboQuant KV ({} MiB vs {} MiB RotatedQ4_0 / {} MiB F16) to preserve ultra-long ctx={requested_ctx} on constrained RAM",
                bytes_to_mib_ceil(rotated_q2_0_kv_bytes),
                bytes_to_mib_ceil(rotated_q4_0_kv_bytes),
                bytes_to_mib_ceil(f16_kv_bytes),
            ),
        };
    }

    // Even RotatedQ2_0 at requested_ctx exceeds usable RAM. Check if weights +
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
            rotated_q4k2v_kv_bytes,
            turboquant_k3v2_kv_bytes,
            rotated_q2_0_kv_bytes,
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
    // KV + fixed recurrent state fits inside kv_budget_bytes. Prefer
    // RotatedQ4_0 when at least one page fits; step down to RotatedQ4K2V /
    // TurboQuantK3V2 / RotatedQ2_0 when memory is too tight for even a single
    // RotatedQ4_0 page.
    let kv_only_budget = kv_budget_bytes.saturating_sub(recurrent_state_bytes);
    let max_ctx_for = |prec: KvPrecision| -> usize {
        let mut lo = 0usize;
        let mut hi = requested_ctx;
        while lo < hi {
            let mid = lo + (hi - lo).div_ceil(2);
            let bytes = measure_kv_bytes(layer_specs, prec, mid);
            if bytes <= kv_only_budget {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        if lo >= DEFAULT_KV_PAGE_TOKENS && lo < requested_ctx {
            (lo / DEFAULT_KV_PAGE_TOKENS) * DEFAULT_KV_PAGE_TOKENS
        } else {
            lo
        }
    };

    let (capped_precision, effective_context) = {
        let q4_ctx = max_ctx_for(KvPrecision::RotatedQ4_0);
        if q4_ctx >= DEFAULT_KV_PAGE_TOKENS || q4_ctx == requested_ctx {
            (KvPrecision::RotatedQ4_0, q4_ctx)
        } else {
            let q4k2v_ctx = max_ctx_for(KvPrecision::RotatedQ4K2V);
            if q4k2v_ctx >= DEFAULT_KV_PAGE_TOKENS {
                (KvPrecision::RotatedQ4K2V, q4k2v_ctx)
            } else {
                let tq_ctx = max_ctx_for(KvPrecision::TurboQuantK3V2);
                if tq_ctx >= DEFAULT_KV_PAGE_TOKENS {
                    (KvPrecision::TurboQuantK3V2, tq_ctx)
                } else {
                    let q2_ctx = max_ctx_for(KvPrecision::RotatedQ2_0);
                    if q2_ctx > q4_ctx {
                        (KvPrecision::RotatedQ2_0, q2_ctx)
                    } else {
                        (KvPrecision::RotatedQ4_0, q4_ctx)
                    }
                }
            }
        }
    };
    let planned_kv_bytes = measure_kv_bytes(layer_specs, capped_precision, effective_context);
    let fits_in_ram = effective_context > 0 || requested_ctx == 0;

    KvCacheBudgetPlan {
        recommended_precision: capped_precision,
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
        rotated_q4k2v_kv_bytes,
        turboquant_k3v2_kv_bytes,
        rotated_q2_0_kv_bytes,
        planned_kv_bytes,
        reason: format!(
            "Capped context from {requested_ctx} to {effective_context} with {capped_precision} KV ({} MiB) to stay within {} MiB KV budget without OOM",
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
    /// under tight RAM or demand-paged mmap streaming, stepping down to
    /// `RotatedQ4K2V` / `TurboQuantK3V2` / `RotatedQ2_0` on ultra-long contexts
    /// or tight 4 GB mobile budgets).
    pub precision: KvPrecision,
    /// Effective context limit (`<= requested_ctx`), safely capped to prevent
    /// OOM.
    pub effective_context: usize,
    /// `true` when total model weight bytes exceeded immediately available host
    /// RAM and the engine fell back to read-only OS demand-paged `mmap`
    /// streaming with rotated KV compression.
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
            KvPrecision::GsqQ4_0 => KvPrecision::GsqQ4_0,
            KvPrecision::RotatedQ4_0 => KvPrecision::RotatedQ4_0,
            KvPrecision::RotatedQ4K2V => KvPrecision::RotatedQ4K2V,
            KvPrecision::TurboQuantK3V2 => KvPrecision::TurboQuantK3V2,
            KvPrecision::RotatedQ2_0 => KvPrecision::RotatedQ2_0,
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
    // MapViewOfFile). Budget dirty memory (fixed recurrent state + rotated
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
        "insufficient RAM even for demand-paged mmap streaming + rotated KV: {}",
        streaming_plan.reason
    );

    let precision = select_streaming_fallback_kv_precision(streaming_plan.recommended_precision);

    Ok(AutoKvSelection {
        precision,
        effective_context: streaming_plan.effective_context,
        mmap_streaming_fallback: true,
        reason: format!(
            "Weights ({} MiB) exceed immediately free RAM ({available_ram_mb} MiB); using read-only mmap demand paging + {precision} KV at ctx={} (dirty budget {dirty_budget_mb} MiB)",
            bytes_to_mib_ceil(weight_bytes),
            streaming_plan.effective_context,
        ),
    })
}

#[inline]
fn select_streaming_fallback_kv_precision(recommended: KvPrecision) -> KvPrecision {
    match recommended {
        KvPrecision::GsqQ4_0 => KvPrecision::GsqQ4_0,
        KvPrecision::RotatedQ2_0 => KvPrecision::RotatedQ2_0,
        KvPrecision::TurboQuantK3V2 => KvPrecision::TurboQuantK3V2,
        KvPrecision::RotatedQ4K2V => KvPrecision::RotatedQ4K2V,
        _ => KvPrecision::RotatedQ4_0,
    }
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

/// Validate or safely cap `requested_ctx` for an explicitly requested
/// [`KvPrecision`] (`--kv`) against measured host RAM (`AGENTS.md` Rule 4 & 5).
///
/// - Fails closed (`Err`) when `requested_ctx == 0` or `!hw.ram_available_measured`
///   (matching [`measured_available_ram_mb_for_auto_kv`] so native servers never
///   skip the RAM fit check or advertise an unverified `max_context` on `/health`).
/// - When `hw.ram_available_measured` is `true`, enforces the same weight +
///   recurrent state + OS headroom (or demand-paged `mmap` streaming dirty
///   budget) fit check as [`resolve_auto_kv_plan_with_provenance`]: returns a
///   typed error when `context_explicit` and `requested_ctx` cannot fit, and
///   safely caps an implicit context window (`!context_explicit`) to avoid OOM.
pub fn resolve_explicit_kv_context_with_provenance(
    hw: &super::hardware_probe::HardwareProfile,
    explicit_precision: KvPrecision,
    weight_bytes: u64,
    is_mmap: bool,
    layer_specs: &[KvLayerSpec],
    requested_ctx: usize,
    context_explicit: bool,
) -> Result<(usize, Option<String>)> {
    ensure!(
        requested_ctx > 0,
        "cannot initialize {explicit_precision} KV cache with zero context window (`requested_ctx == 0`)"
    );
    let available_ram_mb = measured_available_ram_mb_for_auto_kv(hw).map_err(|_| {
        anyhow::anyhow!(
            "cannot verify {explicit_precision} KV cache fit for ctx={requested_ctx}: host available RAM could not be measured"
        )
    })?;
    ensure!(
        available_ram_mb > 0,
        "insufficient RAM to safely initialize {explicit_precision} KV cache: measured available host RAM is 0 MiB"
    );

    let budget_for_ram_mb = |ram_mb: u64, counted_weights: u64| -> Option<u64> {
        let ram_bytes = ram_mb.saturating_mul(1024 * 1024);
        let fifteen_pct = ram_bytes.saturating_mul(15) / 100;
        let os_headroom = fifteen_pct
            .clamp(MIN_OS_HEADROOM_BYTES, MAX_OS_HEADROOM_BYTES)
            .min(ram_bytes / 2);
        let usable = ram_bytes.saturating_sub(os_headroom);
        if counted_weights > usable {
            return None;
        }
        let kv_budget = usable - counted_weights;
        let recurrent = measure_recurrent_state_bytes(layer_specs);
        if recurrent > kv_budget {
            return None;
        }
        Some(kv_budget - recurrent)
    };

    let (kv_only_budget, mmap_streaming) = match budget_for_ram_mb(available_ram_mb, weight_bytes) {
        Some(b) => (b, false),
        None => {
            if !is_mmap {
                bail!(
                    "insufficient RAM to safely initialize {explicit_precision} KV cache (non-mmap heap weights, {} MiB weights vs {available_ram_mb} MiB available RAM)",
                    bytes_to_mib_ceil(weight_bytes),
                );
            }
            let dirty_budget_mb = available_ram_mb / 2;
            ensure!(
                dirty_budget_mb > 0,
                "insufficient RAM even for demand-paged mmap streaming + {explicit_precision} KV: available host RAM is {available_ram_mb} MiB"
            );
            let Some(b) = budget_for_ram_mb(dirty_budget_mb, 0) else {
                bail!(
                    "insufficient RAM even for demand-paged mmap streaming + {explicit_precision} KV ({available_ram_mb} MiB available)"
                );
            };
            (b, true)
        }
    };

    if measure_kv_bytes(layer_specs, explicit_precision, requested_ctx) <= kv_only_budget {
        let warn_reason = mmap_streaming.then(|| {
            format!(
                "Weights ({} MiB) exceed immediately free RAM ({available_ram_mb} MiB); using read-only mmap demand paging + explicit {explicit_precision} KV at ctx={requested_ctx}",
                bytes_to_mib_ceil(weight_bytes),
            )
        });
        return Ok((requested_ctx, warn_reason));
    }

    let mut lo = 0usize;
    let mut hi = requested_ctx;
    while lo < hi {
        let mid = lo + (hi - lo).div_ceil(2);
        if measure_kv_bytes(layer_specs, explicit_precision, mid) <= kv_only_budget {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let max_fit_ctx = if lo >= DEFAULT_KV_PAGE_TOKENS && lo < requested_ctx {
        (lo / DEFAULT_KV_PAGE_TOKENS) * DEFAULT_KV_PAGE_TOKENS
    } else {
        lo
    };

    if context_explicit {
        bail!(
            "explicitly configured context window ({requested_ctx} tokens) exceeds safe host RAM budget ({available_ram_mb} MiB available) with explicit {explicit_precision} KV: maximum fitting context is {max_fit_ctx} tokens. Lower `--ctx-size` / `context_length` to <= {max_fit_ctx} or free host RAM (or use `RotatedQ4_0` / `--kv q4-rot`)",
        );
    }

    ensure!(
        max_fit_ctx > 0,
        "insufficient RAM to safely initialize explicit {explicit_precision} KV cache ({available_ram_mb} MiB available)"
    );

    let reason = format!(
        "Capped context from {requested_ctx} to {max_fit_ctx} with explicit {explicit_precision} KV ({} MiB) to stay within {} MiB KV budget without OOM",
        bytes_to_mib_ceil(measure_kv_bytes(layer_specs, explicit_precision, max_fit_ctx)),
        bytes_to_mib_ceil(kv_only_budget),
    );
    Ok((max_fit_ctx, Some(reason)))
}

/// Resolve a compressed-first (`GSQ` / `TurboQuant`) automatic KV-cache plan
/// starting from `preferred_compressed` (`GsqQ4_0` or `RotatedQ4K2V`) rather
/// than uncompressed/8-bit `F16`/`Q8_0`, stepping down strictly along the
/// 3-4 bit compressed ladder (`GsqQ4_0 -> RotatedQ4_0 -> RotatedQ4K2V ->
/// TurboQuantK3V2`) without admitting 2-bit `RotatedQ2_0` unless explicitly
/// requested as `preferred_compressed`.
///
/// Fails closed (`Err`) rather than ever returning an over-budget selection
/// when `context_explicit` cannot fit or when even 1 token exceeds the safe
/// RAM/KV budget.
pub fn resolve_compressed_auto_kv_plan_with_provenance(
    available_ram_mb: u64,
    weight_bytes: u64,
    is_mmap: bool,
    layer_specs: &[KvLayerSpec],
    requested_ctx: usize,
    preferred_compressed: KvPrecision,
    context_explicit: bool,
) -> Result<AutoKvSelection> {
    let base = resolve_auto_kv_plan_with_provenance(
        available_ram_mb,
        weight_bytes,
        is_mmap,
        layer_specs,
        requested_ctx,
        context_explicit,
    )?;

    let available_ram_bytes = available_ram_mb.saturating_mul(1024 * 1024);
    let fifteen_pct = available_ram_bytes.saturating_mul(15) / 100;
    let os_headroom_bytes = fifteen_pct
        .clamp(MIN_OS_HEADROOM_BYTES, MAX_OS_HEADROOM_BYTES)
        .min(available_ram_bytes / 2);
    let usable_ram_bytes = available_ram_bytes.saturating_sub(os_headroom_bytes);
    let kv_budget_bytes = if base.mmap_streaming_fallback {
        let dirty_bytes = (available_ram_mb / 2).saturating_mul(1024 * 1024);
        let dirty_headroom = (dirty_bytes.saturating_mul(15) / 100)
            .clamp(MIN_OS_HEADROOM_BYTES, MAX_OS_HEADROOM_BYTES)
            .min(dirty_bytes / 2);
        dirty_bytes.saturating_sub(dirty_headroom)
    } else {
        usable_ram_bytes.saturating_sub(weight_bytes)
    };
    let recurrent_bytes = measure_recurrent_state_bytes(layer_specs);
    ensure!(
        recurrent_bytes <= kv_budget_bytes,
        "insufficient host RAM ({available_ram_mb} MiB available): fixed recurrent state ({} MiB) exceeds compressed KV budget ({} MiB)",
        bytes_to_mib_ceil(recurrent_bytes),
        bytes_to_mib_ceil(kv_budget_bytes),
    );

    // Build strictly 3-4 bit compressed candidate order starting from `preferred_compressed`.
    // 2-bit `RotatedQ2_0` is excluded from default Auto ladders and only considered when
    // explicitly passed as `preferred_compressed`.
    let ladder: &[KvPrecision] = match preferred_compressed {
        KvPrecision::RotatedQ2_0 => &[KvPrecision::RotatedQ2_0],
        KvPrecision::TurboQuantK3V2 => &[KvPrecision::TurboQuantK3V2],
        KvPrecision::RotatedQ4K2V => &[KvPrecision::RotatedQ4K2V, KvPrecision::TurboQuantK3V2],
        KvPrecision::RotatedQ4_0 => &[
            KvPrecision::RotatedQ4_0,
            KvPrecision::RotatedQ4K2V,
            KvPrecision::TurboQuantK3V2,
        ],
        _ => &[
            KvPrecision::GsqQ4_0,
            KvPrecision::RotatedQ4_0,
            KvPrecision::RotatedQ4K2V,
            KvPrecision::TurboQuantK3V2,
        ],
    };

    for &cand in ladder {
        let kv_bytes = measure_kv_bytes(layer_specs, cand, base.effective_context);
        if recurrent_bytes.saturating_add(kv_bytes) <= kv_budget_bytes {
            let f16_bytes = measure_kv_bytes(layer_specs, KvPrecision::F16, base.effective_context);
            return Ok(AutoKvSelection {
                precision: cand,
                effective_context: base.effective_context,
                mmap_streaming_fallback: base.mmap_streaming_fallback,
                reason: format!(
                    "Selected compressed {} KV ({} MiB vs {} MiB F16) at ctx={}",
                    cand,
                    bytes_to_mib_ceil(kv_bytes),
                    bytes_to_mib_ceil(f16_bytes),
                    base.effective_context,
                ),
            });
        }
    }

    // Nothing on the 3-4 bit ladder fits `base.effective_context` inside `kv_budget_bytes`.
    // Never silently return an over-budget fallback or step down to 2-bit `RotatedQ2_0`.
    let kv_only_budget = kv_budget_bytes - recurrent_bytes;
    let max_ctx_for = |prec: KvPrecision| -> usize {
        let mut lo = 0usize;
        let mut hi = base.effective_context;
        while lo < hi {
            let mid = lo + (hi - lo).div_ceil(2);
            if measure_kv_bytes(layer_specs, prec, mid) <= kv_only_budget {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        if lo >= DEFAULT_KV_PAGE_TOKENS && lo < base.effective_context {
            (lo / DEFAULT_KV_PAGE_TOKENS) * DEFAULT_KV_PAGE_TOKENS
        } else {
            lo
        }
    };

    let mut chosen: Option<(KvPrecision, usize)> = None;
    for &cand in ladder {
        let fit_ctx = max_ctx_for(cand);
        if fit_ctx >= DEFAULT_KV_PAGE_TOKENS {
            chosen = Some((cand, fit_ctx));
            break;
        }
        if fit_ctx > 0 && chosen.is_none_or(|(_, best)| fit_ctx > best) {
            chosen = Some((cand, fit_ctx));
        }
    }

    if context_explicit {
        let max_fit = chosen.map_or(0, |(_, c)| c);
        bail!(
            "explicitly configured context window ({requested_ctx} tokens) exceeds safe host RAM budget ({available_ram_mb} MiB available) across 3-4 bit compressed KV ladder ({ladder:?}): maximum fitting context is {max_fit} tokens. Lower `--ctx-size` / `context_length` to <= {max_fit} or free host RAM"
        );
    }

    let Some((capped_precision, capped_ctx)) = chosen else {
        bail!(
            "insufficient host RAM ({available_ram_mb} MiB available) to fit even 1 token across 3-4 bit compressed KV ladder ({ladder:?}) within {} MiB KV budget",
            bytes_to_mib_ceil(kv_only_budget),
        );
    };
    let capped_bytes = measure_kv_bytes(layer_specs, capped_precision, capped_ctx);
    ensure!(
        recurrent_bytes.saturating_add(capped_bytes) <= kv_budget_bytes,
        "internal compressed KV budget invariant violation: {} B + {} B > {} B",
        recurrent_bytes,
        capped_bytes,
        kv_budget_bytes,
    );
    Ok(AutoKvSelection {
        precision: capped_precision,
        effective_context: capped_ctx,
        mmap_streaming_fallback: base.mmap_streaming_fallback,
        reason: format!(
            "Capped context from {requested_ctx} to {capped_ctx} with compressed {capped_precision} KV ({} MiB) to stay within {} MiB KV budget without OOM",
            bytes_to_mib_ceil(capped_bytes),
            bytes_to_mib_ceil(kv_budget_bytes),
        ),
    })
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

    #[test]
    #[ignore = "Release-mode KV compression + cosine fidelity + NEON sdot FlashAttention benchmark"]
    fn bench_kv_compression_and_flash_attention_matrix() {
        let head_dim = 64usize; // LFM3-1.7B head_dim
        let n_kv_heads = 8usize;
        let isa = detect_cpu_isa();
        let precisions = [
            KvPrecision::F16,
            KvPrecision::Q8_0,
            KvPrecision::RotatedQ4_0,
            KvPrecision::RotatedQ4K2V,
            KvPrecision::TurboQuantK3V2,
            KvPrecision::RotatedQ2_0,
        ];

        for &seq_len in &[512usize, 2048, 4096] {
            // Deterministic LFM3-like Q, K, V vectors with slight outlier channels
            let specs = vec![KvLayerSpec::full_attention(0, n_kv_heads, head_dim)];
            let mut ref_cache =
                KvCache::new(specs.clone(), seq_len + 16, KvPrecision::F32).unwrap();
            let q_head: Vec<f32> = (0..head_dim)
                .map(|j| ((j as f32 * 0.31).sin() + if j == 3 { 2.4 } else { 0.0 }) * 0.6)
                .collect();
            let mut ks = Vec::with_capacity(seq_len);
            let mut vs = Vec::with_capacity(seq_len);
            for t in 0..seq_len {
                let k: Vec<f32> = (0..n_kv_heads * head_dim)
                    .map(|j| {
                        let base = ((t as f32 * 0.13 + j as f32 * 0.29).cos()) * 0.7;
                        if j % head_dim == 7 {
                            base * 4.5
                        } else {
                            base
                        }
                    })
                    .collect();
                let v: Vec<f32> = (0..n_kv_heads * head_dim)
                    .map(|j| ((t as f32 * 0.17 - j as f32 * 0.23).sin()) * 0.8)
                    .collect();
                ref_cache.append_kv(0, t, &k, &v).unwrap();
                ks.push(k);
                vs.push(v);
            }
            let scale = 1.0 / (head_dim as f32).sqrt();
            let mut ref_scratch = vec![0.0f32; ref_cache.required_scratch_len()];
            let mut ref_out = vec![0.0f32; head_dim];
            ref_cache
                .attention_layer(0)
                .unwrap()
                .flash_attention_head(
                    0..seq_len,
                    0,
                    &q_head,
                    scale,
                    None,
                    &mut ref_out,
                    &mut ref_scratch,
                    isa,
                )
                .unwrap();

            eprintln!(
                "=== KV BENCH seq_len={seq_len} head_dim={head_dim} n_kv_heads={n_kv_heads} isa={} ===",
                isa.label()
            );
            for prec in precisions {
                let mut cache = KvCache::new(specs.clone(), seq_len + 16, prec).unwrap();
                for t in 0..seq_len {
                    cache.append_kv(0, t, &ks[t], &vs[t]).unwrap();
                }
                let layer = cache.attention_layer(0).unwrap();
                let mut scratch = vec![0.0f32; cache.required_scratch_len()];
                let mut out = vec![0.0f32; head_dim];
                // Warmup + cosine parity vs F32
                layer
                    .flash_attention_head(
                        0..seq_len,
                        0,
                        &q_head,
                        scale,
                        None,
                        &mut out,
                        &mut scratch,
                        isa,
                    )
                    .unwrap();
                let dot: f64 = out
                    .iter()
                    .zip(ref_out.iter())
                    .map(|(&a, &b)| (a as f64) * (b as f64))
                    .sum();
                let n1: f64 = out
                    .iter()
                    .map(|&a| (a as f64) * (a as f64))
                    .sum::<f64>()
                    .sqrt();
                let n2: f64 = ref_out
                    .iter()
                    .map(|&b| (b as f64) * (b as f64))
                    .sum::<f64>()
                    .sqrt();
                let cosine = dot / (n1 * n2).max(1e-12);

                let iters = 64usize;
                let t0 = std::time::Instant::now();
                for _ in 0..iters {
                    layer
                        .flash_attention_head(
                            0..seq_len,
                            0,
                            &q_head,
                            scale,
                            None,
                            &mut out,
                            &mut scratch,
                            isa,
                        )
                        .unwrap();
                }
                let us_per_head = t0.elapsed().as_secs_f64() * 1_000_000.0 / iters as f64;
                let stats = cache.stats();
                let ratio_vs_f16 =
                    (stats.logical_f32_bytes as f64 / 2.0) / stats.allocated_bytes.max(1) as f64;
                eprintln!(
                    "  {:14} | alloc={:9} B | ratio_vs_f16={:5.2}x | ratio_vs_f32={:5.2}x | cosine_vs_f32={:.5} | flash_attn={:7.1} us/head",
                    format!("{prec}"),
                    stats.allocated_bytes,
                    ratio_vs_f16,
                    stats.compression_ratio,
                    cosine,
                    us_per_head,
                );
            }
        }
    }

    #[test]
    fn kv_cache_zeroize_and_clear_wipes_all_precisions_and_remains_reusable() {
        let isa = detect_cpu_isa();
        for prec in [
            KvPrecision::F32,
            KvPrecision::F16,
            KvPrecision::Q8_0,
            KvPrecision::GsqQ4_0,
            KvPrecision::RotatedQ4_0,
            KvPrecision::RotatedQ4K2V,
            KvPrecision::TurboQuantK3V2,
            KvPrecision::RotatedQ2_0,
        ] {
            // Include a head_dim > STACK_HEAD_SCRATCH_CAP (512) layer so `large_encode_scratch`
            // is allocated and exercised on RotatedQ4_0.
            let specs = vec![
                KvLayerSpec::sliding_window(0, 2, 64, 4),
                KvLayerSpec::full_attention(1, 2, 768),
                KvLayerSpec::short_conv(2, 16, 4),
                KvLayerSpec::gated_delta_net(3, 16, 4, 2, 8, 8),
            ];
            let mut cache = KvCache::new(specs, 32, prec).unwrap();

            for pos in 0..6 {
                let k0 = synthetic_vec(2 * 64, pos + 1);
                let v0 = synthetic_vec(2 * 64, pos + 11);
                cache.append_kv(0, pos, &k0, &v0).unwrap();

                let k1 = synthetic_vec(2 * 768, pos + 21);
                let v1 = synthetic_vec(2 * 768, pos + 31);
                cache.append_kv(1, pos, &k1, &v1).unwrap();
            }
            cache
                .shortconv_state_mut(2)
                .unwrap()
                .push(&synthetic_vec(16, 77))
                .unwrap();
            let gdn = cache.gdn_state_mut(3).unwrap();
            gdn.state_slice_mut().fill(3.25);
            gdn.conv_mut().push(&synthetic_vec(16, 88)).unwrap();

            // Corrupt/populate large_encode_scratch explicitly to verify volatile zeroize
            // without changing its length.
            let expected_large_scratch_len =
                cache.attention_layer(1).unwrap().large_encode_scratch.len();
            if expected_large_scratch_len > 0 {
                cache
                    .attention_layer_mut(1)
                    .unwrap()
                    .large_encode_scratch
                    .fill(9.5);
            }

            let mut ckpt = cache.capture_prefix_checkpoint_with_hash(0xdead_beef_cafe_1234);
            assert_eq!(ckpt.seq_len(), 6);
            assert!(ckpt.measured_bytes() > 0);
            assert!(cache.stats().allocated_bytes > 0);
            assert_eq!(cache.seq_len(), 6);

            // Capture raw page bytes check on an individual KvPage clone before zeroizing.
            let mut standalone_page = cache.attention_layer(0).unwrap().pages[0].clone();
            standalone_page.zeroize_and_clear();
            match &standalone_page.data {
                KvPageData::F32 { k, v } => {
                    assert!(k.is_empty() && v.is_empty());
                }
                KvPageData::F16 { k, v } => {
                    assert!(k.is_empty() && v.is_empty());
                }
                KvPageData::Bytes { k, v } => {
                    assert!(k.is_empty() && v.is_empty());
                }
            }
            assert_eq!(standalone_page.token_capacity(), 0);

            // Zeroize checkpoint and verify all fields/buffers cleared.
            ckpt.zeroize_and_clear();
            assert_eq!(ckpt.seq_len(), 0);
            assert_eq!(ckpt.token_hash(), 0);
            assert_eq!(ckpt.measured_bytes(), 0);

            // Zeroize whole KvCache and verify attention pages are freed while fixed
            // recurrent buffers and `large_encode_scratch` remain allocated and zeroized.
            cache.zeroize_and_clear();
            assert_eq!(cache.seq_len(), 0);
            let st = cache.stats();
            assert_eq!(st.pages_allocated, 0);
            assert_eq!(
                st.allocated_bytes,
                st.recurrent_state_bytes + expected_large_scratch_len * std::mem::size_of::<f32>()
            );
            assert_eq!(cache.attention_layer(0).unwrap().pages.len(), 0);
            assert_eq!(cache.attention_layer(1).unwrap().pages.len(), 0);
            assert_eq!(
                cache.attention_layer(1).unwrap().large_encode_scratch.len(),
                expected_large_scratch_len
            );
            assert!(cache
                .attention_layer(1)
                .unwrap()
                .large_encode_scratch
                .iter()
                .all(|&v| v == 0.0));
            let sc = cache.shortconv_state(2).unwrap();
            assert_eq!(sc.cursor(), 0);
            assert!(sc.as_slice().iter().all(|&v| v == 0.0));
            let gdn_after = cache.gdn_state(3).unwrap();
            assert_eq!(gdn_after.conv().cursor(), 0);
            assert!(gdn_after.state_slice().iter().all(|&v| v == 0.0));
            assert!(gdn_after.conv().as_slice().iter().all(|&v| v == 0.0));

            // Verify KvCache remains cleanly reusable after zeroize_and_clear().
            let k0_new = synthetic_vec(2 * 64, 501);
            let v0_new = synthetic_vec(2 * 64, 502);
            cache.append_kv(0, 0, &k0_new, &v0_new).unwrap();
            let k1_new = synthetic_vec(2 * 768, 503);
            let v1_new = synthetic_vec(2 * 768, 504);
            cache.append_kv(1, 0, &k1_new, &v1_new).unwrap();
            assert_eq!(cache.seq_len(), 1);

            let q_head = synthetic_vec(768, 600);
            let mut out = vec![0.0f32; 768];
            let mut scratch = vec![0.0f32; cache.required_scratch_len()];
            cache
                .attention_layer(1)
                .unwrap()
                .flash_attention_head(0..1, 0, &q_head, 1.0, None, &mut out, &mut scratch, isa)
                .unwrap();
            assert!(out.iter().all(|v| v.is_finite()));
        }
    }

    #[test]
    fn kv_cache_zeroize_and_clear_empty_is_idempotent() {
        for prec in [
            KvPrecision::F32,
            KvPrecision::F16,
            KvPrecision::Q8_0,
            KvPrecision::GsqQ4_0,
            KvPrecision::RotatedQ4_0,
            KvPrecision::RotatedQ4K2V,
            KvPrecision::TurboQuantK3V2,
            KvPrecision::RotatedQ2_0,
        ] {
            let specs = vec![
                KvLayerSpec::sliding_window(0, 2, 64, 4),
                KvLayerSpec::full_attention(1, 2, 64),
                KvLayerSpec::short_conv(2, 16, 4),
                KvLayerSpec::gated_delta_net(3, 16, 4, 2, 8, 8),
            ];
            let mut cache = KvCache::new(specs, 16, prec).unwrap();
            let baseline_bytes = cache.stats().allocated_bytes;

            cache.zeroize_and_clear();
            cache.zeroize_and_clear();
            assert_eq!(cache.seq_len(), 0);
            assert_eq!(cache.stats().pages_allocated, 0);
            assert_eq!(cache.stats().allocated_bytes, baseline_bytes);

            let mut empty_ckpt = cache.capture_prefix_checkpoint_with_hash(0);
            empty_ckpt.zeroize_and_clear();
            empty_ckpt.zeroize_and_clear();
            assert_eq!(empty_ckpt.seq_len(), 0);
            assert_eq!(empty_ckpt.token_hash(), 0);
            assert_eq!(empty_ckpt.measured_bytes(), 0);
            drop(empty_ckpt);

            let mut empty_page = KvPage::new(4, 2, 64, prec).unwrap();
            empty_page.zeroize_and_clear();
            empty_page.zeroize_and_clear();
            assert_eq!(empty_page.token_capacity(), 0);
            assert_eq!(empty_page.allocated_bytes(), 0);
            drop(empty_page);

            // Cache remains usable after idempotent empty zeroize_and_clear calls.
            let k = synthetic_vec(2 * 64, 13);
            let v = synthetic_vec(2 * 64, 29);
            cache.append_kv(0, 0, &k, &v).unwrap();
            cache.append_kv(1, 0, &k, &v).unwrap();
            assert_eq!(cache.seq_len(), 1);
            assert!(cache.stats().pages_allocated > 0);
        }
    }

    #[test]
    fn turboquant_k3v2_metadata_unbiased_qjl_neon_parity_and_zeroize() {
        // 1. Metadata, exact wire sizing, and CLI aliases.
        assert_eq!(BYTES_TURBOQUANT_K3_0, 28);
        assert_eq!(KvPrecision::TurboQuantK3V2.as_str(), "turboquant_k3v2");
        for alias in [
            "turboquant",
            "turboquant_k3v2",
            "turboquant-k3v2",
            "turboquant_prod",
            "tq32",
            "q3k2v",
            "k3v2",
            "qjl",
        ] {
            assert_eq!(
                KvPrecision::from_cli_str(alias),
                Some(KvPrecision::TurboQuantK3V2),
                "alias `{alias}` should parse to TurboQuantK3V2"
            );
        }
        assert!(KvPrecision::TurboQuantK3V2.is_rotated());
        assert_eq!(KvPrecision::TurboQuantK3V2.k_bytes_per_head_vec(128), 56);
        assert_eq!(KvPrecision::TurboQuantK3V2.v_bytes_per_head_vec(128), 36);
        assert_eq!(KvPrecision::TurboQuantK3V2.bytes_per_kv_head_pair(128), 92);
        assert_eq!(KvPrecision::TurboQuantK3V2.bytes_per_head_vec(128), 46);
        assert!(
            (KvPrecision::TurboQuantK3V2.compression_vs_f16(128) - (512.0 / 92.0)).abs() < 1e-4
        );
        assert!(
            (KvPrecision::TurboQuantK3V2.compression_vs_f32(128) - (1024.0 / 92.0)).abs() < 1e-4
        );
        assert_eq!(KvPrecision::TurboQuantK3V2.k_bytes_per_head_vec(256), 112);
        assert_eq!(KvPrecision::TurboQuantK3V2.v_bytes_per_head_vec(256), 72);

        // 2. Unbiased QJL inner-product accuracy vs RotatedQ2_0 on structured outlier keys.
        let head_dim = 128usize;
        let n_kv_heads = 2usize;
        let seq_len = 135usize; // exercises 4-token tiles + 3-token scalar tail across 3 pages
        let specs = vec![KvLayerSpec::full_attention(0, n_kv_heads, head_dim)];
        let mut cache_f32 = KvCache::new(specs.clone(), 256, KvPrecision::F32).unwrap();
        let mut cache_q2 = KvCache::new(specs.clone(), 256, KvPrecision::RotatedQ2_0).unwrap();
        let mut cache_tq = KvCache::new(specs.clone(), 256, KvPrecision::TurboQuantK3V2).unwrap();

        let mut q_head = synthetic_vec(head_dim, 99);
        q_head[3] *= 3.0;

        for t in 0..seq_len {
            let mut k = synthetic_vec(n_kv_heads * head_dim, t * 5 + 3);
            let mut v = synthetic_vec(n_kv_heads * head_dim, t * 7 + 11);
            // Inject realistic Transformer RoPE / sink channel outliers plus
            // peaked needle keys aligned with `q_head` and smooth value signals.
            for h in 0..n_kv_heads {
                k[h * head_dim + 3] *= 6.0;
                k[h * head_dim + 19] *= 4.5;
                v[h * head_dim + 5] *= 4.0;
                if t == 17 || t == 83 || t == 131 {
                    for j in 0..head_dim {
                        k[h * head_dim + j] += 0.85 * q_head[j];
                        v[h * head_dim + j] += ((j as f32) * 0.19).cos() * 1.2;
                    }
                }
            }
            cache_f32.append_kv(0, t, &k, &v).unwrap();
            cache_q2.append_kv(0, t, &k, &v).unwrap();
            cache_tq.append_kv(0, t, &k, &v).unwrap();
        }

        let isa = detect_cpu_isa();
        let mut scratch = vec![0.0f32; cache_tq.required_scratch_len()];

        // Measure inner-product MSE and bias across all 135 tokens (comparing against F32).
        let mut q2_sq_err = 0.0f64;
        let mut tq_sq_err = 0.0f64;
        let mut tq_bias = 0.0f64;
        let mut q1 = q_head.clone();
        apply_turboquant_rademacher_d1_inplace(&mut q1);
        fwht_normalized_inplace(
            &mut q1,
            KvPrecision::TurboQuantK3V2.rotation_block_size_for(head_dim),
        )
        .unwrap();

        for t in 0..seq_len {
            let dot_ref = cache_f32
                .attention_layer(0)
                .unwrap()
                .dot_q_k_head(t, 1, &q_head, &mut scratch, CpuIsa::Scalar)
                .unwrap();
            let dot_q2 = cache_q2
                .attention_layer(0)
                .unwrap()
                .dot_q_k_head(t, 1, &q_head, &mut scratch, CpuIsa::Scalar)
                .unwrap();
            let dot_tq_decoded = cache_tq
                .attention_layer(0)
                .unwrap()
                .dot_q_k_head(t, 1, &q_head, &mut scratch, CpuIsa::Scalar)
                .unwrap();
            let dot_tq_direct = cache_tq
                .attention_layer(0)
                .unwrap()
                .dot_q_k_rotated_head(t, 1, &q1, isa)
                .unwrap();
            // Algebraic identity: <q, decode(k)> == <q1, k_mse> + scale * gamma * <q2, z>.
            assert!(
                (dot_tq_decoded - dot_tq_direct).abs() < 1e-4,
                "pos={t}: decoded={dot_tq_decoded} vs direct={dot_tq_direct}"
            );
            let e_q2 = (dot_q2 - dot_ref) as f64;
            let e_tq = (dot_tq_direct - dot_ref) as f64;
            q2_sq_err += e_q2 * e_q2;
            tq_sq_err += e_tq * e_tq;
            tq_bias += e_tq;
        }
        let mse_q2 = q2_sq_err / seq_len as f64;
        let mse_tq = tq_sq_err / seq_len as f64;
        let mean_bias_tq = (tq_bias / seq_len as f64).abs();
        assert!(
            mse_tq < mse_q2,
            "TurboQuantK3V2 QJL MSE ({mse_tq:.4}) must strictly beat RotatedQ2_0 MSE ({mse_q2:.4})"
        );
        assert!(
            mean_bias_tq < 0.75,
            "TurboQuantK3V2 QJL mean inner-product bias too high: {mean_bias_tq:.4}"
        );

        // 3. FlashAttention-2 Scalar vs active SIMD/NEON sdot parity + cosine vs F32.
        let scale = 1.0 / (head_dim as f32).sqrt();
        let mut out_f32 = vec![0.0f32; head_dim];
        let mut out_q2 = vec![0.0f32; head_dim];
        let mut out_scalar = vec![0.0f32; head_dim];
        let mut out_simd = vec![0.0f32; head_dim];
        let mut out_two_pass = vec![0.0f32; head_dim];

        cache_f32
            .attention_layer(0)
            .unwrap()
            .flash_attention_head(
                0..seq_len,
                1,
                &q_head,
                scale,
                Some(50.0),
                &mut out_f32,
                &mut scratch,
                CpuIsa::Scalar,
            )
            .unwrap();
        cache_q2
            .attention_layer(0)
            .unwrap()
            .flash_attention_head(
                0..seq_len,
                1,
                &q_head,
                scale,
                Some(50.0),
                &mut out_q2,
                &mut scratch,
                isa,
            )
            .unwrap();
        let tq_layer = cache_tq.attention_layer(0).unwrap();
        tq_layer
            .flash_attention_head(
                0..seq_len,
                1,
                &q_head,
                scale,
                Some(50.0),
                &mut out_scalar,
                &mut scratch,
                CpuIsa::Scalar,
            )
            .unwrap();
        tq_layer
            .flash_attention_head(
                0..seq_len,
                1,
                &q_head,
                scale,
                Some(50.0),
                &mut out_simd,
                &mut scratch,
                isa,
            )
            .unwrap();
        reference_two_pass_attention_head(
            tq_layer,
            0..seq_len,
            1,
            &q_head,
            scale,
            Some(50.0),
            &mut out_two_pass,
            &mut scratch,
            CpuIsa::Scalar,
        )
        .unwrap();

        let simd_max_diff = out_scalar
            .iter()
            .zip(out_simd.iter())
            .fold(0.0f32, |m, (&a, &b)| m.max((a - b).abs()));
        assert!(
            simd_max_diff < 5e-4,
            "TurboQuantK3V2 FlashAttention SIMD vs Scalar max_diff={simd_max_diff}"
        );
        let two_pass_diff = out_two_pass
            .iter()
            .zip(out_scalar.iter())
            .fold(0.0f32, |m, (&a, &b)| m.max((a - b).abs()));
        assert!(
            two_pass_diff < 1e-4,
            "TurboQuantK3V2 FlashAttention vs two-pass max_diff={two_pass_diff}"
        );
        let cos_q2 = cosine_similarity(&out_f32, &out_q2);
        let cos_vs_f32 = cosine_similarity(&out_f32, &out_simd);
        assert!(
            cos_vs_f32 > 0.88,
            "TurboQuantK3V2 FlashAttention cosine vs F32 too low: {cos_vs_f32:.4} (q2={cos_q2:.4})"
        );
        assert!(
            cos_vs_f32 > cos_q2 + 0.10,
            "TurboQuantK3V2 FlashAttention cosine ({cos_vs_f32:.4}) must beat RotatedQ2_0 ({cos_q2:.4}) by > 0.10"
        );

        // 4. Checkpoint restore + cryptographic zeroize_and_clear round-trip.
        let ckpt = cache_tq.capture_prefix_checkpoint_with_hash(0xCAFE_BABE_0917);
        assert_eq!(ckpt.precision(), KvPrecision::TurboQuantK3V2);
        cache_tq.restore_prefix_checkpoint(&ckpt).unwrap();
        assert_eq!(cache_tq.seq_len(), seq_len);

        cache_tq.zeroize_and_clear();
        assert_eq!(cache_tq.seq_len(), 0);
        assert_eq!(cache_tq.stats().pages_allocated, 0);
        assert_eq!(cache_tq.stats().allocated_bytes, 0);
    }

    #[test]
    fn gsq_q4_0_and_turboquant_preserve_outlier_fidelity_and_isa_parity() {
        assert_eq!(KvPrecision::from_cli_str("gsq"), Some(KvPrecision::GsqQ4_0));
        assert_eq!(
            KvPrecision::from_cli_str("gsq_q4_0"),
            Some(KvPrecision::GsqQ4_0)
        );
        assert_eq!(
            KvPrecision::from_cli_str("turboquant"),
            Some(KvPrecision::TurboQuantK3V2)
        );
        assert_eq!(
            KvPrecision::from_cli_str("tq"),
            Some(KvPrecision::RotatedQ4K2V)
        );
        assert_eq!(
            KvPrecision::from_cli_str("tq2"),
            Some(KvPrecision::RotatedQ2_0)
        );
        assert_eq!(KvPrecision::GsqQ4_0.bytes_per_head_vec(128), 84);
        assert_eq!(KvPrecision::GsqQ4_0.bytes_per_head_vec(256), 168);
        assert!((KvPrecision::GsqQ4_0.compression_vs_f16(128) - (256.0 / 84.0)).abs() < 1e-4);

        let head_dim = 128usize;
        let n_kv = 2usize;
        let seq_len = 24usize;
        let specs = vec![KvLayerSpec::full_attention(0, n_kv, head_dim)];

        let mut f32_cache = KvCache::new(specs.clone(), 64, KvPrecision::F32).unwrap();
        let mut gsq_cache = KvCache::new(specs.clone(), 64, KvPrecision::GsqQ4_0).unwrap();
        let mut q4_cache = KvCache::new(specs.clone(), 64, KvPrecision::RotatedQ4_0).unwrap();

        // Inject realistic 35x RoPE/sink outlier channels into every 64-dim half.
        for t in 0..seq_len {
            let mut k = synthetic_vec(n_kv * head_dim, t + 11);
            let mut v = synthetic_vec(n_kv * head_dim, t + 109);
            for h in 0..n_kv {
                let base = h * head_dim;
                k[base + (t % 7)] = if t % 2 == 0 { 35.0 } else { -32.5 };
                k[base + 64 + ((t * 3) % 11)] = -28.0;
                v[base + 3] = 24.0;
                v[base + 71] = -21.5;
            }
            f32_cache.append_kv(0, t, &k, &v).unwrap();
            gsq_cache.append_kv(0, t, &k, &v).unwrap();
            q4_cache.append_kv(0, t, &k, &v).unwrap();
        }

        let mut q = synthetic_vec(head_dim, 991);
        q[0] = 12.0;
        q[67] = -10.5;
        let scale = 1.0 / (head_dim as f32).sqrt();
        let detected_isa = detect_cpu_isa();

        let mut out_f32 = vec![0.0f32; head_dim];
        let mut out_gsq_scalar = vec![0.0f32; head_dim];
        let mut out_gsq_simd = vec![0.0f32; head_dim];
        let mut out_q4 = vec![0.0f32; head_dim];
        let mut scratch = vec![0.0f32; 4 * head_dim];

        f32_cache
            .flash_attention_head(
                0,
                0..seq_len,
                1,
                &q,
                scale,
                Some(30.0),
                &mut out_f32,
                &mut scratch,
                CpuIsa::Scalar,
            )
            .unwrap();
        gsq_cache
            .flash_attention_head(
                0,
                0..seq_len,
                1,
                &q,
                scale,
                Some(30.0),
                &mut out_gsq_scalar,
                &mut scratch,
                CpuIsa::Scalar,
            )
            .unwrap();
        gsq_cache
            .flash_attention_head(
                0,
                0..seq_len,
                1,
                &q,
                scale,
                Some(30.0),
                &mut out_gsq_simd,
                &mut scratch,
                detected_isa,
            )
            .unwrap();
        q4_cache
            .flash_attention_head(
                0,
                0..seq_len,
                1,
                &q,
                scale,
                Some(30.0),
                &mut out_q4,
                &mut scratch,
                detected_isa,
            )
            .unwrap();

        // Scalar and detected SIMD ISA must match closely on GsqQ4_0.
        for (&a, &b) in out_gsq_scalar.iter().zip(out_gsq_simd.iter()) {
            assert!(
                (a - b).abs() < 2e-3,
                "GsqQ4_0 scalar vs SIMD mismatch: {a} vs {b}"
            );
        }

        // GsqQ4_0 must beat standard RotatedQ4_0 cosine similarity & max error on outlier-heavy heads!
        let cos_gsq = cosine_similarity(&out_f32, &out_gsq_simd);
        let cos_q4 = cosine_similarity(&out_f32, &out_q4);
        assert!(
            cos_gsq > 0.998 && cos_gsq >= cos_q4,
            "expected GsqQ4_0 cosine ({cos_gsq}) > 0.998 and >= RotatedQ4_0 ({cos_q4})"
        );

        // Verify `dot_q_k_rotated_head` and `axpy_v_rotated_head` match `dot_q_k_head` and `axpy_v_head` on GsqQ4_0.
        let gsq_layer = gsq_cache.attention_layer(0).unwrap();
        let padded = gsq_layer.padded_head_dim();
        let rot_blk = gsq_layer.rot_block_size();
        let mut q_rot = q.clone();
        q_rot.resize(padded, 0.0);
        fwht_normalized_inplace(&mut q_rot, rot_blk).unwrap();
        let dot_unrot = gsq_layer
            .dot_q_k_head(5, 1, &q, &mut scratch, detected_isa)
            .unwrap();
        let dot_rot = gsq_layer
            .dot_q_k_rotated_head(5, 1, &q_rot, detected_isa)
            .unwrap();
        assert!(
            (dot_unrot - dot_rot).abs() < 1e-3,
            "GsqQ4_0 dot_q_k_head ({dot_unrot}) != dot_q_k_rotated_head ({dot_rot})"
        );

        let mut v_unrot = vec![0.0f32; head_dim];
        gsq_layer
            .axpy_v_head(5, 1, 0.75, &mut v_unrot, &mut scratch)
            .unwrap();
        let mut v_rot = vec![0.0f32; padded];
        gsq_layer
            .axpy_v_rotated_head(5, 1, 0.75, &mut v_rot, detected_isa)
            .unwrap();
        fwht_normalized_inplace(&mut v_rot, rot_blk).unwrap();
        for (&a, &b) in v_unrot.iter().zip(v_rot[..head_dim].iter()) {
            assert!(
                (a - b).abs() < 1e-3,
                "GsqQ4_0 axpy_v_head ({a}) != axpy_v_rotated_head ({b})"
            );
        }
    }

    #[test]
    fn gsq_and_turboquant_neon_quantize_and_sme2_parity() {
        // 1. Single-pass find_gsq_top2_salient_64 edge cases (ties, zeros, NaNs, negatives).
        let zeros = [0.0f32; QK_GSQ_Q4];
        let (i0, i1, s0, s1) = find_gsq_top2_salient_64(&zeros);
        assert_eq!((i0, i1, s0, s1), (0, 1, 0, 0));

        let mut tied = [0.0f32; QK_GSQ_Q4];
        tied[7] = -9.5;
        tied[19] = 9.5;
        tied[3] = f32::NAN;
        let (ti0, ti1, ts0, ts1) = find_gsq_top2_salient_64(&tied);
        assert_eq!((ti0, ti1), (7, 19));
        assert!((f16_to_f32_fast(ts0) + 9.5).abs() < 1e-2);
        assert!((f16_to_f32_fast(ts1) - 9.5).abs() < 1e-2);

        // 2. NEON quantize_rotated_q2_0_block parity against scalar reference.
        let mut src = [0.0f32; QK_Q2_0];
        for (i, v) in src.iter_mut().enumerate() {
            *v = ((i as f32) * 0.37).sin() * 2.5;
        }
        src[0] = -0.0;
        let got = quantize_rotated_q2_0_block(&src);
        let expected = quantize_rotated_q2_0_block_scalar(&src);
        assert_eq!(got, expected);

        let z_got = quantize_rotated_q2_0_block(&zeros);
        assert_eq!(z_got, [0u8; BYTES_Q2_0]);

        // 3. TurboQuant K3 block roundtrip stays finite and strongly correlated.
        let k3 = quantize_turboquant_k3_block(&src);
        let mut dec = [0.0f32; QK_Q2_0];
        dequantize_turboquant_k3_block(&k3, &mut dec);
        assert!(dec.iter().all(|v| v.is_finite()));
        let cos = cosine_similarity(&src, &dec);
        assert!(cos > 0.90, "TurboQuant K3 cosine {cos} unexpectedly low");
    }

    #[test]
    fn query_q15_block32_and_block64_bias_sum_and_identity_parity() {
        let mut q = vec![0.0f32; 128];
        for (i, slot) in q.iter_mut().enumerate() {
            *slot = ((i as f32 * 0.37).sin()) * 3.5 + if i % 17 == 0 { 12.0 } else { -0.25 };
        }

        let q32 = QueryQ15Block32::from_f32_slice(&q);
        assert_eq!(q32.n_blocks, 4);
        for b in 0..q32.n_blocks {
            let base = b * QK_Q4_0;
            let expected_sum_hi: i32 = q32.q_hi[base..base + QK_Q4_0]
                .iter()
                .map(|&v| i32::from(v))
                .sum();
            let expected_sum_lo: i32 = q32.q_lo[base..base + QK_Q4_0]
                .iter()
                .map(|&v| i32::from(v))
                .sum();
            assert_eq!(q32.sum_hi[b], expected_sum_hi);
            assert_eq!(q32.sum_lo[b], expected_sum_lo);

            let mut max_err = 0.0f32;
            let mut direct_dot = 0i32;
            let mut shifted_dot = 0i32;
            for i in 0..QK_Q4_0 {
                let recon = f32::from(q32.q_hi[base + i]) * (q32.scales_lo[b] * 256.0)
                    + f32::from(q32.q_lo[base + i]) * q32.scales_lo[b];
                max_err = max_err.max((recon - q[base + i]).abs());

                let w_u8 = ((i * 5 + b * 3) % 16) as i32;
                let qh = i32::from(q32.q_hi[base + i]);
                direct_dot += (w_u8 - 8) * qh;
                shifted_dot += w_u8 * qh;
            }
            assert!(
                max_err < 5e-4,
                "Q15 block32 recon error too high: {max_err}"
            );
            assert_eq!(direct_dot, shifted_dot - 8 * q32.sum_hi[b]);
        }

        let q64 = QueryQ15Block64::from_f32_slice(&q);
        assert_eq!(q64.n_blocks, 2);
        let hi_signs = [-1i32, 0, 0, 1];
        let lo_signs = [0i32, -1, 1, 0];
        for b in 0..q64.n_blocks {
            let base = b * QK_Q2_0;
            let expected_sum_hi: i32 = q64.q_hi[base..base + QK_Q2_0]
                .iter()
                .map(|&v| i32::from(v))
                .sum();
            let expected_sum_lo: i32 = q64.q_lo[base..base + QK_Q2_0]
                .iter()
                .map(|&v| i32::from(v))
                .sum();
            assert_eq!(q64.sum_hi[b], expected_sum_hi);
            assert_eq!(q64.sum_lo[b], expected_sum_lo);

            let mut direct_hi = 0i32;
            let mut shifted_hi = 0i32;
            let mut direct_lo = 0i32;
            let mut shifted_lo = 0i32;
            for i in 0..QK_Q2_0 {
                let code = (i + b) % 4;
                let qh = i32::from(q64.q_hi[base + i]);
                let ql = i32::from(q64.q_lo[base + i]);
                direct_hi += hi_signs[code] * qh;
                shifted_hi += (hi_signs[code] + 1) * qh;
                direct_lo += lo_signs[code] * ql;
                shifted_lo += (lo_signs[code] + 1) * ql;
            }
            assert_eq!(direct_hi, shifted_hi - q64.sum_hi[b]);
            assert_eq!(direct_lo, shifted_lo - q64.sum_lo[b]);
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn x86_64_flash_attention_4token_kernels_match_scalar_and_f32() {
        let has_avx2_fma = std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma");
        if !has_avx2_fma {
            return;
        }
        let has_vnni = crate::engine::quant_kernels::host_has_avx512_vnni();

        let head_dim = 128usize;
        let mut isas = vec![CpuIsa::X86Avx2Fma];
        if has_vnni {
            isas.push(CpuIsa::X86Avx512Vnni);
        }

        for &precision in &[
            KvPrecision::GsqQ4_0,
            KvPrecision::RotatedQ4_0,
            KvPrecision::RotatedQ4K2V,
            KvPrecision::RotatedQ2_0,
        ] {
            for &seq_len in &[1usize, 3, 4, 5, 17, 65] {
                for &softcap in &[None, Some(50.0)] {
                    let spec = KvLayerSpec::full_attention(0, 2, head_dim);
                    let mut cache =
                        KvCache::with_page_tokens(vec![spec], 128, precision, 32).unwrap();
                    let mut scratch = vec![0.0f32; cache.required_scratch_len()];
                    for pos in 0..seq_len {
                        let k: Vec<f32> = (0..(2 * head_dim))
                            .map(|i| (((pos * 31 + i * 7) as f32) * 0.13).sin() * 1.4)
                            .collect();
                        let v: Vec<f32> = (0..(2 * head_dim))
                            .map(|i| (((pos * 19 + i * 11) as f32) * 0.17).cos() * 1.2)
                            .collect();
                        cache.append_kv(0, pos, &k, &v).unwrap();
                    }
                    let q: Vec<f32> = (0..head_dim)
                        .map(|i| ((i as f32) * 0.23).sin() * 1.1)
                        .collect();
                    let scale = 1.0 / (head_dim as f32).sqrt();
                    let mut out_scalar = vec![0.0f32; head_dim];
                    cache
                        .flash_attention_head(
                            0,
                            0..seq_len,
                            1,
                            &q,
                            scale,
                            softcap,
                            &mut out_scalar,
                            &mut scratch,
                            CpuIsa::Scalar,
                        )
                        .unwrap();

                    for &isa in &isas {
                        let mut out_simd = vec![0.0f32; head_dim];
                        cache
                            .flash_attention_head(
                                0,
                                0..seq_len,
                                1,
                                &q,
                                scale,
                                softcap,
                                &mut out_simd,
                                &mut scratch,
                                isa,
                            )
                            .unwrap();
                        for (idx, (&a, &b)) in out_scalar.iter().zip(out_simd.iter()).enumerate() {
                            assert!(
                                (a - b).abs() < 2e-3,
                                "x86_64 parity mismatch precision={precision:?} isa={isa:?} seq={seq_len} softcap={softcap:?} dim={idx}: scalar={a} vs simd={b}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn flash_attention_heads_falls_back_inline_when_scoped_spawn_fails() {
        let mut layer = PagedKvLayer::new(2, 64, 256, None, KvPrecision::Q8_0, 32).unwrap();
        let seq_len = 160usize;
        for pos in 0..seq_len {
            let k: Vec<f32> = (0..128)
                .map(|i| ((pos * 7 + i) as f32 * 0.05).sin())
                .collect();
            let v: Vec<f32> = (0..128)
                .map(|i| ((pos * 11 + i) as f32 * 0.07).cos())
                .collect();
            layer.append_kv(pos, &k, &v).unwrap();
        }
        let n_q_heads = 8usize;
        let q: Vec<f32> = (0..(n_q_heads * 64))
            .map(|i| (i as f32 * 0.09).sin())
            .collect();
        let scale = 1.0 / 8.0f32;
        let mut expected = vec![0.0f32; n_q_heads * 64];
        layer
            .flash_attention_heads(
                0..seq_len,
                n_q_heads,
                &q,
                scale,
                None,
                &mut expected,
                CpuIsa::Scalar,
                1,
            )
            .unwrap();

        let mut actual = vec![0.0f32; n_q_heads * 64];
        FAIL_KV_FA_SPAWN_AT_CHUNK.with(|c| c.set(Some(2)));
        let res = layer.flash_attention_heads(
            0..seq_len,
            n_q_heads,
            &q,
            scale,
            None,
            &mut actual,
            CpuIsa::Scalar,
            4,
        );
        FAIL_KV_FA_SPAWN_AT_CHUNK.with(|c| c.set(None));
        res.expect("scoped spawn failure must fall back inline without panic");
        assert_eq!(actual, expected);
    }

    #[test]
    fn gsq_rco_cli_aliases_streaming_plan_preservation_and_functiongemma_256_parity() {
        assert_eq!(DEFAULT_FALLBACK_KV_PRECISION, KvPrecision::GsqQ4_0);
        for alias in [
            "gsq_rco",
            "gsq-rco",
            "gsq_rco_q4_0",
            "gsq-rco-q4-0",
            "gsq_rco_kv",
            "gsq-rco-kv",
            " GSQ-RCO-Q4-0 ",
        ] {
            assert_eq!(
                KvPrecision::from_cli_str(alias),
                Some(KvPrecision::GsqQ4_0),
                "expected alias {alias:?} to parse as KvPrecision::GsqQ4_0"
            );
        }

        // Demand-paged streaming fallback must preserve GsqQ4_0 rather than coercing to RotatedQ4_0.
        assert_eq!(
            select_streaming_fallback_kv_precision(KvPrecision::GsqQ4_0),
            KvPrecision::GsqQ4_0
        );
        assert_eq!(
            select_streaming_fallback_kv_precision(KvPrecision::F16),
            KvPrecision::RotatedQ4_0
        );
        assert_eq!(
            select_streaming_fallback_kv_precision(KvPrecision::Q8_0),
            KvPrecision::RotatedQ4_0
        );

        // FunctionGemma-270M topology: 15 SWA@512 + 3 Global@2048, n_kv_heads = 1, head_dim = 256.
        let fg_specs: Vec<KvLayerSpec> = (0..18)
            .map(|l| {
                if (l + 1) % 6 == 0 {
                    KvLayerSpec::full_attention(l, 1, 256)
                } else {
                    KvLayerSpec::sliding_window(l, 1, 256, 512)
                }
            })
            .collect();
        let fg_q8l_weight_bytes = 215_861_728u64;
        let streaming_gsq = resolve_compressed_auto_kv_plan_with_provenance(
            192,
            fg_q8l_weight_bytes,
            true,
            &fg_specs,
            2_048,
            DEFAULT_FALLBACK_KV_PRECISION,
            false,
        )
        .unwrap();
        assert!(streaming_gsq.mmap_streaming_fallback);
        assert_eq!(streaming_gsq.precision, KvPrecision::GsqQ4_0);
        assert_eq!(streaming_gsq.effective_context, 2_048);

        // Exact FunctionGemma (head_dim = 256, n_kv_heads = 1, MQA 4:1) GsqQ4_0 encode/decode & FlashAttention parity.
        let head_dim = 256usize;
        let n_kv = 1usize;
        let n_q_heads = 4usize;
        let seq_len = 24usize;
        assert_eq!(KvPrecision::GsqQ4_0.bytes_per_head_vec(head_dim), 168);
        assert_eq!(KvPrecision::GsqQ4_0.bytes_per_kv_head_pair(head_dim), 336);
        assert!((KvPrecision::GsqQ4_0.compression_vs_f16(head_dim) - (512.0 / 168.0)).abs() < 1e-4);
        assert!(
            (KvPrecision::GsqQ4_0.compression_vs_f32(head_dim) - (1024.0 / 168.0)).abs() < 1e-4
        );

        let single_spec = vec![KvLayerSpec::full_attention(0, n_kv, head_dim)];
        let mut f32_cache = KvCache::new(single_spec.clone(), 64, KvPrecision::F32).unwrap();
        let mut gsq_cache = KvCache::new(single_spec.clone(), 64, KvPrecision::GsqQ4_0).unwrap();
        let mut q4_cache = KvCache::new(single_spec, 64, KvPrecision::RotatedQ4_0).unwrap();

        for t in 0..seq_len {
            let mut k = synthetic_vec(head_dim, t + 17);
            let mut v = synthetic_vec(head_dim, t + 211);
            for g in 0..4 {
                let base = g * QK_GSQ_Q4;
                k[base + ((t + g * 3) % 11)] = if (t + g) % 2 == 0 { 36.0 } else { -33.5 };
                k[base + 31 + ((t * 5 + g) % 13)] = -27.25;
                v[base + 5] = 24.5;
                v[base + 47] = -22.0;
            }
            if t == 0 {
                let mut packed = vec![0u8; 4 * BYTES_GSQ_Q4];
                encode_gsq_q4_0_into(&k, head_dim, head_dim, &mut [], &mut packed).unwrap();
                let mut decoded = vec![0.0f32; head_dim];
                decode_gsq_q4_0_padded(&packed, head_dim, &mut decoded).unwrap();
                let enc_dec_cos = cosine_similarity(&k, &decoded);
                assert!(
                    enc_dec_cos > 0.999,
                    "FunctionGemma 256-dim GsqQ4_0 encode/decode cosine too low: {enc_dec_cos}"
                );
            }
            f32_cache.append_kv(0, t, &k, &v).unwrap();
            gsq_cache.append_kv(0, t, &k, &v).unwrap();
            q4_cache.append_kv(0, t, &k, &v).unwrap();
        }

        let mut q = synthetic_vec(n_q_heads * head_dim, 1777);
        for h in 0..n_q_heads {
            q[h * head_dim] = 11.5;
            q[h * head_dim + 94] = -9.75;
            q[h * head_dim + 195] = 13.25;
        }
        let scale = 1.0 / (head_dim as f32).sqrt();
        let detected_isa = detect_cpu_isa();

        let mut out_f32 = vec![0.0f32; n_q_heads * head_dim];
        let mut out_gsq_scalar = vec![0.0f32; n_q_heads * head_dim];
        let mut out_gsq_simd = vec![0.0f32; n_q_heads * head_dim];
        let mut out_q4 = vec![0.0f32; n_q_heads * head_dim];

        f32_cache
            .attention_layer(0)
            .unwrap()
            .flash_attention_heads(
                0..seq_len,
                n_q_heads,
                &q,
                scale,
                None,
                &mut out_f32,
                CpuIsa::Scalar,
                1,
            )
            .unwrap();
        gsq_cache
            .attention_layer(0)
            .unwrap()
            .flash_attention_heads(
                0..seq_len,
                n_q_heads,
                &q,
                scale,
                None,
                &mut out_gsq_scalar,
                CpuIsa::Scalar,
                1,
            )
            .unwrap();
        gsq_cache
            .attention_layer(0)
            .unwrap()
            .flash_attention_heads(
                0..seq_len,
                n_q_heads,
                &q,
                scale,
                None,
                &mut out_gsq_simd,
                detected_isa,
                1,
            )
            .unwrap();
        q4_cache
            .attention_layer(0)
            .unwrap()
            .flash_attention_heads(
                0..seq_len,
                n_q_heads,
                &q,
                scale,
                None,
                &mut out_q4,
                detected_isa,
                1,
            )
            .unwrap();

        for (&a, &b) in out_gsq_scalar.iter().zip(out_gsq_simd.iter()) {
            assert!(
                (a - b).abs() < 2e-3,
                "FunctionGemma 256-dim GsqQ4_0 scalar vs SIMD mismatch: {a} vs {b}"
            );
        }

        let cos_gsq = cosine_similarity(&out_f32, &out_gsq_simd);
        let cos_q4 = cosine_similarity(&out_f32, &out_q4);
        assert!(
            cos_gsq > 0.998 && cos_gsq > cos_q4,
            "expected FunctionGemma 256-dim GsqQ4_0 cosine ({cos_gsq}) > 0.998 and > RotatedQ4_0 ({cos_q4})"
        );
    }

    #[test]
    fn compressed_auto_kv_planner_excludes_q2_and_never_exceeds_budget() {
        // Large full-attention topology where `RotatedQ2_0` fits requested_ctx=32768
        // inside a tight budget, but the 3-4 bit ladder (`GsqQ4_0..TurboQuantK3V2`) does not.
        let specs: Vec<KvLayerSpec> = (0..32)
            .map(|l| KvLayerSpec::full_attention(l, 8, 128))
            .collect();
        let req_ctx = 32_768usize;
        let tq_bytes = measure_kv_bytes(&specs, KvPrecision::TurboQuantK3V2, req_ctx);
        let q2_bytes = measure_kv_bytes(&specs, KvPrecision::RotatedQ2_0, req_ctx);
        assert!(
            q2_bytes < tq_bytes,
            "test topology must have RotatedQ2_0 ({q2_bytes}) < TurboQuantK3V2 ({tq_bytes})"
        );
        // Choose usable RAM strictly between q2_bytes and tq_bytes so `resolve_auto_kv_plan`
        // selects RotatedQ2_0 at full context while the 3-4 bit ladder cannot fit full context.
        // At ~1.2 GiB RAM, 15% clamps to MIN_OS_HEADROOM_BYTES (512 MiB).
        let target_kv_budget = (q2_bytes + tq_bytes) / 2;
        let avail_ram_mb = (target_kv_budget + MIN_OS_HEADROOM_BYTES) / (1024 * 1024);
        let avail_bytes = avail_ram_mb * 1024 * 1024;
        let headroom = (avail_bytes * 15 / 100)
            .clamp(MIN_OS_HEADROOM_BYTES, MAX_OS_HEADROOM_BYTES)
            .min(avail_bytes / 2);
        let actual_kv_budget = avail_bytes - headroom;
        assert!(
            q2_bytes <= actual_kv_budget && tq_bytes > actual_kv_budget,
            "budget {actual_kv_budget} must sit strictly between q2 ({q2_bytes}) and tq ({tq_bytes})"
        );

        // 1. Explicit context MUST fail closed (never emit RotatedQ2_0 or over-budget RotatedQ4K2V).
        let explicit_err = resolve_compressed_auto_kv_plan_with_provenance(
            avail_ram_mb,
            0,
            true,
            &specs,
            req_ctx,
            DEFAULT_FALLBACK_KV_PRECISION,
            true,
        )
        .expect_err("explicit context exceeding 3-4 bit ladder must fail closed");
        assert!(
            explicit_err
                .to_string()
                .contains("3-4 bit compressed KV ladder"),
            "unexpected error: {explicit_err:#}"
        );

        // 2. Implicit context MUST stay on 3-4 bit ladder (never RotatedQ2_0) AND fit strictly inside budget.
        let capped = resolve_compressed_auto_kv_plan_with_provenance(
            avail_ram_mb,
            0,
            true,
            &specs,
            req_ctx,
            DEFAULT_FALLBACK_KV_PRECISION,
            false,
        )
        .expect("implicit context must cap strictly within budget on 3-4 bit ladder");
        assert_ne!(
            capped.precision,
            KvPrecision::RotatedQ2_0,
            "default compressed auto ladder must never select 2-bit RotatedQ2_0"
        );
        assert!(capped.effective_context > 0 && capped.effective_context < req_ctx);
        let actual_used = measure_kv_bytes(&specs, capped.precision, capped.effective_context);
        assert!(
            actual_used <= actual_kv_budget,
            "returned plan ({:?} @ ctx={}) uses {actual_used} B > budget {actual_kv_budget} B",
            capped.precision,
            capped.effective_context
        );
    }

    #[test]
    fn gqa4_fused_neon_q8_gsq_rotq4_turboquant_and_prob_skip_match_single_head_reference() {
        let isa = super::super::quant_kernels::detect_cpu_isa();
        let n_q_heads = 4usize;
        let n_kv_heads = 1usize;
        let head_dim = 256usize;
        let seq_len = 259usize; // exercises both 4-token tiles and 3-token tail
        let scale = 1.0f32 / (head_dim as f32).sqrt();

        // Peaked realistic distribution (~95% low-prob tail) to exercise PROB_SKIP_LOGIT_DELTA
        let mut q = vec![0.0f32; n_q_heads * head_dim];
        for (i, v) in q.iter_mut().enumerate() {
            *v = ((i as f32 * 0.173).sin()) * 3.0;
        }
        let mut ks = vec![0.0f32; seq_len * head_dim];
        let mut vs = vec![0.0f32; seq_len * head_dim];
        for pos in 0..seq_len {
            let sink = if pos < 3 || pos + 5 >= seq_len || pos % 43 == 0 {
                Some(pos % n_q_heads)
            } else {
                None
            };
            for d in 0..head_dim {
                let bg = ((pos * 13 + d * 7) as f32 * 0.031).cos() * 0.4;
                ks[pos * head_dim + d] = if let Some(qh) = sink {
                    q[qh * head_dim + d] * 0.8 + bg * 0.2
                } else {
                    bg
                };
                vs[pos * head_dim + d] = ((pos * 11 + d * 5) as f32 * 0.023).sin();
            }
        }

        for prec in [
            KvPrecision::F16,
            KvPrecision::Q8_0,
            KvPrecision::GsqQ4_0,
            KvPrecision::RotatedQ4_0,
            KvPrecision::TurboQuantK3V2,
        ] {
            let mut layer =
                PagedKvLayer::new(n_kv_heads, head_dim, seq_len, None, prec, 16).unwrap();
            for pos in 0..seq_len {
                layer
                    .append_kv(
                        pos,
                        &ks[pos * head_dim..(pos + 1) * head_dim],
                        &vs[pos * head_dim..(pos + 1) * head_dim],
                    )
                    .unwrap();
            }
            let mut single_out = vec![0.0f32; n_q_heads * head_dim];
            let mut scratch = vec![0.0f32; prec.required_scratch_len(head_dim).max(512)];
            for qh in 0..n_q_heads {
                layer
                    .flash_attention_head(
                        0..seq_len,
                        0,
                        &q[qh * head_dim..(qh + 1) * head_dim],
                        scale,
                        None,
                        &mut single_out[qh * head_dim..(qh + 1) * head_dim],
                        &mut scratch,
                        isa,
                    )
                    .unwrap();
            }
            let mut fused_out = vec![0.0f32; n_q_heads * head_dim];
            layer
                .flash_attention_heads(
                    0..seq_len,
                    n_q_heads,
                    &q,
                    scale,
                    None,
                    &mut fused_out,
                    isa,
                    1,
                )
                .unwrap();

            let max_diff = single_out
                .iter()
                .zip(fused_out.iter())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(
                max_diff < 1e-4,
                "GQA-4 fused output diverged from single-head reference for {prec}: max_diff={max_diff}"
            );
        }
    }
}
