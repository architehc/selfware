//! Pure-Rust quantized dot-product kernels (`Q4_0`, `Q8_0`, `MXFP4`) with `wasm32` `simd128`
//! `v128` vector acceleration and bit-accurate scalar fallback.
//!
//! Used by Tier 2A/2B CPU-SIMD browser fallback (Windows 7–11 software D3D11 VMs, older Safari,
//! and headless BrowserStack browsers without WebGPU). On `wasm32` targets compiled with
//! `-C target-feature=+simd128`, `MXFP4` uses `i8x16_swizzle` (16-entry E2M1 LUT lookup in a
//! single SIMD instruction, matching ARM NEON `vqtbl1q_s8`), and `Q8_0 × Q8_0` uses
//! `i32x4_dot_i16x8` for native integer multiply-accumulate.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::split_soa::{
    e8m0_to_f32_half, f16_to_f32, f32_to_f16, BYTES_MXFP4, BYTES_Q4_0, BYTES_Q8_0,
    KVALUES_MXFP4_X2, QK_BLOCK_32,
};

/// Errors returned by quantized vector dot-product kernels.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SimdKernelError {
    /// Weight buffer length is not a multiple of the quantization block size.
    #[error("{format} weight buffer length {actual} is not a multiple of {block_bytes}")]
    MisalignedWeights {
        /// Quantization format name.
        format: &'static str,
        /// Actual byte length.
        actual: usize,
        /// Expected block byte stride.
        block_bytes: usize,
    },
    /// Activation length does not match the number of quantized weight elements.
    #[error("{format} activation length {actual} does not match weight elements {expected}")]
    LengthMismatch {
        /// Quantization format name.
        format: &'static str,
        /// Actual activation elements.
        actual: usize,
        /// Expected activation elements.
        expected: usize,
    },
}

/// Active compile-time CPU SIMD instruction set for `selfware-web`.
pub const fn active_simd_isa() -> &'static str {
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        "wasm32-simd128"
    }
    #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
    {
        "scalar-f32"
    }
}

