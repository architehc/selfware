//! Strata-inspired unified pure-Rust compute backend abstraction and
//! hardware-agnostic tensor/quantization IR (`KernelIr`).
//!
//! Coordinates zero-external-toolchain execution across:
//! - **CPU SIMD**: Scalar, ARM64 NEON (`sdot` / `i8mm`), x86_64 AVX2+FMA,
//!   and x86_64 AVX-512F + AVX-512BW + AVX-512VL + AVX-512VNNI (`vpdpbusd`).
//! - **Apple Silicon Metal** (`gpu_metal`): Pure-Rust `Metal.framework` /
//!   `libobjc` runtime FFI with runtime-compiled MSL compute shaders and
//!   zero-copy unified-memory (`MTLResourceStorageModeShared`) weight mapping.
//! - **NVIDIA CUDA** (`gpu_cuda`): Pure-Rust dynamic `libcuda`/`nvcuda` driver
//!   loader (`libloading`), built-in PTX 7.8 code emitter (`dp4a` + warp
//!   shuffles), and optional NVRTC runtime JIT — zero `nvcc` at build time.
//! - **AMD MLIR / AMDGCN / ROCm HIP** (`gpu_amd_mlir`): Pure-Rust MLIR dialect
//!   (`gpu`/`linalg`/`amdgpu`/`rocdl`) and AMDGCN LLVM IR emitter plus dynamic
//!   `libamdhip64` / `libhiprtc` runtime — zero ROCm SDK at build time.
//! - **Vulkan** (`gpu_vulkan`): Cross-OS (Linux/Android/Windows) dynamic Vulkan
//!   physical-device probe + SPIR-V compute primitives (`libvulkan`/`vulkan-1.dll`).
//!   Pure-Rust GGUF model inference currently routes across Metal, CUDA, AMD
//!   MLIR/HIP, and CPU SIMD.
//!
//! Honest status guarantee (`AGENTS.md` Rule 3): every backend reports whether
//! hardware execution is actually active, what compilation tier is live, and
//! falls back cleanly to CPU SIMD when a requested GPU is absent.

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{bail, ensure, Result};
use serde::{Deserialize, Serialize};
use tracing::debug;

use super::gguf_preflight::GgmlType;
use super::gpu_amd_mlir::{
    AmdCompilePath, AmdDeviceBuffer, AmdMatvecJob, AmdMlirComputeBackend, AmdMlirProbeStatus,
    AmdUmaMapping,
};
use super::gpu_cuda::{
    format_cuda_devices_summary, ptx_emitter::PtxTarget, rank_cuda_devices, CudaComputeBackend,
    CudaDeviceBuffer, CudaMatvecJob, CudaProbeStatus,
};
use super::gpu_metal::{MetalComputeBackend, MetalDeviceInfo, MetalMatvecJob, MetalWeightRegion};
use super::gpu_opencl::{
    OpenClComputeBackend, OpenClKernelKind, OpenClProbeStatus, OpenClWeightRegion,
};
use super::gpu_vulkan::{
    VulkanComputeBackend, VulkanMatvecJob, VulkanProbeStatus, VulkanWeightRegion,
};
use super::quant_kernels::{
    cpu_isa_supports_tier, detect_hw_cpu_isa, parse_requested_cpu_isa, CpuIsa,
};

/// User- or auto-selected pure-Rust compute execution target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ComputeDevicePreference {
    /// Automatically pick the fastest verified local accelerator (Metal on
    /// Apple Silicon, CUDA on NVIDIA, AMD MLIR/HIP on ROCm, Vulkan 1.1+ SPIR-V
    /// on Android/Linux GPUs, else highest CPU SIMD tier).
    #[default]
    Auto,
    /// Force pure-Rust CPU SIMD execution (respecting `SELFWARE_FORCE_ISA`).
    Cpu,
    /// Force Apple Silicon Metal GPU compute (`gpu_metal`).
    Metal,
    /// Force NVIDIA CUDA driver + PTX/NVRTC GPU compute (`gpu_cuda`), auto-ranking
    /// multi-GPU systems or honoring `SELFWARE_CUDA_DEVICE`.
    Cuda,
    /// Force a specific NVIDIA CUDA GPU device ordinal (`cuda:<N>`).
    CudaOrdinal(usize),
    /// Force AMD MLIR / AMDGCN / ROCm HIP GPU compute (`gpu_amd_mlir`).
    AmdMlir,
    /// Force a specific AMD ROCm/HIP GPU device ordinal (`amd-mlir:<N>`).
    AmdMlirOrdinal(usize),
    /// Force Vulkan 1.1+ SPIR-V 1.3 GPU compute (`gpu_vulkan`).
    Vulkan,
    /// Force a specific Vulkan GPU device ordinal (`vulkan:<N>`).
    VulkanOrdinal(usize),
    /// Force OpenCL 1.2+ GPU compute (`gpu_opencl`, Adreno `image2d_t` / PowerVR / Mali).
    OpenCl,
    /// Force a specific OpenCL GPU device ordinal (`opencl:<N>`).
    OpenClOrdinal(usize),
}

impl ComputeDevicePreference {
    /// Canonical lowercase backend family identifier (`"cuda"` for both `Cuda`
    /// and `CudaOrdinal(_)`; use `Display` / `.to_string()` when preserving an
    /// explicit ordinal suffix such as `"cuda:1"` or `"vulkan:0"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Cpu => "cpu",
            Self::Metal => "metal",
            Self::Cuda | Self::CudaOrdinal(_) => "cuda",
            Self::AmdMlir | Self::AmdMlirOrdinal(_) => "amd-mlir",
            Self::Vulkan | Self::VulkanOrdinal(_) => "vulkan",
            Self::OpenCl | Self::OpenClOrdinal(_) => "opencl",
        }
    }

    /// Parse a CLI or environment value (`SELFWARE_ENGINE_DEVICE`) into a
    /// [`ComputeDevicePreference`], supporting optional `:<ordinal>` suffixes
    /// (e.g. `"cuda:0"`, `"cuda:1"`, `"nvidia:1"`, `"amd-mlir:0"`, `"rocm:1"`, `"vulkan:0"`, `"opencl:0"`).
    pub fn from_cli_str(raw: &str) -> Option<Self> {
        let lowered = raw.trim().to_ascii_lowercase();
        if let Some((prefix, suffix)) = lowered.split_once(':') {
            let ord_str = suffix.trim();
            if ord_str.is_empty() {
                return None;
            }
            let ord = ord_str.parse::<usize>().ok()?;
            return match prefix.trim() {
                "cuda" | "nvidia" | "ptx" => Some(Self::CudaOrdinal(ord)),
                "amd" | "rocm" | "hip" | "mlir" | "amd-mlir" | "amd_mlir" | "amdgpu" => {
                    Some(Self::AmdMlirOrdinal(ord))
                }
                "vulkan" | "vk" => Some(Self::VulkanOrdinal(ord)),
                "opencl" | "ocl" | "cl" => Some(Self::OpenClOrdinal(ord)),
                _ => None,
            };
        }
        match lowered.as_str() {
            "" | "auto" => Some(Self::Auto),
            "cpu" | "simd" | "avx2" | "avx512" | "neon" => Some(Self::Cpu),
            "metal" | "mps" | "apple" => Some(Self::Metal),
            "cuda" | "nvidia" | "ptx" => Some(Self::Cuda),
            "amd" | "rocm" | "hip" | "mlir" | "amd-mlir" | "amd_mlir" | "amdgpu" => {
                Some(Self::AmdMlir)
            }
            "vulkan" | "vk" => Some(Self::Vulkan),
            "opencl" | "ocl" | "cl" => Some(Self::OpenCl),
            _ => None,
        }
    }

    /// Resolve preference from an explicit CLI override or the
    /// `SELFWARE_ENGINE_DEVICE` environment variable.
    pub fn resolve(cli_override: Option<Self>) -> Self {
        if let Some(pref) = cli_override {
            return pref;
        }
        std::env::var("SELFWARE_ENGINE_DEVICE")
            .ok()
            .and_then(|v| Self::from_cli_str(&v))
            .unwrap_or(Self::Auto)
    }

    /// Strict fail-closed resolution of an explicit CLI override or
    /// `SELFWARE_ENGINE_DEVICE`. Rejects malformed or negative/non-numeric
    /// `cuda:<ordinal>` values instead of silently falling back to `Auto`.
    pub fn try_resolve(cli_override: Option<Self>) -> Result<Self> {
        if let Some(pref) = cli_override {
            if pref != Self::Auto {
                return Ok(pref);
            }
        }
        match std::env::var("SELFWARE_ENGINE_DEVICE") {
            Ok(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    Ok(cli_override.unwrap_or(Self::Auto))
                } else {
                    Self::from_cli_str(trimmed).ok_or_else(|| {
                        anyhow::anyhow!(
                            "invalid compute device `{trimmed}` in SELFWARE_ENGINE_DEVICE (expected: auto, cpu, metal, cuda, cuda:<N>, amd-mlir, amd-mlir:<N>, vulkan, vulkan:<N>, opencl, or opencl:<N>)"
                        )
                    })
                }
            }
            Err(std::env::VarError::NotPresent) => Ok(cli_override.unwrap_or(Self::Auto)),
            Err(std::env::VarError::NotUnicode(_)) => {
                bail!("SELFWARE_ENGINE_DEVICE contains non-UTF-8 bytes")
            }
        }
    }

    /// Explicit zero-based CUDA ordinal if this preference is [`Self::CudaOrdinal`].
    #[inline]
    pub fn explicit_cuda_ordinal(self) -> Option<usize> {
        match self {
            Self::CudaOrdinal(ord) => Some(ord),
            _ => None,
        }
    }
}

impl fmt::Display for ComputeDevicePreference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::CudaOrdinal(ord) => write!(f, "cuda:{ord}"),
            Self::AmdMlirOrdinal(ord) => write!(f, "amd-mlir:{ord}"),
            Self::VulkanOrdinal(ord) => write!(f, "vulkan:{ord}"),
            Self::OpenClOrdinal(ord) => write!(f, "opencl:{ord}"),
            other => f.write_str(other.as_str()),
        }
    }
}

/// Active pure-Rust compute execution backend kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ComputeBackendKind {
    /// Pure-Rust CPU SIMD (`Scalar`, `NEON`, `SME2`, `AVX2+FMA`, `AVX-512VNNI`).
    CpuSimd,
    /// Pure-Rust Apple Metal GPU (`Metal.framework` + runtime MSL JIT).
    AppleMetal,
    /// Pure-Rust NVIDIA CUDA GPU (`libcuda` + PTX 7.8 / NVRTC JIT).
    NvidiaCuda,
    /// Pure-Rust AMD MLIR / AMDGCN / ROCm HIP GPU (`libamdhip64` + MLIR/HIPRTC).
    AmdMlirHip,
    /// Pure-Rust Vulkan 1.1+ SPIR-V 1.3 GPU (`libvulkan` + zero-dependency SPIR-V emitter).
    Vulkan,
    /// Pure-Rust OpenCL 1.2+ GPU (`libOpenCL.so` + Adreno `image2d_t` / GSQ-RCO / TurboQuant JIT).
    OpenCl,
}

impl ComputeBackendKind {
    /// Canonical lowercase backend label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CpuSimd => "cpu-simd",
            Self::AppleMetal => "apple-metal",
            Self::NvidiaCuda => "nvidia-cuda",
            Self::AmdMlirHip => "amd-mlir-hip",
            Self::Vulkan => "vulkan-gpu",
            Self::OpenCl => "opencl-gpu",
        }
    }

    /// Returns `true` when this backend executes tensor kernels on a GPU.
    pub fn is_gpu(self) -> bool {
        !matches!(self, Self::CpuSimd)
    }
}

/// Honest 3-state hardware accelerator availability (`AGENTS.md` Rule 3).
///
/// Distinguishes an absent accelerator (`Unavailable`) from an enumerated
/// GPU that failed initialization, kernel compilation, or live CPU-vs-GPU
/// smoke parity (`Degraded`), guaranteeing callers that explicitly request
/// CUDA or Vulkan never receive a silent CPU or model substitution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum BackendAvailability {
    /// Accelerator initialized and passed its live numeric / smoke parity gate.
    Ready,
    /// Accelerator driver/device was detected, but initialization or live
    /// CPU-vs-GPU smoke parity failed (e.g. Stream-0 DMA race, zero tokens,
    /// or logit NaN/divergence).
    Degraded {
        /// Exact diagnostic failure reason captured during init or smoke parity.
        reason: String,
    },
    /// Accelerator driver, runtime binary, or physical device is absent on this host.
    Unavailable {
        /// Honest diagnostic reason explaining why the backend is absent.
        reason: String,
    },
}

impl BackendAvailability {
    /// Returns `true` iff the accelerator is [`Self::Ready`].
    #[inline]
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    /// Returns `true` iff the accelerator is [`Self::Degraded`].
    #[inline]
    pub fn is_degraded(&self) -> bool {
        matches!(self, Self::Degraded { .. })
    }

    /// Diagnostic reason when [`Self::Degraded`] or [`Self::Unavailable`].
    #[inline]
    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Ready => None,
            Self::Degraded { reason } | Self::Unavailable { reason } => Some(reason.as_str()),
        }
    }
}

impl fmt::Display for ComputeBackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Honest, measured capability summary for a probed pure-Rust compute backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComputeBackendReport {
    /// Backend category.
    pub kind: ComputeBackendKind,
    /// Whether this backend can execute real neural kernels on this host right now.
    pub available: bool,
    /// Human-readable device or CPU ISA name.
    pub device_name: String,
    /// Zero-based hardware device ordinal (`Some(0)`, `Some(1)`, ...) for enumerated
    /// GPU devices; `None` for CPU SIMD or unavailable/unenumerated backends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_ordinal: Option<u32>,
    /// Whether live numeric / smoke parity has been verified on this host (`false`
    /// when unavailable, simulated, unprobed, failed, or bypassed via
    /// `SELFWARE_CUDA_SKIP_PARITY=1` / `SELFWARE_VULKAN_SKIP_PARITY=1`).
    #[serde(default)]
    pub parity_verified: bool,
    /// Whether the live numeric smoke parity gate was explicitly bypassed (e.g.
    /// `SELFWARE_CUDA_SKIP_PARITY=1` or `SELFWARE_VULKAN_SKIP_PARITY=1`). When `true`,
    /// `parity_verified` MUST be `false` and the backend MUST NEVER be presented as `Ready`.
    #[serde(default)]
    pub parity_skipped: bool,
    /// Compilation / dispatch mechanism (e.g. `"runtime-msl-jit"`,
    /// `"ptx-7.8-emitter+nvrtc"`, `"mlir-amdgcn+hiprtc"`, `"avx512-vnni"`).
    pub compiler_pipeline: String,
    /// True when the accelerator shares host RAM with zero-copy weight mapping
    /// (Apple Silicon UMA, AMD Strix Halo UMA, or CPU SIMD).
    pub unified_memory: bool,
    /// Usable accelerator memory in bytes (`0` if unavailable or unmeasured).
    pub memory_bytes: u64,
    /// Warp / wavefront / SIMD lane width.
    pub simd_width: u32,
    /// Honest diagnostic detail explaining readiness or why unavailable.
    pub detail: String,
}

impl ComputeBackendReport {
    /// Returns `true` whenever numeric smoke parity was explicitly bypassed
    /// (`parity_skipped == true` or legacy `detail` marker `"parity_skipped=true"`).
    #[inline]
    pub fn is_parity_skipped(&self) -> bool {
        self.parity_skipped || self.detail.contains("parity_skipped=true")
    }

    /// Extract the clean hardware GPU product name without any multi-GPU
    /// `"cuda:<N> — "` / `"vulkan:<N> — "` / `"amd-mlir:<N> — "` / `"opencl:<N> — "` prefix,
    /// returning `None` when the backend is unavailable/placeholder.
    pub fn hardware_device_name(&self) -> Option<&str> {
        let trimmed = self.device_name.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("unavailable")
            || trimmed.eq_ignore_ascii_case("disabled")
            || trimmed.starts_with("compiler-only")
        {
            return None;
        }
        if let Some((prefix, rest)) = trimmed.split_once(" — ") {
            if prefix.contains(':') {
                let cleaned = rest.trim();
                if !cleaned.is_empty() {
                    return Some(cleaned);
                }
            }
        }
        Some(trimmed)
    }

    /// Classify this report into an honest 3-state [`BackendAvailability`]
    /// (`Ready`, `Degraded`, or `Unavailable`).
    ///
    /// Never returns [`BackendAvailability::Ready`] when `is_parity_skipped()` is true
    /// or when a GPU accelerator lacks `parity_verified == true` (`AGENTS.md` Rule 3).
    pub fn availability(&self) -> BackendAvailability {
        if self.is_parity_skipped() {
            return BackendAvailability::Degraded {
                reason: format!(
                    "{} numeric smoke parity gate bypassed (parity_skipped=true; parity not verified)",
                    self.kind.as_str()
                ),
            };
        }
        if self.available {
            if self.kind.is_gpu() && !self.parity_verified {
                return BackendAvailability::Degraded {
                    reason: format!(
                        "{} numeric smoke parity not verified on current host (parity_verified=false)",
                        self.kind.as_str()
                    ),
                };
            }
            return BackendAvailability::Ready;
        }
        let trimmed = self.detail.trim();
        if let Some(rest) = trimmed.strip_prefix("[degraded]") {
            return BackendAvailability::Degraded {
                reason: rest.trim().to_string(),
            };
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower.contains("parity safety gate failed")
            || lower.contains("smoke parity")
            || lower.contains("trial module load failed")
            || lower.contains("none passed module load verification")
        {
            return BackendAvailability::Degraded {
                reason: trimmed.to_string(),
            };
        }
        BackendAvailability::Unavailable {
            reason: trimmed.to_string(),
        }
    }
}

/// Hardware-agnostic kernel IR operation emitted by pure-Rust engines and
/// lowered to MSL (Metal), PTX/CUDA (NVIDIA), MLIR/AMDGCN/HIP (AMD), or
/// AVX-512VNNI / AVX2 / NEON (CPU).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum KernelIrOp {
    /// Quantized matrix-vector multiply `out[r] = dot(W[r], x)` over a
    /// contiguous `[out_rows, in_cols]` GGML-quantized tensor.
    QuantMatvec {
        /// GGML storage format for the weight matrix.
        qtype: GgmlType,
        /// Number of output rows.
        out_rows: usize,
        /// Input vector length (columns).
        in_cols: usize,
        /// Byte offset inside the mapped GGUF weight region.
        weight_byte_offset: usize,
    },
    /// Root-mean-square layer normalization `y = x * rsqrt(mean(x^2) + eps) * w`.
    RmsNorm {
        /// Vector length.
        dim: usize,
        /// Numerical epsilon.
        eps: f32,
    },
    /// Fused SwiGLU elementwise gate `out[i] = silu(gate[i]) * up[i]`.
    SiluMul {
        /// Vector length.
        dim: usize,
    },
    /// Fused GeGLU elementwise gate `out[i] = gelu_tanh(gate[i]) * up[i]`.
    GegluMul {
        /// Vector length.
        dim: usize,
    },
    /// Normalized Sylvester Fast Walsh-Hadamard Transform (`prism.hadamard`).
    PrismHadamard {
        /// Total vector width (multiple of `block_size`).
        dim: usize,
        /// Power-of-two Hadamard block size (e.g. `128`).
        block_size: usize,
    },
}

impl KernelIrOp {
    /// Canonical kernel symbol stem shared across MSL, PTX, MLIR, and HIP
    /// emitters.
    pub fn symbol_name(&self) -> String {
        match self {
            Self::QuantMatvec { qtype, .. } => {
                format!("selfware_matvec_{}", qtype.name().to_ascii_lowercase())
            }
            Self::RmsNorm { .. } => "selfware_rmsnorm_f32".to_string(),
            Self::SiluMul { .. } => "selfware_silu_mul_f32".to_string(),
            Self::GegluMul { .. } => "selfware_geglu_mul_f32".to_string(),
            Self::PrismHadamard { block_size, .. } => {
                format!("selfware_prism_hadamard_{block_size}")
            }
        }
    }

    /// Validate architectural invariants before code generation or dispatch.
    pub fn validate(&self) -> Result<()> {
        match *self {
            Self::QuantMatvec {
                qtype,
                out_rows,
                in_cols,
                ..
            } => {
                if out_rows == 0 || in_cols == 0 {
                    bail!(
                        "QuantMatvec requires non-zero dimensions (got {out_rows}x{in_cols} for {})",
                        qtype.name()
                    );
                }
                let qk = qtype
                    .block_geometry()
                    .map(|(elems, _)| elems as usize)
                    .unwrap_or(1);
                if qk > 1 && !in_cols.is_multiple_of(qk) {
                    bail!(
                        "QuantMatvec in_cols={in_cols} is not divisible by {} block size {qk}",
                        qtype.name()
                    );
                }
                Ok(())
            }
            Self::RmsNorm { dim, eps } => {
                if dim == 0 || !eps.is_finite() || eps <= 0.0 {
                    bail!("RmsNorm requires dim > 0 and finite eps > 0 (got dim={dim}, eps={eps})");
                }
                Ok(())
            }
            Self::SiluMul { dim } | Self::GegluMul { dim } => {
                if dim == 0 {
                    bail!("elementwise gate requires dim > 0");
                }
                Ok(())
            }
            Self::PrismHadamard { dim, block_size } => {
                if dim == 0
                    || block_size == 0
                    || !block_size.is_power_of_two()
                    || !dim.is_multiple_of(block_size)
                {
                    bail!(
                        "PrismHadamard requires power-of-two block_size dividing dim (got dim={dim}, block_size={block_size})"
                    );
                }
                Ok(())
            }
        }
    }
}

#[inline]
const fn cpu_isa_pipeline_and_width(isa: CpuIsa) -> (&'static str, u32) {
    match isa {
        CpuIsa::X86Avx512Vnni => ("x86_64-avx512f-bw-vl-vnni+x4", 16),
        CpuIsa::X86Avx2Fma => ("x86_64-avx2-fma+x4", 8),
        CpuIsa::Arm64Sme2 => ("aarch64-sme2-smopa+i8mm+x4", 16),
        CpuIsa::Arm64NeonI8mm => ("aarch64-neon-sdot-i8mm+x4", 4),
        CpuIsa::Arm64NeonDotProd => ("aarch64-neon-sdot+x4", 4),
        CpuIsa::Arm64Neon => ("aarch64-neon+x4", 4),
        CpuIsa::Scalar => ("portable-scalar", 1),
    }
}

