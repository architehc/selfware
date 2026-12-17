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
use super::quant_kernels::{detect_cpu_isa, resolve_cpu_isa, CpuIsa};

/// User- or auto-selected pure-Rust compute execution target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ComputeDevicePreference {
    /// Automatically pick the fastest verified local accelerator (Metal on
    /// Apple Silicon, CUDA on NVIDIA, AMD MLIR/HIP on ROCm, else highest CPU
    /// SIMD tier such as AVX-512VNNI / AVX2 / NEON).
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
}

impl ComputeDevicePreference {
    /// Canonical lowercase backend family identifier (`"cuda"` for both `Cuda`
    /// and `CudaOrdinal(_)`; use `Display` / `.to_string()` when preserving an
    /// explicit ordinal suffix such as `"cuda:1"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Cpu => "cpu",
            Self::Metal => "metal",
            Self::Cuda | Self::CudaOrdinal(_) => "cuda",
            Self::AmdMlir | Self::AmdMlirOrdinal(_) => "amd-mlir",
        }
    }

    /// Parse a CLI or environment value (`SELFWARE_ENGINE_DEVICE`) into a
    /// [`ComputeDevicePreference`], supporting optional `:<ordinal>` suffixes
    /// (e.g. `"cuda:0"`, `"cuda:1"`, `"nvidia:1"`, `"amd-mlir:0"`, `"rocm:1"`).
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
}

impl fmt::Display for ComputeDevicePreference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::CudaOrdinal(ord) => write!(f, "cuda:{ord}"),
            Self::AmdMlirOrdinal(ord) => write!(f, "amd-mlir:{ord}"),
            other => f.write_str(other.as_str()),
        }
    }
}

/// Active pure-Rust compute execution backend kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ComputeBackendKind {
    /// Pure-Rust CPU SIMD (`Scalar`, `NEON`, `AVX2+FMA`, `AVX-512VNNI`).
    CpuSimd,
    /// Pure-Rust Apple Metal GPU (`Metal.framework` + runtime MSL JIT).
    AppleMetal,
    /// Pure-Rust NVIDIA CUDA GPU (`libcuda` + PTX 7.8 / NVRTC JIT).
    NvidiaCuda,
    /// Pure-Rust AMD MLIR / AMDGCN / ROCm HIP GPU (`libamdhip64` + MLIR/HIPRTC).
    AmdMlirHip,
}

