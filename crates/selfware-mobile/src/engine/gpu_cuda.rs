//! Lean mobile CUDA availability stub so `compute_backend.rs` compiles unmodified
//! with zero `libloading` / `parking_lot` / desktop CUDA SDK dependencies on iOS,
//! Android, macOS, Linux, and Windows mobile targets.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use super::gguf_preflight::GgmlType;

/// Minimal PTX target version descriptor referenced by `compute_backend.rs`.
pub mod ptx_emitter {
    /// PTX ISA target version derived from CUDA compute capability.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct PtxTarget {
        /// Major PTX ISA version.
        pub ptx_major: u32,
        /// Minor PTX ISA version.
        pub ptx_minor: u32,
    }

    impl PtxTarget {
        /// Construct a [`PtxTarget`] descriptor from SM capability numbers.
        pub const fn new(_sm_major: u32, _sm_minor: u32) -> Self {
            Self {
                ptx_major: 7,
                ptx_minor: 8,
            }
        }
    }
}

/// CUDA GPU device metadata stub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CudaDeviceInfo {
    /// Device ordinal.
    pub ordinal: usize,
    /// Device display name.
    pub name: String,
    /// Compute capability major version.
    pub sm_major: u32,
    /// Compute capability minor version.
    pub sm_minor: u32,
    /// Streaming multiprocessor count.
    pub multiprocessor_count: u32,
    /// Total VRAM bytes.
    pub total_mem_bytes: u64,
    /// Free VRAM bytes.
    pub free_mem_bytes: u64,
    /// Whether `free_mem_bytes` was measured directly.
    pub free_mem_measured: bool,
    /// Driver CUDA `(major, minor)` version if known.
    pub driver_cuda_version: Option<(u32, u32)>,
    /// Warp width (32 on NVIDIA GPUs).
    pub warp_size: u32,
    /// Whether `dp4a` integer dot product is supported.
    pub supports_dp4a: bool,
    /// Whether NVRTC runtime JIT is available.
    pub nvrtc_available: bool,
}

impl CudaDeviceInfo {
    /// Return canonical `sm_XY` architecture tag.
    pub fn sm_arch(&self) -> String {
        format!("sm_{}{}", self.sm_major, self.sm_minor)
    }

    /// Return usable VRAM bytes.
    pub const fn usable_vram_bytes(&self) -> u64 {
        if self.free_mem_measured {
            self.free_mem_bytes
        } else {
            self.total_mem_bytes
        }
    }
}

/// Probe result for CUDA runtime availability (always `Unavailable` in mobile core).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CudaProbeStatus {
    /// Available CUDA devices (never produced on mobile builds).
    Available(Vec<CudaDeviceInfo>),
    /// CUDA is not included in the lean mobile core.
    Unavailable(String),
}

impl CudaProbeStatus {
    /// Returns `true` if at least one CUDA device is available.
    pub fn is_available(&self) -> bool {
        matches!(self, Self::Available(devs) if !devs.is_empty())
    }
}

/// Unreachable CUDA device buffer stub on mobile.
#[derive(Debug)]
pub struct CudaDeviceBuffer;

impl CudaDeviceBuffer {
    /// Buffer length in bytes.
    pub const fn byte_len(&self) -> usize {
        0
    }

    /// Raw device pointer address.
    pub const fn device_ptr(&self) -> u64 {
        0
    }
}

/// Unreachable CUDA backend handle stub on mobile.
#[derive(Debug)]
pub struct CudaComputeBackend {
    info: CudaDeviceInfo,
}

impl CudaComputeBackend {
    /// Honestly report that desktop NVIDIA CUDA is unavailable in `selfware-mobile`.
    pub fn probe() -> CudaProbeStatus {
        CudaProbeStatus::Unavailable(
            "NVIDIA CUDA desktop driver is disabled in lean selfware-mobile core".to_string(),
        )
    }

    /// Fail closed if CUDA initialization is explicitly requested on mobile.
    pub fn try_new(_ordinal: usize) -> Result<Self> {
        bail!("NVIDIA CUDA is unavailable in selfware-mobile")
    }

    /// Return stub device info.
    pub fn device_info(&self) -> &CudaDeviceInfo {
        &self.info
    }

    /// Fail closed on upload attempts.
    pub fn upload_bytes(&self, _bytes: &[u8]) -> Result<CudaDeviceBuffer> {
        bail!("NVIDIA CUDA is unavailable in selfware-mobile")
    }

    /// Mobile stub supports no CUDA qtypes.
    pub const fn supports_qtype(&self, _qtype: GgmlType) -> bool {
        false
    }

    /// Required byte alignment for a tensor slice.
    pub const fn required_weight_alignment(&self, _qtype: GgmlType) -> usize {
        4
    }

    /// Fail closed on matvec dispatch.
    #[allow(clippy::too_many_arguments)]
    pub fn matvec_quant_at_offset(
        &self,
        _qtype: GgmlType,
        _weights: &CudaDeviceBuffer,
        _byte_offset: usize,
        _x: &[f32],
        _out_rows: usize,
        _in_cols: usize,
        _out: &mut [f32],
    ) -> Result<()> {
        bail!("NVIDIA CUDA is unavailable in selfware-mobile")
    }
}

/// Rank candidate CUDA devices (always returns error on mobile).
pub fn rank_cuda_devices(
    _devs: &[CudaDeviceInfo],
    _required_bytes: usize,
    _selector: Option<&str>,
) -> Result<Vec<usize>> {
    bail!("NVIDIA CUDA is unavailable in selfware-mobile")
}

/// Format CUDA device list for diagnostics.
pub fn format_cuda_devices_summary(_devs: &[CudaDeviceInfo]) -> String {
    "none (mobile build)".to_string()
}