/// Deterministically evaluate the pure-Rust CPU SIMD compute backend report
/// for a host with measured capability `hw_isa` and an optional `SELFWARE_FORCE_ISA`
/// value. Fails closed (`available: false`) whenever `force_override` is
/// non-empty and requests an unrecognized tier or a tier `hw_isa` cannot execute.
pub fn probe_cpu_simd_backend_for_host(
    hw_isa: CpuIsa,
    force_override: Option<&str>,
) -> ComputeBackendReport {
    let trimmed = force_override.map(str::trim).filter(|s| !s.is_empty());
    match trimmed {
        None => {
            let (compiler_pipeline, simd_width) = cpu_isa_pipeline_and_width(hw_isa);
            ComputeBackendReport {
                kind: ComputeBackendKind::CpuSimd,
                available: true,
                device_name: format!("CPU ({})", hw_isa.label()),
                device_ordinal: None,
                parity_verified: true,
                parity_skipped: false,
                compiler_pipeline: compiler_pipeline.to_string(),
                unified_memory: true,
                memory_bytes: 0,
                simd_width,
                detail: format!(
                    "Active CPU SIMD tier `{}` with 4-row shared-activation matvec",
                    hw_isa.label()
                ),
            }
        }
        Some(raw) => match parse_requested_cpu_isa(raw) {
            Some(requested_isa) if cpu_isa_supports_tier(hw_isa, requested_isa) => {
                let (compiler_pipeline, simd_width) = cpu_isa_pipeline_and_width(requested_isa);
                ComputeBackendReport {
                    kind: ComputeBackendKind::CpuSimd,
                    available: true,
                    device_name: format!("CPU ({})", requested_isa.label()),
                    device_ordinal: None,
                    parity_verified: true,
                    parity_skipped: false,
                    compiler_pipeline: compiler_pipeline.to_string(),
                    unified_memory: true,
                    memory_bytes: 0,
                    simd_width,
                    detail: format!(
                        "Forced CPU SIMD tier `{}` via SELFWARE_FORCE_ISA (host supports `{}`)",
                        requested_isa.label(),
                        hw_isa.label()
                    ),
                }
            }
            Some(requested_isa) => {
                let (compiler_pipeline, _) = cpu_isa_pipeline_and_width(requested_isa);
                ComputeBackendReport {
                    kind: ComputeBackendKind::CpuSimd,
                    available: false,
                    device_name: format!(
                        "CPU ({} — unsupported on host {})",
                        requested_isa.label(),
                        hw_isa.label()
                    ),
                    device_ordinal: None,
                    parity_verified: false,
                    parity_skipped: false,
                    compiler_pipeline: compiler_pipeline.to_string(),
                    unified_memory: true,
                    memory_bytes: 0,
                    simd_width: 0,
                    detail: format!(
                        "Requested CPU SIMD tier `{}` via SELFWARE_FORCE_ISA=`{}` is not supported by host hardware `{}`",
                        requested_isa.label(),
                        raw,
                        hw_isa.label()
                    ),
                }
            }
            None => ComputeBackendReport {
                kind: ComputeBackendKind::CpuSimd,
                available: false,
                device_name: format!(
                    "CPU (invalid SELFWARE_FORCE_ISA — unsupported on host {})",
                    hw_isa.label()
                ),
                device_ordinal: None,
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: "unavailable".to_string(),
                unified_memory: true,
                memory_bytes: 0,
                simd_width: 0,
                detail: format!(
                    "Unrecognized CPU SIMD tier `{}` in SELFWARE_FORCE_ISA (host supports `{}`; expected scalar, avx2, avx512, neon, dotprod, i8mm, or sme2)",
                    raw,
                    hw_isa.label()
                ),
            },
        },
    }
}

/// Probe the pure-Rust CPU SIMD compute backend against the running host hardware
/// with an explicit `SELFWARE_FORCE_ISA` override string.
pub fn probe_cpu_simd_backend_with_override(force_override: Option<&str>) -> ComputeBackendReport {
    probe_cpu_simd_backend_for_host(detect_hw_cpu_isa(), force_override)
}

/// Probe the pure-Rust CPU SIMD compute backend on this host.
pub fn probe_cpu_simd_backend() -> ComputeBackendReport {
    let forced = std::env::var("SELFWARE_FORCE_ISA").ok();
    probe_cpu_simd_backend_with_override(forced.as_deref())
}

/// Minimum threadgroup width required by Metal `rmsnorm_f32` and full-attention
/// compute kernels.
const METAL_MIN_THREADS_PER_THREADGROUP: usize = 256;

/// Returns `true` when `info` reports a measured 32-wide simdgroup execution
/// width (probed directly from `[MTLComputePipelineState threadExecutionWidth]`
/// — never inferred from GPU family metadata) and at least `256` threads per
/// threadgroup.
fn metal_supports_32_wide_kernels(info: &MetalDeviceInfo) -> bool {
    info.simd_width() == 32 && info.max_threads_per_threadgroup >= METAL_MIN_THREADS_PER_THREADGROUP
}

/// Compute the measured Apple Metal single-command-buffer state budget (KV cache +
/// recurrent state) in bytes from `MTLDevice.recommendedMaxWorkingSetSize` and
/// the registered weight-region byte length.
///
/// Returns `None` when `recommended_max_working_set_bytes == 0` (unmeasured) or
/// when `recommended_max_working_set_bytes <= weight_bytes` (zero remainder),
/// refusing to invent a fallback working set or floor (`AGENTS.md` Rules 3–4).
#[inline]
pub fn metal_single_cb_state_budget_bytes(
    recommended_max_working_set_bytes: u64,
    weight_bytes: u64,
) -> Option<u64> {
    if recommended_max_working_set_bytes == 0 || recommended_max_working_set_bytes <= weight_bytes {
        return None;
    }
    let remaining = recommended_max_working_set_bytes - weight_bytes;
    let budget = remaining.saturating_mul(7) / 10;
    (budget > 0).then_some(budget)
}

fn verify_metal_backend_smoke_parity_cached(
    metal: &MetalComputeBackend,
) -> std::result::Result<(), String> {
    static METAL_SMOKE_PARITY: std::sync::OnceLock<std::result::Result<(), String>> =
        std::sync::OnceLock::new();
    METAL_SMOKE_PARITY
        .get_or_init(|| {
            use super::k_quants::vec_dot_row_f32;
            use super::quant_kernels::{quantize_q8_0_block, QK_Q8_0};
            let vals: [f32; QK_Q8_0] = core::array::from_fn(|i| ((i as f32) - 15.5) * 0.125);
            let x: [f32; QK_Q8_0] = core::array::from_fn(|i| (16.0 - (i as f32)) * 0.0625);
            let w_bytes = quantize_q8_0_block(&vals);
            let cpu_ref = vec_dot_row_f32(GgmlType::Q8_0, &w_bytes, &x, CpuIsa::Scalar)
                .map_err(|e| e.to_string())?;
            let region = metal
                .register_weight_bytes_copied(&w_bytes)
                .map_err(|e| e.to_string())?;
            let mut gpu_out = [0.0f32; 1];
            metal
                .matvec_quant(GgmlType::Q8_0, &region, 0, 1, QK_Q8_0, &x, &mut gpu_out)
                .map_err(|e| e.to_string())?;
            if !gpu_out[0].is_finite() || (gpu_out[0] - cpu_ref).abs() > 1e-3 {
                return Err(format!(
                    "Metal Q8_0 smoke parity mismatch: gpu={} vs cpu={cpu_ref}",
                    gpu_out[0]
                ));
            }
            Ok(())
        })
        .clone()
}

#[cfg(any(unix, windows))]
fn verify_vulkan_ordinal_cpu_parity_cached(
    ordinal: usize,
    existing_backend: Option<&VulkanComputeBackend>,
) -> std::result::Result<(), String> {
    static VULKAN_ORDINAL_PARITY: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<usize, std::result::Result<(), String>>>,
    > = std::sync::OnceLock::new();
    let cache = VULKAN_ORDINAL_PARITY.get_or_init(|| std::sync::Mutex::new(Default::default()));
    let cached = cache
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(&ordinal)
        .cloned();
    if let Some(v) = cached {
        return v;
    }
    let res = match existing_backend {
        Some(backend) => {
            super::gpu_vulkan::verify_vulkan_backend_cpu_parity(backend).map_err(|e| e.to_string())
        }
        None => VulkanComputeBackend::new_on_device(ordinal)
            .and_then(|backend| super::gpu_vulkan::verify_vulkan_backend_cpu_parity(&backend))
            .map_err(|e| e.to_string()),
    };
    cache
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(ordinal, res.clone());
    res
}

/// Probe every compiled-in pure-Rust compute accelerator backend on this host
/// (`AppleMetal`, `NvidiaCuda`, `AmdMlirHip`, `Vulkan`, `OpenCl`, and `CpuSimd`)
/// honestly (`AGENTS.md` Rule 3).
pub fn probe_all_compute_backends() -> Vec<ComputeBackendReport> {
    let mut reports = Vec::with_capacity(6);

    // 1. Apple Metal GPU (pure-Rust runtime MSL JIT + zero-copy UMA + CPU-vs-Metal smoke parity).
    match MetalComputeBackend::try_new() {
        Ok(metal) => {
            let info = metal.device_info();
            if metal_supports_32_wide_kernels(info) {
                match verify_metal_backend_smoke_parity_cached(&metal) {
                    Ok(()) => {
                        reports.push(ComputeBackendReport {
                            kind: ComputeBackendKind::AppleMetal,
                            available: true,
                            device_name: info.name.clone(),
                            device_ordinal: Some(0),
                            parity_verified: true,
                            parity_skipped: false,
                            compiler_pipeline: format!("runtime-msl-jit ({})", info.family_label()),
                            unified_memory: info.has_unified_memory,
                            memory_bytes: info.recommended_max_working_set_bytes,
                            simd_width: 32,
                            detail: format!(
                                "{} ({}, unified={}, max_buf={:.1} GiB, all 22 GGML formats)",
                                info.name,
                                info.family_label(),
                                info.has_unified_memory,
                                info.max_buffer_length as f64 / (1024.0 * 1024.0 * 1024.0),
                            ),
                        });
                    }
                    Err(reason) => {
                        reports.push(ComputeBackendReport {
                            kind: ComputeBackendKind::AppleMetal,
                            available: false,
                            device_name: info.name.clone(),
                            device_ordinal: Some(0),
                            parity_verified: false,
                            parity_skipped: false,
                            compiler_pipeline: format!("runtime-msl-jit ({})", info.family_label()),
                            unified_memory: info.has_unified_memory,
                            memory_bytes: info.recommended_max_working_set_bytes,
                            simd_width: 32,
                            detail: format!(
                                "[degraded] {} failed CPU-vs-Metal smoke parity gate: {reason}",
                                info.name
                            ),
                        });
                    }
                }
            } else {
                reports.push(ComputeBackendReport {
                    kind: ComputeBackendKind::AppleMetal,
                    available: false,
                    device_name: info.name.clone(),
                    device_ordinal: Some(0),
                    parity_verified: false,
                    parity_skipped: false,
                    compiler_pipeline: format!("runtime-msl-jit ({})", info.family_label()),
                    unified_memory: info.has_unified_memory,
                    memory_bytes: info.recommended_max_working_set_bytes,
                    simd_width: 0,
                    detail: format!(
                        "{} ({}, max_tg={}) does not advertise Apple7+ 32-wide simdgroup support and >=256 threads/threadgroup",
                        info.name,
                        info.family_label(),
                        info.max_threads_per_threadgroup,
                    ),
                });
            }
        }
        Err(err) => {
            reports.push(ComputeBackendReport {
                kind: ComputeBackendKind::AppleMetal,
                available: false,
                device_name: "unavailable".into(),
                device_ordinal: None,
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: "runtime-msl-jit".into(),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 0,
                detail: err.to_string(),
            });
        }
    }

    // 2. NVIDIA CUDA Driver + Multi-Version PTX Emitter + NVRTC JIT + CPU-vs-CUDA Smoke Parity Gate.
    let cuda_skip_parity = std::env::var("SELFWARE_CUDA_SKIP_PARITY")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    match CudaComputeBackend::probe() {
        CudaProbeStatus::Available(devs) if !devs.is_empty() => {
            let multi = devs.len() > 1;
            for d in &devs {
                let ord_u32 = u32::try_from(d.ordinal).ok();
                let target = PtxTarget::new(d.sm_major, d.sm_minor);
                let drv_label = d
                    .driver_cuda_version
                    .map(|(maj, min)| format!(", cuda {maj}.{min}"))
                    .unwrap_or_default();
                let pipeline = if d.nvrtc_available {
                    format!(
                        "nvrtc-jit+ptx-{}.{} ({}{drv_label})",
                        target.ptx_major,
                        target.ptx_minor,
                        d.sm_arch()
                    )
                } else {
                    format!(
                        "ptx-{}.{}-emitter ({}{drv_label})",
                        target.ptx_major,
                        target.ptx_minor,
                        d.sm_arch()
                    )
                };
                let device_name = if multi {
                    format!("cuda:{} — {}", d.ordinal, d.name)
                } else {
                    d.name.clone()
                };
                let total_gib = d.total_mem_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                let vram_desc = if d.free_mem_measured {
                    let free_gib = d.usable_vram_bytes() as f64 / (1024.0 * 1024.0 * 1024.0);
                    format!("{free_gib:.1}/{total_gib:.1} GiB free/total VRAM")
                } else {
                    format!("{total_gib:.1} GiB VRAM")
                };
                if cuda_skip_parity {
                    reports.push(ComputeBackendReport {
                        kind: ComputeBackendKind::NvidiaCuda,
                        available: true,
                        device_name,
                        device_ordinal: ord_u32,
                        parity_verified: false,
                        parity_skipped: true,
                        compiler_pipeline: pipeline,
                        unified_memory: false,
                        memory_bytes: d.usable_vram_bytes(),
                        simd_width: d.warp_size,
                        detail: format!(
                            "cuda:{} {} ({}, {} SMs, {vram_desc}{drv_label}, dp4a={}, nvrtc={}, parity_skipped=true)",
                            d.ordinal,
                            d.name,
                            d.sm_arch(),
                            d.multiprocessor_count,
                            d.supports_dp4a,
                            d.nvrtc_available,
                        ),
                    });
                } else {
                    match super::gpu_cuda::verify_cuda_device_smoke_parity_cached(d.ordinal) {
                        Ok(()) => {
                            reports.push(ComputeBackendReport {
                                kind: ComputeBackendKind::NvidiaCuda,
                                available: true,
                                device_name,
                                device_ordinal: ord_u32,
                                parity_verified: true,
                                parity_skipped: false,
                                compiler_pipeline: pipeline,
                                unified_memory: false,
                                memory_bytes: d.usable_vram_bytes(),
                                simd_width: d.warp_size,
                                detail: format!(
                                    "cuda:{} {} ({}, {} SMs, {vram_desc}{drv_label}, dp4a={}, nvrtc={})",
                                    d.ordinal,
                                    d.name,
                                    d.sm_arch(),
                                    d.multiprocessor_count,
                                    d.supports_dp4a,
                                    d.nvrtc_available,
                                ),
                            });
                        }
                        Err(reason) => {
                            reports.push(ComputeBackendReport {
                                kind: ComputeBackendKind::NvidiaCuda,
                                available: false,
                                device_name,
                                device_ordinal: ord_u32,
                                parity_verified: false,
                                parity_skipped: false,
                                compiler_pipeline: pipeline,
                                unified_memory: false,
                                memory_bytes: d.usable_vram_bytes(),
                                simd_width: d.warp_size,
                                detail: format!(
                                    "[degraded] cuda:{} {} failed CPU-vs-CUDA smoke parity gate: {reason}",
                                    d.ordinal, d.name
                                ),
                            });
                        }
                    }
                }
            }
        }
        CudaProbeStatus::Available(_) => {
            reports.push(ComputeBackendReport {
                kind: ComputeBackendKind::NvidiaCuda,
                available: false,
                device_name: "unavailable".into(),
                device_ordinal: None,
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: "ptx-emitter+nvrtc".into(),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 32,
                detail: "CUDA driver initialized but reported 0 GPUs".into(),
            });
        }
        CudaProbeStatus::Unavailable(reason) => {
            let detail = if reason.starts_with("CUDA devices enumerated")
                || reason.starts_with("CUDA devices were enumerated")
            {
                format!("[degraded] {reason}")
            } else {
                reason
            };
            reports.push(ComputeBackendReport {
                kind: ComputeBackendKind::NvidiaCuda,
                available: false,
                device_name: "unavailable".into(),
                device_ordinal: None,
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: "ptx-emitter+nvrtc".into(),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 32,
                detail,
            });
        }
    }

    // 3. AMD MLIR / AMDGCN / ROCm HIP Runtime.
    match AmdMlirComputeBackend::probe() {
        AmdMlirProbeStatus::Available {
            devices,
            active_compile_paths,
        } if !devices.is_empty() => {
            let multi = devices.len() > 1;
            for (idx, d) in devices.iter().enumerate() {
                let device_name = if multi {
                    format!("amd-mlir:{idx} — {}", d.name)
                } else {
                    d.name.clone()
                };
                let total_gib = d.total_mem_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                let vram_desc = if d.free_mem_measured {
                    let free_gib = d.usable_vram_bytes() as f64 / (1024.0 * 1024.0 * 1024.0);
                    format!("{free_gib:.1}/{total_gib:.1} GiB free/total")
                } else {
                    format!("{total_gib:.1} GiB total (free unmeasured)")
                };
                reports.push(ComputeBackendReport {
                    kind: ComputeBackendKind::AmdMlirHip,
                    available: true,
                    device_name,
                    device_ordinal: u32::try_from(idx).ok(),
                    parity_verified: false,
                    parity_skipped: false,
                    compiler_pipeline: format!(
                        "mlir-amdgcn+hiprtc ({}, paths={})",
                        d.arch.gcn_arch_name(),
                        active_compile_paths.len()
                    ),
                    unified_memory: d.arch.is_unified_memory_apu() || d.can_map_host_memory,
                    memory_bytes: d.usable_vram_bytes(),
                    simd_width: d.wavefront_size,
                    detail: format!(
                        "amd-mlir:{idx} {} ({}, {} CUs, wave{}, {vram_desc})",
                        d.name, d.gcn_arch_name, d.compute_units, d.wavefront_size,
                    ),
                });
            }
        }
        AmdMlirProbeStatus::Available { .. } => {
            reports.push(ComputeBackendReport {
                kind: ComputeBackendKind::AmdMlirHip,
                available: false,
                device_name: "unavailable".into(),
                device_ordinal: None,
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: "mlir-amdgcn+hiprtc".into(),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 32,
                detail: "HIP runtime initialized but reported 0 AMD GPUs".into(),
            });
        }
        AmdMlirProbeStatus::CompilerOnly {
            available_paths,
            reason,
        } => {
            reports.push(ComputeBackendReport {
                kind: ComputeBackendKind::AmdMlirHip,
                available: false,
                device_name: "compiler-only (no AMD GPU)".into(),
                device_ordinal: None,
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: format!(
                    "mlir-amdgcn-offline ({} compile path(s) ready)",
                    available_paths.len()
                ),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 32,
                detail: reason,
            });
        }
        AmdMlirProbeStatus::Unavailable(reason) => {
            reports.push(ComputeBackendReport {
                kind: ComputeBackendKind::AmdMlirHip,
                available: false,
                device_name: "unavailable".into(),
                device_ordinal: None,
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: "mlir-amdgcn+hiprtc".into(),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 32,
                detail: reason,
            });
        }
    }

    // 4. Vulkan 1.1+ SPIR-V 1.3 Compute GPU (Android Adreno/Immortalis/Xclipse/PowerVR + Linux + Windows).
    let vk_allow_cpu = std::env::var("SELFWARE_VULKAN_ALLOW_CPU")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let vk_skip_parity = std::env::var("SELFWARE_VULKAN_SKIP_PARITY")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    match VulkanComputeBackend::probe() {
        VulkanProbeStatus::Available(devs) => {
            let usable: Vec<_> = devs
                .iter()
                .filter(|d| d.supports_selfware_compute(vk_allow_cpu))
                .collect();
            if usable.is_empty() {
                reports.push(ComputeBackendReport {
                    kind: ComputeBackendKind::Vulkan,
                    available: false,
                    device_name: "unavailable".into(),
                    device_ordinal: None,
                    parity_verified: false,
                    parity_skipped: false,
                    compiler_pipeline: "spirv-1.3-emitter".into(),
                    unified_memory: false,
                    memory_bytes: 0,
                    simd_width: 0,
                    detail: "Vulkan loader present but no hardware Vulkan 1.1+ compute GPU found"
                        .into(),
                });
            } else {
                let multi = usable.len() > 1;
                for d in usable {
                    let ord_u32 = u32::try_from(d.ordinal).ok();
                    let device_name = if multi {
                        format!("vulkan:{} — {}", d.ordinal, d.name)
                    } else {
                        d.name.clone()
                    };
                    let pipeline = format!(
                        "spirv-1.3-emitter (vk {}.{}.{}, {})",
                        d.api_version.0, d.api_version.1, d.api_version.2, d.vendor_family
                    );
                    if vk_skip_parity {
                        reports.push(ComputeBackendReport {
                            kind: ComputeBackendKind::Vulkan,
                            available: true,
                            device_name,
                            device_ordinal: ord_u32,
                            parity_verified: false,
                            parity_skipped: true,
                            compiler_pipeline: pipeline,
                            unified_memory: d.unified_memory,
                            memory_bytes: d.device_local_memory_bytes,
                            simd_width: d.subgroup_size.max(32),
                            detail: format!(
                                "vulkan:{} {} ({}, vk {}.{}.{}, uma={}, max_ssbo={} MiB, sub={}, int8_dot={}, coop_mat={}, parity_skipped=true)",
                                d.ordinal,
                                d.name,
                                d.vendor_family,
                                d.api_version.0,
                                d.api_version.1,
                                d.api_version.2,
                                d.unified_memory,
                                d.max_storage_buffer_range / (1024 * 1024),
                                d.subgroup_size,
                                d.supports_int8_dot_product,
                                d.supports_cooperative_matrix,
                            ),
                        });
                    } else {
                        #[cfg(any(unix, windows))]
                        let vk_verdict = verify_vulkan_ordinal_cpu_parity_cached(d.ordinal, None);
                        #[cfg(not(any(unix, windows)))]
                        let vk_verdict: std::result::Result<(), String> = Ok(());

                        match vk_verdict {
                            Ok(()) => {
                                reports.push(ComputeBackendReport {
                                    kind: ComputeBackendKind::Vulkan,
                                    available: true,
                                    device_name,
                                    device_ordinal: ord_u32,
                                    parity_verified: cfg!(any(unix, windows)),
                                    parity_skipped: false,
                                    compiler_pipeline: pipeline,
                                    unified_memory: d.unified_memory,
                                    memory_bytes: d.device_local_memory_bytes,
                                    simd_width: d.subgroup_size.max(32),
                                    detail: format!(
                                        "vulkan:{} {} ({}, vk {}.{}.{}, uma={}, max_ssbo={} MiB, sub={}, int8_dot={}, coop_mat={})",
                                        d.ordinal,
                                        d.name,
                                        d.vendor_family,
                                        d.api_version.0,
                                        d.api_version.1,
                                        d.api_version.2,
                                        d.unified_memory,
                                        d.max_storage_buffer_range / (1024 * 1024),
                                        d.subgroup_size,
                                        d.supports_int8_dot_product,
                                        d.supports_cooperative_matrix,
                                    ),
                                });
                            }
                            Err(reason) => {
                                reports.push(ComputeBackendReport {
                                    kind: ComputeBackendKind::Vulkan,
                                    available: false,
                                    device_name,
                                    device_ordinal: ord_u32,
                                    parity_verified: false,
                                    parity_skipped: false,
                                    compiler_pipeline: pipeline,
                                    unified_memory: d.unified_memory,
                                    memory_bytes: d.device_local_memory_bytes,
                                    simd_width: d.subgroup_size.max(32),
                                    detail: format!(
                                        "[degraded] vulkan:{} {} failed CPU-vs-Vulkan smoke parity gate: {reason}",
                                        d.ordinal, d.name
                                    ),
                                });
                            }
                        }
                    }
                }
            }
        }
        VulkanProbeStatus::Unavailable(reason) => {
            reports.push(ComputeBackendReport {
                kind: ComputeBackendKind::Vulkan,
                available: false,
                device_name: "unavailable".into(),
                device_ordinal: None,
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: "spirv-1.3-emitter".into(),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 0,
                detail: reason,
            });
        }
    }

    // 4b. OpenCL 1.2+ Compute GPU (Android Adreno image2d_t / PowerVR / Mali + Linux).
    match OpenClComputeBackend::probe() {
        OpenClProbeStatus::Available { devices } => {
            let allow_sw = std::env::var("SELFWARE_ALLOW_SOFTWARE_OPENCL")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            let usable: Vec<_> = devices
                .iter()
                .filter(|d| d.supports_selfware_compute(allow_sw))
                .collect();
            if usable.is_empty() {
                reports.push(ComputeBackendReport {
                    kind: ComputeBackendKind::OpenCl,
                    available: false,
                    device_name: "unavailable".into(),
                    device_ordinal: None,
                    parity_verified: false,
                    parity_skipped: false,
                    compiler_pipeline: "opencl-c-jit".into(),
                    unified_memory: false,
                    memory_bytes: 0,
                    simd_width: 0,
                    detail: "OpenCL runtime present but no eligible hardware compute GPU found"
                        .into(),
                });
            } else {
                for d in usable {
                    reports.push(ComputeBackendReport {
                        kind: ComputeBackendKind::OpenCl,
                        available: true,
                        device_name: format!("opencl:{} — {}", d.ordinal, d.name),
                        device_ordinal: u32::try_from(d.ordinal).ok(),
                        parity_verified: false,
                        parity_skipped: false,
                        compiler_pipeline: if d.prefers_adreno_image2d_weights() {
                            "opencl-c-adreno-image2d".into()
                        } else {
                            "opencl-c-jit".into()
                        },
                        unified_memory: d.unified_memory,
                        memory_bytes: d.global_mem_bytes,
                        simd_width: 16,
                        detail: format!(
                            "opencl:{} {} ({}, {}, img2d={}, fp16={}, sg={}, qcom_dot8={})",
                            d.ordinal,
                            d.name,
                            d.vendor_family,
                            d.version,
                            d.prefers_adreno_image2d_weights(),
                            d.has_fp16,
                            d.has_subgroups,
                            d.has_qcom_dot_product8,
                        ),
                    });
                }
            }
        }
        OpenClProbeStatus::Unavailable { reason } => {
            reports.push(ComputeBackendReport {
                kind: ComputeBackendKind::OpenCl,
                available: false,
                device_name: "unavailable".into(),
                device_ordinal: None,
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: "opencl-c-jit".into(),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 0,
                detail: reason,
            });
        }
    }

    // 5. CPU SIMD (always available unless forced ISA is unsupported on host).
    reports.push(probe_cpu_simd_backend());
    reports
}