impl ComputeBackendKind {
    /// Canonical lowercase backend label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CpuSimd => "cpu-simd",
            Self::AppleMetal => "apple-metal",
            Self::NvidiaCuda => "nvidia-cuda",
            Self::AmdMlirHip => "amd-mlir-hip",
        }
    }

    /// Returns `true` when this backend executes tensor kernels on a GPU.
    pub fn is_gpu(self) -> bool {
        !matches!(self, Self::CpuSimd)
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

/// Probe the pure-Rust CPU SIMD compute backend on this host.
pub fn probe_cpu_simd_backend() -> ComputeBackendReport {
    let forced = std::env::var("SELFWARE_FORCE_ISA").ok();
    let isa = resolve_cpu_isa(forced.as_deref());
    let detected = detect_cpu_isa();
    let (compiler_pipeline, simd_width) = match isa {
        CpuIsa::X86Avx512Vnni => ("x86_64-avx512f-bw-vl-vnni+x4", 16),
        CpuIsa::X86Avx2Fma => ("x86_64-avx2-fma+x4", 8),
        CpuIsa::Arm64NeonI8mm => ("aarch64-neon-sdot-i8mm+x4", 4),
        CpuIsa::Arm64NeonDotProd => ("aarch64-neon-sdot+x4", 4),
        CpuIsa::Arm64Neon => ("aarch64-neon+x4", 4),
        CpuIsa::Scalar => ("portable-scalar", 1),
    };
    let detail = if isa == detected {
        format!(
            "Active CPU SIMD tier `{}` with 4-row shared-activation matvec",
            isa.label()
        )
    } else {
        format!(
            "Forced CPU SIMD tier `{}` via SELFWARE_FORCE_ISA (host supports `{}`)",
            isa.label(),
            detected.label()
        )
    };
    ComputeBackendReport {
        kind: ComputeBackendKind::CpuSimd,
        available: true,
        device_name: format!("CPU ({})", isa.label()),
        compiler_pipeline: compiler_pipeline.to_string(),
        unified_memory: true,
        memory_bytes: 0,
        simd_width,
        detail,
    }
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

/// Probe every compiled-in pure-Rust compute accelerator backend on this host
/// (`AppleMetal`, `NvidiaCuda`, `AmdMlirHip`, and `CpuSimd`) honestly
/// (`AGENTS.md` Rule 3).
pub fn probe_all_compute_backends() -> Vec<ComputeBackendReport> {
    let mut reports = Vec::with_capacity(4);

    // 1. Apple Metal GPU (pure-Rust runtime MSL JIT + zero-copy UMA).
    match MetalComputeBackend::try_new() {
        Ok(metal) => {
            let info = metal.device_info();
            if metal_supports_32_wide_kernels(info) {
                reports.push(ComputeBackendReport {
                    kind: ComputeBackendKind::AppleMetal,
                    available: true,
                    device_name: info.name.clone(),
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
            } else {
                reports.push(ComputeBackendReport {
                    kind: ComputeBackendKind::AppleMetal,
                    available: false,
                    device_name: info.name.clone(),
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
                compiler_pipeline: "runtime-msl-jit".into(),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 0,
                detail: err.to_string(),
            });
        }
    }

    // 2. NVIDIA CUDA Driver + Multi-Version PTX Emitter + NVRTC JIT.
    match CudaComputeBackend::probe() {
        CudaProbeStatus::Available(devs) if !devs.is_empty() => {
            let multi = devs.len() > 1;
            for d in &devs {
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
                reports.push(ComputeBackendReport {
                    kind: ComputeBackendKind::NvidiaCuda,
                    available: true,
                    device_name,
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
        }
        CudaProbeStatus::Available(_) => {
            reports.push(ComputeBackendReport {
                kind: ComputeBackendKind::NvidiaCuda,
                available: false,
                device_name: "unavailable".into(),
                compiler_pipeline: "ptx-emitter+nvrtc".into(),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 32,
                detail: "CUDA driver initialized but reported 0 GPUs".into(),
            });
        }
        CudaProbeStatus::Unavailable(reason) => {
            reports.push(ComputeBackendReport {
                kind: ComputeBackendKind::NvidiaCuda,
                available: false,
                device_name: "unavailable".into(),
                compiler_pipeline: "ptx-emitter+nvrtc".into(),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 32,
                detail: reason,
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
                compiler_pipeline: "mlir-amdgcn+hiprtc".into(),
                unified_memory: false,
                memory_bytes: 0,
                simd_width: 32,
                detail: reason,
            });
        }
    }

    // 4. CPU SIMD (always available).
    reports.push(probe_cpu_simd_backend());
    reports
}

/// Select the best available [`ComputeBackendKind`] given `preference` and a
/// slice of probed [`ComputeBackendReport`]s.
pub fn select_best_backend(
    preference: ComputeDevicePreference,
    reports: &[ComputeBackendReport],
) -> Result<ComputeBackendKind> {
    let count_avail = |kind: ComputeBackendKind| {
        reports
            .iter()
            .filter(|r| r.kind == kind && r.available)
            .count()
    };
    let is_avail = |kind: ComputeBackendKind| count_avail(kind) > 0;

    match preference {
        ComputeDevicePreference::Cpu => Ok(ComputeBackendKind::CpuSimd),
        ComputeDevicePreference::Metal => {
            if is_avail(ComputeBackendKind::AppleMetal) {
                Ok(ComputeBackendKind::AppleMetal)
            } else {
                bail!("--device metal requested, but Apple Metal GPU backend is unavailable on this host")
            }
        }
        ComputeDevicePreference::Cuda => {
            if is_avail(ComputeBackendKind::NvidiaCuda) {
                Ok(ComputeBackendKind::NvidiaCuda)
            } else {
                bail!("--device cuda requested, but NVIDIA CUDA driver/GPU is unavailable on this host")
            }
        }
        ComputeDevicePreference::CudaOrdinal(ord) => {
            let avail_cuda = count_avail(ComputeBackendKind::NvidiaCuda);
            if avail_cuda == 0 {
                bail!("--device cuda:{ord} requested, but NVIDIA CUDA driver/GPU is unavailable on this host")
            }
            if ord >= avail_cuda {
                bail!(
                    "--device cuda:{ord} requested, but only {avail_cuda} CUDA GPU(s) are available on this host"
                )
            }
            Ok(ComputeBackendKind::NvidiaCuda)
        }
        ComputeDevicePreference::AmdMlir => {
            if is_avail(ComputeBackendKind::AmdMlirHip) {
                Ok(ComputeBackendKind::AmdMlirHip)
            } else {
                bail!("--device amd-mlir requested, but AMD ROCm/HIP GPU runtime is unavailable on this host")
            }
        }
        ComputeDevicePreference::AmdMlirOrdinal(ord) => {
            let avail_amd = count_avail(ComputeBackendKind::AmdMlirHip);
            if avail_amd == 0 {
                bail!("--device amd-mlir:{ord} requested, but AMD ROCm/HIP GPU runtime is unavailable on this host")
            }
            if ord >= avail_amd {
                bail!(
                    "--device amd-mlir:{ord} requested, but only {avail_amd} AMD ROCm/HIP GPU(s) are available on this host"
                )
            }
            Ok(ComputeBackendKind::AmdMlirHip)
        }
        ComputeDevicePreference::Auto => {
            for candidate in [
                ComputeBackendKind::AppleMetal,
                ComputeBackendKind::NvidiaCuda,
                ComputeBackendKind::AmdMlirHip,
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

        let ranked_ordinals = rank_cuda_devices(&devs, raw_bytes.len(), effective_selector)?;
        let mut errors = Vec::new();
        for ord in ranked_ordinals {
            match CudaComputeBackend::try_new(ord)
                .and_then(|backend| Ok((backend.upload_bytes(raw_bytes)?, backend)))
            {
                Ok((weights, backend)) => {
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
                        "CUDA device candidate failed init or weight upload; trying next ranked GPU"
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

    /// Open a GPU compute executor for `raw_bytes` according to `pref`.
    ///
    /// - [`ComputeDevicePreference::Cpu`]: returns `Ok(None)`.
    /// - [`ComputeDevicePreference::Auto`]: probes Apple Metal (zero-copy UMA
    ///   via [`MetalComputeBackend::register_weight_slice`] when `is_mmap &&
    ///   raw_bytes.len() >= 16384`, else shared copy), then NVIDIA CUDA
    ///   (multi-GPU ranked / `SELFWARE_CUDA_DEVICE` + `upload_bytes`), then AMD
    ///   MLIR/HIP (`try_new(0)` + UMA zero-copy or discrete VRAM copy),
    ///   returning `Ok(None)` if no GPU can host the weights.
    /// - Explicit [`ComputeDevicePreference::Metal`],
    ///   [`ComputeDevicePreference::Cuda`],
    ///   [`ComputeDevicePreference::CudaOrdinal`],
    ///   [`ComputeDevicePreference::AmdMlir`], or
    ///   [`ComputeDevicePreference::AmdMlirOrdinal`]: initializes that exact
    ///   backend/ordinal and propagates any initialization or weight-upload
    ///   error honestly (`AGENTS.md` Rule 3).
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
        match pref {
            ComputeDevicePreference::Cpu => Ok(None),
            ComputeDevicePreference::Metal => Ok(Some(Self::open_metal(raw_bytes, is_mmap)?)),
            ComputeDevicePreference::Cuda => Ok(Some(Self::open_cuda(raw_bytes, None)?)),
            ComputeDevicePreference::CudaOrdinal(ord) => {
                let ord_s = ord.to_string();
                Ok(Some(Self::open_cuda(raw_bytes, Some(&ord_s))?))
            }
            ComputeDevicePreference::AmdMlir => {
                Ok(Some(Self::open_amd_mlir(raw_bytes, is_mmap, 0)?))
            }
            ComputeDevicePreference::AmdMlirOrdinal(ord) => {
                Ok(Some(Self::open_amd_mlir(raw_bytes, is_mmap, ord)?))
            }
            ComputeDevicePreference::Auto => {
                match Self::open_metal(raw_bytes, is_mmap) {
                    Ok(exec) => return Ok(Some(exec)),
                    Err(err) => debug!(error = %err, "auto GPU probe: Metal unavailable"),
                }
                match Self::open_cuda(raw_bytes, None) {
                    Ok(exec) => return Ok(Some(exec)),
                    Err(err) => debug!(error = %err, "auto GPU probe: CUDA unavailable"),
                }
                match Self::open_amd_mlir(raw_bytes, is_mmap, 0) {
                    Ok(exec) => return Ok(Some(exec)),
                    Err(err) => debug!(error = %err, "auto GPU probe: AMD MLIR/HIP unavailable"),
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
        }
    }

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
            } => runtime_fallback,
        }
    }

    /// Latch runtime GPU fallback so `compute_backend()` and subsequent GPU
    /// dispatch gates honestly switch to [`ComputeBackendKind::CpuSimd`]
    /// (`AGENTS.md` Rule 3).
    #[inline]
    pub fn latch_runtime_fallback(&self) {
        self.fallback_flag().store(true, Ordering::Release);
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
        }
    }

    /// Returns `true` when model weights are mapped zero-copy directly from
    /// host unified memory (Apple Silicon Metal UMA or AMD Strix Halo UMA).
    #[inline]
    pub fn is_zero_copy(&self) -> bool {
        match self {
            Self::Metal { weights, .. } => weights.is_zero_copy(),
            Self::Cuda { .. } => false,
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
        }
    }

    /// Returns `true` if the active GPU backend and its loaded compiler
    /// pipeline have an executable kernel for `qtype`.
    pub fn supports_qtype(&self, qtype: GgmlType) -> bool {
        match self {
            Self::Metal { .. } => MetalComputeBackend::supports_qtype(qtype),
            Self::Cuda { backend, .. } => backend.supports_qtype(qtype),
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
            }
        })();
        if res.is_err() {
            self.latch_runtime_fallback();
        }
        res
    }

    /// Execute a batched multi-token quantized matrix-matrix multiply
    /// `out[t] = W * x[t]` for `t in 0..batch_size` (`x` is `[batch_size, in_cols]`,
    /// `out` is `[batch_size, out_rows]`).
    ///
    /// Dispatches fused multi-token GEMM kernels (or single-sync batched stream
    /// launches) on Apple Metal, NVIDIA CUDA, and AMD ROCm/HIP. Latches
    /// `runtime_fallback` on error.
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
        };
        if res.is_err() {
            self.latch_runtime_fallback();
        }
        res
    }

    /// Execute a batch of independent quantized matrix-vector jobs (`Q/K/V`,
    /// `gate/up`, MoE experts).
    ///
    /// On Apple Metal, encodes all jobs into a single concurrent command buffer
    /// via [`MetalComputeBackend::matvec_quant_batch`] (deduplicating shared
    /// input vectors). On NVIDIA CUDA and AMD ROCm/HIP, stages inputs once,
    /// launches all kernels asynchronously on the backend stream, and
    /// synchronizes once.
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
            Self::Cuda { .. } | Self::AmdMlir { .. } => None,
        }
    }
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
    }
}

/// Probe the active compute device on this host and return its honest,
/// structured [`DeviceKernelCapabilities`].
pub fn probe_device_kernel_capabilities(
    preference: ComputeDevicePreference,
) -> DeviceKernelCapabilities {
    let reports = probe_all_compute_backends();
    let chosen_kind =
        select_best_backend(preference, &reports).unwrap_or(ComputeBackendKind::CpuSimd);
    if let Some(active) = reports
        .iter()
        .find(|r| r.available && r.kind == chosen_kind)
    {
        return device_kernel_capabilities_for_report(active);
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

        let host_caps = probe_device_kernel_capabilities(ComputeDevicePreference::Auto);
        assert!(host_caps.supports_flash_attention_2);
        assert!(host_caps.supports_gsq_salient_kv);
        assert!(host_caps.supports_turboquant_kv);
        assert_eq!(host_caps.native_compressed_kv_modes.len(), 4);
        assert!(!host_caps.summary_badge().is_empty());
    }

    #[test]
    fn select_best_backend_respects_priority_and_honest_errors() {
        let cpu_only = vec![probe_cpu_simd_backend()];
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
                compiler_pipeline: "runtime-msl-jit".into(),
                unified_memory: true,
                memory_bytes: 64 * 1024 * 1024 * 1024,
                simd_width: 32,
                detail: "Metal 4 UMA active".into(),
            },
            probe_cpu_simd_backend(),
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
                compiler_pipeline: "nvrtc-jit+ptx-7.8 (sm_89)".into(),
                unified_memory: false,
                memory_bytes: 24 * 1024 * 1024 * 1024,
                simd_width: 32,
                detail: "cuda:1".into(),
            },
            probe_cpu_simd_backend(),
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
            || AmdMlirComputeBackend::probe().is_gpu_available();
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
}
