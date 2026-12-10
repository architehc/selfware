//! Zero-dependency pure-Rust Vulkan 1.1+ Compute GPU backend & binary SPIR-V 1.3
//! shader emitter for Android (Qualcomm Adreno, ARM Immortalis/Mali, Samsung
//! Xclipse RDNA, Google Tensor PowerVR) and Linux GPUs.
//!
//! # Architecture
//! - **Zero external Cargo crates:** dynamically loads `libvulkan.so` (Android)
//!   or `libvulkan.so.1` (Linux) via `libc::dlopen` + `vkGetInstanceProcAddr` —
//!   avoiding Android SELinux OpenCL linker restrictions and keeping `Cargo.toml`
//!   completely dependency-free.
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

#[cfg(unix)]
use anyhow::ensure;
use anyhow::{bail, Result};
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
    /// Maximum compute shared memory size in bytes (`limits.maxComputeSharedMemorySize`).
    pub max_compute_shared_memory_size: u32,
    /// Queue family index supporting `VK_QUEUE_COMPUTE_BIT`.
    pub compute_queue_family: u32,
}

impl VulkanDeviceInfo {
    /// Returns `true` when this device is a software/CPU Vulkan emulator (SwiftShader, llvmpipe).
    pub fn is_software_rasterizer(&self) -> bool {
        if self.device_type == 4 {
            return true;
        }
        let lower = self.name.to_ascii_lowercase();
        lower.contains("swiftshader")
            || lower.contains("llvmpipe")
            || lower.contains("lavapipe")
            || lower.contains("software")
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
    /// `out[r] = dot(dequant_lloyd(KV_q2_0[r]), x)` (`18 B / 64` elems, TurboQuant 2-bit Lloyd-Max KV).
    KvDotQ2_0Lloyd,
}

impl VulkanKernelKind {
    /// All compiled Vulkan compute pipelines emitted by [`spirv`].
    pub const ALL: [Self; 20] = [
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
        Self::KvDotQ2_0Lloyd,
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
            Self::KvDotQ2_0Lloyd => spirv::emit_kv_dot_q2_0_lloyd_spirv(),
        }
    }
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
    const OP_COMPOSITE_EXTRACT: u16 = 81;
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
    const OP_LOGICAL_AND: u16 = 167;
    const OP_SELECT: u16 = 169;
    const OP_IEQUAL: u16 = 170;
    const OP_INOT_EQUAL: u16 = 171;
    const OP_UGREATER_THAN_EQUAL: u16 = 175;
    const OP_ULESS_THAN: u16 = 177;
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
    const GLSL_EXP: u32 = 27;
    const GLSL_INVERSE_SQRT: u32 = 32;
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
                | OP_COMPOSITE_EXTRACT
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
                | OP_LOGICAL_AND
                | OP_SELECT
                | OP_IEQUAL
                | OP_INOT_EQUAL
                | OP_UGREATER_THAN_EQUAL
                | OP_ULESS_THAN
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
}

// ===========================================================================
// Dynamic Vulkan 1.1+ C ABI Loader & Compute Runtime (Unix / Android)
// ===========================================================================

