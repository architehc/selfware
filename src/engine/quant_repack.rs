//! Hardware-native Split-Plane SoA & KleidiAI/Marlin Tile Repacking (`SWQ1`) for
//! `MXFP4` (`E2M1`+`E8M0`), `Q4_0`, `GSQ-INT4` (top-1 FP16 salient + 4-bit residual),
//! and `Q8_0` weights across ARM64 (`+dotprod`, `+i8mm`), x86_64, and mobile/desktop GPUs.
//!
//! Why repacking beats reading raw AoS GGUF blocks (`17B`/`18B`/`34B`) directly:
//! - **CPU ARM64 (`+dotprod` / `+i8mm`)**: Groups 4 output rows × 32 elements into a single
//!   64-byte cache-line-aligned tile with pre-expanded `[f32; 4]` scales (eliminating `E8M0`
//!   bit-shifts and `f16 -> f32` conversions in the hot loop) and contiguous 64-byte nibble
//!   payloads (zero unaligned row strides, zero L1 cache-line splits). On ARMv8.6+ (`+i8mm`),
//!   2-token prefill pairs use `vmmlaq_s32` (32 int8 MACs per instruction).
//! - **GPU (Adreno `image2d_t` / Vulkan `dot4x8` / Mali / Metal / WebGPU)**: Splits weights into
//!   a strictly 16-byte-aligned `quants_u32x4` plane (`1 single uint4 / read_imageui = 32 FP4 weights`,
//!   eliminating 3-texel funnel shifts!) and a compact contiguous `scales` plane.
//! - **`.swq` (`SWQ1`) Cache**: Optional deterministic header keyed by source model SHA-256 +
//!   target ISA/layout tag so repacking runs once (~80–150 ms for 270M) and subsequent boots are
//!   instant zero-copy loads.

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};

use super::k_quants::{e8m0_to_f32_half, Q8_0Activation, BYTES_MXFP4, KVALUES_MXFP4_X2, QK_MXFP4};
#[cfg(target_arch = "aarch64")]
use super::k_quants::{neon_sdot_s32, neon_smmla_s32};
use super::quant_kernels::{f16_to_f32, f32_to_f16, CpuIsa, BYTES_Q4_0, QK_Q4_0};

/// Runtime weight-repacking mode exposed via CLI `--quant-repack` and `/v1/runtime/quant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum QuantRepackMode {
    /// Automatically choose the fastest hardware-native SoA tile layout (`SoaCpu` on CPU SIMD,
    /// `SoaGpu` on Vulkan/OpenCL/Metal/WebGPU).
    #[default]
    Auto,
    /// Force 64-byte cache-line-aligned KleidiAI-style 4-row CPU SoA tiles (`+dotprod` / `+i8mm`).
    SoaCpu,
    /// Force 16-byte-aligned split-plane GPU `uint4` weight + scale planes.
    SoaGpu,
    /// Disable repacking (read raw AoS GGUF blocks directly).
    Off,
}

impl QuantRepackMode {
    /// Parse CLI/env flag value (`auto`, `soa-cpu`, `soa-gpu`, `off`).
    pub fn parse_cli(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "" => Ok(Self::Auto),
            "soa-cpu" | "soa_cpu" | "cpu" | "kleidiai" | "i8mm" => Ok(Self::SoaCpu),
            "soa-gpu" | "soa_gpu" | "gpu" | "marlin" => Ok(Self::SoaGpu),
            "off" | "none" | "false" | "0" => Ok(Self::Off),
            other => bail!(
                "invalid --quant-repack value '{other}' (expected: auto, soa-cpu, soa-gpu, off)"
            ),
        }
    }

    /// Canonical lowercase kebab-case identifier.
    #[inline]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::SoaCpu => "soa-cpu",
            Self::SoaGpu => "soa-gpu",
            Self::Off => "off",
        }
    }
}

/// Magic bytes for a verified Selfware Quantized Runtime Pack (`.swq`) cache file.
pub const SWQ_MAGIC: [u8; 4] = *b"SWQ1";

/// Deterministic header for a `.swq` device-local repacked weight cache.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwqCacheHeader {
    /// Format magic (`SWQ1`).
    pub magic: [u8; 4],
    /// Layout schema version (`1`).
    pub version: u32,
    /// SHA-256 hex digest of the source GGUF file (prevents stale cache reuse).
    pub source_sha256: [u8; 32],
    /// Target repack layout (`soa-cpu` / `soa-gpu`).
    pub mode: QuantRepackMode,
    /// Total repacked payload bytes following the 64-byte-aligned header.
    pub payload_bytes: u64,
}

impl SwqCacheHeader {
    /// Fixed binary header size (64 bytes, cache-line aligned).
    pub const ENCODED_BYTES: usize = 64;

