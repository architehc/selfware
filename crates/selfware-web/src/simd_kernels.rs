//! Pure-Rust quantized dot-product & KV cache kernels (`Q4_0`, `Q8_0`, `MXFP4`, `GSQ-RCO Q4_0`)
//! with `wasm32` `simd128` `v128` vector acceleration and bit-accurate scalar fallback.
//!
//! Used by Tier 2A/2B CPU-SIMD browser fallback (Windows 7–11 software D3D11 VMs, older Safari,
//! and headless BrowserStack browsers without WebGPU). On `wasm32` targets compiled with
//! `-C target-feature=+simd128`, `MXFP4` uses `i8x16_swizzle` (16-entry E2M1 LUT lookup in a
//! single SIMD instruction, matching ARM NEON `vqtbl1q_s8`), `Q8_0 × Q8_0` uses
//! `i32x4_dot_i16x8` for native integer multiply-accumulate, and `GSQ-RCO Q4_0` accelerates
//! 64-point Sylvester FWHT + `Q4_0` residual inner products with exact FP16 salient outliers.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::split_soa::{
    e8m0_to_f32_half, f16_to_f32, f32_to_f16, KvCachePrecision, BYTES_GSQ_Q4, BYTES_GSQ_Q4_SALIENT,
    BYTES_MXFP4, BYTES_Q4_0, BYTES_Q8_0, KVALUES_MXFP4_X2, QK_BLOCK_32, QK_GSQ_Q4,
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
// GSQ-RCO Q4_0 KV Cache Codec & Dot Product (`42 B / 64 elems`)
// ---------------------------------------------------------------------------

#[repr(C, align(16))]
struct AlignedF32x64([f32; QK_GSQ_Q4]);

/// Deterministic top-2 salient channel finder within a 64-element KV group
/// (tie-breaking to the smallest index in `0..64`, matching desktop
/// `src/engine/kv_cache.rs::find_gsq_top2_salient_64` bit-for-bit).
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

/// Apply the normalized 64-point Sylvester Fast Walsh-Hadamard Transform
/// (`H_64 * x / sqrt(64) = H_64 * x * 0.125`) in-place. Self-inverse and orthogonal.
#[inline]
pub fn fwht64_normalized_inplace(buf: &mut [f32; QK_GSQ_Q4]) {
    let mut h = 1usize;
    while h < QK_GSQ_Q4 {
        let step = h * 2;
        for base in (0..QK_GSQ_Q4).step_by(step) {
            for j in 0..h {
                let u = buf[base + j];
                let v = buf[base + j + h];
                buf[base + j] = u + v;
                buf[base + j + h] = u - v;
            }
        }
        h = step;
    }
    for v in buf.iter_mut() {
        *v *= 0.125;
    }
}

/// Quantize 32 `f32` values into an 18-byte GGML `Q4_0` block (`2 B f16 scale + 16 B nibbles`),
/// matching desktop `src/engine/quant_kernels.rs::quantize_q4_0_block` bit-for-bit.
#[inline]
pub fn quantize_q4_0_block_32(src: &[f32; QK_BLOCK_32]) -> [u8; BYTES_Q4_0] {
    let mut amax = 0.0f32;
    let mut max_signed = 0.0f32;
    for &v in src {
        let av = if v.is_finite() { v.abs() } else { 0.0 };
        if av > amax {
            amax = av;
            max_signed = v;
        }
    }
    let d = max_signed / -8.0;
    let inv_d = if d != 0.0 { 1.0 / d } else { 0.0 };
    let mut block = [0u8; BYTES_Q4_0];
    block[0..2].copy_from_slice(&f32_to_f16(d).to_le_bytes());
    for j in 0..16 {
        let v0 = if src[j].is_finite() { src[j] } else { 0.0 };
        let v1 = if src[j + 16].is_finite() {
            src[j + 16]
        } else {
            0.0
        };
        let x0 = ((v0 * inv_d + 8.5).floor() as i32).clamp(0, 15) as u8;
        let x1 = ((v1 * inv_d + 8.5).floor() as i32).clamp(0, 15) as u8;
        block[2 + j] = x0 | (x1 << 4);
    }
    block
}

#[inline]
fn dequantize_q4_0_block_32(block: &[u8; BYTES_Q4_0], out: &mut [f32; QK_BLOCK_32]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    for j in 0..16 {
        let byte = block[2 + j];
        let lo = (i32::from(byte & 0x0F) - 8) as f32;
        let hi = (i32::from(byte >> 4) - 8) as f32;
        out[j] = lo * d;
        out[16 + j] = hi * d;
    }
}