#[cfg(unix)]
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
    pub const VK_BUFFER_USAGE_STORAGE_BUFFER_BIT: VkFlags = 0x0000_0020;
    pub const VK_SHADER_STAGE_COMPUTE_BIT: VkFlags = 0x0000_0020;
    pub const VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT: VkFlags = 0x0000_0800;
    pub const VK_ACCESS_SHADER_READ_BIT: VkFlags = 0x0000_0020;
    pub const VK_ACCESS_SHADER_WRITE_BIT: VkFlags = 0x0000_0040;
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
    pub struct VkMemoryBarrier {
        pub sType: VkStructureType,
        pub pNext: *const c_void,
        pub srcAccessMask: VkFlags,
        pub dstAccessMask: VkFlags,
    }

    pub type PfnGetInstanceProcAddr =
        unsafe extern "C" fn(VkInstance, *const c_char) -> *const c_void;
    pub type PfnGetDeviceProcAddr = unsafe extern "C" fn(VkDevice, *const c_char) -> *const c_void;
    pub type PfnCreateInstance = unsafe extern "C" fn(
        *const VkInstanceCreateInfo,
        *const c_void,
        *mut VkInstance,
    ) -> VkResult;
    pub type PfnDestroyInstance = unsafe extern "C" fn(VkInstance, *const c_void);
    pub type PfnEnumeratePhysicalDevices =
        unsafe extern "C" fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> VkResult;
    pub type PfnGetPhysicalDeviceProperties =
        unsafe extern "C" fn(VkPhysicalDevice, *mut VkPhysicalDeviceProperties);
    pub type PfnGetPhysicalDeviceProperties2 =
        unsafe extern "C" fn(VkPhysicalDevice, *mut VkPhysicalDeviceProperties2);
    pub type PfnGetPhysicalDeviceMemoryProperties =
        unsafe extern "C" fn(VkPhysicalDevice, *mut VkPhysicalDeviceMemoryProperties);
    pub type PfnGetPhysicalDeviceQueueFamilyProperties =
        unsafe extern "C" fn(VkPhysicalDevice, *mut u32, *mut VkQueueFamilyProperties);
    pub type PfnCreateDevice = unsafe extern "C" fn(
        VkPhysicalDevice,
        *const VkDeviceCreateInfo,
        *const c_void,
        *mut VkDevice,
    ) -> VkResult;
    pub type PfnDestroyDevice = unsafe extern "C" fn(VkDevice, *const c_void);
    pub type PfnGetDeviceQueue = unsafe extern "C" fn(VkDevice, u32, u32, *mut VkQueue);
    pub type PfnCreateShaderModule = unsafe extern "C" fn(
        VkDevice,
        *const VkShaderModuleCreateInfo,
        *const c_void,
        *mut VkShaderModule,
    ) -> VkResult;
    pub type PfnDestroyShaderModule = unsafe extern "C" fn(VkDevice, VkShaderModule, *const c_void);
    pub type PfnCreateDescriptorSetLayout = unsafe extern "C" fn(
        VkDevice,
        *const VkDescriptorSetLayoutCreateInfo,
        *const c_void,
        *mut VkDescriptorSetLayout,
    ) -> VkResult;
    pub type PfnDestroyDescriptorSetLayout =
        unsafe extern "C" fn(VkDevice, VkDescriptorSetLayout, *const c_void);
    pub type PfnCreatePipelineLayout = unsafe extern "C" fn(
        VkDevice,
        *const VkPipelineLayoutCreateInfo,
        *const c_void,
        *mut VkPipelineLayout,
    ) -> VkResult;
    pub type PfnDestroyPipelineLayout =
        unsafe extern "C" fn(VkDevice, VkPipelineLayout, *const c_void);
    pub type PfnCreateComputePipelines = unsafe extern "C" fn(
        VkDevice,
        VkPipelineCache,
        u32,
        *const VkComputePipelineCreateInfo,
        *const c_void,
        *mut VkPipeline,
    ) -> VkResult;
    pub type PfnDestroyPipeline = unsafe extern "C" fn(VkDevice, VkPipeline, *const c_void);
    pub type PfnCreateBuffer = unsafe extern "C" fn(
        VkDevice,
        *const VkBufferCreateInfo,
        *const c_void,
        *mut VkBuffer,
    ) -> VkResult;
    pub type PfnDestroyBuffer = unsafe extern "C" fn(VkDevice, VkBuffer, *const c_void);
    pub type PfnGetBufferMemoryRequirements =
        unsafe extern "C" fn(VkDevice, VkBuffer, *mut VkMemoryRequirements);
    pub type PfnAllocateMemory = unsafe extern "C" fn(
        VkDevice,
        *const VkMemoryAllocateInfo,
        *const c_void,
        *mut VkDeviceMemory,
    ) -> VkResult;
    pub type PfnFreeMemory = unsafe extern "C" fn(VkDevice, VkDeviceMemory, *const c_void);
    pub type PfnBindBufferMemory =
        unsafe extern "C" fn(VkDevice, VkBuffer, VkDeviceMemory, VkDeviceSize) -> VkResult;
    pub type PfnMapMemory = unsafe extern "C" fn(
        VkDevice,
        VkDeviceMemory,
        VkDeviceSize,
        VkDeviceSize,
        VkFlags,
        *mut *mut c_void,
    ) -> VkResult;
    pub type PfnUnmapMemory = unsafe extern "C" fn(VkDevice, VkDeviceMemory);
    pub type PfnFlushOrInvalidateMappedMemoryRanges =
        unsafe extern "C" fn(VkDevice, u32, *const VkMappedMemoryRange) -> VkResult;
    pub type PfnCreateCommandPool = unsafe extern "C" fn(
        VkDevice,
        *const VkCommandPoolCreateInfo,
        *const c_void,
        *mut VkCommandPool,
    ) -> VkResult;
    pub type PfnDestroyCommandPool = unsafe extern "C" fn(VkDevice, VkCommandPool, *const c_void);
    pub type PfnAllocateCommandBuffers = unsafe extern "C" fn(
        VkDevice,
        *const VkCommandBufferAllocateInfo,
        *mut VkCommandBuffer,
    ) -> VkResult;
    pub type PfnBeginCommandBuffer =
        unsafe extern "C" fn(VkCommandBuffer, *const VkCommandBufferBeginInfo) -> VkResult;
    pub type PfnEndCommandBuffer = unsafe extern "C" fn(VkCommandBuffer) -> VkResult;
    pub type PfnResetCommandBuffer = unsafe extern "C" fn(VkCommandBuffer, VkFlags) -> VkResult;
    pub type PfnCmdBindPipeline = unsafe extern "C" fn(VkCommandBuffer, i32, VkPipeline);
    pub type PfnCmdBindDescriptorSets = unsafe extern "C" fn(
        VkCommandBuffer,
        i32,
        VkPipelineLayout,
        u32,
        u32,
        *const VkDescriptorSet,
        u32,
        *const u32,
    );
    pub type PfnCmdPushConstants =
        unsafe extern "C" fn(VkCommandBuffer, VkPipelineLayout, VkFlags, u32, u32, *const c_void);
    pub type PfnCmdDispatch = unsafe extern "C" fn(VkCommandBuffer, u32, u32, u32);
    pub type PfnCmdPipelineBarrier = unsafe extern "C" fn(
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
    pub type PfnCreateDescriptorPool = unsafe extern "C" fn(
        VkDevice,
        *const VkDescriptorPoolCreateInfo,
        *const c_void,
        *mut VkDescriptorPool,
    ) -> VkResult;
    pub type PfnDestroyDescriptorPool =
        unsafe extern "C" fn(VkDevice, VkDescriptorPool, *const c_void);
    pub type PfnAllocateDescriptorSets = unsafe extern "C" fn(
        VkDevice,
        *const VkDescriptorSetAllocateInfo,
        *mut VkDescriptorSet,
    ) -> VkResult;
    pub type PfnUpdateDescriptorSets =
        unsafe extern "C" fn(VkDevice, u32, *const VkWriteDescriptorSet, u32, *const c_void);
    pub type PfnCreateFence = unsafe extern "C" fn(
        VkDevice,
        *const VkFenceCreateInfo,
        *const c_void,
        *mut VkFence,
    ) -> VkResult;
    pub type PfnDestroyFence = unsafe extern "C" fn(VkDevice, VkFence, *const c_void);
    pub type PfnWaitForFences =
        unsafe extern "C" fn(VkDevice, u32, *const VkFence, VkBool32, u64) -> VkResult;
    pub type PfnResetFences = unsafe extern "C" fn(VkDevice, u32, *const VkFence) -> VkResult;
    pub type PfnQueueSubmit =
        unsafe extern "C" fn(VkQueue, u32, *const VkSubmitInfo, VkFence) -> VkResult;
    pub type PfnDeviceWaitIdle = unsafe extern "C" fn(VkDevice) -> VkResult;

    pub unsafe fn open_vulkan_library() -> Option<(*mut c_void, PfnGetInstanceProcAddr)> {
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
                return Some((handle, get_proc));
            }
            libc::dlclose(handle);
        }
        None
    }

    pub fn c_char_buf_to_string(buf: &[c_char]) -> String {
        let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        let bytes: Vec<u8> = buf[..len].iter().map(|&b| b as u8).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Host-visible Vulkan storage buffer (zero-copy UMA on Android mobile GPUs).
#[cfg(unix)]
struct VulkanStorageBuffer {
    buffer: vk_ffi::VkBuffer,
    memory: vk_ffi::VkDeviceMemory,
    mapped: *mut std::ffi::c_void,
    size_bytes: u64,
    coherent: bool,
}

/// Persistent GPU-resident GGUF weight slab split into `<= maxStorageBufferRange`
/// chunks (`<= 2 GiB - 4 KiB` so all in-shader `u32` byte offsets are overflow-free).
///
/// Drop order invariant: must be dropped **before** the [`VulkanComputeBackend`]
/// that created it (enforced automatically by field order in `GpuComputeExecutor::Vulkan`).
pub struct VulkanWeightRegion {
    #[cfg(unix)]
    chunks: Vec<VulkanStorageBuffer>,
    #[cfg(unix)]
    device: vk_ffi::VkDevice,
    #[cfg(unix)]
    unmap_memory: vk_ffi::PfnUnmapMemory,
    #[cfg(unix)]
    destroy_buffer: vk_ffi::PfnDestroyBuffer,
    #[cfg(unix)]
    free_memory: vk_ffi::PfnFreeMemory,
    chunk_cap: usize,
    byte_len: usize,
    unified_memory: bool,
}

#[cfg(unix)]
unsafe impl Send for VulkanWeightRegion {}
#[cfg(unix)]
unsafe impl Sync for VulkanWeightRegion {}

#[cfg(unix)]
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
        #[cfg(unix)]
        {
            self.chunks.len()
        }
        #[cfg(not(unix))]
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

    #[cfg(unix)]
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
#[cfg(unix)]
const VULKAN_MAX_BATCH_SETS: usize = 16;

/// Mutable command recording and persistent scratch buffer state serialized behind a `Mutex`.
#[cfg(unix)]
struct VulkanDispatchState {
    desc_sets: Vec<vk_ffi::VkDescriptorSet>,
    /// Cached `(binding0, binding1, binding2)` buffers per descriptor set slot so steady-state
    /// inference skips redundant `vkUpdateDescriptorSets` driver calls (99.9%+ cache hit rate).
    desc_cache:
        [Option<(vk_ffi::VkBuffer, vk_ffi::VkBuffer, vk_ffi::VkBuffer)>; VULKAN_MAX_BATCH_SETS],
    cmd_buf: vk_ffi::VkCommandBuffer,
    fence: vk_ffi::VkFence,
    x_buf: Option<VulkanStorageBuffer>,
    out_buf: Option<VulkanStorageBuffer>,
    gate_buf: Option<VulkanStorageBuffer>,
    up_buf: Option<VulkanStorageBuffer>,
    act_buf: Option<VulkanStorageBuffer>,
    aux0_buf: Option<VulkanStorageBuffer>,
    aux1_buf: Option<VulkanStorageBuffer>,
}

/// Pure-Rust zero-dependency Vulkan 1.1+ GPU compute backend.
pub struct VulkanComputeBackend {
    info: VulkanDeviceInfo,
    #[cfg(unix)]
    rt: VulkanRuntimeInner,
}

#[cfg(unix)]
struct VulkanRuntimeInner {
    lib_handle: *mut std::ffi::c_void,
    instance: vk_ffi::VkInstance,
    device: vk_ffi::VkDevice,
    queue: vk_ffi::VkQueue,
    mem_props: vk_ffi::VkPhysicalDeviceMemoryProperties,
    non_coherent_atom: u64,
    desc_set_layout: vk_ffi::VkDescriptorSetLayout,
    pipeline_layout: vk_ffi::VkPipelineLayout,
    desc_pool: vk_ffi::VkDescriptorPool,
    cmd_pool: vk_ffi::VkCommandPool,
    iq3s_grid_buf: VulkanStorageBuffer,
    dispatch: std::sync::Mutex<VulkanDispatchState>,
    pipelines: std::collections::HashMap<VulkanKernelKind, vk_ffi::VkPipeline>,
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
    destroy_desc_pool: vk_ffi::PfnDestroyDescriptorPool,
    update_desc_sets: vk_ffi::PfnUpdateDescriptorSets,
    destroy_fence: vk_ffi::PfnDestroyFence,
    wait_fences: vk_ffi::PfnWaitForFences,
    reset_fences: vk_ffi::PfnResetFences,
    queue_submit: vk_ffi::PfnQueueSubmit,
    device_wait_idle: vk_ffi::PfnDeviceWaitIdle,
}

#[cfg(unix)]
unsafe impl Send for VulkanComputeBackend {}
#[cfg(unix)]
unsafe impl Sync for VulkanComputeBackend {}

#[cfg(unix)]
impl Drop for VulkanRuntimeInner {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.device_wait_idle)(self.device);
            let free_buf = |buf: VulkanStorageBuffer| {
                (self.unmap_memory)(self.device, buf.memory);
                (self.destroy_buffer)(self.device, buf.buffer, std::ptr::null());
                (self.free_memory)(self.device, buf.memory, std::ptr::null());
            };
            if let Ok(mut st) = self.dispatch.lock() {
                if let Some(b) = st.x_buf.take() {
                    free_buf(b);
                }
                if let Some(b) = st.out_buf.take() {
                    free_buf(b);
                }
                if let Some(b) = st.gate_buf.take() {
                    free_buf(b);
                }
                if let Some(b) = st.up_buf.take() {
                    free_buf(b);
                }
                if let Some(b) = st.act_buf.take() {
                    free_buf(b);
                }
                if let Some(b) = st.aux0_buf.take() {
                    free_buf(b);
                }
                if let Some(b) = st.aux1_buf.take() {
                    free_buf(b);
                }
                (self.destroy_fence)(self.device, st.fence, std::ptr::null());
            }
            (self.unmap_memory)(self.device, self.iq3s_grid_buf.memory);
            (self.destroy_buffer)(self.device, self.iq3s_grid_buf.buffer, std::ptr::null());
            (self.free_memory)(self.device, self.iq3s_grid_buf.memory, std::ptr::null());
            for (_, pipe) in self.pipelines.drain() {
                (self.destroy_pipeline)(self.device, pipe, std::ptr::null());
            }
            (self.destroy_cmd_pool)(self.device, self.cmd_pool, std::ptr::null());
            (self.destroy_desc_pool)(self.device, self.desc_pool, std::ptr::null());
            (self.destroy_pipeline_layout)(self.device, self.pipeline_layout, std::ptr::null());
            (self.destroy_desc_set_layout)(self.device, self.desc_set_layout, std::ptr::null());
            (self.destroy_device)(self.device, std::ptr::null());
            (self.destroy_instance)(self.instance, std::ptr::null());
            libc::dlclose(self.lib_handle);
        }
    }
}

