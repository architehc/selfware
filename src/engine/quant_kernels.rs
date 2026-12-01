//! Pure-Rust Strata-inspired quantization, dequantization, runtime-dispatched
//! SIMD CPU dot products, and PrismML Sylvester Walsh-Hadamard transforms.
//!
//! Designed for portable release binaries: **never** requires `-C target-cpu=native`.
//! Wide SIMD paths (`x86_64` AVX2+FMA / AVX-512, `aarch64` NEON / dotprod) are
//! selected at runtime via `is_x86_feature_detected!` / `is_aarch64_feature_detected!`
//! and can be overridden with `SELFWARE_FORCE_ISA=scalar|avx2|avx512|neon` for
//! bit-parity verification in CI.

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};

use super::gguf_preflight::GgmlType;

/// Block element/byte constants matching `ggml.h` and PrismML's `PTQ1_0` (`143`).
pub const QK_PTQ1_0: usize = 128;
pub const BYTES_PTQ1_0: usize = 28; // 24B qs (5 trits/B) + 2B qh (4 trits/B) + 2B f16 scale

pub const QK_Q2_0: usize = 64;
pub const BYTES_Q2_0: usize = 18; // 2B f16 scale + 16B qs (4 x 2-bit/B)

pub const QK_Q4_0: usize = 32;
pub const BYTES_Q4_0: usize = 18; // 2B f16 scale + 16B nibbles

pub const QK_Q8_0: usize = 32;
pub const BYTES_Q8_0: usize = 34; // 2B f16 scale + 32B i8

pub const QK_Q6_K: usize = 256;
pub const BYTES_Q6_K: usize = 210; // 128B ql + 64B qh + 16B i8 scales + 2B f16 d

/// Runtime-detected CPU SIMD tier used by pure-Rust inference kernels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CpuIsa {
    Scalar,
    X86Avx2Fma,
    X86Avx512Vnni,
    Arm64Neon,
    Arm64NeonDotProd,
    Arm64NeonI8mm,
}

impl CpuIsa {
    pub fn label(self) -> &'static str {
        match self {
            Self::Scalar => "scalar",
            Self::X86Avx2Fma => "x86_64-avx2-fma",
            Self::X86Avx512Vnni => "x86_64-avx512-vnni",
            Self::Arm64Neon => "aarch64-neon",
            Self::Arm64NeonDotProd => "aarch64-neon-dotprod",
            Self::Arm64NeonI8mm => "aarch64-neon-i8mm",
        }
    }
}

/// Detect the widest CPU SIMD tier supported by the current host at runtime.
pub fn detect_cpu_isa() -> CpuIsa {
    resolve_cpu_isa(std::env::var("SELFWARE_FORCE_ISA").ok().as_deref())
}

/// Resolve the active [`CpuIsa`], honoring an optional `SELFWARE_FORCE_ISA`
/// override (`scalar`, `avx2`, `avx512`, `neon`) clamped to what the CPU can
/// actually execute safely.
pub fn resolve_cpu_isa(force_override: Option<&str>) -> CpuIsa {
    let hw = detect_hw_cpu_isa();
    match force_override
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("scalar" | "portable" | "generic") => CpuIsa::Scalar,
        Some("avx2") if matches!(hw, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni) => {
            CpuIsa::X86Avx2Fma
        }
        Some("avx512") if hw == CpuIsa::X86Avx512Vnni => CpuIsa::X86Avx512Vnni,
        Some("neon")
            if matches!(
                hw,
                CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
            ) =>
        {
            CpuIsa::Arm64Neon
        }
        _ => hw,
    }
}

fn detect_hw_cpu_isa() -> CpuIsa {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx512f")
            && std::arch::is_x86_feature_detected!("avx512bw")
            && std::arch::is_x86_feature_detected!("avx512vnni")
        {
            return CpuIsa::X86Avx512Vnni;
        }
        if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
        {
            return CpuIsa::X86Avx2Fma;
        }
        CpuIsa::Scalar
    }
    #[cfg(target_arch = "aarch64")]
    {
        if std::arch::is_aarch64_feature_detected!("i8mm") {
            return CpuIsa::Arm64NeonI8mm;
        }
        if std::arch::is_aarch64_feature_detected!("dotprod") {
            return CpuIsa::Arm64NeonDotProd;
        }
        if std::arch::is_aarch64_feature_detected!("neon") {
            return CpuIsa::Arm64Neon;
        }
        CpuIsa::Scalar
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        CpuIsa::Scalar
    }
}

// ============================================================================
// Pure-Rust IEEE-754 FP16 & BF16 conversions (zero external dependencies)
// ============================================================================

/// Convert IEEE-754 binary16 bits to `f32`.
#[inline]
pub fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from((bits >> 15) & 1) << 31;
    let exp = u32::from((bits >> 10) & 0x1f);
    let frac = u32::from(bits & 0x03ff);

    let f32_bits = if exp == 0 {
        if frac == 0 {
            sign
        } else {
            // Subnormal f16 -> normalize into f32
            let mut f = frac;
            let mut e = 127 - 14;
            while (f & 0x0400) == 0 {
                f <<= 1;
                e -= 1;
            }
            f &= 0x03ff;
            sign | (e << 23) | (f << 13)
        }
    } else if exp == 31 {
        sign | (0xff << 23) | (frac << 13)
    } else {
        sign | ((exp + (127 - 15)) << 23) | (frac << 13)
    };
    f32::from_bits(f32_bits)
}

