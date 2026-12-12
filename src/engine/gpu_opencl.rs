//! Pure-Rust OpenCL 1.2/2.0/3.0 GPU compute backend (`dlopen`, zero C/C++ build deps).
//!
//! Designed specifically for **mobile Android GPUs** where OpenCL is unlocked
//! via `<uses-native-library android:required="false">`:
//! - **Qualcomm Adreno 6xx/7xx/8xx** (`libOpenCL.so`): leverages
//!   `cl_khr_image2d_from_buffer` (Adreno L1 texture-cache `read_imageui` fast
//!   path), `cl_qcom_dot_product8`, `cl_khr_fp16`, and `cl_khr_subgroups`.
//! - **Google Pixel PowerVR DXT / CXTP** (`libOpenCL-pixel.so`): 128-wide SIMD
//!   compute with native FP16 and quantized matvec.
//! - **ARM Mali / Immortalis** (`libOpenCL.so` / `libGLES_mali.so`): 16-wide
//!   subgroups + `cl_arm_integer_dot_product_int8`.
//!
//! Supports **100% native GSQ-RCO weights** (`IQ4_XS_RCO`, `Q2_K_XL`, `Q4_K`,
//! `Q6_K`, `Q8_0`, `Q4_0`, `F32`) and **all 6 GSQ / TurboQuant KV compression
//! modes** (`F16`, `GsqQ4_0`, `RotatedQ4_0` FWHT, `TurboQuantK4V2`,
//! `RotatedQ2_0`, and `TurboQuantK3V2` 3-bit K + 1-bit QJL + 2-bit V) in a
//! zero-mid-token-sync asynchronous single-command-queue decode pipeline.

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};
use std::fmt;

use super::gguf_preflight::GgmlType;

/// Classified OpenCL GPU silicon vendor family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OpenClVendorFamily {
    /// Qualcomm Adreno (`libOpenCL.so`, supports `cl_qcom_dot_product8` & `image2d_t` texture cache).
    QualcommAdreno,
    /// ARM Mali / Immortalis (`libOpenCL.so` / `libGLES_mali.so`).
    ArmMali,
    /// Imagination PowerVR (`libOpenCL-pixel.so` on Pixel 10/11 Tensor G5/G6).
    ImaginationPowerVr,
    /// AMD Radeon / RDNA / Xclipse.
    Amd,
    /// NVIDIA GeForce / Tegra.
    Nvidia,
    /// Intel Arc / Iris / UHD.
    Intel,
    /// Apple GPU (macOS OpenCL compatibility runtime).
    Apple,
    /// Other or unidentified OpenCL GPU vendor.
    Other,
}

impl OpenClVendorFamily {
    /// Classify vendor from OpenCL `CL_DEVICE_VENDOR` and `CL_DEVICE_NAME`.
    pub fn classify(vendor: &str, name: &str) -> Self {
        let v = vendor.to_ascii_lowercase();
        let n = name.to_ascii_lowercase();
        if v.contains("qualcomm") || n.contains("adreno") {
            Self::QualcommAdreno
        } else if v.contains("arm") || n.contains("mali") || n.contains("immortalis") {
            Self::ArmMali
        } else if v.contains("imagination")
            || n.contains("powervr")
            || n.contains("b-series")
            || n.contains("dxt")
            || n.contains("cxtp")
        {
            Self::ImaginationPowerVr
        } else if v.contains("amd")
            || v.contains("advanced micro")
            || n.contains("radeon")
            || n.contains("xclipse")
        {
            Self::Amd
        } else if v.contains("nvidia")
            || n.contains("geforce")
            || n.contains("rtx")
            || n.contains("quadro")
        {
            Self::Nvidia
        } else if v.contains("intel") {
            Self::Intel
        } else if v.contains("apple") {
            Self::Apple
        } else {
            Self::Other
        }
    }

    /// Canonical lowercase label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::QualcommAdreno => "qualcomm-adreno",
            Self::ArmMali => "arm-mali",
            Self::ImaginationPowerVr => "imagination-powervr",
            Self::Amd => "amd",
            Self::Nvidia => "nvidia",
            Self::Intel => "intel",
            Self::Apple => "apple",
            Self::Other => "other",
        }
    }
}

impl fmt::Display for OpenClVendorFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Measured OpenCL GPU device capabilities reported by [`OpenClComputeBackend::probe`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenClDeviceInfo {
    /// Flat device ordinal across discovered OpenCL GPU devices.
    pub ordinal: usize,
    /// Platform index in `clGetPlatformIDs`.
    pub platform_index: usize,
    /// Device index within its platform.
    pub device_index: usize,
    /// OpenCL shared library path that successfully loaded this runtime.
    pub library_path: String,
    /// Human-readable OpenCL `CL_DEVICE_NAME`.
    pub name: String,
    /// OpenCL `CL_DEVICE_VENDOR`.
    pub vendor: String,
    /// OpenCL `CL_DEVICE_VERSION` string.
    pub version: String,
    /// Classified silicon vendor family.
    pub vendor_family: OpenClVendorFamily,
    /// `CL_DEVICE_GLOBAL_MEM_SIZE` in bytes.
    pub global_mem_bytes: u64,
    /// `CL_DEVICE_MAX_MEM_ALLOC_SIZE` in bytes.
    pub max_mem_alloc_bytes: u64,
    /// `CL_DEVICE_MAX_COMPUTE_UNITS`.
    pub max_compute_units: u32,
    /// `CL_DEVICE_MAX_WORK_GROUP_SIZE`.
    pub max_work_group_size: u64,
    /// `CL_DEVICE_LOCAL_MEM_SIZE` in bytes.
    pub local_mem_bytes: u64,
    /// `CL_DEVICE_HOST_UNIFIED_MEMORY`.
    pub unified_memory: bool,
    /// `CL_DEVICE_IMAGE_SUPPORT`.
    pub image_support: bool,
    /// `CL_DEVICE_IMAGE2D_MAX_WIDTH`.
    pub image2d_max_width: u64,
    /// Whether `cl_khr_fp16` is present in `CL_DEVICE_EXTENSIONS`.
    pub has_fp16: bool,
    /// Whether `cl_khr_subgroups` or `cl_intel_subgroups` is present.
    pub has_subgroups: bool,
    /// Whether Qualcomm `cl_qcom_dot_product8` is present.
    pub has_qcom_dot_product8: bool,
    /// Whether ARM `cl_arm_integer_dot_product_int8` is present.
    pub has_arm_dot_product8: bool,
    /// Whether `cl_khr_image2d_from_buffer` is present (zero-copy Adreno `image2d_t` texture cache).
    pub has_image2d_from_buffer: bool,
}

impl OpenClDeviceInfo {
    /// Returns `true` when this device is a software/CPU OpenCL implementation (PoCL, Mesa Rusticl CPU).
    pub fn is_software_device(&self) -> bool {
        let n = self.name.to_ascii_lowercase();
        let v = self.vendor.to_ascii_lowercase();
        n.contains("pocl")
            || n.contains("llvmpipe")
            || n.contains("cpu")
            || n.contains("software")
            || v.contains("pocl")
    }

    /// Returns `true` when this OpenCL GPU can run Selfware's 64-thread workgroup kernels.
    pub fn supports_selfware_compute(&self, allow_software: bool) -> bool {
        if !allow_software && self.is_software_device() {
            return false;
        }
        // On Apple Silicon, Metal Single-CB is always faster than Apple's deprecated OpenCL 1.2 runtime.
        if self.vendor_family == OpenClVendorFamily::Apple && !allow_software {
            return false;
        }
        self.max_work_group_size >= 64 && self.local_mem_bytes >= 4096
    }

    /// Returns `true` when Adreno `image2d_t` L1 texture-cache reads over weight buffers
    /// are supported and profitable on this device.
    pub fn prefers_adreno_image2d_weights(&self) -> bool {
        self.vendor_family == OpenClVendorFamily::QualcommAdreno
            && self.image_support
            && self.has_image2d_from_buffer
            && self.image2d_max_width >= 4096
    }
}

/// Outcome of probing OpenCL runtimes on the current host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpenClProbeStatus {
    /// One or more OpenCL GPU devices were discovered.
    Available {
        /// Discovered OpenCL GPU devices ordered by discovery index.
        devices: Vec<OpenClDeviceInfo>,
    },
    /// No usable OpenCL GPU driver or library is available on this host.
    Unavailable {
        /// Honest diagnostic reason.
        reason: String,
    },
}

/// All OpenCL compute kernels compiled into the Selfware runtime program.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OpenClKernelKind {
    /// `out[r] = dot(W_f32[r], x)` (`4` rows/WG).
    MatvecF32,
    /// 4-row × 16-lane `Q8_0` (`34 B / 32`) decode matvec.
    MatvecQ8_0R4,
    /// 4-row × 16-lane `Q4_0` (`18 B / 32`) decode matvec.
    MatvecQ4_0R4,
    /// 4-row × 16-lane **GSQ-RCO `IQ4_XS`** (`136 B / 256`, 16-entry non-linear LUT) matvec.
    MatvecIq4XsR4,
    /// 4-row × 16-lane `Q4_K` (`144 B / 256`) matvec (Qwen2.5-Coder-1.5B `Q4_K_M`).
    MatvecQ4KR4,
    /// 4-row × 16-lane `Q6_K` (`210 B / 256`) matvec (LFM3 `Q6_K_SLQ`).
    MatvecQ6KR4,
    /// 4-row × 16-lane **GSQ-RCO `Q2_K`** (`84 B / 256`) matvec (Inkling-2-Mini / MedGemma `Q2_K_XL`).
    MatvecQ2KR4,
    /// 4-row × 16-lane **OCP `MXFP4`** (`17 B / 32`, `E2M1 + E8M0`) decode matvec.
    MatvecMxfp4R4,
    /// 4-row × 16-lane **Split-Plane SoA `MXFP4`** (`16 B uint4` aligned nibbles + contiguous `E8M0` scales).
    MatvecMxfp4Soa,
    /// Adreno `image2d_t` texture-cached 4-row `Q8_0` decode matvec (`read_imageui`).
    MatvecQ8_0R4Img,
    /// Adreno `image2d_t` texture-cached 4-row `Q4_0` decode matvec (`read_imageui`).
    MatvecQ4_0R4Img,
    /// `y[i] = x[i] * rsqrt(mean(x^2) + eps) * w[i]`.
    RmsNormF32,
    /// `out[i] = gelu_tanh(gate[i]) * up[i]`.
    GegluMulF32,
    /// `out[i] = silu(gate[i]) * up[i]`.
    SiluMulF32,
    /// `out[i] = a[i] + b[i]`.
    AddF32,
    /// `logits[i] = cap * tanh(logits[i] / cap)`.
    LogitSoftcapF32,
    /// Fused per-head RMSNorm + dual-theta NeoX RoPE + compressed GSQ/TurboQuant KV ring write
    /// (`mode 0=F16, 1=GsqQ4_0, 2=RotatedQ4_0, 3=TurboQuantK4V2, 4=RotatedQ2_0, 5=TurboQuantK3V2`).
    Gemma3QkNormRopeKvWriteCompressed,
    /// Single-queue online-softmax FlashAttention-2 decode across all 6 KV modes (`0..=5`).
    Gemma3FlashAttnDecodeCompressed,
    /// Stage 1 parallel GPU argmax over `vocab_size` logits.
    ArgmaxF32Part1,
    /// Stage 2 final GPU argmax reduction -> 4-byte `u32` token ID.
    ArgmaxF32Part2,
}

impl OpenClKernelKind {
    /// OpenCL C entrypoint symbol name.
    pub const fn kernel_name(self) -> &'static str {
        match self {
            Self::MatvecF32 => "sw_matvec_f32",
            Self::MatvecQ8_0R4 => "sw_matvec_q8_0_r4",
            Self::MatvecQ4_0R4 => "sw_matvec_q4_0_r4",
            Self::MatvecIq4XsR4 => "sw_matvec_iq4_xs_r4",
            Self::MatvecQ4KR4 => "sw_matvec_q4_k_r4",
            Self::MatvecQ6KR4 => "sw_matvec_q6_k_r4",
            Self::MatvecQ2KR4 => "sw_matvec_q2_k_r4",
            Self::MatvecMxfp4R4 => "sw_matvec_mxfp4_r4",
            Self::MatvecMxfp4Soa => "sw_matvec_mxfp4_soa",
            Self::MatvecQ8_0R4Img => "sw_matvec_q8_0_r4_img",
            Self::MatvecQ4_0R4Img => "sw_matvec_q4_0_r4_img",
            Self::RmsNormF32 => "sw_rmsnorm_f32",
            Self::GegluMulF32 => "sw_geglu_mul_f32",
            Self::SiluMulF32 => "sw_silu_mul_f32",
            Self::AddF32 => "sw_add_f32",
            Self::LogitSoftcapF32 => "sw_logit_softcap_f32",
            Self::Gemma3QkNormRopeKvWriteCompressed => "sw_gemma3_qk_norm_rope_kv_write_compressed",
            Self::Gemma3FlashAttnDecodeCompressed => "sw_gemma3_flash_attn_decode_compressed",
            Self::ArgmaxF32Part1 => "sw_argmax_f32_part1",
            Self::ArgmaxF32Part2 => "sw_argmax_f32_part2",
        }
    }

    /// Map a GGML quantization type to its OpenCL 4-row matvec kernel, if supported.
    pub fn matvec_for_ggml(qtype: GgmlType) -> Option<Self> {
        match qtype {
            GgmlType::F32 => Some(Self::MatvecF32),
            GgmlType::Q8_0 => Some(Self::MatvecQ8_0R4),
            GgmlType::Q4_0 => Some(Self::MatvecQ4_0R4),
            GgmlType::Iq4Xs => Some(Self::MatvecIq4XsR4),
            GgmlType::Q4K => Some(Self::MatvecQ4KR4),
            GgmlType::Q6K => Some(Self::MatvecQ6KR4),
            GgmlType::Q2K => Some(Self::MatvecQ2KR4),
            GgmlType::Mxfp4 => Some(Self::MatvecMxfp4R4),
            _ => None,
        }
    }

    /// All compiled OpenCL kernel variants.
    pub const ALL: [Self; 20] = [
        Self::MatvecF32,
        Self::MatvecQ8_0R4,
        Self::MatvecQ4_0R4,
        Self::MatvecIq4XsR4,
        Self::MatvecQ4KR4,
        Self::MatvecQ6KR4,
        Self::MatvecQ2KR4,
        Self::MatvecMxfp4R4,
        Self::MatvecMxfp4Soa,
        Self::MatvecQ8_0R4Img,
        Self::MatvecQ4_0R4Img,
        Self::RmsNormF32,
        Self::GegluMulF32,
        Self::SiluMulF32,
        Self::AddF32,
        Self::LogitSoftcapF32,
        Self::Gemma3QkNormRopeKvWriteCompressed,
        Self::Gemma3FlashAttnDecodeCompressed,
        Self::ArgmaxF32Part1,
        Self::ArgmaxF32Part2,
    ];
}

/// Complete self-contained OpenCL C 1.2+ compute source for Selfware GSQ-RCO weights
/// and GSQ / TurboQuant compressed KV cache inference.
///
/// Compiled at runtime with optional feature defines (`-DHAS_SUBGROUPS`, `-DHAS_FP16`,
/// `-DHAS_IMAGE2D_BUF`). Zero external headers required.
pub const OPENCL_KERNELS_SOURCE: &str = r#"
#ifdef HAS_SUBGROUPS
#pragma OPENCL EXTENSION cl_khr_subgroups : enable
#endif
#ifdef HAS_FP16
#pragma OPENCL EXTENSION cl_khr_fp16 : enable
#endif
#ifdef HAS_SUBGROUPS
#pragma OPENCL EXTENSION cl_khr_subgroups : enable
#endif

// Portable OpenCL 1.2 / 2.0 / 3.0 nearest-neighbor texel sampler for Adreno L1 image2d_t reads.
__constant sampler_t SW_IMG_SAMPLER = CLK_NORMALIZED_COORDS_FALSE | CLK_ADDRESS_NONE | CLK_FILTER_NEAREST;

// Exact IEEE-754 binary16 -> float32 decode (works identically with or without cl_khr_fp16).
inline float sw_f16_to_f32(ushort h) {
#ifdef HAS_FP16
    return (float)as_half(h);
#else
    uint s = (uint)(h & 0x8000u) << 16;
    uint e = (uint)((h >> 10) & 0x1Fu);
    uint m = (uint)(h & 0x03FFu);
    uint bits;
    if (e == 0u) {
        if (m == 0u) {
            bits = s;
        } else {
            e = 113u;
            while ((m & 0x0400u) == 0u) { m <<= 1; e -= 1u; }
            m &= 0x03FFu;
            bits = s | (e << 23) | (m << 13);
        }
    } else if (e == 31u) {
        bits = s | 0x7F800000u | (m << 13);
    } else {
        bits = s | ((e + 112u) << 23) | (m << 13);
    }
    return as_float(bits);
#endif
}

inline ushort sw_f32_to_f16(float f) {
    uint bits = as_uint(f);
    uint s = (bits >> 16) & 0x8000u;
    int e = (int)((bits >> 23) & 0xFFu) - 112;
    uint m = bits & 0x007FFFFFu;
    if (e <= 0) {
        if (e < -10) return (ushort)s;
        m = (m | 0x00800000u) >> (1 - e);
        return (ushort)(s | ((m + 0x1000u) >> 13));
    } else if (e >= 31) {
        return (ushort)(s | 0x7C00u);
    }
    uint rounded = m + 0x1000u;
    if (rounded >= 0x00800000u) {
        rounded = 0u;
        e += 1;
        if (e >= 31) return (ushort)(s | 0x7C00u);
    }
    return (ushort)(s | ((uint)e << 10) | (rounded >> 13));
}

inline ushort sw_load_u16(__global const uchar *p) {
    return (ushort)p[0] | ((ushort)p[1] << 8);
}

inline uint sw_load_u32_unaligned(__global const uchar *p) {
    return (uint)p[0] | ((uint)p[1] << 8) | ((uint)p[2] << 16) | ((uint)p[3] << 24);
}

// 16-entry non-linear Gaussian codebook for GGML IQ4_XS / IQ4_NL (GSQ-RCO weights).
__constant signed char KVALUES_IQ4NL[16] = {
    -127, -104, -83, -65, -49, -35, -22, -10,
       1,   13,  25,  38,  53,  69,  89, 113
};

// Exact 16-entry doubled OCP FP4 E2M1 codebook matching GGML_TYPE_MXFP4 = 39.
__constant signed char KVALUES_MXFP4_X2[16] = {
    0,  1,  2,  3,  4,  6,  8,  12,
    0, -1, -2, -3, -4, -6, -8, -12
};