/// Select the best available [`ComputeBackendKind`] given `preference` and a
/// slice of probed [`ComputeBackendReport`]s.
///
/// Enforces zero silent substitution (`AGENTS.md` Rule 3): when the caller
/// explicitly requests a GPU backend (e.g. `Cuda`, `CudaOrdinal`, `Vulkan`,
/// `Metal`, `AmdMlir`, `OpenCl`) and that backend is [`BackendAvailability::Degraded`]
/// or [`BackendAvailability::Unavailable`], this function NEVER silently
/// substitutes CPU SIMD unless the caller explicitly invokes
/// [`select_best_backend_with_opt_in_fallback`] with `allow_cpu_fallback = true`.
pub fn select_best_backend(
    preference: ComputeDevicePreference,
    reports: &[ComputeBackendReport],
) -> Result<ComputeBackendKind> {
    select_best_backend_with_opt_in_fallback(preference, reports, false)
}

fn find_ordinal_report(
    reports: &[ComputeBackendReport],
    kind: ComputeBackendKind,
    ord: usize,
) -> Option<&ComputeBackendReport> {
    let kind_reports: Vec<&ComputeBackendReport> =
        reports.iter().filter(|r| r.kind == kind).collect();
    if kind_reports.is_empty() {
        return None;
    }
    let any_has_ordinal = kind_reports.iter().any(|r| r.device_ordinal.is_some());
    if any_has_ordinal {
        let ord_u32 = u32::try_from(ord).ok()?;
        kind_reports
            .into_iter()
            .find(|r| r.device_ordinal == Some(ord_u32))
    } else {
        // Fallback for synthetic test report vectors that omit `device_ordinal`.
        let enumerated: Vec<&ComputeBackendReport> = kind_reports
            .into_iter()
            .filter(|r| r.available || r.availability().is_degraded())
            .collect();
        enumerated.get(ord).copied()
    }
}

/// Select the exact [`ComputeBackendReport`] matching `preference`, preserving
/// device ordinal and hardware name identity (`cuda:0` vs `cuda:1` vs ranked best GPU).
pub fn select_best_backend_report(
    preference: ComputeDevicePreference,
    reports: &[ComputeBackendReport],
) -> Result<&ComputeBackendReport> {
    let chosen_kind = select_best_backend(preference, reports)?;
    match preference {
        ComputeDevicePreference::CudaOrdinal(ord)
        | ComputeDevicePreference::AmdMlirOrdinal(ord)
        | ComputeDevicePreference::VulkanOrdinal(ord)
        | ComputeDevicePreference::OpenClOrdinal(ord) => {
            find_ordinal_report(reports, chosen_kind, ord)
                .filter(|r| r.available)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "requested `{preference}`, but matching device report for ordinal {ord} is not available"
                    )
                })
        }
        _ => reports
            .iter()
            .filter(|r| r.kind == chosen_kind && r.available)
            .max_by_key(|r| {
                (
                    !r.is_parity_skipped() && r.parity_verified,
                    r.memory_bytes,
                    std::cmp::Reverse(r.device_ordinal.unwrap_or(0)),
                )
            })
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "no available compute backend report found for `{}`",
                    chosen_kind.as_str()
                )
            }),
    }
}

/// Like [`select_best_backend`], with an explicit `allow_cpu_fallback` opt-in
/// gate when an explicitly requested GPU accelerator is degraded or unavailable.
pub fn select_best_backend_with_opt_in_fallback(
    preference: ComputeDevicePreference,
    reports: &[ComputeBackendReport],
    allow_cpu_fallback: bool,
) -> Result<ComputeBackendKind> {
    let count_avail = |kind: ComputeBackendKind| {
        reports
            .iter()
            .filter(|r| r.kind == kind && r.available)
            .count()
    };
    let count_enumerated = |kind: ComputeBackendKind| {
        reports
            .iter()
            .filter(|r| {
                r.kind == kind
                    && (r.device_ordinal.is_some() || r.available || r.availability().is_degraded())
            })
            .count()
    };
    let is_avail = |kind: ComputeBackendKind| count_avail(kind) > 0;
    let degraded_reason_for = |kind: ComputeBackendKind| -> Option<String> {
        reports
            .iter()
            .filter(|r| r.kind == kind && !r.available)
            .find_map(|r| match r.availability() {
                BackendAvailability::Degraded { reason } => Some(reason),
                _ => None,
            })
    };
    let fail_or_opt_in_cpu = |err_msg: String| -> Result<ComputeBackendKind> {
        if allow_cpu_fallback && is_avail(ComputeBackendKind::CpuSimd) {
            debug!(
                requested = %preference,
                reason = %err_msg,
                "explicit opt-in CPU fallback engaged after GPU backend failure"
            );
            Ok(ComputeBackendKind::CpuSimd)
        } else {
            bail!("{err_msg}")
        }
    };

    match preference {
        ComputeDevicePreference::Cpu => {
            if is_avail(ComputeBackendKind::CpuSimd) {
                Ok(ComputeBackendKind::CpuSimd)
            } else {
                bail!(
                    "--device cpu requested, but CPU SIMD backend is unavailable in the provided reports"
                )
            }
        }
        ComputeDevicePreference::Metal => {
            if is_avail(ComputeBackendKind::AppleMetal) {
                Ok(ComputeBackendKind::AppleMetal)
            } else if let Some(reason) = degraded_reason_for(ComputeBackendKind::AppleMetal) {
                fail_or_opt_in_cpu(format!(
                    "--device metal requested, but Apple Metal GPU backend is degraded on this host (refusing silent CPU substitution; pass --device cpu or --device auto to opt in): {reason}"
                ))
            } else {
                fail_or_opt_in_cpu(
                    "--device metal requested, but Apple Metal GPU backend is unavailable on this host"
                        .to_string(),
                )
            }
        }
        ComputeDevicePreference::Cuda => {
            if is_avail(ComputeBackendKind::NvidiaCuda) {
                Ok(ComputeBackendKind::NvidiaCuda)
            } else if let Some(reason) = degraded_reason_for(ComputeBackendKind::NvidiaCuda) {
                fail_or_opt_in_cpu(format!(
                    "--device cuda requested, but NVIDIA CUDA backend is degraded on this host (refusing silent CPU substitution; pass --device cpu or --device auto to opt in): {reason}"
                ))
            } else {
                fail_or_opt_in_cpu(
                    "--device cuda requested, but NVIDIA CUDA driver/GPU is unavailable on this host"
                        .to_string(),
                )
            }
        }
        ComputeDevicePreference::CudaOrdinal(ord) => {
            let total_cuda = count_enumerated(ComputeBackendKind::NvidiaCuda);
            if total_cuda == 0 {
                if let Some(reason) = degraded_reason_for(ComputeBackendKind::NvidiaCuda) {
                    return fail_or_opt_in_cpu(format!(
                        "--device cuda:{ord} requested, but NVIDIA CUDA backend is degraded on this host (refusing silent CPU substitution; pass --device cpu or --device auto to opt in): {reason}"
                    ));
                }
                return fail_or_opt_in_cpu(format!(
                    "--device cuda:{ord} requested, but NVIDIA CUDA driver/GPU is unavailable on this host"
                ));
            }
            match find_ordinal_report(reports, ComputeBackendKind::NvidiaCuda, ord) {
                Some(rep) if rep.available => Ok(ComputeBackendKind::NvidiaCuda),
                Some(rep) => {
                    if let BackendAvailability::Degraded { reason } = rep.availability() {
                        fail_or_opt_in_cpu(format!(
                            "--device cuda:{ord} requested, but NVIDIA CUDA GPU cuda:{ord} ({}) is degraded on this host (refusing silent CPU or cuda:0 substitution): {reason}",
                            rep.device_name
                        ))
                    } else {
                        fail_or_opt_in_cpu(format!(
                            "--device cuda:{ord} requested, but NVIDIA CUDA GPU cuda:{ord} is unavailable on this host: {}",
                            rep.detail
                        ))
                    }
                }
                None => {
                    let avail_cuda = count_avail(ComputeBackendKind::NvidiaCuda);
                    if let Some(reason) = degraded_reason_for(ComputeBackendKind::NvidiaCuda) {
                        fail_or_opt_in_cpu(format!(
                            "--device cuda:{ord} requested, but CUDA device ordinal {ord} is out of range ({total_cuda} enumerated, {avail_cuda} healthy CUDA GPU(s); degraded GPU detected: {reason})"
                        ))
                    } else {
                        fail_or_opt_in_cpu(format!(
                            "--device cuda:{ord} requested, but CUDA device ordinal {ord} is out of range (only {avail_cuda} CUDA GPU(s) available on this host)"
                        ))
                    }
                }
            }
        }
        ComputeDevicePreference::AmdMlir => {
            if is_avail(ComputeBackendKind::AmdMlirHip) {
                Ok(ComputeBackendKind::AmdMlirHip)
            } else if let Some(reason) = degraded_reason_for(ComputeBackendKind::AmdMlirHip) {
                fail_or_opt_in_cpu(format!(
                    "--device amd-mlir requested, but AMD ROCm/HIP GPU backend is degraded on this host (refusing silent CPU substitution; pass --device cpu or --device auto to opt in): {reason}"
                ))
            } else {
                fail_or_opt_in_cpu(
                    "--device amd-mlir requested, but AMD ROCm/HIP GPU runtime is unavailable on this host"
                        .to_string(),
                )
            }
        }
        ComputeDevicePreference::AmdMlirOrdinal(ord) => {
            let total_amd = count_enumerated(ComputeBackendKind::AmdMlirHip);
            if total_amd == 0 {
                return fail_or_opt_in_cpu(format!(
                    "--device amd-mlir:{ord} requested, but AMD ROCm/HIP GPU runtime is unavailable on this host"
                ));
            }
            match find_ordinal_report(reports, ComputeBackendKind::AmdMlirHip, ord) {
                Some(rep) if rep.available => Ok(ComputeBackendKind::AmdMlirHip),
                Some(rep) => fail_or_opt_in_cpu(format!(
                    "--device amd-mlir:{ord} requested, but AMD ROCm/HIP GPU amd-mlir:{ord} is unavailable: {}",
                    rep.detail
                )),
                None => fail_or_opt_in_cpu(format!(
                    "--device amd-mlir:{ord} requested, but only {} AMD ROCm/HIP GPU(s) are available on this host",
                    count_avail(ComputeBackendKind::AmdMlirHip)
                )),
            }
        }
        ComputeDevicePreference::Vulkan => {
            if is_avail(ComputeBackendKind::Vulkan) {
                Ok(ComputeBackendKind::Vulkan)
            } else if let Some(reason) = degraded_reason_for(ComputeBackendKind::Vulkan) {
                fail_or_opt_in_cpu(format!(
                    "--device vulkan requested, but Vulkan 1.1+ GPU backend is degraded on this host (refusing silent CPU substitution; pass --device cpu or --device auto to opt in): {reason}"
                ))
            } else {
                fail_or_opt_in_cpu(
                    "--device vulkan requested, but Vulkan 1.1+ compute GPU is unavailable on this host"
                        .to_string(),
                )
            }
        }
        ComputeDevicePreference::VulkanOrdinal(ord) => {
            let total_vk = count_enumerated(ComputeBackendKind::Vulkan);
            if total_vk == 0 {
                if let Some(reason) = degraded_reason_for(ComputeBackendKind::Vulkan) {
                    return fail_or_opt_in_cpu(format!(
                        "--device vulkan:{ord} requested, but Vulkan 1.1+ GPU backend is degraded on this host (refusing silent CPU substitution; pass --device cpu or --device auto to opt in): {reason}"
                    ));
                }
                return fail_or_opt_in_cpu(format!(
                    "--device vulkan:{ord} requested, but Vulkan 1.1+ compute GPU is unavailable on this host"
                ));
            }
            match find_ordinal_report(reports, ComputeBackendKind::Vulkan, ord) {
                Some(rep) if rep.available => Ok(ComputeBackendKind::Vulkan),
                Some(rep) => {
                    if let BackendAvailability::Degraded { reason } = rep.availability() {
                        fail_or_opt_in_cpu(format!(
                            "--device vulkan:{ord} requested, but Vulkan GPU vulkan:{ord} ({}) is degraded on this host: {reason}",
                            rep.device_name
                        ))
                    } else {
                        fail_or_opt_in_cpu(format!(
                            "--device vulkan:{ord} requested, but Vulkan GPU vulkan:{ord} is unavailable: {}",
                            rep.detail
                        ))
                    }
                }
                None => fail_or_opt_in_cpu(format!(
                    "--device vulkan:{ord} requested, but only {} Vulkan GPU(s) are available on this host",
                    count_avail(ComputeBackendKind::Vulkan)
                )),
            }
        }
        ComputeDevicePreference::OpenCl => {
            if is_avail(ComputeBackendKind::OpenCl) {
                Ok(ComputeBackendKind::OpenCl)
            } else {
                fail_or_opt_in_cpu(
                    "--device opencl requested, but OpenCL 1.2+ compute GPU is unavailable on this host"
                        .to_string(),
                )
            }
        }
        ComputeDevicePreference::OpenClOrdinal(ord) => {
            let total_cl = count_enumerated(ComputeBackendKind::OpenCl);
            if total_cl == 0 {
                return fail_or_opt_in_cpu(format!(
                    "--device opencl:{ord} requested, but OpenCL 1.2+ compute GPU is unavailable on this host"
                ));
            }
            match find_ordinal_report(reports, ComputeBackendKind::OpenCl, ord) {
                Some(rep) if rep.available => Ok(ComputeBackendKind::OpenCl),
                Some(rep) => fail_or_opt_in_cpu(format!(
                    "--device opencl:{ord} requested, but OpenCL GPU opencl:{ord} is unavailable: {}",
                    rep.detail
                )),
                None => fail_or_opt_in_cpu(format!(
                    "--device opencl:{ord} requested, but only {} OpenCL GPU(s) are available on this host",
                    count_avail(ComputeBackendKind::OpenCl)
                )),
            }
        }
        ComputeDevicePreference::Auto => {
            for candidate in [
                ComputeBackendKind::AppleMetal,
                ComputeBackendKind::NvidiaCuda,
                ComputeBackendKind::AmdMlirHip,
                ComputeBackendKind::Vulkan,
                ComputeBackendKind::OpenCl,
                ComputeBackendKind::CpuSimd,
            ] {
                if is_avail(candidate) {
                    return Ok(candidate);
                }
            }
            bail!(
                "--device auto requested, but no probed compute backend is available in the provided reports"
            )
        }
    }
}

static LAST_ACTIVE_CUDA_DEVICE: std::sync::LazyLock<std::sync::RwLock<Option<(u32, String)>>> =
    std::sync::LazyLock::new(|| std::sync::RwLock::new(None));

/// Retrieve the `(cuda_device_ordinal, cuda_device_name)` of the most recently
/// initialized live [`GpuComputeExecutor::Cuda`] in this process, allowing all
/// [`super::native_server::NativeCausalModel`] engines to expose exact active
/// CUDA ordinal identity on `/health` and `/v1/runtime/quant`.
pub fn active_cuda_executor_identity() -> Option<(u32, String)> {
    LAST_ACTIVE_CUDA_DEVICE
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
}

fn record_active_cuda_executor_identity(ordinal: usize, name: &str) {
    if let Ok(ord_u32) = u32::try_from(ordinal) {
        *LAST_ACTIVE_CUDA_DEVICE
            .write()
            .unwrap_or_else(|p| p.into_inner()) = Some((ord_u32, name.to_string()));
    }
}

/// Minimum weight slab size in bytes eligible for zero-copy page-aligned
/// Apple Silicon Metal UMA mapping (`16 KiB` Apple Silicon VM page size).
const METAL_ZERO_COPY_MIN_BYTES: usize = 16_384;

/// Descriptor for a single quantized matrix-vector job executed inside
/// [`GpuComputeExecutor::matvec_quant_batch`].
pub struct GpuMatvecJob<'a> {
    /// GGML weight quantization format.
    pub qtype: GgmlType,
    /// Byte offset of row 0 of this weight matrix within the registered weight backing.
    pub byte_offset: usize,
    /// Number of output rows (`out.len()`).
    pub out_rows: usize,
    /// Number of input columns (`x.len()`).
    pub in_cols: usize,
    /// Input activation vector (`len == in_cols`).
    pub x: &'a [f32],
    /// Output destination vector (`len == out_rows`).
    pub out: &'a mut [f32],
}

/// Model weight backing storage registered on an AMD ROCm/HIP GPU.
pub enum AmdWeightBacking {
    /// Zero-copy host-mapped Unified Memory APU region (e.g. Strix Halo `gfx1151`).
    Uma(AmdUmaMapping),
    /// Discrete GPU VRAM copy (`hipMalloc` + `hipMemcpy`).
    Device(AmdDeviceBuffer),
}

impl AmdWeightBacking {
    /// Measured weight backing length in bytes.
    #[inline]
    pub fn byte_len(&self) -> usize {
        match self {
            Self::Uma(mapping) => mapping.byte_len(),
            Self::Device(buf) => buf.byte_len(),
        }
    }

    /// Returns `true` when weights are mapped zero-copy from host UMA memory.
    #[inline]
    pub fn is_zero_copy(&self) -> bool {
        matches!(self, Self::Uma(_))
    }
}

impl fmt::Debug for AmdWeightBacking {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Uma(m) => f
                .debug_struct("AmdWeightBacking::Uma")
                .field("byte_len", &m.byte_len())
                .finish(),
            Self::Device(b) => f
                .debug_struct("AmdWeightBacking::Device")
                .field("byte_len", &b.byte_len())
                .finish(),
        }
    }
}

