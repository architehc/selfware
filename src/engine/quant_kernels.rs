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
    /// ARMv9.2+ Scalable Matrix Extension 2 (`FEAT_SME` + `FEAT_SME2`, `SMOPA` int8 outer product).
    Arm64Sme2,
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
            Self::Arm64Sme2 => "aarch64-sme2",
        }
    }
}

/// Parse a user-specified CPU SIMD tier token (e.g. from `SELFWARE_FORCE_ISA`)
/// without clamping to host hardware capabilities.
pub fn parse_requested_cpu_isa(raw: &str) -> Option<CpuIsa> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "scalar" | "portable" | "generic" => Some(CpuIsa::Scalar),
        "avx2" | "avx2-fma" | "avx2_fma" | "x86_64-avx2-fma" => Some(CpuIsa::X86Avx2Fma),
        "avx512" | "avx512-vnni" | "avx512_vnni" | "avx512vnni" | "x86_64-avx512-vnni" => {
            Some(CpuIsa::X86Avx512Vnni)
        }
        "neon" | "arm64-neon" | "aarch64-neon" => Some(CpuIsa::Arm64Neon),
        "neon-dotprod"
        | "neon_dotprod"
        | "dotprod"
        | "arm64-neon-dotprod"
        | "aarch64-neon-dotprod" => Some(CpuIsa::Arm64NeonDotProd),
        "i8mm" | "neon-i8mm" | "neon_i8mm" | "arm64-neon-i8mm" | "aarch64-neon-i8mm" => {
            Some(CpuIsa::Arm64NeonI8mm)
        }
        "sme2" | "sme" | "arm64-sme2" | "aarch64-sme2" => Some(CpuIsa::Arm64Sme2),
        _ => None,
    }
}

/// Return `true` when a CPU whose widest native tier is `host_isa` can safely
/// execute `requested`.
#[inline]
pub const fn cpu_isa_supports_tier(host_isa: CpuIsa, requested: CpuIsa) -> bool {
    match requested {
        CpuIsa::Scalar => true,
        CpuIsa::X86Avx2Fma => matches!(host_isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni),
        CpuIsa::X86Avx512Vnni => matches!(host_isa, CpuIsa::X86Avx512Vnni),
        CpuIsa::Arm64Neon => matches!(
            host_isa,
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
        ),
        CpuIsa::Arm64NeonDotProd => matches!(
            host_isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ),
        CpuIsa::Arm64NeonI8mm => matches!(host_isa, CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2),
        CpuIsa::Arm64Sme2 => matches!(host_isa, CpuIsa::Arm64Sme2),
    }
}

/// Return `true` when the running host CPU hardware natively supports `requested`.
#[inline]
pub fn host_supports_cpu_isa(requested: CpuIsa) -> bool {
    cpu_isa_supports_tier(detect_hw_cpu_isa(), requested)
}

/// Detect the widest CPU SIMD tier supported by the current host at runtime
/// (honoring valid subset `SELFWARE_FORCE_ISA` overrides for kernel dispatch).
pub fn detect_cpu_isa() -> CpuIsa {
    resolve_cpu_isa(std::env::var("SELFWARE_FORCE_ISA").ok().as_deref())
}

/// Resolve the active [`CpuIsa`], honoring an optional `SELFWARE_FORCE_ISA`
/// override (`scalar`, `avx2`, `avx512`, `neon`, `dotprod`, `i8mm`, `sme2`)
/// clamped to what the CPU can actually execute safely.
pub fn resolve_cpu_isa(force_override: Option<&str>) -> CpuIsa {
    let hw = detect_hw_cpu_isa();
    match force_override.and_then(parse_requested_cpu_isa) {
        Some(requested) if cpu_isa_supports_tier(hw, requested) => requested,
        _ => hw,
    }
}

/// Query hardware Streaming Vector Length (`SVLb`, in bytes) via non-streaming
/// `RDSVL X0, #1` (`0x04BF5820`) on ARMv9 SME2 hosts; returns `0` if SME2 is absent.
#[inline]
pub fn arm64_sme_svl_bytes() -> usize {
    #[cfg(target_arch = "aarch64")]
    {
        static SVL_BYTES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        *SVL_BYTES.get_or_init(|| {
            if !host_has_arm64_sme2_raw() {
                return 0;
            }
            // SAFETY: OS explicitly advertised FEAT_SME + FEAT_SME2 via AT_HWCAP2 / sysctl;
            // `rdsvl x0, #1` reads SVL in bytes without entering streaming mode.
            let svl: usize;
            unsafe {
                core::arch::asm!(
                    ".inst 0x04bf5820",
                    out("x0") svl,
                    options(nomem, nostack, pure)
                );
            }
            if (16..=256).contains(&svl) && svl.is_power_of_two() {
                svl
            } else {
                0
            }
        })
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        0
    }
}

/// Runtime OS feature check for ARMv9 `FEAT_SME` + `FEAT_SME2` (`SMOPA` int8 outer product)
/// paired with `neon` + `dotprod` + `i8mm` and a valid power-of-two `SVLb >= 16`.
#[inline]
pub fn host_has_arm64_sme2() -> bool {
    arm64_sme_svl_bytes() >= 16
}

#[cfg(target_arch = "aarch64")]
fn host_has_arm64_sme2_raw() -> bool {
    if !std::arch::is_aarch64_feature_detected!("neon")
        || !std::arch::is_aarch64_feature_detected!("dotprod")
        || !std::arch::is_aarch64_feature_detected!("i8mm")
    {
        return false;
    }
    #[cfg(any(target_os = "android", target_os = "linux"))]
    {
        // Linux / Android `arch/arm64/include/uapi/asm/hwcap.h`:
        // HWCAP2_SME = 1 << 23 (base FEAT_SME: rdsvl, smstart/smstop, zero {za}, ld1b, st1w),
        // HWCAP2_SME_I8I32 = 1 << 26 (int8 widening SMOPA za0.s, z.b, z.b).
        // Checking SME + SME_I8I32 (without requiring SME2) unlocks hardware SMOPA across
        // Snapdragon 8 Elite Gen 5 (SM8850), MediaTek Dimensity 9500 (MT6993), AND Tensor G6!
        const HWCAP2_SME: u64 = 1u64 << 23;
        const HWCAP2_SME_I8I32: u64 = 1u64 << 26;
        // SAFETY: `getauxval(AT_HWCAP2)` is a thread-safe libc query returning kernel hwcap bits.
        let hwcap2 = unsafe { libc::getauxval(libc::AT_HWCAP2) } as u64;
        (hwcap2 & (HWCAP2_SME | HWCAP2_SME_I8I32)) == (HWCAP2_SME | HWCAP2_SME_I8I32)
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        fn sysctl_flag(name: &std::ffi::CStr) -> bool {
            let mut val: i32 = 0;
            let mut size = std::mem::size_of::<i32>();
            // SAFETY: `sysctlbyname` writes at most `size` bytes into `val`.
            let rc = unsafe {
                libc::sysctlbyname(
                    name.as_ptr(),
                    (&mut val as *mut i32).cast(),
                    &mut size,
                    std::ptr::null_mut(),
                    0,
                )
            };
            rc == 0 && val == 1
        }
        // Apple M4/M5 advertises FEAT_SME (which mandates I8I32 SMOPA).
        sysctl_flag(c"hw.optional.arm.FEAT_SME")
    }
    #[cfg(not(any(
        target_os = "android",
        target_os = "linux",
        target_os = "macos",
        target_os = "ios"
    )))]
    {
        false
    }
}

/// Runtime CPUID check for the full AVX-512F + AVX-512BW + AVX-512VL +
/// AVX-512VNNI + FMA + F16C feature set required by Selfware's 256/512-bit AVX-512 kernels.
#[cfg(target_arch = "x86_64")]
#[inline]
pub(crate) fn host_has_avx512_vnni() -> bool {
    std::arch::is_x86_feature_detected!("avx512f")
        && std::arch::is_x86_feature_detected!("avx512bw")
        && std::arch::is_x86_feature_detected!("avx512vl")
        && std::arch::is_x86_feature_detected!("avx512vnni")
        && std::arch::is_x86_feature_detected!("fma")
        && std::arch::is_x86_feature_detected!("f16c")
}

/// Hardware F16C `vcvtph2ps` conversion for AVX-512F kernels (IEEE-754
/// bit-exact to [`f16_to_f32`] for all finite, subnormal, zero, and infinite
/// binary16 values).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,f16c")]
#[inline]
pub(crate) unsafe fn f16_to_f32_avx512(bits: u16) -> f32 {
    use std::arch::x86_64::*;
    _mm_cvtss_f32(_mm_cvtph_ps(_mm_cvtsi32_si128(i32::from(bits))))
}

/// Hardware ARMv8.2-A FP16 -> FP32 scalar conversion (`fmov` + `fcvt s, h`),
/// eliminating branching software bit-twiddling in hot AArch64 loops.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,fp16")]
#[inline]
pub(crate) unsafe fn f16_to_f32_neon_fp16(bits: u16) -> f32 {
    let out: f32;
    let bits_u32 = u32::from(bits);
    core::arch::asm!(
        "fmov {h:h}, {b:w}",
        "fcvt {out:s}, {h:h}",
        b = in(reg) bits_u32,
        h = lateout(vreg) _,
        out = lateout(vreg) out,
        options(pure, nomem, nostack, preserves_flags),
    );
    out
}

/// Hardware ARMv8.2-A FP16 -> FP32 4-lane vector conversion (`fmov` + `fcvtl v.4s, v.4h`),
/// converting all four 4-row matvec block scales in 2 instructions with zero branches or
/// cross-domain `vsetq_lane_f32` stalls.
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,fp16")]
#[inline]
pub(crate) unsafe fn f16x4_to_f32x4_neon_fp16(
    b0: u16,
    b1: u16,
    b2: u16,
    b3: u16,
) -> std::arch::aarch64::float32x4_t {
    let packed: u64 =
        u64::from(b0) | (u64::from(b1) << 16) | (u64::from(b2) << 32) | (u64::from(b3) << 48);
    let out: std::arch::aarch64::float32x4_t;
    core::arch::asm!(
        "fmov {out:d}, {bits}",
        "fcvtl {out:v}.4s, {out:v}.4h",
        bits = in(reg) packed,
        out = out(vreg) out,
        options(pure, nomem, nostack, preserves_flags),
    );
    out
}

/// Detect the widest CPU SIMD tier natively supported by the running host CPU
/// hardware, ignoring any `SELFWARE_FORCE_ISA` environment override.
pub fn detect_hw_cpu_isa() -> CpuIsa {
    #[cfg(target_arch = "x86_64")]
    {
        if host_has_avx512_vnni() {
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
        if host_has_arm64_sme2() {
            return CpuIsa::Arm64Sme2;
        }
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

    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI checked immediately above and buffer lengths validated.
            return Ok(unsafe { vec_dot_ptq1_0_f32_avx512(weights, activations, n_blocks) });
        }
    }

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

/// Unpack one 28-byte `PTQ1_0` block (128 trits) and accumulate its scaled
/// 16-wide ZMM dot product into `vtotal` against 8 preloaded activation ZMMs
/// (`x[0..128]`). Shared by both 1-row and 4-row `PTQ1_0` AVX-512 kernels so
/// single-row and 4-row paths produce bit-identical results.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
#[inline]
pub(crate) unsafe fn ptq1_0_block_accum_avx512(
    w_ptr: *const u8,
    xv: &[std::arch::x86_64::__m512; 8],
    vtotal: std::arch::x86_64::__m512,
    mask_ff_256: std::arch::x86_64::__m256i,
    mask_ff_128: std::arch::x86_64::__m128i,
    one_i32_512: std::arch::x86_64::__m512i,
) -> std::arch::x86_64::__m512 {
    use std::arch::x86_64::*;

    // Stage 1: 16 bytes -> 5 planes of 16 trits (elements 0..80 -> xv[0..5]).
    let mut v16 = _mm256_cvtepu8_epi16(_mm_loadu_si128(w_ptr as *const __m128i));

    let prod0 = _mm256_add_epi16(v16, _mm256_add_epi16(v16, v16));
    let t0 = _mm512_sub_epi32(
        _mm512_cvtepu16_epi32(_mm256_srli_epi16::<8>(prod0)),
        one_i32_512,
    );
    let mut acc0 = _mm512_mul_ps(_mm512_cvtepi32_ps(t0), xv[0]);
    v16 = _mm256_and_si256(prod0, mask_ff_256);

    let prod1 = _mm256_add_epi16(v16, _mm256_add_epi16(v16, v16));
    let t1 = _mm512_sub_epi32(
        _mm512_cvtepu16_epi32(_mm256_srli_epi16::<8>(prod1)),
        one_i32_512,
    );
    let mut acc1 = _mm512_mul_ps(_mm512_cvtepi32_ps(t1), xv[1]);
    v16 = _mm256_and_si256(prod1, mask_ff_256);

    let prod2 = _mm256_add_epi16(v16, _mm256_add_epi16(v16, v16));
    let t2 = _mm512_sub_epi32(
        _mm512_cvtepu16_epi32(_mm256_srli_epi16::<8>(prod2)),
        one_i32_512,
    );
    acc0 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(t2), xv[2], acc0);
    v16 = _mm256_and_si256(prod2, mask_ff_256);

    let prod3 = _mm256_add_epi16(v16, _mm256_add_epi16(v16, v16));
    let t3 = _mm512_sub_epi32(
        _mm512_cvtepu16_epi32(_mm256_srli_epi16::<8>(prod3)),
        one_i32_512,
    );
    acc1 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(t3), xv[3], acc1);
    v16 = _mm256_and_si256(prod3, mask_ff_256);

    let prod4 = _mm256_add_epi16(v16, _mm256_add_epi16(v16, v16));
    let t4 = _mm512_sub_epi32(
        _mm512_cvtepu16_epi32(_mm256_srli_epi16::<8>(prod4)),
        one_i32_512,
    );
    acc0 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(t4), xv[4], acc0);

    // Stage 2: 8 bytes -> 5 planes of 8 trits (elements 80..120 -> xv[5..7] + low half of xv[7]).
    let mut v8 = _mm_cvtepu8_epi16(_mm_loadl_epi64(w_ptr.add(16) as *const __m128i));

    let p0 = _mm_add_epi16(v8, _mm_add_epi16(v8, v8));
    let s0 = _mm_srli_epi16::<8>(p0);
    v8 = _mm_and_si128(p0, mask_ff_128);
    let p1 = _mm_add_epi16(v8, _mm_add_epi16(v8, v8));
    let s1 = _mm_srli_epi16::<8>(p1);
    v8 = _mm_and_si128(p1, mask_ff_128);
    let s01 = _mm512_sub_epi32(_mm512_cvtepu16_epi32(_mm256_set_m128i(s1, s0)), one_i32_512);
    acc1 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(s01), xv[5], acc1);

    let p2 = _mm_add_epi16(v8, _mm_add_epi16(v8, v8));
    let s2 = _mm_srli_epi16::<8>(p2);
    v8 = _mm_and_si128(p2, mask_ff_128);
    let p3 = _mm_add_epi16(v8, _mm_add_epi16(v8, v8));
    let s3 = _mm_srli_epi16::<8>(p3);
    v8 = _mm_and_si128(p3, mask_ff_128);
    let s23 = _mm512_sub_epi32(_mm512_cvtepu16_epi32(_mm256_set_m128i(s3, s2)), one_i32_512);
    acc0 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(s23), xv[6], acc0);

    // Stage 2 plane 4 (8 trits) + Stage 3 (2 bytes -> 4 planes of 2 trits = 8 trits) -> xv[7].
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
    let s4_tail = _mm512_sub_epi32(
        _mm512_cvtepu16_epi32(_mm256_set_m128i(t_tail, s4)),
        one_i32_512,
    );
    acc1 = _mm512_fmadd_ps(_mm512_cvtepi32_ps(s4_tail), xv[7], acc1);

    let d = f16_to_f32_avx512(u16::from_le_bytes([*w_ptr.add(26), *w_ptr.add(27)]));
    _mm512_fmadd_ps(_mm512_set1_ps(d), _mm512_add_ps(acc0, acc1), vtotal)
}

/// Fused 512-bit AVX-512F+BW `PTQ1_0` × `f32` dot product (8 contiguous ZMM
/// loads per 128-weight block, zero temporary stack dequantization buffers).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
pub(crate) unsafe fn vec_dot_ptq1_0_f32_avx512(
    weights: &[u8],
    activations: &[f32],
    n_blocks: usize,
) -> f32 {
    use std::arch::x86_64::*;
    let mut vtotal = _mm512_setzero_ps();
    let mut w_ptr = weights.as_ptr();
    let mut x_ptr = activations.as_ptr();
    let mask_ff_256 = _mm256_set1_epi16(0x00ff);
    let mask_ff_128 = _mm_set1_epi16(0x00ff);
    let one_i32_512 = _mm512_set1_epi32(1);

    for b in 0..n_blocks {
        if b + 2 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_ptr.add(2 * BYTES_PTQ1_0) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(x_ptr.add(2 * QK_PTQ1_0) as *const i8);
        }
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
        vtotal =
            ptq1_0_block_accum_avx512(w_ptr, &xv, vtotal, mask_ff_256, mask_ff_128, one_i32_512);
        w_ptr = w_ptr.add(BYTES_PTQ1_0);
        x_ptr = x_ptr.add(QK_PTQ1_0);
    }
    _mm512_reduce_add_ps(vtotal)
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
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI checked immediately above and buffer lengths validated.
            return Ok(unsafe { vec_dot_q8_0_f32_avx512(weights, activations, n_blocks) });
        }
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
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
        {
            if std::arch::is_aarch64_feature_detected!("fp16") {
                // SAFETY: NEON + FP16 detected above; buffer lengths validated.
                return Ok(unsafe { vec_dot_q8_0_f32_neon_fp16(weights, activations, n_blocks) });
            }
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

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,fp16")]
unsafe fn vec_dot_q8_0_f32_neon_fp16(weights: &[u8], activations: &[f32], n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut total = 0.0f32;
    let mut w_ptr = weights.as_ptr();
    let mut a_ptr = activations.as_ptr();
    for _ in 0..n_blocks {
        let d = f16_to_f32_neon_fp16(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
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

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,fma,f16c")]
unsafe fn vec_dot_q8_0_f32_avx512(weights: &[u8], activations: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut vtotal = _mm512_setzero_ps();
    let mut w_ptr = weights.as_ptr();
    let mut a_ptr = activations.as_ptr();
    for b in 0..n_blocks {
        if b + 4 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_ptr.add(4 * BYTES_Q8_0) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(a_ptr.add(4 * QK_Q8_0) as *const i8);
        }
        let d = f16_to_f32_avx512(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let qs = w_ptr.add(2);
        let q0 = _mm512_cvtepi32_ps(_mm512_cvtepi8_epi32(_mm_loadu_si128(qs as *const __m128i)));
        let q1 = _mm512_cvtepi32_ps(_mm512_cvtepi8_epi32(_mm_loadu_si128(
            qs.add(16) as *const __m128i
        )));
        let block_vec = _mm512_fmadd_ps(
            q1,
            _mm512_loadu_ps(a_ptr.add(16)),
            _mm512_mul_ps(q0, _mm512_loadu_ps(a_ptr)),
        );
        vtotal = _mm512_fmadd_ps(_mm512_set1_ps(d), block_vec, vtotal);

        w_ptr = w_ptr.add(BYTES_Q8_0);
        a_ptr = a_ptr.add(QK_Q8_0);
    }
    _mm512_reduce_add_ps(vtotal)
}

/// Dot product between a packed `Q4_0` row (`n_blocks * 18` bytes) and an
/// `f32` vector `x` (`n_blocks * 32` elements) using runtime-dispatched fused
/// SIMD (`isa`) with zero intermediate dequantization buffer.
pub fn vec_dot_q4_0_f32(q4_bytes: &[u8], x: &[f32], isa: CpuIsa) -> Result<f32> {
    ensure!(
        q4_bytes.len().is_multiple_of(BYTES_Q4_0),
        "Q4_0 weight buffer length {} is not a multiple of {BYTES_Q4_0}",
        q4_bytes.len()
    );
    let n_blocks = q4_bytes.len() / BYTES_Q4_0;
    ensure!(
        x.len() == n_blocks * QK_Q4_0,
        "activation length {} does not match {} Q4_0 blocks ({})",
        x.len(),
        n_blocks,
        n_blocks * QK_Q4_0
    );
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni
            && std::arch::is_x86_feature_detected!("avx512f")
            && std::arch::is_x86_feature_detected!("f16c")
        {
            // SAFETY: AVX-512F and F16C checked immediately above and buffer lengths validated.
            return Ok(unsafe { vec_dot_q4_0_f32_avx512(q4_bytes, x, n_blocks) });
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA checked immediately above and buffer lengths validated.
            return Ok(unsafe { vec_dot_q4_0_f32_avx2_fma(q4_bytes, x, n_blocks) });
        }
    }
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
            // SAFETY: NEON checked immediately above and buffer lengths validated.
            return Ok(unsafe { vec_dot_q4_0_f32_neon(q4_bytes, x, n_blocks) });
        }
    }
    let _ = isa;
    Ok(vec_dot_q4_0_f32_scalar(q4_bytes, x, n_blocks))
}

#[inline]
fn vec_dot_q4_0_f32_scalar(q4_bytes: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    for b in 0..n_blocks {
        let blk = &q4_bytes[b * BYTES_Q4_0..(b + 1) * BYTES_Q4_0];
        let act = &x[b * QK_Q4_0..(b + 1) * QK_Q4_0];
        let d = f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let mut block_sum = 0.0f32;
        for j in 0..16 {
            let byte = blk[2 + j];
            let lo = ((byte & 0x0f) as i32 - 8) as f32;
            let hi = ((byte >> 4) as i32 - 8) as f32;
            block_sum += lo * act[j] + hi * act[j + 16];
        }
        total += block_sum * d;
    }
    total
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_dot_q4_0_f32_neon(q4_bytes: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::aarch64::*;
    let mut vtotal = vdupq_n_f32(0.0);
    let mask_0f = vdupq_n_u8(0x0f);
    let eight_s8 = vdupq_n_s8(8);
    let mut w_ptr = q4_bytes.as_ptr();
    let mut a_ptr = x.as_ptr();
    for _ in 0..n_blocks {
        let d = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw = vld1q_u8(w_ptr.add(2));
        let lo_s8 = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask_0f)), eight_s8);
        let hi_s8 = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight_s8);

        let lo_01 = vmovl_s8(vget_low_s8(lo_s8));
        let lo_23 = vmovl_s8(vget_high_s8(lo_s8));
        let hi_01 = vmovl_s8(vget_low_s8(hi_s8));
        let hi_23 = vmovl_s8(vget_high_s8(hi_s8));

        let f0 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(lo_01)));
        let f1 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(lo_01)));
        let f2 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(lo_23)));
        let f3 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(lo_23)));
        let f4 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(hi_01)));
        let f5 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(hi_01)));
        let f6 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(hi_23)));
        let f7 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(hi_23)));

        let mut acc0 = vmulq_f32(f0, vld1q_f32(a_ptr));
        let mut acc1 = vmulq_f32(f1, vld1q_f32(a_ptr.add(4)));
        let mut acc2 = vmulq_f32(f2, vld1q_f32(a_ptr.add(8)));
        let mut acc3 = vmulq_f32(f3, vld1q_f32(a_ptr.add(12)));
        acc0 = vfmaq_f32(acc0, f4, vld1q_f32(a_ptr.add(16)));
        acc1 = vfmaq_f32(acc1, f5, vld1q_f32(a_ptr.add(20)));
        acc2 = vfmaq_f32(acc2, f6, vld1q_f32(a_ptr.add(24)));
        acc3 = vfmaq_f32(acc3, f7, vld1q_f32(a_ptr.add(28)));

        let sum_vec = vaddq_f32(vaddq_f32(acc0, acc1), vaddq_f32(acc2, acc3));
        vtotal = vfmaq_f32(vtotal, sum_vec, vdupq_n_f32(d));

        w_ptr = w_ptr.add(BYTES_Q4_0);
        a_ptr = a_ptr.add(QK_Q4_0);
    }
    vaddvq_f32(vtotal)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn vec_dot_q4_0_f32_avx2_fma(q4_bytes: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut vtotal = _mm256_setzero_ps();
    let mask0f_128 = _mm_set1_epi8(0x0f);
    let eight_128 = _mm_set1_epi8(8);
    let mut w_ptr = q4_bytes.as_ptr();
    let mut a_ptr = x.as_ptr();
    for _ in 0..n_blocks {
        let d = f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw128 = _mm_loadu_si128(w_ptr.add(2) as *const __m128i);
        let lo_s8 = _mm_sub_epi8(_mm_and_si128(raw128, mask0f_128), eight_128);
        let hi_s8 = _mm_sub_epi8(
            _mm_and_si128(_mm_srli_epi16::<4>(raw128), mask0f_128),
            eight_128,
        );
        let q0 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(lo_s8));
        let q1 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_srli_si128::<8>(lo_s8)));
        let q2 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(hi_s8));
        let q3 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_srli_si128::<8>(hi_s8)));

        let mut acc0 = _mm256_mul_ps(q0, _mm256_loadu_ps(a_ptr));
        let mut acc1 = _mm256_mul_ps(q1, _mm256_loadu_ps(a_ptr.add(8)));
        acc0 = _mm256_fmadd_ps(q2, _mm256_loadu_ps(a_ptr.add(16)), acc0);
        acc1 = _mm256_fmadd_ps(q3, _mm256_loadu_ps(a_ptr.add(24)), acc1);
        vtotal = _mm256_fmadd_ps(_mm256_set1_ps(d), _mm256_add_ps(acc0, acc1), vtotal);

        w_ptr = w_ptr.add(BYTES_Q4_0);
        a_ptr = a_ptr.add(QK_Q4_0);
    }
    let hi128 = _mm256_extractf128_ps::<1>(vtotal);
    let lo128 = _mm256_castps256_ps128(vtotal);
    let s4 = _mm_add_ps(lo128, hi128);
    let s2 = _mm_add_ps(s4, _mm_movehl_ps(s4, s4));
    _mm_cvtss_f32(_mm_add_ss(s2, _mm_shuffle_ps::<0x55>(s2, s2)))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,f16c")]