inline float sw_e8m0_to_f32_half(uchar x) {
    if (x == (uchar)255) return 0.0f;
    uint bits = (x < (uchar)2) ? (0x00200000u << (uint)x) : (((uint)x - 1u) << 23);
    return as_float(bits);
}

// 2-bit Gaussian Lloyd-Max centroids (N(0,1)) for TurboQuant V & RotatedQ2_0.
__constant float LLOYD_2B[4] = {
    -1.5104176f, -0.4527800f, 0.4527800f, 1.5104176f
};

// 3-bit Gaussian Lloyd-Max centroids (N(0,1)) for TurboQuantK3V2 K.
__constant float LLOYD_3B[8] = {
    -2.1519456f, -1.3439093f, -0.7560053f, -0.2450942f,
     0.2450942f,  0.7560053f,  1.3439093f,  2.1519456f
};

// Exact 32-point normalized Sylvester Fast Walsh-Hadamard Transform in __local memory.
// All 64 work-items in the workgroup enter every barrier unconditionally (OpenCL 1.2+ spec).
inline void sw_fwht_32(__local float *buf, uint tid) {
    for (uint stride = 1u; stride < 32u; stride <<= 1) {
        barrier(CLK_LOCAL_MEM_FENCE);
        float res = 0.0f;
        if (tid < 32u) {
            uint partner = tid ^ stride;
            float a = buf[tid];
            float b = buf[partner];
            res = ((tid & stride) == 0u) ? (a + b) : (b - a);
        }
        barrier(CLK_LOCAL_MEM_FENCE);
        if (tid < 32u) {
            buf[tid] = res;
        }
    }
    barrier(CLK_LOCAL_MEM_FENCE);
    if (tid < 32u) {
        buf[tid] *= 0.1767766953f; // 1 / sqrt(32)
    }
    barrier(CLK_LOCAL_MEM_FENCE);
}

// Reduce 16 lanes inside a 64-thread (4 rows x 16 lanes) workgroup.
inline void sw_r4_reduce_store(
    float partial,
    uint tid,
    uint row_in_wg,
    uint lane,
    uint row,
    uint out_rows,
    uint out_off,
    __local float *sh,
    __global float *out
) {
#ifdef HAS_SUBGROUPS
    if (get_sub_group_size() == 16u) {
        float tot = sub_group_reduce_add(partial);
        if (lane == 0u && row < out_rows) {
            out[out_off + row] = tot;
        }
        return;
    }
#endif
    sh[tid] = partial;
    barrier(CLK_LOCAL_MEM_FENCE);
    uint base = row_in_wg << 4;
    if (lane < 8u) sh[base + lane] += sh[base + lane + 8u];
    barrier(CLK_LOCAL_MEM_FENCE);
    if (lane < 4u) sh[base + lane] += sh[base + lane + 4u];
    barrier(CLK_LOCAL_MEM_FENCE);
    if (lane < 2u) sh[base + lane] += sh[base + lane + 2u];
    barrier(CLK_LOCAL_MEM_FENCE);
    if (lane == 0u && row < out_rows) {
        out[out_off + row] = sh[base] + sh[base + 1u];
    }
}

// 1. F32 Matvec (4 rows x 16 lanes = 64 threads)
__kernel void sw_matvec_f32(
    __global const uchar *w_raw,
    __global const float *x,
    __global float *out,
    uint out_rows,
    uint in_cols,
    uint w_byte_off,
    uint x_elem_off,
    uint out_elem_off
) {
    __local float sh[64];
    uint tid = get_local_id(0);
    uint row_in_wg = tid >> 4;
    uint lane = tid & 15u;
    uint row = (get_group_id(0) << 2) + row_in_wg;
    float acc = 0.0f;
    if (row < out_rows) {
        __global const float *wr = (__global const float *)(w_raw + w_byte_off) + (ulong)row * (ulong)in_cols;
        __global const float *xv = x + x_elem_off;
        for (uint c = lane; c < in_cols; c += 16u) {
            acc = fma(wr[c], xv[c], acc);
        }
    }
    sw_r4_reduce_store(acc, tid, row_in_wg, lane, row, out_rows, out_elem_off, sh, out);
}

// 2. Q8_0 4-row x 16-lane Matvec (34 B / 32 elems, Gemma 3 / FunctionGemma layers)
__kernel void sw_matvec_q8_0_r4(
    __global const uchar *w_raw,
    __global const float *x,
    __global float *out,
    uint out_rows,
    uint in_cols,
    uint w_byte_off,
    uint x_elem_off,
    uint out_elem_off
) {
    __local float sh[64];
    uint tid = get_local_id(0);
    uint row_in_wg = tid >> 4;
    uint lane = tid & 15u;
    uint row = (get_group_id(0) << 2) + row_in_wg;
    uint n_blocks = in_cols >> 5;
    float acc = 0.0f;
    if (row < out_rows) {
        __global const uchar *row_ptr = w_raw + w_byte_off + (ulong)row * (ulong)n_blocks * 34ul;
        __global const float *xv = x + x_elem_off;
        for (uint b = lane; b < n_blocks; b += 16u) {
            __global const uchar *bp = row_ptr + (ulong)b * 34ul;
            float d = sw_f16_to_f32(sw_load_u16(bp));
            __global const signed char *qs = (__global const signed char *)(bp + 2);
            __global const float *xb = xv + (b << 5);
            float bsum = 0.0f;
            #pragma unroll 8
            for (uint j = 0u; j < 32u; j += 4u) {
                float4 xf = vload4(0, xb + j);
                float4 wf = (float4)((float)qs[j], (float)qs[j + 1u], (float)qs[j + 2u], (float)qs[j + 3u]);
                bsum += dot(wf, xf);
            }
            acc = fma(d, bsum, acc);
        }
    }
    sw_r4_reduce_store(acc, tid, row_in_wg, lane, row, out_rows, out_elem_off, sh, out);
}

// 3. Q4_0 4-row x 16-lane Matvec (18 B / 32 elems, Gemma 3 tied LM head & Q4_0 layers)
__kernel void sw_matvec_q4_0_r4(
    __global const uchar *w_raw,
    __global const float *x,
    __global float *out,
    uint out_rows,
    uint in_cols,
    uint w_byte_off,
    uint x_elem_off,
    uint out_elem_off
) {
    __local float sh[64];
    uint tid = get_local_id(0);
    uint row_in_wg = tid >> 4;
    uint lane = tid & 15u;
    uint row = (get_group_id(0) << 2) + row_in_wg;
    uint n_blocks = in_cols >> 5;
    float acc = 0.0f;
    if (row < out_rows) {
        __global const uchar *row_ptr = w_raw + w_byte_off + (ulong)row * (ulong)n_blocks * 18ul;
        __global const float *xv = x + x_elem_off;
        for (uint b = lane; b < n_blocks; b += 16u) {
            __global const uchar *bp = row_ptr + (ulong)b * 18ul;
            float d = sw_f16_to_f32(sw_load_u16(bp));
            __global const uchar *qs = bp + 2;
            __global const float *xb = xv + (b << 5);
            float bsum = 0.0f;
            #pragma unroll 4
            for (uint j = 0u; j < 16u; j += 4u) {
                uchar q0 = qs[j], q1 = qs[j + 1u], q2 = qs[j + 2u], q3 = qs[j + 3u];
                float4 w_lo = (float4)((float)((int)(q0 & 0xFu) - 8), (float)((int)(q1 & 0xFu) - 8),
                                       (float)((int)(q2 & 0xFu) - 8), (float)((int)(q3 & 0xFu) - 8));
                float4 w_hi = (float4)((float)((int)(q0 >> 4) - 8), (float)((int)(q1 >> 4) - 8),
                                       (float)((int)(q2 >> 4) - 8), (float)((int)(q3 >> 4) - 8));
                bsum += dot(w_lo, vload4(0, xb + j)) + dot(w_hi, vload4(0, xb + 16u + j));
            }
            acc = fma(d, bsum, acc);
        }
    }
    sw_r4_reduce_store(acc, tid, row_in_wg, lane, row, out_rows, out_elem_off, sh, out);
}

// 4. Adreno image2d_t Texture-Cached Q8_0 4-row Matvec (CL_RGBA/CL_UNSIGNED_INT32 = 16 B/texel)
// Power-of-2 image width enables 1-cycle bitmask/shift texel addressing & register-only unpacking
// (zero private-memory array spills on Qualcomm Adreno GPRs).
inline uint4 sw_img_read_texel_pow2(
    read_only image2d_t img,
    uint width_mask,
    uint width_shift,
    ulong texel
) {
    int2 coord = (int2)((int)((uint)texel & width_mask), (int)(texel >> width_shift));
    return read_imageui(img, SW_IMG_SAMPLER, coord);
}

inline float sw_dot_i8x4_u32(uint packed, float4 xf) {
    float4 wf = (float4)(
        (float)(signed char)(packed & 0xFFu),
        (float)(signed char)((packed >> 8) & 0xFFu),
        (float)(signed char)((packed >> 16) & 0xFFu),
        (float)(signed char)((packed >> 24) & 0xFFu)
    );
    return dot(wf, xf);
}

__kernel void sw_matvec_q8_0_r4_img(
    read_only image2d_t w_img,
    __global const float *x,
    __global float *out,
    uint out_rows,
    uint in_cols,
    uint w_byte_off,
    uint x_elem_off,
    uint out_elem_off,
    uint img_width_texels
) {
    __local float sh[64];
    uint tid = get_local_id(0);
    uint row_in_wg = tid >> 4;
    uint lane = tid & 15u;
    uint row = (get_group_id(0) << 2) + row_in_wg;
    uint n_blocks = in_cols >> 5;
    uint width_mask = img_width_texels - 1u;
    uint width_shift = 31u - clz(img_width_texels);
    float acc = 0.0f;
    if (row < out_rows) {
        ulong row_base = (ulong)w_byte_off + (ulong)row * (ulong)n_blocks * 34ul;
        __global const float *xv = x + x_elem_off;
        for (uint b = lane; b < n_blocks; b += 16u) {
            ulong bp = row_base + (ulong)b * 34ul;
            // Read 34 bytes across at most 3 texels via Adreno L1 texture cache (TP)
            ulong t0 = bp >> 4;
            uint sub = (uint)(bp & 15ul); // always even (w_byte_off % 32 == 0, stride = 34)
            uint4 v0 = sw_img_read_texel_pow2(w_img, width_mask, width_shift, t0);
            uint4 v1 = sw_img_read_texel_pow2(w_img, width_mask, width_shift, t0 + 1ul);
            uint4 v2 = sw_img_read_texel_pow2(w_img, width_mask, width_shift, t0 + 2ul);
            uint woff = sub >> 2;
            uint u0, u1, u2, u3, u4, u5, u6, u7, u8;
            if (woff == 0u) {
                u0 = v0.x; u1 = v0.y; u2 = v0.z; u3 = v0.w;
                u4 = v1.x; u5 = v1.y; u6 = v1.z; u7 = v1.w; u8 = v2.x;
            } else if (woff == 1u) {
                u0 = v0.y; u1 = v0.z; u2 = v0.w; u3 = v1.x;
                u4 = v1.y; u5 = v1.z; u6 = v1.w; u7 = v2.x; u8 = v2.y;
            } else if (woff == 2u) {
                u0 = v0.z; u1 = v0.w; u2 = v1.x; u3 = v1.y;
                u4 = v1.z; u5 = v1.w; u6 = v2.x; u7 = v2.y; u8 = v2.z;
            } else {
                u0 = v0.w; u1 = v1.x; u2 = v1.y; u3 = v1.z;
                u4 = v1.w; u5 = v2.x; u6 = v2.y; u7 = v2.z; u8 = v2.w;
            }
            ushort h;
            uint q0, q1, q2, q3, q4, q5, q6, q7;
            if ((sub & 2u) == 0u) {
                h = (ushort)(u0 & 0xFFFFu);
                q0 = (u0 >> 16) | (u1 << 16);
                q1 = (u1 >> 16) | (u2 << 16);
                q2 = (u2 >> 16) | (u3 << 16);
                q3 = (u3 >> 16) | (u4 << 16);
                q4 = (u4 >> 16) | (u5 << 16);
                q5 = (u5 >> 16) | (u6 << 16);
                q6 = (u6 >> 16) | (u7 << 16);
                q7 = (u7 >> 16) | (u8 << 16);
            } else {
                h = (ushort)(u0 >> 16);
                q0 = u1; q1 = u2; q2 = u3; q3 = u4;
                q4 = u5; q5 = u6; q6 = u7; q7 = u8;
            }
            float d = sw_f16_to_f32(h);
            __global const float *xb = xv + (b << 5);
            float bsum = sw_dot_i8x4_u32(q0, vload4(0, xb))
                       + sw_dot_i8x4_u32(q1, vload4(1, xb))
                       + sw_dot_i8x4_u32(q2, vload4(2, xb))
                       + sw_dot_i8x4_u32(q3, vload4(3, xb))
                       + sw_dot_i8x4_u32(q4, vload4(4, xb))
                       + sw_dot_i8x4_u32(q5, vload4(5, xb))
                       + sw_dot_i8x4_u32(q6, vload4(6, xb))
                       + sw_dot_i8x4_u32(q7, vload4(7, xb));
            acc = fma(d, bsum, acc);
        }
    }
    sw_r4_reduce_store(acc, tid, row_in_wg, lane, row, out_rows, out_elem_off, sh, out);
}

// 5. Adreno image2d_t Texture-Cached Q4_0 4-row Matvec (register-only funnel-shift unpack)
inline float sw_dot_q4x4_u32(uint packed, float4 xlo, float4 xhi) {
    uint q0 = packed & 0xFFu;
    uint q1 = (packed >> 8) & 0xFFu;
    uint q2 = (packed >> 16) & 0xFFu;
    uint q3 = (packed >> 24) & 0xFFu;
    float4 w_lo = (float4)(
        (float)((int)(q0 & 0xFu) - 8), (float)((int)(q1 & 0xFu) - 8),
        (float)((int)(q2 & 0xFu) - 8), (float)((int)(q3 & 0xFu) - 8)
    );
    float4 w_hi = (float4)(
        (float)((int)(q0 >> 4) - 8), (float)((int)(q1 >> 4) - 8),
        (float)((int)(q2 >> 4) - 8), (float)((int)(q3 >> 4) - 8)
    );
    return dot(w_lo, xlo) + dot(w_hi, xhi);
}

__kernel void sw_matvec_q4_0_r4_img(
    read_only image2d_t w_img,
    __global const float *x,
    __global float *out,
    uint out_rows,
    uint in_cols,
    uint w_byte_off,
    uint x_elem_off,
    uint out_elem_off,
    uint img_width_texels
) {
    __local float sh[64];
    uint tid = get_local_id(0);
    uint row_in_wg = tid >> 4;
    uint lane = tid & 15u;
    uint row = (get_group_id(0) << 2) + row_in_wg;
    uint n_blocks = in_cols >> 5;
    uint width_mask = img_width_texels - 1u;
    uint width_shift = 31u - clz(img_width_texels);
    float acc = 0.0f;
    if (row < out_rows) {
        ulong row_base = (ulong)w_byte_off + (ulong)row * (ulong)n_blocks * 18ul;
        __global const float *xv = x + x_elem_off;
        for (uint b = lane; b < n_blocks; b += 16u) {
            ulong bp = row_base + (ulong)b * 18ul;
            ulong t0 = bp >> 4;
            uint sub = (uint)(bp & 15ul); // always even (stride = 18; 14 + 18 = 32 -> fits in 2 texels!)
            uint4 v0 = sw_img_read_texel_pow2(w_img, width_mask, width_shift, t0);
            uint4 v1 = sw_img_read_texel_pow2(w_img, width_mask, width_shift, t0 + 1ul);
            uint woff = sub >> 2;
            uint u0, u1, u2, u3, u4;
            if (woff == 0u) {
                u0 = v0.x; u1 = v0.y; u2 = v0.z; u3 = v0.w; u4 = v1.x;
            } else if (woff == 1u) {
                u0 = v0.y; u1 = v0.z; u2 = v0.w; u3 = v1.x; u4 = v1.y;
            } else if (woff == 2u) {
                u0 = v0.z; u1 = v0.w; u2 = v1.x; u3 = v1.y; u4 = v1.z;
            } else {
                u0 = v0.w; u1 = v1.x; u2 = v1.y; u3 = v1.z; u4 = v1.w;
            }
            ushort h;
            uint q0, q1, q2, q3;
            if ((sub & 2u) == 0u) {
                h = (ushort)(u0 & 0xFFFFu);
                q0 = (u0 >> 16) | (u1 << 16);
                q1 = (u1 >> 16) | (u2 << 16);
                q2 = (u2 >> 16) | (u3 << 16);
                q3 = (u3 >> 16) | (u4 << 16);
            } else {
                h = (ushort)(u0 >> 16);
                q0 = u1; q1 = u2; q2 = u3; q3 = u4;
            }
            float d = sw_f16_to_f32(h);
            __global const float *xb = xv + (b << 5);
            float bsum = sw_dot_q4x4_u32(q0, vload4(0, xb), vload4(4, xb))
                       + sw_dot_q4x4_u32(q1, vload4(1, xb), vload4(5, xb))
                       + sw_dot_q4x4_u32(q2, vload4(2, xb), vload4(6, xb))
                       + sw_dot_q4x4_u32(q3, vload4(3, xb), vload4(7, xb));
            acc = fma(d, bsum, acc);
        }
    }
    sw_r4_reduce_store(acc, tid, row_in_wg, lane, row, out_rows, out_elem_off, sh, out);
}

// 6. GSQ-RCO IQ4_XS 4-row x 16-lane Matvec (136 B / 256 elems, LFM3-1.7B GSQ-1GB-IQ4_XS_RCO)
__kernel void sw_matvec_iq4_xs_r4(
    __global const uchar *w_raw,
    __global const float *x,
    __global float *out,
    uint out_rows,
    uint in_cols,
    uint w_byte_off,
    uint x_elem_off,
    uint out_elem_off
) {
    __local float sh[64];
    uint tid = get_local_id(0);
    uint row_in_wg = tid >> 4;
    uint lane = tid & 15u;
    uint row = (get_group_id(0) << 2) + row_in_wg;
    uint n_sb = in_cols >> 8;
    float acc = 0.0f;
    if (row < out_rows) {
        __global const uchar *row_ptr = w_raw + w_byte_off + (ulong)row * (ulong)n_sb * 136ul;
        __global const float *xv = x + x_elem_off;
        for (uint b = lane; b < n_sb; b += 16u) {
            __global const uchar *bp = row_ptr + (ulong)b * 136ul;
            float d = sw_f16_to_f32(sw_load_u16(bp));
            ushort scales_h = sw_load_u16(bp + 2);
            __global const uchar *scales_l = bp + 4;
            __global const uchar *qs = bp + 8;
            __global const float *xb = xv + (b << 8);
            for (uint ib = 0u; ib < 8u; ++ib) {
                uint ls = ((uint)(scales_l[ib >> 1] >> (4u * (ib & 1u))) & 0xFu)
                        | (((uint)(scales_h >> (2u * ib)) & 3u) << 4);
                float dl = d * (float)((int)ls - 32);
                __global const uchar *qsub = qs + (ib << 4);
                __global const float *xsub = xb + (ib << 5);
                float s = 0.0f;
                for (uint j = 0u; j < 16u; ++j) {
                    uchar q = qsub[j];
                    s = fma((float)KVALUES_IQ4NL[q & 0xFu], xsub[j], s);
                    s = fma((float)KVALUES_IQ4NL[q >> 4], xsub[16u + j], s);
                }
                acc = fma(dl, s, acc);
            }
        }
    }
    sw_r4_reduce_store(acc, tid, row_in_wg, lane, row, out_rows, out_elem_off, sh, out);
}