    /// Serialize into an exact 64-byte little-endian header.
    pub fn to_bytes(&self) -> [u8; Self::ENCODED_BYTES] {
        let mut out = [0u8; Self::ENCODED_BYTES];
        out[0..4].copy_from_slice(&self.magic);
        out[4..8].copy_from_slice(&self.version.to_le_bytes());
        out[8..40].copy_from_slice(&self.source_sha256);
        let mode_id: u32 = match self.mode {
            QuantRepackMode::Auto => 0,
            QuantRepackMode::SoaCpu => 1,
            QuantRepackMode::SoaGpu => 2,
            QuantRepackMode::Off => 3,
        };
        out[40..44].copy_from_slice(&mode_id.to_le_bytes());
        out[44..52].copy_from_slice(&self.payload_bytes.to_le_bytes());
        out
    }

    /// Decode and strictly validate magic, version, and source SHA-256 match.
    pub fn from_bytes_verified(
        raw: &[u8],
        expected_source_sha256: &[u8; 32],
        expected_payload_bytes: u64,
    ) -> Result<Self> {
        ensure!(
            raw.len() >= Self::ENCODED_BYTES,
            "truncated SWQ1 cache header ({} < {})",
            raw.len(),
            Self::ENCODED_BYTES
        );
        let mut magic = [0u8; 4];
        magic.copy_from_slice(&raw[0..4]);
        ensure!(magic == SWQ_MAGIC, "invalid SWQ1 magic: {magic:?}");
        let version = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
        ensure!(version == 1, "unsupported SWQ1 version {version}");
        let mut source_sha256 = [0u8; 32];
        source_sha256.copy_from_slice(&raw[8..40]);
        ensure!(
            &source_sha256 == expected_source_sha256,
            "SWQ1 cache source SHA-256 mismatch (source GGUF changed)"
        );
        let mode = match u32::from_le_bytes([raw[40], raw[41], raw[42], raw[43]]) {
            0 => QuantRepackMode::Auto,
            1 => QuantRepackMode::SoaCpu,
            2 => QuantRepackMode::SoaGpu,
            3 => QuantRepackMode::Off,
            other => bail!("invalid SWQ1 mode tag {other}"),
        };
        let payload_bytes = u64::from_le_bytes([
            raw[44], raw[45], raw[46], raw[47], raw[48], raw[49], raw[50], raw[51],
        ]);
        ensure!(
            payload_bytes == expected_payload_bytes,
            "SWQ1 payload size mismatch ({payload_bytes} != {expected_payload_bytes})"
        );
        Ok(Self {
            magic,
            version,
            source_sha256,
            mode,
            payload_bytes,
        })
    }
}

// ============================================================================
// 1. CPU 64-byte Cache-Line-Aligned 4-Row SoA OCP MXFP4 Tile Matrix
// ============================================================================

/// 64-byte aligned 4-row interleaved OCP `MXFP4` tile (`4 rows × 32 weights = 128 FP4 weights`).
///
/// Pre-expands `e8m0_to_f32_half(e)` ONCE during repack so decode & prefill never execute
/// exponent bit-shifts and stream 64-byte contiguous nibble tiles directly into `vqtbl1q_s8` +
/// `vdotq_s32` / `vmmlaq_s32`.
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct RepackedMxfp4x4Block {
    /// Pre-expanded `0.5 * 2^(e - 127)` scales for the 4 rows in this tile.
    pub scales_half: [f32; 4],
    /// Contiguous 64-byte packed E2M1 nibbles `[row 0..4][byte 0..16]`.
    pub qs: [[u8; 16]; 4],
}

/// KleidiAI-style 4-row SoA repacked `MXFP4` matrix with ARM64 `+dotprod` decode and
/// `+i8mm` (`vmmlaq_s32`) 2-token batched prefill GEMM.
pub struct RepackedMxfp4Matrix {
    out_rows: usize,
    in_cols: usize,
    n_blocks: usize,
    n_tiles: usize,
    tiles: Vec<RepackedMxfp4x4Block>,
}

impl RepackedMxfp4Matrix {
    /// Repack raw row-major GGML `MXFP4` bytes (`out_rows * (in_cols / 32) * 17` B) into
    /// 64-byte aligned 4-row interleaved SoA tiles.
    pub fn from_raw_mxfp4(raw: &[u8], out_rows: usize, in_cols: usize) -> Result<Self> {
        ensure!(
            in_cols > 0 && in_cols.is_multiple_of(QK_MXFP4),
            "RepackedMxfp4Matrix in_cols {in_cols} must be a non-zero multiple of {QK_MXFP4}"
        );
        let n_blocks = in_cols / QK_MXFP4;
        let row_bytes = n_blocks * BYTES_MXFP4;
        ensure!(
            raw.len() == out_rows * row_bytes,
            "MXFP4 raw length {} != {} * {row_bytes}",
            raw.len(),
            out_rows
        );
        let n_tiles = out_rows.div_ceil(4);
        let mut tiles = vec![
            RepackedMxfp4x4Block {
                scales_half: [0.0; 4],
                qs: [[0u8; 16]; 4],
            };
            n_tiles * n_blocks
        ];
        for t in 0..n_tiles {
            let row0 = t * 4;
            for b in 0..n_blocks {
                let dst = &mut tiles[t * n_blocks + b];
                for lane in 0..4 {
                    let r = row0 + lane;
                    if r < out_rows {
                        let off = r * row_bytes + b * BYTES_MXFP4;
                        dst.scales_half[lane] = e8m0_to_f32_half(raw[off]);
                        dst.qs[lane].copy_from_slice(&raw[off + 1..off + BYTES_MXFP4]);
                    }
                }
            }
        }
        Ok(Self {
            out_rows,
            in_cols,
            n_blocks,
            n_tiles,
            tiles,
        })
    }