/// Encode a 64-element `f32` KV channel group into a 42-byte `GSQ-RCO Q4_0` block:
/// - Extracts the top-2 salient outlier channels in exact IEEE-754 `F16` (`6 B` trailer),
/// - Scrubs them from the residual, applies normalized 64-point Sylvester FWHT, and
/// - Packs the 64 rotated residuals into `2 × 18 B` `Q4_0` blocks (`36 B`),
///   matching desktop `src/engine/kv_cache.rs::encode_gsq_q4_0_into` (`rot_block_size = 64`) 1-to-1.
pub fn encode_gsq_rco_q4_0_kv_group(group: &[f32; QK_GSQ_Q4]) -> [u8; BYTES_GSQ_Q4] {
    let mut buf = [0.0f32; QK_GSQ_Q4];
    for (dst, &v) in buf.iter_mut().zip(group.iter()) {
        *dst = if v.is_finite() { v } else { 0.0 };
    }
    let (i0, i1, s0_bits, s1_bits) = find_gsq_top2_salient_64(group);
    buf[usize::from(i0)] -= f16_to_f32(s0_bits);
    buf[usize::from(i1)] -= f16_to_f32(s1_bits);

    fwht64_normalized_inplace(&mut buf);

    let lo: &[f32; QK_BLOCK_32] = buf[0..QK_BLOCK_32].try_into().expect("32 lo elems");
    let hi: &[f32; QK_BLOCK_32] = buf[QK_BLOCK_32..QK_GSQ_Q4].try_into().expect("32 hi elems");
    let blk0 = quantize_q4_0_block_32(lo);
    let blk1 = quantize_q4_0_block_32(hi);

    let mut out = [0u8; BYTES_GSQ_Q4];
    out[0..BYTES_Q4_0].copy_from_slice(&blk0);
    out[BYTES_Q4_0..2 * BYTES_Q4_0].copy_from_slice(&blk1);
    let tr_base = 2 * BYTES_Q4_0;
    let b0 = s0_bits.to_le_bytes();
    let b1 = s1_bits.to_le_bytes();
    out[tr_base] = i0;
    out[tr_base + 1] = i1;
    out[tr_base + 2] = b0[0];
    out[tr_base + 3] = b0[1];
    out[tr_base + 4] = b1[0];
    out[tr_base + 5] = b1[1];
    out
}

/// Decode a 42-byte `GSQ-RCO Q4_0` KV group back into 64 `f32` channel values.
pub fn decode_gsq_rco_q4_0_kv_group(packed: &[u8; BYTES_GSQ_Q4]) -> [f32; QK_GSQ_Q4] {
    let mut out = [0.0f32; QK_GSQ_Q4];
    let blk0: &[u8; BYTES_Q4_0] = packed[0..BYTES_Q4_0].try_into().expect("blk0");
    let blk1: &[u8; BYTES_Q4_0] = packed[BYTES_Q4_0..2 * BYTES_Q4_0].try_into().expect("blk1");
    {
        let (lo, hi) = out.split_at_mut(QK_BLOCK_32);
        dequantize_q4_0_block_32(blk0, lo.try_into().expect("32 lo"));
        dequantize_q4_0_block_32(blk1, hi.try_into().expect("32 hi"));
    }
    fwht64_normalized_inplace(&mut out);

    let tr = &packed[2 * BYTES_Q4_0..BYTES_GSQ_Q4];
    let idx0 = usize::from(tr[0] & 63);
    let idx1 = usize::from(tr[1] & 63);
    let s0 = f16_to_f32(u16::from_le_bytes([tr[2], tr[3]]));
    let s1 = f16_to_f32(u16::from_le_bytes([tr[4], tr[5]]));
    out[idx0] += s0;
    out[idx1] += s1;
    out
}

/// Encode an `f32` KV head vector slice (length multiple of 64, e.g. `256` for FunctionGemma-270M)
/// into contiguous 42-byte `GSQ-RCO Q4_0` groups.
pub fn encode_gsq_rco_q4_0_kv_slice(src: &[f32]) -> Result<Vec<u8>, SimdKernelError> {
    if !src.len().is_multiple_of(QK_GSQ_Q4) {
        return Err(SimdKernelError::LengthMismatch {
            format: "GSQ_RCO_Q4_0",
            actual: src.len(),
            expected: src.len().div_ceil(QK_GSQ_Q4) * QK_GSQ_Q4,
        });
    }
    let n_groups = src.len() / QK_GSQ_Q4;
    let mut out = Vec::with_capacity(n_groups * BYTES_GSQ_Q4);
    for grp in src.as_chunks::<QK_GSQ_Q4>().0 {
        out.extend_from_slice(&encode_gsq_rco_q4_0_kv_group(grp));
    }
    Ok(out)
}

/// Decode contiguous 42-byte `GSQ-RCO Q4_0` groups back into an `f32` KV head vector.
pub fn decode_gsq_rco_q4_0_kv_slice(packed: &[u8]) -> Result<Vec<f32>, SimdKernelError> {
    if !packed.len().is_multiple_of(BYTES_GSQ_Q4) {
        return Err(SimdKernelError::MisalignedWeights {
            format: "GSQ_RCO_Q4_0",
            actual: packed.len(),
            block_bytes: BYTES_GSQ_Q4,
        });
    }
    let n_groups = packed.len() / BYTES_GSQ_Q4;
    let mut out = Vec::with_capacity(n_groups * QK_GSQ_Q4);
    for grp in packed.as_chunks::<BYTES_GSQ_Q4>().0 {
        out.extend_from_slice(&decode_gsq_rco_q4_0_kv_group(grp));
    }
    Ok(out)
}

