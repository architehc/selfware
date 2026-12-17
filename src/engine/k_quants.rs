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
//! - **Zero-dependency multi-threaded matvec & batched prefill GEMM**:
//!   [`matvec_parallel`], [`matvec_batch_q8_0`], and [`matvec_batch_q8_0_with_acts`]
//!   dispatched across a persistent dynamic-work-stealing `std::thread` pool
//!   with 4-row × B-token ARM64 NEON `i8mm` (`smmla`) / `dotprod` (`sdot`)
//!   microkernels.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, TryLockError};
use std::thread::{self, JoinHandle};

use anyhow::{bail, ensure, Result};

use super::gguf_preflight::GgmlType;
pub use super::quant_kernels::{
    advise_weight_region_dontneed, detect_mobile_pcore_threads, detect_physical_pcore_threads,
    parse_android_pcore_count,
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

/// ARM64 L1 data-cache read prefetch (`prfm pldl1keep`).
///
/// # Safety
/// Hardware prefetch is architecturally non-faulting on AArch64; callers guard
/// lookahead indices (`b + 2 < n_blocks`) so prefetches stay within valid
/// weight buffers.
#[cfg(target_arch = "aarch64")]
#[inline(always)]
unsafe fn prefetch_l1(ptr: *const u8) {
    core::arch::asm!(
        "prfm pldl1keep, [{p}]",
        p = in(reg) ptr,
        options(nostack, preserves_flags, readonly),
    );
}

/// Transpose four 8-byte rows (`r0..r3`, each 8 `u8` values) into two
/// `uint8x16_t` vectors holding the 8 transposed 4-byte columns `[col0..col3]`
/// and `[col4..col7]` strictly in NEON registers (zero stack spill).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn transpose_4x8_u8_neon(
    r0: [u8; 8],
    r1: [u8; 8],
    r2: [u8; 8],
    r3: [u8; 8],
) -> (
    std::arch::aarch64::uint8x16_t,
    std::arch::aarch64::uint8x16_t,
) {
    use std::arch::aarch64::*;
    let v0 = vld1_u8(r0.as_ptr());
    let v1 = vld1_u8(r1.as_ptr());
    let v2 = vld1_u8(r2.as_ptr());
    let v3 = vld1_u8(r3.as_ptr());
    // Interleave r0 with r1 -> [r0[0],r1[0], r0[1],r1[1], ... r0[7],r1[7]]
    let t01 = vcombine_u8(vzip1_u8(v0, v1), vzip2_u8(v0, v1));
    let t23 = vcombine_u8(vzip1_u8(v2, v3), vzip2_u8(v2, v3));
    let t01_16 = vreinterpretq_u16_u8(t01);
    let t23_16 = vreinterpretq_u16_u8(t23);
    // Interleave pairs -> [r0[k], r1[k], r2[k], r3[k]] for k=0..3 and k=4..7
    let cols_03 = vreinterpretq_u8_u16(vzip1q_u16(t01_16, t23_16));
    let cols_47 = vreinterpretq_u8_u16(vzip2q_u16(t01_16, t23_16));
    (cols_03, cols_47)
}

/// Extract column `COL` (`0..=3`) of 4 `u8` elements from a 16-byte transposed
/// matrix into `float32x4_t` in 3 NEON instructions.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn col4_u8_to_f32_neon<const COL: i32>(
    cols: std::arch::aarch64::uint8x16_t,
) -> std::arch::aarch64::float32x4_t {
    use std::arch::aarch64::*;
    let lane_u32 = vgetq_lane_u32::<COL>(vreinterpretq_u32_u8(cols));
    let bytes = vreinterpret_u8_u32(vdup_n_u32(lane_u32));
    let u16s = vget_low_u16(vmovl_u8(bytes));
    vcvtq_f32_u32(vmovl_u16(u16s))
}

/// Extract column `COL` (`0..=3`) of 4 signed `i8` elements from a 16-byte
/// transposed matrix into `int32x4_t` in 3 NEON instructions.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn col4_s8_to_s32_neon<const COL: i32>(
    cols: std::arch::aarch64::uint8x16_t,
) -> std::arch::aarch64::int32x4_t {
    use std::arch::aarch64::*;
    let lane_u32 = vgetq_lane_u32::<COL>(vreinterpretq_u32_u8(cols));
    let bytes = vreinterpret_s8_u32(vdup_n_u32(lane_u32));
    let s16s = vget_low_s16(vmovl_s8(bytes));
    vmovl_s16(s16s)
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

/// ARMv8.6-A / ARMv9-A `i8mm` 2×8 × 8×2 signed int8 matrix multiply-accumulate:
/// - `a[0..8]` = row 0, `a[8..16]` = row 1
/// - `b[0..8]` = tok 0, `b[8..16]` = tok 1
/// - `acc[0] += dot(row0, tok0)`, `acc[1] += dot(row0, tok1)`,
///   `acc[2] += dot(row1, tok0)`, `acc[3] += dot(row1, tok1)`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[inline]
unsafe fn neon_smmla_s32(
    mut acc: std::arch::aarch64::int32x4_t,
    a: std::arch::aarch64::int8x16_t,
    b: std::arch::aarch64::int8x16_t,
) -> std::arch::aarch64::int32x4_t {
    core::arch::asm!(
        "smmla {acc:v}.4s, {a:v}.16b, {b:v}.16b",
        acc = inout(vreg) acc,
        a = in(vreg) a,
        b = in(vreg) b,
        options(pure, nomem, nostack, preserves_flags),
    );
    acc
}

/// Pairwise-reduce four `int32x4_t` accumulators `[a0, a1, a2, a3]` into a
/// single `int32x4_t` `[sum(a0), sum(a1), sum(a2), sum(a3)]` using three
/// `vpaddq_s32` instructions (zero SIMD-to-GPR cross-domain `vaddvq_s32` stalls).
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
#[target_feature(enable = "avx512f,f16c")]
#[inline]
unsafe fn f16x4_to_f32x4_avx512(b0: u16, b1: u16, b2: u16, b3: u16) -> std::arch::x86_64::__m128 {
    use std::arch::x86_64::*;
    _mm_cvtph_ps(_mm_set_epi16(
        0, 0, 0, 0, b3 as i16, b2 as i16, b1 as i16, b0 as i16,
    ))
}

/// Branchless bit-parallel unpack of all 8 6-bit `(scale, min)` pairs from a
/// 12-byte `Q4_K`/`Q5_K` `scales` header, identical to `get_scale_min_k4(0..8)`.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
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
    let diffs = _mm256_sub_ps(pos, neg);
    let mut df = [0.0f32; 8];
    let mut xs = [0.0f32; 8];
    _mm256_storeu_ps(df.as_mut_ptr(), diffs);
    _mm256_storeu_ps(xs.as_mut_ptr(), xsc8);
    for i in 0..8 {
        total = xs[i].mul_add(df[i], total);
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

        #[cfg(target_arch = "aarch64")]
        if std::arch::is_aarch64_feature_detected!("neon") {
            // SAFETY: NEON detected above; lengths are exact multiples of 32.
            unsafe {
                self.quantize_into_neon(x, n_blocks);
            }
            return Ok(());
        }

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

    #[cfg(target_arch = "aarch64")]
    #[target_feature(enable = "neon")]
    unsafe fn quantize_into_neon(&mut self, x: &[f32], n_blocks: usize) {
        use std::arch::aarch64::*;
        self.scales.resize(n_blocks, 0.0);
        self.quants.resize(n_blocks * QK_Q8_0, 0);
        self.bsums.resize(n_blocks, 0);
        self.bsums16.resize(n_blocks * 2, 0);

        let x_ptr = x.as_ptr();
        let sc_ptr = self.scales.as_mut_ptr();
        let q_ptr = self.quants.as_mut_ptr();
        let bs_ptr = self.bsums.as_mut_ptr();
        let bs16_ptr = self.bsums16.as_mut_ptr();

        let v_zero = vdupq_n_f32(0.0);
        let v_min = vdupq_n_f32(-127.0);
        let v_max = vdupq_n_f32(127.0);

        for b in 0..n_blocks {
            let xp = x_ptr.add(b * QK_Q8_0);
            let v0 = vld1q_f32(xp);
            let v1 = vld1q_f32(xp.add(4));
            let v2 = vld1q_f32(xp.add(8));
            let v3 = vld1q_f32(xp.add(12));
            let v4 = vld1q_f32(xp.add(16));
            let v5 = vld1q_f32(xp.add(20));
            let v6 = vld1q_f32(xp.add(24));
            let v7 = vld1q_f32(xp.add(28));

            let m01 = vmaxnmq_f32(vabsq_f32(v0), vabsq_f32(v1));
            let m23 = vmaxnmq_f32(vabsq_f32(v2), vabsq_f32(v3));
            let m45 = vmaxnmq_f32(vabsq_f32(v4), vabsq_f32(v5));
            let m67 = vmaxnmq_f32(vabsq_f32(v6), vabsq_f32(v7));
            let m03 = vmaxnmq_f32(m01, m23);
            let m47 = vmaxnmq_f32(m45, m67);
            let amax = vmaxnmvq_f32(vmaxnmq_f32(vmaxnmq_f32(m03, m47), v_zero));

            let d = amax / 127.0;
            let inv_d = if d != 0.0 { 1.0 / d } else { 0.0 };
            *sc_ptr.add(b) = d;
            let v_inv = vdupq_n_f32(inv_d);

            let q0 = vcvtaq_s32_f32(vminnmq_f32(vmaxnmq_f32(vmulq_f32(v0, v_inv), v_min), v_max));
            let q1 = vcvtaq_s32_f32(vminnmq_f32(vmaxnmq_f32(vmulq_f32(v1, v_inv), v_min), v_max));
            let q2 = vcvtaq_s32_f32(vminnmq_f32(vmaxnmq_f32(vmulq_f32(v2, v_inv), v_min), v_max));
            let q3 = vcvtaq_s32_f32(vminnmq_f32(vmaxnmq_f32(vmulq_f32(v3, v_inv), v_min), v_max));
            let q4 = vcvtaq_s32_f32(vminnmq_f32(vmaxnmq_f32(vmulq_f32(v4, v_inv), v_min), v_max));
            let q5 = vcvtaq_s32_f32(vminnmq_f32(vmaxnmq_f32(vmulq_f32(v5, v_inv), v_min), v_max));
            let q6 = vcvtaq_s32_f32(vminnmq_f32(vmaxnmq_f32(vmulq_f32(v6, v_inv), v_min), v_max));
            let q7 = vcvtaq_s32_f32(vminnmq_f32(vmaxnmq_f32(vmulq_f32(v7, v_inv), v_min), v_max));

            let q_lo = vcombine_s8(
                vqmovn_s16(vcombine_s16(vqmovn_s32(q0), vqmovn_s32(q1))),
                vqmovn_s16(vcombine_s16(vqmovn_s32(q2), vqmovn_s32(q3))),
            );
            let q_hi = vcombine_s8(
                vqmovn_s16(vcombine_s16(vqmovn_s32(q4), vqmovn_s32(q5))),
                vqmovn_s16(vcombine_s16(vqmovn_s32(q6), vqmovn_s32(q7))),
            );

            let qp = q_ptr.add(b * QK_Q8_0);
            vst1q_s8(qp, q_lo);
            vst1q_s8(qp.add(16), q_hi);

            let sum_lo = i32::from(vaddlvq_s8(q_lo));
            let sum_hi = i32::from(vaddlvq_s8(q_hi));
            *bs16_ptr.add(b * 2) = sum_lo;
            *bs16_ptr.add(b * 2 + 1) = sum_hi;
            *bs_ptr.add(b) = sum_lo + sum_hi;
        }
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
            total = act.scales[ab0].mul_add(
                d * f32::from(sc1) * (dot0 as f32) - dmin * f32::from(m1) * (act.bsums[ab0] as f32),
                total,
            );
            total = act.scales[ab1].mul_add(
                d * f32::from(sc2) * (dot1 as f32) - dmin * f32::from(m2) * (act.bsums[ab1] as f32),
                total,
            );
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

            total = (*act.scales.get_unchecked(ab0)).mul_add(
                d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (*act.bsums.get_unchecked(ab0) as f32),
                total,
            );
            total = (*act.scales.get_unchecked(ab1)).mul_add(
                d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (*act.bsums.get_unchecked(ab1) as f32),
                total,
            );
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

            total = (*act.scales.get_unchecked(ab0)).mul_add(
                d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (*act.bsums.get_unchecked(ab0) as f32),
                total,
            );
            total = (*act.scales.get_unchecked(ab1)).mul_add(
                d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (*act.bsums.get_unchecked(ab1) as f32),
                total,
            );
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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

            total = (*act.scales.get_unchecked(ab0)).mul_add(
                d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (*act.bsums.get_unchecked(ab0) as f32),
                total,
            );
            total = (*act.scales.get_unchecked(ab1)).mul_add(
                d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (*act.bsums.get_unchecked(ab1) as f32),
                total,
            );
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
            total = act.scales[ab0].mul_add(
                d * f32::from(sc1) * (dot0 as f32) - dmin * f32::from(m1) * (act.bsums[ab0] as f32),
                total,
            );
            total = act.scales[ab1].mul_add(
                d * f32::from(sc2) * (dot1 as f32) - dmin * f32::from(m2) * (act.bsums[ab1] as f32),
                total,
            );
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

            total = (*act.scales.get_unchecked(ab0)).mul_add(
                d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (*act.bsums.get_unchecked(ab0) as f32),
                total,
            );
            total = (*act.scales.get_unchecked(ab1)).mul_add(
                d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (*act.bsums.get_unchecked(ab1) as f32),
                total,
            );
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

            total = (*act.scales.get_unchecked(ab0)).mul_add(
                d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (*act.bsums.get_unchecked(ab0) as f32),
                total,
            );
            total = (*act.scales.get_unchecked(ab1)).mul_add(
                d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (*act.bsums.get_unchecked(ab1) as f32),
                total,
            );
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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

            total = (*act.scales.get_unchecked(ab0)).mul_add(
                d * f32::from(sc1) * (dot0 as f32)
                    - dmin * f32::from(m1) * (*act.bsums.get_unchecked(ab0) as f32),
                total,
            );
            total = (*act.scales.get_unchecked(ab1)).mul_add(
                d * f32::from(sc2) * (dot1 as f32)
                    - dmin * f32::from(m2) * (*act.bsums.get_unchecked(ab1) as f32),
                total,
            );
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
                total = (d * act.scales[base_ab + g]).mul_add(gs as f32, total);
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
                total = (d * *act.scales.get_unchecked(base_ab + g)).mul_add(gs as f32, total);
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
                total = (d * *act.scales.get_unchecked(base_ab + g)).mul_add(gs as f32, total);
            }
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
            let d_xsc = _mm_mul_ps(_mm_set1_ps(d), xsc4);
            let gs_f = _mm_cvtepi32_ps(gs4);
            let mut sc_arr = [0.0f32; 4];
            let mut gs_arr = [0.0f32; 4];
            _mm_storeu_ps(sc_arr.as_mut_ptr(), d_xsc);
            _mm_storeu_ps(gs_arr.as_mut_ptr(), gs_f);
            total = sc_arr[0].mul_add(gs_arr[0], total);
            total = sc_arr[1].mul_add(gs_arr[1], total);
            total = sc_arr[2].mul_add(gs_arr[2], total);
            total = sc_arr[3].mul_add(gs_arr[3], total);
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
                total = (d * *act.scales.get_unchecked(ab)).mul_add(gs as f32, total);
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

/// Unpack the 12-byte packed 6-bit sub-block scales from a `Q3_K` block into
/// sixteen signed `i8` scales in `-32..=31` (`raw_u6 - 32`).
#[inline(always)]
fn unpack_q3_k_scales(raw: &[u8]) -> [i8; 16] {
    const KMASK1: u32 = 0x0303_0303;
    const KMASK2: u32 = 0x0f0f_0f0f;

    let mut aux = [
        u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]),
        u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]),
        u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]),
        0u32,
    ];
    let tmp = aux[2];
    aux[2] = ((aux[0] >> 4) & KMASK2) | (((tmp >> 4) & KMASK1) << 4);
    aux[3] = ((aux[1] >> 4) & KMASK2) | (((tmp >> 6) & KMASK1) << 4);
    aux[0] = (aux[0] & KMASK2) | ((tmp & KMASK1) << 4);
    aux[1] = (aux[1] & KMASK2) | (((tmp >> 2) & KMASK1) << 4);

    let mut out = [0i8; 16];
    for (i, &w) in aux.iter().enumerate() {
        let bytes = w.to_le_bytes();
        out[i * 4] = bytes[0].wrapping_sub(32) as i8;
        out[i * 4 + 1] = bytes[1].wrapping_sub(32) as i8;
        out[i * 4 + 2] = bytes[2].wrapping_sub(32) as i8;
        out[i * 4 + 3] = bytes[3].wrapping_sub(32) as i8;
    }
    out
}

/// Fast quantized dot product between a packed `Q3_K` weight row and a
/// pre-quantized [`Q8_0Activation`].
pub fn vec_dot_q3_k_q8_0(w_raw: &[u8], act: &Q8_0Activation, isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_Q3_K),
        "Q3_K weight buffer length {} is not a multiple of {BYTES_Q3_K}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_Q3_K;
    ensure!(
        act.len() == n_blocks * QK_Q3_K,
        "Q8_0Activation length {} does not match {} Q3_K blocks ({})",
        act.len(),
        n_blocks,
        n_blocks * QK_Q3_K
    );

    #[cfg(target_arch = "aarch64")]
    {
        if matches!(isa, CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod checked above; lengths validated above.
            return Ok(unsafe { vec_dot_q3_k_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON checked above; lengths validated above.
            return Ok(unsafe { vec_dot_q3_k_q8_0_neon(w_raw, act, n_blocks) });
        }
    }

    let _ = isa;
    Ok(vec_dot_q3_k_q8_0_scalar(w_raw, act, n_blocks))
}

fn vec_dot_q3_k_q8_0_scalar(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q3_K..(b + 1) * BYTES_Q3_K];
        let hmask = &blk[0..32];
        let qs = &blk[32..96];
        let sc = unpack_q3_k_scales(&blk[96..108]);
        let d_all = f16_to_f32(u16::from_le_bytes([blk[108], blk[109]]));

        for half in 0..2 {
            let q = &qs[half * 32..(half + 1) * 32];
            for j in 0..4 {
                let shift = (j * 2) as u32;
                let m = 1u8 << (half * 4 + j);
                let ab = b * 8 + half * 4 + j;
                let x = &act.quants[ab * 32..(ab + 1) * 32];
                let mut dot0 = 0i32;
                let mut dot1 = 0i32;
                for l in 0..16 {
                    let q3_0 =
                        i32::from((q[l] >> shift) & 3) - if (hmask[l] & m) != 0 { 0 } else { 4 };
                    let q3_1 = i32::from((q[16 + l] >> shift) & 3)
                        - if (hmask[16 + l] & m) != 0 { 0 } else { 4 };
                    dot0 += q3_0 * i32::from(x[l]);
                    dot1 += q3_1 * i32::from(x[16 + l]);
                }
                let is0 = half * 8 + j * 2;
                let gsum = i32::from(sc[is0]) * dot0 + i32::from(sc[is0 + 1]) * dot1;
                total = (d_all * act.scales[ab]).mul_add(gsum as f32, total);
            }
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_q3_k_q8_0_neon_dotprod(
    w_raw: &[u8],
    act: &Q8_0Activation,
    n_blocks: usize,
) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let zero = vdupq_n_s32(0);
    let mask03 = vdupq_n_u8(0x03);
    let four_u8 = vdupq_n_u8(4);

    for b in 0..n_blocks {
        let blk_ptr = w_raw.as_ptr().add(b * BYTES_Q3_K);
        let hm_lo = vld1q_u8(blk_ptr);
        let hm_hi = vld1q_u8(blk_ptr.add(16));
        let sc = unpack_q3_k_scales(core::slice::from_raw_parts(blk_ptr.add(96), 12));
        let d_all = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(108), *blk_ptr.add(109)]));

        for half in 0..2 {
            let qp = blk_ptr.add(32 + half * 32);
            let mut q_lo = vld1q_u8(qp);
            let mut q_hi = vld1q_u8(qp.add(16));
            for j in 0..4 {
                let m_vec = vdupq_n_u8(1u8 << (half * 4 + j));
                let w_lo = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q_lo, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_lo, m_vec))),
                );
                let w_hi = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q_hi, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_hi, m_vec))),
                );
                let ab = b * 8 + half * 4 + j;
                let xp = act.quants.as_ptr().add(ab * 32);
                let dot0 = vaddvq_s32(neon_sdot_s32(zero, w_lo, vld1q_s8(xp)));
                let dot1 = vaddvq_s32(neon_sdot_s32(zero, w_hi, vld1q_s8(xp.add(16))));
                let is0 = half * 8 + j * 2;
                let gsum = i32::from(sc[is0]) * dot0 + i32::from(sc[is0 + 1]) * dot1;
                total = (d_all * *act.scales.get_unchecked(ab)).mul_add(gsum as f32, total);
                q_lo = vshrq_n_u8::<2>(q_lo);
                q_hi = vshrq_n_u8::<2>(q_hi);
            }
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_q3_k_q8_0_neon(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mask03 = vdupq_n_u8(0x03);
    let four_u8 = vdupq_n_u8(4);

    for b in 0..n_blocks {
        let blk_ptr = w_raw.as_ptr().add(b * BYTES_Q3_K);
        let hm_lo = vld1q_u8(blk_ptr);
        let hm_hi = vld1q_u8(blk_ptr.add(16));
        let sc = unpack_q3_k_scales(core::slice::from_raw_parts(blk_ptr.add(96), 12));
        let d_all = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(108), *blk_ptr.add(109)]));

        for half in 0..2 {
            let qp = blk_ptr.add(32 + half * 32);
            let mut q_lo = vld1q_u8(qp);
            let mut q_hi = vld1q_u8(qp.add(16));
            for j in 0..4 {
                let m_vec = vdupq_n_u8(1u8 << (half * 4 + j));
                let w_lo = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q_lo, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_lo, m_vec))),
                );
                let w_hi = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q_hi, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_hi, m_vec))),
                );
                let ab = b * 8 + half * 4 + j;
                let xp = act.quants.as_ptr().add(ab * 32);
                let dot0 = neon_dot16_s8_vmull(w_lo, vld1q_s8(xp));
                let dot1 = neon_dot16_s8_vmull(w_hi, vld1q_s8(xp.add(16)));
                let is0 = half * 8 + j * 2;
                let gsum = i32::from(sc[is0]) * dot0 + i32::from(sc[is0 + 1]) * dot1;
                total = (d_all * *act.scales.get_unchecked(ab)).mul_add(gsum as f32, total);
                q_lo = vshrq_n_u8::<2>(q_lo);
                q_hi = vshrq_n_u8::<2>(q_hi);
            }
        }
    }
    total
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

/// Fast quantized dot product between a packed `Q2_K` weight row and a
/// pre-quantized [`Q8_0Activation`].
pub fn vec_dot_q2_k_q8_0(w_raw: &[u8], act: &Q8_0Activation, isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_Q2_K),
        "Q2_K weight buffer length {} is not a multiple of {BYTES_Q2_K}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_Q2_K;
    ensure!(
        act.len() == n_blocks * QK_Q2_K,
        "Q8_0Activation length {} does not match {} Q2_K blocks ({})",
        act.len(),
        n_blocks,
        n_blocks * QK_Q2_K
    );

    #[cfg(target_arch = "aarch64")]
    {
        if matches!(isa, CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod checked above; lengths validated above.
            return Ok(unsafe { vec_dot_q2_k_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON checked above; lengths validated above.
            return Ok(unsafe { vec_dot_q2_k_q8_0_neon(w_raw, act, n_blocks) });
        }
    }

    let _ = isa;
    Ok(vec_dot_q2_k_q8_0_scalar(w_raw, act, n_blocks))
}

fn vec_dot_q2_k_q8_0_scalar(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q2_K..(b + 1) * BYTES_Q2_K];
        let scales = &blk[0..16];
        let qs = &blk[16..80];
        let d = f16_to_f32(u16::from_le_bytes([blk[80], blk[81]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[82], blk[83]]));

        for half in 0..2 {
            let q = &qs[half * 32..(half + 1) * 32];
            for j in 0..4 {
                let shift = (j * 2) as u32;
                let ab = b * 8 + half * 4 + j;
                let x = &act.quants[ab * 32..(ab + 1) * 32];
                let mut dot0 = 0i32;
                let mut dot1 = 0i32;
                for l in 0..16 {
                    dot0 += i32::from((q[l] >> shift) & 3) * i32::from(x[l]);
                    dot1 += i32::from((q[16 + l] >> shift) & 3) * i32::from(x[16 + l]);
                }
                let is0 = half * 8 + j * 2;
                let sc0 = scales[is0];
                let sc1 = scales[is0 + 1];
                let sum_sc = i32::from(sc0 & 0x0f) * dot0 + i32::from(sc1 & 0x0f) * dot1;
                let sum_mn = i32::from(sc0 >> 4) * act.bsums16[ab * 2]
                    + i32::from(sc1 >> 4) * act.bsums16[ab * 2 + 1];
                let diff = d * (sum_sc as f32) - dmin * (sum_mn as f32);
                total = act.scales[ab].mul_add(diff, total);
            }
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_q2_k_q8_0_neon_dotprod(
    w_raw: &[u8],
    act: &Q8_0Activation,
    n_blocks: usize,
) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let zero = vdupq_n_s32(0);
    let mask03 = vdupq_n_u8(0x03);

    for b in 0..n_blocks {
        let blk_ptr = w_raw.as_ptr().add(b * BYTES_Q2_K);
        let d = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(80), *blk_ptr.add(81)]));
        let dmin = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(82), *blk_ptr.add(83)]));

        for half in 0..2 {
            let qp = blk_ptr.add(16 + half * 32);
            let mut q_lo = vld1q_u8(qp);
            let mut q_hi = vld1q_u8(qp.add(16));
            for j in 0..4 {
                let w_lo = vreinterpretq_s8_u8(vandq_u8(q_lo, mask03));
                let w_hi = vreinterpretq_s8_u8(vandq_u8(q_hi, mask03));
                let ab = b * 8 + half * 4 + j;
                let xp = act.quants.as_ptr().add(ab * 32);
                let dot0 = vaddvq_s32(neon_sdot_s32(zero, w_lo, vld1q_s8(xp)));
                let dot1 = vaddvq_s32(neon_sdot_s32(zero, w_hi, vld1q_s8(xp.add(16))));
                let is0 = half * 8 + j * 2;
                let sc0 = *blk_ptr.add(is0);
                let sc1 = *blk_ptr.add(is0 + 1);
                let sum_sc = i32::from(sc0 & 0x0f) * dot0 + i32::from(sc1 & 0x0f) * dot1;
                let sum_mn = i32::from(sc0 >> 4) * *act.bsums16.get_unchecked(ab * 2)
                    + i32::from(sc1 >> 4) * *act.bsums16.get_unchecked(ab * 2 + 1);
                let diff = d * (sum_sc as f32) - dmin * (sum_mn as f32);
                total = (*act.scales.get_unchecked(ab)).mul_add(diff, total);
                q_lo = vshrq_n_u8::<2>(q_lo);
                q_hi = vshrq_n_u8::<2>(q_hi);
            }
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_q2_k_q8_0_neon(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mask03 = vdupq_n_u8(0x03);

    for b in 0..n_blocks {
        let blk_ptr = w_raw.as_ptr().add(b * BYTES_Q2_K);
        let d = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(80), *blk_ptr.add(81)]));
        let dmin = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(82), *blk_ptr.add(83)]));

        for half in 0..2 {
            let qp = blk_ptr.add(16 + half * 32);
            let mut q_lo = vld1q_u8(qp);
            let mut q_hi = vld1q_u8(qp.add(16));
            for j in 0..4 {
                let w_lo = vreinterpretq_s8_u8(vandq_u8(q_lo, mask03));
                let w_hi = vreinterpretq_s8_u8(vandq_u8(q_hi, mask03));
                let ab = b * 8 + half * 4 + j;
                let xp = act.quants.as_ptr().add(ab * 32);
                let dot0 = neon_dot16_s8_vmull(w_lo, vld1q_s8(xp));
                let dot1 = neon_dot16_s8_vmull(w_hi, vld1q_s8(xp.add(16)));
                let is0 = half * 8 + j * 2;
                let sc0 = *blk_ptr.add(is0);
                let sc1 = *blk_ptr.add(is0 + 1);
                let sum_sc = i32::from(sc0 & 0x0f) * dot0 + i32::from(sc1 & 0x0f) * dot1;
                let sum_mn = i32::from(sc0 >> 4) * *act.bsums16.get_unchecked(ab * 2)
                    + i32::from(sc1 >> 4) * *act.bsums16.get_unchecked(ab * 2 + 1);
                let diff = d * (sum_sc as f32) - dmin * (sum_mn as f32);
                total = (*act.scales.get_unchecked(ab)).mul_add(diff, total);
                q_lo = vshrq_n_u8::<2>(q_lo);
                q_hi = vshrq_n_u8::<2>(q_hi);
            }
        }
    }
    total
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
            total = (dl * act.scales[ab]).mul_add(isum as f32, total);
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
            total = (dl * *act.scales.get_unchecked(ab)).mul_add(vaddvq_s32(acc) as f32, total);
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
            total = (dl * *act.scales.get_unchecked(ab)).mul_add(isum as f32, total);
        }
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
        let sc8 = _mm256_mul_ps(dl8, dx8);
        let mut s_arr = [0.0f32; 8];
        let mut i_arr = [0.0f32; 8];
        _mm256_storeu_ps(s_arr.as_mut_ptr(), sc8);
        _mm256_storeu_ps(i_arr.as_mut_ptr(), isums8);
        for i in 0..8 {
            total = s_arr[i].mul_add(i_arr[i], total);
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
            total = (dl * *act.scales.get_unchecked(ab)).mul_add(isum as f32, total);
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

#[cfg(target_arch = "aarch64")]
const IQ3S_SIGN_BIT_MASK: [u8; 16] = [1, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128];

/// Unpack one 32-weight `IQ3_S` sub-block `ib32 in 0..8` into two signed
/// `int8x16_t` vectors (`w_lo`, `w_hi`) whose values lie in `{-15..=+15}`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn unpack_iq3_s_sub32_neon(
    blk_ptr: *const u8,
    ib32: usize,
    bit_mask: std::arch::aarch64::uint8x16_t,
) -> (std::arch::aarch64::int8x16_t, std::arch::aarch64::int8x16_t) {
    use std::arch::aarch64::*;
    let qs_p = blk_ptr.add(2 + ib32 * 8);
    let qh_b = usize::from(*blk_ptr.add(66 + ib32));
    let sig_p = blk_ptr.add(74 + ib32 * 4);

    let i0 = usize::from(*qs_p) | ((qh_b & 1) << 8);
    let i1 = usize::from(*qs_p.add(1)) | (((qh_b >> 1) & 1) << 8);
    let i2 = usize::from(*qs_p.add(2)) | (((qh_b >> 2) & 1) << 8);
    let i3 = usize::from(*qs_p.add(3)) | (((qh_b >> 3) & 1) << 8);
    let i4 = usize::from(*qs_p.add(4)) | (((qh_b >> 4) & 1) << 8);
    let i5 = usize::from(*qs_p.add(5)) | (((qh_b >> 5) & 1) << 8);
    let i6 = usize::from(*qs_p.add(6)) | (((qh_b >> 6) & 1) << 8);
    let i7 = usize::from(*qs_p.add(7)) | (((qh_b >> 7) & 1) << 8);

    let mags_lo = [
        *IQ3S_GRID.get_unchecked(i0),
        *IQ3S_GRID.get_unchecked(i1),
        *IQ3S_GRID.get_unchecked(i2),
        *IQ3S_GRID.get_unchecked(i3),
    ];
    let mags_hi = [
        *IQ3S_GRID.get_unchecked(i4),
        *IQ3S_GRID.get_unchecked(i5),
        *IQ3S_GRID.get_unchecked(i6),
        *IQ3S_GRID.get_unchecked(i7),
    ];
    let m_lo = vreinterpretq_s8_u32(vld1q_u32(mags_lo.as_ptr()));
    let m_hi = vreinterpretq_s8_u32(vld1q_u32(mags_hi.as_ptr()));

    let sig_lo = vcombine_u8(vdup_n_u8(*sig_p), vdup_n_u8(*sig_p.add(1)));
    let sig_hi = vcombine_u8(vdup_n_u8(*sig_p.add(2)), vdup_n_u8(*sig_p.add(3)));
    let w_lo = vbslq_s8(vtstq_u8(sig_lo, bit_mask), vnegq_s8(m_lo), m_lo);
    let w_hi = vbslq_s8(vtstq_u8(sig_hi, bit_mask), vnegq_s8(m_hi), m_hi);
    (w_lo, w_hi)
}