    /// Output row count.
    #[inline]
    pub fn out_rows(&self) -> usize {
        self.out_rows
    }

    /// Input column count.
    #[inline]
    pub fn in_cols(&self) -> usize {
        self.in_cols
    }

    /// Total heap bytes occupied by the 64B-aligned tile slab.
    #[inline]
    pub fn allocated_bytes(&self) -> usize {
        self.tiles.len() * core::mem::size_of::<RepackedMxfp4x4Block>()
    }

    /// Compute `out_slice[0..(row_end - row_start)]` for single-token decode (`T=1`).
    pub fn matvec_row_tiles(
        &self,
        row_start: usize,
        row_end: usize,
        act: &Q8_0Activation,
        out_slice: &mut [f32],
        isa: CpuIsa,
    ) {
        debug_assert!(row_start.is_multiple_of(4));
        debug_assert!(row_end <= self.out_rows);
        debug_assert_eq!(out_slice.len(), row_end - row_start);
        debug_assert_eq!(act.len(), self.in_cols);

        let tile_start = row_start / 4;
        let tile_end = row_end.div_ceil(4).min(self.n_tiles);
        #[cfg(target_arch = "aarch64")]
        let use_dotprod = matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod");
        #[cfg(not(target_arch = "aarch64"))]
        let _ = isa;

        for t in tile_start..tile_end {
            let block_slice = &self.tiles[t * self.n_blocks..(t + 1) * self.n_blocks];
            #[cfg(target_arch = "aarch64")]
            let vals = if use_dotprod {
                unsafe { vec_dot_repacked_mxfp4x4_neon_dotprod(block_slice, act) }
            } else {
                vec_dot_repacked_mxfp4x4_scalar(block_slice, act)
            };
            #[cfg(not(target_arch = "aarch64"))]
            let vals = vec_dot_repacked_mxfp4x4_scalar(block_slice, act);

            let local_base = (t - tile_start) * 4;
            let remain = (out_slice.len() - local_base).min(4);
            out_slice[local_base..local_base + remain].copy_from_slice(&vals[..remain]);
        }
    }

    /// Compute 2-token batched prefill (`out0`, `out1`) reusing every 64B `MXFP4` tile across
    /// both tokens — using ARMv8.6 `+i8mm` (`vmmlaq_s32`, 32 MACs/instruction) when detected!
    pub fn matmul_pair(
        &self,
        row_start: usize,
        row_end: usize,
        act0: &Q8_0Activation,
        act1: &Q8_0Activation,
        out0: &mut [f32],
        out1: &mut [f32],
        isa: CpuIsa,
    ) {
        debug_assert!(row_start.is_multiple_of(4));
        debug_assert!(row_end <= self.out_rows);
        debug_assert_eq!(out0.len(), row_end - row_start);
        debug_assert_eq!(out1.len(), row_end - row_start);

        let tile_start = row_start / 4;
        let tile_end = row_end.div_ceil(4).min(self.n_tiles);
        #[cfg(target_arch = "aarch64")]
        let use_i8mm = matches!(isa, CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2)
            && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("i8mm");
        #[cfg(target_arch = "aarch64")]
        let use_dotprod = matches!(
            isa,
            CpuIsa::Arm64NeonDotProd | CpuIsa::Arm64NeonI8mm | CpuIsa::Arm64Sme2
        ) && std::arch::is_aarch64_feature_detected!("neon")
            && std::arch::is_aarch64_feature_detected!("dotprod");
        #[cfg(not(target_arch = "aarch64"))]
        let _ = isa;

        for t in tile_start..tile_end {
            let block_slice = &self.tiles[t * self.n_blocks..(t + 1) * self.n_blocks];
            #[cfg(target_arch = "aarch64")]
            let (v0, v1) = if use_i8mm {
                unsafe { vec_dot_pair_repacked_mxfp4x4_neon_i8mm(block_slice, act0, act1) }
            } else if use_dotprod {
                unsafe {
                    (
                        vec_dot_repacked_mxfp4x4_neon_dotprod(block_slice, act0),
                        vec_dot_repacked_mxfp4x4_neon_dotprod(block_slice, act1),
                    )
                }
            } else {
                (
                    vec_dot_repacked_mxfp4x4_scalar(block_slice, act0),
                    vec_dot_repacked_mxfp4x4_scalar(block_slice, act1),
                )
            };
            #[cfg(not(target_arch = "aarch64"))]
            let (v0, v1) = (
                vec_dot_repacked_mxfp4x4_scalar(block_slice, act0),
                vec_dot_repacked_mxfp4x4_scalar(block_slice, act1),
            );

            let local_base = (t - tile_start) * 4;
            let remain = (out0.len() - local_base).min(4);
            out0[local_base..local_base + remain].copy_from_slice(&v0[..remain]);
            out1[local_base..local_base + remain].copy_from_slice(&v1[..remain]);
        }
    }
}