/// Quantize an `f32` activation slice (length multiple of 32) into `Q8_0` (`34 B/block`)
/// for fast integer `Q8_0 × Q8_0` dot products.
pub fn quantize_activations_q8_0(x: &[f32]) -> Result<Vec<u8>, SimdKernelError> {
    if !x.len().is_multiple_of(QK_BLOCK_32) {
        return Err(SimdKernelError::LengthMismatch {
            format: "Q8_0",
            actual: x.len(),
            expected: x.len().div_ceil(QK_BLOCK_32) * QK_BLOCK_32,
        });
    }
    let n_blocks = x.len() / QK_BLOCK_32;
    let mut out = Vec::with_capacity(n_blocks * BYTES_Q8_0);
    for chunk in x.as_chunks::<QK_BLOCK_32>().0 {
        let mut amax = 0.0f32;
        for &v in chunk {
            let a = v.abs();
            if a > amax {
                amax = a;
            }
        }
        let d = amax / 127.0;
        let inv = if amax > 0.0 { 127.0 / amax } else { 0.0 };
        out.extend_from_slice(&f32_to_f16(d).to_le_bytes());
        for &v in chunk {
            let q = (v * inv).round().clamp(-127.0, 127.0) as i8;
            out.push(q as u8);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Scalar Reference Implementations
// ---------------------------------------------------------------------------

/// Scalar reference `Q4_0 × f32` dot product.
pub fn vec_dot_q4_0_f32_scalar(weights: &[u8], x: &[f32]) -> Result<f32, SimdKernelError> {
    validate_lengths("Q4_0", weights.len(), BYTES_Q4_0, x.len())?;
    let mut sum = 0.0f32;
    for (b, block) in weights.as_chunks::<BYTES_Q4_0>().0.iter().enumerate() {
        let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
        let xb = &x[b * QK_BLOCK_32..(b + 1) * QK_BLOCK_32];
        let mut bsum = 0.0f32;
        for j in 0..16 {
            let byte = block[2 + j];
            let lo = (i32::from(byte & 0x0F) - 8) as f32;
            let hi = (i32::from(byte >> 4) - 8) as f32;
            bsum = lo.mul_add(xb[j], hi.mul_add(xb[16 + j], bsum));
        }
        sum = d.mul_add(bsum, sum);
    }
    Ok(sum)
}

/// Scalar reference `Q8_0 × f32` dot product.
pub fn vec_dot_q8_0_f32_scalar(weights: &[u8], x: &[f32]) -> Result<f32, SimdKernelError> {
    validate_lengths("Q8_0", weights.len(), BYTES_Q8_0, x.len())?;
    let mut sum = 0.0f32;
    for (b, block) in weights.as_chunks::<BYTES_Q8_0>().0.iter().enumerate() {
        let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
        let xb = &x[b * QK_BLOCK_32..(b + 1) * QK_BLOCK_32];
        let mut bsum = 0.0f32;
        for i in 0..QK_BLOCK_32 {
            bsum = f32::from(block[2 + i] as i8).mul_add(xb[i], bsum);
        }
        sum = d.mul_add(bsum, sum);
    }
    Ok(sum)
}

/// Scalar reference `Q8_0 × Q8_0` integer dot product.
pub fn vec_dot_q8_0_q8_0_scalar(weights: &[u8], act_q8: &[u8]) -> Result<f32, SimdKernelError> {
    if !weights.len().is_multiple_of(BYTES_Q8_0) {
        return Err(SimdKernelError::MisalignedWeights {
            format: "Q8_0",
            actual: weights.len(),
            block_bytes: BYTES_Q8_0,
        });
    }
    if weights.len() != act_q8.len() {
        return Err(SimdKernelError::LengthMismatch {
            format: "Q8_0",
            actual: act_q8.len(),
            expected: weights.len(),
        });
    }
    let mut sum = 0.0f32;
    for (wb, ab) in weights
        .as_chunks::<BYTES_Q8_0>()
        .0
        .iter()
        .zip(act_q8.as_chunks::<BYTES_Q8_0>().0)
    {
        let dw = f16_to_f32(u16::from_le_bytes([wb[0], wb[1]]));
        let da = f16_to_f32(u16::from_le_bytes([ab[0], ab[1]]));
        let mut isum = 0i32;
        for i in 0..QK_BLOCK_32 {
            isum += i32::from(wb[2 + i] as i8) * i32::from(ab[2 + i] as i8);
        }
        sum = (dw * da).mul_add(isum as f32, sum);
    }
    Ok(sum)
}

/// Scalar reference OCP `MXFP4 × f32` dot product using [`KVALUES_MXFP4_X2`] and [`e8m0_to_f32_half`].
pub fn vec_dot_mxfp4_f32_scalar(weights: &[u8], x: &[f32]) -> Result<f32, SimdKernelError> {
    validate_lengths("MXFP4", weights.len(), BYTES_MXFP4, x.len())?;
    let mut sum = 0.0f32;
    for (b, block) in weights.as_chunks::<BYTES_MXFP4>().0.iter().enumerate() {
        let d_half = e8m0_to_f32_half(block[0]);
        let xb = &x[b * QK_BLOCK_32..(b + 1) * QK_BLOCK_32];
        let mut bsum = 0.0f32;
        for j in 0..16 {
            let q = block[1 + j];
            let lo = f32::from(KVALUES_MXFP4_X2[(q & 0x0F) as usize]);
            let hi = f32::from(KVALUES_MXFP4_X2[(q >> 4) as usize]);
            bsum = lo.mul_add(xb[j], hi.mul_add(xb[16 + j], bsum));
        }
        sum = d_half.mul_add(bsum, sum);
    }
    Ok(sum)
}

// ---------------------------------------------------------------------------
// WASM32 SIMD128 (`v128`) Accelerated Kernels
// ---------------------------------------------------------------------------

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
mod wasm_simd128 {
    use core::arch::wasm32::{
        f32x4_add, f32x4_convert_i32x4, f32x4_extract_lane, f32x4_mul, f32x4_splat,
        i16x8_extend_high_i8x16, i16x8_extend_low_i8x16, i32x4_add, i32x4_dot_i16x8,
        i32x4_extend_high_i16x8, i32x4_extend_low_i16x8, i32x4_extract_lane, i8x16_splat,
        i8x16_sub, i8x16_swizzle, u16x8_shr, u8x16_splat, v128, v128_and, v128_load,
    };

    use super::*;

    #[inline]
    fn hsum_f32x4(v: v128) -> f32 {
        f32x4_extract_lane::<0>(v)
            + f32x4_extract_lane::<1>(v)
            + f32x4_extract_lane::<2>(v)
            + f32x4_extract_lane::<3>(v)
    }

    #[inline]
    unsafe fn dot_i8x16_with_f32x16(q_i8: v128, x_ptr: *const f32) -> f32 {
        let q_lo16 = i16x8_extend_low_i8x16(q_i8);
        let q_hi16 = i16x8_extend_high_i8x16(q_i8);

        let f0 = f32x4_convert_i32x4(i32x4_extend_low_i16x8(q_lo16));
        let f1 = f32x4_convert_i32x4(i32x4_extend_high_i16x8(q_lo16));
        let f2 = f32x4_convert_i32x4(i32x4_extend_low_i16x8(q_hi16));
        let f3 = f32x4_convert_i32x4(i32x4_extend_high_i16x8(q_hi16));

        let x0 = v128_load(x_ptr as *const v128);
        let x1 = v128_load(x_ptr.add(4) as *const v128);
        let x2 = v128_load(x_ptr.add(8) as *const v128);
        let x3 = v128_load(x_ptr.add(12) as *const v128);

        let s01 = f32x4_add(f32x4_mul(f0, x0), f32x4_mul(f1, x1));
        let s23 = f32x4_add(f32x4_mul(f2, x2), f32x4_mul(f3, x3));
        hsum_f32x4(f32x4_add(s01, s23))
    }

    /// `wasm32` `simd128` accelerated `Q4_0 × f32` dot product.
    pub fn vec_dot_q4_0_f32_simd(weights: &[u8], x: &[f32]) -> Result<f32, SimdKernelError> {
        validate_lengths("Q4_0", weights.len(), BYTES_Q4_0, x.len())?;
        let mask_lo = u8x16_splat(0x0F);
        let bias8 = i8x16_splat(8);
        let mut sum = 0.0f32;
        for (b, block) in weights.as_chunks::<BYTES_Q4_0>().0.iter().enumerate() {
            let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
            let x_base = b * QK_BLOCK_32;
            // SAFETY: `block` has 18 bytes (`block[2..18]` is 16 bytes) and `x[x_base..x_base+32]`
            // is in-bounds by `validate_lengths`.
            unsafe {
                let raw = v128_load(block.as_ptr().add(2) as *const v128);
                let lo = i8x16_sub(v128_and(raw, mask_lo), bias8);
                let hi = i8x16_sub(v128_and(u16x8_shr(raw, 4), mask_lo), bias8);
                let xp = x.as_ptr().add(x_base);
                let bsum = dot_i8x16_with_f32x16(lo, xp) + dot_i8x16_with_f32x16(hi, xp.add(16));
                sum += d * bsum;
            }
        }
        Ok(sum)
    }

    /// `wasm32` `simd128` accelerated `Q8_0 × f32` dot product.
    pub fn vec_dot_q8_0_f32_simd(weights: &[u8], x: &[f32]) -> Result<f32, SimdKernelError> {
        validate_lengths("Q8_0", weights.len(), BYTES_Q8_0, x.len())?;
        let mut sum = 0.0f32;
        for (b, block) in weights.as_chunks::<BYTES_Q8_0>().0.iter().enumerate() {
            let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
            let x_base = b * QK_BLOCK_32;
            // SAFETY: `block` has 34 bytes (`block[2..34]` is 32 bytes) and `x[x_base..x_base+32]`
            // is in-bounds by `validate_lengths`.
            unsafe {
                let q0 = v128_load(block.as_ptr().add(2) as *const v128);
                let q1 = v128_load(block.as_ptr().add(18) as *const v128);
                let xp = x.as_ptr().add(x_base);
                let bsum = dot_i8x16_with_f32x16(q0, xp) + dot_i8x16_with_f32x16(q1, xp.add(16));
                sum += d * bsum;
            }
        }
        Ok(sum)
    }

    /// `wasm32` `simd128` accelerated `Q8_0 × Q8_0` integer dot product via `i32x4_dot_i16x8`.
    pub fn vec_dot_q8_0_q8_0_simd(weights: &[u8], act_q8: &[u8]) -> Result<f32, SimdKernelError> {
        if !weights.len().is_multiple_of(BYTES_Q8_0) {
            return Err(SimdKernelError::MisalignedWeights {
                format: "Q8_0",
                actual: weights.len(),
                block_bytes: BYTES_Q8_0,
            });
        }
        if weights.len() != act_q8.len() {
            return Err(SimdKernelError::LengthMismatch {
                format: "Q8_0",
                actual: act_q8.len(),
                expected: weights.len(),
            });
        }
        let mut sum = 0.0f32;
        for (wb, ab) in weights
            .chunks_exact(BYTES_Q8_0)
            .zip(act_q8.chunks_exact(BYTES_Q8_0))
        {
            let dw = f16_to_f32(u16::from_le_bytes([wb[0], wb[1]]));
            let da = f16_to_f32(u16::from_le_bytes([ab[0], ab[1]]));
            // SAFETY: Both slices are exact 34-byte Q8_0 blocks.
            unsafe {
                let w0 = v128_load(wb.as_ptr().add(2) as *const v128);
                let w1 = v128_load(wb.as_ptr().add(18) as *const v128);
                let a0 = v128_load(ab.as_ptr().add(2) as *const v128);
                let a1 = v128_load(ab.as_ptr().add(18) as *const v128);
                let d0 = i32x4_dot_i16x8(i16x8_extend_low_i8x16(w0), i16x8_extend_low_i8x16(a0));
                let d1 = i32x4_dot_i16x8(i16x8_extend_high_i8x16(w0), i16x8_extend_high_i8x16(a0));
                let d2 = i32x4_dot_i16x8(i16x8_extend_low_i8x16(w1), i16x8_extend_low_i8x16(a1));
                let d3 = i32x4_dot_i16x8(i16x8_extend_high_i8x16(w1), i16x8_extend_high_i8x16(a1));
                let acc = i32x4_add(i32x4_add(d0, d1), i32x4_add(d2, d3));
                let isum = i32x4_extract_lane::<0>(acc)
                    + i32x4_extract_lane::<1>(acc)
                    + i32x4_extract_lane::<2>(acc)
                    + i32x4_extract_lane::<3>(acc);
                sum += (dw * da) * (isum as f32);
            }
        }
        Ok(sum)
    }

    /// `wasm32` `simd128` accelerated OCP `MXFP4 × f32` dot product using `i8x16_swizzle` LUT.
    pub fn vec_dot_mxfp4_f32_simd(weights: &[u8], x: &[f32]) -> Result<f32, SimdKernelError> {
        validate_lengths("MXFP4", weights.len(), BYTES_MXFP4, x.len())?;
        let mask_lo = u8x16_splat(0x0F);
        // SAFETY: `KVALUES_MXFP4_X2` is a static 16-byte array matching `v128` width.
        let lut = unsafe { v128_load(KVALUES_MXFP4_X2.as_ptr() as *const v128) };
        let mut sum_v = f32x4_splat(0.0);
        for (b, block) in weights.as_chunks::<BYTES_MXFP4>().0.iter().enumerate() {
            let d_half = e8m0_to_f32_half(block[0]);
            let x_base = b * QK_BLOCK_32;
            // SAFETY: `block` has 17 bytes (`block[1..17]` is 16 bytes) and `x[x_base..x_base+32]`
            // is in-bounds by `validate_lengths`.
            unsafe {
                let raw = v128_load(block.as_ptr().add(1) as *const v128);
                let lo_idx = v128_and(raw, mask_lo);
                let hi_idx = v128_and(u16x8_shr(raw, 4), mask_lo);
                let lo_val = i8x16_swizzle(lut, lo_idx);
                let hi_val = i8x16_swizzle(lut, hi_idx);
                let xp = x.as_ptr().add(x_base);
                let bsum =
                    dot_i8x16_with_f32x16(lo_val, xp) + dot_i8x16_with_f32x16(hi_val, xp.add(16));
                sum_v = f32x4_add(sum_v, f32x4_splat(d_half * bsum));
            }
        }
        Ok(f32x4_extract_lane::<0>(sum_v))
    }
}

// ---------------------------------------------------------------------------
// Auto-Dispatched Public API
// ---------------------------------------------------------------------------

/// Auto-dispatched `Q4_0 × f32` dot product (`wasm32` `simd128` when enabled, else scalar).
pub fn vec_dot_q4_0_f32(weights: &[u8], x: &[f32]) -> Result<f32, SimdKernelError> {
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        wasm_simd128::vec_dot_q4_0_f32_simd(weights, x)
    }
    #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
    {
        vec_dot_q4_0_f32_scalar(weights, x)
    }
}

/// Auto-dispatched `Q8_0 × f32` dot product (`wasm32` `simd128` when enabled, else scalar).
pub fn vec_dot_q8_0_f32(weights: &[u8], x: &[f32]) -> Result<f32, SimdKernelError> {
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        wasm_simd128::vec_dot_q8_0_f32_simd(weights, x)
    }
    #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
    {
        vec_dot_q8_0_f32_scalar(weights, x)
    }
}

/// Auto-dispatched `Q8_0 × Q8_0` integer dot product (`wasm32` `simd128` when enabled, else scalar).
pub fn vec_dot_q8_0_q8_0(weights: &[u8], act_q8: &[u8]) -> Result<f32, SimdKernelError> {
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        wasm_simd128::vec_dot_q8_0_q8_0_simd(weights, act_q8)
    }
    #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
    {
        vec_dot_q8_0_q8_0_scalar(weights, act_q8)
    }
}

