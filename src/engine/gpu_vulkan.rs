//! Pure-Rust Vulkan 1.1+ Compute GPU backend & binary SPIR-V 1.3 shader
//! emitter for Android (Qualcomm Adreno, ARM Immortalis/Mali, Samsung
//! Xclipse RDNA, Google Tensor PowerVR), Linux, and Windows GPUs.
//!
//! # Architecture
//! - **Dynamic runtime loading:** dynamically loads `libvulkan.so` (Android),
//!   `libvulkan.so.1` (Linux), `libMoltenVK.dylib` (macOS), or `vulkan-1.dll`
//!   (Windows) via `libc::dlopen` / `libloading::Library` + `vkGetInstanceProcAddr` —
//!   avoiding Android SELinux OpenCL linker restrictions and keeping `Cargo.toml`
//!   completely free of static Vulkan SDK build dependencies.
//! - **Pure-Rust SPIR-V 1.3 binary assembler ([`spirv`]):** emits spec-valid
//!   Vulkan 1.1 core SPIR-V compute shaders (`LocalSize = (64, 1, 1)`) using only
//!   mandatory 32-bit `uint`/`float` storage buffers, `GLSL.std.450 UnpackHalf2x16`,
//!   and `Workgroup` shared-memory tree reductions — zero optional `Int8` or
//!   `16BitStorage` driver extensions required, guaranteeing compatibility across
//!   Adreno 6xx/7xx/8xx, Mali-G57/G78/G715, Immortalis-G720/G925, Xclipse 940,
//!   and PowerVR DXT GPUs.
//! - **Honest hardware probe (`AGENTS.md` Rule 3):** rejects CPU/software Vulkan
//!   rasterizers (`VK_PHYSICAL_DEVICE_TYPE_CPU`, SwiftShader, llvmpipe) unless
//!   explicitly requested via `SELFWARE_VULKAN_ALLOW_CPU=1`, and reports exact
//!   vendor family, UMA memory status, subgroup width, and compute limits.

use std::fmt;

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};

use super::gguf_preflight::GgmlType;

/// Classified GPU vendor silicon family discovered via Vulkan `vendorID` / device name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VulkanVendorFamily {
    /// Qualcomm Adreno mobile GPU (`vendorID == 0x5143`).
    QualcommAdreno,
    /// ARM Mali / Immortalis mobile GPU (`vendorID == 0x13B5`).
    ArmMaliImmortalis,
    /// Samsung Xclipse (AMD RDNA mobile) or AMD Radeon GPU (`0x144D` / `0x1002`).
    SamsungXclipseAmd,
    /// Imagination PowerVR GPU (e.g. Google Tensor G5/G6, `0x1010`).
    ImaginationPowerVr,
    /// NVIDIA GPU (`0x10DE`).
    Nvidia,
    /// Intel GPU (`0x8086`).
    Intel,
    /// Apple GPU via MoltenVK (`0x106B`).
    AppleMoltenVk,
    /// Other hardware Vulkan vendor.
    Unknown,
}

impl VulkanVendorFamily {
    /// Classify a hardware Vulkan vendor ID and device name into a canonical silicon family.
    pub fn classify(vendor_id: u32, device_name: &str) -> Self {
        let lower = device_name.to_ascii_lowercase();
        match vendor_id {
            0x5143 => Self::QualcommAdreno,
            0x13B5 => Self::ArmMaliImmortalis,
            0x144D | 0x1002 => Self::SamsungXclipseAmd,
            0x1010 => Self::ImaginationPowerVr,
            0x10DE => Self::Nvidia,
            0x8086 => Self::Intel,
            0x106B => Self::AppleMoltenVk,
            _ if lower.contains("adreno") => Self::QualcommAdreno,
            _ if lower.contains("mali") || lower.contains("immortalis") => Self::ArmMaliImmortalis,
            _ if lower.contains("xclipse") || lower.contains("radeon") => Self::SamsungXclipseAmd,
            _ if lower.contains("powervr") || lower.contains("imagination") => {
                Self::ImaginationPowerVr
            }
            _ => Self::Unknown,
        }
    }

    /// Canonical kebab-case label for telemetry and diagnostics.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::QualcommAdreno => "qualcomm-adreno",
            Self::ArmMaliImmortalis => "arm-mali-immortalis",
            Self::SamsungXclipseAmd => "samsung-xclipse-amd",
            Self::ImaginationPowerVr => "imagination-powervr",
            Self::Nvidia => "nvidia",
            Self::Intel => "intel",
            Self::AppleMoltenVk => "apple-moltenvk",
            Self::Unknown => "unknown-vulkan",
        }
    }
}

impl fmt::Display for VulkanVendorFamily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

const fn default_max_compute_workgroup_count() -> [u32; 3] {
    [65_535, 65_535, 65_535]
}

/// Typed error returned when a compute dispatch violates `VkPhysicalDeviceLimits::maxComputeWorkGroupCount`
/// or requests a zero-sized workgroup grid dimension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VulkanDispatchBoundsError {
    /// One or more dispatch grid dimensions (`groupCountX/Y/Z`) was `0`.
    ZeroWorkGroupDimension { op: String, groups: [u32; 3] },
    /// A dispatch grid dimension exceeded `limits.maxComputeWorkGroupCount[i]`.
    ExceedsMaxComputeWorkGroupCount {
        op: String,
        axis: &'static str,
        requested: u32,
        limit: u32,
        groups: [u32; 3],
        max_counts: [u32; 3],
    },
}

impl fmt::Display for VulkanDispatchBoundsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroWorkGroupDimension { op, groups } => write!(
                f,
                "{op}: Vulkan compute dispatch workgroup counts must all be > 0 (got [{}, {}, {}])",
                groups[0], groups[1], groups[2]
            ),
            Self::ExceedsMaxComputeWorkGroupCount {
                op,
                axis,
                requested,
                limit,
                groups,
                max_counts,
            } => write!(
                f,
                "{op}: Vulkan compute dispatch groupCount{axis}={requested} (grid [{}, {}, {}]) exceeds device maxComputeWorkGroupCount [{}, {}, {}] (limit {limit})",
                groups[0],
                groups[1],
                groups[2],
                max_counts[0],
                max_counts[1],
                max_counts[2]
            ),
        }
    }
}

impl std::error::Error for VulkanDispatchBoundsError {}

/// Validate `(group_x, group_y, group_z)` against non-zero bounds and
/// `VkPhysicalDeviceLimits::maxComputeWorkGroupCount` before recording a command buffer.
pub(crate) fn validate_workgroup_dispatch_counts(
    op: &str,
    groups: [u32; 3],
    max_counts: [u32; 3],
) -> Result<()> {
    if groups[0] == 0 || groups[1] == 0 || groups[2] == 0 {
        return Err(VulkanDispatchBoundsError::ZeroWorkGroupDimension {
            op: op.to_string(),
            groups,
        }
        .into());
    }
    const AXES: [&str; 3] = ["X", "Y", "Z"];
    for i in 0..3 {
        if groups[i] > max_counts[i] {
            return Err(VulkanDispatchBoundsError::ExceedsMaxComputeWorkGroupCount {
                op: op.to_string(),
                axis: AXES[i],
                requested: groups[i],
                limit: max_counts[i],
                groups,
                max_counts,
            }
            .into());
        }
    }
    Ok(())
}

/// Measured Vulkan physical device capabilities reported by [`VulkanComputeBackend::probe`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VulkanDeviceInfo {
    /// Physical device ordinal in `vkEnumeratePhysicalDevices`.
    pub ordinal: usize,
    /// Human-readable Vulkan `deviceName` (e.g., `"Adreno (TM) 840"`).
    pub name: String,
    /// PCI / Khronos vendor ID.
    pub vendor_id: u32,
    /// Vendor-assigned device ID.
    pub device_id: u32,
    /// Classified silicon vendor family.
    pub vendor_family: VulkanVendorFamily,
    /// Vulkan API version packed as `(major, minor, patch)`.
    pub api_version: (u32, u32, u32),
    /// `VkPhysicalDeviceType` raw discriminant (`1=integrated`, `2=discrete`, `4=cpu`).
    pub device_type: u32,
    /// `true` when the device exposes a `DEVICE_LOCAL | HOST_VISIBLE | HOST_COHERENT` UMA heap.
    pub unified_memory: bool,
    /// Largest `DEVICE_LOCAL` heap size in bytes.
    pub device_local_memory_bytes: u64,
    /// Vulkan 1.1 subgroup size (`0` if API < 1.1 or unreported; typically 16/32/64/128).
    pub subgroup_size: u32,
    /// Whether `VK_SUBGROUP_FEATURE_ARITHMETIC_BIT` is supported in compute shaders.
    pub supports_subgroup_arithmetic: bool,
    /// Maximum storage buffer binding range in bytes (`limits.maxStorageBufferRange`).
    pub max_storage_buffer_range: u32,
    /// Maximum compute workgroup invocations (`limits.maxComputeWorkGroupInvocations`).
    pub max_compute_workgroup_invocations: u32,
    /// Maximum compute dispatch grid counts (`limits.maxComputeWorkGroupCount`).
    #[serde(default = "default_max_compute_workgroup_count")]
    pub max_compute_workgroup_count: [u32; 3],
    /// Maximum compute shared memory size in bytes (`limits.maxComputeSharedMemorySize`).
    pub max_compute_shared_memory_size: u32,
    /// Queue family index supporting `VK_QUEUE_COMPUTE_BIT`.
    pub compute_queue_family: u32,
    /// Whether `VK_KHR_shader_integer_dot_product` (`OpSDotKHR`) is advertised by this GPU.
    #[serde(default)]
    pub supports_int8_dot_product: bool,
    /// Whether `VK_KHR_cooperative_matrix` (hardware matrix tiles) is advertised by this GPU.
    #[serde(default)]
    pub supports_cooperative_matrix: bool,
}

impl VulkanDeviceInfo {
    /// Returns `true` when this device is a software/CPU Vulkan emulator
    /// (SwiftShader, llvmpipe, lavapipe, Microsoft Basic Render Driver / WARP).
    pub fn is_software_rasterizer(&self) -> bool {
        if self.device_type == 4 {
            return true;
        }
        let lower = self.name.to_ascii_lowercase();
        lower.contains("swiftshader")
            || lower.contains("llvmpipe")
            || lower.contains("lavapipe")
            || lower.contains("software")
            || lower.contains("basic render")
            || lower.contains("warp")
    }

    /// Returns `true` when this Vulkan device meets minimum requirements for Selfware compute kernels.
    pub fn supports_selfware_compute(&self, allow_cpu: bool) -> bool {
        if !allow_cpu && self.is_software_rasterizer() {
            return false;
        }
        self.api_version >= (1, 1, 0)
            && self.max_compute_workgroup_invocations >= 64
            && self.max_compute_shared_memory_size >= 1024
    }

    /// Returns `true` when SPIR-V 1.3 `OpGroupNonUniformFAdd` subgroup reductions are
    /// safe and profitable for our 64-thread compute workgroups (`LOCAL_SIZE_X = 64`).
    ///
    /// Strictly requires:
    /// - Vulkan 1.1+ (`api_version >= (1, 1, 0)`)
    /// - `VK_SUBGROUP_FEATURE_ARITHMETIC_BIT` in `VK_SHADER_STAGE_COMPUTE_BIT`
    /// - `subgroup_size` in `4..=64` dividing `64` evenly (guards against PowerVR
    ///   `subgroup_size = 128 > LOCAL_SIZE_X = 64` and legacy Vulkan 1.1.128 drivers
    ///   reporting `subgroup_size = 0` or unsupported arithmetic).
    pub fn should_use_subgroups(&self) -> bool {
        self.api_version >= (1, 1, 0)
            && self.supports_subgroup_arithmetic
            && self.subgroup_size >= 4
            && self.subgroup_size <= spirv::LOCAL_SIZE_X
            && spirv::LOCAL_SIZE_X.is_multiple_of(self.subgroup_size)
    }

    /// Returns `true` when this Vulkan driver matches the empirically isolated
    /// Qualcomm Adreno 840 `qglc` quantized byte-unpack SPIR-V miscompile
    /// (observed on physical `Samsung Galaxy S26 Ultra` / `Adreno (TM) 840`
    /// Vulkan `1.4.295`, where `SiluMulF32`, `RmsNormF32`, and `F32` pass CPU
    /// parity while sub-32-bit packed quantized matvec formats `Q8_0` and `Q4_0`
    /// fail numeric parity on both subgroup Path A and shared-memory Path B;
    /// Adreno 610/619/740/750/830, Mali, Xclipse 940, and PowerVR all pass `10/10`).
    ///
    /// When `true`, all 7 quantized matvec formats (`Q8_0`, `Q4_0`, `Q4_K`, `Q5_K`,
    /// `Q6_K`, `IQ4_XS`, `IQ3_S`) are guarded off Vulkan so engines automatically
    /// route quantized weights to ARMv9 SME2/NEON or OpenCL while keeping verified
    /// `F32`, `SiluMulF32`, and `RmsNormF32` Vulkan compute kernels active.
    pub fn has_adreno840_quant_driver_quirk(&self) -> bool {
        self.vendor_family == VulkanVendorFamily::QualcommAdreno
            && self.name.to_ascii_lowercase().contains("adreno")
            && self.name.contains("840")
            && self.api_version <= (1, 4, 295)
    }

    /// Quantized formats explicitly guarded off Vulkan on this physical device/driver
    /// due to empirically isolated shader-compiler quirks.
    pub fn guarded_qtypes(&self) -> &'static [GgmlType] {
        if self.has_adreno840_quant_driver_quirk() {
            &[
                GgmlType::Q8_0,
                GgmlType::Q4_0,
                GgmlType::Q4K,
                GgmlType::Q5K,
                GgmlType::Q6K,
                GgmlType::Iq4Xs,
                GgmlType::Iq3S,
                GgmlType::Mxfp4,
            ]
        } else {
            &[]
        }
    }

    /// Returns `true` when Vulkan provides an unguarded native SPIR-V matvec kernel
    /// for `qtype` on this specific physical device/driver.
    pub fn supports_qtype_without_quirk(&self, qtype: GgmlType) -> bool {
        VulkanComputeBackend::supports_qtype(qtype) && !self.guarded_qtypes().contains(&qtype)
    }
}

/// Honest structured report returned by [`verify_vulkan_backend_cpu_parity_detailed`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VulkanParityReport {
    /// Number of Vulkan compute kernels actually executed and verified against CPU scalar reference
    /// (`10` when all formats are unguarded; fewer when a driver quirk guards a format).
    pub kernels_verified: usize,
    /// Quantized formats explicitly guarded off Vulkan on this driver (never falsely counted green).
    pub guarded_qtypes: Vec<String>,
}

/// Result of probing Vulkan compute hardware on the current host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VulkanProbeStatus {
    /// One or more usable Vulkan 1.1+ compute devices were found.
    Available(Vec<VulkanDeviceInfo>),
    /// Vulkan loader or usable hardware GPU is unavailable on this host.
    Unavailable(String),
}

impl VulkanProbeStatus {
    /// Returns `true` when at least one hardware Vulkan 1.1+ compute GPU is available.
    pub fn is_available(&self) -> bool {
        match self {
            Self::Available(devs) => devs.iter().any(|d| d.supports_selfware_compute(false)),
            Self::Unavailable(_) => false,
        }
    }
}

/// Supported Vulkan compute shader kernel kinds emitted by [`spirv`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VulkanKernelKind {
    /// `out[i] = silu(gate[i]) * up[i]`.
    SiluMulF32,
    /// `out[i] = a[i] + b[i]` (residual add inside fused single-submit layer blocks).
    AddF32,
    /// `y[t, i] = x[t, i] * rsqrt(mean(x[t]^2) + eps) * w[i]` (`groups_x = batch_size`).
    RmsNormF32,
    /// `out[t, r] = dot(W_f32[r], x[t])` (`[out_rows, in_cols]`).
    MatvecF32,
    /// `out[t, r] = dot(dequant(W_q8_0[r]), x[t])` (`34 B / 32` elems).
    MatvecQ8_0,
    /// `out[t, r] = dot(dequant(W_q4_0[r]), x[t])` (`18 B / 32` elems).
    MatvecQ4_0,
    /// `out[t, r] = dot(dequant(W_q4_k[r]), x[t])` (`144 B / 256` elems).
    MatvecQ4K,
    /// `out[t, r] = dot(dequant(W_q5_k[r]), x[t])` (`176 B / 256` elems).
    MatvecQ5K,
    /// `out[t, r] = dot(dequant(W_q6_k[r]), x[t])` (`210 B / 256` elems).
    MatvecQ6K,
    /// `out[t, r] = dot(dequant(W_iq4_xs[r]), x[t])` (`136 B / 256` elems, LFM3-1.7B GSQ-RCO).
    MatvecIq4Xs,
    /// `out[t, r] = dot(dequant(W_iq3_s[r]), x[t])` (`110 B / 256` elems, LFM3-1.7B GSQ-RCO).
    MatvecIq3S,
    /// 4-token register-blocked weight-reuse prefill (`T=4`) for `F32`.
    MatvecF32T4,
    /// 4-token register-blocked weight-reuse prefill (`T=4`) for `Q8_0`.
    MatvecQ8_0T4,
    /// 4-token register-blocked weight-reuse prefill (`T=4`) for `Q4_0`.
    MatvecQ4_0T4,
    /// 4-token register-blocked weight-reuse prefill (`T=4`) for `Q4_K`.
    MatvecQ4KT4,
    /// 4-token register-blocked weight-reuse prefill (`T=4`) for `Q5_K`.
    MatvecQ5KT4,
    /// 4-token register-blocked weight-reuse prefill (`T=4`) for `Q6_K`.
    MatvecQ6KT4,
    /// 4-token register-blocked weight-reuse prefill (`T=4`) for `IQ4_XS`.
    MatvecIq4XsT4,
    /// 4-token register-blocked weight-reuse prefill (`T=4`) for `IQ3_S`.
    MatvecIq3ST4,
    /// `out[r] = dot(dequant_mxfp4(W[r]), x)` (`17 B / 32` elems, OCP FP4 E2M1 + E8M0).
    MatvecMxfp4,
    /// 4-token register-blocked weight-reuse prefill (`T=4`) for OCP `MXFP4`.
    MatvecMxfp4T4,
    /// `out[r] = dot(dequant_lloyd(KV_q2_0[r]), x)` (`18 B / 64` elems, TurboQuant 2-bit Lloyd-Max KV).
    KvDotQ2_0Lloyd,
    /// `out[i] = gelu_tanh(gate[i]) * up[i]` for Gemma 3 GEGLU FFN.
    GegluMulF32,
    /// In-place `logits[i] = cap * tanh(logits[i] / cap)` softcapping.
    LogitSoftcapF32,
    /// 4-row × 16-lane word-unpacked `Q8_0` decode matvec (`100%` occupancy on `in_cols=640`, `4×` fewer WGs).
    MatvecQ8_0R4,
    /// 4-row × 16-lane word-unpacked `Q4_0` decode matvec (`100%` occupancy on `in_cols=640`, `4×` fewer WGs).
    MatvecQ4_0R4,
    /// Fused per-head RMSNorm + dual-theta NeoX RoPE + optional `F16` KV ring write (`PackHalf2x16`).
    Gemma3QkNormRopeKvWriteF16,
    /// Single-CB GPU-resident online-softmax FlashAttention-2 decode over interleaved `F16` KV ring.
    Gemma3FlashAttnDecodeF16,
    /// Fused per-head RMSNorm + dual-theta NeoX RoPE + optional compressed KV ring write
    /// (`mode 1 = GSQ-Q4 salient`, `mode 2 = FWHT RotatedQ4_0`, `mode 3 = TurboQuant K4V2`, `mode 4 = TurboQuant Q2`).
    Gemma3QkNormRopeKvWriteCompressed,
    /// Single-CB GPU-resident online-softmax FlashAttention-2 decode over compressed GSQ/TurboQuant KV ring.
    Gemma3FlashAttnDecodeCompressed,
    /// Stage 1 parallel GPU argmax over `vocab_size` logits (`1024` logits/WG -> partial `(val, id)`).
    ArgmaxF32Part1,
    /// Stage 2 parallel GPU argmax final reduction (`1` WG -> 4-byte `u32` token ID).
    ArgmaxF32Part2,
}

impl VulkanKernelKind {
    /// All compiled Vulkan compute pipelines emitted by [`spirv`].
    pub const ALL: [Self; 32] = [
        Self::SiluMulF32,
        Self::AddF32,
        Self::RmsNormF32,
        Self::MatvecF32,
        Self::MatvecQ8_0,
        Self::MatvecQ4_0,
        Self::MatvecQ4K,
        Self::MatvecQ5K,
        Self::MatvecQ6K,
        Self::MatvecIq4Xs,
        Self::MatvecIq3S,
        Self::MatvecF32T4,
        Self::MatvecQ8_0T4,
        Self::MatvecQ4_0T4,
        Self::MatvecQ4KT4,
        Self::MatvecQ5KT4,
        Self::MatvecQ6KT4,
        Self::MatvecIq4XsT4,
        Self::MatvecIq3ST4,
        Self::MatvecMxfp4,
        Self::MatvecMxfp4T4,
        Self::KvDotQ2_0Lloyd,
        Self::GegluMulF32,
        Self::LogitSoftcapF32,
        Self::MatvecQ8_0R4,
        Self::MatvecQ4_0R4,
        Self::Gemma3QkNormRopeKvWriteF16,
        Self::Gemma3FlashAttnDecodeF16,
        Self::Gemma3QkNormRopeKvWriteCompressed,
        Self::Gemma3FlashAttnDecodeCompressed,
        Self::ArgmaxF32Part1,
        Self::ArgmaxF32Part2,
    ];

    /// Map a GGML quantization type to its `T=1` Vulkan SPIR-V matvec kernel, if implemented.
    pub fn matvec_for_ggml(qtype: GgmlType) -> Option<Self> {
        match qtype {
            GgmlType::F32 => Some(Self::MatvecF32),
            GgmlType::Q8_0 => Some(Self::MatvecQ8_0),
            GgmlType::Q4_0 => Some(Self::MatvecQ4_0),
            GgmlType::Q4K => Some(Self::MatvecQ4K),
            GgmlType::Q5K => Some(Self::MatvecQ5K),
            GgmlType::Q6K => Some(Self::MatvecQ6K),
            GgmlType::Iq4Xs => Some(Self::MatvecIq4Xs),
            GgmlType::Iq3S => Some(Self::MatvecIq3S),
            GgmlType::Mxfp4 => Some(Self::MatvecMxfp4),
            _ => None,
        }
    }

    /// Map a GGML quantization type to its high-occupancy 4-row × 16-lane word-unpacked
    /// `T=1` decode matvec kernel (`groups_x = out_rows.div_ceil(4)`), if available.
    pub fn matvec_r4_for_ggml(qtype: GgmlType) -> Option<Self> {
        match qtype {
            GgmlType::Q8_0 => Some(Self::MatvecQ8_0R4),
            GgmlType::Q4_0 => Some(Self::MatvecQ4_0R4),
            _ => None,
        }
    }

    /// Map a GGML quantization type to its 4-token register-blocked weight-reuse (`T=4`)
    /// prefill kernel, dispatched whenever `batch_size >= 4` with `groups_y = batch_size.div_ceil(4)`.
    pub fn matvec_t4_for_ggml(qtype: GgmlType) -> Option<Self> {
        match qtype {
            GgmlType::F32 => Some(Self::MatvecF32T4),
            GgmlType::Q8_0 => Some(Self::MatvecQ8_0T4),
            GgmlType::Q4_0 => Some(Self::MatvecQ4_0T4),
            GgmlType::Q4K => Some(Self::MatvecQ4KT4),
            GgmlType::Q5K => Some(Self::MatvecQ5KT4),
            GgmlType::Q6K => Some(Self::MatvecQ6KT4),
            GgmlType::Iq4Xs => Some(Self::MatvecIq4XsT4),
            GgmlType::Iq3S => Some(Self::MatvecIq3ST4),
            GgmlType::Mxfp4 => Some(Self::MatvecMxfp4T4),
            _ => None,
        }
    }

    /// Emit the universal Vulkan 1.1 SPIR-V 1.3 binary words for this kernel (no subgroup extension required).
    pub fn emit_spirv(self) -> Vec<u32> {
        self.emit_spirv_with_subgroups(false)
    }

    /// Emit the spec-compliant SPIR-V 1.3 binary words for this kernel, selecting either
    /// Path A (`use_subgroups == true`, SPIR-V 1.3 `OpGroupNonUniformFAdd` + unrolled cross-subgroup sum)
    /// or Path B (`use_subgroups == false`, static unrolled `32..1` workgroup reduction).
    pub fn emit_spirv_with_subgroups(self, use_subgroups: bool) -> Vec<u32> {
        match self {
            Self::SiluMulF32 => spirv::emit_silu_mul_f32_spirv(),
            Self::AddF32 => spirv::emit_add_f32_spirv(),
            Self::RmsNormF32 => spirv::emit_rmsnorm_f32_spirv_opt(use_subgroups),
            Self::MatvecF32 => spirv::emit_matvec_f32_spirv_opt(use_subgroups, 1),
            Self::MatvecQ8_0 => spirv::emit_matvec_q8_0_spirv_opt(use_subgroups, 1),
            Self::MatvecQ4_0 => spirv::emit_matvec_q4_0_spirv_opt(use_subgroups, 1),
            Self::MatvecQ4K => spirv::emit_matvec_q4_k_spirv_opt(use_subgroups, 1),
            Self::MatvecQ5K => spirv::emit_matvec_q5_k_spirv_opt(use_subgroups, 1),
            Self::MatvecQ6K => spirv::emit_matvec_q6_k_spirv_opt(use_subgroups, 1),
            Self::MatvecIq4Xs => spirv::emit_matvec_iq4_xs_spirv_opt(use_subgroups, 1),
            Self::MatvecIq3S => spirv::emit_matvec_iq3_s_spirv_opt(use_subgroups, 1),
            Self::MatvecF32T4 => spirv::emit_matvec_f32_spirv_opt(use_subgroups, 4),
            Self::MatvecQ8_0T4 => spirv::emit_matvec_q8_0_spirv_opt(use_subgroups, 4),
            Self::MatvecQ4_0T4 => spirv::emit_matvec_q4_0_spirv_opt(use_subgroups, 4),
            Self::MatvecQ4KT4 => spirv::emit_matvec_q4_k_spirv_opt(use_subgroups, 4),
            Self::MatvecQ5KT4 => spirv::emit_matvec_q5_k_spirv_opt(use_subgroups, 4),
            Self::MatvecQ6KT4 => spirv::emit_matvec_q6_k_spirv_opt(use_subgroups, 4),
            Self::MatvecIq4XsT4 => spirv::emit_matvec_iq4_xs_spirv_opt(use_subgroups, 4),
            Self::MatvecIq3ST4 => spirv::emit_matvec_iq3_s_spirv_opt(use_subgroups, 4),
            Self::MatvecMxfp4 => spirv::emit_matvec_mxfp4_spirv_opt(use_subgroups, 1),
            Self::MatvecMxfp4T4 => spirv::emit_matvec_mxfp4_spirv_opt(use_subgroups, 4),
            Self::KvDotQ2_0Lloyd => spirv::emit_kv_dot_q2_0_lloyd_spirv(),
            Self::GegluMulF32 => spirv::emit_geglu_mul_f32_spirv(),
            Self::LogitSoftcapF32 => spirv::emit_logit_softcap_f32_spirv(),
            Self::MatvecQ8_0R4 => spirv::emit_matvec_q8_0_r4_spirv_opt(use_subgroups),
            Self::MatvecQ4_0R4 => spirv::emit_matvec_q4_0_r4_spirv_opt(use_subgroups),
            Self::Gemma3QkNormRopeKvWriteF16 => {
                spirv::emit_gemma3_qk_norm_rope_kv_write_f16_spirv()
            }
            Self::Gemma3FlashAttnDecodeF16 => {
                spirv::emit_gemma3_flash_attn_decode_f16_spirv_opt(use_subgroups)
            }
            Self::Gemma3QkNormRopeKvWriteCompressed => {
                spirv::emit_gemma3_qk_norm_rope_kv_write_compressed_spirv()
            }
            Self::Gemma3FlashAttnDecodeCompressed => {
                spirv::emit_gemma3_flash_attn_decode_compressed_spirv_opt(use_subgroups)
            }
            Self::ArgmaxF32Part1 => spirv::emit_argmax_f32_part1_spirv(),
            Self::ArgmaxF32Part2 => spirv::emit_argmax_f32_part2_spirv(),
        }
    }

    /// Quantization block geometry `(elements_per_block, bytes_per_block)` for
    /// matrix-vector / dot-product kernels, or `None` for elementwise vector kernels.
    pub const fn block_geometry(self) -> Option<(usize, usize)> {
        match self {
            Self::MatvecF32 => Some((1, 4)),
            Self::MatvecQ8_0 => Some((32, 34)),
            Self::MatvecQ4_0 => Some((32, 18)),
            Self::MatvecQ4K => Some((256, 144)),
            Self::MatvecQ5K => Some((256, 176)),
            Self::MatvecQ6K => Some((256, 210)),
            Self::MatvecIq4Xs => Some((256, 136)),
            Self::MatvecIq3S => Some((256, 110)),
            Self::MatvecMxfp4 => Some((32, 17)),
            Self::KvDotQ2_0Lloyd => Some((64, 18)),
            _ => None,
        }
    }
}

/// Validate a storage-buffer byte length against 4-byte SSBO padding,
/// `nonCoherentAtomSize` rounding, `u64` overflow, and `limits.maxStorageBufferRange`.
pub(crate) fn validate_storage_buffer_bytes(
    byte_len: usize,
    max_storage_buffer_range: u32,
    non_coherent_atom: u64,
    label: &str,
) -> Result<u64> {
    ensure!(
        byte_len > 0,
        "{label}: storage buffer byte size must be > 0"
    );
    let raw = u64::try_from(byte_len)
        .map_err(|_| anyhow::anyhow!("{label}: byte size {byte_len} overflows u64"))?;
    let padded = raw
        .max(4)
        .checked_add(3)
        .map(|v| v & !3)
        .ok_or_else(|| anyhow::anyhow!("{label}: 4-byte padded buffer size overflows u64"))?;
    let atom = non_coherent_atom.max(1);
    let _atom_rounded = padded
        .checked_add(atom - 1)
        .and_then(|v| (v / atom).checked_mul(atom))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "{label}: nonCoherentAtomSize ({atom}) aligned allocation overflows u64"
            )
        })?;
    if max_storage_buffer_range > 0 {
        let limit = u64::from(max_storage_buffer_range);
        ensure!(
            raw <= limit && padded <= limit,
            "{label}: storage buffer size ({raw} B, padded {padded} B) exceeds device maxStorageBufferRange ({limit} B)"
        );
    }
    Ok(padded)
}

/// Validate elementwise 3-buffer `f32` tensor geometry before touching GPU memory.
pub(crate) fn validate_elementwise_f32_geometry(
    op: &str,
    a_len: usize,
    b_len: usize,
    out_len: usize,
    max_storage_buffer_range: u32,
    non_coherent_atom: u64,
) -> Result<(u32, u32)> {
    ensure!(
        a_len > 0 && b_len > 0 && out_len > 0,
        "{op}: tensor slice lengths must be > 0 (got a={a_len}, b={b_len}, out={out_len})"
    );
    ensure!(
        a_len == b_len && a_len == out_len,
        "{op}: slice length mismatch (a={a_len}, b={b_len}, out={out_len})"
    );
    let n_u32 = u32::try_from(a_len)
        .map_err(|_| anyhow::anyhow!("{op}: element count {a_len} overflows u32"))?;
    let byte_len = a_len
        .checked_mul(std::mem::size_of::<f32>())
        .ok_or_else(|| anyhow::anyhow!("{op}: f32 byte size overflows usize"))?;
    validate_storage_buffer_bytes(byte_len, max_storage_buffer_range, non_coherent_atom, op)?;
    let groups_x = n_u32.div_ceil(spirv::LOCAL_SIZE_X);
    ensure!(groups_x > 0, "{op}: workgroup count must be > 0");
    Ok((n_u32, groups_x))
}

/// Validate `rmsnorm_f32` tensor geometry and `eps` finite/non-negative domain before GPU touch.
pub(crate) fn validate_rmsnorm_f32_geometry(
    x_len: usize,
    weight_len: usize,
    eps: f32,
    out_len: usize,
    max_storage_buffer_range: u32,
    non_coherent_atom: u64,
) -> Result<u32> {
    ensure!(
        eps.is_finite() && eps >= 0.0,
        "rmsnorm_f32: eps must be finite and >= 0.0 (got {eps})"
    );
    let (n_u32, _) = validate_elementwise_f32_geometry(
        "rmsnorm_f32",
        x_len,
        weight_len,
        out_len,
        max_storage_buffer_range,
        non_coherent_atom,
    )?;
    Ok(n_u32)
}

/// Validate matrix-vector / quantized block tensor geometry (`rows > 0`, `cols > 0`,
/// block alignment, `checked_mul`/`checked_add`, exact byte-slice match, 32-bit SPIR-V
/// index bounds, and `maxStorageBufferRange`) before allocating or copying GPU buffers.
pub(crate) fn validate_matvec_geometry(
    kind: VulkanKernelKind,
    weights_byte_len: usize,
    in_cols: usize,
    out_rows: usize,
    weight_byte_offset: usize,
    max_storage_buffer_range: u32,
    non_coherent_atom: u64,
) -> Result<(u32, u32, u32)> {
    let (block_elems, block_bytes) = kind
        .block_geometry()
        .ok_or_else(|| anyhow::anyhow!("validate_matvec_geometry invalid for {kind:?}"))?;
    ensure!(
        out_rows > 0 && in_cols > 0,
        "matvec ({kind:?}): dimensions must be > 0 (got out_rows={out_rows}, in_cols={in_cols})"
    );
    let out_rows_u32 = u32::try_from(out_rows)
        .map_err(|_| anyhow::anyhow!("matvec ({kind:?}): out_rows {out_rows} overflows u32"))?;
    let in_cols_u32 = u32::try_from(in_cols)
        .map_err(|_| anyhow::anyhow!("matvec ({kind:?}): in_cols {in_cols} overflows u32"))?;
    ensure!(
        in_cols.is_multiple_of(block_elems),
        "matvec ({kind:?}): in_cols ({in_cols}) must be a multiple of block size ({block_elems})"
    );
    let blocks_per_row = in_cols / block_elems;
    let row_bytes = blocks_per_row
        .checked_mul(block_bytes)
        .ok_or_else(|| anyhow::anyhow!("matvec ({kind:?}): row byte stride overflows usize"))?;
    let matrix_bytes = out_rows
        .checked_mul(row_bytes)
        .ok_or_else(|| anyhow::anyhow!("matvec ({kind:?}): matrix byte size overflows usize"))?;
    let required_weight_bytes = weight_byte_offset
        .checked_add(matrix_bytes)
        .ok_or_else(|| {
            anyhow::anyhow!("matvec ({kind:?}): weight offset + size overflows usize")
        })?;
    ensure!(
        weights_byte_len == required_weight_bytes,
        "matvec ({kind:?}): weight slice byte length mismatch (got {weights_byte_len} B, expected exact {required_weight_bytes} B for [{out_rows}, {in_cols}] + offset {weight_byte_offset})"
    );

    let push_offset = if kind == VulkanKernelKind::MatvecF32 {
        ensure!(
            weight_byte_offset.is_multiple_of(std::mem::size_of::<f32>()),
            "matvec (MatvecF32): weight_byte_offset ({weight_byte_offset}) must be 4-byte aligned"
        );
        let word_offset = weight_byte_offset / std::mem::size_of::<f32>();
        let matrix_elems = out_rows
            .checked_mul(in_cols)
            .ok_or_else(|| anyhow::anyhow!("matvec (MatvecF32): element count overflows usize"))?;
        let total_words = word_offset
            .checked_add(matrix_elems)
            .ok_or_else(|| anyhow::anyhow!("matvec (MatvecF32): word span overflows usize"))?;
        let _ = u32::try_from(total_words).map_err(|_| {
            anyhow::anyhow!(
                "matvec (MatvecF32): 32-bit SPIR-V word index overflows u32 ({total_words} words)"
            )
        })?;
        u32::try_from(word_offset).map_err(|_| {
            anyhow::anyhow!("matvec (MatvecF32): word_offset {word_offset} overflows u32")
        })?
    } else {
        let _ = u32::try_from(required_weight_bytes).map_err(|_| {
            anyhow::anyhow!(
                "matvec ({kind:?}): 32-bit SPIR-V weight byte offset overflows u32 ({required_weight_bytes} B)"
            )
        })?;
        u32::try_from(weight_byte_offset).map_err(|_| {
            anyhow::anyhow!(
                "matvec ({kind:?}): weight_byte_offset {weight_byte_offset} overflows u32"
            )
        })?
    };

    let x_bytes = in_cols
        .checked_mul(std::mem::size_of::<f32>())
        .ok_or_else(|| {
            anyhow::anyhow!("matvec ({kind:?}): input vector byte size overflows usize")
        })?;
    let out_bytes = out_rows
        .checked_mul(std::mem::size_of::<f32>())
        .ok_or_else(|| {
            anyhow::anyhow!("matvec ({kind:?}): output vector byte size overflows usize")
        })?;

    validate_storage_buffer_bytes(
        weights_byte_len,
        max_storage_buffer_range,
        non_coherent_atom,
        "matvec weights",
    )?;
    validate_storage_buffer_bytes(
        x_bytes,
        max_storage_buffer_range,
        non_coherent_atom,
        "matvec input x",
    )?;
    validate_storage_buffer_bytes(
        out_bytes,
        max_storage_buffer_range,
        non_coherent_atom,
        "matvec output",
    )?;

    Ok((out_rows_u32, in_cols_u32, push_offset))
}

// ===========================================================================
// Pure-Rust SPIR-V 1.3 Binary Assembler & Structural Validator
// ===========================================================================

/// Pure-Rust SPIR-V 1.3 binary compute shader assembler and validator (zero external compilers).
pub mod spirv {
    use anyhow::{bail, ensure, Result};
    use std::collections::HashMap;

    /// Official Khronos SPIR-V magic number.
    pub const SPIRV_MAGIC: u32 = 0x0723_0203;
    /// SPIR-V version 1.3 (guaranteed core in Vulkan 1.1+).
    pub const SPIRV_VERSION_1_3: u32 = 0x0001_0300;
    /// Workgroup size X shared by all Selfware Vulkan compute kernels.
    pub const LOCAL_SIZE_X: u32 = 64;

    // SPIR-V opcodes (Khronos SPIR-V 1.3 unified spec)
    const OP_EXT_INST_IMPORT: u16 = 11;
    const OP_EXT_INST: u16 = 12;
    const OP_MEMORY_MODEL: u16 = 14;
    const OP_ENTRY_POINT: u16 = 15;
    const OP_EXECUTION_MODE: u16 = 16;
    const OP_CAPABILITY: u16 = 17;
    const OP_TYPE_VOID: u16 = 19;
    const OP_TYPE_BOOL: u16 = 20;
    const OP_TYPE_INT: u16 = 21;
    const OP_TYPE_FLOAT: u16 = 22;
    const OP_TYPE_VECTOR: u16 = 23;
    const OP_TYPE_ARRAY: u16 = 28;
    const OP_TYPE_RUNTIME_ARRAY: u16 = 29;
    const OP_TYPE_STRUCT: u16 = 30;
    const OP_TYPE_POINTER: u16 = 32;
    const OP_TYPE_FUNCTION: u16 = 33;
    const OP_CONSTANT: u16 = 43;
    const OP_CONSTANT_COMPOSITE: u16 = 44;
    const OP_FUNCTION: u16 = 54;
    const OP_FUNCTION_END: u16 = 56;
    const OP_VARIABLE: u16 = 59;
    const OP_LOAD: u16 = 61;
    const OP_STORE: u16 = 62;
    const OP_ACCESS_CHAIN: u16 = 65;
    const OP_DECORATE: u16 = 71;
    const OP_MEMBER_DECORATE: u16 = 72;
    const OP_COMPOSITE_CONSTRUCT: u16 = 80;
    const OP_COMPOSITE_EXTRACT: u16 = 81;
    const OP_CONVERT_FTOU: u16 = 109;
    const OP_CONVERT_STOF: u16 = 111;
    const OP_CONVERT_UTOF: u16 = 112;
    const OP_BITCAST: u16 = 124;
    const OP_FNEGATE: u16 = 127;
    const OP_IADD: u16 = 128;
    const OP_FADD: u16 = 129;
    const OP_ISUB: u16 = 130;
    const OP_FSUB: u16 = 131;
    const OP_IMUL: u16 = 132;
    const OP_FMUL: u16 = 133;
    const OP_UDIV: u16 = 134;
    const OP_FDIV: u16 = 136;
    const OP_UMOD: u16 = 137;
    const OP_LOGICAL_OR: u16 = 166;
    const OP_LOGICAL_AND: u16 = 167;
    const OP_SELECT: u16 = 169;
    const OP_IEQUAL: u16 = 170;
    const OP_INOT_EQUAL: u16 = 171;
    const OP_UGREATER_THAN_EQUAL: u16 = 175;
    const OP_ULESS_THAN: u16 = 177;
    const OP_FORD_EQUAL: u16 = 180;
    const OP_FORD_GREATER_THAN: u16 = 186;
    const OP_FORD_GREATER_THAN_EQUAL: u16 = 190;
    const OP_SHIFT_RIGHT_LOGICAL: u16 = 194;
    const OP_SHIFT_LEFT_LOGICAL: u16 = 196;
    const OP_BITWISE_OR: u16 = 197;
    const OP_BITWISE_XOR: u16 = 198;
    const OP_BITWISE_AND: u16 = 199;
    /// Forbidden opcode: Qualcomm Adreno 840 `qglc` miscompiles `OpBitFieldSExtract`.
    const OP_BITFIELD_SEXTRACT_FORBIDDEN: u16 = 202;
    const OP_CONTROL_BARRIER: u16 = 224;
    const OP_LOOP_MERGE: u16 = 246;
    const OP_SELECTION_MERGE: u16 = 247;
    const OP_LABEL: u16 = 248;
    const OP_BRANCH: u16 = 249;
    const OP_BRANCH_CONDITIONAL: u16 = 250;
    const OP_RETURN: u16 = 253;
    const OP_GROUP_NON_UNIFORM_FADD: u16 = 350;

    // SPIR-V enums
    const CAP_SHADER: u32 = 1;
    const CAP_GROUP_NON_UNIFORM: u32 = 61;
    const CAP_GROUP_NON_UNIFORM_ARITHMETIC: u32 = 63;
    const ADDR_LOGICAL: u32 = 0;
    const MEM_GLSL450: u32 = 1;
    const EXEC_MODEL_GLCOMPUTE: u32 = 5;
    const EXEC_MODE_LOCAL_SIZE: u32 = 17;

    const SC_INPUT: u32 = 1;
    const SC_WORKGROUP: u32 = 4;
    const SC_FUNCTION: u32 = 7;
    const SC_PUSH_CONSTANT: u32 = 9;
    const SC_STORAGE_BUFFER: u32 = 12;

    const DEC_BLOCK: u32 = 2;
    const DEC_ARRAY_STRIDE: u32 = 6;
    const DEC_BUILTIN: u32 = 11;
    const DEC_BINDING: u32 = 33;
    const DEC_DESCRIPTOR_SET: u32 = 34;
    const DEC_OFFSET: u32 = 35;

    const BUILTIN_WORKGROUP_ID: u32 = 26;
    const BUILTIN_LOCAL_INVOCATION_ID: u32 = 27;
    const BUILTIN_GLOBAL_INVOCATION_ID: u32 = 28;
    const BUILTIN_NUM_SUBGROUPS: u32 = 38;
    const BUILTIN_SUBGROUP_ID: u32 = 40;
    const BUILTIN_SUBGROUP_LOCAL_INVOCATION_ID: u32 = 41;

    // GLSL.std.450 instruction numbers
    const GLSL_FABS: u32 = 4;
    const GLSL_SIN: u32 = 13;
    const GLSL_COS: u32 = 14;
    const GLSL_TANH: u32 = 21;
    const GLSL_EXP: u32 = 27;
    const GLSL_SQRT: u32 = 31;
    const GLSL_INVERSE_SQRT: u32 = 32;
    const GLSL_FMAX: u32 = 40;
    const GLSL_FCLAMP: u32 = 43;
    const GLSL_PACK_HALF_2X16: u32 = 58;
    const GLSL_UNPACK_HALF_2X16: u32 = 62;

    // Memory/Execution scope, semantics, and subgroup operation enums
    const SCOPE_WORKGROUP: u32 = 2;
    const SCOPE_SUBGROUP: u32 = 3;
    const GROUP_OP_REDUCE: u32 = 0;
    const SEM_ACQ_REL_WORKGROUP: u32 = 0x108; // AcquireRelease (0x8) | WorkgroupMemory (0x100)

    /// Structural summary returned by [`validate_spirv_binary`].
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct SpirvValidationSummary {
        /// Total number of 32-bit words in the module.
        pub word_count: usize,
        /// Total decoded instructions (excluding the 5-word header).
        pub instruction_count: usize,
        /// Declared SSA ID bound from header word 3.
        pub id_bound: u32,
        /// Number of `OpEntryPoint` declarations found.
        pub entry_points: usize,
        /// Number of `OpFunction` definitions found.
        pub functions: usize,
    }

    /// Validate that `words` is a structurally well-formed SPIR-V 1.3 binary obeying
    /// Khronos section ordering, word framing, SSA ID bounds, and balanced functions.
    pub fn validate_spirv_binary(words: &[u32]) -> Result<SpirvValidationSummary> {
        ensure!(
            words.len() >= 5,
            "SPIR-V binary too short ({} words)",
            words.len()
        );
        ensure!(
            words[0] == SPIRV_MAGIC,
            "invalid SPIR-V magic 0x{:08x}",
            words[0]
        );
        ensure!(
            words[1] >= 0x0001_0000 && words[1] <= 0x0001_0600,
            "unsupported SPIR-V version 0x{:08x}",
            words[1]
        );
        let id_bound = words[3];
        ensure!(id_bound >= 2, "invalid SPIR-V ID bound {id_bound}");
        ensure!(words[4] == 0, "reserved header word 4 must be 0");

        let mut pos = 5usize;
        let mut instruction_count = 0usize;
        let mut entry_points = 0usize;
        let mut functions = 0usize;
        let mut in_function = false;
        let mut section_stage: u8 = 0;

        while pos < words.len() {
            let first = words[pos];
            let wc = (first >> 16) as usize;
            let op = (first & 0xFFFF) as u16;
            ensure!(
                wc >= 1 && pos + wc <= words.len(),
                "truncated SPIR-V instruction op={op} wc={wc} at word {pos}/{}",
                words.len()
            );
            ensure!(
                op != OP_BITFIELD_SEXTRACT_FORBIDDEN,
                "forbidden OpBitFieldSExtract (op=203) at word {pos}: miscompiled by Qualcomm Adreno 840 qglc"
            );
            let next_stage = match op {
                OP_CAPABILITY => 1,
                OP_EXT_INST_IMPORT => 2,
                OP_MEMORY_MODEL => 3,
                OP_ENTRY_POINT => {
                    entry_points += 1;
                    4
                }
                OP_EXECUTION_MODE => 5,
                OP_DECORATE | OP_MEMBER_DECORATE => 6,
                OP_TYPE_VOID
                | OP_TYPE_BOOL
                | OP_TYPE_INT
                | OP_TYPE_FLOAT
                | OP_TYPE_VECTOR
                | OP_TYPE_ARRAY
                | OP_TYPE_RUNTIME_ARRAY
                | OP_TYPE_STRUCT
                | OP_TYPE_POINTER
                | OP_TYPE_FUNCTION
                | OP_CONSTANT
                | OP_CONSTANT_COMPOSITE => 7,
                OP_VARIABLE if !in_function => 7,
                OP_FUNCTION => {
                    ensure!(!in_function, "nested OpFunction at word {pos}");
                    in_function = true;
                    functions += 1;
                    8
                }
                OP_FUNCTION_END => {
                    ensure!(in_function, "unmatched OpFunctionEnd at word {pos}");
                    in_function = false;
                    8
                }
                _ => {
                    ensure!(
                        in_function,
                        "instruction op={op} appeared outside function body at word {pos}"
                    );
                    8
                }
            };
            if next_stage < section_stage {
                bail!(
                    "SPIR-V section ordering violation at word {pos}: op={op} (stage {next_stage} < {section_stage})"
                );
            }
            section_stage = next_stage;

            // Verify result IDs stay strictly below id_bound for typed/SSA result instructions.
            let result_id_slot = match op {
                OP_EXT_INST_IMPORT
                | OP_TYPE_VOID
                | OP_TYPE_BOOL
                | OP_TYPE_INT
                | OP_TYPE_FLOAT
                | OP_TYPE_VECTOR
                | OP_TYPE_ARRAY
                | OP_TYPE_RUNTIME_ARRAY
                | OP_TYPE_STRUCT
                | OP_TYPE_POINTER
                | OP_TYPE_FUNCTION
                | OP_LABEL => Some(1),
                OP_EXT_INST
                | OP_CONSTANT
                | OP_CONSTANT_COMPOSITE
                | OP_FUNCTION
                | OP_VARIABLE
                | OP_LOAD
                | OP_ACCESS_CHAIN
                | OP_COMPOSITE_CONSTRUCT
                | OP_COMPOSITE_EXTRACT
                | OP_CONVERT_FTOU
                | OP_CONVERT_STOF
                | OP_CONVERT_UTOF
                | OP_BITCAST
                | OP_FNEGATE
                | OP_IADD
                | OP_FADD
                | OP_ISUB
                | OP_FSUB
                | OP_IMUL
                | OP_FMUL
                | OP_UDIV
                | OP_FDIV
                | OP_UMOD
                | OP_LOGICAL_OR
                | OP_LOGICAL_AND
                | OP_SELECT
                | OP_IEQUAL
                | OP_INOT_EQUAL
                | OP_UGREATER_THAN_EQUAL
                | OP_ULESS_THAN
                | OP_FORD_EQUAL
                | OP_FORD_GREATER_THAN
                | OP_FORD_GREATER_THAN_EQUAL
                | OP_SHIFT_RIGHT_LOGICAL
                | OP_SHIFT_LEFT_LOGICAL
                | OP_BITWISE_OR
                | OP_BITWISE_AND
                | OP_BITWISE_XOR
                | OP_GROUP_NON_UNIFORM_FADD => Some(2),
                _ => None,
            };
            if let Some(slot) = result_id_slot {
                ensure!(wc > slot, "instruction op={op} missing result_id");
                let rid = words[pos + slot];
                ensure!(
                    rid > 0 && rid < id_bound,
                    "result_id {rid} out of bounds (1..{id_bound}) for op={op}"
                );
            }

            pos += wc;
            instruction_count += 1;
        }

        ensure!(!in_function, "unterminated OpFunction in SPIR-V module");
        ensure!(entry_points >= 1, "SPIR-V module missing OpEntryPoint");
        ensure!(functions >= 1, "SPIR-V module missing OpFunction");

        Ok(SpirvValidationSummary {
            word_count: words.len(),
            instruction_count,
            id_bound,
            entry_points,
            functions,
        })
    }

    /// Subgroup built-in variable and scope IDs declared when `use_subgroups == true`.
    #[derive(Clone, Copy)]
    struct SubgroupVars {
        num_sg_var: u32,
        sg_id_var: u32,
        sg_lid_var: u32,
        scope_sg: u32,
    }

    /// Minimal spec-ordered SPIR-V 1.3 binary builder.
    struct SpirvBuilder {
        next_id: u32,
        capabilities: Vec<u32>,
        ext_imports: Vec<u32>,
        memory_model: Vec<u32>,
        entry_points: Vec<u32>,
        exec_modes: Vec<u32>,
        annotations: Vec<u32>,
        types_globals: Vec<u32>,
        body: Vec<u32>,
        u32_consts: HashMap<(u32, u32), u32>,
        i32_consts: HashMap<(u32, i32), u32>,
        f32_consts: HashMap<(u32, u32), u32>,
    }

    impl SpirvBuilder {
        fn new() -> Self {
            let mut b = Self {
                next_id: 1,
                capabilities: Vec::new(),
                ext_imports: Vec::new(),
                memory_model: Vec::new(),
                entry_points: Vec::new(),
                exec_modes: Vec::new(),
                annotations: Vec::new(),
                types_globals: Vec::new(),
                body: Vec::new(),
                u32_consts: HashMap::new(),
                i32_consts: HashMap::new(),
                f32_consts: HashMap::new(),
            };
            push_inst(&mut b.capabilities, OP_CAPABILITY, &[CAP_SHADER]);
            push_inst(
                &mut b.memory_model,
                OP_MEMORY_MODEL,
                &[ADDR_LOGICAL, MEM_GLSL450],
            );
            b
        }

        fn id(&mut self) -> u32 {
            let id = self.next_id;
            self.next_id += 1;
            id
        }

        fn import_glsl450(&mut self) -> u32 {
            let id = self.id();
            let mut ops = vec![id];
            ops.extend_from_slice(&encode_spirv_string("GLSL.std.450"));
            push_inst(&mut self.ext_imports, OP_EXT_INST_IMPORT, &ops);
            id
        }

        fn entry_point(&mut self, main_fn: u32, interfaces: &[u32]) {
            let mut ops = vec![EXEC_MODEL_GLCOMPUTE, main_fn];
            ops.extend_from_slice(&encode_spirv_string("main"));
            ops.extend_from_slice(interfaces);
            push_inst(&mut self.entry_points, OP_ENTRY_POINT, &ops);
            push_inst(
                &mut self.exec_modes,
                OP_EXECUTION_MODE,
                &[main_fn, EXEC_MODE_LOCAL_SIZE, LOCAL_SIZE_X, 1, 1],
            );
        }

        fn decorate(&mut self, target: u32, dec: u32, extra: &[u32]) {
            let mut ops = vec![target, dec];
            ops.extend_from_slice(extra);
            push_inst(&mut self.annotations, OP_DECORATE, &ops);
        }

        fn member_decorate(&mut self, struct_ty: u32, member: u32, dec: u32, extra: &[u32]) {
            let mut ops = vec![struct_ty, member, dec];
            ops.extend_from_slice(extra);
            push_inst(&mut self.annotations, OP_MEMBER_DECORATE, &ops);
        }

        fn type_void(&mut self) -> u32 {
            let id = self.id();
            push_inst(&mut self.types_globals, OP_TYPE_VOID, &[id]);
            id
        }

        fn type_bool(&mut self) -> u32 {
            let id = self.id();
            push_inst(&mut self.types_globals, OP_TYPE_BOOL, &[id]);
            id
        }

        fn type_int(&mut self, width: u32, signed: u32) -> u32 {
            let id = self.id();
            push_inst(&mut self.types_globals, OP_TYPE_INT, &[id, width, signed]);
            id
        }

        fn type_float(&mut self, width: u32) -> u32 {
            let id = self.id();
            push_inst(&mut self.types_globals, OP_TYPE_FLOAT, &[id, width]);
            id
        }

        fn type_vec(&mut self, elem_ty: u32, count: u32) -> u32 {
            let id = self.id();
            push_inst(
                &mut self.types_globals,
                OP_TYPE_VECTOR,
                &[id, elem_ty, count],
            );
            id
        }

        fn type_array(&mut self, elem_ty: u32, len_const: u32) -> u32 {
            let id = self.id();
            push_inst(
                &mut self.types_globals,
                OP_TYPE_ARRAY,
                &[id, elem_ty, len_const],
            );
            id
        }

        fn type_runtime_array(&mut self, elem_ty: u32, stride: u32) -> u32 {
            let id = self.id();
            push_inst(
                &mut self.types_globals,
                OP_TYPE_RUNTIME_ARRAY,
                &[id, elem_ty],
            );
            self.decorate(id, DEC_ARRAY_STRIDE, &[stride]);
            id
        }

        fn type_struct(&mut self, members: &[u32], offsets: &[u32], block: bool) -> u32 {
            let id = self.id();
            let mut ops = vec![id];
            ops.extend_from_slice(members);
            push_inst(&mut self.types_globals, OP_TYPE_STRUCT, &ops);
            if block {
                self.decorate(id, DEC_BLOCK, &[]);
            }
            for (idx, &off) in offsets.iter().enumerate() {
                self.member_decorate(id, idx as u32, DEC_OFFSET, &[off]);
            }
            id
        }

        fn type_ptr(&mut self, sc: u32, ty: u32) -> u32 {
            let id = self.id();
            push_inst(&mut self.types_globals, OP_TYPE_POINTER, &[id, sc, ty]);
            id
        }

        fn type_fn(&mut self, ret: u32) -> u32 {
            let id = self.id();
            push_inst(&mut self.types_globals, OP_TYPE_FUNCTION, &[id, ret]);
            id
        }

        fn const_u32(&mut self, u32_ty: u32, val: u32) -> u32 {
            if let Some(&id) = self.u32_consts.get(&(u32_ty, val)) {
                return id;
            }
            let id = self.id();
            push_inst(&mut self.types_globals, OP_CONSTANT, &[u32_ty, id, val]);
            self.u32_consts.insert((u32_ty, val), id);
            id
        }

        fn const_i32(&mut self, i32_ty: u32, val: i32) -> u32 {
            if let Some(&id) = self.i32_consts.get(&(i32_ty, val)) {
                return id;
            }
            let id = self.id();
            push_inst(
                &mut self.types_globals,
                OP_CONSTANT,
                &[i32_ty, id, val as u32],
            );
            self.i32_consts.insert((i32_ty, val), id);
            id
        }

        fn const_f32(&mut self, f32_ty: u32, val: f32) -> u32 {
            let bits = val.to_bits();
            if let Some(&id) = self.f32_consts.get(&(f32_ty, bits)) {
                return id;
            }
            let id = self.id();
            push_inst(&mut self.types_globals, OP_CONSTANT, &[f32_ty, id, bits]);
            self.f32_consts.insert((f32_ty, bits), id);
            id
        }

        fn const_composite(&mut self, ty: u32, constituents: &[u32]) -> u32 {
            let id = self.id();
            let mut ops = Vec::with_capacity(2 + constituents.len());
            ops.push(ty);
            ops.push(id);
            ops.extend_from_slice(constituents);
            push_inst(&mut self.types_globals, OP_CONSTANT_COMPOSITE, &ops);
            id
        }

        fn add_subgroup_vars(&mut self, u32_ty: u32) -> SubgroupVars {
            push_inst(
                &mut self.capabilities,
                OP_CAPABILITY,
                &[CAP_GROUP_NON_UNIFORM],
            );
            push_inst(
                &mut self.capabilities,
                OP_CAPABILITY,
                &[CAP_GROUP_NON_UNIFORM_ARITHMETIC],
            );
            let ptr_u32_in = self.type_ptr(SC_INPUT, u32_ty);
            let num_sg_var = self.global_var(ptr_u32_in, SC_INPUT);
            self.decorate(num_sg_var, DEC_BUILTIN, &[BUILTIN_NUM_SUBGROUPS]);
            let sg_id_var = self.global_var(ptr_u32_in, SC_INPUT);
            self.decorate(sg_id_var, DEC_BUILTIN, &[BUILTIN_SUBGROUP_ID]);
            let sg_lid_var = self.global_var(ptr_u32_in, SC_INPUT);
            self.decorate(
                sg_lid_var,
                DEC_BUILTIN,
                &[BUILTIN_SUBGROUP_LOCAL_INVOCATION_ID],
            );
            let scope_sg = self.const_u32(u32_ty, SCOPE_SUBGROUP);
            SubgroupVars {
                num_sg_var,
                sg_id_var,
                sg_lid_var,
                scope_sg,
            }
        }

        fn global_var(&mut self, ptr_ty: u32, sc: u32) -> u32 {
            let id = self.id();
            push_inst(&mut self.types_globals, OP_VARIABLE, &[ptr_ty, id, sc]);
            id
        }

        fn ssbo_binding(&mut self, elem_ty: u32, binding: u32) -> (u32, u32) {
            let rarr = self.type_runtime_array(elem_ty, 4);
            let st = self.type_struct(&[rarr], &[0], true);
            let ptr_st = self.type_ptr(SC_STORAGE_BUFFER, st);
            let ptr_elem = self.type_ptr(SC_STORAGE_BUFFER, elem_ty);
            let var = self.global_var(ptr_st, SC_STORAGE_BUFFER);
            self.decorate(var, DEC_DESCRIPTOR_SET, &[0]);
            self.decorate(var, DEC_BINDING, &[binding]);
            (var, ptr_elem)
        }

        fn push_constant_u32s(&mut self, u32_ty: u32, count: usize) -> (u32, u32) {
            let members = vec![u32_ty; count];
            let offsets: Vec<u32> = (0..count).map(|i| (i * 4) as u32).collect();
            let st = self.type_struct(&members, &offsets, true);
            let ptr_st = self.type_ptr(SC_PUSH_CONSTANT, st);
            let ptr_u32 = self.type_ptr(SC_PUSH_CONSTANT, u32_ty);
            let var = self.global_var(ptr_st, SC_PUSH_CONSTANT);
            (var, ptr_u32)
        }

        fn builtin_uvec3(&mut self, uvec3_ty: u32, builtin: u32) -> u32 {
            let ptr = self.type_ptr(SC_INPUT, uvec3_ty);
            let var = self.global_var(ptr, SC_INPUT);
            self.decorate(var, DEC_BUILTIN, &[builtin]);
            var
        }

        fn begin_main(&mut self, void_ty: u32, fn_ty: u32) -> u32 {
            let main_id = self.id();
            push_inst(&mut self.body, OP_FUNCTION, &[void_ty, main_id, 0, fn_ty]);
            let entry_lbl = self.id();
            push_inst(&mut self.body, OP_LABEL, &[entry_lbl]);
            main_id
        }

        fn local_var(&mut self, ptr_fn_ty: u32) -> u32 {
            let id = self.id();
            push_inst(&mut self.body, OP_VARIABLE, &[ptr_fn_ty, id, SC_FUNCTION]);
            id
        }

        fn label(&mut self, lbl: u32) {
            push_inst(&mut self.body, OP_LABEL, &[lbl]);
        }

        fn load(&mut self, ty: u32, ptr: u32) -> u32 {
            let id = self.id();
            push_inst(&mut self.body, OP_LOAD, &[ty, id, ptr]);
            id
        }

        fn store(&mut self, ptr: u32, val: u32) {
            push_inst(&mut self.body, OP_STORE, &[ptr, val]);
        }

        fn access_chain(&mut self, ptr_ty: u32, base: u32, indices: &[u32]) -> u32 {
            let id = self.id();
            let mut ops = vec![ptr_ty, id, base];
            ops.extend_from_slice(indices);
            push_inst(&mut self.body, OP_ACCESS_CHAIN, &ops);
            id
        }

        fn composite_construct(&mut self, ty: u32, constituents: &[u32]) -> u32 {
            let id = self.id();
            let mut ops = Vec::with_capacity(2 + constituents.len());
            ops.push(ty);
            ops.push(id);
            ops.extend_from_slice(constituents);
            push_inst(&mut self.body, OP_COMPOSITE_CONSTRUCT, &ops);
            id
        }

        fn extract(&mut self, ty: u32, composite: u32, idx: u32) -> u32 {
            let id = self.id();
            push_inst(
                &mut self.body,
                OP_COMPOSITE_EXTRACT,
                &[ty, id, composite, idx],
            );
            id
        }

        fn op2(&mut self, opcode: u16, ty: u32, a: u32, b: u32) -> u32 {
            let id = self.id();
            push_inst(&mut self.body, opcode, &[ty, id, a, b]);
            id
        }

        fn op1(&mut self, opcode: u16, ty: u32, a: u32) -> u32 {
            let id = self.id();
            push_inst(&mut self.body, opcode, &[ty, id, a]);
            id
        }

        fn subgroup_fadd_reduce(&mut self, f32_ty: u32, scope_sg: u32, val: u32) -> u32 {
            let id = self.id();
            push_inst(
                &mut self.body,
                OP_GROUP_NON_UNIFORM_FADD,
                &[f32_ty, id, scope_sg, GROUP_OP_REDUCE, val],
            );
            id
        }

        fn select(&mut self, ty: u32, cond: u32, t_val: u32, f_val: u32) -> u32 {
            let id = self.id();
            push_inst(&mut self.body, OP_SELECT, &[ty, id, cond, t_val, f_val]);
            id
        }

        fn glsl(&mut self, glsl_id: u32, ext_op: u32, ty: u32, args: &[u32]) -> u32 {
            let id = self.id();
            let mut ops = vec![ty, id, glsl_id, ext_op];
            ops.extend_from_slice(args);
            push_inst(&mut self.body, OP_EXT_INST, &ops);
            id
        }

        fn barrier_workgroup(&mut self, scope_wg: u32, sem: u32) {
            push_inst(
                &mut self.body,
                OP_CONTROL_BARRIER,
                &[scope_wg, scope_wg, sem],
            );
        }

        fn control_barrier(&mut self, exec_scope: u32, mem_scope: u32, sem: u32) {
            push_inst(
                &mut self.body,
                OP_CONTROL_BARRIER,
                &[exec_scope, mem_scope, sem],
            );
        }

        fn selection_merge(&mut self, merge_lbl: u32) {
            push_inst(&mut self.body, OP_SELECTION_MERGE, &[merge_lbl, 0]);
        }

        fn loop_merge(&mut self, merge_lbl: u32, cont_lbl: u32) {
            push_inst(&mut self.body, OP_LOOP_MERGE, &[merge_lbl, cont_lbl, 0]);
        }

        fn branch(&mut self, lbl: u32) {
            push_inst(&mut self.body, OP_BRANCH, &[lbl]);
        }

        fn branch_cond(&mut self, cond: u32, t_lbl: u32, f_lbl: u32) {
            push_inst(&mut self.body, OP_BRANCH_CONDITIONAL, &[cond, t_lbl, f_lbl]);
        }

        fn ret(&mut self) {
            push_inst(&mut self.body, OP_RETURN, &[]);
        }

        fn end_main(&mut self) {
            push_inst(&mut self.body, OP_RETURN, &[]);
            push_inst(&mut self.body, OP_FUNCTION_END, &[]);
        }

        fn finish(self) -> Vec<u32> {
            let mut out = Vec::with_capacity(
                5 + self.capabilities.len()
                    + self.ext_imports.len()
                    + self.memory_model.len()
                    + self.entry_points.len()
                    + self.exec_modes.len()
                    + self.annotations.len()
                    + self.types_globals.len()
                    + self.body.len(),
            );
            out.push(SPIRV_MAGIC);
            out.push(SPIRV_VERSION_1_3);
            out.push(0x5E1F_0001); // Selfware generator magic
            out.push(self.next_id);
            out.push(0);
            out.extend_from_slice(&self.capabilities);
            out.extend_from_slice(&self.ext_imports);
            out.extend_from_slice(&self.memory_model);
            out.extend_from_slice(&self.entry_points);
            out.extend_from_slice(&self.exec_modes);
            out.extend_from_slice(&self.annotations);
            out.extend_from_slice(&self.types_globals);
            out.extend_from_slice(&self.body);
            out
        }
    }

    fn push_inst(dst: &mut Vec<u32>, op: u16, operands: &[u32]) {
        let wc = (1 + operands.len()) as u32;
        dst.push((wc << 16) | (op as u32));
        dst.extend_from_slice(operands);
    }

    fn encode_spirv_string(s: &str) -> Vec<u32> {
        let mut bytes = s.as_bytes().to_vec();
        bytes.push(0);
        while !bytes.len().is_multiple_of(4) {
            bytes.push(0);
        }
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c))
            .collect()
    }

    /// Helper inside a SPIR-V shader reading a single unsigned byte at `byte_offset` from a `uint[]` SSBO.
    #[allow(clippy::too_many_arguments)]
    fn emit_load_u8(
        b: &mut SpirvBuilder,
        ssbo_var: u32,
        ptr_u32_ssbo: u32,
        u32_ty: u32,
        c0: u32,
        c2: u32,
        c3: u32,
        c8: u32,
        c255: u32,
        byte_off: u32,
    ) -> u32 {
        let word_idx = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, byte_off, c2);
        let byte_in_word = b.op2(OP_BITWISE_AND, u32_ty, byte_off, c3);
        let bit_shift = b.op2(OP_IMUL, u32_ty, byte_in_word, c8);
        let ptr = b.access_chain(ptr_u32_ssbo, ssbo_var, &[c0, word_idx]);
        let word = b.load(u32_ty, ptr);
        let shifted = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, word, bit_shift);
        b.op2(OP_BITWISE_AND, u32_ty, shifted, c255)
    }

    /// Helper reading a little-endian `u16` (e.g. IEEE-754 `f16` scale) at an arbitrary `byte_offset`
    /// from a `uint[]` SSBO and converting it to `f32` via `GLSL.std.450 UnpackHalf2x16`.
    #[allow(clippy::too_many_arguments)]
    fn emit_load_f16_as_f32(
        b: &mut SpirvBuilder,
        glsl: u32,
        ssbo_var: u32,
        ptr_u32_ssbo: u32,
        u32_ty: u32,
        f32_ty: u32,
        vec2_ty: u32,
        c0: u32,
        c1: u32,
        c2: u32,
        c3: u32,
        c8: u32,
        c255: u32,
        byte_off: u32,
    ) -> u32 {
        let b0 = emit_load_u8(
            b,
            ssbo_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            byte_off,
        );
        let off1 = b.op2(OP_IADD, u32_ty, byte_off, c1);
        let b1 = emit_load_u8(
            b,
            ssbo_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            off1,
        );
        let b1_hi = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, b1, c8);
        let h16 = b.op2(OP_BITWISE_OR, u32_ty, b0, b1_hi);
        let unpacked = b.glsl(glsl, GLSL_UNPACK_HALF_2X16, vec2_ty, &[h16]);
        b.extract(f32_ty, unpacked, 0)
    }

    /// Branchless exact sign extension of an unsigned 8-bit value (`0..=255`) to `i32` (`-128..=127`):
    /// `if val_u8 >= 128 { (val_u8 as i32) - 256 } else { val_u8 as i32 }` via `OpSelect`.
    /// Avoids both `OpBitFieldSExtract` AND `(u8 ^ 128) - 128` XOR idioms that Qualcomm Adreno 840
    /// `qglc` miscompiles into broken signed bitfield extracts on Snapdragon 8 Elite Gen 5.
    fn emit_sign_extend_u8_to_i32(
        b: &mut SpirvBuilder,
        bool_ty: u32,
        i32_ty: u32,
        c128_u: u32,
        val_u8: u32,
    ) -> u32 {
        let ci256 = b.const_i32(i32_ty, 256);
        let is_neg = b.op2(OP_UGREATER_THAN_EQUAL, bool_ty, val_u8, c128_u);
        let val_i32 = b.op1(OP_BITCAST, i32_ty, val_u8);
        let neg_i32 = b.op2(OP_ISUB, i32_ty, val_i32, ci256);
        b.select(i32_ty, is_neg, neg_i32, val_i32)
    }

    /// Emit `silu_mul_f32` compute shader:
    /// - Binding 0: `gate: float[]`, Binding 1: `up: float[]`, Binding 2: `out: float[]`
    /// - Push constant: `{ n: u32 }`
    pub fn emit_silu_mul_f32_spirv() -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let f1 = b.const_f32(f32_ty, 1.0);

        let (gate_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 0);
        let (up_var, _) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let gid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_GLOBAL_INVOCATION_ID);

        let main_fn = b.begin_main(void_ty, fn_ty);
        let gid_vec = b.load(uvec3_ty, gid_var);
        let idx = b.extract(u32_ty, gid_vec, 0);

        let pc_n_ptr = b.access_chain(ptr_u32_pc, pc_var, &[c0]);
        let n = b.load(u32_ty, pc_n_ptr);
        let in_bounds = b.op2(OP_ULESS_THAN, bool_ty, idx, n);

        let then_lbl = b.id();
        let merge_lbl = b.id();
        b.selection_merge(merge_lbl);
        b.branch_cond(in_bounds, then_lbl, merge_lbl);

        b.label(then_lbl);
        let g_ptr = b.access_chain(ptr_f32_ssbo, gate_var, &[c0, idx]);
        let u_ptr = b.access_chain(ptr_f32_ssbo, up_var, &[c0, idx]);
        let o_ptr = b.access_chain(ptr_f32_ssbo, out_var, &[c0, idx]);
        let g = b.load(f32_ty, g_ptr);
        let u = b.load(f32_ty, u_ptr);
        let neg_g = b.op1(OP_FNEGATE, f32_ty, g);
        let exp_neg_g = b.glsl(glsl, GLSL_EXP, f32_ty, &[neg_g]);
        let denom = b.op2(OP_FADD, f32_ty, f1, exp_neg_g);
        let silu = b.op2(OP_FDIV, f32_ty, g, denom);
        let prod = b.op2(OP_FMUL, f32_ty, silu, u);
        b.store(o_ptr, prod);
        b.branch(merge_lbl);

        b.label(merge_lbl);
        b.end_main();
        b.entry_point(main_fn, &[gid_var]);
        b.finish()
    }

    /// Emit `add_f32` compute shader for fused residual addition:
    /// - Binding 0: `a: float[]`, Binding 1: `b: float[]`, Binding 2: `out: float[]`
    /// - Push constants: `{ n, a_elem_off, b_elem_off, out_elem_off }`
    pub fn emit_add_f32_spirv() -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);

        let (a_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 0);
        let (b_var, _) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let gid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_GLOBAL_INVOCATION_ID);

        let main_fn = b.begin_main(void_ty, fn_ty);
        let gid_vec = b.load(uvec3_ty, gid_var);
        let idx = b.extract(u32_ty, gid_vec, 0);

        let p_n = b.access_chain(ptr_u32_pc, pc_var, &[c0]);
        let n = b.load(u32_ty, p_n);
        let p_ao = b.access_chain(ptr_u32_pc, pc_var, &[c1]);
        let a_off = b.load(u32_ty, p_ao);
        let p_bo = b.access_chain(ptr_u32_pc, pc_var, &[c2]);
        let b_off = b.load(u32_ty, p_bo);
        let p_oo = b.access_chain(ptr_u32_pc, pc_var, &[c3]);
        let o_off = b.load(u32_ty, p_oo);

        let in_bounds = b.op2(OP_ULESS_THAN, bool_ty, idx, n);
        let then_lbl = b.id();
        let merge_lbl = b.id();
        b.selection_merge(merge_lbl);
        b.branch_cond(in_bounds, then_lbl, merge_lbl);

        b.label(then_lbl);
        let ai = b.op2(OP_IADD, u32_ty, a_off, idx);
        let bi = b.op2(OP_IADD, u32_ty, b_off, idx);
        let oi = b.op2(OP_IADD, u32_ty, o_off, idx);
        let ap = b.access_chain(ptr_f32_ssbo, a_var, &[c0, ai]);
        let bp = b.access_chain(ptr_f32_ssbo, b_var, &[c0, bi]);
        let op = b.access_chain(ptr_f32_ssbo, out_var, &[c0, oi]);
        let av = b.load(f32_ty, ap);
        let bv = b.load(f32_ty, bp);
        let sum = b.op2(OP_FADD, f32_ty, av, bv);
        b.store(op, sum);
        b.branch(merge_lbl);

        b.label(merge_lbl);
        b.end_main();
        b.entry_point(main_fn, &[gid_var]);
        b.finish()
    }

    /// Static unrolled cross-subgroup sum of `shared_var[bank_off .. bank_off + num_sg]` for `num_sg >= 2`.
    /// Unrolls 2, 4, and 8 subgroups (covering Apple MoltenVK, Samsung Xclipse, PowerVR, ARM Mali-G1-Ultra,
    /// and Intel wave8 with zero loops) with a clean loop tail for `num_sg > 8` (e.g. SwiftShader wave4).
    #[allow(clippy::too_many_arguments)]
    fn emit_unrolled_shared_sum(
        b: &mut SpirvBuilder,
        shared_var: u32,
        ptr_f32_wg: u32,
        acc_var: u32,
        s_var: u32,
        num_sg: u32,
        bank_off: u32,
        bool_ty: u32,
        u32_ty: u32,
        f32_ty: u32,
    ) -> u32 {
        let c1 = b.const_u32(u32_ty, 1);
        let c4 = b.const_u32(u32_ty, 4);
        let c8 = b.const_u32(u32_ty, 8);
        let c_b0 = b.const_u32(u32_ty, bank_off);
        let c_b1 = b.const_u32(u32_ty, bank_off + 1);

        let p0 = b.access_chain(ptr_f32_wg, shared_var, &[c_b0]);
        let p1 = b.access_chain(ptr_f32_wg, shared_var, &[c_b1]);
        let v0 = b.load(f32_ty, p0);
        let v1 = b.load(f32_ty, p1);
        let s01 = b.op2(OP_FADD, f32_ty, v0, v1);
        b.store(acc_var, s01);

        // Unrolled subgroups 2..4 (ARM Mali subgroup_size = 16 -> num_sg = 4)
        let ge4 = b.op2(OP_UGREATER_THAN_EQUAL, bool_ty, num_sg, c4);
        let b4_then = b.id();
        let b4_merge = b.id();
        b.selection_merge(b4_merge);
        b.branch_cond(ge4, b4_then, b4_merge);
        b.label(b4_then);
        let c_b2 = b.const_u32(u32_ty, bank_off + 2);
        let c_b3 = b.const_u32(u32_ty, bank_off + 3);
        let p2 = b.access_chain(ptr_f32_wg, shared_var, &[c_b2]);
        let p3 = b.access_chain(ptr_f32_wg, shared_var, &[c_b3]);
        let v2 = b.load(f32_ty, p2);
        let v3 = b.load(f32_ty, p3);
        let s23 = b.op2(OP_FADD, f32_ty, v2, v3);
        let cur4 = b.load(f32_ty, acc_var);
        let s03 = b.op2(OP_FADD, f32_ty, cur4, s23);
        b.store(acc_var, s03);
        b.branch(b4_merge);
        b.label(b4_merge);

        // Unrolled subgroups 4..8 (subgroup_size = 8 -> num_sg = 8)
        let ge8 = b.op2(OP_UGREATER_THAN_EQUAL, bool_ty, num_sg, c8);
        let b8_then = b.id();
        let b8_merge = b.id();
        b.selection_merge(b8_merge);
        b.branch_cond(ge8, b8_then, b8_merge);
        b.label(b8_then);
        let mut acc8 = b.load(f32_ty, acc_var);
        for k in 4..8u32 {
            let ck = b.const_u32(u32_ty, bank_off + k);
            let pk = b.access_chain(ptr_f32_wg, shared_var, &[ck]);
            let vk = b.load(f32_ty, pk);
            acc8 = b.op2(OP_FADD, f32_ty, acc8, vk);
        }
        b.store(acc_var, acc8);
        b.branch(b8_merge);
        b.label(b8_merge);

        // Loop tail for num_sg > 8 (e.g. SwiftShader subgroup_size = 4 -> num_sg = 16)
        let gt8 = b.op2(OP_ULESS_THAN, bool_ty, c8, num_sg);
        let b16_then = b.id();
        let b16_merge = b.id();
        b.selection_merge(b16_merge);
        b.branch_cond(gt8, b16_then, b16_merge);
        b.label(b16_then);
        b.store(s_var, c8);
        let lh = b.id();
        let lb = b.id();
        let lc = b.id();
        let le = b.id();
        b.branch(lh);
        b.label(lh);
        let si = b.load(u32_ty, s_var);
        let sc = b.op2(OP_ULESS_THAN, bool_ty, si, num_sg);
        b.loop_merge(le, lc);
        b.branch_cond(sc, lb, le);
        b.label(lb);
        let sh_idx = if bank_off == 0 {
            si
        } else {
            let c_bo = b.const_u32(u32_ty, bank_off);
            b.op2(OP_IADD, u32_ty, si, c_bo)
        };
        let ps = b.access_chain(ptr_f32_wg, shared_var, &[sh_idx]);
        let vs = b.load(f32_ty, ps);
        let cur_s = b.load(f32_ty, acc_var);
        let next_s = b.op2(OP_FADD, f32_ty, cur_s, vs);
        b.store(acc_var, next_s);
        b.branch(lc);
        b.label(lc);
        let nsi = b.op2(OP_IADD, u32_ty, si, c1);
        b.store(s_var, nsi);
        b.branch(lh);
        b.label(le);
        b.branch(b16_merge);
        b.label(b16_merge);

        b.load(f32_ty, acc_var)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_rmsnorm_pass2(
        b: &mut SpirvBuilder,
        glsl: u32,
        i_var: u32,
        tid: u32,
        dim: u32,
        eps: u32,
        x_base: u32,
        w_base: u32,
        out_base: u32,
        total_sq: u32,
        x_var: u32,
        w_var: u32,
        out_var: u32,
        ptr_f32_ssbo: u32,
        bool_ty: u32,
        u32_ty: u32,
        f32_ty: u32,
    ) {
        let c0 = b.const_u32(u32_ty, 0);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let dim_f = b.op1(OP_CONVERT_UTOF, f32_ty, dim);
        let mean_sq = b.op2(OP_FDIV, f32_ty, total_sq, dim_f);
        let mean_eps = b.op2(OP_FADD, f32_ty, mean_sq, eps);
        let inv_rms = b.glsl(glsl, GLSL_INVERSE_SQRT, f32_ty, &[mean_eps]);

        b.store(i_var, tid);
        let l2_hdr = b.id();
        let l2_body = b.id();
        let l2_cont = b.id();
        let l2_exit = b.id();
        b.branch(l2_hdr);
        b.label(l2_hdr);
        let cur_j = b.load(u32_ty, i_var);
        let c_j = b.op2(OP_ULESS_THAN, bool_ty, cur_j, dim);
        b.loop_merge(l2_exit, l2_cont);
        b.branch_cond(c_j, l2_body, l2_exit);
        b.label(l2_body);
        let x_idx = b.op2(OP_IADD, u32_ty, x_base, cur_j);
        let w_idx = b.op2(OP_IADD, u32_ty, w_base, cur_j);
        let o_idx = b.op2(OP_IADD, u32_ty, out_base, cur_j);
        let xp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_idx]);
        let wp = b.access_chain(ptr_f32_ssbo, w_var, &[c0, w_idx]);
        let op = b.access_chain(ptr_f32_ssbo, out_var, &[c0, o_idx]);
        let xv = b.load(f32_ty, xp);
        let wv = b.load(f32_ty, wp);
        let xn = b.op2(OP_FMUL, f32_ty, xv, inv_rms);
        let yn = b.op2(OP_FMUL, f32_ty, xn, wv);
        b.store(op, yn);
        b.branch(l2_cont);
        b.label(l2_cont);
        let next_j = b.op2(OP_IADD, u32_ty, cur_j, c64);
        b.store(i_var, next_j);
        b.branch(l2_hdr);
        b.label(l2_exit);
    }

    /// Emit universal non-subgroup `rmsnorm_f32` compute shader (`groups_x = batch_size`).
    pub fn emit_rmsnorm_f32_spirv() -> Vec<u32> {
        emit_rmsnorm_f32_spirv_opt(false)
    }

    /// Emit multi-token `rmsnorm_f32` compute shader (1 64-thread workgroup per token):
    /// - Binding 0: `x: float[]`, Binding 1: `weight: float[]`, Binding 2: `out: float[]`
    /// - Push constants: `{ dim, eps_bits, batch_size, x_elem_off, w_elem_off, out_elem_off }`
    /// - Uses early-return bounds guard (no barriers inside `if`), `OpGroupNonUniformFAdd`
    ///   (0 barriers if `num_subgroups == 1`, 1 barrier if `num_subgroups > 1`) when `use_subgroups`,
    ///   or static unrolled `32..1` workgroup reduction otherwise.
    pub fn emit_rmsnorm_f32_spirv_opt(use_subgroups: bool) -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let arr_wg_ty = b.type_array(f32_ty, c64);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (x_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 0);
        let (w_var, _) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        let i_var = b.local_var(ptr_u32_fn);
        let sum_var = b.local_var(ptr_f32_fn);
        let s_var = if use_subgroups {
            b.local_var(ptr_u32_fn)
        } else {
            0
        };

        let wg_vec = b.load(uvec3_ty, wg_var);
        let tok = b.extract(u32_ty, wg_vec, 0);
        let lid_vec = b.load(uvec3_ty, lid_var);
        let tid = b.extract(u32_ty, lid_vec, 0);

        let p_dim = b.access_chain(ptr_u32_pc, pc_var, &[c0]);
        let dim = b.load(u32_ty, p_dim);
        let p_eps = b.access_chain(ptr_u32_pc, pc_var, &[c1]);
        let eps_bits = b.load(u32_ty, p_eps);
        let eps = b.op1(OP_BITCAST, f32_ty, eps_bits);
        let p_bs = b.access_chain(ptr_u32_pc, pc_var, &[c2]);
        let batch_size = b.load(u32_ty, p_bs);
        let p_xo = b.access_chain(ptr_u32_pc, pc_var, &[c3]);
        let x_elem_off = b.load(u32_ty, p_xo);
        let p_wo = b.access_chain(ptr_u32_pc, pc_var, &[c4]);
        let w_elem_off = b.load(u32_ty, p_wo);
        let p_oo = b.access_chain(ptr_u32_pc, pc_var, &[c5]);
        let out_elem_off = b.load(u32_ty, p_oo);

        // Workgroup-uniform early-return guard BEFORE any barrier or subgroup op!
        let tok_ok = b.op2(OP_ULESS_THAN, bool_ty, tok, batch_size);
        let ret_lbl = b.id();
        let cont_lbl = b.id();
        b.selection_merge(cont_lbl);
        b.branch_cond(tok_ok, cont_lbl, ret_lbl);
        b.label(ret_lbl);
        b.ret();
        b.label(cont_lbl);

        let tok_off = b.op2(OP_IMUL, u32_ty, tok, dim);
        let x_base = b.op2(OP_IADD, u32_ty, x_elem_off, tok_off);
        let out_base = b.op2(OP_IADD, u32_ty, out_elem_off, tok_off);

        // Pass 1: partial sum of squares
        b.store(i_var, tid);
        b.store(sum_var, f0);
        let l1_hdr = b.id();
        let l1_body = b.id();
        let l1_cont = b.id();
        let l1_exit = b.id();
        b.branch(l1_hdr);
        b.label(l1_hdr);
        let cur_i = b.load(u32_ty, i_var);
        let c_i = b.op2(OP_ULESS_THAN, bool_ty, cur_i, dim);
        b.loop_merge(l1_exit, l1_cont);
        b.branch_cond(c_i, l1_body, l1_exit);
        b.label(l1_body);
        let x_idx = b.op2(OP_IADD, u32_ty, x_base, cur_i);
        let x_ptr = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_idx]);
        let xv = b.load(f32_ty, x_ptr);
        let x2 = b.op2(OP_FMUL, f32_ty, xv, xv);
        let acc = b.load(f32_ty, sum_var);
        let acc2 = b.op2(OP_FADD, f32_ty, acc, x2);
        b.store(sum_var, acc2);
        b.branch(l1_cont);
        b.label(l1_cont);
        let next_i = b.op2(OP_IADD, u32_ty, cur_i, c64);
        b.store(i_var, next_i);
        b.branch(l1_hdr);
        b.label(l1_exit);

        let local_sum = b.load(f32_ty, sum_var);

        if let Some(sg) = sg_vars {
            // Path A: SPIR-V 1.3 OpGroupNonUniformFAdd
            let sg_sum = b.subgroup_fadd_reduce(f32_ty, sg.scope_sg, local_sum);
            let num_sg = b.load(u32_ty, sg.num_sg_var);
            let sg_id = b.load(u32_ty, sg.sg_id_var);
            let sg_lid = b.load(u32_ty, sg.sg_lid_var);

            // 0 barriers when num_subgroups == 1 (Adreno 840!)
            let is_single_sg = b.op2(OP_IEQUAL, bool_ty, num_sg, c1);
            let single_lbl = b.id();
            let multi_lbl = b.id();
            b.selection_merge(multi_lbl);
            b.branch_cond(is_single_sg, single_lbl, multi_lbl);

            b.label(single_lbl);
            emit_rmsnorm_pass2(
                &mut b,
                glsl,
                i_var,
                tid,
                dim,
                eps,
                x_base,
                w_elem_off,
                out_base,
                sg_sum,
                x_var,
                w_var,
                out_var,
                ptr_f32_ssbo,
                bool_ty,
                u32_ty,
                f32_ty,
            );
            b.ret();

            // TOP-LEVEL (num_subgroups > 1): 1 barrier, every thread sums shared[0..num_sg]
            b.label(multi_lbl);
            let is_lane0 = b.op2(OP_IEQUAL, bool_ty, sg_lid, c0);
            let st_then = b.id();
            let st_merge = b.id();
            b.selection_merge(st_merge);
            b.branch_cond(is_lane0, st_then, st_merge);
            b.label(st_then);
            let sh_sg_ptr = b.access_chain(ptr_f32_wg, shared_var, &[sg_id]);
            b.store(sh_sg_ptr, sg_sum);
            b.branch(st_merge);
            b.label(st_merge);
            b.barrier_workgroup(scope_wg, sem_wg);

            let total_sq = emit_unrolled_shared_sum(
                &mut b, shared_var, ptr_f32_wg, sum_var, s_var, num_sg, 0, bool_ty, u32_ty, f32_ty,
            );
            emit_rmsnorm_pass2(
                &mut b,
                glsl,
                i_var,
                tid,
                dim,
                eps,
                x_base,
                w_elem_off,
                out_base,
                total_sq,
                x_var,
                w_var,
                out_var,
                ptr_f32_ssbo,
                bool_ty,
                u32_ty,
                f32_ty,
            );
        } else {
            // Path B: universal Vulkan 1.1 static unrolled 32..1 reduction (top-level barriers!)
            let sh_tid_ptr = b.access_chain(ptr_f32_wg, shared_var, &[tid]);
            b.store(sh_tid_ptr, local_sum);
            b.barrier_workgroup(scope_wg, sem_wg);

            for stride in [32u32, 16, 8, 4, 2, 1] {
                let c_st = b.const_u32(u32_ty, stride);
                let active = b.op2(OP_ULESS_THAN, bool_ty, tid, c_st);
                let r_then = b.id();
                let r_merge = b.id();
                b.selection_merge(r_merge);
                b.branch_cond(active, r_then, r_merge);
                b.label(r_then);
                let peer_idx = b.op2(OP_IADD, u32_ty, tid, c_st);
                let peer_ptr = b.access_chain(ptr_f32_wg, shared_var, &[peer_idx]);
                let a_val = b.load(f32_ty, sh_tid_ptr);
                let b_val = b.load(f32_ty, peer_ptr);
                let ab = b.op2(OP_FADD, f32_ty, a_val, b_val);
                b.store(sh_tid_ptr, ab);
                b.branch(r_merge);
                b.label(r_merge);
                b.barrier_workgroup(scope_wg, sem_wg);
            }

            let sh0_ptr = b.access_chain(ptr_f32_wg, shared_var, &[c0]);
            let total_sq = b.load(f32_ty, sh0_ptr);
            emit_rmsnorm_pass2(
                &mut b,
                glsl,
                i_var,
                tid,
                dim,
                eps,
                x_base,
                w_elem_off,
                out_base,
                total_sq,
                x_var,
                w_var,
                out_var,
                ptr_f32_ssbo,
                bool_ty,
                u32_ty,
                f32_ty,
            );
        }

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Store `vals[0..tile_t]` to `out_var[0, out_idxs[k]]` from `tid == 0`, guarding
    /// tail lanes (`k >= 1`) with `tok0 + k < batch_size` so partial `T=4` tiles never overwrite OOB.
    #[allow(clippy::too_many_arguments)]
    fn emit_store_tile_already_tid0(
        b: &mut SpirvBuilder,
        tok0: u32,
        batch_size: u32,
        out_idxs: &[u32],
        vals: &[u32],
        out_var: u32,
        ptr_f32_ssbo: u32,
        bool_ty: u32,
        u32_ty: u32,
    ) {
        let c0 = b.const_u32(u32_ty, 0);
        // k = 0 is always in bounds (verified by early-return matvec header).
        let out_ptr0 = b.access_chain(ptr_f32_ssbo, out_var, &[c0, out_idxs[0]]);
        b.store(out_ptr0, vals[0]);

        for k in 1..vals.len() {
            let ck = b.const_u32(u32_ty, k as u32);
            let tok_k = b.op2(OP_IADD, u32_ty, tok0, ck);
            let k_ok = b.op2(OP_ULESS_THAN, bool_ty, tok_k, batch_size);
            let k_then = b.id();
            let k_merge = b.id();
            b.selection_merge(k_merge);
            b.branch_cond(k_ok, k_then, k_merge);
            b.label(k_then);
            let out_ptr = b.access_chain(ptr_f32_ssbo, out_var, &[c0, out_idxs[k]]);
            b.store(out_ptr, vals[k]);
            b.branch(k_merge);
            b.label(k_merge);
        }
    }

    /// Helper emitting the 64-thread workgroup reduction + store for `tile_t` (`1` or `4`) token sums:
    /// - Path A (`sg_vars.is_some()`): `OpGroupNonUniformFAdd` + 0 barriers if `num_subgroups == 1`,
    ///   else 1 single top-level barrier + static unrolled cross-subgroup sum!
    /// - Path B (`sg_vars.is_none()`): static unrolled `32, 16, 8, 4, 2, 1` reduction at top level
    ///   (zero dynamic `stride_var`!).
    #[allow(clippy::too_many_arguments)]
    fn emit_workgroup_reduce_and_store(
        b: &mut SpirvBuilder,
        tid: u32,
        tok0: u32,
        batch_size: u32,
        out_idxs: &[u32],
        local_sums: &[u32],
        sum_vars: &[u32],
        s_var: u32,
        shared_var: u32,
        ptr_f32_wg: u32,
        out_var: u32,
        ptr_f32_ssbo: u32,
        sg_vars: Option<SubgroupVars>,
        bool_ty: u32,
        u32_ty: u32,
        f32_ty: u32,
        scope_wg: u32,
        sem_wg: u32,
    ) {
        let tile_t = local_sums.len();
        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);

        if let Some(sg) = sg_vars {
            // Reconverge all 64 workgroup lanes after potentially divergent block loops
            // (e.g. `total_halves = 32 < 64` in Q8_0/Q4_0) before `OpGroupNonUniformFAdd`,
            // preventing Qualcomm Adreno 840 (`sg=64`) lane-mask corruption on single-subgroup waves.
            b.barrier_workgroup(scope_wg, sem_wg);
            let mut sg_sums = Vec::with_capacity(tile_t);
            for &ls in local_sums {
                sg_sums.push(b.subgroup_fadd_reduce(f32_ty, sg.scope_sg, ls));
            }
            let num_sg = b.load(u32_ty, sg.num_sg_var);
            let sg_id = b.load(u32_ty, sg.sg_id_var);
            let sg_lid = b.load(u32_ty, sg.sg_lid_var);

            // Fast path: 0 shared memory traffic and 0 barriers when num_subgroups == 1 (Adreno 840!)
            let is_single_sg = b.op2(OP_IEQUAL, bool_ty, num_sg, c1);
            let single_lbl = b.id();
            let multi_lbl = b.id();
            b.selection_merge(multi_lbl);
            b.branch_cond(is_single_sg, single_lbl, multi_lbl);

            b.label(single_lbl);
            let is_z0 = b.op2(OP_IEQUAL, bool_ty, tid, c0);
            let w0_then = b.id();
            let w0_merge = b.id();
            b.selection_merge(w0_merge);
            b.branch_cond(is_z0, w0_then, w0_merge);
            b.label(w0_then);
            emit_store_tile_already_tid0(
                b,
                tok0,
                batch_size,
                out_idxs,
                &sg_sums,
                out_var,
                ptr_f32_ssbo,
                bool_ty,
                u32_ty,
            );
            b.branch(w0_merge);
            b.label(w0_merge);
            b.ret();

            // TOP-LEVEL (num_subgroups > 1): 1 barrier across all `tile_t` banks
            b.label(multi_lbl);
            let is_lane0 = b.op2(OP_IEQUAL, bool_ty, sg_lid, c0);
            let st_then = b.id();
            let st_merge = b.id();
            b.selection_merge(st_merge);
            b.branch_cond(is_lane0, st_then, st_merge);
            b.label(st_then);
            for (t, &sgs) in sg_sums.iter().enumerate() {
                let sh_idx = if t == 0 {
                    sg_id
                } else {
                    let bank_c = b.const_u32(u32_ty, (t as u32) * LOCAL_SIZE_X);
                    b.op2(OP_IADD, u32_ty, sg_id, bank_c)
                };
                let sh_p = b.access_chain(ptr_f32_wg, shared_var, &[sh_idx]);
                b.store(sh_p, sgs);
            }
            b.branch(st_merge);
            b.label(st_merge);
            b.barrier_workgroup(scope_wg, sem_wg);

            let is_tid0 = b.op2(OP_IEQUAL, bool_ty, tid, c0);
            let w_then = b.id();
            let w_merge = b.id();
            b.selection_merge(w_merge);
            b.branch_cond(is_tid0, w_then, w_merge);
            b.label(w_then);
            let mut final_sums = Vec::with_capacity(tile_t);
            for (t, &sv) in sum_vars.iter().enumerate().take(tile_t) {
                let sum_t = emit_unrolled_shared_sum(
                    b,
                    shared_var,
                    ptr_f32_wg,
                    sv,
                    s_var,
                    num_sg,
                    (t as u32) * LOCAL_SIZE_X,
                    bool_ty,
                    u32_ty,
                    f32_ty,
                );
                final_sums.push(sum_t);
            }
            emit_store_tile_already_tid0(
                b,
                tok0,
                batch_size,
                out_idxs,
                &final_sums,
                out_var,
                ptr_f32_ssbo,
                bool_ty,
                u32_ty,
            );
            b.branch(w_merge);
            b.label(w_merge);
        } else {
            // Path B: static unrolled tree reduction (32, 16, 8, 4, 2, 1) at top level
            let mut sh_tids = Vec::with_capacity(tile_t);
            for (t, &ls) in local_sums.iter().enumerate() {
                let idx = if t == 0 {
                    tid
                } else {
                    let bank_c = b.const_u32(u32_ty, (t as u32) * LOCAL_SIZE_X);
                    b.op2(OP_IADD, u32_ty, tid, bank_c)
                };
                let sh_p = b.access_chain(ptr_f32_wg, shared_var, &[idx]);
                b.store(sh_p, ls);
                sh_tids.push((idx, sh_p));
            }
            b.barrier_workgroup(scope_wg, sem_wg);

            for stride in [32u32, 16, 8, 4, 2, 1] {
                let c_st = b.const_u32(u32_ty, stride);
                let active = b.op2(OP_ULESS_THAN, bool_ty, tid, c_st);
                let r_then = b.id();
                let r_merge = b.id();
                b.selection_merge(r_merge);
                b.branch_cond(active, r_then, r_merge);
                b.label(r_then);
                for &(idx, sh_p) in &sh_tids {
                    let peer_idx = b.op2(OP_IADD, u32_ty, idx, c_st);
                    let peer_ptr = b.access_chain(ptr_f32_wg, shared_var, &[peer_idx]);
                    let a_val = b.load(f32_ty, sh_p);
                    let b_val = b.load(f32_ty, peer_ptr);
                    let ab = b.op2(OP_FADD, f32_ty, a_val, b_val);
                    b.store(sh_p, ab);
                }
                b.branch(r_merge);
                b.label(r_merge);
                b.barrier_workgroup(scope_wg, sem_wg);
            }

            let is_zero = b.op2(OP_IEQUAL, bool_ty, tid, c0);
            let w_then = b.id();
            let w_merge = b.id();
            b.selection_merge(w_merge);
            b.branch_cond(is_zero, w_then, w_merge);
            b.label(w_then);
            let mut final_sums = Vec::with_capacity(tile_t);
            for t in 0..tile_t {
                let bank_c = b.const_u32(u32_ty, (t as u32) * LOCAL_SIZE_X);
                let sh0 = b.access_chain(ptr_f32_wg, shared_var, &[bank_c]);
                final_sums.push(b.load(f32_ty, sh0));
            }
            emit_store_tile_already_tid0(
                b,
                tok0,
                batch_size,
                out_idxs,
                &final_sums,
                out_var,
                ptr_f32_ssbo,
                bool_ty,
                u32_ty,
            );
            b.branch(w_merge);
            b.label(w_merge);
        }
    }

    /// Unpacked matvec workgroup header returned by [`emit_matvec_batch_header`].
    struct MatvecHeader {
        row: u32,
        tid: u32,
        in_cols: u32,
        w_off: u32,
        batch_size: u32,
        tok0: u32,
        x_tok_bases: Vec<u32>,
        out_idxs: Vec<u32>,
    }

    /// Shared matvec header unpacking push constants `[out_rows, in_cols, w_off, batch_size, x_off, out_off]`,
    /// workgroup indices `(row = wg.x, tok0 = wg.y * tile_t, tid = lid.x)`, and emitting a workgroup-uniform
    /// **early-return** bounds guard (`if (!(row < out_rows && tok0 < batch_size)) return;`) BEFORE the body
    /// so no `OpControlBarrier` or `OpGroupNonUniformFAdd` is ever nested inside an `if` block.
    ///
    /// For `tile_t == 4`, computes 4 clamped token indices `min(tok0 + k, batch_size - 1)` so activation
    /// loads stay strictly in-bounds with zero divergent branches in the inner loop.
    #[allow(clippy::too_many_arguments)]
    fn emit_matvec_batch_header(
        b: &mut SpirvBuilder,
        wg_var: u32,
        lid_var: u32,
        pc_var: u32,
        ptr_u32_pc: u32,
        uvec3_ty: u32,
        u32_ty: u32,
        bool_ty: u32,
        tile_t: usize,
    ) -> MatvecHeader {
        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);

        let wg_vec = b.load(uvec3_ty, wg_var);
        let row = b.extract(u32_ty, wg_vec, 0);
        let wg_y = b.extract(u32_ty, wg_vec, 1);
        let lid_vec = b.load(uvec3_ty, lid_var);
        let tid = b.extract(u32_ty, lid_vec, 0);

        let p0 = b.access_chain(ptr_u32_pc, pc_var, &[c0]);
        let out_rows = b.load(u32_ty, p0);
        let p1 = b.access_chain(ptr_u32_pc, pc_var, &[c1]);
        let in_cols = b.load(u32_ty, p1);
        let p2 = b.access_chain(ptr_u32_pc, pc_var, &[c2]);
        let w_off = b.load(u32_ty, p2);
        let p3 = b.access_chain(ptr_u32_pc, pc_var, &[c3]);
        let batch_size = b.load(u32_ty, p3);
        let p4 = b.access_chain(ptr_u32_pc, pc_var, &[c4]);
        let x_elem_off = b.load(u32_ty, p4);
        let p5 = b.access_chain(ptr_u32_pc, pc_var, &[c5]);
        let out_elem_off = b.load(u32_ty, p5);

        let tok0 = if tile_t == 1 {
            wg_y
        } else {
            debug_assert_eq!(tile_t, 4);
            b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, wg_y, c2)
        };

        let row_ok = b.op2(OP_ULESS_THAN, bool_ty, row, out_rows);
        let tok_ok = b.op2(OP_ULESS_THAN, bool_ty, tok0, batch_size);
        let both_ok = b.op2(OP_LOGICAL_AND, bool_ty, row_ok, tok_ok);
        let ret_lbl = b.id();
        let cont_lbl = b.id();
        b.selection_merge(cont_lbl);
        b.branch_cond(both_ok, cont_lbl, ret_lbl);

        b.label(ret_lbl);
        b.ret();

        // Top-level continuation block (OUTSIDE the selection construct!)
        b.label(cont_lbl);
        let mut x_tok_bases = Vec::with_capacity(tile_t);
        let mut out_idxs = Vec::with_capacity(tile_t);
        let last_tok = if tile_t > 1 {
            b.op2(OP_ISUB, u32_ty, batch_size, c1)
        } else {
            0
        };
        for k in 0..tile_t {
            let tok_k = if k == 0 {
                tok0
            } else {
                let ck = b.const_u32(u32_ty, k as u32);
                let raw_tok = b.op2(OP_IADD, u32_ty, tok0, ck);
                let in_b = b.op2(OP_ULESS_THAN, bool_ty, raw_tok, batch_size);
                b.select(u32_ty, in_b, raw_tok, last_tok)
            };
            let tok_x = b.op2(OP_IMUL, u32_ty, tok_k, in_cols);
            let x_tok_base = b.op2(OP_IADD, u32_ty, x_elem_off, tok_x);
            let tok_out = b.op2(OP_IMUL, u32_ty, tok_k, out_rows);
            let out_tok_base = b.op2(OP_IADD, u32_ty, out_elem_off, tok_out);
            let out_idx = b.op2(OP_IADD, u32_ty, out_tok_base, row);
            x_tok_bases.push(x_tok_base);
            out_idxs.push(out_idx);
        }

        MatvecHeader {
            row,
            tid,
            in_cols,
            w_off,
            batch_size,
            tok0,
            x_tok_bases,
            out_idxs,
        }
    }

    /// Shared `Q4_K` / `Q5_K` 6-bit `(scale, min)` unpacker matching `get_scale_min_k4(j, scales)`
    /// in `k_quants.rs` bit-for-bit.
    #[allow(clippy::too_many_arguments)]
    fn emit_k4_scale_min(
        b: &mut SpirvBuilder,
        w_var: u32,
        ptr_u32_ssbo: u32,
        u32_ty: u32,
        bool_ty: u32,
        c0: u32,
        c2: u32,
        c3: u32,
        c4: u32,
        c6: u32,
        c8: u32,
        c15: u32,
        c63: u32,
        c255: u32,
        scales_base: u32,
        j: u32,
        sc_var: u32,
        m_var: u32,
    ) -> (u32, u32) {
        let is_lo = b.op2(OP_ULESS_THAN, bool_ty, j, c4);
        let lo_lbl = b.id();
        let hi_lbl = b.id();
        let merge_lbl = b.id();
        b.selection_merge(merge_lbl);
        b.branch_cond(is_lo, lo_lbl, hi_lbl);

        b.label(lo_lbl);
        let off_j = b.op2(OP_IADD, u32_ty, scales_base, j);
        let off_jp4 = b.op2(OP_IADD, u32_ty, off_j, c4);
        let sj = emit_load_u8(b, w_var, ptr_u32_ssbo, u32_ty, c0, c2, c3, c8, c255, off_j);
        let sjp4 = emit_load_u8(
            b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            off_jp4,
        );
        let sc_lo = b.op2(OP_BITWISE_AND, u32_ty, sj, c63);
        let m_lo = b.op2(OP_BITWISE_AND, u32_ty, sjp4, c63);
        b.store(sc_var, sc_lo);
        b.store(m_var, m_lo);
        b.branch(merge_lbl);

        b.label(hi_lbl);
        let off_j_h = b.op2(OP_IADD, u32_ty, scales_base, j);
        let off_jp4_h = b.op2(OP_IADD, u32_ty, off_j_h, c4);
        let jm4 = b.op2(OP_ISUB, u32_ty, j, c4);
        let off_jm4_h = b.op2(OP_IADD, u32_ty, scales_base, jm4);
        let q_jp4 = emit_load_u8(
            b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            off_jp4_h,
        );
        let q_jm4 = emit_load_u8(
            b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            off_jm4_h,
        );
        let q_j = emit_load_u8(
            b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            off_j_h,
        );
        let sc_low4 = b.op2(OP_BITWISE_AND, u32_ty, q_jp4, c15);
        let sc_hi2_raw = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, q_jm4, c6);
        let sc_hi2 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, sc_hi2_raw, c4);
        let sc_hi = b.op2(OP_BITWISE_OR, u32_ty, sc_low4, sc_hi2);

        let m_low4 = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, q_jp4, c4);
        let m_hi2_raw = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, q_j, c6);
        let m_hi2 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, m_hi2_raw, c4);
        let m_hi = b.op2(OP_BITWISE_OR, u32_ty, m_low4, m_hi2);
        b.store(sc_var, sc_hi);
        b.store(m_var, m_hi);
        b.branch(merge_lbl);

        b.label(merge_lbl);
        (b.load(u32_ty, sc_var), b.load(u32_ty, m_var))
    }

    /// Emit `matvec_f32` compute shader (1 workgroup of 64 threads per `(row, tok)`):
    /// Emit universal non-subgroup `T=1` `matvec_f32` compute shader.
    pub fn emit_matvec_f32_spirv() -> Vec<u32> {
        emit_matvec_f32_spirv_opt(false, 1)
    }

    /// Emit `matvec_f32` compute shader supporting both `tile_t = 1` (decode) and
    /// `tile_t = 4` (4-token register-blocked weight-reuse prefill) with optional SPIR-V 1.3
    /// `OpGroupNonUniformFAdd` subgroup reductions.
    /// - Binding 0: `W: float[]`, Binding 1: `x: float[]`, Binding 2: `out: float[]`
    /// - Push constants: `{ out_rows, in_cols, weight_word_offset, batch_size, x_elem_off, out_elem_off }`
    pub fn emit_matvec_f32_spirv_opt(use_subgroups: bool, tile_t: usize) -> Vec<u32> {
        debug_assert!(tile_t == 1 || tile_t == 4);
        let mut b = SpirvBuilder::new();
        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let shared_len = b.const_u32(u32_ty, LOCAL_SIZE_X * (tile_t as u32));
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let arr_wg_ty = b.type_array(f32_ty, shared_len);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (w_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 0);
        let (x_var, _) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        let col_var = b.local_var(ptr_u32_fn);
        let sum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let s_var = b.local_var(ptr_u32_fn);

        let hdr = emit_matvec_batch_header(
            &mut b, wg_var, lid_var, pc_var, ptr_u32_pc, uvec3_ty, u32_ty, bool_ty, tile_t,
        );

        let row_mul = b.op2(OP_IMUL, u32_ty, hdr.row, hdr.in_cols);
        let row_base = b.op2(OP_IADD, u32_ty, hdr.w_off, row_mul);
        b.store(col_var, hdr.tid);
        for &sv in &sum_vars {
            b.store(sv, f0);
        }

        let l_hdr = b.id();
        let l_body = b.id();
        let l_cont = b.id();
        let l_exit = b.id();
        b.branch(l_hdr);
        b.label(l_hdr);
        let col = b.load(u32_ty, col_var);
        let cond = b.op2(OP_ULESS_THAN, bool_ty, col, hdr.in_cols);
        b.loop_merge(l_exit, l_cont);
        b.branch_cond(cond, l_body, l_exit);
        b.label(l_body);
        let w_idx = b.op2(OP_IADD, u32_ty, row_base, col);
        let wp = b.access_chain(ptr_f32_ssbo, w_var, &[c0, w_idx]);
        let wv = b.load(f32_ty, wp);
        for (&x_tok_base, &sum_var) in hdr.x_tok_bases.iter().zip(&sum_vars) {
            let x_idx = b.op2(OP_IADD, u32_ty, x_tok_base, col);
            let xp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_idx]);
            let xv = b.load(f32_ty, xp);
            let prod = b.op2(OP_FMUL, f32_ty, wv, xv);
            let acc = b.load(f32_ty, sum_var);
            let acc2 = b.op2(OP_FADD, f32_ty, acc, prod);
            b.store(sum_var, acc2);
        }
        b.branch(l_cont);
        b.label(l_cont);
        let next_col = b.op2(OP_IADD, u32_ty, col, c64);
        b.store(col_var, next_col);
        b.branch(l_hdr);
        b.label(l_exit);

        let local_sums: Vec<u32> = sum_vars.iter().map(|&sv| b.load(f32_ty, sv)).collect();
        emit_workgroup_reduce_and_store(
            &mut b,
            hdr.tid,
            hdr.tok0,
            hdr.batch_size,
            &hdr.out_idxs,
            &local_sums,
            &sum_vars,
            s_var,
            shared_var,
            ptr_f32_wg,
            out_var,
            ptr_f32_ssbo,
            sg_vars,
            bool_ty,
            u32_ty,
            f32_ty,
            scope_wg,
            sem_wg,
        );

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Emit universal non-subgroup `T=1` `matvec_q8_0` compute shader.
    pub fn emit_matvec_q8_0_spirv() -> Vec<u32> {
        emit_matvec_q8_0_spirv_opt(false, 1)
    }

    /// Emit `matvec_q8_0` compute shader for GGML `Q8_0` (`34 B / 32` elems: `f16 d` + `32 × i8`).
    /// Uses pure integer `((u8 ^ 128) as i32) - 128` sign extension (zero `OpBitFieldSExtract`,
    /// avoiding Qualcomm Adreno 840 `qglc` miscompiles) and supports `tile_t = 1` or `4`.
    pub fn emit_matvec_q8_0_spirv_opt(use_subgroups: bool, tile_t: usize) -> Vec<u32> {
        debug_assert!(tile_t == 1 || tile_t == 4);
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let i32_ty = b.type_int(32, 1);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c8 = b.const_u32(u32_ty, 8);
        let c16 = b.const_u32(u32_ty, 16);
        let c34 = b.const_u32(u32_ty, 34);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c128 = b.const_u32(u32_ty, 128);
        let c255 = b.const_u32(u32_ty, 255);
        let shared_len = b.const_u32(u32_ty, LOCAL_SIZE_X * (tile_t as u32));
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let arr_wg_ty = b.type_array(f32_ty, shared_len);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (w_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 0);
        let (x_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        let half_var = b.local_var(ptr_u32_fn);
        let k_var = b.local_var(ptr_u32_fn);
        let sum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let bsum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let s_var = b.local_var(ptr_u32_fn);

        let hdr = emit_matvec_batch_header(
            &mut b, wg_var, lid_var, pc_var, ptr_u32_pc, uvec3_ty, u32_ty, bool_ty, tile_t,
        );

        let n_blocks = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, hdr.in_cols, c5);
        let total_halves = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, n_blocks, c1);
        let row_blocks = b.op2(OP_IMUL, u32_ty, hdr.row, n_blocks);
        let row_bytes = b.op2(OP_IMUL, u32_ty, row_blocks, c34);
        let row_base = b.op2(OP_IADD, u32_ty, hdr.w_off, row_bytes);

        b.store(half_var, hdr.tid);
        for &sv in &sum_vars {
            b.store(sv, f0);
        }

        let b_hdr = b.id();
        let b_body = b.id();
        let b_cont = b.id();
        let b_exit = b.id();
        b.branch(b_hdr);
        b.label(b_hdr);
        let h_idx = b.load(u32_ty, half_var);
        let b_cond = b.op2(OP_ULESS_THAN, bool_ty, h_idx, total_halves);
        b.loop_merge(b_exit, b_cont);
        b.branch_cond(b_cond, b_body, b_exit);

        b.label(b_body);
        let blk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, h_idx, c1);
        let h_part = b.op2(OP_BITWISE_AND, u32_ty, h_idx, c1);
        let blk_bytes = b.op2(OP_IMUL, u32_ty, blk, c34);
        let blk_off = b.op2(OP_IADD, u32_ty, row_base, blk_bytes);
        let d_f32 = emit_load_f16_as_f32(
            &mut b,
            glsl,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            f32_ty,
            vec2_ty,
            c0,
            c1,
            c2,
            c3,
            c8,
            c255,
            blk_off,
        );
        let h_off = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, h_part, c4);
        let q_blk_base = b.op2(OP_IADD, u32_ty, blk_off, c2);
        let q_base = b.op2(OP_IADD, u32_ty, q_blk_base, h_off);
        let x_off = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, h_idx, c4);
        let x_bases: Vec<u32> = (0..tile_t)
            .map(|t| b.op2(OP_IADD, u32_ty, hdr.x_tok_bases[t], x_off))
            .collect();

        b.store(k_var, c0);
        for &bv in &bsum_vars {
            b.store(bv, f0);
        }
        let k_hdr = b.id();
        let k_body = b.id();
        let k_cont = b.id();
        let k_exit = b.id();
        b.branch(k_hdr);
        b.label(k_hdr);
        let k = b.load(u32_ty, k_var);
        let k_cond = b.op2(OP_ULESS_THAN, bool_ty, k, c16);
        b.loop_merge(k_exit, k_cont);
        b.branch_cond(k_cond, k_body, k_exit);

        b.label(k_body);
        let qb_off = b.op2(OP_IADD, u32_ty, q_base, k);
        let q_u8 = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            qb_off,
        );
        let q_i32 = emit_sign_extend_u8_to_i32(&mut b, bool_ty, i32_ty, c128, q_u8);
        let q_f32 = b.op1(OP_CONVERT_STOF, f32_ty, q_i32);
        for t in 0..tile_t {
            let x_idx = b.op2(OP_IADD, u32_ty, x_bases[t], k);
            let xp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_idx]);
            let xv = b.load(f32_ty, xp);
            let prod = b.op2(OP_FMUL, f32_ty, q_f32, xv);
            let bacc = b.load(f32_ty, bsum_vars[t]);
            let bacc2 = b.op2(OP_FADD, f32_ty, bacc, prod);
            b.store(bsum_vars[t], bacc2);
        }
        b.branch(k_cont);

        b.label(k_cont);
        let nk = b.op2(OP_IADD, u32_ty, k, c1);
        b.store(k_var, nk);
        b.branch(k_hdr);
        b.label(k_exit);

        for t in 0..tile_t {
            let bsum = b.load(f32_ty, bsum_vars[t]);
            let scaled = b.op2(OP_FMUL, f32_ty, d_f32, bsum);
            let acc = b.load(f32_ty, sum_vars[t]);
            let acc2 = b.op2(OP_FADD, f32_ty, acc, scaled);
            b.store(sum_vars[t], acc2);
        }
        b.branch(b_cont);

        b.label(b_cont);
        let nh = b.op2(OP_IADD, u32_ty, h_idx, c64);
        b.store(half_var, nh);
        b.branch(b_hdr);
        b.label(b_exit);

        let local_sums: Vec<u32> = sum_vars.iter().map(|&sv| b.load(f32_ty, sv)).collect();
        emit_workgroup_reduce_and_store(
            &mut b,
            hdr.tid,
            hdr.tok0,
            hdr.batch_size,
            &hdr.out_idxs,
            &local_sums,
            &sum_vars,
            s_var,
            shared_var,
            ptr_f32_wg,
            out_var,
            ptr_f32_ssbo,
            sg_vars,
            bool_ty,
            u32_ty,
            f32_ty,
            scope_wg,
            sem_wg,
        );

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Emit universal non-subgroup `T=1` `matvec_q4_0` compute shader.
    pub fn emit_matvec_q4_0_spirv() -> Vec<u32> {
        emit_matvec_q4_0_spirv_opt(false, 1)
    }

    /// Emit `matvec_q4_0` compute shader for GGML `Q4_0` (`18 B / 32` elems: `f16 d` + `16 × u8`).
    /// Distributes 8-byte (16-element) half-blocks across all 64 workgroup threads, supporting
    /// `tile_t = 1` (decode) or `tile_t = 4` (weight-reuse prefill).
    pub fn emit_matvec_q4_0_spirv_opt(use_subgroups: bool, tile_t: usize) -> Vec<u32> {
        debug_assert!(tile_t == 1 || tile_t == 4);
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let i32_ty = b.type_int(32, 1);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c8 = b.const_u32(u32_ty, 8);
        let c15 = b.const_u32(u32_ty, 15);
        let c16 = b.const_u32(u32_ty, 16);
        let c18 = b.const_u32(u32_ty, 18);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c255 = b.const_u32(u32_ty, 255);
        let shared_len = b.const_u32(u32_ty, LOCAL_SIZE_X * (tile_t as u32));
        let ci8 = b.const_i32(i32_ty, 8);
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let arr_wg_ty = b.type_array(f32_ty, shared_len);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (w_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 0);
        let (x_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        let half_var = b.local_var(ptr_u32_fn);
        let k_var = b.local_var(ptr_u32_fn);
        let sum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let bsum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let s_var = b.local_var(ptr_u32_fn);

        let hdr = emit_matvec_batch_header(
            &mut b, wg_var, lid_var, pc_var, ptr_u32_pc, uvec3_ty, u32_ty, bool_ty, tile_t,
        );

        let n_blocks = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, hdr.in_cols, c5);
        let total_halves = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, n_blocks, c1);
        let row_blocks = b.op2(OP_IMUL, u32_ty, hdr.row, n_blocks);
        let row_bytes = b.op2(OP_IMUL, u32_ty, row_blocks, c18);
        let row_base = b.op2(OP_IADD, u32_ty, hdr.w_off, row_bytes);

        b.store(half_var, hdr.tid);
        for &sv in &sum_vars {
            b.store(sv, f0);
        }

        let b_hdr = b.id();
        let b_body = b.id();
        let b_cont = b.id();
        let b_exit = b.id();
        b.branch(b_hdr);
        b.label(b_hdr);
        let h_idx = b.load(u32_ty, half_var);
        let b_cond = b.op2(OP_ULESS_THAN, bool_ty, h_idx, total_halves);
        b.loop_merge(b_exit, b_cont);
        b.branch_cond(b_cond, b_body, b_exit);

        b.label(b_body);
        let blk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, h_idx, c1);
        let h_part = b.op2(OP_BITWISE_AND, u32_ty, h_idx, c1);
        let blk_bytes = b.op2(OP_IMUL, u32_ty, blk, c18);
        let blk_off = b.op2(OP_IADD, u32_ty, row_base, blk_bytes);
        let d_f32 = emit_load_f16_as_f32(
            &mut b,
            glsl,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            f32_ty,
            vec2_ty,
            c0,
            c1,
            c2,
            c3,
            c8,
            c255,
            blk_off,
        );
        let h8 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, h_part, c3);
        let q_blk_base = b.op2(OP_IADD, u32_ty, blk_off, c2);
        let q_base = b.op2(OP_IADD, u32_ty, q_blk_base, h8);
        let x_blk_off = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, blk, c5);
        let x_h_off = b.op2(OP_IADD, u32_ty, x_blk_off, h8);
        let x_bases: Vec<u32> = (0..tile_t)
            .map(|t| b.op2(OP_IADD, u32_ty, hdr.x_tok_bases[t], x_h_off))
            .collect();

        b.store(k_var, c0);
        for &bv in &bsum_vars {
            b.store(bv, f0);
        }
        let k_hdr = b.id();
        let k_body = b.id();
        let k_cont = b.id();
        let k_exit = b.id();
        b.branch(k_hdr);
        b.label(k_hdr);
        let k = b.load(u32_ty, k_var);
        let k_cond = b.op2(OP_ULESS_THAN, bool_ty, k, c8);
        b.loop_merge(k_exit, k_cont);
        b.branch_cond(k_cond, k_body, k_exit);

        b.label(k_body);
        let qb_off = b.op2(OP_IADD, u32_ty, q_base, k);
        let packed = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            qb_off,
        );
        let lo_u = b.op2(OP_BITWISE_AND, u32_ty, packed, c15);
        let hi_u = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, packed, c4);
        let lo_i = b.op1(OP_BITCAST, i32_ty, lo_u);
        let hi_i = b.op1(OP_BITCAST, i32_ty, hi_u);
        let lo_s = b.op2(OP_ISUB, i32_ty, lo_i, ci8);
        let hi_s = b.op2(OP_ISUB, i32_ty, hi_i, ci8);
        let lo_f = b.op1(OP_CONVERT_STOF, f32_ty, lo_s);
        let hi_f = b.op1(OP_CONVERT_STOF, f32_ty, hi_s);

        for t in 0..tile_t {
            let x_lo_idx = b.op2(OP_IADD, u32_ty, x_bases[t], k);
            let x_hi_idx = b.op2(OP_IADD, u32_ty, x_lo_idx, c16);
            let xlp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_lo_idx]);
            let xhp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_hi_idx]);
            let xl = b.load(f32_ty, xlp);
            let xh = b.load(f32_ty, xhp);
            let p_lo = b.op2(OP_FMUL, f32_ty, lo_f, xl);
            let p_hi = b.op2(OP_FMUL, f32_ty, hi_f, xh);
            let p_both = b.op2(OP_FADD, f32_ty, p_lo, p_hi);
            let bacc = b.load(f32_ty, bsum_vars[t]);
            let bacc2 = b.op2(OP_FADD, f32_ty, bacc, p_both);
            b.store(bsum_vars[t], bacc2);
        }
        b.branch(k_cont);

        b.label(k_cont);
        let nk = b.op2(OP_IADD, u32_ty, k, c1);
        b.store(k_var, nk);
        b.branch(k_hdr);
        b.label(k_exit);

        for t in 0..tile_t {
            let bsum = b.load(f32_ty, bsum_vars[t]);
            let scaled = b.op2(OP_FMUL, f32_ty, d_f32, bsum);
            let acc = b.load(f32_ty, sum_vars[t]);
            let acc2 = b.op2(OP_FADD, f32_ty, acc, scaled);
            b.store(sum_vars[t], acc2);
        }
        b.branch(b_cont);

        b.label(b_cont);
        let nh = b.op2(OP_IADD, u32_ty, h_idx, c64);
        b.store(half_var, nh);
        b.branch(b_hdr);
        b.label(b_exit);

        let local_sums: Vec<u32> = sum_vars.iter().map(|&sv| b.load(f32_ty, sv)).collect();
        emit_workgroup_reduce_and_store(
            &mut b,
            hdr.tid,
            hdr.tok0,
            hdr.batch_size,
            &hdr.out_idxs,
            &local_sums,
            &sum_vars,
            s_var,
            shared_var,
            ptr_f32_wg,
            out_var,
            ptr_f32_ssbo,
            sg_vars,
            bool_ty,
            u32_ty,
            f32_ty,
            scope_wg,
            sem_wg,
        );

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Emit universal non-subgroup `T=1` `matvec_mxfp4` compute shader.
    pub fn emit_matvec_mxfp4_spirv() -> Vec<u32> {
        emit_matvec_mxfp4_spirv_opt(false, 1)
    }

    /// Emit `matvec_mxfp4` compute shader for OCP `MXFP4` (`17 B / 32` elems: `1B E8M0 + 16B FP4 E2M1`).
    /// Uses pure branchless 4-op ALU `E2M1` nibble decode and exact `E8M0` half-scale bitcast
    /// (zero extra LUT bindings, zero shift UB, supports `tile_t = 1` decode and `tile_t = 4` prefill).
    pub fn emit_matvec_mxfp4_spirv_opt(use_subgroups: bool, tile_t: usize) -> Vec<u32> {
        debug_assert!(tile_t == 1 || tile_t == 4);
        let mut b = SpirvBuilder::new();
        let _glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c7 = b.const_u32(u32_ty, 7);
        let c8 = b.const_u32(u32_ty, 8);
        let c15 = b.const_u32(u32_ty, 15);
        let c16 = b.const_u32(u32_ty, 16);
        let c17 = b.const_u32(u32_ty, 17);
        let c23 = b.const_u32(u32_ty, 23);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c255 = b.const_u32(u32_ty, 255);
        let c_sub_base = b.const_u32(u32_ty, 0x0020_0000);
        let shared_len = b.const_u32(u32_ty, LOCAL_SIZE_X * (tile_t as u32));
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let arr_wg_ty = b.type_array(f32_ty, shared_len);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (w_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 0);
        let (x_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        let half_var = b.local_var(ptr_u32_fn);
        let k_var = b.local_var(ptr_u32_fn);
        let sum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let bsum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let s_var = b.local_var(ptr_u32_fn);

        let hdr = emit_matvec_batch_header(
            &mut b, wg_var, lid_var, pc_var, ptr_u32_pc, uvec3_ty, u32_ty, bool_ty, tile_t,
        );

        let n_blocks = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, hdr.in_cols, c5);
        let total_halves = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, n_blocks, c1);
        let row_blocks = b.op2(OP_IMUL, u32_ty, hdr.row, n_blocks);
        let row_bytes = b.op2(OP_IMUL, u32_ty, row_blocks, c17);
        let row_base = b.op2(OP_IADD, u32_ty, hdr.w_off, row_bytes);

        b.store(half_var, hdr.tid);
        for &sv in &sum_vars {
            b.store(sv, f0);
        }

        let b_hdr = b.id();
        let b_body = b.id();
        let b_cont = b.id();
        let b_exit = b.id();
        b.branch(b_hdr);
        b.label(b_hdr);
        let h_idx = b.load(u32_ty, half_var);
        let b_cond = b.op2(OP_ULESS_THAN, bool_ty, h_idx, total_halves);
        b.loop_merge(b_exit, b_cont);
        b.branch_cond(b_cond, b_body, b_exit);

        b.label(b_body);
        let blk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, h_idx, c1);
        let h_part = b.op2(OP_BITWISE_AND, u32_ty, h_idx, c1);
        let blk_bytes = b.op2(OP_IMUL, u32_ty, blk, c17);
        let blk_off = b.op2(OP_IADD, u32_ty, row_base, blk_bytes);

        // Load 1B E8M0 shared exponent -> exact `0.5 * 2^(e - 127)` f32 half-scale.
        let e_u8 = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            blk_off,
        );
        let e_is_nan = b.op2(OP_IEQUAL, bool_ty, e_u8, c255);
        let e_lt2 = b.op2(OP_ULESS_THAN, bool_ty, e_u8, c2);
        let sub_sh = b.select(u32_ty, e_lt2, e_u8, c0);
        let sub_bits = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, c_sub_base, sub_sh);
        let e_sub1 = b.op2(OP_ISUB, u32_ty, e_u8, c1);
        let norm_e = b.select(u32_ty, e_lt2, c0, e_sub1);
        let norm_bits = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, norm_e, c23);
        let f_bits = b.select(u32_ty, e_lt2, sub_bits, norm_bits);
        let f_raw = b.op1(OP_BITCAST, f32_ty, f_bits);
        let d_half = b.select(f32_ty, e_is_nan, f0, f_raw);

        let h8 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, h_part, c3);
        let q_blk_base = b.op2(OP_IADD, u32_ty, blk_off, c1);
        let q_base = b.op2(OP_IADD, u32_ty, q_blk_base, h8);
        let x_blk_off = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, blk, c5);
        let x_h_off = b.op2(OP_IADD, u32_ty, x_blk_off, h8);
        let x_bases: Vec<u32> = (0..tile_t)
            .map(|t| b.op2(OP_IADD, u32_ty, hdr.x_tok_bases[t], x_h_off))
            .collect();

        b.store(k_var, c0);
        for &bv in &bsum_vars {
            b.store(bv, f0);
        }
        let k_hdr = b.id();
        let k_body = b.id();
        let k_cont = b.id();
        let k_exit = b.id();
        b.branch(k_hdr);
        b.label(k_hdr);
        let k = b.load(u32_ty, k_var);
        let k_cond = b.op2(OP_ULESS_THAN, bool_ty, k, c8);
        b.loop_merge(k_exit, k_cont);
        b.branch_cond(k_cond, k_body, k_exit);

        b.label(k_body);
        let qb_off = b.op2(OP_IADD, u32_ty, q_base, k);
        let packed = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            qb_off,
        );
        let lo_nib = b.op2(OP_BITWISE_AND, u32_ty, packed, c15);
        let hi_nib = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, packed, c4);

        // Pure 4-op branchless ALU decode for doubled E2M1 nibbles:
        // mag in 0..7 -> (e == 0 ? m : ((2 + m) << (e - 1))) -> {0,1,2,3,4,6,8,12}, signed by bit 3.
        let mut decode_nib = |nib: u32| -> u32 {
            let mag = b.op2(OP_BITWISE_AND, u32_ty, nib, c7);
            let e = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, mag, c1);
            let m = b.op2(OP_BITWISE_AND, u32_ty, mag, c1);
            let e0 = b.op2(OP_IEQUAL, bool_ty, e, c0);
            let em1_raw = b.op2(OP_ISUB, u32_ty, e, c1);
            let em1 = b.select(u32_ty, e0, c0, em1_raw);
            let two_m = b.op2(OP_IADD, u32_ty, m, c2);
            let sh_m = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, two_m, em1);
            let abs_u = b.select(u32_ty, e0, m, sh_m);
            let abs_f = b.op1(OP_CONVERT_UTOF, f32_ty, abs_u);
            let sbit = b.op2(OP_BITWISE_AND, u32_ty, nib, c8);
            let is_neg = b.op2(OP_INOT_EQUAL, bool_ty, sbit, c0);
            let neg_f = b.op1(OP_FNEGATE, f32_ty, abs_f);
            b.select(f32_ty, is_neg, neg_f, abs_f)
        };
        let lo_f = decode_nib(lo_nib);
        let hi_f = decode_nib(hi_nib);

        for t in 0..tile_t {
            let x_lo_idx = b.op2(OP_IADD, u32_ty, x_bases[t], k);
            let x_hi_idx = b.op2(OP_IADD, u32_ty, x_lo_idx, c16);
            let xlp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_lo_idx]);
            let xhp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_hi_idx]);
            let xl = b.load(f32_ty, xlp);
            let xh = b.load(f32_ty, xhp);
            let p_lo = b.op2(OP_FMUL, f32_ty, lo_f, xl);
            let p_hi = b.op2(OP_FMUL, f32_ty, hi_f, xh);
            let p_both = b.op2(OP_FADD, f32_ty, p_lo, p_hi);
            let bacc = b.load(f32_ty, bsum_vars[t]);
            let bacc2 = b.op2(OP_FADD, f32_ty, bacc, p_both);
            b.store(bsum_vars[t], bacc2);
        }
        b.branch(k_cont);

        b.label(k_cont);
        let nk = b.op2(OP_IADD, u32_ty, k, c1);
        b.store(k_var, nk);
        b.branch(k_hdr);
        b.label(k_exit);

        for t in 0..tile_t {
            let bsum = b.load(f32_ty, bsum_vars[t]);
            let scaled = b.op2(OP_FMUL, f32_ty, d_half, bsum);
            let acc = b.load(f32_ty, sum_vars[t]);
            let acc2 = b.op2(OP_FADD, f32_ty, acc, scaled);
            b.store(sum_vars[t], acc2);
        }
        b.branch(b_cont);

        b.label(b_cont);
        let nh = b.op2(OP_IADD, u32_ty, h_idx, c64);
        b.store(half_var, nh);
        b.branch(b_hdr);
        b.label(b_exit);

        let local_sums: Vec<u32> = sum_vars.iter().map(|&sv| b.load(f32_ty, sv)).collect();
        emit_workgroup_reduce_and_store(
            &mut b,
            hdr.tid,
            hdr.tok0,
            hdr.batch_size,
            &hdr.out_idxs,
            &local_sums,
            &sum_vars,
            s_var,
            shared_var,
            ptr_f32_wg,
            out_var,
            ptr_f32_ssbo,
            sg_vars,
            bool_ty,
            u32_ty,
            f32_ty,
            scope_wg,
            sem_wg,
        );

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Emit universal non-subgroup `T=1` `matvec_iq4_xs` compute shader.
    pub fn emit_matvec_iq4_xs_spirv() -> Vec<u32> {
        emit_matvec_iq4_xs_spirv_opt(false, 1)
    }

    /// Emit `matvec_iq4_xs` compute shader for GGML `IQ4_XS` (`136 B / 256` elems — LFM3-1.7B GSQ-RCO!).
    /// Supports `tile_t = 1` (decode) and `tile_t = 4` (4-token register-blocked weight-reuse prefill,
    /// amortizing `hdr0`/`hdr1`/`qs` SSBO loads and `KVALUES_IQ4NL` LUT lookups 4x across tokens).
    pub fn emit_matvec_iq4_xs_spirv_opt(use_subgroups: bool, tile_t: usize) -> Vec<u32> {
        debug_assert!(tile_t == 1 || tile_t == 4);
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let i32_ty = b.type_int(32, 1);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c7 = b.const_u32(u32_ty, 7);
        let c8 = b.const_u32(u32_ty, 8);
        let c15 = b.const_u32(u32_ty, 15);
        let c16 = b.const_u32(u32_ty, 16);
        let c24 = b.const_u32(u32_ty, 24);
        let c34 = b.const_u32(u32_ty, 34);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c255 = b.const_u32(u32_ty, 255);
        let c512 = b.const_u32(u32_ty, 512);
        let shared_len = b.const_u32(u32_ty, LOCAL_SIZE_X * (tile_t as u32));
        let ci32 = b.const_i32(i32_ty, 32);
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);
        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);

        let arr_wg_ty = b.type_array(f32_ty, shared_len);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let (w_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 0);
        let (x_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (grid_var, _) = b.ssbo_binding(u32_ty, 3);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        let sub_var = b.local_var(ptr_u32_fn);
        let w_idx_var = b.local_var(ptr_u32_fn);
        let sum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let sb_sum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let s_var = b.local_var(ptr_u32_fn);

        let hdr = emit_matvec_batch_header(
            &mut b, wg_var, lid_var, pc_var, ptr_u32_pc, uvec3_ty, u32_ty, bool_ty, tile_t,
        );

        let n_blocks = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, hdr.in_cols, c8);
        let total_subs = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, n_blocks, c3);
        let w_word_base = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, hdr.w_off, c2);
        let row_blocks = b.op2(OP_IMUL, u32_ty, hdr.row, n_blocks);
        let row_words = b.op2(OP_IMUL, u32_ty, row_blocks, c34);
        let row_word_base = b.op2(OP_IADD, u32_ty, w_word_base, row_words);

        b.store(sub_var, hdr.tid);
        for &sv in &sum_vars {
            b.store(sv, f0);
        }

        let s_hdr = b.id();
        let s_body = b.id();
        let s_cont = b.id();
        let s_exit = b.id();
        b.branch(s_hdr);
        b.label(s_hdr);
        let sub = b.load(u32_ty, sub_var);
        let s_cond = b.op2(OP_ULESS_THAN, bool_ty, sub, total_subs);
        b.loop_merge(s_exit, s_cont);
        b.branch_cond(s_cond, s_body, s_exit);

        b.label(s_body);
        let blk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, sub, c3);
        let ib = b.op2(OP_BITWISE_AND, u32_ty, sub, c7);
        let blk_words = b.op2(OP_IMUL, u32_ty, blk, c34);
        let blk_word = b.op2(OP_IADD, u32_ty, row_word_base, blk_words);

        // Single aligned u32 load for both f16 `d` (low 16b) and `scales_h` (high 16b).
        let hdr0_p = b.access_chain(ptr_u32_ssbo, w_var, &[c0, blk_word]);
        let hdr0 = b.load(u32_ty, hdr0_p);
        let d_pair = b.glsl(glsl, GLSL_UNPACK_HALF_2X16, vec2_ty, &[hdr0]);
        let d_f32 = b.extract(f32_ty, d_pair, 0);
        let scales_h = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, hdr0, c16);

        // Single aligned u32 load for all 4 `scales_l` bytes -> nibble at `ib * 4`.
        let hdr1_idx = b.op2(OP_IADD, u32_ty, blk_word, c1);
        let hdr1_p = b.access_chain(ptr_u32_ssbo, w_var, &[c0, hdr1_idx]);
        let hdr1 = b.load(u32_ty, hdr1_p);
        let sl_shift = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, ib, c2);
        let sl_raw = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, hdr1, sl_shift);
        let sl_nib = b.op2(OP_BITWISE_AND, u32_ty, sl_raw, c15);

        let sh_shift = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, ib, c1);
        let sh_bits_raw = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, scales_h, sh_shift);
        let sh_bits = b.op2(OP_BITWISE_AND, u32_ty, sh_bits_raw, c3);
        let sh_shifted = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, sh_bits, c4);
        let ls_u = b.op2(OP_BITWISE_OR, u32_ty, sl_nib, sh_shifted);
        let ls_i = b.op1(OP_BITCAST, i32_ty, ls_u);
        let ls_centered = b.op2(OP_ISUB, i32_ty, ls_i, ci32);
        let ls_f = b.op1(OP_CONVERT_STOF, f32_ty, ls_centered);
        let dl = b.op2(OP_FMUL, f32_ty, d_f32, ls_f);

        let qs_word_hdr = b.op2(OP_IADD, u32_ty, blk_word, c2);
        let ib_words = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, ib, c2);
        let sb_q_word_base = b.op2(OP_IADD, u32_ty, qs_word_hdr, ib_words);
        let sb_x_off = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, sub, c5);
        let sb_x_bases: Vec<u32> = (0..tile_t)
            .map(|t| b.op2(OP_IADD, u32_ty, hdr.x_tok_bases[t], sb_x_off))
            .collect();

        b.store(w_idx_var, c0);
        for &sbv in &sb_sum_vars {
            b.store(sbv, f0);
        }
        let k_hdr = b.id();
        let k_body = b.id();
        let k_cont = b.id();
        let k_exit = b.id();
        b.branch(k_hdr);
        b.label(k_hdr);
        let wi = b.load(u32_ty, w_idx_var);
        let k_cond = b.op2(OP_ULESS_THAN, bool_ty, wi, c4);
        b.loop_merge(k_exit, k_cont);
        b.branch_cond(k_cond, k_body, k_exit);

        b.label(k_body);
        let qw_idx = b.op2(OP_IADD, u32_ty, sb_q_word_base, wi);
        let qw_p = b.access_chain(ptr_u32_ssbo, w_var, &[c0, qw_idx]);
        let qw = b.load(u32_ty, qw_p);
        let k_base = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, wi, c2);
        let mut sb_accs: Vec<u32> = sb_sum_vars.iter().map(|&v| b.load(f32_ty, v)).collect();

        let byte_shifts = [None, Some(c8), Some(c16), Some(c24)];
        let byte_offs = [None, Some(c1), Some(c2), Some(c3)];
        for bi in 0..4usize {
            let shifted = match byte_shifts[bi] {
                None => qw,
                Some(sh) => b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, qw, sh),
            };
            let packed = if bi == 3 {
                shifted
            } else {
                b.op2(OP_BITWISE_AND, u32_ty, shifted, c255)
            };
            let lo_idx = b.op2(OP_BITWISE_AND, u32_ty, packed, c15);
            let hi_idx = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, packed, c4);
            let lo_g_idx = b.op2(OP_IADD, u32_ty, c512, lo_idx);
            let hi_g_idx = b.op2(OP_IADD, u32_ty, c512, hi_idx);
            let lo_gp = b.access_chain(ptr_u32_ssbo, grid_var, &[c0, lo_g_idx]);
            let hi_gp = b.access_chain(ptr_u32_ssbo, grid_var, &[c0, hi_g_idx]);
            let lo_bits = b.load(u32_ty, lo_gp);
            let hi_bits = b.load(u32_ty, hi_gp);
            let lo_f = b.op1(OP_BITCAST, f32_ty, lo_bits);
            let hi_f = b.op1(OP_BITCAST, f32_ty, hi_bits);

            let k_elem = match byte_offs[bi] {
                None => k_base,
                Some(off) => b.op2(OP_IADD, u32_ty, k_base, off),
            };
            for t in 0..tile_t {
                let x_lo_idx = b.op2(OP_IADD, u32_ty, sb_x_bases[t], k_elem);
                let x_hi_idx = b.op2(OP_IADD, u32_ty, x_lo_idx, c16);
                let xlp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_lo_idx]);
                let xhp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_hi_idx]);
                let xl = b.load(f32_ty, xlp);
                let xh = b.load(f32_ty, xhp);
                let p_lo = b.op2(OP_FMUL, f32_ty, lo_f, xl);
                let p_hi = b.op2(OP_FMUL, f32_ty, hi_f, xh);
                let p_both = b.op2(OP_FADD, f32_ty, p_lo, p_hi);
                sb_accs[t] = b.op2(OP_FADD, f32_ty, sb_accs[t], p_both);
            }
        }
        for t in 0..tile_t {
            b.store(sb_sum_vars[t], sb_accs[t]);
        }
        b.branch(k_cont);

        b.label(k_cont);
        let nwi = b.op2(OP_IADD, u32_ty, wi, c1);
        b.store(w_idx_var, nwi);
        b.branch(k_hdr);
        b.label(k_exit);

        for t in 0..tile_t {
            let sb_sum = b.load(f32_ty, sb_sum_vars[t]);
            let scaled = b.op2(OP_FMUL, f32_ty, dl, sb_sum);
            let acc = b.load(f32_ty, sum_vars[t]);
            let acc2 = b.op2(OP_FADD, f32_ty, acc, scaled);
            b.store(sum_vars[t], acc2);
        }
        b.branch(s_cont);

        b.label(s_cont);
        let nsub = b.op2(OP_IADD, u32_ty, sub, c64);
        b.store(sub_var, nsub);
        b.branch(s_hdr);
        b.label(s_exit);

        let local_sums: Vec<u32> = sum_vars.iter().map(|&sv| b.load(f32_ty, sv)).collect();
        emit_workgroup_reduce_and_store(
            &mut b,
            hdr.tid,
            hdr.tok0,
            hdr.batch_size,
            &hdr.out_idxs,
            &local_sums,
            &sum_vars,
            s_var,
            shared_var,
            ptr_f32_wg,
            out_var,
            ptr_f32_ssbo,
            sg_vars,
            bool_ty,
            u32_ty,
            f32_ty,
            scope_wg,
            sem_wg,
        );

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Emit universal non-subgroup `T=1` `matvec_q4_k` compute shader.
    pub fn emit_matvec_q4_k_spirv() -> Vec<u32> {
        emit_matvec_q4_k_spirv_opt(false, 1)
    }

    /// Emit `matvec_q4_k` compute shader for GGML `Q4_K` (`144 B / 256` elems, 8 sub-blocks of 32).
    /// Supports `tile_t = 1` (decode) and `tile_t = 4` (4-token register-blocked weight-reuse prefill).
    pub fn emit_matvec_q4_k_spirv_opt(use_subgroups: bool, tile_t: usize) -> Vec<u32> {
        debug_assert!(tile_t == 1 || tile_t == 4);
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c6 = b.const_u32(u32_ty, 6);
        let c7 = b.const_u32(u32_ty, 7);
        let c8 = b.const_u32(u32_ty, 8);
        let c15 = b.const_u32(u32_ty, 15);
        let c16 = b.const_u32(u32_ty, 16);
        let c24 = b.const_u32(u32_ty, 24);
        let c36 = b.const_u32(u32_ty, 36);
        let c63 = b.const_u32(u32_ty, 63);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c144 = b.const_u32(u32_ty, 144);
        let c255 = b.const_u32(u32_ty, 255);
        let shared_len = b.const_u32(u32_ty, LOCAL_SIZE_X * (tile_t as u32));
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let arr_wg_ty = b.type_array(f32_ty, shared_len);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (w_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 0);
        let (x_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        let sub_var = b.local_var(ptr_u32_fn);
        let w_idx_var = b.local_var(ptr_u32_fn);
        let sc_var = b.local_var(ptr_u32_fn);
        let m_var = b.local_var(ptr_u32_fn);
        let sum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let sum_qx_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let sum_x_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let s_var = b.local_var(ptr_u32_fn);

        let hdr = emit_matvec_batch_header(
            &mut b, wg_var, lid_var, pc_var, ptr_u32_pc, uvec3_ty, u32_ty, bool_ty, tile_t,
        );

        let n_blocks = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, hdr.in_cols, c8);
        let total_subs = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, n_blocks, c3);
        let row_blocks = b.op2(OP_IMUL, u32_ty, hdr.row, n_blocks);
        let row_bytes = b.op2(OP_IMUL, u32_ty, row_blocks, c144);
        let row_base = b.op2(OP_IADD, u32_ty, hdr.w_off, row_bytes);
        let row_word_base = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, row_base, c2);

        b.store(sub_var, hdr.tid);
        for &sv in &sum_vars {
            b.store(sv, f0);
        }

        let s_hdr = b.id();
        let s_body = b.id();
        let s_cont = b.id();
        let s_exit = b.id();
        b.branch(s_hdr);
        b.label(s_hdr);
        let sub = b.load(u32_ty, sub_var);
        let s_cond = b.op2(OP_ULESS_THAN, bool_ty, sub, total_subs);
        b.loop_merge(s_exit, s_cont);
        b.branch_cond(s_cond, s_body, s_exit);

        b.label(s_body);
        let blk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, sub, c3);
        let j = b.op2(OP_BITWISE_AND, u32_ty, sub, c7);
        let blk_bytes = b.op2(OP_IMUL, u32_ty, blk, c144);
        let blk_off = b.op2(OP_IADD, u32_ty, row_base, blk_bytes);
        let blk_words = b.op2(OP_IMUL, u32_ty, blk, c36);
        let blk_word = b.op2(OP_IADD, u32_ty, row_word_base, blk_words);

        // Single aligned u32 load for both f16 `d` (low 16b) and f16 `dmin` (high 16b).
        let hdr0_p = b.access_chain(ptr_u32_ssbo, w_var, &[c0, blk_word]);
        let hdr0 = b.load(u32_ty, hdr0_p);
        let d_pair = b.glsl(glsl, GLSL_UNPACK_HALF_2X16, vec2_ty, &[hdr0]);
        let d_f32 = b.extract(f32_ty, d_pair, 0);
        let dmin_f32 = b.extract(f32_ty, d_pair, 1);

        let scales_base = b.op2(OP_IADD, u32_ty, blk_off, c4);
        let (sc_u, m_u) = emit_k4_scale_min(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            bool_ty,
            c0,
            c2,
            c3,
            c4,
            c6,
            c8,
            c15,
            c63,
            c255,
            scales_base,
            j,
            sc_var,
            m_var,
        );
        let sc_f = b.op1(OP_CONVERT_UTOF, f32_ty, sc_u);
        let m_f = b.op1(OP_CONVERT_UTOF, f32_ty, m_u);
        let d_sc = b.op2(OP_FMUL, f32_ty, d_f32, sc_f);
        let dmin_m = b.op2(OP_FMUL, f32_ty, dmin_f32, m_f);

        let chunk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, j, c1);
        let is_hi = b.op2(OP_BITWISE_AND, u32_ty, j, c1);
        let nib_shift = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, is_hi, c2);
        let qs_word_hdr = b.op2(OP_IADD, u32_ty, blk_word, c4);
        let chunk_words = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, chunk, c3);
        let qs_word_base = b.op2(OP_IADD, u32_ty, qs_word_hdr, chunk_words);
        let x_off = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, sub, c5);
        let x_bases: Vec<u32> = (0..tile_t)
            .map(|t| b.op2(OP_IADD, u32_ty, hdr.x_tok_bases[t], x_off))
            .collect();

        b.store(w_idx_var, c0);
        for t in 0..tile_t {
            b.store(sum_qx_vars[t], f0);
            b.store(sum_x_vars[t], f0);
        }
        let l_hdr = b.id();
        let l_body = b.id();
        let l_cont = b.id();
        let l_exit = b.id();
        b.branch(l_hdr);
        b.label(l_hdr);
        let wi = b.load(u32_ty, w_idx_var);
        let l_cond = b.op2(OP_ULESS_THAN, bool_ty, wi, c8);
        b.loop_merge(l_exit, l_cont);
        b.branch_cond(l_cond, l_body, l_exit);

        b.label(l_body);
        let qw_idx = b.op2(OP_IADD, u32_ty, qs_word_base, wi);
        let qw_p = b.access_chain(ptr_u32_ssbo, w_var, &[c0, qw_idx]);
        let qw = b.load(u32_ty, qw_p);
        let l_base = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, wi, c2);
        let mut a_qxs: Vec<u32> = sum_qx_vars.iter().map(|&v| b.load(f32_ty, v)).collect();
        let mut a_xs: Vec<u32> = sum_x_vars.iter().map(|&v| b.load(f32_ty, v)).collect();

        let byte_shifts = [None, Some(c8), Some(c16), Some(c24)];
        let byte_offs = [None, Some(c1), Some(c2), Some(c3)];
        for bi in 0..4usize {
            let shifted = match byte_shifts[bi] {
                None => qw,
                Some(sh) => b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, qw, sh),
            };
            let qb = if bi == 3 {
                shifted
            } else {
                b.op2(OP_BITWISE_AND, u32_ty, shifted, c255)
            };
            let q_shifted = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, qb, nib_shift);
            let q4 = b.op2(OP_BITWISE_AND, u32_ty, q_shifted, c15);
            let q4_f = b.op1(OP_CONVERT_UTOF, f32_ty, q4);
            let l_elem = match byte_offs[bi] {
                None => l_base,
                Some(off) => b.op2(OP_IADD, u32_ty, l_base, off),
            };
            for t in 0..tile_t {
                let x_idx = b.op2(OP_IADD, u32_ty, x_bases[t], l_elem);
                let xp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_idx]);
                let xv = b.load(f32_ty, xp);
                let qx = b.op2(OP_FMUL, f32_ty, q4_f, xv);
                a_qxs[t] = b.op2(OP_FADD, f32_ty, a_qxs[t], qx);
                a_xs[t] = b.op2(OP_FADD, f32_ty, a_xs[t], xv);
            }
        }
        for t in 0..tile_t {
            b.store(sum_qx_vars[t], a_qxs[t]);
            b.store(sum_x_vars[t], a_xs[t]);
        }
        b.branch(l_cont);

        b.label(l_cont);
        let nwi = b.op2(OP_IADD, u32_ty, wi, c1);
        b.store(w_idx_var, nwi);
        b.branch(l_hdr);
        b.label(l_exit);

        for t in 0..tile_t {
            let total_qx = b.load(f32_ty, sum_qx_vars[t]);
            let total_x = b.load(f32_ty, sum_x_vars[t]);
            let t_pos = b.op2(OP_FMUL, f32_ty, d_sc, total_qx);
            let t_neg = b.op2(OP_FMUL, f32_ty, dmin_m, total_x);
            let contrib = b.op2(OP_FSUB, f32_ty, t_pos, t_neg);
            let acc = b.load(f32_ty, sum_vars[t]);
            let acc2 = b.op2(OP_FADD, f32_ty, acc, contrib);
            b.store(sum_vars[t], acc2);
        }
        b.branch(s_cont);

        b.label(s_cont);
        let nsub = b.op2(OP_IADD, u32_ty, sub, c64);
        b.store(sub_var, nsub);
        b.branch(s_hdr);
        b.label(s_exit);

        let local_sums: Vec<u32> = sum_vars.iter().map(|&sv| b.load(f32_ty, sv)).collect();
        emit_workgroup_reduce_and_store(
            &mut b,
            hdr.tid,
            hdr.tok0,
            hdr.batch_size,
            &hdr.out_idxs,
            &local_sums,
            &sum_vars,
            s_var,
            shared_var,
            ptr_f32_wg,
            out_var,
            ptr_f32_ssbo,
            sg_vars,
            bool_ty,
            u32_ty,
            f32_ty,
            scope_wg,
            sem_wg,
        );

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Emit universal non-subgroup `T=1` `matvec_q5_k` compute shader.
    pub fn emit_matvec_q5_k_spirv() -> Vec<u32> {
        emit_matvec_q5_k_spirv_opt(false, 1)
    }

    /// Emit `matvec_q5_k` compute shader for GGML `Q5_K` (`176 B / 256` elems, 8 sub-blocks of 32).
    /// Supports `tile_t = 1` (decode) and `tile_t = 4` (4-token register-blocked weight-reuse prefill).
    pub fn emit_matvec_q5_k_spirv_opt(use_subgroups: bool, tile_t: usize) -> Vec<u32> {
        debug_assert!(tile_t == 1 || tile_t == 4);
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c6 = b.const_u32(u32_ty, 6);
        let c7 = b.const_u32(u32_ty, 7);
        let c8 = b.const_u32(u32_ty, 8);
        let c15 = b.const_u32(u32_ty, 15);
        let c16 = b.const_u32(u32_ty, 16);
        let c32 = b.const_u32(u32_ty, 32);
        let c48 = b.const_u32(u32_ty, 48);
        let c63 = b.const_u32(u32_ty, 63);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c176 = b.const_u32(u32_ty, 176);
        let c255 = b.const_u32(u32_ty, 255);
        let shared_len = b.const_u32(u32_ty, LOCAL_SIZE_X * (tile_t as u32));
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let arr_wg_ty = b.type_array(f32_ty, shared_len);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (w_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 0);
        let (x_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        let sub_var = b.local_var(ptr_u32_fn);
        let l_var = b.local_var(ptr_u32_fn);
        let sc_var = b.local_var(ptr_u32_fn);
        let m_var = b.local_var(ptr_u32_fn);
        let sum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let sum_qx_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let sum_x_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let s_var = b.local_var(ptr_u32_fn);

        let hdr = emit_matvec_batch_header(
            &mut b, wg_var, lid_var, pc_var, ptr_u32_pc, uvec3_ty, u32_ty, bool_ty, tile_t,
        );

        let n_blocks = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, hdr.in_cols, c8);
        let total_subs = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, n_blocks, c3);
        let row_blocks = b.op2(OP_IMUL, u32_ty, hdr.row, n_blocks);
        let row_bytes = b.op2(OP_IMUL, u32_ty, row_blocks, c176);
        let row_base = b.op2(OP_IADD, u32_ty, hdr.w_off, row_bytes);

        b.store(sub_var, hdr.tid);
        for &sv in &sum_vars {
            b.store(sv, f0);
        }

        let s_hdr = b.id();
        let s_body = b.id();
        let s_cont = b.id();
        let s_exit = b.id();
        b.branch(s_hdr);
        b.label(s_hdr);
        let sub = b.load(u32_ty, sub_var);
        let s_cond = b.op2(OP_ULESS_THAN, bool_ty, sub, total_subs);
        b.loop_merge(s_exit, s_cont);
        b.branch_cond(s_cond, s_body, s_exit);

        b.label(s_body);
        let blk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, sub, c3);
        let j = b.op2(OP_BITWISE_AND, u32_ty, sub, c7);
        let blk_bytes = b.op2(OP_IMUL, u32_ty, blk, c176);
        let blk_off = b.op2(OP_IADD, u32_ty, row_base, blk_bytes);

        let d_f32 = emit_load_f16_as_f32(
            &mut b,
            glsl,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            f32_ty,
            vec2_ty,
            c0,
            c1,
            c2,
            c3,
            c8,
            c255,
            blk_off,
        );
        let dmin_off = b.op2(OP_IADD, u32_ty, blk_off, c2);
        let dmin_f32 = emit_load_f16_as_f32(
            &mut b,
            glsl,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            f32_ty,
            vec2_ty,
            c0,
            c1,
            c2,
            c3,
            c8,
            c255,
            dmin_off,
        );
        let scales_base = b.op2(OP_IADD, u32_ty, blk_off, c4);
        let (sc_u, m_u) = emit_k4_scale_min(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            bool_ty,
            c0,
            c2,
            c3,
            c4,
            c6,
            c8,
            c15,
            c63,
            c255,
            scales_base,
            j,
            sc_var,
            m_var,
        );
        let sc_f = b.op1(OP_CONVERT_UTOF, f32_ty, sc_u);
        let m_f = b.op1(OP_CONVERT_UTOF, f32_ty, m_u);
        let d_sc = b.op2(OP_FMUL, f32_ty, d_f32, sc_f);
        let dmin_m = b.op2(OP_FMUL, f32_ty, dmin_f32, m_f);

        let chunk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, j, c1);
        let is_hi = b.op2(OP_BITWISE_AND, u32_ty, j, c1);
        let nib_shift = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, is_hi, c2);
        let qh_base = b.op2(OP_IADD, u32_ty, blk_off, c16);
        let qs_hdr = b.op2(OP_IADD, u32_ty, blk_off, c48);
        let chunk_off = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, chunk, c5);
        let qs_base = b.op2(OP_IADD, u32_ty, qs_hdr, chunk_off);
        let x_off = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, sub, c5);
        let x_bases: Vec<u32> = (0..tile_t)
            .map(|t| b.op2(OP_IADD, u32_ty, hdr.x_tok_bases[t], x_off))
            .collect();

        b.store(l_var, c0);
        for t in 0..tile_t {
            b.store(sum_qx_vars[t], f0);
            b.store(sum_x_vars[t], f0);
        }
        let l_hdr = b.id();
        let l_body = b.id();
        let l_cont = b.id();
        let l_exit = b.id();
        b.branch(l_hdr);
        b.label(l_hdr);
        let l = b.load(u32_ty, l_var);
        let l_cond = b.op2(OP_ULESS_THAN, bool_ty, l, c32);
        b.loop_merge(l_exit, l_cont);
        b.branch_cond(l_cond, l_body, l_exit);

        b.label(l_body);
        let q_off = b.op2(OP_IADD, u32_ty, qs_base, l);
        let qb = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            q_off,
        );
        let q_shifted = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, qb, nib_shift);
        let lo4 = b.op2(OP_BITWISE_AND, u32_ty, q_shifted, c15);

        let qh_off = b.op2(OP_IADD, u32_ty, qh_base, l);
        let qhb = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            qh_off,
        );
        let qh_sh = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, qhb, j);
        let qh_bit = b.op2(OP_BITWISE_AND, u32_ty, qh_sh, c1);
        let hi1 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, qh_bit, c4);
        let q5 = b.op2(OP_BITWISE_OR, u32_ty, lo4, hi1);
        let q5_f = b.op1(OP_CONVERT_UTOF, f32_ty, q5);

        for t in 0..tile_t {
            let x_idx = b.op2(OP_IADD, u32_ty, x_bases[t], l);
            let xp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_idx]);
            let xv = b.load(f32_ty, xp);
            let qx = b.op2(OP_FMUL, f32_ty, q5_f, xv);
            let a_qx = b.load(f32_ty, sum_qx_vars[t]);
            let a_qx2 = b.op2(OP_FADD, f32_ty, a_qx, qx);
            b.store(sum_qx_vars[t], a_qx2);
            let a_x = b.load(f32_ty, sum_x_vars[t]);
            let a_x2 = b.op2(OP_FADD, f32_ty, a_x, xv);
            b.store(sum_x_vars[t], a_x2);
        }
        b.branch(l_cont);

        b.label(l_cont);
        let nl = b.op2(OP_IADD, u32_ty, l, c1);
        b.store(l_var, nl);
        b.branch(l_hdr);
        b.label(l_exit);

        for t in 0..tile_t {
            let total_qx = b.load(f32_ty, sum_qx_vars[t]);
            let total_x = b.load(f32_ty, sum_x_vars[t]);
            let t_pos = b.op2(OP_FMUL, f32_ty, d_sc, total_qx);
            let t_neg = b.op2(OP_FMUL, f32_ty, dmin_m, total_x);
            let contrib = b.op2(OP_FSUB, f32_ty, t_pos, t_neg);
            let acc = b.load(f32_ty, sum_vars[t]);
            let acc2 = b.op2(OP_FADD, f32_ty, acc, contrib);
            b.store(sum_vars[t], acc2);
        }
        b.branch(s_cont);

        b.label(s_cont);
        let nsub = b.op2(OP_IADD, u32_ty, sub, c64);
        b.store(sub_var, nsub);
        b.branch(s_hdr);
        b.label(s_exit);

        let local_sums: Vec<u32> = sum_vars.iter().map(|&sv| b.load(f32_ty, sv)).collect();
        emit_workgroup_reduce_and_store(
            &mut b,
            hdr.tid,
            hdr.tok0,
            hdr.batch_size,
            &hdr.out_idxs,
            &local_sums,
            &sum_vars,
            s_var,
            shared_var,
            ptr_f32_wg,
            out_var,
            ptr_f32_ssbo,
            sg_vars,
            bool_ty,
            u32_ty,
            f32_ty,
            scope_wg,
            sem_wg,
        );

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Emit universal non-subgroup `T=1` `matvec_q6_k` compute shader.
    pub fn emit_matvec_q6_k_spirv() -> Vec<u32> {
        emit_matvec_q6_k_spirv_opt(false, 1)
    }

    /// Emit `matvec_q6_k` compute shader for GGML `Q6_K` (`210 B / 256` elems, 8 sub-blocks of 32).
    /// Uses pure integer `((u8 ^ 128) as i32) - 128` scale sign extension (zero `OpBitFieldSExtract`,
    /// fixing Qualcomm Adreno 840 `qglc` miscompiles) and supports `tile_t = 1` or `4`.
    pub fn emit_matvec_q6_k_spirv_opt(use_subgroups: bool, tile_t: usize) -> Vec<u32> {
        debug_assert!(tile_t == 1 || tile_t == 4);
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let i32_ty = b.type_int(32, 1);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c6 = b.const_u32(u32_ty, 6);
        let c7 = b.const_u32(u32_ty, 7);
        let c8 = b.const_u32(u32_ty, 8);
        let c15 = b.const_u32(u32_ty, 15);
        let c16 = b.const_u32(u32_ty, 16);
        let c32 = b.const_u32(u32_ty, 32);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c128 = b.const_u32(u32_ty, 128);
        let c192 = b.const_u32(u32_ty, 192);
        let c208 = b.const_u32(u32_ty, 208);
        let c210 = b.const_u32(u32_ty, 210);
        let c255 = b.const_u32(u32_ty, 255);
        let shared_len = b.const_u32(u32_ty, LOCAL_SIZE_X * (tile_t as u32));
        let ci32 = b.const_i32(i32_ty, 32);
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let arr_wg_ty = b.type_array(f32_ty, shared_len);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (w_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 0);
        let (x_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        let sub_var = b.local_var(ptr_u32_fn);
        let l_var = b.local_var(ptr_u32_fn);
        let sum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let sb_sum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let s_var = b.local_var(ptr_u32_fn);

        let hdr = emit_matvec_batch_header(
            &mut b, wg_var, lid_var, pc_var, ptr_u32_pc, uvec3_ty, u32_ty, bool_ty, tile_t,
        );

        let n_blocks = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, hdr.in_cols, c8);
        let total_subs = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, n_blocks, c3);
        let row_blocks = b.op2(OP_IMUL, u32_ty, hdr.row, n_blocks);
        let row_bytes = b.op2(OP_IMUL, u32_ty, row_blocks, c210);
        let row_base = b.op2(OP_IADD, u32_ty, hdr.w_off, row_bytes);

        b.store(sub_var, hdr.tid);
        for &sv in &sum_vars {
            b.store(sv, f0);
        }

        let s_hdr = b.id();
        let s_body = b.id();
        let s_cont = b.id();
        let s_exit = b.id();
        b.branch(s_hdr);
        b.label(s_hdr);
        let sub = b.load(u32_ty, sub_var);
        let s_cond = b.op2(OP_ULESS_THAN, bool_ty, sub, total_subs);
        b.loop_merge(s_exit, s_cont);
        b.branch_cond(s_cond, s_body, s_exit);

        b.label(s_body);
        let blk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, sub, c3);
        let j = b.op2(OP_BITWISE_AND, u32_ty, sub, c7);
        let blk_bytes = b.op2(OP_IMUL, u32_ty, blk, c210);
        let blk_off = b.op2(OP_IADD, u32_ty, row_base, blk_bytes);

        let d_off = b.op2(OP_IADD, u32_ty, blk_off, c208);
        let d_f32 = emit_load_f16_as_f32(
            &mut b,
            glsl,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            f32_ty,
            vec2_ty,
            c0,
            c1,
            c2,
            c3,
            c8,
            c255,
            d_off,
        );

        let half = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, j, c2);
        let q_grp = b.op2(OP_BITWISE_AND, u32_ty, j, c3);
        let half64 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, half, c6);
        let q_odd = b.op2(OP_BITWISE_AND, u32_ty, q_grp, c1);
        let q_odd32 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, q_odd, c5);
        let ql_rel = b.op2(OP_IADD, u32_ty, half64, q_odd32);
        let ql_base = b.op2(OP_IADD, u32_ty, blk_off, ql_rel);

        let q_hi_nib = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, q_grp, c1);
        let ql_shift = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, q_hi_nib, c2);

        let half32 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, half, c5);
        let qh_hdr = b.op2(OP_IADD, u32_ty, blk_off, c128);
        let qh_base = b.op2(OP_IADD, u32_ty, qh_hdr, half32);
        let qh_shift = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, q_grp, c1);

        let half8 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, half, c3);
        let q_grp2 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, q_grp, c1);
        let sc_hdr = b.op2(OP_IADD, u32_ty, blk_off, c192);
        let sc_rel = b.op2(OP_IADD, u32_ty, half8, q_grp2);
        let sc_base = b.op2(OP_IADD, u32_ty, sc_hdr, sc_rel);
        let sc0_u = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            sc_base,
        );
        let sc1_off = b.op2(OP_IADD, u32_ty, sc_base, c1);
        let sc1_u = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            sc1_off,
        );
        let sc0_i = emit_sign_extend_u8_to_i32(&mut b, bool_ty, i32_ty, c128, sc0_u);
        let sc0_f = b.op1(OP_CONVERT_STOF, f32_ty, sc0_i);
        let sc1_i = emit_sign_extend_u8_to_i32(&mut b, bool_ty, i32_ty, c128, sc1_u);
        let sc1_f = b.op1(OP_CONVERT_STOF, f32_ty, sc1_i);

        let x_off = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, sub, c5);
        let x_bases: Vec<u32> = (0..tile_t)
            .map(|t| b.op2(OP_IADD, u32_ty, hdr.x_tok_bases[t], x_off))
            .collect();

        b.store(l_var, c0);
        for &sbv in &sb_sum_vars {
            b.store(sbv, f0);
        }
        let l_hdr = b.id();
        let l_body = b.id();
        let l_cont = b.id();
        let l_exit = b.id();
        b.branch(l_hdr);
        b.label(l_hdr);
        let l = b.load(u32_ty, l_var);
        let l_cond = b.op2(OP_ULESS_THAN, bool_ty, l, c32);
        b.loop_merge(l_exit, l_cont);
        b.branch_cond(l_cond, l_body, l_exit);

        b.label(l_body);
        let ql_off = b.op2(OP_IADD, u32_ty, ql_base, l);
        let ql_b = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            ql_off,
        );
        let ql_sh = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, ql_b, ql_shift);
        let lo4 = b.op2(OP_BITWISE_AND, u32_ty, ql_sh, c15);

        let qh_off = b.op2(OP_IADD, u32_ty, qh_base, l);
        let qh_b = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            qh_off,
        );
        let qh_sh = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, qh_b, qh_shift);
        let hi2_raw = b.op2(OP_BITWISE_AND, u32_ty, qh_sh, c3);
        let hi2 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, hi2_raw, c4);
        let q6_u = b.op2(OP_BITWISE_OR, u32_ty, lo4, hi2);
        let q6_i_raw = b.op1(OP_BITCAST, i32_ty, q6_u);
        let q6_i = b.op2(OP_ISUB, i32_ty, q6_i_raw, ci32);
        let q6_f = b.op1(OP_CONVERT_STOF, f32_ty, q6_i);

        let is_hi16 = b.op2(OP_UGREATER_THAN_EQUAL, bool_ty, l, c16);
        let sc_f = b.select(f32_ty, is_hi16, sc1_f, sc0_f);
        let w_scaled = b.op2(OP_FMUL, f32_ty, sc_f, q6_f);

        for t in 0..tile_t {
            let x_idx = b.op2(OP_IADD, u32_ty, x_bases[t], l);
            let xp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_idx]);
            let xv = b.load(f32_ty, xp);
            let prod = b.op2(OP_FMUL, f32_ty, w_scaled, xv);
            let sb_acc = b.load(f32_ty, sb_sum_vars[t]);
            let sb_acc2 = b.op2(OP_FADD, f32_ty, sb_acc, prod);
            b.store(sb_sum_vars[t], sb_acc2);
        }
        b.branch(l_cont);

        b.label(l_cont);
        let nl = b.op2(OP_IADD, u32_ty, l, c1);
        b.store(l_var, nl);
        b.branch(l_hdr);
        b.label(l_exit);

        for t in 0..tile_t {
            let sb_sum = b.load(f32_ty, sb_sum_vars[t]);
            let scaled = b.op2(OP_FMUL, f32_ty, d_f32, sb_sum);
            let acc = b.load(f32_ty, sum_vars[t]);
            let acc2 = b.op2(OP_FADD, f32_ty, acc, scaled);
            b.store(sum_vars[t], acc2);
        }
        b.branch(s_cont);

        b.label(s_cont);
        let nsub = b.op2(OP_IADD, u32_ty, sub, c64);
        b.store(sub_var, nsub);
        b.branch(s_hdr);
        b.label(s_exit);

        let local_sums: Vec<u32> = sum_vars.iter().map(|&sv| b.load(f32_ty, sv)).collect();
        emit_workgroup_reduce_and_store(
            &mut b,
            hdr.tid,
            hdr.tok0,
            hdr.batch_size,
            &hdr.out_idxs,
            &local_sums,
            &sum_vars,
            s_var,
            shared_var,
            ptr_f32_wg,
            out_var,
            ptr_f32_ssbo,
            sg_vars,
            bool_ty,
            u32_ty,
            f32_ty,
            scope_wg,
            sem_wg,
        );

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Emit universal non-subgroup `T=1` `matvec_iq3_s` compute shader.
    pub fn emit_matvec_iq3_s_spirv() -> Vec<u32> {
        emit_matvec_iq3_s_spirv_opt(false, 1)
    }

    /// Emit `matvec_iq3_s` compute shader for GGML `IQ3_S` (`110 B / 256` elems, 8 sub-blocks of 32).
    /// Supports `tile_t = 1` (decode) and `tile_t = 4` (4-token register-blocked weight-reuse prefill).
    pub fn emit_matvec_iq3_s_spirv_opt(use_subgroups: bool, tile_t: usize) -> Vec<u32> {
        debug_assert!(tile_t == 1 || tile_t == 4);
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c7 = b.const_u32(u32_ty, 7);
        let c8 = b.const_u32(u32_ty, 8);
        let c15 = b.const_u32(u32_ty, 15);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c66 = b.const_u32(u32_ty, 66);
        let c74 = b.const_u32(u32_ty, 74);
        let c106 = b.const_u32(u32_ty, 106);
        let c110 = b.const_u32(u32_ty, 110);
        let c255 = b.const_u32(u32_ty, 255);
        let c256 = b.const_u32(u32_ty, 256);
        let shared_len = b.const_u32(u32_ty, LOCAL_SIZE_X * (tile_t as u32));
        let f0 = b.const_f32(f32_ty, 0.0);
        let f1 = b.const_f32(f32_ty, 1.0);
        let fm1 = b.const_f32(f32_ty, -1.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let arr_wg_ty = b.type_array(f32_ty, shared_len);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (w_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 0);
        let (x_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (grid_var, ptr_grid_u32) = b.ssbo_binding(u32_ty, 3);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        let sub_var = b.local_var(ptr_u32_fn);
        let l_var = b.local_var(ptr_u32_fn);
        let jj_var = b.local_var(ptr_u32_fn);
        let sum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let sb_sum_vars: Vec<u32> = (0..tile_t).map(|_| b.local_var(ptr_f32_fn)).collect();
        let s_var = b.local_var(ptr_u32_fn);

        let hdr = emit_matvec_batch_header(
            &mut b, wg_var, lid_var, pc_var, ptr_u32_pc, uvec3_ty, u32_ty, bool_ty, tile_t,
        );

        let n_blocks = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, hdr.in_cols, c8);
        let total_subs = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, n_blocks, c3);
        let row_blocks = b.op2(OP_IMUL, u32_ty, hdr.row, n_blocks);
        let row_bytes = b.op2(OP_IMUL, u32_ty, row_blocks, c110);
        let row_base = b.op2(OP_IADD, u32_ty, hdr.w_off, row_bytes);

        b.store(sub_var, hdr.tid);
        for &sv in &sum_vars {
            b.store(sv, f0);
        }

        let s_hdr = b.id();
        let s_body = b.id();
        let s_cont = b.id();
        let s_exit = b.id();
        b.branch(s_hdr);
        b.label(s_hdr);
        let sub = b.load(u32_ty, sub_var);
        let s_cond = b.op2(OP_ULESS_THAN, bool_ty, sub, total_subs);
        b.loop_merge(s_exit, s_cont);
        b.branch_cond(s_cond, s_body, s_exit);

        b.label(s_body);
        let blk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, sub, c3);
        let ib32 = b.op2(OP_BITWISE_AND, u32_ty, sub, c7);
        let blk_bytes = b.op2(OP_IMUL, u32_ty, blk, c110);
        let blk_off = b.op2(OP_IADD, u32_ty, row_base, blk_bytes);

        let d_f32 = emit_load_f16_as_f32(
            &mut b,
            glsl,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            f32_ty,
            vec2_ty,
            c0,
            c1,
            c2,
            c3,
            c8,
            c255,
            blk_off,
        );
        let qh_hdr = b.op2(OP_IADD, u32_ty, blk_off, c66);
        let qh_off = b.op2(OP_IADD, u32_ty, qh_hdr, ib32);
        let qh_b = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            qh_off,
        );
        let sc_hdr = b.op2(OP_IADD, u32_ty, blk_off, c106);
        let sc_idx = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, ib32, c1);
        let sc_off = b.op2(OP_IADD, u32_ty, sc_hdr, sc_idx);
        let sc_byte = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            sc_off,
        );
        let sc_hi = b.op2(OP_BITWISE_AND, u32_ty, ib32, c1);
        let sc_shift = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, sc_hi, c2);
        let sc_sh = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, sc_byte, sc_shift);
        let sc_nib = b.op2(OP_BITWISE_AND, u32_ty, sc_sh, c15);
        let sc2 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, sc_nib, c1);
        let sc_mult_u = b.op2(OP_IADD, u32_ty, sc2, c1);
        let sc_mult_f = b.op1(OP_CONVERT_UTOF, f32_ty, sc_mult_u);
        let db = b.op2(OP_FMUL, f32_ty, d_f32, sc_mult_f);

        let qs_hdr = b.op2(OP_IADD, u32_ty, blk_off, c2);
        let ib_q_off = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, ib32, c3);
        let qs_base = b.op2(OP_IADD, u32_ty, qs_hdr, ib_q_off);
        let sig_hdr = b.op2(OP_IADD, u32_ty, blk_off, c74);
        let ib_s_off = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, ib32, c2);
        let sig_base = b.op2(OP_IADD, u32_ty, sig_hdr, ib_s_off);
        let x_off = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, sub, c5);
        let x_bases: Vec<u32> = (0..tile_t)
            .map(|t| b.op2(OP_IADD, u32_ty, hdr.x_tok_bases[t], x_off))
            .collect();

        b.store(l_var, c0);
        for &sbv in &sb_sum_vars {
            b.store(sbv, f0);
        }
        let l_hdr = b.id();
        let l_body = b.id();
        let l_cont = b.id();
        let l_exit = b.id();
        b.branch(l_hdr);
        b.label(l_hdr);
        let l = b.load(u32_ty, l_var);
        let l_cond = b.op2(OP_ULESS_THAN, bool_ty, l, c4);
        b.loop_merge(l_exit, l_cont);
        b.branch_cond(l_cond, l_body, l_exit);

        b.label(l_body);
        let two_l = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, l, c1);
        let q0_off = b.op2(OP_IADD, u32_ty, qs_base, two_l);
        let q1_off = b.op2(OP_IADD, u32_ty, q0_off, c1);
        let q0 = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            q0_off,
        );
        let q1 = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            q1_off,
        );
        let sh1 = b.op2(OP_ISUB, u32_ty, c8, two_l);
        let sh2 = b.op2(OP_ISUB, u32_ty, c7, two_l);
        let qh1_sh = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, qh_b, sh1);
        let qh1_bit = b.op2(OP_BITWISE_AND, u32_ty, qh1_sh, c256);
        let idx1 = b.op2(OP_BITWISE_OR, u32_ty, q0, qh1_bit);
        let qh2_sh = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, qh_b, sh2);
        let qh2_bit = b.op2(OP_BITWISE_AND, u32_ty, qh2_sh, c256);
        let idx2 = b.op2(OP_BITWISE_OR, u32_ty, q1, qh2_bit);

        let g1_ptr = b.access_chain(ptr_grid_u32, grid_var, &[c0, idx1]);
        let g2_ptr = b.access_chain(ptr_grid_u32, grid_var, &[c0, idx2]);
        let g1 = b.load(u32_ty, g1_ptr);
        let g2 = b.load(u32_ty, g2_ptr);

        let sig_off = b.op2(OP_IADD, u32_ty, sig_base, l);
        let sig = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            sig_off,
        );
        let l8 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, l, c3);
        let xl_bases: Vec<u32> = (0..tile_t)
            .map(|t| b.op2(OP_IADD, u32_ty, x_bases[t], l8))
            .collect();

        b.store(jj_var, c0);
        let j_hdr = b.id();
        let j_body = b.id();
        let j_cont = b.id();
        let j_exit = b.id();
        b.branch(j_hdr);
        b.label(j_hdr);
        let jj = b.load(u32_ty, jj_var);
        let j_cond = b.op2(OP_ULESS_THAN, bool_ty, jj, c4);
        b.loop_merge(j_exit, j_cont);
        b.branch_cond(j_cond, j_body, j_exit);

        b.label(j_body);
        let bsh = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, jj, c3);
        let g1_sh = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, g1, bsh);
        let g1_u8 = b.op2(OP_BITWISE_AND, u32_ty, g1_sh, c255);
        let v1_f = b.op1(OP_CONVERT_UTOF, f32_ty, g1_u8);

        let g2_sh = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, g2, bsh);
        let g2_u8 = b.op2(OP_BITWISE_AND, u32_ty, g2_sh, c255);
        let v2_f = b.op1(OP_CONVERT_UTOF, f32_ty, g2_u8);

        let sig1_sh = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, sig, jj);
        let sig1_b = b.op2(OP_BITWISE_AND, u32_ty, sig1_sh, c1);
        let neg1 = b.op2(OP_INOT_EQUAL, bool_ty, sig1_b, c0);
        let s1 = b.select(f32_ty, neg1, fm1, f1);

        let jjp4 = b.op2(OP_IADD, u32_ty, jj, c4);
        let sig2_sh = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, sig, jjp4);
        let sig2_b = b.op2(OP_BITWISE_AND, u32_ty, sig2_sh, c1);
        let neg2 = b.op2(OP_INOT_EQUAL, bool_ty, sig2_b, c0);
        let s2 = b.select(f32_ty, neg2, fm1, f1);

        let w1 = b.op2(OP_FMUL, f32_ty, v1_f, s1);
        let w2 = b.op2(OP_FMUL, f32_ty, v2_f, s2);
        for t in 0..tile_t {
            let x1_idx = b.op2(OP_IADD, u32_ty, xl_bases[t], jj);
            let x2_idx = b.op2(OP_IADD, u32_ty, x1_idx, c4);
            let x1p = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x1_idx]);
            let x2p = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x2_idx]);
            let x1v = b.load(f32_ty, x1p);
            let x2v = b.load(f32_ty, x2p);
            let p1 = b.op2(OP_FMUL, f32_ty, w1, x1v);
            let p2 = b.op2(OP_FMUL, f32_ty, w2, x2v);
            let p12 = b.op2(OP_FADD, f32_ty, p1, p2);
            let sb_acc = b.load(f32_ty, sb_sum_vars[t]);
            let sb_acc2 = b.op2(OP_FADD, f32_ty, sb_acc, p12);
            b.store(sb_sum_vars[t], sb_acc2);
        }
        b.branch(j_cont);

        b.label(j_cont);
        let njj = b.op2(OP_IADD, u32_ty, jj, c1);
        b.store(jj_var, njj);
        b.branch(j_hdr);
        b.label(j_exit);

        b.branch(l_cont);
        b.label(l_cont);
        let nl = b.op2(OP_IADD, u32_ty, l, c1);
        b.store(l_var, nl);
        b.branch(l_hdr);
        b.label(l_exit);

        for t in 0..tile_t {
            let sb_sum = b.load(f32_ty, sb_sum_vars[t]);
            let scaled = b.op2(OP_FMUL, f32_ty, db, sb_sum);
            let acc = b.load(f32_ty, sum_vars[t]);
            let acc2 = b.op2(OP_FADD, f32_ty, acc, scaled);
            b.store(sum_vars[t], acc2);
        }
        b.branch(s_cont);

        b.label(s_cont);
        let nsub = b.op2(OP_IADD, u32_ty, sub, c64);
        b.store(sub_var, nsub);
        b.branch(s_hdr);
        b.label(s_exit);

        let local_sums: Vec<u32> = sum_vars.iter().map(|&sv| b.load(f32_ty, sv)).collect();
        emit_workgroup_reduce_and_store(
            &mut b,
            hdr.tid,
            hdr.tok0,
            hdr.batch_size,
            &hdr.out_idxs,
            &local_sums,
            &sum_vars,
            s_var,
            shared_var,
            ptr_f32_wg,
            out_var,
            ptr_f32_ssbo,
            sg_vars,
            bool_ty,
            u32_ty,
            f32_ty,
            scope_wg,
            sem_wg,
        );

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Emit `kv_dot_q2_0_lloyd` compute shader for TurboQuant 2-bit Gaussian
    /// Lloyd-Max KV blocks (`18 B / 64` elems: `f16 d` + `16 × u8` crumbs mapped
    /// via `[-1.5104, -0.4528, +0.4528, +1.5104]`).
    pub fn emit_kv_dot_q2_0_lloyd_spirv() -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c6 = b.const_u32(u32_ty, 6);
        let c8 = b.const_u32(u32_ty, 8);
        let c16 = b.const_u32(u32_ty, 16);
        let c18 = b.const_u32(u32_ty, 18);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c255 = b.const_u32(u32_ty, 255);
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        const LLOYD_Q2_LUT: [f32; 4] = [-1.5104, -0.4528, 0.4528, 1.5104];
        let lut_elems: Vec<u32> = LLOYD_Q2_LUT
            .iter()
            .map(|&v| b.const_f32(f32_ty, v))
            .collect();
        let lut_ty = b.type_array(f32_ty, c4);
        let lut_const = b.const_composite(lut_ty, &lut_elems);
        let ptr_lut_fn = b.type_ptr(SC_FUNCTION, lut_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);
        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);

        let arr_wg_ty = b.type_array(f32_ty, c64);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let (w_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 0);
        let (x_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 3);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);

        let main_fn = b.begin_main(void_ty, fn_ty);
        let lut_var = b.local_var(ptr_lut_fn);
        let blk_var = b.local_var(ptr_u32_fn);
        let k_var = b.local_var(ptr_u32_fn);
        let sum_var = b.local_var(ptr_f32_fn);
        let bsum_var = b.local_var(ptr_f32_fn);
        let stride_var = b.local_var(ptr_u32_fn);

        b.store(lut_var, lut_const);

        let wg_vec = b.load(uvec3_ty, wg_var);
        let row = b.extract(u32_ty, wg_vec, 0);
        let lid_vec = b.load(uvec3_ty, lid_var);
        let tid = b.extract(u32_ty, lid_vec, 0);

        let p0 = b.access_chain(ptr_u32_pc, pc_var, &[c0]);
        let out_rows = b.load(u32_ty, p0);
        let p1 = b.access_chain(ptr_u32_pc, pc_var, &[c1]);
        let in_cols = b.load(u32_ty, p1);
        let p2 = b.access_chain(ptr_u32_pc, pc_var, &[c2]);
        let w_byte_off = b.load(u32_ty, p2);

        let row_ok = b.op2(OP_ULESS_THAN, bool_ty, row, out_rows);
        let ok_lbl = b.id();
        let done_lbl = b.id();
        b.selection_merge(done_lbl);
        b.branch_cond(row_ok, ok_lbl, done_lbl);

        b.label(ok_lbl);
        let n_blocks = b.op2(OP_UDIV, u32_ty, in_cols, c64);
        let row_blocks = b.op2(OP_IMUL, u32_ty, row, n_blocks);
        let row_bytes = b.op2(OP_IMUL, u32_ty, row_blocks, c18);
        let row_base = b.op2(OP_IADD, u32_ty, w_byte_off, row_bytes);

        b.store(blk_var, tid);
        b.store(sum_var, f0);

        let b_hdr = b.id();
        let b_body = b.id();
        let b_cont = b.id();
        let b_exit = b.id();
        b.branch(b_hdr);
        b.label(b_hdr);
        let blk = b.load(u32_ty, blk_var);
        let b_cond = b.op2(OP_ULESS_THAN, bool_ty, blk, n_blocks);
        b.loop_merge(b_exit, b_cont);
        b.branch_cond(b_cond, b_body, b_exit);

        b.label(b_body);
        let blk_bytes = b.op2(OP_IMUL, u32_ty, blk, c18);
        let blk_off = b.op2(OP_IADD, u32_ty, row_base, blk_bytes);
        let d_f32 = emit_load_f16_as_f32(
            &mut b,
            glsl,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            f32_ty,
            vec2_ty,
            c0,
            c1,
            c2,
            c3,
            c8,
            c255,
            blk_off,
        );
        let q_base = b.op2(OP_IADD, u32_ty, blk_off, c2);
        let x_base = b.op2(OP_IMUL, u32_ty, blk, c64);

        b.store(k_var, c0);
        b.store(bsum_var, f0);
        let k_hdr = b.id();
        let k_body = b.id();
        let k_cont = b.id();
        let k_exit = b.id();
        b.branch(k_hdr);
        b.label(k_hdr);
        let k = b.load(u32_ty, k_var);
        let k_cond = b.op2(OP_ULESS_THAN, bool_ty, k, c16);
        b.loop_merge(k_exit, k_cont);
        b.branch_cond(k_cond, k_body, k_exit);

        b.label(k_body);
        let qb_off = b.op2(OP_IADD, u32_ty, q_base, k);
        let packed = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            qb_off,
        );
        let k4 = b.op2(OP_IMUL, u32_ty, k, c4);
        let x0_idx = b.op2(OP_IADD, u32_ty, x_base, k4);
        let x1_idx = b.op2(OP_IADD, u32_ty, x0_idx, c1);
        let x2_idx = b.op2(OP_IADD, u32_ty, x0_idx, c2);
        let x3_idx = b.op2(OP_IADD, u32_ty, x0_idx, c3);

        let q0 = b.op2(OP_BITWISE_AND, u32_ty, packed, c3);
        let s1 = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, packed, c2);
        let q1 = b.op2(OP_BITWISE_AND, u32_ty, s1, c3);
        let s2 = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, packed, c4);
        let q2 = b.op2(OP_BITWISE_AND, u32_ty, s2, c3);
        let q3 = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, packed, c6);

        let l0 = b.access_chain(ptr_f32_fn, lut_var, &[q0]);
        let l1 = b.access_chain(ptr_f32_fn, lut_var, &[q1]);
        let l2 = b.access_chain(ptr_f32_fn, lut_var, &[q2]);
        let l3 = b.access_chain(ptr_f32_fn, lut_var, &[q3]);
        let c_0 = b.load(f32_ty, l0);
        let c_1 = b.load(f32_ty, l1);
        let c_2 = b.load(f32_ty, l2);
        let c_3 = b.load(f32_ty, l3);

        let xp0 = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x0_idx]);
        let xp1 = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x1_idx]);
        let xp2 = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x2_idx]);
        let xp3 = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x3_idx]);
        let xv0 = b.load(f32_ty, xp0);
        let xv1 = b.load(f32_ty, xp1);
        let xv2 = b.load(f32_ty, xp2);
        let xv3 = b.load(f32_ty, xp3);

        let p_0 = b.op2(OP_FMUL, f32_ty, c_0, xv0);
        let p_1 = b.op2(OP_FMUL, f32_ty, c_1, xv1);
        let p_2 = b.op2(OP_FMUL, f32_ty, c_2, xv2);
        let p_3 = b.op2(OP_FMUL, f32_ty, c_3, xv3);
        let p01 = b.op2(OP_FADD, f32_ty, p_0, p_1);
        let p23 = b.op2(OP_FADD, f32_ty, p_2, p_3);
        let p_all = b.op2(OP_FADD, f32_ty, p01, p23);
        let bacc = b.load(f32_ty, bsum_var);
        let bacc2 = b.op2(OP_FADD, f32_ty, bacc, p_all);
        b.store(bsum_var, bacc2);
        b.branch(k_cont);

        b.label(k_cont);
        let nk = b.op2(OP_IADD, u32_ty, k, c1);
        b.store(k_var, nk);
        b.branch(k_hdr);
        b.label(k_exit);

        let bsum = b.load(f32_ty, bsum_var);
        let scaled = b.op2(OP_FMUL, f32_ty, d_f32, bsum);
        let acc = b.load(f32_ty, sum_var);
        let acc2 = b.op2(OP_FADD, f32_ty, acc, scaled);
        b.store(sum_var, acc2);
        b.branch(b_cont);

        b.label(b_cont);
        let nblk = b.op2(OP_IADD, u32_ty, blk, c64);
        b.store(blk_var, nblk);
        b.branch(b_hdr);
        b.label(b_exit);

        let local_sum = b.load(f32_ty, sum_var);
        emit_workgroup_reduce_and_store(
            &mut b,
            tid,
            c0,
            c1,
            &[row],
            &[local_sum],
            &[sum_var],
            stride_var,
            shared_var,
            ptr_f32_wg,
            out_var,
            ptr_f32_ssbo,
            None,
            bool_ty,
            u32_ty,
            f32_ty,
            scope_wg,
            sem_wg,
        );
        b.branch(done_lbl);

        b.label(done_lbl);
        b.end_main();
        b.entry_point(main_fn, &[wg_var, lid_var]);
        b.finish()
    }

    /// Fast 1-SSBO-load `f16 -> f32` scale reader for 2-byte-aligned GGML blocks (`Q8_0`, `Q4_0`)
    /// inside a 4-byte-aligned `uint[]` SSBO: `byte_off % 2 == 0` guarantees the 16-bit half
    /// never crosses a 32-bit word boundary.
    #[allow(clippy::too_many_arguments)]
    fn emit_load_f16_even_aligned(
        b: &mut SpirvBuilder,
        glsl: u32,
        ssbo_var: u32,
        ptr_u32_ssbo: u32,
        u32_ty: u32,
        f32_ty: u32,
        vec2_ty: u32,
        c0: u32,
        c2: u32,
        c3: u32,
        byte_off: u32,
    ) -> u32 {
        let word_idx = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, byte_off, c2);
        let half_sel = b.op2(OP_BITWISE_AND, u32_ty, byte_off, c2);
        let shift = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, half_sel, c3);
        let ptr = b.access_chain(ptr_u32_ssbo, ssbo_var, &[c0, word_idx]);
        let word = b.load(u32_ty, ptr);
        let h16 = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, word, shift);
        let unpacked = b.glsl(glsl, GLSL_UNPACK_HALF_2X16, vec2_ty, &[h16]);
        b.extract(f32_ty, unpacked, 0)
    }

    /// Clamp `val` to `[lo, hi]` using ordered comparisons (`OP_FORD_GREATER_THAN` + `OpSelect`)
    /// so `GLSL_TANH` never hits overflow/NaN on extreme mobile GPU inputs.
    fn emit_clamp_f32(
        b: &mut SpirvBuilder,
        bool_ty: u32,
        f32_ty: u32,
        val: u32,
        lo: u32,
        hi: u32,
    ) -> u32 {
        let gt_hi = b.op2(OP_FORD_GREATER_THAN, bool_ty, val, hi);
        let c1 = b.select(f32_ty, gt_hi, hi, val);
        let lo_gt = b.op2(OP_FORD_GREATER_THAN, bool_ty, lo, c1);
        b.select(f32_ty, lo_gt, lo, c1)
    }

    /// Emit `geglu_mul_f32` compute shader for Gemma 3 GEGLU FFN:
    /// - Binding 0: `gate: float[]`, Binding 1: `up: float[]`, Binding 2: `out: float[]`
    /// - Push constants: `{ n }`
    /// - `out[i] = 0.5 * g * (1 + tanh(clamp(0.7978845608 * (g + 0.044715 * g^3), -20, 20))) * u`
    pub fn emit_geglu_mul_f32_spirv() -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let f_half = b.const_f32(f32_ty, 0.5);
        let f_one = b.const_f32(f32_ty, 1.0);
        let f_sqrt_2_pi = b.const_f32(f32_ty, 0.797_884_6);
        let f_cubic = b.const_f32(f32_ty, 0.044_715);
        let f_neg20 = b.const_f32(f32_ty, -20.0);
        let f_pos20 = b.const_f32(f32_ty, 20.0);

        let (gate_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 0);
        let (up_var, _) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let gid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_GLOBAL_INVOCATION_ID);

        let main_fn = b.begin_main(void_ty, fn_ty);
        let gid_vec = b.load(uvec3_ty, gid_var);
        let idx = b.extract(u32_ty, gid_vec, 0);
        let n_ptr = b.access_chain(ptr_u32_pc, pc_var, &[c0]);
        let n = b.load(u32_ty, n_ptr);
        let in_bounds = b.op2(OP_ULESS_THAN, bool_ty, idx, n);

        let then_lbl = b.id();
        let merge_lbl = b.id();
        b.selection_merge(merge_lbl);
        b.branch_cond(in_bounds, then_lbl, merge_lbl);

        b.label(then_lbl);
        let g_ptr = b.access_chain(ptr_f32_ssbo, gate_var, &[c0, idx]);
        let u_ptr = b.access_chain(ptr_f32_ssbo, up_var, &[c0, idx]);
        let o_ptr = b.access_chain(ptr_f32_ssbo, out_var, &[c0, idx]);
        let g = b.load(f32_ty, g_ptr);
        let u = b.load(f32_ty, u_ptr);
        let g2 = b.op2(OP_FMUL, f32_ty, g, g);
        let g3 = b.op2(OP_FMUL, f32_ty, g2, g);
        let cg3 = b.op2(OP_FMUL, f32_ty, f_cubic, g3);
        let g_plus = b.op2(OP_FADD, f32_ty, g, cg3);
        let inner = b.op2(OP_FMUL, f32_ty, f_sqrt_2_pi, g_plus);
        let clamped = emit_clamp_f32(&mut b, bool_ty, f32_ty, inner, f_neg20, f_pos20);
        let t = b.glsl(glsl, GLSL_TANH, f32_ty, &[clamped]);
        let one_plus_t = b.op2(OP_FADD, f32_ty, f_one, t);
        let half_g = b.op2(OP_FMUL, f32_ty, f_half, g);
        let gelu = b.op2(OP_FMUL, f32_ty, half_g, one_plus_t);
        let prod = b.op2(OP_FMUL, f32_ty, gelu, u);
        b.store(o_ptr, prod);
        b.branch(merge_lbl);

        b.label(merge_lbl);
        b.end_main();
        b.entry_point(main_fn, &[gid_var]);
        b.finish()
    }

    /// Emit in-place `logit_softcap_f32` compute shader:
    /// - Binding 0: `logits: float[]`
    /// - Push constants: `{ n, cap_bits }`
    pub fn emit_logit_softcap_f32_spirv() -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let f_neg20 = b.const_f32(f32_ty, -20.0);
        let f_pos20 = b.const_f32(f32_ty, 20.0);

        let (logits_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 0);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let gid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_GLOBAL_INVOCATION_ID);

        let main_fn = b.begin_main(void_ty, fn_ty);
        let gid_vec = b.load(uvec3_ty, gid_var);
        let idx = b.extract(u32_ty, gid_vec, 0);
        let __sv_1 = b.access_chain(ptr_u32_pc, pc_var, &[c0]);
        let n = b.load(u32_ty, __sv_1);
        let __sv_2 = b.access_chain(ptr_u32_pc, pc_var, &[c1]);
        let cap_bits = b.load(u32_ty, __sv_2);
        let cap = b.op1(OP_BITCAST, f32_ty, cap_bits);
        let in_bounds = b.op2(OP_ULESS_THAN, bool_ty, idx, n);

        let then_lbl = b.id();
        let merge_lbl = b.id();
        b.selection_merge(merge_lbl);
        b.branch_cond(in_bounds, then_lbl, merge_lbl);

        b.label(then_lbl);
        let p = b.access_chain(ptr_f32_ssbo, logits_var, &[c0, idx]);
        let v = b.load(f32_ty, p);
        let scaled = b.op2(OP_FDIV, f32_ty, v, cap);
        let clamped = emit_clamp_f32(&mut b, bool_ty, f32_ty, scaled, f_neg20, f_pos20);
        let t = b.glsl(glsl, GLSL_TANH, f32_ty, &[clamped]);
        let out = b.op2(OP_FMUL, f32_ty, cap, t);
        b.store(p, out);
        b.branch(merge_lbl);

        b.label(merge_lbl);
        b.end_main();
        b.entry_point(main_fn, &[gid_var]);
        b.finish()
    }

    /// Emit 4-row × 16-lane workgroup reduction for `MatvecQ8_0R4` and `MatvecQ4_0R4`
    /// (`LOCAL_SIZE_X = 64` = 4 independent 16-lane rows, 4 unrolled barrier steps,
    /// immune to PowerVR `sg=128 > 64` divergence).
    #[allow(clippy::too_many_arguments)]
    fn emit_r4_16lane_reduce_and_store(
        b: &mut SpirvBuilder,
        sg_vars: Option<SubgroupVars>,
        tid: u32,
        lane: u32,
        row: u32,
        out_rows: u32,
        out_elem_off: u32,
        local_sum: u32,
        shared_var: u32,
        ptr_f32_wg: u32,
        out_var: u32,
        ptr_f32_ssbo: u32,
        bool_ty: u32,
        u32_ty: u32,
        f32_ty: u32,
        scope_wg: u32,
        sem_wg: u32,
    ) {
        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c4 = b.const_u32(u32_ty, 4);

        let is_lane0 = b.op2(OP_IEQUAL, bool_ty, lane, c0);
        let in_rows = b.op2(OP_ULESS_THAN, bool_ty, row, out_rows);
        let do_store = b.op2(OP_LOGICAL_AND, bool_ty, is_lane0, in_rows);

        if let Some(sg) = sg_vars {
            // Fast path on 16-wide ARM Mali/Immortalis GPUs (`num_subgroups == 4`):
            // each 16-lane row maps 1:1 to one hardware subgroup, so a single
            // `OpGroupNonUniformFAdd` reduces all 4 rows in 1 cycle with 0 barriers
            // and 0 shared-memory traffic!
            let num_sg = b.load(u32_ty, sg.num_sg_var);
            let is_sg16 = b.op2(OP_IEQUAL, bool_ty, num_sg, c4);
            let fast_l = b.id();
            let slow_l = b.id();
            b.selection_merge(slow_l);
            b.branch_cond(is_sg16, fast_l, slow_l);

            b.label(fast_l);
            let sg_total = b.subgroup_fadd_reduce(f32_ty, sg.scope_sg, local_sum);
            let fst_t = b.id();
            let fst_m = b.id();
            b.selection_merge(fst_m);
            b.branch_cond(do_store, fst_t, fst_m);
            b.label(fst_t);
            let out_idx = b.op2(OP_IADD, u32_ty, out_elem_off, row);
            let op = b.access_chain(ptr_f32_ssbo, out_var, &[c0, out_idx]);
            b.store(op, sg_total);
            b.branch(fst_m);
            b.label(fst_m);
            b.ret();

            b.label(slow_l);
        }

        let sh_me = b.access_chain(ptr_f32_wg, shared_var, &[tid]);
        b.store(sh_me, local_sum);
        b.control_barrier(scope_wg, scope_wg, sem_wg);

        for stride in [8u32, 4, 2] {
            let c_st = b.const_u32(u32_ty, stride);
            let cond = b.op2(OP_ULESS_THAN, bool_ty, lane, c_st);
            let then_l = b.id();
            let merge_l = b.id();
            b.selection_merge(merge_l);
            b.branch_cond(cond, then_l, merge_l);
            b.label(then_l);
            let partner = b.op2(OP_IADD, u32_ty, tid, c_st);
            let sh_p = b.access_chain(ptr_f32_wg, shared_var, &[partner]);
            let a = b.load(f32_ty, sh_me);
            let bv = b.load(f32_ty, sh_p);
            let sum = b.op2(OP_FADD, f32_ty, a, bv);
            b.store(sh_me, sum);
            b.branch(merge_l);
            b.label(merge_l);
            b.control_barrier(scope_wg, scope_wg, sem_wg);
        }

        let st_then = b.id();
        let st_merge = b.id();
        b.selection_merge(st_merge);
        b.branch_cond(do_store, st_then, st_merge);
        b.label(st_then);
        let p1 = b.op2(OP_IADD, u32_ty, tid, c1);
        let a = b.load(f32_ty, sh_me);
        let __sv_3 = b.access_chain(ptr_f32_wg, shared_var, &[p1]);
        let bv = b.load(f32_ty, __sv_3);
        let total = b.op2(OP_FADD, f32_ty, a, bv);
        let out_idx = b.op2(OP_IADD, u32_ty, out_elem_off, row);
        let op = b.access_chain(ptr_f32_ssbo, out_var, &[c0, out_idx]);
        b.store(op, total);
        b.branch(st_merge);
        b.label(st_merge);
    }

    /// Emit 4-row × 16-lane word-unpacked `Q8_0` decode matvec (`groups_x = out_rows.div_ceil(4)`):
    /// - 100% lane occupancy on `in_cols = 640 / 1024 / 2048` (`40 / 64 / 128` halves across 16 lanes)
    /// - Reads 4–5 aligned `u32` words per 16-byte half-block (instead of 16 scalar byte reloads)
    /// - Reads `f16` block scale in 1 SSBO load (instead of 2)
    /// - Zero `OpBitFieldSExtract` (safe across Adreno, Mali/Immortalis, PowerVR, Xclipse)
    pub fn emit_matvec_q8_0_r4_spirv() -> Vec<u32> {
        emit_matvec_q8_0_r4_spirv_opt(false)
    }

    /// Subgroup-optional variant of [`emit_matvec_q8_0_r4_spirv`] (0-barrier 16-lane `OpGroupNonUniformFAdd`
    /// on 16-wide ARM Mali/Immortalis GPUs).
    pub fn emit_matvec_q8_0_r4_spirv_opt(use_subgroups: bool) -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let i32_ty = b.type_int(32, 1);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c8 = b.const_u32(u32_ty, 8);
        let c15 = b.const_u32(u32_ty, 15);
        let c16 = b.const_u32(u32_ty, 16);
        let c24 = b.const_u32(u32_ty, 24);
        let c34 = b.const_u32(u32_ty, 34);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c128 = b.const_u32(u32_ty, 128);
        let c255 = b.const_u32(u32_ty, 255);
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let arr_wg_ty = b.type_array(f32_ty, c64);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (w_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 0);
        let (x_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        let half_var = b.local_var(ptr_u32_fn);
        let sum_var = b.local_var(ptr_f32_fn);
        let u0_var = b.local_var(ptr_u32_fn);
        let u1_var = b.local_var(ptr_u32_fn);
        let u2_var = b.local_var(ptr_u32_fn);
        let u3_var = b.local_var(ptr_u32_fn);
        let __sv_4 = b.load(uvec3_ty, wg_var);

        let wg_x = b.extract(u32_ty, __sv_4, 0);
        let __sv_5 = b.load(uvec3_ty, lid_var);
        let tid = b.extract(u32_ty, __sv_5, 0);
        let row_in_wg = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, tid, c4);
        let lane = b.op2(OP_BITWISE_AND, u32_ty, tid, c15);
        let wg_row0 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, wg_x, c2);
        let row = b.op2(OP_IADD, u32_ty, wg_row0, row_in_wg);
        let __sv_6 = b.access_chain(ptr_u32_pc, pc_var, &[c0]);

        let out_rows = b.load(u32_ty, __sv_6);
        let __sv_7 = b.access_chain(ptr_u32_pc, pc_var, &[c1]);
        let in_cols = b.load(u32_ty, __sv_7);
        let __sv_8 = b.access_chain(ptr_u32_pc, pc_var, &[c2]);
        let w_off = b.load(u32_ty, __sv_8);
        let __sv_9 = b.access_chain(ptr_u32_pc, pc_var, &[c4]);
        let x_elem_off = b.load(u32_ty, __sv_9);
        let __sv_10 = b.access_chain(ptr_u32_pc, pc_var, &[c5]);
        let out_elem_off = b.load(u32_ty, __sv_10);

        let n_blocks = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, in_cols, c5);
        let total_halves = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, n_blocks, c1);
        let in_rows = b.op2(OP_ULESS_THAN, bool_ty, row, out_rows);
        let eff_halves = b.select(u32_ty, in_rows, total_halves, c0);
        let row_blocks = b.op2(OP_IMUL, u32_ty, row, n_blocks);
        let row_bytes = b.op2(OP_IMUL, u32_ty, row_blocks, c34);
        let row_base = b.op2(OP_IADD, u32_ty, w_off, row_bytes);

        b.store(half_var, lane);
        b.store(sum_var, f0);

        let b_hdr = b.id();
        let b_body = b.id();
        let b_cont = b.id();
        let b_exit = b.id();
        b.branch(b_hdr);
        b.label(b_hdr);
        let h_idx = b.load(u32_ty, half_var);
        let b_cond = b.op2(OP_ULESS_THAN, bool_ty, h_idx, eff_halves);
        b.loop_merge(b_exit, b_cont);
        b.branch_cond(b_cond, b_body, b_exit);

        b.label(b_body);
        let blk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, h_idx, c1);
        let h_part = b.op2(OP_BITWISE_AND, u32_ty, h_idx, c1);
        let __sv_11 = b.op2(OP_IMUL, u32_ty, blk, c34);
        let blk_off = b.op2(OP_IADD, u32_ty, row_base, __sv_11);
        let d_f32 = emit_load_f16_even_aligned(
            &mut b,
            glsl,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            f32_ty,
            vec2_ty,
            c0,
            c2,
            c3,
            blk_off,
        );
        let __sv_12 = b.op2(OP_IADD, u32_ty, blk_off, c2);
        let __sv_13 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, h_part, c4);
        let q_base = b.op2(OP_IADD, u32_ty, __sv_12, __sv_13);
        let w_base = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, q_base, c2);
        let __sv_14 = b.op2(OP_BITWISE_AND, u32_ty, q_base, c2);
        let is_unaligned = b.op2(OP_INOT_EQUAL, bool_ty, __sv_14, c0);
        let __sv_15 = b.access_chain(ptr_u32_ssbo, w_var, &[c0, w_base]);

        let w0 = b.load(u32_ty, __sv_15);
        let __sv_16 = b.op2(OP_IADD, u32_ty, w_base, c1);
        let __sv_17 = b.access_chain(ptr_u32_ssbo, w_var, &[c0, __sv_16]);
        let w1 = b.load(u32_ty, __sv_17);
        let __sv_18 = b.op2(OP_IADD, u32_ty, w_base, c2);
        let __sv_19 = b.access_chain(ptr_u32_ssbo, w_var, &[c0, __sv_18]);
        let w2 = b.load(u32_ty, __sv_19);
        let __sv_20 = b.op2(OP_IADD, u32_ty, w_base, c3);
        let __sv_21 = b.access_chain(ptr_u32_ssbo, w_var, &[c0, __sv_20]);
        let w3 = b.load(u32_ty, __sv_21);
        b.store(u0_var, w0);
        b.store(u1_var, w1);
        b.store(u2_var, w2);
        b.store(u3_var, w3);

        let unal_lbl = b.id();
        let al_merge = b.id();
        b.selection_merge(al_merge);
        b.branch_cond(is_unaligned, unal_lbl, al_merge);
        b.label(unal_lbl);
        let __sv_22 = b.op2(OP_IADD, u32_ty, w_base, c4);
        let __sv_23 = b.access_chain(ptr_u32_ssbo, w_var, &[c0, __sv_22]);
        let w4 = b.load(u32_ty, __sv_23);
        let __sv_24 = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, w0, c16);
        let __sv_25 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, w1, c16);
        let s0 = b.op2(OP_BITWISE_OR, u32_ty, __sv_24, __sv_25);
        let __sv_26 = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, w1, c16);
        let __sv_27 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, w2, c16);
        let s1 = b.op2(OP_BITWISE_OR, u32_ty, __sv_26, __sv_27);
        let __sv_28 = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, w2, c16);
        let __sv_29 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, w3, c16);
        let s2 = b.op2(OP_BITWISE_OR, u32_ty, __sv_28, __sv_29);
        let __sv_30 = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, w3, c16);
        let __sv_31 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, w4, c16);
        let s3 = b.op2(OP_BITWISE_OR, u32_ty, __sv_30, __sv_31);
        b.store(u0_var, s0);
        b.store(u1_var, s1);
        b.store(u2_var, s2);
        b.store(u3_var, s3);
        b.branch(al_merge);
        b.label(al_merge);
        let __sv_32 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, h_idx, c4);

        let x_base = b.op2(OP_IADD, u32_ty, x_elem_off, __sv_32);
        let words = [
            b.load(u32_ty, u0_var),
            b.load(u32_ty, u1_var),
            b.load(u32_ty, u2_var),
            b.load(u32_ty, u3_var),
        ];
        let shifts = [c0, c8, c16, c24];
        let mut bsum = f0;
        for (wi, &word) in words.iter().enumerate() {
            for (bi, &sh) in shifts.iter().enumerate() {
                let raw_b = if bi == 0 {
                    b.op2(OP_BITWISE_AND, u32_ty, word, c255)
                } else if bi == 3 {
                    b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, word, sh)
                } else {
                    let s = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, word, sh);
                    b.op2(OP_BITWISE_AND, u32_ty, s, c255)
                };
                let q_i32 = emit_sign_extend_u8_to_i32(&mut b, bool_ty, i32_ty, c128, raw_b);
                let q_f32 = b.op1(OP_CONVERT_STOF, f32_ty, q_i32);
                let k_off = b.const_u32(u32_ty, (wi * 4 + bi) as u32);
                let x_idx = b.op2(OP_IADD, u32_ty, x_base, k_off);
                let __sv_33 = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_idx]);
                let xv = b.load(f32_ty, __sv_33);
                let prod = b.op2(OP_FMUL, f32_ty, q_f32, xv);
                bsum = if wi == 0 && bi == 0 {
                    prod
                } else {
                    b.op2(OP_FADD, f32_ty, bsum, prod)
                };
            }
        }
        let scaled = b.op2(OP_FMUL, f32_ty, d_f32, bsum);
        let acc = b.load(f32_ty, sum_var);
        let __sv_34 = b.op2(OP_FADD, f32_ty, acc, scaled);
        b.store(sum_var, __sv_34);
        b.branch(b_cont);

        b.label(b_cont);
        let __sv_35 = b.op2(OP_IADD, u32_ty, h_idx, c16);
        b.store(half_var, __sv_35);
        b.branch(b_hdr);
        b.label(b_exit);

        let local_sum = b.load(f32_ty, sum_var);
        emit_r4_16lane_reduce_and_store(
            &mut b,
            sg_vars,
            tid,
            lane,
            row,
            out_rows,
            out_elem_off,
            local_sum,
            shared_var,
            ptr_f32_wg,
            out_var,
            ptr_f32_ssbo,
            bool_ty,
            u32_ty,
            f32_ty,
            scope_wg,
            sem_wg,
        );

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Emit 4-row × 16-lane word-unpacked `Q4_0` decode matvec (`groups_x = out_rows.div_ceil(4)`):
    /// - 100% lane occupancy on `in_cols = 640 / 1024 / 2048` (`4×` fewer WGs on `262k lm_head`!)
    /// - Reads only 2–3 aligned `u32` words per 8-byte (16-nibble) half-block (instead of 8 byte reloads)
    /// - Reads `f16` block scale in 1 SSBO load
    pub fn emit_matvec_q4_0_r4_spirv() -> Vec<u32> {
        emit_matvec_q4_0_r4_spirv_opt(false)
    }

    /// Subgroup-optional variant of [`emit_matvec_q4_0_r4_spirv`] (0-barrier 16-lane `OpGroupNonUniformFAdd`
    /// on 16-wide ARM Mali/Immortalis GPUs).
    pub fn emit_matvec_q4_0_r4_spirv_opt(use_subgroups: bool) -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let i32_ty = b.type_int(32, 1);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c8 = b.const_u32(u32_ty, 8);
        let c15 = b.const_u32(u32_ty, 15);
        let c16 = b.const_u32(u32_ty, 16);
        let c18 = b.const_u32(u32_ty, 18);
        let c24 = b.const_u32(u32_ty, 24);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c255 = b.const_u32(u32_ty, 255);
        let ci8 = b.const_i32(i32_ty, 8);
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let arr_wg_ty = b.type_array(f32_ty, c64);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (w_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 0);
        let (x_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        let half_var = b.local_var(ptr_u32_fn);
        let sum_var = b.local_var(ptr_f32_fn);
        let u0_var = b.local_var(ptr_u32_fn);
        let u1_var = b.local_var(ptr_u32_fn);
        let __sv_36 = b.load(uvec3_ty, wg_var);

        let wg_x = b.extract(u32_ty, __sv_36, 0);
        let __sv_37 = b.load(uvec3_ty, lid_var);
        let tid = b.extract(u32_ty, __sv_37, 0);
        let row_in_wg = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, tid, c4);
        let lane = b.op2(OP_BITWISE_AND, u32_ty, tid, c15);
        let __sv_38 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, wg_x, c2);
        let row = b.op2(OP_IADD, u32_ty, __sv_38, row_in_wg);
        let __sv_39 = b.access_chain(ptr_u32_pc, pc_var, &[c0]);

        let out_rows = b.load(u32_ty, __sv_39);
        let __sv_40 = b.access_chain(ptr_u32_pc, pc_var, &[c1]);
        let in_cols = b.load(u32_ty, __sv_40);
        let __sv_41 = b.access_chain(ptr_u32_pc, pc_var, &[c2]);
        let w_off = b.load(u32_ty, __sv_41);
        let __sv_42 = b.access_chain(ptr_u32_pc, pc_var, &[c4]);
        let x_elem_off = b.load(u32_ty, __sv_42);
        let __sv_43 = b.access_chain(ptr_u32_pc, pc_var, &[c5]);
        let out_elem_off = b.load(u32_ty, __sv_43);

        let n_blocks = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, in_cols, c5);
        let total_halves = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, n_blocks, c1);
        let in_rows = b.op2(OP_ULESS_THAN, bool_ty, row, out_rows);
        let eff_halves = b.select(u32_ty, in_rows, total_halves, c0);
        let __sv_44 = b.op2(OP_IMUL, u32_ty, row, n_blocks);
        let __sv_45 = b.op2(OP_IMUL, u32_ty, __sv_44, c18);
        let row_base = b.op2(OP_IADD, u32_ty, w_off, __sv_45);

        b.store(half_var, lane);
        b.store(sum_var, f0);

        let b_hdr = b.id();
        let b_body = b.id();
        let b_cont = b.id();
        let b_exit = b.id();
        b.branch(b_hdr);
        b.label(b_hdr);
        let h_idx = b.load(u32_ty, half_var);
        let b_cond = b.op2(OP_ULESS_THAN, bool_ty, h_idx, eff_halves);
        b.loop_merge(b_exit, b_cont);
        b.branch_cond(b_cond, b_body, b_exit);

        b.label(b_body);
        let blk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, h_idx, c1);
        let h_part = b.op2(OP_BITWISE_AND, u32_ty, h_idx, c1);
        let __sv_46 = b.op2(OP_IMUL, u32_ty, blk, c18);
        let blk_off = b.op2(OP_IADD, u32_ty, row_base, __sv_46);
        let d_f32 = emit_load_f16_even_aligned(
            &mut b,
            glsl,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            f32_ty,
            vec2_ty,
            c0,
            c2,
            c3,
            blk_off,
        );
        let h8 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, h_part, c3);
        let __sv_47 = b.op2(OP_IADD, u32_ty, blk_off, c2);
        let q_base = b.op2(OP_IADD, u32_ty, __sv_47, h8);
        let w_base = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, q_base, c2);
        let __sv_48 = b.op2(OP_BITWISE_AND, u32_ty, q_base, c2);
        let is_unaligned = b.op2(OP_INOT_EQUAL, bool_ty, __sv_48, c0);
        let __sv_49 = b.access_chain(ptr_u32_ssbo, w_var, &[c0, w_base]);

        let w0 = b.load(u32_ty, __sv_49);
        let __sv_50 = b.op2(OP_IADD, u32_ty, w_base, c1);
        let __sv_51 = b.access_chain(ptr_u32_ssbo, w_var, &[c0, __sv_50]);
        let w1 = b.load(u32_ty, __sv_51);
        b.store(u0_var, w0);
        b.store(u1_var, w1);

        let unal_lbl = b.id();
        let al_merge = b.id();
        b.selection_merge(al_merge);
        b.branch_cond(is_unaligned, unal_lbl, al_merge);
        b.label(unal_lbl);
        let __sv_52 = b.op2(OP_IADD, u32_ty, w_base, c2);
        let __sv_53 = b.access_chain(ptr_u32_ssbo, w_var, &[c0, __sv_52]);
        let w2 = b.load(u32_ty, __sv_53);
        let __sv_54 = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, w0, c16);
        let __sv_55 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, w1, c16);
        let s0 = b.op2(OP_BITWISE_OR, u32_ty, __sv_54, __sv_55);
        let __sv_56 = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, w1, c16);
        let __sv_57 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, w2, c16);
        let s1 = b.op2(OP_BITWISE_OR, u32_ty, __sv_56, __sv_57);
        b.store(u0_var, s0);
        b.store(u1_var, s1);
        b.branch(al_merge);
        b.label(al_merge);
        let __sv_58 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, blk, c5);
        let __sv_59 = b.op2(OP_IADD, u32_ty, __sv_58, h8);

        let x_base = b.op2(OP_IADD, u32_ty, x_elem_off, __sv_59);
        let words = [b.load(u32_ty, u0_var), b.load(u32_ty, u1_var)];
        let shifts = [c0, c8, c16, c24];
        let mut bsum = f0;
        for (wi, &word) in words.iter().enumerate() {
            for (bi, &sh) in shifts.iter().enumerate() {
                let packed = if bi == 0 {
                    b.op2(OP_BITWISE_AND, u32_ty, word, c255)
                } else if bi == 3 {
                    b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, word, sh)
                } else {
                    let s = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, word, sh);
                    b.op2(OP_BITWISE_AND, u32_ty, s, c255)
                };
                let lo_u = b.op2(OP_BITWISE_AND, u32_ty, packed, c15);
                let hi_u = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, packed, c4);
                let __sv_60 = b.op1(OP_BITCAST, i32_ty, lo_u);
                let __sv_61 = b.op2(OP_ISUB, i32_ty, __sv_60, ci8);
                let lo_f = b.op1(OP_CONVERT_STOF, f32_ty, __sv_61);
                let __sv_62 = b.op1(OP_BITCAST, i32_ty, hi_u);
                let __sv_63 = b.op2(OP_ISUB, i32_ty, __sv_62, ci8);
                let hi_f = b.op1(OP_CONVERT_STOF, f32_ty, __sv_63);
                let k_off = b.const_u32(u32_ty, (wi * 4 + bi) as u32);
                let x_lo_idx = b.op2(OP_IADD, u32_ty, x_base, k_off);
                let x_hi_idx = b.op2(OP_IADD, u32_ty, x_lo_idx, c16);
                let __sv_64 = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_lo_idx]);
                let xl = b.load(f32_ty, __sv_64);
                let __sv_65 = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_hi_idx]);
                let xh = b.load(f32_ty, __sv_65);
                let __sv_66 = b.op2(OP_FMUL, f32_ty, lo_f, xl);
                let __sv_67 = b.op2(OP_FMUL, f32_ty, hi_f, xh);
                let p_both = b.op2(OP_FADD, f32_ty, __sv_66, __sv_67);
                bsum = if wi == 0 && bi == 0 {
                    p_both
                } else {
                    b.op2(OP_FADD, f32_ty, bsum, p_both)
                };
            }
        }
        let scaled = b.op2(OP_FMUL, f32_ty, d_f32, bsum);
        let acc = b.load(f32_ty, sum_var);
        let __sv_68 = b.op2(OP_FADD, f32_ty, acc, scaled);
        b.store(sum_var, __sv_68);
        b.branch(b_cont);

        b.label(b_cont);
        let __sv_69 = b.op2(OP_IADD, u32_ty, h_idx, c16);
        b.store(half_var, __sv_69);
        b.branch(b_hdr);
        b.label(b_exit);

        let local_sum = b.load(f32_ty, sum_var);
        emit_r4_16lane_reduce_and_store(
            &mut b,
            sg_vars,
            tid,
            lane,
            row,
            out_rows,
            out_elem_off,
            local_sum,
            shared_var,
            ptr_f32_wg,
            out_var,
            ptr_f32_ssbo,
            bool_ty,
            u32_ty,
            f32_ty,
            scope_wg,
            sem_wg,
        );

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Emit fused per-head RMSNorm + dual-theta NeoX RoPE + optional interleaved `F16` KV ring write:
    /// - `groups_x = n_head` (Q-only, `write_kv=0`) or `n_head_kv` (K+V write, `write_kv=1`)
    /// - Binding 0: `qk: float[]` (in-place), Binding 1: `norm_w: float[]` (weight slab),
    ///   Binding 2: `v_in: float[]`, Binding 3: `kv_f16: uint[]` (`[K_f16 (hd/2) | V_f16 (hd/2)]`)
    /// - Push constants: `{ head_dim, eps_bits, w_elem_off, pos, neg_ln_step_bits, packed_kv }`
    ///   where `packed_kv = (n_kv << 24) | (write_kv_bit << 23) | kv_slot`.
    pub fn emit_gemma3_qk_norm_rope_kv_write_f16_spirv() -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c23 = b.const_u32(u32_ty, 23);
        let c24 = b.const_u32(u32_ty, 24);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c_slot_mask = b.const_u32(u32_ty, 0x007F_FFFF);
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let arr_wg_ty = b.type_array(f32_ty, c64);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (qk_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 0);
        let (w_var, _) = b.ssbo_binding(f32_ty, 1);
        let (v_var, _) = b.ssbo_binding(f32_ty, 2);
        let (kv_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 3);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);

        let main_fn = b.begin_main(void_ty, fn_ty);
        let i_var = b.local_var(ptr_u32_fn);
        let sum_var = b.local_var(ptr_f32_fn);
        let __sv_70 = b.load(uvec3_ty, wg_var);

        let head = b.extract(u32_ty, __sv_70, 0);
        let __sv_71 = b.load(uvec3_ty, lid_var);
        let tid = b.extract(u32_ty, __sv_71, 0);
        let __sv_72 = b.access_chain(ptr_u32_pc, pc_var, &[c0]);

        let head_dim = b.load(u32_ty, __sv_72);
        let __sv_73 = b.access_chain(ptr_u32_pc, pc_var, &[c1]);
        let __sv_74 = b.load(u32_ty, __sv_73);
        let eps = b.op1(OP_BITCAST, f32_ty, __sv_74);
        let __sv_75 = b.access_chain(ptr_u32_pc, pc_var, &[c2]);
        let w_elem_off = b.load(u32_ty, __sv_75);
        let __sv_76 = b.access_chain(ptr_u32_pc, pc_var, &[c3]);
        let pos = b.load(u32_ty, __sv_76);
        let __sv_77 = b.access_chain(ptr_u32_pc, pc_var, &[c4]);
        let __sv_78 = b.load(u32_ty, __sv_77);
        let neg_ln_step = b.op1(OP_BITCAST, f32_ty, __sv_78);
        let __sv_79 = b.access_chain(ptr_u32_pc, pc_var, &[c5]);
        let packed_kv = b.load(u32_ty, __sv_79);

        let head_base = b.op2(OP_IMUL, u32_ty, head, head_dim);
        let half = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, head_dim, c1);

        // Pass 1: per-head sum of squares
        b.store(i_var, tid);
        b.store(sum_var, f0);
        let l1_hdr = b.id();
        let l1_body = b.id();
        let l1_cont = b.id();
        let l1_exit = b.id();
        b.branch(l1_hdr);
        b.label(l1_hdr);
        let ci1 = b.load(u32_ty, i_var);
        let cond1 = b.op2(OP_ULESS_THAN, bool_ty, ci1, head_dim);
        b.loop_merge(l1_exit, l1_cont);
        b.branch_cond(cond1, l1_body, l1_exit);
        b.label(l1_body);
        let idx1 = b.op2(OP_IADD, u32_ty, head_base, ci1);
        let __sv_80 = b.access_chain(ptr_f32_ssbo, qk_var, &[c0, idx1]);
        let v1 = b.load(f32_ty, __sv_80);
        let acc1 = b.load(f32_ty, sum_var);
        let __sv_81 = b.op2(OP_FMUL, f32_ty, v1, v1);
        let __sv_82 = b.op2(OP_FADD, f32_ty, acc1, __sv_81);
        b.store(sum_var, __sv_82);
        b.branch(l1_cont);
        b.label(l1_cont);
        let __sv_83 = b.op2(OP_IADD, u32_ty, ci1, c64);
        b.store(i_var, __sv_83);
        b.branch(l1_hdr);
        b.label(l1_exit);

        let sh_me = b.access_chain(ptr_f32_wg, shared_var, &[tid]);
        let __sv_84 = b.load(f32_ty, sum_var);
        b.store(sh_me, __sv_84);
        b.control_barrier(scope_wg, scope_wg, sem_wg);
        for stride in [32u32, 16, 8, 4, 2, 1] {
            let cs = b.const_u32(u32_ty, stride);
            let cond = b.op2(OP_ULESS_THAN, bool_ty, tid, cs);
            let tl = b.id();
            let ml = b.id();
            b.selection_merge(ml);
            b.branch_cond(cond, tl, ml);
            b.label(tl);
            let partner = b.op2(OP_IADD, u32_ty, tid, cs);
            let a = b.load(f32_ty, sh_me);
            let __sv_85 = b.access_chain(ptr_f32_wg, shared_var, &[partner]);
            let bv = b.load(f32_ty, __sv_85);
            let __sv_86 = b.op2(OP_FADD, f32_ty, a, bv);
            b.store(sh_me, __sv_86);
            b.branch(ml);
            b.label(ml);
            b.control_barrier(scope_wg, scope_wg, sem_wg);
        }

        let __sv_87 = b.access_chain(ptr_f32_wg, shared_var, &[c0]);
        let total_sq = b.load(f32_ty, __sv_87);
        let dim_f = b.op1(OP_CONVERT_UTOF, f32_ty, head_dim);
        let mean_sq = b.op2(OP_FDIV, f32_ty, total_sq, dim_f);
        let __sv_88 = b.op2(OP_FADD, f32_ty, mean_sq, eps);
        let inv_rms = b.glsl(glsl, GLSL_INVERSE_SQRT, f32_ty, &[__sv_88]);

        // Pass 2: RMSNorm in-place
        b.store(i_var, tid);
        let l2_hdr = b.id();
        let l2_body = b.id();
        let l2_cont = b.id();
        let l2_exit = b.id();
        b.branch(l2_hdr);
        b.label(l2_hdr);
        let ci2 = b.load(u32_ty, i_var);
        let cond2 = b.op2(OP_ULESS_THAN, bool_ty, ci2, head_dim);
        b.loop_merge(l2_exit, l2_cont);
        b.branch_cond(cond2, l2_body, l2_exit);
        b.label(l2_body);
        let idx2 = b.op2(OP_IADD, u32_ty, head_base, ci2);
        let qkp = b.access_chain(ptr_f32_ssbo, qk_var, &[c0, idx2]);
        let w_idx = b.op2(OP_IADD, u32_ty, w_elem_off, ci2);
        let __sv_89 = b.access_chain(ptr_f32_ssbo, w_var, &[c0, w_idx]);
        let wv = b.load(f32_ty, __sv_89);
        let __sv_90 = b.load(f32_ty, qkp);
        let __sv_91 = b.op2(OP_FMUL, f32_ty, __sv_90, inv_rms);
        let norm_v = b.op2(OP_FMUL, f32_ty, __sv_91, wv);
        b.store(qkp, norm_v);
        b.branch(l2_cont);
        b.label(l2_cont);
        let __sv_92 = b.op2(OP_IADD, u32_ty, ci2, c64);
        b.store(i_var, __sv_92);
        b.branch(l2_hdr);
        b.label(l2_exit);
        b.control_barrier(scope_wg, scope_wg, sem_wg);

        // Pass 3: NeoX half-split RoPE in-place
        let pos_f = b.op1(OP_CONVERT_UTOF, f32_ty, pos);
        b.store(i_var, tid);
        let l3_hdr = b.id();
        let l3_body = b.id();
        let l3_cont = b.id();
        let l3_exit = b.id();
        b.branch(l3_hdr);
        b.label(l3_hdr);
        let ci3 = b.load(u32_ty, i_var);
        let cond3 = b.op2(OP_ULESS_THAN, bool_ty, ci3, half);
        b.loop_merge(l3_exit, l3_cont);
        b.branch_cond(cond3, l3_body, l3_exit);
        b.label(l3_body);
        let fi = b.op1(OP_CONVERT_UTOF, f32_ty, ci3);
        let __sv_93 = b.op2(OP_FMUL, f32_ty, fi, neg_ln_step);
        let inv_freq = b.glsl(glsl, GLSL_EXP, f32_ty, &[__sv_93]);
        let angle = b.op2(OP_FMUL, f32_ty, pos_f, inv_freq);
        let cos_v = b.glsl(glsl, GLSL_COS, f32_ty, &[angle]);
        let sin_v = b.glsl(glsl, GLSL_SIN, f32_ty, &[angle]);
        let lo_idx = b.op2(OP_IADD, u32_ty, head_base, ci3);
        let hi_idx = b.op2(OP_IADD, u32_ty, lo_idx, half);
        let p_lo = b.access_chain(ptr_f32_ssbo, qk_var, &[c0, lo_idx]);
        let p_hi = b.access_chain(ptr_f32_ssbo, qk_var, &[c0, hi_idx]);
        let a_v = b.load(f32_ty, p_lo);
        let b_v = b.load(f32_ty, p_hi);
        let __sv_94 = b.op2(OP_FMUL, f32_ty, a_v, cos_v);
        let __sv_95 = b.op2(OP_FMUL, f32_ty, b_v, sin_v);
        let r_lo = b.op2(OP_FSUB, f32_ty, __sv_94, __sv_95);
        let __sv_96 = b.op2(OP_FMUL, f32_ty, b_v, cos_v);
        let __sv_97 = b.op2(OP_FMUL, f32_ty, a_v, sin_v);
        let r_hi = b.op2(OP_FADD, f32_ty, __sv_96, __sv_97);
        b.store(p_lo, r_lo);
        b.store(p_hi, r_hi);
        b.branch(l3_cont);
        b.label(l3_cont);
        let __sv_98 = b.op2(OP_IADD, u32_ty, ci3, c64);
        b.store(i_var, __sv_98);
        b.branch(l3_hdr);
        b.label(l3_exit);
        let __sv_99 = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, packed_kv, c23);

        // Pass 4 (uniform across WG): write packed F16 [K | V] into kv_cache if write_kv_bit != 0
        let write_bit = b.op2(OP_BITWISE_AND, u32_ty, __sv_99, c1);
        let do_kv = b.op2(OP_INOT_EQUAL, bool_ty, write_bit, c0);
        let kv_then = b.id();
        let kv_merge = b.id();
        b.selection_merge(kv_merge);
        b.branch_cond(do_kv, kv_then, kv_merge);
        b.label(kv_then);
        b.control_barrier(scope_wg, scope_wg, sem_wg);

        let n_kv = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, packed_kv, c24);
        let kv_slot = b.op2(OP_BITWISE_AND, u32_ty, packed_kv, c_slot_mask);
        let __sv_100 = b.op2(OP_IMUL, u32_ty, kv_slot, n_kv);
        let __sv_101 = b.op2(OP_IADD, u32_ty, __sv_100, head);
        let kv_base = b.op2(OP_IMUL, u32_ty, __sv_101, head_dim);
        b.store(i_var, tid);
        let l4_hdr = b.id();
        let l4_body = b.id();
        let l4_cont = b.id();
        let l4_exit = b.id();
        b.branch(l4_hdr);
        b.label(l4_hdr);
        let cp = b.load(u32_ty, i_var);
        let cond4 = b.op2(OP_ULESS_THAN, bool_ty, cp, half);
        b.loop_merge(l4_exit, l4_cont);
        b.branch_cond(cond4, l4_body, l4_exit);
        b.label(l4_body);
        let __sv_102 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, cp, c1);
        let e0 = b.op2(OP_IADD, u32_ty, head_base, __sv_102);
        let e1 = b.op2(OP_IADD, u32_ty, e0, c1);
        let __sv_103 = b.access_chain(ptr_f32_ssbo, qk_var, &[c0, e0]);
        let k0 = b.load(f32_ty, __sv_103);
        let __sv_104 = b.access_chain(ptr_f32_ssbo, qk_var, &[c0, e1]);
        let k1 = b.load(f32_ty, __sv_104);
        let __sv_105 = b.composite_construct(vec2_ty, &[k0, k1]);
        let k_pack = b.glsl(glsl, GLSL_PACK_HALF_2X16, u32_ty, &[__sv_105]);
        let __sv_106 = b.access_chain(ptr_f32_ssbo, v_var, &[c0, e0]);
        let v0 = b.load(f32_ty, __sv_106);
        let __sv_107 = b.access_chain(ptr_f32_ssbo, v_var, &[c0, e1]);
        let v1 = b.load(f32_ty, __sv_107);
        let __sv_108 = b.composite_construct(vec2_ty, &[v0, v1]);
        let v_pack = b.glsl(glsl, GLSL_PACK_HALF_2X16, u32_ty, &[__sv_108]);
        let k_dst = b.op2(OP_IADD, u32_ty, kv_base, cp);
        let v_dst = b.op2(OP_IADD, u32_ty, k_dst, half);
        let __sv_109 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, k_dst]);
        b.store(__sv_109, k_pack);
        let __sv_110 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, v_dst]);
        b.store(__sv_110, v_pack);
        b.branch(l4_cont);
        b.label(l4_cont);
        let __sv_111 = b.op2(OP_IADD, u32_ty, cp, c64);
        b.store(i_var, __sv_111);
        b.branch(l4_hdr);
        b.label(l4_exit);
        b.branch(kv_merge);

        b.label(kv_merge);
        b.end_main();
        b.entry_point(main_fn, &[wg_var, lid_var]);
        b.finish()
    }

    /// Reduce `local_val` across all 64 workgroup invocations and write the identical
    /// sum into `out_var` (`ptr_f32_fn`).
    ///
    /// - Path A (`sg_vars.is_some()`): uses SPIR-V 1.3 `OpGroupNonUniformFAdd`:
    ///   - **0 workgroup barriers & 0 shared-memory ops** when `num_subgroups == 1`
    ///     (64-wide Qualcomm Adreno wavefronts!).
    ///   - **2 barriers** + 2..4-element `emit_unrolled_shared_sum` when `num_subgroups > 1`
    ///     (16-wide ARM Mali/Immortalis, 32-wide Xclipse/Apple).
    /// - Path B (`sg_vars.is_none()`): universal 6-stage `32..1` shared-memory tree.
    #[allow(clippy::too_many_arguments)]
    fn emit_wg_fadd_reduce_64(
        b: &mut SpirvBuilder,
        sg_vars: Option<SubgroupVars>,
        sh_red_var: u32,
        sh_me: u32,
        ptr_f32_wg: u32,
        out_var: u32,
        s_var: u32,
        tid: u32,
        local_val: u32,
        bool_ty: u32,
        u32_ty: u32,
        f32_ty: u32,
    ) {
        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        if let Some(sg) = sg_vars {
            let sg_sum = b.subgroup_fadd_reduce(f32_ty, sg.scope_sg, local_val);
            let num_sg = b.load(u32_ty, sg.num_sg_var);
            let sg_id = b.load(u32_ty, sg.sg_id_var);
            let sg_lid = b.load(u32_ty, sg.sg_lid_var);

            let is_single_sg = b.op2(OP_IEQUAL, bool_ty, num_sg, c1);
            let single_lbl = b.id();
            let multi_lbl = b.id();
            let merge_lbl = b.id();
            b.selection_merge(merge_lbl);
            b.branch_cond(is_single_sg, single_lbl, multi_lbl);

            b.label(single_lbl);
            b.store(out_var, sg_sum);
            b.branch(merge_lbl);

            b.label(multi_lbl);
            let is_lane0 = b.op2(OP_IEQUAL, bool_ty, sg_lid, c0);
            let st_t = b.id();
            let st_m = b.id();
            b.selection_merge(st_m);
            b.branch_cond(is_lane0, st_t, st_m);
            b.label(st_t);
            let sh_sg = b.access_chain(ptr_f32_wg, sh_red_var, &[sg_id]);
            b.store(sh_sg, sg_sum);
            b.branch(st_m);
            b.label(st_m);
            b.control_barrier(scope_wg, scope_wg, sem_wg);

            let total = emit_unrolled_shared_sum(
                b, sh_red_var, ptr_f32_wg, out_var, s_var, num_sg, 0, bool_ty, u32_ty, f32_ty,
            );
            b.store(out_var, total);
            // Ensure every thread reads `sh_red_var` before next loop iteration writes it.
            b.control_barrier(scope_wg, scope_wg, sem_wg);
            b.branch(merge_lbl);

            b.label(merge_lbl);
        } else {
            b.store(sh_me, local_val);
            b.control_barrier(scope_wg, scope_wg, sem_wg);
            for stride in [32u32, 16, 8, 4, 2, 1] {
                let cs = b.const_u32(u32_ty, stride);
                let cond = b.op2(OP_ULESS_THAN, bool_ty, tid, cs);
                let tl = b.id();
                let ml = b.id();
                b.selection_merge(ml);
                b.branch_cond(cond, tl, ml);
                b.label(tl);
                let partner = b.op2(OP_IADD, u32_ty, tid, cs);
                let a = b.load(f32_ty, sh_me);
                let pp = b.access_chain(ptr_f32_wg, sh_red_var, &[partner]);
                let bv = b.load(f32_ty, pp);
                let ab = b.op2(OP_FADD, f32_ty, a, bv);
                b.store(sh_me, ab);
                b.branch(ml);
                b.label(ml);
                b.control_barrier(scope_wg, scope_wg, sem_wg);
            }
            let r0p = b.access_chain(ptr_f32_wg, sh_red_var, &[c0]);
            let full = b.load(f32_ty, r0p);
            b.store(out_var, full);
        }
    }

    /// Emit GPU-resident online-softmax FlashAttention-2 decode shader over interleaved `F16` KV ring:
    /// - `groups_x = n_head`, `LOCAL_SIZE_X = 64` (supports any even `head_dim <= 256`, 2 pairs = 4 elems/thread)
    /// - Binding 0: `q: float[]`, Binding 1: `kv_f16: uint[]`, Binding 2: `attn_out: float[]`
    /// - Push constants: `{ head_dim, n_kv | (group_size << 16), start_pos, end_pos, kv_cap, attn_scale_bits }`
    pub fn emit_gemma3_flash_attn_decode_f16_spirv() -> Vec<u32> {
        emit_gemma3_flash_attn_decode_f16_spirv_opt(false)
    }

    /// Subgroup-optional variant of [`emit_gemma3_flash_attn_decode_f16_spirv`].
    pub fn emit_gemma3_flash_attn_decode_f16_spirv_opt(use_subgroups: bool) -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c16 = b.const_u32(u32_ty, 16);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c_mask16 = b.const_u32(u32_ty, 0xFFFF);
        let f0 = b.const_f32(f32_ty, 0.0);
        let f_neg_inf = b.const_f32(f32_ty, -1.0e30);
        let f_one = b.const_f32(f32_ty, 1.0);

        let arr_wg_ty = b.type_array(f32_ty, c64);
        let ptr_arr_wg = b.type_ptr(SC_WORKGROUP, arr_wg_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let shared_var = b.global_var(ptr_arr_wg, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (q_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 0);
        let (kv_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        let t_var = b.local_var(ptr_u32_fn);
        let s_var = if use_subgroups {
            b.local_var(ptr_u32_fn)
        } else {
            0
        };
        let m_var = b.local_var(ptr_f32_fn);
        let l_var = b.local_var(ptr_f32_fn);
        let q00_var = b.local_var(ptr_f32_fn);
        let q01_var = b.local_var(ptr_f32_fn);
        let q10_var = b.local_var(ptr_f32_fn);
        let q11_var = b.local_var(ptr_f32_fn);
        let a00_var = b.local_var(ptr_f32_fn);
        let a01_var = b.local_var(ptr_f32_fn);
        let a10_var = b.local_var(ptr_f32_fn);
        let a11_var = b.local_var(ptr_f32_fn);
        let dot_var = b.local_var(ptr_f32_fn);
        let red_var = b.local_var(ptr_f32_fn);
        let __sv_112 = b.load(uvec3_ty, wg_var);

        let q_head = b.extract(u32_ty, __sv_112, 0);
        let __sv_113 = b.load(uvec3_ty, lid_var);
        let tid = b.extract(u32_ty, __sv_113, 0);
        let __sv_114 = b.access_chain(ptr_u32_pc, pc_var, &[c0]);

        let head_dim = b.load(u32_ty, __sv_114);
        let __sv_115 = b.access_chain(ptr_u32_pc, pc_var, &[c1]);
        let n_kv_g = b.load(u32_ty, __sv_115);
        let __sv_116 = b.access_chain(ptr_u32_pc, pc_var, &[c2]);
        let start_pos = b.load(u32_ty, __sv_116);
        let __sv_117 = b.access_chain(ptr_u32_pc, pc_var, &[c3]);
        let end_pos = b.load(u32_ty, __sv_117);
        let __sv_118 = b.access_chain(ptr_u32_pc, pc_var, &[c4]);
        let kv_cap = b.load(u32_ty, __sv_118);
        let __sv_119 = b.access_chain(ptr_u32_pc, pc_var, &[c5]);
        let __sv_120 = b.load(u32_ty, __sv_119);
        let attn_scale = b.op1(OP_BITCAST, f32_ty, __sv_120);

        let n_kv = b.op2(OP_BITWISE_AND, u32_ty, n_kv_g, c_mask16);
        let gsize = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, n_kv_g, c16);
        let kv_head = b.op2(OP_UDIV, u32_ty, q_head, gsize);
        let half = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, head_dim, c1);
        let q_base = b.op2(OP_IMUL, u32_ty, q_head, head_dim);

        let p0 = tid;
        let p1 = b.op2(OP_IADD, u32_ty, tid, c64);
        let has_p0 = b.op2(OP_ULESS_THAN, bool_ty, p0, half);
        let has_p1 = b.op2(OP_ULESS_THAN, bool_ty, p1, half);

        b.store(q00_var, f0);
        b.store(q01_var, f0);
        b.store(q10_var, f0);
        b.store(q11_var, f0);
        b.store(a00_var, f0);
        b.store(a01_var, f0);
        b.store(a10_var, f0);
        b.store(a11_var, f0);
        b.store(m_var, f_neg_inf);
        b.store(l_var, f0);

        let lq0_t = b.id();
        let lq0_m = b.id();
        b.selection_merge(lq0_m);
        b.branch_cond(has_p0, lq0_t, lq0_m);
        b.label(lq0_t);
        let __sv_121 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, p0, c1);
        let q0_idx = b.op2(OP_IADD, u32_ty, q_base, __sv_121);
        let __sv_122 = b.access_chain(ptr_f32_ssbo, q_var, &[c0, q0_idx]);
        let __sv_123 = b.load(f32_ty, __sv_122);
        b.store(q00_var, __sv_123);
        let __sv_124 = b.op2(OP_IADD, u32_ty, q0_idx, c1);
        let __sv_125 = b.access_chain(ptr_f32_ssbo, q_var, &[c0, __sv_124]);
        let __sv_126 = b.load(f32_ty, __sv_125);
        b.store(q01_var, __sv_126);
        b.branch(lq0_m);
        b.label(lq0_m);

        let lq1_t = b.id();
        let lq1_m = b.id();
        b.selection_merge(lq1_m);
        b.branch_cond(has_p1, lq1_t, lq1_m);
        b.label(lq1_t);
        let __sv_127 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, p1, c1);
        let q1_idx = b.op2(OP_IADD, u32_ty, q_base, __sv_127);
        let __sv_128 = b.access_chain(ptr_f32_ssbo, q_var, &[c0, q1_idx]);
        let __sv_129 = b.load(f32_ty, __sv_128);
        b.store(q10_var, __sv_129);
        let __sv_130 = b.op2(OP_IADD, u32_ty, q1_idx, c1);
        let __sv_131 = b.access_chain(ptr_f32_ssbo, q_var, &[c0, __sv_130]);
        let __sv_132 = b.load(f32_ty, __sv_131);
        b.store(q11_var, __sv_132);
        b.branch(lq1_m);
        b.label(lq1_m);

        let q00 = b.load(f32_ty, q00_var);
        let q01 = b.load(f32_ty, q01_var);
        let q10 = b.load(f32_ty, q10_var);
        let q11 = b.load(f32_ty, q11_var);
        let sh_me = b.access_chain(ptr_f32_wg, shared_var, &[tid]);

        // Main online-softmax loop over `t in start_pos..end_pos`
        b.store(t_var, start_pos);
        let t_hdr = b.id();
        let t_body = b.id();
        let t_cont = b.id();
        let t_exit = b.id();
        b.branch(t_hdr);
        b.label(t_hdr);
        let t = b.load(u32_ty, t_var);
        let t_cond = b.op2(OP_ULESS_THAN, bool_ty, t, end_pos);
        b.loop_merge(t_exit, t_cont);
        b.branch_cond(t_cond, t_body, t_exit);

        b.label(t_body);
        let slot = b.op2(OP_UMOD, u32_ty, t, kv_cap);
        let __sv_133 = b.op2(OP_IMUL, u32_ty, slot, n_kv);
        let __sv_134 = b.op2(OP_IADD, u32_ty, __sv_133, kv_head);
        let kv_base = b.op2(OP_IMUL, u32_ty, __sv_134, head_dim);
        b.store(dot_var, f0);

        let dk0_t = b.id();
        let dk0_m = b.id();
        b.selection_merge(dk0_m);
        b.branch_cond(has_p0, dk0_t, dk0_m);
        b.label(dk0_t);
        let __sv_135 = b.op2(OP_IADD, u32_ty, kv_base, p0);
        let __sv_136 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, __sv_135]);
        let k0_pk = b.load(u32_ty, __sv_136);
        let k0_v = b.glsl(glsl, GLSL_UNPACK_HALF_2X16, vec2_ty, &[k0_pk]);
        let __sv_137 = b.extract(f32_ty, k0_v, 0);
        let __sv_138 = b.op2(OP_FMUL, f32_ty, q00, __sv_137);
        let __sv_139 = b.extract(f32_ty, k0_v, 1);
        let __sv_140 = b.op2(OP_FMUL, f32_ty, q01, __sv_139);
        let d0 = b.op2(OP_FADD, f32_ty, __sv_138, __sv_140);
        b.store(dot_var, d0);
        b.branch(dk0_m);
        b.label(dk0_m);

        let dk1_t = b.id();
        let dk1_m = b.id();
        b.selection_merge(dk1_m);
        b.branch_cond(has_p1, dk1_t, dk1_m);
        b.label(dk1_t);
        let __sv_141 = b.op2(OP_IADD, u32_ty, kv_base, p1);
        let __sv_142 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, __sv_141]);
        let k1_pk = b.load(u32_ty, __sv_142);
        let k1_v = b.glsl(glsl, GLSL_UNPACK_HALF_2X16, vec2_ty, &[k1_pk]);
        let __sv_143 = b.extract(f32_ty, k1_v, 0);
        let __sv_144 = b.op2(OP_FMUL, f32_ty, q10, __sv_143);
        let __sv_145 = b.extract(f32_ty, k1_v, 1);
        let __sv_146 = b.op2(OP_FMUL, f32_ty, q11, __sv_145);
        let d1 = b.op2(OP_FADD, f32_ty, __sv_144, __sv_146);
        let __sv_147 = b.load(f32_ty, dot_var);
        let __sv_148 = b.op2(OP_FADD, f32_ty, __sv_147, d1);
        b.store(dot_var, __sv_148);
        b.branch(dk1_m);
        b.label(dk1_m);
        let __sv_149 = b.load(f32_ty, dot_var);
        emit_wg_fadd_reduce_64(
            &mut b, sg_vars, shared_var, sh_me, ptr_f32_wg, red_var, s_var, tid, __sv_149, bool_ty,
            u32_ty, f32_ty,
        );
        let __sv_153 = b.load(f32_ty, red_var);
        let s = b.op2(OP_FMUL, f32_ty, __sv_153, attn_scale);
        let old_m = b.load(f32_ty, m_var);
        let s_gt_m = b.op2(OP_FORD_GREATER_THAN, bool_ty, s, old_m);
        let new_m = b.select(f32_ty, s_gt_m, s, old_m);
        let __sv_154 = b.op2(OP_FSUB, f32_ty, old_m, new_m);
        let alpha = b.glsl(glsl, GLSL_EXP, f32_ty, &[__sv_154]);
        let __sv_155 = b.op2(OP_FSUB, f32_ty, s, new_m);
        let w_attn = b.glsl(glsl, GLSL_EXP, f32_ty, &[__sv_155]);
        let __sv_156 = b.load(f32_ty, l_var);
        let __sv_157 = b.op2(OP_FMUL, f32_ty, __sv_156, alpha);
        let new_l = b.op2(OP_FADD, f32_ty, __sv_157, w_attn);
        b.store(m_var, new_m);
        b.store(l_var, new_l);

        let v_base = b.op2(OP_IADD, u32_ty, kv_base, half);
        let av0_t = b.id();
        let av0_m = b.id();
        b.selection_merge(av0_m);
        b.branch_cond(has_p0, av0_t, av0_m);
        b.label(av0_t);
        let __sv_158 = b.op2(OP_IADD, u32_ty, v_base, p0);
        let __sv_159 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, __sv_158]);
        let v0_pk = b.load(u32_ty, __sv_159);
        let v0_v = b.glsl(glsl, GLSL_UNPACK_HALF_2X16, vec2_ty, &[v0_pk]);
        let __sv_160 = b.load(f32_ty, a00_var);
        let __sv_161 = b.op2(OP_FMUL, f32_ty, __sv_160, alpha);
        let __sv_162 = b.extract(f32_ty, v0_v, 0);
        let __sv_163 = b.op2(OP_FMUL, f32_ty, w_attn, __sv_162);
        let __sv_164 = b.op2(OP_FADD, f32_ty, __sv_161, __sv_163);
        b.store(a00_var, __sv_164);
        let __sv_165 = b.load(f32_ty, a01_var);
        let __sv_166 = b.op2(OP_FMUL, f32_ty, __sv_165, alpha);
        let __sv_167 = b.extract(f32_ty, v0_v, 1);
        let __sv_168 = b.op2(OP_FMUL, f32_ty, w_attn, __sv_167);
        let __sv_169 = b.op2(OP_FADD, f32_ty, __sv_166, __sv_168);
        b.store(a01_var, __sv_169);
        b.branch(av0_m);
        b.label(av0_m);

        let av1_t = b.id();
        let av1_m = b.id();
        b.selection_merge(av1_m);
        b.branch_cond(has_p1, av1_t, av1_m);
        b.label(av1_t);
        let __sv_170 = b.op2(OP_IADD, u32_ty, v_base, p1);
        let __sv_171 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, __sv_170]);
        let v1_pk = b.load(u32_ty, __sv_171);
        let v1_v = b.glsl(glsl, GLSL_UNPACK_HALF_2X16, vec2_ty, &[v1_pk]);
        let __sv_172 = b.load(f32_ty, a10_var);
        let __sv_173 = b.op2(OP_FMUL, f32_ty, __sv_172, alpha);
        let __sv_174 = b.extract(f32_ty, v1_v, 0);
        let __sv_175 = b.op2(OP_FMUL, f32_ty, w_attn, __sv_174);
        let __sv_176 = b.op2(OP_FADD, f32_ty, __sv_173, __sv_175);
        b.store(a10_var, __sv_176);
        let __sv_177 = b.load(f32_ty, a11_var);
        let __sv_178 = b.op2(OP_FMUL, f32_ty, __sv_177, alpha);
        let __sv_179 = b.extract(f32_ty, v1_v, 1);
        let __sv_180 = b.op2(OP_FMUL, f32_ty, w_attn, __sv_179);
        let __sv_181 = b.op2(OP_FADD, f32_ty, __sv_178, __sv_180);
        b.store(a11_var, __sv_181);
        b.branch(av1_m);
        b.label(av1_m);
        b.branch(t_cont);

        b.label(t_cont);
        let __sv_182 = b.op2(OP_IADD, u32_ty, t, c1);
        b.store(t_var, __sv_182);
        b.branch(t_hdr);
        b.label(t_exit);

        let final_l = b.load(f32_ty, l_var);
        let l_pos = b.op2(OP_FORD_GREATER_THAN, bool_ty, final_l, f0);
        let __sv_183 = b.op2(OP_FDIV, f32_ty, f_one, final_l);
        let inv_l = b.select(f32_ty, l_pos, __sv_183, f0);

        let so0_t = b.id();
        let so0_m = b.id();
        b.selection_merge(so0_m);
        b.branch_cond(has_p0, so0_t, so0_m);
        b.label(so0_t);
        let __sv_184 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, p0, c1);
        let o0_idx = b.op2(OP_IADD, u32_ty, q_base, __sv_184);
        let __sv_185 = b.access_chain(ptr_f32_ssbo, out_var, &[c0, o0_idx]);
        let __sv_186 = b.load(f32_ty, a00_var);
        let __sv_187 = b.op2(OP_FMUL, f32_ty, __sv_186, inv_l);
        b.store(__sv_185, __sv_187);
        let __sv_188 = b.op2(OP_IADD, u32_ty, o0_idx, c1);
        let __sv_189 = b.access_chain(ptr_f32_ssbo, out_var, &[c0, __sv_188]);
        let __sv_190 = b.load(f32_ty, a01_var);
        let __sv_191 = b.op2(OP_FMUL, f32_ty, __sv_190, inv_l);
        b.store(__sv_189, __sv_191);
        b.branch(so0_m);
        b.label(so0_m);

        let so1_t = b.id();
        let so1_m = b.id();
        b.selection_merge(so1_m);
        b.branch_cond(has_p1, so1_t, so1_m);
        b.label(so1_t);
        let __sv_192 = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, p1, c1);
        let o1_idx = b.op2(OP_IADD, u32_ty, q_base, __sv_192);
        let __sv_193 = b.access_chain(ptr_f32_ssbo, out_var, &[c0, o1_idx]);
        let __sv_194 = b.load(f32_ty, a10_var);
        let __sv_195 = b.op2(OP_FMUL, f32_ty, __sv_194, inv_l);
        b.store(__sv_193, __sv_195);
        let __sv_196 = b.op2(OP_IADD, u32_ty, o1_idx, c1);
        let __sv_197 = b.access_chain(ptr_f32_ssbo, out_var, &[c0, __sv_196]);
        let __sv_198 = b.load(f32_ty, a11_var);
        let __sv_199 = b.op2(OP_FMUL, f32_ty, __sv_198, inv_l);
        b.store(__sv_197, __sv_199);
        b.branch(so1_m);
        b.label(so1_m);

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Shared 32-point normalized Sylvester Fast Walsh-Hadamard Transform (`H_32`)
    /// operating in-place over `sh_buf[0..head_dim]` (for any `head_dim` multiple of
    /// 32 up to 256) using all 64 workgroup invocations. Exact orthogonal involution:
    /// applying `H_32` twice reproduces the original vector to full FP32 accuracy.
    #[allow(clippy::too_many_arguments)]
    fn emit_fwht32_shared(
        b: &mut SpirvBuilder,
        u32_ty: u32,
        f32_ty: u32,
        bool_ty: u32,
        ptr_f32_wg: u32,
        sh_buf_var: u32,
        i_var: u32,
        tid: u32,
        head_dim: u32,
        half: u32,
    ) {
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c15 = b.const_u32(u32_ty, 15);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let f_inv_sqrt32 = b.const_f32(f32_ty, 1.0 / 32.0f32.sqrt());
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        for (stride, shift) in [(1u32, 0u32), (2, 1), (4, 2), (8, 3), (16, 4)] {
            let c_stride = b.const_u32(u32_ty, stride);
            let c_shift = b.const_u32(u32_ty, shift);
            let c_mask = b.const_u32(u32_ty, stride - 1);
            let c_two_s = b.const_u32(u32_ty, stride * 2);

            b.store(i_var, tid);
            let hdr = b.id();
            let body = b.id();
            let cont = b.id();
            let exit = b.id();
            b.branch(hdr);
            b.label(hdr);
            let p = b.load(u32_ty, i_var);
            let cond = b.op2(OP_ULESS_THAN, bool_ty, p, half);
            b.loop_merge(exit, cont);
            b.branch_cond(cond, body, exit);

            b.label(body);
            let blk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, p, c4);
            let lp = b.op2(OP_BITWISE_AND, u32_ty, p, c15);
            let grp = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, lp, c_shift);
            let j = b.op2(OP_BITWISE_AND, u32_ty, lp, c_mask);
            let blk_off = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, blk, c5);
            let grp_off = b.op2(OP_IMUL, u32_ty, grp, c_two_s);
            let base = b.op2(OP_IADD, u32_ty, blk_off, grp_off);
            let idx0 = b.op2(OP_IADD, u32_ty, base, j);
            let idx1 = b.op2(OP_IADD, u32_ty, idx0, c_stride);
            let p0 = b.access_chain(ptr_f32_wg, sh_buf_var, &[idx0]);
            let p1 = b.access_chain(ptr_f32_wg, sh_buf_var, &[idx1]);
            let u = b.load(f32_ty, p0);
            let v = b.load(f32_ty, p1);
            let add_v = b.op2(OP_FADD, f32_ty, u, v);
            let sub_v = b.op2(OP_FSUB, f32_ty, u, v);
            b.store(p0, add_v);
            b.store(p1, sub_v);
            b.branch(cont);

            b.label(cont);
            let next_p = b.op2(OP_IADD, u32_ty, p, c64);
            b.store(i_var, next_p);
            b.branch(hdr);
            b.label(exit);
            b.control_barrier(scope_wg, scope_wg, sem_wg);
        }

        b.store(i_var, tid);
        let nhdr = b.id();
        let nbody = b.id();
        let ncont = b.id();
        let nexit = b.id();
        b.branch(nhdr);
        b.label(nhdr);
        let idx = b.load(u32_ty, i_var);
        let ncond = b.op2(OP_ULESS_THAN, bool_ty, idx, head_dim);
        b.loop_merge(nexit, ncont);
        b.branch_cond(ncond, nbody, nexit);
        b.label(nbody);
        let ptr = b.access_chain(ptr_f32_wg, sh_buf_var, &[idx]);
        let val = b.load(f32_ty, ptr);
        let scaled = b.op2(OP_FMUL, f32_ty, val, f_inv_sqrt32);
        b.store(ptr, scaled);
        b.branch(ncont);
        b.label(ncont);
        let next_i = b.op2(OP_IADD, u32_ty, idx, c64);
        b.store(i_var, next_i);
        b.branch(nhdr);
        b.label(nexit);
        b.control_barrier(scope_wg, scope_wg, sem_wg);
    }

    /// Pack one 32-element block at `sh_buf[blk_elem_base..+32]` into `kv_var[dst_base..]`
    /// using format `fmt`:
    /// - `1` (`GsqQ4_0`): `6 u32` (`PackHalf2x16(scale, salient)`, `top_idx`, `4 × 8` nibbles)
    /// - `2` (`Q4_0`): `5 u32` (`PackHalf2x16(scale, 0)`, `4 × 8` nibbles)
    /// - `3` (`Lloyd-Max 2-bit`): `3 u32` (`PackHalf2x16(rms, 0)`, `2 × 16` 2-bit codes)
    #[allow(clippy::too_many_arguments)]
    fn emit_pack_32_block(
        b: &mut SpirvBuilder,
        glsl: u32,
        u32_ty: u32,
        f32_ty: u32,
        vec2_ty: u32,
        bool_ty: u32,
        ptr_f32_wg: u32,
        ptr_u32_ssbo: u32,
        sh_buf_var: u32,
        kv_var: u32,
        j_var: u32,
        w_var_loc: u32,
        n_var: u32,
        top_idx_var: u32,
        packed_var: u32,
        sum_var: u32,
        max_var: u32,
        sal_var: u32,
        blk_elem_base: u32,
        dst_base: u32,
        fmt: u32,
    ) {
        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c4 = b.const_u32(u32_ty, 4);
        let c8 = b.const_u32(u32_ty, 8);
        let c16 = b.const_u32(u32_ty, 16);
        let c32 = b.const_u32(u32_ty, 32);
        let f0 = b.const_f32(f32_ty, 0.0);
        let f_eps = b.const_f32(f32_ty, 1.0e-12);
        let f_one = b.const_f32(f32_ty, 1.0);
        let f_7 = b.const_f32(f32_ty, 7.0);
        let f_inv7 = b.const_f32(f32_ty, 1.0 / 7.0);
        let f_8_5 = b.const_f32(f32_ty, 8.5);
        let f_15 = b.const_f32(f32_ty, 15.0);
        let f_inv32 = b.const_f32(f32_ty, 1.0 / 32.0);
        let f_t_neg = b.const_f32(f32_ty, -0.9816);
        let f_t_pos = b.const_f32(f32_ty, 0.9816);

        let is_fmt1 = b.op2(OP_IEQUAL, bool_ty, fmt, c1);
        let f1_then = b.id();
        let f1_else = b.id();
        let f1_merge = b.id();
        b.selection_merge(f1_merge);
        b.branch_cond(is_fmt1, f1_then, f1_else);

        // --- Format 1: GSQ 4-bit + top-1 F16 salient channel (6 u32) ---
        b.label(f1_then);
        b.store(top_idx_var, c0);
        b.store(max_var, f0);
        b.store(sal_var, f0);
        b.store(j_var, c0);
        let g1_hdr = b.id();
        let g1_body = b.id();
        let g1_cont = b.id();
        let g1_exit = b.id();
        b.branch(g1_hdr);
        b.label(g1_hdr);
        let j1 = b.load(u32_ty, j_var);
        let g1_cond = b.op2(OP_ULESS_THAN, bool_ty, j1, c32);
        b.loop_merge(g1_exit, g1_cont);
        b.branch_cond(g1_cond, g1_body, g1_exit);
        b.label(g1_body);
        let idx1 = b.op2(OP_IADD, u32_ty, blk_elem_base, j1);
        let p1 = b.access_chain(ptr_f32_wg, sh_buf_var, &[idx1]);
        let v1 = b.load(f32_ty, p1);
        let av1 = b.glsl(glsl, GLSL_FABS, f32_ty, &[v1]);
        let cur_max = b.load(f32_ty, max_var);
        let better = b.op2(OP_FORD_GREATER_THAN, bool_ty, av1, cur_max);
        let new_max = b.select(f32_ty, better, av1, cur_max);
        let cur_idx = b.load(u32_ty, top_idx_var);
        let new_idx = b.select(u32_ty, better, j1, cur_idx);
        let cur_sal = b.load(f32_ty, sal_var);
        let new_sal = b.select(f32_ty, better, v1, cur_sal);
        b.store(max_var, new_max);
        b.store(top_idx_var, new_idx);
        b.store(sal_var, new_sal);
        b.branch(g1_cont);
        b.label(g1_cont);
        let nj1 = b.op2(OP_IADD, u32_ty, j1, c1);
        b.store(j_var, nj1);
        b.branch(g1_hdr);
        b.label(g1_exit);

        let top_idx = b.load(u32_ty, top_idx_var);
        let sal_val = b.load(f32_ty, sal_var);
        b.store(max_var, f0);
        b.store(j_var, c0);
        let g2_hdr = b.id();
        let g2_body = b.id();
        let g2_cont = b.id();
        let g2_exit = b.id();
        b.branch(g2_hdr);
        b.label(g2_hdr);
        let j2 = b.load(u32_ty, j_var);
        let g2_cond = b.op2(OP_ULESS_THAN, bool_ty, j2, c32);
        b.loop_merge(g2_exit, g2_cont);
        b.branch_cond(g2_cond, g2_body, g2_exit);
        b.label(g2_body);
        let idx2 = b.op2(OP_IADD, u32_ty, blk_elem_base, j2);
        let p2 = b.access_chain(ptr_f32_wg, sh_buf_var, &[idx2]);
        let v2 = b.load(f32_ty, p2);
        let av2 = b.glsl(glsl, GLSL_FABS, f32_ty, &[v2]);
        let is_top = b.op2(OP_IEQUAL, bool_ty, j2, top_idx);
        let cand_av = b.select(f32_ty, is_top, f0, av2);
        let rmax = b.load(f32_ty, max_var);
        let nrmax = b.glsl(glsl, GLSL_FMAX, f32_ty, &[rmax, cand_av]);
        b.store(max_var, nrmax);
        b.branch(g2_cont);
        b.label(g2_cont);
        let nj2 = b.op2(OP_IADD, u32_ty, j2, c1);
        b.store(j_var, nj2);
        b.branch(g2_hdr);
        b.label(g2_exit);

        let rmax_f = b.load(f32_ty, max_var);
        let g_scale = b.op2(OP_FMUL, f32_ty, rmax_f, f_inv7);
        let g_pos = b.op2(OP_FORD_GREATER_THAN, bool_ty, rmax_f, f_eps);
        let g_div = b.op2(OP_FDIV, f32_ty, f_7, rmax_f);
        let g_inv = b.select(f32_ty, g_pos, g_div, f0);
        let g_pair = b.composite_construct(vec2_ty, &[g_scale, sal_val]);
        let g_w0 = b.glsl(glsl, GLSL_PACK_HALF_2X16, u32_ty, &[g_pair]);
        let gp0 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, dst_base]);
        b.store(gp0, g_w0);
        let dst_1 = b.op2(OP_IADD, u32_ty, dst_base, c1);
        let gp1 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, dst_1]);
        b.store(gp1, top_idx);

        b.store(w_var_loc, c0);
        let gw_hdr = b.id();
        let gw_body = b.id();
        let gw_cont = b.id();
        let gw_exit = b.id();
        b.branch(gw_hdr);
        b.label(gw_hdr);
        let gw = b.load(u32_ty, w_var_loc);
        let gw_cond = b.op2(OP_ULESS_THAN, bool_ty, gw, c4);
        b.loop_merge(gw_exit, gw_cont);
        b.branch_cond(gw_cond, gw_body, gw_exit);
        b.label(gw_body);
        b.store(packed_var, c0);
        b.store(n_var, c0);
        let gn_hdr = b.id();
        let gn_body = b.id();
        let gn_cont = b.id();
        let gn_exit = b.id();
        b.branch(gn_hdr);
        b.label(gn_hdr);
        let gn = b.load(u32_ty, n_var);
        let gn_cond = b.op2(OP_ULESS_THAN, bool_ty, gn, c8);
        b.loop_merge(gn_exit, gn_cont);
        b.branch_cond(gn_cond, gn_body, gn_exit);
        b.label(gn_body);
        let gw8 = b.op2(OP_IMUL, u32_ty, gw, c8);
        let gj = b.op2(OP_IADD, u32_ty, gw8, gn);
        let gidx = b.op2(OP_IADD, u32_ty, blk_elem_base, gj);
        let gp = b.access_chain(ptr_f32_wg, sh_buf_var, &[gidx]);
        let gv = b.load(f32_ty, gp);
        let gs = b.op2(OP_FMUL, f32_ty, gv, g_inv);
        let gsh = b.op2(OP_FADD, f32_ty, gs, f_8_5);
        let gcl = b.glsl(glsl, GLSL_FCLAMP, f32_ty, &[gsh, f0, f_15]);
        let gq_raw = b.op1(OP_CONVERT_FTOU, u32_ty, gcl);
        let gis_top = b.op2(OP_IEQUAL, bool_ty, gj, top_idx);
        let gq = b.select(u32_ty, gis_top, c8, gq_raw);
        let gbit = b.op2(OP_IMUL, u32_ty, gn, c4);
        let gshifted = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, gq, gbit);
        let gcur = b.load(u32_ty, packed_var);
        let gnew = b.op2(OP_BITWISE_OR, u32_ty, gcur, gshifted);
        b.store(packed_var, gnew);
        b.branch(gn_cont);
        b.label(gn_cont);
        let ngn = b.op2(OP_IADD, u32_ty, gn, c1);
        b.store(n_var, ngn);
        b.branch(gn_hdr);
        b.label(gn_exit);
        let gdst_off = b.op2(OP_IADD, u32_ty, gw, c2);
        let gdst = b.op2(OP_IADD, u32_ty, dst_base, gdst_off);
        let gpk_ptr = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, gdst]);
        let gpk = b.load(u32_ty, packed_var);
        b.store(gpk_ptr, gpk);
        b.branch(gw_cont);
        b.label(gw_cont);
        let ngw = b.op2(OP_IADD, u32_ty, gw, c1);
        b.store(w_var_loc, ngw);
        b.branch(gw_hdr);
        b.label(gw_exit);
        b.branch(f1_merge);

        // --- Else: Format 2 (Q4_0 5 u32) vs Format 3 (Lloyd-Max 2-bit 3 u32) ---
        b.label(f1_else);
        let is_fmt2 = b.op2(OP_IEQUAL, bool_ty, fmt, c2);
        let f2_then = b.id();
        let f2_else = b.id();
        let f2_merge = b.id();
        b.selection_merge(f2_merge);
        b.branch_cond(is_fmt2, f2_then, f2_else);

        // Format 2: 4-bit symmetric Q4_0 (5 u32)
        b.label(f2_then);
        b.store(max_var, f0);
        b.store(j_var, c0);
        let q1_hdr = b.id();
        let q1_body = b.id();
        let q1_cont = b.id();
        let q1_exit = b.id();
        b.branch(q1_hdr);
        b.label(q1_hdr);
        let qj = b.load(u32_ty, j_var);
        let q1_cond = b.op2(OP_ULESS_THAN, bool_ty, qj, c32);
        b.loop_merge(q1_exit, q1_cont);
        b.branch_cond(q1_cond, q1_body, q1_exit);
        b.label(q1_body);
        let qidx = b.op2(OP_IADD, u32_ty, blk_elem_base, qj);
        let qp = b.access_chain(ptr_f32_wg, sh_buf_var, &[qidx]);
        let qv = b.load(f32_ty, qp);
        let qav = b.glsl(glsl, GLSL_FABS, f32_ty, &[qv]);
        let qm = b.load(f32_ty, max_var);
        let nqm = b.glsl(glsl, GLSL_FMAX, f32_ty, &[qm, qav]);
        b.store(max_var, nqm);
        b.branch(q1_cont);
        b.label(q1_cont);
        let nqj = b.op2(OP_IADD, u32_ty, qj, c1);
        b.store(j_var, nqj);
        b.branch(q1_hdr);
        b.label(q1_exit);

        let qmax_f = b.load(f32_ty, max_var);
        let q_scale = b.op2(OP_FMUL, f32_ty, qmax_f, f_inv7);
        let q_pos = b.op2(OP_FORD_GREATER_THAN, bool_ty, qmax_f, f_eps);
        let q_div = b.op2(OP_FDIV, f32_ty, f_7, qmax_f);
        let q_inv = b.select(f32_ty, q_pos, q_div, f0);
        let q_pair = b.composite_construct(vec2_ty, &[q_scale, f0]);
        let q_w0 = b.glsl(glsl, GLSL_PACK_HALF_2X16, u32_ty, &[q_pair]);
        let qp0 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, dst_base]);
        b.store(qp0, q_w0);

        b.store(w_var_loc, c0);
        let qw_hdr = b.id();
        let qw_body = b.id();
        let qw_cont = b.id();
        let qw_exit = b.id();
        b.branch(qw_hdr);
        b.label(qw_hdr);
        let qw = b.load(u32_ty, w_var_loc);
        let qw_cond = b.op2(OP_ULESS_THAN, bool_ty, qw, c4);
        b.loop_merge(qw_exit, qw_cont);
        b.branch_cond(qw_cond, qw_body, qw_exit);
        b.label(qw_body);
        b.store(packed_var, c0);
        b.store(n_var, c0);
        let qn_hdr = b.id();
        let qn_body = b.id();
        let qn_cont = b.id();
        let qn_exit = b.id();
        b.branch(qn_hdr);
        b.label(qn_hdr);
        let qn = b.load(u32_ty, n_var);
        let qn_cond = b.op2(OP_ULESS_THAN, bool_ty, qn, c8);
        b.loop_merge(qn_exit, qn_cont);
        b.branch_cond(qn_cond, qn_body, qn_exit);
        b.label(qn_body);
        let qw8 = b.op2(OP_IMUL, u32_ty, qw, c8);
        let qej = b.op2(OP_IADD, u32_ty, qw8, qn);
        let qeidx = b.op2(OP_IADD, u32_ty, blk_elem_base, qej);
        let qep = b.access_chain(ptr_f32_wg, sh_buf_var, &[qeidx]);
        let qev = b.load(f32_ty, qep);
        let qes = b.op2(OP_FMUL, f32_ty, qev, q_inv);
        let qesh = b.op2(OP_FADD, f32_ty, qes, f_8_5);
        let qecl = b.glsl(glsl, GLSL_FCLAMP, f32_ty, &[qesh, f0, f_15]);
        let qnib = b.op1(OP_CONVERT_FTOU, u32_ty, qecl);
        let qbit = b.op2(OP_IMUL, u32_ty, qn, c4);
        let qshifted = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, qnib, qbit);
        let qcur = b.load(u32_ty, packed_var);
        let qnew = b.op2(OP_BITWISE_OR, u32_ty, qcur, qshifted);
        b.store(packed_var, qnew);
        b.branch(qn_cont);
        b.label(qn_cont);
        let nqn = b.op2(OP_IADD, u32_ty, qn, c1);
        b.store(n_var, nqn);
        b.branch(qn_hdr);
        b.label(qn_exit);
        let qdst_off = b.op2(OP_IADD, u32_ty, qw, c1);
        let qdst = b.op2(OP_IADD, u32_ty, dst_base, qdst_off);
        let qpk_ptr = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, qdst]);
        let qpk = b.load(u32_ty, packed_var);
        b.store(qpk_ptr, qpk);
        b.branch(qw_cont);
        b.label(qw_cont);
        let nqw = b.op2(OP_IADD, u32_ty, qw, c1);
        b.store(w_var_loc, nqw);
        b.branch(qw_hdr);
        b.label(qw_exit);
        b.branch(f2_merge);

        // Format 3: 2-bit Gaussian Lloyd-Max (3 u32)
        b.label(f2_else);
        b.store(sum_var, f0);
        b.store(j_var, c0);
        let l1_hdr = b.id();
        let l1_body = b.id();
        let l1_cont = b.id();
        let l1_exit = b.id();
        b.branch(l1_hdr);
        b.label(l1_hdr);
        let lj = b.load(u32_ty, j_var);
        let l1_cond = b.op2(OP_ULESS_THAN, bool_ty, lj, c32);
        b.loop_merge(l1_exit, l1_cont);
        b.branch_cond(l1_cond, l1_body, l1_exit);
        b.label(l1_body);
        let lidx = b.op2(OP_IADD, u32_ty, blk_elem_base, lj);
        let lp = b.access_chain(ptr_f32_wg, sh_buf_var, &[lidx]);
        let lv = b.load(f32_ty, lp);
        let lsq = b.op2(OP_FMUL, f32_ty, lv, lv);
        let lacc = b.load(f32_ty, sum_var);
        let nlacc = b.op2(OP_FADD, f32_ty, lacc, lsq);
        b.store(sum_var, nlacc);
        b.branch(l1_cont);
        b.label(l1_cont);
        let nlj = b.op2(OP_IADD, u32_ty, lj, c1);
        b.store(j_var, nlj);
        b.branch(l1_hdr);
        b.label(l1_exit);

        let lsum = b.load(f32_ty, sum_var);
        let lmean = b.op2(OP_FMUL, f32_ty, lsum, f_inv32);
        let lrms = b.glsl(glsl, GLSL_SQRT, f32_ty, &[lmean]);
        let l_pos = b.op2(OP_FORD_GREATER_THAN, bool_ty, lrms, f_eps);
        let l_div = b.op2(OP_FDIV, f32_ty, f_one, lrms);
        let l_inv = b.select(f32_ty, l_pos, l_div, f0);
        let l_pair = b.composite_construct(vec2_ty, &[lrms, f0]);
        let l_w0 = b.glsl(glsl, GLSL_PACK_HALF_2X16, u32_ty, &[l_pair]);
        let lp0 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, dst_base]);
        b.store(lp0, l_w0);

        b.store(w_var_loc, c0);
        let lw_hdr = b.id();
        let lw_body = b.id();
        let lw_cont = b.id();
        let lw_exit = b.id();
        b.branch(lw_hdr);
        b.label(lw_hdr);
        let lw = b.load(u32_ty, w_var_loc);
        let lw_cond = b.op2(OP_ULESS_THAN, bool_ty, lw, c2);
        b.loop_merge(lw_exit, lw_cont);
        b.branch_cond(lw_cond, lw_body, lw_exit);
        b.label(lw_body);
        b.store(packed_var, c0);
        b.store(n_var, c0);
        let ln_hdr = b.id();
        let ln_body = b.id();
        let ln_cont = b.id();
        let ln_exit = b.id();
        b.branch(ln_hdr);
        b.label(ln_hdr);
        let ln = b.load(u32_ty, n_var);
        let ln_cond = b.op2(OP_ULESS_THAN, bool_ty, ln, c16);
        b.loop_merge(ln_exit, ln_cont);
        b.branch_cond(ln_cond, ln_body, ln_exit);
        b.label(ln_body);
        let lw16 = b.op2(OP_IMUL, u32_ty, lw, c16);
        let lej = b.op2(OP_IADD, u32_ty, lw16, ln);
        let leidx = b.op2(OP_IADD, u32_ty, blk_elem_base, lej);
        let lep = b.access_chain(ptr_f32_wg, sh_buf_var, &[leidx]);
        let lev = b.load(f32_ty, lep);
        let z = b.op2(OP_FMUL, f32_ty, lev, l_inv);
        let ge_neg = b.op2(OP_FORD_GREATER_THAN_EQUAL, bool_ty, z, f_t_neg);
        let ge_zero = b.op2(OP_FORD_GREATER_THAN_EQUAL, bool_ty, z, f0);
        let ge_pos = b.op2(OP_FORD_GREATER_THAN_EQUAL, bool_ty, z, f_t_pos);
        let b0 = b.select(u32_ty, ge_neg, c1, c0);
        let b1 = b.select(u32_ty, ge_zero, c1, c0);
        let b2 = b.select(u32_ty, ge_pos, c1, c0);
        let b01 = b.op2(OP_IADD, u32_ty, b0, b1);
        let code = b.op2(OP_IADD, u32_ty, b01, b2);
        let lbit = b.op2(OP_IMUL, u32_ty, ln, c2);
        let lshifted = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, code, lbit);
        let lcur = b.load(u32_ty, packed_var);
        let lnew = b.op2(OP_BITWISE_OR, u32_ty, lcur, lshifted);
        b.store(packed_var, lnew);
        b.branch(ln_cont);
        b.label(ln_cont);
        let nln = b.op2(OP_IADD, u32_ty, ln, c1);
        b.store(n_var, nln);
        b.branch(ln_hdr);
        b.label(ln_exit);
        let ldst_off = b.op2(OP_IADD, u32_ty, lw, c1);
        let ldst = b.op2(OP_IADD, u32_ty, dst_base, ldst_off);
        let lpk_ptr = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, ldst]);
        let lpk = b.load(u32_ty, packed_var);
        b.store(lpk_ptr, lpk);
        b.branch(lw_cont);
        b.label(lw_cont);
        let nlw = b.op2(OP_IADD, u32_ty, lw, c1);
        b.store(w_var_loc, nlw);
        b.branch(lw_hdr);
        b.label(lw_exit);
        b.branch(f2_merge);

        b.label(f2_merge);
        b.branch(f1_merge);
        b.label(f1_merge);
    }

    /// Emit fused per-head RMSNorm + dual-theta NeoX RoPE + compressed GSQ/TurboQuant KV
    /// ring write shader (`groups_x = n_head` for Q or `n_head_kv` for K+V, `LOCAL_SIZE_X = 64`):
    /// - Binding 0: `qk: float[]`, Binding 1: `norms: float[]`, Binding 2: `v: float[]`, Binding 3: `kv: uint[]`
    /// - Push constants: `{ head_dim | (kv_mode << 16), eps_bits, w_elem_off, pos, neg_ln_step_bits, packed_kv }`
    ///   where `kv_mode`: `1 = GsqQ4_0 (6 u32/32)`, `2 = RotatedQ4_0 (5 u32/32 + FWHT)`,
    ///   `3 = TurboQuant K4V2 (5 u32 K + 3 u32 V + FWHT)`, `4 = TurboQuant Q2 (3 u32 K + 3 u32 V + FWHT)`.
    pub fn emit_gemma3_qk_norm_rope_kv_write_compressed_spirv() -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c6 = b.const_u32(u32_ty, 6);
        let c16 = b.const_u32(u32_ty, 16);
        let c23 = b.const_u32(u32_ty, 23);
        let c24 = b.const_u32(u32_ty, 24);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c256 = b.const_u32(u32_ty, 256);
        let c_mask16 = b.const_u32(u32_ty, 0xFFFF);
        let c_slot_mask = b.const_u32(u32_ty, 0x007F_FFFF);
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        let arr_red_ty = b.type_array(f32_ty, c64);
        let ptr_arr_red = b.type_ptr(SC_WORKGROUP, arr_red_ty);
        let arr_buf_ty = b.type_array(f32_ty, c256);
        let ptr_arr_buf = b.type_ptr(SC_WORKGROUP, arr_buf_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let sh_red_var = b.global_var(ptr_arr_red, SC_WORKGROUP);
        let sh_buf_var = b.global_var(ptr_arr_buf, SC_WORKGROUP);

        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (qk_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 0);
        let (w_var, _) = b.ssbo_binding(f32_ty, 1);
        let (v_var, _) = b.ssbo_binding(f32_ty, 2);
        let (kv_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 3);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);

        let main_fn = b.begin_main(void_ty, fn_ty);
        // All SC_FUNCTION OpVariables MUST live in the entry block before non-variable ops.
        let i_var = b.local_var(ptr_u32_fn);
        let j_var = b.local_var(ptr_u32_fn);
        let w_var_loc = b.local_var(ptr_u32_fn);
        let n_var = b.local_var(ptr_u32_fn);
        let top_idx_var = b.local_var(ptr_u32_fn);
        let packed_var = b.local_var(ptr_u32_fn);
        let sum_var = b.local_var(ptr_f32_fn);
        let max_var = b.local_var(ptr_f32_fn);
        let sal_var = b.local_var(ptr_f32_fn);

        let wg_vec = b.load(uvec3_ty, wg_var);
        let head = b.extract(u32_ty, wg_vec, 0);
        let lid_vec = b.load(uvec3_ty, lid_var);
        let tid = b.extract(u32_ty, lid_vec, 0);

        let pc0p = b.access_chain(ptr_u32_pc, pc_var, &[c0]);
        let dim_and_mode = b.load(u32_ty, pc0p);
        let head_dim = b.op2(OP_BITWISE_AND, u32_ty, dim_and_mode, c_mask16);
        let kv_mode = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, dim_and_mode, c16);

        let pc1p = b.access_chain(ptr_u32_pc, pc_var, &[c1]);
        let eps_bits = b.load(u32_ty, pc1p);
        let eps = b.op1(OP_BITCAST, f32_ty, eps_bits);
        let pc2p = b.access_chain(ptr_u32_pc, pc_var, &[c2]);
        let w_elem_off = b.load(u32_ty, pc2p);
        let pc3p = b.access_chain(ptr_u32_pc, pc_var, &[c3]);
        let pos = b.load(u32_ty, pc3p);
        let pc4p = b.access_chain(ptr_u32_pc, pc_var, &[c4]);
        let neg_ln_bits = b.load(u32_ty, pc4p);
        let neg_ln_step = b.op1(OP_BITCAST, f32_ty, neg_ln_bits);
        let pc5p = b.access_chain(ptr_u32_pc, pc_var, &[c5]);
        let packed_kv = b.load(u32_ty, pc5p);

        let head_base = b.op2(OP_IMUL, u32_ty, head, head_dim);
        let half = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, head_dim, c1);

        // Pass 1: per-head sum of squares
        b.store(i_var, tid);
        b.store(sum_var, f0);
        let l1_hdr = b.id();
        let l1_body = b.id();
        let l1_cont = b.id();
        let l1_exit = b.id();
        b.branch(l1_hdr);
        b.label(l1_hdr);
        let ci1 = b.load(u32_ty, i_var);
        let cond1 = b.op2(OP_ULESS_THAN, bool_ty, ci1, head_dim);
        b.loop_merge(l1_exit, l1_cont);
        b.branch_cond(cond1, l1_body, l1_exit);
        b.label(l1_body);
        let idx1 = b.op2(OP_IADD, u32_ty, head_base, ci1);
        let p1 = b.access_chain(ptr_f32_ssbo, qk_var, &[c0, idx1]);
        let v1 = b.load(f32_ty, p1);
        let sq1 = b.op2(OP_FMUL, f32_ty, v1, v1);
        let acc1 = b.load(f32_ty, sum_var);
        let nacc1 = b.op2(OP_FADD, f32_ty, acc1, sq1);
        b.store(sum_var, nacc1);
        b.branch(l1_cont);
        b.label(l1_cont);
        let nci1 = b.op2(OP_IADD, u32_ty, ci1, c64);
        b.store(i_var, nci1);
        b.branch(l1_hdr);
        b.label(l1_exit);

        let sh_me = b.access_chain(ptr_f32_wg, sh_red_var, &[tid]);
        let s1_val = b.load(f32_ty, sum_var);
        b.store(sh_me, s1_val);
        b.control_barrier(scope_wg, scope_wg, sem_wg);
        for stride in [32u32, 16, 8, 4, 2, 1] {
            let cs = b.const_u32(u32_ty, stride);
            let cond = b.op2(OP_ULESS_THAN, bool_ty, tid, cs);
            let tl = b.id();
            let ml = b.id();
            b.selection_merge(ml);
            b.branch_cond(cond, tl, ml);
            b.label(tl);
            let partner = b.op2(OP_IADD, u32_ty, tid, cs);
            let a = b.load(f32_ty, sh_me);
            let pp = b.access_chain(ptr_f32_wg, sh_red_var, &[partner]);
            let bv = b.load(f32_ty, pp);
            let ab = b.op2(OP_FADD, f32_ty, a, bv);
            b.store(sh_me, ab);
            b.branch(ml);
            b.label(ml);
            b.control_barrier(scope_wg, scope_wg, sem_wg);
        }

        let r0p = b.access_chain(ptr_f32_wg, sh_red_var, &[c0]);
        let total_sq = b.load(f32_ty, r0p);
        let dim_f = b.op1(OP_CONVERT_UTOF, f32_ty, head_dim);
        let mean_sq = b.op2(OP_FDIV, f32_ty, total_sq, dim_f);
        let mean_eps = b.op2(OP_FADD, f32_ty, mean_sq, eps);
        let inv_rms = b.glsl(glsl, GLSL_INVERSE_SQRT, f32_ty, &[mean_eps]);

        // Pass 2: RMSNorm in-place
        b.store(i_var, tid);
        let l2_hdr = b.id();
        let l2_body = b.id();
        let l2_cont = b.id();
        let l2_exit = b.id();
        b.branch(l2_hdr);
        b.label(l2_hdr);
        let ci2 = b.load(u32_ty, i_var);
        let cond2 = b.op2(OP_ULESS_THAN, bool_ty, ci2, head_dim);
        b.loop_merge(l2_exit, l2_cont);
        b.branch_cond(cond2, l2_body, l2_exit);
        b.label(l2_body);
        let idx2 = b.op2(OP_IADD, u32_ty, head_base, ci2);
        let qkp = b.access_chain(ptr_f32_ssbo, qk_var, &[c0, idx2]);
        let w_idx = b.op2(OP_IADD, u32_ty, w_elem_off, ci2);
        let wp = b.access_chain(ptr_f32_ssbo, w_var, &[c0, w_idx]);
        let wv = b.load(f32_ty, wp);
        let qkv = b.load(f32_ty, qkp);
        let qkn = b.op2(OP_FMUL, f32_ty, qkv, inv_rms);
        let norm_v = b.op2(OP_FMUL, f32_ty, qkn, wv);
        b.store(qkp, norm_v);
        b.branch(l2_cont);
        b.label(l2_cont);
        let nci2 = b.op2(OP_IADD, u32_ty, ci2, c64);
        b.store(i_var, nci2);
        b.branch(l2_hdr);
        b.label(l2_exit);
        b.control_barrier(scope_wg, scope_wg, sem_wg);

        // Pass 3: NeoX half-split RoPE in-place
        let pos_f = b.op1(OP_CONVERT_UTOF, f32_ty, pos);
        b.store(i_var, tid);
        let l3_hdr = b.id();
        let l3_body = b.id();
        let l3_cont = b.id();
        let l3_exit = b.id();
        b.branch(l3_hdr);
        b.label(l3_hdr);
        let ci3 = b.load(u32_ty, i_var);
        let cond3 = b.op2(OP_ULESS_THAN, bool_ty, ci3, half);
        b.loop_merge(l3_exit, l3_cont);
        b.branch_cond(cond3, l3_body, l3_exit);
        b.label(l3_body);
        let fi = b.op1(OP_CONVERT_UTOF, f32_ty, ci3);
        let exp_arg = b.op2(OP_FMUL, f32_ty, fi, neg_ln_step);
        let inv_freq = b.glsl(glsl, GLSL_EXP, f32_ty, &[exp_arg]);
        let angle = b.op2(OP_FMUL, f32_ty, pos_f, inv_freq);
        let cos_v = b.glsl(glsl, GLSL_COS, f32_ty, &[angle]);
        let sin_v = b.glsl(glsl, GLSL_SIN, f32_ty, &[angle]);
        let lo_idx = b.op2(OP_IADD, u32_ty, head_base, ci3);
        let hi_idx = b.op2(OP_IADD, u32_ty, lo_idx, half);
        let p_lo = b.access_chain(ptr_f32_ssbo, qk_var, &[c0, lo_idx]);
        let p_hi = b.access_chain(ptr_f32_ssbo, qk_var, &[c0, hi_idx]);
        let a_v = b.load(f32_ty, p_lo);
        let b_v = b.load(f32_ty, p_hi);
        let ac = b.op2(OP_FMUL, f32_ty, a_v, cos_v);
        let bs = b.op2(OP_FMUL, f32_ty, b_v, sin_v);
        let r_lo = b.op2(OP_FSUB, f32_ty, ac, bs);
        let bc = b.op2(OP_FMUL, f32_ty, b_v, cos_v);
        let a_sin = b.op2(OP_FMUL, f32_ty, a_v, sin_v);
        let r_hi = b.op2(OP_FADD, f32_ty, bc, a_sin);
        b.store(p_lo, r_lo);
        b.store(p_hi, r_hi);
        b.branch(l3_cont);
        b.label(l3_cont);
        let nci3 = b.op2(OP_IADD, u32_ty, ci3, c64);
        b.store(i_var, nci3);
        b.branch(l3_hdr);
        b.label(l3_exit);

        // Pass 4 (uniform across WG): compress K and V into `kv_var` when `write_bit != 0`.
        let wb_sh = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, packed_kv, c23);
        let write_bit = b.op2(OP_BITWISE_AND, u32_ty, wb_sh, c1);
        let do_kv = b.op2(OP_INOT_EQUAL, bool_ty, write_bit, c0);
        let kv_then = b.id();
        let kv_merge = b.id();
        b.selection_merge(kv_merge);
        b.branch_cond(do_kv, kv_then, kv_merge);

        b.label(kv_then);
        b.control_barrier(scope_wg, scope_wg, sem_wg);

        let n_kv = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, packed_kv, c24);
        let kv_slot = b.op2(OP_BITWISE_AND, u32_ty, packed_kv, c_slot_mask);
        let n_blocks = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, head_dim, c5);
        let is_m1 = b.op2(OP_IEQUAL, bool_ty, kv_mode, c1);
        let is_m2 = b.op2(OP_IEQUAL, bool_ty, kv_mode, c2);
        let is_m4 = b.op2(OP_IEQUAL, bool_ty, kv_mode, c4);
        let use_fwht = b.op2(OP_UGREATER_THAN_EQUAL, bool_ty, kv_mode, c2);
        let k_fmt_inner = b.select(u32_ty, is_m4, c3, c2);
        let k_fmt = b.select(u32_ty, is_m1, c1, k_fmt_inner);
        let v_fmt_inner = b.select(u32_ty, is_m2, c2, c3);
        let v_fmt = b.select(u32_ty, is_m1, c1, v_fmt_inner);
        let k_w_inner = b.select(u32_ty, is_m4, c3, c5);
        let k_w_per_blk = b.select(u32_ty, is_m1, c6, k_w_inner);
        let v_w_inner = b.select(u32_ty, is_m2, c5, c3);
        let v_w_per_blk = b.select(u32_ty, is_m1, c6, v_w_inner);

        let k_head_words = b.op2(OP_IMUL, u32_ty, n_blocks, k_w_per_blk);
        let v_head_words = b.op2(OP_IMUL, u32_ty, n_blocks, v_w_per_blk);
        let kv_head_words = b.op2(OP_IADD, u32_ty, k_head_words, v_head_words);
        let slot_nkv = b.op2(OP_IMUL, u32_ty, kv_slot, n_kv);
        let slot_h = b.op2(OP_IADD, u32_ty, slot_nkv, head);
        let kv_base = b.op2(OP_IMUL, u32_ty, slot_h, kv_head_words);
        let tid_lt_nblk = b.op2(OP_ULESS_THAN, bool_ty, tid, n_blocks);
        let blk_elem_base = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, tid, c5);

        // 4a. Compress K: load qk[head_base..] -> sh_buf -> optional H_32 -> pack blocks
        b.store(i_var, tid);
        let lk_hdr = b.id();
        let lk_body = b.id();
        let lk_cont = b.id();
        let lk_exit = b.id();
        b.branch(lk_hdr);
        b.label(lk_hdr);
        let cik = b.load(u32_ty, i_var);
        let lk_cond = b.op2(OP_ULESS_THAN, bool_ty, cik, head_dim);
        b.loop_merge(lk_exit, lk_cont);
        b.branch_cond(lk_cond, lk_body, lk_exit);
        b.label(lk_body);
        let src_k = b.op2(OP_IADD, u32_ty, head_base, cik);
        let spk = b.access_chain(ptr_f32_ssbo, qk_var, &[c0, src_k]);
        let kval = b.load(f32_ty, spk);
        let dpk = b.access_chain(ptr_f32_wg, sh_buf_var, &[cik]);
        b.store(dpk, kval);
        b.branch(lk_cont);
        b.label(lk_cont);
        let ncik = b.op2(OP_IADD, u32_ty, cik, c64);
        b.store(i_var, ncik);
        b.branch(lk_hdr);
        b.label(lk_exit);
        b.control_barrier(scope_wg, scope_wg, sem_wg);

        let kf_t = b.id();
        let kf_m = b.id();
        b.selection_merge(kf_m);
        b.branch_cond(use_fwht, kf_t, kf_m);
        b.label(kf_t);
        emit_fwht32_shared(
            &mut b, u32_ty, f32_ty, bool_ty, ptr_f32_wg, sh_buf_var, i_var, tid, head_dim, half,
        );
        b.branch(kf_m);
        b.label(kf_m);

        let pk_t = b.id();
        let pk_m = b.id();
        b.selection_merge(pk_m);
        b.branch_cond(tid_lt_nblk, pk_t, pk_m);
        b.label(pk_t);
        let k_blk_off = b.op2(OP_IMUL, u32_ty, tid, k_w_per_blk);
        let k_dst_base = b.op2(OP_IADD, u32_ty, kv_base, k_blk_off);
        emit_pack_32_block(
            &mut b,
            glsl,
            u32_ty,
            f32_ty,
            vec2_ty,
            bool_ty,
            ptr_f32_wg,
            ptr_u32_ssbo,
            sh_buf_var,
            kv_var,
            j_var,
            w_var_loc,
            n_var,
            top_idx_var,
            packed_var,
            sum_var,
            max_var,
            sal_var,
            blk_elem_base,
            k_dst_base,
            k_fmt,
        );
        b.branch(pk_m);
        b.label(pk_m);
        b.control_barrier(scope_wg, scope_wg, sem_wg);

        // 4b. Compress V: load v[head_base..] -> sh_buf -> optional H_32 -> pack blocks
        b.store(i_var, tid);
        let lv_hdr = b.id();
        let lv_body = b.id();
        let lv_cont = b.id();
        let lv_exit = b.id();
        b.branch(lv_hdr);
        b.label(lv_hdr);
        let civ = b.load(u32_ty, i_var);
        let lv_cond = b.op2(OP_ULESS_THAN, bool_ty, civ, head_dim);
        b.loop_merge(lv_exit, lv_cont);
        b.branch_cond(lv_cond, lv_body, lv_exit);
        b.label(lv_body);
        let src_v = b.op2(OP_IADD, u32_ty, head_base, civ);
        let spv = b.access_chain(ptr_f32_ssbo, v_var, &[c0, src_v]);
        let vval = b.load(f32_ty, spv);
        let dpv = b.access_chain(ptr_f32_wg, sh_buf_var, &[civ]);
        b.store(dpv, vval);
        b.branch(lv_cont);
        b.label(lv_cont);
        let nciv = b.op2(OP_IADD, u32_ty, civ, c64);
        b.store(i_var, nciv);
        b.branch(lv_hdr);
        b.label(lv_exit);
        b.control_barrier(scope_wg, scope_wg, sem_wg);

        let vf_t = b.id();
        let vf_m = b.id();
        b.selection_merge(vf_m);
        b.branch_cond(use_fwht, vf_t, vf_m);
        b.label(vf_t);
        emit_fwht32_shared(
            &mut b, u32_ty, f32_ty, bool_ty, ptr_f32_wg, sh_buf_var, i_var, tid, head_dim, half,
        );
        b.branch(vf_m);
        b.label(vf_m);

        let pv_t = b.id();
        let pv_m = b.id();
        b.selection_merge(pv_m);
        b.branch_cond(tid_lt_nblk, pv_t, pv_m);
        b.label(pv_t);
        let v_vec_base = b.op2(OP_IADD, u32_ty, kv_base, k_head_words);
        let v_blk_off = b.op2(OP_IMUL, u32_ty, tid, v_w_per_blk);
        let v_dst_base = b.op2(OP_IADD, u32_ty, v_vec_base, v_blk_off);
        emit_pack_32_block(
            &mut b,
            glsl,
            u32_ty,
            f32_ty,
            vec2_ty,
            bool_ty,
            ptr_f32_wg,
            ptr_u32_ssbo,
            sh_buf_var,
            kv_var,
            j_var,
            w_var_loc,
            n_var,
            top_idx_var,
            packed_var,
            sum_var,
            max_var,
            sal_var,
            blk_elem_base,
            v_dst_base,
            v_fmt,
        );
        b.branch(pv_m);
        b.label(pv_m);
        b.branch(kv_merge);

        b.label(kv_merge);
        b.end_main();
        b.entry_point(main_fn, &[wg_var, lid_var]);
        b.finish()
    }

    /// Unpack 4 contiguous elements owned by thread `tid` (`blk = tid >> 3`, `sub = tid & 7`)
    /// from compressed KV block at `blk_base` in format `fmt` (`1 = GSQ 6 u32`, `2 = Q4 5 u32`,
    /// `3 = Lloyd-Max 2-bit 3 u32`) into `[u0_var, u1_var, u2_var, u3_var]`.
    #[allow(clippy::too_many_arguments)]
    fn emit_unpack_4_elems(
        b: &mut SpirvBuilder,
        glsl: u32,
        u32_ty: u32,
        f32_ty: u32,
        vec2_ty: u32,
        bool_ty: u32,
        ptr_u32_ssbo: u32,
        ptr_f32_fn: u32,
        kv_var: u32,
        lut_var: u32,
        blk_base: u32,
        elem_in_blk: u32,
        nib_w_off: u32,
        nib_shift: u32,
        crumb_w_off: u32,
        crumb_shift: u32,
        fmt: u32,
        u_vars: [u32; 4],
    ) {
        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c15 = b.const_u32(u32_ty, 15);
        let f8 = b.const_f32(f32_ty, 8.0);

        let is_f1 = b.op2(OP_IEQUAL, bool_ty, fmt, c1);
        let f1_t = b.id();
        let f1_e = b.id();
        let f1_m = b.id();
        b.selection_merge(f1_m);
        b.branch_cond(is_f1, f1_t, f1_e);

        // Format 1: GSQ 4-bit + F16 top-1 salient (6 u32)
        b.label(f1_t);
        let p0 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, blk_base]);
        let w0 = b.load(u32_ty, p0);
        let hdr = b.glsl(glsl, GLSL_UNPACK_HALF_2X16, vec2_ty, &[w0]);
        let scale = b.extract(f32_ty, hdr, 0);
        let sal = b.extract(f32_ty, hdr, 1);
        let p1_idx = b.op2(OP_IADD, u32_ty, blk_base, c1);
        let p1 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, p1_idx]);
        let top_idx = b.load(u32_ty, p1);
        let nw_off = b.op2(OP_IADD, u32_ty, nib_w_off, c2);
        let nw_idx = b.op2(OP_IADD, u32_ty, blk_base, nw_off);
        let nwp = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, nw_idx]);
        let nib_w = b.load(u32_ty, nwp);
        for (k, &uvar) in u_vars.iter().enumerate() {
            let ck = b.const_u32(u32_ty, k as u32);
            let csh = b.const_u32(u32_ty, (k as u32) * 4);
            let sh = b.op2(OP_IADD, u32_ty, nib_shift, csh);
            let shifted = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, nib_w, sh);
            let nib = b.op2(OP_BITWISE_AND, u32_ty, shifted, c15);
            let nib_f = b.op1(OP_CONVERT_UTOF, f32_ty, nib);
            let centered = b.op2(OP_FSUB, f32_ty, nib_f, f8);
            let val_q = b.op2(OP_FMUL, f32_ty, centered, scale);
            let e_idx = b.op2(OP_IADD, u32_ty, elem_in_blk, ck);
            let is_top = b.op2(OP_IEQUAL, bool_ty, e_idx, top_idx);
            let val = b.select(f32_ty, is_top, sal, val_q);
            b.store(uvar, val);
        }
        b.branch(f1_m);

        b.label(f1_e);
        let is_f2 = b.op2(OP_IEQUAL, bool_ty, fmt, c2);
        let f2_t = b.id();
        let f2_e = b.id();
        let f2_m = b.id();
        b.selection_merge(f2_m);
        b.branch_cond(is_f2, f2_t, f2_e);

        // Format 2: Q4_0 4-bit symmetric (5 u32)
        b.label(f2_t);
        let qp0 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, blk_base]);
        let qw0 = b.load(u32_ty, qp0);
        let qhdr = b.glsl(glsl, GLSL_UNPACK_HALF_2X16, vec2_ty, &[qw0]);
        let qscale = b.extract(f32_ty, qhdr, 0);
        let qnw_off = b.op2(OP_IADD, u32_ty, nib_w_off, c1);
        let qnw_idx = b.op2(OP_IADD, u32_ty, blk_base, qnw_off);
        let qnwp = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, qnw_idx]);
        let qnib_w = b.load(u32_ty, qnwp);
        for (k, &uvar) in u_vars.iter().enumerate() {
            let csh = b.const_u32(u32_ty, (k as u32) * 4);
            let sh = b.op2(OP_IADD, u32_ty, nib_shift, csh);
            let shifted = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, qnib_w, sh);
            let nib = b.op2(OP_BITWISE_AND, u32_ty, shifted, c15);
            let nib_f = b.op1(OP_CONVERT_UTOF, f32_ty, nib);
            let centered = b.op2(OP_FSUB, f32_ty, nib_f, f8);
            let val = b.op2(OP_FMUL, f32_ty, centered, qscale);
            b.store(uvar, val);
        }
        b.branch(f2_m);

        // Format 3: 2-bit Gaussian Lloyd-Max (3 u32)
        b.label(f2_e);
        let lp0 = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, blk_base]);
        let lw0 = b.load(u32_ty, lp0);
        let lhdr = b.glsl(glsl, GLSL_UNPACK_HALF_2X16, vec2_ty, &[lw0]);
        let lrms = b.extract(f32_ty, lhdr, 0);
        let lcw_off = b.op2(OP_IADD, u32_ty, crumb_w_off, c1);
        let lcw_idx = b.op2(OP_IADD, u32_ty, blk_base, lcw_off);
        let lcwp = b.access_chain(ptr_u32_ssbo, kv_var, &[c0, lcw_idx]);
        let crumb_w = b.load(u32_ty, lcwp);
        for (k, &uvar) in u_vars.iter().enumerate() {
            let csh = b.const_u32(u32_ty, (k as u32) * 2);
            let sh = b.op2(OP_IADD, u32_ty, crumb_shift, csh);
            let shifted = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, crumb_w, sh);
            let code = b.op2(OP_BITWISE_AND, u32_ty, shifted, c3);
            let lutp = b.access_chain(ptr_f32_fn, lut_var, &[code]);
            let cent = b.load(f32_ty, lutp);
            let val = b.op2(OP_FMUL, f32_ty, cent, lrms);
            b.store(uvar, val);
        }
        b.branch(f2_m);

        b.label(f2_m);
        b.branch(f1_m);
        b.label(f1_m);
    }

    /// Emit GPU-resident online-softmax FlashAttention-2 decode shader over compressed
    /// GSQ/TurboQuant KV rings (`groups_x = n_head`, `LOCAL_SIZE_X = 64`):
    /// - Binding 0: `q: float[]`, Binding 1: `kv: uint[]`, Binding 2: `attn_out: float[]`
    /// - Push constants: `{ head_dim | (kv_mode << 16), n_kv | (group_size << 16), start_pos, end_pos, kv_cap, attn_scale_bits }`
    /// - Applies `H_32` FWHT ONCE to `q` before the causal loop and ONCE to `attn_out` after
    ///   normalization for `kv_mode >= 2` (`RotatedQ4_0`, `TurboQuant K4V2`, `TurboQuant Q2`).
    pub fn emit_gemma3_flash_attn_decode_compressed_spirv() -> Vec<u32> {
        emit_gemma3_flash_attn_decode_compressed_spirv_opt(false)
    }

    /// Subgroup-optional variant of [`emit_gemma3_flash_attn_decode_compressed_spirv`].
    pub fn emit_gemma3_flash_attn_decode_compressed_spirv_opt(use_subgroups: bool) -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let glsl = b.import_glsl450();

        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let vec2_ty = b.type_vec(f32_ty, 2);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c1 = b.const_u32(u32_ty, 1);
        let c2 = b.const_u32(u32_ty, 2);
        let c3 = b.const_u32(u32_ty, 3);
        let c4 = b.const_u32(u32_ty, 4);
        let c5 = b.const_u32(u32_ty, 5);
        let c6 = b.const_u32(u32_ty, 6);
        let c7 = b.const_u32(u32_ty, 7);
        let c16 = b.const_u32(u32_ty, 16);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c256 = b.const_u32(u32_ty, 256);
        let c_mask16 = b.const_u32(u32_ty, 0xFFFF);
        let f0 = b.const_f32(f32_ty, 0.0);
        let f_neg_inf = b.const_f32(f32_ty, -1.0e30);
        let f_one = b.const_f32(f32_ty, 1.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        const LLOYD_Q2_LUT: [f32; 4] = [-1.5104, -0.4528, 0.4528, 1.5104];
        let lut_elems: Vec<u32> = LLOYD_Q2_LUT
            .iter()
            .map(|&v| b.const_f32(f32_ty, v))
            .collect();
        let lut_ty = b.type_array(f32_ty, c4);
        let lut_const = b.const_composite(lut_ty, &lut_elems);
        let ptr_lut_fn = b.type_ptr(SC_FUNCTION, lut_ty);
        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let arr_red_ty = b.type_array(f32_ty, c64);
        let ptr_arr_red = b.type_ptr(SC_WORKGROUP, arr_red_ty);
        let arr_buf_ty = b.type_array(f32_ty, c256);
        let ptr_arr_buf = b.type_ptr(SC_WORKGROUP, arr_buf_ty);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let sh_red_var = b.global_var(ptr_arr_red, SC_WORKGROUP);
        let sh_buf_var = b.global_var(ptr_arr_buf, SC_WORKGROUP);

        let (q_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 0);
        let (kv_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);
        let sg_vars = if use_subgroups {
            Some(b.add_subgroup_vars(u32_ty))
        } else {
            None
        };

        let main_fn = b.begin_main(void_ty, fn_ty);
        // Entry-block SC_FUNCTION variables.
        let lut_var = b.local_var(ptr_lut_fn);
        let i_var = b.local_var(ptr_u32_fn);
        let t_var = b.local_var(ptr_u32_fn);
        let s_var = if use_subgroups {
            b.local_var(ptr_u32_fn)
        } else {
            0
        };
        let m_var = b.local_var(ptr_f32_fn);
        let l_var = b.local_var(ptr_f32_fn);
        let dot_var = b.local_var(ptr_f32_fn);
        let red_var = b.local_var(ptr_f32_fn);
        let q0_var = b.local_var(ptr_f32_fn);
        let q1_var = b.local_var(ptr_f32_fn);
        let q2_var = b.local_var(ptr_f32_fn);
        let q3_var = b.local_var(ptr_f32_fn);
        let a0_var = b.local_var(ptr_f32_fn);
        let a1_var = b.local_var(ptr_f32_fn);
        let a2_var = b.local_var(ptr_f32_fn);
        let a3_var = b.local_var(ptr_f32_fn);
        let u0_var = b.local_var(ptr_f32_fn);
        let u1_var = b.local_var(ptr_f32_fn);
        let u2_var = b.local_var(ptr_f32_fn);
        let u3_var = b.local_var(ptr_f32_fn);
        let u_vars = [u0_var, u1_var, u2_var, u3_var];
        let q_vars = [q0_var, q1_var, q2_var, q3_var];
        let a_vars = [a0_var, a1_var, a2_var, a3_var];

        b.store(lut_var, lut_const);

        let wg_vec = b.load(uvec3_ty, wg_var);
        let q_head = b.extract(u32_ty, wg_vec, 0);
        let lid_vec = b.load(uvec3_ty, lid_var);
        let tid = b.extract(u32_ty, lid_vec, 0);

        let pc0p = b.access_chain(ptr_u32_pc, pc_var, &[c0]);
        let dim_and_mode = b.load(u32_ty, pc0p);
        let head_dim = b.op2(OP_BITWISE_AND, u32_ty, dim_and_mode, c_mask16);
        let kv_mode = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, dim_and_mode, c16);
        let pc1p = b.access_chain(ptr_u32_pc, pc_var, &[c1]);
        let n_kv_g = b.load(u32_ty, pc1p);
        let pc2p = b.access_chain(ptr_u32_pc, pc_var, &[c2]);
        let start_pos = b.load(u32_ty, pc2p);
        let pc3p = b.access_chain(ptr_u32_pc, pc_var, &[c3]);
        let end_pos = b.load(u32_ty, pc3p);
        let pc4p = b.access_chain(ptr_u32_pc, pc_var, &[c4]);
        let kv_cap = b.load(u32_ty, pc4p);
        let pc5p = b.access_chain(ptr_u32_pc, pc_var, &[c5]);
        let attn_scale_bits = b.load(u32_ty, pc5p);
        let attn_scale = b.op1(OP_BITCAST, f32_ty, attn_scale_bits);

        let n_kv = b.op2(OP_BITWISE_AND, u32_ty, n_kv_g, c_mask16);
        let gsize = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, n_kv_g, c16);
        let kv_head = b.op2(OP_UDIV, u32_ty, q_head, gsize);
        let half = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, head_dim, c1);
        let n_blocks = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, head_dim, c5);
        let q_base = b.op2(OP_IMUL, u32_ty, q_head, head_dim);

        let is_m1 = b.op2(OP_IEQUAL, bool_ty, kv_mode, c1);
        let is_m2 = b.op2(OP_IEQUAL, bool_ty, kv_mode, c2);
        let is_m4 = b.op2(OP_IEQUAL, bool_ty, kv_mode, c4);
        let use_fwht = b.op2(OP_UGREATER_THAN_EQUAL, bool_ty, kv_mode, c2);
        let k_fmt_inner = b.select(u32_ty, is_m4, c3, c2);
        let k_fmt = b.select(u32_ty, is_m1, c1, k_fmt_inner);
        let v_fmt_inner = b.select(u32_ty, is_m2, c2, c3);
        let v_fmt = b.select(u32_ty, is_m1, c1, v_fmt_inner);
        let k_w_inner = b.select(u32_ty, is_m4, c3, c5);
        let k_w_per_blk = b.select(u32_ty, is_m1, c6, k_w_inner);
        let v_w_inner = b.select(u32_ty, is_m2, c5, c3);
        let v_w_per_blk = b.select(u32_ty, is_m1, c6, v_w_inner);
        let k_head_words = b.op2(OP_IMUL, u32_ty, n_blocks, k_w_per_blk);
        let v_head_words = b.op2(OP_IMUL, u32_ty, n_blocks, v_w_per_blk);
        let kv_head_words = b.op2(OP_IADD, u32_ty, k_head_words, v_head_words);

        // Phase 1: Load Q -> sh_buf -> optional H_32 -> register cache (4 elems/thread)
        b.store(i_var, tid);
        let lq_hdr = b.id();
        let lq_body = b.id();
        let lq_cont = b.id();
        let lq_exit = b.id();
        b.branch(lq_hdr);
        b.label(lq_hdr);
        let ciq = b.load(u32_ty, i_var);
        let lq_cond = b.op2(OP_ULESS_THAN, bool_ty, ciq, head_dim);
        b.loop_merge(lq_exit, lq_cont);
        b.branch_cond(lq_cond, lq_body, lq_exit);
        b.label(lq_body);
        let sq_idx = b.op2(OP_IADD, u32_ty, q_base, ciq);
        let sqp = b.access_chain(ptr_f32_ssbo, q_var, &[c0, sq_idx]);
        let qv = b.load(f32_ty, sqp);
        let dqp = b.access_chain(ptr_f32_wg, sh_buf_var, &[ciq]);
        b.store(dqp, qv);
        b.branch(lq_cont);
        b.label(lq_cont);
        let nciq = b.op2(OP_IADD, u32_ty, ciq, c64);
        b.store(i_var, nciq);
        b.branch(lq_hdr);
        b.label(lq_exit);
        b.control_barrier(scope_wg, scope_wg, sem_wg);

        let qf_t = b.id();
        let qf_m = b.id();
        b.selection_merge(qf_m);
        b.branch_cond(use_fwht, qf_t, qf_m);
        b.label(qf_t);
        emit_fwht32_shared(
            &mut b, u32_ty, f32_ty, bool_ty, ptr_f32_wg, sh_buf_var, i_var, tid, head_dim, half,
        );
        b.branch(qf_m);
        b.label(qf_m);

        let e_base = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, tid, c2);
        let has_e = b.op2(OP_ULESS_THAN, bool_ty, e_base, head_dim);
        let blk = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, tid, c3);
        let sub = b.op2(OP_BITWISE_AND, u32_ty, tid, c7);
        let elem_in_blk = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, sub, c2);
        let nib_w_off = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, sub, c1);
        let nib_half = b.op2(OP_BITWISE_AND, u32_ty, sub, c1);
        let nib_shift = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, nib_half, c4);
        let crumb_w_off = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, sub, c2);
        let crumb_q = b.op2(OP_BITWISE_AND, u32_ty, sub, c3);
        let crumb_shift = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, crumb_q, c3);

        for &qv_loc in &q_vars {
            b.store(qv_loc, f0);
        }
        for &av_loc in &a_vars {
            b.store(av_loc, f0);
        }
        b.store(m_var, f_neg_inf);
        b.store(l_var, f0);

        let rq_t = b.id();
        let rq_m = b.id();
        b.selection_merge(rq_m);
        b.branch_cond(has_e, rq_t, rq_m);
        b.label(rq_t);
        for (k, &qv_loc) in q_vars.iter().enumerate() {
            let ck = b.const_u32(u32_ty, k as u32);
            let idx = b.op2(OP_IADD, u32_ty, e_base, ck);
            let sp = b.access_chain(ptr_f32_wg, sh_buf_var, &[idx]);
            let val = b.load(f32_ty, sp);
            b.store(qv_loc, val);
        }
        b.branch(rq_m);
        b.label(rq_m);

        let q0 = b.load(f32_ty, q0_var);
        let q1 = b.load(f32_ty, q1_var);
        let q2 = b.load(f32_ty, q2_var);
        let q3 = b.load(f32_ty, q3_var);
        let q_regs = [q0, q1, q2, q3];
        let sh_me = b.access_chain(ptr_f32_wg, sh_red_var, &[tid]);

        // Phase 2: Causal online-softmax FlashAttention-2 loop over `t in start_pos..end_pos`
        b.store(t_var, start_pos);
        let t_hdr = b.id();
        let t_body = b.id();
        let t_cont = b.id();
        let t_exit = b.id();
        b.branch(t_hdr);
        b.label(t_hdr);
        let t = b.load(u32_ty, t_var);
        let t_cond = b.op2(OP_ULESS_THAN, bool_ty, t, end_pos);
        b.loop_merge(t_exit, t_cont);
        b.branch_cond(t_cond, t_body, t_exit);

        b.label(t_body);
        let slot = b.op2(OP_UMOD, u32_ty, t, kv_cap);
        let snkv = b.op2(OP_IMUL, u32_ty, slot, n_kv);
        let sh_idx = b.op2(OP_IADD, u32_ty, snkv, kv_head);
        let kv_base = b.op2(OP_IMUL, u32_ty, sh_idx, kv_head_words);
        b.store(dot_var, f0);

        let dk_t = b.id();
        let dk_m = b.id();
        b.selection_merge(dk_m);
        b.branch_cond(has_e, dk_t, dk_m);
        b.label(dk_t);
        let k_blk_off = b.op2(OP_IMUL, u32_ty, blk, k_w_per_blk);
        let k_blk_base = b.op2(OP_IADD, u32_ty, kv_base, k_blk_off);
        emit_unpack_4_elems(
            &mut b,
            glsl,
            u32_ty,
            f32_ty,
            vec2_ty,
            bool_ty,
            ptr_u32_ssbo,
            ptr_f32_fn,
            kv_var,
            lut_var,
            k_blk_base,
            elem_in_blk,
            nib_w_off,
            nib_shift,
            crumb_w_off,
            crumb_shift,
            k_fmt,
            u_vars,
        );
        let ku0 = b.load(f32_ty, u0_var);
        let ku1 = b.load(f32_ty, u1_var);
        let ku2 = b.load(f32_ty, u2_var);
        let ku3 = b.load(f32_ty, u3_var);
        let p0 = b.op2(OP_FMUL, f32_ty, q_regs[0], ku0);
        let p1 = b.op2(OP_FMUL, f32_ty, q_regs[1], ku1);
        let p2 = b.op2(OP_FMUL, f32_ty, q_regs[2], ku2);
        let p3 = b.op2(OP_FMUL, f32_ty, q_regs[3], ku3);
        let s01 = b.op2(OP_FADD, f32_ty, p0, p1);
        let s23 = b.op2(OP_FADD, f32_ty, p2, p3);
        let d_tot = b.op2(OP_FADD, f32_ty, s01, s23);
        b.store(dot_var, d_tot);
        b.branch(dk_m);
        b.label(dk_m);

        let my_dot = b.load(f32_ty, dot_var);
        emit_wg_fadd_reduce_64(
            &mut b, sg_vars, sh_red_var, sh_me, ptr_f32_wg, red_var, s_var, tid, my_dot, bool_ty,
            u32_ty, f32_ty,
        );
        let full_dot = b.load(f32_ty, red_var);
        let s = b.op2(OP_FMUL, f32_ty, full_dot, attn_scale);
        let old_m = b.load(f32_ty, m_var);
        let s_gt_m = b.op2(OP_FORD_GREATER_THAN, bool_ty, s, old_m);
        let new_m = b.select(f32_ty, s_gt_m, s, old_m);
        let dm = b.op2(OP_FSUB, f32_ty, old_m, new_m);
        let alpha = b.glsl(glsl, GLSL_EXP, f32_ty, &[dm]);
        let ds = b.op2(OP_FSUB, f32_ty, s, new_m);
        let w_attn = b.glsl(glsl, GLSL_EXP, f32_ty, &[ds]);
        let old_l = b.load(f32_ty, l_var);
        let scaled_l = b.op2(OP_FMUL, f32_ty, old_l, alpha);
        let new_l = b.op2(OP_FADD, f32_ty, scaled_l, w_attn);
        b.store(m_var, new_m);
        b.store(l_var, new_l);

        let av_t = b.id();
        let av_m = b.id();
        b.selection_merge(av_m);
        b.branch_cond(has_e, av_t, av_m);
        b.label(av_t);
        let v_vec_base = b.op2(OP_IADD, u32_ty, kv_base, k_head_words);
        let v_blk_off = b.op2(OP_IMUL, u32_ty, blk, v_w_per_blk);
        let v_blk_base = b.op2(OP_IADD, u32_ty, v_vec_base, v_blk_off);
        emit_unpack_4_elems(
            &mut b,
            glsl,
            u32_ty,
            f32_ty,
            vec2_ty,
            bool_ty,
            ptr_u32_ssbo,
            ptr_f32_fn,
            kv_var,
            lut_var,
            v_blk_base,
            elem_in_blk,
            nib_w_off,
            nib_shift,
            crumb_w_off,
            crumb_shift,
            v_fmt,
            u_vars,
        );
        for k in 0..4 {
            let old_a = b.load(f32_ty, a_vars[k]);
            let dec_a = b.op2(OP_FMUL, f32_ty, old_a, alpha);
            let vv = b.load(f32_ty, u_vars[k]);
            let wv = b.op2(OP_FMUL, f32_ty, w_attn, vv);
            let new_a = b.op2(OP_FADD, f32_ty, dec_a, wv);
            b.store(a_vars[k], new_a);
        }
        b.branch(av_m);
        b.label(av_m);
        b.branch(t_cont);

        b.label(t_cont);
        let next_t = b.op2(OP_IADD, u32_ty, t, c1);
        b.store(t_var, next_t);
        b.branch(t_hdr);
        b.label(t_exit);

        // Phase 3: Normalize -> sh_buf -> optional inverse H_32 -> attn_out
        let final_l = b.load(f32_ty, l_var);
        let l_pos = b.op2(OP_FORD_GREATER_THAN, bool_ty, final_l, f0);
        let div_l = b.op2(OP_FDIV, f32_ty, f_one, final_l);
        let inv_l = b.select(f32_ty, l_pos, div_l, f0);

        let st_t = b.id();
        let st_m = b.id();
        b.selection_merge(st_m);
        b.branch_cond(has_e, st_t, st_m);
        b.label(st_t);
        for (k, &av_loc) in a_vars.iter().enumerate() {
            let ck = b.const_u32(u32_ty, k as u32);
            let idx = b.op2(OP_IADD, u32_ty, e_base, ck);
            let sp = b.access_chain(ptr_f32_wg, sh_buf_var, &[idx]);
            let av = b.load(f32_ty, av_loc);
            let norm_a = b.op2(OP_FMUL, f32_ty, av, inv_l);
            b.store(sp, norm_a);
        }
        b.branch(st_m);
        b.label(st_m);
        b.control_barrier(scope_wg, scope_wg, sem_wg);

        let of_t = b.id();
        let of_m = b.id();
        b.selection_merge(of_m);
        b.branch_cond(use_fwht, of_t, of_m);
        b.label(of_t);
        emit_fwht32_shared(
            &mut b, u32_ty, f32_ty, bool_ty, ptr_f32_wg, sh_buf_var, i_var, tid, head_dim, half,
        );
        b.branch(of_m);
        b.label(of_m);

        b.store(i_var, tid);
        let wo_hdr = b.id();
        let wo_body = b.id();
        let wo_cont = b.id();
        let wo_exit = b.id();
        b.branch(wo_hdr);
        b.label(wo_hdr);
        let cio = b.load(u32_ty, i_var);
        let wo_cond = b.op2(OP_ULESS_THAN, bool_ty, cio, head_dim);
        b.loop_merge(wo_exit, wo_cont);
        b.branch_cond(wo_cond, wo_body, wo_exit);
        b.label(wo_body);
        let sp = b.access_chain(ptr_f32_wg, sh_buf_var, &[cio]);
        let oval = b.load(f32_ty, sp);
        let out_idx = b.op2(OP_IADD, u32_ty, q_base, cio);
        let dp = b.access_chain(ptr_f32_ssbo, out_var, &[c0, out_idx]);
        b.store(dp, oval);
        b.branch(wo_cont);
        b.label(wo_cont);
        let ncio = b.op2(OP_IADD, u32_ty, cio, c64);
        b.store(i_var, ncio);
        b.branch(wo_hdr);
        b.label(wo_exit);

        b.end_main();
        if let Some(sg) = sg_vars {
            b.entry_point(
                main_fn,
                &[wg_var, lid_var, sg.num_sg_var, sg.sg_id_var, sg.sg_lid_var],
            );
        } else {
            b.entry_point(main_fn, &[wg_var, lid_var]);
        }
        b.finish()
    }

    /// Emit Stage 1 parallel GPU argmax (`groups_x = vocab_size.div_ceil(1024)`, `LOCAL_SIZE_X = 64`):
    /// - Binding 0: `logits: float[]`, Binding 1: `partial_vals: float[]`, Binding 2: `partial_ids: uint[]`
    /// - Push constants: `{ vocab_size }`
    /// - Preserves exact first-max tie-breaking (`val > best || (val == best && idx < best_id)`).
    pub fn emit_argmax_f32_part1_spirv() -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c1024 = b.const_u32(u32_ty, 1024);
        let c_umax = b.const_u32(u32_ty, u32::MAX);
        let f_neg_inf = b.const_f32(f32_ty, f32::NEG_INFINITY);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);
        let __sv_200 = b.type_array(f32_ty, c64);
        let __sv_201 = b.type_ptr(SC_WORKGROUP, __sv_200);

        let sh_val_var = b.global_var(__sv_201, SC_WORKGROUP);
        let __sv_202 = b.type_array(u32_ty, c64);
        let __sv_203 = b.type_ptr(SC_WORKGROUP, __sv_202);
        let sh_id_var = b.global_var(__sv_203, SC_WORKGROUP);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let ptr_u32_wg = b.type_ptr(SC_WORKGROUP, u32_ty);
        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (logits_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 0);
        let (pvals_var, _) = b.ssbo_binding(f32_ty, 1);
        let (pids_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);

        let main_fn = b.begin_main(void_ty, fn_ty);
        let idx_var = b.local_var(ptr_u32_fn);
        let best_v_var = b.local_var(ptr_f32_fn);
        let best_i_var = b.local_var(ptr_u32_fn);
        let __sv_204 = b.load(uvec3_ty, wg_var);

        let wg_x = b.extract(u32_ty, __sv_204, 0);
        let __sv_205 = b.load(uvec3_ty, lid_var);
        let tid = b.extract(u32_ty, __sv_205, 0);
        let __sv_206 = b.access_chain(ptr_u32_pc, pc_var, &[c0]);
        let vocab_size = b.load(u32_ty, __sv_206);
        let base = b.op2(OP_IMUL, u32_ty, wg_x, c1024);
        let wg_end_raw = b.op2(OP_IADD, u32_ty, base, c1024);
        let end_lt = b.op2(OP_ULESS_THAN, bool_ty, wg_end_raw, vocab_size);
        let wg_end = b.select(u32_ty, end_lt, wg_end_raw, vocab_size);
        let __sv_207 = b.op2(OP_IADD, u32_ty, base, tid);

        b.store(idx_var, __sv_207);
        b.store(best_v_var, f_neg_inf);
        b.store(best_i_var, c_umax);

        let l_hdr = b.id();
        let l_body = b.id();
        let l_cont = b.id();
        let l_exit = b.id();
        b.branch(l_hdr);
        b.label(l_hdr);
        let cur = b.load(u32_ty, idx_var);
        let cond = b.op2(OP_ULESS_THAN, bool_ty, cur, wg_end);
        b.loop_merge(l_exit, l_cont);
        b.branch_cond(cond, l_body, l_exit);
        b.label(l_body);
        let __sv_208 = b.access_chain(ptr_f32_ssbo, logits_var, &[c0, cur]);
        let v = b.load(f32_ty, __sv_208);
        let bv = b.load(f32_ty, best_v_var);
        let bi = b.load(u32_ty, best_i_var);
        let gt = b.op2(OP_FORD_GREATER_THAN, bool_ty, v, bv);
        let eq = b.op2(OP_FORD_EQUAL, bool_ty, v, bv);
        let lt_id = b.op2(OP_ULESS_THAN, bool_ty, cur, bi);
        let __sv_209 = b.op2(OP_LOGICAL_AND, bool_ty, eq, lt_id);
        let better = b.op2(OP_LOGICAL_OR, bool_ty, gt, __sv_209);
        let __sv_210 = b.select(f32_ty, better, v, bv);
        b.store(best_v_var, __sv_210);
        let __sv_211 = b.select(u32_ty, better, cur, bi);
        b.store(best_i_var, __sv_211);
        b.branch(l_cont);
        b.label(l_cont);
        let __sv_212 = b.op2(OP_IADD, u32_ty, cur, c64);
        b.store(idx_var, __sv_212);
        b.branch(l_hdr);
        b.label(l_exit);

        let sh_v_me = b.access_chain(ptr_f32_wg, sh_val_var, &[tid]);
        let sh_i_me = b.access_chain(ptr_u32_wg, sh_id_var, &[tid]);
        let __sv_213 = b.load(f32_ty, best_v_var);
        b.store(sh_v_me, __sv_213);
        let __sv_214 = b.load(u32_ty, best_i_var);
        b.store(sh_i_me, __sv_214);
        b.control_barrier(scope_wg, scope_wg, sem_wg);

        for stride in [32u32, 16, 8, 4, 2, 1] {
            let cs = b.const_u32(u32_ty, stride);
            let rcond = b.op2(OP_ULESS_THAN, bool_ty, tid, cs);
            let tl = b.id();
            let ml = b.id();
            b.selection_merge(ml);
            b.branch_cond(rcond, tl, ml);
            b.label(tl);
            let p = b.op2(OP_IADD, u32_ty, tid, cs);
            let v0 = b.load(f32_ty, sh_v_me);
            let i0 = b.load(u32_ty, sh_i_me);
            let __sv_215 = b.access_chain(ptr_f32_wg, sh_val_var, &[p]);
            let v1 = b.load(f32_ty, __sv_215);
            let __sv_216 = b.access_chain(ptr_u32_wg, sh_id_var, &[p]);
            let i1 = b.load(u32_ty, __sv_216);
            let gt = b.op2(OP_FORD_GREATER_THAN, bool_ty, v1, v0);
            let eq = b.op2(OP_FORD_EQUAL, bool_ty, v1, v0);
            let lt_id = b.op2(OP_ULESS_THAN, bool_ty, i1, i0);
            let __sv_217 = b.op2(OP_LOGICAL_AND, bool_ty, eq, lt_id);
            let take1 = b.op2(OP_LOGICAL_OR, bool_ty, gt, __sv_217);
            let __sv_218 = b.select(f32_ty, take1, v1, v0);
            b.store(sh_v_me, __sv_218);
            let __sv_219 = b.select(u32_ty, take1, i1, i0);
            b.store(sh_i_me, __sv_219);
            b.branch(ml);
            b.label(ml);
            b.control_barrier(scope_wg, scope_wg, sem_wg);
        }

        let is0 = b.op2(OP_IEQUAL, bool_ty, tid, c0);
        let st_t = b.id();
        let st_m = b.id();
        b.selection_merge(st_m);
        b.branch_cond(is0, st_t, st_m);
        b.label(st_t);
        let __sv_220 = b.access_chain(ptr_f32_ssbo, pvals_var, &[c0, wg_x]);
        let __sv_221 = b.load(f32_ty, sh_v_me);
        b.store(__sv_220, __sv_221);
        let __sv_222 = b.access_chain(ptr_u32_ssbo, pids_var, &[c0, wg_x]);
        let __sv_223 = b.load(u32_ty, sh_i_me);
        b.store(__sv_222, __sv_223);
        b.branch(st_m);
        b.label(st_m);

        b.end_main();
        b.entry_point(main_fn, &[wg_var, lid_var]);
        b.finish()
    }

    /// Emit Stage 2 final GPU argmax (`groups_x = 1`, `LOCAL_SIZE_X = 64`):
    /// - Binding 0: `partial_vals: float[]`, Binding 1: `partial_ids: uint[]`, Binding 2: `out_id: uint[]`
    /// - Push constants: `{ num_partials }` -> writes winning `u32` token ID to `out_id[0]` (4 bytes!).
    pub fn emit_argmax_f32_part2_spirv() -> Vec<u32> {
        let mut b = SpirvBuilder::new();
        let void_ty = b.type_void();
        let bool_ty = b.type_bool();
        let u32_ty = b.type_int(32, 0);
        let f32_ty = b.type_float(32);
        let uvec3_ty = b.type_vec(u32_ty, 3);
        let fn_ty = b.type_fn(void_ty);

        let c0 = b.const_u32(u32_ty, 0);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c_umax = b.const_u32(u32_ty, u32::MAX);
        let f_neg_inf = b.const_f32(f32_ty, f32::NEG_INFINITY);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);
        let __sv_224 = b.type_array(f32_ty, c64);
        let __sv_225 = b.type_ptr(SC_WORKGROUP, __sv_224);

        let sh_val_var = b.global_var(__sv_225, SC_WORKGROUP);
        let __sv_226 = b.type_array(u32_ty, c64);
        let __sv_227 = b.type_ptr(SC_WORKGROUP, __sv_226);
        let sh_id_var = b.global_var(__sv_227, SC_WORKGROUP);
        let ptr_f32_wg = b.type_ptr(SC_WORKGROUP, f32_ty);
        let ptr_u32_wg = b.type_ptr(SC_WORKGROUP, u32_ty);
        let ptr_u32_fn = b.type_ptr(SC_FUNCTION, u32_ty);
        let ptr_f32_fn = b.type_ptr(SC_FUNCTION, f32_ty);

        let (pvals_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 0);
        let (pids_var, ptr_u32_ssbo) = b.ssbo_binding(u32_ty, 1);
        let (out_var, _) = b.ssbo_binding(u32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 6);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);

        let main_fn = b.begin_main(void_ty, fn_ty);
        let idx_var = b.local_var(ptr_u32_fn);
        let best_v_var = b.local_var(ptr_f32_fn);
        let best_i_var = b.local_var(ptr_u32_fn);
        let __sv_228 = b.load(uvec3_ty, lid_var);

        let tid = b.extract(u32_ty, __sv_228, 0);
        let __sv_229 = b.access_chain(ptr_u32_pc, pc_var, &[c0]);
        let num_partials = b.load(u32_ty, __sv_229);

        b.store(idx_var, tid);
        b.store(best_v_var, f_neg_inf);
        b.store(best_i_var, c_umax);

        let l_hdr = b.id();
        let l_body = b.id();
        let l_cont = b.id();
        let l_exit = b.id();
        b.branch(l_hdr);
        b.label(l_hdr);
        let cur = b.load(u32_ty, idx_var);
        let cond = b.op2(OP_ULESS_THAN, bool_ty, cur, num_partials);
        b.loop_merge(l_exit, l_cont);
        b.branch_cond(cond, l_body, l_exit);
        b.label(l_body);
        let __sv_230 = b.access_chain(ptr_f32_ssbo, pvals_var, &[c0, cur]);
        let v = b.load(f32_ty, __sv_230);
        let __sv_231 = b.access_chain(ptr_u32_ssbo, pids_var, &[c0, cur]);
        let id = b.load(u32_ty, __sv_231);
        let bv = b.load(f32_ty, best_v_var);
        let bi = b.load(u32_ty, best_i_var);
        let gt = b.op2(OP_FORD_GREATER_THAN, bool_ty, v, bv);
        let eq = b.op2(OP_FORD_EQUAL, bool_ty, v, bv);
        let lt_id = b.op2(OP_ULESS_THAN, bool_ty, id, bi);
        let __sv_232 = b.op2(OP_LOGICAL_AND, bool_ty, eq, lt_id);
        let better = b.op2(OP_LOGICAL_OR, bool_ty, gt, __sv_232);
        let __sv_233 = b.select(f32_ty, better, v, bv);
        b.store(best_v_var, __sv_233);
        let __sv_234 = b.select(u32_ty, better, id, bi);
        b.store(best_i_var, __sv_234);
        b.branch(l_cont);
        b.label(l_cont);
        let __sv_235 = b.op2(OP_IADD, u32_ty, cur, c64);
        b.store(idx_var, __sv_235);
        b.branch(l_hdr);
        b.label(l_exit);

        let sh_v_me = b.access_chain(ptr_f32_wg, sh_val_var, &[tid]);
        let sh_i_me = b.access_chain(ptr_u32_wg, sh_id_var, &[tid]);
        let __sv_236 = b.load(f32_ty, best_v_var);
        b.store(sh_v_me, __sv_236);
        let __sv_237 = b.load(u32_ty, best_i_var);
        b.store(sh_i_me, __sv_237);
        b.control_barrier(scope_wg, scope_wg, sem_wg);

        for stride in [32u32, 16, 8, 4, 2, 1] {
            let cs = b.const_u32(u32_ty, stride);
            let rcond = b.op2(OP_ULESS_THAN, bool_ty, tid, cs);
            let tl = b.id();
            let ml = b.id();
            b.selection_merge(ml);
            b.branch_cond(rcond, tl, ml);
            b.label(tl);
            let p = b.op2(OP_IADD, u32_ty, tid, cs);
            let v0 = b.load(f32_ty, sh_v_me);
            let i0 = b.load(u32_ty, sh_i_me);
            let __sv_238 = b.access_chain(ptr_f32_wg, sh_val_var, &[p]);
            let v1 = b.load(f32_ty, __sv_238);
            let __sv_239 = b.access_chain(ptr_u32_wg, sh_id_var, &[p]);
            let i1 = b.load(u32_ty, __sv_239);
            let gt = b.op2(OP_FORD_GREATER_THAN, bool_ty, v1, v0);
            let eq = b.op2(OP_FORD_EQUAL, bool_ty, v1, v0);
            let lt_id = b.op2(OP_ULESS_THAN, bool_ty, i1, i0);
            let __sv_240 = b.op2(OP_LOGICAL_AND, bool_ty, eq, lt_id);
            let take1 = b.op2(OP_LOGICAL_OR, bool_ty, gt, __sv_240);
            let __sv_241 = b.select(f32_ty, take1, v1, v0);
            b.store(sh_v_me, __sv_241);
            let __sv_242 = b.select(u32_ty, take1, i1, i0);
            b.store(sh_i_me, __sv_242);
            b.branch(ml);
            b.label(ml);
            b.control_barrier(scope_wg, scope_wg, sem_wg);
        }

        let is0 = b.op2(OP_IEQUAL, bool_ty, tid, c0);
        let st_t = b.id();
        let st_m = b.id();
        b.selection_merge(st_m);
        b.branch_cond(is0, st_t, st_m);
        b.label(st_t);
        let winner = b.load(u32_ty, sh_i_me);
        let valid = b.op2(OP_INOT_EQUAL, bool_ty, winner, c_umax);
        let out_id = b.select(u32_ty, valid, winner, c0);
        let __sv_243 = b.access_chain(ptr_u32_ssbo, out_var, &[c0, c0]);
        b.store(__sv_243, out_id);
        b.branch(st_m);
        b.label(st_m);

        b.end_main();
        b.entry_point(main_fn, &[lid_var]);
        b.finish()
    }
}

// ===========================================================================
// Dynamic Vulkan 1.1+ C ABI Loader & Compute Runtime (Unix / Android / Windows)
// ===========================================================================

#[cfg(any(unix, windows))]
mod vk_ffi {
    #![allow(non_camel_case_types, non_snake_case, dead_code)]

    use std::ffi::{c_char, c_void, CStr};

    pub type VkResult = i32;
    pub type VkFlags = u32;
    pub type VkBool32 = u32;
    pub type VkDeviceSize = u64;
    pub type VkStructureType = i32;

    // Dispatchable handles (pointers)
    pub type VkInstance = *mut c_void;
    pub type VkPhysicalDevice = *mut c_void;
    pub type VkDevice = *mut c_void;
    pub type VkQueue = *mut c_void;
    pub type VkCommandBuffer = *mut c_void;

    // Non-dispatchable handles (always u64 on 64-bit Vulkan)
    pub type VkBuffer = u64;
    pub type VkDeviceMemory = u64;
    pub type VkShaderModule = u64;
    pub type VkDescriptorSetLayout = u64;
    pub type VkPipelineLayout = u64;
    pub type VkPipeline = u64;
    pub type VkPipelineCache = u64;
    pub type VkDescriptorPool = u64;
    pub type VkDescriptorSet = u64;
    pub type VkCommandPool = u64;
    pub type VkFence = u64;

    pub const VK_SUCCESS: VkResult = 0;
    pub const VK_API_VERSION_1_1: u32 = (1 << 22) | (1 << 12);
    pub const VK_WHOLE_SIZE: VkDeviceSize = u64::MAX;

    pub const VK_STRUCTURE_TYPE_APPLICATION_INFO: VkStructureType = 0;
    pub const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: VkStructureType = 1;
    pub const VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO: VkStructureType = 2;
    pub const VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO: VkStructureType = 3;
    pub const VK_STRUCTURE_TYPE_SUBMIT_INFO: VkStructureType = 4;
    pub const VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO: VkStructureType = 5;
    pub const VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE: VkStructureType = 6;
    pub const VK_STRUCTURE_TYPE_FENCE_CREATE_INFO: VkStructureType = 8;
    pub const VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO: VkStructureType = 12;
    pub const VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO: VkStructureType = 16;
    pub const VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO: VkStructureType = 18;
    pub const VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO: VkStructureType = 29;
    pub const VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO: VkStructureType = 30;
    pub const VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO: VkStructureType = 32;
    pub const VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO: VkStructureType = 33;
    pub const VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO: VkStructureType = 34;
    pub const VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET: VkStructureType = 35;
    pub const VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO: VkStructureType = 39;
    pub const VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO: VkStructureType = 40;
    pub const VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO: VkStructureType = 42;
    pub const VK_STRUCTURE_TYPE_MEMORY_BARRIER: VkStructureType = 46;
    pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2: VkStructureType = 1_000_059_001;
    pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES: VkStructureType =
        1_000_094_000;

    pub const VK_QUEUE_COMPUTE_BIT: VkFlags = 0x0000_0002;
    pub const VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT: VkFlags = 0x0000_0001;
    pub const VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT: VkFlags = 0x0000_0002;
    pub const VK_MEMORY_PROPERTY_HOST_COHERENT_BIT: VkFlags = 0x0000_0004;
    pub const VK_MEMORY_HEAP_DEVICE_LOCAL_BIT: VkFlags = 0x0000_0001;
    pub const VK_BUFFER_USAGE_TRANSFER_SRC_BIT: VkFlags = 0x0000_0001;
    pub const VK_BUFFER_USAGE_TRANSFER_DST_BIT: VkFlags = 0x0000_0002;
    pub const VK_BUFFER_USAGE_STORAGE_BUFFER_BIT: VkFlags = 0x0000_0020;
    pub const VK_SHADER_STAGE_COMPUTE_BIT: VkFlags = 0x0000_0020;
    pub const VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT: VkFlags = 0x0000_0800;
    pub const VK_PIPELINE_STAGE_TRANSFER_BIT: VkFlags = 0x0000_1000;
    pub const VK_ACCESS_SHADER_READ_BIT: VkFlags = 0x0000_0020;
    pub const VK_ACCESS_SHADER_WRITE_BIT: VkFlags = 0x0000_0040;
    pub const VK_ACCESS_TRANSFER_READ_BIT: VkFlags = 0x0000_0800;
    pub const VK_ACCESS_TRANSFER_WRITE_BIT: VkFlags = 0x0000_1000;
    pub const VK_DESCRIPTOR_TYPE_STORAGE_BUFFER: i32 = 7;
    pub const VK_PIPELINE_BIND_POINT_COMPUTE: i32 = 1;
    pub const VK_SUBGROUP_FEATURE_ARITHMETIC_BIT: VkFlags = 0x0000_0004;
    pub const VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT: VkFlags = 0x0000_0002;
    pub const VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT: VkFlags = 0x0000_0001;
    pub const VK_DESCRIPTOR_POOL_CREATE_FREE_DESCRIPTOR_SET_BIT: VkFlags = 0x0000_0001;

    #[repr(C)]
    pub struct VkApplicationInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub pApplicationName: *const c_char,
        pub applicationVersion: u32,
        pub pEngineName: *const c_char,
        pub engineVersion: u32,
        pub apiVersion: u32,
    }

    #[repr(C)]
    pub struct VkInstanceCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkFlags,
        pub pApplicationInfo: *const VkApplicationInfo,
        pub enabledLayerCount: u32,
        pub ppEnabledLayerNames: *const *const c_char,
        pub enabledExtensionCount: u32,
        pub ppEnabledExtensionNames: *const *const c_char,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkExtent3D {
        pub width: u32,
        pub height: u32,
        pub depth: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkQueueFamilyProperties {
        pub queueFlags: VkFlags,
        pub queueCount: u32,
        pub timestampValidBits: u32,
        pub minImageTransferGranularity: VkExtent3D,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkPhysicalDeviceLimits {
        pub maxImageDimension1D: u32,
        pub maxImageDimension2D: u32,
        pub maxImageDimension3D: u32,
        pub maxImageDimensionCube: u32,
        pub maxImageArrayLayers: u32,
        pub maxTexelBufferElements: u32,
        pub maxUniformBufferRange: u32,
        pub maxStorageBufferRange: u32,
        pub maxPushConstantsSize: u32,
        pub maxMemoryAllocationCount: u32,
        pub maxSamplerAllocationCount: u32,
        pub bufferImageGranularity: VkDeviceSize,
        pub sparseAddressSpaceSize: VkDeviceSize,
        pub maxBoundDescriptorSets: u32,
        pub maxPerStageDescriptorSamplers: u32,
        pub maxPerStageDescriptorUniformBuffers: u32,
        pub maxPerStageDescriptorStorageBuffers: u32,
        pub maxPerStageDescriptorSampledImages: u32,
        pub maxPerStageDescriptorStorageImages: u32,
        pub maxPerStageDescriptorInputAttachments: u32,
        pub maxPerStageResources: u32,
        pub maxDescriptorSetSamplers: u32,
        pub maxDescriptorSetUniformBuffers: u32,
        pub maxDescriptorSetUniformBuffersDynamic: u32,
        pub maxDescriptorSetStorageBuffers: u32,
        pub maxDescriptorSetStorageBuffersDynamic: u32,
        pub maxDescriptorSetSampledImages: u32,
        pub maxDescriptorSetStorageImages: u32,
        pub maxDescriptorSetInputAttachments: u32,
        pub maxVertexInputAttributes: u32,
        pub maxVertexInputBindings: u32,
        pub maxVertexInputAttributeOffset: u32,
        pub maxVertexInputBindingStride: u32,
        pub maxVertexOutputComponents: u32,
        pub maxTessellationGenerationLevel: u32,
        pub maxTessellationPatchSize: u32,
        pub maxTessellationControlPerVertexInputComponents: u32,
        pub maxTessellationControlPerVertexOutputComponents: u32,
        pub maxTessellationControlPerPatchOutputComponents: u32,
        pub maxTessellationControlTotalOutputComponents: u32,
        pub maxTessellationEvaluationInputComponents: u32,
        pub maxTessellationEvaluationOutputComponents: u32,
        pub maxGeometryShaderInvocations: u32,
        pub maxGeometryInputComponents: u32,
        pub maxGeometryOutputComponents: u32,
        pub maxGeometryOutputVertices: u32,
        pub maxGeometryTotalOutputComponents: u32,
        pub maxFragmentInputComponents: u32,
        pub maxFragmentOutputAttachments: u32,
        pub maxFragmentDualSrcAttachments: u32,
        pub maxFragmentCombinedOutputResources: u32,
        pub maxComputeSharedMemorySize: u32,
        pub maxComputeWorkGroupCount: [u32; 3],
        pub maxComputeWorkGroupInvocations: u32,
        pub maxComputeWorkGroupSize: [u32; 3],
        pub subPixelPrecisionBits: u32,
        pub subTexelPrecisionBits: u32,
        pub mipmapPrecisionBits: u32,
        pub maxDrawIndexedIndexValue: u32,
        pub maxDrawIndirectCount: u32,
        pub maxSamplerLodBias: f32,
        pub maxSamplerAnisotropy: f32,
        pub maxViewports: u32,
        pub maxViewportDimensions: [u32; 2],
        pub viewportBoundsRange: [f32; 2],
        pub viewportSubPixelBits: u32,
        pub minMemoryMapAlignment: usize,
        pub minTexelBufferOffsetAlignment: VkDeviceSize,
        pub minUniformBufferOffsetAlignment: VkDeviceSize,
        pub minStorageBufferOffsetAlignment: VkDeviceSize,
        pub minTexelOffset: i32,
        pub maxTexelOffset: u32,
        pub minTexelGatherOffset: i32,
        pub maxTexelGatherOffset: u32,
        pub minInterpolationOffset: f32,
        pub maxInterpolationOffset: f32,
        pub subPixelInterpolationOffsetBits: u32,
        pub maxFramebufferWidth: u32,
        pub maxFramebufferHeight: u32,
        pub maxFramebufferLayers: u32,
        pub framebufferColorSampleCounts: VkFlags,
        pub framebufferDepthSampleCounts: VkFlags,
        pub framebufferStencilSampleCounts: VkFlags,
        pub framebufferNoAttachmentsSampleCounts: VkFlags,
        pub maxColorAttachments: u32,
        pub sampledImageColorSampleCounts: VkFlags,
        pub sampledImageIntegerSampleCounts: VkFlags,
        pub sampledImageDepthSampleCounts: VkFlags,
        pub sampledImageStencilSampleCounts: VkFlags,
        pub storageImageSampleCounts: VkFlags,
        pub maxSampleMaskWords: u32,
        pub timestampComputeAndGraphics: VkBool32,
        pub timestampPeriod: f32,
        pub maxClipDistances: u32,
        pub maxCullDistances: u32,
        pub maxCombinedClipAndCullDistances: u32,
        pub discreteQueuePriorities: u32,
        pub pointSizeRange: [f32; 2],
        pub lineWidthRange: [f32; 2],
        pub pointSizeGranularity: f32,
        pub lineWidthGranularity: f32,
        pub strictLines: VkBool32,
        pub standardSampleLocations: VkBool32,
        pub optimalBufferCopyOffsetAlignment: VkDeviceSize,
        pub optimalBufferCopyRowPitchAlignment: VkDeviceSize,
        pub nonCoherentAtomSize: VkDeviceSize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkPhysicalDeviceSparseProperties {
        pub residencyStandard2DBlockShape: VkBool32,
        pub residencyStandard2DMultisampleBlockShape: VkBool32,
        pub residencyStandard3DBlockShape: VkBool32,
        pub residencyAlignedMipSize: VkBool32,
        pub residencyNonResidentStrict: VkBool32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkPhysicalDeviceProperties {
        pub apiVersion: u32,
        pub driverVersion: u32,
        pub vendorID: u32,
        pub deviceID: u32,
        pub deviceType: u32,
        pub deviceName: [c_char; 256],
        pub pipelineCacheUUID: [u8; 16],
        pub limits: VkPhysicalDeviceLimits,
        pub sparseProperties: VkPhysicalDeviceSparseProperties,
    }

    #[repr(C)]
    pub struct VkPhysicalDeviceProperties2 {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub properties: VkPhysicalDeviceProperties,
    }

    #[repr(C)]
    pub struct VkPhysicalDeviceSubgroupProperties {
        pub sType: VkStructureType,
        pub pNext: *mut c_void,
        pub subgroupSize: u32,
        pub supportedStages: VkFlags,
        pub supportedOperations: VkFlags,
        pub quadOperationsInAllStages: VkBool32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkMemoryType {
        pub propertyFlags: VkFlags,
        pub heapIndex: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkMemoryHeap {
        pub size: VkDeviceSize,
        pub flags: VkFlags,
    }

    #[repr(C)]
    pub struct VkPhysicalDeviceMemoryProperties {
        pub memoryTypeCount: u32,
        pub memoryTypes: [VkMemoryType; 32],
        pub memoryHeapCount: u32,
        pub memoryHeaps: [VkMemoryHeap; 16],
    }

    #[repr(C)]
    pub struct VkDeviceQueueCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkFlags,
        pub queueFamilyIndex: u32,
        pub queueCount: u32,
        pub pQueuePriorities: *const f32,
    }

    #[repr(C)]
    pub struct VkDeviceCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkFlags,
        pub queueCreateInfoCount: u32,
        pub pQueueCreateInfos: *const VkDeviceQueueCreateInfo,
        pub enabledLayerCount: u32,
        pub ppEnabledLayerNames: *const *const c_char,
        pub enabledExtensionCount: u32,
        pub ppEnabledExtensionNames: *const *const c_char,
        pub pEnabledFeatures: *const c_void,
    }

    #[repr(C)]
    pub struct VkShaderModuleCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkFlags,
        pub codeSize: usize,
        pub pCode: *const u32,
    }

    #[repr(C)]
    pub struct VkDescriptorSetLayoutBinding {
        pub binding: u32,
        pub descriptorType: i32,
        pub descriptorCount: u32,
        pub stageFlags: VkFlags,
        pub pImmutableSamplers: *const c_void,
    }

    #[repr(C)]
    pub struct VkDescriptorSetLayoutCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkFlags,
        pub bindingCount: u32,
        pub pBindings: *const VkDescriptorSetLayoutBinding,
    }

    #[repr(C)]
    pub struct VkPushConstantRange {
        pub stageFlags: VkFlags,
        pub offset: u32,
        pub size: u32,
    }

    #[repr(C)]
    pub struct VkPipelineLayoutCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkFlags,
        pub setLayoutCount: u32,
        pub pSetLayouts: *const VkDescriptorSetLayout,
        pub pushConstantRangeCount: u32,
        pub pPushConstantRanges: *const VkPushConstantRange,
    }

    #[repr(C)]
    pub struct VkPipelineShaderStageCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkFlags,
        pub stage: VkFlags,
        pub module: VkShaderModule,
        pub pName: *const c_char,
        pub pSpecializationInfo: *const c_void,
    }

    #[repr(C)]
    pub struct VkComputePipelineCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkFlags,
        pub stage: VkPipelineShaderStageCreateInfo,
        pub layout: VkPipelineLayout,
        pub basePipelineHandle: VkPipeline,
        pub basePipelineIndex: i32,
    }

    #[repr(C)]
    pub struct VkBufferCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkFlags,
        pub size: VkDeviceSize,
        pub usage: VkFlags,
        pub sharingMode: i32,
        pub queueFamilyIndexCount: u32,
        pub pQueueFamilyIndices: *const u32,
    }

    #[repr(C)]
    pub struct VkMemoryRequirements {
        pub size: VkDeviceSize,
        pub alignment: VkDeviceSize,
        pub memoryTypeBits: u32,
    }

    #[repr(C)]
    pub struct VkMemoryAllocateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub allocationSize: VkDeviceSize,
        pub memoryTypeIndex: u32,
    }

    #[repr(C)]
    pub struct VkMappedMemoryRange {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub memory: VkDeviceMemory,
        pub offset: VkDeviceSize,
        pub size: VkDeviceSize,
    }

    #[repr(C)]
    pub struct VkCommandPoolCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkFlags,
        pub queueFamilyIndex: u32,
    }

    #[repr(C)]
    pub struct VkCommandBufferAllocateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub commandPool: VkCommandPool,
        pub level: i32,
        pub commandBufferCount: u32,
    }

    #[repr(C)]
    pub struct VkCommandBufferBeginInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkFlags,
        pub pInheritanceInfo: *const c_void,
    }

    #[repr(C)]
    pub struct VkDescriptorPoolSize {
        pub r#type: i32,
        pub descriptorCount: u32,
    }

    #[repr(C)]
    pub struct VkDescriptorPoolCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkFlags,
        pub maxSets: u32,
        pub poolSizeCount: u32,
        pub pPoolSizes: *const VkDescriptorPoolSize,
    }

    #[repr(C)]
    pub struct VkDescriptorSetAllocateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub descriptorPool: VkDescriptorPool,
        pub descriptorSetCount: u32,
        pub pSetLayouts: *const VkDescriptorSetLayout,
    }

    #[repr(C)]
    pub struct VkDescriptorBufferInfo {
        pub buffer: VkBuffer,
        pub offset: VkDeviceSize,
        pub range: VkDeviceSize,
    }

    #[repr(C)]
    pub struct VkWriteDescriptorSet {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub dstSet: VkDescriptorSet,
        pub dstBinding: u32,
        pub dstArrayElement: u32,
        pub descriptorCount: u32,
        pub descriptorType: i32,
        pub pImageInfo: *const c_void,
        pub pBufferInfo: *const VkDescriptorBufferInfo,
        pub pTexelBufferView: *const c_void,
    }

    #[repr(C)]
    pub struct VkSubmitInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub waitSemaphoreCount: u32,
        pub pWaitSemaphores: *const u64,
        pub pWaitDstStageMask: *const VkFlags,
        pub commandBufferCount: u32,
        pub pCommandBuffers: *const VkCommandBuffer,
        pub signalSemaphoreCount: u32,
        pub pSignalSemaphores: *const u64,
    }

    #[repr(C)]
    pub struct VkFenceCreateInfo {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub flags: VkFlags,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkExtensionProperties {
        pub extensionName: [c_char; 256],
        pub specVersion: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct VkBufferCopy {
        pub srcOffset: VkDeviceSize,
        pub dstOffset: VkDeviceSize,
        pub size: VkDeviceSize,
    }

    #[repr(C)]
    pub struct VkMemoryBarrier {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub srcAccessMask: VkFlags,
        pub dstAccessMask: VkFlags,
    }

    pub type PfnGetInstanceProcAddr =
        unsafe extern "system" fn(VkInstance, *const c_char) -> *const c_void;
    pub type PfnGetDeviceProcAddr =
        unsafe extern "system" fn(VkDevice, *const c_char) -> *const c_void;
    pub type PfnCreateInstance = unsafe extern "system" fn(
        *const VkInstanceCreateInfo,
        *const c_void,
        *mut VkInstance,
    ) -> VkResult;
    pub type PfnDestroyInstance = unsafe extern "system" fn(VkInstance, *const c_void);
    pub type PfnEnumeratePhysicalDevices =
        unsafe extern "system" fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> VkResult;
    pub type PfnGetPhysicalDeviceProperties =
        unsafe extern "system" fn(VkPhysicalDevice, *mut VkPhysicalDeviceProperties);
    pub type PfnGetPhysicalDeviceProperties2 =
        unsafe extern "system" fn(VkPhysicalDevice, *mut VkPhysicalDeviceProperties2);
    pub type PfnEnumerateDeviceExtensionProperties = unsafe extern "system" fn(
        VkPhysicalDevice,
        *const c_char,
        *mut u32,
        *mut VkExtensionProperties,
    ) -> VkResult;
    pub type PfnGetPhysicalDeviceMemoryProperties =
        unsafe extern "system" fn(VkPhysicalDevice, *mut VkPhysicalDeviceMemoryProperties);
    pub type PfnGetPhysicalDeviceQueueFamilyProperties =
        unsafe extern "system" fn(VkPhysicalDevice, *mut u32, *mut VkQueueFamilyProperties);
    pub type PfnCreateDevice = unsafe extern "system" fn(
        VkPhysicalDevice,
        *const VkDeviceCreateInfo,
        *const c_void,
        *mut VkDevice,
    ) -> VkResult;
    pub type PfnDestroyDevice = unsafe extern "system" fn(VkDevice, *const c_void);
    pub type PfnGetDeviceQueue = unsafe extern "system" fn(VkDevice, u32, u32, *mut VkQueue);
    pub type PfnCreateShaderModule = unsafe extern "system" fn(
        VkDevice,
        *const VkShaderModuleCreateInfo,
        *const c_void,
        *mut VkShaderModule,
    ) -> VkResult;
    pub type PfnDestroyShaderModule =
        unsafe extern "system" fn(VkDevice, VkShaderModule, *const c_void);
    pub type PfnCreateDescriptorSetLayout = unsafe extern "system" fn(
        VkDevice,
        *const VkDescriptorSetLayoutCreateInfo,
        *const c_void,
        *mut VkDescriptorSetLayout,
    ) -> VkResult;
    pub type PfnDestroyDescriptorSetLayout =
        unsafe extern "system" fn(VkDevice, VkDescriptorSetLayout, *const c_void);
    pub type PfnCreatePipelineLayout = unsafe extern "system" fn(
        VkDevice,
        *const VkPipelineLayoutCreateInfo,
        *const c_void,
        *mut VkPipelineLayout,
    ) -> VkResult;
    pub type PfnDestroyPipelineLayout =
        unsafe extern "system" fn(VkDevice, VkPipelineLayout, *const c_void);
    pub type PfnCreateComputePipelines = unsafe extern "system" fn(
        VkDevice,
        VkPipelineCache,
        u32,
        *const VkComputePipelineCreateInfo,
        *const c_void,
        *mut VkPipeline,
    ) -> VkResult;
    pub type PfnDestroyPipeline = unsafe extern "system" fn(VkDevice, VkPipeline, *const c_void);
    pub type PfnCreateBuffer = unsafe extern "system" fn(
        VkDevice,
        *const VkBufferCreateInfo,
        *const c_void,
        *mut VkBuffer,
    ) -> VkResult;
    pub type PfnDestroyBuffer = unsafe extern "system" fn(VkDevice, VkBuffer, *const c_void);
    pub type PfnGetBufferMemoryRequirements =
        unsafe extern "system" fn(VkDevice, VkBuffer, *mut VkMemoryRequirements);
    pub type PfnAllocateMemory = unsafe extern "system" fn(
        VkDevice,
        *const VkMemoryAllocateInfo,
        *const c_void,
        *mut VkDeviceMemory,
    ) -> VkResult;
    pub type PfnFreeMemory = unsafe extern "system" fn(VkDevice, VkDeviceMemory, *const c_void);
    pub type PfnBindBufferMemory =
        unsafe extern "system" fn(VkDevice, VkBuffer, VkDeviceMemory, VkDeviceSize) -> VkResult;
    pub type PfnMapMemory = unsafe extern "system" fn(
        VkDevice,
        VkDeviceMemory,
        VkDeviceSize,
        VkDeviceSize,
        VkFlags,
        *mut *mut c_void,
    ) -> VkResult;
    pub type PfnUnmapMemory = unsafe extern "system" fn(VkDevice, VkDeviceMemory);
    pub type PfnFlushOrInvalidateMappedMemoryRanges =
        unsafe extern "system" fn(VkDevice, u32, *const VkMappedMemoryRange) -> VkResult;
    pub type PfnCreateCommandPool = unsafe extern "system" fn(
        VkDevice,
        *const VkCommandPoolCreateInfo,
        *const c_void,
        *mut VkCommandPool,
    ) -> VkResult;
    pub type PfnDestroyCommandPool =
        unsafe extern "system" fn(VkDevice, VkCommandPool, *const c_void);
    pub type PfnAllocateCommandBuffers = unsafe extern "system" fn(
        VkDevice,
        *const VkCommandBufferAllocateInfo,
        *mut VkCommandBuffer,
    ) -> VkResult;
    pub type PfnBeginCommandBuffer =
        unsafe extern "system" fn(VkCommandBuffer, *const VkCommandBufferBeginInfo) -> VkResult;
    pub type PfnEndCommandBuffer = unsafe extern "system" fn(VkCommandBuffer) -> VkResult;
    pub type PfnResetCommandBuffer =
        unsafe extern "system" fn(VkCommandBuffer, VkFlags) -> VkResult;
    pub type PfnCmdBindPipeline = unsafe extern "system" fn(VkCommandBuffer, i32, VkPipeline);
    pub type PfnCmdCopyBuffer =
        unsafe extern "system" fn(VkCommandBuffer, VkBuffer, VkBuffer, u32, *const VkBufferCopy);
    pub type PfnCmdBindDescriptorSets = unsafe extern "system" fn(
        VkCommandBuffer,
        i32,
        VkPipelineLayout,
        u32,
        u32,
        *const VkDescriptorSet,
        u32,
        *const u32,
    );
    pub type PfnCmdPushConstants = unsafe extern "system" fn(
        VkCommandBuffer,
        VkPipelineLayout,
        VkFlags,
        u32,
        u32,
        *const c_void,
    );
    pub type PfnCmdDispatch = unsafe extern "system" fn(VkCommandBuffer, u32, u32, u32);
    pub type PfnCmdPipelineBarrier = unsafe extern "system" fn(
        VkCommandBuffer,
        VkFlags,
        VkFlags,
        VkFlags,
        u32,
        *const VkMemoryBarrier,
        u32,
        *const c_void,
        u32,
        *const c_void,
    );
    pub type PfnCreateDescriptorPool = unsafe extern "system" fn(
        VkDevice,
        *const VkDescriptorPoolCreateInfo,
        *const c_void,
        *mut VkDescriptorPool,
    ) -> VkResult;
    pub type PfnDestroyDescriptorPool =
        unsafe extern "system" fn(VkDevice, VkDescriptorPool, *const c_void);
    pub type PfnAllocateDescriptorSets = unsafe extern "system" fn(
        VkDevice,
        *const VkDescriptorSetAllocateInfo,
        *mut VkDescriptorSet,
    ) -> VkResult;
    pub type PfnUpdateDescriptorSets =
        unsafe extern "system" fn(VkDevice, u32, *const VkWriteDescriptorSet, u32, *const c_void);
    pub type PfnCreateFence = unsafe extern "system" fn(
        VkDevice,
        *const VkFenceCreateInfo,
        *const c_void,
        *mut VkFence,
    ) -> VkResult;
    pub type PfnDestroyFence = unsafe extern "system" fn(VkDevice, VkFence, *const c_void);
    pub type PfnWaitForFences =
        unsafe extern "system" fn(VkDevice, u32, *const VkFence, VkBool32, u64) -> VkResult;
    pub type PfnResetFences = unsafe extern "system" fn(VkDevice, u32, *const VkFence) -> VkResult;
    pub type PfnQueueSubmit =
        unsafe extern "system" fn(VkQueue, u32, *const VkSubmitInfo, VkFence) -> VkResult;
    pub type PfnDeviceWaitIdle = unsafe extern "system" fn(VkDevice) -> VkResult;

    pub enum VulkanLibHandle {
        #[cfg(unix)]
        Unix(*mut c_void),
        #[cfg(windows)]
        Windows(libloading::Library),
        #[cfg(test)]
        Mock,
    }

    unsafe impl Send for VulkanLibHandle {}
    unsafe impl Sync for VulkanLibHandle {}

    impl VulkanLibHandle {
        pub unsafe fn lookup_raw_symbol(&self, name: &CStr) -> *const c_void {
            match self {
                #[cfg(unix)]
                Self::Unix(handle) => {
                    if handle.is_null() {
                        std::ptr::null()
                    } else {
                        libc::dlsym(*handle, name.as_ptr())
                    }
                }
                #[cfg(windows)]
                Self::Windows(lib) => lib
                    .get::<*const c_void>(name.to_bytes_with_nul())
                    .map(|sym| *sym)
                    .unwrap_or(std::ptr::null()),
                #[cfg(test)]
                Self::Mock => std::ptr::null(),
            }
        }
    }

    impl Drop for VulkanLibHandle {
        fn drop(&mut self) {
            match self {
                #[cfg(unix)]
                Self::Unix(handle) => {
                    if !handle.is_null() {
                        unsafe {
                            libc::dlclose(*handle);
                        }
                    }
                }
                #[cfg(windows)]
                Self::Windows(_) => {}
                #[cfg(test)]
                Self::Mock => {}
            }
        }
    }

    pub unsafe fn open_vulkan_library() -> Option<(VulkanLibHandle, PfnGetInstanceProcAddr)> {
        #[cfg(unix)]
        {
            let candidates: &[&CStr] = {
                #[cfg(target_os = "android")]
                {
                    &[c"libvulkan.so"]
                }
                #[cfg(target_os = "macos")]
                {
                    &[
                        c"libMoltenVK.dylib",
                        c"libvulkan.1.dylib",
                        c"libvulkan.dylib",
                    ]
                }
                #[cfg(all(unix, not(target_os = "android"), not(target_os = "macos")))]
                {
                    &[c"libvulkan.so.1", c"libvulkan.so"]
                }
            };

            for &name in candidates {
                let handle = libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
                if handle.is_null() {
                    continue;
                }
                let sym = libc::dlsym(handle, c"vkGetInstanceProcAddr".as_ptr());
                if !sym.is_null() {
                    let get_proc: PfnGetInstanceProcAddr = std::mem::transmute(sym);
                    return Some((VulkanLibHandle::Unix(handle), get_proc));
                }
                libc::dlclose(handle);
            }
            None
        }

        #[cfg(windows)]
        {
            let mut candidates: Vec<std::path::PathBuf> =
                vec![std::path::PathBuf::from("vulkan-1.dll")];
            if let Some(root) =
                std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR"))
            {
                candidates.push(
                    std::path::Path::new(&root)
                        .join("System32")
                        .join("vulkan-1.dll"),
                );
            }
            for candidate in candidates {
                let Ok(lib) = libloading::Library::new(&candidate) else {
                    continue;
                };
                if let Ok(sym) = lib.get::<PfnGetInstanceProcAddr>(b"vkGetInstanceProcAddr\0") {
                    let get_proc: PfnGetInstanceProcAddr = *sym;
                    return Some((VulkanLibHandle::Windows(lib), get_proc));
                }
            }
            None
        }
    }

    pub fn c_char_buf_to_string(buf: &[c_char]) -> String {
        let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let bytes: Vec<u8> = buf[..len].iter().map(|&b| b as u8).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Monotonic generation counter assigned to every allocated Vulkan storage buffer so
/// recycled `VkBuffer` handles from `vkDestroyBuffer` + `vkCreateBuffer` can never
/// collide (ABA) in [`VulkanDispatchState::desc_cache`].
#[cfg(any(unix, windows))]
static NEXT_VULKAN_BUF_GEN_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

#[cfg(any(unix, windows))]
#[inline]
fn next_buf_gen_id() -> u64 {
    NEXT_VULKAN_BUF_GEN_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[cfg(any(unix, windows))]
type VulkanDescBufKey = (vk_ffi::VkBuffer, u64);

/// Host-visible Vulkan storage buffer (zero-copy UMA on Android mobile GPUs).
#[cfg(any(unix, windows))]
struct VulkanStorageBuffer {
    buffer: vk_ffi::VkBuffer,
    gen_id: u64,
    memory: vk_ffi::VkDeviceMemory,
    mapped: *mut std::ffi::c_void,
    size_bytes: u64,
    coherent: bool,
}

#[cfg(any(unix, windows))]
impl VulkanStorageBuffer {
    #[inline]
    const fn desc_key(&self) -> VulkanDescBufKey {
        (self.buffer, self.gen_id)
    }
}

/// Persistent GPU-resident GGUF weight slab split into `<= maxStorageBufferRange`
/// chunks (`<= 2 GiB - 4 KiB` so all in-shader `u32` byte offsets are overflow-free).
///
/// Drop order invariant: must be dropped **before** the [`VulkanComputeBackend`]
/// that created it (enforced automatically by field order in `GpuComputeExecutor::Vulkan`).
pub struct VulkanWeightRegion {
    #[cfg(any(unix, windows))]
    chunks: Vec<VulkanStorageBuffer>,
    #[cfg(any(unix, windows))]
    device: vk_ffi::VkDevice,
    #[cfg(any(unix, windows))]
    unmap_memory: vk_ffi::PfnUnmapMemory,
    #[cfg(any(unix, windows))]
    destroy_buffer: vk_ffi::PfnDestroyBuffer,
    #[cfg(any(unix, windows))]
    free_memory: vk_ffi::PfnFreeMemory,
    chunk_cap: usize,
    byte_len: usize,
    unified_memory: bool,
}

#[cfg(any(unix, windows))]
unsafe impl Send for VulkanWeightRegion {}
#[cfg(any(unix, windows))]
unsafe impl Sync for VulkanWeightRegion {}

#[cfg(any(unix, windows))]
impl Drop for VulkanWeightRegion {
    fn drop(&mut self) {
        unsafe {
            for chunk in self.chunks.drain(..) {
                (self.unmap_memory)(self.device, chunk.memory);
                (self.destroy_buffer)(self.device, chunk.buffer, std::ptr::null());
                (self.free_memory)(self.device, chunk.memory, std::ptr::null());
            }
        }
    }
}

impl VulkanWeightRegion {
    /// Total GGUF weight backing length in bytes.
    #[inline]
    pub fn byte_len(&self) -> usize {
        self.byte_len
    }

    /// Number of Vulkan storage buffer chunks backing this weight slab.
    #[inline]
    pub fn chunk_count(&self) -> usize {
        #[cfg(any(unix, windows))]
        {
            self.chunks.len()
        }
        #[cfg(not(any(unix, windows)))]
        {
            0
        }
    }

    /// Maximum byte size of each chunk (4 KiB aligned, `<= maxStorageBufferRange`).
    #[inline]
    pub fn chunk_cap(&self) -> usize {
        self.chunk_cap
    }

    /// Returns `true` when weights reside in a unified `DEVICE_LOCAL | HOST_VISIBLE` UMA heap.
    #[inline]
    pub fn is_unified_memory(&self) -> bool {
        self.unified_memory
    }

    /// Raw Vulkan `VkBuffer` handle for `chunk_idx` (used for pre-baked Single-CB descriptor sets).
    #[cfg(any(unix, windows))]
    #[inline]
    pub fn chunk_buffer_handle(&self, chunk_idx: usize) -> Option<u64> {
        self.chunks.get(chunk_idx).map(|c| c.buffer)
    }

    /// Raw Vulkan `VkBuffer` handle (unavailable on unsupported stubs).
    #[cfg(not(any(unix, windows)))]
    #[inline]
    pub fn chunk_buffer_handle(&self, _chunk_idx: usize) -> Option<u64> {
        None
    }

    /// Resolve `(chunk_idx, byte_offset_in_chunk)` for a raw byte slice in the weight slab
    /// (used by F32 norm weights and quantized matrices in Single-CB Vulkan decode).
    pub fn resolve_byte_slice(&self, byte_offset: usize, byte_len: usize) -> Result<(usize, u32)> {
        ensure!(
            byte_len > 0 && self.chunk_cap > 0,
            "Vulkan weight slice must be non-empty"
        );
        let end = byte_offset
            .checked_add(byte_len)
            .ok_or_else(|| anyhow::anyhow!("Vulkan weight slice offset overflow"))?;
        ensure!(
            end <= self.byte_len,
            "Vulkan weight slice [{byte_offset}..{end}) exceeds slab length {}",
            self.byte_len
        );
        let start_chunk = byte_offset / self.chunk_cap;
        let end_chunk = (end - 1) / self.chunk_cap;
        ensure!(
            start_chunk == end_chunk,
            "Vulkan weight slice [{byte_offset}..{end}) straddles chunk boundary"
        );
        let in_chunk = byte_offset - start_chunk * self.chunk_cap;
        let off = u32::try_from(in_chunk)
            .map_err(|_| anyhow::anyhow!("Vulkan chunk byte offset overflow"))?;
        Ok((start_chunk, off))
    }

    /// Returns `true` when `[byte_offset .. byte_offset + byte_len]` lies cleanly inside
    /// a single Vulkan storage buffer chunk and satisfies format alignment invariants.
    pub fn can_resolve_slice(&self, qtype: GgmlType, byte_offset: usize, byte_len: usize) -> bool {
        if byte_len == 0 || !VulkanComputeBackend::supports_qtype(qtype) {
            return false;
        }
        let Some(end) = byte_offset.checked_add(byte_len) else {
            return false;
        };
        if end > self.byte_len || self.chunk_cap == 0 {
            return false;
        }
        if matches!(qtype, GgmlType::F32 | GgmlType::Iq4Xs | GgmlType::Q4K)
            && !byte_offset.is_multiple_of(4)
        {
            return false;
        }
        let start_chunk = byte_offset / self.chunk_cap;
        let end_chunk = (end - 1) / self.chunk_cap;
        if start_chunk != end_chunk {
            return false;
        }
        let local_end = end - start_chunk * self.chunk_cap;
        u32::try_from(local_end).is_ok()
    }

    #[cfg(any(unix, windows))]
    fn resolve_chunk(
        &self,
        qtype: GgmlType,
        byte_offset: usize,
        byte_len: usize,
    ) -> Result<(usize, u32)> {
        ensure!(
            self.can_resolve_slice(qtype, byte_offset, byte_len),
            "Vulkan weight slice [{byte_offset}..{}) unsupported or straddles {} B chunk boundary ({})",
            byte_offset.saturating_add(byte_len),
            self.chunk_cap,
            qtype.name()
        );
        let chunk_idx = byte_offset / self.chunk_cap;
        let in_chunk = byte_offset - chunk_idx * self.chunk_cap;
        let w_off = if matches!(qtype, GgmlType::F32) {
            u32::try_from(in_chunk / 4)
                .map_err(|_| anyhow::anyhow!("Vulkan F32 word offset overflow"))?
        } else {
            u32::try_from(in_chunk).map_err(|_| anyhow::anyhow!("Vulkan byte offset overflow"))?
        };
        Ok((chunk_idx, w_off))
    }
}

/// Persistent host-visible / UMA Vulkan GPU storage buffer with safe host slice access
/// and RAII cleanup. Drop order invariant: must be dropped **before** the
/// [`VulkanComputeBackend`] that allocated it.
pub struct VulkanBuffer {
    #[cfg(any(unix, windows))]
    raw: VulkanStorageBuffer,
    logical_bytes: usize,
    #[cfg(any(unix, windows))]
    device: vk_ffi::VkDevice,
    #[cfg(any(unix, windows))]
    unmap_memory: vk_ffi::PfnUnmapMemory,
    #[cfg(any(unix, windows))]
    destroy_buffer: vk_ffi::PfnDestroyBuffer,
    #[cfg(any(unix, windows))]
    free_memory: vk_ffi::PfnFreeMemory,
    #[cfg(any(unix, windows))]
    flush_mem: vk_ffi::PfnFlushOrInvalidateMappedMemoryRanges,
    #[cfg(any(unix, windows))]
    invalidate_mem: vk_ffi::PfnFlushOrInvalidateMappedMemoryRanges,
}

#[cfg(any(unix, windows))]
unsafe impl Send for VulkanBuffer {}
#[cfg(any(unix, windows))]
unsafe impl Sync for VulkanBuffer {}

#[cfg(any(unix, windows))]
impl Drop for VulkanBuffer {
    fn drop(&mut self) {
        unsafe {
            (self.unmap_memory)(self.device, self.raw.memory);
            (self.destroy_buffer)(self.device, self.raw.buffer, std::ptr::null());
            (self.free_memory)(self.device, self.raw.memory, std::ptr::null());
        }
    }
}

impl VulkanBuffer {
    /// Logical allocated size in bytes.
    #[inline]
    pub fn byte_len(&self) -> usize {
        self.logical_bytes
    }

    /// Monotonic generation ID distinguishing this allocation from recycled `VkBuffer` handles.
    #[inline]
    pub fn gen_id(&self) -> u64 {
        #[cfg(any(unix, windows))]
        {
            self.raw.gen_id
        }
        #[cfg(not(any(unix, windows)))]
        {
            0
        }
    }

    /// Raw Vulkan `VkBuffer` handle (`0` on non-Unix stubs).
    #[inline]
    pub fn raw_handle(&self) -> u64 {
        #[cfg(any(unix, windows))]
        {
            self.raw.buffer
        }
        #[cfg(not(any(unix, windows)))]
        {
            0
        }
    }

    /// Copy `src` into this buffer and flush non-coherent memory if required.
    pub fn write_f32(&mut self, src: &[f32]) -> Result<()> {
        let bytes = std::mem::size_of_val(src);
        ensure!(
            bytes <= self.logical_bytes,
            "VulkanBuffer::write_f32 overflow ({bytes} > {})",
            self.logical_bytes
        );
        #[cfg(any(unix, windows))]
        unsafe {
            std::ptr::copy_nonoverlapping(
                src.as_ptr().cast::<u8>(),
                self.raw.mapped.cast::<u8>(),
                bytes,
            );
            if !self.raw.coherent {
                let range = vk_ffi::VkMappedMemoryRange {
                    sType: vk_ffi::VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                    pNext: std::ptr::null(),
                    memory: self.raw.memory,
                    offset: 0,
                    size: vk_ffi::VK_WHOLE_SIZE,
                };
                let res = (self.flush_mem)(self.device, 1, &range);
                ensure!(
                    res == vk_ffi::VK_SUCCESS,
                    "VulkanBuffer::write_f32: vkFlushMappedMemoryRanges failed (VkResult={res})"
                );
            }
        }
        Ok(())
    }

    /// Invalidate non-coherent memory (if needed) and read `dst.len()` `f32` values.
    pub fn read_f32(&self, dst: &mut [f32]) -> Result<()> {
        let bytes = std::mem::size_of_val(dst);
        ensure!(
            bytes <= self.logical_bytes,
            "VulkanBuffer::read_f32 overflow ({bytes} > {})",
            self.logical_bytes
        );
        #[cfg(any(unix, windows))]
        unsafe {
            if !self.raw.coherent {
                let range = vk_ffi::VkMappedMemoryRange {
                    sType: vk_ffi::VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                    pNext: std::ptr::null(),
                    memory: self.raw.memory,
                    offset: 0,
                    size: vk_ffi::VK_WHOLE_SIZE,
                };
                let res = (self.invalidate_mem)(self.device, 1, &range);
                ensure!(
                    res == vk_ffi::VK_SUCCESS,
                    "VulkanBuffer::read_f32: vkInvalidateMappedMemoryRanges failed (VkResult={res})"
                );
            }
            std::ptr::copy_nonoverlapping(
                self.raw.mapped.cast::<u8>(),
                dst.as_mut_ptr().cast::<u8>(),
                bytes,
            );
        }
        Ok(())
    }

    /// Invalidate non-coherent memory (if needed) and read `dst.len()` `u32` values (e.g. 4-byte argmax ID).
    pub fn read_u32(&self, dst: &mut [u32]) -> Result<()> {
        let bytes = std::mem::size_of_val(dst);
        ensure!(
            bytes <= self.logical_bytes,
            "VulkanBuffer::read_u32 overflow ({bytes} > {})",
            self.logical_bytes
        );
        #[cfg(any(unix, windows))]
        unsafe {
            if !self.raw.coherent {
                let range = vk_ffi::VkMappedMemoryRange {
                    sType: vk_ffi::VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                    pNext: std::ptr::null(),
                    memory: self.raw.memory,
                    offset: 0,
                    size: vk_ffi::VK_WHOLE_SIZE,
                };
                let res = (self.invalidate_mem)(self.device, 1, &range);
                ensure!(
                    res == vk_ffi::VK_SUCCESS,
                    "VulkanBuffer::read_u32: vkInvalidateMappedMemoryRanges failed (VkResult={res})"
                );
            }
            std::ptr::copy_nonoverlapping(
                self.raw.mapped.cast::<u8>(),
                dst.as_mut_ptr().cast::<u8>(),
                bytes,
            );
        }
        Ok(())
    }

    /// Copy raw bytes into this buffer (e.g. restoring an SWA KV checkpoint) and flush if needed.
    pub fn write_bytes(&mut self, src: &[u8]) -> Result<()> {
        ensure!(
            src.len() <= self.logical_bytes,
            "VulkanBuffer::write_bytes overflow ({} > {})",
            src.len(),
            self.logical_bytes
        );
        #[cfg(any(unix, windows))]
        unsafe {
            std::ptr::copy_nonoverlapping(src.as_ptr(), self.raw.mapped.cast::<u8>(), src.len());
            if !self.raw.coherent {
                let range = vk_ffi::VkMappedMemoryRange {
                    sType: vk_ffi::VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                    pNext: std::ptr::null(),
                    memory: self.raw.memory,
                    offset: 0,
                    size: vk_ffi::VK_WHOLE_SIZE,
                };
                let res = (self.flush_mem)(self.device, 1, &range);
                ensure!(
                    res == vk_ffi::VK_SUCCESS,
                    "VulkanBuffer::write_bytes: vkFlushMappedMemoryRanges failed (VkResult={res})"
                );
            }
        }
        Ok(())
    }

    /// Read raw bytes from this buffer (e.g. capturing an SWA KV checkpoint) after invalidation.
    pub fn read_bytes(&self, dst: &mut [u8]) -> Result<()> {
        ensure!(
            dst.len() <= self.logical_bytes,
            "VulkanBuffer::read_bytes overflow ({} > {})",
            dst.len(),
            self.logical_bytes
        );
        #[cfg(any(unix, windows))]
        unsafe {
            if !self.raw.coherent {
                let range = vk_ffi::VkMappedMemoryRange {
                    sType: vk_ffi::VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                    pNext: std::ptr::null(),
                    memory: self.raw.memory,
                    offset: 0,
                    size: vk_ffi::VK_WHOLE_SIZE,
                };
                let res = (self.invalidate_mem)(self.device, 1, &range);
                ensure!(
                    res == vk_ffi::VK_SUCCESS,
                    "VulkanBuffer::read_bytes: vkInvalidateMappedMemoryRanges failed (VkResult={res})"
                );
            }
            std::ptr::copy_nonoverlapping(
                self.raw.mapped.cast::<u8>(),
                dst.as_mut_ptr(),
                dst.len(),
            );
        }
        Ok(())
    }
}

/// One encoded GPU operation inside [`VulkanComputeBackend::execute_single_cb`].
#[derive(Debug, Clone, Copy)]
pub enum VulkanSingleCbOp {
    /// Compute-to-compute memory barrier (`SHADER_WRITE_BIT -> SHADER_READ_BIT | SHADER_WRITE_BIT`).
    Barrier,
    /// GPU-side buffer copy (`vkCmdCopyBuffer`) with transfer synchronization for batched prefill.
    CopyBuffer {
        /// Source `VkBuffer` handle.
        src: u64,
        /// Destination `VkBuffer` handle.
        dst: u64,
        /// Source byte offset.
        src_offset: u64,
        /// Destination byte offset.
        dst_offset: u64,
        /// Byte length to copy.
        size: u64,
    },
    /// Compute dispatch binding a pre-baked descriptor set and 24-byte push constants.
    Dispatch {
        /// Compiled SPIR-V pipeline kind.
        kind: VulkanKernelKind,
        /// Pre-baked `VkDescriptorSet` handle returned by [`VulkanSingleCbPool::bake_desc_set`].
        desc_set: u64,
        /// 6 × `u32` (24-byte) push constants.
        pc: [u32; 6],
        /// Workgroup count X.
        groups_x: u32,
        /// Workgroup count Y.
        groups_y: u32,
        /// Workgroup count Z.
        groups_z: u32,
    },
}

/// Dedicated Vulkan descriptor pool storing pre-baked 4-SSBO descriptor sets for
/// zero-driver-overhead single-command-buffer decode. Drop order invariant: must be
/// dropped **before** the [`VulkanComputeBackend`] that created it.
pub struct VulkanSingleCbPool {
    #[cfg(any(unix, windows))]
    device: vk_ffi::VkDevice,
    #[cfg(any(unix, windows))]
    pool: vk_ffi::VkDescriptorPool,
    #[cfg(any(unix, windows))]
    sets: Vec<vk_ffi::VkDescriptorSet>,
    next_free: usize,
    #[cfg(any(unix, windows))]
    destroy_desc_pool: vk_ffi::PfnDestroyDescriptorPool,
    #[cfg(any(unix, windows))]
    update_desc_sets: vk_ffi::PfnUpdateDescriptorSets,
}

#[cfg(any(unix, windows))]
unsafe impl Send for VulkanSingleCbPool {}
#[cfg(any(unix, windows))]
unsafe impl Sync for VulkanSingleCbPool {}

#[cfg(any(unix, windows))]
impl Drop for VulkanSingleCbPool {
    fn drop(&mut self) {
        unsafe {
            (self.destroy_desc_pool)(self.device, self.pool, std::ptr::null());
        }
    }
}

impl VulkanSingleCbPool {
    /// Allocate and update one persistent 4-SSBO descriptor set binding `(b0, b1, b2, b3)`.
    ///
    /// # Safety
    ///
    /// Each of `(b0, b1, b2, b3)` must be a valid, live `VkBuffer` handle allocated from the
    /// same `VkDevice` that created this [`VulkanSingleCbPool`], and must remain live across
    /// every command-buffer submission referencing the returned `VkDescriptorSet`.
    #[cfg(any(unix, windows))]
    pub unsafe fn bake_desc_set(&mut self, b0: u64, b1: u64, b2: u64, b3: u64) -> Result<u64> {
        use std::ptr;
        use vk_ffi::*;
        ensure!(
            self.next_free < self.sets.len(),
            "VulkanSingleCbPool exhausted ({} sets)",
            self.sets.len()
        );
        let ds = self.sets[self.next_free];
        self.next_free += 1;
        let infos = [b0, b1, b2, b3].map(|buffer| VkDescriptorBufferInfo {
            buffer,
            offset: 0,
            range: VK_WHOLE_SIZE,
        });
        let writes: [VkWriteDescriptorSet; 4] = core::array::from_fn(|i| VkWriteDescriptorSet {
            sType: VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
            pNext: ptr::null(),
            dstSet: ds,
            dstBinding: i as u32,
            dstArrayElement: 0,
            descriptorCount: 1,
            descriptorType: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
            pImageInfo: ptr::null(),
            pBufferInfo: &infos[i],
            pTexelBufferView: ptr::null(),
        });
        unsafe {
            (self.update_desc_sets)(self.device, 4, writes.as_ptr(), 0, ptr::null());
        }
        Ok(ds)
    }

    /// Stub on unsupported targets.
    ///
    /// # Safety
    ///
    /// Same contract as the `unix`/`windows` implementation: `(b0, b1, b2, b3)` must be
    /// live `VkBuffer` handles belonging to this pool's `VkDevice`.
    #[cfg(not(any(unix, windows)))]
    pub unsafe fn bake_desc_set(&mut self, _b0: u64, _b1: u64, _b2: u64, _b3: u64) -> Result<u64> {
        bail!("Vulkan compute backend is not enabled on this target")
    }
}

/// Descriptor for one single-token quantized matvec inside [`VulkanComputeBackend::matvec_quant_batch`].
pub struct VulkanMatvecJob<'a> {
    /// GGML weight quantization format.
    pub qtype: GgmlType,
    /// Byte offset of row 0 in the persistent [`VulkanWeightRegion`].
    pub byte_offset: usize,
    /// Number of output rows (`out.len()`).
    pub out_rows: usize,
    /// Number of input columns (`x.len()`).
    pub in_cols: usize,
    /// Input activation vector.
    pub x: &'a [f32],
    /// Output destination slice.
    pub out: &'a mut [f32],
}

/// Descriptor for one multi-token projection inside [`VulkanComputeBackend::matvec_quant_multi_token_batch`].
pub struct VulkanMultiTokenJob<'a> {
    /// GGML weight quantization format.
    pub qtype: GgmlType,
    /// Byte offset of row 0 in the persistent [`VulkanWeightRegion`].
    pub byte_offset: usize,
    /// Number of output rows per token (`out_batch.len() == batch_size * out_rows`).
    pub out_rows: usize,
    /// Number of input columns per token.
    pub in_cols: usize,
    /// Contiguous `[batch_size, out_rows]` output buffer.
    pub out_batch: &'a mut [f32],
}

/// Maximum descriptor sets recorded in a single batched Vulkan command buffer.
#[cfg(any(unix, windows))]
const VULKAN_MAX_BATCH_SETS: usize = 16;

/// Mutable per-dispatch Vulkan execution state protected by [`std::sync::Mutex`].
#[cfg(any(unix, windows))]
struct VulkanDispatchState {
    queue: vk_ffi::VkQueue,
    desc_pool: vk_ffi::VkDescriptorPool,
    desc_sets: Vec<vk_ffi::VkDescriptorSet>,
    /// Cached `((b0, gen0), (b1, gen1), (b2, gen2))` buffer identities per descriptor set slot
    /// so steady-state inference skips redundant `vkUpdateDescriptorSets` driver calls while
    /// preventing ABA false hits when destroyed `VkBuffer` handles are recycled by the driver.
    desc_cache:
        [Option<(VulkanDescBufKey, VulkanDescBufKey, VulkanDescBufKey)>; VULKAN_MAX_BATCH_SETS],
    cmd_pool: vk_ffi::VkCommandPool,
    cmd_buf: vk_ffi::VkCommandBuffer,
    fence: vk_ffi::VkFence,
    faulted: bool,
    x_buf: Option<VulkanStorageBuffer>,
    out_buf: Option<VulkanStorageBuffer>,
    gate_buf: Option<VulkanStorageBuffer>,
    up_buf: Option<VulkanStorageBuffer>,
    act_buf: Option<VulkanStorageBuffer>,
}

/// Staged RAII guard that destroys partially initialized Vulkan handles in exact
/// reverse Vulkan dependency order if initialization fails or unwinds mid-way.
#[cfg(any(unix, windows))]
struct VulkanInitGuard {
    lib_handle: Option<vk_ffi::VulkanLibHandle>,
    instance: vk_ffi::VkInstance,
    destroy_instance: Option<vk_ffi::PfnDestroyInstance>,
    device: vk_ffi::VkDevice,
    destroy_device: Option<vk_ffi::PfnDestroyDevice>,
    device_wait_idle: Option<vk_ffi::PfnDeviceWaitIdle>,
    desc_set_layout: vk_ffi::VkDescriptorSetLayout,
    destroy_desc_set_layout: Option<vk_ffi::PfnDestroyDescriptorSetLayout>,
    pipeline_layout: vk_ffi::VkPipelineLayout,
    destroy_pipeline_layout: Option<vk_ffi::PfnDestroyPipelineLayout>,
    desc_pool: vk_ffi::VkDescriptorPool,
    destroy_desc_pool: Option<vk_ffi::PfnDestroyDescriptorPool>,
    cmd_pool: vk_ffi::VkCommandPool,
    destroy_cmd_pool: Option<vk_ffi::PfnDestroyCommandPool>,
    fence: vk_ffi::VkFence,
    destroy_fence: Option<vk_ffi::PfnDestroyFence>,
    active_shader_module: vk_ffi::VkShaderModule,
    destroy_shader_module: Option<vk_ffi::PfnDestroyShaderModule>,
    pipelines: Vec<(VulkanKernelKind, vk_ffi::VkPipeline)>,
    destroy_pipeline: Option<vk_ffi::PfnDestroyPipeline>,
    iq3s_grid_buf: Option<VulkanStorageBuffer>,
    unmap_memory: Option<vk_ffi::PfnUnmapMemory>,
    destroy_buffer: Option<vk_ffi::PfnDestroyBuffer>,
    free_memory: Option<vk_ffi::PfnFreeMemory>,
    disarmed: bool,
}

#[cfg(any(unix, windows))]
impl VulkanInitGuard {
    fn new(lib_handle: vk_ffi::VulkanLibHandle) -> Self {
        Self {
            lib_handle: Some(lib_handle),
            instance: std::ptr::null_mut(),
            destroy_instance: None,
            device: std::ptr::null_mut(),
            destroy_device: None,
            device_wait_idle: None,
            desc_set_layout: 0,
            destroy_desc_set_layout: None,
            pipeline_layout: 0,
            destroy_pipeline_layout: None,
            desc_pool: 0,
            destroy_desc_pool: None,
            cmd_pool: 0,
            destroy_cmd_pool: None,
            fence: 0,
            destroy_fence: None,
            active_shader_module: 0,
            destroy_shader_module: None,
            pipelines: Vec::with_capacity(7),
            destroy_pipeline: None,
            iq3s_grid_buf: None,
            unmap_memory: None,
            destroy_buffer: None,
            free_memory: None,
            disarmed: false,
        }
    }

    /// Disarm the cleanup guard once full initialization succeeds, transferring
    /// handle ownership into [`VulkanRuntimeInner`].
    fn disarm(
        &mut self,
    ) -> Result<(
        vk_ffi::VulkanLibHandle,
        std::collections::HashMap<VulkanKernelKind, vk_ffi::VkPipeline>,
        Option<VulkanStorageBuffer>,
    )> {
        let lib_handle = self
            .lib_handle
            .take()
            .ok_or_else(|| anyhow::anyhow!("VulkanInitGuard already disarmed"))?;
        self.disarmed = true;
        let pipelines = self.pipelines.drain(..).collect();
        let grid_buf = self.iq3s_grid_buf.take();
        Ok((lib_handle, pipelines, grid_buf))
    }
}

#[cfg(any(unix, windows))]
impl Drop for VulkanInitGuard {
    fn drop(&mut self) {
        if self.disarmed {
            return;
        }
        unsafe {
            if !self.device.is_null() {
                if let Some(wait_idle) = self.device_wait_idle {
                    let _ = wait_idle(self.device);
                }
                if let Some(grid_buf) = self.iq3s_grid_buf.take() {
                    if let Some(unmap) = self.unmap_memory {
                        unmap(self.device, grid_buf.memory);
                    }
                    if let Some(destroy_buf) = self.destroy_buffer {
                        destroy_buf(self.device, grid_buf.buffer, std::ptr::null());
                    }
                    if let Some(free_mem) = self.free_memory {
                        free_mem(self.device, grid_buf.memory, std::ptr::null());
                    }
                }
                if self.active_shader_module != 0 {
                    if let Some(destroy_sm) = self.destroy_shader_module {
                        destroy_sm(self.device, self.active_shader_module, std::ptr::null());
                    }
                    self.active_shader_module = 0;
                }
                if let Some(destroy_pipe) = self.destroy_pipeline {
                    for (_, pipe) in self.pipelines.drain(..).rev() {
                        if pipe != 0 {
                            destroy_pipe(self.device, pipe, std::ptr::null());
                        }
                    }
                }
                if self.fence != 0 {
                    if let Some(destroy_f) = self.destroy_fence {
                        destroy_f(self.device, self.fence, std::ptr::null());
                    }
                    self.fence = 0;
                }
                if self.cmd_pool != 0 {
                    if let Some(destroy_cp) = self.destroy_cmd_pool {
                        destroy_cp(self.device, self.cmd_pool, std::ptr::null());
                    }
                    self.cmd_pool = 0;
                }
                if self.desc_pool != 0 {
                    if let Some(destroy_dp) = self.destroy_desc_pool {
                        destroy_dp(self.device, self.desc_pool, std::ptr::null());
                    }
                    self.desc_pool = 0;
                }
                if self.pipeline_layout != 0 {
                    if let Some(destroy_pl) = self.destroy_pipeline_layout {
                        destroy_pl(self.device, self.pipeline_layout, std::ptr::null());
                    }
                    self.pipeline_layout = 0;
                }
                if self.desc_set_layout != 0 {
                    if let Some(destroy_dsl) = self.destroy_desc_set_layout {
                        destroy_dsl(self.device, self.desc_set_layout, std::ptr::null());
                    }
                    self.desc_set_layout = 0;
                }
                if let Some(destroy_dev) = self.destroy_device {
                    destroy_dev(self.device, std::ptr::null());
                }
                self.device = std::ptr::null_mut();
            }
            if !self.instance.is_null() {
                if let Some(destroy_inst) = self.destroy_instance {
                    destroy_inst(self.instance, std::ptr::null());
                }
                self.instance = std::ptr::null_mut();
            }
        }
        // Drop the shared library handle strictly last so all Vulkan destruction
        // entry points execute while the dynamic library remains mapped.
        let _ = self.lib_handle.take();
    }
}

/// Pure-Rust Vulkan 1.1+ GPU compute backend.
pub struct VulkanComputeBackend {
    info: VulkanDeviceInfo,
    #[cfg(any(unix, windows))]
    rt: VulkanRuntimeInner,
}

#[cfg(any(unix, windows))]
struct VulkanRuntimeInner {
    lib_handle: vk_ffi::VulkanLibHandle,
    instance: vk_ffi::VkInstance,
    device: vk_ffi::VkDevice,
    mem_props: vk_ffi::VkPhysicalDeviceMemoryProperties,
    non_coherent_atom: u64,
    desc_set_layout: vk_ffi::VkDescriptorSetLayout,
    pipeline_layout: vk_ffi::VkPipelineLayout,
    iq3s_grid_buf: Option<VulkanStorageBuffer>,
    pipelines: std::collections::HashMap<VulkanKernelKind, vk_ffi::VkPipeline>,
    dispatch: std::sync::Mutex<VulkanDispatchState>,
    // Function pointers
    destroy_instance: vk_ffi::PfnDestroyInstance,
    destroy_device: vk_ffi::PfnDestroyDevice,
    destroy_desc_set_layout: vk_ffi::PfnDestroyDescriptorSetLayout,
    destroy_pipeline_layout: vk_ffi::PfnDestroyPipelineLayout,
    destroy_pipeline: vk_ffi::PfnDestroyPipeline,
    create_buffer: vk_ffi::PfnCreateBuffer,
    destroy_buffer: vk_ffi::PfnDestroyBuffer,
    get_buf_mem_reqs: vk_ffi::PfnGetBufferMemoryRequirements,
    allocate_memory: vk_ffi::PfnAllocateMemory,
    free_memory: vk_ffi::PfnFreeMemory,
    bind_buffer_memory: vk_ffi::PfnBindBufferMemory,
    map_memory: vk_ffi::PfnMapMemory,
    unmap_memory: vk_ffi::PfnUnmapMemory,
    flush_mem: vk_ffi::PfnFlushOrInvalidateMappedMemoryRanges,
    invalidate_mem: vk_ffi::PfnFlushOrInvalidateMappedMemoryRanges,
    destroy_cmd_pool: vk_ffi::PfnDestroyCommandPool,
    begin_cmd: vk_ffi::PfnBeginCommandBuffer,
    end_cmd: vk_ffi::PfnEndCommandBuffer,
    reset_cmd: vk_ffi::PfnResetCommandBuffer,
    cmd_bind_pipeline: vk_ffi::PfnCmdBindPipeline,
    cmd_bind_desc_sets: vk_ffi::PfnCmdBindDescriptorSets,
    cmd_push_constants: vk_ffi::PfnCmdPushConstants,
    cmd_dispatch: vk_ffi::PfnCmdDispatch,
    cmd_pipeline_barrier: vk_ffi::PfnCmdPipelineBarrier,
    cmd_copy_buffer: vk_ffi::PfnCmdCopyBuffer,
    create_desc_pool: vk_ffi::PfnCreateDescriptorPool,
    destroy_desc_pool: vk_ffi::PfnDestroyDescriptorPool,
    alloc_desc_sets: vk_ffi::PfnAllocateDescriptorSets,
    update_desc_sets: vk_ffi::PfnUpdateDescriptorSets,
    destroy_fence: vk_ffi::PfnDestroyFence,
    wait_fences: vk_ffi::PfnWaitForFences,
    reset_fences: vk_ffi::PfnResetFences,
    queue_submit: vk_ffi::PfnQueueSubmit,
    device_wait_idle: vk_ffi::PfnDeviceWaitIdle,
}

#[cfg(any(unix, windows))]
unsafe impl Send for VulkanComputeBackend {}
#[cfg(any(unix, windows))]
unsafe impl Sync for VulkanComputeBackend {}

#[cfg(any(unix, windows))]
impl Drop for VulkanRuntimeInner {
    fn drop(&mut self) {
        // Acquire and drain the per-dispatch execution mutex BEFORE waiting on
        // the device and destroying handles (recovering cleanly if poisoned).
        let mut dispatch_guard = match self.dispatch.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        unsafe {
            if !self.device.is_null() {
                let _ = (self.device_wait_idle)(self.device);
                let free_buf = |buf: VulkanStorageBuffer| {
                    (self.unmap_memory)(self.device, buf.memory);
                    (self.destroy_buffer)(self.device, buf.buffer, std::ptr::null());
                    (self.free_memory)(self.device, buf.memory, std::ptr::null());
                };
                if let Some(b) = dispatch_guard.x_buf.take() {
                    free_buf(b);
                }
                if let Some(b) = dispatch_guard.out_buf.take() {
                    free_buf(b);
                }
                if let Some(b) = dispatch_guard.gate_buf.take() {
                    free_buf(b);
                }
                if let Some(b) = dispatch_guard.up_buf.take() {
                    free_buf(b);
                }
                if let Some(b) = dispatch_guard.act_buf.take() {
                    free_buf(b);
                }
                if let Some(grid_buf) = self.iq3s_grid_buf.take() {
                    free_buf(grid_buf);
                }
                for (_, pipe) in self.pipelines.drain() {
                    if pipe != 0 {
                        (self.destroy_pipeline)(self.device, pipe, std::ptr::null());
                    }
                }
                if dispatch_guard.fence != 0 {
                    (self.destroy_fence)(self.device, dispatch_guard.fence, std::ptr::null());
                    dispatch_guard.fence = 0;
                }
                if dispatch_guard.cmd_pool != 0 {
                    (self.destroy_cmd_pool)(self.device, dispatch_guard.cmd_pool, std::ptr::null());
                    dispatch_guard.cmd_pool = 0;
                }
                if dispatch_guard.desc_pool != 0 {
                    (self.destroy_desc_pool)(
                        self.device,
                        dispatch_guard.desc_pool,
                        std::ptr::null(),
                    );
                    dispatch_guard.desc_pool = 0;
                }
                drop(dispatch_guard);

                if self.pipeline_layout != 0 {
                    (self.destroy_pipeline_layout)(
                        self.device,
                        self.pipeline_layout,
                        std::ptr::null(),
                    );
                }
                if self.desc_set_layout != 0 {
                    (self.destroy_desc_set_layout)(
                        self.device,
                        self.desc_set_layout,
                        std::ptr::null(),
                    );
                }
                (self.destroy_device)(self.device, std::ptr::null());
            } else {
                drop(dispatch_guard);
            }
            if !self.instance.is_null() {
                (self.destroy_instance)(self.instance, std::ptr::null());
            }
        }
        // `self.lib_handle` drops after `Drop::drop` finishes, unloading the shared library.
        let _ = &self.lib_handle;
    }
}

impl VulkanComputeBackend {
    /// Probe the host for usable Vulkan 1.1+ hardware compute GPUs without side effects.
    pub fn probe() -> VulkanProbeStatus {
        #[cfg(not(any(unix, windows)))]
        {
            VulkanProbeStatus::Unavailable(
                "Vulkan dynamic loader is currently enabled on Unix/Android/Windows targets".into(),
            )
        }
        #[cfg(any(unix, windows))]
        {
            Self::probe_native()
        }
    }

    /// Initialize the default (best-ranked) hardware Vulkan 1.1+ compute GPU on this host.
    pub fn try_new() -> Result<Self> {
        #[cfg(not(any(unix, windows)))]
        {
            bail!("Vulkan compute backend is not enabled on this target")
        }
        #[cfg(any(unix, windows))]
        {
            let allow_cpu = std::env::var("SELFWARE_VULKAN_ALLOW_CPU")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            let devs = match Self::probe_native() {
                VulkanProbeStatus::Available(d) => d,
                VulkanProbeStatus::Unavailable(msg) => bail!("{msg}"),
            };
            let chosen = devs
                .iter()
                .find(|d| d.supports_selfware_compute(allow_cpu))
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "Vulkan driver present but no hardware Vulkan 1.1+ compute GPU available"
                    )
                })?;
            Self::new_on_device(chosen.ordinal)
        }
    }

    /// Initialize a specific Vulkan physical device ordinal and pre-compile all SPIR-V compute pipelines.
    #[cfg(not(any(unix, windows)))]
    pub fn new_on_device(_ordinal: usize) -> Result<Self> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Initialize a specific Vulkan physical device ordinal with explicit subgroup control.
    #[cfg(not(any(unix, windows)))]
    pub fn new_on_device_with_subgroups(_ordinal: usize, _allow_subgroups: bool) -> Result<Self> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Initialize a specific Vulkan physical device ordinal and pre-compile all SPIR-V compute pipelines.
    #[cfg(any(unix, windows))]
    pub fn new_on_device(ordinal: usize) -> Result<Self> {
        Self::new_on_device_with_subgroups(ordinal, true)
    }

    /// Initialize a specific Vulkan physical device ordinal with explicit subgroup control.
    #[cfg(any(unix, windows))]
    pub fn new_on_device_with_subgroups(ordinal: usize, allow_subgroups: bool) -> Result<Self> {
        unsafe {
            let (lib_handle, get_inst_proc) = vk_ffi::open_vulkan_library()
                .ok_or_else(|| anyhow::anyhow!("Vulkan loader library not found"))?;
            Self::new_on_device_with_loader(ordinal, allow_subgroups, lib_handle, get_inst_proc)
        }
    }

    #[cfg(any(unix, windows))]
    unsafe fn new_on_device_with_loader(
        ordinal: usize,
        allow_subgroups: bool,
        lib_handle: vk_ffi::VulkanLibHandle,
        get_inst_proc: vk_ffi::PfnGetInstanceProcAddr,
    ) -> Result<Self> {
        use std::ffi::{c_void, CStr};
        use std::ptr;
        use vk_ffi::*;

        {
            let mut guard = VulkanInitGuard::new(lib_handle);

            let resolve_pre_instance_sym =
                |guard: &VulkanInitGuard, name: &CStr| -> *const c_void {
                    let p = get_inst_proc(ptr::null_mut(), name.as_ptr());
                    if !p.is_null() {
                        return p;
                    }
                    guard
                        .lib_handle
                        .as_ref()
                        .map_or(ptr::null(), |h| h.lookup_raw_symbol(name))
                };

            macro_rules! load_inst {
                ($inst:expr, $name:literal, $ty:ty) => {{
                    let p = get_inst_proc($inst, $name.as_ptr());
                    if p.is_null() {
                        bail!("missing Vulkan symbol {:?}", $name);
                    }
                    std::mem::transmute::<*const c_void, $ty>(p)
                }};
            }

            // Prove `vkGetInstanceProcAddr` and `vkDestroyInstance` resolve BEFORE calling
            // `vkCreateInstance` so a partial/broken loader can never leak a created `VkInstance`.
            // Per Vulkan spec `VUID-vkGetInstanceProcAddr-instance-00677`, `vkDestroyInstance` is
            // an instance-level command (not a global `VK_NULL_HANDLE` command); query it via
            // raw loader symbol lookup (`dlsym`/`GetProcAddress`) first so Android's `libvulkan.so`
            // never logs `invalid vkGetInstanceProcAddr(VK_NULL_HANDLE, "vkDestroyInstance")`,
            // falling back to `get_inst_proc(VK_NULL_HANDLE, ...)` only for mock loaders without a
            // real dynamic library handle.
            if resolve_pre_instance_sym(&guard, c"vkGetInstanceProcAddr").is_null() {
                bail!("missing Vulkan symbol \"vkGetInstanceProcAddr\" before vkCreateInstance");
            }
            let pre_destroy_inst_raw = {
                let raw = guard
                    .lib_handle
                    .as_ref()
                    .map_or(ptr::null(), |h| h.lookup_raw_symbol(c"vkDestroyInstance"));
                if !raw.is_null() {
                    raw
                } else {
                    get_inst_proc(ptr::null_mut(), c"vkDestroyInstance".as_ptr())
                }
            };
            if pre_destroy_inst_raw.is_null() {
                bail!("missing Vulkan destructor symbol \"vkDestroyInstance\" before vkCreateInstance");
            }
            guard.destroy_instance = Some(
                std::mem::transmute::<*const c_void, PfnDestroyInstance>(pre_destroy_inst_raw),
            );

            let create_inst_raw = resolve_pre_instance_sym(&guard, c"vkCreateInstance");
            if create_inst_raw.is_null() {
                bail!("missing Vulkan symbol \"vkCreateInstance\"");
            }
            let create_inst: PfnCreateInstance =
                std::mem::transmute::<*const c_void, PfnCreateInstance>(create_inst_raw);
            let app_info = VkApplicationInfo {
                sType: VK_STRUCTURE_TYPE_APPLICATION_INFO,
                pNext: ptr::null(),
                pApplicationName: c"selfware".as_ptr(),
                applicationVersion: 1,
                pEngineName: c"selfware-vulkan".as_ptr(),
                engineVersion: 1,
                apiVersion: VK_API_VERSION_1_1,
            };
            let inst_ci = VkInstanceCreateInfo {
                sType: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
                pNext: ptr::null(),
                flags: 0,
                pApplicationInfo: &app_info,
                enabledLayerCount: 0,
                ppEnabledLayerNames: ptr::null(),
                enabledExtensionCount: 0,
                ppEnabledExtensionNames: ptr::null(),
            };
            let mut instance: VkInstance = ptr::null_mut();
            let res = create_inst(&inst_ci, ptr::null(), &mut instance);
            if res != VK_SUCCESS || instance.is_null() {
                bail!("vkCreateInstance failed with VkResult={res}");
            }
            guard.instance = instance;

            let destroy_instance: PfnDestroyInstance =
                load_inst!(instance, c"vkDestroyInstance", PfnDestroyInstance);
            guard.destroy_instance = Some(destroy_instance);
            let enum_phys: PfnEnumeratePhysicalDevices = load_inst!(
                instance,
                c"vkEnumeratePhysicalDevices",
                PfnEnumeratePhysicalDevices
            );
            let get_props: PfnGetPhysicalDeviceProperties = load_inst!(
                instance,
                c"vkGetPhysicalDeviceProperties",
                PfnGetPhysicalDeviceProperties
            );
            let get_mem_props: PfnGetPhysicalDeviceMemoryProperties = load_inst!(
                instance,
                c"vkGetPhysicalDeviceMemoryProperties",
                PfnGetPhysicalDeviceMemoryProperties
            );
            let get_qf_props: PfnGetPhysicalDeviceQueueFamilyProperties = load_inst!(
                instance,
                c"vkGetPhysicalDeviceQueueFamilyProperties",
                PfnGetPhysicalDeviceQueueFamilyProperties
            );
            let create_device: PfnCreateDevice =
                load_inst!(instance, c"vkCreateDevice", PfnCreateDevice);
            let get_dev_proc: PfnGetDeviceProcAddr =
                load_inst!(instance, c"vkGetDeviceProcAddr", PfnGetDeviceProcAddr);

            // Prove `vkDestroyDevice` and every mandatory device resource destructor exist via
            // `vkGetInstanceProcAddr(instance, ...)` BEFORE calling `vkCreateDevice` so an
            // incomplete ICD/loader fails closed with zero leaked `VkDevice` handles.
            guard.destroy_device = Some(load_inst!(instance, c"vkDestroyDevice", PfnDestroyDevice));
            guard.device_wait_idle =
                Some(load_inst!(instance, c"vkDeviceWaitIdle", PfnDeviceWaitIdle));
            guard.destroy_shader_module = Some(load_inst!(
                instance,
                c"vkDestroyShaderModule",
                PfnDestroyShaderModule
            ));
            guard.destroy_desc_set_layout = Some(load_inst!(
                instance,
                c"vkDestroyDescriptorSetLayout",
                PfnDestroyDescriptorSetLayout
            ));
            guard.destroy_pipeline_layout = Some(load_inst!(
                instance,
                c"vkDestroyPipelineLayout",
                PfnDestroyPipelineLayout
            ));
            guard.destroy_pipeline = Some(load_inst!(
                instance,
                c"vkDestroyPipeline",
                PfnDestroyPipeline
            ));
            guard.destroy_buffer = Some(load_inst!(instance, c"vkDestroyBuffer", PfnDestroyBuffer));
            guard.free_memory = Some(load_inst!(instance, c"vkFreeMemory", PfnFreeMemory));
            guard.unmap_memory = Some(load_inst!(instance, c"vkUnmapMemory", PfnUnmapMemory));
            guard.destroy_cmd_pool = Some(load_inst!(
                instance,
                c"vkDestroyCommandPool",
                PfnDestroyCommandPool
            ));
            guard.destroy_desc_pool = Some(load_inst!(
                instance,
                c"vkDestroyDescriptorPool",
                PfnDestroyDescriptorPool
            ));
            guard.destroy_fence = Some(load_inst!(instance, c"vkDestroyFence", PfnDestroyFence));

            let get_props2_raw =
                get_inst_proc(instance, c"vkGetPhysicalDeviceProperties2".as_ptr());
            let enum_dev_exts_raw =
                get_inst_proc(instance, c"vkEnumerateDeviceExtensionProperties".as_ptr());

            let mut dev_count = 0u32;
            let _ = enum_phys(instance, &mut dev_count, ptr::null_mut());
            if dev_count == 0 || ordinal >= dev_count as usize {
                bail!("Vulkan device ordinal {ordinal} out of range (found {dev_count})");
            }
            let mut phys_devs = vec![ptr::null_mut(); dev_count as usize];
            let res = enum_phys(instance, &mut dev_count, phys_devs.as_mut_ptr());
            if res != VK_SUCCESS {
                bail!("vkEnumeratePhysicalDevices failed ({res})");
            }
            let phys = phys_devs[ordinal];

            let (info, mem_props, non_coherent_atom) = inspect_physical_device(
                ordinal,
                phys,
                get_props,
                get_props2_raw,
                enum_dev_exts_raw,
                get_mem_props,
                get_qf_props,
            )
            .ok_or_else(|| {
                anyhow::anyhow!("Vulkan physical device {ordinal} has no compute queue")
            })?;

            let priority = 1.0f32;
            let qci = VkDeviceQueueCreateInfo {
                sType: VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
                pNext: ptr::null(),
                flags: 0,
                queueFamilyIndex: info.compute_queue_family,
                queueCount: 1,
                pQueuePriorities: &priority,
            };
            let dci = VkDeviceCreateInfo {
                sType: VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
                pNext: ptr::null(),
                flags: 0,
                queueCreateInfoCount: 1,
                pQueueCreateInfos: &qci,
                enabledLayerCount: 0,
                ppEnabledLayerNames: ptr::null(),
                enabledExtensionCount: 0,
                ppEnabledExtensionNames: ptr::null(),
                pEnabledFeatures: ptr::null(),
            };
            let mut device: VkDevice = ptr::null_mut();
            let res = create_device(phys, &dci, ptr::null(), &mut device);
            if res != VK_SUCCESS || device.is_null() {
                bail!("vkCreateDevice failed ({res})");
            }
            guard.device = device;

            macro_rules! load_dev {
                ($name:literal, $ty:ty) => {{
                    let p = get_dev_proc(device, $name.as_ptr());
                    if p.is_null() {
                        bail!("missing Vulkan device symbol {:?}", $name);
                    }
                    std::mem::transmute::<*const c_void, $ty>(p)
                }};
            }

            let destroy_device: PfnDestroyDevice = load_dev!(c"vkDestroyDevice", PfnDestroyDevice);
            guard.destroy_device = Some(destroy_device);
            let device_wait_idle: PfnDeviceWaitIdle =
                load_dev!(c"vkDeviceWaitIdle", PfnDeviceWaitIdle);
            guard.device_wait_idle = Some(device_wait_idle);

            let get_queue: PfnGetDeviceQueue = load_dev!(c"vkGetDeviceQueue", PfnGetDeviceQueue);
            let create_shader: PfnCreateShaderModule =
                load_dev!(c"vkCreateShaderModule", PfnCreateShaderModule);
            let destroy_shader_module: PfnDestroyShaderModule =
                load_dev!(c"vkDestroyShaderModule", PfnDestroyShaderModule);
            guard.destroy_shader_module = Some(destroy_shader_module);

            let create_dsl: PfnCreateDescriptorSetLayout =
                load_dev!(c"vkCreateDescriptorSetLayout", PfnCreateDescriptorSetLayout);
            let destroy_desc_set_layout: PfnDestroyDescriptorSetLayout = load_dev!(
                c"vkDestroyDescriptorSetLayout",
                PfnDestroyDescriptorSetLayout
            );
            guard.destroy_desc_set_layout = Some(destroy_desc_set_layout);

            let create_pl: PfnCreatePipelineLayout =
                load_dev!(c"vkCreatePipelineLayout", PfnCreatePipelineLayout);
            let destroy_pipeline_layout: PfnDestroyPipelineLayout =
                load_dev!(c"vkDestroyPipelineLayout", PfnDestroyPipelineLayout);
            guard.destroy_pipeline_layout = Some(destroy_pipeline_layout);

            let create_cp: PfnCreateComputePipelines =
                load_dev!(c"vkCreateComputePipelines", PfnCreateComputePipelines);
            let destroy_pipeline: PfnDestroyPipeline =
                load_dev!(c"vkDestroyPipeline", PfnDestroyPipeline);
            guard.destroy_pipeline = Some(destroy_pipeline);

            let create_buffer: PfnCreateBuffer = load_dev!(c"vkCreateBuffer", PfnCreateBuffer);
            let destroy_buffer: PfnDestroyBuffer = load_dev!(c"vkDestroyBuffer", PfnDestroyBuffer);
            guard.destroy_buffer = Some(destroy_buffer);
            let get_buf_mem_reqs: PfnGetBufferMemoryRequirements = load_dev!(
                c"vkGetBufferMemoryRequirements",
                PfnGetBufferMemoryRequirements
            );
            let allocate_memory: PfnAllocateMemory =
                load_dev!(c"vkAllocateMemory", PfnAllocateMemory);
            let free_memory: PfnFreeMemory = load_dev!(c"vkFreeMemory", PfnFreeMemory);
            guard.free_memory = Some(free_memory);
            let bind_buffer_memory: PfnBindBufferMemory =
                load_dev!(c"vkBindBufferMemory", PfnBindBufferMemory);
            let map_memory: PfnMapMemory = load_dev!(c"vkMapMemory", PfnMapMemory);
            let unmap_memory: PfnUnmapMemory = load_dev!(c"vkUnmapMemory", PfnUnmapMemory);
            guard.unmap_memory = Some(unmap_memory);
            let flush_mem: PfnFlushOrInvalidateMappedMemoryRanges = load_dev!(
                c"vkFlushMappedMemoryRanges",
                PfnFlushOrInvalidateMappedMemoryRanges
            );
            let invalidate_mem: PfnFlushOrInvalidateMappedMemoryRanges = load_dev!(
                c"vkInvalidateMappedMemoryRanges",
                PfnFlushOrInvalidateMappedMemoryRanges
            );
            let create_cpool: PfnCreateCommandPool =
                load_dev!(c"vkCreateCommandPool", PfnCreateCommandPool);
            let destroy_cmd_pool: PfnDestroyCommandPool =
                load_dev!(c"vkDestroyCommandPool", PfnDestroyCommandPool);
            guard.destroy_cmd_pool = Some(destroy_cmd_pool);

            let alloc_cb: PfnAllocateCommandBuffers =
                load_dev!(c"vkAllocateCommandBuffers", PfnAllocateCommandBuffers);
            let begin_cmd: PfnBeginCommandBuffer =
                load_dev!(c"vkBeginCommandBuffer", PfnBeginCommandBuffer);
            let end_cmd: PfnEndCommandBuffer =
                load_dev!(c"vkEndCommandBuffer", PfnEndCommandBuffer);
            let reset_cmd: PfnResetCommandBuffer =
                load_dev!(c"vkResetCommandBuffer", PfnResetCommandBuffer);
            let cmd_bind_pipeline: PfnCmdBindPipeline =
                load_dev!(c"vkCmdBindPipeline", PfnCmdBindPipeline);
            let cmd_bind_desc_sets: PfnCmdBindDescriptorSets =
                load_dev!(c"vkCmdBindDescriptorSets", PfnCmdBindDescriptorSets);
            let cmd_push_constants: PfnCmdPushConstants =
                load_dev!(c"vkCmdPushConstants", PfnCmdPushConstants);
            let cmd_dispatch: PfnCmdDispatch = load_dev!(c"vkCmdDispatch", PfnCmdDispatch);
            let cmd_pipeline_barrier: PfnCmdPipelineBarrier =
                load_dev!(c"vkCmdPipelineBarrier", PfnCmdPipelineBarrier);
            let cmd_copy_buffer: PfnCmdCopyBuffer = load_dev!(c"vkCmdCopyBuffer", PfnCmdCopyBuffer);
            let create_dp: PfnCreateDescriptorPool =
                load_dev!(c"vkCreateDescriptorPool", PfnCreateDescriptorPool);
            let destroy_desc_pool: PfnDestroyDescriptorPool =
                load_dev!(c"vkDestroyDescriptorPool", PfnDestroyDescriptorPool);
            guard.destroy_desc_pool = Some(destroy_desc_pool);

            let alloc_ds: PfnAllocateDescriptorSets =
                load_dev!(c"vkAllocateDescriptorSets", PfnAllocateDescriptorSets);
            let update_desc_sets: PfnUpdateDescriptorSets =
                load_dev!(c"vkUpdateDescriptorSets", PfnUpdateDescriptorSets);
            let create_fence: PfnCreateFence = load_dev!(c"vkCreateFence", PfnCreateFence);
            let destroy_fence: PfnDestroyFence = load_dev!(c"vkDestroyFence", PfnDestroyFence);
            guard.destroy_fence = Some(destroy_fence);

            let wait_fences: PfnWaitForFences = load_dev!(c"vkWaitForFences", PfnWaitForFences);
            let reset_fences: PfnResetFences = load_dev!(c"vkResetFences", PfnResetFences);
            let queue_submit: PfnQueueSubmit = load_dev!(c"vkQueueSubmit", PfnQueueSubmit);

            let mut queue: VkQueue = ptr::null_mut();
            get_queue(device, info.compute_queue_family, 0, &mut queue);
            ensure!(!queue.is_null(), "vkGetDeviceQueue returned null VkQueue");

            // Common 4-SSBO descriptor set layout (bindings 0, 1, 2, 3) + 24-byte push constants.
            // Binding 3 hosts the persistent 2 KiB IQ3S_GRID codebook (ignored by non-IQ3_S shaders).
            let bindings = [0u32, 1, 2, 3].map(|b| VkDescriptorSetLayoutBinding {
                binding: b,
                descriptorType: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
                descriptorCount: 1,
                stageFlags: VK_SHADER_STAGE_COMPUTE_BIT,
                pImmutableSamplers: ptr::null(),
            });
            let dsl_ci = VkDescriptorSetLayoutCreateInfo {
                sType: VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
                pNext: ptr::null(),
                flags: 0,
                bindingCount: 4,
                pBindings: bindings.as_ptr(),
            };
            let mut desc_set_layout: VkDescriptorSetLayout = 0;
            ensure!(
                create_dsl(device, &dsl_ci, ptr::null(), &mut desc_set_layout) == VK_SUCCESS
                    && desc_set_layout != 0,
                "vkCreateDescriptorSetLayout failed"
            );
            guard.desc_set_layout = desc_set_layout;

            let pc_range = VkPushConstantRange {
                stageFlags: VK_SHADER_STAGE_COMPUTE_BIT,
                offset: 0,
                size: 24,
            };
            let pl_ci = VkPipelineLayoutCreateInfo {
                sType: VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
                pNext: ptr::null(),
                flags: 0,
                setLayoutCount: 1,
                pSetLayouts: &desc_set_layout,
                pushConstantRangeCount: 1,
                pPushConstantRanges: &pc_range,
            };
            let mut pipeline_layout: VkPipelineLayout = 0;
            ensure!(
                create_pl(device, &pl_ci, ptr::null(), &mut pipeline_layout) == VK_SUCCESS
                    && pipeline_layout != 0,
                "vkCreatePipelineLayout failed"
            );
            guard.pipeline_layout = pipeline_layout;

            let pool_size = VkDescriptorPoolSize {
                r#type: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
                descriptorCount: (VULKAN_MAX_BATCH_SETS as u32) * 4,
            };
            let dp_ci = VkDescriptorPoolCreateInfo {
                sType: VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
                pNext: ptr::null(),
                flags: VK_DESCRIPTOR_POOL_CREATE_FREE_DESCRIPTOR_SET_BIT,
                maxSets: VULKAN_MAX_BATCH_SETS as u32,
                poolSizeCount: 1,
                pPoolSizes: &pool_size,
            };
            let mut desc_pool: VkDescriptorPool = 0;
            ensure!(
                create_dp(device, &dp_ci, ptr::null(), &mut desc_pool) == VK_SUCCESS
                    && desc_pool != 0,
                "vkCreateDescriptorPool failed"
            );
            guard.desc_pool = desc_pool;
            let set_layouts = [desc_set_layout; VULKAN_MAX_BATCH_SETS];
            let ds_ai = VkDescriptorSetAllocateInfo {
                sType: VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
                pNext: ptr::null(),
                descriptorPool: desc_pool,
                descriptorSetCount: VULKAN_MAX_BATCH_SETS as u32,
                pSetLayouts: set_layouts.as_ptr(),
            };
            let mut desc_sets = vec![0u64; VULKAN_MAX_BATCH_SETS];
            ensure!(
                alloc_ds(device, &ds_ai, desc_sets.as_mut_ptr()) == VK_SUCCESS,
                "vkAllocateDescriptorSets failed"
            );

            let cp_ci = VkCommandPoolCreateInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
                pNext: ptr::null(),
                flags: VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT,
                queueFamilyIndex: info.compute_queue_family,
            };
            let mut cmd_pool: VkCommandPool = 0;
            ensure!(
                create_cpool(device, &cp_ci, ptr::null(), &mut cmd_pool) == VK_SUCCESS
                    && cmd_pool != 0,
                "vkCreateCommandPool failed"
            );
            guard.cmd_pool = cmd_pool;

            let cb_ai = VkCommandBufferAllocateInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
                pNext: ptr::null(),
                commandPool: cmd_pool,
                level: 0,
                commandBufferCount: 1,
            };
            let mut cmd_buf: VkCommandBuffer = ptr::null_mut();
            ensure!(
                alloc_cb(device, &cb_ai, &mut cmd_buf) == VK_SUCCESS && !cmd_buf.is_null(),
                "vkAllocateCommandBuffers failed"
            );

            let fence_ci = VkFenceCreateInfo {
                sType: VK_STRUCTURE_TYPE_FENCE_CREATE_INFO,
                pNext: ptr::null(),
                flags: 0,
            };
            let mut fence: VkFence = 0;
            ensure!(
                create_fence(device, &fence_ci, ptr::null(), &mut fence) == VK_SUCCESS
                    && fence != 0,
                "vkCreateFence failed"
            );
            guard.fence = fence;

            // Compile all 32 pure-Rust SPIR-V 1.3 compute pipelines upfront.
            // Uses SPIR-V 1.3 `OpGroupNonUniformFAdd` subgroup reductions when the device
            // advertises arithmetic subgroup support with `subgroup_size in 4..=64` dividing 64,
            // falling back cleanly to static unrolled workgroup reductions if a driver rejects it.
            let disable_sg = !allow_subgroups
                || std::env::var("SELFWARE_VULKAN_NO_SUBGROUPS")
                    .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
            let want_subgroups = !disable_sg && info.should_use_subgroups();
            let entry_name: &CStr = c"main";
            for kind in VulkanKernelKind::ALL {
                let compile_pipe = |use_sg: bool,
                                    guard: &mut VulkanInitGuard|
                 -> Result<VkPipeline> {
                    let code = kind.emit_spirv_with_subgroups(use_sg);
                    let code_bytes = code
                        .len()
                        .checked_mul(std::mem::size_of::<u32>())
                        .ok_or_else(|| anyhow::anyhow!("SPIR-V codeSize overflow for {kind:?}"))?;
                    let sm_ci = VkShaderModuleCreateInfo {
                        sType: VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
                        pNext: ptr::null(),
                        flags: 0,
                        codeSize: code_bytes,
                        pCode: code.as_ptr(),
                    };
                    let mut sm: VkShaderModule = 0;
                    ensure!(
                        create_shader(device, &sm_ci, ptr::null(), &mut sm) == VK_SUCCESS
                            && sm != 0,
                        "vkCreateShaderModule failed for {kind:?} (sg={use_sg})"
                    );
                    guard.active_shader_module = sm;
                    let pipe_ci = VkComputePipelineCreateInfo {
                        sType: VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
                        pNext: ptr::null(),
                        flags: 0,
                        stage: VkPipelineShaderStageCreateInfo {
                            sType: VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
                            pNext: ptr::null(),
                            flags: 0,
                            stage: VK_SHADER_STAGE_COMPUTE_BIT,
                            module: sm,
                            pName: entry_name.as_ptr(),
                            pSpecializationInfo: ptr::null(),
                        },
                        layout: pipeline_layout,
                        basePipelineHandle: 0,
                        basePipelineIndex: -1,
                    };
                    let mut pipe: VkPipeline = 0;
                    let cres = create_cp(device, 0, 1, &pipe_ci, ptr::null(), &mut pipe);
                    destroy_shader_module(device, sm, ptr::null());
                    guard.active_shader_module = 0;
                    ensure!(
                            cres == VK_SUCCESS && pipe != 0,
                            "vkCreateComputePipelines failed for {kind:?} (sg={use_sg}, VkResult={cres})"
                        );
                    Ok(pipe)
                };
                let pipe = if want_subgroups {
                    compile_pipe(true, &mut guard).or_else(|_| compile_pipe(false, &mut guard))?
                } else {
                    compile_pipe(false, &mut guard)?
                };
                guard.pipelines.push((kind, pipe));
            }

            // Upload persistent lookup tables on Binding 3:
            // - `[0..512]`: `IQ3S_GRID` (512 × u32 = 2048 B)
            // - `[512..528]`: `KVALUES_IQ4NL` as f32 bit-patterns (16 × u32 = 64 B) for zero-spill IQ4_XS
            let mut lut_words = Vec::with_capacity(512 + 16);
            lut_words.extend_from_slice(&super::k_quants::IQ3S_GRID);
            for &v in &super::k_quants::KVALUES_IQ4NL {
                lut_words.push(f32::from(v).to_bits());
            }
            let grid_bytes = slice_as_bytes(&lut_words);
            let grid_bytes_u64 = u64::try_from(grid_bytes.len())
                .map_err(|_| anyhow::anyhow!("iq3s_grid_buf byte size overflows u64"))?;
            let iq3s_grid_buf = alloc_host_buffer_raw(
                device,
                &mem_props,
                non_coherent_atom,
                info.max_storage_buffer_range,
                create_buffer,
                destroy_buffer,
                get_buf_mem_reqs,
                allocate_memory,
                free_memory,
                bind_buffer_memory,
                map_memory,
                grid_bytes_u64,
            )?;
            let iq3s_coherent = iq3s_grid_buf.coherent;
            let iq3s_memory = iq3s_grid_buf.memory;
            ptr::copy_nonoverlapping(
                grid_bytes.as_ptr(),
                iq3s_grid_buf.mapped.cast::<u8>(),
                grid_bytes.len(),
            );
            guard.iq3s_grid_buf = Some(iq3s_grid_buf);
            if !iq3s_coherent {
                let range = VkMappedMemoryRange {
                    sType: VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                    pNext: ptr::null(),
                    memory: iq3s_memory,
                    offset: 0,
                    size: VK_WHOLE_SIZE,
                };
                let flush_res = flush_mem(device, 1, &range);
                if flush_res != VK_SUCCESS {
                    bail!(
                        "vkFlushMappedMemoryRanges (iq3s_grid_buf) failed (VkResult={flush_res})"
                    );
                }
            }

            let (lib_handle, pipelines, iq3s_grid_buf) = guard.disarm()?;

            Ok(Self {
                info,
                rt: VulkanRuntimeInner {
                    lib_handle,
                    instance,
                    device,
                    mem_props,
                    non_coherent_atom,
                    desc_set_layout,
                    pipeline_layout,
                    iq3s_grid_buf,
                    pipelines,
                    dispatch: std::sync::Mutex::new(VulkanDispatchState {
                        queue,
                        desc_pool,
                        desc_sets,
                        desc_cache: [None; VULKAN_MAX_BATCH_SETS],
                        cmd_pool,
                        cmd_buf,
                        fence,
                        faulted: false,
                        x_buf: None,
                        out_buf: None,
                        gate_buf: None,
                        up_buf: None,
                        act_buf: None,
                    }),
                    destroy_instance,
                    destroy_device,
                    destroy_desc_set_layout,
                    destroy_pipeline_layout,
                    destroy_pipeline,
                    create_buffer,
                    destroy_buffer,
                    get_buf_mem_reqs,
                    allocate_memory,
                    free_memory,
                    bind_buffer_memory,
                    map_memory,
                    unmap_memory,
                    flush_mem,
                    invalidate_mem,
                    destroy_cmd_pool,
                    begin_cmd,
                    end_cmd,
                    reset_cmd,
                    cmd_bind_pipeline,
                    cmd_bind_desc_sets,
                    cmd_push_constants,
                    cmd_dispatch,
                    cmd_pipeline_barrier,
                    cmd_copy_buffer,
                    create_desc_pool: create_dp,
                    destroy_desc_pool,
                    alloc_desc_sets: alloc_ds,
                    update_desc_sets,
                    destroy_fence,
                    wait_fences,
                    reset_fences,
                    queue_submit,
                    device_wait_idle,
                },
            })
        }
    }

    /// Measured device metadata for this live Vulkan compute backend.
    pub fn device_info(&self) -> &VulkanDeviceInfo {
        &self.info
    }

    /// Raw `VkBuffer` handle for the persistent 2 KiB `IQ3_S` grid codebook (for binding 3
    /// in pre-baked Single-CB descriptor sets).
    #[inline]
    pub fn iq3s_grid_buffer_handle(&self) -> u64 {
        #[cfg(any(unix, windows))]
        {
            self.rt.iq3s_grid_buf.as_ref().map_or(0, |b| b.buffer)
        }
        #[cfg(not(any(unix, windows)))]
        {
            0
        }
    }

    /// Returns `true` when this backend provides a native SPIR-V compute matvec for `qtype`.
    pub fn supports_qtype(qtype: GgmlType) -> bool {
        VulkanKernelKind::matvec_for_ggml(qtype).is_some()
    }

    /// Returns `true` when this live Vulkan device supports `qtype` without a driver quirk guard.
    pub fn supports_qtype_for_device(&self, qtype: GgmlType) -> bool {
        self.info.supports_qtype_without_quirk(qtype)
    }

    #[cfg(any(unix, windows))]
    fn ensure_qtype_allowed_on_device(&self, qtype: GgmlType) -> Result<()> {
        ensure!(
            self.supports_qtype_for_device(qtype),
            "Vulkan {} guarded on {} (API {}.{}.{}): routing to CPU SIMD/OpenCL",
            qtype.name(),
            self.info.name,
            self.info.api_version.0,
            self.info.api_version.1,
            self.info.api_version.2,
        );
        Ok(())
    }

    /// Upload a full GGUF weight slab into persistent Vulkan storage buffer chunk(s)
    /// (`<= maxStorageBufferRange`, `<= 2 GiB - 4 KiB` per chunk).
    #[cfg(not(any(unix, windows)))]
    pub fn upload_weight_region(&self, _raw_bytes: &[u8]) -> Result<VulkanWeightRegion> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Upload a full GGUF weight slab into persistent Vulkan storage buffer chunk(s)
    /// (`<= maxStorageBufferRange`, `<= 2 GiB - 4 KiB` per chunk).
    #[cfg(any(unix, windows))]
    pub fn upload_weight_region(&self, raw_bytes: &[u8]) -> Result<VulkanWeightRegion> {
        ensure!(
            !raw_bytes.is_empty(),
            "Vulkan weight region must be non-empty"
        );
        // Cap each chunk to <= 2 GiB - 4 KiB so in-shader u32 byte offsets can never overflow,
        // and subtract the 16-byte zeroed R4 tail padding BEFORE aligning `chunk_cap` so
        // `slice.len() + 16 <= maxStorageBufferRange` always holds on full and multi-chunk uploads.
        let raw_limit = if self.info.max_storage_buffer_range > 0 {
            (self.info.max_storage_buffer_range as usize).min(0x7FFF_F000)
        } else {
            0x7FFF_F000
        };
        let aligned_limit = raw_limit & !3;
        let max_payload = aligned_limit.saturating_sub(16);
        ensure!(
            max_payload > 0,
            "Vulkan device maxStorageBufferRange ({}) is too small for 16-byte tail-padded weight chunks",
            self.info.max_storage_buffer_range
        );
        let chunk_cap = if max_payload >= 4096 {
            max_payload & !4095
        } else {
            max_payload
        };
        let mut chunks = Vec::with_capacity(raw_bytes.len().div_ceil(chunk_cap));

        let mut offset = 0usize;
        while offset < raw_bytes.len() {
            let end = (offset + chunk_cap).min(raw_bytes.len());
            let slice = &raw_bytes[offset..end];
            // +16 zeroed tail bytes so 32-bit word-unpacked R4 shaders (`Q8_0R4`/`Q4_0R4`)
            // can read an aligned 32-bit tail word on the final 2-byte-offset block without OOB.
            let alloc_len = u64::try_from(slice.len())
                .ok()
                .and_then(|n| n.checked_add(16))
                .ok_or_else(|| anyhow::anyhow!("Vulkan weight chunk size overflows u64"))?;
            let buf = match self.alloc_host_buffer(alloc_len) {
                Ok(b) => b,
                Err(err) => {
                    for prev in chunks {
                        self.free_host_buffer(prev);
                    }
                    return Err(err);
                }
            };
            let flush_res = unsafe {
                std::ptr::copy_nonoverlapping(slice.as_ptr(), buf.mapped.cast::<u8>(), slice.len());
                std::ptr::write_bytes(buf.mapped.cast::<u8>().add(slice.len()), 0, 16);
                self.flush_if_needed(&buf)
            };
            if let Err(err) = flush_res {
                self.free_host_buffer(buf);
                for prev in chunks {
                    self.free_host_buffer(prev);
                }
                return Err(err);
            }
            chunks.push(buf);
            offset = end;
        }

        Ok(VulkanWeightRegion {
            chunks,
            device: self.rt.device,
            unmap_memory: self.rt.unmap_memory,
            destroy_buffer: self.rt.destroy_buffer,
            free_memory: self.rt.free_memory,
            chunk_cap,
            byte_len: raw_bytes.len(),
            unified_memory: self.info.unified_memory,
        })
    }

    /// Execute a single quantized matvec against a persistent [`VulkanWeightRegion`]
    /// using pre-allocated scratch buffers (zero per-call Vulkan buffer allocation).
    #[cfg(not(any(unix, windows)))]
    #[allow(clippy::too_many_arguments)]
    pub fn matvec_quant_at_offset(
        &self,
        _qtype: GgmlType,
        _weights: &VulkanWeightRegion,
        _byte_offset: usize,
        _out_rows: usize,
        _in_cols: usize,
        _x: &[f32],
        _out: &mut [f32],
    ) -> Result<()> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Execute a single quantized matvec against a persistent [`VulkanWeightRegion`]
    /// using pre-allocated scratch buffers (zero per-call Vulkan buffer allocation).
    #[cfg(any(unix, windows))]
    #[allow(clippy::too_many_arguments)]
    pub fn matvec_quant_at_offset(
        &self,
        qtype: GgmlType,
        weights: &VulkanWeightRegion,
        byte_offset: usize,
        out_rows: usize,
        in_cols: usize,
        x: &[f32],
        out: &mut [f32],
    ) -> Result<()> {
        self.matvec_quant_multi_token(qtype, weights, byte_offset, out_rows, in_cols, 1, x, out)
    }

    /// Execute a multi-token (`batch_size >= 1`) quantized matvec in ONE Vulkan submit
    /// (`groups_x = out_rows, groups_y = batch_size`) against a persistent [`VulkanWeightRegion`].
    #[cfg(not(any(unix, windows)))]
    #[allow(clippy::too_many_arguments)]
    pub fn matvec_quant_multi_token(
        &self,
        _qtype: GgmlType,
        _weights: &VulkanWeightRegion,
        _byte_offset: usize,
        _out_rows: usize,
        _in_cols: usize,
        _batch_size: usize,
        _x_batch: &[f32],
        _out_batch: &mut [f32],
    ) -> Result<()> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Execute a multi-token (`batch_size >= 1`) quantized matvec in ONE Vulkan submit
    /// (`groups_x = out_rows, groups_y = batch_size`) against a persistent [`VulkanWeightRegion`].
    #[cfg(any(unix, windows))]
    #[allow(clippy::too_many_arguments)]
    pub fn matvec_quant_multi_token(
        &self,
        qtype: GgmlType,
        weights: &VulkanWeightRegion,
        byte_offset: usize,
        out_rows: usize,
        in_cols: usize,
        batch_size: usize,
        x_batch: &[f32],
        out_batch: &mut [f32],
    ) -> Result<()> {
        use std::ptr;
        use vk_ffi::*;

        ensure!(
            out_rows > 0 && in_cols > 0 && batch_size > 0,
            "Vulkan matvec dimensions must be > 0"
        );
        let expected_x_len = batch_size
            .checked_mul(in_cols)
            .ok_or_else(|| anyhow::anyhow!("Vulkan matvec batch_size * in_cols overflow"))?;
        let expected_out_len = batch_size
            .checked_mul(out_rows)
            .ok_or_else(|| anyhow::anyhow!("Vulkan matvec batch_size * out_rows overflow"))?;
        ensure!(
            x_batch.len() == expected_x_len && out_batch.len() == expected_out_len,
            "Vulkan multi-token matvec length mismatch"
        );
        let _ = u32::try_from(expected_x_len).map_err(|_| {
            anyhow::anyhow!("matvec_quant_multi_token: x_batch len {expected_x_len} overflows u32")
        })?;
        let _ = u32::try_from(expected_out_len).map_err(|_| {
            anyhow::anyhow!(
                "matvec_quant_multi_token: out_batch len {expected_out_len} overflows u32"
            )
        })?;
        self.ensure_qtype_allowed_on_device(qtype)?;
        let use_t4 = batch_size >= 4;
        let kind = if use_t4 {
            VulkanKernelKind::matvec_t4_for_ggml(qtype)
        } else {
            VulkanKernelKind::matvec_for_ggml(qtype)
        }
        .ok_or_else(|| anyhow::anyhow!("Vulkan SPIR-V matvec unsupported for {}", qtype.name()))?;
        let out_rows_u32 = u32::try_from(out_rows).map_err(|_| {
            anyhow::anyhow!("matvec_quant_multi_token: out_rows {out_rows} overflows u32")
        })?;
        let in_cols_u32 = u32::try_from(in_cols).map_err(|_| {
            anyhow::anyhow!("matvec_quant_multi_token: in_cols {in_cols} overflows u32")
        })?;
        let batch_u32 = u32::try_from(batch_size).map_err(|_| {
            anyhow::anyhow!("matvec_quant_multi_token: batch_size {batch_size} overflows u32")
        })?;
        let groups_y = if use_t4 {
            batch_u32.div_ceil(4)
        } else {
            batch_u32
        };
        validate_workgroup_dispatch_counts(
            "matvec_quant_multi_token",
            [out_rows_u32, groups_y, 1],
            self.info.max_compute_workgroup_count,
        )?;
        let pipe = *self
            .rt
            .pipelines
            .get(&kind)
            .ok_or_else(|| anyhow::anyhow!("missing compiled Vulkan pipeline for {kind:?}"))?;
        let byte_len = super::k_quants::row_byte_size(qtype, in_cols)?
            .checked_mul(out_rows)
            .ok_or_else(|| anyhow::anyhow!("matvec_quant_multi_token: weight byte_len overflow"))?;
        let (chunk_idx, w_off) = weights.resolve_chunk(qtype, byte_offset, byte_len)?;
        let w_key = weights.chunks[chunk_idx].desc_key();

        let mut st = self.lock_healthy_dispatch()?;
        let (_, x_bytes) = checked_vulkan_buffer_bytes(
            expected_x_len,
            std::mem::size_of::<f32>(),
            "matvec_multi_token x",
        )?;
        let (_, out_bytes) = checked_vulkan_buffer_bytes(
            expected_out_len,
            std::mem::size_of::<f32>(),
            "matvec_multi_token out",
        )?;
        let x_grew = self.ensure_scratch_buf(&mut st.x_buf, x_bytes)?;
        let out_grew = self.ensure_scratch_buf(&mut st.out_buf, out_bytes)?;
        if x_grew || out_grew {
            st.desc_cache = [None; VULKAN_MAX_BATCH_SETS];
        }
        let x_key = st
            .x_buf
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch x_buf"))?
            .desc_key();
        let out_key = st
            .out_buf
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch out_buf"))?
            .desc_key();

        unsafe {
            {
                let x_buf = st
                    .x_buf
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch x_buf"))?;
                ptr::copy_nonoverlapping(
                    x_batch.as_ptr().cast::<u8>(),
                    x_buf.mapped.cast::<u8>(),
                    x_bytes as usize,
                );
                self.flush_if_needed(x_buf)?;
            }

            let ds = self.ensure_desc_set_4(&mut st, 0, w_key, x_key, out_key);

            let reset_res = (self.rt.reset_cmd)(st.cmd_buf, 0);
            ensure!(
                reset_res == VK_SUCCESS,
                "vkResetCommandBuffer failed (VkResult={reset_res})"
            );
            let bi = VkCommandBufferBeginInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                pNext: ptr::null(),
                flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
                pInheritanceInfo: ptr::null(),
            };
            ensure!(
                (self.rt.begin_cmd)(st.cmd_buf, &bi) == VK_SUCCESS,
                "vkBeginCommandBuffer failed"
            );
            let pc = [out_rows_u32, in_cols_u32, w_off, batch_u32, 0u32, 0u32];
            (self.rt.cmd_bind_pipeline)(st.cmd_buf, VK_PIPELINE_BIND_POINT_COMPUTE, pipe);
            (self.rt.cmd_bind_desc_sets)(
                st.cmd_buf,
                VK_PIPELINE_BIND_POINT_COMPUTE,
                self.rt.pipeline_layout,
                0,
                1,
                &ds,
                0,
                ptr::null(),
            );
            (self.rt.cmd_push_constants)(
                st.cmd_buf,
                self.rt.pipeline_layout,
                VK_SHADER_STAGE_COMPUTE_BIT,
                0,
                24,
                pc.as_ptr().cast(),
            );
            (self.rt.cmd_dispatch)(st.cmd_buf, out_rows_u32, groups_y, 1);
            ensure!(
                (self.rt.end_cmd)(st.cmd_buf) == VK_SUCCESS,
                "vkEndCommandBuffer failed"
            );
            self.submit_and_wait_locked(&mut st)?;
            let out_buf = st
                .out_buf
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch out_buf"))?;
            self.invalidate_if_needed(out_buf)?;
            ptr::copy_nonoverlapping(
                out_buf.mapped.cast::<u8>(),
                out_batch.as_mut_ptr().cast::<u8>(),
                out_bytes as usize,
            );
        }
        Ok(())
    }

    /// Execute a batch of single-token matvecs (`Q+K+V+gate`, `gate+up`) in ONE Vulkan submit,
    /// deduplicating identical input activation slices and packing outputs into one persistent scratch buffer.
    #[cfg(not(any(unix, windows)))]
    pub fn matvec_quant_batch(
        &self,
        _weights: &VulkanWeightRegion,
        _jobs: &mut [VulkanMatvecJob<'_>],
    ) -> Result<()> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Execute a batch of single-token matvecs (`Q+K+V+gate`, `gate+up`) in ONE Vulkan submit,
    /// deduplicating identical input activation slices and packing outputs into one persistent scratch buffer.
    #[cfg(any(unix, windows))]
    pub fn matvec_quant_batch(
        &self,
        weights: &VulkanWeightRegion,
        jobs: &mut [VulkanMatvecJob<'_>],
    ) -> Result<()> {
        if jobs.is_empty() {
            return Ok(());
        }
        if jobs.len() == 1 {
            let j = &mut jobs[0];
            return self.matvec_quant_at_offset(
                j.qtype,
                weights,
                j.byte_offset,
                j.out_rows,
                j.in_cols,
                j.x,
                j.out,
            );
        }
        for chunk in jobs.chunks_mut(VULKAN_MAX_BATCH_SETS) {
            self.matvec_quant_batch_chunk(weights, chunk)?;
        }
        Ok(())
    }

    #[cfg(any(unix, windows))]
    fn matvec_quant_batch_chunk(
        &self,
        weights: &VulkanWeightRegion,
        jobs: &mut [VulkanMatvecJob<'_>],
    ) -> Result<()> {
        use std::ptr;
        use vk_ffi::*;

        struct PlannedJob {
            pipe: VkPipeline,
            chunk_idx: usize,
            w_off: u32,
            out_rows: u32,
            in_cols: u32,
            x_elem_off: u32,
            out_elem_off: u32,
        }

        let mut planned = Vec::with_capacity(jobs.len());
        let mut unique_xs: Vec<(*const f32, usize, u32)> = Vec::new();
        let mut total_x_elems = 0usize;
        let mut total_out_elems = 0usize;

        for j in jobs.iter() {
            ensure!(
                j.out_rows > 0
                    && j.in_cols > 0
                    && j.x.len() == j.in_cols
                    && j.out.len() == j.out_rows,
                "Vulkan batch matvec dimension mismatch"
            );
            self.ensure_qtype_allowed_on_device(j.qtype)?;
            let kind = VulkanKernelKind::matvec_for_ggml(j.qtype).ok_or_else(|| {
                anyhow::anyhow!("Vulkan SPIR-V matvec unsupported for {}", j.qtype.name())
            })?;
            let pipe =
                *self.rt.pipelines.get(&kind).ok_or_else(|| {
                    anyhow::anyhow!("missing compiled Vulkan pipeline for {kind:?}")
                })?;
            let byte_len = super::k_quants::row_byte_size(j.qtype, j.in_cols)?
                .checked_mul(j.out_rows)
                .ok_or_else(|| anyhow::anyhow!("matvec_quant_batch: weight byte_len overflow"))?;
            let (chunk_idx, w_off) = weights.resolve_chunk(j.qtype, j.byte_offset, byte_len)?;
            let x_elem_off = if let Some(&(_, _, off)) = unique_xs
                .iter()
                .find(|&&(p, l, _)| p == j.x.as_ptr() && l == j.x.len())
            {
                off
            } else {
                let off = u32::try_from(total_x_elems).map_err(|_| {
                    anyhow::anyhow!("matvec_quant_batch: x_elem_off {total_x_elems} overflows u32")
                })?;
                total_x_elems = total_x_elems
                    .checked_add(j.in_cols)
                    .ok_or_else(|| anyhow::anyhow!("matvec_quant_batch: total_x_elems overflow"))?;
                let _ = u32::try_from(total_x_elems).map_err(|_| {
                    anyhow::anyhow!(
                        "matvec_quant_batch: total_x_elems {total_x_elems} overflows u32"
                    )
                })?;
                unique_xs.push((j.x.as_ptr(), j.x.len(), off));
                off
            };
            let out_rows_u32 = u32::try_from(j.out_rows).map_err(|_| {
                anyhow::anyhow!("matvec_quant_batch: out_rows {} overflows u32", j.out_rows)
            })?;
            let in_cols_u32 = u32::try_from(j.in_cols).map_err(|_| {
                anyhow::anyhow!("matvec_quant_batch: in_cols {} overflows u32", j.in_cols)
            })?;
            validate_workgroup_dispatch_counts(
                "matvec_quant_batch",
                [out_rows_u32, 1, 1],
                self.info.max_compute_workgroup_count,
            )?;
            let out_elem_off = u32::try_from(total_out_elems).map_err(|_| {
                anyhow::anyhow!("matvec_quant_batch: out_elem_off {total_out_elems} overflows u32")
            })?;
            total_out_elems = total_out_elems
                .checked_add(j.out_rows)
                .ok_or_else(|| anyhow::anyhow!("matvec_quant_batch: total_out_elems overflow"))?;
            let _ = u32::try_from(total_out_elems).map_err(|_| {
                anyhow::anyhow!(
                    "matvec_quant_batch: total_out_elems {total_out_elems} overflows u32"
                )
            })?;
            planned.push(PlannedJob {
                pipe,
                chunk_idx,
                w_off,
                out_rows: out_rows_u32,
                in_cols: in_cols_u32,
                x_elem_off,
                out_elem_off,
            });
        }

        let mut st = self.lock_healthy_dispatch()?;
        let (_, x_bytes) = checked_vulkan_buffer_bytes(
            total_x_elems,
            std::mem::size_of::<f32>(),
            "matvec_batch x",
        )?;
        let (_, out_bytes) = checked_vulkan_buffer_bytes(
            total_out_elems,
            std::mem::size_of::<f32>(),
            "matvec_batch out",
        )?;
        let x_grew = self.ensure_scratch_buf(&mut st.x_buf, x_bytes)?;
        let out_grew = self.ensure_scratch_buf(&mut st.out_buf, out_bytes)?;
        if x_grew || out_grew {
            st.desc_cache = [None; VULKAN_MAX_BATCH_SETS];
        }
        let x_key = st
            .x_buf
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch x_buf"))?
            .desc_key();
        let out_key = st
            .out_buf
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch out_buf"))?
            .desc_key();

        unsafe {
            {
                let x_buf = st
                    .x_buf
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch x_buf"))?;
                let x_dst = x_buf.mapped.cast::<f32>();
                for &(src_ptr, len, elem_off) in &unique_xs {
                    ptr::copy_nonoverlapping(src_ptr, x_dst.add(elem_off as usize), len);
                }
                self.flush_if_needed(x_buf)?;
            }

            // Deduplicate descriptor sets by weight chunk index (slot 0 cached on single-chunk flagships!).
            let mut chunk_to_ds: Vec<(usize, VkDescriptorSet)> = Vec::new();
            for p in &planned {
                if !chunk_to_ds.iter().any(|&(c, _)| c == p.chunk_idx) {
                    let ds_idx = chunk_to_ds.len();
                    let ds = self.ensure_desc_set_4(
                        &mut st,
                        ds_idx,
                        weights.chunks[p.chunk_idx].desc_key(),
                        x_key,
                        out_key,
                    );
                    chunk_to_ds.push((p.chunk_idx, ds));
                }
            }

            let reset_res = (self.rt.reset_cmd)(st.cmd_buf, 0);
            ensure!(
                reset_res == VK_SUCCESS,
                "vkResetCommandBuffer failed (VkResult={reset_res})"
            );
            let bi = VkCommandBufferBeginInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                pNext: ptr::null(),
                flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
                pInheritanceInfo: ptr::null(),
            };
            ensure!(
                (self.rt.begin_cmd)(st.cmd_buf, &bi) == VK_SUCCESS,
                "vkBeginCommandBuffer failed"
            );
            let mut last_ds: VkDescriptorSet = 0;
            let mut last_pipe: VkPipeline = 0;
            for p in &planned {
                let ds = chunk_to_ds
                    .iter()
                    .find(|&&(c, _)| c == p.chunk_idx)
                    .ok_or_else(|| anyhow::anyhow!("missing chunk descriptor set"))?
                    .1;
                if p.pipe != last_pipe {
                    (self.rt.cmd_bind_pipeline)(st.cmd_buf, VK_PIPELINE_BIND_POINT_COMPUTE, p.pipe);
                    last_pipe = p.pipe;
                }
                if ds != last_ds {
                    (self.rt.cmd_bind_desc_sets)(
                        st.cmd_buf,
                        VK_PIPELINE_BIND_POINT_COMPUTE,
                        self.rt.pipeline_layout,
                        0,
                        1,
                        &ds,
                        0,
                        ptr::null(),
                    );
                    last_ds = ds;
                }
                let pc = [
                    p.out_rows,
                    p.in_cols,
                    p.w_off,
                    1u32,
                    p.x_elem_off,
                    p.out_elem_off,
                ];
                (self.rt.cmd_push_constants)(
                    st.cmd_buf,
                    self.rt.pipeline_layout,
                    VK_SHADER_STAGE_COMPUTE_BIT,
                    0,
                    24,
                    pc.as_ptr().cast(),
                );
                (self.rt.cmd_dispatch)(st.cmd_buf, p.out_rows, 1, 1);
            }
            ensure!(
                (self.rt.end_cmd)(st.cmd_buf) == VK_SUCCESS,
                "vkEndCommandBuffer failed"
            );
            self.submit_and_wait_locked(&mut st)?;
            let out_buf = st
                .out_buf
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch out_buf"))?;
            self.invalidate_if_needed(out_buf)?;
            let out_src = out_buf.mapped.cast::<f32>();
            for (j, p) in jobs.iter_mut().zip(planned.iter()) {
                ptr::copy_nonoverlapping(
                    out_src.add(p.out_elem_off as usize),
                    j.out.as_mut_ptr(),
                    j.out.len(),
                );
            }
        }
        Ok(())
    }

    /// Execute multiple multi-token projections sharing the same `[batch_size, in_cols]` input
    /// (e.g. `Q + K + V [+ gate]`) in ONE single Vulkan submit!
    #[cfg(not(any(unix, windows)))]
    pub fn matvec_quant_multi_token_batch(
        &self,
        _weights: &VulkanWeightRegion,
        _batch_size: usize,
        _x_batch: &[f32],
        _jobs: &mut [VulkanMultiTokenJob<'_>],
    ) -> Result<()> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Execute multiple multi-token projections sharing the same `[batch_size, in_cols]` input
    /// (e.g. `Q + K + V [+ gate]`) in ONE single Vulkan submit!
    #[cfg(any(unix, windows))]
    pub fn matvec_quant_multi_token_batch(
        &self,
        weights: &VulkanWeightRegion,
        batch_size: usize,
        x_batch: &[f32],
        jobs: &mut [VulkanMultiTokenJob<'_>],
    ) -> Result<()> {
        use std::ptr;
        use vk_ffi::*;

        if jobs.is_empty() {
            return Ok(());
        }
        ensure!(batch_size > 0, "batch_size must be > 0");
        ensure!(
            jobs.len() <= VULKAN_MAX_BATCH_SETS,
            "multi-token batch exceeds {VULKAN_MAX_BATCH_SETS} projections"
        );

        struct PlannedMt {
            pipe: VkPipeline,
            chunk_idx: usize,
            w_off: u32,
            out_rows: u32,
            in_cols: u32,
            out_elem_off: u32,
        }

        let batch_u32 = u32::try_from(batch_size).map_err(|_| {
            anyhow::anyhow!("matvec_quant_multi_token_batch: batch_size {batch_size} overflows u32")
        })?;
        let use_t4 = batch_size >= 4;
        let groups_y = if use_t4 {
            batch_u32.div_ceil(4)
        } else {
            batch_u32
        };
        let mut planned = Vec::with_capacity(jobs.len());
        let mut total_out_elems = 0usize;
        for j in jobs.iter() {
            ensure!(
                j.out_rows > 0 && j.in_cols > 0,
                "Vulkan multi-token batch dimensions must be > 0"
            );
            let expected_x_len = batch_size.checked_mul(j.in_cols).ok_or_else(|| {
                anyhow::anyhow!("matvec_quant_multi_token_batch: batch_size * in_cols overflow")
            })?;
            let job_out_elems = batch_size.checked_mul(j.out_rows).ok_or_else(|| {
                anyhow::anyhow!("matvec_quant_multi_token_batch: batch_size * out_rows overflow")
            })?;
            ensure!(
                x_batch.len() == expected_x_len && j.out_batch.len() == job_out_elems,
                "Vulkan multi-token batch dimension mismatch"
            );
            let _ = u32::try_from(expected_x_len).map_err(|_| {
                anyhow::anyhow!(
                    "matvec_quant_multi_token_batch: x_batch len {expected_x_len} overflows u32"
                )
            })?;
            let out_rows_u32 = u32::try_from(j.out_rows).map_err(|_| {
                anyhow::anyhow!(
                    "matvec_quant_multi_token_batch: out_rows {} overflows u32",
                    j.out_rows
                )
            })?;
            let in_cols_u32 = u32::try_from(j.in_cols).map_err(|_| {
                anyhow::anyhow!(
                    "matvec_quant_multi_token_batch: in_cols {} overflows u32",
                    j.in_cols
                )
            })?;
            validate_workgroup_dispatch_counts(
                "matvec_quant_multi_token_batch",
                [out_rows_u32, groups_y, 1],
                self.info.max_compute_workgroup_count,
            )?;
            self.ensure_qtype_allowed_on_device(j.qtype)?;
            let kind = if use_t4 {
                VulkanKernelKind::matvec_t4_for_ggml(j.qtype)
            } else {
                VulkanKernelKind::matvec_for_ggml(j.qtype)
            }
            .ok_or_else(|| {
                anyhow::anyhow!("Vulkan SPIR-V matvec unsupported for {}", j.qtype.name())
            })?;
            let pipe =
                *self.rt.pipelines.get(&kind).ok_or_else(|| {
                    anyhow::anyhow!("missing compiled Vulkan pipeline for {kind:?}")
                })?;
            let byte_len = super::k_quants::row_byte_size(j.qtype, j.in_cols)?
                .checked_mul(j.out_rows)
                .ok_or_else(|| {
                    anyhow::anyhow!("matvec_quant_multi_token_batch: weight byte_len overflow")
                })?;
            let (chunk_idx, w_off) = weights.resolve_chunk(j.qtype, j.byte_offset, byte_len)?;
            let out_elem_off = u32::try_from(total_out_elems).map_err(|_| {
                anyhow::anyhow!(
                    "matvec_quant_multi_token_batch: out_elem_off {total_out_elems} overflows u32"
                )
            })?;
            total_out_elems = total_out_elems.checked_add(job_out_elems).ok_or_else(|| {
                anyhow::anyhow!("matvec_quant_multi_token_batch: total_out_elems overflow")
            })?;
            let _ = u32::try_from(total_out_elems).map_err(|_| {
                anyhow::anyhow!(
                    "matvec_quant_multi_token_batch: total_out_elems {total_out_elems} overflows u32"
                )
            })?;
            planned.push(PlannedMt {
                pipe,
                chunk_idx,
                w_off,
                out_rows: out_rows_u32,
                in_cols: in_cols_u32,
                out_elem_off,
            });
        }

        let mut st = self.lock_healthy_dispatch()?;
        let (_, x_bytes) = checked_vulkan_buffer_bytes(
            x_batch.len(),
            std::mem::size_of::<f32>(),
            "matvec_multi x",
        )?;
        let (_, out_bytes) = checked_vulkan_buffer_bytes(
            total_out_elems,
            std::mem::size_of::<f32>(),
            "matvec_multi out",
        )?;
        let x_grew = self.ensure_scratch_buf(&mut st.x_buf, x_bytes)?;
        let out_grew = self.ensure_scratch_buf(&mut st.out_buf, out_bytes)?;
        if x_grew || out_grew {
            st.desc_cache = [None; VULKAN_MAX_BATCH_SETS];
        }
        let x_key = st
            .x_buf
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch x_buf"))?
            .desc_key();
        let out_key = st
            .out_buf
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch out_buf"))?
            .desc_key();

        unsafe {
            {
                let x_buf = st
                    .x_buf
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch x_buf"))?;
                ptr::copy_nonoverlapping(
                    x_batch.as_ptr().cast::<u8>(),
                    x_buf.mapped.cast::<u8>(),
                    x_bytes as usize,
                );
                self.flush_if_needed(x_buf)?;
            }

            let mut chunk_to_ds: Vec<(usize, VkDescriptorSet)> = Vec::new();
            for p in &planned {
                if !chunk_to_ds.iter().any(|&(c, _)| c == p.chunk_idx) {
                    let ds_idx = chunk_to_ds.len();
                    let ds = self.ensure_desc_set_4(
                        &mut st,
                        ds_idx,
                        weights.chunks[p.chunk_idx].desc_key(),
                        x_key,
                        out_key,
                    );
                    chunk_to_ds.push((p.chunk_idx, ds));
                }
            }

            let reset_res = (self.rt.reset_cmd)(st.cmd_buf, 0);
            ensure!(
                reset_res == VK_SUCCESS,
                "vkResetCommandBuffer failed (VkResult={reset_res})"
            );
            let bi = VkCommandBufferBeginInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                pNext: ptr::null(),
                flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
                pInheritanceInfo: ptr::null(),
            };
            ensure!(
                (self.rt.begin_cmd)(st.cmd_buf, &bi) == VK_SUCCESS,
                "vkBeginCommandBuffer failed"
            );
            let mut last_ds: VkDescriptorSet = 0;
            let mut last_pipe: VkPipeline = 0;
            for p in &planned {
                let ds = chunk_to_ds
                    .iter()
                    .find(|&&(c, _)| c == p.chunk_idx)
                    .ok_or_else(|| anyhow::anyhow!("missing chunk descriptor set"))?
                    .1;
                if p.pipe != last_pipe {
                    (self.rt.cmd_bind_pipeline)(st.cmd_buf, VK_PIPELINE_BIND_POINT_COMPUTE, p.pipe);
                    last_pipe = p.pipe;
                }
                if ds != last_ds {
                    (self.rt.cmd_bind_desc_sets)(
                        st.cmd_buf,
                        VK_PIPELINE_BIND_POINT_COMPUTE,
                        self.rt.pipeline_layout,
                        0,
                        1,
                        &ds,
                        0,
                        ptr::null(),
                    );
                    last_ds = ds;
                }
                let pc = [
                    p.out_rows,
                    p.in_cols,
                    p.w_off,
                    batch_u32,
                    0u32,
                    p.out_elem_off,
                ];
                (self.rt.cmd_push_constants)(
                    st.cmd_buf,
                    self.rt.pipeline_layout,
                    VK_SHADER_STAGE_COMPUTE_BIT,
                    0,
                    24,
                    pc.as_ptr().cast(),
                );
                (self.rt.cmd_dispatch)(st.cmd_buf, p.out_rows, groups_y, 1);
            }
            ensure!(
                (self.rt.end_cmd)(st.cmd_buf) == VK_SUCCESS,
                "vkEndCommandBuffer failed"
            );
            self.submit_and_wait_locked(&mut st)?;
            let out_buf = st
                .out_buf
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch out_buf"))?;
            self.invalidate_if_needed(out_buf)?;
            let out_src = out_buf.mapped.cast::<f32>();
            for (j, p) in jobs.iter_mut().zip(planned.iter()) {
                ptr::copy_nonoverlapping(
                    out_src.add(p.out_elem_off as usize),
                    j.out_batch.as_mut_ptr(),
                    j.out_batch.len(),
                );
            }
        }
        Ok(())
    }

    /// Execute the entire SwiGLU FFN (`gate + up -> barrier -> silu_mul -> barrier -> down`)
    /// for `batch_size >= 1` tokens in **ONE single Vulkan command buffer submit** with zero
    /// intermediate CPU-GPU copies!
    #[cfg(not(any(unix, windows)))]
    #[allow(clippy::too_many_arguments)]
    pub fn fused_swiglu_ffn(
        &self,
        _weights: &VulkanWeightRegion,
        _batch_size: usize,
        _x_batch: &[f32],
        _gate: (GgmlType, usize, usize, usize),
        _up: (GgmlType, usize, usize, usize),
        _down: (GgmlType, usize, usize, usize),
        _out_batch: &mut [f32],
    ) -> Result<()> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Execute the entire SwiGLU FFN (`gate + up -> barrier -> silu_mul -> barrier -> down`)
    /// for `batch_size >= 1` tokens in **ONE single Vulkan command buffer submit** with zero
    /// intermediate CPU-GPU copies!
    #[cfg(any(unix, windows))]
    #[allow(clippy::too_many_arguments)]
    pub fn fused_swiglu_ffn(
        &self,
        weights: &VulkanWeightRegion,
        batch_size: usize,
        x_batch: &[f32],
        gate: (GgmlType, usize, usize, usize),
        up: (GgmlType, usize, usize, usize),
        down: (GgmlType, usize, usize, usize),
        out_batch: &mut [f32],
    ) -> Result<()> {
        use std::ptr;
        use vk_ffi::*;

        let (g_qtype, g_off, n_ff, n_embd) = gate;
        let (u_qtype, u_off, u_rows, u_cols) = up;
        let (d_qtype, d_off, d_rows, d_cols) = down;
        ensure!(
            batch_size > 0
                && n_ff > 0
                && n_embd > 0
                && d_rows > 0
                && u_rows == n_ff
                && u_cols == n_embd
                && d_cols == n_ff,
            "Vulkan fused_swiglu_ffn dimension mismatch"
        );
        let expected_x_elems = batch_size.checked_mul(n_embd).ok_or_else(|| {
            anyhow::anyhow!("fused_swiglu_ffn: batch_size * n_embd overflows usize")
        })?;
        let expected_out_elems = batch_size.checked_mul(d_rows).ok_or_else(|| {
            anyhow::anyhow!("fused_swiglu_ffn: batch_size * d_rows overflows usize")
        })?;
        ensure!(
            x_batch.len() == expected_x_elems && out_batch.len() == expected_out_elems,
            "Vulkan fused_swiglu_ffn dimension mismatch"
        );
        let _ = u32::try_from(expected_x_elems).map_err(|_| {
            anyhow::anyhow!("fused_swiglu_ffn: x_batch len {expected_x_elems} overflows u32")
        })?;
        let _ = u32::try_from(expected_out_elems).map_err(|_| {
            anyhow::anyhow!("fused_swiglu_ffn: out_batch len {expected_out_elems} overflows u32")
        })?;

        let batch_u32 = u32::try_from(batch_size).map_err(|_| {
            anyhow::anyhow!("fused_swiglu_ffn: batch_size {batch_size} overflows u32")
        })?;
        let n_ff_u32 = u32::try_from(n_ff)
            .map_err(|_| anyhow::anyhow!("fused_swiglu_ffn: n_ff {n_ff} overflows u32"))?;
        let n_embd_u32 = u32::try_from(n_embd)
            .map_err(|_| anyhow::anyhow!("fused_swiglu_ffn: n_embd {n_embd} overflows u32"))?;
        let d_rows_u32 = u32::try_from(d_rows)
            .map_err(|_| anyhow::anyhow!("fused_swiglu_ffn: d_rows {d_rows} overflows u32"))?;
        let ff_elems = batch_size.checked_mul(n_ff).ok_or_else(|| {
            anyhow::anyhow!("fused_swiglu_ffn: batch_size * n_ff overflows usize")
        })?;
        let ff_elems_u32 = u32::try_from(ff_elems)
            .map_err(|_| anyhow::anyhow!("fused_swiglu_ffn: ff_elems {ff_elems} overflows u32"))?;
        let silu_groups = ff_elems_u32.div_ceil(spirv::LOCAL_SIZE_X);
        let use_t4 = batch_size >= 4;
        let groups_y = if use_t4 {
            batch_u32.div_ceil(4)
        } else {
            batch_u32
        };
        validate_workgroup_dispatch_counts(
            "fused_swiglu_ffn(gate_up)",
            [n_ff_u32, groups_y, 1],
            self.info.max_compute_workgroup_count,
        )?;
        validate_workgroup_dispatch_counts(
            "fused_swiglu_ffn(silu_mul)",
            [silu_groups, 1, 1],
            self.info.max_compute_workgroup_count,
        )?;
        validate_workgroup_dispatch_counts(
            "fused_swiglu_ffn(down)",
            [d_rows_u32, groups_y, 1],
            self.info.max_compute_workgroup_count,
        )?;
        let pick_kind = |qt: GgmlType| {
            if use_t4 {
                VulkanKernelKind::matvec_t4_for_ggml(qt)
            } else {
                VulkanKernelKind::matvec_for_ggml(qt)
            }
        };
        self.ensure_qtype_allowed_on_device(g_qtype)?;
        self.ensure_qtype_allowed_on_device(u_qtype)?;
        self.ensure_qtype_allowed_on_device(d_qtype)?;
        let g_kind = pick_kind(g_qtype)
            .ok_or_else(|| anyhow::anyhow!("unsupported Vulkan gate qtype {}", g_qtype.name()))?;
        let u_kind = pick_kind(u_qtype)
            .ok_or_else(|| anyhow::anyhow!("unsupported Vulkan up qtype {}", u_qtype.name()))?;
        let d_kind = pick_kind(d_qtype)
            .ok_or_else(|| anyhow::anyhow!("unsupported Vulkan down qtype {}", d_qtype.name()))?;

        let g_pipe = *self.rt.pipelines.get(&g_kind).ok_or_else(|| {
            anyhow::anyhow!("missing compiled Vulkan gate pipeline for {g_kind:?}")
        })?;
        let u_pipe =
            *self.rt.pipelines.get(&u_kind).ok_or_else(|| {
                anyhow::anyhow!("missing compiled Vulkan up pipeline for {u_kind:?}")
            })?;
        let silu_pipe = *self
            .rt
            .pipelines
            .get(&VulkanKernelKind::SiluMulF32)
            .ok_or_else(|| anyhow::anyhow!("missing compiled Vulkan SiluMulF32 pipeline"))?;
        let d_pipe = *self.rt.pipelines.get(&d_kind).ok_or_else(|| {
            anyhow::anyhow!("missing compiled Vulkan down pipeline for {d_kind:?}")
        })?;

        let g_bytes = super::k_quants::row_byte_size(g_qtype, n_embd)?
            .checked_mul(n_ff)
            .ok_or_else(|| anyhow::anyhow!("fused_swiglu_ffn: gate byte_len overflow"))?;
        let u_bytes = super::k_quants::row_byte_size(u_qtype, n_embd)?
            .checked_mul(n_ff)
            .ok_or_else(|| anyhow::anyhow!("fused_swiglu_ffn: up byte_len overflow"))?;
        let d_bytes = super::k_quants::row_byte_size(d_qtype, n_ff)?
            .checked_mul(d_rows)
            .ok_or_else(|| anyhow::anyhow!("fused_swiglu_ffn: down byte_len overflow"))?;
        let (g_chunk, g_woff) = weights.resolve_chunk(g_qtype, g_off, g_bytes)?;
        let (u_chunk, u_woff) = weights.resolve_chunk(u_qtype, u_off, u_bytes)?;
        let (d_chunk, d_woff) = weights.resolve_chunk(d_qtype, d_off, d_bytes)?;

        let mut st = self.lock_healthy_dispatch()?;
        let (_, x_bytes) = checked_vulkan_buffer_bytes(
            expected_x_elems,
            std::mem::size_of::<f32>(),
            "fused_swiglu_ffn x",
        )?;
        let (_, ff_bytes) = checked_vulkan_buffer_bytes(
            ff_elems,
            std::mem::size_of::<f32>(),
            "fused_swiglu_ffn ff",
        )?;
        let (_, out_bytes) = checked_vulkan_buffer_bytes(
            expected_out_elems,
            std::mem::size_of::<f32>(),
            "fused_swiglu_ffn out",
        )?;

        let grew = self.ensure_scratch_buf(&mut st.x_buf, x_bytes)?
            | self.ensure_scratch_buf(&mut st.gate_buf, ff_bytes)?
            | self.ensure_scratch_buf(&mut st.up_buf, ff_bytes)?
            | self.ensure_scratch_buf(&mut st.act_buf, ff_bytes)?
            | self.ensure_scratch_buf(&mut st.out_buf, out_bytes)?;
        if grew {
            st.desc_cache = [None; VULKAN_MAX_BATCH_SETS];
        }

        let x_key = st
            .x_buf
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch x_buf"))?
            .desc_key();
        let gate_key = st
            .gate_buf
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch gate_buf"))?
            .desc_key();
        let up_key = st
            .up_buf
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch up_buf"))?
            .desc_key();
        let act_key = st
            .act_buf
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch act_buf"))?
            .desc_key();
        let out_key = st
            .out_buf
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch out_buf"))?
            .desc_key();

        unsafe {
            {
                let x_buf = st
                    .x_buf
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch x_buf"))?;
                ptr::copy_nonoverlapping(
                    x_batch.as_ptr().cast::<u8>(),
                    x_buf.mapped.cast::<u8>(),
                    x_bytes as usize,
                );
                self.flush_if_needed(x_buf)?;
            }

            // Dedicated non-colliding descriptor slots 4..8 so FFN never evicts matvec slot 0!
            let ds_gate = self.ensure_desc_set_4(
                &mut st,
                4,
                weights.chunks[g_chunk].desc_key(),
                x_key,
                gate_key,
            );
            let ds_up = self.ensure_desc_set_4(
                &mut st,
                5,
                weights.chunks[u_chunk].desc_key(),
                x_key,
                up_key,
            );
            let ds_silu = self.ensure_desc_set_4(&mut st, 6, gate_key, up_key, act_key);
            let ds_down = self.ensure_desc_set_4(
                &mut st,
                7,
                weights.chunks[d_chunk].desc_key(),
                act_key,
                out_key,
            );

            let reset_res = (self.rt.reset_cmd)(st.cmd_buf, 0);
            ensure!(
                reset_res == VK_SUCCESS,
                "vkResetCommandBuffer failed (VkResult={reset_res})"
            );
            let bi = VkCommandBufferBeginInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                pNext: ptr::null(),
                flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
                pInheritanceInfo: ptr::null(),
            };
            ensure!(
                (self.rt.begin_cmd)(st.cmd_buf, &bi) == VK_SUCCESS,
                "vkBeginCommandBuffer failed"
            );

            // 1. gate = W_gate @ x (concurrent with up)
            let pc_gate = [n_ff_u32, n_embd_u32, g_woff, batch_u32, 0u32, 0u32];
            (self.rt.cmd_bind_pipeline)(st.cmd_buf, VK_PIPELINE_BIND_POINT_COMPUTE, g_pipe);
            (self.rt.cmd_bind_desc_sets)(
                st.cmd_buf,
                VK_PIPELINE_BIND_POINT_COMPUTE,
                self.rt.pipeline_layout,
                0,
                1,
                &ds_gate,
                0,
                ptr::null(),
            );
            (self.rt.cmd_push_constants)(
                st.cmd_buf,
                self.rt.pipeline_layout,
                VK_SHADER_STAGE_COMPUTE_BIT,
                0,
                24,
                pc_gate.as_ptr().cast(),
            );
            (self.rt.cmd_dispatch)(st.cmd_buf, n_ff_u32, groups_y, 1);

            // 2. up = W_up @ x (concurrent with gate)
            let pc_up = [n_ff_u32, n_embd_u32, u_woff, batch_u32, 0u32, 0u32];
            if u_pipe != g_pipe {
                (self.rt.cmd_bind_pipeline)(st.cmd_buf, VK_PIPELINE_BIND_POINT_COMPUTE, u_pipe);
            }
            (self.rt.cmd_bind_desc_sets)(
                st.cmd_buf,
                VK_PIPELINE_BIND_POINT_COMPUTE,
                self.rt.pipeline_layout,
                0,
                1,
                &ds_up,
                0,
                ptr::null(),
            );
            (self.rt.cmd_push_constants)(
                st.cmd_buf,
                self.rt.pipeline_layout,
                VK_SHADER_STAGE_COMPUTE_BIT,
                0,
                24,
                pc_up.as_ptr().cast(),
            );
            (self.rt.cmd_dispatch)(st.cmd_buf, n_ff_u32, groups_y, 1);

            // Barrier: gate + up writes -> silu_mul reads
            let barrier = VkMemoryBarrier {
                sType: VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                pNext: ptr::null(),
                srcAccessMask: VK_ACCESS_SHADER_WRITE_BIT,
                dstAccessMask: VK_ACCESS_SHADER_READ_BIT,
            };
            (self.rt.cmd_pipeline_barrier)(
                st.cmd_buf,
                VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                0,
                1,
                &barrier,
                0,
                ptr::null(),
                0,
                ptr::null(),
            );

            // 3. act = silu(gate) * up
            let pc_silu = [ff_elems_u32, 0u32, 0u32, 0u32, 0u32, 0u32];
            (self.rt.cmd_bind_pipeline)(st.cmd_buf, VK_PIPELINE_BIND_POINT_COMPUTE, silu_pipe);
            (self.rt.cmd_bind_desc_sets)(
                st.cmd_buf,
                VK_PIPELINE_BIND_POINT_COMPUTE,
                self.rt.pipeline_layout,
                0,
                1,
                &ds_silu,
                0,
                ptr::null(),
            );
            (self.rt.cmd_push_constants)(
                st.cmd_buf,
                self.rt.pipeline_layout,
                VK_SHADER_STAGE_COMPUTE_BIT,
                0,
                24,
                pc_silu.as_ptr().cast(),
            );
            (self.rt.cmd_dispatch)(st.cmd_buf, silu_groups, 1, 1);

            // Barrier: silu_mul writes -> down reads
            (self.rt.cmd_pipeline_barrier)(
                st.cmd_buf,
                VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                0,
                1,
                &barrier,
                0,
                ptr::null(),
                0,
                ptr::null(),
            );

            // 4. out = W_down @ act
            let pc_down = [d_rows_u32, n_ff_u32, d_woff, batch_u32, 0u32, 0u32];
            (self.rt.cmd_bind_pipeline)(st.cmd_buf, VK_PIPELINE_BIND_POINT_COMPUTE, d_pipe);
            (self.rt.cmd_bind_desc_sets)(
                st.cmd_buf,
                VK_PIPELINE_BIND_POINT_COMPUTE,
                self.rt.pipeline_layout,
                0,
                1,
                &ds_down,
                0,
                ptr::null(),
            );
            (self.rt.cmd_push_constants)(
                st.cmd_buf,
                self.rt.pipeline_layout,
                VK_SHADER_STAGE_COMPUTE_BIT,
                0,
                24,
                pc_down.as_ptr().cast(),
            );
            (self.rt.cmd_dispatch)(st.cmd_buf, d_rows_u32, groups_y, 1);

            ensure!(
                (self.rt.end_cmd)(st.cmd_buf) == VK_SUCCESS,
                "vkEndCommandBuffer failed"
            );
            self.submit_and_wait_locked(&mut st)?;
            let out_buf = st
                .out_buf
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("missing Vulkan scratch out_buf"))?;
            self.invalidate_if_needed(out_buf)?;
            ptr::copy_nonoverlapping(
                out_buf.mapped.cast::<u8>(),
                out_batch.as_mut_ptr().cast::<u8>(),
                out_bytes as usize,
            );
        }
        Ok(())
    }

    /// Execute `out[i] = silu(gate[i]) * up[i]` on the Vulkan GPU.
    #[cfg(not(any(unix, windows)))]
    pub fn silu_mul_f32(&self, _gate: &[f32], _up: &[f32], _out: &mut [f32]) -> Result<()> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Execute `out[i] = silu(gate[i]) * up[i]` on the Vulkan GPU.
    #[cfg(any(unix, windows))]
    pub fn silu_mul_f32(&self, gate: &[f32], up: &[f32], out: &mut [f32]) -> Result<()> {
        let (n, groups_x) = validate_elementwise_f32_geometry(
            "silu_mul_f32",
            gate.len(),
            up.len(),
            out.len(),
            self.info.max_storage_buffer_range,
            self.rt.non_coherent_atom,
        )?;
        self.dispatch_3buf_f32_out(
            VulkanKernelKind::SiluMulF32,
            slice_as_bytes(gate),
            slice_as_bytes(up),
            out,
            &[n, 0, 0, 0, 0, 0],
            groups_x,
            1,
        )
    }

    /// Execute `out[i] = x[i] * rsqrt(mean(x^2) + eps) * weight[i]` on the Vulkan GPU.
    #[cfg(not(any(unix, windows)))]
    pub fn rmsnorm_f32(
        &self,
        _x: &[f32],
        _weight: &[f32],
        _eps: f32,
        _out: &mut [f32],
    ) -> Result<()> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Execute `out[i] = x[i] * rsqrt(mean(x^2) + eps) * weight[i]` on the Vulkan GPU.
    #[cfg(any(unix, windows))]
    pub fn rmsnorm_f32(&self, x: &[f32], weight: &[f32], eps: f32, out: &mut [f32]) -> Result<()> {
        let n = validate_rmsnorm_f32_geometry(
            x.len(),
            weight.len(),
            eps,
            out.len(),
            self.info.max_storage_buffer_range,
            self.rt.non_coherent_atom,
        )?;
        self.dispatch_3buf_f32_out(
            VulkanKernelKind::RmsNormF32,
            slice_as_bytes(x),
            slice_as_bytes(weight),
            out,
            &[n, eps.to_bits(), 1, 0, 0, 0],
            1,
            1,
        )
    }

    /// Execute a quantized matrix-vector multiply `out[r] = dot(W[r], x)` on the Vulkan GPU.
    #[cfg(not(any(unix, windows)))]
    pub fn matvec(
        &self,
        _qtype: GgmlType,
        _weights_bytes: &[u8],
        _x: &[f32],
        _out: &mut [f32],
    ) -> Result<()> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Execute a quantized matrix-vector multiply `out[r] = dot(W[r], x)` on the Vulkan GPU.
    #[cfg(any(unix, windows))]
    pub fn matvec(
        &self,
        qtype: GgmlType,
        weights_bytes: &[u8],
        x: &[f32],
        out: &mut [f32],
    ) -> Result<()> {
        self.ensure_qtype_allowed_on_device(qtype)?;
        let kind = VulkanKernelKind::matvec_for_ggml(qtype).ok_or_else(|| {
            anyhow::anyhow!("Vulkan SPIR-V matvec unsupported for {}", qtype.name())
        })?;
        let (out_rows_u32, in_cols_u32, push_offset) = validate_matvec_geometry(
            kind,
            weights_bytes.len(),
            x.len(),
            out.len(),
            0,
            self.info.max_storage_buffer_range,
            self.rt.non_coherent_atom,
        )?;
        self.dispatch_3buf_f32_out(
            kind,
            weights_bytes,
            slice_as_bytes(x),
            out,
            &[out_rows_u32, in_cols_u32, push_offset, 1, 0, 0],
            out_rows_u32,
            1,
        )
    }

    /// Execute TurboQuant 2-bit Gaussian Lloyd-Max KV dot products `out[r] = dot(KV[r], q)` on the Vulkan GPU.
    #[cfg(not(any(unix, windows)))]
    pub fn kv_dot_q2_0_lloyd(&self, _kv_bytes: &[u8], _q: &[f32], _out: &mut [f32]) -> Result<()> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Execute TurboQuant 2-bit Gaussian Lloyd-Max KV dot products `out[r] = dot(KV[r], q)` on the Vulkan GPU.
    #[cfg(any(unix, windows))]
    pub fn kv_dot_q2_0_lloyd(&self, kv_bytes: &[u8], q: &[f32], out: &mut [f32]) -> Result<()> {
        let (out_rows_u32, in_cols_u32, push_offset) = validate_matvec_geometry(
            VulkanKernelKind::KvDotQ2_0Lloyd,
            kv_bytes.len(),
            q.len(),
            out.len(),
            0,
            self.info.max_storage_buffer_range,
            self.rt.non_coherent_atom,
        )?;
        self.dispatch_3buf_f32_out(
            VulkanKernelKind::KvDotQ2_0Lloyd,
            kv_bytes,
            slice_as_bytes(q),
            out,
            &[out_rows_u32, in_cols_u32, push_offset, 1, 0, 0],
            out_rows_u32,
            1,
        )
    }

    #[cfg(any(unix, windows))]
    #[allow(clippy::too_many_arguments)]
    fn dispatch_3buf_f32_out(
        &self,
        kind: VulkanKernelKind,
        b0_bytes: &[u8],
        b1_bytes: &[u8],
        out: &mut [f32],
        push_constants: &[u32; 6],
        groups_x: u32,
        groups_y: u32,
    ) -> Result<()> {
        use std::ptr;
        use vk_ffi::*;

        validate_workgroup_dispatch_counts(
            "dispatch_3buf_f32_out",
            [groups_x, groups_y, 1],
            self.info.max_compute_workgroup_count,
        )?;
        let out_byte_len = out
            .len()
            .checked_mul(std::mem::size_of::<f32>())
            .ok_or_else(|| anyhow::anyhow!("Vulkan output slice byte size overflows usize"))?;
        let b0_padded = validate_storage_buffer_bytes(
            b0_bytes.len(),
            self.info.max_storage_buffer_range,
            self.rt.non_coherent_atom,
            "dispatch binding 0",
        )?;
        let b1_padded = validate_storage_buffer_bytes(
            b1_bytes.len(),
            self.info.max_storage_buffer_range,
            self.rt.non_coherent_atom,
            "dispatch binding 1",
        )?;
        let b2_padded = validate_storage_buffer_bytes(
            out_byte_len,
            self.info.max_storage_buffer_range,
            self.rt.non_coherent_atom,
            "dispatch binding 2",
        )?;

        // Serialize the entire Vulkan buffer bind, descriptor update, command
        // buffer reset/record, queue submit, fence wait, readback, and buffer
        // teardown under a single mutex; fail closed if poisoned or faulted.
        let mut state = self.lock_healthy_dispatch()?;

        let pipe = *self
            .rt
            .pipelines
            .get(&kind)
            .ok_or_else(|| anyhow::anyhow!("missing compiled Vulkan pipeline for {kind:?}"))?;

        let b0 = self.alloc_host_buffer(b0_padded)?;
        let b1 = match self.alloc_host_buffer(b1_padded) {
            Ok(buf) => buf,
            Err(err) => {
                self.free_host_buffer(b0);
                return Err(err);
            }
        };
        let b2 = match self.alloc_host_buffer(b2_padded) {
            Ok(buf) => buf,
            Err(err) => {
                self.free_host_buffer(b1);
                self.free_host_buffer(b0);
                return Err(err);
            }
        };

        let mut submitted = false;
        let run_res: Result<()> = (|| -> Result<()> {
            unsafe {
                ptr::copy_nonoverlapping(b0_bytes.as_ptr(), b0.mapped.cast::<u8>(), b0_bytes.len());
                ptr::copy_nonoverlapping(b1_bytes.as_ptr(), b1.mapped.cast::<u8>(), b1_bytes.len());
                self.flush_if_needed(&b0)?;
                self.flush_if_needed(&b1)?;

                state.desc_cache[8] = None;
                let ds = state.desc_sets[8];
                self.update_desc_set_4(ds, b0.buffer, b1.buffer, b2.buffer);

                ensure!(
                    (self.rt.reset_cmd)(state.cmd_buf, 0) == VK_SUCCESS,
                    "vkResetCommandBuffer failed"
                );
                let bi = VkCommandBufferBeginInfo {
                    sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                    pNext: ptr::null(),
                    flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
                    pInheritanceInfo: ptr::null(),
                };
                ensure!(
                    (self.rt.begin_cmd)(state.cmd_buf, &bi) == VK_SUCCESS,
                    "vkBeginCommandBuffer failed"
                );
                (self.rt.cmd_bind_pipeline)(state.cmd_buf, VK_PIPELINE_BIND_POINT_COMPUTE, pipe);
                (self.rt.cmd_bind_desc_sets)(
                    state.cmd_buf,
                    VK_PIPELINE_BIND_POINT_COMPUTE,
                    self.rt.pipeline_layout,
                    0,
                    1,
                    &ds,
                    0,
                    ptr::null(),
                );
                (self.rt.cmd_push_constants)(
                    state.cmd_buf,
                    self.rt.pipeline_layout,
                    VK_SHADER_STAGE_COMPUTE_BIT,
                    0,
                    24,
                    push_constants.as_ptr().cast(),
                );
                (self.rt.cmd_dispatch)(state.cmd_buf, groups_x, groups_y, 1);
                ensure!(
                    (self.rt.end_cmd)(state.cmd_buf) == VK_SUCCESS,
                    "vkEndCommandBuffer failed"
                );

                ensure!(
                    (self.rt.reset_fences)(self.rt.device, 1, &state.fence) == VK_SUCCESS,
                    "vkResetFences failed"
                );
                let submit = VkSubmitInfo {
                    sType: VK_STRUCTURE_TYPE_SUBMIT_INFO,
                    pNext: ptr::null(),
                    waitSemaphoreCount: 0,
                    pWaitSemaphores: ptr::null(),
                    pWaitDstStageMask: ptr::null(),
                    commandBufferCount: 1,
                    pCommandBuffers: &state.cmd_buf,
                    signalSemaphoreCount: 0,
                    pSignalSemaphores: ptr::null(),
                };
                ensure!(
                    (self.rt.queue_submit)(state.queue, 1, &submit, state.fence) == VK_SUCCESS,
                    "vkQueueSubmit failed"
                );
                submitted = true;
                let wait_res =
                    (self.rt.wait_fences)(self.rt.device, 1, &state.fence, 1, 10_000_000_000);
                if wait_res != VK_SUCCESS {
                    let _ = (self.rt.device_wait_idle)(self.rt.device);
                    state.faulted = true;
                    bail!("vkWaitForFences timed out or failed (VkResult={wait_res})");
                }
                self.invalidate_if_needed(&b2)?;
                ptr::copy_nonoverlapping(
                    b2.mapped.cast::<u8>(),
                    out.as_mut_ptr().cast::<u8>(),
                    out_byte_len,
                );
                Ok(())
            }
        })();

        if run_res.is_err() && submitted {
            if state.faulted {
                // Never destroy/free buffers while an uncompleted or timed-out queue submission
                // may still be reading/writing them (`VUID-vkDestroyBuffer-buffer-00922`).
                return run_res;
            }
            let idle_res = unsafe { (self.rt.device_wait_idle)(self.rt.device) };
            if idle_res != VK_SUCCESS {
                state.faulted = true;
                return run_res;
            }
        }
        self.free_host_buffer(b2);
        self.free_host_buffer(b1);
        self.free_host_buffer(b0);
        run_res
    }

    /// Acquire the serialized Vulkan dispatch state mutex, failing closed if a prior panic
    /// poisoned the mutex or an earlier submission faulted/timed out on `vkWaitForFences`.
    #[cfg(any(unix, windows))]
    fn lock_healthy_dispatch(&self) -> Result<std::sync::MutexGuard<'_, VulkanDispatchState>> {
        let st = self.rt.dispatch.lock().map_err(|_| {
            anyhow::anyhow!("Vulkan dispatch state mutex poisoned after prior panic")
        })?;
        ensure!(
            !st.faulted,
            "Vulkan dispatch queue is faulted after an unrecoverable device error"
        );
        Ok(st)
    }

    /// Ensure a persistent scratch storage buffer has at least `needed_bytes`, returning `true`
    /// if the underlying `VkBuffer` was freshly allocated or grown (caller invalidates `desc_cache`).
    #[cfg(any(unix, windows))]
    fn ensure_scratch_buf(
        &self,
        slot: &mut Option<VulkanStorageBuffer>,
        needed_bytes: u64,
    ) -> Result<bool> {
        let min_bytes = needed_bytes
            .max(256)
            .checked_add(255)
            .ok_or_else(|| anyhow::anyhow!("Vulkan scratch buffer size overflows u64"))?
            & !255;
        let max_range = u64::from(self.info.max_storage_buffer_range);
        if max_range > 0 {
            ensure!(
                min_bytes <= max_range,
                "Vulkan scratch buffer ({min_bytes} B) exceeds device maxStorageBufferRange ({max_range} B)"
            );
        }
        if let Some(existing) = slot.as_ref() {
            if existing.size_bytes >= min_bytes {
                return Ok(false);
            }
        }
        // Grow with 1.5x headroom to avoid repeated reallocations across prompt sizes,
        // clamped to `maxStorageBufferRange` so valid near-limit requests never fail speculatively.
        let mut alloc_target = min_bytes.max(min_bytes.saturating_add(min_bytes / 2));
        if max_range > 0 {
            alloc_target = alloc_target.min(max_range & !3).max(min_bytes);
        }
        let fresh = self.alloc_host_buffer(alloc_target)?;
        if let Some(old) = slot.replace(fresh) {
            self.free_host_buffer(old);
        }
        Ok(true)
    }

    /// Bind `(b0, b1, b2, iq3s_grid_buf)` to descriptor set slot `ds_idx`, skipping the
    /// `vkUpdateDescriptorSets` driver call whenever the slot already holds the exact same
    /// `(VkBuffer, gen_id)` allocations.
    #[cfg(any(unix, windows))]
    unsafe fn ensure_desc_set_4(
        &self,
        st: &mut VulkanDispatchState,
        ds_idx: usize,
        b0: VulkanDescBufKey,
        b1: VulkanDescBufKey,
        b2: VulkanDescBufKey,
    ) -> vk_ffi::VkDescriptorSet {
        let ds = st.desc_sets[ds_idx];
        let key = Some((b0, b1, b2));
        if st.desc_cache[ds_idx] != key {
            self.update_desc_set_4(ds, b0.0, b1.0, b2.0);
            st.desc_cache[ds_idx] = key;
        }
        ds
    }

    #[cfg(any(unix, windows))]
    unsafe fn update_desc_set_4(
        &self,
        dst_set: vk_ffi::VkDescriptorSet,
        b0: vk_ffi::VkBuffer,
        b1: vk_ffi::VkBuffer,
        b2: vk_ffi::VkBuffer,
    ) {
        use std::ptr;
        use vk_ffi::*;

        let b3 = self.rt.iq3s_grid_buf.as_ref().map_or(b0, |g| g.buffer);
        let infos = [
            VkDescriptorBufferInfo {
                buffer: b0,
                offset: 0,
                range: VK_WHOLE_SIZE,
            },
            VkDescriptorBufferInfo {
                buffer: b1,
                offset: 0,
                range: VK_WHOLE_SIZE,
            },
            VkDescriptorBufferInfo {
                buffer: b2,
                offset: 0,
                range: VK_WHOLE_SIZE,
            },
            VkDescriptorBufferInfo {
                buffer: b3,
                offset: 0,
                range: VK_WHOLE_SIZE,
            },
        ];
        let writes = [0u32, 1, 2, 3].map(|idx| VkWriteDescriptorSet {
            sType: VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
            pNext: ptr::null(),
            dstSet: dst_set,
            dstBinding: idx,
            dstArrayElement: 0,
            descriptorCount: 1,
            descriptorType: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
            pImageInfo: ptr::null(),
            pBufferInfo: &infos[idx as usize],
            pTexelBufferView: ptr::null(),
        });
        (self.rt.update_desc_sets)(self.rt.device, 4, writes.as_ptr(), 0, ptr::null());
    }

    #[cfg(any(unix, windows))]
    unsafe fn submit_and_wait_locked(&self, st: &mut VulkanDispatchState) -> Result<()> {
        use std::ptr;
        use vk_ffi::*;

        let reset_res = (self.rt.reset_fences)(self.rt.device, 1, &st.fence);
        ensure!(
            reset_res == VK_SUCCESS,
            "vkResetFences failed (VkResult={reset_res})"
        );
        let submit = VkSubmitInfo {
            sType: VK_STRUCTURE_TYPE_SUBMIT_INFO,
            pNext: ptr::null(),
            waitSemaphoreCount: 0,
            pWaitSemaphores: ptr::null(),
            pWaitDstStageMask: ptr::null(),
            commandBufferCount: 1,
            pCommandBuffers: &st.cmd_buf,
            signalSemaphoreCount: 0,
            pSignalSemaphores: ptr::null(),
        };
        let submit_res = (self.rt.queue_submit)(st.queue, 1, &submit, st.fence);
        ensure!(
            submit_res == VK_SUCCESS,
            "vkQueueSubmit failed (VkResult={submit_res})"
        );
        let wait_res = (self.rt.wait_fences)(self.rt.device, 1, &st.fence, 1, 10_000_000_000);
        if wait_res != VK_SUCCESS {
            let _ = (self.rt.device_wait_idle)(self.rt.device);
            st.faulted = true;
            bail!("vkWaitForFences timed out or failed (VkResult={wait_res})");
        }
        Ok(())
    }

    #[cfg(any(unix, windows))]
    fn alloc_host_buffer(&self, size_bytes: u64) -> Result<VulkanStorageBuffer> {
        unsafe {
            alloc_host_buffer_raw(
                self.rt.device,
                &self.rt.mem_props,
                self.rt.non_coherent_atom,
                self.info.max_storage_buffer_range,
                self.rt.create_buffer,
                self.rt.destroy_buffer,
                self.rt.get_buf_mem_reqs,
                self.rt.allocate_memory,
                self.rt.free_memory,
                self.rt.bind_buffer_memory,
                self.rt.map_memory,
                size_bytes,
            )
        }
    }

    #[cfg(any(unix, windows))]
    unsafe fn flush_if_needed(&self, buf: &VulkanStorageBuffer) -> Result<()> {
        if !buf.coherent {
            let range = vk_ffi::VkMappedMemoryRange {
                sType: vk_ffi::VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                pNext: std::ptr::null(),
                memory: buf.memory,
                offset: 0,
                size: vk_ffi::VK_WHOLE_SIZE,
            };
            let res = (self.rt.flush_mem)(self.rt.device, 1, &range);
            ensure!(
                res == vk_ffi::VK_SUCCESS,
                "vkFlushMappedMemoryRanges failed (VkResult={res})"
            );
        }
        Ok(())
    }

    #[cfg(any(unix, windows))]
    unsafe fn invalidate_if_needed(&self, buf: &VulkanStorageBuffer) -> Result<()> {
        if !buf.coherent {
            let range = vk_ffi::VkMappedMemoryRange {
                sType: vk_ffi::VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                pNext: std::ptr::null(),
                memory: buf.memory,
                offset: 0,
                size: vk_ffi::VK_WHOLE_SIZE,
            };
            let res = (self.rt.invalidate_mem)(self.rt.device, 1, &range);
            ensure!(
                res == vk_ffi::VK_SUCCESS,
                "vkInvalidateMappedMemoryRanges failed (VkResult={res})"
            );
        }
        Ok(())
    }

    #[cfg(any(unix, windows))]
    fn free_host_buffer(&self, buf: VulkanStorageBuffer) {
        unsafe {
            (self.rt.unmap_memory)(self.rt.device, buf.memory);
            (self.rt.destroy_buffer)(self.rt.device, buf.buffer, std::ptr::null());
            (self.rt.free_memory)(self.rt.device, buf.memory, std::ptr::null());
        }
    }

    /// Allocate a persistent host-visible/UMA GPU storage buffer holding `len` `f32` elements
    /// (zero-initialized). Rejects zero-sized allocations (`len == 0`) and arithmetic overflows.
    /// Drop order invariant: must be dropped before this backend.
    #[cfg(any(unix, windows))]
    pub fn alloc_buffer_f32(&self, len: usize) -> Result<VulkanBuffer> {
        let (byte_len, byte_len_u64) =
            checked_vulkan_buffer_bytes(len, std::mem::size_of::<f32>(), "alloc_buffer_f32")?;
        let raw = self.alloc_host_buffer(byte_len_u64)?;
        let flush_res = unsafe {
            std::ptr::write_bytes(raw.mapped.cast::<u8>(), 0, byte_len);
            self.flush_if_needed(&raw)
        };
        if let Err(err) = flush_res {
            self.free_host_buffer(raw);
            return Err(err);
        }
        Ok(VulkanBuffer {
            raw,
            logical_bytes: byte_len,
            device: self.rt.device,
            unmap_memory: self.rt.unmap_memory,
            destroy_buffer: self.rt.destroy_buffer,
            free_memory: self.rt.free_memory,
            flush_mem: self.rt.flush_mem,
            invalidate_mem: self.rt.invalidate_mem,
        })
    }

    /// Allocate a persistent host-visible/UMA GPU storage buffer holding `len` `u32` elements
    /// (zero-initialized). Rejects zero-sized allocations (`len == 0`) and arithmetic overflows.
    /// Drop order invariant: must be dropped before this backend.
    #[cfg(any(unix, windows))]
    pub fn alloc_buffer_u32(&self, len: usize) -> Result<VulkanBuffer> {
        let (byte_len, byte_len_u64) =
            checked_vulkan_buffer_bytes(len, std::mem::size_of::<u32>(), "alloc_buffer_u32")?;
        let raw = self.alloc_host_buffer(byte_len_u64)?;
        let flush_res = unsafe {
            std::ptr::write_bytes(raw.mapped.cast::<u8>(), 0, byte_len);
            self.flush_if_needed(&raw)
        };
        if let Err(err) = flush_res {
            self.free_host_buffer(raw);
            return Err(err);
        }
        Ok(VulkanBuffer {
            raw,
            logical_bytes: byte_len,
            device: self.rt.device,
            unmap_memory: self.rt.unmap_memory,
            destroy_buffer: self.rt.destroy_buffer,
            free_memory: self.rt.free_memory,
            flush_mem: self.rt.flush_mem,
            invalidate_mem: self.rt.invalidate_mem,
        })
    }

    /// Stub on unsupported targets.
    #[cfg(not(any(unix, windows)))]
    pub fn alloc_buffer_f32(&self, _len: usize) -> Result<VulkanBuffer> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Stub on unsupported targets.
    #[cfg(not(any(unix, windows)))]
    pub fn alloc_buffer_u32(&self, _len: usize) -> Result<VulkanBuffer> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Create a dedicated descriptor pool of `max_sets` pre-baked 4-SSBO descriptor sets
    /// for zero-overhead single-command-buffer decode execution.
    #[cfg(any(unix, windows))]
    pub fn create_single_cb_pool(&self, max_sets: usize) -> Result<VulkanSingleCbPool> {
        use std::ptr;
        use vk_ffi::*;
        ensure!(
            max_sets > 0 && max_sets <= 512,
            "invalid Single-CB pool size {max_sets}"
        );
        let pool_size = VkDescriptorPoolSize {
            r#type: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
            descriptorCount: (max_sets as u32) * 4,
        };
        let dp_ci = VkDescriptorPoolCreateInfo {
            sType: VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
            pNext: ptr::null(),
            flags: 0,
            maxSets: max_sets as u32,
            poolSizeCount: 1,
            pPoolSizes: &pool_size,
        };
        let mut pool: VkDescriptorPool = 0;
        unsafe {
            ensure!(
                (self.rt.create_desc_pool)(self.rt.device, &dp_ci, ptr::null(), &mut pool)
                    == VK_SUCCESS,
                "vkCreateDescriptorPool (Single-CB) failed"
            );
            let layouts = vec![self.rt.desc_set_layout; max_sets];
            let ai = VkDescriptorSetAllocateInfo {
                sType: VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
                pNext: ptr::null(),
                descriptorPool: pool,
                descriptorSetCount: max_sets as u32,
                pSetLayouts: layouts.as_ptr(),
            };
            let mut sets = vec![0u64; max_sets];
            if (self.rt.alloc_desc_sets)(self.rt.device, &ai, sets.as_mut_ptr()) != VK_SUCCESS {
                (self.rt.destroy_desc_pool)(self.rt.device, pool, ptr::null());
                bail!("vkAllocateDescriptorSets (Single-CB) failed");
            }
            Ok(VulkanSingleCbPool {
                device: self.rt.device,
                pool,
                sets,
                next_free: 0,
                destroy_desc_pool: self.rt.destroy_desc_pool,
                update_desc_sets: self.rt.update_desc_sets,
            })
        }
    }

    /// Stub on unsupported targets.
    #[cfg(not(any(unix, windows)))]
    pub fn create_single_cb_pool(&self, _max_sets: usize) -> Result<VulkanSingleCbPool> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Record and submit an entire sequence of GPU compute dispatches + pipeline barriers
    /// inside **ONE** `VkCommandBuffer` with **ONE** `vkQueueSubmit + vkWaitForFences`.
    /// Zero descriptor updates, zero host staging copies, zero intermediate fences.
    ///
    /// # Safety
    ///
    /// Every `VkDescriptorSet` (`desc_set`) and `VkBuffer` (`src`, `dst`) raw handle encoded
    /// in `ops` must originate from this [`VulkanComputeBackend`]'s `VkDevice`, remain live
    /// until `execute_single_cb` returns, and stay within allocated buffer byte bounds for
    /// all shader SSBO accesses and `CopyBuffer` ranges.
    #[cfg(any(unix, windows))]
    pub unsafe fn execute_single_cb(&self, ops: &[VulkanSingleCbOp]) -> Result<()> {
        use std::ptr;
        use vk_ffi::*;
        if ops.is_empty() {
            return Ok(());
        }
        for op in ops {
            match *op {
                VulkanSingleCbOp::Barrier => {}
                VulkanSingleCbOp::CopyBuffer {
                    src,
                    dst,
                    src_offset,
                    dst_offset,
                    size,
                } => {
                    ensure!(
                        size > 0,
                        "execute_single_cb CopyBuffer requires non-zero size"
                    );
                    ensure!(
                        src != 0 && dst != 0,
                        "execute_single_cb CopyBuffer requires non-null src and dst VkBuffer handles"
                    );
                    ensure!(
                        src_offset.checked_add(size).is_some()
                            && dst_offset.checked_add(size).is_some(),
                        "execute_single_cb CopyBuffer offset + size overflows u64"
                    );
                }
                VulkanSingleCbOp::Dispatch {
                    kind,
                    desc_set,
                    groups_x,
                    groups_y,
                    groups_z,
                    ..
                } => {
                    ensure!(
                        desc_set != 0,
                        "execute_single_cb Dispatch requires non-null VkDescriptorSet"
                    );
                    ensure!(
                        self.rt.pipelines.contains_key(&kind),
                        "missing Vulkan Single-CB pipeline for {kind:?}"
                    );
                    validate_workgroup_dispatch_counts(
                        "execute_single_cb",
                        [groups_x, groups_y, groups_z],
                        self.info.max_compute_workgroup_count,
                    )?;
                }
            }
        }
        let mut st = self.lock_healthy_dispatch()?;
        unsafe {
            let reset_res = (self.rt.reset_cmd)(st.cmd_buf, 0);
            ensure!(
                reset_res == VK_SUCCESS,
                "vkResetCommandBuffer (Single-CB) failed (VkResult={reset_res})"
            );
            let bi = VkCommandBufferBeginInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                pNext: ptr::null(),
                flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
                pInheritanceInfo: ptr::null(),
            };
            ensure!(
                (self.rt.begin_cmd)(st.cmd_buf, &bi) == VK_SUCCESS,
                "vkBeginCommandBuffer (Single-CB) failed"
            );
            let barrier = VkMemoryBarrier {
                sType: VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                pNext: ptr::null(),
                srcAccessMask: VK_ACCESS_SHADER_WRITE_BIT,
                dstAccessMask: VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT,
            };
            let mut last_pipe: VkPipeline = 0;
            let mut last_ds: VkDescriptorSet = 0;
            for op in ops {
                match *op {
                    VulkanSingleCbOp::Barrier => {
                        (self.rt.cmd_pipeline_barrier)(
                            st.cmd_buf,
                            VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                            VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                            0,
                            1,
                            &barrier,
                            0,
                            ptr::null(),
                            0,
                            ptr::null(),
                        );
                    }
                    VulkanSingleCbOp::CopyBuffer {
                        src,
                        dst,
                        src_offset,
                        dst_offset,
                        size,
                    } => {
                        let pre = VkMemoryBarrier {
                            sType: VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                            pNext: ptr::null(),
                            srcAccessMask: VK_ACCESS_SHADER_WRITE_BIT,
                            dstAccessMask: VK_ACCESS_TRANSFER_READ_BIT
                                | VK_ACCESS_TRANSFER_WRITE_BIT,
                        };
                        (self.rt.cmd_pipeline_barrier)(
                            st.cmd_buf,
                            VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                            VK_PIPELINE_STAGE_TRANSFER_BIT,
                            0,
                            1,
                            &pre,
                            0,
                            ptr::null(),
                            0,
                            ptr::null(),
                        );
                        let region = VkBufferCopy {
                            srcOffset: src_offset,
                            dstOffset: dst_offset,
                            size,
                        };
                        (self.rt.cmd_copy_buffer)(st.cmd_buf, src, dst, 1, &region);
                        let post = VkMemoryBarrier {
                            sType: VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                            pNext: ptr::null(),
                            srcAccessMask: VK_ACCESS_TRANSFER_WRITE_BIT,
                            dstAccessMask: VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT,
                        };
                        (self.rt.cmd_pipeline_barrier)(
                            st.cmd_buf,
                            VK_PIPELINE_STAGE_TRANSFER_BIT,
                            VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                            0,
                            1,
                            &post,
                            0,
                            ptr::null(),
                            0,
                            ptr::null(),
                        );
                    }
                    VulkanSingleCbOp::Dispatch {
                        kind,
                        desc_set,
                        pc,
                        groups_x,
                        groups_y,
                        groups_z,
                    } => {
                        let pipe = *self.rt.pipelines.get(&kind).ok_or_else(|| {
                            anyhow::anyhow!("missing Vulkan Single-CB pipeline for {kind:?}")
                        })?;
                        if pipe != last_pipe {
                            (self.rt.cmd_bind_pipeline)(
                                st.cmd_buf,
                                VK_PIPELINE_BIND_POINT_COMPUTE,
                                pipe,
                            );
                            last_pipe = pipe;
                        }
                        if desc_set != last_ds {
                            (self.rt.cmd_bind_desc_sets)(
                                st.cmd_buf,
                                VK_PIPELINE_BIND_POINT_COMPUTE,
                                self.rt.pipeline_layout,
                                0,
                                1,
                                &desc_set,
                                0,
                                ptr::null(),
                            );
                            last_ds = desc_set;
                        }
                        (self.rt.cmd_push_constants)(
                            st.cmd_buf,
                            self.rt.pipeline_layout,
                            VK_SHADER_STAGE_COMPUTE_BIT,
                            0,
                            24,
                            pc.as_ptr().cast(),
                        );
                        (self.rt.cmd_dispatch)(st.cmd_buf, groups_x, groups_y, groups_z);
                    }
                }
            }
            ensure!(
                (self.rt.end_cmd)(st.cmd_buf) == VK_SUCCESS,
                "vkEndCommandBuffer (Single-CB) failed"
            );
            self.submit_and_wait_locked(&mut st)?;
        }
        Ok(())
    }

    /// Stub on unsupported targets.
    ///
    /// # Safety
    ///
    /// Same contract as the `unix`/`windows` implementation: all raw `VkDescriptorSet` and
    /// `VkBuffer` handles in `ops` must belong to this backend's `VkDevice` and remain live.
    #[cfg(not(any(unix, windows)))]
    pub unsafe fn execute_single_cb(&self, _ops: &[VulkanSingleCbOp]) -> Result<()> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    #[cfg(any(unix, windows))]
    fn probe_native() -> VulkanProbeStatus {
        use std::ffi::c_void;
        use std::ptr;
        use vk_ffi::*;

        unsafe {
            let Some((lib_handle, get_inst_proc)) = open_vulkan_library() else {
                return VulkanProbeStatus::Unavailable(
                    "Vulkan loader (libvulkan / vulkan-1.dll) not installed on host".into(),
                );
            };
            let mut guard = VulkanInitGuard::new(lib_handle);

            macro_rules! load_probe_sym {
                ($inst:expr, $name:literal, $ty:ty) => {{
                    let p = get_inst_proc($inst, $name.as_ptr());
                    if p.is_null() {
                        return VulkanProbeStatus::Unavailable(format!(
                            "missing Vulkan symbol {:?}",
                            $name
                        ));
                    }
                    std::mem::transmute::<*const c_void, $ty>(p)
                }};
            }

            // Per Vulkan spec `VUID-vkGetInstanceProcAddr-instance-00677`, look up
            // `vkDestroyInstance` pre-instance via raw loader symbol lookup (`dlsym`) first
            // so Android `libvulkan.so` never rejects `VK_NULL_HANDLE` for an instance command.
            let pre_destroy_inst = {
                let raw = guard
                    .lib_handle
                    .as_ref()
                    .map_or(ptr::null(), |h| h.lookup_raw_symbol(c"vkDestroyInstance"));
                if !raw.is_null() {
                    raw
                } else {
                    get_inst_proc(ptr::null_mut(), c"vkDestroyInstance".as_ptr())
                }
            };
            if pre_destroy_inst.is_null() {
                return VulkanProbeStatus::Unavailable(
                    "missing Vulkan symbol \"vkDestroyInstance\" before vkCreateInstance".into(),
                );
            }
            guard.destroy_instance = Some(
                std::mem::transmute::<*const c_void, PfnDestroyInstance>(pre_destroy_inst),
            );
            let create_inst: PfnCreateInstance =
                load_probe_sym!(ptr::null_mut(), c"vkCreateInstance", PfnCreateInstance);

            let app_info = VkApplicationInfo {
                sType: VK_STRUCTURE_TYPE_APPLICATION_INFO,
                pNext: ptr::null(),
                pApplicationName: c"selfware-probe".as_ptr(),
                applicationVersion: 1,
                pEngineName: c"selfware".as_ptr(),
                engineVersion: 1,
                apiVersion: VK_API_VERSION_1_1,
            };
            let inst_ci = VkInstanceCreateInfo {
                sType: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
                pNext: ptr::null(),
                flags: 0,
                pApplicationInfo: &app_info,
                enabledLayerCount: 0,
                ppEnabledLayerNames: ptr::null(),
                enabledExtensionCount: 0,
                ppEnabledExtensionNames: ptr::null(),
            };
            let mut instance: VkInstance = ptr::null_mut();
            let res = create_inst(&inst_ci, ptr::null(), &mut instance);
            if res != VK_SUCCESS || instance.is_null() {
                return VulkanProbeStatus::Unavailable(format!(
                    "vkCreateInstance failed (VkResult={res})"
                ));
            }
            guard.instance = instance;

            let destroy_inst: PfnDestroyInstance =
                load_probe_sym!(instance, c"vkDestroyInstance", PfnDestroyInstance);
            guard.destroy_instance = Some(destroy_inst);
            let enum_phys: PfnEnumeratePhysicalDevices = load_probe_sym!(
                instance,
                c"vkEnumeratePhysicalDevices",
                PfnEnumeratePhysicalDevices
            );
            let get_props: PfnGetPhysicalDeviceProperties = load_probe_sym!(
                instance,
                c"vkGetPhysicalDeviceProperties",
                PfnGetPhysicalDeviceProperties
            );
            let get_mem_props: PfnGetPhysicalDeviceMemoryProperties = load_probe_sym!(
                instance,
                c"vkGetPhysicalDeviceMemoryProperties",
                PfnGetPhysicalDeviceMemoryProperties
            );
            let get_qf_props: PfnGetPhysicalDeviceQueueFamilyProperties = load_probe_sym!(
                instance,
                c"vkGetPhysicalDeviceQueueFamilyProperties",
                PfnGetPhysicalDeviceQueueFamilyProperties
            );
            let get_props2_raw: *const c_void =
                get_inst_proc(instance, c"vkGetPhysicalDeviceProperties2".as_ptr());
            let enum_dev_exts_raw: *const c_void =
                get_inst_proc(instance, c"vkEnumerateDeviceExtensionProperties".as_ptr());

            let mut count = 0u32;
            let _ = enum_phys(instance, &mut count, ptr::null_mut());
            let mut devices = Vec::new();
            if count > 0 {
                let mut phys = vec![ptr::null_mut(); count as usize];
                if enum_phys(instance, &mut count, phys.as_mut_ptr()) == VK_SUCCESS {
                    for (ord, &p) in phys.iter().take(count as usize).enumerate() {
                        if let Some((info, _, _)) = inspect_physical_device(
                            ord,
                            p,
                            get_props,
                            get_props2_raw,
                            enum_dev_exts_raw,
                            get_mem_props,
                            get_qf_props,
                        ) {
                            devices.push(info);
                        }
                    }
                }
            }

            // `guard` drops here, invoking `vkDestroyInstance` before unloading `lib_handle`.
            drop(guard);

            if devices.is_empty() {
                VulkanProbeStatus::Unavailable(
                    "Vulkan loader initialized with 0 compute GPUs".into(),
                )
            } else {
                VulkanProbeStatus::Available(devices)
            }
        }
    }
}

#[cfg(any(unix, windows))]
fn checked_vulkan_buffer_bytes(
    elem_count: usize,
    elem_size: usize,
    label: &str,
) -> Result<(usize, u64)> {
    ensure!(
        elem_count > 0 && elem_size > 0,
        "{label}: zero-sized Vulkan buffer allocation is not permitted (elem_count={elem_count}, elem_size={elem_size})"
    );
    let byte_len = elem_count.checked_mul(elem_size).ok_or_else(|| {
        anyhow::anyhow!("{label}: Vulkan buffer byte size overflow ({elem_count} * {elem_size})")
    })?;
    let byte_len_u64 = u64::try_from(byte_len).map_err(|_| {
        anyhow::anyhow!("{label}: Vulkan buffer byte size ({byte_len}) overflows u64")
    })?;
    Ok((byte_len, byte_len_u64))
}

#[cfg(any(unix, windows))]
fn select_compute_queue_family(qfs: &[vk_ffi::VkQueueFamilyProperties]) -> Result<u32> {
    ensure!(
        !qfs.is_empty(),
        "Vulkan physical device reported 0 queue families"
    );
    let idx = qfs
        .iter()
        .position(|q| q.queueCount > 0 && (q.queueFlags & vk_ffi::VK_QUEUE_COMPUTE_BIT) != 0)
        .ok_or_else(|| {
            anyhow::anyhow!("Vulkan physical device has no compute-capable queue family")
        })?;
    u32::try_from(idx)
        .map_err(|_| anyhow::anyhow!("Vulkan compute queue family index {idx} overflows u32"))
}

#[cfg(any(unix, windows))]
fn slice_as_bytes<T>(slice: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), std::mem::size_of_val(slice)) }
}

#[cfg(any(unix, windows))]
fn select_host_visible_memory_type(
    mem_props: &vk_ffi::VkPhysicalDeviceMemoryProperties,
    type_bits: u32,
) -> Option<(u32, bool)> {
    use vk_ffi::*;
    let count = (mem_props.memoryTypeCount as usize).min(32);
    // 1. Prefer zero-copy UMA: DEVICE_LOCAL | HOST_VISIBLE | HOST_COHERENT
    let ideal = VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT
        | VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT
        | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    for (i, mem_type) in mem_props.memoryTypes.iter().enumerate().take(count) {
        if (type_bits & (1u32 << i)) != 0 && (mem_type.propertyFlags & ideal) == ideal {
            return Some((i as u32, true));
        }
    }
    // 2. Fallback: HOST_VISIBLE | HOST_COHERENT
    let coherent = VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    for (i, mem_type) in mem_props.memoryTypes.iter().enumerate().take(count) {
        if (type_bits & (1u32 << i)) != 0 && (mem_type.propertyFlags & coherent) == coherent {
            return Some((i as u32, true));
        }
    }
    // 3. Fallback: any HOST_VISIBLE (manual flush/invalidate)
    for (i, mem_type) in mem_props.memoryTypes.iter().enumerate().take(count) {
        if (type_bits & (1u32 << i)) != 0
            && (mem_type.propertyFlags & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT) != 0
        {
            return Some((i as u32, false));
        }
    }
    None
}

#[cfg(any(unix, windows))]
#[allow(clippy::too_many_arguments)]
unsafe fn inspect_physical_device(
    ordinal: usize,
    phys: vk_ffi::VkPhysicalDevice,
    get_props: vk_ffi::PfnGetPhysicalDeviceProperties,
    get_props2_raw: *const std::ffi::c_void,
    enum_dev_exts_raw: *const std::ffi::c_void,
    get_mem_props: vk_ffi::PfnGetPhysicalDeviceMemoryProperties,
    get_qf_props: vk_ffi::PfnGetPhysicalDeviceQueueFamilyProperties,
) -> Option<(
    VulkanDeviceInfo,
    vk_ffi::VkPhysicalDeviceMemoryProperties,
    u64,
)> {
    use std::ptr;
    use vk_ffi::*;

    let mut props = std::mem::zeroed::<VkPhysicalDeviceProperties>();
    get_props(phys, &mut props);

    let api_maj = props.apiVersion >> 22;
    let api_min = (props.apiVersion >> 12) & 0x3FF;
    let api_patch = props.apiVersion & 0xFFF;

    let mut subgroup_size = 0u32;
    let mut supports_subgroup_arithmetic = false;
    if (api_maj, api_min) >= (1, 1) && !get_props2_raw.is_null() {
        let get_props2: PfnGetPhysicalDeviceProperties2 = std::mem::transmute(get_props2_raw);
        let mut sub_props = VkPhysicalDeviceSubgroupProperties {
            sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SUBGROUP_PROPERTIES,
            pNext: ptr::null_mut(),
            subgroupSize: 0,
            supportedStages: 0,
            supportedOperations: 0,
            quadOperationsInAllStages: 0,
        };
        let mut props2 = VkPhysicalDeviceProperties2 {
            sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
            pNext: (&mut sub_props as *mut VkPhysicalDeviceSubgroupProperties).cast(),
            properties: props,
        };
        get_props2(phys, &mut props2);
        subgroup_size = sub_props.subgroupSize;
        supports_subgroup_arithmetic =
            (sub_props.supportedOperations & VK_SUBGROUP_FEATURE_ARITHMETIC_BIT) != 0
                && (sub_props.supportedStages & VK_SHADER_STAGE_COMPUTE_BIT) != 0;
    }

    let mut qf_count = 0u32;
    get_qf_props(phys, &mut qf_count, ptr::null_mut());
    if qf_count == 0 {
        return None;
    }
    let mut qfs = vec![std::mem::zeroed::<VkQueueFamilyProperties>(); qf_count as usize];
    get_qf_props(phys, &mut qf_count, qfs.as_mut_ptr());
    qfs.truncate(qf_count as usize);
    let compute_qf = select_compute_queue_family(&qfs).ok()?;

    let mut mem_props = std::mem::zeroed::<VkPhysicalDeviceMemoryProperties>();
    get_mem_props(phys, &mut mem_props);

    let uma_flags = VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT | VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT;
    let unified_memory = (0..(mem_props.memoryTypeCount as usize).min(32))
        .any(|i| (mem_props.memoryTypes[i].propertyFlags & uma_flags) == uma_flags);
    let device_local_memory_bytes = (0..(mem_props.memoryHeapCount as usize).min(16))
        .filter(|&i| (mem_props.memoryHeaps[i].flags & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT) != 0)
        .map(|i| mem_props.memoryHeaps[i].size)
        .max()
        .unwrap_or(0);

    let name = c_char_buf_to_string(&props.deviceName);
    let vendor_family = VulkanVendorFamily::classify(props.vendorID, &name);

    let mut supports_int8_dot_product = false;
    let mut supports_cooperative_matrix = false;
    if !enum_dev_exts_raw.is_null() {
        let enum_exts: PfnEnumerateDeviceExtensionProperties =
            std::mem::transmute(enum_dev_exts_raw);
        let mut ext_count = 0u32;
        if enum_exts(phys, ptr::null(), &mut ext_count, ptr::null_mut()) == VK_SUCCESS
            && ext_count > 0
        {
            let cap = (ext_count as usize).min(1024);
            let mut exts = vec![std::mem::zeroed::<VkExtensionProperties>(); cap];
            let mut actual = cap as u32;
            if enum_exts(phys, ptr::null(), &mut actual, exts.as_mut_ptr()) == VK_SUCCESS {
                for ext in exts.iter().take(actual as usize) {
                    let ename = c_char_buf_to_string(&ext.extensionName);
                    if ename == "VK_KHR_shader_integer_dot_product" {
                        supports_int8_dot_product = true;
                    } else if ename == "VK_KHR_cooperative_matrix" {
                        supports_cooperative_matrix = true;
                    }
                }
            }
        }
    }

    let info = VulkanDeviceInfo {
        ordinal,
        name,
        vendor_id: props.vendorID,
        device_id: props.deviceID,
        vendor_family,
        api_version: (api_maj, api_min, api_patch),
        device_type: props.deviceType,
        unified_memory,
        device_local_memory_bytes,
        subgroup_size,
        supports_subgroup_arithmetic,
        max_storage_buffer_range: props.limits.maxStorageBufferRange,
        max_compute_workgroup_invocations: props.limits.maxComputeWorkGroupInvocations,
        max_compute_workgroup_count: props.limits.maxComputeWorkGroupCount,
        max_compute_shared_memory_size: props.limits.maxComputeSharedMemorySize,
        compute_queue_family: compute_qf,
        supports_int8_dot_product,
        supports_cooperative_matrix,
    };
    Some((info, mem_props, props.limits.nonCoherentAtomSize))
}

#[cfg(any(unix, windows))]
#[allow(clippy::too_many_arguments)]
unsafe fn alloc_host_buffer_raw(
    device: vk_ffi::VkDevice,
    mem_props: &vk_ffi::VkPhysicalDeviceMemoryProperties,
    non_coherent_atom: u64,
    max_storage_buffer_range: u32,
    create_buffer: vk_ffi::PfnCreateBuffer,
    destroy_buffer: vk_ffi::PfnDestroyBuffer,
    get_buf_mem_reqs: vk_ffi::PfnGetBufferMemoryRequirements,
    allocate_memory: vk_ffi::PfnAllocateMemory,
    free_memory: vk_ffi::PfnFreeMemory,
    bind_buffer_memory: vk_ffi::PfnBindBufferMemory,
    map_memory: vk_ffi::PfnMapMemory,
    size_bytes: u64,
) -> Result<VulkanStorageBuffer> {
    use std::ptr;
    use vk_ffi::*;

    ensure!(size_bytes > 0, "alloc_host_buffer requires size_bytes > 0");
    let padded = size_bytes
        .max(4)
        .checked_add(3)
        .map(|v| v & !3)
        .ok_or_else(|| anyhow::anyhow!("Vulkan storage buffer padded size overflows u64"))?;
    if max_storage_buffer_range > 0 {
        let max_range = u64::from(max_storage_buffer_range);
        ensure!(
            padded <= max_range,
            "Vulkan storage buffer ({padded} B) exceeds device maxStorageBufferRange ({max_range} B)"
        );
    }
    let bci = VkBufferCreateInfo {
        sType: VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO,
        pNext: ptr::null(),
        flags: 0,
        size: padded,
        usage: VK_BUFFER_USAGE_STORAGE_BUFFER_BIT
            | VK_BUFFER_USAGE_TRANSFER_SRC_BIT
            | VK_BUFFER_USAGE_TRANSFER_DST_BIT,
        sharingMode: 0,
        queueFamilyIndexCount: 0,
        pQueueFamilyIndices: ptr::null(),
    };
    let mut buffer: VkBuffer = 0;
    ensure!(
        create_buffer(device, &bci, ptr::null(), &mut buffer) == VK_SUCCESS && buffer != 0,
        "vkCreateBuffer failed"
    );
    let mut reqs = std::mem::zeroed::<VkMemoryRequirements>();
    get_buf_mem_reqs(device, buffer, &mut reqs);
    if reqs.size == 0 {
        destroy_buffer(device, buffer, ptr::null());
        bail!("vkGetBufferMemoryRequirements returned zero allocation size");
    }

    let (mem_type_idx, coherent) = select_host_visible_memory_type(mem_props, reqs.memoryTypeBits)
        .ok_or_else(|| {
            destroy_buffer(device, buffer, ptr::null());
            anyhow::anyhow!("no HOST_VISIBLE Vulkan memory type available")
        })?;

    let alloc_size = if coherent {
        reqs.size
    } else {
        let atom = non_coherent_atom.max(1);
        match reqs
            .size
            .checked_add(atom - 1)
            .and_then(|v| (v / atom).checked_mul(atom))
        {
            Some(rounded) => rounded,
            None => {
                destroy_buffer(device, buffer, ptr::null());
                bail!("Vulkan non-coherent allocation size overflows u64");
            }
        }
    };
    let mai = VkMemoryAllocateInfo {
        sType: VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
        pNext: ptr::null(),
        allocationSize: alloc_size,
        memoryTypeIndex: mem_type_idx,
    };
    let mut memory: VkDeviceMemory = 0;
    if allocate_memory(device, &mai, ptr::null(), &mut memory) != VK_SUCCESS || memory == 0 {
        destroy_buffer(device, buffer, ptr::null());
        bail!("vkAllocateMemory failed ({alloc_size} B)");
    }
    if bind_buffer_memory(device, buffer, memory, 0) != VK_SUCCESS {
        free_memory(device, memory, ptr::null());
        destroy_buffer(device, buffer, ptr::null());
        bail!("vkBindBufferMemory failed");
    }
    let mut mapped: *mut std::ffi::c_void = ptr::null_mut();
    if map_memory(device, memory, 0, VK_WHOLE_SIZE, 0, &mut mapped) != VK_SUCCESS
        || mapped.is_null()
    {
        free_memory(device, memory, ptr::null());
        destroy_buffer(device, buffer, ptr::null());
        bail!("vkMapMemory failed");
    }
    Ok(VulkanStorageBuffer {
        buffer,
        gen_id: next_buf_gen_id(),
        memory,
        mapped,
        // Track the actual `VkBuffer` logical capacity (`padded`), NOT the page-rounded
        // `VkDeviceMemory` `alloc_size`: drivers like PowerVR round `reqs.size` up to 4 KiB
        // while still clamping robust SSBO writes at `VkBufferCreateInfo.size` (`padded`).
        size_bytes: padded,
        coherent,
    })
}

/// Deterministic canonical smoke-vector receipt verifying known CPU (and live
/// Vulkan when a hardware Vulkan 1.1+ compute GPU is present) greedy token IDs
/// and decoded content over a fixed `Q8_0` + `Q4_0` 2-step projection graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalSmokeVectorReport {
    /// Greedy token IDs selected at step 0 and step 1 (`[3, 1]`).
    pub token_ids: Vec<u32>,
    /// Decoded content string assembled from the canonical smoke vocabulary (`"391"`).
    pub content: String,
    /// `true` when a live hardware Vulkan 1.1+ device also executed the exact same
    /// `Q8_0` / `Q4_0` projection graph and matched CPU token IDs bit-for-bit.
    pub vulkan_live_matched: bool,
}

/// Execute the canonical deterministic CPU/Vulkan `Q8_0` + `Q4_0` 2-step greedy
/// smoke vector and assert exact expected token IDs (`[3, 1]`) and content (`"391"`).
pub fn verify_canonical_cpu_vulkan_smoke_vector() -> Result<CanonicalSmokeVectorReport> {
    use super::k_quants::{row_byte_size, vec_dot_row_f32};
    use super::quant_kernels::{quantize_q4_0_block, quantize_q8_0_block, CpuIsa};

    const VOCAB: [&str; 4] = ["<pad>", "1", "0", "39"];
    const COLS: usize = 64;
    const ROWS: usize = 4;

    // Step 0 (`Q8_0` projection): row 3 ("39") strictly dominates activation `x0`.
    let x0: Vec<f32> = (0..COLS)
        .map(|i| ((i % 7) as f32 - 3.0) * 0.25 + 0.125)
        .collect();
    let mut w_q8 = Vec::with_capacity(ROWS * 2 * 34);
    for r in 0..ROWS {
        let gain = match r {
            3 => 1.75f32,
            1 => 0.35,
            2 => -0.50,
            _ => -1.10,
        };
        for b in 0..(COLS / 32) {
            let mut src = [0.0f32; 32];
            for k in 0..32 {
                src[k] = x0[b * 32 + k] * gain;
            }
            w_q8.extend_from_slice(&quantize_q8_0_block(&src));
        }
    }

    // Step 1 (`Q4_0` projection): row 1 ("1") strictly dominates activation `x1`.
    let x1: Vec<f32> = (0..COLS)
        .map(|i| (3.5 - (i % 8) as f32) * 0.20 + 0.10)
        .collect();
    let mut w_q4 = Vec::with_capacity(ROWS * 2 * 18);
    for r in 0..ROWS {
        let gain = match r {
            1 => 1.85f32,
            3 => 0.25,
            0 => -0.60,
            _ => -1.25,
        };
        for b in 0..(COLS / 32) {
            let mut src = [0.0f32; 32];
            for k in 0..32 {
                src[k] = x1[b * 32 + k] * gain;
            }
            w_q4.extend_from_slice(&quantize_q4_0_block(&src));
        }
    }

    let q8_rb = row_byte_size(GgmlType::Q8_0, COLS)?;
    let q4_rb = row_byte_size(GgmlType::Q4_0, COLS)?;
    let mut cpu_logits_0 = [0.0f32; ROWS];
    let mut cpu_logits_1 = [0.0f32; ROWS];
    for r in 0..ROWS {
        cpu_logits_0[r] = vec_dot_row_f32(
            GgmlType::Q8_0,
            &w_q8[r * q8_rb..(r + 1) * q8_rb],
            &x0,
            CpuIsa::Scalar,
        )?;
        cpu_logits_1[r] = vec_dot_row_f32(
            GgmlType::Q4_0,
            &w_q4[r * q4_rb..(r + 1) * q4_rb],
            &x1,
            CpuIsa::Scalar,
        )?;
    }

    let argmax = |logits: &[f32]| -> Result<u32> {
        ensure!(!logits.is_empty() && logits.iter().all(|v| v.is_finite()));
        let (best_idx, _) = logits
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .expect("non-empty logits");
        Ok(best_idx as u32)
    };

    let tok0 = argmax(&cpu_logits_0)?;
    let tok1 = argmax(&cpu_logits_1)?;
    ensure!(
        [tok0, tok1] == [3, 1],
        "CPU canonical smoke vector drifted: expected token_ids=[3, 1], got [{tok0}, {tok1}]"
    );

    let mut vulkan_live_matched = false;
    #[cfg(any(unix, windows))]
    if let Ok(vk) = VulkanComputeBackend::try_new() {
        let can_q8 = vk
            .device_info()
            .supports_qtype_without_quirk(GgmlType::Q8_0);
        let can_q4 = vk
            .device_info()
            .supports_qtype_without_quirk(GgmlType::Q4_0);
        if can_q8 && can_q4 {
            let reg_q8 = vk.upload_weight_region(&w_q8)?;
            let reg_q4 = vk.upload_weight_region(&w_q4)?;
            let mut vk_logits_0 = [0.0f32; ROWS];
            let mut vk_logits_1 = [0.0f32; ROWS];
            vk.matvec_quant_at_offset(
                GgmlType::Q8_0,
                &reg_q8,
                0,
                ROWS,
                COLS,
                &x0,
                &mut vk_logits_0,
            )?;
            vk.matvec_quant_at_offset(
                GgmlType::Q4_0,
                &reg_q4,
                0,
                ROWS,
                COLS,
                &x1,
                &mut vk_logits_1,
            )?;
            let vk_tok0 = argmax(&vk_logits_0)?;
            let vk_tok1 = argmax(&vk_logits_1)?;
            ensure!(
                [vk_tok0, vk_tok1] == [tok0, tok1],
                "Vulkan canonical smoke vector token mismatch: vk=[{vk_tok0}, {vk_tok1}] vs cpu=[{tok0}, {tok1}]"
            );
            vulkan_live_matched = true;
        }
    }

    let content = format!("{}{}", VOCAB[tok0 as usize], VOCAB[tok1 as usize]);
    ensure!(
        content == "391",
        "canonical smoke vector content mismatch: expected `391`, got `{content}`"
    );

    Ok(CanonicalSmokeVectorReport {
        token_ids: vec![tok0, tok1],
        content,
        vulkan_live_matched,
    })
}

/// Verify numeric parity between all unguarded live Vulkan SPIR-V compute kernels (`SiluMulF32`,
/// `RmsNormF32`, `F32`, `Q8_0`, `Q4_0`, `Q4_K`, `Q5_K`, `Q6_K`, `IQ4_XS`, `IQ3_S`,
/// multi-token `B=4`, batched `matvec_quant_batch`, and `fused_swiglu_ffn`) and the
/// exact CPU reference implementation.
#[cfg(any(unix, windows))]
pub fn verify_vulkan_backend_cpu_parity(vk: &VulkanComputeBackend) -> Result<()> {
    verify_vulkan_backend_cpu_parity_detailed(vk).map(|_| ())
}

/// Detailed live numeric parity check returning the exact number of verified kernels and
/// any driver-guarded quantized formats (AGENTS.md Rule 3: never count guarded formats green).
#[cfg(any(unix, windows))]
pub fn verify_vulkan_backend_cpu_parity_detailed(
    vk: &VulkanComputeBackend,
) -> Result<VulkanParityReport> {
    use super::k_quants::{
        row_byte_size, vec_dot_row_f32, BYTES_IQ3_S, BYTES_IQ4_XS, BYTES_Q4_K, BYTES_Q5_K,
    };
    use super::quant_kernels::{
        f32_to_f16, quantize_q4_0_block, quantize_q8_0_block, CpuIsa, BYTES_Q6_K,
    };

    // 1. SiluMulF32 & RmsNormF32
    let gate = vec![0.5f32, -1.0, 2.0, 0.0, -0.35, 1.75, -2.5, 0.125];
    let up = vec![2.0f32, 3.0, -1.5, 4.0, 1.25, -0.5, 0.75, -2.0];
    let mut out = vec![0.0f32; gate.len()];
    vk.silu_mul_f32(&gate, &up, &mut out)?;
    for i in 0..gate.len() {
        let expected = (gate[i] / (1.0 + (-gate[i]).exp())) * up[i];
        ensure!(
            out[i].is_finite() && (out[i] - expected).abs() < 1e-4,
            "Vulkan silu_mul_f32 mismatch at {i}: got={} expected={expected}",
            out[i]
        );
    }
    let mut y_rms = vec![0.0f32; gate.len()];
    vk.rmsnorm_f32(&gate, &up, 1e-5, &mut y_rms)?;
    let inv_rms =
        1.0 / (gate.iter().map(|v| v * v).sum::<f32>() / (gate.len() as f32) + 1e-5).sqrt();
    for i in 0..gate.len() {
        let expected = gate[i] * inv_rms * up[i];
        ensure!(
            y_rms[i].is_finite() && (y_rms[i] - expected).abs() < 1e-4,
            "Vulkan rmsnorm_f32 mismatch at {i}: got={} expected={expected}",
            y_rms[i]
        );
    }

    // 2. Pack all 8 matvec formats into ONE persistent VulkanWeightRegion and test B=1 & B=5 (T=4 + tail)!
    let rows = 5usize;
    let cols = 512usize; // 2 super-blocks (16 sub-blocks) -> exercises multi-subblock workgroup reduction
    let batch = 5usize;
    let x_batch: Vec<f32> = (0..batch * cols)
        .map(|i| (((i * 29 + 7) % 31) as f32 - 15.0) * 0.0625)
        .collect();

    let mut slab = vec![0xAAu8; 64]; // non-zero prefix to test non-zero weight offsets
    let mut layouts: Vec<(GgmlType, usize, Vec<u8>)> = Vec::new();

    // Helper pushing aligned matrix bytes into slab
    let mut push_mat = |qtype: GgmlType, bytes: Vec<u8>| {
        while !slab.len().is_multiple_of(32) {
            slab.push(0);
        }
        let off = slab.len();
        slab.extend_from_slice(&bytes);
        layouts.push((qtype, off, bytes));
    };

    // F32
    {
        let mut w = Vec::with_capacity(rows * cols * 4);
        for r in 0..rows {
            for c in 0..cols {
                let v = (((r * 19 + c * 11) % 23) as f32 - 11.0) * 0.07;
                w.extend_from_slice(&v.to_le_bytes());
            }
        }
        push_mat(GgmlType::F32, w);
    }
    // Q8_0
    {
        let mut w = Vec::new();
        for r in 0..rows {
            for blk in 0..(cols / 32) {
                let vals: [f32; 32] = core::array::from_fn(|i| {
                    let c = blk * 32 + i;
                    (((r * 13 + c * 5) % 29) as f32 - 14.0) * 0.08
                });
                w.extend_from_slice(&quantize_q8_0_block(&vals));
            }
        }
        push_mat(GgmlType::Q8_0, w);
    }
    // Q4_0
    {
        let mut w = Vec::new();
        for r in 0..rows {
            for blk in 0..(cols / 32) {
                let vals: [f32; 32] = core::array::from_fn(|i| {
                    let c = blk * 32 + i;
                    (((r * 17 + c * 3) % 25) as f32 - 12.0) * 0.09
                });
                w.extend_from_slice(&quantize_q4_0_block(&vals));
            }
        }
        push_mat(GgmlType::Q4_0, w);
    }
    // Q4_K (144 B / 256)
    {
        let mut w = Vec::new();
        for r in 0..rows {
            for b in 0..(cols / 256) {
                let mut blk = [0u8; BYTES_Q4_K];
                blk[0..2].copy_from_slice(&f32_to_f16(0.03 + 0.01 * (r as f32)).to_le_bytes());
                blk[2..4].copy_from_slice(&f32_to_f16(0.02 + 0.005 * (b as f32)).to_le_bytes());
                for (i, slot) in blk[4..16].iter_mut().enumerate() {
                    *slot = ((r * 37 + b * 17 + i * 29 + 5) & 0xFF) as u8;
                }
                for (i, slot) in blk[16..144].iter_mut().enumerate() {
                    *slot = ((r * 53 + b * 31 + i * 13 + 7) & 0xFF) as u8;
                }
                w.extend_from_slice(&blk);
            }
        }
        push_mat(GgmlType::Q4K, w);
    }
    // Q5_K (176 B / 256)
    {
        let mut w = Vec::new();
        for r in 0..rows {
            for b in 0..(cols / 256) {
                let mut blk = [0u8; BYTES_Q5_K];
                blk[0..2].copy_from_slice(&f32_to_f16(0.025 + 0.008 * (r as f32)).to_le_bytes());
                blk[2..4].copy_from_slice(&f32_to_f16(0.015 + 0.004 * (b as f32)).to_le_bytes());
                for (i, slot) in blk[4..176].iter_mut().enumerate() {
                    *slot = ((r * 41 + b * 23 + i * 19 + 11) & 0xFF) as u8;
                }
                w.extend_from_slice(&blk);
            }
        }
        push_mat(GgmlType::Q5K, w);
    }
    // Q6_K (210 B / 256)
    {
        let mut w = Vec::new();
        for r in 0..rows {
            for b in 0..(cols / 256) {
                let mut blk = [0u8; BYTES_Q6_K];
                for (i, slot) in blk[0..208].iter_mut().enumerate() {
                    *slot = ((r * 43 + b * 19 + i * 17 + 3) & 0xFF) as u8;
                }
                blk[208..210]
                    .copy_from_slice(&f32_to_f16(0.012 + 0.003 * (r as f32)).to_le_bytes());
                w.extend_from_slice(&blk);
            }
        }
        push_mat(GgmlType::Q6K, w);
    }
    // IQ4_XS (136 B / 256)
    {
        let mut w = Vec::new();
        for r in 0..rows {
            for b in 0..(cols / 256) {
                let mut blk = [0u8; BYTES_IQ4_XS];
                blk[0..2].copy_from_slice(&f32_to_f16(0.006 + 0.002 * (r as f32)).to_le_bytes());
                for (i, slot) in blk[2..136].iter_mut().enumerate() {
                    *slot = ((r * 29 + b * 47 + i * 11 + 13) & 0xFF) as u8;
                }
                w.extend_from_slice(&blk);
            }
        }
        push_mat(GgmlType::Iq4Xs, w);
    }
    // IQ3_S (110 B / 256)
    {
        let mut w = Vec::new();
        for r in 0..rows {
            for b in 0..(cols / 256) {
                let mut blk = [0u8; BYTES_IQ3_S];
                blk[0..2].copy_from_slice(&f32_to_f16(0.008 + 0.002 * (r as f32)).to_le_bytes());
                for (i, slot) in blk[2..110].iter_mut().enumerate() {
                    *slot = ((r * 61 + b * 13 + i * 7 + 19) & 0xFF) as u8;
                }
                w.extend_from_slice(&blk);
            }
        }
        push_mat(GgmlType::Iq3S, w);
    }

    let region = vk.upload_weight_region(&slab)?;
    let mut verified_matvec_formats = 0usize;
    let mut guarded_qtypes: Vec<String> = Vec::new();
    for (qtype, off, raw_w) in &layouts {
        if !vk.supports_qtype_for_device(*qtype) {
            guarded_qtypes.push(qtype.name().to_string());
            continue;
        }
        let row_bytes = row_byte_size(*qtype, cols)?;
        let byte_len = row_bytes * rows;
        ensure!(
            region.can_resolve_slice(*qtype, *off, byte_len),
            "region should resolve {}",
            qtype.name()
        );
        // Single-token B=1 (T=1 decode shader) exact parity check against CPU scalar reference
        let mut gpu_out_t1 = vec![0.0f32; rows];
        vk.matvec_quant_multi_token(
            *qtype,
            &region,
            *off,
            rows,
            cols,
            1,
            &x_batch[..cols],
            &mut gpu_out_t1,
        )?;
        for r in 0..rows {
            let w_row = &raw_w[r * row_bytes..(r + 1) * row_bytes];
            let exp = vec_dot_row_f32(*qtype, w_row, &x_batch[..cols], CpuIsa::Scalar)?;
            let got = gpu_out_t1[r];
            let tol = 1e-3f32.max(exp.abs() * 1e-3);
            ensure!(
                (got - exp).abs() <= tol,
                "Vulkan {} T=1 mismatch (row={r}): got={got} ref={exp} tol={tol}",
                qtype.name()
            );
        }
        // Multi-token B=5 (T=4 weight-reuse prefill shader + 1-token tail) parity check
        let mut gpu_out = vec![0.0f32; batch * rows];
        vk.matvec_quant_multi_token(
            *qtype,
            &region,
            *off,
            rows,
            cols,
            batch,
            &x_batch,
            &mut gpu_out,
        )?;
        for t in 0..batch {
            let x_t = &x_batch[t * cols..(t + 1) * cols];
            for r in 0..rows {
                let w_row = &raw_w[r * row_bytes..(r + 1) * row_bytes];
                let exp = vec_dot_row_f32(*qtype, w_row, x_t, CpuIsa::Scalar)?;
                let got = gpu_out[t * rows + r];
                let tol = 1e-3f32.max(exp.abs() * 1e-3);
                ensure!(
                    (got - exp).abs() <= tol,
                    "Vulkan {} T=4 mismatch (tok={t}, row={r}): got={got} ref={exp} tol={tol}",
                    qtype.name()
                );
            }
        }
        verified_matvec_formats += 1;
    }

    // 3. Single-submit batched matvec_quant_batch + fused_swiglu_ffn parity
    //    Use Q4_K + IQ4_XS on unguarded GPUs; fall back to two unguarded F32 batch jobs
    //    when quantized formats are guarded off Vulkan on a driver-quirk GPU (e.g. Adreno 840 <= 1.4.295).
    let mut b_out0 = vec![0.0f32; rows];
    let mut b_out1 = vec![0.0f32; rows];
    let use_quant_batch = vk.supports_qtype_for_device(GgmlType::Q4K)
        && vk.supports_qtype_for_device(GgmlType::Iq4Xs);
    let (qt0, off0, raw0) = if use_quant_batch {
        &layouts[3] // Q4_K
    } else {
        &layouts[0] // F32
    };
    let (qt1, off1, raw1) = if use_quant_batch {
        &layouts[6] // IQ4_XS
    } else {
        &layouts[0] // F32
    };
    let x0 = &x_batch[..cols];
    {
        let mut jobs = [
            VulkanMatvecJob {
                qtype: *qt0,
                byte_offset: *off0,
                out_rows: rows,
                in_cols: cols,
                x: x0,
                out: &mut b_out0,
            },
            VulkanMatvecJob {
                qtype: *qt1,
                byte_offset: *off1,
                out_rows: rows,
                in_cols: cols,
                x: x0,
                out: &mut b_out1,
            },
        ];
        vk.matvec_quant_batch(&region, &mut jobs)?;
    }
    let rb0 = row_byte_size(*qt0, cols)?;
    let rb1 = row_byte_size(*qt1, cols)?;
    for r in 0..rows {
        let exp0 = vec_dot_row_f32(*qt0, &raw0[r * rb0..(r + 1) * rb0], x0, CpuIsa::Scalar)?;
        let exp1 = vec_dot_row_f32(*qt1, &raw1[r * rb1..(r + 1) * rb1], x0, CpuIsa::Scalar)?;
        let t0 = 1e-3f32.max(exp0.abs() * 1e-3);
        let t1 = 1e-3f32.max(exp1.abs() * 1e-3);
        ensure!(
            (b_out0[r] - exp0).abs() <= t0,
            "batch {} mismatch at {r}",
            qt0.name()
        );
        ensure!(
            (b_out1[r] - exp1).abs() <= t1,
            "batch {} mismatch at {r}",
            qt1.name()
        );
    }

    // 4. Fused single-submit SwiGLU FFN parity (`gate + up -> barrier -> silu_mul -> barrier -> down`)
    //    Use 256-dim F32 weights for gate/up/down (`rows=256, cols=256`) at B=5 tokens (T=4 + tail).
    let ffn_dim = 256usize;
    let ffn_batch = 5usize;
    let mut ffn_slab = Vec::new();
    let mut make_f32_mat = |seed: usize| -> (usize, Vec<u8>) {
        let off = ffn_slab.len();
        let mut bytes = Vec::with_capacity(ffn_dim * ffn_dim * 4);
        for r in 0..ffn_dim {
            for c in 0..ffn_dim {
                let v = ((((r * 17 + c * 13 + seed) % 19) as f32) - 9.0) * 0.02;
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        ffn_slab.extend_from_slice(&bytes);
        (off, bytes)
    };
    let (g_off, g_raw) = make_f32_mat(1);
    let (u_off, u_raw) = make_f32_mat(7);
    let (d_off, d_raw) = make_f32_mat(13);
    let ffn_region = vk.upload_weight_region(&ffn_slab)?;
    let ffn_x: Vec<f32> = (0..ffn_batch * ffn_dim)
        .map(|i| (((i * 23 + 3) % 17) as f32 - 8.0) * 0.05)
        .collect();
    let mut ffn_gpu_out = vec![0.0f32; ffn_batch * ffn_dim];
    vk.fused_swiglu_ffn(
        &ffn_region,
        ffn_batch,
        &ffn_x,
        (GgmlType::F32, g_off, ffn_dim, ffn_dim),
        (GgmlType::F32, u_off, ffn_dim, ffn_dim),
        (GgmlType::F32, d_off, ffn_dim, ffn_dim),
        &mut ffn_gpu_out,
    )?;
    let ffn_rb = ffn_dim * 4;
    for t in 0..ffn_batch {
        let xt = &ffn_x[t * ffn_dim..(t + 1) * ffn_dim];
        let mut act_ref = vec![0.0f32; ffn_dim];
        for i in 0..ffn_dim {
            let g_v = vec_dot_row_f32(
                GgmlType::F32,
                &g_raw[i * ffn_rb..(i + 1) * ffn_rb],
                xt,
                CpuIsa::Scalar,
            )?;
            let u_v = vec_dot_row_f32(
                GgmlType::F32,
                &u_raw[i * ffn_rb..(i + 1) * ffn_rb],
                xt,
                CpuIsa::Scalar,
            )?;
            act_ref[i] = (g_v / (1.0 + (-g_v).exp())) * u_v;
        }
        for r in 0..ffn_dim {
            let exp = vec_dot_row_f32(
                GgmlType::F32,
                &d_raw[r * ffn_rb..(r + 1) * ffn_rb],
                &act_ref,
                CpuIsa::Scalar,
            )?;
            let got = ffn_gpu_out[t * ffn_dim + r];
            let tol = 1e-3f32.max(exp.abs() * 1e-2);
            ensure!(
                (got - exp).abs() <= tol,
                "Vulkan fused_swiglu_ffn mismatch (tok={t}, row={r}): got={got} ref={exp}"
            );
        }
    }

    Ok(VulkanParityReport {
        kernels_verified: 2 + verified_matvec_formats,
        guarded_qtypes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_emitted_spirv_shaders_pass_structural_validation() {
        assert_eq!(VulkanKernelKind::ALL.len(), 32);
        let spirv_val_bin = std::env::var("SPIRV_VAL")
            .ok()
            .filter(|p| !p.is_empty() && std::path::Path::new(p).is_file());
        for use_subgroups in [false, true] {
            for kind in VulkanKernelKind::ALL {
                let words = kind.emit_spirv_with_subgroups(use_subgroups);
                let summary = spirv::validate_spirv_binary(&words).unwrap_or_else(|e| {
                    panic!(
                        "SPIR-V validation failed for {kind:?} (use_subgroups={use_subgroups}): {e}"
                    )
                });
                assert_eq!(summary.entry_points, 1, "{kind:?} entry points");
                assert_eq!(summary.functions, 1, "{kind:?} functions");
                assert!(
                    summary.instruction_count >= 25,
                    "{kind:?} too few instructions: {}",
                    summary.instruction_count
                );
                // Permanently forbid OpBitFieldSExtract (opcode 202 / 0xCA) to prevent
                // Qualcomm Adreno 840 `qglc` miscompiles on Q8_0 / Q6_K.
                let mut idx = 5usize;
                while idx < words.len() {
                    let word0 = words[idx];
                    let wc = (word0 >> 16) as usize;
                    let opcode = word0 & 0xFFFF;
                    assert_ne!(
                        opcode, 202,
                        "{kind:?} (use_subgroups={use_subgroups}) must not emit OpBitFieldSExtract"
                    );
                    assert!(wc >= 1, "invalid SPIR-V word count at {idx}");
                    idx += wc;
                }
                if let Some(ref bin) = spirv_val_bin {
                    let spv_path = std::env::temp_dir()
                        .join(format!("selfware_{kind:?}_sg{use_subgroups}.spv"));
                    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
                    std::fs::write(&spv_path, &bytes).expect("write temp spv");
                    let out = std::process::Command::new(bin)
                        .args(["--target-env", "vulkan1.1"])
                        .arg(&spv_path)
                        .output()
                        .expect("run spirv-val");
                    let _ = std::fs::remove_file(&spv_path);
                    assert!(
                        out.status.success(),
                        "Khronos spirv-val failed for {kind:?} (use_subgroups={use_subgroups}):\nstdout: {}\nstderr: {}",
                        String::from_utf8_lossy(&out.stdout),
                        String::from_utf8_lossy(&out.stderr)
                    );
                }
            }
        }
        for qtype in [
            GgmlType::F32,
            GgmlType::Q8_0,
            GgmlType::Q4_0,
            GgmlType::Q4K,
            GgmlType::Q5K,
            GgmlType::Q6K,
            GgmlType::Iq4Xs,
            GgmlType::Iq3S,
        ] {
            assert!(
                VulkanComputeBackend::supports_qtype(qtype),
                "Vulkan should support {}",
                qtype.name()
            );
            assert!(
                VulkanKernelKind::matvec_t4_for_ggml(qtype).is_some(),
                "Vulkan should provide T=4 prefill kernel for {}",
                qtype.name()
            );
        }
    }

    #[test]
    fn vendor_family_and_software_rasterizer_policy_are_honest() {
        assert_eq!(
            VulkanVendorFamily::classify(0x5143, "Adreno (TM) 840"),
            VulkanVendorFamily::QualcommAdreno
        );
        assert_eq!(
            VulkanVendorFamily::classify(0x13B5, "Immortalis-G925 MC12"),
            VulkanVendorFamily::ArmMaliImmortalis
        );
        assert_eq!(
            VulkanVendorFamily::classify(0x144D, "Xclipse 940"),
            VulkanVendorFamily::SamsungXclipseAmd
        );
        assert_eq!(
            VulkanVendorFamily::classify(0x1010, "PowerVR DXT-48-1536"),
            VulkanVendorFamily::ImaginationPowerVr
        );

        let swiftshader = VulkanDeviceInfo {
            ordinal: 0,
            name: "SwiftShader Device (LLVM 16.0.0)".into(),
            vendor_id: 0x1AE0,
            device_id: 0xC0DE,
            vendor_family: VulkanVendorFamily::Unknown,
            api_version: (1, 3, 0),
            device_type: 4,
            unified_memory: true,
            device_local_memory_bytes: 4 * 1024 * 1024 * 1024,
            subgroup_size: 4,
            supports_subgroup_arithmetic: true,
            max_storage_buffer_range: 128 * 1024 * 1024,
            max_compute_workgroup_invocations: 1024,
            max_compute_workgroup_count: [65_535, 65_535, 65_535],
            max_compute_shared_memory_size: 16384,
            compute_queue_family: 0,
            supports_int8_dot_product: false,
            supports_cooperative_matrix: false,
        };
        assert!(swiftshader.is_software_rasterizer());
        assert!(!swiftshader.supports_selfware_compute(false));
        assert!(swiftshader.supports_selfware_compute(true));

        let make_dev = |name: &str, vid: u32, api: (u32, u32, u32)| VulkanDeviceInfo {
            ordinal: 0,
            name: name.into(),
            vendor_id: vid,
            device_id: 0,
            vendor_family: VulkanVendorFamily::classify(vid, name),
            api_version: api,
            device_type: 1,
            unified_memory: true,
            device_local_memory_bytes: 8 * 1024 * 1024 * 1024,
            subgroup_size: 64,
            supports_subgroup_arithmetic: true,
            max_storage_buffer_range: 128 * 1024 * 1024,
            max_compute_workgroup_invocations: 1024,
            max_compute_workgroup_count: [65_535, 65_535, 65_535],
            max_compute_shared_memory_size: 32768,
            compute_queue_family: 0,
            supports_int8_dot_product: true,
            supports_cooperative_matrix: api >= (1, 4, 0),
        };

        // Empirically isolated Adreno 840 Vulkan 1.4.295 qglc quantized byte-unpack guard:
        let adreno840_buggy = make_dev("Adreno (TM) 840", 0x5143, (1, 4, 295));
        assert!(adreno840_buggy.has_adreno840_quant_driver_quirk());
        assert_eq!(
            adreno840_buggy.guarded_qtypes(),
            &[
                GgmlType::Q8_0,
                GgmlType::Q4_0,
                GgmlType::Q4K,
                GgmlType::Q5K,
                GgmlType::Q6K,
                GgmlType::Iq4Xs,
                GgmlType::Iq3S,
                GgmlType::Mxfp4,
            ]
        );
        assert!(adreno840_buggy.supports_qtype_without_quirk(GgmlType::F32));
        for qt in [
            GgmlType::Q8_0,
            GgmlType::Q4_0,
            GgmlType::Q4K,
            GgmlType::Q5K,
            GgmlType::Q6K,
            GgmlType::Iq4Xs,
            GgmlType::Iq3S,
        ] {
            assert!(
                !adreno840_buggy.supports_qtype_without_quirk(qt),
                "Adreno 840 1.4.295 must guard quantized format {}",
                qt.name()
            );
        }

        // Future fixed Adreno 840 driver (> 1.4.295) and verified Adreno 830 / 740 / 610 / Mali / Xclipse:
        for (nm, vid, api) in [
            ("Adreno (TM) 840", 0x5143, (1, 4, 300)),
            ("Adreno (TM) 830", 0x5143, (1, 4, 295)),
            ("Adreno (TM) 740", 0x5143, (1, 3, 128)),
            ("Adreno (TM) 610", 0x5143, (1, 1, 128)),
            ("Mali-G720-Immortalis MC12", 0x13B5, (1, 3, 247)),
            ("Samsung Xclipse 940", 0x144D, (1, 3, 231)),
            ("PowerVR CXTP-48-1536", 0x1010, (1, 4, 317)),
        ] {
            let d = make_dev(nm, vid, api);
            assert!(
                !d.has_adreno840_quant_driver_quirk(),
                "{nm} {api:?} must NOT be guarded"
            );
            assert!(d.supports_qtype_without_quirk(GgmlType::Q8_0));
            assert!(d.supports_qtype_without_quirk(GgmlType::Q4_0));
        }

        let mut warp = swiftshader.clone();
        warp.name = "Microsoft Basic Render Driver (WARP)".into();
        warp.device_type = 0; // Even if a shim reports OTHER instead of CPU
        assert!(warp.is_software_rasterizer());
        assert!(!warp.supports_selfware_compute(false));

        let mut warp_short = swiftshader;
        warp_short.name = "Microsoft WARP Adapter".into();
        warp_short.device_type = 0;
        assert!(warp_short.is_software_rasterizer());
        assert!(!warp_short.supports_selfware_compute(false));
    }

    #[cfg(all(any(unix, windows), target_pointer_width = "64"))]
    #[test]
    fn khronos_vulkan_struct_sizes_match_c_abi_spec() {
        assert_eq!(std::mem::size_of::<vk_ffi::VkPhysicalDeviceLimits>(), 504);
        assert_eq!(
            std::mem::size_of::<vk_ffi::VkPhysicalDeviceProperties>(),
            824
        );
    }

    #[test]
    fn vulkan_probe_is_crash_safe_and_live_dispatches_match_cpu_if_gpu_present() {
        let _status = VulkanComputeBackend::probe();
        #[cfg(unix)]
        if let Ok(vk) = VulkanComputeBackend::try_new() {
            verify_vulkan_backend_cpu_parity(&vk)
                .expect("all 10 live Vulkan SPIR-V shaders must match CPU reference");
        }
    }

    #[cfg(any(unix, windows))]
    mod mock_vk {
        use super::*;
        use std::collections::HashMap;
        use std::ffi::c_void;
        use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};
        use vk_ffi::*;

        pub struct MockVkInstanceState {
            pub destroy_log: Arc<Mutex<Vec<(&'static str, u64)>>>,
            pub tag: u64,
        }

        pub struct MockVkDeviceState {
            pub destroy_log: Arc<Mutex<Vec<(&'static str, u64)>>>,
            pub tag: u64,
            pub gpu_touches: AtomicUsize,
            pub next_handle: AtomicU64,
            pub active_dispatch_threads: AtomicUsize,
            pub max_concurrent_dispatches: AtomicUsize,
            pub sleep_in_wait_ms: AtomicU64,
            pub buffers: Mutex<HashMap<u64, Box<[u8]>>>,
            pub mem_to_buf: Mutex<HashMap<u64, u64>>,
            // Deliberately shared non-thread-local slots modeling a single shared
            // VkDescriptorSet + VkCommandBuffer + VkQueue + VkFence.
            pub shared_exec: Mutex<SharedExecSlot>,
        }

        #[derive(Default)]
        pub struct SharedExecSlot {
            pub desc_buffers: [u64; 4],
            pub push_constants: [u32; 6],
            pub recording: bool,
            pub recorded_groups_x: u32,
            pub fence_signaled: bool,
        }

        impl MockVkDeviceState {
            pub fn new_boxed(
                tag: u64,
                destroy_log: Arc<Mutex<Vec<(&'static str, u64)>>>,
            ) -> VkDevice {
                let state = Box::new(Self {
                    destroy_log,
                    tag,
                    gpu_touches: AtomicUsize::new(0),
                    next_handle: AtomicU64::new(0x1000),
                    active_dispatch_threads: AtomicUsize::new(0),
                    max_concurrent_dispatches: AtomicUsize::new(0),
                    sleep_in_wait_ms: AtomicU64::new(0),
                    buffers: Mutex::new(HashMap::new()),
                    mem_to_buf: Mutex::new(HashMap::new()),
                    shared_exec: Mutex::new(SharedExecSlot::default()),
                });
                Box::into_raw(state).cast::<c_void>()
            }

            pub unsafe fn from_dev<'a>(dev: VkDevice) -> &'a Self {
                &*(dev.cast::<Self>())
            }
        }

        fn record_concurrency_enter(st: &MockVkDeviceState) {
            let cur = st.active_dispatch_threads.fetch_add(1, Ordering::AcqRel) + 1;
            let mut prev = st.max_concurrent_dispatches.load(Ordering::Acquire);
            while cur > prev {
                match st.max_concurrent_dispatches.compare_exchange_weak(
                    prev,
                    cur,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => break,
                    Err(actual) => prev = actual,
                }
            }
        }

        fn record_concurrency_exit(st: &MockVkDeviceState) {
            st.active_dispatch_threads.fetch_sub(1, Ordering::AcqRel);
        }

        pub unsafe extern "system" fn mock_destroy_instance(
            inst: VkInstance,
            _alloc: *const c_void,
        ) {
            if !inst.is_null() {
                let boxed = Box::from_raw(inst.cast::<MockVkInstanceState>());
                boxed
                    .destroy_log
                    .lock()
                    .unwrap()
                    .push(("instance", boxed.tag));
            }
        }

        pub unsafe extern "system" fn mock_destroy_device(dev: VkDevice, _alloc: *const c_void) {
            if !dev.is_null() {
                let boxed = Box::from_raw(dev.cast::<MockVkDeviceState>());
                boxed
                    .destroy_log
                    .lock()
                    .unwrap()
                    .push(("device", boxed.tag));
            }
        }

        pub unsafe extern "system" fn mock_device_wait_idle(dev: VkDevice) -> VkResult {
            let st = MockVkDeviceState::from_dev(dev);
            st.destroy_log
                .lock()
                .unwrap()
                .push(("device_wait_idle", st.tag));
            VK_SUCCESS
        }

        pub unsafe extern "system" fn mock_destroy_dsl(
            dev: VkDevice,
            h: VkDescriptorSetLayout,
            _: *const c_void,
        ) {
            MockVkDeviceState::from_dev(dev)
                .destroy_log
                .lock()
                .unwrap()
                .push(("desc_set_layout", h));
        }

        pub unsafe extern "system" fn mock_destroy_pl(
            dev: VkDevice,
            h: VkPipelineLayout,
            _: *const c_void,
        ) {
            MockVkDeviceState::from_dev(dev)
                .destroy_log
                .lock()
                .unwrap()
                .push(("pipeline_layout", h));
        }

        pub unsafe extern "system" fn mock_destroy_dp(
            dev: VkDevice,
            h: VkDescriptorPool,
            _: *const c_void,
        ) {
            MockVkDeviceState::from_dev(dev)
                .destroy_log
                .lock()
                .unwrap()
                .push(("desc_pool", h));
        }

        pub unsafe extern "system" fn mock_destroy_cp(
            dev: VkDevice,
            h: VkCommandPool,
            _: *const c_void,
        ) {
            MockVkDeviceState::from_dev(dev)
                .destroy_log
                .lock()
                .unwrap()
                .push(("cmd_pool", h));
        }

        pub unsafe extern "system" fn mock_destroy_fence(
            dev: VkDevice,
            h: VkFence,
            _: *const c_void,
        ) {
            MockVkDeviceState::from_dev(dev)
                .destroy_log
                .lock()
                .unwrap()
                .push(("fence", h));
        }

        pub unsafe extern "system" fn mock_destroy_sm(
            dev: VkDevice,
            h: VkShaderModule,
            _: *const c_void,
        ) {
            MockVkDeviceState::from_dev(dev)
                .destroy_log
                .lock()
                .unwrap()
                .push(("shader_module", h));
        }

        pub unsafe extern "system" fn mock_destroy_pipeline(
            dev: VkDevice,
            h: VkPipeline,
            _: *const c_void,
        ) {
            MockVkDeviceState::from_dev(dev)
                .destroy_log
                .lock()
                .unwrap()
                .push(("pipeline", h));
        }

        pub unsafe extern "system" fn mock_create_buffer(
            dev: VkDevice,
            ci: *const VkBufferCreateInfo,
            _: *const c_void,
            out: *mut VkBuffer,
        ) -> VkResult {
            let st = MockVkDeviceState::from_dev(dev);
            st.gpu_touches.fetch_add(1, Ordering::AcqRel);
            let id = st.next_handle.fetch_add(1, Ordering::AcqRel);
            let sz = (*ci).size as usize;
            st.buffers
                .lock()
                .unwrap()
                .insert(id, vec![0u8; sz].into_boxed_slice());
            *out = id;
            VK_SUCCESS
        }

        pub unsafe extern "system" fn mock_destroy_buffer(
            dev: VkDevice,
            buf: VkBuffer,
            _: *const c_void,
        ) {
            let st = MockVkDeviceState::from_dev(dev);
            st.buffers.lock().unwrap().remove(&buf);
        }

        pub unsafe extern "system" fn mock_get_buf_mem_reqs(
            dev: VkDevice,
            buf: VkBuffer,
            reqs: *mut VkMemoryRequirements,
        ) {
            let st = MockVkDeviceState::from_dev(dev);
            let sz = st
                .buffers
                .lock()
                .unwrap()
                .get(&buf)
                .map(|b| b.len() as u64)
                .unwrap_or(4);
            *reqs = VkMemoryRequirements {
                size: sz,
                alignment: 16,
                memoryTypeBits: 1,
            };
        }

        pub unsafe extern "system" fn mock_alloc_mem(
            dev: VkDevice,
            _ai: *const VkMemoryAllocateInfo,
            _: *const c_void,
            out: *mut VkDeviceMemory,
        ) -> VkResult {
            let st = MockVkDeviceState::from_dev(dev);
            st.gpu_touches.fetch_add(1, Ordering::AcqRel);
            *out = st.next_handle.fetch_add(1, Ordering::AcqRel);
            VK_SUCCESS
        }

        pub unsafe extern "system" fn mock_free_mem(
            dev: VkDevice,
            mem: VkDeviceMemory,
            _: *const c_void,
        ) {
            let st = MockVkDeviceState::from_dev(dev);
            st.mem_to_buf.lock().unwrap().remove(&mem);
        }

        pub unsafe extern "system" fn mock_bind_buf_mem(
            dev: VkDevice,
            buf: VkBuffer,
            mem: VkDeviceMemory,
            _off: VkDeviceSize,
        ) -> VkResult {
            let st = MockVkDeviceState::from_dev(dev);
            st.mem_to_buf.lock().unwrap().insert(mem, buf);
            VK_SUCCESS
        }

        pub unsafe extern "system" fn mock_map_mem(
            dev: VkDevice,
            mem: VkDeviceMemory,
            _off: VkDeviceSize,
            _sz: VkDeviceSize,
            _flags: VkFlags,
            pp: *mut *mut c_void,
        ) -> VkResult {
            let st = MockVkDeviceState::from_dev(dev);
            let buf_id = *st.mem_to_buf.lock().unwrap().get(&mem).unwrap();
            let mut bufs = st.buffers.lock().unwrap();
            let slice = bufs.get_mut(&buf_id).unwrap();
            *pp = slice.as_mut_ptr().cast::<c_void>();
            VK_SUCCESS
        }

        pub unsafe extern "system" fn mock_unmap_mem(_dev: VkDevice, _mem: VkDeviceMemory) {}

        pub unsafe extern "system" fn mock_flush_or_inv(
            _dev: VkDevice,
            _cnt: u32,
            _ranges: *const VkMappedMemoryRange,
        ) -> VkResult {
            VK_SUCCESS
        }

        pub unsafe extern "system" fn mock_update_desc_sets(
            dev: VkDevice,
            count: u32,
            writes: *const VkWriteDescriptorSet,
            _: u32,
            _: *const c_void,
        ) {
            let st = MockVkDeviceState::from_dev(dev);
            st.gpu_touches.fetch_add(1, Ordering::AcqRel);
            record_concurrency_enter(st);
            let mut exec = st.shared_exec.lock().unwrap();
            for i in 0..(count as usize) {
                let w = &*writes.add(i);
                let b = (*w.pBufferInfo).buffer;
                exec.desc_buffers[w.dstBinding as usize] = b;
            }
        }

        pub unsafe extern "system" fn mock_reset_cmd(cb: VkCommandBuffer, _: VkFlags) -> VkResult {
            let st = MockVkDeviceState::from_dev(cb);
            st.shared_exec.lock().unwrap().recording = false;
            VK_SUCCESS
        }

        pub unsafe extern "system" fn mock_begin_cmd(
            cb: VkCommandBuffer,
            _: *const VkCommandBufferBeginInfo,
        ) -> VkResult {
            let st = MockVkDeviceState::from_dev(cb);
            st.shared_exec.lock().unwrap().recording = true;
            VK_SUCCESS
        }

        pub unsafe extern "system" fn mock_end_cmd(cb: VkCommandBuffer) -> VkResult {
            let st = MockVkDeviceState::from_dev(cb);
            let mut exec = st.shared_exec.lock().unwrap();
            assert!(exec.recording, "vkEndCommandBuffer without begin");
            exec.recording = false;
            VK_SUCCESS
        }

        pub unsafe extern "system" fn mock_cmd_bind_pipeline(
            _cb: VkCommandBuffer,
            _bp: i32,
            _pipe: VkPipeline,
        ) {
        }

        pub unsafe extern "system" fn mock_cmd_bind_desc_sets(
            _cb: VkCommandBuffer,
            _bp: i32,
            _pl: VkPipelineLayout,
            _first: u32,
            _cnt: u32,
            _sets: *const VkDescriptorSet,
            _dyn_cnt: u32,
            _dyn_off: *const u32,
        ) {
        }

        pub unsafe extern "system" fn mock_cmd_push_constants(
            cb: VkCommandBuffer,
            _pl: VkPipelineLayout,
            _stage: VkFlags,
            _off: u32,
            sz: u32,
            vals: *const c_void,
        ) {
            let st = MockVkDeviceState::from_dev(cb);
            let n_words = ((sz as usize) / 4).min(6);
            let words = std::slice::from_raw_parts(vals.cast::<u32>(), n_words);
            st.shared_exec.lock().unwrap().push_constants[..n_words].copy_from_slice(words);
        }

        pub unsafe extern "system" fn mock_cmd_pipeline_barrier(
            _cb: VkCommandBuffer,
            _src_stage: VkFlags,
            _dst_stage: VkFlags,
            _dep_flags: VkFlags,
            _mem_cnt: u32,
            _mem_barriers: *const VkMemoryBarrier,
            _buf_cnt: u32,
            _buf_barriers: *const c_void,
            _img_cnt: u32,
            _img_barriers: *const c_void,
        ) {
        }

        pub unsafe extern "system" fn mock_cmd_copy_buffer(
            _cb: VkCommandBuffer,
            _src: VkBuffer,
            _dst: VkBuffer,
            _region_cnt: u32,
            _regions: *const VkBufferCopy,
        ) {
        }

        pub unsafe extern "system" fn mock_create_dp(
            dev: VkDevice,
            _ci: *const VkDescriptorPoolCreateInfo,
            _alloc: *const c_void,
            out: *mut VkDescriptorPool,
        ) -> VkResult {
            let st = MockVkDeviceState::from_dev(dev);
            *out = st.next_handle.fetch_add(1, Ordering::AcqRel);
            VK_SUCCESS
        }

        pub unsafe extern "system" fn mock_alloc_ds(
            dev: VkDevice,
            ai: *const VkDescriptorSetAllocateInfo,
            out: *mut VkDescriptorSet,
        ) -> VkResult {
            let st = MockVkDeviceState::from_dev(dev);
            for i in 0..((*ai).descriptorSetCount as usize) {
                *out.add(i) = st.next_handle.fetch_add(1, Ordering::AcqRel);
            }
            VK_SUCCESS
        }

        pub unsafe extern "system" fn mock_cmd_dispatch(
            cb: VkCommandBuffer,
            gx: u32,
            _gy: u32,
            _gz: u32,
        ) {
            let st = MockVkDeviceState::from_dev(cb);
            st.shared_exec.lock().unwrap().recorded_groups_x = gx;
        }

        pub unsafe extern "system" fn mock_reset_fences(
            dev: VkDevice,
            _cnt: u32,
            _fences: *const VkFence,
        ) -> VkResult {
            let st = MockVkDeviceState::from_dev(dev);
            st.shared_exec.lock().unwrap().fence_signaled = false;
            VK_SUCCESS
        }

        pub unsafe extern "system" fn mock_queue_submit(
            queue: VkQueue,
            _cnt: u32,
            _submits: *const VkSubmitInfo,
            _fence: VkFence,
        ) -> VkResult {
            let st = MockVkDeviceState::from_dev(queue);
            let (b0_id, b1_id, b2_id, n) = {
                let mut exec = st.shared_exec.lock().unwrap();
                exec.fence_signaled = true;
                (
                    exec.desc_buffers[0],
                    exec.desc_buffers[1],
                    exec.desc_buffers[2],
                    exec.push_constants[0] as usize,
                )
            };
            let mut bufs = st.buffers.lock().unwrap();
            let b0 = bufs.get(&b0_id).unwrap().to_vec();
            let b1 = bufs.get(&b1_id).unwrap().to_vec();
            let b2 = bufs.get_mut(&b2_id).unwrap();
            for i in 0..n {
                let off = i * 4;
                if off + 4 <= b0.len() && off + 4 <= b1.len() && off + 4 <= b2.len() {
                    let g = f32::from_le_bytes(b0[off..off + 4].try_into().unwrap());
                    let u = f32::from_le_bytes(b1[off..off + 4].try_into().unwrap());
                    let y = (g / (1.0 + (-g).exp())) * u;
                    b2[off..off + 4].copy_from_slice(&y.to_le_bytes());
                }
            }
            VK_SUCCESS
        }

        pub unsafe extern "system" fn mock_wait_fences(
            dev: VkDevice,
            _cnt: u32,
            _fences: *const VkFence,
            _wait_all: VkBool32,
            _timeout: u64,
        ) -> VkResult {
            let st = MockVkDeviceState::from_dev(dev);
            let ms = st.sleep_in_wait_ms.load(Ordering::Acquire);
            if ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(ms));
            }
            assert!(
                st.shared_exec.lock().unwrap().fence_signaled,
                "fence must be signaled before wait_fences completes"
            );
            record_concurrency_exit(st);
            VK_SUCCESS
        }

        pub fn build_mock_backend(
            max_storage_buffer_range: u32,
            destroy_log: Arc<Mutex<Vec<(&'static str, u64)>>>,
        ) -> (VulkanComputeBackend, VkDevice) {
            let inst_ptr = Box::into_raw(Box::new(MockVkInstanceState {
                destroy_log: Arc::clone(&destroy_log),
                tag: 0xAA,
            }))
            .cast::<c_void>();
            let dev_ptr = MockVkDeviceState::new_boxed(0xBB, destroy_log);

            let mut mem_props = unsafe { std::mem::zeroed::<VkPhysicalDeviceMemoryProperties>() };
            mem_props.memoryTypeCount = 1;
            mem_props.memoryTypes[0].propertyFlags = VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT
                | VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT
                | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;

            let mut pipelines = HashMap::new();
            for (idx, kind) in VulkanKernelKind::ALL.into_iter().enumerate() {
                pipelines.insert(kind, 0x500 + idx as u64);
            }

            let info = VulkanDeviceInfo {
                ordinal: 0,
                name: "Mock Vulkan 1.3 Compute GPU".into(),
                vendor_id: 0x5143,
                device_id: 0x0840,
                vendor_family: VulkanVendorFamily::QualcommAdreno,
                api_version: (1, 3, 0),
                device_type: 1,
                unified_memory: true,
                device_local_memory_bytes: 8 * 1024 * 1024 * 1024,
                subgroup_size: 64,
                supports_subgroup_arithmetic: true,
                max_storage_buffer_range,
                max_compute_workgroup_invocations: 1024,
                max_compute_workgroup_count: [65_535, 65_535, 65_535],
                max_compute_shared_memory_size: 32768,
                compute_queue_family: 0,
                supports_int8_dot_product: false,
                supports_cooperative_matrix: false,
            };

            let backend = VulkanComputeBackend {
                info,
                rt: VulkanRuntimeInner {
                    lib_handle: VulkanLibHandle::Mock,
                    instance: inst_ptr,
                    device: dev_ptr,
                    mem_props,
                    non_coherent_atom: 64,
                    desc_set_layout: 0x101,
                    pipeline_layout: 0x102,
                    iq3s_grid_buf: None,
                    pipelines,
                    dispatch: Mutex::new(VulkanDispatchState {
                        queue: dev_ptr,
                        desc_pool: 0x103,
                        desc_sets: vec![0x104; VULKAN_MAX_BATCH_SETS],
                        desc_cache: [None; VULKAN_MAX_BATCH_SETS],
                        cmd_pool: 0x105,
                        cmd_buf: dev_ptr,
                        fence: 0x106,
                        faulted: false,
                        x_buf: None,
                        out_buf: None,
                        gate_buf: None,
                        up_buf: None,
                        act_buf: None,
                    }),
                    destroy_instance: mock_destroy_instance,
                    destroy_device: mock_destroy_device,
                    destroy_desc_set_layout: mock_destroy_dsl,
                    destroy_pipeline_layout: mock_destroy_pl,
                    destroy_pipeline: mock_destroy_pipeline,
                    create_buffer: mock_create_buffer,
                    destroy_buffer: mock_destroy_buffer,
                    get_buf_mem_reqs: mock_get_buf_mem_reqs,
                    allocate_memory: mock_alloc_mem,
                    free_memory: mock_free_mem,
                    bind_buffer_memory: mock_bind_buf_mem,
                    map_memory: mock_map_mem,
                    unmap_memory: mock_unmap_mem,
                    flush_mem: mock_flush_or_inv,
                    invalidate_mem: mock_flush_or_inv,
                    destroy_cmd_pool: mock_destroy_cp,
                    begin_cmd: mock_begin_cmd,
                    end_cmd: mock_end_cmd,
                    reset_cmd: mock_reset_cmd,
                    cmd_bind_pipeline: mock_cmd_bind_pipeline,
                    cmd_bind_desc_sets: mock_cmd_bind_desc_sets,
                    cmd_push_constants: mock_cmd_push_constants,
                    cmd_dispatch: mock_cmd_dispatch,
                    cmd_pipeline_barrier: mock_cmd_pipeline_barrier,
                    cmd_copy_buffer: mock_cmd_copy_buffer,
                    create_desc_pool: mock_create_dp,
                    destroy_desc_pool: mock_destroy_dp,
                    alloc_desc_sets: mock_alloc_ds,
                    update_desc_sets: mock_update_desc_sets,
                    destroy_fence: mock_destroy_fence,
                    wait_fences: mock_wait_fences,
                    reset_fences: mock_reset_fences,
                    queue_submit: mock_queue_submit,
                    device_wait_idle: mock_device_wait_idle,
                },
            };
            (backend, dev_ptr)
        }
    }

    #[test]
    fn tensor_geometry_validation_rejects_invalid_overflowing_unaligned_and_oversized_inputs() {
        // 1. Zero-sized slices rejected across all kernels.
        assert!(validate_elementwise_f32_geometry("silu_mul_f32", 0, 0, 0, 1024, 64).is_err());
        assert!(validate_rmsnorm_f32_geometry(0, 0, 1e-5, 0, 1024, 64).is_err());
        assert!(
            validate_matvec_geometry(VulkanKernelKind::MatvecF32, 0, 0, 4, 0, 1024, 64).is_err()
        );
        assert!(
            validate_matvec_geometry(VulkanKernelKind::MatvecF32, 0, 4, 0, 0, 1024, 64).is_err()
        );

        // 2. Mismatched vector lengths and invalid eps rejected.
        assert!(validate_elementwise_f32_geometry("silu_mul_f32", 4, 8, 4, 1024, 64).is_err());
        assert!(validate_elementwise_f32_geometry("silu_mul_f32", 4, 4, 2, 1024, 64).is_err());
        assert!(validate_rmsnorm_f32_geometry(4, 4, -1e-5, 4, 1024, 64).is_err());
        assert!(validate_rmsnorm_f32_geometry(4, 4, f32::NAN, 4, 1024, 64).is_err());
        assert!(validate_rmsnorm_f32_geometry(4, 4, f32::INFINITY, 4, 1024, 64).is_err());

        // 3. Quantization block alignment and exact byte-length matching enforced.
        // Q8_0 requires multiples of 32 cols and exact 34 B per block.
        assert!(
            validate_matvec_geometry(VulkanKernelKind::MatvecQ8_0, 34, 31, 1, 0, 4096, 64).is_err()
        );
        assert!(
            validate_matvec_geometry(VulkanKernelKind::MatvecQ8_0, 33, 32, 1, 0, 4096, 64).is_err()
        );
        assert!(
            validate_matvec_geometry(VulkanKernelKind::MatvecQ8_0, 35, 32, 1, 0, 4096, 64).is_err()
        );
        assert!(
            validate_matvec_geometry(VulkanKernelKind::MatvecQ8_0, 68, 32, 2, 0, 4096, 64).is_ok()
        );

        // Q4_0 requires multiples of 32 cols and exact 18 B per block.
        assert!(
            validate_matvec_geometry(VulkanKernelKind::MatvecQ4_0, 18, 16, 1, 0, 4096, 64).is_err()
        );
        assert!(
            validate_matvec_geometry(VulkanKernelKind::MatvecQ4_0, 36, 32, 2, 0, 4096, 64).is_ok()
        );

        // IQ4_XS requires multiples of 256 cols and exact 136 B per super-block.
        assert!(
            validate_matvec_geometry(VulkanKernelKind::MatvecIq4Xs, 136, 128, 1, 0, 4096, 64)
                .is_err()
        );
        assert!(
            validate_matvec_geometry(VulkanKernelKind::MatvecIq4Xs, 136, 256, 1, 0, 4096, 64)
                .is_ok()
        );

        // KvDotQ2_0Lloyd requires multiples of 64 cols and exact 18 B per block.
        assert!(
            validate_matvec_geometry(VulkanKernelKind::KvDotQ2_0Lloyd, 18, 32, 1, 0, 4096, 64)
                .is_err()
        );
        assert!(
            validate_matvec_geometry(VulkanKernelKind::KvDotQ2_0Lloyd, 18, 64, 1, 0, 4096, 64)
                .is_ok()
        );

        // 4. Arithmetic overflows (`usize`, `u32` SPIR-V index, and `u64` padding) rejected.
        assert!(validate_elementwise_f32_geometry(
            "silu_mul_f32",
            usize::MAX,
            usize::MAX,
            usize::MAX,
            0,
            64
        )
        .is_err());
        assert!(validate_matvec_geometry(
            VulkanKernelKind::MatvecF32,
            usize::MAX,
            65_536,
            65_536,
            0,
            0,
            64
        )
        .is_err());
        assert!(validate_storage_buffer_bytes(usize::MAX, 0, u64::MAX, "overflow_atom").is_err());

        // 5. Device `maxStorageBufferRange` limit enforced (including 4-byte SSBO padding).
        // 2x2 F32 weights = 16 B; with maxStorageBufferRange = 12 B -> rejected!
        assert!(
            validate_matvec_geometry(VulkanKernelKind::MatvecF32, 16, 2, 2, 0, 12, 64).is_err()
        );
        assert!(validate_matvec_geometry(VulkanKernelKind::MatvecF32, 16, 2, 2, 0, 16, 64).is_ok());

        // 6. Verify live `VulkanComputeBackend` methods reject bad geometry BEFORE touching GPU!
        #[cfg(any(unix, windows))]
        {
            use std::sync::atomic::Ordering;
            use std::sync::{Arc, Mutex};

            let destroy_log = Arc::new(Mutex::new(Vec::new()));
            // Set max_storage_buffer_range = 64 bytes so oversized buffers also fail pre-GPU.
            let (vk, dev_ptr) = mock_vk::build_mock_backend(64, Arc::clone(&destroy_log));
            let mut out4 = [0.0f32; 4];
            let mut out20 = [0.0f32; 20]; // 80 B > 64 B maxStorageBufferRange

            assert!(vk.silu_mul_f32(&[], &[], &mut []).is_err());
            assert!(vk.silu_mul_f32(&[1.0; 3], &[1.0; 4], &mut out4).is_err());
            assert!(vk.silu_mul_f32(&[1.0; 20], &[1.0; 20], &mut out20).is_err());
            assert!(vk
                .rmsnorm_f32(&[1.0; 4], &[1.0; 4], -0.1, &mut out4)
                .is_err());
            assert!(vk
                .matvec(GgmlType::Q8_0, &[0u8; 34], &[1.0; 31], &mut [0.0; 1])
                .is_err());
            assert!(vk
                .matvec(GgmlType::Q8_0, &[0u8; 30], &[1.0; 32], &mut [0.0; 1])
                .is_err());
            assert!(vk
                .matvec(GgmlType::F32, &[0u8; 80], &[1.0; 20], &mut [0.0; 1])
                .is_err());
            assert!(vk
                .kv_dot_q2_0_lloyd(&[0u8; 18], &[1.0; 32], &mut [0.0; 1])
                .is_err());

            let touches = unsafe {
                mock_vk::MockVkDeviceState::from_dev(dev_ptr)
                    .gpu_touches
                    .load(Ordering::Acquire)
            };
            assert_eq!(
                touches, 0,
                "invalid tensor geometries must be rejected before any Vulkan FFI buffer/dispatch touch"
            );
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn vulkan_init_guard_destroys_partial_handles_in_reverse_dependency_order_and_disarms_cleanly()
    {
        use std::ffi::c_void;
        use std::sync::{Arc, Mutex};

        // Case 1: Partial failure after instance creation only (device still null).
        let log_inst_only = Arc::new(Mutex::new(Vec::new()));
        {
            let mut guard = VulkanInitGuard::new(vk_ffi::VulkanLibHandle::Mock);
            guard.instance = Box::into_raw(Box::new(mock_vk::MockVkInstanceState {
                destroy_log: Arc::clone(&log_inst_only),
                tag: 0x01,
            }))
            .cast::<c_void>();
            guard.destroy_instance = Some(mock_vk::mock_destroy_instance);
        }
        assert_eq!(
            *log_inst_only.lock().unwrap(),
            vec![("instance", 0x01)],
            "instance-only partial failure must destroy instance cleanly"
        );

        // Case 2: Mid-pipeline failure with 2 compiled pipelines + 1 live shader module.
        let log_partial = Arc::new(Mutex::new(Vec::new()));
        {
            let mut guard = VulkanInitGuard::new(vk_ffi::VulkanLibHandle::Mock);
            guard.instance = Box::into_raw(Box::new(mock_vk::MockVkInstanceState {
                destroy_log: Arc::clone(&log_partial),
                tag: 0x10,
            }))
            .cast::<c_void>();
            guard.destroy_instance = Some(mock_vk::mock_destroy_instance);
            guard.device = mock_vk::MockVkDeviceState::new_boxed(0x20, Arc::clone(&log_partial));
            guard.destroy_device = Some(mock_vk::mock_destroy_device);
            guard.device_wait_idle = Some(mock_vk::mock_device_wait_idle);
            guard.desc_set_layout = 0x30;
            guard.destroy_desc_set_layout = Some(mock_vk::mock_destroy_dsl);
            guard.pipeline_layout = 0x40;
            guard.destroy_pipeline_layout = Some(mock_vk::mock_destroy_pl);
            guard.desc_pool = 0x50;
            guard.destroy_desc_pool = Some(mock_vk::mock_destroy_dp);
            guard.cmd_pool = 0x60;
            guard.destroy_cmd_pool = Some(mock_vk::mock_destroy_cp);
            guard.fence = 0x70;
            guard.destroy_fence = Some(mock_vk::mock_destroy_fence);
            guard.destroy_pipeline = Some(mock_vk::mock_destroy_pipeline);
            guard.pipelines.push((VulkanKernelKind::SiluMulF32, 0x81));
            guard.pipelines.push((VulkanKernelKind::RmsNormF32, 0x82));
            guard.active_shader_module = 0x99;
            guard.destroy_shader_module = Some(mock_vk::mock_destroy_sm);
        }
        assert_eq!(
            *log_partial.lock().unwrap(),
            vec![
                ("device_wait_idle", 0x20),
                ("shader_module", 0x99),
                ("pipeline", 0x82),
                ("pipeline", 0x81),
                ("fence", 0x70),
                ("cmd_pool", 0x60),
                ("desc_pool", 0x50),
                ("pipeline_layout", 0x40),
                ("desc_set_layout", 0x30),
                ("device", 0x20),
                ("instance", 0x10),
            ],
            "partial init failure must destroy all non-null handles in reverse Vulkan dependency order"
        );

        // Case 3: Disarmed guard transfers ownership without destroying handles on drop.
        let log_disarmed = Arc::new(Mutex::new(Vec::new()));
        let inst_raw = Box::into_raw(Box::new(mock_vk::MockVkInstanceState {
            destroy_log: Arc::clone(&log_disarmed),
            tag: 0xAA,
        }))
        .cast::<c_void>();
        let dev_raw = mock_vk::MockVkDeviceState::new_boxed(0xBB, Arc::clone(&log_disarmed));
        {
            let mut guard = VulkanInitGuard::new(vk_ffi::VulkanLibHandle::Mock);
            guard.instance = inst_raw;
            guard.destroy_instance = Some(mock_vk::mock_destroy_instance);
            guard.device = dev_raw;
            guard.destroy_device = Some(mock_vk::mock_destroy_device);
            guard.pipelines.push((VulkanKernelKind::SiluMulF32, 0xCC));
            guard.destroy_pipeline = Some(mock_vk::mock_destroy_pipeline);
            let (_lib, pipes, grid_buf) = guard.disarm().expect("disarm VulkanInitGuard");
            assert_eq!(pipes.get(&VulkanKernelKind::SiluMulF32), Some(&0xCC));
            assert!(grid_buf.is_none());
            assert!(
                guard.disarm().is_err(),
                "double-disarm must return typed error instead of panicking"
            );
        }
        assert!(
            log_disarmed.lock().unwrap().is_empty(),
            "disarmed VulkanInitGuard must not destroy transferred handles"
        );
        // Manually clean up the mock heap allocations from Case 3.
        unsafe {
            mock_vk::mock_destroy_device(dev_raw, std::ptr::null());
            mock_vk::mock_destroy_instance(inst_raw, std::ptr::null());
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn concurrent_multithreaded_vulkan_dispatches_are_serialized_and_poison_fails_closed() {
        use std::sync::atomic::Ordering;
        use std::sync::{Arc, Barrier, Mutex};

        let destroy_log = Arc::new(Mutex::new(Vec::new()));
        let (vk, dev_ptr) = mock_vk::build_mock_backend(16 * 1024 * 1024, Arc::clone(&destroy_log));
        unsafe {
            mock_vk::MockVkDeviceState::from_dev(dev_ptr)
                .sleep_in_wait_ms
                .store(1, Ordering::Release);
        }
        let vk = Arc::new(vk);

        let num_threads = 8usize;
        let iters_per_thread = 6usize;
        let barrier = Arc::new(Barrier::new(num_threads));
        let mut handles = Vec::with_capacity(num_threads);

        for tid in 0..num_threads {
            let vk_cl = Arc::clone(&vk);
            let bar = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                bar.wait();
                for iter in 0..iters_per_thread {
                    let base = (tid * 10 + iter + 1) as f32 * 0.125;
                    let gate = [base, -base, base * 0.5, 1.0];
                    let up = [2.0f32, -1.5, 3.0, base + 0.5];
                    let mut out = [0.0f32; 4];
                    vk_cl
                        .silu_mul_f32(&gate, &up, &mut out)
                        .expect("concurrent serialized silu_mul_f32");
                    for k in 0..4 {
                        let expected = (gate[k] / (1.0 + (-gate[k]).exp())) * up[k];
                        assert!(
                            (out[k] - expected).abs() < 1e-5,
                            "thread {tid} iter {iter} lane {k}: got {}, expected {expected}",
                            out[k]
                        );
                    }
                }
            }));
        }

        for h in handles {
            h.join().expect("worker thread panicked");
        }

        unsafe {
            let st = mock_vk::MockVkDeviceState::from_dev(dev_ptr);
            assert_eq!(
                st.max_concurrent_dispatches.load(Ordering::Acquire),
                1,
                "shared VkQueue / VkCommandBuffer / VkDescriptorSet / VkFence must never overlap across threads"
            );
            assert!(
                st.buffers.lock().unwrap().is_empty(),
                "all per-dispatch host buffers must be freed"
            );
        }

        // Poison the dispatch mutex by holding a guard across a Rust thread panic,
        // then verify subsequent callers fail closed cleanly (Err, zero UB) and
        // `Drop for VulkanRuntimeInner` still drains and tears down cleanly.
        let vk_poison = Arc::clone(&vk);
        let poison_join = std::thread::spawn(move || {
            let _guard = vk_poison
                .rt
                .dispatch
                .lock()
                .expect("acquire dispatch mutex before synthetic panic");
            panic!("synthetic Rust panic while holding VulkanDispatchState mutex");
        })
        .join();
        assert!(
            poison_join.is_err(),
            "expected synthetic panic to poison mutex"
        );

        let mut after_poison_out = [0.0f32; 4];
        let err = vk
            .silu_mul_f32(&[1.0; 4], &[1.0; 4], &mut after_poison_out)
            .expect_err("poisoned dispatch mutex must fail closed");
        assert!(
            err.to_string().contains("poisoned"),
            "unexpected error on poisoned dispatch state: {err}"
        );

        drop(vk);
        let log = destroy_log.lock().unwrap().clone();
        assert_eq!(
            log.first().copied(),
            Some(("device_wait_idle", 0xBB)),
            "Drop for VulkanRuntimeInner must drain dispatch mutex and call vkDeviceWaitIdle first: {log:?}"
        );
        assert_eq!(
            log.last().copied(),
            Some(("instance", 0xAA)),
            "Drop for VulkanRuntimeInner must destroy VkInstance last: {log:?}"
        );
    }

    #[test]
    fn vulkan_workgroup_count_bounds_and_noncoherent_flush_invalidate_errors_propagate() {
        let limits = [4u32, 2u32, 1u32];

        // 1. Direct bounds helper checks non-zero and per-axis maxComputeWorkGroupCount.
        assert!(validate_workgroup_dispatch_counts("test", [4, 2, 1], limits).is_ok());
        for zero_grid in [[0, 1, 1], [1, 0, 1], [1, 1, 0]] {
            let err = validate_workgroup_dispatch_counts("test", zero_grid, limits)
                .expect_err("zero workgroup count must fail closed");
            assert!(
                matches!(
                    err.downcast_ref::<VulkanDispatchBoundsError>(),
                    Some(VulkanDispatchBoundsError::ZeroWorkGroupDimension { .. })
                ),
                "unexpected error type: {err:?}"
            );
        }
        for (over_grid, expected_axis) in [([5, 1, 1], "X"), ([1, 3, 1], "Y"), ([1, 1, 2], "Z")] {
            let err = validate_workgroup_dispatch_counts("test", over_grid, limits)
                .expect_err("exceeding maxComputeWorkGroupCount must fail closed");
            assert!(
                matches!(
                    err.downcast_ref::<VulkanDispatchBoundsError>(),
                    Some(VulkanDispatchBoundsError::ExceedsMaxComputeWorkGroupCount { axis, .. })
                        if *axis == expected_axis
                ),
                "unexpected error for axis {expected_axis}: {err:?}"
            );
        }

        // 2. Live mock backend rejects oversized dispatches BEFORE touching command buffer / queue,
        //    and propagates non-zero VkResult from vkFlushMappedMemoryRanges / vkInvalidateMappedMemoryRanges.
        #[cfg(any(unix, windows))]
        {
            use std::sync::{Arc, Mutex};

            unsafe extern "system" fn failing_flush(
                _dev: vk_ffi::VkDevice,
                _cnt: u32,
                _ranges: *const vk_ffi::VkMappedMemoryRange,
            ) -> vk_ffi::VkResult {
                -2 // VK_ERROR_OUT_OF_DEVICE_MEMORY
            }

            unsafe extern "system" fn failing_invalidate(
                _dev: vk_ffi::VkDevice,
                _cnt: u32,
                _ranges: *const vk_ffi::VkMappedMemoryRange,
            ) -> vk_ffi::VkResult {
                -5 // VK_ERROR_MEMORY_MAP_FAILED
            }

            let destroy_log = Arc::new(Mutex::new(Vec::new()));
            let (mut vk, dev_ptr) = mock_vk::build_mock_backend(16 * 1024 * 1024, destroy_log);
            vk.info.max_compute_workgroup_count = [2, 2, 1];

            // 2a. `silu_mul_f32` with 192 elements (`groups_x = 3 > max 2`) fails before GPU touch.
            let mut big_out = vec![0.0f32; 192];
            let over_err = vk
                .silu_mul_f32(&vec![1.0f32; 192], &vec![1.0f32; 192], &mut big_out)
                .expect_err("groups_x=3 > max=2 must fail before command buffer recording");
            assert!(over_err
                .downcast_ref::<VulkanDispatchBoundsError>()
                .is_some());

            // 2b. `execute_single_cb` pre-validates all ops before vkBeginCommandBuffer.
            let cb_over_err = unsafe {
                vk.execute_single_cb(&[VulkanSingleCbOp::Dispatch {
                    kind: VulkanKernelKind::SiluMulF32,
                    desc_set: 0x104,
                    pc: [64, 0, 0, 0, 0, 0],
                    groups_x: 1,
                    groups_y: 1,
                    groups_z: 2,
                }])
            }
            .expect_err("groups_z=2 > max=1 must fail before Single-CB recording");
            assert!(cb_over_err
                .downcast_ref::<VulkanDispatchBoundsError>()
                .is_some());

            unsafe {
                let st = mock_vk::MockVkDeviceState::from_dev(dev_ptr);
                assert_eq!(
                    st.gpu_touches.load(std::sync::atomic::Ordering::Acquire),
                    0,
                    "out-of-bounds workgroup dispatches must abort before touching Vulkan device"
                );
            }

            // 2c. Switch mock heap to non-coherent (`HOST_VISIBLE` without `HOST_COHERENT`) and
            //     verify flush / invalidate VkResult failures propagate as Err without leaking buffers.
            vk.rt.mem_props.memoryTypes[0].propertyFlags =
                vk_ffi::VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT;
            let mut buf = vk.alloc_buffer_f32(4).expect("alloc non-coherent buffer");
            buf.flush_mem = failing_flush;
            buf.invalidate_mem = failing_invalidate;
            assert!(buf
                .write_f32(&[1.0, 2.0, 3.0, 4.0])
                .expect_err("flush failure must propagate")
                .to_string()
                .contains("vkFlushMappedMemoryRanges failed"));
            assert!(buf
                .write_bytes(&[1, 2, 3, 4])
                .expect_err("write_bytes flush failure must propagate")
                .to_string()
                .contains("vkFlushMappedMemoryRanges failed"));
            let mut read_dst = [0.0f32; 4];
            assert!(buf
                .read_f32(&mut read_dst)
                .expect_err("invalidate failure must propagate")
                .to_string()
                .contains("vkInvalidateMappedMemoryRanges failed"));
            let mut read_u32_dst = [0u32; 1];
            assert!(buf
                .read_u32(&mut read_u32_dst)
                .expect_err("read_u32 invalidate failure must propagate")
                .to_string()
                .contains("vkInvalidateMappedMemoryRanges failed"));
            let mut read_byte_dst = [0u8; 4];
            assert!(buf
                .read_bytes(&mut read_byte_dst)
                .expect_err("read_bytes invalidate failure must propagate")
                .to_string()
                .contains("vkInvalidateMappedMemoryRanges failed"));
            drop(buf);

            // Backend-level flush / invalidate failure propagation (`alloc_buffer_f32`, `silu_mul_f32`).
            vk.rt.flush_mem = failing_flush;
            assert!(vk
                .alloc_buffer_f32(4)
                .err()
                .expect("alloc_buffer_f32 flush failure must propagate")
                .to_string()
                .contains("vkFlushMappedMemoryRanges failed"));
            vk.rt.flush_mem = mock_vk::mock_flush_or_inv;
            vk.rt.invalidate_mem = failing_invalidate;
            let mut small_out = [0.0f32; 4];
            assert!(vk
                .silu_mul_f32(&[1.0; 4], &[1.0; 4], &mut small_out)
                .expect_err("dispatch_3buf_f32_out invalidate failure must propagate")
                .to_string()
                .contains("vkInvalidateMappedMemoryRanges failed"));
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn vulkan_buffer_zero_size_overflow_queue_family_and_grid_raii_validation() {
        use std::sync::{Arc, Mutex};

        // 1. Zero-sized buffer allocations and checked_mul overflows return typed errors.
        assert!(checked_vulkan_buffer_bytes(0, 4, "test").is_err());
        assert!(checked_vulkan_buffer_bytes(4, 0, "test").is_err());
        assert!(checked_vulkan_buffer_bytes(usize::MAX, 4, "test").is_err());
        assert_eq!(
            checked_vulkan_buffer_bytes(16, 4, "test").unwrap(),
            (64, 64)
        );

        let destroy_log = Arc::new(Mutex::new(Vec::new()));
        let (vk, _dev_ptr) =
            mock_vk::build_mock_backend(16 * 1024 * 1024, Arc::clone(&destroy_log));
        assert!(
            vk.alloc_buffer_f32(0).is_err(),
            "zero-sized alloc_buffer_f32(0) must return typed error"
        );
        assert!(
            vk.alloc_buffer_u32(0).is_err(),
            "zero-sized alloc_buffer_u32(0) must return typed error"
        );
        assert!(
            vk.alloc_buffer_f32(usize::MAX).is_err(),
            "overflowing alloc_buffer_f32(usize::MAX) must fail closed"
        );
        assert!(
            vk.alloc_buffer_u32(usize::MAX).is_err(),
            "overflowing alloc_buffer_u32(usize::MAX) must fail closed"
        );
        assert!(
            vk.upload_weight_region(&[]).is_err(),
            "empty Vulkan weight region must fail closed"
        );
        drop(vk);

        // 2. Zero queue families or missing VK_QUEUE_COMPUTE_BIT / queueCount == 0 fail closed.
        assert!(select_compute_queue_family(&[]).is_err());
        let gran = vk_ffi::VkExtent3D {
            width: 1,
            height: 1,
            depth: 1,
        };
        let graphics_only = [
            vk_ffi::VkQueueFamilyProperties {
                queueFlags: 0x0000_0001, // VK_QUEUE_GRAPHICS_BIT only
                queueCount: 4,
                timestampValidBits: 64,
                minImageTransferGranularity: gran,
            },
            vk_ffi::VkQueueFamilyProperties {
                queueFlags: vk_ffi::VK_QUEUE_COMPUTE_BIT,
                queueCount: 0, // zero queues in family
                timestampValidBits: 64,
                minImageTransferGranularity: gran,
            },
        ];
        assert!(select_compute_queue_family(&graphics_only).is_err());

        let with_compute = [
            graphics_only[0],
            vk_ffi::VkQueueFamilyProperties {
                queueFlags: vk_ffi::VK_QUEUE_COMPUTE_BIT,
                queueCount: 1,
                timestampValidBits: 64,
                minImageTransferGranularity: gran,
            },
        ];
        assert_eq!(select_compute_queue_family(&with_compute).unwrap(), 1);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn vulkan_audit12_fault_latch_aba_desc_cache_padding_headroom_and_single_cb_validation() {
        use std::sync::atomic::Ordering;
        use std::sync::{Arc, Mutex};

        // 1. `upload_weight_region` +16 tail padding fits inside `maxStorageBufferRange`
        //    on exact-boundary and multi-chunk uploads, and rejects tiny ranges (< 20 B).
        {
            let log = Arc::new(Mutex::new(Vec::new()));
            let (tiny_vk, _) = mock_vk::build_mock_backend(16, Arc::clone(&log));
            assert!(
                tiny_vk.upload_weight_region(&[1, 2, 3, 4]).is_err(),
                "maxStorageBufferRange=16 cannot fit 16-byte tail padding + payload"
            );

            let (vk, _) = mock_vk::build_mock_backend(4096, Arc::clone(&log));
            // Exact 4096 B slab and 9000 B multi-chunk slab must both succeed (`chunk_cap = 4080`, `4080 + 16 == 4096`).
            let reg_exact = vk
                .upload_weight_region(&vec![0u8; 4096])
                .expect("exact maxStorageBufferRange slab must split with +16 padding");
            assert_eq!(reg_exact.chunk_cap(), 4080);
            assert_eq!(reg_exact.chunk_count(), 2);
            drop(reg_exact);

            let reg_multi = vk
                .upload_weight_region(&vec![0u8; 9000])
                .expect("multi-chunk slab must fit inside maxStorageBufferRange");
            assert_eq!(reg_multi.chunk_count(), 3);
            drop(reg_multi);

            // `ensure_scratch_buf` clamps speculative 1.5x headroom to `maxStorageBufferRange`
            // (`needed = 3072 -> min_bytes = 3072, 1.5x = 4608 > 4096 -> clamped to 4096`).
            let mut slot = None;
            assert!(vk
                .ensure_scratch_buf(&mut slot, 3072)
                .expect("near-limit scratch buffer must clamp 1.5x headroom"));
            assert_eq!(slot.as_ref().unwrap().size_bytes, 4096);
            vk.free_host_buffer(slot.take().unwrap());
            assert!(vk.ensure_scratch_buf(&mut slot, 4352).is_err());
            assert!(vk.ensure_scratch_buf(&mut slot, u64::MAX).is_err());
        }

        // 2. `desc_cache` generation IDs prevent ABA false cache hits when a `VkBuffer` handle is recycled.
        {
            let log = Arc::new(Mutex::new(Vec::new()));
            let (vk, dev_ptr) = mock_vk::build_mock_backend(16 * 1024 * 1024, Arc::clone(&log));

            let w1 = vk
                .upload_weight_region(&[0u8; 64])
                .expect("upload weight region 1");
            let w1_handle = w1.chunk_buffer_handle(0).unwrap();
            let mut out = [0.0f32; 4];
            vk.matvec_quant_at_offset(GgmlType::F32, &w1, 0, 4, 4, &[1.0; 4], &mut out)
                .expect("dispatch w1");
            drop(w1);

            // Force mock allocator to recycle the exact same `VkBuffer` handle for `w2`.
            unsafe {
                mock_vk::MockVkDeviceState::from_dev(dev_ptr)
                    .next_handle
                    .store(w1_handle, Ordering::Release);
            }
            let w2 = vk
                .upload_weight_region(&[0u8; 64])
                .expect("upload weight region 2 with recycled handle");
            assert_eq!(
                w2.chunk_buffer_handle(0),
                Some(w1_handle),
                "test must exercise recycled VkBuffer handle"
            );
            let touches_before = unsafe {
                mock_vk::MockVkDeviceState::from_dev(dev_ptr)
                    .gpu_touches
                    .load(Ordering::Acquire)
            };
            vk.matvec_quant_at_offset(GgmlType::F32, &w2, 0, 4, 4, &[1.0; 4], &mut out)
                .expect("dispatch w2");
            let touches_after = unsafe {
                mock_vk::MockVkDeviceState::from_dev(dev_ptr)
                    .gpu_touches
                    .load(Ordering::Acquire)
            };
            assert!(
                touches_after > touches_before,
                "recycled VkBuffer handle with new gen_id must trigger vkUpdateDescriptorSets instead of false ABA hit"
            );
            drop(w2);
        }

        // 3. `execute_single_cb` CopyBuffer/Dispatch validation, checked overflow guards,
        //    and `fused_swiglu_ffn` missing-pipeline graceful `Err`.
        {
            let log = Arc::new(Mutex::new(Vec::new()));
            let (mut vk, _) = mock_vk::build_mock_backend(16 * 1024 * 1024, Arc::clone(&log));

            assert!(unsafe {
                vk.execute_single_cb(&[VulkanSingleCbOp::Dispatch {
                    kind: VulkanKernelKind::SiluMulF32,
                    desc_set: 0,
                    pc: [4, 0, 0, 0, 0, 0],
                    groups_x: 1,
                    groups_y: 1,
                    groups_z: 1,
                }])
            }
            .is_err());
            for bad_copy in [
                VulkanSingleCbOp::CopyBuffer {
                    src: 1,
                    dst: 2,
                    src_offset: 0,
                    dst_offset: 0,
                    size: 0,
                },
                VulkanSingleCbOp::CopyBuffer {
                    src: 0,
                    dst: 2,
                    src_offset: 0,
                    dst_offset: 0,
                    size: 16,
                },
                VulkanSingleCbOp::CopyBuffer {
                    src: 1,
                    dst: 0,
                    src_offset: 0,
                    dst_offset: 0,
                    size: 16,
                },
                VulkanSingleCbOp::CopyBuffer {
                    src: 1,
                    dst: 2,
                    src_offset: u64::MAX - 3,
                    dst_offset: 0,
                    size: 8,
                },
                VulkanSingleCbOp::CopyBuffer {
                    src: 1,
                    dst: 2,
                    src_offset: 0,
                    dst_offset: u64::MAX - 3,
                    size: 8,
                },
            ] {
                assert!(unsafe { vk.execute_single_cb(&[bad_copy]) }.is_err());
            }

            let w = vk.upload_weight_region(&[0u8; 256]).unwrap();
            let mut out_mt = [0.0f32; 4];
            let mt_jobs = &mut [VulkanMultiTokenJob {
                qtype: GgmlType::F32,
                byte_offset: 0,
                out_rows: usize::MAX,
                in_cols: 4,
                out_batch: &mut out_mt,
            }];
            assert!(
                vk.matvec_quant_multi_token_batch(&w, 2, &[1.0; 8], mt_jobs)
                    .is_err(),
                "overflowing batch_size * out_rows must return Err without panic"
            );
            assert!(
                vk.fused_swiglu_ffn(
                    &w,
                    2,
                    &[1.0; 8],
                    (GgmlType::F32, 0, usize::MAX, 4),
                    (GgmlType::F32, 0, usize::MAX, 4),
                    (GgmlType::F32, 0, 4, usize::MAX),
                    &mut out_mt,
                )
                .is_err(),
                "overflowing batch_size * n_ff must return Err without panic"
            );

            // Missing pipeline in `fused_swiglu_ffn` returns `Err` instead of panicking on `.expect`.
            vk.rt.pipelines.remove(&VulkanKernelKind::SiluMulF32);
            assert!(vk
                .fused_swiglu_ffn(
                    &w,
                    1,
                    &[1.0; 4],
                    (GgmlType::F32, 0, 4, 4),
                    (GgmlType::F32, 64, 4, 4),
                    (GgmlType::F32, 128, 4, 4),
                    &mut out_mt,
                )
                .is_err());
            drop(w);
        }

        // 4. `wait_fences` failure in `submit_and_wait_locked` drains `device_wait_idle`,
        //    latches `st.faulted = true`, and causes ALL 6 dispatch paths to fail closed!
        {
            unsafe extern "system" fn failing_wait_fences(
                _dev: vk_ffi::VkDevice,
                _cnt: u32,
                _fences: *const vk_ffi::VkFence,
                _wait_all: vk_ffi::VkBool32,
                _timeout: u64,
            ) -> vk_ffi::VkResult {
                2 // VK_TIMEOUT
            }

            let log = Arc::new(Mutex::new(Vec::new()));
            let (mut vk, _) = mock_vk::build_mock_backend(16 * 1024 * 1024, Arc::clone(&log));
            let w = vk.upload_weight_region(&[0u8; 256]).unwrap();
            vk.rt.wait_fences = failing_wait_fences;

            let mut out = [0.0f32; 4];
            let err = vk
                .matvec_quant_multi_token(GgmlType::F32, &w, 0, 4, 4, 1, &[1.0; 4], &mut out)
                .expect_err("wait_fences timeout must fail closed");
            assert!(err.to_string().contains("vkWaitForFences"));
            assert_eq!(
                log.lock().unwrap().as_slice(),
                &[("device_wait_idle", 0xBB)],
                "submit_and_wait_locked failure must call vkDeviceWaitIdle before returning"
            );

            // Restore wait_fences and verify `st.faulted` keeps ALL 6 dispatch paths fail-closed!
            vk.rt.wait_fences = mock_vk::mock_wait_fences;
            assert!(vk
                .matvec_quant_multi_token(GgmlType::F32, &w, 0, 4, 4, 1, &[1.0; 4], &mut out)
                .unwrap_err()
                .to_string()
                .contains("faulted"));
            let mut out2 = [0.0f32; 4];
            assert!(vk
                .matvec_quant_batch(
                    &w,
                    &mut [
                        VulkanMatvecJob {
                            qtype: GgmlType::F32,
                            byte_offset: 0,
                            out_rows: 4,
                            in_cols: 4,
                            x: &[1.0; 4],
                            out: &mut out,
                        },
                        VulkanMatvecJob {
                            qtype: GgmlType::F32,
                            byte_offset: 64,
                            out_rows: 4,
                            in_cols: 4,
                            x: &[1.0; 4],
                            out: &mut out2,
                        },
                    ],
                )
                .unwrap_err()
                .to_string()
                .contains("faulted"));
            assert!(vk
                .matvec_quant_multi_token_batch(
                    &w,
                    1,
                    &[1.0; 4],
                    &mut [VulkanMultiTokenJob {
                        qtype: GgmlType::F32,
                        byte_offset: 0,
                        out_rows: 4,
                        in_cols: 4,
                        out_batch: &mut out,
                    }],
                )
                .unwrap_err()
                .to_string()
                .contains("faulted"));
            assert!(vk
                .fused_swiglu_ffn(
                    &w,
                    1,
                    &[1.0; 4],
                    (GgmlType::F32, 0, 4, 4),
                    (GgmlType::F32, 64, 4, 4),
                    (GgmlType::F32, 128, 4, 4),
                    &mut out,
                )
                .unwrap_err()
                .to_string()
                .contains("faulted"));
            assert!(vk
                .silu_mul_f32(&[1.0; 4], &[1.0; 4], &mut out)
                .unwrap_err()
                .to_string()
                .contains("faulted"));
            assert!(
                unsafe { vk.execute_single_cb(&[VulkanSingleCbOp::Barrier]) }
                    .unwrap_err()
                    .to_string()
                    .contains("faulted")
            );
            drop(w);
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn vulkan_loader_verifies_destructors_before_create_instance_and_create_device() {
        use std::ffi::{c_char, c_void, CStr};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Mutex};

        struct LoaderTestHarness {
            omitted_inst_sym: Option<&'static str>,
            omitted_dev_sym: Option<&'static str>,
            create_inst_calls: AtomicUsize,
            create_dev_calls: AtomicUsize,
            create_res_calls: AtomicUsize,
            destroy_log: Arc<Mutex<Vec<(&'static str, u64)>>>,
        }

        thread_local! {
            static HARNESS: std::cell::RefCell<Option<Arc<LoaderTestHarness>>> =
                const { std::cell::RefCell::new(None) };
        }

        unsafe extern "system" fn stub_create_inst(
            _ci: *const vk_ffi::VkInstanceCreateInfo,
            _alloc: *const c_void,
            out: *mut vk_ffi::VkInstance,
        ) -> vk_ffi::VkResult {
            let h = HARNESS.with(|c| c.borrow().clone()).unwrap();
            h.create_inst_calls.fetch_add(1, Ordering::SeqCst);
            *out = Box::into_raw(Box::new(mock_vk::MockVkInstanceState {
                destroy_log: Arc::clone(&h.destroy_log),
                tag: 0x51,
            }))
            .cast::<c_void>();
            vk_ffi::VK_SUCCESS
        }

        unsafe extern "system" fn stub_enum_phys(
            _inst: vk_ffi::VkInstance,
            cnt: *mut u32,
            devs: *mut vk_ffi::VkPhysicalDevice,
        ) -> vk_ffi::VkResult {
            *cnt = 1;
            if !devs.is_null() {
                *devs = (0x77usize) as *mut c_void;
            }
            vk_ffi::VK_SUCCESS
        }

        unsafe extern "system" fn stub_get_props(
            _phys: vk_ffi::VkPhysicalDevice,
            props: *mut vk_ffi::VkPhysicalDeviceProperties,
        ) {
            let mut p: vk_ffi::VkPhysicalDeviceProperties = std::mem::zeroed();
            p.apiVersion = vk_ffi::VK_API_VERSION_1_1;
            p.deviceType = 2; // VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU
            p.limits.maxComputeWorkGroupCount = [65535, 65535, 65535];
            p.limits.maxComputeWorkGroupSize = [1024, 1024, 64];
            p.limits.maxComputeWorkGroupInvocations = 1024;
            p.limits.maxComputeSharedMemorySize = 32768;
            p.limits.maxStorageBufferRange = 64 * 1024 * 1024;
            p.limits.nonCoherentAtomSize = 64;
            *props = p;
        }

        unsafe extern "system" fn stub_get_mem_props(
            _phys: vk_ffi::VkPhysicalDevice,
            mp: *mut vk_ffi::VkPhysicalDeviceMemoryProperties,
        ) {
            let mut m: vk_ffi::VkPhysicalDeviceMemoryProperties = std::mem::zeroed();
            m.memoryHeapCount = 1;
            m.memoryHeaps[0].size = 256 * 1024 * 1024;
            m.memoryHeaps[0].flags = vk_ffi::VK_MEMORY_HEAP_DEVICE_LOCAL_BIT;
            m.memoryTypeCount = 1;
            m.memoryTypes[0].heapIndex = 0;
            m.memoryTypes[0].propertyFlags = vk_ffi::VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT
                | vk_ffi::VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
            *mp = m;
        }

        unsafe extern "system" fn stub_get_qf_props(
            _phys: vk_ffi::VkPhysicalDevice,
            cnt: *mut u32,
            qfs: *mut vk_ffi::VkQueueFamilyProperties,
        ) {
            *cnt = 1;
            if !qfs.is_null() {
                let mut qf: vk_ffi::VkQueueFamilyProperties = std::mem::zeroed();
                qf.queueFlags = vk_ffi::VK_QUEUE_COMPUTE_BIT;
                qf.queueCount = 1;
                *qfs = qf;
            }
        }

        unsafe extern "system" fn stub_create_dev(
            _phys: vk_ffi::VkPhysicalDevice,
            _ci: *const vk_ffi::VkDeviceCreateInfo,
            _alloc: *const c_void,
            out: *mut vk_ffi::VkDevice,
        ) -> vk_ffi::VkResult {
            let h = HARNESS.with(|c| c.borrow().clone()).unwrap();
            h.create_dev_calls.fetch_add(1, Ordering::SeqCst);
            *out = mock_vk::MockVkDeviceState::new_boxed(0x61, Arc::clone(&h.destroy_log));
            vk_ffi::VK_SUCCESS
        }

        unsafe extern "system" fn stub_create_dsl(
            _dev: vk_ffi::VkDevice,
            _ci: *const vk_ffi::VkDescriptorSetLayoutCreateInfo,
            _alloc: *const c_void,
            out: *mut vk_ffi::VkDescriptorSetLayout,
        ) -> vk_ffi::VkResult {
            let h = HARNESS.with(|c| c.borrow().clone()).unwrap();
            h.create_res_calls.fetch_add(1, Ordering::SeqCst);
            *out = 0x301;
            vk_ffi::VK_SUCCESS
        }

        unsafe extern "system" fn stub_noop_fn() {}

        unsafe extern "system" fn stub_get_dev_proc(
            _dev: vk_ffi::VkDevice,
            name_ptr: *const c_char,
        ) -> *const c_void {
            let name = CStr::from_ptr(name_ptr).to_str().unwrap_or("");
            let h = HARNESS.with(|c| c.borrow().clone()).unwrap();
            if h.omitted_dev_sym == Some(name) {
                return std::ptr::null();
            }
            match name {
                "vkDestroyDevice" => mock_vk::mock_destroy_device as *const (),
                "vkDeviceWaitIdle" => mock_vk::mock_device_wait_idle as *const (),
                "vkDestroyShaderModule" => mock_vk::mock_destroy_sm as *const (),
                "vkDestroyDescriptorSetLayout" => mock_vk::mock_destroy_dsl as *const (),
                "vkDestroyPipelineLayout" => mock_vk::mock_destroy_pl as *const (),
                "vkDestroyPipeline" => mock_vk::mock_destroy_pipeline as *const (),
                "vkDestroyBuffer" => mock_vk::mock_destroy_buffer as *const (),
                "vkFreeMemory" => mock_vk::mock_free_mem as *const (),
                "vkUnmapMemory" => mock_vk::mock_unmap_mem as *const (),
                "vkDestroyCommandPool" => mock_vk::mock_destroy_cp as *const (),
                "vkDestroyDescriptorPool" => mock_vk::mock_destroy_dp as *const (),
                "vkDestroyFence" => mock_vk::mock_destroy_fence as *const (),
                "vkCreateDescriptorSetLayout" => stub_create_dsl as *const (),
                _ => stub_noop_fn as *const (),
            }
            .cast::<c_void>()
        }

        unsafe extern "system" fn stub_get_inst_proc(
            _inst: vk_ffi::VkInstance,
            name_ptr: *const c_char,
        ) -> *const c_void {
            let name = CStr::from_ptr(name_ptr).to_str().unwrap_or("");
            let h = HARNESS.with(|c| c.borrow().clone()).unwrap();
            if h.omitted_inst_sym == Some(name) {
                return std::ptr::null();
            }
            match name {
                "vkGetInstanceProcAddr" => stub_get_inst_proc as *const (),
                "vkCreateInstance" => stub_create_inst as *const (),
                "vkDestroyInstance" => mock_vk::mock_destroy_instance as *const (),
                "vkEnumeratePhysicalDevices" => stub_enum_phys as *const (),
                "vkGetPhysicalDeviceProperties" => stub_get_props as *const (),
                "vkGetPhysicalDeviceMemoryProperties" => stub_get_mem_props as *const (),
                "vkGetPhysicalDeviceQueueFamilyProperties" => stub_get_qf_props as *const (),
                "vkGetPhysicalDeviceProperties2" | "vkEnumerateDeviceExtensionProperties" => {
                    return std::ptr::null();
                }
                "vkCreateDevice" => stub_create_dev as *const (),
                "vkGetDeviceProcAddr" => stub_get_dev_proc as *const (),
                "vkDestroyDevice" => mock_vk::mock_destroy_device as *const (),
                "vkDeviceWaitIdle" => mock_vk::mock_device_wait_idle as *const (),
                "vkDestroyShaderModule" => mock_vk::mock_destroy_sm as *const (),
                "vkDestroyDescriptorSetLayout" => mock_vk::mock_destroy_dsl as *const (),
                "vkDestroyPipelineLayout" => mock_vk::mock_destroy_pl as *const (),
                "vkDestroyPipeline" => mock_vk::mock_destroy_pipeline as *const (),
                "vkDestroyBuffer" => mock_vk::mock_destroy_buffer as *const (),
                "vkFreeMemory" => mock_vk::mock_free_mem as *const (),
                "vkUnmapMemory" => mock_vk::mock_unmap_mem as *const (),
                "vkDestroyCommandPool" => mock_vk::mock_destroy_cp as *const (),
                "vkDestroyDescriptorPool" => mock_vk::mock_destroy_dp as *const (),
                "vkDestroyFence" => mock_vk::mock_destroy_fence as *const (),
                _ => stub_noop_fn as *const (),
            }
            .cast::<c_void>()
        }

        // 1. Missing `vkGetInstanceProcAddr` or `vkDestroyInstance` fails BEFORE `vkCreateInstance`!
        for missing_pre_inst in ["vkGetInstanceProcAddr", "vkDestroyInstance"] {
            let h = Arc::new(LoaderTestHarness {
                omitted_inst_sym: Some(missing_pre_inst),
                omitted_dev_sym: None,
                create_inst_calls: AtomicUsize::new(0),
                create_dev_calls: AtomicUsize::new(0),
                create_res_calls: AtomicUsize::new(0),
                destroy_log: Arc::new(Mutex::new(Vec::new())),
            });
            HARNESS.with(|c| *c.borrow_mut() = Some(Arc::clone(&h)));
            let res = unsafe {
                VulkanComputeBackend::new_on_device_with_loader(
                    0,
                    false,
                    vk_ffi::VulkanLibHandle::Mock,
                    stub_get_inst_proc,
                )
            };
            HARNESS.with(|c| *c.borrow_mut() = None);
            assert!(res.is_err(), "missing {missing_pre_inst} must fail closed");
            assert_eq!(
                h.create_inst_calls.load(Ordering::SeqCst),
                0,
                "vkCreateInstance must NOT be called when {missing_pre_inst} is missing"
            );
        }

        // 2. Missing `vkDestroyDevice` or ANY mandatory resource destructor on `vkGetInstanceProcAddr`
        //    fails BEFORE `vkCreateDevice` AND destroys `VkInstance` cleanly!
        let mandatory_destructors = [
            "vkDestroyDevice",
            "vkDeviceWaitIdle",
            "vkDestroyBuffer",
            "vkFreeMemory",
            "vkUnmapMemory",
            "vkDestroyCommandPool",
            "vkDestroyDescriptorPool",
            "vkDestroyDescriptorSetLayout",
            "vkDestroyPipeline",
            "vkDestroyPipelineLayout",
            "vkDestroyShaderModule",
            "vkDestroyFence",
        ];
        for missing_inst_dtor in mandatory_destructors {
            let h = Arc::new(LoaderTestHarness {
                omitted_inst_sym: Some(missing_inst_dtor),
                omitted_dev_sym: None,
                create_inst_calls: AtomicUsize::new(0),
                create_dev_calls: AtomicUsize::new(0),
                create_res_calls: AtomicUsize::new(0),
                destroy_log: Arc::new(Mutex::new(Vec::new())),
            });
            HARNESS.with(|c| *c.borrow_mut() = Some(Arc::clone(&h)));
            let res = unsafe {
                VulkanComputeBackend::new_on_device_with_loader(
                    0,
                    false,
                    vk_ffi::VulkanLibHandle::Mock,
                    stub_get_inst_proc,
                )
            };
            HARNESS.with(|c| *c.borrow_mut() = None);
            assert!(res.is_err(), "missing {missing_inst_dtor} must fail closed");
            assert_eq!(
                h.create_dev_calls.load(Ordering::SeqCst),
                0,
                "vkCreateDevice must NOT be called when {missing_inst_dtor} is missing on instance"
            );
            assert_eq!(
                *h.destroy_log.lock().unwrap(),
                vec![("instance", 0x51)],
                "created VkInstance must be destroyed cleanly when {missing_inst_dtor} is missing"
            );
        }

        // 3. Missing any destructor on `vkGetDeviceProcAddr` fails BEFORE creating any device resource
        //    and destroys `VkDevice` + `VkInstance` cleanly!
        for missing_dev_dtor in mandatory_destructors {
            let h = Arc::new(LoaderTestHarness {
                omitted_inst_sym: None,
                omitted_dev_sym: Some(missing_dev_dtor),
                create_inst_calls: AtomicUsize::new(0),
                create_dev_calls: AtomicUsize::new(0),
                create_res_calls: AtomicUsize::new(0),
                destroy_log: Arc::new(Mutex::new(Vec::new())),
            });
            HARNESS.with(|c| *c.borrow_mut() = Some(Arc::clone(&h)));
            let res = unsafe {
                VulkanComputeBackend::new_on_device_with_loader(
                    0,
                    false,
                    vk_ffi::VulkanLibHandle::Mock,
                    stub_get_inst_proc,
                )
            };
            HARNESS.with(|c| *c.borrow_mut() = None);
            assert!(
                res.is_err(),
                "missing device {missing_dev_dtor} must fail closed"
            );
            assert_eq!(
                h.create_res_calls.load(Ordering::SeqCst),
                0,
                "zero device resources may be created when {missing_dev_dtor} is missing on device"
            );
            let log = h.destroy_log.lock().unwrap().clone();
            assert!(
                log.contains(&("device", 0x61)) && log.contains(&("instance", 0x51)),
                "device and instance must both be destroyed when {missing_dev_dtor} fails: {log:?}"
            );
        }
    }

    #[test]
    fn canonical_cpu_vulkan_smoke_vector_retains_expected_token_ids_and_content() {
        let report = verify_canonical_cpu_vulkan_smoke_vector()
            .expect("canonical CPU/Vulkan smoke vector must succeed");
        assert_eq!(report.token_ids, vec![3, 1]);
        assert_eq!(report.content, "391");
    }
}
