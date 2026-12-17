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
            && self.max_compute_shared_memory_size >= 256
    }
}

/// Result of probing Vulkan compute hardware on the current host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VulkanProbeStatus {
    /// One or more usable Vulkan 1.1+ compute devices were found.
    Available(Vec<VulkanDeviceInfo>),
    /// Vulkan loader or usable hardware GPU is unavailable on this host.
    Unavailable(String),
}

/// Supported Vulkan compute shader kernel kinds emitted by [`spirv`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VulkanKernelKind {
    /// `out[i] = silu(gate[i]) * up[i]`.
    SiluMulF32,
    /// `y[i] = x[i] * rsqrt(mean(x^2) + eps) * w[i]`.
    RmsNormF32,
    /// `out[r] = dot(W_f32[r], x)` (`[out_rows, in_cols]`).
    MatvecF32,
    /// `out[r] = dot(dequant(W_q8_0[r]), x)` (`34 B / 32` elems).
    MatvecQ8_0,
    /// `out[r] = dot(dequant(W_q4_0[r]), x)` (`18 B / 32` elems).
    MatvecQ4_0,
    /// `out[r] = dot(dequant(W_iq4_xs[r]), x)` (`136 B / 256` elems, LFM3-1.7B GSQ-RCO).
    MatvecIq4Xs,
    /// `out[r] = dot(dequant_lloyd(KV_q2_0[r]), x)` (`18 B / 64` elems, TurboQuant 2-bit Lloyd-Max KV).
    KvDotQ2_0Lloyd,
}

impl VulkanKernelKind {
    /// Map a GGML quantization type to its Vulkan SPIR-V matvec kernel, if implemented.
    pub fn matvec_for_ggml(qtype: GgmlType) -> Option<Self> {
        match qtype {
            GgmlType::F32 => Some(Self::MatvecF32),
            GgmlType::Q8_0 => Some(Self::MatvecQ8_0),
            GgmlType::Q4_0 => Some(Self::MatvecQ4_0),
            GgmlType::Iq4Xs => Some(Self::MatvecIq4Xs),
            _ => None,
        }
    }

    /// Emit the spec-compliant SPIR-V 1.3 binary words for this kernel.
    pub fn emit_spirv(self) -> Vec<u32> {
        match self {
            Self::SiluMulF32 => spirv::emit_silu_mul_f32_spirv(),
            Self::RmsNormF32 => spirv::emit_rmsnorm_f32_spirv(),
            Self::MatvecF32 => spirv::emit_matvec_f32_spirv(),
            Self::MatvecQ8_0 => spirv::emit_matvec_q8_0_spirv(),
            Self::MatvecQ4_0 => spirv::emit_matvec_q4_0_spirv(),
            Self::MatvecIq4Xs => spirv::emit_matvec_iq4_xs_spirv(),
            Self::KvDotQ2_0Lloyd => spirv::emit_kv_dot_q2_0_lloyd_spirv(),
        }
    }