/// Unified multi-GPU runtime executor wrapping Apple Metal (`gpu_metal`),
/// NVIDIA CUDA (`gpu_cuda`), and AMD MLIR/AMDGCN/HIP (`gpu_amd_mlir`) behind
/// one zero-dependency API for all native pure-Rust inference engines.
///
/// Field drop order invariant: in every variant, the weight buffer / mapping
/// (`weights`) is declared **before** its owning backend / context handle
/// (`backend`), so Rust deterministically releases GPU buffers and host
/// mappings prior to tearing down the device context or command queue.
pub enum GpuComputeExecutor {
    /// Apple Silicon Metal GPU (`Metal.framework` + runtime MSL JIT).
    Metal {
        /// Zero-copy UMA or shared-memory copied weight slab (dropped first).
        weights: MetalWeightRegion,
        /// Live Metal device, command queue, and compiled MSL pipelines (dropped last).
        backend: Box<MetalComputeBackend>,
        /// Latched `true` on the first runtime GPU dispatch fallback to CPU.
        runtime_fallback: AtomicBool,
    },
    /// NVIDIA CUDA GPU (`libcuda` + optional NVRTC / built-in PTX 7.8 emitter).
    Cuda {
        /// Device VRAM weight allocation (dropped before `CUcontext` teardown).
        weights: CudaDeviceBuffer,
        /// Live CUDA context, stream, and compiled module (dropped last).
        backend: Box<CudaComputeBackend>,
        /// Latched `true` on the first runtime GPU dispatch fallback to CPU.
        runtime_fallback: AtomicBool,
    },
    /// AMD MLIR / AMDGCN / ROCm HIP GPU (`libamdhip64` + MLIR/LLVM/HIPRTC).
    AmdMlir {
        /// Strix Halo UMA zero-copy mapping or discrete VRAM buffer (dropped first).
        weights: AmdWeightBacking,
        /// Live HIP stream and HSACO module (dropped last).
        backend: Box<AmdMlirComputeBackend>,
        /// Latched `true` on the first runtime GPU dispatch fallback to CPU.
        runtime_fallback: AtomicBool,
    },
    /// Vulkan 1.1+ SPIR-V 1.3 Compute GPU (`libvulkan` + pure-Rust SPIR-V 1.3).
    Vulkan {
        /// Persistent chunked UMA/host-visible weight buffers (dropped before `VkDevice`).
        weights: VulkanWeightRegion,
        /// Live Vulkan logical device, compute queue, and compiled SPIR-V pipelines (dropped last).
        backend: Box<VulkanComputeBackend>,
        /// Latched `true` on the first runtime GPU dispatch fallback to CPU.
        runtime_fallback: AtomicBool,
    },
    /// OpenCL 1.2+ Compute GPU (`libOpenCL.so` + Adreno `image2d_t` / GSQ-RCO / TurboQuant).
    OpenCl {
        /// Persistent weight buffer + optional Adreno `image2d_t` alias (dropped before `cl_context`).
        weights: OpenClWeightRegion,
        /// Live OpenCL context, queue, and JIT-compiled kernels (dropped last).
        backend: Box<OpenClComputeBackend>,
        /// Latched `true` on the first runtime GPU dispatch fallback to CPU.
        runtime_fallback: AtomicBool,
    },
}

impl fmt::Debug for GpuComputeExecutor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GpuComputeExecutor")
            .field("kind", &self.kind())
            .field("device_name", &self.device_name())
            .field("is_zero_copy", &self.is_zero_copy())
            .field("weight_bytes", &self.weight_bytes())
            .field("runtime_fallback", &self.has_runtime_fallback())
            .finish()
    }
}

impl GpuComputeExecutor {
    unsafe fn open_metal(raw_bytes: &[u8], is_mmap: bool) -> Result<Self> {
        let backend = MetalComputeBackend::try_new()?;
        let info = backend.device_info();
        ensure!(
            metal_supports_32_wide_kernels(info),
            "Metal device {} ({}, max_tg={}) does not advertise Apple7+ 32-wide simdgroup support and >=256 threads/threadgroup",
            info.name,
            info.family_label(),
            info.max_threads_per_threadgroup
        );
        ensure!(
            info.recommended_max_working_set_bytes > 0
                && info.recommended_max_working_set_bytes >= raw_bytes.len() as u64,
            "Metal device {} working-set budget ({} bytes) is unmeasured or smaller than weight slab ({} bytes)",
            info.name,
            info.recommended_max_working_set_bytes,
            raw_bytes.len()
        );
        let weights = if is_mmap && raw_bytes.len() >= METAL_ZERO_COPY_MIN_BYTES {
            // SAFETY: Caller upholds that `raw_bytes` remains valid, pinned, and
            // immutable for the lifetime of the returned `GpuComputeExecutor`.
            backend.register_weight_slice(raw_bytes.as_ptr(), raw_bytes.len())?
        } else {
            backend.register_weight_bytes_copied(raw_bytes)?
        };
        Ok(Self::Metal {
            weights,
            backend: Box::new(backend),
            runtime_fallback: AtomicBool::new(false),
        })
    }

    fn open_cuda(raw_bytes: &[u8], explicit_selector: Option<&str>) -> Result<Self> {
        let devs = match CudaComputeBackend::probe() {
            CudaProbeStatus::Available(devs) if !devs.is_empty() => devs,
            CudaProbeStatus::Available(_) => {
                bail!("NVIDIA CUDA driver initialized, but reported 0 usable GPUs")
            }
            CudaProbeStatus::Unavailable(reason) => {
                bail!("NVIDIA CUDA GPU unavailable: {reason}")
            }
        };

        let env_selector = std::env::var("SELFWARE_CUDA_DEVICE")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let effective_selector = explicit_selector.or(env_selector.as_deref());

        let skip_parity = std::env::var("SELFWARE_CUDA_SKIP_PARITY")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);

        let ranked_ordinals = rank_cuda_devices(&devs, raw_bytes.len(), effective_selector)?;
        let mut errors = Vec::new();
        for ord in ranked_ordinals {
            match CudaComputeBackend::try_new(ord).and_then(|backend| {
                // Hard-gate CUDA activation on live CPU numeric parity + stream-ordering
                // determinism (cached per device ordinal, FG-WIN-003). Prevents broken
                // driver/PTX/stream combinations from emitting silent corrupted tokens;
                // bypassable only via explicit `SELFWARE_CUDA_SKIP_PARITY=1`.
                if !skip_parity {
                    let verdict = super::gpu_cuda::verify_cuda_backend_smoke_parity_cached_with(
                        ord, &backend,
                    );
                    if let Err(err) = verdict {
                        bail!(
                            "CUDA parity safety gate failed on {} (ordinal {}): {}",
                            backend.device_info().name,
                            ord,
                            err
                        );
                    }
                }
                Ok((backend.upload_bytes(raw_bytes)?, backend))
            }) {
                Ok((weights, backend)) => {
                    record_active_cuda_executor_identity(
                        backend.device_info().ordinal,
                        &backend.device_info().name,
                    );
                    return Ok(Self::Cuda {
                        weights,
                        backend: Box::new(backend),
                        runtime_fallback: AtomicBool::new(false),
                    });
                }
                Err(err) => {
                    debug!(
                        ordinal = ord,
                        error = %err,
                        "CUDA device candidate failed init, parity gate, or weight upload; trying next ranked GPU"
                    );
                    errors.push(format!("cuda:{ord}: {err}"));
                }
            }
        }

        bail!(
            "failed to initialize CUDA executor or upload {} weight bytes on candidate GPU(s) [{}] (available: {})",
            raw_bytes.len(),
            errors.join("; "),
            format_cuda_devices_summary(&devs)
        )
    }

    unsafe fn open_amd_mlir(raw_bytes: &[u8], is_mmap: bool, ordinal: usize) -> Result<Self> {
        let backend = AmdMlirComputeBackend::try_new(ordinal)?;
        let info = backend.device_info();
        let weights = if is_mmap && info.arch.is_unified_memory_apu() && info.can_map_host_memory {
            // SAFETY: Caller upholds that `raw_bytes` outlives the returned executor;
            // all inference kernels treat the registered weight region as read-only.
            match backend.register_uma_host_region(raw_bytes.as_ptr().cast_mut(), raw_bytes.len()) {
                Ok(uma) => AmdWeightBacking::Uma(uma),
                Err(err) => {
                    debug!(
                        error = %err,
                        "AMD UMA hipHostRegister failed; falling back to discrete VRAM copy"
                    );
                    AmdWeightBacking::Device(backend.upload_bytes(raw_bytes)?)
                }
            }
        } else {
            AmdWeightBacking::Device(backend.upload_bytes(raw_bytes)?)
        };
        Ok(Self::AmdMlir {
            weights,
            backend: Box::new(backend),
            runtime_fallback: AtomicBool::new(false),
        })
    }

    fn open_vulkan(
        raw_bytes: &[u8],
        is_mmap: bool,
        explicit_ordinal: Option<usize>,
        is_auto: bool,
        #[cfg_attr(not(unix), allow(unused_variables))] skip_legacy_perf_bench: bool,
    ) -> Result<Self> {
        let allow_cpu = std::env::var("SELFWARE_VULKAN_ALLOW_CPU")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let devs = match VulkanComputeBackend::probe() {
            VulkanProbeStatus::Available(d) if !d.is_empty() => d,
            VulkanProbeStatus::Available(_) => {
                bail!("Vulkan loader initialized, but reported 0 usable compute GPUs")
            }
            VulkanProbeStatus::Unavailable(reason) => {
                bail!("Vulkan 1.1+ GPU unavailable: {reason}")
            }
        };

        let chosen = if let Some(ord) = explicit_ordinal {
            devs.iter().find(|d| d.ordinal == ord).ok_or_else(|| {
                anyhow::anyhow!(
                    "Vulkan device ordinal {ord} not found (available: {})",
                    devs.len()
                )
            })?
        } else {
            devs.iter()
                .find(|d| d.supports_selfware_compute(allow_cpu))
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "Vulkan driver present, but no hardware Vulkan 1.1+ compute GPU available"
                    )
                })?
        };

        if is_auto {
            // Require sufficient Vulkan heap headroom so weights + scratch + KV fit cleanly.
            let needed = (raw_bytes.len() as u64).saturating_add(256 * 1024 * 1024);
            if chosen.device_local_memory_bytes > 0 && chosen.device_local_memory_bytes < needed {
                bail!(
                    "Vulkan auto-skip: {} device-local heap ({} MiB) < required {} MiB",
                    chosen.name,
                    chosen.device_local_memory_bytes / (1024 * 1024),
                    needed / (1024 * 1024),
                );
            }
            // On <= 4.5 GiB Android devices (e.g. 3.4 GB Tab A9+), stay on CPU mmap
            // `single_resident_swap` in Auto mode to prevent LMK memory pressure.
            // Furthermore, because Vulkan `upload_weight_region` copies weights into
            // non-zero-copy `VkDeviceMemory` before `madvise(MADV_DONTNEED)` can reclaim
            // clean mmap pages, require `MemAvailable >= 2 * model_bytes + 512 MiB` so
            // mid-RAM Android phones (e.g. 8 GB Seeker / 12 GB Tab S12+ under load)
            // never incur +1.5 GiB transient RSS bloat in Auto mode.
            #[cfg(target_os = "android")]
            {
                if let Some(total_kb) = read_android_mem_total_kb() {
                    if total_kb < 5_000_000 {
                        bail!(
                            "Vulkan auto-skip: Android host RAM ({} MiB) < 4883 MiB safety threshold (use --device vulkan to force)",
                            total_kb / 1024
                        );
                    }
                }
                if let Some(avail_kb) = read_android_mem_available_kb() {
                    let avail_bytes = avail_kb.saturating_mul(1024);
                    let required_avail = (raw_bytes.len() as u64)
                        .saturating_mul(2)
                        .saturating_add(512 * 1024 * 1024);
                    if avail_bytes < required_avail {
                        bail!(
                            "Vulkan auto-skip: Android MemAvailable ({} MiB) < 2x model + 512 MiB ({} MiB) required for non-zero-copy VkDeviceMemory upload (use --device vulkan to force)",
                            avail_bytes / (1024 * 1024),
                            required_avail / (1024 * 1024),
                        );
                    }
                }
            }
        }

        let backend = VulkanComputeBackend::new_on_device(chosen.ordinal)?;

        // Hard-gate Vulkan activation on live CPU numeric parity (cached per device ordinal)
        // on both Unix and Windows (Rule 5 sweep). Prevents broken GPU shader compilers or
        // driver quirks (e.g. Q8_0 / Q6_K miscompiles) from emitting silent garbage tokens
        // in Auto mode; bypassable only via explicit env var.
        #[cfg(any(unix, windows))]
        {
            let skip_parity = std::env::var("SELFWARE_VULKAN_SKIP_PARITY")
                .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            if !skip_parity {
                let verdict =
                    verify_vulkan_ordinal_cpu_parity_cached(chosen.ordinal, Some(&backend));
                if let Err(err) = verdict {
                    bail!(
                        "Vulkan parity safety gate failed on {} (ordinal {}): {}",
                        chosen.name,
                        chosen.ordinal,
                        err
                    );
                }
            }
        }

        // Measured, not estimated (AGENTS.md Rule 4): in Auto mode, time a real
        // 1024x1024 IQ4_XS single-token matvec on Vulkan vs CPU-SIMD (cached once
        // per device ordinal). Per-layer mobile Vulkan submit overhead can trail
        // multi-core ARMv9 NEON/SME2; Auto only activates Vulkan when it actually
        // wins on this silicon (explicit `--device vulkan` always bypasses this).
        #[cfg(unix)]
        {
            let skip_bench = skip_legacy_perf_bench
                || std::env::var("SELFWARE_VULKAN_SKIP_BENCH")
                    .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
                    .unwrap_or(false);
            if is_auto && !skip_bench {
                static VULKAN_ORDINAL_PERF: std::sync::OnceLock<
                    std::sync::Mutex<
                        std::collections::HashMap<usize, std::result::Result<(), String>>,
                    >,
                > = std::sync::OnceLock::new();
                let cache =
                    VULKAN_ORDINAL_PERF.get_or_init(|| std::sync::Mutex::new(Default::default()));
                let cached = cache
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get(&chosen.ordinal)
                    .cloned();
                let perf_verdict = match cached {
                    Some(v) => v,
                    None => {
                        let res = verify_vulkan_beats_cpu_decode(&backend, &chosen.name)
                            .map_err(|err| err.to_string());
                        cache
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .insert(chosen.ordinal, res.clone());
                        res
                    }
                };
                if let Err(err) = perf_verdict {
                    bail!("{err}");
                }
            }
        }

        let weights = backend.upload_weight_region(raw_bytes)?;

        // Release clean file-backed mmap pages on Unix after uploading to Vulkan so
        // 1 GB mobile GGUF weights don't stay double-resident in CPU page cache + VkDeviceMemory.
        #[cfg(unix)]
        if is_mmap && raw_bytes.len() >= 65_536 {
            let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(4096) as usize;
            let start_addr = raw_bytes.as_ptr() as usize;
            let end_addr = start_addr.saturating_add(raw_bytes.len());
            let aligned_start = (start_addr.saturating_add(page_size - 1)) & !(page_size - 1);
            let aligned_end = end_addr & !(page_size - 1);
            if aligned_end > aligned_start {
                unsafe {
                    let _ = libc::madvise(
                        aligned_start as *mut libc::c_void,
                        aligned_end - aligned_start,
                        libc::MADV_DONTNEED,
                    );
                }
            }
        }
        #[cfg(not(unix))]
        let _ = is_mmap;

        Ok(Self::Vulkan {
            weights,
            backend: Box::new(backend),
            runtime_fallback: AtomicBool::new(false),
        })
    }

    unsafe fn open_opencl(
        raw_bytes: &[u8],
        is_mmap: bool,
        ordinal: Option<usize>,
        auto_mode: bool,
    ) -> Result<Self> {
        let OpenClProbeStatus::Available { devices } = OpenClComputeBackend::probe() else {
            bail!("OpenCL 1.2+ GPU unavailable");
        };
        let allow_sw = std::env::var("SELFWARE_ALLOW_SOFTWARE_OPENCL")
            .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let chosen = if let Some(ord) = ordinal {
            devices
                .iter()
                .find(|d| d.ordinal == ord)
                .ok_or_else(|| anyhow::anyhow!("OpenCL device ordinal {ord} not found"))?
        } else {
            devices
                .iter()
                .find(|d| d.supports_selfware_compute(allow_sw))
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "OpenCL runtime present, but no eligible hardware compute GPU found"
                    )
                })?
        };
        if auto_mode {
            let need_bytes = (raw_bytes.len() as u64).saturating_add(64 * 1024 * 1024);
            if chosen.max_mem_alloc_bytes > 0 && chosen.max_mem_alloc_bytes < raw_bytes.len() as u64
            {
                bail!(
                    "OpenCL auto-skip: {} max_mem_alloc ({} MiB) < weights ({} MiB)",
                    chosen.name,
                    chosen.max_mem_alloc_bytes / (1024 * 1024),
                    raw_bytes.len() / (1024 * 1024),
                );
            }
            if chosen.global_mem_bytes > 0 && chosen.global_mem_bytes < need_bytes {
                bail!(
                    "OpenCL auto-skip: {} global_mem ({} MiB) < required {} MiB",
                    chosen.name,
                    chosen.global_mem_bytes / (1024 * 1024),
                    need_bytes / (1024 * 1024),
                );
            }
        }
        let backend = OpenClComputeBackend::open(chosen.ordinal)?;
        let weights = backend.upload_weights(raw_bytes)?;
        #[cfg(unix)]
        if is_mmap && raw_bytes.len() >= 1024 * 1024 {
            let _ = super::quant_kernels::advise_weight_region_dontneed(
                raw_bytes.as_ptr(),
                raw_bytes.len(),
            );
        }
        #[cfg(not(unix))]
        let _ = is_mmap;
        Ok(Self::OpenCl {
            weights,
            backend: Box::new(backend),
            runtime_fallback: AtomicBool::new(false),
        })
    }

    /// Open a GPU compute executor for `raw_bytes` according to `pref`.
    ///
    /// - [`ComputeDevicePreference::Cpu`]: returns `Ok(None)`.
    /// - [`ComputeDevicePreference::Auto`]: probes Apple Metal (zero-copy UMA
    ///   via [`MetalComputeBackend::register_weight_slice`] when
    ///   `page_aligned_zero_copy && raw_bytes.len() >= 16384`, else shared copy),
    ///   then NVIDIA CUDA, AMD MLIR/HIP, Vulkan, and OpenCL.
    /// - `MADV_DONTNEED` page reclamation after Vulkan/OpenCL upload is strictly
    ///   gated on `file_backed_mmap == true` (NEVER invoked on anonymous
    ///   `PageAlignedImmutableBytes`, which Linux/Android zeroes on `MADV_DONTNEED`).
    ///
    /// # Safety
    /// When `is_mmap` is `true`, the memory backing `raw_bytes` must remain
    /// valid, mapped, and immutable for the entire lifetime of the returned
    /// [`GpuComputeExecutor`] (e.g. by keeping the owning `GgufModelFile`
    /// alive longer than the executor).
    pub unsafe fn try_open_for_weights(
        pref: ComputeDevicePreference,
        raw_bytes: &[u8],
        is_mmap: bool,
    ) -> Result<Option<Self>> {
        Self::try_open_for_weights_inner(
            pref,
            raw_bytes,
            super::gguf_loader::WeightMemoryProperties::from_file_mmap(is_mmap),
            false,
        )
    }

    /// Open a GPU compute executor with explicit [`super::gguf_loader::WeightMemoryProperties`],
    /// separating file-backed `mmap` (safe for Vulkan/OpenCL `madvise(MADV_DONTNEED)`) from
    /// page-aligned zero-copy slabs (safe for Metal/AMD UMA).
    ///
    /// # Safety
    /// Same lifetime and immutability invariants as [`Self::try_open_for_weights`].
    pub unsafe fn try_open_for_weights_with_props(
        pref: ComputeDevicePreference,
        raw_bytes: &[u8],
        mem_props: super::gguf_loader::WeightMemoryProperties,
    ) -> Result<Option<Self>> {
        Self::try_open_for_weights_inner(pref, raw_bytes, mem_props, false)
    }

    /// Like [`Self::try_open_for_weights`], but for engines that implement full
    /// single-command-buffer GPU-resident Vulkan decode (e.g. `NativeGemma3Engine`)
    /// and perform their own live Single-CB parity + multi-token speed gate against
    /// CPU SIMD rather than relying on the legacy per-op Vulkan micro-benchmark.
    ///
    /// # Safety
    /// Same safety invariants as [`Self::try_open_for_weights`].
    pub unsafe fn try_open_for_weights_with_vulkan_single_cb(
        pref: ComputeDevicePreference,
        raw_bytes: &[u8],
        is_mmap: bool,
    ) -> Result<Option<Self>> {
        Self::try_open_for_weights_inner(
            pref,
            raw_bytes,
            super::gguf_loader::WeightMemoryProperties::from_file_mmap(is_mmap),
            true,
        )
    }

    /// Like [`Self::try_open_for_weights_with_vulkan_single_cb`], using explicit
    /// [`super::gguf_loader::WeightMemoryProperties`] so anonymous page-aligned slabs enable
    /// Metal zero-copy UMA without ever triggering destructive `MADV_DONTNEED` on Linux/Android
    /// Vulkan/OpenCL.
    ///
    /// # Safety
    /// Same safety invariants as [`Self::try_open_for_weights`].
    pub unsafe fn try_open_for_weights_with_vulkan_single_cb_props(
        pref: ComputeDevicePreference,
        raw_bytes: &[u8],
        mem_props: super::gguf_loader::WeightMemoryProperties,
    ) -> Result<Option<Self>> {
        Self::try_open_for_weights_inner(pref, raw_bytes, mem_props, true)
    }

    unsafe fn try_open_for_weights_inner(
        pref: ComputeDevicePreference,
        raw_bytes: &[u8],
        mem_props: super::gguf_loader::WeightMemoryProperties,
        skip_legacy_vulkan_perf_bench: bool,
    ) -> Result<Option<Self>> {
        if pref == ComputeDevicePreference::Auto {
            let _ = ComputeDevicePreference::try_resolve(None)?;
        }
        match pref {
            ComputeDevicePreference::Cpu => Ok(None),
            ComputeDevicePreference::Metal => Ok(Some(Self::open_metal(
                raw_bytes,
                mem_props.page_aligned_zero_copy,
            )?)),
            ComputeDevicePreference::Cuda => Ok(Some(Self::open_cuda(raw_bytes, None)?)),
            ComputeDevicePreference::CudaOrdinal(ord) => {
                // Always prefix `cuda:{ord}` so `rank_cuda_devices` treats it strictly
                // as an explicit ordinal and fails closed on out-of-range ordinals
                // instead of falling through to GPU product-name substring matching.
                let ord_s = format!("cuda:{ord}");
                Ok(Some(Self::open_cuda(raw_bytes, Some(&ord_s))?))
            }
            ComputeDevicePreference::AmdMlir => Ok(Some(Self::open_amd_mlir(
                raw_bytes,
                mem_props.page_aligned_zero_copy,
                0,
            )?)),
            ComputeDevicePreference::AmdMlirOrdinal(ord) => Ok(Some(Self::open_amd_mlir(
                raw_bytes,
                mem_props.page_aligned_zero_copy,
                ord,
            )?)),
            ComputeDevicePreference::Vulkan => Ok(Some(Self::open_vulkan(
                raw_bytes,
                mem_props.file_backed_mmap,
                None,
                false,
                true,
            )?)),
            ComputeDevicePreference::VulkanOrdinal(ord) => Ok(Some(Self::open_vulkan(
                raw_bytes,
                mem_props.file_backed_mmap,
                Some(ord),
                false,
                true,
            )?)),
            ComputeDevicePreference::OpenCl => Ok(Some(Self::open_opencl(
                raw_bytes,
                mem_props.file_backed_mmap,
                None,
                false,
            )?)),
            ComputeDevicePreference::OpenClOrdinal(ord) => Ok(Some(Self::open_opencl(
                raw_bytes,
                mem_props.file_backed_mmap,
                Some(ord),
                false,
            )?)),
            ComputeDevicePreference::Auto => {
                match Self::open_metal(raw_bytes, mem_props.page_aligned_zero_copy) {
                    Ok(exec) => return Ok(Some(exec)),
                    Err(err) => debug!(error = %err, "auto GPU probe: Metal unavailable"),
                }
                match Self::open_cuda(raw_bytes, None) {
                    Ok(exec) => return Ok(Some(exec)),
                    Err(err) => debug!(error = %err, "auto GPU probe: CUDA unavailable"),
                }
                match Self::open_amd_mlir(raw_bytes, mem_props.page_aligned_zero_copy, 0) {
                    Ok(exec) => return Ok(Some(exec)),
                    Err(err) => debug!(error = %err, "auto GPU probe: AMD MLIR/HIP unavailable"),
                }
                match Self::open_vulkan(
                    raw_bytes,
                    mem_props.file_backed_mmap,
                    None,
                    true,
                    skip_legacy_vulkan_perf_bench,
                ) {
                    Ok(exec) => return Ok(Some(exec)),
                    Err(err) => debug!(error = %err, "auto GPU probe: Vulkan unavailable"),
                }
                match Self::open_opencl(raw_bytes, mem_props.file_backed_mmap, None, true) {
                    Ok(exec) => return Ok(Some(exec)),
                    Err(err) => debug!(error = %err, "auto GPU probe: OpenCL unavailable"),
                }
                Ok(None)
            }
        }
    }

    /// Active GPU backend classification.
    #[inline]
    pub fn kind(&self) -> ComputeBackendKind {
        match self {
            Self::Metal { .. } => ComputeBackendKind::AppleMetal,
            Self::Cuda { .. } => ComputeBackendKind::NvidiaCuda,
            Self::AmdMlir { .. } => ComputeBackendKind::AmdMlirHip,
            Self::Vulkan { .. } => ComputeBackendKind::Vulkan,
            Self::OpenCl { .. } => ComputeBackendKind::OpenCl,
        }
    }
}