/// Convert `f32` to IEEE-754 binary16 bits using exact round-to-nearest-even
/// across both normal and subnormal ranges.
#[inline]
pub fn f32_to_f16(val: f32) -> u16 {
    let bits = val.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let frac = bits & 0x007f_ffff;

    if exp == 255 {
        if frac == 0 {
            return sign | 0x7c00;
        }
        let payload = ((frac >> 13) as u16) & 0x03ff;
        return sign
            | 0x7c00
            | if payload != 0 {
                payload | 0x0200
            } else {
                0x0200
            };
    }

    let new_exp = exp - 127 + 15;
    if new_exp >= 31 {
        return sign | 0x7c00;
    }
    if new_exp <= 0 {
        if new_exp < -10 {
            return sign;
        }
        let shift = (14 - new_exp) as u32; // in 14..=24
        let mant24 = frac | 0x0080_0000;
        let q = if shift == 24 { 0 } else { mant24 >> shift };
        let half = 1u32 << (shift - 1);
        let mask = (half << 1) - 1;
        let round_bits = mant24 & mask;
        let mant_lsb = q & 1;
        let round_up = round_bits > half || (round_bits == half && mant_lsb == 1);
        let rounded = q + u32::from(round_up);
        return sign | (rounded as u16);
    }

    let q = frac >> 13;
    let round_bits = frac & 0x1fff;
    let half = 0x1000;
    let mant_lsb = q & 1;
    let round_up = round_bits > half || (round_bits == half && mant_lsb == 1);
    let rounded_frac = q + u32::from(round_up);
    if rounded_frac >= 0x0400 {
        sign | (((new_exp as u16) + 1) << 10)
    } else {
        sign | ((new_exp as u16) << 10) | (rounded_frac as u16)
    }
}

/// Convert BF16 bits to `f32`.
#[inline]
pub fn bf16_to_f32(bits: u16) -> f32 {
    f32::from_bits(u32::from(bits) << 16)
}

/// Convert `f32` to BF16 bits (round-to-nearest-even).
#[inline]
pub fn f32_to_bf16(val: f32) -> u16 {
    let bits = val.to_bits();
    if (bits & 0x7fff_ffff) > 0x7f80_0000 {
        return ((bits >> 16) as u16) | 0x0040;
    }
    let lsb = (bits >> 16) & 1;
    let rounded = bits.wrapping_add(0x7fff + lsb);
    (rounded >> 16) as u16
}

// ============================================================================
// PTQ1_0 (GGUF ID 143): PrismML Ternary at Group Size 128 (28 bytes / 128 weights)
// Staged digit-major layout matching PrismML `block_ptq1_0`:
// - `qs[0..16]` : 5 trits MSB-first for elements `0..80` (stride 16), rescaled via `ceil(q * 256 / 243)`
// - `qs[16..24]`: 5 trits MSB-first for elements `80..120` (stride 8), rescaled via `ceil(q * 256 / 243)`
// - `qh[0..2]`  : 4 trits MSB-first for elements `120..128` (stride 2), rescaled via `ceil(q * 256 / 81)`
// - `d` (`26..28`): little-endian IEEE-754 f16 scale
// ============================================================================

/// Pack 128 ternary values in `{-1, 0, +1}` and an FP32 scale into one 28-byte
/// `PTQ1_0` block (`GGML_TYPE_PTQ1_0 = 143`).
pub fn pack_ptq1_0_block(trits: &[i8; QK_PTQ1_0], scale: f32) -> [u8; BYTES_PTQ1_0] {
    let mut block = [0u8; BYTES_PTQ1_0];

    // Stage 1: qs[0..16] packs elements 0..80 with stride 16 (5 trits MSB-first).
    for i in 0..16 {
        let mut q = 0u16;
        for m in 0..5 {
            let t = (trits[m * 16 + i].clamp(-1, 1) + 1) as u16;
            q = q * 3 + t;
        }
        block[i] = (q * 256).div_ceil(243) as u8;
    }

    // Stage 2: qs[16..24] packs elements 80..120 with stride 8 (5 trits MSB-first).
    for i in 0..8 {
        let mut q = 0u16;
        for m in 0..5 {
            let t = (trits[80 + m * 8 + i].clamp(-1, 1) + 1) as u16;
            q = q * 3 + t;
        }
        block[16 + i] = (q * 256).div_ceil(243) as u8;
    }

    // Stage 3: qh[0..2] packs elements 120..128 with stride 2 (4 trits MSB-first).
    for i in 0..2 {
        let mut q = 0u16;
        for m in 0..4 {
            let t = (trits[120 + m * 2 + i].clamp(-1, 1) + 1) as u16;
            q = q * 3 + t;
        }
        block[24 + i] = (q * 256).div_ceil(81) as u8;
    }

    let d_bits = f32_to_f16(scale).to_le_bytes();
    block[26] = d_bits[0];
    block[27] = d_bits[1];
    block
}

/// Dequantize a single 28-byte `PTQ1_0` block into 128 `f32` weights.
pub fn dequantize_ptq1_0_block(block: &[u8; BYTES_PTQ1_0], out: &mut [f32; QK_PTQ1_0]) {
    let d = f16_to_f32(u16::from_le_bytes([block[26], block[27]]));

    for i in 0..16 {
        let mut byte = block[i];
        for m in 0..5 {
            let prod = u16::from(byte) * 3;
            let trit = (prod >> 8) as i32 - 1;
            byte = prod as u8;
            out[m * 16 + i] = (trit as f32) * d;
        }
    }

    for i in 0..8 {
        let mut byte = block[16 + i];
        for m in 0..5 {
            let prod = u16::from(byte) * 3;
            let trit = (prod >> 8) as i32 - 1;
            byte = prod as u8;
            out[80 + m * 8 + i] = (trit as f32) * d;
        }
    }

    for i in 0..2 {
        let mut byte = block[24 + i];
        for m in 0..4 {
            let prod = u16::from(byte) * 3;
            let trit = (prod >> 8) as i32 - 1;
            byte = prod as u8;
            out[120 + m * 2 + i] = (trit as f32) * d;
        }
    }
}