/// Auto-dispatched OCP `MXFP4 × f32` dot product (`wasm32` `simd128` `i8x16_swizzle` when enabled).
pub fn vec_dot_mxfp4_f32(weights: &[u8], x: &[f32]) -> Result<f32, SimdKernelError> {
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        wasm_simd128::vec_dot_mxfp4_f32_simd(weights, x)
    }
    #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
    {
        vec_dot_mxfp4_f32_scalar(weights, x)
    }
}

/// Structured output from [`run_mxfp4_simd_selftest`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mxfp4SimdBenchResult {
    /// Active ISA (`"wasm32-simd128"` or `"scalar-f32"`).
    pub isa: String,
    /// Hidden vector length tested.
    pub hidden_dim: usize,
    /// Number of output rows evaluated per pass.
    pub out_rows: usize,
    /// Total multiply-accumulate operations executed.
    pub total_macs: u64,
    /// Maximum absolute error across `Q4_0`, `Q8_0`, and `MXFP4` vs scalar reference.
    pub max_abs_diff_vs_scalar: f32,
    /// True when all 3 formats passed parity (`<= 1e-4`) and produced finite checksums.
    pub parity_passed: bool,
    /// Deterministic finite checksum proving live execution.
    pub checksum: f32,
}

/// Run a deterministic self-test & parity check over `Q4_0`, `Q8_0`, and `MXFP4` rows.
pub fn run_mxfp4_simd_selftest(
    hidden_dim: usize,
    out_rows: usize,
) -> Result<Mxfp4SimdBenchResult, SimdKernelError> {
    let dim = hidden_dim.clamp(32, 4096);
    let dim = dim - (dim % QK_BLOCK_32);
    let rows = out_rows.clamp(1, 512);
    let n_blocks = dim / QK_BLOCK_32;

    let mut x = Vec::with_capacity(dim);
    for i in 0..dim {
        let s = (((i as i32 * 17) % 29) - 14) as f32 * 0.0625;
        x.push(s);
    }
    let x_q8 = quantize_activations_q8_0(&x)?;

    let mut q4_row = Vec::with_capacity(n_blocks * BYTES_Q4_0);
    let mut q8_row = Vec::with_capacity(n_blocks * BYTES_Q8_0);
    let mut mx_row = Vec::with_capacity(n_blocks * BYTES_MXFP4);

    for b in 0..n_blocks {
        let scale_f16 = f32_to_f16(0.0625 * ((b % 5) as f32 + 1.0)).to_le_bytes();
        q4_row.extend_from_slice(&scale_f16);
        for j in 0..16u8 {
            q4_row.push(((b as u8 + j) & 0x0F) | (((15 - j) & 0x0F) << 4));
        }

        q8_row.extend_from_slice(&scale_f16);
        for j in 0..32i32 {
            q8_row.push((((j * 5 + b as i32 * 3) % 120) - 60) as i8 as u8);
        }

        mx_row.push(125 + (b % 4) as u8);
        for j in 0..16u8 {
            mx_row.push(((b as u8 * 3 + j) & 0x0F) | (((b as u8 + 15 - j) & 0x0F) << 4));
        }
    }

    let mut max_diff = 0.0f32;
    let mut checksum = 0.0f32;
    for r in 0..rows {
        let flip = if (r & 1) == 0 { 1.0f32 } else { -1.0f32 };
        let q4_a = vec_dot_q4_0_f32(&q4_row, &x)?;
        let q4_b = vec_dot_q4_0_f32_scalar(&q4_row, &x)?;
        max_diff = max_diff.max((q4_a - q4_b).abs());

        let q8_a = vec_dot_q8_0_f32(&q8_row, &x)?;
        let q8_b = vec_dot_q8_0_f32_scalar(&q8_row, &x)?;
        max_diff = max_diff.max((q8_a - q8_b).abs());

        let q8i_a = vec_dot_q8_0_q8_0(&q8_row, &x_q8)?;
        let q8i_b = vec_dot_q8_0_q8_0_scalar(&q8_row, &x_q8)?;
        max_diff = max_diff.max((q8i_a - q8i_b).abs());

        let mx_a = vec_dot_mxfp4_f32(&mx_row, &x)?;
        let mx_b = vec_dot_mxfp4_f32_scalar(&mx_row, &x)?;
        max_diff = max_diff.max((mx_a - mx_b).abs());

        checksum += flip * (q4_a + q8_a + mx_a) * 0.001;
    }

    let parity_passed = max_diff <= 1e-4 && checksum.is_finite();
    Ok(Mxfp4SimdBenchResult {
        isa: active_simd_isa().to_string(),
        hidden_dim: dim,
        out_rows: rows,
        total_macs: (dim as u64) * (rows as u64) * 4,
        max_abs_diff_vs_scalar: max_diff,
        parity_passed,
        checksum,
    })
}