thread_local! {
    static RUNTIME_CPU_FALLBACK_OBSERVER: std::cell::RefCell<Option<std::sync::Arc<dyn Fn() + Send + Sync>>> =
        const { std::cell::RefCell::new(None) };
}

pub(crate) struct ScopedRuntimeCpuFallbackObserver;

impl ScopedRuntimeCpuFallbackObserver {
    pub(crate) fn install(cb: std::sync::Arc<dyn Fn() + Send + Sync>) -> Self {
        RUNTIME_CPU_FALLBACK_OBSERVER.with(|slot| {
            *slot.borrow_mut() = Some(cb);
        });
        Self
    }
}

impl Drop for ScopedRuntimeCpuFallbackObserver {
    fn drop(&mut self) {
        RUNTIME_CPU_FALLBACK_OBSERVER.with(|slot| {
            *slot.borrow_mut() = None;
        });
    }
}

#[inline]
pub(crate) fn notify_runtime_cpu_fallback_observer() {
    let cb_opt = RUNTIME_CPU_FALLBACK_OBSERVER.with(|slot| slot.borrow().clone());
    if let Some(cb) = cb_opt {
        cb();
    }
}

impl GpuComputeExecutor {
    #[inline]
    fn fallback_flag(&self) -> &AtomicBool {
        match self {
            Self::Metal {
                runtime_fallback, ..
            }
            | Self::Cuda {
                runtime_fallback, ..
            }
            | Self::AmdMlir {
                runtime_fallback, ..
            }
            | Self::Vulkan {
                runtime_fallback, ..
            }
            | Self::OpenCl {
                runtime_fallback, ..
            } => runtime_fallback,
        }
    }

    /// Latch runtime GPU fallback so `compute_backend()` and subsequent GPU
    /// dispatch gates honestly switch to [`ComputeBackendKind::CpuSimd`]
    /// (`AGENTS.md` Rule 3).
    #[inline]
    pub fn latch_runtime_fallback(&self) {
        self.fallback_flag().store(true, Ordering::Release);
        notify_runtime_cpu_fallback_observer();
    }

    /// Returns `true` once any runtime GPU dispatch on this executor has failed
    /// and fallen back to CPU SIMD.
    #[inline]
    pub fn has_runtime_fallback(&self) -> bool {
        self.fallback_flag().load(Ordering::Acquire)
    }

    /// Human-readable active GPU device name.
    #[inline]
    pub fn device_name(&self) -> &str {
        match self {
            Self::Metal { backend, .. } => &backend.device_info().name,
            Self::Cuda { backend, .. } => &backend.device_info().name,
            Self::AmdMlir { backend, .. } => &backend.device_info().name,
            Self::Vulkan { backend, .. } => &backend.device_info().name,
            Self::OpenCl { backend, .. } => &backend.device_info().name,
        }
    }

    /// Active zero-based CUDA device ordinal when running on NVIDIA CUDA without
    /// runtime CPU fallback; `None` on non-CUDA backends or after fallback.
    #[inline]
    pub fn cuda_device_ordinal(&self) -> Option<u32> {
        match self {
            Self::Cuda { backend, .. } if !self.has_runtime_fallback() => {
                u32::try_from(backend.device_info().ordinal).ok()
            }
            _ => None,
        }
    }

    /// Active CUDA hardware device name when running on NVIDIA CUDA without
    /// runtime CPU fallback; `None` on non-CUDA backends or after fallback.
    #[inline]
    pub fn cuda_device_name(&self) -> Option<&str> {
        match self {
            Self::Cuda { backend, .. } if !self.has_runtime_fallback() => {
                Some(backend.device_info().name.as_str())
            }
            _ => None,
        }
    }

    /// Returns `true` when model weights are mapped zero-copy directly from
    /// host unified memory (Apple Silicon Metal UMA or AMD Strix Halo UMA).
    #[inline]
    pub fn is_zero_copy(&self) -> bool {
        match self {
            Self::Metal { weights, .. } => weights.is_zero_copy(),
            Self::Cuda { .. } | Self::Vulkan { .. } | Self::OpenCl { .. } => false,
            Self::AmdMlir { weights, .. } => weights.is_zero_copy(),
        }
    }

    /// Measured weight backing length in bytes.
    #[inline]
    pub fn weight_bytes(&self) -> usize {
        match self {
            Self::Metal { weights, .. } => weights.byte_len(),
            Self::Cuda { weights, .. } => weights.byte_len(),
            Self::AmdMlir { weights, .. } => weights.byte_len(),
            Self::Vulkan { weights, .. } => weights.byte_len(),
            Self::OpenCl { weights, .. } => weights.size_bytes(),
        }
    }

    /// Returns `true` if the active GPU backend and its loaded compiler
    /// pipeline have an executable kernel for `qtype`.
    pub fn supports_qtype(&self, qtype: GgmlType) -> bool {
        match self {
            Self::Metal { .. } => MetalComputeBackend::supports_qtype(qtype),
            Self::Cuda { backend, .. } => backend.supports_qtype(qtype),
            Self::Vulkan { backend, .. } => backend.supports_qtype_for_device(qtype),
            Self::OpenCl { .. } => OpenClKernelKind::matvec_for_ggml(qtype).is_some(),
            Self::AmdMlir { backend, .. } => match backend.compile_path() {
                AmdCompilePath::HiprtcRuntimeJit => matches!(
                    qtype,
                    GgmlType::F32
                        | GgmlType::F16
                        | GgmlType::Bf16
                        | GgmlType::Q8_0
                        | GgmlType::Q4_0
                        | GgmlType::Q4_1
                        | GgmlType::Q5_0
                        | GgmlType::Q5_1
                        | GgmlType::Q2K
                        | GgmlType::Q3K
                        | GgmlType::Q4K
                        | GgmlType::Q5K
                        | GgmlType::Q6K
                        | GgmlType::Iq4Nl
                        | GgmlType::Iq4Xs
                        | GgmlType::Q2_0
                        | GgmlType::Ptq1_0
                ),
                AmdCompilePath::MlirToolchain => matches!(
                    qtype,
                    GgmlType::F32
                        | GgmlType::Q8_0
                        | GgmlType::Q4_0
                        | GgmlType::Q4K
                        | GgmlType::Q6K
                        | GgmlType::Ptq1_0
                ),
                AmdCompilePath::DirectLlvmAmdgcn => matches!(
                    qtype,
                    GgmlType::F32 | GgmlType::Q8_0 | GgmlType::Q4_0 | GgmlType::Ptq1_0
                ),
            },
        }
    }

    /// Returns `true` when `[byte_offset .. byte_offset + byte_len]` is in-bounds
    /// within the registered weight backing, `self.supports_qtype(qtype)` holds,
    /// and all backend-specific alignment / single-chunk invariants are met so
    /// the tensor can be dispatched without runtime alignment or chunk errors.
    pub fn can_resolve_slice(&self, qtype: GgmlType, byte_offset: usize, byte_len: usize) -> bool {
        if byte_len == 0 || !self.supports_qtype(qtype) {
            return false;
        }
        let Some(end_offset) = byte_offset.checked_add(byte_len) else {
            return false;
        };
        if end_offset > self.weight_bytes() {
            return false;
        }
        match self {
            Self::Metal {
                weights, backend, ..
            } => {
                if weights.chunk_count() <= 1 {
                    return true;
                }
                let page_size = weights.page_size().max(1);
                let max_buf = (backend.device_info().max_buffer_length as usize).max(page_size);
                let chunk_cap = (max_buf / page_size)
                    .saturating_mul(page_size)
                    .max(page_size);
                (byte_offset / chunk_cap) == ((end_offset - 1) / chunk_cap)
            }
            Self::Cuda {
                weights, backend, ..
            } => {
                let req_align = backend.required_weight_alignment(qtype);
                let Ok(off_u64) = u64::try_from(byte_offset) else {
                    return false;
                };
                byte_offset.is_multiple_of(req_align)
                    && weights
                        .device_ptr()
                        .checked_add(off_u64)
                        .is_some_and(|ptr| ptr.is_multiple_of(req_align as u64))
            }
            Self::AmdMlir { weights, .. } => {
                let req_align = match qtype {
                    GgmlType::F32 => 4usize,
                    GgmlType::F16 | GgmlType::Bf16 => 2usize,
                    _ => 1usize,
                };
                let base_addr = match weights {
                    AmdWeightBacking::Device(buf) => buf.device_ptr() as usize,
                    AmdWeightBacking::Uma(uma) => uma.device_ptr() as usize,
                };
                byte_offset.is_multiple_of(req_align)
                    && base_addr
                        .checked_add(byte_offset)
                        .is_some_and(|addr| addr.is_multiple_of(req_align))
            }
            Self::Vulkan { weights, .. } => weights.can_resolve_slice(qtype, byte_offset, byte_len),
            Self::OpenCl { weights, .. } => {
                OpenClKernelKind::matvec_for_ggml(qtype).is_some()
                    && byte_offset
                        .checked_add(byte_len)
                        .is_some_and(|end| end <= weights.size_bytes())
                    && byte_offset <= u32::MAX as usize
            }
        }
    }

    /// Execute a single quantized matrix-vector product `out[r] = dot(W[r], x)`
    /// against the weight tensor at `byte_offset` in the registered weight
    /// backing.
    #[allow(clippy::too_many_arguments)]
    pub fn matvec_quant(
        &self,
        qtype: GgmlType,
        byte_offset: usize,
        out_rows: usize,
        in_cols: usize,
        x: &[f32],
        out: &mut [f32],
    ) -> Result<()> {
        let res = (|| -> Result<()> {
            match self {
                Self::Metal {
                    weights, backend, ..
                } => backend.matvec_quant(qtype, weights, byte_offset, out_rows, in_cols, x, out),
                Self::Cuda {
                    weights, backend, ..
                } => backend.matvec_quant_at_offset(
                    qtype,
                    weights,
                    byte_offset,
                    x,
                    out_rows,
                    in_cols,
                    out,
                ),
                Self::AmdMlir {
                    weights, backend, ..
                } => {
                    ensure!(
                        out.len() == out_rows,
                        "AMD matvec output length {} != out_rows {out_rows}",
                        out.len()
                    );
                    let result = match weights {
                        AmdWeightBacking::Device(buf) => backend.matvec_quant_at_offset(
                            qtype,
                            buf,
                            byte_offset,
                            x,
                            out_rows,
                            in_cols,
                        )?,
                        AmdWeightBacking::Uma(uma) => backend.matvec_quant_uma_at_offset(
                            qtype,
                            uma,
                            byte_offset,
                            x,
                            out_rows,
                            in_cols,
                        )?,
                    };
                    ensure!(
                        result.len() == out.len(),
                        "AMD matvec returned {} elements, expected {}",
                        result.len(),
                        out.len()
                    );
                    out.copy_from_slice(&result);
                    Ok(())
                }
                Self::Vulkan {
                    weights, backend, ..
                } => backend.matvec_quant_at_offset(
                    qtype,
                    weights,
                    byte_offset,
                    out_rows,
                    in_cols,
                    x,
                    out,
                ),
                Self::OpenCl {
                    weights, backend, ..
                } => backend.matvec_quant(qtype, weights, byte_offset, x, out),
            }
        })();
        if res.is_err() {
            self.latch_runtime_fallback();
        }
        res
    }

    /// Execute a batched multi-token (`batch_size >= 1`) quantized matrix-matrix
    /// multiply `out[t] = W * x[t]` for `t in 0..batch_size` (`x` is
    /// `[batch_size, in_cols]`, `out` is `[batch_size, out_rows]`).
    ///
    /// Dispatches fused multi-token GEMM kernels (or single-command-buffer /
    /// single-sync batched stream launches) on Apple Metal, Vulkan, NVIDIA CUDA,
    /// and AMD ROCm/HIP, falling back to per-token `matvec_quant` on OpenCL.
    /// Latches `runtime_fallback` on error.
    #[allow(clippy::too_many_arguments)]
    pub fn matvec_quant_multi_token(
        &self,
        qtype: GgmlType,
        byte_offset: usize,
        out_rows: usize,
        in_cols: usize,
        batch_size: usize,
        x: &[f32],
        out: &mut [f32],
    ) -> Result<()> {
        let res = match self {
            Self::Metal {
                weights, backend, ..
            } => backend.matvec_quant_multi_token(
                qtype,
                weights,
                byte_offset,
                out_rows,
                in_cols,
                batch_size,
                x,
                out,
            ),
            Self::Vulkan {
                weights, backend, ..
            } => backend.matvec_quant_multi_token(
                qtype,
                weights,
                byte_offset,
                out_rows,
                in_cols,
                batch_size,
                x,
                out,
            ),
            Self::Cuda {
                weights, backend, ..
            } => backend.matvec_quant_multi_token(
                qtype,
                weights,
                byte_offset,
                out_rows,
                in_cols,
                batch_size,
                x,
                out,
            ),
            Self::AmdMlir {
                weights, backend, ..
            } => match weights {
                AmdWeightBacking::Device(buf) => backend.matvec_quant_multi_token_at_offset(
                    qtype,
                    buf,
                    byte_offset,
                    out_rows,
                    in_cols,
                    batch_size,
                    x,
                    out,
                ),
                AmdWeightBacking::Uma(uma) => backend.matvec_quant_multi_token_uma_at_offset(
                    qtype,
                    uma,
                    byte_offset,
                    out_rows,
                    in_cols,
                    batch_size,
                    x,
                    out,
                ),
            },
            Self::OpenCl { .. } => {
                for t in 0..batch_size {
                    let x_t = &x[t * in_cols..(t + 1) * in_cols];
                    let out_t = &mut out[t * out_rows..(t + 1) * out_rows];
                    self.matvec_quant(qtype, byte_offset, out_rows, in_cols, x_t, out_t)?;
                }
                Ok(())
            }
        };
        if res.is_err() {
            self.latch_runtime_fallback();
        }
        res
    }

    /// Execute a batch of independent quantized matrix-vector jobs (`Q/K/V`,
    /// `gate/up`, MoE experts).
    ///
    /// On Apple Metal and Vulkan, encodes all jobs into a single command buffer
    /// (deduplicating shared input vectors). On NVIDIA CUDA and AMD ROCm/HIP,
    /// stages inputs once, launches all kernels asynchronously on the backend
    /// stream, and synchronizes once. On OpenCL, dispatches each job in order.
    pub fn matvec_quant_batch(&self, jobs: &mut [GpuMatvecJob<'_>]) -> Result<()> {
        if jobs.is_empty() {
            return Ok(());
        }
        let res = match self {
            Self::Metal {
                weights, backend, ..
            } => {
                let mut metal_jobs: Vec<MetalMatvecJob<'_>> = jobs
                    .iter_mut()
                    .map(|job| MetalMatvecJob {
                        qtype: job.qtype,
                        region: weights,
                        byte_offset: job.byte_offset,
                        out_rows: job.out_rows,
                        in_cols: job.in_cols,
                        x: job.x,
                        out: job.out,
                    })
                    .collect();
                backend.matvec_quant_batch(&mut metal_jobs)
            }
            Self::Vulkan {
                weights, backend, ..
            } => {
                let mut vk_jobs: Vec<VulkanMatvecJob<'_>> = jobs
                    .iter_mut()
                    .map(|job| VulkanMatvecJob {
                        qtype: job.qtype,
                        byte_offset: job.byte_offset,
                        out_rows: job.out_rows,
                        in_cols: job.in_cols,
                        x: job.x,
                        out: job.out,
                    })
                    .collect();
                backend.matvec_quant_batch(weights, &mut vk_jobs)
            }
            Self::Cuda {
                weights, backend, ..
            } => {
                let mut cuda_jobs: Vec<CudaMatvecJob<'_>> = jobs
                    .iter_mut()
                    .map(|job| CudaMatvecJob {
                        qtype: job.qtype,
                        weights,
                        byte_offset: job.byte_offset,
                        out_rows: job.out_rows,
                        in_cols: job.in_cols,
                        x: job.x,
                        out: job.out,
                    })
                    .collect();
                backend.matvec_quant_batch_at_offsets(&mut cuda_jobs)
            }
            Self::AmdMlir {
                weights, backend, ..
            } => {
                let (weights_dev_ptr, weights_total_bytes) = match weights {
                    AmdWeightBacking::Device(buf) => {
                        (buf.device_ptr().cast_const(), buf.byte_len())
                    }
                    AmdWeightBacking::Uma(uma) => (uma.device_ptr().cast_const(), uma.byte_len()),
                };
                let mut amd_jobs: Vec<AmdMatvecJob<'_>> = jobs
                    .iter_mut()
                    .map(|job| AmdMatvecJob {
                        qtype: job.qtype,
                        weights_dev_ptr,
                        weights_total_bytes,
                        byte_offset: job.byte_offset,
                        out_rows: job.out_rows,
                        in_cols: job.in_cols,
                        x: job.x,
                        out: job.out,
                    })
                    .collect();
                // SAFETY: `weights` is owned by `self` and lives for the full call.
                unsafe { backend.matvec_quant_batch_device_ptrs(&mut amd_jobs) }
            }
            Self::OpenCl { .. } => {
                for job in jobs.iter_mut() {
                    self.matvec_quant(
                        job.qtype,
                        job.byte_offset,
                        job.out_rows,
                        job.in_cols,
                        job.x,
                        job.out,
                    )?;
                }
                Ok(())
            }
        };
        if res.is_err() {
            self.latch_runtime_fallback();
        }
        res
    }

    /// Borrow the underlying Apple Metal backend and registered weight region
    /// when this executor is [`Self::Metal`] (e.g. for fused Metal command
    /// buffer chaining via `MetalBatchEncoder`).
    #[inline]
    pub fn as_metal(&self) -> Option<(&MetalComputeBackend, &MetalWeightRegion)> {
        match self {
            Self::Metal {
                weights, backend, ..
            } => Some((backend.as_ref(), weights)),
            Self::Cuda { .. }
            | Self::AmdMlir { .. }
            | Self::Vulkan { .. }
            | Self::OpenCl { .. } => None,
        }
    }

    /// Borrow the underlying Vulkan 1.1+ backend and persistent weight region
    /// when this executor is [`Self::Vulkan`] (e.g. for fused SwiGLU FFN and
    /// batched multi-token QKV prefill in ONE Vulkan command buffer submit).
    #[inline]
    pub fn as_vulkan(&self) -> Option<(&VulkanComputeBackend, &VulkanWeightRegion)> {
        match self {
            Self::Vulkan {
                weights, backend, ..
            } => Some((backend.as_ref(), weights)),
            Self::Metal { .. } | Self::Cuda { .. } | Self::AmdMlir { .. } | Self::OpenCl { .. } => {
                None
            }
        }
    }

    /// Borrow the underlying OpenCL 1.2+ backend and weight region when this
    /// executor is [`Self::OpenCl`].
    #[inline]
    pub fn as_opencl(&self) -> Option<(&OpenClComputeBackend, &OpenClWeightRegion)> {
        match self {
            Self::OpenCl {
                weights, backend, ..
            } => Some((backend.as_ref(), weights)),
            Self::Metal { .. } | Self::Cuda { .. } | Self::AmdMlir { .. } | Self::Vulkan { .. } => {
                None
            }
        }
    }
}

#[cfg(unix)]
struct FallibleBenchSync {
    state: std::sync::Mutex<(usize, usize, bool)>,
    cv: std::sync::Condvar,
    expected: usize,
}

#[cfg(unix)]
impl FallibleBenchSync {
    fn new(expected: usize) -> Self {
        Self {
            state: std::sync::Mutex::new((0, 0, false)),
            cv: std::sync::Condvar::new(),
            expected,
        }
    }