// 7. Q4_K 4-row x 16-lane Matvec (144 B / 256 elems, Qwen2.5-Coder-1.5B Q4_K_M)
__kernel void sw_matvec_q4_k_r4(
    __global const uchar *w_raw,
    __global const float *x,
    __global float *out,
    uint out_rows,
    uint in_cols,
    uint w_byte_off,
    uint x_elem_off,
    uint out_elem_off
) {
    __local float sh[64];
    uint tid = get_local_id(0);
    uint row_in_wg = tid >> 4;
    uint lane = tid & 15u;
    uint row = (get_group_id(0) << 2) + row_in_wg;
    uint n_sb = in_cols >> 8;
    float acc = 0.0f;
    if (row < out_rows) {
        __global const uchar *row_ptr = w_raw + w_byte_off + (ulong)row * (ulong)n_sb * 144ul;
        __global const float *xv = x + x_elem_off;
        for (uint b = lane; b < n_sb; b += 16u) {
            __global const uchar *bp = row_ptr + (ulong)b * 144ul;
            float d = sw_f16_to_f32(sw_load_u16(bp));
            float dmin = sw_f16_to_f32(sw_load_u16(bp + 2));
            __global const uchar *sc = bp + 4;
            __global const uchar *qs = bp + 16;
            __global const float *xb = xv + (b << 8);
            for (uint ib = 0u; ib < 4u; ++ib) {
                uint j0 = ib << 1;
                uint j1 = j0 + 1u;
                uchar sc0, m0, sc1, m1;
                if (j0 < 4u) {
                    sc0 = sc[j0] & 63u; m0 = sc[j0 + 4u] & 63u;
                    sc1 = sc[j1] & 63u; m1 = sc[j1 + 4u] & 63u;
                } else {
                    sc0 = (sc[j0 + 4u] & 0xFu) | ((sc[j0 - 4u] >> 6) << 4);
                    m0  = (sc[j0 + 4u] >> 4)   | ((sc[j0] >> 6) << 4);
                    sc1 = (sc[j1 + 4u] & 0xFu) | ((sc[j1 - 4u] >> 6) << 4);
                    m1  = (sc[j1 + 4u] >> 4)   | ((sc[j1] >> 6) << 4);
                }
                float d1 = d * (float)sc0, min1 = dmin * (float)m0;
                float d2 = d * (float)sc1, min2 = dmin * (float)m1;
                __global const uchar *qsub = qs + (ib << 5);
                __global const float *xsub = xb + (ib << 6);
                float s0 = 0.0f, sx0 = 0.0f, s1 = 0.0f, sx1 = 0.0f;
                for (uint l = 0u; l < 32u; ++l) {
                    uchar q = qsub[l];
                    float xl = xsub[l];
                    float xh = xsub[32u + l];
                    s0 = fma((float)(q & 0xFu), xl, s0);
                    sx0 += xl;
                    s1 = fma((float)(q >> 4), xh, s1);
                    sx1 += xh;
                }
                acc += d1 * s0 - min1 * sx0 + d2 * s1 - min2 * sx1;
            }
        }
    }
    sw_r4_reduce_store(acc, tid, row_in_wg, lane, row, out_rows, out_elem_off, sh, out);
}

// 8. Q6_K 4-row x 16-lane Matvec (210 B / 256 elems, LFM3 Q6_K_SLQ)
__kernel void sw_matvec_q6_k_r4(
    __global const uchar *w_raw,
    __global const float *x,
    __global float *out,
    uint out_rows,
    uint in_cols,
    uint w_byte_off,
    uint x_elem_off,
    uint out_elem_off
) {
    __local float sh[64];
    uint tid = get_local_id(0);
    uint row_in_wg = tid >> 4;
    uint lane = tid & 15u;
    uint row = (get_group_id(0) << 2) + row_in_wg;
    uint n_sb = in_cols >> 8;
    float acc = 0.0f;
    if (row < out_rows) {
        __global const uchar *row_ptr = w_raw + w_byte_off + (ulong)row * (ulong)n_sb * 210ul;
        __global const float *xv = x + x_elem_off;
        for (uint b = lane; b < n_sb; b += 16u) {
            __global const uchar *bp = row_ptr + (ulong)b * 210ul;
            __global const uchar *ql = bp;
            __global const uchar *qh = bp + 128;
            __global const signed char *sc = (__global const signed char *)(bp + 192);
            float d = sw_f16_to_f32(sw_load_u16(bp + 208));
            __global const float *xb = xv + (b << 8);
            for (uint half_idx = 0u; half_idx < 2u; ++half_idx) {
                __global const uchar *qlh = ql + (half_idx << 6);
                __global const uchar *qhh = qh + (half_idx << 5);
                __global const signed char *sch = sc + (half_idx << 3);
                __global const float *xh = xb + (half_idx << 7);
                for (uint l = 0u; l < 32u; ++l) {
                    uint is = l >> 4;
                    int q1 = (int)((qlh[l] & 0xFu) | (((qhh[l] >> 0) & 3u) << 4)) - 32;
                    int q2 = (int)((qlh[l + 32u] & 0xFu) | (((qhh[l] >> 2) & 3u) << 4)) - 32;
                    int q3 = (int)((qlh[l] >> 4) | (((qhh[l] >> 4) & 3u) << 4)) - 32;
                    int q4 = (int)((qlh[l + 32u] >> 4) | (((qhh[l] >> 6) & 3u) << 4)) - 32;
                    acc = fma(d * (float)sch[is + 0u], (float)q1 * xh[l], acc);
                    acc = fma(d * (float)sch[is + 2u], (float)q2 * xh[l + 32u], acc);
                    acc = fma(d * (float)sch[is + 4u], (float)q3 * xh[l + 64u], acc);
                    acc = fma(d * (float)sch[is + 6u], (float)q4 * xh[l + 96u], acc);
                }
            }
        }
    }
    sw_r4_reduce_store(acc, tid, row_in_wg, lane, row, out_rows, out_elem_off, sh, out);
}

// 9. GSQ-RCO Q2_K 4-row x 16-lane Matvec (84 B / 256 elems, Inkling-2-Mini / MedGemma Q2_K_XL)
__kernel void sw_matvec_q2_k_r4(
    __global const uchar *w_raw,
    __global const float *x,
    __global float *out,
    uint out_rows,
    uint in_cols,
    uint w_byte_off,
    uint x_elem_off,
    uint out_elem_off
) {
    __local float sh[64];
    uint tid = get_local_id(0);
    uint row_in_wg = tid >> 4;
    uint lane = tid & 15u;
    uint row = (get_group_id(0) << 2) + row_in_wg;
    uint n_sb = in_cols >> 8;
    float acc = 0.0f;
    if (row < out_rows) {
        __global const uchar *row_ptr = w_raw + w_byte_off + (ulong)row * (ulong)n_sb * 84ul;
        __global const float *xv = x + x_elem_off;
        for (uint b = lane; b < n_sb; b += 16u) {
            __global const uchar *bp = row_ptr + (ulong)b * 84ul;
            __global const uchar *scales = bp;
            __global const uchar *qs = bp + 16;
            float d = sw_f16_to_f32(sw_load_u16(bp + 80));
            float dmin = sw_f16_to_f32(sw_load_u16(bp + 82));
            __global const float *xb = xv + (b << 8);
            uint is = 0u;
            for (uint n = 0u; n < 2u; ++n) {
                __global const uchar *q = qs + (n << 5);
                __global const float *xn = xb + (n << 7);
                uint shift = 0u;
                for (uint j = 0u; j < 4u; ++j) {
                    uchar sc0 = scales[is++];
                    float dl0 = d * (float)(sc0 & 0xFu);
                    float ml0 = dmin * (float)(sc0 >> 4);
                    float s0 = 0.0f, sx0 = 0.0f;
                    for (uint l = 0u; l < 16u; ++l) {
                        float xi = xn[(j << 5) + l];
                        s0 = fma((float)((q[l] >> shift) & 3u), xi, s0);
                        sx0 += xi;
                    }
                    acc += dl0 * s0 - ml0 * sx0;
                    uchar sc1 = scales[is++];
                    float dl1 = d * (float)(sc1 & 0xFu);
                    float ml1 = dmin * (float)(sc1 >> 4);
                    float s1 = 0.0f, sx1 = 0.0f;
                    for (uint l = 0u; l < 16u; ++l) {
                        float xi = xn[(j << 5) + 16u + l];
                        s1 = fma((float)((q[16u + l] >> shift) & 3u), xi, s1);
                        sx1 += xi;
                    }
                    acc += dl1 * s1 - ml1 * sx1;
                    shift += 2u;
                }
            }
        }
    }
    sw_r4_reduce_store(acc, tid, row_in_wg, lane, row, out_rows, out_elem_off, sh, out);
}

// 9b. OCP MXFP4 4-row x 16-lane Matvec (17 B / 32 elems, E2M1 + E8M0, AWQ+RCO small models)
__kernel void sw_matvec_mxfp4_r4(
    __global const uchar *w_raw,
    __global const float *x,
    __global float *out,
    uint out_rows,
    uint in_cols,
    uint w_byte_off,
    uint x_elem_off,
    uint out_elem_off
) {
    __local float sh[64];
    uint tid = get_local_id(0);
    uint row_in_wg = tid >> 4;
    uint lane = tid & 15u;
    uint row = (get_group_id(0) << 2) + row_in_wg;
    uint n_blocks = in_cols >> 5;
    float acc = 0.0f;
    if (row < out_rows) {
        __global const uchar *row_ptr = w_raw + w_byte_off + (ulong)row * (ulong)n_blocks * 17ul;
        __global const float *xv = x + x_elem_off;
        for (uint b = lane; b < n_blocks; b += 16u) {
            __global const uchar *bp = row_ptr + (ulong)b * 17ul;
            float d_half = sw_e8m0_to_f32_half(bp[0]);
            __global const uchar *qs = bp + 1;
            __global const float *xb = xv + (b << 5);
            float bsum = 0.0f;
            #pragma unroll 4
            for (uint j = 0u; j < 16u; j += 4u) {
                uchar q0 = qs[j], q1 = qs[j + 1u], q2 = qs[j + 2u], q3 = qs[j + 3u];
                float4 w_lo = (float4)(
                    (float)KVALUES_MXFP4_X2[q0 & 0xFu], (float)KVALUES_MXFP4_X2[q1 & 0xFu],
                    (float)KVALUES_MXFP4_X2[q2 & 0xFu], (float)KVALUES_MXFP4_X2[q3 & 0xFu]
                );
                float4 w_hi = (float4)(
                    (float)KVALUES_MXFP4_X2[q0 >> 4], (float)KVALUES_MXFP4_X2[q1 >> 4],
                    (float)KVALUES_MXFP4_X2[q2 >> 4], (float)KVALUES_MXFP4_X2[q3 >> 4]
                );
                bsum += dot(w_lo, vload4(0, xb + j)) + dot(w_hi, vload4(0, xb + 16u + j));
            }
            acc = fma(d_half, bsum, acc);
        }
    }
    sw_r4_reduce_store(acc, tid, row_in_wg, lane, row, out_rows, out_elem_off, sh, out);
}

// 9c. Split-Plane SoA MXFP4 4-row Matvec: 1 SINGLE aligned uint4 load = 32 FP4 weights!
inline float sw_dot_mxfp4_u32(uint packed, float4 xlo, float4 xhi) {
    uint q0 = packed & 0xFFu;
    uint q1 = (packed >> 8) & 0xFFu;
    uint q2 = (packed >> 16) & 0xFFu;
    uint q3 = (packed >> 24) & 0xFFu;
    float4 w_lo = (float4)(
        (float)KVALUES_MXFP4_X2[q0 & 0xFu], (float)KVALUES_MXFP4_X2[q1 & 0xFu],
        (float)KVALUES_MXFP4_X2[q2 & 0xFu], (float)KVALUES_MXFP4_X2[q3 & 0xFu]
    );
    float4 w_hi = (float4)(
        (float)KVALUES_MXFP4_X2[q0 >> 4], (float)KVALUES_MXFP4_X2[q1 >> 4],
        (float)KVALUES_MXFP4_X2[q2 >> 4], (float)KVALUES_MXFP4_X2[q3 >> 4]
    );
    return dot(w_lo, xlo) + dot(w_hi, xhi);
}

__kernel void sw_matvec_mxfp4_soa(
    __global const uint4 *w_quants_16b,
    __global const uchar *w_scales_e8m0,
    __global const float *x,
    __global float *out,
    uint out_rows,
    uint in_cols,
    uint x_elem_off,
    uint out_elem_off
) {
    __local float sh[64];
    uint tid = get_local_id(0);
    uint row_in_wg = tid >> 4;
    uint lane = tid & 15u;
    uint row = (get_group_id(0) << 2) + row_in_wg;
    uint n_blocks = in_cols >> 5;
    float acc = 0.0f;
    if (row < out_rows) {
        ulong row_blk0 = (ulong)row * (ulong)n_blocks;
        __global const float *xv = x + x_elem_off;
        for (uint b = lane; b < n_blocks; b += 16u) {
            ulong idx = row_blk0 + (ulong)b;
            float d_half = sw_e8m0_to_f32_half(w_scales_e8m0[idx]);
            uint4 qv = w_quants_16b[idx];
            __global const float *xb = xv + (b << 5);
            float bsum = sw_dot_mxfp4_u32(qv.x, vload4(0, xb), vload4(4, xb))
                       + sw_dot_mxfp4_u32(qv.y, vload4(1, xb), vload4(5, xb))
                       + sw_dot_mxfp4_u32(qv.z, vload4(2, xb), vload4(6, xb))
                       + sw_dot_mxfp4_u32(qv.w, vload4(3, xb), vload4(7, xb));
            acc = fma(d_half, bsum, acc);
        }
    }
    sw_r4_reduce_store(acc, tid, row_in_wg, lane, row, out_rows, out_elem_off, sh, out);
}

// 10. RMSNorm F32 (single 64-thread workgroup per vector)
__kernel void sw_rmsnorm_f32(
    __global const float *x,
    __global const float *w,
    __global float *out,
    uint dim,
    uint w_elem_off,
    float eps
) {
    __local float sh[64];
    uint tid = get_local_id(0);
    float s = 0.0f;
    for (uint i = tid; i < dim; i += 64u) {
        float v = x[i];
        s = fma(v, v, s);
    }
    sh[tid] = s;
    barrier(CLK_LOCAL_MEM_FENCE);
    for (uint stride = 32u; stride > 0u; stride >>= 1) {
        if (tid < stride) sh[tid] += sh[tid + stride];
        barrier(CLK_LOCAL_MEM_FENCE);
    }
    float inv = rsqrt(sh[0] / (float)dim + eps);
    __global const float *wv = w + w_elem_off;
    for (uint i = tid; i < dim; i += 64u) {
        out[i] = x[i] * inv * wv[i];
    }
}

// 11. GEGLU, SiLU*up, Add, LogitSoftcap
__kernel void sw_geglu_mul_f32(
    __global const float *gate,
    __global const float *up,
    __global float *out,
    uint n
) {
    uint i = get_global_id(0);
    if (i < n) {
        float g = gate[i];
        float inner = 0.7978845608f * (g + 0.044715f * g * g * g);
        float gelu = 0.5f * g * (1.0f + tanh(inner));
        out[i] = gelu * up[i];
    }
}

__kernel void sw_silu_mul_f32(
    __global const float *gate,
    __global const float *up,
    __global float *out,
    uint n
) {
    uint i = get_global_id(0);
    if (i < n) {
        float g = gate[i];
        out[i] = (g / (1.0f + exp(-g))) * up[i];
    }
}

__kernel void sw_add_f32(
    __global const float *a,
    __global const float *b,
    __global float *out,
    uint n
) {
    uint i = get_global_id(0);
    if (i < n) {
        out[i] = a[i] + b[i];
    }
}

__kernel void sw_logit_softcap_f32(
    __global float *logits,
    uint n,
    float cap
) {
    uint i = get_global_id(0);
    if (i < n) {
        logits[i] = cap * tanh(logits[i] / cap);
    }
}