fn validate_lengths(
    format: &'static str,
    weight_bytes: usize,
    block_bytes: usize,
    act_len: usize,
) -> Result<(), SimdKernelError> {
    if !weight_bytes.is_multiple_of(block_bytes) {
        return Err(SimdKernelError::MisalignedWeights {
            format,
            actual: weight_bytes,
            block_bytes,
        });
    }
    let expected = (weight_bytes / block_bytes) * QK_BLOCK_32;
    if act_len != expected {
        return Err(SimdKernelError::LengthMismatch {
            format,
            actual: act_len,
            expected,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::split_soa::{dequantize_mxfp4_aos, dequantize_q4_0_aos, dequantize_q8_0_aos};

    #[test]
    fn dot_products_match_naive_dequant_reference_for_q4_0_q8_0_and_mxfp4() {
        let dim = 640usize;
        let n_blocks = dim / QK_BLOCK_32;
        let x: Vec<f32> = (0..dim).map(|i| ((i as f32) * 0.13).sin()).collect();

        // Build deterministic Q4_0, Q8_0, MXFP4 rows.
        let mut q4 = Vec::with_capacity(n_blocks * BYTES_Q4_0);
        let mut q8 = Vec::with_capacity(n_blocks * BYTES_Q8_0);
        let mut mx = Vec::with_capacity(n_blocks * BYTES_MXFP4);
        for b in 0..n_blocks {
            let d = f32_to_f16(0.05 * (b as f32 + 1.0)).to_le_bytes();
            q4.extend_from_slice(&d);
            for j in 0..16u8 {
                q4.push(((b as u8 + j) & 0x0F) | (((b as u8 * 7 + j) & 0x0F) << 4));
            }
            q8.extend_from_slice(&d);
            for j in 0..32i32 {
                q8.push((((b as i32 * 13 + j * 7) % 240) - 120) as i8 as u8);
            }
            mx.push(124 + (b % 7) as u8);
            for j in 0..16u8 {
                mx.push(((b as u8 * 5 + j) & 0x0F) | (((15 - j) & 0x0F) << 4));
            }
        }

        let naive_dot = |w: &[f32]| -> f32 { w.iter().zip(x.iter()).map(|(a, b)| a * b).sum() };

        let q4_ref = naive_dot(&dequantize_q4_0_aos(&q4).unwrap());
        let q4_got = vec_dot_q4_0_f32(&q4, &x).unwrap();
        assert!(
            (q4_ref - q4_got).abs() < 1e-3,
            "q4 ref={q4_ref} got={q4_got}"
        );

        let q8_ref = naive_dot(&dequantize_q8_0_aos(&q8).unwrap());
        let q8_got = vec_dot_q8_0_f32(&q8, &x).unwrap();
        assert!(
            (q8_ref - q8_got).abs() < 1e-2,
            "q8 ref={q8_ref} got={q8_got}"
        );

        let x_q8 = quantize_activations_q8_0(&x).unwrap();
        let x_q8_deq = dequantize_q8_0_aos(&x_q8).unwrap();
        let q8_deq_ref: f32 = dequantize_q8_0_aos(&q8)
            .unwrap()
            .iter()
            .zip(x_q8_deq.iter())
            .map(|(a, b)| a * b)
            .sum();
        let q8_int = vec_dot_q8_0_q8_0(&q8, &x_q8).unwrap();
        assert!(
            (q8_deq_ref - q8_int).abs() < 1e-2,
            "q8 int exact parity drift: deq_ref={q8_deq_ref} int={q8_int}"
        );
        let rel_err = (q8_ref - q8_int).abs() / q8_ref.abs().max(1.0);
        assert!(
            rel_err < 0.005,
            "q8 int relative quantization drift too large: ref={q8_ref} int={q8_int} rel={rel_err}"
        );

        let mx_ref = naive_dot(&dequantize_mxfp4_aos(&mx).unwrap());
        let mx_got = vec_dot_mxfp4_f32(&mx, &x).unwrap();
        assert!(
            (mx_ref - mx_got).abs() < 1e-3,
            "mx ref={mx_ref} got={mx_got}"
        );
    }

    #[test]
    fn selftest_bench_reports_parity_passed() {
        let res = run_mxfp4_simd_selftest(640, 32).expect("selftest");
        assert!(res.parity_passed);
        assert!(res.max_abs_diff_vs_scalar <= 1e-5);
        assert_eq!(res.total_macs, 640 * 32 * 4);
    }
}