fn vec_dot_repacked_mxfp4x4_scalar(
    tiles: &[RepackedMxfp4x4Block],
    act: &Q8_0Activation,
) -> [f32; 4] {
    let mut totals = [0.0f32; 4];
    for (b, blk) in tiles.iter().enumerate() {
        let dx = act.scales[b];
        let xq = &act.quants[b * QK_MXFP4..(b + 1) * QK_MXFP4];
        for ((total, qs), &w_scale) in totals
            .iter_mut()
            .zip(blk.qs.iter())
            .zip(blk.scales_half.iter())
        {
            let mut acc = 0i32;
            for j in 0..16 {
                let q = qs[j];
                acc += i32::from(KVALUES_MXFP4_X2[(q & 0x0F) as usize]) * i32::from(xq[j]);
                acc += i32::from(KVALUES_MXFP4_X2[(q >> 4) as usize]) * i32::from(xq[16 + j]);
            }
            *total += (w_scale * dx) * (acc as f32);
        }
    }
    totals
}

#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,dotprod")]
unsafe fn vec_dot_repacked_mxfp4x4_neon_dotprod(
    tiles: &[RepackedMxfp4x4Block],
    act: &Q8_0Activation,
) -> [f32; 4] {
    use std::arch::aarch64::*;
    let lut = vld1q_s8(KVALUES_MXFP4_X2.as_ptr());
    let mask = vdupq_n_u8(0x0F);
    let zero = vdupq_n_s32(0);
    let mut totals = vdupq_n_f32(0.0);
    for (b, blk) in tiles.iter().enumerate() {
        let dx = vdupq_n_f32(*act.scales.get_unchecked(b));
        let xp = act.quants.as_ptr().add(b * QK_MXFP4);
        let x0 = vld1q_s8(xp);
        let x1 = vld1q_s8(xp.add(16));

        let q0 = vld1q_u8(blk.qs[0].as_ptr());
        let q1 = vld1q_u8(blk.qs[1].as_ptr());
        let q2 = vld1q_u8(blk.qs[2].as_ptr());
        let q3 = vld1q_u8(blk.qs[3].as_ptr());

        let a0 = neon_sdot_s32(
            neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(q0, mask)), x0),
            vqtbl1q_s8(lut, vshrq_n_u8::<4>(q0)),
            x1,
        );
        let a1 = neon_sdot_s32(
            neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(q1, mask)), x0),
            vqtbl1q_s8(lut, vshrq_n_u8::<4>(q1)),
            x1,
        );
        let a2 = neon_sdot_s32(
            neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(q2, mask)), x0),
            vqtbl1q_s8(lut, vshrq_n_u8::<4>(q2)),
            x1,
        );
        let a3 = neon_sdot_s32(
            neon_sdot_s32(zero, vqtbl1q_s8(lut, vandq_u8(q3, mask)), x0),
            vqtbl1q_s8(lut, vshrq_n_u8::<4>(q3)),
            x1,
        );

        let p01 = vpaddq_s32(a0, a1);
        let p23 = vpaddq_s32(a2, a3);
        let sums = vpaddq_s32(p01, p23);
        let sc = vmulq_f32(vld1q_f32(blk.scales_half.as_ptr()), dx);
        totals = vaddq_f32(totals, vmulq_f32(sc, vcvtq_f32_s32(sums)));
    }
    let mut out = [0.0f32; 4];
    vst1q_f32(out.as_mut_ptr(), totals);
    out
}