/// Compute the dot product between a packed `PTQ1_0` weight row and an `f32`
/// activation vector using runtime-dispatched SIMD (`isa`).
pub fn vec_dot_ptq1_0_f32(weights: &[u8], activations: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        weights.len().is_multiple_of(BYTES_PTQ1_0),
        "PTQ1_0 weight buffer length {} is not a multiple of {BYTES_PTQ1_0}",
        weights.len()
    );
    let n_blocks = weights.len() / BYTES_PTQ1_0;
    ensure!(
        activations.len() == n_blocks * QK_PTQ1_0,
        "activation length {} does not match {} PTQ1_0 blocks ({})",
        activations.len(),
        n_blocks,
        n_blocks * QK_PTQ1_0
    );

    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_PTQ1_0];
    for b in 0..n_blocks {
        let block: &[u8; BYTES_PTQ1_0] = weights[b * BYTES_PTQ1_0..(b + 1) * BYTES_PTQ1_0]
            .try_into()
            .expect("exact PTQ1_0 block slice");
        let act = &activations[b * QK_PTQ1_0..(b + 1) * QK_PTQ1_0];
        dequantize_ptq1_0_block(block, &mut deq);
        total += dot_f32_slice(&deq, act, isa);
    }
    Ok(total)
}

// ============================================================================
// Q2_0 (GGUF ID 42): Asymmetric 2-bit at Group Size 64 ({-1, 0, +1, +2} * d)
// Layout matching ggml `block_q2_0`: `{ ggml_half d; uint8_t qs[16]; }`
// (`block[0..2]` = little-endian f16 scale `d`, `block[2..18]` = 16 code bytes)
// ============================================================================

/// Pack 64 quantized 2-bit integer values in `{-1, 0, +1, +2}` and an FP32 scale
/// into an 18-byte `Q2_0` block (`GGML_TYPE_Q2_0 = 42`).
pub fn pack_q2_0_block(vals: &[i8; QK_Q2_0], scale: f32) -> [u8; BYTES_Q2_0] {
    let mut block = [0u8; BYTES_Q2_0];
    let d_bits = f32_to_f16(scale).to_le_bytes();
    block[0] = d_bits[0];
    block[1] = d_bits[1];
    for (byte_idx, out_byte) in block[2..18].iter_mut().enumerate() {
        let base = byte_idx * 4;
        let mut packed = 0u8;
        for j in 0..4 {
            let code = (vals[base + j].clamp(-1, 2) + 1) as u8;
            packed |= (code & 0x03) << (j * 2);
        }
        *out_byte = packed;
    }
    block
}

/// Dequantize a single 18-byte `Q2_0` block into 64 `f32` weights.
pub fn dequantize_q2_0_block(block: &[u8; BYTES_Q2_0], out: &mut [f32; QK_Q2_0]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    for (byte_idx, &packed) in block[2..18].iter().enumerate() {
        let base = byte_idx * 4;
        for j in 0..4 {
            let q = ((packed >> (j * 2)) & 0x03) as i32 - 1;
            out[base + j] = (q as f32) * d;
        }
    }
}

/// Dot product between a packed `Q2_0` weight row and an `f32` activation vector.
pub fn vec_dot_q2_0_f32(weights: &[u8], activations: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        weights.len().is_multiple_of(BYTES_Q2_0),
        "Q2_0 weight buffer length {} is not a multiple of {BYTES_Q2_0}",
        weights.len()
    );
    let n_blocks = weights.len() / BYTES_Q2_0;
    ensure!(
        activations.len() == n_blocks * QK_Q2_0,
        "activation length {} does not match {} Q2_0 blocks",
        activations.len(),
        n_blocks
    );
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_Q2_0];
    for b in 0..n_blocks {
        let block: &[u8; BYTES_Q2_0] = weights[b * BYTES_Q2_0..(b + 1) * BYTES_Q2_0]
            .try_into()
            .expect("exact Q2_0 block slice");
        let act = &activations[b * QK_Q2_0..(b + 1) * QK_Q2_0];
        dequantize_q2_0_block(block, &mut deq);
        total += dot_f32_slice(&deq, act, isa);
    }
    Ok(total)
}

// ============================================================================
// Q8_0 (ID 8) & Q4_0 (ID 2): Used across FunctionGemma, LFM3, and KV cache
// ============================================================================

/// Quantize 32 `f32` values into a standard 34-byte `Q8_0` block (`2B f16 d + 32B i8`).
pub fn quantize_q8_0_block(src: &[f32; QK_Q8_0]) -> [u8; BYTES_Q8_0] {
    let amax = src.iter().fold(0.0f32, |m, &v| m.max(v.abs()));
    let d = amax / 127.0;
    let inv_d = if d != 0.0 { 1.0 / d } else { 0.0 };
    let mut block = [0u8; BYTES_Q8_0];
    let d_bits = f32_to_f16(d).to_le_bytes();
    block[0] = d_bits[0];
    block[1] = d_bits[1];
    for (i, &v) in src.iter().enumerate() {
        let q = (v * inv_d).round().clamp(-127.0, 127.0) as i8;
        block[2 + i] = q as u8;
    }
    block
}

/// Dequantize a 34-byte `Q8_0` block into 32 `f32` values.
pub fn dequantize_q8_0_block(block: &[u8; BYTES_Q8_0], out: &mut [f32; QK_Q8_0]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    for (i, o) in out.iter_mut().enumerate() {
        *o = f32::from(block[2 + i] as i8) * d;
    }
}