fn vec_dot_iq3_s_q8_0_scalar(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_IQ3_S..(b + 1) * BYTES_IQ3_S];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs = &blk[2..66];
        let qh = &blk[66..74];
        let signs = &blk[74..106];
        let scales = &blk[106..110];

        for ib32 in 0..8 {
            let scale_byte = scales[ib32 / 2];
            let nib = (scale_byte >> (4 * (ib32 % 2))) & 0x0f;
            let db = d * f32::from(1 + 2 * nib);
            let qh_b = usize::from(qh[ib32]);
            let ab = b * 8 + ib32;
            let x_q = &act.quants[ab * 32..ab * 32 + 32];
            let mut isum = 0i32;

            for l in 0..4 {
                let idx1 = usize::from(qs[ib32 * 8 + 2 * l]) | (((qh_b >> (2 * l)) & 1) << 8);
                let idx2 =
                    usize::from(qs[ib32 * 8 + 2 * l + 1]) | (((qh_b >> (2 * l + 1)) & 1) << 8);
                let g1 = IQ3S_GRID[idx1].to_le_bytes();
                let g2 = IQ3S_GRID[idx2].to_le_bytes();
                let sig = signs[ib32 * 4 + l];
                for j in 0..4 {
                    let w1 = if (sig & (1u8 << j)) != 0 {
                        -i32::from(g1[j])
                    } else {
                        i32::from(g1[j])
                    };
                    let w2 = if (sig & (1u8 << (j + 4))) != 0 {
                        -i32::from(g2[j])
                    } else {
                        i32::from(g2[j])
                    };
                    isum += w1 * i32::from(x_q[8 * l + j]) + w2 * i32::from(x_q[8 * l + 4 + j]);
                }
            }
            total = (db * act.scales[ab]).mul_add(isum as f32, total);
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_iq3_s_q8_0_neon_dotprod(
    w_raw: &[u8],
    act: &Q8_0Activation,
    n_blocks: usize,
) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let bit_mask = vld1q_u8(IQ3S_SIGN_BIT_MASK.as_ptr());
    let zero = vdupq_n_s32(0);
    let w_base = w_raw.as_ptr();
    let x_base = act.quants.as_ptr();
    let s_base = act.scales.as_ptr();

    for b in 0..n_blocks {
        let blk_ptr = w_base.add(b * BYTES_IQ3_S);
        let d = f16_to_f32(u16::from_le_bytes([*blk_ptr, *blk_ptr.add(1)]));
        let scales_u32 = u32::from_le_bytes([
            *blk_ptr.add(106),
            *blk_ptr.add(107),
            *blk_ptr.add(108),
            *blk_ptr.add(109),
        ]);
        for ib32 in 0..8 {
            let nib = ((scales_u32 >> (4 * ib32)) & 0x0f) as u8;
            let db = d * f32::from(1 + 2 * nib);
            let (w_lo, w_hi) = unpack_iq3_s_sub32_neon(blk_ptr, ib32, bit_mask);
            let ab = b * 8 + ib32;
            let xp = x_base.add(ab * 32);
            let acc = neon_sdot_s32(
                neon_sdot_s32(zero, w_lo, vld1q_s8(xp)),
                w_hi,
                vld1q_s8(xp.add(16)),
            );
            total = (db * *s_base.add(ab)).mul_add(vaddvq_s32(acc) as f32, total);
        }
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_iq3_s_q8_0_neon(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let bit_mask = vld1q_u8(IQ3S_SIGN_BIT_MASK.as_ptr());
    let w_base = w_raw.as_ptr();
    let x_base = act.quants.as_ptr();
    let s_base = act.scales.as_ptr();

    for b in 0..n_blocks {
        let blk_ptr = w_base.add(b * BYTES_IQ3_S);
        let d = f16_to_f32(u16::from_le_bytes([*blk_ptr, *blk_ptr.add(1)]));
        let scales_u32 = u32::from_le_bytes([
            *blk_ptr.add(106),
            *blk_ptr.add(107),
            *blk_ptr.add(108),
            *blk_ptr.add(109),
        ]);
        for ib32 in 0..8 {
            let nib = ((scales_u32 >> (4 * ib32)) & 0x0f) as u8;
            let db = d * f32::from(1 + 2 * nib);
            let (w_lo, w_hi) = unpack_iq3_s_sub32_neon(blk_ptr, ib32, bit_mask);
            let ab = b * 8 + ib32;
            let xp = x_base.add(ab * 32);
            let isum = neon_dot32_s8_vmull(w_lo, w_hi, vld1q_s8(xp), vld1q_s8(xp.add(16)));
            total = (db * *s_base.add(ab)).mul_add(isum as f32, total);
        }
    }
    total
}

/// Fast quantized-activation dot product `IQ3_S × Q8_0`.
pub fn vec_dot_iq3_s_q8_0(w_raw: &[u8], act: &Q8_0Activation, isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_IQ3_S),
        "IQ3_S weight buffer length {} is not a multiple of {BYTES_IQ3_S}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_IQ3_S;
    ensure!(
        act.len() == n_blocks * QK_IQ3_S,
        "Q8_0Activation length {} != {} IQ3_S blocks ({})",
        act.len(),
        n_blocks,
        n_blocks * QK_IQ3_S
    );
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(isa, CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod detected above; lengths validated above.
            return Ok(unsafe { vec_dot_iq3_s_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON detected above; lengths validated above.
            return Ok(unsafe { vec_dot_iq3_s_q8_0_neon(w_raw, act, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_iq3_s_q8_0_scalar(w_raw, act, n_blocks))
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
            | GgmlType::Q2K
            | GgmlType::Q3K
            | GgmlType::Q4K
            | GgmlType::Q5K
            | GgmlType::Q6K
            | GgmlType::Iq4Nl
            | GgmlType::Iq4Xs
            | GgmlType::Iq3S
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
/// integer SIMD kernels for `Q8_0`, `Q4_0`, `Q2_K`, `Q3_K`, `Q4_K`, `Q5_K`,
/// `Q6_K`, `IQ4_NL`, `IQ4_XS`, and `IQ3_S`, and fast SIMD `f32` kernels for
/// `F32`, `F16`, `BF16`, `Q2_0`, `PTQ1_0`, and 1–3 bit `iq_lowbit` formats.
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
        GgmlType::Q2K => vec_dot_q2_k_q8_0(raw, act_q8, isa),
        GgmlType::Q3K => vec_dot_q3_k_q8_0(raw, act_q8, isa),
        GgmlType::Q4K => vec_dot_q4_k_q8_0(raw, act_q8, isa),
        GgmlType::Q5K => vec_dot_q5_k_q8_0(raw, act_q8, isa),
        GgmlType::Q6K => vec_dot_q6_k_q8_0(raw, act_q8, isa),
        GgmlType::Iq4Nl => vec_dot_iq4_nl_q8_0(raw, act_q8, isa),
        GgmlType::Iq4Xs => vec_dot_iq4_xs_q8_0(raw, act_q8, isa),
        GgmlType::Iq3S => vec_dot_iq3_s_q8_0(raw, act_q8, isa),
        GgmlType::F32
        | GgmlType::F16
        | GgmlType::Bf16
        | GgmlType::Q2_0
        | GgmlType::Ptq1_0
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
            let sc8 = _mm256_mul_ps(_mm256_set1_ps(ds[r]), xsc8);
            let mut s_arr = [0.0f32; 8];
            let mut g_arr = [0.0f32; 8];
            _mm256_storeu_ps(s_arr.as_mut_ptr(), sc8);
            _mm256_storeu_ps(g_arr.as_mut_ptr(), gs8);
            for i in 0..8 {
                totals[r] = s_arr[i].mul_add(g_arr[i], totals[r]);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
            let sc8 = _mm256_mul_ps(dl8, dx8);
            let mut s_arr = [0.0f32; 8];
            let mut i_arr = [0.0f32; 8];
            _mm256_storeu_ps(s_arr.as_mut_ptr(), sc8);
            _mm256_storeu_ps(i_arr.as_mut_ptr(), isums8);
            for i in 0..8 {
                totals[r] = s_arr[i].mul_add(i_arr[i], totals[r]);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
                totals[r] = sc_x0.mul_add(
                    ds[r] * f32::from(scs[r][is]) * (dot0 as f32)
                        - dmins[r] * f32::from(mins[r][is]) * bs0,
                    totals[r],
                );
                totals[r] = sc_x1.mul_add(
                    ds[r] * f32::from(scs[r][is + 1]) * (dot1 as f32)
                        - dmins[r] * f32::from(mins[r][is + 1]) * bs1,
                    totals[r],
                );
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
                totals[r] = sc_x0.mul_add(
                    ds[r] * f32::from(scs[r][is]) * (dot0 as f32)
                        - dmins[r] * f32::from(mins[r][is]) * bs0,
                    totals[r],
                );
                totals[r] = sc_x1.mul_add(
                    ds[r] * f32::from(scs[r][is + 1]) * (dot1 as f32)
                        - dmins[r] * f32::from(mins[r][is + 1]) * bs1,
                    totals[r],
                );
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
                    totals[r] = (d * act_sc[g]).mul_add(gs as f32, totals[r]);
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
                totals[r] = (dl * d_x).mul_add(isum as f32, totals[r]);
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
    let r0 = w_4rows.as_ptr();
    let r1 = r0.add(row_bytes);
    let r2 = r0.add(2 * row_bytes);
    let r3 = r0.add(3 * row_bytes);
    let mut totals_v = vdupq_n_f32(0.0);
    let zero = vdupq_n_s32(0);
    for b in 0..n_blocks {
        if b + 4 < n_blocks {
            let pf_off = (b + 4) * BYTES_Q8_0;
            prefetch_l1(r0.add(pf_off));
            prefetch_l1(r1.add(pf_off));
            prefetch_l1(r2.add(pf_off));
            prefetch_l1(r3.add(pf_off));
        }
        let d_x_v = vdupq_n_f32(*act.scales.get_unchecked(b));
        let xp = act.quants.as_ptr().add(b * QK_Q8_0);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let off = b * BYTES_Q8_0;

        let p0 = r0.add(off);
        let p1 = r1.add(off);
        let p2 = r2.add(off);
        let p3 = r3.add(off);

        let mut dw_v = vdupq_n_f32(f16_to_f32(u16::from_le_bytes([*p0, *p0.add(1)])));
        dw_v = vsetq_lane_f32::<1>(f16_to_f32(u16::from_le_bytes([*p1, *p1.add(1)])), dw_v);
        dw_v = vsetq_lane_f32::<2>(f16_to_f32(u16::from_le_bytes([*p2, *p2.add(1)])), dw_v);
        dw_v = vsetq_lane_f32::<3>(f16_to_f32(u16::from_le_bytes([*p3, *p3.add(1)])), dw_v);

        let q0 = p0.add(2) as *const i8;
        let q1 = p1.add(2) as *const i8;
        let q2 = p2.add(2) as *const i8;
        let q3 = p3.add(2) as *const i8;

        let acc0 = neon_sdot_s32(
            neon_sdot_s32(zero, vld1q_s8(q0), x0),
            vld1q_s8(q0.add(16)),
            x1,
        );
        let acc1 = neon_sdot_s32(
            neon_sdot_s32(zero, vld1q_s8(q1), x0),
            vld1q_s8(q1.add(16)),
            x1,
        );
        let acc2 = neon_sdot_s32(
            neon_sdot_s32(zero, vld1q_s8(q2), x0),
            vld1q_s8(q2.add(16)),
            x1,
        );
        let acc3 = neon_sdot_s32(
            neon_sdot_s32(zero, vld1q_s8(q3), x0),
            vld1q_s8(q3.add(16)),
            x1,
        );

        let dots = vcvtq_f32_s32(neon_hsum_4x_s32(acc0, acc1, acc2, acc3));
        totals_v = vaddq_f32(totals_v, vmulq_f32(vmulq_f32(dw_v, d_x_v), dots));
    }
    let mut totals = [0.0f32; 4];
    vst1q_f32(totals.as_mut_ptr(), totals_v);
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
    let r0 = w_4rows.as_ptr();
    let r1 = r0.add(row_bytes);
    let r2 = r0.add(2 * row_bytes);
    let r3 = r0.add(3 * row_bytes);
    let mut totals_v = vdupq_n_f32(0.0);
    let mask = vdupq_n_u8(0x0f);
    let eight = vdupq_n_s8(8);
    let zero = vdupq_n_s32(0);
    for b in 0..n_blocks {
        if b + 4 < n_blocks {
            let pf_off = (b + 4) * BYTES_Q4_0;
            prefetch_l1(r0.add(pf_off));
            prefetch_l1(r1.add(pf_off));
            prefetch_l1(r2.add(pf_off));
            prefetch_l1(r3.add(pf_off));
        }
        let d_x_v = vdupq_n_f32(*act.scales.get_unchecked(b));
        let xp = act.quants.as_ptr().add(b * QK_Q4_0);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let off = b * BYTES_Q4_0;

        let p0 = r0.add(off);
        let p1 = r1.add(off);
        let p2 = r2.add(off);
        let p3 = r3.add(off);

        let mut dw_v = vdupq_n_f32(f16_to_f32(u16::from_le_bytes([*p0, *p0.add(1)])));
        dw_v = vsetq_lane_f32::<1>(f16_to_f32(u16::from_le_bytes([*p1, *p1.add(1)])), dw_v);
        dw_v = vsetq_lane_f32::<2>(f16_to_f32(u16::from_le_bytes([*p2, *p2.add(1)])), dw_v);
        dw_v = vsetq_lane_f32::<3>(f16_to_f32(u16::from_le_bytes([*p3, *p3.add(1)])), dw_v);

        let raw0 = vld1q_u8(p0.add(2));
        let raw1 = vld1q_u8(p1.add(2));
        let raw2 = vld1q_u8(p2.add(2));
        let raw3 = vld1q_u8(p3.add(2));

        let acc0 = neon_sdot_s32(
            neon_sdot_s32(
                zero,
                vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw0, mask)), eight),
                x0,
            ),
            vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0)), eight),
            x1,
        );
        let acc1 = neon_sdot_s32(
            neon_sdot_s32(
                zero,
                vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw1, mask)), eight),
                x0,
            ),
            vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1)), eight),
            x1,
        );
        let acc2 = neon_sdot_s32(
            neon_sdot_s32(
                zero,
                vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw2, mask)), eight),
                x0,
            ),
            vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw2)), eight),
            x1,
        );
        let acc3 = neon_sdot_s32(
            neon_sdot_s32(
                zero,
                vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw3, mask)), eight),
                x0,
            ),
            vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw3)), eight),
            x1,
        );

        let dots = vcvtq_f32_s32(neon_hsum_4x_s32(acc0, acc1, acc2, acc3));
        totals_v = vaddq_f32(totals_v, vmulq_f32(vmulq_f32(dw_v, d_x_v), dots));
    }
    let mut totals = [0.0f32; 4];
    vst1q_f32(totals.as_mut_ptr(), totals_v);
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
    let r0 = w_4rows.as_ptr();
    let r1 = r0.add(row_bytes);
    let r2 = r0.add(2 * row_bytes);
    let r3 = r0.add(3 * row_bytes);
    let mut totals_v = vdupq_n_f32(0.0);
    let mask = vdupq_n_u8(0x0f);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            let pf_off = (b + 2) * BYTES_Q4_K;
            for rp in [r0, r1, r2, r3] {
                let p = rp.add(pf_off);
                prefetch_l1(p);
                prefetch_l1(p.add(64));
                prefetch_l1(p.add(128));
            }
        }
        let blk_off = b * BYTES_Q4_K;
        let p0 = r0.add(blk_off);
        let p1 = r1.add(blk_off);
        let p2 = r2.add(blk_off);
        let p3 = r3.add(blk_off);

        let mut ds_v = vdupq_n_f32(f16_to_f32(u16::from_le_bytes([*p0, *p0.add(1)])));
        ds_v = vsetq_lane_f32::<1>(f16_to_f32(u16::from_le_bytes([*p1, *p1.add(1)])), ds_v);
        ds_v = vsetq_lane_f32::<2>(f16_to_f32(u16::from_le_bytes([*p2, *p2.add(1)])), ds_v);
        ds_v = vsetq_lane_f32::<3>(f16_to_f32(u16::from_le_bytes([*p3, *p3.add(1)])), ds_v);

        let mut dmins_v = vdupq_n_f32(f16_to_f32(u16::from_le_bytes([*p0.add(2), *p0.add(3)])));
        dmins_v = vsetq_lane_f32::<1>(
            f16_to_f32(u16::from_le_bytes([*p1.add(2), *p1.add(3)])),
            dmins_v,
        );
        dmins_v = vsetq_lane_f32::<2>(
            f16_to_f32(u16::from_le_bytes([*p2.add(2), *p2.add(3)])),
            dmins_v,
        );
        dmins_v = vsetq_lane_f32::<3>(
            f16_to_f32(u16::from_le_bytes([*p3.add(2), *p3.add(3)])),
            dmins_v,
        );

        let (sc0, mn0) = unpack_k4_scales_mins(core::slice::from_raw_parts(p0.add(4), 12));
        let (sc1, mn1) = unpack_k4_scales_mins(core::slice::from_raw_parts(p1.add(4), 12));
        let (sc2, mn2) = unpack_k4_scales_mins(core::slice::from_raw_parts(p2.add(4), 12));
        let (sc3, mn3) = unpack_k4_scales_mins(core::slice::from_raw_parts(p3.add(4), 12));
        let (sc_03, sc_47) = transpose_4x8_u8_neon(sc0, sc1, sc2, sc3);
        let (mn_03, mn_47) = transpose_4x8_u8_neon(mn0, mn1, mn2, mn3);
        let sc_cols = [
            col4_u8_to_f32_neon::<0>(sc_03),
            col4_u8_to_f32_neon::<1>(sc_03),
            col4_u8_to_f32_neon::<2>(sc_03),
            col4_u8_to_f32_neon::<3>(sc_03),
            col4_u8_to_f32_neon::<0>(sc_47),
            col4_u8_to_f32_neon::<1>(sc_47),
            col4_u8_to_f32_neon::<2>(sc_47),
            col4_u8_to_f32_neon::<3>(sc_47),
        ];
        let mn_cols = [
            col4_u8_to_f32_neon::<0>(mn_03),
            col4_u8_to_f32_neon::<1>(mn_03),
            col4_u8_to_f32_neon::<2>(mn_03),
            col4_u8_to_f32_neon::<3>(mn_03),
            col4_u8_to_f32_neon::<0>(mn_47),
            col4_u8_to_f32_neon::<1>(mn_47),
            col4_u8_to_f32_neon::<2>(mn_47),
            col4_u8_to_f32_neon::<3>(mn_47),
        ];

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
            let sc_x0 = vdupq_n_f32(*act.scales.get_unchecked(ab0));
            let sc_x1 = vdupq_n_f32(*act.scales.get_unchecked(ab1));
            let bs0 = vdupq_n_f32(*act.bsums.get_unchecked(ab0) as f32);
            let bs1 = vdupq_n_f32(*act.bsums.get_unchecked(ab1) as f32);

            let q_off = 16 + chunk * 32;
            let raw0_a = vld1q_u8(p0.add(q_off));
            let raw0_b = vld1q_u8(p0.add(q_off + 16));
            let raw1_a = vld1q_u8(p1.add(q_off));
            let raw1_b = vld1q_u8(p1.add(q_off + 16));
            let raw2_a = vld1q_u8(p2.add(q_off));
            let raw2_b = vld1q_u8(p2.add(q_off + 16));
            let raw3_a = vld1q_u8(p3.add(q_off));
            let raw3_b = vld1q_u8(p3.add(q_off + 16));

            let acc0_0 = neon_sdot_s32(
                neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw0_a, mask)), x0_lo),
                vreinterpretq_s8_u8(vandq_u8(raw0_b, mask)),
                x0_hi,
            );
            let acc1_0 = neon_sdot_s32(
                neon_sdot_s32(zero, vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0_a)), x1_lo),
                vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0_b)),
                x1_hi,
            );
            let acc0_1 = neon_sdot_s32(
                neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw1_a, mask)), x0_lo),
                vreinterpretq_s8_u8(vandq_u8(raw1_b, mask)),
                x0_hi,
            );
            let acc1_1 = neon_sdot_s32(
                neon_sdot_s32(zero, vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1_a)), x1_lo),
                vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1_b)),
                x1_hi,
            );
            let acc0_2 = neon_sdot_s32(
                neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw2_a, mask)), x0_lo),
                vreinterpretq_s8_u8(vandq_u8(raw2_b, mask)),
                x0_hi,
            );
            let acc1_2 = neon_sdot_s32(
                neon_sdot_s32(zero, vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw2_a)), x1_lo),
                vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw2_b)),
                x1_hi,
            );
            let acc0_3 = neon_sdot_s32(
                neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw3_a, mask)), x0_lo),
                vreinterpretq_s8_u8(vandq_u8(raw3_b, mask)),
                x0_hi,
            );
            let acc1_3 = neon_sdot_s32(
                neon_sdot_s32(zero, vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw3_a)), x1_lo),
                vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw3_b)),
                x1_hi,
            );

            let dots0 = vcvtq_f32_s32(neon_hsum_4x_s32(acc0_0, acc0_1, acc0_2, acc0_3));
            let dots1 = vcvtq_f32_s32(neon_hsum_4x_s32(acc1_0, acc1_1, acc1_2, acc1_3));

            let dsc1 = vmulq_f32(ds_v, sc_cols[is]);
            let dmm1 = vmulq_f32(dmins_v, mn_cols[is]);
            let dsc2 = vmulq_f32(ds_v, sc_cols[is + 1]);
            let dmm2 = vmulq_f32(dmins_v, mn_cols[is + 1]);

            let diff0 = vsubq_f32(vmulq_f32(dsc1, dots0), vmulq_f32(dmm1, bs0));
            totals_v = vfmaq_f32(totals_v, sc_x0, diff0);
            let diff1 = vsubq_f32(vmulq_f32(dsc2, dots1), vmulq_f32(dmm2, bs1));
            totals_v = vfmaq_f32(totals_v, sc_x1, diff1);
        }
    }
    let mut totals = [0.0f32; 4];
    vst1q_f32(totals.as_mut_ptr(), totals_v);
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

                totals[r] = sc_x0.mul_add(
                    ds[r] * f32::from(sc1) * (dot0 as f32) - dmins[r] * f32::from(m1) * bs0,
                    totals[r],
                );
                totals[r] = sc_x1.mul_add(
                    ds[r] * f32::from(sc2) * (dot1 as f32) - dmins[r] * f32::from(m2) * bs1,
                    totals[r],
                );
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
    let r0 = w_4rows.as_ptr();
    let r1 = r0.add(row_bytes);
    let r2 = r0.add(2 * row_bytes);
    let r3 = r0.add(3 * row_bytes);
    let mut totals_v = vdupq_n_f32(0.0);
    let mask0f = vdupq_n_u8(0x0f);
    let bit16 = vdupq_n_u8(16);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            let pf_off = (b + 2) * BYTES_Q5_K;
            for rp in [r0, r1, r2, r3] {
                let p = rp.add(pf_off);
                prefetch_l1(p);
                prefetch_l1(p.add(64));
                prefetch_l1(p.add(128));
            }
        }
        let blk_off = b * BYTES_Q5_K;
        let p0 = r0.add(blk_off);
        let p1 = r1.add(blk_off);
        let p2 = r2.add(blk_off);
        let p3 = r3.add(blk_off);

        let mut ds_v = vdupq_n_f32(f16_to_f32(u16::from_le_bytes([*p0, *p0.add(1)])));
        ds_v = vsetq_lane_f32::<1>(f16_to_f32(u16::from_le_bytes([*p1, *p1.add(1)])), ds_v);
        ds_v = vsetq_lane_f32::<2>(f16_to_f32(u16::from_le_bytes([*p2, *p2.add(1)])), ds_v);
        ds_v = vsetq_lane_f32::<3>(f16_to_f32(u16::from_le_bytes([*p3, *p3.add(1)])), ds_v);

        let mut dmins_v = vdupq_n_f32(f16_to_f32(u16::from_le_bytes([*p0.add(2), *p0.add(3)])));
        dmins_v = vsetq_lane_f32::<1>(
            f16_to_f32(u16::from_le_bytes([*p1.add(2), *p1.add(3)])),
            dmins_v,
        );
        dmins_v = vsetq_lane_f32::<2>(
            f16_to_f32(u16::from_le_bytes([*p2.add(2), *p2.add(3)])),
            dmins_v,
        );
        dmins_v = vsetq_lane_f32::<3>(
            f16_to_f32(u16::from_le_bytes([*p3.add(2), *p3.add(3)])),
            dmins_v,
        );

        let (sc0, mn0) = unpack_k4_scales_mins(core::slice::from_raw_parts(p0.add(4), 12));
        let (sc1, mn1) = unpack_k4_scales_mins(core::slice::from_raw_parts(p1.add(4), 12));
        let (sc2, mn2) = unpack_k4_scales_mins(core::slice::from_raw_parts(p2.add(4), 12));
        let (sc3, mn3) = unpack_k4_scales_mins(core::slice::from_raw_parts(p3.add(4), 12));
        let (sc_03, sc_47) = transpose_4x8_u8_neon(sc0, sc1, sc2, sc3);
        let (mn_03, mn_47) = transpose_4x8_u8_neon(mn0, mn1, mn2, mn3);
        let sc_cols = [
            col4_u8_to_f32_neon::<0>(sc_03),
            col4_u8_to_f32_neon::<1>(sc_03),
            col4_u8_to_f32_neon::<2>(sc_03),
            col4_u8_to_f32_neon::<3>(sc_03),
            col4_u8_to_f32_neon::<0>(sc_47),
            col4_u8_to_f32_neon::<1>(sc_47),
            col4_u8_to_f32_neon::<2>(sc_47),
            col4_u8_to_f32_neon::<3>(sc_47),
        ];
        let mn_cols = [
            col4_u8_to_f32_neon::<0>(mn_03),
            col4_u8_to_f32_neon::<1>(mn_03),
            col4_u8_to_f32_neon::<2>(mn_03),
            col4_u8_to_f32_neon::<3>(mn_03),
            col4_u8_to_f32_neon::<0>(mn_47),
            col4_u8_to_f32_neon::<1>(mn_47),
            col4_u8_to_f32_neon::<2>(mn_47),
            col4_u8_to_f32_neon::<3>(mn_47),
        ];

        let qh0_0 = vld1q_u8(p0.add(16));
        let qh1_0 = vld1q_u8(p0.add(32));
        let qh0_1 = vld1q_u8(p1.add(16));
        let qh1_1 = vld1q_u8(p1.add(32));
        let qh0_2 = vld1q_u8(p2.add(16));
        let qh1_2 = vld1q_u8(p2.add(32));
        let qh0_3 = vld1q_u8(p3.add(16));
        let qh1_3 = vld1q_u8(p3.add(32));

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
            let sc_x0 = vdupq_n_f32(*act.scales.get_unchecked(ab0));
            let sc_x1 = vdupq_n_f32(*act.scales.get_unchecked(ab1));
            let bs0 = vdupq_n_f32(*act.bsums.get_unchecked(ab0) as f32);
            let bs1 = vdupq_n_f32(*act.bsums.get_unchecked(ab1) as f32);

            let q_off = 48 + chunk * 32;
            let raw0_a = vld1q_u8(p0.add(q_off));
            let raw0_b = vld1q_u8(p0.add(q_off + 16));
            let raw1_a = vld1q_u8(p1.add(q_off));
            let raw1_b = vld1q_u8(p1.add(q_off + 16));
            let raw2_a = vld1q_u8(p2.add(q_off));
            let raw2_b = vld1q_u8(p2.add(q_off + 16));
            let raw3_a = vld1q_u8(p3.add(q_off));
            let raw3_b = vld1q_u8(p3.add(q_off + 16));

            let acc0_0 = neon_sdot_s32(
                neon_sdot_s32(
                    zero,
                    vreinterpretq_s8_u8(vorrq_u8(
                        vandq_u8(raw0_a, mask0f),
                        vandq_u8(vtstq_u8(qh0_0, u1), bit16),
                    )),
                    x0_lo,
                ),
                vreinterpretq_s8_u8(vorrq_u8(
                    vandq_u8(raw0_b, mask0f),
                    vandq_u8(vtstq_u8(qh1_0, u1), bit16),
                )),
                x0_hi,
            );
            let acc1_0 = neon_sdot_s32(
                neon_sdot_s32(
                    zero,
                    vreinterpretq_s8_u8(vorrq_u8(
                        vshrq_n_u8::<4>(raw0_a),
                        vandq_u8(vtstq_u8(qh0_0, u2), bit16),
                    )),
                    x1_lo,
                ),
                vreinterpretq_s8_u8(vorrq_u8(
                    vshrq_n_u8::<4>(raw0_b),
                    vandq_u8(vtstq_u8(qh1_0, u2), bit16),
                )),
                x1_hi,
            );
            let acc0_1 = neon_sdot_s32(
                neon_sdot_s32(
                    zero,
                    vreinterpretq_s8_u8(vorrq_u8(
                        vandq_u8(raw1_a, mask0f),
                        vandq_u8(vtstq_u8(qh0_1, u1), bit16),
                    )),
                    x0_lo,
                ),
                vreinterpretq_s8_u8(vorrq_u8(
                    vandq_u8(raw1_b, mask0f),
                    vandq_u8(vtstq_u8(qh1_1, u1), bit16),
                )),
                x0_hi,
            );
            let acc1_1 = neon_sdot_s32(
                neon_sdot_s32(
                    zero,
                    vreinterpretq_s8_u8(vorrq_u8(
                        vshrq_n_u8::<4>(raw1_a),
                        vandq_u8(vtstq_u8(qh0_1, u2), bit16),
                    )),
                    x1_lo,
                ),
                vreinterpretq_s8_u8(vorrq_u8(
                    vshrq_n_u8::<4>(raw1_b),
                    vandq_u8(vtstq_u8(qh1_1, u2), bit16),
                )),
                x1_hi,
            );
            let acc0_2 = neon_sdot_s32(
                neon_sdot_s32(
                    zero,
                    vreinterpretq_s8_u8(vorrq_u8(
                        vandq_u8(raw2_a, mask0f),
                        vandq_u8(vtstq_u8(qh0_2, u1), bit16),
                    )),
                    x0_lo,
                ),
                vreinterpretq_s8_u8(vorrq_u8(
                    vandq_u8(raw2_b, mask0f),
                    vandq_u8(vtstq_u8(qh1_2, u1), bit16),
                )),
                x0_hi,
            );
            let acc1_2 = neon_sdot_s32(
                neon_sdot_s32(
                    zero,
                    vreinterpretq_s8_u8(vorrq_u8(
                        vshrq_n_u8::<4>(raw2_a),
                        vandq_u8(vtstq_u8(qh0_2, u2), bit16),
                    )),
                    x1_lo,
                ),
                vreinterpretq_s8_u8(vorrq_u8(
                    vshrq_n_u8::<4>(raw2_b),
                    vandq_u8(vtstq_u8(qh1_2, u2), bit16),
                )),
                x1_hi,
            );
            let acc0_3 = neon_sdot_s32(
                neon_sdot_s32(
                    zero,
                    vreinterpretq_s8_u8(vorrq_u8(
                        vandq_u8(raw3_a, mask0f),
                        vandq_u8(vtstq_u8(qh0_3, u1), bit16),
                    )),
                    x0_lo,
                ),
                vreinterpretq_s8_u8(vorrq_u8(
                    vandq_u8(raw3_b, mask0f),
                    vandq_u8(vtstq_u8(qh1_3, u1), bit16),
                )),
                x0_hi,
            );
            let acc1_3 = neon_sdot_s32(
                neon_sdot_s32(
                    zero,
                    vreinterpretq_s8_u8(vorrq_u8(
                        vshrq_n_u8::<4>(raw3_a),
                        vandq_u8(vtstq_u8(qh0_3, u2), bit16),
                    )),
                    x1_lo,
                ),
                vreinterpretq_s8_u8(vorrq_u8(
                    vshrq_n_u8::<4>(raw3_b),
                    vandq_u8(vtstq_u8(qh1_3, u2), bit16),
                )),
                x1_hi,
            );

            let dots0 = vcvtq_f32_s32(neon_hsum_4x_s32(acc0_0, acc0_1, acc0_2, acc0_3));
            let dots1 = vcvtq_f32_s32(neon_hsum_4x_s32(acc1_0, acc1_1, acc1_2, acc1_3));

            let dsc1 = vmulq_f32(ds_v, sc_cols[is]);
            let dmm1 = vmulq_f32(dmins_v, mn_cols[is]);
            let dsc2 = vmulq_f32(ds_v, sc_cols[is + 1]);
            let dmm2 = vmulq_f32(dmins_v, mn_cols[is + 1]);

            let diff0 = vsubq_f32(vmulq_f32(dsc1, dots0), vmulq_f32(dmm1, bs0));
            totals_v = vfmaq_f32(totals_v, sc_x0, diff0);
            let diff1 = vsubq_f32(vmulq_f32(dsc2, dots1), vmulq_f32(dmm2, bs1));
            totals_v = vfmaq_f32(totals_v, sc_x1, diff1);
        }
    }
    let mut totals = [0.0f32; 4];
    vst1q_f32(totals.as_mut_ptr(), totals_v);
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

                totals[r] = sc_x0.mul_add(
                    ds[r] * f32::from(sc1) * (dot0 as f32) - dmins[r] * f32::from(m1) * bs0,
                    totals[r],
                );
                totals[r] = sc_x1.mul_add(
                    ds[r] * f32::from(sc2) * (dot1 as f32) - dmins[r] * f32::from(m2) * bs1,
                    totals[r],
                );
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
    let r0 = w_4rows.as_ptr();
    let r1 = r0.add(row_bytes);
    let r2 = r0.add(2 * row_bytes);
    let r3 = r0.add(3 * row_bytes);
    let mut totals_v = vdupq_n_f32(0.0);
    let mask0f = vdupq_n_u8(0x0f);
    let mask03 = vdupq_n_u8(0x03);
    let c32 = vdupq_n_s8(32);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            let pf_off = (b + 2) * BYTES_Q6_K;
            for rp in [r0, r1, r2, r3] {
                let p = rp.add(pf_off);
                prefetch_l1(p);
                prefetch_l1(p.add(64));
                prefetch_l1(p.add(128));
            }
        }
        let blk_off = b * BYTES_Q6_K;
        let p0 = r0.add(blk_off);
        let p1 = r1.add(blk_off);
        let p2 = r2.add(blk_off);
        let p3 = r3.add(blk_off);

        let mut ds_v = vdupq_n_f32(f16_to_f32(u16::from_le_bytes([*p0.add(208), *p0.add(209)])));
        ds_v = vsetq_lane_f32::<1>(
            f16_to_f32(u16::from_le_bytes([*p1.add(208), *p1.add(209)])),
            ds_v,
        );
        ds_v = vsetq_lane_f32::<2>(
            f16_to_f32(u16::from_le_bytes([*p2.add(208), *p2.add(209)])),
            ds_v,
        );
        ds_v = vsetq_lane_f32::<3>(
            f16_to_f32(u16::from_le_bytes([*p3.add(208), *p3.add(209)])),
            ds_v,
        );

        for half in 0..2 {
            let base_ab = b * 8 + half * 4;
            let x_half = act.quants.as_ptr().add(base_ab * 32);
            let ql_off = half * 64;
            let qh_off = 128 + half * 32;
            let sc_off = 192 + half * 8;

            // Load and transpose all 4 rows' 8 signed i8 scales once per half (zero stack spill!).
            let sc_r0 = *(p0.add(sc_off) as *const [u8; 8]);
            let sc_r1 = *(p1.add(sc_off) as *const [u8; 8]);
            let sc_r2 = *(p2.add(sc_off) as *const [u8; 8]);
            let sc_r3 = *(p3.add(sc_off) as *const [u8; 8]);
            let (sc_03, sc_47) = transpose_4x8_u8_neon(sc_r0, sc_r1, sc_r2, sc_r3);
            let sc_cols = [
                col4_s8_to_s32_neon::<0>(sc_03),
                col4_s8_to_s32_neon::<1>(sc_03),
                col4_s8_to_s32_neon::<2>(sc_03),
                col4_s8_to_s32_neon::<3>(sc_03),
                col4_s8_to_s32_neon::<0>(sc_47),
                col4_s8_to_s32_neon::<1>(sc_47),
                col4_s8_to_s32_neon::<2>(sc_47),
                col4_s8_to_s32_neon::<3>(sc_47),
            ];

            let mut g0 = zero;
            let mut g1 = zero;
            let mut g2 = zero;
            let mut g3 = zero;

            let ps = [p0, p1, p2, p3];
            for is in 0..2 {
                let l_off = is * 16;
                let x0 = vld1q_s8(x_half.add(l_off));
                let x1 = vld1q_s8(x_half.add(32 + l_off));
                let x2 = vld1q_s8(x_half.add(64 + l_off));
                let x3 = vld1q_s8(x_half.add(96 + l_off));

                let mut d0 = [zero; 4];
                let mut d1 = [zero; 4];
                let mut d2 = [zero; 4];
                let mut d3 = [zero; 4];

                for r in 0..4 {
                    let ql_ptr = ps[r].add(ql_off + l_off);
                    let qh_v = vld1q_u8(ps[r].add(qh_off + l_off));
                    let ql0 = vld1q_u8(ql_ptr);
                    let ql32 = vld1q_u8(ql_ptr.add(32));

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

                    d0[r] = neon_sdot_s32(zero, q1, x0);
                    d1[r] = neon_sdot_s32(zero, q2, x1);
                    d2[r] = neon_sdot_s32(zero, q3, x2);
                    d3[r] = neon_sdot_s32(zero, q4, x3);
                }

                g0 = vmlaq_s32(
                    g0,
                    sc_cols[is],
                    neon_hsum_4x_s32(d0[0], d0[1], d0[2], d0[3]),
                );
                g1 = vmlaq_s32(
                    g1,
                    sc_cols[is + 2],
                    neon_hsum_4x_s32(d1[0], d1[1], d1[2], d1[3]),
                );
                g2 = vmlaq_s32(
                    g2,
                    sc_cols[is + 4],
                    neon_hsum_4x_s32(d2[0], d2[1], d2[2], d2[3]),
                );
                g3 = vmlaq_s32(
                    g3,
                    sc_cols[is + 6],
                    neon_hsum_4x_s32(d3[0], d3[1], d3[2], d3[3]),
                );
            }
            let act_sc = act.scales.get_unchecked(base_ab..base_ab + 4);
            totals_v = vfmaq_f32(
                totals_v,
                vmulq_f32(ds_v, vdupq_n_f32(act_sc[0])),
                vcvtq_f32_s32(g0),
            );
            totals_v = vfmaq_f32(
                totals_v,
                vmulq_f32(ds_v, vdupq_n_f32(act_sc[1])),
                vcvtq_f32_s32(g1),
            );
            totals_v = vfmaq_f32(
                totals_v,
                vmulq_f32(ds_v, vdupq_n_f32(act_sc[2])),
                vcvtq_f32_s32(g2),
            );
            totals_v = vfmaq_f32(
                totals_v,
                vmulq_f32(ds_v, vdupq_n_f32(act_sc[3])),
                vcvtq_f32_s32(g3),
            );
        }
    }
    let mut totals = [0.0f32; 4];
    vst1q_f32(totals.as_mut_ptr(), totals_v);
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
                    totals[r] = (d * act_sc[g]).mul_add(gs as f32, totals[r]);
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
    let r0 = w_4rows.as_ptr();
    let r1 = r0.add(row_bytes);
    let r2 = r0.add(2 * row_bytes);
    let r3 = r0.add(3 * row_bytes);
    let mut totals_v = vdupq_n_f32(0.0);
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        if b + 4 < n_blocks {
            let pf_off = (b + 4) * BYTES_IQ4_NL;
            prefetch_l1(r0.add(pf_off));
            prefetch_l1(r1.add(pf_off));
            prefetch_l1(r2.add(pf_off));
            prefetch_l1(r3.add(pf_off));
        }
        let d_x_v = vdupq_n_f32(*act.scales.get_unchecked(b));
        let xp = act.quants.as_ptr().add(b * QK_IQ4_NL);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let off = b * BYTES_IQ4_NL;

        let p0 = r0.add(off);
        let p1 = r1.add(off);
        let p2 = r2.add(off);
        let p3 = r3.add(off);

        let mut dw_v = vdupq_n_f32(f16_to_f32(u16::from_le_bytes([*p0, *p0.add(1)])));
        dw_v = vsetq_lane_f32::<1>(f16_to_f32(u16::from_le_bytes([*p1, *p1.add(1)])), dw_v);
        dw_v = vsetq_lane_f32::<2>(f16_to_f32(u16::from_le_bytes([*p2, *p2.add(1)])), dw_v);
        dw_v = vsetq_lane_f32::<3>(f16_to_f32(u16::from_le_bytes([*p3, *p3.add(1)])), dw_v);

        let raw0 = vld1q_u8(p0.add(2));
        let raw1 = vld1q_u8(p1.add(2));
        let raw2 = vld1q_u8(p2.add(2));
        let raw3 = vld1q_u8(p3.add(2));

        let acc0 = neon_sdot_s32(
            neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(raw0, mask)), x0),
            vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw0)),
            x1,
        );
        let acc1 = neon_sdot_s32(
            neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(raw1, mask)), x0),
            vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw1)),
            x1,
        );
        let acc2 = neon_sdot_s32(
            neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(raw2, mask)), x0),
            vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw2)),
            x1,
        );
        let acc3 = neon_sdot_s32(
            neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(raw3, mask)), x0),
            vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw3)),
            x1,
        );

        let dots = vcvtq_f32_s32(neon_hsum_4x_s32(acc0, acc1, acc2, acc3));
        totals_v = vaddq_f32(totals_v, vmulq_f32(vmulq_f32(dw_v, d_x_v), dots));
    }
    let mut totals = [0.0f32; 4];
    vst1q_f32(totals.as_mut_ptr(), totals_v);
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
    let r0 = w_4rows.as_ptr();
    let r1 = r0.add(row_bytes);
    let r2 = r0.add(2 * row_bytes);
    let r3 = r0.add(3 * row_bytes);
    let mut totals_v = vdupq_n_f32(0.0);
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);
    let m0f_u32 = vdupq_n_u32(0x0f);
    let m03_u32 = vdupq_n_u32(0x03);
    let c32_s32 = vdupq_n_s32(32);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            let pf_off = (b + 2) * BYTES_IQ4_XS;
            for rp in [r0, r1, r2, r3] {
                let p = rp.add(pf_off);
                prefetch_l1(p);
                prefetch_l1(p.add(64));
            }
        }
        let blk_off = b * BYTES_IQ4_XS;
        let p0 = r0.add(blk_off);
        let p1 = r1.add(blk_off);
        let p2 = r2.add(blk_off);
        let p3 = r3.add(blk_off);

        let mut ds_v = vdupq_n_f32(f16_to_f32(u16::from_le_bytes([*p0, *p0.add(1)])));
        ds_v = vsetq_lane_f32::<1>(f16_to_f32(u16::from_le_bytes([*p1, *p1.add(1)])), ds_v);
        ds_v = vsetq_lane_f32::<2>(f16_to_f32(u16::from_le_bytes([*p2, *p2.add(1)])), ds_v);
        ds_v = vsetq_lane_f32::<3>(f16_to_f32(u16::from_le_bytes([*p3, *p3.add(1)])), ds_v);

        let mut shs_v = vdupq_n_u32(u32::from(u16::from_le_bytes([*p0.add(2), *p0.add(3)])));
        shs_v = vsetq_lane_u32::<1>(
            u32::from(u16::from_le_bytes([*p1.add(2), *p1.add(3)])),
            shs_v,
        );
        shs_v = vsetq_lane_u32::<2>(
            u32::from(u16::from_le_bytes([*p2.add(2), *p2.add(3)])),
            shs_v,
        );
        shs_v = vsetq_lane_u32::<3>(
            u32::from(u16::from_le_bytes([*p3.add(2), *p3.add(3)])),
            shs_v,
        );

        let mut sls_v = vdupq_n_u32(u32::from_le_bytes([
            *p0.add(4),
            *p0.add(5),
            *p0.add(6),
            *p0.add(7),
        ]));
        sls_v = vsetq_lane_u32::<1>(
            u32::from_le_bytes([*p1.add(4), *p1.add(5), *p1.add(6), *p1.add(7)]),
            sls_v,
        );
        sls_v = vsetq_lane_u32::<2>(
            u32::from_le_bytes([*p2.add(4), *p2.add(5), *p2.add(6), *p2.add(7)]),
            sls_v,
        );
        sls_v = vsetq_lane_u32::<3>(
            u32::from_le_bytes([*p3.add(4), *p3.add(5), *p3.add(6), *p3.add(7)]),
            sls_v,
        );

        for ib in 0..8 {
            let ab = b * 8 + ib;
            let d_x_v = vdupq_n_f32(*act.scales.get_unchecked(ab));
            let xp = act.quants.as_ptr().add(ab * 32);
            let x0 = vld1q_s8(xp);
            let x1 = vld1q_s8(xp.add(16));
            let qs_off = 8 + ib * 16;

            // Compute all 4 rows' `dl_v` strictly in NEON registers (zero `dl[4]` stack bounce!).
            let ls_v = vorrq_u32(
                vandq_u32(sls_v, m0f_u32),
                vshlq_n_u32::<4>(vandq_u32(shs_v, m03_u32)),
            );
            let dl_v = vmulq_f32(
                ds_v,
                vcvtq_f32_s32(vsubq_s32(vreinterpretq_s32_u32(ls_v), c32_s32)),
            );
            sls_v = vshrq_n_u32::<4>(sls_v);
            shs_v = vshrq_n_u32::<2>(shs_v);

            let raw0 = vld1q_u8(p0.add(qs_off));
            let raw1 = vld1q_u8(p1.add(qs_off));
            let raw2 = vld1q_u8(p2.add(qs_off));
            let raw3 = vld1q_u8(p3.add(qs_off));

            let acc0 = neon_sdot_s32(
                neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(raw0, mask)), x0),
                vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw0)),
                x1,
            );
            let acc1 = neon_sdot_s32(
                neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(raw1, mask)), x0),
                vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw1)),
                x1,
            );
            let acc2 = neon_sdot_s32(
                neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(raw2, mask)), x0),
                vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw2)),
                x1,
            );
            let acc3 = neon_sdot_s32(
                neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(raw3, mask)), x0),
                vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw3)),
                x1,
            );

            let dots = vcvtq_f32_s32(neon_hsum_4x_s32(acc0, acc1, acc2, acc3));
            totals_v = vfmaq_f32(totals_v, vmulq_f32(dl_v, d_x_v), dots);
        }
    }
    let mut totals = [0.0f32; 4];
    vst1q_f32(totals.as_mut_ptr(), totals_v);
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
                totals[r] = (dl * d_x).mul_add(isum as f32, totals[r]);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_4rows_iq3_s_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let r0 = w_4rows.as_ptr();
    let r1 = r0.add(row_bytes);
    let r2 = r0.add(2 * row_bytes);
    let r3 = r0.add(3 * row_bytes);
    let mut totals_v = vdupq_n_f32(0.0);
    let bit_mask = vld1q_u8(IQ3S_SIGN_BIT_MASK.as_ptr());
    let m0f_u32 = vdupq_n_u32(0x0f);
    let one_u32 = vdupq_n_u32(1);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            let pf_off = (b + 2) * BYTES_IQ3_S;
            for rp in [r0, r1, r2, r3] {
                let p = rp.add(pf_off);
                prefetch_l1(p);
                prefetch_l1(p.add(64));
            }
        }
        let blk_off = b * BYTES_IQ3_S;
        let p0 = r0.add(blk_off);
        let p1 = r1.add(blk_off);
        let p2 = r2.add(blk_off);
        let p3 = r3.add(blk_off);

        let mut ds_v = vdupq_n_f32(f16_to_f32(u16::from_le_bytes([*p0, *p0.add(1)])));
        ds_v = vsetq_lane_f32::<1>(f16_to_f32(u16::from_le_bytes([*p1, *p1.add(1)])), ds_v);
        ds_v = vsetq_lane_f32::<2>(f16_to_f32(u16::from_le_bytes([*p2, *p2.add(1)])), ds_v);
        ds_v = vsetq_lane_f32::<3>(f16_to_f32(u16::from_le_bytes([*p3, *p3.add(1)])), ds_v);

        let mut scs_v = vdupq_n_u32(u32::from_le_bytes([
            *p0.add(106),
            *p0.add(107),
            *p0.add(108),
            *p0.add(109),
        ]));
        scs_v = vsetq_lane_u32::<1>(
            u32::from_le_bytes([*p1.add(106), *p1.add(107), *p1.add(108), *p1.add(109)]),
            scs_v,
        );
        scs_v = vsetq_lane_u32::<2>(
            u32::from_le_bytes([*p2.add(106), *p2.add(107), *p2.add(108), *p2.add(109)]),
            scs_v,
        );
        scs_v = vsetq_lane_u32::<3>(
            u32::from_le_bytes([*p3.add(106), *p3.add(107), *p3.add(108), *p3.add(109)]),
            scs_v,
        );

        for ib32 in 0..8 {
            let ab = b * 8 + ib32;
            let d_x_v = vdupq_n_f32(*act.scales.get_unchecked(ab));
            let xp = act.quants.as_ptr().add(ab * 32);
            let x0 = vld1q_s8(xp);
            let x1 = vld1q_s8(xp.add(16));

            let nib_v = vandq_u32(scs_v, m0f_u32);
            let db_v = vmulq_f32(
                ds_v,
                vcvtq_f32_u32(vaddq_u32(one_u32, vshlq_n_u32::<1>(nib_v))),
            );
            scs_v = vshrq_n_u32::<4>(scs_v);

            let (w0_lo, w0_hi) = unpack_iq3_s_sub32_neon(p0, ib32, bit_mask);
            let (w1_lo, w1_hi) = unpack_iq3_s_sub32_neon(p1, ib32, bit_mask);
            let (w2_lo, w2_hi) = unpack_iq3_s_sub32_neon(p2, ib32, bit_mask);
            let (w3_lo, w3_hi) = unpack_iq3_s_sub32_neon(p3, ib32, bit_mask);

            let acc0 = neon_sdot_s32(neon_sdot_s32(zero, w0_lo, x0), w0_hi, x1);
            let acc1 = neon_sdot_s32(neon_sdot_s32(zero, w1_lo, x0), w1_hi, x1);
            let acc2 = neon_sdot_s32(neon_sdot_s32(zero, w2_lo, x0), w2_hi, x1);
            let acc3 = neon_sdot_s32(neon_sdot_s32(zero, w3_lo, x0), w3_hi, x1);

            let dots = vcvtq_f32_s32(neon_hsum_4x_s32(acc0, acc1, acc2, acc3));
            totals_v = vfmaq_f32(totals_v, vmulq_f32(db_v, d_x_v), dots);
        }
    }
    let mut totals = [0.0f32; 4];
    vst1q_f32(totals.as_mut_ptr(), totals_v);
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_4rows_iq3_s_q8_0_neon(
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
    let bit_mask = vld1q_u8(IQ3S_SIGN_BIT_MASK.as_ptr());

    for b in 0..n_blocks {
        let blk_off = b * BYTES_IQ3_S;
        let mut ds = [0.0f32; 4];
        let mut scs = [0u32; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            scs[r] = u32::from_le_bytes([*rp.add(106), *rp.add(107), *rp.add(108), *rp.add(109)]);
        }
        for ib32 in 0..8 {
            let ab = b * 8 + ib32;
            let d_x = *act.scales.get_unchecked(ab);
            let xp = act.quants.as_ptr().add(ab * 32);
            let x0 = vld1q_s8(xp);
            let x1 = vld1q_s8(xp.add(16));
            let sc_shift = 4 * ib32;
            for r in 0..4 {
                let nib = ((scs[r] >> sc_shift) & 0x0f) as u8;
                let db = ds[r] * f32::from(1 + 2 * nib);
                let (w_lo, w_hi) = unpack_iq3_s_sub32_neon(rows[r].add(blk_off), ib32, bit_mask);
                let isum = neon_dot32_s8_vmull(w_lo, w_hi, x0, x1);
                totals[r] = (db * d_x).mul_add(isum as f32, totals[r]);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_4rows_q3_k_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let r0 = base;
    let r1 = base.add(row_bytes);
    let r2 = base.add(2 * row_bytes);
    let r3 = base.add(3 * row_bytes);
    let mut totals_v = vdupq_n_f32(0.0);
    let zero = vdupq_n_s32(0);
    let mask03 = vdupq_n_u8(0x03);
    let four_u8 = vdupq_n_u8(4);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q3_K;
        if b + 2 < n_blocks {
            let pf = (b + 2) * BYTES_Q3_K;
            prefetch_l1(r0.add(pf));
            prefetch_l1(r0.add(pf + 64));
            prefetch_l1(r1.add(pf));
            prefetch_l1(r1.add(pf + 64));
            prefetch_l1(r2.add(pf));
            prefetch_l1(r2.add(pf + 64));
            prefetch_l1(r3.add(pf));
            prefetch_l1(r3.add(pf + 64));
        }

        let rp0 = r0.add(blk_off);
        let rp1 = r1.add(blk_off);
        let rp2 = r2.add(blk_off);
        let rp3 = r3.add(blk_off);

        let d_v = vsetq_lane_f32::<3>(
            f16_to_f32(u16::from_le_bytes([*rp3.add(108), *rp3.add(109)])),
            vsetq_lane_f32::<2>(
                f16_to_f32(u16::from_le_bytes([*rp2.add(108), *rp2.add(109)])),
                vsetq_lane_f32::<1>(
                    f16_to_f32(u16::from_le_bytes([*rp1.add(108), *rp1.add(109)])),
                    vdupq_n_f32(f16_to_f32(u16::from_le_bytes([
                        *rp0.add(108),
                        *rp0.add(109),
                    ]))),
                ),
            ),
        );

        let sc0 = unpack_q3_k_scales(core::slice::from_raw_parts(rp0.add(96), 12));
        let sc1 = unpack_q3_k_scales(core::slice::from_raw_parts(rp1.add(96), 12));
        let sc2 = unpack_q3_k_scales(core::slice::from_raw_parts(rp2.add(96), 12));
        let sc3 = unpack_q3_k_scales(core::slice::from_raw_parts(rp3.add(96), 12));

        let hm0_lo = vld1q_u8(rp0);
        let hm0_hi = vld1q_u8(rp0.add(16));
        let hm1_lo = vld1q_u8(rp1);
        let hm1_hi = vld1q_u8(rp1.add(16));
        let hm2_lo = vld1q_u8(rp2);
        let hm2_hi = vld1q_u8(rp2.add(16));
        let hm3_lo = vld1q_u8(rp3);
        let hm3_hi = vld1q_u8(rp3.add(16));

        for half in 0..2 {
            let q_off = 32 + half * 32;
            let mut q0_lo = vld1q_u8(rp0.add(q_off));
            let mut q0_hi = vld1q_u8(rp0.add(q_off + 16));
            let mut q1_lo = vld1q_u8(rp1.add(q_off));
            let mut q1_hi = vld1q_u8(rp1.add(q_off + 16));
            let mut q2_lo = vld1q_u8(rp2.add(q_off));
            let mut q2_hi = vld1q_u8(rp2.add(q_off + 16));
            let mut q3_lo = vld1q_u8(rp3.add(q_off));
            let mut q3_hi = vld1q_u8(rp3.add(q_off + 16));

            for j in 0..4 {
                let ab = b * 8 + half * 4 + j;
                let xp = act.quants.as_ptr().add(ab * 32);
                let x0 = vld1q_s8(xp);
                let x1 = vld1q_s8(xp.add(16));
                let m_vec = vdupq_n_u8(1u8 << (half * 4 + j));

                let w0_lo = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q0_lo, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm0_lo, m_vec))),
                );
                let w0_hi = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q0_hi, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm0_hi, m_vec))),
                );
                let w1_lo = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q1_lo, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm1_lo, m_vec))),
                );
                let w1_hi = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q1_hi, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm1_hi, m_vec))),
                );
                let w2_lo = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q2_lo, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm2_lo, m_vec))),
                );
                let w2_hi = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q2_hi, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm2_hi, m_vec))),
                );
                let w3_lo = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q3_lo, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm3_lo, m_vec))),
                );
                let w3_hi = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q3_hi, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm3_hi, m_vec))),
                );

                let dots_lo = neon_hsum_4x_s32(
                    neon_sdot_s32(zero, w0_lo, x0),
                    neon_sdot_s32(zero, w1_lo, x0),
                    neon_sdot_s32(zero, w2_lo, x0),
                    neon_sdot_s32(zero, w3_lo, x0),
                );
                let dots_hi = neon_hsum_4x_s32(
                    neon_sdot_s32(zero, w0_hi, x1),
                    neon_sdot_s32(zero, w1_hi, x1),
                    neon_sdot_s32(zero, w2_hi, x1),
                    neon_sdot_s32(zero, w3_hi, x1),
                );

                let is0 = half * 8 + j * 2;
                let sc_lo_v = vsetq_lane_s32::<3>(
                    i32::from(sc3[is0]),
                    vsetq_lane_s32::<2>(
                        i32::from(sc2[is0]),
                        vsetq_lane_s32::<1>(i32::from(sc1[is0]), vdupq_n_s32(i32::from(sc0[is0]))),
                    ),
                );
                let sc_hi_v = vsetq_lane_s32::<3>(
                    i32::from(sc3[is0 + 1]),
                    vsetq_lane_s32::<2>(
                        i32::from(sc2[is0 + 1]),
                        vsetq_lane_s32::<1>(
                            i32::from(sc1[is0 + 1]),
                            vdupq_n_s32(i32::from(sc0[is0 + 1])),
                        ),
                    ),
                );
                let gsum = vmlaq_s32(vmulq_s32(dots_lo, sc_lo_v), dots_hi, sc_hi_v);
                let dx_v = vdupq_n_f32(*act.scales.get_unchecked(ab));
                totals_v = vfmaq_f32(totals_v, vmulq_f32(d_v, dx_v), vcvtq_f32_s32(gsum));

                q0_lo = vshrq_n_u8::<2>(q0_lo);
                q0_hi = vshrq_n_u8::<2>(q0_hi);
                q1_lo = vshrq_n_u8::<2>(q1_lo);
                q1_hi = vshrq_n_u8::<2>(q1_hi);
                q2_lo = vshrq_n_u8::<2>(q2_lo);
                q2_hi = vshrq_n_u8::<2>(q2_hi);
                q3_lo = vshrq_n_u8::<2>(q3_lo);
                q3_hi = vshrq_n_u8::<2>(q3_hi);
            }
        }
    }
    let mut totals = [0.0f32; 4];
    vst1q_f32(totals.as_mut_ptr(), totals_v);
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_4rows_q3_k_q8_0_neon(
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
    let mask03 = vdupq_n_u8(0x03);
    let four_u8 = vdupq_n_u8(4);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q3_K;
        let mut ds = [0.0f32; 4];
        let mut scs = [[0i8; 16]; 4];
        let mut hm_lo = [vdupq_n_u8(0); 4];
        let mut hm_hi = [vdupq_n_u8(0); 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp.add(108), *rp.add(109)]));
            scs[r] = unpack_q3_k_scales(core::slice::from_raw_parts(rp.add(96), 12));
            hm_lo[r] = vld1q_u8(rp);
            hm_hi[r] = vld1q_u8(rp.add(16));
        }

        for half in 0..2 {
            let q_off = blk_off + 32 + half * 32;
            let mut q_lo = [vdupq_n_u8(0); 4];
            let mut q_hi = [vdupq_n_u8(0); 4];
            for r in 0..4 {
                let qp = rows[r].add(q_off);
                q_lo[r] = vld1q_u8(qp);
                q_hi[r] = vld1q_u8(qp.add(16));
            }
            for j in 0..4 {
                let ab = b * 8 + half * 4 + j;
                let d_x = *act.scales.get_unchecked(ab);
                let xp = act.quants.as_ptr().add(ab * 32);
                let x0 = vld1q_s8(xp);
                let x1 = vld1q_s8(xp.add(16));
                let m_vec = vdupq_n_u8(1u8 << (half * 4 + j));
                let is0 = half * 8 + j * 2;
                for r in 0..4 {
                    let w_lo = vsubq_s8(
                        vreinterpretq_s8_u8(vandq_u8(q_lo[r], mask03)),
                        vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_lo[r], m_vec))),
                    );
                    let w_hi = vsubq_s8(
                        vreinterpretq_s8_u8(vandq_u8(q_hi[r], mask03)),
                        vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_hi[r], m_vec))),
                    );
                    let dot0 = neon_dot16_s8_vmull(w_lo, x0);
                    let dot1 = neon_dot16_s8_vmull(w_hi, x1);
                    let gsum = i32::from(scs[r][is0]) * dot0 + i32::from(scs[r][is0 + 1]) * dot1;
                    totals[r] = (ds[r] * d_x).mul_add(gsum as f32, totals[r]);
                    q_lo[r] = vshrq_n_u8::<2>(q_lo[r]);
                    q_hi[r] = vshrq_n_u8::<2>(q_hi[r]);
                }
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_4rows_q2_k_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let r0 = base;
    let r1 = base.add(row_bytes);
    let r2 = base.add(2 * row_bytes);
    let r3 = base.add(3 * row_bytes);
    let mut totals_v = vdupq_n_f32(0.0);
    let zero = vdupq_n_s32(0);
    let mask03 = vdupq_n_u8(0x03);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q2_K;
        if b + 2 < n_blocks {
            let pf = (b + 2) * BYTES_Q2_K;
            prefetch_l1(r0.add(pf));
            prefetch_l1(r0.add(pf + 64));
            prefetch_l1(r1.add(pf));
            prefetch_l1(r1.add(pf + 64));
            prefetch_l1(r2.add(pf));
            prefetch_l1(r2.add(pf + 64));
            prefetch_l1(r3.add(pf));
            prefetch_l1(r3.add(pf + 64));
        }

        let rp0 = r0.add(blk_off);
        let rp1 = r1.add(blk_off);
        let rp2 = r2.add(blk_off);
        let rp3 = r3.add(blk_off);

        let d_v = vsetq_lane_f32::<3>(
            f16_to_f32(u16::from_le_bytes([*rp3.add(80), *rp3.add(81)])),
            vsetq_lane_f32::<2>(
                f16_to_f32(u16::from_le_bytes([*rp2.add(80), *rp2.add(81)])),
                vsetq_lane_f32::<1>(
                    f16_to_f32(u16::from_le_bytes([*rp1.add(80), *rp1.add(81)])),
                    vdupq_n_f32(f16_to_f32(u16::from_le_bytes([*rp0.add(80), *rp0.add(81)]))),
                ),
            ),
        );
        let dmin_v = vsetq_lane_f32::<3>(
            f16_to_f32(u16::from_le_bytes([*rp3.add(82), *rp3.add(83)])),
            vsetq_lane_f32::<2>(
                f16_to_f32(u16::from_le_bytes([*rp2.add(82), *rp2.add(83)])),
                vsetq_lane_f32::<1>(
                    f16_to_f32(u16::from_le_bytes([*rp1.add(82), *rp1.add(83)])),
                    vdupq_n_f32(f16_to_f32(u16::from_le_bytes([*rp0.add(82), *rp0.add(83)]))),
                ),
            ),
        );

        for half in 0..2 {
            let q_off = 16 + half * 32;
            let mut q0_lo = vld1q_u8(rp0.add(q_off));
            let mut q0_hi = vld1q_u8(rp0.add(q_off + 16));
            let mut q1_lo = vld1q_u8(rp1.add(q_off));
            let mut q1_hi = vld1q_u8(rp1.add(q_off + 16));
            let mut q2_lo = vld1q_u8(rp2.add(q_off));
            let mut q2_hi = vld1q_u8(rp2.add(q_off + 16));
            let mut q3_lo = vld1q_u8(rp3.add(q_off));
            let mut q3_hi = vld1q_u8(rp3.add(q_off + 16));

            for j in 0..4 {
                let ab = b * 8 + half * 4 + j;
                let xp = act.quants.as_ptr().add(ab * 32);
                let x0 = vld1q_s8(xp);
                let x1 = vld1q_s8(xp.add(16));

                let dots_lo = neon_hsum_4x_s32(
                    neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(q0_lo, mask03)), x0),
                    neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(q1_lo, mask03)), x0),
                    neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(q2_lo, mask03)), x0),
                    neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(q3_lo, mask03)), x0),
                );
                let dots_hi = neon_hsum_4x_s32(
                    neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(q0_hi, mask03)), x1),
                    neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(q1_hi, mask03)), x1),
                    neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(q2_hi, mask03)), x1),
                    neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(q3_hi, mask03)), x1),
                );

                let is0 = half * 8 + j * 2;
                let s0_0 = *rp0.add(is0);
                let s0_1 = *rp0.add(is0 + 1);
                let s1_0 = *rp1.add(is0);
                let s1_1 = *rp1.add(is0 + 1);
                let s2_0 = *rp2.add(is0);
                let s2_1 = *rp2.add(is0 + 1);
                let s3_0 = *rp3.add(is0);
                let s3_1 = *rp3.add(is0 + 1);

                let sc_lo_v = vsetq_lane_s32::<3>(
                    i32::from(s3_0 & 0x0f),
                    vsetq_lane_s32::<2>(
                        i32::from(s2_0 & 0x0f),
                        vsetq_lane_s32::<1>(
                            i32::from(s1_0 & 0x0f),
                            vdupq_n_s32(i32::from(s0_0 & 0x0f)),
                        ),
                    ),
                );
                let sc_hi_v = vsetq_lane_s32::<3>(
                    i32::from(s3_1 & 0x0f),
                    vsetq_lane_s32::<2>(
                        i32::from(s2_1 & 0x0f),
                        vsetq_lane_s32::<1>(
                            i32::from(s1_1 & 0x0f),
                            vdupq_n_s32(i32::from(s0_1 & 0x0f)),
                        ),
                    ),
                );
                let mn_lo_v = vsetq_lane_s32::<3>(
                    i32::from(s3_0 >> 4),
                    vsetq_lane_s32::<2>(
                        i32::from(s2_0 >> 4),
                        vsetq_lane_s32::<1>(
                            i32::from(s1_0 >> 4),
                            vdupq_n_s32(i32::from(s0_0 >> 4)),
                        ),
                    ),
                );
                let mn_hi_v = vsetq_lane_s32::<3>(
                    i32::from(s3_1 >> 4),
                    vsetq_lane_s32::<2>(
                        i32::from(s2_1 >> 4),
                        vsetq_lane_s32::<1>(
                            i32::from(s1_1 >> 4),
                            vdupq_n_s32(i32::from(s0_1 >> 4)),
                        ),
                    ),
                );

                let sum_sc = vmlaq_s32(vmulq_s32(dots_lo, sc_lo_v), dots_hi, sc_hi_v);
                let bs0_v = vdupq_n_s32(*act.bsums16.get_unchecked(ab * 2));
                let bs1_v = vdupq_n_s32(*act.bsums16.get_unchecked(ab * 2 + 1));
                let sum_mn = vmlaq_s32(vmulq_s32(bs0_v, mn_lo_v), bs1_v, mn_hi_v);
                let diff = vsubq_f32(
                    vmulq_f32(d_v, vcvtq_f32_s32(sum_sc)),
                    vmulq_f32(dmin_v, vcvtq_f32_s32(sum_mn)),
                );
                let dx_v = vdupq_n_f32(*act.scales.get_unchecked(ab));
                totals_v = vfmaq_f32(totals_v, dx_v, diff);

                q0_lo = vshrq_n_u8::<2>(q0_lo);
                q0_hi = vshrq_n_u8::<2>(q0_hi);
                q1_lo = vshrq_n_u8::<2>(q1_lo);
                q1_hi = vshrq_n_u8::<2>(q1_hi);
                q2_lo = vshrq_n_u8::<2>(q2_lo);
                q2_hi = vshrq_n_u8::<2>(q2_hi);
                q3_lo = vshrq_n_u8::<2>(q3_lo);
                q3_hi = vshrq_n_u8::<2>(q3_hi);
            }
        }
    }
    let mut totals = [0.0f32; 4];
    vst1q_f32(totals.as_mut_ptr(), totals_v);
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_4rows_q2_k_q8_0_neon(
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
    let mask03 = vdupq_n_u8(0x03);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q2_K;
        let mut ds = [0.0f32; 4];
        let mut dmins = [0.0f32; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp.add(80), *rp.add(81)]));
            dmins[r] = f16_to_f32(u16::from_le_bytes([*rp.add(82), *rp.add(83)]));
        }

        for half in 0..2 {
            let q_off = blk_off + 16 + half * 32;
            let mut q_lo = [vdupq_n_u8(0); 4];
            let mut q_hi = [vdupq_n_u8(0); 4];
            for r in 0..4 {
                let qp = rows[r].add(q_off);
                q_lo[r] = vld1q_u8(qp);
                q_hi[r] = vld1q_u8(qp.add(16));
            }
            for j in 0..4 {
                let ab = b * 8 + half * 4 + j;
                let d_x = *act.scales.get_unchecked(ab);
                let bs0 = *act.bsums16.get_unchecked(ab * 2);
                let bs1 = *act.bsums16.get_unchecked(ab * 2 + 1);
                let xp = act.quants.as_ptr().add(ab * 32);
                let x0 = vld1q_s8(xp);
                let x1 = vld1q_s8(xp.add(16));
                let is0 = half * 8 + j * 2;
                for r in 0..4 {
                    let w_lo = vreinterpretq_s8_u8(vandq_u8(q_lo[r], mask03));
                    let w_hi = vreinterpretq_s8_u8(vandq_u8(q_hi[r], mask03));
                    let dot0 = neon_dot16_s8_vmull(w_lo, x0);
                    let dot1 = neon_dot16_s8_vmull(w_hi, x1);
                    let rp = rows[r].add(blk_off);
                    let sc0 = *rp.add(is0);
                    let sc1 = *rp.add(is0 + 1);
                    let sum_sc = i32::from(sc0 & 0x0f) * dot0 + i32::from(sc1 & 0x0f) * dot1;
                    let sum_mn = i32::from(sc0 >> 4) * bs0 + i32::from(sc1 >> 4) * bs1;
                    let diff = ds[r] * (sum_sc as f32) - dmins[r] * (sum_mn as f32);
                    totals[r] = d_x.mul_add(diff, totals[r]);
                    q_lo[r] = vshrq_n_u8::<2>(q_lo[r]);
                    q_hi[r] = vshrq_n_u8::<2>(q_hi[r]);
                }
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
                GgmlType::Q2K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q2_k_q8_0_neon_dotprod(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q2_K,
                        )
                    });
                }
                GgmlType::Q3K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q3_k_q8_0_neon_dotprod(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q3_K,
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
                GgmlType::Iq3S => {
                    return Ok(unsafe {
                        vec_dot_4rows_iq3_s_q8_0_neon_dotprod(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_IQ3_S,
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
                GgmlType::Q2K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q2_k_q8_0_neon(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q2_K,
                        )
                    });
                }
                GgmlType::Q3K => {
                    return Ok(unsafe {
                        vec_dot_4rows_q3_k_q8_0_neon(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_Q3_K,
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
                GgmlType::Iq3S => {
                    return Ok(unsafe {
                        vec_dot_4rows_iq3_s_q8_0_neon(
                            w_4rows,
                            row_bytes,
                            act_q8,
                            row_bytes / BYTES_IQ3_S,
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

/// Multi-threaded quantized matrix-vector product `out[r] = dot(W[r], x)`
/// dispatched across a persistent dynamic-work-stealing `std::thread` pool
/// (zero external threading crates, zero per-call `pthread_create` overhead).
///
/// When `qtype` benefits from integer `Q8_0 × Q*` kernels (`Q8_0`, `Q4_0`,
/// `Q4_K`, `Q5_K`, `Q6_K`, `IQ4_NL`, `IQ4_XS`), `x` is quantized **once** into
/// a shared [`Q8_0Activation`] before dynamic 4-row-aligned work stealing
/// across up to `num_threads` threads (`num_threads` clamped to `1..=rows`).
/// Each tile runs [`matvec_rows_q8_0`] (4-row shared-activation SIMD
/// microkernels + remainder rows).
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
    let dummy = Q8_0Activation::new();
    let act_ref = act_q8.as_ref().unwrap_or(&dummy);

    matvec_parallel_with_act_validated(
        qtype,
        weight_raw,
        row_bytes,
        rows,
        x,
        act_ref,
        out,
        isa,
        num_threads,
    )
}

// ============================================================================
// 5. CPU Multi-Token Batched Prefill GEMM (`matvec_batch_q8_0`)
// ============================================================================

/// Maximum number of prompt tokens processed together per fused weight-reuse
/// micro-batch inside [`matvec_batch_q8_0`] / [`matvec_batch_q8_0_with_acts`].
/// Larger batches are automatically tiled into `<= 16`-token micro-batches
/// while keeping each weight tile hot in L1 cache.
const MAX_BATCH_TILE: usize = 16;

/// Maximum number of 2-token pairs packed per `MAX_BATCH_TILE` for ARM64 NEON
/// `i8mm` (`SMMLA`) microkernels.
#[cfg(target_arch = "aarch64")]
const MAX_I8MM_PAIRS: usize = MAX_BATCH_TILE / 2;

/// Returns `true` for quantization formats with dedicated fused multi-token
/// (`1..=16 tokens`) weight-reuse SIMD microkernels.
#[inline]
fn has_fused_batch_kernel(qtype: GgmlType) -> bool {
    matches!(
        qtype,
        GgmlType::Q8_0
            | GgmlType::Q4_0
            | GgmlType::Q2K
            | GgmlType::Q3K
            | GgmlType::Q4K
            | GgmlType::Q5K
            | GgmlType::Q6K
            | GgmlType::Iq4Nl
            | GgmlType::Iq4Xs
            | GgmlType::Iq3S
            | GgmlType::Ptq1_0
    )
}

/// Returns `true` for `Q8_0`-activation formats accelerated by 4-row × B-token
/// ARM64 NEON `i8mm` (`SMMLA`) and `dotprod` (`SDOT`) register-tiled kernels.
#[cfg(target_arch = "aarch64")]
#[inline]
fn has_fused_q8_batch_kernel(qtype: GgmlType) -> bool {
    matches!(
        qtype,
        GgmlType::Q8_0
            | GgmlType::Q4_0
            | GgmlType::Q2K
            | GgmlType::Q3K
            | GgmlType::Q4K
            | GgmlType::Q5K
            | GgmlType::Q6K
            | GgmlType::Iq4Nl
            | GgmlType::Iq4Xs
            | GgmlType::Iq3S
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

#[cfg(target_arch = "aarch64")]
#[inline]
fn hoist_q8_bsums16_ptrs(acts: &[Q8_0Activation]) -> [*const i32; MAX_BATCH_TILE] {
    let mut ptrs = [core::ptr::null::<i32>(); MAX_BATCH_TILE];
    for (t, act) in acts.iter().enumerate() {
        ptrs[t] = act.bsums16.as_ptr();
    }
    ptrs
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
                totals[t] = acts[t].scales[ab0].mul_add(
                    d_sc1 * (dot0 as f32) - dm_m1 * (acts[t].bsums[ab0] as f32),
                    totals[t],
                );
                totals[t] = acts[t].scales[ab1].mul_add(
                    d_sc2 * (dot1 as f32) - dm_m2 * (acts[t].bsums[ab1] as f32),
                    totals[t],
                );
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
                totals[t] = acts[t].scales[ab0].mul_add(
                    d_sc1 * (dot0 as f32) - dm_m1 * (acts[t].bsums[ab0] as f32),
                    totals[t],
                );
                totals[t] = acts[t].scales[ab1].mul_add(
                    d_sc2 * (dot1 as f32) - dm_m2 * (acts[t].bsums[ab1] as f32),
                    totals[t],
                );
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
                    totals[t] = (d * act_sc[g]).mul_add(g_sums[t][g] as f32, totals[t]);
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
                totals[t] = (dl * acts[t].scales[ab]).mul_add(isum as f32, totals[t]);
            }
        }
    }
    totals
}

fn vec_dot_row_batch_iq3_s_q8_0_scalar(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    let b_len = acts.len();
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_IQ3_S..(b + 1) * BYTES_IQ3_S];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let qs = &blk[2..66];
        let qh = &blk[66..74];
        let signs = &blk[74..106];
        let scales = &blk[106..110];

        for ib32 in 0..8 {
            let scale_byte = scales[ib32 / 2];
            let nib = (scale_byte >> (4 * (ib32 % 2))) & 0x0f;
            let db = d * f32::from(1 + 2 * nib);
            let qh_b = usize::from(qh[ib32]);
            let mut wq = [0i32; 32];
            for l in 0..4 {
                let idx1 = usize::from(qs[ib32 * 8 + 2 * l]) | (((qh_b >> (2 * l)) & 1) << 8);
                let idx2 =
                    usize::from(qs[ib32 * 8 + 2 * l + 1]) | (((qh_b >> (2 * l + 1)) & 1) << 8);
                let g1 = IQ3S_GRID[idx1].to_le_bytes();
                let g2 = IQ3S_GRID[idx2].to_le_bytes();
                let sig = signs[ib32 * 4 + l];
                for j in 0..4 {
                    wq[8 * l + j] = if (sig & (1u8 << j)) != 0 {
                        -i32::from(g1[j])
                    } else {
                        i32::from(g1[j])
                    };
                    wq[8 * l + 4 + j] = if (sig & (1u8 << (j + 4))) != 0 {
                        -i32::from(g2[j])
                    } else {
                        i32::from(g2[j])
                    };
                }
            }
            let ab = b * 8 + ib32;
            let q_off = ab * 32;
            for t in 0..b_len {
                let x_q = &acts[t].quants[q_off..q_off + 32];
                let mut isum = 0i32;
                for i in 0..32 {
                    isum += wq[i] * i32::from(x_q[i]);
                }
                totals[t] = (db * acts[t].scales[ab]).mul_add(isum as f32, totals[t]);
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

fn vec_dot_row_batch_q3_k_q8_0_scalar(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    let b_len = acts.len();
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q3_K..(b + 1) * BYTES_Q3_K];
        let hmask = &blk[0..32];
        let qs = &blk[32..96];
        let sc = unpack_q3_k_scales(&blk[96..108]);
        let d_all = f16_to_f32(u16::from_le_bytes([blk[108], blk[109]]));

        for half in 0..2 {
            let q = &qs[half * 32..(half + 1) * 32];
            for j in 0..4 {
                let shift = (j * 2) as u32;
                let m = 1u8 << (half * 4 + j);
                let mut w_lo = [0i32; 16];
                let mut w_hi = [0i32; 16];
                for l in 0..16 {
                    w_lo[l] =
                        i32::from((q[l] >> shift) & 3) - if (hmask[l] & m) != 0 { 0 } else { 4 };
                    w_hi[l] = i32::from((q[16 + l] >> shift) & 3)
                        - if (hmask[16 + l] & m) != 0 { 0 } else { 4 };
                }
                let ab = b * 8 + half * 4 + j;
                let is0 = half * 8 + j * 2;
                let sc0 = i32::from(sc[is0]);
                let sc1 = i32::from(sc[is0 + 1]);
                let q_off = ab * 32;
                for (t, act) in acts.iter().enumerate().take(b_len) {
                    let x = &act.quants[q_off..q_off + 32];
                    let mut dot0 = 0i32;
                    let mut dot1 = 0i32;
                    for l in 0..16 {
                        dot0 += w_lo[l] * i32::from(x[l]);
                        dot1 += w_hi[l] * i32::from(x[16 + l]);
                    }
                    let gsum = sc0 * dot0 + sc1 * dot1;
                    totals[t] = (d_all * act.scales[ab]).mul_add(gsum as f32, totals[t]);
                }
            }
        }
    }
    totals
}

fn vec_dot_row_batch_q2_k_q8_0_scalar(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    let b_len = acts.len();
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_Q2_K..(b + 1) * BYTES_Q2_K];
        let scales = &blk[0..16];
        let qs = &blk[16..80];
        let d = f16_to_f32(u16::from_le_bytes([blk[80], blk[81]]));
        let dmin = f16_to_f32(u16::from_le_bytes([blk[82], blk[83]]));

        for half in 0..2 {
            let q = &qs[half * 32..(half + 1) * 32];
            for j in 0..4 {
                let shift = (j * 2) as u32;
                let mut w_lo = [0i32; 16];
                let mut w_hi = [0i32; 16];
                for l in 0..16 {
                    w_lo[l] = i32::from((q[l] >> shift) & 3);
                    w_hi[l] = i32::from((q[16 + l] >> shift) & 3);
                }
                let ab = b * 8 + half * 4 + j;
                let is0 = half * 8 + j * 2;
                let sc0 = scales[is0];
                let sc1 = scales[is0 + 1];
                let s0 = i32::from(sc0 & 0x0f);
                let s1 = i32::from(sc1 & 0x0f);
                let m0 = i32::from(sc0 >> 4);
                let m1 = i32::from(sc1 >> 4);
                let q_off = ab * 32;
                for (t, act) in acts.iter().enumerate().take(b_len) {
                    let x = &act.quants[q_off..q_off + 32];
                    let mut dot0 = 0i32;
                    let mut dot1 = 0i32;
                    for l in 0..16 {
                        dot0 += w_lo[l] * i32::from(x[l]);
                        dot1 += w_hi[l] * i32::from(x[16 + l]);
                    }
                    let sum_sc = s0 * dot0 + s1 * dot1;
                    let sum_mn = m0 * act.bsums16[ab * 2] + m1 * act.bsums16[ab * 2 + 1];
                    let diff = d * (sum_sc as f32) - dmin * (sum_mn as f32);
                    totals[t] = act.scales[ab].mul_add(diff, totals[t]);
                }
            }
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
                totals[t] = sc_x0.mul_add(d_sc1 * (dot0 as f32) - dm_m1 * bs0, totals[t]);
                totals[t] = sc_x1.mul_add(d_sc2 * (dot1 as f32) - dm_m2 * bs1, totals[t]);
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
                totals[t] = sc_x0.mul_add(d_sc1 * (dot0 as f32) - dm_m1 * bs0, totals[t]);
                totals[t] = sc_x1.mul_add(d_sc2 * (dot1 as f32) - dm_m2 * bs1, totals[t]);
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
                totals[t] = sc_x0.mul_add(d_sc1 * (dot0 as f32) - dm_m1 * bs0, totals[t]);
                totals[t] = sc_x1.mul_add(d_sc2 * (dot1 as f32) - dm_m2 * bs1, totals[t]);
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
                totals[t] = sc_x0.mul_add(d_sc1 * (dot0 as f32) - dm_m1 * bs0, totals[t]);
                totals[t] = sc_x1.mul_add(d_sc2 * (dot1 as f32) - dm_m2 * bs1, totals[t]);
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
                    totals[t] = (d * *sp.add(g)).mul_add(gs as f32, totals[t]);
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
                    totals[t] = (d * *sp.add(g)).mul_add(gs as f32, totals[t]);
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
                totals[t] = (dl * *x_s_ptrs[t].add(ab)).mul_add(vaddvq_s32(acc) as f32, totals[t]);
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
                totals[t] = (dl * *x_s_ptrs[t].add(ab)).mul_add(isum as f32, totals[t]);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_row_batch_iq3_s_q8_0_neon_dotprod(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let bit_mask = vld1q_u8(IQ3S_SIGN_BIT_MASK.as_ptr());
    let zero = vdupq_n_s32(0);
    let w_base = w_raw.as_ptr();

    for b in 0..n_blocks {
        let blk_ptr = w_base.add(b * BYTES_IQ3_S);
        let d = f16_to_f32(u16::from_le_bytes([*blk_ptr, *blk_ptr.add(1)]));
        let scales_u32 = u32::from_le_bytes([
            *blk_ptr.add(106),
            *blk_ptr.add(107),
            *blk_ptr.add(108),
            *blk_ptr.add(109),
        ]);
        for ib32 in 0..8 {
            let nib = ((scales_u32 >> (4 * ib32)) & 0x0f) as u8;
            let db = d * f32::from(1 + 2 * nib);
            let (w_lo, w_hi) = unpack_iq3_s_sub32_neon(blk_ptr, ib32, bit_mask);
            let ab = b * 8 + ib32;
            let q_off = ab * 32;
            for t in 0..b_len {
                let xp = x_q_ptrs[t].add(q_off);
                let acc = neon_sdot_s32(
                    neon_sdot_s32(zero, w_lo, vld1q_s8(xp)),
                    w_hi,
                    vld1q_s8(xp.add(16)),
                );
                totals[t] = (db * *x_s_ptrs[t].add(ab)).mul_add(vaddvq_s32(acc) as f32, totals[t]);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_row_batch_iq3_s_q8_0_neon(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let bit_mask = vld1q_u8(IQ3S_SIGN_BIT_MASK.as_ptr());
    let w_base = w_raw.as_ptr();

    for b in 0..n_blocks {
        let blk_ptr = w_base.add(b * BYTES_IQ3_S);
        let d = f16_to_f32(u16::from_le_bytes([*blk_ptr, *blk_ptr.add(1)]));
        let scales_u32 = u32::from_le_bytes([
            *blk_ptr.add(106),
            *blk_ptr.add(107),
            *blk_ptr.add(108),
            *blk_ptr.add(109),
        ]);
        for ib32 in 0..8 {
            let nib = ((scales_u32 >> (4 * ib32)) & 0x0f) as u8;
            let db = d * f32::from(1 + 2 * nib);
            let (w_lo, w_hi) = unpack_iq3_s_sub32_neon(blk_ptr, ib32, bit_mask);
            let ab = b * 8 + ib32;
            let q_off = ab * 32;
            for t in 0..b_len {
                let xp = x_q_ptrs[t].add(q_off);
                let isum = neon_dot32_s8_vmull(w_lo, w_hi, vld1q_s8(xp), vld1q_s8(xp.add(16)));
                totals[t] = (db * *x_s_ptrs[t].add(ab)).mul_add(isum as f32, totals[t]);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_row_batch_q3_k_q8_0_neon_dotprod(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let zero = vdupq_n_s32(0);
    let mask03 = vdupq_n_u8(0x03);
    let four_u8 = vdupq_n_u8(4);

    for b in 0..n_blocks {
        let blk_ptr = w_raw.as_ptr().add(b * BYTES_Q3_K);
        let hm_lo = vld1q_u8(blk_ptr);
        let hm_hi = vld1q_u8(blk_ptr.add(16));
        let sc = unpack_q3_k_scales(core::slice::from_raw_parts(blk_ptr.add(96), 12));
        let d_all = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(108), *blk_ptr.add(109)]));

        for half in 0..2 {
            let qp = blk_ptr.add(32 + half * 32);
            let mut q_lo = vld1q_u8(qp);
            let mut q_hi = vld1q_u8(qp.add(16));
            for j in 0..4 {
                let m_vec = vdupq_n_u8(1u8 << (half * 4 + j));
                let w_lo = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q_lo, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_lo, m_vec))),
                );
                let w_hi = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q_hi, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_hi, m_vec))),
                );
                let ab = b * 8 + half * 4 + j;
                let q_off = ab * 32;
                let is0 = half * 8 + j * 2;
                let sc0 = i32::from(sc[is0]);
                let sc1 = i32::from(sc[is0 + 1]);
                for t in 0..b_len {
                    let xp = x_q_ptrs[t].add(q_off);
                    let dot0 = vaddvq_s32(neon_sdot_s32(zero, w_lo, vld1q_s8(xp)));
                    let dot1 = vaddvq_s32(neon_sdot_s32(zero, w_hi, vld1q_s8(xp.add(16))));
                    let gsum = sc0 * dot0 + sc1 * dot1;
                    totals[t] = (d_all * *x_s_ptrs[t].add(ab)).mul_add(gsum as f32, totals[t]);
                }
                q_lo = vshrq_n_u8::<2>(q_lo);
                q_hi = vshrq_n_u8::<2>(q_hi);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_row_batch_q3_k_q8_0_neon(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask03 = vdupq_n_u8(0x03);
    let four_u8 = vdupq_n_u8(4);

    for b in 0..n_blocks {
        let blk_ptr = w_raw.as_ptr().add(b * BYTES_Q3_K);
        let hm_lo = vld1q_u8(blk_ptr);
        let hm_hi = vld1q_u8(blk_ptr.add(16));
        let sc = unpack_q3_k_scales(core::slice::from_raw_parts(blk_ptr.add(96), 12));
        let d_all = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(108), *blk_ptr.add(109)]));

        for half in 0..2 {
            let qp = blk_ptr.add(32 + half * 32);
            let mut q_lo = vld1q_u8(qp);
            let mut q_hi = vld1q_u8(qp.add(16));
            for j in 0..4 {
                let m_vec = vdupq_n_u8(1u8 << (half * 4 + j));
                let w_lo = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q_lo, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_lo, m_vec))),
                );
                let w_hi = vsubq_s8(
                    vreinterpretq_s8_u8(vandq_u8(q_hi, mask03)),
                    vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_hi, m_vec))),
                );
                let ab = b * 8 + half * 4 + j;
                let q_off = ab * 32;
                let is0 = half * 8 + j * 2;
                let sc0 = i32::from(sc[is0]);
                let sc1 = i32::from(sc[is0 + 1]);
                for t in 0..b_len {
                    let xp = x_q_ptrs[t].add(q_off);
                    let dot0 = neon_dot16_s8_vmull(w_lo, vld1q_s8(xp));
                    let dot1 = neon_dot16_s8_vmull(w_hi, vld1q_s8(xp.add(16)));
                    let gsum = sc0 * dot0 + sc1 * dot1;
                    totals[t] = (d_all * *x_s_ptrs[t].add(ab)).mul_add(gsum as f32, totals[t]);
                }
                q_lo = vshrq_n_u8::<2>(q_lo);
                q_hi = vshrq_n_u8::<2>(q_hi);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_row_batch_q2_k_q8_0_neon_dotprod(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let x_b16_ptrs = hoist_q8_bsums16_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let zero = vdupq_n_s32(0);
    let mask03 = vdupq_n_u8(0x03);

    for b in 0..n_blocks {
        let blk_ptr = w_raw.as_ptr().add(b * BYTES_Q2_K);
        let d = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(80), *blk_ptr.add(81)]));
        let dmin = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(82), *blk_ptr.add(83)]));

        for half in 0..2 {
            let qp = blk_ptr.add(16 + half * 32);
            let mut q_lo = vld1q_u8(qp);
            let mut q_hi = vld1q_u8(qp.add(16));
            for j in 0..4 {
                let w_lo = vreinterpretq_s8_u8(vandq_u8(q_lo, mask03));
                let w_hi = vreinterpretq_s8_u8(vandq_u8(q_hi, mask03));
                let ab = b * 8 + half * 4 + j;
                let q_off = ab * 32;
                let is0 = half * 8 + j * 2;
                let sc0 = *blk_ptr.add(is0);
                let sc1 = *blk_ptr.add(is0 + 1);
                let s0 = i32::from(sc0 & 0x0f);
                let s1 = i32::from(sc1 & 0x0f);
                let m0 = i32::from(sc0 >> 4);
                let m1 = i32::from(sc1 >> 4);
                for t in 0..b_len {
                    let xp = x_q_ptrs[t].add(q_off);
                    let dot0 = vaddvq_s32(neon_sdot_s32(zero, w_lo, vld1q_s8(xp)));
                    let dot1 = vaddvq_s32(neon_sdot_s32(zero, w_hi, vld1q_s8(xp.add(16))));
                    let sum_sc = s0 * dot0 + s1 * dot1;
                    let bp16 = x_b16_ptrs[t].add(ab * 2);
                    let sum_mn = m0 * *bp16 + m1 * *bp16.add(1);
                    let diff = d * (sum_sc as f32) - dmin * (sum_mn as f32);
                    totals[t] = (*x_s_ptrs[t].add(ab)).mul_add(diff, totals[t]);
                }
                q_lo = vshrq_n_u8::<2>(q_lo);
                q_hi = vshrq_n_u8::<2>(q_hi);
            }
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_row_batch_q2_k_q8_0_neon(
    w_raw: &[u8],
    acts: &[Q8_0Activation],
    n_blocks: usize,
) -> [f32; MAX_BATCH_TILE] {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let x_b16_ptrs = hoist_q8_bsums16_ptrs(acts);
    let mut totals = [0.0f32; MAX_BATCH_TILE];
    let mask03 = vdupq_n_u8(0x03);

    for b in 0..n_blocks {
        let blk_ptr = w_raw.as_ptr().add(b * BYTES_Q2_K);
        let d = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(80), *blk_ptr.add(81)]));
        let dmin = f16_to_f32(u16::from_le_bytes([*blk_ptr.add(82), *blk_ptr.add(83)]));

        for half in 0..2 {
            let qp = blk_ptr.add(16 + half * 32);
            let mut q_lo = vld1q_u8(qp);
            let mut q_hi = vld1q_u8(qp.add(16));
            for j in 0..4 {
                let w_lo = vreinterpretq_s8_u8(vandq_u8(q_lo, mask03));
                let w_hi = vreinterpretq_s8_u8(vandq_u8(q_hi, mask03));
                let ab = b * 8 + half * 4 + j;
                let q_off = ab * 32;
                let is0 = half * 8 + j * 2;
                let sc0 = *blk_ptr.add(is0);
                let sc1 = *blk_ptr.add(is0 + 1);
                let s0 = i32::from(sc0 & 0x0f);
                let s1 = i32::from(sc1 & 0x0f);
                let m0 = i32::from(sc0 >> 4);
                let m1 = i32::from(sc1 >> 4);
                for t in 0..b_len {
                    let xp = x_q_ptrs[t].add(q_off);
                    let dot0 = neon_dot16_s8_vmull(w_lo, vld1q_s8(xp));
                    let dot1 = neon_dot16_s8_vmull(w_hi, vld1q_s8(xp.add(16)));
                    let sum_sc = s0 * dot0 + s1 * dot1;
                    let bp16 = x_b16_ptrs[t].add(ab * 2);
                    let sum_mn = m0 * *bp16 + m1 * *bp16.add(1);
                    let diff = d * (sum_sc as f32) - dmin * (sum_mn as f32);
                    totals[t] = (*x_s_ptrs[t].add(ab)).mul_add(diff, totals[t]);
                }
                q_lo = vshrq_n_u8::<2>(q_lo);
                q_hi = vshrq_n_u8::<2>(q_hi);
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
// 5b2. ARM64 NEON `i8mm` (`SMMLA`) & `dotprod` (`SDOT`) 4-Row × B-Token Kernels
// ----------------------------------------------------------------------------

/// Pre-packed, cache-contiguous interleaved `Q8_0` activation micro-batch for
/// ARM64 NEON `i8mm` (`SMMLA`) 4-row × B-token prefill kernels.
///
/// Packing pairs of tokens `(2p, 2p + 1)` once per projection eliminates all
/// per-row activation `zip` shuffles and pointer chasing across `0..out_rows`,
/// streaming 64-byte L1 cache lines sequentially into `smmla` pipes.
#[cfg(target_arch = "aarch64")]
#[derive(Default)]
struct PackedI8mmTile {
    n_pairs: usize,
    /// `[ab][p][64B]`: four 16-byte `int8x16_t` vectors per 32-element block
    /// and token pair: `[t0[0..8]|t1[0..8], t0[8..16]|t1[8..16],
    /// t0[16..24]|t1[16..24], t0[24..32]|t1[24..32]]`.
    quants: Vec<i8>,
    /// `[ab][p][2]`: `[scale_t0, scale_t1]`.
    scales: Vec<f32>,
    /// `[ab][p][2]`: `[bsum_t0 as f32, bsum_t1 as f32]` (populated for `Q4_K`/`Q5_K`).
    bsums_f32: Vec<f32>,
    /// `[ab][p][4]`: `[bs16_lo_t0, bs16_lo_t1, bs16_hi_t0, bs16_hi_t1]` (populated for `Q2_K`).
    bsums16_i32: Vec<i32>,
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn pack_i8mm_tile_neon(
    dst: &mut PackedI8mmTile,
    acts: &[Q8_0Activation],
    need_bsums: bool,
    need_bsums16: bool,
) {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    debug_assert!((1..=MAX_BATCH_TILE).contains(&b_len));
    let n_blocks = acts[0].num_blocks();
    let n_pairs = b_len.div_ceil(2);
    dst.n_pairs = n_pairs;
    dst.quants.resize(n_blocks * n_pairs * 64, 0);
    dst.scales.resize(n_blocks * n_pairs * 2, 0.0);
    if need_bsums {
        dst.bsums_f32.resize(n_blocks * n_pairs * 2, 0.0);
    } else {
        dst.bsums_f32.clear();
    }
    if need_bsums16 {
        dst.bsums16_i32.resize(n_blocks * n_pairs * 4, 0);
    } else {
        dst.bsums16_i32.clear();
    }

    let (x_q_ptrs, x_s_ptrs, x_b_ptrs) = hoist_q8_act_ptrs(acts);
    let x_b16_ptrs = hoist_q8_bsums16_ptrs(acts);
    let zero_s8 = vdup_n_s8(0);
    let q_out = dst.quants.as_mut_ptr();
    let s_out = dst.scales.as_mut_ptr();
    let b_out = if need_bsums {
        dst.bsums_f32.as_mut_ptr()
    } else {
        core::ptr::null_mut()
    };
    let b16_out = if need_bsums16 {
        dst.bsums16_i32.as_mut_ptr()
    } else {
        core::ptr::null_mut()
    };

    for ab in 0..n_blocks {
        let src_off = ab * 32;
        let blk_pair_base = ab * n_pairs;
        for p in 0..n_pairs {
            let t0 = p * 2;
            let t1 = t0 + 1;
            let q0_p = x_q_ptrs[t0].add(src_off);
            let x0_lo = vld1q_s8(q0_p);
            let x0_hi = vld1q_s8(q0_p.add(16));
            let dp = q_out.add((blk_pair_base + p) * 64);
            let sp = s_out.add((blk_pair_base + p) * 2);

            if t1 < b_len {
                let q1_p = x_q_ptrs[t1].add(src_off);
                let x1_lo = vld1q_s8(q1_p);
                let x1_hi = vld1q_s8(q1_p.add(16));
                vst1q_s8(dp, vcombine_s8(vget_low_s8(x0_lo), vget_low_s8(x1_lo)));
                vst1q_s8(
                    dp.add(16),
                    vcombine_s8(vget_high_s8(x0_lo), vget_high_s8(x1_lo)),
                );
                vst1q_s8(
                    dp.add(32),
                    vcombine_s8(vget_low_s8(x0_hi), vget_low_s8(x1_hi)),
                );
                vst1q_s8(
                    dp.add(48),
                    vcombine_s8(vget_high_s8(x0_hi), vget_high_s8(x1_hi)),
                );
                *sp = *x_s_ptrs[t0].add(ab);
                *sp.add(1) = *x_s_ptrs[t1].add(ab);
                if need_bsums {
                    let bp = b_out.add((blk_pair_base + p) * 2);
                    *bp = *x_b_ptrs[t0].add(ab) as f32;
                    *bp.add(1) = *x_b_ptrs[t1].add(ab) as f32;
                }
                if need_bsums16 {
                    let bp16 = b16_out.add((blk_pair_base + p) * 4);
                    let src0 = x_b16_ptrs[t0].add(ab * 2);
                    let src1 = x_b16_ptrs[t1].add(ab * 2);
                    *bp16 = *src0;
                    *bp16.add(1) = *src1;
                    *bp16.add(2) = *src0.add(1);
                    *bp16.add(3) = *src1.add(1);
                }
            } else {
                vst1q_s8(dp, vcombine_s8(vget_low_s8(x0_lo), zero_s8));
                vst1q_s8(dp.add(16), vcombine_s8(vget_high_s8(x0_lo), zero_s8));
                vst1q_s8(dp.add(32), vcombine_s8(vget_low_s8(x0_hi), zero_s8));
                vst1q_s8(dp.add(48), vcombine_s8(vget_high_s8(x0_hi), zero_s8));
                *sp = *x_s_ptrs[t0].add(ab);
                *sp.add(1) = 0.0;
                if need_bsums {
                    let bp = b_out.add((blk_pair_base + p) * 2);
                    *bp = *x_b_ptrs[t0].add(ab) as f32;
                    *bp.add(1) = 0.0;
                }
                if need_bsums16 {
                    let bp16 = b16_out.add((blk_pair_base + p) * 4);
                    let src0 = x_b16_ptrs[t0].add(ab * 2);
                    *bp16 = *src0;
                    *bp16.add(1) = 0;
                    *bp16.add(2) = *src0.add(1);
                    *bp16.add(3) = 0;
                }
            }
        }
    }
}

#[cfg(target_arch = "aarch64")]
fn pack_i8mm_tiles_into(
    tiles: &mut Vec<PackedI8mmTile>,
    qtype: GgmlType,
    acts_q8: &[Q8_0Activation],
) {
    let n_tiles = acts_q8.len().div_ceil(MAX_BATCH_TILE);
    if tiles.len() < n_tiles {
        tiles.resize_with(n_tiles, PackedI8mmTile::default);
    }
    let need_bsums = matches!(qtype, GgmlType::Q4K | GgmlType::Q5K);
    let need_bsums16 = qtype == GgmlType::Q2K;
    for (tile_idx, tile) in tiles.iter_mut().take(n_tiles).enumerate() {
        let start = tile_idx * MAX_BATCH_TILE;
        let end = (start + MAX_BATCH_TILE).min(acts_q8.len());
        // SAFETY: NEON is guaranteed whenever `i8mm` is active on aarch64.
        unsafe {
            pack_i8mm_tile_neon(tile, &acts_q8[start..end], need_bsums, need_bsums16);
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn pack_i8mm_2rows_32(
    w0_lo: std::arch::aarch64::int8x16_t,
    w0_hi: std::arch::aarch64::int8x16_t,
    w1_lo: std::arch::aarch64::int8x16_t,
    w1_hi: std::arch::aarch64::int8x16_t,
) -> [std::arch::aarch64::int8x16_t; 4] {
    use std::arch::aarch64::*;
    [
        vcombine_s8(vget_low_s8(w0_lo), vget_low_s8(w1_lo)),
        vcombine_s8(vget_high_s8(w0_lo), vget_high_s8(w1_lo)),
        vcombine_s8(vget_low_s8(w0_hi), vget_low_s8(w1_hi)),
        vcombine_s8(vget_high_s8(w0_hi), vget_high_s8(w1_hi)),
    ]
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn store_4rows_i8mm_totals<const PAIRS: usize>(
    totals_01: &[std::arch::aarch64::float32x4_t; MAX_I8MM_PAIRS],
    totals_23: &[std::arch::aarch64::float32x4_t; MAX_I8MM_PAIRS],
    b_len: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let n_pairs = if PAIRS == 0 { b_len.div_ceil(2) } else { PAIRS };
    for p in 0..n_pairs {
        let t0 = p * 2;
        let t1 = t0 + 1;
        let v01 = totals_01[p];
        let v23 = totals_23[p];
        let o0 = &mut outs_sub[t0][r_base..r_base + 4];
        o0[0] = vgetq_lane_f32::<0>(v01);
        o0[1] = vgetq_lane_f32::<2>(v01);
        o0[2] = vgetq_lane_f32::<0>(v23);
        o0[3] = vgetq_lane_f32::<2>(v23);
        if t1 < b_len {
            let o1 = &mut outs_sub[t1][r_base..r_base + 4];
            o1[0] = vgetq_lane_f32::<1>(v01);
            o1[1] = vgetq_lane_f32::<3>(v01);
            o1[2] = vgetq_lane_f32::<1>(v23);
            o1[3] = vgetq_lane_f32::<3>(v23);
        }
    }
}

/// Accumulate one 32-element block across 4 weight rows × `n_pairs` packed
/// token pairs via `smmla` with exact IEEE-754 `(dl * dx) * dot` scaling
/// (`USE_FMA = true` uses fused `vfmaq_f32` to match `.mul_add` in `IQ4_XS`/`IQ3_S`;
/// `USE_FMA = false` uses unfused `vaddq_f32(vmulq_f32)` to match `Q8_0`/`Q4_0`/`IQ4_NL`).
/// Unrolled by 2 token pairs (4 independent `smmla` accumulator chains) to
/// saturate ARMv8.6/v9 multi-pipe `i8mm` units.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
#[inline]
unsafe fn smmla_4rows_block32_accum<const PAIRS: usize, const USE_FMA: bool>(
    a01: [std::arch::aarch64::int8x16_t; 4],
    a23: [std::arch::aarch64::int8x16_t; 4],
    dl_01: std::arch::aarch64::float32x4_t,
    dl_23: std::arch::aarch64::float32x4_t,
    q_block: *const i8,
    s_block: *const f32,
    dyn_pairs: usize,
    totals_01: &mut [std::arch::aarch64::float32x4_t; MAX_I8MM_PAIRS],
    totals_23: &mut [std::arch::aarch64::float32x4_t; MAX_I8MM_PAIRS],
) {
    use std::arch::aarch64::*;
    let n_pairs = if PAIRS == 0 { dyn_pairs } else { PAIRS };
    let zero = vdupq_n_s32(0);
    let mut p = 0usize;
    while p + 2 <= n_pairs {
        let qa = q_block.add(p * 64);
        let qb = qa.add(64);
        let mut acc01_a = zero;
        let mut acc23_a = zero;
        let mut acc01_b = zero;
        let mut acc23_b = zero;

        let ba0 = vld1q_s8(qa);
        let bb0 = vld1q_s8(qb);
        acc01_a = neon_smmla_s32(acc01_a, a01[0], ba0);
        acc23_a = neon_smmla_s32(acc23_a, a23[0], ba0);
        acc01_b = neon_smmla_s32(acc01_b, a01[0], bb0);
        acc23_b = neon_smmla_s32(acc23_b, a23[0], bb0);

        let ba1 = vld1q_s8(qa.add(16));
        let bb1 = vld1q_s8(qb.add(16));
        acc01_a = neon_smmla_s32(acc01_a, a01[1], ba1);
        acc23_a = neon_smmla_s32(acc23_a, a23[1], ba1);
        acc01_b = neon_smmla_s32(acc01_b, a01[1], bb1);
        acc23_b = neon_smmla_s32(acc23_b, a23[1], bb1);

        let ba2 = vld1q_s8(qa.add(32));
        let bb2 = vld1q_s8(qb.add(32));
        acc01_a = neon_smmla_s32(acc01_a, a01[2], ba2);
        acc23_a = neon_smmla_s32(acc23_a, a23[2], ba2);
        acc01_b = neon_smmla_s32(acc01_b, a01[2], bb2);
        acc23_b = neon_smmla_s32(acc23_b, a23[2], bb2);

        let ba3 = vld1q_s8(qa.add(48));
        let bb3 = vld1q_s8(qb.add(48));
        acc01_a = neon_smmla_s32(acc01_a, a01[3], ba3);
        acc23_a = neon_smmla_s32(acc23_a, a23[3], ba3);
        acc01_b = neon_smmla_s32(acc01_b, a01[3], bb3);
        acc23_b = neon_smmla_s32(acc23_b, a23[3], bb3);

        let sa = vld1_f32(s_block.add(p * 2));
        let sb = vld1_f32(s_block.add((p + 1) * 2));
        let dx_a = vcombine_f32(sa, sa);
        let dx_b = vcombine_f32(sb, sb);

        if USE_FMA {
            totals_01[p] = vfmaq_f32(totals_01[p], vmulq_f32(dl_01, dx_a), vcvtq_f32_s32(acc01_a));
            totals_23[p] = vfmaq_f32(totals_23[p], vmulq_f32(dl_23, dx_a), vcvtq_f32_s32(acc23_a));
            totals_01[p + 1] = vfmaq_f32(
                totals_01[p + 1],
                vmulq_f32(dl_01, dx_b),
                vcvtq_f32_s32(acc01_b),
            );
            totals_23[p + 1] = vfmaq_f32(
                totals_23[p + 1],
                vmulq_f32(dl_23, dx_b),
                vcvtq_f32_s32(acc23_b),
            );
        } else {
            totals_01[p] = vaddq_f32(
                totals_01[p],
                vmulq_f32(vmulq_f32(dl_01, dx_a), vcvtq_f32_s32(acc01_a)),
            );
            totals_23[p] = vaddq_f32(
                totals_23[p],
                vmulq_f32(vmulq_f32(dl_23, dx_a), vcvtq_f32_s32(acc23_a)),
            );
            totals_01[p + 1] = vaddq_f32(
                totals_01[p + 1],
                vmulq_f32(vmulq_f32(dl_01, dx_b), vcvtq_f32_s32(acc01_b)),
            );
            totals_23[p + 1] = vaddq_f32(
                totals_23[p + 1],
                vmulq_f32(vmulq_f32(dl_23, dx_b), vcvtq_f32_s32(acc23_b)),
            );
        }
        p += 2;
    }
    if p < n_pairs {
        let qa = q_block.add(p * 64);
        let mut acc01 = zero;
        let mut acc23 = zero;

        let b0 = vld1q_s8(qa);
        acc01 = neon_smmla_s32(acc01, a01[0], b0);
        acc23 = neon_smmla_s32(acc23, a23[0], b0);
        let b1 = vld1q_s8(qa.add(16));
        acc01 = neon_smmla_s32(acc01, a01[1], b1);
        acc23 = neon_smmla_s32(acc23, a23[1], b1);
        let b2 = vld1q_s8(qa.add(32));
        acc01 = neon_smmla_s32(acc01, a01[2], b2);
        acc23 = neon_smmla_s32(acc23, a23[2], b2);
        let b3 = vld1q_s8(qa.add(48));
        acc01 = neon_smmla_s32(acc01, a01[3], b3);
        acc23 = neon_smmla_s32(acc23, a23[3], b3);

        let sa = vld1_f32(s_block.add(p * 2));
        let dx_a = vcombine_f32(sa, sa);
        if USE_FMA {
            totals_01[p] = vfmaq_f32(totals_01[p], vmulq_f32(dl_01, dx_a), vcvtq_f32_s32(acc01));
            totals_23[p] = vfmaq_f32(totals_23[p], vmulq_f32(dl_23, dx_a), vcvtq_f32_s32(acc23));
        } else {
            totals_01[p] = vaddq_f32(
                totals_01[p],
                vmulq_f32(vmulq_f32(dl_01, dx_a), vcvtq_f32_s32(acc01)),
            );
            totals_23[p] = vaddq_f32(
                totals_23[p],
                vmulq_f32(vmulq_f32(dl_23, dx_a), vcvtq_f32_s32(acc23)),
            );
        }
    }
}

/// Accumulate one 32-element `Q4_K`/`Q5_K` sub-block across 4 weight rows ×
/// `n_pairs` packed token pairs via `smmla` with exact IEEE-754
/// `dx.mul_add(d_sc * dot - dm_m * bsum, total)` arithmetic.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
#[inline]
unsafe fn smmla_4rows_block32_k4_accum<const PAIRS: usize>(
    a01: [std::arch::aarch64::int8x16_t; 4],
    a23: [std::arch::aarch64::int8x16_t; 4],
    dsc_01: std::arch::aarch64::float32x4_t,
    dsc_23: std::arch::aarch64::float32x4_t,
    dmm_01: std::arch::aarch64::float32x4_t,
    dmm_23: std::arch::aarch64::float32x4_t,
    q_block: *const i8,
    s_block: *const f32,
    b_block: *const f32,
    dyn_pairs: usize,
    totals_01: &mut [std::arch::aarch64::float32x4_t; MAX_I8MM_PAIRS],
    totals_23: &mut [std::arch::aarch64::float32x4_t; MAX_I8MM_PAIRS],
) {
    use std::arch::aarch64::*;
    let n_pairs = if PAIRS == 0 { dyn_pairs } else { PAIRS };
    let zero = vdupq_n_s32(0);
    let mut p = 0usize;
    while p + 2 <= n_pairs {
        let qa = q_block.add(p * 64);
        let qb = qa.add(64);
        let mut acc01_a = zero;
        let mut acc23_a = zero;
        let mut acc01_b = zero;
        let mut acc23_b = zero;

        let ba0 = vld1q_s8(qa);
        let bb0 = vld1q_s8(qb);
        acc01_a = neon_smmla_s32(acc01_a, a01[0], ba0);
        acc23_a = neon_smmla_s32(acc23_a, a23[0], ba0);
        acc01_b = neon_smmla_s32(acc01_b, a01[0], bb0);
        acc23_b = neon_smmla_s32(acc23_b, a23[0], bb0);

        let ba1 = vld1q_s8(qa.add(16));
        let bb1 = vld1q_s8(qb.add(16));
        acc01_a = neon_smmla_s32(acc01_a, a01[1], ba1);
        acc23_a = neon_smmla_s32(acc23_a, a23[1], ba1);
        acc01_b = neon_smmla_s32(acc01_b, a01[1], bb1);
        acc23_b = neon_smmla_s32(acc23_b, a23[1], bb1);

        let ba2 = vld1q_s8(qa.add(32));
        let bb2 = vld1q_s8(qb.add(32));
        acc01_a = neon_smmla_s32(acc01_a, a01[2], ba2);
        acc23_a = neon_smmla_s32(acc23_a, a23[2], ba2);
        acc01_b = neon_smmla_s32(acc01_b, a01[2], bb2);
        acc23_b = neon_smmla_s32(acc23_b, a23[2], bb2);

        let ba3 = vld1q_s8(qa.add(48));
        let bb3 = vld1q_s8(qb.add(48));
        acc01_a = neon_smmla_s32(acc01_a, a01[3], ba3);
        acc23_a = neon_smmla_s32(acc23_a, a23[3], ba3);
        acc01_b = neon_smmla_s32(acc01_b, a01[3], bb3);
        acc23_b = neon_smmla_s32(acc23_b, a23[3], bb3);

        let sa = vld1_f32(s_block.add(p * 2));
        let sb = vld1_f32(s_block.add((p + 1) * 2));
        let dx_a = vcombine_f32(sa, sa);
        let dx_b = vcombine_f32(sb, sb);
        let bsa = vld1_f32(b_block.add(p * 2));
        let bsb = vld1_f32(b_block.add((p + 1) * 2));
        let bs_a = vcombine_f32(bsa, bsa);
        let bs_b = vcombine_f32(bsb, bsb);

        totals_01[p] = vfmaq_f32(
            totals_01[p],
            dx_a,
            vsubq_f32(
                vmulq_f32(dsc_01, vcvtq_f32_s32(acc01_a)),
                vmulq_f32(dmm_01, bs_a),
            ),
        );
        totals_23[p] = vfmaq_f32(
            totals_23[p],
            dx_a,
            vsubq_f32(
                vmulq_f32(dsc_23, vcvtq_f32_s32(acc23_a)),
                vmulq_f32(dmm_23, bs_a),
            ),
        );
        totals_01[p + 1] = vfmaq_f32(
            totals_01[p + 1],
            dx_b,
            vsubq_f32(
                vmulq_f32(dsc_01, vcvtq_f32_s32(acc01_b)),
                vmulq_f32(dmm_01, bs_b),
            ),
        );
        totals_23[p + 1] = vfmaq_f32(
            totals_23[p + 1],
            dx_b,
            vsubq_f32(
                vmulq_f32(dsc_23, vcvtq_f32_s32(acc23_b)),
                vmulq_f32(dmm_23, bs_b),
            ),
        );
        p += 2;
    }
    if p < n_pairs {
        let qa = q_block.add(p * 64);
        let mut acc01 = zero;
        let mut acc23 = zero;

        let b0 = vld1q_s8(qa);
        acc01 = neon_smmla_s32(acc01, a01[0], b0);
        acc23 = neon_smmla_s32(acc23, a23[0], b0);
        let b1 = vld1q_s8(qa.add(16));
        acc01 = neon_smmla_s32(acc01, a01[1], b1);
        acc23 = neon_smmla_s32(acc23, a23[1], b1);
        let b2 = vld1q_s8(qa.add(32));
        acc01 = neon_smmla_s32(acc01, a01[2], b2);
        acc23 = neon_smmla_s32(acc23, a23[2], b2);
        let b3 = vld1q_s8(qa.add(48));
        acc01 = neon_smmla_s32(acc01, a01[3], b3);
        acc23 = neon_smmla_s32(acc23, a23[3], b3);

        let sa = vld1_f32(s_block.add(p * 2));
        let dx_a = vcombine_f32(sa, sa);
        let bsa = vld1_f32(b_block.add(p * 2));
        let bs_a = vcombine_f32(bsa, bsa);
        totals_01[p] = vfmaq_f32(
            totals_01[p],
            dx_a,
            vsubq_f32(
                vmulq_f32(dsc_01, vcvtq_f32_s32(acc01)),
                vmulq_f32(dmm_01, bs_a),
            ),
        );
        totals_23[p] = vfmaq_f32(
            totals_23[p],
            dx_a,
            vsubq_f32(
                vmulq_f32(dsc_23, vcvtq_f32_s32(acc23)),
                vmulq_f32(dmm_23, bs_a),
            ),
        );
    }
}

/// Accumulate one 32-element `Q6_K`/`Q3_K` group (two 16-element sub-groups with
/// distinct `i8` sub-scales `sc_lo`, `sc_hi`) across 4 weight rows × `n_pairs`
/// packed token pairs via `smmla`, matching exact IEEE-754 `(d * dx).mul_add(g_sum, total)`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
#[inline]
unsafe fn smmla_4rows_q6k_group32_accum<const PAIRS: usize>(
    a01: [std::arch::aarch64::int8x16_t; 4],
    a23: [std::arch::aarch64::int8x16_t; 4],
    sc_lo_01: std::arch::aarch64::int32x4_t,
    sc_lo_23: std::arch::aarch64::int32x4_t,
    sc_hi_01: std::arch::aarch64::int32x4_t,
    sc_hi_23: std::arch::aarch64::int32x4_t,
    d_01: std::arch::aarch64::float32x4_t,
    d_23: std::arch::aarch64::float32x4_t,
    q_block: *const i8,
    s_block: *const f32,
    dyn_pairs: usize,
    totals_01: &mut [std::arch::aarch64::float32x4_t; MAX_I8MM_PAIRS],
    totals_23: &mut [std::arch::aarch64::float32x4_t; MAX_I8MM_PAIRS],
) {
    use std::arch::aarch64::*;
    let n_pairs = if PAIRS == 0 { dyn_pairs } else { PAIRS };
    let zero = vdupq_n_s32(0);
    let mut p = 0usize;
    while p + 2 <= n_pairs {
        let qa = q_block.add(p * 64);
        let qb = qa.add(64);

        let ba0 = vld1q_s8(qa);
        let bb0 = vld1q_s8(qb);
        let lo01_a = neon_smmla_s32(zero, a01[0], ba0);
        let lo23_a = neon_smmla_s32(zero, a23[0], ba0);
        let lo01_b = neon_smmla_s32(zero, a01[0], bb0);
        let lo23_b = neon_smmla_s32(zero, a23[0], bb0);

        let ba1 = vld1q_s8(qa.add(16));
        let bb1 = vld1q_s8(qb.add(16));
        let lo01_a = neon_smmla_s32(lo01_a, a01[1], ba1);
        let lo23_a = neon_smmla_s32(lo23_a, a23[1], ba1);
        let lo01_b = neon_smmla_s32(lo01_b, a01[1], bb1);
        let lo23_b = neon_smmla_s32(lo23_b, a23[1], bb1);

        let ba2 = vld1q_s8(qa.add(32));
        let bb2 = vld1q_s8(qb.add(32));
        let hi01_a = neon_smmla_s32(zero, a01[2], ba2);
        let hi23_a = neon_smmla_s32(zero, a23[2], ba2);
        let hi01_b = neon_smmla_s32(zero, a01[2], bb2);
        let hi23_b = neon_smmla_s32(zero, a23[2], bb2);

        let ba3 = vld1q_s8(qa.add(48));
        let bb3 = vld1q_s8(qb.add(48));
        let hi01_a = neon_smmla_s32(hi01_a, a01[3], ba3);
        let hi23_a = neon_smmla_s32(hi23_a, a23[3], ba3);
        let hi01_b = neon_smmla_s32(hi01_b, a01[3], bb3);
        let hi23_b = neon_smmla_s32(hi23_b, a23[3], bb3);

        let gs01_a = vmlaq_s32(vmulq_s32(lo01_a, sc_lo_01), hi01_a, sc_hi_01);
        let gs23_a = vmlaq_s32(vmulq_s32(lo23_a, sc_lo_23), hi23_a, sc_hi_23);
        let gs01_b = vmlaq_s32(vmulq_s32(lo01_b, sc_lo_01), hi01_b, sc_hi_01);
        let gs23_b = vmlaq_s32(vmulq_s32(lo23_b, sc_lo_23), hi23_b, sc_hi_23);

        let sa = vld1_f32(s_block.add(p * 2));
        let sb = vld1_f32(s_block.add((p + 1) * 2));
        let dx_a = vcombine_f32(sa, sa);
        let dx_b = vcombine_f32(sb, sb);

        totals_01[p] = vfmaq_f32(totals_01[p], vmulq_f32(d_01, dx_a), vcvtq_f32_s32(gs01_a));
        totals_23[p] = vfmaq_f32(totals_23[p], vmulq_f32(d_23, dx_a), vcvtq_f32_s32(gs23_a));
        totals_01[p + 1] = vfmaq_f32(
            totals_01[p + 1],
            vmulq_f32(d_01, dx_b),
            vcvtq_f32_s32(gs01_b),
        );
        totals_23[p + 1] = vfmaq_f32(
            totals_23[p + 1],
            vmulq_f32(d_23, dx_b),
            vcvtq_f32_s32(gs23_b),
        );
        p += 2;
    }
    if p < n_pairs {
        let qa = q_block.add(p * 64);
        let b0 = vld1q_s8(qa);
        let lo01 = neon_smmla_s32(zero, a01[0], b0);
        let lo23 = neon_smmla_s32(zero, a23[0], b0);
        let b1 = vld1q_s8(qa.add(16));
        let lo01 = neon_smmla_s32(lo01, a01[1], b1);
        let lo23 = neon_smmla_s32(lo23, a23[1], b1);

        let b2 = vld1q_s8(qa.add(32));
        let hi01 = neon_smmla_s32(zero, a01[2], b2);
        let hi23 = neon_smmla_s32(zero, a23[2], b2);
        let b3 = vld1q_s8(qa.add(48));
        let hi01 = neon_smmla_s32(hi01, a01[3], b3);
        let hi23 = neon_smmla_s32(hi23, a23[3], b3);

        let gs01 = vmlaq_s32(vmulq_s32(lo01, sc_lo_01), hi01, sc_hi_01);
        let gs23 = vmlaq_s32(vmulq_s32(lo23, sc_lo_23), hi23, sc_hi_23);

        let sa = vld1_f32(s_block.add(p * 2));
        let dx_a = vcombine_f32(sa, sa);
        totals_01[p] = vfmaq_f32(totals_01[p], vmulq_f32(d_01, dx_a), vcvtq_f32_s32(gs01));
        totals_23[p] = vfmaq_f32(totals_23[p], vmulq_f32(d_23, dx_a), vcvtq_f32_s32(gs23));
    }
}

/// Accumulate one 32-element `Q2_K` group (two 16-element sub-groups with
/// distinct 4-bit scales `sc_lo`/`sc_hi` and 4-bit mins `mn_lo`/`mn_hi`) across
/// 4 weight rows × `n_pairs` packed token pairs via `smmla`, matching exact
/// IEEE-754 `dx.mul_add(d * sum_sc - dmin * sum_mn, total)`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
#[inline]
unsafe fn smmla_4rows_q2k_group32_accum<const PAIRS: usize>(
    a01: [std::arch::aarch64::int8x16_t; 4],
    a23: [std::arch::aarch64::int8x16_t; 4],
    sc_lo_01: std::arch::aarch64::int32x4_t,
    sc_lo_23: std::arch::aarch64::int32x4_t,
    sc_hi_01: std::arch::aarch64::int32x4_t,
    sc_hi_23: std::arch::aarch64::int32x4_t,
    mn_lo_01: std::arch::aarch64::int32x4_t,
    mn_lo_23: std::arch::aarch64::int32x4_t,
    mn_hi_01: std::arch::aarch64::int32x4_t,
    mn_hi_23: std::arch::aarch64::int32x4_t,
    d_01: std::arch::aarch64::float32x4_t,
    d_23: std::arch::aarch64::float32x4_t,
    dmin_01: std::arch::aarch64::float32x4_t,
    dmin_23: std::arch::aarch64::float32x4_t,
    q_block: *const i8,
    s_block: *const f32,
    b16_block: *const i32,
    dyn_pairs: usize,
    totals_01: &mut [std::arch::aarch64::float32x4_t; MAX_I8MM_PAIRS],
    totals_23: &mut [std::arch::aarch64::float32x4_t; MAX_I8MM_PAIRS],
) {
    use std::arch::aarch64::*;
    let n_pairs = if PAIRS == 0 { dyn_pairs } else { PAIRS };
    let zero = vdupq_n_s32(0);
    let mut p = 0usize;
    while p + 2 <= n_pairs {
        let qa = q_block.add(p * 64);
        let qb = qa.add(64);

        let ba0 = vld1q_s8(qa);
        let bb0 = vld1q_s8(qb);
        let lo01_a = neon_smmla_s32(zero, a01[0], ba0);
        let lo23_a = neon_smmla_s32(zero, a23[0], ba0);
        let lo01_b = neon_smmla_s32(zero, a01[0], bb0);
        let lo23_b = neon_smmla_s32(zero, a23[0], bb0);

        let ba1 = vld1q_s8(qa.add(16));
        let bb1 = vld1q_s8(qb.add(16));
        let lo01_a = neon_smmla_s32(lo01_a, a01[1], ba1);
        let lo23_a = neon_smmla_s32(lo23_a, a23[1], ba1);
        let lo01_b = neon_smmla_s32(lo01_b, a01[1], bb1);
        let lo23_b = neon_smmla_s32(lo23_b, a23[1], bb1);

        let ba2 = vld1q_s8(qa.add(32));
        let bb2 = vld1q_s8(qb.add(32));
        let hi01_a = neon_smmla_s32(zero, a01[2], ba2);
        let hi23_a = neon_smmla_s32(zero, a23[2], ba2);
        let hi01_b = neon_smmla_s32(zero, a01[2], bb2);
        let hi23_b = neon_smmla_s32(zero, a23[2], bb2);

        let ba3 = vld1q_s8(qa.add(48));
        let bb3 = vld1q_s8(qb.add(48));
        let hi01_a = neon_smmla_s32(hi01_a, a01[3], ba3);
        let hi23_a = neon_smmla_s32(hi23_a, a23[3], ba3);
        let hi01_b = neon_smmla_s32(hi01_b, a01[3], bb3);
        let hi23_b = neon_smmla_s32(hi23_b, a23[3], bb3);

        let sc01_a = vmlaq_s32(vmulq_s32(lo01_a, sc_lo_01), hi01_a, sc_hi_01);
        let sc23_a = vmlaq_s32(vmulq_s32(lo23_a, sc_lo_23), hi23_a, sc_hi_23);
        let sc01_b = vmlaq_s32(vmulq_s32(lo01_b, sc_lo_01), hi01_b, sc_hi_01);
        let sc23_b = vmlaq_s32(vmulq_s32(lo23_b, sc_lo_23), hi23_b, sc_hi_23);

        let b16_a = vld1q_s32(b16_block.add(p * 4));
        let b16_b = vld1q_s32(b16_block.add((p + 1) * 4));
        let bs0_a = vcombine_s32(vget_low_s32(b16_a), vget_low_s32(b16_a));
        let bs1_a = vcombine_s32(vget_high_s32(b16_a), vget_high_s32(b16_a));
        let bs0_b = vcombine_s32(vget_low_s32(b16_b), vget_low_s32(b16_b));
        let bs1_b = vcombine_s32(vget_high_s32(b16_b), vget_high_s32(b16_b));

        let mn01_a = vmlaq_s32(vmulq_s32(bs0_a, mn_lo_01), bs1_a, mn_hi_01);
        let mn23_a = vmlaq_s32(vmulq_s32(bs0_a, mn_lo_23), bs1_a, mn_hi_23);
        let mn01_b = vmlaq_s32(vmulq_s32(bs0_b, mn_lo_01), bs1_b, mn_hi_01);
        let mn23_b = vmlaq_s32(vmulq_s32(bs0_b, mn_lo_23), bs1_b, mn_hi_23);

        let sa = vld1_f32(s_block.add(p * 2));
        let sb = vld1_f32(s_block.add((p + 1) * 2));
        let dx_a = vcombine_f32(sa, sa);
        let dx_b = vcombine_f32(sb, sb);

        totals_01[p] = vfmaq_f32(
            totals_01[p],
            dx_a,
            vsubq_f32(
                vmulq_f32(d_01, vcvtq_f32_s32(sc01_a)),
                vmulq_f32(dmin_01, vcvtq_f32_s32(mn01_a)),
            ),
        );
        totals_23[p] = vfmaq_f32(
            totals_23[p],
            dx_a,
            vsubq_f32(
                vmulq_f32(d_23, vcvtq_f32_s32(sc23_a)),
                vmulq_f32(dmin_23, vcvtq_f32_s32(mn23_a)),
            ),
        );
        totals_01[p + 1] = vfmaq_f32(
            totals_01[p + 1],
            dx_b,
            vsubq_f32(
                vmulq_f32(d_01, vcvtq_f32_s32(sc01_b)),
                vmulq_f32(dmin_01, vcvtq_f32_s32(mn01_b)),
            ),
        );
        totals_23[p + 1] = vfmaq_f32(
            totals_23[p + 1],
            dx_b,
            vsubq_f32(
                vmulq_f32(d_23, vcvtq_f32_s32(sc23_b)),
                vmulq_f32(dmin_23, vcvtq_f32_s32(mn23_b)),
            ),
        );
        p += 2;
    }
    if p < n_pairs {
        let qa = q_block.add(p * 64);
        let b0 = vld1q_s8(qa);
        let lo01 = neon_smmla_s32(zero, a01[0], b0);
        let lo23 = neon_smmla_s32(zero, a23[0], b0);
        let b1 = vld1q_s8(qa.add(16));
        let lo01 = neon_smmla_s32(lo01, a01[1], b1);
        let lo23 = neon_smmla_s32(lo23, a23[1], b1);

        let b2 = vld1q_s8(qa.add(32));
        let hi01 = neon_smmla_s32(zero, a01[2], b2);
        let hi23 = neon_smmla_s32(zero, a23[2], b2);
        let b3 = vld1q_s8(qa.add(48));
        let hi01 = neon_smmla_s32(hi01, a01[3], b3);
        let hi23 = neon_smmla_s32(hi23, a23[3], b3);

        let sc01 = vmlaq_s32(vmulq_s32(lo01, sc_lo_01), hi01, sc_hi_01);
        let sc23 = vmlaq_s32(vmulq_s32(lo23, sc_lo_23), hi23, sc_hi_23);

        let b16_a = vld1q_s32(b16_block.add(p * 4));
        let bs0_a = vcombine_s32(vget_low_s32(b16_a), vget_low_s32(b16_a));
        let bs1_a = vcombine_s32(vget_high_s32(b16_a), vget_high_s32(b16_a));
        let mn01 = vmlaq_s32(vmulq_s32(bs0_a, mn_lo_01), bs1_a, mn_hi_01);
        let mn23 = vmlaq_s32(vmulq_s32(bs0_a, mn_lo_23), bs1_a, mn_hi_23);

        let sa = vld1_f32(s_block.add(p * 2));
        let dx_a = vcombine_f32(sa, sa);
        totals_01[p] = vfmaq_f32(
            totals_01[p],
            dx_a,
            vsubq_f32(
                vmulq_f32(d_01, vcvtq_f32_s32(sc01)),
                vmulq_f32(dmin_01, vcvtq_f32_s32(mn01)),
            ),
        );
        totals_23[p] = vfmaq_f32(
            totals_23[p],
            dx_a,
            vsubq_f32(
                vmulq_f32(d_23, vcvtq_f32_s32(sc23)),
                vmulq_f32(dmin_23, vcvtq_f32_s32(mn23)),
            ),
        );
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_iq4_xs_q8_0_neon_i8mm<const PAIRS: usize>(
    w_4rows: &[u8],
    row_bytes: usize,
    packed: &PackedI8mmTile,
    b_len: usize,
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let n_pairs = if PAIRS == 0 { packed.n_pairs } else { PAIRS };
    let q_base = packed.quants.as_ptr();
    let s_base = packed.scales.as_ptr();
    let mut totals_01 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mut totals_23 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_IQ4_XS;
        let mut ds = [0.0f32; 4];
        let mut shs = [0u16; 4];
        let mut sls = [0u32; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            shs[r] = u16::from_le_bytes([*rp.add(2), *rp.add(3)]);
            sls[r] = u32::from_le_bytes([*rp.add(4), *rp.add(5), *rp.add(6), *rp.add(7)]);
        }

        for ib in 0..8 {
            let qs_off = blk_off + 8 + ib * 16;
            let sh_shift = 2 * ib;
            let sl_shift = 4 * ib;
            let mut dl = [0.0f32; 4];
            let mut w_lo = [vdupq_n_s8(0); 4];
            let mut w_hi = [vdupq_n_s8(0); 4];
            for r in 0..4 {
                let ls =
                    ((sls[r] >> sl_shift) & 0x0f) | ((u32::from((shs[r] >> sh_shift) & 3)) << 4);
                dl[r] = ds[r] * ((ls as i32) - 32) as f32;
                let raw = vld1q_u8(rows[r].add(qs_off));
                w_lo[r] = vqtbl1q_s8(lut, vandq_u8(raw, mask));
                w_hi[r] = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
            }
            let a01 = pack_i8mm_2rows_32(w_lo[0], w_hi[0], w_lo[1], w_hi[1]);
            let a23 = pack_i8mm_2rows_32(w_lo[2], w_hi[2], w_lo[3], w_hi[3]);
            let dl_01 = vcombine_f32(vdup_n_f32(dl[0]), vdup_n_f32(dl[1]));
            let dl_23 = vcombine_f32(vdup_n_f32(dl[2]), vdup_n_f32(dl[3]));
            let ab = b * 8 + ib;
            smmla_4rows_block32_accum::<PAIRS, true>(
                a01,
                a23,
                dl_01,
                dl_23,
                q_base.add(ab * n_pairs * 64),
                s_base.add(ab * n_pairs * 2),
                n_pairs,
                &mut totals_01,
                &mut totals_23,
            );
        }
    }
    store_4rows_i8mm_totals::<PAIRS>(&totals_01, &totals_23, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_iq3_s_q8_0_neon_i8mm<const PAIRS: usize>(
    w_4rows: &[u8],
    row_bytes: usize,
    packed: &PackedI8mmTile,
    b_len: usize,
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let n_pairs = if PAIRS == 0 { packed.n_pairs } else { PAIRS };
    let q_base = packed.quants.as_ptr();
    let s_base = packed.scales.as_ptr();
    let mut totals_01 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mut totals_23 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let bit_mask = vld1q_u8(IQ3S_SIGN_BIT_MASK.as_ptr());

    for b in 0..n_blocks {
        let blk_off = b * BYTES_IQ3_S;
        let mut ds = [0.0f32; 4];
        let mut scs = [0u32; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            scs[r] = u32::from_le_bytes([*rp.add(106), *rp.add(107), *rp.add(108), *rp.add(109)]);
        }

        for ib32 in 0..8 {
            let sc_shift = 4 * ib32;
            let mut db = [0.0f32; 4];
            let mut w_lo = [vdupq_n_s8(0); 4];
            let mut w_hi = [vdupq_n_s8(0); 4];
            for r in 0..4 {
                let nib = ((scs[r] >> sc_shift) & 0x0f) as u8;
                db[r] = ds[r] * f32::from(1 + 2 * nib);
                let (lo, hi) = unpack_iq3_s_sub32_neon(rows[r].add(blk_off), ib32, bit_mask);
                w_lo[r] = lo;
                w_hi[r] = hi;
            }
            let a01 = pack_i8mm_2rows_32(w_lo[0], w_hi[0], w_lo[1], w_hi[1]);
            let a23 = pack_i8mm_2rows_32(w_lo[2], w_hi[2], w_lo[3], w_hi[3]);
            let db_01 = vcombine_f32(vdup_n_f32(db[0]), vdup_n_f32(db[1]));
            let db_23 = vcombine_f32(vdup_n_f32(db[2]), vdup_n_f32(db[3]));
            let ab = b * 8 + ib32;
            smmla_4rows_block32_accum::<PAIRS, true>(
                a01,
                a23,
                db_01,
                db_23,
                q_base.add(ab * n_pairs * 64),
                s_base.add(ab * n_pairs * 2),
                n_pairs,
                &mut totals_01,
                &mut totals_23,
            );
        }
    }
    store_4rows_i8mm_totals::<PAIRS>(&totals_01, &totals_23, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q8_0_q8_0_neon_i8mm<const PAIRS: usize>(
    w_4rows: &[u8],
    row_bytes: usize,
    packed: &PackedI8mmTile,
    b_len: usize,
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let n_pairs = if PAIRS == 0 { packed.n_pairs } else { PAIRS };
    let q_base = packed.quants.as_ptr();
    let s_base = packed.scales.as_ptr();
    let mut totals_01 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mut totals_23 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];

    for b in 0..n_blocks {
        let off = b * BYTES_Q8_0;
        let mut dw = [0.0f32; 4];
        let mut w_lo = [vdupq_n_s8(0); 4];
        let mut w_hi = [vdupq_n_s8(0); 4];
        for r in 0..4 {
            let rp = rows[r].add(off);
            dw[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let qs = rp.add(2) as *const i8;
            w_lo[r] = vld1q_s8(qs);
            w_hi[r] = vld1q_s8(qs.add(16));
        }
        let a01 = pack_i8mm_2rows_32(w_lo[0], w_hi[0], w_lo[1], w_hi[1]);
        let a23 = pack_i8mm_2rows_32(w_lo[2], w_hi[2], w_lo[3], w_hi[3]);
        let dl_01 = vcombine_f32(vdup_n_f32(dw[0]), vdup_n_f32(dw[1]));
        let dl_23 = vcombine_f32(vdup_n_f32(dw[2]), vdup_n_f32(dw[3]));
        smmla_4rows_block32_accum::<PAIRS, false>(
            a01,
            a23,
            dl_01,
            dl_23,
            q_base.add(b * n_pairs * 64),
            s_base.add(b * n_pairs * 2),
            n_pairs,
            &mut totals_01,
            &mut totals_23,
        );
    }
    store_4rows_i8mm_totals::<PAIRS>(&totals_01, &totals_23, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q4_0_q8_0_neon_i8mm<const PAIRS: usize>(
    w_4rows: &[u8],
    row_bytes: usize,
    packed: &PackedI8mmTile,
    b_len: usize,
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let n_pairs = if PAIRS == 0 { packed.n_pairs } else { PAIRS };
    let q_base = packed.quants.as_ptr();
    let s_base = packed.scales.as_ptr();
    let mut totals_01 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mut totals_23 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mask = vdupq_n_u8(0x0f);
    let eight = vdupq_n_s8(8);

    for b in 0..n_blocks {
        let off = b * BYTES_Q4_0;
        let mut dw = [0.0f32; 4];
        let mut w_lo = [vdupq_n_s8(0); 4];
        let mut w_hi = [vdupq_n_s8(0); 4];
        for r in 0..4 {
            let rp = rows[r].add(off);
            dw[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let raw = vld1q_u8(rp.add(2));
            w_lo[r] = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask)), eight);
            w_hi[r] = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight);
        }
        let a01 = pack_i8mm_2rows_32(w_lo[0], w_hi[0], w_lo[1], w_hi[1]);
        let a23 = pack_i8mm_2rows_32(w_lo[2], w_hi[2], w_lo[3], w_hi[3]);
        let dl_01 = vcombine_f32(vdup_n_f32(dw[0]), vdup_n_f32(dw[1]));
        let dl_23 = vcombine_f32(vdup_n_f32(dw[2]), vdup_n_f32(dw[3]));
        smmla_4rows_block32_accum::<PAIRS, false>(
            a01,
            a23,
            dl_01,
            dl_23,
            q_base.add(b * n_pairs * 64),
            s_base.add(b * n_pairs * 2),
            n_pairs,
            &mut totals_01,
            &mut totals_23,
        );
    }
    store_4rows_i8mm_totals::<PAIRS>(&totals_01, &totals_23, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_iq4_nl_q8_0_neon_i8mm<const PAIRS: usize>(
    w_4rows: &[u8],
    row_bytes: usize,
    packed: &PackedI8mmTile,
    b_len: usize,
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let n_pairs = if PAIRS == 0 { packed.n_pairs } else { PAIRS };
    let q_base = packed.quants.as_ptr();
    let s_base = packed.scales.as_ptr();
    let mut totals_01 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mut totals_23 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let off = b * BYTES_IQ4_NL;
        let mut dw = [0.0f32; 4];
        let mut w_lo = [vdupq_n_s8(0); 4];
        let mut w_hi = [vdupq_n_s8(0); 4];
        for r in 0..4 {
            let rp = rows[r].add(off);
            dw[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let raw = vld1q_u8(rp.add(2));
            w_lo[r] = vqtbl1q_s8(lut, vandq_u8(raw, mask));
            w_hi[r] = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
        }
        let a01 = pack_i8mm_2rows_32(w_lo[0], w_hi[0], w_lo[1], w_hi[1]);
        let a23 = pack_i8mm_2rows_32(w_lo[2], w_hi[2], w_lo[3], w_hi[3]);
        let dl_01 = vcombine_f32(vdup_n_f32(dw[0]), vdup_n_f32(dw[1]));
        let dl_23 = vcombine_f32(vdup_n_f32(dw[2]), vdup_n_f32(dw[3]));
        smmla_4rows_block32_accum::<PAIRS, false>(
            a01,
            a23,
            dl_01,
            dl_23,
            q_base.add(b * n_pairs * 64),
            s_base.add(b * n_pairs * 2),
            n_pairs,
            &mut totals_01,
            &mut totals_23,
        );
    }
    store_4rows_i8mm_totals::<PAIRS>(&totals_01, &totals_23, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q4_k_q8_0_neon_i8mm<const PAIRS: usize>(
    w_4rows: &[u8],
    row_bytes: usize,
    packed: &PackedI8mmTile,
    b_len: usize,
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let n_pairs = if PAIRS == 0 { packed.n_pairs } else { PAIRS };
    let q_base = packed.quants.as_ptr();
    let s_base = packed.scales.as_ptr();
    let b_base = packed.bsums_f32.as_ptr();
    let mut totals_01 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mut totals_23 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q4_K;
        let mut ds = [0.0f32; 4];
        let mut dmins = [0.0f32; 4];
        let mut scs = [[0u8; 8]; 4];
        let mut mins = [[0u8; 8]; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            dmins[r] = f16_to_f32(u16::from_le_bytes([*rp.add(2), *rp.add(3)]));
            let (sc, mn) = unpack_k4_scales_mins(core::slice::from_raw_parts(rp.add(4), 12));
            scs[r] = sc;
            mins[r] = mn;
        }

        for chunk in 0..4 {
            let is = chunk * 2;
            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let qp_off = blk_off + 16 + chunk * 32;

            let mut lo0 = [vdupq_n_s8(0); 4];
            let mut lo1 = [vdupq_n_s8(0); 4];
            let mut hi0 = [vdupq_n_s8(0); 4];
            let mut hi1 = [vdupq_n_s8(0); 4];
            for r in 0..4 {
                let qp = rows[r].add(qp_off);
                let raw0 = vld1q_u8(qp);
                let raw1 = vld1q_u8(qp.add(16));
                lo0[r] = vreinterpretq_s8_u8(vandq_u8(raw0, mask));
                lo1[r] = vreinterpretq_s8_u8(vandq_u8(raw1, mask));
                hi0[r] = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0));
                hi1[r] = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1));
            }

            // Sub-block `is` (low nibbles -> ab0).
            let a01_lo = pack_i8mm_2rows_32(lo0[0], lo1[0], lo0[1], lo1[1]);
            let a23_lo = pack_i8mm_2rows_32(lo0[2], lo1[2], lo0[3], lo1[3]);
            let dsc1_01 = vcombine_f32(
                vdup_n_f32(ds[0] * f32::from(scs[0][is])),
                vdup_n_f32(ds[1] * f32::from(scs[1][is])),
            );
            let dsc1_23 = vcombine_f32(
                vdup_n_f32(ds[2] * f32::from(scs[2][is])),
                vdup_n_f32(ds[3] * f32::from(scs[3][is])),
            );
            let dmm1_01 = vcombine_f32(
                vdup_n_f32(dmins[0] * f32::from(mins[0][is])),
                vdup_n_f32(dmins[1] * f32::from(mins[1][is])),
            );
            let dmm1_23 = vcombine_f32(
                vdup_n_f32(dmins[2] * f32::from(mins[2][is])),
                vdup_n_f32(dmins[3] * f32::from(mins[3][is])),
            );
            smmla_4rows_block32_k4_accum::<PAIRS>(
                a01_lo,
                a23_lo,
                dsc1_01,
                dsc1_23,
                dmm1_01,
                dmm1_23,
                q_base.add(ab0 * n_pairs * 64),
                s_base.add(ab0 * n_pairs * 2),
                b_base.add(ab0 * n_pairs * 2),
                n_pairs,
                &mut totals_01,
                &mut totals_23,
            );

            // Sub-block `is + 1` (high nibbles -> ab1).
            let a01_hi = pack_i8mm_2rows_32(hi0[0], hi1[0], hi0[1], hi1[1]);
            let a23_hi = pack_i8mm_2rows_32(hi0[2], hi1[2], hi0[3], hi1[3]);
            let dsc2_01 = vcombine_f32(
                vdup_n_f32(ds[0] * f32::from(scs[0][is + 1])),
                vdup_n_f32(ds[1] * f32::from(scs[1][is + 1])),
            );
            let dsc2_23 = vcombine_f32(
                vdup_n_f32(ds[2] * f32::from(scs[2][is + 1])),
                vdup_n_f32(ds[3] * f32::from(scs[3][is + 1])),
            );
            let dmm2_01 = vcombine_f32(
                vdup_n_f32(dmins[0] * f32::from(mins[0][is + 1])),
                vdup_n_f32(dmins[1] * f32::from(mins[1][is + 1])),
            );
            let dmm2_23 = vcombine_f32(
                vdup_n_f32(dmins[2] * f32::from(mins[2][is + 1])),
                vdup_n_f32(dmins[3] * f32::from(mins[3][is + 1])),
            );
            smmla_4rows_block32_k4_accum::<PAIRS>(
                a01_hi,
                a23_hi,
                dsc2_01,
                dsc2_23,
                dmm2_01,
                dmm2_23,
                q_base.add(ab1 * n_pairs * 64),
                s_base.add(ab1 * n_pairs * 2),
                b_base.add(ab1 * n_pairs * 2),
                n_pairs,
                &mut totals_01,
                &mut totals_23,
            );
        }
    }
    store_4rows_i8mm_totals::<PAIRS>(&totals_01, &totals_23, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q5_k_q8_0_neon_i8mm<const PAIRS: usize>(
    w_4rows: &[u8],
    row_bytes: usize,
    packed: &PackedI8mmTile,
    b_len: usize,
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let n_pairs = if PAIRS == 0 { packed.n_pairs } else { PAIRS };
    let q_base = packed.quants.as_ptr();
    let s_base = packed.scales.as_ptr();
    let b_base = packed.bsums_f32.as_ptr();
    let mut totals_01 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mut totals_23 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mask0f = vdupq_n_u8(0x0f);
    let bit16 = vdupq_n_u8(16);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q5_K;
        let mut ds = [0.0f32; 4];
        let mut dmins = [0.0f32; 4];
        let mut scs = [[0u8; 8]; 4];
        let mut mins = [[0u8; 8]; 4];
        let mut qh0s = [vdupq_n_u8(0); 4];
        let mut qh1s = [vdupq_n_u8(0); 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            dmins[r] = f16_to_f32(u16::from_le_bytes([*rp.add(2), *rp.add(3)]));
            let (sc, mn) = unpack_k4_scales_mins(core::slice::from_raw_parts(rp.add(4), 12));
            scs[r] = sc;
            mins[r] = mn;
            qh0s[r] = vld1q_u8(rp.add(16));
            qh1s[r] = vld1q_u8(rp.add(32));
        }

        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = vdupq_n_u8(1u8 << (2 * chunk));
            let u2 = vdupq_n_u8(1u8 << (2 * chunk + 1));
            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let qp_off = blk_off + 48 + chunk * 32;

            let mut lo0 = [vdupq_n_s8(0); 4];
            let mut lo1 = [vdupq_n_s8(0); 4];
            let mut hi0 = [vdupq_n_s8(0); 4];
            let mut hi1 = [vdupq_n_s8(0); 4];
            for r in 0..4 {
                let qp = rows[r].add(qp_off);
                let raw0 = vld1q_u8(qp);
                let raw1 = vld1q_u8(qp.add(16));
                lo0[r] = vreinterpretq_s8_u8(vorrq_u8(
                    vandq_u8(raw0, mask0f),
                    vandq_u8(vtstq_u8(qh0s[r], u1), bit16),
                ));
                lo1[r] = vreinterpretq_s8_u8(vorrq_u8(
                    vandq_u8(raw1, mask0f),
                    vandq_u8(vtstq_u8(qh1s[r], u1), bit16),
                ));
                hi0[r] = vreinterpretq_s8_u8(vorrq_u8(
                    vshrq_n_u8::<4>(raw0),
                    vandq_u8(vtstq_u8(qh0s[r], u2), bit16),
                ));
                hi1[r] = vreinterpretq_s8_u8(vorrq_u8(
                    vshrq_n_u8::<4>(raw1),
                    vandq_u8(vtstq_u8(qh1s[r], u2), bit16),
                ));
            }

            let a01_lo = pack_i8mm_2rows_32(lo0[0], lo1[0], lo0[1], lo1[1]);
            let a23_lo = pack_i8mm_2rows_32(lo0[2], lo1[2], lo0[3], lo1[3]);
            let dsc1_01 = vcombine_f32(
                vdup_n_f32(ds[0] * f32::from(scs[0][is])),
                vdup_n_f32(ds[1] * f32::from(scs[1][is])),
            );
            let dsc1_23 = vcombine_f32(
                vdup_n_f32(ds[2] * f32::from(scs[2][is])),
                vdup_n_f32(ds[3] * f32::from(scs[3][is])),
            );
            let dmm1_01 = vcombine_f32(
                vdup_n_f32(dmins[0] * f32::from(mins[0][is])),
                vdup_n_f32(dmins[1] * f32::from(mins[1][is])),
            );
            let dmm1_23 = vcombine_f32(
                vdup_n_f32(dmins[2] * f32::from(mins[2][is])),
                vdup_n_f32(dmins[3] * f32::from(mins[3][is])),
            );
            smmla_4rows_block32_k4_accum::<PAIRS>(
                a01_lo,
                a23_lo,
                dsc1_01,
                dsc1_23,
                dmm1_01,
                dmm1_23,
                q_base.add(ab0 * n_pairs * 64),
                s_base.add(ab0 * n_pairs * 2),
                b_base.add(ab0 * n_pairs * 2),
                n_pairs,
                &mut totals_01,
                &mut totals_23,
            );

            let a01_hi = pack_i8mm_2rows_32(hi0[0], hi1[0], hi0[1], hi1[1]);
            let a23_hi = pack_i8mm_2rows_32(hi0[2], hi1[2], hi0[3], hi1[3]);
            let dsc2_01 = vcombine_f32(
                vdup_n_f32(ds[0] * f32::from(scs[0][is + 1])),
                vdup_n_f32(ds[1] * f32::from(scs[1][is + 1])),
            );
            let dsc2_23 = vcombine_f32(
                vdup_n_f32(ds[2] * f32::from(scs[2][is + 1])),
                vdup_n_f32(ds[3] * f32::from(scs[3][is + 1])),
            );
            let dmm2_01 = vcombine_f32(
                vdup_n_f32(dmins[0] * f32::from(mins[0][is + 1])),
                vdup_n_f32(dmins[1] * f32::from(mins[1][is + 1])),
            );
            let dmm2_23 = vcombine_f32(
                vdup_n_f32(dmins[2] * f32::from(mins[2][is + 1])),
                vdup_n_f32(dmins[3] * f32::from(mins[3][is + 1])),
            );
            smmla_4rows_block32_k4_accum::<PAIRS>(
                a01_hi,
                a23_hi,
                dsc2_01,
                dsc2_23,
                dmm2_01,
                dmm2_23,
                q_base.add(ab1 * n_pairs * 64),
                s_base.add(ab1 * n_pairs * 2),
                b_base.add(ab1 * n_pairs * 2),
                n_pairs,
                &mut totals_01,
                &mut totals_23,
            );
        }
    }
    store_4rows_i8mm_totals::<PAIRS>(&totals_01, &totals_23, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q6_k_q8_0_neon_i8mm<const PAIRS: usize>(
    w_4rows: &[u8],
    row_bytes: usize,
    packed: &PackedI8mmTile,
    b_len: usize,
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let n_pairs = if PAIRS == 0 { packed.n_pairs } else { PAIRS };
    let q_base = packed.quants.as_ptr();
    let s_base = packed.scales.as_ptr();
    let mut totals_01 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mut totals_23 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mask0f = vdupq_n_u8(0x0f);
    let mask03 = vdupq_n_u8(0x03);
    let c32 = vdupq_n_s8(32);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q6_K;
        let d0 = f16_to_f32(u16::from_le_bytes([
            *rows[0].add(blk_off + 208),
            *rows[0].add(blk_off + 209),
        ]));
        let d1 = f16_to_f32(u16::from_le_bytes([
            *rows[1].add(blk_off + 208),
            *rows[1].add(blk_off + 209),
        ]));
        let d2 = f16_to_f32(u16::from_le_bytes([
            *rows[2].add(blk_off + 208),
            *rows[2].add(blk_off + 209),
        ]));
        let d3 = f16_to_f32(u16::from_le_bytes([
            *rows[3].add(blk_off + 208),
            *rows[3].add(blk_off + 209),
        ]));
        let d_01 = vcombine_f32(vdup_n_f32(d0), vdup_n_f32(d1));
        let d_23 = vcombine_f32(vdup_n_f32(d2), vdup_n_f32(d3));

        for half in 0..2 {
            let base_ab = b * 8 + half * 4;
            let ql_off = blk_off + half * 64;
            let qh_off = blk_off + 128 + half * 32;
            let sc_off = blk_off + 192 + half * 8;

            let mut ql_00 = [vdupq_n_u8(0); 4];
            let mut ql_16 = [vdupq_n_u8(0); 4];
            let mut ql_32 = [vdupq_n_u8(0); 4];
            let mut ql_48 = [vdupq_n_u8(0); 4];
            let mut qh_00 = [vdupq_n_u8(0); 4];
            let mut qh_16 = [vdupq_n_u8(0); 4];
            let mut scs = [[0i32; 8]; 4];

            for r in 0..4 {
                let qlp = rows[r].add(ql_off);
                let qhp = rows[r].add(qh_off);
                let scp = rows[r].add(sc_off);
                ql_00[r] = vld1q_u8(qlp);
                ql_16[r] = vld1q_u8(qlp.add(16));
                ql_32[r] = vld1q_u8(qlp.add(32));
                ql_48[r] = vld1q_u8(qlp.add(48));
                qh_00[r] = vld1q_u8(qhp);
                qh_16[r] = vld1q_u8(qhp.add(16));
                for (k, sc) in scs[r].iter_mut().enumerate() {
                    *sc = i32::from(*scp.add(k) as i8);
                }
            }

            // Group 0 (`base_ab + 0`): `ql[0..32]` low nibbles + `qh` bits [1:0], scales `sc[0], sc[1]`.
            {
                let mut w_lo = [vdupq_n_s8(0); 4];
                let mut w_hi = [vdupq_n_s8(0); 4];
                for r in 0..4 {
                    w_lo[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vandq_u8(ql_00[r], mask0f),
                            vshlq_n_u8::<4>(vandq_u8(qh_00[r], mask03)),
                        )),
                        c32,
                    );
                    w_hi[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vandq_u8(ql_16[r], mask0f),
                            vshlq_n_u8::<4>(vandq_u8(qh_16[r], mask03)),
                        )),
                        c32,
                    );
                }
                let a01 = pack_i8mm_2rows_32(w_lo[0], w_hi[0], w_lo[1], w_hi[1]);
                let a23 = pack_i8mm_2rows_32(w_lo[2], w_hi[2], w_lo[3], w_hi[3]);
                let sc_lo_01 = vcombine_s32(vdup_n_s32(scs[0][0]), vdup_n_s32(scs[1][0]));
                let sc_lo_23 = vcombine_s32(vdup_n_s32(scs[2][0]), vdup_n_s32(scs[3][0]));
                let sc_hi_01 = vcombine_s32(vdup_n_s32(scs[0][1]), vdup_n_s32(scs[1][1]));
                let sc_hi_23 = vcombine_s32(vdup_n_s32(scs[2][1]), vdup_n_s32(scs[3][1]));
                let ab = base_ab;
                smmla_4rows_q6k_group32_accum::<PAIRS>(
                    a01,
                    a23,
                    sc_lo_01,
                    sc_lo_23,
                    sc_hi_01,
                    sc_hi_23,
                    d_01,
                    d_23,
                    q_base.add(ab * n_pairs * 64),
                    s_base.add(ab * n_pairs * 2),
                    n_pairs,
                    &mut totals_01,
                    &mut totals_23,
                );
            }

            // Group 1 (`base_ab + 1`): `ql[32..64]` low nibbles + `qh` bits [3:2], scales `sc[2], sc[3]`.
            {
                let mut w_lo = [vdupq_n_s8(0); 4];
                let mut w_hi = [vdupq_n_s8(0); 4];
                for r in 0..4 {
                    w_lo[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vandq_u8(ql_32[r], mask0f),
                            vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<2>(qh_00[r]), mask03)),
                        )),
                        c32,
                    );
                    w_hi[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vandq_u8(ql_48[r], mask0f),
                            vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<2>(qh_16[r]), mask03)),
                        )),
                        c32,
                    );
                }
                let a01 = pack_i8mm_2rows_32(w_lo[0], w_hi[0], w_lo[1], w_hi[1]);
                let a23 = pack_i8mm_2rows_32(w_lo[2], w_hi[2], w_lo[3], w_hi[3]);
                let sc_lo_01 = vcombine_s32(vdup_n_s32(scs[0][2]), vdup_n_s32(scs[1][2]));
                let sc_lo_23 = vcombine_s32(vdup_n_s32(scs[2][2]), vdup_n_s32(scs[3][2]));
                let sc_hi_01 = vcombine_s32(vdup_n_s32(scs[0][3]), vdup_n_s32(scs[1][3]));
                let sc_hi_23 = vcombine_s32(vdup_n_s32(scs[2][3]), vdup_n_s32(scs[3][3]));
                let ab = base_ab + 1;
                smmla_4rows_q6k_group32_accum::<PAIRS>(
                    a01,
                    a23,
                    sc_lo_01,
                    sc_lo_23,
                    sc_hi_01,
                    sc_hi_23,
                    d_01,
                    d_23,
                    q_base.add(ab * n_pairs * 64),
                    s_base.add(ab * n_pairs * 2),
                    n_pairs,
                    &mut totals_01,
                    &mut totals_23,
                );
            }

            // Group 2 (`base_ab + 2`): `ql[0..32]` high nibbles + `qh` bits [5:4], scales `sc[4], sc[5]`.
            {
                let mut w_lo = [vdupq_n_s8(0); 4];
                let mut w_hi = [vdupq_n_s8(0); 4];
                for r in 0..4 {
                    w_lo[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vshrq_n_u8::<4>(ql_00[r]),
                            vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<4>(qh_00[r]), mask03)),
                        )),
                        c32,
                    );
                    w_hi[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vshrq_n_u8::<4>(ql_16[r]),
                            vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<4>(qh_16[r]), mask03)),
                        )),
                        c32,
                    );
                }
                let a01 = pack_i8mm_2rows_32(w_lo[0], w_hi[0], w_lo[1], w_hi[1]);
                let a23 = pack_i8mm_2rows_32(w_lo[2], w_hi[2], w_lo[3], w_hi[3]);
                let sc_lo_01 = vcombine_s32(vdup_n_s32(scs[0][4]), vdup_n_s32(scs[1][4]));
                let sc_lo_23 = vcombine_s32(vdup_n_s32(scs[2][4]), vdup_n_s32(scs[3][4]));
                let sc_hi_01 = vcombine_s32(vdup_n_s32(scs[0][5]), vdup_n_s32(scs[1][5]));
                let sc_hi_23 = vcombine_s32(vdup_n_s32(scs[2][5]), vdup_n_s32(scs[3][5]));
                let ab = base_ab + 2;
                smmla_4rows_q6k_group32_accum::<PAIRS>(
                    a01,
                    a23,
                    sc_lo_01,
                    sc_lo_23,
                    sc_hi_01,
                    sc_hi_23,
                    d_01,
                    d_23,
                    q_base.add(ab * n_pairs * 64),
                    s_base.add(ab * n_pairs * 2),
                    n_pairs,
                    &mut totals_01,
                    &mut totals_23,
                );
            }

            // Group 3 (`base_ab + 3`): `ql[32..64]` high nibbles + `qh` bits [7:6], scales `sc[6], sc[7]`.
            {
                let mut w_lo = [vdupq_n_s8(0); 4];
                let mut w_hi = [vdupq_n_s8(0); 4];
                for r in 0..4 {
                    w_lo[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vshrq_n_u8::<4>(ql_32[r]),
                            vshlq_n_u8::<4>(vshrq_n_u8::<6>(qh_00[r])),
                        )),
                        c32,
                    );
                    w_hi[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vshrq_n_u8::<4>(ql_48[r]),
                            vshlq_n_u8::<4>(vshrq_n_u8::<6>(qh_16[r])),
                        )),
                        c32,
                    );
                }
                let a01 = pack_i8mm_2rows_32(w_lo[0], w_hi[0], w_lo[1], w_hi[1]);
                let a23 = pack_i8mm_2rows_32(w_lo[2], w_hi[2], w_lo[3], w_hi[3]);
                let sc_lo_01 = vcombine_s32(vdup_n_s32(scs[0][6]), vdup_n_s32(scs[1][6]));
                let sc_lo_23 = vcombine_s32(vdup_n_s32(scs[2][6]), vdup_n_s32(scs[3][6]));
                let sc_hi_01 = vcombine_s32(vdup_n_s32(scs[0][7]), vdup_n_s32(scs[1][7]));
                let sc_hi_23 = vcombine_s32(vdup_n_s32(scs[2][7]), vdup_n_s32(scs[3][7]));
                let ab = base_ab + 3;
                smmla_4rows_q6k_group32_accum::<PAIRS>(
                    a01,
                    a23,
                    sc_lo_01,
                    sc_lo_23,
                    sc_hi_01,
                    sc_hi_23,
                    d_01,
                    d_23,
                    q_base.add(ab * n_pairs * 64),
                    s_base.add(ab * n_pairs * 2),
                    n_pairs,
                    &mut totals_01,
                    &mut totals_23,
                );
            }
        }
    }
    store_4rows_i8mm_totals::<PAIRS>(&totals_01, &totals_23, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q3_k_q8_0_neon_i8mm<const PAIRS: usize>(
    w_4rows: &[u8],
    row_bytes: usize,
    packed: &PackedI8mmTile,
    b_len: usize,
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let n_pairs = if PAIRS == 0 { packed.n_pairs } else { PAIRS };
    let q_base = packed.quants.as_ptr();
    let s_base = packed.scales.as_ptr();
    let mut totals_01 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mut totals_23 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mask03 = vdupq_n_u8(0x03);
    let four_u8 = vdupq_n_u8(4);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q3_K;
        if b + 2 < n_blocks {
            let pf = (b + 2) * BYTES_Q3_K;
            for &row in &rows {
                prefetch_l1(row.add(pf));
                prefetch_l1(row.add(pf + 64));
            }
        }
        let mut ds = [0.0f32; 4];
        let mut scs = [[0i8; 16]; 4];
        let mut hm_lo = [vdupq_n_u8(0); 4];
        let mut hm_hi = [vdupq_n_u8(0); 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp.add(108), *rp.add(109)]));
            scs[r] = unpack_q3_k_scales(core::slice::from_raw_parts(rp.add(96), 12));
            hm_lo[r] = vld1q_u8(rp);
            hm_hi[r] = vld1q_u8(rp.add(16));
        }
        let d_01 = vcombine_f32(vdup_n_f32(ds[0]), vdup_n_f32(ds[1]));
        let d_23 = vcombine_f32(vdup_n_f32(ds[2]), vdup_n_f32(ds[3]));

        for half in 0..2 {
            let q_off = blk_off + 32 + half * 32;
            let mut q_lo = [vdupq_n_u8(0); 4];
            let mut q_hi = [vdupq_n_u8(0); 4];
            for r in 0..4 {
                let qp = rows[r].add(q_off);
                q_lo[r] = vld1q_u8(qp);
                q_hi[r] = vld1q_u8(qp.add(16));
            }
            for j in 0..4 {
                let m_vec = vdupq_n_u8(1u8 << (half * 4 + j));
                let mut w_lo = [vdupq_n_s8(0); 4];
                let mut w_hi = [vdupq_n_s8(0); 4];
                for r in 0..4 {
                    w_lo[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vandq_u8(q_lo[r], mask03)),
                        vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_lo[r], m_vec))),
                    );
                    w_hi[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vandq_u8(q_hi[r], mask03)),
                        vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_hi[r], m_vec))),
                    );
                    q_lo[r] = vshrq_n_u8::<2>(q_lo[r]);
                    q_hi[r] = vshrq_n_u8::<2>(q_hi[r]);
                }
                let a01 = pack_i8mm_2rows_32(w_lo[0], w_hi[0], w_lo[1], w_hi[1]);
                let a23 = pack_i8mm_2rows_32(w_lo[2], w_hi[2], w_lo[3], w_hi[3]);
                let is0 = half * 8 + j * 2;
                let sc_lo_01 = vcombine_s32(
                    vdup_n_s32(i32::from(scs[0][is0])),
                    vdup_n_s32(i32::from(scs[1][is0])),
                );
                let sc_lo_23 = vcombine_s32(
                    vdup_n_s32(i32::from(scs[2][is0])),
                    vdup_n_s32(i32::from(scs[3][is0])),
                );
                let sc_hi_01 = vcombine_s32(
                    vdup_n_s32(i32::from(scs[0][is0 + 1])),
                    vdup_n_s32(i32::from(scs[1][is0 + 1])),
                );
                let sc_hi_23 = vcombine_s32(
                    vdup_n_s32(i32::from(scs[2][is0 + 1])),
                    vdup_n_s32(i32::from(scs[3][is0 + 1])),
                );
                let ab = b * 8 + half * 4 + j;
                smmla_4rows_q6k_group32_accum::<PAIRS>(
                    a01,
                    a23,
                    sc_lo_01,
                    sc_lo_23,
                    sc_hi_01,
                    sc_hi_23,
                    d_01,
                    d_23,
                    q_base.add(ab * n_pairs * 64),
                    s_base.add(ab * n_pairs * 2),
                    n_pairs,
                    &mut totals_01,
                    &mut totals_23,
                );
            }
        }
    }
    store_4rows_i8mm_totals::<PAIRS>(&totals_01, &totals_23, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q2_k_q8_0_neon_i8mm<const PAIRS: usize>(
    w_4rows: &[u8],
    row_bytes: usize,
    packed: &PackedI8mmTile,
    b_len: usize,
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let n_pairs = if PAIRS == 0 { packed.n_pairs } else { PAIRS };
    let q_base = packed.quants.as_ptr();
    let s_base = packed.scales.as_ptr();
    let b16_base = packed.bsums16_i32.as_ptr();
    let mut totals_01 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mut totals_23 = [vdupq_n_f32(0.0); MAX_I8MM_PAIRS];
    let mask03 = vdupq_n_u8(0x03);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q2_K;
        if b + 2 < n_blocks {
            let pf = (b + 2) * BYTES_Q2_K;
            for &row in &rows {
                prefetch_l1(row.add(pf));
                prefetch_l1(row.add(pf + 64));
            }
        }
        let mut ds = [0.0f32; 4];
        let mut dmins = [0.0f32; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp.add(80), *rp.add(81)]));
            dmins[r] = f16_to_f32(u16::from_le_bytes([*rp.add(82), *rp.add(83)]));
        }
        let d_01 = vcombine_f32(vdup_n_f32(ds[0]), vdup_n_f32(ds[1]));
        let d_23 = vcombine_f32(vdup_n_f32(ds[2]), vdup_n_f32(ds[3]));
        let dmin_01 = vcombine_f32(vdup_n_f32(dmins[0]), vdup_n_f32(dmins[1]));
        let dmin_23 = vcombine_f32(vdup_n_f32(dmins[2]), vdup_n_f32(dmins[3]));

        for half in 0..2 {
            let q_off = blk_off + 16 + half * 32;
            let mut q_lo = [vdupq_n_u8(0); 4];
            let mut q_hi = [vdupq_n_u8(0); 4];
            for r in 0..4 {
                let qp = rows[r].add(q_off);
                q_lo[r] = vld1q_u8(qp);
                q_hi[r] = vld1q_u8(qp.add(16));
            }
            for j in 0..4 {
                let mut w_lo = [vdupq_n_s8(0); 4];
                let mut w_hi = [vdupq_n_s8(0); 4];
                for r in 0..4 {
                    w_lo[r] = vreinterpretq_s8_u8(vandq_u8(q_lo[r], mask03));
                    w_hi[r] = vreinterpretq_s8_u8(vandq_u8(q_hi[r], mask03));
                    q_lo[r] = vshrq_n_u8::<2>(q_lo[r]);
                    q_hi[r] = vshrq_n_u8::<2>(q_hi[r]);
                }
                let a01 = pack_i8mm_2rows_32(w_lo[0], w_hi[0], w_lo[1], w_hi[1]);
                let a23 = pack_i8mm_2rows_32(w_lo[2], w_hi[2], w_lo[3], w_hi[3]);
                let is0 = half * 8 + j * 2;
                let s0_0 = *rows[0].add(blk_off + is0);
                let s0_1 = *rows[0].add(blk_off + is0 + 1);
                let s1_0 = *rows[1].add(blk_off + is0);
                let s1_1 = *rows[1].add(blk_off + is0 + 1);
                let s2_0 = *rows[2].add(blk_off + is0);
                let s2_1 = *rows[2].add(blk_off + is0 + 1);
                let s3_0 = *rows[3].add(blk_off + is0);
                let s3_1 = *rows[3].add(blk_off + is0 + 1);

                let sc_lo_01 = vcombine_s32(
                    vdup_n_s32(i32::from(s0_0 & 0x0f)),
                    vdup_n_s32(i32::from(s1_0 & 0x0f)),
                );
                let sc_lo_23 = vcombine_s32(
                    vdup_n_s32(i32::from(s2_0 & 0x0f)),
                    vdup_n_s32(i32::from(s3_0 & 0x0f)),
                );
                let sc_hi_01 = vcombine_s32(
                    vdup_n_s32(i32::from(s0_1 & 0x0f)),
                    vdup_n_s32(i32::from(s1_1 & 0x0f)),
                );
                let sc_hi_23 = vcombine_s32(
                    vdup_n_s32(i32::from(s2_1 & 0x0f)),
                    vdup_n_s32(i32::from(s3_1 & 0x0f)),
                );
                let mn_lo_01 = vcombine_s32(
                    vdup_n_s32(i32::from(s0_0 >> 4)),
                    vdup_n_s32(i32::from(s1_0 >> 4)),
                );
                let mn_lo_23 = vcombine_s32(
                    vdup_n_s32(i32::from(s2_0 >> 4)),
                    vdup_n_s32(i32::from(s3_0 >> 4)),
                );
                let mn_hi_01 = vcombine_s32(
                    vdup_n_s32(i32::from(s0_1 >> 4)),
                    vdup_n_s32(i32::from(s1_1 >> 4)),
                );
                let mn_hi_23 = vcombine_s32(
                    vdup_n_s32(i32::from(s2_1 >> 4)),
                    vdup_n_s32(i32::from(s3_1 >> 4)),
                );
                let ab = b * 8 + half * 4 + j;
                smmla_4rows_q2k_group32_accum::<PAIRS>(
                    a01,
                    a23,
                    sc_lo_01,
                    sc_lo_23,
                    sc_hi_01,
                    sc_hi_23,
                    mn_lo_01,
                    mn_lo_23,
                    mn_hi_01,
                    mn_hi_23,
                    d_01,
                    d_23,
                    dmin_01,
                    dmin_23,
                    q_base.add(ab * n_pairs * 64),
                    s_base.add(ab * n_pairs * 2),
                    b16_base.add(ab * n_pairs * 4),
                    n_pairs,
                    &mut totals_01,
                    &mut totals_23,
                );
            }
        }
    }
    store_4rows_i8mm_totals::<PAIRS>(&totals_01, &totals_23, b_len, r_base, outs_sub);
}

