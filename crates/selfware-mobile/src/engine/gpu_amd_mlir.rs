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
    /// Honest usable VRAM in bytes: returns `min(free_mem_bytes, total_mem_bytes)`
    /// when free VRAM was measured directly, else `0` (`AGENTS.md` Rule 4).
    pub const fn usable_vram_bytes(&self) -> u64 {
        if self.free_mem_measured {
            if self.free_mem_bytes < self.total_mem_bytes {
                self.free_mem_bytes
            } else {
                self.total_mem_bytes
            }
        } else {
            0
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
    pub const fn device_ptr(&self) -> *mut std::ffi::c_void {
        std::ptr::null_mut()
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
    pub const fn device_ptr(&self) -> *mut std::ffi::c_void {
        std::ptr::null_mut()
    }
}

/// Batched quantized matvec job descriptor stub matching desktop `gpu_amd_mlir::AmdMatvecJob`.
pub struct AmdMatvecJob<'a> {
    /// Quantization format of the slice.
    pub qtype: GgmlType,
    /// Base device pointer for the resident weights buffer/UMA mapping.
    pub weights_dev_ptr: *const std::ffi::c_void,
    /// Total size in bytes of the weights buffer/mapping.
    pub weights_total_bytes: usize,
    /// Byte offset into `weights_dev_ptr` where this matrix starts.
    pub byte_offset: usize,
    /// Output rows.
    pub out_rows: usize,
    /// Input columns.
    pub in_cols: usize,
    /// Input vector slice.
    pub x: &'a [f32],
    /// Mutable output vector slice.
    pub out: &'a mut [f32],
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

    /// Fail closed on discrete multi-token matvec dispatch.
    #[allow(clippy::too_many_arguments)]
    pub fn matvec_quant_multi_token_at_offset(
        &self,
        _qtype: GgmlType,
        _buf: &AmdDeviceBuffer,
        _byte_offset: usize,
        _out_rows: usize,
        _in_cols: usize,
        _batch_size: usize,
        _x: &[f32],
        _out: &mut [f32],
    ) -> Result<()> {
        bail!("AMD ROCm/HIP is unavailable in selfware-mobile")
    }

    /// Fail closed on UMA multi-token matvec dispatch.
    #[allow(clippy::too_many_arguments)]
    pub fn matvec_quant_multi_token_uma_at_offset(
        &self,
        _qtype: GgmlType,
        _uma: &AmdUmaMapping,
        _byte_offset: usize,
        _out_rows: usize,
        _in_cols: usize,
        _batch_size: usize,
        _x: &[f32],
        _out: &mut [f32],
    ) -> Result<()> {
        bail!("AMD ROCm/HIP is unavailable in selfware-mobile")
    }

    /// Fail closed on batched device-pointer matvec dispatch.
    ///
    /// # Safety
    /// Unreachable on mobile; always returns an error without dereferencing pointers.
    pub unsafe fn matvec_quant_batch_device_ptrs(
        &self,
        _jobs: &mut [AmdMatvecJob<'_>],
    ) -> Result<()> {
        bail!("AMD ROCm/HIP is unavailable in selfware-mobile")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_amd_info(total: u64, free: u64, measured: bool) -> AmdDeviceInfo {
        AmdDeviceInfo {
            name: "Stub AMD GPU".to_string(),
            arch: AmdGpuArch,
            gcn_arch_name: "unavailable".to_string(),
            compute_units: 16,
            wavefront_size: 64,
            total_mem_bytes: total,
            free_mem_bytes: free,
            free_mem_measured: measured,
            can_map_host_memory: false,
        }
    }

    #[test]
    fn unmeasured_free_vram_reports_zero_usable_bytes() {
        let info = sample_amd_info(24 * 1024 * 1024 * 1024, 18 * 1024 * 1024 * 1024, false);
        assert_eq!(info.usable_vram_bytes(), 0);
    }

    #[test]
    fn measured_free_vram_clamps_to_total_bytes() {
        let measured = sample_amd_info(24 * 1024 * 1024 * 1024, 14 * 1024 * 1024 * 1024, true);
        assert_eq!(measured.usable_vram_bytes(), 14 * 1024 * 1024 * 1024);

        let over_reported = sample_amd_info(8 * 1024 * 1024 * 1024, 12 * 1024 * 1024 * 1024, true);
        assert_eq!(over_reported.usable_vram_bytes(), 8 * 1024 * 1024 * 1024);
    }
}