    fn abort(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !st.2 {
            st.2 = true;
            self.cv.notify_all();
        }
    }

    fn arrive_or_abort(&self) -> bool {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.2 {
            return false;
        }
        let my_epoch = st.1;
        st.0 += 1;
        if st.0 >= self.expected {
            st.0 = 0;
            st.1 = st.1.wrapping_add(1);
            self.cv.notify_all();
            return true;
        }
        while st.1 == my_epoch && !st.2 {
            st = self.cv.wait(st).unwrap_or_else(|e| e.into_inner());
        }
        !st.2
    }
}

#[cfg(unix)]
#[cfg(test)]
thread_local! {
    static FAIL_VK_BENCH_SPAWN_AT_TID: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[cfg(unix)]
fn bench_cpu_matvec_single_thread_us(
    qtype: GgmlType,
    w_bytes: &[u8],
    row_bytes: usize,
    rows: usize,
    x: &[f32],
    act_q8: &super::k_quants::Q8_0Activation,
    isa: CpuIsa,
) -> Result<f64> {
    use super::k_quants::matvec_rows_q8_0;
    let mut cpu_out = vec![0.0f32; rows];
    let w_slice = &w_bytes[..rows * row_bytes];
    super::quant_kernels::pin_current_thread_to_mobile_pcores();
    for _ in 0..2 {
        matvec_rows_q8_0(qtype, w_slice, row_bytes, x, act_q8, &mut cpu_out, isa)?;
    }
    let t0 = std::time::Instant::now();
    for _ in 0..4 {
        matvec_rows_q8_0(qtype, w_slice, row_bytes, x, act_q8, &mut cpu_out, isa)?;
    }
    Ok((t0.elapsed().as_secs_f64() * 1_000_000.0 / 4.0).max(1.0))
}

#[cfg(unix)]
fn bench_cpu_matvec_persistent_us(
    qtype: GgmlType,
    w_bytes: &[u8],
    row_bytes: usize,
    rows: usize,
    x: &[f32],
    threads: usize,
    isa: CpuIsa,
) -> Result<f64> {
    use super::k_quants::{matvec_rows_q8_0, Q8_0Activation};

    let act_q8 = Q8_0Activation::quantize(x)?;
    let n_threads = threads.clamp(1, rows.max(1));
    if n_threads <= 1 || rows <= 1 {
        return bench_cpu_matvec_single_thread_us(qtype, w_bytes, row_bytes, rows, x, &act_q8, isa);
    }

    let mut cpu_out = vec![0.0f32; rows];
    let chunk = rows.div_ceil(n_threads);
    let actual_workers = cpu_out.chunks_mut(chunk).len();
    if actual_workers <= 1 {
        return bench_cpu_matvec_single_thread_us(qtype, w_bytes, row_bytes, rows, x, &act_q8, isa);
    }

    let sync = FallibleBenchSync::new(actual_workers);
    let mut elapsed_us = 0.0f64;
    let mut spawn_failed = false;

    struct AbortBenchOnDrop<'a> {
        sync: &'a FallibleBenchSync,
        completed: bool,
    }
    impl Drop for AbortBenchOnDrop<'_> {
        fn drop(&mut self) {
            if !self.completed {
                self.sync.abort();
            }
        }
    }

    std::thread::scope(|s| -> Result<()> {
        let mut handles = Vec::with_capacity(actual_workers);
        for (tid, out_slice) in cpu_out.chunks_mut(chunk).enumerate() {
            let row_start = tid * chunk;
            let row_cnt = out_slice.len();
            let w_slice = &w_bytes[row_start * row_bytes..(row_start + row_cnt) * row_bytes];
            let act_ref = &act_q8;
            let sync_ref = &sync;

            #[cfg(test)]
            let injected_fail = FAIL_VK_BENCH_SPAWN_AT_TID.with(|c| c.get() == Some(tid));
            #[cfg(not(test))]
            let injected_fail = false;

            let spawn_res = if injected_fail {
                Err(std::io::Error::new(
                    std::io::ErrorKind::WouldBlock,
                    "injected selfware-vk-bench spawn failure",
                ))
            } else {
                std::thread::Builder::new()
                    .name("selfware-vk-bench".into())
                    .spawn_scoped(s, move || -> Result<Option<f64>> {
                        let mut guard = AbortBenchOnDrop {
                            sync: sync_ref,
                            completed: false,
                        };
                        if !sync_ref.arrive_or_abort() {
                            guard.completed = true;
                            return Ok(None);
                        }
                        super::quant_kernels::pin_current_thread_to_mobile_pcores();
                        for _ in 0..2 {
                            matvec_rows_q8_0(
                                qtype, w_slice, row_bytes, x, act_ref, out_slice, isa,
                            )?;
                            if !sync_ref.arrive_or_abort() {
                                guard.completed = true;
                                return Ok(None);
                            }
                        }
                        let t0 = if tid == 0 {
                            Some(std::time::Instant::now())
                        } else {
                            None
                        };
                        for _ in 0..4 {
                            matvec_rows_q8_0(
                                qtype, w_slice, row_bytes, x, act_ref, out_slice, isa,
                            )?;
                            if !sync_ref.arrive_or_abort() {
                                guard.completed = true;
                                return Ok(None);
                            }
                        }
                        guard.completed = true;
                        Ok(t0.map(|st| st.elapsed().as_secs_f64() * 1_000_000.0 / 4.0))
                    })
            };

            match spawn_res {
                Ok(h) => handles.push(h),
                Err(_) => {
                    spawn_failed = true;
                    sync.abort();
                    break;
                }
            }
        }
        let mut first_err: Option<anyhow::Error> = None;
        for h in handles {
            match h.join() {
                Ok(Ok(Some(us))) => elapsed_us = us,
                Ok(Ok(None)) => {}
                Ok(Err(err)) => {
                    sync.abort();
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
                Err(_) => {
                    sync.abort();
                    if first_err.is_none() {
                        first_err = Some(anyhow::anyhow!("CPU benchmark worker panicked"));
                    }
                }
            }
        }
        if let Some(err) = first_err {
            return Err(err);
        }
        Ok(())
    })?;

    if spawn_failed {
        return bench_cpu_matvec_single_thread_us(qtype, w_bytes, row_bytes, rows, x, &act_q8, isa);
    }
    Ok(elapsed_us.max(1.0))
}

#[cfg(unix)]
fn verify_vulkan_beats_cpu_decode(vk: &VulkanComputeBackend, device_name: &str) -> Result<()> {
    use super::k_quants::BYTES_IQ4_XS;
    use super::quant_kernels::{detect_cpu_isa, f32_to_f16, BYTES_Q4_0, BYTES_Q8_0};

    const MIN_VULKAN_AUTO_SPEEDUP: f64 = 1.50;
    let isa = detect_cpu_isa();
    let threads = super::quant_kernels::detect_mobile_pcore_threads(
        super::hardware_probe::MobileThermalLevel::Nominal,
    )
    .clamp(1, 8);
    let scale = f32_to_f16(0.015).to_le_bytes();

    // 1. Probe 1024x1024 IQ4_XS (1B-4B decode shape) against persistent P-core 4-row sdot/i8mm CPU.
    const ROWS: usize = 1024;
    const COLS: usize = 1024;
    const BLOCKS_PER_ROW: usize = COLS / 256;
    const ROW_BYTES: usize = BLOCKS_PER_ROW * BYTES_IQ4_XS;

    let mut w_bytes = vec![0u8; ROWS * ROW_BYTES];
    for r in 0..ROWS {
        for b in 0..BLOCKS_PER_ROW {
            let off = r * ROW_BYTES + b * BYTES_IQ4_XS;
            w_bytes[off..off + 2].copy_from_slice(&scale);
            for (i, slot) in w_bytes[off + 2..off + BYTES_IQ4_XS].iter_mut().enumerate() {
                *slot =
                    ((r.wrapping_mul(29) ^ b.wrapping_mul(17) ^ i.wrapping_mul(11)) & 0xFF) as u8;
            }
        }
    }
    let x: Vec<f32> = (0..COLS)
        .map(|i| (((i * 17 + 3) % 31) as f32 - 15.0) * 0.05)
        .collect();
    let region = vk.upload_weight_region(&w_bytes)?;

    let mut vk_out = vec![0.0f32; ROWS];
    for _ in 0..2 {
        vk.matvec_quant_multi_token(GgmlType::Iq4Xs, &region, 0, ROWS, COLS, 1, &x, &mut vk_out)?;
    }
    let t_vk = std::time::Instant::now();
    for _ in 0..4 {
        vk.matvec_quant_multi_token(GgmlType::Iq4Xs, &region, 0, ROWS, COLS, 1, &x, &mut vk_out)?;
    }
    let vk_us = t_vk.elapsed().as_secs_f64() * 1_000_000.0 / 4.0;
    let cpu_us = bench_cpu_matvec_persistent_us(
        GgmlType::Iq4Xs,
        &w_bytes,
        ROW_BYTES,
        ROWS,
        &x,
        threads,
        isa,
    )?;

    debug!(
        device = device_name,
        vk_us,
        cpu_us,
        cpu_isa = ?isa,
        threads,
        "Measured 1024x1024 IQ4_XS T=1 decode: Vulkan vs persistent P-core CPU-SIMD"
    );
    if vk_us * MIN_VULKAN_AUTO_SPEEDUP > cpu_us {
        bail!(
            "Vulkan auto-skip on {device_name}: measured 1024x1024 IQ4_XS T=1 decode {:.0}us vs CPU-SIMD ({threads}P) {:.0}us ({:.2}x speedup < {:.2}x auto margin — use --device vulkan to force)",
            vk_us,
            cpu_us,
            cpu_us / vk_us.max(1.0),
            MIN_VULKAN_AUTO_SPEEDUP,
        );
    }

    // 2. Probe FFN-shaped Q8_0 (2048x640, matching FunctionGemma-270M Q8L-EMBQ4 layers).
    const Q8_ROWS: usize = 2048;
    const Q8_COLS: usize = 640;
    const Q8_ROW_BYTES: usize = (Q8_COLS / 32) * BYTES_Q8_0;
    let mut q8_bytes = vec![0u8; Q8_ROWS * Q8_ROW_BYTES];
    for r in 0..Q8_ROWS {
        for b in 0..(Q8_COLS / 32) {
            let off = r * Q8_ROW_BYTES + b * BYTES_Q8_0;
            q8_bytes[off..off + 2].copy_from_slice(&scale);
            for (i, slot) in q8_bytes[off + 2..off + BYTES_Q8_0].iter_mut().enumerate() {
                *slot = (((r.wrapping_mul(13) ^ b.wrapping_mul(7) ^ i.wrapping_mul(5)) & 0x7F)
                    as i8) as u8;
            }
        }
    }
    let q8_x = &x[..Q8_COLS];
    let q8_region = vk.upload_weight_region(&q8_bytes)?;
    let mut q8_vk_out = vec![0.0f32; Q8_ROWS];
    for _ in 0..2 {
        vk.matvec_quant_multi_token(
            GgmlType::Q8_0,
            &q8_region,
            0,
            Q8_ROWS,
            Q8_COLS,
            1,
            q8_x,
            &mut q8_vk_out,
        )?;
    }
    let t_q8_vk = std::time::Instant::now();
    for _ in 0..4 {
        vk.matvec_quant_multi_token(
            GgmlType::Q8_0,
            &q8_region,
            0,
            Q8_ROWS,
            Q8_COLS,
            1,
            q8_x,
            &mut q8_vk_out,
        )?;
    }
    let q8_vk_us = t_q8_vk.elapsed().as_secs_f64() * 1_000_000.0 / 4.0;
    let q8_cpu_us = bench_cpu_matvec_persistent_us(
        GgmlType::Q8_0,
        &q8_bytes,
        Q8_ROW_BYTES,
        Q8_ROWS,
        q8_x,
        threads,
        isa,
    )?;
    debug!(
        device = device_name,
        q8_vk_us,
        q8_cpu_us,
        cpu_isa = ?isa,
        threads,
        "Measured 2048x640 Q8_0 T=1 decode: Vulkan vs persistent P-core CPU-SIMD"
    );
    if q8_vk_us * MIN_VULKAN_AUTO_SPEEDUP > q8_cpu_us {
        bail!(
            "Vulkan auto-skip on {device_name}: measured 2048x640 Q8_0 T=1 decode {:.0}us vs CPU-SIMD ({threads}P) {:.0}us ({:.2}x speedup < {:.2}x auto margin — use --device vulkan to force)",
            q8_vk_us,
            q8_cpu_us,
            q8_cpu_us / q8_vk_us.max(1.0),
            MIN_VULKAN_AUTO_SPEEDUP,
        );
    }

    // 3. Probe lm_head-shaped Q4_0 (16384x640): on Gemma 3 270M (262k vocab), `output_weight`
    //    is a single massive Q4_0 matvec (> 16M ops) whose uncached host logit readback
    //    stalled Adreno 740 (Galaxy S23) & PowerVR (Pixel 10) at 60-130 ms/tok when CPU
    //    NEON/i8mm finishes the entire token in 10-15 ms.
    const LM_ROWS: usize = 16_384;
    const LM_COLS: usize = 640;
    const LM_ROW_BYTES: usize = (LM_COLS / 32) * BYTES_Q4_0;
    let mut lm_bytes = vec![0u8; LM_ROWS * LM_ROW_BYTES];
    for r in 0..LM_ROWS {
        for b in 0..(LM_COLS / 32) {
            let off = r * LM_ROW_BYTES + b * BYTES_Q4_0;
            lm_bytes[off..off + 2].copy_from_slice(&scale);
            for (i, slot) in lm_bytes[off + 2..off + BYTES_Q4_0].iter_mut().enumerate() {
                *slot =
                    ((r.wrapping_mul(19) ^ b.wrapping_mul(11) ^ i.wrapping_mul(7)) & 0xFF) as u8;
            }
        }
    }
    let lm_region = vk.upload_weight_region(&lm_bytes)?;
    let mut lm_vk_out = vec![0.0f32; LM_ROWS];
    for _ in 0..2 {
        vk.matvec_quant_multi_token(
            GgmlType::Q4_0,
            &lm_region,
            0,
            LM_ROWS,
            LM_COLS,
            1,
            q8_x,
            &mut lm_vk_out,
        )?;
    }
    let t_lm_vk = std::time::Instant::now();
    for _ in 0..4 {
        vk.matvec_quant_multi_token(
            GgmlType::Q4_0,
            &lm_region,
            0,
            LM_ROWS,
            LM_COLS,
            1,
            q8_x,
            &mut lm_vk_out,
        )?;
    }
    let lm_vk_us = t_lm_vk.elapsed().as_secs_f64() * 1_000_000.0 / 4.0;
    let lm_cpu_us = bench_cpu_matvec_persistent_us(
        GgmlType::Q4_0,
        &lm_bytes,
        LM_ROW_BYTES,
        LM_ROWS,
        q8_x,
        threads,
        isa,
    )?;
    debug!(
        device = device_name,
        lm_vk_us,
        lm_cpu_us,
        cpu_isa = ?isa,
        threads,
        "Measured 16384x640 Q4_0 lm_head decode: Vulkan vs persistent P-core CPU-SIMD"
    );
    if lm_vk_us * MIN_VULKAN_AUTO_SPEEDUP > lm_cpu_us {
        bail!(
            "Vulkan auto-skip on {device_name}: measured 16384x640 Q4_0 lm_head {:.0}us vs CPU-SIMD ({threads}P) {:.0}us ({:.2}x speedup < {:.2}x auto margin — use --device vulkan to force)",
            lm_vk_us,
            lm_cpu_us,
            lm_cpu_us / lm_vk_us.max(1.0),
            MIN_VULKAN_AUTO_SPEEDUP,
        );
    }
    Ok(())
}

#[cfg(target_os = "android")]
fn read_android_mem_total_kb() -> Option<u64> {
    let raw = std::fs::read_to_string("/proc/meminfo").ok()?;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            return rest.split_whitespace().next()?.parse::<u64>().ok();
        }
    }
    None
}

#[cfg(target_os = "android")]
fn read_android_mem_available_kb() -> Option<u64> {
    let raw = std::fs::read_to_string("/proc/meminfo").ok()?;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("MemAvailable:") {
            return rest.split_whitespace().next()?.parse::<u64>().ok();
        }
    }
    None
}

/// Measured device-specific hardware kernel and compressed KV-cache capabilities
/// for an active [`ComputeBackendReport`] (`AGENTS.md` Rule 3: Honest Status).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceKernelCapabilities {
    /// Active compute execution backend category.
    pub backend_kind: ComputeBackendKind,
    /// Human-readable active device or CPU ISA name.
    pub device_name: String,
    /// Active compiler / SIMD dispatch pipeline label.
    pub compiler_pipeline: String,
    /// True when weights and KV cache share unified memory without PCIe copies.
    pub unified_memory: bool,
    /// Warp / wavefront / SIMDgroup / vector lane width.
    pub simd_width: u32,
    /// Hardware INT8 dot-product acceleration (`sdot`/`i8mm`, `vpdpbusd`, `dp4a`, Metal SIMDgroup).
    pub supports_int8_dotprod: bool,
    /// Hardware FP16 compute / salient outlier execution.
    pub supports_fp16_compute: bool,
    /// Register-resident or shared-memory Sylvester Fast Walsh-Hadamard Transform (`prism.hadamard`).
    pub supports_register_fwht: bool,
    /// Fused FlashAttention-2 streaming online-softmax decode kernel.
    pub supports_flash_attention_2: bool,
    /// Native Group-Salient Quantization (`GsqQ4_0`: top-2 FP16 outlier + FWHT 4-bit) KV kernel.
    pub supports_gsq_salient_kv: bool,
    /// Native TurboQuant (`RotatedQ4K2V` / `RotatedQ2_0` Lloyd-Max) KV kernel.
    pub supports_turboquant_kv: bool,
    /// Compressed [`super::kv_cache::KvPrecision`] formats natively accelerated on this device.
    pub native_compressed_kv_modes: Vec<super::kv_cache::KvPrecision>,
    /// Concise list of active hardware-specific kernel primitives.
    pub kernel_features: Vec<String>,
}

impl DeviceKernelCapabilities {
    /// Concise single-line hardware kernel capability summary for CLI / TUI display.
    pub fn summary_badge(&self) -> String {
        let uma_tag = if self.unified_memory { "UMA" } else { "dGPU" };
        let features = if self.kernel_features.is_empty() {
            self.compiler_pipeline.clone()
        } else {
            self.kernel_features.join(" + ")
        };
        format!(
            "{} [{} | {} | {}]",
            self.device_name,
            self.backend_kind.as_str(),
            uma_tag,
            features
        )
    }
}