// 12. Fused Q/K RMSNorm + Dual-Theta NeoX RoPE + Compressed GSQ / TurboQuant KV Write
// kv_mode: 0=F16 (head_dim words), 1=GsqQ4_0 (12 words/32), 2=RotatedQ4_0 (10 words/32),
//          3=TurboQuantK4V2 (8 words/32), 4=RotatedQ2_0 (6 words/32), 5=TurboQuantK3V2 (8 words/32)
__kernel void sw_gemma3_qk_norm_rope_kv_write_compressed(
    __global float *qk,
    __global const float *norm_w,
    __global const float *v_in,
    __global uint *kv_ring,
    uint head_dim,
    uint n_heads_kv_slot_packed, // low 16 = n_heads (or n_kv), high 16 = write_kv_flag (0=Q only, 1=K+V write)
    uint pos,
    uint kv_cap_and_mode,        // low 24 = kv_cap, bits 24..27 = kv_mode (0..5)
    uint norm_w_off,
    float rope_theta,
    float eps
) {
    __local float sh_sum[64];
    __local float sh_k[32];
    __local float sh_v[32];
    uint head = get_group_id(0);
    uint tid = get_local_id(0);
    uint n_heads = n_heads_kv_slot_packed & 0xFFFFu;
    uint write_kv = (n_heads_kv_slot_packed >> 16) & 1u;
    uint kv_cap = kv_cap_and_mode & 0x00FFFFFFu;
    uint kv_mode = (kv_cap_and_mode >> 24) & 0xFu;
    if (head >= n_heads) return;

    __global float *hptr = qk + head * head_dim;
    __global const float *nw = norm_w + norm_w_off;
    float s = 0.0f;
    for (uint i = tid; i < head_dim; i += 64u) {
        float v = hptr[i];
        s = fma(v, v, s);
    }
    sh_sum[tid] = s;
    barrier(CLK_LOCAL_MEM_FENCE);
    for (uint st = 32u; st > 0u; st >>= 1) {
        if (tid < st) sh_sum[tid] += sh_sum[tid + st];
        barrier(CLK_LOCAL_MEM_FENCE);
    }
    float inv = rsqrt(sh_sum[0] / (float)head_dim + eps);
    uint half_d = head_dim >> 1;
    for (uint j = tid; j < half_d; j += 64u) {
        float x0 = hptr[j] * inv * nw[j];
        float x1 = hptr[j + half_d] * inv * nw[j + half_d];
        float freq = 1.0f / pow(rope_theta, (float)(j << 1) / (float)head_dim);
        float ang = (float)pos * freq;
        float c = cos(ang), sn = sin(ang);
        hptr[j] = x0 * c - x1 * sn;
        hptr[j + half_d] = x0 * sn + x1 * c;
    }
    barrier(CLK_GLOBAL_MEM_FENCE);
    if (write_kv == 0u) return;

    uint slot = pos % kv_cap;
    uint n_blocks = head_dim >> 5;
    __global const float *vptr = v_in + head * head_dim;
    if (kv_mode == 0u) {
        // Interleaved F16: K in low half, V in high half -> head_dim words per head
        __global uint *dst = kv_ring + ((slot * n_heads + head) * head_dim);
        for (uint j = tid; j < half_d; j += 64u) {
            ushort k0 = sw_f32_to_f16(hptr[j << 1]);
            ushort k1 = sw_f32_to_f16(hptr[(j << 1) + 1u]);
            dst[j] = (uint)k0 | ((uint)k1 << 16);
            ushort v0 = sw_f32_to_f16(vptr[j << 1]);
            ushort v1 = sw_f32_to_f16(vptr[(j << 1) + 1u]);
            dst[half_d + j] = (uint)v0 | ((uint)v1 << 16);
        }
        return;
    }

    uint words_per_blk = (kv_mode == 1u) ? 12u : ((kv_mode == 2u) ? 10u : ((kv_mode == 4u) ? 6u : 8u));
    __global uint *dst_head = kv_ring + ((slot * n_heads + head) * n_blocks * words_per_blk);
    for (uint blk = 0u; blk < n_blocks; ++blk) {
        uint elem_base = blk << 5;
        if (tid < 32u) {
            sh_k[tid] = hptr[elem_base + tid];
            sh_v[tid] = vptr[elem_base + tid];
        }
        barrier(CLK_LOCAL_MEM_FENCE);
        if (kv_mode >= 2u) {
            sw_fwht_32(sh_k, tid);
            sw_fwht_32(sh_v, tid);
        }
        if (tid == 0u) {
            __global uint *db = dst_head + blk * words_per_blk;
            if (kv_mode == 1u) {
                // Mode 1: GsqQ4_0 (top-1 FP16 salient + 4-bit residual, 6 u32 K + 6 u32 V = 12 u32)
                for (uint kv_i = 0u; kv_i < 2u; ++kv_i) {
                    __local float *src = (kv_i == 0u) ? sh_k : sh_v;
                    uint sal_idx = 0u;
                    float sal_abs = -1.0f;
                    for (uint i = 0u; i < 32u; ++i) {
                        float a = fabs(src[i]);
                        if (a > sal_abs) { sal_abs = a; sal_idx = i; }
                    }
                    float sal_val = src[sal_idx];
                    float max_res = 0.0f;
                    for (uint i = 0u; i < 32u; ++i) {
                        if (i != sal_idx) max_res = fmax(max_res, fabs(src[i]));
                    }
                    float sc = (max_res > 0.0f) ? (max_res / 7.0f) : 0.0f;
                    float inv_sc = (sc > 0.0f) ? (1.0f / sc) : 0.0f;
                    uint off = kv_i * 6u;
                    db[off] = (uint)sw_f32_to_f16(sc) | (sal_idx << 16);
                    db[off + 1u] = (uint)sw_f32_to_f16(sal_val);
                    for (uint w = 0u; w < 4u; ++w) {
                        uint pk = 0u;
                        for (uint n = 0u; n < 8u; ++n) {
                            uint idx = (w << 3) + n;
                            float val = (idx == sal_idx) ? 0.0f : src[idx];
                            int q = clamp((int)rint(val * inv_sc) + 8, 0, 15);
                            pk |= ((uint)q << (n << 2));
                        }
                        db[off + 2u + w] = pk;
                    }
                }
            } else if (kv_mode == 2u) {
                // Mode 2: RotatedQ4_0 (5 u32 K + 5 u32 V = 10 u32)
                for (uint kv_i = 0u; kv_i < 2u; ++kv_i) {
                    __local float *src = (kv_i == 0u) ? sh_k : sh_v;
                    float amax = 0.0f;
                    for (uint i = 0u; i < 32u; ++i) amax = fmax(amax, fabs(src[i]));
                    float sc = (amax > 0.0f) ? (amax / 7.0f) : 0.0f;
                    float inv_sc = (sc > 0.0f) ? (1.0f / sc) : 0.0f;
                    uint off = kv_i * 5u;
                    db[off] = (uint)sw_f32_to_f16(sc);
                    for (uint w = 0u; w < 4u; ++w) {
                        uint pk = 0u;
                        for (uint n = 0u; n < 8u; ++n) {
                            int q = clamp((int)rint(src[(w << 3) + n] * inv_sc) + 8, 0, 15);
                            pk |= ((uint)q << (n << 2));
                        }
                        db[off + 1u + w] = pk;
                    }
                }
            } else if (kv_mode == 3u) {
                // Mode 3: TurboQuantK4V2 (5 u32 Q4 K + 3 u32 2-bit Lloyd-Max V = 8 u32)
                float amax = 0.0f;
                for (uint i = 0u; i < 32u; ++i) amax = fmax(amax, fabs(sh_k[i]));
                float sc_k = (amax > 0.0f) ? (amax / 7.0f) : 0.0f;
                float inv_k = (sc_k > 0.0f) ? (1.0f / sc_k) : 0.0f;
                db[0] = (uint)sw_f32_to_f16(sc_k);
                for (uint w = 0u; w < 4u; ++w) {
                    uint pk = 0u;
                    for (uint n = 0u; n < 8u; ++n) {
                        int q = clamp((int)rint(sh_k[(w << 3) + n] * inv_k) + 8, 0, 15);
                        pk |= ((uint)q << (n << 2));
                    }
                    db[1u + w] = pk;
                }
                float sum_sq = 0.0f;
                for (uint i = 0u; i < 32u; ++i) sum_sq = fma(sh_v[i], sh_v[i], sum_sq);
                float sig_v = sqrt(sum_sq * 0.03125f);
                float inv_v = (sig_v > 1e-8f) ? (1.0f / sig_v) : 0.0f;
                db[5] = (uint)sw_f32_to_f16(sig_v);
                uint vp0 = 0u, vp1 = 0u;
                for (uint i = 0u; i < 32u; ++i) {
                    float z = sh_v[i] * inv_v;
                    uint code = (z < -0.9815988f) ? 0u : ((z < 0.0f) ? 1u : ((z < 0.9815988f) ? 2u : 3u));
                    if (i < 16u) vp0 |= (code << (i << 1));
                    else vp1 |= (code << ((i - 16u) << 1));
                }
                db[6] = vp0;
                db[7] = vp1;
            } else if (kv_mode == 4u) {
                // Mode 4: RotatedQ2_0 (3 u32 2-bit Lloyd-Max K + 3 u32 2-bit Lloyd-Max V = 6 u32)
                for (uint kv_i = 0u; kv_i < 2u; ++kv_i) {
                    __local float *src = (kv_i == 0u) ? sh_k : sh_v;
                    float sum_sq = 0.0f;
                    for (uint i = 0u; i < 32u; ++i) sum_sq = fma(src[i], src[i], sum_sq);
                    float sig = sqrt(sum_sq * 0.03125f);
                    float inv_s = (sig > 1e-8f) ? (1.0f / sig) : 0.0f;
                    uint off = kv_i * 3u;
                    db[off] = (uint)sw_f32_to_f16(sig);
                    uint p0 = 0u, p1 = 0u;
                    for (uint i = 0u; i < 32u; ++i) {
                        float z = src[i] * inv_s;
                        uint code = (z < -0.9815988f) ? 0u : ((z < 0.0f) ? 1u : ((z < 0.9815988f) ? 2u : 3u));
                        if (i < 16u) p0 |= (code << (i << 1));
                        else p1 |= (code << ((i - 16u) << 1));
                    }
                    db[off + 1u] = p0;
                    db[off + 2u] = p1;
                }
            } else {
                // Mode 5: TurboQuantK3V2 (3-bit Gaussian Lloyd-Max K + 1-bit QJL residual sign + 2-bit V = 8 u32)
                // Layout: db[0]=(sig_k_f16 | qjl_scale_f16<<16), db[1..3]=96-bit 3b K codes,
                //         db[4]=32-bit QJL residual signs, db[5]=sig_v_f16, db[6..7]=64-bit 2b V codes
                float sum_sq_k = 0.0f;
                for (uint i = 0u; i < 32u; ++i) sum_sq_k = fma(sh_k[i], sh_k[i], sum_sq_k);
                float sig_k = sqrt(sum_sq_k * 0.03125f);
                float inv_k = (sig_k > 1e-8f) ? (1.0f / sig_k) : 0.0f;
                uint k_w0 = 0u, k_w1 = 0u, k_w2 = 0u, qjl_bits = 0u;
                float res_norm_sq = 0.0f;
                for (uint i = 0u; i < 32u; ++i) {
                    float z = sh_k[i] * inv_k;
                    uint c = (z < -1.7479274f) ? 0u : ((z < -1.0499573f) ? 1u :
                             ((z < -0.5005497f) ? 2u : ((z < 0.0f) ? 3u :
                             ((z < 0.5005497f) ? 4u : ((z < 1.0499573f) ? 5u :
                             ((z < 1.7479274f) ? 6u : 7u))))));
                    float recon = sig_k * LLOYD_3B[c];
                    float rem = sh_k[i] - recon;
                    res_norm_sq = fma(rem, rem, res_norm_sq);
                    if (rem >= 0.0f) qjl_bits |= (1u << i);
                    uint bitpos = i * 3u;
                    uint wi = bitpos >> 5;
                    uint shf = bitpos & 31u;
                    if (wi == 0u) { k_w0 |= (c << shf); if (shf > 29u) k_w1 |= (c >> (32u - shf)); }
                    else if (wi == 1u) { k_w1 |= (c << shf); if (shf > 29u) k_w2 |= (c >> (32u - shf)); }
                    else { k_w2 |= (c << shf); }
                }
                // QJL unbiased scale = sqrt(pi/2) * ||r||_2 / d (with d=32)
                float qjl_scale = 1.253314137f * sqrt(res_norm_sq) * 0.03125f;
                db[0] = (uint)sw_f32_to_f16(sig_k) | ((uint)sw_f32_to_f16(qjl_scale) << 16);
                db[1] = k_w0;
                db[2] = k_w1;
                db[3] = k_w2;
                db[4] = qjl_bits;

                float sum_sq_v = 0.0f;
                for (uint i = 0u; i < 32u; ++i) sum_sq_v = fma(sh_v[i], sh_v[i], sum_sq_v);
                float sig_v = sqrt(sum_sq_v * 0.03125f);
                float inv_v = (sig_v > 1e-8f) ? (1.0f / sig_v) : 0.0f;
                db[5] = (uint)sw_f32_to_f16(sig_v);
                uint vp0 = 0u, vp1 = 0u;
                for (uint i = 0u; i < 32u; ++i) {
                    float z = sh_v[i] * inv_v;
                    uint code = (z < -0.9815988f) ? 0u : ((z < 0.0f) ? 1u : ((z < 0.9815988f) ? 2u : 3u));
                    if (i < 16u) vp0 |= (code << (i << 1));
                    else vp1 |= (code << ((i - 16u) << 1));
                }
                db[6] = vp0;
                db[7] = vp1;
            }
        }
        barrier(CLK_LOCAL_MEM_FENCE);
    }
}

// 13. Online-Softmax FlashAttention-2 Decode across ALL 6 KV Modes (0..=5)
// Dispatched with groups_x = n_q_heads, local_size = 64.
__kernel void sw_gemma3_flash_attn_decode_compressed(
    __global const float *q_in,
    __global const uint *kv_ring,
    __global float *out,
    uint head_dim,
    uint n_kv_and_gsize,   // low 16 = n_kv, high 16 = group_size
    uint start_pos,
    uint end_pos,
    uint kv_cap_and_mode,  // low 24 = kv_cap, bits 24..27 = kv_mode (0..5)
    float attn_scale
) {
    __local float sh_q[256];
    __local float sh_acc[256];
    __local float sh_red[64];
    __local float sh_blk[32];

    uint q_head = get_group_id(0);
    uint tid = get_local_id(0);
    uint n_kv = n_kv_and_gsize & 0xFFFFu;
    uint gsize = (n_kv_and_gsize >> 16) & 0xFFFFu;
    uint kv_head = q_head / gsize;
    uint kv_cap = kv_cap_and_mode & 0x00FFFFFFu;
    uint kv_mode = (kv_cap_and_mode >> 24) & 0xFu;
    uint n_blocks = head_dim >> 5;

    __global const float *qptr = q_in + q_head * head_dim;
    for (uint i = tid; i < head_dim; i += 64u) {
        sh_q[i] = qptr[i];
        sh_acc[i] = 0.0f;
    }
    barrier(CLK_LOCAL_MEM_FENCE);

    // For FWHT-rotated modes (2..=5), rotate Q once into Hadamard domain (orthogonal invariance!)
    if (kv_mode >= 2u) {
        for (uint blk = 0u; blk < n_blocks; ++blk) {
            if (tid < 32u) sh_blk[tid] = sh_q[(blk << 5) + tid];
            barrier(CLK_LOCAL_MEM_FENCE);
            sw_fwht_32(sh_blk, tid);
            if (tid < 32u) sh_q[(blk << 5) + tid] = sh_blk[tid];
            barrier(CLK_LOCAL_MEM_FENCE);
        }
    }

    float m_max = -1.0e30f;
    float l_sum = 0.0f;
    uint words_per_blk = (kv_mode == 1u) ? 12u : ((kv_mode == 2u) ? 10u : ((kv_mode == 4u) ? 6u : 8u));
    uint half_d = head_dim >> 1;

    for (uint t = start_pos; t < end_pos; ++t) {
        uint slot = t % kv_cap;
        float dot_part = 0.0f;
        if (kv_mode == 0u) {
            __global const uint *k_base = kv_ring + ((slot * n_kv + kv_head) * head_dim);
            for (uint j = tid; j < half_d; j += 64u) {
                uint pk = k_base[j];
                float k0 = sw_f16_to_f32((ushort)(pk & 0xFFFFu));
                float k1 = sw_f16_to_f32((ushort)(pk >> 16));
                dot_part = fma(sh_q[j << 1], k0, dot_part);
                dot_part = fma(sh_q[(j << 1) + 1u], k1, dot_part);
            }
        } else {
            __global const uint *h_base = kv_ring + ((slot * n_kv + kv_head) * n_blocks * words_per_blk);
            for (uint i = tid; i < head_dim; i += 64u) {
                uint blk = i >> 5;
                uint j = i & 31u;
                __global const uint *db = h_base + blk * words_per_blk;
                float kv;
                if (kv_mode == 1u) {
                    uint w0 = db[0];
                    uint sal_idx = w0 >> 16;
                    if (j == sal_idx) {
                        kv = sw_f16_to_f32((ushort)(db[1] & 0xFFFFu));
                    } else {
                        float sc = sw_f16_to_f32((ushort)(w0 & 0xFFFFu));
                        uint pk = db[2u + (j >> 3)];
                        int qv = (int)((pk >> ((j & 7u) << 2)) & 0xFu) - 8;
                        kv = sc * (float)qv;
                    }
                } else if (kv_mode == 2u || kv_mode == 3u) {
                    float sc = sw_f16_to_f32((ushort)(db[0] & 0xFFFFu));
                    uint pk = db[1u + (j >> 3)];
                    int qv = (int)((pk >> ((j & 7u) << 2)) & 0xFu) - 8;
                    kv = sc * (float)qv;
                } else if (kv_mode == 4u) {
                    float sig = sw_f16_to_f32((ushort)(db[0] & 0xFFFFu));
                    uint pk = (j < 16u) ? db[1] : db[2];
                    uint code = (pk >> ((j & 15u) << 1)) & 3u;
                    kv = sig * LLOYD_2B[code];
                } else {
                    // Mode 5: TurboQuantK3V2 (3-bit Lloyd-Max + 1-bit QJL unbiased residual)
                    uint w0 = db[0];
                    float sig_k = sw_f16_to_f32((ushort)(w0 & 0xFFFFu));
                    float qjl_sc = sw_f16_to_f32((ushort)(w0 >> 16));
                    uint bitpos = j * 3u;
                    uint wi = bitpos >> 5;
                    uint shf = bitpos & 31u;
                    uint c;
                    if (wi == 0u) {
                        c = (db[1] >> shf) & 7u;
                        if (shf > 29u) c |= ((db[2] << (32u - shf)) & 7u);
                    } else if (wi == 1u) {
                        c = (db[2] >> shf) & 7u;
                        if (shf > 29u) c |= ((db[3] << (32u - shf)) & 7u);
                    } else {
                        c = (db[3] >> shf) & 7u;
                    }
                    float qjl_sign = (((db[4] >> j) & 1u) != 0u) ? 1.0f : -1.0f;
                    kv = fma(sig_k, LLOYD_3B[c], qjl_sc * qjl_sign);
                }
                dot_part = fma(sh_q[i], kv, dot_part);
            }
        }
        sh_red[tid] = dot_part;
        barrier(CLK_LOCAL_MEM_FENCE);
        for (uint st = 32u; st > 0u; st >>= 1) {
            if (tid < st) sh_red[tid] += sh_red[tid + st];
            barrier(CLK_LOCAL_MEM_FENCE);
        }
        float score = sh_red[0] * attn_scale;
        float m_new = fmax(m_max, score);
        float alpha = exp(m_max - m_new);
        float beta = exp(score - m_new);
        l_sum = fma(l_sum, alpha, beta);
        m_max = m_new;

        if (kv_mode == 0u) {
            __global const uint *v_base = kv_ring + ((slot * n_kv + kv_head) * head_dim) + half_d;
            for (uint j = tid; j < half_d; j += 64u) {
                uint pk = v_base[j];
                float v0 = sw_f16_to_f32((ushort)(pk & 0xFFFFu));
                float v1 = sw_f16_to_f32((ushort)(pk >> 16));
                sh_acc[j << 1] = fma(sh_acc[j << 1], alpha, beta * v0);
                sh_acc[(j << 1) + 1u] = fma(sh_acc[(j << 1) + 1u], alpha, beta * v1);
            }
        } else {
            __global const uint *h_base = kv_ring + ((slot * n_kv + kv_head) * n_blocks * words_per_blk);
            for (uint i = tid; i < head_dim; i += 64u) {
                uint blk = i >> 5;
                uint j = i & 31u;
                __global const uint *db = h_base + blk * words_per_blk;
                float vv;
                if (kv_mode == 1u) {
                    uint w0 = db[6];
                    uint sal_idx = w0 >> 16;
                    if (j == sal_idx) {
                        vv = sw_f16_to_f32((ushort)(db[7] & 0xFFFFu));
                    } else {
                        float sc = sw_f16_to_f32((ushort)(w0 & 0xFFFFu));
                        uint pk = db[8u + (j >> 3)];
                        int qv = (int)((pk >> ((j & 7u) << 2)) & 0xFu) - 8;
                        vv = sc * (float)qv;
                    }
                } else if (kv_mode == 2u) {
                    float sc = sw_f16_to_f32((ushort)(db[5] & 0xFFFFu));
                    uint pk = db[6u + (j >> 3)];
                    int qv = (int)((pk >> ((j & 7u) << 2)) & 0xFu) - 8;
                    vv = sc * (float)qv;
                } else if (kv_mode == 3u || kv_mode == 5u) {
                    float sig = sw_f16_to_f32((ushort)(db[5] & 0xFFFFu));
                    uint pk = (j < 16u) ? db[6] : db[7];
                    uint code = (pk >> ((j & 15u) << 1)) & 3u;
                    vv = sig * LLOYD_2B[code];
                } else {
                    float sig = sw_f16_to_f32((ushort)(db[3] & 0xFFFFu));
                    uint pk = (j < 16u) ? db[4] : db[5];
                    uint code = (pk >> ((j & 15u) << 1)) & 3u;
                    vv = sig * LLOYD_2B[code];
                }
                sh_acc[i] = fma(sh_acc[i], alpha, beta * vv);
            }
        }
        barrier(CLK_LOCAL_MEM_FENCE);
    }

    float inv_l = (l_sum > 0.0f) ? (1.0f / l_sum) : 0.0f;
    // Un-rotate accumulated V back from Hadamard domain via self-inverse H_32!
    if (kv_mode >= 2u) {
        for (uint blk = 0u; blk < n_blocks; ++blk) {
            if (tid < 32u) sh_blk[tid] = sh_acc[(blk << 5) + tid] * inv_l;
            barrier(CLK_LOCAL_MEM_FENCE);
            sw_fwht_32(sh_blk, tid);
            if (tid < 32u) out[q_head * head_dim + (blk << 5) + tid] = sh_blk[tid];
            barrier(CLK_LOCAL_MEM_FENCE);
        }
    } else {
        for (uint i = tid; i < head_dim; i += 64u) {
            out[q_head * head_dim + i] = sh_acc[i] * inv_l;
        }
    }
}