impl VulkanComputeBackend {
    /// Probe the host for usable Vulkan 1.1+ hardware compute GPUs without side effects.
    pub fn probe() -> VulkanProbeStatus {
        #[cfg(not(unix))]
        {
            VulkanProbeStatus::Unavailable(
                "Vulkan dynamic loader is currently enabled on Unix/Android targets".into(),
            )
        }
        #[cfg(unix)]
        {
            Self::probe_unix()
        }
    }

    /// Initialize the default (best-ranked) hardware Vulkan 1.1+ compute GPU on this host.
    pub fn try_new() -> Result<Self> {
        #[cfg(not(unix))]
        {
            bail!("Vulkan compute backend is not enabled on this target")
        }
        #[cfg(unix)]
        {
            let allow_cpu = std::env::var("SELFWARE_VULKAN_ALLOW_CPU")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            let devs = match Self::probe_unix() {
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
    #[cfg(not(unix))]
    pub fn new_on_device(_ordinal: usize) -> Result<Self> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Initialize a specific Vulkan physical device ordinal with explicit subgroup control.
    #[cfg(not(unix))]
    pub fn new_on_device_with_subgroups(_ordinal: usize, _allow_subgroups: bool) -> Result<Self> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Initialize a specific Vulkan physical device ordinal and pre-compile all SPIR-V compute pipelines.
    #[cfg(unix)]
    pub fn new_on_device(ordinal: usize) -> Result<Self> {
        Self::new_on_device_with_subgroups(ordinal, true)
    }

    /// Initialize a specific Vulkan physical device ordinal with explicit subgroup control.
    #[cfg(unix)]
    pub fn new_on_device_with_subgroups(ordinal: usize, allow_subgroups: bool) -> Result<Self> {
        use std::ffi::{c_void, CStr};
        use std::ptr;
        use vk_ffi::*;

        unsafe {
            let (lib_handle, get_inst_proc) = open_vulkan_library()
                .ok_or_else(|| anyhow::anyhow!("libvulkan not found via dlopen"))?;

            macro_rules! load_inst {
                ($inst:expr, $name:literal, $ty:ty) => {{
                    let p = get_inst_proc($inst, $name.as_ptr());
                    if p.is_null() {
                        libc::dlclose(lib_handle);
                        bail!("missing Vulkan symbol {:?}", $name);
                    }
                    std::mem::transmute::<*const c_void, $ty>(p)
                }};
            }

            let create_inst: PfnCreateInstance =
                load_inst!(ptr::null_mut(), c"vkCreateInstance", PfnCreateInstance);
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
                libc::dlclose(lib_handle);
                bail!("vkCreateInstance failed with VkResult={res}");
            }

            let destroy_instance: PfnDestroyInstance =
                load_inst!(instance, c"vkDestroyInstance", PfnDestroyInstance);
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
            let get_props2_raw =
                get_inst_proc(instance, c"vkGetPhysicalDeviceProperties2".as_ptr());

            let mut dev_count = 0u32;
            let _ = enum_phys(instance, &mut dev_count, ptr::null_mut());
            if dev_count == 0 || ordinal >= dev_count as usize {
                destroy_instance(instance, ptr::null());
                libc::dlclose(lib_handle);
                bail!("Vulkan device ordinal {ordinal} out of range (found {dev_count})");
            }
            let mut phys_devs = vec![ptr::null_mut(); dev_count as usize];
            let res = enum_phys(instance, &mut dev_count, phys_devs.as_mut_ptr());
            if res != VK_SUCCESS {
                destroy_instance(instance, ptr::null());
                libc::dlclose(lib_handle);
                bail!("vkEnumeratePhysicalDevices failed ({res})");
            }
            let phys = phys_devs[ordinal];

            let (info, mem_props, non_coherent_atom) = inspect_physical_device(
                ordinal,
                phys,
                get_props,
                get_props2_raw,
                get_mem_props,
                get_qf_props,
            )
            .ok_or_else(|| {
                destroy_instance(instance, ptr::null());
                libc::dlclose(lib_handle);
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
                destroy_instance(instance, ptr::null());
                libc::dlclose(lib_handle);
                bail!("vkCreateDevice failed ({res})");
            }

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
            let get_queue: PfnGetDeviceQueue = load_dev!(c"vkGetDeviceQueue", PfnGetDeviceQueue);
            let create_shader: PfnCreateShaderModule =
                load_dev!(c"vkCreateShaderModule", PfnCreateShaderModule);
            let destroy_shader_module: PfnDestroyShaderModule =
                load_dev!(c"vkDestroyShaderModule", PfnDestroyShaderModule);
            let create_dsl: PfnCreateDescriptorSetLayout =
                load_dev!(c"vkCreateDescriptorSetLayout", PfnCreateDescriptorSetLayout);
            let destroy_desc_set_layout: PfnDestroyDescriptorSetLayout = load_dev!(
                c"vkDestroyDescriptorSetLayout",
                PfnDestroyDescriptorSetLayout
            );
            let create_pl: PfnCreatePipelineLayout =
                load_dev!(c"vkCreatePipelineLayout", PfnCreatePipelineLayout);
            let destroy_pipeline_layout: PfnDestroyPipelineLayout =
                load_dev!(c"vkDestroyPipelineLayout", PfnDestroyPipelineLayout);
            let create_cp: PfnCreateComputePipelines =
                load_dev!(c"vkCreateComputePipelines", PfnCreateComputePipelines);
            let destroy_pipeline: PfnDestroyPipeline =
                load_dev!(c"vkDestroyPipeline", PfnDestroyPipeline);
            let create_buffer: PfnCreateBuffer = load_dev!(c"vkCreateBuffer", PfnCreateBuffer);
            let destroy_buffer: PfnDestroyBuffer = load_dev!(c"vkDestroyBuffer", PfnDestroyBuffer);
            let get_buf_mem_reqs: PfnGetBufferMemoryRequirements = load_dev!(
                c"vkGetBufferMemoryRequirements",
                PfnGetBufferMemoryRequirements
            );
            let allocate_memory: PfnAllocateMemory =
                load_dev!(c"vkAllocateMemory", PfnAllocateMemory);
            let free_memory: PfnFreeMemory = load_dev!(c"vkFreeMemory", PfnFreeMemory);
            let bind_buffer_memory: PfnBindBufferMemory =
                load_dev!(c"vkBindBufferMemory", PfnBindBufferMemory);
            let map_memory: PfnMapMemory = load_dev!(c"vkMapMemory", PfnMapMemory);
            let unmap_memory: PfnUnmapMemory = load_dev!(c"vkUnmapMemory", PfnUnmapMemory);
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
            let create_dp: PfnCreateDescriptorPool =
                load_dev!(c"vkCreateDescriptorPool", PfnCreateDescriptorPool);
            let destroy_desc_pool: PfnDestroyDescriptorPool =
                load_dev!(c"vkDestroyDescriptorPool", PfnDestroyDescriptorPool);
            let alloc_ds: PfnAllocateDescriptorSets =
                load_dev!(c"vkAllocateDescriptorSets", PfnAllocateDescriptorSets);
            let update_desc_sets: PfnUpdateDescriptorSets =
                load_dev!(c"vkUpdateDescriptorSets", PfnUpdateDescriptorSets);
            let create_fence: PfnCreateFence = load_dev!(c"vkCreateFence", PfnCreateFence);
            let destroy_fence: PfnDestroyFence = load_dev!(c"vkDestroyFence", PfnDestroyFence);
            let wait_fences: PfnWaitForFences = load_dev!(c"vkWaitForFences", PfnWaitForFences);
            let reset_fences: PfnResetFences = load_dev!(c"vkResetFences", PfnResetFences);
            let queue_submit: PfnQueueSubmit = load_dev!(c"vkQueueSubmit", PfnQueueSubmit);
            let device_wait_idle: PfnDeviceWaitIdle =
                load_dev!(c"vkDeviceWaitIdle", PfnDeviceWaitIdle);

            let mut queue: VkQueue = ptr::null_mut();
            get_queue(device, info.compute_queue_family, 0, &mut queue);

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
                create_dsl(device, &dsl_ci, ptr::null(), &mut desc_set_layout) == VK_SUCCESS,
                "vkCreateDescriptorSetLayout failed"
            );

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
                create_pl(device, &pl_ci, ptr::null(), &mut pipeline_layout) == VK_SUCCESS,
                "vkCreatePipelineLayout failed"
            );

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
                create_dp(device, &dp_ci, ptr::null(), &mut desc_pool) == VK_SUCCESS,
                "vkCreateDescriptorPool failed"
            );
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
                create_cpool(device, &cp_ci, ptr::null(), &mut cmd_pool) == VK_SUCCESS,
                "vkCreateCommandPool failed"
            );
            let cb_ai = VkCommandBufferAllocateInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
                pNext: ptr::null(),
                commandPool: cmd_pool,
                level: 0,
                commandBufferCount: 1,
            };
            let mut cmd_buf: VkCommandBuffer = ptr::null_mut();
            ensure!(
                alloc_cb(device, &cb_ai, &mut cmd_buf) == VK_SUCCESS,
                "vkAllocateCommandBuffers failed"
            );