unsafe fn vec_dot_q4_0_f32_avx512(q4_bytes: &[u8], x: &[f32], n_blocks: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut vtotal = _mm512_setzero_ps();
    let mut w_ptr = q4_bytes.as_ptr();
    let mut a_ptr = x.as_ptr();
    let mask0f_128 = _mm_set1_epi8(0x0f);
    let eight512 = _mm512_set1_epi32(8);

    for b in 0..n_blocks {
        if b + 4 < n_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_ptr.add(4 * BYTES_Q4_0) as *const i8);
            _mm_prefetch::<_MM_HINT_T0>(a_ptr.add(4 * QK_Q4_0) as *const i8);
        }
        let d = f16_to_f32_avx512(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)]));
        let raw128 = _mm_loadu_si128(w_ptr.add(2) as *const __m128i);
        let lo128 = _mm_and_si128(raw128, mask0f_128);
        let hi128 = _mm_and_si128(_mm_srli_epi16::<4>(raw128), mask0f_128);
        let q0 = _mm512_cvtepi32_ps(_mm512_sub_epi32(_mm512_cvtepu8_epi32(lo128), eight512));
        let q1 = _mm512_cvtepi32_ps(_mm512_sub_epi32(_mm512_cvtepu8_epi32(hi128), eight512));
        let block_vec = _mm512_fmadd_ps(
            q1,
            _mm512_loadu_ps(a_ptr.add(16)),
            _mm512_mul_ps(q0, _mm512_loadu_ps(a_ptr)),
        );
        vtotal = _mm512_fmadd_ps(_mm512_set1_ps(d), block_vec, vtotal);

        w_ptr = w_ptr.add(BYTES_Q4_0);
        a_ptr = a_ptr.add(QK_Q4_0);
    }
    _mm512_reduce_add_ps(vtotal)
}

/// Fused scaled accumulation `out[i] += weight * dequant(q4_bytes)[i]` for
/// `i in 0..out.len()` directly from packed `Q4_0` blocks with zero temporary
/// dequantization buffer and fused `weight * d` scaling.
///
/// Permits `out.len() <= (q4_bytes.len() / BYTES_Q4_0) * QK_Q4_0` so padded
/// non-32-multiple head dimensions are handled cleanly without extra copies.
pub fn axpy_q4_0_f32(q4_bytes: &[u8], weight: f32, out: &mut [f32], isa: CpuIsa) -> Result<()> {
    ensure!(
        q4_bytes.len().is_multiple_of(BYTES_Q4_0),
        "Q4_0 buffer length {} is not a multiple of {BYTES_Q4_0}",
        q4_bytes.len()
    );
    let n_blocks = q4_bytes.len() / BYTES_Q4_0;
    let capacity = n_blocks * QK_Q4_0;
    ensure!(
        out.len() <= capacity,
        "axpy_q4_0_f32 output length {} exceeds {} Q4_0 block capacity ({capacity})",
        out.len(),
        n_blocks
    );
    if out.is_empty() || weight == 0.0 {
        return Ok(());
    }

    let full_blocks = out.len() / QK_Q4_0;
    let tail_offset = full_blocks * QK_Q4_0;
    let tail_len = out.len() - tail_offset;

    if full_blocks > 0 {
        axpy_q4_0_f32_full_blocks(q4_bytes, weight, out, full_blocks, isa);
    }

    if tail_len > 0 {
        let blk = &q4_bytes[full_blocks * BYTES_Q4_0..(full_blocks + 1) * BYTES_Q4_0];
        let wd = weight * f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        let lo_end = tail_len.min(16);
        for j in 0..lo_end {
            let q = ((blk[2 + j] & 0x0f) as i32 - 8) as f32;
            out[tail_offset + j] += wd * q;
        }
        if tail_len > 16 {
            for j in 0..(tail_len - 16) {
                let q = ((blk[2 + j] >> 4) as i32 - 8) as f32;
                out[tail_offset + 16 + j] += wd * q;
            }
        }
    }
    Ok(())
}

#[inline]
fn axpy_q4_0_f32_full_blocks(
    q4_bytes: &[u8],
    weight: f32,
    out: &mut [f32],
    full_blocks: usize,
    isa: CpuIsa,
) {
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni
            && std::arch::is_x86_feature_detected!("avx512f")
            && std::arch::is_x86_feature_detected!("f16c")
        {
            // SAFETY: AVX-512F and F16C checked immediately above and `full_blocks` bounds verified.
            unsafe { axpy_q4_0_f32_avx512(q4_bytes, weight, out, full_blocks) };
            return;
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA checked immediately above and `full_blocks` bounds verified.
            unsafe { axpy_q4_0_f32_avx2_fma(q4_bytes, weight, out, full_blocks) };
            return;
        }
    }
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
            // SAFETY: NEON checked immediately above and `full_blocks` bounds verified.
            unsafe { axpy_q4_0_f32_neon(q4_bytes, weight, out, full_blocks) };
            return;
        }
    }
    let _ = isa;
    axpy_q4_0_f32_scalar(q4_bytes, weight, out, full_blocks);
}

#[inline]
fn axpy_q4_0_f32_scalar(q4_bytes: &[u8], weight: f32, out: &mut [f32], full_blocks: usize) {
    for b in 0..full_blocks {
        let blk = &q4_bytes[b * BYTES_Q4_0..(b + 1) * BYTES_Q4_0];
        let dst = &mut out[b * QK_Q4_0..(b + 1) * QK_Q4_0];
        let wd = weight * f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        for j in 0..16 {
            let byte = blk[2 + j];
            let lo = ((byte & 0x0f) as i32 - 8) as f32;
            let hi = ((byte >> 4) as i32 - 8) as f32;
            dst[j] += wd * lo;
            dst[j + 16] += wd * hi;
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn axpy_q4_0_f32_neon(q4_bytes: &[u8], weight: f32, out: &mut [f32], full_blocks: usize) {
    use std::arch::aarch64::*;
    let mask_0f = vdupq_n_u8(0x0f);
    let eight_s8 = vdupq_n_s8(8);
    let mut w_ptr = q4_bytes.as_ptr();
    let mut o_ptr = out.as_mut_ptr();
    for _ in 0..full_blocks {
        let wd = vdupq_n_f32(weight * f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)])));
        let raw = vld1q_u8(w_ptr.add(2));
        let lo_s8 = vsubq_s8(vreinterpretq_s8_u8(vandq_u8(raw, mask_0f)), eight_s8);
        let hi_s8 = vsubq_s8(vreinterpretq_s8_u8(vshrq_n_u8::<4>(raw)), eight_s8);

        let lo_01 = vmovl_s8(vget_low_s8(lo_s8));
        let lo_23 = vmovl_s8(vget_high_s8(lo_s8));
        let hi_01 = vmovl_s8(vget_low_s8(hi_s8));
        let hi_23 = vmovl_s8(vget_high_s8(hi_s8));

        let f0 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(lo_01)));
        let f1 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(lo_01)));
        let f2 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(lo_23)));
        let f3 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(lo_23)));
        let f4 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(hi_01)));
        let f5 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(hi_01)));
        let f6 = vcvtq_f32_s32(vmovl_s16(vget_low_s16(hi_23)));
        let f7 = vcvtq_f32_s32(vmovl_s16(vget_high_s16(hi_23)));

        vst1q_f32(o_ptr, vfmaq_f32(vld1q_f32(o_ptr), f0, wd));
        vst1q_f32(o_ptr.add(4), vfmaq_f32(vld1q_f32(o_ptr.add(4)), f1, wd));
        vst1q_f32(o_ptr.add(8), vfmaq_f32(vld1q_f32(o_ptr.add(8)), f2, wd));
        vst1q_f32(o_ptr.add(12), vfmaq_f32(vld1q_f32(o_ptr.add(12)), f3, wd));
        vst1q_f32(o_ptr.add(16), vfmaq_f32(vld1q_f32(o_ptr.add(16)), f4, wd));
        vst1q_f32(o_ptr.add(20), vfmaq_f32(vld1q_f32(o_ptr.add(20)), f5, wd));
        vst1q_f32(o_ptr.add(24), vfmaq_f32(vld1q_f32(o_ptr.add(24)), f6, wd));
        vst1q_f32(o_ptr.add(28), vfmaq_f32(vld1q_f32(o_ptr.add(28)), f7, wd));

        w_ptr = w_ptr.add(BYTES_Q4_0);
        o_ptr = o_ptr.add(QK_Q4_0);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn axpy_q4_0_f32_avx2_fma(
    q4_bytes: &[u8],
    weight: f32,
    out: &mut [f32],
    full_blocks: usize,
) {
    use std::arch::x86_64::*;
    let mask0f_128 = _mm_set1_epi8(0x0f);
    let eight_128 = _mm_set1_epi8(8);
    let mut w_ptr = q4_bytes.as_ptr();
    let mut o_ptr = out.as_mut_ptr();
    for _ in 0..full_blocks {
        let wd = _mm256_set1_ps(weight * f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)])));
        let raw128 = _mm_loadu_si128(w_ptr.add(2) as *const __m128i);
        let lo_s8 = _mm_sub_epi8(_mm_and_si128(raw128, mask0f_128), eight_128);
        let hi_s8 = _mm_sub_epi8(
            _mm_and_si128(_mm_srli_epi16::<4>(raw128), mask0f_128),
            eight_128,
        );
        let q0 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(lo_s8));
        let q1 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_srli_si128::<8>(lo_s8)));
        let q2 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(hi_s8));
        let q3 = _mm256_cvtepi32_ps(_mm256_cvtepi8_epi32(_mm_srli_si128::<8>(hi_s8)));

        _mm256_storeu_ps(o_ptr, _mm256_fmadd_ps(q0, wd, _mm256_loadu_ps(o_ptr)));
        _mm256_storeu_ps(
            o_ptr.add(8),
            _mm256_fmadd_ps(q1, wd, _mm256_loadu_ps(o_ptr.add(8))),
        );
        _mm256_storeu_ps(
            o_ptr.add(16),
            _mm256_fmadd_ps(q2, wd, _mm256_loadu_ps(o_ptr.add(16))),
        );
        _mm256_storeu_ps(
            o_ptr.add(24),
            _mm256_fmadd_ps(q3, wd, _mm256_loadu_ps(o_ptr.add(24))),
        );

        w_ptr = w_ptr.add(BYTES_Q4_0);
        o_ptr = o_ptr.add(QK_Q4_0);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,f16c")]
unsafe fn axpy_q4_0_f32_avx512(q4_bytes: &[u8], weight: f32, out: &mut [f32], full_blocks: usize) {
    use std::arch::x86_64::*;
    let mask0f_128 = _mm_set1_epi8(0x0f);
    let eight512 = _mm512_set1_epi32(8);
    let mut w_ptr = q4_bytes.as_ptr();
    let mut o_ptr = out.as_mut_ptr();
    for b in 0..full_blocks {
        if b + 4 < full_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_ptr.add(4 * BYTES_Q4_0) as *const i8);
        }
        let wd =
            _mm512_set1_ps(weight * f16_to_f32_avx512(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)])));
        let raw128 = _mm_loadu_si128(w_ptr.add(2) as *const __m128i);
        let lo128 = _mm_and_si128(raw128, mask0f_128);
        let hi128 = _mm_and_si128(_mm_srli_epi16::<4>(raw128), mask0f_128);
        let q0 = _mm512_cvtepi32_ps(_mm512_sub_epi32(_mm512_cvtepu8_epi32(lo128), eight512));
        let q1 = _mm512_cvtepi32_ps(_mm512_sub_epi32(_mm512_cvtepu8_epi32(hi128), eight512));

        _mm512_storeu_ps(o_ptr, _mm512_fmadd_ps(q0, wd, _mm512_loadu_ps(o_ptr)));
        _mm512_storeu_ps(
            o_ptr.add(16),
            _mm512_fmadd_ps(q1, wd, _mm512_loadu_ps(o_ptr.add(16))),
        );

        w_ptr = w_ptr.add(BYTES_Q4_0);
        o_ptr = o_ptr.add(QK_Q4_0);
    }
}

/// Fused scaled accumulation `out[i] += weight * dequant(q8_bytes)[i]` for
/// `i in 0..out.len()` directly from packed `Q8_0` blocks with zero temporary
/// dequantization buffer and fused `weight * d` scaling.
///
/// Permits `out.len() <= (q8_bytes.len() / BYTES_Q8_0) * QK_Q8_0` so padded
/// non-32-multiple head dimensions are handled cleanly without extra copies.
pub fn axpy_q8_0_f32(q8_bytes: &[u8], weight: f32, out: &mut [f32], isa: CpuIsa) -> Result<()> {
    ensure!(
        q8_bytes.len().is_multiple_of(BYTES_Q8_0),
        "Q8_0 buffer length {} is not a multiple of {BYTES_Q8_0}",
        q8_bytes.len()
    );
    let n_blocks = q8_bytes.len() / BYTES_Q8_0;
    let capacity = n_blocks * QK_Q8_0;
    ensure!(
        out.len() <= capacity,
        "axpy_q8_0_f32 output length {} exceeds {} Q8_0 block capacity ({capacity})",
        out.len(),
        n_blocks
    );
    if out.is_empty() || weight == 0.0 {
        return Ok(());
    }

    let full_blocks = out.len() / QK_Q8_0;
    let tail_offset = full_blocks * QK_Q8_0;
    let tail_len = out.len() - tail_offset;

    if full_blocks > 0 {
        axpy_q8_0_f32_full_blocks(q8_bytes, weight, out, full_blocks, isa);
    }

    if tail_len > 0 {
        let blk = &q8_bytes[full_blocks * BYTES_Q8_0..(full_blocks + 1) * BYTES_Q8_0];
        let wd = weight * f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        for i in 0..tail_len {
            out[tail_offset + i] += wd * f32::from(blk[2 + i] as i8);
        }
    }
    Ok(())
}

#[inline]
fn axpy_q8_0_f32_full_blocks(
    q8_bytes: &[u8],
    weight: f32,
    out: &mut [f32],
    full_blocks: usize,
    isa: CpuIsa,
) {
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni
            && std::arch::is_x86_feature_detected!("avx512f")
            && std::arch::is_x86_feature_detected!("f16c")
        {
            // SAFETY: AVX-512F and F16C checked immediately above and `full_blocks` bounds verified.
            unsafe { axpy_q8_0_f32_avx512(q8_bytes, weight, out, full_blocks) };
            return;
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA checked immediately above and `full_blocks` bounds verified.
            unsafe { axpy_q8_0_f32_avx2_fma(q8_bytes, weight, out, full_blocks) };
            return;
        }
    }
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
            if std::arch::is_aarch64_feature_detected!("fp16") {
                // SAFETY: NEON + FP16 detected above and `full_blocks` bounds verified.
                unsafe { axpy_q8_0_f32_neon_fp16(q8_bytes, weight, out, full_blocks) };
                return;
            }
            // SAFETY: NEON checked immediately above and `full_blocks` bounds verified.
            unsafe { axpy_q8_0_f32_neon(q8_bytes, weight, out, full_blocks) };
            return;
        }
    }
    let _ = isa;
    axpy_q8_0_f32_scalar(q8_bytes, weight, out, full_blocks);
}

#[inline]
fn axpy_q8_0_f32_scalar(q8_bytes: &[u8], weight: f32, out: &mut [f32], full_blocks: usize) {
    for b in 0..full_blocks {
        let blk = &q8_bytes[b * BYTES_Q8_0..(b + 1) * BYTES_Q8_0];
        let dst = &mut out[b * QK_Q8_0..(b + 1) * QK_Q8_0];
        let wd = weight * f16_to_f32(u16::from_le_bytes([blk[0], blk[1]]));
        for (o, &q) in dst.iter_mut().zip(blk[2..].iter()) {
            *o += wd * f32::from(q as i8);
        }
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn axpy_q8_0_f32_neon(q8_bytes: &[u8], weight: f32, out: &mut [f32], full_blocks: usize) {
    use std::arch::aarch64::*;
    let mut w_ptr = q8_bytes.as_ptr();
    let mut o_ptr = out.as_mut_ptr();
    for _ in 0..full_blocks {
        let wd = vdupq_n_f32(weight * f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)])));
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

        vst1q_f32(o_ptr, vfmaq_f32(vld1q_f32(o_ptr), f0, wd));
        vst1q_f32(o_ptr.add(4), vfmaq_f32(vld1q_f32(o_ptr.add(4)), f1, wd));
        vst1q_f32(o_ptr.add(8), vfmaq_f32(vld1q_f32(o_ptr.add(8)), f2, wd));
        vst1q_f32(o_ptr.add(12), vfmaq_f32(vld1q_f32(o_ptr.add(12)), f3, wd));
        vst1q_f32(o_ptr.add(16), vfmaq_f32(vld1q_f32(o_ptr.add(16)), f4, wd));
        vst1q_f32(o_ptr.add(20), vfmaq_f32(vld1q_f32(o_ptr.add(20)), f5, wd));
        vst1q_f32(o_ptr.add(24), vfmaq_f32(vld1q_f32(o_ptr.add(24)), f6, wd));
        vst1q_f32(o_ptr.add(28), vfmaq_f32(vld1q_f32(o_ptr.add(28)), f7, wd));

        w_ptr = w_ptr.add(BYTES_Q8_0);
        o_ptr = o_ptr.add(QK_Q8_0);
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,fp16")]
unsafe fn axpy_q8_0_f32_neon_fp16(
    q8_bytes: &[u8],
    weight: f32,
    out: &mut [f32],
    full_blocks: usize,
) {
    use std::arch::aarch64::*;
    let mut w_ptr = q8_bytes.as_ptr();
    let mut o_ptr = out.as_mut_ptr();
    for _ in 0..full_blocks {
        let wd =
            vdupq_n_f32(weight * f16_to_f32_neon_fp16(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)])));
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

        vst1q_f32(o_ptr, vfmaq_f32(vld1q_f32(o_ptr), f0, wd));
        vst1q_f32(o_ptr.add(4), vfmaq_f32(vld1q_f32(o_ptr.add(4)), f1, wd));
        vst1q_f32(o_ptr.add(8), vfmaq_f32(vld1q_f32(o_ptr.add(8)), f2, wd));
        vst1q_f32(o_ptr.add(12), vfmaq_f32(vld1q_f32(o_ptr.add(12)), f3, wd));
        vst1q_f32(o_ptr.add(16), vfmaq_f32(vld1q_f32(o_ptr.add(16)), f4, wd));
        vst1q_f32(o_ptr.add(20), vfmaq_f32(vld1q_f32(o_ptr.add(20)), f5, wd));
        vst1q_f32(o_ptr.add(24), vfmaq_f32(vld1q_f32(o_ptr.add(24)), f6, wd));
        vst1q_f32(o_ptr.add(28), vfmaq_f32(vld1q_f32(o_ptr.add(28)), f7, wd));

        w_ptr = w_ptr.add(BYTES_Q8_0);
        o_ptr = o_ptr.add(QK_Q8_0);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn axpy_q8_0_f32_avx2_fma(
    q8_bytes: &[u8],
    weight: f32,
    out: &mut [f32],
    full_blocks: usize,
) {
    use std::arch::x86_64::*;
    let mut w_ptr = q8_bytes.as_ptr();
    let mut o_ptr = out.as_mut_ptr();
    for _ in 0..full_blocks {
        let wd = _mm256_set1_ps(weight * f16_to_f32(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)])));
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

        _mm256_storeu_ps(o_ptr, _mm256_fmadd_ps(q0, wd, _mm256_loadu_ps(o_ptr)));
        _mm256_storeu_ps(
            o_ptr.add(8),
            _mm256_fmadd_ps(q1, wd, _mm256_loadu_ps(o_ptr.add(8))),
        );
        _mm256_storeu_ps(
            o_ptr.add(16),
            _mm256_fmadd_ps(q2, wd, _mm256_loadu_ps(o_ptr.add(16))),
        );
        _mm256_storeu_ps(
            o_ptr.add(24),
            _mm256_fmadd_ps(q3, wd, _mm256_loadu_ps(o_ptr.add(24))),
        );

        w_ptr = w_ptr.add(BYTES_Q8_0);
        o_ptr = o_ptr.add(QK_Q8_0);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f,f16c")]
