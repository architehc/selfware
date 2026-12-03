//! Exact, bit-verified, pure-Rust K-quant, IQ-quant, fast quantized-activation
//! (`Q8_0 × Q*`), and parallel matvec SIMD kernels for Selfware's zero-dependency
//! in-process neural inference engine.
//!
//! All block layouts, scale unpackers, and codebook tables match `llama.cpp`
//! (`ggml-quants.c`, `b12859`) and PrismML (`PTQ1_0`, ID `143`) bit-for-bit:
//! - **Fast integer `Q8_0` activation kernels**: [`Q8_0Activation`],
//!   [`vec_dot_q8_0_q8_0`], [`vec_dot_q4_0_q8_0`], [`vec_dot_q4_k_q8_0`],
//!   [`vec_dot_q5_k_q8_0`], [`vec_dot_q6_k_q8_0`], [`vec_dot_iq4_nl_q8_0`],
//!   [`vec_dot_iq4_xs_q8_0`] with runtime-dispatched `aarch64` NEON (`sdot`
//!   dotprod + `vmull_s8`/`vpadalq_s16` fallback), `x86_64` AVX2, and exact
//!   scalar fallback.
//! - **K-quants (256 weights / superblock)**: `Q2_K` (84B), `Q3_K` (110B),
//!   `Q4_K` (144B), `Q5_K` (176B), `Q6_K` (210B).
//! - **IQ-quants**: `IQ4_NL` (18B / 32), `IQ4_XS` (136B / 256), and `IQ3_S`
//!   (110B / 256 with the exact 512-entry [`IQ3S_GRID`] codebook).
//! - **Fast ternary `PTQ1_0`**: [`vec_dot_ptq1_0_f32_fast`] using SIMD register
//!   digit unpacking and an L1-resident 256-entry 5-trit LUT.
//! - **Zero-dependency multi-threaded matvec**: [`matvec_parallel`] via
//!   [`std::thread::scope`], pre-quantizing activations once per matrix-vector
//!   product.

use anyhow::{bail, ensure, Result};

use super::gguf_preflight::GgmlType;
pub use super::quant_kernels::{
    advise_weight_region_dontneed, detect_mobile_pcore_threads, parse_android_pcore_count,
};
use super::quant_kernels::{
    bf16_to_f32, dequantize_ptq1_0_block, dequantize_q2_0_block, dequantize_q4_0_block,
    dequantize_q8_0_block, dot_f32_slice, f16_to_f32, vec_dot_q2_0_f32, vec_dot_q4_0_f32,
    vec_dot_q8_0_f32, CpuIsa, BYTES_PTQ1_0, BYTES_Q2_0, BYTES_Q4_0, BYTES_Q8_0, QK_PTQ1_0, QK_Q2_0,
    QK_Q4_0, QK_Q8_0,
};
#[cfg(target_arch = "x86_64")]
use super::quant_kernels::{
    f16_to_f32_avx512, host_has_avx512_vnni, ptq1_0_block_accum_avx512, vec_dot_ptq1_0_f32_avx512,
};

// ============================================================================
// Block geometry constants & exact codebooks (`ggml-common.h` / `ggml-quants.c`)
// ============================================================================

/// Standard superblock width for all K-quants and 256-weight IQ-quants.
pub const QK_K: usize = 256;

/// `Q2_K` (`ggml_type = 10`): 256 weights in 84 bytes (`16B scales + 64B qs + 2B d + 2B dmin`).
pub const QK_Q2_K: usize = QK_K;
pub const BYTES_Q2_K: usize = 84;

/// `Q3_K` (`ggml_type = 11`): 256 weights in 110 bytes (`32B hmask + 64B qs + 12B scales + 2B d`).
pub const QK_Q3_K: usize = QK_K;
pub const BYTES_Q3_K: usize = 110;

/// `Q4_K` (`ggml_type = 12`): 256 weights in 144 bytes (`2B d + 2B dmin + 12B scales + 128B qs`).
pub const QK_Q4_K: usize = QK_K;
pub const BYTES_Q4_K: usize = 144;

/// `Q5_K` (`ggml_type = 13`): 256 weights in 176 bytes (`2B d + 2B dmin + 12B scales + 32B qh + 128B qs`).
pub const QK_Q5_K: usize = QK_K;
pub const BYTES_Q5_K: usize = 176;

/// `Q6_K` (`ggml_type = 14`): 256 weights in 210 bytes (`128B ql + 64B qh + 16B scales + 2B d`).
pub const QK_Q6_K: usize = QK_K;
pub const BYTES_Q6_K: usize = 210;

/// `IQ4_NL` (`ggml_type = 20`): 32 weights in 18 bytes (`2B d + 16B qs`).
pub const QK_IQ4_NL: usize = 32;
pub const BYTES_IQ4_NL: usize = 18;

/// `IQ3_S` (`ggml_type = 21`): 256 weights in 110 bytes (`2B d + 64B qs + 8B qh + 32B signs + 4B scales`).
pub const QK_IQ3_S: usize = QK_K;
pub const BYTES_IQ3_S: usize = 110;

/// `IQ4_XS` (`ggml_type = 23`): 256 weights in 136 bytes (`2B d + 2B scales_h + 4B scales_l + 128B qs`).
pub const QK_IQ4_XS: usize = QK_K;
pub const BYTES_IQ4_XS: usize = 136;

/// Exact 16-entry non-linear 4-bit lookup table shared by `IQ4_NL` and `IQ4_XS`
/// (`kvalues_iq4nl` in `ggml-quants.c`).
pub const KVALUES_IQ4NL: [i8; 16] = [
    -127, -104, -83, -65, -49, -35, -22, -10, 1, 13, 25, 38, 53, 69, 89, 113,
];

/// Exact 512-entry `IQ3_S` lattice codebook (`iq3s_grid` in `ggml-quants.c`,
/// `llama.cpp b12859`). Each `u32` packs 4 unsigned odd magnitudes in
/// `{1, 3, 5, 7, 9, 11, 13, 15}` in little-endian byte order (`byte 0` = lane 0).
pub const IQ3S_GRID: [u32; 512] = [
    0x01010101, 0x01010103, 0x01010105, 0x0101010b, 0x0101010f, 0x01010301, 0x01010303, 0x01010305,
    0x01010309, 0x0101030d, 0x01010501, 0x01010503, 0x0101050b, 0x01010707, 0x01010901, 0x01010905,
    0x0101090b, 0x0101090f, 0x01010b03, 0x01010b07, 0x01010d01, 0x01010d05, 0x01010f03, 0x01010f09,
    0x01010f0f, 0x01030101, 0x01030103, 0x01030105, 0x01030109, 0x01030301, 0x01030303, 0x0103030b,
    0x01030501, 0x01030507, 0x0103050f, 0x01030703, 0x0103070b, 0x01030909, 0x01030d03, 0x01030d0b,
    0x01030f05, 0x01050101, 0x01050103, 0x0105010b, 0x0105010f, 0x01050301, 0x01050307, 0x0105030d,
    0x01050503, 0x0105050b, 0x01050701, 0x01050709, 0x01050905, 0x0105090b, 0x0105090f, 0x01050b03,
    0x01050b07, 0x01050f01, 0x01050f07, 0x01070107, 0x01070303, 0x0107030b, 0x01070501, 0x01070505,
    0x01070703, 0x01070707, 0x0107070d, 0x01070909, 0x01070b01, 0x01070b05, 0x01070d0f, 0x01070f03,
    0x01070f0b, 0x01090101, 0x01090307, 0x0109030f, 0x01090503, 0x01090509, 0x01090705, 0x01090901,
    0x01090907, 0x01090b03, 0x01090f01, 0x010b0105, 0x010b0109, 0x010b0501, 0x010b0505, 0x010b050d,
    0x010b0707, 0x010b0903, 0x010b090b, 0x010b090f, 0x010b0d0d, 0x010b0f07, 0x010d010d, 0x010d0303,
    0x010d0307, 0x010d0703, 0x010d0b05, 0x010d0f03, 0x010f0101, 0x010f0105, 0x010f0109, 0x010f0501,
    0x010f0505, 0x010f050d, 0x010f0707, 0x010f0b01, 0x010f0b09, 0x03010101, 0x03010103, 0x03010105,
    0x03010109, 0x03010301, 0x03010303, 0x03010307, 0x0301030b, 0x0301030f, 0x03010501, 0x03010505,
    0x03010703, 0x03010709, 0x0301070d, 0x03010b09, 0x03010b0d, 0x03010d03, 0x03010f05, 0x03030101,
    0x03030103, 0x03030107, 0x0303010d, 0x03030301, 0x03030309, 0x03030503, 0x03030701, 0x03030707,
    0x03030903, 0x03030b01, 0x03030b05, 0x03030f01, 0x03030f0d, 0x03050101, 0x03050305, 0x0305030b,
    0x0305030f, 0x03050501, 0x03050509, 0x03050705, 0x03050901, 0x03050907, 0x03050b0b, 0x03050d01,
    0x03050f05, 0x03070103, 0x03070109, 0x0307010f, 0x03070301, 0x03070307, 0x03070503, 0x0307050f,
    0x03070701, 0x03070709, 0x03070903, 0x03070d05, 0x03070f01, 0x03090107, 0x0309010b, 0x03090305,
    0x03090309, 0x03090703, 0x03090707, 0x03090905, 0x0309090d, 0x03090b01, 0x03090b09, 0x030b0103,
    0x030b0301, 0x030b0307, 0x030b0503, 0x030b0701, 0x030b0705, 0x030b0b03, 0x030d0501, 0x030d0509,
    0x030d050f, 0x030d0909, 0x030d090d, 0x030f0103, 0x030f0107, 0x030f0301, 0x030f0305, 0x030f0503,
    0x030f070b, 0x030f0903, 0x030f0d05, 0x030f0f01, 0x05010101, 0x05010103, 0x05010107, 0x0501010b,
    0x0501010f, 0x05010301, 0x05010305, 0x05010309, 0x0501030d, 0x05010503, 0x05010507, 0x0501050f,
    0x05010701, 0x05010705, 0x05010903, 0x05010907, 0x0501090b, 0x05010b01, 0x05010b05, 0x05010d0f,
    0x05010f01, 0x05010f07, 0x05010f0b, 0x05030101, 0x05030105, 0x05030301, 0x05030307, 0x0503030f,
    0x05030505, 0x0503050b, 0x05030703, 0x05030709, 0x05030905, 0x05030b03, 0x05050103, 0x05050109,
    0x0505010f, 0x05050503, 0x05050507, 0x05050701, 0x0505070f, 0x05050903, 0x05050b07, 0x05050b0f,
    0x05050f03, 0x05050f09, 0x05070101, 0x05070105, 0x0507010b, 0x05070303, 0x05070505, 0x05070509,
    0x05070703, 0x05070707, 0x05070905, 0x05070b01, 0x05070d0d, 0x05090103, 0x0509010f, 0x05090501,
    0x05090507, 0x05090705, 0x0509070b, 0x05090903, 0x05090f05, 0x05090f0b, 0x050b0109, 0x050b0303,
    0x050b0505, 0x050b070f, 0x050b0901, 0x050b0b07, 0x050b0f01, 0x050d0101, 0x050d0105, 0x050d010f,
    0x050d0503, 0x050d0b0b, 0x050d0d03, 0x050f010b, 0x050f0303, 0x050f050d, 0x050f0701, 0x050f0907,
    0x050f0b01, 0x07010105, 0x07010303, 0x07010307, 0x0701030b, 0x0701030f, 0x07010505, 0x07010703,
    0x07010707, 0x0701070b, 0x07010905, 0x07010909, 0x0701090f, 0x07010b03, 0x07010d07, 0x07010f03,
    0x07030103, 0x07030107, 0x0703010b, 0x07030309, 0x07030503, 0x07030507, 0x07030901, 0x07030d01,
    0x07030f05, 0x07030f0d, 0x07050101, 0x07050305, 0x07050501, 0x07050705, 0x07050709, 0x07050b01,
    0x07070103, 0x07070301, 0x07070309, 0x07070503, 0x07070507, 0x0707050f, 0x07070701, 0x07070903,
    0x07070907, 0x0707090f, 0x07070b0b, 0x07070f07, 0x07090107, 0x07090303, 0x0709030d, 0x07090505,
    0x07090703, 0x07090b05, 0x07090d01, 0x07090d09, 0x070b0103, 0x070b0301, 0x070b0305, 0x070b050b,
    0x070b0705, 0x070b0909, 0x070b0b0d, 0x070b0f07, 0x070d030d, 0x070d0903, 0x070f0103, 0x070f0107,
    0x070f0501, 0x070f0505, 0x070f070b, 0x09010101, 0x09010109, 0x09010305, 0x09010501, 0x09010509,
    0x0901050f, 0x09010705, 0x09010903, 0x09010b01, 0x09010f01, 0x09030105, 0x0903010f, 0x09030303,
    0x09030307, 0x09030505, 0x09030701, 0x0903070b, 0x09030907, 0x09030b03, 0x09030b0b, 0x09050103,
    0x09050107, 0x09050301, 0x0905030b, 0x09050503, 0x09050707, 0x09050901, 0x09050b0f, 0x09050d05,
    0x09050f01, 0x09070109, 0x09070303, 0x09070307, 0x09070501, 0x09070505, 0x09070703, 0x0907070b,
    0x09090101, 0x09090105, 0x09090509, 0x0909070f, 0x09090901, 0x09090f03, 0x090b010b, 0x090b010f,
    0x090b0503, 0x090b0d05, 0x090d0307, 0x090d0709, 0x090d0d01, 0x090f0301, 0x090f030b, 0x090f0701,
    0x090f0907, 0x090f0b03, 0x0b010105, 0x0b010301, 0x0b010309, 0x0b010505, 0x0b010901, 0x0b010909,
    0x0b01090f, 0x0b010b05, 0x0b010d0d, 0x0b010f09, 0x0b030103, 0x0b030107, 0x0b03010b, 0x0b030305,
    0x0b030503, 0x0b030705, 0x0b030f05, 0x0b050101, 0x0b050303, 0x0b050507, 0x0b050701, 0x0b05070d,
    0x0b050b07, 0x0b070105, 0x0b07010f, 0x0b070301, 0x0b07050f, 0x0b070909, 0x0b070b03, 0x0b070d0b,
    0x0b070f07, 0x0b090103, 0x0b090109, 0x0b090501, 0x0b090705, 0x0b09090d, 0x0b0b0305, 0x0b0b050d,
    0x0b0b0b03, 0x0b0b0b07, 0x0b0d0905, 0x0b0f0105, 0x0b0f0109, 0x0b0f0505, 0x0d010303, 0x0d010307,
    0x0d01030b, 0x0d010703, 0x0d010707, 0x0d010d01, 0x0d030101, 0x0d030501, 0x0d03050f, 0x0d030d09,
    0x0d050305, 0x0d050709, 0x0d050905, 0x0d050b0b, 0x0d050d05, 0x0d050f01, 0x0d070101, 0x0d070309,
    0x0d070503, 0x0d070901, 0x0d09050b, 0x0d090907, 0x0d090d05, 0x0d0b0101, 0x0d0b0107, 0x0d0b0709,
    0x0d0b0d01, 0x0d0d010b, 0x0d0d0901, 0x0d0f0303, 0x0d0f0307, 0x0f010101, 0x0f010109, 0x0f01010f,
    0x0f010501, 0x0f010505, 0x0f01070d, 0x0f010901, 0x0f010b09, 0x0f010d05, 0x0f030105, 0x0f030303,
    0x0f030509, 0x0f030907, 0x0f03090b, 0x0f050103, 0x0f050109, 0x0f050301, 0x0f05030d, 0x0f050503,
    0x0f050701, 0x0f050b03, 0x0f070105, 0x0f070705, 0x0f07070b, 0x0f070b07, 0x0f090103, 0x0f09010b,
    0x0f090307, 0x0f090501, 0x0f090b01, 0x0f0b0505, 0x0f0b0905, 0x0f0d0105, 0x0f0d0703, 0x0f0f0101,
];

/// Compile-time 5-trit unpack table for PrismML `PTQ1_0` (`block_ptq1_0`).
/// Every byte `b` in `0..=255` decodes via 5 iterations of `(byte * 3) >> 8 - 1`
/// (and `qh` bytes use the first 4 entries of the identical recurrence).
const fn build_ptq1_0_trit_lut() -> [[i8; 5]; 256] {
    let mut table = [[0i8; 5]; 256];
    let mut b = 0usize;
    while b < 256 {
        let mut byte = b as u8;
        let mut m = 0usize;
        while m < 5 {
            let prod = (byte as u16) * 3;
            table[b][m] = ((prod >> 8) as i8) - 1;
            byte = prod as u8;
            m += 1;
        }
        b += 1;
    }
    table
}

const PTQ1_0_TRIT_LUT: [[i8; 5]; 256] = build_ptq1_0_trit_lut();

// ============================================================================
// Architecture-specific low-level SIMD primitives
// ============================================================================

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
unsafe fn neon_dot16_s8_vmull(
    a: std::arch::aarch64::int8x16_t,
    b: std::arch::aarch64::int8x16_t,
) -> i32 {
    use std::arch::aarch64::*;
    let p0 = vmull_s8(vget_low_s8(a), vget_low_s8(b));
    let p1 = vmull_s8(vget_high_s8(a), vget_high_s8(b));
    let acc = vpadalq_s16(vpaddlq_s16(p0), p1);
    vaddvq_s32(acc)
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn neon_dot32_s8_vmull(
    a0: std::arch::aarch64::int8x16_t,
    a1: std::arch::aarch64::int8x16_t,
    b0: std::arch::aarch64::int8x16_t,
    b1: std::arch::aarch64::int8x16_t,
) -> i32 {
    use std::arch::aarch64::*;
    let p0 = vmull_s8(vget_low_s8(a0), vget_low_s8(b0));
    let p1 = vmull_s8(vget_high_s8(a0), vget_high_s8(b0));
    let p2 = vmull_s8(vget_low_s8(a1), vget_low_s8(b1));
    let p3 = vmull_s8(vget_high_s8(a1), vget_high_s8(b1));
    let acc = vpadalq_s16(vpaddlq_s16(p0), p1);
    let acc = vpadalq_s16(vpadalq_s16(acc, p2), p3);
    vaddvq_s32(acc)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn avx2_hsum_i32_128(v: std::arch::x86_64::__m128i) -> i32 {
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
unsafe fn avx2_hsum_i32(v: std::arch::x86_64::__m256i) -> i32 {
    use std::arch::x86_64::*;
    let hi = _mm256_extracti128_si256::<1>(v);
    let lo = _mm256_castsi256_si128(v);
    avx2_hsum_i32_128(_mm_add_epi32(lo, hi))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn avx2_dot32_s8_exact(
    vw: std::arch::x86_64::__m256i,
    vx: std::arch::x86_64::__m256i,
    ones: std::arch::x86_64::__m256i,
) -> i32 {
    use std::arch::x86_64::*;
    // `vx` is guaranteed in `[-127, 127]` by `Q8_0Activation`, so negating `vx`
    // never overflows `i8`. If `vw[i] == -128`, `_mm256_sign_epi8(vw, vw)` yields
    // `0x80` (`128u8`), `_mm256_sign_epi8(vx, vw)` yields `-vx[i]`, and
    // `128 * (-vx[i]) == (-128) * vx[i]` with max pair sum `2 * 128 * 127 = 32512 <= i16::MAX`.
    let aw = _mm256_sign_epi8(vw, vw);
    let sx = _mm256_sign_epi8(vx, vw);
    let p16 = _mm256_maddubs_epi16(aw, sx);
    let p32 = _mm256_madd_epi16(p16, ones);
    avx2_hsum_i32(p32)
}

/// Horizontal sum of four 256-bit `i32` vectors `[a, b, c, d]` into one
/// `__m128i` `[sum(a), sum(b), sum(c), sum(d)]` using pure 128-bit ALU/unpack
/// instructions (zero cross-lane ZMM penalties).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn avx2_hsum_i32_4x8(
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

/// Horizontal sum of four 128-bit lanes across two 256-bit `i32` vectors
/// (`p01 = [A|B]`, `p23 = [C|D]`) into one `__m128i` `[sum(A), sum(B), sum(C), sum(D)]`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn avx2_hsum_i32_2ymm_4x4(
    p01: std::arch::x86_64::__m256i,
    p23: std::arch::x86_64::__m256i,
) -> std::arch::x86_64::__m128i {
    use std::arch::x86_64::*;
    let a4 = _mm256_castsi256_si128(p01);
    let b4 = _mm256_extracti128_si256::<1>(p01);
    let c4 = _mm256_castsi256_si128(p23);
    let d4 = _mm256_extracti128_si256::<1>(p23);
    let ab = _mm_add_epi32(_mm_unpacklo_epi32(a4, b4), _mm_unpackhi_epi32(a4, b4));
    let cd = _mm_add_epi32(_mm_unpacklo_epi32(c4, d4), _mm_unpackhi_epi32(c4, d4));
    _mm_add_epi32(_mm_unpacklo_epi64(ab, cd), _mm_unpackhi_epi64(ab, cd))
}

/// Horizontal sum of two 512-bit ZMM `i32` vectors (`v0 = [A|B]`, `v1 = [C|D]`)
/// into one `__m128i` `[sum(A), sum(C), sum(B), sum(D)]` using only two
/// 256-bit extracts + `avx2_hsum_i32_4x8`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
#[inline]
unsafe fn avx512_hsum_i32_2zmm_interleaved(
    v0: std::arch::x86_64::__m512i,
    v1: std::arch::x86_64::__m512i,
) -> std::arch::x86_64::__m128i {
    use std::arch::x86_64::*;
    avx2_hsum_i32_4x8(
        _mm512_castsi512_si256(v0),
        _mm512_castsi512_si256(v1),
        _mm512_extracti64x4_epi64::<1>(v0),
        _mm512_extracti64x4_epi64::<1>(v1),
    )
}

/// Horizontal sum of each of the four 128-bit lanes of a 512-bit ZMM register,
/// packed into one `__m128i` (`[sum(0..4), sum(4..8), sum(8..12), sum(12..16)]`).
/// `lane_idx` must be `_mm512_setr_epi32(0, 4, 8, 12, 0, ...)`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
#[inline]
unsafe fn avx512_hsum_i32_4x4(
    v: std::arch::x86_64::__m512i,
    lane_idx: std::arch::x86_64::__m512i,
) -> std::arch::x86_64::__m128i {
    use std::arch::x86_64::*;
    let t1 = _mm512_add_epi32(v, _mm512_shuffle_epi32::<0b01_00_11_10>(v));
    let t2 = _mm512_add_epi32(t1, _mm512_shuffle_epi32::<0b10_11_00_01>(t1));
    _mm512_castsi512_si128(_mm512_permutexvar_epi32(lane_idx, t2))
}

/// Exact 32-byte signed `i8 × i8` partial dot product (`8 x i32` lanes) using
/// 256-bit AVX-512VL + AVX-512VNNI `vpdpbusd` (zero k-mask domain crossings).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
#[inline]
unsafe fn avx512_dot32_s8_vec(
    vw: std::arch::x86_64::__m256i,
    vx: std::arch::x86_64::__m256i,
    zero256: std::arch::x86_64::__m256i,
) -> std::arch::x86_64::__m256i {
    use std::arch::x86_64::*;
    let aw = _mm256_sign_epi8(vw, vw);
    let sx = _mm256_sign_epi8(vx, vw);
    _mm256_dpbusd_epi32(zero256, aw, sx)
}

/// Exact 32-byte signed `i8 × i8` dot product using 256-bit AVX-512VL +
/// AVX-512VNNI `vpdpbusd` (for odd-block tails).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
#[inline]
unsafe fn avx512_dot32_s8_exact(
    vw: std::arch::x86_64::__m256i,
    vx: std::arch::x86_64::__m256i,
    zero256: std::arch::x86_64::__m256i,
) -> i32 {
    avx2_hsum_i32(avx512_dot32_s8_vec(vw, vx, zero256))
}

/// Convert four little-endian IEEE-754 `f16` bit patterns into one `__m128`
/// using a single hardware F16C `vcvtph2ps` instruction.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
#[inline]
unsafe fn f16x4_to_f32x4_avx512(b0: u16, b1: u16, b2: u16, b3: u16) -> std::arch::x86_64::__m128 {
    use std::arch::x86_64::*;
    _mm_cvtph_ps(_mm_set_epi16(
        0, 0, 0, 0, b3 as i16, b2 as i16, b1 as i16, b0 as i16,
    ))
}

/// Branchless bit-parallel unpack of all 8 6-bit `(scale, min)` pairs from a
/// 12-byte `Q4_K`/`Q5_K` `scales` header, identical to `get_scale_min_k4(0..8)`.
#[cfg(target_arch = "x86_64")]
#[inline]
fn unpack_k4_scales_mins(scales: &[u8]) -> ([u8; 8], [u8; 8]) {
    const KMASK1: u32 = 0x3f3f_3f3f;
    const KMASK2: u32 = 0x0f0f_0f0f;
    const KMASK3: u32 = 0x0303_0303;
    let u0 = u32::from_le_bytes([scales[0], scales[1], scales[2], scales[3]]);
    let u1 = u32::from_le_bytes([scales[4], scales[5], scales[6], scales[7]]);
    let u2 = u32::from_le_bytes([scales[8], scales[9], scales[10], scales[11]]);
    let sc_lo = (u0 & KMASK1).to_le_bytes();
    let m_lo = (u1 & KMASK1).to_le_bytes();
    let sc_hi = ((u2 & KMASK2) | (((u0 >> 6) & KMASK3) << 4)).to_le_bytes();
    let m_hi = (((u2 >> 4) & KMASK2) | (((u1 >> 6) & KMASK3) << 4)).to_le_bytes();
    (
        [
            sc_lo[0], sc_lo[1], sc_lo[2], sc_lo[3], sc_hi[0], sc_hi[1], sc_hi[2], sc_hi[3],
        ],
        [
            m_lo[0], m_lo[1], m_lo[2], m_lo[3], m_hi[0], m_hi[1], m_hi[2], m_hi[3],
        ],
    )
}

/// Precompute a 64-byte `Q5_K` high-bit test mask: low 32 bytes test `bit_lo`
/// and high 32 bytes test `bit_hi`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
#[inline]
unsafe fn q5k_hbit_pair_mask_zmm(bit_lo: u32, bit_hi: u32) -> std::arch::x86_64::__m512i {
    use std::arch::x86_64::*;
    let lo = _mm256_set1_epi8((1u8 << bit_lo) as i8);
    let hi = _mm256_set1_epi8((1u8 << bit_hi) as i8);
    _mm512_inserti64x4::<1>(_mm512_castsi256_si512(lo), hi)
}

/// Compute all 8 exact `Q4_K`/`Q5_K` subblock float terms from two `__m128i`
/// dot-product vectors (`dots03`, `dots47`) and preloaded activation scales/bsums
/// in a single 8-wide AVX2 pass (matching scalar IEEE-754 operation order
/// without FMA contraction) and accumulate into `total` in exact subblock order `0..8`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
#[allow(clippy::too_many_arguments)]
#[inline]
unsafe fn k4_accum_8_preloaded_avx512(
    mut total: f32,
    d: f32,
    dmin: f32,
    sc: &[u8; 8],
    mins: &[u8; 8],
    dots03: std::arch::x86_64::__m128i,
    dots47: std::arch::x86_64::__m128i,
    xsc8: std::arch::x86_64::__m256,
    bs8: std::arch::x86_64::__m256,
) -> f32 {
    use std::arch::x86_64::*;
    let dots8 = _mm256_cvtepi32_ps(_mm256_set_m128i(dots47, dots03));
    let sc8 = _mm256_cvtepi32_ps(_mm256_cvtepu8_epi32(_mm_loadl_epi64(
        sc.as_ptr() as *const __m128i
    )));
    let min8 = _mm256_cvtepi32_ps(_mm256_cvtepu8_epi32(_mm_loadl_epi64(
        mins.as_ptr() as *const __m128i
    )));

    let pos = _mm256_mul_ps(_mm256_mul_ps(_mm256_set1_ps(d), sc8), dots8);
    let neg = _mm256_mul_ps(_mm256_mul_ps(_mm256_set1_ps(dmin), min8), bs8);
    let terms = _mm256_mul_ps(xsc8, _mm256_sub_ps(pos, neg));
    let mut t = [0.0f32; 8];
    _mm256_storeu_ps(t.as_mut_ptr(), terms);
    for &v in &t {
        total += v;
    }
    total
}

/// Compute all 8 exact `Q4_K`/`Q5_K` subblock float terms from two `__m128i`
/// dot-product vectors (`dots03`, `dots47`) in a single 8-wide AVX2 pass.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
#[allow(clippy::too_many_arguments)]
#[inline]
unsafe fn k4_accum_8_exact_avx512(
    total: f32,
    d: f32,
    dmin: f32,
    sc: &[u8; 8],
    mins: &[u8; 8],
    dots03: std::arch::x86_64::__m128i,
    dots47: std::arch::x86_64::__m128i,
    act_sc_ptr: *const f32,
    act_bs_ptr: *const i32,
) -> f32 {
    use std::arch::x86_64::*;
    let bs8 = _mm256_cvtepi32_ps(_mm256_loadu_si256(act_bs_ptr as *const __m256i));
    let xsc8 = _mm256_loadu_ps(act_sc_ptr);
    k4_accum_8_preloaded_avx512(total, d, dmin, sc, mins, dots03, dots47, xsc8, bs8)
}

// ============================================================================
// Split-SOA Pre-Quantized `Q8_0` Activation Buffer
// ============================================================================

/// Pre-quantized `Q8_0`-style activation vector stored in a cache-friendly
/// split Structure-of-Arrays (SOA) layout.
///
/// Quantize an `f32` activation vector **once** per matvec via
/// [`Q8_0Activation::quantize`] (or [`Q8_0Activation::quantize_into`] to reuse
/// heap capacity), then reuse it across all output rows for fast integer
/// `Q8_0 × Q*` dot products (`Q8_0`, `Q4_0`, `Q4_K`, `Q5_K`, `Q6_K`, `IQ4_NL`,
/// `IQ4_XS`).
///
/// Invariant: every element of [`quants`](Self::quants) lies strictly in
/// `[-127, 127]` (never `-128`), guaranteeing exact overflow-free AVX2
/// `_mm256_sign_epi8` + `_mm256_maddubs_epi16` integer dot products.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Q8_0Activation {
    /// Per-32-element block FP32 scales (`len == num_blocks`).
    scales: Vec<f32>,
    /// Contiguous quantized activation values in `[-127, 127]` (`len == num_blocks * 32`).
    quants: Vec<i8>,
    /// Precomputed 32-element integer sums `sum_{i=0..31} quants[b*32 + i] as i32`.
    bsums: Vec<i32>,
    /// Precomputed 16-element half-block sums `sum_{i=0..15} quants[h*16 + i] as i32`.
    bsums16: Vec<i32>,
}

impl Q8_0Activation {
    /// Construct an empty activation buffer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Quantize an `f32` slice whose length is a multiple of 32 into a new
    /// [`Q8_0Activation`].
    pub fn quantize(x: &[f32]) -> Result<Self> {
        let mut act = Self::new();
        act.quantize_into(x)?;
        Ok(act)
    }

    /// Alias for [`Self::quantize`].
    pub fn from_f32(x: &[f32]) -> Result<Self> {
        Self::quantize(x)
    }

    /// Quantize `x` into `self`, reusing existing `Vec` allocations.
    pub fn quantize_into(&mut self, x: &[f32]) -> Result<()> {
        ensure!(
            x.len().is_multiple_of(QK_Q8_0),
            "Q8_0Activation length {} is not a multiple of {QK_Q8_0}",
            x.len()
        );
        let n_blocks = x.len() / QK_Q8_0;
        self.scales.clear();
        self.quants.clear();
        self.bsums.clear();
        self.bsums16.clear();
        self.scales.reserve(n_blocks);
        self.quants.reserve(x.len());
        self.bsums.reserve(n_blocks);
        self.bsums16.reserve(n_blocks * 2);

        for chunk in x.as_chunks::<QK_Q8_0>().0 {
            let amax = chunk.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
            let d = amax / 127.0;
            let inv_d = if d != 0.0 { 1.0 / d } else { 0.0 };
            self.scales.push(d);

            let mut sum_lo = 0i32;
            for &v in &chunk[..16] {
                let q = (v * inv_d).round().clamp(-127.0, 127.0) as i8;
                self.quants.push(q);
                sum_lo += i32::from(q);
            }
            let mut sum_hi = 0i32;
            for &v in &chunk[16..] {
                let q = (v * inv_d).round().clamp(-127.0, 127.0) as i8;
                self.quants.push(q);
                sum_hi += i32::from(q);
            }
            self.bsums16.push(sum_lo);
            self.bsums16.push(sum_hi);
            self.bsums.push(sum_lo + sum_hi);
        }
        Ok(())
    }

    /// Total number of activation elements (`num_blocks() * 32`).
    #[inline]
    pub fn len(&self) -> usize {
        self.quants.len()
    }

    /// True if the activation vector has length 0.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.quants.is_empty()
    }

    /// Number of 32-element `Q8_0` blocks.
    #[inline]
    pub fn num_blocks(&self) -> usize {
        self.scales.len()
    }

    /// Per-block `f32` quantization scales.
    #[inline]
    pub fn scales(&self) -> &[f32] {
        &self.scales
    }

    /// Quantized signed activation bytes (strictly in `[-127, 127]`).
    #[inline]
    pub fn quants(&self) -> &[i8] {
        &self.quants
    }

    /// Precomputed 32-element integer sums per block.
    #[inline]
    pub fn bsums(&self) -> &[i32] {
        &self.bsums
    }

    /// Precomputed 16-element integer sums (2 entries per block).
    #[inline]
    pub fn bsums16(&self) -> &[i32] {
        &self.bsums16
    }
}

// ============================================================================
// 1. Fast Quantized-Activation `Q8_0 × Q8_0`, `Q4_0 × Q8_0`, & Fast `PTQ1_0`
// ============================================================================

/// Fast integer dot product between a packed `Q8_0` weight row (`34 B / 32`)
/// and a pre-quantized [`Q8_0Activation`].
///
/// Computes exact `sum_b (d_w * d_x * sum_{i=0..31} (w_q[i] as i32) * (x_q[i] as i32))`
/// using runtime-dispatched `aarch64` NEON (`sdot` / `vmull_s8`), `x86_64` AVX2,
/// or scalar integer accumulation.
pub fn vec_dot_q8_0_q8_0(w_raw: &[u8], act: &Q8_0Activation, isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_Q8_0),
        "Q8_0 weight buffer length {} is not a multiple of {BYTES_Q8_0}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_Q8_0;
    ensure!(
        act.num_blocks() == n_blocks,
        "Q8_0Activation block count {} does not match {} Q8_0 weight blocks",
        act.num_blocks(),
        n_blocks
    );

    #[cfg(target_arch = "aarch64")]
    {
        if matches!(isa, CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q8_0_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q8_0_q8_0_neon(w_raw, act, n_blocks) });
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q8_0_q8_0_avx512(w_raw, act, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
        {
            // SAFETY: AVX2 verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q8_0_q8_0_avx2(w_raw, act, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_q8_0_q8_0_scalar(w_raw, act, n_blocks))
}

fn vec_dot_q8_0_q8_0_scalar(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q8_0..(b + 1) * BYTES_Q8_0];
        let x_q = &act.quants[b * QK_Q8_0..(b + 1) * QK_Q8_0];
        let d_w = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let d_x = act.scales[b];
        let mut isum = 0i32;
        for i in 0..QK_Q8_0 {
            isum += i32::from(blk[2 + i] as i8) * i32::from(x_q[i]);
        }
        total += (d_w * d_x) * (isum as f32);
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_q8_0_q8_0_neon_dotprod(
    w_raw: &[u8],
    act: &Q8_0Activation,
    n_blocks: usize,
) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = act.quants.as_ptr();
    let zero = vdupq_n_s32(0);
    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let d_x = *act.scales.get_unchecked(b);
        let w_qs = w_ptr.add(2) as *const i8;
        let w0 = vld1q_s8(w_qs);
        let w1 = vld1q_s8(w_qs.add(16));
        let x0 = vld1q_s8(x_ptr);
        let x1 = vld1q_s8(x_ptr.add(16));
        let acc = neon_sdot_s32(neon_sdot_s32(zero, w0, x0), w1, x1);
        let isum = vaddvq_s32(acc);
        total += (d_w * d_x) * (isum as f32);
        w_ptr = w_ptr.add(BYTES_Q8_0);
        x_ptr = x_ptr.add(QK_Q8_0);
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_q8_0_q8_0_neon(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = act.quants.as_ptr();
    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let d_x = *act.scales.get_unchecked(b);
        let w_qs = w_ptr.add(2) as *const i8;
        let w0 = vld1q_s8(w_qs);
        let w1 = vld1q_s8(w_qs.add(16));
        let x0 = vld1q_s8(x_ptr);
        let x1 = vld1q_s8(x_ptr.add(16));
        let isum = neon_dot32_s8_vmull(w0, w1, x0, x1);
        total += (d_w * d_x) * (isum as f32);
        w_ptr = w_ptr.add(BYTES_Q8_0);
        x_ptr = x_ptr.add(QK_Q8_0);
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_q8_0_q8_0_avx512(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = act.quants.as_ptr();
    let zero256 = _mm256_setzero_si256();
    let mut b = 0usize;

    // 4-way unrolled 256-bit AVX-512VL+VNNI (`vpdpbusd ymm`): avoids Zen 4
    // k-mask domain crossings (`vpmovb2m`) and ZMM cross-lane insert/extract,
    // batching 4 f16 scale decodes (`vcvtph2ps`) and 4-way horizontal sum.
    while b + 3 < n_blocks {
        if b + 8 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_ptr.add(8 * BYTES_Q8_0) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(x_ptr.add(8 * QK_Q8_0));
        }
        let w0_ptr = w_ptr;
        let w1_ptr = w_ptr.add(BYTES_Q8_0);
        let w2_ptr = w_ptr.add(2 * BYTES_Q8_0);
        let w3_ptr = w_ptr.add(3 * BYTES_Q8_0);

        let p0 = avx512_dot32_s8_vec(
            _mm256_loadu_si256(w0_ptr.add(2) as *const __m256i),
            _mm256_loadu_si256(x_ptr as *const __m256i),
            zero256,
        );
        let p1 = avx512_dot32_s8_vec(
            _mm256_loadu_si256(w1_ptr.add(2) as *const __m256i),
            _mm256_loadu_si256(x_ptr.add(QK_Q8_0) as *const __m256i),
            zero256,
        );
        let p2 = avx512_dot32_s8_vec(
            _mm256_loadu_si256(w2_ptr.add(2) as *const __m256i),
            _mm256_loadu_si256(x_ptr.add(2 * QK_Q8_0) as *const __m256i),
            zero256,
        );
        let p3 = avx512_dot32_s8_vec(
            _mm256_loadu_si256(w3_ptr.add(2) as *const __m256i),
            _mm256_loadu_si256(x_ptr.add(3 * QK_Q8_0) as *const __m256i),
            zero256,
        );

        let isums4 = avx2_hsum_i32_4x8(p0, p1, p2, p3);
        let dw4 = f16x4_to_f32x4_avx512(
            u16::from_le_bytes([*w0_ptr, *w0_ptr.add(1)]),
            u16::from_le_bytes([*w1_ptr, *w1_ptr.add(1)]),
            u16::from_le_bytes([*w2_ptr, *w2_ptr.add(1)]),
            u16::from_le_bytes([*w3_ptr, *w3_ptr.add(1)]),
        );
        let dx4 = _mm_loadu_ps(act.scales.as_ptr().add(b));
        let terms = _mm_mul_ps(_mm_mul_ps(dw4, dx4), _mm_cvtepi32_ps(isums4));
        let mut t = [0.0f32; 4];
        _mm_storeu_ps(t.as_mut_ptr(), terms);
        total += t[0];
        total += t[1];
        total += t[2];
        total += t[3];

        w_ptr = w_ptr.add(4 * BYTES_Q8_0);
        x_ptr = x_ptr.add(4 * QK_Q8_0);
        b += 4;
    }
    while b < n_blocks {
        let d_w = f16_to_f32_avx512(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let d_x = *act.scales.get_unchecked(b);
        let vw = _mm256_loadu_si256(w_ptr.add(2) as *const __m256i);
        let vx = _mm256_loadu_si256(x_ptr as *const __m256i);
        let isum = avx512_dot32_s8_exact(vw, vx, zero256);
        total += (d_w * d_x) * (isum as f32);
        w_ptr = w_ptr.add(BYTES_Q8_0);
        x_ptr = x_ptr.add(QK_Q8_0);
        b += 1;
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_q8_0_q8_0_avx2(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = act.quants.as_ptr();
    let ones = _mm256_set1_epi16(1);
    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let d_x = *act.scales.get_unchecked(b);
        let vw = _mm256_loadu_si256(w_ptr.add(2) as *const __m256i);
        let vx = _mm256_loadu_si256(x_ptr as *const __m256i);
        let isum = avx2_dot32_s8_exact(vw, vx, ones);
        total += (d_w * d_x) * (isum as f32);
        w_ptr = w_ptr.add(BYTES_Q8_0);
        x_ptr = x_ptr.add(QK_Q8_0);
    }
    total
}

/// Fast integer dot product between a packed `Q4_0` weight row (`18 B / 32`)
/// and a pre-quantized [`Q8_0Activation`].
///
/// Unpacks lower 16 elements from low nibbles `- 8` and upper 16 elements from
/// high nibbles `- 8` matching `ggml` `block_q4_0`.
pub fn vec_dot_q4_0_q8_0(w_raw: &[u8], act: &Q8_0Activation, isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_Q4_0),
        "Q4_0 weight buffer length {} is not a multiple of {BYTES_Q4_0}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_Q4_0;
    ensure!(
        act.num_blocks() == n_blocks,
        "Q8_0Activation block count {} does not match {} Q4_0 weight blocks",
        act.num_blocks(),
        n_blocks
    );

    #[cfg(target_arch = "aarch64")]
    {
        if matches!(isa, CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q4_0_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q4_0_q8_0_neon(w_raw, act, n_blocks) });
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q4_0_q8_0_avx512(w_raw, act, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
        {
            // SAFETY: AVX2 verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q4_0_q8_0_avx2(w_raw, act, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_q4_0_q8_0_scalar(w_raw, act, n_blocks))
}

fn vec_dot_q4_0_q8_0_scalar(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q4_0..(b + 1) * BYTES_Q4_0];
        let x_q = &act.quants[b * QK_Q4_0..(b + 1) * QK_Q4_0];
        let d_w = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let d_x = act.scales[b];
        let mut isum = 0i32;
        for j in 0..16 {
            let byte = blk[2 + j];
            let lo = (byte & 0x0f) as i32 - 8;
            let hi = (byte >> 4) as i32 - 8;
            isum += lo * i32::from(x_q[j]) + hi * i32::from(x_q[j + 16]);
        }
        total += (d_w * d_x) * (isum as f32);
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_q4_0_q8_0_neon_dotprod(
    w_raw: &[u8],
    act: &Q8_0Activation,
    n_blocks: usize,
) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = act.quants.as_ptr();
    let mask = vdupq_n_u8(0x0f);
    let eight = vdupq_n_s8(8);
    let zero = vdupq_n_s32(0);
    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let d_x = *act.scales.get_unchecked(b);
        let raw = vld1q_u8(w_ptr.add(2));
        let lo = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask)), eight);
        let hi = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight);
        let x0 = vld1q_s8(x_ptr);
        let x1 = vld1q_s8(x_ptr.add(16));
        let acc = neon_sdot_s32(neon_sdot_s32(zero, lo, x0), hi, x1);
        let isum = vaddvq_s32(acc);
        total += (d_w * d_x) * (isum as f32);
        w_ptr = w_ptr.add(BYTES_Q4_0);
        x_ptr = x_ptr.add(QK_Q4_0);
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_q4_0_q8_0_neon(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = act.quants.as_ptr();
    let mask = vdupq_n_u8(0x0f);
    let eight = vdupq_n_s8(8);
    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let d_x = *act.scales.get_unchecked(b);
        let raw = vld1q_u8(w_ptr.add(2));
        let lo = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask)), eight);
        let hi = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight);
        let x0 = vld1q_s8(x_ptr);
        let x1 = vld1q_s8(x_ptr.add(16));
        let isum = neon_dot32_s8_vmull(lo, hi, x0, x1);
        total += (d_w * d_x) * (isum as f32);
        w_ptr = w_ptr.add(BYTES_Q4_0);
        x_ptr = x_ptr.add(QK_Q4_0);
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_q4_0_q8_0_avx512(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = act.quants.as_ptr();
    let mask0f_512 = _mm512_set1_epi8(0x0f);
    let zero512 = _mm512_setzero_si512();
    let lane_idx = _mm512_setr_epi32(0, 4, 8, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
    let mut b = 0usize;

    // 4 blocks (128 weights) per iteration in ZMM: both low and high nibbles
    // accumulate into a single ZMM `p32` via two `vpdpbusd` instructions, then
    // one `avx512_hsum_i32_4x4` extracts all 4 block sums at once.
    while b + 3 < n_blocks {
        if b + 8 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_ptr.add(8 * BYTES_Q4_0) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(x_ptr.add(8 * QK_Q4_0));
        }
        let w0_ptr = w_ptr;
        let w1_ptr = w_ptr.add(BYTES_Q4_0);
        let w2_ptr = w_ptr.add(2 * BYTES_Q4_0);
        let w3_ptr = w_ptr.add(3 * BYTES_Q4_0);

        let r01 = _mm256_set_m128i(
            _mm_loadu_si128(w1_ptr.add(2) as *const __m128i),
            _mm_loadu_si128(w0_ptr.add(2) as *const __m128i),
        );
        let r23 = _mm256_set_m128i(
            _mm_loadu_si128(w3_ptr.add(2) as *const __m128i),
            _mm_loadu_si128(w2_ptr.add(2) as *const __m128i),
        );
        let raw64 = _mm512_inserti64x4::<1>(_mm512_castsi256_si512(r01), r23);
        let lo = _mm512_and_si512(raw64, mask0f_512);
        let hi = _mm512_and_si512(_mm512_srli_epi16::<4>(raw64), mask0f_512);

        let x01 = _mm512_loadu_si512(x_ptr as *const __m512i);
        let x23 = _mm512_loadu_si512(x_ptr.add(64) as *const __m512i);
        let vx_lo = _mm512_shuffle_i32x4::<0x88>(x01, x23);
        let vx_hi = _mm512_shuffle_i32x4::<0xDD>(x01, x23);

        let p32 = _mm512_dpbusd_epi32(_mm512_dpbusd_epi32(zero512, lo, vx_lo), hi, vx_hi);
        let raw4 = avx512_hsum_i32_4x4(p32, lane_idx);
        let bs4 = _mm_loadu_si128(act.bsums.as_ptr().add(b) as *const __m128i);
        let isums4 = _mm_sub_epi32(raw4, _mm_slli_epi32::<3>(bs4));

        let dw4 = f16x4_to_f32x4_avx512(
            u16::from_le_bytes([*w0_ptr, *w0_ptr.add(1)]),
            u16::from_le_bytes([*w1_ptr, *w1_ptr.add(1)]),
            u16::from_le_bytes([*w2_ptr, *w2_ptr.add(1)]),
            u16::from_le_bytes([*w3_ptr, *w3_ptr.add(1)]),
        );
        let dx4 = _mm_loadu_ps(act.scales.as_ptr().add(b));
        let terms = _mm_mul_ps(_mm_mul_ps(dw4, dx4), _mm_cvtepi32_ps(isums4));
        let mut t = [0.0f32; 4];
        _mm_storeu_ps(t.as_mut_ptr(), terms);
        total += t[0];
        total += t[1];
        total += t[2];
        total += t[3];

        w_ptr = w_ptr.add(4 * BYTES_Q4_0);
        x_ptr = x_ptr.add(4 * QK_Q4_0);
        b += 4;
    }
    let mask0f_256 = _mm256_set1_epi8(0x0f);
    let zero256 = _mm256_setzero_si256();
    while b < n_blocks {
        let d_w = f16_to_f32_avx512(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let d_x = *act.scales.get_unchecked(b);
        let raw128 = _mm_loadu_si128(w_ptr.add(2) as *const __m128i);
        let w_u8 = _mm256_and_si256(
            _mm256_set_m128i(_mm_srli_epi16::<4>(raw128), raw128),
            mask0f_256,
        );
        let vx = _mm256_loadu_si256(x_ptr as *const __m256i);
        let p32 = _mm256_dpbusd_epi32(zero256, w_u8, vx);
        let isum = avx2_hsum_i32(p32) - 8 * *act.bsums.get_unchecked(b);
        total += (d_w * d_x) * (isum as f32);
        w_ptr = w_ptr.add(BYTES_Q4_0);
        x_ptr = x_ptr.add(QK_Q4_0);
        b += 1;
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_q4_0_q8_0_avx2(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = act.quants.as_ptr();
    let mask128 = _mm_set1_epi8(0x0f);
    let ones = _mm256_set1_epi16(1);
    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let d_x = *act.scales.get_unchecked(b);
        let raw128 = _mm_loadu_si128(w_ptr.add(2) as *const __m128i);
        let lo128 = _mm_and_si128(raw128, mask128);
        let hi128 = _mm_and_si128(_mm_srli_epi16::<4>(raw128), mask128);
        let w_u8 = _mm256_set_m128i(hi128, lo128);
        let vx = _mm256_loadu_si256(x_ptr as *const __m256i);
        // Unsigned nibble in 0..=15 times signed i8 in -127..=127: max pair sum 3810 << 32767.
        let p16 = _mm256_maddubs_epi16(w_u8, vx);
        let p32 = _mm256_madd_epi16(p16, ones);
        let isum = avx2_hsum_i32(p32) - 8 * *act.bsums.get_unchecked(b);
        total += (d_w * d_x) * (isum as f32);
        w_ptr = w_ptr.add(BYTES_Q4_0);
        x_ptr = x_ptr.add(QK_Q4_0);
    }
    total
}

/// Fast fused dot product between a packed PrismML `PTQ1_0` ternary weight row
/// (`28 B / 128` staged digit-major layout) and an `f32` activation vector.
///
/// Eliminates temporary `[f32; 128]` buffers and 128 per-element scale
/// multiplications by unpacking trits directly in SIMD registers (NEON / AVX2)
/// with an L1-resident 5-trit LUT for scalar/tail elements, multiplying by the
/// block scale `d` once per 128 weights.
pub fn vec_dot_ptq1_0_f32_fast(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_PTQ1_0),
        "PTQ1_0 weight buffer length {} is not a multiple of {BYTES_PTQ1_0}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_PTQ1_0;
    ensure!(
        x.len() == n_blocks * QK_PTQ1_0,
        "activation length {} does not match {} PTQ1_0 blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_PTQ1_0
    );

    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_ptq1_0_f32_fast_neon(w_raw, x, n_blocks) });
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_ptq1_0_f32_avx512(w_raw, x, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 + FMA verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_ptq1_0_f32_fast_avx2(w_raw, x, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_ptq1_0_f32_fast_scalar(w_raw, x, n_blocks))
}

fn vec_dot_ptq1_0_f32_fast_scalar(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_PTQ1_0..(b + 1) * BYTES_PTQ1_0];
        let act = &x[b * QK_PTQ1_0..(b + 1) * QK_PTQ1_0];
        let d = f16_to_f32(u16::from_le_bytes([blk[26], blk[27]]));

        let mut bsum = 0.0f32;
        // Stage 1: qs[0..16] -> elements 0..80 (stride 16, 5 trits per byte)
        for i in 0..16 {
            let trits = PTQ1_0_TRIT_LUT[usize::from(blk[i])];
            bsum += f32::from(trits[0]) * act[i]
                + f32::from(trits[1]) * act[16 + i]
                + f32::from(trits[2]) * act[32 + i]
                + f32::from(trits[3]) * act[48 + i]
                + f32::from(trits[4]) * act[64 + i];
        }
        // Stage 2: qs[16..24] -> elements 80..120 (stride 8, 5 trits per byte)
        for i in 0..8 {
            let trits = PTQ1_0_TRIT_LUT[usize::from(blk[16 + i])];
            bsum += f32::from(trits[0]) * act[80 + i]
                + f32::from(trits[1]) * act[88 + i]
                + f32::from(trits[2]) * act[96 + i]
                + f32::from(trits[3]) * act[104 + i]
                + f32::from(trits[4]) * act[112 + i];
        }
        // Stage 3: qh[0..2] -> elements 120..128 (stride 2, 4 trits per byte)
        for i in 0..2 {
            let trits = PTQ1_0_TRIT_LUT[usize::from(blk[24 + i])];
            bsum += f32::from(trits[0]) * act[120 + i]
                + f32::from(trits[1]) * act[122 + i]
                + f32::from(trits[2]) * act[124 + i]
                + f32::from(trits[3]) * act[126 + i];
        }
        total += bsum * d;
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn ptq1_0_block_neon(
    w_ptr: *const u8,
    x_ptr: *const f32,
    mask_ff: std::arch::aarch64::uint16x8_t,
    one_s32: std::arch::aarch64::int32x4_t,
) -> f32 {
    use std::arch::aarch64::*;
    let d = f16_to_f32(u16::from_le_bytes([*w_ptr.add(26), *w_ptr.add(27)]));
    let mut acc0 = vdupq_n_f32(0.0);
    let mut acc1 = vdupq_n_f32(0.0);
    let mut acc2 = vdupq_n_f32(0.0);
    let mut acc3 = vdupq_n_f32(0.0);

    // Stage 1: unpack all 16 bytes in parallel across 5 trit planes (80 weights).
    let v16 = vld1q_u8(w_ptr);
    let mut lo = vmovl_u8(vget_low_u8(v16));
    let mut hi = vmovl_u8(vget_high_u8(v16));
    for m in 0..5 {
        let p_lo = vaddq_u16(lo, vaddq_u16(lo, lo));
        let p_hi = vaddq_u16(hi, vaddq_u16(hi, hi));
        let t_lo = vshrq_n_u16::<8>(p_lo);
        let t_hi = vshrq_n_u16::<8>(p_hi);

        let f0 = vcvtq_f32_s32(vsubq_s32(
            vreinterpretq_s32_u32(vmovl_u16(vget_low_u16(t_lo))),
            one_s32,
        ));
        let f1 = vcvtq_f32_s32(vsubq_s32(
            vreinterpretq_s32_u32(vmovl_u16(vget_high_u16(t_lo))),
            one_s32,
        ));
        let f2 = vcvtq_f32_s32(vsubq_s32(
            vreinterpretq_s32_u32(vmovl_u16(vget_low_u16(t_hi))),
            one_s32,
        ));
        let f3 = vcvtq_f32_s32(vsubq_s32(
            vreinterpretq_s32_u32(vmovl_u16(vget_high_u16(t_hi))),
            one_s32,
        ));

        let xp = x_ptr.add(m * 16);
        acc0 = vfmaq_f32(acc0, f0, vld1q_f32(xp));
        acc1 = vfmaq_f32(acc1, f1, vld1q_f32(xp.add(4)));
        acc2 = vfmaq_f32(acc2, f2, vld1q_f32(xp.add(8)));
        acc3 = vfmaq_f32(acc3, f3, vld1q_f32(xp.add(12)));

        lo = vandq_u16(p_lo, mask_ff);
        hi = vandq_u16(p_hi, mask_ff);
    }

    // Stage 2: unpack 8 bytes in parallel across 5 trit planes (40 weights).
    let mut s2 = vmovl_u8(vld1_u8(w_ptr.add(16)));
    for m in 0..5 {
        let p = vaddq_u16(s2, vaddq_u16(s2, s2));
        let t = vshrq_n_u16::<8>(p);
        let f0 = vcvtq_f32_s32(vsubq_s32(
            vreinterpretq_s32_u32(vmovl_u16(vget_low_u16(t))),
            one_s32,
        ));
        let f1 = vcvtq_f32_s32(vsubq_s32(
            vreinterpretq_s32_u32(vmovl_u16(vget_high_u16(t))),
            one_s32,
        ));
        let xp = x_ptr.add(80 + m * 8);
        acc0 = vfmaq_f32(acc0, f0, vld1q_f32(xp));
        acc1 = vfmaq_f32(acc1, f1, vld1q_f32(xp.add(4)));
        s2 = vandq_u16(p, mask_ff);
    }

    // Stage 3: 8 tail weights via LUT.
    let t0 = PTQ1_0_TRIT_LUT[usize::from(*w_ptr.add(24))];
    let t1 = PTQ1_0_TRIT_LUT[usize::from(*w_ptr.add(25))];
    let tail = f32::from(t0[0]) * *x_ptr.add(120)
        + f32::from(t1[0]) * *x_ptr.add(121)
        + f32::from(t0[1]) * *x_ptr.add(122)
        + f32::from(t1[1]) * *x_ptr.add(123)
        + f32::from(t0[2]) * *x_ptr.add(124)
        + f32::from(t1[2]) * *x_ptr.add(125)
        + f32::from(t0[3]) * *x_ptr.add(126)
        + f32::from(t1[3]) * *x_ptr.add(127);

    let sum_vec = vaddq_f32(vaddq_f32(acc0, acc1), vaddq_f32(acc2, acc3));
    (vaddvq_f32(sum_vec) + tail) * d
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_ptq1_0_f32_fast_neon(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = x.as_ptr();
    let mask_ff = vdupq_n_u16(0x00ff);
    let one_s32 = vdupq_n_s32(1);

    for _ in 0..n_blocks {
        total += ptq1_0_block_neon(w_ptr, x_ptr, mask_ff, one_s32);
        w_ptr = w_ptr.add(BYTES_PTQ1_0);
        x_ptr = x_ptr.add(QK_PTQ1_0);
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn ptq1_0_block_avx2(
    w_ptr: *const u8,
    x_ptr: *const f32,
    mask_ff: std::arch::x86_64::__m256i,
    mask_ff_128: std::arch::x86_64::__m128i,
    one_i32: std::arch::x86_64::__m256i,
) -> f32 {
    use std::arch::x86_64::*;
    let d = f16_to_f32(u16::from_le_bytes([*w_ptr.add(26), *w_ptr.add(27)]));
    let mut acc0 = _mm256_setzero_ps();
    let mut acc1 = _mm256_setzero_ps();

    // Stage 1: 16 bytes -> 5 planes of 16 trits (80 weights).
    let mut v16 = _mm256_cvtepu8_epi16(_mm_loadu_si128(w_ptr as *const __m128i));
    for m in 0..5 {
        let prod = _mm256_add_epi16(v16, _mm256_add_epi16(v16, v16));
        let trit16 = _mm256_srli_epi16::<8>(prod);
        let t_lo = _mm256_sub_epi32(
            _mm256_cvtepu16_epi32(_mm256_castsi256_si128(trit16)),
            one_i32,
        );
        let t_hi = _mm256_sub_epi32(
            _mm256_cvtepu16_epi32(_mm256_extracti128_si256::<1>(trit16)),
            one_i32,
        );
        let xp = x_ptr.add(m * 16);
        acc0 = _mm256_fmadd_ps(_mm256_cvtepi32_ps(t_lo), _mm256_loadu_ps(xp), acc0);
        acc1 = _mm256_fmadd_ps(_mm256_cvtepi32_ps(t_hi), _mm256_loadu_ps(xp.add(8)), acc1);
        v16 = _mm256_and_si256(prod, mask_ff);
    }

    // Stage 2: 8 bytes -> 5 planes of 8 trits (40 weights).
    let mut v8 = _mm_cvtepu8_epi16(_mm_loadl_epi64(w_ptr.add(16) as *const __m128i));
    for m in 0..5 {
        let prod = _mm_add_epi16(v8, _mm_add_epi16(v8, v8));
        let trit16 = _mm_srli_epi16::<8>(prod);
        let t = _mm256_sub_epi32(_mm256_cvtepu16_epi32(trit16), one_i32);
        acc0 = _mm256_fmadd_ps(
            _mm256_cvtepi32_ps(t),
            _mm256_loadu_ps(x_ptr.add(80 + m * 8)),
            acc0,
        );
        v8 = _mm_and_si128(prod, mask_ff_128);
    }

    // Stage 3: 8 tail weights via LUT.
    let t0 = PTQ1_0_TRIT_LUT[usize::from(*w_ptr.add(24))];
    let t1 = PTQ1_0_TRIT_LUT[usize::from(*w_ptr.add(25))];
    let tail = f32::from(t0[0]) * *x_ptr.add(120)
        + f32::from(t1[0]) * *x_ptr.add(121)
        + f32::from(t0[1]) * *x_ptr.add(122)
        + f32::from(t1[1]) * *x_ptr.add(123)
        + f32::from(t0[2]) * *x_ptr.add(124)
        + f32::from(t1[2]) * *x_ptr.add(125)
        + f32::from(t0[3]) * *x_ptr.add(126)
        + f32::from(t1[3]) * *x_ptr.add(127);

    let sum_vec = _mm256_add_ps(acc0, acc1);
    let mut lanes = [0.0f32; 8];
    _mm256_storeu_ps(lanes.as_mut_ptr(), sum_vec);
    let bsum: f32 = lanes.iter().sum::<f32>() + tail;
    bsum * d
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn vec_dot_ptq1_0_f32_fast_avx2(w_raw: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = x.as_ptr();
    let mask_ff = _mm256_set1_epi16(0x00ff);
    let mask_ff_128 = _mm_set1_epi16(0x00ff);
    let one_i32 = _mm256_set1_epi32(1);

    for _ in 0..n_blocks {
        total += ptq1_0_block_avx2(w_ptr, x_ptr, mask_ff, mask_ff_128, one_i32);
        w_ptr = w_ptr.add(BYTES_PTQ1_0);
        x_ptr = x_ptr.add(QK_PTQ1_0);
    }
    total
}

// ============================================================================
// 2. Exact K-Quant Dequantization & Dot Products (Q4_K, Q5_K, Q6_K, Q3_K, Q2_K)
// ============================================================================

/// Exact 6-bit scale and min unpacker for `Q4_K` and `Q5_K` (`get_scale_min_k4`
/// in `ggml-quants.c`).
#[inline]
fn get_scale_min_k4(j: usize, q: &[u8]) -> (u8, u8) {
    if j < 4 {
        (q[j] & 63, q[j + 4] & 63)
    } else {
        (
            (q[j + 4] & 0x0f) | ((q[j - 4] >> 6) << 4),
            (q[j + 4] >> 4) | ((q[j] >> 6) << 4),
        )
    }
}

// ----------------------------------------------------------------------------
// Q4_K (ID 12, 144 bytes / 256 elements)
// ----------------------------------------------------------------------------

/// Dequantize a single 144-byte `Q4_K` block (`ggml_type = 12`) into 256 `f32`
/// weights matching `llama.cpp` `dequantize_row_q4_K` bit-for-bit.
pub fn dequantize_q4_k_block(block: &[u8; BYTES_Q4_K], out: &mut [f32; QK_Q4_K]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    let dmin = f16_to_f32(u16::from_le_bytes([block[2], block[3]]));
    let scales = &block[4..16];
    let qs = &block[16..144];

    for chunk in 0..4 {
        let is = chunk * 2;
        let (sc1, m1) = get_scale_min_k4(is, scales);
        let d1 = d * f32::from(sc1);
        let min1 = dmin * f32::from(m1);

        let (sc2, m2) = get_scale_min_k4(is + 1, scales);
        let d2 = d * f32::from(sc2);
        let min2 = dmin * f32::from(m2);

        let q = &qs[chunk * 32..chunk * 32 + 32];
        let y_off = chunk * 64;
        for l in 0..32 {
            out[y_off + l] = d1 * f32::from(q[l] & 0x0f) - min1;
        }
        for l in 0..32 {
            out[y_off + 32 + l] = d2 * f32::from(q[l] >> 4) - min2;
        }
    }
}

/// Dot product between a packed `Q4_K` weight row and an `f32` activation vector.
pub fn vec_dot_q4_k_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_Q4_K),
        "Q4_K weight buffer length {} is not a multiple of {BYTES_Q4_K}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_Q4_K;
    ensure!(
        x.len() == n_blocks * QK_Q4_K,
        "activation length {} does not match {} Q4_K blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_Q4_K
    );
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_Q4_K];
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_Q4_K] = w_raw[b * BYTES_Q4_K..(b + 1) * BYTES_Q4_K]
            .try_into()
            .expect("exact Q4_K block");
        dequantize_q4_k_block(blk, &mut deq);
        total += dot_f32_slice(&deq, &x[b * QK_Q4_K..(b + 1) * QK_Q4_K], isa);
    }
    Ok(total)
}

/// Fast integer dot product between a packed `Q4_K` weight row and a
/// pre-quantized [`Q8_0Activation`].
pub fn vec_dot_q4_k_q8_0(w_raw: &[u8], act: &Q8_0Activation, isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_Q4_K),
        "Q4_K weight buffer length {} is not a multiple of {BYTES_Q4_K}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_Q4_K;
    ensure!(
        act.len() == n_blocks * QK_Q4_K,
        "Q8_0Activation length {} does not match {} Q4_K blocks ({})",
        act.len(),
        n_blocks,
        n_blocks * QK_Q4_K
    );

    #[cfg(target_arch = "aarch64")]
    {
        if matches!(isa, CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q4_k_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q4_k_q8_0_neon(w_raw, act, n_blocks) });
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q4_k_q8_0_avx512(w_raw, act, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
        {
            // SAFETY: AVX2 verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q4_k_q8_0_avx2(w_raw, act, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_q4_k_q8_0_scalar(w_raw, act, n_blocks))
}

fn vec_dot_q4_k_q8_0_scalar(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q4_K..(b + 1) * BYTES_Q4_K];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let qs = &blk[16..144];

        for chunk in 0..4 {
            let is = chunk * 2;
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);
            let q = &qs[chunk * 32..chunk * 32 + 32];

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let x0 = &act.quants[ab0 * 32..ab0 * 32 + 32];
            let x1 = &act.quants[ab1 * 32..ab1 * 32 + 32];

            let mut dot0 = 0i32;
            let mut dot1 = 0i32;
            for l in 0..32 {
                dot0 += i32::from(q[l] & 0x0f) * i32::from(x0[l]);
                dot1 += i32::from(q[l] >> 4) * i32::from(x1[l]);
            }
            total += act.scales[ab0]
                * (d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (act.bsums[ab0] as f32));
            total += act.scales[ab1]
                * (d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (act.bsums[ab1] as f32));
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_q4_k_q8_0_neon_dotprod(
    w_raw: &[u8],
    act: &Q8_0Activation,
    n_blocks: usize,
) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mask = vdupq_n_u8(0x0f);
    let zero = vdupq_n_s32(0);
    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q4_K..(b + 1) * BYTES_Q4_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let qs_ptr = blk.as_ptr().add(16);

        for chunk in 0..4 {
            let is = chunk * 2;
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_ptr = qs_ptr.add(chunk * 32);
            let raw0 = vld1q_u8(q_ptr);
            let raw1 = vld1q_u8(q_ptr.add(16));

            let lo0 = vreinterpretq_s8_u8(vandq_u8(raw0, mask));
            let lo1 = vreinterpretq_s8_u8(vandq_u8(raw1, mask));
            let hi0 = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0));
            let hi1 = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1));

            let x0_ptr = act.quants.as_ptr().add(ab0 * 32);
            let x1_ptr = act.quants.as_ptr().add(ab1 * 32);

            let acc0 = neon_sdot_s32(
                neon_sdot_s32(zero, lo0, vld1q_s8(x0_ptr)),
                lo1,
                vld1q_s8(x0_ptr.add(16)),
            );
            let acc1 = neon_sdot_s32(
                neon_sdot_s32(zero, hi0, vld1q_s8(x1_ptr)),
                hi1,
                vld1q_s8(x1_ptr.add(16)),
            );
            let dot0 = vaddvq_s32(acc0);
            let dot1 = vaddvq_s32(acc1);

            total += *act.scales.get_unchecked(ab0)
                * (d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (*act.bsums.get_unchecked(ab0) as f32));
            total += *act.scales.get_unchecked(ab1)
                * (d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (*act.bsums.get_unchecked(ab1) as f32));
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_q4_k_q8_0_neon(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mask = vdupq_n_u8(0x0f);
    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q4_K..(b + 1) * BYTES_Q4_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let qs_ptr = blk.as_ptr().add(16);

        for chunk in 0..4 {
            let is = chunk * 2;
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_ptr = qs_ptr.add(chunk * 32);
            let raw0 = vld1q_u8(q_ptr);
            let raw1 = vld1q_u8(q_ptr.add(16));

            let lo0 = vreinterpretq_s8_u8(vandq_u8(raw0, mask));
            let lo1 = vreinterpretq_s8_u8(vandq_u8(raw1, mask));
            let hi0 = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0));
            let hi1 = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1));

            let x0_ptr = act.quants.as_ptr().add(ab0 * 32);
            let x1_ptr = act.quants.as_ptr().add(ab1 * 32);

            let dot0 = neon_dot32_s8_vmull(lo0, lo1, vld1q_s8(x0_ptr), vld1q_s8(x0_ptr.add(16)));
            let dot1 = neon_dot32_s8_vmull(hi0, hi1, vld1q_s8(x1_ptr), vld1q_s8(x1_ptr.add(16)));

            total += *act.scales.get_unchecked(ab0)
                * (d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (*act.bsums.get_unchecked(ab0) as f32));
            total += *act.scales.get_unchecked(ab1)
                * (d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (*act.bsums.get_unchecked(ab1) as f32));
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_q4_k_q8_0_avx512(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mask0f_512 = _mm512_set1_epi8(0x0f);
    let zero512 = _mm512_setzero_si512();

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_raw.as_ptr().add((b + 2) * BYTES_Q4_K) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(act.quants.as_ptr().add((b + 2) * QK_Q4_K));
        }
        let blk = w_raw.get_unchecked(b * BYTES_Q4_K..(b + 1) * BYTES_Q4_K);
        let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32_avx512(u16::from_le_bytes([blk[2], blk[3]]));
        let (sc, mins) = unpack_k4_scales_mins(&blk[4..16]);
        let qs_ptr = blk.as_ptr().add(16);
        let x_ptr = act.quants.as_ptr().add(b * QK_Q4_K);

        // Two 512-bit loads of qs[0..128] (zero vinserti64x4): low/high nibbles
        // directly pair subblocks (0,2), (1,3), (4,6), (5,7).
        let raw01 = _mm512_loadu_si512(qs_ptr as *const __m512i);
        let raw23 = _mm512_loadu_si512(qs_ptr.add(64) as *const __m512i);
        let lo02 = _mm512_and_si512(raw01, mask0f_512);
        let hi13 = _mm512_and_si512(_mm512_srli_epi16::<4>(raw01), mask0f_512);
        let lo46 = _mm512_and_si512(raw23, mask0f_512);
        let hi57 = _mm512_and_si512(_mm512_srli_epi16::<4>(raw23), mask0f_512);

        let x01 = _mm512_loadu_si512(x_ptr as *const __m512i);
        let x23 = _mm512_loadu_si512(x_ptr.add(64) as *const __m512i);
        let x45 = _mm512_loadu_si512(x_ptr.add(128) as *const __m512i);
        let x67 = _mm512_loadu_si512(x_ptr.add(192) as *const __m512i);

        let p02 = _mm512_dpbusd_epi32(zero512, lo02, _mm512_shuffle_i32x4::<0x44>(x01, x23));
        let p13 = _mm512_dpbusd_epi32(zero512, hi13, _mm512_shuffle_i32x4::<0xEE>(x01, x23));
        let p46 = _mm512_dpbusd_epi32(zero512, lo46, _mm512_shuffle_i32x4::<0x44>(x45, x67));
        let p57 = _mm512_dpbusd_epi32(zero512, hi57, _mm512_shuffle_i32x4::<0xEE>(x45, x67));

        let dots03 = avx512_hsum_i32_2zmm_interleaved(p02, p13);
        let dots47 = avx512_hsum_i32_2zmm_interleaved(p46, p57);
        total = k4_accum_8_exact_avx512(
            total,
            d,
            dmin,
            &sc,
            &mins,
            dots03,
            dots47,
            act.scales.as_ptr().add(b * 8),
            act.bsums.as_ptr().add(b * 8),
        );
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_q4_k_q8_0_avx2(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mask0f = _mm256_set1_epi8(0x0f);
    let ones = _mm256_set1_epi16(1);
    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q4_K..(b + 1) * BYTES_Q4_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let qs_ptr = blk.as_ptr().add(16);

        for chunk in 0..4 {
            let is = chunk * 2;
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let raw = _mm256_loadu_si256(qs_ptr.add(chunk * 32) as *const __m256i);
            let lo = _mm256_and_si256(raw, mask0f);
            let hi = _mm256_and_si256(_mm256_srli_epi16::<4>(raw), mask0f);

            let vx0 = _mm256_loadu_si256(act.quants.as_ptr().add(ab0 * 32) as *const __m256i);
            let vx1 = _mm256_loadu_si256(act.quants.as_ptr().add(ab1 * 32) as *const __m256i);

            let dot0 = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(lo, vx0), ones));
            let dot1 = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(hi, vx1), ones));

            total += *act.scales.get_unchecked(ab0)
                * (d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (*act.bsums.get_unchecked(ab0) as f32));
            total += *act.scales.get_unchecked(ab1)
                * (d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (*act.bsums.get_unchecked(ab1) as f32));
        }
    }
    total
}

// ----------------------------------------------------------------------------
// Q5_K (ID 13, 176 bytes / 256 elements)
// ----------------------------------------------------------------------------

/// Dequantize a single 176-byte `Q5_K` block (`ggml_type = 13`) into 256 `f32`
/// weights matching `llama.cpp` `dequantize_row_q5_K` bit-for-bit.
pub fn dequantize_q5_k_block(block: &[u8; BYTES_Q5_K], out: &mut [f32; QK_Q5_K]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    let dmin = f16_to_f32(u16::from_le_bytes([block[2], block[3]]));
    let scales = &block[4..16];
    let qh = &block[16..48];
    let qs = &block[48..176];

    for chunk in 0..4 {
        let is = chunk * 2;
        let u1 = 1u8 << (2 * chunk);
        let u2 = 1u8 << (2 * chunk + 1);

        let (sc1, m1) = get_scale_min_k4(is, scales);
        let d1 = d * f32::from(sc1);
        let min1 = dmin * f32::from(m1);

        let (sc2, m2) = get_scale_min_k4(is + 1, scales);
        let d2 = d * f32::from(sc2);
        let min2 = dmin * f32::from(m2);

        let q = &qs[chunk * 32..chunk * 32 + 32];
        let y_off = chunk * 64;
        for l in 0..32 {
            let hi_bit = if (qh[l] & u1) != 0 { 16u8 } else { 0u8 };
            out[y_off + l] = d1 * f32::from((q[l] & 0x0f) + hi_bit) - min1;
        }
        for l in 0..32 {
            let hi_bit = if (qh[l] & u2) != 0 { 16u8 } else { 0u8 };
            out[y_off + 32 + l] = d2 * f32::from((q[l] >> 4) + hi_bit) - min2;
        }
    }
}

/// Dot product between a packed `Q5_K` weight row and an `f32` activation vector.
pub fn vec_dot_q5_k_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_Q5_K),
        "Q5_K weight buffer length {} is not a multiple of {BYTES_Q5_K}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_Q5_K;
    ensure!(
        x.len() == n_blocks * QK_Q5_K,
        "activation length {} does not match {} Q5_K blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_Q5_K
    );
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_Q5_K];
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_Q5_K] = w_raw[b * BYTES_Q5_K..(b + 1) * BYTES_Q5_K]
            .try_into()
            .expect("exact Q5_K block");
        dequantize_q5_k_block(blk, &mut deq);
        total += dot_f32_slice(&deq, &x[b * QK_Q5_K..(b + 1) * QK_Q5_K], isa);
    }
    Ok(total)
}

/// Fast integer dot product between a packed `Q5_K` weight row and a
/// pre-quantized [`Q8_0Activation`].
pub fn vec_dot_q5_k_q8_0(w_raw: &[u8], act: &Q8_0Activation, isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_Q5_K),
        "Q5_K weight buffer length {} is not a multiple of {BYTES_Q5_K}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_Q5_K;
    ensure!(
        act.len() == n_blocks * QK_Q5_K,
        "Q8_0Activation length {} does not match {} Q5_K blocks ({})",
        act.len(),
        n_blocks,
        n_blocks * QK_Q5_K
    );

    #[cfg(target_arch = "aarch64")]
    {
        if matches!(isa, CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q5_k_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q5_k_q8_0_neon(w_raw, act, n_blocks) });
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q5_k_q8_0_avx512(w_raw, act, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
        {
            // SAFETY: AVX2 verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q5_k_q8_0_avx2(w_raw, act, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_q5_k_q8_0_scalar(w_raw, act, n_blocks))
}

fn vec_dot_q5_k_q8_0_scalar(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q5_K..(b + 1) * BYTES_Q5_K];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let qh = &blk[16..48];
        let qs = &blk[48..176];

        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = 1u8 << (2 * chunk);
            let u2 = 1u8 << (2 * chunk + 1);
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);
            let q = &qs[chunk * 32..chunk * 32 + 32];

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let x0 = &act.quants[ab0 * 32..ab0 * 32 + 32];
            let x1 = &act.quants[ab1 * 32..ab1 * 32 + 32];

            let mut dot0 = 0i32;
            let mut dot1 = 0i32;
            for l in 0..32 {
                let q0 = (q[l] & 0x0f) + if (qh[l] & u1) != 0 { 16 } else { 0 };
                let q1 = (q[l] >> 4) + if (qh[l] & u2) != 0 { 16 } else { 0 };
                dot0 += i32::from(q0) * i32::from(x0[l]);
                dot1 += i32::from(q1) * i32::from(x1[l]);
            }
            total += act.scales[ab0]
                * (d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (act.bsums[ab0] as f32));
            total += act.scales[ab1]
                * (d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (act.bsums[ab1] as f32));
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_q5_k_q8_0_neon_dotprod(
    w_raw: &[u8],
    act: &Q8_0Activation,
    n_blocks: usize,
) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mask0f = vdupq_n_u8(0x0f);
    let bit16 = vdupq_n_u8(16);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q5_K..(b + 1) * BYTES_Q5_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let qh0 = vld1q_u8(blk.as_ptr().add(16));
        let qh1 = vld1q_u8(blk.as_ptr().add(32));
        let qs_ptr = blk.as_ptr().add(48);

        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = vdupq_n_u8(1u8 << (2 * chunk));
            let u2 = vdupq_n_u8(1u8 << (2 * chunk + 1));
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_ptr = qs_ptr.add(chunk * 32);
            let raw0 = vld1q_u8(q_ptr);
            let raw1 = vld1q_u8(q_ptr.add(16));

            let lo0 = vreinterpretq_s8_u8(vorrq_u8(
                vandq_u8(raw0, mask0f),
                vandq_u8(vtstq_u8(qh0, u1), bit16),
            ));
            let lo1 = vreinterpretq_s8_u8(vorrq_u8(
                vandq_u8(raw1, mask0f),
                vandq_u8(vtstq_u8(qh1, u1), bit16),
            ));
            let hi0 = vreinterpretq_s8_u8(vorrq_u8(
                vshrq_n_u8::<4>(raw0),
                vandq_u8(vtstq_u8(qh0, u2), bit16),
            ));
            let hi1 = vreinterpretq_s8_u8(vorrq_u8(
                vshrq_n_u8::<4>(raw1),
                vandq_u8(vtstq_u8(qh1, u2), bit16),
            ));

            let x0_ptr = act.quants.as_ptr().add(ab0 * 32);
            let x1_ptr = act.quants.as_ptr().add(ab1 * 32);

            let acc0 = neon_sdot_s32(
                neon_sdot_s32(zero, lo0, vld1q_s8(x0_ptr)),
                lo1,
                vld1q_s8(x0_ptr.add(16)),
            );
            let acc1 = neon_sdot_s32(
                neon_sdot_s32(zero, hi0, vld1q_s8(x1_ptr)),
                hi1,
                vld1q_s8(x1_ptr.add(16)),
            );
            let dot0 = vaddvq_s32(acc0);
            let dot1 = vaddvq_s32(acc1);

            total += *act.scales.get_unchecked(ab0)
                * (d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (*act.bsums.get_unchecked(ab0) as f32));
            total += *act.scales.get_unchecked(ab1)
                * (d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (*act.bsums.get_unchecked(ab1) as f32));
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_q5_k_q8_0_neon(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mask0f = vdupq_n_u8(0x0f);
    let bit16 = vdupq_n_u8(16);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q5_K..(b + 1) * BYTES_Q5_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let qh0 = vld1q_u8(blk.as_ptr().add(16));
        let qh1 = vld1q_u8(blk.as_ptr().add(32));
        let qs_ptr = blk.as_ptr().add(48);

        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = vdupq_n_u8(1u8 << (2 * chunk));
            let u2 = vdupq_n_u8(1u8 << (2 * chunk + 1));
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_ptr = qs_ptr.add(chunk * 32);
            let raw0 = vld1q_u8(q_ptr);
            let raw1 = vld1q_u8(q_ptr.add(16));

            let lo0 = vreinterpretq_s8_u8(vorrq_u8(
                vandq_u8(raw0, mask0f),
                vandq_u8(vtstq_u8(qh0, u1), bit16),
            ));
            let lo1 = vreinterpretq_s8_u8(vorrq_u8(
                vandq_u8(raw1, mask0f),
                vandq_u8(vtstq_u8(qh1, u1), bit16),
            ));
            let hi0 = vreinterpretq_s8_u8(vorrq_u8(
                vshrq_n_u8::<4>(raw0),
                vandq_u8(vtstq_u8(qh0, u2), bit16),
            ));
            let hi1 = vreinterpretq_s8_u8(vorrq_u8(
                vshrq_n_u8::<4>(raw1),
                vandq_u8(vtstq_u8(qh1, u2), bit16),
            ));

            let x0_ptr = act.quants.as_ptr().add(ab0 * 32);
            let x1_ptr = act.quants.as_ptr().add(ab1 * 32);

            let dot0 = neon_dot32_s8_vmull(lo0, lo1, vld1q_s8(x0_ptr), vld1q_s8(x0_ptr.add(16)));
            let dot1 = neon_dot32_s8_vmull(hi0, hi1, vld1q_s8(x1_ptr), vld1q_s8(x1_ptr.add(16)));

            total += *act.scales.get_unchecked(ab0)
                * (d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (*act.bsums.get_unchecked(ab0) as f32));
            total += *act.scales.get_unchecked(ab1)
                * (d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (*act.bsums.get_unchecked(ab1) as f32));
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_q5_k_q8_0_avx512(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mask0f_512 = _mm512_set1_epi8(0x0f);
    let bit16_512 = _mm512_set1_epi8(16);
    let zero512 = _mm512_setzero_si512();
    let hm02 = q5k_hbit_pair_mask_zmm(0, 2);
    let hm13 = q5k_hbit_pair_mask_zmm(1, 3);
    let hm46 = q5k_hbit_pair_mask_zmm(4, 6);
    let hm57 = q5k_hbit_pair_mask_zmm(5, 7);

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_raw.as_ptr().add((b + 2) * BYTES_Q5_K) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(act.quants.as_ptr().add((b + 2) * QK_Q5_K));
        }
        let blk = w_raw.get_unchecked(b * BYTES_Q5_K..(b + 1) * BYTES_Q5_K);
        let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32_avx512(u16::from_le_bytes([blk[2], blk[3]]));
        let (sc, mins) = unpack_k4_scales_mins(&blk[4..16]);
        let hbits512 =
            _mm512_broadcast_i64x4(_mm256_loadu_si256(blk.as_ptr().add(16) as *const __m256i));
        let qs_ptr = blk.as_ptr().add(48);
        let x_ptr = act.quants.as_ptr().add(b * QK_Q5_K);

        let raw01 = _mm512_loadu_si512(qs_ptr as *const __m512i);
        let raw23 = _mm512_loadu_si512(qs_ptr.add(64) as *const __m512i);
        let lo02 = _mm512_and_si512(raw01, mask0f_512);
        let hi13 = _mm512_and_si512(_mm512_srli_epi16::<4>(raw01), mask0f_512);
        let lo46 = _mm512_and_si512(raw23, mask0f_512);
        let hi57 = _mm512_and_si512(_mm512_srli_epi16::<4>(raw23), mask0f_512);

        let q02 =
            _mm512_mask_add_epi8(lo02, _mm512_test_epi8_mask(hbits512, hm02), lo02, bit16_512);
        let q13 =
            _mm512_mask_add_epi8(hi13, _mm512_test_epi8_mask(hbits512, hm13), hi13, bit16_512);
        let q46 =
            _mm512_mask_add_epi8(lo46, _mm512_test_epi8_mask(hbits512, hm46), lo46, bit16_512);
        let q57 =
            _mm512_mask_add_epi8(hi57, _mm512_test_epi8_mask(hbits512, hm57), hi57, bit16_512);

        let x01 = _mm512_loadu_si512(x_ptr as *const __m512i);
        let x23 = _mm512_loadu_si512(x_ptr.add(64) as *const __m512i);
        let x45 = _mm512_loadu_si512(x_ptr.add(128) as *const __m512i);
        let x67 = _mm512_loadu_si512(x_ptr.add(192) as *const __m512i);

        let p02 = _mm512_dpbusd_epi32(zero512, q02, _mm512_shuffle_i32x4::<0x44>(x01, x23));
        let p13 = _mm512_dpbusd_epi32(zero512, q13, _mm512_shuffle_i32x4::<0xEE>(x01, x23));
        let p46 = _mm512_dpbusd_epi32(zero512, q46, _mm512_shuffle_i32x4::<0x44>(x45, x67));
        let p57 = _mm512_dpbusd_epi32(zero512, q57, _mm512_shuffle_i32x4::<0xEE>(x45, x67));

        let dots03 = avx512_hsum_i32_2zmm_interleaved(p02, p13);
        let dots47 = avx512_hsum_i32_2zmm_interleaved(p46, p57);
        total = k4_accum_8_exact_avx512(
            total,
            d,
            dmin,
            &sc,
            &mins,
            dots03,
            dots47,
            act.scales.as_ptr().add(b * 8),
            act.bsums.as_ptr().add(b * 8),
        );
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_q5_k_q8_0_avx2(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mask0f = _mm256_set1_epi8(0x0f);
    let bit16 = _mm256_set1_epi8(16);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q5_K..(b + 1) * BYTES_Q5_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let vqh = _mm256_loadu_si256(blk.as_ptr().add(16) as *const __m256i);
        let qs_ptr = blk.as_ptr().add(48);

        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = _mm256_set1_epi8((1u8 << (2 * chunk)) as i8);
            let u2 = _mm256_set1_epi8((1u8 << (2 * chunk + 1)) as i8);
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let raw = _mm256_loadu_si256(qs_ptr.add(chunk * 32) as *const __m256i);

            let h1 = _mm256_and_si256(_mm256_cmpeq_epi8(_mm256_and_si256(vqh, u1), u1), bit16);
            let h2 = _mm256_and_si256(_mm256_cmpeq_epi8(_mm256_and_si256(vqh, u2), u2), bit16);

            let lo = _mm256_or_si256(_mm256_and_si256(raw, mask0f), h1);
            let hi = _mm256_or_si256(_mm256_and_si256(_mm256_srli_epi16::<4>(raw), mask0f), h2);

            let vx0 = _mm256_loadu_si256(act.quants.as_ptr().add(ab0 * 32) as *const __m256i);
            let vx1 = _mm256_loadu_si256(act.quants.as_ptr().add(ab1 * 32) as *const __m256i);

            // Unsigned 5-bit (0..=31) times signed i8 (-127..=127): max pair sum 7874 << 32767.
            let dot0 = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(lo, vx0), ones));
            let dot1 = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(hi, vx1), ones));

            total += *act.scales.get_unchecked(ab0)
                * (d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (*act.bsums.get_unchecked(ab0) as f32));
            total += *act.scales.get_unchecked(ab1)
                * (d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (*act.bsums.get_unchecked(ab1) as f32));
        }
    }
    total
}

// ----------------------------------------------------------------------------
// Q6_K (ID 14, 210 bytes / 256 elements)
// ----------------------------------------------------------------------------

/// Dequantize a single 210-byte `Q6_K` block (`ggml_type = 14`) into 256 `f32`
/// weights matching `llama.cpp` `dequantize_row_q6_K` bit-for-bit.
pub fn dequantize_q6_k_block(block: &[u8; BYTES_Q6_K], out: &mut [f32; QK_Q6_K]) {
    let ql_all = &block[0..128];
    let qh_all = &block[128..192];
    let sc_all = &block[192..208];
    let d = f16_to_f32(u16::from_le_bytes([block[208], block[209]]));

    for half in 0..2 {
        let y_off = half * 128;
        let ql = &ql_all[half * 64..(half + 1) * 64];
        let qh = &qh_all[half * 32..(half + 1) * 32];
        let sc = &sc_all[half * 8..(half + 1) * 8];
        for l in 0..32 {
            let is = l / 16;
            let q1 = ((ql[l] & 0x0f) | ((qh[l] & 0x03) << 4)) as i32 - 32;
            let q2 = ((ql[l + 32] & 0x0f) | (((qh[l] >> 2) & 0x03) << 4)) as i32 - 32;
            let q3 = ((ql[l] >> 4) | (((qh[l] >> 4) & 0x03) << 4)) as i32 - 32;
            let q4 = ((ql[l + 32] >> 4) | (((qh[l] >> 6) & 0x03) << 4)) as i32 - 32;

            out[y_off + l] = d * f32::from(sc[is] as i8) * (q1 as f32);
            out[y_off + l + 32] = d * f32::from(sc[is + 2] as i8) * (q2 as f32);
            out[y_off + l + 64] = d * f32::from(sc[is + 4] as i8) * (q3 as f32);
            out[y_off + l + 96] = d * f32::from(sc[is + 6] as i8) * (q4 as f32);
        }
    }
}

/// Dot product between a packed `Q6_K` weight row and an `f32` activation vector.
pub fn vec_dot_q6_k_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_Q6_K),
        "Q6_K weight buffer length {} is not a multiple of {BYTES_Q6_K}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_Q6_K;
    ensure!(
        x.len() == n_blocks * QK_Q6_K,
        "activation length {} does not match {} Q6_K blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_Q6_K
    );
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_Q6_K];
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_Q6_K] = w_raw[b * BYTES_Q6_K..(b + 1) * BYTES_Q6_K]
            .try_into()
            .expect("exact Q6_K block");
        dequantize_q6_k_block(blk, &mut deq);
        total += dot_f32_slice(&deq, &x[b * QK_Q6_K..(b + 1) * QK_Q6_K], isa);
    }
    Ok(total)
}

/// Fast integer dot product between a packed `Q6_K` weight row and a
/// pre-quantized [`Q8_0Activation`].
pub fn vec_dot_q6_k_q8_0(w_raw: &[u8], act: &Q8_0Activation, isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_Q6_K),
        "Q6_K weight buffer length {} is not a multiple of {BYTES_Q6_K}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_Q6_K;
    ensure!(
        act.len() == n_blocks * QK_Q6_K,
        "Q8_0Activation length {} does not match {} Q6_K blocks ({})",
        act.len(),
        n_blocks,
        n_blocks * QK_Q6_K
    );

    #[cfg(target_arch = "aarch64")]
    {
        if matches!(isa, CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q6_k_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q6_k_q8_0_neon(w_raw, act, n_blocks) });
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q6_k_q8_0_avx512(w_raw, act, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
        {
            // SAFETY: AVX2 verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q6_k_q8_0_avx2(w_raw, act, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_q6_k_q8_0_scalar(w_raw, act, n_blocks))
}

fn vec_dot_q6_k_q8_0_scalar(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q6_K..(b + 1) * BYTES_Q6_K];
        let ql_all = &blk[0..128];
        let qh_all = &blk[128..192];
        let sc_all = &blk[192..208];
        let d = f16_to_f32(u16::from_le_bytes([blk[208], blk[209]]));

        for half in 0..2 {
            let ql = &ql_all[half * 64..(half + 1) * 64];
            let qh = &qh_all[half * 32..(half + 1) * 32];
            let sc = &sc_all[half * 8..(half + 1) * 8];
            let base_ab = b * 8 + half * 4;
            let x_half = &act.quants[base_ab * 32..base_ab * 32 + 128];

            let mut g_sum = [0i32; 4];
            for is in 0..2 {
                let l_off = is * 16;
                let mut d0 = 0i32;
                let mut d1 = 0i32;
                let mut d2 = 0i32;
                let mut d3 = 0i32;
                for j in 0..16 {
                    let l = l_off + j;
                    let q1 = ((ql[l] & 0x0f) | ((qh[l] & 0x03) << 4)) as i32 - 32;
                    let q2 = ((ql[l + 32] & 0x0f) | (((qh[l] >> 2) & 0x03) << 4)) as i32 - 32;
                    let q3 = ((ql[l] >> 4) | (((qh[l] >> 4) & 0x03) << 4)) as i32 - 32;
                    let q4 = ((ql[l + 32] >> 4) | (((qh[l] >> 6) & 0x03) << 4)) as i32 - 32;

                    d0 += q1 * i32::from(x_half[l]);
                    d1 += q2 * i32::from(x_half[l + 32]);
                    d2 += q3 * i32::from(x_half[l + 64]);
                    d3 += q4 * i32::from(x_half[l + 96]);
                }
                g_sum[0] += i32::from(sc[is] as i8) * d0;
                g_sum[1] += i32::from(sc[is + 2] as i8) * d1;
                g_sum[2] += i32::from(sc[is + 4] as i8) * d2;
                g_sum[3] += i32::from(sc[is + 6] as i8) * d3;
            }
            for (g, &gs) in g_sum.iter().enumerate() {
                total += d * act.scales[base_ab + g] * (gs as f32);
            }
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_q6_k_q8_0_neon_dotprod(
    w_raw: &[u8],
    act: &Q8_0Activation,
    n_blocks: usize,
) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mask0f = vdupq_n_u8(0x0f);
    let mask03 = vdupq_n_u8(0x03);
    let c32 = vdupq_n_s8(32);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q6_K..(b + 1) * BYTES_Q6_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[208], blk[209]]));
        let ql_base = blk.as_ptr();
        let qh_base = blk.as_ptr().add(128);
        let sc_all = &blk[192..208];

        for half in 0..2 {
            let ql_ptr = ql_base.add(half * 64);
            let qh_ptr = qh_base.add(half * 32);
            let sc = &sc_all[half * 8..(half + 1) * 8];
            let base_ab = b * 8 + half * 4;
            let x_half = act.quants.as_ptr().add(base_ab * 32);

            let mut g_sum = [0i32; 4];
            for is in 0..2 {
                let l_off = is * 16;
                let ql0 = vld1q_u8(ql_ptr.add(l_off));
                let ql32 = vld1q_u8(ql_ptr.add(32 + l_off));
                let qh_v = vld1q_u8(qh_ptr.add(l_off));

                let q1 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vandq_u8(ql0, mask0f),
                        vshlq_n_u8::<4>(vandq_u8(qh_v, mask03)),
                    )),
                    c32,
                );
                let q2 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vandq_u8(ql32, mask0f),
                        vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<2>(qh_v), mask03)),
                    )),
                    c32,
                );
                let q3 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vshrq_n_u8::<4>(ql0),
                        vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<4>(qh_v), mask03)),
                    )),
                    c32,
                );
                let q4 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vshrq_n_u8::<4>(ql32),
                        vshlq_n_u8::<4>(vshrq_n_u8::<6>(qh_v)),
                    )),
                    c32,
                );

                let d0 = vaddvq_s32(neon_sdot_s32(zero, q1, vld1q_s8(x_half.add(l_off))));
                let d1 = vaddvq_s32(neon_sdot_s32(zero, q2, vld1q_s8(x_half.add(32 + l_off))));
                let d2 = vaddvq_s32(neon_sdot_s32(zero, q3, vld1q_s8(x_half.add(64 + l_off))));
                let d3 = vaddvq_s32(neon_sdot_s32(zero, q4, vld1q_s8(x_half.add(96 + l_off))));

                g_sum[0] += i32::from(sc[is] as i8) * d0;
                g_sum[1] += i32::from(sc[is + 2] as i8) * d1;
                g_sum[2] += i32::from(sc[is + 4] as i8) * d2;
                g_sum[3] += i32::from(sc[is + 6] as i8) * d3;
            }
            for (g, &gs) in g_sum.iter().enumerate() {
                total += d * *act.scales.get_unchecked(base_ab + g) * (gs as f32);
            }
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_q6_k_q8_0_neon(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mask0f = vdupq_n_u8(0x0f);
    let mask03 = vdupq_n_u8(0x03);
    let c32 = vdupq_n_s8(32);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q6_K..(b + 1) * BYTES_Q6_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[208], blk[209]]));
        let ql_base = blk.as_ptr();
        let qh_base = blk.as_ptr().add(128);
        let sc_all = &blk[192..208];

        for half in 0..2 {
            let ql_ptr = ql_base.add(half * 64);
            let qh_ptr = qh_base.add(half * 32);
            let sc = &sc_all[half * 8..(half + 1) * 8];
            let base_ab = b * 8 + half * 4;
            let x_half = act.quants.as_ptr().add(base_ab * 32);

            let mut g_sum = [0i32; 4];
            for is in 0..2 {
                let l_off = is * 16;
                let ql0 = vld1q_u8(ql_ptr.add(l_off));
                let ql32 = vld1q_u8(ql_ptr.add(32 + l_off));
                let qh_v = vld1q_u8(qh_ptr.add(l_off));

                let q1 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vandq_u8(ql0, mask0f),
                        vshlq_n_u8::<4>(vandq_u8(qh_v, mask03)),
                    )),
                    c32,
                );
                let q2 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vandq_u8(ql32, mask0f),
                        vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<2>(qh_v), mask03)),
                    )),
                    c32,
                );
                let q3 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vshrq_n_u8::<4>(ql0),
                        vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<4>(qh_v), mask03)),
                    )),
                    c32,
                );
                let q4 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vshrq_n_u8::<4>(ql32),
                        vshlq_n_u8::<4>(vshrq_n_u8::<6>(qh_v)),
                    )),
                    c32,
                );

                let d0 = neon_dot16_s8_vmull(q1, vld1q_s8(x_half.add(l_off)));
                let d1 = neon_dot16_s8_vmull(q2, vld1q_s8(x_half.add(32 + l_off)));
                let d2 = neon_dot16_s8_vmull(q3, vld1q_s8(x_half.add(64 + l_off)));
                let d3 = neon_dot16_s8_vmull(q4, vld1q_s8(x_half.add(96 + l_off)));

                g_sum[0] += i32::from(sc[is] as i8) * d0;
                g_sum[1] += i32::from(sc[is + 2] as i8) * d1;
                g_sum[2] += i32::from(sc[is + 4] as i8) * d2;
                g_sum[3] += i32::from(sc[is + 6] as i8) * d3;
            }
            for (g, &gs) in g_sum.iter().enumerate() {
                total += d * *act.scales.get_unchecked(base_ab + g) * (gs as f32);
            }
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_q6_k_q8_0_avx512(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mask0f_512 = _mm512_set1_epi8(0x0f);
    let m3 = _mm256_set1_epi8(0x03);
    let m12 = _mm256_set1_epi8(0x0c);
    let m48 = _mm256_set1_epi8(0x30);
    let m192 = _mm256_set1_epi8(0xc0u8 as i8);
    let zero512 = _mm512_setzero_si512();
    let lane_idx = _mm512_setr_epi32(0, 4, 8, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_raw.as_ptr().add((b + 2) * BYTES_Q6_K) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(act.quants.as_ptr().add((b + 2) * QK_Q6_K));
        }
        let blk = w_raw.get_unchecked(b * BYTES_Q6_K..(b + 1) * BYTES_Q6_K);
        let d = f16_to_f32_avx512(u16::from_le_bytes([blk[208], blk[209]]));
        let ql_base = blk.as_ptr();
        let qh_base = blk.as_ptr().add(128);
        let sc_all = &blk[192..208];

        for half in 0..2 {
            let ql_ptr = ql_base.add(half * 64);
            let qh_ptr = qh_base.add(half * 32);
            let sc = &sc_all[half * 8..(half + 1) * 8];
            let base_ab = b * 8 + half * 4;
            let x_half = act.quants.as_ptr().add(base_ab * 32);

            let ql64 = _mm512_loadu_si512(ql_ptr as *const __m512i);
            let qh32 = _mm256_loadu_si256(qh_ptr as *const __m256i);

            let h0 = _mm256_slli_epi16::<4>(_mm256_and_si256(qh32, m3));
            let h1 = _mm256_slli_epi16::<2>(_mm256_and_si256(qh32, m12));
            let h2 = _mm256_and_si256(qh32, m48);
            let h3 = _mm256_srli_epi16::<2>(_mm256_and_si256(qh32, m192));

            let q_01 = _mm512_or_si512(
                _mm512_and_si512(ql64, mask0f_512),
                _mm512_inserti64x4::<1>(_mm512_castsi256_si512(h0), h1),
            );
            let q_23 = _mm512_or_si512(
                _mm512_and_si512(_mm512_srli_epi16::<4>(ql64), mask0f_512),
                _mm512_inserti64x4::<1>(_mm512_castsi256_si512(h2), h3),
            );

            let x_01 = _mm512_loadu_si512(x_half as *const __m512i);
            let x_23 = _mm512_loadu_si512(x_half.add(64) as *const __m512i);
            let p_01 = _mm512_dpbusd_epi32(zero512, q_01, x_01);
            let p_23 = _mm512_dpbusd_epi32(zero512, q_23, x_23);

            let raw01 = avx512_hsum_i32_4x4(p_01, lane_idx);
            let raw23 = avx512_hsum_i32_4x4(p_23, lane_idx);
            let bs01 = _mm_loadu_si128(act.bsums16.as_ptr().add(base_ab * 2) as *const __m128i);
            let bs23 = _mm_loadu_si128(act.bsums16.as_ptr().add(base_ab * 2 + 4) as *const __m128i);
            let dots01 = _mm_sub_epi32(raw01, _mm_slli_epi32::<5>(bs01));
            let dots23 = _mm_sub_epi32(raw23, _mm_slli_epi32::<5>(bs23));

            let sc01 = _mm_cvtepi8_epi32(_mm_cvtsi32_si128(i32::from_le_bytes([
                sc[0], sc[1], sc[2], sc[3],
            ])));
            let sc23 = _mm_cvtepi8_epi32(_mm_cvtsi32_si128(i32::from_le_bytes([
                sc[4], sc[5], sc[6], sc[7],
            ])));
            let prod01 = _mm_mullo_epi32(dots01, sc01);
            let prod23 = _mm_mullo_epi32(dots23, sc23);
            let gs4 = _mm_hadd_epi32(prod01, prod23);
            let xsc4 = _mm_loadu_ps(act.scales.as_ptr().add(base_ab));
            let terms = _mm_mul_ps(_mm_mul_ps(_mm_set1_ps(d), xsc4), _mm_cvtepi32_ps(gs4));
            let mut t = [0.0f32; 4];
            _mm_storeu_ps(t.as_mut_ptr(), terms);
            total += t[0];
            total += t[1];
            total += t[2];
            total += t[3];
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_q6_k_q8_0_avx2(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mask0f = _mm256_set1_epi8(0x0f);
    let mask03 = _mm256_set1_epi8(0x03);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q6_K..(b + 1) * BYTES_Q6_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[208], blk[209]]));
        let ql_base = blk.as_ptr();
        let qh_base = blk.as_ptr().add(128);
        let sc_all = &blk[192..208];

        for half in 0..2 {
            let ql_ptr = ql_base.add(half * 64);
            let qh_ptr = qh_base.add(half * 32);
            let sc = &sc_all[half * 8..(half + 1) * 8];
            let base_ab = b * 8 + half * 4;
            let x_half = act.quants.as_ptr().add(base_ab * 32);

            let ql0 = _mm256_loadu_si256(ql_ptr as *const __m256i);
            let ql32 = _mm256_loadu_si256(ql_ptr.add(32) as *const __m256i);
            let qh_v = _mm256_loadu_si256(qh_ptr as *const __m256i);

            let h0 = _mm256_slli_epi16::<4>(_mm256_and_si256(qh_v, mask03));
            let h1 = _mm256_slli_epi16::<4>(_mm256_and_si256(_mm256_srli_epi16::<2>(qh_v), mask03));
            let h2 = _mm256_slli_epi16::<4>(_mm256_and_si256(_mm256_srli_epi16::<4>(qh_v), mask03));
            let h3 = _mm256_slli_epi16::<4>(_mm256_and_si256(_mm256_srli_epi16::<6>(qh_v), mask03));

            let qs_u8 = [
                _mm256_or_si256(_mm256_and_si256(ql0, mask0f), h0),
                _mm256_or_si256(_mm256_and_si256(ql32, mask0f), h1),
                _mm256_or_si256(_mm256_and_si256(_mm256_srli_epi16::<4>(ql0), mask0f), h2),
                _mm256_or_si256(_mm256_and_si256(_mm256_srli_epi16::<4>(ql32), mask0f), h3),
            ];

            for (g, &q_u8) in qs_u8.iter().enumerate() {
                let ab = base_ab + g;
                let vx = _mm256_loadu_si256(x_half.add(g * 32) as *const __m256i);
                // Unsigned 6-bit (0..=63) times signed i8 (-127..=127): max pair sum 16002 << 32767.
                let p32 = _mm256_madd_epi16(_mm256_maddubs_epi16(q_u8, vx), ones);
                let raw0 = avx2_hsum_i32_128(_mm256_castsi256_si128(p32));
                let raw1 = avx2_hsum_i32_128(_mm256_extracti128_si256::<1>(p32));
                let dot0 = raw0 - 32 * *act.bsums16.get_unchecked(ab * 2);
                let dot1 = raw1 - 32 * *act.bsums16.get_unchecked(ab * 2 + 1);
                let gs = i32::from(sc[g * 2] as i8) * dot0 + i32::from(sc[g * 2 + 1] as i8) * dot1;
                total += d * *act.scales.get_unchecked(ab) * (gs as f32);
            }
        }
    }
    total
}

// ----------------------------------------------------------------------------
// Q3_K (ID 11, 110 bytes / 256 elements)
// ----------------------------------------------------------------------------

/// Dequantize a single 110-byte `Q3_K` block (`ggml_type = 11`) into 256 `f32`
/// weights matching `llama.cpp` `dequantize_row_q3_K` bit-for-bit.
pub fn dequantize_q3_k_block(block: &[u8; BYTES_Q3_K], out: &mut [f32; QK_Q3_K]) {
    const KMASK1: u32 = 0x0303_0303;
    const KMASK2: u32 = 0x0f0f_0f0f;

    let hmask = &block[0..32];
    let qs = &block[32..96];
    let d_all = f16_to_f32(u16::from_le_bytes([block[108], block[109]]));

    let mut aux = [
        u32::from_le_bytes([block[96], block[97], block[98], block[99]]),
        u32::from_le_bytes([block[100], block[101], block[102], block[103]]),
        u32::from_le_bytes([block[104], block[105], block[106], block[107]]),
        0u32,
    ];
    let tmp = aux[2];
    aux[2] = ((aux[0] >> 4) & KMASK2) | (((tmp >> 4) & KMASK1) << 4);
    aux[3] = ((aux[1] >> 4) & KMASK2) | (((tmp >> 6) & KMASK1) << 4);
    aux[0] = (aux[0] & KMASK2) | ((tmp & KMASK1) << 4);
    aux[1] = (aux[1] & KMASK2) | (((tmp >> 2) & KMASK1) << 4);

    let mut scales = [0u8; 16];
    for i in 0..4 {
        scales[i * 4..(i + 1) * 4].copy_from_slice(&aux[i].to_le_bytes());
    }

    let mut is = 0usize;
    let mut m = 1u8;
    let mut y_off = 0usize;
    for half in 0..2 {
        let q = &qs[half * 32..(half + 1) * 32];
        let mut shift = 0u32;
        for _ in 0..4 {
            let dl = d_all * (i32::from(scales[is]) - 32) as f32;
            is += 1;
            for l in 0..16 {
                let q3 = i32::from((q[l] >> shift) & 3) - if (hmask[l] & m) != 0 { 0 } else { 4 };
                out[y_off] = dl * (q3 as f32);
                y_off += 1;
            }
            let dl = d_all * (i32::from(scales[is]) - 32) as f32;
            is += 1;
            for l in 0..16 {
                let q3 = i32::from((q[16 + l] >> shift) & 3)
                    - if (hmask[16 + l] & m) != 0 { 0 } else { 4 };
                out[y_off] = dl * (q3 as f32);
                y_off += 1;
            }
            shift += 2;
            m = m.wrapping_shl(1);
        }
    }
}

/// Dot product between a packed `Q3_K` weight row and an `f32` activation vector.
pub fn vec_dot_q3_k_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_Q3_K),
        "Q3_K weight buffer length {} is not a multiple of {BYTES_Q3_K}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_Q3_K;
    ensure!(
        x.len() == n_blocks * QK_Q3_K,
        "activation length {} does not match {} Q3_K blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_Q3_K
    );
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_Q3_K];
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_Q3_K] = w_raw[b * BYTES_Q3_K..(b + 1) * BYTES_Q3_K]
            .try_into()
            .expect("exact Q3_K block");
        dequantize_q3_k_block(blk, &mut deq);
        total += dot_f32_slice(&deq, &x[b * QK_Q3_K..(b + 1) * QK_Q3_K], isa);
    }
    Ok(total)
}

// ----------------------------------------------------------------------------
// Q2_K (ID 10, 84 bytes / 256 elements)
// ----------------------------------------------------------------------------

/// Dequantize a single 84-byte `Q2_K` block (`ggml_type = 10`) into 256 `f32`
/// weights matching `llama.cpp` `dequantize_row_q2_K` bit-for-bit.
pub fn dequantize_q2_k_block(block: &[u8; BYTES_Q2_K], out: &mut [f32; QK_Q2_K]) {
    let scales = &block[0..16];
    let qs = &block[16..80];
    let d = f16_to_f32(u16::from_le_bytes([block[80], block[81]]));
    let dmin = f16_to_f32(u16::from_le_bytes([block[82], block[83]]));

    let mut is = 0usize;
    let mut y_off = 0usize;
    for half in 0..2 {
        let q = &qs[half * 32..(half + 1) * 32];
        let mut shift = 0u32;
        for _ in 0..4 {
            let sc = scales[is];
            is += 1;
            let dl = d * f32::from(sc & 0x0f);
            let ml = dmin * f32::from(sc >> 4);
            for &qb in &q[..16] {
                out[y_off] = dl * f32::from((qb >> shift) & 3) - ml;
                y_off += 1;
            }
            let sc = scales[is];
            is += 1;
            let dl = d * f32::from(sc & 0x0f);
            let ml = dmin * f32::from(sc >> 4);
            for &qb in &q[16..32] {
                out[y_off] = dl * f32::from((qb >> shift) & 3) - ml;
                y_off += 1;
            }
            shift += 2;
        }
    }
}

/// Dot product between a packed `Q2_K` weight row and an `f32` activation vector.
pub fn vec_dot_q2_k_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_Q2_K),
        "Q2_K weight buffer length {} is not a multiple of {BYTES_Q2_K}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_Q2_K;
    ensure!(
        x.len() == n_blocks * QK_Q2_K,
        "activation length {} does not match {} Q2_K blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_Q2_K
    );
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_Q2_K];
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_Q2_K] = w_raw[b * BYTES_Q2_K..(b + 1) * BYTES_Q2_K]
            .try_into()
            .expect("exact Q2_K block");
        dequantize_q2_k_block(blk, &mut deq);
        total += dot_f32_slice(&deq, &x[b * QK_Q2_K..(b + 1) * QK_Q2_K], isa);
    }
    Ok(total)
}

// ============================================================================
// 3. Exact IQ-Quant Dequantization & Dot Products (IQ4_NL, IQ4_XS, IQ3_S)
// ============================================================================

// ----------------------------------------------------------------------------
// IQ4_NL (ID 20, 18 bytes / 32 elements)
// ----------------------------------------------------------------------------

/// Dequantize a single 18-byte `IQ4_NL` block (`ggml_type = 20`) into 32 `f32`
/// weights matching `llama.cpp` `dequantize_row_iq4_nl` bit-for-bit.
pub fn dequantize_iq4_nl_block(block: &[u8; BYTES_IQ4_NL], out: &mut [f32; QK_IQ4_NL]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    for j in 0..16 {
        let byte = block[2 + j];
        out[j] = d * f32::from(KVALUES_IQ4NL[usize::from(byte & 0x0f)]);
        out[j + 16] = d * f32::from(KVALUES_IQ4NL[usize::from(byte >> 4)]);
    }
}

/// Dot product between a packed `IQ4_NL` weight row and an `f32` activation vector.
pub fn vec_dot_iq4_nl_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_IQ4_NL),
        "IQ4_NL weight buffer length {} is not a multiple of {BYTES_IQ4_NL}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_IQ4_NL;
    ensure!(
        x.len() == n_blocks * QK_IQ4_NL,
        "activation length {} does not match {} IQ4_NL blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_IQ4_NL
    );
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_IQ4_NL];
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_IQ4_NL] = w_raw[b * BYTES_IQ4_NL..(b + 1) * BYTES_IQ4_NL]
            .try_into()
            .expect("exact IQ4_NL block");
        dequantize_iq4_nl_block(blk, &mut deq);
        total += dot_f32_slice(&deq, &x[b * QK_IQ4_NL..(b + 1) * QK_IQ4_NL], isa);
    }
    Ok(total)
}

/// Fast integer dot product between a packed `IQ4_NL` weight row and a
/// pre-quantized [`Q8_0Activation`], using hardware vector table lookups
/// (`vqtbl1q_s8` on ARM64 NEON, `_mm256_shuffle_epi8` on x86_64 AVX2).
pub fn vec_dot_iq4_nl_q8_0(w_raw: &[u8], act: &Q8_0Activation, isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_IQ4_NL),
        "IQ4_NL weight buffer length {} is not a multiple of {BYTES_IQ4_NL}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_IQ4_NL;
    ensure!(
        act.num_blocks() == n_blocks,
        "Q8_0Activation block count {} does not match {} IQ4_NL weight blocks",
        act.num_blocks(),
        n_blocks
    );

    #[cfg(target_arch = "aarch64")]
    {
        if matches!(isa, CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_iq4_nl_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_iq4_nl_q8_0_neon(w_raw, act, n_blocks) });
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_iq4_nl_q8_0_avx512(w_raw, act, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
        {
            // SAFETY: AVX2 verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_iq4_nl_q8_0_avx2(w_raw, act, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_iq4_nl_q8_0_scalar(w_raw, act, n_blocks))
}

fn vec_dot_iq4_nl_q8_0_scalar(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_IQ4_NL..(b + 1) * BYTES_IQ4_NL];
        let x_q = &act.quants[b * QK_IQ4_NL..(b + 1) * QK_IQ4_NL];
        let d_w = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let d_x = act.scales[b];
        let mut isum = 0i32;
        for j in 0..16 {
            let byte = blk[2 + j];
            let lo = i32::from(KVALUES_IQ4NL[usize::from(byte & 0x0f)]);
            let hi = i32::from(KVALUES_IQ4NL[usize::from(byte >> 4)]);
            isum += lo * i32::from(x_q[j]) + hi * i32::from(x_q[j + 16]);
        }
        total += (d_w * d_x) * (isum as f32);
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_iq4_nl_q8_0_neon_dotprod(
    w_raw: &[u8],
    act: &Q8_0Activation,
    n_blocks: usize,
) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = act.quants.as_ptr();
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let d_x = *act.scales.get_unchecked(b);
        let raw = vld1q_u8(w_ptr.add(2));
        let w_lo = vqtbl1q_s8(lut, vandq_u8(raw, mask));
        let w_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
        let acc = neon_sdot_s32(
            neon_sdot_s32(zero, w_lo, vld1q_s8(x_ptr)),
            w_hi,
            vld1q_s8(x_ptr.add(16)),
        );
        total += (d_w * d_x) * (vaddvq_s32(acc) as f32);
        w_ptr = w_ptr.add(BYTES_IQ4_NL);
        x_ptr = x_ptr.add(QK_IQ4_NL);
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_iq4_nl_q8_0_neon(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = act.quants.as_ptr();
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let d_x = *act.scales.get_unchecked(b);
        let raw = vld1q_u8(w_ptr.add(2));
        let w_lo = vqtbl1q_s8(lut, vandq_u8(raw, mask));
        let w_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
        let isum = neon_dot32_s8_vmull(w_lo, w_hi, vld1q_s8(x_ptr), vld1q_s8(x_ptr.add(16)));
        total += (d_w * d_x) * (isum as f32);
        w_ptr = w_ptr.add(BYTES_IQ4_NL);
        x_ptr = x_ptr.add(QK_IQ4_NL);
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_iq4_nl_q8_0_avx512(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = act.quants.as_ptr();
    let lut256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(KVALUES_IQ4NL.as_ptr() as *const __m128i));
    let mask0f_256 = _mm256_set1_epi8(0x0f);
    let zero256 = _mm256_setzero_si256();
    let mut b = 0usize;

    // 4-block unrolled 256-bit AVX-512VL+VNNI (`vpshufb + vpabsb + vpsignb + vpdpbusd ymm`):
    // avoids Zen 4 k-mask domain crossings (`vptestnmb`/`vpsubb{k}`), folding both low and
    // high nibbles into one YMM accumulator per block pair (`avx2_hsum_i32_2ymm_4x4`).
    while b + 3 < n_blocks {
        if b + 8 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_ptr.add(8 * BYTES_IQ4_NL) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(x_ptr.add(8 * QK_IQ4_NL));
        }
        let w0_ptr = w_ptr;
        let w1_ptr = w_ptr.add(BYTES_IQ4_NL);
        let w2_ptr = w_ptr.add(2 * BYTES_IQ4_NL);
        let w3_ptr = w_ptr.add(3 * BYTES_IQ4_NL);

        let raw01 = _mm256_set_m128i(
            _mm_loadu_si128(w1_ptr.add(2) as *const __m128i),
            _mm_loadu_si128(w0_ptr.add(2) as *const __m128i),
        );
        let raw23 = _mm256_set_m128i(
            _mm_loadu_si128(w3_ptr.add(2) as *const __m128i),
            _mm_loadu_si128(w2_ptr.add(2) as *const __m128i),
        );
        let x0 = _mm256_loadu_si256(x_ptr as *const __m256i);
        let x1 = _mm256_loadu_si256(x_ptr.add(32) as *const __m256i);
        let x2 = _mm256_loadu_si256(x_ptr.add(64) as *const __m256i);
        let x3 = _mm256_loadu_si256(x_ptr.add(96) as *const __m256i);
        let vx_lo01 = _mm256_permute2x128_si256::<0x20>(x0, x1);
        let vx_hi01 = _mm256_permute2x128_si256::<0x31>(x0, x1);
        let vx_lo23 = _mm256_permute2x128_si256::<0x20>(x2, x3);
        let vx_hi23 = _mm256_permute2x128_si256::<0x31>(x2, x3);

        let w_lo01 = _mm256_shuffle_epi8(lut256, _mm256_and_si256(raw01, mask0f_256));
        let w_hi01 = _mm256_shuffle_epi8(
            lut256,
            _mm256_and_si256(_mm256_srli_epi16::<4>(raw01), mask0f_256),
        );
        let p01 = _mm256_dpbusd_epi32(
            _mm256_dpbusd_epi32(
                zero256,
                _mm256_abs_epi8(w_lo01),
                _mm256_sign_epi8(vx_lo01, w_lo01),
            ),
            _mm256_abs_epi8(w_hi01),
            _mm256_sign_epi8(vx_hi01, w_hi01),
        );

        let w_lo23 = _mm256_shuffle_epi8(lut256, _mm256_and_si256(raw23, mask0f_256));
        let w_hi23 = _mm256_shuffle_epi8(
            lut256,
            _mm256_and_si256(_mm256_srli_epi16::<4>(raw23), mask0f_256),
        );
        let p23 = _mm256_dpbusd_epi32(
            _mm256_dpbusd_epi32(
                zero256,
                _mm256_abs_epi8(w_lo23),
                _mm256_sign_epi8(vx_lo23, w_lo23),
            ),
            _mm256_abs_epi8(w_hi23),
            _mm256_sign_epi8(vx_hi23, w_hi23),
        );

        let isums4 = avx2_hsum_i32_2ymm_4x4(p01, p23);
        let dw4 = f16x4_to_f32x4_avx512(
            u16::from_le_bytes([*w0_ptr, *w0_ptr.add(1)]),
            u16::from_le_bytes([*w1_ptr, *w1_ptr.add(1)]),
            u16::from_le_bytes([*w2_ptr, *w2_ptr.add(1)]),
            u16::from_le_bytes([*w3_ptr, *w3_ptr.add(1)]),
        );
        let dx4 = _mm_loadu_ps(act.scales.as_ptr().add(b));
        let terms = _mm_mul_ps(_mm_mul_ps(dw4, dx4), _mm_cvtepi32_ps(isums4));
        let mut t = [0.0f32; 4];
        _mm_storeu_ps(t.as_mut_ptr(), terms);
        total += t[0];
        total += t[1];
        total += t[2];
        total += t[3];

        w_ptr = w_ptr.add(4 * BYTES_IQ4_NL);
        x_ptr = x_ptr.add(4 * QK_IQ4_NL);
        b += 4;
    }
    while b < n_blocks {
        let d_w = f16_to_f32_avx512(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let d_x = *act.scales.get_unchecked(b);
        let raw128 = _mm_loadu_si128(w_ptr.add(2) as *const __m128i);
        let idx = _mm256_and_si256(
            _mm256_set_m128i(_mm_srli_epi16::<4>(raw128), raw128),
            mask0f_256,
        );
        let vw = _mm256_shuffle_epi8(lut256, idx);
        let vx = _mm256_loadu_si256(x_ptr as *const __m256i);
        let isum = avx512_dot32_s8_exact(vw, vx, zero256);
        total += (d_w * d_x) * (isum as f32);
        w_ptr = w_ptr.add(BYTES_IQ4_NL);
        x_ptr = x_ptr.add(QK_IQ4_NL);
        b += 1;
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_iq4_nl_q8_0_avx2(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mut w_ptr = w_raw.as_ptr();
    let mut x_ptr = act.quants.as_ptr();
    let lut256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(KVALUES_IQ4NL.as_ptr() as *const __m128i));
    let mask128 = _mm_set1_epi8(0x0f);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let d_x = *act.scales.get_unchecked(b);
        let raw128 = _mm_loadu_si128(w_ptr.add(2) as *const __m128i);
        let lo128 = _mm_and_si128(raw128, mask128);
        let hi128 = _mm_and_si128(_mm_srli_epi16::<4>(raw128), mask128);
        let idx = _mm256_set_m128i(hi128, lo128);
        let vw = _mm256_shuffle_epi8(lut256, idx);
        let vx = _mm256_loadu_si256(x_ptr as *const __m256i);
        let isum = avx2_dot32_s8_exact(vw, vx, ones);
        total += (d_w * d_x) * (isum as f32);
        w_ptr = w_ptr.add(BYTES_IQ4_NL);
        x_ptr = x_ptr.add(QK_IQ4_NL);
    }
    total
}

// ----------------------------------------------------------------------------
// IQ4_XS (ID 23, 136 bytes / 256 elements)
// ----------------------------------------------------------------------------

/// Dequantize a single 136-byte `IQ4_XS` block (`ggml_type = 23`) into 256 `f32`
/// weights matching `llama.cpp` `dequantize_row_iq4_xs` bit-for-bit.
pub fn dequantize_iq4_xs_block(block: &[u8; BYTES_IQ4_XS], out: &mut [f32; QK_IQ4_XS]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    let scales_h = u16::from_le_bytes([block[2], block[3]]);
    let scales_l = &block[4..8];
    let qs = &block[8..136];

    for ib in 0..8 {
        let ls = (u16::from((scales_l[ib / 2] >> (4 * (ib % 2))) & 0x0f))
            | (((scales_h >> (2 * ib)) & 3) << 4);
        let dl = d * (i32::from(ls) - 32) as f32;
        let q = &qs[ib * 16..ib * 16 + 16];
        let y_off = ib * 32;
        for j in 0..16 {
            let byte = q[j];
            out[y_off + j] = dl * f32::from(KVALUES_IQ4NL[usize::from(byte & 0x0f)]);
            out[y_off + 16 + j] = dl * f32::from(KVALUES_IQ4NL[usize::from(byte >> 4)]);
        }
    }
}

/// Dot product between a packed `IQ4_XS` weight row and an `f32` activation vector.
pub fn vec_dot_iq4_xs_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_IQ4_XS),
        "IQ4_XS weight buffer length {} is not a multiple of {BYTES_IQ4_XS}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_IQ4_XS;
    ensure!(
        x.len() == n_blocks * QK_IQ4_XS,
        "activation length {} does not match {} IQ4_XS blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_IQ4_XS
    );
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_IQ4_XS];
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_IQ4_XS] = w_raw[b * BYTES_IQ4_XS..(b + 1) * BYTES_IQ4_XS]
            .try_into()
            .expect("exact IQ4_XS block");
        dequantize_iq4_xs_block(blk, &mut deq);
        total += dot_f32_slice(&deq, &x[b * QK_IQ4_XS..(b + 1) * QK_IQ4_XS], isa);
    }
    Ok(total)
}

/// Fast integer dot product between a packed `IQ4_XS` weight row and a
/// pre-quantized [`Q8_0Activation`], using hardware vector table lookups
/// (`vqtbl1q_s8` on ARM64 NEON, `_mm256_shuffle_epi8` on x86_64 AVX2).
pub fn vec_dot_iq4_xs_q8_0(w_raw: &[u8], act: &Q8_0Activation, isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_IQ4_XS),
        "IQ4_XS weight buffer length {} is not a multiple of {BYTES_IQ4_XS}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_IQ4_XS;
    ensure!(
        act.len() == n_blocks * QK_IQ4_XS,
        "Q8_0Activation length {} does not match {} IQ4_XS blocks ({})",
        act.len(),
        n_blocks,
        n_blocks * QK_IQ4_XS
    );

    #[cfg(target_arch = "aarch64")]
    {
        if matches!(isa, CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_iq4_xs_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_iq4_xs_q8_0_neon(w_raw, act, n_blocks) });
        }
    }
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_iq4_xs_q8_0_avx512(w_raw, act, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
        {
            // SAFETY: AVX2 verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_iq4_xs_q8_0_avx2(w_raw, act, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_iq4_xs_q8_0_scalar(w_raw, act, n_blocks))
}

fn vec_dot_iq4_xs_q8_0_scalar(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_IQ4_XS..(b + 1) * BYTES_IQ4_XS];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let scales_h = u16::from_le_bytes([blk[2], blk[3]]);
        let scales_l = &blk[4..8];
        let qs = &blk[8..136];

        for ib in 0..8 {
            let ls = (u16::from((scales_l[ib / 2] >> (4 * (ib % 2))) & 0x0f))
                | (((scales_h >> (2 * ib)) & 3) << 4);
            let dl = d * (i32::from(ls) - 32) as f32;
            let q = &qs[ib * 16..ib * 16 + 16];
            let ab = b * 8 + ib;
            let x_q = &act.quants[ab * 32..ab * 32 + 32];

            let mut isum = 0i32;
            for j in 0..16 {
                let byte = q[j];
                let lo = i32::from(KVALUES_IQ4NL[usize::from(byte & 0x0f)]);
                let hi = i32::from(KVALUES_IQ4NL[usize::from(byte >> 4)]);
                isum += lo * i32::from(x_q[j]) + hi * i32::from(x_q[j + 16]);
            }
            total += (dl * act.scales[ab]) * (isum as f32);
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_iq4_xs_q8_0_neon_dotprod(
    w_raw: &[u8],
    act: &Q8_0Activation,
    n_blocks: usize,
) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ4_XS..(b + 1) * BYTES_IQ4_XS);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let scales_h = u16::from_le_bytes([blk[2], blk[3]]);
        let scales_l = &blk[4..8];
        let qs_ptr = blk.as_ptr().add(8);

        for ib in 0..8 {
            let ls = (u16::from((scales_l[ib / 2] >> (4 * (ib % 2))) & 0x0f))
                | (((scales_h >> (2 * ib)) & 3) << 4);
            let dl = d * (i32::from(ls) - 32) as f32;
            let ab = b * 8 + ib;
            let raw = vld1q_u8(qs_ptr.add(ib * 16));
            let w_lo = vqtbl1q_s8(lut, vandq_u8(raw, mask));
            let w_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
            let x_ptr = act.quants.as_ptr().add(ab * 32);
            let acc = neon_sdot_s32(
                neon_sdot_s32(zero, w_lo, vld1q_s8(x_ptr)),
                w_hi,
                vld1q_s8(x_ptr.add(16)),
            );
            total += (dl * *act.scales.get_unchecked(ab)) * (vaddvq_s32(acc) as f32);
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_iq4_xs_q8_0_neon(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ4_XS..(b + 1) * BYTES_IQ4_XS);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let scales_h = u16::from_le_bytes([blk[2], blk[3]]);
        let scales_l = &blk[4..8];
        let qs_ptr = blk.as_ptr().add(8);

        for ib in 0..8 {
            let ls = (u16::from((scales_l[ib / 2] >> (4 * (ib % 2))) & 0x0f))
                | (((scales_h >> (2 * ib)) & 3) << 4);
            let dl = d * (i32::from(ls) - 32) as f32;
            let ab = b * 8 + ib;
            let raw = vld1q_u8(qs_ptr.add(ib * 16));
            let w_lo = vqtbl1q_s8(lut, vandq_u8(raw, mask));
            let w_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
            let x_ptr = act.quants.as_ptr().add(ab * 32);
            let isum = neon_dot32_s8_vmull(w_lo, w_hi, vld1q_s8(x_ptr), vld1q_s8(x_ptr.add(16)));
            total += (dl * *act.scales.get_unchecked(ab)) * (isum as f32);
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_iq4_xs_q8_0_avx512(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let lut256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(KVALUES_IQ4NL.as_ptr() as *const __m128i));
    let mask0f_256 = _mm256_set1_epi8(0x0f);
    let zero256 = _mm256_setzero_si256();

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_raw.as_ptr().add((b + 2) * BYTES_IQ4_XS) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(act.quants.as_ptr().add((b + 2) * QK_IQ4_XS));
        }
        let blk = w_raw.get_unchecked(b * BYTES_IQ4_XS..(b + 1) * BYTES_IQ4_XS);
        let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
        let scales_h = u16::from_le_bytes([blk[2], blk[3]]);
        let scales_l = &blk[4..8];
        let qs_ptr = blk.as_ptr().add(8);
        let x_base = act.quants.as_ptr().add(b * QK_IQ4_XS);

        // Four 256-bit loads of qs[0..128] -> zero k-mask domain crossings using
        // `vpshufb + vpabsb + vpsignb + vpdpbusd ymm` across all 8 subblocks,
        // then one 8-wide float pass for exact IEEE-754 subblock accumulation.
        let mut p = [zero256; 4];
        for (pair, p_dst) in p.iter_mut().enumerate() {
            let raw = _mm256_loadu_si256(qs_ptr.add(pair * 32) as *const __m256i);
            let xp = x_base.add(pair * 64);
            let x0 = _mm256_loadu_si256(xp as *const __m256i);
            let x1 = _mm256_loadu_si256(xp.add(32) as *const __m256i);
            let vx_lo = _mm256_permute2x128_si256::<0x20>(x0, x1);
            let vx_hi = _mm256_permute2x128_si256::<0x31>(x0, x1);
            let w_lo = _mm256_shuffle_epi8(lut256, _mm256_and_si256(raw, mask0f_256));
            let w_hi = _mm256_shuffle_epi8(
                lut256,
                _mm256_and_si256(_mm256_srli_epi16::<4>(raw), mask0f_256),
            );
            *p_dst = _mm256_dpbusd_epi32(
                _mm256_dpbusd_epi32(
                    zero256,
                    _mm256_abs_epi8(w_lo),
                    _mm256_sign_epi8(vx_lo, w_lo),
                ),
                _mm256_abs_epi8(w_hi),
                _mm256_sign_epi8(vx_hi, w_hi),
            );
        }

        let isums03 = avx2_hsum_i32_2ymm_4x4(p[0], p[1]);
        let isums47 = avx2_hsum_i32_2ymm_4x4(p[2], p[3]);
        let isums8 = _mm256_cvtepi32_ps(_mm256_set_m128i(isums47, isums03));

        let ls8 = _mm256_setr_epi32(
            i32::from(u16::from(scales_l[0] & 0x0f) | ((scales_h & 3) << 4)) - 32,
            i32::from(u16::from(scales_l[0] >> 4) | (((scales_h >> 2) & 3) << 4)) - 32,
            i32::from(u16::from(scales_l[1] & 0x0f) | (((scales_h >> 4) & 3) << 4)) - 32,
            i32::from(u16::from(scales_l[1] >> 4) | (((scales_h >> 6) & 3) << 4)) - 32,
            i32::from(u16::from(scales_l[2] & 0x0f) | (((scales_h >> 8) & 3) << 4)) - 32,
            i32::from(u16::from(scales_l[2] >> 4) | (((scales_h >> 10) & 3) << 4)) - 32,
            i32::from(u16::from(scales_l[3] & 0x0f) | (((scales_h >> 12) & 3) << 4)) - 32,
            i32::from(u16::from(scales_l[3] >> 4) | (((scales_h >> 14) & 3) << 4)) - 32,
        );
        let dl8 = _mm256_mul_ps(_mm256_set1_ps(d), _mm256_cvtepi32_ps(ls8));
        let dx8 = _mm256_loadu_ps(act.scales.as_ptr().add(b * 8));
        let terms = _mm256_mul_ps(_mm256_mul_ps(dl8, dx8), isums8);
        let mut t = [0.0f32; 8];
        _mm256_storeu_ps(t.as_mut_ptr(), terms);
        for &v in &t {
            total += v;
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_iq4_xs_q8_0_avx2(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let lut256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(KVALUES_IQ4NL.as_ptr() as *const __m128i));
    let mask128 = _mm_set1_epi8(0x0f);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ4_XS..(b + 1) * BYTES_IQ4_XS);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let scales_h = u16::from_le_bytes([blk[2], blk[3]]);
        let scales_l = &blk[4..8];
        let qs_ptr = blk.as_ptr().add(8);

        for ib in 0..8 {
            let ls = (u16::from((scales_l[ib / 2] >> (4 * (ib % 2))) & 0x0f))
                | (((scales_h >> (2 * ib)) & 3) << 4);
            let dl = d * (i32::from(ls) - 32) as f32;
            let ab = b * 8 + ib;
            let raw128 = _mm_loadu_si128(qs_ptr.add(ib * 16) as *const __m128i);
            let lo128 = _mm_and_si128(raw128, mask128);
            let hi128 = _mm_and_si128(_mm_srli_epi16::<4>(raw128), mask128);
            let idx = _mm256_set_m128i(hi128, lo128);
            let vw = _mm256_shuffle_epi8(lut256, idx);
            let vx = _mm256_loadu_si256(act.quants.as_ptr().add(ab * 32) as *const __m256i);
            let isum = avx2_dot32_s8_exact(vw, vx, ones);
            total += (dl * *act.scales.get_unchecked(ab)) * (isum as f32);
        }
    }
    total
}

// ----------------------------------------------------------------------------
// IQ3_S (ID 21, 110 bytes / 256 elements)
// ----------------------------------------------------------------------------

/// Dequantize a single 110-byte `IQ3_S` block (`ggml_type = 21`) into 256 `f32`
/// weights matching `llama.cpp` `dequantize_row_iq3_s` bit-for-bit.
pub fn dequantize_iq3_s_block(block: &[u8; BYTES_IQ3_S], out: &mut [f32; QK_IQ3_S]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    let qs = &block[2..66];
    let qh = &block[66..74];
    let signs = &block[74..106];
    let scales = &block[106..110];

    let mut q_off = 0usize;
    let mut s_off = 0usize;
    let mut y_off = 0usize;

    for (pair, &scale_byte) in scales.iter().enumerate() {
        let ib32 = pair * 2;
        let db1 = d * f32::from(1 + 2 * (scale_byte & 0x0f));
        let db2 = d * f32::from(1 + 2 * (scale_byte >> 4));

        for l in 0..4 {
            let idx1 =
                usize::from(qs[q_off + 2 * l]) | ((usize::from(qh[ib32]) << (8 - 2 * l)) & 256);
            let idx2 =
                usize::from(qs[q_off + 2 * l + 1]) | ((usize::from(qh[ib32]) << (7 - 2 * l)) & 256);
            let g1 = IQ3S_GRID[idx1].to_le_bytes();
            let g2 = IQ3S_GRID[idx2].to_le_bytes();
            let sig = signs[s_off + l];
            for j in 0..4 {
                let s1 = if (sig & (1u8 << j)) != 0 {
                    -1.0f32
                } else {
                    1.0f32
                };
                let s2 = if (sig & (1u8 << (j + 4))) != 0 {
                    -1.0f32
                } else {
                    1.0f32
                };
                out[y_off + 8 * l + j] = db1 * f32::from(g1[j]) * s1;
                out[y_off + 8 * l + 4 + j] = db1 * f32::from(g2[j]) * s2;
            }
        }
        q_off += 8;
        s_off += 4;
        y_off += 32;

        for l in 0..4 {
            let idx1 =
                usize::from(qs[q_off + 2 * l]) | ((usize::from(qh[ib32 + 1]) << (8 - 2 * l)) & 256);
            let idx2 = usize::from(qs[q_off + 2 * l + 1])
                | ((usize::from(qh[ib32 + 1]) << (7 - 2 * l)) & 256);
            let g1 = IQ3S_GRID[idx1].to_le_bytes();
            let g2 = IQ3S_GRID[idx2].to_le_bytes();
            let sig = signs[s_off + l];
            for j in 0..4 {
                let s1 = if (sig & (1u8 << j)) != 0 {
                    -1.0f32
                } else {
                    1.0f32
                };
                let s2 = if (sig & (1u8 << (j + 4))) != 0 {
                    -1.0f32
                } else {
                    1.0f32
                };
                out[y_off + 8 * l + j] = db2 * f32::from(g1[j]) * s1;
                out[y_off + 8 * l + 4 + j] = db2 * f32::from(g2[j]) * s2;
            }
        }
        q_off += 8;
        s_off += 4;
        y_off += 32;
    }
}

/// Dot product between a packed `IQ3_S` weight row and an `f32` activation vector.
pub fn vec_dot_iq3_s_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_IQ3_S),
        "IQ3_S weight buffer length {} is not a multiple of {BYTES_IQ3_S}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_IQ3_S;
    ensure!(
        x.len() == n_blocks * QK_IQ3_S,
        "activation length {} does not match {} IQ3_S blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_IQ3_S
    );
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_IQ3_S];
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_IQ3_S] = w_raw[b * BYTES_IQ3_S..(b + 1) * BYTES_IQ3_S]
            .try_into()
            .expect("exact IQ3_S block");
        dequantize_iq3_s_block(blk, &mut deq);
        total += dot_f32_slice(&deq, &x[b * QK_IQ3_S..(b + 1) * QK_IQ3_S], isa);
    }
    Ok(total)
}

// ============================================================================
// 4. Unified Row Dispatchers & Multi-Threaded Matvec (`std::thread::scope`)
// ============================================================================

/// Compute the exact byte length of a single contiguous weight row of `cols`
/// elements stored in `qtype`. Returns an error if `qtype` is unsupported or
/// `cols` is not divisible by the format's block width.
pub fn row_byte_size(qtype: GgmlType, cols: usize) -> Result<usize> {
    if super::iq_lowbit::is_iq_lowbit(qtype) {
        return super::iq_lowbit::iq_lowbit_row_byte_size(qtype, cols);
    }
    let (qk, bsz) = match qtype {
        GgmlType::F32 => (1, 4),
        GgmlType::F16 | GgmlType::Bf16 => (1, 2),
        GgmlType::Q4_0 => (QK_Q4_0, BYTES_Q4_0),
        GgmlType::Q8_0 => (QK_Q8_0, BYTES_Q8_0),
        GgmlType::Q2K => (QK_Q2_K, BYTES_Q2_K),
        GgmlType::Q3K => (QK_Q3_K, BYTES_Q3_K),
        GgmlType::Q4K => (QK_Q4_K, BYTES_Q4_K),
        GgmlType::Q5K => (QK_Q5_K, BYTES_Q5_K),
        GgmlType::Q6K => (QK_Q6_K, BYTES_Q6_K),
        GgmlType::Iq4Nl => (QK_IQ4_NL, BYTES_IQ4_NL),
        GgmlType::Iq3S => (QK_IQ3_S, BYTES_IQ3_S),
        GgmlType::Iq4Xs => (QK_IQ4_XS, BYTES_IQ4_XS),
        GgmlType::Q2_0 => (QK_Q2_0, BYTES_Q2_0),
        GgmlType::Ptq1_0 => (QK_PTQ1_0, BYTES_PTQ1_0),
        other => bail!(
            "unsupported quantization type {} (id {}) in k_quants",
            other.name(),
            other.id()
        ),
    };
    ensure!(
        cols.is_multiple_of(qk),
        "{} row width {cols} is not a multiple of block width {qk}",
        qtype.name()
    );
    (cols / qk)
        .checked_mul(bsz)
        .ok_or_else(|| anyhow::anyhow!("{} row byte size overflow for cols={cols}", qtype.name()))
}

/// Returns `true` for quantization types whose [`vec_dot_row_q8_0`] path runs a
/// fast integer `Q8_0 × Q*` SIMD kernel rather than the `f32` activation path.
#[inline]
pub fn uses_q8_0_activation(qtype: GgmlType) -> bool {
    matches!(
        qtype,
        GgmlType::Q8_0
            | GgmlType::Q4_0
            | GgmlType::Q4K
            | GgmlType::Q5K
            | GgmlType::Q6K
            | GgmlType::Iq4Nl
            | GgmlType::Iq4Xs
    )
}

/// Dequantize a single contiguous weight row of `dst.len()` elements stored in
/// `qtype` (`raw`) into `dst`.
///
/// Supports `F32`, `F16`, `BF16`, `Q8_0`, `Q4_0`, `Q2_0`, `PTQ1_0`, `Q2_K`,
/// `Q3_K`, `Q4_K`, `Q5_K`, `Q6_K`, `IQ4_NL`, `IQ4_XS`, `IQ3_S`, and the 1–3 bit
/// lattice formats (`IQ2_XXS`, `IQ2_XS`, `IQ2_S`, `IQ3_XXS`, `IQ1_S`, `IQ1_M`).
pub fn dequantize_row(qtype: GgmlType, raw: &[u8], dst: &mut [f32]) -> Result<()> {
    if super::iq_lowbit::is_iq_lowbit(qtype) {
        return super::iq_lowbit::dequantize_iq_lowbit_row(qtype, raw, dst);
    }
    let n = dst.len();
    let expected_bytes = row_byte_size(qtype, n)?;
    ensure!(
        raw.len() == expected_bytes,
        "{} row byte length {} != expected {} for {} elements",
        qtype.name(),
        raw.len(),
        expected_bytes,
        n
    );

    match qtype {
        GgmlType::F32 => {
            for (o, &c) in dst.iter_mut().zip(raw.as_chunks::<4>().0) {
                *o = f32::from_le_bytes(c);
            }
        }
        GgmlType::F16 => {
            for (o, &c) in dst.iter_mut().zip(raw.as_chunks::<2>().0) {
                *o = f16_to_f32(u16::from_le_bytes(c));
            }
        }
        GgmlType::Bf16 => {
            for (o, &c) in dst.iter_mut().zip(raw.as_chunks::<2>().0) {
                *o = bf16_to_f32(u16::from_le_bytes(c));
            }
        }
        GgmlType::Q8_0 => {
            for (blk, out) in raw
                .as_chunks::<BYTES_Q8_0>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_Q8_0>().0)
            {
                dequantize_q8_0_block(blk, out);
            }
        }
        GgmlType::Q4_0 => {
            for (blk, out) in raw
                .as_chunks::<BYTES_Q4_0>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_Q4_0>().0)
            {
                dequantize_q4_0_block(blk, out);
            }
        }
        GgmlType::Q2_0 => {
            for (blk, out) in raw
                .as_chunks::<BYTES_Q2_0>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_Q2_0>().0)
            {
                dequantize_q2_0_block(blk, out);
            }
        }
        GgmlType::Ptq1_0 => {
            for (blk, out) in raw
                .as_chunks::<BYTES_PTQ1_0>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_PTQ1_0>().0)
            {
                dequantize_ptq1_0_block(blk, out);
            }
        }
        GgmlType::Q2K => {
            for (blk, out) in raw
                .as_chunks::<BYTES_Q2_K>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_Q2_K>().0)
            {
                dequantize_q2_k_block(blk, out);
            }
        }
        GgmlType::Q3K => {
            for (blk, out) in raw
                .as_chunks::<BYTES_Q3_K>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_Q3_K>().0)
            {
                dequantize_q3_k_block(blk, out);
            }
        }
        GgmlType::Q4K => {
            for (blk, out) in raw
                .as_chunks::<BYTES_Q4_K>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_Q4_K>().0)
            {
                dequantize_q4_k_block(blk, out);
            }
        }
        GgmlType::Q5K => {
            for (blk, out) in raw
                .as_chunks::<BYTES_Q5_K>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_Q5_K>().0)
            {
                dequantize_q5_k_block(blk, out);
            }
        }
        GgmlType::Q6K => {
            for (blk, out) in raw
                .as_chunks::<BYTES_Q6_K>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_Q6_K>().0)
            {
                dequantize_q6_k_block(blk, out);
            }
        }
        GgmlType::Iq4Nl => {
            for (blk, out) in raw
                .as_chunks::<BYTES_IQ4_NL>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_IQ4_NL>().0)
            {
                dequantize_iq4_nl_block(blk, out);
            }
        }
        GgmlType::Iq4Xs => {
            for (blk, out) in raw
                .as_chunks::<BYTES_IQ4_XS>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_IQ4_XS>().0)
            {
                dequantize_iq4_xs_block(blk, out);
            }
        }
        GgmlType::Iq3S => {
            for (blk, out) in raw
                .as_chunks::<BYTES_IQ3_S>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_IQ3_S>().0)
            {
                dequantize_iq3_s_block(blk, out);
            }
        }
        _ => unreachable!("row_byte_size already rejected unsupported GgmlType"),
    }
    Ok(())
}

fn vec_dot_f32_bytes(raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    let n = x.len();
    ensure!(
        raw.len().is_multiple_of(4) && raw.len() / 4 == n,
        "F32 row byte length {} != {} * 4",
        raw.len(),
        n
    );
    let mut sum = 0.0f32;
    let mut buf = [0.0f32; 64];
    let mut off = 0usize;
    while off < n {
        let chunk_n = (n - off).min(buf.len());
        for (i, dst) in buf[..chunk_n].iter_mut().enumerate() {
            let b = (off + i) * 4;
            *dst = f32::from_le_bytes([raw[b], raw[b + 1], raw[b + 2], raw[b + 3]]);
        }
        sum += dot_f32_slice(&buf[..chunk_n], &x[off..off + chunk_n], isa);
        off += chunk_n;
    }
    Ok(sum)
}

fn vec_dot_f16_bytes(raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    let n = x.len();
    ensure!(
        raw.len().is_multiple_of(2) && raw.len() / 2 == n,
        "F16 row byte length {} != {} * 2",
        raw.len(),
        n
    );
    let mut sum = 0.0f32;
    let mut buf = [0.0f32; 64];
    let mut off = 0usize;
    while off < n {
        let chunk_n = (n - off).min(buf.len());
        for (i, dst) in buf[..chunk_n].iter_mut().enumerate() {
            let b = (off + i) * 2;
            *dst = f16_to_f32(u16::from_le_bytes([raw[b], raw[b + 1]]));
        }
        sum += dot_f32_slice(&buf[..chunk_n], &x[off..off + chunk_n], isa);
        off += chunk_n;
    }
    Ok(sum)
}

fn vec_dot_bf16_bytes(raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    let n = x.len();
    ensure!(
        raw.len().is_multiple_of(2) && raw.len() / 2 == n,
        "BF16 row byte length {} != {} * 2",
        raw.len(),
        n
    );
    let mut sum = 0.0f32;
    let mut buf = [0.0f32; 64];
    let mut off = 0usize;
    while off < n {
        let chunk_n = (n - off).min(buf.len());
        for (i, dst) in buf[..chunk_n].iter_mut().enumerate() {
            let b = (off + i) * 2;
            *dst = bf16_to_f32(u16::from_le_bytes([raw[b], raw[b + 1]]));
        }
        sum += dot_f32_slice(&buf[..chunk_n], &x[off..off + chunk_n], isa);
        off += chunk_n;
    }
    Ok(sum)
}

/// Compute the dot product between a single contiguous weight row stored in
/// `qtype` (`raw`) and an `f32` activation vector `x` using runtime-dispatched
/// SIMD (`isa`).
pub fn vec_dot_row_f32(qtype: GgmlType, raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    if super::iq_lowbit::is_iq_lowbit(qtype) {
        return super::iq_lowbit::vec_dot_iq_lowbit_row_f32(qtype, raw, x, isa);
    }
    match qtype {
        GgmlType::F32 => vec_dot_f32_bytes(raw, x, isa),
        GgmlType::F16 => vec_dot_f16_bytes(raw, x, isa),
        GgmlType::Bf16 => vec_dot_bf16_bytes(raw, x, isa),
        GgmlType::Q8_0 => vec_dot_q8_0_f32(raw, x, isa),
        GgmlType::Q4_0 => vec_dot_q4_0_f32(raw, x, isa),
        GgmlType::Q2_0 => vec_dot_q2_0_f32(raw, x, isa),
        GgmlType::Ptq1_0 => vec_dot_ptq1_0_f32_fast(raw, x, isa),
        GgmlType::Q2K => vec_dot_q2_k_f32(raw, x, isa),
        GgmlType::Q3K => vec_dot_q3_k_f32(raw, x, isa),
        GgmlType::Q4K => vec_dot_q4_k_f32(raw, x, isa),
        GgmlType::Q5K => vec_dot_q5_k_f32(raw, x, isa),
        GgmlType::Q6K => vec_dot_q6_k_f32(raw, x, isa),
        GgmlType::Iq4Nl => vec_dot_iq4_nl_f32(raw, x, isa),
        GgmlType::Iq4Xs => vec_dot_iq4_xs_f32(raw, x, isa),
        GgmlType::Iq3S => vec_dot_iq3_s_f32(raw, x, isa),
        other => bail!(
            "unsupported quantization type {} (id {}) for vec_dot_row_f32",
            other.name(),
            other.id()
        ),
    }
}

/// Compute a fast row dot product using pre-quantized [`Q8_0Activation`]
/// integer SIMD kernels for `Q8_0`, `Q4_0`, `Q4_K`, `Q5_K`, `Q6_K`, `IQ4_XS`,
/// and `IQ4_NL`, and fast SIMD `f32` kernels for `F32`, `F16`, `BF16`, `Q2_0`,
/// `PTQ1_0`, `IQ3_S`, `Q3_K`, and `Q2_K`.
pub fn vec_dot_row_q8_0(
    qtype: GgmlType,
    raw: &[u8],
    x_f32: &[f32],
    act_q8: &Q8_0Activation,
    isa: CpuIsa,
) -> Result<f32> {
    if uses_q8_0_activation(qtype) {
        ensure!(
            act_q8.len() == x_f32.len(),
            "Q8_0Activation length {} != f32 activation length {} for {}",
            act_q8.len(),
            x_f32.len(),
            qtype.name()
        );
    }
    match qtype {
        GgmlType::Q8_0 => vec_dot_q8_0_q8_0(raw, act_q8, isa),
        GgmlType::Q4_0 => vec_dot_q4_0_q8_0(raw, act_q8, isa),
        GgmlType::Q4K => vec_dot_q4_k_q8_0(raw, act_q8, isa),
        GgmlType::Q5K => vec_dot_q5_k_q8_0(raw, act_q8, isa),
        GgmlType::Q6K => vec_dot_q6_k_q8_0(raw, act_q8, isa),
        GgmlType::Iq4Nl => vec_dot_iq4_nl_q8_0(raw, act_q8, isa),
        GgmlType::Iq4Xs => vec_dot_iq4_xs_q8_0(raw, act_q8, isa),
        GgmlType::F32
        | GgmlType::F16
        | GgmlType::Bf16
        | GgmlType::Q2_0
        | GgmlType::Ptq1_0
        | GgmlType::Iq3S
        | GgmlType::Q3K
        | GgmlType::Q2K
        | GgmlType::Iq2Xxs
        | GgmlType::Iq2Xs
        | GgmlType::Iq2S
        | GgmlType::Iq3Xxs
        | GgmlType::Iq1S
        | GgmlType::Iq1M => vec_dot_row_f32(qtype, raw, x_f32, isa),
        other => bail!(
            "unsupported quantization type {} (id {}) for vec_dot_row_q8_0",
            other.name(),
            other.id()
        ),
    }
}

// ============================================================================
// 4b. Strata-Inspired 4-Row Shared-Activation (`dot_*_x4`) SIMD Kernels
// ============================================================================

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_4rows_q8_0_q8_0_avx512(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let zero256 = _mm256_setzero_si256();
    let mut b = 0usize;

    // 4-block unrolled 256-bit AVX-512VL+VNNI (`vpdpbusd ymm`): loads 4 activation
    // blocks + 4 scales once and shares them across 4 weight rows with batched
    // F16C scale decode and 4-way horizontal reduction.
    while b + 3 < n_blocks {
        if b + 8 < n_blocks {
            let pf_off = (b + 8) * BYTES_Q8_0;
            for &rp in &rows {
                _mm_prefetch::<_MM_HINT_T0>(rp.add(pf_off) as *const i8);
            }
        }
        let x_ptr = act.quants.as_ptr().add(b * QK_Q8_0);
        let vx0 = _mm256_loadu_si256(x_ptr as *const __m256i);
        let vx1 = _mm256_loadu_si256(x_ptr.add(QK_Q8_0) as *const __m256i);
        let vx2 = _mm256_loadu_si256(x_ptr.add(2 * QK_Q8_0) as *const __m256i);
        let vx3 = _mm256_loadu_si256(x_ptr.add(3 * QK_Q8_0) as *const __m256i);
        let dx4 = _mm_loadu_ps(act.scales.as_ptr().add(b));
        let off0 = b * BYTES_Q8_0;

        for r in 0..4 {
            let rp0 = rows[r].add(off0);
            let rp1 = rp0.add(BYTES_Q8_0);
            let rp2 = rp0.add(2 * BYTES_Q8_0);
            let rp3 = rp0.add(3 * BYTES_Q8_0);

            let p0 = avx512_dot32_s8_vec(
                _mm256_loadu_si256(rp0.add(2) as *const __m256i),
                vx0,
                zero256,
            );
            let p1 = avx512_dot32_s8_vec(
                _mm256_loadu_si256(rp1.add(2) as *const __m256i),
                vx1,
                zero256,
            );
            let p2 = avx512_dot32_s8_vec(
                _mm256_loadu_si256(rp2.add(2) as *const __m256i),
                vx2,
                zero256,
            );
            let p3 = avx512_dot32_s8_vec(
                _mm256_loadu_si256(rp3.add(2) as *const __m256i),
                vx3,
                zero256,
            );

            let isums4 = avx2_hsum_i32_4x8(p0, p1, p2, p3);
            let dw4 = f16x4_to_f32x4_avx512(
                u16::from_le_bytes([*rp0, *rp0.add(1)]),
                u16::from_le_bytes([*rp1, *rp1.add(1)]),
                u16::from_le_bytes([*rp2, *rp2.add(1)]),
                u16::from_le_bytes([*rp3, *rp3.add(1)]),
            );
            let terms = _mm_mul_ps(_mm_mul_ps(dw4, dx4), _mm_cvtepi32_ps(isums4));
            let mut t = [0.0f32; 4];
            _mm_storeu_ps(t.as_mut_ptr(), terms);
            totals[r] += t[0];
            totals[r] += t[1];
            totals[r] += t[2];
            totals[r] += t[3];
        }
        b += 4;
    }
    while b < n_blocks {
        let d_x = *act.scales.get_unchecked(b);
        let vx = _mm256_loadu_si256(act.quants.as_ptr().add(b * QK_Q8_0) as *const __m256i);
        let off = b * BYTES_Q8_0;
        for r in 0..4 {
            let rp = rows[r].add(off);
            let d_w = f16_to_f32_avx512(u16::from_le_bytes([*rp, *rp.add(1)]));
            let vw = _mm256_loadu_si256(rp.add(2) as *const __m256i);
            let isum = avx512_dot32_s8_exact(vw, vx, zero256);
            totals[r] += (d_w * d_x) * (isum as f32);
        }
        b += 1;
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_4rows_q4_0_q8_0_avx512(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask0f_512 = _mm512_set1_epi8(0x0f);
    let zero512 = _mm512_setzero_si512();
    let lane_idx = _mm512_setr_epi32(0, 4, 8, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);
    let mut b = 0usize;

    while b + 3 < n_blocks {
        if b + 8 < n_blocks {
            let pf_off = (b + 8) * BYTES_Q4_0;
            for &rp in &rows {
                _mm_prefetch::<_MM_HINT_T0>(rp.add(pf_off) as *const i8);
            }
        }
        let x_ptr = act.quants.as_ptr().add(b * QK_Q4_0);
        let x01 = _mm512_loadu_si512(x_ptr as *const __m512i);
        let x23 = _mm512_loadu_si512(x_ptr.add(64) as *const __m512i);
        let vx_lo = _mm512_shuffle_i32x4::<0x88>(x01, x23);
        let vx_hi = _mm512_shuffle_i32x4::<0xDD>(x01, x23);
        let bias4 =
            _mm_slli_epi32::<3>(_mm_loadu_si128(act.bsums.as_ptr().add(b) as *const __m128i));
        let dx4 = _mm_loadu_ps(act.scales.as_ptr().add(b));
        let off0 = b * BYTES_Q4_0;

        for r in 0..4 {
            let rp0 = rows[r].add(off0);
            let rp1 = rp0.add(BYTES_Q4_0);
            let rp2 = rp0.add(2 * BYTES_Q4_0);
            let rp3 = rp0.add(3 * BYTES_Q4_0);

            let r01 = _mm256_set_m128i(
                _mm_loadu_si128(rp1.add(2) as *const __m128i),
                _mm_loadu_si128(rp0.add(2) as *const __m128i),
            );
            let r23 = _mm256_set_m128i(
                _mm_loadu_si128(rp3.add(2) as *const __m128i),
                _mm_loadu_si128(rp2.add(2) as *const __m128i),
            );
            let raw64 = _mm512_inserti64x4::<1>(_mm512_castsi256_si512(r01), r23);
            let lo = _mm512_and_si512(raw64, mask0f_512);
            let hi = _mm512_and_si512(_mm512_srli_epi16::<4>(raw64), mask0f_512);

            let p32 = _mm512_dpbusd_epi32(_mm512_dpbusd_epi32(zero512, lo, vx_lo), hi, vx_hi);
            let isums4 = _mm_sub_epi32(avx512_hsum_i32_4x4(p32, lane_idx), bias4);
            let dw4 = f16x4_to_f32x4_avx512(
                u16::from_le_bytes([*rp0, *rp0.add(1)]),
                u16::from_le_bytes([*rp1, *rp1.add(1)]),
                u16::from_le_bytes([*rp2, *rp2.add(1)]),
                u16::from_le_bytes([*rp3, *rp3.add(1)]),
            );
            let terms = _mm_mul_ps(_mm_mul_ps(dw4, dx4), _mm_cvtepi32_ps(isums4));
            let mut t = [0.0f32; 4];
            _mm_storeu_ps(t.as_mut_ptr(), terms);
            totals[r] += t[0];
            totals[r] += t[1];
            totals[r] += t[2];
            totals[r] += t[3];
        }
        b += 4;
    }
    let mask0f_256 = _mm256_set1_epi8(0x0f);
    let zero256 = _mm256_setzero_si256();
    while b < n_blocks {
        let d_x = *act.scales.get_unchecked(b);
        let bias = 8 * *act.bsums.get_unchecked(b);
        let vx = _mm256_loadu_si256(act.quants.as_ptr().add(b * QK_Q4_0) as *const __m256i);
        let off = b * BYTES_Q4_0;
        for r in 0..4 {
            let rp = rows[r].add(off);
            let d_w = f16_to_f32_avx512(u16::from_le_bytes([*rp, *rp.add(1)]));
            let raw128 = _mm_loadu_si128(rp.add(2) as *const __m128i);
            let w_u8 = _mm256_and_si256(
                _mm256_set_m128i(_mm_srli_epi16::<4>(raw128), raw128),
                mask0f_256,
            );
            let p32 = _mm256_dpbusd_epi32(zero256, w_u8, vx);
            let isum = avx2_hsum_i32(p32) - bias;
            totals[r] += (d_w * d_x) * (isum as f32);
        }
        b += 1;
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_4rows_q4_k_q8_0_avx512(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask0f_512 = _mm512_set1_epi8(0x0f);
    let zero512 = _mm512_setzero_si512();

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            let pf_off = (b + 2) * BYTES_Q4_K;
            for &rp in &rows {
                _mm_prefetch::<_MM_HINT_T0>(rp.add(pf_off) as *const i8);
            }
        }
        // Preload and pre-shuffle all 256 activation bytes + 8 scales/bsums ONCE across 4 rows.
        let x_base = act.quants.as_ptr().add(b * QK_Q4_K);
        let x01 = _mm512_loadu_si512(x_base as *const __m512i);
        let x23 = _mm512_loadu_si512(x_base.add(64) as *const __m512i);
        let x45 = _mm512_loadu_si512(x_base.add(128) as *const __m512i);
        let x67 = _mm512_loadu_si512(x_base.add(192) as *const __m512i);
        let vx02 = _mm512_shuffle_i32x4::<0x44>(x01, x23);
        let vx13 = _mm512_shuffle_i32x4::<0xEE>(x01, x23);
        let vx46 = _mm512_shuffle_i32x4::<0x44>(x45, x67);
        let vx57 = _mm512_shuffle_i32x4::<0xEE>(x45, x67);
        let xsc8 = _mm256_loadu_ps(act.scales.as_ptr().add(b * 8));
        let bs8 = _mm256_cvtepi32_ps(_mm256_loadu_si256(
            act.bsums.as_ptr().add(b * 8) as *const __m256i
        ));
        let blk_off = b * BYTES_Q4_K;

        for r in 0..4 {
            let blk = core::slice::from_raw_parts(rows[r].add(blk_off), BYTES_Q4_K);
            let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
            let dmin = f16_to_f32_avx512(u16::from_le_bytes([blk[2], blk[3]]));
            let (sc, mins) = unpack_k4_scales_mins(&blk[4..16]);
            let qs_ptr = blk.as_ptr().add(16);

            let raw01 = _mm512_loadu_si512(qs_ptr as *const __m512i);
            let raw23 = _mm512_loadu_si512(qs_ptr.add(64) as *const __m512i);
            let lo02 = _mm512_and_si512(raw01, mask0f_512);
            let hi13 = _mm512_and_si512(_mm512_srli_epi16::<4>(raw01), mask0f_512);
            let lo46 = _mm512_and_si512(raw23, mask0f_512);
            let hi57 = _mm512_and_si512(_mm512_srli_epi16::<4>(raw23), mask0f_512);

            let p02 = _mm512_dpbusd_epi32(zero512, lo02, vx02);
            let p13 = _mm512_dpbusd_epi32(zero512, hi13, vx13);
            let p46 = _mm512_dpbusd_epi32(zero512, lo46, vx46);
            let p57 = _mm512_dpbusd_epi32(zero512, hi57, vx57);

            let dots03 = avx512_hsum_i32_2zmm_interleaved(p02, p13);
            let dots47 = avx512_hsum_i32_2zmm_interleaved(p46, p57);
            totals[r] = k4_accum_8_preloaded_avx512(
                totals[r], d, dmin, &sc, &mins, dots03, dots47, xsc8, bs8,
            );
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_4rows_q5_k_q8_0_avx512(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask0f_512 = _mm512_set1_epi8(0x0f);
    let bit16_512 = _mm512_set1_epi8(16);
    let zero512 = _mm512_setzero_si512();
    let hm02 = q5k_hbit_pair_mask_zmm(0, 2);
    let hm13 = q5k_hbit_pair_mask_zmm(1, 3);
    let hm46 = q5k_hbit_pair_mask_zmm(4, 6);
    let hm57 = q5k_hbit_pair_mask_zmm(5, 7);

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            let pf_off = (b + 2) * BYTES_Q5_K;
            for &rp in &rows {
                _mm_prefetch::<_MM_HINT_T0>(rp.add(pf_off) as *const i8);
            }
        }
        let x_base = act.quants.as_ptr().add(b * QK_Q5_K);
        let x01 = _mm512_loadu_si512(x_base as *const __m512i);
        let x23 = _mm512_loadu_si512(x_base.add(64) as *const __m512i);
        let x45 = _mm512_loadu_si512(x_base.add(128) as *const __m512i);
        let x67 = _mm512_loadu_si512(x_base.add(192) as *const __m512i);
        let vx02 = _mm512_shuffle_i32x4::<0x44>(x01, x23);
        let vx13 = _mm512_shuffle_i32x4::<0xEE>(x01, x23);
        let vx46 = _mm512_shuffle_i32x4::<0x44>(x45, x67);
        let vx57 = _mm512_shuffle_i32x4::<0xEE>(x45, x67);
        let xsc8 = _mm256_loadu_ps(act.scales.as_ptr().add(b * 8));
        let bs8 = _mm256_cvtepi32_ps(_mm256_loadu_si256(
            act.bsums.as_ptr().add(b * 8) as *const __m256i
        ));
        let blk_off = b * BYTES_Q5_K;

        for r in 0..4 {
            let blk = core::slice::from_raw_parts(rows[r].add(blk_off), BYTES_Q5_K);
            let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
            let dmin = f16_to_f32_avx512(u16::from_le_bytes([blk[2], blk[3]]));
            let (sc, mins) = unpack_k4_scales_mins(&blk[4..16]);
            let hbits512 =
                _mm512_broadcast_i64x4(_mm256_loadu_si256(blk.as_ptr().add(16) as *const __m256i));
            let qs_ptr = blk.as_ptr().add(48);

            let raw01 = _mm512_loadu_si512(qs_ptr as *const __m512i);
            let raw23 = _mm512_loadu_si512(qs_ptr.add(64) as *const __m512i);
            let lo02 = _mm512_and_si512(raw01, mask0f_512);
            let hi13 = _mm512_and_si512(_mm512_srli_epi16::<4>(raw01), mask0f_512);
            let lo46 = _mm512_and_si512(raw23, mask0f_512);
            let hi57 = _mm512_and_si512(_mm512_srli_epi16::<4>(raw23), mask0f_512);

            let q02 =
                _mm512_mask_add_epi8(lo02, _mm512_test_epi8_mask(hbits512, hm02), lo02, bit16_512);
            let q13 =
                _mm512_mask_add_epi8(hi13, _mm512_test_epi8_mask(hbits512, hm13), hi13, bit16_512);
            let q46 =
                _mm512_mask_add_epi8(lo46, _mm512_test_epi8_mask(hbits512, hm46), lo46, bit16_512);
            let q57 =
                _mm512_mask_add_epi8(hi57, _mm512_test_epi8_mask(hbits512, hm57), hi57, bit16_512);

            let p02 = _mm512_dpbusd_epi32(zero512, q02, vx02);
            let p13 = _mm512_dpbusd_epi32(zero512, q13, vx13);
            let p46 = _mm512_dpbusd_epi32(zero512, q46, vx46);
            let p57 = _mm512_dpbusd_epi32(zero512, q57, vx57);

            let dots03 = avx512_hsum_i32_2zmm_interleaved(p02, p13);
            let dots47 = avx512_hsum_i32_2zmm_interleaved(p46, p57);
            totals[r] = k4_accum_8_preloaded_avx512(
                totals[r], d, dmin, &sc, &mins, dots03, dots47, xsc8, bs8,
            );
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_4rows_q6_k_q8_0_avx512(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask0f_512 = _mm512_set1_epi8(0x0f);
    let m3 = _mm256_set1_epi8(0x03);
    let m12 = _mm256_set1_epi8(0x0c);
    let m48 = _mm256_set1_epi8(0x30);
    let m192 = _mm256_set1_epi8(0xc0u8 as i8);
    let zero512 = _mm512_setzero_si512();
    let lane_idx = _mm512_setr_epi32(0, 4, 8, 12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0);

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            let pf_off = (b + 2) * BYTES_Q6_K;
            for &rp in &rows {
                _mm_prefetch::<_MM_HINT_T0>(rp.add(pf_off) as *const i8);
                _mm_prefetch::<_MM_HINT_T0>(rp.add(pf_off + 128) as *const i8);
            }
        }
        // Preload the entire 256-byte activation superblock (4 ZMMs) + bsums + 8 scales
        // ONCE, then stream each row's contiguous 210B superblock sequentially.
        let x_base = act.quants.as_ptr().add(b * QK_Q6_K);
        let x0_01 = _mm512_loadu_si512(x_base as *const __m512i);
        let x0_23 = _mm512_loadu_si512(x_base.add(64) as *const __m512i);
        let x1_01 = _mm512_loadu_si512(x_base.add(128) as *const __m512i);
        let x1_23 = _mm512_loadu_si512(x_base.add(192) as *const __m512i);
        let bs_ptr = act.bsums16.as_ptr().add(b * 16);
        let bs0_01 = _mm_slli_epi32::<5>(_mm_loadu_si128(bs_ptr as *const __m128i));
        let bs0_23 = _mm_slli_epi32::<5>(_mm_loadu_si128(bs_ptr.add(4) as *const __m128i));
        let bs1_01 = _mm_slli_epi32::<5>(_mm_loadu_si128(bs_ptr.add(8) as *const __m128i));
        let bs1_23 = _mm_slli_epi32::<5>(_mm_loadu_si128(bs_ptr.add(12) as *const __m128i));
        let xsc8 = _mm256_loadu_ps(act.scales.as_ptr().add(b * 8));
        let blk_off = b * BYTES_Q6_K;
        let mut ds = [0.0f32; 4];
        _mm_storeu_ps(
            ds.as_mut_ptr(),
            f16x4_to_f32x4_avx512(
                u16::from_le_bytes([*rows[0].add(blk_off + 208), *rows[0].add(blk_off + 209)]),
                u16::from_le_bytes([*rows[1].add(blk_off + 208), *rows[1].add(blk_off + 209)]),
                u16::from_le_bytes([*rows[2].add(blk_off + 208), *rows[2].add(blk_off + 209)]),
                u16::from_le_bytes([*rows[3].add(blk_off + 208), *rows[3].add(blk_off + 209)]),
            ),
        );

        for r in 0..4 {
            let blk_ptr = rows[r].add(blk_off);
            let sc16 = _mm_loadu_si128(blk_ptr.add(192) as *const __m128i);

            // Half 0 (elements 0..128)
            let ql0 = _mm512_loadu_si512(blk_ptr as *const __m512i);
            let qh0 = _mm256_loadu_si256(blk_ptr.add(128) as *const __m256i);
            let h00 = _mm256_slli_epi16::<4>(_mm256_and_si256(qh0, m3));
            let h01 = _mm256_slli_epi16::<2>(_mm256_and_si256(qh0, m12));
            let h02 = _mm256_and_si256(qh0, m48);
            let h03 = _mm256_srli_epi16::<2>(_mm256_and_si256(qh0, m192));
            let q0_01 = _mm512_or_si512(
                _mm512_and_si512(ql0, mask0f_512),
                _mm512_inserti64x4::<1>(_mm512_castsi256_si512(h00), h01),
            );
            let q0_23 = _mm512_or_si512(
                _mm512_and_si512(_mm512_srli_epi16::<4>(ql0), mask0f_512),
                _mm512_inserti64x4::<1>(_mm512_castsi256_si512(h02), h03),
            );
            let p0_01 = _mm512_dpbusd_epi32(zero512, q0_01, x0_01);
            let p0_23 = _mm512_dpbusd_epi32(zero512, q0_23, x0_23);
            let d0_01 = _mm_sub_epi32(avx512_hsum_i32_4x4(p0_01, lane_idx), bs0_01);
            let d0_23 = _mm_sub_epi32(avx512_hsum_i32_4x4(p0_23, lane_idx), bs0_23);
            let gs0 = _mm_hadd_epi32(
                _mm_mullo_epi32(d0_01, _mm_cvtepi8_epi32(sc16)),
                _mm_mullo_epi32(d0_23, _mm_cvtepi8_epi32(_mm_srli_si128::<4>(sc16))),
            );

            // Half 1 (elements 128..256)
            let ql1 = _mm512_loadu_si512(blk_ptr.add(64) as *const __m512i);
            let qh1 = _mm256_loadu_si256(blk_ptr.add(160) as *const __m256i);
            let h10 = _mm256_slli_epi16::<4>(_mm256_and_si256(qh1, m3));
            let h11 = _mm256_slli_epi16::<2>(_mm256_and_si256(qh1, m12));
            let h12 = _mm256_and_si256(qh1, m48);
            let h13 = _mm256_srli_epi16::<2>(_mm256_and_si256(qh1, m192));
            let q1_01 = _mm512_or_si512(
                _mm512_and_si512(ql1, mask0f_512),
                _mm512_inserti64x4::<1>(_mm512_castsi256_si512(h10), h11),
            );
            let q1_23 = _mm512_or_si512(
                _mm512_and_si512(_mm512_srli_epi16::<4>(ql1), mask0f_512),
                _mm512_inserti64x4::<1>(_mm512_castsi256_si512(h12), h13),
            );
            let p1_01 = _mm512_dpbusd_epi32(zero512, q1_01, x1_01);
            let p1_23 = _mm512_dpbusd_epi32(zero512, q1_23, x1_23);
            let d1_01 = _mm_sub_epi32(avx512_hsum_i32_4x4(p1_01, lane_idx), bs1_01);
            let d1_23 = _mm_sub_epi32(avx512_hsum_i32_4x4(p1_23, lane_idx), bs1_23);
            let gs1 = _mm_hadd_epi32(
                _mm_mullo_epi32(d1_01, _mm_cvtepi8_epi32(_mm_srli_si128::<8>(sc16))),
                _mm_mullo_epi32(d1_23, _mm_cvtepi8_epi32(_mm_srli_si128::<12>(sc16))),
            );

            let gs8 = _mm256_cvtepi32_ps(_mm256_set_m128i(gs1, gs0));
            let terms = _mm256_mul_ps(_mm256_mul_ps(_mm256_set1_ps(ds[r]), xsc8), gs8);
            let mut t = [0.0f32; 8];
            _mm256_storeu_ps(t.as_mut_ptr(), terms);
            for &v in &t {
                totals[r] += v;
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_4rows_iq4_nl_q8_0_avx512(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let lut256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(KVALUES_IQ4NL.as_ptr() as *const __m128i));
    let mask0f_256 = _mm256_set1_epi8(0x0f);
    let zero256 = _mm256_setzero_si256();
    let mut b = 0usize;

    while b + 3 < n_blocks {
        if b + 8 < n_blocks {
            let pf_off = (b + 8) * BYTES_IQ4_NL;
            for &rp in &rows {
                _mm_prefetch::<_MM_HINT_T0>(rp.add(pf_off) as *const i8);
            }
        }
        let x_ptr = act.quants.as_ptr().add(b * QK_IQ4_NL);
        let x0 = _mm256_loadu_si256(x_ptr as *const __m256i);
        let x1 = _mm256_loadu_si256(x_ptr.add(32) as *const __m256i);
        let x2 = _mm256_loadu_si256(x_ptr.add(64) as *const __m256i);
        let x3 = _mm256_loadu_si256(x_ptr.add(96) as *const __m256i);
        let vx_lo01 = _mm256_permute2x128_si256::<0x20>(x0, x1);
        let vx_hi01 = _mm256_permute2x128_si256::<0x31>(x0, x1);
        let vx_lo23 = _mm256_permute2x128_si256::<0x20>(x2, x3);
        let vx_hi23 = _mm256_permute2x128_si256::<0x31>(x2, x3);
        let dx4 = _mm_loadu_ps(act.scales.as_ptr().add(b));
        let off0 = b * BYTES_IQ4_NL;

        for r in 0..4 {
            let rp0 = rows[r].add(off0);
            let rp1 = rp0.add(BYTES_IQ4_NL);
            let rp2 = rp0.add(2 * BYTES_IQ4_NL);
            let rp3 = rp0.add(3 * BYTES_IQ4_NL);

            let raw01 = _mm256_set_m128i(
                _mm_loadu_si128(rp1.add(2) as *const __m128i),
                _mm_loadu_si128(rp0.add(2) as *const __m128i),
            );
            let raw23 = _mm256_set_m128i(
                _mm_loadu_si128(rp3.add(2) as *const __m128i),
                _mm_loadu_si128(rp2.add(2) as *const __m128i),
            );

            let w_lo01 = _mm256_shuffle_epi8(lut256, _mm256_and_si256(raw01, mask0f_256));
            let w_hi01 = _mm256_shuffle_epi8(
                lut256,
                _mm256_and_si256(_mm256_srli_epi16::<4>(raw01), mask0f_256),
            );
            let p01 = _mm256_dpbusd_epi32(
                _mm256_dpbusd_epi32(
                    zero256,
                    _mm256_abs_epi8(w_lo01),
                    _mm256_sign_epi8(vx_lo01, w_lo01),
                ),
                _mm256_abs_epi8(w_hi01),
                _mm256_sign_epi8(vx_hi01, w_hi01),
            );

            let w_lo23 = _mm256_shuffle_epi8(lut256, _mm256_and_si256(raw23, mask0f_256));
            let w_hi23 = _mm256_shuffle_epi8(
                lut256,
                _mm256_and_si256(_mm256_srli_epi16::<4>(raw23), mask0f_256),
            );
            let p23 = _mm256_dpbusd_epi32(
                _mm256_dpbusd_epi32(
                    zero256,
                    _mm256_abs_epi8(w_lo23),
                    _mm256_sign_epi8(vx_lo23, w_lo23),
                ),
                _mm256_abs_epi8(w_hi23),
                _mm256_sign_epi8(vx_hi23, w_hi23),
            );

            let isums4 = avx2_hsum_i32_2ymm_4x4(p01, p23);
            let dw4 = f16x4_to_f32x4_avx512(
                u16::from_le_bytes([*rp0, *rp0.add(1)]),
                u16::from_le_bytes([*rp1, *rp1.add(1)]),
                u16::from_le_bytes([*rp2, *rp2.add(1)]),
                u16::from_le_bytes([*rp3, *rp3.add(1)]),
            );
            let terms = _mm_mul_ps(_mm_mul_ps(dw4, dx4), _mm_cvtepi32_ps(isums4));
            let mut t = [0.0f32; 4];
            _mm_storeu_ps(t.as_mut_ptr(), terms);
            totals[r] += t[0];
            totals[r] += t[1];
            totals[r] += t[2];
            totals[r] += t[3];
        }
        b += 4;
    }
    while b < n_blocks {
        let d_x = *act.scales.get_unchecked(b);
        let vx = _mm256_loadu_si256(act.quants.as_ptr().add(b * QK_IQ4_NL) as *const __m256i);
        let off = b * BYTES_IQ4_NL;
        for r in 0..4 {
            let rp = rows[r].add(off);
            let d_w = f16_to_f32_avx512(u16::from_le_bytes([*rp, *rp.add(1)]));
            let raw128 = _mm_loadu_si128(rp.add(2) as *const __m128i);
            let idx = _mm256_and_si256(
                _mm256_set_m128i(_mm_srli_epi16::<4>(raw128), raw128),
                mask0f_256,
            );
            let vw = _mm256_shuffle_epi8(lut256, idx);
            let isum = avx512_dot32_s8_exact(vw, vx, zero256);
            totals[r] += (d_w * d_x) * (isum as f32);
        }
        b += 1;
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_4rows_iq4_xs_q8_0_avx512(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let lut256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(KVALUES_IQ4NL.as_ptr() as *const __m128i));
    let mask0f_256 = _mm256_set1_epi8(0x0f);
    let zero256 = _mm256_setzero_si256();

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            let pf_off = (b + 2) * BYTES_IQ4_XS;
            for &rp in &rows {
                _mm_prefetch::<_MM_HINT_T0>(rp.add(pf_off) as *const i8);
                _mm_prefetch::<_MM_HINT_T0>(rp.add(pf_off + 64) as *const i8);
            }
        }
        // Preload and pre-shuffle all 256 activation bytes (8 YMMs) + 8 scales ONCE across 4 rows.
        let x_base = act.quants.as_ptr().add(b * QK_IQ4_XS);
        let mut vx_lo = [zero256; 4];
        let mut vx_hi = [zero256; 4];
        for pair in 0..4 {
            let xp = x_base.add(pair * 64);
            let x0 = _mm256_loadu_si256(xp as *const __m256i);
            let x1 = _mm256_loadu_si256(xp.add(32) as *const __m256i);
            vx_lo[pair] = _mm256_permute2x128_si256::<0x20>(x0, x1);
            vx_hi[pair] = _mm256_permute2x128_si256::<0x31>(x0, x1);
        }
        let dx8 = _mm256_loadu_ps(act.scales.as_ptr().add(b * 8));
        let blk_off = b * BYTES_IQ4_XS;

        for r in 0..4 {
            let blk = core::slice::from_raw_parts(rows[r].add(blk_off), BYTES_IQ4_XS);
            let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
            let scales_h = u16::from_le_bytes([blk[2], blk[3]]);
            let scales_l = &blk[4..8];
            let qs_ptr = blk.as_ptr().add(8);

            let mut p = [zero256; 4];
            for pair in 0..4 {
                let raw = _mm256_loadu_si256(qs_ptr.add(pair * 32) as *const __m256i);
                let w_lo = _mm256_shuffle_epi8(lut256, _mm256_and_si256(raw, mask0f_256));
                let w_hi = _mm256_shuffle_epi8(
                    lut256,
                    _mm256_and_si256(_mm256_srli_epi16::<4>(raw), mask0f_256),
                );
                p[pair] = _mm256_dpbusd_epi32(
                    _mm256_dpbusd_epi32(
                        zero256,
                        _mm256_abs_epi8(w_lo),
                        _mm256_sign_epi8(vx_lo[pair], w_lo),
                    ),
                    _mm256_abs_epi8(w_hi),
                    _mm256_sign_epi8(vx_hi[pair], w_hi),
                );
            }

            let isums03 = avx2_hsum_i32_2ymm_4x4(p[0], p[1]);
            let isums47 = avx2_hsum_i32_2ymm_4x4(p[2], p[3]);
            let isums8 = _mm256_cvtepi32_ps(_mm256_set_m128i(isums47, isums03));

            let ls8 = _mm256_setr_epi32(
                i32::from(u16::from(scales_l[0] & 0x0f) | ((scales_h & 3) << 4)) - 32,
                i32::from(u16::from(scales_l[0] >> 4) | (((scales_h >> 2) & 3) << 4)) - 32,
                i32::from(u16::from(scales_l[1] & 0x0f) | (((scales_h >> 4) & 3) << 4)) - 32,
                i32::from(u16::from(scales_l[1] >> 4) | (((scales_h >> 6) & 3) << 4)) - 32,
                i32::from(u16::from(scales_l[2] & 0x0f) | (((scales_h >> 8) & 3) << 4)) - 32,
                i32::from(u16::from(scales_l[2] >> 4) | (((scales_h >> 10) & 3) << 4)) - 32,
                i32::from(u16::from(scales_l[3] & 0x0f) | (((scales_h >> 12) & 3) << 4)) - 32,
                i32::from(u16::from(scales_l[3] >> 4) | (((scales_h >> 14) & 3) << 4)) - 32,
            );
            let dl8 = _mm256_mul_ps(_mm256_set1_ps(d), _mm256_cvtepi32_ps(ls8));
            let terms = _mm256_mul_ps(_mm256_mul_ps(dl8, dx8), isums8);
            let mut t = [0.0f32; 8];
            _mm256_storeu_ps(t.as_mut_ptr(), terms);
            for &v in &t {
                totals[r] += v;
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_4rows_ptq1_0_f32_avx512(
    w_4rows: &[u8],
    row_bytes: usize,
    x: &[f32],
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut vtotals = [
        _mm512_setzero_ps(),
        _mm512_setzero_ps(),
        _mm512_setzero_ps(),
        _mm512_setzero_ps(),
    ];
    let mask_ff_256 = _mm256_set1_epi16(0x00ff);
    let mask_ff_128 = _mm_set1_epi16(0x00ff);
    let one_i32_512 = _mm512_set1_epi32(1);
    let mut x_ptr = x.as_ptr();

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            let pf_off = (b + 2) * BYTES_PTQ1_0;
            for &rp in &rows {
                _mm_prefetch::<_MM_HINT_T0>(rp.add(pf_off) as *const i8);
            }
        }
        // Load all 128 f32 activations (8 ZMM registers) ONCE and share across 4 weight rows.
        let xv = [
            _mm512_loadu_ps(x_ptr),
            _mm512_loadu_ps(x_ptr.add(16)),
            _mm512_loadu_ps(x_ptr.add(32)),
            _mm512_loadu_ps(x_ptr.add(48)),
            _mm512_loadu_ps(x_ptr.add(64)),
            _mm512_loadu_ps(x_ptr.add(80)),
            _mm512_loadu_ps(x_ptr.add(96)),
            _mm512_loadu_ps(x_ptr.add(112)),
        ];
        let blk_off = b * BYTES_PTQ1_0;
        for r in 0..4 {
            vtotals[r] = ptq1_0_block_accum_avx512(
                rows[r].add(blk_off),
                &xv,
                vtotals[r],
                mask_ff_256,
                mask_ff_128,
                one_i32_512,
            );
        }
        x_ptr = x_ptr.add(QK_PTQ1_0);
    }
    [
        _mm512_reduce_add_ps(vtotals[0]),
        _mm512_reduce_add_ps(vtotals[1]),
        _mm512_reduce_add_ps(vtotals[2]),
        _mm512_reduce_add_ps(vtotals[3]),
    ]
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_4rows_q8_0_q8_0_avx2(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let ones = _mm256_set1_epi16(1);
    for b in 0..n_blocks {
        let d_x = *act.scales.get_unchecked(b);
        let vx = _mm256_loadu_si256(act.quants.as_ptr().add(b * QK_Q8_0) as *const __m256i);
        let off = b * BYTES_Q8_0;
        for r in 0..4 {
            let rp = rows[r].add(off);
            let d_w = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let vw = _mm256_loadu_si256(rp.add(2) as *const __m256i);
            let isum = avx2_dot32_s8_exact(vw, vx, ones);
            totals[r] += (d_w * d_x) * (isum as f32);
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_4rows_q4_0_q8_0_avx2(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask128 = _mm_set1_epi8(0x0f);
    let ones = _mm256_set1_epi16(1);
    for b in 0..n_blocks {
        let d_x = *act.scales.get_unchecked(b);
        let bias = 8 * *act.bsums.get_unchecked(b);
        let vx = _mm256_loadu_si256(act.quants.as_ptr().add(b * QK_Q4_0) as *const __m256i);
        let off = b * BYTES_Q4_0;
        for r in 0..4 {
            let rp = rows[r].add(off);
            let d_w = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let raw128 = _mm_loadu_si128(rp.add(2) as *const __m128i);
            let lo128 = _mm_and_si128(raw128, mask128);
            let hi128 = _mm_and_si128(_mm_srli_epi16::<4>(raw128), mask128);
            let w_u8 = _mm256_set_m128i(hi128, lo128);
            let p16 = _mm256_maddubs_epi16(w_u8, vx);
            let p32 = _mm256_madd_epi16(p16, ones);
            let isum = avx2_hsum_i32(p32) - bias;
            totals[r] += (d_w * d_x) * (isum as f32);
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_4rows_q4_k_q8_0_avx2(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask0f = _mm256_set1_epi8(0x0f);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q4_K;
        let mut ds = [0.0f32; 4];
        let mut dmins = [0.0f32; 4];
        let mut scs = [[0u8; 8]; 4];
        let mut mins = [[0u8; 8]; 4];
        for r in 0..4 {
            let blk = core::slice::from_raw_parts(rows[r].add(blk_off), BYTES_Q4_K);
            ds[r] = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
            dmins[r] = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
            let (s, m) = unpack_k4_scales_mins(&blk[4..16]);
            scs[r] = s;
            mins[r] = m;
        }
        for chunk in 0..4 {
            let is = chunk * 2;
            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let vx0 = _mm256_loadu_si256(act.quants.as_ptr().add(ab0 * 32) as *const __m256i);
            let vx1 = _mm256_loadu_si256(act.quants.as_ptr().add(ab1 * 32) as *const __m256i);
            let sc_x0 = *act.scales.get_unchecked(ab0);
            let sc_x1 = *act.scales.get_unchecked(ab1);
            let bs0 = *act.bsums.get_unchecked(ab0) as f32;
            let bs1 = *act.bsums.get_unchecked(ab1) as f32;
            let q_off = blk_off + 16 + chunk * 32;

            for r in 0..4 {
                let raw = _mm256_loadu_si256(rows[r].add(q_off) as *const __m256i);
                let lo = _mm256_and_si256(raw, mask0f);
                let hi = _mm256_and_si256(_mm256_srli_epi16::<4>(raw), mask0f);
                let dot0 = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(lo, vx0), ones));
                let dot1 = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(hi, vx1), ones));
                totals[r] += sc_x0
                    * (ds[r] * f32::from(scs[r][is]) * (dot0 as f32)
                        - dmins[r] * f32::from(mins[r][is]) * bs0);
                totals[r] += sc_x1
                    * (ds[r] * f32::from(scs[r][is + 1]) * (dot1 as f32)
                        - dmins[r] * f32::from(mins[r][is + 1]) * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_4rows_q5_k_q8_0_avx2(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask0f = _mm256_set1_epi8(0x0f);
    let bit16 = _mm256_set1_epi8(16);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q5_K;
        let mut ds = [0.0f32; 4];
        let mut dmins = [0.0f32; 4];
        let mut scs = [[0u8; 8]; 4];
        let mut mins = [[0u8; 8]; 4];
        let mut vqhs = [_mm256_setzero_si256(); 4];
        for r in 0..4 {
            let blk = core::slice::from_raw_parts(rows[r].add(blk_off), BYTES_Q5_K);
            ds[r] = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
            dmins[r] = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
            let (s, m) = unpack_k4_scales_mins(&blk[4..16]);
            scs[r] = s;
            mins[r] = m;
            vqhs[r] = _mm256_loadu_si256(blk.as_ptr().add(16) as *const __m256i);
        }
        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = _mm256_set1_epi8((1u8 << (2 * chunk)) as i8);
            let u2 = _mm256_set1_epi8((1u8 << (2 * chunk + 1)) as i8);
            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let vx0 = _mm256_loadu_si256(act.quants.as_ptr().add(ab0 * 32) as *const __m256i);
            let vx1 = _mm256_loadu_si256(act.quants.as_ptr().add(ab1 * 32) as *const __m256i);
            let sc_x0 = *act.scales.get_unchecked(ab0);
            let sc_x1 = *act.scales.get_unchecked(ab1);
            let bs0 = *act.bsums.get_unchecked(ab0) as f32;
            let bs1 = *act.bsums.get_unchecked(ab1) as f32;
            let q_off = blk_off + 48 + chunk * 32;

            for r in 0..4 {
                let raw = _mm256_loadu_si256(rows[r].add(q_off) as *const __m256i);
                let h1 =
                    _mm256_and_si256(_mm256_cmpeq_epi8(_mm256_and_si256(vqhs[r], u1), u1), bit16);
                let h2 =
                    _mm256_and_si256(_mm256_cmpeq_epi8(_mm256_and_si256(vqhs[r], u2), u2), bit16);
                let lo = _mm256_or_si256(_mm256_and_si256(raw, mask0f), h1);
                let hi = _mm256_or_si256(_mm256_and_si256(_mm256_srli_epi16::<4>(raw), mask0f), h2);
                let dot0 = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(lo, vx0), ones));
                let dot1 = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(hi, vx1), ones));
                totals[r] += sc_x0
                    * (ds[r] * f32::from(scs[r][is]) * (dot0 as f32)
                        - dmins[r] * f32::from(mins[r][is]) * bs0);
                totals[r] += sc_x1
                    * (ds[r] * f32::from(scs[r][is + 1]) * (dot1 as f32)
                        - dmins[r] * f32::from(mins[r][is + 1]) * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_4rows_q6_k_q8_0_avx2(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask0f = _mm256_set1_epi8(0x0f);
    let mask03 = _mm256_set1_epi8(0x03);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q6_K;
        let ds = [
            f16_to_f32(u16::from_le_bytes([
                *rows[0].add(blk_off + 208),
                *rows[0].add(blk_off + 209),
            ])),
            f16_to_f32(u16::from_le_bytes([
                *rows[1].add(blk_off + 208),
                *rows[1].add(blk_off + 209),
            ])),
            f16_to_f32(u16::from_le_bytes([
                *rows[2].add(blk_off + 208),
                *rows[2].add(blk_off + 209),
            ])),
            f16_to_f32(u16::from_le_bytes([
                *rows[3].add(blk_off + 208),
                *rows[3].add(blk_off + 209),
            ])),
        ];

        for half in 0..2 {
            let base_ab = b * 8 + half * 4;
            let x_half = act.quants.as_ptr().add(base_ab * 32);
            let vxs = [
                _mm256_loadu_si256(x_half as *const __m256i),
                _mm256_loadu_si256(x_half.add(32) as *const __m256i),
                _mm256_loadu_si256(x_half.add(64) as *const __m256i),
                _mm256_loadu_si256(x_half.add(96) as *const __m256i),
            ];
            let act_sc = act.scales.get_unchecked(base_ab..base_ab + 4);
            let act_bs16 = act.bsums16.get_unchecked(base_ab * 2..base_ab * 2 + 8);

            for r in 0..4 {
                let blk_ptr = rows[r].add(blk_off);
                let ql_ptr = blk_ptr.add(half * 64);
                let qh_ptr = blk_ptr.add(128 + half * 32);
                let sc = core::slice::from_raw_parts(blk_ptr.add(192 + half * 8), 8);

                let ql0 = _mm256_loadu_si256(ql_ptr as *const __m256i);
                let ql32 = _mm256_loadu_si256(ql_ptr.add(32) as *const __m256i);
                let qh_v = _mm256_loadu_si256(qh_ptr as *const __m256i);

                let h0 = _mm256_slli_epi16::<4>(_mm256_and_si256(qh_v, mask03));
                let h1 =
                    _mm256_slli_epi16::<4>(_mm256_and_si256(_mm256_srli_epi16::<2>(qh_v), mask03));
                let h2 =
                    _mm256_slli_epi16::<4>(_mm256_and_si256(_mm256_srli_epi16::<4>(qh_v), mask03));
                let h3 =
                    _mm256_slli_epi16::<4>(_mm256_and_si256(_mm256_srli_epi16::<6>(qh_v), mask03));

                let qs_u8 = [
                    _mm256_or_si256(_mm256_and_si256(ql0, mask0f), h0),
                    _mm256_or_si256(_mm256_and_si256(ql32, mask0f), h1),
                    _mm256_or_si256(_mm256_and_si256(_mm256_srli_epi16::<4>(ql0), mask0f), h2),
                    _mm256_or_si256(_mm256_and_si256(_mm256_srli_epi16::<4>(ql32), mask0f), h3),
                ];

                let d = ds[r];
                for g in 0..4 {
                    let p32 = _mm256_madd_epi16(_mm256_maddubs_epi16(qs_u8[g], vxs[g]), ones);
                    let raw0 = avx2_hsum_i32_128(_mm256_castsi256_si128(p32));
                    let raw1 = avx2_hsum_i32_128(_mm256_extracti128_si256::<1>(p32));
                    let dot0 = raw0 - 32 * act_bs16[g * 2];
                    let dot1 = raw1 - 32 * act_bs16[g * 2 + 1];
                    let gs =
                        i32::from(sc[g * 2] as i8) * dot0 + i32::from(sc[g * 2 + 1] as i8) * dot1;
                    totals[r] += d * act_sc[g] * (gs as f32);
                }
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_4rows_iq4_nl_q8_0_avx2(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let lut256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(KVALUES_IQ4NL.as_ptr() as *const __m128i));
    let mask128 = _mm_set1_epi8(0x0f);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let d_x = *act.scales.get_unchecked(b);
        let vx = _mm256_loadu_si256(act.quants.as_ptr().add(b * QK_IQ4_NL) as *const __m256i);
        let off = b * BYTES_IQ4_NL;
        for r in 0..4 {
            let rp = rows[r].add(off);
            let d_w = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let raw128 = _mm_loadu_si128(rp.add(2) as *const __m128i);
            let lo128 = _mm_and_si128(raw128, mask128);
            let hi128 = _mm_and_si128(_mm_srli_epi16::<4>(raw128), mask128);
            let idx = _mm256_set_m128i(hi128, lo128);
            let vw = _mm256_shuffle_epi8(lut256, idx);
            let isum = avx2_dot32_s8_exact(vw, vx, ones);
            totals[r] += (d_w * d_x) * (isum as f32);
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_4rows_iq4_xs_q8_0_avx2(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let lut256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(KVALUES_IQ4NL.as_ptr() as *const __m128i));
    let mask128 = _mm_set1_epi8(0x0f);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_IQ4_XS;
        let mut ds = [0.0f32; 4];
        let mut shs = [0u16; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            shs[r] = u16::from_le_bytes([*rp.add(2), *rp.add(3)]);
        }
        for ib in 0..8 {
            let ab = b * 8 + ib;
            let d_x = *act.scales.get_unchecked(ab);
            let vx = _mm256_loadu_si256(act.quants.as_ptr().add(ab * 32) as *const __m256i);
            for r in 0..4 {
                let rp = rows[r].add(blk_off);
                let sl = *rp.add(4 + ib / 2);
                let ls =
                    (u16::from((sl >> (4 * (ib % 2))) & 0x0f)) | (((shs[r] >> (2 * ib)) & 3) << 4);
                let dl = ds[r] * (i32::from(ls) - 32) as f32;
                let raw128 = _mm_loadu_si128(rp.add(8 + ib * 16) as *const __m128i);
                let lo128 = _mm_and_si128(raw128, mask128);
                let hi128 = _mm_and_si128(_mm_srli_epi16::<4>(raw128), mask128);
                let idx = _mm256_set_m128i(hi128, lo128);
                let vw = _mm256_shuffle_epi8(lut256, idx);
                let isum = avx2_dot32_s8_exact(vw, vx, ones);
                totals[r] += (dl * d_x) * (isum as f32);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn vec_dot_4rows_ptq1_0_f32_avx2(
    w_4rows: &[u8],
    row_bytes: usize,
    x: &[f32],
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::x86_64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask_ff = _mm256_set1_epi16(0x00ff);
    let mask_ff_128 = _mm_set1_epi16(0x00ff);
    let one_i32 = _mm256_set1_epi32(1);
    let mut x_ptr = x.as_ptr();

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            let pf_off = (b + 2) * BYTES_PTQ1_0;
            for &rp in &rows {
                _mm_prefetch::<_MM_HINT_T0>(rp.add(pf_off) as *const i8);
            }
        }
        let blk_off = b * BYTES_PTQ1_0;
        for r in 0..4 {
            totals[r] +=
                ptq1_0_block_avx2(rows[r].add(blk_off), x_ptr, mask_ff, mask_ff_128, one_i32);
        }
        x_ptr = x_ptr.add(QK_PTQ1_0);
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_4rows_q8_0_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let zero = vdupq_n_s32(0);
    for b in 0..n_blocks {
        let d_x = *act.scales.get_unchecked(b);
        let xp = act.quants.as_ptr().add(b * QK_Q8_0);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let off = b * BYTES_Q8_0;
        for r in 0..4 {
            let rp = rows[r].add(off);
            let d_w = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let qs = rp.add(2) as *const i8;
            let acc = neon_sdot_s32(
                neon_sdot_s32(zero, vld1q_s8(qs), x0),
                vld1q_s8(qs.add(16)),
                x1,
            );
            totals[r] += (d_w * d_x) * (vaddvq_s32(acc) as f32);
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_4rows_q8_0_q8_0_neon(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    for b in 0..n_blocks {
        let d_x = *act.scales.get_unchecked(b);
        let xp = act.quants.as_ptr().add(b * QK_Q8_0);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let off = b * BYTES_Q8_0;
        for r in 0..4 {
            let rp = rows[r].add(off);
            let d_w = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let qs = rp.add(2) as *const i8;
            let isum = neon_dot32_s8_vmull(vld1q_s8(qs), vld1q_s8(qs.add(16)), x0, x1);
            totals[r] += (d_w * d_x) * (isum as f32);
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_4rows_q4_0_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask = vdupq_n_u8(0x0f);
    let eight = vdupq_n_s8(8);
    let zero = vdupq_n_s32(0);
    for b in 0..n_blocks {
        let d_x = *act.scales.get_unchecked(b);
        let xp = act.quants.as_ptr().add(b * QK_Q4_0);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let off = b * BYTES_Q4_0;
        for r in 0..4 {
            let rp = rows[r].add(off);
            let d_w = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let raw = vld1q_u8(rp.add(2));
            let lo = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask)), eight);
            let hi = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight);
            let acc = neon_sdot_s32(neon_sdot_s32(zero, lo, x0), hi, x1);
            totals[r] += (d_w * d_x) * (vaddvq_s32(acc) as f32);
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_4rows_q4_0_q8_0_neon(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask = vdupq_n_u8(0x0f);
    let eight = vdupq_n_s8(8);
    for b in 0..n_blocks {
        let d_x = *act.scales.get_unchecked(b);
        let xp = act.quants.as_ptr().add(b * QK_Q4_0);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let off = b * BYTES_Q4_0;
        for r in 0..4 {
            let rp = rows[r].add(off);
            let d_w = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let raw = vld1q_u8(rp.add(2));
            let lo = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask)), eight);
            let hi = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight);
            let isum = neon_dot32_s8_vmull(lo, hi, x0, x1);
            totals[r] += (d_w * d_x) * (isum as f32);
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_4rows_q4_k_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask = vdupq_n_u8(0x0f);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q4_K;
        let mut ds = [0.0f32; 4];
        let mut dmins = [0.0f32; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            dmins[r] = f16_to_f32(u16::from_le_bytes([*rp.add(2), *rp.add(3)]));
        }
        for chunk in 0..4 {
            let is = chunk * 2;
            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let x0_ptr = act.quants.as_ptr().add(ab0 * 32);
            let x1_ptr = act.quants.as_ptr().add(ab1 * 32);
            let x0_lo = vld1q_s8(x0_ptr);
            let x0_hi = vld1q_s8(x0_ptr.add(16));
            let x1_lo = vld1q_s8(x1_ptr);
            let x1_hi = vld1q_s8(x1_ptr.add(16));
            let sc_x0 = *act.scales.get_unchecked(ab0);
            let sc_x1 = *act.scales.get_unchecked(ab1);
            let bs0 = *act.bsums.get_unchecked(ab0) as f32;
            let bs1 = *act.bsums.get_unchecked(ab1) as f32;

            for r in 0..4 {
                let rp = rows[r].add(blk_off);
                let scales = core::slice::from_raw_parts(rp.add(4), 12);
                let (sc1, m1) = get_scale_min_k4(is, scales);
                let (sc2, m2) = get_scale_min_k4(is + 1, scales);
                let qp = rp.add(16 + chunk * 32);
                let raw0 = vld1q_u8(qp);
                let raw1 = vld1q_u8(qp.add(16));

                let lo0 = vreinterpretq_s8_u8(vandq_u8(raw0, mask));
                let lo1 = vreinterpretq_s8_u8(vandq_u8(raw1, mask));
                let hi0 = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0));
                let hi1 = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1));

                let dot0 = vaddvq_s32(neon_sdot_s32(neon_sdot_s32(zero, lo0, x0_lo), lo1, x0_hi));
                let dot1 = vaddvq_s32(neon_sdot_s32(neon_sdot_s32(zero, hi0, x1_lo), hi1, x1_hi));

                totals[r] += sc_x0
                    * (ds[r] * f32::from(sc1) * (dot0 as f32) - dmins[r] * f32::from(m1) * bs0);
                totals[r] += sc_x1
                    * (ds[r] * f32::from(sc2) * (dot1 as f32) - dmins[r] * f32::from(m2) * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_4rows_q4_k_q8_0_neon(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q4_K;
        let mut ds = [0.0f32; 4];
        let mut dmins = [0.0f32; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            dmins[r] = f16_to_f32(u16::from_le_bytes([*rp.add(2), *rp.add(3)]));
        }
        for chunk in 0..4 {
            let is = chunk * 2;
            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let x0_ptr = act.quants.as_ptr().add(ab0 * 32);
            let x1_ptr = act.quants.as_ptr().add(ab1 * 32);
            let x0_lo = vld1q_s8(x0_ptr);
            let x0_hi = vld1q_s8(x0_ptr.add(16));
            let x1_lo = vld1q_s8(x1_ptr);
            let x1_hi = vld1q_s8(x1_ptr.add(16));
            let sc_x0 = *act.scales.get_unchecked(ab0);
            let sc_x1 = *act.scales.get_unchecked(ab1);
            let bs0 = *act.bsums.get_unchecked(ab0) as f32;
            let bs1 = *act.bsums.get_unchecked(ab1) as f32;

            for r in 0..4 {
                let rp = rows[r].add(blk_off);
                let scales = core::slice::from_raw_parts(rp.add(4), 12);
                let (sc1, m1) = get_scale_min_k4(is, scales);
                let (sc2, m2) = get_scale_min_k4(is + 1, scales);
                let qp = rp.add(16 + chunk * 32);
                let raw0 = vld1q_u8(qp);
                let raw1 = vld1q_u8(qp.add(16));

                let lo0 = vreinterpretq_s8_u8(vandq_u8(raw0, mask));
                let lo1 = vreinterpretq_s8_u8(vandq_u8(raw1, mask));
                let hi0 = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0));
                let hi1 = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1));

                let dot0 = neon_dot32_s8_vmull(lo0, lo1, x0_lo, x0_hi);
                let dot1 = neon_dot32_s8_vmull(hi0, hi1, x1_lo, x1_hi);

                totals[r] += sc_x0
                    * (ds[r] * f32::from(sc1) * (dot0 as f32) - dmins[r] * f32::from(m1) * bs0);
                totals[r] += sc_x1
                    * (ds[r] * f32::from(sc2) * (dot1 as f32) - dmins[r] * f32::from(m2) * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_4rows_q5_k_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask0f = vdupq_n_u8(0x0f);
    let bit16 = vdupq_n_u8(16);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q5_K;
        let mut ds = [0.0f32; 4];
        let mut dmins = [0.0f32; 4];
        let mut qh0s = [vdupq_n_u8(0); 4];
        let mut qh1s = [vdupq_n_u8(0); 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            dmins[r] = f16_to_f32(u16::from_le_bytes([*rp.add(2), *rp.add(3)]));
            qh0s[r] = vld1q_u8(rp.add(16));
            qh1s[r] = vld1q_u8(rp.add(32));
        }
        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = vdupq_n_u8(1u8 << (2 * chunk));
            let u2 = vdupq_n_u8(1u8 << (2 * chunk + 1));
            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let x0_ptr = act.quants.as_ptr().add(ab0 * 32);
            let x1_ptr = act.quants.as_ptr().add(ab1 * 32);
            let x0_lo = vld1q_s8(x0_ptr);
            let x0_hi = vld1q_s8(x0_ptr.add(16));
            let x1_lo = vld1q_s8(x1_ptr);
            let x1_hi = vld1q_s8(x1_ptr.add(16));
            let sc_x0 = *act.scales.get_unchecked(ab0);
            let sc_x1 = *act.scales.get_unchecked(ab1);
            let bs0 = *act.bsums.get_unchecked(ab0) as f32;
            let bs1 = *act.bsums.get_unchecked(ab1) as f32;

            for r in 0..4 {
                let rp = rows[r].add(blk_off);
                let scales = core::slice::from_raw_parts(rp.add(4), 12);
                let (sc1, m1) = get_scale_min_k4(is, scales);
                let (sc2, m2) = get_scale_min_k4(is + 1, scales);
                let qp = rp.add(48 + chunk * 32);
                let raw0 = vld1q_u8(qp);
                let raw1 = vld1q_u8(qp.add(16));

                let lo0 = vreinterpretq_s8_u8(vorrq_u8(
                    vandq_u8(raw0, mask0f),
                    vandq_u8(vtstq_u8(qh0s[r], u1), bit16),
                ));
                let lo1 = vreinterpretq_s8_u8(vorrq_u8(
                    vandq_u8(raw1, mask0f),
                    vandq_u8(vtstq_u8(qh1s[r], u1), bit16),
                ));
                let hi0 = vreinterpretq_s8_u8(vorrq_u8(
                    vshrq_n_u8::<4>(raw0),
                    vandq_u8(vtstq_u8(qh0s[r], u2), bit16),
                ));
                let hi1 = vreinterpretq_s8_u8(vorrq_u8(
                    vshrq_n_u8::<4>(raw1),
                    vandq_u8(vtstq_u8(qh1s[r], u2), bit16),
                ));

                let dot0 = vaddvq_s32(neon_sdot_s32(neon_sdot_s32(zero, lo0, x0_lo), lo1, x0_hi));
                let dot1 = vaddvq_s32(neon_sdot_s32(neon_sdot_s32(zero, hi0, x1_lo), hi1, x1_hi));

                totals[r] += sc_x0
                    * (ds[r] * f32::from(sc1) * (dot0 as f32) - dmins[r] * f32::from(m1) * bs0);
                totals[r] += sc_x1
                    * (ds[r] * f32::from(sc2) * (dot1 as f32) - dmins[r] * f32::from(m2) * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_4rows_q5_k_q8_0_neon(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask0f = vdupq_n_u8(0x0f);
    let bit16 = vdupq_n_u8(16);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q5_K;
        let mut ds = [0.0f32; 4];
        let mut dmins = [0.0f32; 4];
        let mut qh0s = [vdupq_n_u8(0); 4];
        let mut qh1s = [vdupq_n_u8(0); 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            dmins[r] = f16_to_f32(u16::from_le_bytes([*rp.add(2), *rp.add(3)]));
            qh0s[r] = vld1q_u8(rp.add(16));
            qh1s[r] = vld1q_u8(rp.add(32));
        }
        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = vdupq_n_u8(1u8 << (2 * chunk));
            let u2 = vdupq_n_u8(1u8 << (2 * chunk + 1));
            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let x0_ptr = act.quants.as_ptr().add(ab0 * 32);
            let x1_ptr = act.quants.as_ptr().add(ab1 * 32);
            let x0_lo = vld1q_s8(x0_ptr);
            let x0_hi = vld1q_s8(x0_ptr.add(16));
            let x1_lo = vld1q_s8(x1_ptr);
            let x1_hi = vld1q_s8(x1_ptr.add(16));
            let sc_x0 = *act.scales.get_unchecked(ab0);
            let sc_x1 = *act.scales.get_unchecked(ab1);
            let bs0 = *act.bsums.get_unchecked(ab0) as f32;
            let bs1 = *act.bsums.get_unchecked(ab1) as f32;

            for r in 0..4 {
                let rp = rows[r].add(blk_off);
                let scales = core::slice::from_raw_parts(rp.add(4), 12);
                let (sc1, m1) = get_scale_min_k4(is, scales);
                let (sc2, m2) = get_scale_min_k4(is + 1, scales);
                let qp = rp.add(48 + chunk * 32);
                let raw0 = vld1q_u8(qp);
                let raw1 = vld1q_u8(qp.add(16));

                let lo0 = vreinterpretq_s8_u8(vorrq_u8(
                    vandq_u8(raw0, mask0f),
                    vandq_u8(vtstq_u8(qh0s[r], u1), bit16),
                ));
                let lo1 = vreinterpretq_s8_u8(vorrq_u8(
                    vandq_u8(raw1, mask0f),
                    vandq_u8(vtstq_u8(qh1s[r], u1), bit16),
                ));
                let hi0 = vreinterpretq_s8_u8(vorrq_u8(
                    vshrq_n_u8::<4>(raw0),
                    vandq_u8(vtstq_u8(qh0s[r], u2), bit16),
                ));
                let hi1 = vreinterpretq_s8_u8(vorrq_u8(
                    vshrq_n_u8::<4>(raw1),
                    vandq_u8(vtstq_u8(qh1s[r], u2), bit16),
                ));

                let dot0 = neon_dot32_s8_vmull(lo0, lo1, x0_lo, x0_hi);
                let dot1 = neon_dot32_s8_vmull(hi0, hi1, x1_lo, x1_hi);

                totals[r] += sc_x0
                    * (ds[r] * f32::from(sc1) * (dot0 as f32) - dmins[r] * f32::from(m1) * bs0);
                totals[r] += sc_x1
                    * (ds[r] * f32::from(sc2) * (dot1 as f32) - dmins[r] * f32::from(m2) * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_4rows_q6_k_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask0f = vdupq_n_u8(0x0f);
    let mask03 = vdupq_n_u8(0x03);
    let c32 = vdupq_n_s8(32);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q6_K;
        let ds = [
            f16_to_f32(u16::from_le_bytes([
                *rows[0].add(blk_off + 208),
                *rows[0].add(blk_off + 209),
            ])),
            f16_to_f32(u16::from_le_bytes([
                *rows[1].add(blk_off + 208),
                *rows[1].add(blk_off + 209),
            ])),
            f16_to_f32(u16::from_le_bytes([
                *rows[2].add(blk_off + 208),
                *rows[2].add(blk_off + 209),
            ])),
            f16_to_f32(u16::from_le_bytes([
                *rows[3].add(blk_off + 208),
                *rows[3].add(blk_off + 209),
            ])),
        ];

        for half in 0..2 {
            let base_ab = b * 8 + half * 4;
            let x_half = act.quants.as_ptr().add(base_ab * 32);
            let mut g_sums = [[0i32; 4]; 4];

            for is in 0..2 {
                let l_off = is * 16;
                let x0 = vld1q_s8(x_half.add(l_off));
                let x1 = vld1q_s8(x_half.add(32 + l_off));
                let x2 = vld1q_s8(x_half.add(64 + l_off));
                let x3 = vld1q_s8(x_half.add(96 + l_off));

                for r in 0..4 {
                    let blk_ptr = rows[r].add(blk_off);
                    let ql_ptr = blk_ptr.add(half * 64);
                    let qh_ptr = blk_ptr.add(128 + half * 32);
                    let sc = core::slice::from_raw_parts(blk_ptr.add(192 + half * 8), 8);

                    let ql0 = vld1q_u8(ql_ptr.add(l_off));
                    let ql32 = vld1q_u8(ql_ptr.add(32 + l_off));
                    let qh_v = vld1q_u8(qh_ptr.add(l_off));

                    let q1 = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vandq_u8(ql0, mask0f),
                            vshlq_n_u8::<4>(vandq_u8(qh_v, mask03)),
                        )),
                        c32,
                    );
                    let q2 = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vandq_u8(ql32, mask0f),
                            vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<2>(qh_v), mask03)),
                        )),
                        c32,
                    );
                    let q3 = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vshrq_n_u8::<4>(ql0),
                            vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<4>(qh_v), mask03)),
                        )),
                        c32,
                    );
                    let q4 = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vshrq_n_u8::<4>(ql32),
                            vshlq_n_u8::<4>(vshrq_n_u8::<6>(qh_v)),
                        )),
                        c32,
                    );

                    g_sums[r][0] +=
                        i32::from(sc[is] as i8) * vaddvq_s32(neon_sdot_s32(zero, q1, x0));
                    g_sums[r][1] +=
                        i32::from(sc[is + 2] as i8) * vaddvq_s32(neon_sdot_s32(zero, q2, x1));
                    g_sums[r][2] +=
                        i32::from(sc[is + 4] as i8) * vaddvq_s32(neon_sdot_s32(zero, q3, x2));
                    g_sums[r][3] +=
                        i32::from(sc[is + 6] as i8) * vaddvq_s32(neon_sdot_s32(zero, q4, x3));
                }
            }
            let act_sc = act.scales.get_unchecked(base_ab..base_ab + 4);
            for r in 0..4 {
                let d = ds[r];
                for (g, &gs) in g_sums[r].iter().enumerate() {
                    totals[r] += d * act_sc[g] * (gs as f32);
                }
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_4rows_q6_k_q8_0_neon(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask0f = vdupq_n_u8(0x0f);
    let mask03 = vdupq_n_u8(0x03);
    let c32 = vdupq_n_s8(32);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q6_K;
        let ds = [
            f16_to_f32(u16::from_le_bytes([
                *rows[0].add(blk_off + 208),
                *rows[0].add(blk_off + 209),
            ])),
            f16_to_f32(u16::from_le_bytes([
                *rows[1].add(blk_off + 208),
                *rows[1].add(blk_off + 209),
            ])),
            f16_to_f32(u16::from_le_bytes([
                *rows[2].add(blk_off + 208),
                *rows[2].add(blk_off + 209),
            ])),
            f16_to_f32(u16::from_le_bytes([
                *rows[3].add(blk_off + 208),
                *rows[3].add(blk_off + 209),
            ])),
        ];

        for half in 0..2 {
            let base_ab = b * 8 + half * 4;
            let x_half = act.quants.as_ptr().add(base_ab * 32);
            let mut g_sums = [[0i32; 4]; 4];

            for is in 0..2 {
                let l_off = is * 16;
                let x0 = vld1q_s8(x_half.add(l_off));
                let x1 = vld1q_s8(x_half.add(32 + l_off));
                let x2 = vld1q_s8(x_half.add(64 + l_off));
                let x3 = vld1q_s8(x_half.add(96 + l_off));

                for r in 0..4 {
                    let blk_ptr = rows[r].add(blk_off);
                    let ql_ptr = blk_ptr.add(half * 64);
                    let qh_ptr = blk_ptr.add(128 + half * 32);
                    let sc = core::slice::from_raw_parts(blk_ptr.add(192 + half * 8), 8);

                    let ql0 = vld1q_u8(ql_ptr.add(l_off));
                    let ql32 = vld1q_u8(ql_ptr.add(32 + l_off));
                    let qh_v = vld1q_u8(qh_ptr.add(l_off));

                    let q1 = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vandq_u8(ql0, mask0f),
                            vshlq_n_u8::<4>(vandq_u8(qh_v, mask03)),
                        )),
                        c32,
                    );
                    let q2 = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vandq_u8(ql32, mask0f),
                            vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<2>(qh_v), mask03)),
                        )),
                        c32,
                    );
                    let q3 = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vshrq_n_u8::<4>(ql0),
                            vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<4>(qh_v), mask03)),
                        )),
                        c32,
                    );
                    let q4 = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vshrq_n_u8::<4>(ql32),
                            vshlq_n_u8::<4>(vshrq_n_u8::<6>(qh_v)),
                        )),
                        c32,
                    );

                    g_sums[r][0] += i32::from(sc[is] as i8) * neon_dot16_s8_vmull(q1, x0);
                    g_sums[r][1] += i32::from(sc[is + 2] as i8) * neon_dot16_s8_vmull(q2, x1);
                    g_sums[r][2] += i32::from(sc[is + 4] as i8) * neon_dot16_s8_vmull(q3, x2);
                    g_sums[r][3] += i32::from(sc[is + 6] as i8) * neon_dot16_s8_vmull(q4, x3);
                }
            }
            let act_sc = act.scales.get_unchecked(base_ab..base_ab + 4);
            for r in 0..4 {
                let d = ds[r];
                for (g, &gs) in g_sums[r].iter().enumerate() {
                    totals[r] += d * act_sc[g] * (gs as f32);
                }
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_4rows_iq4_nl_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let d_x = *act.scales.get_unchecked(b);
        let xp = act.quants.as_ptr().add(b * QK_IQ4_NL);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let off = b * BYTES_IQ4_NL;
        for r in 0..4 {
            let rp = rows[r].add(off);
            let d_w = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let raw = vld1q_u8(rp.add(2));
            let w_lo = vqtbl1q_s8(lut, vandq_u8(raw, mask));
            let w_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
            let acc = neon_sdot_s32(neon_sdot_s32(zero, w_lo, x0), w_hi, x1);
            totals[r] += (d_w * d_x) * (vaddvq_s32(acc) as f32);
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_4rows_iq4_nl_q8_0_neon(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let d_x = *act.scales.get_unchecked(b);
        let xp = act.quants.as_ptr().add(b * QK_IQ4_NL);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let off = b * BYTES_IQ4_NL;
        for r in 0..4 {
            let rp = rows[r].add(off);
            let d_w = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let raw = vld1q_u8(rp.add(2));
            let w_lo = vqtbl1q_s8(lut, vandq_u8(raw, mask));
            let w_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
            let isum = neon_dot32_s8_vmull(w_lo, w_hi, x0, x1);
            totals[r] += (d_w * d_x) * (isum as f32);
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_4rows_iq4_xs_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_IQ4_XS;
        let mut ds = [0.0f32; 4];
        let mut shs = [0u16; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            shs[r] = u16::from_le_bytes([*rp.add(2), *rp.add(3)]);
        }
        for ib in 0..8 {
            let ab = b * 8 + ib;
            let d_x = *act.scales.get_unchecked(ab);
            let xp = act.quants.as_ptr().add(ab * 32);
            let x0 = vld1q_s8(xp);
            let x1 = vld1q_s8(xp.add(16));
            for r in 0..4 {
                let rp = rows[r].add(blk_off);
                let sl = *rp.add(4 + ib / 2);
                let ls =
                    (u16::from((sl >> (4 * (ib % 2))) & 0x0f)) | (((shs[r] >> (2 * ib)) & 3) << 4);
                let dl = ds[r] * (i32::from(ls) - 32) as f32;
                let raw = vld1q_u8(rp.add(8 + ib * 16));
                let w_lo = vqtbl1q_s8(lut, vandq_u8(raw, mask));
                let w_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
                let acc = neon_sdot_s32(neon_sdot_s32(zero, w_lo, x0), w_hi, x1);
                totals[r] += (dl * d_x) * (vaddvq_s32(acc) as f32);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_4rows_iq4_xs_q8_0_neon(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_IQ4_XS;
        let mut ds = [0.0f32; 4];
        let mut shs = [0u16; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            shs[r] = u16::from_le_bytes([*rp.add(2), *rp.add(3)]);
        }
        for ib in 0..8 {
            let ab = b * 8 + ib;
            let d_x = *act.scales.get_unchecked(ab);
            let xp = act.quants.as_ptr().add(ab * 32);
            let x0 = vld1q_s8(xp);
            let x1 = vld1q_s8(xp.add(16));
            for r in 0..4 {
                let rp = rows[r].add(blk_off);
                let sl = *rp.add(4 + ib / 2);
                let ls =
                    (u16::from((sl >> (4 * (ib % 2))) & 0x0f)) | (((shs[r] >> (2 * ib)) & 3) << 4);
                let dl = ds[r] * (i32::from(ls) - 32) as f32;
                let raw = vld1q_u8(rp.add(8 + ib * 16));
                let w_lo = vqtbl1q_s8(lut, vandq_u8(raw, mask));
                let w_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
                let isum = neon_dot32_s8_vmull(w_lo, w_hi, x0, x1);
                totals[r] += (dl * d_x) * (isum as f32);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_4rows_ptq1_0_f32_neon(
    w_4rows: &[u8],
    row_bytes: usize,
    x: &[f32],
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [0.0f32; 4];
    let mask_ff = vdupq_n_u16(0x00ff);
    let one_s32 = vdupq_n_s32(1);
    let mut x_ptr = x.as_ptr();

    for b in 0..n_blocks {
        let blk_off = b * BYTES_PTQ1_0;
        for r in 0..4 {
            totals[r] += ptq1_0_block_neon(rows[r].add(blk_off), x_ptr, mask_ff, one_s32);
        }
        x_ptr = x_ptr.add(QK_PTQ1_0);
    }
    totals
}

/// Compute 4 consecutive row dot products simultaneously while sharing each
/// activation load across all 4 weight rows (Strata-inspired `dot_*_x4`
/// microkernel).
///
/// `w_4rows` must contain 4 contiguous rows of `row_bytes` bytes each
/// (`w_4rows.len() == 4 * row_bytes`), where `row_bytes == row_byte_size(qtype, x_f32.len())?`.
///
/// Uses specialized 4-row shared-activation SIMD kernels on:
/// - `x86_64` AVX-512F + BW + VL + VNNI (`vpdpbusd` / `_mm512_fmadd_ps`)
/// - `x86_64` AVX2 + FMA
/// - `aarch64` NEON + `sdot` dotprod / `vmull_s8`
///
/// Accelerated formats are `Q8_0`, `Q4_0`, `Q4_K`, `Q5_K`, `Q6_K`, `IQ4_NL`,
/// `IQ4_XS`, and `PTQ1_0`; all other formats fall back cleanly to 4
/// [`vec_dot_row_q8_0`] calls. Output values are bit-exact (`0 ULP`) to calling
/// [`vec_dot_row_q8_0`] per row.
pub fn vec_dot_4rows_q8_0(
    qtype: GgmlType,
    w_4rows: &[u8],
    row_bytes: usize,
    x_f32: &[f32],
    act_q8: &Q8_0Activation,
    isa: CpuIsa,
) -> Result<[f32; 4]> {
    let expected_row = row_byte_size(qtype, x_f32.len())?;
    ensure!(
        row_bytes == expected_row,
        "vec_dot_4rows_q8_0 row_bytes {row_bytes} != expected {expected_row} for {} (cols={})",
        qtype.name(),
        x_f32.len()
    );
    let expected_total = row_bytes
        .checked_mul(4)
        .ok_or_else(|| anyhow::anyhow!("vec_dot_4rows_q8_0 byte size overflow"))?;
    ensure!(
        w_4rows.len() == expected_total,
        "vec_dot_4rows_q8_0 weight buffer length {} != expected {} (4 * {row_bytes})",
        w_4rows.len(),
        expected_total
    );
    if uses_q8_0_activation(qtype) {
        ensure!(
            act_q8.len() == x_f32.len(),
            "Q8_0Activation length {} != f32 activation length {} for {}",
            act_q8.len(),
            x_f32.len(),
            qtype.name()
        );
    }
    if x_f32.is_empty() {
        return Ok([0.0; 4]);
    }
    vec_dot_4rows_q8_0_validated(qtype, w_4rows, row_bytes, x_f32, act_q8, isa)
}

fn vec_dot_4rows_q8_0_validated(
    qtype: GgmlType,
    w_4rows: &[u8],
    row_bytes: usize,
    x_f32: &[f32],
    act_q8: &Q8_0Activation,
    isa: CpuIsa,
) -> Result<[f32; 4]> {
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI checked above; dimensions validated by caller.
            match qtype {
                GgmlType::Q8_0 => {
                    return Ok(unsafe {
                        vec_dot_4rows_q8_0_q8_0_avx512(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q8_0,
                        )
                    });
                }
                GgmlType::Q4_0 => {
                    return Ok(unsafe {
                        vec_dot_4rows_q4_0_q8_0_avx512(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q4_0,
                        )
                    });
                }
                GgmlType::Q4K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q4_k_q8_0_avx512(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q4_K,
                        )
                    });
                }
                GgmlType::Q5K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q5_k_q8_0_avx512(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q5_K,
                        )
                    });
                }
                GgmlType::Q6K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q6_k_q8_0_avx512(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q6_K,
                        )
                    });
                }
                GgmlType::Iq4Nl => {
                    return Ok(unsafe {
                        vec_dot_4rows_iq4_nl_q8_0_avx512(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_IQ4_NL,
                        )
                    });
                }
                GgmlType::Iq4Xs => {
                    return Ok(unsafe {
                        vec_dot_4rows_iq4_xs_q8_0_avx512(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_IQ4_XS,
                        )
                    });
                }
                GgmlType::Ptq1_0 => {
                    return Ok(unsafe {
                        vec_dot_4rows_ptq1_0_f32_avx512(
                            w_4rows,
                            row_bytes,
                            x_f32,
                            row_bytes / BYTES_PTQ1_0,
                        )
                    });
                }
                _ => {}
            }
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
        {
            // SAFETY: AVX2 (and FMA for PTQ1_0) checked above; dimensions validated by caller.
            match qtype {
                GgmlType::Q8_0 => {
                    return Ok(unsafe {
                        vec_dot_4rows_q8_0_q8_0_avx2(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q8_0,
                        )
                    });
                }
                GgmlType::Q4_0 => {
                    return Ok(unsafe {
                        vec_dot_4rows_q4_0_q8_0_avx2(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q4_0,
                        )
                    });
                }
                GgmlType::Q4K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q4_k_q8_0_avx2(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q4_K,
                        )
                    });
                }
                GgmlType::Q5K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q5_k_q8_0_avx2(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q5_K,
                        )
                    });
                }
                GgmlType::Q6K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q6_k_q8_0_avx2(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q6_K,
                        )
                    });
                }
                GgmlType::Iq4Nl => {
                    return Ok(unsafe {
                        vec_dot_4rows_iq4_nl_q8_0_avx2(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_IQ4_NL,
                        )
                    });
                }
                GgmlType::Iq4Xs => {
                    return Ok(unsafe {
                        vec_dot_4rows_iq4_xs_q8_0_avx2(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_IQ4_XS,
                        )
                    });
                }
                GgmlType::Ptq1_0 if std::arch::is_x86_feature_detected!("fma") => {
                    return Ok(unsafe {
                        vec_dot_4rows_ptq1_0_f32_avx2(
                            w_4rows,
                            row_bytes,
                            x_f32,
                            row_bytes / BYTES_PTQ1_0,
                        )
                    });
                }
                _ => {}
            }
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(isa, CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod checked above; dimensions validated by caller.
            match qtype {
                GgmlType::Q8_0 => {
                    return Ok(unsafe {
                        vec_dot_4rows_q8_0_q8_0_neon_dotprod(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q8_0,
                        )
                    });
                }
                GgmlType::Q4_0 => {
                    return Ok(unsafe {
                        vec_dot_4rows_q4_0_q8_0_neon_dotprod(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q4_0,
                        )
                    });
                }
                GgmlType::Q4K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q4_k_q8_0_neon_dotprod(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q4_K,
                        )
                    });
                }
                GgmlType::Q5K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q5_k_q8_0_neon_dotprod(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q5_K,
                        )
                    });
                }
                GgmlType::Q6K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q6_k_q8_0_neon_dotprod(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q6_K,
                        )
                    });
                }
                GgmlType::Iq4Nl => {
                    return Ok(unsafe {
                        vec_dot_4rows_iq4_nl_q8_0_neon_dotprod(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_IQ4_NL,
                        )
                    });
                }
                GgmlType::Iq4Xs => {
                    return Ok(unsafe {
                        vec_dot_4rows_iq4_xs_q8_0_neon_dotprod(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_IQ4_XS,
                        )
                    });
                }
                GgmlType::Ptq1_0 => {
                    return Ok(unsafe {
                        vec_dot_4rows_ptq1_0_f32_neon(
                            w_4rows,
                            row_bytes,
                            x_f32,
                            row_bytes / BYTES_PTQ1_0,
                        )
                    });
                }
                _ => {}
            }
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON checked above; dimensions validated by caller.
            match qtype {
                GgmlType::Q8_0 => {
                    return Ok(unsafe {
                        vec_dot_4rows_q8_0_q8_0_neon(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q8_0,
                        )
                    });
                }
                GgmlType::Q4_0 => {
                    return Ok(unsafe {
                        vec_dot_4rows_q4_0_q8_0_neon(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q4_0,
                        )
                    });
                }
                GgmlType::Q4K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q4_k_q8_0_neon(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q4_K,
                        )
                    });
                }
                GgmlType::Q5K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q5_k_q8_0_neon(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q5_K,
                        )
                    });
                }
                GgmlType::Q6K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q6_k_q8_0_neon(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q6_K,
                        )
                    });
                }
                GgmlType::Iq4Nl => {
                    return Ok(unsafe {
                        vec_dot_4rows_iq4_nl_q8_0_neon(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_IQ4_NL,
                        )
                    });
                }
                GgmlType::Iq4Xs => {
                    return Ok(unsafe {
                        vec_dot_4rows_iq4_xs_q8_0_neon(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_IQ4_XS,
                        )
                    });
                }
                GgmlType::Ptq1_0 => {
                    return Ok(unsafe {
                        vec_dot_4rows_ptq1_0_f32_neon(
                            w_4rows,
                            row_bytes,
                            x_f32,
                            row_bytes / BYTES_PTQ1_0,
                        )
                    });
                }
                _ => {}
            }
        }
    }

    Ok([
        vec_dot_row_q8_0(qtype, &w_4rows[0..row_bytes], x_f32, act_q8, isa)?,
        vec_dot_row_q8_0(
            qtype,
            &w_4rows[row_bytes..2 * row_bytes],
            x_f32,
            act_q8,
            isa,
        )?,
        vec_dot_row_q8_0(
            qtype,
            &w_4rows[2 * row_bytes..3 * row_bytes],
            x_f32,
            act_q8,
            isa,
        )?,
        vec_dot_row_q8_0(
            qtype,
            &w_4rows[3 * row_bytes..4 * row_bytes],
            x_f32,
            act_q8,
            isa,
        )?,
    ])
}

/// Compute a contiguous slice of output rows `out[0..n_rows]` from packed
/// weight rows `w_rows` (`n_rows * row_bytes` bytes) against `x_f32` and a
/// pre-quantized [`Q8_0Activation`].
///
/// Processes rows in groups of 4 via [`vec_dot_4rows_q8_0`] to share each
/// activation load across 4 weight rows, followed by single-row
/// [`vec_dot_row_q8_0`] calls for the `0..3` remainder rows.
pub fn matvec_rows_q8_0(
    qtype: GgmlType,
    w_rows: &[u8],
    row_bytes: usize,
    x_f32: &[f32],
    act_q8: &Q8_0Activation,
    out: &mut [f32],
    isa: CpuIsa,
) -> Result<()> {
    let expected_row = row_byte_size(qtype, x_f32.len())?;
    ensure!(
        row_bytes == expected_row,
        "matvec_rows_q8_0 row_bytes {row_bytes} != expected {expected_row} for {} (cols={})",
        qtype.name(),
        x_f32.len()
    );
    let expected_total = out
        .len()
        .checked_mul(row_bytes)
        .ok_or_else(|| anyhow::anyhow!("matvec_rows_q8_0 weight buffer byte size overflow"))?;
    ensure!(
        w_rows.len() == expected_total,
        "matvec_rows_q8_0 weight buffer length {} != expected {} ({} rows * {row_bytes} B)",
        w_rows.len(),
        expected_total,
        out.len()
    );
    if uses_q8_0_activation(qtype) {
        ensure!(
            act_q8.len() == x_f32.len(),
            "Q8_0Activation length {} != f32 activation length {} for {}",
            act_q8.len(),
            x_f32.len(),
            qtype.name()
        );
    }
    if out.is_empty() {
        return Ok(());
    }
    if x_f32.is_empty() {
        out.fill(0.0);
        return Ok(());
    }

    let mut r = 0usize;
    let n_rows = out.len();
    while r + 4 <= n_rows {
        let w4 = &w_rows[r * row_bytes..(r + 4) * row_bytes];
        let vals = vec_dot_4rows_q8_0_validated(qtype, w4, row_bytes, x_f32, act_q8, isa)?;
        out[r..r + 4].copy_from_slice(&vals);
        r += 4;
    }
    while r < n_rows {
        let row_slice = &w_rows[r * row_bytes..(r + 1) * row_bytes];
        out[r] = vec_dot_row_q8_0(qtype, row_slice, x_f32, act_q8, isa)?;
        r += 1;
    }
    Ok(())
}

/// Multi-threaded quantized matrix-vector product `out[r] = dot(W[r], x)` using
/// pure-stdlib [`std::thread::scope`] (zero external threading crates).
///
/// When `qtype` benefits from integer `Q8_0 × Q*` kernels (`Q8_0`, `Q4_0`,
/// `Q4_K`, `Q5_K`, `Q6_K`, `IQ4_NL`, `IQ4_XS`), `x` is quantized **once** into
/// a shared [`Q8_0Activation`] before splitting output rows into disjoint chunks
/// across `num_threads` worker threads (`num_threads` is clamped to `1..=rows`).
/// Each worker processes its row chunk via [`matvec_rows_q8_0`] (4-row
/// shared-activation SIMD microkernels + remainder rows).
#[allow(clippy::too_many_arguments)]
pub fn matvec_parallel(
    qtype: GgmlType,
    weight_raw: &[u8],
    rows: usize,
    cols: usize,
    x: &[f32],
    out: &mut [f32],
    isa: CpuIsa,
    num_threads: usize,
) -> Result<()> {
    ensure!(
        x.len() == cols,
        "matvec_parallel activation length {} != cols {cols}",
        x.len()
    );
    ensure!(
        out.len() == rows,
        "matvec_parallel output length {} != rows {rows}",
        out.len()
    );
    let row_bytes = row_byte_size(qtype, cols)?;
    let expected_total = rows.checked_mul(row_bytes).ok_or_else(|| {
        anyhow::anyhow!("matvec_parallel weight buffer byte size overflow for {rows}x{cols}")
    })?;
    ensure!(
        weight_raw.len() == expected_total,
        "matvec_parallel weight buffer length {} != expected {} ({rows} rows * {row_bytes} B)",
        weight_raw.len(),
        expected_total
    );

    if rows == 0 {
        return Ok(());
    }
    if cols == 0 {
        out.fill(0.0);
        return Ok(());
    }

    let act_q8 = if uses_q8_0_activation(qtype) {
        Some(Q8_0Activation::quantize(x)?)
    } else {
        None
    };

    let threads = num_threads.max(1).min(rows);
    if threads == 1 {
        let dummy = Q8_0Activation::new();
        let act_ref = act_q8.as_ref().unwrap_or(&dummy);
        return matvec_rows_q8_0(qtype, weight_raw, row_bytes, x, act_ref, out, isa);
    }

    let rows_per_chunk = rows.div_ceil(threads);
    let dummy = Q8_0Activation::new();
    let act_ref = act_q8.as_ref().unwrap_or(&dummy);

    std::thread::scope(|scope| -> Result<()> {
        let mut handles = Vec::with_capacity(threads);
        for (chunk_idx, out_chunk) in out.chunks_mut(rows_per_chunk).enumerate() {
            let start_row = chunk_idx * rows_per_chunk;
            let end_row = start_row + out_chunk.len();
            let w_chunk = &weight_raw[start_row * row_bytes..end_row * row_bytes];
            handles.push(scope.spawn(move || -> Result<()> {
                matvec_rows_q8_0(qtype, w_chunk, row_bytes, x, act_ref, out_chunk, isa)
            }));
        }
        for h in handles {
            match h.join() {
                Ok(res) => res?,
                Err(_) => bail!("matvec_parallel worker thread panicked"),
            }
        }
        Ok(())
    })
}

// ============================================================================
// 5. CPU Multi-Token Batched Prefill GEMM (`matvec_batch_q8_0`)
// ============================================================================

/// Maximum number of prompt tokens processed together per fused weight-reuse
/// micro-batch inside [`matvec_batch_q8_0`]. Larger batches are automatically
/// tiled into `<= 8`-token micro-batches while keeping each weight row hot in
/// L1 cache.
const MAX_BATCH_TILE: usize = 8;

/// Returns `true` for quantization formats with dedicated fused multi-token
/// (`1 row × 1..=8 tokens`) weight-reuse SIMD microkernels.
#[inline]
fn has_fused_batch_kernel(qtype: GgmlType) -> bool {
    matches!(
        qtype,
        GgmlType::Q8_0
            | GgmlType::Q4_0
            | GgmlType::Q4K
            | GgmlType::Q5K
            | GgmlType::Q6K
            | GgmlType::Iq4Nl
            | GgmlType::Iq4Xs
            | GgmlType::Ptq1_0
    )
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[inline]
fn hoist_q8_act_ptrs(
    acts: &[Q8_0Activation],
) -> (
    [*const i8; MAX_BATCH_TILE],
    [*const f32; MAX_BATCH_TILE],
    [*const i32; MAX_BATCH_TILE],
) {
    let mut q_ptrs = [core::ptr::null::<i8>(); MAX_BATCH_TILE];
    let mut s_ptrs = [core::ptr::null::<f32>(); MAX_BATCH_TILE];
    let mut b_ptrs = [core::ptr::null::<i32>(); MAX_BATCH_TILE];
    for (t, act) in acts.iter().enumerate() {
        q_ptrs[t] = act.quants.as_ptr();
        s_ptrs[t] = act.scales.as_ptr();
        b_ptrs[t] = act.bsums.as_ptr();
    }
    (q_ptrs, s_ptrs, b_ptrs)
}

#[cfg(any(target_arch = "aarch64", target_arch = "x86_64"))]
#[inline]
fn hoist_f32_ptrs(xs: &[&[f32]]) -> [*const f32; MAX_BATCH_TILE] {
    let mut ptrs = [core::ptr::null::<f32>(); MAX_BATCH_TILE];
    for (t, x) in xs.iter().enumerate() {
        ptrs[t] = x.as_ptr();
    }
    ptrs
}

// ----------------------------------------------------------------------------
// 5a. Portable Scalar Multi-Token Weight-Reuse Kernels (1 row × 1..=8 tokens)
// ----------------------------------------------------------------------------

fn vec_dot_row_batch_q8_0_q8_0_scalar(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    let b_len = acts.len();
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q8_0..(b + 1) * BYTES_Q8_0];
        let d_w = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let mut wq = [0i32; QK_Q8_0];
        for i in 0..QK_Q8_0 {
            wq[i] = i32::from(blk[2 + i] as i8);
        }
        let q_off = b * QK_Q8_0;
        for t in 0..b_len {
            let x_q = &acts[t].quants[q_off..q_off + QK_Q8_0];
            let mut isum = 0i32;
            for i in 0..QK_Q8_0 {
                isum += wq[i] * i32::from(x_q[i]);
            }
            totals[t] += (d_w * acts[t].scales[b]) * (isum as f32);
        }
    }
    totals
}

fn vec_dot_row_batch_q4_0_q8_0_scalar(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    let b_len = acts.len();
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q4_0..(b + 1) * BYTES_Q4_0];
        let d_w = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let mut wq = [0i32; QK_Q4_0];
        for j in 0..16 {
            let byte = blk[2 + j];
            wq[j] = (byte & 0x0f) as i32 - 8;
            wq[j + 16] = (byte >> 4) as i32 - 8;
        }
        let q_off = b * QK_Q4_0;
        for t in 0..b_len {
            let x_q = &acts[t].quants[q_off..q_off + QK_Q4_0];
            let mut isum = 0i32;
            for i in 0..QK_Q4_0 {
                isum += wq[i] * i32::from(x_q[i]);
            }
            totals[t] += (d_w * acts[t].scales[b]) * (isum as f32);
        }
    }
    totals
}

fn vec_dot_row_batch_q4_k_q8_0_scalar(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    let b_len = acts.len();
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q4_K..(b + 1) * BYTES_Q4_K];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let qs = &blk[16..144];

        for chunk in 0..4 {
            let is = chunk * 2;
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);
            let d_sc1 = d * f32::from(sc1);
            let dm_m1 = dmin * f32::from(m1);
            let d_sc2 = d * f32::from(sc2);
            let dm_m2 = dmin * f32::from(m2);

            let q_chunk = &qs[chunk * 32..chunk * 32 + 32];
            let mut w_lo = [0i32; 32];
            let mut w_hi = [0i32; 32];
            for i in 0..32 {
                w_lo[i] = i32::from(q_chunk[i] & 0x0f);
                w_hi[i] = i32::from(q_chunk[i] >> 4);
            }

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_off0 = ab0 * 32;
            let q_off1 = ab1 * 32;
            for t in 0..b_len {
                let x0 = &acts[t].quants[q_off0..q_off0 + 32];
                let x1 = &acts[t].quants[q_off1..q_off1 + 32];
                let mut dot0 = 0i32;
                let mut dot1 = 0i32;
                for i in 0..32 {
                    dot0 += w_lo[i] * i32::from(x0[i]);
                    dot1 += w_hi[i] * i32::from(x1[i]);
                }
                totals[t] += acts[t].scales[ab0]
                    * (d_sc1 * (dot0 as f32) - dm_m1 * (acts[t].bsums[ab0] as f32));
                totals[t] += acts[t].scales[ab1]
                    * (d_sc2 * (dot1 as f32) - dm_m2 * (acts[t].bsums[ab1] as f32));
            }
        }
    }
    totals
}

fn vec_dot_row_batch_q5_k_q8_0_scalar(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    let b_len = acts.len();
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q5_K..(b + 1) * BYTES_Q5_K];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let qh = &blk[16..48];
        let qs = &blk[48..176];

        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = 1u8 << (2 * chunk);
            let u2 = 1u8 << (2 * chunk + 1);
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);
            let d_sc1 = d * f32::from(sc1);
            let dm_m1 = dmin * f32::from(m1);
            let d_sc2 = d * f32::from(sc2);
            let dm_m2 = dmin * f32::from(m2);

            let q_chunk = &qs[chunk * 32..chunk * 32 + 32];
            let mut w_lo = [0i32; 32];
            let mut w_hi = [0i32; 32];
            for i in 0..32 {
                let h1 = if (qh[i] & u1) != 0 { 16 } else { 0 };
                let h2 = if (qh[i] & u2) != 0 { 16 } else { 0 };
                w_lo[i] = i32::from(q_chunk[i] & 0x0f) + h1;
                w_hi[i] = i32::from(q_chunk[i] >> 4) + h2;
            }

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_off0 = ab0 * 32;
            let q_off1 = ab1 * 32;
            for t in 0..b_len {
                let x0 = &acts[t].quants[q_off0..q_off0 + 32];
                let x1 = &acts[t].quants[q_off1..q_off1 + 32];
                let mut dot0 = 0i32;
                let mut dot1 = 0i32;
                for i in 0..32 {
                    dot0 += w_lo[i] * i32::from(x0[i]);
                    dot1 += w_hi[i] * i32::from(x1[i]);
                }
                totals[t] += acts[t].scales[ab0]
                    * (d_sc1 * (dot0 as f32) - dm_m1 * (acts[t].bsums[ab0] as f32));
                totals[t] += acts[t].scales[ab1]
                    * (d_sc2 * (dot1 as f32) - dm_m2 * (acts[t].bsums[ab1] as f32));
            }
        }
    }
    totals
}

fn vec_dot_row_batch_q6_k_q8_0_scalar(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    let b_len = acts.len();
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q6_K..(b + 1) * BYTES_Q6_K];
        let d = f16_to_f32(u16::from_le_bytes([blk[208], blk[209]]));

        for half in 0..2 {
            let ql = &blk[half * 64..half * 64 + 64];
            let qh = &blk[128 + half * 32..128 + half * 32 + 32];
            let sc = &blk[192 + half * 8..192 + half * 8 + 8];
            let base_ab = b * 8 + half * 4;
            let mut g_sums = [[0i32; 4]; MAX_BATCH_TILE];

            for is in 0..2 {
                let l_off = is * 16;
                let mut q1 = [0i32; 16];
                let mut q2 = [0i32; 16];
                let mut q3 = [0i32; 16];
                let mut q4 = [0i32; 16];
                for l in 0..16 {
                    let ql0 = ql[l_off + l];
                    let ql32 = ql[32 + l_off + l];
                    let qhv = qh[l_off + l];
                    q1[l] = i32::from((ql0 & 0x0f) | ((qhv & 0x03) << 4)) - 32;
                    q2[l] = i32::from((ql32 & 0x0f) | (((qhv >> 2) & 0x03) << 4)) - 32;
                    q3[l] = i32::from((ql0 >> 4) | (((qhv >> 4) & 0x03) << 4)) - 32;
                    q4[l] = i32::from((ql32 >> 4) | ((qhv >> 6) << 4)) - 32;
                }
                let sc0 = i32::from(sc[is] as i8);
                let sc2 = i32::from(sc[is + 2] as i8);
                let sc4 = i32::from(sc[is + 4] as i8);
                let sc6 = i32::from(sc[is + 6] as i8);
                let x_base = base_ab * 32;

                for t in 0..b_len {
                    let xh = &acts[t].quants[x_base..x_base + 128];
                    let mut s0 = 0i32;
                    let mut s1 = 0i32;
                    let mut s2 = 0i32;
                    let mut s3 = 0i32;
                    for l in 0..16 {
                        s0 += q1[l] * i32::from(xh[l_off + l]);
                        s1 += q2[l] * i32::from(xh[32 + l_off + l]);
                        s2 += q3[l] * i32::from(xh[64 + l_off + l]);
                        s3 += q4[l] * i32::from(xh[96 + l_off + l]);
                    }
                    g_sums[t][0] += sc0 * s0;
                    g_sums[t][1] += sc2 * s1;
                    g_sums[t][2] += sc4 * s2;
                    g_sums[t][3] += sc6 * s3;
                }
            }

            for t in 0..b_len {
                let act_sc = &acts[t].scales[base_ab..base_ab + 4];
                for g in 0..4 {
                    totals[t] += d * act_sc[g] * (g_sums[t][g] as f32);
                }
            }
        }
    }
    totals
}

fn vec_dot_row_batch_iq4_nl_q8_0_scalar(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    let b_len = acts.len();
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_IQ4_NL..(b + 1) * BYTES_IQ4_NL];
        let d_w = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let mut wq = [0i32; QK_IQ4_NL];
        for j in 0..16 {
            let byte = blk[2 + j];
            wq[j] = i32::from(KVALUES_IQ4NL[usize::from(byte & 0x0f)]);
            wq[j + 16] = i32::from(KVALUES_IQ4NL[usize::from(byte >> 4)]);
        }
        let q_off = b * QK_IQ4_NL;
        for t in 0..b_len {
            let x_q = &acts[t].quants[q_off..q_off + QK_IQ4_NL];
            let mut isum = 0i32;
            for i in 0..QK_IQ4_NL {
                isum += wq[i] * i32::from(x_q[i]);
            }
            totals[t] += (d_w * acts[t].scales[b]) * (isum as f32);
        }
    }
    totals
}

fn vec_dot_row_batch_iq4_xs_q8_0_scalar(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    let b_len = acts.len();
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_IQ4_XS..(b + 1) * BYTES_IQ4_XS];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let scales_h = u16::from_le_bytes([blk[2], blk[3]]);
        let scales_l = &blk[4..8];
        let qs = &blk[8..136];

        for ib in 0..8 {
            let ls = (u16::from((scales_l[ib / 2] >> (4 * (ib % 2))) & 0x0f))
                | (((scales_h >> (2 * ib)) & 3) << 4);
            let dl = d * (i32::from(ls) - 32) as f32;
            let q = &qs[ib * 16..ib * 16 + 16];
            let mut wq = [0i32; 32];
            for j in 0..16 {
                let byte = q[j];
                wq[j] = i32::from(KVALUES_IQ4NL[usize::from(byte & 0x0f)]);
                wq[j + 16] = i32::from(KVALUES_IQ4NL[usize::from(byte >> 4)]);
            }
            let ab = b * 8 + ib;
            let q_off = ab * 32;
            for t in 0..b_len {
                let x_q = &acts[t].quants[q_off..q_off + 32];
                let mut isum = 0i32;
                for i in 0..32 {
                    isum += wq[i] * i32::from(x_q[i]);
                }
                totals[t] += (dl * acts[t].scales[ab]) * (isum as f32);
            }
        }
    }
    totals
}

fn vec_dot_row_batch_ptq1_0_f32_scalar(
    w_raw: &[u8],
    xs: &[&[f32]],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    let b_len = xs.len();
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_PTQ1_0..(b + 1) * BYTES_PTQ1_0];
        let d = f16_to_f32(u16::from_le_bytes([blk[26], blk[27]]));
        let x_off = b * QK_PTQ1_0;
        let mut bsum = [0.0f32; MAX_BATCH_TILE];

        for i in 0..16 {
            let trits = PTQ1_0_TRIT_LUT[usize::from(blk[i])];
            let t0 = f32::from(trits[0]);
            let t1 = f32::from(trits[1]);
            let t2 = f32::from(trits[2]);
            let t3 = f32::from(trits[3]);
            let t4 = f32::from(trits[4]);
            for t in 0..b_len {
                let act = &xs[t][x_off..x_off + QK_PTQ1_0];
                bsum[t] += t0 * act[i]
                    + t1 * act[16 + i]
                    + t2 * act[32 + i]
                    + t3 * act[48 + i]
                    + t4 * act[64 + i];
            }
        }
        for i in 0..8 {
            let trits = PTQ1_0_TRIT_LUT[usize::from(blk[16 + i])];
            let t0 = f32::from(trits[0]);
            let t1 = f32::from(trits[1]);
            let t2 = f32::from(trits[2]);
            let t3 = f32::from(trits[3]);
            let t4 = f32::from(trits[4]);
            for t in 0..b_len {
                let act = &xs[t][x_off..x_off + QK_PTQ1_0];
                bsum[t] += t0 * act[80 + i]
                    + t1 * act[88 + i]
                    + t2 * act[96 + i]
                    + t3 * act[104 + i]
                    + t4 * act[112 + i];
            }
        }
        for i in 0..2 {
            let trits = PTQ1_0_TRIT_LUT[usize::from(blk[24 + i])];
            let t0 = f32::from(trits[0]);
            let t1 = f32::from(trits[1]);
            let t2 = f32::from(trits[2]);
            let t3 = f32::from(trits[3]);
            for t in 0..b_len {
                let act = &xs[t][x_off..x_off + QK_PTQ1_0];
                bsum[t] +=
                    t0 * act[120 + i] + t1 * act[122 + i] + t2 * act[124 + i] + t3 * act[126 + i];
            }
        }
        for t in 0..b_len {
            totals[t] += bsum[t] * d;
        }
    }
    totals
}

// ----------------------------------------------------------------------------
// 5b. ARM64 NEON (`sdot` + `vmull`) Multi-Token Weight-Reuse Kernels
// ----------------------------------------------------------------------------

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_row_batch_q8_0_q8_0_neon_dotprod(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let w_qs = w_ptr.add(2) as *const i8;
        let w0 = vld1q_s8(w_qs);
        let w1 = vld1q_s8(w_qs.add(16));
        let q_off = b * QK_Q8_0;

        for t in 0..b_len {
            let xp = x_q_ptrs[t].add(q_off);
            let acc = neon_sdot_s32(
                neon_sdot_s32(zero, w0, vld1q_s8(xp)),
                w1,
                vld1q_s8(xp.add(16)),
            );
            let d_x = *x_s_ptrs[t].add(b);
            totals[t] += (d_w * d_x) * (vaddvq_s32(acc) as f32);
        }
        w_ptr = w_ptr.add(BYTES_Q8_0);
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_row_batch_q8_0_q8_0_neon(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();

    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let w_qs = w_ptr.add(2) as *const i8;
        let w0 = vld1q_s8(w_qs);
        let w1 = vld1q_s8(w_qs.add(16));
        let q_off = b * QK_Q8_0;

        for t in 0..b_len {
            let xp = x_q_ptrs[t].add(q_off);
            let isum = neon_dot32_s8_vmull(w0, w1, vld1q_s8(xp), vld1q_s8(xp.add(16)));
            let d_x = *x_s_ptrs[t].add(b);
            totals[t] += (d_w * d_x) * (isum as f32);
        }
        w_ptr = w_ptr.add(BYTES_Q8_0);
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_row_batch_q4_0_q8_0_neon_dotprod(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let mask = vdupq_n_u8(0x0f);
    let eight = vdupq_n_s8(8);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw = vld1q_u8(w_ptr.add(2));
        let lo = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask)), eight);
        let hi = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight);
        let q_off = b * QK_Q4_0;

        for t in 0..b_len {
            let xp = x_q_ptrs[t].add(q_off);
            let acc = neon_sdot_s32(
                neon_sdot_s32(zero, lo, vld1q_s8(xp)),
                hi,
                vld1q_s8(xp.add(16)),
            );
            let d_x = *x_s_ptrs[t].add(b);
            totals[t] += (d_w * d_x) * (vaddvq_s32(acc) as f32);
        }
        w_ptr = w_ptr.add(BYTES_Q4_0);
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_row_batch_q4_0_q8_0_neon(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let mask = vdupq_n_u8(0x0f);
    let eight = vdupq_n_s8(8);

    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw = vld1q_u8(w_ptr.add(2));
        let lo = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask)), eight);
        let hi = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight);
        let q_off = b * QK_Q4_0;

        for t in 0..b_len {
            let xp = x_q_ptrs[t].add(q_off);
            let isum = neon_dot32_s8_vmull(lo, hi, vld1q_s8(xp), vld1q_s8(xp.add(16)));
            let d_x = *x_s_ptrs[t].add(b);
            totals[t] += (d_w * d_x) * (isum as f32);
        }
        w_ptr = w_ptr.add(BYTES_Q4_0);
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_row_batch_q4_k_q8_0_neon_dotprod(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, x_b_ptrs) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask = vdupq_n_u8(0x0f);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q4_K..(b + 1) * BYTES_Q4_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let qs_ptr = blk.as_ptr().add(16);

        for chunk in 0..4 {
            let is = chunk * 2;
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);
            let d_sc1 = d * f32::from(sc1);
            let dm_m1 = dmin * f32::from(m1);
            let d_sc2 = d * f32::from(sc2);
            let dm_m2 = dmin * f32::from(m2);

            let qp = qs_ptr.add(chunk * 32);
            let raw0 = vld1q_u8(qp);
            let raw1 = vld1q_u8(qp.add(16));
            let lo0 = vreinterpretq_s8_u8(vandq_u8(raw0, mask));
            let lo1 = vreinterpretq_s8_u8(vandq_u8(raw1, mask));
            let hi0 = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0));
            let hi1 = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1));

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_off0 = ab0 * 32;
            let q_off1 = ab1 * 32;

            for t in 0..b_len {
                let x0_ptr = x_q_ptrs[t].add(q_off0);
                let x1_ptr = x_q_ptrs[t].add(q_off1);
                let dot0 = vaddvq_s32(neon_sdot_s32(
                    neon_sdot_s32(zero, lo0, vld1q_s8(x0_ptr)),
                    lo1,
                    vld1q_s8(x0_ptr.add(16)),
                ));
                let dot1 = vaddvq_s32(neon_sdot_s32(
                    neon_sdot_s32(zero, hi0, vld1q_s8(x1_ptr)),
                    hi1,
                    vld1q_s8(x1_ptr.add(16)),
                ));
                let sc_x0 = *x_s_ptrs[t].add(ab0);
                let sc_x1 = *x_s_ptrs[t].add(ab1);
                let bs0 = *x_b_ptrs[t].add(ab0) as f32;
                let bs1 = *x_b_ptrs[t].add(ab1) as f32;
                totals[t] += sc_x0 * (d_sc1 * (dot0 as f32) - dm_m1 * bs0);
                totals[t] += sc_x1 * (d_sc2 * (dot1 as f32) - dm_m2 * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_row_batch_q4_k_q8_0_neon(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, x_b_ptrs) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q4_K..(b + 1) * BYTES_Q4_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let qs_ptr = blk.as_ptr().add(16);

        for chunk in 0..4 {
            let is = chunk * 2;
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);
            let d_sc1 = d * f32::from(sc1);
            let dm_m1 = dmin * f32::from(m1);
            let d_sc2 = d * f32::from(sc2);
            let dm_m2 = dmin * f32::from(m2);

            let qp = qs_ptr.add(chunk * 32);
            let raw0 = vld1q_u8(qp);
            let raw1 = vld1q_u8(qp.add(16));
            let lo0 = vreinterpretq_s8_u8(vandq_u8(raw0, mask));
            let lo1 = vreinterpretq_s8_u8(vandq_u8(raw1, mask));
            let hi0 = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0));
            let hi1 = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1));

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_off0 = ab0 * 32;
            let q_off1 = ab1 * 32;

            for t in 0..b_len {
                let x0_ptr = x_q_ptrs[t].add(q_off0);
                let x1_ptr = x_q_ptrs[t].add(q_off1);
                let dot0 =
                    neon_dot32_s8_vmull(lo0, lo1, vld1q_s8(x0_ptr), vld1q_s8(x0_ptr.add(16)));
                let dot1 =
                    neon_dot32_s8_vmull(hi0, hi1, vld1q_s8(x1_ptr), vld1q_s8(x1_ptr.add(16)));
                let sc_x0 = *x_s_ptrs[t].add(ab0);
                let sc_x1 = *x_s_ptrs[t].add(ab1);
                let bs0 = *x_b_ptrs[t].add(ab0) as f32;
                let bs1 = *x_b_ptrs[t].add(ab1) as f32;
                totals[t] += sc_x0 * (d_sc1 * (dot0 as f32) - dm_m1 * bs0);
                totals[t] += sc_x1 * (d_sc2 * (dot1 as f32) - dm_m2 * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_row_batch_q5_k_q8_0_neon_dotprod(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, x_b_ptrs) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask0f = vdupq_n_u8(0x0f);
    let bit16 = vdupq_n_u8(16);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q5_K..(b + 1) * BYTES_Q5_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let qh0 = vld1q_u8(blk.as_ptr().add(16));
        let qh1 = vld1q_u8(blk.as_ptr().add(32));
        let qs_ptr = blk.as_ptr().add(48);

        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = vdupq_n_u8(1u8 << (2 * chunk));
            let u2 = vdupq_n_u8(1u8 << (2 * chunk + 1));
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);
            let d_sc1 = d * f32::from(sc1);
            let dm_m1 = dmin * f32::from(m1);
            let d_sc2 = d * f32::from(sc2);
            let dm_m2 = dmin * f32::from(m2);

            let qp = qs_ptr.add(chunk * 32);
            let raw0 = vld1q_u8(qp);
            let raw1 = vld1q_u8(qp.add(16));
            let lo0 = vreinterpretq_s8_u8(vorrq_u8(
                vandq_u8(raw0, mask0f),
                vandq_u8(vtstq_u8(qh0, u1), bit16),
            ));
            let lo1 = vreinterpretq_s8_u8(vorrq_u8(
                vandq_u8(raw1, mask0f),
                vandq_u8(vtstq_u8(qh1, u1), bit16),
            ));
            let hi0 = vreinterpretq_s8_u8(vorrq_u8(
                vshrq_n_u8::<4>(raw0),
                vandq_u8(vtstq_u8(qh0, u2), bit16),
            ));
            let hi1 = vreinterpretq_s8_u8(vorrq_u8(
                vshrq_n_u8::<4>(raw1),
                vandq_u8(vtstq_u8(qh1, u2), bit16),
            ));

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_off0 = ab0 * 32;
            let q_off1 = ab1 * 32;

            for t in 0..b_len {
                let x0_ptr = x_q_ptrs[t].add(q_off0);
                let x1_ptr = x_q_ptrs[t].add(q_off1);
                let dot0 = vaddvq_s32(neon_sdot_s32(
                    neon_sdot_s32(zero, lo0, vld1q_s8(x0_ptr)),
                    lo1,
                    vld1q_s8(x0_ptr.add(16)),
                ));
                let dot1 = vaddvq_s32(neon_sdot_s32(
                    neon_sdot_s32(zero, hi0, vld1q_s8(x1_ptr)),
                    hi1,
                    vld1q_s8(x1_ptr.add(16)),
                ));
                let sc_x0 = *x_s_ptrs[t].add(ab0);
                let sc_x1 = *x_s_ptrs[t].add(ab1);
                let bs0 = *x_b_ptrs[t].add(ab0) as f32;
                let bs1 = *x_b_ptrs[t].add(ab1) as f32;
                totals[t] += sc_x0 * (d_sc1 * (dot0 as f32) - dm_m1 * bs0);
                totals[t] += sc_x1 * (d_sc2 * (dot1 as f32) - dm_m2 * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_row_batch_q5_k_q8_0_neon(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, x_b_ptrs) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask0f = vdupq_n_u8(0x0f);
    let bit16 = vdupq_n_u8(16);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q5_K..(b + 1) * BYTES_Q5_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let scales = &blk[4..16];
        let qh0 = vld1q_u8(blk.as_ptr().add(16));
        let qh1 = vld1q_u8(blk.as_ptr().add(32));
        let qs_ptr = blk.as_ptr().add(48);

        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = vdupq_n_u8(1u8 << (2 * chunk));
            let u2 = vdupq_n_u8(1u8 << (2 * chunk + 1));
            let (sc1, m1) = get_scale_min_k4(is, scales);
            let (sc2, m2) = get_scale_min_k4(is + 1, scales);
            let d_sc1 = d * f32::from(sc1);
            let dm_m1 = dmin * f32::from(m1);
            let d_sc2 = d * f32::from(sc2);
            let dm_m2 = dmin * f32::from(m2);

            let qp = qs_ptr.add(chunk * 32);
            let raw0 = vld1q_u8(qp);
            let raw1 = vld1q_u8(qp.add(16));
            let lo0 = vreinterpretq_s8_u8(vorrq_u8(
                vandq_u8(raw0, mask0f),
                vandq_u8(vtstq_u8(qh0, u1), bit16),
            ));
            let lo1 = vreinterpretq_s8_u8(vorrq_u8(
                vandq_u8(raw1, mask0f),
                vandq_u8(vtstq_u8(qh1, u1), bit16),
            ));
            let hi0 = vreinterpretq_s8_u8(vorrq_u8(
                vshrq_n_u8::<4>(raw0),
                vandq_u8(vtstq_u8(qh0, u2), bit16),
            ));
            let hi1 = vreinterpretq_s8_u8(vorrq_u8(
                vshrq_n_u8::<4>(raw1),
                vandq_u8(vtstq_u8(qh1, u2), bit16),
            ));

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_off0 = ab0 * 32;
            let q_off1 = ab1 * 32;

            for t in 0..b_len {
                let x0_ptr = x_q_ptrs[t].add(q_off0);
                let x1_ptr = x_q_ptrs[t].add(q_off1);
                let dot0 =
                    neon_dot32_s8_vmull(lo0, lo1, vld1q_s8(x0_ptr), vld1q_s8(x0_ptr.add(16)));
                let dot1 =
                    neon_dot32_s8_vmull(hi0, hi1, vld1q_s8(x1_ptr), vld1q_s8(x1_ptr.add(16)));
                let sc_x0 = *x_s_ptrs[t].add(ab0);
                let sc_x1 = *x_s_ptrs[t].add(ab1);
                let bs0 = *x_b_ptrs[t].add(ab0) as f32;
                let bs1 = *x_b_ptrs[t].add(ab1) as f32;
                totals[t] += sc_x0 * (d_sc1 * (dot0 as f32) - dm_m1 * bs0);
                totals[t] += sc_x1 * (d_sc2 * (dot1 as f32) - dm_m2 * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_row_batch_q6_k_q8_0_neon_dotprod(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask0f = vdupq_n_u8(0x0f);
    let mask03 = vdupq_n_u8(0x03);
    let c32 = vdupq_n_s8(32);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let blk_ptr = w_raw.as_ptr().add(b * BYTES_Q6_K);
        let d = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(208), *blk_ptr.add(209)]));

        for half in 0..2 {
            let ql_ptr = blk_ptr.add(half * 64);
            let qh_ptr = blk_ptr.add(128 + half * 32);
            let sc = core::slice::from_raw_parts(blk_ptr.add(192 + half * 8), 8);
            let base_ab = b * 8 + half * 4;
            let x_off = base_ab * 32;
            let mut g_sums = [[0i32; 4]; MAX_BATCH_TILE];

            for is in 0..2 {
                let l_off = is * 16;
                let ql0 = vld1q_u8(ql_ptr.add(l_off));
                let ql32 = vld1q_u8(ql_ptr.add(32 + l_off));
                let qh_v = vld1q_u8(qh_ptr.add(l_off));

                let q1 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vandq_u8(ql0, mask0f),
                        vshlq_n_u8::<4>(vandq_u8(qh_v, mask03)),
                    )),
                    c32,
                );
                let q2 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vandq_u8(ql32, mask0f),
                        vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<2>(qh_v), mask03)),
                    )),
                    c32,
                );
                let q3 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vshrq_n_u8::<4>(ql0),
                        vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<4>(qh_v), mask03)),
                    )),
                    c32,
                );
                let q4 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vshrq_n_u8::<4>(ql32),
                        vshlq_n_u8::<4>(vshrq_n_u8::<6>(qh_v)),
                    )),
                    c32,
                );
                let sc0 = i32::from(sc[is] as i8);
                let sc2 = i32::from(sc[is + 2] as i8);
                let sc4 = i32::from(sc[is + 4] as i8);
                let sc6 = i32::from(sc[is + 6] as i8);

                for t in 0..b_len {
                    let xh = x_q_ptrs[t].add(x_off);
                    g_sums[t][0] +=
                        sc0 * vaddvq_s32(neon_sdot_s32(zero, q1, vld1q_s8(xh.add(l_off))));
                    g_sums[t][1] +=
                        sc2 * vaddvq_s32(neon_sdot_s32(zero, q2, vld1q_s8(xh.add(32 + l_off))));
                    g_sums[t][2] +=
                        sc4 * vaddvq_s32(neon_sdot_s32(zero, q3, vld1q_s8(xh.add(64 + l_off))));
                    g_sums[t][3] +=
                        sc6 * vaddvq_s32(neon_sdot_s32(zero, q4, vld1q_s8(xh.add(96 + l_off))));
                }
            }

            for t in 0..b_len {
                let sp = x_s_ptrs[t].add(base_ab);
                for (g, &gs) in g_sums[t].iter().enumerate() {
                    totals[t] += d * *sp.add(g) * (gs as f32);
                }
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_row_batch_q6_k_q8_0_neon(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask0f = vdupq_n_u8(0x0f);
    let mask03 = vdupq_n_u8(0x03);
    let c32 = vdupq_n_s8(32);

    for b in 0..n_blocks {
        let blk_ptr = w_raw.as_ptr().add(b * BYTES_Q6_K);
        let d = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(208), *blk_ptr.add(209)]));

        for half in 0..2 {
            let ql_ptr = blk_ptr.add(half * 64);
            let qh_ptr = blk_ptr.add(128 + half * 32);
            let sc = core::slice::from_raw_parts(blk_ptr.add(192 + half * 8), 8);
            let base_ab = b * 8 + half * 4;
            let x_off = base_ab * 32;
            let mut g_sums = [[0i32; 4]; MAX_BATCH_TILE];

            for is in 0..2 {
                let l_off = is * 16;
                let ql0 = vld1q_u8(ql_ptr.add(l_off));
                let ql32 = vld1q_u8(ql_ptr.add(32 + l_off));
                let qh_v = vld1q_u8(qh_ptr.add(l_off));

                let q1 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vandq_u8(ql0, mask0f),
                        vshlq_n_u8::<4>(vandq_u8(qh_v, mask03)),
                    )),
                    c32,
                );
                let q2 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vandq_u8(ql32, mask0f),
                        vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<2>(qh_v), mask03)),
                    )),
                    c32,
                );
                let q3 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vshrq_n_u8::<4>(ql0),
                        vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<4>(qh_v), mask03)),
                    )),
                    c32,
                );
                let q4 = vsubq_s8(
                    vreinterpretq_s8_u8(vorrq_u8(
                        vshrq_n_u8::<4>(ql32),
                        vshlq_n_u8::<4>(vshrq_n_u8::<6>(qh_v)),
                    )),
                    c32,
                );
                let sc0 = i32::from(sc[is] as i8);
                let sc2 = i32::from(sc[is + 2] as i8);
                let sc4 = i32::from(sc[is + 4] as i8);
                let sc6 = i32::from(sc[is + 6] as i8);

                for t in 0..b_len {
                    let xh = x_q_ptrs[t].add(x_off);
                    g_sums[t][0] += sc0 * neon_dot16_s8_vmull(q1, vld1q_s8(xh.add(l_off)));
                    g_sums[t][1] += sc2 * neon_dot16_s8_vmull(q2, vld1q_s8(xh.add(32 + l_off)));
                    g_sums[t][2] += sc4 * neon_dot16_s8_vmull(q3, vld1q_s8(xh.add(64 + l_off)));
                    g_sums[t][3] += sc6 * neon_dot16_s8_vmull(q4, vld1q_s8(xh.add(96 + l_off)));
                }
            }

            for t in 0..b_len {
                let sp = x_s_ptrs[t].add(base_ab);
                for (g, &gs) in g_sums[t].iter().enumerate() {
                    totals[t] += d * *sp.add(g) * (gs as f32);
                }
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_row_batch_iq4_nl_q8_0_neon_dotprod(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw = vld1q_u8(w_ptr.add(2));
        let w_lo = vqtbl1q_s8(lut, vandq_u8(raw, mask));
        let w_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
        let q_off = b * QK_IQ4_NL;

        for t in 0..b_len {
            let xp = x_q_ptrs[t].add(q_off);
            let acc = neon_sdot_s32(
                neon_sdot_s32(zero, w_lo, vld1q_s8(xp)),
                w_hi,
                vld1q_s8(xp.add(16)),
            );
            totals[t] += (d_w * *x_s_ptrs[t].add(b)) * (vaddvq_s32(acc) as f32);
        }
        w_ptr = w_ptr.add(BYTES_IQ4_NL);
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_row_batch_iq4_nl_q8_0_neon(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw = vld1q_u8(w_ptr.add(2));
        let w_lo = vqtbl1q_s8(lut, vandq_u8(raw, mask));
        let w_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
        let q_off = b * QK_IQ4_NL;

        for t in 0..b_len {
            let xp = x_q_ptrs[t].add(q_off);
            let isum = neon_dot32_s8_vmull(w_lo, w_hi, vld1q_s8(xp), vld1q_s8(xp.add(16)));
            totals[t] += (d_w * *x_s_ptrs[t].add(b)) * (isum as f32);
        }
        w_ptr = w_ptr.add(BYTES_IQ4_NL);
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_row_batch_iq4_xs_q8_0_neon_dotprod(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ4_XS..(b + 1) * BYTES_IQ4_XS);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let scales_h = u16::from_le_bytes([blk[2], blk[3]]);
        let scales_l = &blk[4..8];
        let qs_ptr = blk.as_ptr().add(8);

        for ib in 0..8 {
            let ls = (u16::from((scales_l[ib / 2] >> (4 * (ib % 2))) & 0x0f))
                | (((scales_h >> (2 * ib)) & 3) << 4);
            let dl = d * (i32::from(ls) - 32) as f32;
            let raw = vld1q_u8(qs_ptr.add(ib * 16));
            let w_lo = vqtbl1q_s8(lut, vandq_u8(raw, mask));
            let w_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
            let ab = b * 8 + ib;
            let q_off = ab * 32;

            for t in 0..b_len {
                let xp = x_q_ptrs[t].add(q_off);
                let acc = neon_sdot_s32(
                    neon_sdot_s32(zero, w_lo, vld1q_s8(xp)),
                    w_hi,
                    vld1q_s8(xp.add(16)),
                );
                totals[t] += (dl * *x_s_ptrs[t].add(ab)) * (vaddvq_s32(acc) as f32);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_row_batch_iq4_xs_q8_0_neon(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ4_XS..(b + 1) * BYTES_IQ4_XS);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let scales_h = u16::from_le_bytes([blk[2], blk[3]]);
        let scales_l = &blk[4..8];
        let qs_ptr = blk.as_ptr().add(8);

        for ib in 0..8 {
            let ls = (u16::from((scales_l[ib / 2] >> (4 * (ib % 2))) & 0x0f))
                | (((scales_h >> (2 * ib)) & 3) << 4);
            let dl = d * (i32::from(ls) - 32) as f32;
            let raw = vld1q_u8(qs_ptr.add(ib * 16));
            let w_lo = vqtbl1q_s8(lut, vandq_u8(raw, mask));
            let w_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
            let ab = b * 8 + ib;
            let q_off = ab * 32;

            for t in 0..b_len {
                let xp = x_q_ptrs[t].add(q_off);
                let isum = neon_dot32_s8_vmull(w_lo, w_hi, vld1q_s8(xp), vld1q_s8(xp.add(16)));
                totals[t] += (dl * *x_s_ptrs[t].add(ab)) * (isum as f32);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_row_batch_ptq1_0_f32_neon(
    w_raw: &[u8],
    xs: &[&[f32]],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = xs.len();
    let x_ptrs = hoist_f32_ptrs(xs);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let mask_ff = vdupq_n_u16(0x00ff);
    let one_s32 = vdupq_n_s32(1);

    for b in 0..n_blocks {
        let d = f16_to_f32(u16::from_le_bytes([*w_ptr.add(26), *w_ptr.add(27)]));
        let x_off = b * QK_PTQ1_0;
        let mut acc = [vdupq_n_f32(0.0); MAX_BATCH_TILE];

        // Stage 1: unpack 16 bytes -> 5 planes of 16 trits ONCE, FMA across all B tokens.
        let v16 = vld1q_u8(w_ptr);
        let mut lo = vmovl_u8(vget_low_u8(v16));
        let mut hi = vmovl_u8(vget_high_u8(v16));
        for m in 0..5 {
            let p_lo = vaddq_u16(lo, vaddq_u16(lo, lo));
            let p_hi = vaddq_u16(hi, vaddq_u16(hi, hi));
            let t_lo = vshrq_n_u16::<8>(p_lo);
            let t_hi = vshrq_n_u16::<8>(p_hi);

            let f0 = vcvtq_f32_s32(vsubq_s32(
                vreinterpretq_s32_u32(vmovl_u16(vget_low_u16(t_lo))),
                one_s32,
            ));
            let f1 = vcvtq_f32_s32(vsubq_s32(
                vreinterpretq_s32_u32(vmovl_u16(vget_high_u16(t_lo))),
                one_s32,
            ));
            let f2 = vcvtq_f32_s32(vsubq_s32(
                vreinterpretq_s32_u32(vmovl_u16(vget_low_u16(t_hi))),
                one_s32,
            ));
            let f3 = vcvtq_f32_s32(vsubq_s32(
                vreinterpretq_s32_u32(vmovl_u16(vget_high_u16(t_hi))),
                one_s32,
            ));

            let plane_off = x_off + m * 16;
            for t in 0..b_len {
                let xp = x_ptrs[t].add(plane_off);
                let mut a = acc[t];
                a = vfmaq_f32(a, f0, vld1q_f32(xp));
                a = vfmaq_f32(a, f1, vld1q_f32(xp.add(4)));
                a = vfmaq_f32(a, f2, vld1q_f32(xp.add(8)));
                a = vfmaq_f32(a, f3, vld1q_f32(xp.add(12)));
                acc[t] = a;
            }
            lo = vandq_u16(p_lo, mask_ff);
            hi = vandq_u16(p_hi, mask_ff);
        }

        // Stage 2: unpack 8 bytes -> 5 planes of 8 trits ONCE.
        let mut s2 = vmovl_u8(vld1_u8(w_ptr.add(16)));
        for m in 0..5 {
            let p = vaddq_u16(s2, vaddq_u16(s2, s2));
            let t_u16 = vshrq_n_u16::<8>(p);
            let f0 = vcvtq_f32_s32(vsubq_s32(
                vreinterpretq_s32_u32(vmovl_u16(vget_low_u16(t_u16))),
                one_s32,
            ));
            let f1 = vcvtq_f32_s32(vsubq_s32(
                vreinterpretq_s32_u32(vmovl_u16(vget_high_u16(t_u16))),
                one_s32,
            ));
            let plane_off = x_off + 80 + m * 8;
            for t in 0..b_len {
                let xp = x_ptrs[t].add(plane_off);
                let mut a = acc[t];
                a = vfmaq_f32(a, f0, vld1q_f32(xp));
                a = vfmaq_f32(a, f1, vld1q_f32(xp.add(4)));
                acc[t] = a;
            }
            s2 = vandq_u16(p, mask_ff);
        }

        // Stage 3: 8 tail weights via LUT ONCE.
        let lt0 = PTQ1_0_TRIT_LUT[usize::from(*w_ptr.add(24))];
        let lt1 = PTQ1_0_TRIT_LUT[usize::from(*w_ptr.add(25))];
        let tf = [
            f32::from(lt0[0]),
            f32::from(lt1[0]),
            f32::from(lt0[1]),
            f32::from(lt1[1]),
            f32::from(lt0[2]),
            f32::from(lt1[2]),
            f32::from(lt0[3]),
            f32::from(lt1[3]),
        ];
        let tail_off = x_off + 120;
        for t in 0..b_len {
            let xp = x_ptrs[t].add(tail_off);
            let tail = tf[0] * *xp
                + tf[1] * *xp.add(1)
                + tf[2] * *xp.add(2)
                + tf[3] * *xp.add(3)
                + tf[4] * *xp.add(4)
                + tf[5] * *xp.add(5)
                + tf[6] * *xp.add(6)
                + tf[7] * *xp.add(7);
            totals[t] += (vaddvq_f32(acc[t]) + tail) * d;
        }
        w_ptr = w_ptr.add(BYTES_PTQ1_0);
    }
    totals
}

// ----------------------------------------------------------------------------
// 5c. x86_64 AVX-512VNNI (`vpdpbusd`) & AVX2 Multi-Token Weight-Reuse Kernels
// ----------------------------------------------------------------------------

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_row_batch_q8_0_q8_0_avx512(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let zero256 = _mm256_setzero_si256();

    for b in 0..n_blocks {
        let d_w = f16_to_f32_avx512(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let vw = _mm256_loadu_si256(w_ptr.add(2) as *const __m256i);
        let aw = _mm256_sign_epi8(vw, vw);
        let q_off = b * QK_Q8_0;

        for t in 0..b_len {
            let vx = _mm256_loadu_si256(x_q_ptrs[t].add(q_off) as *const __m256i);
            let sx = _mm256_sign_epi8(vx, vw);
            let isum = avx2_hsum_i32(_mm256_dpbusd_epi32(zero256, aw, sx));
            totals[t] += (d_w * *x_s_ptrs[t].add(b)) * (isum as f32);
        }
        w_ptr = w_ptr.add(BYTES_Q8_0);
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_row_batch_q8_0_q8_0_avx2(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let vw = _mm256_loadu_si256(w_ptr.add(2) as *const __m256i);
        let aw = _mm256_sign_epi8(vw, vw);
        let q_off = b * QK_Q8_0;

        for t in 0..b_len {
            let vx = _mm256_loadu_si256(x_q_ptrs[t].add(q_off) as *const __m256i);
            let sx = _mm256_sign_epi8(vx, vw);
            let isum = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(aw, sx), ones));
            totals[t] += (d_w * *x_s_ptrs[t].add(b)) * (isum as f32);
        }
        w_ptr = w_ptr.add(BYTES_Q8_0);
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_row_batch_q4_0_q8_0_avx512(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, x_b_ptrs) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let mask0f = _mm256_set1_epi8(0x0f);
    let zero256 = _mm256_setzero_si256();

    for b in 0..n_blocks {
        let d_w = f16_to_f32_avx512(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw128 = _mm_loadu_si128(w_ptr.add(2) as *const __m128i);
        let w_u8 = _mm256_and_si256(
            _mm256_set_m128i(_mm_srli_epi16::<4>(raw128), raw128),
            mask0f,
        );
        let q_off = b * QK_Q4_0;

        for t in 0..b_len {
            let vx = _mm256_loadu_si256(x_q_ptrs[t].add(q_off) as *const __m256i);
            let isum =
                avx2_hsum_i32(_mm256_dpbusd_epi32(zero256, w_u8, vx)) - 8 * *x_b_ptrs[t].add(b);
            totals[t] += (d_w * *x_s_ptrs[t].add(b)) * (isum as f32);
        }
        w_ptr = w_ptr.add(BYTES_Q4_0);
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_row_batch_q4_0_q8_0_avx2(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, x_b_ptrs) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let mask128 = _mm_set1_epi8(0x0f);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw128 = _mm_loadu_si128(w_ptr.add(2) as *const __m128i);
        let lo128 = _mm_and_si128(raw128, mask128);
        let hi128 = _mm_and_si128(_mm_srli_epi16::<4>(raw128), mask128);
        let w_u8 = _mm256_set_m128i(hi128, lo128);
        let q_off = b * QK_Q4_0;

        for t in 0..b_len {
            let vx = _mm256_loadu_si256(x_q_ptrs[t].add(q_off) as *const __m256i);
            let p16 = _mm256_maddubs_epi16(w_u8, vx);
            let isum = avx2_hsum_i32(_mm256_madd_epi16(p16, ones)) - 8 * *x_b_ptrs[t].add(b);
            totals[t] += (d_w * *x_s_ptrs[t].add(b)) * (isum as f32);
        }
        w_ptr = w_ptr.add(BYTES_Q4_0);
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_row_batch_q4_k_q8_0_avx512(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, x_b_ptrs) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask0f = _mm256_set1_epi8(0x0f);
    let zero256 = _mm256_setzero_si256();

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q4_K..(b + 1) * BYTES_Q4_K);
        let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32_avx512(u16::from_le_bytes([blk[2], blk[3]]));
        let (sc, mins) = unpack_k4_scales_mins(&blk[4..16]);
        let qs_ptr = blk.as_ptr().add(16);

        for chunk in 0..4 {
            let is = chunk * 2;
            let d_sc1 = d * f32::from(sc[is]);
            let dm_m1 = dmin * f32::from(mins[is]);
            let d_sc2 = d * f32::from(sc[is + 1]);
            let dm_m2 = dmin * f32::from(mins[is + 1]);

            let raw = _mm256_loadu_si256(qs_ptr.add(chunk * 32) as *const __m256i);
            let lo = _mm256_and_si256(raw, mask0f);
            let hi = _mm256_and_si256(_mm256_srli_epi16::<4>(raw), mask0f);

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_off0 = ab0 * 32;
            let q_off1 = ab1 * 32;

            for t in 0..b_len {
                let x0 = _mm256_loadu_si256(x_q_ptrs[t].add(q_off0) as *const __m256i);
                let x1 = _mm256_loadu_si256(x_q_ptrs[t].add(q_off1) as *const __m256i);
                let dot0 = avx2_hsum_i32(_mm256_dpbusd_epi32(zero256, lo, x0));
                let dot1 = avx2_hsum_i32(_mm256_dpbusd_epi32(zero256, hi, x1));
                let sc_x0 = *x_s_ptrs[t].add(ab0);
                let sc_x1 = *x_s_ptrs[t].add(ab1);
                let bs0 = *x_b_ptrs[t].add(ab0) as f32;
                let bs1 = *x_b_ptrs[t].add(ab1) as f32;
                totals[t] += sc_x0 * (d_sc1 * (dot0 as f32) - dm_m1 * bs0);
                totals[t] += sc_x1 * (d_sc2 * (dot1 as f32) - dm_m2 * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_row_batch_q4_k_q8_0_avx2(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, x_b_ptrs) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask0f = _mm256_set1_epi8(0x0f);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q4_K..(b + 1) * BYTES_Q4_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let (sc, mins) = unpack_k4_scales_mins(&blk[4..16]);
        let qs_ptr = blk.as_ptr().add(16);

        for chunk in 0..4 {
            let is = chunk * 2;
            let d_sc1 = d * f32::from(sc[is]);
            let dm_m1 = dmin * f32::from(mins[is]);
            let d_sc2 = d * f32::from(sc[is + 1]);
            let dm_m2 = dmin * f32::from(mins[is + 1]);

            let raw = _mm256_loadu_si256(qs_ptr.add(chunk * 32) as *const __m256i);
            let lo = _mm256_and_si256(raw, mask0f);
            let hi = _mm256_and_si256(_mm256_srli_epi16::<4>(raw), mask0f);

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_off0 = ab0 * 32;
            let q_off1 = ab1 * 32;

            for t in 0..b_len {
                let x0 = _mm256_loadu_si256(x_q_ptrs[t].add(q_off0) as *const __m256i);
                let x1 = _mm256_loadu_si256(x_q_ptrs[t].add(q_off1) as *const __m256i);
                let dot0 = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(lo, x0), ones));
                let dot1 = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(hi, x1), ones));
                let sc_x0 = *x_s_ptrs[t].add(ab0);
                let sc_x1 = *x_s_ptrs[t].add(ab1);
                let bs0 = *x_b_ptrs[t].add(ab0) as f32;
                let bs1 = *x_b_ptrs[t].add(ab1) as f32;
                totals[t] += sc_x0 * (d_sc1 * (dot0 as f32) - dm_m1 * bs0);
                totals[t] += sc_x1 * (d_sc2 * (dot1 as f32) - dm_m2 * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_row_batch_q5_k_q8_0_avx512(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, x_b_ptrs) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask0f = _mm256_set1_epi8(0x0f);
    let bit16 = _mm256_set1_epi8(16);
    let zero256 = _mm256_setzero_si256();

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q5_K..(b + 1) * BYTES_Q5_K);
        let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32_avx512(u16::from_le_bytes([blk[2], blk[3]]));
        let (sc, mins) = unpack_k4_scales_mins(&blk[4..16]);
        let qh = _mm256_loadu_si256(blk.as_ptr().add(16) as *const __m256i);
        let qs_ptr = blk.as_ptr().add(48);

        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = _mm256_set1_epi8((1u8 << (2 * chunk)) as i8);
            let u2 = _mm256_set1_epi8((1u8 << (2 * chunk + 1)) as i8);
            let d_sc1 = d * f32::from(sc[is]);
            let dm_m1 = dmin * f32::from(mins[is]);
            let d_sc2 = d * f32::from(sc[is + 1]);
            let dm_m2 = dmin * f32::from(mins[is + 1]);

            let raw = _mm256_loadu_si256(qs_ptr.add(chunk * 32) as *const __m256i);
            let h1 =
                _mm256_andnot_si256(_mm256_cmpeq_epi8(_mm256_and_si256(qh, u1), zero256), bit16);
            let h2 =
                _mm256_andnot_si256(_mm256_cmpeq_epi8(_mm256_and_si256(qh, u2), zero256), bit16);
            let lo = _mm256_or_si256(_mm256_and_si256(raw, mask0f), h1);
            let hi = _mm256_or_si256(_mm256_and_si256(_mm256_srli_epi16::<4>(raw), mask0f), h2);

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_off0 = ab0 * 32;
            let q_off1 = ab1 * 32;

            for t in 0..b_len {
                let x0 = _mm256_loadu_si256(x_q_ptrs[t].add(q_off0) as *const __m256i);
                let x1 = _mm256_loadu_si256(x_q_ptrs[t].add(q_off1) as *const __m256i);
                let dot0 = avx2_hsum_i32(_mm256_dpbusd_epi32(zero256, lo, x0));
                let dot1 = avx2_hsum_i32(_mm256_dpbusd_epi32(zero256, hi, x1));
                let sc_x0 = *x_s_ptrs[t].add(ab0);
                let sc_x1 = *x_s_ptrs[t].add(ab1);
                let bs0 = *x_b_ptrs[t].add(ab0) as f32;
                let bs1 = *x_b_ptrs[t].add(ab1) as f32;
                totals[t] += sc_x0 * (d_sc1 * (dot0 as f32) - dm_m1 * bs0);
                totals[t] += sc_x1 * (d_sc2 * (dot1 as f32) - dm_m2 * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_row_batch_q5_k_q8_0_avx2(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, x_b_ptrs) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask0f = _mm256_set1_epi8(0x0f);
    let bit16 = _mm256_set1_epi8(16);
    let zero256 = _mm256_setzero_si256();
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_Q5_K..(b + 1) * BYTES_Q5_K);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
        let (sc, mins) = unpack_k4_scales_mins(&blk[4..16]);
        let qh = _mm256_loadu_si256(blk.as_ptr().add(16) as *const __m256i);
        let qs_ptr = blk.as_ptr().add(48);

        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = _mm256_set1_epi8((1u8 << (2 * chunk)) as i8);
            let u2 = _mm256_set1_epi8((1u8 << (2 * chunk + 1)) as i8);
            let d_sc1 = d * f32::from(sc[is]);
            let dm_m1 = dmin * f32::from(mins[is]);
            let d_sc2 = d * f32::from(sc[is + 1]);
            let dm_m2 = dmin * f32::from(mins[is + 1]);

            let raw = _mm256_loadu_si256(qs_ptr.add(chunk * 32) as *const __m256i);
            let h1 =
                _mm256_andnot_si256(_mm256_cmpeq_epi8(_mm256_and_si256(qh, u1), zero256), bit16);
            let h2 =
                _mm256_andnot_si256(_mm256_cmpeq_epi8(_mm256_and_si256(qh, u2), zero256), bit16);
            let lo = _mm256_or_si256(_mm256_and_si256(raw, mask0f), h1);
            let hi = _mm256_or_si256(_mm256_and_si256(_mm256_srli_epi16::<4>(raw), mask0f), h2);

            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let q_off0 = ab0 * 32;
            let q_off1 = ab1 * 32;

            for t in 0..b_len {
                let x0 = _mm256_loadu_si256(x_q_ptrs[t].add(q_off0) as *const __m256i);
                let x1 = _mm256_loadu_si256(x_q_ptrs[t].add(q_off1) as *const __m256i);
                let dot0 = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(lo, x0), ones));
                let dot1 = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(hi, x1), ones));
                let sc_x0 = *x_s_ptrs[t].add(ab0);
                let sc_x1 = *x_s_ptrs[t].add(ab1);
                let bs0 = *x_b_ptrs[t].add(ab0) as f32;
                let bs1 = *x_b_ptrs[t].add(ab1) as f32;
                totals[t] += sc_x0 * (d_sc1 * (dot0 as f32) - dm_m1 * bs0);
                totals[t] += sc_x1 * (d_sc2 * (dot1 as f32) - dm_m2 * bs1);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_row_batch_q6_k_q8_0_avx512(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask0f = _mm256_set1_epi8(0x0f);
    let mask03 = _mm256_set1_epi8(0x03);
    let mask0c = _mm256_set1_epi8(0x0c);
    let mask30 = _mm256_set1_epi8(0x30);
    let c32 = _mm256_set1_epi8(32);
    let zero256 = _mm256_setzero_si256();

    for b in 0..n_blocks {
        let blk_ptr = w_raw.as_ptr().add(b * BYTES_Q6_K);
        let d = f16_to_f32_avx512(u16::from_le_bytes([*blk_ptr.add(208), *blk_ptr.add(209)]));

        for half in 0..2 {
            let ql_ptr = blk_ptr.add(half * 64);
            let qh_ptr = blk_ptr.add(128 + half * 32);
            let sc = core::slice::from_raw_parts(blk_ptr.add(192 + half * 8), 8);
            let base_ab = b * 8 + half * 4;
            let x_off = base_ab * 32;

            let ql0 = _mm256_loadu_si256(ql_ptr as *const __m256i);
            let ql32 = _mm256_loadu_si256(ql_ptr.add(32) as *const __m256i);
            let qh_v = _mm256_loadu_si256(qh_ptr as *const __m256i);

            let qs = [
                _mm256_sub_epi8(
                    _mm256_or_si256(
                        _mm256_and_si256(ql0, mask0f),
                        _mm256_slli_epi16::<4>(_mm256_and_si256(qh_v, mask03)),
                    ),
                    c32,
                ),
                _mm256_sub_epi8(
                    _mm256_or_si256(
                        _mm256_and_si256(ql32, mask0f),
                        _mm256_slli_epi16::<2>(_mm256_and_si256(qh_v, mask0c)),
                    ),
                    c32,
                ),
                _mm256_sub_epi8(
                    _mm256_or_si256(
                        _mm256_and_si256(_mm256_srli_epi16::<4>(ql0), mask0f),
                        _mm256_and_si256(qh_v, mask30),
                    ),
                    c32,
                ),
                _mm256_sub_epi8(
                    _mm256_or_si256(
                        _mm256_and_si256(_mm256_srli_epi16::<4>(ql32), mask0f),
                        _mm256_and_si256(_mm256_srli_epi16::<2>(qh_v), mask30),
                    ),
                    c32,
                ),
            ];
            let aqs = [
                _mm256_abs_epi8(qs[0]),
                _mm256_abs_epi8(qs[1]),
                _mm256_abs_epi8(qs[2]),
                _mm256_abs_epi8(qs[3]),
            ];

            for t in 0..b_len {
                let xh = x_q_ptrs[t].add(x_off);
                let sp = x_s_ptrs[t].add(base_ab);
                for g in 0..4 {
                    let vx = _mm256_loadu_si256(xh.add(g * 32) as *const __m256i);
                    let sx = _mm256_sign_epi8(vx, qs[g]);
                    let p32 = _mm256_dpbusd_epi32(zero256, aqs[g], sx);
                    let lo_sum = avx2_hsum_i32_128(_mm256_castsi256_si128(p32));
                    let hi_sum = avx2_hsum_i32_128(_mm256_extracti128_si256::<1>(p32));
                    let gs = i32::from(sc[g * 2] as i8) * lo_sum
                        + i32::from(sc[g * 2 + 1] as i8) * hi_sum;
                    totals[t] += d * *sp.add(g) * (gs as f32);
                }
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_row_batch_q6_k_q8_0_avx2(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask0f = _mm256_set1_epi8(0x0f);
    let mask03 = _mm256_set1_epi8(0x03);
    let mask0c = _mm256_set1_epi8(0x0c);
    let mask30 = _mm256_set1_epi8(0x30);
    let c32 = _mm256_set1_epi8(32);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let blk_ptr = w_raw.as_ptr().add(b * BYTES_Q6_K);
        let d = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(208), *blk_ptr.add(209)]));

        for half in 0..2 {
            let ql_ptr = blk_ptr.add(half * 64);
            let qh_ptr = blk_ptr.add(128 + half * 32);
            let sc = core::slice::from_raw_parts(blk_ptr.add(192 + half * 8), 8);
            let base_ab = b * 8 + half * 4;
            let x_off = base_ab * 32;

            let ql0 = _mm256_loadu_si256(ql_ptr as *const __m256i);
            let ql32 = _mm256_loadu_si256(ql_ptr.add(32) as *const __m256i);
            let qh_v = _mm256_loadu_si256(qh_ptr as *const __m256i);

            let qs = [
                _mm256_sub_epi8(
                    _mm256_or_si256(
                        _mm256_and_si256(ql0, mask0f),
                        _mm256_slli_epi16::<4>(_mm256_and_si256(qh_v, mask03)),
                    ),
                    c32,
                ),
                _mm256_sub_epi8(
                    _mm256_or_si256(
                        _mm256_and_si256(ql32, mask0f),
                        _mm256_slli_epi16::<2>(_mm256_and_si256(qh_v, mask0c)),
                    ),
                    c32,
                ),
                _mm256_sub_epi8(
                    _mm256_or_si256(
                        _mm256_and_si256(_mm256_srli_epi16::<4>(ql0), mask0f),
                        _mm256_and_si256(qh_v, mask30),
                    ),
                    c32,
                ),
                _mm256_sub_epi8(
                    _mm256_or_si256(
                        _mm256_and_si256(_mm256_srli_epi16::<4>(ql32), mask0f),
                        _mm256_and_si256(_mm256_srli_epi16::<2>(qh_v), mask30),
                    ),
                    c32,
                ),
            ];
            let aqs = [
                _mm256_abs_epi8(qs[0]),
                _mm256_abs_epi8(qs[1]),
                _mm256_abs_epi8(qs[2]),
                _mm256_abs_epi8(qs[3]),
            ];

            for t in 0..b_len {
                let xh = x_q_ptrs[t].add(x_off);
                let sp = x_s_ptrs[t].add(base_ab);
                for g in 0..4 {
                    let vx = _mm256_loadu_si256(xh.add(g * 32) as *const __m256i);
                    let sx = _mm256_sign_epi8(vx, qs[g]);
                    let p32 = _mm256_madd_epi16(_mm256_maddubs_epi16(aqs[g], sx), ones);
                    let lo_sum = avx2_hsum_i32_128(_mm256_castsi256_si128(p32));
                    let hi_sum = avx2_hsum_i32_128(_mm256_extracti128_si256::<1>(p32));
                    let gs = i32::from(sc[g * 2] as i8) * lo_sum
                        + i32::from(sc[g * 2 + 1] as i8) * hi_sum;
                    totals[t] += d * *sp.add(g) * (gs as f32);
                }
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_row_batch_iq4_nl_q8_0_avx512(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let lut256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(KVALUES_IQ4NL.as_ptr() as *const __m128i));
    let mask0f = _mm256_set1_epi8(0x0f);
    let zero256 = _mm256_setzero_si256();

    for b in 0..n_blocks {
        let d_w = f16_to_f32_avx512(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw128 = _mm_loadu_si128(w_ptr.add(2) as *const __m128i);
        let idx = _mm256_and_si256(
            _mm256_set_m128i(_mm_srli_epi16::<4>(raw128), raw128),
            mask0f,
        );
        let vw = _mm256_shuffle_epi8(lut256, idx);
        let aw = _mm256_abs_epi8(vw);
        let q_off = b * QK_IQ4_NL;

        for t in 0..b_len {
            let vx = _mm256_loadu_si256(x_q_ptrs[t].add(q_off) as *const __m256i);
            let sx = _mm256_sign_epi8(vx, vw);
            let isum = avx2_hsum_i32(_mm256_dpbusd_epi32(zero256, aw, sx));
            totals[t] += (d_w * *x_s_ptrs[t].add(b)) * (isum as f32);
        }
        w_ptr = w_ptr.add(BYTES_IQ4_NL);
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_row_batch_iq4_nl_q8_0_avx2(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let lut256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(KVALUES_IQ4NL.as_ptr() as *const __m128i));
    let mask128 = _mm_set1_epi8(0x0f);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let d_w = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw128 = _mm_loadu_si128(w_ptr.add(2) as *const __m128i);
        let lo128 = _mm_and_si128(raw128, mask128);
        let hi128 = _mm_and_si128(_mm_srli_epi16::<4>(raw128), mask128);
        let vw = _mm256_shuffle_epi8(lut256, _mm256_set_m128i(hi128, lo128));
        let aw = _mm256_abs_epi8(vw);
        let q_off = b * QK_IQ4_NL;

        for t in 0..b_len {
            let vx = _mm256_loadu_si256(x_q_ptrs[t].add(q_off) as *const __m256i);
            let sx = _mm256_sign_epi8(vx, vw);
            let isum = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(aw, sx), ones));
            totals[t] += (d_w * *x_s_ptrs[t].add(b)) * (isum as f32);
        }
        w_ptr = w_ptr.add(BYTES_IQ4_NL);
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_row_batch_iq4_xs_q8_0_avx512(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let lut256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(KVALUES_IQ4NL.as_ptr() as *const __m128i));
    let mask0f = _mm256_set1_epi8(0x0f);
    let zero256 = _mm256_setzero_si256();

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ4_XS..(b + 1) * BYTES_IQ4_XS);
        let d = f16_to_f32_avx512(u16::from_le_bytes([blk[0], blk[1]]));
        let scales_h = u16::from_le_bytes([blk[2], blk[3]]);
        let scales_l = &blk[4..8];
        let qs_ptr = blk.as_ptr().add(8);

        for ib in 0..8 {
            let ls = (u16::from((scales_l[ib / 2] >> (4 * (ib % 2))) & 0x0f))
                | (((scales_h >> (2 * ib)) & 3) << 4);
            let dl = d * (i32::from(ls) - 32) as f32;
            let raw128 = _mm_loadu_si128(qs_ptr.add(ib * 16) as *const __m128i);
            let idx = _mm256_and_si256(
                _mm256_set_m128i(_mm_srli_epi16::<4>(raw128), raw128),
                mask0f,
            );
            let vw = _mm256_shuffle_epi8(lut256, idx);
            let aw = _mm256_abs_epi8(vw);
            let ab = b * 8 + ib;
            let q_off = ab * 32;

            for t in 0..b_len {
                let vx = _mm256_loadu_si256(x_q_ptrs[t].add(q_off) as *const __m256i);
                let sx = _mm256_sign_epi8(vx, vw);
                let isum = avx2_hsum_i32(_mm256_dpbusd_epi32(zero256, aw, sx));
                totals[t] += (dl * *x_s_ptrs[t].add(ab)) * (isum as f32);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn vec_dot_row_batch_iq4_xs_q8_0_avx2(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let lut256 =
        _mm256_broadcastsi128_si256(_mm_loadu_si128(KVALUES_IQ4NL.as_ptr() as *const __m128i));
    let mask128 = _mm_set1_epi8(0x0f);
    let ones = _mm256_set1_epi16(1);

    for b in 0..n_blocks {
        let blk = w_raw.get_unchecked(b * BYTES_IQ4_XS..(b + 1) * BYTES_IQ4_XS);
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let scales_h = u16::from_le_bytes([blk[2], blk[3]]);
        let scales_l = &blk[4..8];
        let qs_ptr = blk.as_ptr().add(8);

        for ib in 0..8 {
            let ls = (u16::from((scales_l[ib / 2] >> (4 * (ib % 2))) & 0x0f))
                | (((scales_h >> (2 * ib)) & 3) << 4);
            let dl = d * (i32::from(ls) - 32) as f32;
            let raw128 = _mm_loadu_si128(qs_ptr.add(ib * 16) as *const __m128i);
            let lo128 = _mm_and_si128(raw128, mask128);
            let hi128 = _mm_and_si128(_mm_srli_epi16::<4>(raw128), mask128);
            let vw = _mm256_shuffle_epi8(lut256, _mm256_set_m128i(hi128, lo128));
            let aw = _mm256_abs_epi8(vw);
            let ab = b * 8 + ib;
            let q_off = ab * 32;

            for t in 0..b_len {
                let vx = _mm256_loadu_si256(x_q_ptrs[t].add(q_off) as *const __m256i);
                let sx = _mm256_sign_epi8(vx, vw);
                let isum = avx2_hsum_i32(_mm256_madd_epi16(_mm256_maddubs_epi16(aw, sx), ones));
                totals[t] += (dl * *x_s_ptrs[t].add(ab)) * (isum as f32);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_row_batch_ptq1_0_f32_avx512(
    w_raw: &[u8],
    xs: &[&[f32]],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = xs.len();
    let x_ptrs = hoist_f32_ptrs(xs);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let mask_ff_256 = _mm256_set1_epi16(0x00ff);
    let mask_ff_128 = _mm_set1_epi16(0x00ff);
    let one_i32_512 = _mm512_set1_epi32(1);

    for b in 0..n_blocks {
        let d = f16_to_f32_avx512(u16::from_le_bytes([*w_ptr.add(26), *w_ptr.add(27)]));
        let x_off = b * QK_PTQ1_0;
        let mut acc = [_mm512_setzero_ps(); MAX_BATCH_TILE];

        // Stage 1: 16 bytes -> 5 planes of 16 trits (80 weights).
        let mut v16 = _mm256_cvtepu8_epi16(_mm_loadu_si128(w_ptr as *const __m128i));
        for m in 0..5 {
            let prod = _mm256_add_epi16(v16, _mm256_add_epi16(v16, v16));
            let tf = _mm512_cvtepi32_ps(_mm512_sub_epi32(
                _mm512_cvtepu16_epi32(_mm256_srli_epi16::<8>(prod)),
                one_i32_512,
            ));
            let plane_off = x_off + m * 16;
            for t in 0..b_len {
                acc[t] = _mm512_fmadd_ps(tf, _mm512_loadu_ps(x_ptrs[t].add(plane_off)), acc[t]);
            }
            v16 = _mm256_and_si256(prod, mask_ff_256);
        }

        // Stage 2: 8 bytes -> 5 planes of 8 trits paired into 16-wide ZMM planes.
        let mut v8 = _mm_cvtepu8_epi16(_mm_loadl_epi64(w_ptr.add(16) as *const __m128i));
        let p0 = _mm_add_epi16(v8, _mm_add_epi16(v8, v8));
        let s0 = _mm_srli_epi16::<8>(p0);
        v8 = _mm_and_si128(p0, mask_ff_128);
        let p1 = _mm_add_epi16(v8, _mm_add_epi16(v8, v8));
        let s1 = _mm_srli_epi16::<8>(p1);
        v8 = _mm_and_si128(p1, mask_ff_128);
        let f_s01 = _mm512_cvtepi32_ps(_mm512_sub_epi32(
            _mm512_cvtepu16_epi32(_mm256_set_m128i(s1, s0)),
            one_i32_512,
        ));
        for t in 0..b_len {
            acc[t] = _mm512_fmadd_ps(f_s01, _mm512_loadu_ps(x_ptrs[t].add(x_off + 80)), acc[t]);
        }

        let p2 = _mm_add_epi16(v8, _mm_add_epi16(v8, v8));
        let s2 = _mm_srli_epi16::<8>(p2);
        v8 = _mm_and_si128(p2, mask_ff_128);
        let p3 = _mm_add_epi16(v8, _mm_add_epi16(v8, v8));
        let s3 = _mm_srli_epi16::<8>(p3);
        v8 = _mm_and_si128(p3, mask_ff_128);
        let f_s23 = _mm512_cvtepi32_ps(_mm512_sub_epi32(
            _mm512_cvtepu16_epi32(_mm256_set_m128i(s3, s2)),
            one_i32_512,
        ));
        for t in 0..b_len {
            acc[t] = _mm512_fmadd_ps(f_s23, _mm512_loadu_ps(x_ptrs[t].add(x_off + 96)), acc[t]);
        }

        let p4 = _mm_add_epi16(v8, _mm_add_epi16(v8, v8));
        let s4 = _mm_srli_epi16::<8>(p4);
        let b0 = u16::from(*w_ptr.add(24));
        let b1 = u16::from(*w_ptr.add(25));
        let q0_0 = b0 * 3;
        let q1_0 = b1 * 3;
        let q0_1 = (q0_0 & 0xff) * 3;
        let q1_1 = (q1_0 & 0xff) * 3;
        let q0_2 = (q0_1 & 0xff) * 3;
        let q1_2 = (q1_1 & 0xff) * 3;
        let q0_3 = (q0_2 & 0xff) * 3;
        let q1_3 = (q1_2 & 0xff) * 3;
        let t_tail = _mm_set_epi16(
            (q1_3 >> 8) as i16,
            (q0_3 >> 8) as i16,
            (q1_2 >> 8) as i16,
            (q0_2 >> 8) as i16,
            (q1_1 >> 8) as i16,
            (q0_1 >> 8) as i16,
            (q1_0 >> 8) as i16,
            (q0_0 >> 8) as i16,
        );
        let f_s4_tail = _mm512_cvtepi32_ps(_mm512_sub_epi32(
            _mm512_cvtepu16_epi32(_mm256_set_m128i(t_tail, s4)),
            one_i32_512,
        ));
        for t in 0..b_len {
            acc[t] = _mm512_fmadd_ps(
                f_s4_tail,
                _mm512_loadu_ps(x_ptrs[t].add(x_off + 112)),
                acc[t],
            );
            totals[t] += _mm512_reduce_add_ps(acc[t]) * d;
        }
        w_ptr = w_ptr.add(BYTES_PTQ1_0);
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn vec_dot_row_batch_ptq1_0_f32_avx2(
    w_raw: &[u8],
    xs: &[&[f32]],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::x86_64::*;
    let b_len = xs.len();
    let x_ptrs = hoist_f32_ptrs(xs);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mut w_ptr = w_raw.as_ptr();
    let mask_ff = _mm256_set1_epi16(0x00ff);
    let mask_ff_128 = _mm_set1_epi16(0x00ff);
    let one_i32 = _mm256_set1_epi32(1);

    for b in 0..n_blocks {
        let d = f16_to_f32(u16::from_le_bytes([*w_ptr.add(26), *w_ptr.add(27)]));
        let x_off = b * QK_PTQ1_0;
        let mut acc = [_mm256_setzero_ps(); MAX_BATCH_TILE];

        // Stage 1: 16 bytes -> 5 planes of 16 trits (80 weights).
        let mut v16 = _mm256_cvtepu8_epi16(_mm_loadu_si128(w_ptr as *const __m128i));
        for m in 0..5 {
            let prod = _mm256_add_epi16(v16, _mm256_add_epi16(v16, v16));
            let trit16 = _mm256_srli_epi16::<8>(prod);
            let f_lo = _mm256_cvtepi32_ps(_mm256_sub_epi32(
                _mm256_cvtepu16_epi32(_mm256_castsi256_si128(trit16)),
                one_i32,
            ));
            let f_hi = _mm256_cvtepi32_ps(_mm256_sub_epi32(
                _mm256_cvtepu16_epi32(_mm256_extracti128_si256::<1>(trit16)),
                one_i32,
            ));
            let plane_off = x_off + m * 16;
            for t in 0..b_len {
                let xp = x_ptrs[t].add(plane_off);
                let a = _mm256_fmadd_ps(f_lo, _mm256_loadu_ps(xp), acc[t]);
                acc[t] = _mm256_fmadd_ps(f_hi, _mm256_loadu_ps(xp.add(8)), a);
            }
            v16 = _mm256_and_si256(prod, mask_ff);
        }

        // Stage 2: 8 bytes -> 5 planes of 8 trits (40 weights).
        let mut v8 = _mm_cvtepu8_epi16(_mm_loadl_epi64(w_ptr.add(16) as *const __m128i));
        for m in 0..5 {
            let prod = _mm_add_epi16(v8, _mm_add_epi16(v8, v8));
            let trit16 = _mm_srli_epi16::<8>(prod);
            let f8 = _mm256_cvtepi32_ps(_mm256_sub_epi32(_mm256_cvtepu16_epi32(trit16), one_i32));
            let plane_off = x_off + 80 + m * 8;
            for t in 0..b_len {
                acc[t] = _mm256_fmadd_ps(f8, _mm256_loadu_ps(x_ptrs[t].add(plane_off)), acc[t]);
            }
            v8 = _mm_and_si128(prod, mask_ff_128);
        }

        // Stage 3: 8 tail weights via LUT.
        let lt0 = PTQ1_0_TRIT_LUT[usize::from(*w_ptr.add(24))];
        let lt1 = PTQ1_0_TRIT_LUT[usize::from(*w_ptr.add(25))];
        let tf = [
            f32::from(lt0[0]),
            f32::from(lt1[0]),
            f32::from(lt0[1]),
            f32::from(lt1[1]),
            f32::from(lt0[2]),
            f32::from(lt1[2]),
            f32::from(lt0[3]),
            f32::from(lt1[3]),
        ];
        let tail_off = x_off + 120;
        for t in 0..b_len {
            let xp = x_ptrs[t].add(tail_off);
            let tail = tf[0] * *xp
                + tf[1] * *xp.add(1)
                + tf[2] * *xp.add(2)
                + tf[3] * *xp.add(3)
                + tf[4] * *xp.add(4)
                + tf[5] * *xp.add(5)
                + tf[6] * *xp.add(6)
                + tf[7] * *xp.add(7);
            let mut lanes = [0.0f32; 8];
            _mm256_storeu_ps(lanes.as_mut_ptr(), acc[t]);
            let bsum: f32 = lanes.iter().sum::<f32>() + tail;
            totals[t] += bsum * d;
        }
        w_ptr = w_ptr.add(BYTES_PTQ1_0);
    }
    totals
}

// ----------------------------------------------------------------------------
// 5d. Runtime-Dispatched Row-Batch Kernel & Public `matvec_batch_q8_0` Entry
// ----------------------------------------------------------------------------

fn vec_dot_row_batch_fused(
    qtype: GgmlType,
    w_row: &[u8],
    xs_f32: &[&[f32]],
    acts_q8: &[Q8_0Activation],
    isa: CpuIsa,
) -> [f32; MAX_BATCH_TILE] {
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI checked above; dimensions validated by caller.
            match qtype {
                GgmlType::Q8_0 => {
                    return unsafe {
                        vec_dot_row_batch_q8_0_q8_0_avx512(w_row, acts_q8, w_row.len() / BYTES_Q8_0)
                    };
                }
                GgmlType::Q4_0 => {
                    return unsafe {
                        vec_dot_row_batch_q4_0_q8_0_avx512(w_row, acts_q8, w_row.len() / BYTES_Q4_0)
                    };
                }
                GgmlType::Q4K => {
                    return unsafe {
                        vec_dot_row_batch_q4_k_q8_0_avx512(w_row, acts_q8, w_row.len() / BYTES_Q4_K)
                    };
                }
                GgmlType::Q5K => {
                    return unsafe {
                        vec_dot_row_batch_q5_k_q8_0_avx512(w_row, acts_q8, w_row.len() / BYTES_Q5_K)
                    };
                }
                GgmlType::Q6K => {
                    return unsafe {
                        vec_dot_row_batch_q6_k_q8_0_avx512(w_row, acts_q8, w_row.len() / BYTES_Q6_K)
                    };
                }
                GgmlType::Iq4Nl => {
                    return unsafe {
                        vec_dot_row_batch_iq4_nl_q8_0_avx512(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_IQ4_NL,
                        )
                    };
                }
                GgmlType::Iq4Xs => {
                    return unsafe {
                        vec_dot_row_batch_iq4_xs_q8_0_avx512(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_IQ4_XS,
                        )
                    };
                }
                GgmlType::Ptq1_0 => {
                    return unsafe {
                        vec_dot_row_batch_ptq1_0_f32_avx512(
                            w_row,
                            xs_f32,
                            w_row.len() / BYTES_PTQ1_0,
                        )
                    };
                }
                _ => {}
            }
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
        {
            // SAFETY: AVX2 (and FMA for PTQ1_0) checked above; dimensions validated by caller.
            match qtype {
                GgmlType::Q8_0 => {
                    return unsafe {
                        vec_dot_row_batch_q8_0_q8_0_avx2(w_row, acts_q8, w_row.len() / BYTES_Q8_0)
                    };
                }
                GgmlType::Q4_0 => {
                    return unsafe {
                        vec_dot_row_batch_q4_0_q8_0_avx2(w_row, acts_q8, w_row.len() / BYTES_Q4_0)
                    };
                }
                GgmlType::Q4K => {
                    return unsafe {
                        vec_dot_row_batch_q4_k_q8_0_avx2(w_row, acts_q8, w_row.len() / BYTES_Q4_K)
                    };
                }
                GgmlType::Q5K => {
                    return unsafe {
                        vec_dot_row_batch_q5_k_q8_0_avx2(w_row, acts_q8, w_row.len() / BYTES_Q5_K)
                    };
                }
                GgmlType::Q6K => {
                    return unsafe {
                        vec_dot_row_batch_q6_k_q8_0_avx2(w_row, acts_q8, w_row.len() / BYTES_Q6_K)
                    };
                }
                GgmlType::Iq4Nl => {
                    return unsafe {
                        vec_dot_row_batch_iq4_nl_q8_0_avx2(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_IQ4_NL,
                        )
                    };
                }
                GgmlType::Iq4Xs => {
                    return unsafe {
                        vec_dot_row_batch_iq4_xs_q8_0_avx2(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_IQ4_XS,
                        )
                    };
                }
                GgmlType::Ptq1_0 if std::arch::is_x86_feature_detected!("fma") => {
                    return unsafe {
                        vec_dot_row_batch_ptq1_0_f32_avx2(w_row, xs_f32, w_row.len() / BYTES_PTQ1_0)
                    };
                }
                _ => {}
            }
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(isa, CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod checked above; dimensions validated by caller.
            match qtype {
                GgmlType::Q8_0 => {
                    return unsafe {
                        vec_dot_row_batch_q8_0_q8_0_neon_dotprod(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_Q8_0,
                        )
                    };
                }
                GgmlType::Q4_0 => {
                    return unsafe {
                        vec_dot_row_batch_q4_0_q8_0_neon_dotprod(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_Q4_0,
                        )
                    };
                }
                GgmlType::Q4K => {
                    return unsafe {
                        vec_dot_row_batch_q4_k_q8_0_neon_dotprod(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_Q4_K,
                        )
                    };
                }
                GgmlType::Q5K => {
                    return unsafe {
                        vec_dot_row_batch_q5_k_q8_0_neon_dotprod(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_Q5_K,
                        )
                    };
                }
                GgmlType::Q6K => {
                    return unsafe {
                        vec_dot_row_batch_q6_k_q8_0_neon_dotprod(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_Q6_K,
                        )
                    };
                }
                GgmlType::Iq4Nl => {
                    return unsafe {
                        vec_dot_row_batch_iq4_nl_q8_0_neon_dotprod(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_IQ4_NL,
                        )
                    };
                }
                GgmlType::Iq4Xs => {
                    return unsafe {
                        vec_dot_row_batch_iq4_xs_q8_0_neon_dotprod(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_IQ4_XS,
                        )
                    };
                }
                GgmlType::Ptq1_0 => {
                    return unsafe {
                        vec_dot_row_batch_ptq1_0_f32_neon(w_row, xs_f32, w_row.len() / BYTES_PTQ1_0)
                    };
                }
                _ => {}
            }
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON checked above; dimensions validated by caller.
            match qtype {
                GgmlType::Q8_0 => {
                    return unsafe {
                        vec_dot_row_batch_q8_0_q8_0_neon(w_row, acts_q8, w_row.len() / BYTES_Q8_0)
                    };
                }
                GgmlType::Q4_0 => {
                    return unsafe {
                        vec_dot_row_batch_q4_0_q8_0_neon(w_row, acts_q8, w_row.len() / BYTES_Q4_0)
                    };
                }
                GgmlType::Q4K => {
                    return unsafe {
                        vec_dot_row_batch_q4_k_q8_0_neon(w_row, acts_q8, w_row.len() / BYTES_Q4_K)
                    };
                }
                GgmlType::Q5K => {
                    return unsafe {
                        vec_dot_row_batch_q5_k_q8_0_neon(w_row, acts_q8, w_row.len() / BYTES_Q5_K)
                    };
                }
                GgmlType::Q6K => {
                    return unsafe {
                        vec_dot_row_batch_q6_k_q8_0_neon(w_row, acts_q8, w_row.len() / BYTES_Q6_K)
                    };
                }
                GgmlType::Iq4Nl => {
                    return unsafe {
                        vec_dot_row_batch_iq4_nl_q8_0_neon(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_IQ4_NL,
                        )
                    };
                }
                GgmlType::Iq4Xs => {
                    return unsafe {
                        vec_dot_row_batch_iq4_xs_q8_0_neon(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_IQ4_XS,
                        )
                    };
                }
                GgmlType::Ptq1_0 => {
                    return unsafe {
                        vec_dot_row_batch_ptq1_0_f32_neon(w_row, xs_f32, w_row.len() / BYTES_PTQ1_0)
                    };
                }
                _ => {}
            }
        }
    }
    let _ = isa;
    match qtype {
        GgmlType::Q8_0 => {
            vec_dot_row_batch_q8_0_q8_0_scalar(w_row, acts_q8, w_row.len() / BYTES_Q8_0)
        }
        GgmlType::Q4_0 => {
            vec_dot_row_batch_q4_0_q8_0_scalar(w_row, acts_q8, w_row.len() / BYTES_Q4_0)
        }
        GgmlType::Q4K => {
            vec_dot_row_batch_q4_k_q8_0_scalar(w_row, acts_q8, w_row.len() / BYTES_Q4_K)
        }
        GgmlType::Q5K => {
            vec_dot_row_batch_q5_k_q8_0_scalar(w_row, acts_q8, w_row.len() / BYTES_Q5_K)
        }
        GgmlType::Q6K => {
            vec_dot_row_batch_q6_k_q8_0_scalar(w_row, acts_q8, w_row.len() / BYTES_Q6_K)
        }
        GgmlType::Iq4Nl => {
            vec_dot_row_batch_iq4_nl_q8_0_scalar(w_row, acts_q8, w_row.len() / BYTES_IQ4_NL)
        }
        GgmlType::Iq4Xs => {
            vec_dot_row_batch_iq4_xs_q8_0_scalar(w_row, acts_q8, w_row.len() / BYTES_IQ4_XS)
        }
        GgmlType::Ptq1_0 => {
            vec_dot_row_batch_ptq1_0_f32_scalar(w_row, xs_f32, w_row.len() / BYTES_PTQ1_0)
        }
        _ => unreachable!("vec_dot_row_batch_fused called only for fused formats"),
    }
}

/// Process a contiguous row chunk `0..n_rows` against all `B = xs_f32.len()`
/// prompt tokens while keeping each weight tile hot in L1 cache.
#[allow(clippy::too_many_arguments)]
fn matvec_rows_batch_chunk(
    qtype: GgmlType,
    w_chunk: &[u8],
    row_bytes: usize,
    n_rows: usize,
    xs_f32: &[&[f32]],
    acts_q8: &[Q8_0Activation],
    outs_chunk: &mut [&mut [f32]],
    isa: CpuIsa,
) -> Result<()> {
    let batch_len = xs_f32.len();
    if has_fused_batch_kernel(qtype) {
        let uses_q8 = uses_q8_0_activation(qtype);
        let mut r_tile = 0usize;
        while r_tile < n_rows {
            let r_end = (r_tile + 4).min(n_rows);
            for r in r_tile..r_end {
                let w_row = &w_chunk[r * row_bytes..(r + 1) * row_bytes];
                let mut tok_start = 0usize;
                while tok_start < batch_len {
                    let tok_end = (tok_start + MAX_BATCH_TILE).min(batch_len);
                    let xs_sub = &xs_f32[tok_start..tok_end];
                    let acts_sub: &[Q8_0Activation] = if uses_q8 {
                        &acts_q8[tok_start..tok_end]
                    } else {
                        &[]
                    };
                    let vals = vec_dot_row_batch_fused(qtype, w_row, xs_sub, acts_sub, isa);
                    for (t, out_slice) in outs_chunk[tok_start..tok_end].iter_mut().enumerate() {
                        out_slice[r] = vals[t];
                    }
                    tok_start = tok_end;
                }
            }
            r_tile = r_end;
        }
        return Ok(());
    }

    // Cache-tiled 4-row × B-token path for remaining formats (`F32`, `F16`,
    // `BF16`, `Q2_0`, `Q2_K`, `Q3_K`, `IQ3_S`, and 1–3 bit `iq_lowbit` formats):
    // each 4-row weight tile stays hot in L1 while computing all B tokens.
    let dummy = Q8_0Activation::new();
    let mut r = 0usize;
    while r + 4 <= n_rows {
        let w4 = &w_chunk[r * row_bytes..(r + 4) * row_bytes];
        for (t, out_slice) in outs_chunk.iter_mut().enumerate() {
            let act_ref = acts_q8.get(t).unwrap_or(&dummy);
            let vals = vec_dot_4rows_q8_0_validated(qtype, w4, row_bytes, xs_f32[t], act_ref, isa)?;
            out_slice[r..r + 4].copy_from_slice(&vals);
        }
        r += 4;
    }
    while r < n_rows {
        let w_row = &w_chunk[r * row_bytes..(r + 1) * row_bytes];
        for (t, out_slice) in outs_chunk.iter_mut().enumerate() {
            let act_ref = acts_q8.get(t).unwrap_or(&dummy);
            out_slice[r] = vec_dot_row_q8_0(qtype, w_row, xs_f32[t], act_ref, isa)?;
        }
        r += 1;
    }
    Ok(())
}

/// Multi-threaded CPU batched prefill GEMM: computes `outs[t][r] = dot(W[r], xs_f32[t])`
/// for all `t in 0..xs_f32.len()` while reading each quantized weight row ONCE
/// per `<= 8`-token micro-batch across AVX-512VNNI, AVX2, ARM64 NEON (`sdot` /
/// `vmull`), and Scalar.
///
/// - Pre-quantizes all `B = xs_f32.len()` activation vectors once into
///   `Vec<Q8_0Activation>` when [`uses_q8_0_activation`] is `true`.
/// - Splits `0..out_rows` across `num_threads` once via [`std::thread::scope`]
///   (or runs inline for tiny workloads) and processes rows in L1-resident
///   tiles across all `B` tokens, cutting DRAM weight traffic by up to `8×`
///   during long-prompt prefill.
/// - Produces bit-exact (`0 ULP`) results relative to calling
///   [`matvec_parallel`] token-by-token on all `Q8_0`-activation formats
///   (`Q8_0`, `Q4_0`, `Q4_K`, `Q5_K`, `Q6_K`, `IQ4_NL`, `IQ4_XS`) and exact /
///   `<= 1e-5` parity on `PTQ1_0` and all remaining GGML formats.
#[allow(clippy::too_many_arguments)]
pub fn matvec_batch_q8_0(
    qtype: GgmlType,
    weights: &[u8],
    out_rows: usize,
    in_cols: usize,
    xs_f32: &[&[f32]],
    outs: &mut [&mut [f32]],
    isa: CpuIsa,
    num_threads: usize,
) -> Result<()> {
    ensure!(
        xs_f32.len() == outs.len(),
        "matvec_batch_q8_0 batch mismatch: xs_f32.len()={} != outs.len()={}",
        xs_f32.len(),
        outs.len()
    );
    let row_bytes = row_byte_size(qtype, in_cols)?;
    let expected_total = out_rows.checked_mul(row_bytes).ok_or_else(|| {
        anyhow::anyhow!(
            "matvec_batch_q8_0 weight buffer byte size overflow for {out_rows}x{in_cols}"
        )
    })?;
    ensure!(
        weights.len() == expected_total,
        "matvec_batch_q8_0 weight buffer length {} != expected {} ({out_rows} rows * {row_bytes} B)",
        weights.len(),
        expected_total
    );
    for (t, x) in xs_f32.iter().enumerate() {
        ensure!(
            x.len() == in_cols,
            "matvec_batch_q8_0 token {t} activation length {} != in_cols {in_cols}",
            x.len()
        );
    }
    for (t, out) in outs.iter().enumerate() {
        ensure!(
            out.len() == out_rows,
            "matvec_batch_q8_0 token {t} output length {} != out_rows {out_rows}",
            out.len()
        );
    }

    let batch_len = xs_f32.len();
    if batch_len == 0 || out_rows == 0 {
        return Ok(());
    }
    if in_cols == 0 {
        for out in outs.iter_mut() {
            out.fill(0.0);
        }
        return Ok(());
    }
    if batch_len == 1 {
        return matvec_parallel(
            qtype,
            weights,
            out_rows,
            in_cols,
            xs_f32[0],
            outs[0],
            isa,
            num_threads,
        );
    }

    let acts_q8: Vec<Q8_0Activation> = if uses_q8_0_activation(qtype) {
        let mut acts = Vec::with_capacity(batch_len);
        for &x in xs_f32 {
            acts.push(Q8_0Activation::quantize(x)?);
        }
        acts
    } else {
        Vec::new()
    };

    let total_work = out_rows.saturating_mul(in_cols).saturating_mul(batch_len);
    let threads = if out_rows < 8 && total_work < 16_384 {
        1
    } else {
        num_threads.max(1).min(out_rows)
    };

    if threads == 1 {
        return matvec_rows_batch_chunk(
            qtype, weights, row_bytes, out_rows, xs_f32, &acts_q8, outs, isa,
        );
    }

    let rows_per_chunk = out_rows.div_ceil(threads);
    let mut remaining: Vec<&mut [f32]> = outs.iter_mut().map(|s| &mut **s).collect();
    let mut chunk_outs: Vec<(usize, usize, Vec<&mut [f32]>)> = Vec::with_capacity(threads);
    let mut start_row = 0usize;
    while start_row < out_rows {
        let chunk_rows = rows_per_chunk.min(out_rows - start_row);
        let mut this_chunk = Vec::with_capacity(batch_len);
        let mut next_rem = Vec::with_capacity(batch_len);
        for slice in remaining {
            let (head, tail) = slice.split_at_mut(chunk_rows);
            this_chunk.push(head);
            next_rem.push(tail);
        }
        remaining = next_rem;
        chunk_outs.push((start_row, chunk_rows, this_chunk));
        start_row += chunk_rows;
    }

    let acts_ref: &[Q8_0Activation] = &acts_q8;
    std::thread::scope(|scope| -> Result<()> {
        let mut handles = Vec::with_capacity(chunk_outs.len());
        for (start_row, chunk_rows, mut outs_chunk) in chunk_outs {
            let w_chunk = &weights[start_row * row_bytes..(start_row + chunk_rows) * row_bytes];
            handles.push(scope.spawn(move || -> Result<()> {
                matvec_rows_batch_chunk(
                    qtype,
                    w_chunk,
                    row_bytes,
                    chunk_rows,
                    xs_f32,
                    acts_ref,
                    &mut outs_chunk,
                    isa,
                )
            }));
        }
        for h in handles {
            match h.join() {
                Ok(res) => res?,
                Err(_) => bail!("matvec_batch_q8_0 worker thread panicked"),
            }
        }
        Ok(())
    })
}

// ============================================================================
// Unit Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::super::quant_kernels::{
        detect_cpu_isa, f32_to_bf16, f32_to_f16, pack_ptq1_0_block, pack_q2_0_block,
        quantize_q4_0_block, quantize_q8_0_block,
    };
    use super::*;

    /// Deterministic xorshift64 PRNG so tests never depend on external RNG crates.
    struct Rng(u64);
    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed.max(1))
        }
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn next_u8(&mut self) -> u8 {
            (self.next_u64() >> 24) as u8
        }
        fn next_f32(&mut self, lo: f32, hi: f32) -> f32 {
            let u = ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32);
            lo + (hi - lo) * u
        }
    }

    fn ref_dot_f32(a: &[f32], b: &[f32]) -> f32 {
        a.iter().zip(b.iter()).map(|(&x, &y)| x * y).sum()
    }

    fn make_random_activations(rng: &mut Rng, len: usize) -> Vec<f32> {
        (0..len).map(|_| rng.next_f32(-1.5, 1.5)).collect()
    }

    /// Generate `n_blocks` synthetic blocks with finite f16 scales at `f16_offsets`.
    fn make_random_blocks(
        rng: &mut Rng,
        n_blocks: usize,
        block_bytes: usize,
        f16_offsets: &[usize],
    ) -> Vec<u8> {
        let mut buf = vec![0u8; n_blocks * block_bytes];
        for b in 0..n_blocks {
            let blk = &mut buf[b * block_bytes..(b + 1) * block_bytes];
            for byte in blk.iter_mut() {
                *byte = rng.next_u8();
            }
            for &off in f16_offsets {
                let scale = rng.next_f32(-0.5, 0.5);
                let bits = f32_to_f16(scale).to_le_bytes();
                blk[off] = bits[0];
                blk[off + 1] = bits[1];
            }
        }
        buf
    }

    fn active_test_isas() -> Vec<CpuIsa> {
        let host = detect_cpu_isa();
        let mut isas = vec![CpuIsa::Scalar];
        #[cfg(target_arch = "aarch64")]
        {
            if std::arch::is_aarch64_feature_detected!("neon") {
                isas.push(CpuIsa::Arm64Neon);
            }
            if std::arch::is_aarch64_feature_detected!("dotprod") {
                isas.push(CpuIsa::Arm64NeonDotProd);
            }
        }
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx2")
                && std::arch::is_x86_feature_detected!("fma")
            {
                isas.push(CpuIsa::X86Avx2Fma);
            }
            if host_has_avx512_vnni() {
                isas.push(CpuIsa::X86Avx512Vnni);
            }
        }
        if !isas.contains(&host) {
            isas.push(host);
        }
        isas
    }

    #[test]
    fn iq3s_grid_invariants() {
        assert_eq!(IQ3S_GRID.len(), 512);
        assert_eq!(IQ3S_GRID[0], 0x0101_0101);
        assert_eq!(IQ3S_GRID[511], 0x0f0f_0101);
        for &entry in &IQ3S_GRID {
            for b in entry.to_le_bytes() {
                assert!(
                    matches!(b, 1 | 3 | 5 | 7 | 9 | 11 | 13 | 15),
                    "invalid IQ3_S grid byte {b}"
                );
            }
        }
        // Verify all 512 entries are strictly distinct and sorted in ascending u32 order.
        for pair in IQ3S_GRID.windows(2) {
            assert!(pair[0] < pair[1], "IQ3S_GRID not strictly ascending");
        }
    }

    #[test]
    fn ptq1_0_lut_matches_recurrence_and_fast_dot_matches_dequant() {
        let mut rng = Rng::new(0x5054_5131);
        let n_blocks = 8;
        let mut raw = Vec::with_capacity(n_blocks * BYTES_PTQ1_0);
        for _ in 0..n_blocks {
            let mut trits = [0i8; QK_PTQ1_0];
            for t in &mut trits {
                *t = (rng.next_u64() % 3) as i8 - 1;
            }
            let scale = rng.next_f32(-0.75, 0.75);
            raw.extend_from_slice(&pack_ptq1_0_block(&trits, scale));
        }
        let x = make_random_activations(&mut rng, n_blocks * QK_PTQ1_0);
        let mut deq = vec![0.0f32; x.len()];
        dequantize_row(GgmlType::Ptq1_0, &raw, &mut deq).unwrap();
        let ref_val = ref_dot_f32(&deq, &x);

        for isa in active_test_isas() {
            let fast = vec_dot_ptq1_0_f32_fast(&raw, &x, isa).unwrap();
            let diff = (fast - ref_val).abs();
            assert!(
                diff < 1e-4,
                "PTQ1_0 fast dot mismatch for {isa:?}: fast={fast} ref={ref_val} diff={diff}"
            );
        }
    }

    #[test]
    fn q8_0_activation_bounds_and_reuse() {
        let mut rng = Rng::new(0x8080_1234);
        let x = make_random_activations(&mut rng, 256);
        let act = Q8_0Activation::quantize(&x).unwrap();
        assert_eq!(act.len(), 256);
        assert_eq!(act.num_blocks(), 8);
        assert!(!act.is_empty());
        for &q in act.quants() {
            assert!(
                (-127..=127).contains(&q),
                "activation quant {q} violated [-127, 127] invariant"
            );
        }
        for b in 0..act.num_blocks() {
            let s0: i32 = act.quants()[b * 32..b * 32 + 16]
                .iter()
                .map(|&v| i32::from(v))
                .sum();
            let s1: i32 = act.quants()[b * 32 + 16..b * 32 + 32]
                .iter()
                .map(|&v| i32::from(v))
                .sum();
            assert_eq!(act.bsums16()[b * 2], s0);
            assert_eq!(act.bsums16()[b * 2 + 1], s1);
            assert_eq!(act.bsums()[b], s0 + s1);
        }

        // Reuse via quantize_into with all-zero vector and verify clean reset.
        let mut reused = act.clone();
        reused.quantize_into(&vec![0.0f32; 64]).unwrap();
        assert_eq!(reused.len(), 64);
        assert_eq!(reused.scales(), &[0.0, 0.0]);
        assert_eq!(reused.bsums(), &[0, 0]);
        assert!(Q8_0Activation::quantize(&[1.0f32; 33]).is_err());
    }

    #[test]
    fn q8_0_q8_0_exact_int8_min_and_simd_parity() {
        let mut rng = Rng::new(0x1111_2222);
        let n_blocks = 8;
        let mut raw = make_random_blocks(&mut rng, n_blocks, BYTES_Q8_0, &[0]);
        // Explicitly inject i8::MIN (-128) weight bytes to stress AVX2/NEON sign handling.
        for b in 0..n_blocks {
            raw[b * BYTES_Q8_0 + 2] = (-128i8) as u8;
            raw[b * BYTES_Q8_0 + 3] = (-128i8) as u8;
        }
        let x = make_random_activations(&mut rng, n_blocks * QK_Q8_0);
        let act = Q8_0Activation::quantize(&x).unwrap();

        // Exact integer reference matching Q8_0Activation scales + quants:
        let mut exact_ref = 0.0f32;
        for b in 0..n_blocks {
            let blk = &raw[b * BYTES_Q8_0..(b + 1) * BYTES_Q8_0];
            let d_w = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
            let mut isum = 0i32;
            for i in 0..32 {
                isum += i32::from(blk[2 + i] as i8) * i32::from(act.quants()[b * 32 + i]);
            }
            exact_ref += (d_w * act.scales()[b]) * (isum as f32);
        }

        for isa in active_test_isas() {
            let got = vec_dot_q8_0_q8_0(&raw, &act, isa).unwrap();
            assert_eq!(
                got.to_bits(),
                exact_ref.to_bits(),
                "Q8_0xQ8_0 bit mismatch for {isa:?}: got={got} ref={exact_ref}"
            );
        }

        // Also verify closeness to dequantize + f32 dot:
        let mut deq = vec![0.0f32; x.len()];
        dequantize_row(GgmlType::Q8_0, &raw, &mut deq).unwrap();
        let f32_ref = ref_dot_f32(&deq, &x);
        let rel = (exact_ref - f32_ref).abs() / f32_ref.abs().max(1.0);
        assert!(rel < 0.02, "Q8_0xQ8_0 vs f32 rel error too high: {rel}");
    }

    #[test]
    fn all_quant_types_dequant_f32_and_q8_0_simd_parity() {
        let mut rng = Rng::new(0xCAFE_BABE);
        let cols = 512usize; // divisible by 32, 64, 128, and 256
        let x = make_random_activations(&mut rng, cols);
        let act_q8 = Q8_0Activation::quantize(&x).unwrap();
        let isas = active_test_isas();

        // Build representative test rows for every supported GgmlType.
        let mut cases: Vec<(GgmlType, Vec<u8>)> = Vec::new();

        // F32
        let mut f32_raw = Vec::with_capacity(cols * 4);
        for _ in 0..cols {
            f32_raw.extend_from_slice(&rng.next_f32(-1.0, 1.0).to_le_bytes());
        }
        cases.push((GgmlType::F32, f32_raw));

        // F16
        let mut f16_raw = Vec::with_capacity(cols * 2);
        for _ in 0..cols {
            f16_raw.extend_from_slice(&f32_to_f16(rng.next_f32(-1.0, 1.0)).to_le_bytes());
        }
        cases.push((GgmlType::F16, f16_raw));

        // BF16
        let mut bf16_raw = Vec::with_capacity(cols * 2);
        for _ in 0..cols {
            bf16_raw.extend_from_slice(&f32_to_bf16(rng.next_f32(-1.0, 1.0)).to_le_bytes());
        }
        cases.push((GgmlType::Bf16, bf16_raw));

        // Q8_0
        let mut q8_raw = Vec::new();
        for _ in 0..(cols / QK_Q8_0) {
            let chunk: [f32; QK_Q8_0] = core::array::from_fn(|_| rng.next_f32(-1.0, 1.0));
            q8_raw.extend_from_slice(&quantize_q8_0_block(&chunk));
        }
        cases.push((GgmlType::Q8_0, q8_raw));

        // Q4_0
        let mut q4_raw = Vec::new();
        for _ in 0..(cols / QK_Q4_0) {
            let chunk: [f32; QK_Q4_0] = core::array::from_fn(|_| rng.next_f32(-1.0, 1.0));
            q4_raw.extend_from_slice(&quantize_q4_0_block(&chunk));
        }
        cases.push((GgmlType::Q4_0, q4_raw));

        // Q2_0
        let mut q2_0_raw = Vec::new();
        for _ in 0..(cols / QK_Q2_0) {
            let vals: [i8; QK_Q2_0] = core::array::from_fn(|_| (rng.next_u64() % 4) as i8 - 1);
            q2_0_raw.extend_from_slice(&pack_q2_0_block(&vals, rng.next_f32(-0.5, 0.5)));
        }
        cases.push((GgmlType::Q2_0, q2_0_raw));

        // PTQ1_0
        let mut ptq_raw = Vec::new();
        for _ in 0..(cols / QK_PTQ1_0) {
            let trits: [i8; QK_PTQ1_0] = core::array::from_fn(|_| (rng.next_u64() % 3) as i8 - 1);
            ptq_raw.extend_from_slice(&pack_ptq1_0_block(&trits, rng.next_f32(-0.5, 0.5)));
        }
        cases.push((GgmlType::Ptq1_0, ptq_raw));

        // K-quants & IQ-quants (synthetic blocks with finite f16 scales)
        cases.push((
            GgmlType::Q2K,
            make_random_blocks(&mut rng, cols / QK_Q2_K, BYTES_Q2_K, &[80, 82]),
        ));
        cases.push((
            GgmlType::Q3K,
            make_random_blocks(&mut rng, cols / QK_Q3_K, BYTES_Q3_K, &[108]),
        ));
        cases.push((
            GgmlType::Q4K,
            make_random_blocks(&mut rng, cols / QK_Q4_K, BYTES_Q4_K, &[0, 2]),
        ));
        cases.push((
            GgmlType::Q5K,
            make_random_blocks(&mut rng, cols / QK_Q5_K, BYTES_Q5_K, &[0, 2]),
        ));
        cases.push((
            GgmlType::Q6K,
            make_random_blocks(&mut rng, cols / QK_Q6_K, BYTES_Q6_K, &[208]),
        ));
        cases.push((
            GgmlType::Iq4Nl,
            make_random_blocks(&mut rng, cols / QK_IQ4_NL, BYTES_IQ4_NL, &[0]),
        ));
        cases.push((
            GgmlType::Iq4Xs,
            make_random_blocks(&mut rng, cols / QK_IQ4_XS, BYTES_IQ4_XS, &[0]),
        ));
        cases.push((
            GgmlType::Iq3S,
            make_random_blocks(&mut rng, cols / QK_IQ3_S, BYTES_IQ3_S, &[0]),
        ));

        for (qtype, raw) in &cases {
            let mut deq = vec![0.0f32; cols];
            dequantize_row(*qtype, raw, &mut deq).unwrap();
            assert!(
                deq.iter().all(|v| v.is_finite()),
                "{} produced non-finite dequant value",
                qtype.name()
            );
            let f32_ref = ref_dot_f32(&deq, &x);

            // Check vec_dot_row_f32 across all available ISAs vs dequant + ref_dot_f32.
            for &isa in &isas {
                let got_f32 = vec_dot_row_f32(*qtype, raw, &x, isa).unwrap();
                let abs_tol = f32_ref.abs() * 1e-4 + 1e-3;
                assert!(
                    (got_f32 - f32_ref).abs() <= abs_tol,
                    "{} vec_dot_row_f32 mismatch on {isa:?}: got={got_f32} ref={f32_ref}",
                    qtype.name()
                );
            }

            // Check vec_dot_row_q8_0 exact SIMD parity (Scalar == NEON == DotProd/AVX2)
            // and closeness to dequantized f32 dot product.
            let scalar_q8 = vec_dot_row_q8_0(*qtype, raw, &x, &act_q8, CpuIsa::Scalar).unwrap();
            for &isa in &isas {
                let got_q8 = vec_dot_row_q8_0(*qtype, raw, &x, &act_q8, isa).unwrap();
                if uses_q8_0_activation(*qtype) {
                    assert_eq!(
                        got_q8.to_bits(),
                        scalar_q8.to_bits(),
                        "{} Q8_0 SIMD mismatch on {isa:?}: got={got_q8} scalar={scalar_q8}",
                        qtype.name()
                    );
                } else {
                    let abs_tol = scalar_q8.abs() * 1e-4 + 1e-3;
                    assert!(
                        (got_q8 - scalar_q8).abs() <= abs_tol,
                        "{} f32-path SIMD mismatch on {isa:?}: got={got_q8} scalar={scalar_q8}",
                        qtype.name()
                    );
                }
            }

            // Verify quantized-activation dot matches exact dequantized f32 dot within Q8_0 accuracy.
            // (Compare against dequantized activation vector `x_deq` for exact algebraic identity!)
            if uses_q8_0_activation(*qtype) {
                let mut x_deq = vec![0.0f32; cols];
                for b in 0..act_q8.num_blocks() {
                    let d_x = act_q8.scales()[b];
                    for i in 0..32 {
                        x_deq[b * 32 + i] = d_x * f32::from(act_q8.quants()[b * 32 + i]);
                    }
                }
                let q8_exact_ref = ref_dot_f32(&deq, &x_deq);
                let alg_tol = q8_exact_ref.abs() * 1e-4 + 1e-3;
                assert!(
                    (scalar_q8 - q8_exact_ref).abs() <= alg_tol,
                    "{} algebraic identity failed: vec_dot_q8_0={scalar_q8} vs dot(deq_w, deq_x)={q8_exact_ref}",
                    qtype.name()
                );
            }
        }
    }

    #[test]
    fn matvec_parallel_1_vs_4_threads_exact_match() {
        let mut rng = Rng::new(0x7777_8888);
        let rows = 37usize; // intentionally non-multiple of 4 to test uneven thread partitioning
        let cols = 512usize;
        let x = make_random_activations(&mut rng, cols);
        let isa = detect_cpu_isa();

        let mat_types: &[(GgmlType, usize, usize, &[usize])] = &[
            (GgmlType::Q4K, QK_Q4_K, BYTES_Q4_K, &[0, 2]),
            (GgmlType::Q5K, QK_Q5_K, BYTES_Q5_K, &[0, 2]),
            (GgmlType::Q6K, QK_Q6_K, BYTES_Q6_K, &[208]),
            (GgmlType::Iq4Xs, QK_IQ4_XS, BYTES_IQ4_XS, &[0]),
            (GgmlType::Iq3S, QK_IQ3_S, BYTES_IQ3_S, &[0]),
            (GgmlType::Q8_0, QK_Q8_0, BYTES_Q8_0, &[0]),
            (GgmlType::Ptq1_0, QK_PTQ1_0, BYTES_PTQ1_0, &[26]),
        ];

        for &(qtype, qk, bsz, f16_offs) in mat_types {
            let blocks_per_row = cols / qk;
            let weight_raw = make_random_blocks(&mut rng, rows * blocks_per_row, bsz, f16_offs);
            let mut out_1 = vec![0.0f32; rows];
            let mut out_4 = vec![0.0f32; rows];

            matvec_parallel(qtype, &weight_raw, rows, cols, &x, &mut out_1, isa, 1).unwrap();
            matvec_parallel(qtype, &weight_raw, rows, cols, &x, &mut out_4, isa, 4).unwrap();

            for r in 0..rows {
                assert_eq!(
                    out_1[r].to_bits(),
                    out_4[r].to_bits(),
                    "matvec_parallel 1 vs 4 thread bit mismatch for {} row {r}",
                    qtype.name()
                );
            }
        }

        // Edge cases: non-32-multiple F32 width, empty rows, empty cols, error validation.
        let odd_cols = 19usize;
        let odd_x = make_random_activations(&mut rng, odd_cols);
        let odd_w: Vec<u8> = (0..5 * odd_cols)
            .flat_map(|_| rng.next_f32(-1.0, 1.0).to_le_bytes())
            .collect();
        let mut odd_out_1 = vec![0.0f32; 5];
        let mut odd_out_4 = vec![0.0f32; 5];
        matvec_parallel(
            GgmlType::F32,
            &odd_w,
            5,
            odd_cols,
            &odd_x,
            &mut odd_out_1,
            isa,
            1,
        )
        .unwrap();
        matvec_parallel(
            GgmlType::F32,
            &odd_w,
            5,
            odd_cols,
            &odd_x,
            &mut odd_out_4,
            isa,
            4,
        )
        .unwrap();
        assert_eq!(odd_out_1, odd_out_4);

        let mut empty_out = Vec::new();
        matvec_parallel(
            GgmlType::Q4K,
            &[],
            0,
            256,
            &vec![0.0; 256],
            &mut empty_out,
            isa,
            4,
        )
        .unwrap();
        let mut zero_col_out = vec![1.0f32; 3];
        matvec_parallel(GgmlType::Q4K, &[], 3, 0, &[], &mut zero_col_out, isa, 2).unwrap();
        assert_eq!(zero_col_out, vec![0.0f32; 3]);
        assert!(matvec_parallel(
            GgmlType::Q4K,
            &[0u8; 10],
            1,
            256,
            &vec![0.0; 256],
            &mut [0.0],
            isa,
            1
        )
        .is_err());
    }

    #[test]
    fn real_lfm3_gguf_tensors_dequantize_cleanly_when_present() {
        use std::fs::File;
        use std::io::{Read, Seek, SeekFrom};
        use std::path::Path;

        let path = Path::new(
            "/Users/ivo/Library/Application Support/selfware/boot/LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO.gguf",
        );
        if !path.exists() {
            return;
        }

        fn read_u32(f: &mut File) -> u32 {
            let mut b = [0u8; 4];
            f.read_exact(&mut b).unwrap();
            u32::from_le_bytes(b)
        }
        fn read_u64(f: &mut File) -> u64 {
            let mut b = [0u8; 8];
            f.read_exact(&mut b).unwrap();
            u64::from_le_bytes(b)
        }
        fn skip_gguf_val(f: &mut File, vtype: u32) {
            match vtype {
                0 | 1 | 7 => {
                    f.seek(SeekFrom::Current(1)).unwrap();
                }
                2 | 3 => {
                    f.seek(SeekFrom::Current(2)).unwrap();
                }
                4..=6 => {
                    f.seek(SeekFrom::Current(4)).unwrap();
                }
                10..=12 => {
                    f.seek(SeekFrom::Current(8)).unwrap();
                }
                8 => {
                    let n = read_u64(f);
                    f.seek(SeekFrom::Current(n as i64)).unwrap();
                }
                9 => {
                    let et = read_u32(f);
                    let n = read_u64(f);
                    let fixed = match et {
                        0 | 1 | 7 => Some(1u64),
                        2 | 3 => Some(2),
                        4..=6 => Some(4),
                        10..=12 => Some(8),
                        _ => None,
                    };
                    if let Some(sz) = fixed {
                        f.seek(SeekFrom::Current((n * sz) as i64)).unwrap();
                    } else {
                        for _ in 0..n {
                            skip_gguf_val(f, et);
                        }
                    }
                }
                other => panic!("unexpected GGUF value type {other}"),
            }
        }

        let mut f = File::open(path).unwrap();
        let mut magic = [0u8; 4];
        f.read_exact(&mut magic).unwrap();
        assert_eq!(&magic, b"GGUF");
        let _ver = read_u32(&mut f);
        let n_tensors = read_u64(&mut f);
        let n_kv = read_u64(&mut f);
        let mut alignment = 32u64;

        for _ in 0..n_kv {
            let klen = read_u64(&mut f) as usize;
            let mut kbuf = vec![0u8; klen];
            f.read_exact(&mut kbuf).unwrap();
            let vtype = read_u32(&mut f);
            if kbuf == b"general.alignment" && vtype == 4 {
                alignment = u64::from(read_u32(&mut f));
            } else {
                skip_gguf_val(&mut f, vtype);
            }
        }

        let mut targets: Vec<(String, GgmlType, usize, u64)> = Vec::new();
        let mut seen_types = Vec::new();
        for _ in 0..n_tensors {
            let nlen = read_u64(&mut f) as usize;
            let mut nbuf = vec![0u8; nlen];
            f.read_exact(&mut nbuf).unwrap();
            let name = String::from_utf8_lossy(&nbuf).into_owned();
            let ndims = read_u32(&mut f);
            let mut dims = Vec::with_capacity(ndims as usize);
            for _ in 0..ndims {
                dims.push(read_u64(&mut f));
            }
            let qtype = GgmlType::from_id(read_u32(&mut f));
            let offset = read_u64(&mut f);
            if matches!(
                qtype,
                GgmlType::Q4K
                    | GgmlType::Q5K
                    | GgmlType::Q6K
                    | GgmlType::Iq4Xs
                    | GgmlType::Iq3S
                    | GgmlType::Bf16
                    | GgmlType::Q4_0
                    | GgmlType::Q8_0
            ) && !seen_types.contains(&qtype)
            {
                seen_types.push(qtype);
                targets.push((name, qtype, dims[0] as usize, offset));
            }
        }
        let header_end = f.stream_position().unwrap();
        let data_start = header_end.div_ceil(alignment) * alignment;

        assert!(
            seen_types.contains(&GgmlType::Iq4Xs)
                && seen_types.contains(&GgmlType::Iq3S)
                && seen_types.contains(&GgmlType::Q4K)
                && seen_types.contains(&GgmlType::Q5K)
                && seen_types.contains(&GgmlType::Q6K)
                && seen_types.contains(&GgmlType::Bf16),
            "expected all LFM3 tensor quant types in header, saw {seen_types:?}"
        );

        let isa = detect_cpu_isa();
        for (name, qtype, row_width, rel_off) in targets {
            let row_bytes = row_byte_size(qtype, row_width).unwrap();
            let mut raw = vec![0u8; row_bytes];
            f.seek(SeekFrom::Start(data_start + rel_off)).unwrap();
            f.read_exact(&mut raw).unwrap();

            let mut deq = vec![0.0f32; row_width];
            dequantize_row(qtype, &raw, &mut deq).unwrap();
            assert!(
                deq.iter().all(|v| v.is_finite()),
                "non-finite value in LFM3 tensor {name} ({})",
                qtype.name()
            );
            let max_abs = deq.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
            let rms = (deq.iter().map(|&v| v * v).sum::<f32>() / (row_width as f32)).sqrt();
            assert!(
                max_abs > 0.0 && max_abs < 50.0 && rms > 1e-5 && rms < 10.0,
                "suspicious distribution in LFM3 tensor {name} ({}): max_abs={max_abs}, rms={rms}",
                qtype.name()
            );

            // Verify vec_dot_row_f32 and matvec_parallel run cleanly on the real row.
            let probe_x = vec![0.01f32; row_width];
            let dot_f32 = vec_dot_row_f32(qtype, &raw, &probe_x, isa).unwrap();
            let dot_ref = ref_dot_f32(&deq, &probe_x);
            assert!(
                (dot_f32 - dot_ref).abs() < 1e-3 + dot_ref.abs() * 1e-4,
                "LFM3 {name} ({}) vec_dot_row_f32 mismatch: got={dot_f32} ref={dot_ref}",
                qtype.name()
            );
        }
    }

    #[test]
    fn vec_dot_4rows_and_matvec_rows_exact_parity_all_formats() {
        let mut rng = Rng::new(0x4444_5120);
        let isas = active_test_isas();
        let cols = 512usize;
        let x = make_random_activations(&mut rng, cols);
        let act_q8 = Q8_0Activation::quantize(&x).unwrap();

        let mat_types: &[(GgmlType, usize, usize, &[usize])] = &[
            (GgmlType::Q8_0, QK_Q8_0, BYTES_Q8_0, &[0]),
            (GgmlType::Q4_0, QK_Q4_0, BYTES_Q4_0, &[0]),
            (GgmlType::Q4K, QK_Q4_K, BYTES_Q4_K, &[0, 2]),
            (GgmlType::Q5K, QK_Q5_K, BYTES_Q5_K, &[0, 2]),
            (GgmlType::Q6K, QK_Q6_K, BYTES_Q6_K, &[208]),
            (GgmlType::Iq4Nl, QK_IQ4_NL, BYTES_IQ4_NL, &[0]),
            (GgmlType::Iq4Xs, QK_IQ4_XS, BYTES_IQ4_XS, &[0]),
            (GgmlType::Ptq1_0, QK_PTQ1_0, BYTES_PTQ1_0, &[26]),
            (GgmlType::Iq3S, QK_IQ3_S, BYTES_IQ3_S, &[0]),
            (GgmlType::Q2K, QK_Q2_K, BYTES_Q2_K, &[80, 82]),
            (GgmlType::Q3K, QK_Q3_K, BYTES_Q3_K, &[108]),
        ];

        for &(qtype, qk, bsz, f16_offs) in mat_types {
            let blocks_per_row = cols / qk;
            let row_bytes = row_byte_size(qtype, cols).unwrap();
            let mut w_4rows = make_random_blocks(&mut rng, 4 * blocks_per_row, bsz, f16_offs);
            if qtype == GgmlType::Q8_0 {
                // Inject i8::MIN (-128) across all 4 rows to verify exact VNNI/AVX2/NEON sign handling.
                for r in 0..4 {
                    for b in 0..blocks_per_row {
                        w_4rows[r * row_bytes + b * BYTES_Q8_0 + 2] = (-128i8) as u8;
                    }
                }
            }

            let scalar_single: [f32; 4] = core::array::from_fn(|r| {
                vec_dot_row_q8_0(
                    qtype,
                    &w_4rows[r * row_bytes..(r + 1) * row_bytes],
                    &x,
                    &act_q8,
                    CpuIsa::Scalar,
                )
                .unwrap()
            });

            for &isa in &isas {
                let got4 =
                    vec_dot_4rows_q8_0(qtype, &w_4rows, row_bytes, &x, &act_q8, isa).unwrap();
                for r in 0..4 {
                    let single = vec_dot_row_q8_0(
                        qtype,
                        &w_4rows[r * row_bytes..(r + 1) * row_bytes],
                        &x,
                        &act_q8,
                        isa,
                    )
                    .unwrap();
                    assert_eq!(
                        got4[r].to_bits(),
                        single.to_bits(),
                        "{} 4-row vs 1-row bit mismatch on {isa:?} row {r}: got4={} single={single}",
                        qtype.name(),
                        got4[r]
                    );
                    if uses_q8_0_activation(qtype) {
                        assert_eq!(
                            got4[r].to_bits(),
                            scalar_single[r].to_bits(),
                            "{} 4-row vs Scalar bit mismatch on {isa:?} row {r}: got4={} scalar={}",
                            qtype.name(),
                            got4[r],
                            scalar_single[r]
                        );
                    } else {
                        let tol = scalar_single[r].abs() * 1e-4 + 1e-4;
                        assert!(
                            (got4[r] - scalar_single[r]).abs() <= tol,
                            "{} 4-row vs Scalar mismatch on {isa:?} row {r}: got4={} scalar={}",
                            qtype.name(),
                            got4[r],
                            scalar_single[r]
                        );
                    }
                }
            }
        }

        // Exercise odd block counts (1, 3, 5 blocks = 32, 96, 160 elements) for 2-block-unrolled ZMM
        // kernels (`Q8_0`, `Q4_0`, `IQ4_NL`) plus odd row counts (`0, 1, 3, 4, 5, 9`) in `matvec_rows_q8_0`.
        for &n_blocks in &[1usize, 3, 5] {
            let odd_cols = n_blocks * 32;
            let odd_x = make_random_activations(&mut rng, odd_cols);
            let odd_act = Q8_0Activation::quantize(&odd_x).unwrap();
            for &(qtype, bsz) in &[
                (GgmlType::Q8_0, BYTES_Q8_0),
                (GgmlType::Q4_0, BYTES_Q4_0),
                (GgmlType::Iq4Nl, BYTES_IQ4_NL),
            ] {
                let row_bytes = row_byte_size(qtype, odd_cols).unwrap();
                for &n_rows in &[0usize, 1, 3, 4, 5, 9] {
                    let mut w = make_random_blocks(&mut rng, n_rows * n_blocks, bsz, &[0]);
                    if qtype == GgmlType::Q8_0 {
                        for r in 0..n_rows {
                            for b in 0..n_blocks {
                                w[r * row_bytes + b * BYTES_Q8_0 + 2] = (-128i8) as u8;
                            }
                        }
                    }
                    let mut out_scalar = vec![0.0f32; n_rows];
                    matvec_rows_q8_0(
                        qtype,
                        &w,
                        row_bytes,
                        &odd_x,
                        &odd_act,
                        &mut out_scalar,
                        CpuIsa::Scalar,
                    )
                    .unwrap();
                    for &isa in &isas {
                        let mut out_isa = vec![0.0f32; n_rows];
                        matvec_rows_q8_0(qtype, &w, row_bytes, &odd_x, &odd_act, &mut out_isa, isa)
                            .unwrap();
                        for r in 0..n_rows {
                            assert_eq!(
                                out_isa[r].to_bits(),
                                out_scalar[r].to_bits(),
                                "{} odd n_blocks={n_blocks} n_rows={n_rows} row={r} {isa:?}: got={} scalar={}",
                                qtype.name(),
                                out_isa[r],
                                out_scalar[r]
                            );
                        }
                    }
                }
            }
        }

        // Validation error checks for vec_dot_4rows_q8_0 and matvec_rows_q8_0.
        assert!(vec_dot_4rows_q8_0(
            GgmlType::Q8_0,
            &[0u8; 10],
            34,
            &x[..32],
            &act_q8,
            CpuIsa::Scalar
        )
        .is_err());
        assert!(matvec_rows_q8_0(
            GgmlType::Q8_0,
            &[0u8; 10],
            34,
            &x[..32],
            &act_q8,
            &mut [0.0; 1],
            CpuIsa::Scalar
        )
        .is_err());
    }

    #[test]
    fn matvec_batch_q8_0_matches_matvec_parallel_across_all_formats_and_batch_sizes() {
        use super::super::iq_lowbit::{BYTES_IQ2_XS, QK_IQ2_XS};

        let mut rng = Rng::new(0xBA7C_4E11_9001);
        let isas = active_test_isas();
        let rows = 37usize; // intentionally non-multiple of 4 and non-multiple of num_threads
        let cols = 512usize; // divisible by 32, 128, and 256

        let max_b = 11usize; // also exercises B > MAX_BATCH_TILE (8 + 3 tiling)
        let x_vecs: Vec<Vec<f32>> = (0..max_b)
            .map(|_| make_random_activations(&mut rng, cols))
            .collect();

        let test_formats: &[(GgmlType, usize, usize, &[usize])] = &[
            (GgmlType::Q8_0, QK_Q8_0, BYTES_Q8_0, &[0]),
            (GgmlType::Q4_0, QK_Q4_0, BYTES_Q4_0, &[0]),
            (GgmlType::Q4K, QK_Q4_K, BYTES_Q4_K, &[0, 2]),
            (GgmlType::Q5K, QK_Q5_K, BYTES_Q5_K, &[0, 2]),
            (GgmlType::Q6K, QK_Q6_K, BYTES_Q6_K, &[208]),
            (GgmlType::Iq4Nl, QK_IQ4_NL, BYTES_IQ4_NL, &[0]),
            (GgmlType::Iq4Xs, QK_IQ4_XS, BYTES_IQ4_XS, &[0]),
            (GgmlType::Ptq1_0, QK_PTQ1_0, BYTES_PTQ1_0, &[26]),
            (GgmlType::Iq2Xs, QK_IQ2_XS, BYTES_IQ2_XS, &[0]),
        ];

        for &(qtype, qk, bsz, f16_offs) in test_formats {
            let blocks_per_row = cols / qk;
            let row_bytes = row_byte_size(qtype, cols).unwrap();
            let mut weights = make_random_blocks(&mut rng, rows * blocks_per_row, bsz, f16_offs);
            if qtype == GgmlType::Q8_0 {
                // Inject i8::MIN (-128) weight bytes to stress AVX2/AVX-512/NEON sign handling.
                for r in 0..rows {
                    for b in 0..blocks_per_row {
                        weights[r * row_bytes + b * BYTES_Q8_0 + 2] = (-128i8) as u8;
                    }
                }
            }

            for &isa in &isas {
                // Compute token-by-token reference via `matvec_parallel`.
                let mut refs: Vec<Vec<f32>> = (0..max_b).map(|_| vec![0.0f32; rows]).collect();
                for t in 0..max_b {
                    matvec_parallel(
                        qtype,
                        &weights,
                        rows,
                        cols,
                        &x_vecs[t],
                        &mut refs[t],
                        isa,
                        4,
                    )
                    .unwrap();
                }

                for &batch_len in &[1usize, 4, 7, 11] {
                    let xs_refs: Vec<&[f32]> =
                        x_vecs[..batch_len].iter().map(Vec::as_slice).collect();
                    for &num_threads in &[1usize, 4] {
                        let mut out_vecs: Vec<Vec<f32>> =
                            (0..batch_len).map(|_| vec![0.0f32; rows]).collect();
                        let mut out_slices: Vec<&mut [f32]> =
                            out_vecs.iter_mut().map(Vec::as_mut_slice).collect();

                        matvec_batch_q8_0(
                            qtype,
                            &weights,
                            rows,
                            cols,
                            &xs_refs,
                            &mut out_slices,
                            isa,
                            num_threads,
                        )
                        .unwrap();

                        for t in 0..batch_len {
                            for r in 0..rows {
                                let got = out_vecs[t][r];
                                let want = refs[t][r];
                                if qtype == GgmlType::Ptq1_0 && isa != CpuIsa::Scalar {
                                    let diff = (got - want).abs();
                                    assert!(
                                        diff <= 1e-5,
                                        "PTQ1_0 batch mismatch (B={batch_len}, T={num_threads}, {isa:?}, tok={t}, row={r}): got={got} want={want} diff={diff}"
                                    );
                                } else {
                                    assert_eq!(
                                        got.to_bits(),
                                        want.to_bits(),
                                        "{} batch bit mismatch (B={batch_len}, T={num_threads}, {isa:?}, tok={t}, row={r}): got={got} want={want}",
                                        qtype.name()
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        // Edge cases and error validation.
        let isa = detect_cpu_isa();
        let empty_xs: [&[f32]; 0] = [];
        let mut empty_outs: [&mut [f32]; 0] = [];
        matvec_batch_q8_0(
            GgmlType::Q4K,
            &[],
            0,
            256,
            &empty_xs,
            &mut empty_outs,
            isa,
            4,
        )
        .unwrap();

        let mut z0 = vec![1.0f32; 4];
        let mut z1 = vec![2.0f32; 4];
        let mut z_outs = [z0.as_mut_slice(), z1.as_mut_slice()];
        matvec_batch_q8_0(GgmlType::Q4K, &[], 4, 0, &[&[], &[]], &mut z_outs, isa, 2).unwrap();
        assert_eq!(z0, vec![0.0f32; 4]);
        assert_eq!(z1, vec![0.0f32; 4]);

        // Mismatched batch lengths.
        let mut o0 = vec![0.0f32; 4];
        assert!(matvec_batch_q8_0(
            GgmlType::Q8_0,
            &[0u8; 4 * BYTES_Q8_0],
            4,
            32,
            &[&[0.0; 32], &[0.0; 32]],
            &mut [o0.as_mut_slice()],
            isa,
            1
        )
        .is_err());

        // Mismatched x length.
        assert!(matvec_batch_q8_0(
            GgmlType::Q8_0,
            &[0u8; 4 * BYTES_Q8_0],
            4,
            32,
            &[&[0.0; 16]],
            &mut [o0.as_mut_slice()],
            isa,
            1
        )
        .is_err());

        // Mismatched out length.
        let mut o_short = vec![0.0f32; 2];
        assert!(matvec_batch_q8_0(
            GgmlType::Q8_0,
            &[0u8; 4 * BYTES_Q8_0],
            4,
            32,
            &[&[0.0; 32]],
            &mut [o_short.as_mut_slice()],
            isa,
            1
        )
        .is_err());
    }

    #[test]
    #[ignore = "microbenchmark: run with `cargo test --release --lib -- bench_matvec_batch_q8_0_b8_vs_b1_speedup --ignored --nocapture`"]
    fn bench_matvec_batch_q8_0_b8_vs_b1_speedup() {
        use std::hint::black_box;
        use std::time::Instant;

        let mut rng = Rng::new(0xBEEF_CAFE_0008);
        let isa = detect_cpu_isa();
        let rows = 4096usize;
        let cols = 4096usize;
        let batch = 8usize;
        let num_threads = std::thread::available_parallelism()
            .map(|n| n.get().min(8))
            .unwrap_or(4);
        let iters = 12usize;

        let x_vecs: Vec<Vec<f32>> = (0..batch)
            .map(|_| make_random_activations(&mut rng, cols))
            .collect();
        let xs_refs: Vec<&[f32]> = x_vecs.iter().map(Vec::as_slice).collect();

        let formats: &[(GgmlType, usize, usize, &[usize])] = &[
            (GgmlType::Q4K, QK_Q4_K, BYTES_Q4_K, &[0, 2]),
            (GgmlType::Q6K, QK_Q6_K, BYTES_Q6_K, &[208]),
            (GgmlType::Q8_0, QK_Q8_0, BYTES_Q8_0, &[0]),
            (GgmlType::Iq4Xs, QK_IQ4_XS, BYTES_IQ4_XS, &[0]),
            (GgmlType::Ptq1_0, QK_PTQ1_0, BYTES_PTQ1_0, &[26]),
        ];

        println!(
            "=== CPU Batched Prefill GEMM Benchmark ({rows}x{cols}, B={batch} vs {batch}x B=1, isa={isa:?}, threads={num_threads}) ==="
        );
        for &(qtype, qk, bsz, f16_offs) in formats {
            let blocks_per_row = cols / qk;
            let weights = make_random_blocks(&mut rng, rows * blocks_per_row, bsz, f16_offs);
            let mut outs_b1: Vec<Vec<f32>> = (0..batch).map(|_| vec![0.0f32; rows]).collect();
            let mut outs_b8: Vec<Vec<f32>> = (0..batch).map(|_| vec![0.0f32; rows]).collect();

            // Warmup
            for t in 0..batch {
                matvec_parallel(
                    qtype,
                    &weights,
                    rows,
                    cols,
                    &x_vecs[t],
                    &mut outs_b1[t],
                    isa,
                    num_threads,
                )
                .unwrap();
            }
            {
                let mut out_slices: Vec<&mut [f32]> =
                    outs_b8.iter_mut().map(Vec::as_mut_slice).collect();
                matvec_batch_q8_0(
                    qtype,
                    &weights,
                    rows,
                    cols,
                    &xs_refs,
                    &mut out_slices,
                    isa,
                    num_threads,
                )
                .unwrap();
            }

            let t0 = Instant::now();
            for _ in 0..iters {
                for t in 0..batch {
                    matvec_parallel(
                        qtype,
                        black_box(&weights),
                        rows,
                        cols,
                        black_box(&x_vecs[t]),
                        &mut outs_b1[t],
                        isa,
                        num_threads,
                    )
                    .unwrap();
                }
            }
            let b1_ms = t0.elapsed().as_secs_f64() * 1000.0 / (iters as f64);

            let t1 = Instant::now();
            for _ in 0..iters {
                let mut out_slices: Vec<&mut [f32]> =
                    outs_b8.iter_mut().map(Vec::as_mut_slice).collect();
                matvec_batch_q8_0(
                    qtype,
                    black_box(&weights),
                    rows,
                    cols,
                    black_box(&xs_refs),
                    &mut out_slices,
                    isa,
                    num_threads,
                )
                .unwrap();
            }
            let b8_ms = t1.elapsed().as_secs_f64() * 1000.0 / (iters as f64);
            let speedup = b1_ms / b8_ms;
            let weight_mb = weights.len() as f64 / (1024.0 * 1024.0);
            println!(
                "{:>6} ({weight_mb:5.2} MiB): 8x B=1 = {b1_ms:7.3} ms | B=8 = {b8_ms:7.3} ms | speedup = {speedup:5.2}x",
                qtype.name()
            );
            assert!(black_box(outs_b8[0][0]).is_finite());
        }
    }

    #[test]
    fn android_pcore_topology_parser_excludes_efficiency_cores() {
        use crate::engine::hardware_probe::MobileThermalLevel;

        // 1. Snapdragon 8 Gen 3 (1 Prime X4 + 5 Perf A720 + 2 Eff A520) -> 6 P-cores
        let snapdragon_8_gen3 = [
            (0usize, 410u32), // E-core (Cortex-A520)
            (1, 410),         // E-core (Cortex-A520)
            (2, 820),         // P-core (Cortex-A720)
            (3, 820),         // P-core (Cortex-A720)
            (4, 880),         // P-core (Cortex-A720)
            (5, 880),         // P-core (Cortex-A720)
            (6, 880),         // P-core (Cortex-A720)
            (7, 1024),        // Prime (Cortex-X4)
        ];
        assert_eq!(
            parse_android_pcore_count(&snapdragon_8_gen3, MobileThermalLevel::Nominal),
            6
        );
        assert_eq!(
            parse_android_pcore_count(&snapdragon_8_gen3, MobileThermalLevel::Fair),
            6
        );
        assert_eq!(
            parse_android_pcore_count(&snapdragon_8_gen3, MobileThermalLevel::Serious),
            3
        );
        assert_eq!(
            parse_android_pcore_count(&snapdragon_8_gen3, MobileThermalLevel::Critical),
            1
        );

        // 2. Google Tensor G4 (1 Prime X4 + 3 Perf A720 + 4 Eff A520) -> 4 P-cores
        let tensor_g4 = [
            (0usize, 380u32), // E-core
            (1, 380),         // E-core
            (2, 380),         // E-core
            (3, 380),         // E-core
            (4, 820),         // P-core
            (5, 820),         // P-core
            (6, 820),         // P-core
            (7, 1024),        // Prime
        ];
        assert_eq!(
            parse_android_pcore_count(&tensor_g4, MobileThermalLevel::Nominal),
            4
        );
        assert_eq!(
            parse_android_pcore_count(&tensor_g4, MobileThermalLevel::Fair),
            4
        );
        assert_eq!(
            parse_android_pcore_count(&tensor_g4, MobileThermalLevel::Serious),
            2
        );
        assert_eq!(
            parse_android_pcore_count(&tensor_g4, MobileThermalLevel::Critical),
            1
        );

        // 3. Exact 60% capacity boundary & u32-overflow-safe kHz frequencies
        let boundary = [(0usize, 599u32), (1, 600), (2, 1000)];
        assert_eq!(
            parse_android_pcore_count(&boundary, MobileThermalLevel::Nominal),
            2
        );
        assert_eq!(
            parse_android_pcore_count(&boundary, MobileThermalLevel::Serious),
            2
        );
        let large_u32 = [(0usize, u32::MAX / 2), (1, u32::MAX)];
        assert_eq!(
            parse_android_pcore_count(&large_u32, MobileThermalLevel::Nominal),
            1
        );

        // 4. Uniform desktop / workstation cores (16x uniform) -> clamped to 1..=8
        let desktop_16: Vec<(usize, u32)> = (0..16).map(|id| (id, 1024)).collect();
        assert_eq!(
            parse_android_pcore_count(&desktop_16, MobileThermalLevel::Nominal),
            8
        );
        assert_eq!(
            parse_android_pcore_count(&desktop_16, MobileThermalLevel::Serious),
            4
        );
        assert_eq!(
            parse_android_pcore_count(&desktop_16, MobileThermalLevel::Critical),
            1
        );

        // 5. Degenerate / single-core / empty topologies never return 0 or exceed physical count
        assert_eq!(
            parse_android_pcore_count(&[], MobileThermalLevel::Nominal),
            1
        );
        assert_eq!(
            parse_android_pcore_count(&[(0, 0), (1, 0)], MobileThermalLevel::Serious),
            1
        );
        assert_eq!(
            parse_android_pcore_count(&[(0, 1024)], MobileThermalLevel::Serious),
            1
        );

        // 6. Live host detector obeys mobile 1..=8 clamp and monotonic thermal throttling
        let t_nom = detect_mobile_pcore_threads(MobileThermalLevel::Nominal);
        let t_fair = detect_mobile_pcore_threads(MobileThermalLevel::Fair);
        let t_ser = detect_mobile_pcore_threads(MobileThermalLevel::Serious);
        let t_crit = detect_mobile_pcore_threads(MobileThermalLevel::Critical);
        assert!((1..=8).contains(&t_nom));
        assert_eq!(t_nom, t_fair);
        assert!(t_ser <= t_nom && t_ser >= 1);
        assert_eq!(t_crit, 1);
    }
}
