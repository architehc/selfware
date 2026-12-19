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
    advise_weight_region_dontneed, arm64_sme_svl_bytes, detect_mobile_all_core_threads,
    detect_mobile_ecore_cpu_ids, detect_mobile_pcore_threads, detect_physical_pcore_threads,
    host_has_arm64_sme2, parse_android_ecore_cpu_ids_with_cpu_parts, parse_android_pcore_count,
    pin_current_thread_to_mobile_ecores,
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
#[cfg(target_arch = "aarch64")]
use super::quant_kernels::{f16_to_f32_neon_fp16, f16x4_to_f32x4_neon_fp16};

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

/// OCP `MXFP4` (`ggml_type = 39`): 32 weights in 17 bytes (`1B E8M0 shared exponent + 16B FP4 E2M1 nibbles`).
pub const QK_MXFP4: usize = 32;
pub const BYTES_MXFP4: usize = 17;

/// `NVFP4` (`ggml_type = 40`): 64 weights in 36 bytes (`4B FP8 E4M3 sub-block scales + 32B FP4 E2M1 nibbles`).
pub const QK_NVFP4: usize = 64;
pub const BYTES_NVFP4: usize = 36;

/// Exact 16-entry OCP FP4 E2M1 lookup table doubled (`×2`) into signed integers
/// matching `kvalues_mxfp4` in upstream `ggml-quants.c` (`GGML_TYPE_MXFP4 = 39`).
/// Multiplying by `e8m0_to_f32_half(e) = 0.5 * 2^(e - 127)` yields the exact
/// OCP FP4 E2M1 values `{0, ±0.5, ±1.0, ±1.5, ±2.0, ±3.0, ±4.0, ±6.0} * 2^(e - 127)`
/// while keeping every dot product 100% in integer `vqtbl1q_s8` + `vdotq_s32` SIMD!
pub const KVALUES_MXFP4_X2: [i8; 16] = [0, 1, 2, 3, 4, 6, 8, 12, 0, -1, -2, -3, -4, -6, -8, -12];

/// Exact bit-for-bit match to `ggml_e8m0_to_fp32_half(uint8_t x) = 0.5 * 2^(x - 127)`.
#[inline]
pub fn e8m0_to_f32_half(x: u8) -> f32 {
    if x == 255 {
        return 0.0;
    }
    let bits: u32 = if x < 2 {
        0x0020_0000u32 << x
    } else {
        (u32::from(x) - 1) << 23
    };
    f32::from_bits(bits)
}

/// Convert unsigned FP8 E4M3 (`exp bias = 7`, `3 mantissa bits`) scale byte into `0.5 * scale`
/// for `NVFP4` (`KVALUES_MXFP4_X2` doubled integer dot products).
#[inline]
pub fn fp8_e4m3_to_f32_half(b: u8) -> f32 {
    let sign = (b & 0x80) != 0;
    let exp = (b >> 3) & 0x0F;
    let mant = b & 0x07;
    if exp == 0x0F && mant == 0x07 {
        return 0.0; // E4M3 NaN sentinel
    }
    let val = if exp == 0 {
        // Subnormal: (mant / 8) * 2^(1 - 7) = mant * 2^-9
        (mant as f32) * (1.0 / 512.0)
    } else {
        let e = i32::from(exp) - 7;
        (1.0 + (mant as f32) * 0.125) * f32::from_bits(((e + 127) as u32) << 23)
    };
    let half = 0.5 * val;
    if sign {
        -half
    } else {
        half
    }
}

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
pub(crate) unsafe fn neon_sdot_s32(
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
pub(crate) unsafe fn neon_smmla_s32(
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
    pub(crate) scales: Vec<f32>,
    /// Contiguous quantized activation values in `[-127, 127]` (`len == num_blocks * 32`).
    pub(crate) quants: Vec<i8>,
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
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            if std::arch::is_aarch64_feature_detected!("fp16") {
                // SAFETY: NEON + dotprod + fp16 verified above; lengths validated.
                return Ok(unsafe { vec_dot_q8_0_q8_0_neon_dotprod_fp16(w_raw, act, n_blocks) });
            }
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q8_0_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
#[target_feature(enable = "neon,dotprod,fp16")]
unsafe fn vec_dot_q8_0_q8_0_neon_dotprod_fp16(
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
        let d_w = f16_to_f32_neon_fp16(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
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
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q4_0_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q4_k_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q5_k_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_q6_k_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod checked above; lengths validated above.
            return Ok(unsafe { vec_dot_q3_k_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod checked above; lengths validated above.
            return Ok(unsafe { vec_dot_q2_k_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_iq4_nl_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod verified immediately above; lengths validated.
            return Ok(unsafe { vec_dot_iq4_xs_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            // SAFETY: NEON + dotprod detected above; lengths validated above.
            return Ok(unsafe { vec_dot_iq3_s_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
        if matches!(
            isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
// 3b. OCP MXFP4 (ggml_type = 39, 17 B / 32) & NVFP4 (ggml_type = 40, 36 B / 64)
// ============================================================================

/// Dequantize a single 17-byte OCP `MXFP4` block (`1B E8M0 + 16B FP4 E2M1 nibbles`)
/// into 32 `f32` values matching `ggml_dequantize_row_mxfp4` bit-for-bit.
#[inline]
pub fn dequantize_mxfp4_block(block: &[u8; BYTES_MXFP4], out: &mut [f32; QK_MXFP4]) {
    let d_half = e8m0_to_f32_half(block[0]);
    for j in 0..16 {
        let q = block[1 + j];
        out[j] = d_half * (KVALUES_MXFP4_X2[(q & 0x0F) as usize] as f32);
        out[16 + j] = d_half * (KVALUES_MXFP4_X2[(q >> 4) as usize] as f32);
    }
}

/// Dequantize a single 36-byte `NVFP4` block (`4B FP8 E4M3 scales + 32B FP4 E2M1 nibbles`)
/// into 64 `f32` values.
#[inline]
pub fn dequantize_nvfp4_block(block: &[u8; BYTES_NVFP4], out: &mut [f32; QK_NVFP4]) {
    for sb in 0..4 {
        let d_half = fp8_e4m3_to_f32_half(block[sb]);
        let q_base = 4 + sb * 8;
        let o_base = sb * 16;
        for j in 0..8 {
            let q = block[q_base + j];
            out[o_base + j] = d_half * (KVALUES_MXFP4_X2[(q & 0x0F) as usize] as f32);
            out[o_base + 8 + j] = d_half * (KVALUES_MXFP4_X2[(q >> 4) as usize] as f32);
        }
    }
}

/// Dot product between an OCP `MXFP4` weight row and an `f32` activation vector.
pub fn vec_dot_mxfp4_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_MXFP4),
        "MXFP4 weight buffer length {} is not a multiple of {BYTES_MXFP4}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_MXFP4;
    ensure!(
        x.len() == n_blocks * QK_MXFP4,
        "activation length {} does not match {} MXFP4 blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_MXFP4
    );
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_MXFP4];
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_MXFP4] = w_raw[b * BYTES_MXFP4..(b + 1) * BYTES_MXFP4]
            .try_into()
            .expect("exact MXFP4 block");
        dequantize_mxfp4_block(blk, &mut deq);
        total += dot_f32_slice(&deq, &x[b * QK_MXFP4..(b + 1) * QK_MXFP4], isa);
    }
    Ok(total)
}

#[inline]
fn vec_dot_mxfp4_q8_0_scalar(w_raw: &[u8], act: &Q8_0Activation, n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_MXFP4..(b + 1) * BYTES_MXFP4];
        let d_half = e8m0_to_f32_half(blk[0]);
        let dx = act.scales[b];
        let xq = &act.quants[b * QK_MXFP4..(b + 1) * QK_MXFP4];
        let mut acc = 0i32;
        for j in 0..16 {
            let q = blk[1 + j];
            acc += i32::from(KVALUES_MXFP4_X2[(q & 0x0F) as usize]) * i32::from(xq[j]);
            acc += i32::from(KVALUES_MXFP4_X2[(q >> 4) as usize]) * i32::from(xq[16 + j]);
        }
        total += (d_half * dx) * (acc as f32);
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_mxfp4_q8_0_neon_dotprod(
    w_raw: &[u8],
    act: &Q8_0Activation,
    n_blocks: usize,
) -> f32 {
    use std::arch::aarch64::*;
    let lut = vld1q_s8(KVALUES_MXFP4_X2.as_ptr());
    let mask = vdupq_n_u8(0x0F);
    let zero = vdupq_n_s32(0);
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let bp = w_raw.as_ptr().add(b * BYTES_MXFP4);
        let d_half = e8m0_to_f32_half(*bp);
        let dx = *act.scales.get_unchecked(b);
        let qv = vld1q_u8(bp.add(1));
        let lo = vqtbl1q_s8(lut, vandq_u8(qv, mask));
        let hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(qv));
        let xp = act.quants.as_ptr().add(b * QK_MXFP4);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let s0 = neon_sdot_s32(zero, lo, x0);
        let s1 = neon_sdot_s32(s0, hi, x1);
        total += (d_half * dx) * (vaddvq_s32(s1) as f32);
    }
    total
}

/// 8-row ARM64 NEON `+dotprod` OCP `MXFP4` (`17 B / 32 elems`) matvec kernel.
/// Reuses each 32-byte `Q8_0Activation` vector (`x0`, `x1`) across **8** `MXFP4` rows
/// simultaneously via `vqtbl1q_s8(KVALUES_MXFP4_X2)` + `neon_sdot_s32`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_8rows_mxfp4_q8_0_neon_dotprod(
    w_8rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 8] {
    use std::arch::aarch64::*;
    let lut = vld1q_s8(KVALUES_MXFP4_X2.as_ptr());
    let mask = vdupq_n_u8(0x0F);
    let zero = vdupq_n_s32(0);
    let base = w_8rows.as_ptr();
    let rows: [*const u8; 8] = [
        base,
        base.add(row_bytes),
        base.add(row_bytes * 2),
        base.add(row_bytes * 3),
        base.add(row_bytes * 4),
        base.add(row_bytes * 5),
        base.add(row_bytes * 6),
        base.add(row_bytes * 7),
    ];
    let mut tot0 = vdupq_n_f32(0.0);
    let mut tot1 = vdupq_n_f32(0.0);
    for b in 0..n_blocks {
        let dx = vdupq_n_f32(*act.scales.get_unchecked(b));
        let xp = act.quants.as_ptr().add(b * QK_MXFP4);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let boff = b * BYTES_MXFP4;

        let mut d0 = [0.0f32; 4];
        let mut s0 = [0i32; 4];
        for r in 0..4 {
            let bp = rows[r].add(boff);
            d0[r] = e8m0_to_f32_half(*bp);
            let qv = vld1q_u8(bp.add(1));
            let lo = vqtbl1q_s8(lut, vandq_u8(qv, mask));
            let hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(qv));
            let acc = neon_sdot_s32(neon_sdot_s32(zero, lo, x0), hi, x1);
            s0[r] = vaddvq_s32(acc);
        }
        let sc0 = vmulq_f32(vld1q_f32(d0.as_ptr()), dx);
        tot0 = vaddq_f32(tot0, vmulq_f32(sc0, vcvtq_f32_s32(vld1q_s32(s0.as_ptr()))));

        let mut d1 = [0.0f32; 4];
        let mut s1 = [0i32; 4];
        for r in 0..4 {
            let bp = rows[r + 4].add(boff);
            d1[r] = e8m0_to_f32_half(*bp);
            let qv = vld1q_u8(bp.add(1));
            let lo = vqtbl1q_s8(lut, vandq_u8(qv, mask));
            let hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(qv));
            let acc = neon_sdot_s32(neon_sdot_s32(zero, lo, x0), hi, x1);
            s1[r] = vaddvq_s32(acc);
        }
        let sc1 = vmulq_f32(vld1q_f32(d1.as_ptr()), dx);
        tot1 = vaddq_f32(tot1, vmulq_f32(sc1, vcvtq_f32_s32(vld1q_s32(s1.as_ptr()))));
    }
    let mut out = [0.0f32; 8];
    vst1q_f32(out.as_mut_ptr(), tot0);
    vst1q_f32(out.as_mut_ptr().add(4), tot1);
    out
}

/// Fast integer dot product between an OCP `MXFP4` weight row and a `Q8_0Activation`.
pub fn vec_dot_mxfp4_q8_0(w_raw: &[u8], act: &Q8_0Activation, isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_MXFP4),
        "MXFP4 weight buffer length {} is not a multiple of {BYTES_MXFP4}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_MXFP4;
    ensure!(
        act.len() == n_blocks * QK_MXFP4,
        "Q8_0Activation length {} does not match {} MXFP4 blocks ({})",
        act.len(),
        n_blocks,
        n_blocks * QK_MXFP4
    );
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            return Ok(unsafe { vec_dot_mxfp4_q8_0_neon_dotprod(w_raw, act, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_mxfp4_q8_0_scalar(w_raw, act, n_blocks))
}

/// Dot product between an `NVFP4` weight row and an `f32` activation vector.
pub fn vec_dot_nvfp4_f32(w_raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_NVFP4),
        "NVFP4 weight buffer length {} is not a multiple of {BYTES_NVFP4}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_NVFP4;
    ensure!(
        x.len() == n_blocks * QK_NVFP4,
        "activation length {} does not match {} NVFP4 blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_NVFP4
    );
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_NVFP4];
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_NVFP4] = w_raw[b * BYTES_NVFP4..(b + 1) * BYTES_NVFP4]
            .try_into()
            .expect("exact NVFP4 block");
        dequantize_nvfp4_block(blk, &mut deq);
        total += dot_f32_slice(&deq, &x[b * QK_NVFP4..(b + 1) * QK_NVFP4], isa);
    }
    Ok(total)
}

/// Fast integer dot product between an `NVFP4` weight row and a `Q8_0Activation`.
pub fn vec_dot_nvfp4_q8_0(w_raw: &[u8], act: &Q8_0Activation, _isa: CpuIsa) -> Result<f32> {
    ensure!(
        w_raw.len().is_multiple_of(BYTES_NVFP4),
        "NVFP4 weight buffer length {} is not a multiple of {BYTES_NVFP4}",
        w_raw.len()
    );
    let n_blocks = w_raw.len() / BYTES_NVFP4;
    ensure!(
        act.len() == n_blocks * QK_NVFP4,
        "Q8_0Activation length {} does not match {} NVFP4 blocks ({})",
        act.len(),
        n_blocks,
        n_blocks * QK_NVFP4
    );
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &w_raw[b * BYTES_NVFP4..(b + 1) * BYTES_NVFP4];
        for sb in 0..4 {
            let d_half = fp8_e4m3_to_f32_half(blk[sb]);
            let act_blk = b * 2 + (sb >> 1);
            let dx = act.scales[act_blk];
            let x_off = b * QK_NVFP4 + sb * 16;
            let q_base = 4 + sb * 8;
            let mut acc = 0i32;
            for j in 0..8 {
                let q = blk[q_base + j];
                acc += i32::from(KVALUES_MXFP4_X2[(q & 0x0F) as usize])
                    * i32::from(act.quants[x_off + j]);
                acc += i32::from(KVALUES_MXFP4_X2[(q >> 4) as usize])
                    * i32::from(act.quants[x_off + 8 + j]);
            }
            total += (d_half * dx) * (acc as f32);
        }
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
        GgmlType::Mxfp4 => (QK_MXFP4, BYTES_MXFP4),
        GgmlType::Nvfp4 => (QK_NVFP4, BYTES_NVFP4),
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
            | GgmlType::Mxfp4
            | GgmlType::Nvfp4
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
        GgmlType::Mxfp4 => {
            for (blk, out) in raw
                .as_chunks::<BYTES_MXFP4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_MXFP4>().0)
            {
                dequantize_mxfp4_block(blk, out);
            }
        }
        GgmlType::Nvfp4 => {
            for (blk, out) in raw
                .as_chunks::<BYTES_NVFP4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<QK_NVFP4>().0)
            {
                dequantize_nvfp4_block(blk, out);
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
        GgmlType::Mxfp4 => vec_dot_mxfp4_f32(raw, x, isa),
        GgmlType::Nvfp4 => vec_dot_nvfp4_f32(raw, x, isa),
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
        GgmlType::Mxfp4 => vec_dot_mxfp4_q8_0(raw, act_q8, isa),
        GgmlType::Nvfp4 => vec_dot_nvfp4_q8_0(raw, act_q8, isa),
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

/// ARMv8.2-A `neon+dotprod+fp16` 4-row `Q8_0 × Q8_0` kernel: replaces 4 branching
/// software `f16_to_f32` scale conversions + 4 `vsetq_lane_f32` inserts per block
/// with ONE 2-instruction `fmov + fcvtl v.4s, v.4h`, preserving bit-exact (`to_bits()`)
/// parity with single-row `vec_dot_q8_0_q8_0`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod,fp16")]
unsafe fn vec_dot_4rows_q8_0_q8_0_neon_dotprod_fp16(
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
        let dw_v = f16x4_to_f32x4_neon_fp16(
            u16::from_le_bytes([*p0, *p0.add(1)]),
            u16::from_le_bytes([*p1, *p1.add(1)]),
            u16::from_le_bytes([*p2, *p2.add(1)]),
            u16::from_le_bytes([*p3, *p3.add(1)]),
        );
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

/// 8-row ARM64 NEON `dotprod` + ARMv8.2 `+fp16` (`fcvtl`) `Q8_0` matvec kernel.
///
/// Reuses each 32-byte `Q8_0Activation` vector (`x0`, `x1`) across **8** weight rows
/// simultaneously (halving L1 activation traffic across all 126 transformer layer
/// projections in FunctionGemma `Q8L-EMBQ4` and `Q8_0` GGUFs) with 2× vectorized
/// `f16x4_to_f32x4_neon_fp16` (`fcvtl`) scale unpacking and L1 prefetching.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod,fp16")]
unsafe fn vec_dot_8rows_q8_0_q8_0_neon_dotprod_fp16(
    w_8rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 8] {
    use std::arch::aarch64::*;
    let base = w_8rows.as_ptr();
    let r0 = base;
    let r1 = base.add(row_bytes);
    let r2 = base.add(2 * row_bytes);
    let r3 = base.add(3 * row_bytes);
    let r4 = base.add(4 * row_bytes);
    let r5 = base.add(5 * row_bytes);
    let r6 = base.add(6 * row_bytes);
    let r7 = base.add(7 * row_bytes);
    let mut totals_lo = vdupq_n_f32(0.0);
    let mut totals_hi = vdupq_n_f32(0.0);
    let zero = vdupq_n_s32(0);
    for b in 0..n_blocks {
        if b + 4 < n_blocks {
            let pf_off = (b + 4) * BYTES_Q8_0;
            prefetch_l1(r0.add(pf_off));
            prefetch_l1(r1.add(pf_off));
            prefetch_l1(r2.add(pf_off));
            prefetch_l1(r3.add(pf_off));
            prefetch_l1(r4.add(pf_off));
            prefetch_l1(r5.add(pf_off));
            prefetch_l1(r6.add(pf_off));
            prefetch_l1(r7.add(pf_off));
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
        let dw_lo = f16x4_to_f32x4_neon_fp16(
            u16::from_le_bytes([*p0, *p0.add(1)]),
            u16::from_le_bytes([*p1, *p1.add(1)]),
            u16::from_le_bytes([*p2, *p2.add(1)]),
            u16::from_le_bytes([*p3, *p3.add(1)]),
        );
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
        let dots_lo = vcvtq_f32_s32(neon_hsum_4x_s32(acc0, acc1, acc2, acc3));
        totals_lo = vaddq_f32(totals_lo, vmulq_f32(vmulq_f32(dw_lo, d_x_v), dots_lo));

        let p4 = r4.add(off);
        let p5 = r5.add(off);
        let p6 = r6.add(off);
        let p7 = r7.add(off);
        let dw_hi = f16x4_to_f32x4_neon_fp16(
            u16::from_le_bytes([*p4, *p4.add(1)]),
            u16::from_le_bytes([*p5, *p5.add(1)]),
            u16::from_le_bytes([*p6, *p6.add(1)]),
            u16::from_le_bytes([*p7, *p7.add(1)]),
        );
        let q4 = p4.add(2) as *const i8;
        let q5 = p5.add(2) as *const i8;
        let q6 = p6.add(2) as *const i8;
        let q7 = p7.add(2) as *const i8;
        let acc4 = neon_sdot_s32(
            neon_sdot_s32(zero, vld1q_s8(q4), x0),
            vld1q_s8(q4.add(16)),
            x1,
        );
        let acc5 = neon_sdot_s32(
            neon_sdot_s32(zero, vld1q_s8(q5), x0),
            vld1q_s8(q5.add(16)),
            x1,
        );
        let acc6 = neon_sdot_s32(
            neon_sdot_s32(zero, vld1q_s8(q6), x0),
            vld1q_s8(q6.add(16)),
            x1,
        );
        let acc7 = neon_sdot_s32(
            neon_sdot_s32(zero, vld1q_s8(q7), x0),
            vld1q_s8(q7.add(16)),
            x1,
        );
        let dots_hi = vcvtq_f32_s32(neon_hsum_4x_s32(acc4, acc5, acc6, acc7));
        totals_hi = vaddq_f32(totals_hi, vmulq_f32(vmulq_f32(dw_hi, d_x_v), dots_hi));
    }
    let mut totals = [0.0f32; 8];
    vst1q_f32(totals.as_mut_ptr(), totals_lo);
    vst1q_f32(totals.as_mut_ptr().add(4), totals_hi);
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
        let bsum8_v = vdupq_n_s32(*act.bsums.get_unchecked(b) << 3);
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

        // Exact identity: sum((q_u4 - 8) * x) == sum(q_u4 * x) - 8 * sum(x)
        // since q_u4 in 0..=15 fits in i8; eliminates 8 `vsubq_s8` ops per block.
        let acc0 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw0, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0)),
            x1,
        );
        let acc1 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw1, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1)),
            x1,
        );
        let acc2 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw2, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw2)),
            x1,
        );
        let acc3 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw3, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw3)),
            x1,
        );

        let dots = vcvtq_f32_s32(vsubq_s32(neon_hsum_4x_s32(acc0, acc1, acc2, acc3), bsum8_v));
        totals_v = vaddq_f32(totals_v, vmulq_f32(vmulq_f32(dw_v, d_x_v), dots));
    }
    let mut totals = [0.0f32; 4];
    vst1q_f32(totals.as_mut_ptr(), totals_v);
    totals
}

/// ARMv8.2-A `neon+dotprod+fp16` 4-row `Q4_0 × Q8_0` kernel operating on four
/// arbitrary row pointers `(r0..r3)` (used both for contiguous 4-row tiles and
/// for gathered vocabulary-shortlist `lm_head` rows): uses `f16x4_to_f32x4_neon_fp16`
/// and precomputed `bsum_x` (`-8 * sum(x)`), preserving bit-exact (`to_bits()`)
/// parity with single-row `vec_dot_q4_0_q8_0`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod,fp16")]
unsafe fn vec_dot_4rows_q4_0_q8_0_ptrs_neon_dotprod_fp16(
    r0: *const u8,
    r1: *const u8,
    r2: *const u8,
    r3: *const u8,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let mut totals_v = vdupq_n_f32(0.0);
    let mask = vdupq_n_u8(0x0f);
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
        let bsum8_v = vdupq_n_s32(*act.bsums.get_unchecked(b) << 3);
        let xp = act.quants.as_ptr().add(b * QK_Q4_0);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let off = b * BYTES_Q4_0;
        let p0 = r0.add(off);
        let p1 = r1.add(off);
        let p2 = r2.add(off);
        let p3 = r3.add(off);
        let dw_v = f16x4_to_f32x4_neon_fp16(
            u16::from_le_bytes([*p0, *p0.add(1)]),
            u16::from_le_bytes([*p1, *p1.add(1)]),
            u16::from_le_bytes([*p2, *p2.add(1)]),
            u16::from_le_bytes([*p3, *p3.add(1)]),
        );
        let raw0 = vld1q_u8(p0.add(2));
        let raw1 = vld1q_u8(p1.add(2));
        let raw2 = vld1q_u8(p2.add(2));
        let raw3 = vld1q_u8(p3.add(2));
        let acc0 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw0, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0)),
            x1,
        );
        let acc1 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw1, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1)),
            x1,
        );
        let acc2 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw2, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw2)),
            x1,
        );
        let acc3 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw3, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw3)),
            x1,
        );
        let dots = vcvtq_f32_s32(vsubq_s32(neon_hsum_4x_s32(acc0, acc1, acc2, acc3), bsum8_v));
        totals_v = vaddq_f32(totals_v, vmulq_f32(vmulq_f32(dw_v, d_x_v), dots));
    }
    let mut totals = [0.0f32; 4];
    vst1q_f32(totals.as_mut_ptr(), totals_v);
    totals
}