/// Quantize 32 `f32` values into a standard 18-byte `Q4_0` block (`2B f16 d + 16B nibbles`).
pub fn quantize_q4_0_block(src: &[f32; QK_Q4_0]) -> [u8; BYTES_Q4_0] {
    let mut amax = 0.0f32;
    let mut max_signed = 0.0f32;
    for &v in src {
        if v.abs() > amax {
            amax = v.abs();
            max_signed = v;
        }
    }
    let d = max_signed / -8.0;
    let inv_d = if d != 0.0 { 1.0 / d } else { 0.0 };
    let mut block = [0u8; BYTES_Q4_0];
    let d_bits = f32_to_f16(d).to_le_bytes();
    block[0] = d_bits[0];
    block[1] = d_bits[1];
    for j in 0..16 {
        let x0 = ((src[j] * inv_d + 8.5).floor() as i32).clamp(0, 15) as u8;
        let x1 = ((src[j + 16] * inv_d + 8.5).floor() as i32).clamp(0, 15) as u8;
        block[2 + j] = x0 | (x1 << 4);
    }
    block
}

/// Dequantize an 18-byte `Q4_0` block into 32 `f32` values.
pub fn dequantize_q4_0_block(block: &[u8; BYTES_Q4_0], out: &mut [f32; QK_Q4_0]) {
    let d = f16_to_f32(u16::from_le_bytes([block[0], block[1]]));
    for j in 0..16 {
        let byte = block[2 + j];
        let lo = (byte & 0x0f) as i32 - 8;
        let hi = (byte >> 4) as i32 - 8;
        out[j] = (lo as f32) * d;
        out[j + 16] = (hi as f32) * d;
    }
}

/// Dot product between a packed `Q8_0` row and an `f32` activation vector using
/// runtime-dispatched fused SIMD accumulation (`isa`).
pub fn vec_dot_q8_0_f32(weights: &[u8], activations: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        weights.len().is_multiple_of(BYTES_Q8_0),
        "Q8_0 weight buffer length {} is not a multiple of {BYTES_Q8_0}",
        weights.len()
    );
    let n_blocks = weights.len() / BYTES_Q8_0;
    ensure!(
        activations.len() == n_blocks * QK_Q8_0,
        "activation length {} does not match {} Q8_0 blocks ({})",
        activations.len(),
        n_blocks,
        n_blocks * QK_Q8_0
    );
    #[cfg(target_arch = "x86_64")]
    {
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA were checked immediately above and buffer lengths were validated.
            return Ok(unsafe { vec_dot_q8_0_f32_avx2_fma(weights, activations, n_blocks) });
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON was checked immediately above and buffer lengths were validated.
            return Ok(unsafe { vec_dot_q8_0_f32_neon(weights, activations, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_q8_0_f32_scalar(weights, activations, n_blocks))
}

#[inline]
fn vec_dot_q8_0_f32_scalar(weights: &[u8], activations: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &weights[b * BYTES_Q8_0..(b + 1) * BYTES_Q8_0];
        let act = &activations[b * QK_Q8_0..(b + 1) * QK_Q8_0];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let mut block_sum = 0.0f32;
        for (&q, &a) in blk[2..].iter().zip(act.iter()) {
            block_sum += f32::from(q as i8) * a;
        }
        total += block_sum * d;
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_q8_0_f32_neon(weights: &[u8], activations: &[f32], n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mut w_ptr = weights.as_ptr();
    let mut a_ptr = activations.as_ptr();
    for _ in 0..n_blocks {
        let d = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let qs = w_ptr.add(2) as *const i8;
        let q0 = vld1q_s8(qs);
        let q1 = vld1q_s8(qs.add(16));

        let q0_lo = vmovl_s8(vget_low_s8(q0));
        let q0_hi = vmovl_s8(vget_high_s8(q0));
        let q1_lo = vmovl_s8(vget_low_s8(q1));
        let q1_hi = vmovl_s8(vget_high_s8(q1));

        let f0 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(q0_lo)));
        let f1 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(q0_lo)));
        let f2 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(q0_hi)));
        let f3 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(q0_hi)));
        let f4 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(q1_lo)));
        let f5 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(q1_lo)));
        let f6 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(q1_hi)));
        let f7 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(q1_hi)));

        let mut acc0 = vmulq_f32(f0, vld1q_f32(a_ptr));
        let mut acc1 = vmulq_f32(f1, vld1q_f32(a_ptr.add(4)));
        let mut acc2 = vmulq_f32(f2, vld1q_f32(a_ptr.add(8)));
        let mut acc3 = vmulq_f32(f3, vld1q_f32(a_ptr.add(12)));
        acc0 = vfmaq_f32(acc0, f4, vld1q_f32(a_ptr.add(16)));
        acc1 = vfmaq_f32(acc1, f5, vld1q_f32(a_ptr.add(20)));
        acc2 = vfmaq_f32(acc2, f6, vld1q_f32(a_ptr.add(24)));
        acc3 = vfmaq_f32(acc3, f7, vld1q_f32(a_ptr.add(28)));

        let sum_vec = vaddq_f32(vaddq_f32(acc0, acc1), vaddq_f32(acc2, acc3));
        total += vaddvq_f32(sum_vec) * d;

        w_ptr = w_ptr.add(BYTES_Q8_0);
        a_ptr = a_ptr.add(QK_Q8_0);
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn vec_dot_q8_0_f32_avx2_fma(weights: &[u8], activations: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut total = 0.0f32;
    let mut w_ptr = weights.as_ptr();
    let mut a_ptr = activations.as_ptr();
    for _ in 0..n_blocks {
        let d = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let qs = w_ptr.add(2);
        let q0 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_loadl_epi64(qs as *const __m128i)));
        let q1 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_loadl_epi64(
            qs.add(8) as *const __m128i
        )));
        let q2 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_loadl_epi64(
            qs.add(16) as *const __m128i
        )));
        let q3 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_loadl_epi64(
            qs.add(24) as *const __m128i
        )));

        let mut acc = _mm256_mul_ps(q0, _mm256_loadu_ps(a_ptr));
        acc = _mm256_fmadd_ps(q1, _mm256_loadu_ps(a_ptr.add(8)), acc);
        acc = _mm256_fmadd_ps(q2, _mm256_loadu_ps(a_ptr.add(16)), acc);
        acc = _mm256_fmadd_ps(q3, _mm256_loadu_ps(a_ptr.add(24)), acc);

        let mut lanes = [0.0f32; 8];
        _mm256_storeu_ps(lanes.as_mut_ptr(), acc);
        let block_sum: f32 = lanes.iter().sum();
        total += block_sum * d;

        w_ptr = w_ptr.add(BYTES_Q8_0);
        a_ptr = a_ptr.add(QK_Q8_0);
    }
    total
}