    /// Quantization block geometry `(elements_per_block, bytes_per_block)` for
    /// matrix-vector / dot-product kernels, or `None` for elementwise vector kernels.
    pub const fn block_geometry(self) -> Option<(usize, usize)> {
        match self {
            Self::SiluMulF32 | Self::RmsNormF32 => None,
            Self::MatvecF32 => Some((1, 4)),
            Self::MatvecQ8_0 => Some((32, 34)),
            Self::MatvecQ4_0 => Some((32, 18)),
            Self::MatvecIq4Xs => Some((256, 136)),
            Self::KvDotQ2_0Lloyd => Some((64, 18)),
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
    const OP_IMUL: u16 = 132;
    const OP_FMUL: u16 = 133;
    const OP_UDIV: u16 = 134;
    const OP_FDIV: u16 = 136;
    const OP_UMOD: u16 = 137;
    const OP_SHIFT_RIGHT_LOGICAL: u16 = 194;
    const OP_SHIFT_LEFT_LOGICAL: u16 = 196;
    const OP_BITWISE_OR: u16 = 197;
    const OP_BITWISE_AND: u16 = 199;
    const OP_BITFIELD_SEXTRACT: u16 = 202;
    const OP_UGREATER_THAN_EQUAL: u16 = 175;
    const OP_ULESS_THAN: u16 = 177;
    const OP_IEQUAL: u16 = 170;
    const OP_CONTROL_BARRIER: u16 = 224;
    const OP_LOOP_MERGE: u16 = 246;
    const OP_SELECTION_MERGE: u16 = 247;
    const OP_LABEL: u16 = 248;
    const OP_BRANCH: u16 = 249;
    const OP_BRANCH_CONDITIONAL: u16 = 250;
    const OP_RETURN: u16 = 253;

    // SPIR-V enums
    const CAP_SHADER: u32 = 1;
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

    // GLSL.std.450 instruction numbers
    const GLSL_EXP: u32 = 27;
    const GLSL_INVERSE_SQRT: u32 = 32;
    const GLSL_UNPACK_HALF_2X16: u32 = 62;

    // Memory/Execution scope & semantics for OpControlBarrier
    const SCOPE_WORKGROUP: u32 = 2;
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
                | OP_IMUL
                | OP_FMUL
                | OP_UDIV
                | OP_FDIV
                | OP_UMOD
                | OP_SHIFT_RIGHT_LOGICAL
                | OP_SHIFT_LEFT_LOGICAL
                | OP_BITWISE_OR
                | OP_BITWISE_AND
                | OP_BITFIELD_SEXTRACT
                | OP_UGREATER_THAN_EQUAL
                | OP_ULESS_THAN
                | OP_IEQUAL => Some(2),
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
            let id = self.id();
            push_inst(&mut self.types_globals, OP_CONSTANT, &[u32_ty, id, val]);
            id
        }

        fn const_i32(&mut self, i32_ty: u32, val: i32) -> u32 {
            let id = self.id();
            push_inst(
                &mut self.types_globals,
                OP_CONSTANT,
                &[i32_ty, id, val as u32],
            );
            id
        }

        fn const_f32(&mut self, f32_ty: u32, val: f32) -> u32 {
            let id = self.id();
            push_inst(
                &mut self.types_globals,
                OP_CONSTANT,
                &[f32_ty, id, val.to_bits()],
            );
            id
        }

        fn const_composite(&mut self, ty: u32, elems: &[u32]) -> u32 {
            let id = self.id();
            let mut ops = vec![ty, id];
            ops.extend_from_slice(elems);
            push_inst(&mut self.types_globals, OP_CONSTANT_COMPOSITE, &ops);
            id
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

        fn bitfield_sextract(&mut self, ty: u32, base: u32, offset: u32, count: u32) -> u32 {
            let id = self.id();
            push_inst(
                &mut self.body,
                OP_BITFIELD_SEXTRACT,
                &[ty, id, base, offset, count],
            );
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
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 1);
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

    /// Emit `rmsnorm_f32` compute shader (single 64-thread workgroup):
    /// - Binding 0: `x: float[]`, Binding 1: `weight: float[]`, Binding 2: `out: float[]`
    /// - Push constants: `{ dim: u32, eps_bits: u32 }`
    pub fn emit_rmsnorm_f32_spirv() -> Vec<u32> {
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
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c32 = b.const_u32(u32_ty, 32);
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
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 2);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);

        let main_fn = b.begin_main(void_ty, fn_ty);
        let i_var = b.local_var(ptr_u32_fn);
        let sum_var = b.local_var(ptr_f32_fn);
        let stride_var = b.local_var(ptr_u32_fn);

        let lid_vec = b.load(uvec3_ty, lid_var);
        let tid = b.extract(u32_ty, lid_vec, 0);
        let p_dim = b.access_chain(ptr_u32_pc, pc_var, &[c0]);
        let dim = b.load(u32_ty, p_dim);
        let p_eps = b.access_chain(ptr_u32_pc, pc_var, &[c1]);
        let eps_bits = b.load(u32_ty, p_eps);
        let eps = b.op1(OP_BITCAST, f32_ty, eps_bits);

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
        let x_ptr = b.access_chain(ptr_f32_ssbo, x_var, &[c0, cur_i]);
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
        let sh_tid_ptr = b.access_chain(ptr_f32_wg, shared_var, &[tid]);
        b.store(sh_tid_ptr, local_sum);
        b.barrier_workgroup(scope_wg, sem_wg);

        // Workgroup reduction (32, 16, 8, 4, 2, 1)
        b.store(stride_var, c32);
        let r_hdr = b.id();
        let r_body = b.id();
        let r_then = b.id();
        let r_merge = b.id();
        let r_cont = b.id();
        let r_exit = b.id();
        b.branch(r_hdr);
        b.label(r_hdr);
        let st = b.load(u32_ty, stride_var);
        let st_nz = b.op2(OP_UGREATER_THAN_EQUAL, bool_ty, st, c1);
        b.loop_merge(r_exit, r_cont);
        b.branch_cond(st_nz, r_body, r_exit);
        b.label(r_body);
        let active = b.op2(OP_ULESS_THAN, bool_ty, tid, st);
        b.selection_merge(r_merge);
        b.branch_cond(active, r_then, r_merge);
        b.label(r_then);
        let peer_idx = b.op2(OP_IADD, u32_ty, tid, st);
        let peer_ptr = b.access_chain(ptr_f32_wg, shared_var, &[peer_idx]);
        let a_val = b.load(f32_ty, sh_tid_ptr);
        let b_val = b.load(f32_ty, peer_ptr);
        let ab = b.op2(OP_FADD, f32_ty, a_val, b_val);
        b.store(sh_tid_ptr, ab);
        b.branch(r_merge);
        b.label(r_merge);
        b.barrier_workgroup(scope_wg, sem_wg);
        b.branch(r_cont);
        b.label(r_cont);
        let half_st = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, st, c1);
        b.store(stride_var, half_st);
        b.branch(r_hdr);
        b.label(r_exit);

        let sh0_ptr = b.access_chain(ptr_f32_wg, shared_var, &[c0]);
        let total_sq = b.load(f32_ty, sh0_ptr);
        let dim_f = b.op1(OP_CONVERT_UTOF, f32_ty, dim);
        let mean_sq = b.op2(OP_FDIV, f32_ty, total_sq, dim_f);
        let mean_eps = b.op2(OP_FADD, f32_ty, mean_sq, eps);
        let inv_rms = b.glsl(glsl, GLSL_INVERSE_SQRT, f32_ty, &[mean_eps]);