// 14. Two-stage Parallel GPU Argmax (4-byte u32 readback)
__kernel void sw_argmax_f32_part1(
    __global const float *logits,
    __global float *part_vals,
    __global uint *part_ids,
    uint vocab_size
) {
    __local float sh_v[64];
    __local uint sh_i[64];
    uint wg = get_group_id(0);
    uint tid = get_local_id(0);
    uint base = wg * 1024u;
    float best_v = -1.0e30f;
    uint best_i = 0u;
    for (uint off = tid; off < 1024u; off += 64u) {
        uint idx = base + off;
        if (idx < vocab_size) {
            float v = logits[idx];
            if (v > best_v) { best_v = v; best_i = idx; }
        }
    }
    sh_v[tid] = best_v;
    sh_i[tid] = best_i;
    barrier(CLK_LOCAL_MEM_FENCE);
    for (uint st = 32u; st > 0u; st >>= 1) {
        if (tid < st) {
            if (sh_v[tid + st] > sh_v[tid] || (sh_v[tid + st] == sh_v[tid] && sh_i[tid + st] < sh_i[tid])) {
                sh_v[tid] = sh_v[tid + st];
                sh_i[tid] = sh_i[tid + st];
            }
        }
        barrier(CLK_LOCAL_MEM_FENCE);
    }
    if (tid == 0u) {
        part_vals[wg] = sh_v[0];
        part_ids[wg] = sh_i[0];
    }
}

__kernel void sw_argmax_f32_part2(
    __global const float *part_vals,
    __global const uint *part_ids,
    __global uint *out_id,
    uint n_parts
) {
    __local float sh_v[64];
    __local uint sh_i[64];
    uint tid = get_local_id(0);
    float best_v = -1.0e30f;
    uint best_i = 0u;
    for (uint i = tid; i < n_parts; i += 64u) {
        float v = part_vals[i];
        uint id = part_ids[i];
        if (v > best_v || (v == best_v && id < best_i)) {
            best_v = v;
            best_i = id;
        }
    }
    sh_v[tid] = best_v;
    sh_i[tid] = best_i;
    barrier(CLK_LOCAL_MEM_FENCE);
    for (uint st = 32u; st > 0u; st >>= 1) {
        if (tid < st) {
            if (sh_v[tid + st] > sh_v[tid] || (sh_v[tid + st] == sh_v[tid] && sh_i[tid + st] < sh_i[tid])) {
                sh_v[tid] = sh_v[tid + st];
                sh_i[tid] = sh_i[tid + st];
            }
        }
        barrier(CLK_LOCAL_MEM_FENCE);
    }
    if (tid == 0u) {
        out_id[0] = sh_i[0];
    }
}
"#;

// ============================================================================
// Pure-Rust OpenCL C-ABI FFI (`dlopen`, zero build-time OpenCL SDK required)
// ============================================================================

#[cfg(all(unix, not(target_os = "ios")))]
mod cl_ffi {
    use std::ffi::{c_char, c_void};

    pub type ClInt = i32;
    pub type ClUint = u32;
    pub type ClBool = u32;
    pub type ClBitfield = u64;
    pub type ClPlatformId = *mut c_void;
    pub type ClDeviceId = *mut c_void;
    pub type ClContext = *mut c_void;
    pub type ClCommandQueue = *mut c_void;
    pub type ClMem = *mut c_void;
    pub type ClProgram = *mut c_void;
    pub type ClKernel = *mut c_void;
    pub type ClEvent = *mut c_void;

    pub const CL_SUCCESS: ClInt = 0;
    pub const CL_TRUE: ClBool = 1;
    pub const CL_FALSE: ClBool = 0;
    pub const CL_DEVICE_TYPE_GPU: ClBitfield = 1 << 2;

    // cl_device_info
    pub const CL_DEVICE_MAX_COMPUTE_UNITS: ClUint = 0x1002;
    pub const CL_DEVICE_MAX_WORK_GROUP_SIZE: ClUint = 0x1004;
    pub const CL_DEVICE_MAX_MEM_ALLOC_SIZE: ClUint = 0x1010;
    pub const CL_DEVICE_IMAGE_SUPPORT: ClUint = 0x1016;
    pub const CL_DEVICE_IMAGE2D_MAX_WIDTH: ClUint = 0x1011;
    pub const CL_DEVICE_GLOBAL_MEM_SIZE: ClUint = 0x101F;
    pub const CL_DEVICE_LOCAL_MEM_SIZE: ClUint = 0x1023;
    pub const CL_DEVICE_NAME: ClUint = 0x102B;
    pub const CL_DEVICE_VENDOR: ClUint = 0x102C;
    pub const CL_DEVICE_VERSION: ClUint = 0x102F;
    pub const CL_DEVICE_EXTENSIONS: ClUint = 0x1030;
    pub const CL_DEVICE_HOST_UNIFIED_MEMORY: ClUint = 0x1035;

    // cl_mem_flags
    pub const CL_MEM_READ_WRITE: ClBitfield = 1 << 0;
    pub const CL_MEM_READ_ONLY: ClBitfield = 1 << 2;
    pub const CL_MEM_COPY_HOST_PTR: ClBitfield = 1 << 5;

    // cl_image_format / cl_image_desc for Adreno cl_khr_image2d_from_buffer
    pub const CL_RGBA: ClUint = 0x10B5;
    pub const CL_UNSIGNED_INT32: ClUint = 0x10DC;
    pub const CL_MEM_OBJECT_IMAGE2D: ClUint = 0x10F1;

    // cl_program_build_info
    pub const CL_PROGRAM_BUILD_LOG: ClUint = 0x1183;

    #[repr(C)]
    pub struct ClImageFormat {
        pub image_channel_order: ClUint,
        pub image_channel_data_type: ClUint,
    }

    #[repr(C)]
    pub struct ClImageDesc {
        pub image_type: ClUint,
        pub image_width: usize,
        pub image_height: usize,
        pub image_depth: usize,
        pub image_array_size: usize,
        pub image_row_pitch: usize,
        pub image_slice_pitch: usize,
        pub num_mip_levels: ClUint,
        pub num_samples: ClUint,
        pub buffer: ClMem,
    }

    pub type PfnGetPlatformIds =
        unsafe extern "C" fn(ClUint, *mut ClPlatformId, *mut ClUint) -> ClInt;
    pub type PfnGetDeviceIds = unsafe extern "C" fn(
        ClPlatformId,
        ClBitfield,
        ClUint,
        *mut ClDeviceId,
        *mut ClUint,
    ) -> ClInt;
    pub type PfnGetDeviceInfo =
        unsafe extern "C" fn(ClDeviceId, ClUint, usize, *mut c_void, *mut usize) -> ClInt;
    pub type PfnCreateContext = unsafe extern "C" fn(
        *const isize,
        ClUint,
        *const ClDeviceId,
        *const c_void,
        *mut c_void,
        *mut ClInt,
    ) -> ClContext;
    pub type PfnReleaseContext = unsafe extern "C" fn(ClContext) -> ClInt;
    pub type PfnCreateCommandQueue =
        unsafe extern "C" fn(ClContext, ClDeviceId, ClBitfield, *mut ClInt) -> ClCommandQueue;
    pub type PfnReleaseCommandQueue = unsafe extern "C" fn(ClCommandQueue) -> ClInt;
    pub type PfnCreateBuffer =
        unsafe extern "C" fn(ClContext, ClBitfield, usize, *mut c_void, *mut ClInt) -> ClMem;
    pub type PfnCreateImage = unsafe extern "C" fn(
        ClContext,
        ClBitfield,
        *const ClImageFormat,
        *const ClImageDesc,
        *mut c_void,
        *mut ClInt,
    ) -> ClMem;
    pub type PfnReleaseMemObject = unsafe extern "C" fn(ClMem) -> ClInt;
    pub type PfnCreateProgramWithSource = unsafe extern "C" fn(
        ClContext,
        ClUint,
        *const *const c_char,
        *const usize,
        *mut ClInt,
    ) -> ClProgram;
    pub type PfnBuildProgram = unsafe extern "C" fn(
        ClProgram,
        ClUint,
        *const ClDeviceId,
        *const c_char,
        *const c_void,
        *mut c_void,
    ) -> ClInt;
    pub type PfnGetProgramBuildInfo = unsafe extern "C" fn(
        ClProgram,
        ClDeviceId,
        ClUint,
        usize,
        *mut c_void,
        *mut usize,
    ) -> ClInt;
    pub type PfnReleaseProgram = unsafe extern "C" fn(ClProgram) -> ClInt;
    pub type PfnCreateKernel =
        unsafe extern "C" fn(ClProgram, *const c_char, *mut ClInt) -> ClKernel;
    pub type PfnReleaseKernel = unsafe extern "C" fn(ClKernel) -> ClInt;
    pub type PfnSetKernelArg =
        unsafe extern "C" fn(ClKernel, ClUint, usize, *const c_void) -> ClInt;
    pub type PfnEnqueueNdrangeKernel = unsafe extern "C" fn(
        ClCommandQueue,
        ClKernel,
        ClUint,
        *const usize,
        *const usize,
        *const usize,
        ClUint,
        *const ClEvent,
        *mut ClEvent,
    ) -> ClInt;
    pub type PfnEnqueueWriteBuffer = unsafe extern "C" fn(
        ClCommandQueue,
        ClMem,
        ClBool,
        usize,
        usize,
        *const c_void,
        ClUint,
        *const ClEvent,
        *mut ClEvent,
    ) -> ClInt;
    pub type PfnEnqueueReadBuffer = unsafe extern "C" fn(
        ClCommandQueue,
        ClMem,
        ClBool,
        usize,
        usize,
        *mut c_void,
        ClUint,
        *const ClEvent,
        *mut ClEvent,
    ) -> ClInt;
    pub type PfnFinish = unsafe extern "C" fn(ClCommandQueue) -> ClInt;

    pub const CANDIDATE_LIBS: &[&str] = &[
        #[cfg(target_os = "android")]
        "libOpenCL.so",
        #[cfg(target_os = "android")]
        "/vendor/lib64/libOpenCL.so",
        #[cfg(target_os = "android")]
        "libOpenCL-pixel.so",
        #[cfg(target_os = "android")]
        "/vendor/lib64/libOpenCL-pixel.so",
        #[cfg(target_os = "android")]
        "libGLES_mali.so",
        #[cfg(target_os = "android")]
        "/vendor/lib64/egl/libGLES_mali.so",
        #[cfg(target_os = "linux")]
        "libOpenCL.so.1",
        #[cfg(target_os = "linux")]
        "libOpenCL.so",
        #[cfg(target_os = "macos")]
        "/System/Library/Frameworks/OpenCL.framework/OpenCL",
    ];

    pub unsafe fn open_cl_library() -> Option<(*mut c_void, String)> {
        for &path in CANDIDATE_LIBS {
            if let Ok(cpath) = std::ffi::CString::new(path) {
                let h = libc::dlopen(cpath.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
                if !h.is_null() {
                    return Some((h, path.to_string()));
                }
            }
        }
        None
    }

    pub unsafe fn load_sym<T>(lib: *mut c_void, name: &std::ffi::CStr) -> Result<T, String> {
        let p = libc::dlsym(lib, name.as_ptr());
        if p.is_null() {
            return Err(format!("missing OpenCL symbol {:?}", name));
        }
        Ok(std::mem::transmute_copy(&p))
    }

    pub unsafe fn query_device_string(
        get_info: PfnGetDeviceInfo,
        dev: ClDeviceId,
        param: ClUint,
    ) -> String {
        let mut len = 0usize;
        if get_info(dev, param, 0, std::ptr::null_mut(), &mut len) != CL_SUCCESS || len == 0 {
            return String::new();
        }
        let mut buf = vec![0u8; len];
        if get_info(dev, param, len, buf.as_mut_ptr() as *mut c_void, &mut len) != CL_SUCCESS {
            return String::new();
        }
        while buf.last() == Some(&0) {
            buf.pop();
        }
        String::from_utf8_lossy(&buf).trim().to_string()
    }

    pub unsafe fn query_device_u64(
        get_info: PfnGetDeviceInfo,
        dev: ClDeviceId,
        param: ClUint,
    ) -> u64 {
        let mut val = 0u64;
        if get_info(
            dev,
            param,
            std::mem::size_of::<u64>(),
            (&mut val as *mut u64) as *mut c_void,
            std::ptr::null_mut(),
        ) == CL_SUCCESS
        {
            val
        } else {
            0
        }
    }

    pub unsafe fn query_device_u32(
        get_info: PfnGetDeviceInfo,
        dev: ClDeviceId,
        param: ClUint,
    ) -> u32 {
        let mut val = 0u32;
        if get_info(
            dev,
            param,
            std::mem::size_of::<u32>(),
            (&mut val as *mut u32) as *mut c_void,
            std::ptr::null_mut(),
        ) == CL_SUCCESS
        {
            val
        } else {
            0
        }
    }

    pub unsafe fn query_device_usize(
        get_info: PfnGetDeviceInfo,
        dev: ClDeviceId,
        param: ClUint,
    ) -> usize {
        let mut val = 0usize;
        if get_info(
            dev,
            param,
            std::mem::size_of::<usize>(),
            (&mut val as *mut usize) as *mut c_void,
            std::ptr::null_mut(),
        ) == CL_SUCCESS
        {
            val
        } else {
            0
        }
    }
}

/// Owned OpenCL device buffer (`cl_mem`). Must be dropped before its [`OpenClComputeBackend`].
pub struct OpenClBuffer {
    #[cfg(all(unix, not(target_os = "ios")))]
    mem: cl_ffi::ClMem,
    #[cfg(all(unix, not(target_os = "ios")))]
    release_mem: cl_ffi::PfnReleaseMemObject,
    size_bytes: usize,
}

#[cfg(all(unix, not(target_os = "ios")))]
unsafe impl Send for OpenClBuffer {}
#[cfg(all(unix, not(target_os = "ios")))]
unsafe impl Sync for OpenClBuffer {}

impl OpenClBuffer {
    /// Allocated buffer size in bytes.
    #[inline]
    pub fn size_bytes(&self) -> usize {
        self.size_bytes
    }

    /// Raw `cl_mem` handle (for low-level kernel binding).
    #[cfg(all(unix, not(target_os = "ios")))]
    #[inline]
    pub(crate) fn raw(&self) -> cl_ffi::ClMem {
        self.mem
    }
}

impl Drop for OpenClBuffer {
    fn drop(&mut self) {
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            if !self.mem.is_null() {
                let _ = (self.release_mem)(self.mem);
                self.mem = std::ptr::null_mut();
            }
        }
    }
}

/// Uploaded quantized weight slab on OpenCL GPU, with optional Adreno `image2d_t`
/// L1 texture-cache alias (`cl_khr_image2d_from_buffer`).
pub struct OpenClWeightRegion {
    buffer: OpenClBuffer,
    #[cfg(all(unix, not(target_os = "ios")))]
    image2d: Option<cl_ffi::ClMem>,
    #[cfg(all(unix, not(target_os = "ios")))]
    release_mem: cl_ffi::PfnReleaseMemObject,
    image2d_width_texels: u32,
}

#[cfg(all(unix, not(target_os = "ios")))]
unsafe impl Send for OpenClWeightRegion {}
#[cfg(all(unix, not(target_os = "ios")))]
unsafe impl Sync for OpenClWeightRegion {}

impl OpenClWeightRegion {
    /// Total weight slab size in bytes.
    #[inline]
    pub fn size_bytes(&self) -> usize {
        self.buffer.size_bytes()
    }

    /// Underlying device buffer.
    #[inline]
    pub fn buffer(&self) -> &OpenClBuffer {
        &self.buffer
    }

    /// Returns `true` when an Adreno zero-copy `image2d_t` texture alias is active.
    #[inline]
    pub fn has_image2d_alias(&self) -> bool {
        #[cfg(all(unix, not(target_os = "ios")))]
        {
            self.image2d.is_some()
        }
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            false
        }
    }

    /// Width of the `image2d_t` alias in 16-byte (`uint4`) texels (`0` if inactive).
    #[inline]
    pub fn image2d_width_texels(&self) -> u32 {
        self.image2d_width_texels
    }
}