/// Dot product between a packed `Q4_0` row and an `f32` activation vector.
pub fn vec_dot_q4_0_f32(weights: &[u8], activations: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        weights.len().is_multiple_of(BYTES_Q4_0),
        "Q4_0 weight buffer length {} is not a multiple of {BYTES_Q4_0}",
        weights.len()
    );
    let n_blocks = weights.len() / BYTES_Q4_0;
    ensure!(
        activations.len() == n_blocks * QK_Q4_0,
        "activation length {} does not match {} Q4_0 blocks ({})",
        activations.len(),
        n_blocks,
        n_blocks * QK_Q4_0
    );
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_Q4_0];
    for b in 0..n_blocks {
        let block: &[u8; BYTES_Q4_0] = weights[b * BYTES_Q4_0..(b + 1) * BYTES_Q4_0]
            .try_into()
            .expect("exact Q4_0 block slice");
        dequantize_q4_0_block(block, &mut deq);
        total += dot_f32_slice(&deq, &activations[b * QK_Q4_0..(b + 1) * QK_Q4_0], isa);
    }
    Ok(total)
}

// ============================================================================
// Q6_K (GGUF ID 14): Exact `llama.cpp` `block_q6_K` (210 bytes / 256 weights)
// Layout matching `ggml-common.h`:
// - `ql[0..128]`    : lower 4 bits of 256 6-bit quants
// - `qh[128..192]`  : upper 2 bits of 256 6-bit quants
// - `scales[192..208]`: 16 signed `i8` sub-block scales (16 weights per scale)
// - `d[208..210]`   : little-endian IEEE-754 f16 super-block scale
// ============================================================================