// --- ARM64 NEON `dotprod` (`SDOT`) 4-Row × B-Token Register-Tiled Kernels ---

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
#[inline]
unsafe fn sdot_4rows_block32_accum<const USE_FMA: bool>(
    w_lo: [std::arch::aarch64::int8x16_t; 4],
    w_hi: [std::arch::aarch64::int8x16_t; 4],
    dl_v: std::arch::aarch64::float32x4_t,
    x_q_ptrs: &[*const i8; MAX_BATCH_TILE],
    x_s_ptrs: &[*const f32; MAX_BATCH_TILE],
    ab: usize,
    b_len: usize,
    totals: &mut [std::arch::aarch64::float32x4_t; MAX_BATCH_TILE],
) {
    use std::arch::aarch64::*;
    let zero = vdupq_n_s32(0);
    let q_off = ab * 32;
    for t in 0..b_len {
        let xp = x_q_ptrs[t].add(q_off);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let acc0 = neon_sdot_s32(neon_sdot_s32(zero, w_lo[0], x0), w_hi[0], x1);
        let acc1 = neon_sdot_s32(neon_sdot_s32(zero, w_lo[1], x0), w_hi[1], x1);
        let acc2 = neon_sdot_s32(neon_sdot_s32(zero, w_lo[2], x0), w_hi[2], x1);
        let acc3 = neon_sdot_s32(neon_sdot_s32(zero, w_lo[3], x0), w_hi[3], x1);
        let dots = vcvtq_f32_s32(neon_hsum_4x_s32(acc0, acc1, acc2, acc3));
        let dx_v = vdupq_n_f32(*x_s_ptrs[t].add(ab));
        if USE_FMA {
            totals[t] = vfmaq_f32(totals[t], vmulq_f32(dl_v, dx_v), dots);
        } else {
            totals[t] = vaddq_f32(totals[t], vmulq_f32(vmulq_f32(dl_v, dx_v), dots));
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
#[inline]
unsafe fn sdot_4rows_block32_k4_accum(
    w_lo: [std::arch::aarch64::int8x16_t; 4],
    w_hi: [std::arch::aarch64::int8x16_t; 4],
    dsc_v: std::arch::aarch64::float32x4_t,
    dmm_v: std::arch::aarch64::float32x4_t,
    x_q_ptrs: &[*const i8; MAX_BATCH_TILE],
    x_s_ptrs: &[*const f32; MAX_BATCH_TILE],
    x_b_ptrs: &[*const i32; MAX_BATCH_TILE],
    ab: usize,
    b_len: usize,
    totals: &mut [std::arch::aarch64::float32x4_t; MAX_BATCH_TILE],
) {
    use std::arch::aarch64::*;
    let zero = vdupq_n_s32(0);
    let q_off = ab * 32;
    for t in 0..b_len {
        let xp = x_q_ptrs[t].add(q_off);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let acc0 = neon_sdot_s32(neon_sdot_s32(zero, w_lo[0], x0), w_hi[0], x1);
        let acc1 = neon_sdot_s32(neon_sdot_s32(zero, w_lo[1], x0), w_hi[1], x1);
        let acc2 = neon_sdot_s32(neon_sdot_s32(zero, w_lo[2], x0), w_hi[2], x1);
        let acc3 = neon_sdot_s32(neon_sdot_s32(zero, w_lo[3], x0), w_hi[3], x1);
        let dots = vcvtq_f32_s32(neon_hsum_4x_s32(acc0, acc1, acc2, acc3));
        let dx_v = vdupq_n_f32(*x_s_ptrs[t].add(ab));
        let bs_v = vdupq_n_f32(*x_b_ptrs[t].add(ab) as f32);
        totals[t] = vfmaq_f32(
            totals[t],
            dx_v,
            vsubq_f32(vmulq_f32(dsc_v, dots), vmulq_f32(dmm_v, bs_v)),
        );
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
#[inline]
unsafe fn sdot_4rows_q6k_group32_accum(
    w_lo: [std::arch::aarch64::int8x16_t; 4],
    w_hi: [std::arch::aarch64::int8x16_t; 4],
    sc_lo_v: std::arch::aarch64::int32x4_t,
    sc_hi_v: std::arch::aarch64::int32x4_t,
    ds_v: std::arch::aarch64::float32x4_t,
    x_q_ptrs: &[*const i8; MAX_BATCH_TILE],
    x_s_ptrs: &[*const f32; MAX_BATCH_TILE],
    ab: usize,
    b_len: usize,
    totals: &mut [std::arch::aarch64::float32x4_t; MAX_BATCH_TILE],
) {
    use std::arch::aarch64::*;
    let zero = vdupq_n_s32(0);
    let q_off = ab * 32;
    for t in 0..b_len {
        let xp = x_q_ptrs[t].add(q_off);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let lo0 = neon_sdot_s32(zero, w_lo[0], x0);
        let lo1 = neon_sdot_s32(zero, w_lo[1], x0);
        let lo2 = neon_sdot_s32(zero, w_lo[2], x0);
        let lo3 = neon_sdot_s32(zero, w_lo[3], x0);
        let hi0 = neon_sdot_s32(zero, w_hi[0], x1);
        let hi1 = neon_sdot_s32(zero, w_hi[1], x1);
        let hi2 = neon_sdot_s32(zero, w_hi[2], x1);
        let hi3 = neon_sdot_s32(zero, w_hi[3], x1);
        let dots_lo = neon_hsum_4x_s32(lo0, lo1, lo2, lo3);
        let dots_hi = neon_hsum_4x_s32(hi0, hi1, hi2, hi3);
        let gsum = vmlaq_s32(vmulq_s32(dots_lo, sc_lo_v), dots_hi, sc_hi_v);
        let dx_v = vdupq_n_f32(*x_s_ptrs[t].add(ab));
        totals[t] = vfmaq_f32(totals[t], vmulq_f32(ds_v, dx_v), vcvtq_f32_s32(gsum));
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
#[inline]
unsafe fn sdot_4rows_q2k_group32_accum(
    w_lo: [std::arch::aarch64::int8x16_t; 4],
    w_hi: [std::arch::aarch64::int8x16_t; 4],
    sc_lo_v: std::arch::aarch64::int32x4_t,
    sc_hi_v: std::arch::aarch64::int32x4_t,
    mn_lo_v: std::arch::aarch64::int32x4_t,
    mn_hi_v: std::arch::aarch64::int32x4_t,
    d_v: std::arch::aarch64::float32x4_t,
    dmin_v: std::arch::aarch64::float32x4_t,
    x_q_ptrs: &[*const i8; MAX_BATCH_TILE],
    x_s_ptrs: &[*const f32; MAX_BATCH_TILE],
    x_b16_ptrs: &[*const i32; MAX_BATCH_TILE],
    ab: usize,
    b_len: usize,
    totals: &mut [std::arch::aarch64::float32x4_t; MAX_BATCH_TILE],
) {
    use std::arch::aarch64::*;
    let zero = vdupq_n_s32(0);
    let q_off = ab * 32;
    let b16_off = ab * 2;
    for t in 0..b_len {
        let xp = x_q_ptrs[t].add(q_off);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let lo0 = neon_sdot_s32(zero, w_lo[0], x0);
        let lo1 = neon_sdot_s32(zero, w_lo[1], x0);
        let lo2 = neon_sdot_s32(zero, w_lo[2], x0);
        let lo3 = neon_sdot_s32(zero, w_lo[3], x0);
        let hi0 = neon_sdot_s32(zero, w_hi[0], x1);
        let hi1 = neon_sdot_s32(zero, w_hi[1], x1);
        let hi2 = neon_sdot_s32(zero, w_hi[2], x1);
        let hi3 = neon_sdot_s32(zero, w_hi[3], x1);
        let dots_lo = neon_hsum_4x_s32(lo0, lo1, lo2, lo3);
        let dots_hi = neon_hsum_4x_s32(hi0, hi1, hi2, hi3);
        let sum_sc = vmlaq_s32(vmulq_s32(dots_lo, sc_lo_v), dots_hi, sc_hi_v);
        let bp16 = x_b16_ptrs[t].add(b16_off);
        let bs0_v = vdupq_n_s32(*bp16);
        let bs1_v = vdupq_n_s32(*bp16.add(1));
        let sum_mn = vmlaq_s32(vmulq_s32(bs0_v, mn_lo_v), bs1_v, mn_hi_v);
        let diff = vsubq_f32(
            vmulq_f32(d_v, vcvtq_f32_s32(sum_sc)),
            vmulq_f32(dmin_v, vcvtq_f32_s32(sum_mn)),
        );
        let dx_v = vdupq_n_f32(*x_s_ptrs[t].add(ab));
        totals[t] = vfmaq_f32(totals[t], dx_v, diff);
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn store_4rows_sdot_totals(
    totals: &[std::arch::aarch64::float32x4_t; MAX_BATCH_TILE],
    b_len: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    for (t, out_slice) in outs_sub.iter_mut().take(b_len).enumerate() {
        vst1q_f32(out_slice.as_mut_ptr().add(r_base), totals[t]);
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_iq4_xs_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    acts: &[Q8_0Activation],
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [vdupq_n_f32(0.0); MAX_BATCH_TILE];
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_IQ4_XS;
        let mut ds = [0.0f32; 4];
        let mut shs = [0u16; 4];
        let mut sls = [0u32; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            shs[r] = u16::from_le_bytes([*rp.add(2), *rp.add(3)]);
            sls[r] = u32::from_le_bytes([*rp.add(4), *rp.add(5), *rp.add(6), *rp.add(7)]);
        }
        for ib in 0..8 {
            let qs_off = blk_off + 8 + ib * 16;
            let sh_shift = 2 * ib;
            let sl_shift = 4 * ib;
            let mut dl = [0.0f32; 4];
            let mut w_lo = [vdupq_n_s8(0); 4];
            let mut w_hi = [vdupq_n_s8(0); 4];
            for r in 0..4 {
                let ls =
                    ((sls[r] >> sl_shift) & 0x0f) | ((u32::from((shs[r] >> sh_shift) & 3)) << 4);
                dl[r] = ds[r] * ((ls as i32) - 32) as f32;
                let raw = vld1q_u8(rows[r].add(qs_off));
                w_lo[r] = vqtbl1q_s8(lut, vandq_u8(raw, mask));
                w_hi[r] = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
            }
            sdot_4rows_block32_accum::<true>(
                w_lo,
                w_hi,
                vld1q_f32(dl.as_ptr()),
                &x_q_ptrs,
                &x_s_ptrs,
                b * 8 + ib,
                b_len,
                &mut totals,
            );
        }
    }
    store_4rows_sdot_totals(&totals, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_iq3_s_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    acts: &[Q8_0Activation],
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [vdupq_n_f32(0.0); MAX_BATCH_TILE];
    let bit_mask = vld1q_u8(IQ3S_SIGN_BIT_MASK.as_ptr());

    for b in 0..n_blocks {
        let blk_off = b * BYTES_IQ3_S;
        let mut ds = [0.0f32; 4];
        let mut scs = [0u32; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            scs[r] = u32::from_le_bytes([*rp.add(106), *rp.add(107), *rp.add(108), *rp.add(109)]);
        }

        for ib32 in 0..8 {
            let sc_shift = 4 * ib32;
            let mut db = [0.0f32; 4];
            let mut w_lo = [vdupq_n_s8(0); 4];
            let mut w_hi = [vdupq_n_s8(0); 4];
            for r in 0..4 {
                let nib = ((scs[r] >> sc_shift) & 0x0f) as u8;
                db[r] = ds[r] * f32::from(1 + 2 * nib);
                let (lo, hi) = unpack_iq3_s_sub32_neon(rows[r].add(blk_off), ib32, bit_mask);
                w_lo[r] = lo;
                w_hi[r] = hi;
            }
            sdot_4rows_block32_accum::<true>(
                w_lo,
                w_hi,
                vld1q_f32(db.as_ptr()),
                &x_q_ptrs,
                &x_s_ptrs,
                b * 8 + ib32,
                b_len,
                &mut totals,
            );
        }
    }
    store_4rows_sdot_totals(&totals, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q8_0_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    acts: &[Q8_0Activation],
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [vdupq_n_f32(0.0); MAX_BATCH_TILE];

    for b in 0..n_blocks {
        let off = b * BYTES_Q8_0;
        let mut dw = [0.0f32; 4];
        let mut w_lo = [vdupq_n_s8(0); 4];
        let mut w_hi = [vdupq_n_s8(0); 4];
        for r in 0..4 {
            let rp = rows[r].add(off);
            dw[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let qs = rp.add(2) as *const i8;
            w_lo[r] = vld1q_s8(qs);
            w_hi[r] = vld1q_s8(qs.add(16));
        }
        sdot_4rows_block32_accum::<false>(
            w_lo,
            w_hi,
            vld1q_f32(dw.as_ptr()),
            &x_q_ptrs,
            &x_s_ptrs,
            b,
            b_len,
            &mut totals,
        );
    }
    store_4rows_sdot_totals(&totals, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q4_0_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    acts: &[Q8_0Activation],
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [vdupq_n_f32(0.0); MAX_BATCH_TILE];
    let mask = vdupq_n_u8(0x0f);
    let eight = vdupq_n_s8(8);

    for b in 0..n_blocks {
        let off = b * BYTES_Q4_0;
        let mut dw = [0.0f32; 4];
        let mut w_lo = [vdupq_n_s8(0); 4];
        let mut w_hi = [vdupq_n_s8(0); 4];
        for r in 0..4 {
            let rp = rows[r].add(off);
            dw[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let raw = vld1q_u8(rp.add(2));
            w_lo[r] = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask)), eight);
            w_hi[r] = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight);
        }
        sdot_4rows_block32_accum::<false>(
            w_lo,
            w_hi,
            vld1q_f32(dw.as_ptr()),
            &x_q_ptrs,
            &x_s_ptrs,
            b,
            b_len,
            &mut totals,
        );
    }
    store_4rows_sdot_totals(&totals, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_iq4_nl_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    acts: &[Q8_0Activation],
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [vdupq_n_f32(0.0); MAX_BATCH_TILE];
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let off = b * BYTES_IQ4_NL;
        let mut dw = [0.0f32; 4];
        let mut w_lo = [vdupq_n_s8(0); 4];
        let mut w_hi = [vdupq_n_s8(0); 4];
        for r in 0..4 {
            let rp = rows[r].add(off);
            dw[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            let raw = vld1q_u8(rp.add(2));
            w_lo[r] = vqtbl1q_s8(lut, vandq_u8(raw, mask));
            w_hi[r] = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
        }
        sdot_4rows_block32_accum::<false>(
            w_lo,
            w_hi,
            vld1q_f32(dw.as_ptr()),
            &x_q_ptrs,
            &x_s_ptrs,
            b,
            b_len,
            &mut totals,
        );
    }
    store_4rows_sdot_totals(&totals, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q4_k_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    acts: &[Q8_0Activation],
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, x_b_ptrs) = hoist_q8_act_ptrs(acts);
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [vdupq_n_f32(0.0); MAX_BATCH_TILE];
    let mask = vdupq_n_u8(0x0f);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q4_K;
        let mut ds = [0.0f32; 4];
        let mut dmins = [0.0f32; 4];
        let mut scs = [[0u8; 8]; 4];
        let mut mins = [[0u8; 8]; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            dmins[r] = f16_to_f32(u16::from_le_bytes([*rp.add(2), *rp.add(3)]));
            let (sc, mn) = unpack_k4_scales_mins(core::slice::from_raw_parts(rp.add(4), 12));
            scs[r] = sc;
            mins[r] = mn;
        }
        for chunk in 0..4 {
            let is = chunk * 2;
            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let qp_off = blk_off + 16 + chunk * 32;
            let mut lo0 = [vdupq_n_s8(0); 4];
            let mut lo1 = [vdupq_n_s8(0); 4];
            let mut hi0 = [vdupq_n_s8(0); 4];
            let mut hi1 = [vdupq_n_s8(0); 4];
            let mut dsc1 = [0.0f32; 4];
            let mut dmm1 = [0.0f32; 4];
            let mut dsc2 = [0.0f32; 4];
            let mut dmm2 = [0.0f32; 4];
            for r in 0..4 {
                let qp = rows[r].add(qp_off);
                let raw0 = vld1q_u8(qp);
                let raw1 = vld1q_u8(qp.add(16));
                lo0[r] = vreinterpretq_s8_u8(vandq_u8(raw0, mask));
                lo1[r] = vreinterpretq_s8_u8(vandq_u8(raw1, mask));
                hi0[r] = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0));
                hi1[r] = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1));
                dsc1[r] = ds[r] * f32::from(scs[r][is]);
                dmm1[r] = dmins[r] * f32::from(mins[r][is]);
                dsc2[r] = ds[r] * f32::from(scs[r][is + 1]);
                dmm2[r] = dmins[r] * f32::from(mins[r][is + 1]);
            }
            sdot_4rows_block32_k4_accum(
                lo0,
                lo1,
                vld1q_f32(dsc1.as_ptr()),
                vld1q_f32(dmm1.as_ptr()),
                &x_q_ptrs,
                &x_s_ptrs,
                &x_b_ptrs,
                ab0,
                b_len,
                &mut totals,
            );
            sdot_4rows_block32_k4_accum(
                hi0,
                hi1,
                vld1q_f32(dsc2.as_ptr()),
                vld1q_f32(dmm2.as_ptr()),
                &x_q_ptrs,
                &x_s_ptrs,
                &x_b_ptrs,
                ab1,
                b_len,
                &mut totals,
            );
        }
    }
    store_4rows_sdot_totals(&totals, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q5_k_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    acts: &[Q8_0Activation],
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, x_b_ptrs) = hoist_q8_act_ptrs(acts);
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [vdupq_n_f32(0.0); MAX_BATCH_TILE];
    let mask0f = vdupq_n_u8(0x0f);
    let bit16 = vdupq_n_u8(16);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q5_K;
        let mut ds = [0.0f32; 4];
        let mut dmins = [0.0f32; 4];
        let mut scs = [[0u8; 8]; 4];
        let mut mins = [[0u8; 8]; 4];
        let mut qh0s = [vdupq_n_u8(0); 4];
        let mut qh1s = [vdupq_n_u8(0); 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
            dmins[r] = f16_to_f32(u16::from_le_bytes([*rp.add(2), *rp.add(3)]));
            let (sc, mn) = unpack_k4_scales_mins(core::slice::from_raw_parts(rp.add(4), 12));
            scs[r] = sc;
            mins[r] = mn;
            qh0s[r] = vld1q_u8(rp.add(16));
            qh1s[r] = vld1q_u8(rp.add(32));
        }
        for chunk in 0..4 {
            let is = chunk * 2;
            let u1 = vdupq_n_u8(1u8 << (2 * chunk));
            let u2 = vdupq_n_u8(1u8 << (2 * chunk + 1));
            let ab0 = b * 8 + is;
            let ab1 = ab0 + 1;
            let qp_off = blk_off + 48 + chunk * 32;
            let mut lo0 = [vdupq_n_s8(0); 4];
            let mut lo1 = [vdupq_n_s8(0); 4];
            let mut hi0 = [vdupq_n_s8(0); 4];
            let mut hi1 = [vdupq_n_s8(0); 4];
            let mut dsc1 = [0.0f32; 4];
            let mut dmm1 = [0.0f32; 4];
            let mut dsc2 = [0.0f32; 4];
            let mut dmm2 = [0.0f32; 4];
            for r in 0..4 {
                let qp = rows[r].add(qp_off);
                let raw0 = vld1q_u8(qp);
                let raw1 = vld1q_u8(qp.add(16));
                lo0[r] = vreinterpretq_s8_u8(vorrq_u8(
                    vandq_u8(raw0, mask0f),
                    vandq_u8(vtstq_u8(qh0s[r], u1), bit16),
                ));
                lo1[r] = vreinterpretq_s8_u8(vorrq_u8(
                    vandq_u8(raw1, mask0f),
                    vandq_u8(vtstq_u8(qh1s[r], u1), bit16),
                ));
                hi0[r] = vreinterpretq_s8_u8(vorrq_u8(
                    vshrq_n_u8::<4>(raw0),
                    vandq_u8(vtstq_u8(qh0s[r], u2), bit16),
                ));
                hi1[r] = vreinterpretq_s8_u8(vorrq_u8(
                    vshrq_n_u8::<4>(raw1),
                    vandq_u8(vtstq_u8(qh1s[r], u2), bit16),
                ));
                dsc1[r] = ds[r] * f32::from(scs[r][is]);
                dmm1[r] = dmins[r] * f32::from(mins[r][is]);
                dsc2[r] = ds[r] * f32::from(scs[r][is + 1]);
                dmm2[r] = dmins[r] * f32::from(mins[r][is + 1]);
            }
            sdot_4rows_block32_k4_accum(
                lo0,
                lo1,
                vld1q_f32(dsc1.as_ptr()),
                vld1q_f32(dmm1.as_ptr()),
                &x_q_ptrs,
                &x_s_ptrs,
                &x_b_ptrs,
                ab0,
                b_len,
                &mut totals,
            );
            sdot_4rows_block32_k4_accum(
                hi0,
                hi1,
                vld1q_f32(dsc2.as_ptr()),
                vld1q_f32(dmm2.as_ptr()),
                &x_q_ptrs,
                &x_s_ptrs,
                &x_b_ptrs,
                ab1,
                b_len,
                &mut totals,
            );
        }
    }
    store_4rows_sdot_totals(&totals, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q6_k_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    acts: &[Q8_0Activation],
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [vdupq_n_f32(0.0); MAX_BATCH_TILE];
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
        let ds_v = vld1q_f32(ds.as_ptr());

        for half in 0..2 {
            let base_ab = b * 8 + half * 4;
            let ql_off = blk_off + half * 64;
            let qh_off = blk_off + 128 + half * 32;
            let sc_off = blk_off + 192 + half * 8;

            let mut ql_00 = [vdupq_n_u8(0); 4];
            let mut ql_16 = [vdupq_n_u8(0); 4];
            let mut ql_32 = [vdupq_n_u8(0); 4];
            let mut ql_48 = [vdupq_n_u8(0); 4];
            let mut qh_00 = [vdupq_n_u8(0); 4];
            let mut qh_16 = [vdupq_n_u8(0); 4];
            let mut scs = [[0i32; 8]; 4];
            for r in 0..4 {
                let qlp = rows[r].add(ql_off);
                let qhp = rows[r].add(qh_off);
                let scp = rows[r].add(sc_off);
                ql_00[r] = vld1q_u8(qlp);
                ql_16[r] = vld1q_u8(qlp.add(16));
                ql_32[r] = vld1q_u8(qlp.add(32));
                ql_48[r] = vld1q_u8(qlp.add(48));
                qh_00[r] = vld1q_u8(qhp);
                qh_16[r] = vld1q_u8(qhp.add(16));
                for (k, sc) in scs[r].iter_mut().enumerate() {
                    *sc = i32::from(*scp.add(k) as i8);
                }
            }

            // Group 0 (`base_ab + 0`)
            {
                let mut w_lo = [vdupq_n_s8(0); 4];
                let mut w_hi = [vdupq_n_s8(0); 4];
                for r in 0..4 {
                    w_lo[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vandq_u8(ql_00[r], mask0f),
                            vshlq_n_u8::<4>(vandq_u8(qh_00[r], mask03)),
                        )),
                        c32,
                    );
                    w_hi[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vandq_u8(ql_16[r], mask0f),
                            vshlq_n_u8::<4>(vandq_u8(qh_16[r], mask03)),
                        )),
                        c32,
                    );
                }
                let sc_lo = [scs[0][0], scs[1][0], scs[2][0], scs[3][0]];
                let sc_hi = [scs[0][1], scs[1][1], scs[2][1], scs[3][1]];
                sdot_4rows_q6k_group32_accum(
                    w_lo,
                    w_hi,
                    vld1q_s32(sc_lo.as_ptr()),
                    vld1q_s32(sc_hi.as_ptr()),
                    ds_v,
                    &x_q_ptrs,
                    &x_s_ptrs,
                    base_ab,
                    b_len,
                    &mut totals,
                );
            }

            // Group 1 (`base_ab + 1`)
            {
                let mut w_lo = [vdupq_n_s8(0); 4];
                let mut w_hi = [vdupq_n_s8(0); 4];
                for r in 0..4 {
                    w_lo[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vandq_u8(ql_32[r], mask0f),
                            vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<2>(qh_00[r]), mask03)),
                        )),
                        c32,
                    );
                    w_hi[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vandq_u8(ql_48[r], mask0f),
                            vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<2>(qh_16[r]), mask03)),
                        )),
                        c32,
                    );
                }
                let sc_lo = [scs[0][2], scs[1][2], scs[2][2], scs[3][2]];
                let sc_hi = [scs[0][3], scs[1][3], scs[2][3], scs[3][3]];
                sdot_4rows_q6k_group32_accum(
                    w_lo,
                    w_hi,
                    vld1q_s32(sc_lo.as_ptr()),
                    vld1q_s32(sc_hi.as_ptr()),
                    ds_v,
                    &x_q_ptrs,
                    &x_s_ptrs,
                    base_ab + 1,
                    b_len,
                    &mut totals,
                );
            }

            // Group 2 (`base_ab + 2`)
            {
                let mut w_lo = [vdupq_n_s8(0); 4];
                let mut w_hi = [vdupq_n_s8(0); 4];
                for r in 0..4 {
                    w_lo[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vshrq_n_u8::<4>(ql_00[r]),
                            vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<4>(qh_00[r]), mask03)),
                        )),
                        c32,
                    );
                    w_hi[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vshrq_n_u8::<4>(ql_16[r]),
                            vshlq_n_u8::<4>(vandq_u8(vshrq_n_u8::<4>(qh_16[r]), mask03)),
                        )),
                        c32,
                    );
                }
                let sc_lo = [scs[0][4], scs[1][4], scs[2][4], scs[3][4]];
                let sc_hi = [scs[0][5], scs[1][5], scs[2][5], scs[3][5]];
                sdot_4rows_q6k_group32_accum(
                    w_lo,
                    w_hi,
                    vld1q_s32(sc_lo.as_ptr()),
                    vld1q_s32(sc_hi.as_ptr()),
                    ds_v,
                    &x_q_ptrs,
                    &x_s_ptrs,
                    base_ab + 2,
                    b_len,
                    &mut totals,
                );
            }

            // Group 3 (`base_ab + 3`)
            {
                let mut w_lo = [vdupq_n_s8(0); 4];
                let mut w_hi = [vdupq_n_s8(0); 4];
                for r in 0..4 {
                    w_lo[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vshrq_n_u8::<4>(ql_32[r]),
                            vshlq_n_u8::<4>(vshrq_n_u8::<6>(qh_00[r])),
                        )),
                        c32,
                    );
                    w_hi[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vorrq_u8(
                            vshrq_n_u8::<4>(ql_48[r]),
                            vshlq_n_u8::<4>(vshrq_n_u8::<6>(qh_16[r])),
                        )),
                        c32,
                    );
                }
                let sc_lo = [scs[0][6], scs[1][6], scs[2][6], scs[3][6]];
                let sc_hi = [scs[0][7], scs[1][7], scs[2][7], scs[3][7]];
                sdot_4rows_q6k_group32_accum(
                    w_lo,
                    w_hi,
                    vld1q_s32(sc_lo.as_ptr()),
                    vld1q_s32(sc_hi.as_ptr()),
                    ds_v,
                    &x_q_ptrs,
                    &x_s_ptrs,
                    base_ab + 3,
                    b_len,
                    &mut totals,
                );
            }
        }
    }
    store_4rows_sdot_totals(&totals, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q3_k_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    acts: &[Q8_0Activation],
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [vdupq_n_f32(0.0); MAX_BATCH_TILE];
    let mask03 = vdupq_n_u8(0x03);
    let four_u8 = vdupq_n_u8(4);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q3_K;
        if b + 2 < n_blocks {
            let pf = (b + 2) * BYTES_Q3_K;
            for &row in &rows {
                prefetch_l1(row.add(pf));
                prefetch_l1(row.add(pf + 64));
            }
        }
        let mut ds = [0.0f32; 4];
        let mut scs = [[0i8; 16]; 4];
        let mut hm_lo = [vdupq_n_u8(0); 4];
        let mut hm_hi = [vdupq_n_u8(0); 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp.add(108), *rp.add(109)]));
            scs[r] = unpack_q3_k_scales(core::slice::from_raw_parts(rp.add(96), 12));
            hm_lo[r] = vld1q_u8(rp);
            hm_hi[r] = vld1q_u8(rp.add(16));
        }
        let ds_v = vld1q_f32(ds.as_ptr());

        for half in 0..2 {
            let q_off = blk_off + 32 + half * 32;
            let mut q_lo = [vdupq_n_u8(0); 4];
            let mut q_hi = [vdupq_n_u8(0); 4];
            for r in 0..4 {
                let qp = rows[r].add(q_off);
                q_lo[r] = vld1q_u8(qp);
                q_hi[r] = vld1q_u8(qp.add(16));
            }
            for j in 0..4 {
                let m_vec = vdupq_n_u8(1u8 << (half * 4 + j));
                let mut w_lo = [vdupq_n_s8(0); 4];
                let mut w_hi = [vdupq_n_s8(0); 4];
                for r in 0..4 {
                    w_lo[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vandq_u8(q_lo[r], mask03)),
                        vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_lo[r], m_vec))),
                    );
                    w_hi[r] = vsubq_s8(
                        vreinterpretq_s8_u8(vandq_u8(q_hi[r], mask03)),
                        vreinterpretq_s8_u8(vbicq_u8(four_u8, vtstq_u8(hm_hi[r], m_vec))),
                    );
                    q_lo[r] = vshrq_n_u8::<2>(q_lo[r]);
                    q_hi[r] = vshrq_n_u8::<2>(q_hi[r]);
                }
                let is0 = half * 8 + j * 2;
                let sc_lo = [
                    i32::from(scs[0][is0]),
                    i32::from(scs[1][is0]),
                    i32::from(scs[2][is0]),
                    i32::from(scs[3][is0]),
                ];
                let sc_hi = [
                    i32::from(scs[0][is0 + 1]),
                    i32::from(scs[1][is0 + 1]),
                    i32::from(scs[2][is0 + 1]),
                    i32::from(scs[3][is0 + 1]),
                ];
                sdot_4rows_q6k_group32_accum(
                    w_lo,
                    w_hi,
                    vld1q_s32(sc_lo.as_ptr()),
                    vld1q_s32(sc_hi.as_ptr()),
                    ds_v,
                    &x_q_ptrs,
                    &x_s_ptrs,
                    b * 8 + half * 4 + j,
                    b_len,
                    &mut totals,
                );
            }
        }
    }
    store_4rows_sdot_totals(&totals, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
#[allow(clippy::too_many_arguments)]
unsafe fn vec_dot_4rows_batch_q2_k_q8_0_neon_dotprod(
    w_4rows: &[u8],
    row_bytes: usize,
    acts: &[Q8_0Activation],
    n_blocks: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let b_len = acts.len();
    let (x_q_ptrs, x_s_ptrs, _) = hoist_q8_act_ptrs(acts);
    let x_b16_ptrs = hoist_q8_bsums16_ptrs(acts);
    let base = w_4rows.as_ptr();
    let rows = [
        base,
        base.add(row_bytes),
        base.add(2 * row_bytes),
        base.add(3 * row_bytes),
    ];
    let mut totals = [vdupq_n_f32(0.0); MAX_BATCH_TILE];
    let mask03 = vdupq_n_u8(0x03);

    for b in 0..n_blocks {
        let blk_off = b * BYTES_Q2_K;
        if b + 2 < n_blocks {
            let pf = (b + 2) * BYTES_Q2_K;
            for &row in &rows {
                prefetch_l1(row.add(pf));
                prefetch_l1(row.add(pf + 64));
            }
        }
        let mut ds = [0.0f32; 4];
        let mut dmins = [0.0f32; 4];
        for r in 0..4 {
            let rp = rows[r].add(blk_off);
            ds[r] = f16_to_f32(u16::from_le_bytes([*rp.add(80), *rp.add(81)]));
            dmins[r] = f16_to_f32(u16::from_le_bytes([*rp.add(82), *rp.add(83)]));
        }
        let d_v = vld1q_f32(ds.as_ptr());
        let dmin_v = vld1q_f32(dmins.as_ptr());

        for half in 0..2 {
            let q_off = blk_off + 16 + half * 32;
            let mut q_lo = [vdupq_n_u8(0); 4];
            let mut q_hi = [vdupq_n_u8(0); 4];
            for r in 0..4 {
                let qp = rows[r].add(q_off);
                q_lo[r] = vld1q_u8(qp);
                q_hi[r] = vld1q_u8(qp.add(16));
            }
            for j in 0..4 {
                let mut w_lo = [vdupq_n_s8(0); 4];
                let mut w_hi = [vdupq_n_s8(0); 4];
                for r in 0..4 {
                    w_lo[r] = vreinterpretq_s8_u8(vandq_u8(q_lo[r], mask03));
                    w_hi[r] = vreinterpretq_s8_u8(vandq_u8(q_hi[r], mask03));
                    q_lo[r] = vshrq_n_u8::<2>(q_lo[r]);
                    q_hi[r] = vshrq_n_u8::<2>(q_hi[r]);
                }
                let is0 = half * 8 + j * 2;
                let s0_0 = *rows[0].add(blk_off + is0);
                let s0_1 = *rows[0].add(blk_off + is0 + 1);
                let s1_0 = *rows[1].add(blk_off + is0);
                let s1_1 = *rows[1].add(blk_off + is0 + 1);
                let s2_0 = *rows[2].add(blk_off + is0);
                let s2_1 = *rows[2].add(blk_off + is0 + 1);
                let s3_0 = *rows[3].add(blk_off + is0);
                let s3_1 = *rows[3].add(blk_off + is0 + 1);

                let sc_lo = [
                    i32::from(s0_0 & 0x0f),
                    i32::from(s1_0 & 0x0f),
                    i32::from(s2_0 & 0x0f),
                    i32::from(s3_0 & 0x0f),
                ];
                let sc_hi = [
                    i32::from(s0_1 & 0x0f),
                    i32::from(s1_1 & 0x0f),
                    i32::from(s2_1 & 0x0f),
                    i32::from(s3_1 & 0x0f),
                ];
                let mn_lo = [
                    i32::from(s0_0 >> 4),
                    i32::from(s1_0 >> 4),
                    i32::from(s2_0 >> 4),
                    i32::from(s3_0 >> 4),
                ];
                let mn_hi = [
                    i32::from(s0_1 >> 4),
                    i32::from(s1_1 >> 4),
                    i32::from(s2_1 >> 4),
                    i32::from(s3_1 >> 4),
                ];
                sdot_4rows_q2k_group32_accum(
                    w_lo,
                    w_hi,
                    vld1q_s32(sc_lo.as_ptr()),
                    vld1q_s32(sc_hi.as_ptr()),
                    vld1q_s32(mn_lo.as_ptr()),
                    vld1q_s32(mn_hi.as_ptr()),
                    d_v,
                    dmin_v,
                    &x_q_ptrs,
                    &x_s_ptrs,
                    &x_b16_ptrs,
                    b * 8 + half * 4 + j,
                    b_len,
                    &mut totals,
                );
            }
        }
    }
    store_4rows_sdot_totals(&totals, b_len, r_base, outs_sub);
}

#[cfg(target_arch = "aarch64")]
#[allow(clippy::too_many_arguments)]
unsafe fn dispatch_4rows_batch_neon_i8mm_pairs<const PAIRS: usize>(
    qtype: GgmlType,
    w_4rows: &[u8],
    row_bytes: usize,
    packed: &PackedI8mmTile,
    b_len: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    match qtype {
        GgmlType::Iq4Xs => vec_dot_4rows_batch_iq4_xs_q8_0_neon_i8mm::<PAIRS>(
            w_4rows,
            row_bytes,
            packed,
            b_len,
            row_bytes / BYTES_IQ4_XS,
            r_base,
            outs_sub,
        ),
        GgmlType::Iq3S => vec_dot_4rows_batch_iq3_s_q8_0_neon_i8mm::<PAIRS>(
            w_4rows,
            row_bytes,
            packed,
            b_len,
            row_bytes / BYTES_IQ3_S,
            r_base,
            outs_sub,
        ),
        GgmlType::Q6K => vec_dot_4rows_batch_q6_k_q8_0_neon_i8mm::<PAIRS>(
            w_4rows,
            row_bytes,
            packed,
            b_len,
            row_bytes / BYTES_Q6_K,
            r_base,
            outs_sub,
        ),
        GgmlType::Q5K => vec_dot_4rows_batch_q5_k_q8_0_neon_i8mm::<PAIRS>(
            w_4rows,
            row_bytes,
            packed,
            b_len,
            row_bytes / BYTES_Q5_K,
            r_base,
            outs_sub,
        ),
        GgmlType::Q4K => vec_dot_4rows_batch_q4_k_q8_0_neon_i8mm::<PAIRS>(
            w_4rows,
            row_bytes,
            packed,
            b_len,
            row_bytes / BYTES_Q4_K,
            r_base,
            outs_sub,
        ),
        GgmlType::Q3K => vec_dot_4rows_batch_q3_k_q8_0_neon_i8mm::<PAIRS>(
            w_4rows,
            row_bytes,
            packed,
            b_len,
            row_bytes / BYTES_Q3_K,
            r_base,
            outs_sub,
        ),
        GgmlType::Q2K => vec_dot_4rows_batch_q2_k_q8_0_neon_i8mm::<PAIRS>(
            w_4rows,
            row_bytes,
            packed,
            b_len,
            row_bytes / BYTES_Q2_K,
            r_base,
            outs_sub,
        ),
        GgmlType::Q8_0 => vec_dot_4rows_batch_q8_0_q8_0_neon_i8mm::<PAIRS>(
            w_4rows,
            row_bytes,
            packed,
            b_len,
            row_bytes / BYTES_Q8_0,
            r_base,
            outs_sub,
        ),
        GgmlType::Q4_0 => vec_dot_4rows_batch_q4_0_q8_0_neon_i8mm::<PAIRS>(
            w_4rows,
            row_bytes,
            packed,
            b_len,
            row_bytes / BYTES_Q4_0,
            r_base,
            outs_sub,
        ),
        GgmlType::Iq4Nl => vec_dot_4rows_batch_iq4_nl_q8_0_neon_i8mm::<PAIRS>(
            w_4rows,
            row_bytes,
            packed,
            b_len,
            row_bytes / BYTES_IQ4_NL,
            r_base,
            outs_sub,
        ),
        _ => unreachable!("dispatch_4rows_batch_neon_i8mm called only for fused Q8_0 formats"),
    }
}

#[cfg(target_arch = "aarch64")]
#[allow(clippy::too_many_arguments)]
unsafe fn dispatch_4rows_batch_neon_i8mm(
    qtype: GgmlType,
    w_4rows: &[u8],
    row_bytes: usize,
    packed: &PackedI8mmTile,
    b_len: usize,
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    match packed.n_pairs {
        8 => dispatch_4rows_batch_neon_i8mm_pairs::<8>(
            qtype, w_4rows, row_bytes, packed, b_len, r_base, outs_sub,
        ),
        4 => dispatch_4rows_batch_neon_i8mm_pairs::<4>(
            qtype, w_4rows, row_bytes, packed, b_len, r_base, outs_sub,
        ),
        2 => dispatch_4rows_batch_neon_i8mm_pairs::<2>(
            qtype, w_4rows, row_bytes, packed, b_len, r_base, outs_sub,
        ),
        1 => dispatch_4rows_batch_neon_i8mm_pairs::<1>(
            qtype, w_4rows, row_bytes, packed, b_len, r_base, outs_sub,
        ),
        _ => dispatch_4rows_batch_neon_i8mm_pairs::<0>(
            qtype, w_4rows, row_bytes, packed, b_len, r_base, outs_sub,
        ),
    }
}

#[cfg(target_arch = "aarch64")]
#[allow(clippy::too_many_arguments)]
unsafe fn dispatch_4rows_batch_neon_dotprod(
    qtype: GgmlType,
    w_4rows: &[u8],
    row_bytes: usize,
    acts_sub: &[Q8_0Activation],
    r_base: usize,
    outs_sub: &mut [&mut [f32]],
) {
    match qtype {
        GgmlType::Iq4Xs => vec_dot_4rows_batch_iq4_xs_q8_0_neon_dotprod(
            w_4rows,
            row_bytes,
            acts_sub,
            row_bytes / BYTES_IQ4_XS,
            r_base,
            outs_sub,
        ),
        GgmlType::Iq3S => vec_dot_4rows_batch_iq3_s_q8_0_neon_dotprod(
            w_4rows,
            row_bytes,
            acts_sub,
            row_bytes / BYTES_IQ3_S,
            r_base,
            outs_sub,
        ),
        GgmlType::Q6K => vec_dot_4rows_batch_q6_k_q8_0_neon_dotprod(
            w_4rows,
            row_bytes,
            acts_sub,
            row_bytes / BYTES_Q6_K,
            r_base,
            outs_sub,
        ),
        GgmlType::Q5K => vec_dot_4rows_batch_q5_k_q8_0_neon_dotprod(
            w_4rows,
            row_bytes,
            acts_sub,
            row_bytes / BYTES_Q5_K,
            r_base,
            outs_sub,
        ),
        GgmlType::Q4K => vec_dot_4rows_batch_q4_k_q8_0_neon_dotprod(
            w_4rows,
            row_bytes,
            acts_sub,
            row_bytes / BYTES_Q4_K,
            r_base,
            outs_sub,
        ),
        GgmlType::Q3K => vec_dot_4rows_batch_q3_k_q8_0_neon_dotprod(
            w_4rows,
            row_bytes,
            acts_sub,
            row_bytes / BYTES_Q3_K,
            r_base,
            outs_sub,
        ),
        GgmlType::Q2K => vec_dot_4rows_batch_q2_k_q8_0_neon_dotprod(
            w_4rows,
            row_bytes,
            acts_sub,
            row_bytes / BYTES_Q2_K,
            r_base,
            outs_sub,
        ),
        GgmlType::Q8_0 => vec_dot_4rows_batch_q8_0_q8_0_neon_dotprod(
            w_4rows,
            row_bytes,
            acts_sub,
            row_bytes / BYTES_Q8_0,
            r_base,
            outs_sub,
        ),
        GgmlType::Q4_0 => vec_dot_4rows_batch_q4_0_q8_0_neon_dotprod(
            w_4rows,
            row_bytes,
            acts_sub,
            row_bytes / BYTES_Q4_0,
            r_base,
            outs_sub,
        ),
        GgmlType::Iq4Nl => vec_dot_4rows_batch_iq4_nl_q8_0_neon_dotprod(
            w_4rows,
            row_bytes,
            acts_sub,
            row_bytes / BYTES_IQ4_NL,
            r_base,
            outs_sub,
        ),
        _ => unreachable!("dispatch_4rows_batch_neon_dotprod called only for fused Q8_0 formats"),
    }
}

// ----------------------------------------------------------------------------
// 5c. x86_64 AVX-512VNNI (`vpdpbusd`) & AVX2 Multi-Token Weight-Reuse Kernels
// ----------------------------------------------------------------------------

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
                totals[t] = sc_x0.mul_add(d_sc1 * (dot0 as f32) - dm_m1 * bs0, totals[t]);
                totals[t] = sc_x1.mul_add(d_sc2 * (dot1 as f32) - dm_m2 * bs1, totals[t]);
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
                totals[t] = sc_x0.mul_add(d_sc1 * (dot0 as f32) - dm_m1 * bs0, totals[t]);
                totals[t] = sc_x1.mul_add(d_sc2 * (dot1 as f32) - dm_m2 * bs1, totals[t]);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
                totals[t] = sc_x0.mul_add(d_sc1 * (dot0 as f32) - dm_m1 * bs0, totals[t]);
                totals[t] = sc_x1.mul_add(d_sc2 * (dot1 as f32) - dm_m2 * bs1, totals[t]);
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
                totals[t] = sc_x0.mul_add(d_sc1 * (dot0 as f32) - dm_m1 * bs0, totals[t]);
                totals[t] = sc_x1.mul_add(d_sc2 * (dot1 as f32) - dm_m2 * bs1, totals[t]);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
                    totals[t] = (d * *sp.add(g)).mul_add(gs as f32, totals[t]);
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
                    totals[t] = (d * *sp.add(g)).mul_add(gs as f32, totals[t]);
                }
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
                totals[t] = (dl * *x_s_ptrs[t].add(ab)).mul_add(isum as f32, totals[t]);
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
                totals[t] = (dl * *x_s_ptrs[t].add(ab)).mul_add(isum as f32, totals[t]);
            }
        }
    }
    totals
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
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
                GgmlType::Q2K => {
                    return unsafe {
                        vec_dot_row_batch_q2_k_q8_0_neon_dotprod(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_Q2_K,
                        )
                    };
                }
                GgmlType::Q3K => {
                    return unsafe {
                        vec_dot_row_batch_q3_k_q8_0_neon_dotprod(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_Q3_K,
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
                GgmlType::Iq3S => {
                    return unsafe {
                        vec_dot_row_batch_iq3_s_q8_0_neon_dotprod(
                            w_row,
                            acts_q8,
                            w_row.len() / BYTES_IQ3_S,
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
                GgmlType::Q2K => {
                    return unsafe {
                        vec_dot_row_batch_q2_k_q8_0_neon(w_row, acts_q8, w_row.len() / BYTES_Q2_K)
                    };
                }
                GgmlType::Q3K => {
                    return unsafe {
                        vec_dot_row_batch_q3_k_q8_0_neon(w_row, acts_q8, w_row.len() / BYTES_Q3_K)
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
                GgmlType::Iq3S => {
                    return unsafe {
                        vec_dot_row_batch_iq3_s_q8_0_neon(w_row, acts_q8, w_row.len() / BYTES_IQ3_S)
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
        GgmlType::Q2K => {
            vec_dot_row_batch_q2_k_q8_0_scalar(w_row, acts_q8, w_row.len() / BYTES_Q2_K)
        }
        GgmlType::Q3K => {
            vec_dot_row_batch_q3_k_q8_0_scalar(w_row, acts_q8, w_row.len() / BYTES_Q3_K)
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
        GgmlType::Iq3S => {
            vec_dot_row_batch_iq3_s_q8_0_scalar(w_row, acts_q8, w_row.len() / BYTES_IQ3_S)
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
    #[cfg(target_arch = "aarch64")] packed_tiles: Option<&[PackedI8mmTile]>,
    outs_chunk: &mut [&mut [f32]],
    isa: CpuIsa,
) -> Result<()> {
    let batch_len = xs_f32.len();

    #[cfg(target_arch = "aarch64")]
    if has_fused_q8_batch_kernel(qtype) && n_rows >= 4 {
        if isa == CpuIsa::Arm64NeonI8mm
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("i8mm")
        {
            if let Some(tiles) = packed_tiles {
                let mut r = 0usize;
                while r + 4 <= n_rows {
                    let w4 = &w_chunk[r * row_bytes..(r + 4) * row_bytes];
                    let mut tok_start = 0usize;
                    let mut tile_idx = 0usize;
                    while tok_start < batch_len {
                        let tok_end = (tok_start + MAX_BATCH_TILE).min(batch_len);
                        let b_len = tok_end - tok_start;
                        // SAFETY: NEON + i8mm detected above; dimensions validated by caller.
                        unsafe {
                            dispatch_4rows_batch_neon_i8mm(
                                qtype,
                                w4,
                                row_bytes,
                                &tiles[tile_idx],
                                b_len,
                                r,
                                &mut outs_chunk[tok_start..tok_end],
                            );
                        }
                        tok_start = tok_end;
                        tile_idx += 1;
                    }
                    r += 4;
                }
                while r < n_rows {
                    let w_row = &w_chunk[r * row_bytes..(r + 1) * row_bytes];
                    let mut tok_start = 0usize;
                    while tok_start < batch_len {
                        let tok_end = (tok_start + MAX_BATCH_TILE).min(batch_len);
                        let vals = vec_dot_row_batch_fused(
                            qtype,
                            w_row,
                            &xs_f32[tok_start..tok_end],
                            &acts_q8[tok_start..tok_end],
                            isa,
                        );
                        for (t, out_slice) in outs_chunk[tok_start..tok_end].iter_mut().enumerate()
                        {
                            out_slice[r] = vals[t];
                        }
                        tok_start = tok_end;
                    }
                    r += 1;
                }
                return Ok(());
            }
        }
        if matches!(isa, CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            let mut r = 0usize;
            while r + 4 <= n_rows {
                let w4 = &w_chunk[r * row_bytes..(r + 4) * row_bytes];
                let mut tok_start = 0usize;
                while tok_start < batch_len {
                    let tok_end = (tok_start + MAX_BATCH_TILE).min(batch_len);
                    // SAFETY: NEON + dotprod detected above; dimensions validated by caller.
                    unsafe {
                        dispatch_4rows_batch_neon_dotprod(
                            qtype,
                            w4,
                            row_bytes,
                            &acts_q8[tok_start..tok_end],
                            r,
                            &mut outs_chunk[tok_start..tok_end],
                        );
                    }
                    tok_start = tok_end;
                }
                r += 4;
            }
            while r < n_rows {
                let w_row = &w_chunk[r * row_bytes..(r + 1) * row_bytes];
                let mut tok_start = 0usize;
                while tok_start < batch_len {
                    let tok_end = (tok_start + MAX_BATCH_TILE).min(batch_len);
                    let vals = vec_dot_row_batch_fused(
                        qtype,
                        w_row,
                        &xs_f32[tok_start..tok_end],
                        &acts_q8[tok_start..tok_end],
                        isa,
                    );
                    for (t, out_slice) in outs_chunk[tok_start..tok_end].iter_mut().enumerate() {
                        out_slice[r] = vals[t];
                    }
                    tok_start = tok_end;
                }
                r += 1;
            }
            return Ok(());
        }
    }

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

// ----------------------------------------------------------------------------
// 5e. Persistent Dynamic-Work-Stealing `BatchMatvecPool` (Zero External Crates)
// ----------------------------------------------------------------------------

/// Maximum persistent background worker threads (plus the calling thread = up
/// to 16 total threads). Lazily grown only up to the largest requested thread
/// count so low-core mobile devices never spawn excess OS threads.
const MAX_BATCH_POOL_WORKERS: usize = 15;

#[derive(Clone, Copy)]
enum BatchPoolJob {
    Single {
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
    },
    Batch {
        w_ptr: usize,
        w_len: usize,
        xs_ptr: usize,
        xs_len: usize,
        acts_ptr: usize,
        acts_len: usize,
        out_ptrs_ptr: usize,
        batch_len: usize,
        #[cfg(target_arch = "aarch64")]
        packed_ptr: usize,
        #[cfg(target_arch = "aarch64")]
        packed_len: usize,
        row_bytes: usize,
        qtype: GgmlType,
        isa: CpuIsa,
        total_rows: usize,
        tile_rows: usize,
    },
}

const BATCH_POOL_FAST_SPIN_ITERS: u32 = 1_024;
const BATCH_POOL_SPIN_BUDGET_MICROS: u64 = 60;
const BATCH_MAIN_WAIT_FAST_SPIN_ITERS: u32 = 2_048;
const BATCH_MAIN_WAIT_SPIN_BUDGET_MICROS: u64 = 60;
const BATCH_CONTENDED_SPIN_ITERS: u32 = 256;
const BATCH_CONTENDED_BACKOFF_DISPATCHES: u32 = 64;

#[repr(align(64))]
struct BatchCachePadded<T>(T);

#[inline]
fn pack_gen_limit(gen: u64, limit: usize) -> u64 {
    (gen << 8) | ((limit as u64) & 0xff)
}

#[inline]
fn unpack_gen_limit(packed: u64) -> (u64, usize) {
    (packed >> 8, (packed & 0xff) as usize)
}

struct BatchPoolShared {
    /// Packed `(generation: u56, active_worker_limit: u8)` published atomically
    /// with `SeqCst` so workers never observe a mismatched generation and limit.
    gen_and_limit: BatchCachePadded<AtomicU64>,
    active_workers: BatchCachePadded<AtomicUsize>,
    next_row: BatchCachePadded<AtomicUsize>,
    /// Bitmask of currently parked workers (bit `worker_idx` set while parked
    /// on `park_cv`), so dispatches using fewer threads never wake excess idle
    /// workers and hot bursts execute zero `FUTEX_WAKE` syscalls.
    sleeping_mask: AtomicU32,
    contended_countdown: AtomicU32,
    main_waiting: AtomicBool,
    had_error: AtomicBool,
    job: UnsafeCell<Option<BatchPoolJob>>,
    park_mu: Mutex<()>,
    park_cv: Condvar,
    done_mu: Mutex<()>,
    done_cv: Condvar,
}

// SAFETY: `job` is written ONLY by the thread holding `BatchMatvecPool::dispatch_lock`
// while `active_workers == 0`, published via `gen_and_limit.store(..., SeqCst)`,
// read ONLY by participating workers (`worker_idx < limit`) after observing a
// new generation with `Acquire`/`SeqCst`, and cleared ONLY after
// `active_workers.load(Acquire) == 0` synchronizes-with every participating
// worker's `active_workers.fetch_sub(1, SeqCst)` in `BatchWorkerFinishGuard`.
unsafe impl Sync for BatchPoolShared {}

struct BatchPoolDispatch {
    workers: Vec<JoinHandle<()>>,
    #[cfg(target_arch = "aarch64")]
    packed_tiles: Vec<PackedI8mmTile>,
}

struct BatchMatvecPool {
    dispatch_lock: Mutex<BatchPoolDispatch>,
    shared: Arc<BatchPoolShared>,
}

struct BatchWorkerFinishGuard<'a> {
    shared: &'a BatchPoolShared,
}

impl Drop for BatchWorkerFinishGuard<'_> {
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

/// Ensures the calling thread always waits for all active workers to finish
/// before releasing any stack-borrowed slices or pointers, even if the calling
/// thread unwinds on a panic.
struct BatchMainWaitGuard<'a> {
    shared: &'a BatchPoolShared,
}

impl Drop for BatchMainWaitGuard<'_> {
    fn drop(&mut self) {
        let contended = self.shared.contended_countdown.load(Ordering::Relaxed) > 0;
        let fast_limit = if contended {
            BATCH_CONTENDED_SPIN_ITERS
        } else {
            BATCH_MAIN_WAIT_FAST_SPIN_ITERS
        };
        let mut spins = 0u32;
        let mut spin_start: Option<std::time::Instant> = None;
        let budget = std::time::Duration::from_micros(BATCH_MAIN_WAIT_SPIN_BUDGET_MICROS);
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
                        .store(BATCH_CONTENDED_BACKOFF_DISPATCHES, Ordering::Relaxed);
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
        // every participating worker's `SeqCst` decrement, so no worker reads `job`.
        unsafe {
            *self.shared.job.get() = None;
        }
    }
}

/// Dynamically steal 4-row-aligned disjoint row tiles via `next_row` until
/// `total_rows` is exhausted.
///
/// # Safety
/// Caller holds `BatchMainWaitGuard` ensuring all referenced buffers stay live
/// until every worker completes, and `next_row` hands out strictly disjoint
/// `[start, end)` intervals so output sub-slices never alias across threads.
unsafe fn execute_batch_pool_job_dynamic(job: BatchPoolJob, next_row: &AtomicUsize) -> bool {
    match job {
        BatchPoolJob::Single {
            w_ptr,
            w_len,
            x_ptr,
            x_len,
            act_q8_ptr,
            out_ptr,
            row_bytes,
            qtype,
            isa,
            total_rows,
            tile_rows,
        } => {
            let weights = core::slice::from_raw_parts(w_ptr as *const u8, w_len);
            let x = core::slice::from_raw_parts(x_ptr as *const f32, x_len);
            let act_q8 = &*(act_q8_ptr as *const Q8_0Activation);
            let out_base = out_ptr as *mut f32;

            loop {
                let start = next_row.fetch_add(tile_rows, Ordering::Relaxed);
                if start >= total_rows {
                    return true;
                }
                let end = (start + tile_rows).min(total_rows);
                let w_chunk = &weights[start * row_bytes..end * row_bytes];
                let out_chunk = core::slice::from_raw_parts_mut(out_base.add(start), end - start);
                if matvec_rows_q8_0(qtype, w_chunk, row_bytes, x, act_q8, out_chunk, isa).is_err() {
                    return false;
                }
            }
        }
        BatchPoolJob::Batch {
            w_ptr,
            w_len,
            xs_ptr,
            xs_len,
            acts_ptr,
            acts_len,
            out_ptrs_ptr,
            batch_len,
            #[cfg(target_arch = "aarch64")]
            packed_ptr,
            #[cfg(target_arch = "aarch64")]
            packed_len,
            row_bytes,
            qtype,
            isa,
            total_rows,
            tile_rows,
        } => {
            let weights = core::slice::from_raw_parts(w_ptr as *const u8, w_len);
            let xs_f32 = core::slice::from_raw_parts(xs_ptr as *const &[f32], xs_len);
            let acts_q8: &[Q8_0Activation] = if acts_len == 0 {
                &[]
            } else {
                core::slice::from_raw_parts(acts_ptr as *const Q8_0Activation, acts_len)
            };
            let out_ptrs = core::slice::from_raw_parts(out_ptrs_ptr as *const *mut f32, batch_len);
            #[cfg(target_arch = "aarch64")]
            let packed_opt: Option<&[PackedI8mmTile]> = if packed_len == 0 {
                None
            } else {
                Some(core::slice::from_raw_parts(
                    packed_ptr as *const PackedI8mmTile,
                    packed_len,
                ))
            };

            if batch_len <= MAX_BATCH_TILE {
                let mut tile_outs_stack: [&mut [f32]; MAX_BATCH_TILE] =
                    core::array::from_fn(|_| &mut [][..]);
                loop {
                    let start = next_row.fetch_add(tile_rows, Ordering::Relaxed);
                    if start >= total_rows {
                        return true;
                    }
                    let end = (start + tile_rows).min(total_rows);
                    let chunk_rows = end - start;
                    let w_chunk = &weights[start * row_bytes..end * row_bytes];
                    for (t, &ptr) in out_ptrs.iter().enumerate() {
                        tile_outs_stack[t] =
                            core::slice::from_raw_parts_mut(ptr.add(start), chunk_rows);
                    }
                    if matvec_rows_batch_chunk(
                        qtype,
                        w_chunk,
                        row_bytes,
                        chunk_rows,
                        xs_f32,
                        acts_q8,
                        #[cfg(target_arch = "aarch64")]
                        packed_opt,
                        &mut tile_outs_stack[..batch_len],
                        isa,
                    )
                    .is_err()
                    {
                        return false;
                    }
                }
            } else {
                let mut tile_outs_vec: Vec<&mut [f32]> = Vec::with_capacity(batch_len);
                loop {
                    let start = next_row.fetch_add(tile_rows, Ordering::Relaxed);
                    if start >= total_rows {
                        return true;
                    }
                    let end = (start + tile_rows).min(total_rows);
                    let chunk_rows = end - start;
                    let w_chunk = &weights[start * row_bytes..end * row_bytes];
                    tile_outs_vec.clear();
                    for &ptr in out_ptrs {
                        tile_outs_vec
                            .push(core::slice::from_raw_parts_mut(ptr.add(start), chunk_rows));
                    }
                    if matvec_rows_batch_chunk(
                        qtype,
                        w_chunk,
                        row_bytes,
                        chunk_rows,
                        xs_f32,
                        acts_q8,
                        #[cfg(target_arch = "aarch64")]
                        packed_opt,
                        &mut tile_outs_vec,
                        isa,
                    )
                    .is_err()
                    {
                        return false;
                    }
                }
            }
        }
    }
}

impl BatchMatvecPool {
    fn global() -> &'static Self {
        static POOL: OnceLock<BatchMatvecPool> = OnceLock::new();
        POOL.get_or_init(|| BatchMatvecPool {
            dispatch_lock: Mutex::new(BatchPoolDispatch {
                workers: Vec::new(),
                #[cfg(target_arch = "aarch64")]
                packed_tiles: Vec::new(),
            }),
            shared: Arc::new(BatchPoolShared {
                gen_and_limit: BatchCachePadded(AtomicU64::new(0)),
                active_workers: BatchCachePadded(AtomicUsize::new(0)),
                next_row: BatchCachePadded(AtomicUsize::new(0)),
                sleeping_mask: AtomicU32::new(0),
                contended_countdown: AtomicU32::new(0),
                main_waiting: AtomicBool::new(false),
                had_error: AtomicBool::new(false),
                job: UnsafeCell::new(None),
                park_mu: Mutex::new(()),
                park_cv: Condvar::new(),
                done_mu: Mutex::new(()),
                done_cv: Condvar::new(),
            }),
        })
    }

    fn ensure_workers_locked(&self, dispatch: &mut BatchPoolDispatch, needed_workers: usize) {
        let target = needed_workers.min(MAX_BATCH_POOL_WORKERS);
        if dispatch.workers.len() >= target {
            return;
        }
        let (current_gen, _) =
            unpack_gen_limit(self.shared.gen_and_limit.0.load(Ordering::Relaxed));
        for worker_idx in dispatch.workers.len()..target {
            let s = Arc::clone(&self.shared);
            let my_bit = 1u32 << worker_idx;
            let spawn_res = thread::Builder::new()
                .name(format!("selfware-kquant-w{worker_idx}"))
                .spawn(move || {
                    let mut seen_gen = current_gen;
                    loop {
                        // Phase 1+2: Adaptive bounded lock-free spin.
                        let contended = s.contended_countdown.load(Ordering::Relaxed) > 0;
                        let fast_limit = if contended {
                            BATCH_CONTENDED_SPIN_ITERS
                        } else {
                            BATCH_POOL_FAST_SPIN_ITERS
                        };
                        let mut spins = 0u32;
                        let mut spin_start: Option<std::time::Instant> = None;
                        let budget =
                            std::time::Duration::from_micros(BATCH_POOL_SPIN_BUDGET_MICROS);
                        loop {
                            let (g, limit) =
                                unpack_gen_limit(s.gen_and_limit.0.load(Ordering::Acquire));
                            if g != seen_gen {
                                seen_gen = g;
                                if worker_idx < limit {
                                    break;
                                }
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
                                    s.sleeping_mask.fetch_or(my_bit, Ordering::SeqCst);
                                    loop {
                                        let (g2, limit2) = unpack_gen_limit(
                                            s.gen_and_limit.0.load(Ordering::SeqCst),
                                        );
                                        if g2 != seen_gen {
                                            seen_gen = g2;
                                            if worker_idx < limit2 {
                                                s.sleeping_mask
                                                    .fetch_and(!my_bit, Ordering::Relaxed);
                                                break;
                                            }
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

                        // SAFETY: `seen_gen` with `worker_idx < limit` synchronizes-with
                        // main thread's `job` publication before `gen_and_limit.store(SeqCst)`.
                        let job = unsafe { *s.job.get() };
                        let _finish = BatchWorkerFinishGuard { shared: &s };
                        if let Some(j) = job {
                            // Catch unwinds so a panicking worker records an error without dying
                            // permanently and deadlocking subsequent generations.
                            let ok =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                                    execute_batch_pool_job_dynamic(j, &s.next_row.0)
                                }))
                                .unwrap_or(false);
                            if !ok {
                                s.had_error.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                });
            match spawn_res {
                Ok(handle) => dispatch.workers.push(handle),
                Err(_) => break,
            }
        }
    }

    /// Execute `job` across `needed_workers` persistent pool workers plus the
    /// calling thread. Caller MUST already hold `dispatch_lock` and keep all
    /// memory referenced by `job` alive until this function returns.
    unsafe fn run_job_locked(
        &self,
        dispatch: &mut BatchPoolDispatch,
        job: BatchPoolJob,
        needed_workers: usize,
    ) -> Result<()> {
        self.ensure_workers_locked(dispatch, needed_workers);
        let active_n = needed_workers.min(dispatch.workers.len());
        if active_n == 0 {
            self.shared.next_row.0.store(0, Ordering::Relaxed);
            if !execute_batch_pool_job_dynamic(job, &self.shared.next_row.0) {
                bail!("k_quants pool kernel error");
            }
            return Ok(());
        }

        // SAFETY: Caller holds `dispatch_lock` and `active_workers == 0`.
        *self.shared.job.get() = Some(job);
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
            .store(active_n, Ordering::Relaxed);

        let (prev_gen, _) = unpack_gen_limit(self.shared.gen_and_limit.0.load(Ordering::Relaxed));
        let next_gen = prev_gen.wrapping_add(1) & ((1u64 << 56) - 1);
        self.shared
            .gen_and_limit
            .0
            .store(pack_gen_limit(next_gen, active_n), Ordering::SeqCst);

        let needed_mask = (1u32 << active_n) - 1;
        if (self.shared.sleeping_mask.load(Ordering::SeqCst) & needed_mask) != 0 {
            let _guard = self
                .shared
                .park_mu
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            self.shared.park_cv.notify_all();
        }

        let main_ok = {
            let _wait_guard = BatchMainWaitGuard {
                shared: &self.shared,
            };
            execute_batch_pool_job_dynamic(job, &self.shared.next_row.0)
        };

        if !main_ok || self.shared.had_error.load(Ordering::Relaxed) {
            bail!("k_quants persistent pool kernel error");
        }
        Ok(())
    }
}

#[inline]
fn compute_dynamic_tile_rows(out_rows: usize, threads: usize) -> usize {
    let raw = (out_rows / (threads * 4)).clamp(16, 128);
    (raw + 3) & !3
}

#[cfg(target_arch = "aarch64")]
#[inline]
fn should_pack_i8mm_batch(qtype: GgmlType, out_rows: usize, batch_len: usize, isa: CpuIsa) -> bool {
    isa == CpuIsa::Arm64NeonI8mm
        && out_rows >= 4
        && batch_len >= 2
        && has_fused_q8_batch_kernel(qtype)
        && std::arch::is_aarch64_feature_detected!("neon")
        && std::arch::is_aarch64_feature_detected!("i8mm")
}

#[allow(clippy::too_many_arguments)]
fn matvec_parallel_with_act_validated(
    qtype: GgmlType,
    weight_raw: &[u8],
    row_bytes: usize,
    rows: usize,
    x: &[f32],
    act_q8: &Q8_0Activation,
    out: &mut [f32],
    isa: CpuIsa,
    num_threads: usize,
) -> Result<()> {
    let threads = num_threads.clamp(1, MAX_BATCH_POOL_WORKERS + 1).min(rows);
    let tile_rows = compute_dynamic_tile_rows(rows, threads);
    let num_tiles = rows.div_ceil(tile_rows);
    let effective_threads = threads.min(num_tiles);

    if effective_threads <= 1 {
        return matvec_rows_q8_0(qtype, weight_raw, row_bytes, x, act_q8, out, isa);
    }

    let pool = BatchMatvecPool::global();
    let mut dispatch = match pool.dispatch_lock.try_lock() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => {
            // Concurrent caller (e.g., parallel unit tests): execute inline to
            // avoid deadlock, lock stalls, or core oversubscription.
            return matvec_rows_q8_0(qtype, weight_raw, row_bytes, x, act_q8, out, isa);
        }
    };

    let job = BatchPoolJob::Single {
        w_ptr: weight_raw.as_ptr() as usize,
        w_len: weight_raw.len(),
        x_ptr: x.as_ptr() as usize,
        x_len: x.len(),
        act_q8_ptr: (act_q8 as *const Q8_0Activation) as usize,
        out_ptr: out.as_mut_ptr() as usize,
        row_bytes,
        qtype,
        isa,
        total_rows: rows,
        tile_rows,
    };
    // SAFETY: `weight_raw`, `x`, `act_q8`, and `out` stay live until `run_job_locked` finishes.
    unsafe { pool.run_job_locked(&mut dispatch, job, effective_threads - 1) }
}

/// Multi-threaded CPU batched prefill GEMM accepting caller-prepared
/// [`Q8_0Activation`] vectors so projections sharing the same input (e.g.,
/// Attention `Q + K + V [+ gate]` and FFN `gate + up`) quantize activations
/// **once** instead of once per weight matrix.
///
/// - Uses a zero-external-crate persistent dynamic-work-stealing `std::thread`
///   pool (`BatchMatvecPool`) with 4-row-aligned atomic tiles (zero per-call
///   `pthread_create` overhead and zero big.LITTLE straggler barrier stalls).
/// - On `aarch64` CPUs with ARMv8.6/v9 `i8mm`, pre-packs activation pairs once
///   per call and dispatches 4-row × B-token `smmla` register-tiled kernels
///   across `IQ4_XS`, `Q6_K`, `Q5_K`, `Q4_K`, `Q8_0`, `Q4_0`, and `IQ4_NL`,
///   falling back cleanly to 4-row `dotprod` (`sdot`), NEON, and scalar.
/// - Produces bit-exact (`0 ULP`) results relative to [`matvec_parallel`] on
///   all `Q8_0`-activation formats.
#[allow(clippy::too_many_arguments)]
pub fn matvec_batch_q8_0_with_acts(
    qtype: GgmlType,
    weights: &[u8],
    out_rows: usize,
    in_cols: usize,
    xs_f32: &[&[f32]],
    acts_q8: &[Q8_0Activation],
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

    let uses_q8 = uses_q8_0_activation(qtype);
    if uses_q8 {
        ensure!(
            acts_q8.len() == batch_len,
            "matvec_batch_q8_0_with_acts Q8_0Activation count {} != batch len {batch_len}",
            acts_q8.len()
        );
        for (t, act) in acts_q8.iter().enumerate() {
            ensure!(
                act.len() == in_cols,
                "matvec_batch_q8_0_with_acts token {t} Q8_0Activation length {} != in_cols {in_cols}",
                act.len()
            );
        }
    }
    if batch_len == 1 {
        let dummy = Q8_0Activation::new();
        let act_ref = if uses_q8 { &acts_q8[0] } else { &dummy };
        return matvec_parallel_with_act_validated(
            qtype,
            weights,
            row_bytes,
            out_rows,
            xs_f32[0],
            act_ref,
            outs[0],
            isa,
            num_threads,
        );
    }

    let acts_slice: &[Q8_0Activation] = if uses_q8 { acts_q8 } else { &[] };
    let total_work = out_rows.saturating_mul(in_cols).saturating_mul(batch_len);
    let requested_threads = if out_rows < 8 && total_work < 16_384 {
        1
    } else {
        num_threads
            .clamp(1, MAX_BATCH_POOL_WORKERS + 1)
            .min(out_rows)
    };
    let tile_rows = compute_dynamic_tile_rows(out_rows, requested_threads);
    let num_tiles = out_rows.div_ceil(tile_rows);
    let effective_threads = requested_threads.min(num_tiles);

    if effective_threads <= 1 {
        #[cfg(target_arch = "aarch64")]
        let local_packed = if should_pack_i8mm_batch(qtype, out_rows, batch_len, isa) {
            let mut tiles = Vec::new();
            pack_i8mm_tiles_into(&mut tiles, qtype, acts_slice);
            Some(tiles)
        } else {
            None
        };
        return matvec_rows_batch_chunk(
            qtype,
            weights,
            row_bytes,
            out_rows,
            xs_f32,
            acts_slice,
            #[cfg(target_arch = "aarch64")]
            local_packed.as_deref(),
            outs,
            isa,
        );
    }

    let pool = BatchMatvecPool::global();
    let mut dispatch = match pool.dispatch_lock.try_lock() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => {
            // Concurrent caller (e.g., parallel unit tests): execute inline safely.
            #[cfg(target_arch = "aarch64")]
            let local_packed = if should_pack_i8mm_batch(qtype, out_rows, batch_len, isa) {
                let mut tiles = Vec::new();
                pack_i8mm_tiles_into(&mut tiles, qtype, acts_slice);
                Some(tiles)
            } else {
                None
            };
            return matvec_rows_batch_chunk(
                qtype,
                weights,
                row_bytes,
                out_rows,
                xs_f32,
                acts_slice,
                #[cfg(target_arch = "aarch64")]
                local_packed.as_deref(),
                outs,
                isa,
            );
        }
    };

    #[cfg(target_arch = "aarch64")]
    let (packed_ptr, packed_len) = if should_pack_i8mm_batch(qtype, out_rows, batch_len, isa) {
        pack_i8mm_tiles_into(&mut dispatch.packed_tiles, qtype, acts_slice);
        let n_tiles = batch_len.div_ceil(MAX_BATCH_TILE);
        (dispatch.packed_tiles.as_ptr() as usize, n_tiles)
    } else {
        (0usize, 0usize)
    };

    let mut out_ptrs_stack = [core::ptr::null_mut::<f32>(); MAX_BATCH_TILE];
    let mut out_ptrs_vec = Vec::new();
    let out_ptrs_ptr = if batch_len <= MAX_BATCH_TILE {
        for (t, out) in outs.iter_mut().enumerate() {
            out_ptrs_stack[t] = out.as_mut_ptr();
        }
        out_ptrs_stack.as_ptr() as usize
    } else {
        out_ptrs_vec.reserve(batch_len);
        for out in outs.iter_mut() {
            out_ptrs_vec.push(out.as_mut_ptr());
        }
        out_ptrs_vec.as_ptr() as usize
    };

    let job = BatchPoolJob::Batch {
        w_ptr: weights.as_ptr() as usize,
        w_len: weights.len(),
        xs_ptr: xs_f32.as_ptr() as usize,
        xs_len: xs_f32.len(),
        acts_ptr: acts_slice.as_ptr() as usize,
        acts_len: acts_slice.len(),
        out_ptrs_ptr,
        batch_len,
        #[cfg(target_arch = "aarch64")]
        packed_ptr,
        #[cfg(target_arch = "aarch64")]
        packed_len,
        row_bytes,
        qtype,
        isa,
        total_rows: out_rows,
        tile_rows,
    };

    // SAFETY: `weights`, `xs_f32`, `acts_slice`, `dispatch.packed_tiles`,
    // `out_ptrs_*`, and `outs` remain live until `run_job_locked` returns.
    unsafe { pool.run_job_locked(&mut dispatch, job, effective_threads - 1) }
}

/// Multi-threaded CPU batched prefill GEMM: computes `outs[t][r] = dot(W[r], xs_f32[t])`
/// for all `t in 0..xs_f32.len()` while reading each quantized weight tile ONCE
/// per `<= 16`-token micro-batch across AVX-512VNNI, AVX2, ARM64 NEON
/// (`i8mm` `smmla` / `dotprod` `sdot` / `vmull`), and Scalar.
///
/// - Pre-quantizes all `B = xs_f32.len()` activation vectors once into
///   `Vec<Q8_0Activation>` when [`uses_q8_0_activation`] is `true` (use
///   [`matvec_batch_q8_0_with_acts`] to share pre-quantized activations across
///   multiple projections with the same input).
/// - Dispatches 4-row-aligned dynamic atomic tiles across a persistent
///   `std::thread` pool (zero per-call `pthread_create` overhead).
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
    for (t, x) in xs_f32.iter().enumerate() {
        ensure!(
            x.len() == in_cols,
            "matvec_batch_q8_0 token {t} activation length {} != in_cols {in_cols}",
            x.len()
        );
    }

    let acts_q8: Vec<Q8_0Activation> =
        if !xs_f32.is_empty() && out_rows > 0 && in_cols > 0 && uses_q8_0_activation(qtype) {
            let mut acts = Vec::with_capacity(xs_f32.len());
            for &x in xs_f32 {
                acts.push(Q8_0Activation::quantize(x)?);
            }
            acts
        } else {
            Vec::new()
        };

    matvec_batch_q8_0_with_acts(
        qtype,
        weights,
        out_rows,
        in_cols,
        xs_f32,
        &acts_q8,
        outs,
        isa,
        num_threads,
    )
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
            if std::arch::is_aarch64_feature_detected!("i8mm") {
                isas.push(CpuIsa::Arm64NeonI8mm);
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
            (GgmlType::Q2K, QK_Q2_K, BYTES_Q2_K, &[80, 82]),
            (GgmlType::Q3K, QK_Q3_K, BYTES_Q3_K, &[108]),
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
            (GgmlType::Q2K, QK_Q2_K, BYTES_Q2_K, &[80, 82]),
            (GgmlType::Q3K, QK_Q3_K, BYTES_Q3_K, &[108]),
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
        let num_threads = detect_physical_pcore_threads().min(8);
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

    #[cfg(target_arch = "aarch64")]
    #[test]
    fn neon_smmla_s32_lane_layout_matches_scalar_exactly() {
        if !std::arch::is_aarch64_feature_detected!("neon")
            || !std::arch::is_aarch64_feature_detected!("i8mm")
        {
            return;
        }
        use std::arch::aarch64::*;

        let mut rng = Rng::new(0x18AA_5A5A_2026);
        for case in 0..64 {
            let mut a = [0i8; 16];
            let mut b = [0i8; 16];
            let mut init = [0i32; 4];
            for i in 0..16 {
                a[i] = if case == 0 && i == 0 {
                    i8::MIN
                } else if case == 0 && i == 8 {
                    i8::MAX
                } else {
                    rng.next_u8() as i8
                };
                b[i] = if case == 0 && i == 0 {
                    i8::MIN
                } else {
                    rng.next_u8() as i8
                };
            }
            for v in &mut init {
                *v = (rng.next_u64() as i32) / 1024;
            }

            let mut expected = init;
            for k in 0..8 {
                expected[0] += i32::from(a[k]) * i32::from(b[k]);
                expected[1] += i32::from(a[k]) * i32::from(b[8 + k]);
                expected[2] += i32::from(a[8 + k]) * i32::from(b[k]);
                expected[3] += i32::from(a[8 + k]) * i32::from(b[8 + k]);
            }

            let mut got = [0i32; 4];
            // SAFETY: NEON + i8mm detected above.
            unsafe {
                let acc = neon_smmla_s32(
                    vld1q_s32(init.as_ptr()),
                    vld1q_s8(a.as_ptr()),
                    vld1q_s8(b.as_ptr()),
                );
                vst1q_s32(got.as_mut_ptr(), acc);
            }
            assert_eq!(
                got, expected,
                "neon_smmla_s32 lane mismatch on case {case}: got={got:?} expected={expected:?}"
            );
        }
    }

    #[test]
    fn matvec_batch_i8mm_and_dotprod_4row_exact_parity_all_shapes_and_widths() {
        let mut rng = Rng::new(0x5AA1_A400_C0DE);
        let isas = active_test_isas();
        let cols = 512usize;
        let max_b = 19usize; // exercises B = 1,2,3,4,7,8,12,16 and multi-tile B = 19 (> MAX_BATCH_TILE=16)

        let x_vecs: Vec<Vec<f32>> = (0..max_b)
            .map(|_| make_random_activations(&mut rng, cols))
            .collect();
        let all_acts: Vec<Q8_0Activation> = x_vecs
            .iter()
            .map(|x| Q8_0Activation::quantize(x).unwrap())
            .collect();

        let hot_formats: &[(GgmlType, usize, usize, &[usize])] = &[
            (GgmlType::Iq4Xs, QK_IQ4_XS, BYTES_IQ4_XS, &[0]),
            (GgmlType::Iq3S, QK_IQ3_S, BYTES_IQ3_S, &[0]),
            (GgmlType::Q6K, QK_Q6_K, BYTES_Q6_K, &[208]),
            (GgmlType::Q5K, QK_Q5_K, BYTES_Q5_K, &[0, 2]),
            (GgmlType::Q4K, QK_Q4_K, BYTES_Q4_K, &[0, 2]),
            (GgmlType::Q3K, QK_Q3_K, BYTES_Q3_K, &[108]),
            (GgmlType::Q2K, QK_Q2_K, BYTES_Q2_K, &[80, 82]),
            (GgmlType::Q8_0, QK_Q8_0, BYTES_Q8_0, &[0]),
            (GgmlType::Q4_0, QK_Q4_0, BYTES_Q4_0, &[0]),
            (GgmlType::Iq4Nl, QK_IQ4_NL, BYTES_IQ4_NL, &[0]),
        ];

        for &(qtype, qk, bsz, f16_offs) in hot_formats {
            let blocks_per_row = cols / qk;
            let row_bytes = row_byte_size(qtype, cols).unwrap();
            for &out_rows in &[1usize, 3, 5, 17, 64] {
                let mut weights =
                    make_random_blocks(&mut rng, out_rows * blocks_per_row, bsz, f16_offs);
                if qtype == GgmlType::Q8_0 {
                    for r in 0..out_rows {
                        for b in 0..blocks_per_row {
                            weights[r * row_bytes + b * BYTES_Q8_0 + 2] = (-128i8) as u8;
                        }
                    }
                }

                // Exact scalar single-token reference for all `max_b` tokens.
                let mut scalar_refs: Vec<Vec<f32>> =
                    (0..max_b).map(|_| vec![0.0f32; out_rows]).collect();
                for t in 0..max_b {
                    matvec_parallel(
                        qtype,
                        &weights,
                        out_rows,
                        cols,
                        &x_vecs[t],
                        &mut scalar_refs[t],
                        CpuIsa::Scalar,
                        1,
                    )
                    .unwrap();
                }

                for &isa in &isas {
                    for &b_len in &[1usize, 2, 3, 4, 7, 8, 12, 16, 19] {
                        let xs_refs: Vec<&[f32]> =
                            x_vecs[..b_len].iter().map(Vec::as_slice).collect();
                        let acts_sub = &all_acts[..b_len];
                        for &num_threads in &[1usize, 4] {
                            let mut outs_vec: Vec<Vec<f32>> =
                                (0..b_len).map(|_| vec![0.0f32; out_rows]).collect();
                            let mut out_slices: Vec<&mut [f32]> =
                                outs_vec.iter_mut().map(Vec::as_mut_slice).collect();

                            matvec_batch_q8_0_with_acts(
                                qtype,
                                &weights,
                                out_rows,
                                cols,
                                &xs_refs,
                                acts_sub,
                                &mut out_slices,
                                isa,
                                num_threads,
                            )
                            .unwrap();

                            for t in 0..b_len {
                                for r in 0..out_rows {
                                    assert_eq!(
                                        outs_vec[t][r].to_bits(),
                                        scalar_refs[t][r].to_bits(),
                                        "{} 4-row batch bit mismatch (rows={out_rows}, B={b_len}, T={num_threads}, {isa:?}, tok={t}, row={r}): got={} want={}",
                                        qtype.name(),
                                        outs_vec[t][r],
                                        scalar_refs[t][r]
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        // Validation check: wrong `acts_q8` length must fail cleanly.
        let mut o0 = vec![0.0f32; 4];
        assert!(matvec_batch_q8_0_with_acts(
            GgmlType::Q8_0,
            &[0u8; 4 * BYTES_Q8_0],
            4,
            32,
            &[&[0.0; 32]],
            &[],
            &mut [o0.as_mut_slice()],
            detect_cpu_isa(),
            2,
        )
        .is_err());
    }

    #[test]
    fn matvec_batch_q8_0_concurrent_multi_thread_stress_no_deadlock_or_race() {
        let mut rng = Rng::new(0xC0AC_0001_57AA);
        let isa = detect_cpu_isa();
        let cols = 512usize;
        let rows = 69usize; // non-multiple of 4 and multi-tile
        let max_b = 16usize;

        let x_vecs: Vec<Vec<f32>> = (0..max_b)
            .map(|_| make_random_activations(&mut rng, cols))
            .collect();
        let acts: Vec<Q8_0Activation> = x_vecs
            .iter()
            .map(|x| Q8_0Activation::quantize(x).unwrap())
            .collect();

        let formats: Vec<(GgmlType, Vec<u8>, Vec<Vec<f32>>)> = [
            (GgmlType::Iq4Xs, QK_IQ4_XS, BYTES_IQ4_XS, &[0usize][..]),
            (GgmlType::Q6K, QK_Q6_K, BYTES_Q6_K, &[208usize][..]),
            (GgmlType::Q4K, QK_Q4_K, BYTES_Q4_K, &[0usize, 2][..]),
            (GgmlType::Q8_0, QK_Q8_0, BYTES_Q8_0, &[0usize][..]),
        ]
        .into_iter()
        .map(|(qtype, qk, bsz, offs)| {
            let weights = make_random_blocks(&mut rng, rows * (cols / qk), bsz, offs);
            let mut refs = (0..max_b).map(|_| vec![0.0f32; rows]).collect::<Vec<_>>();
            for t in 0..max_b {
                matvec_parallel(
                    qtype,
                    &weights,
                    rows,
                    cols,
                    &x_vecs[t],
                    &mut refs[t],
                    CpuIsa::Scalar,
                    1,
                )
                .unwrap();
            }
            (qtype, weights, refs)
        })
        .collect();

        let x_arc = Arc::new(x_vecs);
        let acts_arc = Arc::new(acts);
        let fmts_arc = Arc::new(formats);

        let mut handles = Vec::new();
        for tid in 0..8usize {
            let x_c = Arc::clone(&x_arc);
            let acts_c = Arc::clone(&acts_arc);
            let fmts_c = Arc::clone(&fmts_arc);
            handles.push(thread::spawn(move || {
                for iter in 0..24usize {
                    let (qtype, weights, refs) = &fmts_c[(tid + iter) % fmts_c.len()];
                    let b_len = [1usize, 3, 7, 8, 12, 16][(tid + iter) % 6];
                    let n_thr = [1usize, 2, 4, 8][(tid + iter) % 4];
                    let xs_refs: Vec<&[f32]> =
                        x_c[..b_len].iter().map(Vec::as_slice).collect();
                    let mut outs: Vec<Vec<f32>> =
                        (0..b_len).map(|_| vec![0.0f32; rows]).collect();
                    let mut out_slices: Vec<&mut [f32]> =
                        outs.iter_mut().map(Vec::as_mut_slice).collect();

                    if iter % 2 == 0 {
                        matvec_batch_q8_0(
                            *qtype,
                            weights,
                            rows,
                            cols,
                            &xs_refs,
                            &mut out_slices,
                            isa,
                            n_thr,
                        )
                        .unwrap();
                    } else {
                        matvec_batch_q8_0_with_acts(
                            *qtype,
                            weights,
                            rows,
                            cols,
                            &xs_refs,
                            &acts_c[..b_len],
                            &mut out_slices,
                            isa,
                            n_thr,
                        )
                        .unwrap();
                    }

                    for t in 0..b_len {
                        for r in 0..rows {
                            assert_eq!(
                                outs[t][r].to_bits(),
                                refs[t][r].to_bits(),
                                "concurrent mismatch tid={tid} iter={iter} {} B={b_len} T={n_thr} tok={t} row={r}",
                                qtype.name()
                            );
                        }
                    }
                }
            }));
        }

        for h in handles {
            h.join().expect("concurrent stress worker panicked");
        }
    }
}