impl Drop for OpenClWeightRegion {
    fn drop(&mut self) {
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            if let Some(img) = self.image2d.take() {
                if !img.is_null() {
                    let _ = (self.release_mem)(img);
                }
            }
        }
    }
}

/// Pure-Rust OpenCL compute runtime with pre-compiled GSQ-RCO & TurboQuant kernels.
pub struct OpenClComputeBackend {
    info: OpenClDeviceInfo,
    #[cfg(all(unix, not(target_os = "ios")))]
    lib_handle: *mut std::ffi::c_void,
    #[cfg(all(unix, not(target_os = "ios")))]
    context: cl_ffi::ClContext,
    #[cfg(all(unix, not(target_os = "ios")))]
    queue: cl_ffi::ClCommandQueue,
    #[cfg(all(unix, not(target_os = "ios")))]
    program: cl_ffi::ClProgram,
    #[cfg(all(unix, not(target_os = "ios")))]
    kernels: std::collections::HashMap<OpenClKernelKind, cl_ffi::ClKernel>,
    #[cfg(all(unix, not(target_os = "ios")))]
    fn_create_buffer: cl_ffi::PfnCreateBuffer,
    #[cfg(all(unix, not(target_os = "ios")))]
    fn_create_image: Option<cl_ffi::PfnCreateImage>,
    #[cfg(all(unix, not(target_os = "ios")))]
    fn_release_mem: cl_ffi::PfnReleaseMemObject,
    #[cfg(all(unix, not(target_os = "ios")))]
    fn_set_kernel_arg: cl_ffi::PfnSetKernelArg,
    #[cfg(all(unix, not(target_os = "ios")))]
    fn_enqueue_ndrange: cl_ffi::PfnEnqueueNdrangeKernel,
    #[cfg(all(unix, not(target_os = "ios")))]
    fn_enqueue_write: cl_ffi::PfnEnqueueWriteBuffer,
    #[cfg(all(unix, not(target_os = "ios")))]
    fn_enqueue_read: cl_ffi::PfnEnqueueReadBuffer,
    #[cfg(all(unix, not(target_os = "ios")))]
    fn_finish: cl_ffi::PfnFinish,
    #[cfg(all(unix, not(target_os = "ios")))]
    fn_release_kernel: cl_ffi::PfnReleaseKernel,
    #[cfg(all(unix, not(target_os = "ios")))]
    fn_release_program: cl_ffi::PfnReleaseProgram,
    #[cfg(all(unix, not(target_os = "ios")))]
    fn_release_queue: cl_ffi::PfnReleaseCommandQueue,
    #[cfg(all(unix, not(target_os = "ios")))]
    fn_release_context: cl_ffi::PfnReleaseContext,
}

#[cfg(all(unix, not(target_os = "ios")))]
unsafe impl Send for OpenClComputeBackend {}
#[cfg(all(unix, not(target_os = "ios")))]
unsafe impl Sync for OpenClComputeBackend {}

impl Drop for OpenClComputeBackend {
    fn drop(&mut self) {
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let _ = (self.fn_finish)(self.queue);
            for (_, k) in self.kernels.drain() {
                if !k.is_null() {
                    let _ = (self.fn_release_kernel)(k);
                }
            }
            if !self.program.is_null() {
                let _ = (self.fn_release_program)(self.program);
            }
            if !self.queue.is_null() {
                let _ = (self.fn_release_queue)(self.queue);
            }
            if !self.context.is_null() {
                let _ = (self.fn_release_context)(self.context);
            }
            if !self.lib_handle.is_null() {
                libc::dlclose(self.lib_handle);
            }
        }
    }
}