        // Pass 2: normalize and scale by weight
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
        let xp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, cur_j]);
        let wp = b.access_chain(ptr_f32_ssbo, w_var, &[c0, cur_j]);
        let op = b.access_chain(ptr_f32_ssbo, out_var, &[c0, cur_j]);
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

        b.end_main();
        b.entry_point(main_fn, &[lid_var]);
        b.finish()
    }

    /// Helper emitting the shared 64-thread workgroup tree reduction + `out[row] = shared[0]`.
    #[allow(clippy::too_many_arguments)]
    fn emit_workgroup_reduce_and_store(
        b: &mut SpirvBuilder,
        tid: u32,
        row: u32,
        local_sum: u32,
        shared_var: u32,
        ptr_f32_wg: u32,
        stride_var: u32,
        out_var: u32,
        ptr_f32_ssbo: u32,
        bool_ty: u32,
        u32_ty: u32,
        f32_ty: u32,
        c0: u32,
        c1: u32,
        c32: u32,
        scope_wg: u32,
        sem_wg: u32,
    ) {
        let sh_tid = b.access_chain(ptr_f32_wg, shared_var, &[tid]);
        b.store(sh_tid, local_sum);
        b.barrier_workgroup(scope_wg, sem_wg);

        b.store(stride_var, c32);
        let r_hdr = b.id();
        let r_body = b.id();
        let r_then = b.id();
        let r_merge = b.id();
        let r_cont = b.id();
        let r_exit = b.id();
        b.branch(r_hdr);
        b.label(r_hdr);
        let st = b.load(u32_ty, stride_var);
        let st_nz = b.op2(OP_UGREATER_THAN_EQUAL, bool_ty, st, c1);
        b.loop_merge(r_exit, r_cont);
        b.branch_cond(st_nz, r_body, r_exit);
        b.label(r_body);
        let active = b.op2(OP_ULESS_THAN, bool_ty, tid, st);
        b.selection_merge(r_merge);
        b.branch_cond(active, r_then, r_merge);
        b.label(r_then);
        let peer_idx = b.op2(OP_IADD, u32_ty, tid, st);
        let peer_ptr = b.access_chain(ptr_f32_wg, shared_var, &[peer_idx]);
        let a_val = b.load(f32_ty, sh_tid);
        let b_val = b.load(f32_ty, peer_ptr);
        let ab = b.op2(OP_FADD, f32_ty, a_val, b_val);
        b.store(sh_tid, ab);
        b.branch(r_merge);
        b.label(r_merge);
        b.barrier_workgroup(scope_wg, sem_wg);
        b.branch(r_cont);
        b.label(r_cont);
        let half_st = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, st, c1);
        b.store(stride_var, half_st);
        b.branch(r_hdr);
        b.label(r_exit);

        let is_zero = b.op2(OP_IEQUAL, bool_ty, tid, c0);
        let w_then = b.id();
        let w_merge = b.id();
        b.selection_merge(w_merge);
        b.branch_cond(is_zero, w_then, w_merge);
        b.label(w_then);
        let sh0 = b.access_chain(ptr_f32_wg, shared_var, &[c0]);
        let final_sum = b.load(f32_ty, sh0);
        let out_ptr = b.access_chain(ptr_f32_ssbo, out_var, &[c0, row]);
        b.store(out_ptr, final_sum);
        b.branch(w_merge);
        b.label(w_merge);
    }

    /// Emit `matvec_f32` compute shader (1 workgroup of 64 threads per output row):
    /// - Binding 0: `W: float[]`, Binding 1: `x: float[]`, Binding 2: `out: float[]`
    /// - Push constants: `{ out_rows: u32, in_cols: u32, weight_word_offset: u32 }`
    pub fn emit_matvec_f32_spirv() -> Vec<u32> {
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
        let c32 = b.const_u32(u32_ty, 32);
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

        let (w_var, ptr_f32_ssbo) = b.ssbo_binding(f32_ty, 0);
        let (x_var, _) = b.ssbo_binding(f32_ty, 1);
        let (out_var, _) = b.ssbo_binding(f32_ty, 2);
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 3);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);

        let main_fn = b.begin_main(void_ty, fn_ty);
        let col_var = b.local_var(ptr_u32_fn);
        let sum_var = b.local_var(ptr_f32_fn);
        let stride_var = b.local_var(ptr_u32_fn);

        let wg_vec = b.load(uvec3_ty, wg_var);
        let row = b.extract(u32_ty, wg_vec, 0);
        let lid_vec = b.load(uvec3_ty, lid_var);
        let tid = b.extract(u32_ty, lid_vec, 0);

        let p0 = b.access_chain(ptr_u32_pc, pc_var, &[c0]);
        let out_rows = b.load(u32_ty, p0);
        let p1 = b.access_chain(ptr_u32_pc, pc_var, &[c1]);
        let in_cols = b.load(u32_ty, p1);
        let p2 = b.access_chain(ptr_u32_pc, pc_var, &[c2]);
        let w_base_off = b.load(u32_ty, p2);

        let row_ok = b.op2(OP_ULESS_THAN, bool_ty, row, out_rows);
        let ok_lbl = b.id();
        let done_lbl = b.id();
        b.selection_merge(done_lbl);
        b.branch_cond(row_ok, ok_lbl, done_lbl);

        b.label(ok_lbl);
        let row_mul = b.op2(OP_IMUL, u32_ty, row, in_cols);
        let row_base = b.op2(OP_IADD, u32_ty, w_base_off, row_mul);
        b.store(col_var, tid);
        b.store(sum_var, f0);

        let l_hdr = b.id();
        let l_body = b.id();
        let l_cont = b.id();
        let l_exit = b.id();
        b.branch(l_hdr);
        b.label(l_hdr);
        let col = b.load(u32_ty, col_var);
        let cond = b.op2(OP_ULESS_THAN, bool_ty, col, in_cols);
        b.loop_merge(l_exit, l_cont);
        b.branch_cond(cond, l_body, l_exit);
        b.label(l_body);
        let w_idx = b.op2(OP_IADD, u32_ty, row_base, col);
        let wp = b.access_chain(ptr_f32_ssbo, w_var, &[c0, w_idx]);
        let xp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, col]);
        let wv = b.load(f32_ty, wp);
        let xv = b.load(f32_ty, xp);
        let prod = b.op2(OP_FMUL, f32_ty, wv, xv);
        let acc = b.load(f32_ty, sum_var);
        let acc2 = b.op2(OP_FADD, f32_ty, acc, prod);
        b.store(sum_var, acc2);
        b.branch(l_cont);
        b.label(l_cont);
        let next_col = b.op2(OP_IADD, u32_ty, col, c64);
        b.store(col_var, next_col);
        b.branch(l_hdr);
        b.label(l_exit);

        let local_sum = b.load(f32_ty, sum_var);
        emit_workgroup_reduce_and_store(
            &mut b,
            tid,
            row,
            local_sum,
            shared_var,
            ptr_f32_wg,
            stride_var,
            out_var,
            ptr_f32_ssbo,
            bool_ty,
            u32_ty,
            f32_ty,
            c0,
            c1,
            c32,
            scope_wg,
            sem_wg,
        );
        b.branch(done_lbl);

        b.label(done_lbl);
        b.end_main();
        b.entry_point(main_fn, &[wg_var, lid_var]);
        b.finish()
    }

    /// Emit `matvec_q8_0` compute shader for GGML `Q8_0` (`34 B / 32` elems: `f16 d` + `32 × i8`).
    /// - Binding 0: `W_bytes: uint[]`, Binding 1: `x: float[]`, Binding 2: `out: float[]`
    /// - Push constants: `{ out_rows: u32, in_cols: u32, weight_byte_offset: u32 }`
    pub fn emit_matvec_q8_0_spirv() -> Vec<u32> {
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
        let c8 = b.const_u32(u32_ty, 8);
        let c32 = b.const_u32(u32_ty, 32);
        let c34 = b.const_u32(u32_ty, 34);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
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
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 3);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);

        let main_fn = b.begin_main(void_ty, fn_ty);
        let blk_var = b.local_var(ptr_u32_fn);
        let k_var = b.local_var(ptr_u32_fn);
        let sum_var = b.local_var(ptr_f32_fn);
        let bsum_var = b.local_var(ptr_f32_fn);
        let stride_var = b.local_var(ptr_u32_fn);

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
        let n_blocks = b.op2(OP_UDIV, u32_ty, in_cols, c32);
        let row_blocks = b.op2(OP_IMUL, u32_ty, row, n_blocks);
        let row_bytes = b.op2(OP_IMUL, u32_ty, row_blocks, c34);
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
        let q_base = b.op2(OP_IADD, u32_ty, blk_off, c2);
        let x_base = b.op2(OP_IMUL, u32_ty, blk, c32);

        b.store(k_var, c0);
        b.store(bsum_var, f0);
        let k_hdr = b.id();
        let k_body = b.id();
        let k_cont = b.id();
        let k_exit = b.id();
        b.branch(k_hdr);
        b.label(k_hdr);
        let k = b.load(u32_ty, k_var);
        let k_cond = b.op2(OP_ULESS_THAN, bool_ty, k, c32);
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
        let q_i32_raw = b.op1(OP_BITCAST, i32_ty, q_u8);
        let q_i32 = b.bitfield_sextract(i32_ty, q_i32_raw, c0, c8);
        let q_f32 = b.op1(OP_CONVERT_STOF, f32_ty, q_i32);
        let x_idx = b.op2(OP_IADD, u32_ty, x_base, k);
        let xp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_idx]);
        let xv = b.load(f32_ty, xp);
        let prod = b.op2(OP_FMUL, f32_ty, q_f32, xv);
        let bacc = b.load(f32_ty, bsum_var);
        let bacc2 = b.op2(OP_FADD, f32_ty, bacc, prod);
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
            row,
            local_sum,
            shared_var,
            ptr_f32_wg,
            stride_var,
            out_var,
            ptr_f32_ssbo,
            bool_ty,
            u32_ty,
            f32_ty,
            c0,
            c1,
            c32,
            scope_wg,
            sem_wg,
        );
        b.branch(done_lbl);

        b.label(done_lbl);
        b.end_main();
        b.entry_point(main_fn, &[wg_var, lid_var]);
        b.finish()
    }

    /// Emit `matvec_q4_0` compute shader for GGML `Q4_0` (`18 B / 32` elems: `f16 d` + `16 × u8`).
    /// Low nibbles map to indices `0..16`, high nibbles map to indices `16..32` (signed `-8..+7`).
    pub fn emit_matvec_q4_0_spirv() -> Vec<u32> {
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
        let c8 = b.const_u32(u32_ty, 8);
        let c15 = b.const_u32(u32_ty, 15);
        let c16 = b.const_u32(u32_ty, 16);
        let c18 = b.const_u32(u32_ty, 18);
        let c32 = b.const_u32(u32_ty, 32);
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
        let (pc_var, ptr_u32_pc) = b.push_constant_u32s(u32_ty, 3);
        let wg_var = b.builtin_uvec3(uvec3_ty, BUILTIN_WORKGROUP_ID);
        let lid_var = b.builtin_uvec3(uvec3_ty, BUILTIN_LOCAL_INVOCATION_ID);

        let main_fn = b.begin_main(void_ty, fn_ty);
        let blk_var = b.local_var(ptr_u32_fn);
        let k_var = b.local_var(ptr_u32_fn);
        let sum_var = b.local_var(ptr_f32_fn);
        let bsum_var = b.local_var(ptr_f32_fn);
        let stride_var = b.local_var(ptr_u32_fn);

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
        let n_blocks = b.op2(OP_UDIV, u32_ty, in_cols, c32);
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
        let x_base = b.op2(OP_IMUL, u32_ty, blk, c32);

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
        let lo_u = b.op2(OP_BITWISE_AND, u32_ty, packed, c15);
        let hi_u = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, packed, c4);
        let lo_i = b.op1(OP_BITCAST, i32_ty, lo_u);
        let hi_i = b.op1(OP_BITCAST, i32_ty, hi_u);
        let lo_s = b.op2(OP_ISUB, i32_ty, lo_i, ci8);
        let hi_s = b.op2(OP_ISUB, i32_ty, hi_i, ci8);
        let lo_f = b.op1(OP_CONVERT_STOF, f32_ty, lo_s);
        let hi_f = b.op1(OP_CONVERT_STOF, f32_ty, hi_s);

        let x_lo_idx = b.op2(OP_IADD, u32_ty, x_base, k);
        let x_hi_idx = b.op2(OP_IADD, u32_ty, x_lo_idx, c16);
        let xlp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_lo_idx]);
        let xhp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_hi_idx]);
        let xl = b.load(f32_ty, xlp);
        let xh = b.load(f32_ty, xhp);
        let p_lo = b.op2(OP_FMUL, f32_ty, lo_f, xl);
        let p_hi = b.op2(OP_FMUL, f32_ty, hi_f, xh);
        let p_both = b.op2(OP_FADD, f32_ty, p_lo, p_hi);
        let bacc = b.load(f32_ty, bsum_var);
        let bacc2 = b.op2(OP_FADD, f32_ty, bacc, p_both);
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
            row,
            local_sum,
            shared_var,
            ptr_f32_wg,
            stride_var,
            out_var,
            ptr_f32_ssbo,
            bool_ty,
            u32_ty,
            f32_ty,
            c0,
            c1,
            c32,
            scope_wg,
            sem_wg,
        );
        b.branch(done_lbl);

        b.label(done_lbl);
        b.end_main();
        b.entry_point(main_fn, &[wg_var, lid_var]);
        b.finish()
    }

    /// Emit `matvec_iq4_xs` compute shader for GGML `IQ4_XS` (`136 B / 256` elems — LFM3-1.7B GSQ-RCO!).
    ///
    /// Layout per 256-element super-block (`136` bytes):
    /// - `d: f16` (`bytes 0..2`)
    /// - `scales_h: u16` (`bytes 2..4`, 2 high bits per each of 8 sub-blocks)
    /// - `scales_l: [u8; 4]` (`bytes 4..8`, 4 low bits per sub-block -> 6-bit scale `ls`, `dl = d * (ls - 32)`)
    /// - `qs: [u8; 128]` (`bytes 8..136`, 8 sub-blocks × 16 bytes; low nibbles -> `0..16`, high -> `16..32`
    ///   indexed into the exact 16-entry `KVALUES_IQ4NL` non-linear codebook).
    pub fn emit_matvec_iq4_xs_spirv() -> Vec<u32> {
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
        let c8 = b.const_u32(u32_ty, 8);
        let c15 = b.const_u32(u32_ty, 15);
        let c16 = b.const_u32(u32_ty, 16);
        let c32 = b.const_u32(u32_ty, 32);
        let c64 = b.const_u32(u32_ty, LOCAL_SIZE_X);
        let c136 = b.const_u32(u32_ty, 136);
        let c255 = b.const_u32(u32_ty, 255);
        let c256 = b.const_u32(u32_ty, 256);
        let ci32 = b.const_i32(i32_ty, 32);
        let f0 = b.const_f32(f32_ty, 0.0);
        let scope_wg = b.const_u32(u32_ty, SCOPE_WORKGROUP);
        let sem_wg = b.const_u32(u32_ty, SEM_ACQ_REL_WORKGROUP);

        // Inline KVALUES_IQ4NL constant table in Function storage for O(1) indexed lookup.
        const KVALUES: [f32; 16] = [
            -127.0, -104.0, -83.0, -65.0, -49.0, -35.0, -22.0, -10.0, 1.0, 13.0, 25.0, 38.0, 53.0,
            69.0, 89.0, 113.0,
        ];
        let lut_elems: Vec<u32> = KVALUES.iter().map(|&v| b.const_f32(f32_ty, v)).collect();
        let lut_ty = b.type_array(f32_ty, c16);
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
        let ib_var = b.local_var(ptr_u32_fn);
        let k_var = b.local_var(ptr_u32_fn);
        let sum_var = b.local_var(ptr_f32_fn);
        let sb_sum_var = b.local_var(ptr_f32_fn);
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
        let n_blocks = b.op2(OP_UDIV, u32_ty, in_cols, c256);
        let row_blocks = b.op2(OP_IMUL, u32_ty, row, n_blocks);
        let row_bytes = b.op2(OP_IMUL, u32_ty, row_blocks, c136);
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
        let blk_bytes = b.op2(OP_IMUL, u32_ty, blk, c136);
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
        // Load scales_h (u16 at blk_off + 2)
        let sh_off0 = b.op2(OP_IADD, u32_ty, blk_off, c2);
        let sh_off1 = b.op2(OP_IADD, u32_ty, blk_off, c3);
        let sh0 = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            sh_off0,
        );
        let sh1 = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            sh_off1,
        );
        let sh1_hi = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, sh1, c8);
        let scales_h = b.op2(OP_BITWISE_OR, u32_ty, sh0, sh1_hi);
        let sl_base = b.op2(OP_IADD, u32_ty, blk_off, c4);
        let qs_base = b.op2(OP_IADD, u32_ty, blk_off, c8);
        let x_blk_base = b.op2(OP_IMUL, u32_ty, blk, c256);

        // 8 sub-blocks per super-block
        b.store(ib_var, c0);
        let ib_hdr = b.id();
        let ib_body = b.id();
        let ib_cont = b.id();
        let ib_exit = b.id();
        b.branch(ib_hdr);
        b.label(ib_hdr);
        let ib = b.load(u32_ty, ib_var);
        let ib_cond = b.op2(OP_ULESS_THAN, bool_ty, ib, c8);
        b.loop_merge(ib_exit, ib_cont);
        b.branch_cond(ib_cond, ib_body, ib_exit);

        b.label(ib_body);
        let ib_div2 = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, ib, c1);
        let ib_mod2 = b.op2(OP_BITWISE_AND, u32_ty, ib, c1);
        let sl_shift = b.op2(OP_IMUL, u32_ty, ib_mod2, c4);
        let sl_off = b.op2(OP_IADD, u32_ty, sl_base, ib_div2);
        let sl_byte = emit_load_u8(
            &mut b,
            w_var,
            ptr_u32_ssbo,
            u32_ty,
            c0,
            c2,
            c3,
            c8,
            c255,
            sl_off,
        );
        let sl_nib_raw = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, sl_byte, sl_shift);
        let sl_nib = b.op2(OP_BITWISE_AND, u32_ty, sl_nib_raw, c15);

        let sh_shift = b.op2(OP_IMUL, u32_ty, ib, c2);
        let sh_bits_raw = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, scales_h, sh_shift);
        let sh_bits = b.op2(OP_BITWISE_AND, u32_ty, sh_bits_raw, c3);
        let sh_shifted = b.op2(OP_SHIFT_LEFT_LOGICAL, u32_ty, sh_bits, c4);
        let ls_u = b.op2(OP_BITWISE_OR, u32_ty, sl_nib, sh_shifted);
        let ls_i = b.op1(OP_BITCAST, i32_ty, ls_u);
        let ls_centered = b.op2(OP_ISUB, i32_ty, ls_i, ci32);
        let ls_f = b.op1(OP_CONVERT_STOF, f32_ty, ls_centered);
        let dl = b.op2(OP_FMUL, f32_ty, d_f32, ls_f);

        let sb_q_off = b.op2(OP_IMUL, u32_ty, ib, c16);
        let sb_q_base = b.op2(OP_IADD, u32_ty, qs_base, sb_q_off);
        let sb_x_off = b.op2(OP_IMUL, u32_ty, ib, c32);
        let sb_x_base = b.op2(OP_IADD, u32_ty, x_blk_base, sb_x_off);

        b.store(k_var, c0);
        b.store(sb_sum_var, f0);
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
        let qb_off = b.op2(OP_IADD, u32_ty, sb_q_base, k);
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
        let lo_idx = b.op2(OP_BITWISE_AND, u32_ty, packed, c15);
        let hi_idx = b.op2(OP_SHIFT_RIGHT_LOGICAL, u32_ty, packed, c4);
        let lo_lut_ptr = b.access_chain(ptr_f32_fn, lut_var, &[lo_idx]);
        let hi_lut_ptr = b.access_chain(ptr_f32_fn, lut_var, &[hi_idx]);
        let lo_f = b.load(f32_ty, lo_lut_ptr);
        let hi_f = b.load(f32_ty, hi_lut_ptr);

        let x_lo_idx = b.op2(OP_IADD, u32_ty, sb_x_base, k);
        let x_hi_idx = b.op2(OP_IADD, u32_ty, x_lo_idx, c16);
        let xlp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_lo_idx]);
        let xhp = b.access_chain(ptr_f32_ssbo, x_var, &[c0, x_hi_idx]);
        let xl = b.load(f32_ty, xlp);
        let xh = b.load(f32_ty, xhp);
        let p_lo = b.op2(OP_FMUL, f32_ty, lo_f, xl);
        let p_hi = b.op2(OP_FMUL, f32_ty, hi_f, xh);
        let p_both = b.op2(OP_FADD, f32_ty, p_lo, p_hi);
        let sb_acc = b.load(f32_ty, sb_sum_var);
        let sb_acc2 = b.op2(OP_FADD, f32_ty, sb_acc, p_both);
        b.store(sb_sum_var, sb_acc2);
        b.branch(k_cont);

        b.label(k_cont);
        let nk = b.op2(OP_IADD, u32_ty, k, c1);
        b.store(k_var, nk);
        b.branch(k_hdr);
        b.label(k_exit);

        let sb_sum = b.load(f32_ty, sb_sum_var);
        let scaled = b.op2(OP_FMUL, f32_ty, dl, sb_sum);
        let acc = b.load(f32_ty, sum_var);
        let acc2 = b.op2(OP_FADD, f32_ty, acc, scaled);
        b.store(sum_var, acc2);
        b.branch(ib_cont);

        b.label(ib_cont);
        let nib = b.op2(OP_IADD, u32_ty, ib, c1);
        b.store(ib_var, nib);
        b.branch(ib_hdr);
        b.label(ib_exit);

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
            row,
            local_sum,
            shared_var,
            ptr_f32_wg,
            stride_var,
            out_var,
            ptr_f32_ssbo,
            bool_ty,
            u32_ty,
            f32_ty,
            c0,
            c1,
            c32,
            scope_wg,
            sem_wg,
        );
        b.branch(done_lbl);

        b.label(done_lbl);
        b.end_main();
        b.entry_point(main_fn, &[wg_var, lid_var]);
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
        let c32 = b.const_u32(u32_ty, 32);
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
            row,
            local_sum,
            shared_var,
            ptr_f32_wg,
            stride_var,
            out_var,
            ptr_f32_ssbo,
            bool_ty,
            u32_ty,
            f32_ty,
            c0,
            c1,
            c32,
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
// Dynamic Vulkan 1.1+ C ABI Loader & Compute Runtime (Unix / Android / Windows)
// ===========================================================================