/// ARMv8.2-A `neon+dotprod+fp16` **8-row** `Q4_0 × Q8_0` microkernel: halves
/// activation loads (`x0`, `x1`, `d_x`, `bsum_x`) and loop control across the
/// `262,144 × 640` tied `Q4_0` `lm_head`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod,fp16")]
unsafe fn vec_dot_8rows_q4_0_q8_0_neon_dotprod_fp16(
    w_8rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 8] {
    use std::arch::aarch64::*;
    let r0 = w_8rows.as_ptr();
    let r1 = r0.add(row_bytes);
    let r2 = r0.add(2 * row_bytes);
    let r3 = r0.add(3 * row_bytes);
    let r4 = r0.add(4 * row_bytes);
    let r5 = r0.add(5 * row_bytes);
    let r6 = r0.add(6 * row_bytes);
    let r7 = r0.add(7 * row_bytes);
    let mut totals_lo = vdupq_n_f32(0.0);
    let mut totals_hi = vdupq_n_f32(0.0);
    let mask = vdupq_n_u8(0x0f);
    let zero = vdupq_n_s32(0);
    for b in 0..n_blocks {
        if b + 4 < n_blocks {
            let pf_off = (b + 4) * BYTES_Q4_0;
            prefetch_l1(r0.add(pf_off));
            prefetch_l1(r1.add(pf_off));
            prefetch_l1(r2.add(pf_off));
            prefetch_l1(r3.add(pf_off));
            prefetch_l1(r4.add(pf_off));
            prefetch_l1(r5.add(pf_off));
            prefetch_l1(r6.add(pf_off));
            prefetch_l1(r7.add(pf_off));
        }
        let d_x_v = vdupq_n_f32(*act.scales.get_unchecked(b));
        let bsum8_v = vdupq_n_s32(*act.bsums.get_unchecked(b) << 3);
        let xp = act.quants.as_ptr().add(b * QK_Q4_0);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let off = b * BYTES_Q4_0;

        let p0 = r0.add(off);
        let p1 = r1.add(off);
        let p2 = r2.add(off);
        let p3 = r3.add(off);
        let p4 = r4.add(off);
        let p5 = r5.add(off);
        let p6 = r6.add(off);
        let p7 = r7.add(off);

        let dw_lo = f16x4_to_f32x4_neon_fp16(
            u16::from_le_bytes([*p0, *p0.add(1)]),
            u16::from_le_bytes([*p1, *p1.add(1)]),
            u16::from_le_bytes([*p2, *p2.add(1)]),
            u16::from_le_bytes([*p3, *p3.add(1)]),
        );
        let dw_hi = f16x4_to_f32x4_neon_fp16(
            u16::from_le_bytes([*p4, *p4.add(1)]),
            u16::from_le_bytes([*p5, *p5.add(1)]),
            u16::from_le_bytes([*p6, *p6.add(1)]),
            u16::from_le_bytes([*p7, *p7.add(1)]),
        );

        let raw0 = vld1q_u8(p0.add(2));
        let raw1 = vld1q_u8(p1.add(2));
        let raw2 = vld1q_u8(p2.add(2));
        let raw3 = vld1q_u8(p3.add(2));
        let acc0 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw0, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0)),
            x1,
        );
        let acc1 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw1, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1)),
            x1,
        );
        let acc2 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw2, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw2)),
            x1,
        );
        let acc3 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw3, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw3)),
            x1,
        );
        let dots_lo = vcvtq_f32_s32(vsubq_s32(neon_hsum_4x_s32(acc0, acc1, acc2, acc3), bsum8_v));
        totals_lo = vaddq_f32(totals_lo, vmulq_f32(vmulq_f32(dw_lo, d_x_v), dots_lo));

        let raw4 = vld1q_u8(p4.add(2));
        let raw5 = vld1q_u8(p5.add(2));
        let raw6 = vld1q_u8(p6.add(2));
        let raw7 = vld1q_u8(p7.add(2));
        let acc4 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw4, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw4)),
            x1,
        );
        let acc5 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw5, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw5)),
            x1,
        );
        let acc6 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw6, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw6)),
            x1,
        );
        let acc7 = neon_sdot_s32(
            neon_sdot_s32(zero, vreinterpretq_s8_u8(vandq_u8(raw7, mask)), x0),
            vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw7)),
            x1,
        );
        let dots_hi = vcvtq_f32_s32(vsubq_s32(neon_hsum_4x_s32(acc4, acc5, acc6, acc7), bsum8_v));
        totals_hi = vaddq_f32(totals_hi, vmulq_f32(vmulq_f32(dw_hi, d_x_v), dots_hi));
    }
    let mut totals = [0.0f32; 8];
    vst1q_f32(totals.as_mut_ptr(), totals_lo);
    vst1q_f32(totals.as_mut_ptr().add(4), totals_hi);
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