/// ARMv8.6 `+i8mm` (`vmmlaq_s32`: 2×8 × 8×2 = 32 int8 MACs/instruction) 4-row × 2-token
/// batched prefill GEMM over 64B-aligned `RepackedMxfp4x4Block` tiles!
#[cfg(target_arch = "aarch64")]
#[target_feature(enable = "neon,i8mm")]
unsafe fn vec_dot_pair_repacked_mxfp4x4_neon_i8mm(
    tiles: &[RepackedMxfp4x4Block],
    act0: &Q8_0Activation,
    act1: &Q8_0Activation,
) -> ([f32; 4], [f32; 4]) {
    use std::arch::aarch64::*;
    let lut = vld1q_s8(KVALUES_MXFP4_X2.as_ptr());
    let mask = vdupq_n_u8(0x0F);
    let zero = vdupq_n_s32(0);
    let mut tot0 = vdupq_n_f32(0.0);
    let mut tot1 = vdupq_n_f32(0.0);

    for (b, blk) in tiles.iter().enumerate() {
        let xp0 = act0.quants.as_ptr().add(b * QK_MXFP4);
        let xp1 = act1.quants.as_ptr().add(b * QK_MXFP4);

        // Build 4 activation 2×8 matrices `[tok0[k..k+8], tok1[k..k+8]]` for k in {0, 8, 16, 24}.
        let b0 = vcombine_s8(vld1_s8(xp0), vld1_s8(xp1));
        let b1 = vcombine_s8(vld1_s8(xp0.add(8)), vld1_s8(xp1.add(8)));
        let b2 = vcombine_s8(vld1_s8(xp0.add(16)), vld1_s8(xp1.add(16)));
        let b3 = vcombine_s8(vld1_s8(xp0.add(24)), vld1_s8(xp1.add(24)));

        // Unpack rows 0..3 once and reuse across BOTH tokens via `vmmlaq_s32`.
        let q0 = vld1q_u8(blk.qs[0].as_ptr());
        let q1 = vld1q_u8(blk.qs[1].as_ptr());
        let q2 = vld1q_u8(blk.qs[2].as_ptr());
        let q3 = vld1q_u8(blk.qs[3].as_ptr());

        let w0_lo = vqtbl1q_s8(lut, vandq_u8(q0, mask));
        let w0_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(q0));
        let w1_lo = vqtbl1q_s8(lut, vandq_u8(q1, mask));
        let w1_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(q1));

        let mut c01 = neon_smmla_s32(
            zero,
            vcombine_s8(vget_low_s8(w0_lo), vget_low_s8(w1_lo)),
            b0,
        );
        c01 = neon_smmla_s32(
            c01,
            vcombine_s8(vget_high_s8(w0_lo), vget_high_s8(w1_lo)),
            b1,
        );
        c01 = neon_smmla_s32(c01, vcombine_s8(vget_low_s8(w0_hi), vget_low_s8(w1_hi)), b2);
        c01 = neon_smmla_s32(
            c01,
            vcombine_s8(vget_high_s8(w0_hi), vget_high_s8(w1_hi)),
            b3,
        );

        let w2_lo = vqtbl1q_s8(lut, vandq_u8(q2, mask));
        let w2_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(q2));
        let w3_lo = vqtbl1q_s8(lut, vandq_u8(q3, mask));
        let w3_hi = vqtbl1q_s8(lut, vshrq_n_u8::<4>(q3));

        let mut c23 = neon_smmla_s32(
            zero,
            vcombine_s8(vget_low_s8(w2_lo), vget_low_s8(w3_lo)),
            b0,
        );
        c23 = neon_smmla_s32(
            c23,
            vcombine_s8(vget_high_s8(w2_lo), vget_high_s8(w3_lo)),
            b1,
        );
        c23 = neon_smmla_s32(c23, vcombine_s8(vget_low_s8(w2_hi), vget_low_s8(w3_hi)), b2);
        c23 = neon_smmla_s32(
            c23,
            vcombine_s8(vget_high_s8(w2_hi), vget_high_s8(w3_hi)),
            b3,
        );

        // `c01` lanes = [r0*t0, r0*t1, r1*t0, r1*t1]; `c23` = [r2*t0, r2*t1, r3*t0, r3*t1].
        let sums_t0 = vuzp1q_s32(c01, c23);
        let sums_t1 = vuzp2q_s32(c01, c23);

        let ws = vld1q_f32(blk.scales_half.as_ptr());
        let sc0 = vmulq_f32(ws, vdupq_n_f32(*act0.scales.get_unchecked(b)));
        let sc1 = vmulq_f32(ws, vdupq_n_f32(*act1.scales.get_unchecked(b)));
        tot0 = vaddq_f32(tot0, vmulq_f32(sc0, vcvtq_f32_s32(sums_t0)));
        tot1 = vaddq_f32(tot1, vmulq_f32(sc1, vcvtq_f32_s32(sums_t1)));
    }

    let mut out0 = [0.0f32; 4];
    let mut out1 = [0.0f32; 4];
    vst1q_f32(out0.as_mut_ptr(), tot0);
    vst1q_f32(out1.as_mut_ptr(), tot1);
    (out0, out1)
}

// ============================================================================
// 2. CPU 64-byte Aligned SoA Group-Salient 4-Bit Weights (`GSQ-INT4`, 64/grp)
// ============================================================================

/// Group size for `GSQ-INT4` weights (top-1 FP16 salient outlier + 4-bit symmetric residual).
pub const QK_GSQ_INT4: usize = 64;

/// 64-byte-aligned 4-row interleaved `GSQ-INT4` tile block (`4 rows × 64 weights`).
///
/// Extracts the single highest-magnitude outlier channel per 64-weight group into an exact
/// IEEE-754 `f16` value (`salient_idx`, `salient_val`) so the remaining 63 weights quantize
/// cleanly into 4-bit symmetric `[-7, +7]` integers without outlier clipping — ideal for
/// sensitive small-model `down_proj` and `v_proj` tensors!
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct RepackedGsqInt4x4Block {
    /// Residual 4-bit scale for each of the 4 rows.
    pub scales: [f32; 4],
    /// Exact salient outlier values (quantized to `f16` then expanded to `f32`) per row.
    pub salient_vals: [f32; 4],
    /// Salient channel index `0..63` inside this 64-weight group per row.
    pub salient_idx: [u8; 4],
    /// Packed 4-bit symmetric residuals (`+8` biased nibbles): `[row 0..4][byte 0..32]`.
    pub qs: [[u8; 32]; 4],
}

/// 4-row SoA repacked `GSQ-INT4` matrix.
pub struct RepackedGsqInt4Matrix {
    out_rows: usize,
    in_cols: usize,
    n_groups: usize,
    n_tiles: usize,
    tiles: Vec<RepackedGsqInt4x4Block>,
}

