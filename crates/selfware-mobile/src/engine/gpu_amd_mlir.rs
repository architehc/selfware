//! Lean mobile AMD MLIR / ROCm HIP availability stub so `compute_backend.rs`
//! compiles unmodified with zero `libloading`, `tempfile`, `std::process::Command`,
//! or desktop ROCm dependencies on iOS, Android, macOS, Linux, and Windows mobile targets.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use super::gguf_preflight::GgmlType;

/// AMD GPU compile path variants referenced by `compute_backend.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AmdCompilePath {
    /// Runtime HIPRTC kernel compilation.
    HiprtcRuntimeJit,
    /// Offline MLIR toolchain lowering.
    MlirToolchain,
    /// Direct LLVM AMDGCN codegen.
    DirectLlvmAmdgcn,
}

/// AMD GPU architecture classification stub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmdGpuArch;

impl AmdGpuArch {
    /// Return GCN arch string.
    pub const fn gcn_arch_name(self) -> &'static str {
        "unavailable"
    }

    /// Returns `false` on mobile stub.
    pub const fn is_unified_memory_apu(self) -> bool {
        false
    }
}

/// AMD device metadata stub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AmdDeviceInfo {
    /// Device display name.
    pub name: String,
    /// Architecture descriptor.
    pub arch: AmdGpuArch,
    /// GCN arch string (e.g., `gfx1151`).
    pub gcn_arch_name: String,
    /// Compute unit count.
    pub compute_units: u32,
    /// Wavefront SIMD width.
    pub wavefront_size: u32,
    /// Total memory bytes.
    pub total_mem_bytes: u64,
    /// Free VRAM bytes.
    pub free_mem_bytes: u64,
    /// Whether `free_mem_bytes` was measured directly.
    pub free_mem_measured: bool,
    /// Whether host memory can be mapped zero-copy.
    pub can_map_host_memory: bool,
}

impl AmdDeviceInfo {
    /// Return usable VRAM bytes.
    pub const fn usable_vram_bytes(&self) -> u64 {
        if self.free_mem_measured {
            self.free_mem_bytes
        } else {
            self.total_mem_bytes
        }
    }
}

/// Probe result for AMD MLIR / ROCm HIP runtime availability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AmdMlirProbeStatus {
    /// Available AMD GPUs (never produced on mobile builds).
    Available {
        /// Discovered AMD GPUs.
        devices: Vec<AmdDeviceInfo>,
        /// Active compile paths.
        active_compile_paths: Vec<AmdCompilePath>,
    },
    /// Offline compiler available without GPU.
    CompilerOnly {
        /// Available offline compile paths.
        available_paths: Vec<AmdCompilePath>,
        /// Diagnostic detail.
        reason: String,
    },
    /// AMD ROCm/HIP is not included in the lean mobile core.
    Unavailable(String),
}

impl AmdMlirProbeStatus {
    /// Returns `true` when at least one AMD GPU is usable.
    pub fn is_gpu_available(&self) -> bool {
        matches!(self, Self::Available { devices, .. } if !devices.is_empty())
    }
}

/// Unreachable discrete AMD device buffer stub on mobile.
#[derive(Debug)]
pub struct AmdDeviceBuffer;

impl AmdDeviceBuffer {
    /// Buffer length in bytes.
    pub const fn byte_len(&self) -> usize {
        0
    }

    /// Device pointer address.
    pub const fn device_ptr(&self) -> u64 {
        0
    }
}

/// Unreachable AMD UMA zero-copy mapping stub on mobile.
#[derive(Debug)]
pub struct AmdUmaMapping;

impl AmdUmaMapping {
    /// Mapping length in bytes.
    pub const fn byte_len(&self) -> usize {
        0
    }

    /// Device pointer address.
    pub const fn device_ptr(&self) -> u64 {
        0
    }
}

/// Unreachable AMD MLIR / HIP backend handle stub on mobile.
#[derive(Debug)]
pub struct AmdMlirComputeBackend {
    info: AmdDeviceInfo,
}

impl AmdMlirComputeBackend {
    /// Honestly report that desktop AMD ROCm/HIP is unavailable in `selfware-mobile`.
    pub fn probe() -> AmdMlirProbeStatus {
        AmdMlirProbeStatus::Unavailable(
            "AMD ROCm/HIP desktop driver is disabled in lean selfware-mobile core".to_string(),
        )
    }

    /// Fail closed if AMD MLIR initialization is explicitly requested on mobile.
    pub fn try_new(_ordinal: usize) -> Result<Self> {
        bail!("AMD ROCm/HIP is unavailable in selfware-mobile")
    }

    /// Return stub device info.
    pub fn device_info(&self) -> &AmdDeviceInfo {
        &self.info
    }

    /// Return default compile path.
    pub const fn compile_path(&self) -> AmdCompilePath {
        AmdCompilePath::HiprtcRuntimeJit
    }

    /// Fail closed on UMA registration.
    pub fn register_uma_host_region(&self, _ptr: *mut u8, _len: usize) -> Result<AmdUmaMapping> {
        bail!("AMD ROCm/HIP is unavailable in selfware-mobile")
    }

    /// Fail closed on discrete VRAM upload.
    pub fn upload_bytes(&self, _bytes: &[u8]) -> Result<AmdDeviceBuffer> {
        bail!("AMD ROCm/HIP is unavailable in selfware-mobile")
    }

    /// Fail closed on discrete matvec dispatch.
    pub fn matvec_quant_at_offset(
        &self,
        _qtype: GgmlType,
        _buf: &AmdDeviceBuffer,
        _byte_offset: usize,
        _x: &[f32],
        _out_rows: usize,
        _in_cols: usize,
    ) -> Result<Vec<f32>> {
        bail!("AMD ROCm/HIP is unavailable in selfware-mobile")
    }

    /// Fail closed on UMA matvec dispatch.
    pub fn matvec_quant_uma_at_offset(
        &self,
        _qtype: GgmlType,
        _uma: &AmdUmaMapping,
        _byte_offset: usize,
        _x: &[f32],
        _out_rows: usize,
        _in_cols: usize,
    ) -> Result<Vec<f32>> {
        bail!("AMD ROCm/HIP is unavailable in selfware-mobile")
    }
}