impl OpenClComputeBackend {
    /// Crash-safely probe all OpenCL GPU devices exposed on the host.
    pub fn probe() -> OpenClProbeStatus {
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            OpenClProbeStatus::Unavailable {
                reason: "OpenCL runtime not applicable on this target platform".to_string(),
            }
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let Some((lib, lib_path)) = cl_ffi::open_cl_library() else {
                return OpenClProbeStatus::Unavailable {
                    reason: "No OpenCL shared library found (libOpenCL.so / libOpenCL-pixel.so / libGLES_mali.so)".to_string(),
                };
            };
            let get_platforms: cl_ffi::PfnGetPlatformIds =
                match cl_ffi::load_sym(lib, c"clGetPlatformIDs") {
                    Ok(f) => f,
                    Err(e) => {
                        libc::dlclose(lib);
                        return OpenClProbeStatus::Unavailable { reason: e };
                    }
                };
            let get_devices: cl_ffi::PfnGetDeviceIds =
                match cl_ffi::load_sym(lib, c"clGetDeviceIDs") {
                    Ok(f) => f,
                    Err(e) => {
                        libc::dlclose(lib);
                        return OpenClProbeStatus::Unavailable { reason: e };
                    }
                };
            let get_info: cl_ffi::PfnGetDeviceInfo = match cl_ffi::load_sym(lib, c"clGetDeviceInfo")
            {
                Ok(f) => f,
                Err(e) => {
                    libc::dlclose(lib);
                    return OpenClProbeStatus::Unavailable { reason: e };
                }
            };

            let mut num_plat = 0u32;
            if get_platforms(0, std::ptr::null_mut(), &mut num_plat) != cl_ffi::CL_SUCCESS
                || num_plat == 0
            {
                libc::dlclose(lib);
                return OpenClProbeStatus::Unavailable {
                    reason: format!("OpenCL library {lib_path} reported 0 platforms"),
                };
            }
            let mut plats = vec![std::ptr::null_mut(); num_plat as usize];
            if get_platforms(num_plat, plats.as_mut_ptr(), std::ptr::null_mut())
                != cl_ffi::CL_SUCCESS
            {
                libc::dlclose(lib);
                return OpenClProbeStatus::Unavailable {
                    reason: "clGetPlatformIDs enumeration failed".to_string(),
                };
            }

            let mut devices = Vec::new();
            for (p_idx, &plat) in plats.iter().enumerate() {
                let mut num_dev = 0u32;
                if get_devices(
                    plat,
                    cl_ffi::CL_DEVICE_TYPE_GPU,
                    0,
                    std::ptr::null_mut(),
                    &mut num_dev,
                ) != cl_ffi::CL_SUCCESS
                    || num_dev == 0
                {
                    continue;
                }
                let mut devs = vec![std::ptr::null_mut(); num_dev as usize];
                if get_devices(
                    plat,
                    cl_ffi::CL_DEVICE_TYPE_GPU,
                    num_dev,
                    devs.as_mut_ptr(),
                    std::ptr::null_mut(),
                ) != cl_ffi::CL_SUCCESS
                {
                    continue;
                }
                for (d_idx, &dev) in devs.iter().enumerate() {
                    let name = cl_ffi::query_device_string(get_info, dev, cl_ffi::CL_DEVICE_NAME);
                    let vendor =
                        cl_ffi::query_device_string(get_info, dev, cl_ffi::CL_DEVICE_VENDOR);
                    let version =
                        cl_ffi::query_device_string(get_info, dev, cl_ffi::CL_DEVICE_VERSION);
                    let exts =
                        cl_ffi::query_device_string(get_info, dev, cl_ffi::CL_DEVICE_EXTENSIONS);
                    let vendor_family = OpenClVendorFamily::classify(&vendor, &name);
                    let global_mem_bytes =
                        cl_ffi::query_device_u64(get_info, dev, cl_ffi::CL_DEVICE_GLOBAL_MEM_SIZE);
                    let max_mem_alloc_bytes = cl_ffi::query_device_u64(
                        get_info,
                        dev,
                        cl_ffi::CL_DEVICE_MAX_MEM_ALLOC_SIZE,
                    );
                    let max_compute_units = cl_ffi::query_device_u32(
                        get_info,
                        dev,
                        cl_ffi::CL_DEVICE_MAX_COMPUTE_UNITS,
                    );
                    let max_work_group_size = cl_ffi::query_device_usize(
                        get_info,
                        dev,
                        cl_ffi::CL_DEVICE_MAX_WORK_GROUP_SIZE,
                    ) as u64;
                    let local_mem_bytes =
                        cl_ffi::query_device_u64(get_info, dev, cl_ffi::CL_DEVICE_LOCAL_MEM_SIZE);
                    let unified_memory = cl_ffi::query_device_u32(
                        get_info,
                        dev,
                        cl_ffi::CL_DEVICE_HOST_UNIFIED_MEMORY,
                    ) != 0;
                    let image_support =
                        cl_ffi::query_device_u32(get_info, dev, cl_ffi::CL_DEVICE_IMAGE_SUPPORT)
                            != 0;
                    let image2d_max_width = cl_ffi::query_device_usize(
                        get_info,
                        dev,
                        cl_ffi::CL_DEVICE_IMAGE2D_MAX_WIDTH,
                    ) as u64;

                    let has_fp16 = exts.contains("cl_khr_fp16");
                    let has_subgroups =
                        exts.contains("cl_khr_subgroups") || exts.contains("cl_intel_subgroups");
                    let has_qcom_dot_product8 = exts.contains("cl_qcom_dot_product8");
                    let has_arm_dot_product8 = exts.contains("cl_arm_integer_dot_product_int8");
                    let has_image2d_from_buffer = exts.contains("cl_khr_image2d_from_buffer");

                    devices.push(OpenClDeviceInfo {
                        ordinal: devices.len(),
                        platform_index: p_idx,
                        device_index: d_idx,
                        library_path: lib_path.clone(),
                        name,
                        vendor,
                        version,
                        vendor_family,
                        global_mem_bytes,
                        max_mem_alloc_bytes,
                        max_compute_units,
                        max_work_group_size,
                        local_mem_bytes,
                        unified_memory,
                        image_support,
                        image2d_max_width,
                        has_fp16,
                        has_subgroups,
                        has_qcom_dot_product8,
                        has_arm_dot_product8,
                        has_image2d_from_buffer,
                    });
                }
            }
            libc::dlclose(lib);
            if devices.is_empty() {
                OpenClProbeStatus::Unavailable {
                    reason: format!("OpenCL library {lib_path} exposed 0 GPU devices"),
                }
            } else {
                OpenClProbeStatus::Available { devices }
            }
        }
    }

    /// Open a specific OpenCL GPU ordinal, JIT-compile all Selfware GSQ-RCO & TurboQuant kernels.
    pub fn open(ordinal: usize) -> Result<Self> {
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            let _ = ordinal;
            bail!("OpenCL compute backend is unavailable on this platform");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let probe = Self::probe();
            let OpenClProbeStatus::Available { devices } = probe else {
                bail!("OpenCL GPU unavailable: {probe:?}");
            };
            let info = devices
                .get(ordinal)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("OpenCL device ordinal {ordinal} out of range"))?;

            let Some((lib, _)) = cl_ffi::open_cl_library() else {
                bail!("failed to dlopen OpenCL library {}", info.library_path);
            };
            macro_rules! sym {
                ($s:literal, $ty:ty) => {
                    match cl_ffi::load_sym::<$ty>(lib, $s) {
                        Ok(f) => f,
                        Err(e) => {
                            libc::dlclose(lib);
                            bail!("{e}");
                        }
                    }
                };
            }
            let get_platforms = sym!(c"clGetPlatformIDs", cl_ffi::PfnGetPlatformIds);
            let get_devices = sym!(c"clGetDeviceIDs", cl_ffi::PfnGetDeviceIds);
            let create_context = sym!(c"clCreateContext", cl_ffi::PfnCreateContext);
            let release_context = sym!(c"clReleaseContext", cl_ffi::PfnReleaseContext);
            let create_queue = sym!(c"clCreateCommandQueue", cl_ffi::PfnCreateCommandQueue);
            let release_queue = sym!(c"clReleaseCommandQueue", cl_ffi::PfnReleaseCommandQueue);
            let create_buffer = sym!(c"clCreateBuffer", cl_ffi::PfnCreateBuffer);
            let create_image =
                cl_ffi::load_sym::<cl_ffi::PfnCreateImage>(lib, c"clCreateImage").ok();
            let release_mem = sym!(c"clReleaseMemObject", cl_ffi::PfnReleaseMemObject);
            let create_program = sym!(
                c"clCreateProgramWithSource",
                cl_ffi::PfnCreateProgramWithSource
            );
            let build_program = sym!(c"clBuildProgram", cl_ffi::PfnBuildProgram);
            let get_build_info = sym!(c"clGetProgramBuildInfo", cl_ffi::PfnGetProgramBuildInfo);
            let release_program = sym!(c"clReleaseProgram", cl_ffi::PfnReleaseProgram);
            let create_kernel = sym!(c"clCreateKernel", cl_ffi::PfnCreateKernel);
            let release_kernel = sym!(c"clReleaseKernel", cl_ffi::PfnReleaseKernel);
            let set_kernel_arg = sym!(c"clSetKernelArg", cl_ffi::PfnSetKernelArg);
            let enqueue_ndrange = sym!(c"clEnqueueNDRangeKernel", cl_ffi::PfnEnqueueNdrangeKernel);
            let enqueue_write = sym!(c"clEnqueueWriteBuffer", cl_ffi::PfnEnqueueWriteBuffer);
            let enqueue_read = sym!(c"clEnqueueReadBuffer", cl_ffi::PfnEnqueueReadBuffer);
            let finish = sym!(c"clFinish", cl_ffi::PfnFinish);

            let mut num_plat = 0u32;
            let _ = get_platforms(0, std::ptr::null_mut(), &mut num_plat);
            let mut plats = vec![std::ptr::null_mut(); num_plat as usize];
            let _ = get_platforms(num_plat, plats.as_mut_ptr(), std::ptr::null_mut());
            let plat = *plats
                .get(info.platform_index)
                .ok_or_else(|| anyhow::anyhow!("OpenCL platform index out of range"))?;

            let mut num_dev = 0u32;
            let _ = get_devices(
                plat,
                cl_ffi::CL_DEVICE_TYPE_GPU,
                0,
                std::ptr::null_mut(),
                &mut num_dev,
            );
            let mut devs = vec![std::ptr::null_mut(); num_dev as usize];
            let _ = get_devices(
                plat,
                cl_ffi::CL_DEVICE_TYPE_GPU,
                num_dev,
                devs.as_mut_ptr(),
                std::ptr::null_mut(),
            );
            let dev = *devs
                .get(info.device_index)
                .ok_or_else(|| anyhow::anyhow!("OpenCL device index out of range"))?;

            let mut err = cl_ffi::CL_SUCCESS;
            let context = create_context(
                std::ptr::null(),
                1,
                &dev,
                std::ptr::null(),
                std::ptr::null_mut(),
                &mut err,
            );
            if err != cl_ffi::CL_SUCCESS || context.is_null() {
                libc::dlclose(lib);
                bail!("clCreateContext failed ({err})");
            }

            let queue = create_queue(context, dev, 0, &mut err);
            if err != cl_ffi::CL_SUCCESS || queue.is_null() {
                let _ = release_context(context);
                libc::dlclose(lib);
                bail!("clCreateCommandQueue failed ({err})");
            }

            let src_ptr = OPENCL_KERNELS_SOURCE.as_ptr() as *const std::ffi::c_char;
            let src_len = OPENCL_KERNELS_SOURCE.len();
            let program = create_program(context, 1, &src_ptr, &src_len, &mut err);
            if err != cl_ffi::CL_SUCCESS || program.is_null() {
                let _ = release_queue(queue);
                let _ = release_context(context);
                libc::dlclose(lib);
                bail!("clCreateProgramWithSource failed ({err})");
            }

            let mut opts = String::from("-cl-mad-enable");
            let is_cl2_or_3 = info.version.contains(" 2.") || info.version.contains(" 3.");
            if is_cl2_or_3 {
                opts.push_str(" -cl-std=CL2.0");
            }
            if info.has_fp16 {
                opts.push_str(" -DHAS_FP16");
            }
            if info.has_subgroups && is_cl2_or_3 {
                opts.push_str(" -DHAS_SUBGROUPS");
            }
            let c_opts = std::ffi::CString::new(opts)?;
            let mut build_res = build_program(
                program,
                1,
                &dev,
                c_opts.as_ptr(),
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            // Graceful fallback to pure OpenCL 1.2 options if vendor compiler rejects -cl-std / extensions.
            if build_res != cl_ffi::CL_SUCCESS {
                let fallback_opts = c"-cl-mad-enable";
                build_res = build_program(
                    program,
                    1,
                    &dev,
                    fallback_opts.as_ptr(),
                    std::ptr::null(),
                    std::ptr::null_mut(),
                );
            }
            if build_res != cl_ffi::CL_SUCCESS {
                let mut log_len = 0usize;
                let _ = get_build_info(
                    program,
                    dev,
                    cl_ffi::CL_PROGRAM_BUILD_LOG,
                    0,
                    std::ptr::null_mut(),
                    &mut log_len,
                );
                let mut log_buf = vec![0u8; log_len.min(16_384)];
                if !log_buf.is_empty() {
                    let _ = get_build_info(
                        program,
                        dev,
                        cl_ffi::CL_PROGRAM_BUILD_LOG,
                        log_buf.len(),
                        log_buf.as_mut_ptr() as *mut std::ffi::c_void,
                        std::ptr::null_mut(),
                    );
                }
                let log_str = String::from_utf8_lossy(&log_buf).to_string();
                let _ = release_program(program);
                let _ = release_queue(queue);
                let _ = release_context(context);
                libc::dlclose(lib);
                bail!("clBuildProgram failed ({build_res}): {log_str}");
            }

            let mut kernels = std::collections::HashMap::with_capacity(OpenClKernelKind::ALL.len());
            for &kind in &OpenClKernelKind::ALL {
                let cname = std::ffi::CString::new(kind.kernel_name())?;
                let k = create_kernel(program, cname.as_ptr(), &mut err);
                if err != cl_ffi::CL_SUCCESS || k.is_null() {
                    for (_, existing) in kernels.drain() {
                        let _ = release_kernel(existing);
                    }
                    let _ = release_program(program);
                    let _ = release_queue(queue);
                    let _ = release_context(context);
                    libc::dlclose(lib);
                    bail!("clCreateKernel({}) failed ({err})", kind.kernel_name());
                }
                kernels.insert(kind, k);
            }

            Ok(Self {
                info,
                lib_handle: lib,
                context,
                queue,
                program,
                kernels,
                fn_create_buffer: create_buffer,
                fn_create_image: create_image,
                fn_release_mem: release_mem,
                fn_set_kernel_arg: set_kernel_arg,
                fn_enqueue_ndrange: enqueue_ndrange,
                fn_enqueue_write: enqueue_write,
                fn_enqueue_read: enqueue_read,
                fn_finish: finish,
                fn_release_kernel: release_kernel,
                fn_release_program: release_program,
                fn_release_queue: release_queue,
                fn_release_context: release_context,
            })
        }
    }

    /// Measured OpenCL device info.
    #[inline]
    pub fn device_info(&self) -> &OpenClDeviceInfo {
        &self.info
    }

    /// Allocate a read/write OpenCL device buffer of `size_bytes`.
    pub fn create_buffer(&self, size_bytes: usize) -> Result<OpenClBuffer> {
        let alloc_bytes = size_bytes.max(16);
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            let _ = alloc_bytes;
            bail!("OpenCL unavailable");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let mut err = cl_ffi::CL_SUCCESS;
            let mem = (self.fn_create_buffer)(
                self.context,
                cl_ffi::CL_MEM_READ_WRITE,
                alloc_bytes,
                std::ptr::null_mut(),
                &mut err,
            );
            ensure!(
                err == cl_ffi::CL_SUCCESS && !mem.is_null(),
                "clCreateBuffer({alloc_bytes} B) failed ({err})"
            );
            Ok(OpenClBuffer {
                mem,
                release_mem: self.fn_release_mem,
                size_bytes: alloc_bytes,
            })
        }
    }

    /// Upload a raw quantized weight slab to the OpenCL GPU, optionally creating a
    /// zero-copy `image2d_t` texture alias on Qualcomm Adreno GPUs for L1 texture caching.
    pub fn upload_weights(&self, raw_bytes: &[u8]) -> Result<OpenClWeightRegion> {
        ensure!(
            !raw_bytes.is_empty(),
            "cannot upload empty OpenCL weight slab"
        );
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            bail!("OpenCL unavailable");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            // Choose a power-of-2 Adreno image2d_t width (16 B/texel) and pad `padded_len`
            // (with +64 B tail slack for 3-texel reads) to an exact row multiple so arbitrary
            // GGUF sizes (e.g. 205.86 MiB FunctionGemma) always activate Adreno L1 texture cache.
            let adreno_img_width: usize =
                if self.info.prefers_adreno_image2d_weights() && self.fn_create_image.is_some() {
                    let max_w = (self.info.image2d_max_width as usize).min(8192);
                    let mut w = if raw_bytes.len() > 512 * 1024 * 1024 && max_w >= 8192 {
                        8192usize
                    } else if max_w >= 4096 {
                        4096usize
                    } else {
                        max_w.next_power_of_two() >> 1
                    };
                    if w < 256 {
                        w = 0;
                    }
                    w
                } else {
                    0
                };
            let padded_len = if adreno_img_width >= 256 {
                let row_bytes = adreno_img_width * 16;
                let with_slack = raw_bytes.len() + 64;
                with_slack.div_ceil(row_bytes) * row_bytes
            } else {
                (raw_bytes.len() + 63) & !63
            };
            let mut err = cl_ffi::CL_SUCCESS;
            let mem = if padded_len == raw_bytes.len() {
                (self.fn_create_buffer)(
                    self.context,
                    cl_ffi::CL_MEM_READ_ONLY | cl_ffi::CL_MEM_COPY_HOST_PTR,
                    raw_bytes.len(),
                    raw_bytes.as_ptr() as *mut std::ffi::c_void,
                    &mut err,
                )
            } else {
                let buf = (self.fn_create_buffer)(
                    self.context,
                    cl_ffi::CL_MEM_READ_ONLY,
                    padded_len,
                    std::ptr::null_mut(),
                    &mut err,
                );
                if err == cl_ffi::CL_SUCCESS && !buf.is_null() {
                    let wr = (self.fn_enqueue_write)(
                        self.queue,
                        buf,
                        cl_ffi::CL_TRUE,
                        0,
                        raw_bytes.len(),
                        raw_bytes.as_ptr() as *const std::ffi::c_void,
                        0,
                        std::ptr::null(),
                        std::ptr::null_mut(),
                    );
                    if wr != cl_ffi::CL_SUCCESS {
                        let _ = (self.fn_release_mem)(buf);
                        bail!("clEnqueueWriteBuffer(weights) failed ({wr})");
                    }
                }
                buf
            };
            ensure!(
                err == cl_ffi::CL_SUCCESS && !mem.is_null(),
                "clCreateBuffer(weights, {} B) failed ({err})",
                raw_bytes.len()
            );
            let buffer = OpenClBuffer {
                mem,
                release_mem: self.fn_release_mem,
                size_bytes: padded_len,
            };

            // Optionally bind zero-copy 2D image over buffer on Adreno (`CL_RGBA / CL_UNSIGNED_INT32`).
            let mut image2d = None;
            let mut image2d_width_texels = 0u32;
            if adreno_img_width >= 256 {
                if let Some(create_img) = self.fn_create_image {
                    let total_texels = padded_len / 16;
                    let width = adreno_img_width;
                    let height = total_texels / width;
                    if height > 0 && height <= 16_384 && total_texels.is_multiple_of(width) {
                        let fmt = cl_ffi::ClImageFormat {
                            image_channel_order: cl_ffi::CL_RGBA,
                            image_channel_data_type: cl_ffi::CL_UNSIGNED_INT32,
                        };
                        let desc = cl_ffi::ClImageDesc {
                            image_type: cl_ffi::CL_MEM_OBJECT_IMAGE2D,
                            image_width: width,
                            image_height: height,
                            image_depth: 1,
                            image_array_size: 1,
                            image_row_pitch: width * 16,
                            image_slice_pitch: 0,
                            num_mip_levels: 0,
                            num_samples: 0,
                            buffer: buffer.raw(),
                        };
                        let mut img_err = cl_ffi::CL_SUCCESS;
                        let img = create_img(
                            self.context,
                            cl_ffi::CL_MEM_READ_ONLY,
                            &fmt,
                            &desc,
                            std::ptr::null_mut(),
                            &mut img_err,
                        );
                        if img_err == cl_ffi::CL_SUCCESS && !img.is_null() {
                            image2d = Some(img);
                            image2d_width_texels = width as u32;
                        }
                    }
                }
            }

            Ok(OpenClWeightRegion {
                buffer,
                image2d,
                release_mem: self.fn_release_mem,
                image2d_width_texels,
            })
        }
    }

    /// Write raw bytes into an OpenCL device buffer (`blocking == false` queues async on in-order queue).
    pub fn write_bytes(
        &self,
        dst: &OpenClBuffer,
        offset_bytes: usize,
        src: &[u8],
        blocking: bool,
    ) -> Result<()> {
        ensure!(
            offset_bytes.saturating_add(src.len()) <= dst.size_bytes(),
            "OpenCL write out of bounds"
        );
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            let _ = (dst, offset_bytes, src, blocking);
            bail!("OpenCL unavailable");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let res = (self.fn_enqueue_write)(
                self.queue,
                dst.raw(),
                if blocking {
                    cl_ffi::CL_TRUE
                } else {
                    cl_ffi::CL_FALSE
                },
                offset_bytes,
                src.len(),
                src.as_ptr() as *const std::ffi::c_void,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            ensure!(
                res == cl_ffi::CL_SUCCESS,
                "clEnqueueWriteBuffer failed ({res})"
            );
            Ok(())
        }
    }

    /// Upload `f32` slice to an OpenCL device buffer.
    pub fn write_f32(&self, dst: &OpenClBuffer, src: &[f32], blocking: bool) -> Result<()> {
        let bytes = unsafe {
            std::slice::from_raw_parts(src.as_ptr() as *const u8, std::mem::size_of_val(src))
        };
        self.write_bytes(dst, 0, bytes, blocking)
    }

    /// Synchronously read `f32` elements from an OpenCL device buffer.
    pub fn read_f32_sync(&self, src: &OpenClBuffer, out: &mut [f32]) -> Result<()> {
        let nbytes = std::mem::size_of_val(out);
        ensure!(nbytes <= src.size_bytes(), "OpenCL read_f32 out of bounds");
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            let _ = (src, out);
            bail!("OpenCL unavailable");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let res = (self.fn_enqueue_read)(
                self.queue,
                src.raw(),
                cl_ffi::CL_TRUE,
                0,
                nbytes,
                out.as_mut_ptr() as *mut std::ffi::c_void,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            ensure!(
                res == cl_ffi::CL_SUCCESS,
                "clEnqueueReadBuffer(f32) failed ({res})"
            );
            Ok(())
        }
    }

    /// Synchronously read a single `u32` (4-byte GPU argmax token ID) from an OpenCL buffer.
    pub fn read_u32_sync(&self, src: &OpenClBuffer) -> Result<u32> {
        ensure!(src.size_bytes() >= 4, "OpenCL read_u32 buffer too small");
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            let _ = src;
            bail!("OpenCL unavailable");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let mut val = 0u32;
            let res = (self.fn_enqueue_read)(
                self.queue,
                src.raw(),
                cl_ffi::CL_TRUE,
                0,
                4,
                (&mut val as *mut u32) as *mut std::ffi::c_void,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            ensure!(
                res == cl_ffi::CL_SUCCESS,
                "clEnqueueReadBuffer(u32) failed ({res})"
            );
            Ok(val)
        }
    }

    /// Block until all enqueued operations in the command queue complete.
    pub fn finish(&self) -> Result<()> {
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            bail!("OpenCL unavailable");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let res = (self.fn_finish)(self.queue);
            ensure!(res == cl_ffi::CL_SUCCESS, "clFinish failed ({res})");
            Ok(())
        }
    }

    /// Enqueue a 4-row quantized matvec (`out = W * x`) asynchronously onto the in-order queue.
    /// Automatically selects the Adreno `image2d_t` texture-cache fast-path when available for `Q8_0`/`Q4_0`.
    #[allow(clippy::too_many_arguments)]
    pub fn enqueue_matvec(
        &self,
        qtype: GgmlType,
        weights: &OpenClWeightRegion,
        w_byte_off: u32,
        x: &OpenClBuffer,
        x_elem_off: u32,
        out: &OpenClBuffer,
        out_elem_off: u32,
        out_rows: u32,
        in_cols: u32,
    ) -> Result<()> {
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            let _ = (
                qtype,
                weights,
                w_byte_off,
                x,
                x_elem_off,
                out,
                out_elem_off,
                out_rows,
                in_cols,
            );
            bail!("OpenCL unavailable");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let use_img = weights.image2d.is_some()
                && w_byte_off.is_multiple_of(2)
                && matches!(qtype, GgmlType::Q8_0 | GgmlType::Q4_0);
            let kind = if use_img {
                match qtype {
                    GgmlType::Q8_0 => OpenClKernelKind::MatvecQ8_0R4Img,
                    GgmlType::Q4_0 => OpenClKernelKind::MatvecQ4_0R4Img,
                    _ => unreachable!(),
                }
            } else {
                OpenClKernelKind::matvec_for_ggml(qtype)
                    .ok_or_else(|| anyhow::anyhow!("OpenCL matvec unsupported for {qtype:?}"))?
            };
            let k = *self
                .kernels
                .get(&kind)
                .ok_or_else(|| anyhow::anyhow!("missing OpenCL kernel {kind:?}"))?;
            let mem_size = std::mem::size_of::<cl_ffi::ClMem>();
            let u32_size = std::mem::size_of::<u32>();
            let w_arg = if let (true, Some(img)) = (use_img, weights.image2d) {
                img
            } else {
                weights.buffer.raw()
            };
            let x_arg = x.raw();
            let o_arg = out.raw();
            let mut r = (self.fn_set_kernel_arg)(k, 0, mem_size, (&w_arg as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 1, mem_size, (&x_arg as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 2, mem_size, (&o_arg as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 3, u32_size, (&out_rows as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 4, u32_size, (&in_cols as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 5, u32_size, (&w_byte_off as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 6, u32_size, (&x_elem_off as *const u32) as *const _);
            r |=
                (self.fn_set_kernel_arg)(k, 7, u32_size, (&out_elem_off as *const u32) as *const _);
            if use_img {
                let img_w = weights.image2d_width_texels;
                r |= (self.fn_set_kernel_arg)(k, 8, u32_size, (&img_w as *const u32) as *const _);
            }
            ensure!(
                r == cl_ffi::CL_SUCCESS,
                "clSetKernelArg({kind:?}) failed ({r})"
            );
            let groups = (out_rows as usize).div_ceil(4).max(1);
            let global = groups * 64;
            let local = 64usize;
            let res = (self.fn_enqueue_ndrange)(
                self.queue,
                k,
                1,
                std::ptr::null(),
                &global,
                &local,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            ensure!(
                res == cl_ffi::CL_SUCCESS,
                "clEnqueueNDRangeKernel({kind:?}) failed ({res})"
            );
            Ok(())
        }
    }

    /// Execute a single synchronous quantized matvec (`out = W * x`) and read back `out`.
    pub fn matvec_quant(
        &self,
        qtype: GgmlType,
        weights: &OpenClWeightRegion,
        w_byte_off: usize,
        x: &[f32],
        out: &mut [f32],
    ) -> Result<()> {
        let out_rows = out.len();
        let in_cols = x.len();
        ensure!(w_byte_off <= u32::MAX as usize, "weight offset exceeds u32");
        let x_buf = self.create_buffer(std::mem::size_of_val(x))?;
        let o_buf = self.create_buffer(std::mem::size_of_val(out))?;
        self.write_f32(&x_buf, x, false)?;
        self.enqueue_matvec(
            qtype,
            weights,
            w_byte_off as u32,
            &x_buf,
            0,
            &o_buf,
            0,
            out_rows as u32,
            in_cols as u32,
        )?;
        self.read_f32_sync(&o_buf, out)
    }

    /// Enqueue `RMSNorm` (`out = x * rsqrt(mean(x^2) + eps) * norm_w[w_elem_off..]`).
    pub fn enqueue_rmsnorm(
        &self,
        x: &OpenClBuffer,
        norm_w: &OpenClBuffer,
        out: &OpenClBuffer,
        dim: u32,
        w_elem_off: u32,
        eps: f32,
    ) -> Result<()> {
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            let _ = (x, norm_w, out, dim, w_elem_off, eps);
            bail!("OpenCL unavailable");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let k = self.kernels[&OpenClKernelKind::RmsNormF32];
            let ms = std::mem::size_of::<cl_ffi::ClMem>();
            let us = std::mem::size_of::<u32>();
            let fs = std::mem::size_of::<f32>();
            let (xa, wa, oa) = (x.raw(), norm_w.raw(), out.raw());
            let mut r = (self.fn_set_kernel_arg)(k, 0, ms, (&xa as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 1, ms, (&wa as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 2, ms, (&oa as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 3, us, (&dim as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 4, us, (&w_elem_off as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 5, fs, (&eps as *const f32) as *const _);
            ensure!(
                r == cl_ffi::CL_SUCCESS,
                "clSetKernelArg(RmsNorm) failed ({r})"
            );
            let global = 64usize;
            let local = 64usize;
            let res = (self.fn_enqueue_ndrange)(
                self.queue,
                k,
                1,
                std::ptr::null(),
                &global,
                &local,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            ensure!(
                res == cl_ffi::CL_SUCCESS,
                "clEnqueueNDRangeKernel(RmsNorm) failed ({res})"
            );
            Ok(())
        }
    }

    /// Enqueue elementwise binary kernel (`GegluMulF32`, `SiluMulF32`, `AddF32`).
    pub fn enqueue_binary(
        &self,
        kind: OpenClKernelKind,
        a: &OpenClBuffer,
        b: &OpenClBuffer,
        out: &OpenClBuffer,
        n: u32,
    ) -> Result<()> {
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            let _ = (kind, a, b, out, n);
            bail!("OpenCL unavailable");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let k = self.kernels[&kind];
            let ms = std::mem::size_of::<cl_ffi::ClMem>();
            let us = std::mem::size_of::<u32>();
            let (aa, ba, oa) = (a.raw(), b.raw(), out.raw());
            let mut r = (self.fn_set_kernel_arg)(k, 0, ms, (&aa as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 1, ms, (&ba as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 2, ms, (&oa as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 3, us, (&n as *const u32) as *const _);
            ensure!(
                r == cl_ffi::CL_SUCCESS,
                "clSetKernelArg({kind:?}) failed ({r})"
            );
            let local = 64usize;
            let global = (n as usize).div_ceil(local).max(1) * local;
            let res = (self.fn_enqueue_ndrange)(
                self.queue,
                k,
                1,
                std::ptr::null(),
                &global,
                &local,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            ensure!(
                res == cl_ffi::CL_SUCCESS,
                "clEnqueueNDRangeKernel({kind:?}) failed ({res})"
            );
            Ok(())
        }
    }

    /// Enqueue in-place logit softcapping (`cap * tanh(x / cap)`).
    pub fn enqueue_logit_softcap(&self, logits: &OpenClBuffer, n: u32, cap: f32) -> Result<()> {
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            let _ = (logits, n, cap);
            bail!("OpenCL unavailable");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let k = self.kernels[&OpenClKernelKind::LogitSoftcapF32];
            let ms = std::mem::size_of::<cl_ffi::ClMem>();
            let us = std::mem::size_of::<u32>();
            let fs = std::mem::size_of::<f32>();
            let la = logits.raw();
            let mut r = (self.fn_set_kernel_arg)(k, 0, ms, (&la as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 1, us, (&n as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 2, fs, (&cap as *const f32) as *const _);
            ensure!(
                r == cl_ffi::CL_SUCCESS,
                "clSetKernelArg(Softcap) failed ({r})"
            );
            let local = 64usize;
            let global = (n as usize).div_ceil(local).max(1) * local;
            let res = (self.fn_enqueue_ndrange)(
                self.queue,
                k,
                1,
                std::ptr::null(),
                &global,
                &local,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            ensure!(
                res == cl_ffi::CL_SUCCESS,
                "clEnqueueNDRangeKernel(Softcap) failed ({res})"
            );
            Ok(())
        }
    }

    /// Enqueue fused Q/K RMSNorm + RoPE + optional compressed GSQ/TurboQuant KV ring write (`kv_mode = 0..=5`).
    #[allow(clippy::too_many_arguments)]
    pub fn enqueue_qk_norm_rope_kv_write(
        &self,
        qk: &OpenClBuffer,
        norm_w: &OpenClBuffer,
        v_in: &OpenClBuffer,
        kv_ring: &OpenClBuffer,
        head_dim: u32,
        n_heads: u32,
        write_kv: bool,
        pos: u32,
        kv_cap: u32,
        kv_mode: u32,
        norm_w_off: u32,
        rope_theta: f32,
        eps: f32,
    ) -> Result<()> {
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            let _ = (
                qk, norm_w, v_in, kv_ring, head_dim, n_heads, write_kv, pos, kv_cap, kv_mode,
                norm_w_off, rope_theta, eps,
            );
            bail!("OpenCL unavailable");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let k = self.kernels[&OpenClKernelKind::Gemma3QkNormRopeKvWriteCompressed];
            let ms = std::mem::size_of::<cl_ffi::ClMem>();
            let us = std::mem::size_of::<u32>();
            let fs = std::mem::size_of::<f32>();
            let (qka, nwa, va, kva) = (qk.raw(), norm_w.raw(), v_in.raw(), kv_ring.raw());
            let packed_heads = (n_heads & 0xFFFF) | (u32::from(write_kv) << 16);
            let cap_mode = (kv_cap & 0x00FF_FFFF) | ((kv_mode & 0xF) << 24);
            let mut r = (self.fn_set_kernel_arg)(k, 0, ms, (&qka as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 1, ms, (&nwa as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 2, ms, (&va as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 3, ms, (&kva as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 4, us, (&head_dim as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 5, us, (&packed_heads as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 6, us, (&pos as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 7, us, (&cap_mode as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 8, us, (&norm_w_off as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 9, fs, (&rope_theta as *const f32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 10, fs, (&eps as *const f32) as *const _);
            ensure!(
                r == cl_ffi::CL_SUCCESS,
                "clSetKernelArg(QkNormRopeKv) failed ({r})"
            );
            let local = 64usize;
            let global = (n_heads as usize).max(1) * local;
            let res = (self.fn_enqueue_ndrange)(
                self.queue,
                k,
                1,
                std::ptr::null(),
                &global,
                &local,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            ensure!(
                res == cl_ffi::CL_SUCCESS,
                "clEnqueueNDRangeKernel(QkNormRopeKv) failed ({res})"
            );
            Ok(())
        }
    }

    /// Enqueue online-softmax FlashAttention-2 decode across any of the 6 KV modes (`0..=5`).
    #[allow(clippy::too_many_arguments)]
    pub fn enqueue_flash_attn_decode(
        &self,
        q_in: &OpenClBuffer,
        kv_ring: &OpenClBuffer,
        out: &OpenClBuffer,
        head_dim: u32,
        n_q_heads: u32,
        n_kv_heads: u32,
        start_pos: u32,
        end_pos: u32,
        kv_cap: u32,
        kv_mode: u32,
        attn_scale: f32,
    ) -> Result<()> {
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            let _ = (
                q_in, kv_ring, out, head_dim, n_q_heads, n_kv_heads, start_pos, end_pos, kv_cap,
                kv_mode, attn_scale,
            );
            bail!("OpenCL unavailable");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let k = self.kernels[&OpenClKernelKind::Gemma3FlashAttnDecodeCompressed];
            let ms = std::mem::size_of::<cl_ffi::ClMem>();
            let us = std::mem::size_of::<u32>();
            let fs = std::mem::size_of::<f32>();
            let (qa, kva, oa) = (q_in.raw(), kv_ring.raw(), out.raw());
            let gsize = (n_q_heads / n_kv_heads.max(1)).max(1);
            let n_kv_gsize = (n_kv_heads & 0xFFFF) | ((gsize & 0xFFFF) << 16);
            let cap_mode = (kv_cap & 0x00FF_FFFF) | ((kv_mode & 0xF) << 24);
            let mut r = (self.fn_set_kernel_arg)(k, 0, ms, (&qa as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 1, ms, (&kva as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 2, ms, (&oa as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 3, us, (&head_dim as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 4, us, (&n_kv_gsize as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 5, us, (&start_pos as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 6, us, (&end_pos as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 7, us, (&cap_mode as *const u32) as *const _);
            r |= (self.fn_set_kernel_arg)(k, 8, fs, (&attn_scale as *const f32) as *const _);
            ensure!(
                r == cl_ffi::CL_SUCCESS,
                "clSetKernelArg(FlashAttn) failed ({r})"
            );
            let local = 64usize;
            let global = (n_q_heads as usize).max(1) * local;
            let res = (self.fn_enqueue_ndrange)(
                self.queue,
                k,
                1,
                std::ptr::null(),
                &global,
                &local,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            ensure!(
                res == cl_ffi::CL_SUCCESS,
                "clEnqueueNDRangeKernel(FlashAttn) failed ({res})"
            );
            Ok(())
        }
    }

    /// Enqueue 2-stage GPU argmax (`vocab_size -> 4-byte u32 token ID`).
    pub fn enqueue_argmax(
        &self,
        logits: &OpenClBuffer,
        part_vals: &OpenClBuffer,
        part_ids: &OpenClBuffer,
        out_id: &OpenClBuffer,
        vocab_size: u32,
    ) -> Result<()> {
        #[cfg(not(all(unix, not(target_os = "ios"))))]
        {
            let _ = (logits, part_vals, part_ids, out_id, vocab_size);
            bail!("OpenCL unavailable");
        }
        #[cfg(all(unix, not(target_os = "ios")))]
        unsafe {
            let ms = std::mem::size_of::<cl_ffi::ClMem>();
            let us = std::mem::size_of::<u32>();
            let n_parts = (vocab_size as usize).div_ceil(1024).max(1) as u32;
            // Stage 1
            let k1 = self.kernels[&OpenClKernelKind::ArgmaxF32Part1];
            let (la, pva, pia) = (logits.raw(), part_vals.raw(), part_ids.raw());
            let mut r = (self.fn_set_kernel_arg)(k1, 0, ms, (&la as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k1, 1, ms, (&pva as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k1, 2, ms, (&pia as *const _) as *const _);
            r |= (self.fn_set_kernel_arg)(k1, 3, us, (&vocab_size as *const u32) as *const _);
            ensure!(
                r == cl_ffi::CL_SUCCESS,
                "clSetKernelArg(Argmax1) failed ({r})"
            );
            let local = 64usize;
            let global1 = (n_parts as usize) * local;
            let res1 = (self.fn_enqueue_ndrange)(
                self.queue,
                k1,
                1,
                std::ptr::null(),
                &global1,
                &local,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            ensure!(
                res1 == cl_ffi::CL_SUCCESS,
                "clEnqueueNDRangeKernel(Argmax1) failed ({res1})"
            );
            // Stage 2
            let k2 = self.kernels[&OpenClKernelKind::ArgmaxF32Part2];
            let oa = out_id.raw();
            let mut r2 = (self.fn_set_kernel_arg)(k2, 0, ms, (&pva as *const _) as *const _);
            r2 |= (self.fn_set_kernel_arg)(k2, 1, ms, (&pia as *const _) as *const _);
            r2 |= (self.fn_set_kernel_arg)(k2, 2, ms, (&oa as *const _) as *const _);
            r2 |= (self.fn_set_kernel_arg)(k2, 3, us, (&n_parts as *const u32) as *const _);
            ensure!(
                r2 == cl_ffi::CL_SUCCESS,
                "clSetKernelArg(Argmax2) failed ({r2})"
            );
            let global2 = local;
            let res2 = (self.fn_enqueue_ndrange)(
                self.queue,
                k2,
                1,
                std::ptr::null(),
                &global2,
                &local,
                0,
                std::ptr::null(),
                std::ptr::null_mut(),
            );
            ensure!(
                res2 == cl_ffi::CL_SUCCESS,
                "clEnqueueNDRangeKernel(Argmax2) failed ({res2})"
            );
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendor_classification_and_kernel_registry_cover_gsq_rco() {
        assert_eq!(
            OpenClVendorFamily::classify("QUALCOMM", "QUALCOMM Adreno(TM) 840"),
            OpenClVendorFamily::QualcommAdreno
        );
        assert_eq!(
            OpenClVendorFamily::classify("ARM", "Mali-G720-Immortalis MC12"),
            OpenClVendorFamily::ArmMali
        );
        assert_eq!(
            OpenClVendorFamily::classify("Imagination Technologies", "PowerVR CXTP-48-1536"),
            OpenClVendorFamily::ImaginationPowerVr
        );
        assert_eq!(
            OpenClKernelKind::matvec_for_ggml(GgmlType::Iq4Xs),
            Some(OpenClKernelKind::MatvecIq4XsR4)
        );
        assert_eq!(
            OpenClKernelKind::matvec_for_ggml(GgmlType::Q2K),
            Some(OpenClKernelKind::MatvecQ2KR4)
        );
        assert_eq!(
            OpenClKernelKind::matvec_for_ggml(GgmlType::Q4K),
            Some(OpenClKernelKind::MatvecQ4KR4)
        );
        assert_eq!(
            OpenClKernelKind::matvec_for_ggml(GgmlType::Mxfp4),
            Some(OpenClKernelKind::MatvecMxfp4R4)
        );
        assert_eq!(OpenClKernelKind::ALL.len(), 20);
        for &k in &OpenClKernelKind::ALL {
            assert!(
                OPENCL_KERNELS_SOURCE.contains(k.kernel_name()),
                "missing kernel symbol {} in OPENCL_KERNELS_SOURCE",
                k.kernel_name()
            );
        }
    }

    #[test]
    fn opencl_probe_is_crash_safe_and_live_gsq_rco_parity_if_present() {
        let probe = OpenClComputeBackend::probe();
        if let OpenClProbeStatus::Available { devices } = probe {
            assert!(!devices.is_empty());
            // Run live OpenCL JIT + Q8_0 / Q4_0 / IQ4_XS / Q2_K + compressed KV parity on host GPU if available!
            if let Ok(cl) = OpenClComputeBackend::open(0) {
                // Verify Q8_0 16x64 matvec parity against CPU reference
                let rows = 16usize;
                let cols = 64usize;
                let n_blocks = cols / 32;
                let mut w_raw = vec![0u8; rows * n_blocks * 34];
                for r in 0..rows {
                    for b in 0..n_blocks {
                        let off = (r * n_blocks + b) * 34;
                        let sc =
                            crate::engine::quant_kernels::f32_to_f16(0.05 * ((r % 5) as f32 + 1.0));
                        w_raw[off..off + 2].copy_from_slice(&sc.to_le_bytes());
                        for j in 0..32 {
                            w_raw[off + 2 + j] =
                                (((r * 7 + b * 13 + j * 3) % 200) as i32 - 100) as i8 as u8;
                        }
                    }
                }
                let x: Vec<f32> = (0..cols).map(|i| ((i as f32) * 0.13).sin()).collect();
                let region = cl.upload_weights(&w_raw).expect("upload Q8_0 weights");
                let mut gpu_out = vec![0.0f32; rows];
                cl.matvec_quant(GgmlType::Q8_0, &region, 0, &x, &mut gpu_out)
                    .expect("OpenCL Q8_0 matvec");
                let mut cpu_out = vec![0.0f32; rows];
                for r in 0..rows {
                    let row_slice = &w_raw[r * n_blocks * 34..(r + 1) * n_blocks * 34];
                    cpu_out[r] = crate::engine::quant_kernels::vec_dot_q8_0_f32(
                        row_slice,
                        &x,
                        crate::engine::quant_kernels::CpuIsa::Scalar,
                    )
                    .expect("cpu q8_0");
                    assert!(
                        (gpu_out[r] - cpu_out[r]).abs() < 1e-3,
                        "OpenCL Q8_0 row {r} mismatch: gpu={} cpu={}",
                        gpu_out[r],
                        cpu_out[r]
                    );
                }

                // Verify IQ4_XS (GSQ-RCO) 8x256 matvec parity against CPU reference
                let iq_rows = 8usize;
                let iq_cols = 256usize;
                let mut iq_raw = vec![0u8; iq_rows * 136];
                for r in 0..iq_rows {
                    let off = r * 136;
                    let d = crate::engine::quant_kernels::f32_to_f16(0.02 * (r as f32 + 1.0));
                    iq_raw[off..off + 2].copy_from_slice(&d.to_le_bytes());
                    iq_raw[off + 2..off + 4]
                        .copy_from_slice(&(0x1234u16 ^ (r as u16)).to_le_bytes());
                    for k in 4..136 {
                        iq_raw[off + k] = ((r * 37 + k * 19) & 0xFF) as u8;
                    }
                }
                let x256: Vec<f32> = (0..iq_cols).map(|i| ((i as f32) * 0.07).cos()).collect();
                let iq_reg = cl.upload_weights(&iq_raw).expect("upload IQ4_XS");
                let mut gpu_iq = vec![0.0f32; iq_rows];
                cl.matvec_quant(GgmlType::Iq4Xs, &iq_reg, 0, &x256, &mut gpu_iq)
                    .expect("OpenCL IQ4_XS matvec");
                for r in 0..iq_rows {
                    let row_slice = &iq_raw[r * 136..(r + 1) * 136];
                    let cpu_v = crate::engine::k_quants::vec_dot_iq4_xs_f32(
                        row_slice,
                        &x256,
                        crate::engine::quant_kernels::CpuIsa::Scalar,
                    )
                    .expect("cpu iq4_xs");
                    assert!(
                        (gpu_iq[r] - cpu_v).abs() < 1e-2,
                        "OpenCL IQ4_XS row {r} mismatch: gpu={} cpu={}",
                        gpu_iq[r],
                        cpu_v
                    );
                }

                // Verify GSQ-RCO Q2_K (84 B / 256 elems) parity on live GPU
                let q2_rows = 8usize;
                let mut q2_raw = vec![0u8; q2_rows * 84];
                for r in 0..q2_rows {
                    let off = r * 84;
                    for k in 0..80 {
                        q2_raw[off + k] = ((r * 29 + k * 17) & 0xFF) as u8;
                    }
                    let d = crate::engine::quant_kernels::f32_to_f16(0.03 * (r as f32 + 1.0));
                    let dmin = crate::engine::quant_kernels::f32_to_f16(0.01 * (r as f32 + 1.0));
                    q2_raw[off + 80..off + 82].copy_from_slice(&d.to_le_bytes());
                    q2_raw[off + 82..off + 84].copy_from_slice(&dmin.to_le_bytes());
                }
                let q2_reg = cl.upload_weights(&q2_raw).expect("upload Q2_K");
                let mut gpu_q2 = vec![0.0f32; q2_rows];
                cl.matvec_quant(GgmlType::Q2K, &q2_reg, 0, &x256, &mut gpu_q2)
                    .expect("OpenCL Q2_K matvec");
                for r in 0..q2_rows {
                    let row_slice = &q2_raw[r * 84..(r + 1) * 84];
                    let cpu_v = crate::engine::k_quants::vec_dot_q2_k_f32(
                        row_slice,
                        &x256,
                        crate::engine::quant_kernels::CpuIsa::Scalar,
                    )
                    .expect("cpu q2_k");
                    assert!(
                        (gpu_q2[r] - cpu_v).abs() < 1e-2,
                        "OpenCL Q2_K row {r} mismatch: gpu={} cpu={}",
                        gpu_q2[r],
                        cpu_v
                    );
                }

                // Verify ALL 6 GSQ / TurboQuant KV modes (0=F16, 1=GsqQ4_0, 2=RotatedQ4_0,
                // 3=TurboQuantK4V2, 4=RotatedQ2_0, 5=TurboQuantK3V2) execute & match F16 reference!
                let hd = 64u32;
                let n_q = 4u32;
                let n_kv = 1u32;
                let seq = 4u32;
                let pseudo_f32 = |seed: u32| -> f32 {
                    let mut x = seed.wrapping_mul(0x9E37_79B9);
                    x ^= x >> 16;
                    x = x.wrapping_mul(0x85EB_CA6B);
                    x ^= x >> 13;
                    ((x as f64) / (u32::MAX as f64) * 2.0 - 1.0) as f32
                };
                let q_host: Vec<f32> = (0..(n_q * hd)).map(|i| pseudo_f32(1000 + i)).collect();
                let norm_ones = vec![1.0f32; hd as usize];
                let q_buf = cl.create_buffer(q_host.len() * 4).unwrap();
                let k_buf = cl.create_buffer((n_kv * hd) as usize * 4).unwrap();
                let v_buf = cl.create_buffer((n_kv * hd) as usize * 4).unwrap();
                let nw_buf = cl.create_buffer(norm_ones.len() * 4).unwrap();
                let out_buf = cl.create_buffer(q_host.len() * 4).unwrap();
                cl.write_f32(&nw_buf, &norm_ones, true).unwrap();

                let mut f16_ref = vec![0.0f32; q_host.len()];
                for kv_mode in 0u32..=5u32 {
                    let words_per_head = match kv_mode {
                        0 => hd as usize,
                        1 => (hd as usize / 32) * 12,
                        2 => (hd as usize / 32) * 10,
                        4 => (hd as usize / 32) * 6,
                        _ => (hd as usize / 32) * 8,
                    };
                    let kv_buf = cl.create_buffer(seq as usize * words_per_head * 4).unwrap();
                    for pos in 0..seq {
                        let kh: Vec<f32> =
                            (0..hd).map(|i| pseudo_f32(2000 + pos * 131 + i)).collect();
                        let vh: Vec<f32> =
                            (0..hd).map(|i| pseudo_f32(4000 + pos * 197 + i)).collect();
                        cl.write_f32(&k_buf, &kh, false).unwrap();
                        cl.write_f32(&v_buf, &vh, false).unwrap();
                        cl.enqueue_qk_norm_rope_kv_write(
                            &k_buf, &nw_buf, &v_buf, &kv_buf, hd, n_kv, true, pos, seq, kv_mode, 0,
                            10_000.0, 1e-6,
                        )
                        .unwrap();
                    }
                    cl.write_f32(&q_buf, &q_host, false).unwrap();
                    cl.enqueue_qk_norm_rope_kv_write(
                        &q_buf,
                        &nw_buf,
                        &v_buf,
                        &kv_buf,
                        hd,
                        n_q,
                        false,
                        seq - 1,
                        seq,
                        kv_mode,
                        0,
                        10_000.0,
                        1e-6,
                    )
                    .unwrap();
                    cl.enqueue_flash_attn_decode(
                        &q_buf,
                        &kv_buf,
                        &out_buf,
                        hd,
                        n_q,
                        n_kv,
                        0,
                        seq,
                        seq,
                        kv_mode,
                        1.0 / (hd as f32).sqrt(),
                    )
                    .unwrap();
                    let mut got = vec![0.0f32; q_host.len()];
                    cl.read_f32_sync(&out_buf, &mut got).unwrap();
                    assert!(
                        got.iter().all(|v| v.is_finite()),
                        "mode {kv_mode} non-finite"
                    );
                    if kv_mode == 0 {
                        f16_ref = got;
                    } else {
                        let (mut dot, mut na, mut nb) = (0.0f64, 0.0f64, 0.0f64);
                        for (&a, &b) in f16_ref.iter().zip(got.iter()) {
                            dot += f64::from(a) * f64::from(b);
                            na += f64::from(a) * f64::from(a);
                            nb += f64::from(b) * f64::from(b);
                        }
                        let cos = dot / (na * nb).sqrt().max(1e-12);
                        let min_cos = if kv_mode == 4 { 0.88 } else { 0.94 };
                        assert!(
                            cos >= min_cos,
                            "OpenCL compressed KV mode {kv_mode} cosine {cos:.4} < {min_cos}"
                        );
                    }
                }
            }
        }
    }
}