/// Dequantize a single 210-byte `Q6_K` block (`GGML_TYPE_Q6_K = 14`) into 256
/// `f32` weights matching `llama.cpp` `dequantize_row_q6_K` bit-for-bit.
pub fn dequantize_q6_k_block(block: &[u8; BYTES_Q6_K], out: &mut [f32; QK_Q6_K]) {
    let d = f16_to_f32(u16::from_le_bytes([block[208], block[209]]));
    let ql_all = &block[0..128];
    let qh_all = &block[128..192];
    let sc_all = &block[192..208];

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

/// Dot product between a packed `Q6_K` weight row and an `f32` activation vector
/// using runtime-dispatched SIMD (`isa`).
pub fn vec_dot_q6_k_f32(weights: &[u8], activations: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        weights.len().is_multiple_of(BYTES_Q6_K),
        "Q6_K weight buffer length {} is not a multiple of {BYTES_Q6_K}",
        weights.len()
    );
    let n_blocks = weights.len() / BYTES_Q6_K;
    ensure!(
        activations.len() == n_blocks * QK_Q6_K,
        "activation length {} does not match {} Q6_K blocks ({})",
        activations.len(),
        n_blocks,
        n_blocks * QK_Q6_K
    );

    #[cfg(target_arch = "x86_64")]
    {
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA were checked immediately above and buffer lengths were validated.
            return Ok(unsafe { vec_dot_q6_k_f32_avx2_fma(weights, activations, n_blocks) });
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON was checked immediately above and buffer lengths were validated.
            return Ok(unsafe { vec_dot_q6_k_f32_neon(weights, activations, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_q6_k_f32_scalar(weights, activations, n_blocks))
}

fn vec_dot_q6_k_f32_scalar(weights: &[u8], activations: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_Q6_K];
    for b in 0..n_blocks {
        let block: &[u8; BYTES_Q6_K] = weights[b * BYTES_Q6_K..(b + 1) * BYTES_Q6_K]
            .try_into()
            .expect("exact Q6_K block slice");
        let act = &activations[b * QK_Q6_K..(b + 1) * QK_Q6_K];
        dequantize_q6_k_block(block, &mut deq);
        total += dot_f32_scalar(&deq, act);
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_q6_k_f32_neon(weights: &[u8], activations: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_Q6_K];
    for b in 0..n_blocks {
        let block: &[u8; BYTES_Q6_K] = weights
            .get_unchecked(b * BYTES_Q6_K..(b + 1) * BYTES_Q6_K)
            .try_into()
            .expect("exact Q6_K block slice");
        let act = activations.get_unchecked(b * QK_Q6_K..(b + 1) * QK_Q6_K);
        dequantize_q6_k_block(block, &mut deq);
        total += dot_f32_neon(&deq, act);
    }
    total
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn vec_dot_q6_k_f32_avx2_fma(weights: &[u8], activations: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_Q6_K];
    for b in 0..n_blocks {
        let block: &[u8; BYTES_Q6_K] = weights
            .get_unchecked(b * BYTES_Q6_K..(b + 1) * BYTES_Q6_K)
            .try_into()
            .expect("exact Q6_K block slice");
        let act = activations.get_unchecked(b * QK_Q6_K..(b + 1) * QK_Q6_K);
        dequantize_q6_k_block(block, &mut deq);
        total += dot_f32_avx2_fma(&deq, act);
    }
    total
}

// ============================================================================
// Generic row dequantization and dot-product dispatch across GGUF quant types
// ============================================================================

/// Dequantize a single contiguous row of `out.len()` weights stored in `qtype`
/// from `raw` into `out`.
pub fn dequantize_row_f32(qtype: GgmlType, raw: &[u8], out: &mut [f32]) -> Result<()> {
    let n = out.len();
    match qtype {
        GgmlType::F32 => {
            ensure!(
                raw.len().is_multiple_of(4) && raw.len() / 4 == n,
                "F32 row byte length {} != {} * 4",
                raw.len(),
                n
            );
            for (dst, &chunk) in out.iter_mut().zip(raw.as_chunks::<4>().0) {
                *dst = f32::from_le_bytes(chunk);
            }
            Ok(())
        }
        GgmlType::F16 => {
            ensure!(
                raw.len().is_multiple_of(2) && raw.len() / 2 == n,
                "F16 row byte length {} != {} * 2",
                raw.len(),
                n
            );
            for (dst, &chunk) in out.iter_mut().zip(raw.as_chunks::<2>().0) {
                *dst = f16_to_f32(u16::from_le_bytes(chunk));
            }
            Ok(())
        }
        GgmlType::Bf16 => {
            ensure!(
                raw.len().is_multiple_of(2) && raw.len() / 2 == n,
                "BF16 row byte length {} != {} * 2",
                raw.len(),
                n
            );
            for (dst, &chunk) in out.iter_mut().zip(raw.as_chunks::<2>().0) {
                *dst = bf16_to_f32(u16::from_le_bytes(chunk));
            }
            Ok(())
        }
        GgmlType::Q8_0 => {
            ensure!(
                n.is_multiple_of(QK_Q8_0),
                "Q8_0 row width {n} is not a multiple of {QK_Q8_0}"
            );
            let n_blocks = n / QK_Q8_0;
            ensure!(
                raw.len() == n_blocks * BYTES_Q8_0,
                "Q8_0 row byte length {} != {}",
                raw.len(),
                n_blocks * BYTES_Q8_0
            );
            for b in 0..n_blocks {
                let blk: &[u8; BYTES_Q8_0] = raw[b * BYTES_Q8_0..(b + 1) * BYTES_Q8_0]
                    .try_into()
                    .expect("exact Q8_0 block");
                let dst: &mut [f32; QK_Q8_0] = (&mut out[b * QK_Q8_0..(b + 1) * QK_Q8_0])
                    .try_into()
                    .expect("exact Q8_0 out");
                dequantize_q8_0_block(blk, dst);
            }
            Ok(())
        }
        GgmlType::Q4_0 => {
            ensure!(
                n.is_multiple_of(QK_Q4_0),
                "Q4_0 row width {n} is not a multiple of {QK_Q4_0}"
            );
            let n_blocks = n / QK_Q4_0;
            ensure!(
                raw.len() == n_blocks * BYTES_Q4_0,
                "Q4_0 row byte length {} != {}",
                raw.len(),
                n_blocks * BYTES_Q4_0
            );
            for b in 0..n_blocks {
                let blk: &[u8; BYTES_Q4_0] = raw[b * BYTES_Q4_0..(b + 1) * BYTES_Q4_0]
                    .try_into()
                    .expect("exact Q4_0 block");
                let dst: &mut [f32; QK_Q4_0] = (&mut out[b * QK_Q4_0..(b + 1) * QK_Q4_0])
                    .try_into()
                    .expect("exact Q4_0 out");
                dequantize_q4_0_block(blk, dst);
            }
            Ok(())
        }
        GgmlType::Q6K => {
            ensure!(
                n.is_multiple_of(QK_Q6_K),
                "Q6_K row width {n} is not a multiple of {QK_Q6_K}"
            );
            let n_blocks = n / QK_Q6_K;
            ensure!(
                raw.len() == n_blocks * BYTES_Q6_K,
                "Q6_K row byte length {} != {}",
                raw.len(),
                n_blocks * BYTES_Q6_K
            );
            for b in 0..n_blocks {
                let blk: &[u8; BYTES_Q6_K] = raw[b * BYTES_Q6_K..(b + 1) * BYTES_Q6_K]
                    .try_into()
                    .expect("exact Q6_K block");
                let dst: &mut [f32; QK_Q6_K] = (&mut out[b * QK_Q6_K..(b + 1) * QK_Q6_K])
                    .try_into()
                    .expect("exact Q6_K out");
                dequantize_q6_k_block(blk, dst);
            }
            Ok(())
        }
        GgmlType::Q2_0 => {
            ensure!(
                n.is_multiple_of(QK_Q2_0),
                "Q2_0 row width {n} is not a multiple of {QK_Q2_0}"
            );
            let n_blocks = n / QK_Q2_0;
            ensure!(
                raw.len() == n_blocks * BYTES_Q2_0,
                "Q2_0 row byte length {} != {}",
                raw.len(),
                n_blocks * BYTES_Q2_0
            );
            for b in 0..n_blocks {
                let blk: &[u8; BYTES_Q2_0] = raw[b * BYTES_Q2_0..(b + 1) * BYTES_Q2_0]
                    .try_into()
                    .expect("exact Q2_0 block");
                let dst: &mut [f32; QK_Q2_0] = (&mut out[b * QK_Q2_0..(b + 1) * QK_Q2_0])
                    .try_into()
                    .expect("exact Q2_0 out");
                dequantize_q2_0_block(blk, dst);
            }
            Ok(())
        }
        GgmlType::Ptq1_0 => {
            ensure!(
                n.is_multiple_of(QK_PTQ1_0),
                "PTQ1_0 row width {n} is not a multiple of {QK_PTQ1_0}"
            );
            let n_blocks = n / QK_PTQ1_0;
            ensure!(
                raw.len() == n_blocks * BYTES_PTQ1_0,
                "PTQ1_0 row byte length {} != {}",
                raw.len(),
                n_blocks * BYTES_PTQ1_0
            );
            for b in 0..n_blocks {
                let blk: &[u8; BYTES_PTQ1_0] = raw[b * BYTES_PTQ1_0..(b + 1) * BYTES_PTQ1_0]
                    .try_into()
                    .expect("exact PTQ1_0 block");
                let dst: &mut [f32; QK_PTQ1_0] = (&mut out[b * QK_PTQ1_0..(b + 1) * QK_PTQ1_0])
                    .try_into()
                    .expect("exact PTQ1_0 out");
                dequantize_ptq1_0_block(blk, dst);
            }
            Ok(())
        }
        other => bail!(
            "unsupported quantization type {} (id {}) for dequantize_row_f32",
            other.name(),
            other.id()
        ),
    }
}

/// Compute the dot product between a single contiguous weight row stored in
/// `qtype` (`raw`) and an `f32` activation vector `x` using runtime-dispatched
/// SIMD (`isa`).
pub fn vec_dot_row_f32(qtype: GgmlType, raw: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    let n = x.len();
    match qtype {
        GgmlType::F32 => {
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
        GgmlType::F16 => {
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
        GgmlType::Bf16 => {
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
        GgmlType::Q8_0 => vec_dot_q8_0_f32(raw, x, isa),
        GgmlType::Q4_0 => vec_dot_q4_0_f32(raw, x, isa),
        GgmlType::Q6K => vec_dot_q6_k_f32(raw, x, isa),
        GgmlType::Q2_0 => vec_dot_q2_0_f32(raw, x, isa),
        GgmlType::Ptq1_0 => vec_dot_ptq1_0_f32(raw, x, isa),
        other => bail!(
            "unsupported quantization type {} (id {}) for vec_dot_row_f32",
            other.name(),
            other.id()
        ),
    }
}

/// Runtime-dispatched `f32` dot product across Scalar, x86_64 AVX2+FMA, and
/// aarch64 NEON. Panics if `a.len() != b.len()` in both debug and release builds.
#[inline]
pub fn dot_f32_slice(a: &[f32], b: &[f32], isa: CpuIsa) -> f32 {
    assert_eq!(
        a.len(),
        b.len(),
        "dot_f32_slice length mismatch: {} != {}",
        a.len(),
        b.len()
    );
    #[cfg(target_arch = "x86_64")]
    {
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA were checked immediately above via runtime CPUID.
            return unsafe { dot_f32_avx2_fma(a, b) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        if matches!(
            isa,
            CpuIsa::Arm64Neon | CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            // SAFETY: NEON was verified immediately above via runtime feature detection.
            return unsafe { dot_f32_neon(a, b) };
        }
    }
    let _ = isa;
    dot_f32_scalar(a, b)
}

#[inline]
fn dot_f32_scalar(a: &[f32], b: &[f32]) -> f32 {
    let mut sum = 0.0f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        sum += x * y;
    }
    sum
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn dot_f32_avx2_fma(a: &[f32], b: &[f32]) -> f32 {
    use std::arch::x86_64::*;
    let n = a.len();
    let mut acc = _mm256_setzero_ps();
    let mut i = 0usize;
    while i + 8 <= n {
        let va = _mm256_loadu_ps(a.as_ptr().add(i));
        let vb = _mm256_loadu_ps(b.as_ptr().add(i));
        acc = _mm256_fmadd_ps(va, vb, acc);
        i += 8;
    }
    let mut lanes = [0.0f32; 8];
    _mm256_storeu_ps(lanes.as_mut_ptr(), acc);
    let mut sum: f32 = lanes.iter().sum();
    while i < n {
        sum += *a.get_unchecked(i) * *b.get_unchecked(i);
        i += 1;
    }
    sum
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn dot_f32_neon(a: &[f32], b: &[f32]) -> f32 {
    use std::arch::aarch64::*;
    let n = a.len();
    let mut acc = vdupq_n_f32(0.0);
    let mut i = 0usize;
    while i + 4 <= n {
        let va = vld1q_f32(a.as_ptr().add(i));
        let vb = vld1q_f32(b.as_ptr().add(i));
        acc = vfmaq_f32(acc, va, vb);
        i += 4;
    }
    let mut sum = vaddvq_f32(acc);
    while i < n {
        sum += *a.get_unchecked(i) * *b.get_unchecked(i);
        i += 1;
    }
    sum
}

// ============================================================================
// PrismML Sylvester Walsh-Hadamard Transform & Strata Rotated KV Quantization
// Supports arbitrary widths divisible by block_size (including Bonsai 27B's
// 5120, 6144, and 17408 — lifting RustingStrata's 6144 != 5120 restriction).
// ============================================================================

/// Apply the normalized in-place Sylvester Fast Walsh-Hadamard Transform
/// (`H * x / sqrt(block_size)`) over every contiguous chunk of `block_size`
/// elements in `data`. Because `H / sqrt(N)` is symmetric and orthogonal,
/// applying it twice is the exact identity transform.
pub fn fwht_normalized_inplace(data: &mut [f32], block_size: usize) -> Result<()> {
    if block_size < 2 || !block_size.is_power_of_two() {
        bail!("FWHT block_size must be a power of two >= 2, got {block_size}");
    }
    if !data.len().is_multiple_of(block_size) {
        bail!(
            "FWHT vector length {} is not divisible by block_size {block_size}",
            data.len()
        );
    }
    let scale = 1.0f32 / (block_size as f32).sqrt();
    for chunk in data.chunks_exact_mut(block_size) {
        let mut h = 1usize;
        while h < block_size {
            let step = h * 2;
            for base in (0..block_size).step_by(step) {
                for j in 0..h {
                    let u = chunk[base + j];
                    let v = chunk[base + j + h];
                    chunk[base + j] = u + v;
                    chunk[base + j + h] = u - v;
                }
            }
            h = step;
        }
        for v in chunk.iter_mut() {
            *v *= scale;
        }
    }
    Ok(())
}

/// Apply PrismML's explicit per-channel sign vector followed by blockwise
/// normalized FWHT (`Ternary-Bonsai-2.5-27B`: `block_size = 1024`,
/// `sign_widths = [5120, 6144, 17408]`).
pub fn apply_prism_hadamard_activation(
    data: &mut [f32],
    block_size: usize,
    signs: &[i32],
) -> Result<()> {
    ensure!(
        data.len() == signs.len(),
        "Prism Hadamard sign vector width {} does not match activation width {}",
        signs.len(),
        data.len()
    );
    for (v, &s) in data.iter_mut().zip(signs.iter()) {
        if s < 0 {
            *v = -*v;
        }
    }
    fwht_normalized_inplace(data, block_size)
}

/// Permute GDN value activations from tiled `[sub_head, group, head_dim]` to
/// grouped `[group, sub_head, head_dim]` layout when `prism.hadamard.gdn_v_grouped`
/// is true (Bonsai-2.5-27B `ssm_out` width `6144 = 16 groups * 3 sub-heads * 128`,
/// matching `PrismML-Eng/llama.cpp@f702476` `src/llama-graph.cpp:1699-1706`).
pub fn permute_gdn_v_tiled_to_grouped(
    src: &[f32],
    group_count: usize,
    v_head_count: usize,
    head_dim: usize,
) -> Result<Vec<f32>> {
    ensure!(
        group_count > 0 && v_head_count.is_multiple_of(group_count),
        "v_head_count ({v_head_count}) must be a positive multiple of group_count ({group_count})"
    );
    let expected = v_head_count.saturating_mul(head_dim);
    ensure!(
        src.len() == expected,
        "GDN activation width {} does not match v_head_count ({v_head_count}) * head_dim ({head_dim})",
        src.len()
    );
    let ratio = v_head_count / group_count;
    let mut dst = vec![0.0f32; expected];
    for g in 0..group_count {
        for r in 0..ratio {
            let src_head = r * group_count + g;
            let dst_head = g * ratio + r;
            let src_off = src_head * head_dim;
            let dst_off = dst_head * head_dim;
            dst[dst_off..dst_off + head_dim].copy_from_slice(&src[src_off..src_off + head_dim]);
        }
    }
    Ok(dst)
}

/// Strata-inspired FWHT-rotated `Q4_0` KV-cache compression: applies an
/// orthonormal FWHT (`block_size`, e.g. 128 or 256) to spread channel outliers
/// uniformly before packing into 18-byte `Q4_0` blocks (3.55x smaller than FP16).
pub fn quantize_kv_rotated_q4_0(src: &[f32], block_size: usize) -> Result<Vec<u8>> {
    ensure!(
        src.len().is_multiple_of(QK_Q4_0) && src.len().is_multiple_of(block_size),
        "KV vector length {} must be divisible by both {QK_Q4_0} and block_size {block_size}",
        src.len()
    );
    let mut rotated = src.to_vec();
    fwht_normalized_inplace(&mut rotated, block_size)?;
    let n_blocks = rotated.len() / QK_Q4_0;
    let mut packed = Vec::with_capacity(n_blocks * BYTES_Q4_0);
    for b in 0..n_blocks {
        let arr: &[f32; QK_Q4_0] = rotated[b * QK_Q4_0..(b + 1) * QK_Q4_0]
            .try_into()
            .expect("exact Q4_0 chunk");
        packed.extend_from_slice(&quantize_q4_0_block(arr));
    }
    Ok(packed)
}

/// Inverse of [`quantize_kv_rotated_q4_0`]: unpacks `Q4_0` blocks and applies
/// the involutive normalized FWHT to recover approximate FP32 KV values.
pub fn dequantize_kv_rotated_q4_0(packed: &[u8], block_size: usize) -> Result<Vec<f32>> {
    ensure!(
        packed.len().is_multiple_of(BYTES_Q4_0),
        "packed Q4_0 buffer {} not divisible by {BYTES_Q4_0}",
        packed.len()
    );
    let n_blocks = packed.len() / BYTES_Q4_0;
    let mut out = vec![0.0f32; n_blocks * QK_Q4_0];
    for b in 0..n_blocks {
        let blk: &[u8; BYTES_Q4_0] = packed[b * BYTES_Q4_0..(b + 1) * BYTES_Q4_0]
            .try_into()
            .expect("exact Q4_0 block");
        let dst: &mut [f32; QK_Q4_0] = (&mut out[b * QK_Q4_0..(b + 1) * QK_Q4_0])
            .try_into()
            .expect("exact Q4_0 out chunk");
        dequantize_q4_0_block(blk, dst);
    }
    fwht_normalized_inplace(&mut out, block_size)?;
    Ok(out)
}