/// Derive exact [`DeviceKernelCapabilities`] for a probed [`ComputeBackendReport`]
/// without inventing capabilities that are not verified (`AGENTS.md` Rule 3).
pub fn device_kernel_capabilities_for_report(
    report: &ComputeBackendReport,
) -> DeviceKernelCapabilities {
    use super::kv_cache::KvPrecision;

    if !report.available {
        return DeviceKernelCapabilities {
            backend_kind: report.kind,
            device_name: report.device_name.clone(),
            compiler_pipeline: report.compiler_pipeline.clone(),
            unified_memory: report.unified_memory,
            simd_width: report.simd_width,
            supports_int8_dotprod: false,
            supports_fp16_compute: false,
            supports_register_fwht: false,
            supports_flash_attention_2: false,
            supports_gsq_salient_kv: false,
            supports_turboquant_kv: false,
            native_compressed_kv_modes: Vec::new(),
            kernel_features: vec!["unavailable".to_string()],
        };
    }

    let all_compressed = vec![
        KvPrecision::GsqQ4_0,
        KvPrecision::RotatedQ4_0,
        KvPrecision::RotatedQ4K2V,
        KvPrecision::RotatedQ2_0,
    ];
    let pipe = report.compiler_pipeline.as_str();

    match report.kind {
        ComputeBackendKind::AppleMetal => {
            let mut features = vec![
                "MSL-SIMD32".to_string(),
                "FA2".to_string(),
                "GSQ-Q4".to_string(),
                "TurboQuant-K4V2/Q2".to_string(),
                "FWHT-TG".to_string(),
            ];
            if report.unified_memory {
                features.push("ZeroCopy-UMA".to_string());
            }
            DeviceKernelCapabilities {
                backend_kind: report.kind,
                device_name: report.device_name.clone(),
                compiler_pipeline: report.compiler_pipeline.clone(),
                unified_memory: report.unified_memory,
                simd_width: report.simd_width,
                supports_int8_dotprod: true,
                supports_fp16_compute: true,
                supports_register_fwht: true,
                supports_flash_attention_2: true,
                supports_gsq_salient_kv: true,
                supports_turboquant_kv: true,
                native_compressed_kv_modes: all_compressed,
                kernel_features: features,
            }
        }
        ComputeBackendKind::NvidiaCuda => DeviceKernelCapabilities {
            backend_kind: report.kind,
            device_name: report.device_name.clone(),
            compiler_pipeline: report.compiler_pipeline.clone(),
            unified_memory: report.unified_memory,
            simd_width: report.simd_width,
            supports_int8_dotprod: true,
            supports_fp16_compute: true,
            supports_register_fwht: true,
            supports_flash_attention_2: true,
            supports_gsq_salient_kv: true,
            supports_turboquant_kv: true,
            native_compressed_kv_modes: all_compressed,
            kernel_features: vec![
                "CUDA-Warp32".to_string(),
                "dp4a".to_string(),
                "FA2".to_string(),
                "GSQ-Q4".to_string(),
                "TurboQuant-K4V2/Q2".to_string(),
            ],
        },
        ComputeBackendKind::AmdMlirHip => {
            let wave_label = if report.simd_width == 64 {
                "HIP-Wave64"
            } else {
                "HIP-Wave32"
            };
            let mut features = vec![
                wave_label.to_string(),
                "FA2".to_string(),
                "GSQ-Q4".to_string(),
                "TurboQuant-K4V2/Q2".to_string(),
            ];
            if report.unified_memory {
                features.push("ZeroCopy-UMA".to_string());
            }
            DeviceKernelCapabilities {
                backend_kind: report.kind,
                device_name: report.device_name.clone(),
                compiler_pipeline: report.compiler_pipeline.clone(),
                unified_memory: report.unified_memory,
                simd_width: report.simd_width,
                supports_int8_dotprod: true,
                supports_fp16_compute: true,
                supports_register_fwht: true,
                supports_flash_attention_2: true,
                supports_gsq_salient_kv: true,
                supports_turboquant_kv: true,
                native_compressed_kv_modes: all_compressed,
                kernel_features: features,
            }
        }
        ComputeBackendKind::CpuSimd => {
            let has_avx512 = pipe.contains("avx512");
            let has_avx2 = pipe.contains("avx2");
            let has_i8mm = pipe.contains("i8mm");
            let has_sdot = pipe.contains("sdot");
            let has_neon = pipe.contains("neon");
            let supports_int8_dotprod = has_avx512 || has_avx2 || has_sdot || has_i8mm;
            let supports_register_fwht = has_avx512 || has_avx2 || has_neon;

            let mut features = Vec::new();
            if has_avx512 {
                features.push("AVX-512VNNI".to_string());
                features.push("FWHT-ZMM".to_string());
                features.push("LloydLUT-Perm16".to_string());
            } else if has_avx2 {
                features.push("AVX2+FMA".to_string());
                features.push("FWHT-YMM".to_string());
                features.push("LloydLUT-Perm8".to_string());
            } else if has_i8mm {
                features.push("NEON+SDOT+I8MM".to_string());
                features.push("FWHT-NEON64".to_string());
                features.push("LloydLUT-QTBL".to_string());
            } else if has_sdot {
                features.push("NEON+SDOT".to_string());
                features.push("FWHT-NEON64".to_string());
                features.push("LloydLUT-QTBL".to_string());
            } else if has_neon {
                features.push("ARM64-NEON".to_string());
                features.push("FWHT-NEON64".to_string());
            } else {
                features.push("Scalar-Portable".to_string());
            }
            features.push("FA2".to_string());
            features.push("GSQ-Q4".to_string());
            features.push("TurboQuant-K4V2/Q2".to_string());

            DeviceKernelCapabilities {
                backend_kind: report.kind,
                device_name: report.device_name.clone(),
                compiler_pipeline: report.compiler_pipeline.clone(),
                unified_memory: true,
                simd_width: report.simd_width,
                supports_int8_dotprod,
                supports_fp16_compute: has_neon || has_avx2 || has_avx512,
                supports_register_fwht,
                supports_flash_attention_2: true,
                supports_gsq_salient_kv: true,
                supports_turboquant_kv: true,
                native_compressed_kv_modes: all_compressed,
                kernel_features: features,
            }
        }
        ComputeBackendKind::Vulkan => DeviceKernelCapabilities {
            backend_kind: report.kind,
            device_name: report.device_name.clone(),
            compiler_pipeline: report.compiler_pipeline.clone(),
            unified_memory: report.unified_memory,
            simd_width: report.simd_width,
            supports_int8_dotprod: report.detail.contains("int8_dot=true"),
            supports_fp16_compute: true,
            supports_register_fwht: true,
            supports_flash_attention_2: true,
            supports_gsq_salient_kv: true,
            supports_turboquant_kv: true,
            native_compressed_kv_modes: vec![
                KvPrecision::GsqQ4_0,
                KvPrecision::RotatedQ4_0,
                KvPrecision::RotatedQ4K2V,
                KvPrecision::TurboQuantK3V2,
                KvPrecision::RotatedQ2_0,
            ],
            kernel_features: vec![
                "Vulkan-SPIRV-1.3-SingleCB".to_string(),
                "SubgroupReduce-R4".to_string(),
                "MultiToken-T4".to_string(),
                "GSQ-RCO-IQ4XS-Q2K-Q4K".to_string(),
                "GSQ-Q4-Salient".to_string(),
                "TurboQuant-K4V2/K3V2-QJL/Q2".to_string(),
            ],
        },
        ComputeBackendKind::OpenCl => DeviceKernelCapabilities {
            backend_kind: report.kind,
            device_name: report.device_name.clone(),
            compiler_pipeline: report.compiler_pipeline.clone(),
            unified_memory: report.unified_memory,
            simd_width: report.simd_width,
            supports_int8_dotprod: report.detail.contains("qcom_dot8=true"),
            supports_fp16_compute: report.detail.contains("fp16=true"),
            supports_register_fwht: true,
            supports_flash_attention_2: true,
            supports_gsq_salient_kv: true,
            supports_turboquant_kv: true,
            native_compressed_kv_modes: vec![
                KvPrecision::GsqQ4_0,
                KvPrecision::RotatedQ4_0,
                KvPrecision::RotatedQ4K2V,
                KvPrecision::TurboQuantK3V2,
                KvPrecision::RotatedQ2_0,
            ],
            kernel_features: vec![
                "OpenCL-SingleQueue".to_string(),
                "Adreno-Image2D-TextureCache".to_string(),
                "GSQ-RCO-IQ4XS-Q2K-Q4K-Q6K".to_string(),
                "GSQ-Q4-Salient".to_string(),
                "TurboQuant-K4V2/K3V2-QJL/Q2".to_string(),
            ],
        },
    }
}