/// Scalar reference `GSQ-RCO Q4_0 × f32` inner product evaluated directly in orthogonal
/// Hadamard space (`<H r_q4, H q> + s0 * q[i0] + s1 * q[i1]`) without full KV dequantization.
pub fn vec_dot_gsq_rco_q4_0_f32_scalar(
    packed_kv: &[u8],
    q: &[f32],
) -> Result<f32, SimdKernelError> {
    validate_group_lengths(
        "GSQ_RCO_Q4_0",
        packed_kv.len(),
        BYTES_GSQ_Q4,
        QK_GSQ_Q4,
        q.len(),
    )?;
    let bulk_bytes = 2 * BYTES_Q4_0;
    let mut sum = 0.0f32;
    for (g, grp) in packed_kv.as_chunks::<BYTES_GSQ_Q4>().0.iter().enumerate() {
        let qg = &q[g * QK_GSQ_Q4..(g + 1) * QK_GSQ_Q4];
        let mut q_rot = AlignedF32x64([0.0f32; QK_GSQ_Q4]);
        q_rot.0.copy_from_slice(qg);
        fwht64_normalized_inplace(&mut q_rot.0);

        let residual_dot = vec_dot_q4_0_f32_scalar(&grp[..bulk_bytes], &q_rot.0)?;
        let tr = &grp[bulk_bytes..bulk_bytes + BYTES_GSQ_Q4_SALIENT];
        let idx0 = usize::from(tr[0] & 63);
        let idx1 = usize::from(tr[1] & 63);
        let s0 = f16_to_f32(u16::from_le_bytes([tr[2], tr[3]]));
        let s1 = f16_to_f32(u16::from_le_bytes([tr[4], tr[5]]));
        let salient_dot = s0.mul_add(qg[idx0], s1 * qg[idx1]);
        sum += residual_dot + salient_dot;
    }
    Ok(sum)
}

// ---------------------------------------------------------------------------
// WASM32 SIMD128 (`v128`) Accelerated Kernels
// ---------------------------------------------------------------------------