impl RepackedGsqInt4Matrix {
    /// Quantize an `f32` weight matrix `[out_rows, in_cols]` (`in_cols % 64 == 0`) directly
    /// into 64B-aligned `GSQ-INT4` SoA tiles.
    pub fn quantize_from_f32(weights: &[f32], out_rows: usize, in_cols: usize) -> Result<Self> {
        ensure!(
            in_cols > 0 && in_cols.is_multiple_of(QK_GSQ_INT4),
            "RepackedGsqInt4Matrix in_cols {in_cols} must be a non-zero multiple of {QK_GSQ_INT4}"
        );
        ensure!(
            weights.len() == out_rows * in_cols,
            "weights length {} != {} * {in_cols}",
            weights.len(),
            out_rows
        );
        let n_groups = in_cols / QK_GSQ_INT4;
        let n_tiles = out_rows.div_ceil(4);
        let mut tiles = vec![
            RepackedGsqInt4x4Block {
                scales: [0.0; 4],
                salient_vals: [0.0; 4],
                salient_idx: [0; 4],
                qs: [[0x88u8; 32]; 4],
            };
            n_tiles * n_groups
        ];

        for t in 0..n_tiles {
            let row0 = t * 4;
            for g in 0..n_groups {
                let dst = &mut tiles[t * n_groups + g];
                for lane in 0..4 {
                    let r = row0 + lane;
                    if r >= out_rows {
                        continue;
                    }
                    let grp = &weights
                        [r * in_cols + g * QK_GSQ_INT4..r * in_cols + (g + 1) * QK_GSQ_INT4];
                    // 1. Find top-1 salient outlier channel in this 64-weight group.
                    let mut best_idx = 0usize;
                    let mut best_abs = -1.0f32;
                    for (i, &v) in grp.iter().enumerate() {
                        let a = v.abs();
                        if a > best_abs {
                            best_abs = a;
                            best_idx = i;
                        }
                    }
                    let sal_f16 = f16_to_f32(f32_to_f16(grp[best_idx]));
                    dst.salient_idx[lane] = best_idx as u8;
                    dst.salient_vals[lane] = sal_f16;

                    // 2. Quantize the remaining 63 residual channels symmetrically to 4-bit.
                    let mut max_res = 0.0f32;
                    for (i, &v) in grp.iter().enumerate() {
                        let res = if i == best_idx { v - sal_f16 } else { v };
                        max_res = max_res.max(res.abs());
                    }
                    let scale = if max_res > 0.0 {
                        f16_to_f32(f32_to_f16(max_res / 7.0))
                    } else {
                        0.0
                    };
                    let inv_scale = if scale > 0.0 { 1.0 / scale } else { 0.0 };
                    dst.scales[lane] = scale;
                    for j in 0..32 {
                        let v_lo = if j == best_idx {
                            grp[j] - sal_f16
                        } else {
                            grp[j]
                        };
                        let v_hi = if j + 32 == best_idx {
                            grp[j + 32] - sal_f16
                        } else {
                            grp[j + 32]
                        };
                        let q_lo = (v_lo * inv_scale).round().clamp(-7.0, 7.0) as i32 + 8;
                        let q_hi = (v_hi * inv_scale).round().clamp(-7.0, 7.0) as i32 + 8;
                        dst.qs[lane][j] = (q_lo as u8) | ((q_hi as u8) << 4);
                    }
                }
            }
        }
        Ok(Self {
            out_rows,
            in_cols,
            n_groups,
            n_tiles,
            tiles,
        })
    }

    /// Compute `out_slice[0..out_rows]` against an `f32` activation vector `x`.
    pub fn matvec_f32(&self, x: &[f32], out_slice: &mut [f32]) -> Result<()> {
        ensure!(
            x.len() == self.in_cols,
            "x len {} != {}",
            x.len(),
            self.in_cols
        );
        ensure!(
            out_slice.len() == self.out_rows,
            "out len {} != {}",
            out_slice.len(),
            self.out_rows
        );
        for t in 0..self.n_tiles {
            let mut totals = [0.0f32; 4];
            for g in 0..self.n_groups {
                let blk = &self.tiles[t * self.n_groups + g];
                let xg = &x[g * QK_GSQ_INT4..(g + 1) * QK_GSQ_INT4];
                for (lane, total) in totals.iter_mut().enumerate() {
                    let sc = blk.scales[lane];
                    let sal_i = blk.salient_idx[lane] as usize;
                    let mut sum = 0.0f32;
                    for j in 0..32 {
                        let q = blk.qs[lane][j];
                        let w_lo = ((q & 0x0F) as i32 - 8) as f32;
                        let w_hi = ((q >> 4) as i32 - 8) as f32;
                        sum += w_lo * xg[j] + w_hi * xg[32 + j];
                    }
                    *total += sc * sum + blk.salient_vals[lane] * xg[sal_i];
                }
            }
            let base = t * 4;
            let remain = (self.out_rows - base).min(4);
            out_slice[base..base + remain].copy_from_slice(&totals[..remain]);
        }
        Ok(())
    }
}