/// Probe the active compute device on this host and return its honest,
/// structured [`DeviceKernelCapabilities`].
///
/// Never silently substitutes CPU SIMD when an explicit GPU preference
/// (`Cuda`, `Vulkan`, `Metal`, `AmdMlir`, `OpenCl`) is unavailable or degraded
/// (`AGENTS.md` Rule 3).
pub fn probe_device_kernel_capabilities(
    preference: ComputeDevicePreference,
) -> DeviceKernelCapabilities {
    let reports = probe_all_compute_backends();
    match select_best_backend(preference, &reports) {
        Ok(chosen_kind) => {
            if let Some(active) = reports
                .iter()
                .find(|r| r.available && r.kind == chosen_kind)
            {
                return device_kernel_capabilities_for_report(active);
            }
        }
        Err(err) => {
            let requested_kind = match preference {
                ComputeDevicePreference::Auto => None,
                ComputeDevicePreference::Cpu => Some(ComputeBackendKind::CpuSimd),
                ComputeDevicePreference::Metal => Some(ComputeBackendKind::AppleMetal),
                ComputeDevicePreference::Cuda | ComputeDevicePreference::CudaOrdinal(_) => {
                    Some(ComputeBackendKind::NvidiaCuda)
                }
                ComputeDevicePreference::AmdMlir | ComputeDevicePreference::AmdMlirOrdinal(_) => {
                    Some(ComputeBackendKind::AmdMlirHip)
                }
                ComputeDevicePreference::Vulkan | ComputeDevicePreference::VulkanOrdinal(_) => {
                    Some(ComputeBackendKind::Vulkan)
                }
                ComputeDevicePreference::OpenCl | ComputeDevicePreference::OpenClOrdinal(_) => {
                    Some(ComputeBackendKind::OpenCl)
                }
            };
            if let Some(kind) = requested_kind {
                if let Some(matching) = reports.iter().find(|r| r.kind == kind) {
                    return device_kernel_capabilities_for_report(matching);
                }
                return device_kernel_capabilities_for_report(&ComputeBackendReport {
                    kind,
                    available: false,
                    device_name: "unavailable".to_string(),
                    device_ordinal: None,
                    parity_verified: false,
                    parity_skipped: false,
                    compiler_pipeline: "unavailable".to_string(),
                    unified_memory: false,
                    memory_bytes: 0,
                    simd_width: 0,
                    detail: err.to_string(),
                });
            }
        }
    }
    let cpu = probe_cpu_simd_backend();
    device_kernel_capabilities_for_report(&cpu)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_preference_cli_parsing_covers_all_aliases() {
        assert_eq!(
            ComputeDevicePreference::from_cli_str("auto"),
            Some(ComputeDevicePreference::Auto)
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("avx512"),
            Some(ComputeDevicePreference::Cpu)
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("metal"),
            Some(ComputeDevicePreference::Metal)
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("cuda"),
            Some(ComputeDevicePreference::Cuda)
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("cuda:0"),
            Some(ComputeDevicePreference::CudaOrdinal(0))
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("nvidia:1"),
            Some(ComputeDevicePreference::CudaOrdinal(1))
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("ptx:2"),
            Some(ComputeDevicePreference::CudaOrdinal(2))
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("mlir"),
            Some(ComputeDevicePreference::AmdMlir)
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("amd_mlir"),
            Some(ComputeDevicePreference::AmdMlir)
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("amd_mlir:0"),
            Some(ComputeDevicePreference::AmdMlirOrdinal(0))
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("rocm"),
            Some(ComputeDevicePreference::AmdMlir)
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("amd-mlir:0"),
            Some(ComputeDevicePreference::AmdMlirOrdinal(0))
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("rocm:1"),
            Some(ComputeDevicePreference::AmdMlirOrdinal(1))
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("hip:0"),
            Some(ComputeDevicePreference::AmdMlirOrdinal(0))
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("vulkan"),
            Some(ComputeDevicePreference::Vulkan)
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("vk"),
            Some(ComputeDevicePreference::Vulkan)
        );
        assert_eq!(
            ComputeDevicePreference::from_cli_str("vulkan:0"),
            Some(ComputeDevicePreference::VulkanOrdinal(0))
        );
        assert_eq!(
            ComputeDevicePreference::VulkanOrdinal(1).to_string(),
            "vulkan:1"
        );
        assert_eq!(
            ComputeDevicePreference::CudaOrdinal(1).to_string(),
            "cuda:1"
        );
        assert_eq!(
            ComputeDevicePreference::AmdMlirOrdinal(0).to_string(),
            "amd-mlir:0"
        );
        assert_eq!(ComputeDevicePreference::from_cli_str("cuda:"), None);
        assert_eq!(ComputeDevicePreference::from_cli_str("cuda:abc"), None);
        assert_eq!(ComputeDevicePreference::from_cli_str("metal:0"), None);
        assert_eq!(ComputeDevicePreference::from_cli_str("tpu-fake"), None);
    }

    #[test]
    fn kernel_ir_validation_and_symbol_names() {
        let valid = KernelIrOp::QuantMatvec {
            qtype: GgmlType::Ptq1_0,
            out_rows: 5120,
            in_cols: 5120,
            weight_byte_offset: 0,
        };
        assert!(valid.validate().is_ok());
        assert_eq!(valid.symbol_name(), "selfware_matvec_ptq1_0");

        let bad_align = KernelIrOp::QuantMatvec {
            qtype: GgmlType::Q6K,
            out_rows: 64,
            in_cols: 100,
            weight_byte_offset: 0,
        };
        assert!(bad_align.validate().is_err());

        let had = KernelIrOp::PrismHadamard {
            dim: 5120,
            block_size: 128,
        };
        assert!(had.validate().is_ok());
        assert_eq!(had.symbol_name(), "selfware_prism_hadamard_128");

        let host_caps =
            device_kernel_capabilities_for_report(&probe_cpu_simd_backend_with_override(None));
        assert!(host_caps.supports_flash_attention_2);
        assert!(host_caps.supports_gsq_salient_kv);
        assert!(host_caps.supports_turboquant_kv);
        assert_eq!(host_caps.native_compressed_kv_modes.len(), 4);
        assert!(!host_caps.summary_badge().is_empty());
    }

    #[test]
    fn select_best_backend_respects_priority_and_honest_errors() {
        let cpu_only = vec![probe_cpu_simd_backend_with_override(None)];
        assert_eq!(
            select_best_backend(ComputeDevicePreference::Auto, &cpu_only).unwrap(),
            ComputeBackendKind::CpuSimd
        );
        assert!(select_best_backend(ComputeDevicePreference::Cuda, &cpu_only).is_err());
        assert!(select_best_backend(ComputeDevicePreference::AmdMlir, &cpu_only).is_err());

        let with_metal = vec![
            ComputeBackendReport {
                kind: ComputeBackendKind::AppleMetal,
                available: true,
                device_name: "Apple M2 Max".into(),
                device_ordinal: Some(0),
                parity_verified: true,
                parity_skipped: false,
                compiler_pipeline: "runtime-msl-jit".into(),
                unified_memory: true,
                memory_bytes: 64 * 1024 * 1024 * 1024,
                simd_width: 32,
                detail: "Metal 4 UMA active".into(),
            },
            probe_cpu_simd_backend_with_override(None),
        ];
        assert_eq!(
            select_best_backend(ComputeDevicePreference::Auto, &with_metal).unwrap(),
            ComputeBackendKind::AppleMetal
        );
        assert_eq!(
            select_best_backend(ComputeDevicePreference::Cpu, &with_metal).unwrap(),
            ComputeBackendKind::CpuSimd
        );

        // Bug 3 regression: Auto must return Err when no report is available (empty or all unavailable).
        assert!(select_best_backend(ComputeDevicePreference::Auto, &[]).is_err());
        let all_unavailable = vec![
            ComputeBackendReport {
                kind: ComputeBackendKind::AppleMetal,
                available: false,
                device_name: "unavailable".into(),
                device_ordinal: None,
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: "runtime-msl-jit".into(),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 0,
                detail: "no metal".into(),
            },
            ComputeBackendReport {
                kind: ComputeBackendKind::CpuSimd,
                available: false,
                device_name: "disabled".into(),
                device_ordinal: None,
                parity_verified: false,
                parity_skipped: false,
                compiler_pipeline: "portable-scalar".into(),
                unified_memory: true,
                memory_bytes: 0,
                simd_width: 1,
                detail: "simulated unavailable".into(),
            },
        ];
        assert!(select_best_backend(ComputeDevicePreference::Auto, &all_unavailable).is_err());

        // Multi-GPU ordinal selection: valid ordinals succeed; out-of-range ordinals fail closed.
        let dual_cuda = vec![
            ComputeBackendReport {
                kind: ComputeBackendKind::NvidiaCuda,
                available: true,
                device_name: "cuda:0 — RTX 3060".into(),
                device_ordinal: Some(0),
                parity_verified: true,
                parity_skipped: false,
                compiler_pipeline: "nvrtc-jit+ptx-7.1 (sm_86)".into(),
                unified_memory: false,
                memory_bytes: 12 * 1024 * 1024 * 1024,
                simd_width: 32,
                detail: "cuda:0".into(),
            },
            ComputeBackendReport {
                kind: ComputeBackendKind::NvidiaCuda,
                available: true,
                device_name: "cuda:1 — RTX 4090".into(),
                device_ordinal: Some(1),
                parity_verified: true,
                parity_skipped: false,
                compiler_pipeline: "nvrtc-jit+ptx-7.8 (sm_89)".into(),
                unified_memory: false,
                memory_bytes: 24 * 1024 * 1024 * 1024,
                simd_width: 32,
                detail: "cuda:1".into(),
            },
            probe_cpu_simd_backend_with_override(None),
        ];
        assert_eq!(
            select_best_backend(ComputeDevicePreference::CudaOrdinal(0), &dual_cuda).unwrap(),
            ComputeBackendKind::NvidiaCuda
        );
        assert_eq!(
            select_best_backend(ComputeDevicePreference::CudaOrdinal(1), &dual_cuda).unwrap(),
            ComputeBackendKind::NvidiaCuda
        );
        assert!(select_best_backend(ComputeDevicePreference::CudaOrdinal(2), &dual_cuda).is_err());
        assert!(
            select_best_backend(ComputeDevicePreference::AmdMlirOrdinal(0), &dual_cuda).is_err()
        );
    }

    #[test]
    fn metal_32_wide_kernel_gate_rejects_legacy_non_apple7_and_small_threadgroups() {
        let apple_m2 = MetalDeviceInfo {
            name: "Apple M2 Max".into(),
            has_unified_memory: true,
            recommended_max_working_set_bytes: 64 * 1024 * 1024 * 1024,
            max_buffer_length: 32 * 1024 * 1024 * 1024,
            max_threads_per_threadgroup: 1024,
            supports_apple7: true,
            supports_apple8: true,
            supports_apple9: false,
            supports_metal3: true,
            supports_metal4: false,
            measured_simd_width: 32,
        };
        assert!(metal_supports_32_wide_kernels(&apple_m2));

        let paravirt_apple_vm = MetalDeviceInfo {
            name: "Apple Paravirtual device".into(),
            has_unified_memory: true,
            recommended_max_working_set_bytes: 8 * 1024 * 1024 * 1024,
            max_buffer_length: 4 * 1024 * 1024 * 1024,
            max_threads_per_threadgroup: 1024,
            supports_apple7: false,
            supports_apple8: false,
            supports_apple9: false,
            supports_metal3: false,
            supports_metal4: false,
            measured_simd_width: 32,
        };
        assert!(metal_supports_32_wide_kernels(&paravirt_apple_vm));

        let non_32_wavefront = MetalDeviceInfo {
            measured_simd_width: 64,
            ..paravirt_apple_vm.clone()
        };
        assert!(!metal_supports_32_wide_kernels(&non_32_wavefront));

        let legacy_intel = MetalDeviceInfo {
            name: "Intel UHD Graphics 630".into(),
            has_unified_memory: true,
            recommended_max_working_set_bytes: 1536 * 1024 * 1024,
            max_buffer_length: 1024 * 1024 * 1024,
            max_threads_per_threadgroup: 512,
            supports_apple7: false,
            supports_apple8: false,
            supports_apple9: false,
            supports_metal3: false,
            supports_metal4: false,
            measured_simd_width: 0,
        };
        assert!(!metal_supports_32_wide_kernels(&legacy_intel));

        let unprobed_apple = MetalDeviceInfo {
            measured_simd_width: 0,
            supports_apple9: true,
            supports_metal4: true,
            ..apple_m2.clone()
        };
        assert!(!metal_supports_32_wide_kernels(&unprobed_apple));

        let small_tg = MetalDeviceInfo {
            max_threads_per_threadgroup: 128,
            ..apple_m2
        };
        assert!(!metal_supports_32_wide_kernels(&small_tg));
    }

    #[test]
    fn gpu_compute_executor_cpu_auto_and_unavailable_backends_are_honest() {
        let dummy_weights = vec![0u8; 256];

        // Cpu preference must always return Ok(None).
        // SAFETY: `dummy_weights` lives for the entire test scope and `is_mmap == false`.
        let cpu_res = unsafe {
            GpuComputeExecutor::try_open_for_weights(
                ComputeDevicePreference::Cpu,
                &dummy_weights,
                false,
            )
        }
        .expect("Cpu preference should succeed with None");
        assert!(cpu_res.is_none());

        // Unavailable explicit GPU backends must propagate errors honestly (AGENTS.md Rule 3).
        if !CudaComputeBackend::probe().is_available() {
            // SAFETY: `dummy_weights` is valid for the call duration; CUDA is absent.
            let err = unsafe {
                GpuComputeExecutor::try_open_for_weights(
                    ComputeDevicePreference::Cuda,
                    &dummy_weights,
                    false,
                )
            }
            .unwrap_err();
            assert!(!err.to_string().is_empty());

            // SAFETY: `dummy_weights` is valid for the call duration; CUDA ordinal 1 is absent.
            let err_ord = unsafe {
                GpuComputeExecutor::try_open_for_weights(
                    ComputeDevicePreference::CudaOrdinal(1),
                    &dummy_weights,
                    false,
                )
            }
            .unwrap_err();
            assert!(!err_ord.to_string().is_empty());
        }
        if !AmdMlirComputeBackend::probe().is_gpu_available() {
            // SAFETY: `dummy_weights` is valid for the call duration; AMD HIP GPU is absent.
            let err = unsafe {
                GpuComputeExecutor::try_open_for_weights(
                    ComputeDevicePreference::AmdMlir,
                    &dummy_weights,
                    false,
                )
            }
            .unwrap_err();
            assert!(!err.to_string().is_empty());

            // SAFETY: `dummy_weights` is valid for the call duration; AMD ordinal 1 is absent.
            let err_ord = unsafe {
                GpuComputeExecutor::try_open_for_weights(
                    ComputeDevicePreference::AmdMlirOrdinal(1),
                    &dummy_weights,
                    false,
                )
            }
            .unwrap_err();
            assert!(!err_ord.to_string().is_empty());
        }
        if !MetalComputeBackend::is_available() {
            // SAFETY: `dummy_weights` is valid for the call duration; Metal is absent.
            let err = unsafe {
                GpuComputeExecutor::try_open_for_weights(
                    ComputeDevicePreference::Metal,
                    &dummy_weights,
                    false,
                )
            }
            .unwrap_err();
            assert!(!err.to_string().is_empty());
        }

        // Auto preference succeeds and selects an active GPU iff one is available on this host.
        // SAFETY: `dummy_weights` outlives `auto_res` and `is_mmap == false`.
        let auto_res = unsafe {
            GpuComputeExecutor::try_open_for_weights(
                ComputeDevicePreference::Auto,
                &dummy_weights,
                false,
            )
        }
        .expect("Auto preference must never fail with non-empty weights");
        let any_gpu = MetalComputeBackend::is_available()
            || CudaComputeBackend::probe().is_available()
            || AmdMlirComputeBackend::probe().is_gpu_available()
            || VulkanComputeBackend::probe().is_available();
        if any_gpu {
            let exec = auto_res.expect("Auto should open an available GPU");
            assert!(exec.kind().is_gpu());
            assert!(!exec.device_name().is_empty());
            assert_eq!(exec.weight_bytes(), dummy_weights.len());
        } else {
            assert!(auto_res.is_none());
        }
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    #[test]
    fn gpu_compute_executor_metal_copied_matvec_and_batch_match_cpu() {
        use super::super::k_quants::{matvec_parallel, vec_dot_row_f32};
        use super::super::quant_kernels::{quantize_q8_0_block, BYTES_Q8_0, QK_Q8_0};

        if !MetalComputeBackend::is_available() {
            return;
        }

        let rows_a = 17usize;
        let rows_b = 11usize;
        let cols = 128usize;

        // Build deterministic F32 matrix A and Q8_0 matrix B packed in one slab with header pad.
        let mut slab = vec![0x5Au8; 64];
        let off_a = slab.len();
        let mut w_a = Vec::with_capacity(rows_a * cols * 4);
        for r in 0..rows_a {
            for c in 0..cols {
                let v = (((r * 31 + c * 7) % 19) as f32 - 9.0) * 0.125;
                w_a.extend_from_slice(&v.to_le_bytes());
            }
        }
        slab.extend_from_slice(&w_a);

        // Align B to 32 bytes.
        while !slab.len().is_multiple_of(32) {
            slab.push(0);
        }
        let off_b = slab.len();
        let mut w_b = Vec::new();
        for r in 0..rows_b {
            for blk in 0..(cols / QK_Q8_0) {
                let vals: [f32; QK_Q8_0] = core::array::from_fn(|i| {
                    let c = blk * QK_Q8_0 + i;
                    (((r * 17 + c * 13) % 23) as f32 - 11.0) * 0.09
                });
                w_b.extend_from_slice(&quantize_q8_0_block(&vals));
            }
        }
        slab.extend_from_slice(&w_b);

        // SAFETY: `slab` outlives `exec` and `is_mmap == false` copies weights into Metal shared memory.
        let exec = unsafe {
            GpuComputeExecutor::try_open_for_weights(ComputeDevicePreference::Metal, &slab, false)
        }
        .expect("Metal executor init")
        .expect("Metal executor should be Some");

        assert_eq!(exec.kind(), ComputeBackendKind::AppleMetal);
        assert!(!exec.device_name().is_empty());
        assert!(!exec.is_zero_copy());
        assert_eq!(exec.weight_bytes(), slab.len());
        assert!(exec.as_metal().is_some());
        assert!(exec.supports_qtype(GgmlType::F32));
        assert!(exec.supports_qtype(GgmlType::Q8_0));
        assert!(exec.supports_qtype(GgmlType::Q4K));
        assert!(exec.supports_qtype(GgmlType::Ptq1_0));
        assert!(!exec.supports_qtype(GgmlType::Unknown(999)));

        let x: Vec<f32> = (0..cols)
            .map(|i| (((i * 29 + 5) % 21) as f32 - 10.0) * 0.1)
            .collect();

        let mut ref_a = vec![0.0f32; rows_a];
        matvec_parallel(
            GgmlType::F32,
            &w_a,
            rows_a,
            cols,
            &x,
            &mut ref_a,
            CpuIsa::Scalar,
            1,
        )
        .unwrap();
        let rb_b = (cols / QK_Q8_0) * BYTES_Q8_0;
        let ref_b: Vec<f32> = (0..rows_b)
            .map(|r| {
                vec_dot_row_f32(
                    GgmlType::Q8_0,
                    &w_b[r * rb_b..(r + 1) * rb_b],
                    &x,
                    CpuIsa::Scalar,
                )
                .unwrap()
            })
            .collect();

        // Single matvec_quant calls.
        let mut gpu_a = vec![0.0f32; rows_a];
        let mut gpu_b = vec![0.0f32; rows_b];
        exec.matvec_quant(GgmlType::F32, off_a, rows_a, cols, &x, &mut gpu_a)
            .unwrap();
        exec.matvec_quant(GgmlType::Q8_0, off_b, rows_b, cols, &x, &mut gpu_b)
            .unwrap();
        for (r, (&g, &c)) in gpu_a.iter().zip(ref_a.iter()).enumerate() {
            assert!((g - c).abs() < 1e-4, "F32 row {r}: gpu={g} cpu={c}");
        }
        for (r, (&g, &c)) in gpu_b.iter().zip(ref_b.iter()).enumerate() {
            assert!((g - c).abs() < 1e-4, "Q8_0 row {r}: gpu={g} cpu={c}");
        }

        // Batched matvec_quant_batch sharing `x`.
        let mut batch_a = vec![0.0f32; rows_a];
        let mut batch_b = vec![0.0f32; rows_b];
        {
            let mut jobs = [
                GpuMatvecJob {
                    qtype: GgmlType::F32,
                    byte_offset: off_a,
                    out_rows: rows_a,
                    in_cols: cols,
                    x: &x,
                    out: &mut batch_a,
                },
                GpuMatvecJob {
                    qtype: GgmlType::Q8_0,
                    byte_offset: off_b,
                    out_rows: rows_b,
                    in_cols: cols,
                    x: &x,
                    out: &mut batch_b,
                },
            ];
            exec.matvec_quant_batch(&mut jobs).unwrap();
        }
        assert_eq!(batch_a, gpu_a);
        assert_eq!(batch_b, gpu_b);
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    #[test]
    fn gpu_compute_executor_metal_zero_copy_mmap_gguf() {
        use super::super::gguf_loader::GgufModelFile;
        use super::super::k_quants::vec_dot_row_f32;
        use super::super::quant_kernels::{quantize_q8_0_block, BYTES_Q8_0, QK_Q8_0};

        if !MetalComputeBackend::is_available() {
            return;
        }

        // Build a valid minimal GGUF v3 file > 16 KiB so `GgufModelFile::open` mmaps it
        // page-aligned and `GpuComputeExecutor::try_open_for_weights(..., true)` uses zero-copy UMA.
        let rows = 64usize;
        let cols = 512usize;
        let mut w_bytes = Vec::with_capacity(rows * (cols / QK_Q8_0) * BYTES_Q8_0);
        for r in 0..rows {
            for blk in 0..(cols / QK_Q8_0) {
                let vals: [f32; QK_Q8_0] = core::array::from_fn(|i| {
                    let c = blk * QK_Q8_0 + i;
                    (((r * 19 + c * 11) % 29) as f32 - 14.0) * 0.05
                });
                w_bytes.extend_from_slice(&quantize_q8_0_block(&vals));
            }
        }
        assert!(w_bytes.len() >= METAL_ZERO_COPY_MIN_BYTES);

        let mut file_bytes = Vec::new();
        file_bytes.extend_from_slice(b"GGUF");
        file_bytes.extend_from_slice(&3u32.to_le_bytes());
        file_bytes.extend_from_slice(&1u64.to_le_bytes());
        file_bytes.extend_from_slice(&0u64.to_le_bytes());
        let name = b"blk.0.attn_q.weight";
        file_bytes.extend_from_slice(&(name.len() as u64).to_le_bytes());
        file_bytes.extend_from_slice(name);
        file_bytes.extend_from_slice(&2u32.to_le_bytes());
        file_bytes.extend_from_slice(&(cols as u64).to_le_bytes());
        file_bytes.extend_from_slice(&(rows as u64).to_le_bytes());
        file_bytes.extend_from_slice(&GgmlType::Q8_0.id().to_le_bytes());
        file_bytes.extend_from_slice(&0u64.to_le_bytes());
        while !file_bytes.len().is_multiple_of(32) {
            file_bytes.push(0);
        }
        file_bytes.extend_from_slice(&w_bytes);

        let dir = tempfile::tempdir().expect("tempdir");
        let gguf_path = dir.path().join("executor_zerocopy.gguf");
        std::fs::write(&gguf_path, &file_bytes).expect("write synthetic gguf");

        let gguf = GgufModelFile::open(&gguf_path).expect("open mmap gguf");
        assert!(gguf.is_mmap());
        let raw = gguf.raw_bytes();

        // SAFETY: `gguf` outlives `exec` in this scope; `exec` is dropped before `gguf`.
        let exec = unsafe {
            GpuComputeExecutor::try_open_for_weights(
                ComputeDevicePreference::Auto,
                raw,
                gguf.is_mmap(),
            )
        }
        .expect("Auto executor open")
        .expect("Metal executor should be active on macOS");

        assert_eq!(exec.kind(), ComputeBackendKind::AppleMetal);
        assert!(
            exec.is_zero_copy(),
            "expected zero-copy Metal UMA mapping for >=16 KiB mmap GGUF"
        );

        let (info, range) = gguf.tensor_range("blk.0.attn_q.weight").unwrap();
        let x: Vec<f32> = (0..cols)
            .map(|i| (((i * 23 + 3) % 17) as f32 - 8.0) * 0.12)
            .collect();
        let mut gpu_out = vec![0.0f32; rows];
        exec.matvec_quant(info.qtype, range.start, rows, cols, &x, &mut gpu_out)
            .unwrap();

        let rb = (cols / QK_Q8_0) * BYTES_Q8_0;
        for (r, &g) in gpu_out.iter().enumerate() {
            let cpu = vec_dot_row_f32(
                GgmlType::Q8_0,
                &w_bytes[r * rb..(r + 1) * rb],
                &x,
                CpuIsa::Scalar,
            )
            .unwrap();
            assert!(
                (g - cpu).abs() < 1e-3,
                "zero-copy row {r}: gpu={g} cpu={cpu}"
            );
        }
        drop(exec);
    }

    #[test]
    fn gpu_executor_matvec_quant_multi_token_matches_cpu_and_latches_on_error() {
        use crate::engine::k_quants::vec_dot_row_f32;
        use crate::engine::quant_kernels::{quantize_q8_0_block, BYTES_Q8_0, QK_Q8_0};

        let rows = 32usize;
        let cols = 64usize;
        let n_blocks = cols / QK_Q8_0;
        let rb = n_blocks * BYTES_Q8_0;
        let mut w_bytes = Vec::with_capacity(rows * rb);
        for r in 0..rows {
            for b in 0..n_blocks {
                let blk: [f32; QK_Q8_0] =
                    std::array::from_fn(|i| (((r * 13 + b * 7 + i * 3) % 23) as f32 - 11.0) * 0.08);
                w_bytes.extend_from_slice(&quantize_q8_0_block(&blk));
            }
        }
        // Pad >= 32 KiB for zero-copy/device mapping compatibility.
        let total_len = w_bytes.len().max(32_768);
        w_bytes.resize(total_len, 0);

        let Ok(Some(exec)) = (unsafe {
            GpuComputeExecutor::try_open_for_weights(ComputeDevicePreference::Auto, &w_bytes, false)
        }) else {
            return;
        };

        for &batch_size in &[1usize, 3, 8, 16] {
            let x: Vec<f32> = (0..(batch_size * cols))
                .map(|i| (((i * 19 + 5) % 29) as f32 - 14.0) * 0.09)
                .collect();
            let mut out = vec![0.0f32; batch_size * rows];
            exec.matvec_quant_multi_token(GgmlType::Q8_0, 0, rows, cols, batch_size, &x, &mut out)
                .expect("multi_token matvec should succeed");

            for t in 0..batch_size {
                let xt = &x[t * cols..(t + 1) * cols];
                let ot = &out[t * rows..(t + 1) * rows];
                for (r, &g) in ot.iter().enumerate() {
                    let cpu = vec_dot_row_f32(
                        GgmlType::Q8_0,
                        &w_bytes[r * rb..(r + 1) * rb],
                        xt,
                        CpuIsa::Scalar,
                    )
                    .unwrap();
                    assert!(
                        (g - cpu).abs() < 1e-2,
                        "multi_token batch={batch_size} t={t} row={r}: gpu={g} cpu={cpu}"
                    );
                }
            }
        }

        // Invalid zero-batch call must error and latch runtime fallback.
        assert!(!exec.has_runtime_fallback());
        let mut empty_out = Vec::new();
        assert!(exec
            .matvec_quant_multi_token(GgmlType::Q8_0, 0, rows, cols, 0, &[], &mut empty_out)
            .is_err());
        assert!(exec.has_runtime_fallback());
    }

    #[cfg(unix)]
    #[test]
    fn bench_cpu_matvec_persistent_us_falls_back_on_spawn_error_and_aborts_cleanly_on_kernel_err() {
        use crate::engine::quant_kernels::{quantize_q8_0_block, BYTES_Q8_0, QK_Q8_0};

        let rows = 16usize;
        let cols = 32usize;
        let rb = BYTES_Q8_0;
        let mut w_bytes = Vec::with_capacity(rows * rb);
        for r in 0..rows {
            let blk: [f32; QK_Q8_0] = std::array::from_fn(|i| ((r + i) as f32) * 0.05);
            w_bytes.extend_from_slice(&quantize_q8_0_block(&blk));
        }
        let x = vec![0.25f32; cols];

        // 1. Multi-thread normal benchmark succeeds.
        let ok_us = bench_cpu_matvec_persistent_us(
            GgmlType::Q8_0,
            &w_bytes,
            rb,
            rows,
            &x,
            4,
            CpuIsa::Scalar,
        )
        .expect("normal multi-thread bench");
        assert!(ok_us >= 1.0);

        // 2. Mid-pool worker spawn failure (`tid == 2`) wakes already-spawned workers 0..2 without
        //    deadlocking on a Barrier and falls back cleanly to single-threaded timing.
        FAIL_VK_BENCH_SPAWN_AT_TID.with(|c| c.set(Some(2)));
        let fallback_res = bench_cpu_matvec_persistent_us(
            GgmlType::Q8_0,
            &w_bytes,
            rb,
            rows,
            &x,
            4,
            CpuIsa::Scalar,
        );
        FAIL_VK_BENCH_SPAWN_AT_TID.with(|c| c.set(None));
        let fallback_us = fallback_res.expect("mid-pool spawn failure must fall back cleanly");
        assert!(fallback_us >= 1.0);

        // 3. Kernel `Err` (unsupported qtype I32 in matvec_rows_q8_0) aborts sibling workers cleanly
        //    and returns `Err` instead of hanging forever on a fixed-count Barrier.
        let bad_res = bench_cpu_matvec_persistent_us(
            GgmlType::I32,
            &w_bytes,
            rb,
            rows,
            &x,
            4,
            CpuIsa::Scalar,
        );
        assert!(bad_res.is_err());
    }

    #[test]
    fn probe_cpu_simd_backend_marks_unsupported_or_invalid_force_isa_unavailable() {
        // 1. Supported downward overrides (`scalar` on ARM64 / x86, `neon` on ARM64, `avx2` on AVX-512)
        //    stay `available: true` and disclose both forced and host-supported tiers.
        let scalar_on_arm =
            probe_cpu_simd_backend_for_host(CpuIsa::Arm64NeonDotProd, Some("scalar"));
        assert!(scalar_on_arm.available);
        assert_eq!(scalar_on_arm.simd_width, 1);
        assert!(scalar_on_arm
            .detail
            .contains("Forced CPU SIMD tier `scalar`"));
        assert!(scalar_on_arm
            .detail
            .contains("host supports `aarch64-neon-dotprod`"));

        let neon_on_i8mm = probe_cpu_simd_backend_for_host(CpuIsa::Arm64NeonI8mm, Some("neon"));
        assert!(neon_on_i8mm.available);
        assert_eq!(neon_on_i8mm.compiler_pipeline, "aarch64-neon+x4");

        let avx2_on_avx512 = probe_cpu_simd_backend_for_host(CpuIsa::X86Avx512Vnni, Some("avx2"));
        assert!(avx2_on_avx512.available);
        assert_eq!(avx2_on_avx512.compiler_pipeline, "x86_64-avx2-fma+x4");

        // 2. Unsupported cross-arch or higher-tier `SELFWARE_FORCE_ISA` MUST report `available == false`.
        for (hw, bad_force) in [
            (CpuIsa::Arm64NeonDotProd, "avx512"),
            (CpuIsa::Arm64NeonI8mm, "sme2"),
            (CpuIsa::X86Avx2Fma, "avx512"),
            (CpuIsa::X86Avx512Vnni, "neon"),
            (CpuIsa::Arm64NeonDotProd, "bogus"),
            (CpuIsa::X86Avx2Fma, "bogus"),
        ] {
            let report = probe_cpu_simd_backend_for_host(hw, Some(bad_force));
            assert!(
                !report.available,
                "SELFWARE_FORCE_ISA={bad_force} on {hw:?} must report available=false, got: {report:?}"
            );
            assert_eq!(report.simd_width, 0);
            assert!(
                report.device_name.contains("unsupported on host"),
                "unexpected device_name for {bad_force} on {hw:?}: {}",
                report.device_name
            );
            assert!(
                select_best_backend(ComputeDevicePreference::Cpu, std::slice::from_ref(&report))
                    .is_err(),
                "--device cpu must fail closed when SELFWARE_FORCE_ISA={bad_force} is unavailable"
            );
        }
    }

    #[test]
    fn degraded_cuda_never_silently_substitutes_cpu_without_explicit_opt_in() {
        let degraded_cuda = ComputeBackendReport {
            kind: ComputeBackendKind::NvidiaCuda,
            available: false,
            device_name: "NVIDIA GeForce RTX 5090".to_string(),
            device_ordinal: Some(0),
            parity_verified: false,
            parity_skipped: false,
            compiler_pipeline: "nvrtc-jit+ptx-8.7 (sm_120)".to_string(),
            unified_memory: false,
            memory_bytes: 32 * 1024 * 1024 * 1024,
            simd_width: 32,
            detail:
                "[degraded] cuda:0 NVIDIA GeForce RTX 5090 failed CPU-vs-CUDA smoke parity gate: zero tokens / logit NaN"
                    .to_string(),
        };
        assert_eq!(
            degraded_cuda.availability(),
            BackendAvailability::Degraded {
                reason:
                    "cuda:0 NVIDIA GeForce RTX 5090 failed CPU-vs-CUDA smoke parity gate: zero tokens / logit NaN"
                        .to_string()
            }
        );

        let cpu_ready = probe_cpu_simd_backend_with_override(None);
        assert_eq!(cpu_ready.availability(), BackendAvailability::Ready);
        let reports = vec![degraded_cuda, cpu_ready];

        // Explicit `--device cuda` and `--device cuda:0` MUST fail closed and report exact degraded reason.
        let err_cuda = select_best_backend(ComputeDevicePreference::Cuda, &reports)
            .expect_err("explicit CUDA must never silently substitute CPU when degraded");
        let msg = err_cuda.to_string();
        assert!(msg.contains("degraded on this host"), "got: {msg}");
        assert!(
            msg.contains("refusing silent CPU substitution"),
            "got: {msg}"
        );
        assert!(msg.contains("zero tokens / logit NaN"), "got: {msg}");

        let err_ord0 = select_best_backend(ComputeDevicePreference::CudaOrdinal(0), &reports)
            .expect_err("explicit cuda:0 must never silently substitute CPU when degraded");
        assert!(err_ord0.to_string().contains("zero tokens / logit NaN"));

        // Explicit opt-in fallback (`allow_cpu_fallback = true`) or `--device auto` cleanly uses CPU SIMD.
        assert_eq!(
            select_best_backend_with_opt_in_fallback(ComputeDevicePreference::Cuda, &reports, true)
                .expect("explicit opt-in CPU fallback"),
            ComputeBackendKind::CpuSimd
        );
        assert_eq!(
            select_best_backend(ComputeDevicePreference::Auto, &reports)
                .expect("Auto skips degraded GPU"),
            ComputeBackendKind::CpuSimd
        );

        // `probe_device_kernel_capabilities(ComputeDevicePreference::Cuda)` must NOT return CPU SIMD when CUDA is absent/degraded.
        if !CudaComputeBackend::probe().is_available() {
            let cuda_caps = probe_device_kernel_capabilities(ComputeDevicePreference::Cuda);
            assert_eq!(cuda_caps.backend_kind, ComputeBackendKind::NvidiaCuda);
            assert!(!cuda_caps.supports_flash_attention_2);
        }
    }

    #[test]
    fn parity_skipped_and_unverified_gpu_reports_never_report_ready_and_ordinal_selection_preserves_identity(
    ) {
        let skipped_cuda = ComputeBackendReport {
            kind: ComputeBackendKind::NvidiaCuda,
            available: true,
            device_name: "cuda:0 — NVIDIA GeForce RTX 5090".to_string(),
            device_ordinal: Some(0),
            parity_verified: false,
            parity_skipped: true,
            compiler_pipeline: "nvrtc-jit+ptx-8.7 (sm_120)".to_string(),
            unified_memory: false,
            memory_bytes: 31 * 1024 * 1024 * 1024,
            simd_width: 32,
            detail: "cuda:0 NVIDIA GeForce RTX 5090 (sm_120, parity_skipped=true)".to_string(),
        };
        assert!(skipped_cuda.is_parity_skipped());
        assert!(!skipped_cuda.parity_verified);
        assert!(
            skipped_cuda.availability().is_degraded(),
            "parity_skipped CUDA report must be Degraded, never Ready: {:?}",
            skipped_cuda.availability()
        );
        assert_eq!(
            skipped_cuda.hardware_device_name(),
            Some("NVIDIA GeForce RTX 5090")
        );

        let unverified_gpu = ComputeBackendReport {
            kind: ComputeBackendKind::NvidiaCuda,
            available: true,
            device_name: "NVIDIA RTX 4090".to_string(),
            device_ordinal: Some(1),
            parity_verified: false,
            parity_skipped: false,
            compiler_pipeline: "ptx-7.8-emitter".to_string(),
            unified_memory: false,
            memory_bytes: 24 * 1024 * 1024 * 1024,
            simd_width: 32,
            detail: "cuda:1 NVIDIA RTX 4090".to_string(),
        };
        assert!(
            !unverified_gpu.availability().is_ready(),
            "unverified GPU report must never classify as BackendAvailability::Ready"
        );

        // Multi-GPU ordinal selection when cuda:0 is degraded and cuda:1 is healthy:
        // - `cuda:0` MUST fail closed (never silently redirect to healthy `cuda:1`!)
        // - `cuda:1` MUST succeed and preserve `device_ordinal == Some(1)` + `"NVIDIA GeForce RTX 5090"`!
        // - `cuda:2` MUST fail closed!
        let degraded_0 = ComputeBackendReport {
            kind: ComputeBackendKind::NvidiaCuda,
            available: false,
            device_name: "cuda:0 — NVIDIA RTX 3060".to_string(),
            device_ordinal: Some(0),
            parity_verified: false,
            parity_skipped: false,
            compiler_pipeline: "ptx-7.1".to_string(),
            unified_memory: false,
            memory_bytes: 12 * 1024 * 1024 * 1024,
            simd_width: 32,
            detail: "[degraded] cuda:0 failed smoke parity".to_string(),
        };
        let healthy_1 = ComputeBackendReport {
            kind: ComputeBackendKind::NvidiaCuda,
            available: true,
            device_name: "cuda:1 — NVIDIA GeForce RTX 5090".to_string(),
            device_ordinal: Some(1),
            parity_verified: true,
            parity_skipped: false,
            compiler_pipeline: "nvrtc-jit+ptx-8.7".to_string(),
            unified_memory: false,
            memory_bytes: 32 * 1024 * 1024 * 1024,
            simd_width: 32,
            detail: "cuda:1 NVIDIA GeForce RTX 5090".to_string(),
        };
        let mixed = vec![
            degraded_0,
            healthy_1,
            probe_cpu_simd_backend_with_override(None),
        ];

        assert!(
            select_best_backend(ComputeDevicePreference::CudaOrdinal(0), &mixed).is_err(),
            "requesting degraded cuda:0 must fail closed even when cuda:1 is healthy"
        );
        let rep_1 =
            select_best_backend_report(ComputeDevicePreference::CudaOrdinal(1), &mixed).unwrap();
        assert_eq!(rep_1.device_ordinal, Some(1));
        assert_eq!(
            rep_1.hardware_device_name(),
            Some("NVIDIA GeForce RTX 5090")
        );
        let rep_best = select_best_backend_report(ComputeDevicePreference::Cuda, &mixed).unwrap();
        assert_eq!(rep_best.device_ordinal, Some(1));
        assert!(select_best_backend(ComputeDevicePreference::CudaOrdinal(2), &mixed).is_err());
    }
}