            let fence_ci = VkFenceCreateInfo {
                sType: VK_STRUCTURE_TYPE_FENCE_CREATE_INFO,
                pNext: ptr::null(),
                flags: 0,
            };
            let mut fence: VkFence = 0;
            ensure!(
                create_fence(device, &fence_ci, ptr::null(), &mut fence) == VK_SUCCESS,
                "vkCreateFence failed"
            );

            // Compile all 19 pure-Rust SPIR-V 1.3 compute pipelines upfront.
            // Uses SPIR-V 1.3 `OpGroupNonUniformFAdd` subgroup reductions when the device
            // advertises arithmetic subgroup support with `subgroup_size in 4..=64` dividing 64,
            // falling back cleanly to static unrolled workgroup reductions if a driver rejects it.
            let disable_sg = !allow_subgroups
                || std::env::var("SELFWARE_VULKAN_NO_SUBGROUPS")
                    .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
            let want_subgroups = !disable_sg && info.should_use_subgroups();
            let mut pipelines = std::collections::HashMap::new();
            let entry_name: &CStr = c"main";
            for kind in VulkanKernelKind::ALL {
                let compile_pipe = |use_sg: bool| -> Result<VkPipeline> {
                    let code = kind.emit_spirv_with_subgroups(use_sg);
                    let sm_ci = VkShaderModuleCreateInfo {
                        sType: VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
                        pNext: ptr::null(),
                        flags: 0,
                        codeSize: code.len() * 4,
                        pCode: code.as_ptr(),
                    };
                    let mut sm: VkShaderModule = 0;
                    ensure!(
                        create_shader(device, &sm_ci, ptr::null(), &mut sm) == VK_SUCCESS,
                        "vkCreateShaderModule failed for {kind:?} (sg={use_sg})"
                    );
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
                    ensure!(
                        cres == VK_SUCCESS,
                        "vkCreateComputePipelines failed for {kind:?} (sg={use_sg}, VkResult={cres})"
                    );
                    Ok(pipe)
                };
                let pipe = if want_subgroups {
                    compile_pipe(true).or_else(|_| compile_pipe(false))?
                } else {
                    compile_pipe(false)?
                };
                pipelines.insert(kind, pipe);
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
            let iq3s_grid_buf = alloc_host_buffer_raw(
                device,
                &mem_props,
                non_coherent_atom,
                create_buffer,
                destroy_buffer,
                get_buf_mem_reqs,
                allocate_memory,
                free_memory,
                bind_buffer_memory,
                map_memory,
                grid_bytes.len() as u64,
            )?;
            ptr::copy_nonoverlapping(
                grid_bytes.as_ptr(),
                iq3s_grid_buf.mapped.cast::<u8>(),
                grid_bytes.len(),
            );
            if !iq3s_grid_buf.coherent {
                let range = VkMappedMemoryRange {
                    sType: VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                    pNext: ptr::null(),
                    memory: iq3s_grid_buf.memory,
                    offset: 0,
                    size: VK_WHOLE_SIZE,
                };
                let _ = flush_mem(device, 1, &range);
            }

            Ok(Self {
                info,
                rt: VulkanRuntimeInner {
                    lib_handle,
                    instance,
                    device,
                    queue,
                    mem_props,
                    non_coherent_atom,
                    desc_set_layout,
                    pipeline_layout,
                    desc_pool,
                    cmd_pool,
                    iq3s_grid_buf,
                    dispatch: std::sync::Mutex::new(VulkanDispatchState {
                        desc_sets,
                        desc_cache: [None; VULKAN_MAX_BATCH_SETS],
                        cmd_buf,
                        fence,
                        x_buf: None,
                        out_buf: None,
                        gate_buf: None,
                        up_buf: None,
                        act_buf: None,
                        aux0_buf: None,
                        aux1_buf: None,
                    }),
                    pipelines,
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
                    destroy_desc_pool,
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

    /// Returns `true` when this backend provides a native SPIR-V compute matvec for `qtype`.
    pub fn supports_qtype(qtype: GgmlType) -> bool {
        VulkanKernelKind::matvec_for_ggml(qtype).is_some()
    }

    /// Returns `true` when this live Vulkan device supports `qtype` without a driver quirk guard.
    pub fn supports_qtype_for_device(&self, qtype: GgmlType) -> bool {
        self.info.supports_qtype_without_quirk(qtype)
    }

    #[cfg(unix)]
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
    #[cfg(not(unix))]
    pub fn upload_weight_region(&self, _raw_bytes: &[u8]) -> Result<VulkanWeightRegion> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Upload a full GGUF weight slab into persistent Vulkan storage buffer chunk(s)
    /// (`<= maxStorageBufferRange`, `<= 2 GiB - 4 KiB` per chunk).
    #[cfg(unix)]
    pub fn upload_weight_region(&self, raw_bytes: &[u8]) -> Result<VulkanWeightRegion> {
        ensure!(
            !raw_bytes.is_empty(),
            "Vulkan weight region must be non-empty"
        );
        // Cap each chunk to <= 2 GiB - 4 KiB so in-shader u32 byte offsets can never overflow.
        let max_range = (self.info.max_storage_buffer_range as usize).min(0x7FFF_F000);
        let chunk_cap = (max_range & !4095).max(4096);
        let mut chunks = Vec::with_capacity(raw_bytes.len().div_ceil(chunk_cap));

        let mut offset = 0usize;
        while offset < raw_bytes.len() {
            let end = (offset + chunk_cap).min(raw_bytes.len());
            let slice = &raw_bytes[offset..end];
            let buf = match self.alloc_host_buffer(slice.len() as u64) {
                Ok(b) => b,
                Err(err) => {
                    for prev in chunks {
                        self.free_host_buffer(prev);
                    }
                    return Err(err);
                }
            };
            unsafe {
                std::ptr::copy_nonoverlapping(slice.as_ptr(), buf.mapped.cast::<u8>(), slice.len());
                self.flush_if_needed(&buf);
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
    #[cfg(not(unix))]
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
    #[cfg(unix)]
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
    #[cfg(not(unix))]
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
    #[cfg(unix)]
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
        ensure!(
            x_batch.len() == batch_size * in_cols && out_batch.len() == batch_size * out_rows,
            "Vulkan multi-token matvec length mismatch"
        );
        self.ensure_qtype_allowed_on_device(qtype)?;
        let use_t4 = batch_size >= 4;
        let kind = if use_t4 {
            VulkanKernelKind::matvec_t4_for_ggml(qtype)
        } else {
            VulkanKernelKind::matvec_for_ggml(qtype)
        }
        .ok_or_else(|| anyhow::anyhow!("Vulkan SPIR-V matvec unsupported for {}", qtype.name()))?;
        let groups_y = if use_t4 {
            (batch_size as u32).div_ceil(4)
        } else {
            batch_size as u32
        };
        let pipe = *self
            .rt
            .pipelines
            .get(&kind)
            .ok_or_else(|| anyhow::anyhow!("missing compiled Vulkan pipeline for {kind:?}"))?;
        let byte_len = super::k_quants::row_byte_size(qtype, in_cols)?.saturating_mul(out_rows);
        let (chunk_idx, w_off) = weights.resolve_chunk(qtype, byte_offset, byte_len)?;
        let w_buf = weights.chunks[chunk_idx].buffer;

        let mut st = self.rt.dispatch.lock().unwrap_or_else(|p| p.into_inner());
        let x_bytes = std::mem::size_of_val(x_batch) as u64;
        let out_bytes = std::mem::size_of_val(out_batch) as u64;
        let x_grew = self.ensure_scratch_buf(&mut st.x_buf, x_bytes)?;
        let out_grew = self.ensure_scratch_buf(&mut st.out_buf, out_bytes)?;
        if x_grew || out_grew {
            st.desc_cache = [None; VULKAN_MAX_BATCH_SETS];
        }
        let x_buf_h = st.x_buf.as_ref().expect("ensured x_buf").buffer;
        let out_buf_h = st.out_buf.as_ref().expect("ensured out_buf").buffer;

        unsafe {
            {
                let x_buf = st.x_buf.as_ref().expect("ensured x_buf");
                ptr::copy_nonoverlapping(
                    x_batch.as_ptr().cast::<u8>(),
                    x_buf.mapped.cast::<u8>(),
                    x_bytes as usize,
                );
                self.flush_if_needed(x_buf);
            }

            let ds = self.ensure_desc_set_4(&mut st, 0, w_buf, x_buf_h, out_buf_h);

            let _ = (self.rt.reset_cmd)(st.cmd_buf, 0);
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
            let pc = [
                out_rows as u32,
                in_cols as u32,
                w_off,
                batch_size as u32,
                0u32,
                0u32,
            ];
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
            (self.rt.cmd_dispatch)(st.cmd_buf, out_rows as u32, groups_y, 1);
            ensure!(
                (self.rt.end_cmd)(st.cmd_buf) == VK_SUCCESS,
                "vkEndCommandBuffer failed"
            );
            self.submit_and_wait_locked(&st)?;
            let out_buf = st.out_buf.as_ref().expect("ensured out_buf");
            self.invalidate_if_needed(out_buf);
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
    #[cfg(not(unix))]
    pub fn matvec_quant_batch(
        &self,
        _weights: &VulkanWeightRegion,
        _jobs: &mut [VulkanMatvecJob<'_>],
    ) -> Result<()> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Execute a batch of single-token matvecs (`Q+K+V+gate`, `gate+up`) in ONE Vulkan submit,
    /// deduplicating identical input activation slices and packing outputs into one persistent scratch buffer.
    #[cfg(unix)]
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

    #[cfg(unix)]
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
            let byte_len =
                super::k_quants::row_byte_size(j.qtype, j.in_cols)?.saturating_mul(j.out_rows);
            let (chunk_idx, w_off) = weights.resolve_chunk(j.qtype, j.byte_offset, byte_len)?;
            let x_elem_off = if let Some(&(_, _, off)) = unique_xs
                .iter()
                .find(|&&(p, l, _)| p == j.x.as_ptr() && l == j.x.len())
            {
                off
            } else {
                let off = u32::try_from(total_x_elems)?;
                unique_xs.push((j.x.as_ptr(), j.x.len(), off));
                total_x_elems += j.in_cols;
                off
            };
            let out_elem_off = u32::try_from(total_out_elems)?;
            total_out_elems += j.out_rows;
            planned.push(PlannedJob {
                pipe,
                chunk_idx,
                w_off,
                out_rows: j.out_rows as u32,
                in_cols: j.in_cols as u32,
                x_elem_off,
                out_elem_off,
            });
        }

        let mut st = self.rt.dispatch.lock().unwrap_or_else(|p| p.into_inner());
        let x_bytes = (total_x_elems * std::mem::size_of::<f32>()) as u64;
        let out_bytes = (total_out_elems * std::mem::size_of::<f32>()) as u64;
        let x_grew = self.ensure_scratch_buf(&mut st.x_buf, x_bytes)?;
        let out_grew = self.ensure_scratch_buf(&mut st.out_buf, out_bytes)?;
        if x_grew || out_grew {
            st.desc_cache = [None; VULKAN_MAX_BATCH_SETS];
        }
        let x_buf_h = st.x_buf.as_ref().expect("ensured x_buf").buffer;
        let out_buf_h = st.out_buf.as_ref().expect("ensured out_buf").buffer;

        unsafe {
            {
                let x_buf = st.x_buf.as_ref().expect("ensured x_buf");
                let x_dst = x_buf.mapped.cast::<f32>();
                for &(src_ptr, len, elem_off) in &unique_xs {
                    ptr::copy_nonoverlapping(src_ptr, x_dst.add(elem_off as usize), len);
                }
                self.flush_if_needed(x_buf);
            }

            // Deduplicate descriptor sets by weight chunk index (slot 0 cached on single-chunk flagships!).
            let mut chunk_to_ds: Vec<(usize, VkDescriptorSet)> = Vec::new();
            for p in &planned {
                if !chunk_to_ds.iter().any(|&(c, _)| c == p.chunk_idx) {
                    let ds_idx = chunk_to_ds.len();
                    let ds = self.ensure_desc_set_4(
                        &mut st,
                        ds_idx,
                        weights.chunks[p.chunk_idx].buffer,
                        x_buf_h,
                        out_buf_h,
                    );
                    chunk_to_ds.push((p.chunk_idx, ds));
                }
            }

            let _ = (self.rt.reset_cmd)(st.cmd_buf, 0);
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
                    .expect("chunk descriptor set")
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
            self.submit_and_wait_locked(&st)?;
            let out_buf = st.out_buf.as_ref().expect("ensured out_buf");
            self.invalidate_if_needed(out_buf);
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
    #[cfg(not(unix))]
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
    #[cfg(unix)]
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

        let use_t4 = batch_size >= 4;
        let groups_y = if use_t4 {
            (batch_size as u32).div_ceil(4)
        } else {
            batch_size as u32
        };
        let mut planned = Vec::with_capacity(jobs.len());
        let mut total_out_elems = 0usize;
        for j in jobs.iter() {
            ensure!(
                j.out_rows > 0
                    && j.in_cols > 0
                    && x_batch.len() == batch_size * j.in_cols
                    && j.out_batch.len() == batch_size * j.out_rows,
                "Vulkan multi-token batch dimension mismatch"
            );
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
            let byte_len =
                super::k_quants::row_byte_size(j.qtype, j.in_cols)?.saturating_mul(j.out_rows);
            let (chunk_idx, w_off) = weights.resolve_chunk(j.qtype, j.byte_offset, byte_len)?;
            let out_elem_off = u32::try_from(total_out_elems)?;
            total_out_elems += batch_size * j.out_rows;
            planned.push(PlannedMt {
                pipe,
                chunk_idx,
                w_off,
                out_rows: j.out_rows as u32,
                in_cols: j.in_cols as u32,
                out_elem_off,
            });
        }

        let mut st = self.rt.dispatch.lock().unwrap_or_else(|p| p.into_inner());
        let x_bytes = std::mem::size_of_val(x_batch) as u64;
        let out_bytes = (total_out_elems * std::mem::size_of::<f32>()) as u64;
        let x_grew = self.ensure_scratch_buf(&mut st.x_buf, x_bytes)?;
        let out_grew = self.ensure_scratch_buf(&mut st.out_buf, out_bytes)?;
        if x_grew || out_grew {
            st.desc_cache = [None; VULKAN_MAX_BATCH_SETS];
        }
        let x_buf_h = st.x_buf.as_ref().expect("ensured x_buf").buffer;
        let out_buf_h = st.out_buf.as_ref().expect("ensured out_buf").buffer;

        unsafe {
            {
                let x_buf = st.x_buf.as_ref().expect("ensured x_buf");
                ptr::copy_nonoverlapping(
                    x_batch.as_ptr().cast::<u8>(),
                    x_buf.mapped.cast::<u8>(),
                    x_bytes as usize,
                );
                self.flush_if_needed(x_buf);
            }

            let mut chunk_to_ds: Vec<(usize, VkDescriptorSet)> = Vec::new();
            for p in &planned {
                if !chunk_to_ds.iter().any(|&(c, _)| c == p.chunk_idx) {
                    let ds_idx = chunk_to_ds.len();
                    let ds = self.ensure_desc_set_4(
                        &mut st,
                        ds_idx,
                        weights.chunks[p.chunk_idx].buffer,
                        x_buf_h,
                        out_buf_h,
                    );
                    chunk_to_ds.push((p.chunk_idx, ds));
                }
            }

            let _ = (self.rt.reset_cmd)(st.cmd_buf, 0);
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
                    .expect("chunk descriptor set")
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
                    batch_size as u32,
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
            self.submit_and_wait_locked(&st)?;
            let out_buf = st.out_buf.as_ref().expect("ensured out_buf");
            self.invalidate_if_needed(out_buf);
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
    #[cfg(not(unix))]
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
    #[cfg(unix)]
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
                && u_rows == n_ff
                && u_cols == n_embd
                && d_cols == n_ff
                && x_batch.len() == batch_size * n_embd
                && out_batch.len() == batch_size * d_rows,
            "Vulkan fused_swiglu_ffn dimension mismatch"
        );

        let use_t4 = batch_size >= 4;
        let groups_y = if use_t4 {
            (batch_size as u32).div_ceil(4)
        } else {
            batch_size as u32
        };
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

        let g_pipe = *self.rt.pipelines.get(&g_kind).expect("gate pipeline");
        let u_pipe = *self.rt.pipelines.get(&u_kind).expect("up pipeline");
        let silu_pipe = *self
            .rt
            .pipelines
            .get(&VulkanKernelKind::SiluMulF32)
            .expect("silu pipeline");
        let d_pipe = *self.rt.pipelines.get(&d_kind).expect("down pipeline");

        let g_bytes = super::k_quants::row_byte_size(g_qtype, n_embd)?.saturating_mul(n_ff);
        let u_bytes = super::k_quants::row_byte_size(u_qtype, n_embd)?.saturating_mul(n_ff);
        let d_bytes = super::k_quants::row_byte_size(d_qtype, n_ff)?.saturating_mul(d_rows);
        let (g_chunk, g_woff) = weights.resolve_chunk(g_qtype, g_off, g_bytes)?;
        let (u_chunk, u_woff) = weights.resolve_chunk(u_qtype, u_off, u_bytes)?;
        let (d_chunk, d_woff) = weights.resolve_chunk(d_qtype, d_off, d_bytes)?;

        let mut st = self.rt.dispatch.lock().unwrap_or_else(|p| p.into_inner());
        let x_bytes = std::mem::size_of_val(x_batch) as u64;
        let ff_elems = batch_size * n_ff;
        let ff_bytes = (ff_elems * std::mem::size_of::<f32>()) as u64;
        let out_bytes = std::mem::size_of_val(out_batch) as u64;

        let grew = self.ensure_scratch_buf(&mut st.x_buf, x_bytes)?
            | self.ensure_scratch_buf(&mut st.gate_buf, ff_bytes)?
            | self.ensure_scratch_buf(&mut st.up_buf, ff_bytes)?
            | self.ensure_scratch_buf(&mut st.act_buf, ff_bytes)?
            | self.ensure_scratch_buf(&mut st.out_buf, out_bytes)?;
        if grew {
            st.desc_cache = [None; VULKAN_MAX_BATCH_SETS];
        }

        let x_buf_h = st.x_buf.as_ref().expect("x_buf").buffer;
        let gate_buf_h = st.gate_buf.as_ref().expect("gate_buf").buffer;
        let up_buf_h = st.up_buf.as_ref().expect("up_buf").buffer;
        let act_buf_h = st.act_buf.as_ref().expect("act_buf").buffer;
        let out_buf_h = st.out_buf.as_ref().expect("out_buf").buffer;

        unsafe {
            {
                let x_buf = st.x_buf.as_ref().expect("x_buf");
                ptr::copy_nonoverlapping(
                    x_batch.as_ptr().cast::<u8>(),
                    x_buf.mapped.cast::<u8>(),
                    x_bytes as usize,
                );
                self.flush_if_needed(x_buf);
            }

            // Dedicated non-colliding descriptor slots 4..8 so FFN never evicts matvec slot 0!
            let ds_gate = self.ensure_desc_set_4(
                &mut st,
                4,
                weights.chunks[g_chunk].buffer,
                x_buf_h,
                gate_buf_h,
            );
            let ds_up = self.ensure_desc_set_4(
                &mut st,
                5,
                weights.chunks[u_chunk].buffer,
                x_buf_h,
                up_buf_h,
            );
            let ds_silu = self.ensure_desc_set_4(&mut st, 6, gate_buf_h, up_buf_h, act_buf_h);
            let ds_down = self.ensure_desc_set_4(
                &mut st,
                7,
                weights.chunks[d_chunk].buffer,
                act_buf_h,
                out_buf_h,
            );

            let _ = (self.rt.reset_cmd)(st.cmd_buf, 0);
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
            let pc_gate = [
                n_ff as u32,
                n_embd as u32,
                g_woff,
                batch_size as u32,
                0u32,
                0u32,
            ];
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
            (self.rt.cmd_dispatch)(st.cmd_buf, n_ff as u32, groups_y, 1);

            // 2. up = W_up @ x (concurrent with gate)
            let pc_up = [
                n_ff as u32,
                n_embd as u32,
                u_woff,
                batch_size as u32,
                0u32,
                0u32,
            ];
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
            (self.rt.cmd_dispatch)(st.cmd_buf, n_ff as u32, groups_y, 1);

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
            let pc_silu = [ff_elems as u32, 0u32, 0u32, 0u32, 0u32, 0u32];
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
            let silu_groups = (ff_elems as u32).div_ceil(spirv::LOCAL_SIZE_X);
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
            let pc_down = [
                d_rows as u32,
                n_ff as u32,
                d_woff,
                batch_size as u32,
                0u32,
                0u32,
            ];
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
            (self.rt.cmd_dispatch)(st.cmd_buf, d_rows as u32, groups_y, 1);

            ensure!(
                (self.rt.end_cmd)(st.cmd_buf) == VK_SUCCESS,
                "vkEndCommandBuffer failed"
            );
            self.submit_and_wait_locked(&st)?;
            let out_buf = st.out_buf.as_ref().expect("out_buf");
            self.invalidate_if_needed(out_buf);
            ptr::copy_nonoverlapping(
                out_buf.mapped.cast::<u8>(),
                out_batch.as_mut_ptr().cast::<u8>(),
                out_bytes as usize,
            );
        }
        Ok(())
    }

    /// Execute `out[i] = silu(gate[i]) * up[i]` on the Vulkan GPU.
    #[cfg(not(unix))]
    pub fn silu_mul_f32(&self, _gate: &[f32], _up: &[f32], _out: &mut [f32]) -> Result<()> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Execute `out[i] = silu(gate[i]) * up[i]` on the Vulkan GPU.
    #[cfg(unix)]
    pub fn silu_mul_f32(&self, gate: &[f32], up: &[f32], out: &mut [f32]) -> Result<()> {
        ensure!(
            gate.len() == up.len() && gate.len() == out.len() && !gate.is_empty(),
            "silu_mul_f32 length mismatch"
        );
        let n = gate.len() as u32;
        let groups_x = n.div_ceil(spirv::LOCAL_SIZE_X);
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
    #[cfg(not(unix))]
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
    #[cfg(unix)]
    pub fn rmsnorm_f32(&self, x: &[f32], weight: &[f32], eps: f32, out: &mut [f32]) -> Result<()> {
        ensure!(
            x.len() == weight.len() && x.len() == out.len() && !x.is_empty(),
            "rmsnorm_f32 length mismatch"
        );
        self.dispatch_3buf_f32_out(
            VulkanKernelKind::RmsNormF32,
            slice_as_bytes(x),
            slice_as_bytes(weight),
            out,
            &[x.len() as u32, eps.to_bits(), 1, 0, 0, 0],
            1,
            1,
        )
    }

    /// Execute a standalone quantized matrix-vector multiply `out[r] = dot(W[r], x)` on the Vulkan GPU
    /// using persistent reusable scratch buffers.
    #[cfg(not(unix))]
    pub fn matvec(
        &self,
        _qtype: GgmlType,
        _weights_bytes: &[u8],
        _x: &[f32],
        _out: &mut [f32],
    ) -> Result<()> {
        bail!("Vulkan compute backend is not enabled on this target")
    }

    /// Execute a standalone quantized matrix-vector multiply `out[r] = dot(W[r], x)` on the Vulkan GPU
    /// using persistent reusable scratch buffers.
    #[cfg(unix)]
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
        let out_rows = out.len();
        let in_cols = x.len();
        ensure!(out_rows > 0 && in_cols > 0, "matvec dimensions must be > 0");
        self.dispatch_3buf_f32_out(
            kind,
            weights_bytes,
            slice_as_bytes(x),
            out,
            &[out_rows as u32, in_cols as u32, 0, 1, 0, 0],
            out_rows as u32,
            1,
        )
    }

    #[cfg(unix)]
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

        let pipe = *self
            .rt
            .pipelines
            .get(&kind)
            .ok_or_else(|| anyhow::anyhow!("missing compiled Vulkan pipeline for {kind:?}"))?;

        let mut st = self.rt.dispatch.lock().unwrap_or_else(|p| p.into_inner());
        let b0_len = b0_bytes.len().max(4) as u64;
        let b1_len = b1_bytes.len().max(4) as u64;
        let out_len = std::mem::size_of_val(out).max(4) as u64;
        let grew = self.ensure_scratch_buf(&mut st.aux0_buf, b0_len)?
            | self.ensure_scratch_buf(&mut st.aux1_buf, b1_len)?
            | self.ensure_scratch_buf(&mut st.out_buf, out_len)?;
        if grew {
            st.desc_cache = [None; VULKAN_MAX_BATCH_SETS];
        }

        let b0_h = st.aux0_buf.as_ref().expect("aux0_buf").buffer;
        let b1_h = st.aux1_buf.as_ref().expect("aux1_buf").buffer;
        let b2_h = st.out_buf.as_ref().expect("out_buf").buffer;

        unsafe {
            {
                let b0 = st.aux0_buf.as_ref().expect("aux0_buf");
                let b1 = st.aux1_buf.as_ref().expect("aux1_buf");
                ptr::copy_nonoverlapping(b0_bytes.as_ptr(), b0.mapped.cast::<u8>(), b0_bytes.len());
                ptr::copy_nonoverlapping(b1_bytes.as_ptr(), b1.mapped.cast::<u8>(), b1_bytes.len());
                self.flush_if_needed(b0);
                self.flush_if_needed(b1);
            }

            let ds = self.ensure_desc_set_4(&mut st, 8, b0_h, b1_h, b2_h);

            let _ = (self.rt.reset_cmd)(st.cmd_buf, 0);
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
                push_constants.as_ptr().cast(),
            );
            (self.rt.cmd_dispatch)(st.cmd_buf, groups_x, groups_y, 1);
            ensure!(
                (self.rt.end_cmd)(st.cmd_buf) == VK_SUCCESS,
                "vkEndCommandBuffer failed"
            );
            self.submit_and_wait_locked(&st)?;
            let b2 = st.out_buf.as_ref().expect("out_buf");
            self.invalidate_if_needed(b2);
            ptr::copy_nonoverlapping(
                b2.mapped.cast::<u8>(),
                out.as_mut_ptr().cast::<u8>(),
                std::mem::size_of_val(out),
            );
            Ok(())
        }
    }

    /// Ensure a persistent scratch storage buffer has at least `needed_bytes`, returning `true`
    /// if the underlying `VkBuffer` was freshly allocated or grown (caller invalidates `desc_cache`).
    #[cfg(unix)]
    fn ensure_scratch_buf(
        &self,
        slot: &mut Option<VulkanStorageBuffer>,
        needed_bytes: u64,
    ) -> Result<bool> {
        let min_bytes = (needed_bytes.max(256) + 255) & !255;
        if let Some(existing) = slot.as_ref() {
            if existing.size_bytes >= min_bytes {
                return Ok(false);
            }
        }
        // Grow with 1.5x headroom to avoid repeated reallocations across prompt sizes.
        let alloc_target = min_bytes.max(min_bytes.saturating_add(min_bytes / 2));
        let fresh = self.alloc_host_buffer(alloc_target)?;
        if let Some(old) = slot.replace(fresh) {
            self.free_host_buffer(old);
        }
        Ok(true)
    }

    /// Bind `(b0, b1, b2, iq3s_grid_buf)` to descriptor set slot `ds_idx`, skipping the
    /// `vkUpdateDescriptorSets` driver call whenever the slot already holds the exact same buffers.
    #[cfg(unix)]
    unsafe fn ensure_desc_set_4(
        &self,
        st: &mut VulkanDispatchState,
        ds_idx: usize,
        b0: vk_ffi::VkBuffer,
        b1: vk_ffi::VkBuffer,
        b2: vk_ffi::VkBuffer,
    ) -> vk_ffi::VkDescriptorSet {
        let ds = st.desc_sets[ds_idx];
        let key = Some((b0, b1, b2));
        if st.desc_cache[ds_idx] != key {
            self.update_desc_set_4(ds, b0, b1, b2);
            st.desc_cache[ds_idx] = key;
        }
        ds
    }

    #[cfg(unix)]
    unsafe fn update_desc_set_4(
        &self,
        dst_set: vk_ffi::VkDescriptorSet,
        b0: vk_ffi::VkBuffer,
        b1: vk_ffi::VkBuffer,
        b2: vk_ffi::VkBuffer,
    ) {
        use std::ptr;
        use vk_ffi::*;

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
                buffer: self.rt.iq3s_grid_buf.buffer,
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

    #[cfg(unix)]
    unsafe fn submit_and_wait_locked(&self, st: &VulkanDispatchState) -> Result<()> {
        use std::ptr;
        use vk_ffi::*;

        let _ = (self.rt.reset_fences)(self.rt.device, 1, &st.fence);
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
        ensure!(
            (self.rt.queue_submit)(self.rt.queue, 1, &submit, st.fence) == VK_SUCCESS,
            "vkQueueSubmit failed"
        );
        ensure!(
            (self.rt.wait_fences)(self.rt.device, 1, &st.fence, 1, 10_000_000_000) == VK_SUCCESS,
            "vkWaitForFences timed out or failed"
        );
        Ok(())
    }

    #[cfg(unix)]
    fn alloc_host_buffer(&self, size_bytes: u64) -> Result<VulkanStorageBuffer> {
        unsafe {
            alloc_host_buffer_raw(
                self.rt.device,
                &self.rt.mem_props,
                self.rt.non_coherent_atom,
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

    #[cfg(unix)]
    unsafe fn flush_if_needed(&self, buf: &VulkanStorageBuffer) {
        if !buf.coherent {
            let range = vk_ffi::VkMappedMemoryRange {
                sType: vk_ffi::VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                pNext: std::ptr::null(),
                memory: buf.memory,
                offset: 0,
                size: vk_ffi::VK_WHOLE_SIZE,
            };
            let _ = (self.rt.flush_mem)(self.rt.device, 1, &range);
        }
    }

    #[cfg(unix)]
    unsafe fn invalidate_if_needed(&self, buf: &VulkanStorageBuffer) {
        if !buf.coherent {
            let range = vk_ffi::VkMappedMemoryRange {
                sType: vk_ffi::VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                pNext: std::ptr::null(),
                memory: buf.memory,
                offset: 0,
                size: vk_ffi::VK_WHOLE_SIZE,
            };
            let _ = (self.rt.invalidate_mem)(self.rt.device, 1, &range);
        }
    }

    #[cfg(unix)]
    fn free_host_buffer(&self, buf: VulkanStorageBuffer) {
        unsafe {
            (self.rt.unmap_memory)(self.rt.device, buf.memory);
            (self.rt.destroy_buffer)(self.rt.device, buf.buffer, std::ptr::null());
            (self.rt.free_memory)(self.rt.device, buf.memory, std::ptr::null());
        }
    }

    #[cfg(unix)]
    fn probe_unix() -> VulkanProbeStatus {
        use std::ffi::c_void;
        use std::ptr;
        use vk_ffi::*;

        unsafe {
            let Some((lib_handle, get_inst_proc)) = open_vulkan_library() else {
                return VulkanProbeStatus::Unavailable(
                    "Vulkan loader (libvulkan) not installed on host".into(),
                );
            };
            let create_inst_raw = get_inst_proc(ptr::null_mut(), c"vkCreateInstance".as_ptr());
            if create_inst_raw.is_null() {
                libc::dlclose(lib_handle);
                return VulkanProbeStatus::Unavailable(
                    "vkCreateInstance missing from libvulkan".into(),
                );
            }
            let create_inst: PfnCreateInstance = std::mem::transmute(create_inst_raw);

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
                libc::dlclose(lib_handle);
                return VulkanProbeStatus::Unavailable(format!(
                    "vkCreateInstance failed (VkResult={res})"
                ));
            }

            let destroy_inst: PfnDestroyInstance =
                std::mem::transmute(get_inst_proc(instance, c"vkDestroyInstance".as_ptr()));
            let enum_phys: PfnEnumeratePhysicalDevices = std::mem::transmute(get_inst_proc(
                instance,
                c"vkEnumeratePhysicalDevices".as_ptr(),
            ));
            let get_props: PfnGetPhysicalDeviceProperties = std::mem::transmute(get_inst_proc(
                instance,
                c"vkGetPhysicalDeviceProperties".as_ptr(),
            ));
            let get_mem_props: PfnGetPhysicalDeviceMemoryProperties = std::mem::transmute(
                get_inst_proc(instance, c"vkGetPhysicalDeviceMemoryProperties".as_ptr()),
            );
            let get_qf_props: PfnGetPhysicalDeviceQueueFamilyProperties =
                std::mem::transmute(get_inst_proc(
                    instance,
                    c"vkGetPhysicalDeviceQueueFamilyProperties".as_ptr(),
                ));
            let get_props2_raw: *const c_void =
                get_inst_proc(instance, c"vkGetPhysicalDeviceProperties2".as_ptr());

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
                            get_mem_props,
                            get_qf_props,
                        ) {
                            devices.push(info);
                        }
                    }
                }
            }

            destroy_inst(instance, ptr::null());
            libc::dlclose(lib_handle);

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

#[cfg(unix)]
fn slice_as_bytes<T>(slice: &[T]) -> &[u8] {
    unsafe { std::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), std::mem::size_of_val(slice)) }
}

#[cfg(unix)]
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

#[cfg(unix)]
unsafe fn inspect_physical_device(
    ordinal: usize,
    phys: vk_ffi::VkPhysicalDevice,
    get_props: vk_ffi::PfnGetPhysicalDeviceProperties,
    get_props2_raw: *const std::ffi::c_void,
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
    let compute_qf = qfs
        .iter()
        .position(|q| q.queueCount > 0 && (q.queueFlags & VK_QUEUE_COMPUTE_BIT) != 0)?;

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
        max_compute_shared_memory_size: props.limits.maxComputeSharedMemorySize,
        compute_queue_family: compute_qf as u32,
    };
    Some((info, mem_props, props.limits.nonCoherentAtomSize))
}

#[cfg(unix)]
#[allow(clippy::too_many_arguments)]
unsafe fn alloc_host_buffer_raw(
    device: vk_ffi::VkDevice,
    mem_props: &vk_ffi::VkPhysicalDeviceMemoryProperties,
    non_coherent_atom: u64,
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

    let padded = (size_bytes.max(4) + 3) & !3;
    let bci = VkBufferCreateInfo {
        sType: VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO,
        pNext: ptr::null(),
        flags: 0,
        size: padded,
        usage: VK_BUFFER_USAGE_STORAGE_BUFFER_BIT,
        sharingMode: 0,
        queueFamilyIndexCount: 0,
        pQueueFamilyIndices: ptr::null(),
    };
    let mut buffer: VkBuffer = 0;
    ensure!(
        create_buffer(device, &bci, ptr::null(), &mut buffer) == VK_SUCCESS,
        "vkCreateBuffer failed"
    );
    let mut reqs = std::mem::zeroed::<VkMemoryRequirements>();
    get_buf_mem_reqs(device, buffer, &mut reqs);

    let (mem_type_idx, coherent) = select_host_visible_memory_type(mem_props, reqs.memoryTypeBits)
        .ok_or_else(|| {
            destroy_buffer(device, buffer, ptr::null());
            anyhow::anyhow!("no HOST_VISIBLE Vulkan memory type available")
        })?;

    let alloc_size = if coherent {
        reqs.size
    } else {
        let atom = non_coherent_atom.max(1);
        reqs.size.div_ceil(atom) * atom
    };
    let mai = VkMemoryAllocateInfo {
        sType: VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
        pNext: ptr::null(),
        allocationSize: alloc_size,
        memoryTypeIndex: mem_type_idx,
    };
    let mut memory: VkDeviceMemory = 0;
    if allocate_memory(device, &mai, ptr::null(), &mut memory) != VK_SUCCESS {
        destroy_buffer(device, buffer, ptr::null());
        bail!("vkAllocateMemory failed ({alloc_size} B)");
    }
    if bind_buffer_memory(device, buffer, memory, 0) != VK_SUCCESS {
        free_memory(device, memory, ptr::null());
        destroy_buffer(device, buffer, ptr::null());
        bail!("vkBindBufferMemory failed");
    }
    let mut mapped: *mut std::ffi::c_void = ptr::null_mut();
    if map_memory(device, memory, 0, VK_WHOLE_SIZE, 0, &mut mapped) != VK_SUCCESS {
        free_memory(device, memory, ptr::null());
        destroy_buffer(device, buffer, ptr::null());
        bail!("vkMapMemory failed");
    }
    Ok(VulkanStorageBuffer {
        buffer,
        memory,
        mapped,
        // Track the actual `VkBuffer` logical capacity (`padded`), NOT the page-rounded
        // `VkDeviceMemory` `alloc_size`: drivers like PowerVR round `reqs.size` up to 4 KiB
        // while still clamping robust SSBO writes at `VkBufferCreateInfo.size` (`padded`).
        size_bytes: padded,
        coherent,
    })
}

/// Verify numeric parity between all unguarded live Vulkan SPIR-V compute kernels (`SiluMulF32`,
/// `RmsNormF32`, `F32`, `Q8_0`, `Q4_0`, `Q4_K`, `Q5_K`, `Q6_K`, `IQ4_XS`, `IQ3_S`,
/// multi-token `B=4`, batched `matvec_quant_batch`, and `fused_swiglu_ffn`) and the
/// exact CPU reference implementation.
#[cfg(unix)]
pub fn verify_vulkan_backend_cpu_parity(vk: &VulkanComputeBackend) -> Result<()> {
    verify_vulkan_backend_cpu_parity_detailed(vk).map(|_| ())
}

/// Detailed live numeric parity check returning the exact number of verified kernels and
/// any driver-guarded quantized formats (AGENTS.md Rule 3: never count guarded formats green).
#[cfg(unix)]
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
            (out[i] - expected).abs() < 1e-4,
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
            (y_rms[i] - expected).abs() < 1e-4,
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
    fn all_ten_emitted_spirv_shaders_pass_structural_validation() {
        assert_eq!(VulkanKernelKind::ALL.len(), 20);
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
            max_compute_shared_memory_size: 16384,
            compute_queue_family: 0,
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
            max_compute_shared_memory_size: 32768,
            compute_queue_family: 0,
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
    }

    #[cfg(all(unix, target_pointer_width = "64"))]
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
}