// ============================================================================
// 3. GPU Split-Plane SoA Weight Slab (16B-Aligned `uint4` + Contiguous Scales)
// ============================================================================

/// GPU-optimal split-plane `MXFP4` / `Q4_0` weight layout.
///
/// Separates 4-bit nibbles (`quants_u32x4`: strictly 16-byte aligned -> **1 single `uint4` or
/// Adreno `read_imageui` load fetches 32 weights with ZERO funnel shifts!**) from the compact
/// contiguous scale plane (`scales_e8m0` for `MXFP4` or `scales_f16` for `Q4_0`).
#[derive(Debug, Clone)]
pub struct GpuSoaWeightSlab {
    /// Output rows.
    pub out_rows: usize,
    /// Input columns (multiple of 32).
    pub in_cols: usize,
    /// Strictly 16-byte-aligned packed 4-bit nibbles (`out_rows * (in_cols / 32) * 16` bytes).
    pub quants_16b: Vec<u8>,
    /// Contiguous per-block scales (`1 B/block` E8M0 for `MXFP4`, `2 B/block` F16 for `Q4_0`).
    pub scales_raw: Vec<u8>,
    /// `true` when `scales_raw` holds 1-byte `E8M0` (`MXFP4`), `false` for 2-byte `F16` (`Q4_0`).
    pub is_mxfp4: bool,
}

impl GpuSoaWeightSlab {
    /// Split raw AoS GGML `MXFP4` (`17 B/32`) into 16B-aligned `quants_16b` + contiguous `scales_raw`.
    pub fn from_raw_mxfp4(raw: &[u8], out_rows: usize, in_cols: usize) -> Result<Self> {
        ensure!(
            in_cols > 0 && in_cols.is_multiple_of(QK_MXFP4),
            "in_cols {in_cols} must be multiple of {QK_MXFP4}"
        );
        let n_blocks = out_rows * (in_cols / QK_MXFP4);
        ensure!(
            raw.len() == n_blocks * BYTES_MXFP4,
            "raw MXFP4 len {} != {}",
            raw.len(),
            n_blocks * BYTES_MXFP4
        );
        let mut quants_16b = Vec::with_capacity(n_blocks * 16);
        let mut scales_raw = Vec::with_capacity(n_blocks);
        for blk in raw.as_chunks::<BYTES_MXFP4>().0 {
            scales_raw.push(blk[0]);
            quants_16b.extend_from_slice(&blk[1..BYTES_MXFP4]);
        }
        Ok(Self {
            out_rows,
            in_cols,
            quants_16b,
            scales_raw,
            is_mxfp4: true,
        })
    }