unsafe fn axpy_q8_0_f32_avx512(q8_bytes: &[u8], weight: f32, out: &mut [f32], full_blocks: usize) {
    use std::arch::x86_64::*;
    let mut w_ptr = q8_bytes.as_ptr();
    let mut o_ptr = out.as_mut_ptr();
    for b in 0..full_blocks {
        if b + 4 < full_blocks {
            _mm_prefetch::<_MM_HINT_T0>(w_ptr.add(4 * BYTES_Q8_0) as *const i8);
        }
        let wd =
            _mm512_set1_ps(weight * f16_to_f32_avx512(u16::from_le_bytes([*w_ptr, *w_ptr.add(1)])));
        let qs = w_ptr.add(2);
        let q0 = _mm512_cvtepi32_ps(_mm512_cvtepi8_epi32(_mm_loadu_si128(qs as *const __m128i)));
        let q1 = _mm512_cvtepi32_ps(_mm512_cvtepi8_epi32(_mm_loadu_si128(
            qs.add(16) as *const __m128i
        )));

        _mm512_storeu_ps(o_ptr, _mm512_fmadd_ps(q0, wd, _mm512_loadu_ps(o_ptr)));
        _mm512_storeu_ps(
            o_ptr.add(16),
            _mm512_fmadd_ps(q1, wd, _mm512_loadu_ps(o_ptr.add(16))),
        );

        w_ptr = w_ptr.add(BYTES_Q8_0);
        o_ptr = o_ptr.add(QK_Q8_0);
    }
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
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI checked immediately above and buffer lengths validated.
            return Ok(unsafe { vec_dot_q6_k_f32_avx512(weights, activations, n_blocks) });
        }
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
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn vec_dot_q6_k_f32_avx512(weights: &[u8], activations: &[f32], n_blocks: usize) -> f32 {
    let mut total = 0.0f32;
    let mut deq = [0.0f32; QK_Q6_K];
    for b in 0..n_blocks {
        let block: &[u8; BYTES_Q6_K] = weights
            .get_unchecked(b * BYTES_Q6_K..(b + 1) * BYTES_Q6_K)
            .try_into()
            .expect("exact Q6_K block slice");
        let act = activations.get_unchecked(b * QK_Q6_K..(b + 1) * QK_Q6_K);
        dequantize_q6_k_block(block, &mut deq);
        total += dot_f32_avx512(&deq, act);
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

/// Runtime-dispatched `f32` dot product across Scalar, x86_64 AVX2+FMA,
/// x86_64 AVX-512F (16-wide ZMM FMA), and aarch64 NEON. Panics if
/// `a.len() != b.len()` in both debug and release builds.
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
        if isa == CpuIsa::X86Avx512Vnni && host_has_avx512_vnni() {
            // SAFETY: AVX-512F/BW/VL/VNNI checked immediately above via runtime CPUID.
            return unsafe { dot_f32_avx512(a, b) };
        }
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
            CpuIsa::Arm64Neon
                | CpuIsa::Arm64NeonDotProd
                | CpuIsa::Arm64NeonI8mm
                | CpuIsa::Arm64Sme2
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
#[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni")]
unsafe fn dot_f32_avx512(a: &[f32], b: &[f32]) -> f32 {
    use std::arch::x86_64::*;
    let n = a.len();
    let a_ptr = a.as_ptr();
    let b_ptr = b.as_ptr();
    let mut acc0 = _mm512_setzero_ps();
    let mut acc1 = _mm512_setzero_ps();
    let mut i = 0usize;
    while i + 32 <= n {
        let va0 = _mm512_loadu_ps(a_ptr.add(i));
        let vb0 = _mm512_loadu_ps(b_ptr.add(i));
        let va1 = _mm512_loadu_ps(a_ptr.add(i + 16));
        let vb1 = _mm512_loadu_ps(b_ptr.add(i + 16));
        acc0 = _mm512_fmadd_ps(va0, vb0, acc0);
        acc1 = _mm512_fmadd_ps(va1, vb1, acc1);
        i += 32;
    }
    if i + 16 <= n {
        let va = _mm512_loadu_ps(a_ptr.add(i));
        let vb = _mm512_loadu_ps(b_ptr.add(i));
        acc0 = _mm512_fmadd_ps(va, vb, acc0);
        i += 16;
    }
    let mut sum = _mm512_reduce_add_ps(_mm512_add_ps(acc0, acc1));
    if i + 8 <= n {
        let prod = _mm256_mul_ps(_mm256_loadu_ps(a_ptr.add(i)), _mm256_loadu_ps(b_ptr.add(i)));
        let hi = _mm256_extractf128_ps::<1>(prod);
        let lo = _mm256_castps256_ps128(prod);
        let s4 = _mm_add_ps(lo, hi);
        let s2 = _mm_add_ps(s4, _mm_movehl_ps(s4, s4));
        sum += _mm_cvtss_f32(_mm_add_ss(s2, _mm_shuffle_ps::<0x55>(s2, s2)));
        i += 8;
    }
    while i < n {
        sum += *a.get_unchecked(i) * *b.get_unchecked(i);
        i += 1;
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

/// Runtime-dispatched `f32` AXPY (`dst[i] += scale * src[i]`) across Scalar,
/// x86_64 AVX2+FMA, x86_64 AVX-512F, and aarch64 NEON. Panics if
/// `dst.len() != src.len()`.
#[inline]
pub fn axpy_f32_slice(dst: &mut [f32], src: &[f32], scale: f32, isa: CpuIsa) {
    assert_eq!(
        dst.len(),
        src.len(),
        "axpy_f32_slice length mismatch: {} != {}",
        dst.len(),
        src.len()
    );
    if dst.is_empty() || scale == 0.0 {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && std::arch::is_x86_feature_detected!("avx512f") {
            // SAFETY: AVX-512F checked immediately above and slice lengths match.
            unsafe { axpy_f32_avx512(dst, src, scale) };
            return;
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA checked immediately above and slice lengths match.
            unsafe { axpy_f32_avx2_fma(dst, src, scale) };
            return;
        }
    }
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
            // SAFETY: NEON checked immediately above and slice lengths match.
            unsafe { axpy_f32_neon(dst, src, scale) };
            return;
        }
    }
    let _ = isa;
    axpy_f32_scalar(dst, src, scale);
}

#[inline]
fn axpy_f32_scalar(dst: &mut [f32], src: &[f32], scale: f32) {
    for (d, &s) in dst.iter_mut().zip(src.iter()) {
        *d += scale * s;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn axpy_f32_avx512(dst: &mut [f32], src: &[f32], scale: f32) {
    use std::arch::x86_64::*;
    let n = dst.len();
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let vscale = _mm512_set1_ps(scale);
    let mut i = 0usize;
    while i + 32 <= n {
        let d0 = _mm512_loadu_ps(d_ptr.add(i));
        let s0 = _mm512_loadu_ps(s_ptr.add(i));
        let d1 = _mm512_loadu_ps(d_ptr.add(i + 16));
        let s1 = _mm512_loadu_ps(s_ptr.add(i + 16));
        _mm512_storeu_ps(d_ptr.add(i), _mm512_fmadd_ps(s0, vscale, d0));
        _mm512_storeu_ps(d_ptr.add(i + 16), _mm512_fmadd_ps(s1, vscale, d1));
        i += 32;
    }
    while i + 16 <= n {
        let d0 = _mm512_loadu_ps(d_ptr.add(i));
        let s0 = _mm512_loadu_ps(s_ptr.add(i));
        _mm512_storeu_ps(d_ptr.add(i), _mm512_fmadd_ps(s0, vscale, d0));
        i += 16;
    }
    while i < n {
        *d_ptr.add(i) += scale * *s_ptr.add(i);
        i += 1;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn axpy_f32_avx2_fma(dst: &mut [f32], src: &[f32], scale: f32) {
    use std::arch::x86_64::*;
    let n = dst.len();
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let vscale = _mm256_set1_ps(scale);
    let mut i = 0usize;
    while i + 16 <= n {
        let d0 = _mm256_loadu_ps(d_ptr.add(i));
        let s0 = _mm256_loadu_ps(s_ptr.add(i));
        let d1 = _mm256_loadu_ps(d_ptr.add(i + 8));
        let s1 = _mm256_loadu_ps(s_ptr.add(i + 8));
        _mm256_storeu_ps(d_ptr.add(i), _mm256_fmadd_ps(s0, vscale, d0));
        _mm256_storeu_ps(d_ptr.add(i + 8), _mm256_fmadd_ps(s1, vscale, d1));
        i += 16;
    }
    while i + 8 <= n {
        let d0 = _mm256_loadu_ps(d_ptr.add(i));
        let s0 = _mm256_loadu_ps(s_ptr.add(i));
        _mm256_storeu_ps(d_ptr.add(i), _mm256_fmadd_ps(s0, vscale, d0));
        i += 8;
    }
    while i < n {
        *d_ptr.add(i) += scale * *s_ptr.add(i);
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn axpy_f32_neon(dst: &mut [f32], src: &[f32], scale: f32) {
    use std::arch::aarch64::*;
    let n = dst.len();
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let vscale = vdupq_n_f32(scale);
    let mut i = 0usize;
    while i + 8 <= n {
        let d0 = vld1q_f32(d_ptr.add(i));
        let s0 = vld1q_f32(s_ptr.add(i));
        let d1 = vld1q_f32(d_ptr.add(i + 4));
        let s1 = vld1q_f32(s_ptr.add(i + 4));
        vst1q_f32(d_ptr.add(i), vfmaq_f32(d0, s0, vscale));
        vst1q_f32(d_ptr.add(i + 4), vfmaq_f32(d1, s1, vscale));
        i += 8;
    }
    while i + 4 <= n {
        let d0 = vld1q_f32(d_ptr.add(i));
        let s0 = vld1q_f32(s_ptr.add(i));
        vst1q_f32(d_ptr.add(i), vfmaq_f32(d0, s0, vscale));
        i += 4;
    }
    while i < n {
        *d_ptr.add(i) += scale * *s_ptr.add(i);
        i += 1;
    }
}

/// Runtime-dispatched in-place `f32` vector scale (`dst[i] *= scale`) across
/// Scalar, x86_64 AVX2, x86_64 AVX-512F, and aarch64 NEON.
#[inline]
pub fn scale_f32_slice(dst: &mut [f32], scale: f32, isa: CpuIsa) {
    if dst.is_empty() || scale == 1.0 {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && std::arch::is_x86_feature_detected!("avx512f") {
            // SAFETY: AVX-512F checked immediately above.
            unsafe { scale_f32_avx512(dst, scale) };
            return;
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
        {
            // SAFETY: AVX2 checked immediately above.
            unsafe { scale_f32_avx2(dst, scale) };
            return;
        }
    }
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
            // SAFETY: NEON checked immediately above.
            unsafe { scale_f32_neon(dst, scale) };
            return;
        }
    }
    let _ = isa;
    for d in dst.iter_mut() {
        *d *= scale;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn scale_f32_avx512(dst: &mut [f32], scale: f32) {
    use std::arch::x86_64::*;
    let n = dst.len();
    let d_ptr = dst.as_mut_ptr();
    let vscale = _mm512_set1_ps(scale);
    let mut i = 0usize;
    while i + 32 <= n {
        let d0 = _mm512_loadu_ps(d_ptr.add(i));
        let d1 = _mm512_loadu_ps(d_ptr.add(i + 16));
        _mm512_storeu_ps(d_ptr.add(i), _mm512_mul_ps(d0, vscale));
        _mm512_storeu_ps(d_ptr.add(i + 16), _mm512_mul_ps(d1, vscale));
        i += 32;
    }
    while i + 16 <= n {
        let d0 = _mm512_loadu_ps(d_ptr.add(i));
        _mm512_storeu_ps(d_ptr.add(i), _mm512_mul_ps(d0, vscale));
        i += 16;
    }
    while i < n {
        *d_ptr.add(i) *= scale;
        i += 1;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn scale_f32_avx2(dst: &mut [f32], scale: f32) {
    use std::arch::x86_64::*;
    let n = dst.len();
    let d_ptr = dst.as_mut_ptr();
    let vscale = _mm256_set1_ps(scale);
    let mut i = 0usize;
    while i + 16 <= n {
        let d0 = _mm256_loadu_ps(d_ptr.add(i));
        let d1 = _mm256_loadu_ps(d_ptr.add(i + 8));
        _mm256_storeu_ps(d_ptr.add(i), _mm256_mul_ps(d0, vscale));
        _mm256_storeu_ps(d_ptr.add(i + 8), _mm256_mul_ps(d1, vscale));
        i += 16;
    }
    while i + 8 <= n {
        let d0 = _mm256_loadu_ps(d_ptr.add(i));
        _mm256_storeu_ps(d_ptr.add(i), _mm256_mul_ps(d0, vscale));
        i += 8;
    }
    while i < n {
        *d_ptr.add(i) *= scale;
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn scale_f32_neon(dst: &mut [f32], scale: f32) {
    use std::arch::aarch64::*;
    let n = dst.len();
    let d_ptr = dst.as_mut_ptr();
    let vscale = vdupq_n_f32(scale);
    let mut i = 0usize;
    while i + 8 <= n {
        let d0 = vld1q_f32(d_ptr.add(i));
        let d1 = vld1q_f32(d_ptr.add(i + 4));
        vst1q_f32(d_ptr.add(i), vmulq_f32(d0, vscale));
        vst1q_f32(d_ptr.add(i + 4), vmulq_f32(d1, vscale));
        i += 8;
    }
    while i + 4 <= n {
        let d0 = vld1q_f32(d_ptr.add(i));
        vst1q_f32(d_ptr.add(i), vmulq_f32(d0, vscale));
        i += 4;
    }
    while i < n {
        *d_ptr.add(i) *= scale;
        i += 1;
    }
}

/// Runtime-dispatched fused scale-and-AXPY (`dst[i] = dst[i] * alpha + beta * src[i]`)
/// for single-pass FlashAttention-2 online-softmax rescaling across Scalar,
/// x86_64 AVX2+FMA, x86_64 AVX-512F, and aarch64 NEON. Panics if
/// `dst.len() != src.len()`.
#[inline]
pub fn axpby_f32_slice(dst: &mut [f32], alpha: f32, src: &[f32], beta: f32, isa: CpuIsa) {
    assert_eq!(
        dst.len(),
        src.len(),
        "axpby_f32_slice length mismatch: {} != {}",
        dst.len(),
        src.len()
    );
    if dst.is_empty() {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    {
        if isa == CpuIsa::X86Avx512Vnni && std::arch::is_x86_feature_detected!("avx512f") {
            // SAFETY: AVX-512F checked immediately above and slice lengths match.
            unsafe { axpby_f32_avx512(dst, alpha, src, beta) };
            return;
        }
        if matches!(isa, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni)
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: AVX2 and FMA checked immediately above and slice lengths match.
            unsafe { axpby_f32_avx2_fma(dst, alpha, src, beta) };
            return;
        }
    }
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
            // SAFETY: NEON checked immediately above and slice lengths match.
            unsafe { axpby_f32_neon(dst, alpha, src, beta) };
            return;
        }
    }
    let _ = isa;
    for (d, &s) in dst.iter_mut().zip(src.iter()) {
        *d = (*d) * alpha + beta * s;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx512f")]
unsafe fn axpby_f32_avx512(dst: &mut [f32], alpha: f32, src: &[f32], beta: f32) {
    use std::arch::x86_64::*;
    let n = dst.len();
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let valpha = _mm512_set1_ps(alpha);
    let vbeta = _mm512_set1_ps(beta);
    let mut i = 0usize;
    while i + 16 <= n {
        let d0 = _mm512_mul_ps(_mm512_loadu_ps(d_ptr.add(i)), valpha);
        let s0 = _mm512_loadu_ps(s_ptr.add(i));
        _mm512_storeu_ps(d_ptr.add(i), _mm512_fmadd_ps(s0, vbeta, d0));
        i += 16;
    }
    while i < n {
        *d_ptr.add(i) = (*d_ptr.add(i)) * alpha + beta * *s_ptr.add(i);
        i += 1;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn axpby_f32_avx2_fma(dst: &mut [f32], alpha: f32, src: &[f32], beta: f32) {
    use std::arch::x86_64::*;
    let n = dst.len();
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let valpha = _mm256_set1_ps(alpha);
    let vbeta = _mm256_set1_ps(beta);
    let mut i = 0usize;
    while i + 8 <= n {
        let d0 = _mm256_mul_ps(_mm256_loadu_ps(d_ptr.add(i)), valpha);
        let s0 = _mm256_loadu_ps(s_ptr.add(i));
        _mm256_storeu_ps(d_ptr.add(i), _mm256_fmadd_ps(s0, vbeta, d0));
        i += 8;
    }
    while i < n {
        *d_ptr.add(i) = (*d_ptr.add(i)) * alpha + beta * *s_ptr.add(i);
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn axpby_f32_neon(dst: &mut [f32], alpha: f32, src: &[f32], beta: f32) {
    use std::arch::aarch64::*;
    let n = dst.len();
    let d_ptr = dst.as_mut_ptr();
    let s_ptr = src.as_ptr();
    let valpha = vdupq_n_f32(alpha);
    let vbeta = vdupq_n_f32(beta);
    let mut i = 0usize;
    while i + 8 <= n {
        let d0 = vmulq_f32(vld1q_f32(d_ptr.add(i)), valpha);
        let s0 = vld1q_f32(s_ptr.add(i));
        let d1 = vmulq_f32(vld1q_f32(d_ptr.add(i + 4)), valpha);
        let s1 = vld1q_f32(s_ptr.add(i + 4));
        vst1q_f32(d_ptr.add(i), vfmaq_f32(d0, s0, vbeta));
        vst1q_f32(d_ptr.add(i + 4), vfmaq_f32(d1, s1, vbeta));
        i += 8;
    }
    while i + 4 <= n {
        let d0 = vmulq_f32(vld1q_f32(d_ptr.add(i)), valpha);
        let s0 = vld1q_f32(s_ptr.add(i));
        vst1q_f32(d_ptr.add(i), vfmaq_f32(d0, s0, vbeta));
        i += 4;
    }
    while i < n {
        *d_ptr.add(i) = (*d_ptr.add(i)) * alpha + beta * *s_ptr.add(i);
        i += 1;
    }
}

// ============================================================================
// NEON-Vectorized Decode Glue (RMSNorm, SiLU/GEGLU FFN, ShortConv MACs)
// ============================================================================

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn sum_sq_f64_neon(x: &[f32]) -> f64 {
    use std::arch::aarch64::*;
    let n = x.len();
    let ptr = x.as_ptr();
    let mut acc0 = vdupq_n_f64(0.0);
    let mut acc1 = vdupq_n_f64(0.0);
    let mut acc2 = vdupq_n_f64(0.0);
    let mut acc3 = vdupq_n_f64(0.0);
    let mut i = 0usize;
    while i + 8 <= n {
        let v0 = vld1q_f32(ptr.add(i));
        let v1 = vld1q_f32(ptr.add(i + 4));
        let d0 = vcvt_f64_f32(vget_low_f32(v0));
        let d1 = vcvt_high_f64_f32(v0);
        let d2 = vcvt_f64_f32(vget_low_f32(v1));
        let d3 = vcvt_high_f64_f32(v1);
        acc0 = vfmaq_f64(acc0, d0, d0);
        acc1 = vfmaq_f64(acc1, d1, d1);
        acc2 = vfmaq_f64(acc2, d2, d2);
        acc3 = vfmaq_f64(acc3, d3, d3);
        i += 8;
    }
    while i + 4 <= n {
        let v0 = vld1q_f32(ptr.add(i));
        let d0 = vcvt_f64_f32(vget_low_f32(v0));
        let d1 = vcvt_high_f64_f32(v0);
        acc0 = vfmaq_f64(acc0, d0, d0);
        acc1 = vfmaq_f64(acc1, d1, d1);
        i += 4;
    }
    let mut sum = vaddvq_f64(vaddq_f64(vaddq_f64(acc0, acc1), vaddq_f64(acc2, acc3)));
    while i < n {
        let v = f64::from(*ptr.add(i));
        sum += v * v;
        i += 1;
    }
    sum
}

#[inline]
fn sum_sq_f64(x: &[f32]) -> f64 {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: NEON runtime feature detected above.
        return unsafe { sum_sq_f64_neon(x) };
    }
    let mut s0 = 0.0f64;
    let mut s1 = 0.0f64;
    let mut s2 = 0.0f64;
    let mut s3 = 0.0f64;
    let (chunks, rem) = x.as_chunks::<4>();
    for c in chunks {
        let v0 = f64::from(c[0]);
        let v1 = f64::from(c[1]);
        let v2 = f64::from(c[2]);
        let v3 = f64::from(c[3]);
        s0 += v0 * v0;
        s1 += v1 * v1;
        s2 += v2 * v2;
        s3 += v3 * v3;
    }
    let mut sum = (s0 + s1) + (s2 + s3);
    for &v in rem {
        let vf = f64::from(v);
        sum += vf * vf;
    }
    sum
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn rms_norm_scale_into_neon(x: &[f32], weight: &[f32], inv_rms: f32, out: &mut [f32]) {
    use std::arch::aarch64::*;
    let n = x.len().min(weight.len()).min(out.len());
    let xp = x.as_ptr();
    let wp = weight.as_ptr();
    let op = out.as_mut_ptr();
    let v_inv = vdupq_n_f32(inv_rms);
    let mut i = 0usize;
    while i + 8 <= n {
        let x0 = vld1q_f32(xp.add(i));
        let w0 = vld1q_f32(wp.add(i));
        let x1 = vld1q_f32(xp.add(i + 4));
        let w1 = vld1q_f32(wp.add(i + 4));
        vst1q_f32(op.add(i), vmulq_f32(vmulq_f32(x0, v_inv), w0));
        vst1q_f32(op.add(i + 4), vmulq_f32(vmulq_f32(x1, v_inv), w1));
        i += 8;
    }
    while i + 4 <= n {
        let x0 = vld1q_f32(xp.add(i));
        let w0 = vld1q_f32(wp.add(i));
        vst1q_f32(op.add(i), vmulq_f32(vmulq_f32(x0, v_inv), w0));
        i += 4;
    }
    while i < n {
        *op.add(i) = *xp.add(i) * inv_rms * *wp.add(i);
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn rms_norm_scale_inplace_neon(x: &mut [f32], weight: &[f32], inv_rms: f32) {
    use std::arch::aarch64::*;
    let n = x.len().min(weight.len());
    let xp = x.as_mut_ptr();
    let wp = weight.as_ptr();
    let v_inv = vdupq_n_f32(inv_rms);
    let mut i = 0usize;
    while i + 8 <= n {
        let x0 = vld1q_f32(xp.add(i));
        let w0 = vld1q_f32(wp.add(i));
        let x1 = vld1q_f32(xp.add(i + 4));
        let w1 = vld1q_f32(wp.add(i + 4));
        vst1q_f32(xp.add(i), vmulq_f32(vmulq_f32(x0, v_inv), w0));
        vst1q_f32(xp.add(i + 4), vmulq_f32(vmulq_f32(x1, v_inv), w1));
        i += 8;
    }
    while i + 4 <= n {
        let x0 = vld1q_f32(xp.add(i));
        let w0 = vld1q_f32(wp.add(i));
        vst1q_f32(xp.add(i), vmulq_f32(vmulq_f32(x0, v_inv), w0));
        i += 4;
    }
    while i < n {
        let p = xp.add(i);
        *p = *p * inv_rms * *wp.add(i);
        i += 1;
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn rms_norm_unweighted_scale_into_neon(x: &[f32], inv_rms: f32, out: &mut [f32]) {
    use std::arch::aarch64::*;
    let n = x.len().min(out.len());
    let xp = x.as_ptr();
    let op = out.as_mut_ptr();
    let v_inv = vdupq_n_f32(inv_rms);
    let mut i = 0usize;
    while i + 8 <= n {
        vst1q_f32(op.add(i), vmulq_f32(vld1q_f32(xp.add(i)), v_inv));
        vst1q_f32(op.add(i + 4), vmulq_f32(vld1q_f32(xp.add(i + 4)), v_inv));
        i += 8;
    }
    while i + 4 <= n {
        vst1q_f32(op.add(i), vmulq_f32(vld1q_f32(xp.add(i)), v_inv));
        i += 4;
    }
    while i < n {
        *op.add(i) = *xp.add(i) * inv_rms;
        i += 1;
    }
}

/// Compute `out[i] = x[i] * rsqrt(mean(x^2) + eps) * weight[i]` using FP64
/// variance accumulation and ARM64 NEON vectorization when available.
#[inline]
pub fn rms_norm_into(x: &[f32], weight: &[f32], eps: f32, out: &mut [f32]) {
    if x.is_empty() {
        return;
    }
    let sum_sq = sum_sq_f64(x);
    let inv_rms = (1.0 / (sum_sq / (x.len() as f64) + f64::from(eps)).sqrt()) as f32;
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: NEON runtime feature detected above.
        unsafe {
            rms_norm_scale_into_neon(x, weight, inv_rms, out);
        }
        return;
    }
    for ((dst, &val), &w) in out.iter_mut().zip(x.iter()).zip(weight.iter()) {
        *dst = val * inv_rms * w;
    }
}

/// Compute `x[i] = x[i] * rsqrt(mean(x^2) + eps) * weight[i]` in-place using
/// FP64 variance accumulation and ARM64 NEON vectorization when available.
#[inline]
pub fn rms_norm_inplace(x: &mut [f32], weight: &[f32], eps: f32) {
    if x.is_empty() {
        return;
    }
    let sum_sq = sum_sq_f64(x);
    let inv_rms = (1.0 / (sum_sq / (x.len() as f64) + f64::from(eps)).sqrt()) as f32;
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: NEON runtime feature detected above.
        unsafe {
            rms_norm_scale_inplace_neon(x, weight, inv_rms);
        }
        return;
    }
    for (val, &w) in x.iter_mut().zip(weight.iter()) {
        *val = *val * inv_rms * w;
    }
}

/// Compute unweighted RMSNorm `out[i] = x[i] * rsqrt(mean(x^2) + eps)` using
/// FP64 variance accumulation and ARM64 NEON vectorization when available.
#[inline]
pub fn rms_norm_unweighted_into(x: &[f32], eps: f32, out: &mut [f32]) {
    if x.is_empty() {
        return;
    }
    let sum_sq = sum_sq_f64(x);
    let inv_rms = (1.0 / (sum_sq / (x.len() as f64) + f64::from(eps)).sqrt()) as f32;
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: NEON runtime feature detected above.
        unsafe {
            rms_norm_unweighted_scale_into_neon(x, inv_rms, out);
        }
        return;
    }
    for (dst, &val) in out.iter_mut().zip(x.iter()) {
        *dst = val * inv_rms;
    }
}

/// Compute unweighted RMSNorm `x[i] *= rsqrt(mean(x^2) + eps)` in-place using
/// FP64 variance accumulation and ARM64 NEON vectorization when available.
#[inline]
pub fn rms_norm_unweighted_inplace(x: &mut [f32], eps: f32) {
    if x.is_empty() {
        return;
    }
    let sum_sq = sum_sq_f64(x);
    let inv_rms = (1.0 / (sum_sq / (x.len() as f64) + f64::from(eps)).sqrt()) as f32;
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: NEON runtime feature detected above.
        unsafe {
            scale_f32_neon(x, inv_rms);
        }
        return;
    }
    for val in x.iter_mut() {
        *val *= inv_rms;
    }
}

/// Fast 4-wide NEON IEEE-754 `exp(z)` via Cody-Waite range reduction
/// (`z = n*ln(2) + r`, `|r| <= ln(2)/2`) and degree-6 Horner polynomial
/// (`<= 2 ULP` across normal `f32` range, clamped safely to `[-87.33654, 87.33654]`).
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
#[inline]
unsafe fn neon_exp_f32x4(z: std::arch::aarch64::float32x4_t) -> std::arch::aarch64::float32x4_t {
    use std::arch::aarch64::*;
    let zc = vminnmq_f32(
        vmaxnmq_f32(z, vdupq_n_f32(-87.336_54)),
        vdupq_n_f32(87.336_54),
    );
    let n_f = vrndnq_f32(vmulq_f32(zc, vdupq_n_f32(std::f32::consts::LOG2_E)));
    let n_i = vcvtq_s32_f32(n_f);
    // Exact binary float ln(2) split: LN2_HI = 0x3f317200 = 0.693145751953125
    let r = vfmsq_f32(
        vfmsq_f32(zc, n_f, vdupq_n_f32(0.693_145_75)),
        n_f,
        vdupq_n_f32(1.428_606_8e-6),
    );
    let mut p = vfmaq_f32(vdupq_n_f32(1.0 / 120.0), r, vdupq_n_f32(1.0 / 720.0));
    p = vfmaq_f32(vdupq_n_f32(1.0 / 24.0), r, p);
    p = vfmaq_f32(vdupq_n_f32(1.0 / 6.0), r, p);
    p = vfmaq_f32(vdupq_n_f32(0.5), r, p);
    let one = vdupq_n_f32(1.0);
    p = vfmaq_f32(one, r, p);
    p = vfmaq_f32(one, r, p);
    let pow2n = vreinterpretq_f32_s32(vshlq_n_s32::<23>(vaddq_s32(n_i, vdupq_n_s32(127))));
    vmulq_f32(p, pow2n)
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn silu_mul_inplace_neon(gate: &mut [f32], up: &[f32]) {
    use std::arch::aarch64::*;
    let n = gate.len().min(up.len());
    let gp = gate.as_mut_ptr();
    let up_p = up.as_ptr();
    let one = vdupq_n_f32(1.0);
    let mut i = 0usize;
    while i + 8 <= n {
        let g0 = vld1q_f32(gp.add(i));
        let u0 = vld1q_f32(up_p.add(i));
        let g1 = vld1q_f32(gp.add(i + 4));
        let u1 = vld1q_f32(up_p.add(i + 4));
        let e0 = neon_exp_f32x4(vnegq_f32(g0));
        let e1 = neon_exp_f32x4(vnegq_f32(g1));
        let s0 = vdivq_f32(g0, vaddq_f32(one, e0));
        let s1 = vdivq_f32(g1, vaddq_f32(one, e1));
        vst1q_f32(gp.add(i), vmulq_f32(s0, u0));
        vst1q_f32(gp.add(i + 4), vmulq_f32(s1, u1));
        i += 8;
    }
    while i + 4 <= n {
        let g0 = vld1q_f32(gp.add(i));
        let u0 = vld1q_f32(up_p.add(i));
        let e0 = neon_exp_f32x4(vnegq_f32(g0));
        let s0 = vdivq_f32(g0, vaddq_f32(one, e0));
        vst1q_f32(gp.add(i), vmulq_f32(s0, u0));
        i += 4;
    }
    while i < n {
        let g = *gp.add(i);
        *gp.add(i) = (g / (1.0 + (-g).exp())) * *up_p.add(i);
        i += 1;
    }
}

/// Fused SwiGLU activation `gate[i] = silu(gate[i]) * up[i]` accelerated with
/// 8-wide ARM64 NEON vector `exp` when available.
#[inline]
pub fn silu_mul_inplace(gate: &mut [f32], up: &[f32]) {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: NEON runtime feature detected above.
        unsafe {
            silu_mul_inplace_neon(gate, up);
        }
        return;
    }
    for (g, &u) in gate.iter_mut().zip(up.iter()) {
        *g = (*g / (1.0 + (-*g).exp())) * u;
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn geglu_tanh_mul_inplace_neon(gate: &mut [f32], up: &[f32]) {
    use std::arch::aarch64::*;
    const NEG_TWO_SQRT_2_OVER_PI: f32 = -2.0 * 0.797_884_6;
    const GELU_COEF_A: f32 = 0.044_715;
    let n = gate.len().min(up.len());
    let gp = gate.as_mut_ptr();
    let up_p = up.as_ptr();
    let one = vdupq_n_f32(1.0);
    let k_neg2_s2pi = vdupq_n_f32(NEG_TWO_SQRT_2_OVER_PI);
    let k_a = vdupq_n_f32(GELU_COEF_A);
    let mut i = 0usize;
    while i + 8 <= n {
        let g0 = vld1q_f32(gp.add(i));
        let u0 = vld1q_f32(up_p.add(i));
        let g1 = vld1q_f32(gp.add(i + 4));
        let u1 = vld1q_f32(up_p.add(i + 4));
        // Exact algebraic identity: 0.5 * (1 + tanh(y)) == 1 / (1 + exp(-2 * y))
        let z0 = vmulq_f32(
            vmulq_f32(k_neg2_s2pi, g0),
            vfmaq_f32(one, k_a, vmulq_f32(g0, g0)),
        );
        let z1 = vmulq_f32(
            vmulq_f32(k_neg2_s2pi, g1),
            vfmaq_f32(one, k_a, vmulq_f32(g1, g1)),
        );
        let s0 = vdivq_f32(g0, vaddq_f32(one, neon_exp_f32x4(z0)));
        let s1 = vdivq_f32(g1, vaddq_f32(one, neon_exp_f32x4(z1)));
        vst1q_f32(gp.add(i), vmulq_f32(s0, u0));
        vst1q_f32(gp.add(i + 4), vmulq_f32(s1, u1));
        i += 8;
    }
    while i + 4 <= n {
        let g0 = vld1q_f32(gp.add(i));
        let u0 = vld1q_f32(up_p.add(i));
        let z0 = vmulq_f32(
            vmulq_f32(k_neg2_s2pi, g0),
            vfmaq_f32(one, k_a, vmulq_f32(g0, g0)),
        );
        let s0 = vdivq_f32(g0, vaddq_f32(one, neon_exp_f32x4(z0)));
        vst1q_f32(gp.add(i), vmulq_f32(s0, u0));
        i += 4;
    }
    while i < n {
        let x = *gp.add(i);
        let y = 0.797_884_6 * x * (1.0 + GELU_COEF_A * x * x);
        *gp.add(i) = 0.5 * x * (1.0 + y.tanh()) * *up_p.add(i);
        i += 1;
    }
}

/// Fused Gemma 3 GEGLU activation `gate[i] = gelu_tanh(gate[i]) * up[i]`
/// accelerated with 8-wide ARM64 NEON vector `exp` (`0.5*(1+tanh(y)) == 1/(1+exp(-2y))`).
#[inline]
pub fn geglu_tanh_mul_inplace(gate: &mut [f32], up: &[f32]) {
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: NEON runtime feature detected above.
        unsafe {
            geglu_tanh_mul_inplace_neon(gate, up);
        }
        return;
    }
    const SQRT_2_OVER_PI: f32 = 0.797_884_6;
    const GELU_COEF_A: f32 = 0.044_715;
    for (g, &u) in gate.iter_mut().zip(up.iter()) {
        let x = *g;
        let gelu = 0.5 * x * (1.0 + (SQRT_2_OVER_PI * x * (1.0 + GELU_COEF_A * x * x)).tanh());
        *g = gelu * u;
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_mul_into_neon(a: &[f32], b: &[f32], out: &mut [f32]) {
    use std::arch::aarch64::*;
    let n = a.len().min(b.len()).min(out.len());
    let ap = a.as_ptr();
    let bp = b.as_ptr();
    let op = out.as_mut_ptr();
    let mut i = 0usize;
    while i + 8 <= n {
        vst1q_f32(
            op.add(i),
            vmulq_f32(vld1q_f32(ap.add(i)), vld1q_f32(bp.add(i))),
        );
        vst1q_f32(
            op.add(i + 4),
            vmulq_f32(vld1q_f32(ap.add(i + 4)), vld1q_f32(bp.add(i + 4))),
        );
        i += 8;
    }
    while i + 4 <= n {
        vst1q_f32(
            op.add(i),
            vmulq_f32(vld1q_f32(ap.add(i)), vld1q_f32(bp.add(i))),
        );
        i += 4;
    }
    while i < n {
        *op.add(i) = *ap.add(i) * *bp.add(i);
        i += 1;
    }
}

/// Elementwise product `out[i] = a[i] * b[i]` with 8-wide ARM64 NEON acceleration.
#[inline]
pub fn vec_mul_into(a: &[f32], b: &[f32], out: &mut [f32]) {
    let n = a.len().min(b.len()).min(out.len());
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: NEON runtime feature detected above; bounds checked by `n`.
        unsafe {
            vec_mul_into_neon(a, b, out);
        }
        return;
    }
    for ((dst, &av), &bv) in out[..n].iter_mut().zip(&a[..n]).zip(&b[..n]) {
        *dst = av * bv;
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_fma_inplace_neon(acc: &mut [f32], a: &[f32], b: &[f32]) {
    use std::arch::aarch64::*;
    let n = acc.len().min(a.len()).min(b.len());
    let cp = acc.as_mut_ptr();
    let ap = a.as_ptr();
    let bp = b.as_ptr();
    let mut i = 0usize;
    while i + 8 <= n {
        let c0 = vld1q_f32(cp.add(i));
        let a0 = vld1q_f32(ap.add(i));
        let b0 = vld1q_f32(bp.add(i));
        let c1 = vld1q_f32(cp.add(i + 4));
        let a1 = vld1q_f32(ap.add(i + 4));
        let b1 = vld1q_f32(bp.add(i + 4));
        vst1q_f32(cp.add(i), vfmaq_f32(c0, a0, b0));
        vst1q_f32(cp.add(i + 4), vfmaq_f32(c1, a1, b1));
        i += 8;
    }
    while i + 4 <= n {
        let c0 = vld1q_f32(cp.add(i));
        let a0 = vld1q_f32(ap.add(i));
        let b0 = vld1q_f32(bp.add(i));
        vst1q_f32(cp.add(i), vfmaq_f32(c0, a0, b0));
        i += 4;
    }
    while i < n {
        let p = cp.add(i);
        *p = (*ap.add(i)).mul_add(*bp.add(i), *p);
        i += 1;
    }
}

/// Elementwise fused multiply-accumulate `acc[i] += a[i] * b[i]` with 8-wide
/// ARM64 NEON `vfmaq_f32` acceleration (used for ShortConv causal tap MACs).
#[inline]
pub fn vec_fma_inplace(acc: &mut [f32], a: &[f32], b: &[f32]) {
    let n = acc.len().min(a.len()).min(b.len());
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: NEON runtime feature detected above; bounds checked by `n`.
        unsafe {
            vec_fma_inplace_neon(acc, a, b);
        }
        return;
    }
    for ((dst, &av), &bv) in acc[..n].iter_mut().zip(&a[..n]).zip(&b[..n]) {
        *dst = av.mul_add(bv, *dst);
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_mul_inplace_neon(dst: &mut [f32], scale: &[f32]) {
    use std::arch::aarch64::*;
    let n = dst.len().min(scale.len());
    let dp = dst.as_mut_ptr();
    let sp = scale.as_ptr();
    let mut i = 0usize;
    while i + 8 <= n {
        vst1q_f32(
            dp.add(i),
            vmulq_f32(vld1q_f32(dp.add(i)), vld1q_f32(sp.add(i))),
        );
        vst1q_f32(
            dp.add(i + 4),
            vmulq_f32(vld1q_f32(dp.add(i + 4)), vld1q_f32(sp.add(i + 4))),
        );
        i += 8;
    }
    while i + 4 <= n {
        vst1q_f32(
            dp.add(i),
            vmulq_f32(vld1q_f32(dp.add(i)), vld1q_f32(sp.add(i))),
        );
        i += 4;
    }
    while i < n {
        *dp.add(i) *= *sp.add(i);
        i += 1;
    }
}

/// Elementwise in-place multiply `dst[i] *= scale[i]` with 8-wide ARM64 NEON acceleration.
#[inline]
pub fn vec_mul_inplace(dst: &mut [f32], scale: &[f32]) {
    let n = dst.len().min(scale.len());
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: NEON runtime feature detected above; bounds checked by `n`.
        unsafe {
            vec_mul_inplace_neon(dst, scale);
        }
        return;
    }
    for (d, &s) in dst[..n].iter_mut().zip(&scale[..n]) {
        *d *= s;
    }
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon")]
unsafe fn vec_add_inplace_neon(dst: &mut [f32], delta: &[f32]) {
    use std::arch::aarch64::*;
    let n = dst.len().min(delta.len());
    let dp = dst.as_mut_ptr();
    let sp = delta.as_ptr();
    let mut i = 0usize;
    while i + 8 <= n {
        vst1q_f32(
            dp.add(i),
            vaddq_f32(vld1q_f32(dp.add(i)), vld1q_f32(sp.add(i))),
        );
        vst1q_f32(
            dp.add(i + 4),
            vaddq_f32(vld1q_f32(dp.add(i + 4)), vld1q_f32(sp.add(i + 4))),
        );
        i += 8;
    }
    while i + 4 <= n {
        vst1q_f32(
            dp.add(i),
            vaddq_f32(vld1q_f32(dp.add(i)), vld1q_f32(sp.add(i))),
        );
        i += 4;
    }
    while i < n {
        *dp.add(i) += *sp.add(i);
        i += 1;
    }
}

/// Elementwise in-place residual addition `dst[i] += delta[i]` with 8-wide ARM64 NEON acceleration.
#[inline]
pub fn vec_add_inplace(dst: &mut [f32], delta: &[f32]) {
    let n = dst.len().min(delta.len());
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        // SAFETY: NEON runtime feature detected above; bounds checked by `n`.
        unsafe {
            vec_add_inplace_neon(dst, delta);
        }
        return;
    }
    for (d, &s) in dst[..n].iter_mut().zip(&delta[..n]) {
        *d += s;
    }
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

// ============================================================================
// Mobile big.LITTLE P-Core Topology Planner & `madvise` Weight Page Release
// ============================================================================

#[inline]
fn apply_mobile_thermal_thread_cap(
    base_pcores: usize,
    thermal: crate::engine::hardware_probe::MobileThermalLevel,
) -> usize {
    use crate::engine::hardware_probe::MobileThermalLevel;
    let clamped = base_pcores.clamp(1, 8);
    match thermal {
        MobileThermalLevel::Nominal | MobileThermalLevel::Fair => clamped,
        MobileThermalLevel::Serious => (clamped / 2).max(2).min(clamped),
        MobileThermalLevel::Critical => 1,
    }
}

const ARM_CPU_IMPLEMENTER: u32 = 0x41;
const QUALCOMM_CPU_IMPLEMENTER: u32 = 0x51;
const SAMSUNG_CPU_IMPLEMENTER: u32 = 0x53;

#[inline]
fn is_known_arm_little_core(implementer: u32, part: u32) -> bool {
    implementer == ARM_CPU_IMPLEMENTER
        && matches!(
            part,
            0xd03 // Cortex-A53
                | 0xd04 // Cortex-A35
                | 0xd05 // Cortex-A55
                | 0xd46 // Cortex-A510
                | 0xd80 // Cortex-A520
                | 0xd88 // Cortex-A520AE
                | 0xd8a // Cortex-C1-Nano
        )
}

#[inline]
fn is_known_mobile_big_core(implementer: u32, part: u32) -> bool {
    match implementer {
        ARM_CPU_IMPLEMENTER => matches!(
            part,
            0xd07
                ..=0xd0e // Cortex-A57..A76AE
                | 0xd40
                | 0xd41
                | 0xd44
                | 0xd47
                | 0xd48
                | 0xd49
                | 0xd4a
                | 0xd4b
                | 0xd4d
                | 0xd4e
                | 0xd81 // Cortex-A720
                | 0xd82 // Cortex-X4
                | 0xd84 // Cortex-X925 / Neoverse V3
                | 0xd85 // Cortex-X925 (Dimensity 9400+ / Galaxy Tab S11)
                | 0xd87 // Cortex-A725 (Tensor G5 / Pixel 10 Pro)
                | 0xd8b // Cortex-C1-Pro (Tensor G6 / Dimensity 9500 All-Big-Core)
                | 0xd8c // Cortex-C1-Ultra (Tensor G6 / Dimensity 9500 All-Big-Core)
                | 0xd8e // Neoverse N3
                | 0xd90 // Cortex-C1-Premium (MediaTek Dimensity 9500 MT6993 / Galaxy Tab S12 Plus)
        ),
        QUALCOMM_CPU_IMPLEMENTER => matches!(
            part,
            0x001 // Qualcomm Oryon (Snapdragon 8 Elite / Galaxy S25)
                | 0x002 // Qualcomm Oryon v3 (Snapdragon 8 Elite Gen 5 / Galaxy S26 SM8850)
                | 0x802 // Kryo 385 Gold
                | 0x804 // Kryo 485 Gold
        ),
        SAMSUNG_CPU_IMPLEMENTER => matches!(
            part,
            0x002..=0x004 // Exynos M3/M4/M5 (Mongoose, Galaxy S10 / S20 Exynos 990)
        ),
        _ => false,
    }
}

#[inline]
fn is_tensor_g6_arm_c1_core(implementer: u32, part: u32) -> bool {
    implementer == ARM_CPU_IMPLEMENTER && matches!(part, 0xd8b | 0xd8c)
}

#[inline]
fn parse_cpuinfo_u32(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        u32::from_str_radix(hex, 16).ok()
    } else {
        trimmed.parse::<u32>().ok()
    }
}

/// Parse Linux/Android `/proc/cpuinfo` into sorted `(cpu_id, implementer, part)`
/// entries for every CPU stanza that reports both `CPU implementer` and
/// `CPU part`.
pub fn parse_proc_cpuinfo_parts(proc_cpuinfo: &str) -> Vec<(usize, u32, u32)> {
    let mut entries = Vec::new();
    let mut current_cpu: Option<usize> = None;
    let mut current_impl: Option<u32> = None;
    let mut current_part: Option<u32> = None;

    let flush = |entries: &mut Vec<(usize, u32, u32)>,
                 cpu: &mut Option<usize>,
                 imp: &mut Option<u32>,
                 part: &mut Option<u32>| {
        if let (Some(id), Some(i), Some(p)) = (*cpu, *imp, *part) {
            entries.push((id, i, p));
        }
        *cpu = None;
        *imp = None;
        *part = None;
    };

    for line in proc_cpuinfo.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(
                &mut entries,
                &mut current_cpu,
                &mut current_impl,
                &mut current_part,
            );
            continue;
        }
        let Some((raw_key, raw_val)) = trimmed.split_once(':') else {
            continue;
        };
        let key = raw_key.trim();
        let val = raw_val.trim();
        if key == "processor" {
            if let Ok(cpu_id) = val.parse::<usize>() {
                flush(
                    &mut entries,
                    &mut current_cpu,
                    &mut current_impl,
                    &mut current_part,
                );
                current_cpu = Some(cpu_id);
            }
        } else if current_cpu.is_some() {
            if key.eq_ignore_ascii_case("CPU implementer") {
                current_impl = parse_cpuinfo_u32(val);
            } else if key.eq_ignore_ascii_case("CPU part") {
                current_part = parse_cpuinfo_u32(val);
            }
        }
    }
    flush(
        &mut entries,
        &mut current_cpu,
        &mut current_impl,
        &mut current_part,
    );
    entries.sort_unstable_by_key(|&(id, _, _)| id);
    entries.dedup_by_key(|entry| entry.0);
    entries
}

/// Pure, host-testable Android big.LITTLE P-core count planner.
///
/// Given `(cpu_id, capacity)` pairs read from Android
/// `/sys/devices/system/cpu/cpu*/cpu_capacity` (or fallback
/// `cpufreq/cpuinfo_max_freq`):
/// - Finds `max_cap` and retains only Prime + Performance cores satisfying
///   `cap * 100 >= max_cap * 60` (excluding slow Efficiency cores that stall
///   parallel matvec barrier synchronization).
/// - Clamps the mobile thread pool to `1..=8`.
/// - Under [`MobileThermalLevel::Serious`](crate::engine::hardware_probe::MobileThermalLevel::Serious),
///   halves the P-core count (minimum `2`, capped by available P-cores).
/// - Under [`MobileThermalLevel::Critical`](crate::engine::hardware_probe::MobileThermalLevel::Critical),
///   caps execution to `1` thread.
pub fn parse_android_pcore_count(
    cpu_capacities: &[(usize, u32)],
    thermal: crate::engine::hardware_probe::MobileThermalLevel,
) -> usize {
    let max_cap = cpu_capacities
        .iter()
        .map(|&(_, cap)| cap)
        .max()
        .unwrap_or(0);
    if max_cap == 0 {
        return 1;
    }
    let threshold = u64::from(max_cap) * 60;
    let pcores = cpu_capacities
        .iter()
        .filter(|&&(_, cap)| u64::from(cap) * 100 >= threshold)
        .count();
    apply_mobile_thermal_thread_cap(pcores, thermal)
}

fn parse_android_pcore_count_with_parsed_parts(
    cpu_capacities: &[(usize, u32)],
    cpu_parts: &[(usize, u32, u32)],
    thermal: crate::engine::hardware_probe::MobileThermalLevel,
) -> usize {
    if cpu_parts.is_empty() {
        return parse_android_pcore_count(cpu_capacities, thermal);
    }

    if cpu_capacities.is_empty() {
        let non_little_count = cpu_parts
            .iter()
            .filter(|&&(_, imp, part)| !is_known_arm_little_core(imp, part))
            .count();
        let chosen = if non_little_count == 0 {
            // Uniform All-Little SoC (e.g. 4x Cortex-A55) with sysfs blocked:
            // retain all reported cores rather than collapsing to 1 thread.
            cpu_parts.len()
        } else {
            non_little_count
        };
        return apply_mobile_thermal_thread_cap(chosen, thermal);
    }

    let parts_by_cpu: std::collections::HashMap<usize, (u32, u32)> = cpu_parts
        .iter()
        .map(|&(cpu_id, imp, part)| (cpu_id, (imp, part)))
        .collect();

    let mut non_little_caps = Vec::with_capacity(cpu_capacities.len());
    let mut all_remaining_known_big = true;

    for &(cpu_id, cap) in cpu_capacities {
        match parts_by_cpu.get(&cpu_id) {
            Some(&(imp, part)) if is_known_arm_little_core(imp, part) => {
                // Exclude known ARM Efficiency/Little cores regardless of max clock.
            }
            Some(&(imp, part)) => {
                if !is_known_mobile_big_core(imp, part) {
                    all_remaining_known_big = false;
                }
                non_little_caps.push((cpu_id, cap));
            }
            None => {
                all_remaining_known_big = false;
                non_little_caps.push((cpu_id, cap));
            }
        }
    }

    if non_little_caps.is_empty() {
        // Uniform All-Little SoC (e.g. 4x Cortex-A55): fall back cleanly to
        // capacity/frequency filtering across all cores.
        return parse_android_pcore_count(cpu_capacities, thermal);
    }

    // 3-cluster Tensor G6 (`0x41` / `0xd8b` + `0xd8c`, e.g. Pixel 11 Pro 7-core
    // `1x 4.11 GHz + 4x 3.38 GHz + 2x 2.65 GHz`): the 2 slowest cores sit at
    // ~64.5% of max clock (above the generic 60% threshold) and may share part
    // ID `0xd8b` with the 4 performance cores. Exclude the slowest cluster ONLY
    // on Tensor G6 (NOT on 8-core All-Big-Core MediaTek Dimensity 9500 MT6993
    // which includes `0xd90` C1-Premium + 4x `0xd8b` C1-Pro big cores).
    let has_dimensity_9500_c1_premium = parts_by_cpu
        .values()
        .any(|&(imp, part)| imp == ARM_CPU_IMPLEMENTER && part == 0xd90);
    let has_tensor_g6_c1 = !has_dimensity_9500_c1_premium
        && non_little_caps.iter().any(|&(cpu_id, _)| {
            parts_by_cpu
                .get(&cpu_id)
                .is_some_and(|&(imp, part)| is_tensor_g6_arm_c1_core(imp, part))
        });
    if has_tensor_g6_c1 {
        let mut distinct_caps: Vec<u32> = non_little_caps.iter().map(|&(_, cap)| cap).collect();
        distinct_caps.sort_unstable();
        distinct_caps.dedup();
        if distinct_caps.len() >= 3 {
            let min_cap = distinct_caps[0];
            non_little_caps.retain(|&(_, cap)| cap > min_cap);
            all_remaining_known_big = non_little_caps.iter().all(|&(cpu_id, _)| {
                parts_by_cpu
                    .get(&cpu_id)
                    .is_some_and(|&(imp, part)| is_known_mobile_big_core(imp, part))
            });
        }
    }

    if all_remaining_known_big {
        return apply_mobile_thermal_thread_cap(non_little_caps.len(), thermal);
    }

    parse_android_pcore_count(&non_little_caps, thermal)
}

/// Pure, host-testable Android big.LITTLE and All-Big-Core P-core count planner
/// combining sysfs capacities/frequencies with `/proc/cpuinfo` `CPU implementer`
/// and `CPU part` identification.
///
/// Using `/proc/cpuinfo` microarchitecture IDs resolves two real Android 15
/// topology failure modes that raw `cpuinfo_max_freq` ratios cannot distinguish:
/// - High-clocked ARM Little E-cores (e.g. Pixel 9 Tensor G4 `Cortex-A520` at
///   1.95 GHz vs 3.105 GHz `Cortex-X4` = 62.8%) are explicitly excluded so they
///   do not stall parallel matvec barriers.
/// - All-Big-Core flagships (e.g. Dimensity 9300+ `4x Cortex-A720` at 2.00 GHz
///   plus `4x Cortex-X4` up to 3.40 GHz = 58.8%, and Snapdragon 8 Elite
///   `6x Oryon Perf` + `2x Oryon Prime`) retain all Performance/Big cores
///   (clamped to `1..=8` with thermal scaling).
/// - When `/proc/cpuinfo` is absent or contains unknown CPU part IDs, falls
///   back cleanly to [`parse_android_pcore_count`] on the non-little cores.
pub fn parse_android_pcore_count_with_cpu_parts(
    cpu_capacities: &[(usize, u32)],
    proc_cpuinfo: Option<&str>,
    thermal: crate::engine::hardware_probe::MobileThermalLevel,
) -> usize {
    let cpu_parts = proc_cpuinfo
        .map(parse_proc_cpuinfo_parts)
        .unwrap_or_default();
    parse_android_pcore_count_with_parsed_parts(cpu_capacities, &cpu_parts, thermal)
}

#[cfg(any(target_os = "android", test))]
fn read_cpu_capacities_from_sysfs(sys_cpu_dir: &std::path::Path) -> Vec<(usize, u32)> {
    let Ok(entries) = std::fs::read_dir(sys_cpu_dir) else {
        return Vec::new();
    };
    let mut capacities = Vec::new();
    let mut max_freqs = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Some(id_str) = name_str.strip_prefix("cpu") else {
            continue;
        };
        let Ok(cpu_id) = id_str.parse::<usize>() else {
            continue;
        };
        let cpu_path = entry.path();
        if let Ok(raw) = std::fs::read_to_string(cpu_path.join("cpu_capacity")) {
            if let Ok(cap) = raw.trim().parse::<u32>() {
                if cap > 0 {
                    capacities.push((cpu_id, cap));
                    continue;
                }
            }
        }
        if let Ok(raw) = std::fs::read_to_string(cpu_path.join("cpufreq").join("cpuinfo_max_freq"))
        {
            if let Ok(freq) = raw.trim().parse::<u32>() {
                if freq > 0 {
                    max_freqs.push((cpu_id, freq));
                }
            }
        }
    }
    let mut chosen = if !capacities.is_empty() {
        capacities
    } else {
        max_freqs
    };
    chosen.sort_unstable_by_key(|&(id, _)| id);
    chosen
}

#[cfg(any(target_os = "android", test))]
fn detect_android_pcore_threads_from_sources(
    sys_cpu_dir: &std::path::Path,
    proc_cpuinfo: Option<&str>,
    available_parallelism: usize,
    thermal: crate::engine::hardware_probe::MobileThermalLevel,
) -> usize {
    let avail = available_parallelism.max(1);
    let caps = read_cpu_capacities_from_sysfs(sys_cpu_dir);
    let cpu_parts = proc_cpuinfo
        .map(parse_proc_cpuinfo_parts)
        .unwrap_or_default();
    if !caps.is_empty() || !cpu_parts.is_empty() {
        let pcores = parse_android_pcore_count_with_parsed_parts(&caps, &cpu_parts, thermal);
        return pcores.clamp(1, avail);
    }
    apply_mobile_thermal_thread_cap(avail, thermal)
}

/// Query Apple Silicon Performance-core count (`hw.perflevel0.physicalcpu`)
/// via `sysctlbyname` on macOS and iOS so CPU worker pools avoid slow E-cores.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn detect_apple_pcore_count() -> Option<usize> {
    let mut val: u32 = 0;
    let mut size = std::mem::size_of::<u32>();
    // SAFETY: NUL-terminated static sysctl name and matching `u32` buffer.
    let rc = unsafe {
        libc::sysctlbyname(
            c"hw.perflevel0.physicalcpu".as_ptr(),
            (&mut val as *mut u32).cast::<libc::c_void>(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 && val > 0 {
        Some(val as usize)
    } else {
        None
    }
}

/// Pure, host-testable Android big.LITTLE and All-Big-Core P-core CPU ID
/// selector combining sysfs capacities/frequencies with `/proc/cpuinfo`
/// `CPU implementer` and `CPU part` identification.
///
/// Unlike [`parse_android_pcore_count_with_cpu_parts`], this preserves the
/// exact kernel CPU indices so Android worker pools can pin threads via
/// `sched_setaffinity` to Performance/Big cores and prevent EAS migration onto
/// slow `Cortex-A510`/`Cortex-A520` Little cores during parallel matvec tiles.
pub fn parse_android_pcore_cpu_ids_with_cpu_parts(
    cpu_capacities: &[(usize, u32)],
    proc_cpuinfo: Option<&str>,
    thermal: crate::engine::hardware_probe::MobileThermalLevel,
) -> Vec<usize> {
    let cpu_parts = proc_cpuinfo
        .map(parse_proc_cpuinfo_parts)
        .unwrap_or_default();
    let mut selected: Vec<(usize, u32)> = Vec::new();
    if cpu_capacities.is_empty() {
        let mut non_little: Vec<usize> = cpu_parts
            .iter()
            .filter(|&&(_, imp, part)| !is_known_arm_little_core(imp, part))
            .map(|&(id, _, _)| id)
            .collect();
        if non_little.is_empty() {
            non_little = cpu_parts.iter().map(|&(id, _, _)| id).collect();
        }
        non_little.sort_unstable();
        non_little.dedup();
        let cap = apply_mobile_thermal_thread_cap(non_little.len().max(1), thermal);
        if non_little.len() > cap {
            // Prefer highest-numbered CPU IDs (Android SoCs place Prime/Big cores at top indices).
            let start = non_little.len() - cap;
            return non_little[start..].to_vec();
        }
        return non_little;
    }

    let parts_by_cpu: std::collections::HashMap<usize, (u32, u32)> = cpu_parts
        .iter()
        .map(|&(cpu_id, imp, part)| (cpu_id, (imp, part)))
        .collect();

    for &(cpu_id, cap) in cpu_capacities {
        match parts_by_cpu.get(&cpu_id) {
            Some(&(imp, part)) if is_known_arm_little_core(imp, part) => {}
            _ => selected.push((cpu_id, cap)),
        }
    }
    if selected.is_empty() {
        selected.extend_from_slice(cpu_capacities);
    }

    // Preserve exact Tensor G6 3-cluster slowest-core exclusion (matching pcore_count).
    let has_dimensity_9500_c1_premium = parts_by_cpu
        .values()
        .any(|&(imp, part)| imp == ARM_CPU_IMPLEMENTER && part == 0xd90);
    let has_tensor_g6_c1 = !has_dimensity_9500_c1_premium
        && selected.iter().any(|&(cpu_id, _)| {
            parts_by_cpu
                .get(&cpu_id)
                .is_some_and(|&(imp, part)| is_tensor_g6_arm_c1_core(imp, part))
        });
    if has_tensor_g6_c1 {
        let mut distinct_caps: Vec<u32> = selected.iter().map(|&(_, cap)| cap).collect();
        distinct_caps.sort_unstable();
        distinct_caps.dedup();
        if distinct_caps.len() >= 3 {
            let min_cap = distinct_caps[0];
            selected.retain(|&(_, cap)| cap > min_cap);
        }
    }

    // If any remaining cores are unknown parts, keep only >= 60% of peak capacity.
    let all_known_big = !selected.is_empty()
        && selected.iter().all(|&(cpu_id, _)| {
            parts_by_cpu
                .get(&cpu_id)
                .is_some_and(|&(imp, part)| is_known_mobile_big_core(imp, part))
        });
    if !all_known_big {
        if let Some(max_cap) = selected.iter().map(|&(_, c)| c).max() {
            let threshold = (max_cap as u64 * 60).div_ceil(100) as u32;
            let filtered: Vec<(usize, u32)> = selected
                .iter()
                .copied()
                .filter(|&(_, c)| c >= threshold)
                .collect();
            if !filtered.is_empty() {
                selected = filtered;
            }
        }
    }

    // Order by highest capacity first (then highest CPU ID) before applying thermal cap.
    selected.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    let max_threads = apply_mobile_thermal_thread_cap(selected.len().max(1), thermal);
    selected.truncate(max_threads);
    let mut ids: Vec<usize> = selected.into_iter().map(|(id, _)| id).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Detect the exact Performance/Big CPU IDs on Android for `sched_setaffinity`
/// worker thread pinning (returns empty on non-Android platforms).
pub fn detect_mobile_pcore_cpu_ids(
    thermal: crate::engine::hardware_probe::MobileThermalLevel,
) -> Vec<usize> {
    #[cfg(target_os = "android")]
    {
        let caps = read_cpu_capacities_from_sysfs(std::path::Path::new("/sys/devices/system/cpu"));
        let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").ok();
        parse_android_pcore_cpu_ids_with_cpu_parts(&caps, cpuinfo.as_deref(), thermal)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = thermal;
        Vec::new()
    }
}

/// Best-effort pin the calling worker thread to Android Performance/Big cores
/// via `sched_setaffinity(0, ...)` so parallel `Q8_0`/`Q4_0` matvec tiles never
/// stall behind `Cortex-A510`/`Cortex-A520` Little cores after waking from
/// `Condvar`. On Apple Silicon (`iOS` / `macOS`), elevates the calling thread's
/// XNU QoS class via `pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE)`
/// (or `QOS_CLASS_USER_INITIATED` under `Serious` thermal pressure) so the kernel
/// schedules CPU SIMD matvecs onto Performance cores instead of Efficiency cores.
/// Safe no-op on other platforms or if affinity/QoS is restricted.
pub fn pin_current_thread_to_mobile_pcores() {
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    {
        // Apple Darwin `<sys/qos.h>` constants:
        // QOS_CLASS_USER_INTERACTIVE = 0x21 (P-cores, highest interactive priority)
        // QOS_CLASS_USER_INITIATED   = 0x19 (P-cores, thermal-respecting)
        // QOS_CLASS_UTILITY          = 0x11 (E-cores under Critical thermal pressure)
        const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
        const QOS_CLASS_USER_INITIATED: u32 = 0x19;
        const QOS_CLASS_UTILITY: u32 = 0x11;
        extern "C" {
            fn pthread_set_qos_class_self_np(
                qos_class: u32,
                relative_priority: libc::c_int,
            ) -> libc::c_int;
        }
        let qos = match current_mobile_thermal_level() {
            crate::engine::hardware_probe::MobileThermalLevel::Nominal
            | crate::engine::hardware_probe::MobileThermalLevel::Fair => QOS_CLASS_USER_INTERACTIVE,
            crate::engine::hardware_probe::MobileThermalLevel::Serious => QOS_CLASS_USER_INITIATED,
            crate::engine::hardware_probe::MobileThermalLevel::Critical => QOS_CLASS_UTILITY,
        };
        // SAFETY: `pthread_set_qos_class_self_np` targets only the calling thread and
        // returns an error code cleanly without side effects if denied.
        unsafe {
            let _ = pthread_set_qos_class_self_np(qos, 0);
        }
    }
    #[cfg(target_os = "android")]
    {
        static PCORE_IDS: std::sync::OnceLock<Vec<usize>> = std::sync::OnceLock::new();
        static AFFINITY_WARNED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        let ids = PCORE_IDS.get_or_init(|| {
            detect_mobile_pcore_cpu_ids(crate::engine::hardware_probe::MobileThermalLevel::Nominal)
        });
        if ids.is_empty() {
            return;
        }
        // SAFETY: `cpu_set_t` is POD and initialized via `CPU_ZERO`; `CPU_SET`
        // is only called for `cpu < CPU_SETSIZE`; `sched_setaffinity(0, ...)`
        // targets only the calling thread.
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            libc::CPU_ZERO(&mut set);
            let mut added = 0usize;
            for &cpu in ids {
                if cpu < libc::CPU_SETSIZE as usize {
                    libc::CPU_SET(cpu, &mut set);
                    added += 1;
                }
            }
            if added > 0 {
                let rc = libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set);
                if rc != 0 && !AFFINITY_WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    tracing::warn!(
                        rc,
                        pcores = ?ids,
                        "Android sched_setaffinity to P-cores was rejected by OS cgroup"
                    );
                }
            }
        }
    }
}

/// Process-wide live mobile thermal level updated by Android `PowerManager`
/// (`OnThermalStatusChangedListener`) or iOS `ProcessInfo.thermalState`.
static LIVE_MOBILE_THERMAL_LEVEL: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Update the live process-wide [`MobileThermalLevel`](crate::engine::hardware_probe::MobileThermalLevel)
/// used by native thread-count resolution and thermal-aware mobile decode caps.
pub fn set_mobile_thermal_level(level: crate::engine::hardware_probe::MobileThermalLevel) {
    use crate::engine::hardware_probe::MobileThermalLevel;
    let code = match level {
        MobileThermalLevel::Nominal => 0u8,
        MobileThermalLevel::Fair => 1u8,
        MobileThermalLevel::Serious => 2u8,
        MobileThermalLevel::Critical => 3u8,
    };
    LIVE_MOBILE_THERMAL_LEVEL.store(code, std::sync::atomic::Ordering::Relaxed);
}

/// Read the latest live [`MobileThermalLevel`](crate::engine::hardware_probe::MobileThermalLevel)
/// reported by the mobile host (defaults to `Nominal`).
pub fn current_mobile_thermal_level() -> crate::engine::hardware_probe::MobileThermalLevel {
    use crate::engine::hardware_probe::MobileThermalLevel;
    match LIVE_MOBILE_THERMAL_LEVEL.load(std::sync::atomic::Ordering::Relaxed) {
        1 => MobileThermalLevel::Fair,
        2 => MobileThermalLevel::Serious,
        3 => MobileThermalLevel::Critical,
        _ => MobileThermalLevel::Nominal,
    }
}

/// Return the calling thread's Linux kernel TID (`gettid`) on Android (`0` elsewhere)
/// so worker pools can register their thread IDs with Android ADPF (`APerformanceHintManager`).
#[inline]
pub fn current_android_tid() -> i32 {
    #[cfg(target_os = "android")]
    {
        // SAFETY: `SYS_gettid` takes no arguments and cannot fail on Linux/Android.
        unsafe { libc::syscall(libc::SYS_gettid) as i32 }
    }
    #[cfg(not(target_os = "android"))]
    {
        0
    }
}

/// RAII guard that pins the calling thread (e.g. main decode Thread 0) to
/// Android Performance/Big cores for the duration of an inference turn and
/// restores its prior CPU affinity mask on `Drop` so host caller threads are
/// never permanently mutated. Safe zero-cost no-op on non-Android platforms.
pub struct MobilePcorePinGuard {
    #[cfg(target_os = "android")]
    prev_mask: Option<libc::cpu_set_t>,
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    prev_qos: Option<(u32, libc::c_int)>,
}

impl MobilePcorePinGuard {
    /// Save the calling thread's current affinity mask (Android) or XNU QoS class
    /// (iOS/macOS) and steer it onto detected P-cores until this guard is dropped.
    pub fn enter() -> Self {
        #[cfg(target_os = "android")]
        {
            let prev_mask = unsafe {
                let mut set: libc::cpu_set_t = std::mem::zeroed();
                if libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set) == 0
                {
                    Some(set)
                } else {
                    None
                }
            };
            pin_current_thread_to_mobile_pcores();
            Self { prev_mask }
        }
        #[cfg(any(target_os = "ios", target_os = "macos"))]
        {
            extern "C" {
                fn pthread_get_qos_class_np(
                    pthread: libc::pthread_t,
                    qos_class: *mut u32,
                    relative_priority: *mut libc::c_int,
                ) -> libc::c_int;
            }
            let prev_qos = unsafe {
                let mut qos: u32 = 0;
                let mut rel: libc::c_int = 0;
                if pthread_get_qos_class_np(libc::pthread_self(), &mut qos, &mut rel) == 0
                    && qos != 0
                {
                    Some((qos, rel))
                } else {
                    None
                }
            };
            pin_current_thread_to_mobile_pcores();
            Self { prev_qos }
        }
        #[cfg(not(any(target_os = "android", target_os = "ios", target_os = "macos")))]
        {
            Self {}
        }
    }
}

impl Drop for MobilePcorePinGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "android")]
        {
            if let Some(ref prev) = self.prev_mask {
                // SAFETY: `prev` was populated by a successful `sched_getaffinity(0, ...)`.
                unsafe {
                    let _ =
                        libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), prev);
                }
            }
        }
        #[cfg(any(target_os = "ios", target_os = "macos"))]
        {
            if let Some((qos, rel)) = self.prev_qos {
                extern "C" {
                    fn pthread_set_qos_class_self_np(
                        qos_class: u32,
                        relative_priority: libc::c_int,
                    ) -> libc::c_int;
                }
                // SAFETY: Restores the calling thread's prior Darwin QoS class captured in `enter()`.
                unsafe {
                    let _ = pthread_set_qos_class_self_np(qos, rel);
                }
            }
        }
    }
}

#[cfg(target_os = "android")]
mod android_adpf {
    use std::ffi::c_void;
    use std::sync::OnceLock;

    type GetManagerFn = unsafe extern "C" fn() -> *mut c_void;
    type CreateSessionFn = unsafe extern "C" fn(*mut c_void, *const i32, usize, i64) -> *mut c_void;
    type ReportActualFn = unsafe extern "C" fn(*mut c_void, i64) -> i32;
    type CloseSessionFn = unsafe extern "C" fn(*mut c_void);

    struct AdpfVtable {
        manager: usize,
        create_session: CreateSessionFn,
        report_actual: ReportActualFn,
        close_session: CloseSessionFn,
    }

    static ADPF_VTABLE: OnceLock<Option<AdpfVtable>> = OnceLock::new();

    fn vtable() -> Option<&'static AdpfVtable> {
        ADPF_VTABLE
            .get_or_init(|| unsafe {
                let lib =
                    libc::dlopen(c"libandroid.so".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
                if lib.is_null() {
                    return None;
                }
                let get_mgr = libc::dlsym(lib, c"APerformanceHint_getManager".as_ptr());
                let create = libc::dlsym(lib, c"APerformanceHint_createSession".as_ptr());
                let report =
                    libc::dlsym(lib, c"APerformanceHint_reportActualWorkDuration".as_ptr());
                let close = libc::dlsym(lib, c"APerformanceHint_closeSession".as_ptr());
                if get_mgr.is_null() || create.is_null() || report.is_null() || close.is_null() {
                    return None;
                }
                let get_mgr_fn: GetManagerFn = std::mem::transmute(get_mgr);
                let manager = get_mgr_fn();
                if manager.is_null() {
                    return None;
                }
                Some(AdpfVtable {
                    manager: manager as usize,
                    create_session: std::mem::transmute(create),
                    report_actual: std::mem::transmute(report),
                    close_session: std::mem::transmute(close),
                })
            })
            .as_ref()
    }

    pub(super) struct AdpfHandle {
        session: *mut c_void,
    }

    impl AdpfHandle {
        pub(super) fn start(tids: &[i32], target_duration_ns: i64) -> Option<Self> {
            if tids.is_empty() || target_duration_ns <= 0 {
                return None;
            }
            let vt = vtable()?;
            // SAFETY: `vt.manager` and `vt.create_session` come from verified `libandroid.so`
            // symbols; `tids` is a valid non-empty slice of kernel TIDs.
            let session = unsafe {
                (vt.create_session)(
                    vt.manager as *mut c_void,
                    tids.as_ptr(),
                    tids.len(),
                    target_duration_ns,
                )
            };
            if session.is_null() {
                None
            } else {
                Some(Self { session })
            }
        }

        pub(super) fn report_actual_ns(&self, actual_ns: i64) {
            if actual_ns <= 0 {
                return;
            }
            if let Some(vt) = vtable() {
                // SAFETY: `self.session` is live until `Drop`.
                unsafe {
                    let _ = (vt.report_actual)(self.session, actual_ns);
                }
            }
        }
    }

    impl Drop for AdpfHandle {
        fn drop(&mut self) {
            if let Some(vt) = vtable() {
                // SAFETY: `self.session` is closed exactly once on `Drop`.
                unsafe {
                    (vt.close_session)(self.session);
                }
            }
        }
    }
}

/// Optional Android Dynamic Performance Framework (`APerformanceHintManager`)
/// session guard loaded dynamically from `libandroid.so` (API 33+, zero
/// compile-time dependency so `minSdk=29` stays ABI-clean). Signals EAS on
/// Pixel/Samsung/MediaTek Android 13–17 devices to boost `uclamp.min` onto
/// Prime/Big cores for decode worker TIDs. Safe no-op on non-Android platforms.
pub struct MobilePerfHintSession {
    #[cfg(target_os = "android")]
    inner: Option<android_adpf::AdpfHandle>,
}

impl MobilePerfHintSession {
    /// Start an ADPF hint session for `tids` targeting `target_duration_ns` per token.
    pub fn start(tids: &[i32], target_duration_ns: i64) -> Self {
        #[cfg(target_os = "android")]
        {
            Self {
                inner: android_adpf::AdpfHandle::start(tids, target_duration_ns),
            }
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = (tids, target_duration_ns);
            Self {}
        }
    }

    /// Report actual measured work duration (in nanoseconds) to Android EAS.
    #[inline]
    pub fn report_actual_ns(&self, actual_ns: i64) {
        #[cfg(target_os = "android")]
        {
            if let Some(ref inner) = self.inner {
                inner.report_actual_ns(actual_ns);
            }
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = actual_ns;
        }
    }
}

/// Query Apple Silicon total physical CPU count (`hw.physicalcpu`) via
/// `sysctlbyname` on macOS and iOS so all-core bandwidth bursts never
/// oversubscribe logical threads.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn detect_apple_physical_cpu_count() -> Option<usize> {
    let mut val: u32 = 0;
    let mut size = std::mem::size_of::<u32>();
    // SAFETY: NUL-terminated static sysctl name and matching `u32` buffer.
    let rc = unsafe {
        libc::sysctlbyname(
            c"hw.physicalcpu".as_ptr(),
            (&mut val as *mut u32).cast::<libc::c_void>(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 && val > 0 {
        Some(val as usize)
    } else {
        None
    }
}

/// Apply the mobile thermal curve for an all-available-cores burst pool
/// (`1..=16` physical cores under `Nominal`/`Fair`, dropping E-cores back to
/// `pcore_threads` under `Serious`, and `1` thread under `Critical`).
#[inline]
pub fn apply_mobile_all_core_thermal_cap(
    total_cores: usize,
    pcore_cores: usize,
    thermal: crate::engine::hardware_probe::MobileThermalLevel,
) -> usize {
    use crate::engine::hardware_probe::MobileThermalLevel;
    let total = total_cores.clamp(1, 16);
    let pcores = pcore_cores.clamp(1, total);
    match thermal {
        MobileThermalLevel::Nominal | MobileThermalLevel::Fair => total,
        MobileThermalLevel::Serious => pcores,
        MobileThermalLevel::Critical => 1,
    }
}

/// Pure, host-testable Android Efficiency/remaining CPU ID selector complementing
/// [`parse_android_pcore_cpu_ids_with_cpu_parts`].
///
/// Returns every reported CPU index that is NOT part of the selected P-core set,
/// sorted ascending, so Tier-1 E-core workers in a 2-tier heterogeneous work-stealing
/// pool can pin strictly to E-cores via `sched_setaffinity` and never preempt P-core
/// workers during all-core memory-bandwidth bursts (`lm_head` / batched prefill).
pub fn parse_android_ecore_cpu_ids_with_cpu_parts(
    cpu_capacities: &[(usize, u32)],
    proc_cpuinfo: Option<&str>,
    thermal: crate::engine::hardware_probe::MobileThermalLevel,
) -> Vec<usize> {
    let pcores = parse_android_pcore_cpu_ids_with_cpu_parts(cpu_capacities, proc_cpuinfo, thermal);
    let mut all_ids: Vec<usize> = cpu_capacities.iter().map(|&(id, _)| id).collect();
    if let Some(info) = proc_cpuinfo {
        for (id, _, _) in parse_proc_cpuinfo_parts(info) {
            all_ids.push(id);
        }
    }
    all_ids.sort_unstable();
    all_ids.dedup();
    all_ids.retain(|id| !pcores.contains(id));
    all_ids
}

/// Detect the exact Efficiency/secondary CPU IDs on Android for Tier-1 worker
/// pinning in heterogeneous all-core pools (returns empty on non-Android platforms
/// or All-Big-Core SoCs where every core is a Performance/Prime core).
pub fn detect_mobile_ecore_cpu_ids(
    thermal: crate::engine::hardware_probe::MobileThermalLevel,
) -> Vec<usize> {
    #[cfg(target_os = "android")]
    {
        let caps = read_cpu_capacities_from_sysfs(std::path::Path::new("/sys/devices/system/cpu"));
        let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").ok();
        parse_android_ecore_cpu_ids_with_cpu_parts(&caps, cpuinfo.as_deref(), thermal)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = thermal;
        Vec::new()
    }
}

/// Best-effort pin a Tier-1 heterogeneous worker thread strictly to Android
/// Efficiency/secondary cores (`sched_setaffinity(0, ...)`) so all-core memory
/// bandwidth bursts (`lm_head` / batched prefill) utilize every physical core
/// without ever preempting Tier-0 P-core workers. On All-Big-Core SoCs (empty
/// E-core list) or non-Android platforms, falls back cleanly to P-core pinning / no-op.
pub fn pin_current_thread_to_mobile_ecores() {
    #[cfg(any(target_os = "ios", target_os = "macos"))]
    {
        const QOS_CLASS_UTILITY: u32 = 0x11;
        extern "C" {
            fn pthread_set_qos_class_self_np(
                qos_class: u32,
                relative_priority: libc::c_int,
            ) -> libc::c_int;
        }
        // SAFETY: `pthread_set_qos_class_self_np` targets only the calling thread.
        unsafe {
            let _ = pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0);
        }
    }
    #[cfg(target_os = "android")]
    {
        static ECORE_IDS: std::sync::OnceLock<Vec<usize>> = std::sync::OnceLock::new();
        static ECORE_AFFINITY_WARNED: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        let ids = ECORE_IDS.get_or_init(|| {
            detect_mobile_ecore_cpu_ids(crate::engine::hardware_probe::MobileThermalLevel::Nominal)
        });
        if ids.is_empty() {
            // All-Big-Core SoC (e.g. Dimensity 9400+/9500 or Snapdragon 8 Elite):
            // pin to the P-core set instead.
            pin_current_thread_to_mobile_pcores();
            return;
        }
        // SAFETY: `cpu_set_t` is POD and initialized via `CPU_ZERO`; `CPU_SET`
        // is only called for `cpu < CPU_SETSIZE`; `sched_setaffinity(0, ...)`
        // targets only the calling thread.
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            libc::CPU_ZERO(&mut set);
            let mut added = 0usize;
            for &cpu in ids {
                if cpu < libc::CPU_SETSIZE as usize {
                    libc::CPU_SET(cpu, &mut set);
                    added += 1;
                }
            }
            if added > 0 {
                let rc = libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &set);
                if rc != 0
                    && !ECORE_AFFINITY_WARNED.swap(true, std::sync::atomic::Ordering::Relaxed)
                {
                    tracing::warn!(
                        rc,
                        ecores = ?ids,
                        "Android sched_setaffinity to E-cores was rejected by OS cgroup"
                    );
                }
            }
        }
    }
}

/// Detect the recommended all-available-cores thread count (`1..=16`) for
/// dynamic work-stealing memory-bandwidth-bound bursts (`lm_head`, large FFN on
/// 2-P-core mid-range phones, and batched prompt prefill) under `thermal`.
///
/// Unlike [`detect_mobile_pcore_threads`] (which stays strictly on Performance/Big
/// cores `1..=8` for low-latency per-layer matvecs), this unlocks ALL available
/// physical cores on the device (e.g. all 8 cores on Moto G71 / Galaxy M32 /
/// Pixel 7–10 / Galaxy S23–S26, all 10 cores on Exynos 2400 Galaxy S24, all 6–16
/// physical cores on Apple Silicon) under `Nominal`/`Fair` thermals, stepping down
/// to P-cores under `Serious` and `1` under `Critical`.
pub fn detect_mobile_all_core_threads(
    thermal: crate::engine::hardware_probe::MobileThermalLevel,
) -> usize {
    let avail = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .max(1);
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    let total = detect_apple_physical_cpu_count()
        .map(|p| p.clamp(1, avail))
        .unwrap_or(avail);
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    let total = avail;
    let pcores = detect_mobile_pcore_threads(thermal);
    apply_mobile_all_core_thermal_cap(total, pcores, thermal)
}

/// Detect the recommended mobile Performance-core thread count for parallel
/// quantized matvec execution under the given [`MobileThermalLevel`](crate::engine::hardware_probe::MobileThermalLevel).
///
/// - On Android, inspects `/sys/devices/system/cpu/cpu*/cpu_capacity` (falling
///   back to `cpufreq/cpuinfo_max_freq`) together with `/proc/cpuinfo` CPU part
///   IDs, delegates to [`parse_android_pcore_count_with_cpu_parts`], and clamps
///   to [`std::thread::available_parallelism`] so worker threads never
///   oversubscribe Android's cgroup cpuset.
/// - On iOS and macOS (Apple Silicon), queries `sysctlbyname("hw.perflevel0.physicalcpu")`
///   so CPU-SIMD matvecs stay exclusively on Performance cores (avoiding E-core
///   straggler barriers on A15/A18 Pro/A19 Pro/M-series SoCs), with the same
///   thermal throttling curve.
/// - On other platforms, uses [`std::thread::available_parallelism`] clamped to
///   `1..=8` with the same thermal throttling curve.
pub fn detect_mobile_pcore_threads(
    thermal: crate::engine::hardware_probe::MobileThermalLevel,
) -> usize {
    let avail = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .max(1);
    #[cfg(target_os = "android")]
    {
        let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").ok();
        detect_android_pcore_threads_from_sources(
            std::path::Path::new("/sys/devices/system/cpu"),
            cpuinfo.as_deref(),
            avail,
            thermal,
        )
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        let pcores = detect_apple_pcore_count()
            .map(|p| p.clamp(1, avail))
            .unwrap_or(avail);
        apply_mobile_thermal_thread_cap(pcores, thermal)
    }
    #[cfg(not(any(target_os = "android", target_os = "macos", target_os = "ios")))]
    {
        apply_mobile_thermal_thread_cap(avail, thermal)
    }
}

/// Parse a Linux sysfs cpulist string (e.g. `"0-7,16,18-21"`) into a set of CPU IDs.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_linux_cpulist(spec: &str) -> std::collections::HashSet<usize> {
    let mut set = std::collections::HashSet::new();
    for part in spec.trim().split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((start_s, end_s)) = part.split_once('-') {
            if let (Ok(start), Ok(end)) = (
                start_s.trim().parse::<usize>(),
                end_s.trim().parse::<usize>(),
            ) {
                if start <= end && end.saturating_sub(start) <= 16_384 {
                    for id in start..=end {
                        set.insert(id);
                    }
                }
            }
        } else if let Ok(id) = part.parse::<usize>() {
            set.insert(id);
        }
    }
    set
}

#[cfg(any(target_os = "linux", test))]
fn read_trimmed_usize(path: &std::path::Path) -> Option<usize> {
    std::fs::read_to_string(path)
        .ok()?
        .trim()
        .parse::<usize>()
        .ok()
}

#[cfg(any(target_os = "linux", test))]
fn read_trimmed_u32(path: &std::path::Path) -> Option<u32> {
    std::fs::read_to_string(path)
        .ok()?
        .trim()
        .parse::<u32>()
        .ok()
}

#[cfg(any(target_os = "linux", test))]
fn detect_linux_pcore_threads_from_sources(
    sys_devices_dir: &std::path::Path,
    allowed_cpus: Option<&std::collections::HashSet<usize>>,
    available_parallelism: usize,
) -> usize {
    use std::collections::BTreeMap;

    let avail = available_parallelism.max(1);
    let sys_cpu_dir = sys_devices_dir.join("system").join("cpu");
    let Ok(entries) = std::fs::read_dir(&sys_cpu_dir) else {
        return avail;
    };

    #[derive(Default)]
    struct PhysicalCoreInfo {
        logical_cpus: Vec<usize>,
        max_capacity: Option<u32>,
        max_freq_khz: Option<u32>,
    }

    let mut cores: BTreeMap<(usize, usize), PhysicalCoreInfo> = BTreeMap::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        let Some(id_str) = name_str.strip_prefix("cpu") else {
            continue;
        };
        let Ok(cpu_id) = id_str.parse::<usize>() else {
            continue;
        };
        let cpu_path = entry.path();
        if let Ok(online) = std::fs::read_to_string(cpu_path.join("online")) {
            if online.trim() == "0" {
                continue;
            }
        }
        if allowed_cpus.is_some_and(|allowed| !allowed.contains(&cpu_id)) {
            continue;
        }

        let topo_dir = cpu_path.join("topology");
        let pkg_id = read_trimmed_usize(&topo_dir.join("physical_package_id")).unwrap_or(0);
        let core_id = read_trimmed_usize(&topo_dir.join("core_id"))
            .or_else(|| {
                std::fs::read_to_string(topo_dir.join("core_cpus_list"))
                    .ok()
                    .and_then(|s| parse_linux_cpulist(&s).into_iter().min())
            })
            .or_else(|| {
                std::fs::read_to_string(topo_dir.join("thread_siblings_list"))
                    .ok()
                    .and_then(|s| parse_linux_cpulist(&s).into_iter().min())
            })
            .unwrap_or(cpu_id);

        let cap = read_trimmed_u32(&cpu_path.join("cpu_capacity")).filter(|&c| c > 0);
        let freq =
            read_trimmed_u32(&cpu_path.join("cpufreq").join("cpuinfo_max_freq")).filter(|&f| f > 0);

        let entry = cores.entry((pkg_id, core_id)).or_default();
        entry.logical_cpus.push(cpu_id);
        if let Some(c) = cap {
            entry.max_capacity = Some(entry.max_capacity.map_or(c, |prev| prev.max(c)));
        }
        if let Some(f) = freq {
            entry.max_freq_khz = Some(entry.max_freq_khz.map_or(f, |prev| prev.max(f)));
        }
    }

    if cores.is_empty() {
        return avail;
    }

    // 1. Intel hybrid PMU sysfs (`/sys/devices/cpu_core/cpus`) directly lists P-core CPUs.
    if let Ok(pmu_cpus_raw) = std::fs::read_to_string(sys_devices_dir.join("cpu_core").join("cpus"))
    {
        let pmu_pcores = parse_linux_cpulist(&pmu_cpus_raw);
        if !pmu_pcores.is_empty() {
            let count = cores
                .values()
                .filter(|c| c.logical_cpus.iter().any(|id| pmu_pcores.contains(id)))
                .count();
            if count > 0 {
                return count.clamp(1, avail);
            }
        }
    }

    // 2. Heterogeneous ARM/RISC-V `cpu_capacity` (keep cores >= 60% of max capacity).
    let caps: Vec<u32> = cores.values().filter_map(|c| c.max_capacity).collect();
    if caps.len() == cores.len() {
        let max_cap = caps.iter().copied().max().unwrap_or(0);
        let min_cap = caps.iter().copied().min().unwrap_or(0);
        if max_cap > min_cap && max_cap > 0 {
            let count = caps
                .iter()
                .filter(|&&c| u64::from(c) * 100 >= u64::from(max_cap) * 60)
                .count();
            if count > 0 {
                return count.clamp(1, avail);
            }
        }
    }

    // 3. Heterogeneous `cpuinfo_max_freq` (80% threshold excludes Intel E-cores at ~74%
    //    while retaining homogeneous boost-binned P-cores).
    let freqs: Vec<u32> = cores.values().filter_map(|c| c.max_freq_khz).collect();
    if freqs.len() == cores.len() {
        let max_freq = freqs.iter().copied().max().unwrap_or(0);
        let min_freq = freqs.iter().copied().min().unwrap_or(0);
        if max_freq > min_freq && max_freq > 0 {
            let count = freqs
                .iter()
                .filter(|&&f| u64::from(f) * 100 >= u64::from(max_freq) * 80)
                .count();
            if count > 0 {
                return count.clamp(1, avail);
            }
        }
    }

    // 4. Homogeneous or freq-agnostic topology: physical cores (SMT deduplicated).
    cores.len().clamp(1, avail)
}

#[cfg(target_os = "linux")]
fn linux_sched_allowed_cpus() -> Option<std::collections::HashSet<usize>> {
    // SAFETY: `cpu_set_t` is POD and zero-initialized before `sched_getaffinity`.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &mut set) != 0 {
            return None;
        }
        let mut allowed = std::collections::HashSet::new();
        for cpu in 0..libc::CPU_SETSIZE as usize {
            if libc::CPU_ISSET(cpu, &set) {
                allowed.insert(cpu);
            }
        }
        (!allowed.is_empty()).then_some(allowed)
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn query_sysctl_u32(name: &std::ffi::CStr) -> Option<usize> {
    let mut val: libc::c_int = 0;
    let mut len = std::mem::size_of::<libc::c_int>();
    // SAFETY: `name` is NUL-terminated and `val`/`len` are valid stack pointers.
    let rc = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            (&mut val as *mut libc::c_int).cast::<libc::c_void>(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (rc == 0 && len == std::mem::size_of::<libc::c_int>() && val > 0).then_some(val as usize)
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn select_windows_pcore_efficiency_classes(classes: &[u8]) -> Option<usize> {
    let max_eff = classes.iter().copied().max()?;
    let count = classes.iter().filter(|&&eff| eff == max_eff).count();
    (count > 0).then_some(count)
}

/// Parse raw `SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX` bytes returned by
/// `GetLogicalProcessorInformationEx(RelationProcessorCore, ...)` on Windows.
///
/// Layout per record (`winnt.h` on 32-bit and 64-bit Windows):
/// - `0..4`: `Relationship` (`u32`, `0 == RelationProcessorCore`)
/// - `4..8`: `Size` (`u32`, `>= 32`)
/// - `8`: `Processor.Flags` (`u8`)
/// - `9`: `Processor.EfficiencyClass` (`u8`)
#[cfg(any(target_os = "windows", test))]
pub(crate) fn parse_windows_processor_core_info(buf: &[u8]) -> Option<usize> {
    const RELATION_PROCESSOR_CORE: u32 = 0;
    const MIN_RECORD_BYTES: usize = 32;

    let mut classes = Vec::new();
    let mut offset = 0usize;
    while offset.checked_add(8).is_some_and(|end| end <= buf.len()) {
        let relationship = u32::from_le_bytes([
            buf[offset],
            buf[offset + 1],
            buf[offset + 2],
            buf[offset + 3],
        ]);
        let size = u32::from_le_bytes([
            buf[offset + 4],
            buf[offset + 5],
            buf[offset + 6],
            buf[offset + 7],
        ]) as usize;
        if size < MIN_RECORD_BYTES || offset.checked_add(size).is_none_or(|end| end > buf.len()) {
            break;
        }
        if relationship == RELATION_PROCESSOR_CORE {
            classes.push(buf[offset + 9]);
        }
        offset += size;
    }
    select_windows_pcore_efficiency_classes(&classes)
}

#[cfg(target_os = "windows")]
fn detect_windows_pcore_threads(avail: usize) -> usize {
    const RELATION_PROCESSOR_CORE: u32 = 0;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLogicalProcessorInformationEx(
            relationship_type: u32,
            buffer: *mut u8,
            returned_length: *mut u32,
        ) -> i32;
    }

    let mut len: u32 = 0;
    // SAFETY: First probe call with null buffer queries required byte count.
    unsafe {
        GetLogicalProcessorInformationEx(RELATION_PROCESSOR_CORE, std::ptr::null_mut(), &mut len);
    }
    if len == 0 {
        return avail;
    }
    let mut words = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: `words` is 8-byte aligned and sized to `len` bytes.
    let ok = unsafe {
        GetLogicalProcessorInformationEx(
            RELATION_PROCESSOR_CORE,
            words.as_mut_ptr().cast::<u8>(),
            &mut len,
        )
    };
    if ok == 0 || len == 0 {
        return avail;
    }
    // SAFETY: `GetLogicalProcessorInformationEx` populated `len` bytes inside `words`.
    let bytes = unsafe {
        std::slice::from_raw_parts(
            words.as_ptr().cast::<u8>(),
            (len as usize).min(words.len() * 8),
        )
    };
    parse_windows_processor_core_info(bytes)
        .unwrap_or(avail)
        .clamp(1, avail)
}

/// Detect the number of physical Performance cores (P-cores) available on the
/// current OS/CPU topology, excluding SMT/Hyper-Threading siblings and
/// lower-throughput Efficiency cores, clamped to `1..=available_parallelism()`.
///
/// - **Android**: delegates to [`detect_mobile_pcore_threads`] at nominal thermal level.
/// - **macOS / iOS**: queries `sysctlbyname("hw.perflevel0.physicalcpu")`
///   (Apple Silicon P-cores) falling back to `"hw.physicalcpu"`.
/// - **Linux**: inspects `/sys/devices/cpu_core/cpus`, SMT `core_id` +
///   `physical_package_id` deduplication, `cpu_capacity` / `cpuinfo_max_freq`,
///   and `sched_getaffinity`.
/// - **Windows**: queries `GetLogicalProcessorInformationEx(RelationProcessorCore)`
///   via inline `extern "system"` FFI and counts physical cores at max `EfficiencyClass`.
pub fn detect_physical_pcore_threads() -> usize {
    let avail = std::thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .max(1);
    #[cfg(target_os = "android")]
    {
        detect_mobile_pcore_threads(crate::engine::hardware_probe::MobileThermalLevel::Nominal)
            .clamp(1, avail)
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        query_sysctl_u32(c"hw.perflevel0.physicalcpu")
            .or_else(|| query_sysctl_u32(c"hw.physicalcpu"))
            .unwrap_or(avail)
            .clamp(1, avail)
    }
    #[cfg(target_os = "linux")]
    {
        let allowed = linux_sched_allowed_cpus();
        detect_linux_pcore_threads_from_sources(
            std::path::Path::new("/sys/devices"),
            allowed.as_ref(),
            avail,
        )
    }
    #[cfg(target_os = "windows")]
    {
        detect_windows_pcore_threads(avail)
    }
    #[cfg(not(any(
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "linux",
        target_os = "windows"
    )))]
    {
        avail
    }
}

/// Advise the OS kernel (`libc::madvise(..., MADV_DONTNEED)` on Unix) that
/// clean file-backed `mmap` pages in `[ptr .. ptr + len)` can be immediately
/// reclaimed (for example when hot-swapping between FunctionGemma 270M and
/// LFM3-1.7B GSQ-RCO under iOS Jetsam / Android LMKD memory pressure).
///
/// Operates strictly on the interior page-aligned subspan contained within
/// `[ptr .. ptr + len)` so neighbouring allocations sharing partial leading or
/// trailing pages are never disturbed. Returns `true` if `madvise` succeeded on
/// at least one whole page, and `false` (safe no-op) on Windows, null pointers,
/// or spans containing no complete OS page.
///
/// Note: Callers should pass only read-only file-backed `mmap` weight regions
/// (never anonymous writable heap memory, which Linux zeroes on `MADV_DONTNEED`).
#[allow(clippy::not_unsafe_ptr_arg_deref)]
pub fn advise_weight_region_dontneed(ptr: *const u8, len: usize) -> bool {
    #[cfg(unix)]
    {
        if ptr.is_null() || len == 0 {
            return false;
        }
        // SAFETY: `sysconf(_SC_PAGESIZE)` is a thread-safe POSIX query.
        let ps = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if ps <= 0 {
            return false;
        }
        let page_size = ps as usize;
        if !page_size.is_power_of_two() || len < page_size {
            return false;
        }
        let start = ptr as usize;
        let Some(end) = start.checked_add(len) else {
            return false;
        };
        let mask = page_size - 1;
        let Some(aligned_start) = start.checked_add(mask).map(|v| v & !mask) else {
            return false;
        };
        let aligned_end = end & !mask;
        if aligned_end <= aligned_start {
            return false;
        }
        let aligned_len = aligned_end - aligned_start;
        // SAFETY: `[aligned_start .. aligned_start + aligned_len)` is a
        // page-aligned interior subspan of `[ptr .. ptr + len)`. `madvise` with
        // `MADV_DONTNEED` advises the kernel VM subsystem without dereferencing
        // memory in userspace; invalid/unmapped addresses return an error code.
        unsafe {
            libc::madvise(
                aligned_start as *mut libc::c_void,
                aligned_len,
                libc::MADV_DONTNEED,
            ) == 0
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (ptr, len);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        fn next_f32(&mut self, lo: f32, hi: f32) -> f32 {
            let u = ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32);
            lo + (hi - lo) * u
        }
    }

    fn host_test_isas() -> Vec<CpuIsa> {
        #[allow(unused_mut)]
        let mut isas = vec![CpuIsa::Scalar];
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
        #[cfg(target_arch = "aarch64")]
        {
            if std::arch::is_aarch64_feature_detected!("neon") {
                isas.push(CpuIsa::Arm64Neon);
            }
            if std::arch::is_aarch64_feature_detected!("dotprod") {
                isas.push(CpuIsa::Arm64NeonDotProd);
            }
        }
        isas
    }

    #[test]
    fn resolve_cpu_isa_honors_overrides_safely() {
        assert_eq!(resolve_cpu_isa(Some("scalar")), CpuIsa::Scalar);
        assert_eq!(resolve_cpu_isa(Some("portable")), CpuIsa::Scalar);
        assert_eq!(resolve_cpu_isa(Some("SCALAR")), CpuIsa::Scalar);
        let hw = detect_hw_cpu_isa();
        assert_eq!(resolve_cpu_isa(None), hw);
        assert_eq!(resolve_cpu_isa(Some("unknown-tier")), hw);

        assert_eq!(parse_requested_cpu_isa("scalar"), Some(CpuIsa::Scalar));
        assert_eq!(
            parse_requested_cpu_isa("AVX512"),
            Some(CpuIsa::X86Avx512Vnni)
        );
        assert_eq!(parse_requested_cpu_isa("sme2"), Some(CpuIsa::Arm64Sme2));
        assert_eq!(parse_requested_cpu_isa("bogus"), None);

        assert!(cpu_isa_supports_tier(
            CpuIsa::Arm64Sme2,
            CpuIsa::Arm64NeonI8mm
        ));
        assert!(cpu_isa_supports_tier(CpuIsa::Arm64Sme2, CpuIsa::Scalar));
        assert!(!cpu_isa_supports_tier(
            CpuIsa::Arm64NeonDotProd,
            CpuIsa::Arm64Sme2
        ));
        assert!(!cpu_isa_supports_tier(
            CpuIsa::Arm64NeonDotProd,
            CpuIsa::X86Avx512Vnni
        ));
        assert!(cpu_isa_supports_tier(
            CpuIsa::X86Avx512Vnni,
            CpuIsa::X86Avx2Fma
        ));
        assert!(!cpu_isa_supports_tier(
            CpuIsa::X86Avx2Fma,
            CpuIsa::X86Avx512Vnni
        ));
        assert!(!cpu_isa_supports_tier(
            CpuIsa::X86Avx512Vnni,
            CpuIsa::Arm64Neon
        ));
        assert!(host_supports_cpu_isa(CpuIsa::Scalar));
        assert!(host_supports_cpu_isa(hw));

        #[cfg(target_arch = "x86_64")]
        {
            if matches!(hw, CpuIsa::X86Avx2Fma | CpuIsa::X86Avx512Vnni) {
                assert_eq!(resolve_cpu_isa(Some("avx2")), CpuIsa::X86Avx2Fma);
                assert_eq!(resolve_cpu_isa(Some("avx2-fma")), CpuIsa::X86Avx2Fma);
            }
            if hw == CpuIsa::X86Avx512Vnni {
                assert_eq!(resolve_cpu_isa(Some("avx512")), CpuIsa::X86Avx512Vnni);
                assert_eq!(resolve_cpu_isa(Some("avx512-vnni")), CpuIsa::X86Avx512Vnni);
            }
        }
        #[cfg(target_arch = "aarch64")]
        {
            if matches!(
                hw,
                CpuIsa::Arm64Neon
                    | CpuIsa::Arm64NeonDotProd
                    | CpuIsa::Arm64NeonI8mm
                    | CpuIsa::Arm64Sme2
            ) {
                assert_eq!(resolve_cpu_isa(Some("neon")), CpuIsa::Arm64Neon);
            }
        }
    }

    #[test]
    fn dot_f32_slice_simd_parity_across_lengths() {
        let mut rng = Rng::new(0x5120_F320);
        let isas = host_test_isas();
        for &len in &[0usize, 1, 7, 8, 9, 15, 16, 17, 24, 31, 32, 33, 47, 64, 513] {
            let a: Vec<f32> = (0..len).map(|_| rng.next_f32(-1.5, 1.5)).collect();
            let b: Vec<f32> = (0..len).map(|_| rng.next_f32(-1.5, 1.5)).collect();
            let ref_val = dot_f32_slice(&a, &b, CpuIsa::Scalar);
            let tol = ref_val.abs() * 1e-5 + 1e-5;
            for &isa in &isas {
                let got = dot_f32_slice(&a, &b, isa);
                assert!(
                    (got - ref_val).abs() <= tol,
                    "dot_f32_slice len={len} isa={isa:?}: got={got} ref={ref_val}"
                );
            }
        }
    }

    #[test]
    fn quant_f32_dots_simd_parity() {
        let mut rng = Rng::new(0xA512_C0DE);
        let cols = 512usize;
        let x: Vec<f32> = (0..cols).map(|_| rng.next_f32(-1.25, 1.25)).collect();
        let isas = host_test_isas();

        // Q8_0
        let mut q8_raw = Vec::new();
        for _ in 0..(cols / QK_Q8_0) {
            let chunk: [f32; QK_Q8_0] = core::array::from_fn(|_| rng.next_f32(-1.0, 1.0));
            q8_raw.extend_from_slice(&quantize_q8_0_block(&chunk));
        }
        let q8_ref = vec_dot_q8_0_f32(&q8_raw, &x, CpuIsa::Scalar).unwrap();
        for &isa in &isas {
            let got = vec_dot_q8_0_f32(&q8_raw, &x, isa).unwrap();
            let tol = q8_ref.abs() * 1e-5 + 1e-5;
            assert!(
                (got - q8_ref).abs() <= tol,
                "vec_dot_q8_0_f32 {isa:?}: got={got} ref={q8_ref}"
            );
        }

        // Q4_0
        let mut q4_raw = Vec::new();
        for _ in 0..(cols / QK_Q4_0) {
            let chunk: [f32; QK_Q4_0] = core::array::from_fn(|_| rng.next_f32(-1.0, 1.0));
            q4_raw.extend_from_slice(&quantize_q4_0_block(&chunk));
        }
        let q4_ref = vec_dot_q4_0_f32(&q4_raw, &x, CpuIsa::Scalar).unwrap();
        for &isa in &isas {
            let got = vec_dot_q4_0_f32(&q4_raw, &x, isa).unwrap();
            let tol = q4_ref.abs() * 1e-5 + 1e-5;
            assert!(
                (got - q4_ref).abs() <= tol,
                "vec_dot_q4_0_f32 {isa:?}: got={got} ref={q4_ref}"
            );
        }

        // PTQ1_0
        let mut ptq_raw = Vec::new();
        for _ in 0..(cols / QK_PTQ1_0) {
            let trits: [i8; QK_PTQ1_0] = core::array::from_fn(|_| (rng.next_u64() % 3) as i8 - 1);
            ptq_raw.extend_from_slice(&pack_ptq1_0_block(&trits, rng.next_f32(-0.75, 0.75)));
        }
        let ptq_ref = vec_dot_ptq1_0_f32(&ptq_raw, &x, CpuIsa::Scalar).unwrap();
        for &isa in &isas {
            let got = vec_dot_ptq1_0_f32(&ptq_raw, &x, isa).unwrap();
            let tol = ptq_ref.abs() * 1e-5 + 1e-5;
            assert!(
                (got - ptq_ref).abs() <= tol,
                "vec_dot_ptq1_0_f32 {isa:?}: got={got} ref={ptq_ref}"
            );
        }

        // Q6_K
        let mut q6_raw = vec![0u8; (cols / QK_Q6_K) * BYTES_Q6_K];
        for b in 0..(cols / QK_Q6_K) {
            let blk = &mut q6_raw[b * BYTES_Q6_K..(b + 1) * BYTES_Q6_K];
            for byte in blk.iter_mut() {
                *byte = (rng.next_u64() >> 24) as u8;
            }
            let d_bytes = f32_to_f16(rng.next_f32(-0.5, 0.5)).to_le_bytes();
            blk[208] = d_bytes[0];
            blk[209] = d_bytes[1];
        }
        let q6_ref = vec_dot_q6_k_f32(&q6_raw, &x, CpuIsa::Scalar).unwrap();
        for &isa in &isas {
            let got = vec_dot_q6_k_f32(&q6_raw, &x, isa).unwrap();
            let tol = q6_ref.abs() * 1e-5 + 1e-5;
            assert!(
                (got - q6_ref).abs() <= tol,
                "vec_dot_q6_k_f32 {isa:?}: got={got} ref={q6_ref}"
            );
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[test]
    fn f16_to_f32_avx512_exact_for_all_non_nan() {
        if !host_has_avx512_vnni() {
            return;
        }
        for bits in 0u16..=u16::MAX {
            let exp = (bits >> 10) & 0x1f;
            let frac = bits & 0x03ff;
            if exp == 31 && frac != 0 {
                continue; // NaN payload canonicalization differs across F16C/software
            }
            let sw = f16_to_f32(bits);
            // SAFETY: host_has_avx512_vnni() verified AVX-512F above.
            let hw = unsafe { f16_to_f32_avx512(bits) };
            assert_eq!(
                hw.to_bits(),
                sw.to_bits(),
                "f16_to_f32_avx512 mismatch for bits={bits:#06x}: hw={hw} sw={sw}"
            );
        }
    }

    #[test]
    fn vec_dot_q4_0_f32_exact_dequant_and_simd_parity_across_head_dims() {
        let mut rng = Rng::new(0x0004_0D07);
        let isas = host_test_isas();

        for &dim in &[0usize, 32, 64, 96, 128, 256, 384, 512] {
            let n_blocks = dim / QK_Q4_0;
            let mut q4_raw = Vec::with_capacity(n_blocks * BYTES_Q4_0);
            let mut deq_full = vec![0.0f32; dim];
            for b in 0..n_blocks {
                let chunk: [f32; QK_Q4_0] = core::array::from_fn(|_| rng.next_f32(-3.0, 3.0));
                let blk = quantize_q4_0_block(&chunk);
                let mut deq_blk = [0.0f32; QK_Q4_0];
                dequantize_q4_0_block(&blk, &mut deq_blk);
                deq_full[b * QK_Q4_0..(b + 1) * QK_Q4_0].copy_from_slice(&deq_blk);
                q4_raw.extend_from_slice(&blk);
            }
            let x: Vec<f32> = (0..dim).map(|_| rng.next_f32(-2.0, 2.0)).collect();
            let deq_ref = dot_f32_slice(&deq_full, &x, CpuIsa::Scalar);
            let scalar_got = vec_dot_q4_0_f32(&q4_raw, &x, CpuIsa::Scalar).unwrap();
            let tol = deq_ref.abs() * 1e-5 + 1e-5;
            assert!(
                (scalar_got - deq_ref).abs() <= tol,
                "vec_dot_q4_0_f32 scalar vs dequant dim={dim}: got={scalar_got} ref={deq_ref}"
            );

            for &isa in &isas {
                let got = vec_dot_q4_0_f32(&q4_raw, &x, isa).unwrap();
                assert!(
                    (got - deq_ref).abs() <= tol,
                    "vec_dot_q4_0_f32 {isa:?} vs dequant dim={dim}: got={got} ref={deq_ref}"
                );
                assert!(
                    (got - scalar_got).abs() <= tol,
                    "vec_dot_q4_0_f32 {isa:?} vs scalar dim={dim}: got={got} scalar={scalar_got}"
                );
            }
        }

        // Validation errors on misaligned byte slices or mismatched x length.
        assert!(vec_dot_q4_0_f32(&[0u8; BYTES_Q4_0 - 1], &[0.0; 32], CpuIsa::Scalar).is_err());
        assert!(vec_dot_q4_0_f32(&[0u8; BYTES_Q4_0], &[0.0; 31], CpuIsa::Scalar).is_err());
        assert!(vec_dot_q4_0_f32(&[0u8; BYTES_Q4_0], &[0.0; 64], CpuIsa::Scalar).is_err());
    }

    #[test]
    fn axpy_q4_0_f32_simd_and_tail_parity_across_head_dims() {
        let mut rng = Rng::new(0x0004_0A49);
        let isas = host_test_isas();

        for &dim in &[
            0usize, 1, 7, 15, 16, 17, 31, 32, 40, 64, 80, 96, 128, 256, 384, 512,
        ] {
            let n_blocks = dim.div_ceil(QK_Q4_0);
            let mut q4_raw = Vec::with_capacity(n_blocks * BYTES_Q4_0);
            let mut deq_full = vec![0.0f32; n_blocks * QK_Q4_0];
            for b in 0..n_blocks {
                let chunk: [f32; QK_Q4_0] = core::array::from_fn(|_| rng.next_f32(-2.5, 2.5));
                let blk = quantize_q4_0_block(&chunk);
                let mut deq_blk = [0.0f32; QK_Q4_0];
                dequantize_q4_0_block(&blk, &mut deq_blk);
                deq_full[b * QK_Q4_0..(b + 1) * QK_Q4_0].copy_from_slice(&deq_blk);
                q4_raw.extend_from_slice(&blk);
            }
            let init: Vec<f32> = (0..dim).map(|_| rng.next_f32(-1.5, 1.5)).collect();

            for &weight in &[0.0f32, 1.0, -0.375, 0.0125] {
                let mut deq_ref = init.clone();
                for (o, &v) in deq_ref.iter_mut().zip(deq_full[..dim].iter()) {
                    *o += weight * v;
                }

                let mut scalar_out = init.clone();
                axpy_q4_0_f32(&q4_raw, weight, &mut scalar_out, CpuIsa::Scalar).unwrap();

                for &isa in &isas {
                    let mut got = init.clone();
                    axpy_q4_0_f32(&q4_raw, weight, &mut got, isa).unwrap();
                    for i in 0..dim {
                        let tol = deq_ref[i].abs() * 1e-5 + 1e-5;
                        assert!(
                            (got[i] - deq_ref[i]).abs() <= tol,
                            "axpy_q4_0_f32 {isa:?} dim={dim} w={weight} idx={i}: got={} ref={}",
                            got[i],
                            deq_ref[i]
                        );
                        assert!(
                            (got[i] - scalar_out[i]).abs() <= tol,
                            "axpy_q4_0_f32 {isa:?} vs scalar dim={dim} w={weight} idx={i}: got={} scalar={}",
                            got[i],
                            scalar_out[i]
                        );
                    }
                }
            }
        }

        // Validation errors on misaligned byte slices or output exceeding block capacity.
        let mut out = [0.0f32; 33];
        assert!(
            axpy_q4_0_f32(&[0u8; BYTES_Q4_0 - 1], 1.0, &mut out[..16], CpuIsa::Scalar).is_err()
        );
        assert!(axpy_q4_0_f32(&[0u8; BYTES_Q4_0], 1.0, &mut out, CpuIsa::Scalar).is_err());
        assert!(axpy_q4_0_f32(&[0u8; BYTES_Q4_0], 0.0, &mut out, CpuIsa::Scalar).is_err());
    }

    #[test]
    fn axpy_q8_0_f32_simd_and_tail_parity_across_head_dims() {
        let mut rng = Rng::new(0x0008_0A49);
        let isas = host_test_isas();

        for &dim in &[0usize, 1, 15, 31, 32, 40, 64, 80, 128, 256, 384, 512] {
            let n_blocks = dim.div_ceil(QK_Q8_0);
            let mut q8_raw = Vec::with_capacity(n_blocks * BYTES_Q8_0);
            let mut deq_full = vec![0.0f32; n_blocks * QK_Q8_0];
            for b in 0..n_blocks {
                let chunk: [f32; QK_Q8_0] = core::array::from_fn(|_| rng.next_f32(-2.5, 2.5));
                let blk = quantize_q8_0_block(&chunk);
                let mut deq_blk = [0.0f32; QK_Q8_0];
                dequantize_q8_0_block(&blk, &mut deq_blk);
                deq_full[b * QK_Q8_0..(b + 1) * QK_Q8_0].copy_from_slice(&deq_blk);
                q8_raw.extend_from_slice(&blk);
            }
            let init: Vec<f32> = (0..dim).map(|_| rng.next_f32(-1.5, 1.5)).collect();
            let weight = 0.625f32;
            let mut deq_ref = init.clone();
            for (o, &v) in deq_ref.iter_mut().zip(deq_full[..dim].iter()) {
                *o += weight * v;
            }

            for &isa in &isas {
                let mut got = init.clone();
                axpy_q8_0_f32(&q8_raw, weight, &mut got, isa).unwrap();
                for i in 0..dim {
                    let tol = deq_ref[i].abs() * 1e-5 + 1e-5;
                    assert!(
                        (got[i] - deq_ref[i]).abs() <= tol,
                        "axpy_q8_0_f32 {isa:?} dim={dim} idx={i}: got={} ref={}",
                        got[i],
                        deq_ref[i]
                    );
                }
            }
        }

        let mut out = [0.0f32; 33];
        assert!(
            axpy_q8_0_f32(&[0u8; BYTES_Q8_0 - 1], 1.0, &mut out[..16], CpuIsa::Scalar).is_err()
        );
        assert!(axpy_q8_0_f32(&[0u8; BYTES_Q8_0], 1.0, &mut out, CpuIsa::Scalar).is_err());
    }

    #[test]
    fn f32_slice_axpy_scale_axpby_simd_parity() {
        let mut rng = Rng::new(0xF32A_49B1);
        let isas = host_test_isas();
        for &len in &[
            0usize, 1, 3, 4, 7, 8, 15, 16, 17, 31, 32, 33, 80, 128, 256, 513,
        ] {
            let init: Vec<f32> = (0..len).map(|_| rng.next_f32(-2.0, 2.0)).collect();
            let src: Vec<f32> = (0..len).map(|_| rng.next_f32(-2.0, 2.0)).collect();
            let alpha = 0.73f32;
            let beta = -0.41f32;

            let mut ref_axpy = init.clone();
            axpy_f32_slice(&mut ref_axpy, &src, beta, CpuIsa::Scalar);

            let mut ref_scale = init.clone();
            scale_f32_slice(&mut ref_scale, alpha, CpuIsa::Scalar);

            let mut ref_axpby = init.clone();
            axpby_f32_slice(&mut ref_axpby, alpha, &src, beta, CpuIsa::Scalar);

            for &isa in &isas {
                let mut got_axpy = init.clone();
                axpy_f32_slice(&mut got_axpy, &src, beta, isa);

                let mut got_scale = init.clone();
                scale_f32_slice(&mut got_scale, alpha, isa);

                let mut got_axpby = init.clone();
                axpby_f32_slice(&mut got_axpby, alpha, &src, beta, isa);

                for i in 0..len {
                    let tol_a = ref_axpy[i].abs() * 1e-5 + 1e-6;
                    assert!(
                        (got_axpy[i] - ref_axpy[i]).abs() <= tol_a,
                        "axpy_f32_slice {isa:?} len={len} idx={i}: got={} ref={}",
                        got_axpy[i],
                        ref_axpy[i]
                    );
                    let tol_s = ref_scale[i].abs() * 1e-5 + 1e-6;
                    assert!(
                        (got_scale[i] - ref_scale[i]).abs() <= tol_s,
                        "scale_f32_slice {isa:?} len={len} idx={i}: got={} ref={}",
                        got_scale[i],
                        ref_scale[i]
                    );
                    let tol_ab = ref_axpby[i].abs() * 1e-5 + 1e-6;
                    assert!(
                        (got_axpby[i] - ref_axpby[i]).abs() <= tol_ab,
                        "axpby_f32_slice {isa:?} len={len} idx={i}: got={} ref={}",
                        got_axpby[i],
                        ref_axpby[i]
                    );
                }
            }
        }
    }

    #[test]
    fn advise_weight_region_dontneed_and_sysfs_capacity_parsing() {
        use crate::engine::hardware_probe::MobileThermalLevel;

        // 1. Null and tiny spans always safely no-op and return false.
        assert!(!advise_weight_region_dontneed(std::ptr::null(), 65_536));
        let tiny = [0xABu8; 64];
        assert!(!advise_weight_region_dontneed(tiny.as_ptr(), 0));
        assert!(!advise_weight_region_dontneed(tiny.as_ptr(), tiny.len()));

        // 2. Real read-only file-backed mmap region returns true on Unix and preserves
        //    file contents when subsequently faulted back in from disk.
        #[cfg(unix)]
        {
            use std::os::unix::io::AsRawFd;

            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join("weights.bin");
            let payload: Vec<u8> = (0..(64 * 1024usize))
                .map(|i| ((i * 31 + 7) & 0xFF) as u8)
                .collect();
            std::fs::write(&path, &payload).expect("write weight file");
            let file = std::fs::File::open(&path).expect("open weight file");
            let map_ptr = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    payload.len(),
                    libc::PROT_READ,
                    libc::MAP_PRIVATE,
                    file.as_raw_fd(),
                    0,
                )
            };
            assert_ne!(map_ptr, libc::MAP_FAILED, "mmap failed");

            let advised = advise_weight_region_dontneed(map_ptr as *const u8, payload.len());
            assert!(advised, "madvise MADV_DONTNEED should succeed on file mmap");

            // Reading back after MADV_DONTNEED cleanly faults original file pages back.
            let mapped_slice =
                unsafe { std::slice::from_raw_parts(map_ptr as *const u8, payload.len()) };
            assert_eq!(mapped_slice, payload.as_slice());

            let rc = unsafe { libc::munmap(map_ptr, payload.len()) };
            assert_eq!(rc, 0, "munmap failed");
        }

        // 3. Synthetic Android sysfs `/sys/devices/system/cpu` directory parsing
        //    (both EAS `cpu_capacity` and `cpufreq/cpuinfo_max_freq` fallback).
        let sys_dir = tempfile::tempdir().expect("sysfs tempdir");
        // Ignore non-CPU directories like `cpufreq` / `cpuidle`.
        std::fs::create_dir_all(sys_dir.path().join("cpuidle")).unwrap();
        let sd8g3_caps = [
            (0usize, 410u32),
            (1, 410),
            (2, 820),
            (3, 820),
            (4, 880),
            (5, 880),
            (6, 880),
            (7, 1024),
        ];
        for (cpu_id, cap) in sd8g3_caps {
            let dir = sys_dir.path().join(format!("cpu{cpu_id}"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("cpu_capacity"), format!("{cap}\n")).unwrap();
        }
        let parsed = read_cpu_capacities_from_sysfs(sys_dir.path());
        assert_eq!(parsed, sd8g3_caps);
        assert_eq!(
            parse_android_pcore_count(&parsed, MobileThermalLevel::Nominal),
            6
        );

        // Fallback to `cpufreq/cpuinfo_max_freq` when `cpu_capacity` is absent.
        let freq_dir = tempfile::tempdir().expect("freq tempdir");
        let tensor_g4_freqs = [
            (0usize, 1_800_000u32),
            (1, 1_800_000),
            (2, 1_800_000),
            (3, 1_800_000),
            (4, 2_600_000),
            (5, 2_600_000),
            (6, 2_600_000),
            (7, 3_100_000),
        ];
        for (cpu_id, khz) in tensor_g4_freqs {
            let dir = freq_dir.path().join(format!("cpu{cpu_id}")).join("cpufreq");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("cpuinfo_max_freq"), format!("{khz}\n")).unwrap();
        }
        let parsed_freq = read_cpu_capacities_from_sysfs(freq_dir.path());
        assert_eq!(parsed_freq, tensor_g4_freqs);
        assert_eq!(
            parse_android_pcore_count(&parsed_freq, MobileThermalLevel::Nominal),
            4
        );
    }

    fn format_arm_proc_cpuinfo(cores: &[(usize, u32, u32)], footer: Option<&str>) -> String {
        let mut out = String::from("Processor\t: AArch64 Processor rev 1 (aarch64)\n");
        for &(cpu_id, implementer, part) in cores {
            out.push_str(&format!(
                "processor\t: {cpu_id}\n\
                 BogoMIPS\t: 49.15\n\
                 Features\t: fp asimd evtstrm aes pmull sha1 sha2 crc32 atomics asimddp i8mm\n\
                 CPU implementer\t: 0x{implementer:02x}\n\
                 CPU architecture: 8\n\
                 CPU variant\t: 0x0\n\
                 CPU part\t: 0x{part:03x}\n\
                 CPU revision\t: 1\n\n"
            ));
        }
        if let Some(extra) = footer {
            out.push_str(extra);
            out.push('\n');
        }
        out
    }

    #[test]
    fn android_flagship_cpu_parts_and_all_big_core_detection() {
        use crate::engine::hardware_probe::MobileThermalLevel;

        // 1. Pixel 9 (Google Tensor G4):
        //    4x Cortex-A520 (0xd80, 1.95 GHz) + 3x Cortex-A720 (0xd81, 2.60 GHz)
        //    + 1x Cortex-X4 (0xd82, 3.105 GHz).
        //    Note: 1.95 / 3.105 = 62.8% >= 60%, so pure max-freq fallback overcounts to 8,
        //    whereas CPU part identification cleanly excludes the 4x Cortex-A520 E-cores.
        let pixel9_freqs = [
            (0usize, 1_950_000u32),
            (1, 1_950_000),
            (2, 1_950_000),
            (3, 1_950_000),
            (4, 2_600_000),
            (5, 2_600_000),
            (6, 2_600_000),
            (7, 3_105_000),
        ];
        let pixel9_parts = [
            (0usize, 0x41u32, 0xd80u32),
            (1, 0x41, 0xd80),
            (2, 0x41, 0xd80),
            (3, 0x41, 0xd80),
            (4, 0x41, 0xd81),
            (5, 0x41, 0xd81),
            (6, 0x41, 0xd81),
            (7, 0x41, 0xd82),
        ];
        let pixel9_cpuinfo = format_arm_proc_cpuinfo(&pixel9_parts, Some("Hardware\t: Tensor G4"));
        assert_eq!(parse_proc_cpuinfo_parts(&pixel9_cpuinfo), pixel9_parts);
        // Backwards-compatible pure capacity/freq parser keeps its exact 60% ratio rule.
        assert_eq!(
            parse_android_pcore_count(&pixel9_freqs, MobileThermalLevel::Nominal),
            8
        );
        // Upgraded CPU-part-aware parser excludes all 4x Cortex-A520 E-cores.
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &pixel9_freqs,
                Some(&pixel9_cpuinfo),
                MobileThermalLevel::Nominal,
            ),
            4
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &pixel9_freqs,
                Some(&pixel9_cpuinfo),
                MobileThermalLevel::Fair,
            ),
            4
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &pixel9_freqs,
                Some(&pixel9_cpuinfo),
                MobileThermalLevel::Serious,
            ),
            2
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &pixel9_freqs,
                Some(&pixel9_cpuinfo),
                MobileThermalLevel::Critical,
            ),
            1
        );
        // Even if Android SELinux blocks all sysfs freq/capacity reads, `/proc/cpuinfo` still resolves 4.
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &[],
                Some(&pixel9_cpuinfo),
                MobileThermalLevel::Nominal,
            ),
            4
        );

        // 2. Galaxy Tab S10 Plus (MediaTek Dimensity 9300+):
        //    4x Cortex-A720 (0xd81, 2.00 GHz) + 3x Cortex-X4 (0xd82, 2.85 GHz)
        //    + 1x Cortex-X4 (0xd82, 3.40 GHz) — ALL 8 CORES ARE BIG CORES!
        //    Note: 2.00 / 3.40 = 58.8% < 60%, which previously dropped the 4x Cortex-A720 cores.
        let tab_s10_freqs = [
            (0usize, 2_000_000u32),
            (1, 2_000_000),
            (2, 2_000_000),
            (3, 2_000_000),
            (4, 2_850_000),
            (5, 2_850_000),
            (6, 2_850_000),
            (7, 3_400_000),
        ];
        let tab_s10_parts = [
            (0usize, 0x41u32, 0xd81u32),
            (1, 0x41, 0xd81),
            (2, 0x41, 0xd81),
            (3, 0x41, 0xd81),
            (4, 0x41, 0xd82),
            (5, 0x41, 0xd82),
            (6, 0x41, 0xd82),
            (7, 0x41, 0xd82),
        ];
        let tab_s10_cpuinfo =
            format_arm_proc_cpuinfo(&tab_s10_parts, Some("Hardware\t: MT6989W/CZA"));
        assert_eq!(parse_proc_cpuinfo_parts(&tab_s10_cpuinfo), tab_s10_parts);
        assert_eq!(
            parse_android_pcore_count(&tab_s10_freqs, MobileThermalLevel::Nominal),
            4
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &tab_s10_freqs,
                Some(&tab_s10_cpuinfo),
                MobileThermalLevel::Nominal,
            ),
            8
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &tab_s10_freqs,
                Some(&tab_s10_cpuinfo),
                MobileThermalLevel::Fair,
            ),
            8
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &tab_s10_freqs,
                Some(&tab_s10_cpuinfo),
                MobileThermalLevel::Serious,
            ),
            4
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &tab_s10_freqs,
                Some(&tab_s10_cpuinfo),
                MobileThermalLevel::Critical,
            ),
            1
        );

        // 3. Galaxy S25 (Snapdragon 8 Elite):
        //    6x Qualcomm Oryon Perf (0x51/0x001, 3.53 GHz) + 2x Qualcomm Oryon Prime (0x51/0x001, 4.47 GHz)
        //    — ALL 8 CORES ARE PERFORMANCE ORYON CORES!
        let s25_freqs = [
            (0usize, 3_532_800u32),
            (1, 3_532_800),
            (2, 3_532_800),
            (3, 3_532_800),
            (4, 3_532_800),
            (5, 3_532_800),
            (6, 4_473_600),
            (7, 4_473_600),
        ];
        let s25_parts: Vec<(usize, u32, u32)> = (0..8).map(|id| (id, 0x51u32, 0x001u32)).collect();
        let s25_cpuinfo = format_arm_proc_cpuinfo(
            &s25_parts,
            Some("Hardware\t: Qualcomm Technologies, Inc Sun"),
        );
        assert_eq!(parse_proc_cpuinfo_parts(&s25_cpuinfo), s25_parts);
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &s25_freqs,
                Some(&s25_cpuinfo),
                MobileThermalLevel::Nominal,
            ),
            8
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &s25_freqs,
                Some(&s25_cpuinfo),
                MobileThermalLevel::Fair,
            ),
            8
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &s25_freqs,
                Some(&s25_cpuinfo),
                MobileThermalLevel::Serious,
            ),
            4
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &s25_freqs,
                Some(&s25_cpuinfo),
                MobileThermalLevel::Critical,
            ),
            1
        );

        // 4. Synthetic Android sysfs + cgroup cpuset clamping: never oversubscribe `available_parallelism`.
        let s25_sysfs = tempfile::tempdir().expect("s25 sysfs tempdir");
        for (cpu_id, khz) in s25_freqs {
            let dir = s25_sysfs
                .path()
                .join(format!("cpu{cpu_id}"))
                .join("cpufreq");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("cpuinfo_max_freq"), format!("{khz}\n")).unwrap();
        }
        assert_eq!(
            detect_android_pcore_threads_from_sources(
                s25_sysfs.path(),
                Some(&s25_cpuinfo),
                8,
                MobileThermalLevel::Nominal,
            ),
            8
        );
        assert_eq!(
            detect_android_pcore_threads_from_sources(
                s25_sysfs.path(),
                Some(&s25_cpuinfo),
                6,
                MobileThermalLevel::Nominal,
            ),
            6
        );
        assert_eq!(
            detect_android_pcore_threads_from_sources(
                s25_sysfs.path(),
                Some(&s25_cpuinfo),
                3,
                MobileThermalLevel::Serious,
            ),
            3
        );
        assert_eq!(
            detect_android_pcore_threads_from_sources(
                s25_sysfs.path(),
                Some(&s25_cpuinfo),
                6,
                MobileThermalLevel::Critical,
            ),
            1
        );

        // 5. Fallback, uniform All-Little SoC, >8 Big cores clamp, and parser formatting edge cases.
        // Missing/non-ARM `/proc/cpuinfo` falls back to exact `parse_android_pcore_count`.
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &tab_s10_freqs,
                None,
                MobileThermalLevel::Nominal,
            ),
            4
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &tab_s10_freqs,
                Some("processor\t: 0\nvendor_id\t: GenuineIntel\n"),
                MobileThermalLevel::Nominal,
            ),
            4
        );

        // Unknown non-little CPU parts fall back cleanly to 60% capacity threshold after excluding ARM little cores.
        let mixed_unknown_freqs = [
            (0usize, 1_900_000u32), // Known A520 little -> excluded
            (1, 1_900_000),         // Known A520 little -> excluded
            (2, 1_500_000),         // Unknown part (46.8% of 3.2 GHz) -> excluded by 60% fallback
            (3, 1_500_000),         // Unknown part -> excluded by 60% fallback
            (4, 2_700_000),         // Unknown mid/big (84.4%) -> kept by 60% fallback
            (5, 3_200_000),         // Known Cortex-X4 -> kept
        ];
        let mixed_unknown_cpuinfo = format_arm_proc_cpuinfo(
            &[
                (0, 0x41, 0xd80),
                (1, 0x41, 0xd80),
                (2, 0x41, 0xd99),
                (3, 0x41, 0xd99),
                (4, 0x41, 0xd98),
                (5, 0x41, 0xd82),
            ],
            None,
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &mixed_unknown_freqs,
                Some(&mixed_unknown_cpuinfo),
                MobileThermalLevel::Nominal,
            ),
            2
        );

        // Uniform All-Little budget SoC (4x Cortex-A55) does not collapse to 1 thread.
        let quad_a55_freqs = [
            (0usize, 2_000_000u32),
            (1, 2_000_000),
            (2, 2_000_000),
            (3, 2_000_000),
        ];
        let quad_a55_cpuinfo = format_arm_proc_cpuinfo(
            &[
                (0, 0x41, 0xd05),
                (1, 0x41, 0xd05),
                (2, 0x41, 0xd05),
                (3, 0x41, 0xd05),
            ],
            None,
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &quad_a55_freqs,
                Some(&quad_a55_cpuinfo),
                MobileThermalLevel::Nominal,
            ),
            4
        );

        // >8 Big cores (e.g. 12x Cortex-X925) still clamp to 1..=8 and scale thermally.
        let twelve_x925_freqs: Vec<(usize, u32)> = (0..12).map(|id| (id, 3_600_000u32)).collect();
        let twelve_x925_parts: Vec<(usize, u32, u32)> =
            (0..12).map(|id| (id, 0x41u32, 0xd85u32)).collect();
        let twelve_x925_cpuinfo = format_arm_proc_cpuinfo(&twelve_x925_parts, None);
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &twelve_x925_freqs,
                Some(&twelve_x925_cpuinfo),
                MobileThermalLevel::Nominal,
            ),
            8
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &twelve_x925_freqs,
                Some(&twelve_x925_cpuinfo),
                MobileThermalLevel::Serious,
            ),
            4
        );

        // Compact `/proc/cpuinfo` without blank lines, uppercase hex, and out-of-order CPU IDs.
        let compact_cpuinfo = "\
            processor : 2\nCPU implementer : 0X51\nCPU part : 0X804\n\
            processor : 0\nCPU implementer : 0x41\nCPU part : 0xD03\n\
            processor : 1\nCPU implementer : 0x41\nCPU part : 0xd87";
        assert_eq!(
            parse_proc_cpuinfo_parts(compact_cpuinfo),
            vec![(0, 0x41, 0xd03), (1, 0x41, 0xd87), (2, 0x51, 0x804)]
        );
    }

    #[test]
    fn android_browserstack_fleet_s26_tab_s11_pixel10_pixel11_detection() {
        use crate::engine::hardware_probe::MobileThermalLevel;

        // 1. Samsung Galaxy S26 (SM8850 / Snapdragon 8 Elite Gen 5 / Oryon v3):
        //    6x Qualcomm Oryon v3 Perf (0x51/0x002, 3.63 GHz) + 2x Oryon v3 Prime (0x51/0x002, 4.61 GHz)
        //    — ALL 8 CORES ARE BIG ORYON CORES!
        let s26_freqs = [
            (0usize, 3_628_800u32),
            (1, 3_628_800),
            (2, 3_628_800),
            (3, 3_628_800),
            (4, 3_628_800),
            (5, 3_628_800),
            (6, 4_608_000),
            (7, 4_608_000),
        ];
        let s26_parts: Vec<(usize, u32, u32)> = (0..8).map(|id| (id, 0x51u32, 0x002u32)).collect();
        let s26_cpuinfo = format_arm_proc_cpuinfo(
            &s26_parts,
            Some("Hardware\t: Qualcomm Technologies, Inc SM8850"),
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &s26_freqs,
                Some(&s26_cpuinfo),
                MobileThermalLevel::Nominal,
            ),
            8
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &s26_freqs,
                Some(&s26_cpuinfo),
                MobileThermalLevel::Serious,
            ),
            4
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &s26_freqs,
                Some(&s26_cpuinfo),
                MobileThermalLevel::Critical,
            ),
            1
        );

        // 2. Samsung Galaxy Tab S11 (MT6991 / MediaTek Dimensity 9400+):
        //    4x Cortex-A720 (0xd81, 2.40 GHz) + 3x Cortex-X4 (0xd82, 3.30 GHz)
        //    + 1x Cortex-X925 (0xd85, 3.73 GHz) — ALL 8 CORES ARE BIG CORES!
        let tab_s11_freqs = [
            (0usize, 2_400_000u32),
            (1, 2_400_000),
            (2, 2_400_000),
            (3, 2_400_000),
            (4, 3_300_000),
            (5, 3_300_000),
            (6, 3_300_000),
            (7, 3_730_000),
        ];
        let tab_s11_parts = [
            (0usize, 0x41u32, 0xd81u32),
            (1, 0x41, 0xd81),
            (2, 0x41, 0xd81),
            (3, 0x41, 0xd81),
            (4, 0x41, 0xd82),
            (5, 0x41, 0xd82),
            (6, 0x41, 0xd82),
            (7, 0x41, 0xd85),
        ];
        let tab_s11_cpuinfo = format_arm_proc_cpuinfo(&tab_s11_parts, Some("Hardware\t: MT6991"));
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &tab_s11_freqs,
                Some(&tab_s11_cpuinfo),
                MobileThermalLevel::Nominal,
            ),
            8
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &tab_s11_freqs,
                Some(&tab_s11_cpuinfo),
                MobileThermalLevel::Serious,
            ),
            4
        );

        // 3. Google Pixel 10 Pro (Tensor G5):
        //    2x Cortex-A520 (0xd80, 2.25 GHz) + 5x Cortex-A725 (0xd87, 3.05 GHz)
        //    + 1x Cortex-X4 (0xd82, 3.78 GHz) -> 6 P-cores (excludes 2x A520).
        let pixel10_freqs = [
            (0usize, 2_250_000u32),
            (1, 2_250_000),
            (2, 3_050_000),
            (3, 3_050_000),
            (4, 3_050_000),
            (5, 3_050_000),
            (6, 3_050_000),
            (7, 3_780_000),
        ];
        let pixel10_parts = [
            (0usize, 0x41u32, 0xd80u32),
            (1, 0x41, 0xd80),
            (2, 0x41, 0xd87),
            (3, 0x41, 0xd87),
            (4, 0x41, 0xd87),
            (5, 0x41, 0xd87),
            (6, 0x41, 0xd87),
            (7, 0x41, 0xd82),
        ];
        let pixel10_cpuinfo =
            format_arm_proc_cpuinfo(&pixel10_parts, Some("Hardware\t: Tensor G5"));
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &pixel10_freqs,
                Some(&pixel10_cpuinfo),
                MobileThermalLevel::Nominal,
            ),
            6
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &pixel10_freqs,
                Some(&pixel10_cpuinfo),
                MobileThermalLevel::Serious,
            ),
            3
        );

        // 4. Google Pixel 11 Pro (Tensor G6):
        //    1x 4.11 GHz (0xd8c) + 4x 3.38 GHz (0xd8b) + 2x 2.65 GHz (0xd8b small cluster at 64.5% of max).
        //    Must exclude the slowest cluster on 3-cluster Tensor G6: 1 + 4 = 5 P-cores (NOT 6 or 7).
        let pixel11_freqs = [
            (0usize, 2_650_000u32),
            (1, 2_650_000),
            (2, 3_380_000),
            (3, 3_380_000),
            (4, 3_380_000),
            (5, 3_380_000),
            (6, 4_110_000),
        ];
        let pixel11_parts_shared = [
            (0usize, 0x41u32, 0xd8bu32),
            (1, 0x41, 0xd8b),
            (2, 0x41, 0xd8b),
            (3, 0x41, 0xd8b),
            (4, 0x41, 0xd8b),
            (5, 0x41, 0xd8b),
            (6, 0x41, 0xd8c),
        ];
        let pixel11_cpuinfo =
            format_arm_proc_cpuinfo(&pixel11_parts_shared, Some("Hardware\t: Tensor G6"));
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &pixel11_freqs,
                Some(&pixel11_cpuinfo),
                MobileThermalLevel::Nominal,
            ),
            5
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &pixel11_freqs,
                Some(&pixel11_cpuinfo),
                MobileThermalLevel::Fair,
            ),
            5
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &pixel11_freqs,
                Some(&pixel11_cpuinfo),
                MobileThermalLevel::Serious,
            ),
            2
        );
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &pixel11_freqs,
                Some(&pixel11_cpuinfo),
                MobileThermalLevel::Critical,
            ),
            1
        );

        // Also verify C1-Nano (0xd8a) + C1-Pro (0xd8b) + C1-Ultra (0xd8c) reporting yields 5 P-cores.
        let pixel11_parts_nano = [
            (0usize, 0x41u32, 0xd8au32),
            (1, 0x41, 0xd8a),
            (2, 0x41, 0xd8b),
            (3, 0x41, 0xd8b),
            (4, 0x41, 0xd8b),
            (5, 0x41, 0xd8b),
            (6, 0x41, 0xd8c),
        ];
        let pixel11_nano_cpuinfo =
            format_arm_proc_cpuinfo(&pixel11_parts_nano, Some("Hardware\t: Tensor G6"));
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &pixel11_freqs,
                Some(&pixel11_nano_cpuinfo),
                MobileThermalLevel::Nominal,
            ),
            5
        );

        // 5. Samsung Galaxy Tab S12 Plus (MediaTek Dimensity 9500 MT6993, 8-core All-Big-Core):
        //    4x C1-Pro (0xd8b @ 2.40 GHz) + 3x C1-Premium (0xd90 @ 3.50 GHz) + 1x C1-Ultra (0xd8c @ 4.21 GHz).
        //    All 8 cores are big cores (no Little cores) -> must yield 8 on Nominal, NOT drop the 4x 0xd8b cores!
        let tab_s12_freqs = [
            (0usize, 2_400_000u32),
            (1, 2_400_000),
            (2, 2_400_000),
            (3, 2_400_000),
            (4, 3_500_000),
            (5, 3_500_000),
            (6, 3_500_000),
            (7, 4_210_000),
        ];
        let tab_s12_parts = [
            (0usize, 0x41u32, 0xd8bu32),
            (1, 0x41, 0xd8b),
            (2, 0x41, 0xd8b),
            (3, 0x41, 0xd8b),
            (4, 0x41, 0xd90),
            (5, 0x41, 0xd90),
            (6, 0x41, 0xd90),
            (7, 0x41, 0xd8c),
        ];
        let tab_s12_cpuinfo = format_arm_proc_cpuinfo(&tab_s12_parts, Some("Hardware\t: MT6993"));
        assert_eq!(
            parse_android_pcore_count_with_cpu_parts(
                &tab_s12_freqs,
                Some(&tab_s12_cpuinfo),
                MobileThermalLevel::Nominal,
            ),
            8
        );
    }

    #[test]
    fn neon_decode_glue_matches_scalar_reference() {
        let mut rng = Rng::new(0x5110_6E10);
        for &n in &[0usize, 1, 3, 4, 7, 8, 15, 64, 129, 640, 2048] {
            let x: Vec<f32> = (0..n).map(|_| rng.next_f32(-6.0, 6.0)).collect();
            let w: Vec<f32> = (0..n).map(|_| rng.next_f32(0.5, 2.0)).collect();
            let up: Vec<f32> = (0..n).map(|_| rng.next_f32(-3.0, 3.0)).collect();
            let eps = 1e-5f32;

            // 1. RMSNorm into & inplace
            let mut sum_sq = 0.0f64;
            for &v in &x {
                sum_sq += f64::from(v) * f64::from(v);
            }
            let inv_rms = if n == 0 {
                0.0
            } else {
                (1.0 / (sum_sq / (n as f64) + f64::from(eps)).sqrt()) as f32
            };
            let ref_norm: Vec<f32> = x.iter().zip(&w).map(|(&v, &wv)| v * inv_rms * wv).collect();
            let mut out_norm = vec![0.0f32; n];
            rms_norm_into(&x, &w, eps, &mut out_norm);
            let mut in_norm = x.clone();
            rms_norm_inplace(&mut in_norm, &w, eps);
            for i in 0..n {
                assert!(
                    (out_norm[i] - ref_norm[i]).abs() <= 1e-6,
                    "rms_norm_into mismatch n={n} i={i}: got={} want={}",
                    out_norm[i],
                    ref_norm[i]
                );
                assert!(
                    (in_norm[i] - ref_norm[i]).abs() <= 1e-6,
                    "rms_norm_inplace mismatch n={n} i={i}: got={} want={}",
                    in_norm[i],
                    ref_norm[i]
                );
            }

            // Unweighted RMSNorm
            let ref_unw: Vec<f32> = x.iter().map(|&v| v * inv_rms).collect();
            let mut out_unw = vec![0.0f32; n];
            rms_norm_unweighted_into(&x, eps, &mut out_unw);
            let mut in_unw = x.clone();
            rms_norm_unweighted_inplace(&mut in_unw, eps);
            for i in 0..n {
                assert!((out_unw[i] - ref_unw[i]).abs() <= 1e-6);
                assert!((in_unw[i] - ref_unw[i]).abs() <= 1e-6);
            }

            // 2. SiLU * up
            let ref_silu: Vec<f32> = x
                .iter()
                .zip(&up)
                .map(|(&g, &u)| (g / (1.0 + (-g).exp())) * u)
                .collect();
            let mut got_silu = x.clone();
            silu_mul_inplace(&mut got_silu, &up);
            for i in 0..n {
                let tol = ref_silu[i].abs() * 2e-6 + 1e-6;
                assert!(
                    (got_silu[i] - ref_silu[i]).abs() <= tol,
                    "silu_mul_inplace mismatch n={n} i={i}: got={} want={}",
                    got_silu[i],
                    ref_silu[i]
                );
            }

            // 3. GEGLU tanh * up
            let ref_geglu: Vec<f32> = x
                .iter()
                .zip(&up)
                .map(|(&g, &u)| {
                    let y = 0.797_884_6 * g * (1.0 + 0.044_715 * g * g);
                    0.5 * g * (1.0 + y.tanh()) * u
                })
                .collect();
            let mut got_geglu = x.clone();
            geglu_tanh_mul_inplace(&mut got_geglu, &up);
            for i in 0..n {
                let tol = ref_geglu[i].abs() * 5e-6 + 2e-6;
                assert!(
                    (got_geglu[i] - ref_geglu[i]).abs() <= tol,
                    "geglu_tanh_mul_inplace mismatch n={n} i={i}: got={} want={}",
                    got_geglu[i],
                    ref_geglu[i]
                );
            }

            // 4. ShortConv elementwise mul / fma / add
            let mut mul_out = vec![0.0f32; n];
            vec_mul_into(&x, &w, &mut mul_out);
            let mut fma_acc = mul_out.clone();
            vec_fma_inplace(&mut fma_acc, &up, &w);
            let mut mul_in = fma_acc.clone();
            vec_mul_inplace(&mut mul_in, &x);
            let mut add_in = mul_in.clone();
            vec_add_inplace(&mut add_in, &up);
            for i in 0..n {
                let m = x[i] * w[i];
                let f = up[i].mul_add(w[i], m);
                let mi = f * x[i];
                let ai = mi + up[i];
                assert_eq!(mul_out[i].to_bits(), m.to_bits());
                assert_eq!(fma_acc[i].to_bits(), f.to_bits());
                assert_eq!(mul_in[i].to_bits(), mi.to_bits());
                assert_eq!(add_in[i].to_bits(), ai.to_bits());
            }
        }

        // Extreme range check for silu_mul_inplace & geglu_tanh_mul_inplace (no NaN/Inf).
        let mut ext_silu = vec![-120.0f32, -88.0, -10.0, 0.0, 10.0, 88.0, 120.0, -0.0];
        let ones = vec![1.0f32; ext_silu.len()];
        silu_mul_inplace(&mut ext_silu, &ones);
        assert!(ext_silu.iter().all(|v| v.is_finite()));
        assert!(ext_silu[0].abs() < 1e-30);
        assert!((ext_silu[6] - 120.0).abs() < 1e-5);

        let mut ext_geglu = vec![-120.0f32, -10.0, -1.0, 0.0, 1.0, 10.0, 120.0, -0.0];
        geglu_tanh_mul_inplace(&mut ext_geglu, &ones);
        assert!(ext_geglu.iter().all(|v| v.is_finite()));
        assert!(ext_geglu[0].abs() < 1e-30);
        assert!((ext_geglu[6] - 120.0).abs() < 1e-5);
    }

    #[test]
    fn arm64_neon_fp16_scale_conversion_and_thermal_state_parity() {
        use crate::engine::hardware_probe::MobileThermalLevel;
        set_mobile_thermal_level(MobileThermalLevel::Serious);
        assert_eq!(current_mobile_thermal_level(), MobileThermalLevel::Serious);
        set_mobile_thermal_level(MobileThermalLevel::Nominal);
        assert_eq!(current_mobile_thermal_level(), MobileThermalLevel::Nominal);

        let _pin = MobilePcorePinGuard::enter();
        let adpf = MobilePerfHintSession::start(&[current_android_tid()], 8_000_000);
        adpf.report_actual_ns(4_000_000);

        #[cfg(target_arch = "aarch64")]
        if std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("fp16")
        {
            use std::arch::aarch64::vst1q_f32;
            for base in (0u32..=65_535u32).step_by(4) {
                let b0 = base as u16;
                let b1 = (base + 1) as u16;
                let b2 = (base + 2) as u16;
                let b3 = (base + 3) as u16;
                let mut got4 = [0.0f32; 4];
                // SAFETY: NEON + FP16 detected above.
                unsafe {
                    let v = f16x4_to_f32x4_neon_fp16(b0, b1, b2, b3);
                    vst1q_f32(got4.as_mut_ptr(), v);
                }
                for (lane, bits) in [b0, b1, b2, b3].into_iter().enumerate() {
                    let expected = f16_to_f32(bits);
                    // SAFETY: NEON + FP16 detected above.
                    let scalar_hw = unsafe { f16_to_f32_neon_fp16(bits) };
                    if expected.is_nan() {
                        assert!(got4[lane].is_nan(), "expected NaN for fp16 {bits:#06x}");
                        assert!(
                            scalar_hw.is_nan(),
                            "expected NaN scalar for fp16 {bits:#06x}"
                        );
                    } else {
                        assert_eq!(
                            got4[lane].to_bits(),
                            expected.to_bits(),
                            "fp16x4 bit mismatch for {bits:#06x}"
                        );
                        assert_eq!(
                            scalar_hw.to_bits(),
                            expected.to_bits(),
                            "fp16 scalar bit mismatch for {bits:#06x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn mobile_all_core_and_ecore_topology_matrix() {
        use crate::engine::hardware_probe::MobileThermalLevel;

        // 1. 2P+6E mid-range phone (Moto G71 5G / Galaxy M32 / Tab A9+: 6x A55 + 2x A78).
        let caps_2p6e = [
            (0, 446),
            (1, 446),
            (2, 446),
            (3, 446),
            (4, 446),
            (5, 446),
            (6, 1024),
            (7, 1024),
        ];
        let cpuinfo_2p6e = "\
processor\t: 0\nCPU implementer\t: 0x41\nCPU part\t: 0xd05\n\n\
processor\t: 1\nCPU implementer\t: 0x41\nCPU part\t: 0xd05\n\n\
processor\t: 2\nCPU implementer\t: 0x41\nCPU part\t: 0xd05\n\n\
processor\t: 3\nCPU implementer\t: 0x41\nCPU part\t: 0xd05\n\n\
processor\t: 4\nCPU implementer\t: 0x41\nCPU part\t: 0xd05\n\n\
processor\t: 5\nCPU implementer\t: 0x41\nCPU part\t: 0xd05\n\n\
processor\t: 6\nCPU implementer\t: 0x41\nCPU part\t: 0xd41\n\n\
processor\t: 7\nCPU implementer\t: 0x41\nCPU part\t: 0xd41\n";
        let p_2p6e = parse_android_pcore_cpu_ids_with_cpu_parts(
            &caps_2p6e,
            Some(cpuinfo_2p6e),
            MobileThermalLevel::Nominal,
        );
        let e_2p6e = parse_android_ecore_cpu_ids_with_cpu_parts(
            &caps_2p6e,
            Some(cpuinfo_2p6e),
            MobileThermalLevel::Nominal,
        );
        assert_eq!(p_2p6e, vec![6, 7]);
        assert_eq!(e_2p6e, vec![0, 1, 2, 3, 4, 5]);
        assert_eq!(
            apply_mobile_all_core_thermal_cap(8, p_2p6e.len(), MobileThermalLevel::Nominal),
            8
        );
        assert_eq!(
            apply_mobile_all_core_thermal_cap(8, p_2p6e.len(), MobileThermalLevel::Serious),
            2
        );
        assert_eq!(
            apply_mobile_all_core_thermal_cap(8, p_2p6e.len(), MobileThermalLevel::Critical),
            1
        );

        // 2. 10-core Exynos 2400 (Galaxy S24: 4x A520 + 5x A720 + 1x X4).
        let caps_10c = [
            (0, 380),
            (1, 380),
            (2, 380),
            (3, 380),
            (4, 760),
            (5, 760),
            (6, 760),
            (7, 860),
            (8, 860),
            (9, 1024),
        ];
        let cpuinfo_10c = "\
processor\t: 0\nCPU implementer\t: 0x41\nCPU part\t: 0xd80\n\n\
processor\t: 1\nCPU implementer\t: 0x41\nCPU part\t: 0xd80\n\n\
processor\t: 2\nCPU implementer\t: 0x41\nCPU part\t: 0xd80\n\n\
processor\t: 3\nCPU implementer\t: 0x41\nCPU part\t: 0xd80\n\n\
processor\t: 4\nCPU implementer\t: 0x41\nCPU part\t: 0xd81\n\n\
processor\t: 5\nCPU implementer\t: 0x41\nCPU part\t: 0xd81\n\n\
processor\t: 6\nCPU implementer\t: 0x41\nCPU part\t: 0xd81\n\n\
processor\t: 7\nCPU implementer\t: 0x41\nCPU part\t: 0xd81\n\n\
processor\t: 8\nCPU implementer\t: 0x41\nCPU part\t: 0xd81\n\n\
processor\t: 9\nCPU implementer\t: 0x41\nCPU part\t: 0xd82\n";
        let p_10c = parse_android_pcore_cpu_ids_with_cpu_parts(
            &caps_10c,
            Some(cpuinfo_10c),
            MobileThermalLevel::Nominal,
        );
        let e_10c = parse_android_ecore_cpu_ids_with_cpu_parts(
            &caps_10c,
            Some(cpuinfo_10c),
            MobileThermalLevel::Nominal,
        );
        assert_eq!(p_10c, vec![4, 5, 6, 7, 8, 9]);
        assert_eq!(e_10c, vec![0, 1, 2, 3]);
        assert_eq!(
            apply_mobile_all_core_thermal_cap(10, p_10c.len(), MobileThermalLevel::Nominal),
            10
        );

        // 3. Samsung Exynos 990 (Galaxy S20: 4x A55 + 2x A76 + 2x Mongoose M5 0x53/0x004).
        let caps_s20 = [
            (0, 400),
            (1, 400),
            (2, 400),
            (3, 400),
            (4, 780),
            (5, 780),
            (6, 1024),
            (7, 1024),
        ];
        let cpuinfo_s20 = "\
processor\t: 0\nCPU implementer\t: 0x41\nCPU part\t: 0xd05\n\n\
processor\t: 1\nCPU implementer\t: 0x41\nCPU part\t: 0xd05\n\n\
processor\t: 2\nCPU implementer\t: 0x41\nCPU part\t: 0xd05\n\n\
processor\t: 3\nCPU implementer\t: 0x41\nCPU part\t: 0xd05\n\n\
processor\t: 4\nCPU implementer\t: 0x41\nCPU part\t: 0xd0b\n\n\
processor\t: 5\nCPU implementer\t: 0x41\nCPU part\t: 0xd0b\n\n\
processor\t: 6\nCPU implementer\t: 0x53\nCPU part\t: 0x004\n\n\
processor\t: 7\nCPU implementer\t: 0x53\nCPU part\t: 0x004\n";
        let p_s20 = parse_android_pcore_cpu_ids_with_cpu_parts(
            &caps_s20,
            Some(cpuinfo_s20),
            MobileThermalLevel::Nominal,
        );
        let e_s20 = parse_android_ecore_cpu_ids_with_cpu_parts(
            &caps_s20,
            Some(cpuinfo_s20),
            MobileThermalLevel::Nominal,
        );
        assert_eq!(p_s20, vec![4, 5, 6, 7]);
        assert_eq!(e_s20, vec![0, 1, 2, 3]);

        // Live host sanity check: all_core >= pcore >= 1.
        let p_live = detect_mobile_pcore_threads(MobileThermalLevel::Nominal);
        let all_live = detect_mobile_all_core_threads(MobileThermalLevel::Nominal);
        assert!(all_live >= p_live && p_live >= 1 && all_live <= 16);
    }

    #[test]
    fn parse_linux_cpulist_handles_ranges_and_singles() {
        let parsed = parse_linux_cpulist("0-3, 8, 10-12");
        let mut sorted: Vec<usize> = parsed.into_iter().collect();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![0, 1, 2, 3, 8, 10, 11, 12]);
        assert!(parse_linux_cpulist("").is_empty());
    }

    #[test]
    fn detect_linux_pcore_threads_handles_intel_hybrid_pmu_smt_and_arm_big_little() {
        use std::fs;
        let tmp = tempfile::tempdir().expect("tempdir");

        let write_cpu = |root: &std::path::Path,
                         id: usize,
                         pkg: usize,
                         core_id: usize,
                         cap: Option<u32>,
                         freq: Option<u32>,
                         online: Option<&str>| {
            let cpu_dir = root.join("system").join("cpu").join(format!("cpu{id}"));
            fs::create_dir_all(cpu_dir.join("topology")).unwrap();
            fs::write(
                cpu_dir.join("topology").join("physical_package_id"),
                pkg.to_string(),
            )
            .unwrap();
            fs::write(
                cpu_dir.join("topology").join("core_id"),
                core_id.to_string(),
            )
            .unwrap();
            if let Some(c) = cap {
                fs::write(cpu_dir.join("cpu_capacity"), c.to_string()).unwrap();
            }
            if let Some(f) = freq {
                fs::create_dir_all(cpu_dir.join("cpufreq")).unwrap();
                fs::write(
                    cpu_dir.join("cpufreq").join("cpuinfo_max_freq"),
                    f.to_string(),
                )
                .unwrap();
            }
            if let Some(on) = online {
                fs::write(cpu_dir.join("online"), on).unwrap();
            }
        };

        // Case A: Intel 13900K (8 P-cores x 2 SMT = CPUs 0..15 + 16 E-cores = CPUs 16..31)
        let intel_pmu = tmp.path().join("intel_pmu");
        fs::create_dir_all(intel_pmu.join("cpu_core")).unwrap();
        fs::write(intel_pmu.join("cpu_core").join("cpus"), "0-15").unwrap();
        for p in 0..8 {
            write_cpu(&intel_pmu, p * 2, 0, p, None, Some(5_800_000), None);
            write_cpu(&intel_pmu, p * 2 + 1, 0, p, None, Some(5_800_000), None);
        }
        for e in 0..16 {
            write_cpu(&intel_pmu, 16 + e, 0, 100 + e, None, Some(4_300_000), None);
        }
        assert_eq!(
            detect_linux_pcore_threads_from_sources(&intel_pmu, None, 32),
            8
        );

        // Case B: Intel hybrid without `cpu_core/cpus` (E-cores at ~74.1% of P-core max freq)
        let intel_freq = tmp.path().join("intel_freq");
        for p in 0..8 {
            write_cpu(&intel_freq, p * 2, 0, p, None, Some(5_800_000), None);
            write_cpu(&intel_freq, p * 2 + 1, 0, p, None, Some(5_800_000), None);
        }
        for e in 0..16 {
            write_cpu(&intel_freq, 16 + e, 0, 100 + e, None, Some(4_300_000), None);
        }
        assert_eq!(
            detect_linux_pcore_threads_from_sources(&intel_freq, None, 32),
            8
        );

        // Case C: Homogeneous 8-core 16-thread SMT
        let homo = tmp.path().join("homo");
        for c in 0..8 {
            write_cpu(&homo, c * 2, 0, c, None, Some(4_500_000), None);
            write_cpu(&homo, c * 2 + 1, 0, c, None, Some(4_500_000), None);
        }
        assert_eq!(detect_linux_pcore_threads_from_sources(&homo, None, 16), 8);

        // Case D: ARM big.LITTLE (`cpu_capacity` 1024 x 4 + 400 x 4)
        let arm = tmp.path().join("arm");
        for c in 0..4 {
            write_cpu(&arm, c, 0, c, Some(400), None, None);
        }
        for c in 4..8 {
            write_cpu(&arm, c, 0, c, Some(1024), None, None);
        }
        assert_eq!(detect_linux_pcore_threads_from_sources(&arm, None, 8), 4);

        // Case E: `allowed_cpus` + cgroup `avail = 4` clamping
        let allowed = parse_linux_cpulist("0-5,16-31");
        assert_eq!(
            detect_linux_pcore_threads_from_sources(&intel_pmu, Some(&allowed), 16),
            3
        );
        assert_eq!(
            detect_linux_pcore_threads_from_sources(&intel_pmu, None, 4),
            4
        );
    }

    #[test]
    fn parse_windows_pcore_efficiency_classes_selects_max_class_physical_cores() {
        assert_eq!(
            select_windows_pcore_efficiency_classes(&[1, 1, 1, 1, 0, 0, 0, 0]),
            Some(4)
        );
        assert_eq!(
            select_windows_pcore_efficiency_classes(&[0, 0, 0, 0, 0, 0]),
            Some(6)
        );
        assert_eq!(select_windows_pcore_efficiency_classes(&[]), None);

        // Build synthetic `SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX` records (40 bytes each).
        let mut raw = Vec::new();
        for eff in [1u8, 1, 1, 1, 0, 0, 0, 0] {
            let mut rec = vec![0u8; 40];
            rec[0..4].copy_from_slice(&0u32.to_le_bytes()); // RelationProcessorCore
            rec[4..8].copy_from_slice(&40u32.to_le_bytes());
            rec[8] = 1; // SMT flag
            rec[9] = eff;
            raw.extend_from_slice(&rec);
        }
        assert_eq!(parse_windows_processor_core_info(&raw), Some(4));
        assert_eq!(parse_windows_processor_core_info(&[]), None);
    }

    #[test]
    fn detect_physical_pcore_threads_live_sanity() {
        let avail = std::thread::available_parallelism()
            .map(usize::from)
            .unwrap_or(1)
            .max(1);
        let pcores = detect_physical_pcore_threads();
        assert!((1..=avail).contains(&pcores));
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    #[test]
    fn apple_mobile_pcore_pin_guard_elevates_and_restores_qos() {
        const QOS_CLASS_UTILITY: u32 = 0x11;
        const QOS_CLASS_USER_INITIATED: u32 = 0x19;
        const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
        extern "C" {
            fn pthread_set_qos_class_self_np(
                qos_class: u32,
                relative_priority: libc::c_int,
            ) -> libc::c_int;
            fn pthread_get_qos_class_np(
                pthread: libc::pthread_t,
                qos_class: *mut u32,
                relative_priority: *mut libc::c_int,
            ) -> libc::c_int;
        }
        // Run on a dedicated worker thread so we never perturb the test runner thread.
        std::thread::spawn(|| {
            let mut qos: u32 = 0;
            let mut rel: libc::c_int = 0;
            // SAFETY: queries/sets only this dedicated worker thread's XNU QoS class.
            unsafe {
                assert_eq!(pthread_set_qos_class_self_np(QOS_CLASS_UTILITY, 0), 0);
                assert_eq!(
                    pthread_get_qos_class_np(libc::pthread_self(), &mut qos, &mut rel),
                    0
                );
            }
            assert_eq!(qos, QOS_CLASS_UTILITY);

            {
                let _guard = MobilePcorePinGuard::enter();
                unsafe {
                    assert_eq!(
                        pthread_get_qos_class_np(libc::pthread_self(), &mut qos, &mut rel),
                        0
                    );
                }
                assert!(
                    matches!(
                        qos,
                        QOS_CLASS_USER_INTERACTIVE | QOS_CLASS_USER_INITIATED | QOS_CLASS_UTILITY
                    ),
                    "unexpected QoS class {qos:#x} inside MobilePcorePinGuard"
                );
                if matches!(
                    current_mobile_thermal_level(),
                    crate::engine::hardware_probe::MobileThermalLevel::Nominal
                        | crate::engine::hardware_probe::MobileThermalLevel::Fair
                ) {
                    assert_eq!(qos, QOS_CLASS_USER_INTERACTIVE);
                }
            }

            // Dropping the guard must restore the exact prior UTILITY QoS class.
            unsafe {
                assert_eq!(
                    pthread_get_qos_class_np(libc::pthread_self(), &mut qos, &mut rel),
                    0
                );
            }
            assert_eq!(qos, QOS_CLASS_UTILITY);
        })
        .join()
        .expect("Apple QoS guard worker thread panicked");
    }
}