#[cfg(any(unix, windows))]
mod vk_ffi {
    #![allow(non_camel_case_types, non_snake_case, dead_code)]

    #[cfg(unix)]
    use std::ffi::CStr;
    use std::ffi::{c_char, c_void};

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

/// Host-visible Vulkan storage buffer (zero-copy UMA on Android mobile GPUs).
#[cfg(any(unix, windows))]
struct VulkanStorageBuffer {
    buffer: vk_ffi::VkBuffer,
    memory: vk_ffi::VkDeviceMemory,
    mapped: *mut std::ffi::c_void,
    size_bytes: u64,
    coherent: bool,
}

/// Mutable per-dispatch Vulkan execution state protected by [`std::sync::Mutex`].
///
/// Grouping `queue`, `cmd_pool`, `cmd_buf`, `desc_pool`, `desc_set`, `fence`,
/// and `pipelines` under a single mutex serializes every host-buffer bind,
/// `vkUpdateDescriptorSets`, `vkResetCommandBuffer` / `vkBeginCommandBuffer`,
/// `vkQueueSubmit`, `vkWaitForFences`, readback, and buffer free end-to-end across
/// concurrent callers, satisfying Vulkan external-synchronization requirements
/// (`VUID-vkQueueSubmit-queue-*`, `VUID-vkResetCommandBuffer-*`,
/// `VUID-vkUpdateDescriptorSets-*`).
#[cfg(any(unix, windows))]
struct VulkanDispatchState {
    queue: vk_ffi::VkQueue,
    desc_pool: vk_ffi::VkDescriptorPool,
    desc_set: vk_ffi::VkDescriptorSet,
    cmd_pool: vk_ffi::VkCommandPool,
    cmd_buf: vk_ffi::VkCommandBuffer,
    fence: vk_ffi::VkFence,
    pipelines: std::collections::HashMap<VulkanKernelKind, vk_ffi::VkPipeline>,
    faulted: bool,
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
            disarmed: false,
        }
    }

    /// Disarm the cleanup guard once full initialization succeeds, transferring
    /// handle ownership into [`VulkanRuntimeInner`].
    fn disarm(
        &mut self,
    ) -> (
        vk_ffi::VulkanLibHandle,
        std::collections::HashMap<VulkanKernelKind, vk_ffi::VkPipeline>,
    ) {
        self.disarmed = true;
        let lib_handle = self
            .lib_handle
            .take()
            .expect("VulkanInitGuard lib_handle must be present before disarm");
        let pipelines = self.pipelines.drain(..).collect();
        (lib_handle, pipelines)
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
    destroy_desc_pool: vk_ffi::PfnDestroyDescriptorPool,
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
                for (_, pipe) in dispatch_guard.pipelines.drain() {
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

    /// Initialize a specific Vulkan physical device ordinal and pre-compile all SPIR-V compute pipelines.
    #[cfg(any(unix, windows))]
    pub fn new_on_device(ordinal: usize) -> Result<Self> {
        use std::ffi::{c_void, CStr};
        use std::ptr;
        use vk_ffi::*;

        unsafe {
            let (lib_handle, get_inst_proc) = open_vulkan_library()
                .ok_or_else(|| anyhow::anyhow!("Vulkan loader library not found"))?;
            let mut guard = VulkanInitGuard::new(lib_handle);

            macro_rules! load_inst {
                ($inst:expr, $name:literal, $ty:ty) => {{
                    let p = get_inst_proc($inst, $name.as_ptr());
                    if p.is_null() {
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
            let get_props2_raw =
                get_inst_proc(instance, c"vkGetPhysicalDeviceProperties2".as_ptr());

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

            // Common 3-SSBO descriptor set layout (bindings 0, 1, 2) + 16-byte push constants
            let bindings = [0u32, 1, 2].map(|b| VkDescriptorSetLayoutBinding {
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
                bindingCount: 3,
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
                size: 16,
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
                descriptorCount: 3,
            };
            let dp_ci = VkDescriptorPoolCreateInfo {
                sType: VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
                pNext: ptr::null(),
                flags: VK_DESCRIPTOR_POOL_CREATE_FREE_DESCRIPTOR_SET_BIT,
                maxSets: 1,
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

            let ds_ai = VkDescriptorSetAllocateInfo {
                sType: VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
                pNext: ptr::null(),
                descriptorPool: desc_pool,
                descriptorSetCount: 1,
                pSetLayouts: &desc_set_layout,
            };
            let mut desc_set: VkDescriptorSet = 0;
            ensure!(
                alloc_ds(device, &ds_ai, &mut desc_set) == VK_SUCCESS && desc_set != 0,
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

            // Compile all 7 pure-Rust SPIR-V 1.3 compute pipelines upfront.
            let entry_name: &CStr = c"main";
            for kind in [
                VulkanKernelKind::SiluMulF32,
                VulkanKernelKind::RmsNormF32,
                VulkanKernelKind::MatvecF32,
                VulkanKernelKind::MatvecQ8_0,
                VulkanKernelKind::MatvecQ4_0,
                VulkanKernelKind::MatvecIq4Xs,
                VulkanKernelKind::KvDotQ2_0Lloyd,
            ] {
                let code = kind.emit_spirv();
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
                    create_shader(device, &sm_ci, ptr::null(), &mut sm) == VK_SUCCESS && sm != 0,
                    "vkCreateShaderModule failed for {kind:?}"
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
                    "vkCreateComputePipelines failed for {kind:?} (VkResult={cres})"
                );
                guard.pipelines.push((kind, pipe));
            }

            let (lib_handle, pipelines) = guard.disarm();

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
                    dispatch: std::sync::Mutex::new(VulkanDispatchState {
                        queue,
                        desc_pool,
                        desc_set,
                        cmd_pool,
                        cmd_buf,
                        fence,
                        pipelines,
                        faulted: false,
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
            &[n, 0, 0, 0],
            groups_x,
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
            &[n, eps.to_bits(), 0, 0],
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
            &[out_rows_u32, in_cols_u32, push_offset, 0],
            out_rows_u32,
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
            &[out_rows_u32, in_cols_u32, push_offset, 0],
            out_rows_u32,
        )
    }

    #[cfg(any(unix, windows))]
    fn dispatch_3buf_f32_out(
        &self,
        kind: VulkanKernelKind,
        b0_bytes: &[u8],
        b1_bytes: &[u8],
        out: &mut [f32],
        push_constants: &[u32; 4],
        groups_x: u32,
    ) -> Result<()> {
        use std::ptr;
        use vk_ffi::*;

        ensure!(
            groups_x > 0,
            "Vulkan compute dispatch requires groups_x > 0"
        );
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
        // teardown under a single mutex; fail closed if a prior panic poisoned it.
        let mut state = self.rt.dispatch.lock().map_err(|_| {
            anyhow::anyhow!("Vulkan dispatch state mutex poisoned after prior panic")
        })?;
        ensure!(
            !state.faulted,
            "Vulkan dispatch queue is faulted after an unrecoverable device error"
        );

        let pipe = *state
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
                self.flush_if_needed(&b0);
                self.flush_if_needed(&b1);

                let infos = [
                    VkDescriptorBufferInfo {
                        buffer: b0.buffer,
                        offset: 0,
                        range: VK_WHOLE_SIZE,
                    },
                    VkDescriptorBufferInfo {
                        buffer: b1.buffer,
                        offset: 0,
                        range: VK_WHOLE_SIZE,
                    },
                    VkDescriptorBufferInfo {
                        buffer: b2.buffer,
                        offset: 0,
                        range: VK_WHOLE_SIZE,
                    },
                ];
                let writes = [0u32, 1, 2].map(|idx| VkWriteDescriptorSet {
                    sType: VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
                    pNext: ptr::null(),
                    dstSet: state.desc_set,
                    dstBinding: idx,
                    dstArrayElement: 0,
                    descriptorCount: 1,
                    descriptorType: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
                    pImageInfo: ptr::null(),
                    pBufferInfo: &infos[idx as usize],
                    pTexelBufferView: ptr::null(),
                });
                (self.rt.update_desc_sets)(self.rt.device, 3, writes.as_ptr(), 0, ptr::null());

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
                    &state.desc_set,
                    0,
                    ptr::null(),
                );
                (self.rt.cmd_push_constants)(
                    state.cmd_buf,
                    self.rt.pipeline_layout,
                    VK_SHADER_STAGE_COMPUTE_BIT,
                    0,
                    16,
                    push_constants.as_ptr().cast(),
                );
                (self.rt.cmd_dispatch)(state.cmd_buf, groups_x, 1, 1);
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
                ensure!(
                    (self.rt.wait_fences)(self.rt.device, 1, &state.fence, 1, 10_000_000_000)
                        == VK_SUCCESS,
                    "vkWaitForFences timed out or failed"
                );
                self.invalidate_if_needed(&b2);
                ptr::copy_nonoverlapping(
                    b2.mapped.cast::<u8>(),
                    out.as_mut_ptr().cast::<u8>(),
                    out_byte_len,
                );
                Ok(())
            }
        })();

        if run_res.is_err() && submitted {
            // Never destroy/free buffers while an uncompleted queue submission may
            // still be reading/writing them (`VUID-vkDestroyBuffer-buffer-00922`).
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

    #[cfg(any(unix, windows))]
    fn alloc_host_buffer(&self, size_bytes: u64) -> Result<VulkanStorageBuffer> {
        use std::ptr;
        use vk_ffi::*;

        ensure!(size_bytes > 0, "alloc_host_buffer requires size_bytes > 0");
        let padded = size_bytes
            .max(4)
            .checked_add(3)
            .map(|v| v & !3)
            .ok_or_else(|| anyhow::anyhow!("Vulkan storage buffer padded size overflows u64"))?;
        if self.info.max_storage_buffer_range > 0 {
            let max_range = u64::from(self.info.max_storage_buffer_range);
            ensure!(
                padded <= max_range,
                "Vulkan storage buffer ({padded} B) exceeds device maxStorageBufferRange ({max_range} B)"
            );
        }
        unsafe {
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
                (self.rt.create_buffer)(self.rt.device, &bci, ptr::null(), &mut buffer)
                    == VK_SUCCESS,
                "vkCreateBuffer failed"
            );
            let mut reqs = std::mem::zeroed::<VkMemoryRequirements>();
            (self.rt.get_buf_mem_reqs)(self.rt.device, buffer, &mut reqs);

            let (mem_type_idx, coherent) =
                select_host_visible_memory_type(&self.rt.mem_props, reqs.memoryTypeBits)
                    .ok_or_else(|| {
                        (self.rt.destroy_buffer)(self.rt.device, buffer, ptr::null());
                        anyhow::anyhow!("no HOST_VISIBLE Vulkan memory type available")
                    })?;

            let alloc_size = if coherent {
                reqs.size
            } else {
                let atom = self.rt.non_coherent_atom.max(1);
                match reqs
                    .size
                    .checked_add(atom - 1)
                    .and_then(|v| (v / atom).checked_mul(atom))
                {
                    Some(rounded) => rounded,
                    None => {
                        (self.rt.destroy_buffer)(self.rt.device, buffer, ptr::null());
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
            if (self.rt.allocate_memory)(self.rt.device, &mai, ptr::null(), &mut memory)
                != VK_SUCCESS
            {
                (self.rt.destroy_buffer)(self.rt.device, buffer, ptr::null());
                bail!("vkAllocateMemory failed ({alloc_size} B)");
            }
            if (self.rt.bind_buffer_memory)(self.rt.device, buffer, memory, 0) != VK_SUCCESS {
                (self.rt.free_memory)(self.rt.device, memory, ptr::null());
                (self.rt.destroy_buffer)(self.rt.device, buffer, ptr::null());
                bail!("vkBindBufferMemory failed");
            }
            let mut mapped: *mut std::ffi::c_void = ptr::null_mut();
            if (self.rt.map_memory)(self.rt.device, memory, 0, VK_WHOLE_SIZE, 0, &mut mapped)
                != VK_SUCCESS
                || mapped.is_null()
            {
                (self.rt.free_memory)(self.rt.device, memory, ptr::null());
                (self.rt.destroy_buffer)(self.rt.device, buffer, ptr::null());
                bail!("vkMapMemory failed");
            }
            Ok(VulkanStorageBuffer {
                buffer,
                memory,
                mapped,
                size_bytes: alloc_size,
                coherent,
            })
        }
    }

    #[cfg(any(unix, windows))]
    unsafe fn flush_if_needed(&self, buf: &VulkanStorageBuffer) {
        if !buf.coherent {
            let range = vk_ffi::VkMappedMemoryRange {
                sType: vk_ffi::VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                pNext: std::ptr::null(),
                memory: buf.memory,
                offset: 0,
                size: buf.size_bytes,
            };
            let _ = (self.rt.flush_mem)(self.rt.device, 1, &range);
        }
    }

    #[cfg(any(unix, windows))]
    unsafe fn invalidate_if_needed(&self, buf: &VulkanStorageBuffer) {
        if !buf.coherent {
            let range = vk_ffi::VkMappedMemoryRange {
                sType: vk_ffi::VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                pNext: std::ptr::null(),
                memory: buf.memory,
                offset: 0,
                size: buf.size_bytes,
            };
            let _ = (self.rt.invalidate_mem)(self.rt.device, 1, &range);
        }
    }

    #[cfg(any(unix, windows))]
    fn free_host_buffer(&self, buf: VulkanStorageBuffer) {
        unsafe {
            (self.rt.unmap_memory)(self.rt.device, buf.memory);
            (self.rt.destroy_buffer)(self.rt.device, buf.buffer, std::ptr::null());
            (self.rt.free_memory)(self.rt.device, buf.memory, std::ptr::null());
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_six_emitted_spirv_shaders_pass_structural_validation() {
        for kind in [
            VulkanKernelKind::SiluMulF32,
            VulkanKernelKind::RmsNormF32,
            VulkanKernelKind::MatvecF32,
            VulkanKernelKind::MatvecQ8_0,
            VulkanKernelKind::MatvecQ4_0,
            VulkanKernelKind::MatvecIq4Xs,
            VulkanKernelKind::KvDotQ2_0Lloyd,
        ] {
            let words = kind.emit_spirv();
            let summary = spirv::validate_spirv_binary(&words)
                .unwrap_or_else(|e| panic!("SPIR-V validation failed for {kind:?}: {e}"));
            assert_eq!(summary.entry_points, 1, "{kind:?} entry points");
            assert_eq!(summary.functions, 1, "{kind:?} functions");
            assert!(
                summary.instruction_count >= 25,
                "{kind:?} too few instructions: {}",
                summary.instruction_count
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
        if let Ok(vk) = VulkanComputeBackend::try_new() {
            let gate = vec![0.5f32, -1.0, 2.0, 0.0];
            let up = vec![2.0f32, 3.0, -1.5, 4.0];
            let mut out = vec![0.0f32; 4];
            vk.silu_mul_f32(&gate, &up, &mut out)
                .expect("Vulkan silu_mul_f32");
            for i in 0..4 {
                let expected = (gate[i] / (1.0 + (-gate[i]).exp())) * up[i];
                assert!((out[i] - expected).abs() < 1e-4, "silu mismatch at {i}");
            }

            let x = vec![1.0f32, -2.0, 3.0, -4.0];
            let w = vec![1.0f32, 0.5, 2.0, 1.5];
            let mut y = vec![0.0f32; 4];
            vk.rmsnorm_f32(&x, &w, 1e-5, &mut y)
                .expect("Vulkan rmsnorm_f32");
            let inv_rms = 1.0 / (x.iter().map(|v| v * v).sum::<f32>() / 4.0 + 1e-5).sqrt();
            for i in 0..4 {
                let expected = x[i] * inv_rms * w[i];
                assert!((y[i] - expected).abs() < 1e-4, "rmsnorm mismatch at {i}");
            }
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
            pub desc_buffers: [u64; 3],
            pub push_constants: [u32; 4],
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
            _sz: u32,
            vals: *const c_void,
        ) {
            let st = MockVkDeviceState::from_dev(cb);
            let words = std::slice::from_raw_parts(vals.cast::<u32>(), 4);
            st.shared_exec
                .lock()
                .unwrap()
                .push_constants
                .copy_from_slice(words);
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
            for (idx, kind) in [
                VulkanKernelKind::SiluMulF32,
                VulkanKernelKind::RmsNormF32,
                VulkanKernelKind::MatvecF32,
                VulkanKernelKind::MatvecQ8_0,
                VulkanKernelKind::MatvecQ4_0,
                VulkanKernelKind::MatvecIq4Xs,
                VulkanKernelKind::KvDotQ2_0Lloyd,
            ]
            .into_iter()
            .enumerate()
            {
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
                max_compute_shared_memory_size: 32768,
                compute_queue_family: 0,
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
                    dispatch: Mutex::new(VulkanDispatchState {
                        queue: dev_ptr,
                        desc_pool: 0x103,
                        desc_set: 0x104,
                        cmd_pool: 0x105,
                        cmd_buf: dev_ptr,
                        fence: 0x106,
                        pipelines,
                        faulted: false,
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
                    destroy_desc_pool: mock_destroy_dp,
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
            let (_lib, pipes) = guard.disarm();
            assert_eq!(pipes.get(&VulkanKernelKind::SiluMulF32), Some(&0xCC));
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
}