/// 8-row ARM64 NEON `dotprod` + ARMv8.2 `+fp16` (`fcvtl`) `IQ4_XS` (GSQ-RCO) matvec kernel.
///
/// Reuses each 32-byte `Q8_0Activation` vector (`x0`, `x1`) across **8** `IQ4_XS` rows
/// simultaneously (halving L1 activation traffic for `LFM3-1.7B-GSQ-1GB-IQ4_XS_RCO`)
/// while decoding all 8 super-block `f16` scales via hardware `fcvtl` and keeping all
/// 8 rows' 6-bit sub-block scales + `vqtbl1q_s8` 16-entry Gaussian LUT lookups in NEON registers.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod,fp16")]
unsafe fn vec_dot_8rows_iq4_xs_q8_0_neon_dotprod_fp16(
    w_8rows: &[u8],
    row_bytes: usize,
    act: &Q8_0Activation,
    n_blocks: usize,
) -> [f32; 8] {
    use std::arch::aarch64::*;
    let base = w_8rows.as_ptr();
    let r0 = base;
    let r1 = base.add(row_bytes);
    let r2 = base.add(2 * row_bytes);
    let r3 = base.add(3 * row_bytes);
    let r4 = base.add(4 * row_bytes);
    let r5 = base.add(5 * row_bytes);
    let r6 = base.add(6 * row_bytes);
    let r7 = base.add(7 * row_bytes);
    let mut totals_lo = vdupq_n_f32(0.0);
    let mut totals_hi = vdupq_n_f32(0.0);
    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
    let mask = vdupq_n_u8(0x0f);
    let m0f_u32 = vdupq_n_u32(0x0f);
    let m03_u32 = vdupq_n_u32(0x03);
    let c32_s32 = vdupq_n_s32(32);
    let zero = vdupq_n_s32(0);

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            let pf_off = (b + 2) * BYTES_IQ4_XS;
            for rp in [r0, r1, r2, r3, r4, r5, r6, r7] {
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
        let p4 = r4.add(blk_off);
        let p5 = r5.add(blk_off);
        let p6 = r6.add(blk_off);
        let p7 = r7.add(blk_off);

        let ds_lo = f16x4_to_f32x4_neon_fp16(
            u16::from_le_bytes([*p0, *p0.add(1)]),
            u16::from_le_bytes([*p1, *p1.add(1)]),
            u16::from_le_bytes([*p2, *p2.add(1)]),
            u16::from_le_bytes([*p3, *p3.add(1)]),
        );
        let ds_hi = f16x4_to_f32x4_neon_fp16(
            u16::from_le_bytes([*p4, *p4.add(1)]),
            u16::from_le_bytes([*p5, *p5.add(1)]),
            u16::from_le_bytes([*p6, *p6.add(1)]),
            u16::from_le_bytes([*p7, *p7.add(1)]),
        );

        let mut shs_lo = vdupq_n_u32(u32::from(u16::from_le_bytes([*p0.add(2), *p0.add(3)])));
        shs_lo = vsetq_lane_u32::<1>(
            u32::from(u16::from_le_bytes([*p1.add(2), *p1.add(3)])),
            shs_lo,
        );
        shs_lo = vsetq_lane_u32::<2>(
            u32::from(u16::from_le_bytes([*p2.add(2), *p2.add(3)])),
            shs_lo,
        );
        shs_lo = vsetq_lane_u32::<3>(
            u32::from(u16::from_le_bytes([*p3.add(2), *p3.add(3)])),
            shs_lo,
        );

        let mut shs_hi = vdupq_n_u32(u32::from(u16::from_le_bytes([*p4.add(2), *p4.add(3)])));
        shs_hi = vsetq_lane_u32::<1>(
            u32::from(u16::from_le_bytes([*p5.add(2), *p5.add(3)])),
            shs_hi,
        );
        shs_hi = vsetq_lane_u32::<2>(
            u32::from(u16::from_le_bytes([*p6.add(2), *p6.add(3)])),
            shs_hi,
        );
        shs_hi = vsetq_lane_u32::<3>(
            u32::from(u16::from_le_bytes([*p7.add(2), *p7.add(3)])),
            shs_hi,
        );

        let mut sls_lo = vdupq_n_u32(u32::from_le_bytes([
            *p0.add(4),
            *p0.add(5),
            *p0.add(6),
            *p0.add(7),
        ]));
        sls_lo = vsetq_lane_u32::<1>(
            u32::from_le_bytes([*p1.add(4), *p1.add(5), *p1.add(6), *p1.add(7)]),
            sls_lo,
        );
        sls_lo = vsetq_lane_u32::<2>(
            u32::from_le_bytes([*p2.add(4), *p2.add(5), *p2.add(6), *p2.add(7)]),
            sls_lo,
        );
        sls_lo = vsetq_lane_u32::<3>(
            u32::from_le_bytes([*p3.add(4), *p3.add(5), *p3.add(6), *p3.add(7)]),
            sls_lo,
        );

        let mut sls_hi = vdupq_n_u32(u32::from_le_bytes([
            *p4.add(4),
            *p4.add(5),
            *p4.add(6),
            *p4.add(7),
        ]));
        sls_hi = vsetq_lane_u32::<1>(
            u32::from_le_bytes([*p5.add(4), *p5.add(5), *p5.add(6), *p5.add(7)]),
            sls_hi,
        );
        sls_hi = vsetq_lane_u32::<2>(
            u32::from_le_bytes([*p6.add(4), *p6.add(5), *p6.add(6), *p6.add(7)]),
            sls_hi,
        );
        sls_hi = vsetq_lane_u32::<3>(
            u32::from_le_bytes([*p7.add(4), *p7.add(5), *p7.add(6), *p7.add(7)]),
            sls_hi,
        );

        for ib in 0..8 {
            let ab = b * 8 + ib;
            let d_x_v = vdupq_n_f32(*act.scales.get_unchecked(ab));
            let xp = act.quants.as_ptr().add(ab * 32);
            let x0 = vld1q_s8(xp);
            let x1 = vld1q_s8(xp.add(16));
            let qs_off = 8 + ib * 16;

            let ls_lo = vorrq_u32(
                vandq_u32(sls_lo, m0f_u32),
                vshlq_n_u32::<4>(vandq_u32(shs_lo, m03_u32)),
            );
            let dl_lo = vmulq_f32(
                ds_lo,
                vcvtq_f32_s32(vsubq_s32(vreinterpretq_s32_u32(ls_lo), c32_s32)),
            );
            sls_lo = vshrq_n_u32::<4>(sls_lo);
            shs_lo = vshrq_n_u32::<2>(shs_lo);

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
            let dots_lo = vcvtq_f32_s32(neon_hsum_4x_s32(acc0, acc1, acc2, acc3));
            totals_lo = vfmaq_f32(totals_lo, vmulq_f32(dl_lo, d_x_v), dots_lo);

            let ls_hi = vorrq_u32(
                vandq_u32(sls_hi, m0f_u32),
                vshlq_n_u32::<4>(vandq_u32(shs_hi, m03_u32)),
            );
            let dl_hi = vmulq_f32(
                ds_hi,
                vcvtq_f32_s32(vsubq_s32(vreinterpretq_s32_u32(ls_hi), c32_s32)),
            );
            sls_hi = vshrq_n_u32::<4>(sls_hi);
            shs_hi = vshrq_n_u32::<2>(shs_hi);

            let raw4 = vld1q_u8(p4.add(qs_off));
            let raw5 = vld1q_u8(p5.add(qs_off));
            let raw6 = vld1q_u8(p6.add(qs_off));
            let raw7 = vld1q_u8(p7.add(qs_off));
            let acc4 = neon_sdot_s32(
                neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(raw4, mask)), x0),
                vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw4)),
                x1,
            );
            let acc5 = neon_sdot_s32(
                neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(raw5, mask)), x0),
                vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw5)),
                x1,
            );
            let acc6 = neon_sdot_s32(
                neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(raw6, mask)), x0),
                vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw6)),
                x1,
            );
            let acc7 = neon_sdot_s32(
                neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(raw7, mask)), x0),
                vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw7)),
                x1,
            );
            let dots_hi = vcvtq_f32_s32(neon_hsum_4x_s32(acc4, acc5, acc6, acc7));
            totals_hi = vfmaq_f32(totals_hi, vmulq_f32(dl_hi, d_x_v), dots_hi);
        }
    }
    let mut totals = [0.0f32; 8];
    vst1q_f32(totals.as_mut_ptr(), totals_lo);
    vst1q_f32(totals.as_mut_ptr().add(4), totals_hi);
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
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod")
        {
            let has_fp16 = std::arch::is_aarch64_feature_detected!("fp16");
            // SAFETY: NEON + dotprod (+ optional fp16) checked above; dimensions validated by caller.
            match qtype {
                GgmlType::Q8_0 => {
                    return Ok(unsafe {
                        if has_fp16 {
                            vec_dot_4rows_q8_0_q8_0_neon_dotprod_fp16(
                                w_4rows,
                                row_bytes,
                                act_q8,
                                row_bytes / BYTES_Q8_0,
                            )
                        } else {
                            vec_dot_4rows_q8_0_q8_0_neon_dotprod(
                                w_4rows,
                                row_bytes,
                                act_q8,
                                row_bytes / BYTES_Q8_0,
                            )
                        }
                    });
                }
                GgmlType::Q4_0 => {
                    return Ok(unsafe {
                        if has_fp16 {
                            let base = w_4rows.as_ptr();
                            vec_dot_4rows_q4_0_q8_0_ptrs_neon_dotprod_fp16(
                                base,
                                base.add(row_bytes),
                                base.add(2 * row_bytes),
                                base.add(3 * row_bytes),
                                act_q8,
                                row_bytes / BYTES_Q4_0,
                            )
                        } else {
                            vec_dot_4rows_q4_0_q8_0_neon_dotprod(
                                w_4rows,
                                row_bytes,
                                act_q8,
                                row_bytes / BYTES_Q4_0,
                            )
                        }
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
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
    #[cfg(target_arch = "aarch64")]
    if matches!(
        qtype,
        GgmlType::Q4_0 | GgmlType::Q8_0 | GgmlType::Iq4Xs | GgmlType::Mxfp4
    ) && matches!(
        isa,
        CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
    ) && std::arch::is_aarch64_feature_detected!("neon")
        && std::arch::is_aarch64_feature_detected!("dotprod")
        && std::arch::is_aarch64_feature_detected!("fp16")
    {
        match qtype {
            GgmlType::Q4_0 => {
                let n_blocks = row_bytes / BYTES_Q4_0;
                while r + 8 <= n_rows {
                    let w8 = &w_rows[r * row_bytes..(r + 8) * row_bytes];
                    // SAFETY: NEON + dotprod + fp16 verified above; bounds validated.
                    let vals = unsafe {
                        vec_dot_8rows_q4_0_q8_0_neon_dotprod_fp16(w8, row_bytes, act_q8, n_blocks)
                    };
                    out[r..r + 8].copy_from_slice(&vals);
                    r += 8;
                }
            }
            GgmlType::Q8_0 => {
                let n_blocks = row_bytes / BYTES_Q8_0;
                while r + 8 <= n_rows {
                    let w8 = &w_rows[r * row_bytes..(r + 8) * row_bytes];
                    // SAFETY: NEON + dotprod + fp16 verified above; bounds validated.
                    let vals = unsafe {
                        vec_dot_8rows_q8_0_q8_0_neon_dotprod_fp16(w8, row_bytes, act_q8, n_blocks)
                    };
                    out[r..r + 8].copy_from_slice(&vals);
                    r += 8;
                }
            }
            GgmlType::Iq4Xs => {
                let n_blocks = row_bytes / BYTES_IQ4_XS;
                while r + 8 <= n_rows {
                    let w8 = &w_rows[r * row_bytes..(r + 8) * row_bytes];
                    // SAFETY: NEON + dotprod + fp16 verified above; bounds validated.
                    let vals = unsafe {
                        vec_dot_8rows_iq4_xs_q8_0_neon_dotprod_fp16(w8, row_bytes, act_q8, n_blocks)
                    };
                    out[r..r + 8].copy_from_slice(&vals);
                    r += 8;
                }
            }
            GgmlType::Mxfp4 => {
                let n_blocks = row_bytes / BYTES_MXFP4;
                while r + 8 <= n_rows {
                    let w8 = &w_rows[r * row_bytes..(r + 8) * row_bytes];
                    // SAFETY: NEON + dotprod verified above; bounds validated.
                    let vals = unsafe {
                        vec_dot_8rows_mxfp4_q8_0_neon_dotprod(w8, row_bytes, act_q8, n_blocks)
                    };
                    out[r..r + 8].copy_from_slice(&vals);
                    r += 8;
                }
            }
            _ => {}
        }
    }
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

/// KleidiAI-style 64-byte cache-line-aligned 4-row interleaved `Q8_0` tile block.
///
/// Packs 4 adjacent output rows × 32 elements into ONE contiguous cache-aligned tile
/// (pre-converted `[f32; 4]` scales + contiguous 4×32 `i8` weights) so `T=1` decode
/// streams linearly through L1 cache with zero unaligned `34 B` row strides and
/// zero per-block `f16 -> f32` scale conversions in the hot loop.
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct RepackedQ8_0x4Block {
    /// Pre-converted `f32` block scales for the 4 rows in this tile.
    pub scales: [f32; 4],
    /// Contiguous `i8` weights `[row_in_tile 0..4][elem 0..32]`.
    pub quants: [[i8; QK_Q8_0]; 4],
}

/// Load-time repacked `Q8_0` weight matrix (`out_rows` rounded to 4-row tiles)
/// for KleidiAI-style sequential L1-streaming ARM64 NEON `sdot` / `i8mm` decode.
pub struct RepackedQ8_0Matrix {
    out_rows: usize,
    n_blocks: usize,
    tiles: Vec<RepackedQ8_0x4Block>,
}

impl RepackedQ8_0Matrix {
    /// Repack a row-major GGML `Q8_0` weight matrix (`out_rows * n_blocks * 34` bytes)
    /// into cache-line-aligned 4-row sequential tiles.
    pub fn from_q8_0(raw: &[u8], out_rows: usize, in_cols: usize) -> Result<Self> {
        ensure!(
            in_cols.is_multiple_of(QK_Q8_0),
            "RepackedQ8_0Matrix in_cols {in_cols} not multiple of {QK_Q8_0}"
        );
        let n_blocks = in_cols / QK_Q8_0;
        let row_bytes = n_blocks * BYTES_Q8_0;
        ensure!(
            raw.len() == out_rows * row_bytes,
            "RepackedQ8_0Matrix raw len {} != {}",
            raw.len(),
            out_rows * row_bytes
        );
        let n_row_tiles = out_rows.div_ceil(4);
        let mut tiles = Vec::with_capacity(n_row_tiles * n_blocks);
        for rt in 0..n_row_tiles {
            let r_base = rt * 4;
            for b in 0..n_blocks {
                let mut blk = RepackedQ8_0x4Block {
                    scales: [0.0; 4],
                    quants: [[0i8; QK_Q8_0]; 4],
                };
                for lane in 0..4 {
                    let r = r_base + lane;
                    if r < out_rows {
                        let off = r * row_bytes + b * BYTES_Q8_0;
                        let h = u16::from_le_bytes([raw[off], raw[off + 1]]);
                        blk.scales[lane] = f16_to_f32(h);
                        for j in 0..QK_Q8_0 {
                            blk.quants[lane][j] = raw[off + 2 + j] as i8;
                        }
                    }
                }
                tiles.push(blk);
            }
        }
        Ok(Self {
            out_rows,
            n_blocks,
            tiles,
        })
    }

    /// Number of logical output rows.
    #[inline]
    pub fn out_rows(&self) -> usize {
        self.out_rows
    }

    /// Total allocated byte size of repacked tiles.
    #[inline]
    pub fn byte_len(&self) -> usize {
        self.tiles.len() * std::mem::size_of::<RepackedQ8_0x4Block>()
    }

    /// Compute `out[r0..r1] = W[r0..r1] * act` for a row-tile slice `[tile_start..tile_end)`
    /// using contiguous L1-streaming ARM64 NEON `sdot` (bit-exact with `matvec_rows_q8_0`).
    pub fn matvec_row_tiles(
        &self,
        tile_start: usize,
        tile_end: usize,
        act: &Q8_0Activation,
        out_slice: &mut [f32],
        isa: CpuIsa,
    ) {
        let n_blocks = self.n_blocks;
        debug_assert_eq!(act.scales.len(), n_blocks);
        for rt in tile_start..tile_end {
            let tile_blocks = &self.tiles[rt * n_blocks..(rt + 1) * n_blocks];
            let vals = {
                #[cfg(target_arch = "aarch64")]
                {
                    if matches!(
                        isa,
                        CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
                    ) && std::arch::is_aarch64_feature_detected!("neon")
                        && std::arch::is_aarch64_feature_detected!("dotprod")
                    {
                        // SAFETY: NEON + dotprod verified above; tile length == n_blocks.
                        unsafe { vec_dot_repacked_q8_0x4_neon_dotprod(tile_blocks, act) }
                    } else {
                        vec_dot_repacked_q8_0x4_scalar(tile_blocks, act)
                    }
                }
                #[cfg(not(target_arch = "aarch64"))]
                {
                    let _ = isa;
                    vec_dot_repacked_q8_0x4_scalar(tile_blocks, act)
                }
            };
            let local_base = (rt - tile_start) * 4;
            let remain = out_slice.len().saturating_sub(local_base).min(4);
            out_slice[local_base..local_base + remain].copy_from_slice(&vals[..remain]);
        }
    }
}

fn vec_dot_repacked_q8_0x4_scalar(tiles: &[RepackedQ8_0x4Block], act: &Q8_0Activation) -> [f32; 4] {
    let mut totals = [0.0f32; 4];
    for (b, blk) in tiles.iter().enumerate() {
        let dx = act.scales[b];
        let xq = &act.quants[b * QK_Q8_0..(b + 1) * QK_Q8_0];
        for ((total, w_row), &w_scale) in totals
            .iter_mut()
            .zip(blk.quants.iter())
            .zip(blk.scales.iter())
        {
            let mut acc = 0i32;
            for (&wq, &xv) in w_row.iter().zip(xq.iter()) {
                acc += i32::from(wq) * i32::from(xv);
            }
            *total += (w_scale * dx) * (acc as f32);
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_repacked_q8_0x4_neon_dotprod(
    tiles: &[RepackedQ8_0x4Block],
    act: &Q8_0Activation,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let mut totals_v = vdupq_n_f32(0.0);
    let zero = vdupq_n_s32(0);
    let n_blocks = tiles.len();
    let ptr = tiles.as_ptr();
    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            let pf = ptr.add(b + 2) as *const u8;
            prefetch_l1(pf);
            prefetch_l1(pf.add(64));
            prefetch_l1(pf.add(128));
        }
        let blk = &*ptr.add(b);
        let dw_v = vld1q_f32(blk.scales.as_ptr());
        let d_x_v = vdupq_n_f32(*act.scales.get_unchecked(b));
        let xp = act.quants.as_ptr().add(b * QK_Q8_0);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));
        let q0 = blk.quants[0].as_ptr();
        let q1 = blk.quants[1].as_ptr();
        let q2 = blk.quants[2].as_ptr();
        let q3 = blk.quants[3].as_ptr();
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

/// Fused quantized matvec + exact greedy argmax over `n_rows` contiguous weight
/// rows `[row_base .. row_base + n_rows)`, returning `Some((best_global_row, best_val))`
/// strictly in registers without materializing a `262,144 * 4 B = 1.05 MiB`
/// `logits` buffer, or `None` when no finite (`logit.is_finite()`) candidate exists
/// (`A-P2-2` / `ME-4`). Preserves exact first-max tie-breaking (`val > best_val`).
#[allow(clippy::too_many_arguments)]
pub fn matvec_rows_q8_0_argmax(
    qtype: GgmlType,
    w_rows: &[u8],
    row_bytes: usize,
    n_rows: usize,
    row_base: usize,
    x_f32: &[f32],
    act_q8: &Q8_0Activation,
    isa: CpuIsa,
) -> Result<Option<(usize, f32)>> {
    let expected_row = row_byte_size(qtype, x_f32.len())?;
    ensure!(
        row_bytes == expected_row,
        "matvec_rows_q8_0_argmax row_bytes {row_bytes} != expected {expected_row}"
    );
    let expected_total = n_rows
        .checked_mul(row_bytes)
        .ok_or_else(|| anyhow::anyhow!("matvec_rows_q8_0_argmax weight byte size overflow"))?;
    ensure!(
        w_rows.len() == expected_total,
        "matvec_rows_q8_0_argmax weight buffer length {} != expected {expected_total}",
        w_rows.len()
    );
    if uses_q8_0_activation(qtype) {
        ensure!(
            act_q8.len() == x_f32.len(),
            "Q8_0Activation length {} != f32 activation length {}",
            act_q8.len(),
            x_f32.len()
        );
    }
    if n_rows == 0 {
        return Ok(None);
    }
    if x_f32.is_empty() {
        return Ok(Some((row_base, 0.0)));
    }
    if !x_f32.iter().all(|v| v.is_finite())
        || (uses_q8_0_activation(qtype) && !act_q8.scales.iter().all(|s| s.is_finite()))
    {
        return Ok(None);
    }

    let mut best_idx: Option<usize> = None;
    let mut best_val = f32::NEG_INFINITY;
    let mut r = 0usize;

    #[cfg(target_arch = "aarch64")]
    if matches!(qtype, GgmlType::Q4_0 | GgmlType::Q8_0)
        && matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        )
        && std::arch::is_aarch64_feature_detected!("neon")
        && std::arch::is_aarch64_feature_detected!("dotprod")
        && std::arch::is_aarch64_feature_detected!("fp16")
    {
        match qtype {
            GgmlType::Q4_0 => {
                let n_blocks = row_bytes / BYTES_Q4_0;
                while r + 8 <= n_rows {
                    let w8 = &w_rows[r * row_bytes..(r + 8) * row_bytes];
                    // SAFETY: NEON + dotprod + fp16 verified above; bounds validated.
                    let vals = unsafe {
                        vec_dot_8rows_q4_0_q8_0_neon_dotprod_fp16(w8, row_bytes, act_q8, n_blocks)
                    };
                    for (k, &v) in vals.iter().enumerate() {
                        if v.is_finite() && (best_idx.is_none() || v > best_val) {
                            best_val = v;
                            best_idx = Some(row_base + r + k);
                        }
                    }
                    r += 8;
                }
            }
            GgmlType::Q8_0 => {
                let n_blocks = row_bytes / BYTES_Q8_0;
                while r + 8 <= n_rows {
                    let w8 = &w_rows[r * row_bytes..(r + 8) * row_bytes];
                    // SAFETY: NEON + dotprod + fp16 verified above; bounds validated.
                    let vals = unsafe {
                        vec_dot_8rows_q8_0_q8_0_neon_dotprod_fp16(w8, row_bytes, act_q8, n_blocks)
                    };
                    for (k, &v) in vals.iter().enumerate() {
                        if v.is_finite() && (best_idx.is_none() || v > best_val) {
                            best_val = v;
                            best_idx = Some(row_base + r + k);
                        }
                    }
                    r += 8;
                }
            }
            _ => {}
        }
    }
    while r + 4 <= n_rows {
        let w4 = &w_rows[r * row_bytes..(r + 4) * row_bytes];
        let vals = vec_dot_4rows_q8_0_validated(qtype, w4, row_bytes, x_f32, act_q8, isa)?;
        for (k, &v) in vals.iter().enumerate() {
            if v.is_finite() && (best_idx.is_none() || v > best_val) {
                best_val = v;
                best_idx = Some(row_base + r + k);
            }
        }
        r += 4;
    }
    while r < n_rows {
        let row_slice = &w_rows[r * row_bytes..(r + 1) * row_bytes];
        let v = vec_dot_row_q8_0(qtype, row_slice, x_f32, act_q8, isa)?;
        if v.is_finite() && (best_idx.is_none() || v > best_val) {
            best_val = v;
            best_idx = Some(row_base + r);
        }
        r += 1;
    }
    Ok(best_idx.map(|idx| (idx, best_val)))
}

/// Fused gathered-row matvec + exact greedy argmax over an arbitrary slice of
/// sorted vocabulary `row_ids` (used for verified active-vocabulary shortlists).
/// Returns `None` when no finite (`logit.is_finite()`) candidate exists (`A-P2-2`).
#[allow(clippy::too_many_arguments)]
pub fn matvec_indexed_rows_q8_0_argmax(
    qtype: GgmlType,
    w_all: &[u8],
    row_bytes: usize,
    total_vocab_rows: usize,
    row_ids: &[u32],
    x_f32: &[f32],
    act_q8: &Q8_0Activation,
    isa: CpuIsa,
) -> Result<Option<(u32, f32)>> {
    let expected_row = row_byte_size(qtype, x_f32.len())?;
    ensure!(
        row_bytes == expected_row,
        "matvec_indexed_rows_q8_0_argmax row_bytes {row_bytes} != expected {expected_row}"
    );
    let expected_total = total_vocab_rows
        .checked_mul(row_bytes)
        .ok_or_else(|| anyhow::anyhow!("matvec_indexed_rows_q8_0_argmax overflow"))?;
    ensure!(
        w_all.len() == expected_total,
        "matvec_indexed_rows_q8_0_argmax weight length {} != expected {expected_total}",
        w_all.len()
    );
    if row_ids.is_empty() {
        return Ok(None);
    }
    for &id in row_ids {
        ensure!(
            (id as usize) < total_vocab_rows,
            "shortlist row_id {id} out of range for vocab_size {total_vocab_rows}"
        );
    }
    if x_f32.is_empty() {
        return Ok(Some((row_ids[0], 0.0)));
    }
    if !x_f32.iter().all(|v| v.is_finite())
        || (uses_q8_0_activation(qtype) && !act_q8.scales.iter().all(|s| s.is_finite()))
    {
        return Ok(None);
    }

    let mut best_id: Option<u32> = None;
    let mut best_val = f32::NEG_INFINITY;
    let mut i = 0usize;

    #[cfg(target_arch = "aarch64")]
    if qtype == GgmlType::Q4_0
        && matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        )
        && std::arch::is_aarch64_feature_detected!("neon")
        && std::arch::is_aarch64_feature_detected!("dotprod")
        && std::arch::is_aarch64_feature_detected!("fp16")
    {
        let base = w_all.as_ptr();
        let n_blocks = row_bytes / BYTES_Q4_0;
        while i + 4 <= row_ids.len() {
            let id0 = row_ids[i];
            let id1 = row_ids[i + 1];
            let id2 = row_ids[i + 2];
            let id3 = row_ids[i + 3];
            // SAFETY: every row_id validated `< total_vocab_rows` above; NEON+dotprod+fp16 verified.
            let vals = unsafe {
                vec_dot_4rows_q4_0_q8_0_ptrs_neon_dotprod_fp16(
                    base.add((id0 as usize) * row_bytes),
                    base.add((id1 as usize) * row_bytes),
                    base.add((id2 as usize) * row_bytes),
                    base.add((id3 as usize) * row_bytes),
                    act_q8,
                    n_blocks,
                )
            };
            let ids = [id0, id1, id2, id3];
            for k in 0..4 {
                if vals[k].is_finite() && (best_id.is_none() || vals[k] > best_val) {
                    best_val = vals[k];
                    best_id = Some(ids[k]);
                }
            }
            i += 4;
        }
    }

    while i < row_ids.len() {
        let id = row_ids[i];
        let off = (id as usize) * row_bytes;
        let v = vec_dot_row_q8_0(qtype, &w_all[off..off + row_bytes], x_f32, act_q8, isa)?;
        if v.is_finite() && (best_id.is_none() || v > best_val) {
            best_val = v;
            best_id = Some(id);
        }
        i += 1;
    }
    Ok(best_id.map(|id| (id, best_val)))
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
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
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
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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

// ----------------------------------------------------------------------------
// 5d-2. ARMv9 SME2 (`SMOPA`) Outer-Product Matrix Engine (Q8_0/Q4_0/K/IQ4)
// ----------------------------------------------------------------------------

/// Maximum Streaming Vector Length (`SVL`) in bytes handled by the SME2 microkernel
/// (`64 B` = 512-bit SVL = `16 × 16` `i32` ZA tile, matching MediaTek Dimensity 9500
/// `MT6993`, Snapdragon 8 Elite Gen 5 `SM8850`, and Apple M4/M5).
#[cfg(any(target_arch = "aarch64", test))]
const SME2_MAX_SVL_B: usize = 64;
#[cfg(any(target_arch = "aarch64", test))]
const SME2_MAX_SVL_S: usize = SME2_MAX_SVL_B / 4;
/// Maximum `SVL_S`-row M-tiles fused into ONE `smstart`..`smstop` bracket per pass
/// (`8 × 16 = 128` rows at `SVL=64 B` — covers every worker chunk `16..=128` in 1 call).
#[cfg(any(target_arch = "aarch64", test))]
const SME2_MAX_M_TILES_PER_PASS: usize = 8;
/// Maximum 256-col super-blocks fused into ONE `smstart`..`smstop` bracket per pass
/// (`8 × 256 = 2,048` cols = 64 sub-blocks — a full LFM3 layer row in 1 call, keeping
/// `w_panels <= 256 KB` and `c_out <= 512 KB` (`1 MB` for `Q6_K`) inside L2 cache).
#[cfg(any(target_arch = "aarch64", test))]
const SME2_MAX_SUPERBLOCKS_PER_PASS: usize = 8;

/// 64-byte cache-line-aligned storage block for SME2 `ld1b` panels (`SVL_B <= 64`).
#[cfg(any(target_arch = "aarch64", test))]
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct Align64I8([i8; 64]);

#[cfg(any(target_arch = "aarch64", test))]
impl Align64I8 {
    #[inline]
    const fn zeroed() -> Self {
        Self([0; 64])
    }
}

/// 64-byte cache-line-aligned storage block for SME2 `st1w` int32 output tiles.
#[cfg(any(target_arch = "aarch64", test))]
#[repr(C, align(64))]
#[derive(Clone, Copy)]
struct Align64I32([i32; 16]);

#[cfg(any(target_arch = "aarch64", test))]
impl Align64I32 {
    #[inline]
    const fn zeroed() -> Self {
        Self([0; 16])
    }
}

/// Reusable per-thread 64-byte-aligned scratch buffers for amortized ARMv9 SME2 `SMOPA`.
/// Avoids heap allocations and bulk zero-fills in steady state across worker threads.
#[cfg(any(target_arch = "aarch64", test))]
#[derive(Default)]
struct Sme2Scratch {
    w_panels: Vec<Align64I8>,
    c_out: Vec<Align64I32>,
    w_scales: Vec<f32>,
    w_mins: Vec<f32>,
    q6k_d: Vec<f32>,
    q6k_sc: Vec<i32>,
    totals: Vec<f32>,
}

#[cfg(any(target_arch = "aarch64", test))]
impl Sme2Scratch {
    #[allow(clippy::too_many_arguments)]
    #[inline]
    fn ensure_capacity(
        &mut self,
        w_bytes: usize,
        c_elems: usize,
        scale_elems: usize,
        min_elems: usize,
        q6k_d_elems: usize,
        q6k_sc_elems: usize,
        total_elems: usize,
    ) {
        let w_blocks = w_bytes.div_ceil(64);
        if self.w_panels.len() < w_blocks {
            self.w_panels.resize(w_blocks, Align64I8::zeroed());
        }
        let c_blocks = c_elems.div_ceil(16);
        if self.c_out.len() < c_blocks {
            self.c_out.resize(c_blocks, Align64I32::zeroed());
        }
        if self.w_scales.len() < scale_elems {
            self.w_scales.resize(scale_elems, 0.0);
        }
        if self.w_mins.len() < min_elems {
            self.w_mins.resize(min_elems, 0.0);
        }
        if self.q6k_d.len() < q6k_d_elems {
            self.q6k_d.resize(q6k_d_elems, 0.0);
        }
        if self.q6k_sc.len() < q6k_sc_elems {
            self.q6k_sc.resize(q6k_sc_elems, 0);
        }
        if self.totals.len() < total_elems {
            self.totals.resize(total_elems, 0.0);
        }
    }

    #[inline]
    fn w_panels_ptr(&self) -> *const i8 {
        self.w_panels.as_ptr() as *const i8
    }

    #[inline]
    fn w_panels_mut_ptr(&mut self) -> *mut i8 {
        self.w_panels.as_mut_ptr() as *mut i8
    }

    #[inline]
    fn c_out_ptr(&self) -> *const i32 {
        self.c_out.as_ptr() as *const i32
    }

    #[inline]
    fn c_out_mut_ptr(&mut self) -> *mut i32 {
        self.c_out.as_mut_ptr() as *mut i32
    }
}

#[cfg(any(target_arch = "aarch64", test))]
thread_local! {
    static SME2_SCRATCH: std::cell::RefCell<Sme2Scratch> =
        std::cell::RefCell::new(Sme2Scratch::default());
}

/// Formats accelerated by the ARMv9 SME2 `SMOPA` outer-product prefill engine.
#[cfg(any(target_arch = "aarch64", test))]
#[cfg_attr(not(target_arch = "aarch64"), allow(dead_code))]
#[inline]
fn has_sme2_batch_kernel(qtype: GgmlType) -> bool {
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

/// Pre-packed `B <= SVL_S` activation tile laid out in 64-byte-aligned memory for
/// zero-shuffle streaming `ld1b {z4.b}` + `smopa za0..za3.s` outer products across `0..out_rows`.
///
/// Layout of `a_panels`: `[ab][g in 0..8][t * 4 + k]` (`n_q8_blocks * 8 * svl_b` bytes),
/// where each 32-element `Q8_0Activation` block splits into `8` 4-byte `k`-groups
/// (directly serving both 32-element sub-blocks with `k_groups = 8` and `Q6_K`
/// 16-element sub-blocks with `k_groups = 4` without re-packing).
#[cfg(any(target_arch = "aarch64", test))]
#[derive(Default)]
struct PackedSme2Tile {
    svl_b: usize,
    svl_s: usize,
    b_len: usize,
    n_q8_blocks: usize,
    a_panels: Vec<Align64I8>,
    scales: Vec<f32>,
    bsums_f32: Vec<f32>,
}

#[cfg(any(target_arch = "aarch64", test))]
impl PackedSme2Tile {
    #[inline]
    fn a_panels_ptr(&self) -> *const i8 {
        self.a_panels.as_ptr() as *const i8
    }

    #[inline]
    fn a_panels_mut_ptr(&mut self) -> *mut i8 {
        self.a_panels.as_mut_ptr() as *mut i8
    }
}

/// NEON 4×4 `u32` (4-row × 4-k-group) matrix transpose writing four contiguous 16-byte
/// `int8x16_t` vectors spaced by `g_stride_bytes` (`dst_g0 + g * g_stride_bytes`).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn store_4x4_i8_transposed(
    v0: std::arch::aarch64::int8x16_t,
    v1: std::arch::aarch64::int8x16_t,
    v2: std::arch::aarch64::int8x16_t,
    v3: std::arch::aarch64::int8x16_t,
    dst_g0: *mut i8,
    g_stride_bytes: usize,
) {
    use std::arch::aarch64::*;
    let u0 = vreinterpretq_u32_s8(v0);
    let u1 = vreinterpretq_u32_s8(v1);
    let u2 = vreinterpretq_u32_s8(v2);
    let u3 = vreinterpretq_u32_s8(v3);

    let t0 = vtrn1q_u32(u0, u1);
    let t1 = vtrn2q_u32(u0, u1);
    let t2 = vtrn1q_u32(u2, u3);
    let t3 = vtrn2q_u32(u2, u3);

    let g0 = vreinterpretq_s8_u64(vtrn1q_u64(
        vreinterpretq_u64_u32(t0),
        vreinterpretq_u64_u32(t2),
    ));
    let g1 = vreinterpretq_s8_u64(vtrn1q_u64(
        vreinterpretq_u64_u32(t1),
        vreinterpretq_u64_u32(t3),
    ));
    let g2 = vreinterpretq_s8_u64(vtrn2q_u64(
        vreinterpretq_u64_u32(t0),
        vreinterpretq_u64_u32(t2),
    ));
    let g3 = vreinterpretq_s8_u64(vtrn2q_u64(
        vreinterpretq_u64_u32(t1),
        vreinterpretq_u64_u32(t3),
    ));

    vst1q_s8(dst_g0, g0);
    vst1q_s8(dst_g0.add(g_stride_bytes), g1);
    vst1q_s8(dst_g0.add(2 * g_stride_bytes), g2);
    vst1q_s8(dst_g0.add(3 * g_stride_bytes), g3);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn zero_4rows_panel_neon(dst_g0: *mut i8, k_groups: usize, g_stride_bytes: usize) {
    use std::arch::aarch64::*;
    let z = vdupq_n_s8(0);
    for g in 0..k_groups {
        vst1q_s8(dst_g0.add(g * g_stride_bytes), z);
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn pack_sme2_tile_neon(
    dst: &mut PackedSme2Tile,
    acts: &[Q8_0Activation],
    svl_b: usize,
    need_bsums: bool,
) {
    use std::arch::aarch64::*;
    let svl_s = svl_b / 4;
    let b_len = acts.len();
    let n_blocks = acts[0].num_blocks();

    let a_ptr = dst.a_panels_mut_ptr();
    let s_ptr = dst.scales.as_mut_ptr();
    let b_ptr = if need_bsums {
        dst.bsums_f32.as_mut_ptr()
    } else {
        core::ptr::null_mut()
    };

    let mut q_ptrs = [core::ptr::null::<i8>(); SME2_MAX_SVL_S];
    let mut s_ptrs = [core::ptr::null::<f32>(); SME2_MAX_SVL_S];
    let mut b_ptrs = [core::ptr::null::<i32>(); SME2_MAX_SVL_S];
    for (t, act) in acts.iter().enumerate() {
        q_ptrs[t] = act.quants.as_ptr();
        s_ptrs[t] = act.scales.as_ptr();
        b_ptrs[t] = act.bsums.as_ptr();
    }
    let zero_v = vdupq_n_s8(0);

    for ab in 0..n_blocks {
        let q_src_off = ab * 32;
        let s_dst = s_ptr.add(ab * svl_s);
        for (t, &sp) in s_ptrs.iter().enumerate().take(b_len) {
            *s_dst.add(t) = *sp.add(ab);
        }
        for t in b_len..svl_s {
            *s_dst.add(t) = 0.0;
        }
        if need_bsums {
            let b_dst = b_ptr.add(ab * svl_s);
            for (t, &bp) in b_ptrs.iter().enumerate().take(b_len) {
                *b_dst.add(t) = *bp.add(ab) as f32;
            }
            for t in b_len..svl_s {
                *b_dst.add(t) = 0.0;
            }
        }

        let ab_dst_base = a_ptr.add(ab * 8 * svl_b);
        let mut t0 = 0usize;
        while t0 < svl_s {
            let dst_g0 = ab_dst_base.add(t0 * 4);
            if t0 >= b_len {
                zero_4rows_panel_neon(dst_g0, 8, svl_b);
            } else if t0 + 4 <= b_len {
                let p0 = q_ptrs[t0].add(q_src_off);
                let p1 = q_ptrs[t0 + 1].add(q_src_off);
                let p2 = q_ptrs[t0 + 2].add(q_src_off);
                let p3 = q_ptrs[t0 + 3].add(q_src_off);
                store_4x4_i8_transposed(
                    vld1q_s8(p0),
                    vld1q_s8(p1),
                    vld1q_s8(p2),
                    vld1q_s8(p3),
                    dst_g0,
                    svl_b,
                );
                store_4x4_i8_transposed(
                    vld1q_s8(p0.add(16)),
                    vld1q_s8(p1.add(16)),
                    vld1q_s8(p2.add(16)),
                    vld1q_s8(p3.add(16)),
                    dst_g0.add(4 * svl_b),
                    svl_b,
                );
            } else {
                let mut lo = [zero_v; 4];
                let mut hi = [zero_v; 4];
                let rem = b_len - t0;
                for k in 0..rem {
                    let p = q_ptrs[t0 + k].add(q_src_off);
                    lo[k] = vld1q_s8(p);
                    hi[k] = vld1q_s8(p.add(16));
                }
                store_4x4_i8_transposed(lo[0], lo[1], lo[2], lo[3], dst_g0, svl_b);
                store_4x4_i8_transposed(hi[0], hi[1], hi[2], hi[3], dst_g0.add(4 * svl_b), svl_b);
            }
            t0 += 4;
        }
    }
}

#[cfg(any(target_arch = "aarch64", test))]
fn pack_sme2_tile(
    dst: &mut PackedSme2Tile,
    acts: &[Q8_0Activation],
    svl_b: usize,
    need_bsums: bool,
) {
    debug_assert!(matches!(svl_b, 16 | 32 | 64));
    let svl_s = svl_b / 4;
    let b_len = acts.len();
    debug_assert!((1..=svl_s).contains(&b_len));
    let n_blocks = acts[0].num_blocks();

    dst.svl_b = svl_b;
    dst.svl_s = svl_s;
    dst.b_len = b_len;
    dst.n_q8_blocks = n_blocks;
    let a_blocks = (n_blocks * 8 * svl_b).div_ceil(64);
    if dst.a_panels.len() < a_blocks {
        dst.a_panels.resize(a_blocks, Align64I8::zeroed());
    }
    let s_len = n_blocks * svl_s;
    if dst.scales.len() < s_len {
        dst.scales.resize(s_len, 0.0);
    }
    if need_bsums && dst.bsums_f32.len() < s_len {
        dst.bsums_f32.resize(s_len, 0.0);
    }

    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is mandatory on all AArch64 hosts; buffers are sized above.
        unsafe {
            pack_sme2_tile_neon(dst, acts, svl_b, need_bsums);
        }
    }

    #[cfg(not(target_arch = "aarch64"))]
    {
        let a_ptr = dst.a_panels_mut_ptr();
        // SAFETY: `a_panels` is sized to at least `n_blocks * 8 * svl_b` bytes.
        let a_slice = unsafe { core::slice::from_raw_parts_mut(a_ptr, n_blocks * 8 * svl_b) };
        if b_len < svl_s {
            a_slice.fill(0);
            dst.scales[..s_len].fill(0.0);
            if need_bsums {
                dst.bsums_f32[..s_len].fill(0.0);
            }
        }
        for ab in 0..n_blocks {
            let q_src_off = ab * 32;
            let s_dst_base = ab * svl_s;
            for (t, act) in acts.iter().enumerate() {
                dst.scales[s_dst_base + t] = act.scales[ab];
                if need_bsums {
                    dst.bsums_f32[s_dst_base + t] = act.bsums[ab] as f32;
                }
                let src_q = &act.quants[q_src_off..q_src_off + 32];
                for g in 0..8 {
                    let dst_off = (ab * 8 + g) * svl_b + t * 4;
                    a_slice[dst_off..dst_off + 4].copy_from_slice(&src_q[g * 4..g * 4 + 4]);
                }
            }
        }
    }
}

#[cfg(any(target_arch = "aarch64", test))]
fn pack_sme2_tiles_into(
    tiles: &mut Vec<PackedSme2Tile>,
    qtype: GgmlType,
    acts_q8: &[Q8_0Activation],
    svl_b: usize,
) {
    let svl_s = svl_b / 4;
    let n_tiles = acts_q8.len().div_ceil(svl_s);
    if tiles.len() < n_tiles {
        tiles.resize_with(n_tiles, PackedSme2Tile::default);
    }
    let need_bsums = matches!(qtype, GgmlType::Q4K | GgmlType::Q5K);
    for (tile_idx, tile) in tiles.iter_mut().take(n_tiles).enumerate() {
        let start = tile_idx * svl_s;
        let end = (start + svl_s).min(acts_q8.len());
        pack_sme2_tile(tile, &acts_q8[start..end], svl_b, need_bsums);
    }
}

/// Portable exact scalar reference for the amortized 4-M-tile (`za0..za3`) + 1-M-tile tail
/// ARMv9 SME2 `SMOPA` grid kernel.
///
/// Layout of `w_panels` for each group of `group_tiles ∈ {4, 1}` M-tiles:
/// `[sb in 0..n_subblocks][g in 0..k_groups][t_m in 0..group_tiles][r * 4 + k in 0..svl_b]`.
/// Layout of `c_out` for each group:
/// `[sb in 0..n_subblocks][t_m in 0..group_tiles][r * svl_s + t]`.
/// Used for cross-platform 0-ULP unit testing at `SVL_B = 16, 32, 64`.
#[cfg(test)]
unsafe fn sme2_smopa_grid_i8_ref(
    w_panels: *const i8,
    a_panels: *const i8,
    c_out: *mut i32,
    svl_b: usize,
    k_groups: usize,
    n_subblocks: usize,
    n_m_tiles: usize,
) {
    debug_assert!(matches!(svl_b, 16 | 32 | 64));
    let svl_s = svl_b / 4;
    let tile_elems = svl_s * svl_s;
    let mut wp = w_panels;
    let mut cp = c_out;
    let mut rem_m = n_m_tiles;

    while rem_m > 0 {
        let group_tiles = if rem_m >= 4 { 4 } else { 1 };
        let mut ap = a_panels;
        for _sb in 0..n_subblocks {
            let mut acc = [[[0i32; SME2_MAX_SVL_S]; SME2_MAX_SVL_S]; 4];
            for _g in 0..k_groups {
                for (t_m, acc_tile) in acc.iter_mut().take(group_tiles).enumerate() {
                    let wp_t = wp.add(t_m * svl_b);
                    for (r, acc_row) in acc_tile.iter_mut().take(svl_s).enumerate() {
                        let w4 = wp_t.add(r * 4);
                        for (t, slot) in acc_row.iter_mut().take(svl_s).enumerate() {
                            let a4 = ap.add(t * 4);
                            *slot += i32::from(*w4) * i32::from(*a4)
                                + i32::from(*w4.add(1)) * i32::from(*a4.add(1))
                                + i32::from(*w4.add(2)) * i32::from(*a4.add(2))
                                + i32::from(*w4.add(3)) * i32::from(*a4.add(3));
                        }
                    }
                }
                wp = wp.add(group_tiles * svl_b);
                ap = ap.add(svl_b);
            }
            for acc_tile in acc.iter().take(group_tiles) {
                for (r, acc_row) in acc_tile.iter().take(svl_s).enumerate() {
                    for (t, &val) in acc_row.iter().take(svl_s).enumerate() {
                        *cp.add(r * svl_s + t) = val;
                    }
                }
                cp = cp.add(tile_elems);
            }
        }
        rem_m -= group_tiles;
    }
}

/// Hardware ARMv9 SME2 (`SMOPA`) 4-tile-blocked grid microkernel computing `n_m_tiles`
/// row-tiles × `n_subblocks` sub-blocks inside **ONE SINGLE `smstart`..`smstop`** bracket.
///
/// Processes 4 M-tiles concurrently in `za0.s..za3.s` (4× `SMOPA` throughput with zero ZA
/// RAW pipeline stalls, 4× activation reuse via shared `z4.b`, contiguous `ld1b [x0, #k, mul vl]`
/// reads, and 4× unrolled scaled-offset `st1w` drains), followed by a 1-M-tile tail loop for
/// `n_m_tiles % 4` inside the same streaming-mode bracket.
///
/// Every `.inst` word is MSRV-1.95 compatible (no nightly `+sme` target feature required) and
/// round-trip verified with Android NDK 27 `llvm-objdump -d --mattr=+sme2`, with full
/// `v0..v31` clobbers per AAPCS64 SME ABI.
///
/// # Safety
/// Caller MUST verify `host_has_arm64_sme2()` and `svl_b == arm64_sme_svl_bytes()`, and pass
/// valid buffers sized to at least `n_m_tiles * n_subblocks * k_groups * svl_b` (`w_panels`),
/// `n_subblocks * k_groups * svl_b` (`a_panels`), and `n_m_tiles * n_subblocks * svl_s * svl_s`
/// (`c_out`).
#[cfg(target_arch = "aarch64")]
#[inline(never)]
unsafe fn sme2_smopa_grid_i8_hw(
    w_panels: *const i8,
    a_panels: *const i8,
    c_out: *mut i32,
    svl_b: usize,
    k_groups: usize,
    n_subblocks: usize,
    n_m_tiles: usize,
) {
    debug_assert!(matches!(svl_b, 16 | 32 | 64));
    debug_assert!(k_groups > 0);
    if n_subblocks == 0 || n_m_tiles == 0 {
        return;
    }
    let svl_s = svl_b >> 2;
    core::arch::asm!(
        ".inst 0xd503477f", // smstart (SM + ZA)
        ".inst 0x2518e3e0", // ptrue p0.b, all
        ".inst 0x2598e3e1", // ptrue p1.s, all
        "lsl x8, x7, #1",   // x8 = 2 * svl_s
        "add x9, x7, x8",   // x9 = 3 * svl_s
        "1:",
        "cmp x6, #4",
        "b.lo 5f",
        "mov x10, x1",      // a_ptr = a_base
        "mov x11, x5",      // sb_rem = n_subblocks
        "2:",
        ".inst 0xc00800ff", // zero {za}
        "mov x13, x4",      // k_rem = k_groups
        "3:",
        ".inst 0xa400a144", // ld1b {z4.b}, p0/z, [x10]
        ".inst 0xa400a000", // ld1b {z0.b}, p0/z, [x0]
        ".inst 0xa401a001", // ld1b {z1.b}, p0/z, [x0, #1, mul vl]
        ".inst 0xa402a002", // ld1b {z2.b}, p0/z, [x0, #2, mul vl]
        ".inst 0xa403a003", // ld1b {z3.b}, p0/z, [x0, #3, mul vl]
        "add x10, x10, x3",
        "add x0, x0, x3, lsl #2",
        ".inst 0xa0840000", // smopa za0.s, p0/m, p0/m, z0.b, z4.b
        ".inst 0xa0840021", // smopa za1.s, p0/m, p0/m, z1.b, z4.b
        ".inst 0xa0840042", // smopa za2.s, p0/m, p0/m, z2.b, z4.b
        ".inst 0xa0840063", // smopa za3.s, p0/m, p0/m, z3.b, z4.b
        "subs x13, x13, #1",
        "b.ne 3b",
        "mov x12, xzr",
        "40:",
        ".inst 0xe0bf0440", // st1w {za0h.s[w12, 0]}, p1, [x2]
        ".inst 0xe0a70441", // st1w {za0h.s[w12, 1]}, p1, [x2, x7, lsl #2]
        ".inst 0xe0a80442", // st1w {za0h.s[w12, 2]}, p1, [x2, x8, lsl #2]
        ".inst 0xe0a90443", // st1w {za0h.s[w12, 3]}, p1, [x2, x9, lsl #2]
        "add x2, x2, x3, lsl #2",
        "add x12, x12, #4",
        "cmp x12, x7",
        "b.lo 40b",
        "mov x12, xzr",
        "41:",
        ".inst 0xe0bf0444", // st1w {za1h.s[w12, 0]}, p1, [x2]
        ".inst 0xe0a70445", // st1w {za1h.s[w12, 1]}, p1, [x2, x7, lsl #2]
        ".inst 0xe0a80446", // st1w {za1h.s[w12, 2]}, p1, [x2, x8, lsl #2]
        ".inst 0xe0a90447", // st1w {za1h.s[w12, 3]}, p1, [x2, x9, lsl #2]
        "add x2, x2, x3, lsl #2",
        "add x12, x12, #4",
        "cmp x12, x7",
        "b.lo 41b",
        "mov x12, xzr",
        "42:",
        ".inst 0xe0bf0448", // st1w {za2h.s[w12, 0]}, p1, [x2]
        ".inst 0xe0a70449", // st1w {za2h.s[w12, 1]}, p1, [x2, x7, lsl #2]
        ".inst 0xe0a8044a", // st1w {za2h.s[w12, 2]}, p1, [x2, x8, lsl #2]
        ".inst 0xe0a9044b", // st1w {za2h.s[w12, 3]}, p1, [x2, x9, lsl #2]
        "add x2, x2, x3, lsl #2",
        "add x12, x12, #4",
        "cmp x12, x7",
        "b.lo 42b",
        "mov x12, xzr",
        "43:",
        ".inst 0xe0bf044c", // st1w {za3h.s[w12, 0]}, p1, [x2]
        ".inst 0xe0a7044d", // st1w {za3h.s[w12, 1]}, p1, [x2, x7, lsl #2]
        ".inst 0xe0a8044e", // st1w {za3h.s[w12, 2]}, p1, [x2, x8, lsl #2]
        ".inst 0xe0a9044f", // st1w {za3h.s[w12, 3]}, p1, [x2, x9, lsl #2]
        "add x2, x2, x3, lsl #2",
        "add x12, x12, #4",
        "cmp x12, x7",
        "b.lo 43b",
        "subs x11, x11, #1",
        "b.ne 2b",
        "sub x6, x6, #4",
        "b 1b",
        "5:",
        "cbz x6, 9f",
        "6:",
        "mov x10, x1",      // a_ptr = a_base
        "mov x11, x5",      // sb_rem = n_subblocks
        "7:",
        ".inst 0xc00800ff", // zero {za}
        "mov x13, x4",      // k_rem = k_groups
        "8:",
        ".inst 0xa400a000", // ld1b {z0.b}, p0/z, [x0]
        ".inst 0xa400a144", // ld1b {z4.b}, p0/z, [x10]
        "add x0, x0, x3",
        "add x10, x10, x3",
        ".inst 0xa0840000", // smopa za0.s, p0/m, p0/m, z0.b, z4.b
        "subs x13, x13, #1",
        "b.ne 8b",
        "mov x12, xzr",
        "80:",
        ".inst 0xe0bf0440", // st1w {za0h.s[w12, 0]}, p1, [x2]
        ".inst 0xe0a70441", // st1w {za0h.s[w12, 1]}, p1, [x2, x7, lsl #2]
        ".inst 0xe0a80442", // st1w {za0h.s[w12, 2]}, p1, [x2, x8, lsl #2]
        ".inst 0xe0a90443", // st1w {za0h.s[w12, 3]}, p1, [x2, x9, lsl #2]
        "add x2, x2, x3, lsl #2",
        "add x12, x12, #4",
        "cmp x12, x7",
        "b.lo 80b",
        "subs x11, x11, #1",
        "b.ne 7b",
        "subs x6, x6, #1",
        "b.ne 6b",
        "9:",
        ".inst 0xd503467f", // smstop (SM + ZA)
        inout("x0") w_panels => _,
        in("x1") a_panels,
        inout("x2") c_out => _,
        in("x3") svl_b,
        in("x4") k_groups,
        in("x5") n_subblocks,
        inout("x6") n_m_tiles => _,
        in("x7") svl_s,
        out("x8") _,
        out("x9") _,
        out("x10") _,
        out("x11") _,
        out("x12") _,
        out("x13") _,
        out("v0") _,
        out("v1") _,
        out("v2") _,
        out("v3") _,
        out("v4") _,
        out("v5") _,
        out("v6") _,
        out("v7") _,
        out("v8") _,
        out("v9") _,
        out("v10") _,
        out("v11") _,
        out("v12") _,
        out("v13") _,
        out("v14") _,
        out("v15") _,
        out("v16") _,
        out("v17") _,
        out("v18") _,
        out("v19") _,
        out("v20") _,
        out("v21") _,
        out("v22") _,
        out("v23") _,
        out("v24") _,
        out("v25") _,
        out("v26") _,
        out("v27") _,
        out("v28") _,
        out("v29") _,
        out("v30") _,
        out("v31") _,
        options(nostack),
    );
}

/// NEON SIMD weight unpacker + 4×4 `u32` panel transposer for all 7 SME2-accelerated formats.
/// Packs `n_m_tiles` row-tiles × `n_blks` blocks directly into `[m_group][sb][g][t_m][svl_b]`
/// layout (zeroing any padding rows `>= m_rows` in place with zero pre-zero pass).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[allow(clippy::too_many_arguments)]
unsafe fn unpack_sme2_strip_neon(
    qtype: GgmlType,
    w_m_chunk: &[u8],
    row_bytes: usize,
    m_rows: usize,
    n_m_tiles: usize,
    svl_b: usize,
    b0: usize,
    n_blks: usize,
    scratch: &mut Sme2Scratch,
) {
    use std::arch::aarch64::*;
    let svl_s = svl_b / 4;
    let m_stride = n_m_tiles * svl_s;
    let k_groups = if qtype == GgmlType::Q6K {
        4usize
    } else {
        8usize
    };
    let n_sb = match qtype {
        GgmlType::Q8_0 | GgmlType::Q4_0 | GgmlType::Iq4Nl => n_blks,
        GgmlType::Iq4Xs | GgmlType::Q4K | GgmlType::Q5K => n_blks * 8,
        GgmlType::Q6K => n_blks * 16,
        _ => unreachable!(),
    };

    let w_base = w_m_chunk.as_ptr();
    let wp_base = scratch.w_panels_mut_ptr();
    let ws_ptr = scratch.w_scales.as_mut_ptr();
    let wm_ptr = scratch.w_mins.as_mut_ptr();
    let q6d_ptr = scratch.q6k_d.as_mut_ptr();
    let q6sc_ptr = scratch.q6k_sc.as_mut_ptr();
    let zero_v = vdupq_n_s8(0);

    let mut m_start = 0usize;
    while m_start < n_m_tiles {
        let group_tiles = if n_m_tiles - m_start >= 4 { 4 } else { 1 };
        let g_stride = group_tiles * svl_b;
        let sb_stride = k_groups * g_stride;
        let wp_group = wp_base.add(m_start * n_sb * k_groups * svl_b);

        for t_m in 0..group_tiles {
            let tile_row0 = (m_start + t_m) * svl_s;
            let tile_rows = m_rows.saturating_sub(tile_row0).min(svl_s);
            let wp_tile = wp_group.add(t_m * svl_b);

            // Process 1 super-block (256 cols = 64 cache lines = 4 KB) across all `svl_s` rows
            // of the tile before advancing `b_loc`, so all four 16-byte row-quadrants
            // (`r0 = 0, 4, 8, 12`) complete every 64-byte `w_panels` cache line inside L1D
            // with zero L1↔L2 RFO thrashing!
            match qtype {
                GgmlType::Q8_0 | GgmlType::Q4_0 | GgmlType::Iq4Nl => {
                    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
                    let mask = vdupq_n_u8(0x0f);
                    let eight = vdupq_n_s8(8);
                    let blk_bytes = match qtype {
                        GgmlType::Q8_0 => BYTES_Q8_0,
                        GgmlType::Q4_0 => BYTES_Q4_0,
                        GgmlType::Iq4Nl => BYTES_IQ4_NL,
                        _ => unreachable!(),
                    };
                    let mut b_chunk = 0usize;
                    while b_chunk < n_blks {
                        let b_end = (b_chunk + 8).min(n_blks);
                        let mut r0 = 0usize;
                        while r0 < svl_s {
                            let wp_r0 = wp_tile.add(r0 * 4);
                            if r0 >= tile_rows {
                                for b_loc in b_chunk..b_end {
                                    zero_4rows_panel_neon(
                                        wp_r0.add(b_loc * sb_stride),
                                        8,
                                        g_stride,
                                    );
                                }
                                r0 += 4;
                                continue;
                            }
                            let r_cnt = (tile_rows - r0).min(4);
                            let r_glob0 = tile_row0 + r0;
                            let mut r_ptrs = [w_base; 4];
                            for (k, slot) in r_ptrs.iter_mut().enumerate().take(r_cnt) {
                                *slot = w_base.add((r_glob0 + k) * row_bytes);
                            }
                            for b_loc in b_chunk..b_end {
                                let off = (b0 + b_loc) * blk_bytes;
                                let ws_row = ws_ptr.add(b_loc * m_stride + r_glob0);
                                let dst = wp_r0.add(b_loc * sb_stride);
                                let mut lo = [zero_v; 4];
                                let mut hi = [zero_v; 4];
                                match qtype {
                                    GgmlType::Q8_0 => {
                                        for k in 0..r_cnt {
                                            let rp = r_ptrs[k].add(off);
                                            *ws_row.add(k) =
                                                f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
                                            let qs = rp.add(2) as *const i8;
                                            lo[k] = vld1q_s8(qs);
                                            hi[k] = vld1q_s8(qs.add(16));
                                        }
                                    }
                                    GgmlType::Q4_0 => {
                                        for k in 0..r_cnt {
                                            let rp = r_ptrs[k].add(off);
                                            *ws_row.add(k) =
                                                f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
                                            let raw = vld1q_u8(rp.add(2));
                                            lo[k] = vsubq_s8(
                                                vreinterpretq_s8_u8(vandq_u8(raw, mask)),
                                                eight,
                                            );
                                            hi[k] = vsubq_s8(
                                                vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)),
                                                eight,
                                            );
                                        }
                                    }
                                    GgmlType::Iq4Nl => {
                                        for k in 0..r_cnt {
                                            let rp = r_ptrs[k].add(off);
                                            *ws_row.add(k) =
                                                f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
                                            let raw = vld1q_u8(rp.add(2));
                                            lo[k] = vqtbl1q_s8(lut, vandq_u8(raw, mask));
                                            hi[k] = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
                                        }
                                    }
                                    _ => unreachable!(),
                                }
                                store_4x4_i8_transposed(lo[0], lo[1], lo[2], lo[3], dst, g_stride);
                                store_4x4_i8_transposed(
                                    hi[0],
                                    hi[1],
                                    hi[2],
                                    hi[3],
                                    dst.add(4 * g_stride),
                                    g_stride,
                                );
                            }
                            r0 += 4;
                        }
                        b_chunk = b_end;
                    }
                }
                GgmlType::Iq4Xs => {
                    let lut = vld1q_s8(KVALUES_IQ4NL.as_ptr());
                    let mask = vdupq_n_u8(0x0f);
                    for b_loc in 0..n_blks {
                        let blk_off = (b0 + b_loc) * BYTES_IQ4_XS;
                        let mut r0 = 0usize;
                        while r0 < svl_s {
                            let wp_r0 = wp_tile.add(r0 * 4);
                            if r0 >= tile_rows {
                                for ib in 0..8 {
                                    zero_4rows_panel_neon(
                                        wp_r0.add((b_loc * 8 + ib) * sb_stride),
                                        8,
                                        g_stride,
                                    );
                                }
                                r0 += 4;
                                continue;
                            }
                            let r_cnt = (tile_rows - r0).min(4);
                            let r_glob0 = tile_row0 + r0;
                            let mut r_ptrs = [w_base; 4];
                            let mut ds = [0.0f32; 4];
                            let mut shs = [0u16; 4];
                            let mut sls = [0u32; 4];
                            for k in 0..r_cnt {
                                let row_p = w_base.add((r_glob0 + k) * row_bytes);
                                r_ptrs[k] = row_p;
                                let rp = row_p.add(blk_off);
                                ds[k] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
                                shs[k] = u16::from_le_bytes([*rp.add(2), *rp.add(3)]);
                                sls[k] = u32::from_le_bytes([
                                    *rp.add(4),
                                    *rp.add(5),
                                    *rp.add(6),
                                    *rp.add(7),
                                ]);
                            }
                            if r_cnt == 4 {
                                let ds_v = vld1q_f32(ds.as_ptr());
                                let qs0 = r_ptrs[0].add(blk_off + 8);
                                let qs1 = r_ptrs[1].add(blk_off + 8);
                                let qs2 = r_ptrs[2].add(blk_off + 8);
                                let qs3 = r_ptrs[3].add(blk_off + 8);
                                for ib in 0..8 {
                                    let sb = b_loc * 8 + ib;
                                    let ws_row = ws_ptr.add(sb * m_stride + r_glob0);
                                    let sh_shift = 2 * ib;
                                    let sl_shift = 4 * ib;
                                    let ls0 = (((sls[0] >> sl_shift) & 0x0f)
                                        | (u32::from((shs[0] >> sh_shift) & 3) << 4))
                                        as i32
                                        - 32;
                                    let ls1 = (((sls[1] >> sl_shift) & 0x0f)
                                        | (u32::from((shs[1] >> sh_shift) & 3) << 4))
                                        as i32
                                        - 32;
                                    let ls2 = (((sls[2] >> sl_shift) & 0x0f)
                                        | (u32::from((shs[2] >> sh_shift) & 3) << 4))
                                        as i32
                                        - 32;
                                    let ls3 = (((sls[3] >> sl_shift) & 0x0f)
                                        | (u32::from((shs[3] >> sh_shift) & 3) << 4))
                                        as i32
                                        - 32;
                                    let ls_arr = [ls0, ls1, ls2, ls3];
                                    vst1q_f32(
                                        ws_row,
                                        vmulq_f32(ds_v, vcvtq_f32_s32(vld1q_s32(ls_arr.as_ptr()))),
                                    );
                                    let ib_off = ib * 16;
                                    let raw0 = vld1q_u8(qs0.add(ib_off));
                                    let raw1 = vld1q_u8(qs1.add(ib_off));
                                    let raw2 = vld1q_u8(qs2.add(ib_off));
                                    let raw3 = vld1q_u8(qs3.add(ib_off));
                                    let dst = wp_r0.add(sb * sb_stride);
                                    store_4x4_i8_transposed(
                                        vqtbl1q_s8(lut, vandq_u8(raw0, mask)),
                                        vqtbl1q_s8(lut, vandq_u8(raw1, mask)),
                                        vqtbl1q_s8(lut, vandq_u8(raw2, mask)),
                                        vqtbl1q_s8(lut, vandq_u8(raw3, mask)),
                                        dst,
                                        g_stride,
                                    );
                                    store_4x4_i8_transposed(
                                        vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw0)),
                                        vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw1)),
                                        vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw2)),
                                        vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw3)),
                                        dst.add(4 * g_stride),
                                        g_stride,
                                    );
                                }
                            } else {
                                for ib in 0..8 {
                                    let sb = b_loc * 8 + ib;
                                    let ws_row = ws_ptr.add(sb * m_stride + r_glob0);
                                    let sh_shift = 2 * ib;
                                    let sl_shift = 4 * ib;
                                    let qs_off = blk_off + 8 + ib * 16;
                                    let mut lo = [zero_v; 4];
                                    let mut hi = [zero_v; 4];
                                    for k in 0..r_cnt {
                                        let ls = ((sls[k] >> sl_shift) & 0x0f)
                                            | (u32::from((shs[k] >> sh_shift) & 3) << 4);
                                        *ws_row.add(k) = ds[k] * ((ls as i32) - 32) as f32;
                                        let raw = vld1q_u8(r_ptrs[k].add(qs_off));
                                        lo[k] = vqtbl1q_s8(lut, vandq_u8(raw, mask));
                                        hi[k] = vqtbl1q_s8(lut, vshrq_n_u8::<4>(raw));
                                    }
                                    let dst = wp_r0.add(sb * sb_stride);
                                    store_4x4_i8_transposed(
                                        lo[0], lo[1], lo[2], lo[3], dst, g_stride,
                                    );
                                    store_4x4_i8_transposed(
                                        hi[0],
                                        hi[1],
                                        hi[2],
                                        hi[3],
                                        dst.add(4 * g_stride),
                                        g_stride,
                                    );
                                }
                            }
                            r0 += 4;
                        }
                    }
                }
                GgmlType::Q4K => {
                    let mask = vdupq_n_u8(0x0f);
                    for b_loc in 0..n_blks {
                        let blk_off = (b0 + b_loc) * BYTES_Q4_K;
                        let mut r0 = 0usize;
                        while r0 < svl_s {
                            let wp_r0 = wp_tile.add(r0 * 4);
                            if r0 >= tile_rows {
                                for j in 0..8 {
                                    zero_4rows_panel_neon(
                                        wp_r0.add((b_loc * 8 + j) * sb_stride),
                                        8,
                                        g_stride,
                                    );
                                }
                                r0 += 4;
                                continue;
                            }
                            let r_cnt = (tile_rows - r0).min(4);
                            let r_glob0 = tile_row0 + r0;
                            let mut r_ptrs = [w_base; 4];
                            let mut ds = [0.0f32; 4];
                            let mut dmins = [0.0f32; 4];
                            let mut scs = [[0u8; 8]; 4];
                            let mut mins = [[0u8; 8]; 4];
                            for k in 0..r_cnt {
                                let row_p = w_base.add((r_glob0 + k) * row_bytes);
                                r_ptrs[k] = row_p;
                                let rp = row_p.add(blk_off);
                                ds[k] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
                                dmins[k] = f16_to_f32(u16::from_le_bytes([*rp.add(2), *rp.add(3)]));
                                let (sc, mn) = unpack_k4_scales_mins(core::slice::from_raw_parts(
                                    rp.add(4),
                                    12,
                                ));
                                scs[k] = sc;
                                mins[k] = mn;
                            }
                            for chunk in 0..4 {
                                let j0 = chunk * 2;
                                let j1 = j0 + 1;
                                let sb0 = b_loc * 8 + j0;
                                let sb1 = b_loc * 8 + j1;
                                let qp_off = blk_off + 16 + chunk * 32;
                                let mut lo0 = [zero_v; 4];
                                let mut lo1 = [zero_v; 4];
                                let mut hi0 = [zero_v; 4];
                                let mut hi1 = [zero_v; 4];
                                for k in 0..r_cnt {
                                    *ws_ptr.add(sb0 * m_stride + r_glob0 + k) =
                                        ds[k] * f32::from(scs[k][j0]);
                                    *wm_ptr.add(sb0 * m_stride + r_glob0 + k) =
                                        dmins[k] * f32::from(mins[k][j0]);
                                    *ws_ptr.add(sb1 * m_stride + r_glob0 + k) =
                                        ds[k] * f32::from(scs[k][j1]);
                                    *wm_ptr.add(sb1 * m_stride + r_glob0 + k) =
                                        dmins[k] * f32::from(mins[k][j1]);
                                    let qp = r_ptrs[k].add(qp_off);
                                    let raw0 = vld1q_u8(qp);
                                    let raw1 = vld1q_u8(qp.add(16));
                                    lo0[k] = vreinterpretq_s8_u8(vandq_u8(raw0, mask));
                                    lo1[k] = vreinterpretq_s8_u8(vandq_u8(raw1, mask));
                                    hi0[k] = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw0));
                                    hi1[k] = vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw1));
                                }
                                let dst0 = wp_r0.add(sb0 * sb_stride);
                                store_4x4_i8_transposed(
                                    lo0[0], lo0[1], lo0[2], lo0[3], dst0, g_stride,
                                );
                                store_4x4_i8_transposed(
                                    lo1[0],
                                    lo1[1],
                                    lo1[2],
                                    lo1[3],
                                    dst0.add(4 * g_stride),
                                    g_stride,
                                );
                                let dst1 = wp_r0.add(sb1 * sb_stride);
                                store_4x4_i8_transposed(
                                    hi0[0], hi0[1], hi0[2], hi0[3], dst1, g_stride,
                                );
                                store_4x4_i8_transposed(
                                    hi1[0],
                                    hi1[1],
                                    hi1[2],
                                    hi1[3],
                                    dst1.add(4 * g_stride),
                                    g_stride,
                                );
                            }
                            r0 += 4;
                        }
                    }
                }
                GgmlType::Q5K => {
                    let mask = vdupq_n_u8(0x0f);
                    let bit16 = vdupq_n_u8(16);
                    let zero_u8 = vdupq_n_u8(0);
                    for b_loc in 0..n_blks {
                        let blk_off = (b0 + b_loc) * BYTES_Q5_K;
                        let mut r0 = 0usize;
                        while r0 < svl_s {
                            let wp_r0 = wp_tile.add(r0 * 4);
                            if r0 >= tile_rows {
                                for j in 0..8 {
                                    zero_4rows_panel_neon(
                                        wp_r0.add((b_loc * 8 + j) * sb_stride),
                                        8,
                                        g_stride,
                                    );
                                }
                                r0 += 4;
                                continue;
                            }
                            let r_cnt = (tile_rows - r0).min(4);
                            let r_glob0 = tile_row0 + r0;
                            let mut r_ptrs = [w_base; 4];
                            let mut ds = [0.0f32; 4];
                            let mut dmins = [0.0f32; 4];
                            let mut scs = [[0u8; 8]; 4];
                            let mut mins = [[0u8; 8]; 4];
                            let mut qh0s = [zero_u8; 4];
                            let mut qh1s = [zero_u8; 4];
                            for k in 0..r_cnt {
                                let row_p = w_base.add((r_glob0 + k) * row_bytes);
                                r_ptrs[k] = row_p;
                                let rp = row_p.add(blk_off);
                                ds[k] = f16_to_f32(u16::from_le_bytes([*rp, *rp.add(1)]));
                                dmins[k] = f16_to_f32(u16::from_le_bytes([*rp.add(2), *rp.add(3)]));
                                let (sc, mn) = unpack_k4_scales_mins(core::slice::from_raw_parts(
                                    rp.add(4),
                                    12,
                                ));
                                scs[k] = sc;
                                mins[k] = mn;
                                qh0s[k] = vld1q_u8(rp.add(16));
                                qh1s[k] = vld1q_u8(rp.add(32));
                            }
                            for chunk in 0..4 {
                                let j0 = chunk * 2;
                                let j1 = j0 + 1;
                                let u1 = vdupq_n_u8(1u8 << j0);
                                let u2 = vdupq_n_u8(1u8 << j1);
                                let sb0 = b_loc * 8 + j0;
                                let sb1 = b_loc * 8 + j1;
                                let qp_off = blk_off + 48 + chunk * 32;
                                let mut lo0 = [zero_v; 4];
                                let mut lo1 = [zero_v; 4];
                                let mut hi0 = [zero_v; 4];
                                let mut hi1 = [zero_v; 4];
                                for k in 0..r_cnt {
                                    *ws_ptr.add(sb0 * m_stride + r_glob0 + k) =
                                        ds[k] * f32::from(scs[k][j0]);
                                    *wm_ptr.add(sb0 * m_stride + r_glob0 + k) =
                                        dmins[k] * f32::from(mins[k][j0]);
                                    *ws_ptr.add(sb1 * m_stride + r_glob0 + k) =
                                        ds[k] * f32::from(scs[k][j1]);
                                    *wm_ptr.add(sb1 * m_stride + r_glob0 + k) =
                                        dmins[k] * f32::from(mins[k][j1]);
                                    let qp = r_ptrs[k].add(qp_off);
                                    let raw0 = vld1q_u8(qp);
                                    let raw1 = vld1q_u8(qp.add(16));
                                    lo0[k] = vreinterpretq_s8_u8(vorrq_u8(
                                        vandq_u8(raw0, mask),
                                        vandq_u8(vtstq_u8(qh0s[k], u1), bit16),
                                    ));
                                    lo1[k] = vreinterpretq_s8_u8(vorrq_u8(
                                        vandq_u8(raw1, mask),
                                        vandq_u8(vtstq_u8(qh1s[k], u1), bit16),
                                    ));
                                    hi0[k] = vreinterpretq_s8_u8(vorrq_u8(
                                        vshrq_n_u8::<4>(raw0),
                                        vandq_u8(vtstq_u8(qh0s[k], u2), bit16),
                                    ));
                                    hi1[k] = vreinterpretq_s8_u8(vorrq_u8(
                                        vshrq_n_u8::<4>(raw1),
                                        vandq_u8(vtstq_u8(qh1s[k], u2), bit16),
                                    ));
                                }
                                let dst0 = wp_r0.add(sb0 * sb_stride);
                                store_4x4_i8_transposed(
                                    lo0[0], lo0[1], lo0[2], lo0[3], dst0, g_stride,
                                );
                                store_4x4_i8_transposed(
                                    lo1[0],
                                    lo1[1],
                                    lo1[2],
                                    lo1[3],
                                    dst0.add(4 * g_stride),
                                    g_stride,
                                );
                                let dst1 = wp_r0.add(sb1 * sb_stride);
                                store_4x4_i8_transposed(
                                    hi0[0], hi0[1], hi0[2], hi0[3], dst1, g_stride,
                                );
                                store_4x4_i8_transposed(
                                    hi1[0],
                                    hi1[1],
                                    hi1[2],
                                    hi1[3],
                                    dst1.add(4 * g_stride),
                                    g_stride,
                                );
                            }
                            r0 += 4;
                        }
                    }
                }
                GgmlType::Q6K => {
                    let mask0f = vdupq_n_u8(0x0f);
                    let mask03 = vdupq_n_u8(0x03);
                    let mask0c = vdupq_n_u8(0x0c);
                    let mask30 = vdupq_n_u8(0x30);
                    let c32 = vdupq_n_s8(32);
                    let zero_u8 = vdupq_n_u8(0);
                    for b_loc in 0..n_blks {
                        let blk_off = (b0 + b_loc) * BYTES_Q6_K;
                        let mut r0 = 0usize;
                        while r0 < svl_s {
                            let wp_r0 = wp_tile.add(r0 * 4);
                            if r0 >= tile_rows {
                                for s in 0..16 {
                                    zero_4rows_panel_neon(
                                        wp_r0.add((b_loc * 16 + s) * sb_stride),
                                        4,
                                        g_stride,
                                    );
                                }
                                r0 += 4;
                                continue;
                            }
                            let r_cnt = (tile_rows - r0).min(4);
                            let r_glob0 = tile_row0 + r0;
                            let mut r_ptrs = [w_base; 4];
                            for (k, slot) in r_ptrs.iter_mut().enumerate().take(r_cnt) {
                                let row_p = w_base.add((r_glob0 + k) * row_bytes);
                                *slot = row_p;
                                let rp = row_p.add(blk_off);
                                *q6d_ptr.add(b_loc * m_stride + r_glob0 + k) =
                                    f16_to_f32(u16::from_le_bytes([*rp.add(208), *rp.add(209)]));
                                let scp = rp.add(192);
                                for s in 0..16 {
                                    *q6sc_ptr.add((b_loc * 16 + s) * m_stride + r_glob0 + k) =
                                        i32::from(*scp.add(s) as i8);
                                }
                            }
                            for half in 0..2 {
                                let ql_off = blk_off + half * 64;
                                let qh_off = blk_off + 128 + half * 32;
                                let sb_base = b_loc * 16 + half * 8;
                                let mut ql0 = [zero_u8; 4];
                                let mut ql16 = [zero_u8; 4];
                                let mut ql32 = [zero_u8; 4];
                                let mut ql48 = [zero_u8; 4];
                                let mut qh0 = [zero_u8; 4];
                                let mut qh16 = [zero_u8; 4];
                                for k in 0..r_cnt {
                                    let qlp = r_ptrs[k].add(ql_off);
                                    let qhp = r_ptrs[k].add(qh_off);
                                    ql0[k] = vld1q_u8(qlp);
                                    ql16[k] = vld1q_u8(qlp.add(16));
                                    ql32[k] = vld1q_u8(qlp.add(32));
                                    ql48[k] = vld1q_u8(qlp.add(48));
                                    qh0[k] = vld1q_u8(qhp);
                                    qh16[k] = vld1q_u8(qhp.add(16));
                                }
                                let mut w_sub = [[zero_v; 4]; 8];
                                for k in 0..r_cnt {
                                    w_sub[0][k] = vsubq_s8(
                                        vreinterpretq_s8_u8(vorrq_u8(
                                            vandq_u8(ql0[k], mask0f),
                                            vshlq_n_u8::<4>(vandq_u8(qh0[k], mask03)),
                                        )),
                                        c32,
                                    );
                                    w_sub[1][k] = vsubq_s8(
                                        vreinterpretq_s8_u8(vorrq_u8(
                                            vandq_u8(ql16[k], mask0f),
                                            vshlq_n_u8::<4>(vandq_u8(qh16[k], mask03)),
                                        )),
                                        c32,
                                    );
                                    w_sub[2][k] = vsubq_s8(
                                        vreinterpretq_s8_u8(vorrq_u8(
                                            vandq_u8(ql32[k], mask0f),
                                            vshlq_n_u8::<2>(vandq_u8(qh0[k], mask0c)),
                                        )),
                                        c32,
                                    );
                                    w_sub[3][k] = vsubq_s8(
                                        vreinterpretq_s8_u8(vorrq_u8(
                                            vandq_u8(ql48[k], mask0f),
                                            vshlq_n_u8::<2>(vandq_u8(qh16[k], mask0c)),
                                        )),
                                        c32,
                                    );
                                    w_sub[4][k] = vsubq_s8(
                                        vreinterpretq_s8_u8(vorrq_u8(
                                            vshrq_n_u8::<4>(ql0[k]),
                                            vandq_u8(qh0[k], mask30),
                                        )),
                                        c32,
                                    );
                                    w_sub[5][k] = vsubq_s8(
                                        vreinterpretq_s8_u8(vorrq_u8(
                                            vshrq_n_u8::<4>(ql16[k]),
                                            vandq_u8(qh16[k], mask30),
                                        )),
                                        c32,
                                    );
                                    w_sub[6][k] = vsubq_s8(
                                        vreinterpretq_s8_u8(vorrq_u8(
                                            vshrq_n_u8::<4>(ql32[k]),
                                            vandq_u8(vshrq_n_u8::<2>(qh0[k]), mask30),
                                        )),
                                        c32,
                                    );
                                    w_sub[7][k] = vsubq_s8(
                                        vreinterpretq_s8_u8(vorrq_u8(
                                            vshrq_n_u8::<4>(ql48[k]),
                                            vandq_u8(vshrq_n_u8::<2>(qh16[k]), mask30),
                                        )),
                                        c32,
                                    );
                                }
                                for (local_sb, sub_v) in w_sub.iter().enumerate() {
                                    store_4x4_i8_transposed(
                                        sub_v[0],
                                        sub_v[1],
                                        sub_v[2],
                                        sub_v[3],
                                        wp_r0.add((sb_base + local_sb) * sb_stride),
                                        g_stride,
                                    );
                                }
                            }
                            r0 += 4;
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
        m_start += group_tiles;
    }
}

/// Portable scalar weight unpacker producing the identical `[m_group][sb][g][t_m][svl_b]` layout
/// on non-`aarch64` test targets (`x86_64`, `wasm32-wasip1`).
#[cfg(all(test, not(target_arch = "aarch64")))]
#[allow(clippy::too_many_arguments)]
fn unpack_sme2_strip_scalar(
    qtype: GgmlType,
    w_m_chunk: &[u8],
    row_bytes: usize,
    m_rows: usize,
    n_m_tiles: usize,
    svl_b: usize,
    b0: usize,
    n_blks: usize,
    scratch: &mut Sme2Scratch,
) {
    let svl_s = svl_b / 4;
    let m_stride = n_m_tiles * svl_s;
    let k_groups = if qtype == GgmlType::Q6K {
        4usize
    } else {
        8usize
    };
    let n_sb = match qtype {
        GgmlType::Q8_0 | GgmlType::Q4_0 | GgmlType::Iq4Nl => n_blks,
        GgmlType::Iq4Xs | GgmlType::Q4K | GgmlType::Q5K => n_blks * 8,
        GgmlType::Q6K => n_blks * 16,
        _ => unreachable!(),
    };
    let total_w_bytes = n_m_tiles * n_sb * k_groups * svl_b;
    // SAFETY: `scratch.w_panels` is sized to at least `total_w_bytes`.
    let w_panels =
        unsafe { core::slice::from_raw_parts_mut(scratch.w_panels_mut_ptr(), total_w_bytes) };
    if m_rows < m_stride {
        w_panels.fill(0);
    }

    let mut m_start = 0usize;
    while m_start < n_m_tiles {
        let group_tiles = if n_m_tiles - m_start >= 4 { 4 } else { 1 };
        let g_stride = group_tiles * svl_b;
        let sb_stride = k_groups * g_stride;
        let group_off = m_start * n_sb * k_groups * svl_b;

        for t_m in 0..group_tiles {
            let tile_row0 = (m_start + t_m) * svl_s;
            let tile_rows = m_rows.saturating_sub(tile_row0).min(svl_s);
            for r in 0..tile_rows {
                let r_glob = tile_row0 + r;
                let row_slice = &w_m_chunk[r_glob * row_bytes..(r_glob + 1) * row_bytes];
                let tile_r_off = group_off + t_m * svl_b + r * 4;
                match qtype {
                    GgmlType::Q8_0 | GgmlType::Q4_0 | GgmlType::Iq4Nl => {
                        let blk_bytes = match qtype {
                            GgmlType::Q8_0 => BYTES_Q8_0,
                            GgmlType::Q4_0 => BYTES_Q4_0,
                            GgmlType::Iq4Nl => BYTES_IQ4_NL,
                            _ => unreachable!(),
                        };
                        for b_loc in 0..n_blks {
                            let blk =
                                &row_slice[(b0 + b_loc) * blk_bytes..(b0 + b_loc + 1) * blk_bytes];
                            scratch.w_scales[b_loc * m_stride + r_glob] =
                                f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
                            let mut q32 = [0i8; 32];
                            match qtype {
                                GgmlType::Q8_0 => {
                                    for (k, slot) in q32.iter_mut().enumerate() {
                                        *slot = blk[2 + k] as i8;
                                    }
                                }
                                GgmlType::Q4_0 => {
                                    for j in 0..16 {
                                        let byte = blk[2 + j];
                                        q32[j] = ((byte & 0x0f) as i8) - 8;
                                        q32[16 + j] = ((byte >> 4) as i8) - 8;
                                    }
                                }
                                GgmlType::Iq4Nl => {
                                    for j in 0..16 {
                                        let byte = blk[2 + j];
                                        q32[j] = KVALUES_IQ4NL[usize::from(byte & 0x0f)];
                                        q32[16 + j] = KVALUES_IQ4NL[usize::from(byte >> 4)];
                                    }
                                }
                                _ => unreachable!(),
                            }
                            let sb_base = tile_r_off + b_loc * sb_stride;
                            for g in 0..8 {
                                let dst = sb_base + g * g_stride;
                                w_panels[dst..dst + 4].copy_from_slice(&q32[g * 4..g * 4 + 4]);
                            }
                        }
                    }
                    GgmlType::Iq4Xs => {
                        for b_loc in 0..n_blks {
                            let blk = &row_slice
                                [(b0 + b_loc) * BYTES_IQ4_XS..(b0 + b_loc + 1) * BYTES_IQ4_XS];
                            let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
                            let scales_h = u16::from_le_bytes([blk[2], blk[3]]);
                            let scales_l = &blk[4..8];
                            let qs = &blk[8..136];
                            for ib in 0..8 {
                                let sb = b_loc * 8 + ib;
                                let ls = u16::from((scales_l[ib / 2] >> (4 * (ib % 2))) & 0x0f)
                                    | (((scales_h >> (2 * ib)) & 3) << 4);
                                scratch.w_scales[sb * m_stride + r_glob] =
                                    d * (i32::from(ls) - 32) as f32;
                                let qs_ib = &qs[ib * 16..(ib + 1) * 16];
                                let mut q32 = [0i8; 32];
                                for j in 0..16 {
                                    let byte = qs_ib[j];
                                    q32[j] = KVALUES_IQ4NL[usize::from(byte & 0x0f)];
                                    q32[16 + j] = KVALUES_IQ4NL[usize::from(byte >> 4)];
                                }
                                let sb_base = tile_r_off + sb * sb_stride;
                                for g in 0..8 {
                                    let dst = sb_base + g * g_stride;
                                    w_panels[dst..dst + 4].copy_from_slice(&q32[g * 4..g * 4 + 4]);
                                }
                            }
                        }
                    }
                    GgmlType::Q4K | GgmlType::Q5K => {
                        let blk_bytes = if qtype == GgmlType::Q4K {
                            BYTES_Q4_K
                        } else {
                            BYTES_Q5_K
                        };
                        for b_loc in 0..n_blks {
                            let blk =
                                &row_slice[(b0 + b_loc) * blk_bytes..(b0 + b_loc + 1) * blk_bytes];
                            let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
                            let dmin = f16_to_f32(u16::from_le_bytes([blk[2], blk[3]]));
                            let scales = &blk[4..16];
                            for j in 0..8 {
                                let sb = b_loc * 8 + j;
                                let (sc, m) = get_scale_min_k4(j, scales);
                                scratch.w_scales[sb * m_stride + r_glob] = d * f32::from(sc);
                                scratch.w_mins[sb * m_stride + r_glob] = dmin * f32::from(m);
                                let chunk = j / 2;
                                let nib_shift = (j & 1) * 4;
                                let mut q32 = [0i8; 32];
                                if qtype == GgmlType::Q4K {
                                    let qs = &blk[16 + chunk * 32..16 + (chunk + 1) * 32];
                                    for l in 0..32 {
                                        q32[l] = ((qs[l] >> nib_shift) & 0x0f) as i8;
                                    }
                                } else {
                                    let qh = &blk[16..48];
                                    let qs = &blk[48 + chunk * 32..48 + (chunk + 1) * 32];
                                    let hbit = 1u8 << j;
                                    for l in 0..32 {
                                        let lo = (qs[l] >> nib_shift) & 0x0f;
                                        let hi = if (qh[l] & hbit) != 0 { 16 } else { 0 };
                                        q32[l] = (lo | hi) as i8;
                                    }
                                }
                                let sb_base = tile_r_off + sb * sb_stride;
                                for g in 0..8 {
                                    let dst = sb_base + g * g_stride;
                                    w_panels[dst..dst + 4].copy_from_slice(&q32[g * 4..g * 4 + 4]);
                                }
                            }
                        }
                    }
                    GgmlType::Q6K => {
                        for b_loc in 0..n_blks {
                            let blk = &row_slice
                                [(b0 + b_loc) * BYTES_Q6_K..(b0 + b_loc + 1) * BYTES_Q6_K];
                            let ql = &blk[0..128];
                            let qh = &blk[128..192];
                            let scales = &blk[192..208];
                            scratch.q6k_d[b_loc * m_stride + r_glob] =
                                f16_to_f32(u16::from_le_bytes([blk[208], blk[209]]));
                            for (s, &sc_byte) in scales.iter().enumerate() {
                                scratch.q6k_sc[(b_loc * 16 + s) * m_stride + r_glob] =
                                    i32::from(sc_byte as i8);
                            }
                            for half in 0..2 {
                                let ql_h = &ql[half * 64..(half + 1) * 64];
                                let qh_h = &qh[half * 32..(half + 1) * 32];
                                let mut q_chunk = [[0i8; 16]; 8];
                                for l in 0..32 {
                                    let h = qh_h[l];
                                    let q1 = (((ql_h[l] & 0x0f) | ((h & 0x03) << 4)) as i8) - 32;
                                    let q2 = (((ql_h[l + 32] & 0x0f) | (((h >> 2) & 0x03) << 4))
                                        as i8)
                                        - 32;
                                    let q3 =
                                        (((ql_h[l] >> 4) | (((h >> 4) & 0x03) << 4)) as i8) - 32;
                                    let q4 = (((ql_h[l + 32] >> 4) | (((h >> 6) & 0x03) << 4))
                                        as i8)
                                        - 32;
                                    let sub16 = l / 16;
                                    let pos = l % 16;
                                    q_chunk[sub16][pos] = q1;
                                    q_chunk[2 + sub16][pos] = q2;
                                    q_chunk[4 + sub16][pos] = q3;
                                    q_chunk[6 + sub16][pos] = q4;
                                }
                                let sb_base = b_loc * 16 + half * 8;
                                for (local_sb, q_sub) in q_chunk.iter().enumerate() {
                                    let base = tile_r_off + (sb_base + local_sb) * sb_stride;
                                    for g in 0..4 {
                                        let dst = base + g * g_stride;
                                        w_panels[dst..dst + 4]
                                            .copy_from_slice(&q_sub[g * 4..g * 4 + 4]);
                                    }
                                }
                            }
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
        m_start += group_tiles;
    }
}

/// NEON 4×4 `f32` transpose writing four contiguous `float32x4_t` row-quads directly into
/// `outs_4[0..4][row_off..row_off + 4]`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn store_4x4_f32_to_outs_neon(
    r0: std::arch::aarch64::float32x4_t,
    r1: std::arch::aarch64::float32x4_t,
    r2: std::arch::aarch64::float32x4_t,
    r3: std::arch::aarch64::float32x4_t,
    outs_4: &mut [&mut [f32]],
    row_off: usize,
) {
    use std::arch::aarch64::*;
    let t0 = vtrn1q_f32(r0, r1);
    let t1 = vtrn2q_f32(r0, r1);
    let t2 = vtrn1q_f32(r2, r3);
    let t3 = vtrn2q_f32(r2, r3);
    let c0 = vreinterpretq_f32_f64(vtrn1q_f64(
        vreinterpretq_f64_f32(t0),
        vreinterpretq_f64_f32(t2),
    ));
    let c1 = vreinterpretq_f32_f64(vtrn1q_f64(
        vreinterpretq_f64_f32(t1),
        vreinterpretq_f64_f32(t3),
    ));
    let c2 = vreinterpretq_f32_f64(vtrn2q_f64(
        vreinterpretq_f64_f32(t0),
        vreinterpretq_f64_f32(t2),
    ));
    let c3 = vreinterpretq_f32_f64(vtrn2q_f64(
        vreinterpretq_f64_f32(t1),
        vreinterpretq_f64_f32(t3),
    ));
    vst1q_f32(outs_4[0].as_mut_ptr().add(row_off), c0);
    vst1q_f32(outs_4[1].as_mut_ptr().add(row_off), c1);
    vst1q_f32(outs_4[2].as_mut_ptr().add(row_off), c2);
    vst1q_f32(outs_4[3].as_mut_ptr().add(row_off), c3);
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn scatter_totals_to_outs_neon(
    totals: &[f32],
    m_rows: usize,
    svl_s: usize,
    b_len: usize,
    m_row0: usize,
    outs_tile: &mut [&mut [f32]],
) {
    use std::arch::aarch64::*;
    let tot_ptr = totals.as_ptr();
    let mut r = 0usize;
    while r + 4 <= m_rows {
        let mut t = 0usize;
        while t + 4 <= b_len {
            let p = tot_ptr.add(r * svl_s + t);
            store_4x4_f32_to_outs_neon(
                vld1q_f32(p),
                vld1q_f32(p.add(svl_s)),
                vld1q_f32(p.add(2 * svl_s)),
                vld1q_f32(p.add(3 * svl_s)),
                &mut outs_tile[t..t + 4],
                m_row0 + r,
            );
            t += 4;
        }
        while t < b_len {
            let dst = &mut outs_tile[t][m_row0 + r..m_row0 + r + 4];
            dst[0] = *tot_ptr.add(r * svl_s + t);
            dst[1] = *tot_ptr.add((r + 1) * svl_s + t);
            dst[2] = *tot_ptr.add((r + 2) * svl_s + t);
            dst[3] = *tot_ptr.add((r + 3) * svl_s + t);
            t += 1;
        }
        r += 4;
    }
    while r < m_rows {
        for (t, out_slice) in outs_tile.iter_mut().enumerate().take(b_len) {
            out_slice[m_row0 + r] = *tot_ptr.add(r * svl_s + t);
        }
        r += 1;
    }
}

/// Vectorized 4-row register-blocked NEON `f32x4` epilogue (`SB_CHUNK = 8` sub-blocks = 32 KB
/// L1D working set) converting `c_out` int32 tiles into 0-ULP bit-exact `f32` accumulators in
/// `scratch.totals` for all 7 formats.
///
/// Keeping 16 `float32x4_t` accumulators live in NEON registers across 8 sub-blocks eliminates
/// 87.5% of `totals` memory load/store traffic, avoids 4 KB L1D/DTLB set thrashing on mobile
/// 64 KB L1D caches, and shares activation scale loads 4× via `vmulq_laneq_f32`.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[allow(clippy::too_many_arguments)]
unsafe fn accum_sme2_strip_neon(
    qtype: GgmlType,
    m_rows: usize,
    n_m_tiles: usize,
    svl_s: usize,
    ab0: usize,
    n_blks: usize,
    zero_init: bool,
    tile: &PackedSme2Tile,
    scratch: &mut Sme2Scratch,
) {
    use std::arch::aarch64::*;
    const SB_CHUNK: usize = 8;

    let m_stride = n_m_tiles * svl_s;
    let tile_elems = svl_s * svl_s;
    let n_sb = match qtype {
        GgmlType::Q8_0 | GgmlType::Q4_0 | GgmlType::Iq4Nl => n_blks,
        GgmlType::Iq4Xs | GgmlType::Q4K | GgmlType::Q5K => n_blks * 8,
        GgmlType::Q6K => n_blks * 16,
        _ => unreachable!(),
    };

    let c_base = scratch.c_out_ptr();
    let ws_ptr = scratch.w_scales.as_ptr();
    let wm_ptr = scratch.w_mins.as_ptr();
    let q6d_ptr = scratch.q6k_d.as_ptr();
    let q6sc_ptr = scratch.q6k_sc.as_ptr();
    let a_sc_base = tile.scales.as_ptr();
    let a_bs_base = tile.bsums_f32.as_ptr();
    let tot_base = scratch.totals.as_mut_ptr();
    let zero = vdupq_n_f32(0.0);

    let mut m_start = 0usize;
    while m_start < n_m_tiles {
        let group_tiles = if n_m_tiles - m_start >= 4 { 4 } else { 1 };
        let c_group = c_base.add(m_start * n_sb * tile_elems);
        let sb_c_stride = group_tiles * tile_elems;

        match qtype {
            GgmlType::Q8_0 | GgmlType::Q4_0 | GgmlType::Iq4Nl => {
                if svl_s == 16 {
                    let mut sb0 = 0usize;
                    while sb0 < n_sb {
                        let sb_cnt = (n_sb - sb0).min(SB_CHUNK);
                        let load_zero = sb0 == 0 && zero_init;
                        for t_m in 0..group_tiles {
                            let row0 = (m_start + t_m) * 16;
                            let tile_rows = m_rows.saturating_sub(row0).min(16);
                            let mut r = 0usize;
                            while r + 4 <= tile_rows {
                                let rg = row0 + r;
                                let tr = tot_base.add(rg * 16);
                                let (
                                    mut t00,
                                    mut t01,
                                    mut t02,
                                    mut t03,
                                    mut t10,
                                    mut t11,
                                    mut t12,
                                    mut t13,
                                    mut t20,
                                    mut t21,
                                    mut t22,
                                    mut t23,
                                    mut t30,
                                    mut t31,
                                    mut t32,
                                    mut t33,
                                ) = if load_zero {
                                    (
                                        zero, zero, zero, zero, zero, zero, zero, zero, zero, zero,
                                        zero, zero, zero, zero, zero, zero,
                                    )
                                } else {
                                    (
                                        vld1q_f32(tr),
                                        vld1q_f32(tr.add(4)),
                                        vld1q_f32(tr.add(8)),
                                        vld1q_f32(tr.add(12)),
                                        vld1q_f32(tr.add(16)),
                                        vld1q_f32(tr.add(20)),
                                        vld1q_f32(tr.add(24)),
                                        vld1q_f32(tr.add(28)),
                                        vld1q_f32(tr.add(32)),
                                        vld1q_f32(tr.add(36)),
                                        vld1q_f32(tr.add(40)),
                                        vld1q_f32(tr.add(44)),
                                        vld1q_f32(tr.add(48)),
                                        vld1q_f32(tr.add(52)),
                                        vld1q_f32(tr.add(56)),
                                        vld1q_f32(tr.add(60)),
                                    )
                                };
                                let mut cr = c_group.add(sb0 * sb_c_stride + t_m * 256 + r * 16);
                                let mut ws = ws_ptr.add(sb0 * m_stride + rg);
                                let mut a_sc = a_sc_base.add((ab0 + sb0) * 16);
                                for _ in 0..sb_cnt {
                                    let dw = vld1q_f32(ws);
                                    let as0 = vld1q_f32(a_sc);
                                    let as1 = vld1q_f32(a_sc.add(4));
                                    let as2 = vld1q_f32(a_sc.add(8));
                                    let as3 = vld1q_f32(a_sc.add(12));

                                    t00 = vaddq_f32(
                                        t00,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<0>(as0, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr)),
                                        ),
                                    );
                                    t01 = vaddq_f32(
                                        t01,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<0>(as1, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(4))),
                                        ),
                                    );
                                    t02 = vaddq_f32(
                                        t02,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<0>(as2, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(8))),
                                        ),
                                    );
                                    t03 = vaddq_f32(
                                        t03,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<0>(as3, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(12))),
                                        ),
                                    );

                                    t10 = vaddq_f32(
                                        t10,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<1>(as0, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(16))),
                                        ),
                                    );
                                    t11 = vaddq_f32(
                                        t11,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<1>(as1, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(20))),
                                        ),
                                    );
                                    t12 = vaddq_f32(
                                        t12,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<1>(as2, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(24))),
                                        ),
                                    );
                                    t13 = vaddq_f32(
                                        t13,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<1>(as3, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(28))),
                                        ),
                                    );

                                    t20 = vaddq_f32(
                                        t20,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<2>(as0, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(32))),
                                        ),
                                    );
                                    t21 = vaddq_f32(
                                        t21,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<2>(as1, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(36))),
                                        ),
                                    );
                                    t22 = vaddq_f32(
                                        t22,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<2>(as2, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(40))),
                                        ),
                                    );
                                    t23 = vaddq_f32(
                                        t23,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<2>(as3, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(44))),
                                        ),
                                    );

                                    t30 = vaddq_f32(
                                        t30,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<3>(as0, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(48))),
                                        ),
                                    );
                                    t31 = vaddq_f32(
                                        t31,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<3>(as1, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(52))),
                                        ),
                                    );
                                    t32 = vaddq_f32(
                                        t32,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<3>(as2, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(56))),
                                        ),
                                    );
                                    t33 = vaddq_f32(
                                        t33,
                                        vmulq_f32(
                                            vmulq_laneq_f32::<3>(as3, dw),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(60))),
                                        ),
                                    );

                                    cr = cr.add(sb_c_stride);
                                    ws = ws.add(m_stride);
                                    a_sc = a_sc.add(16);
                                }
                                vst1q_f32(tr, t00);
                                vst1q_f32(tr.add(4), t01);
                                vst1q_f32(tr.add(8), t02);
                                vst1q_f32(tr.add(12), t03);
                                vst1q_f32(tr.add(16), t10);
                                vst1q_f32(tr.add(20), t11);
                                vst1q_f32(tr.add(24), t12);
                                vst1q_f32(tr.add(28), t13);
                                vst1q_f32(tr.add(32), t20);
                                vst1q_f32(tr.add(36), t21);
                                vst1q_f32(tr.add(40), t22);
                                vst1q_f32(tr.add(44), t23);
                                vst1q_f32(tr.add(48), t30);
                                vst1q_f32(tr.add(52), t31);
                                vst1q_f32(tr.add(56), t32);
                                vst1q_f32(tr.add(60), t33);
                                r += 4;
                            }
                            while r < tile_rows {
                                let rg = row0 + r;
                                let tr = tot_base.add(rg * 16);
                                let (mut t0, mut t1, mut t2, mut t3) = if load_zero {
                                    (zero, zero, zero, zero)
                                } else {
                                    (
                                        vld1q_f32(tr),
                                        vld1q_f32(tr.add(4)),
                                        vld1q_f32(tr.add(8)),
                                        vld1q_f32(tr.add(12)),
                                    )
                                };
                                let mut cr = c_group.add(sb0 * sb_c_stride + t_m * 256 + r * 16);
                                let mut ws = ws_ptr.add(sb0 * m_stride + rg);
                                let mut a_sc = a_sc_base.add((ab0 + sb0) * 16);
                                for _ in 0..sb_cnt {
                                    let dw = vdupq_n_f32(*ws);
                                    t0 = vaddq_f32(
                                        t0,
                                        vmulq_f32(
                                            vmulq_f32(dw, vld1q_f32(a_sc)),
                                            vcvtq_f32_s32(vld1q_s32(cr)),
                                        ),
                                    );
                                    t1 = vaddq_f32(
                                        t1,
                                        vmulq_f32(
                                            vmulq_f32(dw, vld1q_f32(a_sc.add(4))),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(4))),
                                        ),
                                    );
                                    t2 = vaddq_f32(
                                        t2,
                                        vmulq_f32(
                                            vmulq_f32(dw, vld1q_f32(a_sc.add(8))),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(8))),
                                        ),
                                    );
                                    t3 = vaddq_f32(
                                        t3,
                                        vmulq_f32(
                                            vmulq_f32(dw, vld1q_f32(a_sc.add(12))),
                                            vcvtq_f32_s32(vld1q_s32(cr.add(12))),
                                        ),
                                    );
                                    cr = cr.add(sb_c_stride);
                                    ws = ws.add(m_stride);
                                    a_sc = a_sc.add(16);
                                }
                                vst1q_f32(tr, t0);
                                vst1q_f32(tr.add(4), t1);
                                vst1q_f32(tr.add(8), t2);
                                vst1q_f32(tr.add(12), t3);
                                r += 1;
                            }
                        }
                        sb0 += sb_cnt;
                    }
                } else {
                    for sb in 0..n_sb {
                        let a_sc = a_sc_base.add((ab0 + sb) * svl_s);
                        let c_sb = c_group.add(sb * sb_c_stride);
                        let ws_sb = ws_ptr.add(sb * m_stride);
                        for t_m in 0..group_tiles {
                            let row0 = (m_start + t_m) * svl_s;
                            let tile_rows = m_rows.saturating_sub(row0).min(svl_s);
                            let c_tile = c_sb.add(t_m * tile_elems);
                            for r in 0..tile_rows {
                                let dw = vdupq_n_f32(*ws_sb.add(row0 + r));
                                let cr = c_tile.add(r * svl_s);
                                let tr = tot_base.add((row0 + r) * svl_s);
                                let mut t = 0usize;
                                while t < svl_s {
                                    let p = vmulq_f32(
                                        vmulq_f32(dw, vld1q_f32(a_sc.add(t))),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(t))),
                                    );
                                    vst1q_f32(tr.add(t), vaddq_f32(vld1q_f32(tr.add(t)), p));
                                    t += 4;
                                }
                            }
                        }
                    }
                }
            }
            GgmlType::Iq4Xs => {
                if svl_s == 16 {
                    let mut sb0 = 0usize;
                    while sb0 < n_sb {
                        let sb_cnt = (n_sb - sb0).min(SB_CHUNK);
                        let load_zero = sb0 == 0 && zero_init;
                        for t_m in 0..group_tiles {
                            let row0 = (m_start + t_m) * 16;
                            let tile_rows = m_rows.saturating_sub(row0).min(16);
                            let mut r = 0usize;
                            while r + 4 <= tile_rows {
                                let rg = row0 + r;
                                let tr = tot_base.add(rg * 16);
                                let (
                                    mut t00,
                                    mut t01,
                                    mut t02,
                                    mut t03,
                                    mut t10,
                                    mut t11,
                                    mut t12,
                                    mut t13,
                                    mut t20,
                                    mut t21,
                                    mut t22,
                                    mut t23,
                                    mut t30,
                                    mut t31,
                                    mut t32,
                                    mut t33,
                                ) = if load_zero {
                                    (
                                        zero, zero, zero, zero, zero, zero, zero, zero, zero, zero,
                                        zero, zero, zero, zero, zero, zero,
                                    )
                                } else {
                                    (
                                        vld1q_f32(tr),
                                        vld1q_f32(tr.add(4)),
                                        vld1q_f32(tr.add(8)),
                                        vld1q_f32(tr.add(12)),
                                        vld1q_f32(tr.add(16)),
                                        vld1q_f32(tr.add(20)),
                                        vld1q_f32(tr.add(24)),
                                        vld1q_f32(tr.add(28)),
                                        vld1q_f32(tr.add(32)),
                                        vld1q_f32(tr.add(36)),
                                        vld1q_f32(tr.add(40)),
                                        vld1q_f32(tr.add(44)),
                                        vld1q_f32(tr.add(48)),
                                        vld1q_f32(tr.add(52)),
                                        vld1q_f32(tr.add(56)),
                                        vld1q_f32(tr.add(60)),
                                    )
                                };
                                let mut cr = c_group.add(sb0 * sb_c_stride + t_m * 256 + r * 16);
                                let mut ws = ws_ptr.add(sb0 * m_stride + rg);
                                let mut a_sc = a_sc_base.add((ab0 + sb0) * 16);
                                for _ in 0..sb_cnt {
                                    let dl = vld1q_f32(ws);
                                    let as0 = vld1q_f32(a_sc);
                                    let as1 = vld1q_f32(a_sc.add(4));
                                    let as2 = vld1q_f32(a_sc.add(8));
                                    let as3 = vld1q_f32(a_sc.add(12));

                                    t00 = vfmaq_f32(
                                        t00,
                                        vmulq_laneq_f32::<0>(as0, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr)),
                                    );
                                    t01 = vfmaq_f32(
                                        t01,
                                        vmulq_laneq_f32::<0>(as1, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(4))),
                                    );
                                    t02 = vfmaq_f32(
                                        t02,
                                        vmulq_laneq_f32::<0>(as2, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(8))),
                                    );
                                    t03 = vfmaq_f32(
                                        t03,
                                        vmulq_laneq_f32::<0>(as3, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(12))),
                                    );

                                    t10 = vfmaq_f32(
                                        t10,
                                        vmulq_laneq_f32::<1>(as0, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(16))),
                                    );
                                    t11 = vfmaq_f32(
                                        t11,
                                        vmulq_laneq_f32::<1>(as1, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(20))),
                                    );
                                    t12 = vfmaq_f32(
                                        t12,
                                        vmulq_laneq_f32::<1>(as2, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(24))),
                                    );
                                    t13 = vfmaq_f32(
                                        t13,
                                        vmulq_laneq_f32::<1>(as3, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(28))),
                                    );

                                    t20 = vfmaq_f32(
                                        t20,
                                        vmulq_laneq_f32::<2>(as0, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(32))),
                                    );
                                    t21 = vfmaq_f32(
                                        t21,
                                        vmulq_laneq_f32::<2>(as1, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(36))),
                                    );
                                    t22 = vfmaq_f32(
                                        t22,
                                        vmulq_laneq_f32::<2>(as2, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(40))),
                                    );
                                    t23 = vfmaq_f32(
                                        t23,
                                        vmulq_laneq_f32::<2>(as3, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(44))),
                                    );

                                    t30 = vfmaq_f32(
                                        t30,
                                        vmulq_laneq_f32::<3>(as0, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(48))),
                                    );
                                    t31 = vfmaq_f32(
                                        t31,
                                        vmulq_laneq_f32::<3>(as1, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(52))),
                                    );
                                    t32 = vfmaq_f32(
                                        t32,
                                        vmulq_laneq_f32::<3>(as2, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(56))),
                                    );
                                    t33 = vfmaq_f32(
                                        t33,
                                        vmulq_laneq_f32::<3>(as3, dl),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(60))),
                                    );

                                    cr = cr.add(sb_c_stride);
                                    ws = ws.add(m_stride);
                                    a_sc = a_sc.add(16);
                                }
                                vst1q_f32(tr, t00);
                                vst1q_f32(tr.add(4), t01);
                                vst1q_f32(tr.add(8), t02);
                                vst1q_f32(tr.add(12), t03);
                                vst1q_f32(tr.add(16), t10);
                                vst1q_f32(tr.add(20), t11);
                                vst1q_f32(tr.add(24), t12);
                                vst1q_f32(tr.add(28), t13);
                                vst1q_f32(tr.add(32), t20);
                                vst1q_f32(tr.add(36), t21);
                                vst1q_f32(tr.add(40), t22);
                                vst1q_f32(tr.add(44), t23);
                                vst1q_f32(tr.add(48), t30);
                                vst1q_f32(tr.add(52), t31);
                                vst1q_f32(tr.add(56), t32);
                                vst1q_f32(tr.add(60), t33);
                                r += 4;
                            }
                            while r < tile_rows {
                                let rg = row0 + r;
                                let tr = tot_base.add(rg * 16);
                                let (mut t0, mut t1, mut t2, mut t3) = if load_zero {
                                    (zero, zero, zero, zero)
                                } else {
                                    (
                                        vld1q_f32(tr),
                                        vld1q_f32(tr.add(4)),
                                        vld1q_f32(tr.add(8)),
                                        vld1q_f32(tr.add(12)),
                                    )
                                };
                                let mut cr = c_group.add(sb0 * sb_c_stride + t_m * 256 + r * 16);
                                let mut ws = ws_ptr.add(sb0 * m_stride + rg);
                                let mut a_sc = a_sc_base.add((ab0 + sb0) * 16);
                                for _ in 0..sb_cnt {
                                    let dl = vdupq_n_f32(*ws);
                                    t0 = vfmaq_f32(
                                        t0,
                                        vmulq_f32(dl, vld1q_f32(a_sc)),
                                        vcvtq_f32_s32(vld1q_s32(cr)),
                                    );
                                    t1 = vfmaq_f32(
                                        t1,
                                        vmulq_f32(dl, vld1q_f32(a_sc.add(4))),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(4))),
                                    );
                                    t2 = vfmaq_f32(
                                        t2,
                                        vmulq_f32(dl, vld1q_f32(a_sc.add(8))),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(8))),
                                    );
                                    t3 = vfmaq_f32(
                                        t3,
                                        vmulq_f32(dl, vld1q_f32(a_sc.add(12))),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(12))),
                                    );
                                    cr = cr.add(sb_c_stride);
                                    ws = ws.add(m_stride);
                                    a_sc = a_sc.add(16);
                                }
                                vst1q_f32(tr, t0);
                                vst1q_f32(tr.add(4), t1);
                                vst1q_f32(tr.add(8), t2);
                                vst1q_f32(tr.add(12), t3);
                                r += 1;
                            }
                        }
                        sb0 += sb_cnt;
                    }
                } else {
                    for sb in 0..n_sb {
                        let a_sc = a_sc_base.add((ab0 + sb) * svl_s);
                        let c_sb = c_group.add(sb * sb_c_stride);
                        let ws_sb = ws_ptr.add(sb * m_stride);
                        for t_m in 0..group_tiles {
                            let row0 = (m_start + t_m) * svl_s;
                            let tile_rows = m_rows.saturating_sub(row0).min(svl_s);
                            let c_tile = c_sb.add(t_m * tile_elems);
                            for r in 0..tile_rows {
                                let dl = vdupq_n_f32(*ws_sb.add(row0 + r));
                                let cr = c_tile.add(r * svl_s);
                                let tr = tot_base.add((row0 + r) * svl_s);
                                let mut t = 0usize;
                                while t < svl_s {
                                    let acc = vfmaq_f32(
                                        vld1q_f32(tr.add(t)),
                                        vmulq_f32(dl, vld1q_f32(a_sc.add(t))),
                                        vcvtq_f32_s32(vld1q_s32(cr.add(t))),
                                    );
                                    vst1q_f32(tr.add(t), acc);
                                    t += 4;
                                }
                            }
                        }
                    }
                }
            }
            GgmlType::Q4K | GgmlType::Q5K => {
                if svl_s == 16 {
                    let mut sb0 = 0usize;
                    while sb0 < n_sb {
                        let sb_cnt = (n_sb - sb0).min(SB_CHUNK);
                        let load_zero = sb0 == 0 && zero_init;
                        for t_m in 0..group_tiles {
                            let row0 = (m_start + t_m) * 16;
                            let tile_rows = m_rows.saturating_sub(row0).min(16);
                            let mut r = 0usize;
                            while r + 4 <= tile_rows {
                                let rg = row0 + r;
                                let tr = tot_base.add(rg * 16);
                                let (
                                    mut t00,
                                    mut t01,
                                    mut t02,
                                    mut t03,
                                    mut t10,
                                    mut t11,
                                    mut t12,
                                    mut t13,
                                    mut t20,
                                    mut t21,
                                    mut t22,
                                    mut t23,
                                    mut t30,
                                    mut t31,
                                    mut t32,
                                    mut t33,
                                ) = if load_zero {
                                    (
                                        zero, zero, zero, zero, zero, zero, zero, zero, zero, zero,
                                        zero, zero, zero, zero, zero, zero,
                                    )
                                } else {
                                    (
                                        vld1q_f32(tr),
                                        vld1q_f32(tr.add(4)),
                                        vld1q_f32(tr.add(8)),
                                        vld1q_f32(tr.add(12)),
                                        vld1q_f32(tr.add(16)),
                                        vld1q_f32(tr.add(20)),
                                        vld1q_f32(tr.add(24)),
                                        vld1q_f32(tr.add(28)),
                                        vld1q_f32(tr.add(32)),
                                        vld1q_f32(tr.add(36)),
                                        vld1q_f32(tr.add(40)),
                                        vld1q_f32(tr.add(44)),
                                        vld1q_f32(tr.add(48)),
                                        vld1q_f32(tr.add(52)),
                                        vld1q_f32(tr.add(56)),
                                        vld1q_f32(tr.add(60)),
                                    )
                                };
                                let mut cr = c_group.add(sb0 * sb_c_stride + t_m * 256 + r * 16);
                                let mut ws = ws_ptr.add(sb0 * m_stride + rg);
                                let mut wm = wm_ptr.add(sb0 * m_stride + rg);
                                let mut a_sc = a_sc_base.add((ab0 + sb0) * 16);
                                let mut a_bs = a_bs_base.add((ab0 + sb0) * 16);
                                for _ in 0..sb_cnt {
                                    let dsc = vld1q_f32(ws);
                                    let dm = vld1q_f32(wm);
                                    let as0 = vld1q_f32(a_sc);
                                    let as1 = vld1q_f32(a_sc.add(4));
                                    let as2 = vld1q_f32(a_sc.add(8));
                                    let as3 = vld1q_f32(a_sc.add(12));
                                    let bs0 = vld1q_f32(a_bs);
                                    let bs1 = vld1q_f32(a_bs.add(4));
                                    let bs2 = vld1q_f32(a_bs.add(8));
                                    let bs3 = vld1q_f32(a_bs.add(12));

                                    t00 = vfmaq_f32(
                                        t00,
                                        as0,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<0>(vcvtq_f32_s32(vld1q_s32(cr)), dsc),
                                            vmulq_laneq_f32::<0>(bs0, dm),
                                        ),
                                    );
                                    t01 = vfmaq_f32(
                                        t01,
                                        as1,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<0>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(4))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<0>(bs1, dm),
                                        ),
                                    );
                                    t02 = vfmaq_f32(
                                        t02,
                                        as2,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<0>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(8))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<0>(bs2, dm),
                                        ),
                                    );
                                    t03 = vfmaq_f32(
                                        t03,
                                        as3,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<0>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(12))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<0>(bs3, dm),
                                        ),
                                    );

                                    t10 = vfmaq_f32(
                                        t10,
                                        as0,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<1>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(16))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<1>(bs0, dm),
                                        ),
                                    );
                                    t11 = vfmaq_f32(
                                        t11,
                                        as1,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<1>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(20))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<1>(bs1, dm),
                                        ),
                                    );
                                    t12 = vfmaq_f32(
                                        t12,
                                        as2,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<1>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(24))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<1>(bs2, dm),
                                        ),
                                    );
                                    t13 = vfmaq_f32(
                                        t13,
                                        as3,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<1>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(28))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<1>(bs3, dm),
                                        ),
                                    );

                                    t20 = vfmaq_f32(
                                        t20,
                                        as0,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<2>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(32))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<2>(bs0, dm),
                                        ),
                                    );
                                    t21 = vfmaq_f32(
                                        t21,
                                        as1,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<2>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(36))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<2>(bs1, dm),
                                        ),
                                    );
                                    t22 = vfmaq_f32(
                                        t22,
                                        as2,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<2>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(40))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<2>(bs2, dm),
                                        ),
                                    );
                                    t23 = vfmaq_f32(
                                        t23,
                                        as3,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<2>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(44))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<2>(bs3, dm),
                                        ),
                                    );

                                    t30 = vfmaq_f32(
                                        t30,
                                        as0,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<3>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(48))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<3>(bs0, dm),
                                        ),
                                    );
                                    t31 = vfmaq_f32(
                                        t31,
                                        as1,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<3>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(52))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<3>(bs1, dm),
                                        ),
                                    );
                                    t32 = vfmaq_f32(
                                        t32,
                                        as2,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<3>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(56))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<3>(bs2, dm),
                                        ),
                                    );
                                    t33 = vfmaq_f32(
                                        t33,
                                        as3,
                                        vsubq_f32(
                                            vmulq_laneq_f32::<3>(
                                                vcvtq_f32_s32(vld1q_s32(cr.add(60))),
                                                dsc,
                                            ),
                                            vmulq_laneq_f32::<3>(bs3, dm),
                                        ),
                                    );

                                    cr = cr.add(sb_c_stride);
                                    ws = ws.add(m_stride);
                                    wm = wm.add(m_stride);
                                    a_sc = a_sc.add(16);
                                    a_bs = a_bs.add(16);
                                }
                                vst1q_f32(tr, t00);
                                vst1q_f32(tr.add(4), t01);
                                vst1q_f32(tr.add(8), t02);
                                vst1q_f32(tr.add(12), t03);
                                vst1q_f32(tr.add(16), t10);
                                vst1q_f32(tr.add(20), t11);
                                vst1q_f32(tr.add(24), t12);
                                vst1q_f32(tr.add(28), t13);
                                vst1q_f32(tr.add(32), t20);
                                vst1q_f32(tr.add(36), t21);
                                vst1q_f32(tr.add(40), t22);
                                vst1q_f32(tr.add(44), t23);
                                vst1q_f32(tr.add(48), t30);
                                vst1q_f32(tr.add(52), t31);
                                vst1q_f32(tr.add(56), t32);
                                vst1q_f32(tr.add(60), t33);
                                r += 4;
                            }
                            while r < tile_rows {
                                let rg = row0 + r;
                                let tr = tot_base.add(rg * 16);
                                let (mut t0, mut t1, mut t2, mut t3) = if load_zero {
                                    (zero, zero, zero, zero)
                                } else {
                                    (
                                        vld1q_f32(tr),
                                        vld1q_f32(tr.add(4)),
                                        vld1q_f32(tr.add(8)),
                                        vld1q_f32(tr.add(12)),
                                    )
                                };
                                let mut cr = c_group.add(sb0 * sb_c_stride + t_m * 256 + r * 16);
                                let mut ws = ws_ptr.add(sb0 * m_stride + rg);
                                let mut wm = wm_ptr.add(sb0 * m_stride + rg);
                                let mut a_sc = a_sc_base.add((ab0 + sb0) * 16);
                                let mut a_bs = a_bs_base.add((ab0 + sb0) * 16);
                                for _ in 0..sb_cnt {
                                    let dsc = vdupq_n_f32(*ws);
                                    let dm = vdupq_n_f32(*wm);
                                    let v0 = vsubq_f32(
                                        vmulq_f32(dsc, vcvtq_f32_s32(vld1q_s32(cr))),
                                        vmulq_f32(dm, vld1q_f32(a_bs)),
                                    );
                                    t0 = vfmaq_f32(t0, vld1q_f32(a_sc), v0);
                                    let v1 = vsubq_f32(
                                        vmulq_f32(dsc, vcvtq_f32_s32(vld1q_s32(cr.add(4)))),
                                        vmulq_f32(dm, vld1q_f32(a_bs.add(4))),
                                    );
                                    t1 = vfmaq_f32(t1, vld1q_f32(a_sc.add(4)), v1);
                                    let v2 = vsubq_f32(
                                        vmulq_f32(dsc, vcvtq_f32_s32(vld1q_s32(cr.add(8)))),
                                        vmulq_f32(dm, vld1q_f32(a_bs.add(8))),
                                    );
                                    t2 = vfmaq_f32(t2, vld1q_f32(a_sc.add(8)), v2);
                                    let v3 = vsubq_f32(
                                        vmulq_f32(dsc, vcvtq_f32_s32(vld1q_s32(cr.add(12)))),
                                        vmulq_f32(dm, vld1q_f32(a_bs.add(12))),
                                    );
                                    t3 = vfmaq_f32(t3, vld1q_f32(a_sc.add(12)), v3);
                                    cr = cr.add(sb_c_stride);
                                    ws = ws.add(m_stride);
                                    wm = wm.add(m_stride);
                                    a_sc = a_sc.add(16);
                                    a_bs = a_bs.add(16);
                                }
                                vst1q_f32(tr, t0);
                                vst1q_f32(tr.add(4), t1);
                                vst1q_f32(tr.add(8), t2);
                                vst1q_f32(tr.add(12), t3);
                                r += 1;
                            }
                        }
                        sb0 += sb_cnt;
                    }
                } else {
                    for sb in 0..n_sb {
                        let a_sc = a_sc_base.add((ab0 + sb) * svl_s);
                        let a_bs = a_bs_base.add((ab0 + sb) * svl_s);
                        let c_sb = c_group.add(sb * sb_c_stride);
                        let ws_sb = ws_ptr.add(sb * m_stride);
                        let wm_sb = wm_ptr.add(sb * m_stride);
                        for t_m in 0..group_tiles {
                            let row0 = (m_start + t_m) * svl_s;
                            let tile_rows = m_rows.saturating_sub(row0).min(svl_s);
                            let c_tile = c_sb.add(t_m * tile_elems);
                            for r in 0..tile_rows {
                                let dsc = vdupq_n_f32(*ws_sb.add(row0 + r));
                                let dm = vdupq_n_f32(*wm_sb.add(row0 + r));
                                let cr = c_tile.add(r * svl_s);
                                let tr = tot_base.add((row0 + r) * svl_s);
                                let mut t = 0usize;
                                while t < svl_s {
                                    let val = vsubq_f32(
                                        vmulq_f32(dsc, vcvtq_f32_s32(vld1q_s32(cr.add(t)))),
                                        vmulq_f32(dm, vld1q_f32(a_bs.add(t))),
                                    );
                                    let acc = vfmaq_f32(
                                        vld1q_f32(tr.add(t)),
                                        vld1q_f32(a_sc.add(t)),
                                        val,
                                    );
                                    vst1q_f32(tr.add(t), acc);
                                    t += 4;
                                }
                            }
                        }
                    }
                }
            }
            GgmlType::Q6K => {
                if svl_s == 16 {
                    // 1 super-block = 8 Q8 groups (16 16-elem sub-blocks), keeping 16
                    // accumulators in NEON registers per 4-row quad across all 8 groups.
                    for b_loc in 0..n_blks {
                        let load_zero = b_loc == 0 && zero_init;
                        let q6d_b = q6d_ptr.add(b_loc * m_stride);
                        let c_blk = c_group.add(b_loc * 16 * sb_c_stride);
                        let sc_blk = q6sc_ptr.add(b_loc * 16 * m_stride);
                        let a_blk = a_sc_base.add((ab0 + b_loc * 8) * 16);
                        for t_m in 0..group_tiles {
                            let row0 = (m_start + t_m) * 16;
                            let tile_rows = m_rows.saturating_sub(row0).min(16);
                            for r in 0..tile_rows {
                                let rg = row0 + r;
                                let tr = tot_base.add(rg * 16);
                                let (mut t0, mut t1, mut t2, mut t3) = if load_zero {
                                    (zero, zero, zero, zero)
                                } else {
                                    (
                                        vld1q_f32(tr),
                                        vld1q_f32(tr.add(4)),
                                        vld1q_f32(tr.add(8)),
                                        vld1q_f32(tr.add(12)),
                                    )
                                };
                                let d = vdupq_n_f32(*q6d_b.add(rg));
                                let mut c0r = c_blk.add(t_m * 256 + r * 16);
                                let mut sc_p = sc_blk.add(rg);
                                let mut a_sc = a_blk;
                                for _g in 0..8 {
                                    let sc0 = vdupq_n_s32(*sc_p);
                                    let sc1 = vdupq_n_s32(*sc_p.add(m_stride));
                                    let c1r = c0r.add(sb_c_stride);

                                    let gs0 = vaddq_s32(
                                        vmulq_s32(sc0, vld1q_s32(c0r)),
                                        vmulq_s32(sc1, vld1q_s32(c1r)),
                                    );
                                    t0 = vfmaq_f32(
                                        t0,
                                        vmulq_f32(d, vld1q_f32(a_sc)),
                                        vcvtq_f32_s32(gs0),
                                    );
                                    let gs1 = vaddq_s32(
                                        vmulq_s32(sc0, vld1q_s32(c0r.add(4))),
                                        vmulq_s32(sc1, vld1q_s32(c1r.add(4))),
                                    );
                                    t1 = vfmaq_f32(
                                        t1,
                                        vmulq_f32(d, vld1q_f32(a_sc.add(4))),
                                        vcvtq_f32_s32(gs1),
                                    );
                                    let gs2 = vaddq_s32(
                                        vmulq_s32(sc0, vld1q_s32(c0r.add(8))),
                                        vmulq_s32(sc1, vld1q_s32(c1r.add(8))),
                                    );
                                    t2 = vfmaq_f32(
                                        t2,
                                        vmulq_f32(d, vld1q_f32(a_sc.add(8))),
                                        vcvtq_f32_s32(gs2),
                                    );
                                    let gs3 = vaddq_s32(
                                        vmulq_s32(sc0, vld1q_s32(c0r.add(12))),
                                        vmulq_s32(sc1, vld1q_s32(c1r.add(12))),
                                    );
                                    t3 = vfmaq_f32(
                                        t3,
                                        vmulq_f32(d, vld1q_f32(a_sc.add(12))),
                                        vcvtq_f32_s32(gs3),
                                    );

                                    c0r = c0r.add(2 * sb_c_stride);
                                    sc_p = sc_p.add(2 * m_stride);
                                    a_sc = a_sc.add(16);
                                }
                                vst1q_f32(tr, t0);
                                vst1q_f32(tr.add(4), t1);
                                vst1q_f32(tr.add(8), t2);
                                vst1q_f32(tr.add(12), t3);
                            }
                        }
                    }
                } else {
                    for b_loc in 0..n_blks {
                        let q6d_b = q6d_ptr.add(b_loc * m_stride);
                        for g in 0..8 {
                            let ab = ab0 + b_loc * 8 + g;
                            let sb_lo = b_loc * 16 + 2 * g;
                            let sb_hi = sb_lo + 1;
                            let a_sc = a_sc_base.add(ab * svl_s);
                            let c_lo_sb = c_group.add(sb_lo * sb_c_stride);
                            let c_hi_sb = c_group.add(sb_hi * sb_c_stride);
                            let sc0_sb = q6sc_ptr.add(sb_lo * m_stride);
                            let sc1_sb = q6sc_ptr.add(sb_hi * m_stride);
                            for t_m in 0..group_tiles {
                                let row0 = (m_start + t_m) * svl_s;
                                let tile_rows = m_rows.saturating_sub(row0).min(svl_s);
                                let c0_tile = c_lo_sb.add(t_m * tile_elems);
                                let c1_tile = c_hi_sb.add(t_m * tile_elems);
                                for r in 0..tile_rows {
                                    let rg = row0 + r;
                                    let d = vdupq_n_f32(*q6d_b.add(rg));
                                    let sc0 = vdupq_n_s32(*sc0_sb.add(rg));
                                    let sc1 = vdupq_n_s32(*sc1_sb.add(rg));
                                    let c0r = c0_tile.add(r * svl_s);
                                    let c1r = c1_tile.add(r * svl_s);
                                    let tr = tot_base.add(rg * svl_s);
                                    let mut t = 0usize;
                                    while t < svl_s {
                                        let gs = vaddq_s32(
                                            vmulq_s32(sc0, vld1q_s32(c0r.add(t))),
                                            vmulq_s32(sc1, vld1q_s32(c1r.add(t))),
                                        );
                                        let acc = vfmaq_f32(
                                            vld1q_f32(tr.add(t)),
                                            vmulq_f32(d, vld1q_f32(a_sc.add(t))),
                                            vcvtq_f32_s32(gs),
                                        );
                                        vst1q_f32(tr.add(t), acc);
                                        t += 4;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ => unreachable!(),
        }

        m_start += group_tiles;
    }
}

/// Portable scalar epilogue for non-`aarch64` test targets (`x86_64`, `wasm32-wasip1`).
#[cfg(all(test, not(target_arch = "aarch64")))]
#[allow(clippy::too_many_arguments)]
fn accum_sme2_strip_scalar(
    qtype: GgmlType,
    m_rows: usize,
    n_m_tiles: usize,
    svl_s: usize,
    ab0: usize,
    n_blks: usize,
    tile: &PackedSme2Tile,
    scratch: &mut Sme2Scratch,
) {
    let b_len = tile.b_len;
    let m_stride = n_m_tiles * svl_s;
    let tile_elems = svl_s * svl_s;
    let n_sb = match qtype {
        GgmlType::Q8_0 | GgmlType::Q4_0 | GgmlType::Iq4Nl => n_blks,
        GgmlType::Iq4Xs | GgmlType::Q4K | GgmlType::Q5K => n_blks * 8,
        GgmlType::Q6K => n_blks * 16,
        _ => unreachable!(),
    };
    let c_len = n_m_tiles * n_sb * tile_elems;
    // SAFETY: `scratch.c_out` is sized to at least `c_len` `i32`s.
    let c_out = unsafe { core::slice::from_raw_parts(scratch.c_out_ptr(), c_len) };

    let mut m_start = 0usize;
    while m_start < n_m_tiles {
        let group_tiles = if n_m_tiles - m_start >= 4 { 4 } else { 1 };
        let c_group = m_start * n_sb * tile_elems;
        match qtype {
            GgmlType::Q8_0 | GgmlType::Q4_0 | GgmlType::Iq4Nl => {
                for sb in 0..n_sb {
                    let a_sc = &tile.scales[(ab0 + sb) * svl_s..(ab0 + sb) * svl_s + b_len];
                    for t_m in 0..group_tiles {
                        let row0 = (m_start + t_m) * svl_s;
                        let tile_rows = m_rows.saturating_sub(row0).min(svl_s);
                        let c_tile = c_group + (sb * group_tiles + t_m) * tile_elems;
                        for r in 0..tile_rows {
                            let rg = row0 + r;
                            let dw = scratch.w_scales[sb * m_stride + rg];
                            let c_row = &c_out[c_tile + r * svl_s..c_tile + r * svl_s + b_len];
                            let tot = &mut scratch.totals[rg * svl_s..rg * svl_s + b_len];
                            for t in 0..b_len {
                                tot[t] += (dw * a_sc[t]) * (c_row[t] as f32);
                            }
                        }
                    }
                }
            }
            GgmlType::Iq4Xs => {
                for sb in 0..n_sb {
                    let a_sc = &tile.scales[(ab0 + sb) * svl_s..(ab0 + sb) * svl_s + b_len];
                    for t_m in 0..group_tiles {
                        let row0 = (m_start + t_m) * svl_s;
                        let tile_rows = m_rows.saturating_sub(row0).min(svl_s);
                        let c_tile = c_group + (sb * group_tiles + t_m) * tile_elems;
                        for r in 0..tile_rows {
                            let rg = row0 + r;
                            let dl = scratch.w_scales[sb * m_stride + rg];
                            let c_row = &c_out[c_tile + r * svl_s..c_tile + r * svl_s + b_len];
                            let tot = &mut scratch.totals[rg * svl_s..rg * svl_s + b_len];
                            for t in 0..b_len {
                                tot[t] = (dl * a_sc[t]).mul_add(c_row[t] as f32, tot[t]);
                            }
                        }
                    }
                }
            }
            GgmlType::Q4K | GgmlType::Q5K => {
                for sb in 0..n_sb {
                    let a_sc = &tile.scales[(ab0 + sb) * svl_s..(ab0 + sb) * svl_s + b_len];
                    let a_bs = &tile.bsums_f32[(ab0 + sb) * svl_s..(ab0 + sb) * svl_s + b_len];
                    for t_m in 0..group_tiles {
                        let row0 = (m_start + t_m) * svl_s;
                        let tile_rows = m_rows.saturating_sub(row0).min(svl_s);
                        let c_tile = c_group + (sb * group_tiles + t_m) * tile_elems;
                        for r in 0..tile_rows {
                            let rg = row0 + r;
                            let d_sc = scratch.w_scales[sb * m_stride + rg];
                            let d_m = scratch.w_mins[sb * m_stride + rg];
                            let c_row = &c_out[c_tile + r * svl_s..c_tile + r * svl_s + b_len];
                            let tot = &mut scratch.totals[rg * svl_s..rg * svl_s + b_len];
                            for t in 0..b_len {
                                let val = d_sc * (c_row[t] as f32) - d_m * a_bs[t];
                                tot[t] = a_sc[t].mul_add(val, tot[t]);
                            }
                        }
                    }
                }
            }
            GgmlType::Q6K => {
                for b_loc in 0..n_blks {
                    for g in 0..8 {
                        let ab = ab0 + b_loc * 8 + g;
                        let sb_lo = b_loc * 16 + 2 * g;
                        let sb_hi = sb_lo + 1;
                        let a_sc = &tile.scales[ab * svl_s..ab * svl_s + b_len];
                        for t_m in 0..group_tiles {
                            let row0 = (m_start + t_m) * svl_s;
                            let tile_rows = m_rows.saturating_sub(row0).min(svl_s);
                            let c0_tile = c_group + (sb_lo * group_tiles + t_m) * tile_elems;
                            let c1_tile = c_group + (sb_hi * group_tiles + t_m) * tile_elems;
                            for r in 0..tile_rows {
                                let rg = row0 + r;
                                let d = scratch.q6k_d[b_loc * m_stride + rg];
                                let sc0 = scratch.q6k_sc[sb_lo * m_stride + rg];
                                let sc1 = scratch.q6k_sc[sb_hi * m_stride + rg];
                                let c0_row =
                                    &c_out[c0_tile + r * svl_s..c0_tile + r * svl_s + b_len];
                                let c1_row =
                                    &c_out[c1_tile + r * svl_s..c1_tile + r * svl_s + b_len];
                                let tot = &mut scratch.totals[rg * svl_s..rg * svl_s + b_len];
                                for t in 0..b_len {
                                    let gs = sc0 * c0_row[t] + sc1 * c1_row[t];
                                    tot[t] = (d * a_sc[t]).mul_add(gs as f32, tot[t]);
                                }
                            }
                        }
                    }
                }
            }
            _ => unreachable!(),
        }
        m_start += group_tiles;
    }
}

/// Execute an entire contiguous row chunk `0..n_rows` against all pre-packed
/// [`PackedSme2Tile`]s using the provided amortized 4-tile grid `smopa_kernel`
/// (either hardware `sme2_smopa_grid_i8_hw` or portable reference `sme2_smopa_grid_i8_ref`).
///
/// Unpacks each `(M-chunk <= 8*SVL_S rows, K-strip <= 2048 cols)` weight strip ONCE via
/// NEON SIMD 4×4 transpose, reuses it across all activation tiles, and executes ONE single
/// `smstart`..`smstop` bracket per `(M-chunk, K-strip, activation-tile)` — up to 4.19M MACs
/// per `smstart`/`smstop` on `SVL=64 B`.
#[cfg(any(target_arch = "aarch64", test))]
#[allow(clippy::too_many_arguments)]
fn dispatch_chunk_sme2_with_kernel(
    qtype: GgmlType,
    w_chunk: &[u8],
    row_bytes: usize,
    n_rows: usize,
    tiles: &[PackedSme2Tile],
    outs_chunk: &mut [&mut [f32]],
    smopa_kernel: unsafe fn(*const i8, *const i8, *mut i32, usize, usize, usize, usize),
) {
    if n_rows == 0 || tiles.is_empty() {
        return;
    }
    let svl_b = tiles[0].svl_b;
    let svl_s = tiles[0].svl_s;
    debug_assert!(matches!(svl_b, 16 | 32 | 64) && svl_s <= SME2_MAX_SVL_S);

    let (blk_bytes, max_blks_per_strip, subs_per_blk, q8_per_blk, k_groups) = match qtype {
        GgmlType::Q8_0 => (
            BYTES_Q8_0,
            SME2_MAX_SUPERBLOCKS_PER_PASS * 8,
            1usize,
            1usize,
            8usize,
        ),
        GgmlType::Q4_0 => (BYTES_Q4_0, SME2_MAX_SUPERBLOCKS_PER_PASS * 8, 1, 1, 8),
        GgmlType::Iq4Nl => (BYTES_IQ4_NL, SME2_MAX_SUPERBLOCKS_PER_PASS * 8, 1, 1, 8),
        GgmlType::Iq4Xs => (BYTES_IQ4_XS, SME2_MAX_SUPERBLOCKS_PER_PASS, 8, 8, 8),
        GgmlType::Q4K => (BYTES_Q4_K, SME2_MAX_SUPERBLOCKS_PER_PASS, 8, 8, 8),
        GgmlType::Q5K => (BYTES_Q5_K, SME2_MAX_SUPERBLOCKS_PER_PASS, 8, 8, 8),
        GgmlType::Q6K => (BYTES_Q6_K, SME2_MAX_SUPERBLOCKS_PER_PASS, 16, 8, 4),
        _ => unreachable!("dispatch_chunk_sme2_with_kernel called only for SME2-supported formats"),
    };
    let n_total_blks = row_bytes / blk_bytes;
    let max_m_rows = SME2_MAX_M_TILES_PER_PASS * svl_s;
    let tile_elems = svl_s * svl_s;

    SME2_SCRATCH.with(|cell| {
        let mut scratch = cell.borrow_mut();

        let mut m_row0 = 0usize;
        while m_row0 < n_rows {
            let m_rows = (n_rows - m_row0).min(max_m_rows);
            let n_m_tiles = m_rows.div_ceil(svl_s);
            let m_stride = n_m_tiles * svl_s;
            let w_m_chunk = &w_chunk[m_row0 * row_bytes..(m_row0 + m_rows) * row_bytes];

            let mut b0 = 0usize;
            while b0 < n_total_blks {
                let n_blks = (n_total_blks - b0).min(max_blks_per_strip);
                let n_sb = n_blks * subs_per_blk;
                let ab0 = b0 * q8_per_blk;

                let w_bytes = n_m_tiles * n_sb * k_groups * svl_b;
                let c_elems = n_m_tiles * n_sb * tile_elems;
                let scale_elems = if qtype == GgmlType::Q6K {
                    0
                } else {
                    n_sb * m_stride
                };
                let min_elems = if matches!(qtype, GgmlType::Q4K | GgmlType::Q5K) {
                    n_sb * m_stride
                } else {
                    0
                };
                let q6k_d_elems = if qtype == GgmlType::Q6K {
                    n_blks * m_stride
                } else {
                    0
                };
                let q6k_sc_elems = if qtype == GgmlType::Q6K {
                    n_sb * m_stride
                } else {
                    0
                };
                let total_elems = m_rows * svl_s;

                scratch.ensure_capacity(
                    w_bytes,
                    c_elems,
                    scale_elems,
                    min_elems,
                    q6k_d_elems,
                    q6k_sc_elems,
                    total_elems,
                );

                // Unpack weights ONCE for this `(m_chunk, k_strip)` and reuse across all `tiles`.
                #[cfg(target_arch = "aarch64")]
                // SAFETY: NEON is mandatory on AArch64 and scratch buffers are sized above.
                unsafe {
                    unpack_sme2_strip_neon(
                        qtype,
                        w_m_chunk,
                        row_bytes,
                        m_rows,
                        n_m_tiles,
                        svl_b,
                        b0,
                        n_blks,
                        &mut scratch,
                    );
                }
                #[cfg(all(test, not(target_arch = "aarch64")))]
                unpack_sme2_strip_scalar(
                    qtype,
                    w_m_chunk,
                    row_bytes,
                    m_rows,
                    n_m_tiles,
                    svl_b,
                    b0,
                    n_blks,
                    &mut scratch,
                );

                let a_byte_off = ab0 * 8 * svl_b;
                let mut tok_start = 0usize;
                for tile in tiles {
                    let b_len = tile.b_len;
                    let tok_end = tok_start + b_len;
                    let outs_tile = &mut outs_chunk[tok_start..tok_end];

                    if b0 == 0 {
                        // On `aarch64` with `svl_s == 16`, `accum_sme2_strip_neon` zero-initializes
                        // accumulators directly in NEON registers on `sb0 == 0` (zero `totals` fill).
                        #[cfg(target_arch = "aarch64")]
                        if svl_s != 16 {
                            scratch.totals[..total_elems].fill(0.0);
                        }
                        #[cfg(not(target_arch = "aarch64"))]
                        {
                            scratch.totals[..total_elems].fill(0.0);
                        }
                    } else {
                        for r in 0..m_rows {
                            let tot_row = &mut scratch.totals[r * svl_s..(r + 1) * svl_s];
                            for (t, out_slice) in outs_tile.iter().enumerate() {
                                tot_row[t] = out_slice[m_row0 + r];
                            }
                            for slot in &mut tot_row[b_len..] {
                                *slot = 0.0;
                            }
                        }
                    }

                    // SAFETY: `w_panels`, `a_panels[a_byte_off..]`, and `c_out` are sized for
                    // `n_m_tiles` M-tiles × `n_sb` sub-blocks × `k_groups` k-steps.
                    unsafe {
                        smopa_kernel(
                            scratch.w_panels_ptr(),
                            tile.a_panels_ptr().add(a_byte_off),
                            scratch.c_out_mut_ptr(),
                            svl_b,
                            k_groups,
                            n_sb,
                            n_m_tiles,
                        );
                    }

                    #[cfg(target_arch = "aarch64")]
                    // SAFETY: NEON is mandatory on AArch64 and scratch/tile buffers are sized.
                    unsafe {
                        accum_sme2_strip_neon(
                            qtype,
                            m_rows,
                            n_m_tiles,
                            svl_s,
                            ab0,
                            n_blks,
                            b0 == 0,
                            tile,
                            &mut scratch,
                        );
                        scatter_totals_to_outs_neon(
                            &scratch.totals,
                            m_rows,
                            svl_s,
                            b_len,
                            m_row0,
                            outs_tile,
                        );
                    }
                    #[cfg(all(test, not(target_arch = "aarch64")))]
                    {
                        accum_sme2_strip_scalar(
                            qtype,
                            m_rows,
                            n_m_tiles,
                            svl_s,
                            ab0,
                            n_blks,
                            tile,
                            &mut scratch,
                        );
                        for (t, out_slice) in outs_tile.iter_mut().enumerate() {
                            let dst = &mut out_slice[m_row0..m_row0 + m_rows];
                            for (r, slot) in dst.iter_mut().enumerate() {
                                *slot = scratch.totals[r * svl_s + t];
                            }
                        }
                    }

                    tok_start = tok_end;
                }

                b0 += n_blks;
            }

            m_row0 += m_rows;
        }
    });
}

/// Summary returned by [`verify_sme2_hardware_parity`] on ARMv9 SME2 hosts
/// (e.g. MediaTek Dimensity 9500 `MT6993`, Snapdragon 8 Elite Gen 5 `SM8850`, Apple M4/M5).
#[derive(Debug, Clone)]
pub struct Sme2HardwareSelftest {
    pub svl_bytes: usize,
    pub formats_verified: usize,
    pub max_abs_diff: f32,
    pub iq4_xs_sme2_us: f64,
    pub iq4_xs_neon_us: f64,
    pub iq4_xs_speedup: f64,
}

/// Run a fast (< 10 ms) hardware parity + micro-GEMM selftest for ARMv9 SME2 `SMOPA`
/// across all 7 quantized formats (`Q8_0`, `Q4_0`, `IQ4_NL`, `IQ4_XS`, `Q4_K`, `Q5_K`, `Q6_K`),
/// verifying `<= 1e-4` max absolute difference against `CpuIsa::Scalar` (covering both the
/// 4-M-tile `za0..za3` loop and the 1-M-tile partial tail loop) and measuring live amortized
/// `SMOPA` vs NEON (`i8mm`/`dotprod`) throughput on an `IQ4_XS` `128 × 2048 × SVL_S` LFM3 tile.
pub fn verify_sme2_hardware_parity() -> Result<Sme2HardwareSelftest> {
    #[cfg(not(target_arch = "aarch64"))]
    {
        bail!("ARMv9 SME2 is only available on aarch64 hosts");
    }
    #[cfg(target_arch = "aarch64")]
    {
        let svl_b = arm64_sme_svl_bytes();
        ensure!(
            host_has_arm64_sme2() && matches!(svl_b, 16 | 32 | 64),
            "ARMv9 SME2 unavailable or unsupported SVL={svl_b}"
        );
        let svl_s = svl_b / 4;
        let parity_cols = 512usize;
        // Exercises 4 full M-tiles in `za0..za3` PLUS a 3-row partial tail M-tile in `za0`.
        let out_rows = 4 * svl_s + 3;
        let batch_len = svl_s;

        // Deterministic PRNG (no external crate)
        let mut seed = 0x5EED_53E2_u64;
        let next_u32 = |s: &mut u64| -> u32 {
            *s = s
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (*s >> 32) as u32
        };
        let next_f32 = |s: &mut u64, lo: f32, hi: f32| -> f32 {
            let u = (next_u32(s) >> 8) as f32 / ((1u32 << 24) as f32);
            lo + (hi - lo) * u
        };

        let mut xs_store = vec![vec![0.0f32; parity_cols]; batch_len];
        let mut acts = Vec::with_capacity(batch_len);
        for x in &mut xs_store {
            for v in x.iter_mut() {
                *v = next_f32(&mut seed, -1.2, 1.2);
            }
            acts.push(Q8_0Activation::from_f32(x)?);
        }
        let xs_refs: Vec<&[f32]> = xs_store.iter().map(Vec::as_slice).collect();

        let formats: [(GgmlType, usize, &[usize]); 7] = [
            (GgmlType::Q8_0, BYTES_Q8_0, &[0]),
            (GgmlType::Q4_0, BYTES_Q4_0, &[0]),
            (GgmlType::Iq4Nl, BYTES_IQ4_NL, &[0]),
            (GgmlType::Iq4Xs, BYTES_IQ4_XS, &[0]),
            (GgmlType::Q4K, BYTES_Q4_K, &[0, 2]),
            (GgmlType::Q5K, BYTES_Q5_K, &[0, 2]),
            (GgmlType::Q6K, BYTES_Q6_K, &[208]),
        ];

        let mut max_abs_diff = 0.0f32;
        for &(qtype, blk_bytes, f16_offs) in &formats {
            let row_bytes = row_byte_size(qtype, parity_cols)?;
            let n_blocks = (out_rows * row_bytes) / blk_bytes;
            let mut weights = vec![0u8; n_blocks * blk_bytes];
            for b in 0..n_blocks {
                let blk = &mut weights[b * blk_bytes..(b + 1) * blk_bytes];
                for byte in blk.iter_mut() {
                    *byte = (next_u32(&mut seed) & 0xff) as u8;
                }
                for &off in f16_offs {
                    let s = next_f32(&mut seed, -0.4, 0.4);
                    let bits = super::quant_kernels::f32_to_f16(s).to_le_bytes();
                    blk[off] = bits[0];
                    blk[off + 1] = bits[1];
                }
            }

            let mut out_sme2 = vec![vec![0.0f32; out_rows]; batch_len];
            let mut out_ref = vec![vec![0.0f32; out_rows]; batch_len];
            {
                let mut outs_s: Vec<&mut [f32]> =
                    out_sme2.iter_mut().map(Vec::as_mut_slice).collect();
                let mut outs_r: Vec<&mut [f32]> =
                    out_ref.iter_mut().map(Vec::as_mut_slice).collect();
                matvec_batch_q8_0_with_acts(
                    qtype,
                    &weights,
                    out_rows,
                    parity_cols,
                    &xs_refs,
                    &acts,
                    &mut outs_s,
                    CpuIsa::Arm64Sme2,
                    1,
                )?;
                matvec_batch_q8_0_with_acts(
                    qtype,
                    &weights,
                    out_rows,
                    parity_cols,
                    &xs_refs,
                    &acts,
                    &mut outs_r,
                    CpuIsa::Scalar,
                    1,
                )?;
            }
            for t in 0..batch_len {
                for r in 0..out_rows {
                    let diff = (out_sme2[t][r] - out_ref[t][r]).abs();
                    if diff > max_abs_diff {
                        max_abs_diff = diff;
                    }
                    ensure!(
                        diff.is_finite() && diff <= 1e-4,
                        "SME2 {} mismatch at (tok={t}, row={r}): got={} ref={} diff={diff}",
                        qtype.name(),
                        out_sme2[t][r],
                        out_ref[t][r]
                    );
                }
            }
        }

        // Realistic LFM3-width 128 × 2048 × SVL_S IQ4_XS micro-GEMM benchmark
        // (8 super-blocks = 64 sub-blocks × 8 M-tiles amortized in 1 smstart..smstop).
        let bench_rows = 128usize;
        let bench_cols = 2048usize;
        let mut xs_bench = vec![vec![0.0f32; bench_cols]; batch_len];
        let mut acts_bench = Vec::with_capacity(batch_len);
        for x in &mut xs_bench {
            for v in x.iter_mut() {
                *v = next_f32(&mut seed, -1.2, 1.2);
            }
            acts_bench.push(Q8_0Activation::from_f32(x)?);
        }
        let xs_bench_refs: Vec<&[f32]> = xs_bench.iter().map(Vec::as_slice).collect();

        let row_bytes = row_byte_size(GgmlType::Iq4Xs, bench_cols)?;
        let n_blocks = (bench_rows * row_bytes) / BYTES_IQ4_XS;
        let mut weights = vec![0u8; n_blocks * BYTES_IQ4_XS];
        for b in 0..n_blocks {
            let blk = &mut weights[b * BYTES_IQ4_XS..(b + 1) * BYTES_IQ4_XS];
            for byte in blk.iter_mut() {
                *byte = (next_u32(&mut seed) & 0xff) as u8;
            }
            let bits = super::quant_kernels::f32_to_f16(0.125).to_le_bytes();
            blk[0] = bits[0];
            blk[1] = bits[1];
        }
        let mut out_sme2_bench = vec![vec![0.0f32; bench_rows]; batch_len];
        let mut out_neon_bench = vec![vec![0.0f32; bench_rows]; batch_len];
        let baseline_isa = if std::arch::is_aarch64_feature_detected!("i8mm") {
            CpuIsa::Arm64NeonI8mm
        } else {
            CpuIsa::Arm64NeonDotProd
        };
        // Warmup BOTH SME2 and NEON, and verify full 128 × 2048 × SVL_S parity.
        {
            let mut outs_s: Vec<&mut [f32]> =
                out_sme2_bench.iter_mut().map(Vec::as_mut_slice).collect();
            let mut outs_n: Vec<&mut [f32]> =
                out_neon_bench.iter_mut().map(Vec::as_mut_slice).collect();
            matvec_batch_q8_0_with_acts(
                GgmlType::Iq4Xs,
                &weights,
                bench_rows,
                bench_cols,
                &xs_bench_refs,
                &acts_bench,
                &mut outs_s,
                CpuIsa::Arm64Sme2,
                1,
            )?;
            matvec_batch_q8_0_with_acts(
                GgmlType::Iq4Xs,
                &weights,
                bench_rows,
                bench_cols,
                &xs_bench_refs,
                &acts_bench,
                &mut outs_n,
                baseline_isa,
                1,
            )?;
        }
        for t in 0..batch_len {
            for r in 0..bench_rows {
                let diff = (out_sme2_bench[t][r] - out_neon_bench[t][r]).abs();
                if diff > max_abs_diff {
                    max_abs_diff = diff;
                }
                ensure!(
                    diff.is_finite() && diff <= 1e-4,
                    "SME2 IQ4_XS 128x2048 mismatch at (tok={t}, row={r}): got={} neon={} diff={diff}",
                    out_sme2_bench[t][r],
                    out_neon_bench[t][r]
                );
            }
        }

        let mut outs_mut: Vec<&mut [f32]> =
            out_sme2_bench.iter_mut().map(Vec::as_mut_slice).collect();
        let t0 = std::time::Instant::now();
        for _ in 0..4 {
            matvec_batch_q8_0_with_acts(
                GgmlType::Iq4Xs,
                &weights,
                bench_rows,
                bench_cols,
                &xs_bench_refs,
                &acts_bench,
                &mut outs_mut,
                CpuIsa::Arm64Sme2,
                1,
            )?;
        }
        let iq4_xs_sme2_us = t0.elapsed().as_secs_f64() * 1e6 / 4.0;
        let t1 = std::time::Instant::now();
        for _ in 0..4 {
            matvec_batch_q8_0_with_acts(
                GgmlType::Iq4Xs,
                &weights,
                bench_rows,
                bench_cols,
                &xs_bench_refs,
                &acts_bench,
                &mut outs_mut,
                baseline_isa,
                1,
            )?;
        }
        let iq4_xs_neon_us = t1.elapsed().as_secs_f64() * 1e6 / 4.0;
        let iq4_xs_speedup = if iq4_xs_sme2_us > 0.0 {
            iq4_xs_neon_us / iq4_xs_sme2_us
        } else {
            1.0
        };

        Ok(Sme2HardwareSelftest {
            svl_bytes: svl_b,
            formats_verified: formats.len(),
            max_abs_diff,
            iq4_xs_sme2_us,
            iq4_xs_neon_us,
            iq4_xs_speedup,
        })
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
    #[cfg(target_arch = "aarch64")] sme2_tiles: Option<&[PackedSme2Tile]>,
    outs_chunk: &mut [&mut [f32]],
    isa: CpuIsa,
) -> Result<()> {
    let batch_len = xs_f32.len();

    #[cfg(target_arch = "aarch64")]
    if isa == CpuIsa::Arm64Sme2 && has_sme2_batch_kernel(qtype) && host_has_arm64_sme2() {
        if let Some(tiles) = sme2_tiles {
            if !tiles.is_empty() {
                dispatch_chunk_sme2_with_kernel(
                    qtype,
                    w_chunk,
                    row_bytes,
                    n_rows,
                    tiles,
                    outs_chunk,
                    sme2_smopa_grid_i8_hw,
                );
                return Ok(());
            }
        }
    }

    #[cfg(target_arch = "aarch64")]
    if has_fused_q8_batch_kernel(qtype) && n_rows >= 4 {
        if matches!(isa, CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2)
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
        if matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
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
        #[cfg(target_arch = "aarch64")]
        sme2_ptr: usize,
        #[cfg(target_arch = "aarch64")]
        sme2_len: usize,
        row_bytes: usize,
        qtype: GgmlType,
        isa: CpuIsa,
        total_rows: usize,
        tile_rows: usize,
    },
}

const BATCH_POOL_FAST_SPIN_ITERS: u32 = 1_024;
const BATCH_POOL_SPIN_BUDGET_MICROS: u64 = 45;
const BATCH_MAIN_WAIT_FAST_SPIN_ITERS: u32 = 2_048;
const BATCH_MAIN_WAIT_SPIN_BUDGET_MICROS: u64 = 60;
const BATCH_CONTENDED_SPIN_ITERS: u32 = 256;
const BATCH_CONTENDED_BACKOFF_DISPATCHES: u32 = 4;

/// Advise the global `BatchMatvecPool` workers to park immediately on their next
/// idle check so prefill workers never busy-spin on Android P-cores while an
/// engine's decode worker pool wakes up (`prefill -> decode` handoff).
pub(crate) fn hint_batch_pool_park() {
    BatchMatvecPool::global()
        .shared
        .contended_countdown
        .store(1, Ordering::Relaxed);
}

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
    #[cfg(target_arch = "aarch64")]
    sme2_tiles: Vec<PackedSme2Tile>,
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
            #[cfg(target_arch = "aarch64")]
            sme2_ptr,
            #[cfg(target_arch = "aarch64")]
            sme2_len,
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
            #[cfg(target_arch = "aarch64")]
            let sme2_opt: Option<&[PackedSme2Tile]> = if sme2_len == 0 {
                None
            } else {
                Some(core::slice::from_raw_parts(
                    sme2_ptr as *const PackedSme2Tile,
                    sme2_len,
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
                        #[cfg(target_arch = "aarch64")]
                        sme2_opt,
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
                        #[cfg(target_arch = "aarch64")]
                        sme2_opt,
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
                #[cfg(target_arch = "aarch64")]
                sme2_tiles: Vec::new(),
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
        let pcore_workers = super::quant_kernels::detect_mobile_pcore_threads(
            super::quant_kernels::current_mobile_thermal_level(),
        )
        .saturating_sub(1);
        for worker_idx in dispatch.workers.len()..target {
            let s = Arc::clone(&self.shared);
            let my_bit = 1u32 << worker_idx;
            let is_ecore_worker = worker_idx >= pcore_workers;
            let spawn_res = thread::Builder::new()
                .name(format!("selfware-kquant-w{worker_idx}"))
                .spawn(move || {
                    if is_ecore_worker {
                        super::quant_kernels::pin_current_thread_to_mobile_ecores();
                    } else {
                        super::quant_kernels::pin_current_thread_to_mobile_pcores();
                    }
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
fn should_pack_sme2_batch(
    qtype: GgmlType,
    out_rows: usize,
    batch_len: usize,
    isa: CpuIsa,
) -> Option<usize> {
    if isa != CpuIsa::Arm64Sme2 || !has_sme2_batch_kernel(qtype) || !host_has_arm64_sme2() {
        return None;
    }
    let svl_b = arm64_sme_svl_bytes();
    if !matches!(svl_b, 16 | 32 | 64) {
        return None;
    }
    let svl_s = svl_b / 4;
    // Amortize `smstart`/`smstop` matrix-unit arbitration (critical on shared-SME2 SoCs
    // like MT6993 and Tensor G6) by routing only tile-filling prefill shapes to SME2;
    // smaller batches/rows cleanly fall back to NEON i8mm/dotprod.
    if out_rows < 2 * svl_s || batch_len < (svl_s / 2).max(4) {
        return None;
    }
    Some(svl_b)
}

#[cfg(target_arch = "aarch64")]
#[inline]
fn should_pack_i8mm_batch(qtype: GgmlType, out_rows: usize, batch_len: usize, isa: CpuIsa) -> bool {
    matches!(isa, CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2)
        && should_pack_sme2_batch(qtype, out_rows, batch_len, isa).is_none()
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
        let local_sme2 =
            if let Some(svl_b) = should_pack_sme2_batch(qtype, out_rows, batch_len, isa) {
                let mut tiles = Vec::new();
                pack_sme2_tiles_into(&mut tiles, qtype, acts_slice, svl_b);
                Some(tiles)
            } else {
                None
            };
        #[cfg(target_arch = "aarch64")]
        let local_packed =
            if local_sme2.is_none() && should_pack_i8mm_batch(qtype, out_rows, batch_len, isa) {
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
            #[cfg(target_arch = "aarch64")]
            local_sme2.as_deref(),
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
            let local_sme2 =
                if let Some(svl_b) = should_pack_sme2_batch(qtype, out_rows, batch_len, isa) {
                    let mut tiles = Vec::new();
                    pack_sme2_tiles_into(&mut tiles, qtype, acts_slice, svl_b);
                    Some(tiles)
                } else {
                    None
                };
            #[cfg(target_arch = "aarch64")]
            let local_packed = if local_sme2.is_none()
                && should_pack_i8mm_batch(qtype, out_rows, batch_len, isa)
            {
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
                #[cfg(target_arch = "aarch64")]
                local_sme2.as_deref(),
                outs,
                isa,
            );
        }
    };

    #[cfg(target_arch = "aarch64")]
    let (sme2_ptr, sme2_len) =
        if let Some(svl_b) = should_pack_sme2_batch(qtype, out_rows, batch_len, isa) {
            pack_sme2_tiles_into(&mut dispatch.sme2_tiles, qtype, acts_slice, svl_b);
            let n_tiles = batch_len.div_ceil(svl_b / 4);
            (dispatch.sme2_tiles.as_ptr() as usize, n_tiles)
        } else {
            (0usize, 0usize)
        };

    #[cfg(target_arch = "aarch64")]
    let (packed_ptr, packed_len) =
        if sme2_len == 0 && should_pack_i8mm_batch(qtype, out_rows, batch_len, isa) {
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
        #[cfg(target_arch = "aarch64")]
        sme2_ptr,
        #[cfg(target_arch = "aarch64")]
        sme2_len,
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
            if host_has_arm64_sme2() {
                isas.push(CpuIsa::Arm64Sme2);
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

    #[test]
    fn sme2_smopa_tiled_batch_bit_exact_across_all_svl_and_formats() {
        let mut rng = Rng(0x53E2_53E2_u64);
        let in_cols = 512usize;
        let formats: [(GgmlType, usize, &[usize]); 7] = [
            (GgmlType::Q8_0, BYTES_Q8_0, &[0]),
            (GgmlType::Q4_0, BYTES_Q4_0, &[0]),
            (GgmlType::Iq4Nl, BYTES_IQ4_NL, &[0]),
            (GgmlType::Iq4Xs, BYTES_IQ4_XS, &[0]),
            (GgmlType::Q4K, BYTES_Q4_K, &[0, 2]),
            (GgmlType::Q5K, BYTES_Q5_K, &[0, 2]),
            (GgmlType::Q6K, BYTES_Q6_K, &[208]),
        ];

        for &svl_b in &[16usize, 32, 64] {
            let svl_s = svl_b / 4;
            // Exercise exact multiples, non-multiple row/batch tails, 4-M-tile `za0..za3`
            // groups + 1-M-tile partial tails (`4 * svl_s + 3`), and multi-M-chunk wrap.
            for &(out_rows, batch_len) in &[
                (svl_s, svl_s),
                (svl_s + 5, svl_s + 3),
                (7, 5),
                (4 * svl_s + 3, svl_s + 2),
                (SME2_MAX_M_TILES_PER_PASS * svl_s + 5, svl_s),
            ] {
                let xs: Vec<Vec<f32>> = (0..batch_len)
                    .map(|_| make_random_activations(&mut rng, in_cols))
                    .collect();
                let acts: Vec<Q8_0Activation> = xs
                    .iter()
                    .map(|x| Q8_0Activation::from_f32(x).unwrap())
                    .collect();
                let xs_refs: Vec<&[f32]> = xs.iter().map(Vec::as_slice).collect();

                for &(qtype, blk_bytes, f16_offs) in &formats {
                    let row_bytes = row_byte_size(qtype, in_cols).unwrap();
                    let n_blocks = (out_rows * row_bytes) / blk_bytes;
                    let weights = make_random_blocks(&mut rng, n_blocks, blk_bytes, f16_offs);

                    let mut ref_outs = vec![vec![0.0f32; out_rows]; batch_len];
                    {
                        let mut ref_slices: Vec<&mut [f32]> =
                            ref_outs.iter_mut().map(Vec::as_mut_slice).collect();
                        matvec_batch_q8_0_with_acts(
                            qtype,
                            &weights,
                            out_rows,
                            in_cols,
                            &xs_refs,
                            &acts,
                            &mut ref_slices,
                            CpuIsa::Scalar,
                            1,
                        )
                        .unwrap();
                    }

                    let mut tiles = Vec::new();
                    pack_sme2_tiles_into(&mut tiles, qtype, &acts, svl_b);
                    let n_tiles = batch_len.div_ceil(svl_s);
                    let mut sme2_outs = vec![vec![0.0f32; out_rows]; batch_len];
                    {
                        let mut out_slices: Vec<&mut [f32]> =
                            sme2_outs.iter_mut().map(Vec::as_mut_slice).collect();
                        dispatch_chunk_sme2_with_kernel(
                            qtype,
                            &weights,
                            row_bytes,
                            out_rows,
                            &tiles[..n_tiles],
                            &mut out_slices,
                            sme2_smopa_grid_i8_ref,
                        );
                    }

                    for t in 0..batch_len {
                        for r in 0..out_rows {
                            assert_eq!(
                                sme2_outs[t][r].to_bits(),
                                ref_outs[t][r].to_bits(),
                                "SME2 ref 0-ULP mismatch svl_b={svl_b} {} ({out_rows}x{batch_len}) tok={t} row={r}: got={} ref={}",
                                qtype.name(),
                                sme2_outs[t][r],
                                ref_outs[t][r]
                            );
                        }
                    }
                }
            }
        }

        // Also exercise multi-K-strip accumulation (`in_cols = 2560 > 2048`) across all 7
        // formats at `SVL=64 B` with both 4-M-tile groups, partial row tail, and multi-tile B.
        {
            let svl_b = 64usize;
            let svl_s = 16usize;
            let wide_cols = 2560usize;
            let out_rows = 4 * svl_s + 5; // 69 rows -> 4-tile group + 5-row partial tail
            let batch_len = svl_s + 3; // 19 tokens -> 2 activation tiles
            let xs: Vec<Vec<f32>> = (0..batch_len)
                .map(|_| make_random_activations(&mut rng, wide_cols))
                .collect();
            let acts: Vec<Q8_0Activation> = xs
                .iter()
                .map(|x| Q8_0Activation::from_f32(x).unwrap())
                .collect();
            let xs_refs: Vec<&[f32]> = xs.iter().map(Vec::as_slice).collect();

            for &(qtype, blk_bytes, f16_offs) in &formats {
                let row_bytes = row_byte_size(qtype, wide_cols).unwrap();
                let n_blocks = (out_rows * row_bytes) / blk_bytes;
                let weights = make_random_blocks(&mut rng, n_blocks, blk_bytes, f16_offs);

                let mut ref_outs = vec![vec![0.0f32; out_rows]; batch_len];
                {
                    let mut ref_slices: Vec<&mut [f32]> =
                        ref_outs.iter_mut().map(Vec::as_mut_slice).collect();
                    matvec_batch_q8_0_with_acts(
                        qtype,
                        &weights,
                        out_rows,
                        wide_cols,
                        &xs_refs,
                        &acts,
                        &mut ref_slices,
                        CpuIsa::Scalar,
                        1,
                    )
                    .unwrap();
                }

                let mut tiles = Vec::new();
                pack_sme2_tiles_into(&mut tiles, qtype, &acts, svl_b);
                let n_tiles = batch_len.div_ceil(svl_s);
                let mut sme2_outs = vec![vec![0.0f32; out_rows]; batch_len];
                {
                    let mut out_slices: Vec<&mut [f32]> =
                        sme2_outs.iter_mut().map(Vec::as_mut_slice).collect();
                    dispatch_chunk_sme2_with_kernel(
                        qtype,
                        &weights,
                        row_bytes,
                        out_rows,
                        &tiles[..n_tiles],
                        &mut out_slices,
                        sme2_smopa_grid_i8_ref,
                    );
                }

                for t in 0..batch_len {
                    for r in 0..out_rows {
                        assert_eq!(
                            sme2_outs[t][r].to_bits(),
                            ref_outs[t][r].to_bits(),
                            "SME2 wide K-strip 0-ULP mismatch {} ({out_rows}x{wide_cols}x{batch_len}) tok={t} row={r}: got={} ref={}",
                            qtype.name(),
                            sme2_outs[t][r],
                            ref_outs[t][r]
                        );
                    }
                }
            }
        }

        // On real ARMv9 SME2 silicon (Dimensity 9500 MT6993, SM8850, Tensor G6, Apple M4/M5),
        // also verify the live hardware `.inst` SMOPA kernel end-to-end!
        if host_has_arm64_sme2() {
            let report = verify_sme2_hardware_parity().expect("live hardware SME2 SMOPA parity");
            assert_eq!(report.formats_verified, 7);
            assert!(report.max_abs_diff <= 1e-4);
        }
    }

    #[test]
    fn matvec_rows_q8_0_argmax_and_indexed_shortlist_match_dense_exact() {
        let isa = super::super::quant_kernels::detect_cpu_isa();
        let cols = 640usize;
        let rows = 37usize;
        let x: Vec<f32> = (0..cols)
            .map(|i| (((i * 37) % 101) as f32 - 50.0) * 0.03)
            .collect();
        let act = Q8_0Activation::quantize(&x).unwrap();

        for qtype in [GgmlType::Q4_0, GgmlType::Q8_0] {
            let row_bytes = row_byte_size(qtype, cols).unwrap();
            let mut weights = vec![0u8; rows * row_bytes];
            for r in 0..rows {
                let row_f32: Vec<f32> = (0..cols)
                    .map(|c| {
                        let sign = if r == 29 { 1.0 } else { -0.25 };
                        sign * ((((r * 13 + c * 7) % 97) as f32 - 48.0) * 0.02)
                    })
                    .collect();
                for b in 0..(cols / 32) {
                    let src: &[f32; 32] = row_f32[b * 32..(b + 1) * 32].try_into().unwrap();
                    let off = r * row_bytes
                        + b * if qtype == GgmlType::Q4_0 {
                            BYTES_Q4_0
                        } else {
                            BYTES_Q8_0
                        };
                    if qtype == GgmlType::Q4_0 {
                        let blk = super::super::quant_kernels::quantize_q4_0_block(src);
                        weights[off..off + BYTES_Q4_0].copy_from_slice(&blk);
                    } else {
                        let blk = super::super::quant_kernels::quantize_q8_0_block(src);
                        weights[off..off + BYTES_Q8_0].copy_from_slice(&blk);
                    }
                }
            }

            let mut dense = vec![0.0f32; rows];
            matvec_rows_q8_0(qtype, &weights, row_bytes, &x, &act, &mut dense, isa).unwrap();
            let mut ref_idx = 0usize;
            let mut ref_val = f32::NEG_INFINITY;
            for (idx, &v) in dense.iter().enumerate() {
                if v > ref_val {
                    ref_val = v;
                    ref_idx = idx;
                }
            }
            let (got_idx, got_val) =
                matvec_rows_q8_0_argmax(qtype, &weights, row_bytes, rows, 100, &x, &act, isa)
                    .unwrap()
                    .expect("finite rows must return Some");
            assert_eq!(got_idx, 100 + ref_idx);
            assert_eq!(got_val.to_bits(), ref_val.to_bits());

            let shortlist = [2u32, 7, 15, 29, 31, 35, 36];
            let mut s_ref_id = shortlist[0];
            let mut s_ref_val = f32::NEG_INFINITY;
            for &id in &shortlist {
                let v = dense[id as usize];
                if v > s_ref_val {
                    s_ref_val = v;
                    s_ref_id = id;
                }
            }
            let (got_sid, got_sval) = matvec_indexed_rows_q8_0_argmax(
                qtype, &weights, row_bytes, rows, &shortlist, &x, &act, isa,
            )
            .unwrap()
            .expect("finite shortlist must return Some");
            assert_eq!(got_sid, s_ref_id);
            assert_eq!(got_sval.to_bits(), s_ref_val.to_bits());
        }
    }

    #[test]
    fn a_p2_2_fused_argmax_returns_none_on_all_nan_and_all_neg_inf_logits() {
        let isa = detect_cpu_isa();
        let cols = 32usize;
        let rows = 19usize; // exercises 8-row NEON, 4-row, and scalar tail
        let mut unit_x = vec![0.0f32; cols];
        unit_x[0] = 1.0;
        let dummy_act = Q8_0Activation::new();
        let shortlist = [0u32, 3, 7, 11, 15, 18];

        // 1. All-NaN, all-NEG_INFINITY, and all-INFINITY logit slices via F32 rows.
        let f32_row_bytes = row_byte_size(GgmlType::F32, cols).unwrap();
        for bad_logit in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY] {
            let mut w_f32 = vec![0u8; rows * f32_row_bytes];
            for r in 0..rows {
                let off = r * f32_row_bytes;
                w_f32[off..off + 4].copy_from_slice(&bad_logit.to_le_bytes());
            }
            assert_eq!(
                matvec_rows_q8_0_argmax(
                    GgmlType::F32,
                    &w_f32,
                    f32_row_bytes,
                    rows,
                    0,
                    &unit_x,
                    &dummy_act,
                    isa,
                )
                .unwrap(),
                None,
                "contiguous fused argmax must return None instead of token 0 for all-{bad_logit} logits"
            );
            assert_eq!(
                matvec_indexed_rows_q8_0_argmax(
                    GgmlType::F32,
                    &w_f32,
                    f32_row_bytes,
                    rows,
                    &shortlist,
                    &unit_x,
                    &dummy_act,
                    isa,
                )
                .unwrap(),
                None,
                "indexed fused argmax must return None instead of token 0 for all-{bad_logit} logits"
            );
        }

        // 2. Partial non-finite rows (row 0 = +inf, row 1 = NaN, row 2 = -inf) must be ignored
        //    when at least one finite row exists (even a negative finite logit).
        let mut mixed_f32 = vec![0u8; rows * f32_row_bytes];
        for r in 0..rows {
            let val = match r {
                0 => f32::INFINITY,
                1 => f32::NAN,
                2 => f32::NEG_INFINITY,
                15 => -3.5,
                _ => f32::NAN,
            };
            let off = r * f32_row_bytes;
            mixed_f32[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
        assert_eq!(
            matvec_rows_q8_0_argmax(
                GgmlType::F32,
                &mixed_f32,
                f32_row_bytes,
                rows,
                0,
                &unit_x,
                &dummy_act,
                isa,
            )
            .unwrap(),
            Some((15, -3.5))
        );
        assert_eq!(
            matvec_indexed_rows_q8_0_argmax(
                GgmlType::F32,
                &mixed_f32,
                f32_row_bytes,
                rows,
                &shortlist,
                &unit_x,
                &dummy_act,
                isa,
            )
            .unwrap(),
            Some((15, -3.5))
        );

        // 3. Q4_0 and Q8_0 quantized rows with non-finite f16 scales (NaN = 0x7E00, -Inf = 0xFC00)
        //    and non-finite activation slices (all-NaN and all-NEG_INFINITY).
        let finite_x = vec![1.0f32; cols];
        let finite_act = Q8_0Activation::quantize(&finite_x).unwrap();
        for (qtype, block_bytes) in [(GgmlType::Q4_0, BYTES_Q4_0), (GgmlType::Q8_0, BYTES_Q8_0)] {
            for f16_bits in [0x7E00u16, 0xFC00u16] {
                let mut w_q = vec![0u8; rows * block_bytes];
                for r in 0..rows {
                    let off = r * block_bytes;
                    w_q[off..off + 2].copy_from_slice(&f16_bits.to_le_bytes());
                    for b in &mut w_q[off + 2..off + block_bytes] {
                        *b = if qtype == GgmlType::Q4_0 { 0xFF } else { 0x05 };
                    }
                }
                assert_eq!(
                    matvec_rows_q8_0_argmax(
                        qtype,
                        &w_q,
                        block_bytes,
                        rows,
                        0,
                        &finite_x,
                        &finite_act,
                        isa,
                    )
                    .unwrap(),
                    None
                );
                assert_eq!(
                    matvec_indexed_rows_q8_0_argmax(
                        qtype,
                        &w_q,
                        block_bytes,
                        rows,
                        &shortlist,
                        &finite_x,
                        &finite_act,
                        isa,
                    )
                    .unwrap(),
                    None
                );
            }

            // Valid finite weights with all-NaN or all-NEG_INFINITY activation vector `x_f32`.
            let mut valid_w = vec![0u8; rows * block_bytes];
            for r in 0..rows {
                let off = r * block_bytes;
                let sc = f32_to_f16(0.25);
                valid_w[off..off + 2].copy_from_slice(&sc.to_le_bytes());
                valid_w[off + 2] = 0x7F;
            }
            for bad_x in [vec![f32::NAN; cols], vec![f32::NEG_INFINITY; cols]] {
                let bad_act = Q8_0Activation::quantize(&bad_x).unwrap();
                assert_eq!(
                    matvec_rows_q8_0_argmax(
                        qtype,
                        &valid_w,
                        block_bytes,
                        rows,
                        0,
                        &bad_x,
                        &bad_act,
                        isa,
                    )
                    .unwrap(),
                    None
                );
                assert_eq!(
                    matvec_indexed_rows_q8_0_argmax(
                        qtype,
                        &valid_w,
                        block_bytes,
                        rows,
                        &shortlist,
                        &bad_x,
                        &bad_act,
                        isa,
                    )
                    .unwrap(),
                    None
                );
            }
        }
    }

    #[test]
    fn repacked_q8_0x4_and_8row_iq4_xs_exact_parity() {
        let isa = detect_cpu_isa();
        let rows = 19usize;
        let cols = 128usize;
        let n_blocks = cols / QK_Q8_0;
        let row_bytes = n_blocks * BYTES_Q8_0;
        let mut raw = vec![0u8; rows * row_bytes];
        for r in 0..rows {
            for b in 0..n_blocks {
                let off = r * row_bytes + b * BYTES_Q8_0;
                let sc = f32_to_f16(0.03 * (((r + b) % 7) as f32 + 1.0));
                raw[off..off + 2].copy_from_slice(&sc.to_le_bytes());
                for j in 0..QK_Q8_0 {
                    raw[off + 2 + j] = (((r * 11 + b * 17 + j * 5) % 240) as i32 - 120) as i8 as u8;
                }
            }
        }
        let x: Vec<f32> = (0..cols).map(|i| ((i as f32) * 0.17).sin()).collect();
        let act = Q8_0Activation::quantize(&x).unwrap();
        let mut ref_out = vec![0.0f32; rows];
        matvec_rows_q8_0(GgmlType::Q8_0, &raw, row_bytes, &x, &act, &mut ref_out, isa).unwrap();

        let repacked = RepackedQ8_0Matrix::from_q8_0(&raw, rows, cols).unwrap();
        assert_eq!(repacked.out_rows(), rows);
        assert!(repacked.byte_len() > 0);
        let mut rep_out = vec![0.0f32; rows];
        repacked.matvec_row_tiles(0, rows.div_ceil(4), &act, &mut rep_out, isa);
        assert_eq!(
            rep_out, ref_out,
            "RepackedQ8_0Matrix must be bit-exact vs Q8_0"
        );

        let iq_rows = 17usize;
        let iq_cols = 512usize;
        let iq_rb = (iq_cols / QK_IQ4_XS) * BYTES_IQ4_XS;
        let mut iq_raw = vec![0u8; iq_rows * iq_rb];
        for (i, b) in iq_raw.iter_mut().enumerate() {
            *b = ((i.wrapping_mul(37).wrapping_add(13)) & 0xFF) as u8;
        }
        for r in 0..iq_rows {
            for sb in 0..(iq_cols / QK_IQ4_XS) {
                let off = r * iq_rb + sb * BYTES_IQ4_XS;
                let d = f32_to_f16(0.025 * ((r % 5) as f32 + 1.0));
                iq_raw[off..off + 2].copy_from_slice(&d.to_le_bytes());
            }
        }
        let x512: Vec<f32> = (0..iq_cols).map(|i| ((i as f32) * 0.09).cos()).collect();
        let act512 = Q8_0Activation::quantize(&x512).unwrap();
        let mut iq_simd = vec![0.0f32; iq_rows];
        let mut iq_scalar = vec![0.0f32; iq_rows];
        matvec_rows_q8_0(
            GgmlType::Iq4Xs,
            &iq_raw,
            iq_rb,
            &x512,
            &act512,
            &mut iq_simd,
            isa,
        )
        .unwrap();
        matvec_rows_q8_0(
            GgmlType::Iq4Xs,
            &iq_raw,
            iq_rb,
            &x512,
            &act512,
            &mut iq_scalar,
            CpuIsa::Scalar,
        )
        .unwrap();
        for r in 0..iq_rows {
            assert!(
                (iq_simd[r] - iq_scalar[r]).abs() <= 1e-3,
                "8-row IQ4_XS mismatch row {r}: simd={} scalar={}",
                iq_simd[r],
                iq_scalar[r]
            );
        }
    }
}