#[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
mod wasm_simd128 {
    use core::arch::wasm32::{
        f32x4_add, f32x4_convert_i32x4, f32x4_extract_lane, f32x4_mul, f32x4_splat, f32x4_sub,
        i16x8_extend_high_i8x16, i16x8_extend_low_i8x16, i32x4_add, i32x4_dot_i16x8,
        i32x4_extend_high_i16x8, i32x4_extend_low_i16x8, i32x4_extract_lane, i32x4_shuffle,
        i8x16_splat, i8x16_sub, i8x16_swizzle, u16x8_shr, u8x16_splat, v128, v128_and, v128_load,
        v128_store,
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

    #[inline]
    unsafe fn fwht64_normalized_simd(src_ptr: *const f32, dst_ptr: *mut f32) {
        let mut v = [f32x4_splat(0.0); 16];
        for (k, slot) in v.iter_mut().enumerate() {
            let vk = v128_load(src_ptr.add(k * 4) as *const v128);
            // Stage h = 1: (0,1) and (2,3) butterflies.
            let even1 = i32x4_shuffle::<0, 0, 2, 2>(vk, vk);
            let odd1 = i32x4_shuffle::<1, 1, 3, 3>(vk, vk);
            let add1 = f32x4_add(even1, odd1);
            let sub1 = f32x4_sub(even1, odd1);
            let s1 = i32x4_shuffle::<0, 5, 2, 7>(add1, sub1);

            // Stage h = 2: (0,2) and (1,3) butterflies.
            let lo2 = i32x4_shuffle::<0, 1, 0, 1>(s1, s1);
            let hi2 = i32x4_shuffle::<2, 3, 2, 3>(s1, s1);
            let add2 = f32x4_add(lo2, hi2);
            let sub2 = f32x4_sub(lo2, hi2);
            *slot = i32x4_shuffle::<0, 1, 6, 7>(add2, sub2);
        }

        // Stage h = 4 (stride 1 v128).
        for b in (0..16).step_by(2) {
            let a = v[b];
            let c = v[b + 1];
            v[b] = f32x4_add(a, c);
            v[b + 1] = f32x4_sub(a, c);
        }
        // Stage h = 8 (stride 2 v128).
        for base in (0..16).step_by(4) {
            for j in 0..2 {
                let a = v[base + j];
                let c = v[base + j + 2];
                v[base + j] = f32x4_add(a, c);
                v[base + j + 2] = f32x4_sub(a, c);
            }
        }
        // Stage h = 16 (stride 4 v128).
        for base in (0..16).step_by(8) {
            for j in 0..4 {
                let a = v[base + j];
                let c = v[base + j + 4];
                v[base + j] = f32x4_add(a, c);
                v[base + j + 4] = f32x4_sub(a, c);
            }
        }
        // Stage h = 32 (stride 8 v128) + 1/sqrt(64) = 0.125 normalization.
        let scale_v = f32x4_splat(0.125);
        for j in 0..8 {
            let a = v[j];
            let c = v[j + 8];
            let hi = f32x4_mul(f32x4_add(a, c), scale_v);
            let lo = f32x4_mul(f32x4_sub(a, c), scale_v);
            v128_store(dst_ptr.add(j * 4) as *mut v128, hi);
            v128_store(dst_ptr.add((j + 8) * 4) as *mut v128, lo);
        }
    }

    /// `wasm32` `simd128` accelerated `GSQ-RCO Q4_0 × f32` inner product.
    pub fn vec_dot_gsq_rco_q4_0_f32_simd(
        packed_kv: &[u8],
        q: &[f32],
    ) -> Result<f32, SimdKernelError> {
        validate_group_lengths(
            "GSQ_RCO_Q4_0",
            packed_kv.len(),
            BYTES_GSQ_Q4,
            QK_GSQ_Q4,
            q.len(),
        )?;
        let mask_lo = u8x16_splat(0x0F);
        let bias8 = i8x16_splat(8);
        let mut q_rot = AlignedF32x64([0.0f32; QK_GSQ_Q4]);
        let mut sum = 0.0f32;

        for (g, grp) in packed_kv.as_chunks::<BYTES_GSQ_Q4>().0.iter().enumerate() {
            let qg = &q[g * QK_GSQ_Q4..(g + 1) * QK_GSQ_Q4];
            let d0 = f16_to_f32(u16::from_le_bytes([grp[0], grp[1]]));
            let d1 = f16_to_f32(u16::from_le_bytes([grp[BYTES_Q4_0], grp[BYTES_Q4_0 + 1]]));
            // SAFETY: `qg` has 64 `f32` elements, `q_rot.0` is 16-byte-aligned 64 `f32`s,
            // and `grp` has 42 bytes (`grp[2..18]` and `grp[20..36]` are 16-byte nibble slices).
            let residual_dot = unsafe {
                fwht64_normalized_simd(qg.as_ptr(), q_rot.0.as_mut_ptr());
                let raw0 = v128_load(grp.as_ptr().add(2) as *const v128);
                let lo0 = i8x16_sub(v128_and(raw0, mask_lo), bias8);
                let hi0 = i8x16_sub(v128_and(u16x8_shr(raw0, 4), mask_lo), bias8);
                let qp0 = q_rot.0.as_ptr();
                let bsum0 =
                    dot_i8x16_with_f32x16(lo0, qp0) + dot_i8x16_with_f32x16(hi0, qp0.add(16));

                let raw1 = v128_load(grp.as_ptr().add(BYTES_Q4_0 + 2) as *const v128);
                let lo1 = i8x16_sub(v128_and(raw1, mask_lo), bias8);
                let hi1 = i8x16_sub(v128_and(u16x8_shr(raw1, 4), mask_lo), bias8);
                let qp1 = qp0.add(QK_BLOCK_32);
                let bsum1 =
                    dot_i8x16_with_f32x16(lo1, qp1) + dot_i8x16_with_f32x16(hi1, qp1.add(16));

                d0 * bsum0 + d1 * bsum1
            };

            let tr = &grp[2 * BYTES_Q4_0..BYTES_GSQ_Q4];
            let idx0 = usize::from(tr[0] & 63);
            let idx1 = usize::from(tr[1] & 63);
            let s0 = f16_to_f32(u16::from_le_bytes([tr[2], tr[3]]));
            let s1 = f16_to_f32(u16::from_le_bytes([tr[4], tr[5]]));
            sum += residual_dot + s0 * qg[idx0] + s1 * qg[idx1];
        }
        Ok(sum)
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

/// Auto-dispatched `GSQ-RCO Q4_0 × f32` KV inner product (`wasm32` `simd128` `v128` when enabled,
/// else bit-accurate scalar fallback).
pub fn vec_dot_gsq_rco_q4_0_f32(packed_kv: &[u8], q: &[f32]) -> Result<f32, SimdKernelError> {
    #[cfg(all(target_arch = "wasm32", target_feature = "simd128"))]
    {
        wasm_simd128::vec_dot_gsq_rco_q4_0_f32_simd(packed_kv, q)
    }
    #[cfg(not(all(target_arch = "wasm32", target_feature = "simd128")))]
    {
        vec_dot_gsq_rco_q4_0_f32_scalar(packed_kv, q)
    }
}

/// Measured cosine/SNR & byte-budget report for `GSQ-RCO Q4_0` KV cache on FunctionGemma-270M.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GsqRcoKvParityReport {
    /// Active ISA (`"wasm32-simd128"` or `"scalar-f32"`).
    pub isa: String,
    /// Head vector dimension tested (`256` for FunctionGemma-270M).
    pub head_dim: usize,
    /// Sequence length evaluated in the MQA 4:1 attention pass.
    pub seq_len: usize,
    /// Global attention context window evaluated for byte budgeting.
    pub context_len: u32,
    /// Encoded bytes per 64-element group (`42`).
    pub bytes_per_64_elems: usize,
    /// Measured `GSQ-RCO Q4_0` KV decode cosine similarity vs `F32` on outlier-heavy heads.
    pub gsq_rco_cos_sim: f32,
    /// Measured `GSQ-RCO Q4_0` signal-to-noise ratio in dB vs `F32`.
    pub gsq_rco_snr_db: f32,
    /// Un-salient raw `Q4_0` cosine similarity on the exact same outlier-heavy KV heads.
    pub raw_q4_0_cos_sim: f32,
    /// Un-salient FWHT-rotated `Q4_0` cosine similarity on the exact same outlier-heavy KV heads.
    pub rotated_q4_0_cos_sim: f32,
    /// Measured MQA 4:1 Flash-Attention output cosine similarity (`GSQ-RCO Q4_0` vs `F32`).
    pub mqa_flash_attn_cos_sim: f32,
    /// Raw un-salient `Q4_0` MQA 4:1 Flash-Attention output cosine similarity vs `F32`.
    pub raw_q4_0_mqa_flash_attn_cos_sim: f32,
    /// True when `GSQ-RCO Q4_0` strictly outperforms un-salient `Q4_0` on outlier-heavy KV heads.
    pub gsq_beats_raw_q4_0: bool,
    /// Maximum absolute drift between Hadamard-domain `vec_dot_gsq_rco_q4_0_f32` and decoded `dot`.
    pub max_dot_diff_vs_decoded: f32,
    /// Maximum absolute drift between active SIMD dispatch and scalar reference.
    pub max_simd_vs_scalar_diff: f32,
    /// Exact FunctionGemma-270M `GSQ-RCO Q4_0` KV buffer bytes at `context_len`.
    pub gsq_kv_buffer_bytes: u64,
    /// Exact FunctionGemma-270M `F16` KV buffer bytes at `context_len`.
    pub f16_kv_buffer_bytes: u64,
    /// Compression ratio relative to `F16` (`~3.05x`).
    pub compression_vs_f16: f64,
    /// Compression ratio relative to `F32` (`~6.10x`).
    pub compression_vs_f32: f64,
    /// True when all fidelity (`cos_sim > 0.99`), outlier superiority, and parity checks pass.
    pub parity_passed: bool,
}

fn cosine_sim_f32(a: &[f32], b: &[f32]) -> f32 {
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
    if na == 0.0 || nb == 0.0 {
        1.0
    } else {
        (dot / (na.sqrt() * nb.sqrt())) as f32
    }
}

fn snr_db_f32(reference: &[f32], approx: &[f32]) -> f32 {
    let mut sig = 0.0f64;
    let mut err = 0.0f64;
    for (&r, &a) in reference.iter().zip(approx.iter()) {
        let rf = f64::from(r);
        let df = rf - f64::from(a);
        sig += rf * rf;
        err += df * df;
    }
    if err <= 1e-18 {
        99.0
    } else {
        (10.0 * (sig.max(1e-18) / err).log10()) as f32
    }
}

fn quantize_dequantize_raw_q4_0_slice(src: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0f32; src.len()];
    for (b, chunk) in src.as_chunks::<QK_BLOCK_32>().0.iter().enumerate() {
        let blk = quantize_q4_0_block_32(chunk);
        let dst: &mut [f32; QK_BLOCK_32] = (&mut out[b * QK_BLOCK_32..(b + 1) * QK_BLOCK_32])
            .try_into()
            .expect("32 slice");
        dequantize_q4_0_block_32(&blk, dst);
    }
    out
}

fn quantize_dequantize_rotated_q4_0_slice(src: &[f32]) -> Vec<f32> {
    let mut out = src.to_vec();
    for grp in out.as_chunks_mut::<QK_GSQ_Q4>().0 {
        fwht64_normalized_inplace(grp);
        let lo: &[f32; QK_BLOCK_32] = grp[0..QK_BLOCK_32].try_into().expect("32 lo");
        let hi: &[f32; QK_BLOCK_32] = grp[QK_BLOCK_32..QK_GSQ_Q4].try_into().expect("32 hi");
        let b0 = quantize_q4_0_block_32(lo);
        let b1 = quantize_q4_0_block_32(hi);
        let (d_lo, d_hi) = grp.split_at_mut(QK_BLOCK_32);
        dequantize_q4_0_block_32(&b0, d_lo.try_into().expect("32 lo"));
        dequantize_q4_0_block_32(&b1, d_hi.try_into().expect("32 hi"));
        fwht64_normalized_inplace(grp);
    }
    out
}

/// Run a deterministic FunctionGemma-270M (`head_dim = 256`, MQA `4:1`) `GSQ-RCO Q4_0` KV
/// fidelity, SIMD/scalar dot-product parity, and byte-budget self-test.
pub fn run_gsq_rco_kv_parity_selftest(
    context_len: u32,
) -> Result<GsqRcoKvParityReport, SimdKernelError> {
    let ctx = context_len.clamp(512, 32_768);
    let ctx = ctx - (ctx % 256);
    let head_dim = 256usize;
    let n_q_heads = 4usize;
    let seq_len = 24usize;
    let scale = 1.0f32 / (head_dim as f32).sqrt();

    let mut all_k_f32 = Vec::with_capacity(seq_len * head_dim);
    let mut all_k_gsq_dec = Vec::with_capacity(seq_len * head_dim);
    let mut all_k_raw_q4 = Vec::with_capacity(seq_len * head_dim);
    let mut all_k_rot_q4 = Vec::with_capacity(seq_len * head_dim);

    let mut k_gsq_packed = Vec::with_capacity(seq_len);
    let mut v_f32_seq = Vec::with_capacity(seq_len);
    let mut v_gsq_dec_seq = Vec::with_capacity(seq_len);
    let mut v_raw_q4_seq = Vec::with_capacity(seq_len);

    for t in 0..seq_len {
        let mut k = vec![0.0f32; head_dim];
        let mut v = vec![0.0f32; head_dim];
        for i in 0..head_dim {
            k[i] = (((t * 29 + i * 13) as f32) * 0.17).sin() * 0.65;
            v[i] = (((t * 19 + i * 7) as f32) * 0.23).cos() * 0.55;
        }
        // Inject realistic Gemma 3 / LFM3 post-RoPE & attention-sink salient channel outliers.
        for g in 0..4 {
            let base = g * QK_GSQ_Q4;
            k[base + ((t + g * 5) % 9)] = if (t + g) % 2 == 0 { 35.0 } else { -32.5 };
            k[base + 29 + ((t * 3 + g) % 11)] = -26.75;
            v[base + 4] = 24.0;
            v[base + 41] = -20.5;
        }

        let k_packed = encode_gsq_rco_q4_0_kv_slice(&k)?;
        let k_dec = decode_gsq_rco_q4_0_kv_slice(&k_packed)?;
        let k_raw = quantize_dequantize_raw_q4_0_slice(&k);
        let k_rot = quantize_dequantize_rotated_q4_0_slice(&k);

        let v_packed = encode_gsq_rco_q4_0_kv_slice(&v)?;
        let v_dec = decode_gsq_rco_q4_0_kv_slice(&v_packed)?;
        let v_raw = quantize_dequantize_raw_q4_0_slice(&v);

        all_k_f32.extend_from_slice(&k);
        all_k_gsq_dec.extend_from_slice(&k_dec);
        all_k_raw_q4.extend_from_slice(&k_raw);
        all_k_rot_q4.extend_from_slice(&k_rot);

        k_gsq_packed.push(k_packed);
        v_f32_seq.push(v);
        v_gsq_dec_seq.push(v_dec);
        v_raw_q4_seq.push(v_raw);
    }

    let gsq_rco_cos_sim = cosine_sim_f32(&all_k_f32, &all_k_gsq_dec);
    let gsq_rco_snr_db = snr_db_f32(&all_k_f32, &all_k_gsq_dec);
    let raw_q4_0_cos_sim = cosine_sim_f32(&all_k_f32, &all_k_raw_q4);
    let rotated_q4_0_cos_sim = cosine_sim_f32(&all_k_f32, &all_k_rot_q4);

    // Evaluate MQA 4:1 online-softmax Flash-Attention across F32, GSQ-RCO Q4_0, and raw Q4_0.
    let mut out_f32 = vec![0.0f32; n_q_heads * head_dim];
    let mut out_gsq = vec![0.0f32; n_q_heads * head_dim];
    let mut out_raw = vec![0.0f32; n_q_heads * head_dim];
    let mut max_dot_diff_vs_decoded = 0.0f32;
    let mut max_simd_vs_scalar_diff = 0.0f32;

    for h in 0..n_q_heads {
        let mut q = vec![0.0f32; head_dim];
        for (i, slot) in q.iter_mut().enumerate() {
            *slot = (((h * 41 + i * 11) as f32) * 0.19).sin() * 0.75;
        }
        q[(h * 3) % 9] = 11.5;
        q[64 + 31] = -9.25;
        q[192 + 5] = 12.75;

        let mut scores_f32 = [0.0f32; 24];
        let mut scores_gsq = [0.0f32; 24];
        let mut scores_raw = [0.0f32; 24];

        for t in 0..seq_len {
            let kf = &all_k_f32[t * head_dim..(t + 1) * head_dim];
            let kg_dec = &all_k_gsq_dec[t * head_dim..(t + 1) * head_dim];
            let kr = &all_k_raw_q4[t * head_dim..(t + 1) * head_dim];

            let dot_f32: f32 = kf.iter().zip(q.iter()).map(|(a, b)| a * b).sum();
            let dot_dec: f32 = kg_dec.iter().zip(q.iter()).map(|(a, b)| a * b).sum();
            let dot_raw: f32 = kr.iter().zip(q.iter()).map(|(a, b)| a * b).sum();
            let dot_gsq_auto = vec_dot_gsq_rco_q4_0_f32(&k_gsq_packed[t], &q)?;
            let dot_gsq_scalar = vec_dot_gsq_rco_q4_0_f32_scalar(&k_gsq_packed[t], &q)?;

            max_dot_diff_vs_decoded = max_dot_diff_vs_decoded.max((dot_gsq_auto - dot_dec).abs());
            max_simd_vs_scalar_diff =
                max_simd_vs_scalar_diff.max((dot_gsq_auto - dot_gsq_scalar).abs());

            scores_f32[t] = dot_f32 * scale;
            scores_gsq[t] = dot_gsq_auto * scale;
            scores_raw[t] = dot_raw * scale;
        }

        softmax_weighted_sum(
            &scores_f32,
            &v_f32_seq,
            &mut out_f32[h * head_dim..(h + 1) * head_dim],
        );
        softmax_weighted_sum(
            &scores_gsq,
            &v_gsq_dec_seq,
            &mut out_gsq[h * head_dim..(h + 1) * head_dim],
        );
        softmax_weighted_sum(
            &scores_raw,
            &v_raw_q4_seq,
            &mut out_raw[h * head_dim..(h + 1) * head_dim],
        );
    }

    let mqa_flash_attn_cos_sim = cosine_sim_f32(&out_f32, &out_gsq);
    let raw_q4_0_mqa_flash_attn_cos_sim = cosine_sim_f32(&out_f32, &out_raw);
    let gsq_beats_raw_q4_0 = gsq_rco_cos_sim > raw_q4_0_cos_sim
        && gsq_rco_cos_sim > rotated_q4_0_cos_sim
        && mqa_flash_attn_cos_sim >= raw_q4_0_mqa_flash_attn_cos_sim;

    let gsq_kv_buffer_bytes = KvCachePrecision::GsqQ4_0.kv_buffer_bytes(ctx);
    let f16_kv_buffer_bytes = KvCachePrecision::F16.kv_buffer_bytes(ctx);
    let compression_vs_f16 = KvCachePrecision::GsqQ4_0.compression_vs_f16(ctx);
    let compression_vs_f32 = KvCachePrecision::GsqQ4_0.compression_vs_f32(ctx);

    let parity_passed = gsq_rco_cos_sim > 0.995
        && mqa_flash_attn_cos_sim > 0.995
        && gsq_beats_raw_q4_0
        && max_dot_diff_vs_decoded <= 5e-3
        && max_simd_vs_scalar_diff <= 1e-4;

    Ok(GsqRcoKvParityReport {
        isa: active_simd_isa().to_string(),
        head_dim,
        seq_len,
        context_len: ctx,
        bytes_per_64_elems: BYTES_GSQ_Q4,
        gsq_rco_cos_sim,
        gsq_rco_snr_db,
        raw_q4_0_cos_sim,
        rotated_q4_0_cos_sim,
        mqa_flash_attn_cos_sim,
        raw_q4_0_mqa_flash_attn_cos_sim,
        gsq_beats_raw_q4_0,
        max_dot_diff_vs_decoded,
        max_simd_vs_scalar_diff,
        gsq_kv_buffer_bytes,
        f16_kv_buffer_bytes,
        compression_vs_f16,
        compression_vs_f32,
        parity_passed,
    })
}

fn softmax_weighted_sum(scores: &[f32], values: &[Vec<f32>], out: &mut [f32]) {
    let max_s = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum_exp = 0.0f32;
    out.fill(0.0);
    for (&s, v) in scores.iter().zip(values.iter()) {
        let w = (s - max_s).exp();
        sum_exp += w;
        for (dst, &vj) in out.iter_mut().zip(v.iter()) {
            *dst = w.mul_add(vj, *dst);
        }
    }
    if sum_exp > 0.0 {
        let inv = 1.0 / sum_exp;
        for dst in out.iter_mut() {
            *dst *= inv;
        }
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
    /// Maximum absolute error across `Q4_0`, `Q8_0`, `MXFP4`, and `GSQ-RCO Q4_0` vs scalar reference.
    pub max_abs_diff_vs_scalar: f32,
    /// True when all formats (including `GSQ-RCO Q4_0` KV) passed parity and produced finite checksums.
    pub parity_passed: bool,
    /// Deterministic finite checksum proving live execution.
    pub checksum: f32,
    /// Measured `GSQ-RCO Q4_0` KV cosine similarity vs `F32` on outlier-heavy FunctionGemma heads.
    pub gsq_rco_q4_0_cos_sim: f32,
    /// Measured `GSQ-RCO Q4_0` KV SNR (dB) vs `F32` on outlier-heavy FunctionGemma heads.
    pub gsq_rco_q4_0_snr_db: f32,
    /// Raw un-salient `Q4_0` cosine similarity on the exact same outlier-heavy FunctionGemma heads.
    pub raw_q4_0_outlier_cos_sim: f32,
    /// True when `GSQ-RCO Q4_0` strictly beats raw un-salient `Q4_0` on outlier-heavy KV heads.
    pub gsq_rco_beats_raw_q4_0: bool,
    /// Exact FunctionGemma-270M `GSQ-RCO Q4_0` KV buffer bytes at `2048` context (`4,644,864 B`).
    pub gsq_rco_kv_bytes_2048_ctx: u64,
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

    let gsq_report = run_gsq_rco_kv_parity_selftest(2048)?;
    max_diff = max_diff.max(gsq_report.max_simd_vs_scalar_diff);
    let parity_passed = max_diff <= 1e-4 && checksum.is_finite() && gsq_report.parity_passed;
    Ok(Mxfp4SimdBenchResult {
        isa: active_simd_isa().to_string(),
        hidden_dim: dim,
        out_rows: rows,
        total_macs: (dim as u64) * (rows as u64) * 4,
        max_abs_diff_vs_scalar: max_diff,
        parity_passed,
        checksum,
        gsq_rco_q4_0_cos_sim: gsq_report.gsq_rco_cos_sim,
        gsq_rco_q4_0_snr_db: gsq_report.gsq_rco_snr_db,
        raw_q4_0_outlier_cos_sim: gsq_report.raw_q4_0_cos_sim,
        gsq_rco_beats_raw_q4_0: gsq_report.gsq_beats_raw_q4_0,
        gsq_rco_kv_bytes_2048_ctx: gsq_report.gsq_kv_buffer_bytes,
    })
}

fn validate_lengths(
    format: &'static str,
    weight_bytes: usize,
    block_bytes: usize,
    act_len: usize,
) -> Result<(), SimdKernelError> {
    validate_group_lengths(format, weight_bytes, block_bytes, QK_BLOCK_32, act_len)
}

fn validate_group_lengths(
    format: &'static str,
    weight_bytes: usize,
    block_bytes: usize,
    group_elems: usize,
    act_len: usize,
) -> Result<(), SimdKernelError> {
    if !weight_bytes.is_multiple_of(block_bytes) {
        return Err(SimdKernelError::MisalignedWeights {
            format,
            actual: weight_bytes,
            block_bytes,
        });
    }
    let expected = (weight_bytes / block_bytes) * group_elems;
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
        assert!(res.gsq_rco_q4_0_cos_sim > 0.995);
        assert!(res.gsq_rco_beats_raw_q4_0);
        assert_eq!(res.gsq_rco_kv_bytes_2048_ctx, 4_644_864);
    }

    #[test]
    fn gsq_rco_q4_0_kv_group_and_256_head_beat_raw_q4_0_and_match_dot() {
        // 1. Single 64-element LFM3 KV group with sharp RoPE/sink outliers.
        let mut grp = [0.0f32; QK_GSQ_Q4];
        for (i, slot) in grp.iter_mut().enumerate() {
            *slot = ((i as f32) * 0.29).sin() * 0.55;
        }
        grp[3] = 38.0;
        grp[47] = -31.25;

        let packed = encode_gsq_rco_q4_0_kv_group(&grp);
        assert_eq!(packed.len(), BYTES_GSQ_Q4);
        assert_eq!(packed[36], 3);
        assert_eq!(packed[37], 47);

        let decoded = decode_gsq_rco_q4_0_kv_group(&packed);
        let raw_q4 = quantize_dequantize_raw_q4_0_slice(&grp);
        let rot_q4 = quantize_dequantize_rotated_q4_0_slice(&grp);

        let cos_gsq = cosine_sim_f32(&grp, &decoded);
        let cos_raw = cosine_sim_f32(&grp, &raw_q4);
        let cos_rot = cosine_sim_f32(&grp, &rot_q4);
        assert!(
            cos_gsq > 0.999 && cos_gsq > cos_raw && cos_gsq > cos_rot,
            "expected GSQ-RCO cos ({cos_gsq}) > 0.999 and > raw Q4_0 ({cos_raw}) & rotated Q4_0 ({cos_rot})"
        );

        let q64: Vec<f32> = (0..QK_GSQ_Q4)
            .map(|i| ((i as f32) * 0.17).cos() * 0.9 + if i == 3 { 7.5 } else { 0.0 })
            .collect();
        let expected_dot: f32 = decoded.iter().zip(q64.iter()).map(|(a, b)| a * b).sum();
        let got_dot = vec_dot_gsq_rco_q4_0_f32(&packed, &q64).unwrap();
        let got_scalar = vec_dot_gsq_rco_q4_0_f32_scalar(&packed, &q64).unwrap();
        assert!(
            (expected_dot - got_dot).abs() < 1e-3,
            "Hadamard dot ({got_dot}) != decoded dot ({expected_dot})"
        );
        assert!((got_dot - got_scalar).abs() <= 1e-5);

        // 2. Ties, zeros, and NaN safety in find_gsq_top2_salient_64.
        let zeros = [0.0f32; QK_GSQ_Q4];
        assert_eq!(find_gsq_top2_salient_64(&zeros), (0, 1, 0, 0));
        let mut tied = [0.0f32; QK_GSQ_Q4];
        tied[5] = f32::NAN;
        tied[9] = -12.5;
        tied[22] = 12.5;
        let (i0, i1, _, _) = find_gsq_top2_salient_64(&tied);
        assert_eq!((i0, i1), (9, 22));

        // 3. Misaligned / length-mismatch errors are typed and honest (Rule 3).
        assert!(matches!(
            vec_dot_gsq_rco_q4_0_f32(&packed[..41], &q64),
            Err(SimdKernelError::MisalignedWeights {
                format: "GSQ_RCO_Q4_0",
                ..
            })
        ));
        assert!(matches!(
            vec_dot_gsq_rco_q4_0_f32(&packed, &q64[..63]),
            Err(SimdKernelError::LengthMismatch {
                format: "GSQ_RCO_Q4_0",
                ..
            })
        ));

        // 4. Full FunctionGemma-270M (head_dim = 256, MQA 4:1) self-test at 32,768 ctx.
        let rep = run_gsq_rco_kv_parity_selftest(32_768).expect("256-dim GSQ-RCO parity");
        assert!(rep.parity_passed, "report failed: {rep:?}");
        assert!(rep.gsq_rco_cos_sim > 0.995);
        assert!(rep.mqa_flash_attn_cos_sim > 0.995);
        assert!(rep.gsq_beats_raw_q4_0);
        assert_eq!(rep.gsq_kv_buffer_bytes, 35_610_624);
    }
}