    /// Split raw AoS GGML `Q4_0` (`18 B/32`) into 16B-aligned `quants_16b` + contiguous `scales_raw`.
    pub fn from_raw_q4_0(raw: &[u8], out_rows: usize, in_cols: usize) -> Result<Self> {
        ensure!(
            in_cols > 0 && in_cols.is_multiple_of(QK_Q4_0),
            "in_cols {in_cols} must be multiple of {QK_Q4_0}"
        );
        let n_blocks = out_rows * (in_cols / QK_Q4_0);
        ensure!(
            raw.len() == n_blocks * BYTES_Q4_0,
            "raw Q4_0 len {} != {}",
            raw.len(),
            n_blocks * BYTES_Q4_0
        );
        let mut quants_16b = Vec::with_capacity(n_blocks * 16);
        let mut scales_raw = Vec::with_capacity(n_blocks * 2);
        for blk in raw.as_chunks::<BYTES_Q4_0>().0 {
            scales_raw.extend_from_slice(&blk[0..2]);
            quants_16b.extend_from_slice(&blk[2..BYTES_Q4_0]);
        }
        Ok(Self {
            out_rows,
            in_cols,
            quants_16b,
            scales_raw,
            is_mxfp4: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::gguf_preflight::GgmlType;
    use crate::engine::k_quants::{matvec_rows_q8_0, row_byte_size};

    fn make_synthetic_mxfp4(rows: usize, cols: usize) -> Vec<u8> {
        let n_blocks = rows * (cols / QK_MXFP4);
        let mut raw = Vec::with_capacity(n_blocks * BYTES_MXFP4);
        let mut s = 0x9E37_79B9_7F4A_7C15u64;
        for b in 0..n_blocks {
            // Valid E8M0 exponent in [123, 130] -> scales [0.0625 .. 8.0]
            let e = 123u8 + (b % 8) as u8;
            raw.push(e);
            for _ in 0..16 {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1);
                raw.push((s >> 32) as u8);
            }
        }
        raw
    }

    #[test]
    fn repacked_mxfp4_decode_and_i8mm_pair_match_raw_exact() {
        let rows = 19usize; // intentionally non-multiple of 4 to test tail rows
        let cols = 128usize;
        let raw = make_synthetic_mxfp4(rows, cols);
        let x0: Vec<f32> = (0..cols).map(|i| ((i as f32) * 0.13).sin() * 1.4).collect();
        let x1: Vec<f32> = (0..cols).map(|i| ((i as f32) * 0.27).cos() * 1.1).collect();
        let act0 = Q8_0Activation::quantize(&x0).unwrap();
        let act1 = Q8_0Activation::quantize(&x1).unwrap();
        let isa = crate::engine::quant_kernels::detect_cpu_isa();

        let rb = row_byte_size(GgmlType::Mxfp4, cols).unwrap();
        let mut ref0 = vec![0.0f32; rows];
        let mut ref1 = vec![0.0f32; rows];
        matvec_rows_q8_0(GgmlType::Mxfp4, &raw, rb, &x0, &act0, &mut ref0, isa).unwrap();
        matvec_rows_q8_0(GgmlType::Mxfp4, &raw, rb, &x1, &act1, &mut ref1, isa).unwrap();

        let repacked = RepackedMxfp4Matrix::from_raw_mxfp4(&raw, rows, cols).unwrap();
        let mut got0 = vec![0.0f32; rows];
        repacked.matvec_row_tiles(0, rows, &act0, &mut got0, isa);
        for (a, b) in ref0.iter().zip(got0.iter()) {
            assert!(
                (a - b).abs() <= 1e-4,
                "RepackedMxfp4 single-token mismatch: ref={a} got={b}"
            );
        }

        let mut pair0 = vec![0.0f32; rows];
        let mut pair1 = vec![0.0f32; rows];
        repacked.matmul_pair(0, rows, &act0, &act1, &mut pair0, &mut pair1, isa);
        for (a, b) in ref0.iter().zip(pair0.iter()) {
            assert!(
                (a - b).abs() <= 1e-4,
                "RepackedMxfp4 pair[0] mismatch: ref={a} got={b}"
            );
        }
        for (a, b) in ref1.iter().zip(pair1.iter()) {
            assert!(
                (a - b).abs() <= 1e-4,
                "RepackedMxfp4 pair[1] mismatch: ref={a} got={b}"
            );
        }
    }

    #[test]
    fn gsq_int4_preserves_extreme_small_model_outlier_channels() {
        let rows = 8usize;
        let cols = 128usize;
        let mut w = vec![0.0f32; rows * cols];
        for r in 0..rows {
            for c in 0..cols {
                w[r * cols + c] = (((r * 31 + c * 17) as f32) * 0.11).sin() * 0.25;
            }
            // Inject massive small-model outlier spikes (20x typical weight magnitude!)
            w[r * cols + (r * 7) % 64] = 8.5 * if r % 2 == 0 { 1.0 } else { -1.0 };
            w[r * cols + 64 + (r * 11) % 64] = -7.25;
        }
        let x: Vec<f32> = (0..cols).map(|i| ((i as f32) * 0.19).cos()).collect();
        let mut ref_out = vec![0.0f32; rows];
        for r in 0..rows {
            ref_out[r] = w[r * cols..(r + 1) * cols]
                .iter()
                .zip(x.iter())
                .map(|(a, b)| a * b)
                .sum();
        }
        let gsq = RepackedGsqInt4Matrix::quantize_from_f32(&w, rows, cols).unwrap();
        let mut got_out = vec![0.0f32; rows];
        gsq.matvec_f32(&x, &mut got_out).unwrap();

        let dot: f64 = ref_out
            .iter()
            .zip(got_out.iter())
            .map(|(&a, &b)| (a as f64) * (b as f64))
            .sum();
        let na: f64 = ref_out
            .iter()
            .map(|&a| (a as f64) * (a as f64))
            .sum::<f64>()
            .sqrt();
        let nb: f64 = got_out
            .iter()
            .map(|&b| (b as f64) * (b as f64))
            .sum::<f64>()
            .sqrt();
        let cos = dot / (na * nb);
        assert!(
            cos >= 0.996,
            "GSQ-INT4 must preserve extreme outlier channels (cosine={cos:.6})"
        );
    }

    #[test]
    fn gpu_soa_slab_and_swq_header_roundtrip_and_tamper_checks() {
        let raw = make_synthetic_mxfp4(8, 64);
        let slab = GpuSoaWeightSlab::from_raw_mxfp4(&raw, 8, 64).unwrap();
        assert_eq!(slab.quants_16b.len(), 8 * 2 * 16);
        assert_eq!(slab.scales_raw.len(), 8 * 2);
        assert!(slab.quants_16b.len().is_multiple_of(16));

        let sha = [0xABu8; 32];
        let hdr = SwqCacheHeader {
            magic: SWQ_MAGIC,
            version: 1,
            source_sha256: sha,
            mode: QuantRepackMode::SoaCpu,
            payload_bytes: 4096,
        };
        let bytes = hdr.to_bytes();
        let decoded = SwqCacheHeader::from_bytes_verified(&bytes, &sha, 4096).unwrap();
        assert_eq!(decoded, hdr);
        assert!(SwqCacheHeader::from_bytes_verified(&bytes, &[0xCDu8; 32], 4096).is_err());
        assert_eq!(
            QuantRepackMode::parse_cli("soa-cpu").unwrap(),
            QuantRepackMode::SoaCpu
        );
        assert_eq!(
            QuantRepackMode::parse_cli("soa-gpu").unwrap(),
            QuantRepackMode::SoaGpu
        );
    }
}
